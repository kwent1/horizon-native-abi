//! A mod whose helper uses another mod.
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}

/// Called by the helper: the other mod's function.
pub fn note(dedicated: bool) {
    line_high::note("user", dedicated);
}
