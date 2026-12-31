#!/usr/bin/env python3
"""Bind ready-made-mods CI to the exact SDK it built; never accept an old game as this build.

`source RUN_ID REPO_ID HEAD` reads GitHub's run JSON from stdin and prints the
verified producer revision. `identity FOLDER TARGET REVISION` checks the SDK
returned by the artifact download. Neither command needs Rust or game data.
"""
import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ".github/workflows/ready-made-mods.yml"
# Fail closed on new or unknown inputs. In particular the SDK builder consumes
# launcher/src/rust_toolchain/import-libraries.txt, so don't ignore launcher/.
PLAYER_ONLY = {
    "launcher/src/native_build.rs", "launcher/src/native_mods.rs", "launcher/src/cli.rs",
    "tools/ci/ready_made_check.py", "tools/ci/ready_made_policy_check.py",
    "tools/ci/prebuilt_only_check.py", "tools/ci/ready_made_sdk.py",
    "tests/test_ready_made_check.py", "tests/test_ready_made_policy_check.py",
    "tests/test_prebuilt_only_check.py", "tests/test_ready_made_sdk.py",
    "docs/ready-made-native-mods.md", "TODO.md",
}
PLAYER_TREES = ("launcher/src/native_mods/", "launcher/lang/", "tools/ci/ready-made-check/")


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root)


def sdk_recipe(text):
    # The complete preamble and SDK generation job (including checkout, all
    # flags, runner, Python/Rust setup and upload). Edits restricted to the
    # downstream jobs don't invalidate a game. Unexpected layout: hash it all.
    prefix, marker, downstream = text.partition(b"\n  launcher:\n")
    if (not marker or b"\njobs:\n  sdk:\n" not in prefix
            or any(line and line[:1] not in (b" ", b"#") for line in downstream.splitlines())):
        return text
    return prefix


def source_hash(root, commit):
    """Digest git modes and blob ids for all SDK inputs, independent of checkout line endings."""
    digest = hashlib.sha256()
    for row in git(root, "ls-tree", "--full-tree", "-r", "-z", commit).split(b"\0"):
        if not row:
            continue
        mode_type_oid, raw = row.split(b"\t", 1)
        path = raw.decode("utf-8", errors="surrogateescape")
        if path in PLAYER_ONLY or path.startswith(PLAYER_TREES):
            continue
        if path == WORKFLOW:
            mode, kind, oid = mode_type_oid.split()
            recipe = sdk_recipe(git(root, "cat-file", "blob", oid.decode("ascii")))
            row = b" ".join((mode, kind, hashlib.sha256(recipe).hexdigest().encode())) + b"\t" + raw
        digest.update(row + b"\0")
    return digest.hexdigest()


def revision(root, run, run_id, repository_id, head):
    prior = run.get("head_sha", "")
    if (run.get("id") != run_id or run.get("path") != WORKFLOW
            or run.get("repository", {}).get("id") != repository_id
            or (run.get("head_repository") or {}).get("id") != repository_id
            or run.get("event") not in ("push", "workflow_dispatch")
            or run.get("status") != "completed" or run.get("conclusion") != "success"):
        raise ValueError("SDK must come from a successful ready-made run of this repository")
    if not all(re.fullmatch("[0-9a-f]{40}", value) for value in (prior, head)):
        raise ValueError("expected full game commit ids")
    if git(root, "rev-parse", "HEAD").decode().strip() != head:
        raise ValueError("checked-out HEAD differs from this run")
    if subprocess.run(["git", "merge-base", "--is-ancestor", prior, head], cwd=root).returncode != 0:
        raise ValueError("SDK producer is not an available ancestor of this run; leave sdk_run empty")
    before, now = source_hash(root, prior), source_hash(root, head)
    if before != now:
        raise ValueError(f"game/SDK inputs differ ({prior} {before}, {head} {now}); leave sdk_run empty")
    print(f"Reusing SDK from run {run_id}, game {prior}; unchanged source SHA-256 {before}", file=sys.stderr)
    return prior


def identity(folder, target, commit, rust, layout):
    raw = (folder / "horizon-prebuilt.json").read_bytes()
    record = json.loads(raw)
    compiler = record.get("rustc", "").splitlines()
    if (not re.fullmatch("[0-9a-f]{40}", commit) or record.get("commit") != commit
            or record.get("target") != target or record.get("side") != "client"
            or record.get("profile") != "release" or record.get("package_format") != layout
            or f"host: {target}" not in compiler or f"release: {rust}" not in compiler):
        raise ValueError("SDK identity differs from the producer revision, client target, profile, layout or compiler")
    return hashlib.sha256(raw).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    source = commands.add_parser("source")
    source.add_argument("run_id", type=int)
    source.add_argument("repository_id", type=int)
    source.add_argument("head")
    check = commands.add_parser("identity")
    check.add_argument("folder", type=Path)
    check.add_argument("target")
    check.add_argument("commit")
    args = parser.parse_args()
    try:
        if args.command == "source":
            print(revision(ROOT, json.load(sys.stdin), args.run_id, args.repository_id, args.head))
        else:
            rust = (ROOT / "tools/ci/rust-version").read_text().strip()
            layout = int((ROOT / "crates/horizon-mod-package/src/sdk/package-format").read_text())
            digest = identity(args.folder, args.target, args.commit, rust, layout)
            print(f"Client SDK {args.target} at {args.commit}, identity SHA-256 {digest}")
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"ready-made SDK check failed: {error}\n")


if __name__ == "__main__":
    main()
