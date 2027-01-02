#!/usr/bin/env python3
"""Check the pre-ABI WASM imports and the exact non-ABI API of the synced upstream.

    python3 tools/ci/mod_api_before_abi.py BEFORE

The old import hashes are still required: a pre-ABI binary must find every call it
used. Upstream added hooks and calls independently of the ABI, so its immutable
source snapshot (not this fork's output) is the reference for the current full
hook catalog and import set. The independent compiled pre-ABI WASM replay in
abi-other-mods.yml is unchanged. This is a generated-catalog check, not a claim
that all hook behavior has been tested.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import check_mod_api_unchanged as api

# The macros that import a call (crates/horizon-mod-api/src/wire/wire_guest.rs) take its name and hash first.
IMPORT = re.compile(r'\bhost_\w+!\("([^"]+#[0-9a-f]+)"')
CALL_ID = re.compile(r'[^"\n]+#[0-9a-f]+')
BEFORE_ABI = "202df2e3a77b51d2a4ed6101929deb29993e5cbf"
BEFORE_TREE = "705b23f162129ecdbc08868273f38546f2183eaa"
UPSTREAM = {
    "repository": "https://github.com/horizon-rust/horizon",
    "commit": "3acf5ec411ce21de52ba6004c000e4ff70a45bce",
    "tree": "15b87ec0ce1d721453901fb4aa114434c56c1574",
}
CONTRACT = Path(__file__).with_name("mod-api-upstream-contract.json")
# SHA-256 of the independently generated, reviewed contract, not of the candidate.
CONTRACT_SHA256 = "c82d0835a7ea2ca3c3a1a06fda146a7f4f166ff6e759f0617960535c2b03fe88"


def calls(folder: Path) -> set[str]:
    found = set(IMPORT.findall((folder / "wire_guest_generated.rs").read_text(encoding="utf-8")))
    if len(found) < 2000:
        raise SystemExit(f"only {len(found)} calls found in {folder}: the generated source looks different now")
    return found


def catalog(folder: Path) -> dict:
    return json.loads((folder / "catalog.json").read_text(encoding="utf-8"))


def load_contract(path: Path = CONTRACT) -> dict:
    raw = path.read_bytes()
    contract = json.loads(raw)
    if not isinstance(contract, dict) or contract.get("format") != 1 or contract.get("upstream") != UPSTREAM:
        raise SystemExit("the mod API contract does not name the pinned canonical upstream source/tree")
    if hashlib.sha256(raw).hexdigest() != CONTRACT_SHA256:
        raise SystemExit("the canonical mod API contract digest does not match the reviewed pin")
    ids = contract.get("calls")
    if not isinstance(ids, list) or len(ids) < 2000 or any(
        not isinstance(v, str) or not CALL_ID.fullmatch(v) for v in ids
    ) or ids != sorted(set(ids)):
        raise SystemExit("invalid upstream import inventory")
    extra = contract.get("fork_only_calls")
    if not isinstance(extra, dict) or any(
        not CALL_ID.fullmatch(k) or not isinstance(v, str) or not v.strip() or k in ids for k, v in extra.items()
    ):
        raise SystemExit("invalid explicit fork-only import exceptions")
    expected = contract.get("catalog")
    if not isinstance(expected, dict) or not isinstance(expected.get("hooks"), list) or not expected["hooks"]:
        raise SystemExit("invalid upstream hook catalog")
    return contract


def semantic_sha256(value) -> str:
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":"),
                                     ensure_ascii=False).encode("utf-8")).hexdigest()


def check_historical(calls: set[str], hooks: dict, contract: dict) -> None:
    historical = contract["historical"]
    if (historical["commit"] != BEFORE_ABI or historical["tree"] != BEFORE_TREE
            or historical["call_count"] != len(calls) or historical["hook_count"] != len(hooks["hooks"])
            or historical["calls_sha256"] != semantic_sha256(sorted(calls))
            or historical["catalog_sha256"] != semantic_sha256(hooks)):
        raise SystemExit("the rebuilt historical import/catalog inventory differs from the reviewed pre-ABI snapshot")


def check_historical_hooks(old: dict, current: dict) -> None:
    # The canonical upstream additions did not alter any old row or its relative order.
    names = {row["name"] for row in old["hooks"]}
    retained = [row for row in current["hooks"] if row["name"] in names]
    if len(names) != len(old["hooks"]) or {**current, "hooks": retained} != old:
        raise SystemExit("a historical hook row, label or relative order changed")
    print(f"All {len(names)} historical hook rows and their order are unchanged.")


def check(old: set[str], new: set[str], hooks: dict, contract: dict) -> None:
    upstream = set(contract["calls"])
    extra = set(contract["fork_only_calls"])
    print(f"{len(old)} historical calls, {len(upstream)} canonical upstream calls, "
          f"{len(extra)} audited fork-only calls, {len(new)} current calls.")
    if gone := sorted(old - new):
        raise SystemExit(f"changed or gone, so compiled mods that use them are refused: {', '.join(gone)}")
    if gone := sorted((upstream | extra) - new):
        raise SystemExit(f"missing or changed canonical/explicit import signatures: {', '.join(gone)}")
    if unexpected := sorted(new - (upstream | extra)):
        raise SystemExit(f"unexpected non-canonical import signatures: {', '.join(unexpected)}")
    if hooks != contract["catalog"]:
        raise SystemExit("the hook catalog differs from the pinned canonical upstream catalog")
    print("PASS: all historical imports remain; current imports and ordered hooks match canonical upstream"
          " plus the explicit audited exceptions")


def verify_pin(root: Path, before: str) -> None:
    def rev(spec: str) -> str:
        return subprocess.check_output(["git", "rev-parse", "--verify", spec], cwd=root, text=True).strip()
    if rev(before + "^{commit}") != BEFORE_ABI or rev(before + "^{tree}") != BEFORE_TREE:
        raise SystemExit("the historical pre-ABI baseline is not the original fork snapshot")


def main(before: str, target: Path) -> None:
    contract = load_contract()
    verify_pin(ROOT, before)
    with tempfile.TemporaryDirectory() as scratch:
        scratch = Path(scratch)
        tree = scratch / "before"
        subprocess.run(["git", "worktree", "add", "--quiet", "--detach", tree, BEFORE_ABI], cwd=ROOT, check=True)
        try:
            api.snapshot(tree, scratch / "old", api.base_target(target), "base")
            api.snapshot(ROOT, scratch / "new", target, "working tree")
            old = calls(scratch / "old")
            old_hooks, new_hooks = catalog(scratch / "old"), catalog(scratch / "new")
            check_historical(old, old_hooks, contract)
            check_historical_hooks(old_hooks, new_hooks)
            check(old, calls(scratch / "new"), new_hooks, contract)
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", tree], cwd=ROOT, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", help="the original, pre-ABI fork commit")
    parser.add_argument("--target-dir", type=Path, default=ROOT / "target",
                        help="build directory; the historical baseline is built separately below it")
    options = parser.parse_args()
    main(options.before, options.target_dir.resolve())
