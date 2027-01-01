"""SDK provenance, real Git source equivalence, and unpacked client identity."""
from copy import deepcopy
import hashlib
from io import StringIO
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr

from tools.ci import ready_made_sdk as sdk


class ReuseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git("init", "-q")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        self.workflow = "\non: workflow_dispatch\njobs:\n  sdk:\n    build: game\n  launcher:\n    build: launcher\n"
        self.write(sdk.WORKFLOW, self.workflow)
        self.write("crates/game/src/lib.rs", "game")
        self.write("launcher/src/native_mods.rs", "launcher")
        self.producer = self.commit()
        self.run_data = dict(id=7, path=sdk.WORKFLOW, repository={"id": 42}, head_repository={"id": 42},
                             event="workflow_dispatch", status="completed", conclusion="success", head_sha=self.producer)

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True).strip()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def verify(self, head):
        with redirect_stderr(StringIO()):
            return sdk.revision(self.root, self.run_data, 7, 42, head)

    def test_launcher_and_player_checks_keep_the_exact_producer_game(self):
        self.write("launcher/src/native_mods.rs", "different launcher binary")
        self.write("tools/ci/prebuilt_only_check.py", "a new player check")
        self.write(sdk.WORKFLOW, self.workflow.replace("build: launcher", "build: new launcher"))
        later = self.commit()
        self.assertNotEqual(later, self.producer)
        self.assertEqual(self.verify(later), self.producer)

    def test_any_new_game_or_sdk_input_requires_a_fresh_sdk(self):
        for path in ("crates/game/src/lib.rs", "tools/prebuilt_game.py", "tools/ci/rust-version",
                     "launcher/src/rust_toolchain/import-libraries.txt", "Cargo.lock", "new-game-input"):
            before = self.git("rev-parse", "HEAD")
            self.run_data["head_sha"] = before
            self.write(path, "changes game, recipe, toolchain, libraries, deps or unknown input")
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "inputs differ"):
                self.verify(self.commit())

    def test_recipe_or_late_global_changes_invalidate_reuse(self):
        self.write(sdk.WORKFLOW, self.workflow.replace("build: game", "build: changed"))
        with self.assertRaisesRegex(ValueError, "inputs differ"):
            self.verify(self.commit())
        self.write(sdk.WORKFLOW, self.workflow + "env:\n  GAME_FLAG: another game\n")
        with self.assertRaisesRegex(ValueError, "inputs differ"):
            self.verify(self.commit())

    def test_refuses_wrong_run_repo_workflow_event_or_incomplete_status(self):
        for key, other in (("id", 8), ("path", ".github/workflows/other.yml"),
                           ("repository", {"id": 9}), ("head_repository", {"id": 9}), ("head_repository", None),
                           ("event", "pull_request"), ("status", "queued"), ("conclusion", "failure")):
            bad = {**self.run_data, key: other}
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "successful ready-made"):
                sdk.revision(self.root, bad, 7, 42, self.producer)

    def test_identical_tree_from_unrelated_history_is_not_the_producer(self):
        unrelated = self.git("commit-tree", "HEAD^{tree}", "-m", "other history")
        self.run_data["head_sha"] = unrelated
        with self.assertRaisesRegex(ValueError, "not an available ancestor"):
            self.verify(self.producer)
        with self.assertRaisesRegex(ValueError, "checked-out HEAD"):
            self.verify(unrelated)
        self.run_data["head_sha"] = "HEAD"
        with self.assertRaisesRegex(ValueError, "full game commit"):
            self.verify(self.producer)


class PackedIdentityTests(unittest.TestCase):
    def test_actual_identity_bytes_and_every_matching_build_field(self):
        target, revision, rust, layout = "x86_64-pc-windows-gnu", "a" * 40, "1.99.1", 2
        record = {"commit": revision, "target": target, "profile": "release", "side": "client",
                  "package_format": layout, "rustc": f"rustc opaque details\nrelease: {rust}\nhost: {target}"}
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            path = folder / "horizon-prebuilt.json"
            raw = (json.dumps(record, indent=2) + "\n").encode()
            path.write_bytes(raw)
            self.assertEqual(sdk.identity(folder, target, revision, rust, layout), hashlib.sha256(raw).hexdigest())
            for key, value in (("commit", "b" * 40), ("target", "x86_64-pc-windows-msvc"),
                               ("profile", "debug"), ("side", "server"), ("package_format", layout + 1),
                               ("rustc", f"host: {target}\nrelease: 1.0"), ("rustc", f"release: {rust}\nhost: wrong")):
                damaged = deepcopy(record)
                damaged[key] = value
                path.write_text(json.dumps(damaged))
                with self.subTest(key=key, value=value), self.assertRaisesRegex(ValueError, "SDK identity differs"):
                    sdk.identity(folder, target, revision, rust, layout)


if __name__ == "__main__":
    unittest.main()
