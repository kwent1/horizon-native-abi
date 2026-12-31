"""Build the trusted Rust control using exactly the comparison executable's Cargo dependencies."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def build(events: Path, output: Path, shape_fixtures: bool = False,
          rustc_args: tuple[str, ...] = ()) -> None:
    rows = [json.loads(line) for line in events.read_bytes().splitlines() if line.endswith(b"}")]
    artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
    api, = [name for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    dirs = sorted({str(Path(name).parent) for row in artifacts
                   for name in row["filenames"] if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    example = "pinned_shape_probe.rs" if shape_fixtures else "pinned_probe.rs"
    src = Path(__file__).resolve().parents[2] / "crates/horizon-mod-native-bridge/examples" / example
    output.parent.mkdir(exist_ok=True, parents=True)
    args = ["--edition=2024"]
    if shape_fixtures:
        # Only fixture_hooks is looked up by name, with its exact Rust ABI.
        # A Rust dylib exports transitive SDK symbols too, overflowing MSVC's
        # 65535-member import-library limit. A cdylib limits the exports while
        # retaining the same host rlib and unoptimized Rust calls.
        args.extend(["--crate-type=cdylib", "-Copt-level=0", "-Cdebuginfo=0"])
    else:
        args.extend(["--crate-type=dylib", "-Copt-level=3", "-Clto=thin", "-Ccodegen-units=1", "-Zdylib-lto"])
    args.extend(["--extern", "mod_api=" + api])
    if rustc_args:
        # Flags of a nightly toolchain. Its Cargo keeps the API's metadata beside the rlib, not in it.
        args.extend("--extern=mod_api=" + name for row in artifacts if row["target"]["name"] == "mod_api"
                    for name in row["filenames"] if name.endswith(".rmeta"))
        args.extend(rustc_args)
    args.extend("-Ldependency=" + directory for directory in dirs)
    args.extend([str(src), "-o", str(output)])
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    subprocess.run(["rustc", "@" + str(response)], check=True,
                   env=os.environ if shape_fixtures else dict(os.environ, RUSTC_BOOTSTRAP="1"))
    print(Path(api).name, hashlib.sha256(output.read_bytes()).hexdigest())


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("events", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--shape-fixtures", action="store_true")
    parser.add_argument("--rustc-arg", action="append", default=[],
                        help="another flag for the compiler, as the memory checkers need")
    args = parser.parse_args()
    build(args.events, args.output.resolve(), args.shape_fixtures, tuple(args.rustc_arg))
