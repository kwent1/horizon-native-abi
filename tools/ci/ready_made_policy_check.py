#!/usr/bin/env python3
"""Negative admission checks for *source-less* ready-made native mod packages.

Author/CI: run ready_made_check.py pack on two systems for the same game commit,
then make a second real body-changing mixin with this script's pack-collision.
Clean player/CI (not a player's own machine): run this script's play command
with the local SDK, local package folder, foreign package folder, and the
collision package. The local SDK from prebuilt_game.py contains no Minecraft
resources. Only the matching control starts the game, to check the real
callbacks before its expected missing-resources stop. No game assets are needed.

Example, using the existing ready-made CI artifacts for the same SDK commit:

  # Author machine, once per platform (two different targets).
  python tools/ci/ready_made_check.py pack LAUNCHER SDK PACKAGES
  # One author machine, for the target of the clean player.
  python tools/ci/ready_made_policy_check.py pack-collision LAUNCHER SDK EXTRA
  # Clean test machine with both package folders and EXTRA's source-less .hmod.
  python tools/ci/ready_made_policy_check.py play LAUNCHER SDK LOCAL_PACKAGES FOREIGN_PACKAGES EXTRA/line_collision-0.1.0.hmod
  # On Linux, append --strace /usr/bin/strace for process/IP attempt evidence.

No test is silently skipped: play requires both actual platform package sets
and the actual separately compiled collision package. Its JSON lines report
whether process/IP tracing was enabled. On other systems, use a clean offline
runner in addition to the witness; an environment proxy is not a sandbox.

Every case starts a fresh launcher home, invokes the real native-build command,
and requires the unaffected packages to be installed on the 'ready' route. A
bad package must be left out and the player must get a relevant reason. No Rust,
linker, or mod-tool download/compile progress is allowed. PATH and tool homes
are empty, release URLs and proxy-aware requests go to a local refusing witness.
Optional Linux strace checks child compiler executions and IP connect attempts
even if they bypass environment proxy settings.

This is not a test of a hypothetical strict mode for source-bearing packages
(the current launcher can deliberately compile those), dedicated server
exports, or author-side combined body patches. Those remain separate contracts.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socketserver
import subprocess
import tempfile
import threading
import tomllib
import zipfile

if __package__:
    from . import ready_made_check as positive
else:  # direct CLI invocation
    import ready_made_check as positive


FIRST = "line_first"
DEPENDENT = "line_user"
DEPENDENCY = "line_high"
COLLISION = "line_collision"
IDS = frozenset({FIRST, DEPENDENT, DEPENDENCY, "line_low", "line_crate"})
MANIFEST = "horizon-mod.toml"
MAX_RECORD = 1 << 20
COPY_BLOCK = 1 << 20
PATH_KEYS = (
    "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP",
    "CARGO_HOME", "RUSTUP_HOME", "XDG_CACHE_HOME",
)
# Match positive compiler-progress statements, not generic words in
# actionable refusals such as "the mod has no source to compile".
COMPILE_PROGRESS = (
    "downloading rust ", "building horizon-mixins", "downloading horizon's source",
    "applying the mixins", "compiling the mods against the prebuilt game",
    "checking the rust toolchain", "native mods route:", "getting the mod tools for ",
    "using the mod tools already downloaded", "compiling horizon-",
)
COMPILER_NAME = re.compile(
    r"(?:[A-Za-z0-9_.]+-)*(?:rustc|rustup|cargo|cc|c\+\+|gcc|g\+\+|clang(?:\+\+)?|ld|lld|link|cl|pkg-config|xcode-select)"
    r"(?:-[0-9.]+)?(?:\.exe)?$", re.I,
)


class ContractError(RuntimeError):
    pass


def require(condition, detail):
    if not condition:
        raise ContractError(detail)


def archive_paths(archive):
    """Only inspect/stream entries (never extract a package over a directory)."""
    entries = [entry.filename for entry in archive.infolist() if not entry.is_dir()]
    require(len(entries) == len(set(entries)), "duplicate package entries")
    require(not any(name.startswith("src/") for name in entries), "fixture contains source")
    return entries


def package_id(path):
    with zipfile.ZipFile(path) as archive:
        archive_paths(archive)
        manifest = archive.getinfo(MANIFEST)
        require(manifest.file_size <= MAX_RECORD, "oversized manifest")
        return tomllib.loads(archive.read(manifest).decode("utf-8"))["id"]


def packages(folder):
    folder = Path(folder)
    if (folder / "without-source").is_dir():
        folder /= "without-source"
    result = {}
    for path in sorted(folder.glob("*.hmod")):
        identifier = package_id(path)
        require(identifier not in result, f"duplicate fixture mod {identifier}")
        result[identifier] = path
    require(set(result) == IDS, "expected exactly the five source-less ready-made-check fixtures")
    return result


def record_name(revision, target):
    return f"prebuilt/{revision}/{target}/build.json"


def read_record(path, revision, target):
    with zipfile.ZipFile(path) as archive:
        archive_paths(archive)
        entry = archive.getinfo(record_name(revision, target))
        require(entry.file_size <= MAX_RECORD, "oversized build record")
        record = json.loads(archive.read(entry))
    require(record["horizon"] == revision and record["target"] == target,
            "fixture record does not describe its own folder")
    return record


def record_targets(path, revision):
    with zipfile.ZipFile(path) as archive:
        return {
            parts[2]
            for path in archive_paths(archive)
            if len(parts := path.split("/")) == 4
            and parts[:2] == ["prebuilt", revision] and parts[3] == "build.json"
        }


def library_entry(record, role):
    rows = [row for row in record["libraries"] if row["role"] == role]
    require(len(rows) == 1, f"expected one {role} library")
    row = rows[0]
    name = row["file"]
    require(name and not any(mark in name for mark in ("/", "\\", ":")),
            "library row has an unsafe filename")
    return row, f"prebuilt/{record['horizon']}/{record['target']}/{name}"


def blob_digest(package, entry):
    with zipfile.ZipFile(package) as archive, archive.open(entry) as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def other_digest(value):
    return "1" * 64 if value == "0" * 64 else "0" * 64


def rewrite(source, destination, edits, replacements=None, rename=None):
    """Repack only the requested rows/bytes. Stream big binaries, never extract them.

    replacements maps an existing entry to (read-only package, entry). rename
    maps an existing entry to its new archive-relative path.
    """
    replacements = replacements or {}
    rename = rename or {}
    require(source.resolve() != destination.resolve() and not destination.exists(),
            "refuse overwriting an input or existing package")
    with zipfile.ZipFile(source) as original:
        names = archive_paths(original)
        require((edits.keys() | replacements.keys() | rename.keys()) <= set(names),
                "fixture mutation refers to a missing entry")
        require(not (edits.keys() & replacements.keys()), "conflicting fixture edits")
        renamed = [rename.get(name, name) for name in names]
        require(len(renamed) == len(set(renamed)), "fixture mutation would duplicate an entry")
        with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_DEFLATED) as out:
            for name in names:
                to_name = rename.get(name, name)
                if name in edits:
                    out.writestr(to_name, edits[name])
                    continue
                with out.open(to_name, "w") as output:
                    if name in replacements:
                        package, entry = replacements[name]
                        with zipfile.ZipFile(package) as foreign, foreign.open(entry) as content:
                            shutil.copyfileobj(content, output, COPY_BLOCK)
                    else:
                        with original.open(name) as content:
                            shutil.copyfileobj(content, output, COPY_BLOCK)


def mutate_record(source, destination, revision, target, edit, replacements=None, rename=None):
    record = read_record(source, revision, target)
    edit(record)
    rewrite(source, destination, {
        record_name(revision, target): json.dumps(record, separators=(",", ":")).encode()
    }, replacements, rename)


def wrong_revision(source, destination, revision, target):
    # A deliberately inconsistent record stored in the exact-build folder:
    # tests record admission, not whether an authentic old library works.
    different = "b" * 40 if revision == "a" * 40 else "a" * 40
    mutate_record(source, destination, revision, target,
                  lambda record: record.update(horizon=different))


def no_revision(source, destination, revision, target):
    # The only build is now in the wrong revision's folder. Its binary has
    # deliberately not been rebuilt; selection must never reach those bytes.
    different = "b" * 40 if revision == "a" * 40 else "a" * 40
    old = f"prebuilt/{revision}/{target}/"
    new = f"prebuilt/{different}/{target}/"
    with zipfile.ZipFile(source) as archive:
        rename = {name: new + name[len(old):] for name in archive_paths(archive) if name.startswith(old)}
    mutate_record(source, destination, revision, target,
                  lambda record: record.update(horizon=different), rename=rename)


def sdk_mismatch(source, destination, revision, target):
    mutate_record(source, destination, revision, target,
                  lambda record: record.update(sdk_sha256=other_digest(record["sdk_sha256"])))


def digest_mismatch(source, destination, revision, target):
    def edit(record):
        row, _ = library_entry(record, "mod")
        row["sha256"] = other_digest(row["sha256"])
    mutate_record(source, destination, revision, target, edit)


def dependency_mismatch(source, destination, revision, target):
    def edit(record):
        links = record["links"]
        require(DEPENDENCY in links, "fixture dependency link is missing")
        links[DEPENDENCY] = other_digest(links[DEPENDENCY])
    mutate_record(source, destination, revision, target, edit)


def wrong_cpu(source, foreign, destination, revision, target, other_target):
    record = read_record(source, revision, target)
    foreign_record = read_record(foreign, revision, other_target)
    _, local_entry = library_entry(record, "mod")
    foreign_row, foreign_entry = library_entry(foreign_record, "mod")
    actual = blob_digest(foreign, foreign_entry)
    require(actual == foreign_row["sha256"], "foreign fixture has an incorrect library digest")

    def edit(record):
        row, _ = library_entry(record, "mod")
        # Use the correct hash of an actual foreign-platform library, to reach
        # the platform check rather than the hash rejection.
        row["sha256"] = actual
    mutate_record(source, destination, revision, target, edit,
                  replacements={local_entry: (foreign, foreign_entry)})


class RefusingWitness(socketserver.ThreadingTCPServer):
    daemon_threads = False

    def __init__(self):
        self.attempts = []
        super().__init__(("127.0.0.1", 0), RefusingHandler)

    @property
    def url(self):
        return f"http://127.0.0.1:{self.server_address[1]}"


class RefusingHandler(socketserver.BaseRequestHandler):
    def handle(self):
        self.server.attempts.append(1)
        # Record even TLS or proxy CONNECT attempts; accept no requests.
        try:
            self.request.sendall(b"HTTP/1.1 502 Offline test witness\r\nContent-Length: 0\r\n\r\n")
        except OSError:
            pass


@contextmanager
def witness():
    with RefusingWitness() as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def player_env(player, sink):
    # The positive fixture already isolated the launcher/instance using
    # lab.game_env; keep those exact paths but don't inherit real tool homes,
    # token-bearing variables, a real PATH, or a user's proxy settings.
    roots = {
        key: value for key, value in player.environment.items()
        if key in (
            "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "HORIZON_LAUNCHER_TRASH",
            "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP",
            "HORIZON_LAUNCHER_DEVELOPER_SDK", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
        )
    }
    system = {key: os.environ[key] for key in ("SystemRoot", "SYSTEMROOT", "WINDIR", "COMSPEC")
              if key in os.environ}
    home = player.root / "test-environment"
    home.mkdir()
    for key in PATH_KEYS:
        roots[key] = str(home / key.lower())
        Path(roots[key]).mkdir()
    empty_path = home / "no-programs"
    empty_path.mkdir()
    env = positive.lab.game_env(
        base=system, **roots, PATH=str(empty_path), LC_ALL="C", LANG="C",
        HORIZON_TELEMETRY_URL="off",
        HORIZON_DIST=f"{sink.url}/{{tag}}/{{file}}",
        HTTP_PROXY=sink.url, HTTPS_PROXY=sink.url, ALL_PROXY=sink.url,
        http_proxy=sink.url, https_proxy=sink.url, all_proxy=sink.url,
        NO_PROXY="", no_proxy="", CARGO_NET_OFFLINE="true",
        RUSTUP_DIST_SERVER=sink.url, RUSTUP_UPDATE_ROOT=sink.url,
    )
    require(not any(shutil.which(tool, path=env["PATH"]) for tool in
                    ("cargo", "rustup", "rustc", "cc", "gcc", "clang", "cl")),
            "a compiler is visible in the player's clean PATH")
    return env


def state_records(player):
    return [json.loads(path.read_text(encoding="utf-8"))
            for path in sorted((player.home / "versions").glob("*/native-mods.json"))]


def tool_cache_entries(player, env):
    roots = [player.home / parent / child for parent in ("", "native")
             for child in ("rust", "tools", "cargo", "cargo-home")]
    roots += [Path(env[key]) for key in ("CARGO_HOME", "RUSTUP_HOME")]
    return sum(1 for root in roots if root.exists() for _ in root.rglob("*"))


def trace_attempts(trace):
    """strace only the launcher tree; Unix-domain housekeeping is permitted."""
    compiler = 0
    network = 0
    for line in trace.splitlines():
        # Includes failed exec attempts (e.g. probing for cc without a PATH).
        executable = re.search(r'execve\("([^"]+)"', line)
        if not executable:
            executable = re.search(r'execveat\([^,]+,\s*"([^"]+)"', line)
        if executable and COMPILER_NAME.fullmatch(Path(executable.group(1)).name):
            compiler += 1
        if re.search(r"\b(?:connect|sendto|sendmsg|sendmmsg)\(", line) and re.search(r"sa_family=AF_INET6?[,}]", line):
            network += 1
    return compiler, network


@dataclass(frozen=True)
class Expected:
    installed: frozenset[str]
    excluded: frozenset[str]
    reason: tuple[str, ...] = ()
    collision: frozenset[str] = frozenset()
    # The launcher may preserve a detailed validation failure in its log only,
    # and record a generic no-build refusal for the specific mod. In that
    # case both pieces of evidence must agree; never let a log line substitute
    # for the refusal stored in native-mods.json.
    diagnostic: tuple[str, ...] = ()


def verify_result(code, records, output, expected, requests, cache_entries, trace=""):
    """Pure observer: evaluable without the actual launcher; never construct records to pass it."""
    require(requests == 0, "a player download/proxy request reached the refusing witness")
    require(cache_entries == 0, "a player toolchain or mod-tool cache was populated")
    compilers, connections = trace_attempts(trace)
    require(compilers == 0, "a compiler/linker command was attempted")
    require(connections == 0, "an IP connection was attempted by the launcher/its children")
    lower = output.casefold()
    require(not any(marker in lower for marker in COMPILE_PROGRESS), "compiler/download progress observed")
    require(code == 0, "launcher did not install the unaffected packages")
    require(len(records) == 1, "expected one installed game record")
    record = records[0]
    require(record.get("route") == "ready", "player build was not installed on the ready-only route")
    installed = {mod["id"] for mod in record["mods"]}
    left_out = {row["id"]: row for row in record.get("left_out", [])}
    refused = set(left_out)
    require(len(installed) == len(record["mods"]) and len(refused) == len(record.get("left_out", [])),
            "duplicate installed or refused package ids")
    require(not (installed & refused), "a refused package also appears installed")
    if expected.collision:
        require(len(expected.collision & refused) == 1 and len(expected.collision & installed) == 1,
                "two body-conflicting packages were installed together or both left out")
    require(installed - expected.collision == expected.installed - expected.collision,
            f"unaffected package set differs: {sorted(installed)}")
    require(refused - expected.collision == expected.excluded,
            f"unexpected/missing refused packages: {sorted(refused)}")
    for identifier in refused:
        row = left_out[identifier]
        require(row.get("why") == "did-not-build",
                f"unexpected refusal category for {identifier}")
        why = str(row.get("with") or "").casefold()
        require(all(reason.casefold() in why for reason in expected.reason),
                f"the actionable refusal reason is missing for {identifier}")
    if expected.diagnostic:
        prefix, *fragments = expected.diagnostic
        require(any(line.casefold().startswith(prefix.casefold())
                    and all(fragment.casefold() in line.casefold() for fragment in fragments)
                    for line in output.splitlines()),
                "the detailed admission diagnostic is missing")
    return {"installed": sorted(installed), "excluded": sorted(refused),
            "route": "ready", "witness_connections": requests,
            "tool_cache_entries": cache_entries, "traced": bool(trace),
            "traced_compiler_attempts": compilers, "traced_ip_attempts": connections}


def install_selected(player, selected, expected):
    """Enable the archives for *this case*, including the victim. A filename is not a switch."""
    require(set(selected) == expected.installed | expected.excluded | expected.collision,
            "selected package ids do not match the case")
    mods = player.game_home / "horizon-native-mods"
    mods.mkdir()
    enabled = []
    for identifier, source in sorted(selected.items()):
        # Mutants and the foreign build often have different filenames and
        # live outside the author's package folder. Copy the selected bytes,
        # never restage the original five instead.
        installed = mods / f"{identifier}.hmod"
        shutil.copy2(source, installed)
        actual = package_id(installed)
        require(actual == identifier, "fixture package id changed unexpectedly")
        enabled.append(actual)
    # Same switches as Computer.install / the Mods page, without making a
    # second copy of every large archive just to stage a per-case directory.
    (player.game_home / "horizon-mods.txt").write_text(
        "".join(f"mod.{identifier}:true\n" for identifier in enabled), encoding="utf-8")
    return enabled


def trace_prefix(strace, path):
    return ([str(Path(strace).resolve()), "-f", "-s", "4096",
             "-e", "trace=execve,execveat,network", "-o", str(path)] if strace else [])


def read_trace(strace, path):
    if not strace:
        return ""
    trace = path.read_text(encoding="utf-8", errors="replace")
    require(bool(trace.strip()), "requested process trace is missing")
    return trace


def run_case(name, launcher, sdk, selected, expected, *, strace=None, callbacks=False):
    with tempfile.TemporaryDirectory(prefix="ready-policy-", ignore_cleanup_errors=True) as scratch:
        player = positive.Computer(launcher, sdk, Path(scratch), rust=False)
        enabled = install_selected(player, selected, expected)
        trace_path = Path(scratch) / "launcher.trace"
        command = [*trace_prefix(strace, trace_path), str(Path(launcher).resolve()), "native-build",
                   "--version", positive.VERSION, "--trust-native-code"]
        with witness() as sink:
            env = player_env(player, sink)
            result = subprocess.run(command, cwd=scratch, env=env, text=True, encoding="utf-8",
                                    errors="replace", stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, timeout=180)
            records = state_records(player)
            output = result.stdout + "\n" + player.log()
            trace = read_trace(strace, trace_path)
            if callbacks:
                # Only execute the accepted, full matching control. Reuse the
                # positive fixture's ordered callback oracle, not a log proxy.
                require(expected == Expected(IDS, frozenset()), "callbacks require an intact control")
                verify_result(result.returncode, records, output, expected, len(sink.attempts),
                              tool_cache_entries(player, env), trace)
                player.environment = env
                game_trace = Path(scratch) / "game.trace"
                output += "\n" + player.start(command_prefix=trace_prefix(strace, game_trace))
                trace += read_trace(strace, game_trace)
        proof = verify_result(result.returncode, records, output, expected, len(sink.attempts),
                              tool_cache_entries(player, env), trace)
        proof.update(enabled=enabled, callbacks_checked=callbacks)
        print(json.dumps({"case": name, **proof}), flush=True)
        return proof


def collision_project(source, project):
    """Clone the body edit but give the mod and its Rust library unique names."""
    shutil.copytree(source, project)
    path = project / MANIFEST
    manifest, count = re.subn(r'(?m)^id = "line_first"$', f'id = "{COLLISION}"',
                              path.read_text(encoding="utf-8"))
    require(count == 1, "collision source must be the first fixture")
    manifest = re.sub(r"(?m)^load_before = .*\n", "", manifest)
    path.write_text(manifest, encoding="utf-8")

    # Native-pack names the mod dylib from the Cargo package (or [lib].name),
    # not the .hmod ID. Copying line_first unchanged would create two
    # identically named libraries: rejection might then be for a duplicate
    # filename rather than conflicting body edits.
    cargo = project / "Cargo.toml"
    text, count = re.subn(r'(?m)^name = "line-first"$', 'name = "line-collision"',
                          cargo.read_text(encoding="utf-8"))
    require(count == 1, "collision source must have a unique Cargo package")
    parsed = tomllib.loads(text)
    require(parsed["package"]["name"] == "line-collision"
            and parsed.get("lib", {}).get("name", "line_collision") == "line_collision",
            "collision source must produce its own distinct library name")
    cargo.write_text(text, encoding="utf-8")


def check_collision_pair(first, other, revision, target):
    first_record = read_record(first, revision, target)
    other_record = read_record(other, revision, target)
    require(bool(set(first_record["patches"]) & set(other_record["patches"])),
            "collision fixtures do not change a common function body")

    def names(record):
        return {row["file"].casefold() for row in record["libraries"]
                if row["role"] != "support"}

    require(not (names(first_record) & names(other_record)),
            "collision fixtures have duplicate mod/patch library filenames")


def pack_collision(launcher, sdk, output):
    """Compile a second real body replacement on an author's computer only."""
    output = Path(output).resolve()
    require(not list(output.glob(f"{COLLISION}-*.hmod")), "collision output already exists")
    with tempfile.TemporaryDirectory(prefix="ready-policy-author-", ignore_cleanup_errors=True) as scratch:
        work = Path(scratch)
        author = positive.Computer(launcher, sdk, work / "author", rust=True)
        sources = positive.sources(work / "sources", author.revision)
        project = work / COLLISION
        collision_project(sources / FIRST, project)
        author.run("native-pack", project, "--output", output, "--version", positive.VERSION,
                   "--without-source", "--trust-native-code")
    files = list(output.glob(f"{COLLISION}-*.hmod"))
    require(len(files) == 1 and package_id(files[0]) == COLLISION, "collision package not produced")
    return files[0]


def play(launcher, sdk, local_dir, foreign_dir, collision, *, strace=None):
    launcher, sdk = Path(launcher).resolve(), Path(sdk).resolve()
    identity = json.loads((sdk / "horizon-prebuilt.json").read_text(encoding="utf-8"))
    revision, target = identity["commit"], identity["target"]
    selected = packages(local_dir)
    foreign = packages(foreign_dir)
    require(record_targets(selected[FIRST], revision) == {target}, "local fixture is not single-target/exact")
    other = record_targets(foreign[FIRST], revision)
    require(len(other) == 1 and target not in other, "need an actual different-platform fixture from the same SDK commit")
    other_target = next(iter(other))
    collision = Path(collision)
    require(package_id(collision) == COLLISION, "wrong collision package")
    check_collision_pair(selected[FIRST], collision, revision, target)

    # Positive control: the same authentic packages and clean-player
    # environment must be accepted before any mutant is tried.
    run_case("matching-control", launcher, sdk, selected, Expected(IDS, frozenset()),
             strace=strace, callbacks=True)
    with tempfile.TemporaryDirectory(prefix="ready-policy-mutants-", ignore_cleanup_errors=True) as scratch:
        work = Path(scratch)
        missing = ("has no ready-made build",)
        unusable = f"{FIRST}: its ready-made build isn't used:"
        for name, victim, mutation, reason, diagnostic in (
            ("wrong-revision-record", FIRST, wrong_revision, missing,
             (unusable, "is of another build")),
            ("no-matching-revision", FIRST, no_revision, missing, ()),
            # The SDK comparison reports a global diagnostic, then stores a
            # no-build refusal for the exact mod whose digest was changed.
            ("sdk-mismatch", FIRST, sdk_mismatch, missing,
             ("Some ready-made builds were made with another compile of this game",)),
            ("library-digest", FIRST, digest_mismatch, missing,
             (unusable, "doesn't match its sha-256")),
            ("dependency-build-mismatch", DEPENDENT, dependency_mismatch,
             ("was made with another build of", DEPENDENCY), ()),
        ):
            mutant = work / f"{name}.hmod"
            mutation(selected[victim], mutant, revision, target)
            run_case(name, launcher, sdk, {**selected, victim: mutant},
                     Expected(IDS - {victim}, frozenset({victim}), reason,
                              diagnostic=diagnostic), strace=strace)
            mutant.unlink()

        run_case("wrong-target", launcher, sdk, {**selected, FIRST: foreign[FIRST]},
                 Expected(IDS - {FIRST}, frozenset({FIRST}), ("has no ready-made build",)), strace=strace)
        wrong_image = work / "wrong-cpu.hmod"
        wrong_cpu(selected[FIRST], foreign[FIRST], wrong_image, revision, target, other_target)
        run_case("wrong-platform-image", launcher, sdk, {**selected, FIRST: wrong_image},
                 Expected(IDS - {FIRST}, frozenset({FIRST}), missing,
                          diagnostic=(unusable, "is not a", "library")), strace=strace)

    run_case("body-collision", launcher, sdk, {**selected, COLLISION: collision},
             Expected(IDS | {COLLISION}, frozenset(), ("both change the inside", FIRST, COLLISION),
                      frozenset({FIRST, COLLISION})), strace=strace)
    print("PASS: nine actual launcher admission cases (source-less packages only)", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    pack = sub.add_parser("pack-collision", help="author machine: compile a second body-changing mod")
    pack.add_argument("launcher", type=Path)
    pack.add_argument("sdk", type=Path)
    pack.add_argument("output", type=Path)
    check = sub.add_parser("play", help="clean player machine: refuse incompatible packages without compiling")
    check.add_argument("launcher", type=Path)
    check.add_argument("sdk", type=Path)
    check.add_argument("local_packages", type=Path)
    check.add_argument("foreign_packages", type=Path)
    check.add_argument("collision_package", type=Path)
    check.add_argument("--strace", type=Path, help="optional Linux strace binary for connect/exec audit")
    args = parser.parse_args()
    try:
        if args.command == "pack-collision":
            print(pack_collision(args.launcher, args.sdk, args.output).name)
        else:
            play(args.launcher, args.sdk, args.local_packages, args.foreign_packages,
                 args.collision_package, strace=args.strace)
    except (ContractError, KeyError, ValueError, OSError, zipfile.BadZipFile) as error:
        parser.exit(1, f"ready-made policy contract failed: {error}\n")


if __name__ == "__main__":
    main()
