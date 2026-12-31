#!/usr/bin/env python3
"""Real author-combined mixin acceptance. Build on SDK/launcher of one revision,
then play artifacts on a separate computer without compilers. No game data.
Requires the ready-made positive and negative-policy helpers (see CLI --help).
"""
import argparse
import hashlib
import json
from pathlib import Path, PureWindowsPath
import re
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

if __package__:
    from . import ready_made_check as ready, ready_made_policy_check as policy
else:
    import ready_made_check as ready
    import ready_made_policy_check as policy

require = policy.require
FIRST, SECOND, CRATE = "line_first", "line_group_second", "line_crate"
BODY = "horizon_client::game::startup_progress::ModProgress::new"
HEAD = "horizon_client::game::startup_progress::install"
RETURN = "horizon_client::game::loading_screen::missing_resources"
ROUTES = {"engine": frozenset((FIRST, SECOND)), "registry": frozenset((FIRST, SECOND, CRATE))}
FLAVORS = ("with-source", "without-source")
MARKS = ("ready: member first", "ready: member second")
HEX = re.compile(r"[0-9a-f]{64}")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def make_sources(root, revision):
    """Keep the real owner's five mod projects, adding a second actual body edit.
    The constructor has just one call. Higher then lower priority value helpers
    on the same call are the supported composition used by fn-replace-check/{alpha,beta}.
    Each helper calls its own actual mod library, never just a print in the patch.
    """
    require(re.fullmatch(r"[0-9a-f]{40}", revision), "need the full exact Horizon commit")
    sources = ready.sources(root, revision)
    original = sources / FIRST
    doc = tomllib.loads((original / policy.MANIFEST).read_text(encoding="utf-8"))
    matches = [m for m in doc["native"]["mixin"] if m["target"] == BODY and m["kind"] == "MODIFY_EXPRESSION_VALUE"]
    require(len(matches) == 1, "owner constructor body edit changed")
    m = matches[0]
    require(m["selector"] == "Mutex::default()" and m["require"] == 1 and m["ordinal"] == 0
            and m["bindings"] == [{"name": "value", "ty": "Mutex<State>", "value": "$value"}]
            and "priority" not in m, "owner body selector, value type or priority changed")
    # Do not infer a priority from a parser default. Bind just the original
    # value row in our author copy and check that no other row changed.
    manifest = original / policy.MANIFEST
    line = f'id = {json.dumps(m["id"])}\n'
    text = manifest.read_text(encoding="utf-8")
    require(text.count(line) == 1, "ambiguous original body row")
    text = text.replace(line, line + "priority = 200\n")
    m["priority"] = 200
    require(tomllib.loads(text) == doc, "changed unrelated owner row")
    manifest.write_text(text, encoding="utf-8")
    original_helper = original / m["helper"]
    require(original_helper.is_relative_to(original / "src") and original_helper.is_file(), "missing first helper")
    old = original_helper.read_text(encoding="utf-8")
    needle = '    eprintln!("ready: made inside");'
    require(old.count(needle) == 1, "owner's independent inside marker changed")
    original_helper.write_text(old.replace(needle, '    line_first::group_member();\n' + needle), encoding="utf-8")
    with (original / "src/lib.rs").open("a", encoding="utf-8") as lib:
        lib.write('\npub fn group_member() {\n    eprintln!("ready: member first");\n}\n'
                  "\npub fn group_dependency() -> &'static str { \"second\" }\n")
    second = sources / SECOND
    (second / "src/mixins").mkdir(parents=True)
    cargo = (original / "Cargo.toml").read_text(encoding="utf-8")
    require(cargo.count('name = "line-first"') == 1, "first crate was renamed")
    (second / "Cargo.toml").write_text(cargo.replace('name = "line-first"', 'name = "line-group-second"'),
                                       encoding="utf-8")
    native = doc["native"]
    (second / policy.MANIFEST).write_text(
        f"""id = "{SECOND}"
name = "Combined constructor value"
version = "0.1.0"
authors = []
api = "0.2"
side = "both"
capabilities = ["registries"]
[dependencies]
{FIRST} = "0.1"

[native]
game = {json.dumps(native["game"])}
horizon = {json.dumps(native["horizon"])}
mixins = {json.dumps(native["mixins"])}

[[native.mixin]]
id = "second_value"
target = "{BODY}"
kind = "MODIFY_EXPRESSION_VALUE"
selector = "Mutex::default()"
require = 1
ordinal = 0
priority = 1
helper = "src/mixins/second.rs"
bindings = [{{ name = "value", ty = "Mutex<State>", value = "$value" }}]
""", encoding="utf-8")
    (second / "src/lib.rs").write_text(
        '#[derive(Default)]\nstruct Mod;\n\n#[mod_api::horizon_mod]\nimpl mod_api::Hooks for Mod {}\n\n'
        'pub fn group_member() {\n    eprintln!("ready: member {}", line_first::group_dependency());\n}\n', encoding="utf-8")
    (second / "src/mixins/second.rs").write_text(
        'fn second_value(value: Mutex<State>) -> Mutex<State> {\n'
        '    line_group_second::group_member();\n    value\n}\n', encoding="utf-8")
    # Registry group link order is a total order even when the player's ZIPs are reversed.
    # Its optional edge is absent when that member is disabled; admission, not a
    # resolver error about an unconditionally required crate, then refuses the whole group.
    crate_manifest = sources / CRATE / policy.MANIFEST
    require("dependencies" not in tomllib.loads(crate_manifest.read_text(encoding="utf-8")),
            "owner's Registry fixture gained dependencies")
    with crate_manifest.open("a", encoding="utf-8") as f:
        f.write(f'\n[dependencies]\n{SECOND} = {{ version = "0.1", optional = true }}\n')
    return sources


def observation(output):
    """Capture only the real callbacks/return suffix, never raw paths or game logs."""
    events = re.findall(r"(?m)^ready: (?:head [^\r\n]+|made [^\r\n]+|member [^\r\n]+)", output)
    require([e for e in events if e.startswith("ready: member ")] == list(MARKS),
            "both distinct member callbacks must execute once in priority order")
    require([e for e in events if e.startswith("ready: head ")] ==
            [f"ready: head {name}, dedicated true" for name in ready.STARTS], "changed ordered HEAD callbacks")
    require(ready.MADE == ["high", "inside"] and [e for e in events if e.startswith("ready: made ")] ==
            ["ready: made high, dedicated true", "ready: made inside"],
            "changed owner HEAD/inside callbacks")
    require(events.index(MARKS[0]) < events.index("ready: made inside") < events.index(MARKS[1]),
            "constructor helpers did not compose around the original inside marker")
    # The game emits a multiline message. Bind to its real final sentence so a
    # marker in a crash report or stray diagnostic cannot satisfy the RETURN proof.
    pattern = (r"game files are missing: no horizon-resources\.json in [^\r\n]+\r?\n"
               r"(?:[^\r\n]*\r?\n){0,2}[^\r\n]*, or pass --resources <folder>"
               + re.escape(ready.RESULTS))
    endings = re.findall(pattern + r"(?=\r?$)", output, re.M)
    require(len(endings) == 1, "expected one actual missing-resources message with the ordered RETURN suffix")
    return {"events": events, "return_suffix": ready.RESULTS}


def collect(folder, ids, source):
    paths = {}
    for path in sorted(Path(folder).glob("*.hmod")):
        with zipfile.ZipFile(path) as z:
            files = [i.filename for i in z.infolist() if not i.is_dir()]
            require(len(files) == len(set(files)), "duplicate archive entry")
            require(any(f.startswith("src/") for f in files) == source, "unexpected package source flavor")
            identifier = tomllib.loads(z.read(policy.MANIFEST).decode("utf-8"))["id"]
            require(identifier not in paths, "duplicate package id")
        paths[identifier] = path
    require(set(paths) == set(ids), f"wrong archives in {folder.name}: {sorted(paths)}")
    return paths


def slot(path, revision, target):
    with zipfile.ZipFile(path) as z:
        name = policy.record_name(revision, target)
        require(z.getinfo(name).file_size <= policy.MAX_RECORD, "oversize slot")
        return json.loads(z.read(name))


def group_proof(archives, revision, target, sdk_hash):
    """Read actual v2 member records, hash each physical mod/support/patch image."""
    group = None
    files, descriptors, records = {}, {}, {}
    key_prefix = f"prebuilt/{revision}/{target}/"
    for member, path in archives.items():
        record = slot(path, revision, target)
        records[member] = record
        require((record["version"], record["mod"], record["horizon"], record["target"], record["sdk_sha256"])
                == (2, member, revision, target, sdk_hash), "wrong exact-build group record")
        g = record["group"]
        require(group is None or g == group, "different group records across packages")
        group = g
        with zipfile.ZipFile(path) as z:
            names = [r["file"] for r in record["libraries"]]
            require(len(set(names)) == len(names), "duplicate library image")
            require({n for n in z.namelist() if n.startswith(key_prefix) and not n.endswith("/")}
                    == {key_prefix + n for n in names} | {key_prefix + "build.json"}, "unexpected slot files")
            rows = record["libraries"]
            require([row["role"] for row in rows].count("mod") == 1, "need one actual mod image per member")
            for row in rows:
                name = row["file"]
                require(name and not any(ch in name for ch in ("/", "\\", ":")) and name not in (".", ".."),
                        "invalid image name")
                digest = row["sha256"]
                with z.open(key_prefix + name) as stream:
                    require(hashlib.file_digest(stream, "sha256").hexdigest() == digest, "archive image hash mismatch")
                require(files.setdefault(name, digest) == digest, "same-name image disagrees")
                if row["role"] != "support":
                    require(row["role"] in ("mod", "patch") and name not in descriptors, "duplicate/unknown descriptor")
                    descriptors[name] = {"file": name, "kind": row["role"], "mod": member,
                                         "identity": row["identity"], "sha256": digest}
    require(group and HEX.fullmatch(group["key"]) and HEX.fullmatch(group["commitment"]), "missing group identity")
    plan = group["plan"]
    order = [m["id"] for m in plan["members"]]
    require(len(order) == len(set(order)) and set(order) == set(archives)
            and [m["id"] for m in group["members"]] == order and order[0] == group["owner"],
            "not a single complete ordered group")
    require((plan["horizon"], plan["target"], plan["sdk_sha256"]) == (revision, target, sdk_hash),
            "group and SDK disagree")
    members = {m["id"]: m for m in group["members"]}
    require(all(BODY in members[id]["bodies"] for id in (FIRST, SECOND)),
            "compiler did not attribute the shared body to both members")
    require(HEX.fullmatch(records[FIRST]["link"]) and records[SECOND].get("links", {}).get(FIRST) == records[FIRST]["link"],
            "second body member did not link the actual first mod library")
    if CRATE in archives:
        require(HEX.fullmatch(records[SECOND]["link"]) and records[CRATE].get("links", {}).get(SECOND) == records[SECOND]["link"],
                "Registry member did not link the selected optional group member")
    require({HEAD, RETURN} <= set(members[FIRST]["lines"]) and
            (CRATE not in archives or HEAD in members[CRATE]["lines"]), "missing compiler-attributed HEAD/RETURN targets")
    patch = group["patch"]
    patch_id = "horizon_patch_group_" + group["key"]
    prefix, suffix = (("", ".dll") if "-windows-" in target else
                      ("lib", ".dylib" if target.endswith("-darwin") else ".so"))
    require(patch["file"] == prefix + patch_id + suffix and
            patch["identity"] == f"{revision} {patch_id} 0 {plan['rust']}", "incorrect combined patch identity")
    patches = [d for d in descriptors.values() if d["kind"] == "patch"]
    require(len(patches) == 1 and (patches[0]["file"], patches[0]["mod"], patches[0]["sha256"]) ==
            (patch["file"], group["owner"], patch["sha256"]), "need exactly one physical combined patch")
    owner = records[group["owner"]]
    bodies = {name for m in members.values() for name in m["bodies"]}
    lines = {name for m in members.values() for name in m["lines"]} - bodies
    require(sorted(bodies) == owner.get("patches", []) and sorted(lines) == owner.get("lines", []) and all(not r.get("patches") and not r.get("lines")
            for id, r in records.items() if id != group["owner"]), "wrong group patch ownership")
    require(all(HEX.fullmatch(m["retained_sha256"]) for m in plan["members"]), "missing retained input digests")
    for input_row in plan["members"]:
        id = input_row["id"]
        group_member, record = members[id], records[id]
        require(group_member["link"] == record["link"] == group_member["library"]["sha256"] and HEX.fullmatch(record["link"])
                and group_member.get("links", {}) == record.get("links", {})
                and set(input_row["dependencies"]) == set(record.get("links", {})),
                "group and package dependency links disagree")
        require(group_member["library"]["identity"] == f"{revision} {id} {input_row['version']} {plan['rust']}"
                and [row for row in record["libraries"] if row["role"] == "mod"] == [group_member["library"]]
                and [row for row in record["libraries"] if row["role"] == "support"] == group_member["support"],
                "group and package member images disagree")
    require(patch in owner["libraries"], "patch record and owner descriptor differ")
    return {"key": group["key"], "commitment": group["commitment"], "files": files, "descriptors": descriptors,
            "retained": {m["id"]: m["retained_sha256"] for m in plan["members"]}}


def compiled_route(home, key, wanted, before):
    """Route::name is 'prebuilt' for both routes. Check actual, fresh compiler outputs instead."""
    units = list(set((home / "native/prebuilt-build").glob("group-author-*")) - before)
    require(len(units) == 1, "expected a fresh author home with exactly one group compiler unit")
    unit = units[0]
    direct = unit / f"horizon_patch_group_{key}.rs"
    logs = list(unit.glob("stage-*/cargo-messages.jsonl"))
    if wanted == "engine":
        require(direct.is_file() and direct.stat().st_size > 0 and not logs, "missing direct Engine compile evidence")
    else:
        require(not direct.exists() and len(logs) == 1, "missing genuine Registry compile evidence")
        with logs[0].open(encoding="utf-8") as f:
            targets = {event.get("target", {}).get("name") for line in f
                       if (event := json.loads(line)).get("reason") == "compiler-artifact"}
        require("itoa" in targets, "Registry did not compile the fixture's actual external dependency")


def sdk_identity(sdk):
    record = sdk / "horizon-prebuilt.json"
    info = json.loads(record.read_text(encoding="utf-8"))
    require(info["side"] == "client" and info["target"] == ready.local_sdk_target(), "need matching client SDK")
    return info["commit"], info["target"], sha(record)


def pack(launcher, sdk, out, scratch):
    revision, target, digest = sdk_identity(sdk)
    out.mkdir()
    sources = make_sources(scratch / "projects", revision)
    oracle = ready.Computer(launcher, sdk, scratch / "source-control", rust=True)
    oracle.run("native-build", sources, "--version", ready.VERSION, "--trust-native-code")
    source = observation(oracle.start())
    (out / "oracle.json").write_text(json.dumps({"sdk": digest, "source": source}), encoding="utf-8")
    author = ready.Computer(launcher, sdk, scratch / "author", rust=True)
    for route, members in ROUTES.items():
        projects = scratch / route
        for member in members:
            shutil.copytree(sources / member, projects / member)
        for kind in FLAVORS:
            before = set((author.home / "native/prebuilt-build").glob("group-author-*"))
            folder = out / route / kind
            folder.parent.mkdir(exist_ok=True)
            source = kind == "with-source"
            author.run("native-pack", projects, "--together", "--output", folder, "--version", ready.VERSION,
                       "--trust-native-code", *([] if source else ["--without-source"]))
            proof = group_proof(collect(folder, members, source), revision, target, digest)
            compiled_route(author.home, proof["key"], route, before)
            print(f"checked authentic {route} {kind}: {len(members)} members, one combined patch", flush=True)


def project_folder(archives, root):
    """The positional native-build argument is a folder of projects, not of .hmod ZIPs.
    Stage only the already checked, source-less fixture files in a fresh directory.
    Never use extractall, follow links, or let an archive choose its parent.
    """
    root.mkdir()
    for i, id in enumerate(sorted(archives, reverse=True)):
        require(re.fullmatch(r"[a-z0-9_]+", id), "bad fixture id")
        dest = root / f"{i:03}-{id}"
        dest.mkdir()
        with zipfile.ZipFile(archives[id]) as z:
            names = policy.archive_paths(z)
            require(len(names) <= 4096 and sum(z.getinfo(n).file_size for n in names) <= 1 << 30,
                    "unexpected source-less fixture size")
            require(len({n.casefold() for n in names}) == len(names), "case-colliding fixture paths")
            require(tomllib.loads(z.read(policy.MANIFEST).decode("utf-8"))["id"] == id, "wrong folder manifest")
            for name in names:
                parts = name.split("/")
                require(all(re.fullmatch(r"[A-Za-z0-9_+.-]+", part) and not part.endswith(".")
                            and not PureWindowsPath(part).is_reserved() for part in parts),
                        "nonportable fixture path")
                entry = z.getinfo(name)
                require(((entry.external_attr >> 16) & 0o170000) in (0, 0o100000), "fixture entry is not a regular file")
                path = dest.joinpath(*parts)
                path.parent.mkdir(parents=True, exist_ok=True)
                with z.open(entry) as inp, path.open("xb") as dst:
                    shutil.copyfileobj(inp, dst, policy.COPY_BLOCK)
    return root


def install_selected(player, chosen, disabled, reverse):
    """Stage exact mutated/renamed archives, not the original distribution directory."""
    if reverse:
        require(not disabled and not (player.game_home / "horizon-native-mods").exists()
                and not (player.game_home / "horizon-mods.txt").exists(), "explicit path needs an empty Mods page")
        return project_folder(chosen, player.root / "reverse-projects")
    stage = player.root / "picked"
    stage.mkdir()
    order = sorted(chosen, reverse=reverse)
    for i, id in enumerate(order):
        path = stage / f"{i:03}-{id}.hmod"
        shutil.copy2(chosen[id], path)
        with zipfile.ZipFile(path) as z:
            require(tomllib.loads(z.read(policy.MANIFEST).decode("utf-8"))["id"] == id,
                    "a staged archive carries another manifest id")
    require(set(disabled) <= set(chosen), "cannot disable an absent member")
    require(player.install(stage) == set(chosen), "Mods page did not select every actual archive")
    switches = player.game_home / "horizon-mods.txt"
    enabled = {f"mod.{id}:true" for id in chosen}
    actual = switches.read_text(encoding="utf-8").splitlines()
    require(len(actual) == len(enabled) and set(actual) == enabled, "incorrect installed switches")
    if disabled:
        switches.write_text("".join(f"mod.{id}:{'false' if id in disabled else 'true'}\n"
                                    for id in sorted(chosen)), encoding="utf-8")
    return stage


def ready_runtime(folder, record, sdk, digest):
    path = sdk / "horizon-prebuilt.json"
    require(sha(path) == digest, "SDK manifest changed after author/player identity check")
    info = json.loads(path.read_text(encoding="utf-8"))
    require((record.get("ready_sdk_sha256"), record.get("horizon"), record.get("rust_target"), record.get("target"))
            == (digest, info["commit"], info["target"], "client"), "installed SDK, target, or revision differs")
    name = f"horizon-client{ready.EXE}"
    require(sha(folder / name) == info["files"][f"bin/{name}"], "installed executable is not the SDK runtime")


def absent_images(folder, proof):
    # Shared Rust support DLLs may legitimately be kept by independent v1 mods.
    # No refused member descriptor or combined patch may remain next to the executable.
    require(not any((folder / name).exists() for name in proof["descriptors"])
            and not list(folder.glob("*horizon_patch_group_*")), "refused group left actual mod/patch images")


def installed(folder, record, proof, digest):
    require(record.get("ready_sdk_sha256") == digest and record.get("ready_group_files") == proof["files"]
            and record.get("ready_group_rows") == proof["descriptors"]
            and record.get("ready_group_retained") == proof["retained"], "installed group inventory mismatch")
    require(all(sha(folder / file) == value for file, value in proof["files"].items()),
            "installed bytes differ from the real group packages")
    served = [row for row in record["libraries"] if row["file"] in proof["files"]]
    require(len(served) == len(proof["descriptors"]) and
            {row["file"]: row for row in served} == proof["descriptors"], "wrong actual mod/patch descriptors")
    require([row["kind"] for row in served] == ["mod"] * len(proof["retained"]) + ["patch"],
            "combined patch did not load once after all group mod libraries")


def damaged_package(original, dest, revision, target, defect):
    """Change one input while retaining real member/SDK bytes everywhere else."""
    record_name = policy.record_name(revision, target)
    record = slot(original, revision, target)
    with zipfile.ZipFile(original) as src, zipfile.ZipFile(dest, "x", compression=zipfile.ZIP_DEFLATED) as out:
        require(len(src.namelist()) == len(set(src.namelist())), "duplicate authentic ZIP names")
        edit = {}
        omit = set()
        if defect == "retained":
            edit[policy.MANIFEST] = src.read(policy.MANIFEST) + b"\n# retained input changed\n"
        elif defect == "missing-patch":
            row, entry = policy.library_entry(record, "patch")
            require(entry in src.namelist(), "owner lacks actual patch bytes")
            omit.add(entry)
        elif defect == "duplicate-patch":
            row, _ = policy.library_entry(record, "patch")
            record["libraries"].append(row)
            edit[record_name] = json.dumps(record).encode("utf-8")
        elif defect == "source":
            require("src/lib.rs" in src.namelist(), "need actual published source")
            edit["src/lib.rs"] = src.read("src/lib.rs") + b"\n// source input changed\n"
        else:
            raise ValueError(f"unknown test mutation: {defect}")
        for entry in src.infolist():
            name = entry.filename
            if entry.is_dir() or name in omit:
                continue
            if name in edit:
                out.writestr(name, edit[name])
            else:
                with src.open(entry) as inp, out.open(name, "w") as dst:
                    shutil.copyfileobj(inp, dst, policy.COPY_BLOCK)


def none_installed(code, records, output, reason, sink, caches, trace):
    """Ordinary and strict policy may not build stock when *every* member is refused."""
    lower = output.casefold()
    require(code != 0 and not records, "unusable group published a partial or empty build")
    require(any(all(text.casefold() in line for text in reason) for line in lower.splitlines()),
            "missing specific group refusal diagnostic")
    require("instance was not rebuilt" in lower and "no native mods remain" in lower,
            "all-refused retry did not stop before the stock compiler")
    require(not any(text in lower for text in policy.COMPILE_PROGRESS), "all-refused case attempted compilation")
    require(not sink.attempts and caches == 0 and policy.trace_attempts(trace) == (0, 0),
            "download, compiler or tool cache in all-refused case")
    return {"installed": [], "traced": bool(trace)}


def run_case(name, launcher, sdk, chosen, refused, fragments, *, strict, disabled=(), reverse=False,
             proof, oracle=None, digest=None, strace=None, body_clash=None, all_refused=False, diagnostic=()):
    with tempfile.TemporaryDirectory(prefix="ready-group-player-", ignore_cleanup_errors=True) as home:
        player = ready.Computer(launcher, sdk, Path(home), rust=False)
        folder = install_selected(player, chosen, disabled, reverse)
        # Reverse ordering uses the CLI's explicit, source-less folder path, independent of switches.
        actual = set(chosen) - set(disabled)
        command = [str(launcher), "native-build", *([str(folder)] if reverse else []), "--version", ready.VERSION,
                   "--trust-native-code", *(["--prebuilt-only"] if strict else [])]
        tracefile = player.root / "install.trace"
        with policy.witness() as sink:
            env = player.environment = policy.player_env(player, sink)
            result = subprocess.run([*policy.trace_prefix(strace, tracefile), *command], cwd=player.root, env=env,
                                    text=True, encoding="utf-8", errors="replace", stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, timeout=300)
            output = result.stdout + "\n" + player.log()
            records = policy.state_records(player)
            trace = policy.read_trace(strace, tracefile)
            if all_refused:
                info = none_installed(result.returncode, records, output, fragments, sink,
                                      policy.tool_cache_entries(player, env), trace)
                for version in (player.home / "versions").iterdir():
                    if version.is_dir():
                        absent_images(version, proof)
                print(json.dumps({"test": name, **info}), flush=True)
                return
            if body_clash:
                require(len(records) == 1, "collision lost all unaffected standalone mods")
                refused = {item["id"] for item in records[0].get("left_out", [])}
                require(refused in (set(body_clash), {policy.COLLISION}), "partial collision cohort installed")
            expected = policy.Expected(frozenset(actual - refused), frozenset(refused), fragments,
                                       diagnostic=diagnostic)
            def observe():
                return policy.verify_result(result.returncode, records, output, expected, len(sink.attempts),
                                            policy.tool_cache_entries(player, env), trace)
            observe()
            dest, record = player.played()
            ready_runtime(dest, record, sdk, digest)
            require(record.get("prebuilt_only") is strict, "wrong player policy")
            if not (set(proof["retained"]) & refused):
                installed(dest, record, proof, digest)
            elif refused:
                require(not record.get("ready_group_files") and not record.get("ready_group_rows")
                        and not any("horizon_patch_group_" in r["file"] for r in record["libraries"]),
                        "refused group still installed a group descriptor or image")
                absent_images(dest, proof)
            if oracle:
                game_trace = player.root / "game.trace"
                stdout = player.start(command_prefix=policy.trace_prefix(strace, game_trace))
                output += "\n" + stdout
                observed = observation(stdout)
                require(observed == oracle, "packaged execution disagrees with source-built control")
                trace += policy.read_trace(strace, game_trace)
            evidence = observe()
        print(json.dumps({"test": name, "callbacks": bool(oracle), **evidence}), flush=True)


def play(launcher, sdk, out, standard, collision, foreign, scratch, strace):
    revision, target, digest = sdk_identity(sdk)
    saved = json.loads((out / "oracle.json").read_text(encoding="utf-8"))
    require(saved["sdk"] == digest, "source oracle was from another compiled SDK")
    require(policy.package_id(collision) == policy.COLLISION and
            BODY in policy.read_record(collision, revision, target)["patches"], "need authentic separate body conflict")
    other_digest = json.loads((foreign / "oracle.json").read_text(encoding="utf-8"))["sdk"]
    require(other_digest != digest, "foreign packages must use another target's fresh SDK")
    for route, members in ROUTES.items():
        for flavor in FLAVORS:
            source = flavor == "with-source"
            group = collect(out / route / flavor, members, source)
            regular = collect(standard / flavor, policy.IDS, source)
            proof = group_proof(group, revision, target, digest)
            outsiders = {id: path for id, path in regular.items() if id not in members}
            selected = {**group, **outsiders}
            check = lambda name, chosen, refused, why=(), **opts: run_case(
                f"{route}/{flavor}/{name}", launcher, sdk, chosen, refused, why, proof=proof, digest=digest, strace=strace, **opts)
            check("installed", selected, set(), strict=source, oracle=saved["source"])
            if not source:
                check("explicit-reverse", selected, set(), strict=True, reverse=True,
                      oracle=saved["source"])
            # Every negative must keep every uninvolved v1 package. Normal policy for
            # source-bearing cases also proves no partial compile fallback is taken.
            absent = {id: path for id, path in selected.items() if id != SECOND}
            missing = ("missing or disabled group member", SECOND)
            check("missing", absent, set(members) - {SECOND}, missing, strict=False)
            check("disabled", selected, set(members) - {SECOND}, missing, strict=True, disabled={SECOND})
            if not source:
                foreign_group = collect(foreign / route / flavor, members, source)
                foreign_targets = policy.record_targets(foreign_group[SECOND], revision)
                require(len(foreign_targets) == 1 and target not in foreign_targets,
                        "need the opposite genuine platform group's packages from this commit")
                group_proof(foreign_group, revision, target=next(iter(foreign_targets)), sdk_hash=other_digest)
                check("foreign-member", {**selected, SECOND: foreign_group[SECOND]}, set(members),
                      ("author-combined group", "no checked ready-made group image"), strict=True)
                bad = scratch / f"{route}-digest.hmod"
                policy.digest_mismatch(group[SECOND], bad, revision, target)
                check("stale-member", {**selected, SECOND: bad}, set(members),
                      ("author-combined group", "no checked ready-made group image"), strict=True)
                owner = next(d["mod"] for d in proof["descriptors"].values() if d["kind"] == "patch")
                for defect in ("missing-patch", "duplicate-patch"):
                    bad = scratch / f"{route}-{defect}.hmod"
                    damaged_package(group[owner], bad, revision, target, defect)
                    check(defect, {**selected, owner: bad}, set(members),
                          ("author-combined group", "no checked ready-made group image"), strict=False)
                check("competing-body", {**selected, policy.COLLISION: collision}, set(),
                      ("both change the inside", BODY), strict=True, body_clash=members)
            else:
                only = {id: path for id, path in group.items() if id != SECOND}
                for strict in (False, True):
                    check("all-refused-" + ("strict" if strict else "ordinary"), only, set(only), missing,
                          strict=strict, all_refused=True)
                for defect, why in (("retained", "published files"), ("source", "source has changed")):
                    bad = scratch / f"{route}-{defect}.hmod"
                    damaged_package(group[SECOND], bad, revision, target, defect)
                    check(defect, {**selected, SECOND: bad}, set(members),
                          ("author-combined group", "no checked ready-made group image"), strict=False,
                          diagnostic=(f"{SECOND}: its ready-made build isn't used:", why))
                alt = "registry" if route == "engine" else "engine"
                other = collect(out / alt / flavor, ROUTES[alt], True)
                check("mismatched-member", {**selected, SECOND: other[SECOND]}, set(members),
                      ("author-combined group", "different or missing author-combined group record"), strict=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="part", required=True)
    source = commands.add_parser("sources", help="prepare inspectable author projects; does not compile or claim E2E")
    source.add_argument("revision")
    source.add_argument("destination", type=Path)
    for cmd in ("pack", "play"):
        sub = commands.add_parser(cmd)
        for argument in ("launcher", "sdk", "group_artifacts"):
            sub.add_argument(argument, type=Path)
        if cmd == "play":
            sub.add_argument("standalone_artifacts", type=Path, help="same-run ready_made_check.py pack output")
            sub.add_argument("collision", type=Path, help="same-run Linux/Windows #21 pack-collision package")
            sub.add_argument("foreign_group_artifacts", type=Path, help="opposite-platform group pack from same run")
            sub.add_argument("--strace", type=Path, help="trace install/game child executions and IP connections")
    args = parser.parse_args()
    if args.part == "sources":
        make_sources(args.destination, args.revision)
        print("Prepared the six author projects; no compiled group or game run was tested.")
        return
    with tempfile.TemporaryDirectory(prefix="ready-group-", ignore_cleanup_errors=True) as path:
        base = (args.launcher.resolve(), args.sdk.resolve(), args.group_artifacts.resolve())
        if args.part == "pack":
            pack(*base, Path(path))
        else:
            play(*base, args.standalone_artifacts.resolve(), args.collision.resolve(), args.foreign_group_artifacts.resolve(),
                 Path(path), args.strace)


if __name__ == "__main__":
    try:
        main()
    except (policy.ContractError, OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
        raise SystemExit(f"ready-made group check failed: {error}") from error
