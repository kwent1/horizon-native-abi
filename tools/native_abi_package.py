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


def run_package_tests(libraries: dict[str, Path]) -> None:
    env = {**os.environ, "HORIZON_ABI_PROBE": str(libraries["package_probe"]),
           "HORIZON_ABI_SEVERAL": os.pathsep.join(str(libraries[n]) for n in SEVERAL),
           "HORIZON_ABI_SIDED": os.pathsep.join(str(libraries[n]) for n in SIDED)}
    # Never inherit an old pinned path or child-process selector. The default
    # allocator independently exercises every packaged behavior assertion.
    for key in ("HORIZON_ABI_SIDED_PINNED", "HORIZON_ABI_SIDED_CHILD", "HORIZON_ABI_SIDED_TRACE"):
        env.pop(key, None)
    cargo(*DEFAULT_HOST, "native_c::package", "--", "--include-ignored", env=env)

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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="compile the probe optimized")
    libraries = probes(["--release"] if parser.parse_args().release else [])
    print("libraries:", *libraries.values(), flush=True)
    run_package_tests(libraries)
