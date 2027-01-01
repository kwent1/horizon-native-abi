import hashlib
import json
from pathlib import Path
import struct
import tempfile
import tomllib
import unittest
from unittest.mock import patch

from tools.ci import ready_made_check as check


COMMIT = "a" * 40


def make_sdk(root, executable, target, *, machine=0x8664):
    """Local executable-header/metadata fixture, not a runnable game or an E2E launch."""
    name = f"bin/{executable}"
    binary = root / name
    binary.parent.mkdir(parents=True)
    # A harmless PE header fixture tests the same architecture check as the
    # launcher. Actual CI must always supply the genuine compiled SDK binary.
    if executable.endswith(".exe"):
        image = bytearray(70)
        image[:2] = b"MZ"
        struct.pack_into("<I", image, 0x3C, 64)
        image[64:68] = b"PE\0\0"
        struct.pack_into("<H", image, 68, machine)
    else:
        image = b"SDK client\0test image"
    binary.write_bytes(image)
    identity = {
        "commit": COMMIT,
        "side": "client",
        "target": target,
        "files": {name: hashlib.sha256(binary.read_bytes()).hexdigest()},
        "slices": {"runtime": ["horizon-prebuilt.json", name], "api": []},
    }
    (root / "horizon-prebuilt.json").write_text(json.dumps(identity), encoding="utf-8")
    return binary


class ReadyMadeFixtureTests(unittest.TestCase):
    def test_sources_bind_only_native_identity_and_preserve_every_mixin_kind(self):
        revision_file = check.ROOT / "crates/horizon-mod-package/src/mixins_tool.rs"
        mixins = next(line.split('"')[1] for line in revision_file.read_text().splitlines()
                      if line.startswith("pub const REV: &str = "))
        with tempfile.TemporaryDirectory() as scratch:
            generated = check.sources(Path(scratch) / "mods", COMMIT)
            kinds = set()
            original_manifests = list(check.MODS.glob("*/horizon-mod.toml"))
            self.assertEqual(len(original_manifests), 5)
            for original in original_manifests:
                with self.subTest(mod=original.parent.name):
                    expected = tomllib.loads(original.read_text(encoding="utf-8"))
                    expected["native"].update(game=check.lab.VERSION, horizon=COMMIT, mixins=mixins)
                    actual = tomllib.loads(
                        (generated / original.parent.name / original.name).read_text(encoding="utf-8"))
                    self.assertEqual(actual, expected)
                    kinds.update(mixin["kind"] for mixin in actual["native"]["mixin"])
            self.assertTrue({"HEAD", "RETURN", "MODIFY_EXPRESSION_VALUE"} <= kinds)

    def test_installed_base_uses_the_actual_sdk_runtime_binary(self):
        for suffix, target in ((".exe", "x86_64-pc-windows-gnu"),
                               ("", "x86_64-unknown-linux-gnu")):
            with self.subTest(target=target), tempfile.TemporaryDirectory() as scratch:
                root = Path(scratch)
                executable = f"horizon-client{suffix}"
                sdk = make_sdk(root / "sdk", executable, target)
                original = sdk.read_bytes()
                with (patch.object(check, "EXE", suffix),
                      patch.object(check, "local_sdk_target", return_value=target)):
                    player = check.Computer(root / "launcher", root / "sdk", root / "player", rust=False)
                version = player.home / "versions" / check.VERSION
                installed = version / executable
                self.assertEqual(installed.read_bytes(), sdk.read_bytes())
                self.assertTrue((version / ".installed").is_file())
                self.assertEqual(json.loads((version / "developer.json").read_text())["revision"], COMMIT)
                # Do not modify the author's SDK when this scratch version is replaced.
                installed.write_bytes(b"changed locally")
                self.assertEqual(sdk.read_bytes(), original)

    def test_invalid_windows_sdk_image_never_marks_the_base_installed(self):
        target = "x86_64-pc-windows-gnu"
        for damage in ("missing", "changed", "foreign-target", "foreign-machine", "unlisted"):
            with self.subTest(damage=damage), tempfile.TemporaryDirectory() as scratch:
                root = Path(scratch)
                binary = make_sdk(root / "sdk", "horizon-client.exe",
                                  "aarch64-pc-windows-gnullvm" if damage == "foreign-target" else target,
                                  machine=0xAA64 if damage == "foreign-machine" else 0x8664)
                if damage == "missing":
                    binary.unlink()
                elif damage == "changed":
                    binary.write_bytes(b"X" * binary.stat().st_size)
                elif damage == "unlisted":
                    record = root / "sdk/horizon-prebuilt.json"
                    identity = json.loads(record.read_text())
                    identity["slices"]["runtime"].remove("bin/horizon-client.exe")
                    record.write_text(json.dumps(identity))
                with (patch.object(check, "EXE", ".exe"),
                      patch.object(check, "local_sdk_target", return_value=target)):
                    with self.assertRaisesRegex(ValueError, "SDK.*horizon-client.exe"):
                        check.Computer(root / "launcher", root / "sdk", root / "player", rust=False)
                version = root / "player/launcher/versions" / check.VERSION
                self.assertFalse((version / ".installed").exists())
                self.assertFalse((version / "horizon-client.exe").exists())

    def test_sdk_target_matches_launcher_supported_windows_machines(self):
        for aliases, expected in (({"amd64", "x86_64"}, "x86_64-pc-windows-gnu"),
                                  ({"arm64", "aarch64"}, "aarch64-pc-windows-gnullvm")):
            with (self.subTest(expected=expected),
                  patch.object(check.lab, "rule_system", return_value="windows"),
                  patch.object(check.lab, "rule_architectures", return_value=aliases)):
                self.assertEqual(check.local_sdk_target(), expected)


if __name__ == "__main__":
    unittest.main()
