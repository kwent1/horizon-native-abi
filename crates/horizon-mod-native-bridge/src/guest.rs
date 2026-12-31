use super::*;

#[cfg(panic = "abort")]
compile_error!("a native mod must be built with panic = \"unwind\": its panics stop at the bridge");

use std::cell::Cell;
use wire::guest as sdk;

thread_local! {
    static ACTIVE: Cell<Option<(u64,Serve)>> = const { Cell::new(None) };
}

/// The call this one is nested in, when the game asks a handler something while it serves the
/// module's own call.
struct Outer(Option<(u64, Serve)>);
impl Drop for Outer {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

fn exchange(id: u32, input: &[u8], out: &mut Vec<u8>) {
    with_reply(id, input, |bytes| out.extend_from_slice(bytes));
}

fn scalar(id: u32, out: &mut [u8]) -> usize {
    with_reply(id, &[], |bytes| {
        out[..bytes.len()].copy_from_slice(bytes);
        bytes.len()
    })
}

fn with_reply<T>(id: u32, input: &[u8], read: impl FnOnce(&[u8]) -> T) -> T {
    let (token, serve) = ACTIVE
        .get()
        .expect("the game can be called only inside one of the mod's hooks");
    let args = Bytes::new(input).expect("native input too large");
    let mut result = Bytes::default();
    // SAFETY: the active host lends its entry and response until the next import.
    let status = unsafe { serve(token, id, args, &mut result) };
    assert_eq!(status, 0, "native host refused import {id}");
    // SAFETY: copy immediately, without calling the host again.
    read(unsafe { result.read() }.expect("invalid native result"))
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
        // SAFETY: input is lent for this call. The SDK slot is guest owned and disjoint.
        let bytes = unsafe { input.read()? };
        let dst = sdk::input(bytes.len());
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len()) };
        let (data, len) = sdk::run(id);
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
        sdk::install_native(Box::leak(hooks()), exchange, scalar, || {
            ACTIVE.get().is_some()
        });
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
