//! Observable export cases (including returned resources, mutation and cleanup).
use mod_api::{
    __private::{
        ModPhase, PhaseOwner, built,
        game::{ClientReloadListenersOrder, ReloadContextNew, ReloadFilesNew},
        reload::ReloadFiles,
    },
    *,
};
use std::{path::PathBuf, sync::Arc};

struct HostFixture;
impl Host for HostFixture {}
mod_api::impl_host_areas!(HostFixture);
impl ClientHost for HostFixture {}
mod_api::impl_client_host_areas!(HostFixture);
impl ServerHost for HostFixture {}
mod_api::impl_server_host_areas!(HostFixture);

struct Context;
impl LoopContext for Context {
    fn side(&self) -> LoopSide {
        LoopSide::Server
    }
    fn registry(&self, _: &str) -> Option<Arc<[String]>> {
        None
    }
    fn setting(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn mods(&self) -> LoadedMods {
        unreachable!("fixture does not request loaded mods")
    }
    fn mod_recipe_property_contains(&self, _: &str, _: ItemKey) -> bool {
        false
    }
}

struct Slot(Option<ItemStack>);
impl mod_api::item::menu::SlotView for Slot {
    fn stacking_direction(&self) -> StackedOnOtherDirection {
        StackedOnOtherDirection::Event
    }
    fn item(&self) -> Option<ItemStack> {
        self.0.clone()
    }
    fn may_place(&self, stack: &ItemStack) -> bool {
        stack.count() == 3
    }
    fn may_pickup(&self) -> bool {
        true
    }
    fn allow_modification(&self) -> bool {
        true
    }
    fn set(&mut self, stack: Option<ItemStack>) {
        self.0 = stack;
    }
    fn safe_insert(&mut self, _: Option<ItemStack>, _: u32) -> Option<ItemStack> {
        unreachable!()
    }
    fn safe_take(&mut self, _: u32, _: u32) -> Option<ItemStack> {
        unreachable!()
    }
}

fn extra(hooks: &dyn Hooks) {
    let key = mod_api::__private::item_key("minecraft:stick").unwrap();
    let stack = ItemStack::new(key, 3).unwrap();
    let hidden = Tag::compound([(
        "hidden_components",
        Tag::List(vec![Tag::String("fixture:hidden".into())]),
    )]);
    let suppressed = Tag::compound([("hide_tooltip", Tag::Byte(1))]);
    for (component, ominous_banner, expected) in [
        (None, false, 15),
        (None, true, 11),
        (Some(&hidden), true, 7),
        (Some(&suppressed), false, 2),
    ] {
        let display = TooltipDisplay::__wire_from_fields(component, ominous_banner);
        let mut lines = vec![(Text::literal("prefix"), 99)];
        hooks.item_tooltip(
            &HostFixture,
            &mut ItemTooltipEvent {
                player: u128::MAX,
                player_entity_id: -4,
                stack: &stack,
                display: &display,
                advanced: true,
                creative: false,
                lines: &mut lines,
            },
        );
        assert_eq!(
            lines
                .iter()
                .map(|(text, color)| (text.plain(), *color))
                .collect::<Vec<_>>(),
            [("prefix".into(), 99), ("projection".into(), expected)]
        );
    }

    let mut carried = Some(stack.clone());
    let mut slot = Slot(None);
    let mut event = StackedOnOther {
        player: Some(u128::MAX),
        player_entity_id: Some(-8),
        slot: 13,
        container: 5,
        container_slot: 2,
        primary: true,
        carried: mod_api::item::menu::CarriedAccess(&mut carried),
        clicked: &mut slot,
        cancellation_result: false,
    };
    assert_eq!(
        hooks.item_stacked_on_other(
            &Context,
            &mut ItemStackedOnOtherEvent {
                event: &mut event,
                cancelled: false
            }
        ),
        Flow::Continue
    );
    assert!(event.cancellation_result && event.carried.get().is_none());
    assert_eq!(slot.0, Some(stack.clone()));

    for (data, expected) in [
        (Compound::new(), false),
        (
            [
                ("name".into(), Tag::String("雪".into())),
                ("count".into(), Tag::Int(-19)),
            ]
            .into_iter()
            .collect(),
            true,
        ),
    ] {
        let mut event = IngredientTestEvent {
            kind: "fixture:ingredient",
            stack: &stack,
            data: &data,
            accept: true,
        };
        hooks.ingredient_test(&Context, &mut event);
        assert_eq!(event.accept, expected);
    }
    let title = Text::literal("unicode");
    let screen = ScreenView::from(built::ScreenView {
        id: "inventory",
        menu: None,
        title: Some(&title),
        rect: [1.0, 2.0, 3.0, 4.0],
        slots: 1,
        mouse: [0.0; 2],
        partial_tick: 0.25,
    });
    let mut input = mod_api::client::widgets::TextEdit::default();
    input.value = "é".into();
    input.cursor = 1;
    let mut field = Some(input);
    let flow = hooks.screen_char_typed_pre(
        &HostFixture,
        &mut ScreenCharTypedPreEvent {
            screen: &screen,
            c: '🙂',
            modifiers: u32::MAX - 1,
            field: &mut field,
            cancelled: false,
        },
    );
    let field = field.unwrap();
    assert_eq!(
        (flow, field.value, field.cursor),
        (Flow::Cancel, "é🙂".into(), 2)
    );
    assert_eq!(
        hooks.screen_char_typed_pre(
            &HostFixture,
            &mut ScreenCharTypedPreEvent {
                screen: &screen,
                c: '雪',
                modifiers: u32::MAX - 1,
                field: &mut None,
                cancelled: false
            }
        ),
        Flow::Continue
    );

    let enchantments = [
        (Arc::from("fixture:雪"), 1),
        (Arc::from("fixture:other"), u32::MAX),
    ];
    hooks.player_enchant_item(
        &mut HostFixture,
        &mut PlayerEnchantItemEvent {
            player: u128::MAX,
            player_entity_id: -77,
            item: &stack,
            enchantments: &enchantments,
        },
    );
    for (external, expected) in [(false, Some([-0.5, -2.0])), (true, None)] {
        let input = ControllerLookInput::from_game(
            [0.25, -0.5],
            0.125,
            0.75,
            [true, false],
            0.03125,
            false,
            external,
        );
        assert_eq!(
            hooks.controller_look(&HostFixture, &mut ControllerLookEvent { input: &input }),
            expected
        );
    }
    for (menu, expected) in [
        ("fixture:menu", Some(vec![0, 255, 128])),
        ("fixture:none", None),
    ] {
        assert_eq!(
            hooks.menu_extra_data(
                &mut HostFixture,
                &mut MenuExtraDataEvent {
                    player: u128::MAX - 1,
                    menu,
                    block: "fixture:block",
                    pos: [i32::MIN, 72, -9]
                }
            ),
            expected
        );
    }
    for (default_limit, expected) in [(0, None), (i32::MAX, Some(-i32::MAX)), (-37, Some(37))] {
        assert_eq!(
            hooks.command_block_modification_limit(
                &mut HostFixture,
                &mut CommandBlockModificationLimitEvent { default_limit }
            ),
            expected
        );
    }
    let mut files = vec![("fixture:a".into(), vec![0, 255])];
    hooks.data_pack_files(
        &mut HostFixture,
        &mut DataPackFilesEvent { files: &mut files },
    );
    assert_eq!(
        files,
        [
            ("fixture:a".into(), vec![0, 255]),
            ("fixture:雪".into(), vec![128, 0])
        ]
    );
    hooks.http_response(
        &mut HostFixture,
        &mut HttpResponseEvent {
            owner: "shape_probe",
            ticket: HttpTicket(37),
            token: u64::MAX,
            outcome: &HttpOutcome::Failed(HttpFailure::Timeout),
        },
    );
    for (cause, expected) in [
        ("fixture:stop", Flow::Cancel),
        ("fixture:continue", Flow::Continue),
    ] {
        assert_eq!(
            hooks.time_skip(
                &mut HostFixture,
                &mut TimeSkipEvent {
                    dimension: "fixture:world",
                    from: i64::MIN + 1,
                    to: i64::MAX - 2,
                    cause,
                    cancelled: false
                }
            ),
            expected
        );
    }
    for server in [false, true] {
        let mut host = HostFixture;
        let side = if server {
            HostSide::Server(&mut host)
        } else {
            HostSide::Client(&mut host)
        };
        let mut sound = Identifier::parse("fixture:quiet").unwrap();
        let mut source = SoundSource::Blocks;
        let mut event = PlayLevelSoundAtPositionEvent {
            level: LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD),
            position: [1.25, -64.5, 10.125],
            sound: &mut sound,
            source: &mut source,
            volume: 0.25,
            pitch: 1.5,
            original_volume: 0.25,
            original_pitch: 1.5,
            cancelled: false,
        };
        assert_eq!(
            hooks.play_level_sound_at_position(side, &mut event),
            if server { Flow::Continue } else { Flow::Cancel }
        );
        assert_eq!(event.volume, if server { 0.5 } else { 0.75 });
        assert_eq!(sound.to_string(), "fixture:marker");
        assert_eq!(source, SoundSource::Ambient);
    }
    hooks.player_save_to_file(
        &mut HostFixture,
        &mut PlayerSaveToFileEvent {
            player: u128::MAX,
            name: "shape path",
            directory: &paths()[1],
        },
    );
    assert_eq!(chat(hooks, "feature-bits", None, false).0, "7");
}

fn append_trace(hooks: Box<dyn Hooks>) -> (Vec<EffectTickChange>, bool) {
    let mods = Arc::from([ModEntry::new("shape_probe", hooks)]);
    mod_api::testing::with_dispatch(mods, || {
        let effect = mod_api::__private::effect_key("fixture:effect").unwrap();
        let holder = LivingRef::new(EntityRef::new(WorldEpoch::new(1), 7));
        let mut changes = vec![EffectTickChange::Heal(1.0)];
        let mut keep = true;
        mod_api::dispatch_apply_effect_tick(
            &HostFixture,
            mod_api::__private::ApplyEffectTickCall {
                effect,
                dimension: "fixture:world",
                entity: Some(-17),
                amplifier: 2,
                holder,
                health: 3.25,
                max_health: 20.0,
                food: None,
                changes: &mut changes,
                keep: &mut keep,
            },
        );
        (changes, keep)
    })
}

pub(super) fn compare_append(
    reference: Box<dyn Hooks>,
    generated: &super::Module,
) -> Vec<(&'static str, &'static str)> {
    mod_api::__private::resolve_effects(["fixture:effect"], |_| Some(0)).unwrap();
    let holder = LivingRef::new(EntityRef::new(WorldEpoch::new(1), 7));
    let expected = (
        vec![
            EffectTickChange::Heal(1.0),
            EffectTickChange::Heal(2.5),
            EffectTickChange::SetDeltaMovement([0.0, -0.5, 0.25]),
            EffectTickChange::StopNavigation,
            EffectTickChange::SetTarget(Some(holder)),
        ],
        false,
    );
    assert_eq!(append_trace(reference), expected);
    assert_eq!(append_trace(Box::new(generated.clone())), expected);
    assert!(!generated.is_stopped());
    vec![
        (
            "export:Hooks::apply_effect_tick",
            "export:arg:borrowed-append",
        ),
        (
            "export:Hooks::apply_effect_tick",
            "export:arg:borrowed-owned",
        ),
    ]
}

fn chat(
    hooks: &dyn Hooks,
    line: &str,
    player: Option<&PlayerChatInfo>,
    cancelled: bool,
) -> (String, bool, Flow) {
    let mut message = Text::literal(line);
    let mut event = ClientChatReceivedEvent {
        system: player.is_none(),
        overlay: player.is_none(),
        sender: if player.is_some() { u128::MAX } else { 0 },
        chat_type: player.map(|_| "minecraft:chat"),
        player_message: player,
        message: &mut message,
        cancelled,
    };
    let flow = hooks.client_chat_received(&mut HostFixture, &mut event);
    (event.message.plain(), event.cancelled, flow)
}

fn paths() -> [PathBuf; 2] {
    #[cfg(unix)]
    let unusual = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![b'x', 0xff])
    };
    #[cfg(windows)]
    let unusual = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0x78, 0xd800])
    };
    [PathBuf::from("雪.zip"), PathBuf::from(unusual)]
}

fn dropped_files(hooks: &dyn Hooks) {
    let title = Text::literal("fixture");
    let screen = ScreenView::from(built::ScreenView {
        id: "inventory",
        menu: Some("minecraft:generic_9x3"),
        title: Some(&title),
        rect: [1.0, 2.0, 3.0, 4.0],
        slots: 63,
        mouse: [-5.0, 12.0],
        partial_tick: 0.5,
    });
    hooks.screen_files_dropped(
        &HostFixture,
        &mut ScreenFilesDroppedEvent {
            screen: &screen,
            paths: &paths(),
        },
    );
}

// The registry is built on the caller, the listener on a worker, and the
// prepared resource returned to the caller. Dropping both must release the
// guest-owned objects, as reported by a subsequent hook in the same image.
fn resources(hooks: &dyn Hooks) -> (String, String) {
    let world = PhaseOwner::scope(ModPhase::World);
    let _reload = world.reloading().unwrap();
    let mut listeners = ClientListenerRegistry::new();
    hooks.add_client_reload_listeners(
        &HostFixture,
        &mut AddClientReloadListenersEvent {
            listeners: &mut listeners,
        },
    );
    let id = Identifier::parse("shape_probe:files").unwrap();
    let mut ordered = listeners.finish().unwrap();
    let index = ordered.iter().position(|entry| entry.id == id).unwrap();
    let listener = ordered.remove(index).listener;
    let id = Identifier::parse("shape_probe:fixture").unwrap();
    let (err, prepared) = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let world = PhaseOwner::scope(ModPhase::World);
                let _reload = world.reloading().unwrap();
                let missing = ClientReloadContext::new(ReloadFiles::new(Default::default()));
                let refused = listener
                    .prepare(&missing)
                    .err()
                    .expect("missing file must fail");
                let present =
                    ClientReloadContext::new(ReloadFiles::new([(id.clone(), vec![7])].into()));
                (refused.to_string(), listener.prepare(&present).unwrap())
            })
            .join()
            .unwrap()
    });
    prepared.apply();
    drop(prepared);
    drop(listener);
    drop(ordered);
    (err, chat(hooks, "state", None, false).0)
}

#[derive(Debug, PartialEq)]
struct Trace {
    turns: Vec<(f64, bool)>,
    capacities: Vec<Option<u32>>,
    clicks: Vec<Option<ClickInput>>,
    outgoing_chat: (String, bool, Flow),
    chat: Vec<(String, bool, Flow)>,
    meshes: Vec<Vec<[f32; 3]>>,
    resources: (String, String),
}

fn trace(hooks: &dyn Hooks) -> Trace {
    let mut turns = Vec::new();
    for (sensitivity, enabled) in [(0.25, false), (-1.0, true), (2.5, false)] {
        let mut event = CalculatePlayerTurnEvent {
            player_entity_id: -42,
            player_uuid: u128::MAX - 9,
            mouse_sensitivity: sensitivity,
            cinematic_camera_enabled: enabled,
        };
        hooks.calculate_player_turn(&HostFixture, &mut event);
        turns.push((event.mouse_sensitivity, event.cinematic_camera_enabled));
    }
    let capacities = [0, 13, u32::MAX]
        .into_iter()
        .map(|vanilla| {
            hooks.chat_history_capacity(&HostFixture, &mut ChatHistoryCapacityEvent { vanilla })
        })
        .collect();
    let clicks = [true, false]
        .into_iter()
        .map(|held_repeat| {
            hooks.client_click_input(
                &mut HostFixture,
                &mut ClientClickInputEvent {
                    held_repeat,
                    vanilla: ClickInput {
                        miss_time: -19,
                        use_clicks: u32::MAX - 1,
                        attack_down: true,
                        ..ClickInput::default()
                    },
                },
            )
        })
        .collect();
    let mut message = "prefix".to_owned();
    let mut event = ClientChatEvent {
        player_id: -17,
        player_uuid: u128::MAX - 1,
        original_message: "雪🙂\0",
        message: &mut message,
        cancelled: false,
    };
    let flow = hooks.client_chat(&mut HostFixture, &mut event);
    let outgoing_chat = (event.message.clone(), event.cancelled, flow);

    let player = PlayerChatInfo {
        body: "雪🙂".into(),
        signed: true,
        timestamp_ms: i64::MIN + 9,
        salt: i64::MAX - 3,
        unsigned_content: Some(Text::literal("unsigned")),
        filter: ChatFilter::Partial(vec![u64::MAX, 0, 3]),
    };
    let chat_lines = vec![
        chat(hooks, "", None, false),
        chat(hooks, "stop", Some(&player), false),
        chat(hooks, "resume", Some(&player), true),
        chat(hooks, "other", None, true),
    ];

    let mut meshes = Vec::new();
    for mut mesh in [
        vec![],
        vec![[1.0, 2.0, 3.0], [-4.0, 5.0, 6.0], [7.0, -8.0, 9.0]],
    ] {
        hooks.build_stars(&mut BuildStarsEvent {
            mesh: &mut StarMeshEdit::new(&mut mesh),
        });
        meshes.push(mesh);
    }
    dropped_files(hooks);
    let resources = resources(hooks);
    Trace {
        turns,
        capacities,
        clicks,
        outgoing_chat,
        chat: chat_lines,
        meshes,
        resources,
    }
}

/// The Rust trace is also checked against hand-written expected values, so
/// a missing subscription or default answer in *both* routes can't pass.
pub fn compare(
    reference: &dyn Hooks,
    generated: &super::Module,
) -> Vec<(&'static str, &'static str)> {
    let expected = trace(reference);
    assert_eq!(expected.turns, [(0.0, true), (2.5, false), (-4.5, true)]);
    assert_eq!(expected.capacities, [None, Some(104), Some(u32::MAX)]);
    assert_eq!(
        expected.clicks,
        [
            None,
            Some(ClickInput {
                miss_time: 19,
                use_clicks: u32::MAX - 2,
                attack_down: false,
                ..ClickInput::default()
            })
        ]
    );
    assert_eq!(
        expected.outgoing_chat,
        ("prefix雪🙂\0".to_owned(), true, Flow::Continue)
    );
    assert_eq!(
        expected.chat,
        [
            ("/-/-/true".into(), false, Flow::Continue),
            ("stop/雪🙂/minecraft:chat/false".into(), false, Flow::Cancel),
            (
                "resume/雪🙂/minecraft:chat/false".into(),
                false,
                Flow::Continue
            ),
            ("other/-/-/true".into(), true, Flow::Continue),
        ]
    );
    assert_eq!(
        expected.meshes,
        [
            vec![],
            vec![[9.0, -7.0, -8.0], [6.0, 4.0, 5.0], [3.0, -1.0, 2.0]]
        ]
    );
    assert_eq!(
        expected.resources,
        (
            "shape_probe:fixture: expected one byte".into(),
            "2/1/1/7".into()
        )
    );

    let actual = trace(generated);
    assert!(
        !generated.is_stopped(),
        "ABI probe stopped in an export fixture"
    );
    assert_eq!(actual, expected);
    extra(reference);
    extra(generated);
    assert!(!generated.is_stopped());
    let subscriptions = |hooks: &dyn Hooks| {
        hooks
            .subscribed()
            .iter()
            .filter_map(|hook| hook.map(|id| id as usize))
            .collect::<Vec<_>>()
    };
    assert_eq!(subscriptions(reference), subscriptions(generated));
    assert!(subscriptions(reference).contains(&(HookId::ScreenCharTypedPre as usize)));
    // Checked-in claims are earned only after the corresponding semantic cases
    // above pass. They intentionally name the exact lowering shape: a new shape
    // on any of these methods does not silently count as covered.
    vec![
        (
            "export:Hooks::item_tooltip",
            "export:arg:owned-list-writeback",
        ),
        (
            "export:Hooks::calculate_player_turn",
            "export:arg:frame-ref",
        ),
        ("export:Hooks::calculate_player_turn", "export:arg:mut-ref"),
        (
            "export:Hooks::calculate_player_turn",
            "export:arg:named-wire",
        ),
        ("export:Hooks::calculate_player_turn", "export:return:unit"),
        (
            "export:Hooks::chat_history_capacity",
            "export:return:option",
        ),
        (
            "export:Hooks::chat_history_capacity",
            "export:return:primitive:u32",
        ),
        ("export:Hooks::client_click_input", "export:arg:frame-mut"),
        (
            "export:Hooks::client_click_input",
            "export:return:named-wire",
        ),
        ("export:Hooks::client_chat", "export:arg:borrowed-record"),
        ("export:Hooks::client_chat", "export:arg:primitive:bool"),
        ("export:Hooks::client_chat", "export:arg:primitive:i32"),
        ("export:Hooks::client_chat", "export:arg:string:Borrowed"),
        ("export:Hooks::client_chat", "export:arg:string:Owned"),
        ("export:Hooks::client_chat", "export:arg:wide:u128"),
        ("export:Hooks::client_chat_received", "export:arg:option"),
        (
            "export:Hooks::client_chat_received",
            "export:arg:optional-borrow",
        ),
        ("export:Hooks::client_chat_received", "export:arg:ref"),
        ("export:Hooks::build_stars", "export:arg:array"),
        ("export:Hooks::build_stars", "export:arg:list:Vec"),
        ("export:Hooks::build_stars", "export:arg:named-mirror"),
        ("export:Hooks::build_stars", "export:arg:primitive:f32"),
        (
            "export:Hooks::screen_files_dropped",
            "export:arg:list:Slice",
        ),
        (
            "export:Hooks::screen_files_dropped",
            "export:arg:primitive:usize",
        ),
        (
            "export:Hooks::screen_files_dropped",
            "export:arg:string:Static",
        ),
        (
            "import:ClientReloadListeners::add_listener",
            "import:arg:handler-arc",
        ),
        (
            "import:ClientReloadListeners::add_listener",
            "import:arg:handler-shared",
        ),
        (
            "export:ClientReloadListener::prepare",
            "export:return:handler-box",
        ),
        (
            "export:ClientReloadListener::prepare",
            "export:return:handler-shared",
        ),
        (
            "export:ClientReloadListener::prepare",
            "export:return:result",
        ),
        ("export:Hooks::item_tooltip", "export:arg:borrowed-owned"),
        (
            "export:Hooks::item_tooltip",
            "export:arg:borrowed-projection",
        ),
        ("export:Hooks::item_tooltip", "export:arg:primitive:u32"),
        ("export:Hooks::item_tooltip", "export:arg:tuple"),
        (
            "export:Hooks::item_stacked_on_other",
            "export:arg:borrowed-tuple-record",
        ),
        (
            "export:Hooks::ingredient_test",
            "export:arg:list:Map(\"std::collections::BTreeMap\")",
        ),
        (
            "export:Hooks::screen_char_typed_pre",
            "export:arg:primitive:char",
        ),
        (
            "export:Hooks::player_enchant_item",
            "export:arg:string:Shared",
        ),
        ("export:Hooks::controller_look", "export:return:array"),
        (
            "export:Hooks::controller_look",
            "export:return:primitive:f32",
        ),
        (
            "export:Hooks::menu_extra_data",
            "export:return:primitive:u8",
        ),
        ("export:Hooks::menu_extra_data", "export:return:list:Vec"),
        (
            "export:Hooks::command_block_modification_limit",
            "export:return:primitive:i32",
        ),
        ("export:Hooks::data_pack_files", "export:arg:primitive:u8"),
        ("export:Hooks::http_response", "export:arg:primitive:u64"),
        ("export:Hooks::time_skip", "export:arg:primitive:i64"),
        (
            "export:Hooks::play_level_sound_at_position",
            "export:arg:borrowed-variant",
        ),
        (
            "export:Hooks::play_level_sound_at_position",
            "export:arg:primitive:f64",
        ),
        ("export:Hooks::player_save_to_file", "export:arg:path"),
        ("export:Hooks::subscribed", "export:return:list:Slice"),
        ("export:Hooks::subscribed", "export:subscription"),
    ]
}
