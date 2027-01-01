"""Contract tests for the diagnostic's raw-data audit and paired estimates."""
import csv
import io
import json
import os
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
                self.assertIn("--crate-type=cdylib", args)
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

    def test_untimed_export_limit_does_not_change_optimized_rust_control(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sdk, host, pinned = root / "libmod_api-123.rlib", root / "batch_crossing", root / "pinned.so"
            sdk.write_bytes(b"SDK")
            host.write_bytes(b"host")
            events = root / "events.jsonl"
            events.write_text("\n".join(map(json.dumps, [
                dict(reason="compiler-artifact", target=dict(name="mod_api"), filenames=[str(sdk)]),
                dict(reason="compiler-artifact", target=dict(name="batch_crossing"),
                     filenames=[str(host)], executable=str(host))
            ])), encoding="utf-8")

            def fake_rustc(command, **_):
                args = Path(command[1][1:]).read_text(encoding="utf-8").splitlines()
                self.assertIn("--crate-type=dylib", args)
                self.assertNotIn("--crate-type=cdylib", args)
                for flag in ("-Copt-level=3", "-Clto=thin", "-Ccodegen-units=1", "-Zdylib-lto"):
                    self.assertIn(flag, args)
                pinned.write_bytes(b"optimized control")

            with patch.object(bench.subprocess, "run", side_effect=fake_rustc), patch.object(
                    bench.subprocess, "check_output", return_value="rustc fixture version\n"):
                bench.build_pinned(events, pinned)

    def test_paired_bootstrap(self):
        self.assertEqual(bench.bootstrap([12] * 32), (12, 12, 12))
        # Two cycles always contain a matched +/-10 pair, so resampling cycles keeps the median 0.
        self.assertEqual(bench.bootstrap([-10, 10, -10, 10]), (0, 0, 0))
        with self.assertRaises(ValueError):
            bench.bootstrap([1, 2, 3])


CONTEXT = {"revision": "a" * 40, "target": "x86_64-unknown-linux-gnu",
           "rustc": "rustc fixture\nhost: x86_64-unknown-linux-gnu"}


class Study(unittest.TestCase):
    def fake_build(self, work, feature, mode="release"):
        base = work / "target" / CONTEXT["target"] / ("debug" if mode == "smoke" else "release")
        examples = base / "examples"
        examples.mkdir(parents=True, exist_ok=True)
        profile = {"opt_level": "0" if mode == "smoke" else "3",
                   "debug_assertions": mode == "smoke"}

        def artifact(name, path, executable=False):
            path.write_bytes(name.encode())
            return dict(reason="compiler-artifact", target=dict(name=name),
                        profile=profile, filenames=[str(path)],
                        executable=str(path) if executable else None)

        if feature == "guest":
            return [artifact("batch_crossing_probe", examples / "libbatch_crossing_probe.so")]
        deps = base / "deps"
        deps.mkdir(exist_ok=True)
        return [artifact("mod_api", deps / "libmod_api-123.rlib"),
                artifact("batch_crossing", examples / "batch_crossing", True)]

    def prepared(self, work, mode="smoke"):
        for feature in ("guest", "host"):
            events = self.fake_build(work, feature, mode)
            (work / (feature + "-events.jsonl")).write_text(
                "\n".join(map(json.dumps, events)), encoding="utf-8")
        paths = bench.study_artifacts(work, CONTEXT, mode)
        paths["pinned"].write_bytes(b"exact control")
        receipt = bench.study_receipt(work, CONTEXT, mode)
        (work / "study.json").write_text(json.dumps(receipt), encoding="utf-8")
        return paths

    def test_prepare_builds_both_routes_at_one_explicit_native_target(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve() / "study"
            invocations = []

            def fake_command(command, **kwargs):
                invocations.append(command)
                if command[0] == "cargo":
                    self.assertIn(CONTEXT["target"], command)
                    self.assertNotIn("--release", command)
                    self.assertEqual(kwargs["env"]["CARGO_TARGET_DIR"], str(work / "target"))
                    feature = command[command.index("--features") + 1]
                    events = self.fake_build(work, feature, "smoke")
                    kwargs["stdout"].write("\n".join(map(json.dumps, events)).encode())
                else:
                    args = Path(command[1][1:]).read_text(encoding="utf-8").splitlines()
                    self.assertIn("--target=" + CONTEXT["target"], args)
                    Path(args[args.index("-o") + 1]).write_bytes(b"pinned")

            with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run", side_effect=fake_command), patch.object(
                    bench.subprocess, "check_output", return_value=CONTEXT["rustc"]), patch.dict(
                    os.environ, {}, clear=True):
                bench.prepare(work, smoke=True)
                receipt = bench.validate_study(work)
            self.assertEqual(len(invocations), 3)
            self.assertEqual(receipt["mode"], "smoke")
            self.assertEqual(set(receipt["artifacts"]),
                             {"host", "guest", "sdk", "pinned", "host_events", "guest_events"})

    def test_stale_artifact_or_revision_refused_before_loading(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            artifacts = self.prepared(work)
            for role in ("host", "guest", "sdk", "pinned", "guest_events"):
                with self.subTest(role=role):
                    original = artifacts[role].read_bytes()
                    artifacts[role].write_bytes(original + b"\n")
                    with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                            bench.subprocess, "run") as execute:
                        with self.assertRaises(ValueError):
                            bench.run_study(work)
                        execute.assert_not_called()
                    artifacts[role].write_bytes(original)
            for context in ({**CONTEXT, "revision": "b" * 40},
                            {**CONTEXT, "target": "aarch64-unknown-linux-gnu"},
                            {**CONTEXT, "rustc": "a different compiler"}):
                with patch.object(bench, "checkout_context", return_value=context), patch.object(
                        bench.subprocess, "run") as execute:
                    with self.assertRaises(ValueError):
                        bench.run_study(work)
                    execute.assert_not_called()

    def test_debug_cannot_be_relabelled_as_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            self.prepared(work)
            path = work / "study.json"
            receipt = json.loads(path.read_text(encoding="utf-8"))
            path.write_text(json.dumps({**receipt, "mode": "release"}), encoding="utf-8")
            with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run") as execute:
                with self.assertRaisesRegex(ValueError, "optimization/debug profile"):
                    bench.run_study(work)
                execute.assert_not_called()

    def test_release_profile_rejects_unoptimized_images_even_without_debug_assertions(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            self.prepared(work, mode="release")
            with patch.object(bench, "checkout_context", return_value=CONTEXT):
                self.assertEqual(bench.validate_study(work)["mode"], "release")
                path = work / "guest-events.jsonl"
                event = json.loads(path.read_text(encoding="utf-8"))
                event["profile"]["opt_level"] = "0"
                path.write_text(json.dumps(event), encoding="utf-8")
                with patch.object(bench.subprocess, "run") as execute:
                    with self.assertRaisesRegex(ValueError, "optimization/debug profile"):
                        bench.run_study(work)
                    execute.assert_not_called()

    def test_run_seals_and_requires_the_actual_verified_raw_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            self.prepared(work)

            def fake_run(command, **kwargs):
                self.assertEqual(command[-1], "--smoke")
                self.assertEqual(command[2], bench.sha256(Path(command[1])))
                self.assertEqual(command[4], bench.sha256(Path(command[3])))
                stream = io.StringIO()
                writer = csv.DictWriter(stream, fieldnames=bench.FIELDS)
                writer.writeheader()
                writer.writerows(rows())
                kwargs["stdout"].write(stream.getvalue().encode())

            with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run", side_effect=fake_run), patch.object(
                    bench, "analyze") as analyze:
                bench.run_study(work)
                bench.analyze_study(work)
                analyze.assert_called_once_with(work / "raw.csv")
                analyze.reset_mock()
                raw = work / "raw.csv"
                raw.write_bytes(raw.read_bytes() + b"\n")
                with self.assertRaisesRegex(ValueError, "verified study run"):
                    bench.analyze_study(work)
                analyze.assert_not_called()

    def test_resume_reuses_only_cargo_cache_and_archives_each_attempt(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            (work / "target").mkdir()
            cache = work / "target" / "cache-sentinel"
            cache.write_bytes(b"cargo cache")
            guest_partial = b"old, incomplete guest event\n"
            (work / "guest-events.jsonl").write_bytes(guest_partial)
            examples = work / "target" / CONTEXT["target"] / "debug" / "examples"
            examples.mkdir(parents=True)
            (examples / "exact-batch.so").write_bytes(b"old pinned")
            (examples / "exact-batch.rsp").write_bytes(b"old response")
            (examples / "exact-batch.json").write_bytes(b"old receipt")
            invocations = []
            fail_host = True

            def command(args, **kwargs):
                if args[0] == "cargo":
                    feature = args[args.index("--features") + 1]
                    invocations.append(feature)
                    self.assertEqual(kwargs["env"]["CARGO_TARGET_DIR"], str(work / "target"))
                    self.assertEqual(kwargs["stdout"].tell(), 0)
                    self.assertEqual(cache.read_bytes(), b"cargo cache")
                    if feature == "host" and fail_host:
                        kwargs["stdout"].write(b"partial host\n")
                        raise bench.subprocess.CalledProcessError(1, args)
                    events = self.fake_build(work, feature, "smoke")
                    kwargs["stdout"].write("\n".join(map(json.dumps, events)).encode())
                else:
                    invocations.append("pinned")
                    response = Path(args[1][1:]).read_text(encoding="utf-8").splitlines()
                    Path(response[response.index("-o") + 1]).write_bytes(b"new pinned")

            with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run", side_effect=command), patch.object(
                    bench.subprocess, "check_output", return_value=CONTEXT["rustc"]), patch.dict(
                    os.environ, {}, clear=True):
                with self.assertRaises(bench.subprocess.CalledProcessError):
                    bench.prepare(work, smoke=True, resume=True)
                self.assertFalse((work / "study.json").exists())
                archives = list((work / "incomplete-history").iterdir())
                self.assertEqual(len(archives), 1)
                first = archives[0]
                self.assertEqual((first / "guest-events.jsonl").read_bytes(), guest_partial)
                self.assertEqual((first / "exact-batch.so").read_bytes(), b"old pinned")
                self.assertEqual((first / "exact-batch.rsp").read_bytes(), b"old response")
                self.assertEqual((first / "exact-batch.json").read_bytes(), b"old receipt")
                fail_host = False
                bench.prepare(work, smoke=True, resume=True)
                receipt = bench.validate_study(work)
                with self.assertRaisesRegex(ValueError, "sealed"):
                    bench.prepare(work, smoke=True, resume=True)
            second, = set((work / "incomplete-history").iterdir()) - {first}
            self.assertEqual((second / "host-events.jsonl").read_bytes(), b"partial host\n")
            self.assertEqual((first / "guest-events.jsonl").read_bytes(), guest_partial)
            self.assertEqual(invocations, ["guest", "host", "guest", "host", "pinned"])
            self.assertEqual(receipt["artifacts"]["guest_events"]["sha256"],
                             bench.sha256(work / "guest-events.jsonl"))
            self.assertEqual(receipt["artifacts"]["pinned"]["sha256"],
                             bench.sha256(examples / "exact-batch.so"))

    def test_resume_refuses_prior_results_unrelated_files_and_empty_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp).resolve()
            for index, name in enumerate(("study.json", "raw.csv", "raw.incomplete.csv",
                                          "run.json", "unrelated.txt", None)):
                with self.subTest(name=name):
                    work = top / str(index)
                    (work / "target").mkdir(parents=True)
                    if name is not None:
                        (work / "guest-events.jsonl").write_bytes(b"partial")
                        (work / name).write_bytes(b"do not overwrite")
                    with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                            bench.subprocess, "run") as execute, patch.dict(os.environ, {}, clear=True):
                        with self.assertRaises(ValueError):
                            bench.prepare(work, smoke=True, resume=True)
                        execute.assert_not_called()
                    self.assertFalse((work / "incomplete-history").exists())
                    if name is not None:
                        self.assertEqual((work / name).read_bytes(), b"do not overwrite")

    def test_resume_refuses_mismatching_intent_without_archiving(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp).resolve()
            for index, mismatch in enumerate(({"revision": "b" * 40}, {"rustc": "different"},
                                              {"target": "aarch64-unknown-linux-gnu"},
                                              {"mode": "release"})):
                work = top / str(index)
                work.mkdir()
                marker = work / "preparing.json"
                marker.write_text(json.dumps({"schema": 1, **CONTEXT, "mode": "smoke", **mismatch}),
                                  encoding="utf-8")
                with patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                        bench.subprocess, "run") as execute, patch.dict(os.environ, {}, clear=True):
                    with self.assertRaisesRegex(ValueError, "differs"):
                        bench.prepare(work, smoke=True, resume=True)
                    execute.assert_not_called()
                self.assertTrue(marker.exists())
                self.assertFalse((work / "incomplete-history").exists())

    def test_concurrent_resume_cannot_archive_an_active_attempt(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            (work / "target").mkdir()
            event = work / "guest-events.jsonl"
            event.write_bytes(b"live event stream")
            with bench.preparation_lock(work), patch.object(
                    bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run") as execute, patch.dict(os.environ, {}, clear=True):
                with self.assertRaisesRegex(ValueError, "another preparation is active"):
                    bench.prepare(work, smoke=True, resume=True)
                execute.assert_not_called()
            self.assertEqual(event.read_bytes(), b"live event stream")
            self.assertFalse((work / "incomplete-history").exists())
            # Closing the owner automatically releases the stable lock file.
            with bench.preparation_lock(work):
                self.assertTrue((work / ".prepare.lock").exists())

    def test_resume_refuses_links_in_cache_and_root_aliases(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp).resolve()
            outside = top / "unrelated"
            outside.mkdir()
            (outside / "keep").write_bytes(b"unrelated")
            work = top / "study"
            (work / "target").mkdir(parents=True)
            (work / "guest-events.jsonl").write_bytes(b"partial")
            escaped = work / "target" / "escape"
            alias = top / "alias"
            try:
                escaped.symlink_to(outside, target_is_directory=True)
                alias.symlink_to(work, target_is_directory=True)
            except OSError:
                # Some Windows accounts cannot create symlinks. Exercise the
                # same path checks with modeled links in that environment.
                if escaped.is_symlink():
                    escaped.unlink()
                escaped.mkdir()
                original = Path.resolve

                def linked(path, *args, **kwargs):
                    if path == escaped:
                        return outside
                    if path == alias:
                        return work
                    return original(path, *args, **kwargs)

                guard = patch.object(Path, "resolve", linked)
            else:
                guard = patch.object(bench, "ROOT", bench.ROOT)
            with guard, patch.object(bench, "checkout_context", return_value=CONTEXT), patch.object(
                    bench.subprocess, "run") as execute, patch.dict(os.environ, {}, clear=True):
                for candidate in (work, alias):
                    with self.assertRaisesRegex(ValueError, "symlink"):
                        bench.prepare(candidate, smoke=True, resume=True)
                execute.assert_not_called()
            self.assertEqual((outside / "keep").read_bytes(), b"unrelated")
            self.assertFalse((work / "incomplete-history").exists())


if __name__ == "__main__":
    unittest.main()
