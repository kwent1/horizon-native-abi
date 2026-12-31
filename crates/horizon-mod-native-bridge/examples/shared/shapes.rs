//! One hook that makes the same host call many times, for each common argument and return shape.
use mod_api::*;
use std::hint::black_box;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Which call the next tick makes, and how often. Set by the host through `shapes_select`.
static SHAPE: AtomicU32 = AtomicU32::new(0);
static TIMES: AtomicU32 = AtomicU32::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn shapes_select(shape: u32, times: u32) {
    SHAPE.store(shape, Relaxed);
    TIMES.store(times, Relaxed);
}

pub const SWORD: &str = "minecraft:iron_sword";
/// A worn sword, as most calls about an item carry it.
pub fn sword(item: ItemKey) -> ItemStack {
    let mut stack = ItemStack::of(item);
    stack.set_damage(12);
    stack
}
/// The same sword with a name and an enchantment.
pub fn named_sword(item: ItemKey) -> ItemStack {
    let patch =
        r#"{"minecraft:custom_name":"Edge","minecraft:enchantments":{"minecraft:sharpness":5}}"#;
    let Ok(Tag::Compound(patch)) = parse_snbt(patch) else {
        panic!("the patch is a compound")
    };
    let mut stack = sword(item);
    stack.set_components(patch).unwrap();
    stack
}

#[derive(Default)]
pub struct Shapes;

#[mod_api::horizon_mod]
impl Hooks for Shapes {
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let host = black_box(host);
        let level = LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD);
        let entity = EntityRef::new(WorldEpoch::new(1), 77);
        let times = 0..TIMES.load(Relaxed);
        match SHAPE.load(Relaxed) {
            0 => times.for_each(|_| assert!(black_box(host.debug_overlay_visible()))),
            1 => times.for_each(|_| assert!(matches!(black_box(host.hud_mode()), HudMode::NoHud))),
            2 => times.for_each(|_| host.set_hud_mode(black_box(HudMode::NoHud))),
            3 => times.for_each(|_| assert!(black_box(host.set_pointer(black_box([1.0, 2.0]))))),
            4 => times.for_each(|_| {
                assert!(black_box(host.project(black_box([1.0, 2.0, 3.0]))).is_some());
            }),
            5 => times.for_each(|_| assert!(black_box(host.entity_is_valid(black_box(entity))))),
            6 => times.for_each(|_| {
                assert!(black_box(host.level(black_box("minecraft:overworld"))).is_some());
            }),
            7 => times.for_each(|_| {
                let text = black_box(host.translate(black_box("block.minecraft.stone")));
                assert_eq!(text.unwrap().len(), 5);
            }),
            8 => times.for_each(|_| {
                let batch = host.client_entity_batch(
                    black_box(level),
                    black_box((1.0, 2.0, 3.0)),
                    black_box((4.0, 5.0, 6.0)),
                );
                assert_eq!(black_box(batch).unwrap().0, 32);
            }),
            9 | 10 => {
                let item = host.item_key(&Identifier::parse(SWORD).unwrap()).unwrap();
                let stack = if SHAPE.load(Relaxed) == 9 {
                    sword(item)
                } else {
                    named_sword(item)
                };
                times.for_each(|_| {
                    let damage = host.item_modify_damage(black_box(&stack), black_box(6.0));
                    assert_eq!(black_box(damage), Some(7.0));
                });
            }
            11 => {
                let stack = sword(host.item_key(&Identifier::parse(SWORD).unwrap()).unwrap());
                times.for_each(|_| {
                    let left = host.item_crafting_remainder(black_box(&stack));
                    assert_eq!(black_box(left).unwrap().count(), 1);
                });
            }
            other => panic!("unknown shape {other}"),
        }
    }
}
