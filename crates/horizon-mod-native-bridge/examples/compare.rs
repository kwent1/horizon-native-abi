//! Standalone, trusted local build comparison. See README for the build commands.
#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/conformance.rs"]
mod conformance;
#[path = "shared/probe.rs"]
mod reference;
#[cfg(feature = "shape-fixtures")]
#[path = "shared/tests/shape_exports.rs"]
mod shape_exports;
#[cfg(feature = "shape-fixtures")]
#[path = "shared/tests/shape_imports.rs"]
mod shape_imports;
#[cfg(feature = "shape-fixtures")]
#[path = "shared/tests/shape_parts.rs"]
mod shape_parts;
#[cfg(feature = "shape-fixtures")]
#[path = "shared/tests/shape_special.rs"]
mod shape_special;
use horizon_mod_native_bridge::Module;
use mod_api::{
    prelude::{ClientViewClientHost, EntitiesHost},
    *,
};
use sha2::{Digest, Sha256};
use std::{
    hint::black_box,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

struct World {
    hud: HudMode,
    present: bool,
    ids: [u32; 64],
    queries: AtomicU64,
    positions: Vec<[f64; 3]>,
}

fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD)
}

impl Host for World {}
mod_api::impl_host_areas!(World, except(entities));
impl EntitiesHost for World {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        assert_eq!(dimension, "minecraft:overworld");
        self.present.then(level)
    }
}

impl ClientHost for World {}
mod_api::impl_client_host_areas!(World, except(client_view));
impl ClientViewClientHost for World {
    fn hud_mode(&self) -> HudMode {
        self.hud
    }
    fn set_hud_mode(&mut self, mode: HudMode) {
        self.hud = mode;
    }
    fn debug_overlay_visible(&self) -> bool {
        true
    }
    fn is_paused(&self) -> bool {
        false
    }
    fn client_entity_batch(
        &self,
        world: LevelRef,
        min: (f64, f64, f64),
        max: (f64, f64, f64),
    ) -> Option<(u32, [u32; 64])> {
        assert_eq!(world, level());
        assert_eq!(min, (113., 83.5, 53.));
        assert_eq!(max, (137., 86., 65.));
        self.queries.fetch_add(1, Ordering::Relaxed);
        if self.positions.is_empty() {
            return Some((32, self.ids));
        }
        let mut ids = [0; 64];
        let mut n = 0usize;
        for (index, &[x, y, z]) in self.positions.iter().enumerate() {
            if x >= min.0 && x < max.0 && y >= min.1 && y < max.1 && z >= min.2 && z < max.2 {
                ids[n] = index as u32 + 1;
                n += 1;
            }
        }
        Some((n as u32, ids))
    }
}

fn verify(hooks: &dyn Hooks) -> World {
    let mut w = World {
        hud: HudMode::NoHud,
        present: false,
        ids: std::array::from_fn(|i| i as u32 + 1),
        queries: AtomicU64::new(0),
        positions: Vec::new(),
    };
    assert_eq!(hooks.subscribed().len(), 3);
    {
        let _setup = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Setup);
        hooks.client_setup(&mut w, &mut ClientSetupEvent {});
    }
    assert!(matches!(w.hud, HudMode::AllVisible));
    hooks.client_tick_post(&mut w, &mut ClientTickPostEvent {});
    assert!(matches!(w.hud, HudMode::NoHud));
    let render = |w: &World| hooks.render_frame(w, &mut RenderFrameEvent { cancelled: false });
    assert!(matches!(render(&w), Flow::Cancel));
    w.present = true;
    w.ids[31] = 1;
    assert!(matches!(render(&w), Flow::Cancel));
    w.ids[31] = 32;
    assert!(matches!(render(&w), Flow::Continue));
    assert_eq!(w.queries.swap(0, Ordering::Relaxed), 2);
    w
}

#[inline(never)]
fn sample(hooks: &dyn Hooks, w: &mut World, render: bool, n: u64) -> f64 {
    let start = Instant::now();
    if render {
        for _ in 0..n {
            let mut event = RenderFrameEvent { cancelled: false };
            let flow = black_box(hooks).render_frame(black_box(w), &mut event);
            assert!(matches!(black_box(flow), Flow::Continue));
        }
    } else {
        for _ in 0..n {
            w.hud = HudMode::AllVisible;
            black_box(hooks).client_tick_post(black_box(w), &mut ClientTickPostEvent {});
            assert!(matches!(black_box(w.hud), HudMode::NoHud));
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(
        w.queries.swap(0, Ordering::Relaxed),
        if render { n } else { 0 }
    );
    elapsed.as_secs_f64() * 1e9 / n as f64
}

/// The library at `path`, once its bytes are those of `digest`.
fn trusted(path: &str, digest: &str) -> PathBuf {
    let path = Path::new(path).canonicalize().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(bytes)),
        digest.to_lowercase()
    );
    path
}

fn open(path: PathBuf) -> &'static libloading::Library {
    // SAFETY: this tool accepts only trusted, freshly built probes of matching provenance.
    let library: libloading::Library = unsafe {
        #[cfg(windows)]
        {
            libloading::os::windows::Library::load_with_flags(path, 0x100 | 0x1000)
                .unwrap()
                .into()
        }
        #[cfg(not(windows))]
        {
            libloading::Library::new(path).unwrap()
        }
    };
    Box::leak(Box::new(library))
}

fn load(path: &str, digest: &str) -> &'static libloading::Library {
    open(trusted(path, digest))
}

#[cfg(feature = "shape-fixtures")]
fn compare_shapes(args: &[String]) {
    use horizon_mod_native_bridge::conformance::{conformance_shapes, missing_conformance_shapes};
    struct Print;
    impl log::Log for Print {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            eprintln!("{}", record.args());
        }
        fn flush(&self) {}
    }
    log::set_logger(&Print).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    assert_eq!(
        args.len(),
        4,
        "ABI fixture, SHA256, exact Rust fixture, SHA256"
    );
    let library = load(&args[0], &args[1]);
    let package = PackageInfo::new(
        "shape_probe".into(),
        "1.0.0".into(),
        PackageKind::Code,
        Side::Both,
        vec!["shape_probe".into()],
        vec![],
    );
    // SAFETY: both images are freshly built and digest-verified local probes.
    let generated = unsafe {
        Module::attach(
            library,
            include_bytes!("shared/tests/shape_manifest.toml"),
            package.id(),
        )
    }
    .unwrap();
    generated.initialize(&[package]).unwrap();
    mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();

    let pinned = load(&args[2], &args[3]);
    let make_control = unsafe {
        pinned
            .get::<unsafe fn() -> Box<dyn Hooks>>(b"fixture_hooks\0")
            .unwrap()
    };
    let control = unsafe { make_control() };
    let mut exercised = shape_exports::compare(&*control, &generated);
    eprintln!("hook exports passed");
    exercised.extend(shape_exports::compare_append(
        unsafe { make_control() },
        &generated,
    ));
    eprintln!("append-only event dispatch passed");
    exercised.extend(shape_imports::compare(&*control, &generated));
    eprintln!("host and held imports passed");
    exercised.extend(shape_parts::compare(control, &generated));
    eprintln!("registered callbacks and resource ownership passed");
    assert!(!generated.is_stopped());
    let claims = exercised.len();
    let coverage = exercised
        .iter()
        .map(|&(_, label)| label)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let missing = missing_conformance_shapes(exercised).unwrap();
    assert!(
        missing.is_empty(),
        "untested native ABI shapes: {}",
        missing.join(", ")
    );
    println!(
        "native ABI and pinned Rust shape fixture traces passed: {coverage} shape labels ({claims} explicit claims, catalog of {} reachable directional methods)",
        conformance_shapes().len()
    );
}

/// The probe of `library`, checked and ready for its first hook.
fn attach(library: &'static libloading::Library) -> Module {
    let package = PackageInfo::new(
        "bridge_probe".into(),
        "1.0.0".into(),
        PackageKind::Code,
        Side::Client,
        vec!["bridge_probe".into()],
        vec![],
    );
    // SAFETY: the probe is the pinned, process-lifetime local cdylib.
    let generated = unsafe {
        Module::attach(
            library,
            include_bytes!("shared/manifest.toml"),
            package.id(),
        )
    }
    .unwrap();
    generated.initialize(&[package]).unwrap();
    generated
}

/// The hooks of the exact Rust control.
fn pin(control: &'static libloading::Library) -> Box<dyn Hooks> {
    // SAFETY: the control must come from the same compiler, graph, SDK and source.
    unsafe {
        control
            .get::<unsafe fn() -> Box<dyn Hooks>>(b"benchmark_hooks\0")
            .unwrap()()
    }
}

#[path = "shared/startup.rs"]
mod startup;

fn main() {
    mod_api::__private::initialize().expect("install Horizon's phase and resource providers");
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    assert_eq!(
        mod_api::__private::current_phase(),
        mod_api::__private::ModPhase::World
    );
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "startup") {
        startup::run(&args.split_off(1));
        return;
    }
    if args.first().map(String::as_str) == Some("--shape-fixtures") {
        #[cfg(feature = "shape-fixtures")]
        {
            compare_shapes(&args[1..]);
            return;
        }
        #[cfg(not(feature = "shape-fixtures"))]
        panic!("build compare with --features host,shape-fixtures");
    }
    assert!(
        matches!(args.len(), 2 | 4),
        "generated DLL, SHA256 [, pinned DLL, SHA256]"
    );
    let library = load(&args[0], &args[1]);
    let generated = attach(library);
    if args.len() == 2 {
        verify(&generated);
        let cases = conformance::compare(&*reference::hooks(), &generated);
        eprintln!("{cases} direct Rust comparisons passed");
        assert!(!generated.is_stopped());
        println!(
            "generated probe passed setup, tick, missing level, duplicate IDs and valid batch"
        );
        return;
    }
    let control = load(&args[2], &args[3]);
    let pinned = pin(control);
    let cases = conformance::compare(&*pinned, &generated);
    eprintln!("{cases} Rust dylib comparisons passed");
    // SAFETY: both probes export this exact, non-mutating C function.
    let counters = [control, library].map(|image| unsafe {
        *image
            .get::<unsafe extern "C" fn() -> u64>(b"probe_allocations\0")
            .unwrap()
    });
    let probes: [(&str, &dyn Hooks); 2] = [("dylib", &*pinned), ("generated", &generated)];
    let mut worlds = probes.map(|(_, h)| verify(h));
    let ids = |hooks: &dyn Hooks| {
        hooks
            .subscribed()
            .iter()
            .map(|hook| hook.map(|id| id as usize))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&*pinned), ids(&generated));
    println!(
        "workload,block,order,backend,iterations,ns_per_hook,host_allocations,guest_allocations"
    );
    for (name, render, n) in [
        ("entity_batch", true, 100_000),
        ("tick", false, 300_000),
        ("scan_4096", true, 4_000),
    ] {
        for i in 0..2 {
            if name == "scan_4096" {
                // 64 by 64 positions, with 8 by 4 inside the query box.
                worlds[i].positions = (0..4096)
                    .map(|j| {
                        [
                            66. + 3. * f64::from(j % 64),
                            84. + 0.25 * f64::from(j % 4),
                            0.5 + 3. * f64::from(j / 64),
                        ]
                    })
                    .collect();
            }
            sample(probes[i].1, &mut worlds[i], render, n.min(20_000));
        }
        for block in 0..32 {
            for order in 0..2 {
                let i = order ^ (block % 2);
                let (backend, hooks) = probes[i];
                // SAFETY: both images are pinned for the entire benchmark.
                let counter = || unsafe { counters[i]() };
                let before = counter();
                let host_before = allocations::probe_allocations();
                let ns = sample(hooks, &mut worlds[i], render, n);
                let host_allocations = allocations::probe_allocations() - host_before;
                let guest_allocations = counter() - before;
                assert!(!generated.is_stopped());
                println!(
                    "{name},{block},{order},{backend},{n},{ns:.4},{host_allocations},{guest_allocations}"
                );
            }
        }
    }
}
