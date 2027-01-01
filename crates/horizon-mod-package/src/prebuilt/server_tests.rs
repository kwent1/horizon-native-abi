//! A v3 server record is a separate role, never a new interpretation of a client record.
use super::*;

fn sha(c: char) -> String {
    c.to_string().repeat(64)
}

const GAME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RUST: &str = "1.99.1";
const LINUX: &str = "x86_64-unknown-linux-gnu";
const WINDOWS: &str = "x86_64-pc-windows-gnu";

fn compiler(target: &str) -> String {
    format!(
        "rustc {RUST} (abcdef123 2026-12-01)\nbinary: rustc\ncommit-hash: {}\ncommit-date: 2026-12-01\nhost: {target}\nrelease: {RUST}\nLLVM version: 22.1.0",
        "c".repeat(40)
    )
}

fn server(target: &str) -> Build {
    let dll = |name: &str| {
        if target == WINDOWS {
            format!("{name}.dll")
        } else {
            format!("lib{name}.so")
        }
    };
    let mut build = Build {
        version: SERVER_RECORD_VERSION,
        id: "gems_mod".into(),
        mod_version: "1.0.0".into(),
        horizon: GAME.into(),
        target: target.into(),
        rust: RUST.into(),
        sdk_sha256: sha('a'),
        source_sha256: sha('b'),
        libraries: vec![
            Library {
                file: dll("gems_mod"),
                sha256: sha('c'),
                role: Role::Mod,
                identity: format!("{GAME} gems_mod 1.0.0 {RUST}"),
            },
            Library {
                file: dll("std-1234"),
                sha256: sha('d'),
                role: Role::Support,
                identity: String::new(),
            },
            Library {
                file: dll("horizon_patch_gems_mod"),
                sha256: sha('e'),
                role: Role::Patch,
                identity: format!("{GAME} horizon_patch_gems_mod 0 {RUST}"),
            },
        ],
        patches: vec!["game::one".into()],
        lines: vec!["game::two".into()],
        link: sha('c'),
        links: BTreeMap::from([("dependency".into(), sha('f'))]),
        group: None,
        server: Some(ServerBinding {
            rustc: compiler(target),
            profile: SERVER_PROFILE.into(),
            retained_sha256: sha('1'),
        }),
    };
    build.link = link(&build);
    build
}

fn link(build: &Build) -> String {
    server_link_key(
        (&build.horizon, &build.target, &build.rust),
        build.server.as_ref().unwrap(),
        &build.sdk_sha256,
        &build.source_sha256,
        &build.library(Role::Mod).unwrap().sha256,
        &build.links,
    )
}

fn parse(build: &Build, slot: &str) -> Result<Build, String> {
    Build::parse(&serde_json::to_vec(build).unwrap(), GAME, slot)
}

#[test]
fn exact_server_role_holds_distinct_paths_for_both_published_targets() {
    for target in SERVER_TARGETS {
        let build = server(target);
        let storage = slot(target, Side::Server);
        assert_eq!(storage, format!("{target}-server"));
        assert_eq!(parse_slot(&storage), Some((target, Side::Server)));
        assert_eq!(parse_slot(target), Some((target, Side::Client)));
        assert_eq!(build.target, target);
        assert_eq!(build.side(), Side::Server);
        assert_eq!(build.slot(), storage);
        assert_eq!(
            build.path(RECORD),
            format!("{FOLDER}/{GAME}/{target}-server/{RECORD}")
        );
        assert_eq!(folder_for(GAME, target, Side::Client), folder(GAME, target));
        assert_eq!(parse(&build, &storage).unwrap(), build);
        let wrong_side = parse(&build, target).unwrap_err();
        assert!(wrong_side.contains("another SDK side"), "{wrong_side}");
        let mut client = build.clone();
        client.version = RECORD_VERSION;
        client.server = None;
        assert_eq!(parse(&client, target).unwrap(), client);
        assert!(parse(&client, &storage).is_err());
        let serialized = serde_json::to_value(&client).unwrap();
        assert!(serialized.get("server").is_none());
        assert!(serialized.get("group").is_none());
        // A role suffix is never appended to the actual binary target.
        let mut wrong = build.clone();
        wrong.target = storage.clone();
        assert!(
            parse(&wrong, &storage)
                .unwrap_err()
                .contains("another build")
        );
    }
    for bad in [
        "x86_64-unknown-linux-gnu-server-server",
        "x86_64-apple-darwin-server",
        "aarch64-pc-windows-gnullvm-server",
        "aarch64-unknown-linux-gnu-server",
        "x86_64-pc-windows-msvc-server",
        "x86_64-unknown-linux-gnu-SERVER",
        "..",
    ] {
        assert!(parse_slot(bad).is_none(), "{bad}");
        assert!(
            check_entry(&format!("{}{RECORD}", folder(GAME, bad)), 1).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn server_preserves_ordinary_shortened_manifest_versions_in_exact_identity() {
    let mut build = server(LINUX);
    build.mod_version = "1.2".into();
    build.libraries[0].identity = format!("{GAME} gems_mod 1.2 {RUST}");
    let slot = build.slot();
    assert_eq!(parse(&build, &slot).unwrap(), build);
    // A normalized comparison version is not a replacement for the exact
    // author-declared version in the loaded library descriptor.
    build.libraries[0].identity = format!("{GAME} gems_mod 1.2.0 {RUST}");
    assert!(parse(&build, &slot).is_err());
}

#[test]
fn server_requires_the_full_bound_record_and_rejects_wrong_compiler_profile_or_hashes() {
    let good = server(LINUX);
    assert_eq!(
        good.link,
        "741ac4664fa2e63d6b25190f2ea403ebb63d43ade61ef820c29008f1b9eff51a"
    );
    let storage = good.slot();
    let check = |edit: fn(&mut Build), why: &str| {
        let mut build = good.clone();
        edit(&mut build);
        let error = parse(&build, &storage).unwrap_err();
        assert!(error.contains(why), "{error}");
    };
    check(|b| b.server = None, "binding is missing");
    check(
        |b| b.server.as_mut().unwrap().profile = "debug".into(),
        "profile",
    );
    check(
        |b| b.server.as_mut().unwrap().rustc = compiler(WINDOWS),
        "compiler fingerprint",
    );
    check(
        |b| {
            b.server
                .as_mut()
                .unwrap()
                .rustc
                .push_str("\nrelease: 1.99.1")
        },
        "compiler fingerprint",
    );
    check(
        |b| {
            b.server
                .as_mut()
                .unwrap()
                .rustc
                .push_str("\nhost: x86_64-unknown-linux-gnu")
        },
        "compiler fingerprint",
    );
    check(
        |b| b.server.as_mut().unwrap().rustc.push('\n'),
        "compiler fingerprint",
    );
    check(|b| b.rust = "1.98.0".into(), "compiler fingerprint");
    check(
        |b| b.sdk_sha256 = "wrong".into(),
        "build or dependency identity",
    );
    check(
        |b| b.source_sha256 = "wrong".into(),
        "build or dependency identity",
    );
    check(
        |b| b.server.as_mut().unwrap().retained_sha256 = "wrong".into(),
        "build or dependency identity",
    );
    check(|b| b.link = "wrong".into(), "build or dependency identity");
    check(|b| b.link = sha('9'), "code-link identity");
    check(|b| b.sdk_sha256 = sha('9'), "code-link identity");
    check(|b| b.source_sha256 = sha('9'), "code-link identity");
    check(|b| b.libraries[0].sha256 = sha('9'), "code-link identity");
    check(
        |b| {
            b.links.insert("dependency".into(), sha('9'));
        },
        "code-link identity",
    );

    check(
        |b| {
            b.links.insert(b.id.clone(), sha('f'));
        },
        "build or dependency identity",
    );
    check(
        |b| {
            b.links.insert("other".into(), "wrong".into());
        },
        "build or dependency identity",
    );
    check(
        |b| b.libraries[0].identity = "another mod".into(),
        "library identity",
    );
    check(
        |b| b.libraries[0].file = "gems_mod.dll".into(),
        "library identity",
    );
    check(
        |b| b.libraries[1].identity = "unexpected support descriptor".into(),
        "library identity",
    );
    check(
        |b| b.libraries[2].file = "libwrong_patch.so".into(),
        "library identity",
    );
    check(
        |b| b.libraries[2].sha256 = "wrong".into(),
        "library identity",
    );
    let mut client = good.clone();
    client.version = RECORD_VERSION;
    assert!(
        parse(&client, LINUX)
            .unwrap_err()
            .contains("client prebuilt record")
    );
    let mut unknown = serde_json::to_value(&good).unwrap();
    unknown["server"]["unknown"] = true.into();
    assert!(Build::parse(&serde_json::to_vec(&unknown).unwrap(), GAME, &storage).is_err());
    unknown["server"].as_object_mut().unwrap().remove("unknown");
    unknown["server"]
        .as_object_mut()
        .unwrap()
        .remove("retained_sha256");
    assert!(Build::parse(&serde_json::to_vec(&unknown).unwrap(), GAME, &storage).is_err());
    assert!(
        Build::parse(&vec![b' '; MAX_RECORD as usize + 1], GAME, &storage)
            .unwrap_err()
            .contains("too large")
    );
}

fn library_bytes(target: &str, tag: u8) -> Vec<u8> {
    let mut bytes = vec![0; 256];
    let mut put = |at: usize, part: &[u8]| bytes[at..at + part.len()].copy_from_slice(part);
    if target == WINDOWS {
        put(0, b"MZ");
        put(60, &64u32.to_le_bytes());
        put(64, b"PE\0\0");
        put(68, &0x8664u16.to_le_bytes());
        put(86, &0x2000u16.to_le_bytes());
        put(88, &0x20bu16.to_le_bytes());
    } else {
        put(0, b"\x7fELF\x02\x01");
        put(16, &3u16.to_le_bytes());
        put(18, &62u16.to_le_bytes());
    }
    bytes.push(tag);
    bytes
}

#[test]
fn server_library_check_uses_the_real_platform_not_the_role_suffix() {
    for target in SERVER_TARGETS {
        let mut build = server(target);
        let bytes = library_bytes(target, 1);
        build.libraries[0].sha256 = format!("{:x}", Sha256::digest(&bytes));
        let library = &build.libraries[0];
        build.check(library, &bytes).unwrap();
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() = 2;
        assert!(
            build
                .check(library, &changed)
                .unwrap_err()
                .contains("SHA-256")
        );
        let other = library_bytes(if target == WINDOWS { LINUX } else { WINDOWS }, 1);
        let wrong = Library {
            sha256: format!("{:x}", Sha256::digest(&other)),
            ..library.clone()
        };
        assert!(build.check(&wrong, &other).is_err());
    }
}

#[test]
fn one_hmod_can_hold_client_and_server_slots_without_overwriting_same_named_images() {
    use std::io::{Cursor, Read};
    // Packaging-only fixture headers. They are never executed.
    let mut builds = [server(LINUX), server(LINUX)];
    builds[0].version = RECORD_VERSION;
    builds[0].server = None;
    let mut entries = BTreeMap::new();
    for (at, build) in builds.iter_mut().enumerate() {
        for index in 0..build.libraries.len() {
            let bytes = library_bytes(LINUX, (at * 10 + index) as u8);
            build.libraries[index].sha256 = format!("{:x}", Sha256::digest(&bytes));
            entries.insert(build.path(&build.libraries[index].file), bytes);
        }
        if build.side() == Side::Server {
            build.link = link(build);
        }
        entries.insert(build.path(RECORD), serde_json::to_vec(build).unwrap());
    }
    let manifest = format!(
        "id='gems_mod'\nname='Gems Mod'\nversion='1.0.0'\napi='0.2'\ncapabilities=['registries']\n[native]\ngame='26.3'\nhorizon='{GAME}'\nmixins='{}'\n",
        "b".repeat(40)
    );
    entries.insert(
        "Cargo.toml".into(),
        b"[package]\nname='gems_mod'\nversion='1.0.0'\n".to_vec(),
    );
    let files = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect::<Vec<_>>();
    let package = crate::Package::write_files(&manifest, &files).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let actual = crate::Package::read_zip(&mut zip).unwrap();
    assert!(actual.is_native());
    let mut get = |name: &str| {
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    };
    for build in builds {
        let read = Build::parse(&get(&build.path(RECORD)), GAME, &build.slot()).unwrap();
        assert_eq!(read, build);
        for library in &build.libraries {
            build
                .check(library, &get(&build.path(&library.file)))
                .unwrap();
        }
    }
    let client = folder_for(GAME, LINUX, Side::Client);
    let server = folder_for(GAME, LINUX, Side::Server);
    let file = "libgems_mod.so";
    assert_ne!(
        get(&format!("{client}{file}")),
        get(&format!("{server}{file}"))
    );
    assert!(check_entry(&format!("{client}{RECORD}"), 1).is_ok());
    assert!(check_entry(&format!("{server}{RECORD}"), 1).is_ok());
    assert!(check_entry(&format!("{server}{file}"), MAX_LIBRARY + 1).is_err());
    assert!(check_entry(&format!("{server}sub/{file}"), 1).is_err());
}
