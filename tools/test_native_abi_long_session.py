"""Exercise the real CLI/supervisor against a live allocating control-protocol fixture."""
import contextlib
import csv
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

try:
    from . import native_abi_long_session as soak
except ImportError:
    import native_abi_long_session as soak


FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/native_abi_long_session_game.py"


class LongSessionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="abi-soak-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.resources = self.root / "private-game-assets"
        self.resources.mkdir()
        self.pack = self.root / "pack"
        self.pack.mkdir()
        self.package("a.hmod", "local_private_probe", "[abi]\nbridge = 1\n")
        self.package("b.hmod", "local_private_wasm", "[wasm]\nmodule = 'probe.wasm'\n")
        self.package("c.hmod", "local_private_content", "")

    def package(self, filename, mod_id, route):
        path = self.pack / filename
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("horizon-mod.toml", f"id = '{mod_id}'\nversion = '1.0.0'\n{route}")
        return path

    def arguments(self, out):
        return ["--game", str(FIXTURE), "--resources", str(self.resources), "--pack", str(self.pack),
                "--out", str(out), "--trust-native-code", "--duration-seconds", "1.2",
                "--sample-seconds", ".35", "--startup-timeout", "3",
                "--control-timeout", ".35", "--quit-timeout", ".35"]

    def run_fixture(self, mode, out=None):
        out = out or self.root / ("out-" + mode)
        with mock.patch.dict(os.environ, {"HORIZON_TEST_PARENT_PRIVATE": "must not reach child"}):
            with contextlib.redirect_stdout(io.StringIO()):
                arguments = self.arguments(out)
                if mode in ("startup_hang", "bad_endpoint"):
                    arguments[arguments.index("--startup-timeout") + 1] = ".6"
                status = soak.main(arguments,
                                   executable=[sys.executable, "-S", "-B", str(FIXTURE), "--fixture-mode", mode])
        report = json.loads((out / "report.json").read_text())
        with (out / "samples.csv").open(newline="") as f:
            samples = list(csv.DictReader(f))
        for path in ("report.json", "samples.csv"):
            shareable = (out / path).read_text()
            self.assertNotIn("local_private", shareable)
            self.assertNotIn(str(self.root), shareable)
            self.assertNotIn("token", shareable)
        self.assertEqual(len(samples), report["sample_count"])
        return status, report, samples, out

    def test_short_real_process_sample_and_report(self):
        code, report, samples, out = self.run_fixture("ok")
        self.assertEqual(code, 0)
        self.assertEqual(report["outcome"], "complete")
        self.assertTrue(report["inputs_unchanged"])
        self.assertEqual(report["cleanup"], "graceful")
        self.assertEqual(report["packages_by_route"], {"abi": 1, "wasm": 1, "content": 1})
        self.assertGreaterEqual(len(samples), 3)
        self.assertGreaterEqual(report["elapsed_s"], 1.2)
        self.assertEqual([int(r["admitted_packages"]) for r in samples], [3] * len(samples))
        rss = [float(row["rss_mib"]) for row in samples]
        self.assertGreater(rss[-1] - rss[0], 3)  # independent OS-measured resident growth
        self.assertEqual(report["memory"]["change_rss_mib"], rss[-1] - rss[0])
        self.assertEqual(report["memory"]["peak_sampled_rss_mib"], max(rss))
        self.assertAlmostEqual(report["performance"]["fps"], 100)
        self.assertEqual(report["performance"]["max_window_p99_ms"], 12)
        self.assertFalse((out / "private/control.json").samefile(out / "report.json"))
        print(f"live fixture: {len(samples)} samples, resident growth {rss[-1]-rss[0]:.2f} MiB; "
              f"synthetic frame replies {report['performance']['fps']:.1f} fps")

    def test_failures_retain_data_and_reap(self):
        cases = {
            "disabled": ("mod_not_admitted", False), "no_marker": ("mod_not_admitted", False),
            "stop": ("mod_stopped", True), "crash": ("crash", True), "early": ("unexpected_exit", True),
            "hang": ("control_timeout", True), "tamper": ("input_changed", True),
            "bad_stats": ("frame_stats_invalid", True), "shutdown_hang": ("shutdown_failure", True),
            "stalled": ("world_stalled", True), "startup_hang": ("startup_timeout", False),
            "trickle": ("control_timeout", True), "bad_inventory": ("control_invalid", False),
            "bad_status": ("control_invalid", False), "bad_endpoint": ("startup_timeout", False),
        }
        for mode, (outcome, sampled) in cases.items():
            with self.subTest(mode=mode):
                code, report, samples, _ = self.run_fixture(mode)
                self.assertEqual(code, 1)
                self.assertEqual(report["outcome"], outcome)
                self.assertEqual(bool(samples), sampled)
                self.assertIsNotNone(report["exit_code"])
                if mode == "crash":
                    self.assertEqual(report["exit_code"], 7)
                    self.assertEqual(report["crash_reports"], 1)
                if mode in ("hang", "shutdown_hang", "startup_hang", "trickle"):
                    self.assertIn(report["cleanup"], ("terminated", "killed"))
                if mode == "tamper":
                    self.assertFalse(report["inputs_unchanged"])

    @unittest.skipUnless(os.name == "posix", "executable script used for this end-to-end CLI case")
    def test_command_line_entry_point(self):
        exe = self.root / "fixture-game"
        exe.write_text("#!/usr/bin/env python3\n" + FIXTURE.read_text(), encoding="utf-8")
        exe.chmod(0o700)
        out = self.root / "cli-out"
        args = self.arguments(out)
        args[args.index("--game") + 1] = str(exe)
        completed = subprocess.run([sys.executable, "-S", "-B", str(Path(soak.__file__).resolve()), *args],
                                   capture_output=True, text=True, timeout=15)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "complete")
        self.assertGreaterEqual(report["sample_count"], 3)
        self.assertGreater(report["memory"]["change_rss_mib"], 3)

    def test_missing_os_memory_is_not_reported_as_zero(self):
        with mock.patch.object(soak.perf_bench, "rss_bytes", return_value=None):
            code, report, samples, _ = self.run_fixture("ok", self.root / "no-rss")
        self.assertEqual(code, 1)
        self.assertEqual(report["outcome"], "memory_unavailable")
        self.assertIsNone(report["memory"])
        self.assertEqual(samples, [])

    def test_never_reuse_output_or_run_untrusted(self):
        out = self.root / "existing"
        out.mkdir()
        sentinel = out / "keep"
        sentinel.write_text("untouched")
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as raised:
                soak.main(self.arguments(out), executable=[str(FIXTURE)])
        self.assertEqual(raised.exception.code, 2)
        self.assertEqual(sentinel.read_text(), "untouched")
        args = self.arguments(self.root / "untrusted")
        args.remove("--trust-native-code")
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as raised:
                soak.main(args, executable=[str(FIXTURE)])
        self.assertEqual(raised.exception.code, 2)
        self.assertFalse((self.root / "untrusted").exists())

    def test_duplicate_and_non_abi_inputs_refused_without_launch(self):
        other = self.package("duplicate.hmod", "local_private_probe", "[abi]\nbridge = 1\n")
        code, report, samples, out = self.run_fixture("ok", self.root / "dupe")
        self.assertEqual(code, 1)
        self.assertEqual(report["outcome"], "invalid_pack")
        self.assertEqual(samples, [])
        self.assertFalse((out / "private/console.log").exists())
        other.unlink()
        (self.pack / "a.hmod").unlink()
        code, report, samples, out = self.run_fixture("ok", self.root / "no-abi")
        self.assertEqual(code, 1)
        self.assertEqual(report["outcome"], "invalid_pack")
        self.assertEqual(samples, [])
        self.assertFalse((out / "private/console.log").exists())
        self.package("a.hmod", "local_private_probe", "[abi]\nbridge = 1\n")
        self.package("native.hmod", "local_pinned_source", "[native]\n")
        code, report, samples, out = self.run_fixture("ok", self.root / "pinned")
        self.assertEqual(code, 1)
        self.assertEqual(report["outcome"], "invalid_pack")
        self.assertEqual(samples, [])
        self.assertFalse((out / "private/console.log").exists())


if __name__ == "__main__":
    unittest.main()
