"""Build the exact-SDK control and audit paired existing-API batch-crossing CSV."""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import random
import statistics
import subprocess

WIDTHS = (1, 8, 32, 64)
ROUTES = ("rust_singleton", "rust_batch", "abi_singleton", "abi_batch")
FIELDS = ("mode", "columns", "block", "order", "route", "iterations", "ns_per_hook",
          "host_calls", "abi_crossings", "host_allocations", "guest_allocations")
MASK = (1 << 64) - 1


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build_pinned(events, output, smoke=False):
    """Use the actual host build's Rust dependency artifact, not a separately resolved SDK."""
    rows = [json.loads(line) for line in events.read_text(encoding="utf-8-sig").splitlines()
            if line.strip().startswith("{")]
    artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
    sdk, = [Path(name) for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    host, = [Path(row["executable"]) for row in artifacts
             if row["target"]["name"] == "batch_crossing" and row.get("executable")]
    dirs = sorted({str(Path(name).parent) for row in artifacts for name in row["filenames"]
                   if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    src = (Path(__file__).resolve().parents[2]
           / "crates/horizon-mod-native-bridge/examples/batch_crossing_pinned.rs")
    output = output.resolve()
    output.parent.mkdir(exist_ok=True, parents=True)
    args = ["--edition=2024", "--crate-type=dylib", "-Zthreads=1"]
    if smoke:
        args += ["-Copt-level=0", "-Cdebuginfo=0"]
    else:
        args += ["-Copt-level=3", "-Clto=thin", "-Ccodegen-units=1", "-Zdylib-lto"]
    args += ["--extern", "mod_api=" + str(sdk)]
    args += ["-Ldependency=" + directory for directory in dirs]
    args += [str(src), "-o", str(output)]
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    host_digest, sdk_digest = sha256(host), sha256(sdk)
    subprocess.run(["rustc", "@" + str(response)], check=True,
                   env=dict(os.environ, RUSTC_BOOTSTRAP="1"))
    if host_digest != sha256(host) or sdk_digest != sha256(sdk):
        raise ValueError("host or SDK artifact changed while building pinned probe")
    receipt = {"mode": "smoke" if smoke else "release", "host_sha256": host_digest,
               "sdk_sha256": sdk_digest, "pinned_sha256": sha256(output),
               "rustc": subprocess.check_output(["rustc", "-vV"], text=True).strip()}
    output.with_suffix(".json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, indent=2))


def schedule(blocks):
    """Replay the Rust generator's fixed-seed shuffled/reversed order."""
    seed = 716243
    for n in WIDTHS:
        for block in range(blocks):
            if block % 2 == 0:
                order = list(ROUTES)
                for i in (3, 2, 1):
                    seed ^= (seed << 13) & MASK
                    seed ^= seed >> 7
                    seed ^= (seed << 17) & MASK
                    j = seed % (i + 1)
                    order[i], order[j] = order[j], order[i]
            else:
                order.reverse()
            for pos, route in enumerate(order):
                yield n, block, pos, route


def read_csv(path):
    with path.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.DictReader(stream)
        if tuple(reader.fieldnames or ()) != FIELDS:
            raise ValueError("unexpected benchmark CSV header")
        rows = list(reader)
    modes = {row["mode"] for row in rows}
    if modes not in ({"smoke"}, {"release"}):
        raise ValueError("empty CSV or mixed/unknown modes")
    mode = modes.pop()
    blocks = 4 if mode == "smoke" else 32
    expected = list(schedule(blocks))
    if len(rows) != len(expected):
        raise ValueError("incomplete benchmark CSV")
    grouped = {n: [dict() for _ in range(blocks)] for n in WIDTHS}
    for row, (n, block, pos, route) in zip(rows, expected):
        if None in row or (int(row["columns"]), int(row["block"]),
                           int(row["order"]), row["route"]) != (n, block, pos, route):
            raise ValueError("CSV order differs from randomized paired schedule")
        iterations = int(row["iterations"])
        ns = float(row["ns_per_hook"])
        if iterations != (4 if mode == "smoke" else 65536 // n) or not math.isfinite(ns) or ns <= 0:
            raise ValueError("invalid duration or unequal work")
        singleton = route.endswith("_singleton")
        calls = iterations * (n if singleton else 1)
        if int(row["host_calls"]) != calls or int(row["abi_crossings"]) != (calls if route.startswith("abi_") else 0):
            raise ValueError("host-call/ABI-crossing count differs from the workload")
        host, guest = int(row["host_allocations"]), int(row["guest_allocations"])
        if host < 0 or guest < 0:
            raise ValueError("allocation counters must be nonnegative")
        grouped[n][block][route] = (ns, iterations, calls, host, guest)
    return mode, grouped


def bootstrap(values, seed=716243):
    """Paired 95% percentile bootstrap, resampling entire order-reversed cycles."""
    if len(values) < 4 or len(values) % 2:
        raise ValueError("at least two complete block pairs required")
    cycles = list(zip(values[::2], values[1::2]))
    rng = random.Random(seed)
    medians = sorted(statistics.median([v for cycle in rng.choices(cycles, k=len(cycles))
                                        for v in cycle]) for _ in range(10_000))
    return statistics.median(values), medians[249], medians[9749]


def analyze(path):
    mode, groups = read_csv(path)
    if mode == "smoke":
        print("Smoke: 64 rows, exact order, workload, crossing and allocation counters validated; no timing claim.")
        return
    print("Release: ns per hook (block-level), allocations per hook, paired 95% bootstrap intervals")
    for width, pairs in groups.items():
        print(f"\ncolumns={width}, {len(pairs)} paired blocks")
        for route in ROUTES:
            ns, iterations, calls, host, guest = zip(*(pair[route] for pair in pairs))
            print(f"  {route}: p50 {statistics.median(ns):.3f} ns, "
                  f"p95 {statistics.quantiles(ns, n=20, method='inclusive')[18]:.3f} ns, "
                  f"host calls/hook={sum(calls)/sum(iterations):g}, "
                  f"host alloc/hook={sum(host)/sum(iterations):g}, guest alloc/hook={sum(guest)/sum(iterations):g}")
        for name, before, after in (("Rust batching", "rust_singleton", "rust_batch"),
                                    ("ABI batching", "abi_singleton", "abi_batch"),
                                    ("ABI vs Rust singleton", "rust_singleton", "abi_singleton"),
                                    ("ABI vs Rust batch", "rust_batch", "abi_batch")):
            delta = bootstrap([pair[after][0] - pair[before][0] for pair in pairs])
            ratio = tuple(math.exp(x) for x in bootstrap([math.log(pair[before][0] / pair[after][0]) for pair in pairs]))
            print(f"  {name}: delta ns {delta[0]:.3f} [{delta[1]:.3f}, {delta[2]:.3f}]; "
                  f"speedup {ratio[0]:.3f}x [{ratio[1]:.3f}, {ratio[2]:.3f}]")
    print("Fixture transport/dispatch cost only; no game simulation, rendering, FPS, or portability claim.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("build-pinned")
    build.add_argument("events", type=Path)
    build.add_argument("output", type=Path)
    build.add_argument("--smoke", action="store_true")
    audit = commands.add_parser("analyze")
    audit.add_argument("csv", type=Path)
    args = parser.parse_args()
    if args.command == "build-pinned":
        build_pinned(args.events, args.output, args.smoke)
    else:
        analyze(args.csv)


if __name__ == "__main__":
    main()
