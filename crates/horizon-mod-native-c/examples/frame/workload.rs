//! Same scalar workload for the matching Rust dylib and the portable cdylib.
use mod_api::{ClientHost, Flow, HudMode};
use std::sync::OnceLock;

pub(super) fn run(host: &dyn ClientHost) -> Flow {
    static READS: OnceLock<u32> = OnceLock::new();
    let reads = *READS.get_or_init(|| {
        let count = std::env::var("HORIZON_FRAME_READS")
            .unwrap_or_else(|_| "1".to_owned())
            .parse()
            .unwrap();
        assert!(matches!(count, 1 | 4096));
        count
    });
    let mut sum = 0;
    for _ in 0..reads {
        #[allow(unreachable_patterns)]
        let code = match host.hud_mode() {
            HudMode::AllVisible => 1,
            HudMode::NoHud => 2,
            HudMode::AllHidden => 3,
            _ => 0,
        };
        sum += code;
    }
    if sum == reads {
        Flow::Continue
    } else {
        Flow::Cancel
    }
}
