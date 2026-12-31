//! Exact-SDK Rust control for the sided package fixture; built by native_abi_package.py.
//! The two ordinary mod sources are exactly the ones used in the generated ABI guests.
#[path = "../../crates/horizon-mod-native-bridge/examples/sided_both.rs"]
mod both;
#[path = "../../crates/horizon-mod-native-bridge/examples/sided_server.rs"]
mod server;
use mod_api::{
    __private::native::{BuiltMod, NativeMod},
    ModEntry, Side,
};

#[unsafe(no_mangle)]
pub extern "C" fn horizon_native_build() -> *const std::ffi::c_char {
    concat!(env!("HORIZON_SIDED_IDENTITY"), "\0")
        .as_ptr()
        .cast()
}

#[unsafe(no_mangle)]
pub fn horizon_native_mod_v1() -> &'static NativeMod {
    static MOD: NativeMod = NativeMod {
        built: &[
            BuiltMod {
                id: "sided_server",
                version: "1.0.0",
                side: Side::Server,
            },
            BuiltMod {
                id: "sided_both",
                version: "1.0.0",
                side: Side::Both,
            },
        ],
        entries: || {
            vec![
                ModEntry::new("sided_server", server::hooks()),
                ModEntry::new("sided_both", both::hooks()),
            ]
        },
        slots: Vec::new,
        installs: Vec::new,
    };
    &MOD
}
