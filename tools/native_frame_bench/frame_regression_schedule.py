"""Read-only weekly frame plan. Never checks out or executes either revision.

The caller authenticates the fork, main/schedule event and its exact checkout,
and supplies one execution-clock instant. Only commit objects, not worktree
files or moving refs, determine this selection. A skip is NOT a benchmark.
"""
from dataclasses import dataclass
from datetime import datetime, timezone
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tomllib


WEEK = 7 * 24 * 60 * 60
MAX_COMMITS = 50_000  # Bound Git output/work; do not silently assume history ends here.
SHA = re.compile(r'[0-9a-f]{40}')
RUST = 'tools/ci/rust-version'
LOCK = 'research-lock.json'
MANIFEST = 'crates/horizon-mod-native-bridge/examples/shared/package.toml'
PROBE = 'crates/horizon-mod-native-bridge/examples/package_probe.rs'
WITNESS = 'tools/native_frame_bench/frame_witness.rs'
GAME_CARGO = 'crates/horizon-game/Cargo.toml'
PREP_CARGO = 'crates/horizon-prepare/Cargo.toml'
PACK_CARGO = 'crates/cargo-horizon-mod/Cargo.toml'
GUEST_CARGO = 'crates/horizon-mod-native-bridge/Cargo.toml'

# Default is MEASURE, not "only Rust". The release game, preparer and guest
# packer read Cargo configs/locks, build.rs inputs, patched crates, generated
# API data in tools/layering, assets and Java exporters under mods/.../test.
# docs/modding/examples is a Cargo workspace member, not just prose. The
# other Markdown embeds under docs/ catalogued in tools/ci/rust_changes.py
# (anticheat.md, play-with-friends.md) occur only in cfg(test) modules.
DOC_INPUTS = ('docs/modding/examples',)
# These are not build inputs of the two release games. Both use ONE guest
# package: the stock example body is replaced with the same reviewed witness;
# the measurement controller and its tests also come only from the control SHA.
NOT_INPUT = (
    'README.md', 'TODO.md', 'CONTRIBUTING.md', 'GOVERNANCE.md', 'AGENTS.md', 'CLAUDE.md',
    '.github/pull_request_template.md', PROBE, WITNESS,
    'tools/native_frame_bench/frame_regression.py', 'tools/native_frame_bench/frame_regression_ci.py',
    'tools/native_frame_bench/frame_regression_schedule.py', 'tools/native_frame_bench/bundle.py',
    'tools/native_frame_bench/run.py', 'tools/native_frame_bench/run.ps1',
    'tools/native_frame_bench/two_builds.py', 'tools/native_frame_bench/replay_change.py',
    'tools/native_abi_mac_inputs.py', 'tools/native_abi_game_smoke.py',
    'tools/prepare_output.py', 'tools/shader_scenes/compare.py',
)
NOT_INPUT_GLOBS = (
    'docs/**/*.md', 'prototype/*.md', 'prototype/*.csv', 'prototype/*.tsv',
    '.github/workflows/*.yml', '.github/workflows/*.yaml',
    'tests/test_*.py', 'tools/test_*.py', 'tools/native_frame_bench/test_*.py',
    'tools/native_frame_bench/*.md',
)


class Invalid(ValueError):
    """Invalid/unavailable history, not a comparison or a performance verdict."""


@dataclass(frozen=True)
class WeeklySelection:
    status: str
    before: str | None
    head: str
    reason: str


def _git(repo, *args, changed=False):
    # Never consult ambient Git object/ref overrides or fetch a missing object
    # from a promisor remote. No hooks, filters, pager, network or git replace/
    # graft histories are needed to read these immutable objects.
    env = dict(PATH=os.environ.get('PATH', os.defpath), LC_ALL='C',
               GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
               GIT_GRAFT_FILE=os.devnull, GIT_NO_LAZY_FETCH='1', GIT_ALLOW_PROTOCOL='',
               GIT_TERMINAL_PROMPT='0', GIT_OPTIONAL_LOCKS='0')
    try:
        proc = subprocess.run(['git', '--no-pager', '--no-replace-objects', '-C', str(repo),
                               '-c', 'core.hooksPath=' + os.devnull, *args],
                              env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, timeout=30, check=False)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise Invalid('weekly Git history unavailable') from error
    if proc.returncode == 0 or (changed and proc.returncode == 1):
        return bool(proc.returncode) if changed else proc.stdout
    raise Invalid('weekly Git history unavailable')


def _baseline(repo, head, cutoff):
    if _git(repo, 'rev-parse', '--is-shallow-repository').strip() != b'false':
        raise Invalid('weekly history must not be shallow')
    if _git(repo, 'cat-file', '-t', head).strip() != b'commit':
        raise Invalid('weekly head must be an exact commit')
    # Do NOT use --before/--since: date pruning is unsafe for non-monotonic
    # commit dates. When following only the first parent, Git walks the chain in
    # ancestry order; select the first qualifying committer (not author) time.
    rows = _git(repo, 'rev-list', '--first-parent', '--timestamp', f'--max-count={MAX_COMMITS + 1}',
                head, '--').splitlines()
    if not rows or not rows[0].endswith(b' ' + head.encode('ascii')):
        raise Invalid('weekly history did not start at the event commit')
    for row in rows[:MAX_COMMITS]:
        fields = re.fullmatch(rb'(-?[0-9]{1,20}) ([0-9a-f]{40})', row)
        if not fields:
            raise Invalid('invalid weekly first-parent history')
        if int(fields[1]) <= cutoff:
            return fields[2].decode('ascii')
    if len(rows) > MAX_COMMITS:
        raise Invalid('weekly first-parent search exceeded its limit')
    return None


def _changed(repo, before, head, *paths):
    # Tree-to-tree, not the union of commits. With rename detection off, moving
    # a game file to a documentation path still changes its old (game) path.
    # A quiet diff bounds output even for huge histories or strange path names.
    return _git(repo, 'diff-tree', '-r', '--quiet', '--no-ext-diff', '--no-textconv', '--no-renames',
                '--no-relative', '--ignore-submodules=none', before, head, '--', *paths, changed=True)


def _game_changes(repo, before, head):
    return (_changed(repo, before, head, *(':(top,literal)' + path for path in DOC_INPUTS))
            or _changed(repo, before, head, *(':(top,literal,exclude)' + path for path in NOT_INPUT),
                        *(':(top,glob,exclude)' + path for path in NOT_INPUT_GLOBS)))


def _blobs(repo, rev, paths):
    # Exactly the named entries, never recursively enumerate a directory or
    # follow a symlink. Get object sizes BEFORE reading small text pins.
    raw = _git(repo, 'ls-tree', '--full-tree', '-lz', rev, '--', *paths)
    if raw and not raw.endswith(b'\0'):
        raise Invalid('incomplete weekly pin tree')
    names = {path.encode('ascii') for path in paths}
    blobs = {}
    for record in raw.split(b'\0')[:-1]:
        meta, _, name = record.partition(b'\t')
        fields = meta.split()
        if name not in names or len(fields) != 4:
            raise Invalid('unexpected weekly pin tree')
        mode, kind, oid, size = fields
        if kind == b'blob' and mode in (b'100644', b'100755'):
            if not re.fullmatch(rb'[0-9a-f]{40}', oid) or not size.isdigit():
                raise Invalid('unavailable weekly pin blob')
            blobs[name.decode('ascii')] = (oid.decode('ascii'), int(size))
    return blobs


def _pin_bytes(repo, blobs, path, limit):
    oid, size = blobs[path]
    if not 0 < size <= limit:
        raise ValueError('invalid pin length')
    data = _git(repo, 'cat-file', 'blob', oid)
    if len(data) != size:
        raise Invalid('incomplete weekly pin blob')
    return data


def _unique_keys(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError('duplicate pin key')
    return result


def _bad_json_constant(_):
    raise ValueError('nonfinite pin value')


def _pins(repo, blobs):
    rust = _pin_bytes(repo, blobs, RUST, 128).decode('ascii').strip()
    if not re.fullmatch(r'[0-9]+(?:\.[0-9]+){2}', rust):
        raise ValueError('invalid Rust pin')
    lock = json.loads(_pin_bytes(repo, blobs, LOCK, 65_536).decode('utf-8'),
                      object_pairs_hook=_unique_keys, parse_constant=_bad_json_constant)['minecraft']
    # Same release/version/hash constraints as tools/native_abi_mac_inputs.py.
    if (not isinstance(lock, dict) or type(lock['java_major']) is not int or not 1 <= lock['java_major'] <= 99
            or not re.fullmatch(r'[0-9]+(?:\.[0-9]+)+', lock['version'])
            or any(not SHA.fullmatch(lock[key]) for key in ('manifest_sha1', 'client_sha1', 'server_sha1'))):
        raise ValueError('invalid game pin')
    manifest, size = blobs[MANIFEST]
    if not 0 < size <= 65_536:
        raise ValueError('invalid stock manifest length')
    # Compare the entire minecraft object, preserving types; key order and
    # other research programs' metadata are not changes of game input pins.
    return rust, json.dumps(lock, sort_keys=True, allow_nan=False), manifest


def _has_feature(package, name):
    # An optional dependency (including a target-specific one) can supply
    # the implicit feature. This preflight is not a Cargo dependency resolver.
    features = package.get('features', {})
    if not isinstance(features, dict):
        return False
    if name in features:
        return isinstance(features[name], list) and all(isinstance(value, str) for value in features[name])
    targets = package.get('target', {})
    if not isinstance(targets, dict):
        return False
    for scope in (package, *targets.values()):
        if isinstance(scope, dict):
            for group in ('dependencies', 'build-dependencies'):
                deps = scope.get(group, {})
                dep = deps.get(name) if isinstance(deps, dict) else None
                if isinstance(dep, dict) and dep.get('optional') is True:
                    return not any(isinstance(value, list) and 'dep:' + name in value for value in features.values())
    return False


def _targets(repo, rev, guest):
    # Check the minimum manifest contract of the actual four cargo -p commands.
    # Do NOT compare entire manifests/workspace dependency graphs between arms:
    # ordinary build changes are precisely what a weekly comparison should see.
    paths = (GAME_CARGO, PREP_CARGO, PACK_CARGO, GUEST_CARGO) if guest else (GAME_CARGO, PREP_CARGO)
    blobs = _blobs(repo, rev, paths)
    packages = {}
    for path in paths:
        package = tomllib.loads(_pin_bytes(repo, blobs, path, 262_144).decode('utf-8'))
        if package['package']['name'] != path.split('/')[1]:
            return False
        packages[path] = package
    if not _has_feature(packages[GAME_CARGO], 'generated-native'):
        return False
    if not guest:
        return True
    bridge = packages[GUEST_CARGO]
    # An arbitrary auto-discovered example defaults to a binary, not the
    # libpackage_probe.dylib built from our single permitted source overlay.
    return _has_feature(bridge, 'guest') and any(
        isinstance(target, dict) and target.get('name') == 'package_probe'
        and isinstance(target.get('crate-type'), list) and 'cdylib' in target['crate-type']
        and PurePosixPath(target.get('path', 'examples/package_probe.rs')) == PurePosixPath('examples/package_probe.rs')
        for target in bridge.get('example', []))


def _comparable(repo, before, head):
    old = _blobs(repo, before, (RUST, LOCK, MANIFEST, PROBE))
    new = _blobs(repo, head, (RUST, LOCK, MANIFEST, WITNESS))
    try:
        # No historical copy of the new CI workflow/witness is required. The
        # BEFORE guest must accept an actual replacement; the driver separately
        # verifies the HEAD witness against its reviewed SHA-256 before building.
        return (old[PROBE][0] != new[WITNESS][0] and 0 < new[WITNESS][1] <= 262_144
                and _pins(repo, old) == _pins(repo, new)
                and _targets(repo, before, guest=True) and _targets(repo, head, guest=False))
    except Invalid:
        raise
    except (KeyError, TypeError, ValueError, RecursionError):
        return False  # Valid history, but missing/malformed/incompatible inputs.


def select(repo: Path, head: str, now_utc: datetime) -> WeeklySelection:
    """Plan only: compare | skip_no_baseline | skip_no_game_change | skip_not_comparable."""
    if not isinstance(head, str) or not SHA.fullmatch(head):
        raise Invalid('weekly head must be a full lowercase commit SHA')
    if not isinstance(now_utc, datetime) or now_utc.utcoffset() is None:
        raise Invalid('weekly clock must be timezone-aware')
    delta = now_utc - datetime(1970, 1, 1, tzinfo=timezone.utc)
    cutoff = delta.days * 86_400 + delta.seconds - WEEK
    before = _baseline(repo, head, cutoff)
    if before is None:
        return WeeklySelection('skip_no_baseline', None, head, 'no_baseline')
    if before == head or not _game_changes(repo, before, head):
        return WeeklySelection('skip_no_game_change', before, head, 'no_game_change')
    if not _comparable(repo, before, head):
        return WeeklySelection('skip_not_comparable', before, head, 'incompatible_pins')
    return WeeklySelection('compare', before, head, 'game_inputs_changed')
