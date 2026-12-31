//! The guest half of `shapes`.
#[path = "shared/shapes.rs"]
mod shapes;

horizon_mod_native_bridge::export!(shapes::hooks, include_bytes!("shared/manifest.toml"));
