//! A library for a `.hmod` (`docs/native-abi-package.md`). It shows the HUD when the game starts
//! with it hidden and tries the clipboard, which its manifest does not ask for, so a game can run it for as long as a test likes.
use mod_api::{ClientHost, ClientSetupEvent, Hooks, HudMode};

#[derive(Default)]
struct Probe;

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        let before = host.hud_mode();
        if matches!(before, HudMode::NoHud) {
            host.set_hud_mode(HudMode::AllVisible);
        }
        let clipboard = (host.clipboard_text(), host.set_clipboard_text("probe"));
        eprintln!("bridge_package: client_setup ran, HUD was {before:?}, clipboard {clipboard:?}");
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/package.toml"));
