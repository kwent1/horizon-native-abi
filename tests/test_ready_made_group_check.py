"""Group acceptance fixture contracts, not a compiled game or platform E2E."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
from types import SimpleNamespace
import unittest
from unittest import mock
import zipfile

from tools.ci import ready_made_group_check as group

ready, policy = group.ready, group.policy
FIRST, SECOND, CRATE = group.FIRST, group.SECOND, group.CRATE
REV, TARGET = "a" * 40, "x86_64-unknown-linux-gnu"
FOREIGN = "x86_64-pc-windows-gnu"
SDK, ALT_SDK, KEY = "b" * 64, "d" * 64, "c" * 64


def h(data):
    return hashlib.sha256(data).hexdigest()


def record_files(folder, *, registry=False, source=False, target=TARGET, sdk=SDK, change=None, image=None):
    """Deliberately non-executable sample bytes for *harness validation only*."""
    folder.mkdir(parents=True)
    ids = [FIRST, SECOND] + ([CRATE] if registry else [])
    extension = ".dll" if target == FOREIGN else ".so"
    prefix = "" if target == FOREIGN else "lib"
    mods = [prefix + name + extension for name in ids]
    support = prefix + "common" + extension
    patch = prefix + "horizon_patch_group_" + KEY + extension
    names = [*mods, support, patch]
    blobs = {name: ("non-runnable " + name).encode() for name in names}
    def row(name, role):
        value = dict(file=name, role=role, sha256=h(blobs[name]))
        if role == "patch":
            value["identity"] = f"{REV} horizon_patch_group_{KEY} 0 1.99.1"
        if role == "mod":
            value["identity"] = f"{REV} {ids[mods.index(name)]} 0.1.0 1.99.1"
        return value
    plan = []
    members = []
    records = {}
    for pos, id in enumerate(ids):
        previous = ids[pos - 1] if pos else None
        mod = row(mods[pos], "mod")
        links = {previous: members[-1]["link"]} if previous else {}
        plan.append(dict(id=id, version="0.1.0", source_sha256=h(id.encode()),
                         retained_sha256=h(("retained " + id).encode()), dependencies=list(links)))
        members.append(dict(id=id, link=mod["sha256"], links=links, library=mod, support=[row(support, "support")],
                            bodies=[group.BODY] if id in (FIRST, SECOND) else [],
                            lines=sorted([group.HEAD, group.RETURN]) if id == FIRST else ([group.HEAD] if id == CRATE else [])))
        records[id] = dict(version=2, mod=id, horizon=REV, target=target, rust="1.99.1",
                           sdk_sha256=sdk, source_sha256=plan[-1]["source_sha256"], mod_version="0.1.0",
                           link=mod["sha256"], links=links, libraries=[mod, row(support, "support")])
        if pos == 0:
            records[id]["libraries"].append(row(patch, "patch"))
            records[id]["patches"] = [group.BODY]
            records[id]["lines"] = sorted([group.HEAD, group.RETURN])
    metadata = dict(key=KEY, commitment="8" * 64, owner=FIRST,
                    plan=dict(horizon=REV, target=target, sdk_sha256=sdk, rust="1.99.1", members=plan),
                    members=members, patch=row(patch, "patch"))
    for id in ids:
        records[id] = dict(deepcopy(records[id]), group=deepcopy(metadata))
    if change:
        change(records)
    out = {}
    for id in ids:
        archive = out[id] = folder / f"author-{id}-0.1.hmod"
        record = records[id]
        slot = f"prebuilt/{REV}/{target}/"
        with zipfile.ZipFile(archive, "x") as z:
            z.writestr(policy.MANIFEST, f'id = "{id}"\n')
            z.writestr("LICENSE", "fixture test license")
            if source:
                z.writestr("src/lib.rs", "// fixture only")
            z.writestr(slot + "build.json", json.dumps(record))
            for name in {r["file"] for r in record["libraries"]}:
                z.writestr(slot + name, (image or {}).get((id, name), blobs[name]))
    return out


def logged():
    text = [f"ready: head {name}, dedicated true" for name in ready.STARTS]
    return "\n".join([*text, "ready: made high, dedicated true", group.MARKS[0], "ready: made inside",
                      group.MARKS[1], "game files are missing: no horizon-resources.json in test/none",
                      "Horizon is started from its launcher: download it at example.invalid (Download).",
                      "Developers: horizon-prepare --prepare, or pass --resources <folder>" + ready.RESULTS]) + "\n"


class Temp(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)


class Author(Temp):
    @staticmethod
    def manifest(path):
        return tomllib.loads((path / policy.MANIFEST).read_text(encoding="utf-8"))

    def test_author_copy_retains_owner_changes_and_adds_a_distinct_real_library(self):
        mods = group.make_sources(self.root / "projects", REV)
        self.assertEqual({d.name for d in mods.iterdir() if d.is_dir()}, policy.IDS | {SECOND})
        a, b = self.manifest(mods / FIRST), self.manifest(mods / SECOND)
        rows = [next(m for m in d["native"]["mixin"] if m["kind"] == "MODIFY_EXPRESSION_VALUE") for d in (a, b)]
        for row in rows:
            self.assertEqual((row["target"], row["selector"], row["require"], row["ordinal"]),
                             (group.BODY, "Mutex::default()", 1, 0))
            self.assertEqual(row["bindings"], [{"name": "value", "ty": "Mutex<State>", "value": "$value"}])
        self.assertGreater(rows[0]["priority"], rows[1]["priority"])
        owner = self.manifest(ready.MODS / FIRST)
        # All original rows and helper text other than the one instrumentation point are preserved.
        expected = deepcopy(owner["native"]["mixin"])
        next(r for r in expected if r["kind"] == "MODIFY_EXPRESSION_VALUE")["priority"] = 200
        self.assertEqual(a["native"]["mixin"], expected)
        for mod in (FIRST, "line_high", "line_low", "line_user", CRATE):
            for orig in (ready.MODS / mod / "src/mixins").glob("*.rs"):
                copy = mods / mod / "src/mixins" / orig.name
                val = copy.read_text()
                if mod == FIRST and orig.name == Path(rows[0]["helper"]).name:
                    val = val.replace("    line_first::group_member();\n", "", 1)
                self.assertEqual(val, orig.read_text())
        gamefile = ready.ROOT / "crates/horizon-client/src/game/runtime/startup_progress.rs"
        self.assertIn("state: Mutex::default(),", gamefile.read_text())
        for document in (a, b):
            self.assertEqual(document["native"]["horizon"], REV)
        self.assertEqual(b["dependencies"], {FIRST: "0.1"})
        self.assertIn("line_group_second::group_member();", (mods / SECOND / rows[1]["helper"]).read_text())
        self.assertIn("line_first::group_dependency()", (mods / SECOND / "src/lib.rs").read_text())
        self.assertIn("ready: member first", (mods / FIRST / "src/lib.rs").read_text())
        self.assertIn('name = "line-group-second"', (mods / SECOND / "Cargo.toml").read_text())
        registry = self.manifest(mods / CRATE)
        self.assertEqual(registry["dependencies"][SECOND], {"optional": True, "version": "0.1"})
        self.assertIn("itoa", tomllib.loads((mods / CRATE / "Cargo.toml").read_text())["dependencies"])
        self.assertEqual(group.ROUTES, {"engine": {FIRST, SECOND}, "registry": {FIRST, SECOND, CRATE}})

    def test_generated_member_code_actually_links_and_executes_in_priority_order(self):
        # Only the new member functions plus the two actual helper files. This
        # smoke is not the Horizon macro, compiler attribution, loader or game.
        rustc = os.environ.get("HORIZON_GROUP_FIXTURE_RUSTC")
        if not rustc:
            self.skipTest("set HORIZON_GROUP_FIXTURE_RUSTC to run the optional real-Rust helper smoke")
        mods = group.make_sources(self.root / "author", REV)
        libs = {}
        def compile(command, *, success=True):
            result = subprocess.run([rustc, "--edition=2024", *map(str, command)], cwd=self.root,
                                    capture_output=True, text=True, timeout=60)
            if success:
                self.assertEqual(result.returncode, 0, result.stderr)
            else:
                self.assertNotEqual(result.returncode, 0)
            return result
        for id in (FIRST, SECOND):
            original = (mods / id / "src/lib.rs").read_text()
            marker = "impl mod_api::Hooks for Mod {}"
            self.assertEqual(original.count(marker), 1)
            code = self.root / (id + ".rs")
            code.write_text(original.split(marker)[1], encoding="utf-8")
            self.assertIn("pub fn group_member()", code.read_text())
            lib = self.root / ("lib" + id + ".rlib")
            args = ["--crate-name", id, "--crate-type=rlib", code, "-o", lib]
            if id == SECOND:
                # The real second library cannot link without the first member.
                self.assertIn(FIRST, compile(args, success=False).stderr)
                args += ["--extern", f"{FIRST}={libs[FIRST]}"]
            compile(args)
            libs[id] = lib
        runner = self.root / "runner.rs"
        includes = [json.dumps((mods / id / "src/mixins" / path).as_posix())
                    for id, path in ((FIRST, "inside.rs"), (SECOND, "second.rs"))]
        runner.write_text("use std::sync::Mutex;\nstruct State(u32);\n" +
                          "\n".join(f"include!({path});" for path in includes) +
                          "\nfn main() { let v = second_value(inside(Mutex::new(State(73))));"
                          " assert_eq!(v.into_inner().unwrap().0, 73); }\n", encoding="utf-8")
        game_free = self.root / ("runner.exe" if os.name == "nt" else "runner")
        compile([runner, "-L", f"dependency={self.root}", "--extern", f"{FIRST}={libs[FIRST]}",
                 "--extern", f"{SECOND}={libs[SECOND]}", "-o", game_free])
        output = subprocess.run([str(game_free)], cwd=self.root, capture_output=True, text=True, timeout=15)
        self.assertEqual(output.returncode, 0, output.stderr)
        self.assertEqual(output.stderr.splitlines(), [group.MARKS[0], "ready: made inside", group.MARKS[1]])

    def test_constructor_fixture_drift_is_a_hard_failure(self):
        mods = ready.sources(self.root / "projects", REV)
        path = mods / FIRST / "src/mixins/inside.rs"
        path.write_text(path.read_text().replace("made inside", "changed"))
        with mock.patch.object(ready, "sources", return_value=mods), \
             self.assertRaisesRegex(policy.ContractError, "inside marker changed"):
            group.make_sources(mods, REV)

    def test_fresh_engine_and_registry_compiler_evidence_are_not_interchangeable(self):
        root = self.root / "native/prebuilt-build"
        old = root / "group-author-before"
        old.mkdir(parents=True)
        fresh = root / "group-author-after"
        fresh.mkdir()
        with self.assertRaisesRegex(policy.ContractError, "direct Engine"):
            group.compiled_route(self.root, KEY, "engine", {old})
        src = fresh / f"horizon_patch_group_{KEY}.rs"
        src.write_text("// generated Rust")
        group.compiled_route(self.root, KEY, "engine", {old})
        with self.assertRaisesRegex(policy.ContractError, "Registry compile"):
            group.compiled_route(self.root, KEY, "registry", {old})
        src.unlink()
        logs = fresh / "stage-game/cargo-messages.jsonl"
        logs.parent.mkdir()
        logs.write_text('{"reason":"compiler-artifact","target":{"name":"unrelated"}}\n')
        with self.assertRaisesRegex(policy.ContractError, "external dependency"):
            group.compiled_route(self.root, KEY, "registry", {old})
        with logs.open("a") as stream:
            stream.write('{"reason":"compiler-artifact","target":{"name":"itoa"}}\n')
        group.compiled_route(self.root, KEY, "registry", {old})
        with self.assertRaisesRegex(policy.ContractError, "one group compiler unit"):
            group.compiled_route(self.root, KEY, "registry", set())


class Oracle(unittest.TestCase):
    def test_accepts_multiline_platform_outputs_and_redacts_paths(self):
        result = group.observation(logged())
        self.assertEqual(result, group.observation(logged().replace("\n", "\r\n")))
        self.assertEqual(result["return_suffix"], ready.RESULTS)
        self.assertNotIn("test/none", json.dumps(result))
        self.assertEqual([event for event in result["events"] if "member" in event], list(group.MARKS))

    def test_each_body_callback_and_all_owner_checks_are_mandatory(self):
        content = logged()
        changes = [
            content.replace(group.MARKS[0], ""), content.replace(group.MARKS[1], ""),
            content.replace(group.MARKS[1], group.MARKS[1] + "\n" + group.MARKS[1]),
            content.replace("made inside\n" + group.MARKS[1], "missed\n" + group.MARKS[1] + "\nready: made inside"),
            content.replace("head first, dedicated true", "head first, dedicated false"),
            content.replace("ready: made high, dedicated true", "ready: made high, dedicated false"),
            content.replace("ready: made inside", "ready: made outside"),
            content.replace(ready.RESULTS, " [high] [first] [low]"),
            content.replace(", or pass --resources <folder>", "\ncrash report only:"),
            content.replace(ready.RESULTS, "") + "some unrelated line" + ready.RESULTS,
        ]
        for bad in changes:
            with self.subTest(output=bad), self.assertRaises(policy.ContractError):
                group.observation(bad)


class Archive(Temp):
    def check(self, artifacts, sdk=SDK):
        return group.group_proof(artifacts, REV, TARGET, sdk)

    def test_engine_and_registry_check_every_member_image_and_one_physical_patch(self):
        for registry in (False, True):
            with self.subTest(registry=registry):
                directory = self.root / str(registry)
                artifacts = record_files(directory, registry=registry)
                self.assertEqual(group.collect(directory, artifacts, False), artifacts)
                proof = self.check(artifacts)
                self.assertEqual(set(proof["retained"]), set(artifacts))
                self.assertEqual(sum(r["kind"] == "patch" for r in proof["descriptors"].values()), 1)
                self.assertEqual(len(proof["descriptors"]), len(artifacts) + 1)
                self.assertIn("libcommon.so", proof["files"])
                self.assertNotIn("libcommon.so", proof["descriptors"])
                with self.assertRaisesRegex(policy.ContractError, "source flavor"):
                    group.collect(directory, artifacts, True)
                with self.assertRaisesRegex(policy.ContractError, "exact-build"):
                    self.check(artifacts, ALT_SDK)
                with self.assertRaisesRegex(policy.ContractError, "complete ordered group"):
                    self.check({FIRST: artifacts[FIRST]})

    def test_actual_bytes_must_match_each_record_and_common_record_must_match_every_member(self):
        artifacts = record_files(self.root / "tainted", image={(FIRST, "libline_first.so"): b"changed bytes"})
        with self.assertRaisesRegex(policy.ContractError, "archive image hash"):
            self.check(artifacts)
        def mutate(records):
            records[SECOND]["group"]["commitment"] = "3" * 64
        artifacts = record_files(self.root / "different", change=mutate)
        with self.assertRaisesRegex(policy.ContractError, "different group records"):
            self.check(artifacts)

    def test_group_body_link_member_and_owner_proofs_cannot_be_dropped(self):
        def drop_attribution(records):
            for r in records.values():
                r["group"]["members"][1]["bodies"] = []
        def drop_member_link(records):
            records[SECOND]["links"] = {}
        def drop_optional_link(records):
            records[CRATE]["links"] = {}
        def no_lines(records):
            for r in records.values():
                r["group"]["members"][0]["lines"] = []
        def wrong_member(records):
            for r in records.values():
                r["group"]["members"][1]["library"]["identity"] = "not the installed build"
        def two_patches(records):
            records[SECOND]["libraries"].append(deepcopy(records[FIRST]["libraries"][-1]))
        def wrong_owner(records):
            records[SECOND]["patches"] = [group.BODY]
        for n, (change, reason) in enumerate((
            (drop_attribution, "both members"), (drop_member_link, "actual first mod"),
            (drop_optional_link, "optional group member"), (wrong_member, "member images"),
            (two_patches, "duplicate/unknown descriptor"), (wrong_owner, "wrong group patch ownership"),
            (no_lines, "HEAD/RETURN"),
        )):
            with self.subTest(reason=reason), self.assertRaisesRegex(policy.ContractError, reason):
                self.check(record_files(self.root / str(n), registry=True, change=change))

    def test_preserves_exact_inputs_and_modifies_only_the_intended_member_bytes(self):
        opened = record_files(self.root / "open", source=True)[FIRST]
        closed = record_files(self.root / "closed")[FIRST]
        for defect in ("source", "retained", "missing-patch", "duplicate-patch"):
            original = opened if defect in ("source", "retained") else closed
            before = group.sha(original)
            new = self.root / (defect + ".hmod")
            group.damaged_package(original, new, REV, TARGET, defect)
            self.assertEqual(group.sha(original), before)
            with zipfile.ZipFile(new) as changed, zipfile.ZipFile(original) as old:
                names = set(old.namelist()) | set(changed.namelist())
                diffs = {n for n in names if n not in changed.namelist() or changed.read(n) != old.read(n)}
                if defect in ("source", "retained"):
                    self.assertEqual(diffs, {"src/lib.rs" if defect == "source" else policy.MANIFEST})
                elif defect == "duplicate-patch":
                    self.assertEqual(diffs, {policy.record_name(REV, TARGET)})
                    rows = group.slot(new, REV, TARGET)["libraries"]
                    self.assertEqual(len([r for r in rows if r["role"] == "patch"]), 2)
                else:
                    _, patch_path = policy.library_entry(group.slot(original, REV, TARGET), "patch")
                    self.assertEqual(diffs, {patch_path})
        with self.assertRaisesRegex(policy.ContractError, "published source"):
            group.damaged_package(closed, self.root / "closed-out.hmod", REV, TARGET, "source")

    def test_actual_staged_bytes_load_order_and_mod_wire_field_not_just_saved_maps(self):
        archives = record_files(self.root / "closed")
        proof = self.check(archives)
        folder = self.root / "built"
        folder.mkdir()
        for archive in archives.values():
            with zipfile.ZipFile(archive) as z:
                for name in proof["files"]:
                    path = f"prebuilt/{REV}/{TARGET}/{name}"
                    if path in z.namelist():
                        (folder / name).write_bytes(z.read(path))
        rows = sorted(deepcopy(list(proof["descriptors"].values())), key=lambda r: r["kind"] == "patch")
        record = dict(ready_sdk_sha256=SDK, ready_group_files=proof["files"], ready_group_rows=proof["descriptors"],
                      ready_group_retained=proof["retained"], libraries=rows)
        group.installed(folder, record, proof, SDK)
        with self.assertRaisesRegex(policy.ContractError, "after all group"):
            group.installed(folder, dict(record, libraries=list(reversed(rows))), proof, SDK)
        with self.assertRaisesRegex(policy.ContractError, "actual mod/patch"):
            group.installed(folder, dict(record, libraries=rows[:-1]), proof, SDK)
        for row in rows:
            row["mod_id"] = row.pop("mod")
        with self.assertRaisesRegex(policy.ContractError, "actual mod/patch"):
            group.installed(folder, record, proof, SDK)
        (folder / "libcommon.so").write_bytes(b"not the checked support file")
        with self.assertRaisesRegex(policy.ContractError, "installed bytes"):
            group.installed(folder, record, proof, SDK)


class Player(Temp):
    def player(self, folder):
        player = ready.Computer.__new__(ready.Computer)
        player.root = folder
        player.game_home = folder / "mods-home"
        player.game_home.mkdir(parents=True)
        return player

    def test_default_uses_actual_computer_install_and_disables_only_the_requested_member(self):
        chosen = record_files(self.root / "archives")
        player = self.player(self.root / "chosen")
        folder = group.install_selected(player, chosen, {SECOND}, False)
        self.assertEqual((player.game_home / "horizon-mods.txt").read_text().splitlines(),
                         [f"mod.{id}:{'false' if id == SECOND else 'true'}" for id in sorted(chosen)])
        for file in folder.glob("*.hmod"):
            id = policy.package_id(file)
            self.assertNotEqual(file.name, chosen[id].name)
            self.assertEqual((player.game_home / "horizon-native-mods" / file.name).read_bytes(),
                             chosen[id].read_bytes())
        wrong = dict(chosen)
        wrong[SECOND] = chosen[FIRST]
        player = self.player(self.root / "wrong")
        with self.assertRaisesRegex(policy.ContractError, "another manifest id"):
            group.install_selected(player, wrong, (), False)
        self.assertFalse((player.game_home / "horizon-mods.txt").exists())

    def test_explicit_reverse_recreates_real_source_less_project_dirs_without_default_switches(self):
        chosen = record_files(self.root / "archives")
        player = self.player(self.root / "chosen")
        explicit = group.install_selected(player, chosen, (), True)
        self.assertFalse((player.game_home / "horizon-native-mods").exists())
        self.assertFalse((player.game_home / "horizon-mods.txt").exists())
        seen = []
        for directory in sorted(explicit.iterdir()):
            id = tomllib.loads((directory / policy.MANIFEST).read_text())["id"]
            seen.append(id)
            with zipfile.ZipFile(chosen[id]) as archive:
                self.assertEqual({str(p.relative_to(directory).as_posix()) for p in directory.rglob("*") if p.is_file()},
                                 set(archive.namelist()))
                for name in archive.namelist():
                    self.assertEqual((directory / name).read_bytes(), archive.read(name))
        self.assertEqual(seen, sorted(chosen, reverse=True))
        with self.assertRaisesRegex(policy.ContractError, "contains source"):
            group.project_folder(record_files(self.root / "open", source=True), self.root / "no")
        (player.game_home / "horizon-mods.txt").write_text("mod.some_other:true\n")
        with self.assertRaisesRegex(policy.ContractError, "empty Mods page"):
            group.install_selected(player, chosen, (), True)

    def test_installed_runtime_hash_shares_the_sdk_revision_target_and_client_side(self):
        sdk = self.root / "sdk"
        sdk.mkdir()
        filename = "horizon-client" + ready.EXE
        image = b"non-executable unit fixture"
        manifest = sdk / "horizon-prebuilt.json"
        manifest.write_text(json.dumps(dict(commit=REV, target=TARGET, files={"bin/" + filename: h(image)})))
        digest = group.sha(manifest)
        folder = self.root / "built"
        folder.mkdir()
        (folder / filename).write_bytes(image)
        record = dict(horizon=REV, rust_target=TARGET, target="client", ready_sdk_sha256=digest)
        group.ready_runtime(folder, record, sdk, digest)
        for changed in (dict(target="server"), dict(rust_target=None), dict(rust_target="wrong-target"),
                        dict(horizon="wrong-revision"), dict(ready_sdk_sha256="0" * 64)):
            with self.subTest(changed=changed), self.assertRaisesRegex(policy.ContractError, "target, or revision"):
                group.ready_runtime(folder, dict(record, **changed), sdk, digest)
        (folder / filename).write_bytes(b"stock binary")
        with self.assertRaisesRegex(policy.ContractError, "not the SDK runtime"):
            group.ready_runtime(folder, record, sdk, digest)
        manifest.write_bytes(manifest.read_bytes() + b" ")
        with self.assertRaisesRegex(policy.ContractError, "changed after"):
            group.ready_runtime(folder, record, sdk, digest)

    def test_dropped_group_cannot_leave_actual_images_even_without_descriptor_rows(self):
        proof = {"descriptors": {"libline_first.so": {}, "libhorizon_patch_group_abcd.so": {}}}
        group.absent_images(self.root, proof)
        (self.root / "libcommon.so").touch()  # Support can be retained by unaffected v1 outsiders.
        group.absent_images(self.root, proof)
        (self.root / "libline_first.so").touch()
        with self.assertRaisesRegex(policy.ContractError, "actual mod/patch images"):
            group.absent_images(self.root, proof)
        (self.root / "libline_first.so").unlink()
        (self.root / "libhorizon_patch_group_wrongkey.so").touch()
        with self.assertRaisesRegex(policy.ContractError, "actual mod/patch images"):
            group.absent_images(self.root, proof)

    def test_all_refused_observation_separately_verifies_failure_reason_and_no_tools(self):
        diagnostic = ("missing or disabled group member", SECOND)
        output = ("Author-combined group: missing or disabled group member " + SECOND
                  + ".\nNo native mods remain after author-combined group refusal. The instance was not rebuilt.")
        args = dict(code=1, records=[], output=output, reason=diagnostic,
                    sink=SimpleNamespace(attempts=[]), caches=0, trace="")
        self.assertEqual(group.none_installed(**args)["installed"], [])
        for change in (dict(code=0), dict(records=[{"mods": []}]), dict(output="instance was not rebuilt"),
                       dict(output=output.replace("No native mods remain", "nothing")), dict(caches=1),
                       dict(sink=SimpleNamespace(attempts=[1])), dict(trace='execve("/usr/bin/rustc", [], []) = 0'),
                       dict(output=output + "\napplying the mixins")):
            with self.subTest(change=change), self.assertRaises(policy.ContractError):
                group.none_installed(**{**args, **change})

    def test_sources_cli_generates_inspectable_author_projects_without_saying_it_compiled(self):
        script = Path(group.__file__)
        out = self.root / "source-cli"
        args = [sys.executable, "-B", str(script), "sources"]
        invalid = subprocess.run(args + ["HEAD", str(out)], capture_output=True, text=True, timeout=15)
        self.assertNotEqual(invalid.returncode, 0)
        self.assertFalse(out.exists())
        valid = subprocess.run(args + [REV, str(out)], capture_output=True, text=True, timeout=15)
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertIn("no compiled group or game run was tested", valid.stdout)
        self.assertEqual({p.name for p in out.iterdir() if p.is_dir()}, policy.IDS | {SECOND})
        self.assertIn(group.BODY, (out / SECOND / policy.MANIFEST).read_text())

    def test_cli_fails_closed_without_genuine_artifacts(self):
        script = Path(group.__file__)
        missing = str(self.root / "missing")
        for part, n in (("pack", 3), ("play", 6)):
            help_result = subprocess.run([sys.executable, "-B", str(script), part, "--help"], capture_output=True,
                                         text=True, timeout=15)
            self.assertEqual(help_result.returncode, 0)
            self.assertIn("group_artifacts", help_result.stdout)
            if part == "play":
                self.assertIn("foreign_group_artifacts", help_result.stdout)
            result = subprocess.run([sys.executable, "-B", str(script), part, *([missing] * n)],
                                    capture_output=True, text=True, timeout=15)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("ready-made group check failed:", result.stderr)
            self.assertNotIn("checked authentic", result.stdout)


class RealSelection(Temp):
    def test_full_clean_player_matrix_uses_exact_mutations_foreign_pack_and_closed_positional_directories(self):
        sdk = self.root / "sdk"
        sdk.mkdir()
        target = ready.local_sdk_target()
        self.assertIn(target, (TARGET, FOREIGN))
        other_target = FOREIGN if target == TARGET else TARGET
        manifest = sdk / "horizon-prebuilt.json"
        manifest.write_text(json.dumps({"side": "client", "commit": REV, "target": target}))
        digest = group.sha(manifest)
        standard, here, away = (self.root / s for s in ("standalone", "local", "other"))
        for output, sdksha, arch in ((here, digest, target), (away, ALT_SDK, other_target)):
            output.mkdir()
            (output / "oracle.json").write_text(json.dumps({"sdk": sdksha, "source": group.observation(logged())}))
            for route in group.ROUTES:
                for flavor in group.FLAVORS:
                    record_files(output / route / flavor, registry=route == "registry", source=flavor == "with-source",
                                 target=arch, sdk=sdksha)
        def standalone(path, id, source, patches=()):
            with zipfile.ZipFile(path, "x") as z:
                z.writestr(policy.MANIFEST, f'id = "{id}"\n')
                if source:
                    z.writestr("src/lib.rs", "// fixture")
                z.writestr(policy.record_name(REV, target),
                           json.dumps(dict(horizon=REV, target=target, mod=id, patches=list(patches))))
        for flavor in group.FLAVORS:
            folder = standard / flavor
            folder.mkdir(parents=True)
            for id in policy.IDS:
                standalone(folder / (id + ".hmod"), id, flavor == "with-source")
        collision = self.root / "out-of-band.hmod"
        standalone(collision, policy.COLLISION, False, [group.BODY])
        scratch = self.root / "scratch"
        scratch.mkdir()
        seen = {}
        def observe(name, launcher, sdk_path, chosen, refused, why, **opts):
            self.assertEqual(sdk_path, sdk)
            route, flavor, case = name.split("/")
            members = group.ROUTES[route]
            self.assertNotIn(name, seen)
            self.assertEqual(set(opts["proof"]["retained"]), set(members))
            player = Player.player(self, self.root / "players" / route / flavor / case)
            folder = group.install_selected(player, chosen, set(opts.get("disabled", ())), opts.get("reverse", False))
            if case.startswith("all-refused"):
                self.assertEqual(set(chosen), set(members) - {SECOND})
                self.assertTrue(opts["all_refused"])
            else:
                self.assertEqual(set(chosen) - members - {policy.COLLISION}, policy.IDS - members)
            if case == "explicit-reverse":
                self.assertTrue(opts["reverse"] and opts["strict"])
                self.assertTrue((next(iter(folder.glob("*"))) / policy.MANIFEST).exists())
                self.assertFalse((player.game_home / "horizon-native-mods").exists())
            else:
                installed_folder = player.game_home / "horizon-native-mods"
                self.assertEqual(len(list(installed_folder.glob("*.hmod"))), len(chosen))
                for archive in installed_folder.glob("*.hmod"):
                    with zipfile.ZipFile(archive) as z:
                        id = tomllib.loads(z.read(policy.MANIFEST).decode())["id"]
                    self.assertEqual(group.sha(archive), group.sha(chosen[id]))
            if case == "foreign-member":
                self.assertEqual(policy.record_targets(chosen[SECOND], REV), {other_target})
            if case == "stale-member":
                record = group.slot(chosen[SECOND], REV, target)
                row, file = policy.library_entry(record, "mod")
                self.assertNotEqual(row["sha256"], policy.blob_digest(chosen[SECOND], file))
            if case == "disabled":
                self.assertEqual(opts["disabled"], {SECOND})
                self.assertNotIn(SECOND, refused)
            if case == "missing":
                self.assertNotIn(SECOND, chosen)
            if case in ("retained", "source"):
                self.assertEqual(opts["diagnostic"][0], f"{SECOND}: its ready-made build isn't used:")
            if case == "competing-body":
                self.assertEqual(opts["body_clash"], members)
                self.assertEqual(chosen[policy.COLLISION], collision)
            if case == "mismatched-member":
                alt = "engine" if route == "registry" else "registry"
                self.assertEqual(chosen[SECOND].parent, here / alt / flavor)
            self.assertEqual(bool(opts.get("oracle")), case in ("installed", "explicit-reverse"))
            seen[name] = True
        with mock.patch.object(group, "run_case", side_effect=observe):
            group.play(self.root / "launcher", sdk, here, standard, collision, away, scratch, None)
        common = {"installed", "missing", "disabled"}
        open_only = {"all-refused-ordinary", "all-refused-strict", "retained", "source", "mismatched-member"}
        closed_only = {"explicit-reverse", "foreign-member", "stale-member", "missing-patch", "duplicate-patch",
                       "competing-body"}
        self.assertEqual(set(seen), {f"{r}/{f}/{c}" for r in group.ROUTES for f in group.FLAVORS
                                     for c in common | (open_only if f == "with-source" else closed_only)})


class HostedWorkflow(unittest.TestCase):
    def test_group_cases_share_real_author_artifacts_and_clean_runner_setup(self):
        workflow = (ready.ROOT / ".github/workflows/ready-made-mods.yml").read_text(encoding="utf-8")
        # Standard-library-only test for the CI wiring; actionlint validates the actual YAML.
        preamble, _, jobs = workflow.partition("\njobs:\n")
        author, _, player = jobs.partition("\n  play:\n")
        sdk, _, launcher_and_pack = author.partition("\n  launcher:\n")
        launcher, _, pack = launcher_and_pack.partition("\n  pack:\n")
        self.assertIn("groups:\n", preamble)
        self.assertIn("!(inputs.groups && inputs.macos)", sdk)
        self.assertIn("if: inputs.groups && inputs.macos", launcher)
        self.assertIn("Set macos=false.", launcher)
        gate = "if: inputs.groups && !inputs.macos"
        self.assertIn(gate, pack)
        self.assertIn(gate, player)
        executable = "\"bin/horizon-launcher${{ runner.os == 'Windows' && '.exe' || '' }}\""
        self.assertIn(f"ready_made_group_check.py pack {executable} prebuilt packages/groups", pack)
        self.assertIn("path: packages", pack)
        self.assertLess(pack.index("ready_made_policy_check.py pack-collision"),
                        pack.index("ready_made_group_check.py pack"))
        self.assertIn("path: foreign-packages", player)
        self.assertLess(player.index("Take Rust and the compilers away"),
                        player.index("ready_made_group_check.py play"))
        self.assertIn(f"ready_made_group_check.py play {executable} prebuilt packages/groups", player)
        self.assertIn("packages packages/collision/line_collision-*.hmod foreign-packages/groups", player)
        self.assertIn("--strace /usr/bin/strace", player)
        self.assertEqual(sdk.count("python tools/prebuilt_game.py build prebuilt"), 1)
        self.assertEqual(workflow.count("ready_made_group_check.py pack"), 1)
        self.assertEqual(workflow.count("ready_made_group_check.py play"), 1)


if __name__ == "__main__":
    unittest.main()
