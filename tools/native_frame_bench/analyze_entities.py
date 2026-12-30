"""Audit the real game runs, aggregate raw samples and compute changes versus no mods."""

import json
import math
from pathlib import Path
from statistics import median
import sys

from analyze import stats, export, require
from entities import ORDER, FIRST, PATH, verify


def summarize(flights):
    row = stats(flights)
    for name in ("reads_total", "checksum", "hooks"):
        del row[name]
    samples = [s for f in flights for s in f["native_frame"]["queries"]]
    for name, col in (("queries", 0), ("entities", 1), ("hook_allocs", 4), ("hook_bytes", 5)):
        row[name] = sum(s[col] for s in samples)
        row[name + "_per_frame"] = row[name] / row["frames"]
    for name, col in (("client_allocs", 0), ("client_bytes", 1)):
        row[name] = sum(f["native_frame"]["client_alloc"][col] for f in flights)
        row[name + "_per_frame"] = row[name] / row["frames"]
    return row


def check_route(path, meta, route, width):
    log = (path / "client.log").read_text(encoding="utf8", errors="replace")
    require(("native-c build=" in log) == (route == "c"), path)
    require(("content from 1 mod(s)" in log) == (route == "rust"), path)
    require(("entity-bench wasm width=" in log) == (route == "wasm"), path)
    require("stopped its group" not in log and "panicked at" not in log, path)
    before_wasm = 1 if route in ("rust", "c") else 0
    require(f"flight listeners before WASM: {before_wasm}" in log, path)
    require(("frame-bench wasm" in log) == (route == "wasm"), path)
    if route == "wasm":
        require(f"entity-bench wasm width={width}" in log, path)
    if route == "c":
        require(f"native-c build={meta['revision']} " in log, path)


def analyze(root):
    pools = {k: [] for k in FIRST}
    flights, sessions, summary = [], [], []
    reference = None
    for i, (route, width) in enumerate(ORDER, 1):
        path = root / f"{i:02}-{route}-{width}"
        meta = json.loads((path / "session.json").read_bytes())
        require((meta["number"], meta["route"], meta["width"]) == (i, route, width), path)
        require(len(meta["laps"]) == 5 and meta["command"] == PATH, path)
        check_route(path, meta, route, width)
        group = []
        for j, lap in enumerate(meta["laps"]):
            sample = path / f"flight-{j}.json"
            f = json.loads(sample.read_bytes())
            require(lap["warmup"] == (j < 2), sample)
            if j < 2:
                continue
            inputs = [meta[k] for k in ("inputs", "client", "rust", "c", "revision", "command", "start")]
            inputs.extend([lap["graphics"], lap["end"]])
            if reference is None:
                reference = inputs
            require(inputs == reference and lap["end"] == [136.5, 93, 68.5], sample)
            require(not lap["loading"] and lap["sections"] > 0, sample)
            require(lap["ids"] == meta["laps"][1]["ids"], sample)
            verify(f, width, lap["ids"])
            row = summarize([f])
            require(math.isclose(row["fps"], f["avg_fps"], rel_tol=1e-6), sample)
            require(
                row["client_allocs"] >= row["hook_allocs"] and row["client_bytes"] >= row["hook_bytes"],
                sample,
            )
            flights.append(dict(session=i, lap=j, route=route, columns_per_call=width, **row))
            group.append(f)
        sessions.append(dict(session=i, route=route, columns_per_call=width, **summarize(group)))
        pools[route, width].extend(group)

    for route, width in (
        ("vanilla", 0),
        ("rust", 1),
        ("rust", 8),
        ("c", 1),
        ("c", 8),
        ("wasm", 1),
        ("wasm", 8),
    ):
        data = pools[route, width]
        require(len(data) == 6, route)
        row = dict(route=route, columns_per_call=width, **summarize(data))
        base = summary[0] if summary else row
        for k in (
            "fps",
            "p99_ms",
            "mspt",
            "client_allocs_per_frame",
            "client_bytes_per_frame",
            "hook_allocs_per_frame",
            "hook_bytes_per_frame",
        ):
            series = [f[k] for f in flights if (f["route"], f["columns_per_call"]) == (route, width)]
            row[k + "_min"] = min(series)
            row[k + "_median"] = median(series)
            row[k + "_max"] = max(series)
            row[k + "_vs_base"] = row[k] - base[k]
        row["fps_vs_base_pct"] = 100 * (row["fps"] / base["fps"] - 1)
        summary.append(row)
        print(
            f"{route:7} {width} {row['fps']:.1f} FPS ({row['fps_vs_base_pct']:+.1f}%)  "
            f"{row['p50_ms']:.3f} {row['p95_ms']:.3f} {row['p99_ms']:.3f} ms  {row['mspt']:.3f} MSPT  "
            f"{row['hook_p50_us'] if width else 'n/a'} us  hook {row['hook_allocs_per_frame']:.2f} / "
            f"{row['hook_bytes_per_frame']:.1f} B  client {row['client_allocs_per_frame']:.1f} / "
            f"{row['client_bytes_per_frame']:.0f} B"
        )
    for name, rows in (("flights", flights), ("sessions", sessions), ("summary", summary)):
        export(root, name + ".csv", rows)
    print(
        {
            k: sum(r[k] for r in summary)
            for k in ("flights", "frames", "ticks", "queries", "entities", "cancelled")
        }
    )
    return summary


if __name__ == "__main__":
    analyze(Path(sys.argv[1]))
