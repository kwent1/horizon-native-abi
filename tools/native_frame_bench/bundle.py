"""One folder with every program the Windows timings need, made on a build machine and run on another.

`make` collects it, `check` verifies it, and the other steps measure: the machine that measures needs
Python 3.11+ and its own prepared resources, but no Rust. run.ps1, at the top of the folder, calls this."""

import argparse
import ctypes
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time
import zipfile

import build_abi
import full_game
from run import sha

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import lab  # noqa: E402

HERE = Path(__file__).resolve().parent
MANIFEST = "bundle.json"
CALLS = ("compare.exe", "shapes.exe", "frame_probe_check.exe", "generated_probe.dll", "shapes_probe.dll",
         "exact.dll")
# What the controller reads from the checkout, at the same places below `repo`.
SOURCES = (build_abi.GUEST, build_abi.MANIFEST, "tools/lab.py", "tools/native_bridge.py", "research-lock.json")
TARGET = "full-game"
# The package holds programs, their records and this repository's sources, so no other kind of file.
KINDS = {".exe", ".dll", ".json", ".toml", ".txt", ".py", ".rs", ".ps1"}
# A full memory would make Windows swap during a flight.
FREE_MIB = 5 * 1024
SHORT, FULL = "abi-short", "abi-series"


def require(condition, message):
    if not condition:
        raise SystemExit(f"error: {message}")


def files(root):
    return {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob("*"))
            if p.is_file() and p.name != MANIFEST}


def make(calls, work, out, *, repo=build_abi.REPO):
    out.mkdir(parents=True)
    shutil.copytree(calls, out / "calls")
    require({p.name for p in (out / "calls").iterdir()} == {*CALLS, "build.json"}, "missing or extra call programs")
    shutil.copytree(work / build_abi.PACKAGE, out / "work" / build_abi.PACKAGE)
    for part in ("frame-exe", "frame-rust"):
        # Without what the linker leaves beside a library.
        shutil.copytree(work / TARGET / part, out / "work" / TARGET / part,
                        ignore=shutil.ignore_patterns("*.exp", "*.lib", "*.pdb"))
    scripts = [p.relative_to(repo).as_posix() for p in (repo / "tools/native_frame_bench").iterdir()
               if p.suffix in (".py", ".rs") and not p.name.startswith("test_")]
    for name in (*SOURCES, *scripts):
        (out / "repo" / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(repo / name, out / "repo" / name)
    shutil.copyfile(repo / "tools/native_frame_bench/run.ps1", out / "run.ps1")
    found = files(out)
    wrong = [name for name in found if Path(name).suffix not in KINDS]
    require(not wrong, f"unexpected kinds of file: {wrong}")
    revision = (out / "work" / TARGET / "frame-exe/revision.txt").read_text().strip()
    (out / MANIFEST).write_text(json.dumps(dict(revision=revision, files=found), indent=2) + "\n", encoding="utf-8")


def check(root):
    """Every file is the one that was built, and the parts belong together."""
    manifest = json.loads((root / MANIFEST).read_bytes())
    for name, digest in manifest["files"].items():
        require((root / name).is_file() and sha(root / name) == digest, f"missing or changed: {name}")
    hashes = full_game.artifacts(root / "work", root / "work" / TARGET)
    calls = json.loads((root / "calls/build.json").read_bytes())
    guest = json.loads((root / "work" / build_abi.PACKAGE / "fixture-build.json").read_bytes())
    require(calls == dict(revision=manifest["revision"], release=guest["release"])
            and hashes["revision"] == manifest["revision"], "the parts come from different builds")
    mod = root / "work" / build_abi.PACKAGE / "mod.dll"
    for program, args in (("compare.exe", [root / "calls/generated_probe.dll"]), ("frame_probe_check.exe", [mod])):
        program = [root / "calls" / program, *args, sha(args[0])]
        result = subprocess.run(list(map(str, program)), capture_output=True, text=True)
        require(result.returncode == 0, f"{program[0].name} does not work here ({result.returncode}): {result.stderr}")
    print(f"The package is complete: {len(manifest['files'])} files of {manifest['revision']}")
    return manifest


def measure_calls(root):
    """The timings of single calls, one file each."""
    calls = root / "calls"
    out = root / "results/calls"
    require(not out.exists(), f"{out} exists already; rename it to measure again")
    out.mkdir(parents=True)
    libraries = [arg for name in ("generated_probe.dll", "exact.dll") for arg in (calls / name, sha(calls / name))]
    runs = [(f"shapes-{n}", ["shapes.exe", calls / "shapes_probe.dll"]) for n in (1, 2, 3)]
    runs += [("startup", ["compare.exe", "startup", *libraries]), ("compare", ["compare.exe", *libraries])]
    for name, (program, *args) in runs:
        print(name, flush=True)
        with (out / f"{name}.csv").open("wb") as csv:
            subprocess.run([str(calls / program), *map(str, args)], stdout=csv, check=True)
    print(f"Results: {out}")


def stay_awake():
    """Keeps the computer from sleeping until this process ends. Changes no setting."""
    if not ctypes.windll.kernel32.SetThreadExecutionState(0x80000001):  # CONTINUOUS | SYSTEM_REQUIRED
        raise ctypes.WinError()


def ready():
    """Refuses now what the series would refuse halfway."""
    from system_load import busy, snapshot

    before = snapshot()
    time.sleep(5)
    after = snapshot()
    require(after["ac"] == 1 and not after["saver"], "plug in the charger and turn battery saver off")
    require(after["compilers"] == 0, "a compiler is running; wait for it or stop it")
    require(after["available_mib"] >= FREE_MIB,
            f"only {after['available_mib']} MiB of memory is free and {FREE_MIB} are needed; close Roblox, browsers "
            "and other big programs")
    print(f"Processor {busy(before, after):.0f}% busy, {after['available_mib']} MiB free. Leave other programs closed.")


def resources(work, source):
    link = work / "resources" / lab.VERSION
    if source is not None and not link.exists():
        source = source.resolve()
        require(source.is_dir() and any(source.iterdir()), f"no prepared resources in {source}")
        link.parent.mkdir(exist_ok=True)
        lab.link_dir(source, link)
    require(link.is_dir(), "name the prepared game resources with -Resources")


def share(root, series):
    """The telemetry without worlds, logs and game files, and only if it names nobody's folders."""
    folder = root / "work" / series
    out = root / "results" / f"{series}.zip"
    out.parent.mkdir(exist_ok=True)
    picked = [p for pattern in ("*.csv", "report.json", "plan.json", "**/session.json", "**/flight-*.json")
              for p in sorted(folder.glob(pattern))]
    private = [str(Path.home()), "\\users\\"]
    with zipfile.ZipFile(out, "x", zipfile.ZIP_DEFLATED) as archive:
        for path in picked:
            text = path.read_text(encoding="utf-8").replace("\\\\", "\\").lower()
            require(not any(name.lower() in text for name in private), f"{path} names a personal folder")
            archive.write(path, path.relative_to(folder))
    print(f"Results: {out}")


def fly(root, source, *, short):
    work = root / "work"
    series = SHORT if short else FULL
    if not short:
        trial = work / SHORT / "report.json"
        require(trial.is_file() and json.loads(trial.read_bytes())["artifacts"] == full_game.artifacts(
            work, work / TARGET), "run the short trial first")
    resources(work, source)
    ready()
    stay_awake()
    script = [sys.executable, "-S", "-B", "-u", str(HERE / "full_game.py"), str(work), "--series", series]
    subprocess.run(script + (["--short"] if short else []), check=True)
    share(root, series)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    steps = parser.add_subparsers(dest="step", required=True)
    step = steps.add_parser("make")
    for name in ("calls", "work", "out"):
        step.add_argument(name, type=Path)
    for name in ("check", "calls", "short", "full"):
        step = steps.add_parser(name)
        step.add_argument("root", type=Path)
        step.add_argument("--resources", type=Path)
    args = parser.parse_args()
    if args.step == "make":
        make(args.calls.resolve(), args.work.resolve(), args.out.resolve())
        return
    root = args.root.resolve()
    check(root)
    if args.step == "calls":
        measure_calls(root)
    elif args.step != "check":
        fly(root, args.resources, short=args.step == "short")


if __name__ == "__main__":
    main()
