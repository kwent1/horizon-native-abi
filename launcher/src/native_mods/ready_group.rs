//! Admission of a complete author-combined exact-ready group. The caller's candidates
//! are in the current resolver's order; their builds have already been checked against
//! the actual package files. Never infer the selected dependency set or retained files
//! from the offered group commitment itself.
use horizon_platform::mod_package::prebuilt::{
    Build, Group, RECORD_VERSION, SERVER_RECORD_VERSION,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Candidate<'a> {
    pub id: &'a str,
    pub build: Option<&'a Build>,
    pub source: bool,
    pub links: &'a [String],
    pub retained_sha256: Option<&'a str>,
    /// The package requires a group even when this exact build has already been refused
    /// or filtered (for example after the actual SDK's digest is known).
    pub group_required: bool,
    /// Refused variant's structurally checked roster, for isolation only.
    pub group_members: &'a [String],
    pub unusable_reason: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refused {
    /// All affected, present group packages, in the current resolver's order.
    pub ids: Vec<String>,
    pub why: String,
}

fn record<'a>(candidate: &Candidate<'a>) -> Option<&'a Group> {
    candidate.build.and_then(|build| build.group.as_ref())
}

fn grouped(candidate: &Candidate<'_>) -> bool {
    candidate.group_required
        || candidate.build.is_some_and(|build| {
            build.group.is_some()
                || ![RECORD_VERSION, SERVER_RECORD_VERSION].contains(&build.version)
                || (build.version == SERVER_RECORD_VERSION && build.validate_server().is_err())
        })
}

/// Expand a failure of one group member, even if its selected image was filtered. A
/// replacement standalone v1 package is not part of the combined image and must not
/// be removed just because another package's metadata claims its ID. Distinct,
/// inconsistent groups sharing an affected actual group member refuse together.
/// Ordinary dependency and patch-clash policy still decides which ID failed.
pub(super) fn affected_group(inputs: &[Candidate<'_>], id: &str) -> Vec<String> {
    if !inputs.iter().any(|input| input.id == id && grouped(input)) {
        return vec![id.to_owned()];
    }
    let mut affected = BTreeSet::from([id]);
    loop {
        let before = affected.len();
        for input in inputs {
            if !grouped(input) {
                continue;
            }
            let members: Vec<&str> = match record(input) {
                Some(group) => group
                    .plan
                    .members
                    .iter()
                    .map(|member| member.id.as_str())
                    .collect(),
                None => input.group_members.iter().map(String::as_str).collect(),
            };
            if affected.contains(input.id) || members.iter().any(|member| affected.contains(member))
            {
                affected.insert(input.id);
                for other in inputs {
                    if grouped(other) && members.contains(&other.id) {
                        affected.insert(other.id);
                    }
                }
            }
        }
        if affected.len() == before {
            break;
        }
    }
    // `remove` also deduplicates unexpected duplicate resolver entries.
    inputs
        .iter()
        .filter(|input| affected.remove(input.id))
        .map(|input| input.id.to_owned())
        .collect()
}

fn refuse(inputs: &[Candidate<'_>], id: &str, why: String) -> Refused {
    Refused {
        ids: affected_group(inputs, id),
        why: format!(
            "Author-combined group containing {id}: {why}. Install the complete matching ready-made group"
        ),
    }
}

/// Check every actual group before ordinary/strict ready selection. An independent
/// source-bearing optional dependency change refuses a group instead of compiling
/// some members; a source-less image can retain its existing dependency linkage,
/// just as an ordinary ready-made image does. The checked owner's patch represents
/// the full body/line union to the existing outsider-clash policy, so this function
/// does not change ordinary v1 precedence or treat unknown compiled bodies as safe.
pub(super) fn validate(
    inputs: &[Candidate<'_>],
    key: impl Fn(&str) -> String,
) -> Result<(), Refused> {
    if !inputs.iter().any(grouped) {
        return Ok(());
    }
    let mut selected = BTreeMap::new();
    for input in inputs {
        if selected.insert(input.id, input).is_some() {
            return Err(refuse(
                inputs,
                input.id,
                format!("duplicate selected member {}", input.id),
            ));
        }
    }
    let mut complete = BTreeMap::new();
    for input in inputs.iter().filter(|input| grouped(input)) {
        let failure = |why| refuse(inputs, input.id, why);
        let build = input.build.ok_or_else(|| {
            failure(match input.unusable_reason {
                Some(why) => format!(
                    "{} has no checked ready-made group image for this build: {why}",
                    input.id
                ),
                None => format!(
                    "{} has no checked ready-made group image for this build",
                    input.id
                ),
            })
        })?;
        let group = build.group.as_ref().ok_or_else(|| {
            failure(format!(
                "{} has no matching author-combined group record",
                input.id
            ))
        })?;
        if build.id != input.id {
            return Err(failure(format!(
                "{} has another mod's ready image",
                input.id
            )));
        }
        if group.member(input.id).is_none() {
            return Err(failure(format!(
                "{} is not a member named by its group record",
                input.id
            )));
        }
        // When a group has already been verified, all actual member records (including
        // the owner's complete union) were compared. A distinct group with a coinciding
        // commitment must not bypass that comparison.
        if let Some(verified) = complete.get(group.commitment.as_str()) {
            if *verified == group {
                continue;
            }
            return Err(failure(format!(
                "{} has a conflicting group commitment",
                input.id
            )));
        }
        group.validate().map_err(failure)?;
        let expected: Vec<_> = group
            .plan
            .members
            .iter()
            .map(|member| member.id.as_str())
            .collect();
        let expected_ids: BTreeSet<_> = expected.iter().copied().collect();
        for id in &expected {
            if !selected.contains_key(id) {
                return Err(failure(format!("missing or disabled group member {id}")));
            }
        }
        let order: Vec<_> = inputs
            .iter()
            .filter(|candidate| expected_ids.contains(candidate.id))
            .map(|candidate| candidate.id)
            .collect();
        if order != expected {
            return Err(failure(
                "the selected members have another resolver load order".into(),
            ));
        }
        // The compiler attributes canonical keys, including the resolved owner of a
        // published loop. Refuse aliases here rather than relying on a record's raw
        // sorted strings to prove non-overlap later.
        for member in &group.members {
            for function in member.bodies.iter().chain(&member.lines) {
                if key(function) != function.as_str() {
                    return Err(failure(format!(
                        "{} has a noncanonical function inventory: {function}",
                        member.id
                    )));
                }
            }
        }
        for id in &expected {
            let actual = selected.get(*id).expect("checked present member");
            let (planned, member) = group.member(id).expect("validated group member");
            let offered = actual.build.ok_or_else(|| {
                failure(format!(
                    "{id} has no checked ready-made group image for this build"
                ))
            })?;
            if offered.id != *id || offered.group.as_ref() != Some(group) {
                return Err(failure(format!(
                    "{id} has a different or missing author-combined group record"
                )));
            }
            // Exact game/target/Rust/SDK/source/link identity, each checked mod/support
            // row, and exactly one owner patch with the whole function union.
            offered
                .validate_group()
                .map_err(|why| failure(format!("{id}: {why}")))?;
            if actual.retained_sha256 != Some(planned.retained_sha256.as_str()) {
                return Err(failure(format!(
                    "{id}'s retained package files differ from the group"
                )));
            }
            let present: BTreeSet<_> = actual.links.iter().map(String::as_str).collect();
            if present.len() != actual.links.len()
                || present.contains(*id)
                || !present
                    .iter()
                    .all(|dependency| selected.contains_key(dependency))
            {
                return Err(failure(format!(
                    "{id} has an inconsistent current code dependency set"
                )));
            }
            for (dependency, linked) in &member.links {
                if !present.contains(dependency.as_str()) {
                    return Err(failure(format!(
                        "{id}'s linked dependency {dependency} is no longer selected"
                    )));
                }
                let current = selected
                    .get(dependency.as_str())
                    .and_then(|candidate| candidate.build);
                if current.is_none_or(|build| build.link != *linked) {
                    return Err(failure(format!(
                        "{id} was made with another build of {dependency}"
                    )));
                }
            }
            let added = actual.source.then(|| {
                present
                    .iter()
                    .find(|dependency| !member.links.contains_key(**dependency))
            });
            if let Some(dependency) = added.flatten() {
                return Err(failure(format!(
                    "{id} was not made with the now-selected code dependency {dependency}"
                )));
            }
        }
        complete.insert(group.commitment.as_str(), group);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_platform::mod_package::prebuilt::{
        GroupInput, GroupMember, GroupPlan, Library, Role, GROUP_RECORD_VERSION,
    };

    const GAME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const RUST: &str = "1.99.1";
    const TARGET: &str = "x86_64-unknown-linux-gnu";
    const VERSION: &str = "1.0.0";

    fn library(file: String, identity: String, role: Role, byte: &str) -> Library {
        Library {
            file,
            identity,
            role,
            sha256: byte.repeat(64),
        }
    }

    struct Fixture {
        group: Group,
        first: Build,
        second: Build,
        outsider: Build,
        first_retained: String,
        second_retained: String,
        first_links: Vec<String>,
        second_links: Vec<String>,
    }

    fn member_build(group: &Group, id: &str) -> Build {
        let (input, member) = group.member(id).unwrap();
        let owner = group.owner == id;
        let (patches, lines) = if owner {
            group.changes()
        } else {
            (Vec::new(), Vec::new())
        };
        let mut libraries = vec![member.library.clone()];
        libraries.extend(member.support.iter().cloned());
        if owner {
            libraries.push(group.patch.clone());
        }
        Build {
            version: GROUP_RECORD_VERSION,
            id: input.id.clone(),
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

    impl Fixture {
        fn new(first_id: &str, second_id: &str) -> Self {
            let first_retained = "1".repeat(64);
            let second_retained = "2".repeat(64);
            let plan = GroupPlan {
                horizon: GAME.into(),
                target: TARGET.into(),
                rust: RUST.into(),
                sdk_sha256: "3".repeat(64),
                members: vec![
                    GroupInput {
                        id: first_id.into(),
                        version: VERSION.into(),
                        source_sha256: "4".repeat(64),
                        retained_sha256: first_retained.clone(),
                        dependencies: Vec::new(),
                    },
                    GroupInput {
                        id: second_id.into(),
                        version: VERSION.into(),
                        source_sha256: "5".repeat(64),
                        retained_sha256: second_retained.clone(),
                        dependencies: vec![first_id.into()],
                    },
                ],
            };
            let name = format!("horizon_patch_group_{}", plan.key().unwrap());
            let patch = library(
                format!("lib{name}.so"),
                format!("{GAME} {name} 0 {RUST}"),
                Role::Patch,
                "6",
            );
            let support = library("libstd-test.so".into(), String::new(), Role::Support, "7");
            let members = vec![
                GroupMember {
                    id: first_id.into(),
                    link: "9".repeat(64),
                    links: BTreeMap::new(),
                    library: library(
                        format!("lib{first_id}.so"),
                        format!("{GAME} {first_id} {VERSION} {RUST}"),
                        Role::Mod,
                        "9",
                    ),
                    support: vec![support.clone()],
                    bodies: vec!["game::shared".into()],
                    lines: vec!["game::head".into()],
                },
                GroupMember {
                    id: second_id.into(),
                    link: "b".repeat(64),
                    links: BTreeMap::from([(first_id.into(), "9".repeat(64))]),
                    library: library(
                        format!("lib{second_id}.so"),
                        format!("{GAME} {second_id} {VERSION} {RUST}"),
                        Role::Mod,
                        "b",
                    ),
                    support: vec![support],
                    bodies: vec!["game::shared".into()],
                    lines: vec!["game::tail".into()],
                },
            ];
            let group = Group::new(plan, members, patch).unwrap();
            let first = member_build(&group, first_id);
            let second = member_build(&group, second_id);
            // An actual standalone outsider: its ordinary body clash with the group's
            // union is still decided by the existing chooser, not this group gate.
            let outsider = Build {
                version: RECORD_VERSION,
                id: "outsider".into(),
                mod_version: VERSION.into(),
                horizon: GAME.into(),
                target: TARGET.into(),
                rust: RUST.into(),
                sdk_sha256: "3".repeat(64),
                source_sha256: "c".repeat(64),
                libraries: vec![
                    library(
                        "liboutsider.so".into(),
                        format!("{GAME} outsider {VERSION} {RUST}"),
                        Role::Mod,
                        "d",
                    ),
                    library(
                        "libhorizon_patch_outsider.so".into(),
                        format!("{GAME} horizon_patch_outsider 0 {RUST}"),
                        Role::Patch,
                        "e",
                    ),
                ],
                patches: vec!["game::shared".into()],
                lines: Vec::new(),
                link: "f".repeat(64),
                links: BTreeMap::new(),
                group: None,
                server: None,
            };
            Self {
                group,
                first,
                second,
                outsider,
                first_retained,
                second_retained,
                first_links: Vec::new(),
                second_links: vec![first_id.into()],
            }
        }

        fn candidates(&self) -> [Candidate<'_>; 2] {
            [
                Candidate {
                    id: &self.first.id,
                    build: Some(&self.first),
                    source: true,
                    links: &self.first_links,
                    retained_sha256: Some(&self.first_retained),
                    group_required: true,
                    group_members: &[],
                    unusable_reason: None,
                },
                Candidate {
                    id: &self.second.id,
                    build: Some(&self.second),
                    source: false,
                    links: &self.second_links,
                    retained_sha256: Some(&self.second_retained),
                    group_required: true,
                    group_members: &[],
                    unusable_reason: None,
                },
            ]
        }

        fn outsider(&self) -> Candidate<'_> {
            Candidate {
                id: &self.outsider.id,
                build: Some(&self.outsider),
                source: false,
                links: &[],
                retained_sha256: None,
                group_required: false,
                group_members: &[],
                unusable_reason: None,
            }
        }
    }

    fn failed(candidates: &[Candidate<'_>], ids: &[&str], reason: &str) {
        let refused = validate(candidates, str::to_owned).unwrap_err();
        assert_eq!(refused.ids, ids, "{}", refused.why);
        assert!(refused.why.contains(reason), "{}", refused.why);
    }

    #[test]
    fn complete_exact_group_uses_the_current_relative_order_and_one_owner_union() {
        let fixture = Fixture::new("first", "second");
        let [first, second] = fixture.candidates();
        let candidates = [first, fixture.outsider(), second];
        assert_eq!(validate(&candidates, str::to_owned), Ok(()));
        assert_eq!(fixture.first.patches, ["game::shared"]);
        assert_eq!(fixture.first.lines, ["game::head", "game::tail"]);
        assert_eq!(
            fixture
                .first
                .libraries
                .iter()
                .filter(|l| l.role == Role::Patch)
                .count(),
            1
        );
        assert!(fixture.second.patches.is_empty() && fixture.second.lines.is_empty());
        assert_eq!(
            fixture
                .second
                .libraries
                .iter()
                .filter(|l| l.role == Role::Patch)
                .count(),
            0
        );
        // The existing outsider-clash policy can expand the chosen failed member atomically.
        assert_eq!(affected_group(&candidates, "first"), ["first", "second"]);
        assert_eq!(affected_group(&candidates, "second"), ["first", "second"]);
        assert_eq!(affected_group(&candidates, "outsider"), ["outsider"]);
    }

    #[test]
    fn a_missing_filtered_or_out_of_order_member_never_leaves_a_partial_group() {
        let fixture = Fixture::new("first", "second");
        let [first, _] = fixture.candidates();
        failed(
            &[first],
            &["first"],
            "missing or disabled group member second",
        );
        let [first, mut second] = fixture.candidates();
        second.build = None;
        failed(
            &[first, second],
            &["first", "second"],
            "no checked ready-made group image",
        );
        let [first, second] = fixture.candidates();
        failed(
            &[second, first],
            &["second", "first"],
            "another resolver load order",
        );
    }

    #[test]
    fn duplicate_selected_ids_and_function_aliases_cannot_hide_an_incomplete_union() {
        let mut fixture = Fixture::new("first", "second");
        let [first, second] = fixture.candidates();
        let [again, _] = fixture.candidates();
        failed(
            &[first, again, second],
            &["first", "second"],
            "duplicate selected member first",
        );

        // A committed, sorted string inventory can still alias a game function
        // unless the launcher's canonical function key agrees with each entry.
        let mut members = fixture.group.members.clone();
        members[0].bodies = vec!["game :: shared".into()];
        let aliases = Group::new(
            fixture.group.plan.clone(),
            members,
            fixture.group.patch.clone(),
        )
        .unwrap();
        fixture.first = member_build(&aliases, "first");
        fixture.second = member_build(&aliases, "second");
        let refused =
            validate(&fixture.candidates(), |function| function.replace(' ', "")).unwrap_err();
        assert_eq!(refused.ids, ["first", "second"]);
        assert!(refused.why.contains("noncanonical function inventory"));
    }

    #[test]
    fn retained_metadata_and_checked_member_records_must_match_the_group() {
        let fixture = Fixture::new("first", "second");
        let [first, mut second] = fixture.candidates();
        second.retained_sha256 = Some("changed");
        failed(
            &[first, second],
            &["first", "second"],
            "retained package files differ",
        );
        let [first, mut second] = fixture.candidates();
        second.retained_sha256 = None;
        failed(
            &[first, second],
            &["first", "second"],
            "retained package files differ",
        );
        let [first, mut second] = fixture.candidates();
        let mut wrong = fixture.second.clone();
        wrong.group.as_mut().unwrap().commitment = "0".repeat(64);
        second.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "different or missing author-combined group record",
        );
        let [first, mut second] = fixture.candidates();
        let mut wrong = fixture.second.clone();
        wrong.libraries[0].sha256 = "0".repeat(64);
        second.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "group library ownership or function union differs",
        );
        let [mut first, second] = fixture.candidates();
        let mut wrong = fixture.first.clone();
        wrong.link = "0".repeat(64);
        first.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "build differs from its author-combined group",
        );
    }

    #[test]
    fn exact_sdk_and_actual_patch_ownership_are_required_even_for_source_bearing_members() {
        let fixture = Fixture::new("first", "second");
        let [mut first, second] = fixture.candidates();
        let mut wrong = fixture.first.clone();
        wrong.sdk_sha256 = "0".repeat(64);
        first.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "build differs from its author-combined group",
        );
        let [first, mut second] = fixture.candidates();
        let mut wrong = fixture.second.clone();
        wrong.libraries.push(fixture.group.patch.clone());
        second.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "group library ownership or function union differs",
        );
        let [mut first, second] = fixture.candidates();
        let mut wrong = fixture.first.clone();
        wrong.patches.clear();
        first.build = Some(&wrong);
        failed(
            &[first, second],
            &["first", "second"],
            "group library ownership or function union differs",
        );
    }

    #[test]
    fn the_current_dependency_set_is_independent_of_the_record() {
        let fixture = Fixture::new("first", "second");
        let [first, mut second] = fixture.candidates();
        second.links = &[];
        failed(
            &[first, second],
            &["first", "second"],
            "linked dependency first is no longer selected",
        );
        let extra = ["first".to_owned(), "outsider".to_owned()];
        let [first, mut second] = fixture.candidates();
        second.links = &extra;
        assert_eq!(
            validate(&[first, fixture.outsider(), second], str::to_owned),
            Ok(())
        );
        let [first, mut second] = fixture.candidates();
        second.links = &extra;
        second.source = true;
        failed(
            &[first, fixture.outsider(), second],
            &["first", "second"],
            "now-selected code dependency outsider",
        );
        let absent = ["first".to_owned(), "not_selected".to_owned()];
        let [first, mut second] = fixture.candidates();
        second.links = &absent;
        failed(
            &[first, second],
            &["first", "second"],
            "inconsistent current code dependency set",
        );
    }

    #[test]
    fn an_ordinary_replacement_is_not_ejected_by_a_foreign_group_claim() {
        let fixture = Fixture::new("first", "second");
        let [first, mut second] = fixture.candidates();
        let mut standalone = fixture.outsider.clone();
        standalone.id = "second".into();
        second.build = Some(&standalone);
        second.group_required = false;
        failed(
            &[first, second],
            &["first"],
            "different or missing author-combined group record",
        );
        let [first, mut second] = fixture.candidates();
        second.build = Some(&standalone);
        second.group_required = false;
        assert_eq!(affected_group(&[first, second], "second"), ["second"]);
    }

    #[test]
    fn connected_conflicting_group_claims_refuse_all_actual_groups_not_v1_outsiders() {
        let left = Fixture::new("first", "shared");
        let right = Fixture::new("shared", "last");
        let [first, _] = left.candidates();
        let [shared, last] = right.candidates();
        let candidates = [first, left.outsider(), shared, last];
        failed(
            &candidates,
            &["first", "shared", "last"],
            "different or missing author-combined group record",
        );
        assert_eq!(
            affected_group(&candidates, "last"),
            ["first", "shared", "last"]
        );
    }

    #[test]
    fn a_group_required_package_without_an_admitted_record_is_never_standalone() {
        let unknown = Candidate {
            id: "missing",
            build: None,
            source: true,
            links: &[],
            retained_sha256: None,
            group_required: true,
            group_members: &[],
            unusable_reason: None,
        };
        failed(
            &[unknown],
            &["missing"],
            "no checked ready-made group image",
        );
        let fixture = Fixture::new("first", "second");
        assert_eq!(validate(&[fixture.outsider()], str::to_owned), Ok(()));
    }
}
