"""Compare separately compiled native ABI and exact Rust fixture probes."""
import argparse
import hashlib
from pathlib import Path
import subprocess


def replay(host: Path, abi: Path, rust: Path) -> None:
    images = [host.resolve(), abi.resolve(), rust.resolve()]
    before = [hashlib.sha256(image.read_bytes()).hexdigest() for image in images]
    subprocess.run(
        [str(images[0]), "--shape-fixtures", str(images[1]), before[1],
         str(images[2]), before[2]],
        check=True,
    )
    after = [hashlib.sha256(image.read_bytes()).hexdigest() for image in images]
    if before != after:
        raise RuntimeError("a fixture input changed during comparison")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, type=Path)
    parser.add_argument("--abi", required=True, type=Path)
    parser.add_argument("--rust", required=True, type=Path)
    args = parser.parse_args()
    replay(args.host, args.abi, args.rust)
