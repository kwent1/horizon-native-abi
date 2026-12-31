//! Real .hmod packages versus the same mods built with the exact pinned Rust SDK.
//! Run through tools/native_abi_package.py. Separate processes preserve process-local
//! registration and load ownership while comparing independent traces. The ordinary
//! game allocator runs the packaged probes against their independent assertions;
//! the exact Rust comparison runs only in a system-allocator host.
use super::{tests::package, *};
use mod_api::__private as api;
use mod_api::__private::game::*;
use mod_api::*;
#[cfg(feature = "system-allocator")]
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, process::Command, sync::Arc};

const SIDES: [(&str, Side, &str); 2] = [
    (
        "sided_server",
        Side::Server,
        include_str!("../../../../horizon-mod-native-bridge/examples/shared/sided_server.toml"),
    ),
    (
        "sided_both",
        Side::Both,
        include_str!("../../../../horizon-mod-native-bridge/examples/shared/sided_both.toml"),
    ),
];
const PLAYER: u128 = 0x00aabbcc_ddee_1122_3344_5566778899ff;
const NAME: &str = "Fixture";

struct Game(HudMode);
impl Host for Game {}
mod_api::impl_host_areas!(Game);
impl ServerHost for Game {}
mod_api::impl_server_host_areas!(Game);
impl ClientHost for Game {}
mod_api::impl_client_host_areas!(Game, except(client_view));
impl prelude::ClientViewClientHost for Game {
    fn hud_mode(&self) -> HudMode {
        self.0
    }
    fn set_hud_mode(&mut self, mode: HudMode) {
        self.0 = mode;
    }
}

struct Connection {
    direction: PayloadDirection,
    replies: Vec<(PayloadId, PayloadBytes)>,
}
impl Connection {
    fn new(direction: PayloadDirection) -> Self {
        Self {
            direction,
            replies: Vec::new(),
        }
    }
}
impl IPayloadContext for Connection {
    fn player(&self) -> std::result::Result<PlayerRef, PayloadContextError> {
        Err(PayloadContextError::NoPlayer)
    }
    fn flow(&self) -> PayloadDirection {
        self.direction
    }
    fn protocol(&self) -> PayloadProtocol {
        PayloadProtocol::Play
    }
    fn connection_type(&self) -> ConnectionType {
        ConnectionType::Horizon
    }
    fn server_host(&mut self) -> std::result::Result<&mut dyn ServerHost, PayloadContextError> {
        panic!("the fixture needs no world host during its payload")
    }
    fn client_host(&mut self) -> std::result::Result<&mut dyn ClientHost, PayloadContextError> {
        panic!("the fixture needs no world host during its payload")
    }
    fn reply(
        &mut self,
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> std::result::Result<PayloadAccepted, PayloadSendError> {
        self.replies.push((id.clone(), bytes));
        Ok(PayloadAccepted::Queued)
    }
    fn check_payload_token(&self, _: &PayloadToken) -> std::result::Result<(), PayloadSendError> {
        panic!("the fixture uses untyped payloads")
    }
    fn disconnect(&mut self, _: Text) {
        panic!("the fixture must not disconnect")
    }
    fn enqueue_work(
        &mut self,
        _: Arc<dyn PayloadWork>,
    ) -> std::result::Result<PayloadWorkStatus, PayloadContextError> {
        panic!("the fixture receives on its logical main thread")
    }
}

#[cfg(feature = "system-allocator")]
fn expected_built(built: &[BuiltMod]) {
    assert_eq!(
        built
            .iter()
            .map(|m| (m.id, m.side, m.version))
            .collect::<Vec<_>>(),
        SIDES.map(|(id, side, _)| (id, side, "1.0.0"))
    );
}

#[cfg(feature = "system-allocator")]
fn pinned(work: &Path) -> Vec<ModEntry> {
    let source = std::env::var_os("HORIZON_ABI_SIDED_PINNED").expect("exact SDK library");
    let source = Path::new(&source);
    let name = source.file_name().unwrap().to_str().unwrap();
    let bytes = fs::read(source).unwrap();
    fs::write(work.join(name), &bytes).unwrap();
    // The exact-SDK builder stages any referenced Rust std DLL beside the
    // control. The production pinned loader searches the library's own folder.
    #[cfg(windows)]
    for entry in fs::read_dir(source.parent().unwrap()).unwrap() {
        let entry = entry.unwrap();
        let runtime = entry.file_name();
        if let Some(runtime) = runtime.to_str()
            && runtime.starts_with("std-")
            && runtime.ends_with(".dll")
            && bytes
                .windows(runtime.len())
                .any(|part| part == runtime.as_bytes())
        {
            fs::copy(entry.path(), work.join(runtime)).unwrap();
        }
    }
    let identity = format!(
        "{} sided_fixture 1.0.0 {}",
        crate::GAME_BUILD_ID,
        crate::RUSTC_VERSION
    );
    let record = serde_json::json!({"libraries": [{
        "file": name, "mod": "sided_fixture", "identity": identity,
        "sha256": format!("{:x}", Sha256::digest(&bytes))
    }]});
    fs::write(
        work.join("native-mods.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let (built, mods) = crate::native_libraries::sided_fixture(work);
    expected_built(&built);
    mods
}

#[cfg(not(feature = "system-allocator"))]
fn pinned(_: &Path) -> Vec<ModEntry> {
    panic!("the pinned Rust comparison requires a system-allocator host");
}

fn packaged(work: &Path, dedicated: bool) -> Vec<ModEntry> {
    let libraries = std::env::var_os("HORIZON_ABI_SIDED").expect("the two compiled guests");
    let libraries: Vec<_> = std::env::split_paths(&libraries).collect();
    assert_eq!(libraries.len(), SIDES.len());
    let mut paths: Vec<_> = SIDES
        .iter()
        .zip(libraries)
        .map(|((id, _, manifest), library)| {
            package(
                work,
                &format!("{id}.hmod"),
                manifest,
                &fs::read(library).unwrap(),
            )
        })
        .collect();
    if dedicated {
        let client = std::env::var_os("HORIZON_ABI_PROBE").unwrap();
        let manifest =
            include_str!("../../../../horizon-mod-native-bridge/examples/shared/package.toml");
        paths.insert(
            0,
            package(work, "client.hmod", manifest, &fs::read(client).unwrap()),
        );
    }
    let mut native = Runtime::default();
    let mut mods = Vec::new();
    let game = work.join("game");
    let side = if dedicated {
        Side::Server
    } else {
        Side::Client
    };
    let installed = install_paths(
        &std::env::join_paths(paths).unwrap(),
        side,
        &game,
        &mut native,
        &mut mods,
    )
    .unwrap();
    if dedicated {
        let [(id, why)] = &installed.refused[..] else {
            panic!(
                "exactly the client package must be refused: {:?}",
                installed.refused
            )
        };
        assert_eq!(id, "bridge_package");
        assert!(why.contains("client-only native mod"), "{why}");
        native.refuse(std::slice::from_ref(id));
        mods.retain(|entry| entry.fields().id != id);
    } else {
        assert!(installed.refused.is_empty(), "{:?}", installed.refused);
    }
    expected_built(native.built());
    mods
}

fn save(game: &mut Game, directory: &Path, expected: [u32; 2], trace: &mut Vec<String>) {
    mod_api::dispatch_player_save_to_file(game, PLAYER, NAME, directory);
    for ((id, _, _), value) in SIDES.iter().zip(expected) {
        // Independent fixture path & expected bytes; don't use the mod's filename helper.
        let path = directory.join(format!("00aabbcc-ddee-1122-3344-5566778899ff.{id}"));
        let body = fs::read_to_string(path).unwrap();
        assert_eq!(body, format!("{value}:{NAME}"));
        trace.push(format!("saved {id}: {body}"));
    }
}

fn reply(
    receiver: &PayloadReceiver,
    id: &str,
    delta: u32,
    expected: u32,
    trace: &mut Vec<String>,
) -> PayloadBytes {
    let mut context = Connection::new(PayloadDirection::ToServer);
    // A failed decode must have no side effect or reply.
    assert_eq!(
        receiver.handle(PayloadBytes(vec![1, 2, 3]), &mut context),
        Err(PayloadHandleError::Failed("expected four bytes".into()))
    );
    assert!(context.replies.is_empty());
    receiver
        .handle(PayloadBytes(delta.to_le_bytes().to_vec()), &mut context)
        .unwrap();
    let [(channel, body)] = context.replies.as_slice() else {
        panic!("exactly one queued reply: {:?}", context.replies);
    };
    assert_eq!(channel.0, format!("{id}:counter"));
    assert_eq!(body.0, expected.to_le_bytes());
    trace.push(format!("reply {id}: {expected}"));
    body.clone()
}

fn render(game: &Game, expected_cancel: bool, trace: &mut Vec<String>) {
    let mut cancel = false;
    mod_api::dispatch_render_frame(game, &mut cancel);
    assert_eq!(cancel, expected_cancel);
    trace.push(format!("render cancelled={cancel}"));
}

fn reload(game: &Game, malformed: bool, trace: &mut Vec<String>) {
    use api::reload::*;
    let phase = api::PhaseOwner::scope(api::ModPhase::World);
    let _reload = phase.reloading().unwrap();
    let mut registry = ServerListenerRegistry::new();
    mod_api::dispatch_add_server_reload_listeners(game, &mut registry);
    let listeners = registry.finish().unwrap().listeners;
    let owners = listeners.iter().filter_map(|l| l.owner).collect::<Vec<_>>();
    assert_eq!(owners, SIDES.map(|(id, _, _)| id));
    let files = BTreeMap::from([
        (
            Identifier::parse("sided_server:counter").unwrap(),
            b"555".to_vec(),
        ),
        (
            Identifier::parse("sided_both:counter").unwrap(),
            if malformed {
                b"invalid".to_vec()
            } else {
                b"777".to_vec()
            },
        ),
    ]);
    // The ordinary reload uses a worker for prepare and its owning thread for apply.
    let prepared = std::thread::scope(|threads| {
        threads
            .spawn(|| {
                let _world = api::PhaseOwner::scope(api::ModPhase::World);
                let context = ServerReloadContext::new(ReloadFiles::new(files));
                listeners
                    .iter()
                    .map(|listener| listener.listener.prepare(&context))
                    .collect::<std::result::Result<Vec<_>, _>>()
            })
            .join()
            .unwrap()
    });
    if malformed {
        let error = prepared
            .err()
            .expect("malformed resource must refuse the reload");
        assert!(error.to_string().contains("expected a counter"), "{error}");
        trace.push("reload refused".into());
    } else {
        prepared.unwrap().iter().for_each(|apply| apply.apply());
        trace.push("reload applied".into());
    }
}

fn child(work: &Path, dedicated: bool, abi: bool) -> Vec<String> {
    api::initialize().unwrap();
    api::mark_game_thread();
    fs::create_dir_all(work).unwrap();
    let mods = if abi {
        packaged(work, dedicated)
    } else {
        pinned(work)
    };
    assert_eq!(
        mods.iter().map(|m| m.fields().id).collect::<Vec<_>>(),
        SIDES.map(|(id, _, _)| id)
    );
    let packages: Vec<_> = SIDES
        .iter()
        .map(|(id, side, _)| {
            PackageInfo::new(
                (*id).into(),
                "1.0.0".into(),
                PackageKind::Code,
                *side,
                vec![(*id).into()],
                vec![],
            )
        })
        .collect();
    initialize(&packages);
    api::install(mods.into());
    api::install_packages(&packages, &[]);
    let schema = api::RuleSchema {
        category: &|_| false,
        position: &|_| None,
        rule_count: 0,
    };
    {
        let _phase = api::PhaseOwner::scope(api::ModPhase::Registration);
        api::install_parts(api::mods(), &schema, |_| false).unwrap();
    }
    // This is the engine's real server-only mod validation, not just the declared side bit.
    assert_eq!(api::client_requirement("sided_server"), None);
    assert!(
        api::client_requirement("sided_both")
            .is_some_and(|reason| reason.starts_with("listens to the client hook "))
    );
    let table = installed_payloads().expect("payload registration");
    let channels = table.raw_channels().collect::<Vec<_>>();
    assert_eq!(channels, ["sided_server:counter"]);
    let declarations = table.declarations().collect::<Vec<_>>();
    let [declaration] = declarations.as_slice() else {
        panic!("one negotiated channel")
    };
    assert_eq!(declaration.id.0, "sided_both:counter");
    assert_eq!(declaration.version, "1");
    assert_eq!(declaration.direction, PayloadDirection::Bidirectional);
    assert_eq!(declaration.protocol, PayloadProtocol::Play);
    table.validate_client_handlers().unwrap();
    let server = table.raw_receivers("sided_server:counter");
    assert_eq!(server.len(), 1);
    let both = table
        .handler(
            "sided_both:counter",
            PayloadProtocol::Play,
            PayloadDirection::ToServer,
        )
        .unwrap();
    let client = table
        .handler(
            "sided_both:counter",
            PayloadProtocol::Play,
            PayloadDirection::ToClient,
        )
        .unwrap();
    assert_eq!(
        (server[0].owner(), both.owner(), client.owner()),
        ("sided_server", "sided_both", "sided_both")
    );
    assert_eq!(server[0].thread, HandlerThread::Main);
    assert_eq!(both.thread, HandlerThread::Main);
    assert_eq!(client.thread, HandlerThread::Main);

    let mut trace = vec!["registered raw and bidirectional payloads".into()];
    let mut game = Game(HudMode::NoHud);
    if !dedicated {
        let _setup = api::PhaseOwner::scope(api::ModPhase::Setup);
        mod_api::dispatch_client_setup(&mut game);
        assert_eq!(game.0, HudMode::AllVisible);
        trace.push("client HUD visible".into());
    }
    let _world = api::PhaseOwner::scope(api::ModPhase::World);
    let start = if dedicated { 100 } else { 200 };
    let directory = work.join("players");
    fs::create_dir_all(&directory).unwrap();
    mod_api::dispatch_server_started(&mut game, dedicated);
    if !dedicated {
        render(&game, true, &mut trace);
    }
    reply(&server[0], "sided_server", 7, start + 7, &mut trace);
    let body = reply(&both, "sided_both", 11, start + 11, &mut trace);
    if !dedicated {
        let mut context = Connection::new(PayloadDirection::ToClient);
        client.handle(body, &mut context).unwrap();
        assert!(context.replies.is_empty());
        render(&game, false, &mut trace);
        game.0 = HudMode::NoHud;
        render(&game, true, &mut trace);
    }
    save(&mut game, &directory, [start + 7, start + 11], &mut trace);

    mod_api::dispatch_server_stopping(&mut game, dedicated);
    save(
        &mut game,
        &directory,
        [start + 1007, start + 1011],
        &mut trace,
    );
    // Reopening resets live state first; the player load must restore from disk.
    mod_api::dispatch_server_started(&mut game, dedicated);
    reply(&server[0], "sided_server", 0, start, &mut trace);
    reply(&both, "sided_both", 0, start, &mut trace);
    mod_api::dispatch_player_load_from_file(&mut game, PLAYER, NAME, &directory);
    reply(&server[0], "sided_server", 5, start + 1012, &mut trace);
    reply(&both, "sided_both", 6, start + 1017, &mut trace);
    reload(&game, true, &mut trace);
    save(
        &mut game,
        &directory,
        [start + 1012, start + 1017],
        &mut trace,
    );
    reload(&game, false, &mut trace);
    save(&mut game, &directory, [555, 777], &mut trace);
    mod_api::dispatch_server_stopping(&mut game, dedicated);
    save(&mut game, &directory, [1555, 1777], &mut trace);
    assert!(SIDES.iter().all(|(id, _, _)| !stopped(id)));
    trace
}

#[test]
#[ignore = "needs sided server/both compiled guests; run native_abi_package.py for the matching pinned control too"]
fn server_and_both_packages_behave_as_expected() {
    const MODE: &str = "HORIZON_ABI_SIDED_CHILD";
    const TRACE: &str = "HORIZON_ABI_SIDED_TRACE";
    if let Ok(mode) = std::env::var(MODE) {
        let (abi, dedicated) = match mode.as_str() {
            "abi-dedicated" => (true, true),
            #[cfg(feature = "system-allocator")]
            "pinned-dedicated" => (false, true),
            "abi-integrated" => (true, false),
            #[cfg(feature = "system-allocator")]
            "pinned-integrated" => (false, false),
            _ => panic!("unknown or allocator-incompatible sided fixture mode {mode}"),
        };
        let output = std::path::PathBuf::from(std::env::var_os(TRACE).unwrap());
        let work = output.with_extension("work");
        let trace = child(&work, dedicated, abi);
        fs::write(output, serde_json::to_vec(&trace).unwrap()).unwrap();
        return;
    }

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch =
        std::env::temp_dir().join(format!("horizon-abi-sided-{}-{nonce}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let exe = std::env::current_exe().unwrap();
    let run = |route: &str, side: &str| {
        let mode = format!("{route}-{side}");
        let trace = scratch.join(format!("{mode}.json"));
        let result = Command::new(&exe)
            .args([
                "--ignored",
                "--exact",
                "native_c::package::sided_tests::server_and_both_packages_behave_as_expected",
                "--nocapture",
            ])
            .env(MODE, &mode)
            .env(TRACE, &trace)
            .env("RUST_MIN_STACK", "33554432")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{mode}: {:?}\n{}\n{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Vec<String>>(&fs::read(trace).unwrap()).unwrap()
    };
    for side in ["dedicated", "integrated"] {
        let abi = run("abi", side);
        // Each child independently checks the expected values in child(), not
        // just its trace. The ordinary host never loads a pinned Rust library.
        #[cfg(not(feature = "system-allocator"))]
        eprintln!(
            "{side}: {} verified ABI observations (game allocator)",
            abi.len()
        );
        #[cfg(feature = "system-allocator")]
        {
            let direct = run("pinned", side);
            assert_eq!(abi, direct, "{side}");
            eprintln!(
                "{side}: {} matched observations (system allocator)",
                abi.len()
            );
        }
    }
    fs::remove_dir_all(&scratch).unwrap();
}
