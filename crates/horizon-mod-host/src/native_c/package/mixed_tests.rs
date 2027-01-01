//! Every kind of mod in one game: built in, compiled for this exact build, ready-made and
//! WebAssembly. `python tools/native_abi_package.py --wasm` builds and runs them.
use super::{
    several_tests::{Game, chat, chat_in, reload},
    tests::package,
    *,
};
use mod_api::__private as api;
use mod_api::__private::game::*;
use mod_api::*;

#[expect(dead_code, reason = "only the real game reads a world's data")]
#[path = "../../../../horizon-mod-native-bridge/examples/shared/several.rs"]
mod several_built_in;
#[expect(dead_code, reason = "only the real game reads a world's data")]
#[expect(
    clippy::duplicate_mod,
    reason = "each of the two linked mods counts its own reloads"
)]
#[path = "../../../../horizon-mod-native-bridge/examples/shared/several.rs"]
mod several_pinned;

/// A mod linked with the game, as a built-in one and one the launcher compiled are.
macro_rules! linked {
    ($name:ident, $shared:ident, $sign:literal) => {
        mod $name {
            use super::$shared as several;
            use mod_api::*;

            pub struct Mod;
            #[mod_api::__subscriptions]
            impl Hooks for Mod {
                fn component_types(
                    &self,
                    context: &RegistrationContext,
                    event: &mut ComponentTypesEvent,
                ) {
                    event
                        .types
                        .push(several::packages(stringify!($name), context));
                }
                fn client_chat_received(
                    &self,
                    _: &mut dyn ClientHost,
                    event: &mut ClientChatReceivedEvent,
                ) -> Flow {
                    several::sign(event, $sign);
                    Flow::Continue
                }
                fn add_client_reload_listeners(
                    &self,
                    _: &dyn ClientHost,
                    event: &mut AddClientReloadListenersEvent,
                ) {
                    several::listen(stringify!($name), event);
                }
                fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
                    several::says(host, stringify!($name));
                }
            }
        }
    };
}
linked!(built_in, several_built_in, "i");
linked!(pinned, several_pinned, "p");

#[test]
#[ignore = "needs the compiled mods in HORIZON_ABI_SEVERAL, HORIZON_ABI_WASM and HORIZON_WASM_STD"]
fn ready_made_mods_leave_every_other_kind_as_it_was() {
    let run = || horizon_guest_stack::builder().spawn(every_kind).unwrap();
    if let Err(panic) = run().join() {
        std::panic::resume_unwind(panic);
    }
}

fn every_kind() {
    api::initialize().unwrap();
    let path = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("{name}"));
    let scratch = std::env::temp_dir().join(format!("horizon-abi-mixed-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();

    let mut native = Runtime::default();
    let mut mods = vec![
        ModEntry::new("built_in", Box::new(built_in::Mod)),
        ModEntry::new("pinned", Box::new(pinned::Mod)),
    ];
    let packages: Vec<_> = std::env::split_paths(&path("HORIZON_ABI_SEVERAL"))
        .zip(["a", "b", "c"])
        .map(|(library, name)| {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
            let file = format!("../horizon-mod-native-bridge/examples/shared/several_{name}.toml");
            let manifest = fs::read_to_string(folder.join(file)).unwrap();
            let library = fs::read(library).unwrap();
            package(&scratch, &format!("{name}.hmod"), &manifest, &library)
        })
        .collect();
    let paths = std::env::join_paths(&packages).unwrap();
    let game = scratch.join("game");
    let installed = install_paths(&paths, Side::Client, &game, &mut native, &mut mods).unwrap();
    assert!(installed.refused.is_empty(), "{:?}", installed.refused);

    let wasm = std::path::PathBuf::from(path("HORIZON_ABI_WASM"));
    let loaded = horizon_mod_wasm::load(
        &fs::read(path("HORIZON_WASM_STD")).unwrap(),
        vec![horizon_mod_wasm::WasmPackage {
            manifest: horizon_mod_package::Package::read(&wasm).unwrap().manifest,
            module: horizon_mod_package::Package::read_wasm(&wasm).unwrap(),
        }],
    );
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);

    let ids = [
        "built_in",
        "pinned",
        "several_a",
        "several_b",
        "several_c",
        "several_wasm",
    ];
    let inventory = ids.map(|id| {
        PackageInfo::new(
            id.into(),
            "1.0.0".into(),
            PackageKind::Code,
            Side::Client,
            vec![id.into()],
            vec![],
        )
    });
    loaded.initialize(&inventory).unwrap();
    api::install_packages(&inventory, &[]);
    initialize(&inventory);
    mods.extend(loaded.publish());
    api::install(mods.into());

    // Every kind sees every other, in dispatch order.
    let mut seen = Vec::new();
    {
        let _setup = api::PhaseOwner::scope(api::ModPhase::Registration);
        mod_api::dispatch_component_types(&RegistrationContext::new(), &mut seen);
    }
    let all = |id: &&str| format!("{id}:sees/{}", ids.join("/"));
    assert_eq!(seen, ids.iter().map(all).collect::<Vec<_>>());

    // One order for all, each with the line as the one before left it. The ready-made `a` comes
    // first and `c` last by their priorities.
    assert_eq!(chat("hi"), ("hi a i p b w c".into(), false));
    assert_eq!(chat("stop"), ("stop a c".into(), true));
    // While `a` waits for its answer the game tells all of them something else.
    let mut host = Game::default();
    let nested = chat_in(&mut host, "nest");
    assert_eq!(nested, ("nest a i p b w c".into(), false));
    assert_eq!(host.0.take(), ["inner a i p b w c"]);

    assert_eq!(reload().unwrap(), ids);
    assert_eq!(chat("reloads").0, "reloads a1 i1 p1 b1 w1 c1");

    for (id, rest) in [
        ("built_in", "hi a p b w c"),
        ("pinned", "hi a i b w c"),
        ("several_wasm", "hi a i p b c"),
        ("several_b", "hi a i p w c"),
    ] {
        assert!(api::set_mod_enabled(id, false));
        assert_eq!(chat("hi").0, rest);
        assert!(api::set_mod_enabled(id, true));
        assert_eq!(chat("hi").0, "hi a i p b w c");
    }

    // A ready-made mod's panic stops it alone, and a WebAssembly mod's trap that one.
    assert_eq!(chat("fail").0, "fail i p b w c");
    assert!(stopped("several_a"));
    assert!(horizon_mod_wasm::refusal("several_wasm").is_none());
    assert_eq!(chat("hi").0, "hi i p b w c");
    assert_eq!(chat("trap").0, "trap i p b c");
    assert!(horizon_mod_wasm::refusal("several_wasm").is_some());
    assert!(!stopped("several_b"));
    assert_eq!(chat("hi").0, "hi i p b c");

    let mut host = Game::default();
    {
        let _world = api::PhaseOwner::scope(api::ModPhase::World);
        mod_api::dispatch_client_stopping(&mut host);
    }
    let left = ["built_in", "pinned", "several_b", "several_c"];
    assert_eq!(host.0.take(), left);
    let _ = fs::remove_dir_all(&scratch);
}
