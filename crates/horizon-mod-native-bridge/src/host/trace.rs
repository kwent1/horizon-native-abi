//! Diagnostics for replay runs: each distinct callback once, with the host calls it made and the
//! first bytes of every answer. Compiled only with the `trace` feature.
use super::{Bytes, boundary};
use std::{
    cell::RefCell,
    collections::HashSet,
    fmt::Write,
    sync::{Mutex, OnceLock},
};

const SHOWN_BYTES: usize = 5;
const MAX_LINES: usize = 512;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn start_of(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(SHOWN_BYTES)
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

fn import_name(id: u32) -> &'static str {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            let calls = mod_api::native_call_layouts().into_iter();
            calls
                .filter(|(_, _, export)| !export)
                .map(|(name, _, _)| name)
                .collect()
        })
        .get(id as usize)
        .copied()
        .unwrap_or("unknown")
}

pub(super) fn import(id: u32, reply: &[u8]) {
    CALLS.with_borrow_mut(|calls| {
        let _ = write!(calls, " {}#{id}={}", import_name(id), start_of(reply));
    });
}

pub(super) fn callback(module: &str, id: u32, reply: &Bytes) {
    let calls = CALLS.take();
    // SAFETY: the reply stays readable until the next call into the module.
    let Ok(reply) = (unsafe { reply.read() }) else {
        return;
    };
    let name = boundary::EXPORT_NAMES
        .iter()
        .find(|(known, _)| *known == id)
        .map_or_else(|| format!("{id:#x}"), |(_, name)| (*name).to_owned());
    let line = format!(
        "module={module} hook={name} reply={} calls:{calls}",
        start_of(reply)
    );
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut seen = SEEN.get_or_init(Mutex::default).lock().unwrap();
    if seen.len() < MAX_LINES && !seen.contains(&line) {
        eprintln!("native-trace {line}");
        seen.insert(line);
    }
}
