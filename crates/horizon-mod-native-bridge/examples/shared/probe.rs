//! Unchanged mod code shared between the native builds.
use mod_api::{
    ClientHost, ClientSetupEvent, ClientTickPostEvent, Flow, Hooks, HudMode, RenderFrameEvent,
};

#[derive(Default)]
struct Probe;

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        if matches!(host.hud_mode(), HudMode::NoHud) {
            host.set_hud_mode(HudMode::AllVisible);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        if host.debug_overlay_visible() && !host.is_paused() {
            host.set_hud_mode(HudMode::NoHud);
        }
    }

    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        let Some(level) = host.level("minecraft:overworld") else {
            return Flow::Cancel;
        };
        let Some((n, ids)) =
            host.client_entity_batch(level, (113.0, 83.5, 53.0), (137.0, 86.0, 65.0))
        else {
            return Flow::Cancel;
        };
        if n != 32
            || ids[..32]
                .iter()
                .enumerate()
                .any(|(i, &id)| id == 0 || ids[..i].contains(&id))
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }
}
