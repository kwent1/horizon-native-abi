//! Exact-build dedicated-server publication/admission.
//! The SDK role identifies the executable, not the package's declared networking side:
//! server-only packages run inside an integrated client too, using its *client* SDK.
use super::{library_record, prebuilt, ready, rust_toolchain, Bundle, Target, Toolchain};
use crate::i18n::{tr, trf};
use horizon_platform::mod_package::{
    manifest,
    prebuilt::{Build, ServerBinding, Side, SERVER_PROFILE, SERVER_RECORD_VERSION, SERVER_TARGETS},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub(super) fn sdk_side(target: Target) -> Side {
    match target {
        Target::Client => Side::Client,
        Target::Server => Side::Server,
    }
}

/// An API-only author must still verify the complete pinned server SDK inventory.
/// On the compiler-free player path, do not fetch the unused engine slice.
pub(super) fn sdk_route(route: prebuilt::Route, server_author: bool) -> prebuilt::Route {
    if server_author && route == prebuilt::Route::Api {
        prebuilt::Route::Engine
    } else {
        route
    }
}

/// An explicit server source is user-owned, unlike the disposable incoming
/// snapshot. Never clear incoming if the supplied source overlaps it.
pub(super) fn check_input_path(source: &Path, incoming: &Path) -> Result<(), String> {
    let Ok(source) = source.canonicalize() else {
        return Ok(());
    };
    let slot = incoming
        .parent()
        .ok_or("missing private snapshot parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(
            incoming
                .file_name()
                .ok_or("missing private snapshot name")?,
        );
    let overlaps = |other: &Path| source.starts_with(other) || other.starts_with(&source);
    if overlaps(&slot)
        || incoming
            .canonicalize()
            .is_ok_and(|actual| overlaps(&actual))
    {
        return Err(tr(
            "Choose native server input outside the launcher's private build snapshot.",
        )
        .into());
    }
    Ok(())
}

pub(super) fn check_manifest_sides(mods: &[Bundle]) -> Result<(), String> {
    mods.iter()
        .try_for_each(|bundle| check_manifest_side(&bundle.manifest))
}

/// The manifest side is independent of the two SDK artifact roles. BothOptional
/// is usable on either side without imposing a network requirement on peers.
pub(super) fn check_manifest_side(manifest: &manifest::Manifest) -> Result<(), String> {
    if manifest.side == manifest::Side::Client {
        return Err(trf(
            "Native mod {mod} is client-only and cannot be used on a dedicated server.",
            &[("mod", &manifest.id)],
        ));
    }
    Ok(())
}

fn host_target() -> Result<&'static str, String> {
    let host = rust_toolchain::host()
        .ok_or_else(|| tr("There is no native mod SDK for this computer.").to_owned())?;
    if !SERVER_TARGETS.contains(&host.target) {
        return Err(tr(
            "Exact-build dedicated server packages are not supported on this platform.",
        )
        .into());
    }
    Ok(host.target)
}

pub(super) fn check_host() -> Result<(), String> {
    host_target().map(drop)
}

/// Commit the actual staged author inputs after any legitimate SDK rename,
/// before a compiler or build script runs. Never bless a changed source by
/// computing its package record only after compilation.
pub(super) struct AuthorInputs(BTreeMap<String, String>);

impl AuthorInputs {
    pub(super) fn capture(mods: &[Bundle]) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        for bundle in mods {
            let package = super::package::checked_files(bundle)?;
            let digest = super::digest(
                package
                    .iter()
                    .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
            );
            if files.insert(bundle.manifest.id.clone(), digest).is_some() {
                return Err(tr("Duplicate native server author input.").into());
            }
        }
        Ok(Self(files))
    }

    pub(super) fn verify(&self, mods: &[Bundle]) -> Result<(), String> {
        let actual = Self::capture(mods)?;
        if actual.0 != self.0 {
            return Err(tr("The dedicated server author's source or retained package files changed during compilation.").into());
        }
        Ok(())
    }
}

/// The actual pinned server SDK identity. The whole signed/verified record is hashed,
/// including its rustflags, exact runtime/compiler input inventory and server feature list.
/// The publisher also checks the managed compiler itself; player admission never runs Rust.
#[derive(serde::Deserialize)]
struct RuntimeSlices {
    runtime: Vec<String>,
}

#[derive(serde::Deserialize)]
pub(super) struct Sdk {
    package_format: u32,
    commit: String,
    target: String,
    side: Side,
    profile: String,
    rustc: String,
    files: BTreeMap<String, String>,
    slices: RuntimeSlices,
}

impl Sdk {
    pub(super) fn read(
        game: &prebuilt::Package,
        revision: &str,
        sdk_sha256: &str,
    ) -> Result<Self, String> {
        ready::check_sdk_runtime_path(game)?;
        let body = fs::read(game.runtime.join(prebuilt::IDENTITY)).map_err(|e| e.to_string())?;
        Self::from_record(
            &body,
            revision,
            host_target()?,
            rust_toolchain::VERSION,
            sdk_sha256,
        )
    }

    fn from_record(
        bytes: &[u8],
        revision: &str,
        host: &str,
        release: &str,
        sdk_sha256: &str,
    ) -> Result<Self, String> {
        if format!("{:x}", Sha256::digest(bytes)) != sdk_sha256 {
            return Err(
                tr("The dedicated server SDK record changed. Reinstall the correct SDK.").into(),
            );
        }
        let sdk: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if sdk.package_format != horizon_platform::mod_package::sdk::PACKAGE_FORMAT
            || sdk.commit != revision
            || sdk.target != host
            || sdk.side != Side::Server
            || sdk.profile != SERVER_PROFILE
            || !sdk
                .rustc
                .lines()
                .any(|line| line == format!("release: {release}"))
            || !sdk
                .rustc
                .lines()
                .any(|line| line == format!("host: {host}"))
            || sdk.rustc.trim() != sdk.rustc
        {
            return Err(tr("The SDK is not the exact optimized dedicated server build for this game and Rust toolchain.").into());
        }
        Ok(sdk)
    }

    pub(super) fn target(&self) -> &str {
        &self.target
    }

    /// A provisional author binding. The publisher fills the per-mod retained
    /// file digest before writing or validating the package's v3 record.
    pub(super) fn binding(&self) -> ServerBinding {
        ServerBinding {
            rustc: self.rustc.clone(),
            profile: self.profile.clone(),
            retained_sha256: String::new(),
        }
    }

    pub(super) fn matches(&self, build: &Build) -> bool {
        build.version == SERVER_RECORD_VERSION
            && build.side() == Side::Server
            && build.horizon == self.commit
            && build.target == self.target
            && build.server.as_ref().is_some_and(|binding| {
                binding.rustc == self.rustc && binding.profile == self.profile
            })
    }

    /// The executable is renamed and the SDK shared libraries are flattened by
    /// installation. Bind the actual staged copies to the same pinned digest
    /// map, without trusting the time-of-check hashes of a mutable cache.
    pub(super) fn staged_runtime_files(
        &self,
        game: &prebuilt::Package,
        executable: &Path,
        libraries: &[PathBuf],
    ) -> Result<BTreeMap<String, String>, String> {
        let executable_name = format!("bin/{}", Target::Client.binary());
        let expected: BTreeSet<_> = self
            .slices
            .runtime
            .iter()
            .filter(|name| {
                name.as_str() == executable_name
                    || (name.starts_with("deps/")
                        && [".so", ".dll", ".dylib"]
                            .iter()
                            .any(|suffix| name.ends_with(suffix)))
            })
            .cloned()
            .collect();
        if !expected.contains(&executable_name) || expected.len() < 2 {
            return Err("the pinned dedicated SDK runtime inventory is incomplete".into());
        }
        let mut staged = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut actual = BTreeSet::new();
        for (image, destination) in std::iter::once((executable, Target::Server.binary())).chain(
            libraries.iter().map(|path| {
                (
                    path.as_path(),
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                        .to_owned(),
                )
            }),
        ) {
            let relative = image
                .strip_prefix(&game.runtime)
                .map_err(|_| "invalid server SDK runtime path")?;
            let name = relative
                .components()
                .map(|component| match component {
                    Component::Normal(name) => name.to_str().ok_or("invalid server SDK file name"),
                    _ => Err("invalid server SDK runtime path"),
                })
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            if !actual.insert(name.clone()) {
                return Err(format!("duplicate dedicated SDK runtime input {name}"));
            }
            let hash = self
                .files
                .get(&name)
                .ok_or_else(|| format!("unlisted server SDK runtime file {name}"))?;
            if destination.is_empty() || !names.insert(destination.to_ascii_lowercase()) {
                return Err(format!("duplicate server SDK runtime file {destination}"));
            }
            staged.insert(destination, hash.clone());
        }
        if actual != expected {
            return Err(
                "the selected dedicated SDK runtime files differ from its pinned inventory".into(),
            );
        }
        Ok(staged)
    }

    /// Publication, unlike playback, runs the exact managed compiler against the
    /// complete SDK. Verify all actual input bytes, including slices not needed by
    /// a player, and the full compiler identity before/after author tooling.
    pub(super) fn verify_author(
        &self,
        game: &prebuilt::Package,
        sdk_sha256: &str,
        rust: &Toolchain,
    ) -> Result<(), String> {
        ready::check_sdk_runtime_path(game)?;
        if library_record::sha256(&game.runtime.join(prebuilt::IDENTITY))? != sdk_sha256 {
            return Err(
                tr("The dedicated server SDK record changed. Reinstall the correct SDK.").into(),
            );
        }
        ready::group_pack::verify_sdk_files(game, sdk_sha256, &self.files)?;
        let actual = rust
            .command(&rust.rustc())
            .arg("-vV")
            .output()
            .map_err(|e| e.to_string())?;
        let actual_text = String::from_utf8(actual.stdout).map_err(|e| e.to_string())?;
        if !actual.status.success() || actual_text.replace("\r\n", "\n").trim() != self.rustc {
            return Err(tr(
                "The author's compiler differs from the exact dedicated server SDK compiler.",
            )
            .into());
        }
        Ok(())
    }
}

/// Verify the final ordinary staged copies before exposing the installation or
/// exporting it; no existing version is trusted or changed until they all match.
pub(super) fn verify_staged_runtime(
    directory: &Path,
    files: &BTreeMap<String, String>,
) -> Result<(), String> {
    if !files.contains_key(&Target::Server.binary()) || files.len() < 2 {
        return Err("the exact dedicated server SDK runtime inventory is incomplete".into());
    }
    verify_flat_files(directory, files)
}

fn verify_flat_files(directory: &Path, files: &BTreeMap<String, String>) -> Result<(), String> {
    for (name, expected) in files {
        if name.is_empty()
            || name.contains(['/', '\\'])
            || Path::new(name).file_name().and_then(|name| name.to_str()) != Some(name.as_str())
        {
            return Err("invalid staged dedicated server SDK runtime file name".into());
        }
        let path = directory.join(name);
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_file()
            || crate::native_cache::linked(&meta)
            || library_record::sha256(&path)? != *expected
        {
            return Err(format!(
                "staged dedicated server SDK runtime file {name} changed"
            ));
        }
    }
    Ok(())
}

/// An exact dedicated export is copied again from its verified managed installation.
/// The original expected record is owned by the pipeline, not recovered from
/// mutable cache bytes. Recheck the external stage's record, executable, SDK
/// and mod images, descriptors and retained package files before publication.
pub(super) fn verify_exported(
    directory: &Path,
    expected: &serde_json::Value,
) -> Result<(), String> {
    fn ordinary_dir(path: &Path) -> Result<(), String> {
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_dir() || crate::native_cache::linked(&meta) {
            return Err("linked or invalid staged server directory".into());
        }
        Ok(())
    }

    ordinary_dir(directory)?;
    let record_path = directory.join("native-mods.json");
    let meta = record_path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || crate::native_cache::linked(&meta) {
        return Err("linked or invalid staged dedicated server record".into());
    }
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&record_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let rows: Vec<library_record::Library> = serde_json::from_value(
        record
            .as_object_mut()
            .and_then(|record| record.remove("libraries"))
            .ok_or("missing staged dedicated server library descriptors")?,
    )
    .map_err(|e| e.to_string())?;
    if &record != expected || expected["target"] != "server" || expected["route"] != "ready" {
        return Err(
            "the final dedicated server record differs from the verified installation".into(),
        );
    }
    if directory
        .join(Target::Client.binary())
        .symlink_metadata()
        .is_ok()
    {
        return Err("the final dedicated server export contains a client executable".into());
    }
    let sdk: BTreeMap<String, String> =
        serde_json::from_value(expected["ready_server_sdk_files"].clone())
            .map_err(|e| e.to_string())?;
    verify_staged_runtime(directory, &sdk)?;
    let images: BTreeMap<String, String> =
        serde_json::from_value(expected["ready_group_files"].clone()).map_err(|e| e.to_string())?;
    verify_flat_files(directory, &images)?;
    let descriptors: BTreeMap<String, library_record::Library> =
        serde_json::from_value(expected["ready_group_rows"].clone()).map_err(|e| e.to_string())?;
    let count = rows.len();
    let actual: BTreeMap<String, library_record::Library> = rows
        .into_iter()
        .map(|row| (row.file.clone(), row))
        .collect();
    if actual.len() != count
        || actual != descriptors
        || descriptors
            .iter()
            .any(|(name, row)| images.get(name) != Some(&row.sha256))
    {
        return Err(
            "the final dedicated server descriptor inventory differs from the verified images"
                .into(),
        );
    }

    let retained: BTreeMap<String, String> =
        serde_json::from_value(expected["ready_group_retained"].clone())
            .map_err(|e| e.to_string())?;
    if retained.is_empty() {
        return Err("the final dedicated server export has no committed mod packages".into());
    }
    let native = directory.join(horizon_platform::mod_package::mod_list::NATIVE_DIR);
    ordinary_dir(&native)?;
    let mut seen = BTreeSet::new();
    for entry in fs::read_dir(&native).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let id = entry
            .file_name()
            .into_string()
            .map_err(|_| "invalid staged mod id")?;
        let digest = retained
            .get(&id)
            .ok_or_else(|| format!("unexpected exported server mod {id}"))?;
        let path = entry.path();
        ordinary_dir(&path)?;
        let package = horizon_platform::mod_package::Package::read(&path)?;
        if package.manifest.id != id {
            return Err(format!(
                "the exported native package {id} is of another mod"
            ));
        }
        let bundle = Bundle {
            manifest: package.manifest,
            dir: path,
        };
        if ready::retained_digest(&super::package::checked_files(&bundle)?) != *digest {
            return Err(format!("retained exported server mod {id} changed"));
        }
        seen.insert(id);
    }
    if seen.len() != retained.len() {
        return Err("the final dedicated server export is missing a committed native mod".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const TRIPLE: &str = "x86_64-unknown-linux-gnu";
    const RUST: &str = "1.99.1";

    fn record() -> serde_json::Value {
        serde_json::json!({
            "package_format": horizon_platform::mod_package::sdk::PACKAGE_FORMAT,
            "commit": "a".repeat(40),
            "target": TRIPLE,
            "side": "server",
            "profile": "release",
            "rustc": format!("rustc {RUST} (0123 2026-01-01)\nbinary: rustc\ncommit-hash: 0123\ncommit-date: 2026-01-01\nhost: {TRIPLE}\nrelease: {RUST}\nLLVM version: 21.1.0"),
            "files": {
                (format!("bin/{}", Target::Client.binary())): "d".repeat(64),
                "deps/libgame.so": "e".repeat(64),
            },
            "slices": {"runtime": [format!("bin/{}", Target::Client.binary()), "deps/libgame.so"]},
        })
    }

    fn parse(value: serde_json::Value) -> Result<Sdk, String> {
        let bytes = serde_json::to_vec(&value).unwrap();
        Sdk::from_record(
            &bytes,
            &"a".repeat(40),
            TRIPLE,
            RUST,
            &format!("{:x}", Sha256::digest(&bytes)),
        )
    }

    #[test]
    fn api_only_server_author_checks_all_sdk_slices_but_player_does_not_fetch_engine() {
        use prebuilt::Route;
        assert_eq!(sdk_route(Route::Api, true), Route::Engine);
        assert_eq!(sdk_route(Route::Api, false), Route::Api);
        assert_eq!(sdk_route(Route::Engine, true), Route::Engine);
        assert_eq!(sdk_route(Route::Registry, true), Route::Registry);
    }

    #[test]
    fn staged_sdk_images_match_the_same_pinned_runtime_inventory() {
        let sdk = parse(record()).unwrap();
        let game = prebuilt::Package {
            runtime: PathBuf::from("runtime"),
            api: PathBuf::from("api"),
            engine: PathBuf::from("engine"),
        };
        let executable = game.runtime.join("bin").join(Target::Client.binary());
        let lib = game.runtime.join("deps/libgame.so");
        assert!(sdk.staged_runtime_files(&game, &executable, &[]).is_err());
        let staged = sdk
            .staged_runtime_files(&game, &executable, &[lib.clone()])
            .unwrap();
        assert_eq!(staged[&Target::Server.binary()], "d".repeat(64));
        assert_eq!(staged["libgame.so"], "e".repeat(64));
        assert!(sdk
            .staged_runtime_files(&game, &executable, &[lib.clone(), lib])
            .is_err());
    }

    #[test]
    fn explicit_server_input_cannot_overlap_disposable_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let incoming = temp.path().join("mods.incoming");
        fs::create_dir(&incoming).unwrap();
        let source = incoming.join("provided.hmod");
        fs::write(&source, b"user-owned source").unwrap();
        assert!(check_input_path(&source, &incoming).is_err());
        assert!(check_input_path(temp.path(), &incoming).is_err());
        let outside = temp.path().join("outside.hmod");
        fs::write(&outside, b"outside").unwrap();
        assert!(check_input_path(&outside, &incoming).is_ok());
        assert_eq!(fs::read(source).unwrap(), b"user-owned source");
    }

    #[test]
    fn exact_server_sdk_identity_not_client_or_another_profile_or_build() {
        let sdk = parse(record()).unwrap();
        assert_eq!(sdk.binding().profile, "release");
        for (key, other) in [
            ("side", "client"),
            ("profile", "debug"),
            ("commit", "bbbb"),
            ("target", "x86_64-pc-windows-gnu"),
            ("rustc", "rustc 1.99.1"),
        ] {
            let mut value = record();
            value[key] = other.into();
            assert!(parse(value).is_err(), "{key}");
        }
        let bytes = serde_json::to_vec(&record()).unwrap();
        assert!(Sdk::from_record(&bytes, &"a".repeat(40), TRIPLE, RUST, &"0".repeat(64)).is_err());
    }

    #[test]
    fn selecting_server_requires_full_compiler_binding_not_just_release() {
        let sdk = parse(record()).unwrap();
        let hash = "d".repeat(64);
        let mut build = Build {
            version: SERVER_RECORD_VERSION,
            id: "example".into(),
            mod_version: "1.0.0".into(),
            horizon: "a".repeat(40),
            target: TRIPLE.into(),
            rust: RUST.into(),
            sdk_sha256: hash.clone(),
            source_sha256: hash.clone(),
            libraries: Vec::new(),
            patches: Vec::new(),
            lines: Vec::new(),
            link: hash.clone(),
            links: BTreeMap::new(),
            group: None,
            server: Some(ServerBinding {
                retained_sha256: hash,
                ..sdk.binding()
            }),
        };
        assert!(sdk.matches(&build));
        build.server.as_mut().unwrap().rustc = sdk.rustc.replace("0123", "4567");
        assert!(
            !sdk.matches(&build),
            "same release and host, distinct actual compiler"
        );
        build.server = Some(sdk.binding());
        build.server.as_mut().unwrap().profile = "debug".into();
        assert!(!sdk.matches(&build));
        build.server = None;
        build.version = horizon_platform::mod_package::prebuilt::RECORD_VERSION;
        assert!(
            !sdk.matches(&build),
            "a client image cannot enter a dedicated installation"
        );
    }

    #[test]
    fn staged_sdk_runtime_rejects_same_length_changed_or_missing_bytes() {
        // These are inert scratch bytes, never loaded or executed.
        let dir = tempfile::tempdir().unwrap();
        let executable = Target::Server.binary();
        let library = "libengine.so";
        fs::write(dir.path().join(&executable), b"engine").unwrap();
        fs::write(dir.path().join(library), b"library").unwrap();
        let expected = BTreeMap::from([
            (
                executable.clone(),
                format!("{:x}", Sha256::digest(b"engine")),
            ),
            (library.into(), format!("{:x}", Sha256::digest(b"library"))),
        ]);
        verify_staged_runtime(dir.path(), &expected).unwrap();
        fs::write(dir.path().join(library), b"altered").unwrap();
        assert!(verify_staged_runtime(dir.path(), &expected).is_err());
        fs::write(dir.path().join(library), b"library").unwrap();
        fs::remove_file(dir.path().join(&executable)).unwrap();
        assert!(verify_staged_runtime(dir.path(), &expected).is_err());
    }

    fn scratch_bundle(dir: &Path) -> Bundle {
        fs::create_dir_all(dir.join("src")).unwrap();
        let text = format!(
            "id='example'\nname='Example'\nversion='1.0.0'\napi='0.2'\nside='both'\ncapabilities=['registries']\n[native]\ngame='26.3'\nhorizon='{}'\nmixins='{}'\n",
            "a".repeat(40), "b".repeat(40),
        );
        fs::write(dir.join("horizon-mod.toml"), &text).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname='example'\nversion='1.0.0'\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "pub fn marker() {}").unwrap();
        Bundle {
            manifest: manifest::Manifest::parse(&text).unwrap(),
            dir: dir.to_owned(),
        }
    }

    #[test]
    fn server_author_inputs_commit_bytes_before_tooling() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = scratch_bundle(dir.path());
        let inputs = AuthorInputs::capture(std::slice::from_ref(&bundle)).unwrap();
        inputs.verify(std::slice::from_ref(&bundle)).unwrap();
        fs::write(dir.path().join("src/lib.rs"), "pub fn altered() {}").unwrap();
        assert!(inputs.verify(std::slice::from_ref(&bundle)).is_err());
    }

    #[test]
    fn exact_export_rechecks_record_images_descriptors_and_retained_files() {
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path();
        let executable = Target::Server.binary();
        let mut hashes = BTreeMap::new();
        for (name, bytes) in [
            (executable.as_str(), b"engine".as_slice()),
            ("libgame.so", b"game".as_slice()),
            ("libexample.so", b"modlib".as_slice()),
            ("libsupport.so", b"support".as_slice()),
        ] {
            fs::write(stage.join(name), bytes).unwrap();
            hashes.insert(name.to_owned(), format!("{:x}", Sha256::digest(bytes)));
        }
        let bundle = scratch_bundle(
            &stage
                .join(horizon_platform::mod_package::mod_list::NATIVE_DIR)
                .join("example"),
        );
        let retained =
            ready::retained_digest(&super::super::package::checked_files(&bundle).unwrap());
        let row = serde_json::json!({
            "file": "libexample.so", "sha256": hashes["libexample.so"],
            "kind": "mod", "mod": "example", "identity": "identity",
        });
        let expected = serde_json::json!({
            "target": "server", "route": "ready",
            "ready_server_sdk_files": {(executable.clone()): hashes[&executable], "libgame.so": hashes["libgame.so"]},
            "ready_group_files": {"libexample.so": hashes["libexample.so"], "libsupport.so": hashes["libsupport.so"]},
            "ready_group_rows": {"libexample.so": row.clone()},
            "ready_group_retained": {"example": retained},
        });
        let mut record = expected.clone();
        record["libraries"] = serde_json::json!([row]);
        let path = stage.join("native-mods.json");
        let write_record = |record: &serde_json::Value| {
            fs::write(&path, serde_json::to_vec(record).unwrap()).unwrap()
        };
        write_record(&record);
        verify_exported(stage, &expected).unwrap();
        // Same-size mutations in the final copied runtime or a mod/support
        // image cannot be blessed by a fresh hash of the staged record.
        fs::write(stage.join(&executable), b"alterd").unwrap();
        assert!(verify_exported(stage, &expected).is_err());
        fs::write(stage.join(&executable), b"engine").unwrap();
        fs::write(stage.join("libsupport.so"), b"mutated").unwrap();
        assert!(verify_exported(stage, &expected).is_err());
        fs::write(stage.join("libsupport.so"), b"support").unwrap();
        let mut changed = record.clone();
        changed["libraries"] = serde_json::json!([]);
        write_record(&changed);
        assert!(verify_exported(stage, &expected).is_err());
        changed = record.clone();
        changed["route"] = serde_json::json!("prebuilt");
        write_record(&changed);
        assert!(verify_exported(stage, &expected).is_err());
        write_record(&record);
        fs::write(
            bundle.dir.join("Cargo.toml"),
            "[package]\nname='changed'\nversion='1.0.0'\n",
        )
        .unwrap();
        assert!(verify_exported(stage, &expected).is_err());
    }

    #[test]
    fn dedicated_manifest_check_does_not_exclude_server_or_shared_packages() {
        let bundle = |side: &str| {
            Bundle {
            manifest: manifest::Manifest::parse(&format!(
                "id='example'\nname='Example'\nversion='1.0.0'\napi='0.2'\nside='{side}'\ncapabilities=['registries']\n[native]\ngame='26.3'\nhorizon='{}'\nmixins='{}'\n",
                "a".repeat(40),
                "b".repeat(40),
            )).unwrap(),
            dir: std::path::PathBuf::new(),
        }
        };
        assert!(
            check_manifest_sides(&[bundle("both"), bundle("both_optional"), bundle("server")])
                .is_ok()
        );
        assert!(check_manifest_sides(&[bundle("client")])
            .unwrap_err()
            .contains("example"));
        assert_eq!(sdk_side(Target::Client), Side::Client);
        assert_eq!(sdk_side(Target::Server), Side::Server);
    }
}
