use horizon_mod_native_c as mod_api;
use mod_api::{ClientHost, ClientSetupEvent, Hooks};

struct Probe;

impl Hooks for Probe {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        eprintln!("HUD_PROBE client_setup hud_mode={:?}", host.hud_mode());
        if std::env::var_os("HUD_PROBE_BENCH").is_some() {
            for sample in 0..25 {
                let start = std::time::Instant::now();
                let mut sum = 0u64;
                for _ in 0..100_000 {
                    sum += std::hint::black_box(host.hud_mode()) as u64;
                }
                eprintln!("sample,c,{sample},{},{sum}", start.elapsed().as_nanos());
            }
        }
    }
}

mod_api::export!(Probe, include_bytes!("horizon-mod.toml"));
