use super::*;
use crate::Package;

const WINDOWS: &str = "x86_64-pc-windows-msvc";
const LINUX: &str = "x86_64-unknown-linux-gnu";
const MANIFEST_TEXT: &str = "id = 'probe'\r\nname = 'Probe'\nversion = '1.2.3'\napi = '0.2'\nside = 'client'\nlicense = 'All Rights Reserved'\ncapabilities = ['registries']\n[abi]\nbridge = 1\n";

/// Headers only: enough for the package's checks, not for a system loader.
fn dll() -> Vec<u8> {
    let mut image = vec![0; 96];
    image[..2].copy_from_slice(b"MZ");
    image[60] = 64;
    image[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    image[86..90].copy_from_slice(b"\0\x20\x0b\x02");
    image
}

fn so() -> Vec<u8> {
    let mut image = vec![0; 64];
    image[..6].copy_from_slice(b"\x7fELF\x02\x01");
    image[16] = 3;
    image[18] = 62;
    image
}

/// A header and its load commands: LC_ID_DYLIB, then LC_CODE_SIGNATURE when `signed`.
fn dylib(cpu: u32, signed: bool) -> Vec<u8> {
    let commands: &[[u32; 4]] = &[[0xd, 16, 0, 0], [0x1d, 16, 0, 0]];
    let commands = &commands[..1 + usize::from(signed)];
    let count = commands.len() as u32;
    [0xfeed_facf, cpu, 0, 6, count, count * 16, 0, 0]
        .iter()
        .chain(commands.iter().flatten())
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

struct Project(tempfile::TempDir);

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        write("Cargo.toml", b"[package]\nname='probe'\n");
        write("src/lib.rs", b"pub fn hooks() {}\n");
        write("LICENSE.txt", b"All rights reserved.\n");
        write("notes.txt", b"private\n");
        write("assets/probe/lang/en_us.json", b"{}");
        Self(dir)
    }

    fn output(&self) -> PathBuf {
        self.0.path().join("probe.hmod")
    }

    fn pack(&self, source: bool) -> AbiPackage {
        let libraries = BTreeMap::from([(WINDOWS.into(), dll()), (LINUX.into(), so())]);
        pack_to(
            self.0.path(),
            MANIFEST_TEXT,
            &libraries,
            source,
            &self.output(),
        )
        .unwrap();
        AbiPackage::open(&self.output()).unwrap()
    }

    /// The packed files, changed by `change`, written as another package.
    fn changed(&self, change: impl FnOnce(&mut Vec<(String, Vec<u8>)>)) -> PathBuf {
        self.pack(false);
        let mut zip = zip::ZipArchive::new(std::fs::File::open(self.output()).unwrap()).unwrap();
        let mut files: Vec<_> = (0..zip.len())
            .map(|i| {
                let mut entry = zip.by_index(i).unwrap();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (entry.name().unwrap().into_owned(), bytes)
            })
            .collect();
        change(&mut files);
        let path = self.0.path().join("changed.hmod");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in files {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }
}

fn names_in(package: &mut AbiPackage) -> Vec<String> {
    names(&mut package.zip)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

fn refusal(path: &Path) -> AbiError {
    AbiPackage::open(path).err().expect("must be refused")
}

#[test]
fn a_package_keeps_the_manifest_and_gives_each_platform_its_library() {
    let project = Project::new();
    let mut package = project.pack(false);
    assert_eq!(package.manifest_text(), MANIFEST_TEXT);
    assert_eq!(package.library(WINDOWS).unwrap(), dll());
    assert_eq!(package.library(LINUX).unwrap(), so());
    assert_eq!(
        package
            .library("aarch64-apple-darwin")
            .unwrap_err()
            .to_string(),
        "the mod has no library for this platform (aarch64-apple-darwin); it has x86_64-pc-windows-msvc, x86_64-unknown-linux-gnu"
    );
}

#[test]
fn the_clipboard_is_off_until_the_manifest_asks() {
    let asks = |text: &str| parse_manifest(text).unwrap().abi.unwrap().clipboard;
    assert!(!asks(MANIFEST_TEXT));
    assert!(asks(&format!("{MANIFEST_TEXT}clipboard = true\n")));
}

#[test]
fn the_licence_always_travels_and_the_source_only_when_asked() {
    let project = Project::new();
    let base = [
        "horizon-mod.toml",
        "LICENSE.txt",
        "abi.json",
        "abi/x86_64-pc-windows-msvc/mod.dll",
        "abi/x86_64-unknown-linux-gnu/mod.so",
        "assets/probe/lang/en_us.json",
    ];
    assert_eq!(names_in(&mut project.pack(false)), base);
    std::fs::remove_file(project.output()).unwrap();
    let with_source = names_in(&mut project.pack(true));
    assert_eq!(with_source.len(), base.len() + 2);
    assert!(with_source.contains(&"src/lib.rs".to_owned()));
    assert!(!with_source.contains(&"notes.txt".to_owned()));
}

#[test]
fn equal_inputs_give_equal_bytes() {
    let project = Project::new();
    let libraries = BTreeMap::from([(LINUX.to_owned(), so())]);
    let once = pack(project.0.path(), MANIFEST_TEXT, &libraries, true).unwrap();
    let again = pack(project.0.path(), MANIFEST_TEXT, &libraries, true).unwrap();
    assert_eq!(once, again);
}

#[test]
fn readers_that_expect_no_native_code_refuse_the_package() {
    let project = Project::new();
    project.pack(false);
    let error = Package::read(&project.output()).err().unwrap();
    assert!(error.contains("compiled native library"), "{error}");
}

#[test]
fn changed_files_are_refused() {
    let project = Project::new();
    let path = project.changed(|files| files[0].1.extend(b"# edited\n"));
    assert!(matches!(refusal(&path), AbiError::ManifestChanged));

    let project = Project::new();
    let path = project.changed(|files| {
        let library = files.iter_mut().find(|(n, _)| n.ends_with("mod.so"));
        library.unwrap().1.push(0);
    });
    let mut package = AbiPackage::open(&path).unwrap();
    assert!(matches!(
        package.library(LINUX),
        Err(AbiError::Digest { target }) if target == LINUX
    ));
    // The other platform's library is whole.
    package.library(WINDOWS).unwrap();
}

#[test]
fn libraries_and_the_record_must_agree() {
    let project = Project::new();
    let path = project.changed(|files| files.retain(|(name, _)| !name.ends_with("mod.so")));
    assert!(matches!(refusal(&path), AbiError::Unlisted(name) if name.ends_with("mod.so")));

    let project = Project::new();
    let path = project.changed(|files| files.push(("abi/extra/mod.dll".into(), dll())));
    assert!(matches!(refusal(&path), AbiError::Unlisted(name) if name == "abi/extra/mod.dll"));
}

#[test]
fn a_library_outside_its_place_is_refused() {
    for name in ["helper.dll", "assets/probe/helper.dll", "LICENSE.exe"] {
        let project = Project::new();
        let path = project.changed(|files| files.push((name.into(), dll())));
        refusal(&path);
    }
    // The header gives an executable away under any name.
    let project = Project::new();
    let path = project.changed(|files| files.push(("README".into(), dll())));
    refusal(&path);
}

#[test]
fn unsafe_and_ambiguous_paths_are_refused() {
    for name in ["../mod.dll", "abi\\x\\mod.dll", "Horizon-Mod.toml"] {
        let project = Project::new();
        let path = project.changed(|files| files.push((name.into(), b"x".to_vec())));
        refusal(&path);
    }
}

#[test]
fn newer_formats_say_so() {
    let project = Project::new();
    let path = project.changed(|files| {
        let record = files.iter_mut().find(|(n, _)| n == RECORD).unwrap();
        record.1 = br#"{"version":2,"new":true}"#.to_vec();
    });
    assert!(matches!(refusal(&path), AbiError::Record { found: 2 }));
    let newer = MANIFEST_TEXT.replace("bridge = 1", "bridge = 2");
    assert!(matches!(
        parse_manifest(&newer),
        Err(AbiError::Bridge { found: 2 })
    ));
}

#[test]
fn packing_refuses_a_library_of_another_platform() {
    let project = Project::new();
    let wrong = BTreeMap::from([(WINDOWS.to_owned(), so())]);
    assert!(matches!(
        pack(project.0.path(), MANIFEST_TEXT, &wrong, false),
        Err(AbiError::WrongFormat { .. })
    ));
    let unknown = BTreeMap::from([("sparc".to_owned(), so())]);
    assert!(matches!(
        pack(project.0.path(), MANIFEST_TEXT, &unknown, false),
        Err(AbiError::UnknownTarget(_))
    ));
    let empty = pack_to(
        project.0.path(),
        MANIFEST_TEXT,
        &BTreeMap::new(),
        false,
        &project.output(),
    );
    assert!(empty.is_err());
    assert!(!project.output().exists());
}

#[test]
fn the_abi_table_stands_alone() {
    for extra in [
        "[wasm]\nsha512 = ''\ntoolchain = 't'\n".to_owned(),
        format!(
            "[native]\ngame = '26.4.1'\nhorizon = '{}'\nmixins = '{}'\n",
            "a".repeat(40),
            "b".repeat(40)
        ),
        "[[internals]]\npath = 'game::tick'\n".to_owned(),
    ] {
        assert!(Manifest::parse(&format!("{MANIFEST_TEXT}{extra}")).is_err());
    }
    let plain = MANIFEST_TEXT.replace("[abi]\nbridge = 1\n", "");
    assert!(matches!(
        parse_manifest(&plain),
        Err(AbiError::NotAbi { .. })
    ));
}

#[test]
fn extracting_reuses_a_whole_library_and_replaces_a_damaged_one() {
    let project = Project::new();
    let mut package = project.pack(false);
    let cache = tempfile::tempdir().unwrap();
    let folder = package.extract(LINUX, cache.path()).unwrap();
    assert_eq!(
        folder.file_name().unwrap().to_str(),
        Some(package.digest(LINUX).unwrap())
    );
    let library = folder.join("mod.so");
    assert_eq!(std::fs::read(&library).unwrap(), so());
    std::fs::write(&library, b"damaged").unwrap();
    assert_eq!(package.extract(LINUX, cache.path()).unwrap(), folder);
    assert_eq!(std::fs::read(&library).unwrap(), so());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn macos_takes_one_processor_and_apple_silicon_needs_a_signature() {
    const INTEL: &str = "x86_64-apple-darwin";
    const APPLE: &str = "aarch64-apple-darwin";
    let (intel, apple) = (0x0100_0007, 0x0100_000c);
    let pack = |target: &str, image: Vec<u8>| {
        let project = Project::new();
        let libraries = BTreeMap::from([(target.to_owned(), image)]);
        pack_to(
            project.0.path(),
            MANIFEST_TEXT,
            &libraries,
            false,
            &project.output(),
        )
        .and_then(|_| AbiPackage::open(&project.output())?.library(target))
        .map_err(|e| e.to_string())
    };
    assert_eq!(
        pack(INTEL, dylib(intel, false)).unwrap(),
        dylib(intel, false)
    );
    assert_eq!(pack(APPLE, dylib(apple, true)).unwrap(), dylib(apple, true));

    let error = pack(APPLE, dylib(apple, false)).unwrap_err();
    assert!(error.contains("no code signature"), "{error}");
    let error = pack(APPLE, dylib(intel, true)).unwrap_err();
    assert!(error.contains("is not a"), "{error}");
    // Load commands that end early, or never advance.
    let mut short = dylib(apple, true);
    short.truncate(40);
    let error = pack(APPLE, short).unwrap_err();
    assert!(error.contains("no code signature"), "{error}");
    let mut stuck = dylib(apple, true);
    stuck[36..40].fill(0);
    let error = pack(APPLE, stuck).unwrap_err();
    assert!(error.contains("no code signature"), "{error}");
}

fn sided_manifest(side: &str) -> String {
    MANIFEST_TEXT.replace(
        "side = 'client'",
        &format!("side = '{side}'\nnamespaces = ['extra']"),
    )
}

fn content_file(project: &Project, path: &str, data: &[u8]) {
    let path = project.0.path().join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

#[test]
fn compatible_sides_keep_the_exact_manifest_library_and_vanilla_data() {
    let image = so();
    let libraries = BTreeMap::from([(LINUX.into(), image.clone())]);
    for side in ["client", "server", "both", "both_optional"] {
        let project = Project::new();
        let text = sided_manifest(side);
        let recipe = "data/extra/recipe/gem.json";
        content_file(
            &project,
            recipe,
            br#"{"type":"minecraft:crafting_shapeless"}"#,
        );
        // Server and optional peers can't rely on a client having this item. The other
        // sides retain the ordinary registry-content behavior of the package format.
        let item = "data/extra/horizon/item/gem.json";
        if matches!(side, "client" | "both") {
            content_file(&project, item, br#"{"template":"minecraft:diamond"}"#);
        }
        pack_to(
            project.0.path(),
            &text,
            &libraries,
            false,
            &project.output(),
        )
        .unwrap();
        let mut package = AbiPackage::open(&project.output()).unwrap();
        assert_eq!(package.manifest_text(), text);
        assert_eq!(package.digest(LINUX).unwrap(), sha256(&image));
        assert_eq!(package.library(LINUX).unwrap(), image);
        let names = names_in(&mut package);
        assert!(names.iter().any(|name| name == recipe));
        assert!(
            names
                .iter()
                .any(|name| name == "assets/probe/lang/en_us.json")
        );
        assert_eq!(
            names.iter().any(|name| name == item),
            matches!(side, "client" | "both")
        );
    }
}

#[test]
fn registry_files_refuse_server_and_optional_abi_on_both_author_and_player() {
    let libraries = BTreeMap::from([(LINUX.into(), so())]);
    for side in ["server", "both_optional"] {
        let text = sided_manifest(side);
        for member in [
            "data/probe/horizon/item/gem.json",
            "data/extra/horizon/future/new.json",
        ] {
            let project = Project::new();
            pack_to(
                project.0.path(),
                &text,
                &libraries,
                false,
                &project.output(),
            )
            .unwrap();
            let expected = format!(
                "probe: a side = \"{side}\" mod carries {member}, which every client must have; declare side = \"both\""
            );
            // Neither side needs to parse the declared content; even a new kind must refuse.
            let bytes = b"not JSON";
            content_file(&project, member, bytes);
            assert_eq!(
                pack(project.0.path(), &text, &libraries, false)
                    .unwrap_err()
                    .to_string(),
                expected
            );
            let unpublished = project.0.path().join("refused.hmod");
            assert_eq!(
                pack_to(project.0.path(), &text, &libraries, false, &unpublished)
                    .unwrap_err()
                    .to_string(),
                expected
            );
            assert!(!unpublished.exists());
            // A package supplied independently of our writer must get the same refusal,
            // before its library can be extracted, much less attached to the game.
            let archive = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(project.output())
                .unwrap();
            let mut zip = zip::ZipWriter::new_append(archive).unwrap();
            zip.start_file(member, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
            drop(zip.finish().unwrap());
            let cache = project.0.path().join("cache");
            let error = AbiPackage::open(&project.output())
                .and_then(|mut package| package.extract(LINUX, &cache))
                .unwrap_err();
            assert_eq!(error.to_string(), expected);
            assert!(!cache.exists());
        }
    }
}
