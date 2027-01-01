"""Run the actual offscreen game with a precompiled bridge_package .hmod.

Prepare your own game resources beforehand. This tool downloads, builds and
uploads nothing; raw logs and the fresh world stay in a new private directory.
Only run a probe you built and trust: a native library has the game's rights.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import zipfile

import lab
import release_train

PROBE_MANIFEST = (Path(__file__).resolve().parents[1] /
                  "crates/horizon-mod-native-bridge/examples/shared/package.toml")
PROBE_ID = "bridge_package"
TARGETS = {
    "aarch64-apple-darwin": "mod.dylib",
    "x86_64-apple-darwin": "mod.dylib",
    "aarch64-unknown-linux-gnu": "mod.so",
    "x86_64-unknown-linux-gnu": "mod.so",
    "aarch64-pc-windows-msvc": "mod.dll",
    "x86_64-pc-windows-msvc": "mod.dll",
}
WORLD_FRAMES = 1500


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def library_digest(package, target):
    """Identify the exact compiled library expected in this game's load log."""
    with zipfile.ZipFile(package) as archive:
        if archive.getinfo("horizon-mod.toml").file_size != PROBE_MANIFEST.stat().st_size:
            raise ValueError("not the package_probe manifest")
        if archive.read("horizon-mod.toml") != PROBE_MANIFEST.read_bytes():
            raise ValueError("not the package_probe manifest")
        if archive.getinfo("abi.json").file_size > 64 << 10:
            raise ValueError("oversize ABI record")
        record = release_train.smoke_report(archive.read("abi.json").decode("utf-8"))
        if type(record.get("version")) is not int or record["version"] != 1:
            raise ValueError("unsupported ABI record")
        member = f"abi/{target}/{TARGETS[target]}"
        if not 0 < archive.getinfo(member).file_size <= 256 << 20:
            raise ValueError("invalid probe library size")
        with archive.open(member) as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        libraries = record.get("libraries")
        library = libraries.get(target) if isinstance(libraries, dict) else None
        if not isinstance(library, dict) or library.get("sha256") != actual:
            raise ValueError("probe library does not match its recorded SHA-256")
        if record.get("manifest_sha256") != digest(PROBE_MANIFEST):
            raise ValueError("probe manifest does not match its recorded SHA-256")
        return actual


def evidence_from_log(text, expected_library):
    """Prove that the exact packaged library loaded and both hooks returned.

    The load line contains a local path: retain the digest and time, not the path.
    A game can draw a world even if it refused this mod, so a successful render
    smoke report alone does not establish native ABI support.
    """
    lines = text.splitlines()
    # A guest can print its callback marker before the host validates its reply.
    # A later stop/refusal must not turn a rendered world into ABI success.
    failures = (f"native module {PROBE_ID} stopped:",
                f"Horizon: mod {PROBE_ID} not loaded:",
                f"Horizon: mod {PROBE_ID} content not loaded:",
                f"Horizon: mod load refused: {PROBE_ID}:")
    if any(marker in line for line in lines for marker in failures):
        raise ValueError("native ABI probe stopped or was refused")
    loaded = [(i, match) for i, line in enumerate(lines) if (match := re.fullmatch(
        r"generated-native id=bridge_package package=.+ sha256=([0-9a-f]{64}) entry_us=(\d+)", line))]
    setup = [i for i, line in enumerate(lines)
             if line.startswith(f"{PROBE_ID}: client_setup ran, HUD was ")
             and line.endswith(", clipboard (None, false)")]
    tick = [i for i, line in enumerate(lines)
            if line.startswith(f"{PROBE_ID}: client_tick_post ran, entity 42 is ")]
    if len(loaded) != 1 or loaded[0][1][1] != expected_library:
        raise ValueError("missing, duplicate or wrong native ABI library load")
    if len(setup) != 1 or len(tick) != 1 or not loaded[0][0] < setup[0] < tick[0]:
        raise ValueError("missing, duplicate or out-of-order probe callbacks")
    return {
        "load": f"generated-native id={PROBE_ID} sha256={expected_library} entry_us={loaded[0][1][2]}",
        "callbacks": [f"{PROBE_ID}: client_setup ran, clipboard (None, false)",
                      f"{PROBE_ID}: client_tick_post ran"],
    }


def isolated_env(root):
    # Do not inherit a real mod, game profile, telemetry endpoint, or testing
    # switches. Keep ordinary OS/graphics settings needed by the offscreen game.
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("HORIZON_")}
    for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME",
                "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "HOME", "USERPROFILE",
                "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR"):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    return lab.game_env(env, HORIZON_TELEMETRY_URL="off")


def run_smoke(game_command, package, resources, root, timeout):
    """Run a game command in a fresh directory and write evidence only on success."""
    executable = Path(game_command[0]).resolve(strict=True)
    command = [str(executable), *game_command[1:]]
    package = package.resolve(strict=True)
    resources = resources.resolve(strict=True)
    if not resources.is_dir():
        raise ValueError("expected a prepared resources directory")
    if timeout <= 0:
        raise ValueError("timeout must be positive")
    before_game = digest(executable)
    before_package = digest(package)
    root = root.resolve()
    # Never reopen an old run or accept an old smoke report as current evidence.
    root.mkdir(parents=True)
    env = isolated_env(root)
    game_dir = root / "game"
    game_dir.mkdir()
    staged = root / "probe.hmod"
    if os.pathsep in str(staged):
        raise ValueError("scratch path contains the native package path separator")
    shutil.copyfile(package, staged)
    if digest(staged) != before_package:
        raise ValueError("staging changed the native package")
    launch = subprocess.run([*command, "--launch-api"], cwd=root, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            text=True, encoding="utf-8", check=True, timeout=60)
    api = release_train.smoke_report(launch.stdout)
    content = api.get("content")
    native = content.get("native_abi") if isinstance(content, dict) else None
    target = native.get("target") if isinstance(native, dict) else None
    revisions = native.get("bridge") if isinstance(native, dict) else None
    if (not isinstance(target, str) or target not in TARGETS or
            not isinstance(revisions, list) or not any(type(n) is int and n == 1 for n in revisions)):
        raise ValueError("game does not advertise generated native ABI support")
    expected_library = library_digest(staged, target)
    env["HORIZON_EXPERIMENTAL_NATIVE_C"] = str(staged)
    report_path = root / "smoke.json"
    log_path = root / "game.log"
    with log_path.open("wb") as output:
        run = subprocess.run([
            *command, "--resources", str(resources), "--game-dir", str(game_dir),
            "--offscreen", "--world", "smoke", "--seed", "1", "--render-distance", "4",
            "--width", "640", "--height", "360", "--world-frames", str(WORLD_FRAMES),
            "--timeout-seconds", str(timeout), "--smoke-report", str(report_path),
        ], cwd=root, env=env, stdout=output, stderr=subprocess.STDOUT,
            timeout=timeout + 30)
    if run.returncode:
        raise ValueError(f"game exited {run.returncode}; inspect the private game.log")
    report = release_train.smoke_report(report_path.read_text(encoding="utf-8"))
    if problem := release_train.smoke_problem(report):
        raise ValueError(problem)
    proof = evidence_from_log(log_path.read_text(encoding="utf-8", errors="replace"),
                              expected_library)
    if digest(staged) != before_package or digest(package) != before_package:
        raise ValueError("package changed during the run")
    if digest(executable) != before_game:
        raise ValueError("game executable changed during the run")
    evidence = {
        "host": {"os": platform.system(), "machine": platform.machine()},
        "target": target,
        "native_bridge": 1,
        "game_sha256": before_game,
        "package_sha256_before": before_package,
        "package_sha256_after": digest(staged),
        "library_sha256": expected_library,
        "game_exit": run.returncode,
        "world": {name: report[name] for name in ("frames", "chunks", "meshed_sections", "player")},
        **proof,
    }
    (root / "evidence.json").write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")
    return evidence


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path, help="horizon-client built with generated-native")
    parser.add_argument("package", type=Path, help="prebuilt package_probe .hmod")
    parser.add_argument("resources", type=Path, help="private, already-prepared game resources")
    parser.add_argument("scratch", type=Path, help="new, non-existing local run directory")
    parser.add_argument("--timeout-seconds", type=int, default=600)
    args = parser.parse_args()
    try:
        evidence = run_smoke([str(args.game)], args.package, args.resources, args.scratch,
                             args.timeout_seconds)
    except (ValueError, OSError, subprocess.SubprocessError, KeyError, zipfile.BadZipFile) as exc:
        print(f"native ABI game smoke failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(evidence, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
