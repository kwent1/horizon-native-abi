"""Repeated, randomized full-release comparisons on the same saved world."""

import argparse
import json
from pathlib import Path
import random

from entities import PATH, series_directory, session
from release import inputs, settings

CASES = ("vanilla", "rust", "rows", "ids", "fallback", "wasm")
COMMAND = PATH.replace(" 4 32 raw", " 8 32 raw")
LAPS = 2
SEED = 20261231


def design(seed=SEED):
    # Two independently relabelled Williams squares. Each directed adjacency
    # and each arm/position combination occurs once per six-block square.
    rng = random.Random(seed)
    blocks = []
    for _ in range(2):
        arms = list(CASES)
        rng.shuffle(arms)
        square = [[arms[(i + j) % 6] for j in (0, 1, 5, 2, 4, 3)] for i in range(6)]
        rng.shuffle(square)
        blocks.extend(square)
    return dict(
        seed=seed,
        blocks=blocks,
        warmups=[PATH, PATH],
        measured=[COMMAND] * LAPS,
        primary="ids/rows FPS, paired log ratios by block, two-sided Student t 95% CI",
        retention="All complete valid launches, no speed-based exclusions.",
    )


def run(base, root, plan):
    reference = None
    hashes = {}
    order = [case for block in plan["blocks"] for case in block]
    for number, case in enumerate(order, 1):
        params = settings(case, False)
        folder = root / f"{number:02}-{params['route']}-{params['width']}"
        record = folder / "session.json"
        if record.exists():
            meta = json.loads(record.read_bytes())
        else:
            print(number, case, flush=True)
            meta = session(
                base,
                base / "full-game",
                root,
                number,
                pilot=False,
                monitor=True,
                measured_command=COMMAND,
                measured_laps=LAPS,
                **params,
            )
        if (
            meta["number"] != number
            or meta["command"] != COMMAND
            or len(meta["laps"]) != LAPS + 2
            or any(meta[key] != value for key, value in params.items())
        ):
            raise ValueError(f"wrong session in {folder}")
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
    parser.add_argument("--series", default="rnd-series")
    parser.add_argument("--resume", action="store_true", help="Continue after a completed launch")
    args = parser.parse_args()
    base = args.root.resolve()
    plan = design()
    if args.resume and json.loads((base / args.series / "plan.json").read_bytes()) != plan:
        raise ValueError("schedule changed")
    with series_directory(base, args.series, resume=args.resume) as root:
        if not args.resume:
            (root / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
        run(base, root, plan)
