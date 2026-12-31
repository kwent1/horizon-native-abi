"""Alternate the two representations on the same client inside the same frame."""

import argparse
import json
from pathlib import Path
import statistics

from analyze import export, require
from entities import series_directory, session, verify


def analyze(root):
    rows = []
    reference = None
    for i in range(1, 4):
        d = root / f"{i:02}-c-8"
        m = json.loads((d / "session.json").read_bytes())
        require(m["repeats"] == 3 and m["reuse"] and m["route"] == "c", d)
        key = [m[k] for k in ("inputs", "client", "c", "revision", "command")]
        if reference is None:
            reference = key
        require(key == reference, d)
        for j, lap in enumerate(m["laps"]):
            if not lap["warmup"]:
                verify(
                    json.loads((d / f"flight-{j}.json").read_bytes()),
                    8,
                    lap["ids"],
                    reuse=True,
                    repeats=3,
                )
        log = (d / "client.log").read_text(encoding="utf8", errors="replace")
        require("native-c entity table=ids" in log and "native-c stages_ns=" not in log, d)
        marker = "native-c pairs_ns="
        captures = [line.split(marker, 1)[1] for line in log.splitlines() if marker in line]
        require(len(captures) == 1, d)
        samples = json.loads(captures[0])
        require(len(samples) == 4096 and all(len(s) == 2 and min(s) >= 0 for s in samples), d)
        for start, name in ((0, "rows_first"), (1, "ids_first"), (None, "balanced")):
            sub = samples if start is None else samples[start::2]
            diffs = [a - b for a, b in sub]
            row = dict(
                session=i,
                order=name,
                pairs=len(sub),
                rows_p50_ns=statistics.median(a for a, b in sub),
                ids_p50_ns=statistics.median(b for a, b in sub),
                saved_p50_ns=statistics.median(diffs),
                saved_mean_ns=statistics.mean(diffs),
                ids_faster=sum(v > 0 for v in diffs),
                rows_faster=sum(v < 0 for v in diffs),
                ties=diffs.count(0),
            )
            rows.append(row)
            print(row)
    export(root, "pairs.csv", rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    base = args.root.resolve()
    if args.run:
        with series_directory(base, "full-pairs") as root:
            for i in range(1, 4):
                session(
                    base,
                    base / "full-game",
                    root,
                    i,
                    "c",
                    8,
                    True,
                    reuse=True,
                    monitor=True,
                    package="full-pair",
                    repeats=3,
                )
    analyze(base / "full-pairs")
