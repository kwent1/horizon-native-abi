"""Replay one generated native package, unchanged, in two different full game builds.

The root holds `resources/26.4.1` and the `herd` scene that `entities.py --populate` makes.
Each game folder holds `horizon-client.exe`, built with `generated-native-trace` and
`native-frame-bench`, `revision.txt` and `features.txt`, which names its Cargo features. The package comes from `tools/native_bridge.py stage`.
"""

import argparse
import json
from pathlib import Path
import re
import shutil
import time

from entities import PATH, herd, verify
from run import play, scene, sha

IMPORT = re.compile(r" ([\w:]+)#(\d+)=(\w*)")
SETTLE_SECONDS = 2
FAULTS = ("panicked at", "stopped at", "refusing native", "stopped its group")
SETUP = "Hooks::client_setup"
TICK = "Hooks::client_tick_post"
FRAME = "Hooks::render_frame"
OVERLAY = "ClientHost::debug_overlay_visible"
SET_HUD = "ClientHost::set_hud_mode"
BATCH = "ClientHost::client_entity_batch"
# The loader asks a mod for its list of calls before it can compare their signatures, and then
# which hooks it listens to before it can compare those.
CALL_LIST = "0xffffff04"
HOOK_LIST = "Hooks::subscribed"


def callbacks(log):
    """Each traced callback as (hook, reply, calls), and the host index of every import."""
    found, indices = [], {}
    for line in log.splitlines():
        match = re.search(r"native-trace module=\S+ hook=(\S+) reply=(\w*) calls:(.*)", line)
        if match:
            calls = IMPORT.findall(match[3])
            indices.update({name: int(index) for name, index, _ in calls})
            found.append((match[1], match[2], [(name, reply) for name, _, reply in calls]))
    return found, indices


def exercise(folder, result):
    def commands(call, _status):
        for lap in range(3):
            flight = call(PATH)
            ids = herd(call)
        verify(flight, 8, ids, reuse=True)
        result["valid_batch"] = dict(frames=flight["frames"], cancelled=0, entities=len(ids))
        call(f"screenshot {(folder / 'hud-visible.png').as_posix()}")
        call("key f3 tap")
        time.sleep(SETTLE_SECONDS)
        call("key f3 tap")
        time.sleep(SETTLE_SECONDS)
        call(f"screenshot {(folder / 'hud-hidden.png').as_posix()}")
        call("chat /tp @e[type=minecraft:cow,limit=1] 0 200 0")
        time.sleep(SETTLE_SECONDS)
        rows = call(PATH)["native_frame"]["hooks"]
        cancelled = sum(row[3] for row in rows)
        if not rows or cancelled != len(rows):
            raise ValueError(f"{cancelled} of {len(rows)} frames cancelled for a missing entity")
        result["missing_entity"] = dict(frames=len(rows), cancelled=cancelled)

    return commands


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_trace(found):
    setup = [c for hook, _, c in found if hook == SETUP]
    require(setup and setup[0][0][0] == "ClientHost::hud_mode", "setup did not read the HUD")
    ticks = [dict(calls) for hook, _, calls in found if hook == TICK]
    require(any(t.get(OVERLAY) == "00" and SET_HUD not in t for t in ticks), "no idle tick")
    require(any(t.get(OVERLAY) == "01" and SET_HUD in t for t in ticks), "tick never wrote the HUD")
    frames = [dict(calls) for hook, _, calls in found if hook == FRAME]
    require(any(f.get(BATCH) == "0120000000" for f in frames), "no 32-entity batch")
    require(any(f.get(BATCH) == "011f000000" for f in frames), "no 31-entity batch")


def session(base, series, name, game, package, warns=None):
    folder = series / name
    scene(base, folder / "game", source=base / "herd/game")
    result = dict(
        game=name,
        build=(game / "revision.txt").read_text().strip(),
        features=(game / "features.txt").read_text().strip(),
        client_sha256=sha(game / "horizon-client.exe"),
        package_before=hashes(package),
    )
    env = {"HORIZON_EXPERIMENTAL_NATIVE_C": str(package)}
    play(base, game / "horizon-client.exe", folder, env, exercise(folder, result))
    log = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    faults = [fault for fault in FAULTS if fault in log]
    require(not faults, f"client fault: {faults}")
    loaded = [line for line in log.splitlines() if "generated-native id=" in line]
    require(len(loaded) == 1 and "id=bridge_probe " in loaded[0], f"not loaded once: {loaded}")
    result["loaded"] = loaded[0].strip()
    result["older"] = older(log)
    require(result["older"] == warns, f"expected a warning about {warns}, got {result['older']}")
    found, result["host_indices"] = callbacks(log)
    check_trace(found)
    result["package_after"] = hashes(package)
    require(result["package_after"] == result["package_before"], "the package changed")
    result["callbacks"] = sorted({json.dumps(callback) for callback in found})
    return result


def hashes(package):
    """The SHA-256 of each file of the package: the DLL, its manifest and its metadata."""
    return {path.name: sha(path) for path in sorted(package.iterdir())}


def older(log):
    """The calls the game says changed since the mod was built, or None."""
    match = re.search(r"native module \S+ was built against an earlier mod API\..*since: (.*)", log)
    return match and match[1].strip()


def stop(base, series, name, game, package, changed):
    """The game loads a mod that makes a call it changed, stops the mod there and plays on."""
    folder = series / name
    scene(base, folder / "game", source=base / "herd/game")
    result = dict(case=name)

    def commands(call, _status):
        call(PATH)
        result["playing"] = call("screen")["screen"]
        call(f"screenshot {(folder / 'after-stop.png').as_posix()}")

    env = {"HORIZON_EXPERIMENTAL_NATIVE_C": str(package)}
    play(base, game / "horizon-client.exe", folder, env, commands)
    log = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    stops = re.findall(r"native module \S+ stopped: (.*)", log)
    require(older(log) == changed, f"{name}: no warning about {changed}")
    require(len(stops) == 1 and f"`{changed}`" in stops[0], f"{name}: {stops}")
    # The mod unwinds out of its refused call and the bridge catches that. Nothing else may panic.
    panics = re.findall(r"panicked at (.*)\n(.*)", log)
    unwound = [what for at, what in panics
               if re.search(r"horizon-mod-native-bridge.src.guest\.rs:", at)
               and "native host refused import" in what]
    require(len(panics) == len(unwound) == log.count("panicked at"), f"{name}: {panics}")
    require(result["playing"] == "playing", f"{name}: {result['playing']}")
    return result | dict(stopped=stops[0].strip())


def refusal(base, series, name, game, package, reason, asked=(CALL_LIST,)):
    """The game must exit with the reason on stderr before any mod code but the lists `asked` runs."""
    folder = series / name
    scene(base, folder / "game", source=base / "herd/game")
    env = {"HORIZON_EXPERIMENTAL_NATIVE_C": str(package)}
    try:
        play(base, game / "horizon-client.exe", folder, env, lambda *_: None)
    except RuntimeError:
        pass
    else:
        raise ValueError(f"{name}: the game started")
    log = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    line = next((text for text in log.splitlines() if "refusing native-c startup" in text), "")
    require(reason in line, f"{name}: expected {reason!r}, got {line!r}")
    found, imports = callbacks(log)
    early = [hook for hook, _, _ in found if hook not in asked]
    require(not early and not imports, f"{name}: {early} ran before the refusal")
    require(log.count("native-trace") == len(found), f"{name}: an unread trace line")
    return dict(case=name, refusal=line.split("startup: ", 1)[1])


def altered(series, package, name, **fields):
    copy = series / f"package-{name}"
    shutil.copytree(package, copy)
    record = json.loads((copy / "native-bridge.json").read_text())
    (copy / "native-bridge.json").write_text(json.dumps(record | fields))
    return copy


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("package", type=Path)
    parser.add_argument("game_a", type=Path)
    parser.add_argument("game_b", type=Path)
    parser.add_argument("--series", default="two-builds")
    for name, what in (
        ("--unused", "a package with a changed call it never makes: both games must run it"),
        ("--used", "a package with a changed call it makes: both games must stop it and play on"),
    ):
        parser.add_argument(
            name, nargs=2, action="append", default=[], metavar=("PACKAGE", "CALL"), help=what
        )
    parser.add_argument(
        "--hook", nargs=2, action="append", default=[], metavar=("PACKAGE", "HOOK"),
        help="a package with a changed hook it listens to: both games must refuse it",
    )
    args = parser.parse_args()
    base = args.root.resolve()
    package = args.package.resolve()
    series = base / args.series
    series.mkdir()
    games = {"A": args.game_a.resolve(), "B": args.game_b.resolve()}
    runs = [session(base, series, name, game, package) for name, game in games.items()]
    a, b = runs
    require(a["build"] != b["build"], "both games have the same build")
    require(a["host_indices"] != b["host_indices"], "the import order did not shift")
    require(a["host_indices"].keys() == b["host_indices"].keys(), "different imports ran")
    require(a["callbacks"] == b["callbacks"], "the two games ran different callbacks")
    cases = [
        ("digest", altered(series, package, "digest", sha256="0" * 64), "SHA-256 mismatch"),
        ("target", altered(series, package, "target", target="aarch64-pc-windows-msvc"), "target"),
    ]
    refusals = [
        refusal(base, series, f"{game_name}-{name}", game, bad, reason)
        for game_name, game in games.items()
        for name, bad, reason in cases
    ]
    refusals += [
        refusal(base, series, f"{game_name}-{Path(bad).name}", game, Path(bad).resolve(),
                f"changed or removed `{hook}`", (CALL_LIST, HOOK_LIST))
        for game_name, game in games.items()
        for bad, hook in args.hook
    ]
    each = [(f"{name}-{Path(p).name}", game, Path(p).resolve(), call, check)
            for name, game in games.items()
            for check, given in ((session, args.unused), (stop, args.used))
            for p, call in given]
    changed = [check(base, series, name, game, bad, call) for name, game, bad, call, check in each]
    report = dict(runs=runs, refusals=refusals, changed=changed)
    (series / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
