"""Generate a Cargo wrapper for an existing Horizon mod or stage its trusted x64 DLL.

A manifest with an [abi] table makes a library for a .hmod (docs/native-abi-package.md), which
`cargo horizon-mod pack-abi` packs. `stage` makes the older local test folder instead."""
import argparse
import hashlib
import json
from pathlib import Path
import tomllib

BRIDGE = Path(__file__).resolve().parents[1] / "crates/horizon-mod-native-bridge"
TARGET = "x86_64-pc-windows-msvc"


def manifest_bytes(path: Path) -> bytes:
    data = path.read_bytes()
    manifest = tomllib.loads(data.decode("utf-8"))
    # A .hmod's manifest is an ordinary one, so it has the marker every API 0.2 manifest needs.
    # It asks for the clipboard in its [abi] table.
    packaged = "abi" in manifest
    allowed = [["registries"]] if packaged else [[], ["clipboard"]]
    sides = ("client", "server", "both", "both_optional") if packaged else ("client",)
    if (manifest.get("side") not in sides or manifest.get("capabilities") not in allowed
            or any(field in manifest for field in ("native", "wasm", "internals", "jar"))
            or manifest.get("builtin")):
        choices = " or ".join(json.dumps(choice) for choice in allowed)
        side_choices = ", ".join(sides)
        raise ValueError(f"expected an API-only manifest (side: {side_choices}) with capabilities = {choices}")
    return data


def wrap(mod: Path, manifest: Path, output: Path) -> None:
    """The mod must expose its usual public hooks() from a Rust library target."""
    package = tomllib.loads((mod / "Cargo.toml").read_text(encoding="utf-8"))["package"]["name"]
    data = manifest_bytes(manifest)
    output.mkdir(parents=True, exist_ok=False)
    (output / "native-c.toml").write_bytes(data)
    (output / "Cargo.toml").write_text(f"""[package]
name = "horizon-native-entry"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[lib]
path = "entry.rs"
crate-type = ["cdylib"]

[dependencies]
guest = {{ package = {json.dumps(package)}, path = {json.dumps(mod.resolve().as_posix())} }}
horizon-mod-native-bridge = {{ path = {json.dumps(BRIDGE.as_posix())}, features = ["guest"] }}

[profile.release]
lto = "thin"
codegen-units = 1
""", encoding="utf-8")
    (output / "entry.rs").write_text(
        'horizon_mod_native_bridge::export!(guest::hooks, include_bytes!("native-c.toml"));\n',
        encoding="utf-8")


def stage(dll: Path, manifest: Path, output: Path) -> None:
    """Keep the manifest byte-for-byte identical to the input embedded in the DLL."""
    data = manifest_bytes(manifest)
    if "abi" in tomllib.loads(data.decode("utf-8")):
        raise ValueError("a manifest with [abi] goes into a .hmod: use cargo horizon-mod pack-abi")
    image = dll.read_bytes()
    offset = int.from_bytes(image[60:64], "little")
    if (image[:2] != b"MZ" or image[offset:offset + 6] != b"PE\0\0\x64\x86"
            or not int.from_bytes(image[offset + 22:offset + 24], "little") & 0x2000
            or image[offset + 24:offset + 26] != b"\x0b\x02"):
        raise ValueError("expected a Windows AMD64 PE32+ DLL")
    record = dict(version=1, target=TARGET, sha256=hashlib.sha256(image).hexdigest())
    output.mkdir(parents=True, exist_ok=False)
    (output / "native-c.toml").write_bytes(data)
    (output / "mod.dll").write_bytes(image)
    (output / "native-bridge.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["wrap", "stage"])
    parser.add_argument("source", type=Path, help="mod crate directory for wrap, DLL file for stage")
    parser.add_argument("manifest", type=Path, help="experimental native-c.toml")
    parser.add_argument("output", type=Path, help="new output directory")
    args = parser.parse_args()
    (wrap if args.action == "wrap" else stage)(args.source, args.manifest, args.output)
