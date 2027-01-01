//! Run the ignored test too with `python tools/native_abi_package.py`, which builds the library.
use super::*;
use horizon_mod_package::abi::pack_to;
use mod_api::{ClientTickPostEvent, HudMode};
use std::{collections::BTreeMap, path::PathBuf};

const MANIFEST: &str =
    include_str!("../../../../horizon-mod-native-bridge/examples/shared/package.toml");

struct SetupHost(HudMode, std::cell::Cell<u32>);
impl mod_api::Host for SetupHost {
    fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
        Some(mod_api::__private::backend_ref(self))
    }
}
mod_api::impl_host_areas!(SetupHost);
impl mod_api::Backend for SetupHost {}
mod_api::impl_backend_areas!(SetupHost, except(entities, keys));
impl mod_api::prelude::EntitiesBackend for SetupHost {
    fn entity_kind(&self, _: mod_api::EntityRef) -> Option<mod_api::EntityTypeKey> {
        mod_api::__private::resolved_entity_type_key("minecraft:pig")
    }
}
impl mod_api::prelude::KeysBackend for SetupHost {
    fn entity_type_key_id(&self, key: mod_api::EntityTypeKey) -> String {
        let id = mod_api::__private::entity_type_key_id(key).unwrap();
        SEEN.lock().unwrap().push(id.clone());
        id
    }
}
/// The profiler scopes the library opened and the entity types it asked about.
static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
impl ClientHost for SetupHost {}
mod_api::impl_client_host_areas!(SetupHost, except(client_view, client_input));
impl mod_api::prelude::ClientInputClientHost for SetupHost {
    fn clipboard_text(&self) -> Option<String> {
        self.1.set(self.1.get() + 1);
        Some("secret".into())
    }
    fn set_clipboard_text(&self, _: &str) -> bool {
        self.1.set(self.1.get() + 1);
        true
    }
}
impl mod_api::prelude::ClientViewClientHost for SetupHost {
    fn hud_mode(&self) -> HudMode {
        self.0
    }
    fn set_hud_mode(&mut self, hud: HudMode) {
        self.0 = hud;
    }
}

/// A `.hmod` of `library` in a new project folder.
pub(super) fn package(folder: &Path, name: &str, manifest: &str, library: &[u8]) -> PathBuf {
    let path = folder.join(name);
    let libraries = BTreeMap::from([(bridge::PACKAGE_TARGET.to_owned(), library.to_vec())]);
    pack_to(folder, manifest, &libraries, false, &path).unwrap();
    path
}

#[test]
#[ignore = "needs the compiled package_probe library in HORIZON_ABI_PROBE"]
fn a_packaged_library_runs_and_other_packages_are_refused() {
    // As `main_with` does first: without it no load phase allows a host call.
    mod_api::__private::initialize().unwrap();
    let library = std::env::var_os("HORIZON_ABI_PROBE").expect("HORIZON_ABI_PROBE");
    let library = fs::read(library).unwrap();
    let scratch = std::env::temp_dir().join(format!("horizon-abi-package-{}", std::process::id()));
    let project = scratch.join("project");
    fs::create_dir_all(&project).unwrap();
    let game = scratch.join("game");
    // A real library named as the other CPU's is refused when it is packed.
    let (other, _) = other_cpu();
    let wrong = BTreeMap::from([(other.to_owned(), library.clone())]);
    let output = project.join("mislabeled.hmod");
    assert!(matches!(
        pack_to(&project, MANIFEST, &wrong, false, &output),
        Err(horizon_mod_package::abi::AbiError::WrongFormat { target }) if target == other
    ));
    assert!(!output.exists());
    let mut native = Runtime::default();
    let mut mods = Vec::new();

    // Refused before the library runs: nothing is loaded, and what is added hears nothing.
    let path = package(&project, "client-on-server.hmod", MANIFEST, &library);
    let (id, why) = install(&path, Side::Server, &game, &mut native, &mut mods)
        .unwrap()
        .unwrap();
    assert!(
        id == "bridge_package" && why.contains("client-only native mod"),
        "{why}"
    );
    assert!(!game.exists());
    let subscribed = |mods: &[ModEntry]| {
        use mod_api::__private::game::Fields;
        mods[0].fields().hooks.subscribed().len()
    };
    assert_eq!(subscribed(&mods), 0);
    (native, mods) = Default::default();

    // A library compiled with another manifest is another mod's.
    let renamed = MANIFEST.replace("version = \"1.0.0\"", "version = \"1.0.1\"");
    // Loaders ignore bytes after the image. They make this a second file, so a second image:
    // one image takes one mod for the whole process.
    let second = [library.as_slice(), &[0]].concat();
    let path = package(&project, "renamed.hmod", &renamed, &second);
    let (_, why) = install(&path, Side::Client, &game, &mut native, &mut mods)
        .unwrap()
        .unwrap();
    assert!(why.contains("descriptor mismatch"), "{why}");
    assert_eq!(subscribed(&mods), 0);
    (native, mods) = Default::default();

    let path = package(&project, "probe.hmod", MANIFEST, &library);
    let refused = install(&path, Side::Client, &game, &mut native, &mut mods).unwrap();
    assert_eq!(refused, None);
    assert_eq!(native.built()[0].id, "bridge_package");
    assert_eq!(native.packages()[0].path, path);

    let mut host = SetupHost(HudMode::NoHud, Default::default());
    {
        use mod_api::__private::game::Fields;
        let _setup = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Setup);
        mods[0]
            .fields()
            .hooks
            .client_setup(&mut host, &mut ClientSetupEvent {});
    }
    assert_eq!(host.0, HudMode::AllVisible);
    // The probe tries both clipboard calls, and its manifest asks for neither.
    assert_eq!(host.1.get(), 0);

    // The library has no entity types and no profiler of its own: it carries the game's key back,
    // which the game checks, and its scope is the game's.
    mod_api::__private::resolve_entity_types(["minecraft:cow", "minecraft:pig"]).unwrap();
    mod_api::__private::install_profile_spans(
        || true,
        |name| {
            SEEN.lock().unwrap().push(name.to_owned());
            Box::new(())
        },
    );
    {
        use mod_api::__private::game::Fields;
        let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        (mods[0].fields().hooks).client_tick_post(&mut host, &mut ClientTickPostEvent {});
    }
    assert_eq!(*SEEN.lock().unwrap(), ["package_probe", "minecraft:pig"]);

    let error = install(&path, Side::Client, &game, &mut native, &mut mods).unwrap_err();
    assert!(error.to_string().contains("installed twice"), "{error}");
    let _ = fs::remove_dir_all(&scratch);
}

/// The other CPU's name for this system, and its number in a library's header.
fn other_cpu() -> (&'static str, u32) {
    match bridge::PACKAGE_TARGET {
        "aarch64-pc-windows-msvc" => ("x86_64-pc-windows-msvc", 0x8664_u32),
        "x86_64-pc-windows-msvc" => ("aarch64-pc-windows-msvc", 0xaa64),
        "aarch64-unknown-linux-gnu" => ("x86_64-unknown-linux-gnu", 62),
        "x86_64-unknown-linux-gnu" => ("aarch64-unknown-linux-gnu", 183),
        "aarch64-apple-darwin" => ("x86_64-apple-darwin", 0x0100_0007),
        "x86_64-apple-darwin" => ("aarch64-apple-darwin", 0x0100_000c),
        target => panic!("no opposite CPU fixture for {target}"),
    }
}

// Exercise the real package loader on native ARM64 as well as x64. A process cannot
// load a library built for the other CPU even where the OS can emulate that CPU.
#[test]
fn a_package_for_the_other_cpu_is_refused_before_loading() {
    let (other, machine) = other_cpu();
    let scratch =
        std::env::temp_dir().join(format!("horizon-abi-other-cpu-{}", std::process::id()));
    let project = scratch.join("project");
    let game = scratch.join("game");
    fs::create_dir_all(&project).unwrap();
    let output = scratch.join("wrong.hmod");

    // A header is enough to make a package for the other CPU. No system loader may see
    // this image: the current game's target is absent from the package's library list.
    let mut header = vec![0; 96];
    if cfg!(windows) {
        header[..2].copy_from_slice(b"MZ");
        header[60] = 64;
        header[64..68].copy_from_slice(b"PE\0\0");
        header[68..70].copy_from_slice(&(machine as u16).to_le_bytes());
        header[86..90].copy_from_slice(b"\0\x20\x0b\x02");
    } else if cfg!(target_os = "macos") {
        // MH_MAGIC_64, MH_DYLIB, one LC_CODE_SIGNATURE command.
        for (word, value) in [
            (0, 0xfeed_facf),
            (4, machine),
            (12, 6),
            (16, 1),
            (20, 16),
            (32, 0x1d),
            (36, 16),
        ] {
            header[word..word + 4].copy_from_slice(&value.to_le_bytes());
        }
    } else {
        header[..6].copy_from_slice(b"\x7fELF\x02\x01");
        header[16] = 3;
        header[18..20].copy_from_slice(&(machine as u16).to_le_bytes());
    }
    let other_only = BTreeMap::from([(other.to_owned(), header)]);
    pack_to(&project, MANIFEST, &other_only, false, &output).unwrap();
    let mut native = Runtime::default();
    let mut mods = Vec::new();
    let (id, why) = install(&output, Side::Client, &game, &mut native, &mut mods)
        .unwrap()
        .unwrap();
    assert_eq!(id, "bridge_package");
    assert_eq!(
        why,
        format!(
            "the mod has no library for this platform ({}); it has {other}",
            bridge::PACKAGE_TARGET
        )
    );
    assert!(!game.exists(), "a refused library must not be extracted");
    use mod_api::__private::game::Fields;
    assert!(mods[0].fields().hooks.subscribed().is_empty());
    let _ = fs::remove_dir_all(&scratch);
}
