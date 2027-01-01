#!/usr/bin/env python3
"""Exact-build native mods on a dedicated server, using two authentic same-run SDKs.

On the AUTHOR runner (with the game's pinned Rust, native libraries, and checkout):

    python tools/prebuilt_game.py build client-sdk
    python tools/prebuilt_game.py build server-sdk --server
    python tools/ci/prebuilt_server_check.py pack LAUNCHER client-sdk server-sdk packages

Use separate build target directories if building the SDKs in parallel. The SDK
folders must be the actual outputs of those commands, not mock SDK records.
Keep both SDKs and packages from this invocation. On a fresh PLAYER runner
(with compilers, Rust, and their homes removed; no prepared game data):

    python tools/ci/prebuilt_server_check.py play LAUNCHER client-sdk server-sdk packages

For Linux, compile tools/ci/network_guard.c as a shared object on the author
runner and transfer it too; pass --network-guard /absolute/path/to/guard.so
to play. It verifies that each strict launcher invocation makes no internet
socket or resolution attempts, in addition to the empty tool homes/PATH and
disabled download endpoints used on all platforms.

This exercises real author compilation, source-bearing and closed .hmod
publication with both same-triple roles, strict native-build server export,
and the real exported horizon-engine's startup HEAD, function-body and RETURN
patches. It also starts the matching client executable in headless CLIENT mode to verify role selection.
The processes stop at the intentionally absent prepared files: this does not
claim world startup, gameplay, integrated-server ticks, save parity or FPS.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile

if __package__:
    from . import prebuilt_only_check as strict
    from . import ready_made_check as positive
else:
    import prebuilt_only_check as strict
    import ready_made_check as positive

ROOT = positive.ROOT
FIXTURE = ROOT / "tools/ci/prebuilt-server-check/server_ready_probe"
ID = FIXTURE.name
MOD_VERSION = "0.1.0"
MANIFEST = "horizon-mod.toml"
IDENTITY = "horizon-prebuilt.json"
CLIENT = "horizon-client" + positive.EXE
ENGINE = "horizon-engine" + positive.EXE
ROLE_TARGETS = {"x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu"}
NO_RESOURCES = "Horizon's prepared game files are missing"
OFFICIAL_PARTS = "Horizon is started from its launcher"
MARKER = "ready-server-probe: startup dedicated="
MADE_BEFORE = "ready-server-probe: made before, dedicated "
MADE_INSIDE = "ready-server-probe: made inside"
RETURN_MARKER = " [ready-server-probe return]"
PROGRESS = strict.PROGRESS + (
    "downloading the compiler", "getting the mod tools", "downloading the mod tools",
    "checking native dependency pins", "reusing patched game source", "compiling the game",
    f"compiling {ID}", "building horizon-mixins",
)
require = strict.require
sha256 = strict.sha256


class Sdk:
    def __init__(self, path, side):
        self.path = Path(path).resolve()
        identity = self.path / IDENTITY
        self.digest = sha256(identity)
        self.body = json.loads(identity.read_text(encoding="utf-8"))
        self.side = side
        self.revision = self.body["commit"]
        self.target = self.body["target"]
        self.rustc = self.body["rustc"]
        require(self.body["side"] == side and self.body["profile"] == "release",
                f"{path}: expected optimized {side} SDK")
        require(self.target in ROLE_TARGETS and re.fullmatch(r"[0-9a-f]{40}", self.revision),
                f"{path}: unsupported target or invalid commit")
        require(self.rustc == self.rustc.strip() and f"host: {self.target}" in self.rustc.splitlines(),
                f"{path}: wrong exact Rust compiler identity")
        # This is the executable and shared libraries copied by prebuilt::game_libraries,
        # not the engine compiler slices a clean player has no need to use.
        self.runtime = self.runtime_files()

    def runtime_files(self):
        executable = f"bin/{CLIENT}"
        runtime = self.body["slices"]["runtime"]
        require(executable in runtime, f"{self.path}: SDK executable missing from runtime slice")
        selected = [executable, *(
            name for name in runtime
            if name.startswith("deps/") and name.endswith((".so", ".dll", ".dylib"))
        )]
        require(len(selected) > 1, f"{self.path}: missing game shared libraries")
        files = {}
        for name in selected:
            parts = name.split("/")
            require(len(parts) == 2 and all(part not in ("", ".", "..") and "\\" not in part for part in parts),
                    f"unsafe SDK path {name}")
            expected = self.body["files"][name]
            require(re.fullmatch(r"[0-9a-f]{64}", expected), f"invalid SDK hash: {name}")
            dest = ENGINE if self.side == "server" and name == executable else parts[-1]
            require(dest.casefold() not in {key.casefold() for key in files}, f"duplicate SDK runtime {dest}")
            require((self.path / name).is_file(), f"missing SDK runtime {name}")
            files[dest] = expected
        return files

    def verify(self):
        for name, expected in self.runtime.items():
            source = f"bin/{CLIENT}" if name in (CLIENT, ENGINE) else f"deps/{name}"
            require(sha256(self.path / source) == expected, f"{self.path}: SDK runtime bytes differ: {source}")

    def slot(self):
        suffix = "-server" if self.side == "server" else ""
        return f"prebuilt/{self.revision}/{self.target}{suffix}/"


def sdk_pair(client, server):
    client, server = Sdk(client, "client"), Sdk(server, "server")
    require(client.path != server.path and client.digest != server.digest,
            "need distinct actual client and server SDK builds")
    require((client.revision, client.target, client.rustc) == (server.revision, server.target, server.rustc),
            "SDKs must have the same commit, Rust target and complete compiler fingerprint")
    require(client.body["package_format"] == server.body["package_format"], "SDK formats differ")
    for sdk in (client, server):
        sdk.verify()
    return client, server


def entries(archive):
    names = archive.namelist()
    require(len(names) == len(set(names)), "duplicate package entries")
    return {name for name in names if not name.endswith("/")}


def zip_sha(archive, name):
    with archive.open(name) as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def retained_sha(archive, names):
    # Same wire commitment as ready::retained_digest; check the actual bytes left in
    # the archive independently, not a source digest that cannot be checked once closed.
    digest = hashlib.sha256(b"horizon-group-retained-files-v2\0")
    for name in sorted(names):
        if name.startswith(("prebuilt/", "src/")):
            continue
        encoded = name.encode("utf-8")
        digest.update(len(encoded).to_bytes(8, "little"))
        digest.update(encoded)
        digest.update(archive.getinfo(name).file_size.to_bytes(8, "little"))
        with archive.open(name) as stream:
            while chunk := stream.read(1024 * 1024):
                digest.update(chunk)
    return digest.hexdigest()


def server_link(record):
    # Recompute this for a syntactically valid wrong-compiler mutant so the
    # selector must check the actual SDK fingerprint, not merely a broken link key.
    own, = [lib for lib in record["libraries"] if lib["role"] == "mod"]
    binding = record["server"]
    parts = [record["horizon"], record["target"], record["rust"], binding["rustc"],
             binding["profile"], record["sdk_sha256"], record["source_sha256"], own["sha256"]]
    parts.extend(part for pair in sorted(record.get("links", {}).items()) for part in pair)
    digest = hashlib.sha256(b"horizon-ready-dedicated-server-link-v3\0")
    for part in parts:
        encoded = part.encode("utf-8")
        digest.update(len(encoded).to_bytes(8, "little"))
        digest.update(encoded)
    return digest.hexdigest()


def archive_records(path, sdks, source):
    """Read the authentic publisher's .hmod, validating every selected library."""
    with zipfile.ZipFile(path) as archive:
        names = entries(archive)
        manifest = tomllib.loads(archive.read(MANIFEST).decode("utf-8"))
        require((manifest["id"], manifest["version"], manifest["side"]) == (ID, MOD_VERSION, "both"),
                f"{path}: not the intended test mod")
        require(any(name.startswith("src/") for name in names) == source, f"{path}: wrong source variant")
        require("Cargo.toml" in names, f"{path}: missing retained Cargo metadata")
        require(manifest["native"]["horizon"] == sdks[0].revision, f"{path}: wrong native revision")
        prebuilt = set()
        records = {}
        for sdk in sdks:
            prefix = sdk.slot()
            record_path = prefix + "build.json"
            prebuilt.add(record_path)
            record = json.loads(archive.read(record_path))
            require(record["mod"] == ID and record["mod_version"] == MOD_VERSION
                    and record["horizon"] == sdk.revision and record["target"] == sdk.target,
                    f"{path}: wrong record identity for {sdk.side}")
            require(record["sdk_sha256"] == sdk.digest and f"release: {record['rust']}" in sdk.rustc.splitlines(),
                    f"{path}: wrong SDK/compiler for {sdk.side}")
            require(record["version"] == (3 if sdk.side == "server" else 1) and not record.get("group"),
                    f"{path}: incorrect standalone record format")
            if sdk.side == "server":
                binding = record["server"]
                require(binding["rustc"] == sdk.rustc and binding["profile"] == "release",
                        f"{path}: server compiler/profile not bound")
                require(binding["retained_sha256"] == retained_sha(archive, names),
                        f"{path}: retained bytes not bound")
                require(record["link"] == server_link(record), f"{path}: server code-link mismatch")
            else:
                require("server" not in record, f"{path}: client record has a server binding")
            roles = [lib["role"] for lib in record["libraries"]]
            require(roles.count("mod") == roles.count("patch") == 1 and "support" in roles,
                    f"{path}: fixture needs the real mod, its patch and support libraries")
            require(record.get("lines") and record.get("patches"), f"{path}: missing actual line or body patch")
            seen = set()
            for library in record["libraries"]:
                file = library["file"]
                require(Path(file).name == file and "/" not in file and "\\" not in file
                        and file.casefold() not in seen, f"{path}: invalid library row")
                seen.add(file.casefold())
                name = prefix + file
                require(zip_sha(archive, name) == library["sha256"], f"{path}: wrong library SHA-256: {name}")
                prebuilt.add(name)
            records[sdk.side] = record
        require({name for name in names if name.startswith("prebuilt/")} == prebuilt,
                f"{path}: lost or extra role-slot files")
        require(len({record["source_sha256"] for record in records.values()}) == 1,
                f"{path}: variants were not made from the same source")
        return records


def slot_hashes(path, sdk):
    with zipfile.ZipFile(path) as archive:
        return {name: zip_sha(archive, name) for name in entries(archive) if name.startswith(sdk.slot())}


def package_at(out):
    packages = list(out.glob("*.hmod"))
    require(len(packages) == 1 and packages[0].name == f"{ID}-{MOD_VERSION}.hmod",
            f"{out}: expected one authentic fixture package")
    return packages[0]


def author_sources(into, commit):
    mixins = re.search(r'^pub const REV: &str = "(.*)";$',
                      (ROOT / "crates/horizon-mod-package/src/mixins_tool.rs").read_text(encoding="utf-8"), re.M)
    require(mixins is not None, "cannot find the game's pinned mixins tool")
    shutil.copytree(FIXTURE, into)
    manifest = into / MANIFEST
    text = manifest.read_text(encoding="utf-8")
    # "HEAD" is both a revision placeholder and a real mixin kind. Bind only
    # the native identity fields, preserving every hook, selector and priority.
    expected = tomllib.loads(text)
    for field, placeholder, value in (("game", "GAME", positive.lab.VERSION),
                                      ("horizon", "HEAD", commit), ("mixins", "MIXINS", mixins.group(1))):
        require(expected["native"].get(field) == placeholder, f"fixture template missing native.{field}")
        pattern = rf'(?m)^([ \t]*{field}[ \t]*=[ \t]*)"{placeholder}"(?=[ \t]*(?:#.*)?$)'
        text, count = re.subn(pattern, lambda m: m.group(1) + json.dumps(value), text)
        require(count == 1, f"cannot bind exactly one native.{field}")
        expected["native"][field] = value
    require(tomllib.loads(text) == expected, "binding changed other fixture metadata")
    manifest.write_text(text, encoding="utf-8")
    return into


def role_computer(launcher, client_sdk, sdk_dir, home, *, rust):
    # The installed launcher base is always a real client, even for a server
    # export. Computer verifies its bytes and Windows PE before setting .installed.
    computer = positive.Computer(launcher, client_sdk.path, home, rust=rust)
    installed = computer.home / "versions" / positive.VERSION / CLIENT
    require(sha256(installed) == client_sdk.runtime[CLIENT], "installed base is not the paired client")
    # Only the build SDK varies: pass the exact server SDK (or intended mutant)
    # through the actual user override. Never substitute the client for a server SDK.
    computer.environment["HORIZON_LAUNCHER_DEVELOPER_SDK"] = str(Path(sdk_dir).resolve())
    return computer


def check_startup(code, output, resources, server):
    require(code == 1 and NO_RESOURCES in output and "panicked" not in output.casefold(),
            "engine did not reach the prepared-files stop")
    lines = output.splitlines()
    dedicated = "true" if server else "false"
    markers = [(index, line) for index, line in enumerate(lines) if line.startswith("ready-server-probe:")]
    require([line for _, line in markers] == [MARKER + dedicated, MADE_BEFORE + dedicated, MADE_INSIDE],
            "startup HEAD, constructor HEAD and expression-body markers did not run once in role/order")
    # Bind RETURN to the end of the *actual* missing-resources diagnostic. A
    # standalone return marker from an unrelated log line does not prove the patch.
    stops = [i for i, line in enumerate(lines) if NO_RESOURCES + ": no horizon-resources.json in " in line]
    require(len(stops) == 1 and markers[-1][0] < stops[0] and lines[stops[0]].endswith(str(resources)),
            "modified startup did not reach the intended unprepared directory")
    tail = lines[stops[0] + 1:stops[0] + (2 if server else 3)]
    require(len(tail) == (1 if server else 2)
            and tail[-1].endswith(", or pass --resources <folder>" + RETURN_MARKER)
            and output.count(RETURN_MARKER) == 1, "RETURN did not change the actual prepared-files error")
    require((OFFICIAL_PARTS in "\n".join(tail)) == (not server)
            and (OFFICIAL_PARTS in output) == (not server), "wrong SDK role's official hooks were loaded")


def launch(computer, folder, server):
    game = computer.root / "startup"
    game.mkdir()
    (game / "eula.txt").write_text("eula=true\n", encoding="utf-8")
    binary = folder / (ENGINE if server else CLIENT)
    require(binary.is_file(), f"missing actual executable {binary}")
    if server:
        require(not (folder / CLIENT).exists(), "server export carried the client executable")
    # --headless sets offscreen and synchronous startup without the dedicated
    # flag; this really enters the client role, unlike --dedicated on horizon-client.
    resources = game / "no-resources"
    command = [str(binary), "--resources", str(resources),
               *(["--dedicated", "--nogui"] if server else ["--headless"])]
    print("+", " ".join(command), flush=True)
    done = subprocess.run(command, cwd=game, env=computer.environment, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=300)
    print(done.stdout, end="", flush=True)
    check_startup(done.returncode, done.stdout, resources, server)


def record_at(folder):
    return json.loads((folder / "native-mods.json").read_text(encoding="utf-8"))


def check_install(folder, sdk, build):
    record = record_at(folder)
    require(record["target"] == sdk.side and record["horizon"] == sdk.revision, "wrong installed role/revision")
    require(record["route"] == "ready" and record["prebuilt_only"] is True
            and record["ready_sdk_sha256"] == sdk.digest, "did not use matching strict ready route")
    require([mod["id"] for mod in record["mods"]] == [ID] and not record.get("left_out"),
            "wrong installed or refused mod set")
    if sdk.side == "server":
        require(record["ready_server_rustc"] == sdk.rustc and record["ready_server_sdk_profile"] == "release"
                and record["rust_target"] == sdk.target, "export lost exact server compiler/target/profile binding")
        require(record["ready_server_sdk_files"] == sdk.runtime, "wrong committed exported runtime inventory")
    else:
        require("ready_server_sdk_files" not in record, "client selected a server SDK")
    for name, digest in sdk.runtime.items():
        require(sha256(folder / name) == digest, f"wrong installed SDK bytes: {name}")
    descriptors = {}
    for library in build["libraries"]:
        require(sha256(folder / library["file"]) == library["sha256"],
                f"wrong installed {sdk.side} library bytes: {library['file']}")
        if library["role"] != "support":
            descriptors[library["file"]] = (
                library["role"], library["identity"], library["sha256"], ID,
            )
    require({row["file"]: (row["kind"], row["identity"], row["sha256"], row["mod"])
             for row in record["libraries"]} == descriptors, "wrong library descriptors/role selected")


def pack(launcher, client_sdk, server_sdk, out, work):
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    require(revision == server_sdk.revision, "author SDKs must come from this exact checkout")
    require(not out.exists(), f"refuse to overwrite {out}")
    out.mkdir(parents=True)
    sources = author_sources(work / "source", revision)
    author = role_computer(launcher, client_sdk, server_sdk.path, work / "server-author", rust=True)
    args = ["--version", positive.VERSION, "--trust-native-code"]

    # Actual source compiler route on the dedicated server before any image exists.
    baseline = work / "compiled-server"
    author.run("native-build", sources, "--server-output", baseline, *args)
    built = record_at(baseline)
    require(built["target"] == "server" and built["route"] != "ready"
            and [mod["id"] for mod in built["mods"]] == [ID] and not built.get("left_out"),
            "source baseline did not actually compile/install the fixture")
    launch(author, baseline, server=True)
    print("PASS actual source-compiled dedicated server baseline")

    client_author = role_computer(launcher, client_sdk, client_sdk.path, work / "client-author", rust=True)
    for kind, source in (("with-source", True), ("without-source", False)):
        omit = [] if source else ["--without-source"]
        server_dir = out / ("server-" + kind)
        author.run("native-pack", sources, "--server", "--output", server_dir, *args, *omit)
        server = package_at(server_dir)
        archive_records(server, [server_sdk], source)
        client_author.run("native-pack", sources, "--output", out / kind, "--add", server, *args, *omit)
        paired = package_at(out / kind)
        archive_records(paired, [client_sdk, server_sdk], source)
        require(slot_hashes(server, server_sdk) == slot_hashes(paired, server_sdk),
                "--add did not preserve the genuine dedicated-server slot byte for byte")
        print(f"PASS authentic server and client same-target {kind} archive coexist")


def rewrite_package(source, destination, *, replace=None, remove=()):
    """Change only explicitly named entries in a scratch copy of an actual .hmod."""
    replace = replace or {}
    remove = set(remove)
    require(source.resolve() != destination.resolve() and not destination.exists(),
            "refuse overwriting genuine package")
    with zipfile.ZipFile(source) as original:
        names = entries(original)
        require(not (replace.keys() & remove) and (set(replace) | remove) <= names,
                "mutation refers to missing or conflicting package entries")
        with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_STORED) as mutant:
            for name in sorted(names - remove):
                if name in replace:
                    mutant.writestr(name, replace[name])
                else:
                    with original.open(name) as inp, mutant.open(name, "w") as out:
                        shutil.copyfileobj(inp, out)


def json_bytes(value):
    return json.dumps(value, separators=(",", ":")).encode("utf-8")


def flip(bytes_):
    require(bool(bytes_), "same-length tamper needs a nonempty file")
    return bytes_[:-1] + bytes([bytes_[-1] ^ 1])


def package_mutations(source, closed, client, server, work):
    """Yield independent mutants of genuine images, never fake stand-ins for a positive test."""
    server_prefix = server.slot()
    record_name = server_prefix + "build.json"
    with zipfile.ZipFile(source) as archive:
        names = entries(archive)
        original = archive.read(record_name)
        v1 = archive.read(client.slot() + "build.json")
        manifest = archive.read(MANIFEST)
    record = json.loads(original)
    mod, = [lib for lib in record["libraries"] if lib["role"] == "mod"]
    image = server_prefix + mod["file"]

    def replace_record(values):
        changed = json.loads(original)
        values(changed)
        return {record_name: json_bytes(changed)}

    def change_compiler(changed):
        binding = changed["server"]
        # Keep the required host/release/header intact. This remains valid v3
        # metadata with a *different full* compiler fingerprint for the same release.
        reply = binding["rustc"]
        reply, count = re.subn(r"(?m)^commit-hash: [0-9a-f]+$", "commit-hash: " + "0" * 40, reply)
        require(count == 1 and reply != binding["rustc"], "cannot identify authentic rustc commit hash")
        binding["rustc"] = reply
        changed["link"] = server_link(changed)

    for name, options, reason, strict_mode in (
        ("client-slot-only", {"remove": {n for n in names if n.startswith(server_prefix)}},
         ("no ready-made build", "no usable ready-made build"), True),
        ("source-only", {"remove": {n for n in names if n.startswith("prebuilt/")}},
         ("no ready-made build", "no usable ready-made build"), True),
        ("wrong-role-slot", {"replace": {record_name: v1}},
         ("another SDK side", "record format"), True),
        ("missing-record", {"remove": {record_name}},
         ("ready-made build", "build.json", "server record"), False),
        ("missing-library", {"remove": {image}},
         ("missing", "ready-made build"), True),
        ("wrong-target", {"replace": replace_record(lambda r: r.update(
            target="x86_64-pc-windows-gnu" if server.target.endswith("linux-gnu") else "x86_64-unknown-linux-gnu"))},
         ("another build",), True),
        ("wrong-profile", {"replace": replace_record(lambda r: r["server"].update(profile="debug"))},
         ("profile",), True),
        ("wrong-compiler", {"replace": replace_record(change_compiler)},
         ("another compile of this game",), True),
        ("client-only-manifest", {"replace": {MANIFEST: manifest.replace(b'side = "both"', b'side = "client"')}},
         ("client-only",), True),
    ):
        if name == "client-only-manifest":
            require(tomllib.loads(options["replace"][MANIFEST].decode())["side"] == "client",
                    "did not create the intended client-only manifest")
        path = work / f"{name}.hmod"
        rewrite_package(source, path, **options)
        yield name, path, reason, strict_mode
        path.unlink()

    name = "same-length-library-tamper"
    path = work / f"{name}.hmod"
    with zipfile.ZipFile(source) as archive:
        original_image = archive.read(image)
    mutated = flip(original_image)
    require(len(mutated) == len(original_image) and mutated != original_image, "wrong library mutation")
    rewrite_package(source, path, replace={image: mutated})
    yield name, path, ("SHA-256", "sha256"), True
    path.unlink()

    name = "closed-retained-tamper"
    path = work / f"{name}.hmod"
    with zipfile.ZipFile(closed) as archive:
        text = archive.read(MANIFEST)
    changed = text.replace(b"A native startup probe", b"a native startup probe")
    require(changed != text and len(changed) == len(text), "wrong retained metadata mutation")
    rewrite_package(closed, path, replace={MANIFEST: changed})
    yield name, path, ("retained", "published files"), True
    path.unlink()


def clone_sdk(source, destination, changed, transform):
    """Keep unchanged large SDK inputs by links if possible, but mutate only an independent file."""
    source, destination = source.resolve(), destination.resolve()
    require(not destination.exists() and destination != source, "refuse overwriting genuine SDK")
    altered = source / changed
    require(altered.is_file() and altered.resolve().is_relative_to(source), "invalid SDK mutation path")
    expected = sha256(altered)

    def copy_file(src, dest):
        src, dest = Path(src), Path(dest)
        if src == altered:
            shutil.copy2(src, dest)
        else:
            try:
                os.link(src, dest)
            except OSError:
                shutil.copy2(src, dest)

    shutil.copytree(source, destination, copy_function=copy_file)
    path = destination / changed
    before = path.read_bytes()
    after = transform(before)
    require(before != after, "SDK mutation did not change bytes")
    path.write_bytes(after)
    require(sha256(altered) == expected, "original SDK was changed")
    return destination


def new_player(launcher, client_sdk, sdk_dir, home, package):
    player = role_computer(launcher, client_sdk, sdk_dir, home, rust=False)
    strict.offline_player_environment(player, home)
    # Like the strict negative/group witness, use a deliberately non-HTTPS distribution base.
    # The launcher rejects it before refreshing signed lists; a valid HTTPS loopback base still
    # attempts DNS during every fresh native command. This developer SDK is already local. The
    # network guard, blocked proxy and empty tool homes remain in place to detect or block fallback.
    player.environment["HORIZON_DIST"] = "http://localhost:9/{tag}/{file}"
    # A refusal may select one changed archive among many siblings. Stage just
    # that file, then use the same manifest-ID enablement as the owner's player.
    with tempfile.TemporaryDirectory(dir=home, prefix="selected-") as folder:
        selected = Path(folder) / f"{ID}.hmod"
        shutil.copyfile(package, selected)
        with zipfile.ZipFile(selected) as archive:
            actual = tomllib.loads(archive.read(MANIFEST).decode("utf-8"))["id"]
        require(actual == ID, f"expected {ID} in selected package, found {actual}")
        require(player.install(Path(folder)) == {ID}, "did not install exactly the chosen server probe")
    installed = player.game_home / "horizon-native-mods"
    require({file.name for file in installed.iterdir()} == {f"{ID}.hmod"}
            and sha256(installed / f"{ID}.hmod") == sha256(package), "selected archive bytes changed")
    require((player.game_home / "horizon-mods.txt").read_text(encoding="utf-8").splitlines() == [f"mod.{ID}:true"],
            "only the selected probe must be enabled")
    # In addition to the existing clean homes/PATH/mirror setup, refuse any normal
    # downloader's proxy fallback to an external mirror. The optional Linux guard
    # tests actual attempts; the Windows runner removes installed tools separately.
    for key in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
        player.environment[key] = "http://localhost:9"
    player.environment["NO_PROXY"] = player.environment["no_proxy"] = ""
    return player


def run_player(player, args, *, success, network_guard=None):
    env = dict(player.environment)
    guard_log = player.root / "network-guard.log"
    if network_guard is not None:
        require(sys.platform.startswith("linux"), "--network-guard is Linux-only")
        guard_log.unlink(missing_ok=True)
        guard_log.touch()
        env.update(LD_PRELOAD=str(network_guard), HORIZON_NETWORK_GUARD_LOG=str(guard_log))
    command = [str(player.launcher), *map(str, args)]
    print("+", " ".join(command), flush=True)
    started = time.monotonic()
    with subprocess.Popen(command, cwd=player.root, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace") as process:
        pid = process.pid
        try:
            output, _ = process.communicate(timeout=600)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()
            raise RuntimeError("strict player invocation timed out") from None
        code = process.returncode
    print(output, end="", flush=True)
    print(f"exit {code} after {time.monotonic() - started:.1f} s", flush=True)
    output += "\n" + player.log()
    require((code == 0) == success, output)
    if network_guard is not None:
        observed = guard_log.read_text(encoding="utf-8").splitlines()
        require(f"loaded {pid}" in observed, "network guard did not load in the actual launcher")
        require(all(re.fullmatch(r"loaded [0-9]+", line) for line in observed),
                f"network attempt in strict launcher invocation: {observed}")
    observed = [marker for marker in PROGRESS if marker in output.casefold()]
    require(not observed, f"compiler/download progress observed: {observed}\n{output}")
    for root in (player.home, player.home / "native"):
        for directory in ("rust", "tools", "cargo", "cargo-home", "source", "prebuilt-build"):
            require(not any((root / directory).glob("*")), f"launcher populated {root / directory}")
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        require(not any(Path(env[key]).glob("*")), f"launcher populated {key}")
    return output


def player_args(player, *, export=None, strict_mode=True):
    args = ["native-build", "--version", positive.VERSION, "--trust-native-code"]
    if export is not None:
        args += [player.game_home / "horizon-native-mods", "--server-output", export]
    if strict_mode:
        args.append("--prebuilt-only")
    return args


def installation_state(player):
    """Fingerprint the managed version markers and instance/base selection, not mutable build logs."""
    state = {}
    for root in (player.home / "versions", player.home / "native/server-builds"):
        if root.is_dir():
            for path in root.rglob("*"):
                if path.is_file() and (path.name in (".installed", "native-mods.json")
                                       or (player.home / "versions" / positive.VERSION) in path.parents):
                    state[str(path.relative_to(player.home))] = sha256(path)
    for path in (player.home / "instances.json", player.game_home / "horizon-mods.txt",
                 player.game_home / "horizon-native-mods" / f"{ID}.hmod"):
        if path.is_file():
            state[str(path)] = sha256(path)
    settings = player.home / "settings.json"
    selected = json.loads(settings.read_text(encoding="utf-8")) if settings.is_file() else {}
    # Granting native trust may write unrelated settings. The instance/version
    # selection itself must not change on a dedicated export refusal.
    state["selection"] = {key: selected.get(key) for key in ("selected", "following", "instance", "selected_instance")}
    return state


def state_changes(before, after):
    """Report the exact changed inventory keys without dumping settings or file contents."""
    return {"added": sorted(after.keys() - before.keys()),
            "removed": sorted(before.keys() - after.keys()),
            "changed": sorted(key for key in before.keys() & after.keys() if before[key] != after[key])}


def refusal_baseline(player, network_guard):
    # Computer stages the required registry report but intentionally omits the optional command
    # report. The real launcher's readiness check takes preparation locks before deciding that
    # this scratch base lacks a pinned server jar to repair the optional report from. Let the
    # genuine installed-version check do that first; don't mistake those empty lock files for
    # installation side effects of the refused export. No other change is accepted here.
    before = installation_state(player)
    base = player.home / "versions" / positive.VERSION / ".local"
    locks = (base / ".horizon-prepare.lock",
             base / "horizon-client" / positive.lab.VERSION / ".horizon-prepare.lock")
    expected = dict(before)
    empty_digest = hashlib.sha256(b"").hexdigest()
    for lock in locks:
        key = str(lock.relative_to(player.home))
        require(expected.setdefault(key, empty_digest) == empty_digest, f"nonempty preparation lock: {key}")
    output = run_player(player, ["versions", "--installed"], success=True, network_guard=network_guard)
    require("prepared" in output and "not prepared" not in output, "scratch base was not prepared")
    after = installation_state(player)
    require(after == expected,
            f"base readiness changed more than its empty preparation locks: {state_changes(expected, after)}")
    return after


def play_server(launcher, client, server, package, build, root, network_guard):
    player = new_player(launcher, client, server.path, root, package)
    selection = installation_state(player)["selection"]
    exported = root / "export"
    run_player(player, player_args(player, export=exported), success=True, network_guard=network_guard)
    require(exported.is_dir() and (exported / ".installed").is_file(), "missing completed export")
    check_install(exported, server, build)
    # The standalone export must not select a managed client build.
    require(not list((player.home / "versions").glob("*/native-mods.json"))
            and installation_state(player)["selection"] == selection,
            "server export changed the selected client version")
    launch(player, exported, server=True)


def play_client(launcher, client, package, build, root, network_guard):
    player = new_player(launcher, client, client.path, root, package)
    run_player(player, player_args(player), success=True, network_guard=network_guard)
    installed, _ = player.played()
    check_install(installed, client, build)
    require(not list((player.home / "native/server-builds").glob("*/native-mods.json")),
            "client build installed a standalone dedicated server")
    launch(player, installed, server=False)


def refuse(launcher, client, sdk_dir, package, root, reasons, strict_mode, network_guard, *, mod_specific=True):
    player = new_player(launcher, client, sdk_dir, root, package)
    before = refusal_baseline(player, network_guard)
    exported = root / "export"
    result = run_player(player, player_args(player, export=exported, strict_mode=strict_mode),
                        success=False, network_guard=network_guard)
    require(any(reason.casefold() in result.casefold() for reason in reasons), f"wrong refusal:\n{result}")
    if mod_specific:
        require(ID in result, f"refusal does not identify the affected mod:\n{result}")
    after = installation_state(player)
    require(not exported.exists(), "refusal exported an engine")
    require(after == before, f"refusal published a version or changed the instance/base: {state_changes(before, after)}")
    require(not list(root.glob(".export.*.exporting")), "refusal left a partially exported runtime")


def play(launcher, client, server, artifacts, work, network_guard):
    for kind, source in (("with-source", True), ("without-source", False)):
        separate = package_at(artifacts / ("server-" + kind))
        paired = package_at(artifacts / kind)
        separate_build = archive_records(separate, [server], source)["server"]
        records = archive_records(paired, [client, server], source)
        require(slot_hashes(separate, server) == slot_hashes(paired, server), "published server slot changed")
        for label, package, build in (("server-only", separate, separate_build),
                                      ("both-roles", paired, records["server"])):
            root = work / f"{kind}-{label}"
            play_server(launcher, client, server, package, build, root, network_guard)
            shutil.rmtree(root)
            print(f"PASS {kind} {label}: strict export and actual dedicated startup callback")
        root = work / f"{kind}-client"
        play_client(launcher, client, paired, records["client"], root, network_guard)
        shutil.rmtree(root)
        print(f"PASS {kind}: client slot selected, actual headless client startup callback")

    # Even a closed genuine server image with matching commit and compiler is
    # not a substitute for a missing client slot.
    root = work / "server-slot-not-client"
    only_server = package_at(artifacts / "server-without-source")
    player = new_player(launcher, client, client.path, root, only_server)
    output = run_player(player, player_args(player), success=False, network_guard=network_guard)
    require(ID in output and "ready-made build" in output, f"wrong missing client-slot refusal:\n{output}")
    require(not list((player.home / "versions").glob("*/native-mods.json"))
            and not list((player.home / "native/server-builds").glob("*/native-mods.json")),
            "server-only archive substituted for the client image")
    shutil.rmtree(root)
    print("PASS closed server-only archive cannot substitute for a client build")

    source = package_at(artifacts / "with-source")
    closed = package_at(artifacts / "without-source")
    for name, mutant, reasons, strict_mode in package_mutations(source, closed, client, server, work):
        root = work / name
        refuse(launcher, client, server.path, mutant, root, reasons, strict_mode, network_guard)
        shutil.rmtree(root)
        print(f"PASS {name}: refused without compilation or publication")

    # Use the untouched real client SDK with the genuine server package: valid
    # architecture and commit, explicitly the wrong role.
    root = work / "wrong-sdk-role"
    refuse(launcher, client, client.path, source, root, ("another build", "SDK side", "server SDK"),
           True, network_guard, mod_specific=False)
    shutil.rmtree(root)
    print("PASS wrong SDK role refused")

    for name, file, transform, reasons in (
        # Same valid JSON fields, but a different actual identity-byte digest.
        ("wrong-sdk-digest", IDENTITY, lambda body: body + b"\n", ("another compile of this game",)),
        ("wrong-sdk-profile", IDENTITY,
         lambda body: json_bytes({**json.loads(body), "profile": "debug"}), ("profile", "exact optimized")),
        ("same-length-sdk-runtime-tamper", f"bin/{CLIENT}", flip, ("SHA-256", "sha256")),
    ):
        root = work / name
        copy = clone_sdk(server.path, work / (name + "-sdk"), file, transform)
        refuse(launcher, client, copy, source, root, reasons, True, network_guard, mod_specific=False)
        shutil.rmtree(root)
        shutil.rmtree(copy)
        print(f"PASS {name}: refused without compilation or publication")
    # Scratch mutations must never have changed an authentic input.
    for sdk in (client, server):
        require(sha256(sdk.path / IDENTITY) == sdk.digest, "original SDK identity changed")
        sdk.verify()
    print("PASS all dedicated-server strict ready-only tests")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    subcommands = parser.add_subparsers(dest="command", required=True)
    for command in ("pack", "play"):
        sub = subcommands.add_parser(command)
        for name in ("launcher", "client_sdk", "server_sdk", "packages"):
            sub.add_argument(name, type=Path)
        if command == "play":
            sub.add_argument("--network-guard", type=Path, help="existing compiled Linux network_guard.so")
    args = parser.parse_args()
    try:
        launcher = args.launcher.resolve()
        require(launcher.is_file(), "missing actual launcher binary")
        client, server = sdk_pair(args.client_sdk, args.server_sdk)
        with tempfile.TemporaryDirectory(prefix="prebuilt-server-check-", ignore_cleanup_errors=True) as scratch:
            work = Path(scratch).resolve()
            if args.command == "pack":
                pack(launcher, client, server, args.packages.resolve(), work)
            else:
                guard = args.network_guard.resolve() if args.network_guard else None
                require(guard is None or guard.is_file(), "missing compiled network guard")
                play(launcher, client, server, args.packages.resolve(), work, guard)
    except (RuntimeError, OSError, ValueError, KeyError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        parser.exit(1, f"exact dedicated-server check failed: {error}\n")


if __name__ == "__main__":
    main()
