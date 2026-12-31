//! The same native source is published for each of the two actual SDK roles.
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}

/// Called across libraries by the patch, before any prepared game data is needed.
#[inline(never)]
pub fn note(dedicated: bool) {
    eprintln!("ready-server-probe: startup dedicated={dedicated}");
}
