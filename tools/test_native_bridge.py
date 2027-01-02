"""Run from the repository using python tools/test_native_bridge.py."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
import tomllib
import unittest
from unittest import mock

import native_abi_package
import native_bridge


class PackageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.mod = self.root / "ordinary mod"
        self.mod.mkdir()
        (self.mod / "Cargo.toml").write_text('[package]\nname="ordinary"\n', encoding="utf-8")
        self.manifest = self.root / "client.toml"
        self.manifest.write_bytes(b'side = "client"\r\ncapabilities = []\r\n')
        self.output = self.root / "package"

    def test_wrap_keeps_original_mod_and_manifest(self):
        before = (self.mod / "Cargo.toml").read_bytes()
        native_bridge.wrap(self.mod, self.manifest, self.output)
        self.assertEqual((self.output / "native-c.toml").read_bytes(), self.manifest.read_bytes())
        package = tomllib.loads((self.output / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(package["lib"]["crate-type"], ["cdylib"])
        self.assertEqual(package["dependencies"]["guest"]["package"], "ordinary")
        self.assertEqual((self.mod / "Cargo.toml").read_bytes(), before)
        self.assertFalse((self.mod / "entry.rs").exists())
        with self.assertRaises(FileExistsError):
            native_bridge.wrap(self.mod, self.manifest, self.output)

    def test_clipboard_is_the_one_capability(self):
        for asked, allowed in [('["clipboard"]', True), ('["files"]', False), ('["clipboard", "files"]', False)]:
            self.manifest.write_text(f'side="client"\ncapabilities={asked}\n', encoding="utf-8")
            if allowed:
                self.assertEqual(native_bridge.manifest_bytes(self.manifest), self.manifest.read_bytes())
            else:
                with self.assertRaises(ValueError):
                    native_bridge.manifest_bytes(self.manifest)

    def test_disallow_internals_and_legacy_server_mods(self):
        for data in [b'[native]\n', b'internals=["engine"]', b'builtin=true']:
            self.manifest.write_bytes(b'side="client"\ncapabilities=[]\n' + data)
            with self.assertRaises(ValueError):
                native_bridge.wrap(self.mod, self.manifest, self.output)
        for side in ("server", "both", "both_optional"):
            with self.subTest(side=side):
                self.manifest.write_bytes(f'side="{side}"\ncapabilities=[]\n'.encode())
                with self.assertRaisesRegex(ValueError, "side: client"):
                    native_bridge.wrap(self.mod, self.manifest, self.output)
                with self.assertRaisesRegex(ValueError, "side: client"):
                    native_bridge.stage(self.manifest, self.manifest, self.output)
        self.assertFalse(self.output.exists())

    def test_a_package_manifest_is_wrapped_but_not_staged(self):
        self.manifest.write_bytes(b'side="client"\ncapabilities=["registries"]\n[abi]\nbridge=1\n')
        native_bridge.wrap(self.mod, self.manifest, self.output)
        self.assertEqual((self.output / "native-c.toml").read_bytes(), self.manifest.read_bytes())
        with self.assertRaisesRegex(ValueError, "pack-abi"):
            native_bridge.stage(self.manifest, self.manifest, self.root / "staged")
        self.manifest.write_bytes(b'side="client"\ncapabilities=[]\n[abi]\nbridge=1\n')
        with self.assertRaises(ValueError):
            native_bridge.wrap(self.mod, self.manifest, self.root / "bare")

    def test_sided_abi_manifests_only_go_into_packages(self):
        for side in ("client", "server", "both", "both_optional"):
            self.manifest.write_bytes(
                f'side="{side}"\ncapabilities=["registries"]\n[abi]\nbridge=1\n'.encode()
            )
            output = self.root / side
            native_bridge.wrap(self.mod, self.manifest, output)
            self.assertEqual((output / "native-c.toml").read_bytes(), self.manifest.read_bytes())
            with self.assertRaisesRegex(ValueError, "pack-abi"):
                native_bridge.stage(self.manifest, self.manifest, self.root / "staged")

    def test_both_optional_does_not_add_other_permissions_or_sides(self):
        for side, capability in (("both_optional", "clipboard"), ("optional", "registries")):
            with self.subTest(side=side, capability=capability):
                self.manifest.write_bytes(
                    f'side="{side}"\ncapabilities=["{capability}"]\n[abi]\nbridge=1\n'.encode()
                )
                with self.assertRaisesRegex(ValueError, "API-only manifest"):
                    native_bridge.wrap(self.mod, self.manifest, self.output)
                self.assertFalse(self.output.exists())

    def test_staging_validates_header_and_binds_digest(self):
        dll = self.root / "probe.dll"
        dll.write_bytes(b"wrong")
        with self.assertRaises(ValueError):
            native_bridge.stage(dll, self.manifest, self.output)
        self.assertFalse(self.output.exists())
        # Only a PE header fixture. The loader performs the full PE and entry checks.
        image = bytearray(96)
        image[:2] = b"MZ"
        image[60] = 64
        image[64:70] = b"PE\0\0\x64\x86"
        image[86:90] = b"\0\x20\x0b\x02"
        dll.write_bytes(image)
        native_bridge.stage(dll, self.manifest, self.output)
        record = json.loads((self.output / "native-bridge.json").read_bytes())
        self.assertEqual(record["sha256"], hashlib.sha256(image).hexdigest())
        self.assertEqual((self.output / "mod.dll").read_bytes(), image)
        self.assertEqual((self.output / "native-c.toml").read_bytes(), self.manifest.read_bytes())


class SidedPackageRunnerTests(unittest.TestCase):
    def test_pinned_control_rejects_nonmatching_host_graph(self):
        def artifacts(host_features, client_features):
            return [
                {"reason": "compiler-artifact", "target": {"name": "horizon_mod_host"},
                 "profile": {"test": True}, "executable": "host-test", "features": host_features},
                {"reason": "compiler-artifact", "target": {"name": "horizon_client"},
                 "features": client_features},
                {"reason": "compiler-artifact", "target": {"name": "mod_api"},
                 "filenames": ["libmod_api-exact.rlib"]},
            ]
        feature = "system-allocator"
        for host, client in (([], []), ([feature], []), ([], [feature])):
            with self.subTest(host=host, client=client):
                with self.assertRaisesRegex(ValueError, "system-allocator host and client"):
                    native_abi_package.pinned_sdk(artifacts(host, client))
        with self.assertRaisesRegex(ValueError, "system-allocator host and client"):
            native_abi_package.pinned_sdk([row for row in artifacts([feature], [feature])
                                          if row["target"]["name"] != "horizon_client"])
        _, api, host = native_abi_package.pinned_sdk(artifacts([feature], [feature]))
        self.assertEqual(api, "libmod_api-exact.rlib")
        self.assertEqual(host, Path("host-test"))

    def test_default_behavior_and_matching_pinned_comparison_run_separately(self):
        pkg = native_abi_package
        libraries = {name: Path(name + ".dll") for name in pkg.PROBES}
        trace = []
        events = [{"reason": "compiler-artifact"}]

        def cargo(*args, env):
            trace.append(("cargo", args, env.copy()))

        def event_builder(*args):
            trace.append(("events", args))
            return events

        def pinned(rows, control):
            self.assertIs(rows, events)
            trace.append(("pinned", control))
            self.assertTrue(control.parent.is_dir())

        with mock.patch.multiple(pkg, cargo=cargo, events=event_builder, pinned=pinned), \
                mock.patch.dict(os.environ, {"HORIZON_ABI_SIDED_PINNED": "stale.dll",
                                             "HORIZON_ABI_SIDED_CHILD": "pinned-dedicated",
                                             "HORIZON_ABI_SIDED_TRACE": "stale.json"}):
            pkg.run_package_tests(libraries)
        self.assertEqual([call[0] for call in trace], ["cargo", "events", "pinned", "cargo"])
        default, build, control, matching = trace
        self.assertIn("generated-native", default[1])
        self.assertNotIn("generated-native,system-allocator", default[1])
        self.assertEqual(default[1][-5:], ("native_c::package", "--", "--include-ignored", "--skip", pkg.MIXED))
        self.assertIn("generated-native,system-allocator", build[1])
        self.assertIn("--no-run", build[1])
        self.assertEqual(matching[1][:-4], build[1][:-1])
        self.assertEqual(matching[1][-4:], (pkg.SIDED_TEST, "--", "--ignored", "--exact"))
        for key in ("HORIZON_ABI_SIDED_PINNED", "HORIZON_ABI_SIDED_CHILD", "HORIZON_ABI_SIDED_TRACE"):
            self.assertNotIn(key, default[2])
        self.assertEqual(matching[2], {**default[2], "HORIZON_ABI_SIDED_PINNED": str(control[1])})
        self.assertEqual(default[2]["HORIZON_ABI_SIDED"],
                         os.pathsep.join(str(libraries[n]) for n in pkg.SIDED))


if __name__ == "__main__":
    unittest.main()
