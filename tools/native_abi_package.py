"""Compile the packaged probes, then load them from .hmod files with the game's own loader.

Run from the repository: python tools/native_abi_package.py [--release]"""
import argparse
import json
import os
import shutil
from pathlib import Path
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


def pinned(rows: list[dict], output: Path) -> Path:
    """Build the exact-SDK Rust dylib against the host test's Cargo dependency graph.

    It exports the real pinned native loader descriptor, not a C guest or a mocked SDK.
    It must be rebuilt with the host, not shipped between incompatible Rust builds.
    """
    artifacts = [row for row in rows if row["reason"] == "compiler-artifact"]
    api, = [name for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    executable, = [Path(row["executable"]) for row in artifacts
                   if row["target"]["name"] == "horizon_mod_host"
                   and row["profile"]["test"] and row.get("executable")]
    identity_env = dict(pair for row in rows if row["reason"] == "build-script-executed"
                        for pair in row.get("env", []))
    identity = (f"{identity_env['HORIZON_GAME_BUILD_ID']} sided_fixture 1.0.0 "
                f"{identity_env['HORIZON_RUSTC_VERSION']}")
    dirs = sorted({str(Path(name).parent) for row in artifacts
                   for name in row["filenames"] if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    args = ["--edition=2024", "--crate-type=dylib", "-Cprefer-dynamic=no",
            "--extern", f"mod_api={api}",
            *(f"-Ldependency={directory}" for directory in dirs),
            str(ROOT / "tools/native_abi_package/sided_pinned.rs"), "-o", str(output)]
    # The real game's graph has enough artifact directories to exceed the Windows
    # command-line length limit. rustc accepts one argument per response-file line.
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    rustc = os.environ.get("RUSTC", "rustc")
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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="compile the probe optimized")
    libraries = probes(["--release"] if parser.parse_args().release else [])
    print("libraries:", *libraries.values(), flush=True)
    # First obtain the exact test executable and mod_api .rlib it used, so the ordinary
    # Rust comparator follows the same loader identity checks as a real pinned mod.
    rows = events("test", "--no-run", "--locked", "-p", "horizon-mod-host", "--no-default-features",
                  "--features", "generated-native", "--lib")
    with tempfile.TemporaryDirectory(prefix="horizon-pinned-sided-") as directory:
        control = Path(directory) / ("sided_pinned" + libraries[SIDED[0]].suffix)
        pinned(rows, control)
        # Let Cargo run the already-built test binary, so its platform-specific
        # library search environment remains identical to the existing loader CI.
        cargo("test", "--locked", "-p", "horizon-mod-host", "--no-default-features",
              "--features", "generated-native", "--lib", "native_c::package", "--", "--ignored",
              env={**os.environ, "HORIZON_ABI_PROBE": str(libraries["package_probe"]),
                   "HORIZON_ABI_SEVERAL": os.pathsep.join(str(libraries[n]) for n in SEVERAL),
                   "HORIZON_ABI_SIDED": os.pathsep.join(str(libraries[n]) for n in SIDED),
                   "HORIZON_ABI_SIDED_PINNED": str(control)})
