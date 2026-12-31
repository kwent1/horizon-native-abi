"""Install, update, roll back and run a ready-made native mod with the real launcher.

`build DIR` needs Rust. It compiles the launcher, a stand-in for the game with the game's own mod
loader, and two versions of a small mod as real packages. `check DIR` needs none of that: run it on
a computer without Rust. With `--sdk` (on Linux) the mods know nothing of this checkout: they
name a build of Horizon, and the launcher gets that build's SDK, made here and signed for the test,
as it would a published one. `check` works in a new folder and leaves the player's own alone."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import lab

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
# The generator runs for seconds here; optimizing it takes minutes.
FAST = ["--config", "profile.dev.package.horizon-mod-api-gen.opt-level=0"]
MOD = "clean_check"
OTHER = "clean_other"
TAG = "v0.0.1"
BUILD = "0123456789abcdef0123456789abcdef01234567"


def cargo(*args: str) -> dict[str, list[str]]:
    """Runs `cargo build` and gives the files it made for each target."""
    built = subprocess.run(
        [os.environ.get("CARGO", "cargo"), *FAST, "build",
         "--message-format=json-render-diagnostics", *args],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True)
    made = {}
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact":
            made[message["target"]["name"]] = message["filenames"]
    return made


def one(files: list[str], *endings: str) -> str:
    return next(f for f in files if f.endswith(endings) and not f.endswith((".rlib", ".rmeta", ".pdb")))


def isolated(scratch: Path) -> dict[str, str]:
    """The environment of a launcher that keeps everything in `scratch`."""
    names = {"HORIZON_HOME": "game", "HORIZON_LAUNCHER_HOME": "launcher", "XDG_DATA_HOME": "data",
             "XDG_CONFIG_HOME": "config", "HORIZON_LAUNCHER_TRASH": "trash",
             "HORIZON_LAUNCHER_CLIPBOARD": "clipboard", "HORIZON_LAUNCHER_DESKTOP": "desktop"}
    return lab.game_env(HORIZON_TELEMETRY_URL="off",
                        **{name: scratch / folder for name, folder in names.items()})


def publish(out: Path, signer: str) -> dict[str, str]:
    """This commit's API source as a signed SDK in `out`, and what makes a launcher use it."""
    made, archive = out / "made", out / "api-source.tar.xz"
    tool = [sys.executable, str(ROOT / "tools/sdk_api_source.py")]
    fast = {**os.environ, "CARGO_PROFILE_DEV_BUILD_OVERRIDE_OPT_LEVEL": "0"}
    subprocess.run([*tool, "build", str(made)], env=fast, check=True)
    subprocess.run([*tool, "archive", str(made), str(archive)], check=True)
    key = subprocess.run([signer, str(out / "published"), str(archive), BUILD],
                         check=True, stdout=subprocess.PIPE, text=True).stdout.strip()
    return {"HORIZON_SDK_BASE": str(out / "published"), "HORIZON_SDK_TRUSTED_KEY": key}


def build(out: Path, sdk: bool) -> None:
    out.mkdir(parents=True, exist_ok=True)
    audit = ("--example", "abi_imports") if EXE else ()
    launcher = cargo("--locked", "--manifest-path", "launcher/Cargo.toml",
                     "--bin", "horizon-launcher", "--example", "start_instance",
                     "--example", "local_sdk", *audit)
    game = cargo("--locked", "-p", "horizon-mod-host", "--no-default-features",
                 "--features", "generated-native", "--example", "abi_game")
    for made, name in ((launcher, "horizon-launcher"), (launcher, "start_instance"),
                       (game, "abi_game")):
        shutil.copy2(one(made[name], name + EXE), out / (name + EXE))
    with tempfile.TemporaryDirectory() as scratch:
        env = isolated(Path(scratch))
        api, pin = (ROOT / "crates/horizon-mod-api").as_posix(), ""
        if sdk:
            env.update(publish(Path(scratch, "sdk"), one(launcher["local_sdk"], "local_sdk" + EXE)))
            api = ".horizon/sdk/api/crates/horizon-mod-api"
            pin = f'\n[package.metadata.horizon]\nsdk = "{BUILD}"\n'
        mod = Path(scratch, "mod")
        (mod / "src").mkdir(parents=True)
        (mod / "Cargo.toml").write_text(f"""[package]
name = "clean-check"
version = "0.0.0"
edition = "2024"
{pin}
[workspace]

[dependencies]
mod_api = {{ package = "horizon-mod-api", path = {json.dumps(api)} }}
""", encoding="utf-8")
        (mod / "src/lib.rs").write_text(
            "#[derive(Default)]\nstruct Check;\n\n#[mod_api::horizon_mod]\n"
            "impl mod_api::Hooks for Check {}\n", encoding="utf-8")
        for mod_id, name, version in ((MOD, "1.0.0", "1.0.0"), (MOD, "2.0.0", "2.0.0"),
                                      (OTHER, "other", "1.0.0")):
            manifest = mod / f"{name}.toml"
            manifest.write_text(
                f'id = "{mod_id}"\nname = "Clean check"\nversion = "{version}"\napi = "0.2"\n'
                'side = "client"\nlicense = "MIT"\ncapabilities = ["registries"]\n\n'
                "[abi]\nbridge = 1\n", encoding="utf-8")
            # As its author makes it: one command, with the launcher's own Rust.
            subprocess.run([str(out / ("horizon-launcher" + EXE)), "native-pack", str(manifest),
                            "--output", str(mod), "--without-source", "--trust-native-code"],
                           env=env, check=True)
            packaged = out / f"{name}.hmod"
            shutil.move(mod / f"{mod_id}.hmod", packaged)
            if EXE:
                # Inspect the actual author-built DLL, including ordinal-only
                # imports, before the package goes to the compiler-free job.
                # This is read-only evidence, not another DLL search location.
                inspector = one(launcher["abi_imports"], "abi_imports" + EXE)
                subprocess.run([inspector, str(packaged)], env=env, check=True)


def check(built: Path) -> None:
    found = [name for name in ("cargo", "rustc", "rustup") if shutil.which(name)]
    if found:
        raise SystemExit(f"this computer has Rust on its PATH: {', '.join(found)}")
    scratch = Path(tempfile.mkdtemp(prefix="horizon-abi-clean-")).resolve()
    env = isolated(scratch)
    # The stand-in is the installed game, so the launcher asks it which packages it opens.
    version = scratch / "launcher/versions" / TAG
    version.mkdir(parents=True)
    (scratch / "game").mkdir()
    game = version / ("horizon-client" + EXE)
    shutil.copy2(built / ("abi_game" + EXE), game)
    (version / ".installed").touch()

    def run(name: str, *args: object, fails: bool = False) -> str:
        done = subprocess.run([str(built / (name + EXE)), *map(str, args)], env=env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=300)
        print(f"$ {name} {' '.join(map(str, args))}\n{done.stdout}", flush=True)
        if (done.returncode != 0) != fails:
            raise SystemExit(f"exit code {done.returncode}")
        return done.stdout

    def mods(*args: object, **options: bool) -> str:
        return run("horizon-launcher", "mods", *args, **options)

    def plays(version: str | None, *others: str) -> None:
        said = run("start_instance", game)
        loaded = [line for line in said.splitlines() if line.startswith("loaded ")]
        expected = [f"loaded {MOD} {version}"] if version else []
        expected += [f"loaded {other} 1.0.0" for other in others]
        if sorted(loaded) != sorted(expected) or "game started" not in said:
            raise SystemExit(f"expected {expected}, the game loaded {loaded}")

    first, second = built / "1.0.0.hmod", built / "2.0.0.hmod"
    plays(None)
    # Nothing is installed until the player allows this exact file.
    mods("add-file", first, fails=True)
    plays(None)
    mods("add-file", first, "--trust-native-code")
    plays("1.0.0")
    # The answer about one version is not an answer about the next.
    mods("add-file", second, fails=True)
    plays("1.0.0")
    mods("add-file", second, "--trust-native-code")
    plays("2.0.0")
    mods("rollback", MOD)
    plays("1.0.0")
    mods("rollback", MOD)
    plays("2.0.0")
    mods("disable", MOD)
    plays(None)
    mods("enable", MOD)
    plays("2.0.0")
    # A file changed behind the player's back stays out, and the game still starts.
    listed = json.loads(run("horizon-launcher", "--json", "mods", "list"))
    installed = scratch / "game" / next(m["file"] for m in listed if m["id"] == MOD)
    shutil.copyfile(first, installed)
    plays(None)
    mods("add-file", second, "--trust-native-code")
    plays("2.0.0")
    # Two mods reach the game together, and a changed one doesn't keep the other out.
    mods("add-file", built / "other.hmod", fails=True)
    plays("2.0.0")
    mods("add-file", built / "other.hmod", "--trust-native-code")
    plays("2.0.0", OTHER)
    shutil.copyfile(first, installed)
    plays(None, OTHER)
    mods("add-file", second, "--trust-native-code")
    mods("remove", OTHER)
    plays("2.0.0")
    mods("remove", MOD)
    plays(None)
    shutil.rmtree(scratch, ignore_errors=True)
    print("ready-made native mods: installed, updated, rolled back and run without Rust")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["build", "check"])
    parser.add_argument("folder", type=Path, help="where the built files are")
    parser.add_argument("--sdk", action="store_true", help="build: take the mods' API from an SDK")
    args = parser.parse_args()
    if args.action == "build":
        build(args.folder.resolve(), args.sdk)
    else:
        check(args.folder.resolve())
