"""Change the mod API of a checkout for two_builds.py: `addition` for the second game, the others for mods.

`addition`   a method no mod calls, before those the probe calls: their places among the imports move
`signature`  another answer of a call the probe makes
`missing`    a call neither game has, which the probe doesn't make
`hook`       another event of a hook the probe listens to
"""
import sys
from pathlib import Path
root, kind = Path(sys.argv[1]), sys.argv[2]
def edit(path, old, new):
    raw = (root / path).read_bytes().decode()
    crlf = "\r\n" in raw
    text = raw.replace("\r\n", "\n")
    assert text.count(old) == 1, (path, old, text.count(old))
    text = text.replace(old, new)
    (root / path).write_bytes((text.replace("\n", "\r\n") if crlf else text).encode())
VIEW = "crates/horizon-mod-vocab/src/host/client_view.rs"
HUD = """    /// Side: client.
    /// Read effective HUD visibility independently of first-person hands.
"""
if kind in ("addition", "missing"):
    name = {"addition": "replay_marker", "missing": "future_marker"}[kind]
    edit(VIEW, HUD, f"""    /// Side: client.
    /// Always true. An unrelated addition that shifts the import order for the two-build replay.
    #[access(ClientSetup)]
    fn {name}(&self) -> bool;
""" + HUD)
if kind == "addition":
    edit("crates/horizon-client/src/game/native_hooks/client_pause_read.rs",
         "    /// The applied client pause state",
         "    /// The two-build replay's unrelated API addition.\n"
         "    pub(in crate::game) fn replay_marker(&self) -> bool {\n        true\n    }\n"
         "    /// The applied client pause state")
if kind == "signature":
    edit(VIEW, ") -> Option<(u32, [u32; 64])>;", ") -> Option<(u32, [u32; 65])>;")
if kind == "hook":
    # Only the mod is built from this checkout, so the client's caller of the hook can stay.
    edit("crates/horizon-client/src/game/native_hooks/client_tick_post.rs",
         "fn native_client_tick_post(&mut self) {\n        self.fire_client_tick_post();",
         "fn native_client_tick_post(&mut self, elapsed: f32) {\n"
         "        self.fire_client_tick_post(elapsed);")
