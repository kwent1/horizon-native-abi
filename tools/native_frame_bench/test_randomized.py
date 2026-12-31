"""Verify order balance, sample weighting and block-level confidence intervals."""

from collections import Counter
from itertools import permutations
import math
import unittest

from analyze_randomized import BLOCKS, interval, measured, paired_fps, sensitivity, summarize
from randomized import CASES, COMMAND, LAPS, design
from release import settings
from test_reuse import fixture


def sample():
    return dict(
        fixture(),
        cpu_ms=[0.8, 2.2],
        gpu_ms=[0.15, 0.25],
        phases_avg_ms=dict(update=0.1, tick=0.2, prepare=0.4, render=0.8),
    )


class RandomizedTests(unittest.TestCase):
    def test_randomization_and_balance(self):
        plan = design()
        self.assertEqual(plan, design(plan["seed"]))
        self.assertNotEqual(plan["blocks"], design(plan["seed"] + 1)["blocks"])
        self.assertEqual(plan["measured"], [COMMAND] * LAPS)
        self.assertGreater(float(COMMAND.split()[7]), float(plan["warmups"][0].split()[7]))
        self.assertEqual(len(plan["blocks"]), BLOCKS)
        for square in (plan["blocks"][:6], plan["blocks"][6:]):
            for row in [*square, *zip(*square)]:
                self.assertEqual(Counter(row), Counter(CASES))
            pairs = Counter(p for row in square for p in zip(row, row[1:]))
            self.assertEqual(pairs, Counter(permutations(CASES, 2)))

    def test_one_change_per_diagnostic(self):
        fallback = settings("fallback", False)
        self.assertEqual(dict(fallback, rows_only=False), settings("ids", False))
        self.assertEqual(dict(fallback, package="full-rows"), settings("rows", False))
        self.assertFalse(any(settings(c, False)["profile"] for c in CASES))

    def test_known_interval_and_incomplete_data(self):
        point, lo, hi = interval(list(range(1, 13)))
        # The sample variance of 1..12 is 13.
        self.assertEqual(point, 6.5)
        self.assertAlmostEqual(hi - point, 2.20098516 * math.sqrt(13 / 12))
        self.assertAlmostEqual(point - lo, hi - point)
        for invalid in ([1] * 11, [1] * 13, [1] * 11 + [float("nan")]):
            with self.assertRaises(ValueError):
                interval(invalid)
        with self.assertRaises(ValueError):
            paired_fps([1] * BLOCKS, [1] * (BLOCKS - 1))

    def test_geometric_ratio_and_inverse_bounds(self):
        a = [2, 0.5] * 6
        b = [1] * BLOCKS
        self.assertAlmostEqual(paired_fps(a, b)[0], 0)
        point, lo, hi = paired_fps([2 * x for x in a], b)
        self.assertAlmostEqual(point, 100)
        self.assertLess(lo, point)
        self.assertAlmostEqual((1 + lo / 100) * (1 + hi / 100), 4)

    def test_frame_budget_uses_means_and_distinct_timers(self):
        row = measured([sample(), sample()])
        self.assertEqual(row["fps"], 500)
        self.assertEqual(row["hook_us"], 7)
        self.assertEqual(row["outside_us"], 1993)
        self.assertEqual(row["frame_minus_cpu_us"], 500)
        self.assertEqual(row["prepare_minus_hook_us"], 393)
        self.assertEqual(row["gpu_us"], 200)
        self.assertEqual(row["mspt"], 4)

    def test_reordered_sessions_still_match_blocks(self):
        base = measured([sample()])
        records = [
            dict(base, case=c, block=i, fps=i * (90 if c == "ids" else 100))
            for i, block in enumerate(design()["blocks"], 1)
            for c in block
        ]
        _, results = summarize(records[::-1])
        ids = next(x for x in results if x["case"] == "ids" and x["reference"] == "rows")
        for suffix in ("", "_lo", "_hi"):
            self.assertAlmostEqual(ids["fps_pct" + suffix], -10)
        self.assertEqual(ids["wins"], 0)
        first = next(sensitivity(records))
        self.assertEqual(first["case"], "rust")
        for key in ("omit_one_min_pct", "omit_one_max_pct", "bootstrap_lo_pct", "bootstrap_hi_pct"):
            self.assertEqual(first[key], 0)
        for row in records:
            if row["case"] == "rust" and row["block"] == 1:
                row["fps"] *= 2
        first = next(sensitivity(records))
        self.assertEqual(first["omit_one_min_pct"], 0)
        self.assertAlmostEqual(first["omit_one_max_pct"], 100 * (2 ** (1 / 11) - 1))
        self.assertGreater(first["bootstrap_hi_pct"], 0)
        with self.assertRaises(ValueError):
            summarize([*records[:-1], records[0]])


if __name__ == "__main__":
    unittest.main()
