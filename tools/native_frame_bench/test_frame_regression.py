"""Deterministic data and a fake control peer; never launch a game or fetch assets."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import frame_regression as bench


def flight(ms):
    n = round(4000 / ms)
    return {"frame_ms": [ms] * n, "frames": n, "seconds": n * ms / 1000,
            "avg_fps": -13}   # the decision never uses an FPS display or counter


def status():
    return {"player": {"position": [136.5, 93, 68.5]}, "yaw": -50.194, "pitch": 32,
            "screen": "playing", "creative": True, "dimension": "minecraft:overworld",
            "render_distance": 4, "day_time": 6000, "weather": {"raining": False, "thundering": False},
            "target": None, "not_drawn": None, "terrain_loading": False,
            "renderer": {"backend": "Metal", "gpu": "model", "driver": "", "device_type": "integrated",
                         "present_mode": "Auto",
                         "size": [960, 540], "resolution_scale": 100, "dynamic_resolution": False,
                         "msaa_samples": 1, "drawn_sections": 23}}


MARKER = {"pos": [139, 92, 70], "block": "minecraft:gold_block",
          "state": "minecraft:gold_block", "loaded": True}


class Decision(unittest.TestCase):
    def test_clear_only_with_practical_margin_and_consistent_process_pairs(self):
        evidence = bench.decide([(10, 12)] * 7 + [(10, 8)])
        self.assertEqual(evidence["decision"], "clear_regression")
        self.assertEqual(evidence["one_sided_sign_p"], 9 / 256)
        self.assertEqual(evidence["median_paired_change_pct"], 20)
        self.assertEqual(bench.decide([(10, 12)] * 6 + [(10, 8)] * 2)["decision"], "inconclusive")

    def test_unchanged_fast_small_and_boundary_effects_do_not_fail(self):
        for before, after in ((10, 10), (10, 9), (2, 2.49), (20, 21), (10, 11), (2, 2.5)):
            with self.subTest(before=before, after=after):
                self.assertEqual(bench.decide([(before, after)] * 8)["decision"], "no_clear_regression")

    def test_imbalance_or_invalid_estimates_are_not_passes(self):
        for rows in ([(10, 12)] * 7, [(10, 12)] * 9, [(True, 1)] * 8,
                     [(1, float("inf"))] * 8, [(0, 2)] * 8):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                bench.decide(rows)

    def test_intervals_include_stalls_and_cross_check_actual_elapsed_time(self):
        data = {"frames": 100, "frame_ms": [35] * 95 + [135] * 5, "seconds": 4}
        self.assertEqual(bench.flight_stats(data), {"mean_ms": 40, "p95_ms": 35, "frames": 100})
        bad = [
            dict(data, frames=True), dict(data, frames=99), dict(data, seconds=3),
            dict(data, seconds=True), {"frames": 100, "frame_ms": [1] * 100, "seconds": .1},
            {"frames": 1, "frame_ms": [4000], "seconds": 4},
            *[dict(data, frame_ms=[v] + data["frame_ms"][1:]) for v in (0, -1, True, float("nan"))],
        ]
        for sample in bad:
            with self.subTest(sample=sample), self.assertRaises(ValueError):
                bench.flight_stats(sample)

    def test_warmup_and_laps_are_not_independent_replicates(self):
        laps = iter(flight(ms) for ms in (50, 80, 10, 11, 40))
        def peer(command):
            if command.startswith("fly "):
                return next(laps)
            if command == "status":
                return status()
            self.assertEqual(command, "block 139 92 70")
            return MARKER
        with patch.object(bench, "capture", return_value=None):
            _, point, raw = bench.trial(peer, Path("."), None)
        self.assertEqual(point["mean_ms"], 11)
        self.assertEqual([x[0] for x in raw], [10, 11, 40])

    def test_witness_requires_exact_ordered_sequence_from_complete_process(self):
        digest = "a" * 64
        startup = ["generated-native id=bridge_package package=private/probe.hmod sha256=" + digest + " entry_us=5",
                   "bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)",
                   "bridge_package: client_tick_post ran, entity 42 is None"]
        sequence = "bridge_package: flight_witness v1 sweeps=5 gates=15 sequence=123123123123123 incomplete=0"
        self.assertEqual(bench.callback_proof("\n".join(startup + [sequence]), digest, 5),
                         bench.hash_object(startup[1:] + [sequence]))
        invalid = [
            startup,  # stock first-tick-only probe, no sustained work
            startup + [sequence, sequence],
            [startup[0], startup[1], sequence, startup[2]],  # wrong lifecycle ordering
            startup + [sequence.replace("incomplete=0", "incomplete=1")],
            startup + [sequence.replace("123123123123123", "123123123123132")],
            startup + [sequence.replace("sweeps=5", "sweeps=4")],
            startup + [sequence.replace("gates=15", "gates=14")],
            startup + [sequence, "native module bridge_package stopped: late failure"],
        ]
        for lines in invalid:
            with self.subTest(lines=lines), self.assertRaises(bench.InvalidComparison) as failure:
                bench.callback_proof("\n".join(lines), digest, 5)
            self.assertEqual(failure.exception.reason, "scene_callback")

    def test_preformatted_markers_stay_exact_among_adjacent_game_diagnostics(self):
        digest = "a" * 64
        loaded = "generated-native id=bridge_package package=private/probe.hmod sha256=" + digest + " entry_us=5"
        setup = "bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)"
        tick = 'bridge_package: client_tick_post ran, entity 42 is Some("minecraft:pig")'
        witness = "bridge_package: flight_witness v1 sweeps=5 gates=15 sequence=123123123123123 incomplete=0"
        warning = 'native module bridge_package has no clipboard access: add "clipboard" to its manifest\'s capabilities'
        # Each guest marker's surrounding newlines separate it from a game
        # diagnostic that may itself not have finished a line.
        adjacent = loaded + "\n" + warning + "\n" + setup + "\n" + "game logging" + "\n" + tick + "\n\n" + witness + "\n"
        expected = bench.hash_object([setup, tick, witness])
        self.assertEqual(bench.callback_proof(adjacent, digest, 5), expected)
        for mode in ("NoHud", "AllHidden"):
            other = setup.replace("AllVisible", mode)
            self.assertEqual(bench.callback_proof(adjacent.replace(setup, other), digest, 5),
                             bench.hash_object([other, tick, witness]))

        # Reproduce the actual Linux #41 torn setup line; also ensure an
        # otherwise matching prefix/suffix or a torn first tick is not proof.
        corrupt = (
            adjacent.replace(setup, "bridge_package: client_setup ran, HUD was " + warning
                             + "\nAllVisible, clipboard (None, false)"),
            adjacent.replace("AllVisible", "AllVisibleHorizon: interleaved"),
            adjacent.replace(tick, "bridge_package: client_tick_post ran, entity 42 is NoneHorizon: interleaved"),
            adjacent.replace(tick, "bridge_package: client_tick_post ran, entity 42 is \n" + 'Some("minecraft:pig")'),
            adjacent.replace(witness, witness.replace("sequence=", "sequence=interleaved")),
        )
        for trace in corrupt:
            with self.subTest(trace=trace), self.assertRaises(bench.InvalidComparison) as failure:
                bench.callback_proof(trace, digest, 5)
            self.assertEqual(failure.exception.reason, "scene_callback")

    def test_wrong_scene_graphics_or_missing_world_stops_comparison(self):
        for key, value in (("day_time", 6001), ("terrain_loading", True), ("creative", False),
                           ("not_drawn", "suspended"), ("screen", "paused")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                bench.snapshot(lambda cmd: (dict(status(), **{key: value}) if cmd == "status" else MARKER))
        for field, val in (("size", [640, 360]), ("drawn_sections", 0), ("resolution_scale", 75),
                           ("device_type", "cpu")):
            actual = status()
            actual["renderer"][field] = val
            with self.subTest(field=field), self.assertRaises(ValueError):
                bench.snapshot(lambda cmd: actual if cmd == "status" else MARKER)
        with self.assertRaises(ValueError):
            bench.snapshot(lambda cmd: status() if cmd == "status" else dict(MARKER, block="minecraft:air"))


# A separate process for each synthetic game invocation speaks the real authenticated
# loopback protocol. It checks launch arguments, home isolation and fresh save
# contents. Fixed fake timings exercise the orchestration, not renderer performance.
def fake_client(side, fault, argv):
    import socket
    import shutil
    root = Path.cwd()
    package = Path(os.environ["HORIZON_EXPERIMENTAL_NATIVE_C"])
    assert all(Path(os.environ[k]).parent == root for k in (
        "HOME", "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "TMPDIR"))
    assert os.environ.get("HORIZON_NO_AUDIO") == "1" and os.environ.get("HORIZON_TELEMETRY_URL") == "off"
    assert "GITHUB_TOKEN" not in os.environ and "HORIZON_UNRELATED_SWITCH" not in os.environ
    if argv == ["--launch-api"]:
        print(json.dumps({"content": {"native_abi": {"target": "aarch64-apple-darwin", "bridge": [1]}}}))
        return
    game = Path(argv[argv.index("--game-dir") + 1])
    assert game == root / "game" and Path(argv[argv.index("--resources") + 1]).is_dir()
    assert "--offscreen" in argv and "--creative" in argv and "--no-pause" in argv
    assert [argv[argv.index("--" + k) + 1] for k in ("seed", "width", "height", "render-distance")] == [
        "314159", "960", "540", "4"]
    save = game / "saves/FrameTrial/level.dat"
    seed = root.name == "seed"
    if seed:
        save.parent.mkdir(parents=True)
        save.write_bytes(b"canonical world")
        (game / "options.txt").write_text("maxFps:120\nenableVsync:true\nrenderDistance:12\nsimulationDistance:12\n")
        (game / "horizon-graphics.txt").write_text("dynamicResolution:true\nresolutionScale:100\nframeGeneration:off\n")
    else:
        assert save.read_bytes() == b"canonical world"
        save.write_bytes(b"private session mutation")
        assert "simulationDistance:5" in (game / "options.txt").read_text()
        assert "enableVsync:false" in (game / "options.txt").read_text()
        assert "dynamicResolution:false" in (game / "horizon-graphics.txt").read_text()
    sha = hashlib.sha256(b"fixture library").hexdigest()
    print(f"generated-native id=bridge_package package={package} sha256={sha} entry_us=5", flush=True)
    print("bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)", flush=True)
    print("bridge_package: client_tick_post ran, entity 42 is " +
          ('Some("minecraft:pig")' if fault == "callback" else "None"), flush=True)
    lap = 0
    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen()
        Path(argv[argv.index("--control-socket") + 1]).write_text(
            json.dumps({"port": server.getsockname()[1], "token": "a" * 32}))
        while True:
            conn, _ = server.accept()
            with conn, conn.makefile("rwb", buffering=0) as sock:
                assert sock.readline().strip() == b"auth " + b"a"*32
                sock.write(b'{"ok":true}\n')
                cmd = sock.readline().decode().strip()
                if cmd == "status":
                    response = status()
                    if fault in ("retina", "changed_extent", "png_mismatch") or (fault == "mid_lap_extent" and lap > 2):
                        response["renderer"]["size"] = [1920, 1080]
                    if fault == "bad_ratio":
                        response["renderer"]["size"] = [1920, 540]
                    if fault == "renderer":
                        response["renderer"]["gpu"] = "different model"
                elif cmd == "block 139 92 70":
                    response = MARKER
                elif cmd.startswith("fly "):
                    assert cmd == "fly 112.5 93 48.5 136.5 93 68.5 4 32 raw"
                    lap += 1
                    after_ms = {"equal": 10, "mixed": 20 if int(root.name[:2]) % 2 else 8}.get(fault, 12) if side == "after" else 10
                    response = flight(50 if lap <= 2 else after_ms)
                    if fault == "short" and lap > 2:
                        response["frame_ms"].pop()
                    if fault == "transport" and lap > 2:
                        response = {"error": f"private peer diagnostic {root}"}
                elif cmd.startswith("screenshot "):
                    resource_dir = Path(argv[argv.index("--resources") + 1])
                    shutil.copyfile(resource_dir / ("retina.png" if fault in ("retina", "changed_extent") else "pixels.png"), cmd[11:])
                    response = {"ok": True}
                elif cmd == "quit" or cmd.startswith("chat /"):
                    response = {"ok": True}
                else:
                    raise AssertionError(cmd)
                sock.write(json.dumps(response).encode() + b"\n")
                if cmd == "quit":
                    # Actual completed fake flights, not a fixed count.
                    sweeps = 2 if fault == "partial_witness" else lap
                    assert lap == (2 if seed else 5)
                    sequence = "123" * sweeps
                    if fault == "wrong_sequence":
                        sequence = sequence[:-3] + "132"
                    line = (f"bridge_package: flight_witness v1 sweeps={sweeps} "
                            f"gates={3*sweeps} sequence={sequence} incomplete=0")
                    if fault not in ("missing_witness", "seed_missing_witness"):
                        print(line, flush=True)
                    if fault == "duplicate_witness":
                        print(line, flush=True)
                    if fault == "late_stopped":
                        print("native module bridge_package stopped: fake late failure", flush=True)
                    return


class Controller(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.resources = self.root / "prepared"
        self.resources.mkdir()
        # Half black, half white: known detail. No game image leaves the runner.
        pixels = (b"\x00" * 1440 + b"\xff" * 1440) * 540
        bench.pictures.write_png(self.resources / "pixels.png", bench.pictures.Image(960, 540, pixels))
        self.package = self.root / "probe.hmod"
        library = b"fixture library"
        with zipfile.ZipFile(self.package, "w") as z:
            z.writestr("horizon-mod.toml", bench.smoke.PROBE_MANIFEST.read_bytes())
            z.writestr("abi/aarch64-apple-darwin/mod.dylib", library)
            z.writestr("abi.json", json.dumps({"version": 1, "manifest_sha256": bench.smoke.digest(
                bench.smoke.PROBE_MANIFEST), "libraries": {"aarch64-apple-darwin": {
                    "sha256": hashlib.sha256(library).hexdigest()}}}))
        self.games = {}
        for side in ("before", "after"):
            self.games[side] = self.root / side
            self.games[side].write_text(side)
        self.scratch = self.root / "scratch"
        self.report = self.root / "aggregate.json"

    def invoke(self, fault=""):
        if fault in ("retina", "changed_extent"):
            pixels = (b"\x00" * 2880 + b"\xff" * 2880) * 1080
            bench.pictures.write_png(self.resources / "retina.png", bench.pictures.Image(1920, 1080, pixels))
        argv = ["--before-game", str(self.games["before"]), "--after-game", str(self.games["after"]),
                "--before-resources", str(self.resources), "--after-resources", str(self.resources),
                "--before-rev", "1" * 40, "--after-rev", "2" * 40, "--package", str(self.package),
                "--work", str(self.scratch), "--report", str(self.report)]
        real_popen = subprocess.Popen
        def invoke_fixture(args, **kwargs):
            side = Path(args[0]).name
            # Works without executable-script associations on Windows.
            return real_popen([sys.executable, "-B", __file__, "peer", side,
                               fault if side == "after" or fault in ("retina", "seed_missing_witness") else "", *args[1:]], **kwargs)
        public = io.StringIO()
        with patch.object(subprocess, "Popen", side_effect=invoke_fixture), \
             patch.dict(os.environ, {"GITHUB_TOKEN": "private", "HORIZON_UNRELATED_SWITCH": "1"}), \
             contextlib.redirect_stdout(public), contextlib.redirect_stderr(public):
            code = bench.main(argv)
        self.public = public.getvalue()
        self.assertNotIn(str(self.root), self.public)
        return code

    def test_16_separate_processes_balanced_order_and_public_evidence(self):
        code = self.invoke()
        self.assertEqual(code, 1, (self.scratch / "failure.txt").read_text()
                         if (self.scratch / "failure.txt").exists() else "")
        data = json.loads(self.report.read_bytes())
        self.assertEqual(data["decision"], "clear_regression")
        self.assertEqual(data["evidence"]["logical_render_size"], [960, 540])
        self.assertEqual(data["evidence"]["render_size"], [960, 540])
        self.assertEqual(data["evidence"]["witness_sweeps"], 5)
        self.assertEqual(data["evidence"]["witness_gates"], 15)
        witness = ["bridge_package: client_setup ran, HUD was AllVisible, clipboard (None, false)",
                   "bridge_package: client_tick_post ran, entity 42 is None",
                   "bridge_package: flight_witness v1 sweeps=5 gates=15 sequence=123123123123123 incomplete=0"]
        self.assertEqual(data["evidence"]["callbacks_sha256"], bench.hash_object(witness))
        self.assertEqual(data["primary"], "median of three lap mean offscreen rendered-frame intervals (ms) per process")
        self.assertEqual(data["pairs_over_margin"], 8)
        self.assertEqual([p["order"] for p in data["pairs"]], [["before", "after"], ["after", "before"]] * 4)
        self.assertTrue(all(p["before"]["mean_ms"] == 10 and p["after"]["mean_ms"] == 12 for p in data["pairs"]))
        self.assertEqual(len(list(self.scratch.glob("*-raw.json"))), 16)
        self.assertNotIn(str(self.root), self.report.read_text())
        self.assertNotIn("frame_ms", data)
        self.assertLess(self.report.stat().st_size, 65536)

    def test_unchanged_comparison_succeeds_with_distinct_result(self):
        self.assertEqual(self.invoke("equal"), 0)
        self.assertEqual(json.loads(self.report.read_bytes())["decision"], "no_clear_regression")

    def test_noisy_order_effect_is_reported_but_not_failed(self):
        self.assertEqual(self.invoke("mixed"), 0)
        result = json.loads(self.report.read_bytes())
        self.assertEqual(result["decision"], "inconclusive")
        self.assertEqual(result["pairs_over_margin"], 4)

    def test_retina_physical_pixels_are_reported_and_compared(self):
        self.assertEqual(self.invoke("retina"), 1)
        data = json.loads(self.report.read_bytes())
        self.assertEqual(data["decision"], "clear_regression")
        self.assertEqual(data["evidence"]["logical_render_size"], [960, 540])
        self.assertEqual(data["evidence"]["render_size"], [1920, 1080])
        self.assertEqual(len(data["pairs"]), 8)

    def test_two_allowed_extents_are_not_equivalent_work(self):
        self.assertEqual(self.invoke("changed_extent"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("unmatched control/renderer", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:renderer_extent\n")

    def test_mismatched_png_extent_is_invalid(self):
        # Both builds claim Retina, but the supplied image is still 1x.
        original = status()
        original["renderer"]["size"] = [1920, 1080]
        def peer(cmd):
            if cmd.startswith("fly "):
                return flight(10)
            if cmd == "status":
                return original
            if cmd.startswith("block "):
                return MARKER
            if cmd.startswith("screenshot "):
                Path(cmd[11:]).write_bytes((self.resources / "pixels.png").read_bytes())
                return {}
            self.fail(cmd)
        with self.assertRaisesRegex(ValueError, "bad rendered image dimensions"):
            bench.trial(peer, self.root, None)

    def test_bad_aspect_ratio_is_invalid(self):
        self.assertEqual(self.invoke("bad_ratio"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("unsupported physical render extent", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:renderer_extent\n")

    def test_extent_change_during_timed_flight_is_invalid(self):
        self.assertEqual(self.invoke("mid_lap_extent"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("scene changed during timed flight", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:renderer_extent\n")

    def test_measured_game_with_only_warmup_callbacks_is_invalid(self):
        self.assertEqual(self.invoke("partial_witness"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("incomplete or unmatched flight witness", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:scene_callback\n")

    def test_seed_game_also_requires_complete_witness(self):
        self.assertEqual(self.invoke("seed_missing_witness"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("missing or duplicate callback witness", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:scene_callback\n")

    def test_good_pixels_cannot_mask_a_late_native_module_stop(self):
        self.assertEqual(self.invoke("late_stopped"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("stopped", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:scene_callback\n")

    def test_mismatched_callback_is_invalid_with_no_publishable_report(self):
        self.assertEqual(self.invoke("callback"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("unmatched native callback", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:scene_callback\n")

    def test_other_adapter_is_not_a_performance_verdict(self):
        self.assertEqual(self.invoke("renderer"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("unmatched control", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:renderer_extent\n")

    def test_missing_samples_never_pass_as_no_regression(self):
        self.assertEqual(self.invoke("short"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("missing raw intervals", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:timing_intervals\n")

    def test_peer_transport_error_only_publishes_fixed_reason(self):
        self.assertEqual(self.invoke("transport"), 2)
        self.assertFalse(self.report.exists())
        self.assertIn("private peer diagnostic", (self.scratch / "failure.txt").read_text())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:transport\n")

    def test_timeout_does_not_publish_private_command_or_path(self):
        with patch.object(bench, "run", side_effect=subprocess.TimeoutExpired(["private", str(self.root)], 1)):
            self.assertEqual(self.invoke(), 2)
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:timeout\n")
        self.assertFalse(self.report.exists())

    def test_different_rendered_pixels_fail_before_timing(self):
        image = bench.pictures.Image(960, 540, (b"\xff" * 1440 + b"\x00" * 1440) * 540)
        other = self.root / "reversed.png"
        bench.pictures.write_png(other, image)
        semantic = bench.snapshot(lambda cmd: status() if cmd == "status" else MARKER)
        def peer(cmd):
            if cmd.startswith("fly "):
                return flight(10)
            if cmd == "status":
                return status()
            if cmd.startswith("block "):
                return MARKER
            if cmd.startswith("screenshot "):
                Path(cmd[11:]).write_bytes(other.read_bytes())
                return {}
            self.fail(cmd)
        original = bench.pictures.downscale(bench.pictures.read_png(self.resources / "pixels.png"))
        with self.assertRaisesRegex(ValueError, "unmatched rendered images"):
            bench.trial(peer, self.root, (semantic, original))

    def test_scratch_cannot_be_reused(self):
        self.scratch.mkdir()
        (self.scratch / "mine").write_text("retained")
        self.assertEqual(self.invoke(), 2)
        self.assertEqual((self.scratch / "mine").read_text(), "retained")
        self.assertFalse(self.report.exists())
        self.assertEqual(self.public, "FRAME_COMPARISON_INVALID:invalid_input\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["peer"]:
        fake_client(sys.argv[2], sys.argv[3], sys.argv[4:])
    else:
        unittest.main()
