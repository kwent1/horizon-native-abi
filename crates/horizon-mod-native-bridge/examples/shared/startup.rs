//! What a probe costs before its first hook, and what it keeps, each measured in a new process.
//! The file is in the disk cache: its digest was checked just before.
use super::*;
use std::process::Command;

const RUNS: usize = 21;
const COLUMNS: [&str; 8] = [
    "map_us",
    "attach_us",
    "setup_us",
    "first_tick_us",
    "second_tick_us",
    "game_heap_bytes",
    "mod_heap_bytes",
    "private_kib",
];

/// `<generated> <digest> <dylib> <digest>` compares the two. With a backend's name first and only
/// its library, measures that one here and prints its row.
pub fn run(args: &[String]) {
    if let [backend, path, digest] = args {
        println!(
            "{}",
            one(backend, trusted(path, digest))
                .map(|v| v.to_string())
                .join(",")
        );
        return;
    }
    let [generated, generated_digest, dylib, dylib_digest] = args else {
        panic!("startup, generated DLL, SHA256, pinned DLL, SHA256");
    };
    let probes = [
        ("dylib", dylib, dylib_digest),
        ("generated", generated, generated_digest),
    ];
    let mut rows = [Vec::new(), Vec::new()];
    println!("run,backend,{}", COLUMNS.join(","));
    for run in 0..RUNS {
        for order in 0..2 {
            let at = order ^ (run % 2);
            let (backend, path, digest) = probes[at];
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["startup", backend, path, digest])
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            let row = String::from_utf8(child.stdout).unwrap();
            println!("{run},{backend},{}", row.trim());
            let row = row.trim().split(',').map(|v| v.parse::<f64>().unwrap());
            rows[at].push(row.collect::<Vec<_>>());
        }
    }
    for (column, name) in COLUMNS.iter().enumerate() {
        let [dylib, generated] = rows.each_ref().map(|rows| {
            let mut values = rows.iter().map(|row| row[column]).collect::<Vec<_>>();
            values.sort_by(f64::total_cmp);
            values[RUNS / 2]
        });
        eprintln!("median {name}: dylib {dylib}, generated {generated}");
    }
}

fn one(backend: &str, path: PathBuf) -> [f64; COLUMNS.len()] {
    let us = |start: Instant| start.elapsed().as_secs_f64() * 1e6;
    let mut world = World {
        hud: HudMode::NoHud,
        present: true,
        ids: std::array::from_fn(|i| i as u32 + 1),
        queries: AtomicU64::new(0),
        positions: Vec::new(),
    };
    let private = private_kib();
    let game_heap = allocations::probe_live_bytes();
    let start = Instant::now();
    let library = open(path);
    let map = us(start);
    let start = Instant::now();
    let hooks: Box<dyn Hooks> = match backend {
        "generated" => Box::new(attach(library)),
        "dylib" => pin(library),
        other => panic!("unknown backend {other}"),
    };
    let attached = us(start);
    let start = Instant::now();
    {
        let _setup = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Setup);
        hooks.client_setup(&mut world, &mut ClientSetupEvent {});
    }
    let setup = us(start);
    let [first, second] = [(); 2].map(|()| {
        let start = Instant::now();
        hooks.client_tick_post(&mut world, &mut ClientTickPostEvent {});
        us(start)
    });
    assert!(matches!(world.hud, HudMode::NoHud));
    // What stays is what the warm calls reuse.
    sample(&*hooks, &mut world, true, 1000);
    sample(&*hooks, &mut world, false, 1000);
    // SAFETY: both probes export this exact, non-mutating C function.
    let mod_heap = unsafe {
        library
            .get::<unsafe extern "C" fn() -> u64>(b"probe_live_bytes\0")
            .unwrap()()
    };
    let game_heap = allocations::probe_live_bytes() as f64 - game_heap as f64;
    let private = private_kib() - private;
    [
        map,
        attached,
        setup,
        first,
        second,
        game_heap,
        mod_heap as f64,
        private,
    ]
}

/// Memory this process wrote and shares with no other, in KiB, or NaN where this tool can't ask
/// for it. The file's own pages are left out, as the system can drop them.
#[cfg(target_os = "linux")]
fn private_kib() -> f64 {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    let private = rollup
        .lines()
        .filter(|line| line.starts_with("Private_Dirty:"));
    let kib = |line: &str| line.split_whitespace().nth(1)?.parse::<f64>().ok();
    private.map(|line| kib(line).expect("a size in kB")).sum()
}
#[cfg(windows)]
fn private_kib() -> f64 {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        page_faults: u32,
        /// Peak and current working set, four pool quotas, page file use and its peak.
        sizes: [usize; 8],
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut Counters,
            size: u32,
        ) -> i32;
    }
    let size = size_of::<Counters>() as u32;
    let mut counters = Counters {
        size,
        ..Counters::default()
    };
    // SAFETY: the counters are PROCESS_MEMORY_COUNTERS_EX, whose size is passed with them.
    let read = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) };
    assert_ne!(read, 0, "the memory counters");
    counters.private as f64 / 1024.
}
#[cfg(not(any(target_os = "linux", windows)))]
fn private_kib() -> f64 {
    f64::NAN
}
