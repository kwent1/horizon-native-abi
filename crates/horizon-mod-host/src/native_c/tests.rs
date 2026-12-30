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
    let base = include_str!("../../../horizon-mod-native-c/examples/horizon-mod.toml");
    assert!(manifest(base).is_ok());
    let patched = format!(
        "{base}\n[native]\ngame='26.4.1'\nhorizon='{}'\nmixins='{}'\n[[native.mixin]]\nid='patch'\ntarget='game::tick'\nkind='HEAD'\nhelper='src/patch.rs'\n",
        "a".repeat(40),
        "b".repeat(40)
    );
    assert!(crate::loading::patches_game(
        &Manifest::parse(&patched).unwrap()
    ));
    assert!(
        manifest(&patched)
            .unwrap_err()
            .to_string()
            .contains("API-only")
    );
}
