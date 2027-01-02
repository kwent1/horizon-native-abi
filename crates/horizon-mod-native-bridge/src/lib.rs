//! Experimental native transport over Horizon's generated mod API.
//! No Rust values, references or allocators are shared between images.
#![cfg(not(target_arch = "wasm32"))]
// Without a side there is nothing to link, as in a build of the whole workspace.
#![cfg_attr(
    not(any(feature = "guest", feature = "host")),
    expect(dead_code, unused_imports, reason = "only a side uses them")
)]
use mod_api::wire;
#[cfg(any(feature = "guest", feature = "host"))]
mod packet_filters;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[cfg(feature = "guest")]
#[doc(hidden)]
pub mod guest;
#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
use host::{
    CallClass, Handler as WasmHandler, Module as WasmMod, NoAnswer, call_refused, wasm_call_refusal,
};
#[cfg(feature = "host")]
pub use host::{Module, inventory};
#[cfg(feature = "host")]
#[doc(hidden)]
pub mod conformance;
#[cfg(feature = "host")]
#[allow(dead_code, unused, unsafe_op_in_unsafe_fn, clippy::all)]
mod boundary {
    include!(concat!(env!("OUT_DIR"), "/native.rs"));
}
#[cfg(feature = "host")]
#[path = "../../horizon-mod-wasm/src/prepared.rs"]
mod prepared;

/// The compiler's actual target, kept for the experimental directory and Rust build identities.
pub const TARGET: &str = env!("BRIDGE_TARGET");
/// The stable generated C ABI package platform, not an exact Rust compiler identity.
pub const PACKAGE_TARGET: &str = env!("BRIDGE_PACKAGE_TARGET");
pub const VERSION: u32 = 1;
const BAD_CALL: i32 = -1;
const PANIC: i32 = -2;
const REFUSED: i32 = -3;
const MAX_BYTES: usize = 64 << 20;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Bytes {
    data: *const u8,
    len: u32,
}

impl Bytes {
    fn new(bytes: &[u8]) -> Result<Self, i32> {
        if bytes.len() > MAX_BYTES {
            return Err(BAD_CALL);
        }
        Ok(Self {
            data: bytes.as_ptr(),
            len: bytes.len() as u32,
        })
    }

    /// The sender keeps the buffer readable for the whole synchronous read.
    unsafe fn read(&self) -> Result<&[u8], i32> {
        if self.len == 0 {
            return Ok(&[]);
        }
        if self.data.is_null() || self.len as usize > MAX_BYTES {
            return Err(BAD_CALL);
        }
        // SAFETY: the caller supplies this non-null, bounded input.
        Ok(unsafe { std::slice::from_raw_parts(self.data, self.len as usize) })
    }
}

type Serve = unsafe extern "C" fn(u64, u32, Bytes, *mut Bytes) -> i32;
type Invoke = unsafe extern "C" fn(u64, Option<Serve>, u32, Bytes, *mut Bytes) -> i32;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Descriptor {
    size: u32,
    version: u32,
    target: u64,
    core: u64,
    revision: u32,
    reserved: u32,
    manifest: u64,
    invoke: Option<Invoke>,
}

#[cfg(any(feature = "guest", all(feature = "host", test)))]
impl Descriptor {
    fn new(manifest: u64, invoke: Option<Invoke>) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            version: VERSION,
            target: wire::layout_name(PACKAGE_TARGET),
            core: mod_api::native_core_layout(),
            revision: wire::REVISION,
            reserved: 0,
            manifest,
            invoke,
        }
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Bytes>() == 16);
    assert!(size_of::<Descriptor>() == 48);
    assert!(std::mem::offset_of!(Descriptor, invoke) == 40);
};

/// Identity of the exact package manifest, independent of the DLL digest.
pub const fn manifest_id(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u64).wrapping_mul(0x100000001b3);
        i += 1;
    }
    hash
}

fn contain(f: impl FnOnce() -> Result<(), i32>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(code)) => code,
        Err(payload) => {
            // An arbitrary panic payload can itself panic on drop.
            std::mem::forget(payload);
            PANIC
        }
    }
}
