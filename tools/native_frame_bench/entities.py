"""Replay an identical saved mob population with zero mods or one listener."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import shutil

from run import play, scene, sha

PATH = "fly 112.5 93 48.5 136.5 93 68.5 4 32 raw"
GRID = [(114.5 + 3 * i, 84.0, 54.5 + 3 * j) for i in range(8) for j in range(4)]
# One column/request, or one batch of all eight columns.
FIRST = [("vanilla", 0), ("rust", 1), ("c", 1), ("wasm", 1), ("wasm", 8), ("c", 8), ("rust", 8)]
ORDER = FIRST + list(reversed(FIRST))


def herd(call):
    mobs = call("mobs 40")["near"]
    cows = {
        tuple(m["pos"]): m["id"]
        for m in mobs
        if m["kind"] == "minecraft:cow" and tuple(m["pos"]) in GRID
    }
    if len(cows) != 32 or len(set(cows.values())) != 32:
        raise RuntimeError(f"only {len(cows)} of 32 stationary cows found")
    return [cows[p] for p in GRID]


def populate(base, exe, *, fixed_day=False):
    folder = base / "herd"
    scene(base, folder / "game")

    def commands(call, status):
        short = PATH.replace(" 4 32 raw", " 3 32 raw")
        call(short)
        call("mobs 28")
        if fixed_day:
            # An isolated benchmark save, not the player's world. Keep light,
            # weather and naturally spawning entities comparable across launches.
            for cmd in ("gamerule spawn_mobs false", "gamerule spawn_monsters false",
                        "gamerule advance_time false", "gamerule advance_weather false",
                        "time set noon", "weather clear 1000000"):
                call("chat /" + cmd)
        for x, y, z in GRID:
            call(
                f"chat /summon minecraft:cow {x} {int(y)} {z} "
                + "{NoAI:1b,NoGravity:1b,PersistenceRequired:1b,Silent:1b}"
            )
        for _ in range(2):
            call(short)
            herd(call)
        if fixed_day and call("status")["day_time"] != 6000:
            raise ValueError("could not freeze benchmark daylight at noon")

    play(base, exe, folder, {}, commands)


def verify(data, width, ids, *, reuse=False, repeats=1):
    b = data["native_frame"]
    frames = data["frames"]
    if not (b["counting"] and b["client_alloc"][0] > 0 and b["client_alloc"][1] > 0):
        raise ValueError("inactive allocation meter")
    # Game::render_frame skips the dispatch site when no listener is registered.
    calls = frames if width else 0
    if (
        len(data["frame_ms"]) != frames
        or frames <= 0
        or not (len(b["queries"]) == len(b["hooks"]) == calls)
    ):
        raise ValueError("incomplete samples")
    if not b["ticks_ns"] or min(b["ticks_ns"]) <= 0 or min(data["frame_ms"]) <= 0:
        raise ValueError("missing tick or frame timing")
    if len(ids) != 32 or len(set(ids)) != 32 or min(ids) <= 0:
        raise ValueError("invalid server roster")
    expected = [8 // width, 32, sum(ids), sum(i * i for i in ids)] if width else [0] * 4
    expected = [n * repeats for n in expected]
    for hook, row in zip(b["hooks"], b["queries"]):
        if hook[1:] != [0, 0, 0] or row[:4] != expected:
            raise ValueError(f"unexpected hook {hook}, query {row}, expected {expected}")
        if len(row) != 6 or min(row[4:]) < 0 or (width and not reuse and row[4] < expected[0]):
            raise ValueError(f"missing allocations {row}")
    if reuse or "batch_meter" in b:
        meter = b["batch_meter"]
        if len(meter) != calls:
            raise ValueError("missing query meter")
        for row, (n, a, size) in zip(b["queries"], meter):
            if n != (expected[0] if reuse else 0) or not (0 <= a <= row[4] and 0 <= size <= row[5]):
                raise ValueError("wrong query path or bad counter")
            if not n and (a or size):
                raise ValueError("allocations without a batch call")
            if (a == 0) != (size == 0) or (row[4] == 0) != (row[5] == 0):
                raise ValueError("inconsistent allocation counters")


def session(
    base,
    target,
    root,
    number,
    route,
    width,
    pilot,
    *,
    reuse=False,
    monitor=False,
    package="entity-package",
    rows_only=False,
    profile=False,
    repeats=1,
    measured_command=PATH,
    measured_laps=None,
    abi_fixture=False,
):
    folder = root / f"{number:02}-{route}-{width}"
    original = target / "frame-exe/horizon-client.exe"
    exe = original
    env = {}
    if not reuse and width:
        env["HORIZON_ENTITY_LEGACY"] = "1"
    if width:
        env["HORIZON_ENTITY_BATCH"] = str(width)
    if route == "rust":
        exe = target / "frame-rust/horizon-client.exe"
        if not exe.exists():
            shutil.copyfile(original, exe)
        if sha(exe) != sha(original):
            raise ValueError("unequal clients")
    elif route in ("c", "abi"):
        env["HORIZON_EXPERIMENTAL_NATIVE_C"] = str(base / package)
        if rows_only:
            env["HORIZON_ENTITY_ROWS"] = "1"
        if profile:
            env["HORIZON_C_PROFILE"] = "1"
    elif route == "wasm":
        env["HORIZON_FRAME_WASM"] = "1"
    inputs = scene(base, folder / "game", source=base / "herd/game")
    cache = root / ".horizon-cache"
    local = folder / "game/.horizon-cache"
    if cache.exists():
        cache.rename(local)
    c = base / package / "mod.dll"
    rust = target / "frame-rust/fixture.dll"
    meta = dict(
        number=number,
        reuse=reuse,
        package=package,
        rows_only=rows_only,
        profile=profile,
        repeats=repeats,
        route=route,
        width=width,
        inputs=inputs,
        client=sha(exe),
        c=sha(c),
        rust=sha(rust),
        revision=(target / "frame-exe/revision.txt").read_text().strip(),
        command=measured_command,
        laps=[],
    )

    if abi_fixture:
        meta["abi_fixture"] = True
        meta["abi_manifest"] = sha(base / package / "native-c.toml")
        meta["abi_record"] = sha(base / package / "native-bridge.json")
        meta["abi_build"] = sha(base / package / "fixture-build.json")
        meta["rust_record"] = sha(target / "frame-rust/native-mods.json")
        meta["rust_build"] = sha(target / "frame-rust/fixture-build.json")
        meta["rust_manifest"] = sha(target / "frame-rust/horizon-native-mods/fixture/horizon-mod.toml")
        meta["rust_runtime"] = {
            dll.name: sha(dll) for dll in sorted((target / "frame-rust").glob("std-*.dll"))
        }

    def commands(call, status):
        meta["start"] = status["player"]["position"]
        count = (1 if pilot else 3) if measured_laps is None else measured_laps
        for lap in range(2 + count):
            if monitor:
                from system_load import snapshot

                before = snapshot()
            command = PATH if lap < 2 else measured_command
            data = call(command)
            load = [before, snapshot()] if monitor else None
            (folder / f"flight-{lap}.json").write_text(json.dumps(data))
            b = data["native_frame"]
            s = call("status")
            render = s["renderer"]
            keep = (
                "backend",
                "gpu",
                "driver",
                "size",
                "present_mode",
                "resolution_scale",
                "dynamic_resolution",
                "msaa_samples",
            )
            print(
                folder.name,
                lap,
                round(data["avg_fps"], 1),
                "fps",
                data["frames"],
                "frames",
                len(b["ticks_ns"]),
                "ticks",
                b["queries"][-1:],
                "client",
                b["client_alloc"],
                "sections",
                render["drawn_sections"],
                flush=True,
            )
            if monitor and width:
                print(
                    "batch",
                    b["batch_meter"][-1:],
                    "allocating hooks",
                    sum(r[4] > 0 for r in b["queries"]),
                    flush=True,
                )
            ids = herd(call)
            meta["laps"].append(
                dict(
                    warmup=lap < 2,
                    command=command,
                    load=load,
                    ids=ids,
                    end=s["player"]["position"],
                    day=s["day_time"],
                    sections=render["drawn_sections"],
                    loading=s["terrain_loading"],
                    graphics={k: render[k] for k in keep},
                )
            )
            (folder / "progress.json").write_text(json.dumps(meta))
            if lap >= 2:
                verify(data, width, ids, reuse=reuse, repeats=repeats)
                if (
                    s["terrain_loading"]
                    or not render["drawn_sections"]
                    or s["player"]["position"] != [136.5, 93, 68.5]
                ):
                    raise ValueError("incomplete flight")

    try:
        play(base, exe, folder, env, commands)
    finally:
        if local.is_dir() and not cache.exists():
            local.rename(cache)
    log = (folder / "client.log").read_text(encoding="utf8", errors="replace")
    if any(
        s in log
        for s in [
            "stopped its group",
            "panicked at",
            "refusing native",
            "mod fixture content not loaded",
        ]
    ):
        raise ValueError("client fault")
    if ("generated-native id=fixture " in log) != (route == "abi"):
        raise ValueError("unexpected generated listener")
    if ("native-c build=" in log) != (route == "c") or ("entity-bench wasm width=" in log) != (
        route == "wasm"
    ):
        raise ValueError("unexpected listener")
    if ("content from 1 mod(s)" in log) != (route == "rust"):
        raise ValueError("unexpected native inventory")
    if route == "c" and ("native-c build=" + meta["revision"] + " ") not in log:
        raise ValueError("client identity mismatch")
    if sha(c) != meta["c"] or sha(rust) != meta["rust"]:
        raise ValueError("changed DLL")
    (folder / "session.json").write_text(json.dumps(meta, indent=2))
    return meta


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--populate", type=Path)
    parser.add_argument("--series", default="entity-series")
    parser.add_argument("--target", default="entity-final")
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    base = args.root.resolve()
    if args.populate:
        populate(base, args.populate.resolve())
        return
    with series_directory(base, args.series) as root:
        run_all(base, root, args)


@contextmanager
def series_directory(base, name, *, resume=False):
    root = base / name
    root.mkdir(exist_ok=resume)
    # Reuse derived tables only. Never copy the junctions into the asset tree.
    cache = base / "herd/game/.horizon-cache"
    derived = root / ".horizon-cache"
    if cache.exists():
        cache.rename(derived)
    try:
        yield root
    finally:
        if derived.is_dir() and not cache.exists():
            derived.rename(cache)


def run_all(base, root, args):
    reference = None
    for number, (route, width) in enumerate(
        [("wasm", 1), ("c", 8), ("rust", 1), ("vanilla", 0)] if args.pilot else ORDER, 1
    ):
        meta = session(base, base / args.target, root, number, route, width, args.pilot)
        current = [meta[k] for k in ("inputs", "client", "rust", "c", "revision", "command", "start")]
        if reference and current != reference:
            raise ValueError("unequal inputs")
        reference = current


if __name__ == "__main__":
    main()
