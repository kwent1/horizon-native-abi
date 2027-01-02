use super::*;
use mod_api::Host;

unsafe extern "C" fn refuse(_: u64, _: Option<Serve>, _: u32, _: Bytes, _: *mut Bytes) -> i32 {
    REFUSED
}

#[test]
fn validates_header_before_invoking() {
    let good = Descriptor::new(17, Some(refuse));
    assert!(link::accept(&good, 17).is_ok());
    for bad in [
        Descriptor { size: 0, ..good },
        Descriptor { version: 0, ..good },
        Descriptor {
            reserved: 1,
            ..good
        },
        Descriptor {
            target: good.target ^ 1,
            ..good
        },
        Descriptor {
            core: good.core ^ 1,
            ..good
        },
        Descriptor {
            revision: good.revision + 1,
            ..good
        },
        Descriptor {
            manifest: 16,
            ..good
        },
        Descriptor {
            invoke: None,
            ..good
        },
    ] {
        assert!(link::accept(&bad, 17).is_err());
    }
}

#[test]
fn generated_descriptor_names_only_its_own_c_abi_platform() {
    let descriptor = Descriptor::new(17, Some(refuse));
    assert_eq!(descriptor.target, wire::layout_name(PACKAGE_TARGET));
    for foreign in [
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        if foreign != PACKAGE_TARGET {
            let wrong = Descriptor {
                target: wire::layout_name(foreign),
                ..descriptor
            };
            assert!(link::accept(&wrong, 17).is_err(), "accepted {foreign}");
        }
    }
}

#[test]
fn additive_and_reordered_imports_keep_guest_ordinals() {
    let game = vec![
        ("extra", 0, false),
        ("b", 2, false),
        ("Hooks::subscribed", 3, true),
        ("a", 1, false),
    ];
    let game = link::Game::new(game, &[], &[], &[]);
    let guest = vec![
        ("a".into(), 1, false),
        ("b".into(), 2, false),
        ("Hooks::subscribed".into(), 3, true),
    ];
    assert_eq!(game.link(guest.clone(), true).unwrap().imports, [2, 1]);
    let mut twice = guest.clone();
    twice[0] = guest[1].clone();
    assert!(game.link(twice, true).is_err());
    assert!(game.link(vec![], true).is_err());
}

#[test]
fn refuses_bad_lifetimes_and_contains_panics() {
    let mut out = Bytes::default();
    let invalid = Bytes {
        data: std::ptr::null(),
        len: 5,
    };
    let oversized = Bytes {
        data: std::ptr::dangling(),
        len: MAX_BYTES as u32 + 1,
    };
    // SAFETY: these inputs must be refused before reading any memory.
    unsafe {
        assert!(invalid.read().is_err());
        assert!(oversized.read().is_err());
        assert_eq!(serve(7, 0, Bytes::default(), &mut out), BAD_CALL);
    }
    let mut local = Local::default();
    let mut buffers = Buffers {
        args: Writer::new(),
        reply: Writer::new(),
    };
    let mut call = Call {
        local: &mut local,
        buffers: &mut buffers,
    };
    ACTIVE.set(Some((17, &mut call)));
    // SAFETY: a mismatched token and a different thread cannot enter this frame.
    unsafe {
        assert_eq!(serve(18, 0, Bytes::default(), &mut out), BAD_CALL);
        assert_eq!(
            thread::spawn(|| serve(17, 0, Bytes::default(), &mut Bytes::default()))
                .join()
                .unwrap(),
            BAD_CALL
        );
    }
    ACTIVE.set(None);
    assert_eq!(contain(|| panic!("fixture")), PANIC);
}

#[test]
fn catalog_agrees_with_generated_ordinals_and_coverage() {
    let catalog = mod_api::native_call_layouts();
    let guest = catalog
        .iter()
        .map(|(name, hash, export)| (name.to_string(), *hash, *export))
        .collect();
    let accepted = link::accept(&Descriptor::new(17, Some(refuse)), 17).unwrap();
    let linked = accepted.game.link(guest, false).unwrap();
    let mut rows = HashMap::new();
    for row in inventory().lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 3);
        assert!(
            rows.insert(fields[0], fields[1]).is_none(),
            "duplicate {row}"
        );
    }
    for (ordinal, (name, _, _)) in catalog.iter().filter(|(_, _, export)| !*export).enumerate() {
        let (owner, method) = name.split_once("::").unwrap();
        if let Some(expected) = boundary::import_id(owner, method) {
            assert_eq!(linked.imports[ordinal], expected, "{name}");
        }
    }
    for key in [
        "Hooks::client_setup",
        "Hooks::render_frame",
        "ClientHost::client_entity_batch",
        "Host::level",
    ] {
        assert_eq!(rows[key], "generated");
    }
    // Every method of the API crosses, or is the guest's own view of its frame.
    for (method, status) in &rows {
        assert!(
            matches!(*status, "generated" | "local"),
            "{method}: {status}"
        );
    }
    for method in [
        "ClientHost::clipboard_text",
        "ClientHost::set_clipboard_text",
    ] {
        assert!(inventory().contains(&format!(
            "{method}\tgenerated\ttyped call, needs capability clipboard\n"
        )));
    }
}

#[test]
fn arrays_read_as_the_published_codec_reads_them() {
    let position = [1.5f64, -2.0, f64::MIN];
    let mut sent = Writer::new();
    sent.put(&position);
    let bytes = sent.bytes();
    assert_eq!(take_array(&mut Reader::new(bytes)), Ok(position));
    for end in 0..bytes.len() {
        assert_eq!(
            take_array::<f64, 3>(&mut Reader::new(&bytes[..end])),
            Err(WireError::Eof)
        );
    }
    for bytes in [[1, 0, 1], [0, 2, 3]] {
        assert_eq!(
            take_array(&mut Reader::new(&bytes)),
            Reader::decode::<[bool; 3]>(&bytes)
        );
    }
}

#[test]
fn a_frame_lends_what_was_last_set_and_only_as_its_own_kind() {
    struct W;
    impl Host for W {}
    mod_api::impl_host_areas!(W);
    impl mod_api::ClientHost for W {}
    mod_api::impl_client_host_areas!(W);
    let mut w = W;
    let mut frame = Frame::default();
    // SAFETY: `w` outlives every use of the frame.
    unsafe {
        assert!(frame.client_host().is_err() && frame.server_host().is_err());
        frame.set_client_host(&w);
        assert!(frame.client_host().is_ok() && frame.host().is_ok());
        assert!(frame.client_host_mut().is_err(), "lent to read only");
        // More times than the frame has places of its own.
        for _ in 0..5 {
            frame.set_client_host_mut(&mut w);
        }
        assert!(frame.client_host_mut().is_ok());
        assert!(frame.server_host().is_err());
        frame.set_client_host(&w);
        assert!(frame.client_host_mut().is_err() && frame.client_host().is_ok());
    }
}

#[test]
fn no_two_calls_of_any_thread_have_one_token() {
    let taken = || {
        (0..70_000)
            .map(|_| next_token().unwrap())
            .collect::<Vec<_>>()
    };
    let mut all = thread::scope(|s| {
        let threads = [s.spawn(taken), s.spawn(taken)];
        threads.map(|t| t.join().unwrap()).concat()
    });
    all.sort_unstable();
    assert!(all[0] != 0 && all.windows(2).all(|pair| pair[0] != pair[1]));
}

#[test]
fn packed_batches_are_identical_to_the_published_codec() {
    for batch in [
        None,
        Some((0, [0; 64])),
        Some((32, std::array::from_fn(|i| u32::MAX - i as u32))),
    ] {
        let mut packed = Writer::new();
        put_ids(&mut packed, batch);
        let mut published = Writer::new();
        published.put_owned(batch);
        assert_eq!(packed.bytes(), published.bytes());
        assert_eq!(
            Reader::decode::<Option<(u32, [u32; 64])>>(packed.bytes()),
            Ok(batch)
        );
    }
}

/// A module of `invoke` alone, linked to nothing.
fn bare(key: usize, invoke: Invoke) -> Module {
    Module {
        inner: Arc::new(Instance {
            key,
            id: "bare".into(),
            invoke,
            revision: wire::REVISION,
            linked: OnceLock::new(),
            packet_filters: OnceLock::new(),
            left_out: Mutex::default(),
            stopped: AtomicBool::new(false),
            clipboard: AtomicBool::new(false),
            clipboard_refused: AtomicBool::new(false),
            slots: Mutex::default(),
            releases: Releases::default(),
        }),
        subscribed: &[],
        listeners: &[],
    }
}

#[test]
fn a_panic_while_the_game_writes_a_call_leaves_later_calls_whole() {
    unsafe extern "C" fn accept(_: u64, _: Option<Serve>, _: u32, _: Bytes, _: *mut Bytes) -> i32 {
        0
    }
    let module = bare(1 << 21, accept);
    let write = |args: fn(&mut Writer)| {
        module.call(
            CallClass::Hook,
            Frame::default(),
            1,
            None,
            |w| w.nested(args),
            |_| Ok(()),
        )
    };
    for _ in 0..=wire::MAX_DEPTH {
        let written = catch_unwind(AssertUnwindSafe(|| write(|_| panic!("fixture"))));
        assert!(written.is_err());
    }
    assert_eq!(write(|w| w.put(&1u8)), Some(()));
    assert!(!module.is_stopped());
}

/// Bytes that are no call's arguments: noise, small numbers, and tags and lengths at their limits.
fn noise(state: &mut u64) -> Vec<u8> {
    let mut next = || {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    };
    let (len, kind) = (next() as usize % 120, next() % 3);
    let mut bytes = Vec::new();
    while bytes.len() < len {
        let value = (next() >> 9) as u32;
        match (kind, next() % 4) {
            (0, _) => bytes.push(value as u8),
            (1, 0) => bytes.extend(u32::MAX.to_le_bytes()),
            (1, 1) => bytes.push(value as u8 % 3),
            _ => bytes.extend((value % 6).to_le_bytes()),
        }
    }
    bytes
}

#[test]
fn broken_arguments_are_refused_by_every_call_without_a_panic() {
    mod_api::__private::initialize().unwrap();
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let calls = mod_api::native_call_layouts();
    let mut state = 0x1234_5678_9abc_def1;
    let mut read = 0;
    for (id, (name, ..)) in calls.iter().filter(|(.., export)| !export).enumerate() {
        for _ in 0..60 {
            let bytes = noise(&mut state);
            let mut cx = Cx::default();
            // The call has no game behind it: arguments that can be read end at its absence.
            let frame = Frame::default();
            cx.frames.push(&raw const frame);
            let cx = std::ptr::addr_of_mut!(cx);
            let status = contain(|| {
                // SAFETY: the context outlives both, and its frame lends nothing.
                unsafe {
                    let _resources = boundary::resource_scope(cx, true);
                    boundary::serve(id as u32, cx, &bytes, &mut Writer::new())
                }
                .map_err(|error| {
                    read += u32::from(matches!(error, boundary::ServeError::Missing(_)));
                    REFUSED
                })
            });
            assert_ne!(status, PANIC, "{name}: {bytes:?}");
        }
    }
    assert!(read > 1000, "only {read} inputs were read to their end");
}
