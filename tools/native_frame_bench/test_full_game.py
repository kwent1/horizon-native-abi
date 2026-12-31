"""Synthetic controller/audit tests; these are never gameplay timing evidence."""
from collections import Counter
from itertools import permutations
import json
import os
from pathlib import Path
import tempfile
import sys
import unittest
from unittest.mock import patch

import build_abi
import build_rust
import full_game as bench
from run import isolated_env, sha
from test_reuse import IDS, fixture


def write(path, item):
    path.write_text(json.dumps(item), encoding="utf8")


def hashes():
    result = {key: ("b" if key == "rust" else "a") * 64 for key in bench.ARTIFACT_KEYS}
    result.update(revision="d" * 40, rust_runtime={})
    return result


class SyntheticSeries:
    """Replace only the offscreen game process; exercise real run/audit/report paths."""
    def __init__(self, artifact_hashes):
        self.hashes = artifact_hashes
        self.calls = []
        self.clock = 0

    def session(self, base, target, root, number, *, pilot, monitor,
                measured_command, measured_laps, **params):
        assert monitor
        case = params["route"]
        self.calls.append((root.name, case, measured_command, measured_laps))
        path = root / f"{number:02}-{case}-{params['width']}"
        path.mkdir()
        listeners = int(case in ("rust", "abi"))
        log = [f"flight listeners before WASM: {listeners}"]
        log.extend({"vanilla": [], "rust": ["Horizon: content from 1 mod(s)"],
                    "abi": ["generated-native id=fixture entry_us=1"],
                    "wasm": ["entity-bench wasm width=8", "frame-bench wasm reads=1"]}[case])
        (path / "client.log").write_text("\n".join(log))
        laps = []
        for i in range(2 + measured_laps):
            command = bench.PATH if i < 2 else measured_command
            # Deliberately give one known ratio: ABI runs at 2/3 pinned FPS.
            data = fixture()
            if case == "vanilla":
                for key in ("queries", "hooks", "batch_meter"):
                    data["native_frame"][key] = []
            data["frame_ms"] = [2, 4] if case == "abi" else [1, 3]
            data["seconds"] = sum(data["frame_ms"]) / 1000
            data["avg_fps"] = 2 / data["seconds"]
            write(path / f"flight-{i}.json", data)
            before = dict(utc_ns=self.clock + 1, mono_ns=self.clock + 1, available_mib=2000, commit_headroom_mib=4000,
                          total=self.clock + 100, idle=5, compilers=0, ac=1, saver=0)
            self.clock += int(float(command.split()[7]) * 1e9) + 10
            after = dict(before, utc_ns=self.clock, mono_ns=self.clock, total=before["total"] + 100, idle=30)
            laps.append(dict(warmup=i < 2, command=command, load=[before, after], ids=IDS,
                             end=bench.END, day=bench.DAY, sections=20, loading=False,
                             graphics={"backend": "fixture", "size": [960, 540]}))
        write(path / "session.json", dict(number=number, profile=False, rows_only=False, repeats=1,
                                         command=measured_command, laps=laps, inputs="same-scene", start=[1, 2, 3],
                                         **params, **self.hashes))


class FullGameTests(unittest.TestCase):
    def test_randomized_complete_blocks_and_fixed_protocol(self):
        for short in [True, False]:
            plan = bench.design(short)
            self.assertEqual(plan, bench.design(short))
            self.assertNotEqual(plan["blocks"], bench.design(short, plan["seed"] + 1)["blocks"])
            self.assertEqual(Counter(plan["preflight"]), Counter(bench.CASES))
            self.assertEqual(plan["parity_margin_pct"], 5)
            self.assertEqual(len(plan["blocks"]), 4 if short else 12)
            for i in range(0, len(plan["blocks"]), 4):
                square = plan["blocks"][i:i + 4]
                for row in [*square, *zip(*square)]:
                    self.assertEqual(Counter(row), Counter(bench.CASES))
                self.assertEqual(Counter(p for row in square for p in zip(row, row[1:])),
                                 Counter(permutations(bench.CASES, 2)))

    def test_paired_intervals_and_margin(self):
        plan = bench.design()
        rows = [dict(case=c, block=b, **{m: 100. for m in bench.METRICS})
                for b, block in enumerate(plan["blocks"], 1) for c in block]
        for row in rows:
            if row["case"] == "abi":
                row["fps"] = 98
                for m in bench.PRIMARY[1:]:
                    row[m] = 102
        _, comparisons, verdict = bench.summarize(rows[::-1], plan)
        self.assertIn("within prespecified", verdict)
        paired = next(r for r in comparisons if r["case"] == "abi" and r["reference"] == "rust")
        for suffix in ("", "_lo", "_hi"):
            self.assertAlmostEqual(paired["fps_pct" + suffix], -2)
            self.assertAlmostEqual(paired["p99_ms_pct" + suffix], 2)
        for row in rows:
            if row["case"] == "abi":
                row["fps"] = 80
        self.assertIn("material regression", bench.summarize(rows, plan)[2])
        for row in rows:
            if row["case"] == "abi":
                row["fps"] = 75 if row["block"] % 2 else 125
        self.assertIn("inconclusive", bench.summarize(rows, plan)[2])
        with self.assertRaises(ValueError):
            bench.summarize(rows[:-1] + rows[:1], plan)

    def test_short_controller_audit_and_refusals(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            plan = dict(design=bench.design(True), artifacts=hashes())
            sim = SyntheticSeries(plan["artifacts"])
            with patch.object(bench, "session", side_effect=sim.session), patch.object(
                bench, "artifacts", return_value=plan["artifacts"]
            ):
                report = bench.run(root, root, root, plan)
            self.assertEqual(report["verdict"], "short trial only; no parity conclusion")
            self.assertFalse(report["material_fps_gain_demonstrated"])
            self.assertEqual([c for _, c, _, _ in sim.calls[:4]], plan["design"]["preflight"])
            self.assertEqual([c for _, c, _, _ in sim.calls[4:]], sum(plan["design"]["blocks"], []))
            self.assertEqual(len((root / "sessions.csv").read_text().splitlines()), 17)
            self.assertEqual(len((root / "flights.csv").read_text().splitlines()), 17)
            self.assertEqual(json.loads((root / "report.json").read_text()), report)
            comparison = next(r for r in report["comparisons"] if r["case"] == "abi" and r["reference"] == "rust")
            self.assertAlmostEqual(comparison["fps_pct"], -100 / 3)
            self.assertEqual(comparison["fps_pct"], comparison["fps_pct_lo"])
            self.assertEqual(comparison["fps_pct"], comparison["fps_pct_hi"])

            # One changed preflight output must invalidate even intact measured launches.
            abi_i = plan["design"]["preflight"].index("abi") + 1
            folder = root / "preflight" / f"{abi_i:02}-abi-8"
            sample = folder / "flight-2.json"
            good_raw = sample.read_bytes()
            raw = json.loads(good_raw)
            raw["native_frame"]["queries"][0][2] += 1
            write(sample, raw)
            with self.assertRaises(ValueError):
                bench.analyze(root, plan)
            sample.write_bytes(good_raw)
            for key, value in (("frame_ms", float("nan")), ("ticks_ns", float("inf"))):
                altered = json.loads(good_raw)
                seq = altered["frame_ms"] if key == "frame_ms" else altered["native_frame"][key]
                seq[-1] = value
                write(sample, altered)
                with self.subTest(key=key), self.assertRaises(ValueError):
                    bench.analyze(root, plan)
            sample.write_bytes(good_raw)
            log = folder / "client.log"
            good_log = log.read_text()
            log.write_text(good_log + "\nnative module fixture stopped: failed")
            with self.assertRaises(ValueError):
                bench.analyze(root, plan)
            log.write_text(good_log)
            session = folder / "session.json"
            good_session = session.read_bytes()
            for change in ("artifact", "load", "duration", "day", "command", "start"):
                meta = json.loads(good_session)
                lap = meta["laps"][2]
                if change == "artifact":
                    meta["c"] = "f" * 64
                elif change == "load":
                    lap["load"][0]["compilers"] = 1
                elif change == "duration":
                    lap["load"][1]["mono_ns"] = lap["load"][0]["mono_ns"] + 1
                elif change == "day":
                    lap["day"] += 1
                elif change == "command":
                    lap["command"] = bench.PATH.replace(" 4 32", " 1 32")
                else:
                    meta["start"] = [4, 5, 6]
                write(session, meta)
                with self.subTest(change=change), self.assertRaises(ValueError):
                    bench.analyze(root, plan)
            session.write_bytes(good_session)
            plan["design"]["parity_margin_pct"] = 90
            with self.assertRaises(ValueError):
                bench.analyze(root, plan)

    def test_game_homes_are_isolated(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {
            "SystemRoot": "example-windows", "HORIZON_HOME": "never-read-real-home",
            "HORIZON_EXPERIMENTAL_NATIVE_C": "unwanted-package", "TOKEN": "do-not-pass",
        }, clear=True):
            folder = Path(tmp)
            env = isolated_env(folder, {"HORIZON_FRAME_WASM": "1"})
            for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                        "HORIZON_LAUNCHER_TRASH", "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP",
                        "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "USERPROFILE", "CARGO_HOME", "RUSTUP_HOME"):
                self.assertEqual(Path(env[key]).parent, folder)
                self.assertTrue(Path(env[key]).is_dir())
            self.assertNotIn("TOKEN", env)
            self.assertNotIn("HORIZON_EXPERIMENTAL_NATIVE_C", env)
            self.assertEqual(env["HORIZON_FRAME_WASM"], "1")

    def test_build_rust_selects_the_dedicated_comparator(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = Path(build_rust.__file__).resolve().parent
            (root / "frame-exe").mkdir()
            (root / "logs").mkdir()
            (root / "frame-exe/revision.txt").write_text("a" * 40)
            write(root / "logs/frame-events.jsonl", dict(reason="compiler-artifact",
                  target={"name": "mod_api"}, filenames=[str(root / "libmod_api.rlib")]))
            libdir = root / "stdlib"
            libdir.mkdir()

            def compiler_output(args, **kwargs):
                return "release: 1.test\n" if args == ["rustc", "-vV"] else str(libdir)

            def link(args, *, env, check):
                response = Path(args[1][1:]).read_text().splitlines()
                self.assertIn(str(source / "abi_pinned.rs"), response)
                self.assertIn("lto=thin", response)
                self.assertIn("-Zdylib-lto", response)
                self.assertEqual(env["FRAME_IDENTITY"], "a" * 40 + " fixture 1.0.0 1.test")
                self.assertTrue(check)
                Path(response[-1]).write_bytes(b"synthetic local linker output")

            with patch.object(sys, "argv", ["build_rust.py", str(root), "--abi-workload"]):
                with patch.object(build_rust.subprocess, "check_output", side_effect=compiler_output):
                    with self.assertRaisesRegex(ValueError, "requires the release"):
                        build_rust.main()
            with patch.object(sys, "argv", ["build_rust.py", str(root), "--release", "--abi-workload"]):
                with patch.object(build_rust.subprocess, "check_output", side_effect=compiler_output), patch.object(
                    build_rust.subprocess, "run", side_effect=link
                ):
                    build_rust.main()
            out = root / "frame-rust"
            build = json.loads((out / "fixture-build.json").read_bytes())
            self.assertEqual(build["mode"], "abi-full-game")
            self.assertEqual(build["binary"], sha(out / "fixture.dll"))
            self.assertEqual(build["workload"], sha(source / "abi_workload.rs"))
            self.assertEqual(sha(out / "horizon-native-mods/fixture/src/abi_workload.rs"), build["workload"])

    def test_build_artifact_provenance(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            target = base / "build"
            r = target / "frame-rust"
            ex = target / "frame-exe"
            manifest = r / "horizon-native-mods/fixture/horizon-mod.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text("test")
            ex.mkdir()
            (target / bench.CLIENT_EXE).write_bytes(b"client")
            revision = "a" * 40
            (ex / "revision.txt").write_text(revision)
            (r / "fixture.dll").write_bytes(b"Rust")
            digest = sha(r / "fixture.dll")
            write(r / "native-mods.json", {"libraries": [dict(file="fixture.dll", mod="fixture", sha256=digest,
                                                            identity=revision + " fixture 1.0.0 compiler")]})
            src = Path(bench.__file__).resolve().parent
            write(r / "fixture-build.json", dict(mode="abi-full-game", revision=revision, binary=digest,
                                                  lto="thin", release="1.test", source=sha(src / "abi_pinned.rs"),
                                                  workload=sha(src / "abi_workload.rs")))
            package = base / bench.PACKAGE
            package.mkdir()
            (package / "mod.dll").write_bytes(b"ABI")
            (package / "native-c.toml").write_bytes((build_abi.REPO / build_abi.MANIFEST).read_bytes())
            binary = sha(package / "mod.dll")
            write(package / "native-bridge.json", dict(version=1, target=build_abi.TARGET, sha256=binary))
            provenance = dict(mode=build_abi.MODE, profile="release", target=build_abi.TARGET,
                              revision=revision, release="1.test", binary=binary,
                              **build_abi.sources(build_abi.REPO))
            record = package / "fixture-build.json"
            write(record, provenance)
            found = bench.artifacts(base, target)
            self.assertEqual(found["rust"], digest)
            self.assertEqual(found["c"], sha(package / "mod.dll"))
            self.assertEqual(found["abi_build"], sha(record))
            for key, value in (("revision", "f" * 40), ("guest", "f" * 64),
                               ("manifest", "f" * 64), ("workload", "f" * 64),
                               ("binary", "f" * 64), ("profile", "debug"),
                               ("target", "aarch64-pc-windows-msvc"), ("release", "1.other")):
                write(record, {**provenance, key: value})
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, "wrong ABI benchmark fixture"):
                    bench.artifacts(base, target)
            write(record, provenance)
            (r / "fixture.dll").write_bytes(b"changed")
            with self.assertRaises(ValueError):
                bench.artifacts(base, target)


if __name__ == "__main__":
    unittest.main()
