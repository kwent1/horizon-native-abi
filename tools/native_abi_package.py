"""Compile the packaged probes, then load them from .hmod files with the game's own loader.

Run from the repository: python tools/native_abi_package.py [--release] [--wasm] [--game-target TRIPLE] [--keep FOLDER]"""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FAST = ["--config", "profile.dev.package.horizon-mod-api-gen.opt-level=0"]


def cargo(*args: str, **options) -> subprocess.CompletedProcess:
    return subprocess.run([os.environ.get("CARGO", "cargo"), *FAST, *args],
                          cwd=ROOT, check=True, **options)


PROBES = ["package_probe", "several_a", "several_b", "several_c"]


def probes(profile: list[str]) -> list[Path]:
    built = cargo("build", "--locked", "-p", "horizon-mod-native-bridge", "--features", "guest",
                  *(arg for name in PROBES for arg in ("--example", name)), "--message-format=json-render-diagnostics",
                  *profile, stdout=subprocess.PIPE, text=True)
    libraries = {}
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and message["target"]["name"] in PROBES:
            libraries[message["target"]["name"]] = Path(next(
                name for name in message["filenames"] if name.endswith((".dll", ".so", ".dylib"))))
    if missing := set(PROBES) - libraries.keys():
        raise SystemExit(f"cargo named no library for {', '.join(sorted(missing))}")
    return [libraries[name] for name in PROBES]


MIXED = "native_c::package::mixed_tests::"
BRIDGE = ROOT / "crates/horizon-mod-native-bridge"
SHARED = BRIDGE / "examples/shared"
WASM = BRIDGE / "tests/several-wasm"


def load(tests: list[str], game: list[str], **variables: str) -> None:
    cargo("test", *game, "--locked", "-p", "horizon-mod-host", "--no-default-features",
          "--features", "generated-native", "--lib", "--", "--ignored", *tests,
          env={**os.environ, **variables})


def tool(*args: str | Path, cwd: Path = ROOT) -> None:
    """Runs this checkout's `cargo horizon-mod`."""
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    subprocess.run([target / "debug/cargo-horizon-mod", "horizon-mod", *args], cwd=cwd, check=True)


def keep(folder: Path, library: Path) -> dict[str, str]:
    """Packs several_b and compiles the WebAssembly mod into `folder`, as their authors would, beside the library
    every WebAssembly mod shares."""
    cargo("build", "--locked", "-p", "cargo-horizon-mod")
    folder.mkdir(parents=True, exist_ok=True)
    target = {".dll": "x86_64-pc-windows-msvc", ".so": "x86_64-unknown-linux-gnu"}.get(library.suffix)
    if target is None:
        target = ("aarch64" if platform.machine() == "arm64" else "x86_64") + "-apple-darwin"
    tool("pack-abi", "--manifest", SHARED / "several_b.toml", f"{target}={library.resolve()}", cwd=folder)
    shutil.copy2(folder / "target/horizon-mod/several_b.hmod", folder)
    standard = folder / "horizon-wasm-std.wasm"
    tool("wasm-std", standard)
    shutil.copy2(SHARED / "several.rs", WASM / "src")
    # The build writes the module's hash into the manifest, which isn't to be committed.
    manifest = (WASM / "horizon-mod.toml").read_bytes()
    try:
        tool("build", "--wasm", cwd=WASM)
    finally:
        (WASM / "horizon-mod.toml").write_bytes(manifest)
    mod = Path(shutil.copy2(WASM / "target/horizon-mod/several_wasm.hmod", folder))
    return {"HORIZON_ABI_WASM": str(mod), "HORIZON_WASM_STD": str(standard)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="compile the probe optimized")
    parser.add_argument("--wasm", action="store_true",
                        help="also run them beside a WebAssembly mod, a built-in one and one linked with the game")
    parser.add_argument("--game-target", metavar="TRIPLE",
                        help="compile the game's loader for this target, such as x86_64-pc-windows-gnu, and the mods "
                             "for this computer's own")
    parser.add_argument("--keep", type=Path, metavar="FOLDER",
                        help="only make mods for tools/native_abi_routes.py in FOLDER")
    options = parser.parse_args()
    single, *several = probes(["--release"] if options.release else [])
    print("libraries:", single, *several, flush=True)
    if options.keep:
        keep(options.keep.resolve(), several[1])
        raise SystemExit
    libraries = {"HORIZON_ABI_PROBE": str(single), "HORIZON_ABI_SEVERAL": os.pathsep.join(map(str, several))}
    game = ["--target", options.game_target] if options.game_target else []
    load(["native_c::package::", "--skip", MIXED], game, **libraries)
    if options.wasm:
        with tempfile.TemporaryDirectory() as folder:
            # The game's list of mods is the process's, so this test has one of its own.
            load([MIXED], game, **libraries, **keep(Path(folder), several[1]))
