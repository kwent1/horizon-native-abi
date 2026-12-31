"""Check that the guest build record is produced by the exact fixture build, not a stage-only copy."""

import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import build_abi


class BuildAbiTests(unittest.TestCase):
    def test_record_comes_from_release_build_and_stage(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            commands = []
            revision = "a" * 40

            def output(args, *, cwd, text):
                self.assertEqual(cwd, build_abi.REPO)
                return {("git", "status", "--porcelain"): "",
                        ("git", "rev-parse", "HEAD"): revision,
                        ("rustc", "-vV"): f"rustc 1.test\nrelease: 1.test\nhost: {build_abi.TARGET}\n"}[args]

            def cargo(args, *, cwd, check):
                commands.append(args)
                self.assertEqual(cwd, build_abi.REPO)
                self.assertTrue(check)
                # Make a synthetic PE32+ AMD64 DLL header for the real stager.
                dll = base / "abi-author" / build_abi.TARGET / "release/examples/generated_frame_probe.dll"
                dll.parent.mkdir(parents=True)
                image = bytearray(256)
                image[:2] = b"MZ"
                image[60:64] = (64).to_bytes(4, "little")
                image[64:70] = b"PE\0\0\x64\x86"
                image[86:88] = b"\0\x20"
                image[88:90] = b"\x0b\x02"
                dll.write_bytes(image)

            with patch.dict(os.environ, {}, clear=True), patch.object(
                build_abi.subprocess, "check_output", side_effect=output
            ), patch.object(build_abi.subprocess, "run", side_effect=cargo):
                result = build_abi.build(base)
            self.assertEqual(commands, [[
                "cargo", "build", "--release", "--locked", "-j", "1",
                "--target", build_abi.TARGET, "--target-dir", str(base / "abi-author"),
                "-p", "horizon-mod-native-bridge", "--features", "guest",
                "--example", "generated_frame_probe",
            ]])
            package = base / build_abi.PACKAGE
            self.assertEqual(result, json.loads((package / "fixture-build.json").read_bytes()))
            self.assertEqual(result["binary"], build_abi.digest(package / "mod.dll"))
            self.assertEqual(result["manifest"], build_abi.digest(package / "native-c.toml"))
            self.assertEqual(result["revision"], revision)

    def test_dirty_checkout_and_non_release_profile_refused_before_cargo(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(build_abi.subprocess, "run") as run:
            with patch.dict(os.environ, {"CARGO_PROFILE_RELEASE_LTO": "false"}, clear=True):
                with self.assertRaisesRegex(ValueError, "release profile"):
                    build_abi.build(Path(tmp))
            with patch.dict(os.environ, {}, clear=True), patch.object(
                build_abi.subprocess, "check_output", return_value=" M fixture.rs"
            ):
                with self.assertRaisesRegex(ValueError, "clean checkout"):
                    build_abi.build(Path(tmp))
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
