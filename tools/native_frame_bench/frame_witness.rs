//! Dedicated test guest for the same-runner offscreen frame comparison.
//! The driver overlays this one file onto the baseline package_probe example
//! in an isolated SDK checkout. No production hook or game binary is changed.

use mod_api::{
    ClientHost, ClientSetupEvent, ClientStoppingEvent, ClientTickPostEvent, EntityRef, Hooks,
    HudMode, WorldEpoch,
};
use std::sync::{Mutex, Once};

// Each completed +X flight has three *observed*, ordered gates. A fixed bound
// keeps any malformed route/report short; the experiment uses at most five laps.
const CAPACITY: usize = 24;

struct Witness {
    phase: u8,
    sweeps: u8,
    sequence: [u8; CAPACITY],
    len: usize,
    incomplete: bool,
}

impl Witness {
    const fn new() -> Self {
        Self {
            phase: 0,
            sweeps: 0,
            sequence: [0; CAPACITY],
            len: 0,
            incomplete: false,
        }
    }

    fn append(&mut self, gate: u8) {
        if self.len < CAPACITY {
            self.sequence[self.len] = b'0' + gate;
            self.len += 1;
        } else {
            self.incomplete = true;
        }
    }

    fn position(&mut self, [x, y, z]: [f64; 3]) {
        // Follow the actual 112.5,93,48.5 → 136.5,93,68.5 trajectory. Broad
        // windows tolerate tick sampling anywhere inside a drawn frame. No
        // wall-clock rate, frame count, entity ID or private data is logged.
        let route_z = 48.5 + (x - 112.5) * (20.0 / 24.0);
        if ![x, y, z].into_iter().all(f64::is_finite)
            || (y - 93.0).abs() > 0.75
            || (z - route_z).abs() > 0.75
        {
            return;
        }
        let gate = if (112.0..=119.5).contains(&x) {
            1
        } else if (122.0..=128.0).contains(&x) {
            2
        } else if (132.5..=137.0).contains(&x) {
            3
        } else {
            return;
        };
        match (self.phase, gate) {
            (0 | 3, 1) => {
                self.append(1);
                self.phase = 1;
            }
            (1, 2) => {
                self.append(2);
                self.phase = 2;
            }
            (2, 3) => {
                self.append(3);
                self.phase = 3;
                self.sweeps = self.sweeps.saturating_add(1);
            }
            // A jump over the middle, or a return to the start before finishing.
            (1, 3) | (2, 1) => {
                self.incomplete = true;
            }
            // A player may begin at the saved endpoint. Repeated samples in a
            // gate and positions outside an armed sweep prove no progress.
            _ => {}
        }
    }

    fn finish(&self) -> String {
        let sequence = std::str::from_utf8(&self.sequence[..self.len]).expect("ASCII gate digits");
        let incomplete = self.incomplete || matches!(self.phase, 1 | 2);
        format!(
            "bridge_package: flight_witness v1 sweeps={} gates={} sequence={} incomplete={}",
            self.sweeps,
            self.len,
            sequence,
            u8::from(incomplete)
        )
    }
}

static WITNESS: Mutex<Witness> = Mutex::new(Witness::new());
static FIRST_TICK: Once = Once::new();

#[derive(Default)]
struct Probe;

/// Format before writing: the game and guest share a log sink, but not their
/// stderr locks. Prefix a newline and issue one whole-line write rather than
/// interleave host diagnostics inside multipart eprintln! formatting.
fn write_marker(mut out: impl std::io::Write, line: &str) -> std::io::Result<()> {
    out.write_all(format!("\n{line}\n").as_bytes())
}

fn say(line: &str) {
    let _ = write_marker(std::io::stderr(), line);
}

#[mod_api::horizon_mod]
impl Hooks for Probe {
    // Keep stock package_probe evidence, including the denied clipboard access.
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        let before = host.hud_mode();
        if matches!(before, HudMode::NoHud) {
            host.set_hud_mode(HudMode::AllVisible);
        }
        let clipboard = (host.clipboard_text(), host.set_clipboard_text("probe"));
        say(&format!(
            "bridge_package: client_setup ran, HUD was {before:?}, clipboard {clipboard:?}"
        ));
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        FIRST_TICK.call_once(|| {
            let _scope = mod_api::profiling::guard("package_probe");
            let kind = EntityRef::new(WorldEpoch::new(1), 42).kind(host);
            let id = kind.map(|kind| kind.id(host));
            say(&format!(
                "bridge_package: client_tick_post ran, entity 42 is {id:?}"
            ));
        });
        if let Some(position) = host.local_player().and_then(|p| p.entity().position(host)) {
            WITNESS.lock().expect("flight witness").position(position);
        }
    }

    fn client_stopping(&self, _: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        let summary = WITNESS.lock().expect("flight witness").finish();
        say(&summary);
    }
}

horizon_mod_native_bridge::export!(hooks, include_bytes!("shared/package.toml"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_is_delimited_and_written_as_one_preformatted_chunk() {
        #[derive(Default)]
        struct Sink(Vec<Vec<u8>>);

        impl std::io::Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.push(bytes.to_vec());
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut sink = Sink::default();
        write_marker(&mut sink, "bridge_package: callback proof").unwrap();
        assert_eq!(sink.0, [b"\nbridge_package: callback proof\n".to_vec()]);
    }
    fn at(x: f64) -> [f64; 3] {
        [x, 93.0, 48.5 + (x - 112.5) * (20.0 / 24.0)]
    }
    fn sweep(w: &mut Witness, points: &[f64]) {
        for x in points {
            w.position(at(*x));
        }
    }
    #[test]
    fn observed_sequence_is_the_same_at_different_tick_rates() {
        for points in [
            &[113., 124., 134.][..],
            &[112.5, 114., 118., 120., 124., 126., 130., 134., 136.5][..],
        ] {
            let mut w = Witness::new();
            sweep(&mut w, &[136.5, 136.5]);
            for _ in 0..5 {
                sweep(&mut w, points);
            }
            assert_eq!(
                w.finish(),
                "bridge_package: flight_witness v1 sweeps=5 gates=15 sequence=123123123123123 incomplete=0"
            );
        }
    }
    #[test]
    fn seed_and_early_stop_cannot_masquerade_as_five_measured_sweeps() {
        let mut w = Witness::new();
        for _ in 0..2 {
            sweep(&mut w, &[116., 125., 135.]);
        }
        assert!(
            w.finish()
                .ends_with("sweeps=2 gates=6 sequence=123123 incomplete=0")
        );
        w.position(at(116.));
        assert!(
            w.finish()
                .ends_with("sweeps=2 gates=7 sequence=1231231 incomplete=1")
        );
    }
    #[test]
    fn skipping_middle_or_restarting_a_partial_sweep_is_sticky() {
        for points in [&[114., 135.][..], &[114., 125., 115.][..]] {
            let mut w = Witness::new();
            sweep(&mut w, points);
            for _ in 0..5 {
                sweep(&mut w, &[116., 125., 135.]);
            }
            assert!(w.finish().ends_with("incomplete=1"));
        }
    }
    #[test]
    fn off_route_and_nonfinite_positions_do_not_count() {
        let mut w = Witness::new();
        for mut p in [at(114.), at(124.), at(134.)] {
            p[1] -= 1.;
            w.position(p);
            p[1] += 1.;
            p[2] += 1.;
            w.position(p);
        }
        for dim in 0..3 {
            let mut p = at(114.);
            p[dim] = f64::NAN;
            w.position(p);
        }
        assert!(
            w.finish()
                .ends_with("sweeps=0 gates=0 sequence= incomplete=0")
        );
    }
    #[test]
    fn sequence_size_is_bounded_and_overflow_fails_closed() {
        let mut w = Witness::new();
        for _ in 0..1000 {
            sweep(&mut w, &[114., 125., 134.]);
        }
        assert_eq!(w.len, CAPACITY);
        assert!(w.finish().ends_with("incomplete=1"));
    }
}
