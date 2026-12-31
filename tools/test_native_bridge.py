"""Run from the repository using python tools/test_native_bridge.py."""
import hashlib
import json
from pathlib import Path
import tempfile
import tomllib
import unittest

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
        self.manifest.write_bytes(b'side="server"\ncapabilities=[]\n')
        with self.assertRaises(ValueError):
            native_bridge.wrap(self.mod, self.manifest, self.output)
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
        for side in ("server", "both"):
            self.manifest.write_bytes(
                f'side="{side}"\ncapabilities=["registries"]\n[abi]\nbridge=1\n'.encode()
            )
            output = self.root / side
            native_bridge.wrap(self.mod, self.manifest, output)
            self.assertEqual((output / "native-c.toml").read_bytes(), self.manifest.read_bytes())
            with self.assertRaisesRegex(ValueError, "pack-abi"):
                native_bridge.stage(self.manifest, self.manifest, self.root / "staged")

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


if __name__ == "__main__":
    unittest.main()
