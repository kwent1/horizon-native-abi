//! The same mod source is built for the exact pinned Rust SDK or as a generated ABI guest.
#[path = "shared/sided.rs"]
mod sided;
use mod_api::*;

struct Probe(sided::State);
impl Default for Probe {
    fn default() -> Self {
        Self(sided::State::new("sided_server"))
    }
}

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        self.0.register(registrar, None);
    }
    fn server_started(&self, _: &mut dyn ServerHost, event: &mut ServerStartedEvent) {
        self.0.started(event.dedicated);
    }
    fn server_stopping(&self, _: &mut dyn ServerHost, _: &mut ServerStoppingEvent) {
        self.0.stopping();
    }
    fn player_save_to_file(&self, _: &mut dyn ServerHost, event: &mut PlayerSaveToFileEvent<'_>) {
        self.0.save(event);
    }
    fn player_load_from_file(
        &self,
        _: &mut dyn ServerHost,
        event: &mut PlayerLoadFromFileEvent<'_>,
    ) {
        self.0.load(event);
    }
    fn add_server_reload_listeners(
        &self,
        _: &dyn Host,
        event: &mut AddServerReloadListenersEvent<'_>,
    ) {
        self.0.add_reload(event);
    }
}

#[cfg(feature = "guest")]
horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/sided_server.toml"));
