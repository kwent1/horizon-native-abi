"""Build the trusted Rust control using exactly the comparison executable's Cargo dependencies."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def build(events: Path, output: Path) -> None:
    rows = [json.loads(line) for line in events.read_bytes().splitlines() if line.endswith(b"}")]
    artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
    api, = [name for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    dirs = sorted({str(Path(name).parent) for row in artifacts
                   for name in row["filenames"] if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    src = Path(__file__).resolve().parents[2] / "crates/horizon-mod-native-bridge/examples/pinned_probe.rs"
    output.parent.mkdir(exist_ok=True, parents=True)
    args = ["--edition=2024", "--crate-type=dylib", "-Copt-level=3", "-Clto=thin",
            "-Ccodegen-units=1", "-Zdylib-lto", "--extern", "mod_api=" + api]
    args.extend("-Ldependency=" + directory for directory in dirs)
    args.extend([str(src), "-o", str(output)])
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    subprocess.run(["rustc", "@" + str(response)], check=True,
                   env=dict(os.environ, RUSTC_BOOTSTRAP="1"))
    print(Path(api).name, hashlib.sha256(output.read_bytes()).hexdigest())


if __name__ == "__main__":
    build(Path(sys.argv[1]), Path(sys.argv[2]).resolve())
