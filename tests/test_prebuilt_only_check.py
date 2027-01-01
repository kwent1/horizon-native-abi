"""Test strict ready-made observer/mutation machinery; not launcher admission."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

from tools.ci import prebuilt_only_check as check


class SelectionTests(unittest.TestCase):
    def test_install_enables_only_the_selected_archives_and_keeps_mutated_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def hmod(filename, identifier, marker):
                path = root / filename
                with zipfile.ZipFile(path, "x") as archive:
                    archive.writestr("horizon-mod.toml", f'id = "{identifier}"\n')
                    archive.writestr("payload", marker)
                return path

            original = hmod("author-first.hmod", "line_first", b"original")
            other = hmod("author-high.hmod", "line_high", b"other")
            mutant = hmod("missing-image.hmod", "line_first", b"changed")
            originals = {package: package.read_bytes() for package in (original, other, mutant)}
            cases = (
                ({"line_high": other, "line_first": original}, ["mod.line_first:true", "mod.line_high:true"]),
                ({"line_high": other, "line_first": mutant}, ["mod.line_first:true", "mod.line_high:true"]),
                ({"line_first": mutant}, ["mod.line_first:true"]),
            )
            for index, (selection, switches) in enumerate(cases):
                with self.subTest(index=index):
                    home = root / str(index)
                    home.mkdir()
                    # A stale selection must not silently add an approved input.
                    (home / "horizon-mods.txt").write_text("mod.line_low:true\n")
                    # Isolate only SDK/base-game setup. clean_player performs the real
                    # file copy, enablement and offline environment construction.
                    shell = SimpleNamespace(game_home=home, environment={
                        "HORIZON_HOME": str(home), "HORIZON_LAUNCHER_HOME": str(home / "launcher"),
                        "XDG_DATA_HOME": str(home / "xdg-data"), "XDG_CONFIG_HOME": str(home / "xdg-config"),
                        "PATH": "inherited toolchain", "HTTPS_PROXY": "inherited proxy",
                    })
                    with patch.object(check.positive, "Computer", return_value=shell):
                        player = check.clean_player(root / "launcher", root / "sdk", home, selection)
                    self.assertEqual(player.environment["PATH"], str(home / "no-programs"))
                    self.assertEqual(list((home / "no-programs").iterdir()), [])
                    self.assertNotIn("HTTPS_PROXY", player.environment)
                    self.assertEqual(player.environment["CARGO_NET_OFFLINE"], "true")
                    self.assertEqual((home / "horizon-mods.txt").read_text().splitlines(), switches)
                    installed = {p.name: p.read_bytes() for p in (home / "horizon-native-mods").iterdir()}
                    self.assertEqual(installed, {f"{k}.hmod": originals[v] for k, v in selection.items()})
                    # Not hard links: the player cannot alter the author's package or a later case.
                    (home / "horizon-native-mods/line_first.hmod").write_bytes(b"changed after staging")
                    self.assertEqual({p: p.read_bytes() for p in originals}, originals)

    def test_mismatched_manifest_cannot_turn_on_a_different_mod(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            wrong = root / "line_first.hmod"
            with zipfile.ZipFile(wrong, "x") as archive:
                archive.writestr("horizon-mod.toml", 'id = "line_high"\n')
            with self.assertRaisesRegex(RuntimeError, "expected line_first.*found line_high"):
                check.install_selected(root, {"line_first": wrong})
            self.assertFalse((root / "horizon-mods.txt").exists())


class MutationTests(unittest.TestCase):
    def test_mutations_keep_source_and_change_only_intended_record_or_image_entries(self):
        revision = "a" * 40
        target = "x86_64-unknown-linux-gnu"
        base = f"prebuilt/{revision}/{target}/"
        record = {"mod": check.FIRST, "horizon": revision, "target": target, "sdk_sha256": "a" * 64}
        # The bytes are inert test data, not a compiled image or an E2E fixture.
        entries = {
            "horizon-mod.toml": 'id = "line_first"\n',
            "Cargo.toml": "[package]\nname='fixture'\n",
            "src/lib.rs": "pub fn fixture() {}\n",
            base + "build.json": json.dumps(record),
            base + "libfixture.so": "inert fixture bytes",
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original = root / "source.hmod"
            with zipfile.ZipFile(original, "x") as archive:
                for key, value in entries.items():
                    archive.writestr(key, value)
            before = original.read_bytes()
            for sdk in (False, True):
                mutant = root / f"mutant-{sdk}.hmod"
                check.unavailable(original, mutant, revision, target, sdk=sdk)
                with zipfile.ZipFile(mutant) as archive:
                    expected = set(entries) if sdk else {name for name in entries if not name.startswith("prebuilt/")}
                    self.assertEqual(set(archive.namelist()), expected)
                    for name in expected - {base + "build.json"}:
                        self.assertEqual(archive.read(name), entries[name].encode())
                    if sdk:
                        current = json.loads(archive.read(base + "build.json"))
                        self.assertEqual(current, {**record, "sdk_sha256": "0" * 64})
                self.assertEqual(original.read_bytes(), before)
                with self.assertRaisesRegex(RuntimeError, "overwriting"):
                    check.unavailable(original, mutant, revision, target, sdk=sdk)

    def test_windows_exact_rust_sdk_target_is_not_the_c_abi_alias(self):
        revision = "a" * 40
        target = "x86_64-pc-windows-gnu"
        base = f"prebuilt/{revision}/{target}/"
        record = {"mod": check.FIRST, "horizon": revision, "target": target, "sdk_sha256": "a" * 64}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original = root / "windows.hmod"
            with zipfile.ZipFile(original, "x") as archive:
                archive.writestr("horizon-mod.toml", 'id = "line_first"\n')
                archive.writestr("src/lib.rs", "source")
                archive.writestr(base + "build.json", json.dumps(record))
                archive.writestr(base + "fixture.dll", "inert test image")
            mutant = root / "exact-sdk.hmod"
            check.unavailable(original, mutant, revision, target, sdk=True)
            with zipfile.ZipFile(mutant) as archive:
                self.assertEqual(json.loads(archive.read(base + "build.json"))["target"], target)
                self.assertEqual(archive.read(base + "fixture.dll"), b"inert test image")
            # The historical MSVC package name is only a C ABI alias. It must
            # not find (or rewrite) an exact-build Rust GNU SDK record.
            with self.assertRaises(KeyError):
                check.unavailable(original, root / "wrong-sdk.hmod", revision,
                                  "x86_64-pc-windows-msvc", sdk=True)
            self.assertFalse((root / "wrong-sdk.hmod").exists())

    def test_obsolete_tool_mutation_never_changes_ready_image_bytes(self):
        revision = "a" * 40
        tool_pin = "b" * 40
        target = "x86_64-unknown-linux-gnu"
        base = f"prebuilt/{revision}/{target}/"
        manifest = f'id = "{check.FIRST}"\n[native]\nhorizon = "{revision}"\nmixins = "{tool_pin}" # history\n'
        entries = {
            "horizon-mod.toml": manifest,
            "Cargo.toml": "[package]\nname='fixture'\n",
            base + "build.json": json.dumps({"sdk_sha256": "a" * 64}),
            base + "libfixture.so": "inert test bytes",
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            original = root / "closed.hmod"
            with zipfile.ZipFile(original, "x") as archive:
                for key, value in entries.items():
                    archive.writestr(key, value)
            before = original.read_bytes()
            mutant = root / "obsolete.hmod"
            check.obsolete_source_tool(original, mutant)
            with zipfile.ZipFile(mutant) as archive:
                self.assertEqual(set(archive.namelist()), set(entries))
                for name, contents in entries.items():
                    expected = contents.replace(tool_pin, "0" * 40) if name == "horizon-mod.toml" else contents
                    self.assertEqual(archive.read(name), expected.encode())
            self.assertEqual(original.read_bytes(), before)
            with self.assertRaisesRegex(RuntimeError, "overwriting"):
                check.obsolete_source_tool(original, mutant)
            with zipfile.ZipFile(original, "a") as archive:
                archive.writestr("src/lib.rs", "source must not be modified")
            with self.assertRaisesRegex(RuntimeError, "source-less"):
                check.obsolete_source_tool(original, root / "refused.hmod")

    def test_matching_sdk_digest_cannot_be_faked_by_the_observer(self):
        digest = "a" * 64
        record = {
            "route": "ready",
            "prebuilt_only": True,
            "ready_sdk_sha256": digest,
            "mods": [{"id": "good"}],
            "left_out": [{"id": check.FIRST, "why": "did-not-build", "with": "made with another compile"}],
        }
        observation = lambda value: SimpleNamespace(played=lambda: (Path("scratch"), value))
        check.check_record(observation(record), {"good"}, digest, "made with another compile")
        for change, why in (
            ({"route": "compiled"}, "strict route"),
            ({"prebuilt_only": False}, "strict route"),
            ({"ready_sdk_sha256": "b" * 64}, "actual SDK"),
            ({"mods": [{"id": "bad"}]}, "installed mod set"),
            ({"mods": [{"id": "good"}, {"id": "good"}]}, "installed mod set"),
            ({"left_out": [{"id": "other", "why": "did-not-build", "with": "made with another compile"}]},
             "exact bad mod"),
            ({"left_out": [{"id": check.FIRST, "why": "did-not-build", "with": "unrelated"}]},
             "actual reason"),
        ):
            with self.subTest(change=change), self.assertRaisesRegex(RuntimeError, why):
                check.check_record(observation({**record, **change}), {"good"}, digest, "made with another compile")


if __name__ == "__main__":
    unittest.main()
