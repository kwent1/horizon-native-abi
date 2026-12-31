//! Experimental full-game benchmark guest. Never install into a regular profile.
#[path = "../../../tools/native_frame_bench/abi_workload.rs"]
mod workload;

use mod_api::{ClientHost, Flow, Hooks, RenderFrameEvent};

#[derive(Default)]
struct Probe;

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        workload::run(host)
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/frame-manifest.toml"));
