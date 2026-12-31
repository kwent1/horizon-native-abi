//! Existing-API transport diagnostic, not a game/FPS benchmark.
//! Receives two trusted local libraries and their digests, optionally `--smoke`.
#[path = "shared/alloc.rs"]
mod allocations;
#[path = "shared/batch_columns.rs"]
mod columns;

use horizon_mod_native_bridge::Module;
use mod_api::{prelude::ClientViewClientHost, *};
use sha2::{Digest, Sha256};
use std::{cell::Cell, hint::black_box, path::Path, time::Instant};

#[derive(Default)]
struct World {
    n: usize,
    singleton: bool,
    corrupt: bool,
    calls: Cell<u64>,
    columns: Cell<u64>,
}

impl World {
    fn prepare(&mut self, n: usize, singleton: bool, corrupt: bool) {
        self.n = n;
        self.singleton = singleton;
        self.corrupt = corrupt;
        self.calls.set(0);
        self.columns.set(0);
    }

    // Fixture retained-column lookup, independent of the probe's literal oracle.
    fn height(x: i32, z: i32) -> Option<i32> {
        ((x + z).rem_euclid(7) != 0).then_some(64 + 2 * x - 3 * z)
    }
}

impl Host for World {}
mod_api::impl_host_areas!(World);
impl ClientHost for World {}
mod_api::impl_client_host_areas!(World, except(client_view));
impl ClientViewClientHost for World {
    #[inline(never)]
    fn client_surface_heights(
        &self,
        requested: &[(i32, i32)],
        heightmap: Heightmap,
    ) -> Result<Vec<Option<i32>>, String> {
        assert_eq!(heightmap, Heightmap::WorldSurface);
        let call = self.calls.get();
        if self.singleton {
            let column = (call % self.n as u64) as usize;
            assert_eq!(requested, &columns::COLUMNS[column..column + 1]);
        } else {
            assert_eq!(requested, &columns::COLUMNS[..self.n]);
        }
        self.calls.set(call + 1);
        self.columns
            .set(self.columns.get() + requested.len() as u64);
        let mut result: Vec<_> = requested.iter().map(|&(x, z)| Self::height(x, z)).collect();
        if self.corrupt && call == 0 {
            result[0] = Some(123456);
        }
        Ok(result)
    }
}

fn load(path: &str, digest: &str) -> &'static libloading::Library {
    let path = Path::new(path).canonicalize().expect("probe library path");
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
        digest.to_lowercase()
    );
    // SAFETY: accepted files are only trusted, matching local builds, verified by digest.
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

struct Route<'a> {
    name: &'static str,
    hooks: &'a dyn Hooks,
    select: unsafe extern "C" fn(u32, u32),
    allocations: unsafe extern "C" fn() -> u64,
    singleton: bool,
    abi: bool,
}

impl Route<'_> {
    fn new<'a>(
        name: &'static str,
        hooks: &'a dyn Hooks,
        library: &'static libloading::Library,
        singleton: bool,
        abi: bool,
    ) -> Route<'a> {
        // SAFETY: both pinned images export exactly these non-owning C functions.
        let (select, allocations) = unsafe {
            (
                *library.get(b"batch_crossing_select\0").unwrap(),
                *library.get(b"probe_allocations\0").unwrap(),
            )
        };
        Route {
            name,
            hooks,
            select,
            allocations,
            singleton,
            abi,
        }
    }

    fn prepare(&self, world: &mut World, n: usize, corrupt: bool) {
        world.prepare(n, self.singleton, corrupt);
        // SAFETY: the image lives for this process and the fixture validates lengths.
        unsafe { (self.select)(n as u32, u32::from(self.singleton)) };
    }

    fn one(&self, world: &World) -> Flow {
        let mut event = RenderFrameEvent { cancelled: false };
        black_box(self.hooks).render_frame(black_box(world), &mut event)
    }

    fn check_counts(&self, world: &World, n: usize, iterations: u64) {
        let width = n as u64;
        assert_eq!(world.columns.get(), iterations * width);
        assert_eq!(
            world.calls.get(),
            iterations * if self.singleton { width } else { 1 }
        );
    }

    fn verify(&self, world: &mut World, n: usize) {
        self.prepare(world, n, false);
        assert!(
            matches!(self.one(world), Flow::Continue),
            "{} width {n}: changed result",
            self.name
        );
        self.check_counts(world, n, 1);
        // A controlled wrong first answer must be detected, not simply counted.
        self.prepare(world, n, true);
        assert!(
            matches!(self.one(world), Flow::Cancel),
            "{} width {n}: ignored corrupted result",
            self.name
        );
        assert!(world.calls.get() > 0);
    }

    fn sample(&self, world: &mut World, n: usize, iterations: u64) -> (f64, u64, u64, u64, u64) {
        self.prepare(world, n, false);
        let host_before = allocations::probe_allocations();
        // SAFETY: the image is pinned, function returns its own allocation count.
        let guest_before = unsafe { (self.allocations)() };
        let start = Instant::now();
        for _ in 0..iterations {
            assert!(matches!(black_box(self.one(world)), Flow::Continue));
        }
        let elapsed = start.elapsed();
        // SAFETY: same pinned function and monotonic counter as before the block.
        let guest_allocations = unsafe { (self.allocations)() } - guest_before;
        let host_allocations = allocations::probe_allocations() - host_before;
        self.check_counts(world, n, iterations);
        let calls = world.calls.get();
        (
            elapsed.as_secs_f64() * 1e9 / iterations as f64,
            calls,
            if self.abi { calls } else { 0 },
            host_allocations,
            guest_allocations,
        )
    }
}

/// A shuffled four-route block followed by its reverse, so every route gets
/// each paired order position; fixed seed makes the experiment reproducible.
fn order(seed: &mut u64) -> [usize; 4] {
    let mut order = [0, 1, 2, 3];
    for i in (1..4).rev() {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        order.swap(i, (*seed % (i as u64 + 1)) as usize);
    }
    order
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert!(
        matches!(args.len(), 4 | 5),
        "generated library SHA256 pinned library SHA256 [--smoke]"
    );
    let smoke = args.get(4).is_some_and(|arg| arg == "--smoke");
    assert!(args.len() == 4 || smoke);
    assert!(
        !cfg!(debug_assertions) || smoke,
        "debug builds are smoke only; use release for timing"
    );
    mod_api::__private::initialize().expect("install phase and resource providers");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (&(x, z), &answer) in columns::COLUMNS.iter().zip(&columns::EXPECTED) {
        assert_eq!(World::height(x, z), answer, "fixture oracle disagrees");
    }
    let generated_library = load(&args[0], &args[1]);
    let package = PackageInfo::new(
        "bridge_probe".into(),
        "1.0.0".into(),
        PackageKind::Code,
        Side::Client,
        vec!["bridge_probe".into()],
        vec![],
    );
    // SAFETY: this is the trusted local fixture produced by export!, pinned for the process.
    let generated = unsafe {
        Module::attach(
            generated_library,
            include_bytes!("shared/manifest.toml"),
            package.id(),
        )
    }
    .unwrap();
    generated.initialize(&[package]).unwrap();
    let pinned_library = load(&args[2], &args[3]);
    // SAFETY: the control uses the exact compiler, graph and mod_api artifact of this executable.
    let pinned = unsafe {
        pinned_library
            .get::<unsafe fn() -> Box<dyn Hooks>>(b"benchmark_hooks\0")
            .unwrap()()
    };
    for image in [generated_library, pinned_library] {
        // SAFETY: both trusted fixture images export this exact non-mutating C marker.
        let debug = unsafe {
            image
                .get::<unsafe extern "C" fn() -> u32>(b"batch_crossing_debug_assertions\0")
                .unwrap()()
        };
        assert!(smoke || debug == 0, "debug probe image is smoke only");
    }
    let routes = [
        Route::new("rust_singleton", &*pinned, pinned_library, true, false),
        Route::new("rust_batch", &*pinned, pinned_library, false, false),
        Route::new("abi_singleton", &generated, generated_library, true, true),
        Route::new("abi_batch", &generated, generated_library, false, true),
    ];
    let mut world = World::default();
    for n in [1, 8, 32, 64] {
        for route in &routes {
            route.verify(&mut world, n);
        }
    }
    assert!(!generated.is_stopped());
    eprintln!("16 positive and 16 controlled corruption checks passed");
    println!(
        "mode,columns,block,order,route,iterations,ns_per_hook,host_calls,abi_crossings,host_allocations,guest_allocations"
    );
    let mut seed = 716243u64;
    let blocks = if smoke { 4 } else { 32 };
    let mode = if smoke { "smoke" } else { "release" };
    for n in [1, 8, 32, 64] {
        let iterations = if smoke { 4 } else { 65536 / n as u64 };
        for route in &routes {
            route.sample(&mut world, n, iterations.min(16));
        }
        let mut shuffled = [0; 4];
        for block in 0..blocks {
            if block % 2 == 0 {
                shuffled = order(&mut seed);
            } else {
                shuffled.reverse();
            }
            for (position, i) in shuffled.iter().copied().enumerate() {
                let route = &routes[i];
                let (ns, calls, crossings, host, guest) = route.sample(&mut world, n, iterations);
                assert!(!generated.is_stopped());
                println!(
                    "{mode},{n},{block},{position},{},{iterations},{ns:.4},{calls},{crossings},{host},{guest}",
                    route.name
                );
            }
        }
    }
}
