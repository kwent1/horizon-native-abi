"""Start one game with every kind of mod: two compiled for this exact build, one ready-made ([abi]), one WebAssembly
and Horizon's own built-in one. No Minecraft files are needed: the game loads its mods, then stops because the
prepared files are missing (tools/prebuilt_game.py `start` does the same without the last two kinds).

    HORIZON_SDK_EXTRA_FEATURES=generated-native python tools/prebuilt_game.py build prebuilt
    python tools/prebuilt_game.py smoke prebuilt
    python tools/native_abi_package.py --keep mods
    python tools/native_abi_routes.py prebuilt mods

With `--launcher PROGRAM` the two pinned mods are instead those of tools/ci/ready-made-check, whose mixins change
functions of the game, and tools/ci/mods-beside-abi, which calls one that is not in the mod API. The launcher compiles
them, as on a player's computer, so the prebuilt game has to be made from this checkout's commit."""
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

import lab
import prebuilt_game as sdk

sys.path.insert(0, str(lab.ROOT))
from tools.ci import ready_made_check as patched  # noqa: E402

ABI = "HORIZON_EXPERIMENTAL_NATIVE_C"
BESIDE = lab.ROOT / "tools/ci/mods-beside-abi"


def start(folder: Path, mods: Path, package: Path | None) -> str:
    """What the game in `folder` prints until it stops, started with the ready-made mod `package`."""
    with tempfile.TemporaryDirectory(dir=folder.parent) as scratch:
        env = lab.game_env(RUST_BACKTRACE="1", RUST_LOG="info", **({ABI: package} if package else {}))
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


def beside_mixins(launcher: Path, prebuilt: Path, mods: Path, scratch: Path) -> None:
    """Mods with mixins and one with internals, compiled by the launcher, in one game with the others."""
    player = patched.Computer(launcher, prebuilt, scratch, rust=True)
    projects = patched.sources(scratch / "mods", player.revision)
    shutil.copytree(BESIDE / "uses_internal", projects / "uses_internal")
    manifest = projects / "uses_internal/horizon-mod.toml"
    manifest.write_text(manifest.read_text(encoding="utf-8").replace('"GAME"', f'"{lab.VERSION}"')
                        .replace('"HEAD"', f'"{player.revision}"'), encoding="utf-8")
    player.run("native-build", projects, "--version", patched.VERSION, "--trust-native-code")
    game, record = player.played()
    if record.get("left_out"):
        sys.exit(f"the launcher left mods out: {record}")
    shutil.copy2(mods / "horizon-wasm-std.wasm", game)
    # Java's own seed of a name is the two halves of its MD5.
    internal = f"internal: {hashlib.md5(b'horizon').hexdigest()}"
    ready = mods / "several_b.hmod"
    for package, abi in ((ready, "generated-native id=several_b"), (None, None)):
        print(f"Mixins and internals {'beside a' if package else 'without the'} ready-made mod", flush=True)
        output = start(game, mods, package)
        require(output, internal, "wasm mods loaded (1)", sdk.NO_RESOURCES, *([abi] if abi else []),
                without=("refused", *([] if abi else ["generated-native id="])))
        heads = re.findall(r"ready: head (.+), dedicated false", output)
        made = re.findall(r"ready: made (\w+)", output)
        if heads != patched.STARTS or made != patched.MADE or patched.RESULTS not in output:
            sys.exit(f"the mixins ran as {heads} and {made}")
    print("PASS: mods with mixins and internals run beside a ready-made one")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("sdk", type=Path, help="the folder of prebuilt_game.py build, after smoke")
    parser.add_argument("mods", type=Path, help="the folder of native_abi_package.py --keep")
    parser.add_argument("--launcher", type=Path, help="run the part with mixins and internals, with this launcher")
    options = parser.parse_args()
    mods = options.mods.resolve()
    if options.launcher:
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
            return beside_mixins(options.launcher.resolve(), options.sdk.resolve(), mods, Path(scratch).resolve())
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
