"""Verify the counterbalanced release design and the nested profile calculation."""

from collections import Counter
import itertools
import json
import unittest

from analyze_release import profile_rows
from release import BLOCKS, ORDER, inputs, settings


class ReleaseTests(unittest.TestCase):
    def test_controls_span_the_run_and_balance_position_and_neighbors(self):
        self.assertEqual([i for i, k in enumerate(ORDER) if k == "vanilla"], [0, 9, 18])
        cases = {"rust", "rows", "ids", "wasm"}
        for series in [*BLOCKS, *zip(*BLOCKS)]:
            self.assertEqual(set(series), cases)
        pairs = Counter(pair for block in BLOCKS for pair in zip(block, block[1:]))
        self.assertEqual(pairs, Counter(itertools.permutations(cases, 2)))
        self.assertTrue(all(not settings(c, False)["profile"] for c in ORDER))

    def test_preflight_tick_does_not_replace_the_command_or_endpoint(self):
        meta = dict(
            inputs="save",
            client="game",
            rust="dll",
            revision="test",
            command="fly",
            start=[136.5, 93, 68.5],
            laps=[{}, dict(end=[136.5, 93, 68.5], loading=False), dict(graphics={})],
        )
        ref = inputs(meta)
        meta["start"][1] = 92.92
        self.assertEqual(inputs(meta), ref)
        meta["command"] = "different"
        self.assertNotEqual(inputs(meta), ref)
        meta["laps"][1]["end"][1] = 92.92
        with self.assertRaises(ValueError):
            inputs(meta)

    def test_outside_time_is_per_sample(self):
        log = "native-c stages_ns=" + json.dumps([[100, 4000, 0, 0], [0, 9000, 100, 0]] * 1024)
        rows = {r["stage"]: r for r in profile_rows("ids", log)}
        self.assertEqual(rows["outside_query"]["p50_ns"], 100)
        self.assertEqual(rows["callback"]["p95_ns"], 9100)
        self.assertEqual(rows["callback"]["mean_ns"], 6600)

    def test_profile_rejects_missing_and_partial_batches(self):
        for log in (
            "",
            "native-c stages_ns=[[1,2,3,4]]",
            "native-c stages_ns=" + json.dumps([[1, -1, 3, 4]] * 2048),
        ):
            with self.assertRaises(ValueError):
                list(profile_rows("rows", log))


if __name__ == "__main__":
    unittest.main()
