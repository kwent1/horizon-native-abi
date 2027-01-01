//! Mods that bring ready-made builds (`docs/ready-made-native-mods.md`): choosing the ones that
//! can be installed as they are, without Rust or a compiler, and making them for a mod's author.
use super::prebuilt::Patching;
use super::{
    dependencies, library_record, prebuilt, ready_group, ready_policy, ready_runtime, Bundle,
};
use crate::i18n::{tr, trf};
use crate::rust_toolchain;
use horizon_platform::mod_package::prebuilt::{self as format, Build, Library, Role};
use horizon_platform::mod_package::Manifest;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
#[path = "ready/group_pack.rs"]
pub(in crate::native_mods) mod group_pack;

/// Whether the mod in `dir` left its source out: only its ready-made builds can play.
pub(super) fn sourceless(dir: &Path) -> bool {
    !dir.join("src").is_dir()
}

/// The digest of the files a mod's builds are made from.
fn source_digest(files: &BTreeMap<String, Vec<u8>>) -> String {
    super::digest(
        files
            .iter()
            .filter(|(name, _)| format::is_source(name))
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    )
}

/// Independently check the bytes a player receives even when the author omitted src/.
pub(super) fn retained_digest(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    hash.update(b"horizon-group-retained-files-v2\0");
    for (name, bytes) in files
        .iter()
        .filter(|(name, _)| !format::holds(name) && !name.starts_with("src/"))
    {
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

/// Only a record explicitly declaring the group format is evidence of an
/// author-combined package. Unknown formats and orphan libraries may be ordinary
/// packages. The version is intent, never proof that an image can be used.
/// The player's usable v1 image takes precedence later, in `GroupOffer::for_build`.
fn group_required(files: &BTreeMap<String, Vec<u8>>) -> bool {
    #[derive(serde::Deserialize)]
    struct Version {
        version: u32,
    }
    places(files).into_iter().any(|(revision, target)| {
        let record = format!("{}{}", format::folder(&revision, &target), format::RECORD);
        files.get(&record).is_some_and(|bytes| {
            serde_json::from_slice::<Version>(bytes)
                .is_ok_and(|record| record.version == format::GROUP_RECORD_VERSION)
        })
    })
}

/// A structurally checked record can name the rest of a refused group, but is never
/// an admitted build. Keep its roster even after the selected SDK filters every image.
fn group_members(
    manifest: &Manifest,
    files: &BTreeMap<String, Vec<u8>>,
    revision: &str,
) -> Vec<String> {
    let mut slots = places(files);
    if let Some(host) = rust_toolchain::host() {
        if let Some(at) = slots
            .iter()
            .position(|(game, target)| game == revision && target == host.target)
        {
            slots.swap(0, at);
        }
    }
    for (game, target) in slots {
        let record = format!("{}{}", format::folder(&game, &target), format::RECORD);
        let Some(build) = files
            .get(&record)
            .and_then(|bytes| Build::parse(bytes, &game, &target).ok())
        else {
            continue;
        };
        if build.id != manifest.id || build.mod_version != manifest.version {
            continue;
        }
        if let Some(group) = build.group {
            return group
                .plan
                .members
                .into_iter()
                .map(|member| member.id)
                .collect();
        }
    }
    Vec::new()
}

/// An all-refused group must not be retried through a stock compile in the
/// normal player path. Retain declared group intent here: a selected v1 may
/// have been rejected by the actual SDK check on the previous attempt.
pub(super) fn requires_group(bundle: &Bundle) -> bool {
    bundle.dir.join(format::FOLDER).is_dir()
        && super::package::checked_files(bundle).map_or(true, |files| group_required(&files))
}

#[derive(Default)]
pub(super) struct GroupOffer {
    required: bool,
    retained_sha256: Option<String>,
    members: Vec<String>,
}

impl GroupOffer {
    /// The selected v1 has passed all checks, including the caller's actual
    /// SDK fingerprint filter. Other builds in the package cannot displace it.
    fn for_build(self, build: Option<&Build>) -> Self {
        if build.is_some_and(|build| build.version == format::RECORD_VERSION) {
            Self::default()
        } else {
            self
        }
    }
}

pub(super) struct Offer {
    pub build: Result<Option<Build>, String>,
    pub group: GroupOffer,
}

impl Offer {
    pub(super) fn empty() -> Self {
        Self {
            build: Ok(None),
            group: GroupOffer::default(),
        }
    }
}

pub(super) fn offer(bundle: &Bundle, revision: &str) -> Offer {
    // The group can be of another revision/target: it must still be noticed before fallback.
    if !bundle.dir.join(format::FOLDER).is_dir() {
        return Offer::empty();
    }
    match super::package::checked_files(bundle) {
        Ok(files) => offer_in_files(&bundle.manifest, &files, revision),
        // The entire package could not be checked; unlike a successfully
        // read unknown record, it is not safe evidence of standalone source.
        Err(error) => Offer {
            build: Err(error),
            group: GroupOffer {
                required: true,
                ..GroupOffer::default()
            },
        },
    }
}

fn offer_in_files(manifest: &Manifest, files: &BTreeMap<String, Vec<u8>>, revision: &str) -> Offer {
    let build = in_files(manifest, files, revision);
    let required = group_required(files);
    Offer {
        build,
        group: GroupOffer {
            required,
            retained_sha256: required.then(|| retained_digest(files)),
            members: if required {
                group_members(manifest, files, revision)
            } else {
                Vec::new()
            },
        },
    }
}

/// A checked ready image, for callers that only inspect suitability.
pub(super) fn of(bundle: &Bundle, revision: &str) -> Result<Option<Build>, String> {
    offer(bundle, revision).build
}

/// [`of`] the package with `manifest` and `files`.
pub(crate) fn in_files(
    manifest: &Manifest,
    files: &BTreeMap<String, Vec<u8>>,
    revision: &str,
) -> Result<Option<Build>, String> {
    let Some(host) = rust_toolchain::host() else {
        return Ok(None);
    };
    let record = format!(
        "{}{}",
        format::folder(revision, host.target),
        format::RECORD
    );
    if !files.contains_key(&record) {
        return Ok(None);
    }
    let build = read(files, revision, host.target)?;
    if let Some(group) = &build.group {
        let (input, _) = group
            .member(&build.id)
            .ok_or("the group does not contain this mod")?;
        if input.retained_sha256 != retained_digest(files) {
            return Err(tr("the published files of the author-combined mod have changed").into());
        }
    }
    let (id, version) = (&manifest.id, &manifest.version);
    if build.id != *id || build.mod_version != *version {
        return Err(tr("it was made for another version of the mod").into());
    }
    if build.rust != rust_toolchain::VERSION {
        return Err(tr("it was made with another release of Rust").into());
    }
    let source = files.keys().any(|name| name.starts_with("src/"));
    if source && build.source_sha256 != source_digest(files) {
        return Err(tr("the mod's source has changed since it was made").into());
    }
    let own = build.library(Role::Mod).expect("a checked record");
    if own.identity != library_record::identity(revision, id, version) {
        return Err(tr("it was made for another build of the game").into());
    }
    let std = |library: &Library| prebuilt::is_standard_library(&library.file);
    if !build.libraries.iter().any(std) {
        return Err(tr("it doesn't bring Rust's standard library").into());
    }
    Ok(Some(build))
}

/// The build of `files` for `revision` and `target`, every library of it matching its record.
fn read(files: &BTreeMap<String, Vec<u8>>, revision: &str, target: &str) -> Result<Build, String> {
    let record = format!("{}{}", format::folder(revision, target), format::RECORD);
    let bytes = files
        .get(&record)
        .ok_or_else(|| format!("{record} is missing"))?;
    let build = Build::parse(bytes, revision, target)?;
    for library in &build.libraries {
        let path = build.path(&library.file);
        let bytes = files
            .get(&path)
            .ok_or_else(|| format!("{path} is missing"))?;
        build.check(library, bytes)?;
    }
    Ok(build)
}

/// A mod as [`choose`] sees it.
pub(super) struct Candidate {
    pub id: String,
    /// Its ready-made build for this game, if it has a usable one.
    pub build: Option<Build>,
    /// Whether it can be compiled here instead.
    pub source: bool,
    /// The mods of this set whose code it uses.
    pub links: Vec<String>,
    /// The game functions its source changes, each with whether that can line up around the
    /// function's body.
    pub changes: Vec<(String, bool)>,
    /// Whether it fills a published loop, whose function only the game's own files name.
    pub loops: bool,
    pub group_required: bool,
    pub retained_sha256: Option<String>,
    pub group_members: Vec<String>,
    pub unusable_reason: Option<String>,
}

impl Candidate {
    pub fn of(
        bundle: &Bundle,
        declared: &[dependencies::Dependency],
        present: &BTreeSet<&str>,
        build: Option<Build>,
        group: GroupOffer,
        unusable_reason: Option<String>,
    ) -> Self {
        let native = bundle.native();
        let group = group.for_build(build.as_ref());
        Self {
            id: bundle.manifest.id.clone(),
            source: !sourceless(&bundle.dir),
            links: declared
                .iter()
                .filter(|dependency| present.contains(dependency.id.as_str()))
                .map(|dependency| dependency.id.clone())
                .collect(),
            changes: (native.mixin.iter())
                .map(|row| (row.target.clone(), super::patch::may_link(row)))
                .collect(),
            loops: !native.r#loop.is_empty(),
            build,
            group_required: group.required,
            retained_sha256: group.retained_sha256,
            group_members: group.members,
            unusable_reason,
        }
    }
}

/// Why a mod can't play with the others without an allowed compilation.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unusable {
    pub id: String,
    pub why: String,
    /// All selected members of a group must be isolated as one unit.
    pub group: Vec<String>,
}

fn group_inputs(mods: &[Candidate]) -> Vec<ready_group::Candidate<'_>> {
    mods.iter()
        .map(|candidate| ready_group::Candidate {
            id: &candidate.id,
            build: candidate.build.as_ref(),
            source: candidate.source,
            links: &candidate.links,
            retained_sha256: candidate.retained_sha256.as_deref(),
            group_required: candidate.group_required,
            group_members: &candidate.group_members,
            unusable_reason: candidate.unusable_reason.as_deref(),
        })
        .collect()
}

fn group_refusal(refused: ready_group::Refused) -> Unusable {
    Unusable {
        id: refused.ids.first().cloned().unwrap_or_default(),
        why: refused.why,
        group: refused.ids,
    }
}

fn check_groups(mods: &[Candidate]) -> Result<(), Unusable> {
    ready_group::validate(
        &group_inputs(mods),
        horizon_platform::mod_build::api_gen::functions::key,
    )
    .map_err(group_refusal)
}

/// The mods of `mods` (in load order) installed from their ready-made builds; the others compile.
///
/// A ready-made build is used only beside the same libraries it was made with. Any number of mods
/// can change a game function around its body, but only one library can change the body itself:
/// mods that both do are compiled together, which merges their changes. A mod whose build can't be used and that has no source is refused, with the reason.
pub(super) fn choose(mods: Vec<Candidate>) -> Result<BTreeMap<String, Build>, Unusable> {
    check_groups(&mods)?;
    let key = |target: &String| horizon_platform::mod_build::api_gen::functions::key(target);
    let mut ready: BTreeMap<String, Build> = BTreeMap::new();
    let mut why: HashMap<String, String> = HashMap::new();
    for candidate in &mods {
        match &candidate.build {
            Some(build) => {
                ready.insert(candidate.id.clone(), build.clone());
            }
            None => {
                why.insert(
                    candidate.id.clone(),
                    trf(
                        "{mod} has no ready-made build for this version of the game, and doesn't bring its source. Its author has to make one.",
                        &[("mod", &candidate.id)],
                    ),
                );
            }
        }
    }
    loop {
        let compiled = |id: &str| !ready.contains_key(id);
        let mut out: Option<(String, String)> = None;
        // The last mods first: when two can't play together, the one loaded first stays.
        'find: for (at, candidate) in mods.iter().enumerate().rev() {
            let id = &candidate.id;
            let Some(build) = ready.get(id) else {
                continue;
            };
            // A group is an indivisible ready-made set even when its author included source.
            let can_recompile = candidate.source && !candidate.group_required;
            let linked: BTreeSet<&String> = candidate.links.iter().collect();
            let optional_added =
                candidate.source && linked.iter().any(|link| !build.links.contains_key(*link));
            let other_library = build.links.iter().find(|(link, made_with)| {
                !linked.contains(link)
                    || ready.get(*link).is_none_or(|used| used.link != **made_with)
            });
            if let Some((library, _)) = other_library {
                out = Some((
                    id.clone(),
                    trf(
                        "{mod} was made with another build of {library}. Its author has to make {mod} again with this one.",
                        &[("mod", id), ("library", library)],
                    ),
                ));
                break 'find;
            }
            if optional_added {
                out = Some((id.clone(), String::new()));
                break 'find;
            }
            for (other_at, other) in mods.iter().enumerate() {
                if other_at == at {
                    continue;
                }
                if compiled(&other.id) && other.links.contains(id) {
                    out = Some((
                        id.clone(),
                        trf(
                            "{other} has to be compiled together with {mod}, which doesn't bring its source.",
                            &[("other", &other.id), ("mod", id)],
                        ),
                    ));
                    break 'find;
                }
                let theirs: Vec<String> = match ready.get(&other.id) {
                    Some(other) => other.patches.iter().map(key).collect(),
                    // Whether a change that is compiled here can really line up shows only then,
                    // so that is tried just where the two can't be compiled together.
                    None => (other.changes.iter())
                        .filter(|(_, around)| can_recompile || !around)
                        .map(|(function, _)| key(function))
                        .collect(),
                };
                let clash = build
                    .patches
                    .iter()
                    .find(|function| theirs.contains(&key(function)));
                // Which function a loop to be compiled is in isn't known yet.
                let loops = compiled(&other.id) && other.loops && !build.patches.is_empty();
                if let Some(function) = clash.or(loops.then(|| &build.patches[0])) {
                    out = Some((
                        id.clone(),
                        trf(
                            "{mod} and {other} both change the inside of the game's {function}, and can't be put together without the source of both.",
                            &[("mod", id), ("other", &other.id), ("function", function)],
                        ),
                    ));
                    // One without source can only stay as it is, so the other one gives way.
                    if can_recompile || !other.source || other.group_required || compiled(&other.id)
                    {
                        break 'find;
                    }
                }
            }
        }
        let Some((id, reason)) = out else {
            break;
        };
        let group = ready_group::affected_group(&group_inputs(&mods), &id);
        if mods
            .iter()
            .any(|candidate| candidate.id == id && candidate.group_required)
        {
            return Err(Unusable {
                id,
                why: if reason.is_empty() {
                    "the author-combined group cannot be compiled again on the player's computer"
                        .into()
                } else {
                    reason
                },
                group,
            });
        }
        ready.remove(&id);
        why.insert(id, reason);
    }
    let refused = |candidate: &&Candidate| !candidate.source && !ready.contains_key(&candidate.id);
    // One that has no build at all is the reason others can't use theirs.
    let none = mods.iter().find(|c| c.build.is_none() && refused(c));
    match none.or_else(|| mods.iter().rev().find(refused)) {
        Some(candidate) => Err(Unusable {
            id: candidate.id.clone(),
            why: why.remove(&candidate.id).unwrap_or_default(),
            group: Vec::new(),
        }),
        None => Ok(ready),
    }
}

/// Selects only images that can already play together. Unlike [`choose`], a refusal is
/// returned immediately; a source-bearing mod is not treated as a compile candidate.
pub(super) fn choose_prebuilt_only(
    mods: Vec<Candidate>,
    invalid: &HashMap<String, String>,
) -> Result<BTreeMap<String, Build>, Unusable> {
    check_groups(&mods)?;
    let inputs: Vec<_> = mods
        .iter()
        .map(|candidate| ready_policy::Input {
            id: &candidate.id,
            source: candidate.source,
            links: &candidate.links,
            image: candidate.build.as_ref().map(|build| ready_policy::Image {
                link: &build.link,
                links: &build.links,
                patches: &build.patches,
            }),
        })
        .collect();
    let key = horizon_platform::mod_build::api_gen::functions::key;
    ready_policy::validate(&inputs, key).map_err(|refused| {
        use ready_policy::Refused;
        let (id, why) = match refused {
            Refused::Missing { id } => {
                let why = match invalid.get(id) {
                    Some(why) => trf(
                        "{mod} has no usable ready-made build: {why}. Ask its author for a matching package; --prebuilt-only will not compile it.",
                        &[("mod", id), ("why", why)],
                    ),
                    None => trf(
                        "{mod} has no ready-made build for this game version and platform. Its author has to make one; --prebuilt-only will not compile it.",
                        &[("mod", id)],
                    ),
                };
                (id, why)
            }
            Refused::Linked { id, dependency } => (
                id,
                trf(
                    "{mod} was made with another build of {library}. Ask its author for a matching package; --prebuilt-only will not compile it.",
                    &[("mod", id), ("library", dependency)],
                ),
            ),
            Refused::Added { id, dependency } => (
                id,
                trf(
                    "{mod} was not made with the installed optional dependency {library}. Ask its author for a matching package; --prebuilt-only will not compile it.",
                    &[("mod", id), ("library", dependency)],
                ),
            ),
            Refused::Body { id, other, function } => (
                id,
                trf(
                    "{mod} and {other} both change the inside of the game's {function}. Disable one or ask for a compatible ready-made combination; --prebuilt-only will not compile them together.",
                    &[("mod", id), ("other", other), ("function", function)],
                ),
            ),
        };
        Unusable {
            id: id.to_owned(),
            why,
            group: ready_group::affected_group(&group_inputs(&mods), id),
        }
    })?;
    Ok(mods
        .into_iter()
        .map(|candidate| (candidate.id, candidate.build.expect("validated ready set")))
        .collect())
}

/// The game functions (keys) that the `ready` mods change, which what is compiled beside them
/// lines up with.
pub(super) fn functions(ready: &BTreeMap<String, Build>) -> BTreeSet<String> {
    (ready.values())
        .flat_map(|build| build.patches.iter().chain(&build.lines))
        .map(|function| horizon_platform::mod_build::api_gen::functions::key(function))
        .collect()
}

/// The SHA-256 of the compiled game's own record, which names each of its libraries' digests.
pub(super) fn sdk_digest(package: &prebuilt::Package) -> Result<String, String> {
    library_record::sha256(&package.runtime.join(prebuilt::IDENTITY))
}

/// Refuse links anywhere in the managed runtime path before reading the SDK
/// identity, and require that the identity is an ordinary file in that directory.
pub(super) fn check_sdk_runtime_path(game: &prebuilt::Package) -> Result<(), String> {
    let build_dir = crate::backend::build_dir();
    if !game.runtime.starts_with(build_dir.join("native")) {
        return Err(tr(
            "The prebuilt game's runtime is outside the native cache. Reinstall a correct SDK.",
        )
        .into());
    }
    // Validate the whole managed cache path, including the runtime directory itself,
    // without following symlinks or junctions before checking its actual bytes.
    crate::native_cache::checked_tree(&build_dir, &game.runtime).map_err(super::cache_error)?;
    if crate::native_cache::checked(&game.runtime.join(prebuilt::IDENTITY), false)
        .map_err(super::cache_error)?
        .is_none()
    {
        return Err(tr("The prebuilt game has no runtime record. Reinstall a correct SDK.").into());
    }
    Ok(())
}

/// The strict route must not reuse stale bytes from an SDK extraction even when
/// the record and the SDK's length stamp look unchanged.
pub(super) fn check_sdk_runtime(
    game: &prebuilt::Package,
    sdk_digest: &str,
    executable: &Path,
    libraries: &[PathBuf],
) -> Result<(), String> {
    check_sdk_runtime_path(game)?;
    ready_runtime::verify(
        &game.runtime,
        &game.runtime.join(prebuilt::IDENTITY),
        sdk_digest,
        std::iter::once(executable).chain(libraries.iter().map(PathBuf::as_path)),
        crate::native_cache::linked,
        library_record::sha256,
    )
    .map_err(|error| {
        use ready_runtime::Error;
        match error {
            Error::Record(why) => trf(
                "The prebuilt game record could not be checked: {why}. Reinstall a correct SDK.",
                &[("why", &why)],
            ),
            Error::ChangedRecord => tr("The prebuilt game record changed during the ready-made build check. Reinstall a correct SDK.").to_owned(),
            Error::UnsafePath(file) => trf(
                "The prebuilt game lists an unsafe runtime image: {file}. Reinstall a correct SDK.",
                &[("file", &file)],
            ),
            Error::Unlisted(file) => trf(
                "The prebuilt game record doesn't list the SHA-256 of {file}. Reinstall a correct SDK.",
                &[("file", &file)],
            ),
            Error::Read { file, why } => trf(
                "The prebuilt game's {file} could not be checked: {why}. Reinstall a correct SDK.",
                &[("file", &file), ("why", &why)],
            ),
            Error::Altered(file) => trf(
                "The prebuilt game's {file} doesn't match its recorded SHA-256. Reinstall a correct SDK before trying --prebuilt-only.",
                &[("file", &file)],
            ),
        }
    })
}

/// Only actual fixed bodies of author-combined groups; a normal mixed source build
/// must also compare its *actual* resulting patch with these before installation.
pub(super) fn group_bodies(ready: &BTreeMap<String, Build>) -> BTreeMap<String, String> {
    ready
        .values()
        .filter(|build| build.group.is_some())
        .flat_map(|build| {
            build.patches.iter().map(move |target| {
                (
                    horizon_platform::mod_build::api_gen::functions::key(target),
                    build.id.clone(),
                )
            })
        })
        .collect()
}

/// The exact group image hashes also form the installation's staging check. A fresh
/// hash of an altered input is not a replacement for its checked package commitment.
pub(super) fn group_files(
    ready: &BTreeMap<String, Build>,
) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    for build in ready.values().filter(|build| build.group.is_some()) {
        build.validate_group()?;
        for library in &build.libraries {
            if files
                .insert(library.file.clone(), library.sha256.clone())
                .is_some_and(|previous| previous != library.sha256)
            {
                return Err(format!("conflicting group image {}", library.file));
            }
        }
    }
    Ok(files)
}

/// The mod/patch rows which must actually load. Support files have checked hashes but
/// no descriptor row (the native loader opens them as ordinary linked dependencies).
pub(super) fn group_rows(
    ready: &BTreeMap<String, Build>,
) -> Result<BTreeMap<String, library_record::Library>, String> {
    let mut rows = BTreeMap::new();
    for build in ready.values().filter(|build| build.group.is_some()) {
        build.validate_group()?;
        for library in build
            .libraries
            .iter()
            .filter(|library| library.role != Role::Support)
        {
            let row = library_record::Library {
                file: library.file.clone(),
                sha256: library.sha256.clone(),
                kind: if library.role == Role::Patch {
                    "patch"
                } else {
                    "mod"
                }
                .into(),
                mod_id: build.id.clone(),
                identity: library.identity.clone(),
            };
            if rows.insert(library.file.clone(), row).is_some() {
                return Err(format!("duplicate group descriptor {}", library.file));
            }
        }
    }
    Ok(rows)
}

pub(super) fn group_retained(
    ready: &BTreeMap<String, Build>,
) -> Result<BTreeMap<String, String>, String> {
    ready
        .values()
        .filter_map(|build| build.group.as_ref().map(|group| (build, group)))
        .map(|(build, group)| {
            let (input, _) = group.member(&build.id).ok_or("missing group member")?;
            Ok((build.id.clone(), input.retained_sha256.clone()))
        })
        .collect()
}

/// The libraries of the `ready` mods (each with the folder it was unpacked into), in their order:
/// first what they load, then the mods, then their changes to the game. `installed` are the files
/// already going beside the game: one of the same name must be the same file.
pub(super) fn libraries(
    ready: &[(&Path, &Build)],
    installed: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let mut names: HashMap<String, PathBuf> = HashMap::new();
    let name = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
    };
    for path in installed {
        names.insert(name(path), path.clone());
    }
    let mut out = Vec::new();
    for role in [Role::Support, Role::Mod, Role::Patch] {
        for (dir, build) in ready {
            for library in build.libraries.iter().filter(|l| l.role == role) {
                let path = dir.join(build.path(&library.file));
                if build.group.is_some() {
                    // These are previously checked package paths. Reject a changed regular file
                    // (including a substituted link) before it is copied or recorded.
                    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
                    if !meta.is_file()
                        || crate::native_cache::linked(&meta)
                        || library_record::sha256(&path)? != library.sha256
                    {
                        return Err(format!(
                            "{}: checked group image changed: {}",
                            build.id, library.file
                        ));
                    }
                }
                if let Some(other) = names.get(&name(&path)) {
                    if role == Role::Support && library_record::sha256(other)? == library.sha256 {
                        continue;
                    }
                    return Err(trf(
                        "Native mod {mod} uses reserved or duplicate library file {file}. Choose a unique Cargo library name.",
                        &[("mod", &build.id), ("file", &library.file)],
                    ));
                }
                names.insert(name(&path), path.clone());
                if role != Role::Support {
                    library_record::keep(&path, &build.id, &library.identity, role == Role::Patch)?;
                }
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// What `horizon-launcher native-pack` was asked for.
#[derive(Clone, Debug)]
pub struct Pack {
    /// Where the finished packages go.
    pub output: PathBuf,
    /// Whether they bring the mod's source.
    pub source: bool,
    /// The author compiles the entire selected exact-build client set into one patch.
    pub together: bool,
    /// Packages of the same mods made elsewhere, whose builds go into these.
    pub add: Vec<PathBuf>,
}

/// A package [`Pack`] wrote.
#[derive(Clone, Debug)]
pub struct Packed {
    pub path: PathBuf,
    /// The game builds and platforms it has ready-made builds for.
    pub builds: Vec<(String, String)>,
}

/// The mods of `order` in groups that use each other's code: each group is compiled together, so
/// that a library is the same file for every mod made with it.
pub(super) fn groups(order: &[usize], links: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &index in order {
        let mut joined = vec![index];
        groups.retain(|group| {
            let uses = |a: &usize, b: &usize| links[*a].contains(b) || links[*b].contains(a);
            let related = group.iter().any(|other| uses(other, &index));
            if related {
                joined.extend(group);
            }
            !related
        });
        joined.sort_by_key(|index| order.iter().position(|other| other == index));
        groups.push(joined);
    }
    groups
}

/// One mod's ready-made build, from the libraries `compiled` for it (with what they load beside
/// the game's own, `game`): its files, by their paths in the package.
pub(super) fn assemble(
    bundle: &Bundle,
    links: &BTreeMap<String, String>,
    link: String,
    (revision, sdk_sha256): (&str, &str),
    compiled: &[PathBuf],
    game: &BTreeSet<std::ffi::OsString>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let host = rust_toolchain::host().ok_or("no Rust toolchain for this computer")?;
    let id = &bundle.manifest.id;
    let mut build = Build {
        version: format::RECORD_VERSION,
        id: id.clone(),
        mod_version: bundle.manifest.version.clone(),
        horizon: revision.to_owned(),
        target: host.target.to_owned(),
        rust: rust_toolchain::VERSION.to_owned(),
        sdk_sha256: sdk_sha256.to_owned(),
        source_sha256: source_digest(&super::package::checked_files(bundle)?),
        libraries: Vec::new(),
        patches: Vec::new(),
        lines: Vec::new(),
        link,
        links: links.clone(),
        group: None,
    };
    let patch = prebuilt::dylib_name(&Patching::for_mod(id).library());
    let mut files = BTreeMap::new();
    let own = |path: &&PathBuf| path.file_name().is_none_or(|name| !game.contains(name));
    for path in compiled.iter().filter(own) {
        let file = path
            .file_name()
            .ok_or("invalid library path")?
            .to_string_lossy()
            .into_owned();
        let row = library_record::kept(path)?;
        let (role, identity) = match row {
            Some(row) if row.mod_id == *id => (Role::Mod, row.identity),
            // Another mod's library is in that mod's own build.
            Some(row) if row.kind == "mod" => continue,
            Some(row) if file == patch => {
                let changes = library_record::patches(path)?;
                (build.patches, build.lines) = (changes.bodies, changes.lines);
                if build.patches.is_empty() && build.lines.is_empty() {
                    continue;
                }
                (Role::Patch, row.identity)
            }
            _ => (Role::Support, String::new()),
        };
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        build.libraries.push(Library {
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            file: file.clone(),
            role,
            identity,
        });
        files.insert(build.path(&file), bytes);
    }
    let record = serde_json::to_vec_pretty(&build).map_err(|e| e.to_string())?;
    files.insert(build.path(format::RECORD), record);
    // What a player's launcher will check.
    read(&files, revision, host.target)?;
    Ok(files)
}

/// The [`Build::link`] of a mod compiled by `route` into `library`. A library that rustc compiled
/// directly is settled by its source and what it links; Cargo's also by the versions of the crates
/// it found, so there only the file itself is certain.
pub(super) fn link_key(
    bundle: &Bundle,
    route: prebuilt::Route,
    revision: &str,
    links: &BTreeMap<String, String>,
    library: &Path,
) -> Result<String, String> {
    if route == prebuilt::Route::Registry {
        return library_record::sha256(library);
    }
    let mut hash = Sha256::new();
    let source = source_digest(&super::package::checked_files(bundle)?);
    let parts = [revision, rust_toolchain::VERSION, &source];
    for part in parts.into_iter().chain(
        links
            .iter()
            .flat_map(|(id, key)| [id.as_str(), key.as_str()]),
    ) {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Writes `bundle`'s package with the ready-made build `made`, the earlier ones the mod's folder
/// has and those of `pack`'s other packages, as long as they are of this very source.
pub(super) fn write(
    bundle: &Bundle,
    made: BTreeMap<String, Vec<u8>>,
    pack: &Pack,
) -> Result<Packed, String> {
    let manifest = &bundle.manifest;
    let own = super::package::checked_files(bundle)?;
    let source = source_digest(&own);
    let mut builds = BTreeMap::new();
    let mut add = |files: &BTreeMap<String, Vec<u8>>, from: &str| -> Result<(), String> {
        for (revision, target) in places(files) {
            let build = read(files, &revision, &target)?;
            if build.group.is_some() {
                return Err(format!(
                    "{from}: an author-combined build must be packed with its whole group using --together"
                ));
            }
            if build.id != manifest.id {
                continue;
            }
            if build.source_sha256 != source || build.mod_version != manifest.version {
                super::append_log(&format!(
                    "{from}: the build for {revision} on {target} is of another source and stays out"
                ))?;
                continue;
            }
            let folder = format::folder(&revision, &target);
            builds.retain(|name: &String, _| !name.starts_with(&folder));
            builds.extend(
                files
                    .range(folder.clone()..)
                    .take_while(|(name, _)| name.starts_with(&folder))
                    .map(|(name, bytes)| (name.clone(), bytes.clone())),
            );
        }
        Ok(())
    };
    add(&own, &manifest.id)?;
    for path in &pack.add {
        let other = horizon_platform::mod_package::index::native::Bundle::read(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        add(&other.files, &path.display().to_string())?;
    }
    add(&made, &manifest.id)?;
    let builds_made = places(&builds);
    let mut files: BTreeMap<String, Vec<u8>> = own
        .into_iter()
        .filter(|(name, _)| !format::holds(name))
        .filter(|(name, _)| pack.source || !name.starts_with("src/"))
        .collect();
    files.append(&mut builds);
    let text = files
        .remove(super::NATIVE_MANIFEST)
        .ok_or("the mod has no manifest")?;
    let text = String::from_utf8(text).map_err(|e| e.to_string())?;
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let bytes = horizon_platform::mod_package::Package::write_files(&text, &files)?;
    fs::create_dir_all(&pack.output).map_err(|e| format!("{}: {e}", pack.output.display()))?;
    let path = pack
        .output
        .join(format!("{}-{}.hmod", manifest.id, manifest.version));
    fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Packed {
        path,
        builds: builds_made,
    })
}

/// The game builds and platforms `files` has ready-made builds for.
fn places(files: &BTreeMap<String, Vec<u8>>) -> Vec<(String, String)> {
    files
        .keys()
        .filter_map(|name| {
            let parts: Vec<&str> = name.split('/').collect();
            match parts.as_slice() {
                [format::FOLDER, revision, target, format::RECORD] => {
                    Some((revision.to_string(), target.to_string()))
                }
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "ready_tests.rs"]
mod tests;
