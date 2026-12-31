"""Full release study. Compare the prior and new C guests with two other transports."""

import argparse
from pathlib import Path

from entities import series_directory, session

# Four balanced blocks. Each listener runs in each position once. Each ordered
# pair occurs once within a block across the four blocks (Williams design).
BLOCKS = [
    ("rust", "rows", "wasm", "ids"),
    ("rows", "ids", "rust", "wasm"),
    ("ids", "wasm", "rows", "rust"),
    ("wasm", "rust", "ids", "rows"),
]
ORDER = ["vanilla", *BLOCKS[0], *BLOCKS[1], "vanilla", *BLOCKS[2], *BLOCKS[3], "vanilla"]
PILOT = ["rows", "ids", "fallback", "original", "rust", "wasm"]
COMMON = ("inputs", "client", "rust", "revision", "command")


def inputs(meta):
    # Login can sample the player mid-tick. The camera path has its own
    # explicit origin. Compare the state immediately after warmup instead.
    end = meta["laps"][1]["end"]
    if end != [136.5, 93, 68.5] or meta["laps"][1]["loading"]:
        raise ValueError("warmup did not reach the fixed endpoint")
    return [meta[k] for k in COMMON] + [end, meta["laps"][2]["graphics"]]


def settings(case, pilot):
    route = "c" if case in ("rows", "ids", "fallback", "original") else case
    return dict(
        route=route,
        width=0 if case == "vanilla" else 8,
        package={"rows": "full-rows", "original": "entity-package"}.get(case, "full-ids"),
        rows_only=case in ("rows", "fallback"),
        profile=pilot and route == "c",
        reuse=case != "vanilla",
    )


def run(base, target, root, pilot):
    reference = None
    hashes = {}
    for number, case in enumerate(PILOT if pilot else ORDER, 1):
        print(number, case, flush=True)
        params = settings(case, pilot)
        meta = session(base, target, root, number, pilot=pilot, monitor=True, **params)
        current = inputs(meta)
        if reference and current != reference:
            raise ValueError("unequal inputs")
        reference = current
        if hashes.setdefault(meta["package"], meta["c"]) != meta["c"]:
            raise ValueError("C package changed")
        for lap in meta["laps"][2:]:
            if lap["graphics"] != current[-1] or any(s["ac"] != 1 or s["saver"] for s in lap["load"]):
                raise ValueError("renderer or power state changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--target", default="full-game")
    parser.add_argument("--series")
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    base = args.root.resolve()
    name = args.series or ("full-pilot" if args.pilot else "full-series")
    with series_directory(base, name) as root:
        run(base, base / args.target, root, args.pilot)
