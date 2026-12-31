//! Diagnostic only. Compare both result formats inside one real render callback.
extern crate horizon_mod_native_c as mod_api;
use mod_api::{ClientHost, Flow, Hooks, RenderFrameEvent};
use std::{cell::RefCell, hint::black_box, time::Instant};

struct Probe;

const LOW: [f64; 3] = [113., 83.5, 53.];
const HIGH: [f64; 3] = [137., 86., 65.];

#[inline(never)]
fn read(host: &dyn ClientHost, packed: bool) -> Option<[u32; 32]> {
    if packed {
        host.overworld_entity_ids(LOW, HIGH)?.ids().try_into().ok()
    } else {
        let batch = host.overworld_entities_in(LOW, HIGH)?;
        let rows: &[mod_api::EntityRow; 32] = batch.rows().try_into().ok()?;
        Some(std::array::from_fn(|i| rows[i].id))
    }
}

fn timed(host: &dyn ClientHost, packed: bool) -> (Option<[u32; 32]>, u64) {
    let t = Instant::now();
    let answer = black_box(read(host, packed));
    (answer, t.elapsed().as_nanos() as u64)
}

impl Hooks for Probe {
    fn render_frame(&self, host: &dyn ClientHost, _: &mut RenderFrameEvent) -> Flow {
        thread_local! {
            static TIMINGS: RefCell<Vec<[u64; 2]>> = const { RefCell::new(Vec::new()) };
        }
        // Resolve the level and exercise the traversal before both timed reads.
        let Some(reference) = read(host, true) else {
            return Flow::Cancel;
        };
        if reference
            .iter()
            .enumerate()
            .any(|(i, &v)| v == 0 || reference[..i].contains(&v))
        {
            return Flow::Cancel;
        }
        TIMINGS.with_borrow_mut(|samples| {
            let ids_first = samples.len() % 2 == 1;
            let (first, a) = timed(host, ids_first);
            let (second, b) = timed(host, !ids_first);
            if first != Some(reference) || second != Some(reference) {
                return Flow::Cancel;
            }
            const N: usize = 4096;
            if samples.len() < N {
                samples.push(if ids_first { [b, a] } else { [a, b] });
                if samples.len() == N {
                    eprintln!("native-c pairs_ns={samples:?}");
                }
            }
            Flow::Continue
        })
    }
}

mod_api::export!(entities, Probe, include_bytes!("frame/manifest.toml"));
