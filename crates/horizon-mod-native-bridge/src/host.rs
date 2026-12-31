use super::*;
#[cfg(test)]
mod tests;
#[cfg(feature = "trace")]
mod trace;
use boundary::{Cx, Frame};
use mod_api::{HookId, Listener};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, ThreadId},
};
use wire::{Id, Reader, WireError, Writer};

pub(crate) fn put_ids<const N: usize>(w: &mut Writer, answer: Option<(u32, [u32; N])>) {
    w.put(&answer.as_ref().map(|(count, _)| *count));
    if let Some((_, ids)) = answer {
        w.put_bytes(ids.map(u32::to_le_bytes).as_flattened());
    }
}

pub fn inventory() -> &'static str {
    include_str!(concat!(env!("OUT_DIR"), "/coverage.tsv"))
}

pub(crate) enum CallClass {
    Load,
    Hook,
    Worker,
    Callback,
}
pub(crate) trait NoAnswer {
    fn no_answer() -> Self;
}
impl<T: Default> NoAnswer for T {
    fn no_answer() -> Self {
        T::default()
    }
}
pub(crate) fn call_refused<E: From<(mod_api::Identifier, String)>>() -> E {
    E::from((
        mod_api::Identifier::parse("horizon:native_bridge").unwrap(),
        wasm_call_refusal(),
    ))
}
pub(crate) fn wasm_call_refusal() -> String {
    "generated native callback refused".into()
}

/// One pinned DLL. Rust ownership and all trait objects remain in this image.
#[derive(Clone)]
pub struct Module {
    inner: Arc<Instance>,
    pub(crate) subscribed: &'static [Option<HookId>],
    pub(crate) listeners: &'static [Listener],
}

struct Instance {
    key: usize,
    pending: AtomicBool,
    id: String,
    invoke: Invoke,
    linked: OnceLock<Linked>,
    stopped: AtomicBool,
    slots: Mutex<prepared::Slots>,
    releases: Mutex<HashMap<ThreadId, Vec<Id>>>,
}

#[derive(Default)]
struct Local {
    cx: Cx,
    args: Writer,
    reply: Writer,
    releases: Vec<Id>,
}
thread_local! {
    // Native handler slots in the SDK are per thread. A module may not reuse
    // another thread's resource ids or service a stale or recursive callback.
    static LOCALS:RefCell<Vec<(usize,Local)>>=const { RefCell::new(Vec::new()) };
    static ACTIVE:Cell<Option<(u64,*mut Local)>>=const {Cell::new(None)};
}

struct Scope(*mut Local);
impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.set(None);
        // SAFETY: scoped by invoke with an exclusive thread-local borrow.
        let cx = unsafe { &mut (*self.0).cx };
        cx.frames.pop();
        cx.module = std::ptr::null();
    }
}

// Native guest import ids are local indices in the generated import list.
// Resolve them once by name + direction + layout, never by game catalog order.
struct Linked {
    imports: Vec<u32>,
    exports: HashSet<String>,
}

fn link(game: Vec<(&str, u64, bool)>, guest: wire::CallsAnswer) -> Result<Linked, String> {
    let mut next = 0u32;
    let mut known = HashMap::new();
    for (key, hash, export) in game {
        let ordinal = next;
        if !export {
            next += 1;
        }
        if known.insert((key, export), (hash, ordinal)).is_some() {
            return Err(format!("duplicate host call {key}"));
        }
    }
    let mut imports = Vec::new();
    let mut seen = HashSet::new();
    for (key, hash, export) in &guest {
        if !seen.insert((key, *export)) {
            return Err(format!("duplicate guest call {key}"));
        }
        match known.get(&(key.as_str(), *export)) {
            Some(&(layout, ordinal)) if layout == *hash => {
                if !export {
                    imports.push(ordinal);
                }
            }
            Some(_) => return Err(format!("changed native signature: {key}")),
            None => return Err(format!("missing native call: {key}")),
        }
    }
    let exports: HashSet<String> = guest
        .into_iter()
        .filter_map(|(key, _, export)| export.then_some(key))
        .collect();
    if !exports.contains("Hooks::subscribed") {
        return Err("missing subscription export".into());
    }
    Ok(Linked { imports, exports })
}

fn validate(desc: Descriptor, manifest: u64) -> Result<Invoke, String> {
    let required = Descriptor::new(manifest, None);
    if desc.size != required.size
        || desc.version != VERSION
        || desc.target != required.target
        || desc.core != required.core
        || desc.revision != required.revision
        || desc.reserved != 0
        || desc.manifest != manifest
    {
        return Err("native bridge descriptor mismatch".into());
    }
    desc.invoke
        .ok_or_else(|| "missing native invocation".into())
}

impl Module {
    /// # Safety
    /// The library must be a trusted, verified, process-lifetime native module
    /// implementing the synchronous horizon_native_bridge_v1 contract.
    pub unsafe fn attach(
        library: &'static libloading::Library,
        manifest: &[u8],
        package: mod_api::PackageInfo,
    ) -> Result<Self, String> {
        type Entry = unsafe extern "C" fn(*mut Descriptor, u32) -> i32;
        // SAFETY: the caller has authenticated this module and its entry contract.
        let entry = unsafe { library.get::<Entry>(b"horizon_native_bridge_v1\0") }
            .map_err(|e| e.to_string())?;
        let mut d = Descriptor::default();
        // SAFETY: d is writable for the advertised capacity.
        let status = unsafe { entry(&mut d, size_of::<Descriptor>() as u32) };
        if status != 0 {
            return Err(format!("native bridge entry failed ({status})"));
        }
        let invoke = validate(d, manifest_id(manifest))?;
        static NEXT_MODULE: AtomicUsize = AtomicUsize::new(1);
        let key = NEXT_MODULE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "instance exhaustion")?;
        let mut module = Self {
            inner: Arc::new(Instance {
                key,
                pending: AtomicBool::new(false),
                id: package.id().into(),
                invoke,
                linked: OnceLock::new(),
                stopped: AtomicBool::new(false),
                slots: Mutex::default(),
                releases: Mutex::default(),
            }),
            subscribed: &[],
            listeners: &[],
        };
        let catalog: wire::CallsAnswer = module.load(wire::CALLS, |_| {}, |r| r.take())?;
        let linked = link(mod_api::call_layouts(), catalog)?;
        module
            .inner
            .linked
            .set(linked)
            .map_err(|_| "module already linked")?;
        module.load(wire::INIT, |w| w.put(&vec![package]), |_| Ok(()))?;
        let names: wire::SubscribedAnswer =
            module.load(boundary::SUBSCRIBED, |_| {}, |r| r.take())?;
        let mut listeners = Vec::new();
        for (name, priority, receive_cancelled) in names {
            let hook = checked_hook(&module, "Hooks", &name)?;
            listeners.push(Listener {
                hook: Some(hook),
                priority,
                receive_cancelled,
            });
        }
        module.subscribed = listeners.iter().map(|l| l.hook).collect::<Vec<_>>().leak();
        module.listeners = listeners.leak();
        Ok(module)
    }

    fn load<R>(
        &self,
        id: u32,
        args: impl FnOnce(&mut Writer),
        decode: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Result<R, String> {
        self.call(CallClass::Load, Frame::default(), id, None, args, decode)
            .ok_or_else(|| format!("native bridge initialization failed on {id:#x}"))
    }

    pub fn is_stopped(&self) -> bool {
        self.inner.stopped.load(Ordering::Acquire)
    }
    pub fn mod_id(&self) -> &str {
        &self.inner.id
    }
    fn key(&self) -> usize {
        self.inner.key
    }

    pub(crate) fn check_prepared_hooks(&self, _hooks: &[Option<HookId>]) -> Result<(), String> {
        if self.is_stopped() {
            Err(wasm_call_refusal())
        } else {
            Ok(())
        }
    }

    pub(crate) fn call<R>(
        &self,
        _class: CallClass,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        decode: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Option<R> {
        if self.is_stopped() {
            return None;
        }
        let result = LOCALS.with(|all| {
            let mut locals = all.try_borrow_mut().map_err(|_| "reentrant native hook")?;
            let key = self.key();
            let index = locals
                .iter()
                .position(|(k, _)| *k == key)
                .unwrap_or_else(|| {
                    locals.push((key, Local::default()));
                    locals.len() - 1
                });
            let local = &mut locals[index].1;
            if self.inner.pending.load(Ordering::Acquire) {
                let mut queue = self
                    .inner
                    .releases
                    .lock()
                    .map_err(|_| "poisoned release queue")?;
                if let Some(pending) = queue.get_mut(&thread::current().id()) {
                    std::mem::swap(pending, &mut local.releases);
                }
                self.inner
                    .pending
                    .store(queue.values().any(|v| !v.is_empty()), Ordering::Release);
            }
            local.cx.module = self;
            local.cx.frames.push(frame);
            let ptr = std::ptr::from_mut(local);
            let _scope = Scope(ptr);
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let token = NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| "token exhaustion")?;
            ACTIVE.set(Some((token, ptr)));
            // SAFETY: Scope restores the frame after the resource codec drops.
            let _resources =
                unsafe { boundary::resource_scope(std::ptr::addr_of_mut!((*ptr).cx), true) };
            // SAFETY: the pinned callback cannot enter the same module recursively.
            // Keep only raw pointers into the local across a call that can reborrow it.
            unsafe {
                if !(*ptr).releases.is_empty() {
                    (*ptr).args.clear();
                    (*ptr).args.put(&(*ptr).releases);
                    (*ptr).releases.clear();
                    let result = invoke(self.inner.invoke, token, wire::RELEASE, &(*ptr).args)?;
                    if result.len != 0 {
                        return Err("invalid release reply");
                    }
                }
                (*ptr).args.clear();
                if let Some(h) = handler {
                    (*ptr).args.put(&h);
                }
                args(&mut (*ptr).args);
                let output = invoke(self.inner.invoke, token, id, &(*ptr).args)?;
                #[cfg(feature = "trace")]
                trace::callback(self.mod_id(), id, &output);
                let mut reader = Reader::new(output.read().map_err(|_| "bad reply")?);
                let result = decode(&mut reader).map_err(|_| "invalid reply")?;
                if !reader.rest().is_empty() {
                    return Err("trailing reply");
                }
                Ok(result)
            }
        });
        match result {
            Ok(value) => Some(value),
            Err(reason) => {
                self.inner.stopped.store(true, Ordering::Release);
                log::error!(
                    "native module {} stopped at {id:#x}: {reason}",
                    self.mod_id()
                );
                None
            }
        }
    }
}

unsafe fn invoke(call: Invoke, token: u64, id: u32, input: &Writer) -> Result<Bytes, &'static str> {
    if input.error().is_some() {
        return Err("encoding failed");
    }
    let bytes = Bytes::new(input.bytes()).map_err(|_| "input too large")?;
    let mut out = Bytes::default();
    // SAFETY: the module is pinned, the input is lent only until return.
    let status = unsafe { call(token, Some(serve), id, bytes, &mut out) };
    if status != 0 {
        return Err("guest refused or panicked");
    }
    Ok(out)
}

unsafe extern "C" fn serve(token: u64, ordinal: u32, input: Bytes, out: *mut Bytes) -> i32 {
    contain(|| {
        let (active, ptr) = ACTIVE.get().ok_or(BAD_CALL)?;
        if token != active || out.is_null() {
            return Err(BAD_CALL);
        }
        struct Restore(u64, *mut Local);
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.set(Some((self.0, self.1)));
            }
        }
        ACTIVE.set(None);
        let _restore = Restore(token, ptr);
        // SAFETY: synchronous callback on the thread with the matching live token.
        // Only the context and reply may be borrowed. The input writer is still lent.
        unsafe {
            let cx = std::ptr::addr_of_mut!((*ptr).cx);
            let reply = &mut (*ptr).reply;
            reply.clear();
            let bytes = input.read()?;
            let module = (*cx).module.as_ref().ok_or(BAD_CALL)?;
            if ordinal == wire::HOST_RELEASE {
                let mut r = Reader::new(bytes);
                let id = r.take::<Id>().map_err(|_| BAD_CALL)?;
                if !r.rest().is_empty() {
                    return Err(BAD_CALL);
                }
                (*cx).held.remove(id).map_err(|_| BAD_CALL)?;
            } else {
                let imports = &module.inner.linked.get().ok_or(BAD_CALL)?.imports;
                let id = *imports.get(ordinal as usize).ok_or(BAD_CALL)?;
                let _resources = boundary::resource_scope(cx, false);
                boundary::serve(id, cx, bytes, reply).map_err(|_| REFUSED)?;
                #[cfg(feature = "trace")]
                trace::import(id, reply.bytes());
            }
            if reply.error().is_some() || reply.take_left_out().is_some() {
                return Err(REFUSED);
            }
            out.write_unaligned(Bytes::new(reply.bytes())?);
        }
        Ok(())
    })
}

fn checked_hook(module: &Module, owner: &str, name: &str) -> Result<HookId, String> {
    let key = format!("{owner}::{name}");
    let linked = module.inner.linked.get().ok_or("unlinked native module")?;
    let known = boundary::export_id(owner, name).and_then(|id| {
        boundary::EXPORT_NAMES
            .iter()
            .find(|(n, _)| *n == id)
            .map(|(_, name)| *name)
    });
    if boundary::UNSUPPORTED_EXPORTS.contains(&key.as_str())
        || !known.is_some_and(|n| linked.exports.contains(n))
    {
        return Err(format!("unsupported native hook {key}"));
    }
    boundary::hook_id(name).ok_or_else(|| format!("unknown native hook {key}"))
}

pub(crate) struct Handler {
    pub(crate) index: Id,
    pub(crate) module: Bound,
    subscriptions: Mutex<HashMap<u32, &'static [Option<HookId>]>>,
}

impl std::fmt::Debug for Handler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeHandler")
            .field("index", &self.index)
            .finish()
    }
}

impl Handler {
    pub(crate) fn new(module: &Module, index: Id) -> Self {
        Self {
            index,
            module: Bound {
                instance: module.clone(),
                thread: thread::current().id(),
            },
            subscriptions: Mutex::default(),
        }
    }
    pub(crate) fn belongs_to(&self, module: &Module) -> bool {
        self.module.current() && Arc::ptr_eq(&self.module.instance.inner, &module.inner)
    }
    pub(crate) fn subscriptions(&self, owner: &'static str, id: u32) -> &'static [Option<HookId>] {
        if let Some(list) = self.subscriptions.lock().unwrap().get(&id) {
            return list;
        }
        let Some(names): Option<wire::SubscriptionAnswer> = self.module.call(
            CallClass::Callback,
            Frame::default(),
            id,
            Some(self.index),
            |_| {},
            |r| r.take(),
        ) else {
            return &[];
        };
        let checked = names
            .iter()
            .map(|name| checked_hook(&self.module.instance, owner, name).map(Some))
            .collect::<Result<Vec<_>, _>>();
        let Ok(checked) = checked else {
            self.module
                .instance
                .inner
                .stopped
                .store(true, Ordering::Release);
            return &[];
        };
        // The Hooks trait requires a static slice. Intern identical answers across handlers.
        static LISTS: OnceLock<Mutex<HashMap<Vec<usize>, &'static [Option<HookId>]>>> =
            OnceLock::new();
        let key = checked
            .iter()
            .flatten()
            .map(|h| *h as usize)
            .collect::<Vec<_>>();
        let result = *LISTS
            .get_or_init(Mutex::default)
            .lock()
            .unwrap()
            .entry(key)
            .or_insert_with(|| checked.leak());
        self.subscriptions.lock().unwrap().insert(id, result);
        result
    }
}
impl Drop for Handler {
    fn drop(&mut self) {
        // The handler can be dropped by the host while serving an import.
        if let Ok(mut queue) = self.module.instance.inner.releases.lock() {
            queue
                .entry(self.module.thread)
                .or_default()
                .push(self.index);
            self.module
                .instance
                .inner
                .pending
                .store(true, Ordering::Release);
        }
    }
}

#[derive(Clone)]
pub(crate) struct Bound {
    instance: Module,
    thread: ThreadId,
}
impl Bound {
    fn current(&self) -> bool {
        self.thread == thread::current().id()
    }
    pub(crate) fn equip_instance(&self) -> usize {
        self.instance.key()
    }
    pub(crate) fn call<R>(
        &self,
        class: CallClass,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        decode: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Option<R> {
        if !self.current() {
            self.instance.inner.stopped.store(true, Ordering::Release);
            log::error!("native handler used off its owning thread");
            return None;
        }
        self.instance.call(class, frame, id, handler, args, decode)
    }
    pub(crate) fn call_payload<R>(
        &self,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        decode: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Result<Option<R>, mod_api::PayloadBusy> {
        Ok(self.call(CallClass::Callback, frame, id, handler, args, decode))
    }
    pub(crate) fn check(&self, slot: u32, generation: u32) -> bool {
        self.current()
            && self
                .instance
                .inner
                .slots
                .lock()
                .unwrap()
                .check(slot, generation)
    }
    pub(crate) fn prepare(&self, bytes: &[u8]) -> Option<(u32, u32)> {
        let token = self.instance.inner.slots.lock().unwrap().prepare()?;
        let answer = self.call(
            CallClass::Hook,
            Frame::default(),
            prepared::PREPARE,
            None,
            |w| {
                w.put(&token.0);
                w.put(&token.1);
                w.put_bytes(bytes);
            },
            |r| r.take::<(u32, u32)>(),
        );
        if answer != Some(token) {
            self.instance.inner.stopped.store(true, Ordering::Release);
            self.release(token.0, token.1);
            return None;
        }
        Some(token)
    }
    pub(crate) fn release(&self, slot: u32, generation: u32) {
        if self
            .instance
            .inner
            .slots
            .lock()
            .unwrap()
            .release(slot, generation)
        {
            self.call(
                CallClass::Hook,
                Frame::default(),
                prepared::RELEASE,
                None,
                |w| {
                    w.put(&slot);
                    w.put(&generation);
                },
                |_| Ok(()),
            );
            self.instance
                .inner
                .slots
                .lock()
                .unwrap()
                .finish_release(slot);
        }
    }
}
