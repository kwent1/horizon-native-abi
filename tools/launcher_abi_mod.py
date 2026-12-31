"""Install, update, roll back and run a ready-made native mod with the real launcher.

`build DIR` needs Rust. It compiles the launcher, a stand-in for the game with the game's own mod
loader, and two versions of a small mod as real packages. `check DIR` needs none of that: run it on
a computer without Rust. It works in a new folder and leaves the player's own alone."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from native_bridge import wrap

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
# The generator runs for seconds here; optimizing it takes minutes.
FAST = ["--config", "profile.dev.package.horizon-mod-api-gen.opt-level=0"]
MOD = "clean_check"
OTHER = "clean_other"
TAG = "v0.0.1"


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


def build(out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    launcher = cargo("--locked", "--manifest-path", "launcher/Cargo.toml",
                     "--bin", "horizon-launcher", "--example", "start_instance")
    game = cargo("--locked", "-p", "horizon-mod-host", "--no-default-features",
                 "--features", "generated-native", "--example", "abi_game")
    packer = cargo("--locked", "-p", "cargo-horizon-mod", "--bin", "cargo-horizon-mod")
    for made, name in ((launcher, "horizon-launcher"), (launcher, "start_instance"),
                       (game, "abi_game")):
        shutil.copy2(one(made[name], name + EXE), out / (name + EXE))
    pack = one(packer["cargo-horizon-mod"], "cargo-horizon-mod" + EXE)
    host = next(line.split()[1] for line in subprocess.run(
        ["rustc", "-vV"], check=True, stdout=subprocess.PIPE, text=True).stdout.splitlines()
        if line.startswith("host:"))
    with tempfile.TemporaryDirectory() as scratch:
        mod = Path(scratch, "mod")
        (mod / "src").mkdir(parents=True)
        (mod / "Cargo.toml").write_text(f"""[package]
name = "clean-check"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies]
mod_api = {{ package = "horizon-mod-api", path = {json.dumps((ROOT / "crates/horizon-mod-api").as_posix())} }}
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
            entry = Path(scratch, "entry")
            shutil.rmtree(entry, ignore_errors=True)
            wrap(mod, manifest, entry)
            shutil.copy2(ROOT / "Cargo.lock", entry / "Cargo.lock")
            made = cargo("--manifest-path", str(entry / "Cargo.toml"),
                         "--target-dir", str(Path(scratch, "target")))
            library = one(made["horizon_native_entry"], ".dll", ".so", ".dylib")
            subprocess.run([pack, "horizon-mod", "pack-abi", "--manifest", manifest.name,
                            f"{host}={library}"], cwd=mod, check=True)
            shutil.move(mod / f"target/horizon-mod/{mod_id}.hmod", out / f"{name}.hmod")


def check(built: Path) -> None:
    found = [name for name in ("cargo", "rustc", "rustup") if shutil.which(name)]
    if found:
        raise SystemExit(f"this computer has Rust on its PATH: {', '.join(found)}")
    scratch = Path(tempfile.mkdtemp(prefix="horizon-abi-clean-")).resolve()
    names = {"HORIZON_HOME": "game", "HORIZON_LAUNCHER_HOME": "launcher", "XDG_DATA_HOME": "data",
             "XDG_CONFIG_HOME": "config", "HORIZON_LAUNCHER_TRASH": "trash",
             "HORIZON_LAUNCHER_CLIPBOARD": "clipboard", "HORIZON_LAUNCHER_DESKTOP": "desktop"}
    env = {**os.environ, **{name: str(scratch / folder) for name, folder in names.items()},
           "HORIZON_LAUNCHER_NO_SELF_UPDATE": "1", "HORIZON_NO_AUDIO": "1",
           "HORIZON_TELEMETRY_URL": "off"}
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
    args = parser.parse_args()
    (build if args.action == "build" else check)(args.folder.resolve())
