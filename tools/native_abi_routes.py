"""Start one game with every kind of mod: two compiled for this exact build, one ready-made ([abi]), one WebAssembly
and Horizon's own built-in one. No Minecraft files are needed: the game loads its mods, then stops because the
prepared files are missing (tools/prebuilt_game.py `start` does the same without the last two kinds). Then three
ready-made mods share the events of a game that reads a made-up world's data.

    HORIZON_SDK_EXTRA_FEATURES=generated-native python tools/prebuilt_game.py build prebuilt
    python tools/prebuilt_game.py smoke prebuilt
    python tools/native_abi_package.py --keep mods
    python tools/native_abi_routes.py prebuilt mods

With `--launcher PROGRAM` the two pinned mods are instead those of tools/ci/ready-made-check, whose mixins change
functions of the game, and tools/ci/mods-beside-abi, which calls one that is not in the mod API. The launcher compiles
them, as on a player's computer, so the prebuilt game has to be made from this checkout's commit."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

import lab
import prebuilt_game as sdk

sys.path.insert(0, str(lab.ROOT))
from tools.ci import ready_made_check as patched  # noqa: E402

ABI = "HORIZON_EXPERIMENTAL_NATIVE_C"
BESIDE = lab.ROOT / "tools/ci/mods-beside-abi"


def start(folder: Path, mods: Path, *packages: Path, world: bool = False, **extra: str) -> str:
    """What the game in `folder` prints until it stops, started with the ready-made mods `packages`. With `world` it
    opens the data of a small world, for its command that converts one, and has to end well."""
    with tempfile.TemporaryDirectory() as scratch:
        if packages:
            extra[ABI] = os.pathsep.join(map(str, packages))
        env = lab.game_env(RUST_BACKTRACE="1", RUST_LOG="info", **extra)
        if sys.platform == "win32":
            # As on a player's computer (prebuilt_game.py `start`).
            env["PATH"] = os.pathsep.join(
                entry for entry in env["PATH"].split(os.pathsep)
                if entry and not any((Path(entry) / name).is_file() for name in sdk.MINGW_RUNTIME))
        resources = Path(scratch) / "resources"
        arguments = ["--headless"]
        if world:
            made_up_files(resources, Path(scratch) / "world")
            arguments = ["convert", "world", "--into", "native"]
        result = subprocess.run(
            [folder / sdk.EXECUTABLE, "--resources", resources, "--game-dir", Path(scratch) / "game",
             "--dev-mod", mods / "several_wasm.hmod", *arguments],
            cwd=scratch, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
            errors="replace", timeout=300)
    print(result.stdout, f"exit {result.returncode}", sep="\n", flush=True)
    if world and result.returncode:
        sys.exit("the game did not open the world's data")
    return result.stdout


def version(name: str) -> str:
    """The constant `name` of the game's version."""
    source = (lab.ROOT / "crates/horizon-core/src/version.rs").read_text(encoding="utf-8")
    return re.search(rf'pub const {name}: [&\w]+ = "?([\w.]+)"?;', source)[1]


def made_up_files(resources: Path, world: Path) -> None:
    """Prepared files with a few blocks and a world without chunks, none of it Minecraft's. They are enough for the
    game to register its mods' content and to read a world's data
    (crates/horizon-game/tests/it/world_convert.rs uses the same)."""
    blocks = [f"minecraft:{name}" for name in
              ("air", "bedrock", "dirt", "stone", "sand", "oak_planks", "bricks", "chest")]
    empty = {name: {} for name in blocks}
    ids = {name: {"protocol_id": i} for i, name in enumerate(blocks)}
    solid = json.dumps({"values": blocks[1:]})
    files = {
        "horizon-resources.json": {"version": version("VANILLA_VERSION"), "data_version": int(version("DATA_VERSION"))},
        "facts.json": {"states": [[name, name == blocks[0], False, "", {"id": name}] for name in blocks],
                       "defaults": {name: i for i, name in enumerate(blocks)}},
        "block-tags.json": {f"minecraft:blocks_{kind}": solid for kind in
                            ("motion_in_heightmap", "motion_in_heightmap_no_leaves", "fluid_flow")},
        "block-behaviours.json": {"blocks": [{"name": name, "class": ["Block"]} for name in blocks], "fluids": [],
                                  "states": [[0, 0] for _ in blocks], "items": empty},
        "registries.json": {"minecraft:item": {"entries": ids}, "minecraft:block": {"entries": ids},
                            "minecraft:block_entity_type": {"entries": {"minecraft:chest": {"protocol_id": 0}}},
                            "minecraft:data_component_type": {"entries": {"minecraft:lock": {"protocol_id": 0}}}},
        "gameplay-facts.json": {"states": [{"id": i, "item": name, "block_entity": name == "minecraft:chest"}
                                           for i, name in enumerate(blocks)]},
        "items.json": empty,
        "command-registries.json": {
            "blocks": empty, "items": blocks, "persistent_components": ["minecraft:lock"],
            "by_registry": {"minecraft:block": {"ids": blocks, "tags": []},
                            "minecraft:item": {"ids": blocks, "tags": []},
                            "minecraft:data_component_type": {"ids": ["minecraft:lock"]}}},
        "data/minecraft/worldgen/biome/plains.json": {},
        "data/minecraft/tags/item/planks.json": {"values": []},
    }
    for name, content in files.items():
        (resources / name).parent.mkdir(parents=True, exist_ok=True)
        (resources / name).write_text(json.dumps(content), encoding="utf-8")

    def named(kind: int, name: str) -> bytes:
        return struct.pack(">BH", kind, len(name)) + name.encode()
    numbers = {"version": 19133, "DataVersion": int(version("DATA_VERSION"))}
    level = b"".join(named(3, name) + struct.pack(">i", number) for name, number in numbers.items())
    (world / "dimensions/minecraft/overworld/region").mkdir(parents=True)
    (world / "level.dat").write_bytes(gzip.compress(named(10, "") + named(10, "Data") + level + bytes(2)))


def require(output: str, *lines: str, without: tuple[str, ...] = (), panics: bool = False) -> None:
    if missing := [line for line in lines if line not in output]:
        sys.exit(f"the game did not say {missing}")
    if found := [line for line in (*without, *([] if panics else ["panicked"])) if line in output]:
        sys.exit(f"the game said {found}")


def several(game: Path, mods: Path, broken: Path) -> None:
    """Three ready-made mods and a WebAssembly one take part in the same events of the real game. A damaged package
    stays out, and one that fails in an event is no longer called while the others go on."""
    a, b, c, wasm = (f"several_{name}" for name in ("a", "b", "c", "wasm"))
    packages = [mods / f"{name}.hmod" for name in (c, a, b)]
    for failing in (None, b):
        print(f"Several ready-made mods, {'one failing' if failing else 'all well'}", flush=True)
        output = start(game, mods, packages[0], broken, *packages[1:], world=True,
                       **({"HORIZON_ABI_SEVERAL_FAILS": failing} if failing else {}))
        require(output, *(f"generated-native id={name}" for name in (a, b, c)), "native mod left out: ", f"{broken}: invalid Zip archive",
                panics=failing is not None)
        registered = re.findall(r"several: (\w+) registers", output)
        # By the listeners' priorities, not in the order above; each finds what those before it added.
        files = re.findall(r"several: (\w+) time (\d+) after \[(.*)\]", output)
        order = [name for name in (a, b, wasm, c) if name != failing]
        expected = [(name, "1", " ".join(f"tags/{other}:item/own" for other in order[:i]))
                    for i, name in enumerate(order) if name != wasm]
        if registered != [c, a, b] or files != expected:
            sys.exit(f"the mods were called as {registered}, then as {files}, not as {expected}")


def beside_mixins(launcher: Path, prebuilt: Path, mods: Path, scratch: Path) -> None:
    """Mods with mixins and one with internals, compiled by the launcher, in one game with the others."""
    player = patched.Computer(launcher, prebuilt, scratch, rust=True)
    projects = patched.sources(scratch / "mods", player.revision, [BESIDE])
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
        output = start(game, mods, *([package] if package else []))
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

        several(game, mods, broken)

        print("A changed library of a mod compiled for this build still stops the start", flush=True)
        record = json.loads((game / "native-mods.json").read_text())["libraries"][0]
        with (game / record["file"]).open("ab") as library:
            library.write(b"changed")
        require(start(game, mods, ready), "refusing native startup", "hash mismatch",
                without=("generated-native id=", *loaded))
    print("PASS: every kind of mod loaded in one game")


if __name__ == "__main__":
    main()
