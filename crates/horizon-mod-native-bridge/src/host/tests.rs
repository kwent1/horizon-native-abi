use super::*;

unsafe extern "C" fn refuse(_: u64, _: Option<Serve>, _: u32, _: Bytes, _: *mut Bytes) -> i32 {
    REFUSED
}

#[test]
fn validates_header_before_invoking() {
    let good = Descriptor::new(17, Some(refuse));
    assert!(validate(good, 17).is_ok());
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
        assert!(validate(bad, 17).is_err());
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
    let guest = vec![
        ("a".into(), 1, false),
        ("b".into(), 2, false),
        ("Hooks::subscribed".into(), 3, true),
    ];
    assert_eq!(link(game.clone(), guest.clone()).unwrap().imports, [2, 1]);
    for wrong in [
        ("a".into(), 2, false),
        ("missing".into(), 1, false),
        ("a".into(), 1, true),
        guest[1].clone(),
    ] {
        let mut broken = guest.clone();
        broken[0] = wrong;
        assert!(link(game.clone(), broken).is_err());
    }
    assert!(link(game, vec![]).is_err());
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
    let mut call = Call {
        local: &mut local,
        args: Writer::default(),
        reply: Writer::default(),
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
    let linked = link(catalog.clone(), guest).unwrap();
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
