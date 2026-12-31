//! Run the ignored test with `python tools/native_abi_package.py`, which builds the library.
use super::*;
use horizon_mod_package::abi::pack_to;
use mod_api::HudMode;
use std::{collections::BTreeMap, path::PathBuf};

const MANIFEST: &str =
    include_str!("../../../../horizon-mod-native-bridge/examples/shared/package.toml");

struct SetupHost(HudMode, std::cell::Cell<u32>);
impl mod_api::Host for SetupHost {}
mod_api::impl_host_areas!(SetupHost);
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
    let libraries = BTreeMap::from([(bridge::TARGET.to_owned(), library.to_vec())]);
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
    let mut native = Runtime::default();
    let mut mods = Vec::new();

    // Refused before the library runs: nothing is loaded, and what is added hears nothing.
    let server = MANIFEST.replace("side = \"client\"", "side = \"both\"");
    let path = package(&project, "server.hmod", &server, &library);
    let (id, why) = install(&path, &game, &mut native, &mut mods)
        .unwrap()
        .unwrap();
    assert!(
        id == "bridge_package" && why.contains("side = \"client\""),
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
    let (_, why) = install(&path, &game, &mut native, &mut mods)
        .unwrap()
        .unwrap();
    assert!(why.contains("descriptor mismatch"), "{why}");
    assert_eq!(subscribed(&mods), 0);
    (native, mods) = Default::default();

    let path = package(&project, "probe.hmod", MANIFEST, &library);
    let refused = install(&path, &game, &mut native, &mut mods).unwrap();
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

    let error = install(&path, &game, &mut native, &mut mods).unwrap_err();
    assert!(error.to_string().contains("installed twice"), "{error}");
    let _ = fs::remove_dir_all(&scratch);
}
