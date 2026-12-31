//! Library identities are produced by compilation, then hashed at publication.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Library {
    pub file: String,
    pub sha256: String,
    pub kind: String,
    #[serde(rename = "mod")]
    pub mod_id: String,
    pub identity: String,
}

pub(super) fn identity(build: &str, id: &str, version: &str) -> String {
    format!("{build} {id} {version} {}", crate::rust_toolchain::VERSION)
}

pub(super) fn sha256(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn stamp(
    path: &Path,
    build: &str,
    id: &str,
    version: &str,
    patch: bool,
) -> Result<(), String> {
    write(path, id, identity(build, id, version), patch)
}

fn write(path: &Path, id: &str, identity: String, patch: bool) -> Result<(), String> {
    let row = Library {
        file: path
            .file_name()
            .ok_or("invalid library path")?
            .to_string_lossy()
            .into_owned(),
        sha256: String::new(),
        kind: if patch { "patch" } else { "mod" }.into(),
        mod_id: id.into(),
        identity,
    };
    fs::write(
        path.with_extension("identity.json"),
        serde_json::to_vec(&row).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// Writes the row of a ready-made library, beside it.
pub(super) fn keep(path: &Path, id: &str, identity: &str, patch: bool) -> Result<(), String> {
    write(path, id, identity.to_owned(), patch)
}

/// The row kept beside the library at `path`; one that is neither a mod nor its patches has none.
pub(super) fn kept(path: &Path) -> Result<Option<Library>, String> {
    let stamp = path.with_extension("identity.json");
    if !stamp.exists() {
        return Ok(None);
    }
    serde_json::from_slice(&fs::read(stamp).map_err(|e| e.to_string())?)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// The game functions a patch library changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Changes {
    /// Those whose bodies it changes.
    pub bodies: Vec<String>,
    /// The others, which it changes only around the body, in line with other mods' changes.
    pub lines: Vec<String>,
}

/// Independently attributed canonical function keys for every selected group member,
/// including those whose changes are empty.
pub(super) type MemberChanges = BTreeMap<String, Changes>;

/// The group has one installed body per function, so this is the union of the members'
/// bodies and the union of their lines, less every installed body.
pub(super) fn member_union(members: &MemberChanges) -> Changes {
    let bodies: BTreeSet<_> = members
        .values()
        .flat_map(|member| member.bodies.iter().cloned())
        .collect();
    let lines: BTreeSet<_> = members
        .values()
        .flat_map(|member| member.lines.iter().cloned())
        .filter(|target| !bodies.contains(target))
        .collect();
    Changes {
        bodies: bodies.into_iter().collect(),
        lines: lines.into_iter().collect(),
    }
}

fn check_member_changes(members: &MemberChanges) -> Result<(), String> {
    use horizon_platform::mod_build::api_gen::functions::key;
    for (id, member) in members {
        for list in [&member.bodies, &member.lines] {
            if list.windows(2).any(|pair| pair[0] >= pair[1])
                || list
                    .iter()
                    .any(|target| target.is_empty() || key(target) != target.as_str())
            {
                return Err(format!(
                    "E_NATIVE_GROUP_MEMBER_CHANGES: {id}: targets must be distinct, sorted canonical function keys"
                ));
            }
        }
        if member
            .lines
            .iter()
            .any(|target| member.bodies.binary_search(target).is_ok())
        {
            return Err(format!(
                "E_NATIVE_GROUP_MEMBER_CHANGES: {id}: line-only targets overlap its changed bodies"
            ));
        }
    }
    Ok(())
}

/// Keeps the separately attributed group changes beside the built patch. Old
/// single-mod records retain their original `patches.json` format.
pub(super) fn note_member_patches(path: &Path, members: &MemberChanges) -> Result<(), String> {
    check_member_changes(members)?;
    check_member_union(path, members)?;
    fs::write(
        path.with_extension("members.json"),
        serde_json::to_vec(members).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

pub(super) fn member_patches(path: &Path) -> Result<MemberChanges, String> {
    // A duplicate member is not a valid compiler record. Deserializing directly
    // into a BTreeMap would discard the earlier value.
    struct UniqueMembers(MemberChanges);
    impl<'de> Deserialize<'de> for UniqueMembers {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct MembersVisitor;
            impl<'de> serde::de::Visitor<'de> for MembersVisitor {
                type Value = UniqueMembers;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a map of unique group members")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut a: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut members = MemberChanges::new();
                    while let Some((id, changes)) = a.next_entry::<String, Changes>()? {
                        if members.insert(id.clone(), changes).is_some() {
                            return Err(serde::de::Error::custom(format!("duplicate member {id}")));
                        }
                    }
                    Ok(UniqueMembers(members))
                }
            }
            d.deserialize_map(MembersVisitor)
        }
    }
    let sidecar = path.with_extension("members.json");
    let bytes = fs::read(&sidecar).map_err(|e| format!("{}: {e}", sidecar.display()))?;
    let UniqueMembers(members) =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", sidecar.display()))?;
    check_member_changes(&members)?;
    check_member_union(path, &members)?;
    Ok(members)
}

fn check_member_union(path: &Path, members: &MemberChanges) -> Result<(), String> {
    if member_union(members) != patches(path)? {
        return Err(format!(
            "E_NATIVE_GROUP_MEMBER_CHANGES: {}: member union differs from the installed patch inventory",
            path.display()
        ));
    }
    Ok(())
}

/// Keeps which game functions the patch library at `path` changes beside it, for a ready-made
/// build's record.
pub(super) fn note_patches(path: &Path, targets: &Changes) -> Result<(), String> {
    fs::write(
        path.with_extension("patches.json"),
        serde_json::to_vec(targets).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

pub(super) fn patches(path: &Path) -> Result<Changes, String> {
    let bytes = fs::read(path.with_extension("patches.json")).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// The real compiled outsider patch must not replace a checked ready group's
/// body. A manifest's apparently linkable HEAD/RETURN row may be installed as
/// a new body after the compiler checks its bindings. Inspect the resulting
/// patch inventory before publishing an installation, not the raw manifest.
pub(super) fn refuse_group_body_clashes(
    compiled: &[std::path::PathBuf],
    group_bodies: &BTreeMap<String, String>,
) -> Result<(), String> {
    use horizon_platform::mod_build::api_gen::functions::key;
    if group_bodies.is_empty() {
        return Ok(());
    }
    for (target, group) in group_bodies {
        if target.is_empty() || key(target) != target.as_str() || group.is_empty() {
            return Err(format!(
                "E_NATIVE_GROUP_BODY_INVENTORY: invalid ready group body {target:?} ({group})"
            ));
        }
    }
    let shared = super::registry_compile::SHARED;
    let shared_file = super::prebuilt::dylib_name(shared);
    let patch_file = super::prebuilt::dylib_name("horizon_patch");
    for path in compiled {
        let file = path
            .file_name()
            .and_then(|file| file.to_str())
            .ok_or("E_NATIVE_GROUP_BODY_INVENTORY: invalid compiled library path")?;
        let row =
            kept(path).map_err(|why| format!("E_NATIVE_GROUP_BODY_INVENTORY: {file}: {why}"))?;
        if file == patch_file
            && row.as_ref().is_none_or(|row| {
                row.kind != "patch" || row.mod_id != "horizon_patch" || row.file != file
            })
        {
            return Err(format!(
                "E_NATIVE_GROUP_BODY_INVENTORY: {file} has no checked patch identity"
            ));
        }
        let Some(row) = row.filter(|row| row.kind == "patch") else {
            continue;
        };
        // The registry's shared-dependency provider has no function installs.
        if file == shared_file && row.file == file && row.mod_id == shared {
            continue;
        }
        if row.file != file {
            return Err(format!(
                "E_NATIVE_GROUP_BODY_INVENTORY: compiled patch {file} has another library's record"
            ));
        }
        let changes = patches(path).map_err(|why| {
            format!(
                "E_NATIVE_GROUP_BODY_INVENTORY: can't prove the compiled patch {file} is compatible with the ready group: {why}"
            )
        })?;
        for body in &changes.bodies {
            let target = key(body);
            if let Some(group) = group_bodies.get(&target) {
                return Err(format!(
                    "E_NATIVE_GROUP_BODY_CLASH: compiled patch {file} also changes the body of {target}, already owned by author-combined group {group}; get a compatible ready-made group or disable the conflicting mod"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_exports(path: &Path, id: &str) -> Result<(), String> {
    if !cfg!(windows) {
        return Ok(());
    }
    let parse = || -> Result<usize, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let pe = object::read::pe::PeFile64::parse(bytes.as_slice()).map_err(|e| e.to_string())?;
        Ok(pe
            .export_table()
            .map_err(|e| e.to_string())?
            .map_or(0, |table| table.addresses().len()))
    };
    let count = parse().map_err(|e| {
        crate::i18n::trf(
            "Could not inspect native mod {mod}'s DLL exports: {error}",
            &[("mod", id), ("error", &e)],
        )
    })?;
    refuse_exports(id, count)
}

fn refuse_exports(id: &str, count: usize) -> Result<(), String> {
    if count > 65_535 {
        return Err(crate::i18n::trf(
            "Native mod {mod} has {count} DLL exports; Windows permits at most 65,535.",
            &[("mod", id), ("count", &count.to_string())],
        ));
    }
    Ok(())
}

pub(super) fn collect(paths: &[std::path::PathBuf]) -> Result<Vec<Library>, String> {
    let mut rows = Vec::new();
    for path in paths {
        let Some(mut row) = kept(path)? else {
            continue;
        };
        row.sha256 = sha256(path)?;
        rows.push(row);
    }
    // Stable partition keeps dependency order within the mod libraries.
    rows.sort_by_key(|row| row.kind == "patch");
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_limit_names_the_mod_and_count() {
        assert!(refuse_exports("heavy", 65_535).is_ok());
        let error = refuse_exports("heavy", 65_536).unwrap_err();
        assert!(error.contains("heavy"), "{error}");
        assert!(error.contains("65536"), "{error}");
    }

    #[test]
    fn member_record_roundtrip_requires_canonical_members_and_exact_union() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("patch.so");
        let members = MemberChanges::from([
            (
                "body".into(),
                Changes {
                    bodies: vec!["game::tick".into()],
                    lines: vec![],
                },
            ),
            (
                "line".into(),
                Changes {
                    bodies: vec![],
                    lines: vec!["game::draw".into(), "game::tick".into()],
                },
            ),
            ("ordinary".into(), Changes::default()),
        ]);
        let union = Changes {
            bodies: vec!["game::tick".into()],
            lines: vec!["game::draw".into()],
        };
        assert_eq!(member_union(&members), union);
        note_patches(&path, &union).unwrap();
        assert!(member_patches(&path).is_err()); // v1 records still need no sidecar.
        assert_eq!(patches(&path).unwrap(), union);
        note_member_patches(&path, &members).unwrap();
        assert_eq!(member_patches(&path).unwrap(), members);

        let mut bad = members.clone();
        bad.get_mut("line").unwrap().lines.reverse();
        assert!(note_member_patches(&path, &bad)
            .unwrap_err()
            .contains("canonical"));
        let mut bad = members.clone();
        bad.get_mut("line").unwrap().lines.push("game::tick".into());
        assert!(note_member_patches(&path, &bad)
            .unwrap_err()
            .contains("distinct"));
        let mut bad = members.clone();
        bad.get_mut("body").unwrap().lines.push("game::tick".into());
        assert!(note_member_patches(&path, &bad)
            .unwrap_err()
            .contains("overlap"));
        let mut bad = members.clone();
        bad.get_mut("line").unwrap().lines.remove(0);
        assert!(note_member_patches(&path, &bad)
            .unwrap_err()
            .contains("differs"));
        assert_eq!(member_patches(&path).unwrap(), members);
        note_patches(&path, &Changes::default()).unwrap();
        assert!(member_patches(&path).unwrap_err().contains("differs"));
        fs::write(
            path.with_extension("members.json"),
            r#"{"same":{"bodies":[],"lines":[]},"same":{"bodies":[],"lines":[]}}"#,
        )
        .unwrap();
        assert!(member_patches(&path)
            .unwrap_err()
            .contains("duplicate member"));
    }

    #[test]
    fn real_compiled_body_sidecar_not_the_manifest_decides_group_clash() {
        let tmp = tempfile::tempdir().unwrap();
        let patch = tmp
            .path()
            .join(super::super::prebuilt::dylib_name("horizon_patch"));
        let shared_id = super::super::registry_compile::SHARED;
        let shared = tmp
            .path()
            .join(super::super::prebuilt::dylib_name(shared_id));
        let mod_image = tmp.path().join("outlying_mod.so");
        for path in [&patch, &shared, &mod_image] {
            fs::write(path, b"fixture image").unwrap();
        }
        stamp(&patch, "build", "horizon_patch", "0", true).unwrap();
        stamp(&shared, "build", shared_id, "0", true).unwrap();
        stamp(&mod_image, "build", "outsider", "1", false).unwrap();
        let body = "horizon_client::game::<Game as Draw>::draw";
        let raw_alias = "horizon_client::game::<Game as crate::Draw>::draw";
        let groups = BTreeMap::from([(body.into(), "group-owner".into())]);
        let compiled = vec![mod_image, shared, patch.clone()];

        // A group does not mistake the shared Rust provider for another patch,
        // nor a verified line (which can actually compose) for a second body.
        note_patches(
            &patch,
            &Changes {
                bodies: vec![],
                lines: vec![raw_alias.into()],
            },
        )
        .unwrap();
        assert!(refuse_group_body_clashes(&compiled, &groups).is_ok());

        // A HEAD/RETURN with a binding that couldn't line up is classified as
        // a body by the actual generator. The canonical alias must still clash.
        note_patches(
            &patch,
            &Changes {
                bodies: vec![raw_alias.into()],
                lines: vec![],
            },
        )
        .unwrap();
        let error = refuse_group_body_clashes(&compiled, &groups).unwrap_err();
        assert!(
            error.contains("E_NATIVE_GROUP_BODY_CLASH")
                && error.contains(body)
                && error.contains("group-owner"),
            "{error}"
        );
        assert!(refuse_group_body_clashes(&compiled, &BTreeMap::new()).is_ok());

        // Unknown patch inventory cannot prove compatibility; no silent empty
        // fallback just because another already-checked member owns that body.
        fs::remove_file(patch.with_extension("patches.json")).unwrap();
        assert!(refuse_group_body_clashes(&compiled, &groups)
            .unwrap_err()
            .contains("E_NATIVE_GROUP_BODY_INVENTORY"));
        fs::remove_file(patch.with_extension("identity.json")).unwrap();
        assert!(refuse_group_body_clashes(&compiled, &groups)
            .unwrap_err()
            .contains("no checked patch identity"));
    }

    #[test]
    fn records_hashes_and_dependency_order_with_patch_last() {
        let tmp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["dependency", "patch", "dependent"]
            .iter()
            .map(|n| tmp.path().join(n))
            .collect();
        for (i, p) in paths.iter().enumerate() {
            fs::write(p, b"abc").unwrap();
            stamp(
                p,
                "build",
                ["dependency", "horizon_patch", "dependent"][i],
                "1",
                i == 1,
            )
            .unwrap();
        }
        let rows = collect(&paths).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.mod_id.as_str()).collect::<Vec<_>>(),
            ["dependency", "dependent", "horizon_patch"]
        );
        assert_eq!(
            rows[0].sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let json = serde_json::to_value(&rows).unwrap();
        assert_eq!(json[0]["mod"], "dependency");
        assert_eq!(json[2]["kind"], "patch");
        assert_eq!(
            rows[0].identity,
            format!("build dependency 1 {}", crate::rust_toolchain::VERSION)
        );
    }
}
