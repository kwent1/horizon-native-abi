//! Horizon: native Rust client for Minecraft Java Edition 26.3 gameplay.
#![forbid(unsafe_code)]

/// Identifies this executable as the game for launcher imports. `main` reads it so the
/// linker keeps it; it carries neither an API version nor a per-build id.
static GAME_IDENTITY: [u8; horizon_mod_package::game_identity::MARK.len()] =
    horizon_mod_package::game_identity::MARK;

fn main() {
    #[cfg(feature = "native-frame-bench")]
    {
        std::hint::black_box(&GAME_IDENTITY);
        horizon_game::give_menu_look();
        // All three measurements use the same executable and the pinned SDK loader.
        horizon_mod_host::main();
    }
    #[cfg(not(feature = "native-frame-bench"))]
    horizon_guest_stack::run_main(|| {
        std::hint::black_box(&GAME_IDENTITY);
        horizon_game::main();
    });
}
