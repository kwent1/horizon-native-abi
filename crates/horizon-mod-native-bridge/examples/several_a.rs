//! The first of three mods for one game (`shared/several.rs`): it hears a chat line first, and
//! cancels it, fails on it or calls the game back from it when the line says so.
#[path = "shared/several.rs"]
mod several;
use mod_api::*;

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn component_types(&self, context: &RegistrationContext, event: &mut ComponentTypesEvent) {
        event.types.push(several::packages("several_a", context));
    }
    #[listener(priority = 10)]
    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent) {
        several::files("several_a", event);
    }
    #[listener(priority = 10)]
    fn client_chat_received(
        &self,
        host: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent,
    ) -> Flow {
        let line = several::sign(event, "a");
        if line.contains("nest") {
            // The test's game shows another line before it answers.
            host.is_paused();
        }
        assert!(!line.contains("fail"), "asked to fail");
        if line.contains("stop") {
            return Flow::Cancel;
        }
        Flow::Continue
    }
    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientHost,
        event: &mut AddClientReloadListenersEvent,
    ) {
        several::listen("several_a", event);
    }
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        several::says(host, "several_a");
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/several_a.toml"));
