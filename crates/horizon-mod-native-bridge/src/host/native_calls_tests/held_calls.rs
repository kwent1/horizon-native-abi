//! The rest of what WebAssembly was never given: what the game asks a handler it holds while it
//! draws, generates or places, and the requests, paths and parts beside them.
use super::*;
use mod_api::__private::parts_installation::{block_key, item_key};
use mod_api::prelude::{ConfigServerHost, ScreensClientHost, WorldRequestClientHost};

/// A name no text can hold, as a player's folder may have on each platform.
fn odd_path(parent: &str) -> PathBuf {
    #[cfg(unix)]
    let name = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(vec![b'w', 0xff]);
    #[cfg(windows)]
    let name =
        <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x77, 0xd800]);
    assert!(name.to_str().is_none());
    Path::new(parent).join(name)
}

/// Counts what the game lets go of.
static DROPPED: AtomicUsize = AtomicUsize::new(0);
/// Puts its count beside the entity's name for it, and refuses one entity.
struct Tagger(AtomicU64);
impl Drop for Tagger {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}
impl EntityRenderStateModifier for Tagger {
    fn modify(
        &self,
        host: &dyn ClientHost,
        entity: EntityRef,
        values: &mut EntityRenderStateValues,
    ) -> Result<(), String> {
        let asked = self.0.fetch_add(1, Ordering::Relaxed);
        let was = values.remove("probe:old");
        values.set("probe:was", was.unwrap_or(Tag::Int(-1)));
        values.set("probe:id", Tag::Int(entity.id() as i32));
        values.set("probe:asked", Tag::Long(asked as i64));
        let dir = host.instance_dir().display().to_string();
        values.set("probe:dir", Tag::String(dir.as_str().into()));
        match entity.id() {
            13 => Err("unlucky".into()),
            _ => Ok(()),
        }
    }
}

/// Dresses by what each question tells it.
struct Dress {
    model: ArmorModelRef,
    texture: ArmorTextureRef,
}
impl ClientItemExtensions for Dress {
    fn armor_layer_model(
        &self,
        host: &dyn ClientHost,
        stack: &ItemStack,
        layer_type: EquipmentLayerType,
        layer: &EquipmentLayer<'_>,
        index: u32,
    ) -> ArmorModelRef {
        saw((host.instance_dir(), stack.count(), layer_type, index));
        saw(layer);
        match layer_type {
            EquipmentLayerType::HumanoidLeggings => ArmorModelRef::VANILLA,
            _ => self.model,
        }
    }
    fn armor_layer_tint_color(
        &self,
        _: &dyn ClientHost,
        stack: &ItemStack,
        layer: &EquipmentLayer<'_>,
        index: u32,
        dye: u32,
    ) -> u32 {
        dye ^ layer.color_when_undyed.unwrap_or(0) ^ (index << 8) ^ stack.count()
    }
    fn armor_texture(
        &self,
        _: &dyn ClientHost,
        _: &ItemStack,
        _: EquipmentLayerType,
        layer: &EquipmentLayer<'_>,
        default_texture: &str,
    ) -> ArmorTextureRef {
        match default_texture == layer.texture {
            true => ArmorTextureRef::DEFAULT,
            false => self.texture,
        }
    }
}
/// An item whose questions the module leaves to the game.
struct Plain;
impl ClientItemExtensions for Plain {}

struct Red;
impl BlockTintSource for Red {
    fn color(&self, _: &BlockState, _: &dyn BlockMetadata) -> u32 {
        0xFFFF_0000
    }
}
impl BiomeColorResolver for Red {
    fn color(&self, _: &str, _: &ResolverBiome, _: f64, _: f64) -> u32 {
        0xFF_0000
    }
}
/// Doubles what a hit does.
struct Heavy;
impl EnchantmentDamageEffect for Heavy {
    fn apply(&self, _: &dyn ServerHost, _: &EnchantmentDamageContext<'_>, value: f32) -> f32 {
        value * 2.0
    }
}

struct Ground;
impl BiomeSource for Ground {
    fn possible_biomes(&self) -> Vec<String> {
        vec!["minecraft:plains".into(), "probe:oasis".into()]
    }
    fn noise_biome(&self, [x, y, z]: [i32; 3], seed: i64) -> u16 {
        (i64::from(x + y + z) + seed).rem_euclid(2) as u16
    }
}
struct Spawn;
impl PresetSpawnCenter for Spawn {
    fn center(&self, seed: i64, overworld: &Compound) -> Option<[i32; 2]> {
        match overworld.get(&"offset".into())? {
            Tag::Int(offset) => Some([seed as i32, *offset]),
            _ => None,
        }
    }
}
struct Shift;
impl PlacementModifierType for Shift {
    fn positions(
        &self,
        context: &mut dyn PlacementModifierContext,
        [x, y, z]: [i32; 3],
    ) -> Result<Vec<[i32; 3]>, FeatureError> {
        let Some(DatapackValue::Int(by)) = context.config().get("size").cloned() else {
            return Err(FeatureError::new(TooHigh));
        };
        let draw = context.random().next_int();
        let ground = context.height(HeightmapType::WorldSurface, x, z).unwrap();
        saw((context.dimension().map(str::to_owned), context.min_y()));
        if y > ground {
            return Err(FeatureError::new(TooHigh));
        }
        Ok(vec![[x + by as i32, y, z], [x, ground, z + draw]])
    }
}
/// Every entry of the set it wraps but the first, and the ones of a tag.
struct Rest;
impl HolderSetKind for Rest {
    type Config = Vec<DatapackValue>;
    fn decode(&self, data: &DatapackValue) -> Result<Self::Config, HolderSetError> {
        match data {
            DatapackValue::Object(fields) if fields.len() == 2 => {
                Ok(fields.iter().map(|(_, value)| value.clone()).collect())
            }
            _ => Err("two fields".into()),
        }
    }
    fn resolve(
        &self,
        config: &Self::Config,
        lookup: &dyn HolderSetLookup,
    ) -> Result<Vec<String>, HolderSetError> {
        let mut found = lookup.all()?;
        found.remove(0);
        found.extend(lookup.resolve_nested(&config[0])?);
        let DatapackValue::Text(tag) = &config[1] else {
            panic!("a tag is a text");
        };
        found.extend(lookup.tag(tag)?);
        found.push(lookup.registry().to_owned());
        Ok(found)
    }
}
struct Nudge;
impl StructureCandidateSelector for Nudge {
    fn candidate(&self, cell: &StructureCell<'_>) -> StructureCandidate {
        saw(cell);
        let [x, z] = cell.cell;
        match x {
            0 => StructureCandidate::Vanilla,
            1 => StructureCandidate::Skip,
            _ => StructureCandidate::Chunk(ChunkPos::new(x * cell.spacing, z * cell.spacing)),
        }
    }
}
struct Once;
impl StructurePlacementType for Once {
    fn chunks(
        &self,
        set: &StructurePlacementSet<'_>,
        biomes: &mut dyn StructurePlacementBiomes,
    ) -> Option<Vec<ChunkPos>> {
        saw((set.structure_set, set.seed, set.salt, set.config));
        let at = (0..8).find(|x| biomes.noise_biome([*x, 0, 0]).as_deref() == Some("a:b"))?;
        Some(vec![ChunkPos::new(at, 0)])
    }
    fn is_placement_chunk(&self, set: &StructurePlacementSet<'_>, chunk: ChunkPos) -> bool {
        chunk.x == set.salt
    }
}
struct Ring;
impl InventorySlot for Ring {
    fn place(&self, host: &mut dyn ServerHost, player: PlayerRef) -> Option<ModPlace> {
        saw(host.world_dir().is_some());
        (player.entity().id() != 0)
            .then(|| ModPlace::new("probe:rings", player.entity().id().into()))
    }
    fn may_place(&self, _: &dyn Host, player: PlayerRef, stack: &ItemStack) -> bool {
        stack.count() == 1 && player.entity().id() == 7
    }
}
struct Casing;
impl FaceSpritePicker for Casing {
    fn pick(&self, face: &PickedFace<'_>, level: &dyn BlockAndTintGetter) -> SpritePick {
        let joined = |[x, y, z]: [i32; 3]| {
            let beside = level.block_state([x + 1, y, z]);
            let lit = |state: BlockState| state.property(face.metadata, "lit") == Ok(Some("true"));
            beside.block() == face.state.block() && lit(beside) && !lit(*face.state)
        };
        match joined(face.pos) {
            false => SpritePick::Keep,
            true => SpritePick::Sprite {
                sprite: face.sprite + 1,
                uv: [0.25, 0.0, 0.5, face.side as u8 as f32],
            },
        }
    }
}
/// Turns a scene's copy one step.
struct Rotor;
#[mod_api::horizon_part]
impl BlockPart for Rotor {}
#[mod_api::horizon_part]
impl BlockEntityPart for Rotor {
    fn block_entity_scene_tick(&self, event: &mut BlockEntitySceneTickEvent<'_>) {
        saw((event.pos, event.tick, event.state.ordinal()));
        event.fields.nbt.insert("phase".into(), Tag::Int(4));
        event.fields.data[0] += 1;
    }
}
static CHARGE: AttachmentType<u32> = AttachmentType {
    namespace: "probe",
    name: "charge",
    default: || 0,
    codec: None,
    copy_on_death: false,
    sync: false,
};
static SYNCED: AttachmentType<u32> = AttachmentType {
    namespace: "probe",
    name: "synced",
    default: || 0,
    codec: None,
    copy_on_death: false,
    sync: true,
};
struct Robot;
#[mod_api::horizon_part]
impl EntityPart for Robot {}
impl EntityPartState for Robot {
    type Data = u32;
    const DATA: &'static AttachmentType<u32> = &CHARGE;
}
struct Loud;
#[mod_api::horizon_part]
impl EntityPart for Loud {}
impl EntityPartState for Loud {
    type Data = u32;
    const DATA: &'static AttachmentType<u32> = &SYNCED;
}

/// Whether the module registers what the game refuses.
static BAD: AtomicBool = AtomicBool::new(false);
pub(super) fn register(r: &mut dyn Registrar) {
    let slot = || InventorySlotDefinition::new(Arc::new(Ring)).with_position([-3, 9]);
    if BAD.load(Ordering::Relaxed) {
        saw(r.inventory_slot("Not an id", slot()));
        saw(r.inventory_slot("other:ring", slot()));
        saw(r.inventory_slot("probe:ring", slot().with_empty_sprite("no sprite")));
        let refused = r.entity_part_with_state("minecraft:pig", Loud).unwrap_err();
        saw(refused.to_string().contains("probe:synced"));
        r.register_biome_source("other:ground", Ground);
        return;
    }
    r.register_preset_spawn_center("islands", Spawn);
    r.register_biome_source("ground", Ground);
    r.replace_level_generator("minecraft:the_end", "bands");
    r.register_placement_modifier_type("shift", vec![], Shift);
    r.register_holder_set_type("rest", Rest);
    r.register_structure_candidate_selector("nudge", Nudge);
    let salted = DatapackField::required("near", DatapackFieldKind::Bool);
    r.register_structure_placement_type("once", vec![salted], Once);
    let slot = slot().with_empty_sprite("probe:empty_ring");
    saw(r.inventory_slot("probe:ring", slot));
    r.entity_part_with_state("minecraft:pig", Robot).unwrap();
    let rotor = r.block_entity_type("probe:rotor").build();
    r.block_entity_part(&rotor, Rotor).unwrap();
}

pub(super) fn ask_paths(host: &mut dyn ServerHost, event: &mut PlayerLoadFromFileEvent<'_>) {
    saw((event.player, event.name));
    // Compared here, where a changed name would show.
    saw(event.directory == odd_path("/world/players"));
    saw(host.world_dir() == Some(odd_path("/saves")));
    saw(host.log_file() == odd_path("/logs"));
    // What the game changes, keeps or refuses of a list the module lends it.
    let stick = ItemStack::of(item_key(5));
    let own = Identifier::parse("probe:own").unwrap();
    for entity in [9, 404] {
        let mut list = ItemEnchantments::default();
        list.set(own.clone(), 2);
        let owner = EntityRef::new(WorldEpoch::new(1), entity);
        host.enchantment_level_for(owner, None, &stick, Some(&own), &mut list);
        saw(list
            .iter()
            .map(|(id, level)| (id.to_string(), level))
            .collect::<Vec<_>>());
    }
}
pub(super) fn ask_client(host: &mut dyn ClientHost) {
    saw((host.request_client_quit(), host.request_client_quit()));
    saw((
        host.preview_loading_overlay(0),
        host.preview_loading_overlay(u32::MAX),
    ));
    saw((host.request_world("save"), host.request_world("../save")));
}
pub(super) fn look(input: &ControllerLookInput) -> Option<[f32; 2]> {
    saw(input);
    let [x, y] = input.axes;
    (x > 0.0).then_some([x * input.sensitivity, -y])
}
pub(super) fn walk(event: &ControllerMoveEvent) -> Option<ControllerMoveOverride> {
    saw((event.axes, event.deadzone, event.frame_seconds));
    let [right, up] = event.axes;
    (!event.external_server).then(|| ControllerMoveOverride::new([-right, up], true))
}
pub(super) fn hitboxes(host: &dyn ClientHost, event: &mut DebugRendererViewEvent<'_>) {
    saw((event.id, event.view.camera, host.instance_dir()));
    let lines: Vec<_> = event
        .entities
        .iter()
        .map(|e| {
            WorldLine::new(
                e.bounds[0],
                e.bounds[1],
                0xFF00_FF00,
                2.0,
                WorldDepth::Tested,
            )
        })
        .collect();
    saw(event.draw.lines(&lines));
    saw(event.draw.lines(&[]));
    event.control.cancel_builtin();
}
pub(super) fn style(event: &mut LoadingOverlayStyleEvent<'_>) {
    saw((event.phase, event.progress));
    event.style.bar_background = Some(event.style.background);
    event.style.logo = LoadingOverlayLogo::ChannelDeltas {
        darken: 1,
        lighten: u32::MAX,
    };
}
pub(super) fn sprites(event: &mut RegisterFaceSpritePickersEvent<'_>) {
    event.pickers.register(
        Arc::new(Casing),
        vec!["probe:casing".into()],
        vec!["probe:a".into(), "probe:b".into()],
    );
}
pub(super) fn tints(event: &mut RegisterBlockTintSourcesEvent<'_>) {
    let layers = vec![TintLayer::Source(Arc::new(Red))];
    event.sources.register(layers, vec!["probe:casing".into()]);
}
pub(super) fn resolvers(event: &mut RegisterColorResolversEvent<'_>) {
    event.resolvers.register(Arc::new(Red));
}
pub(super) fn damage(event: &mut RegisterEnchantmentDamageEffectsEvent<'_>) {
    let id = Identifier::parse("probe:heavy").unwrap();
    event.effects.register(id, Arc::new(Heavy)).unwrap();
}
pub(super) fn dress(event: &mut RegisterClientItemExtensionsEvent<'_>) {
    let tree = ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO);
    saw(event.registrar.register_texture("probe:missing").is_err());
    let dress = Dress {
        model: event
            .registrar
            .register_model("probe:chest", &tree)
            .unwrap(),
        texture: event.registrar.register_texture("probe:cloth").unwrap(),
    };
    let mut register = |item, provider| {
        event
            .registrar
            .client_item_extensions(item_key(item), provider)
    };
    let [first, second] = [register(5, Arc::new(dress)), register(6, Arc::new(Plain))];
    saw((first, second, register(6, Arc::new(Plain)).is_err()));
}
pub(super) fn tag(event: &mut RegisterEntityRenderStateModifiersEvent<'_>) {
    let kinds = ["minecraft:pig", "minecraft:cow"];
    let tagger = Arc::new(Tagger(AtomicU64::new(0)));
    for kind in kinds {
        event.modifiers.register(kind.into(), tagger.clone());
    }
}

impl ConfigServerHost for World {
    fn world_dir(&self) -> Option<PathBuf> {
        Some(odd_path("/saves"))
    }
    fn log_file(&self) -> PathBuf {
        odd_path("/logs")
    }
}
impl ScreensClientHost for World {
    fn request_client_quit(&self) -> bool {
        self.0.lock().unwrap().replace("quit".into()).is_none()
    }
    fn preview_loading_overlay(&self, desired_ms: u32) -> bool {
        desired_ms == u32::MAX
    }
}
impl WorldRequestClientHost for World {
    fn request_world(&mut self, folder: &str) -> NativeWorldResult {
        match folder {
            "save" => NativeWorldResult::Queued,
            _ => NativeWorldResult::InvalidRequest,
        }
    }
}

/// What the game keeps of a client's colours.
#[derive(Default)]
struct Colors(Vec<TintLayer>, Vec<Arc<dyn BiomeColorResolver>>);
impl BlockTintSources for Colors {
    fn register(&mut self, layers: Vec<TintLayer>, _: Vec<String>) {
        self.0.extend(layers);
    }
}
impl ColorResolvers for Colors {
    fn register(&mut self, resolver: Arc<dyn BiomeColorResolver>) -> ColorResolver {
        self.1.push(resolver);
        ColorResolver::Grass
    }
}
/// What the game keeps of a server's damage effects.
#[derive(Default)]
struct Effects(Vec<Arc<dyn EnchantmentDamageEffect>>);
impl EnchantmentDamageEffects for Effects {
    fn register(
        &mut self,
        _: Identifier,
        effect: Arc<dyn EnchantmentDamageEffect>,
    ) -> Result<(), String> {
        self.0.push(effect);
        Ok(())
    }
}
/// What the game keeps of a client's modifiers.
#[derive(Default)]
struct Modifiers(Vec<(String, Arc<dyn EntityRenderStateModifier>)>);
impl EntityRenderStateModifiers for Modifiers {
    fn register(&mut self, kind: String, modifier: Arc<dyn EntityRenderStateModifier>) {
        self.0.push((kind, modifier));
    }
}

/// A row of casings along x, lit where x is odd.
struct Row;
impl BlockAndTintGetter for Row {
    fn block_state(&self, [x, ..]: [i32; 3]) -> BlockState {
        casing((x & 1) as u16)
    }
    fn fluid_state(&self, _: [i32; 3]) -> Option<FluidState> {
        None
    }
    fn brightness(&self, _: LightLayer, _: [i32; 3]) -> i32 {
        0
    }
    fn raw_brightness(&self, _: [i32; 3], _: i32) -> i32 {
        0
    }
    fn can_see_sky(&self, _: [i32; 3]) -> bool {
        false
    }
    fn shade(&self, _: Direction) -> f32 {
        1.0
    }
    fn block_tint(&self, _: [i32; 3], _: ColorResolver) -> u32 {
        0
    }
    fn min_y(&self) -> i32 {
        0
    }
    fn height(&self) -> i32 {
        16
    }
}
fn casing(lit: u16) -> BlockState {
    BlockStateRecord::new(block_key(3), lit).into()
}
impl BlockMetadata for Row {
    fn name(&self, _: BlockKey) -> Result<&str, BlockStateError> {
        Ok("probe:casing")
    }
    fn property(
        &self,
        state: BlockStateRecord,
        name: &str,
    ) -> Result<Option<&str>, BlockStateError> {
        assert_eq!(name, "lit");
        Ok(Some(["false", "true"][usize::from(state.state)]))
    }
    fn visit_properties(
        &self,
        _: BlockStateRecord,
        _: &mut dyn FnMut(&str, &str),
    ) -> Result<(), BlockStateError> {
        unreachable!()
    }
    fn with(
        &self,
        _: BlockStateRecord,
        _: &str,
        _: &str,
    ) -> Result<BlockStateRecord, BlockStateError> {
        unreachable!()
    }
    fn of(&self, _: BlockKey, _: &[StateConstraint]) -> Result<BlockStateRecord, BlockStateError> {
        unreachable!()
    }
}
impl PlacementModifierContext for Placement {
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
        Some(-64)
    }
    fn max_y(&mut self) -> Option<i32> {
        None
    }
    fn seed(&mut self) -> Option<i64> {
        None
    }
    fn dimension(&mut self) -> Option<&str> {
        None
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
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Option<i32> {
        (kind == HeightmapType::WorldSurface).then_some(60 + x + z)
    }
}
struct Tags;
impl HolderSetLookup for Tags {
    fn registry(&self) -> &str {
        "minecraft:item"
    }
    fn all(&self) -> Result<Vec<String>, HolderSetError> {
        Ok(vec!["a:first".into(), "a:second".into()])
    }
    fn tag(&self, tag: &str) -> Result<Vec<String>, HolderSetError> {
        match tag {
            "#a:tag" => Ok(vec!["a:tagged".into()]),
            _ => Err(HolderSetError(format!("Missing tag: '{tag}'"))),
        }
    }
    fn resolve_nested(&self, value: &DatapackValue) -> Result<Vec<String>, HolderSetError> {
        Ok(vec![format!("{value:?}")])
    }
}
struct Biomes;
impl StructurePlacementBiomes for Biomes {
    fn noise_biome(&mut self, [x, ..]: [i32; 3]) -> Option<Arc<str>> {
        (x > 2).then(|| ["a:a", "a:b"][(x / 5) as usize].into())
    }
}
#[derive(Default)]
struct Draw(Vec<WorldLine>);
impl WorldDrawContext for Draw {
    fn lines(&mut self, lines: &[WorldLine]) -> Result<(), DrawError> {
        self.0.extend_from_slice(lines);
        match lines {
            [] => Err(DrawError::CapacityExceeded),
            _ => Ok(()),
        }
    }
}

fn layer(texture: &str) -> EquipmentLayer<'_> {
    EquipmentLayer::__new(texture, true, Some(0x10_0000), false)
}

/// Another thread that has a host of its own to lend.
fn on_client_thread<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    on_worker(|| {
        let _world = PhaseOwner::scope(ModPhase::World);
        f()
    })
}

/// Registers what the game refuses: the module hears why, and none of it stays.
pub(super) fn refused_registration(install: impl Fn() -> Result<(), Vec<String>>) {
    BAD.store(true, Ordering::Relaxed);
    let refused = install().unwrap_err();
    BAD.store(false, Ordering::Relaxed);
    assert_eq!(
        seen(),
        ["Err(BadId)", "Err(NotOwned)", "Err(BadSprite)", "true"]
    );
    assert_eq!(refused.len(), 5, "{refused:?}");
    assert!(
        refused.iter().all(|why| why.contains("probe")),
        "{refused:?}"
    );
}

pub(super) fn run(module: &Module) {
    let mut world = World(Mutex::default());

    module.player_load_from_file(
        &mut world,
        &mut PlayerLoadFromFileEvent {
            player: 3,
            name: "Alex",
            directory: &odd_path("/world/players"),
        },
    );
    assert_eq!(
        seen(),
        [
            r#"(3, "Alex")"#,
            "true",
            "true",
            "true",
            r#"[("probe:own", 7), ("minecraft:sharpness", 3)]"#,
            r#"[("probe:own", 2)]"#,
        ]
    );
    drawing(module);
    generation();
    parts();
}

fn drawing(module: &Module) {
    let mut world = World(Mutex::default());
    let context = <RegistrationContext as RegistrationContextNew>::new();

    module.client_stopping(&mut world, &mut ClientStoppingEvent {});
    assert_eq!(
        seen(),
        ["(true, false)", "(false, true)", "(Queued, InvalidRequest)"]
    );

    let input =
        |x| ControllerLookInput::from_game([x, 0.5], 0.1, 0.25, [true, false], 0.05, true, false);
    let look = |x| {
        let sent = input(x);
        let turn = module.controller_look(&world, &mut ControllerLookEvent { input: &sent });
        assert_eq!(seen(), [format!("{sent:?}")]);
        turn
    };
    assert_eq!(look(1.0), Some([0.25, -0.5]));
    assert_eq!(look(-1.0), None);
    let walk = |external_server| {
        let mut event = ControllerMoveEvent {
            axes: [0.5, f32::NAN],
            deadzone: 0.2,
            frame_seconds: 0.01,
            external_server,
        };
        let moved = module.controller_move(&world, &mut event);
        assert_eq!(seen(), ["([0.5, NaN], 0.2, 0.01)"]);
        moved
    };
    let moved = walk(false).unwrap();
    assert!(moved.direction[0] == -0.5 && moved.direction[1].is_nan());
    assert!(moved.bypass_square_movement);
    assert_eq!(walk(true), None);

    let boxes = [DebugEntityHitbox::from_box(
        [1.0; 3],
        [[0.0; 3], [2.0, 3.0, 2.0]],
    )];
    for (id, built_in) in [(ENTITY_HITBOX_RENDERER, true), ("probe:own", false)] {
        let mut draw = Draw::default();
        let control = DebugRendererControl::new(built_in);
        module.debug_renderer_view(
            &world,
            &mut DebugRendererViewEvent {
                id,
                view: &WorldRenderView::new([1.0, 2.0, 3.0], 0.5, 9),
                draw: &mut draw,
                entities: &boxes,
                control: &control,
            },
        );
        assert_eq!(control.builtin_cancelled(), built_in);
        let line = WorldLine::new(
            [0.0; 3],
            [2.0, 3.0, 2.0],
            0xFF00_FF00,
            2.0,
            WorldDepth::Tested,
        );
        assert_eq!(draw.0, [line]);
        let view = format!("({id:?}, [1.0, 2.0, 3.0], \"/games/probe\")");
        assert_eq!(seen(), [&view, "Ok(())", "Err(CapacityExceeded)"]);
    }

    let mut style = LoadingOverlayStyle::new(0xFF11_2233);
    module.loading_overlay_style(&mut LoadingOverlayStyleEvent {
        phase: LoadingOverlayPhase::Reload,
        progress: 0.75,
        style: &mut style,
    });
    assert_eq!(seen(), ["(Reload, 0.75)"]);
    let mut expected = LoadingOverlayStyle::new(0xFF11_2233);
    expected.bar_background = Some(0xFF11_2233);
    expected.logo = LoadingOverlayLogo::ChannelDeltas {
        darken: 1,
        lighten: u32::MAX,
    };
    assert_eq!(style, expected);

    // A picker reads the level and the metadata the mesher lends it, on the mesher's thread.
    let mut pickers = FaceSpritePickerRegistry::default();
    module.register_face_sprite_pickers(
        &context,
        &mut RegisterFaceSpritePickersEvent {
            pickers: &mut pickers,
        },
    );
    let casings = pickers.into_registrations().remove(0);
    assert_eq!(casings.blocks, ["probe:casing"]);
    assert_eq!(casings.sprites, ["probe:a", "probe:b"]);
    let pick = |x: i32| {
        let state = Row.block_state([x, 0, 0]);
        let face = PickedFace::new(&state, &Row, [x, 0, 0], Direction::Up, 0);
        casings.picker.pick(&face, &Row)
    };
    on_worker(|| {
        let up = Direction::Up as u8 as f32;
        let joined = SpritePick::Sprite {
            sprite: 1,
            uv: [0.25, 0.0, 0.5, up],
        };
        assert_eq!([pick(2), pick(3)], [joined, SpritePick::Keep]);
    });

    let mut items = ClientItemExtensionRegistry::new(4, |name| name == "probe:cloth");
    module.register_client_item_extensions(
        &context,
        &mut RegisterClientItemExtensionsEvent {
            registrar: &mut items,
        },
    );
    assert_eq!(seen(), ["true", "(Ok(()), Ok(()), true)"]);
    let provider = |slot| items.provider(item_key(slot)).unwrap().clone();
    let stack = ItemStack::new(item_key(5), 3).unwrap();
    let (dress, plain) = (provider(5), provider(6));
    let kinds = EquipmentLayerType::Humanoid;
    let model = dress.armor_layer_model(&world, &stack, kinds, &layer("a:x"), 2);
    assert!(items.model(model).is_some());
    assert_eq!(
        seen(),
        [
            r#"("/games/probe", 3, Humanoid, 2)"#.to_owned(),
            format!("{:?}", layer("a:x")),
        ]
    );
    let legs = EquipmentLayerType::HumanoidLeggings;
    let model = dress.armor_layer_model(&world, &stack, legs, &layer("a:x"), 0);
    assert_eq!(model, ArmorModelRef::VANILLA);
    seen();
    let tint = dress.armor_layer_tint_color(&world, &stack, &layer("a:x"), 1, 0xFF00_0000);
    assert_eq!(tint, 0xFF10_0103);
    let texture = |name| dress.armor_texture(&world, &stack, kinds, &layer("a:x"), name);
    assert_eq!(items.texture(texture("a:y")), Some("probe:cloth"));
    assert_eq!(texture("a:x"), ArmorTextureRef::DEFAULT);
    // What a provider does not say is the game's own.
    assert_eq!(
        plain.armor_layer_tint_color(&world, &stack, &layer("a:x"), 0, 0),
        0xFF10_0000
    );
    let model = plain.armor_layer_model(&world, &stack, kinds, &layer("a:x"), 0);
    assert_eq!(model, ArmorModelRef::VANILLA);

    let mut modifiers = Modifiers::default();
    module.register_entity_render_state_modifiers(
        &context,
        &mut RegisterEntityRenderStateModifiersEvent {
            modifiers: &mut modifiers,
        },
    );
    let kinds: Vec<_> = modifiers.0.iter().map(|(kind, _)| &**kind).collect();
    assert_eq!(kinds, ["minecraft:pig", "minecraft:cow"]);
    let kept = &modifiers.0;
    let modify = |at: usize, id: u32, values: &mut EntityRenderStateValues| {
        let entity = EntityRef::new(WorldEpoch::new(1), id);
        kept[at].1.modify(&World(Mutex::default()), entity, values)
    };
    let expected = |was, id, asked| {
        let mut values = EntityRenderStateValues::default();
        values.set("probe:was", Tag::Int(was));
        values.set("probe:id", Tag::Int(id));
        values.set("probe:asked", Tag::Long(asked));
        values.set("probe:dir", Tag::String("/games/probe".into()));
        values
    };
    let mut values = EntityRenderStateValues::default();
    values.set("probe:old", Tag::Int(8));
    assert_eq!(modify(0, 5, &mut values), Ok(()));
    assert_eq!(values, expected(8, 5, 0));
    // Both kinds have the one modifier, whichever thread draws them. It says what it refused,
    // and its caller drops the values it had.
    let mut values = EntityRenderStateValues::default();
    let refused = on_client_thread(|| modify(1, 13, &mut values));
    assert_eq!(refused, Err("unlucky".into()));
    assert_eq!(values, expected(-1, 13, 1));

    // Let go twice by the game, dropped once by the module at its next call.
    drop(modifiers.0.pop());
    module.build_stars(&mut BuildStarsEvent {
        mesh: &mut StarMeshEdit::new(&mut Vec::new()),
    });
    assert_eq!(DROPPED.load(Ordering::Relaxed), 0);
    drop(modifiers);
    module.build_stars(&mut BuildStarsEvent {
        mesh: &mut StarMeshEdit::new(&mut Vec::new()),
    });
    assert_eq!(DROPPED.load(Ordering::Relaxed), 1);
}

/// Worldgen workers ask what the module registered on this thread.
fn generation() {
    use mod_api::__private as game;
    let spawn = game::preset_spawn_center("probe:islands").unwrap();
    let stem = |value| Compound::from([("offset".into(), value)]);
    assert_eq!(spawn.center(-5, &stem(Tag::Int(70))), Some([-5, 70]));
    assert_eq!(spawn.center(-5, &stem(Tag::Byte(1))), None);
    assert_eq!(spawn.center(-5, &Compound::new()), None);

    let (id, biomes, ground) = game::biome_source_declarations().remove(0);
    assert_eq!(id, "probe:ground");
    assert_eq!(biomes, ["minecraft:plains", "probe:oasis"]);
    let biome = |x, seed| on_worker(|| ground.noise_biome([x, 1, -3], seed));
    assert_eq!(
        [biome(2, 0), biome(3, 0), biome(2, i64::MIN + 1)],
        [0, 1, 1]
    );
    assert_eq!(
        game::level_generator_replacements(),
        [("minecraft:the_end".to_owned(), "probe:bands".to_owned())]
    );

    let (id, shift) = game::placement_modifier_type_declarations().next().unwrap();
    assert_eq!(id, shift.id.as_ref());
    assert_eq!((&*shift.id, shift.mod_id), ("probe:shift", "probe"));
    on_worker(|| {
        let config = |value| DatapackEntry {
            values: vec![("size".into(), value)],
        };
        let mut placement = Placement(config(DatapackValue::Int(4)), 6);
        let shift = &shift.modifier_type;
        let positions = shift.positions(&mut placement, [1, 2, 3]).unwrap();
        assert_eq!(positions, [[5, 2, 3], [1, 64, 10]]);
        let refused = shift.positions(&mut placement, [1, 200, 3]).unwrap_err();
        assert_eq!(refused.to_string(), "too high");
        // The draws of a refused placement were made all the same.
        assert_eq!(placement.1, 8);
        let mut placement = Placement(config(DatapackValue::Bool(true)), 0);
        assert!(shift.positions(&mut placement, [1, 2, 3]).is_err());
        assert_eq!(placement.1, 0);
    });
    assert_eq!(seen(), ["(None, Some(-64))"; 2]);

    let (id, owner, rest) = &game::holder_set_type_declarations()[0];
    assert_eq!((&**id, *owner), ("probe:rest", "probe"));
    let resolve = |tag: DatapackValue| {
        let nested = DatapackValue::Int(1);
        let value = DatapackValue::Object(vec![("of".into(), nested), ("tag".into(), tag)]);
        rest.resolve_value(&value, &Tags)
    };
    assert_eq!(
        resolve(DatapackValue::Text("#a:tag".into())).unwrap(),
        ["a:second", "Int(1)", "a:tagged", "minecraft:item"]
    );
    let missing = resolve(DatapackValue::Text("#a:none".into())).unwrap_err();
    assert_eq!(missing.0, "Missing tag: '#a:none'");
    let malformed = rest.resolve_value(&DatapackValue::Bool(true), &Tags);
    assert_eq!(malformed, Err("two fields".into()));
    // The mod's own panic is an answer, not the end of the module.
    let panicked = resolve(DatapackValue::Int(0)).unwrap_err();
    assert!(panicked.0.contains("a tag is a text"), "{panicked}");

    let (id, nudge) = game::structure_candidate_declarations().remove(0);
    assert_eq!(id, "probe:nudge");
    let candidate = |x| {
        let cell = StructureCell::new(StructureCellParts {
            level: "a:level",
            generator: "a:generator",
            structure_set: "a:set",
            seed: -2,
            cell: [x, -1],
            spacing: 34,
            separation: 8,
            spread: StructureSpreadType::Triangular,
            salt: 11,
        });
        let answer = on_worker(|| nudge.candidate(&cell));
        assert_eq!(seen(), [format!("{cell:?}")]);
        answer
    };
    assert_eq!(candidate(0), StructureCandidate::Vanilla);
    assert_eq!(candidate(1), StructureCandidate::Skip);
    let chunk = StructureCandidate::Chunk(ChunkPos::new(-68, -34));
    assert_eq!(candidate(-2), chunk);

    let (id, once) = game::structure_placement_type_declarations()
        .next()
        .unwrap();
    assert_eq!(id, once.id.as_ref());
    assert_eq!(
        (&*once.id, once.config[0].name.as_str()),
        ("probe:once", "near")
    );
    let config = DatapackEntry {
        values: vec![("near".into(), DatapackValue::Bool(true))],
    };
    let set = StructurePlacementSet::new("a:set", 6, 2, &config);
    on_worker(|| {
        let once = &once.placement_type;
        let chunks = once.chunks(&set, &mut Biomes);
        assert_eq!(chunks, Some(vec![ChunkPos::new(5, 0)]));
        assert!(once.is_placement_chunk(&set, ChunkPos::new(2, 0)));
        assert!(!once.is_placement_chunk(&set, ChunkPos::new(3, 0)));
    });
    assert_eq!(seen(), [format!(r#"("a:set", 6, 2, {config:?})"#)]);
}

fn parts() {
    let mut world = World(Mutex::default());
    let (id, ring) = mod_api::__private::parts_installation::inventory_slots().remove(0);
    assert_eq!((&*id, ring.position), ("probe:ring", [-3, 9]));
    assert_eq!(ring.empty_sprite.as_deref(), Some("probe:empty_ring"));
    let player =
        |id| mod_api::__private::game::player_ref(EntityRef::new(WorldEpoch::new(1), id), 9);
    let place = ring.behavior.place(&mut world, player(7));
    assert_eq!(place, Some(ModPlace::new("probe:rings", 7)));
    assert_eq!(ring.behavior.place(&mut world, player(0)), None);
    assert_eq!(ring.behavior.provenance_place(&mut world, player(7)), None);
    assert_eq!(seen(), ["true", "true"]);
    let stack = |count| ItemStack::new(item_key(5), count).unwrap();
    let may_place = |id, count| ring.behavior.may_place(&world, player(id), &stack(count));
    assert_eq!(
        [may_place(7, 1), may_place(7, 2), may_place(8, 1)],
        [true, false, false]
    );

    let states = mod_api::__private::entity_part_state_declarations();
    let [charge] = &*states else {
        panic!("{}", states.len());
    };
    assert_eq!((&*charge.mod_id, charge.kind), ("probe", "minecraft:pig"));
    assert_eq!(charge.state, PartStateDeclaration::of(&CHARGE));

    // A Part that ticks a scene's copy, routed by the block entity's own type.
    mod_api::__private::resolve_block_entity_types(["probe:rotor"], |_| Some(())).unwrap();
    let ticker = mod_api::__private::scene_block_entity_ticker("probe:rotor").unwrap();
    let mut fields = mod_api::item::containers::ModBlockEntityFields {
        nbt: Compound::from([("kept".into(), Tag::Int(1))]),
        items: vec![None],
        data: vec![6, 7],
    };
    mod_api::dispatch_block_entity_scene_tick(ticker, [1, 2, 3], casing(1), 40, &mut fields);
    assert_eq!(seen(), ["([1, 2, 3], 40, 1)"]);
    let nbt = [("kept".into(), Tag::Int(1)), ("phase".into(), Tag::Int(4))];
    assert_eq!(fields.nbt, Compound::from(nbt));
    assert_eq!((fields.items.len(), fields.data), (1, vec![7, 7]));
}

/// A handler the module no longer has: it is refused and the module stops. What the game still
/// holds then answers as if no mod had registered it, so nothing turns black or disappears.
pub(super) fn stop(module: &Module) {
    let world = World(Mutex::default());
    let entity = EntityRef::new(WorldEpoch::new(1), 5);
    let context = <RegistrationContext as RegistrationContextNew>::new();
    let mut items = ClientItemExtensionRegistry::new(4, |name| name == "probe:cloth");
    module.register_client_item_extensions(
        &context,
        &mut RegisterClientItemExtensionsEvent {
            registrar: &mut items,
        },
    );
    let mut modifiers = Modifiers::default();
    module.register_entity_render_state_modifiers(
        &context,
        &mut RegisterEntityRenderStateModifiersEvent {
            modifiers: &mut modifiers,
        },
    );
    let mut colors = Colors::default();
    let sources = &mut colors;
    module.register_block_tint_sources(&context, &mut RegisterBlockTintSourcesEvent { sources });
    let resolvers = &mut colors;
    module.register_color_resolvers(&context, &mut RegisterColorResolversEvent { resolvers });
    let mut damage = Effects::default();
    let effects = &mut damage;
    module.register_enchantment_damage_effects(
        &context,
        &mut RegisterEnchantmentDamageEffectsEvent { effects },
    );
    seen();
    let TintLayer::Source(tint) = &colors.0[0] else {
        panic!("not a source");
    };
    let tints = || {
        let state = casing(0);
        let info = ResolverBiome {
            temperature: 0.5,
            downfall: 0.5,
            colors: BiomeColors {
                grass: 1,
                foliage: 2,
                dry_foliage: 3,
                water: 4,
            },
        };
        [
            tint.color(&state, &Row),
            tint.color_in_world(&state, &Row, &Row, [0; 3]),
            tint.color_as_terrain_particle(&state, &Row, &Row, [0; 3]),
            colors.1[0].color("a:b", &info, 0.0, 0.0),
        ]
    };
    let stack = ItemStack::new(item_key(5), 3).unwrap();
    let hurt = |value| {
        let context = EnchantmentDamageContext {
            attacker: LivingRef::new(entity),
            victim: entity,
            weapon: &stack,
            level: 1,
            config: &Tag::Int(0),
        };
        damage.0[0].apply(&world, &context, value)
    };
    assert_eq!(hurt(4.5), 9.0);
    assert_eq!(tints(), [0xFFFF_0000, 0xFFFF_0000, 0xFFFF_0000, 0xFF_0000]);

    let mut values = EntityRenderStateValues::default();
    values.set("probe:old", Tag::Int(8));
    let kept = values.clone();
    let stale = Handler::shared(module, Id(1 << 40));
    let refused = EntityRenderStateModifier::modify(&stale, &world, entity, &mut values);
    assert!(refused.is_err() && module.is_stopped());
    assert!(
        modifiers.0[0]
            .1
            .modify(&world, entity, &mut values)
            .is_err()
    );
    assert_eq!(values, kept);

    let dress = items.provider(item_key(5)).unwrap();
    let kind = EquipmentLayerType::Humanoid;
    let bare = EquipmentLayer::__new("a:x", true, None, false);
    let plain = EquipmentLayer::__new("a:x", false, None, false);
    let model = dress.armor_layer_model(&world, &stack, kind, &bare, 0);
    assert_eq!(model, ArmorModelRef::VANILLA);
    let texture = dress.armor_texture(&world, &stack, kind, &bare, "a:y");
    assert_eq!(texture, ArmorTextureRef::DEFAULT);
    let tint = |layer: &_, dye| dress.armor_layer_tint_color(&world, &stack, layer, 0, dye);
    assert_eq!(
        [
            tint(&plain, 5),
            tint(&bare, 5),
            tint(&layer("a:x"), 0),
            tint(&bare, 0)
        ],
        [0xFFFF_FFFF, 5, 0xFF10_0000, 0]
    );
    // A weapon does what it did without the effect.
    assert_eq!(hurt(4.5), 4.5);
    assert_eq!(tints(), [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF, 0xFF_FFFF]);
}
