use super::*;
use crate::prebuilt::{Build, GROUP_RECORD_VERSION, Library, Role};

fn sha(c: char) -> String {
    c.to_string().repeat(64)
}

fn fixture() -> Group {
    let plan = GroupPlan {
        horizon: "1".repeat(40),
        target: "x86_64-unknown-linux-gnu".into(),
        rust: "1.101.0".into(),
        sdk_sha256: sha('a'),
        members: vec![
            GroupInput {
                id: "first".into(),
                version: "1.2.0".into(),
                source_sha256: sha('b'),
                retained_sha256: sha('c'),
                dependencies: vec![],
            },
            GroupInput {
                id: "second".into(),
                version: "2.0.0".into(),
                source_sha256: sha('d'),
                retained_sha256: sha('e'),
                dependencies: vec!["first".into()],
            },
        ],
    };
    let key = plan.key().unwrap();
    let identity =
        |id: &str, version: &str| format!("{} {id} {version} {}", plan.horizon, plan.rust);
    let support = Library {
        file: "libstd.so".into(),
        sha256: sha('f'),
        role: Role::Support,
        identity: String::new(),
    };
    let members = vec![
        GroupMember {
            id: "first".into(),
            link: sha('1'),
            links: BTreeMap::new(),
            library: Library {
                file: "libfirst.so".into(),
                sha256: sha('1'),
                role: Role::Mod,
                identity: identity("first", "1.2.0"),
            },
            support: vec![support.clone()],
            bodies: vec!["game::f".into()],
            lines: vec!["game::g".into()],
        },
        GroupMember {
            id: "second".into(),
            link: sha('3'),
            links: BTreeMap::from([("first".into(), sha('1'))]),
            library: Library {
                file: "libsecond.so".into(),
                sha256: sha('3'),
                role: Role::Mod,
                identity: identity("second", "2.0.0"),
            },
            support: vec![support],
            bodies: vec!["game::f".into(), "game::g".into()],
            lines: vec!["game::h".into()],
        },
    ];
    let patch_id = format!("horizon_patch_group_{key}");
    let patch = Library {
        file: format!("lib{patch_id}.so"),
        sha256: sha('4'),
        role: Role::Patch,
        identity: identity(&patch_id, "0"),
    };
    Group::new(plan, members, patch).unwrap()
}

fn build(group: &Group, id: &str) -> Build {
    let (input, member) = group.member(id).unwrap();
    let mut libraries = vec![member.library.clone()];
    libraries.extend(member.support.iter().cloned());
    let (patches, lines) = if id == group.owner {
        libraries.push(group.patch.clone());
        group.changes()
    } else {
        (Vec::new(), Vec::new())
    };
    Build {
        version: GROUP_RECORD_VERSION,
        id: id.into(),
        mod_version: input.version.clone(),
        horizon: group.plan.horizon.clone(),
        target: group.plan.target.clone(),
        rust: group.plan.rust.clone(),
        sdk_sha256: group.plan.sdk_sha256.clone(),
        source_sha256: input.source_sha256.clone(),
        libraries,
        patches,
        lines,
        link: member.link.clone(),
        links: member.links.clone(),
        group: Some(group.clone()),
        server: None,
    }
}

fn parse(build: &Build) -> Result<Build, String> {
    Build::parse(
        &serde_json::to_vec(build).unwrap(),
        &build.horizon,
        &build.target,
    )
}

#[test]
fn only_owner_records_full_union_and_patch() {
    let group = fixture();
    assert_eq!(
        group.changes(),
        (
            vec!["game::f".into(), "game::g".into()],
            vec!["game::h".into()]
        )
    );
    assert_eq!(group.owner, "first");
    for id in ["first", "second"] {
        let built = build(&group, id);
        assert_eq!(parse(&built).unwrap(), built);
        assert_eq!(built.library(Role::Patch).is_some(), id == "first");
    }
    let mut second = build(&group, "second");
    second.libraries.push(group.patch.clone());
    second.patches = group.changes().0;
    second.lines = group.changes().1;
    assert!(parse(&second).unwrap_err().contains("ownership"));
}

#[test]
fn standalone_and_group_versions_fail_closed() {
    let group = fixture();
    let mut first = build(&group, "first");
    first.version = RECORD_VERSION;
    assert!(parse(&first).unwrap_err().contains("standalone"));
    first.version = GROUP_RECORD_VERSION;
    first.group = None;
    assert!(parse(&first).unwrap_err().contains("missing"));
    first.version = RECORD_VERSION;
    assert!(parse(&first).is_ok());
}

#[test]
fn refuses_changed_member_or_output_commitments() {
    let group = fixture();
    let mut first = build(&group, "first");
    first.sdk_sha256 = sha('8');
    assert!(parse(&first).unwrap_err().contains("differs"));
    let mut first = build(&group, "first");
    first.libraries[0].sha256 = sha('8');
    assert!(parse(&first).unwrap_err().contains("ownership"));
    let mut changed = group.clone();
    changed.members[1].library.sha256 = sha('8');
    assert!(changed.validate().unwrap_err().contains("member identity"));
    changed.members[1].link = sha('8');
    assert!(changed.validate().unwrap_err().contains("commitment"));
    let mut changed = group.clone();
    changed.plan.members[0].retained_sha256 = sha('8');
    assert!(changed.validate().unwrap_err().contains("plan"));
}

#[test]
fn rejects_disordered_duplicate_and_mismatched_dependency_identities() {
    let group = fixture();
    let mut p = group.plan.clone();
    p.members.swap(0, 1);
    assert!(p.key().is_err());
    let mut p = group.plan.clone();
    p.members[1].id = "first".into();
    assert!(p.key().is_err());
    let mut members = group.members.clone();
    members[1].links.insert("first".into(), sha('8'));
    assert!(Group::new(group.plan.clone(), members, group.patch.clone()).is_err());
}

#[test]
fn rejects_conflicting_support_or_missing_real_body() {
    let group = fixture();
    let mut members = group.members.clone();
    members[1].support[0].sha256 = sha('8');
    assert!(
        Group::new(group.plan.clone(), members, group.patch.clone())
            .unwrap_err()
            .contains("conflicting")
    );
    let mut members = group.members.clone();
    members[0].support[0].role = Role::Mod;
    assert!(Group::new(group.plan.clone(), members, group.patch.clone()).is_err());
    let mut members = group.members.clone();
    for member in &mut members {
        member.bodies.clear();
    }
    assert!(
        Group::new(group.plan.clone(), members, group.patch.clone())
            .unwrap_err()
            .contains("no compiled body")
    );
}

#[test]
fn client_group_records_cannot_occupy_a_server_slot_or_carry_a_server_binding() {
    use crate::prebuilt::{SERVER_RECORD_VERSION, ServerBinding, Side, slot};
    let mut first = build(&fixture(), "first");
    // The optional v3 binding is absent from version 2's serialized bytes.
    assert!(
        serde_json::to_value(&first)
            .unwrap()
            .get("server")
            .is_none()
    );
    let server_slot = slot(&first.target, Side::Server);
    assert!(
        Build::parse(
            &serde_json::to_vec(&first).unwrap(),
            &first.horizon,
            &server_slot
        )
        .unwrap_err()
        .contains("another SDK side")
    );
    first.server = Some(ServerBinding {
        rustc: format!(
            "rustc {}\nhost: {}\nrelease: {}",
            first.rust, first.target, first.rust
        ),
        profile: "release".into(),
        retained_sha256: sha('9'),
    });
    assert!(
        parse(&first)
            .unwrap_err()
            .contains("dedicated-server group")
    );
    first.version = SERVER_RECORD_VERSION;
    assert!(
        Build::parse(
            &serde_json::to_vec(&first).unwrap(),
            &first.horizon,
            &server_slot
        )
        .unwrap_err()
        .contains("dedicated-server group")
    );
}
