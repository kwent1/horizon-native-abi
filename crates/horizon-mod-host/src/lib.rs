//! Installed mod code loading above the engine (docs/layers.md, arismoko/horizon#2534).
//! The platform prepares the engine, loads mods here, then makes one engine start call.
#![deny(unsafe_code)]

#[cfg(feature = "native-frame-bench")]
#[allow(unsafe_code)]
mod flight_alloc;
#[cfg(feature = "native-frame-bench")]
mod frame_bench;
#[cfg(feature = "experimental-native-c")]
#[allow(unsafe_code)]
mod native_c;
#[allow(unsafe_code)]
mod native_libraries;
pub use native_libraries::{GAME_BUILD_ID, RUSTC_VERSION, main};

mod loading;
pub use loading::{BuiltinMod, main_with, register_builtin};
mod mods_button;

/// Establish main-thread stack capacity before compiler-child handling.
pub use horizon_guest_stack::prepare_main as prepare_main_stack;
pub use horizon_mod_wasm::compile_child;

/// Registers platform gameplay runners that live beside `horizon-client` before `prepare()`.
pub fn register_platform() {
    let _ = horizon_pregen_runner::register();
    // Before the command line is read: `--launch-api` tells the launcher.
    #[cfg(feature = "generated-native")]
    horizon_mod_package::abi::opens(horizon_mod_native_bridge::PACKAGE_TARGET);
}

/// Loads the packages a launcher handed over without starting the game (`examples/abi_game.rs`):
/// the id and version of each that runs.
#[cfg(feature = "generated-native")]
#[doc(hidden)]
pub fn load_ready_made(game_dir: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    mod_api::__private::initialize().map_err(|e| format!("{e:?}"))?;
    let mut native = Default::default();
    let mut mods = Vec::new();
    let side = horizon_mod_package::manifest::Side::Client;
    let installed =
        native_c::install(side, game_dir, &mut native, &mut mods).map_err(|e| e.to_string())?;
    // The CLI test must distinguish a package held out by the launcher from a
    // real loader refusal. Keep the loaded-set oracle, but report why it failed.
    for (id, reason) in &installed.refused {
        eprintln!("refused {id}: {reason}");
    }
    let runs = |id: &str| !installed.refused.iter().any(|(refused, _)| refused == id);
    let packages = native.packages().iter();
    let loaded = packages.filter(|p| runs(&p.manifest.id)).map(|package| {
        let manifest = &package.manifest;
        (manifest.id.clone(), manifest.version.clone())
    });
    Ok(loaded.collect())
}

/// Handles the private compiler invocation before any game startup work.
pub fn exit_if_compile_child() {
    horizon_guest_stack::prepare_main();
    if let Some(code) = compile_child(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
}

// Keeps the empty `mod_points` in the SDK build (Cargo.toml says why).
use mod_points as _;

/// A point listener of generated native startup; none exists since #19576.
pub use mod_api::__private::native::SlotListener;

#[cfg(test)]
#[path = "../build_identity.rs"]
#[allow(dead_code)] // `resolve` runs `git`; only build.rs calls it, the tests stay off processes
mod build_identity;
