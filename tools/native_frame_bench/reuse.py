"""Run one 32-entity query per frame on the same client, with and without reuse."""

import argparse
from pathlib import Path

from entities import series_directory, session

BASE = ("vanilla", False)
HALF = [("rust", False), ("rust", True), ("c", True), ("c", False), ("wasm", False), ("wasm", True)]
ORDER = [BASE, *HALF, BASE, *reversed(HALF), BASE]


def mode(route, reuse):
    return "baseline" if route == "vanilla" else ("reuse" if reuse else "legacy")


def run(base, target, root, pilot):
    reference = None
    for number, (route, reuse) in enumerate(
        [("wasm", True), ("c", True), ("rust", True)] if pilot else ORDER, 1
    ):
        width = 0 if route == "vanilla" else 8
        print(number, route, mode(route, reuse), flush=True)
        meta = session(base, target, root, number, route, width, pilot, reuse=reuse, monitor=True)
        current = [meta[k] for k in ("inputs", "client", "rust", "c", "revision", "command", "start")]
        current.append(meta["laps"][2]["graphics"])
        if reference and current != reference:
            raise ValueError("unequal inputs")
        reference = current
        for lap in meta["laps"][2:]:
            if lap["graphics"] != current[-1] or any(s["ac"] != 1 or s["saver"] for s in lap["load"]):
                raise ValueError("renderer or power state changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--series", default="reuse-series")
    parser.add_argument("--target", default="reuse-final")
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    base = args.root.resolve()
    with series_directory(base, args.series) as folder:
        run(base, base / args.target, folder, args.pilot)
