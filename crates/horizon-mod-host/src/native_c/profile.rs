//! Opt-in timing for separate diagnostic runs. Collect only successful 32-ID
//! calls. Never enable during throughput runs, since clock reads perturb them.
use std::{
    cell::{Cell, RefCell},
    sync::OnceLock,
    time::Instant,
};

thread_local! {
    static QUERY: Cell<Option<[Instant; 3]>> = const { Cell::new(None) };
    static SAMPLES: RefCell<Vec<[u64; 4]>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn start() -> Option<Instant> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    ENABLED
        .get_or_init(|| std::env::var_os("HORIZON_C_PROFILE").is_some())
        .then(Instant::now)
}

pub(super) fn query(start: Option<Instant>, end: Option<Instant>, count: u32) {
    if let (Some(begin), Some(end), 32) = (start, end, count) {
        QUERY.set(Some([begin, end, Instant::now()]));
    }
}

pub(super) fn finish(start: Instant, status: i32) {
    let end = Instant::now();
    let Some([query, returned, copied]) = QUERY.take() else {
        return;
    };
    if status != 0 {
        return;
    }
    SAMPLES.with_borrow_mut(|samples| {
        const N: usize = 2048;
        if samples.len() == N {
            return;
        }
        let ns = |from: Instant, to: Instant| to.duration_since(from).as_nanos() as u64;
        samples.push([
            ns(start, query),
            ns(query, returned),
            ns(returned, copied),
            ns(copied, end),
        ]);
        if samples.len() == N {
            eprintln!(
                "native-c stages_ns={}",
                serde_json::to_string(samples).unwrap()
            );
        }
    });
}
