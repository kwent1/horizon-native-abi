//! The same changes with a higher importance, and code another mod uses.
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}

/// Called by a helper, and by the mod `line_user`.
pub fn note(who: &str, dedicated: bool) {
    eprintln!("ready: head {who}, dedicated {dedicated}");
}
