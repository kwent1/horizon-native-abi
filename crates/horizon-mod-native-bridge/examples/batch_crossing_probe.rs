//! Generated-ABI half of the standalone batch-crossing diagnostic.
#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/batch_crossing_probe.rs"]
mod probe;

horizon_mod_native_bridge::export!(probe::hooks, include_bytes!("shared/manifest.toml"));
