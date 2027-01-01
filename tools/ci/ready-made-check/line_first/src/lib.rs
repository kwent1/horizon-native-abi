//! A lower number than `line_high`, but it asks to run before it; it changes the inside of the function too.
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {}
