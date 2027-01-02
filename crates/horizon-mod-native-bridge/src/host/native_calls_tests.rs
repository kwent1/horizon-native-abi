//! One module, attached in this process, answers and makes the calls only a native module has:
//! each shape `mod_vocab::native_calls` writes by hand, through the generated tables.
use super::*;
use mod_api::__private::{ModPhase, PhaseOwner, built, game::RegistrationContextNew};
use mod_api::prelude::{
    ClientInputClientHost, ConfigHost, ModEnchantmentsServerHost, NetworkClientHost,
    PlayersClientHost,
};
use mod_api::*;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
mod held_calls;
mod late_calls;
mod lifecycle;

/// What the module saw, for the test that called it.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn seen() -> Vec<String> {
    std::mem::take(&mut SEEN.lock().unwrap())
}
fn saw(text: impl std::fmt::Debug) {
    SEEN.lock().unwrap().push(format!("{text:?}"));
}

/// Prints why the bridge stopped the module, which a caller only sees as a refusal.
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

/// A plane tilted along x, whose bulk fill is its own.
struct Tilt(f32);
impl DensityFunction for Tilt {
    fn range(&self) -> [f32; 2] {
        [-1000.0, 1000.0]
    }
    fn sample(&self, [x, ..]: [i32; 3], _: i64) -> f32 {
        x as f32 * self.0
    }
}
struct TiltType;
impl DensityFunctionType for TiltType {
    fn decode(&self, json: &str) -> Result<Arc<dyn DensityFunction>, String> {
        json.contains("slope")
            .then(|| Arc::new(Tilt(0.5)) as Arc<dyn DensityFunction>)
            .ok_or_else(|| "no slope".into())
    }
}

/// Fills biomes by column and names the level it was asked for.
struct Bands;
impl ChunkGenerator for Bands {
    fn build_terrain(&self, _: &mut dyn ChunkAccess) {}
    fn create_biomes(&self, chunk: &mut dyn ChunkBiomes) {
        let level = chunk.level().to_owned();
        chunk.fill_biomes_from_noise(&mut |[x, y, _]| match (x & 1, y) {
            (0, _) => Cow::Borrowed("minecraft:desert"),
            (_, y) if y < 0 => Cow::Owned(format!("{level}_deep")),
            _ => Cow::Borrowed("minecraft:plains"),
        });
    }
}

/// Draws, reads its config and fails on a high origin.
struct Boulder;
#[derive(Debug)]
struct TooHigh;
impl std::fmt::Display for TooHigh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("too high")
    }
}
impl std::error::Error for TooHigh {}
impl FeatureType for Boulder {
    fn place(
        &self,
        context: &mut dyn FeatureContext,
        origin: [i32; 3],
    ) -> Result<bool, FeatureError> {
        if origin[1] > 100 {
            return Err(FeatureError::new(TooHigh));
        }
        let size = context.config().get("size").cloned();
        let draw = context.random().next_int_bound(10);
        saw((size, draw, context.dimension()));
        Ok(context.ensure_can_write(origin))
    }
}

/// A goal with state of its own, which draws from the mob's random between its moves.
#[derive(Default)]
struct Wander(u32);
impl Goal for Wander {
    fn flags(&self) -> GoalFlags {
        GoalFlags::MOVE
    }
    fn can_use(&mut self, cx: &mut GoalContext<'_>) -> bool {
        self.0 += 1;
        let first = cx.random().next_int();
        cx.move_to([1.0, 2.0, 3.0], 1.5);
        let second = cx.random().next_int();
        saw((self.0, first, second, cx.mob().entity().id()));
        self.0 == 2
    }
}
struct Greet;
impl Behavior for Greet {
    fn start(&mut self, cx: &mut BehaviorCx<'_>) {
        saw(cx.walk_target().map(|target| target.at));
        cx.set_walk_target([4, 5, 6], 0.5, 2);
    }
}
struct Brain;
#[mod_api::horizon_part]
impl EntityPart for Brain {
    fn register_goals(&self, goals: &mut GoalRegistrar<'_>) {
        saw(goals.mob().id());
        goals.add_goal(7, Wander::default());
    }
    fn register_behaviors(&self, behaviors: &mut BehaviorRegistrar<'_>) {
        let entry = [(BrainMemory::WalkTarget, MemoryStatus::Absent)];
        saw(behaviors.add(Activity::Idle, 5, 40, 80, ENTRY, Greet));
        saw(entry == *ENTRY);
        saw(behaviors.add(Activity::Idle, 5, 80, 40, &[], Greet));
    }
}
const ENTRY: &[(BrainMemory, MemoryStatus)] = &[(BrainMemory::WalkTarget, MemoryStatus::Absent)];

struct Probe;
#[mod_api::__subscriptions]
impl Hooks for Probe {
    #[listener(packets = ["ping", "example:notice"])]
    fn client_packet_body(&self, _: &mut dyn ClientHost, event: &mut ClientPacketBodyEvent<'_>) {
        saw((
            "client packet",
            event.packet.id.to_string(),
            event.body.clone(),
        ));
    }
    #[listener(priority = 7, packets = ["minecraft:sign_update"])]
    fn serverbound_packet_body(
        &self,
        _: &mut dyn ServerHost,
        event: &mut ServerboundPacketBodyEvent<'_>,
    ) -> Flow {
        event.body.push(9);
        Flow::Cancel
    }
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        r.register_density_function_type("tilt", TiltType);
        r.register_chunk_generator("bands", Bands);
        r.register_feature_type("boulder", vec![], Boulder);
        r.entity_part("minecraft:zombie", Brain);
        r.register_biome_mapper_type("mirage", late_calls::MirageType);
        held_calls::register(r);
    }
    fn server_started(&self, host: &mut dyn ServerHost, _: &mut ServerStartedEvent) {
        lifecycle::started(host);
    }
    fn world_save_start(&self, host: &mut dyn ServerHost, event: &mut WorldSaveStartEvent) {
        lifecycle::save_start(host, event.wait);
    }
    fn level_save(&self, host: &mut dyn ServerHost, event: &mut LevelSaveEvent<'_>) {
        lifecycle::level_save(host, event.dimension);
    }
    fn world_saved(&self, host: &mut dyn ServerHost, _: &mut WorldSavedEvent) {
        lifecycle::reloaded(host);
    }
    fn world_lifecycle(&self, _: &mut dyn ServerHost, event: &mut WorldLifecycleEvent<'_>) {
        let LifecycleContext { epoch, tick, .. } = event.context;
        saw((epoch, tick, event.phase, event.error_text));
    }
    fn server_stopping(&self, host: &mut dyn ServerHost, event: &mut ServerStoppingEvent) {
        lifecycle::stopping(host, event.dedicated);
    }
    fn server_stopped(&self, host: &mut dyn ServerHost, event: &mut ServerStoppedEvent) {
        lifecycle::stopped(host, event.dedicated);
    }
    fn add_server_reload_listeners(
        &self,
        _: &dyn Host,
        event: &mut AddServerReloadListenersEvent<'_>,
    ) {
        lifecycle::listen(event);
    }
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        held_calls::ask_client(host);
    }
    fn controller_look(
        &self,
        _: &dyn ClientHost,
        event: &mut ControllerLookEvent<'_>,
    ) -> Option<[f32; 2]> {
        held_calls::look(event.input)
    }
    fn controller_move(
        &self,
        _: &dyn ClientHost,
        event: &mut ControllerMoveEvent,
    ) -> Option<ControllerMoveOverride> {
        held_calls::walk(event)
    }
    fn debug_renderer_view(&self, host: &dyn ClientHost, event: &mut DebugRendererViewEvent<'_>) {
        held_calls::hitboxes(host, event);
    }
    fn loading_overlay_style(&self, event: &mut LoadingOverlayStyleEvent<'_>) {
        held_calls::style(event);
    }
    fn register_face_sprite_pickers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterFaceSpritePickersEvent<'_>,
    ) {
        held_calls::sprites(event);
    }
    fn register_block_tint_sources(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterBlockTintSourcesEvent<'_>,
    ) {
        held_calls::tints(event);
    }
    fn register_enchantment_damage_effects(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterEnchantmentDamageEffectsEvent<'_>,
    ) {
        held_calls::damage(event);
    }
    fn register_color_resolvers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterColorResolversEvent<'_>,
    ) {
        held_calls::resolvers(event);
    }
    fn register_client_item_extensions(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterClientItemExtensionsEvent<'_>,
    ) {
        held_calls::dress(event);
    }
    fn register_entity_render_state_modifiers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterEntityRenderStateModifiersEvent<'_>,
    ) {
        held_calls::tag(event);
    }
    fn player_load_from_file(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerLoadFromFileEvent<'_>,
    ) {
        held_calls::ask_paths(host, event);
    }
    fn living_damage_post(
        &self,
        level: &mut dyn LevelRandomHost,
        _: &mut LivingDamagePostEvent<'_>,
    ) {
        late_calls::read_hit(level);
    }
    fn validate_tickets(&self, _: &mut dyn ServerHost, event: &mut ValidateTicketsEvent<'_>) {
        saw((event.controller.slot(), event.controller.id()));
    }
    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        late_calls::tick(host);
    }
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        let socket = host.open_udp_socket().unwrap();
        saw(socket.local_addr());
        // On a thread of the mod's own a call panics there, and the drop waits for the game.
        let used = thread::spawn(move || socket.local_addr()).join();
        saw(used.is_err());
    }
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        saw(host.send_use_item_on([i32::MIN, -1, 70], 5, true));
        saw(host.send_use_item_on([0; 3], 0, false));
    }
    fn build_stars(&self, event: &mut BuildStarsEvent<'_, '_>) {
        let more = [event.mesh.vertices(), event.mesh.vertices()].concat();
        event.mesh.replace(more).unwrap();
    }
    fn screen_files_dropped(&self, host: &dyn ClientHost, event: &mut ScreenFilesDroppedEvent<'_>) {
        saw(event.paths);
        saw(host.instance_dir());
        saw((host.clipboard_text(), host.set_clipboard_text("copied")));
    }
    fn player_save_to_file(&self, host: &mut dyn ServerHost, event: &mut PlayerSaveToFileEvent) {
        saw(event.directory);
        let mut enchantments = ItemEnchantments::default();
        let owner = EntityRef::new(WorldEpoch::new(1), 9);
        host.enchantment_level_for(
            owner,
            Some("ring"),
            &ItemStack::of(mod_api::__private::item_key("minecraft:stick").unwrap()),
            None,
            &mut enchantments,
        );
        saw(enchantments
            .iter()
            .map(|(id, level)| (id.to_string(), level))
            .collect::<Vec<_>>());
    }
    fn modify_baking_result(
        &self,
        _: &RegistrationContext,
        event: &mut ModifyBakingResultEvent<'_, '_>,
    ) {
        let key = BakedModelKey::Standalone("probe:panel");
        saw(event
            .models
            .model(BakedModelKey::Standalone("probe:none"))
            .is_none());
        let sprites: Vec<_> = event
            .models
            .model(key)
            .unwrap()
            .quads()
            .map(|q| q.sprite.to_owned())
            .collect();
        saw(sprites);
        saw(event.models.edit_quads(key, |quad| match quad.tint_index {
            Some(_) => BakedQuadChange::Remove,
            None => BakedQuadChange::Keep,
        }));
    }
}

/// The module, attached once: a guest is installed for the life of its image.
fn module() -> Module {
    static MODULE: OnceLock<Module> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            log::set_logger(&Print).unwrap();
            log::set_max_level(log::LevelFilter::Warn);
            mod_api::__private::initialize().unwrap();
            mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();
            let manifest = b"native calls";
            let mut d = Descriptor::default();
            // SAFETY: the descriptor is writable for its size.
            let status = unsafe {
                crate::guest::entry(
                    &mut d,
                    size_of::<Descriptor>() as u32,
                    manifest_id(manifest),
                    || Box::new(Probe),
                )
            };
            assert_eq!(status, 0);
            let package = PackageInfo::new(
                "probe".into(),
                "1.0.0".into(),
                PackageKind::Code,
                Side::Both,
                vec!["probe".into()],
                vec![],
            );
            let module = Module::connect(d, manifest, "probe").unwrap();
            module.initialize(&[package]).unwrap();
            module
        })
        .clone()
}

struct World(Mutex<Option<String>>);
impl Host for World {}
mod_api::impl_host_areas!(World, except(config));
impl ConfigHost for World {
    fn instance_dir(&self) -> PathBuf {
        "/games/probe".into()
    }
}
impl ClientHost for World {}
mod_api::impl_client_host_areas!(
    World,
    except(client_input, network, players, screens, world_request)
);
impl ClientInputClientHost for World {
    fn clipboard_text(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    fn set_clipboard_text(&self, text: &str) -> bool {
        *self.0.lock().unwrap() = Some(text.into());
        true
    }
}
impl PlayersClientHost for World {
    fn send_use_item_on(&mut self, pos: [i32; 3], face: u8, offhand: bool) -> bool {
        saw((pos, face, offhand));
        offhand
    }
}
impl NetworkClientHost for World {
    fn open_udp_socket(&self) -> Result<Arc<dyn UdpDatagramSocket>, UdpRefusal> {
        Ok(Arc::new(Socket))
    }
}
struct Socket;
impl UdpDatagramSocket for Socket {
    fn local_addr(&self) -> String {
        "127.0.0.1:1".into()
    }
    fn send_to(&self, _: &str, _: &[u8]) -> Result<u32, UdpSendError> {
        unreachable!()
    }
    fn poll(&self) -> Vec<UdpDatagram> {
        unreachable!()
    }
    fn is_closed(&self) -> bool {
        false
    }
    fn close(&self) {}
}
impl Drop for Socket {
    fn drop(&mut self) {
        saw("closed");
    }
}
impl ServerHost for World {}
mod_api::impl_server_host_areas!(World, except(config, mod_enchantments));
impl ModEnchantmentsServerHost for World {
    fn enchantment_level_for(
        &self,
        owner: EntityRef,
        slot: Option<&str>,
        _: &ItemStack,
        only: Option<&Identifier>,
        enchantments: &mut ItemEnchantments,
    ) {
        if owner.id() == 404 {
            return;
        }
        assert_eq!(slot, only.is_none().then_some("ring"));
        if let Some(only) = only {
            enchantments.upgrade(only.clone(), 7);
        }
        enchantments.set(Identifier::parse("minecraft:sharpness").unwrap(), 3);
    }
}

/// A chunk of one section below zero and one above.
struct Chunk(Vec<([i32; 3], String)>);
impl ChunkBiomes for Chunk {
    fn pos(&self) -> ChunkPos {
        ChunkPos::new(-1, 2)
    }
    fn level(&self) -> &str {
        "probe:pocket"
    }
    fn seed(&self) -> i64 {
        1
    }
    fn min_y(&self) -> i32 {
        -16
    }
    fn height(&self) -> i32 {
        32
    }
    fn fill_biomes_from_noise(&mut self, resolver: &mut dyn FnMut([i32; 3]) -> Cow<'static, str>) {
        for section in [-4, 0] {
            for (x, y, z) in (0..64).map(|i| (i >> 4, i >> 2 & 3, i & 3)) {
                let at = [-4 + x, section + y, 8 + z];
                self.0.push((at, resolver(at).into_owned()));
            }
        }
    }
}

struct Goals(Vec<(i32, Box<dyn Goal>)>, Vec<RegisteredBehavior>);
impl GoalRegistrarBackend for Goals {
    fn add_goal(&mut self, priority: i32, goal: Box<dyn Goal>) {
        self.0.push((priority, goal));
    }
    fn add_target_goal(&mut self, _: i32, _: Box<dyn Goal>) {
        unreachable!()
    }
    fn mob_id(&self) -> &str {
        "minecraft:zombie"
    }
}
impl BehaviorRegistrarBackend for Goals {
    fn add_behavior(&mut self, behavior: RegisteredBehavior) -> Result<(), BehaviorRefusal> {
        self.1.push(behavior);
        Ok(())
    }
    fn mob_id(&self) -> &str {
        "minecraft:zombie"
    }
}
struct Mob {
    world: World,
    random: LegacyRandom,
    /// The random's state when each move arrived.
    moves: Vec<([f64; 3], u64)>,
    walk: Option<BrainWalkTarget>,
}
fn mob() -> MobRef {
    MobRef::new(EntityRef::new(WorldEpoch::new(1), 42))
}
impl GoalCxBackend for Mob {
    fn host(&self) -> &dyn Host {
        &self.world
    }
    fn mob(&self) -> MobRef {
        mob()
    }
    fn random(&mut self) -> &mut LegacyRandom {
        &mut self.random
    }
    fn move_to(&mut self, at: [f64; 3], _: f64) -> bool {
        self.moves.push((at, self.random.state()));
        true
    }
    fn move_to_path(&mut self, _: Vec<PathNode>, _: f64) -> Result<(), MoveToPathError> {
        unreachable!()
    }
    fn stop_navigation(&mut self) {}
    fn look_at(&mut self, _: [f64; 3]) {}
    fn set_target(&mut self, _: Option<LivingRef>) -> bool {
        false
    }
    fn jump(&mut self) {}
    fn delta_movement(&self) -> [f64; 3] {
        [0.0; 3]
    }
    fn set_delta_movement(&mut self, _: [f64; 3]) -> bool {
        false
    }
    fn add_delta_movement(&mut self, _: [f64; 3]) -> bool {
        false
    }
}
impl BehaviorCxBackend for Mob {
    fn host(&self) -> &dyn Host {
        &self.world
    }
    fn mob(&self) -> MobRef {
        mob()
    }
    fn walk_target(&self) -> Option<BrainWalkTarget> {
        self.walk
    }
    fn look_target(&self) -> Option<[f64; 3]> {
        None
    }
    fn attack_target(&self) -> Option<LivingRef> {
        None
    }
    fn set_brain_target(&mut self, _: Option<LivingRef>) -> bool {
        false
    }
    fn set_walk_target(&mut self, at: [i32; 3], speed: f64, close: i32) {
        self.walk = Some(BrainWalkTarget::new(at.map(f64::from), speed, close));
    }
}

/// One feature placement: a fixed config and a random that counts up.
struct Placement(DatapackEntry, i32);
impl feature::RandomSource for Placement {
    fn next_int(&mut self) -> i32 {
        self.1 += 1;
        self.1
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        self.next_int() % bound
    }
    fn next_long(&mut self) -> i64 {
        0
    }
    fn next_boolean(&mut self) -> bool {
        false
    }
    fn next_float(&mut self) -> f32 {
        0.0
    }
    fn next_double(&mut self) -> f64 {
        0.0
    }
    fn next_gaussian(&mut self) -> f64 {
        0.0
    }
}
impl FeatureContext for Placement {
    fn metadata(&self) -> &dyn BlockMetadata {
        unreachable!()
    }
    fn config(&self) -> &DatapackEntry {
        &self.0
    }
    fn random(&mut self) -> &mut dyn feature::RandomSource {
        self
    }
    fn min_y(&mut self) -> Option<i32> {
        None
    }
    fn max_y(&mut self) -> Option<i32> {
        None
    }
    fn seed(&mut self) -> Option<i64> {
        None
    }
    fn dimension(&mut self) -> Option<&str> {
        Some("probe:pocket")
    }
    fn state(&self, _: BlockKey) -> BlockState {
        unreachable!()
    }
    fn state_with(&self, _: BlockKey, _: &[(&str, &str)]) -> BlockState {
        unreachable!()
    }
    fn is_air(&self, _: BlockState) -> bool {
        unreachable!()
    }
    fn block(&mut self, _: [i32; 3]) -> Option<BlockState> {
        None
    }
    fn block_in_tag(&mut self, _: [i32; 3], _: TagKey) -> Option<bool> {
        None
    }
    fn biome(&mut self, _: [i32; 3]) -> Option<BiomeKey> {
        None
    }
    fn height(&mut self, _: HeightmapType, _: i32, _: i32) -> Option<i32> {
        None
    }
    fn block_entity(&mut self, _: [i32; 3], _: Compound) -> bool {
        false
    }
    fn ensure_can_write(&mut self, pos: [i32; 3]) -> bool {
        pos == [1, 2, 3]
    }
    fn set_block(&mut self, _: [i32; 3], _: BlockState, _: BlockUpdateFlags) -> bool {
        false
    }
}

/// One model of two quads, the second tinted.
struct Bake(Vec<(&'static str, Option<i32>)>);
const POSITIONS: [[f32; 3]; 4] = [[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
const UVS: [[f32; 2]; 4] = [[0.0; 2]; 4];
impl built::BakedModelFaces for Bake {
    fn ambient_occlusion(&self) -> bool {
        true
    }
    fn quad_count(&self) -> usize {
        self.0.len()
    }
    fn quad(&self, index: usize) -> BakedModelQuad<'_> {
        let (sprite, tint) = self.0[index];
        built::baked_model_quad(
            &POSITIONS,
            &UVS,
            sprite,
            Direction::North,
            None,
            tint,
            true,
            None,
            None,
            None,
            [0, 0],
        )
    }
}
impl built::BakedModelsAccess for Bake {
    fn model(&self, key: BakedModelKey<'_>) -> Option<BakedModelView<'_>> {
        (key == BakedModelKey::Standalone("probe:panel")).then(|| BakedModelView::new(self))
    }
    fn visit_block_state<'a>(
        &'a self,
        _: &str,
        _: &[(&str, &str)],
        _: &mut dyn FnMut(BakedModelKey<'a>, BakedModelView<'a>),
    ) -> bool {
        false
    }
    fn edit_quads(
        &mut self,
        _: BakedModelKey<'_>,
        edit: &mut dyn FnMut(BakedModelQuad<'_>) -> BakedQuadChange,
    ) -> Result<(), BakedModelEditError> {
        let changes: Vec<_> = (0..self.0.len())
            .map(|i| edit(built::BakedModelFaces::quad(self, i)))
            .collect();
        let mut changes = changes.into_iter();
        self.0
            .retain(|_| !matches!(changes.next(), Some(BakedQuadChange::Remove)));
        Ok(())
    }
}

fn on_worker<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    thread::scope(|scope| scope.spawn(f).join().unwrap())
}

/// The module and `SEEN` are the process's: one test drives them all, a shape at a time.
#[test]
fn a_native_module_has_the_calls_webassembly_does_not() {
    let module = module();
    let _world = PhaseOwner::scope(ModPhase::World);
    assert_eq!(
        module.client_packet_body_packets().unwrap(),
        ["ping", "example:notice"]
    );
    assert_eq!(
        module.serverbound_packet_body_packets(),
        Some(&["minecraft:sign_update"][..])
    );
    #[cfg(feature = "shape-fixtures")]
    packet_filter_dispatch(&module);

    // A mirror: copied out, edited and applied through the editor's limits.
    let mut stars = vec![[1.0, 2.0, 3.0]; 3];
    module.build_stars(&mut BuildStarsEvent {
        mesh: &mut StarMeshEdit::new(&mut stars),
    });
    assert_eq!(stars, [[1.0, 2.0, 3.0]; 6]);

    // Paths, and the clipboard before and after the module may use it.
    let world = World(Mutex::new(Some("secret".into())));
    let paths = [PathBuf::from("/drop/a.zip"), PathBuf::from("b")];
    let screen = ScreenView::from(built::ScreenView {
        id: "title",
        menu: None,
        title: None,
        rect: [0.0; 4],
        slots: 0,
        mouse: [0.0; 2],
        partial_tick: 0.0,
    });
    let drop_files = || {
        module.screen_files_dropped(
            &world,
            &mut ScreenFilesDroppedEvent {
                screen: &screen,
                paths: &paths,
            },
        );
        seen()
    };
    let files = [
        r#"["/drop/a.zip", "b"]"#.to_owned(),
        r#""/games/probe""#.to_owned(),
    ];
    let denied = drop_files();
    assert_eq!(denied[..2], files);
    assert_eq!(denied[2], "(None, false)");
    assert_eq!(world.0.lock().unwrap().as_deref(), Some("secret"));
    module.allow_clipboard();
    assert_eq!(drop_files()[2], r#"(Some("secret"), true)"#);
    assert_eq!(world.0.lock().unwrap().as_deref(), Some("copied"));

    // An owned argument an import changes in place.
    module.player_save_to_file(
        &mut World(Mutex::default()),
        &mut PlayerSaveToFileEvent {
            player: 1,
            name: "Alex",
            directory: Path::new("/world/playerdata"),
        },
    );
    assert_eq!(
        seen(),
        [r#""/world/playerdata""#, r#"[("minecraft:sharpness", 3)]"#]
    );

    // A frame: the bake is read and edited while it is lent.
    let mut bake = Bake(vec![("probe:side", None), ("probe:top", Some(2))]);
    module.modify_baking_result(
        &<RegistrationContext as RegistrationContextNew>::new(),
        &mut ModifyBakingResultEvent {
            models: &mut BakedModels::new(&mut bake),
        },
    );
    assert_eq!(seen(), ["true", r#"["probe:side", "probe:top"]"#, "Ok(())"]);
    assert_eq!(bake.0, [("probe:side", None)]);

    // What the module holds, dropped off its thread, goes back at the next call.
    {
        let _setup = PhaseOwner::scope(ModPhase::Setup);
        module.client_setup(&mut World(Mutex::default()), &mut ClientSetupEvent {});
    }
    assert_eq!(seen(), [r#""127.0.0.1:1""#, "true"]);
    module.build_stars(&mut BuildStarsEvent {
        mesh: &mut StarMeshEdit::new(&mut stars),
    });
    assert_eq!(seen(), [r#""closed""#]);

    // Numbers and arrays of them, which a module writes without the codec.
    module.client_tick_post(&mut World(Mutex::default()), &mut ClientTickPostEvent {});
    assert_eq!(
        seen(),
        [
            "([-2147483648, -1, 70], 5, true)",
            "true",
            "([0, 0, 0], 0, false)",
            "false"
        ]
    );

    registered_handlers(&module);
    late_calls::run(&module);
    held_calls::run(&module);
    let left = lifecycle::run(&module);
    assert!(!module.is_stopped());
    held_calls::stop(&module);
    lifecycle::after(&module, left);
}

// Real generated guest functions and normal dispatch, not a simulated matching implementation.
#[cfg(feature = "shape-fixtures")]
fn packet_filter_dispatch(module: &Module) {
    let mods = Arc::from([ModEntry::new("probe", Box::new(module.clone()))]);
    mod_api::testing::with_dispatch(mods, || {
        let mut host = World(Mutex::default());
        let packet = |id| ClientPacket::new(Identifier::parse(id).unwrap(), None);
        let sign = packet("minecraft:sign_update");
        let ping = packet("minecraft:ping");
        assert!(!mod_api::__private::client_packet_body_listened(&sign.id));
        assert!(mod_api::__private::client_packet_body_listened(&ping.id));
        assert_eq!(
            mod_api::__private::serverbound_packet_body_filters(),
            (false, vec!["minecraft:sign_update"])
        );
        let mut body = vec![3];
        let mut canceled = false;
        mod_api::dispatch_serverbound_packet_body(&mut host, 7, &ping, &mut body, &mut canceled);
        assert_eq!((&body[..], canceled), (&[3][..], false));
        mod_api::dispatch_serverbound_packet_body(&mut host, 7, &sign, &mut body, &mut canceled);
        assert_eq!((&body[..], canceled), (&[3, 9][..], true));
        mod_api::dispatch_client_packet_body(&mut host, &sign, &mut body);
        assert!(seen().is_empty());
        mod_api::dispatch_client_packet_body(&mut host, &ping, &mut body);
        assert_eq!(seen(), [r#"("client packet", "minecraft:ping", [3, 9])"#]);
    });
}

fn registered_handlers(module: &Module) {
    let schema = mod_api::__private::RuleSchema {
        category: &|_| false,
        position: &|_| None,
        rule_count: 0,
    };
    let mods = [ModEntry::new("probe", Box::new(module.clone()))];
    {
        let _startup = PhaseOwner::scope(ModPhase::Registration);
        let install = || mod_api::__private::install_parts(&mods, &schema, |_| false);
        held_calls::refused_registration(install);
        install().unwrap();
        assert_eq!(seen(), ["Ok(())"]);
    }

    // Worldgen workers call and drop handlers the module gave on this thread.
    let (id, owner, tilt) = mod_api::__private::density_function_type_declarations().remove(0);
    assert_eq!((id, owner), ("probe:tilt", "probe"));
    on_worker(|| {
        assert_eq!(tilt.decode("{}").err().as_deref(), Some("no slope"));
        let function = tilt.decode(r#"{"slope": 1}"#).unwrap();
        let mut out = [0.0; 4];
        function.fill([2, 0, 0], [2, 1, 1], [2, 2, 1], 7, &mut out);
        assert_eq!(out, [1.0, 1.0, 2.0, 2.0]);
        assert_eq!(on_worker(|| function.sample([-4, 0, 0], 7)), -2.0);
    });

    let (.., bands) = mod_api::__private::chunk_generator_declarations().remove(0);
    let chunk = on_worker(|| {
        let mut chunk = Chunk(Vec::new());
        bands.create_biomes(&mut chunk);
        chunk.0
    });
    assert_eq!(chunk.len(), 128);
    for ([x, y, z], biome) in chunk {
        let expected = match (x & 1, y) {
            (0, _) => "minecraft:desert",
            (_, y) if y < 0 => "probe:pocket_deep",
            _ => "minecraft:plains",
        };
        assert_eq!(biome, expected, "{:?}", [x, y, z]);
    }

    let boulder = mod_api::__private::feature_type_declarations().remove(0);
    let config = DatapackEntry {
        values: vec![("size".into(), DatapackValue::Int(4))],
    };
    let mut placement = Placement(config, 6);
    let place = &boulder.feature_type;
    assert!(place.place(&mut placement, [1, 2, 3]).unwrap());
    assert!(!place.place(&mut placement, [0, 2, 3]).unwrap());
    assert_eq!(
        seen(),
        [
            r#"(Some(Int(4)), 7, Some("probe:pocket"))"#,
            r#"(Some(Int(4)), 8, Some("probe:pocket"))"#
        ]
    );
    let refused = place.place(&mut placement, [0, 200, 0]).unwrap_err();
    assert_eq!(refused.to_string(), "too high");

    // Goals and behaviors keep their state in the module, and draw from the mob's own random.
    let parts = mod_api::__private::entity_parts();
    let part = &parts.entity_parts("minecraft:zombie")[0].part();
    let mut goals = Goals(Vec::new(), Vec::new());
    part.register_goals(&mut GoalRegistrar::new(&mut goals));
    let (priority, mut goal) = goals.0.remove(0);
    assert_eq!((priority, goal.flags()), (7, GoalFlags::MOVE));
    assert_eq!(goal.name(), "Wander");
    let mut ticked = Mob {
        world: World(Mutex::default()),
        random: LegacyRandom::new(5),
        moves: Vec::new(),
        walk: Some(BrainWalkTarget::new([9.0; 3], 1.0, 1)),
    };
    let mut reference = LegacyRandom::new(5);
    let mut expected = vec![r#""minecraft:zombie""#.to_owned()];
    let mut moves = Vec::new();
    for turn in 1..=2 {
        assert_eq!(goal.can_use(&mut GoalContext::new(&mut ticked)), turn == 2);
        let first = reference.next_int();
        moves.push(([1.0, 2.0, 3.0], reference.state()));
        expected.push(format!("({turn}, {first}, {}, 42)", reference.next_int()));
    }
    assert_eq!(seen(), expected);
    assert_eq!(ticked.moves, moves);
    assert_eq!(ticked.random.state(), reference.state());

    part.register_behaviors(&mut BehaviorRegistrar::new(
        &mut goals,
        "minecraft:zombie",
        "probe",
        "Brain",
    ));
    let mut registered = goals.1.remove(0);
    assert_eq!((registered.mod_id, registered.part), ("probe", "Brain"));
    assert_eq!(registered.entry, ENTRY);
    registered.behavior.start(&mut BehaviorCx::new(&mut ticked));
    assert_eq!(
        ticked.walk,
        Some(BrainWalkTarget::new([4.0, 5.0, 6.0], 0.5, 2))
    );
    let seen = seen();
    assert_eq!(seen[..2], ["Ok(())", "true"]);
    assert!(seen[2].starts_with("Err("), "{seen:?}");
    assert_eq!(seen[3], "Some([9.0, 9.0, 9.0])");
}
