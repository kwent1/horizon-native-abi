"""Invariants of the measured series. Run with python -S -B test_reuse.py."""

import unittest

from analyze_reuse import conditions, metrics
from entities import verify
from reuse import BASE, HALF, ORDER

IDS = list(range(1, 33))


def fixture():
    return dict(
        frames=2,
        frame_ms=[1, 3],
        native_frame=dict(
            counting=True,
            client_alloc=[10, 1200],
            ticks_ns=[3000000, 5000000],
            queries=[[1, 32, sum(IDS), sum(n * n for n in IDS), 0, 0] for _ in range(2)],
            hooks=[[6000, 0, 0, 0], [8000, 0, 0, 0]],
            batch_meter=[[1, 0, 0], [1, 0, 0]],
        ),
    )


class ReuseTests(unittest.TestCase):
    def test_order_inverts_pairs_around_baselines(self):
        self.assertEqual(ORDER, ORDER[::-1])
        self.assertEqual([i for i, key in enumerate(ORDER) if key == BASE], [0, 7, 14])
        self.assertEqual(set(HALF), {(r, b) for r in ("c", "rust", "wasm") for b in (False, True)})

    def test_counters_include_rare_allocations(self):
        data = fixture()
        verify(data, 8, IDS, reuse=True)
        self.assertEqual(metrics([data])["batch_allocs"], 0)
        before = data["native_frame"]
        before["queries"][1][4:] = [3, 64]
        before["batch_meter"][1] = [1, 1, 32]
        verify(data, 8, IDS, reuse=True)
        row = metrics([data])
        self.assertEqual((row["fps"], row["mspt"], row["p99_ms"]), (500, 4, 3))
        self.assertEqual((row["frames_with_batch_allocs"], row["frames_with_hook_allocs"]), (1, 1))
        self.assertEqual((row["batch_allocs"], row["hook_allocs"], row["client_allocs"]), (1, 3, 10))
        self.assertEqual((row["batch_bytes_per_frame"], row["hook_bytes_per_frame"]), (16, 32))

    def test_control_cannot_silently_use_optimized_path(self):
        data = fixture()
        for row in data["native_frame"]["queries"]:
            row[4:] = [8, 1200]
        with self.assertRaises(ValueError):
            verify(data, 8, IDS)
        data["native_frame"]["batch_meter"] = [[0, 0, 0]] * 2
        verify(data, 8, IDS)
        with self.assertRaises(ValueError):
            verify(data, 8, IDS, reuse=True)
        with self.assertRaises(ValueError):
            verify(data, 0, IDS)

    def test_reject_invalid_samples(self):
        for key, value in (
            ("counting", False),
            ("ticks_ns", []),
            ("hooks", []),
            ("client_alloc", [0, 0]),
            ("batch_meter", []),
            ("batch_meter", [[1, 1, 4]] * 2),
            ("batch_meter", [[0, 0, 0]] * 2),
        ):
            with self.subTest(key=key, value=value):
                data = fixture()
                data["native_frame"][key] = value
                with self.assertRaises(ValueError):
                    verify(data, 8, IDS, reuse=True)
        for key, index in (("queries", 0), ("queries", 1), ("queries", 2), ("queries", 3), ("hooks", 3)):
            data = fixture()
            data["native_frame"][key][0][index] += 1
            with self.assertRaises(ValueError):
                verify(data, 8, IDS, reuse=True)
        with self.assertRaises(ValueError):
            verify(fixture(), 8, [1] * 32, reuse=True)

    def test_check_power_and_cpu(self):
        before = dict(
            ac=1, saver=0, utc_ns=10, available_mib=2000, commit_headroom_mib=4000,
            total=10, idle=5, compilers=0,
        )
        after = dict(before, utc_ns=20, total=30, idle=10, compilers=1)
        lap = dict(load=[before, after], sections=50)
        self.assertEqual(conditions(lap)["system_busy_pct"], 75)
        self.assertEqual(conditions(lap)["compilers_after"], 1)
        after["ac"] = 0
        with self.assertRaises(ValueError):
            conditions(lap)
        after.update(ac=1, saver=1)
        with self.assertRaises(ValueError):
            conditions(lap)


if __name__ == "__main__":
    unittest.main()
