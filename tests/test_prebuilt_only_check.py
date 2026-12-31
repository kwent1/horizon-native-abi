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
