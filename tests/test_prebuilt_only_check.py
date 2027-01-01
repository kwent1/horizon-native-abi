"""Test strict ready-made observer/mutation machinery; not launcher admission."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import zipfile

from tools.ci import prebuilt_only_check as check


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
