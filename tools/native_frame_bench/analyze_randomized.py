"""Audit randomized launches and compare treatments within complete time blocks."""

import argparse
import json
import math
from pathlib import Path
import random
from statistics import fmean, median, stdev

from analyze import export, percentile, require
from analyze_entities import check_route
from analyze_reuse import conditions, metrics
from entities import PATH, verify
from randomized import CASES, COMMAND, LAPS, design
from release import ORDER, inputs, settings

# 0.975 quantile for 12 blocks (11 degrees of freedom).
BLOCKS = 12
T_CRITICAL = 2.200985160082949
PHASES = ("update", "tick", "prepare", "render")
TIMINGS = (
    "fps",
    "p50_ms",
    "p95_ms",
    "p99_ms",
    "mspt",
    "tick_p95_ms",
    "hook_p50_us",
    "hook_p95_us",
    "frame_us",
    "hook_us",
    "outside_us",
    "cpu_us",
    "gpu_us",
    "frame_minus_cpu_us",
    "cpu_minus_hook_us",
    "update_us",
    "tick_us",
    "prepare_us",
    "render_us",
    "prepare_minus_hook_us",
    "client_allocs_per_frame",
    "client_bytes_per_frame",
)
TOTALS = (
    "flights",
    "frames",
    "seconds",
    "ticks",
    "queries",
    "entities",
    "cancelled",
    "hook_allocs",
    "hook_bytes",
    "batch_allocs",
    "batch_bytes",
    "client_allocs",
    "client_bytes",
)
PAIRS = [(case, "vanilla") for case in CASES[1:]] + [
    ("ids", "rows"),
    ("ids", "fallback"),
    ("fallback", "rows"),
    ("ids", "rust"),
    ("ids", "wasm"),
]


def interval(values):
    require(len(values) == BLOCKS and all(map(math.isfinite, values)), "expected 12 finite values")
    estimate = fmean(values)
    half_width = T_CRITICAL * stdev(values) / math.sqrt(BLOCKS)
    return estimate, estimate - half_width, estimate + half_width


def paired_fps(a, b):
    require(len(a) == len(b) == BLOCKS, "incomplete FPS pairs")
    logs = [math.log(x / y) for x, y in zip(a, b)]
    return tuple(100 * math.expm1(t) for t in interval(logs))


def measured(group):
    row = metrics(group)
    n = row["frames"]
    row["frame_us"] = 1e6 * row["seconds"] / n
    row["hook_us"] = sum(h[0] for f in group for h in f["native_frame"]["hooks"]) / (1000 * n)
    row["outside_us"] = row["frame_us"] - row["hook_us"]
    require(sum(len(f["cpu_ms"]) for f in group) == n, "missing CPU samples")
    row["cpu_us"] = 1000 * fmean(t for f in group for t in f["cpu_ms"])
    # GPU timestamps may arrive in batches. They overlap CPU time.
    row["gpu_us"] = 1000 * fmean(t for f in group for t in f["gpu_ms"])
    row["frame_minus_cpu_us"] = row["frame_us"] - row["cpu_us"]
    row["cpu_minus_hook_us"] = row["cpu_us"] - row["hook_us"]
    for key in PHASES:
        row[key + "_us"] = 1000 * math.fsum(f["phases_avg_ms"][key] * f["frames"] for f in group) / n
    row["prepare_minus_hook_us"] = row["prepare_us"] - row["hook_us"]
    return row


def audit(root, previous=False):
    if previous:
        command, laps = PATH, 3
        # Controls bracket the prior four modded blocks and are not paired with them.
        modded = iter(i // 4 + 1 for i in range(len(ORDER)))
        schedule = [(0 if c == "vanilla" else next(modded), c) for c in ORDER]
    else:
        command, laps = COMMAND, LAPS
        plan = json.loads((root / "plan.json").read_bytes())
        require(plan == design(), "unexpected design")
        schedule = [(i, c) for i, block in enumerate(plan["blocks"], 1) for c in block]
    require(len(list(root.glob("??-*-*/session.json"))) == len(schedule), root)
    reference = None
    hashes = {}
    flights, sessions = [], []
    end_ns = 0
    for number, (block, case) in enumerate(schedule, 1):
        params = settings(case, False)
        route, width = params["route"], params["width"]
        path = root / f"{number:02}-{route}-{width}"
        m = json.loads((path / "session.json").read_bytes())
        require(m["number"] == number and all(m[k] == v for k, v in params.items()), path)
        require(
            len(m["laps"]) == laps + 2
            and m["command"] == command
            and m.get("repeats", 1 if previous else None) == 1,
            path,
        )
        require(hashes.setdefault(m["package"], m["c"]) == m["c"], path)
        check_route(path, m, route, width)
        log = (path / "client.log").read_text(encoding="utf8", errors="replace")
        require("native-c stages_ns=" not in log, path)
        if route == "c":
            table = "rows" if params["rows_only"] else "ids"
            require(f"native-c entity table={table}" in log, path)
        current = inputs(m)
        if reference is None:
            reference = current
        require(reference == current, path)
        label = dict(session=number, block=block, case=case)
        group = []
        for j, lap in enumerate(m["laps"]):
            sample = path / f"flight-{j}.json"
            data = json.loads(sample.read_bytes())
            require(lap["warmup"] == (j < 2), sample)
            require(lap["load"][0]["utc_ns"] > end_ns, sample)
            end_ns = lap["load"][1]["utc_ns"]
            duration = int((PATH if j < 2 else command).split()[7])
            # The flight clock advances even when the game records no presented interval.
            elapsed = (end_ns - lap["load"][0]["utc_ns"]) / 1e9
            require(elapsed >= duration and data["seconds"] > 0, sample)
            if j < 2:
                continue
            require(lap["end"] == [136.5, 93, 68.5] and lap["graphics"] == current[-1], sample)
            require(
                lap["ids"] == m["laps"][1]["ids"] and not lap["loading"] and lap["sections"] > 0, sample
            )
            verify(data, width, lap["ids"], reuse=params["reuse"])
            row = measured([data])
            require(math.isclose(row["fps"], data["avg_fps"], rel_tol=1e-6), sample)
            require(
                row["client_allocs"] >= row["hook_allocs"] and row["client_bytes"] >= row["hook_bytes"],
                sample,
            )
            flights.append(
                dict(**label, lap=j, requested_s=duration, request_s=elapsed, **row, **conditions(lap))
            )
            group.append(data)
        sessions.append(dict(**label, **measured(group)))
    require(hashes["full-rows"] != hashes["full-ids"], "identical C guests")
    return flights, sessions, reference, hashes


def summarize(sessions):
    indexed = {(row["case"], row["block"]): row for row in sessions}
    require(len(indexed) == len(sessions) == BLOCKS * len(CASES), "duplicate or missing sessions")
    summary = []
    groups = {}
    for case in CASES:
        group = [indexed[case, b] for b in range(1, BLOCKS + 1)]
        groups[case] = group
        row = dict(case=case, launches=BLOCKS)
        for key in TOTALS:
            row[key] = sum(r[key] for r in group)
        row["pooled_fps"] = row["frames"] / row["seconds"]
        for k in TIMINGS:
            values = [r[k] for r in group]
            ci = (None, None, None) if all(v is None for v in values) else interval(values)
            row[k], row[k + "_lo"], row[k + "_hi"] = ci
        fps = [r["fps"] for r in group]
        row.update(fps_min=min(fps), fps_median=median(fps), fps_max=max(fps))
        summary.append(row)

    comparisons = []
    for case, ref in PAIRS:
        pairs = list(zip(groups[case], groups[ref]))
        row = dict(
            case=case, reference=ref, blocks=BLOCKS, wins=sum(x["fps"] > y["fps"] for x, y in pairs)
        )
        row["fps_pct"], row["fps_pct_lo"], row["fps_pct_hi"] = paired_fps(
            [x["fps"] for x, _ in pairs], [y["fps"] for _, y in pairs]
        )
        for k in TIMINGS:
            diffs = [x[k] - y[k] for x, y in pairs if None not in (x[k], y[k])]
            ci = interval(diffs) if diffs else (None, None, None)
            row[k], row[k + "_lo"], row[k + "_hi"] = ci
        comparisons.append(row)
    return summary, comparisons


def sensitivity(sessions):
    # Preserve all observations from each matched block when resampling.
    by_block = {(s["block"], s["case"]): s["fps"] for s in sessions}
    counts = {(s["block"], s["case"]): s["frames"] for s in sessions}
    for case, ref in PAIRS:
        ratios = [math.log(by_block[b, case] / by_block[b, ref]) for b in range(1, BLOCKS + 1)]
        rng = random.Random(20261231)
        draws = sorted(fmean(rng.choices(ratios, k=BLOCKS)) for _ in range(20000))
        leave_out = [fmean(ratios[:i] + ratios[i + 1 :]) for i in range(BLOCKS)]
        results = dict(
            equal_duration=fmean(
                math.log(counts[b, case] / counts[b, ref]) for b in range(1, BLOCKS + 1)
            ),
            median=median(ratios),
            first_half=fmean(ratios[:6]),
            second_half=fmean(ratios[6:]),
            bootstrap_lo=percentile(draws, 2.5),
            bootstrap_hi=percentile(draws, 97.5),
            omit_one_min=min(leave_out),
            omit_one_max=max(leave_out),
        )
        yield dict(
            case=case, reference=ref, **{k + "_pct": 100 * math.expm1(v) for k, v in results.items()}
        )


def analyze(root, previous=None):
    flights, sessions, ref, hashes = audit(root)
    summary, comparisons = summarize(sessions)
    if previous:
        _, old, old_ref, old_hashes = audit(previous, previous=True)
        # The measured flight duration changed between experiments.
        require(
            ref[:4] + ref[5:] == old_ref[:4] + old_ref[5:] and hashes == old_hashes,
            "different builds or inputs",
        )
        export(root, "previous.csv", old)
    for name, rows in (
        ("flights", flights),
        ("sessions", sessions),
        ("summary", summary),
        ("comparisons", comparisons),
    ):
        export(root, name + ".csv", rows)
    export(root, "sensitivity.csv", list(sensitivity(sessions)))
    for row in comparisons:
        print(
            f"{row['case']} vs {row['reference']}  {row['fps_pct']:+.2f}% "
            f"[{row['fps_pct_lo']:+.2f}, {row['fps_pct_hi']:+.2f}]  {row['wins']}/{BLOCKS}"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("series", type=Path)
    parser.add_argument(
        "--previous", type=Path, help="Also remeasure phases in the prior four-block study"
    )
    args = parser.parse_args()
    analyze(args.series, args.previous)
