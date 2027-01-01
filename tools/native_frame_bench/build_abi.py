"""Build and stage the exact release ABI guest for the four-route Windows study."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from native_bridge import TARGET, stage  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
PACKAGE = "abi-frame-package"
GUEST = "crates/horizon-mod-native-bridge/examples/generated_frame_probe.rs"
MANIFEST = "crates/horizon-mod-native-bridge/examples/shared/frame-manifest.toml"
WORKLOAD = "tools/native_frame_bench/abi_workload.rs"
MODE = "abi-full-game"


def digest(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def sources(repo):
    return {name: digest(repo / path) for name, path in (
        ("guest", GUEST), ("manifest", MANIFEST), ("workload", WORKLOAD),
    )}


def build(base, *, repo=REPO):
    def output(*args):
        return subprocess.check_output(args, cwd=repo, text=True).strip()

    def revision():
        if output("git", "status", "--porcelain"):
            raise ValueError("benchmark guest requires an unchanged clean checkout")
        return output("git", "rev-parse", "HEAD")

    if any(k.startswith("CARGO_PROFILE_RELEASE_") for k in os.environ):
        raise ValueError("use the workspace release profile without overrides")
    before = revision()
    source = sources(repo)
    compiler = dict(line.split(": ", 1) for line in output("rustc", "-vV").splitlines() if ": " in line)
    if compiler.get("host") != TARGET or not compiler.get("release"):
        raise ValueError("benchmark guest requires native Windows x64 MSVC Rust")
    target = base / "abi-author"
    package = base / PACKAGE
    if package.exists():
        raise FileExistsError("use a new benchmark work directory; package already exists")
    subprocess.run([
        "cargo", "build", "--release", "--locked", "-j", "1",
        "--target", TARGET, "--target-dir", str(target),
        "-p", "horizon-mod-native-bridge", "--features", "guest",
        "--example", "generated_frame_probe",
    ], cwd=repo, check=True)
    if revision() != before or sources(repo) != source:
        raise ValueError("benchmark guest sources or revision changed during build")
    dll = target / TARGET / "release/examples/generated_frame_probe.dll"
    stage(dll, repo / MANIFEST, package)
    record = dict(mode=MODE, profile="release", target=TARGET, revision=before,
                  release=compiler["release"], binary=digest(package / "mod.dll"), **source)
    (package / "fixture-build.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="isolated work directory outside the checkout")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("build the benchmark guest on Windows x64 MSVC")
    base = args.root.resolve(strict=True)
    if not base.is_dir() or base.is_relative_to(REPO):
        parser.error("use a private work directory outside the checkout")
    build(base)


if __name__ == "__main__":
    main()
