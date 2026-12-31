"""Check the balanced runs, then pool individual frame and integrated tick samples."""

import json
import math
from pathlib import Path
from statistics import median
import sys

from analyze import export, require
from analyze_entities import check_route, summarize
from entities import PATH, verify
from reuse import BASE, ORDER, mode
from system_load import busy


def metrics(group):
    row = summarize(group)
    meters = [m for f in group for m in f["native_frame"]["batch_meter"]]
    hooks = [q for f in group for q in f["native_frame"]["queries"]]
    for key, col in (("reused_queries", 0), ("batch_allocs", 1), ("batch_bytes", 2)):
        row[key] = sum(m[col] for m in meters)
        row[key + "_per_frame"] = row[key] / row["frames"]
    row["frames_with_batch_allocs"] = sum(m[1] > 0 for m in meters)
    row["frames_with_hook_allocs"] = sum(h[4] > 0 for h in hooks)
    return row


def conditions(lap):
    before, after = lap["load"]
    require(all(s["ac"] == 1 and not s["saver"] for s in (before, after)), "power change")
    cpu = busy(before, after)
    require(0 <= cpu <= 100 and before["utc_ns"] < after["utc_ns"], "invalid load sample")
    return dict(
        system_busy_pct=cpu,
        compilers_before=before["compilers"],
        compilers_after=after["compilers"],
        free_mib_before=before["available_mib"],
        free_mib_after=after["available_mib"],
        commit_free_mib=min(s["commit_headroom_mib"] for s in (before, after)),
        sections=lap["sections"],
    )


def analyze(root):
    pools = {}
    flights, sessions, summary = [], [], []
    reference = None
    for i, (route, reuse) in enumerate(ORDER, 1):
        width = 0 if route == "vanilla" else 8
        path = root / f"{i:02}-{route}-{width}"
        meta = json.loads((path / "session.json").read_bytes())
        require(
            (meta["number"], meta["route"], meta["width"], meta["reuse"]) == (i, route, width, reuse),
            path,
        )
        require(len(meta["laps"]) == 5 and meta["command"] == PATH, path)
        check_route(path, meta, route, width)
        group = []
        label = dict(route=route, mode=mode(route, reuse))
        for j, lap in enumerate(meta["laps"]):
            sample = path / f"flight-{j}.json"
            data = json.loads(sample.read_bytes())
            require(lap["warmup"] == (j < 2), sample)
            if j < 2:
                continue
            inputs = [meta[k] for k in ("inputs", "client", "rust", "c", "revision", "command", "start")]
            inputs.extend((lap["graphics"], lap["end"]))
            if reference is None:
                reference = inputs
            require(reference == inputs and lap["end"] == [136.5, 93, 68.5], sample)
            require(
                not lap["loading"] and lap["sections"] > 0 and lap["ids"] == meta["laps"][1]["ids"],
                sample,
            )
            verify(data, width, lap["ids"], reuse=reuse)
            row = metrics([data])
            require(math.isclose(row["fps"], data["avg_fps"], rel_tol=1e-6), sample)
            require(
                row["client_allocs"] >= row["hook_allocs"] and row["client_bytes"] >= row["hook_bytes"],
                sample,
            )
            flights.append(dict(session=i, lap=j, **label, **row, **conditions(lap)))
            group.append(data)
        sessions.append(dict(session=i, **label, **metrics(group)))
        pools.setdefault((route, reuse), []).extend(group)

    for route, reuse in [BASE] + [(r, flag) for flag in (True, False) for r in ("rust", "c", "wasm")]:
        key = (route, reuse)
        data = pools[key]
        require(len(data) == (9 if key == BASE else 6), key)
        row = dict(route=route, mode=mode(*key), **metrics(data))
        base = summary[0] if summary else row
        samples = [f for f in flights if (f["route"], f["mode"]) == (route, row["mode"])]
        for k in (
            "fps",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "mspt",
            "client_allocs_per_frame",
            "client_bytes_per_frame",
            "hook_allocs_per_frame",
            "hook_bytes_per_frame",
        ):
            values = [s[k] for s in samples]
            row[k + "_min"] = min(values)
            row[k + "_median"] = median(values)
            row[k + "_max"] = max(values)
            row[k + "_vs_base"] = row[k] - base[k]
        row["fps_vs_base_pct"] = 100 * (row["fps"] / base["fps"] - 1)
        summary.append(row)
        print(
            f"{route:7} {row['mode']:8} {row['fps']:.1f} FPS ({row['fps_vs_base_pct']:+.1f}%) "
            f"{row['p50_ms']:.3f} {row['p95_ms']:.3f} {row['p99_ms']:.3f} ms {row['mspt']:.3f} MSPT "
            f"batch {row['batch_allocs']} hook {row['hook_allocs']} allocs in {row['frames']} frames"
        )
    for name, rows in (("flights", flights), ("sessions", sessions), ("summary", summary)):
        export(root, name + ".csv", rows)
    print(
        {
            k: sum(s[k] for s in summary)
            for k in ("flights", "frames", "ticks", "queries", "reused_queries", "entities", "cancelled")
        }
    )
    return summary


if __name__ == "__main__":
    analyze(Path(sys.argv[1]))
