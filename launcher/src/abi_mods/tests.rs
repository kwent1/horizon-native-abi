use super::*;
use horizon_platform::mod_package::abi::pack_to;
use std::collections::BTreeMap;

const HERE: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";

/// The start of a Linux library for `target`, with `salt` to tell two apart. Nothing loads it.
fn library(target: &str, salt: &str) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[16] = 3;
    bytes[18] = if target == ARM { 183 } else { 62 };
    bytes.extend(salt.as_bytes());
    bytes
}

struct Home {
    dir: tempfile::TempDir,
    settings: Settings,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            settings: Settings::default(),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// A package of mod `id`, outside the game folder's own mods.
    fn package(&self, id: &str, version: &str, targets: &[&str], more: &str) -> PathBuf {
        let project = tempfile::tempdir().unwrap();
        let out = self.path().join(format!("{id}-{version}.hmod"));
        let _ = fs::remove_file(&out);
        let (top, end) = more.split_once("---").unwrap_or(("", more));
        let manifest = format!(
            "id = \"{id}\"\nname = \"Test {id}\"\nversion = \"{version}\"\napi = \"0.2\"\n\
             side = \"client\"\nlicense = \"MIT\"\ncapabilities = [\"registries\"]\n{top}\n[abi]\nbridge = 1\n{end}"
        );
        let libraries: BTreeMap<String, Vec<u8>> = targets
            .iter()
            .map(|t| ((*t).to_owned(), library(t, version)))
            .collect();
        pack_to(project.path(), &manifest, &libraries, false, &out).unwrap();
        out
    }

    fn offer(&self, file: &Path) -> Result<Offer, String> {
        offer(self.path(), file, &game(HERE), &self.settings)
    }

    /// Trusts without the settings file, which other tests share.
    fn allow(&mut self, id: &str, sha256: &str) {
        self.settings
            .record_consents(&[(key(id), sha256.to_owned())]);
    }

    fn add(&mut self, id: &str, version: &str, more: &str) -> Installed {
        let file = self.package(id, version, &[HERE], more);
        let offer = self.offer(&file).unwrap();
        self.allow(id, &offer.sha256);
        install(&offer, &self.settings).unwrap()
    }

    fn start(&self) -> Start {
        start(self.path(), &game(HERE), &self.settings)
    }

    /// The versions the game gets.
    fn runs(&self) -> Vec<String> {
        self.start()
            .packages
            .iter()
            .map(|p| AbiPackage::open(p).unwrap().manifest.version)
            .collect()
    }
}

fn game(target: &str) -> Game {
    Game::Opens(Support {
        bridge: vec![1],
        target: target.into(),
    })
}

#[test]
fn a_package_is_installed_only_once_the_player_trusts_it() {
    let mut home = Home::new();
    let file = home.package("hello", "1.0.0", &[HERE], "");
    let offer = home.offer(&file).unwrap();
    assert!(!offer.trusted);
    assert!(install(&offer, &home.settings).is_err());
    assert!(list(home.path()).is_empty());

    home.allow("hello", &offer.sha256);
    // The question is over the offer's own copy, not whatever is in the file by now.
    fs::write(&file, "something else").unwrap();
    let done = install(&offer, &home.settings).unwrap();
    assert!(done.enabled);
    assert_eq!(done.current.version, "1.0.0");
    assert_eq!(home.runs(), ["1.0.0"]);
}

#[test]
fn a_file_put_into_the_mods_folder_is_found_and_moved_by_the_install() {
    let mut home = Home::new();
    let file = home.package("hello", "1.0.0", &[HERE], "");
    let folder = home.path().join("horizon-mods");
    fs::create_dir_all(&folder).unwrap();
    let inside = folder.join("anything.hmod");
    fs::copy(&file, &inside).unwrap();
    assert_eq!(put_in(home.path()), std::slice::from_ref(&inside));
    assert!(home.start().packages.is_empty());

    let offer = home.offer(&inside).unwrap();
    assert!(inside.exists());
    home.allow("hello", &offer.sha256);
    install(&offer, &home.settings).unwrap();
    assert!(put_in(home.path()).is_empty());
    assert_eq!(home.runs(), ["1.0.0"]);
    // A file from elsewhere stays the player's.
    install(&home.offer(&file).unwrap(), &home.settings).unwrap();
    assert!(file.exists());
}

#[test]
fn an_update_asks_again_and_can_be_taken_back() {
    let mut home = Home::new();
    home.add("hello", "1.0.0", "");
    let file = home.package("hello", "2.0.0", &[HERE], "");
    let offer = home.offer(&file).unwrap();
    assert_eq!(offer.replaces.as_deref(), Some("1.0.0"));
    assert!(install(&offer, &home.settings).is_err());
    assert_eq!(home.runs(), ["1.0.0"]);

    home.allow("hello", &offer.sha256);
    java::set_enabled(home.path(), "hello", false).unwrap();
    assert!(!install(&offer, &home.settings).unwrap().enabled);
    java::set_enabled(home.path(), "hello", true).unwrap();
    assert_eq!(home.runs(), ["2.0.0"]);

    rollback(home.path(), "hello").unwrap();
    assert_eq!(home.runs(), ["1.0.0"]);
    rollback(home.path(), "hello").unwrap();
    assert_eq!(home.runs(), ["2.0.0"]);
}

#[test]
fn only_the_last_two_packages_stay_on_disk() {
    let mut home = Home::new();
    for version in ["1.0.0", "2.0.0", "3.0.0"] {
        home.add("hello", version, "");
    }
    let packages = fs::read_dir(home.path().join(DIR).join("hello"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "hmod"))
        .count();
    assert_eq!(packages, 2);
    rollback(home.path(), "hello").unwrap();
    assert_eq!(home.runs(), ["2.0.0"]);
}

#[test]
fn going_back_is_refused_without_an_intact_earlier_version() {
    let mut home = Home::new();
    let first = home.add("hello", "1.0.0", "");
    assert!(rollback(home.path(), "hello").is_err());
    home.add("hello", "2.0.0", "");
    fs::write(home.path().join(first.file()), "changed").unwrap();
    assert!(rollback(home.path(), "hello").is_err());
    assert_eq!(home.runs(), ["2.0.0"]);
}

#[test]
fn the_library_is_the_one_for_the_game_not_the_computer() {
    let home = Home::new();
    let both = home.package("hello", "1.0.0", &[HERE, ARM], "");
    for target in [HERE, ARM] {
        let offer = offer(home.path(), &both, &game(target), &home.settings).unwrap();
        assert_eq!(offer.target, target);
    }
    let one = home.package("hello", "1.0.0", &[ARM], "");
    let error = home.offer(&one).unwrap_err();
    assert!(error.contains(HERE) && error.contains(ARM), "{error}");
}

#[test]
fn a_game_that_opens_none_is_said_before_the_install() {
    let reply = |content| Game::from_reply(&serde_json::json!({ "content": content }));
    assert_eq!(reply(serde_json::json!({})), Game::Cannot);
    let opens = serde_json::json!({ "native_abi": { "bridge": [1], "target": HERE } });
    assert_eq!(reply(opens), game(HERE));

    let home = Home::new();
    let file = home.package("hello", "1.0.0", &[HERE], "");
    assert!(offer(home.path(), &file, &Game::Cannot, &home.settings).is_err());
    let newer = Game::Opens(Support {
        bridge: vec![2],
        target: HERE.into(),
    });
    assert!(offer(home.path(), &file, &newer, &home.settings).is_err());
}

#[test]
fn a_mod_stays_out_when_its_file_changed_or_its_permission_is_gone() {
    let mut home = Home::new();
    let changed = home.add("changed", "1.0.0", "");
    home.add("fine", "1.0.0", "");
    let other = home.package("changed", "9.0.0", &[HERE], "");
    fs::copy(other, home.path().join(changed.file())).unwrap();
    let start = home.start();
    assert_eq!(start.packages.len(), 1);
    assert!(matches!(&start.held[..], [(id, Held::Because(_))] if id == "changed"));

    home.settings = Settings::default();
    let start = home.start();
    assert!(start.packages.is_empty());
    assert!(start.held.iter().all(|(_, held)| *held == Held::Permission));
}

#[test]
fn picker_admits_exact_trusted_ready_packages_without_needing_a_native_build() {
    use crate::browser::horizon::wanted::Wanted;

    let mut home = Home::new();
    let base = home.path().join("horizon-mods/base");
    fs::create_dir_all(&base).unwrap();
    let manifest = |id| {
        format!(
            "id = \"{id}\"\nname = \"Base\"\nversion = \"1.0.0\"\napi = \"0.2\"\ncapabilities = [\"registries\"]\n"
        )
    };
    fs::write(base.join("horizon-mod.toml"), manifest("base")).unwrap();
    java::set_enabled(home.path(), "base", true).unwrap();
    let deps = "[dependencies]\nbase = \"^1\"\n";
    let first = home.add("ready", "1.0.0", deps);

    // Packages and switches are real; the explicit reply describes a candidate
    // executable's reported ABI support, not a test launch of that executable.
    let snapshot = Wanted::read_with(home.path(), || Ok(home.settings.clone())).unwrap();
    assert!(!snapshot.empty());
    assert!(!snapshot.native());
    let candidate = |bridge, target, api: Option<serde_json::Value>| {
        let mut reply = serde_json::json!({
            "content": {"native_abi": {"bridge": [bridge], "target": target}}
        });
        if let Some(api) = api {
            reply["content"]["mod"] = serde_json::json!({"api": api});
        }
        PickerGame::from_reply(&reply)
    };
    let api = || Some(serde_json::json!(["0.2"]));
    assert_eq!(
        snapshot.ready_fits_for_game(&candidate(1, HERE, api())),
        Ok(true)
    );
    assert_eq!(
        snapshot.ready_fits_for_game(&candidate(1, ARM, api())),
        Ok(false)
    );
    assert_eq!(
        snapshot.ready_fits_for_game(&candidate(2, HERE, api())),
        Ok(false)
    );
    assert_eq!(
        snapshot.ready_fits_for_game(&PickerGame::from_reply(
            &serde_json::json!({"content": {"mod": {"api": ["0.2"]}}})
        )),
        Ok(false)
    );
    assert_eq!(
        snapshot.ready_fits_for_game(&candidate(1, HERE, Some(serde_json::json!(["9.9"])))),
        Ok(false)
    );
    for unsupported in [
        None,
        Some(serde_json::json!("0.2")),
        Some(serde_json::json!([1])),
    ] {
        assert!(snapshot
            .ready_fits_for_game(&candidate(1, HERE, unsupported))
            .is_err());
    }
    assert!(snapshot
        .ready_fits_for_game(&PickerGame::unknown())
        .is_err());
    assert!(Wanted::read_with(home.path(), || Ok(Settings::default())).is_err());

    java::set_enabled(home.path(), "base", false).unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());
    java::set_enabled(home.path(), "base", true).unwrap();

    // No duplicate id in the ordinary and Ready inventories.
    let duplicate = home.path().join("horizon-mods/ready");
    fs::create_dir_all(&duplicate).unwrap();
    fs::write(duplicate.join("horizon-mod.toml"), manifest("ready")).unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());
    fs::remove_dir_all(duplicate).unwrap();

    // A same-version replacement is still a different exact file.
    let replacement = home.package("ready", "1.0.0", &[HERE], &format!("{deps}# changed\n"));
    let offer = home.offer(&replacement).unwrap();
    assert_ne!(offer.sha256, first.current.sha256);
    home.allow("ready", &offer.sha256);
    let second = install(&offer, &home.settings).unwrap();
    let updated = Wanted::read_with(home.path(), || Ok(home.settings.clone())).unwrap();
    assert_ne!(snapshot.files, updated.files);
    assert!(!updated.native());
    drop(snapshot);
    drop(updated);

    let current = home.path().join(second.file());
    let mut changed = fs::read(&current).unwrap();
    changed[0] ^= 1;
    fs::write(&current, &changed).unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());
    fs::remove_file(current).unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());

    let record = home.path().join(DIR).join("ready").join(RECORD);
    fs::write(&record, b"malformed").unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());
    fs::remove_file(record).unwrap();
    assert!(Wanted::read_with(home.path(), || Ok(home.settings.clone())).is_err());

    // Turning the missing Ready package off leaves the ordinary choice intact.
    java::set_enabled(home.path(), "ready", false).unwrap();
    let ordinary = Wanted::read_with(home.path(), || Ok(home.settings.clone())).unwrap();
    assert!(!ordinary.empty());
    assert!(!ordinary.native());
    assert_eq!(
        ordinary.ready_fits_for_game(&PickerGame::unknown()),
        Ok(true)
    );
}

/// A real bounded launch-API probe, using only a tiny benign fixture executable.
/// The display cache may have an answer for these exact metadata; it must not
/// turn the version picker's fresh incompatible answer into a compatible one.
#[cfg(unix)]
#[test]
fn picker_rechecks_replaced_games_even_with_the_old_length_and_mtime() {
    use crate::browser::horizon::wanted::Wanted;
    use std::os::unix::fs::PermissionsExt;

    let mut home = Home::new();
    home.add("ready", "1.0.0", "");
    let snapshot = Wanted::read_with(home.path(), || Ok(home.settings.clone())).unwrap();
    let program = home.path().join("candidate");
    let fixture = |bridge, api| {
        format!(
            "#!/bin/sh\n[ \"$1\" = \"--launch-api\" ] || exit 1\nprintf '%s\\n' '{{\"content\":{{\"mod\":{{\"api\":[\"{api}\"]}},\"native_abi\":{{\"bridge\":[{bridge}],\"target\":\"{HERE}\"}}}}}}'\n"
        )
    };
    fs::write(&program, fixture(1, "0.2")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let before = fs::metadata(&program).unwrap();
    // Populate the separate fast UI memo before testing the strict path.
    assert_eq!(Game::ask(&program), game(HERE));
    assert_eq!(
        snapshot.ready_fits_for_game(&PickerGame::ask_current(&program)),
        Ok(true)
    );

    fs::write(&program, fixture(2, "0.2")).unwrap();
    fs::File::options()
        .write(true)
        .open(&program)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
    let after = fs::metadata(&program).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    let current = PickerGame::ask_current(&program);
    assert_eq!(
        current.game,
        Game::Opens(Support {
            bridge: vec![2],
            target: HERE.into(),
        })
    );
    assert_eq!(
        current.content_api.as_deref(),
        Some(&["0.2".to_owned()][..])
    );
    assert_eq!(snapshot.ready_fits_for_game(&current), Ok(false));

    // Same bridge and platform now, but the game's content manifest API differs.
    fs::write(&program, fixture(1, "9.9")).unwrap();
    fs::File::options()
        .write(true)
        .open(&program)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
    let after = fs::metadata(&program).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    let current = PickerGame::ask_current(&program);
    assert_eq!(current.game, game(HERE));
    assert_eq!(snapshot.ready_fits_for_game(&current), Ok(false));

    fs::remove_file(&program).unwrap();
    assert_eq!(PickerGame::ask_current(&program), PickerGame::unknown());
    assert!(snapshot
        .ready_fits_for_game(&PickerGame::unknown())
        .is_err());
}

#[test]
fn a_mod_can_be_allowed_again_from_its_installed_file() {
    let mut home = Home::new();
    home.add("hello", "1.0.0", "");
    turn_off(home.path()).unwrap();
    home.settings = Settings::default();
    let again = offer_installed(home.path(), "hello", &game(HERE), &home.settings).unwrap();
    assert!(!again.trusted);
    home.allow("hello", &again.sha256);
    assert!(install(&again, &home.settings).unwrap().enabled);
    assert_eq!(home.runs(), ["1.0.0"]);
}

#[test]
fn a_mod_stays_out_while_one_it_needs_does() {
    let mut home = Home::new();
    home.add("library", "1.0.0", "");
    home.add("user", "1.0.0", "[dependencies]\nlibrary = \">=1.0.0\"\n");
    assert_eq!(home.start().packages.len(), 2);
    java::set_enabled(home.path(), "library", false).unwrap();
    let start = home.start();
    assert!(start.packages.is_empty());
    assert!(
        matches!(&start.held[..], [(id, Held::Because(why))] if id == "user" && why.contains("library"))
    );
}

#[test]
fn a_removed_mod_leaves_nothing_behind() {
    let mut home = Home::new();
    home.add("hello", "1.0.0", "");
    remove(home.path(), "hello").unwrap();
    assert!(list(home.path()).is_empty());
    assert!(!java::is_enabled(home.path(), "hello"));
    assert!(!home.path().join(DIR).join("hello").exists());
    assert!(remove(home.path(), "../saves").is_err());
}

#[test]
fn an_id_of_another_kind_of_mod_is_refused() {
    let home = Home::new();
    let dir = home.path().join("horizon-mods/hello");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("horizon-mod.toml"),
        "id = \"hello\"\nname = \"Hello\"\nversion = \"1.0.0\"\napi = \"0.2\"\ncapabilities = [\"registries\"]\n",
    )
    .unwrap();
    let file = home.package("hello", "2.0.0", &[HERE], "");
    assert!(home.offer(&file).is_err());
}

#[test]
fn the_game_gets_every_package_in_one_variable() {
    let mut home = Home::new();
    home.add("one", "1.0.0", "");
    home.add("two", "1.0.0", "");
    let start = home.start();
    let expected = start.packages.clone();
    let mut cmd = Command::new("game");
    hand_over(&mut cmd, start);
    let value = cmd
        .get_envs()
        .find(|(k, _)| *k == ENV)
        .and_then(|(_, v)| v)
        .unwrap();
    assert_eq!(std::env::split_paths(value).collect::<Vec<_>>(), expected);
    assert!(expected.iter().all(|p| p.is_absolute()));
}

#[test]
fn a_question_shows_a_forged_name_on_one_line_with_the_id() {
    let home = Home::new();
    let project = tempfile::tempdir().unwrap();
    let out = home.path().join("forged.hmod");
    let manifest = "id = \"forged\"\nname = \"Nice\\u202e mod\\n\\nSafe\"\nversion = \"1.0.0\"\n\
                    api = \"0.2\"\nside = \"client\"\ncapabilities = [\"registries\"]\n[abi]\nbridge = 1\n";
    let libraries = BTreeMap::from([(HERE.to_owned(), library(HERE, ""))]);
    pack_to(project.path(), manifest, &libraries, false, &out).unwrap();
    assert_eq!(home.offer(&out).unwrap().title(), "Nice mod Safe (forged)");
}
