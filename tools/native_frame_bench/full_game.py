"""Matched full-release study of unmodded, pinned, generated native ABI and WASM."""

import argparse
import json
import math
from pathlib import Path
import random
from statistics import fmean, stdev
import sys

from analyze import export, percentile, require
from analyze_reuse import conditions, metrics
import build_abi
from entities import PATH, populate, series_directory, session, verify
from run import WORLD_SEED, seed, sha

CASES = ("vanilla", "rust", "abi", "wasm")
PACKAGE = "abi-frame-package"
CLIENT_EXE = "frame-exe/horizon-client.exe"
SEED = 20261231
DAY = 6000
SCENARIO = {"version": 1, "seed": WORLD_SEED, "day_time": DAY, "cows": 32}
PARITY_MARGIN_PCT = 5
# Two-sided 95% Student t quantiles, one process per route per complete block.
T_CRITICAL = {4: 3.182446305, 12: 2.200985160}
METRICS = (
    "fps", "p50_ms", "p95_ms", "p99_ms", "mspt", "hook_mean_us", "hook_p50_us", "hook_p95_us", "hook_p99_us",
    "hook_allocs_per_frame", "hook_bytes_per_frame", "batch_allocs_per_frame",
    "batch_bytes_per_frame", "client_allocs_per_frame", "client_bytes_per_frame",
)
PRIMARY = ("fps", "p95_ms", "p99_ms", "mspt")
END = [136.5, 93, 68.5]
ARTIFACT_KEYS = {"client", "rust", "c", "abi_manifest", "abi_record", "abi_build", "rust_record",
                 "rust_build", "rust_manifest", "rust_runtime", "revision"}


def design(short=False, rng_seed=SEED):
    rng = random.Random(rng_seed)
    preflight = list(CASES)
    rng.shuffle(preflight)
    blocks = []
    for _ in range(1 if short else 3):
        arms = list(CASES)
        rng.shuffle(arms)
        # Williams design: one of each route by position and directed adjacency.
        square = [[arms[(i + j) % 4] for j in (0, 1, 3, 2)] for i in range(4)]
        rng.shuffle(square)
        blocks.extend(square)
    return dict(
        short=short, seed=rng_seed, scenario=dict(SCENARIO), preflight=preflight, blocks=blocks,
        warmups=[PATH, PATH], measured=PATH.replace(" 4 32 raw", " 2 32 raw" if short else " 8 32 raw"),
        laps=1 if short else 2, parity_margin_pct=PARITY_MARGIN_PCT,
        parity_rule="Against pinned Rust, FPS CI lower >= -5%; p95/p99/MSPT CI upper <= +5%.",
        speedup_rule="Material FPS gain requires the lower CI > +5% and the noninferiority rule.",
        retention="All complete valid launches; no speed-based exclusion. Preflight never enters the estimates.",
    )


def settings(case):
    return dict(route=case, width=0 if case == "vanilla" else 8,
                reuse=case != "vanilla", package=PACKAGE, abi_fixture=True)


def check_hashes(result):
    def digest(value, n=64):
        return isinstance(value, str) and len(value) == n and all(c in "0123456789abcdef" for c in value)

    require(set(result) == ARTIFACT_KEYS, "missing or unexpected artifact evidence")
    require(all(digest(result[k]) for k in ARTIFACT_KEYS - {"revision", "rust_runtime"})
            and digest(result["revision"], 40) and isinstance(result["rust_runtime"], dict)
            and all(digest(v) for v in result["rust_runtime"].values())
            and result["c"] != result["rust"], "invalid artifact digests")


def artifacts(base, target):
    package = base / PACKAGE
    rust_dir = target / "frame-rust"
    result = {
        "client": sha(target / CLIENT_EXE),
        "rust": sha(rust_dir / "fixture.dll"),
        "c": sha(package / "mod.dll"),
        "abi_manifest": sha(package / "native-c.toml"),
        "abi_record": sha(package / "native-bridge.json"),
        "abi_build": sha(package / "fixture-build.json"),
        "rust_record": sha(rust_dir / "native-mods.json"),
        "rust_build": sha(rust_dir / "fixture-build.json"),
        "rust_manifest": sha(rust_dir / "horizon-native-mods/fixture/horizon-mod.toml"),
        "rust_runtime": {dll.name: sha(dll) for dll in sorted(rust_dir.glob("std-*.dll"))},
        "revision": (target / "frame-exe/revision.txt").read_text().strip(),
    }
    abi = json.loads((package / "native-bridge.json").read_bytes())
    pinned, = json.loads((rust_dir / "native-mods.json").read_bytes())["libraries"]
    require(abi == dict(version=1, target="x86_64-pc-windows-msvc", sha256=result["c"]),
            "invalid ABI staged image")
    require(pinned["file"] == "fixture.dll" and pinned["mod"] == "fixture"
            and pinned["sha256"] == result["rust"]
            and pinned["identity"].startswith(result["revision"] + " fixture 1.0.0 "),
            "invalid pinned image identity")
    build = json.loads((rust_dir / "fixture-build.json").read_bytes())
    source = Path(__file__).resolve().parent
    require(build["mode"] == "abi-full-game" and build["revision"] == result["revision"]
            and build["binary"] == result["rust"] and build["lto"] == "thin"
            and build["source"] == sha(source / "abi_pinned.rs")
            and build["workload"] == sha(source / "abi_workload.rs"), "wrong pinned benchmark fixture")
    guest = json.loads((package / "fixture-build.json").read_bytes())
    expected = dict(mode=build_abi.MODE, profile="release", target=build_abi.TARGET,
                    revision=result["revision"], release=build["release"], binary=result["c"],
                    **build_abi.sources(build_abi.REPO))
    require(guest == expected and result["abi_manifest"] == guest["manifest"],
            "wrong ABI benchmark fixture; rebuild with build_abi.py")
    check_hashes(result)
    return result


def route_log(path, case):
    log = (path / "client.log").read_text(encoding="utf8", errors="replace")
    require(("generated-native id=fixture " in log) == (case == "abi"), path)
    require(("content from 1 mod(s)" in log) == (case == "rust"), path)
    require(("entity-bench wasm width=" in log) == (case == "wasm"), path)
    if case == "wasm":
        require("entity-bench wasm width=8" in log, path)
    require(("frame-bench wasm reads=" in log) == (case == "wasm"), path)
    before_wasm = 1 if case in ("rust", "abi") else 0
    require(f"flight listeners before WASM: {before_wasm}" in log, path)
    require(not any(s in log for s in ("native-c build=", "panicked at", "stopped its group",
                                      "refusing native", "mod fixture content not loaded", "native mod left out", "native module fixture stopped:")), path)


def one(root, number, case, command, laps, hashes, reference):
    params = settings(case)
    path = root / f"{number:02}-{case}-{params['width']}"
    meta = json.loads((path / "session.json").read_bytes())
    require(meta["number"] == number and all(meta[k] == v for k, v in params.items()), path)
    require(meta["command"] == command and len(meta["laps"]) == 2 + laps, path)
    require(not meta["profile"] and not meta["rows_only"] and meta["repeats"] == 1, path)
    require(all(meta[k] == v for k, v in hashes.items()), path)
    route_log(path, case)
    current = (meta["inputs"], meta["laps"][1]["graphics"], meta["start"])
    require(reference is None or current == reference, f"unequal scene/settings/renderer: {path}")
    require(meta["laps"][1]["end"] == END and not meta["laps"][1]["loading"]
            and meta["laps"][1]["day"] == DAY and meta["laps"][1]["sections"] > 0, path)
    group = []
    for j, lap in enumerate(meta["laps"]):
        data = json.loads((path / f"flight-{j}.json").read_bytes())
        require(lap["warmup"] == (j < 2), path)
        requested = PATH if j < 2 else command
        require(lap["command"] == requested, path)
        duration = float(requested.split()[7])
        elapsed = (lap["load"][1]["mono_ns"] - lap["load"][0]["mono_ns"]) / 1e9
        require(elapsed >= duration and data["seconds"] > 0, path)
        if j:
            require(lap["load"][0]["mono_ns"] > meta["laps"][j - 1]["load"][1]["mono_ns"], path)
        require(all(s["ac"] == 1 and not s["saver"] and s["compilers"] == 0 for s in lap["load"]), path)
        # The fixed seed/world content is hashed before launch; network IDs may
        # change on reopening the save but must agree within each launch.
        if j < 2:
            continue
        require(lap["end"] == END and not lap["loading"] and lap["sections"] > 0
                and lap["day"] == DAY, path)
        require(lap["graphics"] == current[1] and lap["ids"] == meta["laps"][1]["ids"], path)
        verify(data, params["width"], lap["ids"], reuse=params["reuse"])
        require(all(math.isfinite(v) and v > 0 for v in data["frame_ms"])
                and all(math.isfinite(v) and v > 0 for v in data["native_frame"]["ticks_ns"])
                and all(math.isfinite(h[0]) and h[0] >= 0 for h in data["native_frame"]["hooks"]), path)
        row = measured([data])
        require(math.isclose(row["fps"], data["avg_fps"], rel_tol=1e-6)
                and math.isclose(row["seconds"], data["seconds"], rel_tol=1e-6), path)
        require(row["client_allocs"] >= row["hook_allocs"] and
                row["client_bytes"] >= row["hook_bytes"], path)
        group.append((j, row, dict(requested_s=duration, request_s=elapsed, **conditions(lap)), data))
    return current, group, (meta["laps"][0]["load"][0]["mono_ns"], meta["laps"][-1]["load"][1]["mono_ns"])


def measured(group):
    row = metrics(group)
    hooks = sorted(h[0] / 1000 for f in group for h in f["native_frame"]["hooks"])
    row["hook_mean_us"] = fmean(hooks) if hooks else None
    row["hook_p99_us"] = percentile(hooks, 99) if hooks else None
    return row


def interval(values):
    n = len(values)
    require(n in T_CRITICAL and all(map(math.isfinite, values)), "incomplete paired blocks")
    point = fmean(values)
    delta = T_CRITICAL[n] * stdev(values) / math.sqrt(n)
    return point, point - delta, point + delta


def relative(a, b):
    require(len(a) == len(b) and all(x > 0 and y > 0 for x, y in zip(a, b)), "invalid ratio")
    return tuple(100 * math.expm1(x) for x in interval([math.log(x / y) for x, y in zip(a, b)]))


def summarize(rows, plan):
    blocks = len(plan["blocks"])
    indexed = {(r["block"], r["case"]): r for r in rows}
    require(len(indexed) == len(rows) == blocks * 4, "duplicate or missing sessions")
    groups = {case: [indexed[b, case] for b in range(1, blocks + 1)] for case in CASES}
    summary, comparisons = [], []
    for case, samples in groups.items():
        row = dict(case=case, launches=blocks)
        for metric in METRICS:
            values = [r[metric] for r in samples]
            ci = (None, None, None) if all(x is None for x in values) else interval(values)
            row[metric], row[metric + "_lo"], row[metric + "_hi"] = ci
        summary.append(row)
    for case, ref in [(c, "vanilla") for c in CASES[1:]] + [("abi", "rust"), ("abi", "wasm")]:
        row = dict(case=case, reference=ref, blocks=blocks)
        for metric in METRICS:
            pairs = [(a[metric], b[metric]) for a, b in zip(groups[case], groups[ref])]
            ci = interval([a - b for a, b in pairs]) if all(None not in p for p in pairs) else (None,) * 3
            row[metric], row[metric + "_lo"], row[metric + "_hi"] = ci
        for metric in PRIMARY:
            ci = relative([r[metric] for r in groups[case]], [r[metric] for r in groups[ref]])
            k = metric + "_pct"
            row[k], row[k + "_lo"], row[k + "_hi"] = ci
        comparisons.append(row)
    primary = next(r for r in comparisons if (r["case"], r["reference"]) == ("abi", "rust"))
    margin = plan["parity_margin_pct"]
    if plan["short"]:
        verdict = "short trial only; no parity conclusion"
    elif primary["fps_pct_lo"] >= -margin and all(primary[k + "_pct_hi"] <= margin for k in PRIMARY[1:]):
        verdict = "within prespecified noninferiority margins for this scene"
    elif primary["fps_pct_hi"] < -margin or any(primary[k + "_pct_lo"] > margin for k in PRIMARY[1:]):
        verdict = "material regression on at least one primary metric"
    else:
        verdict = "inconclusive; retain opt-in default"
    return summary, comparisons, verdict


def analyze(root, plan):
    require(plan["design"] == design(plan["design"]["short"], plan["design"]["seed"]), "changed design")
    d, hashes = plan["design"], plan["artifacts"]
    check_hashes(hashes)
    reference = None
    # All four preflight outputs must pass independently of the measured data.
    end_ns = 0
    require(len(list((root / "preflight").glob("??-*-*/session.json"))) == 4, "missing/extra preflights")
    for n, case in enumerate(d["preflight"], 1):
        reference, _, (start, end) = one(root / "preflight", n, case, PATH, 1, hashes, reference)
        require(start > end_ns, "overlapping or reordered preflight")
        end_ns = end
    sessions, flights = [], []
    order = [(b, c) for b, block in enumerate(d["blocks"], 1) for c in block]
    require(len(list(root.glob("??-*-*/session.json"))) == len(order), "missing or extra launches")
    for n, (b, c) in enumerate(order, 1):
        reference, group, (start, end) = one(root, n, c, d["measured"], d["laps"], hashes, reference)
        require(start > end_ns, "overlapping or reordered launch")
        end_ns = end
        label = dict(session=n, block=b, case=c)
        flights.extend(dict(**label, lap=j, **row, **load) for j, row, load, _ in group)
        sessions.append(dict(**label, **measured([data for _, _, _, data in group])))
    summary, comparisons, verdict = summarize(sessions, d)
    for name, rows in (("flights", flights), ("sessions", sessions),
                       ("summary", summary), ("comparisons", comparisons)):
        export(root, name + ".csv", rows)
    paired = next(r for r in comparisons if (r["case"], r["reference"]) == ("abi", "rust"))
    gain = (not d["short"] and paired["fps_pct_lo"] > d["parity_margin_pct"]
            and all(paired[k + "_pct_hi"] <= d["parity_margin_pct"] for k in PRIMARY[1:]))
    report = dict(verdict=verdict, parity_margin_pct=d["parity_margin_pct"],
                  design=d, artifacts=hashes, preflight="passed", summary=summary, comparisons=comparisons,
                  material_fps_gain_demonstrated=gain, scene_sha256=reference[0], graphics=reference[1],
                  initial_position=reference[2],
                  caveat="Pointwise 95% CIs across paired processes; host allocator only, not guest heaps.")
    (root / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(verdict)
    return report


def run(base, target, root, plan):
    d, hashes = plan["design"], plan["artifacts"]
    preflight = root / "preflight"
    preflight.mkdir()
    reference = None
    # Carry the existing derived cache through preflight and back to the
    # measured series, rather than giving the first measured route a cold cache.
    cache = root / ".horizon-cache"
    pilot_cache = preflight / ".horizon-cache"
    if cache.exists():
        cache.rename(pilot_cache)
    try:
        for n, case in enumerate(d["preflight"], 1):
            session(base, target, preflight, n, pilot=True, monitor=True,
                    measured_command=PATH, measured_laps=1, **settings(case))
            reference, _, _ = one(preflight, n, case, PATH, 1, hashes, reference)
    finally:
        if pilot_cache.exists() and not cache.exists():
            pilot_cache.rename(cache)
    require(artifacts(base, target) == hashes, "artifacts changed during preflight")
    print("All four preflight routes validated; starting measured launches.", flush=True)
    for n, case in enumerate((c for block in d["blocks"] for c in block), 1):
        session(base, target, root, n, pilot=False, monitor=True,
                measured_command=d["measured"], measured_laps=d["laps"], **settings(case))
        reference, _, _ = one(root, n, case, d["measured"], d["laps"], hashes, reference)
        require(artifacts(base, target) == hashes, "artifacts changed during study")
    return analyze(root, plan)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="isolated work directory holding the prepared artifacts")
    parser.add_argument("--target", default="full-game")
    parser.add_argument("--series", default="abi-series")
    parser.add_argument("--short", action="store_true", help="one balanced square; diagnostic only")
    parser.add_argument("--analyze", action="store_true", help="audit existing raw samples without launching")
    args = parser.parse_args()
    for leaf in (args.series, args.target):
        if not leaf or Path(leaf).name != leaf or leaf in (".", ".."):
            parser.error("target and series must be simple directory names inside the work root")
    base = args.root.resolve()
    if args.analyze:
        root = base / args.series
        analyze(root, json.loads((root / "plan.json").read_bytes()))
        return
    if sys.platform != "win32":
        parser.error("live controller uses Windows x64; use the owner's PC for measurements")
    target = base / args.target
    hashes = artifacts(base, target)
    d = design(args.short)
    # Write the prespecified protocol before seed/population or any flight.
    with series_directory(base, args.series) as root:
        plan = dict(design=d, artifacts=hashes)
        (root / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
        exe = target / CLIENT_EXE
        seed_marker = base / "frame-seed/scenario.json"
        if not (base / "frame-seed").exists():
            seed(base, exe)
            seed_marker.write_text(json.dumps(SCENARIO) + "\n", encoding="utf8")
        require(seed_marker.exists() and json.loads(seed_marker.read_bytes()) == SCENARIO,
                "not the full-game benchmark seed; use a fresh work directory")
        marker = base / "herd/scenario.json"
        if not (base / "herd").exists():
            populate(base, exe, fixed_day=True)
            marker.write_text(json.dumps(SCENARIO) + "\n", encoding="utf8")
        require(marker.exists() and json.loads(marker.read_bytes()) == SCENARIO,
                "not the full-game benchmark herd; use a fresh work directory")
        source_cache = base / "herd/game/.horizon-cache"
        if source_cache.exists() and not (root / ".horizon-cache").exists():
            source_cache.rename(root / ".horizon-cache")
        run(base, target, root, plan)


if __name__ == "__main__":
    main()
