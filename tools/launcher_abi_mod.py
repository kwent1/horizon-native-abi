"""Install, update, roll back and run a ready-made native mod with the real launcher.

`build DIR` needs Rust. It compiles the launcher, a stand-in for the game with the game's own mod
loader, and two versions of a small mod as real packages. With `--sdk FILE`, the archive of
`sdk_api_source.py`, that mod knows nothing of this checkout: it names a build of Horizon, and the
launcher gets that build's SDK, signed here for the test, as it would a published one. The other
mod always takes the API from this checkout, by path.

`check DIR` needs none of that: run it on a computer without Rust. It works in a new folder and
leaves the player's own alone."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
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


def publish(out: Path, signer: str, archive: Path) -> dict[str, str]:
    """An API source as a signed SDK in `out`, and what makes a launcher use it."""
    key = subprocess.run([signer, str(out), str(archive), BUILD],
                         check=True, stdout=subprocess.PIPE, text=True).stdout.strip()
    return {"HORIZON_SDK_BASE": str(out), "HORIZON_SDK_TRUSTED_KEY": key}


def author(mod: Path, api: str, pin: str = "") -> None:
    """A mod's crate, which takes `horizon-mod-api` from the folder `api`."""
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


def fast_author_config(scratch: Path) -> None:
    """Reduce compile cost of this disposable author fixture, never a player's build.

    Toolchain::command deliberately scrubs CARGO_PROFILE_* and uses its own CARGO_HOME,
    so setting a workflow environment variable can't override native-pack's release
    profile. Only the Intel job asks for this; install/profile behavior outside the
    fixture is untouched. The entry crate is still genuinely compiled and packaged.
    """
    config = scratch / "launcher" / "cargo" / "config.toml"
    config.parent.mkdir(parents=True, exist_ok=True)
    with config.open("x", encoding="utf-8") as file:
        file.write('[profile.release]\nopt-level = 0\nlto = "off"\ncodegen-units = 16\n')


def build(out: Path, sdk: Path | None, *, fast_author_build: bool = False) -> None:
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
        if fast_author_build:
            fast_author_config(Path(scratch))
        mod = other = Path(scratch, "mod")
        author(mod, (ROOT / "crates/horizon-mod-api").as_posix())
        if sdk:
            env.update(publish(Path(scratch, "sdk"), one(launcher["local_sdk"], "local_sdk" + EXE), sdk))
            mod = Path(scratch, "sdk-mod")
            author(mod, ".horizon/sdk/api/crates/horizon-mod-api",
                   f'\n[package.metadata.horizon]\nsdk = "{BUILD}"\n')
        for folder, mod_id, name, version in ((mod, MOD, "1.0.0", "1.0.0"), (mod, MOD, "2.0.0", "2.0.0"),
                                              (other, OTHER, "other", "1.0.0")):
            manifest = folder / f"{name}.toml"
            manifest.write_text(
                f'id = "{mod_id}"\nname = "Clean check"\nversion = "{version}"\napi = "0.2"\n'
                'side = "client"\nlicense = "MIT"\ncapabilities = ["registries"]\n\n'
                "[abi]\nbridge = 1\n", encoding="utf-8")
            # As its author makes it: one command, with the launcher's own Rust.
            subprocess.run([str(out / ("horizon-launcher" + EXE)), "native-pack", str(manifest),
                            "--output", str(folder), "--without-source", "--trust-native-code"],
                           env=env, check=True)
            packaged = out / f"{name}.hmod"
            shutil.move(folder / f"{mod_id}.hmod", packaged)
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
    parser.add_argument("--sdk", type=Path, metavar="FILE", help="build: an API source to make an SDK of")
    parser.add_argument("--fast-author-build", action="store_true",
                        help="build: unoptimized author fixtures using isolated managed Cargo configuration")
    args = parser.parse_args()
    if args.action == "build":
        build(args.folder.resolve(), args.sdk and args.sdk.resolve(),
              fast_author_build=args.fast_author_build)
    else:
        if args.fast_author_build:
            parser.error("--fast-author-build only applies to build")
        check(args.folder.resolve())
