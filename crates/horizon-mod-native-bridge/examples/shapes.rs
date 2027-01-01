//! What one native call costs, by stage and by argument shape. Every check stays on.
//! Usage: `shapes <shapes_probe library> [shape]`, a trusted local build. Prints CSV, nanoseconds
//! each. With a shape's number, or 12 for an empty hook, it repeats that one for a sampling profiler.
//! With a number of calls after it, it makes that many and stops, for `tools/native_call_cost.py`.
#[path = "shared/shapes.rs"]
mod reference;
use horizon_mod_native_bridge::Module;
use mod_api::{prelude::*, wire::*, *};
use std::{hint::black_box, rc::Rc, time::Instant};

struct World(HudMode);
impl Host for World {}
mod_api::impl_host_areas!(World, except(block_states, entities, items));
impl EntitiesHost for World {
    fn level(&self, _: &str) -> Option<LevelRef> {
        Some(level())
    }
    fn entity_is_valid(&self, entity: EntityRef) -> bool {
        entity.id() == 77
    }
}
impl BlockStatesHost for World {
    fn item_crafting_remainder(&self, stack: &ItemStack) -> Option<ItemStack> {
        Some(stack.clone())
    }
}
impl ItemsHost for World {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        mod_api::__private::item_key_by_identifier(id)
    }
    fn item_modify_damage(&self, stack: &ItemStack, damage: f32) -> Option<f32> {
        Some(damage + stack.count() as f32)
    }
}
impl ClientHost for World {}
mod_api::impl_client_host_areas!(World, except(client_view, client_input, config));
impl ConfigClientHost for World {
    fn translate(&self, _: &str) -> Option<String> {
        Some("Stone".into())
    }
}
impl ClientInputClientHost for World {
    fn set_pointer(&self, at: [f32; 2]) -> bool {
        at == [1.0, 2.0]
    }
}
impl ClientViewClientHost for World {
    fn hud_mode(&self) -> HudMode {
        self.0
    }
    fn set_hud_mode(&mut self, mode: HudMode) {
        self.0 = mode;
    }
    fn debug_overlay_visible(&self) -> bool {
        true
    }
    fn project(&self, at: [f64; 3]) -> Option<[f32; 3]> {
        Some(at.map(|v| v as f32))
    }
    fn client_entity_batch(
        &self,
        _: LevelRef,
        _: (f64, f64, f64),
        _: (f64, f64, f64),
    ) -> Option<(u32, [u32; 64])> {
        Some((32, IDS))
    }
}
const IDS: [u32; 64] = [7; 64];
fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD)
}

struct NoResources;
impl ResourceCodec for NoResources {
    fn store(&self, _: Box<dyn std::any::Any>) -> Result<Id, WireError> {
        Err(WireError::Invalid("no resources"))
    }
    fn load(&self, _: Id, _: std::any::TypeId) -> Result<Box<dyn std::any::Any>, WireError> {
        Err(WireError::Invalid("no resources"))
    }
}

const SHAPES: [&str; 12] = [
    "() -> bool",
    "() -> enum",
    "(enum) -> ()",
    "([f32;2]) -> bool",
    "([f64;3]) -> Option<[f32;3]>",
    "(EntityRef) -> bool",
    "(&str) -> Option<LevelRef>",
    "(&str) -> Option<String>",
    "(LevelRef,box) -> 64 ids",
    "(&ItemStack,f32) -> Option<f32>",
    "the same, with a name and enchantment",
    "(&ItemStack) -> Option<ItemStack>",
];

/// The median of 15 blocks, each long enough for the clock.
fn median(times: u32, mut block: impl FnMut()) -> f64 {
    let mut samples: Vec<f64> = (0..16)
        .map(|_| {
            let start = Instant::now();
            block();
            start.elapsed().as_secs_f64() * 1e9 / f64::from(times)
        })
        .skip(1)
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[7]
}
fn stage(name: &str, mut one: impl FnMut()) {
    const N: u32 = 200_000;
    let ns = median(N, || (0..N).for_each(|_| one()));
    println!("stage,{name},{ns:.1}");
}

/// Writing `args` and `answer`, and reading each back, with the codec both sides use.
fn codec<A: Wire, R: Wire>(name: &str, args: impl Fn() -> A, answer: impl Fn() -> R) {
    let mut out = Writer::new();
    stage(&format!("encode {name}"), || {
        out.clear();
        out.put_owned(black_box(args()));
        black_box(out.bytes());
        out.clear();
        out.put_owned(black_box(answer()));
        black_box(out.bytes());
    });
    let (mut sent, mut back) = (Writer::new(), Writer::new());
    sent.put_owned(args());
    back.put_owned(answer());
    stage(&format!("decode {name}"), || {
        black_box(Reader::decode::<A>(black_box(sent.bytes())).unwrap());
        black_box(Reader::decode::<R>(black_box(back.bytes())).unwrap());
    });
    let bytes = [sent.bytes(), back.bytes()].concat();
    let mut to = Vec::with_capacity(bytes.len());
    stage(&format!("copy {name} ({} bytes)", bytes.len()), || {
        to.clear();
        to.extend_from_slice(black_box(&bytes));
        black_box(&to);
    });
}

fn main() {
    mod_api::__private::initialize().expect("install Horizon's phase and resource providers");
    mod_api::__private::resolve_items([reference::SWORD]).unwrap();
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let path = std::env::args().nth(1).expect("the shapes_probe library");
    // SAFETY: the tool is given only a trusted, freshly built probe.
    let library = unsafe { libloading::Library::new(path) }.unwrap();
    let library: &'static libloading::Library = Box::leak(Box::new(library));
    let package = PackageInfo::new(
        "bridge_probe".into(),
        "1.0.0".into(),
        PackageKind::Code,
        Side::Client,
        vec!["bridge_probe".into()],
        vec![],
    );
    // SAFETY: the probe is a process-lifetime cdylib made by `export!`.
    let native = unsafe {
        Module::attach(
            library,
            include_bytes!("shared/manifest.toml"),
            package.id(),
        )
    }
    .unwrap();
    native.initialize(&[package]).unwrap();
    // SAFETY: `shared/shapes.rs` exports this exact function.
    let select = unsafe {
        *library
            .get::<unsafe extern "C" fn(u32, u32)>(b"shapes_select\0")
            .unwrap()
    };
    let rust = reference::hooks();
    let mut world = World(HudMode::NoHud);
    if let Some(shape) = std::env::args().nth(2) {
        let shape = shape.parse::<u32>().expect("a shape's number");
        // SAFETY: setting two atomics in the pinned probe.
        unsafe { select(shape % 12, if shape == 12 { 0 } else { 1000 }) };
        if let Some(calls) = std::env::args().nth(3) {
            let calls = calls.parse::<u32>().expect("a number of calls");
            for _ in 0..if shape == 12 { calls } else { calls / 1000 } {
                native.client_tick_post(black_box(&mut world), &mut ClientTickPostEvent {});
            }
            assert!(!native.is_stopped(), "stopped at shape {shape}");
            return;
        }
        let end = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < end {
            for _ in 0..1000 {
                native.client_tick_post(black_box(&mut world), &mut ClientTickPostEvent {});
            }
        }
        return;
    }

    println!("kind,name,ns");
    // SAFETY: setting two atomics in the pinned probe.
    unsafe { select(0, 0) };
    stage("empty hook", || {
        native.client_tick_post(black_box(&mut world), &mut ClientTickPostEvent {});
    });
    let codec_of: Rc<dyn ResourceCodec> = Rc::new(NoResources);
    stage("resource scope", || {
        drop(black_box(ResourceScope::new(codec_of.clone())));
    });
    stage("phase check", || {
        black_box(mod_api::__private::access_allowed(
            black_box("hud_mode"),
            mod_api::__private::LoadAccess::ClientSetup,
        ));
    });
    codec("bool", || (), || true);
    codec("position", || [1.0f64, 2.0, 3.0], || Some([1.0f32; 3]));
    codec("entity", || EntityRef::new(WorldEpoch::new(1), 77), || true);
    codec(
        "text",
        || String::from("minecraft:overworld"),
        || Some(level()),
    );
    let item = mod_api::__private::item_key(reference::SWORD).unwrap();
    let named = reference::named_sword(item);
    codec("item", || reference::sword(item), || Some(1.0f32));
    codec("item with components", || named.clone(), || Some(1.0f32));
    codec(
        "batch",
        || (level(), (1.0f64, 2.0f64, 3.0f64), (4.0f64, 5.0f64, 6.0f64)),
        || Some((32u32, IDS)),
    );
    const N: u32 = 100_000;
    for (shape, name) in SHAPES.iter().enumerate() {
        // SAFETY: as above.
        unsafe { select(shape as u32, N) };
        reference::shapes_select(shape as u32, N);
        let mut tick = |hooks: &dyn Hooks| {
            median(N, || {
                hooks.client_tick_post(black_box(&mut world), &mut ClientTickPostEvent {});
            })
        };
        println!("rust call,{name},{:.1}", tick(&*rust));
        println!("native call,{name},{:.1}", tick(&native));
        assert!(!native.is_stopped(), "stopped at {name}");
    }
}
