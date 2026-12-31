#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/probe.rs"]
mod probe;

horizon_mod_native_bridge::export!(probe::hooks, include_bytes!("shared/manifest.toml"));
