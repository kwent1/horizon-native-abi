//! The same mod source is built for the exact pinned Rust SDK or as a generated ABI guest.
#[path = "shared/sided.rs"]
mod sided;
use mod_api::*;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

struct Probe {
    server: sided::State,
    client: Arc<AtomicU32>,
}
impl Default for Probe {
    fn default() -> Self {
        Self {
            server: sided::State::new("sided_both"),
            client: Default::default(),
        }
    }
}

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        self.server.register(registrar, Some(self.client.clone()));
    }
    fn server_started(&self, _: &mut dyn ServerHost, event: &mut ServerStartedEvent) {
        self.server.started(event.dedicated);
    }
    fn server_stopping(&self, _: &mut dyn ServerHost, _: &mut ServerStoppingEvent) {
        self.server.stopping();
    }
    fn player_save_to_file(&self, _: &mut dyn ServerHost, event: &mut PlayerSaveToFileEvent<'_>) {
        self.server.save(event);
    }
    fn player_load_from_file(
        &self,
        _: &mut dyn ServerHost,
        event: &mut PlayerLoadFromFileEvent<'_>,
    ) {
        self.server.load(event);
    }
    fn add_server_reload_listeners(
        &self,
        _: &dyn Host,
        event: &mut AddServerReloadListenersEvent<'_>,
    ) {
        self.server.add_reload(event);
    }

    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        host.set_hud_mode(HudMode::AllVisible);
    }
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        // The client renders only after the server's reply reaches its own handler.
        if self.client.load(Ordering::Relaxed) >= 100 && host.hud_mode() == HudMode::AllVisible {
            Flow::Continue
        } else {
            Flow::Cancel
        }
    }
}

#[cfg(feature = "guest")]
horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/sided_both.toml"));
