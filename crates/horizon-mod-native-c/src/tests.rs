use super::*;

fn record() -> Record {
    Record {
        target: TARGET.into(),
        sha256: String::new(),
        major: MAJOR,
        minor: MINOR,
        core: CORE,
        hook: HOOK,
        call: CALL,
    }
}

struct Check;
impl Hooks for Check {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        assert_eq!(host.hud_mode(), HudMode::NoHud);
    }
}
export!(Check, b"fixture");

fn descriptor() -> Descriptor {
    let mut out = Descriptor::default();
    // SAFETY: storage is valid even for the short-capacity probe.
    unsafe {
        let bytes = size_of::<Descriptor>() as u32;
        assert_eq!(horizon_native_c_v1(&mut out, bytes - 1), BAD_ABI);
        assert_eq!(horizon_native_c_v1(&mut out, bytes), 0);
    }
    out
}

#[test]
fn reject_changed_requirements_before_registration() {
    let manifest = manifest_id(b"fixture");
    let check = |mutate: fn(&mut Descriptor), why| {
        let mut d = descriptor();
        mutate(&mut d);
        assert_eq!(d.validate(&record(), manifest).unwrap_err(), why);
    };
    check(|d| d.header.size -= 1, "descriptor size");
    check(|d| d.header.major += 1, "unsupported ABI version");
    check(|d| d.header.minor += 1, "unsupported ABI version");
    check(|d| d.header.core ^= 1, "core fingerprint");
    check(|d| d.header.target ^= 1, "descriptor target");
    check(|d| d.hook.id ^= 1, "descriptor Hooks::client_setup");
    check(|d| d.hook.signature ^= 1, "descriptor Hooks::client_setup");
    check(|d| d.call.id ^= 1, "descriptor ClientHost::hud_mode");
    check(|d| d.call.signature ^= 1, "descriptor ClientHost::hud_mode");
    check(|d| d.callback = None, "missing client_setup callback");
    check(|d| d.manifest ^= 1, "descriptor/record mismatch");
}

#[test]
fn ignores_an_appended_call_but_checks_the_required_prefix() {
    #[repr(C)]
    struct Extended {
        host: Host,
        unrelated: Read,
    }
    extern "C" fn no_hud(_: u64) -> i32 {
        1
    }
    extern "C" fn other(_: u64) -> i32 {
        42
    }
    let mut host = Extended {
        host: Host {
            header: Header::for_type::<Extended>(),
            call: CALL,
            read: Some(no_hud),
        },
        unrelated: other,
    };
    host.host.header.minor += 1;
    let cb = descriptor()
        .validate(&record(), manifest_id(b"fixture"))
        .unwrap();
    let bytes = size_of::<Extended>() as u32;
    // SAFETY: every invocation has a complete allocation and valid function pointers.
    unsafe {
        assert_eq!(cb(&host.host, bytes, 1), 0);
        assert_eq!(cb(&host.host, 0, 1), BAD_ABI);
        host.host.header.size = 4;
        assert_eq!(cb(&host.host, bytes, 1), BAD_ABI);
        host.host.header.size = bytes;
        host.host.call.signature ^= 1;
        assert_eq!(cb(&host.host, bytes, 1), BAD_ABI);
        host.host.call = CALL;
        host.host.read = Some(other);
        assert_eq!(cb(&host.host, bytes, 1), PANIC);
    }
}

struct Frame;
impl Hooks for Frame {
    fn render_frame(&self, host: &dyn ClientHost, event: &mut RenderFrameEvent) -> Flow {
        assert!(!event.cancelled);
        match host.hud_mode() {
            HudMode::NoHud => return Flow::Cancel,
            HudMode::AllHidden => event.cancelled = true,
            HudMode::AllVisible => {}
        }
        Flow::Continue
    }
}

#[test]
fn frame_requires_its_own_record_and_descriptor() {
    let manifest = manifest_id(b"fixture");
    let mut frame = record();
    frame.hook = FRAME_HOOK;
    let mut d = descriptor();
    assert_eq!(
        d.validate(&frame, manifest).unwrap_err(),
        "descriptor Hooks::render_frame"
    );
    d.hook = FRAME_HOOK;
    assert!(d.validate(&frame, manifest).is_ok());
    assert!(d.validate(&record(), manifest).is_err());
    d.callback = None;
    assert_eq!(
        d.validate(&frame, manifest).unwrap_err(),
        "missing render_frame callback"
    );
    frame.hook.signature ^= 1;
    assert_eq!(frame.check().unwrap_err(), "Hooks::render_frame contract");
}

#[test]
fn frame_maps_flow_and_event_cancellation_without_crossing_rust_layouts() {
    extern "C" fn hud(handle: u64) -> i32 {
        handle as i32 - 1
    }
    let host = Host {
        header: Header::for_type::<Host>(),
        call: CALL,
        read: Some(hud),
    };
    let invoke = |handle, item| {
        // SAFETY: host and callback are valid for this synchronous invocation.
        unsafe { dispatch(&host, size_of::<Host>() as u32, handle, &Frame, item) }
    };
    assert_eq!(invoke(1, FRAME_HOOK), 0);
    assert_eq!(invoke(2, FRAME_HOOK), 1);
    assert_eq!(invoke(3, FRAME_HOOK), 1);
    let mut unknown = FRAME_HOOK;
    unknown.id ^= 1;
    assert_eq!(invoke(1, unknown), BAD_ABI);
}

#[test]
fn owned_batches_are_independent_and_counts_are_checked() {
    unsafe extern "C" fn reply(id: u64, _: *const Bounds, out: *mut EntityRow, _: u32) -> i32 {
        if id > 64 {
            return id as i32;
        }
        for i in 0..id {
            // SAFETY: the test client provides 64 writable rows.
            unsafe {
                out.add(i as usize).write(EntityRow {
                    epoch: 1,
                    id: 100 + i as u32,
                    reserved: 0,
                });
            }
        }
        id as i32
    }
    let query = |n| {
        Client {
            read: None,
            entities: Some(reply),
            ids: None,
            handle: n,
        }
        .overworld_entities_in([0.; 3], [1.; 3])
    };
    let first = query(64).unwrap();
    assert!(query(0).unwrap().rows().is_empty());
    assert!(query(65).is_none());
    assert!(query(TOO_MANY as u64).is_none());
    assert_eq!(first.rows().len(), 64);
    assert_eq!(first.rows()[63].id, 163);
}

#[test]
fn entity_contract_rejects_wrong_hook_signature_and_missing_table_suffix() {
    let mut r = record();
    r.call = ENTITY_CALL;
    assert!(r.check().is_err());
    r.hook = FRAME_HOOK;
    assert!(r.check().is_ok());
    let mut d = descriptor();
    d.hook = FRAME_HOOK;
    assert_eq!(
        d.validate(&r, manifest_id(b"fixture")).unwrap_err(),
        "descriptor LevelRef::entities_in"
    );
    r.call.signature ^= 1;
    assert!(r.check().is_err());
    let table = EntityHost {
        base: Host {
            header: Header::for_type::<EntityHost>(),
            call: ENTITY_CALL,
            read: None,
        },
        query: None,
    };
    for size in [size_of::<Host>(), size_of::<EntityHost>()] {
        // SAFETY: pointer originates from a complete table even in the truncated test.
        let ptr = std::ptr::from_ref(&table).cast();
        assert_eq!(
            unsafe { dispatch(ptr, size as u32, 1, &Frame, FRAME_HOOK) },
            BAD_ABI
        );
    }
}
