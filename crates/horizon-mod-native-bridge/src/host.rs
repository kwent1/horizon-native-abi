use super::*;
mod link;
mod metadata;
#[cfg(all(test, feature = "guest"))]
mod native_calls_tests;
#[cfg(test)]
mod nested_tests;
#[cfg(test)]
mod older_tests;
#[cfg(test)]
mod several_tests;
#[cfg(test)]
mod tests;
#[cfg(feature = "trace")]
mod trace;
use boundary::{Cx, Frame};
use link::{Linked, Unanswered};
use mod_api::{HookId, Listener, profiling::GameScopes};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock, Weak,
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

pub(crate) use wire::take_array;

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
    id: String,
    invoke: Invoke,
    /// The revision of the wire form the module was compiled with, in which the game speaks to it.
    revision: u32,
    linked: OnceLock<Linked>,
    /// Loaded once for v9+ packet listeners. No guest pointers escape the call.
    packet_filters: OnceLock<packet_filters::Selections>,
    /// What came after the module and was left out of a call, each logged once.
    left_out: Mutex<HashSet<&'static str>>,
    stopped: AtomicBool,
    clipboard: AtomicBool,
    clipboard_refused: AtomicBool,
    slots: Mutex<prepared::Slots>,
    /// The shared handlers the game let go of. One thread's own are in its `Local`.
    releases: Releases,
}

/// Handlers the game let go of, for the module to hear at its next call.
#[derive(Default)]
struct Releases {
    any: AtomicBool,
    ids: Mutex<Vec<Id>>,
}
impl Releases {
    fn push(&self, id: Id) {
        // A handler can be dropped by the game while it serves an import.
        if let Ok(mut ids) = self.ids.lock() {
            ids.push(id);
            self.any.store(true, Ordering::Release);
        }
    }
    fn any(&self) -> bool {
        self.any.load(Ordering::Acquire)
    }
    #[cold]
    fn take(&self) -> Vec<Id> {
        self.ids.lock().map_or_else(
            |_| Vec::new(),
            |mut ids| {
                self.any.store(false, Ordering::Release);
                std::mem::take(&mut *ids)
            },
        )
    }
}

/// One module's state on one thread.
#[derive(Default)]
struct Local {
    cx: Cx,
    /// Buffers no call is using, one pair per call depth reached.
    #[expect(
        clippy::vec_box,
        reason = "a call takes its pair by pointer instead of moving both writers"
    )]
    spare: Vec<Box<Buffers>>,
    /// Gone with the thread, as the module's own table of them is.
    releases: Arc<Releases>,
}
/// What one call writes to, boxed so that a call moves a pointer.
struct Buffers {
    args: Writer,
    reply: Writer,
}
/// One call in progress: what its imports are served from.
struct Call {
    local: *mut Local,
    buffers: *mut Buffers,
}
/// A `Local` at one address for the life of its thread, whatever the list of them does.
struct Pinned(*mut Local);
impl Drop for Pinned {
    fn drop(&mut self) {
        // SAFETY: from `Box::into_raw` in `local`, dropped once, with no call left on the thread.
        drop(unsafe { Box::from_raw(self.0) });
    }
}
thread_local! {
    // Resource ids are per thread: a module may not reuse another thread's or serve a stale call.
    static LOCALS:RefCell<Vec<(usize,Pinned)>>=const { RefCell::new(Vec::new()) };
    static ACTIVE:Cell<Option<(u64,*mut Call)>>=const {Cell::new(None)};
    static DEPTH:Cell<usize>=const {Cell::new(0)};
}
/// A number no other call of any thread has. A thread takes them in blocks, so that threads do not
/// share a counter at each call.
fn next_token() -> Result<u64, &'static str> {
    const BLOCK: u64 = 1 << 16;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    thread_local!(static MINE: Cell<(u64, u64)> = const { Cell::new((0, 0)) });
    let (mut token, mut end) = MINE.get();
    if token == end {
        token = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(BLOCK)
            })
            .map_err(|_| "token exhaustion")?;
        end = token + BLOCK;
    }
    MINE.set((token + 1, end));
    Ok(token)
}
/// The game asks a handler something while it serves the module's own call, as when a registration
/// reads what it was given. Calls nest that way up to here, short of the stack's end.
const MAX_DEPTH: usize = 16;

/// `None` while the thread ends: something it still drops can call a module.
fn local(key: usize) -> Option<*mut Local> {
    LOCALS
        .try_with(|locals| {
            let mut locals = locals.borrow_mut();
            if let Some((_, local)) = locals.iter().find(|(k, _)| *k == key) {
                return local.0;
            }
            let local = Box::into_raw(Box::default());
            locals.push((key, Pinned(local)));
            local
        })
        .ok()
}

/// The module with the most calls in progress on this thread, `caller` when none has more: the one
/// that nests without end. A module it reaches on the way did nothing wrong.
fn most_nested(caller: &Module) -> Module {
    LOCALS.with_borrow(|locals| {
        let calls = |local: *mut Local| {
            // SAFETY: only this thread reaches its `Local`s, each alive in the list.
            unsafe { (*local).cx.frames.len() }
        };
        let own = locals.iter().find(|(key, _)| *key == caller.key());
        let own = own.map_or(0, |(_, local)| calls(local.0));
        let most = locals.iter().max_by_key(|(_, local)| calls(local.0));
        match most {
            // SAFETY: a call in progress keeps its module borrowed.
            Some((_, local)) if calls(local.0) > own => unsafe { (*(*local.0).cx.module).clone() },
            _ => caller.clone(),
        }
    })
}

/// Puts back what a call replaced.
struct Scope {
    call: *mut Call,
    module: *const Module,
    active: Option<(u64, *mut Call)>,
    /// The profiler scopes the module opens during the call come after this one.
    scopes: u64,
}
impl Drop for Scope {
    fn drop(&mut self) {
        GameScopes::close_since(self.scopes);
        ACTIVE.set(self.active);
        DEPTH.set(DEPTH.get() - 1);
        // SAFETY: the call outlives its scope, and nothing it lent is in use once it returned.
        unsafe {
            let Call { local, buffers } = &*self.call;
            let (local, buffers) = (&mut **local, Box::from_raw(*buffers));
            local.cx.frames.pop();
            local.cx.module = self.module;
            // A panic can leave a writer inside a value, at a depth `clear` doesn't reset.
            if !thread::panicking() {
                local.spare.push(buffers);
            }
        }
    }
}

impl Module {
    /// # Safety
    /// The library must be a trusted, verified, process-lifetime native module
    /// implementing the synchronous horizon_native_bridge_v1 contract.
    pub unsafe fn attach(
        library: &'static libloading::Library,
        manifest: &[u8],
        id: &str,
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
        Self::connect(d, manifest, id)
    }

    /// Attaches the module that answered `d`.
    fn connect(d: Descriptor, manifest: &[u8], id: &str) -> Result<Self, String> {
        let accepted = link::accept(&d, manifest_id(manifest))?;
        static NEXT_MODULE: AtomicUsize = AtomicUsize::new(1);
        let key = NEXT_MODULE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "instance exhaustion")?;
        let mut module = Self {
            inner: Arc::new(Instance {
                key,
                id: id.into(),
                invoke: accepted.invoke,
                revision: d.revision,
                linked: OnceLock::new(),
                packet_filters: OnceLock::new(),
                left_out: Mutex::default(),
                stopped: AtomicBool::new(false),
                clipboard: AtomicBool::new(false),
                clipboard_refused: AtomicBool::new(false),
                slots: Mutex::default(),
                releases: Releases::default(),
            }),
            subscribed: &[],
            listeners: &[],
        };
        let catalog: wire::CallsAnswer = module.load(wire::CALLS, |_| {}, |r| r.take())?;
        let linked = accepted.game.link(catalog, accepted.prepared_apart)?;
        module
            .inner
            .linked
            .set(linked)
            .map_err(|_| "module already linked")?;
        let names: wire::SubscribedAnswer =
            module.load(boundary::SUBSCRIBED, |_| {}, |r| r.take())?;
        let needs_filters = d.revision >= packet_filters::SINCE
            && names.iter().any(|(name, ..)| {
                matches!(
                    name.as_str(),
                    "client_packet_body" | "serverbound_packet_body"
                )
            });
        let mut listeners = Vec::new();
        for (name, priority, receive_cancelled) in names {
            let hook = checked_hook(&module, "Hooks", &name)?;
            listeners.push(Listener {
                hook: Some(hook),
                priority,
                receive_cancelled,
            });
        }
        // Complete every fallible guest read before publishing any static metadata.
        let filters = if needs_filters {
            // A malformed/refused answer must never broaden a selected listener to all packets.
            Some(
                module
                    .load(packet_filters::QUERY, |_| {}, packet_filters::read)
                    .map_err(|why| format!("invalid native packet-body selection: {why}"))?,
            )
        } else {
            None
        };
        let (hooks, selections) = metadata::retain(listeners, filters)?;
        if let Some(selections) = selections {
            // The private instance is new, and this is its only metadata installation.
            module
                .inner
                .packet_filters
                .set(selections)
                .map_err(|_| "native packet-body selections already linked")?;
        }
        module.subscribed = hooks.subscribed;
        module.listeners = hooks.listeners;
        Ok(module)
    }

    pub(crate) fn selected_client_packets(&self) -> Option<&[String]> {
        self.inner.packet_filters.get()?.client.as_deref()
    }

    pub(crate) fn selected_serverbound_packets(&self) -> Option<&'static [&'static str]> {
        self.inner.packet_filters.get()?.serverbound
    }

    /// Gives the module the game's packages in dispatch order, which its `mods()` answers with.
    /// Once, before its first hook: a module keeps the first list it gets.
    pub fn initialize(&self, packages: &[mod_api::PackageInfo]) -> Result<(), String> {
        // Not when it is attached: the game has no log yet then.
        if let Some(linked) = self.inner.linked.get() {
            linked.report(self.mod_id());
        }
        self.load(wire::INIT, |w| w.put(packages), |_| Ok(()))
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

    /// Lets the module use the clipboard, which its manifest asked for: without it a read answers
    /// `None` and a write `false`.
    pub fn allow_clipboard(&self) {
        self.inner.clipboard.store(true, Ordering::Release);
    }
    /// Whether the module may use the clipboard. The first refusal is logged, for its author.
    pub(crate) fn permits_clipboard(&self) -> bool {
        let permitted = self.inner.clipboard.load(Ordering::Acquire);
        if !permitted && !self.inner.clipboard_refused.swap(true, Ordering::AcqRel) {
            log::warn!(
                "native module {} has no clipboard access: add \"clipboard\" to its manifest's capabilities",
                self.mod_id()
            );
        }
        permitted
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

    pub(crate) fn wire_revision(&self) -> u32 {
        self.inner.revision
    }
    /// Logs once that the module was not given `what`, which came after it.
    fn left_out(&self, what: &'static str) {
        if (self.inner.left_out.lock()).is_ok_and(|mut known| known.insert(what)) {
            log::warn!(
                "native module {}: `{what}` is newer than the mod, so it is not told of it",
                self.mod_id()
            );
        }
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
            self.let_go();
            return None;
        }
        let local = local(self.key())?;
        let depth = DEPTH.get();
        if depth == MAX_DEPTH {
            most_nested(self).stop("its calls nested too deep");
            return None;
        }
        match (self.inner.linked.get()).and_then(|linked| linked.unanswered(id)) {
            None => {}
            // Added after the mod was built: it has none, which is no failure.
            Some(Unanswered::Missing) => return None,
            Some(Unanswered::Changed(name)) => {
                // A mod is asked first which hooks these traits' handlers have, so it has not
                // this one. Any other callback is one the mod gave.
                let owner = name.split_once("::").map_or(name, |(owner, _)| owner);
                if link::is_subscription_query(name) || !boundary::SUBSCRIBING.contains(&owner) {
                    self.stop(&changed(name));
                }
                return None;
            }
        }
        let frame = frame.for_revision(self.inner.revision);
        let result = (|| {
            let token = next_token()?;
            let mut releases = Vec::new();
            // SAFETY: as below, for the read of one field.
            let own = unsafe { &(*local).releases };
            if self.inner.releases.any() || own.any() {
                releases = self.inner.releases.take();
                releases.append(&mut own.take());
            }
            // SAFETY: `frame` outlives `_scope`, which takes it back out. Only this thread reaches
            // `local`, and an outer call of the module keeps raw pointers into it, not borrows,
            // while the game runs.
            let (buffers, module) = unsafe {
                let local = &mut *local;
                local.cx.frames.push(&raw const frame);
                let new = || {
                    let writer = || Writer::for_revision(self.inner.revision);
                    Box::new(Buffers {
                        args: writer(),
                        reply: writer(),
                    })
                };
                (
                    (local.spare.pop()).unwrap_or_else(new),
                    std::mem::replace(&mut local.cx.module, self),
                )
            };
            let mut call = Call {
                local,
                // `_scope` takes it back.
                buffers: Box::into_raw(buffers),
            };
            let call = std::ptr::from_mut(&mut call);
            DEPTH.set(depth + 1);
            let _scope = Scope {
                call,
                module,
                active: ACTIVE.replace(Some((token, call))),
                scopes: GameScopes::mark(),
            };
            // SAFETY: Scope restores the frame after the resource codec drops.
            let _resources =
                unsafe { boundary::resource_scope(std::ptr::addr_of_mut!((*local).cx), true) };
            // SAFETY: the args are lent to the module until it returns; what it calls meanwhile
            // borrows only the reply and the context.
            unsafe {
                if !releases.is_empty() {
                    (*(*call).buffers).args.clear();
                    (*(*call).buffers).args.put(&releases);
                    let result = invoke(
                        self.inner.invoke,
                        token,
                        wire::RELEASE,
                        &(*(*call).buffers).args,
                    )?;
                    if result.len != 0 {
                        return Err("invalid release reply");
                    }
                }
                (*(*call).buffers).args.clear();
                if let Some(h) = handler {
                    (*(*call).buffers).args.put(&h);
                }
                args(&mut (*(*call).buffers).args);
                if let Some(what) = (*(*call).buffers).args.take_left_out() {
                    self.left_out(what);
                }
                if let Some(WireError::Newer(what)) = (*(*call).buffers).args.error() {
                    self.left_out(what);
                    return Ok(None);
                }
                let output = invoke(self.inner.invoke, token, id, &(*(*call).buffers).args)?;
                #[cfg(feature = "trace")]
                trace::callback(self.mod_id(), id, &output);
                let bytes = output.read().map_err(|_| "bad reply")?;
                let mut reader = Reader::for_revision(bytes, self.inner.revision);
                let result = decode(&mut reader).map_err(|_| "invalid reply")?;
                if !reader.rest().is_empty() {
                    return Err("trailing reply");
                }
                Ok(Some(result))
            }
        })();
        match result {
            Ok(value) => {
                // A call nested in this one can have stopped the module.
                if self.is_stopped() {
                    self.let_go();
                }
                value
            }
            Err(reason) => {
                self.stop(&format!("at {id:#x}: {reason}"));
                None
            }
        }
    }

    /// Calls the module no more. The others go on.
    fn stop(&self, why: &str) {
        if !self.inner.stopped.swap(true, Ordering::AcqRel) {
            log::error!("native module {} stopped: {why}", self.mod_id());
        }
        self.let_go();
    }

    /// Drops what a stopped module held of the game's on this thread, once none of its calls runs.
    fn let_go(&self) {
        let Some(local) = local(self.key()) else {
            return;
        };
        // SAFETY: only this thread reaches `local`, and no call of the module is in progress.
        // What is taken drops after the borrow: a drop can come back here.
        let held = unsafe {
            if !(*local).cx.frames.is_empty() {
                return;
            }
            std::mem::take(&mut (*local).cx.held)
        };
        drop(held);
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
        let (active, call) = ACTIVE.get().ok_or(BAD_CALL)?;
        if token != active || out.is_null() {
            return Err(BAD_CALL);
        }
        struct Restore(u64, *mut Call);
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.set(Some((self.0, self.1)));
            }
        }
        ACTIVE.set(None);
        let _restore = Restore(token, call);
        // SAFETY: synchronous callback on the thread with the matching live token.
        // Only the context and reply may be borrowed. The input writer is still lent.
        unsafe {
            let cx = std::ptr::addr_of_mut!((*(*call).local).cx);
            let reply = &mut (*(*call).buffers).reply;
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
                let linked = module.inner.linked.get().ok_or(BAD_CALL)?;
                let id = linked.import(ordinal).map_err(|stale| {
                    if let Some(name) = stale {
                        module.stop(&changed(name));
                    }
                    BAD_CALL
                })?;
                let _resources = boundary::serving_scope(cx);
                boundary::serve(id, cx, bytes, reply).map_err(|_| REFUSED)?;
                #[cfg(feature = "trace")]
                trace::import(id, reply.bytes());
            }
            if let Some(what) = reply.take_left_out() {
                module.left_out(what);
            }
            if let Some(error) = reply.error() {
                log::error!("native module {}: {error}", module.mod_id());
                return Err(REFUSED);
            }
            out.write_unaligned(Bytes::new(reply.bytes())?);
        }
        Ok(())
    })
}

/// Why a call the game changed since the mod was built stops the mod.
fn changed(name: &str) -> String {
    format!("this game changed or removed `{name}` since the mod was built: rebuild the mod")
}

fn checked_hook(module: &Module, owner: &str, name: &str) -> Result<HookId, String> {
    let key = format!("{owner}::{name}");
    let linked = module.inner.linked.get().ok_or("unlinked native module")?;
    let known = boundary::export_id(owner, name)
        .filter(|id| boundary::EXPORT_NAMES.iter().any(|(known, _)| known == id));
    if boundary::UNSUPPORTED_EXPORTS.contains(&key.as_str())
        || !known.is_some_and(|id| linked.unanswered(id).is_none())
    {
        return Err(changed(&key));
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
    /// A handler only its own thread may call or drop.
    pub(crate) fn new(module: &Module, index: Id) -> Self {
        // SAFETY: only this thread reaches its `Local`, and this reads one field of it.
        let releases = local(module.key()).map_or_else(Weak::new, |local| unsafe {
            Arc::downgrade(&(*local).releases)
        });
        Self::bound(module, index, Some((thread::current().id(), releases)))
    }
    /// A handler of a `Send + Sync` trait, for any thread.
    pub(crate) fn shared(module: &Module, index: Id) -> Self {
        Self::bound(module, index, None)
    }
    fn bound(module: &Module, index: Id, thread: Option<(ThreadId, Weak<Releases>)>) -> Self {
        Self {
            index,
            module: Bound {
                instance: module.clone(),
                thread,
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
        let checked = match checked {
            Ok(checked) => checked,
            Err(why) => {
                self.module.instance.stop(&why);
                return &[];
            }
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
        match &self.module.thread {
            None => self.module.instance.inner.releases.push(self.index),
            // The module's own handler went with its thread.
            Some((_, thread)) => {
                if let Some(releases) = thread.upgrade() {
                    releases.push(self.index);
                }
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Bound {
    instance: Module,
    thread: Option<(ThreadId, Weak<Releases>)>,
}
impl Bound {
    fn current(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|(thread, _)| *thread == thread::current().id())
    }
    pub(crate) fn wire_revision(&self) -> u32 {
        self.instance.wire_revision()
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
            self.instance
                .stop("a handler was used off its owning thread");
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
        if answer == Some(token) {
            return Some(token);
        }
        if answer.is_some() {
            self.instance
                .stop("it prepared another slot than it was given");
        }
        // The module has nothing to release: it refused, was stopped or was not reached.
        let mut slots = self.instance.inner.slots.lock().unwrap();
        slots.release(token.0, token.1);
        slots.finish_release(token.0);
        None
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
