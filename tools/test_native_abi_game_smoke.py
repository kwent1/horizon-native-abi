"""Test the smoke harness contract without game resources or a GPU."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
import zipfile

import native_abi_game_smoke as smoke

TARGET = "aarch64-apple-darwin"
LIBRARY = b"test library bytes (not a real native library)"
LIBRARY_SHA = hashlib.sha256(LIBRARY).hexdigest()

# This stub only tests the harness. It is not evidence of a game run.
FAKE_GAME = r'''
import hashlib
import json
import os
from pathlib import Path
import sys

mode = sys.argv[1]
args = sys.argv[2:]
if args == ["--launch-api"]:
    abi = {} if mode == "no_abi" else {"target": "aarch64-apple-darwin", "bridge": [1]}
    print(json.dumps({"content": None if mode == "malformed_abi" else {"native_abi": abi}}))
    sys.exit(0)
assert "--offscreen" in args
assert "--world-frames" in args and args[args.index("--world-frames") + 1] == "1500"
root = Path.cwd()
for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
    assert Path(os.environ[key]).parent == root
assert Path(args[args.index("--game-dir") + 1]) == root / "game"
assert os.environ.get("HORIZON_NO_AUDIO") == "1"
assert os.environ.get("HORIZON_TELEMETRY_URL") == "off"
assert "HORIZON_UNRELATED_TEST_SWITCH" not in os.environ
staged = Path(os.environ["HORIZON_EXPERIMENTAL_NATIVE_C"])
assert staged.parent == root
import zipfile
with zipfile.ZipFile(staged) as archive:
    library = archive.read("abi/aarch64-apple-darwin/mod.dylib")
sha = "0" * 64 if mode == "wrong_digest" else hashlib.sha256(library).hexdigest()
print(f"generated-native id=bridge_package package={staged} sha256={sha} entry_us=42")
print("bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)")
if mode != "no_tick":
    print("bridge_package: client_tick_post ran, entity 42 is None")
if mode == "stopped":
    print("native module bridge_package stopped: invalid reply", file=sys.stderr)
if mode == "refused":
    print("Horizon: mod bridge_package content not loaded: refused", file=sys.stderr)
if mode == "mutate":
    with staged.open("ab") as stream:
        stream.write(b"changed")
report = Path(args[args.index("--smoke-report")+1])
report.write_text(json.dumps({"frames": 1499 if mode == "short_world" else 1500,
                              "chunks": 9, "meshed_sections": 10,
                              "player": [0,64,0], "error": None}), encoding="utf-8")
'''


class SmokeTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.game = self.root / "fake_game.py"
        self.game.write_text(FAKE_GAME, encoding="utf-8")
        self.resources = self.root / "resources"
        self.resources.mkdir()
        self.package = self.root / "probe.hmod"
        with zipfile.ZipFile(self.package, "w") as archive:
            manifest = smoke.PROBE_MANIFEST.read_bytes()
            archive.writestr("horizon-mod.toml", manifest)
            archive.writestr("abi.json", json.dumps({
                "version": 1,
                "manifest_sha256": hashlib.sha256(manifest).hexdigest(),
                "libraries": {TARGET: {"sha256": LIBRARY_SHA}},
            }))
            archive.writestr(f"abi/{TARGET}/mod.dylib", LIBRARY)

    def run_case(self, mode):
        return smoke.run_smoke([sys.executable, str(self.game), mode], self.package,
                               self.resources, self.root / mode, 60)

    def test_valid_run_records_path_free_evidence(self):
        previous = os.environ.get("HORIZON_UNRELATED_TEST_SWITCH")
        os.environ["HORIZON_UNRELATED_TEST_SWITCH"] = "1"
        try:
            result = self.run_case("good")
        finally:
            if previous is None:
                del os.environ["HORIZON_UNRELATED_TEST_SWITCH"]
            else:
                os.environ["HORIZON_UNRELATED_TEST_SWITCH"] = previous
        evidence = (self.root / "good/evidence.json").read_text(encoding="utf-8")
        self.assertEqual(json.loads(evidence), result)
        self.assertNotIn(str(self.root), evidence)
        self.assertEqual(result["library_sha256"], LIBRARY_SHA)
        self.assertEqual(result["package_sha256_before"], smoke.digest(self.package))
        self.assertEqual(result["package_sha256_before"], result["package_sha256_after"])
        self.assertEqual(result["world"]["frames"], 1500)
        with self.assertRaises(FileExistsError):
            self.run_case("good")

    def test_failed_runs_cannot_write_evidence(self):
        for mode, reason in [
            ("no_abi", "does not advertise"),
            ("malformed_abi", "does not advertise"),
            ("no_tick", "probe callbacks"),
            ("stopped", "probe stopped or was refused"),
            ("refused", "probe stopped or was refused"),
            ("wrong_digest", "library load"),
            ("short_world", "did not draw a world"),
            ("mutate", "package changed"),
        ]:
            with self.subTest(mode=mode):
                before = smoke.digest(self.package)
                with self.assertRaisesRegex(ValueError, reason):
                    self.run_case(mode)
                self.assertFalse((self.root / mode / "evidence.json").exists())
                self.assertEqual(before, smoke.digest(self.package))

    def test_bad_package_record_is_rejected_before_game_start(self):
        with zipfile.ZipFile(self.package, "w") as archive:
            manifest = smoke.PROBE_MANIFEST.read_bytes()
            archive.writestr("horizon-mod.toml", manifest)
            archive.writestr("abi.json", json.dumps({
                "version": 1,
                "manifest_sha256": hashlib.sha256(manifest).hexdigest(),
                "libraries": {TARGET: {"sha256": "0" * 64}},
            }))
            archive.writestr(f"abi/{TARGET}/mod.dylib", LIBRARY)
        with self.assertRaisesRegex(ValueError, "recorded SHA-256"):
            self.run_case("bad_record")
        self.assertFalse((self.root / "bad_record/game.log").exists())

    def test_callbacks_must_follow_the_load_in_order(self):
        load = f"generated-native id=bridge_package package=/probe.hmod sha256={LIBRARY_SHA} entry_us=4"
        setup = "bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)"
        tick = "bridge_package: client_tick_post ran, entity 42 is None"
        for lines in ([setup, load, tick], [load, tick, setup], [load, setup, tick, tick]):
            with self.assertRaisesRegex(ValueError, "probe callbacks"):
                smoke.evidence_from_log("\n".join(lines), LIBRARY_SHA)


if __name__ == "__main__":
    unittest.main()
