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
    out = root / "frame-rust"
    out.mkdir(exist_ok=True)
    dll = out / "fixture.dll"
    src = Path(__file__).resolve().with_name("dylib.rs")
    args = ["--edition=2024", "--crate-type=dylib", "-C", "prefer-dynamic",
            "-C", "opt-level=3", "-C", "lto=off", "-C", "codegen-units=1", "--extern", "mod_api=" + api]
    args.extend("-Ldependency=" + d for d in dirs)
    args.extend([str(src), "-o", str(dll)])
    response = root / "frame-rust.rsp"
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    print(identity, api)
    subprocess.run(["rustc", "@" + str(response)], env=dict(os.environ, FRAME_IDENTITY=identity), check=True)
    lib = Path(subprocess.check_output(["rustc", "--print", "target-libdir"], text=True).strip())
    image = dll.read_bytes()
    std, = [p for p in lib.glob("std-*.dll") if p.name.encode() in image]
    shutil.copyfile(std, out / std.name)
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


if __name__ == "__main__":
    main()
