//! Compiler-owned group attribution: installed bodies and line links only.
use horizon_platform::mod_build::api_gen;
use std::collections::{BTreeMap, BTreeSet};

/// Attribute the actual generated installs and links to the rows retargeted into the
/// mixin tool's accepted input, not to a guess about the original manifest. A copied
/// generic loop function has no install of its own: its published entry's installed
/// body calls it. The actual slot owners contribute to that same entry.
pub(super) fn changes<'a>(
    group: &str,
    member_ids: impl IntoIterator<Item = &'a str>,
    generated: &api_gen::patch::PatchCrate,
    applied: &[(String, String)],
    loops: &[api_gen::patch::LoopSlots],
) -> Result<
    (
        super::super::library_record::MemberChanges,
        super::super::library_record::Changes,
    ),
    String,
> {
    use super::super::library_record::{member_union, Changes, MemberChanges};
    use api_gen::functions::key;

    let fail = |detail: &str| format!("E_NATIVE_GROUP_MEMBER_CHANGES: group {group}: {detail}");
    let mut members = MemberChanges::new();
    for id in member_ids {
        if members.insert(id.to_owned(), Changes::default()).is_some() {
            return Err(fail(&format!("duplicate selected member {id}")));
        }
    }

    // Use the generated records that can actually install a replacement; a link
    // is separately installable even when another member changes its body.
    let mut installed = BTreeMap::new();
    let mut bodies = BTreeSet::new();
    for patch in &generated.patched {
        if patch.install.is_none() {
            continue;
        }
        let target = key(&patch.target);
        if patch.parts.is_none() {
            return Err(fail(&format!(
                "installed body {target} has no line-up parts"
            )));
        }
        if !bodies.insert(target.clone()) {
            return Err(fail(&format!("duplicate installed body {target}")));
        }
        installed.insert(patch.target.as_str(), target);
    }

    // Each rewritten tool target must refer to a real generated body or link.
    // These are the actual ids written to each staged horizon-mixin.toml.
    let mut generated_ids = BTreeMap::new();
    for patch in &generated.patched {
        let target = if patch.install.is_some() {
            installed
                .get(patch.target.as_str())
                .ok_or_else(|| fail(&format!("missing installed body {}", patch.target)))?
                .clone()
        } else {
            let mut entries = loops
                .iter()
                .filter(|slots| slots.published.generic_target() == patch.target);
            let first = entries.next();
            let entry = first
                .filter(|_| entries.next().is_none())
                .and_then(|slots| installed.get(slots.published.entry.as_str()))
                .ok_or_else(|| {
                    fail(&format!(
                        "copied function {} has no unique installed loop entry",
                        patch.target
                    ))
                })?;
            entry.clone()
        };
        if generated_ids
            .insert(patch.id.as_str(), (true, target))
            .is_some()
        {
            return Err(fail(&format!("duplicate generated target id {}", patch.id)));
        }
    }

    let mut lines = BTreeSet::new();
    for link in &generated.linked {
        let target = key(&link.target);
        lines.insert(target.clone());
        if generated_ids
            .insert(link.id.as_str(), (false, target))
            .is_some()
        {
            return Err(fail(&format!("duplicate generated link id {}", link.id)));
        }
    }

    let mut seen_links = BTreeSet::new();
    let mut seen_copies = BTreeSet::new();
    for (id, target_id) in applied {
        let member = members
            .get_mut(id)
            .ok_or_else(|| fail(&format!("row has unknown selected owner {id}")))?;
        let (body, target) = generated_ids
            .get(target_id.as_str())
            .ok_or_else(|| fail(&format!("{id}: unknown generated target id {target_id}")))?;
        if *body {
            seen_copies.insert(target_id.as_str());
            member.bodies.push(target.clone());
        } else {
            if !seen_links.insert(target_id.as_str()) {
                return Err(fail(&format!(
                    "link {target_id} is attributed more than once"
                )));
            }
            member.lines.push(target.clone());
        }
    }
    if let Some(link) = generated
        .linked
        .iter()
        .find(|link| !seen_links.contains(link.id.as_str()))
    {
        return Err(fail(&format!(
            "generated link {} has no member row",
            link.id
        )));
    }
    if let Some(copy) = generated
        .patched
        .iter()
        .find(|copy| copy.install.is_none() && !seen_copies.contains(copy.id.as_str()))
    {
        return Err(fail(&format!(
            "generated loop copy {} has no member row",
            copy.id
        )));
    }

    for slots in loops {
        let target = installed
            .get(slots.published.entry.as_str())
            .ok_or_else(|| {
                fail(&format!(
                    "published loop {} has no installed entry",
                    slots.published.name
                ))
            })?;
        for slot in &slots.slots {
            let owner = members.get_mut(&slot.mod_id).ok_or_else(|| {
                fail(&format!(
                    "loop {} has unknown selected owner {}",
                    slots.published.name, slot.mod_id
                ))
            })?;
            owner.bodies.push(target.clone());
        }
    }

    // A line may compose around a different member's body. Keep that line in
    // its own member record, but not in the patch's global line-only inventory.
    for member in members.values_mut() {
        member.bodies.sort();
        member.bodies.dedup();
        member.lines.sort();
        member.lines.dedup();
        member
            .lines
            .retain(|target| member.bodies.binary_search(target).is_err());
    }
    let actual = Changes {
        lines: lines
            .into_iter()
            .filter(|target| !bodies.contains(target))
            .collect(),
        bodies: bodies.into_iter().collect(),
    };
    if member_union(&members) != actual {
        return Err(fail(
            "member union differs from generated installed bodies and links",
        ));
    }
    if actual.bodies.is_empty() {
        return Err(format!(
            "E_NATIVE_GROUP_NO_BODY: group {group} has no changed body to combine; use ordinary per-mod ready-made builds"
        ));
    }
    Ok((members, actual))
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_gen::{
        loops::PublishedLoop,
        patch::{Extras, Linked, LoopSlot, LoopSlots, PatchCrate, Patched},
    };

    const TICK: &str = "horizon_client::game::Game::tick";
    const ENTRY: &str = "horizon_client::game::Game::visit";
    const GENERIC: &str = "horizon_client::game::Game::visit_with";
    const DRAW: &str = "horizon_client::game::<Game as crate::Draw>::draw";
    const DRAW_KEY: &str = "horizon_client::game::<Game as Draw>::draw";

    fn patched(target: &str, id: &str, installed: bool) -> Patched {
        Patched {
            target: target.into(),
            id: id.into(),
            install: installed.then(|| "install()".into()),
            parts: installed.then(|| "parts()".into()),
        }
    }

    fn linked(target: &str, id: &str) -> Linked {
        Linked {
            target: target.into(),
            id: id.into(),
            parts: "parts()".into(),
        }
    }

    fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(id, row)| ((*id).into(), (*row).into()))
            .collect()
    }

    fn published() -> LoopSlots {
        LoopSlots {
            published: PublishedLoop {
                name: "game.visit".into(),
                entry: ENTRY.into(),
                generic: "visit_with".into(),
                slot: "VisitSlot".into(),
                side: "client".into(),
            },
            slots: vec![LoopSlot {
                mod_id: "slot".into(),
                id: "slot_row".into(),
                helper: String::new(),
                with: "Slot".into(),
            }],
        }
    }

    fn fixture() -> PatchCrate {
        PatchCrate {
            libs: vec![],
            patched: vec![
                patched(TICK, "body_tick", true),
                patched(ENTRY, "entry_visit", true),
                patched(GENERIC, "copy_generic", false),
            ],
            linked: vec![
                linked(TICK, "link_beta"),
                linked(TICK, "link_alpha"),
                linked(DRAW, "link_draw"),
            ],
        }
    }

    #[test]
    fn attributed_bodies_links_and_slots_follow_the_actual_generated_ids() {
        let (members, union) = changes(
            "plan",
            ["alpha", "beta", "slot", "no_patch"],
            &fixture(),
            &rows(&[
                ("alpha", "body_tick"),
                ("alpha", "body_tick"), // Multiple rows applied to the same copy.
                ("alpha", "link_alpha"),
                ("beta", "link_beta"),
                ("beta", "copy_generic"), // Its installed body is the loop's entry.
                ("beta", "link_draw"),
            ]),
            &[published()],
        )
        .unwrap();
        assert_eq!(members["alpha"].bodies, [TICK]);
        assert!(members["alpha"].lines.is_empty()); // Its own body wins.
        assert_eq!(members["beta"].bodies, [ENTRY]);
        assert_eq!(members["beta"].lines, [DRAW_KEY, TICK]); // A different owner's body is not erased here.
        assert_eq!(members["slot"].bodies, [ENTRY]);
        assert_eq!(members["no_patch"], Default::default());
        assert_eq!(union.bodies, [TICK, ENTRY]);
        assert_eq!(union.lines, [DRAW_KEY]);
    }

    #[test]
    fn refuses_unmapped_multiply_owned_and_unattributed_outputs() {
        let make = || fixture();
        let good = rows(&[
            ("alpha", "body_tick"),
            ("alpha", "link_alpha"),
            ("beta", "link_beta"),
            ("beta", "copy_generic"),
            ("beta", "link_draw"),
        ]);
        let attempt =
            |generated: &PatchCrate, applied: &[(String, String)], slots: &[LoopSlots]| {
                changes("plan", ["alpha", "beta", "slot"], generated, applied, slots).unwrap_err()
            };
        let mut bad = good.clone();
        bad.push(("alpha".into(), "missing".into()));
        assert!(attempt(&make(), &bad, &[published()]).contains("unknown generated target"));
        let mut bad = good.clone();
        bad.push(("beta".into(), "link_alpha".into()));
        assert!(attempt(&make(), &bad, &[published()]).contains("attributed more than once"));
        let mut bad = good.clone();
        bad.retain(|(_, target)| target != "link_draw");
        assert!(attempt(&make(), &bad, &[published()]).contains("has no member row"));
        let mut bad = good.clone();
        bad.retain(|(_, target)| target != "body_tick");
        assert!(attempt(&make(), &bad, &[published()]).contains("member union differs"));
        assert!(attempt(&make(), &good, &[]).contains("no unique installed loop entry"));
        let mut duplicate = make();
        duplicate
            .patched
            .push(patched(TICK, "body_duplicate", true));
        assert!(attempt(&duplicate, &good, &[published()]).contains("duplicate installed body"));
        let mut old = make();
        old.patched[0].parts = None;
        assert!(attempt(&old, &good, &[published()]).contains("has no line-up parts"));
        let mut wrong = published();
        wrong.slots[0].mod_id = "outside".into();
        assert!(attempt(&make(), &good, &[wrong]).contains("unknown selected owner"));
    }

    #[test]
    fn generator_output_not_manifest_kind_decides_attribution() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("crates/horizon-client");
        std::fs::create_dir_all(package.join("src")).unwrap();
        std::fs::write(
            package.join("Cargo.toml"),
            "[package]\nname = 'horizon-client'\n",
        )
        .unwrap();
        std::fs::write(
            package.join("src/lib.rs"),
            "pub mod game { pub fn tick(n: i32) -> i32 { n + 1 } pub fn draw(n: i32) -> i32 { n - 1 } }\n",
        )
        .unwrap();
        let tick = "horizon_client::game::tick";
        let draw = "horizon_client::game::draw";
        let index = api_gen::functions::index(root.path(), &BTreeSet::new()).unwrap();
        let generated = api_gen::patch::generate(
            root.path(),
            "horizon_patched_group_fixture",
            &[tick.into()],
            &Extras {
                lined: BTreeSet::from([tick.into()]),
                links: vec![tick.into(), draw.into()],
                ..Default::default()
            },
            &index,
        )
        .unwrap();
        assert_eq!(generated.patched.len(), 1);
        assert_eq!(generated.linked.len(), 2);
        let actual_rows = vec![
            ("a".into(), generated.patched[0].id.clone()),
            ("b".into(), generated.patched[0].id.clone()),
            ("c".into(), generated.linked[0].id.clone()),
            ("a".into(), generated.linked[1].id.clone()),
        ];
        let (members, union) =
            changes("plan", ["a", "b", "c"], &generated, &actual_rows, &[]).unwrap();
        assert_eq!(members["a"].bodies, [tick]);
        assert_eq!(members["a"].lines, [draw]);
        assert_eq!(members["b"].bodies, [tick]);
        assert_eq!(members["c"].lines, [tick]);
        assert_eq!(union.bodies, [tick]);
        assert_eq!(union.lines, [draw]);
    }
}
