#!/usr/bin/env python3
"""Run a trusted, ready-made .hmod pack in an isolated rendered Horizon world.

No installation, build, download, or existing player save is involved. Output
contains a numeric report and CSV; source identity, logs, and saves stay private.
"""
import argparse
import csv
import json
import math
import os
from pathlib import Path
import re
import shutil
import socket
import statistics
import subprocess
import sys
import time
import tomllib
import zipfile

try:
    from . import lab, perf_bench
except ImportError:
    import lab
    import perf_bench


MIB = 2**20
FRAME_LIMIT = 2**20  # FrameStats::LIMIT (a full buffer is not a complete interval).
FIELDS = ("elapsed_s", "rss_mib", "game_frames", "game_ticks", "gpu_reserved_mib",
          "admitted_packages", "window_frames", "window_frame_seconds", "fps",
          "p50_ms", "p95_ms", "p99_ms", "observed_ticks_per_s")


class RunFailure(Exception):
    """A shareable failure code; keep potentially identifying details private."""

    def __init__(self, code, detail=""):
        super().__init__(detail or code)
        self.code = code


def positive_seconds(text):
    value = float(text)
    if not math.isfinite(value) or not 0 < value <= 86400:
        raise argparse.ArgumentTypeError("seconds must be finite, > 0 and <= 86400")
    return value


def manifest(path):
    # Read the small identity record only, not any bundled source or game content.
    with zipfile.ZipFile(path) as archive:
        entries = [i for i in archive.infolist() if i.filename == "horizon-mod.toml"]
        if len(entries) != 1 or entries[0].file_size > 1024 * 1024:
            raise ValueError("package must contain one small horizon-mod.toml")
        data = tomllib.loads(archive.read(entries[0]).decode("utf-8"))
    for field in ("id", "version"):
        if not isinstance(data.get(field), str) or not data[field] or any(c.isspace() for c in data[field]):
            raise ValueError("package requires a nonempty mod ID and version")
    if any(key in data for key in ("native", "internals", "jar", "builtin")):
        raise ValueError("only precompiled ABI, WASM and content .hmods are supported; no pinned/source builds")
    if "abi" in data and ("wasm" in data or not isinstance(data["abi"], dict)):
        raise ValueError("an ABI package must not also declare a different code route")
    return dict(id=data["id"], version=data["version"],
                route="abi" if "abi" in data else "wasm" if "wasm" in data else "content")


def stage_pack(paths, private):
    rows = []
    for i, source in enumerate(paths, 1):
        target = private / "inputs" / f"{i:04}.hmod"
        target.parent.mkdir(exist_ok=True)
        before = lab.digest(source, "sha256")
        shutil.copyfile(source, target)
        if lab.digest(target, "sha256") != before:
            raise RunFailure("input_changed", f"package {i} changed during staging")
        try:
            identity = manifest(target)
        except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
            raise RunFailure("invalid_pack", f"package {i}: {error}") from error
        rows.append(dict(identity, index=i, sha256=before, source=source, staged=target))
    if len({row["id"] for row in rows}) != len(rows):
        raise RunFailure("invalid_pack", "duplicate mod IDs")
    return rows


def inputs_unchanged(rows):
    return all(lab.digest(row[k], "sha256") == row["sha256"]
               for row in rows for k in ("staged", "source"))


def game_environment(private, rows):
    # Do not inherit another mod pack, credentials, player homes, or user Cargo configuration.
    keys = ("PATH", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "LANG", "LC_ALL",
            "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "XDG_RUNTIME_DIR", "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "DRI_PRIME")
    env = {k: os.environ[k] for k in keys if k in os.environ}
    for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                "XDG_CACHE_HOME", "XDG_STATE_HOME", "HOME", "USERPROFILE", "APPDATA",
                "LOCALAPPDATA", "TEMP", "TMP", "CARGO_HOME", "RUSTUP_HOME"):
        folder = private / "homes" / key
        folder.mkdir(parents=True, exist_ok=False)
        env[key] = str(folder)
    game_env = lab.game_env(env)
    abi = [str(row["staged"]) for row in rows if row["route"] == "abi"]
    if any(os.pathsep in path for path in abi):
        raise RunFailure("invalid_pack", "scratch path contains the platform's path separator")
    game_env["HORIZON_EXPERIMENTAL_NATIVE_C"] = os.pathsep.join(abi)
    game_env["RUST_LOG"] = "info"
    return game_env


def request(endpoint, command, timeout):
    # A socket's timeout applies to each read, not the whole JSON line. Bound
    # connect, authentication, send and response together so a trickling child
    # cannot extend the command (including quit) forever.
    deadline = time.monotonic() + timeout

    def remaining():
        left = deadline - time.monotonic()
        if left <= 0:
            raise TimeoutError("control command exceeded its deadline")
        return left

    address = json.loads(endpoint.read_text(encoding="utf-8"))
    if not isinstance(address, dict):
        raise ValueError("invalid private control endpoint")
    port, token = address.get("port"), address.get("token")
    if (type(port) is not int or not 1 <= port <= 65535
            or not isinstance(token, str) or not re.fullmatch(r"[0-9a-fA-F]{32}", token)):
        raise ValueError("invalid private control endpoint")
    with socket.create_connection(("127.0.0.1", port), timeout=remaining()) as conn:
        def exchange(line):
            conn.settimeout(remaining())
            conn.sendall((line + "\n").encode())
            raw = bytearray()
            while len(raw) <= 4 * MIB:
                conn.settimeout(remaining())
                chunk = conn.recv(min(65536, 4 * MIB + 1 - len(raw)))
                if not chunk:
                    break
                raw.extend(chunk)
                if b"\n" in chunk:
                    break
            if not raw.endswith(b"\n") or len(raw) > 4 * MIB:
                raise OSError("incomplete or oversized control reply")
            reply = json.loads(raw)
            if not isinstance(reply, dict):
                raise RunFailure("control_invalid", f"{command}: reply is not an object")
            if "error" in reply:
                raise RunFailure("control_rejected", f"{command}: {reply}")
            return reply
        if exchange("auth " + token).get("ok") is not True:
            raise RunFailure("control_rejected", "control authentication failed")
        return exchange(command)


class LogScan:
    """Incremental scan of private stdout and game log; never include lines in a public report."""

    def __init__(self, files):
        self.offsets = dict.fromkeys(files, 0)
        self.loaded = set()
        self.stopped = set()
        self.crash = False

    def read(self):
        for path, offset in self.offsets.items():
            if not path.is_file():
                continue
            with path.open("rb") as log:
                log.seek(offset if offset <= path.stat().st_size else 0)
                while True:
                    line = log.readline()
                    if not line.endswith(b"\n"):
                        break
                    self.offsets[path] = log.tell()
                    self.loaded.update(re.findall(rb"generated-native id=([^\s]+)\s", line))
                    self.stopped.update(re.findall(rb"native module ([^\s]+) stopped:", line))
                    self.crash |= b"Horizon: crash report saved to " in line


def check_pack(call, rows, logs):
    data = call("observe --fields mods").get("data")
    mods = data.get("mods") if isinstance(data, dict) else None
    if not isinstance(mods, list):
        raise RunFailure("control_invalid", "missing mod inventory")
    logs.read()
    for row in rows:
        found = [m for m in mods if isinstance(m, dict) and m.get("id") == row["id"]]
        if row["id"].encode() in logs.stopped:
            raise RunFailure("mod_stopped", f"package {row['index']} stopped")
        if (len(found) != 1 or found[0].get("version") != row["version"]
                or found[0].get("enabled") is not True or found[0].get("refused") is not False
                or (row["route"] != "content" and found[0].get("code") is not True)):
            raise RunFailure("mod_not_admitted", f"package {row['index']} absent, refused, disabled or wrong version")
        if row["route"] == "abi" and row["id"].encode() not in logs.loaded:
            raise RunFailure("mod_not_admitted", f"package {row['index']} never logged ABI load")


def still_running(process):
    if process.poll() is not None:
        raise RunFailure("unexpected_exit")


def wait_until(process, deadline):
    remaining = deadline - time.monotonic()
    if remaining > 0:
        try:
            process.wait(timeout=remaining)
        except subprocess.TimeoutExpired:
            pass
    still_running(process)


def await_ready(process, endpoint, startup_timeout, control_timeout):
    deadline = time.monotonic() + startup_timeout
    while time.monotonic() < deadline:
        still_running(process)
        try:
            status = request(endpoint, "status", min(control_timeout, max(.05, deadline - time.monotonic())))
            frames = status.get("frames")
            if type(frames) is not int or frames < 0:
                raise RunFailure("control_invalid", "invalid startup frame counter")
            if (status.get("player") is not None and status.get("renderer") is not None
                    and frames > 0 and status.get("terrain_loading") is False):
                return status
        except (OSError, ValueError):
            pass  # Endpoint file is created during launch.
        wait_until(process, min(deadline, time.monotonic() + .25))
    raise RunFailure("startup_timeout")


def sample(process, status, elapsed, admitted, stats=None, previous=None):
    still_running(process)
    rss = perf_bench.rss_bytes(process.pid)
    still_running(process)
    if rss is None or rss <= 0:
        raise RunFailure("memory_unavailable")
    for field in ("ticks", "frames"):
        if type(status.get(field)) is not int or status[field] < 0:
            raise RunFailure("control_invalid", "invalid game counters")
    if status.get("player") is None or not isinstance(status.get("renderer"), dict):
        raise RunFailure("world_not_running")
    gpu = status["renderer"].get("gpu_reserved_bytes")
    row = dict(elapsed_s=elapsed, rss_mib=rss / MIB, game_ticks=status["ticks"],
               game_frames=status["frames"], admitted_packages=admitted,
               gpu_reserved_mib=gpu / MIB if type(gpu) is int and gpu >= 0 else None)
    if stats is not None:
        if (row["game_ticks"] <= previous["game_ticks"]
                or row["game_frames"] <= previous["game_frames"]):
            raise RunFailure("world_stalled")
        frames = stats.get("frames")
        if type(frames) is not int or not 0 < frames < FRAME_LIMIT:
            raise RunFailure("frame_stats_invalid", "empty or full frame-stat buffer")
        numbers = [stats.get(key) for key in ("seconds", "avg_fps", "p50_ms", "p95_ms", "p99_ms")]
        if any(type(n) not in (int, float) or not math.isfinite(n) or n <= 0 for n in numbers):
            raise RunFailure("frame_stats_invalid")
        seconds, fps, p50, p95, p99 = numbers
        if not math.isclose(frames / seconds, fps, rel_tol=.001) or not p50 <= p95 <= p99:
            raise RunFailure("frame_stats_invalid")
        row.update(window_frames=frames, window_frame_seconds=seconds, fps=fps,
                   p50_ms=p50, p95_ms=p95, p99_ms=p99,
                   observed_ticks_per_s=(row["game_ticks"] - previous["game_ticks"])
                   / (elapsed - previous["elapsed_s"]))
    return row


def summaries(rows):
    if not rows:
        return {"memory": None, "performance": None, "sample_count": 0, "elapsed_s": 0}
    rss = [r["rss_mib"] for r in rows]
    times = [r["elapsed_s"] / 3600 for r in rows]
    slope = statistics.linear_regression(times, rss).slope if len(rows) >= 3 and len(set(times)) > 1 else None
    windows = [r for r in rows if r.get("window_frames")]
    return dict(
        sample_count=len(rows), elapsed_s=rows[-1]["elapsed_s"],
        memory=dict(first_rss_mib=rss[0], last_rss_mib=rss[-1], peak_sampled_rss_mib=max(rss),
                    change_rss_mib=rss[-1] - rss[0], descriptive_rss_mib_per_hour=slope),
        performance=(dict(windows=len(windows),
                          fps=sum(r["window_frames"] for r in windows) /
                          sum(r["window_frame_seconds"] for r in windows),
                          min_window_fps=min(r["fps"] for r in windows),
                          max_window_p99_ms=max(r["p99_ms"] for r in windows))
                     if windows else None))


def write_report(root, report):
    # A killed supervisor leaves the latest complete JSON snapshot, marked incomplete.
    pending = root / "report.json.tmp"
    pending.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    pending.replace(root / "report.json")


def settle_exit(process, grace):
    """A broken socket often precedes the actual process exit by milliseconds."""
    if process is None:
        return False
    try:
        process.wait(timeout=grace)
        return True
    except subprocess.TimeoutExpired:
        return False


def stop(process, endpoint, control_timeout, quit_timeout):
    if process.poll() is not None:
        return "already_exited"
    try:
        if request(endpoint, "quit", min(control_timeout, quit_timeout)).get("ok") is not True:
            raise RunFailure("control_rejected", "quit reply not acknowledged")
        process.wait(timeout=quit_timeout)
        return "graceful"
    except (OSError, ValueError, RunFailure, subprocess.TimeoutExpired):
        if settle_exit(process, min(.5, quit_timeout)):
            return "exit_without_quit_reply"
        process.terminate()
        try:
            process.wait(timeout=5)
            return "terminated"
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            return "killed"


def run(args, executable=None):
    """An optional executable prefix lets the tests drive this exact supervisor with a live fixture."""
    root = args.out.resolve()
    if root.is_relative_to(Path(lab.ROOT).resolve()):
        raise ValueError("use a fresh output folder outside the repository")
    if root.is_relative_to(args.resources):
        raise ValueError("output must not be inside the prepared resources")
    root.mkdir(mode=0o700, parents=True, exist_ok=False)
    private = root / "private"
    private.mkdir(mode=0o700)
    rows, samples = [], []
    process = None
    exe_digest = None
    endpoint = private / "control.json"
    console = private / "console.log"
    home = private / "homes/HORIZON_HOME"
    game = private / "game"
    game.mkdir()
    logs = LogScan([console, home / "logs/latest.log"])
    report = dict(schema=1, outcome="incomplete", requested_s=args.duration_seconds,
                  sample_interval_s=args.sample_seconds, package_count=len(args.package),
                  packages_by_route=None, startup_s=None, exit_code=None, cleanup=None,
                  crash_reports=0, inputs_unchanged=None, seed=args.seed,
                  viewport=[args.width, args.height], render_distance=args.render_distance)
    report.update(summaries(samples))
    write_report(root, report)
    with (root / "samples.csv").open("w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(handle, fieldnames=FIELDS)
        writer.writeheader()
        handle.flush()

        def record(row):
            samples.append(row)
            writer.writerow(row)
            handle.flush()
            # Keep a cheap partial snapshot; calculate regression and weighted
            # frame summary once, when the run exits.
            old = report["memory"]
            rss = row["rss_mib"]
            report.update(sample_count=len(samples), elapsed_s=row["elapsed_s"],
                          memory=dict(first_rss_mib=samples[0]["rss_mib"],
                                      last_rss_mib=rss,
                                      peak_sampled_rss_mib=max(rss, old["peak_sampled_rss_mib"] if old else rss),
                                      change_rss_mib=rss - samples[0]["rss_mib"],
                                      descriptive_rss_mib_per_hour=None))
            write_report(root, report)

        def call(command):
            still_running(process)
            return request(endpoint, command, args.control_timeout)

        try:
            rows = stage_pack(args.package, private)
            if not any(r["route"] == "abi" for r in rows):
                raise RunFailure("invalid_pack", "at least one precompiled ABI package is required")
            report["packages_by_route"] = {route: sum(r["route"] == route for r in rows)
                                           for route in ("abi", "wasm", "content")}
            exe_digest = lab.digest(args.game, "sha256")
            lab.write_json(private / "inputs.json", {
                "game_sha256": exe_digest,
                "packages": [{k: r[k] for k in ("index", "id", "version", "route", "sha256")} for r in rows]})
            env = game_environment(private, rows)
            command = [*(executable or [str(args.game)]), "--game-dir", str(game),
                       "--resources", str(args.resources), "--offscreen", "--no-pause",
                       "--width", str(args.width), "--height", str(args.height),
                       "--render-distance", str(args.render_distance), "--world", "AbiSoak",
                       "--creative", "--seed", str(args.seed), "--control-socket", str(endpoint),
                       "--no-experimental-warning"]
            for row in rows:
                if row["route"] != "abi":
                    command.extend(["--dev-mod", str(row["staged"])])
            with console.open("wb") as log:
                launch_started = time.monotonic()
                process = subprocess.Popen(command, cwd=game, env=env, stdin=subprocess.DEVNULL,
                                           stdout=log, stderr=subprocess.STDOUT,
                                           creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
            status = await_ready(process, endpoint, args.startup_timeout, args.control_timeout)
            check_pack(call, rows, logs)
            report["startup_s"] = time.monotonic() - launch_started
            call("stats reset")
            status = call("status")
            begin = time.monotonic()
            record(sample(process, status, 0, len(rows)))
            period = args.duration_seconds / math.ceil(args.duration_seconds / args.sample_seconds)
            while True:
                previous_s = samples[-1]["elapsed_s"]
                remaining = args.duration_seconds - previous_s
                # Fold the short tail into the last interval instead of asking
                # for a near-zero final frame/tick window because of clock drift.
                step = remaining if len(samples) > 1 and remaining <= 1.5 * period else period
                deadline = begin + previous_s + step
                wait_until(process, deadline)
                stats = call("stats reset")
                status = call("status")
                now = time.monotonic()
                check_pack(call, rows, logs)
                record(sample(process, status, now - begin, len(rows), stats, samples[-1]))
                if now >= begin + args.duration_seconds:
                    break
            report["outcome"] = "complete" if len(samples) >= 3 else "insufficient_samples"
        except KeyboardInterrupt:
            report["outcome"] = "interrupted"
        except (RunFailure, OSError, ValueError, zipfile.BadZipFile) as error:
            # A timeout on a live process is not the same as an observed process exit.
            natural_exit = process is not None and (process.poll() is not None or (
                isinstance(error, OSError) and settle_exit(process, min(.5, args.control_timeout))))
            report["outcome"] = ("unexpected_exit" if natural_exit
                                 else error.code if isinstance(error, RunFailure)
                                 else "control_timeout" if isinstance(error, TimeoutError)
                                 else "control_or_io_failure")
            (private / "failure.txt").write_text(str(error) + "\n", encoding="utf-8")
        finally:
            if process is not None:
                try:
                    report["cleanup"] = stop(process, endpoint, args.control_timeout, args.quit_timeout)
                except OSError as error:
                    report["cleanup"] = "cleanup_failure"
                    (private / "cleanup-failure.txt").write_text(str(error) + "\n", encoding="utf-8")
                report["exit_code"] = process.returncode
                if report["outcome"] == "complete" and (report["cleanup"] != "graceful" or process.returncode != 0):
                    report["outcome"] = "shutdown_failure"
            logs.read()
            report["crash_reports"] = sum(p.is_file() for folder in (game, home)
                                          for p in (folder / "crash-reports").glob("*"))
            if logs.crash or report["crash_reports"] or (
                    report["outcome"] == "unexpected_exit" and (report["exit_code"] or 0) < 0):
                report["outcome"] = "crash"
            if report["outcome"] == "complete" and any(r["id"].encode() in logs.stopped for r in rows):
                report["outcome"] = "mod_stopped"
            if rows:
                try:
                    report["inputs_unchanged"] = inputs_unchanged(rows) and (
                        exe_digest is not None and lab.digest(args.game, "sha256") == exe_digest)
                except OSError:
                    report["inputs_unchanged"] = False
                if report["outcome"] == "complete" and not report["inputs_unchanged"]:
                    report["outcome"] = "input_changed"
            report.update(summaries(samples))
            write_report(root, report)
    print(json.dumps(report, allow_nan=False), flush=True)
    return 0 if report["outcome"] == "complete" else 130 if report["outcome"] == "interrupted" else 1


def main(argv=None, executable=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--game", type=Path, required=True, help="trusted Horizon client with generated-native enabled")
    parser.add_argument("--resources", type=Path, required=True, help="legitimately prepared, private game data")
    parser.add_argument("--package", type=Path, action="append", default=[], help="ready-made .hmod; repeat in load order")
    parser.add_argument("--pack", type=Path, help="directory of ready-made .hmods, ordered by name")
    parser.add_argument("--trust-native-code", action="store_true", help="packages execute with your own OS privileges")
    parser.add_argument("--out", type=Path, required=True, help="new private output directory outside the repository")
    parser.add_argument("--duration-seconds", type=positive_seconds, default=7200)
    parser.add_argument("--sample-seconds", type=positive_seconds, default=30)
    parser.add_argument("--startup-timeout", type=positive_seconds, default=600)
    parser.add_argument("--control-timeout", type=positive_seconds, default=15)
    parser.add_argument("--quit-timeout", type=positive_seconds, default=60)
    parser.add_argument("--seed", type=int, default=314159)
    parser.add_argument("--width", type=int, default=960)
    parser.add_argument("--height", type=int, default=540)
    parser.add_argument("--render-distance", type=int, default=4)
    args = parser.parse_args(argv)
    if args.pack and args.package:
        parser.error("choose --pack or repeated --package")
    if args.pack:
        args.package = sorted(args.pack.glob("*.hmod"))
    if not args.trust_native_code:
        parser.error("only run your trusted binaries; --trust-native-code is required")
    if not args.package or any(p.suffix.lower() != ".hmod" or not p.is_file() for p in args.package):
        parser.error("supply existing .hmod files")
    if not args.game.is_file() or not args.resources.is_dir():
        parser.error("supply an existing game executable and prepared resource directory")
    if not args.sample_seconds < args.duration_seconds or not .25 <= args.sample_seconds <= 600:
        parser.error("sample interval must be shorter than the run and between 0.25 and 600 seconds")
    if not 2 <= args.render_distance <= 128 or min(args.width, args.height) <= 0:
        parser.error("invalid render distance or viewport")
    args.game, args.resources = args.game.resolve(), args.resources.resolve()
    args.package = [p.resolve() for p in args.package]
    try:
        return run(args, executable)
    except (OSError, ValueError) as error:
        # Before a run can start (e.g. output already exists), never overwrite its result.
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
