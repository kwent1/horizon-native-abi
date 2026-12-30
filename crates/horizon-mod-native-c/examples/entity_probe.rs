extern crate horizon_mod_native_c as mod_api;
use mod_api::{ClientHost, Flow, Hooks, RenderFrameEvent};

#[path = "frame/proximity.rs"]
mod proximity;

struct Probe;

impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        proximity::watch(|min, max, emit| {
            let Some(batch) = host.overworld_entities_in(min, max) else {
                return false;
            };
            for row in batch.rows() {
                emit(row.id);
            }
            true
        })
    }
}

mod_api::export!(entities, Probe, include_bytes!("frame/manifest.toml"));
