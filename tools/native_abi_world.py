"""Three ready-made mods in a running world: one cancels a chat line, one brings it back, one fails.

    python tools/native_abi_world.py GAME MODS TOOLS SCRATCH

GAME is the folder `prebuilt-smoke` of tools/prebuilt_game.py, MODS the one of tools/native_abi_package.py --keep, and
TOOLS holds horizon-ctl and horizon-prepare. A player opens a world to the local network and a second game joins it,
so that the lines come from a server over the network. Both run without a window or a GPU.

Needs a JDK. It downloads Minecraft's own files from Mojang into SCRATCH and prepares them in this checkout's .local:
never upload or cache either."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

import lab
import native_abi_mac_inputs as inputs
from native_abi_routes import ABI
import prebuilt_game as sdk

MODS = ("several_c", "several_a", "several_b")
# What the server sends, and the mods that add their letter to it, by their listeners' priorities. `None`: a cancelled
# line that isn't shown. `a` fails at `fail` and hears nothing from then on. These are /tellraw lines: a player's own
# chat reaches a mod as a translatable text, which these mods don't look into.
LINES = (("one", "a b c"), ("stop", None), ("stop, back", "a c"), ("two", "a b c"), ("fail", "b c"), ("three", "b c"))
# The same lines as each mod gets them: a cancelled one reaches only `c`, which asked for those.
HEARD = ["a one", "b one a", "c one a b", "a stop", "c stop a", "a stop, back", "c stop, back a",
         "a two", "b two a", "c two a b", "a fail", "b fail", "c fail b", "b three", "c three b"]


class Player:
    """One game without a window, played through horizon-ctl."""

    def __init__(self, name: str, options: argparse.Namespace, *arguments: str) -> None:
        self.name, self.folder = name, options.scratch / name
        self.folder.mkdir()
        self.ctl = [str(options.tools / f"horizon-ctl{EXE}"), "--socket", str(self.folder / "ctl.sock")]
        homes = {key: self.folder / key.lower() for key in
                 ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME")}
        packages = os.pathsep.join(str(options.mods / f"{mod}.hmod") for mod in MODS)
        self.env = lab.game_env(RUST_BACKTRACE="1", HORIZON_TELEMETRY_URL="off", **homes, **{ABI: packages})
        self.log = self.folder / "game.log"
        with self.log.open("wb") as output:
            self.game = subprocess.Popen(
                [options.game / sdk.EXECUTABLE, "--resources", lab.RESOURCES, "--game-dir", self.folder / "game",
                 "--headless", "--control", "--control-socket", self.folder / "ctl.sock", "--name", name,
                 "--render-distance", "4", *arguments],
                cwd=self.folder, env=self.env, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT)

    def __call__(self, *words: object) -> dict:
        done = subprocess.run([*self.ctl, *map(str, words)], env=self.env, cwd=self.folder, text=True,
                              encoding="utf-8", stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=900)
        said = done.stdout.strip().splitlines()
        reply = json.loads(said[-1]) if said else {"error": done.stderr.strip()}
        print(f"[{self.name}]", *words, "->", json.dumps(reply)[:400], flush=True)
        if done.returncode or "error" in reply:
            raise SystemExit(f"{self.name}: {words} failed")
        return reply

    def ready(self) -> None:
        """Waits until the game listens, and then until its world runs."""
        until = time.monotonic() + 300
        while not (self.folder / "ctl.sock").exists():
            if self.game.poll() is not None or time.monotonic() > until:
                raise SystemExit(f"{self.name} did not start listening (exit code {self.game.poll()})")
            time.sleep(0.2)
        self("wait-ready", 600)

    def said(self) -> str:
        return self.log.read_text(encoding="utf-8", errors="replace")


def prepare(options: argparse.Namespace) -> None:
    version, count, size = inputs.prepare_here(lab.ROOT / "research-lock.json", options.scratch / "mc")
    print(f"{count} pinned files of Minecraft {version}, {size >> 20} MiB", flush=True)
    done = subprocess.run(
        [options.tools / f"horizon-prepare{EXE}", "--prepare", "--root", lab.ROOT, "--minecraft-dir",
         options.scratch / "mc", "--server-jar", options.scratch / "mc/server.jar"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    if done.returncode:
        print("\n".join(done.stdout.splitlines()[-60:]))
        raise SystemExit("the game's files could not be prepared")


def play(options: argparse.Namespace, players: list[Player]) -> None:
    host = Player("Host", options, "--world", "several", "--seed", "1", "--creative")
    players.append(host)
    host.ready()
    port = host("lan", "open", 0, "commands")["port"]
    guest = Player("Guest", options, "--server", f"127.0.0.1:{port}")
    players.append(guest)
    guest.ready()
    for mod in MODS:
        if f"generated-native id={mod}" not in guest.said():
            raise SystemExit(f"{mod} did not load")
    for line, added in LINES:
        host("command", f"tellraw @a {json.dumps(line)}")
        if added:
            guest("wait-for", "chat", f"{line} {added}", "--timeout", 30, "--since", 0)
    starts = tuple(line for line, _ in LINES)
    shown = [line for line in reversed(guest("messages", 50)["chat"]) if line.startswith(starts)]
    expected = [f"{line} {added}" for line, added in LINES if added]
    if shown != expected:
        raise SystemExit(f"the guest's chat shows {shown}, not {expected}")
    heard = re.findall(r"several: (\w) hears \[(.+)\]", guest.said())
    heard = [f"{mod} {line}" for mod, line in heard if line.startswith(starts)]
    if heard != HEARD:
        raise SystemExit(f"the mods heard {heard}")
    if "asked to fail" not in guest.said():
        raise SystemExit("the failing mod did not fail")
    # Both games go on with one mod less, and end as usual.
    for player in (guest, host):
        player("wait", 40)
        player("quit")
        if code := player.game.wait(timeout=300):
            raise SystemExit(f"{player.name} ended with exit code {code}")
    print("PASS: in a running world one mod cancelled a chat line, one brought one back, and one failed alone")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("game", "mods", "tools", "scratch"):
        parser.add_argument(name, type=lambda path: Path(path).resolve())
    options = parser.parse_args()
    options.scratch.mkdir(parents=True)
    prepare(options)
    players: list[Player] = []
    try:
        play(options, players)
    except BaseException:
        for player in players:
            print(f"--- {player.name}'s log", *player.said().splitlines()[-120:], sep="\n", flush=True)
        raise
    finally:
        for player in players:
            player.game.kill()


EXE = ".exe" if sys.platform == "win32" else ""

if __name__ == "__main__":
    main()
