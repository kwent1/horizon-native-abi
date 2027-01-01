"""Build the exact-SDK control and audit paired existing-API batch-crossing CSV."""
import argparse
from contextlib import contextmanager
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import random
import statistics
import subprocess
import tempfile

WIDTHS = (1, 8, 32, 64)
ROUTES = ("rust_singleton", "rust_batch", "abi_singleton", "abi_batch")
FIELDS = ("mode", "columns", "block", "order", "route", "iterations", "ns_per_hook",
          "host_calls", "abi_crossings", "host_allocations", "guest_allocations")
MASK = (1 << 64) - 1
ROOT = Path(__file__).resolve().parents[2]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def artifact_events(events):
    return [row for line in events.read_text(encoding="utf-8-sig").splitlines()
            if line.strip().startswith("{")
            and (row := json.loads(line)).get("reason") == "compiler-artifact"]


def build_pinned(events, output, smoke=False, target=None):
    """Use the actual host build's Rust dependency artifact, not a separately resolved SDK."""
    artifacts = artifact_events(events)
    sdk, = [Path(name) for row in artifacts if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    host, = [Path(row["executable"]) for row in artifacts
             if row["target"]["name"] == "batch_crossing" and row.get("executable")]
    dirs = sorted({str(Path(name).parent) for row in artifacts for name in row["filenames"]
                   if name.endswith((".rlib", ".dll", ".so", ".dylib"))})
    src = ROOT / "crates/horizon-mod-native-bridge/examples/batch_crossing_pinned.rs"
    output = output.resolve()
    output.parent.mkdir(exist_ok=True, parents=True)
    args = ["--edition=2024", "-Zthreads=1", "-Cprefer-dynamic=no"]
    if target is not None:
        args += ["--target=" + target]
    if smoke:
        # The smoke is untimed and only looks up four named entrypoints.
        # Exporting the transitive SDK from a Rust dylib can overflow MSVC's
        # import-library limit. Keep the exact Rust ABI and SDK, limit exports.
        args += ["--crate-type=cdylib", "-Copt-level=0", "-Cdebuginfo=0"]
    else:
        args += ["--crate-type=dylib", "-Copt-level=3", "-Clto=thin",
                 "-Ccodegen-units=1", "-Zdylib-lto"]
    args += ["--extern", "mod_api=" + str(sdk)]
    args += ["-Ldependency=" + directory for directory in dirs]
    args += [str(src), "-o", str(output)]
    response = output.with_suffix(".rsp")
    response.write_text("\n".join(args) + "\n", encoding="utf-8")
    host_digest, sdk_digest = sha256(host), sha256(sdk)
    subprocess.run(["rustc", "@" + str(response)], check=True, cwd=ROOT,
                   env=dict(os.environ, RUSTC_BOOTSTRAP="1"))
    if host_digest != sha256(host) or sdk_digest != sha256(sdk):
        raise ValueError("host or SDK artifact changed while building pinned probe")
    receipt = {"mode": "smoke" if smoke else "release", "host_sha256": host_digest,
               "sdk_sha256": sdk_digest, "pinned_sha256": sha256(output),
               "rustc": subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True).strip()}
    output.with_suffix(".json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(receipt, indent=2))
    return receipt


def checkout_context():
    """The timing artifacts must come from one clean, pinned native revision."""
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()

    if git("status", "--porcelain", "--untracked-files=no"):
        raise ValueError("benchmark requires a clean tracked checkout")
    rustc = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True).strip()
    target, = [line.removeprefix("host: ") for line in rustc.splitlines()
               if line.startswith("host: ")]
    return {"revision": git("rev-parse", "HEAD"), "rustc": rustc, "target": target}


def inside(work, path):
    path = path.resolve(strict=True)
    if not path.is_relative_to(work):
        raise ValueError("artifact escapes the study directory")
    return path


def library_suffix(target):
    return ".dll" if "windows" in target else ".dylib" if "apple" in target else ".so"


def study_artifacts(work, context, mode):
    """Reconstruct paths from the two recorded Cargo builds, not caller-supplied DLLs."""
    if mode not in ("smoke", "release"):
        raise ValueError("invalid build mode")
    target = context["target"]
    suffix = library_suffix(target)
    profile = "debug" if mode == "smoke" else "release"
    target_dir = work / "target" / target / profile
    guest_events, host_events = work / "guest-events.jsonl", work / "host-events.jsonl"
    guest_rows, host_rows = artifact_events(guest_events), artifact_events(host_events)

    def checked(row, candidate):
        profile_data = row["profile"]
        if (profile_data["debug_assertions"] != (mode == "smoke")
                or mode == "release" and profile_data["opt_level"] != "3"):
            raise ValueError("Cargo artifact has the wrong optimization/debug profile")
        path = inside(work, Path(candidate))
        if not path.is_relative_to(target_dir):
            raise ValueError("Cargo artifact has the wrong target/profile directory")
        return path

    guest, = [checked(row, name) for row in guest_rows
              if row["target"]["name"] == "batch_crossing_probe"
              for name in row["filenames"] if name.endswith(suffix)]
    host, = [checked(row, row["executable"]) for row in host_rows
             if row["target"]["name"] == "batch_crossing" and row.get("executable")]
    sdk, = [checked(row, name) for row in host_rows if row["target"]["name"] == "mod_api"
            for name in row["filenames"] if name.endswith(".rlib")]
    return {"guest_events": guest_events, "host_events": host_events,
            "guest": guest, "host": host, "sdk": sdk,
            "pinned": host.parent / ("exact-batch" + suffix)}


def study_receipt(work, context, mode):
    artifacts = study_artifacts(work, context, mode)
    return {"schema": 1, **context, "mode": mode,
            "artifacts": {key: {"path": str(inside(work, path).relative_to(work)),
                                "sha256": sha256(path)}
                          for key, path in artifacts.items()}}


def study_directory(work):
    """Do not follow a caller's symlink/junction into another study."""
    absolute = work.absolute()
    resolved = absolute.resolve()
    if resolved != absolute:
        raise ValueError("study directory must be a canonical path, not a symlink or alias")
    return resolved


def incomplete_tree(work):
    """Check the entire trusted cache tree before Cargo can reuse it."""
    pending = [work]
    while pending:
        directory = pending.pop()
        for path in directory.iterdir():
            if (path.is_symlink() or getattr(path, "is_junction", lambda: False)()
                    or path.resolve(strict=True) != path):
                raise ValueError("incomplete study contains a symlink, junction or path escape")
            if path.is_dir():
                pending.append(path)
            elif not path.is_file():
                raise ValueError("incomplete study contains a non-regular file")


def resume_entries(work, intent):
    if not work.is_dir():
        raise ValueError("resume requires an existing incomplete study")
    entries = {path.name: path for path in work.iterdir()}
    if entries.keys() & {"study.json", "raw.csv", "raw.incomplete.csv", "run.json"}:
        raise ValueError("cannot resume a sealed study or one with attempted results")
    allowed = {"target", "preparing.json", "guest-events.jsonl", "host-events.jsonl",
               "incomplete-history", ".prepare.lock"}
    if entries.keys() - allowed:
        raise ValueError("not an isolated incomplete study directory")
    for path in entries.values():
        if path.is_symlink() or path.resolve(strict=True) != path:
            raise ValueError("incomplete study contains a symlink, junction or path escape")
    for name in ("target", "incomplete-history"):
        if name in entries and not entries[name].is_dir():
            raise ValueError("invalid incomplete study directory layout")
    for name in ("preparing.json", "guest-events.jsonl", "host-events.jsonl", ".prepare.lock"):
        if name in entries and not entries[name].is_file():
            raise ValueError("invalid incomplete study event/intent file")
    if "preparing.json" in entries:
        if json.loads(entries["preparing.json"].read_text(encoding="utf-8")) != intent:
            raise ValueError("incomplete study revision, compiler, target or profile differs")
    elif "target" not in entries or not entries.keys() & {
            "guest-events.jsonl", "host-events.jsonl", "incomplete-history"}:
        raise ValueError("no evidence of an interrupted preparation")
    return entries


@contextmanager
def preparation_lock(work):
    """Prevent two preparations archiving or writing each other's streams."""
    path = work / ".prepare.lock"
    if path.is_symlink() or (path.exists() and
                             (path.resolve(strict=True) != path or not path.is_file())):
        raise ValueError("invalid preparation lock path")
    # An OS-held lock, unlike a PID or exclusive-create sentinel, is released
    # even when the owner is interrupted. Never delete the stable lock inode.
    with path.open("a+b") as stream:
        try:
            if os.name == "nt":
                import msvcrt
                if not stream.tell():
                    stream.write(b"\0")
                    stream.flush()
                stream.seek(0)
                msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise ValueError("another preparation is active in this study") from error
        yield


def start_attempt(work, intent, resume):
    """Preserve interrupted evidence; only Cargo gets to reuse its normal cache."""
    if resume:
        entries = resume_entries(work, intent)
        incomplete_tree(work)
        # Older interrupted directories have no intent marker. Their old event
        # streams are never parsed as build evidence; Cargo alone verifies and
        # reuses its ordinary target cache under the NEW pinned context.
        prior = [entries[name] for name in ("preparing.json", "guest-events.jsonl",
                                           "host-events.jsonl") if name in entries]
        target = intent["target"]
        profile = "debug" if intent["mode"] == "smoke" else "release"
        examples = work / "target" / target / profile / "examples"
        for candidate in examples.glob("exact-batch.*"):
            if not candidate.is_file():
                raise ValueError("invalid interrupted pinned artifact")
            prior.append(candidate)
        history = work / "incomplete-history"
        history.mkdir(exist_ok=True)
        archive = Path(tempfile.mkdtemp(prefix="attempt-", dir=history))
        for path in prior:
            path.rename(archive / path.name)
        print("Archived incomplete evidence; rerunning both Cargo builds")
    with (work / "preparing.json").open("x", encoding="utf-8") as stream:
        json.dump(intent, stream, indent=2)
        stream.write("\n")


def prepare(work, smoke=False, resume=False):
    """Build both images and the exact control ourselves at one native revision."""
    work = study_directory(work)
    context = checkout_context()
    # Do not let an external wrapper/compiler or profile override diverge from
    # the direct rustc invocation used for the exact-SDK Rust control.
    if any(name in os.environ for name in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER")) or any(
            name.startswith("CARGO_PROFILE_") for name in os.environ):
        raise ValueError("remove custom compiler/wrapper/profile overrides before preparing")
    mode = "smoke" if smoke else "release"
    intent = {"schema": 1, **context, "mode": mode}
    if resume:
        # Reject unrelated/sealed directories before even creating a lock file,
        # and recheck under the lock before archiving any interrupted logs.
        resume_entries(work, intent)
    else:
        work.mkdir(parents=True, exist_ok=False)
    with preparation_lock(work):
        start_attempt(work, intent, resume)
        build_attempt(work, context, mode, smoke)


def build_attempt(work, context, mode, smoke):
    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target"),
               CARGO_BUILD_JOBS="1", RUSTFLAGS="-Zthreads=1",
               RUSTC="rustc", RUSTC_WRAPPER="", RUSTC_WORKSPACE_WRAPPER="")
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    common = ["cargo", "build", "--locked", "-p", "horizon-mod-native-bridge",
              "--target", context["target"], "--message-format=json-render-diagnostics"]
    if not smoke:
        common.append("--release")
    for feature, example in (("guest", "batch_crossing_probe"), ("host", "batch_crossing")):
        with (work / (feature + "-events.jsonl")).open("xb") as stream:
            subprocess.run([*common, "--features", feature, "--example", example],
                           cwd=ROOT, env=env, stdout=stream, check=True)
    artifacts = study_artifacts(work, context, mode)
    before = {key: sha256(path) for key, path in artifacts.items() if key != "pinned"}
    pinned_receipt = build_pinned(artifacts["host_events"], artifacts["pinned"], smoke,
                                  context["target"])
    receipt = study_receipt(work, context, mode)
    if (checkout_context() != context or any(receipt["artifacts"][key]["sha256"] != digest
                                             for key, digest in before.items())
            or receipt["artifacts"]["pinned"]["sha256"] != pinned_receipt["pinned_sha256"]
            or pinned_receipt["host_sha256"] != before["host"]
            or pinned_receipt["sdk_sha256"] != before["sdk"]
            or pinned_receipt["rustc"] != context["rustc"]):
        raise ValueError("revision, toolchain or Cargo artifacts changed while preparing")
    with (work / "study.json").open("x", encoding="utf-8") as stream:
        json.dump(receipt, stream, indent=2)
        stream.write("\n")
    print("Prepared trusted local artifacts for", context["revision"], mode)


def validate_study(work):
    receipt = json.loads((work / "study.json").read_text(encoding="utf-8"))
    if receipt != study_receipt(work, checkout_context(), receipt["mode"]):
        raise ValueError("study revision, target, toolchain or artifact digest mismatch")
    return receipt


def run_study(work):
    work = work.resolve()
    receipt = validate_study(work)
    study_digest = sha256(work / "study.json")
    if (work / "raw.csv").exists() or (work / "run.json").exists():
        raise ValueError("study already ran; use a new directory for another study")
    artifacts = receipt["artifacts"]
    args = [str(work / artifacts["host"]["path"])]
    for role in ("guest", "pinned"):
        args += [str(work / artifacts[role]["path"]), artifacts[role]["sha256"]]
    if receipt["mode"] == "smoke":
        args.append("--smoke")
    pending = work / "raw.incomplete.csv"
    with pending.open("xb") as stream:
        subprocess.run(args, cwd=work, stdout=stream, check=True)
    if (read_csv(pending)[0] != receipt["mode"] or validate_study(work) != receipt
            or sha256(work / "study.json") != study_digest):
        raise ValueError("study mode or artifacts changed during execution")
    raw = work / "raw.csv"
    pending.rename(raw)
    (work / "run.json").write_text(json.dumps({"study_sha256": study_digest,
                                              "raw_sha256": sha256(raw)}, indent=2) + "\n",
                                   encoding="utf-8")
    print("Verified and recorded", receipt["mode"], "study")


def analyze_study(work):
    work = work.resolve()
    receipt = validate_study(work)
    raw = work / "raw.csv"
    run = json.loads((work / "run.json").read_text(encoding="utf-8"))
    if (run != {"study_sha256": sha256(work / "study.json"), "raw_sha256": sha256(raw)}
            or read_csv(raw)[0] != receipt["mode"]):
        raise ValueError("raw results do not match the verified study run")
    analyze(raw)


def schedule(blocks):
    """Replay the Rust generator's fixed-seed shuffled/reversed order."""
    seed = 716243
    for n in WIDTHS:
        for block in range(blocks):
            if block % 2 == 0:
                order = list(ROUTES)
                for i in (3, 2, 1):
                    seed ^= (seed << 13) & MASK
                    seed ^= seed >> 7
                    seed ^= (seed << 17) & MASK
                    j = seed % (i + 1)
                    order[i], order[j] = order[j], order[i]
            else:
                order.reverse()
            for pos, route in enumerate(order):
                yield n, block, pos, route


def read_csv(path):
    with path.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.DictReader(stream)
        if tuple(reader.fieldnames or ()) != FIELDS:
            raise ValueError("unexpected benchmark CSV header")
        rows = list(reader)
    modes = {row["mode"] for row in rows}
    if modes not in ({"smoke"}, {"release"}):
        raise ValueError("empty CSV or mixed/unknown modes")
    mode = modes.pop()
    blocks = 4 if mode == "smoke" else 32
    expected = list(schedule(blocks))
    if len(rows) != len(expected):
        raise ValueError("incomplete benchmark CSV")
    grouped = {n: [dict() for _ in range(blocks)] for n in WIDTHS}
    for row, (n, block, pos, route) in zip(rows, expected):
        if None in row or any(value is None for value in row.values()) or (int(row["columns"]), int(row["block"]),
                           int(row["order"]), row["route"]) != (n, block, pos, route):
            raise ValueError("CSV order differs from randomized paired schedule")
        iterations = int(row["iterations"])
        ns = float(row["ns_per_hook"])
        if iterations != (4 if mode == "smoke" else 65536 // n) or not math.isfinite(ns) or ns <= 0:
            raise ValueError("invalid duration or unequal work")
        singleton = route.endswith("_singleton")
        calls = iterations * (n if singleton else 1)
        if int(row["host_calls"]) != calls or int(row["abi_crossings"]) != (calls if route.startswith("abi_") else 0):
            raise ValueError("host-call/ABI-crossing count differs from the workload")
        host, guest = int(row["host_allocations"]), int(row["guest_allocations"])
        if host < 0 or guest < 0:
            raise ValueError("allocation counters must be nonnegative")
        grouped[n][block][route] = (ns, iterations, calls, host, guest)
    return mode, grouped


def bootstrap(values, seed=716243):
    """Paired 95% percentile bootstrap, resampling entire order-reversed cycles."""
    if len(values) < 4 or len(values) % 2:
        raise ValueError("at least two complete block pairs required")
    cycles = list(zip(values[::2], values[1::2]))
    rng = random.Random(seed)
    medians = sorted(statistics.median([v for cycle in rng.choices(cycles, k=len(cycles))
                                        for v in cycle]) for _ in range(10_000))
    return statistics.median(values), medians[249], medians[9749]


def analyze(path):
    mode, groups = read_csv(path)
    if mode == "smoke":
        print("Smoke: 64 rows, exact order, workload, crossing and allocation counters validated; no timing claim.")
        return
    print("Release: ns per hook (block-level), allocations per hook, paired 95% bootstrap intervals")
    for width, pairs in groups.items():
        print(f"\ncolumns={width}, {len(pairs)} paired blocks")
        for route in ROUTES:
            ns, iterations, calls, host, guest = zip(*(pair[route] for pair in pairs))
            print(f"  {route}: p50 {statistics.median(ns):.3f} ns, "
                  f"p95 {statistics.quantiles(ns, n=20, method='inclusive')[18]:.3f} ns, "
                  f"host calls/hook={sum(calls)/sum(iterations):g}, "
                  f"host alloc/hook={sum(host)/sum(iterations):g}, guest alloc/hook={sum(guest)/sum(iterations):g}")
        for name, before, after in (("Rust batching", "rust_singleton", "rust_batch"),
                                    ("ABI batching", "abi_singleton", "abi_batch"),
                                    ("ABI vs Rust singleton", "rust_singleton", "abi_singleton"),
                                    ("ABI vs Rust batch", "rust_batch", "abi_batch")):
            delta = bootstrap([pair[after][0] - pair[before][0] for pair in pairs])
            ratio = tuple(math.exp(x) for x in bootstrap([math.log(pair[before][0]) - math.log(pair[after][0])
                                                         for pair in pairs]))
            print(f"  {name}: delta ns {delta[0]:.3f} [{delta[1]:.3f}, {delta[2]:.3f}]; "
                  f"speedup {ratio[0]:.3f}x [{ratio[1]:.3f}, {ratio[2]:.3f}]")
    print("Fixture transport/dispatch cost only; no game simulation, rendering, FPS, or portability claim.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("prepare")
    build.add_argument("work", type=Path)
    build.add_argument("--smoke", action="store_true")
    build.add_argument("--resume", action="store_true",
                       help="retry only an incomplete preparation using the existing Cargo cache")
    run = commands.add_parser("run")
    run.add_argument("work", type=Path)
    audit = commands.add_parser("analyze")
    audit.add_argument("work", type=Path)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.work, args.smoke, args.resume)
    elif args.command == "run":
        run_study(args.work)
    else:
        analyze_study(args.work)


if __name__ == "__main__":
    main()
