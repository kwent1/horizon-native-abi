"""Focused helper tests for the authentic server E2E driver.

These tiny synthetic records test the driver's checks and scratch mutations,
not Horizon's compiler, native ABI, game, or SDK admission. The real E2E
driver requires matching authentic author outputs on a clean player runner.
"""
import hashlib
import json
from pathlib import Path
import sys
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

if __package__:
    from . import prebuilt_server_check as server
else:
    import prebuilt_server_check as server

COMMIT = "a" * 40
TARGET = "x86_64-unknown-linux-gnu" if sys.platform != "win32" else "x86_64-pc-windows-gnu"
SUFFIX = ".dll" if sys.platform == "win32" else ".so"
RUST = "1.101.0"
RUSTC = f"rustc {RUST} ({'b' * 9} 2026-11-01)\ncommit-hash: {'b' * 40}\nhost: {TARGET}\nrelease: {RUST}"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sdk_fixture(path, side):
    files = {
        f"bin/{server.CLIENT}": f"{side} executable".encode(),
        f"deps/game{SUFFIX}": f"{side} shared library".encode(),
    }
    for name, body in files.items():
        file = path / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(body)
    identity = {
        "commit": COMMIT, "target": TARGET, "rustc": RUSTC,
        "package_format": 1, "profile": "release", "side": side,
        "files": {name: digest(body) for name, body in files.items()},
        "slices": {"runtime": list(files)},
    }
    (path / server.IDENTITY).write_bytes(server.json_bytes(identity))
    return server.Sdk(path, side)


def archive_fixture(path, sdks, source):
    manifest = (server.FIXTURE / server.MANIFEST).read_bytes().replace(b'"HEAD"', f'"{COMMIT}"'.encode())
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr(server.MANIFEST, manifest)
        archive.writestr("Cargo.toml", (server.FIXTURE / "Cargo.toml").read_bytes())
        if source:
            archive.writestr("src/lib.rs", b"synthetic source")
    with zipfile.ZipFile(path) as archive:
        retained = server.retained_sha(archive, server.entries(archive))
    with zipfile.ZipFile(path, "a") as archive:
        for sdk in sdks:
            libraries = []
            for role in ("mod", "patch", "support"):
                file = role + SUFFIX
                body = f"{sdk.side} {role}".encode()
                archive.writestr(sdk.slot() + file, body)
                libraries.append({"file": file, "sha256": digest(body), "role": role,
                                  "identity": role if role != "support" else ""})
            record = {
                "version": 3 if sdk.side == "server" else 1,
                "mod": server.ID, "mod_version": server.MOD_VERSION,
                "horizon": COMMIT, "target": TARGET, "rust": RUST,
                "sdk_sha256": sdk.digest, "source_sha256": "c" * 64,
                "libraries": libraries, "lines": ["game::startup"], "patches": ["game::missing"], "link": "d" * 64,
            }
            if sdk.side == "server":
                record["server"] = {"rustc": RUSTC, "profile": "release", "retained_sha256": retained}
                record["link"] = server.server_link(record)
            archive.writestr(sdk.slot() + "build.json", server.json_bytes(record))
    return path


class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.client = sdk_fixture(self.root / "client-sdk", "client")
        self.server = sdk_fixture(self.root / "server-sdk", "server")
        self.source = archive_fixture(self.root / "source.hmod", [self.client, self.server], True)
        self.closed = archive_fixture(self.root / "closed.hmod", [self.client, self.server], False)

    def test_pair_requires_matching_exact_identity_and_actual_runtime_bytes(self):
        client, dedicated = server.sdk_pair(self.client.path, self.server.path)
        self.assertEqual(client.target, dedicated.target)
        self.assertIn(server.ENGINE, dedicated.runtime)
        self.assertNotIn(server.CLIENT, dedicated.runtime)
        with self.assertRaisesRegex(RuntimeError, "expected optimized"):
            server.sdk_pair(dedicated.path, client.path)
        identity = dedicated.path / server.IDENTITY
        original = identity.read_bytes()
        body = json.loads(original)
        body["rustc"] = RUSTC.replace("b" * 40, "0" * 40)
        identity.write_bytes(server.json_bytes(body))
        with self.assertRaisesRegex(RuntimeError, "complete compiler fingerprint"):
            server.sdk_pair(client.path, dedicated.path)
        identity.write_bytes(original)
        executable = dedicated.path / "bin" / server.CLIENT
        executable.write_bytes(server.flip(executable.read_bytes()))
        with self.assertRaisesRegex(RuntimeError, "SDK runtime bytes differ"):
            server.sdk_pair(client.path, dedicated.path)

    def test_actual_zip_inventory_and_source_role_checks(self):
        source = server.archive_records(self.source, [self.client, self.server], True)
        closed = server.archive_records(self.closed, [self.client, self.server], False)
        self.assertEqual(source, closed)
        self.assertEqual(source["server"]["server"]["rustc"], RUSTC)
        self.assertNotIn("server", source["client"])
        with self.assertRaisesRegex(RuntimeError, "wrong source variant"):
            server.archive_records(self.source, [self.client, self.server], False)
        with self.assertRaisesRegex(RuntimeError, "extra role-slot"):
            server.archive_records(self.source, [self.server], True)

    def test_mutants_are_each_independent_and_originals_unchanged(self):
        before = [server.sha256(path) for path in (self.source, self.closed)]
        seen = set()
        prefix = self.server.slot()
        record_path = prefix + "build.json"
        with zipfile.ZipFile(self.source) as archive:
            original = json.loads(archive.read(record_path))
            mod, = [lib for lib in original["libraries"] if lib["role"] == "mod"]
            image = prefix + mod["file"]
            original_bytes = archive.read(image)
        for name, mutant, reasons, strict in server.package_mutations(
                self.source, self.closed, self.client, self.server, self.root):
            self.assertNotIn(name, seen)
            seen.add(name)
            self.assertTrue(reasons)
            with zipfile.ZipFile(mutant) as archive:
                names = server.entries(archive)
                if name == "client-slot-only":
                    self.assertFalse(any(n.startswith(prefix) for n in names))
                    self.assertIn(self.client.slot() + "build.json", names)
                elif name == "wrong-role-slot":
                    self.assertEqual(json.loads(archive.read(record_path))["version"], 1)
                elif name == "missing-record":
                    self.assertNotIn(record_path, names)
                    self.assertIn(image, names)
                    self.assertFalse(strict)
                elif name == "missing-library":
                    self.assertNotIn(image, names)
                    self.assertIn(record_path, names)
                elif name == "wrong-compiler":
                    changed = json.loads(archive.read(record_path))
                    self.assertNotEqual(changed["server"]["rustc"], RUSTC)
                    self.assertEqual(changed["sdk_sha256"], original["sdk_sha256"])
                    self.assertEqual(changed["link"], server.server_link(changed))
                    self.assertNotEqual(changed["link"], original["link"])
                elif name == "same-length-library-tamper":
                    altered = archive.read(image)
                    self.assertEqual(len(altered), len(original_bytes))
                    self.assertNotEqual(altered, original_bytes)
                elif name == "closed-retained-tamper":
                    self.assertFalse(any(n.startswith("src/") for n in names))
                    self.assertNotEqual(server.retained_sha(archive, names), original["server"]["retained_sha256"])
            self.assertEqual([server.sha256(path) for path in (self.source, self.closed)], before)
        self.assertEqual(seen, {"client-slot-only", "source-only", "wrong-role-slot", "missing-record",
                                "missing-library", "wrong-target", "wrong-profile", "wrong-compiler", "client-only-manifest",
                                "same-length-library-tamper", "closed-retained-tamper"})

    def test_clone_tamper_cannot_write_through_to_genuine_sdk(self):
        executable = f"bin/{server.CLIENT}"
        original = (self.server.path / executable).read_bytes()
        copy = server.clone_sdk(self.server.path, self.root / "sdk-copy", executable, server.flip)
        self.assertEqual(len((copy / executable).read_bytes()), len(original))
        self.assertNotEqual((copy / executable).read_bytes(), original)
        self.assertEqual((self.server.path / executable).read_bytes(), original)
        self.assertEqual(server.sha256(copy / server.IDENTITY), self.server.digest)
        with self.assertRaisesRegex(RuntimeError, "SDK runtime bytes differ"):
            server.Sdk(copy, "server").verify()
        with self.assertRaisesRegex(RuntimeError, "refuse overwriting"):
            server.clone_sdk(self.server.path, copy, executable, server.flip)

    def test_check_install_binds_both_roles_and_real_bytes(self):
        records = server.archive_records(self.source, [self.client, self.server], True)
        for sdk in (self.client, self.server):
            with self.subTest(role=sdk.side):
                out = self.root / sdk.side
                out.mkdir()
                for name in sdk.runtime:
                    path = f"bin/{server.CLIENT}" if name in (server.CLIENT, server.ENGINE) else f"deps/{name}"
                    (out / name).write_bytes((sdk.path / path).read_bytes())
                record = records[sdk.side]
                rows = []
                with zipfile.ZipFile(self.source) as archive:
                    for library in record["libraries"]:
                        name = library["file"]
                        (out / name).write_bytes(archive.read(sdk.slot() + name))
                        if library["role"] != "support":
                            rows.append({"file": name, "kind": library["role"], "identity": library["identity"],
                                         "sha256": library["sha256"], "mod": server.ID})
                ready = {
                    "target": sdk.side, "horizon": COMMIT, "route": "ready", "prebuilt_only": True,
                    "ready_sdk_sha256": sdk.digest, "mods": [{"id": server.ID}],
                    "libraries": rows,
                }
                if sdk.side == "server":
                    ready.update(ready_server_rustc=RUSTC, ready_server_sdk_profile="release",
                                 rust_target=TARGET, ready_server_sdk_files=sdk.runtime)
                (out / "native-mods.json").write_bytes(server.json_bytes(ready))
                server.check_install(out, sdk, record)
                own, = [lib for lib in record["libraries"] if lib["role"] == "mod"]
                image = out / own["file"]
                image.write_bytes(server.flip(image.read_bytes()))
                with self.assertRaisesRegex(RuntimeError, "wrong installed .* library bytes"):
                    server.check_install(out, sdk, record)

    def test_real_subprocess_probe_rejects_compile_and_tool_population(self):
        player = server.new_player(Path(sys.executable), self.client, self.server.path,
                                   self.root / "player", self.source)
        self.assertEqual(Path(player.environment["PATH"]), player.root / "no-programs")
        self.assertNotIn("RUSTC_WRAPPER", player.environment)
        before = server.installation_state(player)
        server.run_player(player, ["-c", "print('ready test process')"], success=True)
        self.assertEqual(server.installation_state(player), before)
        with self.assertRaisesRegex(RuntimeError, "compiler/download progress"):
            server.run_player(player, ["-c", "print('Building horizon-mixins (once)')"], success=True)
        with self.assertRaisesRegex(RuntimeError, "launcher populated"):
            server.run_player(player, ["-c", "import os; from pathlib import Path;"
                                      "(Path(os.environ['RUSTUP_HOME'])/'unexpected').touch()"], success=True)

    @unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("cc"), "Linux author cc required")
    def test_real_network_guard_is_loaded_and_catches_socket_attempt(self):
        # Compile only the existing tiny CI guard, not the SDK or a game.
        # An attempted AF_INET socket is denied before it can make a connection.
        shim = self.root / "network_guard.so"
        subprocess.run(["cc", "-shared", "-fPIC", str(server.ROOT / "tools/ci/network_guard.c"),
                        "-ldl", "-o", str(shim)], check=True)
        player = server.new_player(Path(sys.executable), self.client, self.server.path,
                                   self.root / "player", self.source)
        server.run_player(player, ["-c", "print('no network')"], success=True, network_guard=shim)
        with self.assertRaisesRegex(RuntimeError, "network attempt"):
            server.run_player(player, ["-c", "import socket; socket.socket()"],
                              success=False, network_guard=shim)

    def test_launch_asserts_exact_role_marker_and_status(self):
        for sdk in (self.client, self.server):
            with self.subTest(role=sdk.side):
                root = self.root / (sdk.side + "-startup")
                root.mkdir()
                folder = root / "version"
                folder.mkdir()
                (folder / (server.ENGINE if sdk.side == "server" else server.CLIENT)).touch()
                computer = SimpleNamespace(root=root, environment={})
                marker = "true" if sdk.side == "server" else "false"
                marker_line = f"{server.MARKER}{marker}\n"
                shown = Path("no-resources") / server.BODY_SUFFIX
                text = f"{marker_line}{server.NO_RESOURCES}: no horizon-resources.json in {shown}\n"
                if sdk.side == "client":
                    text += server.OFFICIAL_PARTS + "\n"
                text += server.RETURN_MARKER
                with patch.object(server.subprocess, "run", return_value=SimpleNamespace(returncode=1, stdout=text)) as run:
                    server.launch(computer, folder, sdk.side == "server")
                    command = run.call_args.args[0]
                    self.assertEqual("--dedicated" in command, sdk.side == "server")
                    self.assertEqual("--headless" in command, sdk.side == "client")
                # A HEAD marker alone is not proof of function-body and RETURN mixins.
                shutil.rmtree(root / "startup")
                with patch.object(server.subprocess, "run", return_value=SimpleNamespace(
                        returncode=1, stdout=text.replace(server.RETURN_MARKER, ""))):
                    with self.assertRaisesRegex(RuntimeError, "function-body or RETURN"):
                        server.launch(computer, folder, sdk.side == "server")
                # Duplicate callbacks are not success, even when the stop reason is correct.
                shutil.rmtree(root / "startup")
                with patch.object(server.subprocess, "run", return_value=SimpleNamespace(
                        returncode=1, stdout=marker_line + text)):
                    with self.assertRaisesRegex(RuntimeError, "startup patch did not run once"):
                        server.launch(computer, folder, sdk.side == "server")


if __name__ == "__main__":
    unittest.main()
