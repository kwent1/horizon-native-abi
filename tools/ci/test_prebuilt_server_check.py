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
import struct
import tarfile
import tomllib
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


def sdk_fixture(path, side, revision=COMMIT):
    executable = f"{side} executable".encode()
    if sys.platform == "win32":
        # The real player helper verifies the installed base PE machine.
        header = bytearray(70)
        header[:2] = b"MZ"
        struct.pack_into("<I", header, 0x3C, 64)
        header[64:68] = b"PE\0\0"
        struct.pack_into("<H", header, 68, 0x8664)
        executable = bytes(header) + executable
    files = {
        f"bin/{server.CLIENT}": executable,
        f"deps/game{SUFFIX}": f"{side} shared library".encode(),
    }
    for name, body in files.items():
        file = path / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(body)
    identity = {
        "commit": revision, "target": TARGET, "rustc": RUSTC,
        "package_format": 1, "profile": "release", "side": side,
        "files": {name: digest(body) for name, body in files.items()},
        "slices": {"runtime": list(files)},
    }
    (path / server.IDENTITY).write_bytes(server.json_bytes(identity))
    return server.Sdk(path, side)


def archive_fixture(path, sdks, source):
    manifest = (server.FIXTURE / server.MANIFEST).read_bytes().replace(
        b'horizon = "HEAD"', f'horizon = "{COMMIT}"'.encode(),
    )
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

    def test_binding_only_changes_native_identity_not_real_head_kinds(self):
        template = tomllib.loads((server.FIXTURE / server.MANIFEST).read_text(encoding="utf-8"))
        source = server.author_sources(self.root / "author-source", COMMIT)
        bound = tomllib.loads((source / server.MANIFEST).read_text(encoding="utf-8"))
        identity = bound["native"]
        self.assertEqual(identity["game"], server.positive.lab.VERSION)
        self.assertEqual(identity["horizon"], COMMIT)
        self.assertRegex(identity["mixins"], r"^[0-9a-f]{40}$")
        for key in ("horizon", "game", "mixins"):
            template["native"][key] = identity[key]
        self.assertEqual(bound, template)
        hooks = {hook["id"]: hook for hook in identity["mixin"]}
        self.assertEqual([hooks[name]["kind"] for name in ("head", "made", "inside", "returned")],
                         ["HEAD", "HEAD", "MODIFY_EXPRESSION_VALUE", "RETURN"])
        self.assertEqual(hooks["made"]["target"], hooks["inside"]["target"])
        self.assertEqual((hooks["inside"]["target"], hooks["inside"]["selector"]),
                         ("horizon_client::game::startup_progress::ModProgress::new", "Mutex::default()"))
        for hook in hooks.values():
            self.assertTrue((source / hook["helper"]).is_file())

    def test_real_computer_uses_client_base_and_author_archives_the_selected_revision_for_each_role(self):
        # A tiny genuine Git tree exercises Computer's author archive behavior
        # without copying the game tree in a helper test. No toolchain is run.
        git = self.root / "revision"
        git.mkdir()

        def run_git(*args):
            return subprocess.check_output(["git", "-c", "user.name=Fixture", "-c", "user.email=test@invalid",
                                            "-c", "commit.gpgsign=false", *args], cwd=git, text=True).strip()

        run_git("init", "-q")
        (git / "checked-input").write_text("recorded source", encoding="utf-8")
        run_git("add", "checked-input")
        run_git("commit", "-qm", "fixture")
        revision = run_git("rev-parse", "HEAD")
        client = sdk_fixture(self.root / "author-client", "client", revision)
        dedicated = sdk_fixture(self.root / "author-server", "server", revision)
        # Source archiving must read the committed tree, not modified working files.
        (git / "checked-input").write_text("different working source", encoding="utf-8")
        with patch.object(server.positive, "ROOT", git):
            for sdk in (client, dedicated):
                with self.subTest(role=sdk.side):
                    author = server.role_computer(self.root / "launcher", client, sdk.path,
                                                  self.root / (sdk.side + "-author"), rust=True)
                    version = author.home / "versions" / server.positive.VERSION
                    base = (version / server.CLIENT).read_bytes()
                    self.assertEqual(base, (client.path / "bin" / server.CLIENT).read_bytes())
                    self.assertNotEqual(base, (dedicated.path / "bin" / server.CLIENT).read_bytes())
                    self.assertEqual(author.environment["HORIZON_LAUNCHER_DEVELOPER_SDK"], str(sdk.path))
                    with tarfile.open(version / "developer-source.tar") as archive:
                        self.assertEqual(archive.extractfile("checked-input").read(), b"recorded source")
        with self.assertRaisesRegex(ValueError, "not the client"):
            server.role_computer(self.root / "launcher", dedicated, dedicated.path, self.root / "wrong-base", rust=False)

    def test_player_enables_only_the_chosen_authentic_or_mutated_archive_by_manifest_id(self):
        before = self.source.read_bytes()
        mutant = self.root / "missing-record.hmod"
        server.rewrite_package(self.source, mutant, remove={self.server.slot() + "build.json"})
        for sdk, package in ((self.client, self.source), (self.server, self.closed), (self.server, mutant)):
            with self.subTest(side=sdk.side, package=package.name):
                home = self.root / (package.stem + "-selected")
                player = server.new_player(self.root / "launcher", self.client, sdk.path, home, package)
                self.assertEqual(player.environment["HORIZON_LAUNCHER_DEVELOPER_SDK"], str(sdk.path))
                self.assertEqual(player.environment["HORIZON_DIST"], "http://localhost:9/{tag}/{file}")
                self.assertEqual(player.environment["HTTPS_PROXY"], "http://localhost:9")
                self.assertEqual(player.environment["RUSTUP_DIST_SERVER"], "http://localhost:9")
                self.assertEqual(player.environment["CARGO_NET_OFFLINE"], "true")
                self.assertEqual((player.game_home / "horizon-mods.txt").read_text().splitlines(),
                                 ["mod.server_ready_probe:true"])
                folder = player.game_home / "horizon-native-mods"
                self.assertEqual([entry.name for entry in folder.iterdir()], ["server_ready_probe.hmod"])
                self.assertEqual((folder / "server_ready_probe.hmod").read_bytes(), package.read_bytes())
                (folder / "server_ready_probe.hmod").write_bytes(b"player cannot corrupt author input")
                self.assertEqual(self.source.read_bytes(), before)
        wrong = self.root / "wrong-id.hmod"
        with zipfile.ZipFile(self.source) as archive:
            manifest = archive.read(server.MANIFEST).replace(b'id = "server_ready_probe"', b'id = "other_probe"')
        server.rewrite_package(self.source, wrong, replace={server.MANIFEST: manifest})
        bad_home = self.root / "wrong-selected"
        with self.assertRaisesRegex(RuntimeError, "expected server_ready_probe.*other_probe"):
            server.new_player(self.root / "launcher", self.client, self.server.path, bad_home, wrong)
        self.assertFalse((bad_home / "horizon_home" / "horizon-mods.txt").exists())

    def test_cli_refuses_wrong_sdk_role_before_creating_artifacts(self):
        untouched = self.root / "unexpected-artifacts"
        for mode in ("pack", "play"):
            with self.subTest(mode=mode):
                result = subprocess.run(
                    [sys.executable, str(Path(server.__file__)), mode, sys.executable,
                     str(self.client.path), str(self.client.path), str(untouched)],
                    capture_output=True, text=True, timeout=30,
                )
                self.assertEqual(result.returncode, 1)
                self.assertIn("expected optimized server SDK", result.stderr)
                self.assertFalse(untouched.exists())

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

    def test_refusal_baseline_accepts_only_the_two_empty_preparation_locks(self):
        def prime(player, args, *, success, network_guard):
            self.assertEqual(args, ["versions", "--installed"])
            self.assertTrue(success)
            self.assertIsNone(network_guard)
            base = player.home / "versions" / server.positive.VERSION / ".local"
            for filesystem_lock in (base / ".horizon-prepare.lock",
                                    base / "horizon-client" / server.positive.lab.VERSION / ".horizon-prepare.lock"):
                filesystem_lock.touch(exist_ok=True)
            return "developer-ready-made-check prepared, no sounds (prepare again)"

        player = server.new_player(self.root / "launcher", self.client, self.server.path,
                                   self.root / "baseline", self.source)
        before = server.installation_state(player)
        with patch.object(server, "run_player", side_effect=prime):
            baseline = server.refusal_baseline(player, None)
            self.assertEqual(server.refusal_baseline(player, None), baseline)
        changes = server.state_changes(before, baseline)
        self.assertEqual(len(changes["added"]), 2)
        self.assertTrue(all(Path(name).name == ".horizon-prepare.lock" for name in changes["added"]))
        self.assertEqual(changes["removed"], [])
        self.assertEqual(changes["changed"], [])
        with patch.object(server, "run_player", return_value="not prepared"):
            with self.assertRaisesRegex(RuntimeError, "scratch base was not prepared"):
                server.refusal_baseline(player, None)
        for label, mutate in (
            ("nonempty lock", lambda p: (p.home / "versions" / server.positive.VERSION / ".local/.horizon-prepare.lock").write_bytes(b"unexpected")),
            ("base byte", lambda p: (p.home / "versions" / server.positive.VERSION / server.CLIENT).write_bytes(b"changed")),
            ("extra file", lambda p: (p.home / "versions" / server.positive.VERSION / "extra").touch()),
            ("instance selection", lambda p: (p.home / "settings.json").write_text('{"instance":"mutated"}')),
        ):
            with self.subTest(label=label):
                player = server.new_player(self.root / "launcher", self.client, self.server.path,
                                           self.root / label, self.source)
                def corrupt(p, args, **kwargs):
                    result = prime(p, args, **kwargs)
                    mutate(p)
                    return result
                with patch.object(server, "run_player", side_effect=corrupt):
                    with self.assertRaisesRegex(RuntimeError, "base readiness changed more than its empty preparation locks"):
                        server.refusal_baseline(player, None)

    def test_refuse_preserves_full_post_readiness_state_and_export_absence(self):
        def scenario(mutate, label):
            calls = []
            def invoke(player, args, *, success, network_guard):
                calls.append(success)
                self.assertIsNone(network_guard)
                if success:
                    self.assertEqual(args, ["versions", "--installed"])
                    local = player.home / "versions" / server.positive.VERSION / ".local"
                    (local / ".horizon-prepare.lock").touch()
                    (local / "horizon-client" / server.positive.lab.VERSION / ".horizon-prepare.lock").touch()
                    return "prepared"
                self.assertIn("--server-output", args)
                self.assertIn("--prebuilt-only", args)
                mutate(player)
                return f"{server.ID} has no ready-made build"
            root = self.root / label
            with patch.object(server, "run_player", side_effect=invoke):
                server.refuse(self.root / "launcher", self.client, self.server.path, self.source,
                              root, ("no ready-made build",), True, None)
            self.assertEqual(calls, [True, False])

        scenario(lambda p: None, "unchanged")
        for label, mutate, diagnostic in (
            ("lock tamper", lambda p: (p.home / "versions" / server.positive.VERSION / ".local/.horizon-prepare.lock").write_bytes(b"changed"), "horizon-prepare.lock"),
            ("runtime tamper", lambda p: (p.home / "versions" / server.positive.VERSION / server.CLIENT).write_bytes(b"changed"), server.CLIENT),
            ("runtime removal", lambda p: (p.home / "versions" / server.positive.VERSION / server.CLIENT).unlink(), "removed"),
            ("selection", lambda p: (p.home / "settings.json").write_text('{"instance":"another"}'), "selection"),
            ("new version", lambda p: ((p.home / "versions/new").mkdir(), (p.home / "versions/new/.installed").touch()), "new"),
            ("export", lambda p: (p.root / "export").mkdir(), "refusal exported an engine"),
            ("partial export", lambda p: (p.root / ".export.tmp.exporting").mkdir(), "partially exported"),
        ):
            with self.subTest(label=label):
                with self.assertRaisesRegex(RuntimeError, diagnostic):
                    scenario(mutate, label)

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
                resources = root / "startup/no-resources"
                made = f"{server.MADE_BEFORE}{marker}\n{server.MADE_INSIDE}\n"
                text = f"{marker_line}{made}{server.NO_RESOURCES}: no horizon-resources.json in {resources}\n"
                if sdk.side == "client":
                    text += server.OFFICIAL_PARTS + ": download it at test\nDevelopers: "
                text += "horizon-prepare --prepare, or pass --resources <folder>" + server.RETURN_MARKER + "\n"
                with patch.object(server.subprocess, "run", return_value=SimpleNamespace(returncode=1, stdout=text)) as run:
                    server.launch(computer, folder, sdk.side == "server")
                    command = run.call_args.args[0]
                    self.assertEqual("--dedicated" in command, sdk.side == "server")
                    self.assertEqual("--headless" in command, sdk.side == "client")
                # Reject absent, duplicate, late or out-of-order callbacks, an
                # unrelated RETURN log, wrong role, wrong path, or a crash.
                for changed in (
                    text.replace(server.MADE_INSIDE + "\n", ""),
                    text.replace(made, f"{server.MADE_INSIDE}\n{server.MADE_BEFORE}{marker}\n"),
                    text.replace(made, "") + made,
                    marker_line + text,
                    text.replace(marker_line, f"{server.MARKER}{'false' if marker == 'true' else 'true'}\n"),
                    text.replace(server.RETURN_MARKER, ""),
                    text.replace(server.RETURN_MARKER, "") + server.RETURN_MARKER + "\n",
                    text.replace(str(resources), str(root / "wrong")),
                    text + "panicked\n",
                ):
                    with self.assertRaises(RuntimeError):
                        server.check_startup(1, changed, resources, sdk.side == "server")
                with self.assertRaisesRegex(RuntimeError, "prepared-files stop"):
                    server.check_startup(0, text, resources, sdk.side == "server")


class HostedWorkflow(unittest.TestCase):
    def test_server_pairs_use_one_exact_run_and_the_existing_clean_player_pipeline(self):
        workflow = (server.ROOT / ".github/workflows/ready-made-mods.yml").read_text(encoding="utf-8")
        # These are machine-consumed CI contracts; actionlint checks YAML and aliases.
        preamble, _, jobs = workflow.partition("\njobs:\n")
        sdk, _, rest = jobs.partition("\n  launcher:\n")
        launcher, _, rest = rest.partition("\n  pack:\n")
        pack, _, rest = rest.partition("\n  play:\n")
        play, _, dedicated = rest.partition("\n  server-sdk:\n")
        self.assertIn("      server:\n", preamble)
        self.assertIn("!(inputs.server && inputs.macos)", sdk)
        self.assertIn("if: inputs.server && (inputs.macos || inputs.sdk_run != '')", launcher)
        self.assertLess(launcher.index("Refuse unsupported dedicated SDK combinations"), launcher.index("cargo build"))
        self.assertIn("inputs.server && !inputs.sdk_run && !inputs.macos", dedicated)
        self.assertIn("matrix: *systems", dedicated)
        self.assertIn("*game-rust", dedicated)
        cap = 'if [ "$RUNNER_OS" = Linux ]; then export CARGO_BUILD_JOBS="2"; fi'
        build = "python tools/prebuilt_game.py build prebuilt-server --server"
        self.assertLess(dedicated.index(cap), dedicated.index(build))
        self.assertIn("sdk-server-${{ matrix.name }}", dedicated)
        self.assertIn("needs: [sdk, server-sdk, launcher]", pack)
        self.assertIn("if: ${{ !cancelled() && needs.launcher.result == 'success' }}", pack)
        # No run-id override on either new role-specific artifact. sdk_run
        # remains valid for ordinary client-only requests, not server tests.
        download = pack.split("- &get-server-sdk", 1)[1].split("- &unpack-server-sdk", 1)[0]
        self.assertIn("if: inputs.server", download)
        self.assertIn("sdk-server-${{ matrix.name }}", download)
        self.assertNotIn("run-id:", download)
        executable = "\"bin/horizon-launcher${{ runner.os == 'Windows' && '.exe' || '' }}\""
        self.assertIn(f"prebuilt_server_check.py pack {executable} prebuilt prebuilt-server server-packages", pack)
        self.assertIn("server-packages-${{ matrix.name }}", pack)
        self.assertIn("network_guard.c -ldl -o server-packages/network-guard.so", pack)
        self.assertLess(play.index("Take Rust and the compilers away"), play.index("prebuilt_server_check.py play"))
        self.assertIn(f"prebuilt_server_check.py play {executable} prebuilt prebuilt-server", play)
        self.assertIn("*get-server-sdk", play)
        self.assertIn("server-packages-${{ matrix.name }}", play)
        self.assertIn("--network-guard", play)
        self.assertEqual(workflow.count("python tools/prebuilt_game.py build prebuilt-server --server"), 1)
        self.assertEqual(workflow.count("prebuilt_server_check.py pack"), 1)
        self.assertEqual(workflow.count("prebuilt_server_check.py play"), 1)


if __name__ == "__main__":
    unittest.main()
