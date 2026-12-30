//! Pinned native SDK registration for the frame comparison.
use mod_api::__private::native::{BuiltMod, NativeMod};
use mod_api::{ClientHost, Flow, Hooks, ModEntry, RenderFrameEvent, Side};

#[path = "../../crates/horizon-mod-native-c/examples/frame/workload.rs"]
mod workload;

struct Probe;

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        workload::run(host)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_native_build() -> *const std::ffi::c_char {
    concat!(env!("FRAME_IDENTITY"), "\0").as_ptr().cast()
}

#[unsafe(no_mangle)]
pub fn horizon_native_mod_v1() -> &'static NativeMod {
    static MOD: NativeMod = NativeMod {
        built: &[BuiltMod {
            id: "fixture",
            version: "1.0.0",
            side: Side::Client,
        }],
        entries: || vec![ModEntry::new("fixture", Box::new(Probe))],
        slots: Vec::new,
        installs: Vec::new,
    };
    &MOD
}
