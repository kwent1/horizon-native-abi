//! Untimed validation of the full-game benchmark guest using a real loaded library.
#[path = "../../../tools/native_frame_bench/abi_workload.rs"]
mod workload;

use horizon_mod_native_bridge::Module;
use mod_api::{
    prelude::{ClientSession, ClientViewClientHost, ServicesClientHost},
    *,
};
use sha2::{Digest, Sha256};
use std::{cell::Cell, path::PathBuf};

struct World {
    present: bool,
    result: Option<(u32, [u32; 64])>,
    level_reads: Cell<u32>,
    queries: Cell<u32>,
}

fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(71), DimensionKey::OVERWORLD)
}

impl Host for World {}
mod_api::impl_host_areas!(World);
impl ClientHost for World {}
mod_api::impl_client_host_areas!(World, except(client_view, services));
impl ServicesClientHost for World {
    fn client_session(&self) -> &dyn ClientSession {
        self
    }
}
impl ClientSession for World {
    fn client_level(&self) -> Option<LevelRef> {
        self.level_reads.set(self.level_reads.get() + 1);
        self.present.then(level)
    }
}
impl ClientViewClientHost for World {
    fn client_entity_batch(
        &self,
        world: LevelRef,
        min: (f64, f64, f64),
        max: (f64, f64, f64),
    ) -> Option<(u32, [u32; 64])> {
        assert_eq!(
            (world, min, max),
            (level(), (113., 83.5, 53.), (137., 86., 65.))
        );
        self.queries.set(self.queries.get() + 1);
        self.result
    }
}

fn check(path: PathBuf, digest: &str) {
    mod_api::__private::initialize().unwrap();
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let path = path.canonicalize().unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
        digest
    );
    // SAFETY: only the trusted locally built frame example, verified above, is used.
    let library = unsafe { libloading::Library::new(path).unwrap() };
    // SAFETY: the package bytes are the exact manifest embedded in this local guest.
    let module = unsafe {
        Module::attach(
            Box::leak(Box::new(library)),
            include_bytes!("shared/frame-manifest.toml"),
            "fixture",
        )
    }
    .unwrap();
    module
        .initialize(&[PackageInfo::new(
            "fixture".into(),
            "1.0.0".into(),
            PackageKind::Code,
            Side::Client,
            vec!["fixture".into()],
            vec![],
        )])
        .unwrap();
    assert_eq!(module.subscribed().len(), 1);

    let ids = std::array::from_fn(|i| (i as u32 + 1) * 17);
    let mut cases = vec![
        (false, Some((32, ids)), Flow::Cancel),
        (true, None, Flow::Cancel),
    ];
    for n in [0, 1, 31, 33, 64, 65, u32::MAX] {
        cases.push((true, Some((n, ids)), Flow::Cancel));
    }
    for i in 0..32 {
        let mut bad = ids;
        bad[i] = 0;
        cases.push((true, Some((32, bad)), Flow::Cancel));
        bad[i] = ids[(i + 1) % 32];
        cases.push((true, Some((32, bad)), Flow::Cancel));
    }
    cases.push((true, Some((32, ids)), Flow::Continue));
    let count = cases.len();
    for (case, (present, result, expected)) in cases.into_iter().enumerate() {
        for generated in [false, true] {
            let world = World {
                present,
                result,
                level_reads: Cell::new(0),
                queries: Cell::new(0),
            };
            let actual = if generated {
                module.render_frame(&world, &mut RenderFrameEvent { cancelled: false })
            } else {
                workload::run(&world)
            };
            assert_eq!(actual, expected, "case {case}, generated={generated}");
            assert_eq!(world.level_reads.get(), 1);
            assert_eq!(world.queries.get(), u32::from(present));
            assert!(!module.is_stopped(), "case {case}");
        }
    }
    println!(
        "{count} frame workload cases passed on direct Rust and the compiled generated ABI guest"
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 2, "generated_frame_probe library and SHA-256");
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || check(PathBuf::from(&args[0]), &args[1]))
        .unwrap()
        .join()
        .unwrap();
}
