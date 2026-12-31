"""A disposable process speaking the game's documented local control protocol.

The controller samples this process's real RSS. Its frame/tick replies are synthetic;
nothing in this fixture claims to render Minecraft or load a real ABI library.
"""
import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import time
import tomllib
import zipfile

parser = argparse.ArgumentParser()
parser.add_argument("--fixture-mode", default="ok")
parser.add_argument("--game-dir", type=Path, required=True)
parser.add_argument("--resources", type=Path, required=True)
parser.add_argument("--control-socket", type=Path, required=True)
parser.add_argument("--dev-mod", type=Path, action="append", default=[])
parser.add_argument("--offscreen", action="store_true")
parser.add_argument("--no-pause", action="store_true")
args, rest = parser.parse_known_args()
mode = args.fixture_mode

assert Path.cwd() == args.game_dir and args.offscreen and args.no_pause
assert os.environ["HORIZON_NO_AUDIO"] == "1"
assert os.environ["HORIZON_LAUNCHER_NO_SELF_UPDATE"] == "1"
assert "HORIZON_TEST_PARENT_PRIVATE" not in os.environ
assert all(Path(os.environ[key]).is_relative_to(args.control_socket.parent)
           for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                       "HOME", "APPDATA", "USERPROFILE", "TEMP", "CARGO_HOME"))
paths = [Path(p) for p in os.environ["HORIZON_EXPERIMENTAL_NATIVE_C"].split(os.pathsep) if p]
mods = []
for path in paths + args.dev_mod:
    assert path.is_relative_to(args.control_socket.parent / "inputs")
    with zipfile.ZipFile(path) as archive:
        data = tomllib.loads(archive.read("horizon-mod.toml").decode())
    mods.append({"id": data["id"], "version": data["version"], "enabled": mode != "disabled",
                 "refused": False, "code": "abi" in data or "wasm" in data})
    if "abi" in data and mode != "no_marker":
        print(f"generated-native id={data['id']} package={path} sha256=fixture entry_us=1", flush=True)

# Allocate and touch separate pages; the parent reads actual OS working set,
# not a reported mock counter. Retain the allocations throughout the session.
held = []
resets = 0
start = reset = time.monotonic()
token = secrets.token_hex(16)
if mode == "startup_hang":
    time.sleep(60)
with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    endpoint = {"transport": "tcp", "port": listener.getsockname()[1], "token": token}
    args.control_socket.write_text(json.dumps([] if mode == "bad_endpoint" else endpoint), encoding="utf-8")
    while True:
        conn, _ = listener.accept()
        with conn, conn.makefile("rwb") as stream:
            def reply(data):
                stream.write(json.dumps(data).encode() + b"\n")
                stream.flush()

            auth = stream.readline().decode().strip()
            reply({"ok": auth == "auth " + token})
            command = stream.readline().decode().strip()
            if command == "status":
                elapsed = time.monotonic() - start
                reply({"player": {"position": [1, 2, 3]}, "renderer": {"gpu_reserved_bytes": 4 * 2**20},
                       "terrain_loading": False, "ticks": 0 if mode == "stalled" else 5 + int(elapsed * 20),
                       "frames": "invalid" if mode == "bad_status" else 5 + int(elapsed * 100)})
            elif command == "observe --fields mods":
                reply({"data": [] if mode == "bad_inventory" else {"mods": mods}})
            elif command == "stats reset":
                resets += 1
                if resets == 3:
                    if mode == "crash":
                        crash = Path(os.environ["HORIZON_HOME"]) / "crash-reports"
                        crash.mkdir()
                        (crash / "local.txt").write_text("fixture crash: private path")
                        print(f"Horizon: crash report saved to {crash / 'local.txt'}", flush=True)
                        raise SystemExit(7)
                    if mode == "early":
                        raise SystemExit(0)
                    if mode == "hang":
                        # The controller must time out and reap a live child.
                        time.sleep(60)
                    if mode == "stop":
                        print(f"native module {mods[0]['id']} stopped: local diagnostics", flush=True)
                    if mode == "tamper":
                        with paths[0].open("ab") as changed:
                            changed.write(b"changed")
                # The startup reset is not part of an observed sample.
                if resets > 1:
                    block = bytearray(4 * 2**20)
                    for i in range(0, len(block), 4096):
                        block[i] = 1
                    held.append(block)
                now = time.monotonic()
                frames = max(1, int((now - reset) * 100))
                reset = now
                data = ({"frames": 0} if mode == "bad_stats" and resets > 1 else
                        {"frames": frames, "seconds": frames / 100, "avg_fps": 100,
                         "p50_ms": 9, "p95_ms": 11, "p99_ms": 12})
                if mode == "trickle" and resets == 3:
                    # Every byte arrives within the socket's inactivity timeout,
                    # but finishing the response exceeds the command deadline.
                    try:
                        for byte in json.dumps(data).encode() + b"\n":
                            stream.write(bytes([byte]))
                            stream.flush()
                            time.sleep(.05)
                    except OSError:
                        time.sleep(60)  # Remain a stuck child until reaped.
                else:
                    reply(data)
            elif command == "quit":
                reply({"ok": True})
                if mode == "shutdown_hang":
                    time.sleep(60)
                raise SystemExit(0)
            else:
                reply({"error": "unexpected fixture command"})
