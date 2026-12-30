//! Measurements for raw control flights in the opt-in native transport benchmark.
use mod_api::HudMode;
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
    time::{Duration, Instant},
};

thread_local! {
    static FRAMES: RefCell<Option<Vec<[u64; 4]>>> = const { RefCell::new(None) };
    static READS: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}
static TICKS: Mutex<Option<Vec<u64>>> = Mutex::new(None);

pub(crate) fn begin(raw: bool) {
    FRAMES.with_borrow_mut(|rows| *rows = raw.then(|| Vec::with_capacity(4096)));
    *TICKS.lock().unwrap() = raw.then(|| Vec::with_capacity(256));
}

pub(crate) fn tick(elapsed: Duration) {
    if let Some(ticks) = TICKS.lock().unwrap().as_mut() {
        ticks.push(elapsed.as_nanos() as u64);
    }
}

pub(crate) fn enter() -> Option<Instant> {
    FRAMES.with_borrow(Option::is_some).then(|| {
        READS.set(Some((0, 0)));
        Instant::now()
    })
}

pub(crate) fn read(mode: HudMode) {
    if let Some((count, sum)) = READS.get() {
        let code = match mode {
            HudMode::AllVisible => 1,
            HudMode::NoHud => 2,
            HudMode::AllHidden => 3,
            _ => 0,
        };
        READS.set(Some((count + 1, sum + code)));
    }
}

pub(crate) fn leave(start: Option<Instant>, cancelled: bool) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        let (count, sum) = READS.take().unwrap();
        FRAMES.with_borrow_mut(|rows| {
            rows.as_mut()
                .unwrap()
                .push([ns, count, sum, u64::from(cancelled)]);
        });
    }
}

pub(crate) fn finish() -> serde_json::Value {
    let ticks = TICKS.lock().unwrap().take();
    let frames = FRAMES.with_borrow_mut(Option::take);
    serde_json::json!({ "ticks_ns": ticks, "hooks": frames })
}
