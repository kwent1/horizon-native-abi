"""Compile the packaged probes, then load them from .hmod files with the game's own loader.

Run from the repository: python tools/native_abi_package.py [--release]"""
import argparse
import json
import os
from pathlib import Path
import subprocess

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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="compile the probe optimized")
    single, *several = probes(["--release"] if parser.parse_args().release else [])
    print("libraries:", single, *several, flush=True)
    cargo("test", "--locked", "-p", "horizon-mod-host", "--no-default-features",
          "--features", "generated-native", "--lib", "native_c::package", "--", "--ignored",
          env={**os.environ, "HORIZON_ABI_PROBE": str(single),
               "HORIZON_ABI_SEVERAL": os.pathsep.join(map(str, several))})
