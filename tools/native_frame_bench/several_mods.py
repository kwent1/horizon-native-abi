"""Runs three generated mods in one full game, one of which fails on purpose, and switches one off.

several_mods.py base game packages [--series NAME]
packages holds several_a.hmod, several_b.hmod and several_c.hmod.
"""

import argparse, json, os, re, time
from pathlib import Path

import run

NAMES = ("several_a", "several_b", "several_c")


def heard(call, line):
    """The newest chat line after `/say line`, once every mod had it."""
    before = call("chat-log 100")["chat"]
    call(f"chat /say {line}")
    until = time.monotonic() + 20
    while time.monotonic() < until:
        after = call("chat-log 100")["chat"]
        if after != before:
            return after[-1].split("] ", 1)[1]
        time.sleep(0.2)
    raise RuntimeError((line, "no answer in the chat"))


def expect(what, got, wanted):
    print(what, "->", got, flush=True)
    if got != wanted:
        raise RuntimeError((what, got, "instead of", wanted))


def reloads(line):
    return {name: int(count) for name, count in re.findall(r" ([abc])(\d+)", line)}


def session(base, game, folder, packages, commands, switches=""):
    run.scene(base, folder / "game", source=base / "herd/game")
    if switches:
        (folder / "game/horizon-mods.txt").write_text(switches)
    bad = folder / "not-a-package.hmod"
    bad.write_text("This is not a package.")
    paths = [str(packages / f"{name}.hmod") for name in NAMES] + [str(bad)]
    env = {"HORIZON_EXPERIMENTAL_NATIVE_C": os.pathsep.join(paths)}

    def shot(call, name):
        call(f"screenshot {(folder / f'{name}.png').as_posix()}")

    run.play(base, game / "horizon-client.exe", folder, env, lambda call, _: commands(call, shot))
    log = (folder / "client.log").read_text(encoding="utf-8", errors="replace")
    loaded = re.findall(r"generated-native id=(\w+)", log)
    expect("loaded", sorted(loaded), sorted(NAMES))
    left_out = [line for line in log.splitlines() if "native mod left out" in line]
    expect("files left out", [bad.name in line for line in left_out], [True])
    stopped = re.findall(r"native module (\w+) stopped: (.*)", log)
    return dict(loaded=loaded, left_out=left_out[0].rsplit(bad.name, 1)[1], stopped=stopped)


def mods_page(call, shot, name, picture):
    call("options mods")
    call(f"wait-for widget {name}")
    call(f"click {name}")
    time.sleep(1)
    shot(call, picture)
    call("click back")
    time.sleep(1)
    while call("status").get("screen") != "playing":
        call("key esc tap")
        time.sleep(1)


def failing(call, shot):
    expect("say hi", heard(call, "hi"), "hi a b c")
    mods_page(call, shot, "several_a", "mods-before")
    expect("say fail", heard(call, "fail"), "fail b c")
    expect("say hi again", heard(call, "hi"), "hi b c")
    time.sleep(1)
    shot(call, "chat")
    mods_page(call, shot, "several_a", "mods-after")
    before = reloads(heard(call, "reloads"))
    call("key f3 down")
    call("key t tap")
    call("key f3 up")
    until = time.monotonic() + 90
    while (after := reloads(heard(call, "reloads"))) == before:
        if time.monotonic() > until:
            raise RuntimeError("the resource reload reached no mod")
        time.sleep(2)
    expect("reloads", after, {name: count + 1 for name, count in before.items()})
    call("pause")
    time.sleep(1)
    call("click-button Save and Quit to Title")
    call("wait-for screen title")
    shot(call, "title")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("base", type=Path)
    parser.add_argument("game", type=Path)
    parser.add_argument("packages", type=Path)
    parser.add_argument("--series", default="several-mods")
    args = parser.parse_args()
    base, game, packages = (p.resolve() for p in (args.base, args.game, args.packages))
    series = base / args.series
    series.mkdir()
    report = dict(
        revision=(game / "revision.txt").read_text().strip(),
        client=run.sha(game / "horizon-client.exe"),
        packages={name: run.sha(packages / f"{name}.hmod") for name in NAMES},
    )

    def save(name, result):
        report[name] = result
        (series / "report.json").write_text(json.dumps(report, indent=2))

    result = session(base, game, series / "failing", packages, failing)
    expect("stopped", [name for name, _ in result["stopped"]], ["several_a"])
    save("failing", result)
    for name, switches, line in (
        ("off", "mod.several_b:false\n", "hi a c"),
        ("on-again", "mod.several_b:true\n", "hi a b c"),
    ):

        def switched(call, shot):
            expect(f"several_b {name}", heard(call, "hi"), line)
            mods_page(call, shot, "several_b", "mods")

        result = session(base, game, series / name, packages, switched, switches)
        expect("stopped", result["stopped"], [])
        save(name, result)
    print("passed", flush=True)


if __name__ == "__main__":
    main()
