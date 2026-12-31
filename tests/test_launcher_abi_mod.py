"""The clean author fixture's Intel-only profile lives in its managed Cargo home."""
import os
from pathlib import Path
import tempfile
import tomllib
import unittest
from unittest.mock import patch

from tools import lab
# The harness is normally executed directly (tools/launcher_abi_mod.py).
with patch.dict("sys.modules", {"lab": lab}):
    from tools import launcher_abi_mod as fixture


class AuthorProfileTests(unittest.TestCase):
    def test_config_is_only_in_the_disposable_managed_home(self):
        with tempfile.TemporaryDirectory() as root:
            scratch = Path(root) / "fixture"
            ambient = Path(root) / "player-cargo"
            with patch.dict(os.environ, {"CARGO_HOME": str(ambient)}):
                env = fixture.isolated(scratch)
                fixture.fast_author_config(scratch)
                config = Path(env["HORIZON_LAUNCHER_HOME"]) / "cargo/config.toml"
                self.assertEqual(tomllib.loads(config.read_text(encoding="utf-8")),
                                 {"profile": {"release": {"opt-level": 0, "lto": "off",
                                                          "codegen-units": 16}}})
                self.assertFalse(ambient.exists())
                self.assertEqual(os.environ["CARGO_HOME"], str(ambient))
                # Refuse to replace even a config unexpectedly present in the fixture.
                with self.assertRaises(FileExistsError):
                    fixture.fast_author_config(scratch)

    def test_both_profiles_invoke_all_three_real_author_commands(self):
        # Record the boundaries rather than compiling the full launcher in a Python unit
        # test. The real CI command still compiles the genuine packages and starts the game.
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            bins = {}
            for name in ("horizon-launcher", "start_instance", "local_sdk", "abi_game"):
                path = root / name
                path.write_bytes(b"test boundary")
                bins[name] = [str(path)]
            for fast in (False, True):
                with self.subTest(fast=fast):
                    seen = []
                    def pack(args, *, env, check):
                        self.assertTrue(check)
                        self.assertEqual(args[1], "native-pack")
                        self.assertEqual(args[3], "--output")
                        self.assertEqual(args[5:], ["--without-source", "--trust-native-code"])
                        self.assertEqual(env["HORIZON_SDK_BASE"], "fixture SDK")
                        manifest = Path(args[2])
                        folder = Path(args[4])
                        self.assertEqual(manifest.parent, folder)
                        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
                        self.assertEqual(data["abi"], {"bridge": 1})
                        cargo = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))
                        config = Path(env["HORIZON_LAUNCHER_HOME"]) / "cargo/config.toml"
                        self.assertEqual(config.exists(), fast)
                        if fast:
                            self.assertEqual(tomllib.loads(config.read_text())["profile"]["release"]["opt-level"], 0)
                        seen.append((data["id"], data["version"], cargo["package"].get("metadata")))
                        (folder / f'{data["id"]}.hmod').write_bytes(b"test boundary")
                    built = root / ("fast" if fast else "normal")
                    with patch.object(fixture, "EXE", ""), patch.object(fixture, "cargo", return_value=bins), \
                            patch.object(fixture, "publish", return_value={"HORIZON_SDK_BASE": "fixture SDK"}), \
                            patch.object(fixture.subprocess, "run", side_effect=pack) as commands:
                        fixture.build(built, root / "api-source.tar.xz", fast_author_build=fast)
                    self.assertEqual(commands.call_count, 3)
                    pinned = {"horizon": {"sdk": fixture.BUILD}}
                    self.assertEqual(seen, [(fixture.MOD, "1.0.0", pinned), (fixture.MOD, "2.0.0", pinned),
                                            (fixture.OTHER, "1.0.0", None)])
                    self.assertEqual(sorted(path.name for path in built.glob("*.hmod")),
                                     ["1.0.0.hmod", "2.0.0.hmod", "other.hmod"])
