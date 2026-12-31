//! The same unmodified mod code runs against the Rust host and the native guest.
//! The mock host separately verifies arguments, and the mod verifies answers.
use mod_api::*;

pub(super) fn run(host: &mut dyn ClientHost) {
    assert_eq!(host.game_version(), "fixture-26.4.1");
    assert_eq!(host.protocol_name(1234), Some("fixture-26.4.1"));
    assert_eq!(host.protocol_name(-1), None);
    assert_eq!(host.loaded_mod_ids(), ["one", "two", "é"]);
    let block = host.block_key("fixture:lamp").unwrap();
    let state = BlockState::of(
        &host.block_states(),
        block,
        &[StateConstraint::new("lit", "true")],
    )
    .unwrap();
    let mut seen = Vec::new();
    state
        .visit_properties(&host.block_states(), |name, value| {
            seen.push((name.to_owned(), value.to_owned()));
        })
        .unwrap();
    assert_eq!(
        seen,
        [
            ("lit".into(), "true".into()),
            ("snowy".into(), "false".into())
        ]
    );
    let path = host.instance_dir();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(path.as_os_str().as_bytes(), b"fixture/\xff/world");
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        assert_eq!(
            path.as_os_str().encode_wide().collect::<Vec<_>>(),
            [0x66, 0x69, 0x78, 0x2f, 0xd800]
        );
    }

    assert!(host.setting("fixture", "value").is_none());
    host.set_setting("fixture", "value", "雪\0é");
    assert_eq!(host.setting("fixture", "value").as_deref(), Some("雪\0é"));

    // The same operations on two roots must not share data.
    let file = ConfigPath::new("fixture/é.bin").unwrap();
    let config = host.config_files();
    let data = host.data_files();
    assert_eq!(config.read(&file), Err(ConfigFileError::NotFound));
    assert_eq!(data.read(&file), Err(ConfigFileError::NotFound));
    assert_eq!(config.write(&file, &[11, 22, 255]), Ok(()));
    assert_eq!(data.write(&file, &[255, 0]), Ok(()));
    assert_eq!(config.read(&file), Ok(vec![11, 22, 255]));
    assert_eq!(data.read(&file), Ok(vec![255, 0]));
    assert!(
        config
            .list(&ConfigPath::root(), None, 1)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        config.list(&ConfigPath::root(), Some("after"), 0),
        Err(ConfigFileError::InvalidPage)
    );
    assert_eq!(config.delete(&file), Ok(()));
    assert_eq!(config.read(&file), Err(ConfigFileError::NotFound));
    assert_eq!(data.read(&file), Ok(vec![255, 0]));
    assert_eq!(data.delete(&file), Ok(()));

    let entity = host.entity(u32::MAX - 1).unwrap();
    assert_eq!(entity.id(), u32::MAX - 1);
    assert!(host.entity_is_valid(entity));
    assert!(host.entity(0).is_none());
    let level = host.level("minecraft:overworld").unwrap();
    assert!(host.level("fixture:missing").is_none());
    assert_eq!(
        level,
        LevelRef::new(WorldEpoch::new(1234), DimensionKey::OVERWORLD)
    );
    let uuid = 0xfedc_ba98_7654_3210_0123_4567_89ab_cdefu128;
    let player = host.player(uuid).unwrap();
    assert_eq!(player.entity(), entity);
    assert_eq!(player.uuid(), uuid);
    assert!(host.player(0).is_none());
    assert_eq!(level.game_time(host), Some(i64::MIN + 1));
    assert_eq!(level.world_uid(host), Some(uuid));
    let chunk = host.chunk(level, [-123, 456]).unwrap();
    assert_eq!(chunk.pos(), [-123, 456]);
    assert_eq!(chunk.level(), level);
    assert_eq!(
        chunk.heightmap(host, Heightmap::WorldSurface),
        Some(vec![i16::MIN, -1, 0, i16::MAX])
    );

    assert_eq!(host.cursor(), [1.5, -3.125]);
    assert!(host.set_pointer([-40.5, 0.25]));
    assert_eq!(host.cursor(), [-40.5, 0.25]);
    assert!(!host.set_pointer([f32::INFINITY, 0.25]));
    assert_eq!(host.cursor(), [-40.5, 0.25]);
    assert_eq!(host.millis(), u64::MAX - 1);
    host.claim_items("fixture", &["fixture:a".into(), "fixture:b".into()]);
    host.claim_items("fixture", &[]);

    assert!(matches!(host.hud_mode(), HudMode::NoHud));
    host.set_hud_mode(HudMode::AllHidden);
    assert!(matches!(host.hud_mode(), HudMode::AllHidden));
    assert!(host.debug_overlay_visible());
    assert!(host.set_experience_bar_pinned(true));
    assert!(host.set_experience_bar_pinned(false));
    assert_eq!(host.map_revision(-200), Some(u64::MAX - 2));
    assert_eq!(host.map_revision(0), None);
    assert_eq!(host.map_palette(), [0, 0xaa_bb_cc_dd, u32::MAX]);
    assert_eq!(
        host.project([1.5, -3.25, 12.125]),
        Some([1.5, -3.25, 12.125])
    );
    assert_eq!(host.project([1.5, -3.25, f64::INFINITY]), None);
    assert_eq!(host.local_attack_strength_scale(-0.0), Some(0.5));
    assert_eq!(host.local_attack_strength_scale(f32::INFINITY), None);
    assert_eq!(host.local_sleep_timer(), Some(109));
    assert_eq!(
        host.client_surface_heights(
            &[(-1, 2), (i32::MAX, 0), (-1, 2)],
            Heightmap::MotionBlocking
        ),
        Ok(vec![Some(-64), None, Some(-64)])
    );
    assert_eq!(
        host.client_surface_heights(&[], Heightmap::MotionBlocking),
        Err("empty columns".into())
    );
    assert_eq!(host.set_local_rotation(-12.5, 80.25), Ok(()));
    assert_eq!(
        host.set_local_rotation(f32::INFINITY, 80.25),
        Err(LocalRotationError::NotFinite)
    );
    let (count, ids) = host
        .client_entity_batch(level, (-1.5, 2.0, 3.0), (4.0, 5.0, 6.0))
        .unwrap();
    assert_eq!(count, 64);
    assert_eq!(ids, std::array::from_fn(|i| u32::MAX - i as u32));
    let (count, ids) = host
        .client_entity_batch(level, (0.0, 0.0, 0.0), (1.0, 1.0, 1.0))
        .unwrap();
    assert_eq!(count, 3);
    assert_eq!(&ids[..3], &[7, 0, u32::MAX]);
    assert!(ids[3..].iter().all(|&id| id == 0));

    assert_eq!(host.local_selected_slot(), Some(0));
    assert_eq!(host.select_hotbar_slot(8), Ok(()));
    assert_eq!(host.local_selected_slot(), Some(8));
    assert_eq!(
        host.select_hotbar_slot(u8::MAX),
        Err(HotbarSlotError::OutOfRange { slot: u8::MAX })
    );
    assert_eq!(host.local_selected_slot(), Some(8));
    assert!(host.send_use_item_on([i32::MIN, -1, 70], 5, true));
    assert!(!host.send_use_item_on([0, 1, 2], 0, false));

    assert!(host.send_spectator_teleport([u64::MAX, 0x1234_5678_90ab_cdef]));
    assert!(!host.send_spectator_teleport([0, 0]));
    assert_eq!(host.screen_slot(usize::MAX), Some([19.5, -12.0]));
    assert_eq!(host.screen_slot(0), None);

    // These are in-memory test answers; no replay, editor, or sound is opened.
    let dimensions = Compound::from([
        ("fixture:empty".into(), Tag::Compound(Compound::new())),
        (
            "fixture:嵐".into(),
            Tag::Compound(Compound::from([
                ("count".into(), Tag::Long(i64::MIN + 1)),
                ("name".into(), Tag::String("雪\0é".into())),
            ])),
        ),
    ]);
    assert_eq!(host.preset_editor_dimensions(), None);
    assert!(host.set_preset_editor_dimensions(dimensions.clone()));
    assert_eq!(host.preset_editor_dimensions(), Some(dimensions.clone()));
    assert!(!host.set_preset_editor_dimensions(Compound::new()));
    assert_eq!(host.preset_editor_dimensions(), Some(dimensions));
    let marks = vec![
        ReplayMarker::new(9, "first"),
        ReplayMarker::new(0, "雪"),
        ReplayMarker::new(9, "last"),
    ];
    assert_eq!(host.replay_markers(), Ok(vec![]));
    assert_eq!(host.replay_replace_markers(marks.clone()), Ok(()));
    assert_eq!(
        host.replay_markers(),
        Ok(vec![marks[1].clone(), marks[0].clone(), marks[2].clone()])
    );
    assert_eq!(host.replay_replace_markers(vec![]), Ok(()));
    assert_eq!(host.replay_markers(), Ok(vec![]));
    let sound = SoundPlay::ui("fixture:codec");
    assert!(
        host.play_local_pcm(&sound, &[i16::MIN, 0, i16::MAX, -1], 48_000, 2, 1, 0)
            .is_none()
    );
    assert!(
        host.play_local_pcm(&sound, &[], 48_000, u16::MAX, 0, 0)
            .is_none()
    );
    assert_eq!(&*host.known_recipes(), &[i32::MIN, -1, 0, i32::MAX]);

    assert_eq!(host.local_player_arm_skin(), Some(("fixture:skin", true)));
    // Keep the borrow live across another host call: the guest must not overwrite it.
    let (skin, _) = host.local_player_arm_skin().unwrap();
    assert_eq!(host.game_version(), "fixture-26.4.1");
    assert_eq!(skin, "fixture:skin");
    let resource = Identifier::parse("fixture:data.bin").unwrap();
    assert_eq!(
        host.resource(PackType::ClientResources, &resource),
        Some(vec![0, 128, 255])
    );
    assert_eq!(
        host.resource_stack(PackType::ClientResources, &resource),
        vec![vec![], vec![0, 128, 255]]
    );

    assert_eq!(host.open_chat("é雪"), Ok(()));
    assert_eq!(host.open_chat("again"), Err("already open".into()));
    assert_eq!(host.chat_remove_tagged("fixture:tag"), 2);

    // The socket is an in-memory resource owned by the test host; no real network runs.
    let socket = host.open_udp_socket().unwrap();
    assert_eq!(socket.local_addr(), "127.0.0.1:1");
    assert!(!socket.is_closed());
    assert_eq!(socket.send_to("fixture:123", &[0, 128, 255]), Ok(3));
    assert_eq!(
        socket.send_to("bad", &[]),
        Err(UdpSendError::BadDestination)
    );
    let packets = socket.poll();
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].source, "fixture:123");
    assert_eq!(packets[0].bytes, [0, 128, 255]);
    assert!(socket.poll().is_empty());
    socket.close();
    assert!(socket.is_closed());
    assert!(socket.local_addr().is_empty());
    assert_eq!(
        socket.send_to("fixture:123", &[1]),
        Err(UdpSendError::Closed)
    );
    drop(socket);
}

/// The native permission check happens before the mock host is contacted. In direct
/// Rust, the mock enforces the same permission to supply an independent oracle.
pub(super) fn clipboard(host: &mut dyn ClientHost) {
    let allowed = host.setting("fixture", "clipboard").as_deref() == Some("allowed");
    assert_eq!(
        host.clipboard_text().as_deref(),
        allowed.then_some("before")
    );
    assert_eq!(host.set_clipboard_text("after"), allowed);
    assert_eq!(host.clipboard_text().as_deref(), allowed.then_some("after"));
}

/// A server import whose mutable argument must actually be written back to the mod.
pub(super) fn server(host: &mut dyn ServerHost) {
    let entity = host.entity(u32::MAX - 1).unwrap();
    let stick = host
        .item_key(&Identifier::parse("minecraft:stick").unwrap())
        .unwrap();
    let stack = ItemStack::new(stick, 3).unwrap();
    let first = Identifier::parse("fixture:first").unwrap();
    let next = Identifier::parse("fixture:next").unwrap();
    let missing = Identifier::parse("fixture:missing").unwrap();
    let mut enchantments = ItemEnchantments::default();
    enchantments.set(first.clone(), 2);
    host.enchantment_level_for(entity, Some("ring"), &stack, Some(&next), &mut enchantments);
    assert_eq!(enchantments.level(&first), 0);
    assert_eq!(enchantments.level(&next), 7);
    host.enchantment_level_for(entity, None, &stack, None, &mut enchantments);
    assert_eq!(enchantments.level(&next), 7);
    assert_eq!(enchantments.level(&missing), 0);
    assert_eq!(enchantments.len(), 1);

    let display = host.display(entity).unwrap();
    assert_eq!(display.entity(), entity);
    assert_eq!(display.text_opacity(host), Some(-1));
    assert!(display.set_text_opacity(host, i8::MIN));
    assert_eq!(display.text_opacity(host), Some(i8::MIN));
    assert!(display.set_text_opacity(host, i8::MAX));
    assert_eq!(display.text_opacity(host), Some(i8::MAX));
    let level = host.level("minecraft:overworld").unwrap();
    assert_eq!(level.clock_time(host), Some(0));
    assert!(level.set_clock_time(host, i64::MIN + 2));
    assert_eq!(level.clock_time(host), Some(i64::MIN + 2));

    assert_eq!(host.tick_stats(), (18.5, 55.125));
    assert_eq!(host.tick_times(), [0, 123, u64::MAX]);
}

/// Both optional frame accessors must really distinguish no host, read-only and writable frames.
pub(super) fn hit(
    level: &mut dyn LevelRandomHost,
    event: &mut LivingIncomingDamageEvent<'_>,
) -> Flow {
    assert_eq!(event.kind, "fixture:dummy");
    assert_eq!(event.source.damage_type, "minecraft:fall");
    assert_eq!(event.victim.position, [1.25, -2.5, 3.0]);
    assert_eq!(event.container.original(), 8.0);
    if event.entity == 1 {
        assert!(level.hit().is_none());
        assert!(level.hit_mut().is_none());
        return Flow::Continue;
    }
    let hit = level.hit().unwrap();
    assert!(!hit.is_client_side());
    let hit = level.hit_mut();
    if event.entity == 2 {
        assert!(hit.is_none());
        return Flow::Continue;
    }
    assert_eq!(event.entity, 3);
    let hit = hit.unwrap();
    assert!(hit.entity_push(EntityRef::new(WorldEpoch::new(1234), 42), [1.0, -2.0, 3.0]));
    assert!(!hit.entity_push(
        EntityRef::new(WorldEpoch::new(1234), 42),
        [0.0, f64::INFINITY, 0.0]
    ));
    event.container.set_new_damage(2.5);
    Flow::Cancel
}

/// Borrowed record fields and slices of borrowed pairs travel through a draw frame.
pub(super) fn draw(host: &dyn ClientHost, event: &mut RenderHandEvent<'_, '_>) -> Flow {
    assert_eq!(event.render.player, u128::MAX - 11);
    assert_eq!(event.render.hand, Hand::Main);
    assert_eq!(event.render.partial, 0.25);
    let block = host.block_key("fixture:lamp").unwrap();
    let name = String::from("fixture:雪");
    let faces = [
        Some(CubeFace::new(&name)),
        None,
        Some(CubeFace::new("fixture:side").with_uv([1.0, 2.0, 9.0, 12.0])),
        None,
        None,
        None,
    ];
    assert!(
        event
            .draw
            .cube([-1.0, 2.0, 3.0], [8.0, 14.0, 16.0], faces, 0xcc_bb_aa)
    );
    assert!(!event.draw.cube([0.0; 3], [1.0; 3], [None; 6], 0));
    assert!(
        event
            .draw
            .block(block, &[("lit", "true"), ("snowy", "false")])
    );
    assert!(!event.draw.block(block, &[]));
    event.render.translation = [1.0, -2.0, 3.5];
    event.render.scale = 0.75;
    Flow::Cancel
}

/// The registered workers lend their actual contexts through the same ABI as game worldgen.
pub(super) fn register(registrar: &mut dyn Registrar) {
    let item = registrar.item_key("minecraft:stick");
    registrar.item_container(&item, |host: &dyn Host| match host.game_version() {
        "fixture:container" | "fixture-version" => Some(17),
        "fixture:missing" => None,
        other => panic!("unexpected container host {other}"),
    });
    registrar.register_feature_type(
        "shape_config_feature",
        vec![DatapackField::required(
            "name",
            DatapackFieldKind::Text { max_len: 64 },
        )],
        ConfigFeature,
    );
    registrar.register_structure_type("shape_config_structure", ConfigStructure);
    registrar.register_structure_placement_type(
        "shape_config_placement",
        vec![DatapackField::required(
            "count",
            DatapackFieldKind::Int { min: 0, max: 10 },
        )],
        BiomePlacement,
    );
}

struct ConfigFeature;
impl FeatureType for ConfigFeature {
    fn place(
        &self,
        context: &mut dyn FeatureContext,
        origin: [i32; 3],
    ) -> Result<bool, FeatureError> {
        let config = context.config();
        let again = context.config();
        assert_eq!(config, again);
        let name = config.get("name");
        if name == Some(&DatapackValue::Text("拒绝".into())) {
            return Ok(false);
        }
        assert_eq!(name, Some(&DatapackValue::Text("雪\0é".into())));
        assert_eq!(origin, [-9, 61, 17]);
        Ok(context.ensure_can_write(origin))
    }
}

struct ConfigStructure;
#[derive(Debug)]
struct ConfigPiece([i32; 3]);
impl StructurePiece for ConfigPiece {
    fn bounding_box(&self) -> BoundingBox {
        BoundingBox::new(self.0, [self.0[0] + 1, self.0[1] + 2, self.0[2] + 3])
    }
    fn post_process(&self, _: &mut dyn PieceContext) -> Result<(), StructureError> {
        Ok(())
    }
    fn add_additional_save_data(&self, tag: &mut Compound) {
        tag.insert("fixture_pos".into(), Tag::IntArray(self.0.to_vec()));
    }
}
impl StructureType for ConfigStructure {
    fn find_generation_point(&self, context: &mut dyn GenerationContext) -> Option<FoundStructure> {
        // The first shared owned value must remain valid across another import.
        let config = context.config();
        assert_eq!(context.seed(), i64::MIN + 3);
        assert_eq!(config.as_ref(), context.config().as_ref());
        if config.as_ref() == &Tag::Int(0) {
            return None;
        }
        assert_eq!(
            config.as_ref(),
            &Tag::Compound(Compound::from([
                ("label".into(), Tag::String("雪\0é".into())),
                ("values".into(), Tag::LongArray(vec![i64::MIN, 0, i64::MAX]))
            ]))
        );
        let chunk = context.chunk();
        assert_eq!(chunk, ChunkPos::new(-4, 9));
        let pos = [chunk.x * 16 + 3, 63, chunk.z * 16 + 5];
        Some(FoundStructure {
            position: pos,
            pieces: vec![std::sync::Arc::new(ConfigPiece(pos))],
        })
    }
    fn load_piece(
        &self,
        _: &dyn BlockMetadata,
        _: &Compound,
    ) -> Result<std::sync::Arc<dyn StructurePiece>, StructureError> {
        Err(StructureError("not a saved fixture piece".into()))
    }
}

struct BiomePlacement;
impl StructurePlacementType for BiomePlacement {
    fn chunks(
        &self,
        set: &StructurePlacementSet<'_>,
        biomes: &mut dyn StructurePlacementBiomes,
    ) -> Option<Vec<ChunkPos>> {
        assert_eq!(
            (set.structure_set, set.seed, set.salt),
            ("shape_probe:fixture_set", i64::MIN + 4, -9)
        );
        assert_eq!(set.config.get("count"), Some(&DatapackValue::Int(2)));
        let first = biomes.noise_biome([-2, 0, 3]);
        let missing = biomes.noise_biome([3, 4, 5]);
        assert!(missing.is_none());
        let second = biomes.noise_biome([6, -7, 8]);
        match (first.as_deref(), second.as_deref()) {
            (Some("fixture:雪"), Some("fixture:é")) => {
                Some(vec![ChunkPos::new(-2, 3), ChunkPos::new(6, 8)])
            }
            (None, None) => None,
            got => panic!("unexpected biome fixture values {got:?}"),
        }
    }
}
