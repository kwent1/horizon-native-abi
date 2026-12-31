//! Identical source for the direct Rust and separately compiled ABI probes.
//! Every hook changes or reports observable values instead of only recording that it ran.
use mod_api::*;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

#[path = "shape_import_probe.rs"]
mod shape_import_probe;
#[path = "shape_part_probe.rs"]
mod shape_part_probe;
#[path = "shape_special_probe.rs"]
mod shape_special_probe;

#[derive(Default)]
struct Probe {
    files_seen: AtomicU32,
    special: shape_special_probe::TicketProbe,
    feature_bits: AtomicU32,
    prepare_drops: Arc<AtomicU32>,
    listener_drops: Arc<AtomicU32>,
    applied: Arc<AtomicU32>,
}
struct Files {
    prepare_drops: Arc<AtomicU32>,
    listener_drops: Arc<AtomicU32>,
    applied: Arc<AtomicU32>,
}
struct Prepared {
    drops: Arc<AtomicU32>,
    applied: Arc<AtomicU32>,
    value: u32,
}
impl Drop for Files {
    fn drop(&mut self) {
        self.listener_drops.fetch_add(1, Ordering::Relaxed);
    }
}
impl Drop for Prepared {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::Relaxed);
    }
}
impl ReloadApply for Prepared {
    fn apply(&self) {
        self.applied.fetch_add(self.value, Ordering::Relaxed);
    }
}
impl ClientReloadListener for Files {
    fn prepare(
        &self,
        context: &ClientReloadContext,
    ) -> Result<Box<dyn ReloadApply>, ReloadResourceError> {
        let id = Identifier::parse("shape_probe:fixture").unwrap();
        match context.read(&id) {
            Some([value]) => Ok(Box::new(Prepared {
                drops: self.prepare_drops.clone(),
                applied: self.applied.clone(),
                value: u32::from(*value),
            })),
            _ => Err((id, "expected one byte".to_owned()).into()),
        }
    }
}

#[mod_api::horizon_mod]
impl Hooks for Probe {
    fn living_incoming_damage(
        &self,
        level: &mut dyn LevelRandomHost,
        event: &mut LivingIncomingDamageEvent<'_>,
    ) -> Flow {
        shape_import_probe::hit(level, event)
    }

    fn render_hand(&self, host: &dyn ClientHost, event: &mut RenderHandEvent<'_, '_>) -> Flow {
        shape_import_probe::draw(host, event)
    }

    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        shape_part_probe::register(r);
        shape_import_probe::register(r);
        self.special.register(r);
        shape_special_probe::register(r);
    }

    fn validate_tickets(&self, host: &mut dyn ServerHost, event: &mut ValidateTicketsEvent<'_>) {
        self.special.validate(host, event);
    }

    fn register_render_pipelines(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        shape_special_probe::pipelines(event);
    }

    fn apply_effect_tick(&self, _: &dyn Host, event: &mut ApplyEffectTickEvent<'_>) {
        assert_eq!(event.dimension, "fixture:world");
        assert_eq!(event.entity, Some(-17));
        assert_eq!(event.amplifier, 2);
        assert_eq!((event.health, event.max_health), (3.25, 20.0));
        event.heal(2.5);
        event.set_delta_movement([0.0, -0.5, 0.25]);
        event.stop_navigation();
        event.set_target(Some(event.holder));
        event.keep = false;
    }

    fn item_tooltip(&self, _: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
        assert_eq!((event.player, event.player_entity_id), (u128::MAX, -4));
        assert_eq!(event.stack.count(), 3);
        assert!(event.advanced);
        assert!(!event.creative);
        let mask = u32::from(event.display.name_visible(false))
            | (u32::from(event.display.name_visible(true)) << 1)
            | (u32::from(event.display.shows("minecraft:banner_patterns")) << 2)
            | (u32::from(event.display.shows("fixture:hidden")) << 3);
        event.lines.push((Text::literal("projection"), mask));
    }

    fn item_stacked_on_other(
        &self,
        context: &dyn LoopContext,
        event: &mut ItemStackedOnOtherEvent<'_, '_>,
    ) -> Flow {
        assert_eq!(context.side(), LoopSide::Server);
        let stack = event.event.carried.get().cloned();
        assert_eq!(stack.as_ref().unwrap().count(), 3);
        assert_eq!(event.event.player, Some(u128::MAX));
        assert_eq!(
            (
                event.event.slot,
                event.event.container,
                event.event.container_slot
            ),
            (13, 5, 2)
        );
        assert!(event.event.clicked.may_place(stack.as_ref().unwrap()));
        event.event.clicked.set(stack);
        event.event.carried.set(None);
        event.event.cancellation_result = true;
        Flow::Continue
    }

    fn ingredient_test(&self, context: &dyn LoopContext, event: &mut IngredientTestEvent<'_>) {
        assert_eq!(context.side(), LoopSide::Server);
        assert_eq!(event.kind, "fixture:ingredient");
        assert_eq!(event.stack.count(), 3);
        event.accept = event.data.get(&"name".into()) == Some(&Tag::String("雪".into()))
            && event.data.get(&"count".into()) == Some(&Tag::Int(-19));
    }

    fn screen_char_typed_pre(
        &self,
        _: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        assert_eq!(event.screen.id, "inventory");
        assert_eq!(event.modifiers, u32::MAX - 1);
        if let Some(field) = event.field.as_mut() {
            assert_eq!((field.cursor, field.highlight), (1, 0));
            field.value.push(event.c);
            field.cursor += 1;
            Flow::Cancel
        } else {
            assert_eq!(event.c, '雪');
            Flow::Continue
        }
    }

    fn player_enchant_item(&self, _: &mut dyn ServerHost, event: &mut PlayerEnchantItemEvent<'_>) {
        assert_eq!((event.player, event.player_entity_id), (u128::MAX, -77));
        assert_eq!(event.item.count(), 3);
        assert_eq!(
            event
                .enchantments
                .iter()
                .map(|(id, n)| (id.as_ref(), *n))
                .collect::<Vec<_>>(),
            [("fixture:雪", 1), ("fixture:other", u32::MAX)]
        );
        self.feature_bits.fetch_or(1, Ordering::Relaxed);
    }

    fn controller_look(
        &self,
        _: &dyn ClientHost,
        event: &mut ControllerLookEvent<'_>,
    ) -> Option<[f32; 2]> {
        let input = event.input;
        assert_eq!((input.axes, input.sensitivity), ([0.25, -0.5], 0.75));
        assert_eq!((input.deadzone, input.frame_seconds), (0.125, 0.03125));
        (!input.external_server).then_some([input.axes[0] * -2.0, input.axes[1] * 4.0])
    }

    fn menu_extra_data(
        &self,
        _: &mut dyn ServerHost,
        event: &mut MenuExtraDataEvent<'_>,
    ) -> Option<Vec<u8>> {
        assert_eq!(
            (event.player, event.block, event.pos),
            (u128::MAX - 1, "fixture:block", [i32::MIN, 72, -9])
        );
        (event.menu == "fixture:menu").then(|| vec![0, 255, 128])
    }

    fn command_block_modification_limit(
        &self,
        _: &mut dyn ServerHost,
        event: &mut CommandBlockModificationLimitEvent,
    ) -> Option<i32> {
        (event.default_limit != 0).then(|| event.default_limit.wrapping_neg())
    }

    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent<'_>) {
        assert_eq!(event.files.as_slice(), [("fixture:a".into(), vec![0, 255])]);
        event.files.push(("fixture:雪".into(), vec![128, 0]));
    }

    fn http_response(&self, _: &mut dyn ServerHost, event: &mut HttpResponseEvent<'_>) {
        assert_eq!(
            (event.owner, event.ticket, event.token),
            ("shape_probe", HttpTicket(37), u64::MAX)
        );
        assert_eq!(*event.outcome, HttpOutcome::Failed(HttpFailure::Timeout));
        self.feature_bits.fetch_or(2, Ordering::Relaxed);
    }

    fn time_skip(&self, _: &mut dyn ServerHost, event: &mut TimeSkipEvent<'_>) -> Flow {
        assert_eq!(
            (event.from, event.to, event.dimension),
            (i64::MIN + 1, i64::MAX - 2, "fixture:world")
        );
        if event.cause == "fixture:stop" {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn play_level_sound_at_position(
        &self,
        host: HostSide,
        event: &mut PlayLevelSoundAtPositionEvent<'_>,
    ) -> Flow {
        assert_eq!(event.position, [1.25, -64.5, 10.125]);
        assert_eq!(event.sound.to_string(), "fixture:quiet");
        assert_eq!((event.volume, event.pitch), (0.25, 1.5));
        assert_eq!(*event.source, SoundSource::Blocks);
        let server = matches!(host, HostSide::Server(_));
        event.volume = if server { 0.5 } else { 0.75 };
        *event.source = SoundSource::Ambient;
        *event.sound = Identifier::parse("fixture:marker").unwrap();
        if server { Flow::Continue } else { Flow::Cancel }
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        shape_import_probe::clipboard(host);
    }

    fn chat_history_capacity(
        &self,
        _: &dyn ClientHost,
        event: &mut ChatHistoryCapacityEvent,
    ) -> Option<u32> {
        (event.vanilla != 0).then_some(event.vanilla.rotate_left(3))
    }

    fn client_click_input(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientClickInputEvent,
    ) -> Option<ClickInput> {
        if event.held_repeat {
            return None;
        }
        let mut changed = event.vanilla;
        changed.attack_down = !changed.attack_down;
        changed.miss_time = changed.miss_time.wrapping_neg();
        changed.use_clicks = changed.use_clicks.rotate_left(1);
        Some(changed)
    }

    fn client_chat(&self, _: &mut dyn ClientHost, event: &mut ClientChatEvent<'_>) -> Flow {
        assert_eq!((event.player_id, event.player_uuid), (-17, u128::MAX - 1));
        event.message.push_str(event.original_message);
        event.cancelled = !event.cancelled;
        Flow::Continue
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        shape_import_probe::run(host);
    }

    fn player_save_to_file(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerSaveToFileEvent<'_>,
    ) {
        if event.name == "shape path" {
            assert_eq!(event.player, u128::MAX);
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                assert_eq!(event.directory.as_os_str().as_bytes(), b"x\xff");
            }
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                assert_eq!(
                    event
                        .directory
                        .as_os_str()
                        .encode_wide()
                        .collect::<Vec<_>>(),
                    [0x78, 0xd800]
                );
            }
            self.feature_bits.fetch_or(4, Ordering::Relaxed);
        } else {
            shape_import_probe::server(host);
        }
    }

    fn calculate_player_turn(&self, _: &dyn ClientHost, event: &mut CalculatePlayerTurnEvent) {
        assert_eq!(event.player_entity_id, -42);
        assert_eq!(event.player_uuid, u128::MAX - 9);
        event.mouse_sensitivity = event.mouse_sensitivity.mul_add(-2.0, 0.5);
        event.cinematic_camera_enabled = !event.cinematic_camera_enabled;
    }

    fn client_chat_received(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent<'_>,
    ) -> Flow {
        if event.message.plain() == "feature-bits" {
            *event.message = Text::literal(self.feature_bits.load(Ordering::Relaxed).to_string());
            return Flow::Continue;
        }
        if event.message.plain() == "state" {
            *event.message = Text::literal(format!(
                "{}/{}/{}/{}",
                self.files_seen.load(Ordering::Relaxed),
                self.prepare_drops.load(Ordering::Relaxed),
                self.listener_drops.load(Ordering::Relaxed),
                self.applied.load(Ordering::Relaxed)
            ));
            return Flow::Continue;
        }
        let old = event.message.plain();
        let player = match event.player_message {
            Some(player) => {
                assert_eq!(player.body, "雪🙂");
                assert!(player.signed);
                assert_eq!(player.timestamp_ms, i64::MIN + 9);
                assert_eq!(player.salt, i64::MAX - 3);
                assert_eq!(
                    player.unsigned_content.as_ref().unwrap().plain(),
                    "unsigned"
                );
                assert_eq!(player.filter, ChatFilter::Partial(vec![u64::MAX, 0, 3]));
                player.body.as_str()
            }
            None => "-",
        };
        assert_eq!(event.sender, if event.system { 0 } else { u128::MAX });
        *event.message = Text::literal(format!(
            "{old}/{player}/{}/{}",
            event.chat_type.unwrap_or("-"),
            event.overlay
        ));
        match old.as_str() {
            "stop" => Flow::Cancel,
            "resume" => {
                event.cancelled = false;
                Flow::Continue
            }
            _ => Flow::Continue,
        }
    }

    fn build_stars(&self, event: &mut BuildStarsEvent<'_, '_>) {
        let old = event.mesh.vertices().to_vec();
        assert_eq!(
            event.mesh.replace(vec![[1.0, 2.0, 3.0]]),
            Err(StarMeshRefusal::IncompleteTriangle)
        );
        assert_eq!(event.mesh.vertices(), old);
        assert_eq!(
            event.mesh.replace(vec![[f32::INFINITY, 0.0, 0.0]; 3]),
            Err(StarMeshRefusal::PositionOutOfRange)
        );
        assert_eq!(event.mesh.vertices(), old);
        let next: Vec<_> = old.iter().rev().map(|&[x, y, z]| [z, -x, y]).collect();
        event.mesh.replace(next).unwrap();
    }

    fn screen_files_dropped(&self, _: &dyn ClientHost, event: &mut ScreenFilesDroppedEvent<'_>) {
        assert_eq!(event.screen.id, "inventory");
        assert_eq!(event.screen.menu, Some("minecraft:generic_9x3"));
        assert_eq!(event.screen.title.unwrap().plain(), "fixture");
        assert_eq!(event.screen.rect, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(event.screen.slots, 63);
        assert_eq!(event.screen.mouse, [-5.0, 12.0]);
        assert_eq!(event.screen.partial_tick, 0.5);
        assert_eq!(event.paths.len(), 2);
        assert_eq!(event.paths[0], std::path::PathBuf::from("雪.zip"));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert_eq!(event.paths[1].as_os_str().as_bytes(), b"x\xff");
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            assert_eq!(
                event.paths[1].as_os_str().encode_wide().collect::<Vec<_>>(),
                [0x78, 0xd800]
            );
        }
        self.files_seen
            .fetch_add(event.paths.len() as u32, Ordering::Relaxed);
    }

    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientHost,
        event: &mut AddClientReloadListenersEvent<'_>,
    ) {
        event
            .listeners
            .add_listener(
                Identifier::parse("shape_probe:files").unwrap(),
                FileToIdConverter::json("shape_fixture").unwrap(),
                Arc::new(Files {
                    prepare_drops: self.prepare_drops.clone(),
                    listener_drops: self.listener_drops.clone(),
                    applied: self.applied.clone(),
                }),
            )
            .unwrap();
    }
}
