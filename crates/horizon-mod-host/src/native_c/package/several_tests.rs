//! Three compiled mods in one game. `python tools/native_abi_package.py` builds and runs them.
use super::{tests::package, *};
use mod_api::__private as api;
use mod_api::__private::game::*;
use mod_api::*;
use std::{cell::RefCell, path::PathBuf};

/// Shows chat lines, and one more while it answers `is_paused`.
#[derive(Default)]
pub(super) struct Game(pub(super) RefCell<Vec<String>>);
impl Host for Game {}
mod_api::impl_host_areas!(Game);
impl ClientHost for Game {}
mod_api::impl_client_host_areas!(Game, except(client_view));
impl prelude::ClientViewClientHost for Game {
    fn is_paused(&self) -> bool {
        let (line, cancelled) = chat("inner");
        assert!(!cancelled);
        self.0.borrow_mut().push(line);
        true
    }
    fn show_action_bar(&mut self, line: Text) -> std::result::Result<(), TextFormError> {
        self.0.borrow_mut().push(line.plain());
        Ok(())
    }
}

/// The chat line `line` after every mod heard it, and whether it was cancelled.
pub(super) fn chat_in(game: &mut Game, line: &str) -> (String, bool) {
    let _world = api::PhaseOwner::scope(api::ModPhase::World);
    let mut message = Text::literal(line);
    let mut cancel = false;
    mod_api::dispatch_client_chat_received(
        game,
        api::ClientChatReceivedCall {
            system: true,
            overlay: false,
            sender: 0,
            chat_type: None,
            player_message: None,
            message: &mut message,
            cancel: &mut cancel,
        },
    );
    (message.plain(), cancel)
}
pub(super) fn chat(line: &str) -> (String, bool) {
    chat_in(&mut Game::default(), line)
}

/// A resource reload: registered here, prepared on a worker, applied here once all have prepared.
/// The mods it reached, or why it was refused.
pub(super) fn reload() -> std::result::Result<Vec<&'static str>, String> {
    use api::reload::*;
    let phase = api::PhaseOwner::scope(api::ModPhase::World);
    let _reload = phase.reloading().unwrap();
    let mut listeners = ClientListenerRegistry::new();
    mod_api::dispatch_add_client_reload_listeners(&Game::default(), &mut listeners);
    let listeners = listeners.finish().unwrap();
    let applies = std::thread::scope(|threads| {
        let prepare = || {
            let _world = api::PhaseOwner::scope(api::ModPhase::World);
            let context = ClientReloadContext::new(ReloadFiles::new(Default::default()));
            let prepare = |l: &RegisteredListener<dyn ClientReloadListener>| {
                let refused = |why| format!("{}: {why}", l.id);
                l.listener.prepare(&context).map_err(refused)
            };
            listeners
                .iter()
                .map(prepare)
                .collect::<std::result::Result<Vec<_>, _>>()
        };
        // With the stack the game gives every worker that runs mods.
        let worker = horizon_guest_stack::builder().spawn_scoped(threads, prepare);
        worker.unwrap().join().unwrap()
    });
    let applies = applies?;
    applies.iter().for_each(|apply| apply.apply());
    Ok(listeners.iter().filter_map(|l| l.owner).collect())
}

#[test]
#[ignore = "needs the three compiled several_* libraries in HORIZON_ABI_SEVERAL"]
fn several_mods_share_a_game_and_one_that_fails_leaves_the_others() {
    api::initialize().unwrap();
    let libraries = std::env::var_os("HORIZON_ABI_SEVERAL").expect("HORIZON_ABI_SEVERAL");
    let libraries: Vec<_> = std::env::split_paths(&libraries)
        .map(|path| fs::read(path).unwrap())
        .collect();
    let [a, b, c] = &libraries[..] else {
        panic!("three libraries")
    };
    let scratch = std::env::temp_dir().join(format!("horizon-abi-several-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let manifest = |name: &str| {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = format!("../horizon-mod-native-bridge/examples/shared/several_{name}.toml");
        fs::read_to_string(folder.join(file)).unwrap()
    };
    let pack = |name: &str, manifest: &str, library: &[u8]| -> PathBuf {
        package(&scratch, &format!("{name}.hmod"), manifest, library)
    };

    // One made with another manifest, a file that is no package and one mod twice stay out.
    // One byte more makes a second image of the library.
    let broken = manifest("a").replace("several_a", "several_broken");
    let garbage = scratch.join("garbage.hmod");
    fs::write(&garbage, "no zip").unwrap();
    let b = pack("b", &manifest("b"), b);
    let paths = std::env::join_paths([
        &pack("c", &manifest("c"), c),
        &pack("broken", &broken, &[a.as_slice(), &[0]].concat()),
        &garbage,
        &b,
        &pack("a", &manifest("a"), a),
        &b,
    ])
    .unwrap();
    let mut native = Runtime::default();
    let mut mods = Vec::new();
    let game = scratch.join("game");
    let installed = install_paths(&paths, Side::Client, &game, &mut native, &mut mods).unwrap();
    let [(id, why)] = &installed.refused[..] else {
        panic!("{:?}", installed.refused)
    };
    assert_eq!(id, "several_broken");
    assert!(why.contains("descriptor mismatch"), "{why}");
    native.refuse(std::slice::from_ref(id));
    mods.retain(|entry| entry.fields().id != id);
    let ids: Vec<_> = native.built().iter().map(|m| m.id).collect();
    assert_eq!(ids, ["several_c", "several_b", "several_a"]);

    let info = |id: &str| {
        let id = id.to_owned();
        let owns = vec![id.clone()];
        PackageInfo::new(
            id,
            "1.0.0".into(),
            PackageKind::Code,
            Side::Client,
            owns,
            vec![],
        )
    };
    initialize(&ids.iter().map(|id| info(id)).collect::<Vec<_>>());
    api::install(mods.into());

    // Every mod sees all three, in dispatch order.
    let mut seen = Vec::new();
    {
        let _setup = api::PhaseOwner::scope(api::ModPhase::Registration);
        mod_api::dispatch_component_types(&RegistrationContext::new(), &mut seen);
    }
    let all = |id: &&str| format!("{id} sees several_c several_b several_a");
    assert_eq!(seen, ids.iter().map(all).collect::<Vec<_>>());

    // By priority, each with the line as the one before left it.
    assert_eq!(chat("hi"), ("hi a b c".into(), false));
    // A cancelled line reaches only the mod that asked for those, which can bring it back.
    assert_eq!(chat("stop"), ("stop a c".into(), true));
    assert_eq!(chat("stop, back"), ("stop, back a c".into(), false));
    // The game tells all of them something else while one of them waits for its answer.
    let mut host = Game::default();
    assert_eq!(chat_in(&mut host, "nest"), ("nest a b c".into(), false));
    assert_eq!(host.0.take(), ["inner a b c"]);

    // Each mod's listener is its own, also on the reload's worker and on a second reload.
    assert_eq!(reload().unwrap(), ids);
    assert_eq!(reload().unwrap(), ids);
    assert_eq!(chat("reloads").0, "reloads a2 b2 c2");

    assert!(api::set_mod_enabled("several_b", false));
    assert_eq!(chat("hi"), ("hi a c".into(), false));
    assert!(api::set_mod_enabled("several_b", true));
    assert_eq!(chat("hi"), ("hi a b c".into(), false));

    // A panic stops that mod only, and what it had changed of the line is not taken over.
    assert_eq!(chat("fail"), ("fail b c".into(), false));
    let failed: Vec<_> = ids.iter().map(|id| stopped(id)).collect();
    assert_eq!(failed, [false, false, true]);
    assert_eq!(chat("hi"), ("hi b c".into(), false));
    assert_eq!(reload().unwrap(), ids[..2]);
    assert_eq!(chat("reloads").0, "reloads b3 c3");
    // One that fails while it prepares stops alone too: that reload changes nothing, the next goes on.
    chat("no reload in b");
    let refused = reload().unwrap_err();
    assert!(refused.starts_with("several_b:files: "), "{refused}");
    assert!(!stopped("several_c"));
    assert_eq!(chat("reloads").0, "reloads c3");
    assert_eq!(reload().unwrap(), ["several_c"]);
    assert_eq!(chat("reloads").0, "reloads c4");
    // As a server thread does, which can end before the game.
    let other = std::thread::spawn(|| chat("hi")).join().unwrap();
    assert_eq!(other, ("hi c".into(), false));

    let mut host = Game::default();
    {
        let _world = api::PhaseOwner::scope(api::ModPhase::World);
        mod_api::dispatch_client_stopping(&mut host);
    }
    assert_eq!(host.0.take(), ["several_c"]);
    let _ = fs::remove_dir_all(&scratch);
}
