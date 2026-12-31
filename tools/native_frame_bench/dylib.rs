//! Pinned native SDK registration for the frame comparison.
use mod_api::__private::native::{BuiltMod, NativeMod};
use mod_api::{ClientHost, Flow, Hooks, ModEntry, RenderFrameEvent, Side};

#[path = "../../crates/horizon-mod-native-c/examples/frame/workload.rs"]
mod workload;

#[path = "../../crates/horizon-mod-native-c/examples/frame/proximity.rs"]
mod proximity;

struct Probe;

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        static ENTITIES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENTITIES.get_or_init(|| std::env::var_os("HORIZON_ENTITY_BATCH").is_some()) {
            return workload::run(host);
        }
        let Some(level) = host.level("minecraft:overworld") else {
            return Flow::Cancel;
        };
        static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let legacy = *LEGACY.get_or_init(|| std::env::var_os("HORIZON_ENTITY_LEGACY").is_some());
        proximity::watch(|min, max, emit| {
            if !legacy {
                let Some((count, ids)) = host.client_entity_batch(level, min.into(), max.into())
                else {
                    return false;
                };
                let Some(rows) = ids.get(..count as usize) else {
                    return false;
                };
                for &id in rows {
                    emit(id);
                }
                return true;
            }
            let Some(rows) = level.entities_in(host, min, max) else {
                return false;
            };
            for row in rows {
                emit(row.id());
            }
            true
        })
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
