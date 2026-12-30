extern crate horizon_mod_native_c as mod_api;
use mod_api::{ClientHost, Flow, Hooks, RenderFrameEvent};

#[path = "frame/workload.rs"]
mod workload;

struct Probe;

impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        workload::run(host)
    }
}

mod_api::export!(render_frame, Probe, include_bytes!("frame/manifest.toml"));
