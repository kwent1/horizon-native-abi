//! The second of three mods for one game (`shared/several.rs`): it asks for nothing special.
#[path = "shared/several.rs"]
mod several;
use mod_api::*;

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn component_types(&self, context: &RegistrationContext, event: &mut ComponentTypesEvent) {
        event.types.push(several::packages("several_b", context));
    }
    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent) {
        several::files("several_b", event);
    }
    fn client_chat_received(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent,
    ) -> Flow {
        several::sign(event, "b");
        Flow::Continue
    }
    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientHost,
        event: &mut AddClientReloadListenersEvent,
    ) {
        several::listen("several_b", event);
    }
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        several::says(host, "several_b");
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/several_b.toml"));
