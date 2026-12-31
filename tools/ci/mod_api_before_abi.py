#!/usr/bin/env python3
"""Check that compiled WebAssembly mods from before the ABI still find everything they use in this game.

    python3 tools/ci/mod_api_before_abi.py BEFORE

Such a mod names each game call it imports with a hash of its arguments and answer, and the game's hook catalog lists
what the game asks it. Every call and hook of the commit BEFORE must still be here, unchanged. New ones are listed.
check_mod_api_unchanged.py is stricter, for one change at a time: it also refuses any other change of the generated
source, and has no list of the calls the ABI added."""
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


def calls(folder: Path) -> set[str]:
    found = set(IMPORT.findall((folder / "wire_guest_generated.rs").read_text(encoding="utf-8")))
    if len(found) < 2000:
        raise SystemExit(f"only {len(found)} calls found in {folder}: the generated source looks different now")
    return found


def main(before: str) -> None:
    with tempfile.TemporaryDirectory() as scratch:
        scratch = Path(scratch)
        tree = scratch / "before"
        subprocess.run(["git", "worktree", "add", "--quiet", "--detach", tree, before], cwd=ROOT, check=True)
        try:
            target = ROOT / "target"
            api.snapshot(tree, scratch / "old", api.base_target(target), "base")
            api.snapshot(ROOT, scratch / "new", target, "working tree")
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", tree], cwd=ROOT, check=True)
        old, new = calls(scratch / "old"), calls(scratch / "new")
        hooks = [json.loads((scratch / side / "catalog.json").read_text(encoding="utf-8")) for side in ("old", "new")]
    print(f"{len(old)} calls before, {len(new)} now. New: {', '.join(sorted(new - old)) or 'none'}")
    if gone := sorted(old - new):
        raise SystemExit(f"changed or gone, so compiled mods that use them are refused: {', '.join(gone)}")
    if hooks[0] != hooks[1]:
        raise SystemExit("the hook catalog changed")
    print("PASS: every call and hook from before the ABI is unchanged")


if __name__ == "__main__":
    main(sys.argv[1])
