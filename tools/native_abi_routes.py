"""Start one game with every kind of mod: two compiled for this exact build, one ready-made ([abi]), one WebAssembly
and Horizon's own built-in one. No Minecraft files are needed: the game loads its mods, then stops because the
prepared files are missing (tools/prebuilt_game.py `start` does the same without the last two kinds).

    HORIZON_SDK_EXTRA_FEATURES=generated-native python tools/prebuilt_game.py build prebuilt
    python tools/prebuilt_game.py smoke prebuilt
    python tools/native_abi_package.py --keep mods
    python tools/native_abi_routes.py prebuilt mods"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import lab
import prebuilt_game as sdk

ABI = "HORIZON_EXPERIMENTAL_NATIVE_C"


def start(folder: Path, mods: Path, package: Path) -> str:
    """What the game in `folder` prints until it stops, started with the ready-made mod `package`."""
    with tempfile.TemporaryDirectory(dir=folder.parent) as scratch:
        env = lab.game_env(RUST_BACKTRACE="1", RUST_LOG="info", **{ABI: package})
        if sys.platform == "win32":
            # As on a player's computer (prebuilt_game.py `start`).
            env["PATH"] = os.pathsep.join(
                entry for entry in env["PATH"].split(os.pathsep)
                if entry and not any((Path(entry) / name).is_file() for name in sdk.MINGW_RUNTIME))
        result = subprocess.run(
            [folder / sdk.EXECUTABLE, "--resources", Path(scratch) / "none", "--game-dir", scratch, "--headless",
             "--dev-mod", mods / "several_wasm.hmod"],
            cwd=scratch, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
            errors="replace", timeout=300)
    print(result.stdout, f"exit {result.returncode}", sep="\n", flush=True)
    return result.stdout


def require(output: str, *lines: str, without: tuple[str, ...] = ()) -> None:
    if missing := [line for line in lines if line not in output]:
        sys.exit(f"the game did not say {missing}")
    if found := [line for line in (*without, "panicked") if line in output]:
        sys.exit(f"the game said {found}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("sdk", type=Path, help="the folder of prebuilt_game.py build, after smoke")
    parser.add_argument("mods", type=Path, help="the folder of native_abi_package.py --keep")
    options = parser.parse_args()
    mods = options.mods.resolve()
    ready = mods / "several_b.hmod"
    with tempfile.TemporaryDirectory(dir=options.sdk.resolve().parent) as scratch:
        game = Path(scratch) / "game"
        shutil.copytree(options.sdk.resolve().parent / sdk.SMOKE, game)
        shutil.copy2(mods / "horizon-wasm-std.wasm", game)

        print("Every kind of mod together", flush=True)
        loaded = ("wasm mods loaded (1)", sdk.NO_RESOURCES, sdk.OFFICIAL_PARTS)
        require(start(game, mods, ready), "generated-native id=several_b", *loaded, without=("refused",))

        print("A ready-made mod that can't load is left out, and the others stay", flush=True)
        broken = Path(scratch) / "broken.hmod"
        broken.write_bytes(ready.read_bytes()[:1000])
        require(start(game, mods, broken), *loaded, without=("generated-native id=",))

        print("A changed library of a mod compiled for this build still stops the start", flush=True)
        record = json.loads((game / "native-mods.json").read_text())["libraries"][0]
        with (game / record["file"]).open("ab") as library:
            library.write(b"changed")
        require(start(game, mods, ready), "refusing native startup", "hash mismatch",
                without=("generated-native id=", *loaded))
    print("PASS: every kind of mod loaded in one game")


if __name__ == "__main__":
    main()
