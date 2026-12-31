//! Opt-in C transport. Game values never cross this boundary by Rust layout.
use serde::{Deserialize, Serialize};
use std::{mem::size_of, panic::AssertUnwindSafe};

mod entities;
pub use entities::{
    Bounds, EntityBatch, EntityHost, EntityIds, EntityRow, IdHost, Query, QueryIds, TOO_MANY,
};

include!(concat!(env!("OUT_DIR"), "/api.rs"));

pub const MAJOR: u16 = 1;
pub const MINOR: u16 = 0;
pub const INVALID_HANDLE: i32 = -1;
pub const BAD_ABI: i32 = -2;
pub const PANIC: i32 = -3;
pub const BAD_TAG: i32 = -4;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Header {
    pub size: u32,
    pub major: u16,
    pub minor: u16,
    pub core: u64,
    pub target: u64,
}

impl Header {
    pub const fn for_type<T>() -> Self {
        Self {
            size: size_of::<T>() as u32,
            major: MAJOR,
            minor: MINOR,
            core: CORE,
            target: TARGET_HASH,
        }
    }

    fn check(self, required: u16, available: u16) -> Result<(), &'static str> {
        if self.major != MAJOR || required > available {
            return Err("unsupported ABI version");
        }
        if self.core != CORE {
            return Err("core fingerprint");
        }
        if self.target != TARGET_HASH {
            return Err("descriptor target");
        }
        Ok(())
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[repr(C)]
pub struct Item {
    pub id: u64,
    pub signature: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub target: String,
    pub sha256: String,
    pub major: u16,
    pub minor: u16,
    pub core: u64,
    pub hook: Item,
    pub call: Item,
}

impl Record {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.target != TARGET {
            return Err("binary target");
        }
        if self.major != MAJOR || self.minor > MINOR {
            return Err("unsupported ABI version");
        }
        if self.core != CORE {
            return Err("core fingerprint");
        }
        if self.hook != HOOK && self.hook != FRAME_HOOK {
            if self.hook.id == FRAME_HOOK.id {
                return Err("Hooks::render_frame contract");
            }
            return Err("Hooks::client_setup contract");
        }
        if self.call.id == ENTITY_CALL.id {
            return if self.hook == FRAME_HOOK && self.call == ENTITY_CALL {
                Ok(())
            } else {
                Err("LevelRef::entities_in contract")
            };
        }
        if self.call != CALL {
            return Err("ClientHost::hud_mode contract");
        }
        Ok(())
    }
}

pub type Entry = unsafe extern "C" fn(*mut Descriptor, u32) -> i32;
pub type Callback = unsafe extern "C" fn(*const Host, u32, u64) -> i32;
pub type Read = extern "C" fn(u64) -> i32;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Descriptor {
    pub header: Header,
    pub hook: Item,
    pub call: Item,
    pub manifest: u64,
    pub callback: Option<Callback>,
}

impl Descriptor {
    pub fn validate(&self, record: &Record, manifest: u64) -> Result<Callback, &'static str> {
        record.check()?;
        if self.header.size != size_of::<Self>() as u32 {
            return Err("descriptor size");
        }
        self.header.check(self.header.minor, MINOR)?;
        if self.header.minor != record.minor || self.manifest != manifest {
            return Err("descriptor/record mismatch");
        }
        if self.hook != record.hook {
            return Err(if record.hook == FRAME_HOOK {
                "descriptor Hooks::render_frame"
            } else {
                "descriptor Hooks::client_setup"
            });
        }
        if self.call != record.call {
            return Err(if record.call == ENTITY_CALL {
                "descriptor LevelRef::entities_in"
            } else {
                "descriptor ClientHost::hud_mode"
            });
        }
        self.callback.ok_or(if record.hook == FRAME_HOOK {
            "missing render_frame callback"
        } else {
            "missing client_setup callback"
        })
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Host {
    pub header: Header,
    pub call: Item,
    pub read: Option<Read>,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<Header>() == 24 && offset_of!(Header, core) == 8);
    assert!(size_of::<Item>() == 16 && offset_of!(Item, signature) == 8);
    assert!(size_of::<Descriptor>() == 72 && offset_of!(Descriptor, callback) == 64);
    assert!(size_of::<Host>() == 48 && offset_of!(Host, read) == 40);
};

struct Client {
    read: Option<Read>,
    entities: Option<Query>,
    ids: Option<QueryIds>,
    handle: u64,
}

/// Bind the exact package manifest independently of the DLL's SHA-256.
pub const fn manifest_id(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

#[doc(hidden)]
pub fn contain(f: impl FnOnce() -> i32) -> i32 {
    std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        // An arbitrary payload may panic again in Drop.
        std::mem::forget(payload);
        PANIC
    })
}

/// # Safety
/// The table is a readable C prefix of at least the supplied length with valid function
/// pointers. The caller owns it and the handle for this synchronous invocation.
#[doc(hidden)]
pub unsafe fn dispatch(
    table: *const Host,
    bytes: u32,
    handle: u64,
    hooks: &dyn Hooks,
    hook: Item,
) -> i32 {
    if table.is_null() || bytes < size_of::<Host>() as u32 {
        return BAD_ABI;
    }
    // SAFETY: the caller supplies the prefix, whose length was checked above.
    let host = unsafe { table.read_unaligned() };
    if host.header.size < size_of::<Host>() as u32
        || host.header.size > bytes
        || host.header.check(MINOR, host.header.minor).is_err()
        || (host.call != CALL && host.call != ENTITY_CALL)
    {
        return BAD_ABI;
    }
    let entities = if host.call == ENTITY_CALL {
        if hook != FRAME_HOOK
            || host.header.size < size_of::<EntityHost>() as u32
            || host.read.is_some()
        {
            return BAD_ABI;
        }
        // SAFETY: header and available bytes cover the checked extension.
        let Some(query) = (unsafe { table.cast::<EntityHost>().read_unaligned() }).query else {
            return BAD_ABI;
        };
        Some(query)
    } else {
        if host.read.is_none() {
            return BAD_ABI;
        }
        None
    };
    let ids = if entities.is_some() && host.header.size >= size_of::<IdHost>() as u32 {
        let ext = table.cast::<IdHost>();
        // SAFETY: size covers the suffix. Read only its item before treating
        // the following bytes as a pointer with a known signature.
        let call = unsafe { std::ptr::addr_of!((*ext).call).read_unaligned() };
        if call.id == ENTITY_IDS_CALL.id {
            if call != ENTITY_IDS_CALL {
                return BAD_ABI;
            }
            // SAFETY: the trusted table declares the checked query signature.
            let Some(query) = (unsafe { std::ptr::addr_of!((*ext).query_ids).read_unaligned() })
            else {
                return BAD_ABI;
            };
            Some(query)
        } else {
            None
        }
    } else {
        None
    };
    let mut client = Client {
        read: host.read,
        entities,
        ids,
        handle,
    };
    if hook == FRAME_HOOK {
        let mut event = RenderFrameEvent { cancelled: false };
        let flow = hooks.render_frame(&client, &mut event);
        if event.cancelled {
            Flow::Cancel as i32
        } else {
            flow as i32
        }
    } else if hook == HOOK {
        hooks.client_setup(&mut client, &mut ClientSetupEvent);
        0
    } else {
        BAD_ABI
    }
}

/// Export the package's single client listener without linking to the game's Rust ABI.
#[macro_export]
macro_rules! export {
    ($hooks:expr, $manifest:expr) => {
        $crate::export!(@entry HOOK, CALL, $hooks, $manifest);
    };
    (render_frame, $hooks:expr, $manifest:expr) => {
        $crate::export!(@entry FRAME_HOOK, CALL, $hooks, $manifest);
    };
    (entities, $hooks:expr, $manifest:expr) => {
        $crate::export!(@entry FRAME_HOOK, ENTITY_CALL, $hooks, $manifest);
    };
    (@entry $hook:ident, $call:ident, $hooks:expr, $manifest:expr) => {
        #[unsafe(no_mangle)]
        /// # Safety
        /// The host supplies writable descriptor storage of the given capacity.
        pub unsafe extern "C" fn horizon_native_c_v1(
            out: *mut $crate::Descriptor,
            capacity: u32,
        ) -> i32 {
            unsafe extern "C" fn invoke(table: *const $crate::Host, bytes: u32, handle: u64) -> i32 {
                $crate::contain(|| {
                    let hooks = &$hooks;
                    // SAFETY: only called by the trusted host for the duration of the hook.
                    unsafe { $crate::dispatch(table, bytes, handle, hooks, $crate::$hook) }
                })
            }
            if out.is_null() || capacity < std::mem::size_of::<$crate::Descriptor>() as u32 {
                return $crate::BAD_ABI;
            }
            const MANIFEST: u64 = $crate::manifest_id($manifest);
            // SAFETY: the caller provides storage and we checked its capacity.
            unsafe {
                out.write_unaligned($crate::Descriptor {
                    header: $crate::Header::for_type::<$crate::Descriptor>(),
                    hook: $crate::$hook,
                    call: $crate::$call,
                    manifest: MANIFEST,
                    callback: Some(invoke),
                })
            };
            0
        }
    };
}

#[cfg(test)]
mod tests;
