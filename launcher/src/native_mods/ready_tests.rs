use super::*;
use crate::native_mods::tests::{dir, write_bundle};

const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const GAME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A ready-made build of `id` that changes the game functions `patches` and links `links`.
fn build(id: &str, patches: &[&str], links: &[(&str, &str)]) -> Build {
    Build {
        version: format::RECORD_VERSION,
        id: id.into(),
        mod_version: "1.0.0".into(),
        horizon: GAME.into(),
        target: "x86_64-unknown-linux-gnu".into(),
        rust: rust_toolchain::VERSION.into(),
        sdk_sha256: "0".repeat(64),
        source_sha256: "0".repeat(64),
        libraries: Vec::new(),
        patches: patches.iter().map(|p| p.to_string()).collect(),
        lines: Vec::new(),
        link: format!("{id}-key"),
        links: links
            .iter()
            .map(|(id, key)| (id.to_string(), key.to_string()))
            .collect(),
        group: None,
        server: None,
    }
}

/// A mod with a ready-made build and its source.
fn made(id: &str, patches: &[&str]) -> Candidate {
    Candidate {
        id: id.into(),
        build: Some(build(id, patches, &[])),
        source: true,
        links: Vec::new(),
        changes: patches.iter().map(|p| (p.to_string(), false)).collect(),
        loops: false,
        group_required: false,
        retained_sha256: None,
        group_members: Vec::new(),
        unusable_reason: None,
    }
}

/// `mods` that are installed as they are; the others compile.
fn installed(mods: Vec<Candidate>) -> Vec<String> {
    choose(mods).unwrap().into_keys().collect()
}

#[test]
fn mods_that_change_different_functions_all_play_as_they_are() {
    let mods = vec![made("a", &["game::one"]), made("b", &["game::two"])];
    assert_eq!(installed(mods), ["a", "b"]);
}

#[test]
fn a_mod_without_a_build_compiles_and_the_others_do_not() {
    let source = Candidate {
        build: None,
        ..made("a", &["game::one"])
    };
    assert_eq!(installed(vec![source, made("b", &["game::two"])]), ["b"]);
}

#[test]
fn mods_that_change_one_function_are_compiled_together() {
    let mods = vec![
        made("a", &["game::one"]),
        made("b", &["game::one"]),
        made("c", &["game::two"]),
    ];
    assert_eq!(installed(mods), ["c"]);
}

#[test]
fn two_mods_without_source_on_one_function_are_refused_by_name() {
    let closed = |id| Candidate {
        source: false,
        ..made(id, &["game::one"])
    };
    let refused = choose(vec![closed("a"), closed("b")]).unwrap_err();
    assert_eq!(refused.id, "b");
    for part in ["a", "b", "game::one"] {
        assert!(refused.why.contains(part), "{}", refused.why);
    }
}

#[test]
fn changes_around_a_function_line_up_with_any_others() {
    let around = |id| {
        let mut one = made(id, &[]);
        one.changes = vec![("game::one".into(), true)];
        one.build.as_mut().unwrap().lines = vec!["game::one".into()];
        one
    };
    let mods = vec![around("a"), made("b", &["game::one"]), around("c")];
    assert_eq!(installed(mods), ["a", "b", "c"]);
    // One that compiles here lines up with those that are ready.
    let compiled = |id| Candidate {
        build: None,
        ..around(id)
    };
    assert_eq!(installed(vec![compiled("a"), around("c")]), ["c"]);
    let closed = Candidate {
        source: false,
        ..made("b", &["game::one"])
    };
    assert_eq!(installed(vec![compiled("a"), closed]), ["b"]);
    // With the source of both, the change inside and the one around are put together.
    assert!(installed(vec![compiled("a"), made("b", &["game::one"])]).is_empty());
}

#[test]
fn a_mod_with_neither_a_build_nor_source_is_the_one_named() {
    let empty = Candidate {
        build: None,
        source: false,
        ..made("a", &[])
    };
    let mut user = made("b", &[]);
    user.source = false;
    user.links = vec!["a".into()];
    user.build = Some(build("b", &[], &[("a", "a-key")]));
    assert_eq!(choose(vec![empty, user]).unwrap_err().id, "a");
}

#[test]
fn a_mod_is_used_only_with_the_library_it_was_made_with() {
    let user = |key| Candidate {
        links: vec!["a".into()],
        build: Some(build("b", &[], &[("a", key)])),
        ..made("b", &[])
    };
    assert_eq!(installed(vec![made("a", &[]), user("a-key")]), ["a", "b"]);
    // `b` compiles, and what it links has to be compiled with it.
    assert!(installed(vec![made("a", &[]), user("older-key")]).is_empty());
}

#[test]
fn prebuilt_only_names_a_source_bearing_mod_with_a_missing_or_rejected_image() {
    let source = || Candidate {
        build: None,
        ..made("source", &[])
    };
    // The same source remains available to an ordinary developer build.
    assert_eq!(installed(vec![source(), made("good", &[])]), ["good"]);
    let refused =
        choose_prebuilt_only(vec![source(), made("good", &[])], &HashMap::new()).unwrap_err();
    assert_eq!(refused.id, "source");
    assert!(refused.why.contains("no ready-made build"));
    assert!(refused.why.contains("--prebuilt-only"));

    // A source-bearing image filtered out on the second SDK pass gets the
    // actual reason, not the inaccurate "doesn't bring its source" message.
    let why = "it was made with another compile of this game";
    let refused = choose_prebuilt_only(
        vec![source(), made("good", &[])],
        &HashMap::from([("source".to_owned(), why.to_owned())]),
    )
    .unwrap_err();
    assert_eq!(refused.id, "source");
    assert!(refused.why.contains(why));
    assert!(!refused.why.contains("doesn't bring its source"));
}

#[test]
fn prebuilt_only_keeps_source_bearing_matching_images_and_refuses_a_body_collision() {
    let initial = || {
        vec![
            made("first", &["game::one"]),
            made("last", &["game::one"]),
            made("other", &["game::two"]),
        ]
    };
    // In the legacy path the two bodies compile together.
    assert_eq!(installed(initial()), ["other"]);
    let refused = choose_prebuilt_only(initial(), &HashMap::new()).unwrap_err();
    assert_eq!(refused.id, "last");
    for part in ["first", "last", "game::one", "--prebuilt-only"] {
        assert!(refused.why.contains(part), "{}", refused.why);
    }
    let survivors = choose_prebuilt_only(
        vec![made("first", &["game::one"]), made("other", &["game::two"])],
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(
        survivors.into_keys().collect::<Vec<_>>(),
        ["first", "other"]
    );
}

#[test]
fn a_loop_filled_by_a_compiled_mod_may_be_in_any_changed_function() {
    let filler = Candidate {
        build: None,
        loops: true,
        ..made("a", &[])
    };
    let mods = vec![filler, made("b", &["game::one"]), made("c", &[])];
    assert_eq!(installed(mods), ["c"]);
}

#[test]
fn mods_that_use_each_other_are_one_group() {
    // 0 and 2 through 3; 1 alone.
    let links = [vec![], vec![], vec![], vec![0, 2]];
    let mut groups = groups(&[0, 1, 2, 3], &links);
    groups.sort();
    assert_eq!(groups, [vec![0, 2, 3], vec![1]]);
}

/// The start of a dynamic library of this computer's kind, then `tag`.
fn library_file(tag: &str) -> Vec<u8> {
    let mut bytes = vec![0; 256];
    let mut put = |at: usize, part: &[u8]| bytes[at..at + part.len()].copy_from_slice(part);
    let arm = cfg!(target_arch = "aarch64");
    if cfg!(windows) {
        put(0, b"MZ");
        put(60, &64u32.to_le_bytes());
        put(64, b"PE\0\0");
        put(68, &(if arm { 0xaa64u16 } else { 0x8664 }).to_le_bytes());
        put(86, &0x2000u16.to_le_bytes());
        put(88, &0x20bu16.to_le_bytes());
    } else if cfg!(target_os = "macos") {
        put(0, &0xfeed_facfu32.to_le_bytes());
        put(
            4,
            &(if arm { 0x0100_000cu32 } else { 0x0100_0007 }).to_le_bytes(),
        );
        put(12, &6u32.to_le_bytes());
        // One load command: LC_CODE_SIGNATURE, which a Mac's own linker writes too.
        for (at, value) in [(16, 1u32), (20, 16), (32, 0x1d), (36, 16)] {
            put(at, &value.to_le_bytes());
        }
    } else {
        put(0, b"\x7fELF\x02\x01");
        put(16, &3u16.to_le_bytes());
        put(18, &(if arm { 183u16 } else { 62 }).to_le_bytes());
    }
    bytes.extend(tag.as_bytes());
    bytes
}

/// A mod's folder, the libraries a compile left for it, and what the game ships.
fn compiled(name: &str) -> (PathBuf, Vec<PathBuf>, BTreeSet<std::ffi::OsString>) {
    let root = dir(name);
    let folder = root.join("greeter");
    fs::create_dir_all(&folder).unwrap();
    write_bundle(&folder, "greeter", "");
    let manifest = crate::native_mods::bundle_in(&folder)
        .unwrap()
        .unwrap()
        .manifest;
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let file = |stem: &str| out.join(prebuilt::dylib_name(stem));
    let (own, std, game) = (file("greeter"), file("std-0123456789abcdef"), file("game"));
    for path in [&own, &std, &game] {
        fs::write(path, library_file(&path.to_string_lossy())).unwrap();
    }
    let identity = library_record::identity(GAME, &manifest.id, &manifest.version);
    library_record::keep(&own, &manifest.id, &identity, false).unwrap();
    let shipped = BTreeSet::from([game.file_name().unwrap().to_owned()]);
    (folder, vec![own, std, game], shipped)
}

fn packed(
    folder: &Path,
    compiled: &[PathBuf],
    game: &BTreeSet<std::ffi::OsString>,
    source: bool,
) -> Packed {
    let bundle = crate::native_mods::bundle_in(folder).unwrap().unwrap();
    let digest = "1".repeat(64);
    let made = assemble(
        &bundle,
        &BTreeMap::new(),
        "key".into(),
        (GAME, &digest),
        compiled,
        game,
        None,
    )
    .unwrap();
    let pack = Pack {
        together: false,
        server: false,
        output: folder.parent().unwrap().join("packed"),
        source,
        add: Vec::new(),
    };
    write(&bundle, made, &pack).unwrap()
}

#[test]
fn a_packed_mod_is_ready_until_a_file_of_it_changes() {
    let (folder, libraries, game) = compiled("ready-packed");
    let packed = packed(&folder, &libraries, &game, true);
    let host = rust_toolchain::host().unwrap().target;
    assert_eq!(packed.builds, [(GAME.to_owned(), host.to_owned())]);
    let read = horizon_platform::mod_package::index::native::Bundle::read(&packed.path).unwrap();
    let mut files = read.files.clone();
    let of = |files: &_, game| in_files(&read.manifest, files, game);
    let build = of(&files, GAME).unwrap().unwrap();
    // The game's own library stays out: the player has it.
    let names: Vec<_> = build.libraries.iter().map(|l| l.role).collect();
    assert_eq!(names, [Role::Mod, Role::Support]);
    // Another game build has none.
    assert!(of(&files, OTHER).unwrap().is_none());

    let source = files.get_mut("src/lib.rs").unwrap();
    let before = std::mem::replace(source, b"pub fn other() {}".to_vec());
    assert!(of(&files, GAME).unwrap_err().contains("source has changed"));
    files.insert("src/lib.rs".into(), before);
    files.insert(build.path(&build.libraries[0].file), b"other".to_vec());
    assert!(of(&files, GAME).is_err());
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

fn with_standalone_image(name: &str, test: impl FnOnce(&Manifest, BTreeMap<String, Vec<u8>>)) {
    let (folder, libraries, game) = compiled(name);
    let packed = packed(&folder, &libraries, &game, true);
    let read = horizon_platform::mod_package::index::native::Bundle::read(&packed.path).unwrap();
    test(&read.manifest, read.files);
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

fn foreign_slot() -> String {
    format::folder(OTHER, "aarch64-apple-darwin")
}

fn assert_standalone_selected(manifest: &Manifest, files: &BTreeMap<String, Vec<u8>>) {
    let offer = offer_in_files(manifest, files, GAME, Side::Client);
    let build = offer.build.unwrap().unwrap();
    let group = offer.group.for_build(Some(&build));
    assert!(!group.required);
    assert!(group.members.is_empty());
    assert_eq!(build.version, format::RECORD_VERSION);
    assert!(build.group.is_none());
    let input = || Candidate {
        build: Some(build.clone()),
        ..made(&manifest.id, &[])
    };
    assert!(choose(vec![input()]).unwrap().contains_key(&manifest.id));
    assert!(choose_prebuilt_only(vec![input()], &HashMap::new())
        .unwrap()
        .contains_key(&manifest.id));
}

#[test]
fn a_valid_own_v1_ignores_an_unknown_foreign_record_format() {
    with_standalone_image("ready-foreign-version", |manifest, mut files| {
        files.insert(
            format!("{}{}", foreign_slot(), format::RECORD),
            br#"{"version":4}"#.to_vec(),
        );
        assert_standalone_selected(manifest, &files);
    });
}

#[test]
fn a_valid_own_v1_ignores_a_foreign_library_without_a_record() {
    with_standalone_image("ready-foreign-orphan", |manifest, mut files| {
        files.insert(
            format!("{}liborphan.dylib", foreign_slot()),
            b"unused foreign image".to_vec(),
        );
        assert_standalone_selected(manifest, &files);
    });
}

#[test]
fn no_usable_ordinary_image_keeps_source_fallback_but_not_strict_compile() {
    with_standalone_image("ready-ordinary-fallback", |manifest, mut files| {
        let selected = format!(
            "{}{}",
            format::folder(GAME, rust_toolchain::host().unwrap().target),
            format::RECORD,
        );
        files.remove(&selected);
        files.insert(
            format!("{}{}", foreign_slot(), format::RECORD),
            br#"{"version":4}"#.to_vec(),
        );
        files.insert(
            format!("{}liborphan.dylib", foreign_slot()),
            b"unused foreign image".to_vec(),
        );
        // Both a missing own record and a refused unknown own record behave as
        // a standalone package on the normal path. Neither can compile in strict mode.
        for unknown in [false, true] {
            if unknown {
                files.insert(selected.clone(), br#"{"version":4}"#.to_vec());
            }
            let offer = offer_in_files(manifest, &files, GAME, Side::Client);
            assert!(!offer.group.required);
            assert_eq!(offer.build.is_err(), unknown);
            let reason = offer.build.as_ref().err().cloned();
            let input = || Candidate {
                build: None,
                group_required: offer.group.required,
                unusable_reason: reason.clone(),
                ..made(&manifest.id, &[])
            };
            assert!(choose(vec![input()]).unwrap().is_empty());
            assert_eq!(
                choose_prebuilt_only(vec![input()], &HashMap::new())
                    .unwrap_err()
                    .id,
                manifest.id
            );
        }
    });
}

#[test]
fn explicitly_grouped_but_malformed_records_cannot_authorize_partial_source() {
    with_standalone_image("ready-mixed-group-intent", |manifest, mut files| {
        let foreign = format!("{}{}", foreign_slot(), format::RECORD);
        files.insert(foreign, br#"{"version":2}"#.to_vec());
        // Even explicit group format elsewhere must not displace this checked v1.
        assert_standalone_selected(manifest, &files);
        let filtered = offer_in_files(manifest, &files, GAME, Side::Client);
        assert!(filtered.build.as_ref().unwrap().is_some());
        // The actual SDK check happens after offer(): a mismatched SDK filters
        // the otherwise-valid v1 before Candidate::of. The retained v2 evidence
        // must still prevent partial source compilation and stock fallback.
        let group = filtered.group.for_build(None);
        assert!(group.required);
        let after_sdk = || Candidate {
            build: None,
            group_required: group.required,
            unusable_reason: Some("it was made with another compile of this game".into()),
            ..made(&manifest.id, &[])
        };
        assert!(choose(vec![after_sdk()]).is_err());
        assert!(choose_prebuilt_only(vec![after_sdk()], &HashMap::new()).is_err());

        // Now invalidate the matching image, leaving its actual ordinary record.
        let build = in_files(manifest, &files, GAME).unwrap().unwrap();
        files.insert(
            build.path(&build.library(Role::Mod).unwrap().file),
            b"broken".to_vec(),
        );
        let offer = offer_in_files(manifest, &files, GAME, Side::Client);
        assert!(offer.build.is_err());
        assert!(offer.group.required);
        // A format tag is NOT a checked member roster or an admitted image.
        assert!(offer.group.members.is_empty());
        let input = || Candidate {
            build: None,
            group_required: offer.group.required,
            unusable_reason: offer.build.as_ref().err().cloned(),
            ..made(&manifest.id, &[])
        };
        assert_eq!(
            choose(vec![input()]).unwrap_err().group,
            [manifest.id.clone()]
        );
        assert!(choose_prebuilt_only(vec![input()], &HashMap::new()).is_err());
    });
}

#[test]
fn whole_package_read_failure_is_not_evidence_of_safe_source_fallback() {
    let root = dir("ready-unreadable-package");
    write_bundle(&root, "greeter", "");
    let bundle = super::super::bundle_in(&root).unwrap().unwrap();
    fs::create_dir_all(root.join(format::FOLDER)).unwrap();
    // The earlier Bundle is valid, but reading the current package now fails.
    fs::write(
        root.join(super::super::NATIVE_MANIFEST),
        b"invalid manifest = [",
    )
    .unwrap();
    let offer = offer(&bundle, GAME);
    assert!(offer.build.is_err());
    assert!(offer.group.required);
    assert!(requires_group(&bundle));
    assert!(choose(vec![Candidate {
        build: None,
        group_required: offer.group.required,
        ..made("greeter", &[])
    }])
    .is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_all_refused_retry_guard_keeps_explicit_v2_intent_not_unknown_slots() {
    with_standalone_image("ready-retry-intent", |manifest, mut files| {
        let root = dir("ready-retry-intent-copy");
        let foreign = format!("{}{}", foreign_slot(), format::RECORD);
        files.insert(foreign.clone(), br#"{"version":4}"#.to_vec());
        for (name, bytes) in &files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let bundle = super::super::bundle_in(&root).unwrap().unwrap();
        assert!(!requires_group(&bundle));
        fs::write(root.join(&foreign), br#"{"version":2}"#).unwrap();
        assert!(requires_group(&bundle));
        // The initial player path still picks the checked standalone image.
        let offer = offer(&bundle, GAME);
        assert!(offer.build.as_ref().unwrap().is_some());
        assert_eq!(bundle.manifest.id, manifest.id);
        let admitted = Candidate::of(
            &bundle,
            &[],
            &BTreeSet::from([manifest.id.as_str()]),
            offer.build.unwrap(),
            offer.group,
            None,
        );
        assert!(!admitted.group_required);
        assert!(choose(vec![admitted]).unwrap().contains_key(&manifest.id));
        let filtered = || {
            Candidate::of(
                &bundle,
                &[],
                &BTreeSet::from([manifest.id.as_str()]),
                None,
                super::offer(&bundle, GAME).group,
                Some("it was made with another compile of this game".into()),
            )
        };
        assert!(filtered().group_required);
        assert!(choose(vec![filtered()]).is_err());
        assert!(choose_prebuilt_only(vec![filtered()], &HashMap::new()).is_err());
        fs::remove_dir_all(root).unwrap();
    });
}

#[test]
fn a_mod_can_be_packed_without_its_source() {
    let (folder, libraries, game) = compiled("ready-closed");
    let packed = packed(&folder, &libraries, &game, false);
    let read = horizon_platform::mod_package::index::native::Bundle::read(&packed.path).unwrap();
    assert!(!read.files.keys().any(|name| name.starts_with("src/")));
    assert!(in_files(&read.manifest, &read.files, GAME)
        .unwrap()
        .is_some());
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn two_mods_share_a_support_library_only_when_it_is_the_same_file() {
    let root = dir("ready-shared");
    let library = |bytes: &[u8]| Library {
        file: prebuilt::dylib_name("std-0123456789abcdef"),
        sha256: format!("{:x}", Sha256::digest(bytes)),
        role: Role::Support,
        identity: String::new(),
    };
    let unpacked = |id: &str, bytes: &[u8]| {
        let mut build = build(id, &[], &[]);
        build.libraries = vec![library(bytes)];
        let path = root.join(id).join(build.path(&build.libraries[0].file));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        (root.join(id), build)
    };
    let (a, b, c) = (
        unpacked("a", b"std"),
        unpacked("b", b"std"),
        unpacked("c", b"x"),
    );
    let same = libraries(&[(&a.0, &a.1), (&b.0, &b.1)], &[]).unwrap();
    assert_eq!(same.len(), 1);
    let other = libraries(&[(&a.0, &a.1), (&c.0, &c.1)], &[]).unwrap_err();
    assert!(other.contains('c'), "{other}");
    fs::remove_dir_all(root).unwrap();
}

/// Exercise the production author archive writer and both player policies with the
/// same checked group. These files have test headers for packaging only, never load.
#[test]
fn author_group_publishes_and_admits_every_member_as_one_checked_unit() {
    let root = dir("ready-author-group");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let folders = ["alpha", "beta"].map(|id| {
        let folder = root.join(id);
        write_bundle(&folder, id, "");
        folder
    });
    let bundles = folders.map(|folder| super::super::bundle_in(&folder).unwrap().unwrap());
    let ordered: Vec<_> = bundles.iter().collect();
    let plan = group_pack::plan(
        &[(&bundles[0], vec![]), (&bundles[1], vec!["alpha".into()])],
        GAME,
        &"1".repeat(64),
    )
    .unwrap();
    let patch = Patching::for_group(&plan.key().unwrap()).library();
    let mut compiled = Vec::new();
    let mut put = |stem: &str| {
        let path = out.join(prebuilt::dylib_name(stem));
        fs::write(&path, library_file(stem)).unwrap();
        compiled.push(path.clone());
        path
    };
    for bundle in &bundles {
        let id = &bundle.manifest.id;
        let path = put(id);
        library_record::stamp(&path, GAME, id, &bundle.manifest.version, false).unwrap();
    }
    put("std-0123456789abcdef");
    let path = put(&patch);
    library_record::stamp(&path, GAME, &patch, "0", true).unwrap();
    let members = BTreeMap::from([
        (
            "alpha".into(),
            library_record::Changes {
                bodies: vec!["game::one".into()],
                lines: vec!["game::two".into()],
            },
        ),
        (
            "beta".into(),
            library_record::Changes {
                bodies: vec!["game::one".into()],
                lines: vec![],
            },
        ),
    ]);
    library_record::note_patches(&path, &library_record::member_union(&members)).unwrap();
    library_record::note_member_patches(&path, &members).unwrap();
    let built = group_pack::assemble(plan, &compiled, &BTreeSet::new(), "").unwrap();
    let pack = Pack {
        together: true,
        server: false,
        output: root.join("packed"),
        source: false,
        add: Vec::new(),
    };
    let packed = group_pack::publish(&ordered, &built, &pack).unwrap();
    let read: Vec<_> = packed
        .iter()
        .map(|packed| {
            horizon_platform::mod_package::index::native::Bundle::read(&packed.path).unwrap()
        })
        .collect();
    assert!(read.iter().all(|bundle| {
        offer_in_files(&bundle.manifest, &bundle.files, GAME, Side::Client)
            .group
            .required
            && !bundle.files.keys().any(|name| name.starts_with("src/"))
    }));
    let inputs = || {
        read.iter()
            .enumerate()
            .map(|(at, bundle)| Candidate {
                id: bundle.manifest.id.clone(),
                source: false,
                links: if at == 0 {
                    vec![]
                } else {
                    vec!["alpha".into()]
                },
                changes: vec![],
                loops: false,
                build: in_files(&bundle.manifest, &bundle.files, GAME).unwrap(),
                group_required: true,
                retained_sha256: Some(retained_digest(&bundle.files)),
                group_members: group_members(&bundle.manifest, &bundle.files, GAME),
                unusable_reason: None,
            })
            .collect::<Vec<_>>()
    };
    let mut server_manifest = read[0].manifest.clone();
    server_manifest.side = horizon_platform::mod_package::manifest::Side::Both;
    assert!(
        in_files_for(&server_manifest, &read[0].files, GAME, Side::Server)
            .unwrap_err()
            .contains("groups are not supported")
    );
    let ordinary = choose(inputs()).unwrap();
    let strict = choose_prebuilt_only(inputs(), &HashMap::new()).unwrap();
    assert_eq!(ordinary, strict);
    assert_eq!(ordinary.len(), 2);
    let alpha = &ordinary["alpha"];
    let beta = &ordinary["beta"];
    assert_eq!(alpha.group, beta.group);
    assert_eq!(alpha.patches, ["game::one"]);
    assert_eq!(alpha.lines, ["game::two"]);
    assert!(alpha.library(Role::Patch).is_some());
    assert!(beta.library(Role::Patch).is_none());
    assert_eq!(group_files(&ordinary).unwrap().len(), 4);

    // The actual package and both selection paths require the exact complete order.
    let mut missing = inputs();
    missing.pop();
    assert_eq!(choose(missing).unwrap_err().group, ["alpha"]);
    let mut reversed = inputs();
    reversed.reverse();
    assert_eq!(
        choose_prebuilt_only(reversed, &HashMap::new())
            .unwrap_err()
            .group,
        ["beta", "alpha"]
    );
    let mut filtered = inputs();
    filtered[1].source = true;
    filtered[1].build = None;
    assert_eq!(choose(filtered).unwrap_err().group, ["alpha", "beta"]);
    let filtered_all = || {
        inputs()
            .into_iter()
            .map(|mut member| {
                member.build = None;
                member.unusable_reason =
                    Some("it was made with another compile of this game".into());
                member
            })
            .collect::<Vec<_>>()
    };
    let failure = choose(filtered_all()).unwrap_err();
    assert_eq!(failure.group, ["alpha", "beta"]);
    assert!(failure.why.contains("another compile of this game"));
    let failure = choose_prebuilt_only(filtered_all(), &HashMap::new()).unwrap_err();
    assert_eq!(failure.group, ["alpha", "beta"]);
    assert!(failure.why.contains("another compile of this game"));
    let mut orphan = read[0].files.clone();
    orphan.remove(&alpha.path(format::RECORD));
    assert!(
        !group_required(&orphan),
        "an orphan image without a v2 record must not invent a group"
    );
    let other_game = offer_in_files(&read[0].manifest, &read[0].files, OTHER, Side::Client);
    assert!(other_game.build.unwrap().is_none());
    assert!(other_game.group.required);
    assert_eq!(other_game.group.members, ["alpha", "beta"]);
    let mut tampered = read[0].files.clone();
    tampered
        .get_mut(super::super::NATIVE_MANIFEST)
        .unwrap()
        .extend(b"\n# altered");
    assert!(in_files(&read[0].manifest, &tampered, GAME)
        .unwrap_err()
        .contains("published files"));

    // An independent body may not execute beside this fixed group; line-only can line up.
    let mut body = inputs();
    let mut outsider = made("outsider", &["game::one"]);
    outsider.source = false;
    body.push(outsider);
    assert!(choose(body).is_err());
    let mut overlap = inputs();
    overlap.push(made("outsider", &["game::one"]));
    assert!(choose_prebuilt_only(overlap, &HashMap::new()).is_err());
    let mut line = inputs();
    let mut outsider = made("outsider", &[]);
    outsider.changes = vec![("game::one".into(), true)];
    outsider.build.as_mut().unwrap().lines = vec!["game::one".into()];
    line.push(outsider);
    assert_eq!(choose(line).unwrap().len(), 3);

    // A missing imported group member cannot yield even one newly published archive.
    let incomplete = Pack {
        output: root.join("incomplete"),
        add: vec![packed[0].path.clone()],
        ..pack.clone()
    };
    assert!(group_pack::publish(&ordered, &built, &incomplete)
        .unwrap_err()
        .contains("incomplete"));
    assert!(!incomplete.output.exists());
    let previous = Pack {
        output: root.join("repacked"),
        add: packed.iter().map(|p| p.path.clone()).collect(),
        source: true,
        ..pack.clone()
    };
    assert_eq!(
        group_pack::publish(&ordered, &built, &previous)
            .unwrap()
            .len(),
        2
    );
    assert!(group_pack::publish(&ordered, &built, &pack).is_err());

    // Changing author source before a source-less publish must never be hidden by omitting it.
    fs::write(bundles[0].dir.join("src/lib.rs"), b"changed").unwrap();
    let changed = Pack {
        output: root.join("changed"),
        ..pack
    };
    assert!(group_pack::publish(&ordered, &built, &changed)
        .unwrap_err()
        .contains("author input changed"));
    assert!(!changed.output.exists());
    fs::remove_dir_all(root).unwrap();
}

/// Text-shaped compiler identity and binary headers are deliberate unit fixtures.
/// No SDK, compiler, or game library is executed.
fn dedicated_binding() -> Option<ServerBinding> {
    let host = rust_toolchain::host()?;
    if !format::SERVER_TARGETS.contains(&host.target) {
        return None;
    }
    Some(ServerBinding {
        rustc: format!(
            "rustc {} (fixture)\ncommit-hash: test-compiler\nhost: {}\nrelease: {}",
            rust_toolchain::VERSION,
            host.target,
            rust_toolchain::VERSION,
        ),
        profile: format::SERVER_PROFILE.into(),
        retained_sha256: String::new(),
    })
}

fn compiled_for_server(name: &str) -> (PathBuf, Vec<PathBuf>, BTreeSet<std::ffi::OsString>) {
    compiled_for_server_side(name, "both")
}

fn compiled_for_server_side(
    name: &str,
    side: &str,
) -> (PathBuf, Vec<PathBuf>, BTreeSet<std::ffi::OsString>) {
    let (folder, libraries, game) = compiled(name);
    let manifest = folder.join(super::super::NATIVE_MANIFEST);
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("side='{side}'\n{text}")).unwrap();
    (folder, libraries, game)
}

fn dedicated_images(
    bundle: &Bundle,
    libraries: &[PathBuf],
    game: &BTreeSet<std::ffi::OsString>,
    binding: &ServerBinding,
) -> BTreeMap<String, Vec<u8>> {
    let digest = "1".repeat(64);
    let links = BTreeMap::new();
    let key = link_key(
        bundle,
        prebuilt::Route::Engine,
        GAME,
        &links,
        &libraries[0],
        Some((binding, &digest)),
    )
    .unwrap();
    assemble(
        bundle,
        &links,
        key,
        (GAME, &digest),
        libraries,
        game,
        Some(binding),
    )
    .unwrap()
}

#[test]
fn new_server_and_legacy_client_slots_coexist_without_cross_role_fallback() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    // An optional-both package may ship both roles, never use one in place of the other.
    let (folder, compiled, game) =
        compiled_for_server_side("ready-server-coexist", "both_optional");
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    let root = folder.parent().unwrap();
    let client = packed(&folder, &compiled, &game, false);
    let client_archive =
        horizon_platform::mod_package::index::native::Bundle::read(&client.path).unwrap();
    assert!(in_files_for(
        &client_archive.manifest,
        &client_archive.files,
        GAME,
        Side::Server
    )
    .unwrap()
    .is_none());
    assert!(!server_intended(&client_archive.files));
    assert!(!requires_server(&bundle));

    let only_server = write(
        &bundle,
        dedicated_images(&bundle, &compiled, &game, &binding),
        &Pack {
            output: root.join("server-only"),
            source: false,
            together: false,
            server: true,
            add: vec![],
        },
    )
    .unwrap();
    let server_archive =
        horizon_platform::mod_package::index::native::Bundle::read(&only_server.path).unwrap();
    assert!(
        in_files(&server_archive.manifest, &server_archive.files, GAME)
            .unwrap()
            .is_none()
    );
    assert!(!group_required(&server_archive.files));
    assert!(server_intended(&server_archive.files));
    assert!(in_files_for(
        &server_archive.manifest,
        &server_archive.files,
        OTHER,
        Side::Server
    )
    .unwrap_err()
    .contains("no matching dedicated-server"));
    let host = rust_toolchain::host().unwrap().target;
    let server_slot = format::slot(host, Side::Server);
    assert_eq!(only_server.builds, [(GAME.to_owned(), server_slot.clone())]);

    // Add the client archive to a server publication without replacing that role.
    let mixed = write(
        &bundle,
        dedicated_images(&bundle, &compiled, &game, &binding),
        &Pack {
            output: root.join("mixed"),
            source: false,
            together: false,
            server: true,
            add: vec![client.path],
        },
    )
    .unwrap();
    let both = horizon_platform::mod_package::index::native::Bundle::read(&mixed.path).unwrap();
    assert_eq!(
        mixed.builds.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            (GAME.to_owned(), host.to_owned()),
            (GAME.to_owned(), server_slot),
        ])
    );
    let client = in_files(&both.manifest, &both.files, GAME)
        .unwrap()
        .unwrap();
    let server = in_files_for(&both.manifest, &both.files, GAME, Side::Server)
        .unwrap()
        .unwrap();
    assert_eq!(client.version, format::RECORD_VERSION);
    assert_eq!(server.version, format::SERVER_RECORD_VERSION);
    assert_ne!(client.path(format::RECORD), server.path(format::RECORD));
    assert_eq!(server.target, client.target);
    assert_eq!(server.server.as_ref().unwrap().rustc, binding.rustc);
    assert_ne!(client.link, server.link);
    assert!(!both.files.keys().any(|name| name.starts_with("src/")));

    // Unrelated client formats/orphan libraries, and a version tag in a
    // dedicated-server slot, cannot invent a client group or suppress the
    // independently valid matching v1/v3 images. Keep server intent intact.
    let foreign = format!("{}{}", foreign_slot(), format::RECORD);
    let foreign_server = format!(
        "{}{}",
        format::folder(
            OTHER,
            &format::slot("x86_64-unknown-linux-gnu", Side::Server)
        ),
        format::RECORD,
    );
    for (name, bytes) in [
        (foreign.clone(), br#"{"version":4}"#.to_vec()),
        (
            format!("{}liborphan.dylib", foreign_slot()),
            b"unused foreign image".to_vec(),
        ),
        (foreign_server, br#"{"version":2}"#.to_vec()),
    ] {
        let mut unrelated = both.files.clone();
        unrelated.insert(name, bytes);
        assert!(!group_required(&unrelated));
        assert!(server_intended(&unrelated));
        assert_eq!(
            in_files(&both.manifest, &unrelated, GAME).unwrap(),
            Some(client.clone())
        );
        assert_eq!(
            in_files_for(&both.manifest, &unrelated, GAME, Side::Server).unwrap(),
            Some(server.clone())
        );
    }
    // Real client v2 format intent elsewhere still cannot be installed as a
    // dedicated group. It likewise cannot displace the admitted matching v1.
    let mut group_elsewhere = both.files.clone();
    group_elsewhere.insert(foreign, br#"{"version":2}"#.to_vec());
    assert!(group_required(&group_elsewhere));
    assert_eq!(
        in_files(&both.manifest, &group_elsewhere, GAME).unwrap(),
        Some(client.clone())
    );
    let offer = offer_in_files(&both.manifest, &group_elsewhere, GAME, Side::Client);
    assert!(offer.group.required);
    assert!(
        !offer
            .group
            .for_build(offer.build.as_ref().unwrap().as_ref())
            .required
    );
    assert!(
        in_files_for(&both.manifest, &group_elsewhere, GAME, Side::Server)
            .unwrap_err()
            .contains("groups are not supported")
    );

    let mut server_tampered = both.files.clone();
    let own = server.path(&server.library(Role::Mod).unwrap().file);
    let bytes = server_tampered.get_mut(&own).unwrap();
    *bytes.last_mut().unwrap() ^= 1; // same length, distinct byte identity
    assert!(
        in_files_for(&both.manifest, &server_tampered, GAME, Side::Server)
            .unwrap_err()
            .contains("SHA-256")
    );
    assert!(in_files(&both.manifest, &server_tampered, GAME)
        .unwrap()
        .is_some());
    let mut retained_tampered = both.files.clone();
    retained_tampered
        .get_mut(super::super::NATIVE_MANIFEST)
        .unwrap()
        .extend(b"\n# changed");
    assert!(
        in_files_for(&both.manifest, &retained_tampered, GAME, Side::Server)
            .unwrap_err()
            .contains("published files")
    );
    let mut extra = both.files.clone();
    extra.insert(
        server.path(&prebuilt::dylib_name("unrecorded")),
        library_file("extra"),
    );
    assert!(in_files_for(&both.manifest, &extra, GAME, Side::Server)
        .unwrap_err()
        .contains("unrecorded dedicated-server"));
    let mut orphaned = both.files.clone();
    orphaned.remove(&server.path(format::RECORD));
    assert!(server_intended(&orphaned));
    assert!(!group_required(&orphaned));
    assert!(in_files_for(&both.manifest, &orphaned, GAME, Side::Server).is_err());
    assert!(in_files(&both.manifest, &orphaned, GAME).unwrap().is_some());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dedicated_server_intent_survives_missing_or_wrong_role_record_and_empty_slot() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    let (folder, compiled, game) = compiled_for_server("ready-server-intent");
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    let images = dedicated_images(&bundle, &compiled, &game, &binding);
    let host = rust_toolchain::host().unwrap().target;
    let mut files = super::super::package::checked_files(&bundle).unwrap();
    let server_record = format!(
        "{}{}",
        format::folder_for(GAME, host, Side::Server),
        format::RECORD
    );
    let client_record = format!(
        "{}{}",
        format::folder_for(GAME, host, Side::Client),
        format::RECORD
    );
    // A genuine v3 record put in a client slot can never become a legacy image.
    files.insert(client_record, images[&server_record].clone());
    assert!(server_intended(&files));
    assert!(in_files(&bundle.manifest, &files, GAME).is_err());
    assert!(in_files_for(&bundle.manifest, &files, GAME, Side::Server).is_err());

    #[cfg(unix)]
    {
        let prebuilt = folder.join(format::FOLDER);
        fs::create_dir_all(&prebuilt).unwrap();
        let own_empty = folder.parent().unwrap().join("empty-scratch-revision");
        fs::create_dir_all(&own_empty).unwrap();
        let revision_link = prebuilt.join(OTHER);
        std::os::unix::fs::symlink(&own_empty, &revision_link).unwrap();
        assert!(has_server_slot(&folder));
        assert!(requires_server(&bundle));
        fs::remove_file(revision_link).unwrap();
    }
    let path = folder.join(format::folder_for(GAME, host, Side::Server));
    fs::create_dir_all(&path).unwrap();
    assert!(has_server_slot(&folder));
    assert!(requires_server(&bundle));
    fs::write(path.join(format::RECORD), b"not json").unwrap();
    assert!(requires_server(&bundle));
    assert!(offer_for(&bundle, GAME, Side::Server).build.is_err());
    // A manifest restricted to clients is rejected even with no server package.
    let mut client = bundle.manifest.clone();
    client.side = horizon_platform::mod_package::manifest::Side::Client;
    assert!(in_files_for(&client, &files, GAME, Side::Server)
        .unwrap_err()
        .contains("client-only"));
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn server_offer_uses_the_exact_approved_snapshot_bytes() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    let (folder, compiled, game) = compiled_for_server("ready-server-approved");
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    for (name, bytes) in dedicated_images(&bundle, &compiled, &game, &binding) {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let approved = super::super::package::source_digest(
        &super::super::package::checked_files(&bundle).unwrap(),
    );
    assert!(offer_for_approved(&bundle, GAME, &approved)
        .unwrap()
        .build
        .unwrap()
        .is_some());
    let manifest = folder.join(super::super::NATIVE_MANIFEST);
    let mut text = fs::read(&manifest).unwrap();
    text.extend(b"\n# changed after consent");
    fs::write(manifest, text).unwrap();
    let Err(error) = offer_for_approved(&bundle, GAME, &approved) else {
        panic!("a changed approved package must refuse before the chooser");
    };
    assert!(error.contains("approved native server package changed"));
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn server_link_identity_binds_exact_sdk_full_compiler_profile_and_bytes() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    let (folder, compiled, _) = compiled_for_server("ready-server-link");
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    let sdk = "1".repeat(64);
    let links = BTreeMap::from([("dependency".into(), "2".repeat(64))]);
    let key = |binding: &ServerBinding, digest: &str, links: &BTreeMap<_, _>| {
        link_key(
            &bundle,
            prebuilt::Route::Engine,
            GAME,
            links,
            &compiled[0],
            Some((binding, digest)),
        )
        .unwrap()
    };
    let original = key(&binding, &sdk, &links);
    assert_eq!(original, key(&binding, &sdk, &links));
    let client = link_key(
        &bundle,
        prebuilt::Route::Engine,
        GAME,
        &links,
        &compiled[0],
        None,
    )
    .unwrap();
    assert_ne!(original, client);
    assert_ne!(original, key(&binding, &"3".repeat(64), &links));
    assert_ne!(original, key(&binding, &sdk, &BTreeMap::new()));
    let mut changed = binding.clone();
    changed.rustc.push_str("\nllvm-version: different");
    assert_ne!(original, key(&changed, &sdk, &links));
    changed = binding.clone();
    changed.profile = "other".into();
    assert_ne!(original, key(&changed, &sdk, &links));
    let mut bytes = fs::read(&compiled[0]).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&compiled[0], bytes).unwrap();
    assert_ne!(original, key(&binding, &sdk, &links));
    // Registry and Engine both bind the real image hash; the old client engine
    // key intentionally remains source-based.
    assert_eq!(
        client,
        link_key(
            &bundle,
            prebuilt::Route::Engine,
            GAME,
            &links,
            &compiled[0],
            None
        )
        .unwrap()
    );
    assert_eq!(
        key(&binding, &sdk, &links),
        link_key(
            &bundle,
            prebuilt::Route::Registry,
            GAME,
            &links,
            &compiled[0],
            Some((&binding, &sdk))
        )
        .unwrap()
    );
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn server_staging_requires_exact_bytes_descriptors_and_retained_inputs() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    let (folder, compiled, game) = compiled_for_server("ready-server-staging");
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    let files = dedicated_images(&bundle, &compiled, &game, &binding);
    let slot = format::slot(rust_toolchain::host().unwrap().target, Side::Server);
    let build = read(&files, GAME, &slot).unwrap();
    let candidate = || Candidate {
        build: Some(build.clone()),
        source: false,
        ..made(&build.id, &[])
    };
    assert!(choose(vec![candidate()]).unwrap().contains_key(&build.id));
    assert!(choose_prebuilt_only(vec![candidate()], &HashMap::new())
        .unwrap()
        .contains_key(&build.id));
    // A closed v3 image cannot silently ignore a newly selected optional code
    // dependency. Its complete dependency key list is exact even without src/.
    let with_optional = || {
        let mut closed = candidate();
        closed.links = vec!["optional".into()];
        vec![made("optional", &[]), closed]
    };
    for error in [
        choose(with_optional()).unwrap_err(),
        choose_prebuilt_only(with_optional(), &HashMap::new()).unwrap_err(),
    ] {
        assert_eq!(error.id, build.id);
        assert!(
            error.why.contains("installed optional dependency optional"),
            "{}",
            error.why
        );
    }
    // Preserve the v1 closed-client behavior: that image keeps its old
    // optional links until its author publishes a new one.
    let mut closed_client = made("legacy", &[]);
    closed_client.source = false;
    closed_client.links = vec!["optional".into()];
    assert!(
        choose_prebuilt_only(vec![made("optional", &[]), closed_client], &HashMap::new())
            .unwrap()
            .contains_key("legacy")
    );

    let ready = BTreeMap::from([(build.id.clone(), build.clone())]);
    assert_eq!(group_files(&ready).unwrap().len(), 2);
    assert_eq!(group_rows(&ready).unwrap().len(), 1);
    assert_eq!(
        group_retained(&ready).unwrap()[&build.id],
        build.server.as_ref().unwrap().retained_sha256
    );
    let directory = folder.parent().unwrap().join("unpacked");
    for (name, bytes) in files {
        let path = directory.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    assert_eq!(libraries(&[(&directory, &build)], &[]).unwrap().len(), 2);
    let library = directory.join(build.path(&build.library(Role::Mod).unwrap().file));
    let mut bytes = fs::read(&library).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&library, bytes).unwrap();
    assert!(libraries(&[(&directory, &build)], &[])
        .unwrap_err()
        .contains("checked exact ready image changed"));
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn server_add_rechecks_source_less_imported_retained_identity() {
    let Some(binding) = dedicated_binding() else {
        return;
    };
    let (folder, compiled, game) = compiled_for_server("ready-server-import");
    let root = folder.parent().unwrap();
    let bundle = super::super::bundle_in(&folder).unwrap().unwrap();
    let pack = Pack {
        output: root.join("source-less"),
        source: false,
        together: false,
        server: true,
        add: vec![],
    };
    let authored = write(
        &bundle,
        dedicated_images(&bundle, &compiled, &game, &binding),
        &pack,
    )
    .unwrap();
    // A broken replacement cannot touch an existing complete archive.
    let before = fs::read(&authored.path).unwrap();
    assert!(publish_server_archive(
        &authored.path,
        b"not a ZIP",
        &authored.builds,
        ("unused", "unused"),
        &bundle.manifest,
        false,
    )
    .is_err());
    assert_eq!(fs::read(&authored.path).unwrap(), before);
    let mut imported = horizon_platform::mod_package::index::native::Bundle::read(&authored.path)
        .unwrap()
        .files;
    let mut manifest = imported.remove(super::super::NATIVE_MANIFEST).unwrap();
    manifest.extend(b"\n# different retained manifest with the same id/version");
    let manifest = String::from_utf8(manifest).unwrap();
    let entries: Vec<_> = imported
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let tampered = root.join("tampered.hmod");
    fs::write(
        &tampered,
        horizon_platform::mod_package::Package::write_files(&manifest, &entries).unwrap(),
    )
    .unwrap();
    let output = root.join("should-not-exist");
    let err = write(
        &bundle,
        dedicated_images(&bundle, &compiled, &game, &binding),
        &Pack {
            output: output.clone(),
            add: vec![tampered],
            ..pack.clone()
        },
    )
    .unwrap_err();
    assert!(err.contains("package's files have changed"), "{err}");
    assert!(!output.exists());

    let authored = write(
        &bundle,
        dedicated_images(&bundle, &compiled, &game, &binding),
        &Pack {
            output: root.join("source"),
            source: true,
            ..pack
        },
    )
    .unwrap();
    let mut source =
        horizon_platform::mod_package::index::native::Bundle::read(&authored.path).unwrap();
    source
        .files
        .get_mut("src/lib.rs")
        .unwrap()
        .extend(b"// changed");
    assert!(
        in_files_for(&source.manifest, &source.files, GAME, Side::Server)
            .unwrap_err()
            .contains("source has changed")
    );

    // A source change after author compilation is a refusal, not an archive
    // which silently dropped the freshly made dedicated-server slot.
    let compiled_from = dedicated_images(&bundle, &compiled, &game, &binding);
    fs::write(folder.join("src/lib.rs"), b"// new author input").unwrap();
    let changed = root.join("source-changed-after-compile");
    let error = write(
        &bundle,
        compiled_from,
        &Pack {
            output: changed.clone(),
            source: false,
            together: false,
            server: true,
            add: vec![],
        },
    )
    .unwrap_err();
    assert!(
        error.contains("no longer matches this mod's source"),
        "{error}"
    );
    assert!(!changed.exists());
    fs::remove_dir_all(root).unwrap();
}
