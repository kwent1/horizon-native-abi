//! Calls a function of the game that is not in the mod API.
use horizon_internals::horizon_core::random::hash::seed_from_hash;

struct Mod;

impl Default for Mod {
    fn default() -> Self {
        let [high, low] = seed_from_hash("horizon");
        eprintln!("internal: {high:016x}{low:016x}");
        Self
    }
}

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}
