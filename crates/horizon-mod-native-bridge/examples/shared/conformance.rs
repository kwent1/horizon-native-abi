//! Untimed semantic comparisons. Generate combinations for the shapes used by the probe.
use super::*;
use std::sync::Mutex;

struct Case {
    hud: HudMode,
    debug: bool,
    paused: bool,
    present: bool,
    batch: Option<(u32, [u32; 64])>,
    calls: Mutex<Vec<&'static str>>,
}

impl Case {
    fn note(&self, method: &'static str) {
        self.calls.lock().unwrap().push(method);
    }
}

impl Host for Case {}
mod_api::impl_host_areas!(Case, except(entities));
impl EntitiesHost for Case {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        self.note("Host::level");
        assert_eq!(dimension, "minecraft:overworld");
        self.present.then(level)
    }
}
impl ClientHost for Case {}
mod_api::impl_client_host_areas!(Case, except(client_view));
impl ClientViewClientHost for Case {
    fn hud_mode(&self) -> HudMode {
        self.note("ClientHost::hud_mode");
        self.hud
    }
    fn set_hud_mode(&mut self, hud: HudMode) {
        self.note("ClientHost::set_hud_mode");
        self.hud = hud;
    }
    fn debug_overlay_visible(&self) -> bool {
        self.note("ClientHost::debug_overlay_visible");
        self.debug
    }
    fn is_paused(&self) -> bool {
        self.note("ClientHost::is_paused");
        self.paused
    }
    fn client_entity_batch(
        &self,
        l: LevelRef,
        min: (f64, f64, f64),
        max: (f64, f64, f64),
    ) -> Option<(u32, [u32; 64])> {
        self.note("ClientHost::client_entity_batch");
        assert_eq!(
            (l, min, max),
            (level(), (113., 83.5, 53.), (137., 86., 65.))
        );
        self.batch
    }
}

#[derive(Debug, PartialEq)]
struct Trace {
    setup: u8,
    tick: u8,
    cancelled: bool,
    cancel_result: bool,
    calls: Vec<&'static str>,
}
fn trace(hooks: &dyn Hooks, bits: usize, batch: Option<(u32, [u32; 64])>) -> Trace {
    let mut w = Case {
        hud: [HudMode::AllVisible, HudMode::NoHud, HudMode::AllHidden][bits % 3],
        debug: (bits / 3) & 1 != 0,
        paused: (bits / 3) & 2 != 0,
        present: (bits / 3) & 4 != 0,
        batch,
        calls: Mutex::default(),
    };
    {
        let _setup = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Setup);
        hooks.client_setup(&mut w, &mut ClientSetupEvent {});
    }
    let setup = w.hud as u8;
    hooks.client_tick_post(&mut w, &mut ClientTickPostEvent {});
    let mut event = RenderFrameEvent {
        cancelled: (bits / 3) & 8 != 0,
    };
    let flow = hooks.render_frame(&w, &mut event);
    Trace {
        setup,
        tick: w.hud as u8,
        cancelled: event.cancelled,
        cancel_result: matches!(flow, Flow::Cancel),
        calls: w.calls.into_inner().unwrap(),
    }
}

pub(super) fn compare(reference: &dyn Hooks, generated: &Module) -> usize {
    let mut count = 0;
    let mut seen = std::collections::HashSet::new();
    let mut batches = vec![None];
    for n in [0u32, 1, 31, 32, 33, 63, 64, 65, u32::MAX] {
        let ids = std::array::from_fn(|i| {
            if i < n as usize {
                u32::MAX - i as u32
            } else {
                0
            }
        });
        batches.push(Some((n, ids)));
        if n == 32 {
            for index in 0..32 {
                let mut bad = ids;
                bad[index] = 0;
                batches.push(Some((n, bad)));
                bad[index] = ids[(index + 1) % 32];
                batches.push(Some((n, bad)));
            }
        }
    }
    for bits in 0..48 {
        for (index, &batch) in batches.iter().enumerate() {
            let expected = trace(reference, bits, batch);
            let result = trace(generated, bits, batch);
            assert!(!generated.is_stopped(), "stopped at {bits}/{index}");
            assert_eq!(expected, result, "state {bits}, batch {index}");
            seen.extend(result.calls);
            count += 1;
        }
    }
    assert_eq!(seen.len(), 6);
    let catalog = mod_api::call_layouts();
    for key in seen {
        assert!(
            catalog
                .iter()
                .any(|&(name, _, export)| !export && name == key),
            "missing import {key}"
        );
    }
    count
}
