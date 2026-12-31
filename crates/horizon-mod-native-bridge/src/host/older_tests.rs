//! Mods compiled against an earlier version of the API than the game's.
use super::link::{Game, PREPARED};
use super::*;
use mod_api::*;

fn game() -> Game {
    const IDS: &[(u32, &str)] = &[
        (1, "Hooks::subscribed"),
        (2, "Hooks::tick"),
        (3, "ItemPart::item_subscribed"),
        (4, "ItemPart::can_equip"),
        (5, "Goal::start"),
        (6, "ItemPart::prepare_can_equip"),
        (4, "ItemPart::ask_can_equip"), // alias of the same guest entry
        (7, "ItemPart::release_can_equip"),
    ];
    Game::new(NOW.to_vec(), &[("Host::a", 11)], &[("can_equip", 40)], IDS)
}
const NOW: &[(&str, u64, bool)] = &[
    ("Host::added", 9, false),
    ("Host::b", 2, false),
    ("Host::a", 1, false),
    ("Hooks::subscribed", 3, true),
    ("Hooks::tick", 4, true),
    ("ItemPart::item_subscribed", 5, true),
    ("ItemPart::can_equip", 6, true),
    ("Goal::start", 7, true),
];
fn table(calls: &[(&str, u64, bool)]) -> wire::CallsAnswer {
    (calls.iter())
        .map(|(key, hash, export)| (key.to_string(), *hash, *export))
        .collect()
}
/// The mod's calls: all of the game's but the one added since, with `changes` made.
fn older(changes: &[(&str, u64)]) -> wire::CallsAnswer {
    let mut calls = table(&NOW[1..]);
    calls.push((format!("{PREPARED}can_equip"), 40, true));
    for (key, hash) in changes {
        calls.iter_mut().find(|call| call.0 == *key).unwrap().1 = *hash;
    }
    calls
}

#[test]
fn a_changed_or_removed_import_is_refused_only_when_it_is_called() {
    let mut calls = older(&[("Host::b", 20)]);
    calls.insert(0, ("Host::removed".into(), 8, false));
    let linked = game().link(calls, true).unwrap();
    // The mod numbers its own imports; the game's `a` is its third.
    assert_eq!(linked.import(2), Ok(2));
    assert_eq!(linked.import(0).unwrap_err(), Some("Host::removed"));
    assert_eq!(linked.import(1).unwrap_err(), Some("Host::b"));
    assert_eq!(linked.import(3).unwrap_err(), None);
    assert!(linked.unanswered(2).is_none());
    // Built while fewer phases could make it, the same call.
    let narrower = game().link(older(&[("Host::a", 11)]), true).unwrap();
    assert_eq!(narrower.import(1), Ok(2));
}

#[test]
fn an_export_the_mod_answers_otherwise_is_never_called() {
    use super::link::Unanswered::{Changed, Missing};
    let mut calls = older(&[("Hooks::tick", 41)]);
    calls.retain(|call| call.0 != "Goal::start");
    let linked = game().link(calls, true).unwrap();
    assert_eq!(linked.unanswered(2), Some(Changed("Hooks::tick")));
    assert_eq!(linked.unanswered(5), Some(Missing));
    assert_eq!(linked.unanswered(4), None);
    assert!(!linked.exports.contains("Hooks::tick"));

    let changed = older(&[("Hooks::subscribed", 0)]);
    assert!(game().link(changed, true).is_err());
}

#[test]
fn a_changed_prepared_layout_costs_only_its_hook() {
    use super::link::Unanswered::{Changed, Missing};
    let key = format!("{PREPARED}can_equip");
    let same = game().link(older(&[]), true).unwrap();
    for entry in [4, 6, 7] {
        assert_eq!(same.unanswered(entry), None);
    }
    let changed = older(&[(&key, 41)]);
    let mut unprepared = older(&[]);
    unprepared.retain(|call| call.0 != key);
    for calls in [changed, unprepared.clone()] {
        let linked = game().link(calls, true).unwrap();
        for entry in [4, 6, 7] {
            assert_eq!(
                linked.unanswered(entry),
                Some(Changed("ItemPart::can_equip"))
            );
        }
        assert!(linked.exports.contains("Hooks::tick"));
    }
    // The first libraries had the prepared layouts in their core, which was compared already.
    let first = game().link(unprepared, false).unwrap();
    for entry in [4, 6, 7] {
        assert_eq!(first.unanswered(entry), None);
    }
    let mut missing = older(&[]);
    missing.retain(|call| call.0 != "ItemPart::can_equip");
    let missing = game().link(missing, true).unwrap();
    for entry in [4, 6, 7] {
        assert_eq!(missing.unanswered(entry), Some(Missing));
    }
}

/// The revision before drawn text kinds and fluid tints were added.
const THEN: u32 = 7;

/// A mod of revision [`THEN`], which reads and writes what that revision had.
unsafe extern "C" fn old_mod(
    token: u64,
    serve: Option<Serve>,
    id: u32,
    input: Bytes,
    out: *mut Bytes,
) -> i32 {
    thread_local! { static REPLY: RefCell<Writer> = RefCell::new(Writer::for_revision(THEN)); }
    // SAFETY: the bridge lends the input and the output slot for this call.
    let mut input = Reader::for_revision(unsafe { input.read() }.unwrap(), THEN);
    let hook = |name| boundary::export_id("Hooks", name).unwrap();
    REPLY.with_borrow_mut(|reply| {
        reply.clear();
        if id == wire::CALLS {
            let mut calls = table(&wire::layouts_of(THEN, native_call_layouts));
            calls.insert(0, ("ClientHost::gone".into(), 1, false));
            for (hook, layout) in wire::layouts_of(THEN, native_prepared_layouts) {
                calls.push((format!("{PREPARED}{hook}"), layout, true));
            }
            reply.put(&calls);
        } else if id == boundary::SUBSCRIBED {
            let names: wire::SubscribedAnswer = ["drawn_text", "register_fluid_models"]
                .map(|name| (name.into(), Default::default(), false))
                .into();
            reply.put(&names);
        } else if id == hook("drawn_text") {
            let kind: DrawnTextKind = input.take().unwrap();
            let _: Text = input.take().unwrap();
            reply.put(&kind);
            reply.put(&Text::literal("seen"));
        } else if id == hook("register_fluid_models") {
            let _: RegistrationContext = input.take().unwrap();
            let mut models: Vec<FluidModel> = input.take().unwrap();
            assert!(models.iter().all(|model| model.tint.is_none()));
            models.push(oil("old:oil", None));
            reply.put(&models);
        } else if id == hook("client_tick_post") {
            // Its first import, which the game has no more.
            let mut answer = Bytes::default();
            // SAFETY: the game's entry and token are lent for this call.
            let status = unsafe { serve.unwrap()(token, 0, Bytes::default(), &mut answer) };
            assert_eq!(status, BAD_CALL);
        }
        // SAFETY: the reply stays until this thread's next call.
        unsafe { out.write_unaligned(Bytes::new(reply.bytes()).unwrap()) };
    });
    0
}
fn oil(fluid: &str, tint: Option<u32>) -> FluidModel {
    let mut model = FluidModel::default();
    model.fluid = fluid.into();
    model.tint = tint;
    model
}
fn descriptor(revision: u32) -> Descriptor {
    let core = wire::layouts_of(revision.min(wire::REVISION), native_core_layout);
    Descriptor {
        revision,
        core,
        ..Descriptor::new(manifest_id(b"old"), Some(old_mod))
    }
}
fn connect(descriptor: Descriptor) -> Result<Module, String> {
    let package = PackageInfo::new(
        "old".into(),
        "1.0.0".into(),
        PackageKind::Code,
        Side::Client,
        vec!["old".into()],
        vec![],
    );
    let module = Module::connect(descriptor, b"old", package.id())?;
    module.initialize(&[package])?;
    Ok(module)
}

struct Screen;
impl Host for Screen {}
mod_api::impl_host_areas!(Screen);
impl ClientHost for Screen {}
mod_api::impl_client_host_areas!(Screen);

#[test]
fn the_game_speaks_the_revision_a_mod_was_built_with() {
    mod_api::__private::initialize().unwrap();
    let module = connect(descriptor(THEN)).unwrap();
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let draw = |kind| {
        let mut text = Text::literal("drawn");
        module.drawn_text(
            &Screen,
            &mut DrawnTextEvent {
                kind,
                text: &mut text,
            },
        );
        text
    };
    assert_eq!(draw(DrawnTextKind::TextDisplay), Text::literal("seen"));
    // This kind came later, so the mod isn't asked, and goes on.
    assert_eq!(draw(DrawnTextKind::Title), Text::literal("drawn"));
    assert_eq!(draw(DrawnTextKind::TabListName), Text::literal("seen"));
    // Added to a list whose entries got a field: the game's own entry keeps it.
    let mut models = vec![oil("game:oil", Some(5))];
    let context = <RegistrationContext as mod_api::__private::game::RegistrationContextNew>::new();
    module.register_fluid_models(
        &context,
        &mut RegisterFluidModelsEvent {
            models: &mut models,
        },
    );
    assert_eq!(models, [oil("game:oil", Some(5)), oil("old:oil", None)]);
    assert!(!module.is_stopped());
    // Only making a call that is gone stops it.
    module.client_tick_post(&mut Screen, &mut ClientTickPostEvent {});
    assert!(module.is_stopped());
    assert_eq!(draw(DrawnTextKind::TextDisplay), Text::literal("drawn"));
}

#[test]
fn mods_of_other_revisions_or_transports_are_refused_with_the_reason() {
    mod_api::__private::initialize().unwrap();
    let newer = connect(descriptor(wire::REVISION + 1)).err().unwrap();
    assert!(newer.contains("newer"), "{newer}");
    let transport = Descriptor {
        core: 1,
        ..descriptor(THEN)
    };
    let transport = connect(transport).err().unwrap();
    assert!(transport.contains("transport"), "{transport}");
}
