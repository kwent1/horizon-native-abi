"""Play the same Rustmotes .hmod, unchanged, in two different full game builds.

The root and the game folders are the ones `two_builds.py` takes, with games that open a `.hmod`.
"""

import argparse
import json
from pathlib import Path
import time

from run import play, scene, sha
from two_builds import FAULTS, callbacks, require

EMOTE_SECONDS = 1.5
UNKNOWN = "no such emote"


def said(call):
    return [e["text"] for e in call("events")["events"] if e["event"] == "chat"]


def exercise(folder, result):
    def shot(call, name):
        call(f"screenshot {(folder / name).as_posix()}")

    def commands(call, _status):
        call("wait-for loaded")
        shot(call, "before.png")
        call(f"chat /emotes-client play {UNKNOWN}")
        time.sleep(EMOTE_SECONDS)
        result["answer"] = said(call)
        call("chat /emotes-client play waving")
        time.sleep(EMOTE_SECONDS)
        shot(call, "emote.png")
        call("chat /emotes-client stop")
        time.sleep(EMOTE_SECONDS)
        shot(call, "stopped.png")
        call("key n tap")
        time.sleep(EMOTE_SECONDS)
        result["wheel"] = call("screen")["screen"]
        shot(call, "wheel.png")
        call("key esc tap")
        time.sleep(EMOTE_SECONDS)
        result["closed"] = call("screen")["screen"]

    return commands


def session(base, series, name, game, package):
    folder = series / name
    scene(base, folder / "game", source=base / "herd/game")
    result = dict(
        game=name,
        build=(game / "revision.txt").read_text().strip(),
        client_sha256=sha(game / "horizon-client.exe"),
        hmod_sha256_before=sha(package),
    )
    env = {"HORIZON_EXPERIMENTAL_NATIVE_C": str(package)}
    play(base, game / "horizon-client.exe", folder, env, exercise(folder, result))
    log = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    result["mod_lines"] = [line for line in log.splitlines() if line.startswith("[rustmotes]")]
    faults = [fault for fault in FAULTS if fault in log]
    require(not faults, f"client fault: {faults}")
    require("generated-native id=rustmotes" in log, "the package did not load")
    found, result["host_indices"] = callbacks(log)
    result["hooks"] = sorted({hook for hook, _, _ in found})
    result["hmod_sha256_after"] = sha(package)
    require(result["hmod_sha256_after"] == result["hmod_sha256_before"], "the package changed")
    require(any("Waving" in line for line in result["answer"]), "the mod did not list its emotes")
    require(result["wheel"] != result["closed"], "the wheel did not open and close")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("root", "package", "game_a", "game_b"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--series", default="rustmotes")
    args = parser.parse_args()
    base, package = args.root.resolve(), args.package.resolve()
    series = base / args.series
    series.mkdir()
    a, b = (
        session(base, series, name, game.resolve(), package)
        for name, game in (("A", args.game_a), ("B", args.game_b))
    )
    require(a["build"] != b["build"], "both games have the same build")
    shared = a["host_indices"].keys() & b["host_indices"].keys()
    shifted = [name for name in shared if a["host_indices"][name] != b["host_indices"][name]]
    require(shifted, "the import order did not shift")
    for key in ("answer", "wheel", "closed", "mod_lines", "hmod_sha256_before"):
        require(a[key] == b[key], f"{key} differs: {a[key]!r}, {b[key]!r}")
    report = dict(runs=[a, b], shifted_imports=len(shifted))
    (series / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
