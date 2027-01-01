//! Author-only publication of a complete group of exact-build native packages. No player
//! compiler is involved: the ordinary ready admission checks the records again.
use super::*;
use horizon_platform::mod_package::prebuilt::{
    Group, GroupInput, GroupMember, GroupPlan, GROUP_RECORD_VERSION,
};

/// The author uses API/engine compiler inputs too; the ordinary SDK cache's length stamp
/// is not sufficient evidence for a group commitment. Check the already chosen three-slice
/// SDK's complete ordinary-file inventory against the actual pinned record before compiling.
pub(in crate::native_mods) fn verify_author_sdk(
    game: &prebuilt::Package,
    plan: &GroupPlan,
) -> Result<(), String> {
    super::check_sdk_runtime_path(game)?;
    let body = fs::read(game.runtime.join(prebuilt::IDENTITY)).map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(&body)) != plan.sdk_sha256 {
        return Err("the author group's chosen SDK record changed".into());
    }
    #[derive(serde::Deserialize)]
    struct Record {
        commit: String,
        target: String,
        side: String,
        rustc: String,
        files: BTreeMap<String, String>,
    }
    let record: Record = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let release = format!("release: {}", plan.rust);
    let host = format!("host: {}", plan.target);
    if record.commit != plan.horizon
        || record.target != plan.target
        || record.side != "client"
        || !record.rustc.lines().any(|line| line == release)
        || !record.rustc.lines().any(|line| line == host)
    {
        return Err("the author group's compiled SDK identity doesn't match its plan".into());
    }
    verify_sdk_files(game, &plan.sdk_sha256, &record.files)
}

/// Shared author-side exact byte inventory: server publication and client groups
/// have the same pinned SDK slices, and neither may trust the length cache stamp.
pub(in crate::native_mods) fn verify_sdk_files(
    game: &prebuilt::Package,
    sdk_sha256: &str,
    files: &BTreeMap<String, String>,
) -> Result<(), String> {
    fn walk(
        root: &Path,
        dir: &Path,
        record: &BTreeMap<String, String>,
        seen: &mut BTreeSet<String>,
        identity: &Path,
    ) -> Result<(), String> {
        let metadata = dir.symlink_metadata().map_err(|e| e.to_string())?;
        if !metadata.is_dir() || crate::native_cache::linked(&metadata) {
            return Err("the author's pinned SDK has a linked or invalid slice directory".into());
        }
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            super::super::check_cancelled()?;
            let path = entry.map_err(|e| e.to_string())?.path();
            let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
            if crate::native_cache::linked(&meta) {
                return Err("the author's pinned SDK has a linked input".into());
            }
            if meta.is_dir() {
                walk(root, &path, record, seen, identity)?;
                continue;
            }
            if !meta.is_file() {
                return Err("the author's pinned SDK has an invalid input".into());
            }
            if path == identity {
                continue;
            }
            let name = path
                .strip_prefix(root)
                .map_err(|_| "invalid SDK input path")?
                .components()
                .map(|part| part.as_os_str().to_str().ok_or("invalid SDK input name"))
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            let expected = record
                .get(&name)
                .ok_or_else(|| format!("unlisted author SDK input {name}"))?;
            if !seen.insert(name.clone()) || library_record::sha256(&path)? != *expected {
                return Err(format!("duplicate or changed author SDK input {name}"));
            }
        }
        Ok(())
    }
    let mut seen = BTreeSet::new();
    let identity = game.runtime.join(prebuilt::IDENTITY);
    for slice in [&game.runtime, &game.api, &game.engine] {
        crate::native_cache::checked_tree(&crate::backend::build_dir(), slice)
            .map_err(super::super::cache_error)?;
        walk(slice, slice, files, &mut seen, &identity)?;
    }
    if files.keys().any(|name| !seen.contains(name))
        || library_record::sha256(&identity)? != sdk_sha256
    {
        return Err("the author's pinned SDK is incomplete or its record changed".into());
    }
    Ok(())
}

pub(in crate::native_mods) fn plan(
    members: &[(&Bundle, Vec<String>)],
    revision: &str,
    sdk_sha256: &str,
) -> Result<GroupPlan, String> {
    let host = rust_toolchain::host().ok_or("no Rust toolchain for this computer")?;
    let members = members
        .iter()
        .map(|(bundle, links)| {
            let files = super::super::package::checked_files(bundle)?;
            if !files.keys().any(|name| name.starts_with("src/")) {
                return Err(format!(
                    "{}: the author-combined build needs source for every member",
                    bundle.manifest.id
                ));
            }
            let mut dependencies = links.clone();
            dependencies.sort();
            dependencies.dedup();
            Ok(GroupInput {
                id: bundle.manifest.id.clone(),
                version: bundle.manifest.version.clone(),
                source_sha256: source_digest(&files),
                retained_sha256: retained_digest(&files),
                dependencies,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let plan = GroupPlan {
        horizon: revision.into(),
        target: host.target.into(),
        rust: rust_toolchain::VERSION.into(),
        sdk_sha256: sdk_sha256.into(),
        members,
    };
    plan.key()?;
    Ok(plan)
}

/// An exact committed build and the real author output files; bytes are read one package
/// at a time during publication, rather than retaining every platform's libraries in memory.
pub(in crate::native_mods) struct BuiltGroup {
    group: Group,
    files: BTreeMap<String, PathBuf>,
}

fn recorded(path: &Path, role: Role, identity: String) -> Result<Library, String> {
    let file = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("invalid group library path")?;
    Ok(Library {
        file: file.to_owned(),
        sha256: library_record::sha256(path)?,
        role,
        identity,
    })
}

pub(in crate::native_mods) fn assemble(
    plan: GroupPlan,
    compiled: &[PathBuf],
    game: &BTreeSet<std::ffi::OsString>,
    shared: &str,
) -> Result<BuiltGroup, String> {
    let key = plan.key()?;
    let patch_name = Patching::for_group(&key).library();
    let patch_file = prebuilt::dylib_name(&patch_name);
    let mut mod_libraries = BTreeMap::new();
    let mut support = Vec::new();
    let mut patch = None;
    let mut paths = BTreeMap::new();
    for path in compiled
        .iter()
        .filter(|path| path.file_name().is_none_or(|name| !game.contains(name)))
    {
        let file = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("invalid group library path")?;
        let row = library_record::kept(path)?;
        if paths.insert(file.to_owned(), path.clone()).is_some() {
            return Err(format!("duplicate group library {file}"));
        }
        match row {
            Some(row) if row.kind == "mod" => {
                if !plan.members.iter().any(|member| member.id == row.mod_id)
                    || mod_libraries
                        .insert(row.mod_id.clone(), recorded(path, Role::Mod, row.identity)?)
                        .is_some()
                {
                    return Err(format!(
                        "unexpected or duplicate group member library {file}"
                    ));
                }
            }
            Some(row) if row.kind == "patch" && file == patch_file => {
                if row.mod_id != patch_name
                    || patch
                        .replace(recorded(path, Role::Patch, row.identity)?)
                        .is_some()
                {
                    return Err(format!("wrong or duplicate group patch {file}"));
                }
            }
            // The registry's shared Rust dependency library is not a second function patch.
            Some(row)
                if row.kind == "patch"
                    && file == shared
                    && file == prebuilt::dylib_name(&row.mod_id)
                    && row.identity
                        == library_record::identity(&plan.horizon, &row.mod_id, "0") =>
            {
                support.push(recorded(path, Role::Support, String::new())?);
            }
            Some(_) => return Err(format!("unrecognized recorded group library {file}")),
            None => support.push(recorded(path, Role::Support, String::new())?),
        }
    }
    support.sort_by(|a, b| a.file.cmp(&b.file));
    let patch = patch.ok_or("the author-combined group produced no patch library")?;
    let changes = library_record::member_patches(&paths[&patch.file])?;
    if changes.len() != plan.members.len() {
        return Err("the compiler didn't report changes for every selected group member".into());
    }
    let keys: BTreeMap<_, _> = mod_libraries
        .iter()
        .map(|(id, library)| (id.clone(), library.sha256.clone()))
        .collect();
    let members = plan
        .members
        .iter()
        .map(|input| {
            let library = mod_libraries
                .remove(&input.id)
                .ok_or_else(|| format!("{}: omitted group library", input.id))?;
            let at = changes
                .get(&input.id)
                .ok_or_else(|| format!("{}: omitted group patch attribution", input.id))?;
            let links = input
                .dependencies
                .iter()
                .map(|id| {
                    keys.get(id)
                        .map(|key| (id.clone(), key.clone()))
                        .ok_or_else(|| format!("{id}: missing compiled group dependency"))
                })
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            Ok(GroupMember {
                id: input.id.clone(),
                link: library.sha256.clone(),
                links,
                library,
                support: support.clone(),
                bodies: at.bodies.clone(),
                lines: at.lines.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if !mod_libraries.is_empty() {
        return Err("unexpected library in author-combined group".into());
    }
    // member_patches also validates the sidecar union against the actual patch's record.
    let group = Group::new(plan, members, patch)?;
    Ok(BuiltGroup {
        group,
        files: paths,
    })
}

fn files_for(built: &BuiltGroup, id: &str) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let group = &built.group;
    let (input, member) = group.member(id).ok_or("group member not found")?;
    let mut libraries = vec![member.library.clone()];
    libraries.extend(member.support.iter().cloned());
    let (patches, lines) = if id == group.owner {
        libraries.push(group.patch.clone());
        group.changes()
    } else {
        (Vec::new(), Vec::new())
    };
    let build = Build {
        version: GROUP_RECORD_VERSION,
        id: id.into(),
        mod_version: input.version.clone(),
        horizon: group.plan.horizon.clone(),
        target: group.plan.target.clone(),
        rust: group.plan.rust.clone(),
        sdk_sha256: group.plan.sdk_sha256.clone(),
        source_sha256: input.source_sha256.clone(),
        libraries,
        patches,
        lines,
        link: member.link.clone(),
        links: member.links.clone(),
        group: Some(group.clone()),
        server: None,
    };
    let mut files = BTreeMap::new();
    for library in &build.libraries {
        let path = built
            .files
            .get(&library.file)
            .ok_or("missing compiled group output")?;
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        build.check(library, &bytes)?;
        files.insert(build.path(&library.file), bytes);
    }
    files.insert(
        build.path(format::RECORD),
        serde_json::to_vec_pretty(&build).map_err(|e| e.to_string())?,
    );
    read(&files, &build.horizon, &build.target)?;
    Ok(files)
}

#[derive(Clone)]
enum Prior {
    Own(usize),
    Added(usize),
}
struct Variant {
    group: Group,
    files: BTreeMap<String, Prior>,
}
type Slot = (String, String);
type Variants = BTreeMap<Slot, Variant>;

fn prior(
    variants: &mut Variants,
    files: &BTreeMap<String, Vec<u8>>,
    manifest: &Manifest,
    source: Prior,
    plan: &GroupPlan,
    added: bool,
) -> Result<(), String> {
    let mut found = false;
    for (horizon, target) in places(files) {
        let build = read(files, &horizon, &target)?;
        let Some(group) = build.group else {
            if added {
                return Err(format!(
                    "{}: --add for an author-combined group needs complete group packages, not standalone builds",
                    manifest.id
                ));
            }
            // Old standalone outputs in the author's source folder don't form part of this group.
            continue;
        };
        found = true;
        let (input, _) = group
            .member(&manifest.id)
            .ok_or("prior group is of a different mod")?;
        if group.plan.members != plan.members
            || build.id != manifest.id
            || build.mod_version != manifest.version
            || input.retained_sha256 != retained_digest(files)
            || (files.keys().any(|name| name.starts_with("src/"))
                && input.source_sha256 != source_digest(files))
        {
            return Err(format!(
                "{}: prior group has different members, inputs or mod version",
                manifest.id
            ));
        }
        let id = manifest.id.clone();
        let variant = variants
            .entry((horizon, target))
            .or_insert_with(|| Variant {
                group: group.clone(),
                files: BTreeMap::new(),
            });
        if variant.group != group {
            return Err(format!(
                "{id}: two different groups claim the same build/platform slot"
            ));
        }
        variant.files.insert(id, source.clone());
    }
    if added && !found {
        return Err(format!(
            "{}: --add contains no author-combined group build",
            manifest.id
        ));
    }
    Ok(())
}

/// All prior platform variants must be represented by all members, not by a member's isolated
/// --add. The new slot is replaced only as a whole after it has been compiled.
fn collect_prior(bundles: &[&Bundle], pack: &Pack, plan: &GroupPlan) -> Result<Variants, String> {
    let mut variants = BTreeMap::new();
    for (index, bundle) in bundles.iter().enumerate() {
        let files = super::super::package::checked_files(bundle)?;
        prior(
            &mut variants,
            &files,
            &bundle.manifest,
            Prior::Own(index),
            plan,
            false,
        )?;
    }
    for (index, path) in pack.add.iter().enumerate() {
        let bundle = horizon_platform::mod_package::index::native::Bundle::read(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        prior(
            &mut variants,
            &bundle.files,
            &bundle.manifest,
            Prior::Added(index),
            plan,
            true,
        )?;
    }
    for ((revision, target), variant) in &variants {
        if plan
            .members
            .iter()
            .any(|member| !variant.files.contains_key(&member.id))
        {
            return Err(format!(
                "--add: incomplete author-combined group at {revision}/{target}"
            ));
        }
    }
    Ok(variants)
}

fn previous_files(
    source: &Prior,
    bundles: &[&Bundle],
    pack: &Pack,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    match *source {
        Prior::Own(index) => super::super::package::checked_files(bundles[index]),
        Prior::Added(index) => {
            horizon_platform::mod_package::index::native::Bundle::read(&pack.add[index])
                .map(|bundle| bundle.files)
                .map_err(|e| format!("{}: {e}", pack.add[index].display()))
        }
    }
}

fn absent(path: &Path) -> Result<(), String> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(_) => Err(format!(
            "{} already exists; choose a new output folder for the complete group",
            path.display()
        )),
    }
}

pub(in crate::native_mods) fn check_output(pack: &Pack) -> Result<(), String> {
    if pack.together {
        absent(&pack.output)?;
    }
    Ok(())
}

/// Publish all members at once from a sibling stage. No old output directory is replaced.
pub(in crate::native_mods) fn publish(
    bundles: &[&Bundle],
    built: &BuiltGroup,
    pack: &Pack,
) -> Result<Vec<Packed>, String> {
    let plan = &built.group.plan;
    let mut variants = collect_prior(bundles, pack, plan)?;
    variants.remove(&(plan.horizon.clone(), plan.target.clone()));
    check_output(pack)?;
    let parent = pack
        .output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = tempfile::Builder::new()
        .prefix(".native-group-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let staged = staging.path().join("packages");
    fs::create_dir(&staged).map_err(|e| e.to_string())?;
    let mut packed = Vec::new();
    for bundle in bundles {
        super::super::check_cancelled().map_err(|e| e.to_string())?;
        let manifest = &bundle.manifest;
        let own = super::super::package::checked_files(bundle)?;
        let (input, _) = built
            .group
            .member(&manifest.id)
            .ok_or("missing group member")?;
        if source_digest(&own) != input.source_sha256
            || retained_digest(&own) != input.retained_sha256
        {
            return Err(format!(
                "{}: author input changed between compilation and publication",
                manifest.id
            ));
        }
        let mut files: BTreeMap<_, _> = own
            .into_iter()
            .filter(|(name, _)| !format::holds(name) && (pack.source || !name.starts_with("src/")))
            .collect();
        for ((revision, target), variant) in &variants {
            let prior = previous_files(&variant.files[&manifest.id], bundles, pack)?;
            let build = read(&prior, revision, target)?;
            if build.group.as_ref() != Some(&variant.group)
                || build.id != manifest.id
                || build
                    .group
                    .as_ref()
                    .and_then(|group| group.member(&manifest.id))
                    .is_none_or(|(input, _)| {
                        retained_digest(&prior) != input.retained_sha256
                            || (prior.keys().any(|name| name.starts_with("src/"))
                                && source_digest(&prior) != input.source_sha256)
                    })
            {
                return Err(format!(
                    "{}: imported group changed while packaging",
                    manifest.id
                ));
            }
            let folder = format::folder(revision, target);
            files.extend(
                prior
                    .into_iter()
                    .filter(|(name, _)| name.starts_with(&folder)),
            );
        }
        files.extend(files_for(built, &manifest.id)?);
        let builds = places(&files);
        let text = files
            .remove(super::super::NATIVE_MANIFEST)
            .ok_or("missing group member manifest")?;
        let text = String::from_utf8(text).map_err(|e| e.to_string())?;
        let entries: Vec<_> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let bytes = horizon_platform::mod_package::Package::write_files(&text, &entries)?;
        let name = format!("{}-{}.hmod", manifest.id, manifest.version);
        let path = staged.join(&name);
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        // Re-open the actual shipped archive, not just the input map, to check all its variants.
        let written = horizon_platform::mod_package::index::native::Bundle::read(&path)?;
        for (revision, target) in &builds {
            let build = read(&written.files, revision, target)?;
            let group = build.group.ok_or("the published package lost its group")?;
            let expected = if (revision, target) == (&plan.horizon, &plan.target) {
                &built.group
            } else {
                &variants[&(revision.clone(), target.clone())].group
            };
            let (input, _) = group
                .member(&manifest.id)
                .ok_or("published group lost a member")?;
            if &group != expected
                || retained_digest(&written.files) != input.retained_sha256
                || (pack.source && source_digest(&written.files) != input.source_sha256)
            {
                return Err(format!(
                    "{}: published group changed its committed inputs",
                    manifest.id
                ));
            }
        }
        packed.push(Packed {
            path: pack.output.join(name),
            builds,
        });
    }
    super::super::check_cancelled().map_err(|e| e.to_string())?;
    absent(&pack.output)?;
    fs::rename(&staged, &pack.output).map_err(|e| format!("{}: {e}", pack.output.display()))?;
    Ok(packed)
}
