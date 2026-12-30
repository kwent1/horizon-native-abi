"""Exercise the real generator against private copies of the vocabulary, never the game tree."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile


def main():
    root = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory() as scratch:
        path = Path(scratch)
        (path / "Cargo.toml").write_text(
            '[workspace]\nmembers=["crates/horizon-mod-native-c"]\nresolver="2"\n'
            '[workspace.package]\nedition="2024"\nrust-version="1.95"\n'
            'license="LGPL-3.0-or-later"\n[workspace.lints.clippy]\ntoo_many_arguments="allow"\n'
        )
        shutil.copy(root / "Cargo.lock", path)
        crate = Path("crates/horizon-mod-native-c")
        shutil.copytree(root / crate, path / crate)
        vocab = Path("crates/horizon-mod-vocab/src")
        for name in ("hooks/client_setup.rs", "hooks/render_frame.rs", "host/client_view.rs", "host/levels.rs", "host/entities.rs", "client/hud_mode.rs"):
            dest = path / vocab / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(root / vocab / name, dest)

        def contract(case, *flags):
            # Only metadata is staged. No binary is built or opened as a library.
            subprocess.run(["cargo", "run", "--offline", "--release", "--example", "stage",
                            "--", "Cargo.toml", case, *flags], cwd=path, check=True)
            data = json.loads((path / case / "native-c.json").read_text())
            print(case, data)
            return data

        original = contract("initial")
        frame = contract("frame", "--render-frame")
        entity = contract("entity", "--entities")
        assert entity["hook"] == frame["hook"]
        assert entity["call"]["id"] != frame["call"]["id"]
        levels = path / vocab / "host/levels.rs"
        methods = levels.read_text(encoding="utf-8")
        levels.write_text(methods.replace("fn level_entities_in(", "#[changed]\n    fn level_entities_in("),
                          encoding="utf-8")
        changed = contract("entity_changed", "--entities")
        assert changed["call"]["signature"] != entity["call"]["signature"]
        assert changed["call"]["id"] == entity["call"]["id"]
        assert contract("hud_unchanged") == original
        levels.write_text(methods, encoding="utf-8")
        assert frame["hook"]["id"] != original["hook"]["id"]
        assert frame["call"] == original["call"] and frame["core"] == original["core"]
        render = path / vocab / "hooks/render_frame.rs"
        hooks = render.read_text(encoding="utf-8")
        render.write_text(hooks.replace('contract = "cancel"', 'contract = "changed"'), encoding="utf-8")
        changed = contract("frame_changed", "--render-frame")
        assert changed["hook"]["signature"] != frame["hook"]["signature"]
        assert changed["hook"]["id"] == frame["hook"]["id"]
        assert contract("setup_unchanged") == original
        render.write_text(hooks, encoding="utf-8")
        host = path / vocab / "host/client_view.rs"
        methods = host.read_text(encoding="utf-8")
        start = "pub trait ClientViewClientHost {"
        assert start in methods
        host.write_text(methods.replace(start, start + "\n    fn another_read(&self) -> bool;"),
                        encoding="utf-8")
        assert contract("unrelated") == original
        assert contract("frame_unrelated", "--render-frame") == frame
        host.write_text(methods.replace("fn hud_mode(&self)", "fn hud_mode(&mut self)"), encoding="utf-8")
        changed = contract("receiver")
        assert changed["call"]["signature"] != original["call"]["signature"]
        host.write_text(methods, encoding="utf-8")
        mode = path / vocab / "client/hud_mode.rs"
        text = mode.read_text(encoding="utf-8")
        mode.write_text(text.replace("NoHud,", "NewTag,\n    NoHud,"), encoding="utf-8")
        changed = contract("enum")
        assert changed["call"]["signature"] != original["call"]["signature"]
        assert changed["call"]["id"] == original["call"]["id"]
        assert changed["core"] == original["core"] and changed["hook"] == original["hook"]


if __name__ == "__main__":
    main()
