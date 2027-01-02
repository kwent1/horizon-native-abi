//! Native mods compile and link against the pinned prebuilt game.
//! Unsupported inputs and unavailable SDKs are refused, never rebuilt locally.
use super::{api, dependencies, internals, library_record, Target};
use crate::i18n::{tr, trf};
use crate::rust_toolchain::{self, Toolchain};
use horizon_platform::mod_package::index::native::all_dependencies;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const IDENTITY: &str = "horizon-prebuilt.json";
/// Names the folder of a prebuilt game built from a developer install's checkout
/// (`tools/prebuilt_game.py build`). Read for developer installs only: their commit has no release.
pub(super) const DEVELOPER_SDK: &str = "HORIZON_LAUNCHER_DEVELOPER_SDK";
#[cfg(test)]
pub(super) const TEMPLATE: &str = "native_main.rs.template";
/// The optimization level of the `release` profile the prebuilt game is built with: the mods' code
/// matches the game's.
const OPT_LEVEL: &str = "opt-level=3";

/// Why a build can't use the prebuilt game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A mod has a build script, which the prebuilt route doesn't run.
    BuildScript { mod_id: String },
    /// A mod declares Cargo features, or asks the mod API for features of its own.
    Features { mod_id: String },
    /// A mod asks for features from a dependency that reaches into the game.
    LibraryFeatures { mod_id: String, library: String },
    /// A dependency does not offer a requested feature.
    UnknownFeature {
        mod_id: String,
        library: String,
        feature: String,
    },
    /// A package of the mod has a Cargo.toml section that would change how the whole build
    /// resolves (`[patch]`, `[replace]`, `[workspace]`).
    Section {
        mod_id: String,
        section: &'static str,
    },
    /// The game build's mod SDK can't be used.
    Sdk(super::sdk_cache::Refusal),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::BuildScript { mod_id } => trf(
                "E_NATIVE_BUILD_SCRIPT: {mod} has a build script; remove it and ship generated source in the mod",
                &[("mod", mod_id)],
            ),
            Self::Features { mod_id } => trf(
                "E_NATIVE_FEATURES: {mod} requests Cargo features; use the pinned SDK feature set",
                &[("mod", mod_id)],
            ),
            Self::LibraryFeatures { mod_id, library } => trf(
                "E_NATIVE_FEATURES: {mod} requests Cargo features from {library}; only native API libraries support feature selection",
                &[("mod", mod_id), ("library", library)],
            ),
            Self::UnknownFeature {
                mod_id,
                library,
                feature,
            } => trf(
                "E_NATIVE_FEATURES: {mod} requests unknown Cargo feature {feature} from {library}",
                &[("mod", mod_id), ("library", library), ("feature", feature)],
            ),
            Self::Section { mod_id, section } => trf(
                "{mod}: {error}",
                &[("mod", mod_id), ("error", &section_reason(section))],
            ),
            Self::Sdk(refusal) => refusal.to_string(),
        };
        f.write_str(&text)
    }
}

/// The sections of a mod's Cargo.toml files that reach past the mod itself.
const SECTIONS: [&str; 3] = ["patch", "replace", "workspace"];

/// The keys a mod's own `[workspace]` may have: they only change how its author's folder is read,
/// and the table never enters the build ([`leave_out_unused`]).
const WORKSPACE_KEYS: [&str; 2] = ["exclude", "resolver"];

fn refused_section(manifest: &toml::Table, section: &str) -> bool {
    match manifest.get(section) {
        None => false,
        Some(toml::Value::Table(table)) if section == "workspace" => table
            .keys()
            .any(|key| !WORKSPACE_KEYS.contains(&key.as_str())),
        Some(_) => true,
    }
}

/// Takes out of the launcher's copy of a mod's Cargo.toml what only its author uses: the crates of
/// its tests, which would otherwise be downloaded and could switch on features of a crate the
/// build shares, build profiles, and a `[workspace]` that holds nothing else ([`WORKSPACE_KEYS`]).
pub(super) fn leave_out_unused(manifest: &mut toml::Table) {
    if !refused_section(manifest, "workspace") {
        manifest.remove("workspace");
    }
    manifest.remove("profile");
    let tests = |table: &mut toml::Table| {
        table.remove("dev-dependencies");
        table.remove("dev_dependencies");
    };
    tests(manifest);
    if let Some(targets) = manifest
        .get_mut("target")
        .and_then(toml::Value::as_table_mut)
    {
        targets
            .iter_mut()
            .filter_map(|(_, target)| target.as_table_mut())
            .for_each(tests);
    }
}

/// What the build log says of `section` in a mod's Cargo.toml.
pub(super) fn section_reason(section: &str) -> String {
    format!("[{section}] is not allowed in a native mod")
}

impl Refusal {
    /// The mod it is about.
    pub(super) fn mod_id(&self) -> Option<&str> {
        match self {
            Self::BuildScript { mod_id }
            | Self::Features { mod_id }
            | Self::LibraryFeatures { mod_id, .. }
            | Self::UnknownFeature { mod_id, .. }
            | Self::Section { mod_id, .. } => Some(mod_id),
            Self::Sdk(_) => None,
        }
    }

    /// Refuses `manifest`, the Cargo.toml at `path` of a package `mod_id` brings, for a section
    /// of [`SECTIONS`]: the refusal names the mod, the line under it the file.
    pub(super) fn check_sections(
        mod_id: &str,
        path: &Path,
        manifest: &toml::Table,
    ) -> Result<(), super::Stopped> {
        match SECTIONS.into_iter().find(|s| refused_section(manifest, s)) {
            Some(section) => {
                let refusal = Self::Section {
                    mod_id: mod_id.into(),
                    section,
                };
                let path = super::stopped::shown_path(path);
                let text = format!("{refusal} ({path})");
                Err(super::Stopped::explained(mod_id, text, refusal.left_out()))
            }
            None => Ok(()),
        }
    }

    /// Every refusal of `mod_id` alone, for finding which one a build's error holds.
    pub(super) fn of_mod(mod_id: &str) -> impl Iterator<Item = Self> {
        let mod_id = mod_id.to_owned();
        let sections = SECTIONS.map(|section| Self::Section {
            mod_id: mod_id.clone(),
            section,
        });
        [
            Self::BuildScript {
                mod_id: mod_id.clone(),
            },
            Self::Features { mod_id },
        ]
        .into_iter()
        .chain(sections)
    }

    /// What the player reads about the mod when the build goes on without it.
    pub(super) fn left_out(&self) -> Option<String> {
        let stays = tr("It stays switched off until its author changes that.");
        self.why().map(|why| format!("{why} {stays}"))
    }

    /// What the player reads about it, in the words of a mod that doesn't compile: the code and
    /// its remedy for the mod's author stay in the build log ([`Display`](std::fmt::Display)).
    pub fn plain(&self) -> String {
        match self.why() {
            Some(why) => format!(
                "{why} {}",
                tr(
                    "The problem is in the mod, not in your game. Switch it off to play, or send the log to its author."
                )
            ),
            None => self.to_string(),
        }
    }

    /// Why the mod can't be built, when it is about a mod.
    pub(super) fn why(&self) -> Option<String> {
        Some(match self {
            Self::BuildScript { mod_id } => trf(
                "{mod} can't be built here: it brings build steps of its own, which Horizon doesn't run.",
                &[("mod", mod_id)],
            ),
            Self::Features { mod_id }
            | Self::LibraryFeatures { mod_id, .. }
            | Self::UnknownFeature { mod_id, .. } => trf(
                "{mod} can't be built here: it asks for build options Horizon's game doesn't offer.",
                &[("mod", mod_id)],
            ),
            Self::Section { mod_id, section } => trf(
                "{mod} can't be built here: its Cargo.toml has a [{section}] section, which Horizon doesn't allow.",
                &[("mod", mod_id), ("section", section)],
            ),
            Self::Sdk(_) => return None,
        })
    }
}

/// The first structural reason these projects cannot use the prebuilt game.
pub(super) fn refusal(
    projects: &[api::Project<'_>],
    declared: &[Vec<dependencies::Dependency>],
) -> Option<Refusal> {
    let active: BTreeMap<_, _> = projects
        .iter()
        .map(|project| (project.bundle.manifest.id.as_str(), project))
        .collect();
    for (project, deps) in projects.iter().zip(declared) {
        if let Some(reason) = project_refusal(project) {
            return Some(reason);
        }
        let mod_id = &project.bundle.manifest.id;
        for dependency in deps {
            if dependency.features.is_empty() && dependency.default_features {
                continue;
            }
            let Some(&library) = active.get(dependency.id.as_str()) else {
                // Link resolution handles missing libraries, including absent optional ones.
                continue;
            };
            if changes_game(library).is_some() {
                return Some(Refusal::LibraryFeatures {
                    mod_id: mod_id.clone(),
                    library: dependency.id.clone(),
                });
            }
            for feature in &dependency.features {
                if !offers_feature(library, feature) {
                    return Some(Refusal::UnknownFeature {
                        mod_id: mod_id.clone(),
                        library: dependency.id.clone(),
                        feature: feature.clone(),
                    });
                }
            }
        }
    }
    None
}

fn cargo_features<'a>(project: &'a api::Project<'_>) -> Option<&'a toml::Table> {
    project
        .cargo
        .get("features")
        .and_then(toml::Value::as_table)
}

fn feature_entries<'a>(project: &'a api::Project<'_>) -> impl Iterator<Item = &'a str> {
    cargo_features(project)
        .into_iter()
        .flat_map(toml::Table::values)
        .filter_map(toml::Value::as_array)
        .flatten()
        .filter_map(toml::Value::as_str)
}

fn sdk_package(key: &str, value: &toml::Value) -> bool {
    let package = value
        .get("package")
        .and_then(toml::Value::as_str)
        .unwrap_or(key);
    api::PACKAGES.iter().any(|(name, _)| *name == package)
}

fn offers_feature(project: &api::Project<'_>, feature: &str) -> bool {
    if cargo_features(project).is_some_and(|features| features.contains_key(feature)) {
        return true;
    }
    // Cargo exposes optional dependencies as implicit features unless named with dep:.
    let optional = project.dependency_tables().any(|(_, deps)| {
        deps.get(feature).is_some_and(|value| {
            !sdk_package(feature, value)
                && value.get("optional").and_then(toml::Value::as_bool) == Some(true)
        })
    });
    optional && !feature_entries(project).any(|entry| entry.strip_prefix("dep:") == Some(feature))
}

/// Whether the crate in `dir` with the manifest `cargo` would run a build script.
pub(super) fn has_build_script(dir: &std::path::Path, cargo: &toml::Table) -> bool {
    let build = cargo.get("package").and_then(|p| p.get("build"));
    build.is_some_and(|value| value.as_bool() != Some(false))
        || (build.and_then(toml::Value::as_bool) != Some(false) && dir.join("build.rs").is_file())
        || cargo
            .get("build-dependencies")
            .and_then(toml::Value::as_table)
            .is_some_and(|t| !t.is_empty())
}

/// Why `project` alone can't build against the prebuilt game, or `None` when it can.
pub(super) fn project_refusal(project: &api::Project<'_>) -> Option<Refusal> {
    {
        let mod_id = || project.bundle.manifest.id.clone();
        let cargo = &project.cargo;
        if has_build_script(&project.bundle.dir, cargo) {
            return Some(Refusal::BuildScript { mod_id: mod_id() });
        }
        if changes_game(project).is_some()
            && cargo_features(project).is_some_and(|features| !features.is_empty())
        {
            return Some(Refusal::Features { mod_id: mod_id() });
        }
        for (key, value) in all_dependencies(cargo) {
            if !sdk_package(key, value) {
                continue;
            }
            let own_features = value
                .get("features")
                .and_then(toml::Value::as_array)
                .is_some_and(|f| !f.is_empty())
                || value.get("default-features").and_then(toml::Value::as_bool) == Some(false);
            let mentions_sdk = feature_entries(project).any(|entry| {
                entry.strip_prefix("dep:") == Some(key.as_str())
                    || entry
                        .split_once('/')
                        .is_some_and(|(alias, _)| alias.trim_end_matches('?') == key)
                    || (entry == key
                        && value.get("optional").and_then(toml::Value::as_bool) == Some(true)
                        && !cargo_features(project)
                            .is_some_and(|features| features.contains_key(key)))
            });
            if own_features || mentions_sdk {
                return Some(Refusal::Features { mod_id: mod_id() });
            }
        }
        None
    }
}

/// A developer install's own prebuilt game, the folder `local` ([`DEVELOPER_SDK`]): checked to be
/// `revision`'s for this computer and `target`, then laid out afresh as its slices by links, so
/// the developer's folder is never changed. A release's game comes from its SDK instead
/// ([`super::sdk_cache`]).
pub(super) fn developer(revision: &str, target: Target, local: &Path) -> Result<Package, String> {
    let host = rust_toolchain::host().ok_or_else(|| super::sdk_cache::Refusal::Host.to_string())?;
    check_identity(local, revision, host.target, target)?;
    let unit = super::sdk_cache::unit(revision, host.target, side(target));
    let build = super::root()
        .join("prebuilt")
        .join(format!("{unit}.developer"));
    let _ = fs::remove_dir_all(&build);
    lay_out(local, &build, true)
}

/// `name`'s sum in a `sha256sum` listing.
pub(super) fn expected_sum(listing: &str, name: &str) -> Option<String> {
    listing.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        (file.trim_start().trim_start_matches('*') == name).then(|| sum.to_ascii_lowercase())
    })
}

fn side(target: Target) -> horizon_platform::mod_package::sdk::Side {
    match target {
        Target::Client => horizon_platform::mod_package::sdk::Side::Client,
        Target::Server => horizon_platform::mod_package::sdk::Side::Server,
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Identity {
    commit: String,
    rustc: String,
    target: String,
    side: String,
    #[serde(default)]
    #[allow(dead_code)]
    link_args: Vec<String>,
    #[serde(default)]
    pub(super) registry_lock: Option<String>,
    #[serde(default)]
    pub(super) registry_patches: Option<toml::Table>,
    #[serde(default)]
    pub(super) native_links: Option<Vec<super::registry_inventory::NativeLink>>,
    #[serde(default)]
    facade_crates: std::collections::BTreeSet<String>,
    /// The game crate's features the SDK was built with: a patched function copied out of its
    /// source is compiled under the same `cfg`s.
    #[serde(default)]
    game_features: Vec<String>,
    /// Which package files the `runtime` and `api` slices hold; every other file is the `engine`'s.
    #[serde(default)]
    pub(super) slices: Option<Slices>,
}

#[derive(serde::Deserialize)]
pub(super) struct Slices {
    pub(super) runtime: Vec<String>,
    pub(super) api: Vec<String>,
}

/// The prebuilt game as the launcher keeps one build of it: each of the SDK's three compiled
/// slices in a folder of its own under the build's folder (`runtime`, `api`, `engine`), each
/// unpacked on its own. The API route reads `runtime` and `api`; the other routes read all three.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Package {
    pub(super) runtime: PathBuf,
    pub(super) api: PathBuf,
    pub(super) engine: PathBuf,
}

impl Package {
    /// The slices under the build folder `build`.
    pub(super) fn at(build: &Path) -> Self {
        Self {
            runtime: build.join("runtime"),
            api: build.join("api"),
            engine: build.join("engine"),
        }
    }

    /// The three slices as one folder at `into`, linked file by file (copied where a link can't
    /// be made): the folder the engine and registry routes build against.
    pub(super) fn whole(&self, into: &Path) -> Result<PathBuf, String> {
        // Windows can still hold a file from an earlier build open. Preserve the legacy route's
        // best-effort cleanup: a conflicting SDK path is still refused by link_tree below.
        let _ = fs::remove_dir_all(into);
        self.link_slices(into)
    }

    /// Author groups assemble their SDK only into a new child of their fresh output unit.
    /// Refuse any existing destination rather than accepting old compiler inputs.
    fn whole_fresh(&self, into: &Path) -> Result<PathBuf, String> {
        fs::create_dir(into).map_err(|error| format!("{}: {error}", into.display()))?;
        self.link_slices(into)
    }

    /// Ready-group mixed builds and dedicated package authors still require an empty SDK union;
    /// a dedicated author can compile several packages into its one private output unit.
    fn whole_clean(&self, into: &Path) -> Result<PathBuf, String> {
        if let Err(error) = fs::remove_dir_all(into) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("{}: {error}", into.display()));
            }
        }
        self.link_slices(into)
    }

    fn whole_for_build(
        &self,
        into: &Path,
        author_group: bool,
        strict_sdk: bool,
    ) -> Result<PathBuf, String> {
        if author_group {
            self.whole_fresh(into)
        } else if strict_sdk {
            self.whole_clean(into)
        } else {
            self.whole(into)
        }
    }

    fn link_slices(&self, into: &Path) -> Result<PathBuf, String> {
        for slice in [&self.runtime, &self.api, &self.engine] {
            link_tree(slice, slice, into)?;
        }
        Ok(into.to_owned())
    }
}

/// Link every file under `dir` (inside the slice `slice`) into `into` at the same relative path;
/// a file two slices both hold is refused.
fn link_tree(slice: &Path, dir: &Path, into: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        let to = into.join(path.strip_prefix(slice).expect("under its slice"));
        if path.is_dir() {
            link_tree(slice, &path, into)?;
            continue;
        }
        if to.exists() {
            return Err(trf(
                "The prebuilt game's slices both hold {file}.",
                &[("file", &to.display().to_string())],
            ));
        }
        fs::create_dir_all(to.parent().expect("a file has a folder")).map_err(|e| e.to_string())?;
        share(&path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The file `from` at `to` as well: linked, or copied where a link can't be made. Android refuses
/// apps hard links, and phones have no room for a copy of the game each time. A manifest is copied
/// there: whose crate it is goes by the folder it is in.
fn share(from: &Path, to: &Path) -> std::io::Result<()> {
    let linked = fs::hard_link(from, to);
    #[cfg(target_os = "android")]
    let linked = linked.or_else(|refused| {
        if from.file_name().is_some_and(|name| name == "Cargo.toml") {
            return Err(refused);
        }
        std::os::unix::fs::symlink(from.canonicalize()?, to)
    });
    linked.or_else(|_| fs::copy(from, to).map(drop))
}

/// Lay the whole prebuilt game in `whole` out as its three slices under `build` ([`Package`]),
/// as its identity's `slices` lists them (the `runtime` and `api` files; every other file is the
/// `engine`'s), moving or linking each file; a listed file that isn't there is refused by name.
fn lay_out(whole: &Path, build: &Path, link: bool) -> Result<Package, String> {
    let sdk = identity(whole)?;
    let slices = sdk.slices()?;
    let package = Package::at(build);
    let mut placed = std::collections::HashMap::new();
    for (folder, names) in [
        (&package.runtime, &slices.runtime),
        (&package.api, &slices.api),
    ] {
        for name in names {
            if !Path::new(name)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return Err(trf(
                    "The prebuilt game's file list names {file}, which is not a plain path.",
                    &[("file", name)],
                ));
            }
            placed.insert(whole.join(name), folder.join(name));
        }
    }
    let mut files = Vec::new();
    every_file(whole, &mut files)?;
    let missing: Vec<_> = slices
        .runtime
        .iter()
        .chain(&slices.api)
        .filter(|name| !whole.join(name).is_file())
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(trf(
            "The prebuilt game is missing files its slices list: {files}.",
            &[("files", &missing.join(", "))],
        ));
    }
    for file in files {
        let to = placed.remove(&file).unwrap_or_else(|| {
            package
                .engine
                .join(file.strip_prefix(whole).expect("under the package"))
        });
        fs::create_dir_all(to.parent().expect("a file has a folder")).map_err(|e| e.to_string())?;
        let moved = if link {
            share(&file, &to)
        } else {
            fs::rename(&file, &to)
        };
        moved.map_err(|e| format!("{}: {e}", file.display()))?;
    }
    for folder in [&package.runtime, &package.api, &package.engine] {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    Ok(package)
}

fn every_file(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            every_file(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

impl Identity {
    /// The commit the SDK was built from: the source a patched function is copied out of.
    pub(super) fn commit(&self) -> &str {
        &self.commit
    }

    /// A ready client runs the SDK's already compiled executable. Its target is
    /// not the optional Cargo target override used for source builds.
    pub(super) fn record_ready_client_target<'a>(
        &self,
        about: &mut serde_json::Value,
        revision: &str,
        platform_target: Option<&str>,
        admitted_targets: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        let mut admitted = admitted_targets.into_iter();
        if self.commit != revision
            || self.side != Target::Client.name()
            || platform_target.is_some_and(|target| target != self.target)
            || admitted.next() != Some(self.target.as_str())
            || admitted.any(|target| target != self.target)
        {
            return Err(tr("The ready-made mods and the prebuilt game do not agree on the client build target.").into());
        }
        about["rust_target"] = serde_json::json!(self.target.as_str());
        Ok(())
    }

    pub(super) fn facade_crates(&self) -> impl Iterator<Item = &str> {
        self.facade_crates.iter().map(String::as_str)
    }

    pub(super) fn game_features(&self) -> &[String] {
        &self.game_features
    }

    /// Which package files the `runtime` and `api` slices hold.
    pub(super) fn slices(&self) -> Result<&Slices, String> {
        self.slices.as_ref().ok_or_else(|| {
            tr("This prebuilt game has no slices. Update Horizon and rebuild the mods against this game.")
                .to_string()
        })
    }
}

pub(super) fn identity(dir: &Path) -> Result<Identity, String> {
    let path = dir.join(IDENTITY);
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Formats up to 5 named the number `format_version` (before 5: nothing, so 0).
    #[derive(serde::Deserialize)]
    struct Format {
        package_format: Option<u32>,
        format_version: Option<u32>,
    }
    let format: Format =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let found = format.package_format.or(format.format_version).unwrap_or(0);
    let supported = horizon_platform::mod_package::sdk::PACKAGE_FORMAT;
    let (version, supported_text) = (found.to_string(), supported.to_string());
    let args = [
        ("version", version.as_str()),
        ("format", supported_text.as_str()),
    ];
    match found {
        found if found == supported => {
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
        }
        found if found < supported => Err(trf(
            "SDK format {version} is too old; install a newer SDK (format {format})",
            &args,
        )),
        _ => Err(trf(
            "SDK format {version} is newer than this launcher's supported format {format}; update the launcher",
            &args,
        )),
    }
}

/// Whether the unpacked game in `dir` is the one asked for: built from `revision` for `host` and
/// `target`'s side by the launcher's Rust, whose compiler is the only one that reads its metadata.
fn check_identity(dir: &Path, revision: &str, host: &str, target: Target) -> Result<(), String> {
    let found = identity(dir)?;
    let release = format!("release: {}", rust_toolchain::VERSION);
    let matches = found.commit == revision
        && found.target == host
        && found.side == target.name()
        && found.rustc.lines().any(|line| line == release);
    if matches {
        Ok(())
    } else {
        Err(trf(
            "The prebuilt game for {revision} was made for another build ({commit}, {target}, {side}, {rustc}).",
            &[
                ("revision", revision),
                ("commit", &found.commit),
                ("target", &found.target),
                ("side", &found.side),
                ("rustc", found.rustc.lines().next().unwrap_or_default()),
            ],
        ))
    }
}

/// The SDK libraries a native build links, by library name, found in `deps`. `mod_points` is
/// empty since the injection points were removed (#19576): it is resolved only when one of the
/// mods being built names it, so an SDK that no longer ships it still builds every other mod.
pub(super) fn sdk_libraries(
    deps: &Path,
    projects: &[api::Project<'_>],
) -> Result<std::collections::HashMap<&'static str, PathBuf>, String> {
    let named = |library: &str| {
        projects.iter().any(|project| {
            project
                .api_dependencies()
                .iter()
                .any(|(_, used)| *used == library)
        })
    };
    sdk_libraries_named(deps, named)
}

fn sdk_libraries_named(
    deps: &Path,
    named: impl Fn(&str) -> bool,
) -> Result<std::collections::HashMap<&'static str, PathBuf>, String> {
    let mut libraries = std::collections::HashMap::new();
    for (package, name) in api::PACKAGES {
        if package == api::INTERNALS_PACKAGE || (package == api::POINTS_PACKAGE && !named(name)) {
            continue;
        }
        libraries.insert(name, library(deps, name)?);
    }
    libraries.insert("mod_vocab", library(deps, "mod_vocab")?);
    Ok(libraries)
}

/// The library file a crate named `krate` left in `deps`: its metadata, or its own dylib.
pub(super) fn library(deps: &Path, krate: &str) -> Result<PathBuf, String> {
    // A cached target can still contain metadata from an earlier static build. Prefer the dylib:
    // callers installing runtime libraries need its code, not a stale metadata-only artifact.
    let dylib = ["so", "dll", "dylib"]
        .iter()
        .flat_map(|ext| [format!("lib{krate}.{ext}"), format!("{krate}.{ext}")])
        .map(|name| deps.join(name))
        .find(|path| path.is_file());
    if let Some(path) = dylib {
        return Ok(path);
    }
    let prefix = format!("lib{krate}-");
    let candidates: Vec<_> = fs::read_dir(deps)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            (name.starts_with(&prefix) && name.ends_with(".rmeta"))
                || name == format!("lib{krate}.rmeta")
        })
        .collect();
    match candidates.as_slice() {
        [path] => Ok(path.clone()),
        [] => Err(trf(
            "The prebuilt game has no {crate}.",
            &[("crate", krate)],
        )),
        _ => Err(facade_refused(krate)),
    }
}

/// Both compiler routes link the same SDK-owned executable template, and the patch library, so `horizon_mod_host`
/// is always an extern: the game crates it carries (`horizon_client` and its closure, metadata only in `deps/`) are
/// code only inside that dylib.
pub(super) fn wrapper_externs(deps: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut externs = BTreeMap::new();
    for name in [
        "horizon_client",
        "mod_api",
        "mod_vocab",
        "horizon_mod_package",
    ] {
        externs.insert(name.to_owned(), library(deps, name)?);
    }
    externs.insert(
        "horizon_mod_host".into(),
        library(deps, "horizon_mod_host")?,
    );
    Ok(externs)
}

fn facade_refused(krate: &str) -> String {
    trf(
        "The prebuilt game cannot expose {crate}: it is build-only or has ambiguous metadata.",
        &[("crate", krate)],
    )
}

/// What the patch library's source ends with: edition 2024 loads an `--extern` only when the source names it, and
/// the dylib links the game's crates only through `horizon_mod_host`.
pub(super) const PATCH_HOST_LINK: &str = "\nextern crate horizon_mod_host as _;\n";

pub(super) fn facade_library(deps: &Path, krate: &str, sdk: &Identity) -> Result<PathBuf, String> {
    if !sdk.facade_crates.contains(krate) {
        return Err(facade_refused(krate));
    }
    library(deps, krate)
}

/// Whether the file `name` is Rust's standard library as a dynamic library.
pub(super) fn is_standard_library(name: &str) -> bool {
    (name.starts_with("libstd-") || name.starts_with("std-"))
        && [".so", ".dll", ".dylib"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// Rust's standard library as a dynamic library: what the prebuilt game and its executable load.
fn standard_library(rust: &Toolchain) -> Result<PathBuf, String> {
    let dir = rust
        .target_libdir()
        .ok_or("no Rust standard library for this computer")?;
    fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| is_standard_library(&path.file_name().unwrap_or_default().to_string_lossy()))
        .ok_or_else(|| format!("{}: no dynamic standard library", dir.display()))
}

/// rustc with the prebuilt game's settings, its libraries and `out`'s on the search path, and the
/// native libraries the game's build scripts link (`native/`: the `windows` crates' import
/// libraries).
fn rustc(rust: &Toolchain, game: &Path, out: &Path, edition: &str) -> Command {
    let mut cmd = rustc_with(
        rust,
        &[&game.join("deps"), &game.join("host"), out],
        edition,
    );
    cmd.arg("-L")
        .arg(format!("native={}", game.join("native").display()));
    cmd
}

/// rustc with the prebuilt game's settings and only `search` as dependency search paths.
pub(super) fn rustc_with(rust: &Toolchain, search: &[&Path], edition: &str) -> Command {
    let mut cmd = rust.command(&rust.rustc());
    rust_toolchain::low_priority(&mut cmd);
    cmd.args([
        "--edition",
        edition,
        "-C",
        "prefer-dynamic",
        "-C",
        OPT_LEVEL,
    ]);
    // The compiler on Android is another system's (`rust_toolchain/android.rs`).
    if cfg!(target_os = "android") {
        cmd.args(["--target", rust.host.target]);
    }
    if let Some(origin) = match std::env::consts::OS {
        "linux" | "android" => Some("-Wl,-rpath,$ORIGIN"),
        "macos" => Some("-Wl,-rpath,@loader_path"),
        _ => None,
    } {
        cmd.arg("-C").arg(format!("link-arg={origin}"));
    }
    for folder in search {
        cmd.arg("-L")
            .arg(format!("dependency={}", folder.display()));
    }
    cmd
}

/// How an instance's native mods are built against the prebuilt game: chosen once, from the whole
/// set of mods, and never changed after a failure (SDK design §1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// Every mod is API-only: build its own dylib from the package's API metadata.
    /// The engine archive is never read.
    Api,
    /// A mod has a `[native]` table row (mixin, module, bridge, state, loop) or game internals:
    /// build its dylib against the whole package's metadata.
    Engine,
    /// A mod depends on a crate outside the game's: its dylib is built with Cargo against
    /// the whole package ([`super::registry_compile`]).
    Registry,
}

impl Route {
    /// The route of the set `projects`: the strongest one any of its mods needs.
    pub(super) fn of(projects: &[api::Project<'_>]) -> Self {
        // Cargo unifies feature requests from all consumers and evaluates feature definitions.
        if projects.iter().any(|project| {
            registry_dependency(project)
                || cargo_features(project).is_some_and(|features| !features.is_empty())
        }) {
            Self::Registry
        } else if projects
            .iter()
            .any(|project| changes_game(project).is_some())
        {
            Self::Engine
        } else {
            Self::Api
        }
    }

    /// The route's name in the SDK's input list (`sdk.json`'s `inputs.routes`): which slices
    /// it fetches.
    pub(super) fn inputs(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Engine | Self::Registry => "engine",
        }
    }

    /// The route as the build record (`native-mods.json`) names it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Api => "prebuilt-api",
            Self::Engine | Self::Registry => "prebuilt",
        }
    }
}

/// How `project` reaches into the game's own code, which ties it to exactly the build it was made
/// for: a `[native]` table row (named by its table), or game internals (`internals`); `None` for
/// a mod on the mod API alone.
pub(super) fn changes_game(project: &api::Project<'_>) -> Option<&'static str> {
    horizon_platform::mod_package::index::native::changes_game(
        &project.bundle.manifest,
        Some(&project.cargo),
    )
}

/// Whether `project` depends on `horizon-internals` directly without declaring `[[internals]]`
/// rows (which are judged by game-code fingerprints instead of exact-build-only).
pub(super) fn uses_raw_internals(project: &api::Project<'_>) -> bool {
    project.bundle.manifest.internals.is_empty()
        && horizon_platform::mod_package::index::native::has_internals_dependency(&project.cargo)
}

/// Whether `project` depends on a crate that is not one of the game's own packages.
pub(super) fn registry_dependency(project: &api::Project<'_>) -> bool {
    project.dependency_tables().any(|(_, dependencies)| {
        dependencies.iter().any(|(key, value)| {
            let name = value
                .get("package")
                .and_then(toml::Value::as_str)
                .unwrap_or(key);
            !api::PACKAGES.iter().any(|(package, _)| *package == name)
        })
    })
}

/// Whose changes to the game's functions a compile builds, and what its own libraries are called.
/// Everything a player's build compiles goes into one library; a ready-made build
/// ([`super::ready`]) has its own, whose names no other mod's library takes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Patching<'a> {
    /// The one mod whose changes are built, for its ready-made build.
    pub only: Option<&'a str>,
    /// An author-combined build, named by its exact, pre-output plan SHA-256.
    pub group: Option<&'a str>,
    /// The game functions ([`functions::key`](api_gen::functions::key)s) that ready-made builds
    /// also change: this compile's changes to them line up with those. A ready-made build's own
    /// do for every function, wherever the game can.
    pub shared_functions: Option<&'a BTreeSet<String>>,
}

impl<'a> Patching<'a> {
    /// What a ready-made build of the mod `id` compiles.
    pub(super) fn for_mod(id: &'a str) -> Self {
        Self {
            only: Some(id),
            group: None,
            shared_functions: None,
        }
    }

    /// A group compiles all its selected members together, with one stable name
    /// derived from the plan rather than the output bytes of that same library.
    pub(super) fn for_group(key: &'a str) -> Self {
        assert!(
            key.len() == 64
                && key
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
            "a group plan key is a lowercase SHA-256"
        );
        Self {
            only: None,
            group: Some(key),
            shared_functions: None,
        }
    }

    pub(super) fn group_key(&self) -> Option<&'a str> {
        self.group
    }

    fn named(&self, name: &str) -> String {
        if let Some(key) = self.group {
            return format!("{name}_group_{key}");
        }
        match self.only {
            Some(id) => format!("{name}_{}", id.replace('-', "_")),
            None => name.to_owned(),
        }
    }

    /// Whether this compile's changes to `function` (a key) line up with other libraries'.
    pub(super) fn lines_up(&self, function: &str) -> bool {
        self.group.is_some()
            || self.only.is_some()
            || self.shared_functions.is_some_and(|f| f.contains(function))
    }

    /// The library that installs the changed functions.
    pub(super) fn library(&self) -> String {
        self.named("horizon_patch")
    }

    /// The crate of the changed functions.
    pub(super) fn krate(&self) -> String {
        self.named(super::patch::CRATE)
    }

    /// The library of the crates `projects` share. It is part of every mod's library, so its name
    /// is the same in each ready-made build made of them.
    pub(super) fn shared(&self, projects: &[api::Project<'_>]) -> String {
        let name = super::registry_compile::SHARED;
        if self.group.is_some() {
            return self.named(name);
        }
        if self.only.is_none() {
            return name.to_owned();
        }
        let mut hash = Sha256::new();
        for project in projects {
            hash.update(&project.bundle.manifest.id);
            hash.update([0]);
        }
        format!("{name}_{}", &format!("{:x}", hash.finalize())[..12])
    }

    fn takes(&self, project: &api::Project<'_>) -> bool {
        self.only.is_none_or(|id| project.bundle.manifest.id == id)
    }

    /// The bundles whose changes are built.
    pub(super) fn bundles<'b>(&self, projects: &[api::Project<'b>]) -> Vec<&'b super::Bundle> {
        projects
            .iter()
            .filter(|project| self.takes(project))
            .map(|project| project.bundle)
            .collect()
    }
}

/// A publication must not bless an old compiler output just because its input
/// fingerprint (or Cargo's cache) still matches. Use a fresh cache unit for every
/// author-combined build, including its mod dylibs, patch crates and registry
/// target. Previous cache units are neither read nor deleted here.
fn fresh_group_dir(builds: &Path) -> std::io::Result<tempfile::TempDir> {
    fs::create_dir_all(builds)?;
    tempfile::Builder::new()
        .prefix("group-author-")
        .tempdir_in(builds)
}

/// Compiles the mods (`resolution`'s order, each with its installed mod dependencies) and the
/// launcher's executable against the prebuilt game `package`, by `route` ([`Route::of`] the same
/// `projects`), under `builds` (`native/prebuilt-build`), in folders keyed by the SDK's inputs
/// ([`kept_build`]): the API route in `api-<key>`, the engine route in `rustc-<key>`, each mod's
/// library reused only while its own inputs are unchanged, and the registry route's cargo build in
/// `<key>`, staged per mods folder (`mods`). Returns
/// the executable and the dynamic libraries it loads, to be installed beside it.
// Unlike the source workspace, this route invokes rustc with only selected --extern
// libraries; it does not resolve or compile arbitrary transitive Cargo dependencies.
#[allow(clippy::too_many_arguments)]
pub(super) fn compile(
    rust: &Toolchain,
    package: &Package,
    builds: &Path,
    mods: &Path,
    route: Route,
    projects: &[api::Project<'_>],
    declared: &[Vec<dependencies::Dependency>],
    resolution: &dependencies::Resolution,
    consent: &super::approval::DependencyConsent<'_>,
    diagnostics: super::Diagnostics,
    on_timings: &dyn Fn(Option<PathBuf>),
    // Each mod is its own library: told which one starts, and how far through them.
    on_mod: &dyn Fn(&str, usize, usize),
    // The registry route is one cargo build: told its units done and in all.
    on_units: &dyn Fn(usize, usize),
    // The steps of copying and patching the game's functions, on the routes that do.
    on_step: &dyn Fn(super::Step),
    patching: Patching<'_>,
    // Dedicated authors and source builds beside a ready group need strict SDK cleanup.
    strict_sdk: bool,
) -> Result<(PathBuf, Vec<PathBuf>), super::Stopped> {
    let mut names = std::collections::HashSet::new();
    names.insert(dylib_name(&patching.library()).to_ascii_lowercase());
    for item in fs::read_dir(package.runtime.join("deps")).map_err(|e| e.to_string())? {
        names.insert(
            item.map_err(|e| e.to_string())?
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase(),
        );
    }
    for project in projects {
        check_library_name(
            &mut names,
            &dylib_name(&project.crate_name()),
            &project.bundle.manifest.id,
        )
        .map_err(|error| super::Stopped::from(error).while_on(&project.bundle.manifest.id))?;
    }
    // Every route's outputs are kept per SDK build (its files, the toolchain and the launcher's
    // settings): a library reused across builds was always compiled from the same SDK inputs.
    let key = kept_build(rust, package)?;
    if route == Route::Api {
        if let Some(group) = patching.group_key() {
            return Err(format!(
                "E_NATIVE_GROUP_NO_BODY: group {group} has no engine patch to combine; use ordinary per-mod ready-made builds"
            )
            .into());
        }
        let out = &builds.join(format!("api-{key}"));
        let built = super::api_route::compile(
            rust,
            package,
            out,
            projects,
            declared,
            resolution,
            super::api_route::Options {
                verbose: diagnostics.verbose,
                on_mod,
            },
        );
        // Stamped after the route has made its folder again, failed or not.
        if out.exists() {
            crate::storage::mark_used(out).map_err(super::cache_error)?;
        }
        if diagnostics.timings {
            on_timings(None);
        }
        return built;
    }
    // Retain the fresh unit until normal cache cleanup: the caller still needs
    // its output libraries to assemble and publish the group's exact packages.
    let group_output = if patching.group_key().is_some() {
        let fresh = fresh_group_dir(builds).map_err(|e| e.to_string())?;
        crate::storage::mark_used(fresh.path()).map_err(super::cache_error)?;
        Some(fresh.keep())
    } else {
        None
    };
    // Never combine an author SDK into the reusable legacy tree; even an
    // interrupted cleanup there must not supply extra compiler inputs.
    let combined = group_output
        .as_ref()
        .map(|fresh| fresh.join("sdk"))
        .unwrap_or_else(|| builds.with_file_name("prebuilt-package"));
    let game = &package.whole_for_build(&combined, group_output.is_some(), strict_sdk)?;
    if route == Route::Registry {
        let kept = group_output.clone().unwrap_or_else(|| builds.join(&key));
        // Stamped before it fills, so a build that fails still leaves an aged unit.
        fs::create_dir_all(&kept).map_err(|e| e.to_string())?;
        crate::storage::mark_used(&kept).map_err(super::cache_error)?;
        let moved = Default::default();
        let stage = kept.join(format!("stage-{}", short_hash(&mods_key(mods)?)));
        let built = super::registry_compile::compile(
            rust,
            game,
            &stage,
            &kept.join("target"),
            projects,
            declared,
            resolution,
            super::registry_compile::Options {
                consent,
                adapter: crate::backend::exe_path(),
                diagnostics,
                on_timings,
                on_units,
                on_step,
                moved: &moved,
                patching,
            },
        )
        .map_err(|mut error| {
            error.moved = moved.take();
            error
        })?;
        // The Storage page's Build files row ages this unit by its last use.
        crate::storage::mark_used(&kept).map_err(super::cache_error)?;
        return Ok(built);
    }
    let out = &group_output.unwrap_or_else(|| builds.join(format!("rustc-{key}")));
    let catalog = internals::Catalog::read(game)?;
    let generated = catalog
        .prepare(projects.iter().map(|project| &project.bundle.manifest))
        .map_err(|e| e.to_string())?;
    for project in projects {
        catalog.log_mixins(&project.bundle.manifest)?;
    }
    prepare_output(out)?;
    crate::storage::mark_used(out).map_err(super::cache_error)?;
    let deps = game.join("deps");
    let sdk = identity(game)?;
    let libraries = sdk_libraries(&deps, projects)?;
    let game_library = library(&deps, "horizon_client")?;
    let mut facades = std::collections::HashMap::new();
    let mut rlibs = std::collections::HashMap::new();
    let mut crate_names: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for (n, &index) in resolution.order.iter().enumerate() {
        let project = &projects[index];
        let id = project.bundle.manifest.id.as_str();
        on_mod(id, n + 1, resolution.order.len());
        let api_dependencies = project.api_dependencies();
        if internals::needed(&project.bundle.manifest)
            || api_dependencies
                .iter()
                .any(|(_, package)| *package == "internals")
        {
            let source = out.join(format!("internals_{id}.rs"));
            let facade = &generated[id];
            fs::write(&source, &facade.source).map_err(|e| e.to_string())?;
            let rlib = out.join(format!("libinternals_{id}.rlib"));
            let mut cmd = rustc(rust, game, out, "2024");
            cmd.args(["--crate-type", "rlib", "--crate-name", "internals"])
                .arg("-C")
                .arg(format!("metadata={id}"))
                .arg("--extern")
                .arg(format!("horizon_client={}", game_library.display()))
                .arg("-o")
                .arg(&rlib)
                .arg(source);
            for krate in &facade.crates {
                if krate != "horizon_client" {
                    cmd.arg("--extern").arg(format!(
                        "{krate}={}",
                        facade_library(&deps, krate, &sdk)?.display()
                    ));
                }
            }
            super::run_verbose(
                cmd,
                &trf("Compiling {mod}'s declared internals", &[("mod", id)]),
                diagnostics.verbose,
                |_| {},
            )?;
            facades.insert(id, rlib);
        }
        let (rlib, krate) = compile_mod(
            project,
            &declared[index],
            out,
            |edition| rustc(rust, game, out, edition),
            |package| match package {
                "internals" => &facades[id],
                _ => &libraries[package],
            },
            &rlibs,
            &library_entry(
                &api::template(&game.join(super::api_route::TEMPLATE))?,
                &[&project.bundle.manifest],
                sdk.commit(),
                id,
                &project.bundle.manifest.version.to_string(),
                &[],
            ),
            sdk.commit(),
            diagnostics.verbose,
        )
        .map_err(|error| super::Stopped::from(error).while_on(id))?;
        rlibs.insert(id, rlib);
        crate_names.insert(id, krate);
    }
    // `[[native.mixin]]` rows: their functions copied, patched and compiled beside the mods.
    let patch = super::patch::build(
        rust,
        game,
        out,
        projects,
        &rlibs,
        &crate_names,
        &sdk,
        |edition| rustc(rust, game, out, edition),
        diagnostics.verbose,
        on_step,
        patching,
    )?;
    let mut installed = runtime_libraries(rust, &sdk, game)?;
    for &index in &resolution.order {
        let id = projects[index].bundle.manifest.id.as_str();
        installed.push(rlibs.remove(id).expect("compiled in resolution order").path);
    }
    if let Some(patch) = patch {
        let name = patching.library();
        let source = out.join(format!("{name}.rs"));
        let template = api::template(&game.join(super::api_route::TEMPLATE))?;
        let mut entry = library_entry(&template, &[], sdk.commit(), &name, "0", &patch.installs);
        entry.push_str(PATCH_HOST_LINK);
        fs::write(&source, &entry).map_err(|e| e.to_string())?;
        let library = out.join(dylib_name(&name));
        let mut hash = Sha256::new();
        hash.update(&entry);
        for (_, path) in &patch.rlibs {
            hash.update(fs::read(path).map_err(|e| e.to_string())?);
        }
        let fingerprint = format!("{:x}", hash.finalize());
        let saved = library.with_extension("fingerprint");
        // Combined publications always compile their patch output, even if a
        // caller accidentally gave this group a previously used work directory.
        let unchanged = patching.group_key().is_none()
            && library.is_file()
            && fs::read_to_string(&saved).ok().as_deref() == Some(&fingerprint);
        let mut cmd = rustc(rust, game, out, "2024");
        cmd.args(["--crate-type", "dylib", "--crate-name", &name]);
        for (name, path) in wrapper_externs(&deps)? {
            cmd.arg("--extern")
                .arg(format!("{name}={}", path.display()));
        }
        for (name, path) in &patch.rlibs {
            cmd.arg("--extern")
                .arg(format!("{name}={}", path.display()));
        }
        cmd.arg("-o").arg(&library).arg(source);
        if !unchanged {
            super::run_verbose(
                cmd,
                tr("Compiling the patch library"),
                diagnostics.verbose,
                |_| {},
            )?;
            fs::write(saved, fingerprint).map_err(|e| e.to_string())?;
        }
        super::library_record::validate_exports(&library, &name)?;
        super::library_record::stamp(&library, sdk.commit(), &name, "0", true)?;
        super::library_record::note_patches(&library, &patch.targets)?;
        if let Some(member_changes) = &patch.member_changes {
            super::library_record::note_member_patches(&library, member_changes)?;
        }
        installed.push(library);
    }
    if diagnostics.timings {
        on_timings(None);
    }
    Ok((executable(package), installed))
}

/// The game's own executable, which loads the mods' libraries.
pub(super) fn executable(package: &Package) -> PathBuf {
    package.runtime.join("bin").join(crate::backend::CLIENT)
}

pub(super) fn refuse_closure_rlib(id: &str, name: &str, path: &Path) -> Result<(), String> {
    if matches!(
        name,
        "mod_api" | "mod_vocab" | "mod_points" | "horizon_mod_runtime" | "horizon_core"
    ) && path.extension().is_some_and(|ext| ext == "rlib")
    {
        return Err(trf(
            "Native mod {mod} links API closure crate {crate} as an rlib. Rebuild the SDK with a shared API closure.",
            &[("mod", id), ("crate", name)],
        ));
    }
    Ok(())
}

pub(super) fn dylib_name(krate: &str) -> String {
    format!(
        "{}{krate}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    )
}

pub(super) fn library_entry(
    template: &str,
    mods: &[&horizon_platform::mod_package::Manifest],
    build: &str,
    id: &str,
    version: &str,
    installs: &[String],
) -> String {
    api::main_rs(template, mods)
        .replace("mod_0::", "crate::")
        .replace(
            "/* NATIVE_BUILD */",
            &format!("{build} {id} {version} {}", crate::rust_toolchain::VERSION),
        )
        .replace(
            "/* MOD_REDIRECTS */",
            &installs
                .iter()
                .map(|i| format!("{i},\n"))
                .collect::<String>(),
        )
}

/// A direct rustc output verified once, before any consumer or patch can use it.
pub(super) struct Compiled {
    pub path: PathBuf,
    link: Link,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct Link {
    identity: String,
    sha256: String,
    // Covers the provider's source and its own links, even on a byte-identical rebuild.
    build: String,
}

impl Compiled {
    /// A library whose recorded inputs are `build`, for tests of what links it.
    #[cfg(test)]
    pub(super) fn built_from(build: &str) -> Self {
        Self {
            path: PathBuf::new(),
            link: Link {
                identity: String::new(),
                sha256: String::new(),
                build: build.to_owned(),
            },
        }
    }

    pub(super) fn hash_link(&self, hash: &mut Sha256) {
        hash.update(&self.link.build);
        hash.update(&self.link.sha256);
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Kept<L> {
    output: L,
    links: Vec<L>,
}

/// Direct builds have no Cargo fingerprint graph. Record every actual --extern edge, including
/// optional dependencies, and propagate the complete build identity through the graph.
fn keep_library(
    path: PathBuf,
    identity: String,
    mut inputs: Sha256,
    links: &[&Compiled],
    compile: impl FnOnce() -> Result<(), String>,
) -> Result<Compiled, String> {
    inputs.update(&identity);
    for library in links {
        library.hash_link(&mut inputs);
    }
    let build = format!("{:x}", inputs.finalize());
    let saved = path.with_extension("fingerprint");
    // A legacy, truncated or missing record cannot attest to a library's inputs or output.
    if let Some(kept) = fs::read(&saved)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Kept<Link>>(&bytes).ok())
        .filter(|kept| {
            kept.output.identity == identity
                && kept.output.build == build
                && kept.links.iter().eq(links.iter().map(|lib| &lib.link))
                && path.is_file()
                && library_record::sha256(&path).as_ref() == Ok(&kept.output.sha256)
        })
    {
        return Ok(Compiled {
            path,
            link: kept.output,
        });
    }
    compile()?;
    let link = Link {
        identity,
        sha256: library_record::sha256(&path)?,
        build,
    };
    fs::write(
        saved,
        serde_json::to_vec(&Kept {
            output: &link,
            links: links.iter().map(|lib| &lib.link).collect(),
        })
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(Compiled { path, link })
}

/// Keep libraries and fingerprints, but never let an include see a deleted file or a removed mod.
pub(super) fn prepare_output(out: &Path) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    super::clear_incoming(&out.join("staged"))
}

/// Compile the mod against the SDK and the verified libraries of its dependencies.
#[allow(clippy::too_many_arguments)]
pub(super) fn compile_mod<'a>(
    project: &api::Project<'_>,
    declared: &[dependencies::Dependency],
    out: &Path,
    rustc: impl Fn(&str) -> Command,
    library: impl Fn(&str) -> &'a PathBuf,
    rlibs: &std::collections::HashMap<&str, Compiled>,
    entry: &str,
    build: &str,
    verbose: bool,
) -> Result<(Compiled, String), String> {
    let id = project.bundle.manifest.id.as_str();
    let edition = project
        .cargo
        .get("package")
        .and_then(|p| p.get("edition"))
        .and_then(toml::Value::as_str)
        .unwrap_or("2015");
    let krate = project.crate_name();
    // Compile an isolated copy of the mod crate.
    let staged = out.join("staged").join(id);
    let inputs = super::package::stage_crate(project.bundle, &staged)?;
    let source = staged.join(
        project
            .cargo
            .get("lib")
            .and_then(|l| l.get("path"))
            .and_then(toml::Value::as_str)
            .unwrap_or("src/lib.rs"),
    );
    let mut cmd = rustc(edition);
    fs::write(source.with_file_name("__horizon_entry.rs"), entry).map_err(|e| e.to_string())?;
    let mut root = fs::read_to_string(&source).map_err(|e| e.to_string())?;
    check_entry_root(&root, id)?;
    root.push_str(
        "\n#[allow(unsafe_code)]\n#[path = \"__horizon_entry.rs\"] mod __horizon_entry;\n",
    );
    fs::write(&source, root).map_err(|e| e.to_string())?;
    cmd.args(["--crate-type", "dylib", "--crate-name", &krate])
        .arg("-C")
        .arg(format!("metadata={id}"));
    // `mod_points` is an extern only for a mod that names it (`api_dependencies`): it is empty
    // since the injection points were removed (#19576), and a later SDK may not ship it.
    for name in ["mod_api", "mod_vocab"] {
        refuse_closure_rlib(id, name, library(name))?;
        cmd.arg("--extern")
            .arg(format!("{name}={}", library(name).display()));
    }
    for (name, package) in project.api_dependencies() {
        cmd.arg("--extern")
            .arg(format!("{name}={}", library(package).display()));
    }
    let mut links = Vec::new();
    for dependency in declared {
        let Some(rlib) = rlibs.get(dependency.id.as_str()) else {
            continue;
        };
        links.push(rlib);
        cmd.arg("--extern").arg(format!(
            "{}={}",
            dependency.id.replace('-', "_"),
            rlib.path.display()
        ));
        if dependency.optional {
            cmd.arg("--cfg")
                .arg(format!("feature=\"{}\"", dependency.id));
        }
    }
    let library = out.join(dylib_name(&krate));
    let mut hash = Sha256::new();
    hash.update(build);
    hash.update(entry);
    hash.update(inputs);
    let version = &project.bundle.manifest.version;
    let identity = library_record::identity(build, id, version);
    let library = keep_library(library, identity, hash, &links, || {
        cmd.arg("--out-dir").arg(out).arg(&source);
        super::run_verbose(cmd, &compiling(id), verbose, |_| {})
    })?;
    library_record::validate_exports(&library.path, id)?;
    library_record::stamp(&library.path, build, id, version, false)?;
    Ok((library, krate))
}

/// Refuses mod `id`'s library file `name` when another library already takes it. Names compare
/// without case, as Windows' and macOS's default file systems do.
fn check_library_name(
    names: &mut std::collections::HashSet<String>,
    name: &str,
    id: &str,
) -> Result<(), String> {
    if !names.insert(name.to_ascii_lowercase()) {
        return Err(trf(
            "Native mod {mod} uses reserved or duplicate library file {file}. Choose a unique Cargo library name.",
            &[("mod", id), ("file", name)],
        ));
    }
    Ok(())
}

/// Refuses mod `id` when its crate root (`source`) forbids unsafe code: the generated library
/// entry appended to it exports `#[unsafe(no_mangle)]` functions, and `forbid` can't be lifted for
/// one module. A root this parser can't read is left to rustc, which reports it in its own words.
pub(super) fn check_entry_root(source: &str, id: &str) -> Result<(), String> {
    let Ok(file) = syn::parse_file(source) else {
        return Ok(());
    };
    if file.attrs.iter().any(|attr| forbids_unsafe(&attr.meta)) {
        return Err(trf(
            "{mod}: its crate root forbids unsafe code, which the launcher's generated library entry needs; use #![deny(unsafe_code)] instead",
            &[("mod", id)],
        ));
    }
    Ok(())
}

/// Whether the attribute `meta` forbids unsafe code: `forbid(unsafe_code)`, or a `cfg_attr` (nested
/// ones too) carrying it. The launcher doesn't evaluate cfg predicates, so any predicate counts.
fn forbids_unsafe(meta: &syn::Meta) -> bool {
    let syn::Meta::List(list) = meta else {
        return false;
    };
    let Ok(items) = list.parse_args_with(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
    ) else {
        return false;
    };
    if list.path.is_ident("forbid") {
        items.iter().any(|lint| lint.path().is_ident("unsafe_code"))
    } else if list.path.is_ident("cfg_attr") {
        // The first item is the predicate; the rest are the attributes it applies.
        items.iter().skip(1).any(forbids_unsafe)
    } else {
        false
    }
}

/// What the build log and a failure call compiling mod `id`: a failure starts
/// "Compiling <id> failed".
pub fn compiling(id: &str) -> String {
    trf("Compiling {mod}", &[("mod", id)])
}

/// The launcher's rules for a native build: raised whenever the launcher changes which mods it
/// builds, with which crates, the cargo arguments, the compiler plan or how it stages. A build
/// made by other rules is not used again, neither cargo's output nor the finished one: the next
/// Play builds anew, and a mod those rules left out gets its chance.
pub(crate) const RULES: u32 = 6;

/// The folder a registry build's cargo output is kept in, under `native/prebuilt-build`: one per
/// game build, Rust toolchain and launcher settings ([`RULES`]). Inside one, cargo's
/// own fingerprints decide what to rebuild.
fn kept_build(rust: &Toolchain, package: &Package) -> Result<String, String> {
    let sdk = identity(&package.runtime)?;
    let mut hasher = Sha256::new();
    hasher.update(RULES.to_le_bytes());
    hasher.update(rust_toolchain::VERSION.as_bytes());
    hasher.update(rust.host.target.as_bytes());
    // The package's files reach rustc and the linker through the compiler plan, which cargo
    // doesn't fingerprint: a package any of whose files differ is another key. Each file is known
    // by its slice, path, length and modified time, read from the slices themselves (the whole
    // game they are linked into is laid out again every build): a downloaded package was checked
    // against its release's sums when it was unpacked, and a rebuilt local SDK writes its files
    // anew.
    let mut files = Vec::new();
    for (name, slice) in [
        ("runtime", &package.runtime),
        ("api", &package.api),
        ("engine", &package.engine),
    ] {
        sdk_files(slice, Path::new(name), &mut files).map_err(|e| e.to_string())?;
    }
    files.sort();
    for (path, length, modified) in files {
        hasher.update(path.as_bytes());
        hasher.update(length.to_le_bytes());
        hasher.update(modified.to_le_bytes());
    }
    let revision = sdk.commit();
    Ok(format!(
        "{}-{}",
        revision.get(..12).unwrap_or(revision),
        short_hash(&format!("{:x}", hasher.finalize()))
    ))
}

/// Each file under `folder` (shown as `shown`): its path, length and modified time in nanoseconds.
fn sdk_files(
    folder: &Path,
    shown: &Path,
    out: &mut Vec<(String, u64, u128)>,
) -> std::io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        let path = shown.join(entry.file_name());
        if meta.is_dir() {
            sdk_files(&entry.path(), &path, out)?;
        } else {
            let modified = meta
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos());
            out.push((path.to_string_lossy().into_owned(), meta.len(), modified));
        }
    }
    Ok(())
}

/// The key of the mods folder a build stages: one staging folder per instance (or per CLI or
/// export folder), so instances never restage each other's files.
fn mods_key(mods: &Path) -> Result<String, String> {
    let path = mods
        .canonicalize()
        .map_err(|e| format!("{}: {e}", mods.display()))?;
    Ok(format!(
        "{:x}",
        Sha256::digest(path.to_string_lossy().as_bytes())
    ))
}

fn short_hash(hex: &str) -> &str {
    hex.get(..16).unwrap_or(hex)
}

/// The runtime shipped beside the prebuilt executable, for every native build route: every shared
/// library the package's `runtime` slice records under `deps/` (taken from `game`, the package or
/// its runtime slice), the standard library and, on Windows, the MinGW runtime the GNU DLLs import.
/// The package's own record is the list, so a library the game gains ships without a launcher
/// change.
pub(super) fn runtime_libraries(
    rust: &Toolchain,
    sdk: &Identity,
    game: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut runtime = game_libraries(sdk, game)?;
    runtime.push(standard_library(rust)?);
    if rust.host.target == rust_toolchain::WINDOWS_X64_TARGET {
        // The SDK's GNU DLLs import libgcc, which in turn imports libwinpthread.
        // The compiler finds both through PATH during linking. The game loads them beside its executable.
        let mingw = rust.mingw_bin();
        for name in ["libgcc_s_seh-1.dll", "libwinpthread-1.dll"] {
            let library = mingw.join(name);
            if !library.is_file() {
                return Err(trf(
                    "The toolchain runtime library {file} is missing.",
                    &[("file", &library.display().to_string())],
                ));
            }
            runtime.push(library);
        }
    }
    Ok(runtime)
}

/// The shared libraries of the game itself, as [`runtime_libraries`] finds them.
pub(super) fn game_libraries(sdk: &Identity, game: &Path) -> Result<Vec<PathBuf>, String> {
    let runtime: Vec<PathBuf> = sdk
        .slices()?
        .runtime
        .iter()
        .filter(|name| {
            name.starts_with("deps/")
                && [".so", ".dll", ".dylib"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
        })
        .map(|name| game.join(name))
        .collect();
    if runtime.is_empty() {
        return Err(tr("The prebuilt game records no runtime libraries.").to_string());
    }
    Ok(runtime)
}

#[cfg(test)]
mod group_patching_tests {
    use super::*;

    #[test]
    fn combined_sdk_refuses_a_destination_that_cannot_be_cleared() {
        let root = tempfile::tempdir().unwrap();
        let package = Package::at(&root.path().join("sdk"));
        for slice in [&package.runtime, &package.api, &package.engine] {
            fs::create_dir_all(slice).unwrap();
        }
        fs::write(package.runtime.join("runtime.txt"), b"real SDK file").unwrap();
        let combined = root.path().join("combined");
        fs::write(&combined, b"unrelated ordinary file").unwrap();
        assert!(package.whole(&combined).is_err());
        assert_eq!(fs::read(&combined).unwrap(), b"unrelated ordinary file");
        fs::remove_file(&combined).unwrap();
        fs::create_dir(&combined).unwrap();
        fs::write(combined.join("old.txt"), b"stale").unwrap();
        package.whole(&combined).unwrap();
        assert!(!combined.join("old.txt").exists());
        assert_eq!(
            fs::read(combined.join("runtime.txt")).unwrap(),
            b"real SDK file"
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn ordinary_combined_sdk_survives_an_unrelated_locked_old_file() {
        let root = tempfile::tempdir().unwrap();
        let package = Package::at(&root.path().join("sdk"));
        for slice in [&package.runtime, &package.api, &package.engine] {
            fs::create_dir_all(slice).unwrap();
        }
        fs::write(package.runtime.join("runtime.txt"), b"real SDK file").unwrap();
        let combined = root.path().join("combined");
        let stale = combined.join("leftover");
        let old = stale.join("old.txt");
        fs::create_dir_all(&stale).unwrap();
        fs::write(&old, b"old unrelated file").unwrap();
        #[cfg(windows)]
        let _lock = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                // Share read and write, but deny deletion as when a launcher still holds a file.
                // Allow the test and link_tree to inspect the locked file's metadata.
                .share_mode(0x1 | 0x2)
                .open(&old)
                .unwrap()
        };
        #[cfg(unix)]
        let _lock = {
            use std::os::unix::fs::PermissionsExt;
            struct Restore(PathBuf);
            impl Drop for Restore {
                fn drop(&mut self) {
                    let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
                }
            }
            fs::set_permissions(&stale, fs::Permissions::from_mode(0o500)).unwrap();
            Restore(stale.clone())
        };
        let cleared = fs::remove_dir_all(&combined);
        // Root may bypass Unix directory permissions. Ordinary hosted users and Windows
        // deny-delete handles must exhibit the actual failing filesystem operation.
        #[cfg(unix)]
        if cleared.is_ok() {
            eprintln!("cannot reproduce a locked-directory removal on this privileged filesystem");
            return;
        }
        assert!(
            cleared.is_err(),
            "the old file must actually prevent the cleanup"
        );
        // Strict author/mixed group work must fail before adding anything to the incomplete SDK.
        assert!(package.whole_for_build(&combined, false, true).is_err());
        assert!(!combined.join("runtime.txt").exists());
        assert_eq!(
            package.whole_for_build(&combined, false, false).unwrap(),
            combined
        );
        assert_eq!(
            fs::read(combined.join("runtime.txt")).unwrap(),
            b"real SDK file"
        );
        assert!(old.exists());

        // A leftover at a path in the current SDK is different: never link against stale bytes.
        fs::create_dir_all(package.engine.join("leftover")).unwrap();
        fs::write(package.engine.join("leftover/old.txt"), b"another SDK file").unwrap();
        let expected = trf(
            "The prebuilt game's slices both hold {file}.",
            &[("file", &old.display().to_string())],
        );
        assert_eq!(package.whole(&combined).unwrap_err(), expected);
        drop(_lock);
        assert_eq!(fs::read(old).unwrap(), b"old unrelated file");
    }

    #[test]
    fn group_sdk_requires_an_unoccupied_destination() {
        let root = tempfile::tempdir().unwrap();
        let package = Package::at(&root.path().join("sdk"));
        for slice in [&package.runtime, &package.api, &package.engine] {
            fs::create_dir_all(slice).unwrap();
        }
        fs::write(package.runtime.join("runtime.txt"), b"real SDK file").unwrap();
        let occupied = root.path().join("occupied");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("old.txt"), b"previous SDK input").unwrap();
        assert!(package.whole_for_build(&occupied, true, false).is_err());
        assert!(package.whole_for_build(&occupied, true, true).is_err());
        assert_eq!(
            fs::read(occupied.join("old.txt")).unwrap(),
            b"previous SDK input"
        );
        assert!(!occupied.join("runtime.txt").exists());
        let fresh = root.path().join("fresh");
        assert_eq!(package.whole_for_build(&fresh, true, true).unwrap(), fresh);
        let dedicated = root.path().join("dedicated");
        package.whole_for_build(&dedicated, false, true).unwrap();
        fs::write(dedicated.join("old.txt"), b"previous package scratch").unwrap();
        package.whole_for_build(&dedicated, false, true).unwrap();
        assert!(!dedicated.join("old.txt").exists());
        assert_eq!(
            fs::read(dedicated.join("runtime.txt")).unwrap(),
            b"real SDK file"
        );
        assert_eq!(
            fs::read(fresh.join("runtime.txt")).unwrap(),
            b"real SDK file"
        );
    }

    #[test]
    fn author_group_publications_never_reuse_an_old_output_unit() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("prebuilt-build");
        let old = fresh_group_dir(&cache).unwrap();
        let old_patch = old.path().join("old-patch.dll");
        fs::write(&old_patch, b"previous output, possibly modified").unwrap();
        fs::write(old.path().join("old-patch.fingerprint"), b"matching inputs").unwrap();
        let fresh = fresh_group_dir(&cache).unwrap();
        assert_ne!(old.path(), fresh.path());
        assert_eq!(fresh.path().parent(), Some(cache.as_path()));
        assert_eq!(fs::read_dir(fresh.path()).unwrap().count(), 0);
        assert_eq!(
            fs::read(old_patch).unwrap(),
            b"previous output, possibly modified"
        );
    }

    #[test]
    fn a_group_names_every_patch_crate_uniquely_and_always_lines_up() {
        let key = "a".repeat(64);
        let other = "b".repeat(64);
        let group = Patching::for_group(&key);
        assert_eq!(group.group_key(), Some(key.as_str()));
        assert_eq!(group.library(), format!("horizon_patch_group_{key}"));
        assert_eq!(group.krate(), format!("horizon_patched_group_{key}"));
        assert_eq!(
            group.shared(&[]),
            format!("horizon_registry_deps_group_{key}")
        );
        assert!(group.lines_up("any::function"));
        assert_ne!(group.library(), Patching::for_group(&other).library());
        let ordinary = Patching::for_mod("my-mod");
        assert_eq!(ordinary.group_key(), None);
        assert_eq!(ordinary.library(), "horizon_patch_my_mod");
        assert_eq!(ordinary.krate(), "horizon_patched_my_mod");
        assert!(ordinary.lines_up("any::function"));
        assert_eq!(Patching::default().library(), "horizon_patch");
        assert!(!Patching::default().lines_up("any::function"));
    }
}

#[cfg(test)]
mod tests;
