//! The third of three mods for one game (`shared/several.rs`): it hears a chat line last, a
//! cancelled one too, and brings it back when the line says so.
#[path = "shared/several.rs"]
mod several;
use mod_api::*;

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn component_types(&self, context: &RegistrationContext, event: &mut ComponentTypesEvent) {
        event.types.push(several::packages("several_c", context));
    }
    #[listener(priority = -10)]
    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent) {
        several::files("several_c", event);
    }
    #[listener(priority = -10, receive_cancelled)]
    fn client_chat_received(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent,
    ) -> Flow {
        if several::sign(event, "c").contains("back") {
            event.cancelled = false;
        }
        Flow::Continue
    }
    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientHost,
        event: &mut AddClientReloadListenersEvent,
    ) {
        several::listen("several_c", event);
    }
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        several::says(host, "several_c");
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/several_c.toml"));
