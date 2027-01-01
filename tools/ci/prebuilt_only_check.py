#!/usr/bin/env python3
"""Exercise --prebuilt-only with authentic ready-made-check SDK and packages.

Author/CI first runs ready_made_check.py pack LAUNCHER SDK PACKAGES. On a
clean player runner (with Rust and compilers removed), use:

    python tools/ci/prebuilt_only_check.py LAUNCHER SDK PACKAGES

The existing matching game callback fixture is run for source-bearing and
source-less packages. Source-bearing missing images and SDK mismatches must
refuse the actual mod and keep the others without a compile; a set with no
usable images cannot compile a stock game. A stale cached ready installation
is deliberately corrupted in scratch and must be reinstalled from verified
images before it is started. The actual bytes of a source-less ready image
must remain usable offline even with an unresolvable historical mixins-tool pin.
No Minecraft data or player's home is needed.
"""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

if __package__:
    from . import ready_made_check as positive
else:
    import ready_made_check as positive

FIRST = "line_first"
IDS = {path.name for path in positive.MODS.iterdir() if path.is_dir()}
PROGRESS = (
    "downloading rust ", "building horizon-mixins", "downloading horizon's source",
    "applying the mixins", "compiling the mods against the prebuilt game",
    "checking the rust toolchain", "native mods route:", "compiling line_",
)


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def packages(root, source):
    found = {}
    for path in (root / ("with-source" if source else "without-source")).glob("*.hmod"):
        with zipfile.ZipFile(path) as archive:
            entries = archive.namelist()
            require(len(entries) == len(set(entries)), "duplicate package entries")
            identifier = tomllib.loads(archive.read("horizon-mod.toml").decode())["id"]
            require(any(name.startswith("src/") for name in entries) == source, "wrong source fixture")
        require(identifier not in found, f"duplicate {identifier} fixture")
        found[identifier] = path
    require(set(found) == IDS, "need the genuine ready-made-check package set")
    return found


def unavailable(source, destination, revision, target, *, sdk):
    """Mutate only a scratch copy. The source remains present in both mutants."""
    require(not destination.exists() and source != destination, "refuse overwriting a fixture")
    # Exact-build Rust images retain the SDK's exact compiler triple. On
    # Windows the generated C ABI's canonical package target is not an alias
    # for packages linked to Rust libraries.
    record_name = f"prebuilt/{revision}/{target}/build.json"
    with zipfile.ZipFile(source) as original:
        names = original.namelist()
        require(len(names) == len(set(names)), "duplicate entries")
        require(any(name.startswith("src/") for name in names), "test needs bundled source")
        record = json.loads(original.read(record_name))
        require(record["mod"] == FIRST and record["horizon"] == revision and record["target"] == target,
                "wrong exact-build fixture")
        current = record["sdk_sha256"]
        record["sdk_sha256"] = "1" * 64 if current == "0" * 64 else "0" * 64
        with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_DEFLATED) as out:
            for name in names:
                if name.endswith("/") or (not sdk and name.startswith("prebuilt/")):
                    continue
                if sdk and name == record_name:
                    out.writestr(name, json.dumps(record, separators=(",", ":")))
                else:
                    with original.open(name) as inp, out.open(name, "w") as file:
                        shutil.copyfileobj(inp, file)


def obsolete_source_tool(source, destination):
    """Change only a closed package's declared mixins pin, never its real image.

    The author workflow supplies the original compiled image. This mutation
    tests admission when an old source-tool pin cannot be resolved; it does
    not claim the image was built with the synthetic revision.
    """
    require(not destination.exists() and source != destination, "refuse overwriting a fixture")
    with zipfile.ZipFile(source) as original:
        names = original.namelist()
        require(len(names) == len(set(names)), "duplicate entries")
        require(not any(name.startswith("src/") for name in names), "test needs a source-less package")
        require(any(name.startswith("prebuilt/") and name.endswith("/build.json") for name in names),
                "test needs a ready image record")
        manifest_name = "horizon-mod.toml"
        text = original.read(manifest_name).decode("utf-8")
        expected = tomllib.loads(text)
        require(expected["id"] == FIRST, "wrong source-less fixture")
        old = expected["native"]["mixins"]
        require(re.fullmatch("[0-9a-fA-F]{40}", old) is not None, "invalid original tool pin")
        # An all-zero Git object ID is not a real commit. Choose another unused
        # revision if the input already named that ID.
        new = "0" * 40 if old != "0" * 40 else "1" * 40
        changed, occurrences = re.subn(
            rf"(?m)^(\s*mixins\s*=\s*)([\"']){re.escape(old)}\2(?=\s*(?:#.*)?$)",
            rf"\g<1>\g<2>{new}\g<2>", text,
        )
        require(occurrences == 1, "can't identify exactly one historical tool pin")
        expected["native"]["mixins"] = new
        require(tomllib.loads(changed) == expected, "mutation changed other manifest fields")
        with zipfile.ZipFile(destination, "x", compression=zipfile.ZIP_DEFLATED) as out:
            for name in names:
                if name.endswith("/"):
                    continue
                if name == manifest_name:
                    out.writestr(name, changed)
                else:
                    with original.open(name) as inp, out.open(name, "w") as file:
                        shutil.copyfileobj(inp, file)


def install_selected(game_home, mods):
    """Install precisely the scenario's archives; native-build trusts the staged inputs."""
    require(bool(mods) and set(mods) <= IDS, "expected a nonempty selection of ready-made fixture ids")
    into = game_home / "horizon-native-mods"
    into.mkdir()
    for identifier, package in mods.items():
        # Do not recopy the author's directory: this path may be an intentionally
        # altered scratch package, and the all-refused case selects only that file.
        staged = into / f"{identifier}.hmod"
        shutil.copyfile(package, staged)
        with zipfile.ZipFile(staged) as archive:
            actual = tomllib.loads(archive.read("horizon-mod.toml").decode("utf-8"))["id"]
        require(actual == identifier, f"expected {identifier} in {package}, found {actual}")
    # Installed archives start disabled. Use the same manifest-id switches as
    # Computer.install, without duplicating its entire source directory in scratch.
    (game_home / "horizon-mods.txt").write_text(
        "".join(f"mod.{identifier}:true\n" for identifier in sorted(mods)), encoding="utf-8",
    )


def clean_player(launcher, sdk, home, mods):
    player = positive.Computer(launcher, sdk, home, rust=False)
    install_selected(player.game_home, mods)
    # Keep the exact isolated game/launcher paths but not the runner's personal
    # tool homes, PATH, credentials, or proxy. Use this on a clean offline player.
    return offline_player_environment(player, home)


def offline_player_environment(player, home):
    """Isolate tools and downloads, independently of which fixture packages were selected."""
    env = {key: value for key, value in player.environment.items()
           if key.startswith(("HORIZON_", "XDG_")) and key in (
               "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "HORIZON_LAUNCHER_TRASH",
               "HORIZON_LAUNCHER_CLIPBOARD", "HORIZON_LAUNCHER_DESKTOP",
               "HORIZON_LAUNCHER_DEVELOPER_SDK", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
           )}
    env.update({key: os.environ[key] for key in ("SystemRoot", "SYSTEMROOT", "WINDIR", "COMSPEC")
                if key in os.environ})
    for key in ("HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP",
                "CARGO_HOME", "RUSTUP_HOME", "XDG_CACHE_HOME"):
        folder = home / key.lower()
        folder.mkdir(exist_ok=True)
        env[key] = str(folder)
    empty = home / "no-programs"
    empty.mkdir()
    env.update(PATH=str(empty), HORIZON_DIST="https://localhost:9/{tag}/{file}",
               CARGO_NET_OFFLINE="true", RUSTUP_DIST_SERVER="http://localhost:9",
               RUSTUP_UPDATE_ROOT="http://localhost:9", HORIZON_TELEMETRY_URL="off",
               LC_ALL="C", LANG="C")
    player.environment = positive.lab.game_env(base=env)
    return player


def run(player, expect_success):
    result = subprocess.run(
        [str(player.launcher), "native-build", "--version", positive.VERSION,
         "--trust-native-code", "--prebuilt-only"],
        env=player.environment, cwd=player.root, text=True, encoding="utf-8",
        errors="replace", stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180,
    )
    output = result.stdout + "\n" + player.log()
    require((result.returncode == 0) == expect_success, output)
    require(not any(marker in output.casefold() for marker in PROGRESS), "compiler progress observed")
    for root in (player.home, player.home / "native"):
        for tool in ("rust", "tools", "cargo", "cargo-home"):
            require(not any((root / tool).glob("*")), f"launcher populated {tool}")
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        require(not any(Path(player.environment[key]).glob("*")), f"launcher populated {key}")
    return output


def check_record(player, expected, sdk_digest, refused=None):
    folder, record = player.played()
    require(record.get("route") == "ready" and record.get("prebuilt_only") is True,
            "did not install the verified strict route")
    require(record.get("ready_sdk_sha256") == sdk_digest, "record does not name the actual SDK")
    actual = [mod["id"] for mod in record["mods"]]
    require(len(actual) == len(expected) and set(actual) == expected, "wrong installed mod set")
    left = record.get("left_out", [])
    if refused is None:
        require(not left, "matching package was left out")
    else:
        require(len(left) == 1 and left[0]["id"] == FIRST and left[0]["why"] == "did-not-build",
                "the exact bad mod must be refused")
        require(refused in (left[0].get("with") or ""), "the refused mod lacks the actual reason")
    return folder, record


def play(launcher, sdk, artifacts, work):
    identity_path = sdk / "horizon-prebuilt.json"
    identity = json.loads(identity_path.read_text())
    digest = sha256(identity_path)
    source = packages(artifacts, True)
    closed = packages(artifacts, False)
    for name, mods in (("source", source), ("closed", closed)):
        player = clean_player(launcher, sdk, work / name, mods)
        run(player, True)
        folder, record = check_record(player, IDS, digest)
        if name == "source":
            # A corrupted cached installation (including one with an unchanged
            # ready key) cannot substitute for the freshly checked images.
            binary = folder / f"horizon-client{positive.EXE}"
            expected_image = sha256(binary)
            binary.write_bytes(b"not a ready game image")
            record["route"] = "compiled"
            (folder / "native-mods.json").write_text(json.dumps(record))
            run(player, True)
            same, _ = check_record(player, IDS, digest)
            require(same == folder and sha256(binary) == expected_image,
                    "stale cached game image was not restored")
        player.start()
        print(f"PASS matching {name} packages (strict route and real callbacks)")

    historical = work / "historical-tool.hmod"
    obsolete_source_tool(closed[FIRST], historical)
    player = clean_player(launcher, sdk, work / "historical-tool", {**closed, FIRST: historical})
    run(player, True)
    _, record = check_record(player, IDS, digest)
    require(record.get("horizon_mixins") == "prebuilt-only", "reported an unnecessary source tool")
    player.start()
    print("PASS source-less ready images with an unresolvable historical tool pin (real callbacks)")

    for name, sdk_mismatch, reason in (
        ("missing-image", False, "no ready-made build"),
        ("sdk-mismatch", True, "made with another compile of this game"),
    ):
        mutant = work / f"{name}.hmod"
        unavailable(source[FIRST], mutant, identity["commit"], identity["target"], sdk=sdk_mismatch)
        player = clean_player(launcher, sdk, work / name, {**source, FIRST: mutant})
        run(player, True)
        check_record(player, IDS - {FIRST}, digest, reason)
        print(f"PASS source-bearing {name} refused without compiling")
        if not sdk_mismatch:
            alone = clean_player(launcher, sdk, work / "all-refused", {FIRST: mutant})
            output = run(alone, False)
            require(FIRST in output and reason in output and "No native mods remain" in output,
                    "all-refused diagnostic is not actionable")
            require(not list((alone.home / "versions").glob("*/native-mods.json")),
                    "all-refused mode installed a native game")
            print("PASS all-refused set did not compile stock game")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher", type=Path)
    parser.add_argument("sdk", type=Path)
    parser.add_argument("packages", type=Path)
    args = parser.parse_args()
    try:
        require(args.launcher.is_file(), "missing actual launcher binary")
        require((args.sdk / "horizon-prebuilt.json").is_file(), "missing actual prebuilt SDK")
        with tempfile.TemporaryDirectory(prefix="prebuilt-only-check-", ignore_cleanup_errors=True) as scratch:
            play(args.launcher.resolve(), args.sdk.resolve(), args.packages.resolve(), Path(scratch).resolve())
    except (RuntimeError, OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
        parser.exit(1, f"strict prebuilt check failed: {error}\n")


if __name__ == "__main__":
    main()
