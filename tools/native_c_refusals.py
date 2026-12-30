"""Run each native fixture in its own Horizon process. Build only the two malformed DLLs."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("package", type=Path)
    parser.add_argument("resources", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("--build", required=True)
    args = parser.parse_args()
    args.scratch.mkdir(parents=True)
    cases = {
        "target": ("binary target", {"target": "aarch64-pc-windows-msvc"}),
        "hash": ("SHA-256 mismatch", {"sha256": "0" * 64}),
        "core": ("core fingerprint", {"core": 0}),
        "major": ("unsupported ABI version", {"major": 2}),
        "hook": ("Hooks::client_setup", {"hook": {"id": 0, "signature": 0}}),
        "call": ("ClientHost::hud_mode", {}),
        "machine": ("expected AMD64 DLL", {}),
        "manifest": ("descriptor/record mismatch", {}),
        "mixin": ("API-only", {}),
        "absent": ("missing horizon_native_c_v1", {}),
        "short": ("descriptor size", {}),
    }
    for name, (reason, changes) in cases.items():
        folder = args.scratch / name
        shutil.copytree(args.package, folder)
        path = folder / "native-c.json"
        record = json.loads(path.read_text())
        record.update(changes)
        dll = folder / "mod.dll"
        if name == "call":
            record["call"]["signature"] ^= 1
        if name == "machine":
            data = bytearray(dll.read_bytes())
            machine = int.from_bytes(data[60:64], "little") + 4
            data[machine:machine + 2] = (0xAA64).to_bytes(2, "little")
            dll.write_bytes(data)
        if name in ("manifest", "mixin"):
            with (folder / "horizon-mod.toml").open("a", encoding="utf-8") as stream:
                stream.write("\n# altered manifest\n")
                if name == "mixin":
                    stream.write("[native]\ngame='26.4.1'\nhorizon='" + "a" * 40 +
                                 "'\nmixins='" + "b" * 40 + "'\n[[native.mixin]]\nid='patch'\n"
                                 "target='game::tick'\nkind='HEAD'\nhelper='src/patch.rs'\n")
        if name in ("absent", "short"):
            symbol = "horizon_native_c_v1" if name == "short" else "different_entry"
            src = folder / "fixture.rs"
            src.write_text('#[unsafe(no_mangle)]\npub extern "C" fn ' + symbol +
                           '(_: *mut u8, _: u32) -> i32 { 0 }\n')
            subprocess.run(["rustc", "--edition=2024", "--crate-type=cdylib", "-O",
                            str(src), "-o", str(dll)], check=True)
        if name in ("absent", "short", "machine"):
            record["sha256"] = hashlib.sha256(dll.read_bytes()).hexdigest()
        path.write_text(json.dumps(record))
        subprocess.run([sys.executable, "-S", str(Path(__file__).with_name("native_c_probe.py")),
                        args.exe, folder, args.resources, args.scratch / f"run-{name}",
                        "--build", args.build, "--refusal", reason], check=True)


if __name__ == "__main__":
    main()
