"""Compare two release games on one host; no builds, downloads or uploads.

Exit 0: valid comparison, no clear slowdown (see decision). 1: clear slowdown.
2: invalid experiment, never a passing performance result. Fresh scratch only.
"""
import argparse
from contextlib import contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import struct
import subprocess
import sys
import time

from run import WORLD_SEED, request  # also makes the repo's tools importable
import native_abi_game_smoke as smoke
from shader_scenes import compare as pictures

# Eight *process pairs*, not thousands of autocorrelated frames. Reverse which
# build leads every other pair to balance order, startup and machine drift.
PAIRS, WARM, LAPS, SECONDS = 8, 2, 3, 4
SEED_SWEEPS = 2
RELATIVE, ABSOLUTE_MS = .10, .5
ORDER = (("before", "after"), ("after", "before")) * (PAIRS // 2)
FLIGHT = f"fly 112.5 93 48.5 136.5 93 68.5 {SECONDS} 32 raw"
END = [136.5, 93, 68.5]
LOGICAL_SIZE = [960, 540]
# The hidden offscreen window requests logical pixels but wgpu renders into
# physical pixels. The runner's standard and Retina 2x scales are comparable
# only within the same experiment; no arbitrary width/height or ratio changes.
PHYSICAL_SIZES = [LOGICAL_SIZE, [1920, 1080]]
MARKER = "139 92 70"
BLOCK = "minecraft:gold_block"
WORLD = "FrameTrial"
RENDERER = ("backend", "gpu", "driver", "device_type", "size", "present_mode", "msaa_samples",
            "resolution_scale", "dynamic_resolution")
HEX_REV = re.compile(r"[0-9a-f]{40}")


# Public failure markers are only these fixed codes; no exception text,
# paths, socket commands, process output, or mod output is published.
INVALID_REASONS = {"invalid_input", "renderer_extent", "scene_callback", "timing_intervals",
                   "timeout", "transport", "game_process", "internal"}


class InvalidComparison(ValueError):
    def __init__(self, message, reason):
        super().__init__(message)
        self.reason = reason


def check(condition, why, reason=None):
    if not condition:
        if reason is not None:
            raise InvalidComparison(why, reason)
        raise ValueError(why)


@contextmanager
def failure_stage(reason):
    try:
        yield
    except (InvalidComparison, TimeoutError, subprocess.TimeoutExpired):
        raise
    except Exception as err:
        raise InvalidComparison(str(err), reason) from err


def failure_code(err):
    if isinstance(err, InvalidComparison) and err.reason in INVALID_REASONS:
        return err.reason
    if isinstance(err, (TimeoutError, subprocess.TimeoutExpired)):
        return "timeout"
    if isinstance(err, subprocess.CalledProcessError):
        return "game_process"
    return "internal"


@failure_stage("transport")
def control(endpoint, cmd):
    return request(endpoint, cmd)


def hash_object(data):
    return hashlib.sha256(json.dumps(data, sort_keys=True, separators=(",", ":"),
                                     allow_nan=False).encode()).hexdigest()


def finite(value):
    return type(value) in (int, float) and math.isfinite(value)


@failure_stage("timing_intervals")
def flight_stats(data, *, warmup=False):
    times = data["frame_ms"]
    n = data["frames"]
    check(type(n) is int and n >= (1 if warmup else 32) and type(times) is list and len(times) == n,
          "missing raw intervals or insufficient rendered frames")
    check(all(finite(x) and x > 0 for x in times), "invalid raw interval")
    total_ms = math.fsum(times)
    seconds = total_ms / 1000
    check(finite(data["seconds"]) and math.isclose(seconds, data["seconds"], rel_tol=1e-6)
          and (warmup or SECONDS * .9 <= seconds <= SECONDS + max(.5, max(times) / 1000)),
          "flight intervals do not cover the requested duration")
    return {"mean_ms": total_ms / n,
            "p95_ms": sorted(times)[math.ceil(.95 * n) - 1], "frames": n}


@failure_stage("timing_intervals")
def decide(pairs):
    """One predeclared primary endpoint, with a one-sided paired sign test.

    Under independent pair signs with no median effect beyond the practical
    margin, P(>=7/8) = 9/256. Equal to the margin never counts as slow.
    """
    check(len(pairs) == PAIRS, "incomplete process pairs")
    excess, relative = [], []
    for before, after in pairs:
        check(all(finite(x) and x > 0 for x in (before, after)), "invalid process estimate")
        excess.append(after - max(before * (1 + RELATIVE), before + ABSOLUTE_MS))
        relative.append(after / before - 1)
    over = sum(x > 0 for x in excess)
    p = sum(math.comb(PAIRS, k) for k in range(over, PAIRS + 1)) / 2**PAIRS
    decision = ("clear_regression" if p <= .05 else
                "no_clear_regression" if over <= 1 else "inconclusive")
    return {"decision": decision, "pairs_over_margin": over, "one_sided_sign_p": p,
            "median_paired_change_pct": round(100 * statistics.median(relative), 4)}


def settled(call):
    # Initial terrain upload is outside the timing window. Do not vary the
    # measured lap count or retry timed flights to get a more favorable result.
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        state = call("status")
        if state["terrain_loading"] is False and state["renderer"]["drawn_sections"] > 0:
            return
        time.sleep(.25)
    raise InvalidComparison("terrain did not settle", "timeout")


@failure_stage("scene_callback")
def snapshot(call, backend=None):
    """Exact semantic outputs, not scheduler-dependent frame or mesh counts."""
    state = call("status")
    render = state["renderer"]
    block = call(f"block {MARKER}")
    extent = render["size"]
    check(type(extent) is list and all(type(v) is int for v in extent)
          and extent in PHYSICAL_SIZES, "unsupported physical render extent", "renderer_extent")
    check(state["player"]["position"] == END and state["pitch"] == 32
          and finite(state["yaw"]) and state["screen"] == "playing"
          and state["creative"] is True and state["dimension"] == "minecraft:overworld"
          and state["render_distance"] == 4 and state["day_time"] == 6000
          and state["weather"] == {"raining": False, "thundering": False}
          and state["terrain_loading"] is False and state["not_drawn"] is None
          and type(render["drawn_sections"]) is int and render["drawn_sections"] > 0
          and render["resolution_scale"] == 100
          and render["dynamic_resolution"] is False, "different or incomplete rendered world")
    check(block["pos"] == [139, 92, 70] and block["loaded"] is True and block["block"] == BLOCK
          and isinstance(block["state"], str) and block["state"], "missing known world block")
    check(all(isinstance(render[k], str) for k in ("backend", "gpu", "driver", "present_mode"))
          and render["backend"] and render["gpu"] and render["present_mode"]
          and render["device_type"] in ("integrated", "discrete", "virtual", "other")
          and (backend is None or render["backend"] == backend)
          and type(render["msaa_samples"]) is int and render["msaa_samples"] > 0,
          "missing active renderer identity", "renderer_extent")
    renderer = {k: render[k] for k in RENDERER}
    return {"size": extent, "renderer_sha256": hash_object(renderer),
            "sha256": hash_object({"renderer": renderer,
                        "position": END, "pitch": state["pitch"], "yaw": state["yaw"],
                        "block": block, "target": state["target"], "dimension": state["dimension"],
                        "day_time": state["day_time"], "weather": state["weather"],
                        "render_distance": state["render_distance"]})}


@failure_stage("renderer_extent")
def capture(call, folder, extent):
    # Off the clock. Check actual pixels, not just 'renderer exists'. Compare a
    # downscaled image because animations can be in different phases on real frames.
    path = folder / "endpoint.png"
    call(f"screenshot {path}")
    with path.open("rb") as img:
        header = img.read(24)
    check(path.stat().st_size <= 8 << 20 and len(header) == 24
          and header[:8] == pictures.SIGNATURE and header[12:16] == b"IHDR"
          and list(struct.unpack(">II", header[16:])) == extent, "bad rendered image dimensions")
    decoded = pictures.read_png(path)
    check([decoded.width, decoded.height] == extent, "decoded image extent mismatch")
    small = pictures.downscale(decoded)
    check(not pictures.flags(small), "blank or flat rendered image", "scene_callback")
    return small


def match_snapshot(current, expected, why):
    check(current["renderer_sha256"] == expected["renderer_sha256"], why, "renderer_extent")
    check(current == expected, why, "scene_callback")


@failure_stage("scene_callback")
def trial(call, folder, reference, backend=None):
    for _ in range(WARM):
        flight_stats(call(FLIGHT), warmup=True)
    settled(call)
    semantic = snapshot(call, backend)
    if reference is not None:
        match_snapshot(semantic, reference[0], "unmatched control/renderer outputs")
    image = capture(call, folder, semantic["size"])
    if reference is not None:
        # The existing shader-scene comparator's 10/255 mean-channel threshold.
        check(pictures.mean_difference(image, reference[1]) <= 10, "unmatched rendered images")
    raw, samples = [], []
    for _ in range(LAPS):
        result = call(FLIGHT)
        samples.append(flight_stats(result))
        match_snapshot(snapshot(call, backend), semantic, "scene changed during timed flight")
        raw.append(result["frame_ms"])
    row = {"mean_ms": statistics.median(x["mean_ms"] for x in samples),
           "p95_ms": statistics.median(x["p95_ms"] for x in samples),
           "frames": sum(x["frames"] for x in samples)}
    return (semantic, image), row, raw


@failure_stage("scene_callback")
def seed_commands(call):
    call(FLIGHT)  # Load the target region before placing the marker.
    settled(call)
    for cmd in ("gamerule spawn_mobs false", "gamerule spawn_monsters false",
                "gamerule advance_time false", "gamerule advance_weather false",
                "time set noon", "weather clear 1000000", f"setblock {MARKER} {BLOCK}"):
        call("chat /" + cmd)
    call(FLIGHT)
    check(call("status")["day_time"] == 6000 and call(f"block {MARKER}")["block"] == BLOCK,
          "seed save did not acquire the requested state")


def configure(seed, output):
    """Freeze one canonical save and both option files; never copy a game cache."""
    shutil.copytree(seed / "saves" / WORLD, output / "saves" / WORLD,
                    ignore=shutil.ignore_patterns("session.lock"))
    check((output / "saves" / WORLD / "level.dat").is_file(), "seed has no saved world")
    for name, fixed in [
        ("options.txt", {"maxFps": "260", "enableVsync": "false", "renderDistance": "4",
                         "simulationDistance": "5"}),
        ("horizon-graphics.txt", {"resolutionScale": "100", "dynamicResolution": "false",
                                  "frameGeneration": "off"}),
    ]:
        lines = (seed / name).read_text(encoding="utf-8").splitlines()
        for key, value in fixed.items():
            indices = [i for i, line in enumerate(lines) if line.startswith(key + ":")]
            check(len(indices) == 1, f"missing or ambiguous setting: {key}")
            lines[indices[0]] = key + ":" + value
        (output / name).write_text("\n".join(lines) + "\n", encoding="utf-8")


def tree_digest(root):
    return hash_object([(p.relative_to(root).as_posix(), smoke.digest(p))
                        for p in sorted(root.rglob("*")) if p.is_file()])


def env_for(folder, package):
    isolated = smoke.isolated_env(folder)
    # The benchmark has no use for runner credentials, workflow command files,
    # injected libraries, compiler or graphics overrides.
    keep = {"PATH", "SystemRoot", "WINDIR", "LANG", "LC_ALL", "TZ", "HOME", "USERPROFILE",
            "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR", "XDG_DATA_HOME",
            "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "RUST_MIN_STACK"}
    env = {k: v for k, v in isolated.items() if k in keep or k.startswith("HORIZON_")}
    env["HORIZON_EXPERIMENTAL_NATIVE_C"] = str(package)
    return env


@failure_stage("game_process")
def target_of(exe, folder, package):
    folder.mkdir(mode=0o700)
    api = subprocess.run([exe, "--launch-api"], capture_output=True, cwd=folder,
                         env=env_for(folder, package), check=True, timeout=60)
    native = smoke.release_train.smoke_report(api.stdout.decode())["content"]["native_abi"]
    check(native["target"] in smoke.TARGETS and type(native["bridge"]) is list
          and any(type(v) is int and v == 1 for v in native["bridge"]), "unsupported bridge")
    return native["target"]


@failure_stage("scene_callback")
def callback_proof(trace, library, expected_sweeps):
    # The shared stock manifest and setup/first tick remain checked. Crucially,
    # the dedicated fixture also samples actual host player position in each tick
    # callback, recording observed transitions through each flight's three gates.
    # Every warm and measured sweep must finish, in order, before client_stopping.
    smoke.evidence_from_log(trace, library)
    prefixes = ("bridge_package: client_setup ran,", "bridge_package: client_tick_post ran,",
                "bridge_package: flight_witness")
    lines = [s for s in trace.splitlines() if s.startswith(prefixes)]
    check(len(lines) == 3 and "panicked at" not in trace, "missing or duplicate callback witness")
    sequence = "123" * expected_sweeps
    expected = (f"bridge_package: flight_witness v1 sweeps={expected_sweeps} "
                f"gates={len(sequence)} sequence={sequence} incomplete=0")
    # A torn or contaminated startup marker must not become valid evidence
    # merely because it retained the prefix (or the clipboard suffix).
    setup = r"bridge_package: client_setup ran, HUD was (AllVisible|NoHud|AllHidden), clipboard \(None, false\)"
    tick = r'bridge_package: client_tick_post ran, entity 42 is (None|Some\("[a-z0-9_.-]+:[a-z0-9_./-]+"\))'
    check(re.fullmatch(setup, lines[0]) and re.fullmatch(tick, lines[1])
          and lines[2] == expected, "incomplete or unmatched flight witness")
    # Hash the actual verified messages, not synthesized counters. The shared
    # proof must be identical across measured processes; seed has two sweeps.
    return hash_object(lines)


@failure_stage("game_process")
def run_game(executable, resources, folder, package, library, action, *, expected_sweeps):
    # '.json' selects the game's authenticated loopback transport on macOS as
    # well as Windows. All absolute paths and raw output stay in private scratch.
    endpoint = folder / "control.json"
    game = folder / "game"
    game.mkdir(exist_ok=True)
    args = [executable, "--game-dir", game, "--resources", resources, "--offscreen",
            "--no-pause", "--width", str(LOGICAL_SIZE[0]), "--height", str(LOGICAL_SIZE[1]),
            "--render-distance", "4", "--world", WORLD, "--creative", "--seed",
            str(WORLD_SEED), "--control-socket", endpoint, "--no-experimental-warning"]
    log = folder / "game.log"
    with log.open("xb") as stream, subprocess.Popen(args, cwd=folder, env=env_for(folder, package),
            stdout=stream, stderr=subprocess.STDOUT) as child:
        try:
            deadline = time.monotonic() + 300
            while child.poll() is None and (left := deadline - time.monotonic()) > 0:
                if endpoint.is_file():
                    try:
                        state = request(endpoint, "status", timeout=min(left, 10))
                        if state.get("player") and state.get("renderer") and state["screen"] == "playing":
                            break
                    except (OSError, json.JSONDecodeError):
                        pass
                time.sleep(.25)
            else:
                raise InvalidComparison("game did not enter the world",
                                        "timeout" if child.poll() is None else "game_process")
            result = action(lambda cmd: control(endpoint, cmd))
            control(endpoint, "quit")
            check(child.wait(timeout=60) == 0, "game did not exit cleanly")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    trace = log.read_text(encoding="utf-8", errors="replace")
    return result, callback_proof(trace, library, expected_sweeps)


@failure_stage("invalid_input")
def run(args):
    sides = ("before", "after")
    revs = (args.before_rev, args.after_rev)
    check(all(HEX_REV.fullmatch(x) for x in revs), "expected full Git revisions")
    games = {s: getattr(args, s + "_game").resolve(strict=True) for s in sides}
    resources = {s: getattr(args, s + "_resources").resolve(strict=True) for s in sides}
    check(all(p.is_dir() for p in resources.values()), "expected prepared directories")
    root = args.work
    source = args.package.resolve(strict=True)
    package = root / "probe.hmod"
    check(os.pathsep not in str(package), "invalid package path")
    shutil.copyfile(source, package)
    target, other = [target_of(games[s], root / ("api-" + s), package) for s in sides]
    check(target == other, "mismatched native targets")
    library = smoke.library_digest(package, target)
    package_sha = smoke.digest(source)
    hashes = {s: smoke.digest(games[s]) for s in sides}
    check(smoke.digest(package) == package_sha, "package copy changed")
    seed = root / "seed"
    seed.mkdir(mode=0o700)
    run_game(games["before"], resources["before"], seed, package, library, seed_commands,
             expected_sweeps=SEED_SWEEPS)
    fixture = root / "fixture"
    configure(seed / "game", fixture)
    fixture_sha = tree_digest(fixture)
    shutil.rmtree(seed)  # only the fresh scratch this controller created
    backend = "Metal" if target.endswith("-apple-darwin") else None
    rows, reference, callbacks = [], None, None
    for index, order in enumerate(ORDER, 1):
        pair = {"pair": index, "order": list(order)}
        for side in order:
            folder = root / f"{index:02}-{side}"
            folder.mkdir(mode=0o700)
            shutil.copytree(fixture, folder / "game")
            check(tree_digest(folder / "game") == fixture_sha, "nonidentical starting save/options")
            (current, row, raw), proof = run_game(games[side], resources[side], folder, package, library,
                                                  lambda call: trial(call, folder, reference, backend),
                                                  expected_sweeps=WARM + LAPS)
            check(callbacks is None or callbacks == proof, "unmatched native callback outputs", "scene_callback")
            callbacks = proof
            if reference is None:
                reference = current
            pair[side] = row
            # Preserve raw frame intervals privately; discard per-process data/caches
            # so 16 fresh game homes do not fill a hosted runner.
            (root / (folder.name + "-raw.json")).write_text(json.dumps(raw), encoding="utf-8")
            shutil.rmtree(folder)
        rows.append(pair)
    check(hashes == {s: smoke.digest(games[s]) for s in sides}
          and smoke.digest(source) == smoke.digest(package) == package_sha,
          "executable or precompiled package changed")
    decision = decide([(p["before"]["mean_ms"], p["after"]["mean_ms"]) for p in rows])
    return {"schema": 1, "before_rev": revs[0], "after_rev": revs[1], **decision,
            "primary": "median of three lap mean offscreen rendered-frame intervals (ms) per process",
            "thresholds": {"relative_pct": 100 * RELATIVE, "absolute_ms": ABSOLUTE_MS,
                           "both_required": True, "one_sided_alpha": .05},
            "evidence": {"target": target, "game_sha256": hashes, "package_sha256": package_sha,
                         "library_sha256": library, "fixture_sha256": fixture_sha,
                         "scene_sha256": reference[0]["sha256"], "callbacks_sha256": callbacks,
                         "witness_sweeps": WARM + LAPS, "witness_gates": 3 * (WARM + LAPS),
                         "world_seed": WORLD_SEED, "logical_render_size": LOGICAL_SIZE,
                         "render_size": reference[0]["size"], "render_distance": 4,
                         "warmup_laps": WARM, "measured_laps": LAPS, "lap_seconds": SECONDS},
            "pairs": rows}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for arm in ("before", "after"):
        for key in ("game", "resources"):
            parser.add_argument(f"--{arm}-{key}", type=Path, required=True)
        parser.add_argument(f"--{arm}-rev", required=True)
    for key in ("package", "work", "report"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args(argv)
    args.work = args.work.resolve()
    private = None
    try:
        check(not args.report.exists() and not args.report.is_symlink(), "refusing existing report", "invalid_input")
        with failure_stage("invalid_input"):
            args.work.mkdir(mode=0o700)
        private = args.work / "failure.txt"
        report = run(args)
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(report, out, indent=2, allow_nan=False)
            out.write("\n")
        print(report["decision"])
        return int(report["decision"] == "clear_regression")
    except Exception as err:
        if private is not None:
            try:
                private.write_text(str(err), encoding="utf-8")
            except OSError:
                pass
        print("FRAME_COMPARISON_INVALID:" + failure_code(err), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
