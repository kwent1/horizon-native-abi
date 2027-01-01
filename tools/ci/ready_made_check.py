#!/usr/bin/env python3
"""Ready-made builds of native mods end to end (docs/ready-made-native-mods.md), with the real launcher and game.

  ready_made_check.py pack LAUNCHER SDK OUT   on a computer with Rust: makes the packages of `ready-made-check/`, with
                                              and without their source, and checks the same mods compiled together
  ready_made_check.py play LAUNCHER SDK OUT   on a computer without Rust: installs those packages and starts the game

SDK is a folder `tools/prebuilt_game.py build` made. The mods all change the same few
functions, which the game runs before it needs any Minecraft file: it then stops at the missing prepared files, whose
message the mods have changed.
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MODS = ROOT / "tools/ci/ready-made-check"
VERSION = "developer-ready-made-check"
EXE = ".exe" if sys.platform == "win32" else ""
# `line_first` asks to be before `line_high`; the others go by their numbers.
STARTS = ["first", "high", "low", "user", "crate 42"]
# One mod runs before a function whose inside another one changes.
MADE = ["high", "inside"]
RESULTS = " [first] [high] [low]"

sys.path.insert(0, str(ROOT / "tools"))
import check_pe_arch  # noqa: E402
import lab  # noqa: E402


def revision(sdk):
    """The commit the SDK was made from: HEAD, or an earlier one when only the launcher has changed since."""
    return json.loads((Path(sdk) / "horizon-prebuilt.json").read_text(encoding="utf-8"))["commit"]


def local_sdk_target():
    """The launcher-managed SDK targets, independent of whether a compiler is installed."""
    arches = lab.rule_architectures()
    arch = "x86_64" if "x86_64" in arches else "aarch64" if "aarch64" in arches else None
    target = {
        ("windows", "x86_64"): "x86_64-pc-windows-gnu",
        ("windows", "aarch64"): "aarch64-pc-windows-gnullvm",
        ("linux", "x86_64"): "x86_64-unknown-linux-gnu",
        ("osx", "x86_64"): "x86_64-apple-darwin",
        ("osx", "aarch64"): "aarch64-apple-darwin",
    }.get((lab.rule_system(), arch))
    if target is None:
        raise ValueError("no ready-made SDK for this test platform")
    return target


def install_base_client(sdk, version):
    """Stage the genuine SDK runtime executable before marking the scratch version installed.

    On Windows platform_for_game reads the installed game's PE machine before
    resolving the developer SDK. An empty version with only .installed cannot
    represent an installed game, and a dummy executable would hide that gate.
    """
    sdk = Path(sdk).resolve()
    identity = json.loads((sdk / "horizon-prebuilt.json").read_text(encoding="utf-8"))
    executable = f"horizon-client{EXE}"
    name = f"bin/{executable}"
    source = sdk / name
    target = local_sdk_target()
    if identity.get("side") != "client" or identity.get("target") != target:
        raise ValueError(f"SDK {name} is not the client for {target}")
    expected = identity.get("files", {}).get(name)
    if (name not in identity.get("slices", {}).get("runtime", [])
            or not source.is_file() or source.is_symlink() or not expected):
        raise ValueError(f"SDK is missing its inventoried runtime {name}")
    with source.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"SDK SHA-256 mismatch for {name}")
    if EXE:
        machine = check_pe_arch.pe_machine(source.read_bytes())
        arch = "arm64" if target.startswith("aarch64-") else "x64"
        if machine != check_pe_arch.MACHINES[arch]:
            raise ValueError(f"SDK {name} has PE machine 0x{machine:04x}, expected {arch}")
    # Independent copy: replacing the scratch installation cannot alter the SDK.
    shutil.copy2(source, version / executable)


class Computer:
    """A launcher home of its own, with the game build of the SDK installed and nothing prepared."""

    def __init__(self, launcher, sdk, root, rust):
        self.launcher, self.root = Path(launcher).resolve(), root
        self.home = root / "launcher"
        self.revision = revision(sdk)
        version = self.home / "versions" / VERSION
        resources = version / ".local/horizon-client" / lab.VERSION
        resources.mkdir(parents=True)
        for name in ("horizon-resources.json", "registries.json"):
            (resources / name).write_text("{}")
        (version / "research-lock.json").write_text(json.dumps({"minecraft": {"version": lab.VERSION}}))
        (version / "developer.json").write_text(json.dumps({"revision": self.revision}))
        install_base_client(sdk, version)
        if rust:
            # What mixins copy the game's functions out of.
            # With LF, as the game build's own copy.
            subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "archive",
                            "-o", str(version / "developer-source.tar"), self.revision], cwd=ROOT, check=True)
        (version / ".installed").touch()
        homes = {key: root / key.lower() for key in ("HOME", "HORIZON_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                                                     "XDG_CACHE_HOME", "HORIZON_LAUNCHER_TRASH",
                                                     "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP")}
        for home in homes.values():
            home.mkdir()
        self.game_home = homes["HORIZON_HOME"]
        self.environment = lab.game_env(
            **{key: str(value) for key, value in homes.items()}, HORIZON_LAUNCHER_HOME=str(self.home),
            HORIZON_LAUNCHER_DEVELOPER_SDK=str(Path(sdk).resolve()))
        if not rust:
            # Nothing to download from, and no compiler to find.
            self.environment["HORIZON_DIST"] = "https://localhost:9/{tag}/{file}"
            if sys.platform != "win32":
                self.environment["PATH"] = str(root / "no-programs")

    def run(self, *arguments):
        command = [str(self.launcher), *map(str, arguments)]
        print("+", " ".join(command), flush=True)
        started = time.monotonic()
        done = subprocess.run(command, env=self.environment, cwd=self.root, text=True, encoding="utf-8",
                              errors="replace", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        print(done.stdout, end="")
        print(f"exit {done.returncode} after {time.monotonic() - started:.1f} s", flush=True)
        if done.returncode:
            log = self.log()
            print("\n".join(log.splitlines()[-120:]))
            sys.exit(f"{arguments[0]} failed")
        return done.stdout

    def log(self):
        log = self.home / "native/build.log"
        return log.read_text(encoding="utf-8", errors="replace") if log.is_file() else ""

    def install(self, packages):
        """Puts the packages in the game folder and turns each on, as the Mods page does; returns their ids."""
        folder = self.game_home / "horizon-native-mods"
        shutil.copytree(packages, folder)
        ids = set()
        for path in folder.glob("*.hmod"):
            with zipfile.ZipFile(path) as package:
                ids.add(tomllib.loads(package.read("horizon-mod.toml").decode("utf-8"))["id"])
        (self.game_home / "horizon-mods.txt").write_text("".join(f"mod.{name}:true\n" for name in sorted(ids)))
        return ids

    def played(self):
        """The folder of the version the launcher built, and its record."""
        found = [path.parent for path in (self.home / "versions").glob("*/native-mods.json")]
        if len(found) != 1:
            sys.exit(f"expected one built version, found {found}")
        return found[0], json.loads((found[0] / "native-mods.json").read_text(encoding="utf-8"))

    def start(self, *, command_prefix=()):
        """Starts the built game and checks what the mods changed."""
        folder, _ = self.played()
        game = self.root / "game"
        game.mkdir()
        (game / "eula.txt").write_text("eula=true\n")
        command = [str(folder / f"horizon-client{EXE}"), "--resources", str(self.root / "none"), "--dedicated", "--nogui"]
        done = subprocess.run([*command_prefix, *command], cwd=game, env=self.environment, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=300)
        print(done.stdout, end="")
        starts = re.findall(r"ready: head (.+), dedicated true", done.stdout)
        if starts != STARTS:
            sys.exit(f"the changes to the start ran as {starts}, not {STARTS}")
        made = re.findall(r"ready: made (\w+)", done.stdout)
        if made != MADE:
            sys.exit(f"the changes around and inside one function ran as {made}, not {MADE}")
        if not re.search(r"(?s)game files are missing: no horizon-resources\.json in .*" + re.escape(RESULTS), done.stdout):
            sys.exit(f"the message doesn't end with{RESULTS}")
        print("The mods' changes ran in their order.")
        return done.stdout


def sources(into, commit, more=()):
    """The mods as their author has them, made for this commit, with those in the folders `more`."""
    mixins = re.search(r'^pub const REV: &str = "(.*)";$',
                       (ROOT / "crates/horizon-mod-package/src/mixins_tool.rs").read_text(), re.M).group(1)
    for mods in (MODS, *more):
        shutil.copytree(mods, into, dirs_exist_ok=True)
    for manifest in into.glob("*/horizon-mod.toml"):
        text = manifest.read_text(encoding="utf-8")
        expected = tomllib.loads(text)
        # HEAD is both a revision placeholder and a real native mixin kind.
        # Bind only the three native metadata fields, not quoted tokens elsewhere;
        # compare the parsed result to the original manifest with those fields set.
        for field, placeholder, value in (("game", "GAME", lab.VERSION),
                                          ("horizon", "HEAD", commit),
                                          ("mixins", "MIXINS", mixins)):
            if expected.get("native", {}).get(field) != placeholder:
                raise ValueError(f"{manifest}: expected native.{field} = {placeholder}")
            expected["native"][field] = value
            pattern = rf'(?m)^([ \t]*{field}[ \t]*=[ \t]*)"{placeholder}"(?=[ \t]*(?:#.*)?$)'
            text, count = re.subn(pattern, lambda match: match.group(1) + json.dumps(value), text)
            if count != 1:
                raise ValueError(f"{manifest}: expected exactly one {field} placeholder")
        if tomllib.loads(text) != expected:
            raise ValueError(f"{manifest}: binding native metadata changed other manifest fields")
        manifest.write_text(text, encoding="utf-8")
    return into


def pack(launcher, sdk, out, root):
    author = Computer(launcher, sdk, root / "author", rust=True)
    mods = sources(root / "mods", author.revision)
    author.run("native-pack", mods, "--output", out / "with-source", "--version", VERSION, "--trust-native-code")
    author.run("native-pack", mods, "--output", out / "without-source", "--version", VERSION, "--without-source",
               "--trust-native-code")
    # The same mods, compiled together on a player's computer, do the same.
    together = Computer(launcher, sdk, root / "together", rust=True)
    together.run("native-build", mods, "--version", VERSION, "--trust-native-code")
    together.start()


def play(launcher, sdk, out, root):
    names = {path.name for path in MODS.iterdir() if path.is_dir()}
    for kind in ("with-source", "without-source"):
        player = Computer(launcher, sdk, root / kind, rust=False)
        found = player.install(out / kind)
        if found != names:
            sys.exit(f"{kind} has the packages {found}, not {names}")
        player.run("native-build", "--version", VERSION, "--trust-native-code")
        _, record = player.played()
        if record["route"] != "ready" or record.get("left_out"):
            sys.exit(f"the mods were not all installed as they are: {record}")
        for tool in ("rust", "tools"):
            if any((player.home / "native" / tool).glob("*")) or any((player.home / tool).glob("*")):
                sys.exit(f"the launcher fetched {tool}")
        player.start()


def main():
    if len(sys.argv) != 5 or sys.argv[1] not in ("pack", "play"):
        sys.exit(__doc__)
    part = {"pack": pack, "play": play}[sys.argv[1]]
    out = Path(sys.argv[4]).resolve()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        part(sys.argv[2], sys.argv[3], out, Path(scratch).resolve())


if __name__ == "__main__":
    main()
