"""Compare what native mod calls cost before and after a change (crates/horizon-mod-native-bridge/README.md).

Run from the repository: python tools/native_call_cost.py [--base COMMIT] [--rounds N]

Builds the bridge's `shapes` example and its mod for release, at the base commit and as this
checkout has it (uncommitted changes included, new files git doesn't know not), with this
checkout's examples in both. Then it counts the instructions of each kind of call under Valgrind,
which are the same at every run, and times the calls of both in turn on this machine. It never
compares with stored numbers: machines differ. Linux only.

It fails when a call takes 10% more instructions, or when its fastest round takes 1.5 times as
long. A change that has to cost more says why in a line of a commit message:

    Slower-calls: the reply is checked twice

The numbers are then only shown. The base is the merge base with origin/main, or on GitHub the
first parent: what a pull request is merged into, or what main was before a push."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "call-cost"
BRIDGE = "crates/horizon-mod-native-bridge"
# What measures: the same in both builds.
MEASURE = [f"{BRIDGE}/examples/{file}" for file in
           ("shapes.rs", "shapes_probe.rs", "shared/shapes.rs", "shared/manifest.toml")]
MORE_INSTRUCTIONS = 1.10
MORE_TIME = 1.5
EMPTY_HOOK = 12
REASON = re.compile(r"^Slower-calls: *(\S.*)$", re.MULTILINE)


def run(*args, cwd=ROOT, **options):
    return subprocess.run([str(arg) for arg in args], cwd=cwd, check=True, **options)


def output(*args, **options):
    return run(*args, stdout=subprocess.PIPE, text=True, **options).stdout.strip()


def build(source: Path, name: str) -> tuple[Path, Path]:
    """Builds the host and the mod in `source`, and keeps them as `name`."""
    built = output(os.environ.get("CARGO", "cargo"), "build", "--release", "--locked",
                   "-p", "horizon-mod-native-bridge", "--features", "host,guest",
                   "--example", "shapes", "--example", "shapes_probe",
                   "--message-format=json-render-diagnostics", "--target-dir", TARGET / "build",
                   cwd=source)
    kept = TARGET / name
    shutil.rmtree(kept, ignore_errors=True)
    kept.mkdir(parents=True)
    files = {}
    for line in built.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and "example" in message["target"]["kind"]:
            file = message["executable"] or message["filenames"][0]
            files[message["target"]["name"]] = shutil.copy2(file, kept)
    return files["shapes"], files["shapes_probe"]


def instructions(pair, shape: int) -> float:
    """The instructions of one call. The difference of two runs leaves out the start."""
    few, many = 20_000, 60_000

    def count(calls: int) -> int:
        report = run("valgrind", "--tool=cachegrind", "--cache-sim=no",
                     "--cachegrind-out-file=/dev/null", *pair, shape, calls,
                     stderr=subprocess.PIPE, text=True).stderr
        return int(re.search(r"I +refs: +([\d,]+)", report)[1].replace(",", ""))
    return (count(many) - count(few)) / (many - few)


def times(pair) -> dict[str, float]:
    """Nanoseconds for the empty hook and for each kind of call."""
    timed = {}
    for line in output(*pair).splitlines()[1:]:
        kind, rest = line.split(",", 1)
        name, ns = rest.rsplit(",", 1)
        if kind == "native call" or name == "empty hook":
            timed[name] = float(ns)
    return timed


def verdict(before: tuple[float, float], after: tuple[float, float]) -> str:
    """What got worse between two (instructions, nanoseconds) of one call; empty when nothing did."""
    worse = []
    if after[0] > before[0] * MORE_INSTRUCTIONS:
        worse.append("more instructions")
    if after[1] > before[1] * MORE_TIME:
        worse.append("slower")
    return ", ".join(worse)


def compare(base, now, rounds: int) -> tuple[str, bool]:
    timed = {"base": [], "now": []}
    for turn in range(rounds):
        order = [("base", base), ("now", now)]
        for name, pair in order if turn % 2 == 0 else reversed(order):
            timed[name].append(times(pair))
    rows = ["| Call | Instructions before | after | Nanoseconds before | after | |",
            "| --- | ---: | ---: | ---: | ---: | --- |"]
    failed = False
    names = list(timed["now"][0])
    for name in names:
        shape = EMPTY_HOOK if name == "empty hook" else names.index(name) - 1
        # The fastest round: other work on the machine only ever adds time.
        before, after = ((instructions(pair, shape), min(one[name] for one in timed[side]))
                         for side, pair in (("base", base), ("now", now)))
        worse = verdict(before, after)
        failed |= bool(worse)
        rows.append(f"| `{name}` | {before[0]:.0f} | {after[0]:.0f} | {before[1]:.1f} "
                    f"| {after[1]:.1f} | {worse} |")
    return "\n".join(rows), failed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", help="the commit to compare with")
    parser.add_argument("--rounds", type=int, default=5, help="timings of each build (5)")
    args = parser.parse_args()
    if not shutil.which("valgrind"):
        raise SystemExit("needs valgrind")
    base = output("git", "rev-parse", args.base or (
        "HEAD^1" if os.environ.get("GITHUB_ACTIONS")
        else output("git", "merge-base", "HEAD", "origin/main")))
    now = output("git", "stash", "create") or output("git", "rev-parse", "HEAD")

    # Both in one folder: what the change leaves alone is compiled once.
    source = TARGET / "source"
    TARGET.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "worktree", "remove", "--force", str(source)], cwd=ROOT,
                   stderr=subprocess.DEVNULL, check=False)
    run("git", "worktree", "add", "--quiet", "--detach", source, base)
    try:
        run("git", "checkout", "--quiet", now, "--", *MEASURE, cwd=source)
        try:
            before = build(source, "base")
        except subprocess.CalledProcessError:
            before = None
        run("git", "checkout", "--quiet", "--force", "--detach", now, cwd=source)
        after = build(source, "now")
    finally:
        run("git", "worktree", "remove", "--force", source)
    if before is None:
        # The change to the API is one the examples follow, or the base doesn't build itself.
        print("::warning::the base doesn't build with this commit's examples: nothing compared")
        return 0

    table, failed = compare(before, after, args.rounds)
    reason = REASON.search(output("git", "log", "--format=%B", f"{base}..HEAD"))
    end = "No kind of native call got slower."
    if failed:
        end = (f"Slower on purpose: {reason[1]}" if reason else
               "Native calls got slower. If they have to, say why in a line `Slower-calls: ...` "
               "of a commit message.")
    report = f"## Cost of native calls\n\nAgainst {base[:8]}.\n\n{table}\n\n{end}\n"
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write(report)
    return int(failed and not reason)


if __name__ == "__main__":
    sys.exit(main())
