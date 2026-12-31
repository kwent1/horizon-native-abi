//! Native ABI version of the conformance fixture; source shared with exact Rust.
#[path = "shared/tests/shape_probe.rs"]
mod probe;

horizon_mod_native_bridge::export!(
    probe::hooks,
    include_bytes!("shared/tests/shape_manifest.toml")
);
