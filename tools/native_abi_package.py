"""Compile the packaged probes, then load them from .hmod files with the game's own loader.

Run from the repository: python tools/native_abi_package.py [--release] [--wasm] [--game-target TRIPLE] [--keep FOLDER]"""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FAST = ["--config", "profile.dev.package.horizon-mod-api-gen.opt-level=0"]


def cargo(*args: str, **options) -> subprocess.CompletedProcess:
    options.setdefault("check", True)
    return subprocess.run([os.environ.get("CARGO", "cargo"), *FAST, *args],
                          cwd=ROOT, **options)


def events(*args: str) -> list[dict]:
    """Cargo's exact artifact names and build-script identity, including on Windows."""
    built = cargo(*args, "--message-format=json-render-diagnostics",
                  stdout=subprocess.PIPE, encoding="utf-8", check=False)
    rows = [json.loads(line) for line in built.stdout.splitlines()]
    for row in rows:
        if row["reason"] == "compiler-message" and row["message"].get("rendered"):
            print(row["message"]["rendered"], end="", file=sys.stderr)
    built.check_returncode()
    return rows


SEVERAL = ["several_a", "several_b", "several_c"]
SIDED = ["sided_server", "sided_both"]
PROBES = ["package_probe", *SEVERAL, *SIDED]
SIDED_TEST = "native_c::package::sided_tests::server_and_both_packages_behave_as_expected"
HOST_TEST = ("test", "--locked", "-p", "horizon-mod-host", "--no-default-features", "--lib")
DEFAULT_HOST = (*HOST_TEST, "--features", "generated-native")
PINNED_HOST = (*HOST_TEST, "--features", "generated-native,system-allocator")


def probes(profile: list[str]) -> dict[str, Path]:
    rows = events("build", "--locked", "-p", "horizon-mod-native-bridge", "--features", "guest",
                  *(arg for name in PROBES for arg in ("--example", name)), *profile)
    libraries = {}
    for message in rows:
        if message["reason"] == "compiler-artifact" and message["target"]["name"] in PROBES:
            libraries[message["target"]["name"]] = Path(next(
                name for name in message["filenames"] if name.endswith((".dll", ".so", ".dylib"))))
    if missing := set(PROBES) - libraries.keys():
        raise SystemExit(f"cargo named no library for {', '.join(sorted(missing))}")
    return libraries


def pinned_sdk(rows: list[dict]) -> tuple[list[dict], str, Path]:
    """Only the matching host graph may provide an exact-Rust test control."""
    artifacts = [row for row in rows if row["reason"] == "compiler-artifact"]
    host, = [row for row in artifacts if row["target"]["name"] == "horizon_mod_host"
             and row["profile"]["test"] and row.get("executable")]
    clients = [row for row in artifacts if row["target"]["name"] == "horizon_client"]
    if ("system-allocator" not in host["features"] or not clients
            or any("system-allocator" not in row["features"] for row in clients)):
        raise ValueError("the exact Rust control requires a system-allocator host and client")
    api, = [name for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    return artifacts, api, Path(host["executable"])


def pinned(rows: list[dict], output: Path) -> Path:
    """Build the exact-SDK Rust control against the matching host test graph.

    It exports the real pinned native loader descriptor, not a C guest or a mocked SDK.
    It must be rebuilt with the host, not shipped between incompatible Rust builds.
    """
    artifacts, api, executable = pinned_sdk(rows)
    identity_env = dict(pair for row in rows if row["reason"] == "build-script-executed"
                        for pair in row.get("env", []))
    identity = (f"{identity_env['HORIZON_GAME_BUILD_ID']} sided_fixture 1.0.0 "
                f"{identity_env['HORIZON_RUSTC_VERSION']}")
    dirs = sorted({str(Path(name).parent) for row in artifacts
                   for name in row["filenames"] if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    # The handle is loaded by explicit descriptor symbols; it is never linked
    # as a Rust crate. Keep that Rust entry point and exact SDK but avoid exporting
    # all its unrelated symbols (especially the Windows PE export limit).
    args = ["--edition=2024", "--crate-type=cdylib", "-Cprefer-dynamic=no",
            "--extern", f"mod_api={api}",
            *(f"-Ldependency={directory}" for directory in dirs),
            str(ROOT / "tools/native_abi_package/sided_pinned.rs"), "-o", str(output)]
    # The real game's graph has enough artifact directories to exceed the Windows
    # command-line length limit. rustc accepts one argument per response-file line.
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    rustc = os.environ.get("RUSTC", "rustc")
    version = subprocess.check_output([rustc, "-vV"], cwd=ROOT, text=True)
    release = next(s.removeprefix("release: ") for s in version.splitlines() if s.startswith("release: "))
    if release != identity_env["HORIZON_RUSTC_VERSION"]:
        raise ValueError("the Rust compiler does not match the host test SDK")
    subprocess.run([rustc, "@" + str(response)], cwd=ROOT, check=True,
                   env={**os.environ, "HORIZON_SIDED_IDENTITY": identity})
    if output.suffix == ".dll":
        # The pinned loader's restricted DLL search is not Cargo's ordinary PATH.
        # Match the frame benchmark's exact SDK runtime handling if rustc imports std.
        libdir = Path(subprocess.check_output([rustc, "--print", "target-libdir"], text=True).strip())
        image = output.read_bytes()
        for runtime in libdir.glob("std-*.dll"):
            if runtime.name.encode() in image:
                shutil.copyfile(runtime, output.parent / runtime.name)
    return executable


def in_game(game: list[str]) -> list[str]:
    """The tests of the default host, compiled with the options `game` as well."""
    return [DEFAULT_HOST[0], *game, *DEFAULT_HOST[1:]]


def run_package_tests(libraries: dict[str, Path], game: list[str] | None = None) -> None:
    env = {**os.environ, "HORIZON_ABI_PROBE": str(libraries["package_probe"]),
           "HORIZON_ABI_SEVERAL": os.pathsep.join(str(libraries[n]) for n in SEVERAL),
           "HORIZON_ABI_SIDED": os.pathsep.join(str(libraries[n]) for n in SIDED)}
    # Never inherit an old pinned path or child-process selector. The default
    # allocator independently exercises every packaged behavior assertion.
    for key in ("HORIZON_ABI_SIDED_PINNED", "HORIZON_ABI_SIDED_CHILD", "HORIZON_ABI_SIDED_TRACE"):
        env.pop(key, None)
    cargo(*in_game(game or []), "native_c::package", "--", "--include-ignored", "--skip", MIXED, env=env)
    if game:
        return  # the Rust control below has to come from the same toolchain as the game

    # The untimed Rust control is an ordinary Rust library, not the stable ABI.
    # Build it from the exact artifact graph of a matching system-allocator host.
    rows = events(*PINNED_HOST, "--no-run")
    with tempfile.TemporaryDirectory(prefix="horizon-pinned-sided-") as directory:
        control = Path(directory) / ("sided_pinned" + libraries[SIDED[0]].suffix)
        pinned(rows, control)
        # Run only the sided differential in this second configuration. Cargo
        # preserves the platform-specific test library search environment.
        cargo(*PINNED_HOST, SIDED_TEST, "--", "--ignored", "--exact",
              env={**env, "HORIZON_ABI_SIDED_PINNED": str(control)})


MIXED = "native_c::package::mixed_tests::"
BRIDGE = ROOT / "crates/horizon-mod-native-bridge"
SHARED = BRIDGE / "examples/shared"
WASM = BRIDGE / "tests/several-wasm"


def tool(*args: str | Path, cwd: Path = ROOT) -> None:
    """Runs this checkout's `cargo horizon-mod`."""
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    subprocess.run([target / "debug/cargo-horizon-mod", "horizon-mod", *args], cwd=cwd, check=True)


def keep(folder: Path, libraries: dict[str, Path]) -> dict[str, str]:
    """Packs the several_* mods and compiles the WebAssembly one into `folder`, as their authors would, beside the
    library every WebAssembly mod shares."""
    cargo("build", "--locked", "-p", "cargo-horizon-mod")
    folder.mkdir(parents=True, exist_ok=True)
    target = {".dll": "x86_64-pc-windows-msvc", ".so": "x86_64-unknown-linux-gnu"}.get(libraries[SEVERAL[0]].suffix)
    if target is None:
        target = ("aarch64" if platform.machine() == "arm64" else "x86_64") + "-apple-darwin"
    for name in SEVERAL:
        tool("pack-abi", "--manifest", SHARED / f"{name}.toml", f"{target}={libraries[name].resolve()}", cwd=folder)
        shutil.copy2(folder / f"target/horizon-mod/{name}.hmod", folder)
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
    libraries = probes(["--release"] if options.release else [])
    print("libraries:", *libraries.values(), flush=True)
    if options.keep:
        keep(options.keep.resolve(), libraries)
        raise SystemExit
    game = ["--target", options.game_target] if options.game_target else []
    run_package_tests(libraries, game)
    if options.wasm:
        with tempfile.TemporaryDirectory() as folder:
            # The game's list of mods is the process's, so this test has one of its own.
            cargo(*in_game(game), MIXED, "--", "--ignored", env={
                **os.environ, "HORIZON_ABI_SEVERAL": os.pathsep.join(str(libraries[n]) for n in SEVERAL),
                **keep(Path(folder), libraries)})
