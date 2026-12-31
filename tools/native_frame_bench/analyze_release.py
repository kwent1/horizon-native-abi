"""Recompute the full release comparison and the separately timed C stages."""

import json
import math
from pathlib import Path
from statistics import median
import sys

from analyze import export, percentile, require
from analyze_entities import check_route
from analyze_reuse import conditions, metrics
from entities import PATH, verify
from release import ORDER, PILOT, inputs, settings

CASES = ["vanilla", "rust", "ids", "wasm", "rows"]


def profile_rows(case, log):
    marker = "native-c stages_ns="
    matches = [line.split(marker, 1)[1] for line in log.splitlines() if marker in line]
    require(len(matches) == 1, case)
    stages = json.loads(matches[0])
    require(len(stages) == 2048 and all(len(row) == 4 and min(row) >= 0 for row in stages), case)
    for row in stages:
        row.extend([row[0] + row[2] + row[3], sum(row)])
    names = ("entry_and_lookup", "world_batch", "output", "guest_return", "outside_query", "callback")
    for name, values in zip(names, zip(*stages)):
        values = sorted(values)
        yield dict(
            case=case,
            stage=name,
            samples=len(values),
            p50_ns=percentile(values, 50),
            p95_ns=percentile(values, 95),
            p99_ns=percentile(values, 99),
            mean_ns=sum(values) / len(values),
        )


def audit(root, pilot):
    reference = None
    hashes = {}
    flights, sessions, profiles = [], [], []
    pools = {}
    for i, case in enumerate(PILOT if pilot else ORDER, 1):
        params = settings(case, pilot)
        route, width = params["route"], params["width"]
        path = root / f"{i:02}-{route}-{width}"
        m = json.loads((path / "session.json").read_bytes())
        require(m["number"] == i and all(m[k] == v for k, v in params.items()), path)
        require(m["command"] == PATH and len(m["laps"]) == (3 if pilot else 5), path)
        require(hashes.setdefault(m["package"], m["c"]) == m["c"], path)
        check_route(path, m, route, width)
        log = (path / "client.log").read_text(encoding="utf8", errors="replace")
        if route == "c":
            table = "rows" if m["rows_only"] else "ids"
            require(f"native-c entity table={table}" in log, path)
            if pilot:
                profiles.extend(profile_rows(case, log))
        if not m["profile"]:
            require("native-c stages_ns=" not in log, path)
        group = []
        for j, lap in enumerate(m["laps"]):
            sample = path / f"flight-{j}.json"
            data = json.loads(sample.read_bytes())
            require(lap["warmup"] == (j < 2), sample)
            if j < 2:
                continue
            current = inputs(m) + [lap["graphics"], lap["end"]]
            if reference is None:
                reference = current
            require(reference == current and lap["end"] == [136.5, 93, 68.5], sample)
            require(
                lap["ids"] == m["laps"][1]["ids"] and not lap["loading"] and lap["sections"] > 0, sample
            )
            verify(data, width, lap["ids"], reuse=params["reuse"])
            row = metrics([data])
            require(math.isclose(data["avg_fps"], row["fps"], rel_tol=1e-6), sample)
            require(
                row["client_allocs"] >= row["hook_allocs"] and row["client_bytes"] >= row["hook_bytes"],
                sample,
            )
            flights.append(dict(session=i, lap=j, case=case, **row, **conditions(lap)))
            group.append(data)
        sessions.append(dict(session=i, case=case, **metrics(group)))
        pools.setdefault(case, []).extend(group)
    require(hashes["full-rows"] != hashes["full-ids"], "identical C guests")
    return profiles, flights, sessions, pools


def analyze(root, pilot=False):
    profiles, flights, sessions, pools = audit(root, pilot)
    if pilot:
        export(root, "stages.csv", profiles)
        for r in profiles:
            print(r["case"], r["stage"], r["p50_ns"], r["p95_ns"])
        return
    summary = []
    for case in CASES:
        data = pools[case]
        require(len(data) == (9 if case == "vanilla" else 12), case)
        row = dict(case=case, **metrics(data))
        baseline = summary[0] if summary else row
        for k in ("fps", "p50_ms", "p95_ms", "p99_ms", "mspt", "hook_p50_us"):
            values = [r[k] for r in flights if r["case"] == case and r[k] is not None]
            row[k + "_min"] = min(values) if values else None
            row[k + "_median"] = median(values) if values else None
            row[k + "_max"] = max(values) if values else None
            row[k + "_vs_base"] = row[k] - baseline[k] if baseline[k] is not None else None
        row["fps_vs_base_pct"] = 100 * (row["fps"] / baseline["fps"] - 1)
        summary.append(row)
        print(
            f"{case:8} {row['fps']:.1f} FPS ({row['fps_vs_base_pct']:+.1f}%) "
            f"{row['p50_ms']:.3f} {row['p95_ms']:.3f} {row['p99_ms']:.3f} ms "
            f"{row['mspt']:.3f} MSPT {row['hook_p50_us']} us {row['hook_allocs']} allocations"
        )
    for name, rows in (("flights", flights), ("sessions", sessions), ("summary", summary)):
        export(root, name + ".csv", rows)
    print(
        {
            k: sum(s[k] for s in summary)
            for k in ("flights", "frames", "ticks", "queries", "entities", "cancelled")
        }
    )
    print("Compiler snapshots", sum(r["compilers_before"] + r["compilers_after"] for r in flights))


if __name__ == "__main__":
    analyze(Path(sys.argv[1]), "--pilot" in sys.argv[2:])
