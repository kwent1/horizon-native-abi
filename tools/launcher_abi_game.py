"""Start the whole game from the real launcher with a ready-made native mod, and see the mod run in a world.

`build DIR` needs Rust: it compiles the game with the ABI switched on, the launcher, and the `bridge_package`
probe as a .hmod. It reads no Minecraft file, so DIR may move to another computer.

`play DIR SCRATCH` needs no Rust, only a JDK of the pinned version. It does what a player does, in the new folder
SCRATCH: prepare the version, add the mod's file, press Play. The version is a developer one, which the launcher
starts in single-player without an account (HORIZON_LAUNCHER_DEVELOPER_OFFLINE, docs/launcher-commands.md).
SCRATCH then holds Minecraft's own files: never upload or cache it."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

import launcher_abi_mod
import native_abi_game_smoke as smoke
import native_abi_mac_inputs as inputs
import release_train

ROOT = Path(__file__).resolve().parents[1]
EXE = launcher_abi_mod.EXE
TAG = "developer-abi-game-check"
PROGRAMS = ("horizon-client", "horizon-prepare", "horizon-launcher")
# What a version's folder holds besides the programs (`ARCHIVED` in xtask/src/main.rs).
SOURCES = ("tools", "mods/horizon/src/test/java", "crates/horizon-prepare", "research-lock.json")
TIMEOUT = 900


def build(out: Path) -> None:
    out.mkdir(parents=True)
    target = subprocess.run(["rustc", "--print", "host-tuple"], check=True, stdout=subprocess.PIPE,
                            text=True).stdout.strip()
    fast = ("--locked", "--profile", "fast")
    cargo, one = launcher_abi_mod.cargo, launcher_abi_mod.one
    made = cargo(*fast, "-p", "horizon-mod-native-bridge", "--features", "guest", "--example", "package_probe")
    library = Path(one(made["package_probe"], ".so", ".dll", ".dylib")).resolve()
    made = cargo(*fast, "-p", "cargo-horizon-mod")
    packer = Path(one(made["cargo-horizon-mod"], "cargo-horizon-mod" + EXE)).resolve()
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run([packer, "pack-abi", "--manifest", smoke.PROBE_MANIFEST, f"{target}={library}"],
                       cwd=folder, check=True)
        shutil.copy2(Path(folder, "target/horizon-mod", f"{smoke.PROBE_ID}.hmod"), out)
    made = cargo("--locked", "--manifest-path", "launcher/Cargo.toml", "--bin", "horizon-launcher")
    made |= cargo(*fast, "-p", "horizon-prepare")
    made |= cargo(*fast, "-p", "horizon-game", "--features", "generated-native")
    for name in PROGRAMS:
        shutil.copy2(one(made[name], name + EXE), out / (name + EXE))


def install(built: Path, version: Path) -> None:
    """The version's folder, as an install of this checkout's own build leaves it."""
    version.mkdir(parents=True)
    with tempfile.TemporaryFile() as archive:
        subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "archive", "HEAD", *SOURCES],
                       cwd=ROOT, stdout=archive, check=True)
        archive.seek(0)
        with tarfile.open(fileobj=archive) as files:
            files.extractall(version, filter="data")
    for name in PROGRAMS[:2]:
        shutil.copy2(built / (name + EXE), version)
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, check=True, stdout=subprocess.PIPE,
                          text=True).stdout.strip()
    (version / "developer.json").write_text(json.dumps({"revision": head}), encoding="utf-8")
    (version / ".installed").touch()


def play(built: Path, scratch: Path) -> dict:
    found = [name for name in ("cargo", "rustc", "rustup") if shutil.which(name)]
    if found:
        raise SystemExit(f"this computer has Rust on its PATH: {', '.join(found)}")
    scratch = scratch.resolve()
    scratch.mkdir(parents=True)
    env = launcher_abi_mod.isolated(scratch)
    env["HORIZON_LAUNCHER_DEVELOPER_OFFLINE"] = "1"
    # Only the launcher may hand the game a mod.
    env.pop("HORIZON_EXPERIMENTAL_NATIVE_C", None)
    install(built, scratch / "launcher/versions" / TAG)
    (scratch / "game").mkdir()

    # Except on Windows, a game started by the launcher writes what it says to files of its own run.
    records = scratch / "launcher/run-records"

    def launcher(*args: object, fails: bool = False) -> str:
        """Runs the launcher and gives what it and the game said."""
        before = set(records.glob("*/stderr.log*"))
        print("$ horizon-launcher", *args, flush=True)
        log = scratch / "run.log"
        with log.open("wb") as output:
            done = subprocess.run([str(built / f"horizon-launcher{EXE}"), *map(str, args)], env=env, cwd=scratch,
                                  stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, check=False,
                                  timeout=TIMEOUT + 300)
        own = sorted(set(records.glob("*/stderr.log*")) - before)
        # Without the game's own lines, a mod's missing ones would say nothing.
        if args[0] == "play" and not EXE and not own:
            raise SystemExit("what the game said was not found")
        said = "".join(path.read_text(encoding="utf-8", errors="replace") for path in [log, *own])
        if (done.returncode != 0) != fails:
            print("\n".join(said.splitlines()[-150:]))
            raise SystemExit(f"exit code {done.returncode}")
        return said

    def world(name: str) -> tuple[dict, str]:
        """Plays a new world for a while: the game's own report, and its log."""
        report = scratch / f"{name}.json"
        game = ("--offscreen", "--seed", "1", "--render-distance", "4", "--width", "640", "--height", "360",
                "--world-frames", smoke.WORLD_FRAMES, "--timeout-seconds", TIMEOUT, "--smoke-report", report)
        said = launcher("play", "--version", TAG, "--world", name, *(f"--arg={arg}" for arg in game))
        drawn = release_train.smoke_report(report.read_text(encoding="utf-8"))
        if problem := release_train.smoke_problem(drawn):
            raise SystemExit(problem)
        return drawn, said

    version, count, size = inputs.prepare_here(ROOT / "research-lock.json", scratch / "mc")
    print(f"{count} pinned files of Minecraft {version}, {size >> 20} MiB", flush=True)
    launcher("prepare", "--version", TAG, "--minecraft", scratch / "mc")

    package = built / f"{smoke.PROBE_ID}.hmod"
    # Nothing is installed until the player allows this exact file.
    launcher("mods", "add-file", package, fails=True)
    launcher("mods", "add-file", package, "--trust-native-code")
    client = scratch / "launcher/versions" / TAG / f"horizon-client{EXE}"
    api = json.loads(subprocess.run([client, "--launch-api"], env=env, cwd=scratch, check=True,
                                    stdout=subprocess.PIPE).stdout)
    target = api["content"]["native_abi"]["target"]
    drawn, said = world("with-mod")
    try:
        proof = smoke.evidence_from_log(said, smoke.library_digest(package, target))
    except ValueError as error:
        print("\n".join(said.splitlines()[-150:]))
        raise SystemExit(f"the mod did not run: {error}") from error
    # The launcher is what starts the mod: switched off there, the same game draws the world without it.
    launcher("mods", "disable", smoke.PROBE_ID)
    plain, said = world("without-mod")
    if "generated-native id=" in said or f"{smoke.PROBE_ID}:" in said:
        raise SystemExit("the game loaded a mod that is switched off in the launcher")
    counts = ("frames", "chunks", "meshed_sections")
    return {"target": target, **proof, "world": {name: drawn[name] for name in counts},
            "world_without_mod": {name: plain[name] for name in counts}}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("build").add_argument("built", type=Path)
    command = commands.add_parser("play")
    command.add_argument("built", type=Path)
    command.add_argument("scratch", type=Path)
    args = parser.parse_args()
    if args.command == "build":
        build(args.built)
        return
    evidence = json.dumps(play(args.built.resolve(), args.scratch), indent=2)
    print(evidence)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            out.write(f"```json\n{evidence}\n```\n")


if __name__ == "__main__":
    sys.exit(main())
