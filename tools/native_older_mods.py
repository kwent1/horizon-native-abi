"""Load unchanged, already compiled native mods in a newer game (docs/native-abi-package.md).

Run from the repository: python tools/native_older_mods.py [--kept] [--next]

--kept  compiles the probe mod of each earlier commit in KEPT and runs it in this checkout's host.
        It fails when a change here refuses those mods. If the message says that the transport
        changed though the same bytes cross, add the hash it names to SAME_TRANSPORT in
        crates/horizon-mod-native-bridge/src/host/link.rs. Otherwise the change needs another form.
--next  compiles this checkout's probe mod and runs it in the host of a next game: a copy of this
        checkout with a new wire revision and the changes in NEXT.

Without either it does both. Both take the tracked files as they are, uncommitted changes included, but not new files git
doesn't know."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent / "native_frame_bench"))
from replay_bridge import replay  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "older-mods"
FAST = ["--config", "profile.dev.package.horizon-mod-api-gen.opt-level=0"]
VOCAB = "crates/horizon-mod-vocab/src/"

# Commits of main whose compiled mods this game has to load. Add one with each wire revision.
KEPT = [
    # The first with a generated native bridge. Its core hash holds the prepared layouts.
    "edc3980e080e43b6ba0738ff600024287ce7833a",
    # The first with the whole mod API, and the last before the prepared layouts left the core.
    "91dabf819e3b51868a61d7396e105ffc4a97fcc0",
    # Last downstream main with wire revision 8, before syncing the revision 9 API.
    "7729713396defefa96ad71c7ca5f7ed5a6ba352e",
]

# What the next game changed: a file, what is there now and what replaces it. The probe reads
# `HudMode` and is sent a `PackageInfo`; it uses none of the rest.
NEXT = [
    (VOCAB + "wire/mod.rs", "pub const REVISION: u32 = {revision};",
     "pub const REVISION: u32 = {next};"),
    # A case before two the probe knows, and a field of the type a mod's start receives.
    (VOCAB + "client/hud_mode.rs", "    AllVisible,\n",
     "    AllVisible,\n    /// New.\n    #[wire(since = {next})]\n    New,\n"),
    (VOCAB + "world/phase.rs", "    pub(crate) details: crate::PackageDetails,\n}}",
     "    pub(crate) details: crate::PackageDetails,\n    #[wire(since = {next}, absent = 0)]\n"
     "    pub(crate) new: u32,\n}}"),
    (VOCAB + "world/phase.rs", "            details: crate::PackageDetails::default(),\n",
     "            details: crate::PackageDetails::default(),\n            new: 7,\n"),
    # A new call before those the probe makes, one that is gone and one with another answer.
    (VOCAB + "host/client_view.rs", "    fn hud_mode(&self) -> HudMode;",
     "    fn new_call(&self) -> u32;\n    /// Side: client.\n    /// The HUD.\n"
     "    #[access(ClientSetup)]\n    fn hud_mode(&self) -> HudMode;"),
    (VOCAB + "host/client_view.rs", "    fn jump_riding_scale(&self) -> f32;",
     "    fn jump_riding_scale_renamed(&self) -> f32;"),
    (VOCAB + "host/client_view.rs", "    fn map_revision(&self, id: i32) -> Option<u64>;",
     "    fn map_revision(&self, id: i32) -> Option<u32>;"),
    # The layout of a prepared hook, which older mods can't answer.
    (VOCAB + "entity/equip_read.rs", "    pub entity: EntityRef,\n",
     "    pub entity: EntityRef,\n    /// New.\n    pub new: u32,\n"),
    (VOCAB + "entity/equip_read.rs", "        Self {{\n", "        Self {{\n            new: 0,\n"),
]


def run(*args, cwd=ROOT, **options):
    return subprocess.run([str(arg) for arg in args], cwd=cwd, check=True, **options)


def output(*args):
    return run(*args, stdout=subprocess.PIPE, text=True).stdout.strip()


def example(root: Path, name: str, feature: str) -> Path:
    """Builds an example of the bridge in `root`. Cargo takes equal crates of two checkouts for one,
    so each checkout has its own target folder."""
    # The unoptimized dispatch needs more than Windows' 1 MB main-thread stack.
    link = ["--", "-Clink-arg=/STACK:16777216"] if os.name == "nt" and feature == "host" else []
    built = run(os.environ.get("CARGO", "cargo"), *FAST, "rustc", "--locked",
                "-p", "horizon-mod-native-bridge", "--features", feature, "--example", name,
                "--message-format=json-render-diagnostics", "--target-dir",
                TARGET / ("this" if root == ROOT else root.name), *link,
                cwd=root, stdout=subprocess.PIPE, text=True)
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and message["target"]["name"] == name:
            files = [message["executable"]] if message["executable"] else message["filenames"]
            return next(Path(file) for file in files
                        if file.endswith((".dll", ".so", ".dylib")) or message["executable"])
    raise SystemExit(f"cargo named no file for {name}")


class Checkout:
    """`commit` in a folder of its own, the same each time: build scripts remember theirs."""

    def __init__(self, name: str, commit: str):
        self.path = TARGET / "source" / name
        self.commit = commit

    def __enter__(self) -> Path:
        if self.path.exists():
            self.__exit__()
        run("git", "worktree", "add", "--quiet", "--detach", self.path, self.commit)
        return self.path

    def __exit__(self, *_):
        run("git", "worktree", "remove", "--force", self.path)


def kept_probes() -> list[Path]:
    probes = []
    for commit in KEPT:
        with Checkout(commit, commit) as root:
            probes.append(example(root, "generated_probe", "guest"))
    return probes


def change(root: Path) -> None:
    source = (root / NEXT[0][0]).read_text(encoding="utf-8")
    revision = int(source.split("pub const REVISION: u32 = ")[1].split(";")[0])
    for file, now, then in NEXT:
        path = root / file
        text = path.read_text(encoding="utf-8")
        now, then = (part.format(revision=revision, next=revision + 1) for part in (now, then))
        if text.count(now) != 1:
            raise SystemExit(f"{file} has no single {now!r} any more: update NEXT")
        path.write_text(text.replace(now, then), encoding="utf-8", newline="\n")


def next_host() -> Path:
    with Checkout("next", output("git", "stash", "create") or "HEAD") as root:
        change(root)
        return example(root, "compare", "host")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--kept", action="store_true", help="earlier mods in this game")
    parser.add_argument("--next", action="store_true", help="this mod in a next game")
    args = parser.parse_args()
    both = args.kept == args.next
    TARGET.mkdir(parents=True, exist_ok=True)
    if both or args.kept:
        replay([example(ROOT, "compare", "host")], kept_probes())
    if both or args.next:
        replay([next_host()], [example(ROOT, "generated_probe", "guest")])
