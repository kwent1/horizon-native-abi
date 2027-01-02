//! Snapshot explicit native project directories and flat .hmod inputs for a server author/export.
//! ZIP contents enter the same private build snapshot and consent digest as a source directory;
//! nothing is unpacked beside the source archive.
use super::{package, ready, Bundle};
use horizon_platform::mod_package::index::native::Bundle as Archive;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

fn hmod(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "hmod")
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

fn unchecked_link(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    if crate::native_cache::linked(meta) {
        return Err(at(path, "linked native input paths are not allowed"));
    }
    Ok(())
}

/// The caller owns this disposable directory under the native build lease. Never follow a
/// pre-existing directory link or let an archive replace another package's staged directory.
fn private_root(root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(root) {
        Ok(meta) => {
            unchecked_link(root, &meta)?;
            if !meta.is_dir() {
                return Err(at(root, "the private native snapshot is not a directory"));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(root).map_err(|error| at(root, error))?;
        }
        Err(error) => return Err(at(root, error)),
    }
    Ok(())
}

fn archive(
    path: &Path,
    root: Option<&Path>,
    digests: &mut HashMap<String, String>,
    required: bool,
) -> Result<Option<(Bundle, bool)>, String> {
    let root = root.ok_or_else(|| at(path, "an archive requires a private native snapshot"))?;
    let meta = fs::symlink_metadata(path).map_err(|error| at(path, error))?;
    unchecked_link(path, &meta)?;
    if !meta.is_file() {
        return Err(at(path, "expected a regular .hmod archive"));
    }
    // This reader checks ZIP entry paths, duplicate names, size limits, manifests and native
    // package rules before returning the actual bytes. Its exact non-native refusal occurs
    // only after the ordinary package reader has succeeded: a valid content/wasm sibling
    // remains beside the source input for the server's separate content selection.
    let (Archive { manifest, files }, server_intent) = match Archive::read_with_server_intent(path)
    {
        Ok(bundle) => bundle,
        Err(error) if !required && error == "not a native package" => return Ok(None),
        Err(error) => return Err(at(path, error)),
    };
    if let Some(state) = manifest
        .native
        .as_ref()
        .and_then(|native| native.state.first())
    {
        // Match package::read_files: a ZIP must not bypass the native layout refusal.
        return Err(crate::i18n::trf(
            "E_MIXIN_STATE_LAYOUT: {mod}:{state}: native state changes the prebuilt game's layout; use an attachment instead",
            &[("mod", &manifest.id), ("state", &state.id)],
        ));
    }
    super::server_ready::check_manifest_side(&manifest)?;
    package::check_side_content(&manifest, &files)?;
    let id = &manifest.id;
    if digests.contains_key(id) {
        return Err(format!("Duplicate native mod id {id:?}."));
    }
    // Use the archive bytes already checked by the existing reader, not a second open of
    // the user-supplied ZIP or a re-read of the just-written files.
    let digest = package::source_digest(&files);
    let dir = root.join(id);
    fs::create_dir(&dir).map_err(|error| at(&dir, error))?;
    if let Err(error) = package::unpack(&dir, files) {
        // Only the newly created, lease-owned directory belongs to this attempt.
        let _ = fs::remove_dir_all(&dir);
        return Err(at(path, error));
    }
    digests.insert(id.clone(), digest);
    Ok(Some((Bundle { manifest, dir }, server_intent)))
}

/// Preserve flat project precedence, then visit direct children in path order. A direct
/// native .hmod and native .hmod children have the same validation, duplicate and digest
/// boundary as directories. Explicit archive input always requires a private snapshot;
/// already-staged instance builds never unpack archives here. The Boolean latches a server
/// slot in an original native project or archive even when its empty/partial directory
/// is not copied.
pub(super) fn snapshot(
    folder: &Path,
    copy_to: Option<&Path>,
    digests: &mut HashMap<String, String>,
) -> Result<(Vec<Bundle>, bool), String> {
    let meta = match fs::symlink_metadata(folder) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !hmod(folder) => {
            return Ok((Vec::new(), false));
        }
        Err(error) => return Err(at(folder, error)),
    };
    unchecked_link(folder, &meta)?;
    if let Some(root) = copy_to {
        private_root(root)?;
    }
    if hmod(folder) && !meta.is_dir() {
        return archive(folder, copy_to, digests, true).map(|one| {
            one.map_or_else(
                || (Vec::new(), false),
                |(bundle, intent)| (vec![bundle], intent),
            )
        });
    }
    if !meta.is_dir() {
        return Err(at(folder, "expected a native project, mod folder or .hmod"));
    }

    let directory = |dir: &Path, digests: &mut HashMap<String, String>| {
        let has_server = ready::has_server_slot(dir);
        let bundle = package::snapshot(
            dir,
            copy_to,
            digests,
            super::server_ready::check_manifest_side,
        )?;
        Ok::<_, String>((bundle, has_server))
    };
    if let (Some(bundle), has_server) = directory(folder, digests)? {
        return Ok((vec![bundle], has_server));
    }
    let mut server_slot = false;
    let entries = fs::read_dir(folder)
        .map_err(|error| at(folder, error))?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| at(folder, error))
        })
        .collect::<Result<Vec<PathBuf>, String>>()?;
    let mut entries = entries;
    entries.sort();
    let mut out = Vec::new();
    for path in entries {
        let meta = fs::symlink_metadata(&path).map_err(|error| at(&path, error))?;
        unchecked_link(&path, &meta)?;
        let item = if meta.is_dir() {
            let (bundle, intent) = directory(&path, digests)?;
            bundle.map(|bundle| (bundle, intent))
        } else if hmod(&path) {
            archive(&path, copy_to, digests, false)?
        } else {
            None
        };
        if let Some((bundle, intent)) = item {
            server_slot |= intent;
            out.push(bundle);
        }
    }
    Ok((out, server_slot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_platform::mod_package::{manifest::Side, Package};
    use std::io::{Cursor, Write};

    const REV: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MIXINS: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const MANIFEST: &str = "horizon-mod.toml";
    const CARGO: &[u8] = b"[package]\nname='fixture'\nversion='0.1.0'\n";
    const SOURCE: &[u8] = b"pub fn fixture() {}\n";

    fn manifest(id: &str, side: &str, extra: &str) -> String {
        format!(
            "id='{id}'\nname='Fixture'\nversion='0.1.0'\napi='0.2'\nside='{side}'\ncapabilities=['registries']\n[native]\ngame='26.3'\nhorizon='{REV}'\nmixins='{MIXINS}'\n{extra}"
        )
    }

    fn native(path: &Path, id: &str, side: &str, extra: &str) {
        let bytes = Package::write_files(
            &manifest(id, side, extra),
            &[("Cargo.toml", CARGO), ("src/lib.rs", SOURCE)],
        )
        .unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn project(path: &Path, id: &str) {
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join(MANIFEST), manifest(id, "both", "")).unwrap();
        fs::write(path.join("Cargo.toml"), CARGO).unwrap();
        fs::write(path.join("src/lib.rs"), SOURCE).unwrap();
    }

    fn content(path: &Path) {
        fs::write(
            path,
            Package::write_files(
                "id='content'\nname='Content'\nversion='0.1.0'\napi='0.2'\ncapabilities=['registries']\n",
                &[],
            )
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn optional_native_packages_obey_the_same_side_rule_before_folder_or_archive_staging() {
        let registry = "data/fixture/horizon/item/local.json";
        let recipe = "data/fixture/recipe/local.json";
        for (side, name, refused) in [
            ("both_optional", recipe, false),
            ("both_optional", registry, true),
            ("server", registry, true),
            ("client", recipe, true),
        ] {
            let scratch = tempfile::tempdir().unwrap();
            let flat = scratch.path().join("source");
            let archive = scratch.path().join("native.hmod");
            project(&flat, "fixture");
            let text = manifest("fixture", side, "");
            fs::write(flat.join(MANIFEST), &text).unwrap();
            fs::create_dir_all(flat.join(name).parent().unwrap()).unwrap();
            fs::write(flat.join(name), b"{}").unwrap();
            fs::write(
                &archive,
                Package::write_files(
                    &text,
                    &[("Cargo.toml", CARGO), ("src/lib.rs", SOURCE), (name, b"{}")],
                )
                .unwrap(),
            )
            .unwrap();
            for (source, stage) in [(&archive, "zip-stage"), (&flat, "dir-stage")] {
                let stage = scratch.path().join(stage);
                let mut digests = HashMap::new();
                let result = snapshot(source, Some(&stage), &mut digests);
                if refused {
                    let why = result.unwrap_err();
                    assert!(why.contains("fixture"), "{why}");
                    assert!(
                        if side == "client" {
                            why.contains("client-only")
                        } else {
                            why.contains(name) && why.contains("every client")
                        },
                        "{why}"
                    );
                    assert!(digests.is_empty() && !stage.join("fixture").exists());
                } else {
                    let (bundles, server_intent) = result.unwrap();
                    assert!(!server_intent);
                    assert_eq!(bundles[0].manifest.side, Side::BothOptional);
                    assert_eq!(fs::read(stage.join("fixture").join(name)).unwrap(), b"{}");
                }
            }
        }
    }

    #[test]
    fn direct_archive_snapshots_exact_bytes_and_digest_without_touching_source() {
        let scratch = tempfile::tempdir().unwrap();
        let input = scratch.path().join("author.hmod");
        native(&input, "server_mod", "server", "");
        let before = fs::read(&input).unwrap();
        let actual = Archive::read(&input).unwrap();
        let digest = package::source_digest(&actual.files);
        let stage = scratch.path().join("private");
        let mut digests = HashMap::new();
        let (bundles, server_slot) = snapshot(&input, Some(&stage), &mut digests).unwrap();
        assert_eq!(bundles.len(), 1);
        assert!(!server_slot);
        assert_eq!(bundles[0].manifest.side, Side::Server);
        assert_eq!(bundles[0].dir, stage.join("server_mod"));
        assert_eq!(digests["server_mod"], digest);
        for (name, bytes) in actual.files {
            assert_eq!(fs::read(bundles[0].dir.join(name)).unwrap(), bytes);
        }
        assert_eq!(fs::read(&input).unwrap(), before);
        assert!(!scratch.path().join("server_mod").exists());
        assert!(snapshot(&input, None, &mut HashMap::new())
            .unwrap_err()
            .contains("private native snapshot"));
    }

    #[test]
    fn child_order_is_stable_and_valid_content_remains_for_other_selection() {
        let scratch = tempfile::tempdir().unwrap();
        let input = scratch.path().join("input");
        fs::create_dir(&input).unwrap();
        native(&input.join("z.hmod"), "zed", "both", "");
        content(&input.join("m.hmod"));
        project(&input.join("b"), "directory");
        native(&input.join("a.hmod"), "alpha", "server", "");
        let stage = scratch.path().join("private");
        let mut digests = HashMap::new();
        let (bundles, _) = snapshot(&input, Some(&stage), &mut digests).unwrap();
        assert_eq!(
            bundles
                .iter()
                .map(|b| b.manifest.id.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "directory", "zed"]
        );
        assert_eq!(digests.len(), 3);
        assert!(!stage.join("content").exists());
        assert!(input.join("m.hmod").is_file());
        assert!(snapshot(
            &input.join("m.hmod"),
            Some(&scratch.path().join("isolated")),
            &mut HashMap::new()
        )
        .unwrap_err()
        .contains("not a native package"));
    }

    #[test]
    fn flat_project_precedence_and_empty_server_slot_intent_are_preserved() {
        let scratch = tempfile::tempdir().unwrap();
        let input = scratch.path().join("input");
        project(&input, "flat");
        native(&input.join("ignored.hmod"), "other", "both", "");
        let empty = format!("prebuilt/{REV}/x86_64-unknown-linux-gnu-server");
        fs::create_dir_all(input.join(&empty)).unwrap();
        let stage = scratch.path().join("private");
        let (bundles, server_slot) = snapshot(&input, Some(&stage), &mut HashMap::new()).unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].manifest.id, "flat");
        assert!(
            server_slot,
            "empty role slot was lost at the snapshot boundary"
        );
        assert!(
            !bundles[0].dir.join(empty).exists(),
            "empty source directories are not selected files"
        );
        assert!(!stage.join("other").exists());
    }

    #[test]
    fn empty_server_slot_in_direct_and_child_archives_latches_intent() {
        let scratch = tempfile::tempdir().unwrap();
        for (index, (slot, expected)) in [
            ("x86_64-unknown-linux-gnu-server", true),
            ("unsupported-target-server", true),
            ("x86_64-unknown-linux-gnu", false),
        ]
        .into_iter()
        .enumerate()
        {
            let input = scratch.path().join(format!("input-{index}"));
            fs::create_dir(&input).unwrap();
            // All source is present. Only the empty server slot signals that a
            // default dedicated export must not fall back to compilation.
            let path = input.join("fixture.hmod");
            let text = manifest("fixture", "both", "");
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [
                (MANIFEST, text.as_bytes()),
                ("Cargo.toml", CARGO),
                ("src/lib.rs", SOURCE),
            ] {
                zip.start_file(name, options).unwrap();
                zip.write_all(bytes).unwrap();
            }
            let directory = format!("prebuilt/{REV}/{slot}/");
            zip.add_directory(&directory, options).unwrap();
            zip.finish().unwrap();
            let before = fs::read(&path).unwrap();
            let (actual, intent) = Archive::read_with_server_intent(&path).unwrap();
            assert_eq!(intent, expected, "{slot}");
            for (route, selected) in [("direct", &path), ("child", &input)] {
                let stage = scratch.path().join(format!("private-{index}-{route}"));
                let mut digests = HashMap::new();
                let (bundles, server_slot) =
                    snapshot(selected, Some(&stage), &mut digests).unwrap();
                assert_eq!(server_slot, expected, "{slot}: {route}");
                assert_eq!(bundles.len(), 1);
                assert!(bundles[0].dir.join("src/lib.rs").is_file());
                assert!(!bundles[0].dir.join(&directory).exists());
                assert_eq!(digests["fixture"], package::source_digest(&actual.files));
                assert_eq!(
                    fs::read(&path).unwrap(),
                    before,
                    "archive source was changed"
                );
            }
        }
    }

    #[test]
    fn duplicate_project_and_archive_cannot_replace_first_staged_package() {
        let scratch = tempfile::tempdir().unwrap();
        let input = scratch.path().join("input");
        project(&input.join("a"), "same");
        let duplicate = input.join("z.hmod");
        native(&duplicate, "same", "server", "");
        let stage = scratch.path().join("private");
        let mut digests = HashMap::new();
        let error = snapshot(&input, Some(&stage), &mut digests).unwrap_err();
        assert!(error.contains("Duplicate native mod id"), "{error}");
        let staged = Package::read(&stage.join("same")).unwrap();
        assert_eq!(
            staged.manifest.side,
            Side::Both,
            "duplicate archive overwrote first snapshot"
        );
        assert_eq!(digests.len(), 1);
        assert!(!input.join("same").exists());
    }

    #[test]
    fn malformed_duplicate_entry_and_native_state_refuse_before_unpack() {
        let scratch = tempfile::tempdir().unwrap();
        let stage = scratch.path().join("private");
        let path = scratch.path().join("bad.hmod");
        fs::write(&path, b"not a ZIP").unwrap();
        let error = snapshot(&path, Some(&stage), &mut HashMap::new()).unwrap_err();
        assert!(error.contains("bad.hmod"), "{error}");
        assert_eq!(fs::read_dir(&stage).unwrap().count(), 0);

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let text = manifest("same", "server", "");
        let alternate = "xorizon-mod.toml";
        for (name, bytes) in [
            (MANIFEST, text.as_bytes()),
            ("Cargo.toml", CARGO),
            ("src/lib.rs", SOURCE),
            (alternate, text.as_bytes()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        let mut bytes = zip.finish().unwrap().into_inner();
        assert_eq!(alternate.len(), MANIFEST.len());
        let positions: Vec<_> = bytes
            .windows(alternate.len())
            .enumerate()
            .filter_map(|(i, found)| (found == alternate.as_bytes()).then_some(i))
            .collect();
        assert_eq!(positions.len(), 2);
        for index in positions {
            bytes[index..index + MANIFEST.len()].copy_from_slice(MANIFEST.as_bytes());
        }
        fs::write(&path, bytes).unwrap();
        let error = snapshot(&path, Some(&stage), &mut HashMap::new()).unwrap_err();
        assert!(error.contains("duplicate package path"), "{error}");
        assert_eq!(fs::read_dir(&stage).unwrap().count(), 0);

        native(
            &path,
            "bad_state",
            "server",
            "[[native.state]]\nid='extra'\n",
        );
        let error = snapshot(&path, Some(&stage), &mut HashMap::new()).unwrap_err();
        assert!(error.contains("E_MIXIN_STATE_LAYOUT"), "{error}");
        assert_eq!(fs::read_dir(&stage).unwrap().count(), 0);
    }

    #[test]
    fn source_less_ready_package_bytes_enter_same_consent_digest() {
        let scratch = tempfile::tempdir().unwrap();
        let input = scratch.path().join("closed.hmod");
        let record = format!("prebuilt/{REV}/x86_64-unknown-linux-gnu/build.json");
        // This only checks layout/intake. The actual ready reader validates the build record
        // and libraries later; these tiny fixture bytes are not an installable SDK image.
        let bytes = Package::write_files(
            &manifest("closed", "both", ""),
            &[("Cargo.toml", CARGO), (&record, b"{}")],
        )
        .unwrap();
        fs::write(&input, bytes).unwrap();
        let actual = Archive::read(&input).unwrap();
        let mut digests = HashMap::new();
        let (bundles, _) =
            snapshot(&input, Some(&scratch.path().join("private")), &mut digests).unwrap();
        assert_eq!(digests["closed"], package::source_digest(&actual.files));
        assert!(!bundles[0].dir.join("src").exists());
        assert_eq!(fs::read(bundles[0].dir.join(record)).unwrap(), b"{}");
    }

    #[cfg(unix)]
    #[test]
    fn no_linked_archive_or_staging_directory_is_followed() {
        use std::os::unix::fs::symlink;
        let scratch = tempfile::tempdir().unwrap();
        let real = scratch.path().join("real.hmod");
        native(&real, "server_mod", "server", "");
        let link = scratch.path().join("link.hmod");
        symlink(&real, &link).unwrap();
        let target = scratch.path().join("outside");
        fs::create_dir(&target).unwrap();
        let stage = scratch.path().join("private");
        symlink(&target, &stage).unwrap();
        let error = snapshot(&link, Some(&target), &mut HashMap::new()).unwrap_err();
        assert!(error.contains("linked native input"), "{error}");
        let error = snapshot(&real, Some(&stage), &mut HashMap::new()).unwrap_err();
        assert!(error.contains("linked native input"), "{error}");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }
}
