"""Independent vectors for the executable combined-body packaging contract."""
import unittest
from dataclasses import replace

from combined_mixin_contract import (
    ExactBuild, Group, Library, Member, Offer, Outsider, Patch, Refused,
    admit, input_key, patch_crate, patch_name, seal, validate_group, variants,
)


# These known hashes pin the documented domain-separated canonical JSON
# vectors, computed independently from the literal record below.
NAME_KEY = "b39b1925a140ee8a6f47b6fdd770feafee01c64a2ebd60f165a7cade03a6e6d3"
GROUP_KEY = "e6550435b0e548301120a460861ac1fb8cfc2ca32b4c0169469d3c2f2859683c"
BUILD = ExactBuild("a" * 40, "x86_64-unknown-linux-gnu", "1.101.0", "1" * 64)
SUPPORT = Library("libstd-demo.so", "d" * 64)
FIRST = Member(
    "first", "1.0.0", "2" * 64, "4" * 64,
    Library("libfirst.so", "6" * 64, f"{'a' * 40} first 1.0.0 1.101.0"),
    bodies=("game::both", "game::only_a"), lines=("game::both", "game::hud"),
    support=(SUPPORT,),
)
SECOND = Member(
    "second", "2.0.1", "3" * 64, "5" * 64,
    Library("libsecond.so", "7" * 64, f"{'a' * 40} second 2.0.1 1.101.0"),
    links=(("first", "4" * 64),), bodies=("game::both", "game::only_b"),
    lines=("game::menu",), support=(SUPPORT,),
)
MEMBERS = (FIRST, SECOND)
PATCH = Patch(
    Library(f"libhorizon_patch_group_{NAME_KEY}.so", "8" * 64,
            f"{'a' * 40} horizon_patch_group_{NAME_KEY} 0 1.101.0"),
    ("game::both", "game::only_a", "game::only_b"), ("game::hud", "game::menu"),
)
GROUP = Group(BUILD, MEMBERS, "first", PATCH, GROUP_KEY)
OFFERS = (
    Offer(FIRST, BUILD, GROUP_KEY, (), False, (PATCH,)),
    Offer(SECOND, BUILD, GROUP_KEY, ("first",), False),
)


def artifact(build, members, patch=PATCH):
    """Prepare another input plan, keeping independently specified function effects."""
    return replace(patch, library=Library(
        patch_name(build, members), patch.library.sha256,
        f"{build.revision} {patch_crate(build, members)} 0 {build.rust}",
    ))


class CombinedMixinContract(unittest.TestCase):
    def test_known_ordered_exact_identity_and_one_patch(self):
        self.assertEqual(input_key(BUILD, MEMBERS), NAME_KEY)
        self.assertEqual(seal(BUILD, MEMBERS, PATCH), GROUP)
        validate_group(GROUP)
        result = admit(GROUP, BUILD, OFFERS)
        self.assertEqual(result.support, (SUPPORT,))
        self.assertEqual(result.mods, (FIRST.library, SECOND.library))
        self.assertEqual(result.patch, PATCH.library)

    def test_combined_output_needs_the_complete_body_and_line_unions(self):
        for patches, message in (
            (replace(PATCH, bodies=("game::both", "game::only_a")), "body union"),
            (replace(PATCH, bodies=PATCH.bodies + ("game::unclaimed",)), "body union"),
            (replace(PATCH, lines=("game::menu",)), "line-only union"),
            (replace(PATCH, lines=("game::both", "game::hud", "game::menu")), "line-only union"),
        ):
            with self.subTest(patches=patches), self.assertRaisesRegex(Refused, message):
                seal(BUILD, MEMBERS, patches)

    def test_no_collision_should_use_the_existing_per_mod_format(self):
        members = (FIRST, replace(SECOND, bodies=("game::only_b",)))
        with self.assertRaisesRegex(Refused, "ordinary per-mod"):
            seal(BUILD, members, artifact(BUILD, members))

    def test_bad_group_name_owner_or_commitment_is_refused(self):
        for group, message in (
            (replace(GROUP, patch=replace(PATCH, library=replace(PATCH.library, file="libpatch.so"))),
             "wrong group name"),
            (replace(GROUP, owner="second"), "first resolved member"),
            (replace(GROUP, commitment="f" * 64), "commitment differs"),
            (replace(GROUP, patch=replace(PATCH, library=replace(PATCH.library, sha256="f" * 64))),
             "commitment differs"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(Refused, message):
                admit(group, BUILD, OFFERS)

    def test_wrong_exact_game_sdk_target_rust_and_side_fail_before_admission(self):
        for build in (
            replace(BUILD, revision="b" * 40),
            replace(BUILD, sdk_sha256="f" * 64),
            replace(BUILD, target="aarch64-apple-darwin"),
            replace(BUILD, rust="1.100.0"),
            replace(BUILD, side="server"),
        ):
            with self.subTest(build=build), self.assertRaisesRegex(Refused, "another exact"):
                admit(GROUP, build, OFFERS)
            with self.subTest(member_build=build), self.assertRaisesRegex(Refused, "second: wrong exact"):
                admit(GROUP, BUILD, (OFFERS[0], replace(OFFERS[1], build=build)))

    def test_missing_disabled_extra_duplicate_and_reordered_members(self):
        for offers, message in (
            ((OFFERS[0],), "missing or disabled group member second"),
            ((OFFERS[1],), "missing or disabled group member first"),
            ((OFFERS[0], replace(OFFERS[1], enabled=False)), "missing or disabled group member second"),
            ((OFFERS[0], OFFERS[1], OFFERS[1]), "duplicate selected group member"),
            ((OFFERS[0], replace(OFFERS[1], member=replace(SECOND, id="stranger"))),
             "unexpected group members: stranger"),
            (OFFERS[::-1], "load order changed"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(Refused, message):
                admit(GROUP, BUILD, offers)

    def test_stale_member_source_version_binary_link_and_change_receipt(self):
        changed_members = (
            (replace(SECOND, source_sha256="a" * 64), "source_sha256"),
            (replace(SECOND, version="2.0.2"), "version"),
            (replace(SECOND, library=replace(SECOND.library, sha256="f" * 64)), "library"),
            (replace(SECOND, link="f" * 64), "link"),
            (replace(SECOND, links=()), "links"),
            (replace(SECOND, support=()), "support"),
            (replace(SECOND, bodies=("game::other",)), "bodies"),
            (replace(SECOND, lines=()), "lines"),
        )
        for member, message in changed_members:
            with self.subTest(field=message), self.assertRaisesRegex(Refused, f"second: stale/mismatched {message}"):
                admit(GROUP, BUILD, (OFFERS[0], replace(OFFERS[1], member=member)))
        with self.assertRaisesRegex(Refused, "second: different combined group commitment"):
            admit(GROUP, BUILD, (OFFERS[0], replace(OFFERS[1], commitment="f" * 64)))

    def test_patch_owned_once_even_if_duplicate_bytes_match(self):
        for offers, message in (
            ((replace(OFFERS[0], patches=()), OFFERS[1]), "first: combined patch"),
            ((OFFERS[0], replace(OFFERS[1], patches=(PATCH,))), "second: combined patch"),
            ((replace(OFFERS[0], patches=(PATCH, PATCH)), OFFERS[1]), "first: combined patch"),
            ((replace(OFFERS[0], patches=(replace(PATCH, library=replace(PATCH.library, sha256="f" * 64)),)),
              OFFERS[1]), "first: combined patch"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(Refused, message):
                admit(GROUP, BUILD, offers)

    def test_actual_dependency_keys_match_and_come_earlier(self):
        for members, message in (
            (MEMBERS[::-1], "dependency first missing, out of order, or wrong build"),
            ((FIRST, replace(SECOND, links=(("first", "f" * 64),))), "dependency first"),
            ((FIRST, replace(SECOND, links=(("outside", "4" * 64),))), "dependency outside"),
            ((FIRST, replace(SECOND, links=SECOND.links * 2)), "duplicate or noncanonical dependency"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(Refused, message):
                seal(BUILD, members, artifact(BUILD, members))

    def test_current_resolution_must_still_include_each_committed_code_dependency(self):
        # The measured artifact and recorded dependency key have not changed,
        # but the present manifest/resolver no longer selects it.
        for source in (False, True):
            with self.subTest(source=source), self.assertRaisesRegex(
                    Refused, "second: committed code dependencies no longer selected: first"):
                admit(GROUP, BUILD, (OFFERS[0], replace(OFFERS[1], present_links=(), source=source)))

    def test_newly_present_optional_code_dependency_obeys_actual_source_availability(self):
        # The same exact compiled image still links only first.  Like
        # ready::choose, a source-less member may retain that ready image; a
        # source-bearing member would rebuild with the newly selected library,
        # so the entire group must be refused in a strict prebuilt-only route.
        optional = Outsider("addon", ())
        second = replace(OFFERS[1], present_links=("addon", "first"))
        self.assertEqual(admit(GROUP, BUILD, (OFFERS[0], second), (optional,)).patch, PATCH.library)
        with self.assertRaisesRegex(Refused, "second: source build would link newly present dependencies: addon"):
            admit(GROUP, BUILD, (OFFERS[0], replace(second, source=True)), (optional,))
        unchanged = replace(OFFERS[1], source=True)
        self.assertEqual(admit(GROUP, BUILD, (OFFERS[0], unchanged)).patch, PATCH.library)

    def test_resolved_dependency_facts_must_describe_the_actual_selected_set(self):
        for present in (("first", "first"), ("first", "unselected"), ("first", "second")):
            with self.subTest(present=present), self.assertRaisesRegex(
                    Refused, "second: inconsistent current resolved dependency set"):
                admit(GROUP, BUILD, (OFFERS[0], replace(OFFERS[1], present_links=present)))

    def test_library_collisions_and_bad_build_identity_cannot_be_sealed(self):
        for second, message in (
            (replace(SECOND, library=replace(SECOND.library, file="LIBFIRST.so")), "group library"),
            (replace(SECOND, library=replace(SECOND.library, file="../bad.so")), "invalid platform"),
            (replace(SECOND, library=replace(SECOND.library, file="libsecond.dll")), "invalid platform"),
            (replace(SECOND, library=replace(SECOND.library, identity=FIRST.library.identity)), "wrong library build"),
            (replace(SECOND, support=(replace(SUPPORT, sha256="f" * 64),)), "conflicting group library"),
            (replace(SECOND, support=(replace(SUPPORT, file="LIBSTD-demo.so"),)), "conflicting group library"),
            (replace(SECOND, support=(SUPPORT, SUPPORT)), "duplicate support library"),
        ):
            members = (FIRST, second)
            with self.subTest(message=message), self.assertRaisesRegex(Refused, message):
                seal(BUILD, members, artifact(BUILD, members))

    def test_outsider_line_links_can_coexist_but_not_another_body(self):
        allowed = (
            Outsider("wrap", (), ("game::both",)),
            Outsider("other", ("game::hud",), ()),
        )
        self.assertEqual(admit(GROUP, BUILD, OFFERS, allowed).patch, PATCH.library)
        # Don't let reading an iterable of selected IDs consume the subsequent
        # body-compatibility check.
        with self.assertRaisesRegex(Refused, "body: changes combined group bodies game::both"):
            admit(GROUP, BUILD, OFFERS, iter((Outsider("body", ("game::both",)),)))
        for outsider, message in (
            (Outsider("body", ("game::both",)), "body: changes combined group bodies game::both"),
            (Outsider("body", ("game::only_b",)), "body: changes combined group bodies game::only_b"),
            (Outsider("unknown", None), "unknown: cannot prove body compatibility"),
            (Outsider("first", ()), "duplicate group/outsider mod first"),
        ):
            with self.subTest(outsider=outsider), self.assertRaisesRegex(Refused, message):
                admit(GROUP, BUILD, OFFERS, (outsider,))

    def test_patch_name_precedes_output_hash_and_final_commitment_binds_it(self):
        changed = (FIRST, replace(SECOND, library=replace(SECOND.library, sha256="f" * 64)))
        new = seal(BUILD, changed, PATCH)
        self.assertEqual(input_key(BUILD, changed), NAME_KEY)
        self.assertNotEqual(new.commitment, GROUP_KEY)
        self.assertNotEqual(seal(BUILD, MEMBERS, replace(PATCH, library=replace(PATCH.library, sha256="9" * 64))).commitment,
                            GROUP_KEY)

    def test_platform_slots_are_exact_and_cannot_mix_changed_sources(self):
        mac = replace(BUILD, target="aarch64-apple-darwin", sdk_sha256="b" * 64)
        libs = lambda member: replace(
            member, library=replace(member.library, file=member.library.file.replace(".so", ".dylib")),
            support=(replace(SUPPORT, file="libstd-demo.dylib"),),
        )
        members = tuple(libs(m) for m in MEMBERS)
        mac_group = seal(mac, members, artifact(mac, members))
        self.assertNotEqual(mac_group.commitment, GROUP_KEY)
        self.assertNotEqual(input_key(mac, members), NAME_KEY)
        self.assertEqual(set(variants((GROUP, mac_group))),
                         {(BUILD.revision, BUILD.target), (mac.revision, mac.target)})
        with self.assertRaisesRegex(Refused, "duplicate combined game/platform slot"):
            variants((GROUP, GROUP))
        different = (members[0], replace(members[1], source_sha256="f" * 64))
        with self.assertRaisesRegex(Refused, "variants differ in member order, version or source"):
            variants((GROUP, seal(mac, different, artifact(mac, different))))


if __name__ == "__main__":
    unittest.main()
