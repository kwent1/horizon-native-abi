//! The same registered callback implementations are used by exact Rust and the ABI.
use mod_api::*;
use std::sync::Arc;

struct MapperType;
struct Mapper(String);
impl BiomeMapperType for MapperType {
    fn decode(&self, config: &str) -> Result<Arc<dyn BiomeMapper>, String> {
        if config.is_empty() {
            Err("empty mapper input".into())
        } else {
            Ok(Arc::new(Mapper(config.to_owned())))
        }
    }
}
impl BiomeMapper for Mapper {
    fn additional_biomes(&self) -> Vec<String> {
        vec!["shape_probe:雪".into(), "shape_probe:é".into()]
    }
    fn map(&self, base: &str, [x, y, z]: [i32; 3], seed: i64) -> Result<Option<u16>, String> {
        if base != self.0 {
            return Ok(None);
        }
        if y < 0 {
            return Err(format!("{x}/{y}/{z}"));
        }
        Ok(Some((seed as u16).rotate_left(3)))
    }
}

struct DensityType;
struct Density(f32);
impl DensityFunctionType for DensityType {
    fn decode(&self, json: &str) -> Result<Arc<dyn DensityFunction>, String> {
        if json == "positive" {
            Ok(Arc::new(Density(0.25)))
        } else if json == "negative" {
            Ok(Arc::new(Density(-0.25)))
        } else {
            Err("unknown slope".into())
        }
    }
}
impl DensityFunction for Density {
    fn range(&self) -> [f32; 2] {
        [-1000.0, 1000.0]
    }
    fn varies_with_y(&self) -> bool {
        false
    }
    fn sample(&self, [x, _, z]: [i32; 3], seed: i64) -> f32 {
        (x + z) as f32 * self.0 + (seed % 7) as f32
    }
}

fn transform(data: &Compound, transform: StructureTransform) -> Result<Compound, TransformRefusal> {
    if data.is_empty() {
        return Err(TransformRefusal::new("empty fixture"));
    }
    assert_eq!(transform.rotation, StructureRotation::Clockwise90);
    assert_eq!(transform.mirror, StructureMirror::FrontBack);
    let mut changed = data.clone();
    let remove = changed
        .keys()
        .find(|key| key.to_string_lossy() == "remove")
        .cloned()
        .unwrap();
    assert_eq!(changed.remove(&remove), Some(Tag::Long(i64::MIN + 3)));
    changed.insert("é雪".into(), Tag::IntArray(vec![i32::MIN, 0, i32::MAX]));
    Ok(changed)
}

#[derive(Default)]
struct Walk(u32);
impl Goal for Walk {
    fn flags(&self) -> GoalFlags {
        GoalFlags::MOVE
    }
    fn name(&self) -> &'static str {
        "ShapeWalk"
    }
    fn can_use(&mut self, cx: &mut GoalContext<'_>) -> bool {
        assert_eq!(cx.mob().entity().id(), 42);
        self.0 += 1;
        let first = cx.random().next_int();
        assert!(cx.move_to([f64::from(first), -2.5, 3.0], 1.25));
        let _ = cx.random().next_int();
        self.0.is_multiple_of(2)
    }
}
struct Brain;
#[mod_api::horizon_part]
impl EntityPart for Brain {
    fn register_goals(&self, goals: &mut GoalRegistrar<'_>) {
        assert_eq!(goals.mob().id(), "minecraft:zombie");
        goals.add_goal(19, Walk::default());
    }
}

struct Buttons;
#[mod_api::horizon_part]
impl MenuPart for Buttons {
    fn menu_button_click(&self, _: &mut dyn ServerHost, event: &mut MenuButtonClickEvent<'_>) {
        assert_eq!(
            (
                event.menu,
                event.context.player,
                event.context.player_entity_id
            ),
            ("shape_probe:menu", u128::MAX - 13, -7)
        );
        assert_eq!(event.context.id, -21);
        assert_eq!(event.carried.as_ref().unwrap().count(), 3);
        match (&mut event.entity, event.context.pos) {
            (Some(entity), Some([1, 2, 3])) => {
                assert_eq!(entity.data.as_slice(), [i32::MIN, 87]);
                entity.data.push(123);
            }
            (None, None) => {}
            _ => panic!("optional menu block entity disagrees with context"),
        }
        *event.carried = None;
    }
}

struct Equip;
#[mod_api::horizon_part]
impl ItemPart for Equip {
    fn can_equip(&self, _: &dyn Host, event: &mut CanEquipEvent<'_>) {
        assert_eq!(event.entity.id(), 42);
        assert_eq!(event.kind, "minecraft:zombie");
        event.can_equip = event.slot == "head" && event.stack.count() == 3;
    }
}

struct Items(u32);
impl ResourceHandler<ItemResource> for Items {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        3
    }
    fn resource(&self, _: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        assert!(index < 3);
        None
    }
    fn amount(&self, _: &mut dyn ServerHost, index: usize) -> u32 {
        assert!(index < 3);
        self.0 + index as u32
    }
    fn capacity(&self, _: &mut dyn ServerHost, _: usize, _: &ItemResource) -> u32 {
        0
    }
    fn insert(
        &self,
        _: &mut dyn ServerHost,
        _: &Transaction,
        _: usize,
        _: &ItemResource,
        _: u32,
    ) -> u32 {
        0
    }
    fn extract(
        &self,
        _: &mut dyn ServerHost,
        _: &Transaction,
        _: usize,
        _: &ItemResource,
        _: u32,
    ) -> u32 {
        0
    }
}

struct StoredEnergy(u64);
impl LongEnergyHandler for StoredEnergy {
    fn amount(&self, _: &mut dyn ServerHost) -> u64 {
        self.0
    }
    fn capacity(&self, _: &mut dyn ServerHost) -> u64 {
        u64::MAX
    }
    fn insert(&self, _: &mut dyn ServerHost, _: &Transaction, _: u64) -> u64 {
        0
    }
    fn extract(&self, _: &mut dyn ServerHost, _: &Transaction, _: u64) -> u64 {
        0
    }
}

struct CellPart;
#[mod_api::horizon_part]
impl BlockPart for CellPart {}
#[mod_api::horizon_part]
impl BlockEntityPart for CellPart {
    fn block_entity_ticks(&self, _: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }
    fn block_entity_tick(&self, _: &mut dyn ServerHost, event: &mut BlockEntityTickEvent<'_>) {
        assert_eq!(event.entity.id(), "shape_probe:transform");
        match event.pos {
            [1, 2, 3] => {
                event.entity.data.extend([i32::MIN, 87]);
                *event.reply = BlockEntityTickReply::Changed;
            }
            [2, 3, 4] => {
                event.entity.data.push(99);
                *event.reply = BlockEntityTickReply::Unchanged;
            }
            _ => panic!("unexpected tick coordinate"),
        }
    }
}

struct PartPayload;
impl IPayloadHandler for PartPayload {
    fn handle(
        &self,
        payload: PayloadBytes,
        cx: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let marker = match payload.0.as_slice() {
            [1] => {
                assert_eq!(cx.client_host().err(), Some(PayloadContextError::WrongSide));
                assert_eq!(cx.server_host().unwrap().game_version(), "fixture-version");
                11
            }
            [2] => {
                assert_eq!(cx.server_host().err(), Some(PayloadContextError::WrongSide));
                assert_eq!(cx.client_host().unwrap().game_version(), "fixture-version");
                22
            }
            _ => return Err(PayloadHandleError::Failed("not a fixture message".into())),
        };
        assert_eq!(
            cx.reply(
                &PayloadId("shape_probe:fixture".into()),
                PayloadBytes(vec![marker, 255])
            ),
            Ok(PayloadAccepted::Queued)
        );
        Ok(())
    }
}

pub(super) fn register(r: &mut dyn Registrar) {
    r.register_biome_mapper_type("mapper", MapperType);
    r.register_density_function_type("density", DensityType);
    let kind = r
        .block_entity_type("transform")
        .blocks(&["shape_probe:fixture_block"])
        .transform(transform)
        .build();
    r.block_entity_part(&kind, CellPart).unwrap();
    let block = r.block_key("shape_probe:fixture_block");
    r.block_container(
        &block,
        ModContainer {
            slots: 7,
            faces: [vec![0, 3], vec![2], vec![], vec![6, 1], vec![5], vec![4]],
            inputs: vec![1, 3, 5],
            outputs: vec![0, 6],
            menu: Some("shape_probe:menu".into()),
        },
    );
    r.payload_handlers().registrar("1").play_bidirectional(
        PayloadId("shape_probe:fixture".into()),
        Arc::new(PartPayload),
        Some(Arc::new(PartPayload)),
    );
    r.entity_part("minecraft:zombie", Brain);
    r.menu_part("shape_probe:menu", Buttons);
    let item = r.item_key("minecraft:stick");
    r.item_part(item, Equip);
    r.entity_capability(&ENTITY_ITEMS, "minecraft:zombie", |_, entity, ()| {
        (entity.id() == 42)
            .then(|| Box::new(Items(entity.id())) as Box<dyn ResourceHandler<ItemResource>>)
    });
    // Call another provider through a host capability lookup. In the ABI this is
    // the reverse (held) direction and it returns a scoped handler of its own.
    r.entity_capability(
        &ENTITY_ENERGY_LONG,
        "minecraft:zombie",
        |host, entity, side| {
            assert_eq!(side, Some(Direction::North));
            let mut index = 0;
            let (provider, owner, before) = host.capability_providers().entity_provider(
                ENTITY_ITEMS.name,
                "minecraft:zombie",
                &mut index,
            )?;
            assert_eq!((owner, before), ("shape_probe", false));
            let provider = provider.lookup(&ENTITY_ITEMS).unwrap();
            let items = provider.provide(host, entity, ())?;
            assert_eq!(items.size(host), 3);
            let amount = items.amount(host, 2);
            drop(items);
            let mut container_index = 0;
            let container = host
                .capability_providers()
                .item_container_provider("minecraft:stick", &mut container_index)?;
            assert_eq!(container_index, 1);
            let slots = container.slots(host)?;
            assert_eq!(slots, 17);
            Some(Box::new(StoredEnergy(
                (1 << 49) + u64::from(amount) + u64::from(slots),
            )) as Box<dyn LongEnergyHandler>)
        },
    );
}
