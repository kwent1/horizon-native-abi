use super::*;

#[cfg(panic = "abort")]
compile_error!("a native mod must be built with panic = \"unwind\": its panics stop at the bridge");

use std::{cell::Cell, sync::OnceLock};
use wire::guest as sdk;

thread_local! {
    static ACTIVE: Cell<Option<(u64,Serve)>> = const { Cell::new(None) };
}

// The owning SDK installed these exact hooks, including its macro-generated listener filters.
// Query the metadata only when the host found a subscribed packet-body listener.
static HOOKS: OnceLock<&'static dyn mod_api::Hooks> = OnceLock::new();

#[cold]
fn packet_selections(input: &[u8]) -> Result<Bytes, i32> {
    if !input.is_empty() {
        return Err(BAD_CALL);
    }
    static ANSWER: OnceLock<Result<Vec<u8>, i32>> = OnceLock::new();
    let bytes = ANSWER.get_or_init(|| {
        let hooks = HOOKS.get().ok_or(REFUSED)?;
        packet_filters::encode(
            hooks.client_packet_body_packets(),
            hooks.serverbound_packet_body_packets(),
        )
        .map_err(|_| REFUSED)
    });
    Bytes::new(bytes.as_ref().map_err(|&code| code)?)
}

/// The call this one is nested in, when the game asks a handler something while it serves the
/// module's own call.
struct Outer(Option<(u64, Serve)>);
impl Drop for Outer {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

/// Calls the game and reads its answer where the game wrote it.
fn call(id: u32, input: &[u8], read: &mut dyn FnMut(&[u8])) {
    let active = ACTIVE.get();
    let (token, serve) = active.expect("the game can be called only inside one of the mod's hooks");
    let args = Bytes::new(input).expect("native input too large");
    let mut result = Bytes::default();
    // SAFETY: the active host lends its entry and response until the next import.
    let status = unsafe { serve(token, id, args, &mut result) };
    assert_eq!(status, 0, "native host refused import {id}");
    // The next call overwrites the answer. Until it is read there is no game to call: one more
    // call panics, and a game object dropped meanwhile waits for the next hook.
    let _reading = Outer(active);
    ACTIVE.set(None);
    // SAFETY: the host keeps the answer until its next import, which `ACTIVE` now rules out.
    read(unsafe { result.read() }.expect("invalid native result"));
}

unsafe extern "C" fn invoke(
    token: u64,
    serve: Option<Serve>,
    id: u32,
    input: Bytes,
    out: *mut Bytes,
) -> i32 {
    contain(|| {
        if token == 0 || out.is_null() {
            return Err(BAD_CALL);
        }
        let _outer = Outer(ACTIVE.replace(Some((token, serve.ok_or(BAD_CALL)?))));
        // SAFETY: input is lent for this call, also while the module calls the game.
        let bytes = unsafe { input.read()? };
        if id == packet_filters::QUERY {
            let selections = packet_selections(bytes)?;
            // SAFETY: the checked output slot is writable; the immutable bytes live in this guest.
            unsafe { out.write_unaligned(selections) };
            return Ok(());
        }
        let (data, len) = sdk::run_on(id, bytes);
        if len == wire::REFUSED || len as usize > MAX_BYTES {
            return Err(REFUSED);
        }
        // SAFETY: the caller provides one output slot. The SDK holds the reply
        // until the next call at this depth on this thread.
        unsafe {
            out.write_unaligned(Bytes { data, len });
        }
        Ok(())
    })
}

/// # Safety
/// The loader supplies writable descriptor storage for `capacity` bytes.
pub unsafe fn entry(
    out: *mut Descriptor,
    capacity: u32,
    manifest: u64,
    hooks: fn() -> Box<dyn mod_api::Hooks>,
) -> i32 {
    contain(|| {
        if out.is_null() || capacity < size_of::<Descriptor>() as u32 {
            return Err(BAD_CALL);
        }
        let hooks: &'static dyn mod_api::Hooks = Box::leak(hooks());
        sdk::install_native(hooks, call, || ACTIVE.get().is_some());
        HOOKS.set(hooks).map_err(|_| BAD_CALL)?;
        // SAFETY: the loader supplies descriptor storage of the checked size.
        unsafe { out.write_unaligned(Descriptor::new(manifest, Some(invoke))) };
        Ok(())
    })
}

/// Emitted by a packaging shim alongside the mod's normal `#[horizon_mod]` entry.
#[macro_export]
macro_rules! export {
    ($hooks:path,$manifest:expr) => {
        /// # Safety
        /// The loader must provide a writable descriptor of the advertised capacity.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn horizon_native_bridge_v1(
            out: *mut $crate::Descriptor,
            capacity: u32,
        ) -> i32 {
            const MANIFEST: u64 = $crate::manifest_id($manifest);
            // SAFETY: forwarded from the native entry contract.
            unsafe { $crate::guest::entry(out, capacity, MANIFEST, $hooks) }
        }
    };
}
