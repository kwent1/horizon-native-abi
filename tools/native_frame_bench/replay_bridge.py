"""Replay trusted unchanged probe DLLs on independently built compare hosts."""
import argparse
import csv
import hashlib
from pathlib import Path
import subprocess
import sys


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def replay(hosts, probes):
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["host", "host_sha256", "guest", "guest_sha256", "result"])
    expected = {probe: digest(probe) for probe in probes}
    for host in hosts:
        exe_hash = digest(host)
        for probe, sha in expected.items():
            result = subprocess.run([str(host.resolve()), str(probe.resolve()), sha],
                                    text=True, capture_output=True)
            if result.returncode or "generated probe passed" not in result.stdout:
                raise RuntimeError(f"{host} / {probe} failed ({result.returncode})\n{result.stderr}")
            if digest(probe) != sha or digest(host) != exe_hash:
                raise RuntimeError("an input changed during replay")
            writer.writerow([host.name, exe_hash, probe.name, sha, "passed"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", action="append", type=Path, required=True)
    parser.add_argument("--probe", action="append", type=Path, required=True)
    args = parser.parse_args()
    replay(args.host, args.probe)
