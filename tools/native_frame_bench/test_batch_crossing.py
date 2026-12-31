"""Contract tests for the diagnostic's raw-data audit and paired estimates."""
import csv
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import batch_crossing as bench


def rows(mode="smoke"):
    blocks = 4 if mode == "smoke" else 32
    result = []
    for n, block, pos, route in bench.schedule(blocks):
        iterations = 4 if mode == "smoke" else 65536 // n
        calls = iterations * (n if route.endswith("_singleton") else 1)
        result.append(dict(mode=mode, columns=n, block=block, order=pos, route=route,
                           iterations=iterations, ns_per_hook=100, host_calls=calls,
                           abi_crossings=calls if route.startswith("abi_") else 0,
                           host_allocations=calls, guest_allocations=0))
    return result


class Audit(unittest.TestCase):
    def read(self, data):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "sample.csv"
            with path.open("w", newline="", encoding="utf-8") as stream:
                writer = csv.DictWriter(stream, fieldnames=bench.FIELDS)
                writer.writeheader()
                writer.writerows(data)
            return bench.read_csv(path)

    def test_smoke_and_release(self):
        for mode in ("smoke", "release"):
            found, grouped = self.read(rows(mode))
            self.assertEqual(found, mode)
            self.assertEqual(set(grouped), set(bench.WIDTHS))
            self.assertEqual(len(grouped[1]), 4 if mode == "smoke" else 32)

    def test_orders_reverse_and_vary(self):
        data = rows()
        self.assertEqual([r["route"] for r in data[:4]], [r["route"] for r in data[4:8]][::-1])
        self.assertNotEqual([r["route"] for r in data[:4]], [r["route"] for r in data[8:12]])

    def test_rejects_bad_raw_data(self):
        for key, value in (("mode", "release"), ("columns", 16), ("order", 7),
                           ("route", "abi_batch"), ("iterations", 0), ("ns_per_hook", "nan"),
                           ("host_calls", 0), ("abi_crossings", -1), ("guest_allocations", -1)):
            with self.subTest(key=key):
                data = rows()
                # Replace a value with a different one (route must vary from original).
                if key == "route" and data[0][key] == value:
                    value = "rust_batch"
                data[0][key] = value
                with self.assertRaises(ValueError):
                    self.read(data)
        with self.assertRaises(ValueError):
            self.read(rows()[:-1])

    def test_pinned_builder_uses_actual_artifact_and_checks_it_stays_fixed(self):
        # This isolates the command/receipt contract, not a substitute for a real dylib build.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sdk, host = root / "libmod_api-123.rlib", root / "batch_crossing"
            sdk.write_bytes(b"SDK")
            host.write_bytes(b"host executable")
            events, pinned = root / "events.jsonl", root / "pinned.so"
            event_rows = [dict(reason="compiler-artifact", target=dict(name="mod_api"),
                               filenames=[str(sdk)]),
                          dict(reason="compiler-artifact", target=dict(name="batch_crossing"),
                               filenames=[str(host)], executable=str(host))]
            events.write_text("\n".join(map(json.dumps, event_rows)), encoding="utf-8")

            def fake_rustc(command, **_):
                args = Path(command[1][1:]).read_text(encoding="utf-8").splitlines()
                self.assertIn("mod_api=" + str(sdk), args)
                self.assertIn(str(pinned), args)
                self.assertIn("-Copt-level=0", args)
                self.assertIn("-Zthreads=1", args)
                pinned.write_bytes(b"control")

            with patch.object(bench.subprocess, "run", side_effect=fake_rustc), patch.object(
                    bench.subprocess, "check_output", return_value="rustc fixture version\n"):
                bench.build_pinned(events, pinned, smoke=True)
            receipt = json.loads(pinned.with_suffix(".json").read_text(encoding="utf-8"))
            self.assertEqual(receipt["host_sha256"], bench.sha256(host))
            self.assertEqual(receipt["sdk_sha256"], bench.sha256(sdk))
            self.assertEqual(receipt["pinned_sha256"], bench.sha256(pinned))

            def changed_sdk(command, **kwargs):
                fake_rustc(command, **kwargs)
                sdk.write_bytes(b"changed SDK")

            with patch.object(bench.subprocess, "run", side_effect=changed_sdk):
                with self.assertRaisesRegex(ValueError, "artifact changed"):
                    bench.build_pinned(events, pinned, smoke=True)

    def test_paired_bootstrap(self):
        self.assertEqual(bench.bootstrap([12] * 32), (12, 12, 12))
        # Two cycles always contain a matched +/-10 pair, so resampling cycles keeps the median 0.
        self.assertEqual(bench.bootstrap([-10, 10, -10, 10]), (0, 0, 0))
        with self.assertRaises(ValueError):
            bench.bootstrap([1, 2, 3])


if __name__ == "__main__":
    unittest.main()
