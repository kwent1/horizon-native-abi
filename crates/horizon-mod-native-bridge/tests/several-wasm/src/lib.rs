//! A WebAssembly mod that runs in one game with compiled ones: it shares their source
//! (`examples/shared/several.rs`), which `tools/native_abi_package.py` copies here because a mod is
//! compiled from its own folder. `crates/horizon-mod-host/src/native_c/package/mixed_tests.rs`
//! runs it.
mod several;
use mod_api::*;

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn component_types(&self, context: &RegistrationContext, event: &mut ComponentTypesEvent) {
        event.types.push(several::packages("several_wasm", context));
    }
    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent) {
        several::files("several_wasm", event);
    }
    fn client_chat_received(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent,
    ) -> Flow {
        let line = several::sign(event, "w");
        assert!(!line.contains("trap"), "asked to trap");
        Flow::Continue
    }
    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientHost,
        event: &mut AddClientReloadListenersEvent,
    ) {
        several::listen("several_wasm", event);
    }
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        several::says(host, "several_wasm");
    }
}
