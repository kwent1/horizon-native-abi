//! Observe callbacks after real registration, on both exact Rust and the ABI.
use horizon_mod_native_bridge::Module;
use mod_api::{
    __private::{ModPhase, PhaseOwner, RuleSchema},
    item::menu::MenuButtonClickContext,
    prelude::ConfigHost,
    *,
};

struct World;
impl Host for World {}
mod_api::impl_host_areas!(World, except(config));
impl ConfigHost for World {
    fn game_version(&self) -> &'static str {
        "fixture-version"
    }
}
impl ClientHost for World {}
mod_api::impl_client_host_areas!(World);
impl ServerHost for World {}
mod_api::impl_server_host_areas!(World);

#[derive(Default)]
struct Goals(Vec<(i32, Box<dyn Goal>)>);
impl GoalRegistrarBackend for Goals {
    fn add_goal(&mut self, priority: i32, goal: Box<dyn Goal>) {
        self.0.push((priority, goal));
    }
    fn add_target_goal(&mut self, _: i32, _: Box<dyn Goal>) {
        panic!("unexpected target goal")
    }
    fn mob_id(&self) -> &str {
        "minecraft:zombie"
    }
}
fn entity() -> EntityRef {
    EntityRef::new(WorldEpoch::new(1), 42)
}
struct Mob {
    random: LegacyRandom,
    moves: Vec<([f64; 3], f64, u64)>,
}
impl GoalCxBackend for Mob {
    fn host(&self) -> &dyn Host {
        &World
    }
    fn mob(&self) -> MobRef {
        MobRef::new(entity())
    }
    fn random(&mut self) -> &mut LegacyRandom {
        &mut self.random
    }
    fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool {
        self.moves.push((at, speed, self.random.state()));
        true
    }
    fn move_to_path(&mut self, _: Vec<PathNode>, _: f64) -> Result<(), MoveToPathError> {
        unreachable!()
    }
    fn stop_navigation(&mut self) {
        unreachable!()
    }
    fn look_at(&mut self, _: [f64; 3]) {
        unreachable!()
    }
    fn set_target(&mut self, _: Option<LivingRef>) -> bool {
        unreachable!()
    }
    fn jump(&mut self) {
        unreachable!()
    }
    fn delta_movement(&self) -> [f64; 3] {
        unreachable!()
    }
    fn set_delta_movement(&mut self, _: [f64; 3]) -> bool {
        unreachable!()
    }
    fn add_delta_movement(&mut self, _: [f64; 3]) -> bool {
        unreachable!()
    }
}

#[derive(Debug, PartialEq)]
struct Trace {
    biome: (
        Vec<String>,
        Result<Option<u16>, String>,
        Result<Option<u16>, String>,
        Result<Option<u16>, String>,
    ),
    density: ([f32; 2], bool, f32, [f32; 4]),
    transform: Compound,
    moves: Vec<([f64; 3], f64, u64)>,
    goal_answers: Vec<bool>,
    random: u64,
    equip: Vec<bool>,
    items: (usize, Vec<u32>),
    energy: (u64, u64),
    block_data: Vec<i32>,
    payload_replies: Vec<Vec<u8>>,
    worldgen: Vec<String>,
    special: super::shape_special::Trace,
}

struct PayloadContext {
    world: World,
    side: PayloadDirection,
    replies: Vec<Vec<u8>>,
}
impl IPayloadContext for PayloadContext {
    fn player(&self) -> Result<PlayerRef, PayloadContextError> {
        Err(PayloadContextError::NoPlayer)
    }
    fn flow(&self) -> PayloadDirection {
        self.side
    }
    fn protocol(&self) -> PayloadProtocol {
        PayloadProtocol::Play
    }
    fn connection_type(&self) -> ConnectionType {
        ConnectionType::Horizon
    }
    fn server_host(&mut self) -> Result<&mut dyn ServerHost, PayloadContextError> {
        if self.side == PayloadDirection::ToServer {
            Ok(&mut self.world)
        } else {
            Err(PayloadContextError::WrongSide)
        }
    }
    fn client_host(&mut self) -> Result<&mut dyn ClientHost, PayloadContextError> {
        if self.side == PayloadDirection::ToClient {
            Ok(&mut self.world)
        } else {
            Err(PayloadContextError::WrongSide)
        }
    }
    fn reply(
        &mut self,
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> Result<PayloadAccepted, PayloadSendError> {
        assert_eq!(id.0, "shape_probe:fixture");
        self.replies.push(bytes.0);
        Ok(PayloadAccepted::Queued)
    }
    fn check_payload_token(&self, _: &PayloadToken) -> Result<(), PayloadSendError> {
        unreachable!()
    }
    fn disconnect(&mut self, _: Text) {
        unreachable!()
    }
    fn enqueue_work(
        &mut self,
        _: std::sync::Arc<dyn PayloadWork>,
    ) -> Result<PayloadWorkStatus, PayloadContextError> {
        unreachable!()
    }
}

fn trace(hooks: Box<dyn Hooks>, native: bool) -> Trace {
    let schema = RuleSchema {
        category: &|_| false,
        position: &|_| None,
        rule_count: 0,
    };
    let mods = [ModEntry::new("shape_probe", hooks)];
    {
        let _registration = PhaseOwner::scope(ModPhase::Registration);
        mod_api::__private::install_parts(&mods, &schema, |_| false).unwrap();
    }
    mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();
    let worldgen = super::shape_imports::registered_worldgen_trace();
    let special =
        super::shape_special::trace(mod_api::__private::game::Fields::fields(&mods[0]).hooks);
    let (id, mapper_type) = mod_api::__private::biome_mapper_type_declarations().remove(0);
    assert_eq!(id, "shape_probe:mapper");
    let (id, owner, density_type) =
        mod_api::__private::density_function_type_declarations().remove(0);
    assert_eq!((id, owner), ("shape_probe:density", "shape_probe"));
    let transform = mod_api::__private::block_entity_transform("shape_probe:transform")
        .expect("registered transform");
    let data: Compound = [
        ("remove".into(), Tag::Long(i64::MIN + 3)),
        ("keep".into(), Tag::List(vec![Tag::Int(17), Tag::Int(-6)])),
    ]
    .into();
    let operation =
        StructureTransform::new(StructureRotation::Clockwise90, StructureMirror::FrontBack);
    // Registered values leave registration and are called from a different worker thread.
    let (biome, density, changed) = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _world = PhaseOwner::scope(ModPhase::World);
                assert_eq!(
                    mapper_type.decode("").err().as_deref(),
                    Some("empty mapper input")
                );
                let mapper = mapper_type.decode("minecraft:forest").unwrap();
                let biome = (
                    mapper.additional_biomes(),
                    mapper.map("minecraft:forest", [1, 2, 3], i64::MAX - 17),
                    mapper.map("minecraft:desert", [1, 2, 3], -7),
                    mapper.map("minecraft:forest", [1, -2, 3], i64::MIN),
                );
                assert_eq!(
                    density_type.decode("bad").err().as_deref(),
                    Some("unknown slope")
                );
                let plane = density_type.decode("positive").unwrap();
                let other = density_type.decode("negative").unwrap();
                assert_eq!(other.sample([8, 99, -4], 7), -1.0);
                let mut out = [-999.0; 4];
                plane.fill([2, 5, 6], [2, 3, 4], [2, 2, 1], -2, &mut out);
                let density = (
                    plane.range(),
                    plane.varies_with_y(),
                    plane.sample([-12, 99, 4], 7),
                    out,
                );
                assert_eq!(
                    transform
                        .transform(&Compound::new(), operation)
                        .unwrap_err()
                        .reason,
                    "empty fixture"
                );
                let changed = transform.transform(&data, operation).unwrap();
                (biome, density, changed)
            })
            .join()
            .unwrap()
    });
    assert_eq!(data.len(), 2);
    assert_eq!(
        changed,
        [
            ("keep".into(), Tag::List(vec![Tag::Int(17), Tag::Int(-6)])),
            ("é雪".into(), Tag::IntArray(vec![i32::MIN, 0, i32::MAX])),
        ]
        .into()
    );
    assert_eq!(
        biome,
        (
            vec!["shape_probe:雪".into(), "shape_probe:é".into()],
            Ok(Some(((i64::MAX - 17) as u16).rotate_left(3))),
            Ok(None),
            Err("1/-2/3".into())
        )
    );
    assert_eq!(
        density,
        ([-1000.0, 1000.0], false, -2.0, [0.0, 0.0, 0.5, 0.5])
    );

    let parts = mod_api::__private::entity_parts();
    let part = &parts.entity_parts("minecraft:zombie")[0];
    assert_eq!(part.mod_id(), "shape_probe");
    let mut goals = Goals::default();
    part.part()
        .register_goals(&mut GoalRegistrar::new(&mut goals));
    let (priority, mut goal) = goals.0.remove(0);
    assert_eq!(
        (priority, goal.flags(), goal.name()),
        (19, GoalFlags::MOVE, "ShapeWalk")
    );
    assert!(goals.0.is_empty());
    let mut mob = Mob {
        random: LegacyRandom::new(123),
        moves: vec![],
    };
    let goal_answers = (0..3)
        .map(|_| goal.can_use(&mut GoalContext::new(&mut mob)))
        .collect::<Vec<_>>();
    assert_eq!(goal_answers, [false, true, false]);
    let mut expected_random = LegacyRandom::new(123);
    let mut expected_moves = Vec::new();
    for _ in 0..3 {
        let first = expected_random.next_int();
        expected_moves.push(([f64::from(first), -2.5, 3.0], 1.25, expected_random.state()));
        let _ = expected_random.next_int();
    }
    assert_eq!(mob.moves, expected_moves);
    assert_eq!(mob.random.state(), expected_random.state());
    drop(goal);

    // The prepared callback uses an actual engine lease. The direct Rust route needs no lease.
    let stack =
        ItemStack::new(mod_api::__private::item_key("minecraft:stick").unwrap(), 3).unwrap();
    let row = EquipReadRow {
        living: true,
        ..EquipReadRow::new(entity())
    };
    assert!(mod_api::__private::item_listens(
        HookId::CanEquip,
        "minecraft:stick"
    ));
    let mut equip = Vec::new();
    for _ in 0..2 {
        let leases = mod_api::__private::prepare_equip_parts(
            &stack,
            &["minecraft:zombie"],
            std::slice::from_ref(&row),
        )
        .unwrap();
        assert_eq!(leases.len(), usize::from(native));
        for (slot, initial) in [("head", false), ("chest", true)] {
            let mut actual = initial;
            dispatch_can_equip(
                &World,
                &stack,
                slot,
                LivingRef::new(entity()),
                "minecraft:zombie",
                &mut actual,
            );
            equip.push(actual);
        }
        drop(leases);
    }
    assert_eq!(equip, [true, false, true, false]);

    // Reach the registered provider itself, checking returned scoped handler calls and None.
    let mut world = World;
    let mut index = 0;
    let (provider, owner, before) = world
        .capability_providers()
        .entity_provider(ENTITY_ITEMS.name, "minecraft:zombie", &mut index)
        .unwrap();
    assert_eq!((owner, before), ("shape_probe", false));
    let provider = provider.lookup(&ENTITY_ITEMS).unwrap();
    assert!(
        provider
            .provide(&mut world, EntityRef::new(WorldEpoch::new(1), 0), ())
            .is_none()
    );
    let item_trace = || {
        let mut world = World;
        let items = provider.provide(&mut world, entity(), ()).unwrap();
        let size = items.size(&mut world);
        let amounts = (0..size)
            .map(|index| {
                assert!(items.resource(&mut world, index).is_none());
                items.amount(&mut world, index)
            })
            .collect::<Vec<_>>();
        drop(items);
        (size, amounts)
    };
    let items = item_trace();
    assert_eq!(items, (3, vec![42, 43, 44]));
    assert_eq!(item_trace(), items);
    let (energy_provider, owner, before) = world
        .capability_providers()
        .entity_provider(ENTITY_ENERGY_LONG.name, "minecraft:zombie", &mut 0)
        .unwrap();
    assert_eq!((owner, before), ("shape_probe", false));
    let energy_provider = energy_provider.lookup(&ENTITY_ENERGY_LONG).unwrap();
    assert!(
        energy_provider
            .provide(
                &mut world,
                EntityRef::new(WorldEpoch::new(1), 0),
                Some(Direction::North)
            )
            .is_none()
    );
    let handler = energy_provider
        .provide(&mut world, entity(), Some(Direction::North))
        .unwrap();
    let energy = (handler.amount(&mut world), handler.capacity(&mut world));
    assert_eq!(energy, ((1 << 49) + 61, u64::MAX));
    drop(handler);
    // A mutable borrowed view accepts Changed and discards Unchanged modifications.
    let mut block = ModBlockEntity::new("shape_probe:transform".into(), Default::default());
    let mut ticks = false;
    dispatch_block_entity_ticks(&World, "shape_probe:fixture_block", &mut ticks);
    assert!(ticks);
    for (pos, reply) in [
        ([1, 2, 3], BlockEntityTickReply::Changed),
        ([2, 3, 4], BlockEntityTickReply::Unchanged),
    ] {
        let mut actual = BlockEntityTickReply::Unchanged;
        dispatch_block_entity_tick(&mut world, &mut actual, pos, &mut block);
        assert_eq!(actual, reply);
        assert_eq!(block.data, [i32::MIN, 87]);
    }
    let mut carried = Some(stack.clone());
    dispatch_menu_button_click(
        &mut world,
        "shape_probe:menu",
        &MenuButtonClickContext::new(u128::MAX - 13, -7, Some([1, 2, 3]), -21),
        Some(&mut block),
        &mut carried,
    );
    assert!(carried.is_none());
    assert_eq!(block.data, [i32::MIN, 87, 123]);
    let mut carried = Some(stack.clone());
    dispatch_menu_button_click(
        &mut world,
        "shape_probe:menu",
        &MenuButtonClickContext::new(u128::MAX - 13, -7, None, -21),
        None,
        &mut carried,
    );
    assert!(carried.is_none());
    let block_data = block.data.clone();
    let container = world
        .capability_providers()
        .block_container("shape_probe:fixture_block")
        .expect("registered container");
    assert_eq!(
        container,
        ModContainer {
            slots: 7,
            faces: [vec![0, 3], vec![2], vec![], vec![6, 1], vec![5], vec![4]],
            inputs: vec![1, 3, 5],
            outputs: vec![0, 6],
            menu: Some("shape_probe:menu".into())
        }
    );
    // Registered bidirectional handler, with opposite-world errors and successful borrowing.
    let payloads = mod_api::__private::game::installed_payloads().unwrap();
    let mut payload_replies = Vec::new();
    for (side, marker) in [
        (PayloadDirection::ToServer, 1),
        (PayloadDirection::ToClient, 2),
    ] {
        let receiver = payloads
            .handler("shape_probe:fixture", PayloadProtocol::Play, side)
            .unwrap();
        let mut cx = PayloadContext {
            world: World,
            side,
            replies: vec![],
        };
        assert_eq!(
            receiver.handle(PayloadBytes(vec![0]), &mut cx),
            Err(PayloadHandleError::Failed("not a fixture message".into()))
        );
        assert!(cx.replies.is_empty());
        receiver
            .handle(PayloadBytes(vec![marker]), &mut cx)
            .unwrap();
        assert_eq!(cx.replies, [vec![marker * 11, 255]]);
        payload_replies.extend(cx.replies);
    }
    Trace {
        biome,
        density,
        transform: changed,
        moves: mob.moves,
        goal_answers,
        random: mob.random.state(),
        equip,
        items,
        energy,
        block_data,
        payload_replies,
        worldgen,
        special,
    }
}

pub(super) fn compare(
    reference: Box<dyn Hooks>,
    generated: &Module,
) -> Vec<(&'static str, &'static str)> {
    let expected = trace(reference, false);
    let actual = trace(Box::new(generated.clone()), true);
    assert!(!generated.is_stopped());
    assert_eq!(expected, actual);
    let mut claims = vec![
        (
            "export:BiomeMapperType::decode",
            "export:return:handler-arc",
        ),
        (
            "export:BiomeMapperType::decode",
            "export:return:handler-shared",
        ),
        ("export:BiomeMapperType::decode", "export:return:result"),
        (
            "export:BiomeMapperType::decode",
            "export:arg:string:Borrowed",
        ),
        ("export:BiomeMapper::map", "export:arg:primitive:i64"),
        ("export:BiomeMapper::map", "export:arg:primitive:i32"),
        ("export:BiomeMapper::map", "export:arg:array"),
        ("export:BiomeMapper::map", "export:return:primitive:u16"),
        ("export:BiomeMapper::map", "export:return:option"),
        (
            "export:BiomeMapper::additional_biomes",
            "export:return:list:Vec",
        ),
        (
            "export:BiomeMapper::additional_biomes",
            "export:return:string:Owned",
        ),
        ("export:DensityFunction::range", "export:return:array"),
        (
            "export:DensityFunction::range",
            "export:return:primitive:f32",
        ),
        (
            "export:DensityFunction::varies_with_y",
            "export:return:primitive:bool",
        ),
        ("export:DensityFunction::fill", "export:arg:primitive:usize"),
        ("export:DensityFunction::fill", "export:arg:list:Slice"),
        ("export:DensityFunction::fill", "export:arg:primitive:f32"),
        ("export:DensityFunction::fill", "export:arg:mut-ref"),
        (
            "export:BlockEntityTransform::transform",
            "export:arg:list:Map(\"std::collections::BTreeMap\")",
        ),
        ("export:BlockEntityTransform::transform", "export:arg:tuple"),
        ("export:BlockEntityTransform::transform", "export:arg:ref"),
        (
            "export:BlockEntityTransform::transform",
            "export:return:list:Map(\"std::collections::BTreeMap\")",
        ),
        (
            "export:BlockEntityTransform::transform",
            "export:return:tuple",
        ),
        (
            "export:BlockEntityTransform::transform",
            "export:return:named-wire",
        ),
        ("export:GoalCalls::name", "export:return:string:Static"),
        ("export:GoalCalls::can_use", "export:arg:named-frame"),
        ("export:GoalCalls::can_use", "export:return:primitive:bool"),
        ("export:ItemPart::can_equip", "export:prepared-hook"),
        ("export:ItemPart::can_equip", "export:arg:borrowed-record"),
        ("export:ItemPart::can_equip", "export:arg:frame-ref"),
        ("export:ItemPart::can_equip", "export:arg:primitive:bool"),
        ("export:ItemPart::can_equip", "export:return:unit"),
        (
            "export:ItemPart::item_subscribed",
            "export:return:list:Slice",
        ),
        ("export:ItemPart::item_subscribed", "export:subscription"),
        (
            "export:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "export:arg:unit",
        ),
        (
            "export:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "export:arg:frame-mut",
        ),
        (
            "export:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "export:arg:named-wire",
        ),
        (
            "export:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "export:return:handler-thread-local",
        ),
        (
            "export:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "export:return:handler-box",
        ),
        (
            "export:ResourceHandler<ItemResource>::size",
            "export:return:primitive:usize",
        ),
        (
            "export:ResourceHandler<ItemResource>::amount",
            "export:return:primitive:u32",
        ),
        (
            "import:Registrar::add_biome_mapper_type",
            "import:arg:handler-arc",
        ),
        (
            "import:Registrar::add_biome_mapper_type",
            "import:arg:handler-shared",
        ),
        (
            "import:Registrar::attach_entity_part",
            "import:arg:string:Static",
        ),
        (
            "import:Registrar::declare_block_entity_type",
            "import:arg:list:Vec",
        ),
        (
            "import:GoalRegistrarBackend::add_goal",
            "import:arg:handler-box",
        ),
        (
            "import:GoalRegistrarBackend::add_goal",
            "import:arg:handler-thread-local",
        ),
        ("import:GoalCxCalls::move_to", "import:arg:primitive:f64"),
        (
            "export:LongEnergyHandler::amount",
            "export:return:primitive:u64",
        ),
        (
            "held:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "import:arg:frame-mut",
        ),
        (
            "held:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "import:arg:unit",
        ),
        (
            "held:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "import:return:handler-box",
        ),
        (
            "held:EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>::provide",
            "import:return:handler-thread-local",
        ),
        (
            "held:ResourceHandler<ItemResource>::amount",
            "import:arg:primitive:usize",
        ),
        (
            "held:ResourceHandler<ItemResource>::size",
            "import:held-handler-call",
        ),
        (
            "import:CapabilityProviders::entity_provider",
            "import:arg:writeback",
        ),
        (
            "export:BlockEntityPart::block_entity_tick",
            "export:arg:borrowed-view",
        ),
        (
            "export:BlockEntityPart::block_entity_tick",
            "export:arg:borrowed-owned",
        ),
        (
            "export:BlockEntityPart::block_entity_tick",
            "export:arg:mut-ref",
        ),
        (
            "import:Registrar::block_container",
            "import:arg:published-form",
        ),
        (
            "import:IPayloadContext::server_host",
            "import:return:fallible-frame-accessor",
        ),
        (
            "import:IPayloadContext::server_host",
            "import:return:frame-mut",
        ),
        (
            "import:IPayloadContext::server_host",
            "import:return:result",
        ),
        (
            "import:IPayloadContext::client_host",
            "import:return:fallible-frame-accessor",
        ),
        (
            "import:IPayloadContext::client_host",
            "import:return:frame-mut",
        ),
        ("export:IPayloadHandler::handle", "export:return:result"),
    ];
    claims.push(("held:ItemContainerProvider::slots", "import:arg:frame-ref"));
    claims.extend([
        (
            "import:CapabilityProviders::entity_provider",
            "import:arg:scalar-writeback",
        ),
        ("export:DensityFunction::fill", "export:arg:slice-writeback"),
        (
            "export:BlockEntityPart::block_entity_tick",
            "export:arg:conditional-view-writeback",
        ),
        (
            "export:MenuPart::menu_button_click",
            "export:arg:optional-view-writeback",
        ),
    ]);
    claims.extend_from_slice(super::shape_imports::registered_worldgen_claims());
    claims.extend_from_slice(super::shape_special::claims());
    claims
}
