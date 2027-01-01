//! A mod with a crates.io dependency.
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}

/// Called by the helper: formats with the crate.
pub fn note(dedicated: bool) {
    eprintln!("ready: head crate {}, dedicated {dedicated}", itoa::Buffer::new().format(42));
}
