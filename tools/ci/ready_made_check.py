#!/usr/bin/env python3
"""Ready-made builds of native mods end to end (docs/ready-made-native-mods.md), with the real launcher and game.

  ready_made_check.py pack LAUNCHER SDK OUT   on a computer with Rust: makes the packages of `ready-made-check/`, with
                                              and without their source, and checks the same mods compiled together
  ready_made_check.py play LAUNCHER SDK OUT   on a computer without Rust: installs those packages and starts the game

SDK is a folder `tools/prebuilt_game.py build` made. The mods all change the same two
functions, which the game runs before it needs any Minecraft file: it then stops at the missing prepared files, whose
message the mods have changed.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MODS = ROOT / "tools/ci/ready-made-check"
VERSION = "developer-ready-made-check"
EXE = ".exe" if sys.platform == "win32" else ""
# `line_first` asks to be before `line_high`; the others go by their numbers.
STARTS = ["first", "high", "low", "user", "crate 42"]
RESULTS = " [first] [high] [low]"

sys.path.insert(0, str(ROOT / "tools"))
import lab  # noqa: E402


def revision(sdk):
    """The commit the SDK was made from: HEAD, or an earlier one when only the launcher has changed since."""
    return json.loads((Path(sdk) / "horizon-prebuilt.json").read_text(encoding="utf-8"))["commit"]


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
        if rust:
            # What mixins copy the game's functions out of.
            subprocess.run(["git", "archive", "-o", str(version / "developer-source.tar"), self.revision], cwd=ROOT,
                           check=True)
        (version / ".installed").touch()
        homes = {key: root / key.lower() for key in ("HOME", "HORIZON_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                                                     "XDG_CACHE_HOME", "HORIZON_LAUNCHER_TRASH",
                                                     "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP")}
        for home in homes.values():
            home.mkdir()
        self.game_home = homes["HORIZON_HOME"]
        self.environment = lab.game_env(
            **{key: str(value) for key, value in homes.items()}, HORIZON_LAUNCHER_HOME=str(self.home),
            HORIZON_LAUNCHER_NO_SELF_UPDATE="1", HORIZON_NO_AUDIO="1",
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

    def played(self):
        """The folder of the version the launcher built, and its record."""
        found = [path.parent for path in (self.home / "versions").glob("*/native-mods.json")]
        if len(found) != 1:
            sys.exit(f"expected one built version, found {found}")
        return found[0], json.loads((found[0] / "native-mods.json").read_text(encoding="utf-8"))

    def start(self):
        """Starts the built game and checks what the mods changed."""
        folder, _ = self.played()
        game = self.root / "game"
        game.mkdir()
        (game / "eula.txt").write_text("eula=true\n")
        command = [str(folder / f"horizon-client{EXE}"), "--resources", str(self.root / "none"), "--dedicated", "--nogui"]
        done = subprocess.run(command, cwd=game, env=self.environment, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=300)
        print(done.stdout, end="")
        starts = re.findall(r"ready: head (.+), dedicated true", done.stdout)
        if starts != STARTS:
            sys.exit(f"the changes to the start ran as {starts}, not {STARTS}")
        inside = re.escape(str(Path("none") / "inside"))
        if not re.search(rf"game files are missing: no horizon-resources\.json in .*{inside}\n[^\n]*(\n[^\n]*)*"
                         + re.escape(RESULTS), done.stdout):
            sys.exit(f"the message has no changed folder, or its end isn't{RESULTS}")
        print("The mods' changes ran in their order.")


def sources(into, commit):
    """The mods as their author has them, made for this commit."""
    mixins = re.search(r'^pub const REV: &str = "(.*)";$',
                       (ROOT / "crates/horizon-mod-package/src/mixins_tool.rs").read_text(), re.M).group(1)
    shutil.copytree(MODS, into)
    for manifest in into.glob("*/horizon-mod.toml"):
        text = manifest.read_text(encoding="utf-8")
        for name, value in (("GAME", lab.VERSION), ("HEAD", commit), ("MIXINS", mixins)):
            text = text.replace(f'"{name}"', f'"{value}"')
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
        packages = player.game_home / "horizon-native-mods"
        shutil.copytree(out / kind, packages)
        found = {path.name.rsplit("-", 1)[0] for path in packages.glob("*.hmod")}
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
