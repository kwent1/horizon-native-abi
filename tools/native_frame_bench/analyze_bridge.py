"""Summarize compare.exe CSV output in ns per invocation, preserving paired samples."""
import csv
from collections import defaultdict
import math
from pathlib import Path
import random
import statistics
import sys


def summarize(paths):
    rng = random.Random(716243)
    workloads = defaultdict(list)
    for path in paths:
        blocks = defaultdict(dict)
        with path.open(encoding="utf-8-sig", newline="") as stream:
            for row in csv.DictReader(stream):
                name, block, backend = row["workload"], int(row["block"]), row["backend"]
                pair = blocks[name, block]
                if backend in pair or backend not in ("dylib", "generated"):
                    raise ValueError(f"duplicate or unknown backend in {path}")
                if int(row["order"]) != ((block % 2) ^ (backend == "generated")):
                    raise ValueError(f"wrong AB/BA sequence in {path}")
                ns = float(row["ns_per_hook"])
                if not math.isfinite(ns) or ns <= 0:
                    raise ValueError(f"bad duration in {path}")
                pair[backend] = (ns, int(row["iterations"]), int(row["host_allocations"]),
                                 int(row["guest_allocations"]))
        expected = {"tick": 300_000, "entity_batch": 100_000, "scan_4096": 4_000}
        if set(blocks) != {(name, i) for name in expected for i in range(32)}:
            raise ValueError(f"incomplete data in {path}")
        for (name, _), pair in blocks.items():
            left, right = pair["dylib"], pair["generated"]
            if left[1] != right[1] or left[1] != expected[name]:
                raise ValueError(f"unequal work in {path}")
            workloads[name].append((left, right))

    for name, pairs in workloads.items():
        print(name, len(pairs), "pairs")
        for backend, samples in zip(("dylib", "generated"), zip(*pairs)):
            times, counts, host, guest = zip(*samples)
            print(backend, "calls", sum(counts), "host_alloc", sum(host), "guest_alloc", sum(guest),
                  "median_ns", round(statistics.median(times), 3),
                  "range_ns", (min(times), max(times)))
        # Resample whole adjacent AB/BA cycles, preserving pairing and order balance.
        deltas = [b[0] - a[0] for a, b in pairs]
        cycles = list(zip(deltas[::2], deltas[1::2]))
        dist = sorted(statistics.median([v for cycle in rng.choices(cycles, k=len(cycles))
                                         for v in cycle]) for _ in range(10_000))
        print("median_paired_delta_ns", round(statistics.median(deltas), 3),
              "bootstrap_95pct", (round(dist[249], 3), round(dist[9749], 3)))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("supply one or more independent compare.exe CSV files")
    summarize([Path(arg) for arg in sys.argv[1:]])
