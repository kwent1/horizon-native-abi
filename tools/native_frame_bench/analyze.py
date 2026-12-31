"""Audit the 12-session raw series and regenerate its flight, session and pooled CSVs."""

import csv
import json
import math
from pathlib import Path
import statistics
import sys


def require(valid, context):
    if not valid:
        raise ValueError(f"Invalid or incomplete benchmark: {context}")


def percentile(sorted_values, percent):
    return sorted_values[math.ceil(len(sorted_values) * percent / 100) - 1]


def stats(flights):
    frames = sorted(v for f in flights for v in f["frame_ms"])
    ticks = sorted(v / 1e6 for f in flights for v in f["native_frame"]["ticks_ns"])
    hooks = [row for f in flights for row in f["native_frame"]["hooks"]]
    usec = sorted(row[0] / 1000 for row in hooks)
    seconds = math.fsum(frames) / 1000
    return dict(
        flights=len(flights),
        frames=len(frames),
        seconds=seconds,
        fps=len(frames) / seconds,
        p50_ms=percentile(frames, 50),
        p95_ms=percentile(frames, 95),
        p99_ms=percentile(frames, 99),
        ticks=len(ticks),
        mspt=statistics.fmean(ticks),
        tick_p95_ms=percentile(ticks, 95),
        hooks=len(hooks),
        reads_total=sum(h[1] for h in hooks),
        checksum=sum(h[2] for h in hooks),
        cancelled=sum(h[3] for h in hooks),
        hook_p50_us=percentile(usec, 50) if usec else None,
        hook_p95_us=percentile(usec, 95) if usec else None,
    )


def export(root, name, rows):
    with (root / name).open("w", encoding="utf-8", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


def analyze(root):
    order = [("rust", 1), ("c", 1), ("wasm", 1), ("wasm", 4096), ("c", 4096), ("rust", 4096)]
    pools = {pair: [] for pair in order}
    flights, sessions, summary = [], [], []
    reference = None
    for index, pair in enumerate(order + order[::-1], 1):
        route, reads = pair
        folder = root / f"{index:02}-{route}-{reads}"
        meta = json.loads((folder / "session.json").read_bytes())
        require((meta["index"], meta["route"], meta["reads"]) == (index, route, reads), folder)
        require(len(meta["laps"]) == 5, folder)
        group = []
        for lap, info in enumerate(meta["laps"]):
            name = folder / f"flight-{lap}.json"
            data = json.loads(name.read_bytes())
            require(info["warmup"] == (lap < 2), name)
            if lap < 2:
                continue
            inputs = [
                meta[key] for key in ("inputs", "revision", "client", "c", "rust", "command", "start")
            ]
            inputs.extend([info["graphics"], info["position"]])
            if reference is None:
                reference = inputs
            require(inputs == reference, f"unequal world, binary, path or renderer in {name}")
            require(
                info["sections"] > 0 and not info["loading"] and info["position"] == [136.5, 93, 68.5],
                name,
            )
            hooks = data["native_frame"]["hooks"]
            frames = data["frame_ms"]
            ticks = data["native_frame"]["ticks_ns"]
            require(len(hooks) == len(frames) == data["frames"] > 0, name)
            require(all(h[0] >= 0 and h[1:] == [reads, reads, 0] for h in hooks), name)
            require(ticks and all(t > 0 for t in ticks) and all(t > 0 for t in frames), name)
            row = stats([data])
            require(math.isclose(row["fps"], data["avg_fps"], rel_tol=1e-6), name)
            flights.append(dict(session=index, lap=lap, route=route, reads=reads, **row))
            group.append(data)
        sessions.append(dict(session=index, route=route, reads=reads, **stats(group)))
        pools[pair].extend(group)

    for reads in (1, 4096):
        for route in ("rust", "c", "wasm"):
            pool = pools[route, reads]
            row = dict(route=route, reads=reads, **stats(pool))
            for metric in ("fps", "p99_ms", "mspt", "hook_p50_us"):
                values = [f[metric] for f in flights if (f["route"], f["reads"]) == (route, reads)]
                row[metric + "_min"] = min(values)
                row[metric + "_median"] = statistics.median(values)
                row[metric + "_max"] = max(values)
            summary.append(row)
            print(
                f"{route:4} {reads:4} {row['fps']:7.2f} FPS   frame ms "
                f"{row['p50_ms']:.3f} {row['p95_ms']:.3f} {row['p99_ms']:.3f}   "
                f"{row['mspt']:.3f} MSPT   hook {row['hook_p50_us']:.1f} us"
            )
    export(root, "flights.csv", flights)
    export(root, "sessions.csv", sessions)
    export(root, "summary.csv", summary)
    print(
        "Verified",
        len(flights),
        "flights,",
        sum(r["frames"] for r in summary),
        "frames,",
        sum(r["ticks"] for r in summary),
        "ticks,",
        sum(r["reads_total"] for r in summary),
        "reads",
    )
    return summary


if __name__ == "__main__":
    analyze(Path(sys.argv[1]))
