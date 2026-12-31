//! Exact SDK control, built against the host's actual Cargo mod_api artifact.
#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/batch_crossing_probe.rs"]
mod probe;

#[unsafe(no_mangle)]
pub fn benchmark_hooks() -> Box<dyn mod_api::Hooks> {
    probe::hooks()
}
