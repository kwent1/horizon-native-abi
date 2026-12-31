//! Exact-SDK control for the standalone benchmark, never used by the game loader.
#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/probe.rs"]
mod probe;

#[unsafe(no_mangle)]
pub fn benchmark_hooks() -> Box<dyn mod_api::Hooks> {
    probe::hooks()
}
