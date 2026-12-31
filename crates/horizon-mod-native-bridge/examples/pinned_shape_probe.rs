//! Exact-SDK Rust control for the fixture. Compiled against compare's actual API artifact.
#[path = "shared/tests/shape_probe.rs"]
mod probe;

#[unsafe(no_mangle)]
pub fn fixture_hooks() -> Box<dyn mod_api::Hooks> {
    probe::hooks()
}
