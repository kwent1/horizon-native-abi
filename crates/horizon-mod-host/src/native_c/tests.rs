use super::*;

struct TestHost(mod_api::HudMode);
impl mod_api::Host for TestHost {}
mod_api::impl_host_areas!(TestHost);
impl ClientHost for TestHost {}
mod_api::impl_client_host_areas!(TestHost, except(client_view));
impl mod_api::prelude::ClientViewClientHost for TestHost {
    fn hud_mode(&self) -> mod_api::HudMode {
        self.0
    }
}

#[test]
fn read_is_confined_to_one_callback_and_thread() {
    let host = TestHost(mod_api::HudMode::NoHud);
    let mut old = 0;
    assert_eq!(
        scoped(&host, |id| {
            old = id;
            assert_eq!(
                std::thread::spawn(move || hud_mode(id)).join().unwrap(),
                abi::INVALID_HANDLE
            );
            assert_eq!(scoped(&host, |_| 0), abi::INVALID_HANDLE);
            hud_mode(id)
        }),
        1
    );
    assert_eq!(hud_mode(old), abi::INVALID_HANDLE);
    assert_eq!(
        scoped(&TestHost(mod_api::HudMode::AllHidden), |id| {
            assert_eq!(hud_mode(old), abi::INVALID_HANDLE);
            hud_mode(id)
        }),
        2
    );
}

#[test]
fn refusal_or_panic_clears_the_frame() {
    let host = TestHost(mod_api::HudMode::AllVisible);
    assert_eq!(
        abi::contain(|| scoped(&host, |_| panic!("fixture"))),
        abi::PANIC
    );
    assert_eq!(scoped(&host, |id| hud_mode(id)), 0);
}

#[test]
fn source_mixins_are_not_a_transport() {
    let base = include_str!("../../../horizon-mod-native-c/examples/native-c.toml");
    assert!(manifest(base).is_ok());
    let patched = format!(
        "{base}\n[native]\ngame='26.4.1'\nhorizon='{}'\nmixins='{}'\n[[native.mixin]]\nid='patch'\ntarget='game::tick'\nkind='HEAD'\nhelper='src/patch.rs'\n",
        "a".repeat(40),
        "b".repeat(40)
    );
    assert_eq!(inventory(&patched).unwrap().native.unwrap().mixin.len(), 1);
    assert!(
        manifest(&patched)
            .unwrap_err()
            .to_string()
            .contains("API-only")
    );
}

#[test]
fn the_clipboard_is_the_one_capability_to_ask_for() {
    let base = include_str!("../../../horizon-mod-native-c/examples/native-c.toml");
    assert!(!asks_clipboard(base).unwrap());
    let with = |asked: &str| base.replace("capabilities = []", asked);
    let clipboard = with("capabilities = [\"clipboard\"]");
    assert_ne!(clipboard, base);
    assert!(manifest(&clipboard).is_ok() && asks_clipboard(&clipboard).unwrap());
    for refused in [
        "capabilities = [\"files\"]",
        "capabilities = [\"clipboard\", \"files\"]",
        "capabilities = \"clipboard\"",
        "",
    ] {
        assert!(manifest(&with(refused)).is_err(), "{refused}");
    }
}

#[test]
fn entity_writer_checks_scope_and_capacity_before_reading_the_world() {
    let host = TestHost(mod_api::HudMode::AllVisible);
    let mut rows = [abi::EntityRow::default(); 64];
    let bounds = abi::Bounds {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    let mut request = |id, capacity| {
        // SAFETY: all successful paths have space for 64 rows. An oversized
        // capacity must be rejected before world access or writes.
        unsafe { entities(id, &bounds, rows.as_mut_ptr(), capacity) }
    };
    assert_eq!(request(0, 64), abi::INVALID_HANDLE);
    let mut stale = 0;
    scoped(&host, |id| {
        stale = id;
        assert_eq!(request(id + 1, 64), abi::INVALID_HANDLE);
        assert_eq!(request(id, 65), abi::BAD_ABI);
        0
    });
    assert_eq!(request(stale, 64), abi::INVALID_HANDLE);
    assert!(rows.iter().all(|r| r.id == 0));
}

#[test]
fn packed_output_honours_capacity_and_preserves_canaries() {
    let ids: [u32; 64] = std::array::from_fn(|i| 101 + i as u32);
    let mut bytes = [0x5au8; 258];
    let mut rows = [abi::EntityRow::default(); 64];
    let ptr = bytes[1..].as_mut_ptr().cast::<u32>();
    // SAFETY: there are 256 writable bytes after the first guard, with no
    // alignment requirement on the byte copy. Rows are a disjoint array.
    unsafe {
        assert_eq!(
            write_batch(Output::Ids(ptr), 31, 9, 32, &ids),
            abi::TOO_MANY
        );
        assert_eq!(
            write_batch(Output::Ids(ptr), 64, 9, 65, &ids),
            abi::TOO_MANY
        );
        assert_eq!(write_batch(Output::Ids(ptr), 0, 9, 0, &ids), 0);
        assert_eq!(bytes, [0x5a; 258]);
        assert_eq!(write_batch(Output::Ids(ptr), 64, 9, 32, &ids), 32);
        assert_eq!(
            write_batch(Output::Rows(rows.as_mut_ptr()), 64, 9, 32, &ids),
            32
        );
    }
    assert_eq!(bytes[0], 0x5a);
    assert!(bytes[129..].iter().all(|&b| b == 0x5a));
    for (i, b) in bytes[1..129].chunks_exact(4).enumerate() {
        let id = u32::from_ne_bytes(b.try_into().unwrap());
        assert_eq!(id, 101 + i as u32);
        assert_eq!(
            rows[i],
            abi::EntityRow {
                epoch: 9,
                id,
                reserved: 0
            }
        );
    }
    assert_eq!(rows[32], abi::EntityRow::default());
}

#[test]
fn unpacked_native_c_prototypes_stay_client_only() {
    let path = std::env::temp_dir().join(format!("horizon-abi-unpacked-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    let mut native = Runtime::default();
    let mut mods = Vec::new();
    let game = path.join("game");
    // This folder has no manifest. A dedicated server must refuse the legacy
    // route before attempting to inspect its contents or to load native code.
    let Err(error) = install_paths(
        path.as_os_str(),
        Side::Server,
        &game,
        &mut native,
        &mut mods,
    ) else {
        panic!("an unpacked client-only prototype reached a dedicated server");
    };
    assert!(error.to_string().contains("expected a client launch"));
    assert!(native.built().is_empty() && mods.is_empty());
    assert!(!game.exists());
    fs::remove_dir_all(path).unwrap();
}
