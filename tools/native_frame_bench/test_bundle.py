"""The package for the measuring computer holds what was built, and nothing else gets in or changes."""

import json
from pathlib import Path
import tempfile
import unittest

import build_abi
import bundle


class BundleTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name)
        self.calls, self.work = self.base / "calls", self.base / "work"
        for name in bundle.CALLS:
            self.write(self.calls / name, name)
        self.write(self.calls / "build.json", "{}")
        self.write(self.work / build_abi.PACKAGE / "mod.dll", "guest")
        self.write(self.work / "full-game/frame-exe/revision.txt", "a" * 40)
        self.write(self.work / "full-game/frame-rust/fixture.dll", "rust")
        self.write(self.work / "full-game/frame-rust/fixture.dll.lib", "left by the linker")
        self.write(self.work / "full-game/logs/frame-events.jsonl", "a build log")

    def write(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def test_the_package_is_listed_whole_and_a_change_is_refused(self):
        out = self.base / "out"
        bundle.make(self.calls, self.work, out)
        listed = json.loads((out / "bundle.json").read_bytes())
        self.assertEqual(listed["revision"], "a" * 40)
        on_disk = {p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file()} - {"bundle.json"}
        self.assertEqual(set(listed["files"]), on_disk)
        self.assertIn("repo/" + build_abi.GUEST, on_disk)
        self.assertFalse([name for name in on_disk if "logs" in name or name.endswith(".lib")])
        self.write(out / "work/full-game/frame-rust/fixture.dll", "other")
        with self.assertRaisesRegex(SystemExit, "missing or changed: work/full-game/frame-rust/fixture.dll"):
            bundle.check(out)

    def test_a_game_file_or_an_extra_program_is_not_packed(self):
        self.write(self.work / "full-game/frame-exe/client.jar", "")
        with self.assertRaisesRegex(SystemExit, "client.jar"):
            bundle.make(self.calls, self.work, self.base / "jar")
        self.write(self.calls / "extra.exe", "")
        with self.assertRaisesRegex(SystemExit, "extra call programs"):
            bundle.make(self.calls, self.work, self.base / "extra")

    def test_shared_results_leave_out_worlds_and_refuse_personal_folders(self):
        series = self.base / "work/trial"
        self.write(series / "summary.csv", "case\n")
        self.write(series / "01-abi-8/session.json", "{}")
        self.write(series / "01-abi-8/client.log", "log")
        bundle.share(self.base, "trial")
        with bundle.zipfile.ZipFile(self.base / "results/trial.zip") as archive:
            self.assertEqual(set(archive.namelist()), {"summary.csv", "01-abi-8/session.json"})
        (self.base / "results/trial.zip").unlink()
        self.write(series / "01-abi-8/session.json", json.dumps({"path": str(Path.home() / "x")}))
        with self.assertRaisesRegex(SystemExit, "personal folder"):
            bundle.share(self.base, "trial")


if __name__ == "__main__":
    unittest.main()
