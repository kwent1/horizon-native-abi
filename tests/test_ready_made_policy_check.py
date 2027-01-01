"""Exercise the mutation and observation machinery, separately from launcher E2E."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import socket
import shutil
import subprocess
import sys
import tempfile
import tomllib
from types import SimpleNamespace
from unittest import mock
import unittest
import zipfile

from tools.ci import ready_made_policy_check as policy


REVISION = "1" * 40
LOCAL = "x86_64-unknown-linux-gnu"
FOREIGN = "x86_64-pc-windows-gnu"


def fixture(path, target=LOCAL, identifier=policy.FIRST, *, source=False, link=None,
            library=None, patches=()):
    # These deliberately non-executable test bytes exercise ZIP mutations,
    # NOT the library parser nor product's launcher. Actual play requires
    # artifacts produced by native-pack on the two target platforms.
    image = (f"test image ({target})").encode()
    prefix = f"prebuilt/{REVISION}/{target}/"
    file = library or ("library.dll" if target == FOREIGN else "liblibrary.so")
    record = {
        "horizon": REVISION, "target": target, "mod": identifier,
        "sdk_sha256": "2" * 64,
        "libraries": [{"role": "mod", "file": file, "sha256": hashlib.sha256(image).hexdigest()}],
        "links": {} if link is None else {policy.DEPENDENCY: link},
        "patches": list(patches),
    }
    with zipfile.ZipFile(path, "x") as archive:
        archive.writestr("horizon-mod.toml", f'id = "{identifier}"\n')
        archive.writestr(prefix + "build.json", json.dumps(record))
        archive.writestr(prefix + file, image)
        archive.writestr("LICENSE", "test notice")
        if source:
            archive.writestr("src/lib.rs", "// source")
    return record


@unittest.skipUnless(os.name != "nt" and shutil.which("bash"), "requires a POSIX Bash to reproduce shell expansion")
class WorkflowArguments(unittest.TestCase):
    """Execute the actual workflow commands, including glob expansion and optional flags."""

    def setUp(self):
        root = Path(policy.__file__).resolve().parents[2]
        # The offline parser is already vendored for workflow tests; no test-only download.
        with mock.patch("sys.path", [str(root / "tools/ci/vendor/pyyaml-6.0.3.zip"), *sys.path]):
            import yaml
        self.workflow = yaml.safe_load((root / ".github/workflows/ready-made-mods.yml").read_text())
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def invoke(self, run, os_name):
        # Replace only the constant platform expression, as GitHub does before invoking Bash.
        suffix = ".exe" if os_name == "Windows" else ""
        run = run.replace("${{ runner.os == 'Windows' && '.exe' || '' }}", suffix)
        capture = 'python() { "$TEST_PYTHON" -B -c \'import json, os, sys; print(json.dumps([sys.argv[1:], os.getenv("CARGO_BUILD_JOBS")]))\' "$@"; }\n'
        result = subprocess.run(["bash", "--noprofile", "--norc", "-e", "-o", "pipefail", "-c", capture + run],
                                cwd=self.work, env={**os.environ, "RUNNER_OS": os_name,
                                                     "TEST_PYTHON": sys.executable, "CARGO_BUILD_JOBS": "19"},
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def test_each_common_launcher_invocation_passes_only_the_platform_executable(self):
        (self.work / "bin").mkdir()
        (self.work / "packages/collision").mkdir(parents=True)
        (self.work / "packages/collision/line_collision-0.1.0.hmod").touch()
        expected = {
            "pack": [("ready_made_check.py pack", ["tools/ci/ready_made_check.py", "pack"], ["prebuilt", "packages"], True),
                     ("ready_made_policy_check.py pack-collision", ["tools/ci/ready_made_policy_check.py", "pack-collision"],
                      ["prebuilt", "packages/collision"], False)],
            "play": [("ready_made_check.py play", ["tools/ci/ready_made_check.py", "play"], ["prebuilt", "packages"], True),
                     ("prebuilt_only_check.py", ["tools/ci/prebuilt_only_check.py"], ["prebuilt", "packages"], False),
                     ("ready_made_policy_check.py play", ["tools/ci/ready_made_policy_check.py", "play"],
                      ["prebuilt", "packages", "foreign-packages", "packages/collision/line_collision-0.1.0.hmod"], False)],
        }
        for os_name in ("Windows", "Linux", "macOS"):
            launcher = "bin/horizon-launcher" + (".exe" if os_name == "Windows" else "")
            for path in (self.work / "bin").iterdir():
                path.unlink()
            (self.work / launcher).touch()
            if os_name == "Windows":
                # CLI startup cleanup opens the update lock beside the executable, even without updating.
                (self.work / (launcher + ".lock")).touch()
            for job, cases in expected.items():
                for search, prefix, tail, on_mac in cases:
                    if os_name == "macOS" and not on_mac:
                        continue
                    with self.subTest(os=os_name, command=search):
                        run, = [step["run"] for step in self.workflow["jobs"][job]["steps"]
                                if search in step.get("run", "")]
                        trace = ["--strace", "/usr/bin/strace"] if os_name == "Linux" and search.endswith("policy_check.py play") else []
                        args, _ = self.invoke(run, os_name)
                        # Exercise the real policy argparse entry point too. Only the expensive author/game
                        # action is mocked. The old command sends an extra argv and exits before reaching it.
                        if search.endswith("policy_check.py pack-collision"):
                            with mock.patch.object(sys, "argv", args), mock.patch.object(
                                    policy, "pack_collision", return_value=Path("line_collision-0.1.0.hmod")) as pack:
                                with mock.patch("builtins.print"):
                                    policy.main()
                            pack.assert_called_once_with(Path(launcher), Path("prebuilt"), Path("packages/collision"))
                        elif search.endswith("policy_check.py play"):
                            with mock.patch.object(sys, "argv", args), mock.patch.object(policy, "play") as play:
                                policy.main()
                            play.assert_called_once_with(Path(launcher), *map(Path, tail),
                                                        strace=Path(trace[1]) if trace else None)
                        self.assertEqual(args, [*prefix, launcher, *tail, *trace])

    def test_sdk_build_caps_only_linux_and_preserves_mac_and_windows(self):
        run, = [step["run"] for step in self.workflow["jobs"]["sdk"]["steps"] if step.get("name") == "Build the game"]
        for os_name, expected in (("Linux", "2"), ("Windows", "19"), ("macOS", "1")):
            with self.subTest(os=os_name):
                self.assertEqual(self.invoke(run, os_name), [["tools/prebuilt_game.py", "build", "prebuilt"], expected])


class Mutations(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        self.local = self.work / "local.hmod"
        self.foreign = self.work / "foreign.hmod"
        self.local_record = fixture(self.local, link="3" * 64)
        self.foreign_record = fixture(self.foreign, FOREIGN)
        self.original = self.local.read_bytes()

    def mutated(self, name, edit):
        target = self.work / (name + ".hmod")
        edit(self.local, target, REVISION, LOCAL)
        self.assertEqual(self.local.read_bytes(), self.original, "mutation overwrote source artifact")
        self.assertEqual(policy.package_id(target), policy.FIRST)
        with zipfile.ZipFile(target) as archive:
            self.assertEqual(archive.read("LICENSE"), b"test notice")
        return target

    def test_unavailable_revision_relocates_folder_without_replacing_library(self):
        changed = self.mutated("unavailable", policy.no_revision)
        self.assertEqual(policy.record_targets(changed, REVISION), set())
        with zipfile.ZipFile(changed) as archive:
            records = [name for name in archive.namelist() if name.endswith("build.json")]
            self.assertEqual(len(records), 1)
            other = records[0].split("/")[1]
            self.assertNotEqual(REVISION, other)
        new = policy.read_record(changed, other, LOCAL)
        _, path = policy.library_entry(new, "mod")
        self.assertEqual(policy.blob_digest(changed, path), self.local_record["libraries"][0]["sha256"])

    def test_inconsistent_record_revision_remains_in_expected_folder(self):
        changed = self.mutated("inconsistent", policy.wrong_revision)
        self.assertEqual(policy.record_targets(changed, REVISION), {LOCAL})
        with self.assertRaisesRegex(policy.ContractError, "does not describe"):
            policy.read_record(changed, REVISION, LOCAL)

    def test_mismatches_only_change_intended_record_field(self):
        edits = [
            ("sdk", policy.sdk_mismatch, "sdk_sha256"),
            ("digest", policy.digest_mismatch, "libraries"),
            ("links", policy.dependency_mismatch, "links"),
        ]
        for name, operation, field in edits:
            with self.subTest(name=name):
                changed = self.mutated(name, operation)
                result = policy.read_record(changed, REVISION, LOCAL)
                self.assertNotEqual(result[field], self.local_record[field])
                expected = deepcopy(self.local_record)
                expected[field] = result[field]
                self.assertEqual(result, expected)
                _, path = policy.library_entry(result, "mod")
                self.assertEqual(policy.blob_digest(changed, path),
                                 self.local_record["libraries"][0]["sha256"])

    def test_foreign_image_has_real_digest_in_selected_record(self):
        target = self.work / "foreign-image.hmod"
        policy.wrong_cpu(self.local, self.foreign, target, REVISION, LOCAL, FOREIGN)
        result = policy.read_record(target, REVISION, LOCAL)
        row, entry = policy.library_entry(result, "mod")
        self.assertEqual(row["file"], self.local_record["libraries"][0]["file"])
        self.assertEqual(row["sha256"], self.foreign_record["libraries"][0]["sha256"])
        self.assertEqual(policy.blob_digest(target, entry), row["sha256"])
        self.assertEqual(self.local.read_bytes(), self.original)
        self.assertEqual(policy.record_targets(self.foreign, REVISION), {FOREIGN})

    def test_rejects_source_bearing_input_and_overwriting_existing_archive(self):
        source = self.work / "with-source.hmod"
        fixture(source, source=True)
        with self.assertRaisesRegex(policy.ContractError, "contains source"):
            policy.package_id(source)
        with self.assertRaisesRegex(policy.ContractError, "overwriting"):
            policy.digest_mismatch(self.local, self.foreign, REVISION, LOCAL)

    def test_collision_project_renames_mod_and_rust_library_not_body(self):
        source = policy.positive.MODS / policy.FIRST
        project = self.work / policy.COLLISION
        policy.collision_project(source, project)
        manifest = tomllib.loads((project / policy.MANIFEST).read_text(encoding="utf-8"))
        cargo = tomllib.loads((project / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(manifest["id"], policy.COLLISION)
        self.assertNotIn("load_before", manifest)
        self.assertEqual(cargo["package"]["name"], "line-collision")
        original = tomllib.loads((source / policy.MANIFEST).read_text(encoding="utf-8"))
        self.assertEqual(manifest["native"], original["native"])
        def bodies(mod):
            return {file.name: file.read_bytes() for file in (mod / "src/mixins").iterdir()}
        self.assertTrue(bodies(source))
        self.assertEqual(bodies(project), bodies(source))
        original_cargo = tomllib.loads((source / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertNotEqual(original["id"], manifest["id"])
        self.assertNotEqual(original_cargo["package"]["name"], cargo["package"]["name"])
        # The exact body target and helper are owned by the positive fixture.
        # A rename is fine; an empty list or different body must not pass.
        body = [row for row in original["native"]["mixin"] if row["kind"] == "MODIFY_EXPRESSION_VALUE"]
        self.assertTrue(body, "line_first must change a function body")
        for row in body:
            with self.subTest(target=row["target"], helper=row["helper"]):
                self.assertTrue(row["target"] and row["selector"] and row["require"] >= 1)
                original_helper = (source / row["helper"]).read_bytes()
                self.assertTrue(original_helper.strip())
                self.assertEqual((project / row["helper"]).read_bytes(), original_helper)

    def test_collision_pair_rejects_duplicate_library_instead_of_testing_two_causes(self):
        first = self.work / "first.hmod"
        second = self.work / "second.hmod"
        repeat = self.work / "duplicate.hmod"
        other = self.work / "noncollision.hmod"
        fixture(first, library="libfirst.so", patches=["game::body"])
        fixture(second, identifier=policy.COLLISION, library="libsecond.so", patches=["game::body"])
        fixture(repeat, identifier=policy.COLLISION, library="LIBFIRST.SO", patches=["game::body"])
        fixture(other, identifier=policy.COLLISION, library="libother.so", patches=["game::other"])
        policy.check_collision_pair(first, second, REVISION, LOCAL)
        with self.assertRaisesRegex(policy.ContractError, "duplicate mod/patch library"):
            policy.check_collision_pair(first, repeat, REVISION, LOCAL)
        with self.assertRaisesRegex(policy.ContractError, "common function body"):
            policy.check_collision_pair(first, other, REVISION, LOCAL)

    def test_dependency_mutation_refuses_fixture_without_dependency(self):
        independent = self.work / "independent.hmod"
        fixture(independent)
        with self.assertRaisesRegex(policy.ContractError, "dependency link is missing"):
            policy.dependency_mismatch(independent, self.work / "bad.hmod", REVISION, LOCAL)


class SelectedPackages(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.sdk = self.root / "sdk"
        self.sdk.mkdir()
        (self.sdk / "horizon-prebuilt.json").write_text(json.dumps({"commit": REVISION, "target": LOCAL}))
        self.launcher = self.root / "launcher-bin"

    def package_set(self, target):
        folder = self.root / target
        folder.mkdir()
        paths = {}
        for identifier in sorted(policy.IDS):
            path = folder / f"{identifier}-0.1.0.hmod"
            fixture(path, target, identifier, library=f"{identifier}.lib",
                    link="3" * 64 if identifier == policy.DEPENDENT else None,
                    patches=["fixture::body"] if identifier == policy.FIRST else [])
            paths[identifier] = path
        return paths

    def assert_selection(self, home, selected):
        self.assertEqual((home / "horizon-mods.txt").read_text().splitlines(),
                         [f"mod.{name}:true" for name in sorted(selected)])
        archives = {p.stem: p for p in (home / "horizon-native-mods").glob("*.hmod")}
        self.assertEqual(set(archives), set(selected))
        for name, actual in archives.items():
            self.assertEqual(policy.package_id(actual), name)
            self.assertEqual(actual.read_bytes(), selected[name].read_bytes())

    def test_all_cases_stage_their_mutations_even_when_filenames_differ(self):
        local = self.package_set(LOCAL)
        foreign = self.package_set(FOREIGN)
        other = self.root / "not-the-mod-id.hmod"
        fixture(other, LOCAL, policy.COLLISION, library="unique.lib", patches=["fixture::body"])
        cases = {}

        def record(name, _launcher, _sdk, selected, expected, *, strace=None, callbacks=False):
            home = self.root / ("player-" + name)
            home.mkdir()
            enabled = policy.install_selected(SimpleNamespace(game_home=home), selected, expected)
            self.assertEqual(enabled, sorted(selected))
            self.assert_selection(home, selected)
            changed = {key for key in selected
                       if key not in local or selected[key].read_bytes() != local[key].read_bytes()}
            if name == "wrong-target":
                self.assertEqual(selected[policy.FIRST], foreign[policy.FIRST])
            if name == "body-collision":
                self.assertEqual(selected[policy.COLLISION], other)
            self.assertNotIn(name, cases)
            cases[name] = (changed, callbacks)

        with mock.patch.object(policy, "run_case", side_effect=record), mock.patch("builtins.print"):
            policy.play(self.launcher, self.sdk, self.root / LOCAL, self.root / FOREIGN, other)
        self.assertEqual(cases, {
            "matching-control": (set(), True),
            "wrong-revision-record": ({policy.FIRST}, False),
            "no-matching-revision": ({policy.FIRST}, False),
            "sdk-mismatch": ({policy.FIRST}, False),
            "library-digest": ({policy.FIRST}, False),
            "dependency-build-mismatch": ({policy.DEPENDENT}, False),
            "wrong-target": ({policy.FIRST}, False),
            "wrong-platform-image": ({policy.FIRST}, False),
            "body-collision": ({policy.COLLISION}, False),
        })

    def test_missing_or_mislabeled_victim_cannot_be_launched(self):
        selected = self.package_set(LOCAL)
        expected = policy.Expected(policy.IDS - {policy.FIRST}, frozenset({policy.FIRST}))
        player = SimpleNamespace(game_home=self.root)
        victim = selected.pop(policy.FIRST)
        with self.assertRaisesRegex(policy.ContractError, "ids do not match"):
            policy.install_selected(player, selected, expected)
        selected[policy.FIRST] = selected[policy.DEPENDENT]
        with self.assertRaisesRegex(policy.ContractError, "package id changed"):
            policy.install_selected(player, selected, expected)
        self.assertFalse((self.root / "horizon-mods.txt").exists())
        self.assertEqual(policy.package_id(victim), policy.FIRST)

    def run_control(self, selected, *, missing_callback=False, game_trace=""):
        # Simulate process outputs only. Exercise the actual Computer.start
        # oracle and actual isolated selection, not a real launcher or SDK.
        invoked = []

        def scratch_player(player, launcher, sdk, root, rust):
            player.root = root
            player.game_home = root / "mods-home"
            player.game_home.mkdir()
            player.home = root / "launcher"
            player.home.mkdir()
            player.environment = {"HORIZON_HOME": str(player.game_home), "HORIZON_LAUNCHER_HOME": str(player.home)}

        def process(command, **kwargs):
            trace = Path(command[command.index("-o") + 1])
            trace.write_text('execve("/scratch/game-or-launcher", [], []) = 0\n', encoding="utf-8")
            env = kwargs["env"]
            self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
            self.assertEqual(list(Path(env["PATH"]).iterdir()), [])
            self.assert_selection(Path(env["HORIZON_HOME"]), selected)
            if "native-build" in command:
                invoked.append("install")
                folder = Path(env["HORIZON_LAUNCHER_HOME"]) / "versions" / "ready"
                folder.mkdir(parents=True)
                (folder / "native-mods.json").write_text(json.dumps({
                    "route": "ready", "mods": [{"id": key} for key in sorted(selected)], "left_out": []}))
                return subprocess.CompletedProcess(command, 0, stdout="ready")
            self.assertIn("--dedicated", command)
            self.assertEqual(trace.name, "game.trace")
            invoked.append("callbacks")
            if game_trace:
                trace.write_text(game_trace)
            output = "\n".join(f"ready: head {name}, dedicated true" for name in policy.positive.STARTS)
            if missing_callback:
                output = ""
            # Exercise both fixture revisions using the same caller.
            output += ("\nready: made high\nready: made inside\n"
                       f"game files are missing: no horizon-resources.json in {Path('none') / 'inside'}"
                       f"\nmessage{policy.positive.RESULTS}")
            # The no-resources game exits before play, after the callbacks.
            return subprocess.CompletedProcess(command, 1, stdout=output)

        with mock.patch.object(policy.positive.Computer, "__init__", scratch_player), \
             mock.patch.object(subprocess, "run", side_effect=process), mock.patch("builtins.print"):
            proof = policy.run_case("matching-control", self.launcher, self.sdk, selected,
                                    policy.Expected(policy.IDS, frozenset()), strace=self.root / "strace",
                                    callbacks=True)
        self.assertEqual(invoked, ["install", "callbacks"])
        return proof

    def test_matching_control_checks_callbacks_with_switches_already_enabled(self):
        selected = self.package_set(LOCAL)
        proof = self.run_control(selected)
        self.assertEqual(proof["enabled"], sorted(policy.IDS))
        self.assertTrue(proof["callbacks_checked"])
        self.assertTrue(proof["traced"])

    def test_matching_install_is_not_a_substitute_for_a_callback(self):
        selected = self.package_set(LOCAL)
        with self.assertRaisesRegex(SystemExit, "changes to the start ran as"):
            self.run_control(selected, missing_callback=True)

    def test_game_cannot_bypass_the_control_trace(self):
        selected = self.package_set(LOCAL)
        with self.assertRaisesRegex(policy.ContractError, "IP connection"):
            self.run_control(selected, game_trace="connect(4, {sa_family=AF_INET, sin_port=htons(443)}, 16) = -1")


class Observations(unittest.TestCase):
    def setUp(self):
        self.expected = policy.Expected(frozenset({"good"}), frozenset({"bad"}),
                                        ("no ready-made build",))
        self.record = {"route": "ready", "mods": [{"id": "good"}],
                       "left_out": [{"id": "bad", "why": "did-not-build", "with": "no ready-made build"}]}

    def verify(self, **changes):
        args = {"code": 0, "records": [deepcopy(self.record)], "output": "",
                "expected": self.expected, "requests": 0, "cache_entries": 0, "trace": ""}
        args.update(changes)
        return policy.verify_result(**args)

    def test_requires_ready_route_and_actionable_refusal(self):
        self.assertEqual(self.verify()["excluded"], ["bad"])
        for change, reason in (
            ({"code": 1}, "did not install"),
            ({"records": []}, "one installed"),
            ({"records": [{**self.record, "route": "compiled"}]}, "ready-only"),
            ({"records": [{**self.record, "mods": [{"id": "bad"}]}]}, "also appears installed"),
            ({"records": [{**self.record, "left_out": [{"id": "unrelated"}]}]}, "unexpected/missing"),
            ({"records": [{**self.record, "left_out": [{"id": "bad", "why": "did-not-build", "with": ""}]}]}, "reason is missing"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(policy.ContractError, reason):
                self.verify(**change)

    def test_reason_must_belong_to_refused_mod_not_an_unrelated_log(self):
        wrong = deepcopy(self.record)
        wrong["left_out"][0]["with"] = "some unrelated refusal"
        with self.assertRaisesRegex(policy.ContractError, "reason is missing for bad"):
            self.verify(records=[wrong], output="unrelated_mod: no ready-made build")
        wrong["left_out"][0]["with"] = "no ready-made build"
        wrong["left_out"][0]["why"] = "clash"
        with self.assertRaisesRegex(policy.ContractError, "unexpected refusal category"):
            self.verify(records=[wrong])

    def test_detailed_diagnostic_requires_same_mod_and_same_line(self):
        expected = policy.Expected(self.expected.installed, self.expected.excluded,
                                  self.expected.reason,
                                  diagnostic=("bad: its ready-made build isn't used:",
                                              "doesn't match its sha-256"))
        correct = "bad: its ready-made build isn't used: prebuilt/file doesn't match its SHA-256"
        self.verify(expected=expected, output=correct)
        for output in (
            "wrong_mod: its ready-made build isn't used: prebuilt/file doesn't match its SHA-256",
            "not_bad: its ready-made build isn't used: prebuilt/file doesn't match its SHA-256",
            "bad: its ready-made build isn't used: other validation failure\n"
            "wrong_mod: prebuilt/file doesn't match its SHA-256",
            "",
        ):
            with self.subTest(output=output), self.assertRaisesRegex(policy.ContractError, "diagnostic is missing"):
                self.verify(expected=expected, output=output)

    def test_detects_network_and_compile_even_when_launcher_claims_ready(self):
        for change, reason in (
            ({"requests": 1}, "download/proxy request"),
            ({"cache_entries": 1}, "cache was populated"),
            ({"output": "Compiling the mods against the prebuilt game"}, "progress"),
            ({"trace": 'execve("/usr/bin/cc", ["cc"], 0x0) = -1 ENOENT'}, "compiler/linker"),
            ({"trace": 'execve("/usr/bin/aarch64-linux-gnu-gcc", [], 0x0) = -1 ENOENT'}, "compiler/linker"),
            ({"trace": "connect(4, {sa_family=AF_INET, sin_port=htons(443)}, 16) = -1"}, "IP connection"),
            ({"trace": "sendto(4, X, 1, 0, {sa_family=AF_INET6, sin6_port=htons(53)}, 28) = -1"},
             "IP connection"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(policy.ContractError, reason):
                self.verify(**change)
        # The word "compile" in a refusal is not evidence of an attempted compiler.
        self.verify(output="The author has to compile it for this platform.")
        self.verify(trace='execve("/test/horizon-launcher", [], 0x0) = 0\n'
                          'connect(3, {sa_family=AF_UNIX, sun_path="sock"}, 16) = 0')

    def test_collision_requires_exactly_one_body_and_keeps_unrelated_mods(self):
        expected = policy.Expected(frozenset({"first", "second", "good"}), frozenset(),
                                   ("both change the inside", "first", "second"),
                                   frozenset({"first", "second"}))
        good = {"route": "ready", "mods": [{"id": "first"}, {"id": "good"}],
                "left_out": [{"id": "second", "why": "did-not-build", "with": "first and second both change the inside"}]}
        self.verify(records=[good], expected=expected)
        wrong = deepcopy(good)
        wrong["left_out"][0]["with"] = "duplicate library filename"
        with self.assertRaisesRegex(policy.ContractError, "reason is missing for second"):
            self.verify(records=[wrong], expected=expected,
                        output="first and second both change the inside")
        for mods in ([{"id": "first"}, {"id": "second"}, {"id": "good"}], [{"id": "good"}]):
            bad = {**good, "mods": mods, "left_out": []}
            with self.assertRaisesRegex(policy.ContractError, "body-conflicting"):
                self.verify(records=[bad], expected=expected)


class Isolation(unittest.TestCase):
    def test_refusing_witness_observes_a_real_local_connection(self):
        with policy.witness() as sink:
            self.assertEqual(sink.attempts, [])
            with socket.create_connection(sink.server_address, timeout=2) as stream:
                self.assertIn(b"502", stream.recv(512))
        self.assertEqual(len(sink.attempts), 1)

    def test_player_environment_does_not_use_real_tool_homes_or_tokens(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            home = root / "launcher"
            home.mkdir()
            player = SimpleNamespace(root=root, home=home,
                                     environment={"HORIZON_LAUNCHER_HOME": str(home),
                                                  "HORIZON_HOME": str(root / "game"),
                                                  "GITHUB_TOKEN": "synthetic-private-token"})
            before = dict(os.environ)
            sink = SimpleNamespace(url="http://127.0.0.1:12345")
            env = policy.player_env(player, sink)
            self.assertNotIn("GITHUB_TOKEN", env)
            self.assertEqual(env["HORIZON_LAUNCHER_HOME"], str(home))
            self.assertEqual(env["HTTPS_PROXY"], sink.url)
            self.assertTrue(all(Path(env[key]).is_relative_to(root) for key in policy.PATH_KEYS))
            self.assertEqual(policy.tool_cache_entries(player, env), 0)
            (Path(env["CARGO_HOME"]) / "compiler-attempt").touch()
            self.assertEqual(policy.tool_cache_entries(player, env), 1)
            self.assertEqual(os.environ, before)

    def test_cli_rejects_missing_real_artifacts(self):
        script = Path(policy.__file__)
        with tempfile.TemporaryDirectory() as temp:
            missing = Path(temp) / "missing"
            result = subprocess.run([sys.executable, "-B", str(script), "play",
                                     *[str(missing)] * 5], capture_output=True, text=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ready-made policy contract failed", result.stderr)
        self.assertNotIn("PASS:", result.stdout)


if __name__ == "__main__":
    unittest.main()
