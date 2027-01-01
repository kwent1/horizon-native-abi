"""Prove the Mac smoke input planner and downloader without fetching Minecraft."""

import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import native_abi_mac_inputs as inputs

VERSION = "26.4.1"
MB = "https://piston-data.mojang.com/v1/objects/"
LIB = "https://libraries.minecraft.net/"


def artifact(payload, url, **other):
    return {"url": url, "size": len(payload), "sha1": hashlib.sha1(payload).hexdigest(), **other}


def library(name, rule_os=None, arch=None):
    data = artifact(name.encode(), LIB + name, path=name.replace(":", "/") + ".jar")
    result = {"name": name, "downloads": {"artifact": data}}
    if rule_os:
        result["rules"] = [{"action": "allow", "os": dict(name=rule_os, **({"arch": arch} if arch else {}))}]
    return result


class InputsTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def fixture(self, wrong_pin=False):
        libraries = [
            library("org.test:common:1"),
            library("org.test:native:1:natives-osx", "osx"),
            library("org.test:native:1:natives-osx-arm64", "osx"),
            library("org.test:windows:1", "windows"),
            library("org.test:linux:1", "linux"),
            library("org.test:intel:1", "osx", "x86_64"),
        ]
        objects = {}
        payloads = {}
        for name in ("minecraft/sounds/music/game.ogg", "minecraft/sounds.json",
                     "minecraft/resourcepacks/programmer_art.zip", "minecraft/font/unifont.zip",
                     "minecraft/lang/en_us.json", "minecraft/textures/gui/title/background/panorama_0.png",
                     "pack.mcmeta"):
            payload = name.encode()
            sha = hashlib.sha1(payload).hexdigest()
            objects[name] = {"hash": sha, "size": len(payload)}
            payloads[f"https://resources.download.minecraft.net/{sha[:2]}/{sha}"] = payload
        index = json.dumps({"objects": objects}).encode()
        client, server = b"client fixture", b"server fixture"
        index_desc = artifact(index, "https://piston-meta.mojang.com/index.json", id="test")
        meta = {
            "id": VERSION, "javaVersion": {"majorVersion": 25},
            "downloads": {"client": artifact(client, MB + "client"), "server": artifact(server, MB + "server")},
            "libraries": libraries, "assetIndex": index_desc,
        }
        manifest = json.dumps(meta).encode()
        lock = {"version": VERSION, "java_major": 25,
                "manifest_sha1": hashlib.sha1(manifest).hexdigest(),
                "client_sha1": "a" * 40 if wrong_pin else meta["downloads"]["client"]["sha1"],
                "server_sha1": meta["downloads"]["server"]["sha1"]}
        (self.root / "lock.json").write_text(json.dumps({"minecraft": lock}))
        payloads.update({f"https://piston-meta.mojang.com/v1/packages/{lock['manifest_sha1']}/{VERSION}.json": manifest,
                         index_desc["url"]: index, MB + "client": client, MB + "server": server})
        payloads.update({lib["downloads"]["artifact"]["url"]: lib["name"].encode() for lib in libraries})

        seen = []

        def fake_fetch(item, root):
            payload = payloads[item.url]
            self.assertEqual(item.sha1, hashlib.sha1(payload).hexdigest())
            if item.size is not None:
                self.assertEqual(item.size, len(payload))
            seen.append(item)
            destination = root / item.path
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(payload)
            return len(payload)
        return fake_fetch, seen, objects

    def test_arm_and_intel_inputs_no_audio(self):
        for arch, expected_native in (("arm64", "natives-osx-arm64"), ("x86_64", "natives-osx")):
            with self.subTest(arch=arch):
                fetch, seen, objects = self.fixture()
                target = self.root / arch
                version, count, total = inputs.prepare(self.root / "lock.json", target, arch, "25.0", fetch)
                self.assertEqual(version, VERSION)
                self.assertEqual(count, len(seen))
                self.assertEqual(total, sum(p.stat().st_size for p in target.rglob("*") if p.is_file()))
                self.assertTrue((target / f"versions/{VERSION}/{VERSION}.jar").is_file())
                self.assertTrue((target / "server.jar").is_file())
                names = [item.url for item in seen]
                self.assertIn(LIB + "org.test:common:1", names)
                self.assertIn(LIB + f"org.test:native:1:{expected_native}", names)
                self.assertNotIn(LIB + "org.test:windows:1", names)
                self.assertEqual(LIB + "org.test:intel:1" in names, arch == "x86_64")
                for name, info in objects.items():
                    sha = info["hash"]
                    path = target / f"assets/objects/{sha[:2]}/{sha}"
                    self.assertEqual(path.exists(), inputs.selected_index_asset(name))
                self.assertFalse(inputs.selected_index_asset("minecraft/sounds/music/game.ogg"))
                self.assertFalse(inputs.selected_index_asset("minecraft/font/unexpected-audio.ogg"))

    def test_linux_and_windows_take_their_own_libraries(self):
        entries = [library("org.test:common:1"),
                   library("org.test:native:1:natives-linux", "linux"),
                   library("org.test:native:1:natives-linux-aarch_64", "linux"),
                   library("org.test:native:1:natives-windows", "windows"),
                   library("org.test:native:1:natives-windows-arm64", "windows"),
                   library("org.test:native:1:natives-macos", "osx")]
        names = {entry["name"] for entry in entries}
        for system in ("linux", "windows"):
            with self.subTest(system=system):
                taken = [entry["name"] for entry in entries
                         if inputs.library_allowed(entry, "x86_64", "10.0", system)
                         and inputs.native_library_matches(entry["name"], names, "x86_64")]
                self.assertEqual(taken, ["org.test:common:1", f"org.test:native:1:natives-{system}"])

    def test_windows_and_linux_get_their_own_libraries(self):
        for system in ("windows", "linux"):
            with self.subTest(system=system):
                fetch, seen, _ = self.fixture()
                inputs.prepare(self.root / "lock.json", self.root / system, "x86_64", "", fetch, system)
                libraries = {item.url.removeprefix(LIB) for item in seen if item.url.startswith(LIB)}
                self.assertEqual(libraries, {"org.test:common:1", f"org.test:{system}:1"})

    def test_pin_and_existing_directory_fail_before_jar_download(self):
        fetch, seen, _ = self.fixture(wrong_pin=True)
        with self.assertRaisesRegex(ValueError, "research lock"):
            inputs.prepare(self.root / "lock.json", self.root / "bad", "arm64", "", fetch)
        self.assertEqual(len(seen), 1)
        with self.assertRaises(FileExistsError):
            inputs.prepare(self.root / "lock.json", self.root / "bad", "arm64", "", fetch)
        self.assertEqual(len(seen), 1)

    def test_output_inside_checkout_is_refused_without_download(self):
        fetch, seen, _ = self.fixture()
        inside = Path(inputs.__file__).resolve().parent / "must-not-stage-game-inputs"
        with self.assertRaisesRegex(ValueError, "outside the checkout"):
            inputs.prepare(self.root / "lock.json", inside, "arm64", "", fetch)
        self.assertEqual(seen, [])
        self.assertFalse(inside.exists())

    def test_unsafe_urls_paths_and_conflicts_are_rejected(self):
        good = "a" * 40
        for url in ("http://libraries.minecraft.net/x", "https://example.com/x",
                    "https://user:pass@piston-data.mojang.com/x"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                inputs.Input(url, "input", good, 1)
        for path in ("/outside", "../outside", "dir/../outside", "a\\b", "C:outside"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                inputs.Input(MB + "x", path, good, 1)
        with self.assertRaisesRegex(ValueError, "conflicting"):
            inputs.unique_inputs([inputs.Input(MB + "a", "input", good, 1),
                                  inputs.Input(MB + "b", "input", good, 1)])

    def test_actual_downloader_writes_only_hash_verified_bytes(self):
        payload = b"not a real game or sound"
        expected = hashlib.sha1(payload).hexdigest()
        item = inputs.Input(MB + "test", "private/item", expected, len(payload))
        with patch.object(inputs, "open_official", return_value=io.BytesIO(payload)):
            self.assertEqual(inputs.download(item, self.root), len(payload))
        self.assertEqual((self.root / "private/item").read_bytes(), payload)
        wrong = inputs.Input(MB + "wrong", "private/wrong", "0" * 40, len(payload))
        with patch.object(inputs, "open_official", return_value=io.BytesIO(payload)):
            with self.assertRaisesRegex(ValueError, "SHA-1"):
                inputs.download(wrong, self.root)
        self.assertFalse((self.root / "private/wrong").exists())
        over = inputs.Input(MB + "over", "private/over", expected, 1)
        with patch.object(inputs, "open_official", return_value=io.BytesIO(payload)):
            with self.assertRaisesRegex(ValueError, "size"):
                inputs.download(over, self.root)
        self.assertFalse((self.root / "private/over").exists())


if __name__ == "__main__":
    unittest.main()
