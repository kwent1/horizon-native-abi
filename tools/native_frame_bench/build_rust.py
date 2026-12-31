"""Build only the trusted, matching Rust comparison library against the actual game graph."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def main():
    root = Path(sys.argv[1]).resolve()
    revision = (root / "frame-exe/revision.txt").read_text().strip()
    version = subprocess.check_output(["rustc", "-vV"], text=True)
    release = next(s.split()[1] for s in version.splitlines() if s.startswith("release:"))
    identity = f"{revision} fixture 1.0.0 {release}"
    rows = [json.loads(line) for line in (root / "logs/frame-events.jsonl").read_bytes().splitlines()
            if line.endswith(b"}")]
    artifacts = [e for e in rows if e["reason"] == "compiler-artifact"]
    api, = [name for e in artifacts if e["target"]["name"] == "mod_api"
            for name in e["filenames"] if name.endswith(".rlib")]
    dirs = sorted({str(Path(name).parent) for e in artifacts
                   for name in e["filenames"] if name.endswith((".rlib", ".dll"))})
    abi_fixture = "--abi-workload" in sys.argv[2:]
    if abi_fixture and "--release" not in sys.argv[2:]:
        raise ValueError("ABI comparator requires the release build")
    out = root / "frame-rust"
    out.mkdir(exist_ok=not abi_fixture)
    dll = out / "fixture.dll"
    src = Path(__file__).resolve().with_name("abi_pinned.rs" if abi_fixture else "dylib.rs")
    lto = "thin" if "--release" in sys.argv[2:] else "off"
    args = ["--edition=2024", "--crate-type=dylib",
            "-C", "opt-level=3", "-C", f"lto={lto}", "-C", "codegen-units=1", "--extern", "mod_api=" + api]
    if lto == "thin":
        args.append("-Zdylib-lto")
    else:
        args.extend(["-C", "prefer-dynamic"])
    args.extend("-Ldependency=" + d for d in dirs)
    args.extend([str(src), "-o", str(dll)])
    response = root / "frame-rust.rsp"
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    print(identity, api)
    subprocess.run(["rustc", "@" + str(response)], env=dict(os.environ, FRAME_IDENTITY=identity), check=True)
    lib = Path(subprocess.check_output(["rustc", "--print", "target-libdir"], text=True).strip())
    image = dll.read_bytes()
    std = [p for p in lib.glob("std-*.dll") if p.name.encode() in image]
    if lto == "off" and len(std) != 1:
        raise RuntimeError("expected one pinned Rust standard library")
    for runtime in std:
        shutil.copyfile(runtime, out / runtime.name)
    record = dict(file=dll.name, mod="fixture", sha256=hashlib.sha256(image).hexdigest(), identity=identity)
    print(record)
    (out / "native-mods.json").write_text(json.dumps(dict(libraries=[record])), encoding="utf-8")
    folder = out / "horizon-native-mods/fixture"
    (folder / "src").mkdir(parents=True, exist_ok=True)
    (folder / "horizon-mod.toml").write_text(
        "id='fixture'\nname='Frame probe'\nversion='1.0.0'\napi='0.2'\nside='client'\n"
        f"capabilities=['registries']\n[native]\ngame='26.4.1'\nhorizon='{revision}'\nmixins='4b21053b491513f3991272cca1898e39889de06c'\n",
        encoding="utf-8")
    (folder / "Cargo.toml").write_text(
        "[package]\nname='fixture'\nversion='1.0.0'\nedition='2024'\npublish=false\n", encoding="utf-8")
    shutil.copyfile(src, folder / "src/lib.rs")
    if abi_fixture:
        workload = src.with_name("abi_workload.rs")
        shutil.copyfile(workload, folder / "src/abi_workload.rs")
        build = dict(mode="abi-full-game", revision=revision, release=release, lto=lto,
                     binary=record["sha256"], workload=hashlib.sha256(workload.read_bytes()).hexdigest(),
                     source=hashlib.sha256(src.read_bytes()).hexdigest())
        (out / "fixture-build.json").write_text(json.dumps(build, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
