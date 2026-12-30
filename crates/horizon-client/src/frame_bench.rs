//! Measurements for raw control flights in the opt-in native transport benchmark.
use mod_api::HudMode;
use std::{
    cell::{Cell, RefCell},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub static COUNTERS: OnceLock<fn() -> [u64; 2]> = OnceLock::new();
pub(crate) fn counts() -> [u64; 2] {
    COUNTERS.get().map_or([0; 2], |f| f())
}

fn since(before: [u64; 2]) -> [u64; 2] {
    let now = counts();
    [
        now[0].wrapping_sub(before[0]),
        now[1].wrapping_sub(before[1]),
    ]
}

thread_local! {
    static FLIGHT_START: Cell<[u64;2]> = const { Cell::new([0;2]) };
    static BATCH: Cell<[u64;3]> = const {Cell::new([0;3])};
    static METER: RefCell<Option<Vec<[u64;3]>>> = const { RefCell::new(None) };
    static QUERY: Cell<[u64;4]> = const { Cell::new([0;4]) };
    static SAMPLES: RefCell<Option<Vec<[u64;6]>>> = const { RefCell::new(None) };
    static FRAMES: RefCell<Option<Vec<[u64; 4]>>> = const { RefCell::new(None) };
    static READS: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}
static TICKS: Mutex<Option<Vec<u64>>> = Mutex::new(None);

pub(crate) fn begin(raw: bool) {
    METER.with_borrow_mut(|rows| *rows = raw.then(|| Vec::with_capacity(4096)));
    SAMPLES.with_borrow_mut(|rows| *rows = raw.then(|| Vec::with_capacity(4096)));
    FRAMES.with_borrow_mut(|rows| *rows = raw.then(|| Vec::with_capacity(4096)));
    *TICKS.lock().unwrap() = raw.then(|| Vec::with_capacity(256));
    FLIGHT_START.set(counts());
}

pub(crate) fn tick(elapsed: Duration) {
    if let Some(ticks) = TICKS.lock().unwrap().as_mut() {
        ticks.push(elapsed.as_nanos() as u64);
    }
}

pub(crate) fn batch(before: [u64; 2], ids: &[u32]) {
    if READS.get().is_none() {
        return;
    }
    let [allocs, bytes] = since(before);
    let [n, a, b] = BATCH.get();
    BATCH.set([n + 1, a + allocs, b + bytes]);
    observe(Some(ids.iter().copied()));
}

pub(crate) fn query(entities: Option<&[mod_api::EntityRef]>) {
    observe(entities.map(|rows| rows.iter().map(|row| row.id())));
}

fn observe(entities: Option<impl ExactSizeIterator<Item = u32>>) {
    if READS.get().is_none() {
        return;
    }
    let mut stats = QUERY.get();
    stats[0] += 1;
    if let Some(rows) = entities {
        stats[1] += rows.len() as u64;
        for row in rows {
            let id = u64::from(row);
            stats[2] = stats[2].wrapping_add(id);
            stats[3] = stats[3].wrapping_add(id * id);
        }
    } else {
        stats[1] = u32::MAX.into();
    }
    QUERY.set(stats);
}

pub(crate) fn enter() -> Option<(Instant, [u64; 2])> {
    FRAMES.with_borrow(Option::is_some).then(|| {
        READS.set(Some((0, 0)));
        QUERY.set([0; 4]);
        BATCH.set([0; 3]);
        (Instant::now(), counts())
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

pub(crate) fn leave(start: Option<(Instant, [u64; 2])>, cancelled: bool) {
    if let Some((start, before)) = start {
        let ns = start.elapsed().as_nanos() as u64;
        let [allocs, bytes] = since(before);
        let [queries, entities, sum, squares] = QUERY.get();
        METER.with_borrow_mut(|rows| rows.as_mut().unwrap().push(BATCH.get()));
        SAMPLES.with_borrow_mut(|rows| {
            rows.as_mut()
                .unwrap()
                .push([queries, entities, sum, squares, allocs, bytes])
        });
        let (count, sum) = READS.take().unwrap();
        FRAMES.with_borrow_mut(|rows| {
            rows.as_mut()
                .unwrap()
                .push([ns, count, sum, u64::from(cancelled)]);
        });
    }
}

pub(crate) fn finish() -> serde_json::Value {
    let totals = since(FLIGHT_START.get());
    let samples = SAMPLES.with_borrow_mut(Option::take);
    let batch = METER.with_borrow_mut(Option::take);
    let ticks = TICKS.lock().unwrap().take();
    let frames = FRAMES.with_borrow_mut(Option::take);
    serde_json::json!({ "ticks_ns": ticks, "hooks": frames, "batch_meter":batch,"queries":samples, "client_alloc":totals, "counting":COUNTERS.get().is_some() })
}
