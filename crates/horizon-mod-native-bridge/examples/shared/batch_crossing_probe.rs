//! Exactly the same mod source in the exact Rust dylib and generated-ABI guest.
#[path = "batch_columns.rs"]
mod columns;
use mod_api::*;
use std::{
    hint::black_box,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

static COUNT: AtomicU32 = AtomicU32::new(1);
static SINGLETON: AtomicU32 = AtomicU32::new(0);

/// Set once outside the timed block; both images expose this C selector.
#[unsafe(no_mangle)]
pub extern "C" fn batch_crossing_select(count: u32, singleton: u32) {
    COUNT.store(count, Relaxed);
    SINGLETON.store(singleton, Relaxed);
}

/// Refuse timing if a debug-assertion image was accidentally supplied.
#[unsafe(no_mangle)]
pub extern "C" fn batch_crossing_debug_assertions() -> u32 {
    u32::from(cfg!(debug_assertions))
}

#[derive(Default)]
struct BatchProbe;

#[mod_api::horizon_mod]
impl Hooks for BatchProbe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        let n = COUNT.load(Relaxed) as usize;
        let Some(columns) = columns::COLUMNS.get(..n) else {
            return Flow::Cancel;
        };
        let expected = &columns::EXPECTED[..n];
        let host = black_box(host);
        let matches = if SINGLETON.load(Relaxed) == 1 {
            columns.iter().zip(expected).all(|(column, answer)| {
                host.client_surface_heights(
                    black_box(std::slice::from_ref(column)),
                    Heightmap::WorldSurface,
                )
                .is_ok_and(|values| black_box(&values[..]) == std::slice::from_ref(answer))
            })
        } else {
            host.client_surface_heights(black_box(columns), Heightmap::WorldSurface)
                .is_ok_and(|values| black_box(&values[..]) == expected)
        };
        if matches {
            Flow::Continue
        } else {
            Flow::Cancel
        }
    }
}
