//! A library for a `.hmod` (`docs/native-abi-package.md`). It shows the HUD when the game starts
//! with it hidden and tries the clipboard, which its manifest does not ask for, so a game can run it for as long as a test likes.
//! On its first tick it reads an entity's type, a key of a registry only the game holds.
use mod_api::{
    ClientHost, ClientSetupEvent, ClientTickPostEvent, EntityRef, Hooks, HudMode, WorldEpoch,
};

#[derive(Default)]
struct Probe;

/// Writes a line of its own. The game's threads write to the same place, and `eprintln!` writes a
/// line in pieces, so theirs could end up inside it.
fn say(line: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(format!("\n{line}\n").as_bytes());
}

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        let before = host.hud_mode();
        if matches!(before, HudMode::NoHud) {
            host.set_hud_mode(HudMode::AllVisible);
        }
        let clipboard = (host.clipboard_text(), host.set_clipboard_text("probe"));
        say(&format!(
            "bridge_package: client_setup ran, HUD was {before:?}, clipboard {clipboard:?}"
        ));
    }
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        static FIRST: std::sync::Once = std::sync::Once::new();
        FIRST.call_once(|| {
            let _scope = mod_api::profiling::guard("package_probe");
            let kind = EntityRef::new(WorldEpoch::new(1), 42).kind(host);
            let id = kind.map(|kind| kind.id(host));
            say(&format!(
                "bridge_package: client_tick_post ran, entity 42 is {id:?}"
            ));
        });
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/package.toml"));
