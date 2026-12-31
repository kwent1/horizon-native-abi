use super::*;

const LINUX: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";

fn text(id: &str, version: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Test\"\nversion = \"{version}\"\napi = \"0.2\"\nside = \"client\"\n\
         license = \"MIT\"\ncapabilities = [\"registries\"]\n\n[abi]\nbridge = 1\n"
    )
}

/// The start of a Linux library, with `salt` to tell two apart.
fn library(target: &str, salt: u8) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[16] = 3;
    bytes[18] = if target == ARM { 183 } else { 62 };
    bytes.push(salt);
    bytes
}

fn package(folder: &Path, file: &str, text: &str, target: &str, salt: u8) -> PathBuf {
    let path = folder.join(file);
    let libraries = BTreeMap::from([(target.to_owned(), library(target, salt))]);
    abi::pack_to(folder, text, &libraries, false, &path).unwrap();
    path
}

#[test]
fn native_pack_finds_the_mods_with_abi() {
    let folder = tempfile::tempdir().unwrap();
    let put = |name: &str, text: &str| {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    };
    let second = put("two/horizon-mod.toml", &text("two", "1"));
    let first = put("one/horizon-mod.toml", &text("one", "1"));
    assert_eq!(manifests(folder.path()).unwrap(), [first.clone(), second]);
    assert_eq!(manifests(&folder.path().join("one")).unwrap(), [first]);

    // A mod for one game build, which keeps its package for this route in a second manifest.
    put("pinned/horizon-mod.toml", "id = \"pinned\"\n[native]\n");
    let extra = put("pinned/abi.toml", &text("pinned", "1"));
    let pinned = folder.path().join("pinned");
    assert!(manifests(&pinned).unwrap().is_empty());
    assert_eq!(manifests(&extra).unwrap(), [extra]);
    assert!(manifests(folder.path()).unwrap_err().contains("[abi]"));
}

#[test]
fn native_pack_adds_the_libraries_of_other_platforms() {
    let folder = tempfile::tempdir().unwrap();
    let here = folder.path();
    let own = text("one", "1");
    let mods = [(
        Path::new("one/horizon-mod.toml"),
        "one".to_owned(),
        own.clone(),
    )];
    let arm = package(here, "arm.hmod", &own, ARM, 1);
    let mut added = others(&mods, std::slice::from_ref(&arm))
        .unwrap()
        .remove("one")
        .unwrap();
    added.insert(LINUX.into(), library(LINUX, 2));
    let pack = Pack {
        output: here,
        source: false,
        add: &[],
    };
    // The second time over the first package.
    for _ in 0..2 {
        let packed = write(here, "one", &own, &added, &pack).unwrap();
        assert_eq!(packed.path, here.join("one.hmod"));
        assert_eq!(packed.targets, [ARM, LINUX]);
        let mut made = AbiPackage::open(&packed.path).unwrap();
        assert_eq!(made.library(ARM).unwrap(), library(ARM, 1));
        assert_eq!(made.library(LINUX).unwrap(), library(LINUX, 2));
    }

    let refused = |file: PathBuf| others(&mods, &[arm.clone(), file]).unwrap_err();
    let older = package(here, "older.hmod", &text("one", "0"), LINUX, 1);
    assert!(refused(older).contains("another horizon-mod.toml"));
    let stranger = package(here, "stranger.hmod", &text("two", "1"), LINUX, 1);
    assert!(refused(stranger).contains("isn't one of the mods"));
    let again = package(here, "again.hmod", &own, ARM, 9);
    assert!(refused(again).contains("two different libraries"));
}

#[test]
fn native_pack_takes_the_bridge_from_where_the_mod_takes_its_api() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("my \"mod\"");
    let crates = folder.path().join("horizon/crates");
    let metadata = |source: Value| {
        serde_json::json!({ "packages": [
            { "name": "my-mod", "manifest_path": project.join("Cargo.toml") },
            { "name": API, "source": source,
              "manifest_path": crates.join(API).join("Cargo.toml") },
        ]})
    };
    let read = |source: Value| sources(&metadata(source), &project, "my_mod");
    assert!(read(Value::Null).unwrap_err().contains(BRIDGE));

    let bridge = crates.join(BRIDGE);
    fs::create_dir_all(&bridge).unwrap();
    fs::write(bridge.join("Cargo.toml"), "").unwrap();
    let entry = |source: Value| {
        let (name, sdk) = read(source).unwrap();
        let made: toml::Table = toml::from_str(&entry_manifest(&name, &project, &sdk)).unwrap();
        made["dependencies"].clone()
    };
    let local = entry(Value::Null);
    assert_eq!(local["guest"]["package"].as_str(), Some("my-mod"));
    assert_eq!(local["guest"]["path"].as_str(), project.to_str());
    assert_eq!(local[BRIDGE]["path"].as_str(), bridge.to_str());

    let remote = entry("git+https://example.org/horizon?branch=main#0123".into());
    assert_eq!(
        remote[BRIDGE]["git"].as_str(),
        Some("https://example.org/horizon")
    );
    assert_eq!(remote[BRIDGE]["branch"].as_str(), Some("main"));
    assert!(remote[BRIDGE].get("path").is_none());
}

#[test]
fn native_pack_names_windows_platforms_as_packages_do() {
    assert_eq!(
        platform("x86_64-pc-windows-gnu").unwrap(),
        "x86_64-pc-windows-msvc"
    );
    assert_eq!(
        platform("aarch64-pc-windows-gnullvm").unwrap(),
        "aarch64-pc-windows-msvc"
    );
    assert_eq!(platform(LINUX).unwrap(), LINUX);
    assert!(platform("x86_64-pc-windows-other").is_err());
    assert!(platform("i686-pc-windows-gnu").is_err());
}
