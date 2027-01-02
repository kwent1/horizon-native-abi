//! Observable host state for the dedicated differential fixture.
use horizon_mod_native_bridge::Module;
use mod_api::{__private::game::BackendMutRefOf, prelude::*, *};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{Arc, Mutex},
};

type Calls = Arc<Mutex<Vec<&'static str>>>;
fn level() -> LevelRef {
    LevelRef::new(WorldEpoch::new(1234), DimensionKey::OVERWORLD)
}
fn entity() -> EntityRef {
    EntityRef::new(WorldEpoch::new(1234), u32::MAX - 1)
}
const UUID: u128 = 0xfedc_ba98_7654_3210_0123_4567_89ab_cdef;
struct Case {
    calls: Calls,
    settings: Mutex<Option<String>>,
    clipboard_allowed: bool,
    clipboard: Mutex<String>,
    cursor: Cell<[f32; 2]>,
    claims: Vec<String>,
    hud: HudMode,
    pinned: bool,
    rotation: [f32; 2],
    slot: u8,
    chat: Option<String>,
    dimensions: Mutex<Option<Compound>>,
    marks: Vec<ReplayMarker>,
    opacity: i8,
    clock: i64,
}
impl Case {
    fn note(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}
impl Host for Case {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(mod_api::__private::backend_ref(self))
    }
}
mod_api::impl_host_areas!(
    Case,
    except(
        config, entities, players, levels, resources, items, recipes, keys
    )
);
impl ConfigHost for Case {
    fn game_version(&self) -> &'static str {
        self.note("import:Host::game_version");
        "fixture-26.4.1"
    }
    fn protocol_name(&self, protocol: i32) -> Option<&'static str> {
        self.note("import:Host::protocol_name");
        assert!(matches!(protocol, 1234 | -1));
        (protocol == 1234).then_some("fixture-26.4.1")
    }
    fn loaded_mod_ids(&self) -> Vec<String> {
        self.note("import:Host::loaded_mod_ids");
        vec!["one".into(), "two".into(), "é".into()]
    }
    fn instance_dir(&self) -> PathBuf {
        self.note("import:Host::instance_dir");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_vec(b"fixture/\xff/world".to_vec()))
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_wide(&[
                0x66, 0x69, 0x78, 0x2f, 0xd800,
            ]))
        }
    }
    fn setting(&self, mod_id: &str, key: &str) -> Option<String> {
        self.note("import:Host::setting");
        assert_eq!(mod_id, "fixture");
        match key {
            "clipboard" => Some(
                if self.clipboard_allowed {
                    "allowed"
                } else {
                    "denied"
                }
                .into(),
            ),
            "value" => self.settings.lock().unwrap().clone(),
            _ => panic!("unexpected setting {key}"),
        }
    }
    fn config_files(&self) -> &'static dyn ConfigFiles {
        &CONFIG
    }
    fn data_files(&self) -> &'static dyn ConfigFiles {
        &DATA
    }
    fn set_setting(&self, mod_id: &str, key: &str, value: &str) {
        self.note("import:Host::set_setting");
        assert_eq!((mod_id, key, value), ("fixture", "value", "雪\0é"));
        *self.settings.lock().unwrap() = Some(value.into());
    }
}
// No actual files: roots are separate in-memory values. The guest obtains a
// frame accessor locally, while direct Rust receives this borrowed service.
type FileCalls = Vec<(&'static str, &'static str)>;
static FILE_CALLS: Mutex<FileCalls> = Mutex::new(Vec::new());
struct Root(&'static str, Mutex<Option<Vec<u8>>>);
static CONFIG: Root = Root("config", Mutex::new(None));
static DATA: Root = Root("data", Mutex::new(None));
impl Root {
    fn note(&self, call: &'static str, file: &ConfigPath) {
        assert_eq!(file.as_str(), "fixture/é.bin");
        FILE_CALLS.lock().unwrap().push((self.0, call));
    }
}
impl ConfigFiles for Root {
    fn read(&self, file: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        self.note("import:ConfigFiles::read", file);
        self.1
            .lock()
            .unwrap()
            .clone()
            .ok_or(ConfigFileError::NotFound)
    }
    fn write(&self, file: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
        self.note("import:ConfigFiles::write", file);
        assert_eq!(
            bytes,
            if self.0 == "config" {
                &[11, 22, 255][..]
            } else {
                &[255, 0][..]
            }
        );
        *self.1.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
    fn list(
        &self,
        folder: &ConfigPath,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
        FILE_CALLS
            .lock()
            .unwrap()
            .push((self.0, "import:ConfigFiles::list"));
        assert_eq!(self.0, "config");
        assert_eq!(folder.as_str(), "");
        match (after, limit) {
            (None, 1) => Ok(vec![]),
            (Some("after"), 0) => Err(ConfigFileError::InvalidPage),
            _ => panic!("unexpected config page"),
        }
    }
    fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
        unreachable!()
    }
    fn delete(&self, file: &ConfigPath) -> Result<(), ConfigFileError> {
        self.note("import:ConfigFiles::delete", file);
        assert!(self.1.lock().unwrap().take().is_some());
        Ok(())
    }
}
impl ItemsHost for Case {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.note("import:Host::item_key");
        assert_eq!(id.to_string(), "minecraft:stick");
        mod_api::__private::item_key("minecraft:stick")
    }
}
impl EntitiesHost for Case {
    fn entity(&self, id: u32) -> Option<EntityRef> {
        self.note("import:Host::entity");
        assert!(id == u32::MAX - 1 || id == 0);
        (id != 0).then(entity)
    }
    fn entity_is_valid(&self, e: EntityRef) -> bool {
        self.note("import:Host::entity_is_valid");
        assert_eq!(e, entity());
        true
    }
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        self.note("import:Host::level");
        assert!(matches!(
            dimension,
            "minecraft:overworld" | "fixture:missing"
        ));
        (dimension == "minecraft:overworld").then(level)
    }
}
impl PlayersHost for Case {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.note("import:Host::player");
        assert!(matches!(uuid, UUID | 0));
        (uuid == UUID).then(|| mod_api::__private::game::player_ref(entity(), UUID))
    }
}
impl LevelsHost for Case {
    fn chunk(&self, l: LevelRef, pos: [i32; 2]) -> Option<ChunkRef> {
        self.note("import:Host::chunk");
        assert_eq!((l, pos), (level(), [-123, 456]));
        Some(ChunkRef::new(l, pos))
    }
}
impl Backend for Case {}
mod_api::impl_backend_areas!(Case, except(levels, displays, block_states));
impl LevelsClientBackend for Case {}
impl LevelsBackend for Case {
    fn level_game_time(&self, l: LevelRef) -> Option<i64> {
        self.note("import:Backend::level_game_time");
        assert_eq!(l, level());
        Some(i64::MIN + 1)
    }
    fn level_world_uid(&self, l: LevelRef) -> Option<u128> {
        self.note("import:Backend::level_world_uid");
        assert_eq!(l, level());
        Some(UUID)
    }
    fn level_clock_time(&self, l: LevelRef) -> Option<i64> {
        self.note("import:Backend::level_clock_time");
        assert_eq!(l, level());
        Some(self.clock)
    }
    fn chunk_heightmap(&self, chunk: ChunkRef, kind: Heightmap) -> Option<Vec<i16>> {
        self.note("import:Backend::chunk_heightmap");
        assert_eq!(
            (chunk.level(), chunk.pos(), kind),
            (level(), [-123, 456], Heightmap::WorldSurface)
        );
        Some(vec![i16::MIN, -1, 0, i16::MAX])
    }
}
impl KeysHost for Case {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        self.note("import:Host::block_key");
        assert_eq!(id, "fixture:lamp");
        mod_api::__private::block_key(id)
    }
}
impl BlockStatesBackend for Case {
    fn block_metadata_of(
        &self,
        block: BlockKey,
        properties: &[StateConstraint],
    ) -> Result<BlockStateRecord, BlockStateError> {
        self.note("import:Backend::block_metadata_of");
        assert_eq!(
            block,
            mod_api::__private::block_key("fixture:lamp").unwrap()
        );
        assert_eq!(properties.len(), 1);
        mod_api::__private::block_definitions()
            .unwrap()
            .of(block, properties)
    }
    fn block_metadata_visit_properties(
        &self,
        state: BlockStateRecord,
        visit: &mut dyn FnMut(&str, &str),
    ) -> Result<(), BlockStateError> {
        self.note("import:Backend::block_metadata_visit_properties");
        assert_eq!(
            state.block,
            mod_api::__private::block_key("fixture:lamp").unwrap()
        );
        assert_eq!(state.state, 1);
        mod_api::__private::block_definitions()
            .unwrap()
            .visit_properties(state, visit)
    }
}
impl DisplaysBackend for Case {
    fn display_text_opacity(&self, display: DisplayRef) -> Option<i8> {
        self.note("import:Backend::display_text_opacity");
        assert_eq!(display.entity(), entity());
        Some(self.opacity)
    }
}
impl RecipesHost for Case {
    fn known_recipes(&mut self) -> Arc<[i32]> {
        self.note("import:Host::known_recipes");
        Arc::from([i32::MIN, -1, 0, i32::MAX])
    }
}
impl ResourcesHost for Case {
    fn resource(&self, pack_type: PackType, id: &Identifier) -> Option<Vec<u8>> {
        self.note("import:Host::resource");
        assert_eq!(pack_type, PackType::ClientResources);
        assert_eq!(id.to_string(), "fixture:data.bin");
        Some(vec![0, 128, 255])
    }
    fn resource_stack(&self, pack_type: PackType, id: &Identifier) -> Vec<Vec<u8>> {
        self.note("import:Host::resource_stack");
        assert_eq!(pack_type, PackType::ClientResources);
        assert_eq!(id.to_string(), "fixture:data.bin");
        vec![vec![], vec![0, 128, 255]]
    }
}
impl ClientHost for Case {}
mod_api::impl_client_host_areas!(
    Case,
    except(
        client_input,
        client_view,
        players,
        draw,
        network,
        screens,
        replay,
        effects
    )
);
impl ClientInputClientHost for Case {
    fn clipboard_text(&self) -> Option<String> {
        if !self.clipboard_allowed {
            return None;
        }
        self.note("import:ClientHost::clipboard_text");
        Some(self.clipboard.lock().unwrap().clone())
    }
    fn set_clipboard_text(&self, value: &str) -> bool {
        if !self.clipboard_allowed {
            return false;
        }
        self.note("import:ClientHost::set_clipboard_text");
        assert_eq!(value, "after");
        *self.clipboard.lock().unwrap() = value.into();
        true
    }
    fn cursor(&self) -> [f32; 2] {
        self.note("import:ClientHost::cursor");
        self.cursor.get()
    }
    fn set_pointer(&self, at: [f32; 2]) -> bool {
        self.note("import:ClientHost::set_pointer");
        assert!(at == [-40.5, 0.25] || at == [f32::INFINITY, 0.25]);
        if at.iter().all(|v| v.is_finite()) {
            self.cursor.set(at);
            true
        } else {
            false
        }
    }
    fn millis(&self) -> u64 {
        self.note("import:ClientHost::millis");
        u64::MAX - 1
    }
    fn claim_items(&mut self, mod_id: &str, ids: &[String]) {
        self.note("import:ClientHost::claim_items");
        assert_eq!(mod_id, "fixture");
        assert!(ids == ["fixture:a", "fixture:b"] || ids.is_empty());
        self.claims = ids.to_vec();
    }
}
impl ClientViewClientHost for Case {
    fn hud_mode(&self) -> HudMode {
        self.note("import:ClientHost::hud_mode");
        self.hud
    }
    fn set_hud_mode(&mut self, mode: HudMode) {
        self.note("import:ClientHost::set_hud_mode");
        assert!(matches!(mode, HudMode::AllHidden));
        self.hud = mode;
    }
    fn debug_overlay_visible(&self) -> bool {
        self.note("import:ClientHost::debug_overlay_visible");
        true
    }
    fn set_experience_bar_pinned(&mut self, pinned: bool) -> bool {
        self.note("import:ClientHost::set_experience_bar_pinned");
        assert_ne!(self.pinned, pinned);
        self.pinned = pinned;
        true
    }
    fn map_revision(&self, id: i32) -> Option<u64> {
        self.note("import:ClientHost::map_revision");
        assert!(matches!(id, -200 | 0));
        (id == -200).then_some(u64::MAX - 2)
    }
    fn map_palette(&self) -> Vec<u32> {
        self.note("import:ClientHost::map_palette");
        vec![0, 0xaa_bb_cc_dd, u32::MAX]
    }
    fn project(&self, at: [f64; 3]) -> Option<[f32; 3]> {
        self.note("import:ClientHost::project");
        assert!(at == [1.5, -3.25, 12.125] || at == [1.5, -3.25, f64::INFINITY]);
        at.iter()
            .all(|v| v.is_finite())
            .then(|| at.map(|v| v as f32))
    }
    fn local_attack_strength_scale(&self, partial: f32) -> Option<f32> {
        self.note("import:ClientHost::local_attack_strength_scale");
        assert!(partial.to_bits() == (-0.0f32).to_bits() || partial == f32::INFINITY);
        partial.is_finite().then_some(0.5)
    }
    fn local_sleep_timer(&self) -> Option<u32> {
        self.note("import:ClientHost::local_sleep_timer");
        Some(109)
    }
    fn client_surface_heights(
        &self,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
    ) -> Result<Vec<Option<i32>>, String> {
        self.note("import:ClientHost::client_surface_heights");
        assert_eq!(heightmap, Heightmap::MotionBlocking);
        if columns.is_empty() {
            Err("empty columns".into())
        } else {
            assert_eq!(columns, [(-1, 2), (i32::MAX, 0), (-1, 2)]);
            Ok(vec![Some(-64), None, Some(-64)])
        }
    }
    fn set_local_rotation(&mut self, yaw: f32, pitch: f32) -> Result<(), LocalRotationError> {
        self.note("import:ClientHost::set_local_rotation");
        assert_eq!(pitch, 80.25);
        if yaw.is_finite() {
            assert_eq!(yaw, -12.5);
            self.rotation = [yaw, pitch];
            Ok(())
        } else {
            assert_eq!(yaw, f32::INFINITY);
            Err(LocalRotationError::NotFinite)
        }
    }
    fn client_entity_batch(
        &self,
        l: LevelRef,
        min: (f64, f64, f64),
        max: (f64, f64, f64),
    ) -> Option<(u32, [u32; 64])> {
        self.note("import:ClientHost::client_entity_batch");
        assert_eq!(l, level());
        if (min, max) == ((-1.5, 2.0, 3.0), (4.0, 5.0, 6.0)) {
            Some((64, std::array::from_fn(|i| u32::MAX - i as u32)))
        } else {
            assert_eq!((min, max), ((0.0, 0.0, 0.0), (1.0, 1.0, 1.0)));
            let mut ids = [0; 64];
            ids[..3].copy_from_slice(&[7, 0, u32::MAX]);
            Some((3, ids))
        }
    }
}
impl PlayersClientHost for Case {
    fn local_selected_slot(&self) -> Option<u8> {
        self.note("import:ClientHost::local_selected_slot");
        Some(self.slot)
    }
    fn select_hotbar_slot(&mut self, slot: u8) -> Result<(), HotbarSlotError> {
        self.note("import:ClientHost::select_hotbar_slot");
        if slot == 8 {
            self.slot = slot;
            Ok(())
        } else {
            assert_eq!(slot, u8::MAX);
            Err(HotbarSlotError::OutOfRange { slot })
        }
    }
    fn send_spectator_teleport(&mut self, uuid: [u64; 2]) -> bool {
        self.note("import:ClientHost::send_spectator_teleport");
        assert!(uuid == [u64::MAX, 0x1234_5678_90ab_cdef] || uuid == [0, 0]);
        uuid != [0, 0]
    }
    fn send_use_item_on(&mut self, pos: [i32; 3], face: u8, offhand: bool) -> bool {
        self.note("import:ClientHost::send_use_item_on");
        assert!(
            (pos, face, offhand) == ([i32::MIN, -1, 70], 5, true)
                || (pos, face, offhand) == ([0, 1, 2], 0, false)
        );
        offhand
    }
}
impl ScreensClientHost for Case {
    fn screen_slot(&self, slot: usize) -> Option<[f32; 2]> {
        self.note("import:ClientHost::screen_slot");
        assert!(matches!(slot, 0 | usize::MAX));
        (slot != 0).then_some([19.5, -12.0])
    }
    fn preset_editor_dimensions(&self) -> Option<Compound> {
        self.note("import:ClientHost::preset_editor_dimensions");
        self.dimensions.lock().unwrap().clone()
    }
    fn set_preset_editor_dimensions(&self, dimensions: Compound) -> bool {
        self.note("import:ClientHost::set_preset_editor_dimensions");
        if dimensions.is_empty() {
            return false;
        }
        assert_eq!(
            dimensions,
            Compound::from([
                ("fixture:empty".into(), Tag::Compound(Compound::new())),
                (
                    "fixture:嵐".into(),
                    Tag::Compound(Compound::from([
                        ("count".into(), Tag::Long(i64::MIN + 1)),
                        ("name".into(), Tag::String("雪\0é".into())),
                    ]))
                ),
            ])
        );
        *self.dimensions.lock().unwrap() = Some(dimensions);
        true
    }
}
impl ReplayClientHost for Case {
    fn replay_markers(&self) -> Result<Vec<ReplayMarker>, ReplayEditError> {
        self.note("import:ClientHost::replay_markers");
        Ok(self.marks.clone())
    }
    fn replay_replace_markers(
        &mut self,
        mut markers: Vec<ReplayMarker>,
    ) -> Result<(), ReplayEditError> {
        self.note("import:ClientHost::replay_replace_markers");
        assert!(
            markers.is_empty()
                || markers
                    == [
                        ReplayMarker::new(9, "first"),
                        ReplayMarker::new(0, "雪"),
                        ReplayMarker::new(9, "last")
                    ]
        );
        markers.sort_by_key(|mark| mark.time_ms);
        self.marks = markers;
        Ok(())
    }
}
impl EffectsClientHost for Case {
    fn play_local_pcm(
        &self,
        sound: &SoundPlay,
        samples: &[i16],
        rate: u32,
        channels: u16,
        start: u32,
        after: u32,
    ) -> Option<SoundRef> {
        self.note("import:ClientHost::play_local_pcm");
        assert_eq!(sound, &SoundPlay::ui("fixture:codec"));
        assert_eq!((rate, after), (48_000, 0));
        if samples.is_empty() {
            assert_eq!((channels, start), (u16::MAX, 0));
        } else {
            assert_eq!(samples, [i16::MIN, 0, i16::MAX, -1]);
            assert_eq!((channels, start), (2, 1));
        }
        None
    }
}
impl DrawClientHost for Case {
    fn local_player_arm_skin(&self) -> Option<(&str, bool)> {
        self.note("import:ClientHost::local_player_arm_skin");
        Some(("fixture:skin", true))
    }
}
impl NetworkClientHost for Case {
    fn open_chat(&mut self, text: &str) -> Result<(), String> {
        self.note("import:ClientHost::open_chat");
        if self.chat.is_some() {
            assert_eq!(text, "again");
            Err("already open".into())
        } else {
            assert_eq!(text, "é雪");
            self.chat = Some(text.into());
            Ok(())
        }
    }
    fn chat_remove_tagged(&mut self, tag: &str) -> usize {
        self.note("import:ClientHost::chat_remove_tagged");
        assert_eq!(tag, "fixture:tag");
        2
    }
    fn open_udp_socket(&self) -> Result<Arc<dyn UdpDatagramSocket>, UdpRefusal> {
        self.note("import:ClientHost::open_udp_socket");
        Ok(Arc::new(Socket {
            calls: self.calls.clone(),
            state: Mutex::new((false, Vec::new())),
        }))
    }
}
impl ServerHost for Case {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
mod_api::impl_server_host_areas!(Case, except(config, mod_enchantments, displays));
impl BackendMut for Case {}
mod_api::impl_backend_mut_areas!(Case, except(displays, levels));
impl DisplaysServerHost for Case {
    fn display(&self, e: EntityRef) -> Option<DisplayRef> {
        self.note("import:ServerHost::display");
        assert_eq!(e, entity());
        Some(DisplayRef::new(e))
    }
}
impl DisplaysBackendMut for Case {
    fn display_set_text_opacity(&mut self, display: DisplayRef, opacity: i8) -> bool {
        self.note("import:BackendMut::display_set_text_opacity");
        assert_eq!(display.entity(), entity());
        assert!(matches!(opacity, i8::MIN | i8::MAX));
        self.opacity = opacity;
        true
    }
}
impl LevelsBackendMut for Case {
    fn level_set_clock_time(&mut self, l: LevelRef, time: i64) -> bool {
        self.note("import:BackendMut::level_set_clock_time");
        assert_eq!((l, time), (level(), i64::MIN + 2));
        self.clock = time;
        true
    }
}
impl ConfigServerHost for Case {
    fn tick_stats(&self) -> (f32, f64) {
        self.note("import:ServerHost::tick_stats");
        (18.5, 55.125)
    }
    fn tick_times(&self) -> Vec<u64> {
        self.note("import:ServerHost::tick_times");
        vec![0, 123, u64::MAX]
    }
}
impl ModEnchantmentsServerHost for Case {
    fn enchantment_level_for(
        &self,
        owner: EntityRef,
        slot: Option<&str>,
        stack: &ItemStack,
        target: Option<&Identifier>,
        enchantments: &mut ItemEnchantments,
    ) {
        self.note("import:ServerHost::enchantment_level_for");
        assert_eq!(owner, entity());
        assert_eq!(
            stack.item(),
            mod_api::__private::item_key("minecraft:stick").unwrap()
        );
        assert_eq!(stack.count(), 3);
        let first = Identifier::parse("fixture:first").unwrap();
        let next = Identifier::parse("fixture:next").unwrap();
        match slot {
            Some("ring") => {
                assert_eq!(target, Some(&next));
                assert_eq!(enchantments.level(&first), 2);
                assert_eq!(enchantments.len(), 1);
                enchantments.set(first, 0);
                enchantments.set(next, 7);
            }
            None => {
                assert_eq!(target, None);
                assert_eq!(enchantments.level(&next), 7);
                assert_eq!(enchantments.len(), 1);
            }
            _ => panic!("unexpected mod slot"),
        }
    }
}
struct Socket {
    calls: Calls,
    state: Mutex<(bool, Vec<UdpDatagram>)>,
}
impl Socket {
    fn note(&self, method: &'static str) {
        self.calls.lock().unwrap().push(method);
    }
}
impl UdpDatagramSocket for Socket {
    fn local_addr(&self) -> String {
        self.note("held:UdpDatagramSocket::local_addr");
        if self.state.lock().unwrap().0 {
            String::new()
        } else {
            "127.0.0.1:1".into()
        }
    }
    fn send_to(&self, destination: &str, bytes: &[u8]) -> Result<u32, UdpSendError> {
        self.note("held:UdpDatagramSocket::send_to");
        let mut state = self.state.lock().unwrap();
        if state.0 {
            assert_eq!((destination, bytes), ("fixture:123", &[1u8][..]));
            return Err(UdpSendError::Closed);
        }
        if destination == "bad" {
            assert!(bytes.is_empty());
            return Err(UdpSendError::BadDestination);
        }
        assert_eq!((destination, bytes), ("fixture:123", &[0u8, 128, 255][..]));
        state
            .1
            .push(UdpDatagram::new(destination.into(), bytes.to_vec()));
        Ok(3)
    }
    fn poll(&self) -> Vec<UdpDatagram> {
        self.note("held:UdpDatagramSocket::poll");
        std::mem::take(&mut self.state.lock().unwrap().1)
    }
    fn is_closed(&self) -> bool {
        self.note("held:UdpDatagramSocket::is_closed");
        self.state.lock().unwrap().0
    }
    fn close(&self) {
        self.note("held:UdpDatagramSocket::close");
        self.state.lock().unwrap().0 = true;
    }
}
impl Drop for Socket {
    fn drop(&mut self) {
        let closed = self.state.get_mut().unwrap().0;
        self.note(if closed {
            "cleanup:socket"
        } else {
            "cleanup:open-socket"
        });
    }
}

fn new_case(clipboard_allowed: bool) -> Case {
    Case {
        calls: Arc::default(),
        settings: Mutex::default(),
        clipboard_allowed,
        clipboard: Mutex::new("before".into()),
        cursor: Cell::new([1.5, -3.125]),
        claims: Vec::new(),
        hud: HudMode::NoHud,
        pinned: false,
        rotation: [0.0; 2],
        slot: 0,
        chat: None,
        dimensions: Mutex::default(),
        marks: Vec::new(),
        opacity: -1,
        clock: 0,
    }
}
fn trace(hooks: &dyn Hooks) -> (Vec<&'static str>, FileCalls) {
    let mut case = new_case(false);
    assert!(FILE_CALLS.lock().unwrap().is_empty());
    assert!(CONFIG.1.lock().unwrap().is_none());
    assert!(DATA.1.lock().unwrap().is_none());
    hooks.client_tick_post(&mut case, &mut ClientTickPostEvent {});
    assert_eq!(
        case.settings.into_inner().unwrap().as_deref(),
        Some("雪\0é")
    );
    assert_eq!(case.cursor.get(), [-40.5, 0.25]);
    assert!(case.claims.is_empty());
    assert!(matches!(case.hud, HudMode::AllHidden));
    assert!(!case.pinned);
    assert_eq!(case.rotation, [-12.5, 80.25]);
    assert_eq!(case.slot, 8);
    assert_eq!(case.chat.as_deref(), Some("é雪"));
    assert!(case.dimensions.into_inner().unwrap().is_some());
    assert!(case.marks.is_empty());
    let calls = case.calls.lock().unwrap().clone();
    assert_eq!(
        calls
            .iter()
            .filter(|&&call| call == "cleanup:socket")
            .count(),
        1
    );
    assert!(CONFIG.1.lock().unwrap().is_none());
    assert!(DATA.1.lock().unwrap().is_none());
    let files = std::mem::take(&mut *FILE_CALLS.lock().unwrap());
    (calls, files)
}
fn clipboard_trace(hooks: &dyn Hooks, allowed: bool) -> Vec<&'static str> {
    let mut case = new_case(allowed);
    hooks.client_tick_pre(&mut case, &mut ClientTickPreEvent {});
    assert_eq!(
        case.clipboard.into_inner().unwrap(),
        if allowed { "after" } else { "before" }
    );
    let calls = case.calls.lock().unwrap().clone();
    if allowed {
        assert_eq!(
            calls,
            [
                "import:Host::setting",
                "import:ClientHost::clipboard_text",
                "import:ClientHost::set_clipboard_text",
                "import:ClientHost::clipboard_text"
            ]
        );
    } else {
        assert_eq!(calls, ["import:Host::setting"]);
    }
    calls
}
fn server_trace(hooks: &dyn Hooks) -> Vec<&'static str> {
    let mut case = new_case(false);
    hooks.player_save_to_file(
        &mut case,
        &mut PlayerSaveToFileEvent {
            player: 1,
            name: "Alex",
            directory: std::path::Path::new("fixture/playerdata"),
        },
    );
    let calls = case.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            "import:Host::entity",
            "import:Host::item_key",
            "import:ServerHost::enchantment_level_for",
            "import:ServerHost::enchantment_level_for",
            "import:ServerHost::display",
            "import:Backend::display_text_opacity",
            "import:BackendMut::display_set_text_opacity",
            "import:Backend::display_text_opacity",
            "import:BackendMut::display_set_text_opacity",
            "import:Backend::display_text_opacity",
            "import:Host::level",
            "import:Backend::level_clock_time",
            "import:BackendMut::level_set_clock_time",
            "import:Backend::level_clock_time",
            "import:ServerHost::tick_stats",
            "import:ServerHost::tick_times"
        ]
    );
    assert_eq!(case.opacity, i8::MAX);
    assert_eq!(case.clock, i64::MIN + 2);
    calls
}
struct HitFrame {
    calls: Vec<&'static str>,
    reads: Cell<u32>,
    sides: Cell<u32>,
    available: bool,
    writable: bool,
    writes: Vec<[f64; 3]>,
}
impl LevelHost for HitFrame {}
impl LevelRandomHost for HitFrame {
    fn hit_host(&self) -> Option<&dyn HitHost> {
        self.reads.set(self.reads.get() + 1);
        self.available.then_some(self)
    }
    fn hit_host_mut(&mut self) -> Option<&mut dyn HitHost> {
        self.calls.push("import:LevelRandomHost::hit_host_mut");
        (self.available && self.writable).then_some(self)
    }
    fn is_client_side(&self) -> bool {
        self.sides.set(self.sides.get() + 1);
        false
    }
}
impl HitHost for HitFrame {
    fn entity_push(&mut self, entity: EntityRef, delta: [f64; 3]) -> bool {
        self.calls.push("import:HitHost::entity_push");
        assert_eq!(entity.id(), 42);
        if delta.iter().all(|v| v.is_finite()) {
            assert_eq!(delta, [1.0, -2.0, 3.0]);
            self.writes.push(delta);
            true
        } else {
            assert_eq!(delta, [0.0, f64::INFINITY, 0.0]);
            false
        }
    }
}
fn hit_trace(hooks: &dyn Hooks) -> Vec<&'static str> {
    let mut observed = Vec::new();
    for (available, writable, entity) in [(false, false, 1), (true, false, 2), (true, true, 3)] {
        let mut host = HitFrame {
            calls: vec![],
            reads: Cell::new(0),
            sides: Cell::new(0),
            available,
            writable,
            writes: vec![],
        };
        let source = HurtSource {
            damage_type: "minecraft:fall",
            causing: 0,
            direct: 0,
            position: None,
        };
        let victim = Victim {
            position: [1.25, -2.5, 3.0],
            view: [0.0, 1.0, 0.0],
        };
        let mut container = DamageContainer::new(8.0);
        let mut event = LivingIncomingDamageEvent {
            entity,
            kind: "fixture:dummy",
            source: &source,
            victim: &victim,
            weapon: None,
            container: &mut container,
            cancelled: false,
        };
        let flow = hooks.living_incoming_damage(&mut host, &mut event);
        assert_eq!(matches!(flow, Flow::Cancel), writable);
        assert_eq!(container.new_damage(), if writable { 2.5 } else { 8.0 });
        assert_eq!(
            host.writes,
            if writable {
                vec![[1.0, -2.0, 3.0]]
            } else {
                vec![]
            }
        );
        // The ABI re-resolves a frame reference before a call through it; it
        // need not borrow a stable Rust reference like the pinned route does.
        // Compare the externally observable writes/order, not the number of
        // reborrows of the same frame.
        assert!(host.reads.get() >= 1);
        assert_eq!(host.sides.get(), u32::from(available));
        assert!(host.calls.contains(&"import:LevelRandomHost::hit_host_mut"));
        observed.push("import:LevelRandomHost::hit_host_mut");
        observed.extend(
            host.calls
                .into_iter()
                .filter(|c| *c != "import:LevelRandomHost::hit_host_mut"),
        );
    }
    // The guest's explicit assertions distinguish both available and unavailable read frames.
    observed.push("import:LevelRandomHost::hit_host");
    observed.push("export:Hooks::living_incoming_damage");
    observed
}
#[derive(Default)]
struct DrawFrame {
    calls: Vec<&'static str>,
}
impl BlockEntityDrawContext for DrawFrame {
    fn cube(
        &mut self,
        from: [f32; 3],
        to: [f32; 3],
        faces: [Option<CubeFace<'_>>; 6],
        tint: u32,
    ) -> bool {
        self.calls.push("import:BlockEntityDrawContext::cube");
        if faces.iter().all(Option::is_none) {
            assert_eq!((from, to, tint), ([0.0; 3], [1.0; 3], 0));
            return false;
        }
        assert_eq!(
            (from, to, tint),
            ([-1.0, 2.0, 3.0], [8.0, 14.0, 16.0], 0xcc_bb_aa)
        );
        assert_eq!(faces[0].unwrap().sprite, "fixture:雪");
        assert_eq!(faces[0].unwrap().uv, None);
        assert_eq!(faces[2].unwrap().sprite, "fixture:side");
        assert_eq!(faces[2].unwrap().uv, Some([1.0, 2.0, 9.0, 12.0]));
        assert!([1, 3, 4, 5].into_iter().all(|i| faces[i].is_none()));
        true
    }
    fn block(&mut self, block: BlockKey, properties: &[(&str, &str)]) -> bool {
        self.calls.push("import:BlockEntityDrawContext::block");
        assert_eq!(
            block,
            mod_api::__private::block_key("fixture:lamp").unwrap()
        );
        if properties.is_empty() {
            return false;
        }
        assert_eq!(properties, [("lit", "true"), ("snowy", "false")]);
        true
    }
}
fn draw_trace(hooks: &dyn Hooks) -> Vec<&'static str> {
    let host = new_case(false);
    let mut render = HandRender {
        player: u128::MAX - 11,
        player_entity_id: 42,
        hand: Hand::Main,
        stack: None,
        partial: 0.25,
        interpolated_pitch: -7.5,
        swing: 0.5,
        equip: 0.0,
        packed_light: 3,
        translation: [0.0; 3],
        rotation: [0.0; 3],
        scale: 1.0,
    };
    let mut draw = DrawFrame::default();
    let mut event = RenderHandEvent {
        render: &mut render,
        draw: &mut draw,
        cancelled: false,
    };
    let flow = hooks.render_hand(&host, &mut event);
    assert!(matches!(flow, Flow::Cancel));
    assert_eq!((render.translation, render.scale), ([1.0, -2.0, 3.5], 0.75));
    assert_eq!(
        draw.calls,
        [
            "import:BlockEntityDrawContext::cube",
            "import:BlockEntityDrawContext::cube",
            "import:BlockEntityDrawContext::block",
            "import:BlockEntityDrawContext::block"
        ]
    );
    draw.calls.push("export:Hooks::render_hand");
    draw.calls
}

// Independently checked claims, not an automatic credit for every signature shape.
// New catalog shapes must get a new assertion and an explicit claim here (or another
// fixture), even if their method was already covered.
const SHAPE_CLAIMS: &[(&str, &str)] = &[
    ("import:Host::instance_dir", "import:return:path"),
    ("import:ClientHost::millis", "import:arg:fixed-empty"),
    ("import:ClientHost::set_pointer", "import:arg:fixed-buffer"),
    (
        "import:ClientHost::set_pointer",
        "import:arg:primitive-array",
    ),
    ("import:Host::set_setting", "import:arg:direct-utf8"),
    (
        "import:ServerHost::enchantment_level_for",
        "import:arg:owned-writeback",
    ),
    ("import:ClientHost::set_pointer", "import:arg:array"),
    (
        "import:BlockEntityDrawContext::cube",
        "import:arg:borrowed-record",
    ),
    (
        "import:ClientHost::set_preset_editor_dimensions",
        r#"import:arg:list:Map("std::collections::BTreeMap")"#,
    ),
    ("import:ClientHost::play_local_pcm", "import:arg:list:Slice"),
    (
        "import:ClientHost::replay_replace_markers",
        "import:arg:list:Vec",
    ),
    (
        "import:ServerHost::enchantment_level_for",
        "import:arg:mut-ref",
    ),
    ("import:ClientHost::set_hud_mode", "import:arg:named-wire"),
    (
        "import:ServerHost::enchantment_level_for",
        "import:arg:option",
    ),
    (
        "import:ServerHost::enchantment_level_for",
        "import:arg:optional-borrow",
    ),
    (
        "import:ClientHost::set_experience_bar_pinned",
        "import:arg:primitive:bool",
    ),
    ("import:ClientHost::set_pointer", "import:arg:primitive:f32"),
    ("import:ClientHost::project", "import:arg:primitive:f64"),
    (
        "import:ClientHost::play_local_pcm",
        "import:arg:primitive:i16",
    ),
    (
        "import:ClientHost::map_revision",
        "import:arg:primitive:i32",
    ),
    (
        "import:BackendMut::level_set_clock_time",
        "import:arg:primitive:i64",
    ),
    (
        "import:BackendMut::display_set_text_opacity",
        "import:arg:primitive:i8",
    ),
    (
        "import:ClientHost::play_local_pcm",
        "import:arg:primitive:u16",
    ),
    ("import:Host::entity", "import:arg:primitive:u32"),
    (
        "import:ClientHost::send_spectator_teleport",
        "import:arg:primitive:u64",
    ),
    (
        "import:ClientHost::select_hotbar_slot",
        "import:arg:primitive:u8",
    ),
    (
        "import:ClientHost::screen_slot",
        "import:arg:primitive:usize",
    ),
    ("import:ServerHost::enchantment_level_for", "import:arg:ref"),
    (
        "import:BlockEntityDrawContext::block",
        "import:arg:slice-with-borrowed-elements",
    ),
    (
        "import:Backend::block_metadata_visit_properties",
        "import:arg:str-pair-visitor",
    ),
    ("import:Host::setting", "import:arg:string:Borrowed"),
    ("import:ClientHost::claim_items", "import:arg:string:Owned"),
    ("import:ClientHost::client_entity_batch", "import:arg:tuple"),
    ("import:Host::player", "import:arg:wide:u128"),
    (
        "import:ServerHost::enchantment_level_for",
        "import:arg:writeback",
    ),
    ("import:ConfigFiles::write", "import:file-root"),
    (
        "held:UdpDatagramSocket::send_to",
        "import:held-handler-call",
    ),
    ("import:Host::config_files", "import:local-frame-accessor"),
    ("import:ClientHost::clipboard_text", "import:permission"),
    ("import:ClientHost::cursor", "import:return:array"),
    (
        "import:ClientHost::client_entity_batch",
        "import:return:counted-ids",
    ),
    (
        "import:LevelRandomHost::hit_host_mut",
        "import:return:frame-mut",
    ),
    (
        "import:LevelRandomHost::hit_host",
        "import:return:frame-ref",
    ),
    (
        "import:ClientHost::open_udp_socket",
        "import:return:handler-arc",
    ),
    (
        "import:ClientHost::open_udp_socket",
        "import:return:handler-shared",
    ),
    (
        "import:ClientHost::preset_editor_dimensions",
        r#"import:return:list:Map("std::collections::BTreeMap")"#,
    ),
    ("import:Host::known_recipes", "import:return:list:Shared"),
    ("import:Host::resource_stack", "import:return:list:Vec"),
    ("import:ClientHost::hud_mode", "import:return:named-wire"),
    ("import:Host::protocol_name", "import:return:option"),
    (
        "import:Host::protocol_name",
        "import:return:optional-borrow",
    ),
    (
        "import:LevelRandomHost::hit_host",
        "import:return:optional-frame-accessor",
    ),
    (
        "import:ClientHost::set_pointer",
        "import:return:primitive:bool",
    ),
    ("import:ClientHost::cursor", "import:return:primitive:f32"),
    (
        "import:ServerHost::tick_stats",
        "import:return:primitive:f64",
    ),
    (
        "import:Backend::chunk_heightmap",
        "import:return:primitive:i16",
    ),
    (
        "import:ClientHost::client_surface_heights",
        "import:return:primitive:i32",
    ),
    (
        "import:Backend::level_game_time",
        "import:return:primitive:i64",
    ),
    (
        "import:Backend::display_text_opacity",
        "import:return:primitive:i8",
    ),
    (
        "import:ClientHost::client_entity_batch",
        "import:return:primitive:u32",
    ),
    ("import:ClientHost::millis", "import:return:primitive:u64"),
    (
        "import:ClientHost::local_selected_slot",
        "import:return:primitive:u8",
    ),
    (
        "import:ClientHost::chat_remove_tagged",
        "import:return:primitive:usize",
    ),
    ("import:ClientHost::open_chat", "import:return:result"),
    (
        "import:ClientHost::local_player_arm_skin",
        "import:return:string:Borrowed",
    ),
    ("import:Host::setting", "import:return:string:Owned"),
    ("import:Host::game_version", "import:return:string:Static"),
    ("import:ServerHost::tick_stats", "import:return:tuple"),
    ("import:ClientHost::set_hud_mode", "import:return:unit"),
    ("import:Backend::level_world_uid", "import:return:wide:u128"),
    ("export:Hooks::render_hand", "export:arg:frame-ref"),
    ("export:Hooks::render_hand", "export:arg:frame-mut"),
    ("export:Hooks::render_hand", "export:arg:mut-ref"),
    ("export:Hooks::render_hand", "export:arg:borrowed-record"),
    ("export:Hooks::render_hand", "export:arg:primitive:f32"),
    ("export:Hooks::render_hand", "export:arg:wide:u128"),
    ("export:Hooks::render_hand", "export:arg:array"),
    ("export:Hooks::render_hand", "export:return:named-wire"),
    (
        "export:Hooks::living_incoming_damage",
        "export:arg:primitive:f64",
    ),
    (
        "export:Hooks::living_incoming_damage",
        "export:arg:primitive:i32",
    ),
    (
        "export:Hooks::living_incoming_damage",
        "export:arg:string:Borrowed",
    ),
    ("export:Hooks::living_incoming_damage", "export:arg:ref"),
];

pub(super) fn compare(
    reference: &dyn Hooks,
    generated: &Module,
) -> Vec<(&'static str, &'static str)> {
    mod_api::__private::resolve_block_keys(["fixture:lamp"], |_| {
        let states = [
            std::collections::BTreeMap::from([
                ("lit".into(), "false".into()),
                ("snowy".into(), "false".into()),
            ]),
            std::collections::BTreeMap::from([
                ("lit".into(), "true".into()),
                ("snowy".into(), "false".into()),
            ]),
        ];
        horizon_mod_runtime::block_definitions::BlockDefinition::new(&[&states[0], &states[1]], 0)
            .map_err(|err| format!("{err:?}"))
    })
    .unwrap();
    let expected = trace(reference);
    let actual = trace(generated);
    assert!(
        !generated.is_stopped(),
        "fixture guest stopped during host import comparisons"
    );
    assert_eq!(
        expected, actual,
        "host calls, order and resource release differed"
    );
    assert_eq!(
        clipboard_trace(reference, false),
        clipboard_trace(generated, false)
    );
    assert!(!generated.is_stopped(), "permission refusal stopped guest");
    generated.allow_clipboard();
    let clipboard = clipboard_trace(generated, true);
    assert_eq!(clipboard_trace(reference, true), clipboard);
    assert!(!generated.is_stopped(), "permission grant stopped guest");
    mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();
    let server = server_trace(generated);
    assert_eq!(server_trace(reference), server);
    assert!(!generated.is_stopped(), "server import guest stopped");
    let mut keys: Vec<_> = actual
        .0
        .into_iter()
        .filter(|key| !key.starts_with("cleanup:"))
        .collect();
    keys.extend(actual.1.into_iter().map(|(_, method)| method));
    keys.extend(["import:Host::config_files", "import:Host::data_files"]);
    keys.extend(clipboard);
    keys.extend(server);
    let hits = hit_trace(reference);
    assert_eq!(hits, hit_trace(generated));
    assert!(!generated.is_stopped(), "hit frame fixture guest stopped");
    let draws = draw_trace(reference);
    assert_eq!(draws, draw_trace(generated));
    assert!(!generated.is_stopped(), "draw frame fixture guest stopped");
    keys.extend(hits);
    keys.extend(draws);
    keys.sort_unstable();
    keys.dedup();
    for &(method, shape) in SHAPE_CLAIMS {
        assert!(
            keys.contains(&method),
            "fixture never executed {method} for {shape}"
        );
    }
    SHAPE_CLAIMS.to_vec()
}

struct ConfigFeatureFrame {
    entry: DatapackEntry,
    reads: Cell<u32>,
    writes: Vec<[i32; 3]>,
}
impl FeatureContext for ConfigFeatureFrame {
    fn metadata(&self) -> &dyn BlockMetadata {
        unreachable!()
    }
    fn config(&self) -> &DatapackEntry {
        self.reads.set(self.reads.get() + 1);
        &self.entry
    }
    fn random(&mut self) -> &mut dyn feature::RandomSource {
        unreachable!()
    }
    fn min_y(&mut self) -> Option<i32> {
        unreachable!()
    }
    fn max_y(&mut self) -> Option<i32> {
        unreachable!()
    }
    fn seed(&mut self) -> Option<i64> {
        unreachable!()
    }
    fn dimension(&mut self) -> Option<&str> {
        unreachable!()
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
        unreachable!()
    }
    fn block_in_tag(&mut self, _: [i32; 3], _: TagKey) -> Option<bool> {
        unreachable!()
    }
    fn biome(&mut self, _: [i32; 3]) -> Option<BiomeKey> {
        unreachable!()
    }
    fn ensure_can_write(&mut self, pos: [i32; 3]) -> bool {
        assert_eq!(pos, [-9, 61, 17]);
        self.writes.push(pos);
        true
    }
    fn set_block(&mut self, _: [i32; 3], _: BlockState, _: BlockUpdateFlags) -> bool {
        unreachable!()
    }
    fn height(&mut self, _: HeightmapType, _: i32, _: i32) -> Option<i32> {
        unreachable!()
    }
    fn block_entity(&mut self, _: [i32; 3], _: Compound) -> bool {
        unreachable!()
    }
}
struct StructureFrame {
    config: Arc<Tag>,
    reads: Cell<u32>,
}
impl GenerationContext for StructureFrame {
    fn metadata(&self) -> &dyn BlockMetadata {
        unreachable!()
    }
    fn chunk(&self) -> ChunkPos {
        ChunkPos::new(-4, 9)
    }
    fn seed(&self) -> i64 {
        i64::MIN + 3
    }
    fn sea_level(&self) -> i32 {
        unreachable!()
    }
    fn min_y(&self) -> i32 {
        unreachable!()
    }
    fn max_y(&self) -> i32 {
        unreachable!()
    }
    fn random(&mut self) -> &mut dyn StructureRandom {
        unreachable!()
    }
    fn base_height(&mut self, _: i32, _: i32, _: HeightmapType) -> i32 {
        unreachable!()
    }
    fn base_columns(&mut self, _: i32, _: i32, _: &[HeightmapType]) -> Vec<Vec<bool>> {
        unreachable!()
    }
    fn noise_column(&mut self, _: i32, _: i32) -> NoiseColumn {
        unreachable!()
    }
    fn noise_biome(&mut self, _: [i32; 3]) -> BiomeId {
        unreachable!()
    }
    fn column_has_valid_biome(&mut self, _: i32, _: i32, _: i32, _: i32) -> bool {
        unreachable!()
    }
    fn config(&self) -> Arc<Tag> {
        self.reads.set(self.reads.get() + 1);
        self.config.clone()
    }
}
struct BiomeFrame {
    available: bool,
    first: Arc<str>,
    second: Arc<str>,
    queries: Vec<[i32; 3]>,
}
impl StructurePlacementBiomes for BiomeFrame {
    fn noise_biome(&mut self, quart: [i32; 3]) -> Option<Arc<str>> {
        self.queries.push(quart);
        match quart {
            [-2, 0, 3] => self.available.then(|| self.first.clone()),
            [3, 4, 5] => None,
            [6, -7, 8] => self.available.then(|| self.second.clone()),
            _ => panic!("unexpected biome query {quart:?}"),
        }
    }
}

/// Invoked separately inside each fresh registration scope. The exact Rust and ABI
/// routes both call the real registered workers, not a handwritten wire encoder.
struct ContainerHost {
    version: &'static str,
    reads: Cell<u32>,
}
impl Host for ContainerHost {}
mod_api::impl_host_areas!(ContainerHost, except(config));
impl ConfigHost for ContainerHost {
    fn game_version(&self) -> &'static str {
        self.reads.set(self.reads.get() + 1);
        self.version
    }
}
pub(super) fn registered_worldgen_trace() -> Vec<String> {
    let features = mod_api::__private::feature_type_declarations();
    let feature = features
        .iter()
        .find(|f| f.id == "shape_probe:shape_config_feature")
        .unwrap();
    assert_eq!(
        feature.config.as_ref(),
        &[DatapackField::required(
            "name",
            DatapackFieldKind::Text { max_len: 64 }
        )]
    );
    let mut result = Vec::new();
    for (version, expected) in [("fixture:container", Some(17)), ("fixture:missing", None)] {
        let host = ContainerHost {
            version,
            reads: Cell::new(0),
        };
        let actual =
            mod_api::__private::parts_installation::item_container_slots(&host, "minecraft:stick");
        assert_eq!(actual, expected);
        assert_eq!(host.reads.get(), 1);
        result.push(format!("container:{actual:?}"));
    }
    for (value, expected) in [("雪\0é", true), ("拒绝", false)] {
        let mut frame = ConfigFeatureFrame {
            entry: DatapackEntry {
                values: vec![("name".into(), DatapackValue::Text(value.into()))],
            },
            reads: Cell::new(0),
            writes: vec![],
        };
        let actual = feature
            .feature_type
            .place(&mut frame, [-9, 61, 17])
            .unwrap();
        assert_eq!(actual, expected);
        assert!(frame.reads.get() >= 1);
        assert_eq!(
            frame.writes,
            if expected { vec![[-9, 61, 17]] } else { vec![] }
        );
        result.push(format!("feature:{actual}:{:?}", frame.writes));
    }

    let structures = mod_api::__private::structure_type_declarations();
    let (_, structure) = structures
        .iter()
        .find(|(id, _)| id == "shape_probe:shape_config_structure")
        .unwrap();
    for (config, expected) in [
        (
            Tag::Compound(Compound::from([
                ("label".into(), Tag::String("雪\0é".into())),
                ("values".into(), Tag::LongArray(vec![i64::MIN, 0, i64::MAX])),
            ])),
            true,
        ),
        (Tag::Int(0), false),
    ] {
        let mut frame = StructureFrame {
            config: Arc::new(config),
            reads: Cell::new(0),
        };
        let found = structure.find_generation_point(&mut frame);
        assert_eq!(found.is_some(), expected);
        assert!(frame.reads.get() >= 1);
        assert_eq!(Arc::strong_count(&frame.config), 1);
        if let Some(found) = found {
            assert_eq!(found.position, [-61, 63, 149]);
            assert_eq!(found.pieces.len(), 1);
            assert_eq!(
                found.pieces[0].bounding_box(),
                BoundingBox::new([-61, 63, 149], [-60, 65, 152])
            );
            let mut saved = Compound::new();
            found.pieces[0].add_additional_save_data(&mut saved);
            assert_eq!(
                saved,
                Compound::from([("fixture_pos".into(), Tag::IntArray(vec![-61, 63, 149]))])
            );
            result.push(format!("structure:{saved:?}"));
        } else {
            result.push("structure:none".into());
        }
    }

    let (id, placement) = mod_api::__private::structure_placement_type_declarations()
        .find(|(_, declaration)| declaration.id.as_ref() == "shape_probe:shape_config_placement")
        .unwrap();
    assert_eq!(id, placement.id.as_ref());
    assert_eq!(
        placement.config.as_ref(),
        &[DatapackField::required(
            "count",
            DatapackFieldKind::Int { min: 0, max: 10 }
        )]
    );
    let entry = DatapackEntry {
        values: vec![("count".into(), DatapackValue::Int(2))],
    };
    let set = StructurePlacementSet::new("shape_probe:fixture_set", i64::MIN + 4, -9, &entry);
    for available in [true, false] {
        let mut frame = BiomeFrame {
            available,
            first: Arc::from("fixture:雪"),
            second: Arc::from("fixture:é"),
            queries: vec![],
        };
        let found = placement.placement_type.chunks(&set, &mut frame);
        assert_eq!(
            found,
            available.then(|| vec![ChunkPos::new(-2, 3), ChunkPos::new(6, 8)])
        );
        assert_eq!(frame.queries, [[-2, 0, 3], [3, 4, 5], [6, -7, 8]]);
        assert_eq!(Arc::strong_count(&frame.first), 1);
        assert_eq!(Arc::strong_count(&frame.second), 1);
        result.push(format!("placement:{found:?}"));
    }
    result
}

pub(super) fn registered_worldgen_claims() -> &'static [(&'static str, &'static str)] {
    &[
        ("import:FeatureContext::config", "import:return:ref"),
        ("import:GenerationContext::config", "import:return:arc"),
        (
            "import:StructurePlacementBiomes::noise_biome",
            "import:return:string:Shared",
        ),
        (
            "import:Registrar::add_feature_type",
            "import:arg:handler-arc",
        ),
        (
            "import:Registrar::add_feature_type",
            "import:arg:handler-shared",
        ),
        ("export:FeatureType::place", "export:return:result"),
        ("export:FeatureType::place", "export:return:primitive:bool"),
        (
            "export:StructurePlacementType::chunks",
            "export:arg:borrowed-record",
        ),
        (
            "export:StructurePlacementType::chunks",
            "export:return:list:Vec",
        ),
        (
            "export:StructurePlacementType::chunks",
            "export:return:option",
        ),
        (
            "export:StructureType::find_generation_point",
            "export:return:option",
        ),
    ]
}
