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
    )
    .unwrap();
    let pack = Pack {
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
