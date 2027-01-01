"""Build and prepare two immutable fork revisions for a private, same-Mac game comparison."""

import argparse
from contextlib import ExitStack, suppress
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[2]
RUST_PIN = 'tools/ci/rust-version'
LOCK = 'research-lock.json'
MANIFEST = 'crates/horizon-mod-native-bridge/examples/shared/package.toml'
PROBE = 'crates/horizon-mod-native-bridge/examples/package_probe.rs'
WITNESS = 'tools/native_frame_bench/frame_witness.rs'
# This standalone, reviewed test-only source is the ONE intentional overlay.
WITNESS_SHA = '60db6c06e375aef0bebad9e5257380129ad38b0d2162347a231aac3cfccf5174'
ORIGIN = 'kwent1/horizon-native-abi'
# Temporary bootstrap: exactly the explicitly approved branch creation, once.
# Remove together with the workflow's push stanza after the trial.
TRIAL_REF = 'refs/heads/astra/frame-regression-trial62'
TRIAL_BASE = '044222c05e4ce91c23653e7528e6ed951228537c'
ZERO_SHA = '0' * 40
SHA = re.compile(r'[0-9a-f]{40}')
DIGEST = re.compile(r'[0-9a-f]{64}')


class Invalid(Exception):
    """Only fixed, path-free diagnostics from this driver go to the workflow log."""


def git(repo, *args, check=True):
    return subprocess.run(['git', '-C', repo, '-c', 'core.hooksPath=/dev/null', *args],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=check)


def ancestor(repo, old, new):
    return git(repo, 'merge-base', '--is-ancestor', old, new, check=False).returncode == 0


def event_revisions(env, event):
    """Normalize only a reviewed manual event or this one branch-creation push.

    Reject updates, deletions, force pushes, rerun attempts, and moving refs.
    A push never accepts manual input SHAs: the immutable event target is after.
    """
    if (env.get('GITHUB_REPOSITORY') != ORIGIN
            or not isinstance(event, dict)
            or not isinstance(event.get('repository'), dict)
            or event['repository'].get('full_name') != ORIGIN):
        raise Invalid('workflow event belongs to the wrong repository')
    sha, ref = env.get('GITHUB_SHA', ''), env.get('GITHUB_REF')
    if not isinstance(sha, str) or not SHA.fullmatch(sha) or sha == ZERO_SHA:
        raise Invalid('expected immutable workflow commit')
    kind = env.get('GITHUB_EVENT_NAME')
    if kind == 'workflow_dispatch' and ref == 'refs/heads/main':
        inputs = event.get('inputs')
        if not isinstance(inputs, dict):
            raise Invalid('manual comparison requires before and after inputs')
        before, after = inputs.get('base_sha'), inputs.get('head_sha')
        main = sha
    elif (kind == 'push' and ref == TRIAL_REF
          and event.get('ref') == TRIAL_REF
          and event.get('created') is True and event.get('deleted') is False
          and event.get('forced') is False and event.get('before') == ZERO_SHA
          and event.get('after') == sha and env.get('GITHUB_RUN_ATTEMPT') == '1'):
        before, after, main = TRIAL_BASE, sha, TRIAL_BASE
    else:
        raise Invalid('workflow event is outside the approved comparison scope')
    if (not all(isinstance(oid, str) and SHA.fullmatch(oid) and oid != ZERO_SHA
                for oid in (before, after, main)) or before == after):
        raise Invalid('expected distinct full reviewed revision SHAs')
    return before, after, main


def event_pins(repo, env):
    try:
        path = Path(env['GITHUB_EVENT_PATH'])
        if not path.is_file() or path.stat().st_size > 8 << 20:
            raise Invalid('invalid workflow event payload')
        event = json.loads(path.read_bytes())
    except (KeyError, ValueError, OSError, RecursionError) as error:
        raise Invalid('invalid workflow event payload') from error
    before, after, main = event_revisions(env, event)
    if git(repo, 'rev-parse', 'HEAD').stdout.strip() != env['GITHUB_SHA'].encode():
        raise Invalid('checkout is not the immutable workflow revision')
    if env['GITHUB_EVENT_NAME'] == 'push':
        tracking = 'refs/remotes/origin/' + TRIAL_REF.removeprefix('refs/heads/')
        if git(repo, 'rev-parse', '--verify', tracking + '^{commit}', check=False).stdout.strip() != after.encode():
            raise Invalid('trial branch no longer points to the reviewed event revision')
    rust, java = plan(repo, before, after, main)
    return {'before': before, 'after': after, 'main': main, 'rust': rust, 'java': java}


def plan(repo, before, after, main):
    """Reject moving refs, inaccessible objects, unrelated sources and incomparable input pins."""
    url = git(repo, 'remote', 'get-url', 'origin').stdout.decode().strip().removesuffix('.git')
    if url not in {f'https://github.com/{ORIGIN}', f'git@github.com:{ORIGIN}',
                   f'ssh://git@github.com/{ORIGIN}'}:
        raise Invalid('expected the kwent1/horizon-native-abi fork')
    for oid in (before, after, main):
        if not SHA.fullmatch(oid) or git(repo, 'rev-parse', '--verify', oid + '^{commit}',
                                        check=False).stdout.strip() != oid.encode():
            raise Invalid('supply full, locally available commit SHAs (no branch, tag or merge-ref fallback)')
    if not ancestor(repo, main, 'refs/remotes/origin/main') or not ancestor(repo, before, main):
        raise Invalid('baseline must be in the pinned fork main history')
    if before == after or not ancestor(repo, before, after):
        raise Invalid('baseline must be a strict ancestor of the candidate')
    astra = git(repo, 'for-each-ref', '--format=%(refname)', '--contains=' + after,
                'refs/remotes/origin/astra/').stdout.strip()
    if not ancestor(repo, after, main) and not astra:
        raise Invalid('candidate must belong to main or an astra/ branch in the same fork')
    try:
        lock = json.loads((repo / LOCK).read_bytes())['minecraft']
        pin = (repo / RUST_PIN).read_text().strip()
        if (type(lock['java_major']) is not int or not 1 <= lock['java_major'] <= 99
                or not re.fullmatch(r'[0-9]+(?:\.[0-9]+){2}', pin)):
            raise Invalid('invalid Rust or JDK pin')
        for rev in (before, after):
            if (json.loads(git(repo, 'show', f'{rev}:{LOCK}').stdout)['minecraft'] != lock
                    or git(repo, 'show', f'{rev}:{RUST_PIN}').stdout.decode().strip() != pin):
                raise Invalid('both revisions must match the trusted game-input and compiler pins')
        # The trusted callback checker recognizes this specific stock package manifest.
        if git(repo, 'show', f'{before}:{MANIFEST}').stdout != (repo / MANIFEST).read_bytes():
            raise Invalid('baseline does not provide the recognized stock probe manifest')
    except (KeyError, ValueError, OSError, subprocess.CalledProcessError) as error:
        raise Invalid('missing or malformed revision pins or baseline probe') from error
    witness_bytes(repo)
    return pin, lock['java_major']


def environment(work, pin):
    # Keep tool installations, never Actions credentials/command files, real game profiles or mod flags.
    keep = ('PATH', 'JAVA_HOME', 'DEVELOPER_DIR', 'SDKROOT', 'SSL_CERT_FILE', 'SSL_CERT_DIR', 'LANG', 'LC_ALL')
    env = {key: os.environ[key] for key in keep if key in os.environ}
    for key, fallback in (('RUSTUP_HOME', '.rustup'), ('CARGO_HOME', '.cargo')):
        env[key] = os.environ.get(key, str(Path.home() / fallback))
    for name in ('HOME', 'TMPDIR', 'HORIZON_HOME', 'HORIZON_LAUNCHER_HOME', 'XDG_DATA_HOME',
                 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME'):
        directory = work / name
        directory.mkdir()
        env[name] = str(directory)
    env.update(RUSTUP_TOOLCHAIN=pin, CARGO_BUILD_JOBS='1', CARGO_INCREMENTAL='0', RUSTFLAGS='-Zthreads=1',
               HORIZON_PREPARE_JOBS='1', HORIZON_TELEMETRY_URL='off', HORIZON_NO_AUDIO='1',
               HORIZON_LAUNCHER_NO_SELF_UPDATE='1', PYTHONDONTWRITEBYTECODE='1')
    return env


def private_run(stage, argv, *, cwd, env, output=False, check=True, timeout=600, stderr=subprocess.DEVNULL):
    # Keep descendants cancellable together; leave diagnostics, tokens and raw game output private.
    with subprocess.Popen(argv, cwd=cwd, env=env, start_new_session=True,
                          stdout=subprocess.PIPE if output else subprocess.DEVNULL, stderr=stderr) as proc:
        try:
            stdout, _ = proc.communicate(timeout=timeout)
        except BaseException as error:
            with suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
            with suppress(subprocess.TimeoutExpired):
                proc.wait(timeout=3)
            with suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
            if isinstance(error, subprocess.TimeoutExpired):
                raise Invalid(stage + ' timed out; no valid comparison') from error
            raise
        if check and proc.returncode != 0:
            raise Invalid(stage + ' failed; no valid comparison')
        return subprocess.CompletedProcess(argv, proc.returncode, stdout)


def witness_bytes(repo):
    path = repo / WITNESS
    if path.is_symlink() or not path.is_file() or path.resolve() != path:
        raise Invalid('missing or invalid trusted flight witness fixture')
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != WITNESS_SHA:
        raise Invalid('flight witness fixture does not match its reviewed source pin')
    return data


def checkout(repo, path, rev, cleanup):
    cleanup.callback(git, repo, 'worktree', 'remove', '--force', str(path), check=False)
    git(repo, 'worktree', 'add', '--detach', '--quiet', str(path), rev)
    if (git(path, 'rev-parse', 'HEAD').stdout.strip() != rev.encode()
            or git(path, 'status', '--porcelain', '--untracked-files=no').stdout.strip()):
        raise Invalid('checkout did not resolve the exact clean requested revision')
    return path


def build(source, side, work, env):
    target = work / 'target'
    target.mkdir()  # Fresh for *each* SHA: not even workspace build.rs output is reused.
    env = dict(env, CARGO_TARGET_DIR=str(target))
    arm = work / side
    arm.mkdir()
    stage = side + ' release build'
    cargo = ['cargo', 'build', '--locked', '--release']
    private_run(stage, [*cargo, '-p', 'horizon-game', '--features', 'generated-native'], cwd=source, env=env, timeout=140 * 60)
    packages = ['-p', 'horizon-prepare'] + (['-p', 'cargo-horizon-mod'] if side == 'before' else [])
    private_run(stage, [*cargo, *packages], cwd=source, env=env, timeout=60 * 60)
    release = target / 'release'
    for binary in ('horizon-client', 'horizon-prepare') + (('cargo-horizon-mod',) if side == 'before' else ()):
        shutil.copy2(release / binary, arm / binary)
    if git(source, 'status', '--porcelain', '--untracked-files=no').stdout.strip():
        raise Invalid(stage + ' changed tracked source')
    shutil.rmtree(target)  # Do not stack release trees on a small hosted runner.


def build_witness(repo, before, work, env, cleanup):
    # A third, guest-only worktree keeps both measured binaries and their preparers pristine.
    source = checkout(repo, work / 'src-witness', before, cleanup)
    example = source / PROBE
    if example.is_symlink() or not example.is_file() or example.resolve() != example:
        raise Invalid('baseline does not provide the expected regular guest example')
    # Only the test guest source is replaced. The baseline SDK, lock, manifest and packer are unchanged.
    example.write_bytes(witness_bytes(repo))

    def verify_overlay():
        changed = git(source, 'status', '--porcelain', '--untracked-files=no').stdout.strip()
        if changed != (' M ' + PROBE).encode().strip() or file_hash(example) != WITNESS_SHA:
            raise Invalid('unexpected guest source overlay')

    verify_overlay()
    target = work / 'target'
    target.mkdir()
    env = dict(env, CARGO_TARGET_DIR=str(target))
    private_run('witness release build', ['cargo', 'build', '--locked', '--release', '-p', 'horizon-mod-native-bridge',
                '--features', 'guest', '--example', 'package_probe'], cwd=source, env=env, timeout=55 * 60)
    verify_overlay()
    library = target / 'release/examples/libpackage_probe.dylib'
    private_run('probe signing', ['codesign', '--force', '--sign', '-', library], cwd=source, env=env)
    private_run('probe verification', ['codesign', '--verify', '--strict', library], cwd=source, env=env)
    pack = work / 'pack'
    pack.mkdir()
    private_run('baseline witness packaging', [work / 'before/cargo-horizon-mod', 'pack-abi', '--manifest',
                source / MANIFEST, f'aarch64-apple-darwin={library}'], cwd=pack, env=env)
    shutil.copyfile(pack / 'target/horizon-mod/bridge_package.hmod', work / 'probe.hmod')
    shutil.rmtree(target)
    git(repo, 'worktree', 'remove', '--force', str(source))


def input_hash(root):
    """Detect accidental mutations of the shared, already pin-verified downloads between imports."""
    if root.is_symlink() or not root.is_dir() or not (root / 'server.jar').is_file():
        raise Invalid('missing private pin-verified input set')
    digest = hashlib.sha256()
    for path in sorted(root.rglob('*')):
        if path.is_symlink():
            raise Invalid('unexpected link in private game inputs')
        if path.is_file():
            digest.update(path.relative_to(root).as_posix().encode() + b'\0')
            with path.open('rb') as stream:
                digest.update(hashlib.file_digest(stream, 'sha256').digest())
    return digest.digest()


def preflight_mac(env, work, pin, java_major):
    if platform.system() != 'Darwin' or platform.machine() != 'arm64':
        raise Invalid('requires one authorized Apple Silicon Mac with Metal')
    private_run('Metal device preflight', ['swift', '-e', 'import Metal; precondition(MTLCreateSystemDefaultDevice() != nil)'],
                cwd=work, env=env)
    rust = private_run('pinned rustc preflight', ['rustc', '-vV'], cwd=work, env=env, output=True).stdout
    if f'release: {pin}'.encode() not in rust.splitlines() or b'host: aarch64-apple-darwin' not in rust.splitlines():
        raise Invalid('wrong rustc release or architecture')
    # java -version traditionally writes stderr. --version on the pinned modern JDK writes stdout.
    java = private_run('pinned JDK preflight', ['java', '--version'], cwd=work, env=env, output=True).stdout
    if not re.search(rb'(?m)^(?:openjdk|java) ' + str(java_major).encode() + rb'(?:[. +\r\n])', java):
        raise Invalid('wrong preparation JDK major')


def file_hash(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def public_report(file, rc, before, after, *, game_hashes=None, package_hash=None, provenance=None):
    if rc not in (0, 1) or not file.is_file() or file.is_symlink() or not 0 < file.stat().st_size <= 65536:
        raise Invalid('measurement incomplete or invalid; no performance verdict')

    def require(ok):
        if not ok:
            raise Invalid('incomplete, inconsistent or non-aggregate controller evidence; report withheld')

    def unique(entries):
        obj = dict(entries)
        require(len(obj) == len(entries))
        return obj

    def keys(obj, *names):
        return type(obj) is dict and obj.keys() == set(names)

    def number(x):
        return ((type(x) is int and -(1 << 63) <= x < (1 << 64)) or
                (type(x) is float and math.isfinite(x)))

    data = json.loads(file.read_bytes(), object_pairs_hook=unique)
    if (not keys(data, 'schema', 'before_rev', 'after_rev', 'decision', 'pairs_over_margin', 'one_sided_sign_p',
                 'median_paired_change_pct', 'primary', 'thresholds', 'evidence', 'pairs') or type(data['schema']) is not int
            or data['schema'] != 1 or data['before_rev'] != before or data['after_rev'] != after
            or data['decision'] not in (('clear_regression',) if rc else ('inconclusive', 'no_clear_regression'))):
        raise Invalid('controller report does not match the measured revision pair or exit status')

    # Narrow and exact, not just a size limit: never publish private logs, paths, pixels or raw frames.
    require(data['primary'] == 'median of three lap mean offscreen rendered-frame intervals (ms) per process')
    t = data['thresholds']
    require(keys(t, 'relative_pct', 'absolute_ms', 'both_required', 'one_sided_alpha') and t['both_required'] is True)
    for key, expected in (('relative_pct', 10), ('absolute_ms', .5), ('one_sided_alpha', .05)):
        require(number(t[key]) and t[key] == expected)
    e = data['evidence']
    hashes = ('package_sha256', 'library_sha256', 'fixture_sha256', 'scene_sha256', 'callbacks_sha256')
    constants = {'world_seed': 314159, 'render_distance': 4, 'warmup_laps': 2, 'measured_laps': 3, 'lap_seconds': 4,
                 'witness_sweeps': 5, 'witness_gates': 15}
    require(keys(e, 'target', 'game_sha256', 'render_size', 'logical_render_size', *hashes, *constants))
    require(e['target'] == 'aarch64-apple-darwin' and keys(e['game_sha256'], 'before', 'after'))
    require(all(type(d) is str and DIGEST.fullmatch(d) for d in [*e['game_sha256'].values(), *(e[k] for k in hashes)]))
    require(all(type(e[k]) is int and e[k] == v for k, v in constants.items()))
    for key, options in (('logical_render_size', ([960, 540],)), ('render_size', ([960, 540], [1920, 1080]))):
        require(type(e[key]) is list and all(type(n) is int for n in e[key]) and e[key] in options)
    # The invoking build driver knows these hashes before any game resources were imported.
    require((game_hashes is None or e['game_sha256'] == game_hashes) and
            (package_hash is None or e['package_sha256'] == package_hash))

    rows = data['pairs']
    require(type(rows) is list and len(rows) == 8)
    differences, ratios = [], []
    for i, pair in enumerate(rows, 1):
        order = ['before', 'after'] if i % 2 else ['after', 'before']
        require(keys(pair, 'pair', 'order', 'before', 'after') and type(pair['pair']) is int
                and pair['pair'] == i and pair['order'] == order)
        for side in ('before', 'after'):
            row = pair[side]
            require(keys(row, 'mean_ms', 'p95_ms', 'frames') and type(row['frames']) is int
                    and 3 * 32 <= row['frames'] < (1 << 32))
            require(all(number(row[k]) and 0 < row[k] <= 330 * 60_000 for k in ('mean_ms', 'p95_ms')))
        b, a = pair['before']['mean_ms'], pair['after']['mean_ms']
        differences.append(a > max(b * 1.1, b + .5))
        ratios.append(a / b - 1)
    require(all(number(r) for r in ratios))
    over = sum(differences)
    sign_p = sum(math.comb(8, k) for k in range(over, 9)) / 256
    effect = 100 * statistics.median(ratios)
    expected = 'clear_regression' if over >= 7 else ('no_clear_regression' if over <= 1 else 'inconclusive')
    require(type(data['pairs_over_margin']) is int and data['pairs_over_margin'] == over
            and number(data['one_sided_sign_p']) and data['one_sided_sign_p'] == sign_p
            and number(effect) and number(data['median_paired_change_pct']) and data['median_paired_change_pct'] == round(effect, 4)
            and data['decision'] == expected)
    if provenance is not None:
        # Added by the trusted driver, not accepted from measured code or an unrecognized controller.
        require(keys(provenance, 'input_set_sha256', 'prepared_resources_sha256', 'witness_source_sha256') and
                all(type(v) is str and DIGEST.fullmatch(v) for v in provenance.values()))
        e.update(provenance)
    return json.dumps(data, allow_nan=False, indent=2) + '\n'


def invalid_reason(stderr):
    # Never relay stderr. Read at most 4 KiB and decode only an exact, allowlisted machine marker.
    if stderr.stat().st_size > 4096:
        return 'internal'
    allowed = {'invalid_input', 'renderer_extent', 'scene_callback', 'timing_intervals',
               'timeout', 'transport', 'game_process', 'internal'}
    matches = [line for line in stderr.read_bytes().splitlines() if line.startswith(b'FRAME_COMPARISON_INVALID:')]
    if len(matches) == 1:
        code = matches[0][len(b'FRAME_COMPARISON_INVALID:'):].decode('ascii', errors='replace')
        if code in allowed:
            return code
    return 'internal'


def run_pair(repo, before, after, main, scratch, report):
    repo = repo.resolve(strict=True)
    scratch = scratch.resolve(strict=True)
    if scratch.is_relative_to(repo) or os.path.lexists(report) or report.resolve().is_relative_to(repo):
        raise Invalid('use private temporary storage outside the checkout and a new report file')
    pin, java_major = plan(repo, before, after, main)
    with tempfile.TemporaryDirectory(prefix='horizon-frames-', dir=scratch) as tmp, ExitStack() as cleanup:
        work = Path(tmp)
        env = environment(work, pin)
        preflight_mac(env, work, pin, java_major)
        sources = {}
        for side, rev in (('before', before), ('after', after)):
            print(f'Building {side} {rev} (clean release, generated-native)', flush=True)
            source = checkout(repo, work / f'src-{side}', rev, cleanup)
            sources[side] = source
            build(source, side, work, env)
        game_hashes = {side: file_hash(work / side / 'horizon-client') for side in sources}
        print('Building one reviewed flight-witness package with the baseline SDK; both games unchanged', flush=True)
        build_witness(repo, before, work, env, cleanup)
        package_hash = file_hash(work / 'probe.hmod')
        # Never build beside imported Minecraft data. The initial download uses only the trusted control checkout.
        print('Preparing both releases from one pin-verified input set', flush=True)
        mc = work / 'minecraft'
        private_run('official input staging', [sys.executable, '-B', repo / 'tools/native_abi_mac_inputs.py', mc,
                    '--lock', repo / LOCK], cwd=work, env=env, timeout=30 * 60)
        original = input_hash(mc)
        digests = []
        for side, source in sources.items():
            resources = work / side / 'resources'
            if os.path.lexists(source / '.local') or os.path.lexists(resources):
                raise Invalid('preparation requires a fresh private importer directory')
            private_run(side + ' game preparation', [work / side / 'horizon-prepare', '--prepare', '--root', source,
                        '--minecraft-dir', mc, '--server-jar', mc / 'server.jar', '--output', resources],
                        cwd=work, env=env, timeout=55 * 60)
            if input_hash(mc) != original:
                raise Invalid('preparation changed the shared official inputs')
            computed = private_run(side + ' resources digest', [sys.executable, '-B', repo / 'tools/prepare_output.py',
                                   'digest', resources], cwd=work, env=env, output=True).stdout.decode().strip()
            if not DIGEST.fullmatch(computed):
                raise Invalid('invalid canonical prepared resource digest')
            digests.append(computed)
            # Normal outputs are regular files/hard links. Keep importer scratch only if resource links need it.
            imported = source / '.local'
            if imported.is_dir() and not imported.is_symlink() and not any(p.is_symlink() for p in resources.rglob('*')):
                shutil.rmtree(imported)
        if digests[0] != digests[1]:
            raise Invalid('prepared resources differ; refusing to compare different workloads')
        print('Canonical resources match (SHA-256): ' + digests[0], flush=True)
        print('Measuring both releases in alternating order on this runner', flush=True)
        summary = work / 'aggregate.json'
        argv = [sys.executable, '-B', repo / 'tools/native_frame_bench/frame_regression.py']
        for side, rev in (('before', before), ('after', after)):
            argv += [f'--{side}-game', work / side / 'horizon-client', f'--{side}-resources', work / side / 'resources',
                     f'--{side}-rev', rev]
        argv += ['--package', work / 'probe.hmod', '--work', work / 'measurement', '--report', summary]
        stderr = work / 'controller.stderr'
        with stderr.open('xb') as private:
            result = private_run('paired measurement', argv, cwd=work, env=env, check=False, timeout=45 * 60, stderr=private)
        if result.returncode not in (0, 1):
            raise Invalid('measurement incomplete or invalid; no performance verdict, reason=' + invalid_reason(stderr))
        clean = public_report(summary, result.returncode, before, after, game_hashes=game_hashes, package_hash=package_hash,
                              provenance={'input_set_sha256': original.hex(), 'prepared_resources_sha256': digests[0],
                                          'witness_source_sha256': WITNESS_SHA})
    # Publish nothing until the measurement succeeded and private scratch/worktree cleanup completed.
    with report.open('x', encoding='utf-8') as out:
        out.write(clean)
    return result.returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=('event-pins', 'pins', 'run'))
    parser.add_argument('--base-sha')
    parser.add_argument('--head-sha')
    parser.add_argument('--main-sha')
    parser.add_argument('--scratch', type=Path, help='existing private parent outside the checkout (run)')
    parser.add_argument('--report', type=Path, help='new destination for the public aggregate only (run)')
    args = parser.parse_args()
    os.umask(0o077)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(2))  # unwind TemporaryDirectory/worktrees on cancellation

    def expired(*_):
        raise Invalid('overall 330-minute measurement budget exhausted')

    signal.signal(signal.SIGALRM, expired)
    try:
        if args.command == 'event-pins':
            if any((args.base_sha, args.head_sha, args.main_sha, args.scratch, args.report)):
                raise Invalid('event pins must come only from the validated workflow event')
            for key, value in event_pins(ROOT, os.environ).items():
                print(f'{key}={value}')
            return 0
        if not all((args.base_sha, args.head_sha, args.main_sha)):
            parser.error('pins and run require --base-sha, --head-sha and --main-sha')
        if args.command == 'pins':
            pin, java_major = plan(ROOT, args.base_sha, args.head_sha, args.main_sha)
            print(f'rust={pin}\njava={java_major}')
            return 0
        if not args.scratch or not args.report:
            parser.error('run requires --scratch and --report')
        signal.alarm(330 * 60)
        return run_pair(ROOT, args.base_sha, args.head_sha, args.main_sha, args.scratch, args.report)
    except KeyboardInterrupt:
        print('Comparison interrupted; no performance verdict', file=sys.stderr)
        return 130
    except Invalid as exc:
        print(f'Invalid comparison: {exc}', file=sys.stderr)
    except (ValueError, OSError, RecursionError, subprocess.CalledProcessError):
        print('Frame comparison failed during checkout, build, preparation or report validation; no valid evidence',
              file=sys.stderr)
    finally:
        signal.alarm(0)
    return 2


if __name__ == '__main__':
    sys.exit(main())
