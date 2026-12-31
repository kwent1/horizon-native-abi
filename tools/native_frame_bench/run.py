"""Local Windows controller for the experimental real-client flight runs."""

import argparse, hashlib, json, os, shutil, socket, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import lab  # noqa: E402

WORLD_SEED = 314159
CONTROL_TIMEOUT_S = 90
# Raw flights contain multiple series per frame. Bound malformed responses
# without truncating legitimate high-FPS telemetry.
MAX_CONTROL_REPLY = 64 * 1024 * 1024


def request(endpoint, command, *, timeout=CONTROL_TIMEOUT_S):
    addr = json.loads(endpoint.read_bytes())
    if (not isinstance(addr, dict) or type(addr.get("port")) is not int
            or not 1 <= addr["port"] <= 65535
            or not isinstance(addr.get("token"), str) or len(addr["token"]) != 32
            or any(c not in "0123456789abcdefABCDEF" for c in addr["token"])):
        raise ValueError("invalid game control endpoint")
    if "\n" in command or "\r" in command:
        raise ValueError("invalid multiline game control command")

    deadline = time.monotonic() + timeout

    def remaining():
        seconds = deadline - time.monotonic()
        if seconds <= 0:
            raise TimeoutError("game control request deadline exceeded")
        return seconds

    # A socket inactivity timeout alone can be reset indefinitely by a
    # trickling response. Auth, writes and every read share this one deadline.
    with socket.create_connection(("127.0.0.1", addr["port"]), timeout=remaining()) as conn:
        pending = bytearray()

        def send(line):
            conn.settimeout(remaining())
            conn.sendall((line + "\n").encode())

        def read_object(limit):
            scanned = 0
            while True:
                remaining()
                end = pending.find(b"\n", scanned)
                if end >= 0:
                    if end + 1 > limit:
                        raise ValueError("game control reply exceeds size limit")
                    response = json.loads(pending[:end])
                    del pending[:end + 1]
                    if not isinstance(response, dict):
                        raise ValueError("invalid game control response")
                    return response
                if len(pending) >= limit:
                    raise ValueError("game control reply exceeds size limit")
                scanned = len(pending)
                conn.settimeout(remaining())
                part = conn.recv(min(65536, limit - scanned))
                if not part:
                    raise ConnectionError("game control closed before a complete reply")
                pending.extend(part)

        send("auth " + addr["token"])
        if read_object(4096).get("ok") is not True:
            raise RuntimeError("control auth failed")
        send(command)
        response = read_object(MAX_CONTROL_REPLY)
        if "error" in response:
            raise RuntimeError((command, response["error"]))
        return response


def isolated_env(folder, extra):
    env = {
        k: os.environ[k]
        for k in (
            "SystemRoot",
            "WINDIR",
            "SystemDrive",
            "ComSpec",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        )
        if k in os.environ
    }
    env["PATH"] = os.path.join(env["SystemRoot"], "System32")
    for name in (
        "HORIZON_HOME",
        "HORIZON_LAUNCHER_HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "HORIZON_LAUNCHER_TRASH",
        "HORIZON_LAUNCHER_CLIPBOARD",
        "HORIZON_LAUNCHER_DESKTOP",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "CARGO_HOME",
        "RUSTUP_HOME",
    ):
        sub = folder / name
        sub.mkdir(exist_ok=True)
        env[name] = str(sub)
    return lab.game_env(env, **extra)


def play(base, exe, folder, extra, commands):
    resources = base / "resources" / lab.VERSION
    folder.mkdir(exist_ok=True, parents=True)
    game = folder / "game"
    game.mkdir(exist_ok=True)
    endpoint = folder / "control.json"
    env = isolated_env(folder, extra)
    args = [
        exe,
        "--game-dir",
        game,
        "--resources",
        resources,
        "--offscreen",
        "--no-pause",
        "--width",
        "960",
        "--height",
        "540",
        "--render-distance",
        "4",
        "--world",
        "FrameTrial",
        "--creative",
        "--seed",
        str(WORLD_SEED),
        "--control-socket",
        endpoint,
        "--no-experimental-warning",
    ]
    with (folder / "client.log").open("wb") as log:
        p = subprocess.Popen(
            args, env=env, cwd=folder, stdout=log, stderr=subprocess.STDOUT, creationflags=8
        )
        try:
            deadline = time.monotonic() + 420
            while p.poll() is None and time.monotonic() < deadline:
                if endpoint.is_file():
                    try:
                        status = request(endpoint, "status", timeout=min(CONTROL_TIMEOUT_S, deadline - time.monotonic()))
                        if status.get("player") and status.get("renderer"):
                            break
                    except (OSError, json.JSONDecodeError):
                        pass
                time.sleep(0.5)
            else:
                raise RuntimeError((folder, "world not ready", p.poll()))
            print(folder.name, "ready", status["player"]["position"], flush=True)
            (folder / "start.json").write_text(json.dumps(status, indent=2))
            commands(lambda cmd: request(endpoint, cmd), status)
        finally:
            if p.poll() is None:
                try:
                    request(endpoint, "quit")
                except Exception as e:
                    print("quit", e)
                try:
                    p.wait(timeout=65)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()

        if p.returncode:
            raise RuntimeError((folder, "unexpected exit", p.returncode))


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def scene(base, directory, source=None):
    source = source or base / "frame-seed/game"
    directory.mkdir(parents=True)
    shutil.copytree(
        source / "saves/FrameTrial",
        directory / "saves/FrameTrial",
        ignore=shutil.ignore_patterns("session.lock"),
    )
    settings = (
        (source / "options.txt")
        .read_text()
        .replace("maxFps:120", "maxFps:260")
        .replace("enableVsync:true", "enableVsync:false")
    )
    settings = settings.replace("simulationDistance:12", "simulationDistance:5")
    if not all(
        s in settings.splitlines()
        for s in ["renderDistance:4", "simulationDistance:5", "maxFps:260", "enableVsync:false"]
    ):
        raise RuntimeError("unexpected seed options")
    (directory / "options.txt").write_text(settings)
    graphics = (
        (source / "horizon-graphics.txt")
        .read_text()
        .replace("terrainPipeline:auto", "terrainPipeline:mdi")
    )
    (directory / "horizon-graphics.txt").write_text(graphics)

    if not all(
        s in graphics.splitlines()
        for s in [
            "terrainPipeline:mdi",
            "resolutionScale:100",
            "dynamicResolution:false",
            "frameGeneration:off",
        ]
    ):
        raise RuntimeError("unexpected graphics")
    files = {
        p.relative_to(directory).as_posix(): sha(p) for p in sorted(directory.rglob("*")) if p.is_file()
    }
    return hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()


def seed(base, exe):
    def trial(call, status):
        for _ in range(2):
            x, y, z = status["player"]["position"]
            call(f"fly {x} {y+22} {z} {x+24} {y+22} {z+20} 4 32 raw")

    folder = base / "frame-seed"
    folder.mkdir()
    play(base, exe, folder, {}, trial)


def run(base, series, index, route, reads):
    folder = series / f"{index:02}-{route}-{reads}"
    target = base / "flight-run"
    original = target / "frame-exe/horizon-client.exe"
    exe = original
    if route == "rust":
        exe = target / "frame-rust/horizon-client.exe"
        if not exe.exists():
            shutil.copyfile(original, exe)
        if sha(exe) != sha(original):
            raise RuntimeError("different Rust client")
    env = {"HORIZON_FRAME_READS": str(reads)}
    if route == "wasm":
        env["HORIZON_FRAME_WASM"] = "1"
    if route == "c":
        env["HORIZON_EXPERIMENTAL_NATIVE_C"] = str(base / "frame-package")
    world = scene(base, folder / "game")
    cache = series / ".horizon-cache"
    local = folder / "game/.horizon-cache"
    if cache.exists():
        cache.rename(local)
    meta = dict(
        index=index,
        route=route,
        reads=reads,
        inputs=world,
        client=sha(exe),
        rust=sha(target / "frame-rust/fixture.dll"),
        c=sha(base / "frame-package/mod.dll"),
        revision=(target / "frame-exe/revision.txt").read_text().strip(),
        laps=[],
    )
    command = "fly 112.5 93 48.5 136.5 93 68.5 4 32 raw"
    meta["command"] = command

    def commands(call, status):
        meta["start"] = status["player"]["position"]
        for lap in range(5):
            result = call(command)
            (folder / f"flight-{lap}.json").write_text(json.dumps(result))
            bench = result["native_frame"]
            hooks, ticks = bench["hooks"], bench["ticks_ns"]
            state = call("status")
            render = state["renderer"]
            end = state["player"]["position"]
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
            meta["laps"].append(
                dict(
                    warmup=lap < 2,
                    position=end,
                    day_time=state["day_time"],
                    sections=render["drawn_sections"],
                    loading=state["terrain_loading"],
                    graphics={k: render[k] for k in keep},
                )
            )
            print(
                folder.name,
                lap,
                round(result["avg_fps"], 1),
                "fps",
                result["frames"],
                "frames",
                len(hooks),
                "hooks",
                len(ticks),
                "ticks",
                render["drawn_sections"],
                "sections",
                flush=True,
            )
            if not hooks or not ticks or not all(h[1:] == [reads, reads, 0] for h in hooks):
                raise RuntimeError("hook read, checksum or cancellation mismatch")
            if lap >= 2 and (
                len(hooks) != len(result["frame_ms"])
                or len(hooks) != result["frames"]
                or state["terrain_loading"]
                or not render["drawn_sections"]
                or end != [136.5, 93, 68.5]
            ):
                raise RuntimeError("incomplete gameplay flight")

    play(base, exe, folder, env, commands)
    trace = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    if any(
        s in trace
        for s in [
            "stopped its group",
            "panicked at",
            "refusing native",
            "mod fixture content not loaded",
        ]
    ):
        raise RuntimeError("client fault")
    if ("native-c build=" in trace) != (route == "c") or ("frame-bench wasm reads=" in trace) != (
        route == "wasm"
    ):
        raise RuntimeError("unexpected route")
    if route == "c" and ("native-c build=" + meta["revision"] + " ") not in trace:
        raise RuntimeError("client identity mismatch")
    if (
        sha(base / "frame-package/mod.dll") != meta["c"]
        or sha(target / "frame-rust/fixture.dll") != meta["rust"]
    ):
        raise RuntimeError("changed guest")
    local.rename(cache)
    (folder / "session.json").write_text(json.dumps(meta, indent=2))
    return meta


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--seed-with", type=Path, help="create the reusable snapshot with this unmodded executable"
    )
    parser.add_argument("--series", default="series")
    args = parser.parse_args()
    base = args.root.resolve()
    if args.seed_with:
        seed(base, args.seed_with.resolve())
        return
    series = base / args.series
    series.mkdir()
    order = [("rust", 1), ("c", 1), ("wasm", 1), ("wasm", 4096), ("c", 4096), ("rust", 4096)]
    reference = None
    for index, (route, reads) in enumerate(order + order[::-1], 1):
        meta = run(base, series, index, route, reads)
        current = [meta[k] for k in ("inputs", "client", "rust", "c", "revision", "command", "start")]
        if reference is not None and current != reference:
            raise RuntimeError("unequal inputs")
        reference = current


if __name__ == "__main__":
    main()
