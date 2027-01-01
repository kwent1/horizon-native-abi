"""Real temporary Git histories plus synthetic programs; no network, game installation, GPU or build."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import frame_regression_ci as ci


class ReportContract(unittest.TestCase):
    @unittest.skipUnless(Path(ci.ROOT / ci.WITNESS).is_file(), 'the separately reviewed witness must be integrated')
    def test_reviewed_witness_bytes_match_ci_source_pin(self):
        self.assertEqual(hashlib.sha256(ci.witness_bytes(ci.ROOT)).hexdigest(), ci.WITNESS_SHA)

    @unittest.skipUnless(Path(__file__).with_name('test_frame_regression.py').is_file(),
                         'the paired controller must be present for the cross-component contract test')
    def test_real_controller_with_synthetic_game_peers(self):
        # A change to the trusted controller's aggregate schema must not strand the hosted CI whitelist.
        from test_frame_regression import Controller
        peer = Controller()
        peer.setUp()
        self.addCleanup(peer.doCleanups)
        rc = peer.invoke('equal')
        self.assertEqual(rc, 0)
        accepted = json.loads(ci.public_report(peer.report, rc, '1' * 40, '2' * 40))
        self.assertEqual(accepted['decision'], 'no_clear_regression')
        self.assertEqual(len(accepted['pairs']), 8)
        self.assertIn(accepted['evidence']['render_size'], ([960, 540], [1920, 1080]))
        self.assertEqual(accepted['evidence']['logical_render_size'], [960, 540])
        self.assertEqual((accepted['evidence']['witness_sweeps'], accepted['evidence']['witness_gates']), (5, 15))


class TrialEvents(unittest.TestCase):
    def setup_event(self):
        target = 'b' * 40
        env = {'GITHUB_REPOSITORY': ci.ORIGIN, 'GITHUB_EVENT_NAME': 'push',
               'GITHUB_REF': ci.TRIAL_REF, 'GITHUB_SHA': target, 'GITHUB_RUN_ATTEMPT': '1'}
        event = {'repository': {'full_name': ci.ORIGIN}, 'ref': ci.TRIAL_REF,
                 'created': True, 'deleted': False, 'forced': False,
                 'before': '0' * 40, 'after': target}
        return env, event

    def test_new_trial_branch_pins_distinct_immutable_revisions(self):
        env, event = self.setup_event()
        # User-supplied/manual inputs must never affect a push's revision pair.
        event['inputs'] = {'base_sha': 'c' * 40, 'head_sha': 'd' * 40}
        self.assertEqual(ci.event_revisions(env, event), (ci.TRIAL_BASE, 'b' * 40, ci.TRIAL_BASE))

    def test_only_creation_push_on_exact_branch_first_attempt(self):
        for updates in ({'created': False}, {'deleted': True}, {'forced': True},
                        {'created': 'true'}, {'before': 'f' * 40}, {'after': 'e' * 40},
                        {'ref': 'refs/heads/astra/elsewhere'},
                        {'repository': {'full_name': 'fork/horizon-native-abi'}},
                        {'after': None}, {'created': None}):
            with self.subTest(updates=updates), self.assertRaises(ci.Invalid):
                env, event = self.setup_event()
                ci.event_revisions(env, dict(event, **updates))
        for updates in ({'GITHUB_REF': 'refs/heads/astra/frame-regression-trial62-copy'},
                        {'GITHUB_REF': 'refs/heads/main'},
                        {'GITHUB_REF': 'refs/pull/1/merge'},
                        {'GITHUB_EVENT_NAME': 'pull_request'},
                        {'GITHUB_SHA': 'main'}, {'GITHUB_SHA': '0' * 40},
                        {'GITHUB_REPOSITORY': 'fork/horizon-native-abi'},
                        {'GITHUB_RUN_ATTEMPT': '2'}, {'GITHUB_RUN_ATTEMPT': None}):
            with self.subTest(updates=updates), self.assertRaises(ci.Invalid):
                env, event = self.setup_event()
                ci.event_revisions(dict(env, **updates), event)

    def test_reviewed_main_manual_dispatch_contract_is_preserved(self):
        env = {'GITHUB_REPOSITORY': ci.ORIGIN, 'GITHUB_EVENT_NAME': 'workflow_dispatch',
               'GITHUB_REF': 'refs/heads/main', 'GITHUB_SHA': '9' * 40, 'GITHUB_RUN_ATTEMPT': '2'}
        event = {'repository': {'full_name': ci.ORIGIN},
                 'inputs': {'base_sha': 'a' * 40, 'head_sha': 'b' * 40}}
        self.assertEqual(ci.event_revisions(env, event), ('a' * 40, 'b' * 40, '9' * 40))
        for inputs in (None, {}, {'base_sha': 'main', 'head_sha': 'b' * 40},
                       {'base_sha': 'a' * 40, 'head_sha': 'a' * 40},
                       {'base_sha': '0' * 40, 'head_sha': 'a' * 40},
                       {'base_sha': ['a' * 40], 'head_sha': 'b' * 40}):
            with self.subTest(inputs=inputs), self.assertRaises(ci.Invalid):
                ci.event_revisions(env, dict(event, inputs=inputs))
        with self.assertRaises(ci.Invalid):
            ci.event_revisions(dict(env, GITHUB_REF=ci.TRIAL_REF), event)



class Fixture(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.repo = self.work / 'repo'
        self.repo.mkdir()
        self.bin = self.work / 'commands'
        self.bin.mkdir()
        self.scratch = self.work / 'scratch'
        self.scratch.mkdir()
        self.report = self.work / 'report.json'
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.name', 'Synthetic CI')
        self.git('config', 'user.email', 'synthetic@example.invalid')
        self.git('remote', 'add', 'origin', 'https://github.com/kwent1/horizon-native-abi.git')
        self.write(self.repo / ci.RUST_PIN, '1.99.1\n')
        self.write(self.repo / ci.LOCK, json.dumps({'minecraft': {'java_major': 25, 'version': '1.0'}}))
        self.write(self.repo / ci.MANIFEST, 'public fixture manifest')
        self.write(self.repo / ci.PROBE, 'stock guest')
        self.write(self.repo / ci.WITNESS, 'reviewed synthetic flight witness')
        self.enterContext(patch.object(ci, 'WITNESS_SHA', hashlib.sha256(b'reviewed synthetic flight witness').hexdigest()))
        self.write(self.repo / 'marker', 'before')
        self.write(self.repo / 'scenario', 'ok')
        self.write(self.repo / 'tools/native_abi_mac_inputs.py', INPUTS)
        self.write(self.repo / 'tools/prepare_output.py', RESOURCE_DIGEST)
        self.write(self.repo / 'tools/native_frame_bench/frame_regression.py', CONTROLLER)
        self.write(self.repo / 'fake-prepare', PREP)
        self.write(self.repo / 'fake-pack', PACK)
        self.base = self.commit()
        self.git('update-ref', 'refs/remotes/origin/main', self.base)
        self.write(self.repo / 'marker', 'after')
        self.after = self.commit()
        self.git('update-ref', 'refs/remotes/origin/astra/fixture', self.after)
        for name, source in {'cargo': CARGO, 'codesign': CODESIGN, 'swift': 'pass',
                             'rustc': "print('release: 1.99.1\\nhost: aarch64-apple-darwin')",
                             'java': "print('openjdk 25.0.1 2099-01-01')"}.items():
            self.write(self.bin / name, '#!' + sys.executable + '\n' + source, executable=True)
        self.enterContext(patch.dict(os.environ, {'PATH': str(self.bin) + os.pathsep + os.environ['PATH'],
                         'GITHUB_TOKEN': 'must-not-reach-builds', 'HORIZON_TEST_MOD': 'wrong',
                         'CARGO_PROFILE_RELEASE_LTO': 'false'}))
        self.enterContext(patch.object(ci.platform, 'system', return_value='Darwin'))
        self.enterContext(patch.object(ci.platform, 'machine', return_value='arm64'))

    @staticmethod
    def write(path, text, executable=False):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding='utf8')
        if executable:
            path.chmod(0o700)

    def git(self, *args):
        return subprocess.check_output(['git', '-C', self.repo, *args], stderr=subprocess.DEVNULL).decode().strip()

    def commit(self):
        self.git('add', '.')
        self.git('commit', '-qm', 'test fixture')
        return self.git('rev-parse', 'HEAD')

    def scenario(self, name):
        self.write(self.repo / 'scenario', name)
        self.after = self.commit()
        self.git('update-ref', 'refs/remotes/origin/astra/fixture', self.after)

    def compare(self):
        try:
            with contextlib.redirect_stdout(None):
                return ci.run_pair(self.repo, self.base, self.after, self.base, self.scratch, self.report)
        finally:
            self.assertEqual(list(self.scratch.iterdir()), [])
            self.assertEqual(self.git('worktree', 'list', '--porcelain').count('worktree '), 1)
            self.assertFalse((self.repo / '.local').exists())

    def test_trial_event_pins_checks_exact_git_ancestry_and_remote_trial_tip(self):
        tracking = 'refs/remotes/origin/' + ci.TRIAL_REF.removeprefix('refs/heads/')
        self.git('update-ref', tracking, self.after)
        event_file = self.work / 'event.json'
        event_file.write_text(json.dumps({'repository': {'full_name': ci.ORIGIN}, 'ref': ci.TRIAL_REF,
                    'created': True, 'deleted': False, 'forced': False,
                    'before': '0' * 40, 'after': self.after}))
        env = {'GITHUB_REPOSITORY': ci.ORIGIN, 'GITHUB_EVENT_NAME': 'push',
               'GITHUB_REF': ci.TRIAL_REF, 'GITHUB_SHA': self.after, 'GITHUB_RUN_ATTEMPT': '1',
               'GITHUB_EVENT_PATH': str(event_file)}
        with patch.object(ci, 'TRIAL_BASE', self.base):
            pins = ci.event_pins(self.repo, env)
            self.assertEqual(pins, {'before': self.base, 'after': self.after, 'main': self.base,
                                    'rust': '1.99.1', 'java': 25})
            # Being reachable from *some* astra branch is insufficient if the
            # exact authorized branch tip was changed before checkout.
            self.git('update-ref', tracking, self.base)
            with self.assertRaisesRegex(ci.Invalid, 'trial branch no longer points'):
                ci.event_pins(self.repo, env)
            self.git('update-ref', tracking, self.after)
            self.git('update-ref', 'refs/remotes/origin/main', self.after)
            # A valid baseline ancestor may stay pinned when main advances.
            self.assertEqual(ci.event_pins(self.repo, env), pins)
            self.git('checkout', '--detach', self.base)
            with self.assertRaisesRegex(ci.Invalid, 'checkout is not the immutable workflow revision'):
                ci.event_pins(self.repo, env)

    def test_real_process_pipeline_and_private_cleanup(self):
        self.assertEqual(self.compare(), 0)
        result = json.loads(self.report.read_text())
        self.assertEqual(result['before_rev'], self.base)
        self.assertEqual(result['after_rev'], self.after)
        self.assertEqual(result['decision'], 'no_clear_regression')
        self.assertNotIn(str(self.work), self.report.read_text())
        self.assertNotIn('private', self.report.read_text())
        self.assertRegex(result['evidence']['input_set_sha256'], r'^[0-9a-f]{64}$')
        self.assertRegex(result['evidence']['prepared_resources_sha256'], r'^[0-9a-f]{64}$')
        self.assertEqual(result['evidence']['witness_source_sha256'], ci.WITNESS_SHA)
        self.assertEqual((result['evidence']['witness_sweeps'], result['evidence']['witness_gates']), (5, 15))
        self.assertEqual((self.repo / ci.PROBE).read_text(), 'stock guest')

    def test_clear_regression_propagates_after_validated_output(self):
        self.scenario('slow')
        self.assertEqual(self.compare(), 1)
        self.assertEqual(json.loads(self.report.read_text())['decision'], 'clear_regression')

    def test_inconclusive_is_not_a_regression(self):
        self.scenario('noisy')
        self.assertEqual(self.compare(), 0)
        self.assertEqual(json.loads(self.report.read_text())['decision'], 'inconclusive')

    def test_invalid_runs_never_publish_a_report(self):
        cases = {'different-resources': 'prepared resources differ', 'changed-inputs': 'changed the shared',
                 'crash': 'incomplete or invalid', 'wrong-sha': 'revision pair', 'false-clear': 'exit status',
                 'empty-report': 'incomplete or invalid', 'cargo-error': 'release build failed',
                 'unexpected-public-field': 'revision pair', 'nested-private': 'non-aggregate',
                 'empty-pairs': 'incomplete', 'duplicate': 'incomplete', 'unbalanced': 'incomplete',
                 'bad-sign': 'inconsistent', 'bad-dimensions': 'incomplete', 'bad-evidence': 'incomplete',
                 'bad-means': 'inconsistent', 'noisy-mislabeled': 'inconsistent', 'bad-image-hash': 'inconsistent',
                 'known-reason': 'reason=scene_callback$', 'raw-reason': 'reason=internal$',
                 'no-witness-proof': 'incomplete', 'partial-witness': 'inconsistent'}
        for name, error in cases.items():
            with self.subTest(name=name):
                self.scenario(name)
                with self.assertRaisesRegex(ci.Invalid, error):
                    self.compare()
                self.assertFalse(self.report.exists())

    def test_ineligible_revisions_fail_before_builds(self):
        for before, after, anchor in [('main', self.after, self.base), (self.base, self.after[:7], self.base),
                (self.after, self.base, self.base), (self.base, self.base, self.base),
                (self.base, 'f' * 40, self.base), (self.base, self.after, self.after)]:
            with self.subTest(before=before, after=after, anchor=anchor), self.assertRaises(ci.Invalid):
                ci.plan(self.repo, before, after, anchor)
        self.git('tag', '-am', 'annotated', 'tag-object', self.after)
        with self.assertRaises(ci.Invalid):
            ci.plan(self.repo, self.base, self.git('rev-parse', 'tag-object'), self.base)
        self.git('update-ref', '-d', 'refs/remotes/origin/astra/fixture')
        self.git('update-ref', 'refs/remotes/origin/pull/42/merge', self.after)
        with self.assertRaisesRegex(ci.Invalid, 'astra/'):
            ci.plan(self.repo, self.base, self.after, self.base)

    def test_wrong_fork_and_drifted_pins(self):
        self.git('remote', 'set-url', 'origin', 'https://github.com/other/horizon.git')
        with self.assertRaisesRegex(ci.Invalid, 'fork'):
            ci.plan(self.repo, self.base, self.after, self.base)
        self.git('remote', 'set-url', 'origin', 'git@github.com:kwent1/horizon-native-abi.git')
        for name, value in [(ci.RUST_PIN, '1.98.0'), (ci.LOCK, '{"minecraft":{"java_major":25,"version":"2.0"}}')]:
            with self.subTest(pin=name):
                self.write(self.repo / name, value)
                self.after = self.commit()
                self.git('update-ref', 'refs/remotes/origin/astra/fixture', self.after)
                with self.assertRaisesRegex(ci.Invalid, 'pins'):
                    self.compare()
                self.git('checkout', 'HEAD~1', '--', name)

    def test_no_existing_report_or_scratch_inside_source(self):
        self.report.write_text('unrelated')
        with self.assertRaises(ci.Invalid):
            self.compare()
        self.assertEqual(self.report.read_text(), 'unrelated')
        self.report.unlink()
        with self.assertRaises(ci.Invalid):
            ci.run_pair(self.repo, self.base, self.after, self.base, self.repo, self.report)

    def test_hung_child_group_is_terminated(self):
        with patch.object(ci.os, 'killpg', wraps=os.killpg) as kill, self.assertRaisesRegex(ci.Invalid, 'timed out'):
            ci.private_run('synthetic child', [sys.executable, '-c', 'import time; time.sleep(30)'],
                           cwd=self.work, env={}, timeout=0.2)
        self.assertTrue(kill.called)

    def test_unpinned_witness_fails_before_touching_measured_sources(self):
        self.write(self.repo / ci.WITNESS, 'changed fixture')
        with self.assertRaisesRegex(ci.Invalid, 'reviewed source pin'):
            self.compare()
        self.assertFalse(self.report.exists())

    def test_wrong_machine_or_jdk_fails_closed(self):
        with patch.object(ci.platform, 'system', return_value='Linux'), self.assertRaisesRegex(ci.Invalid, 'Apple Silicon'):
            self.compare()
        self.write(self.bin / 'java', '#!' + sys.executable + "\nprint('openjdk 21.0.1')\n", executable=True)
        with self.assertRaisesRegex(ci.Invalid, 'JDK major'):
            self.compare()


# Each child is an actual OS process; only compilers, game inputs & graphics are synthetic.
CARGO = r'''
from pathlib import Path
import os, sys
p = Path
src = p.cwd()
side = (src / 'marker').read_text()
probe = src / 'crates/horizon-mod-native-bridge/examples/package_probe.rs'
scenario = (src / 'scenario').read_text()
target = p(os.environ['CARGO_TARGET_DIR']); work = target.parent
assert sys.argv[1:4] == ['build', '--locked', '--release']
assert not any(k in os.environ for k in ('GITHUB_TOKEN','GITHUB_OUTPUT','HORIZON_TEST_MOD','CARGO_PROFILE_RELEASE_LTO'))
assert os.environ['RUSTUP_TOOLCHAIN'] == '1.99.1' and not (work / 'minecraft').exists()
assert not (src / '.local').exists()
state = target / 'which'
assert not state.exists() or state.read_text() == side
state.write_text(side)
release = target / 'release'; release.mkdir(exist_ok=True)
assert scenario != 'cargo-error'
if 'horizon-game' in sys.argv:
    assert probe.read_text() == 'stock guest' and src.name in ('src-before','src-after')
    assert '--features' in sys.argv and 'generated-native' in sys.argv
    (release / 'horizon-client').write_text(side + ',' + scenario)
if 'horizon-prepare' in sys.argv:
    assert probe.read_text() == 'stock guest' and src.name in ('src-before','src-after')
    prep = release / 'horizon-prepare'
    prep.write_text('#!' + sys.executable + '\n' + (src / 'fake-prepare').read_text()); prep.chmod(0o700)
if 'cargo-horizon-mod' in sys.argv:
    assert side == 'before'
    packer = release / 'cargo-horizon-mod'
    packer.write_text('#!' + sys.executable + '\n' + (src / 'fake-pack').read_text()); packer.chmod(0o700)
if 'package_probe' in sys.argv:
    assert side == 'before' and src.name == 'src-witness'
    assert probe.read_text() == 'reviewed synthetic flight witness'
    for arm in ('before','after'):
        assert (work/arm/'horizon-client').exists()
        assert (work/f'src-{arm}/crates/horizon-mod-native-bridge/examples/package_probe.rs').read_text() == 'stock guest'
    (release / 'examples').mkdir()
    (release / 'examples/libpackage_probe.dylib').write_bytes(b'baseline-image')
'''
CODESIGN = r'''
import sys
from pathlib import Path
lib = Path(sys.argv[-1])
if sys.argv[1:4] == ['--force','--sign','-']:
    lib.write_bytes(lib.read_bytes() + b'-signed')
else:
    assert sys.argv[1:3] == ['--verify','--strict'] and lib.read_bytes() == b'baseline-image-signed'
'''
PACK = r'''
from pathlib import Path
import sys
assert sys.argv[1:3] == ['pack-abi','--manifest']
assert Path(sys.argv[3]).read_text() == 'public fixture manifest'
target, image = sys.argv[4].split('=', 1)
assert target == 'aarch64-apple-darwin' and Path(image).read_bytes() == b'baseline-image-signed'
p = Path('target/horizon-mod/bridge_package.hmod'); p.parent.mkdir(parents=True); p.write_bytes(Path(image).read_bytes())
'''
INPUTS = r'''
from pathlib import Path
import sys
root = Path(sys.argv[1]); root.mkdir(); assert sys.argv[2] == '--lock'
assert not (root.parent/'target').exists()
assert all((root.parent/side/'horizon-client').is_file() for side in ('before','after'))
(root/'server.jar').write_bytes(b'private-synthetic-input')
'''
PREP = r'''
from pathlib import Path
import sys
arg = lambda flag: Path(sys.argv[sys.argv.index(flag)+1]); src = arg('--root'); out = arg('--output'); mc = arg('--minecraft-dir')
assert sys.argv[1] == '--prepare' and arg('--server-jar') == mc/'server.jar'
assert (src/'marker').read_text() == out.parent.name
assert (src/'crates/horizon-mod-native-bridge/examples/package_probe.rs').read_text() == 'stock guest'
jar = mc/'server.jar'; assert jar.read_bytes() == b'private-synthetic-input'
scenario = (src/'scenario').read_text()
out.mkdir(); (out/'scene.bin').write_bytes(jar.read_bytes() + (b'x' if scenario == 'different-resources' else b''))
if scenario == 'changed-inputs': jar.write_bytes(b'unexpected mutation')
(src/'.local').mkdir(); (src/'.local'/'private.log').write_text('private')
'''
RESOURCE_DIGEST = r'''
import sys, hashlib
from pathlib import Path
assert sys.argv[1] == 'digest'
print(hashlib.sha256((Path(sys.argv[2])/'scene.bin').read_bytes()).hexdigest())
'''
CONTROLLER = r'''
from pathlib import Path
import hashlib, json, sys
args = dict(zip(sys.argv[1::2],sys.argv[2::2], strict=True))
assert set(args) == {f'--{s}-{k}' for k in ('game','resources','rev') for s in ('before','after')} | {'--work','--report','--package'}
for side in ('before','after'):
    assert Path(args[f'--{side}-game']).read_text().split(',')[0] == side
    assert (Path(args[f'--{side}-resources'])/'scene.bin').read_bytes() == b'private-synthetic-input'
assert Path(args['--package']).read_bytes() == b'baseline-image-signed'
root = Path(args['--work']); root.mkdir(); (root/'private.log').write_text('private')
scenario = Path(args['--after-game']).read_text().split(',')[1]
if scenario in ('known-reason','raw-reason'):
    print('controller stderr must never be relayed /private/secret', file=sys.stderr)
    print('FRAME_COMPARISON_INVALID:' + ('scene_callback' if scenario == 'known-reason' else '/private/secret'), file=sys.stderr)
    sys.exit(2)
if scenario == 'crash': sys.exit(2)
if scenario == 'empty-report': sys.exit(0)
digest = lambda file: hashlib.sha256(Path(file).read_bytes()).hexdigest()
h = '1' * 64
rows = []
for i in range(1, 9):
    slow = scenario == 'slow' or (scenario in ('noisy', 'noisy-mislabeled') and i <= 3)
    row = lambda m: {'frames':1200, 'mean_ms':m, 'p95_ms':m}
    rows.append({'pair':i, 'order':['before','after'] if i % 2 else ['after','before'], 'before':row(10), 'after':row(12 if slow else 10)})
summary = {'schema':1,'before_rev':args['--before-rev'], 'after_rev':args['--after-rev'],
           'decision':{'slow':'clear_regression','noisy':'inconclusive','false-clear':'clear_regression'}.get(scenario,'no_clear_regression'),
           'primary':'median of three lap mean offscreen rendered-frame intervals (ms) per process',
           'pairs_over_margin': 8 if scenario == 'slow' else 3 if scenario in ('noisy','noisy-mislabeled') else 0,
           'one_sided_sign_p': 1/256 if scenario == 'slow' else 219/256 if scenario in ('noisy','noisy-mislabeled') else 1.0,
           'median_paired_change_pct':20 if scenario == 'slow' else 0,
           'thresholds':{'relative_pct':10.,'absolute_ms':.5,'both_required':True,'one_sided_alpha':.05},
           'evidence':{'target':'aarch64-apple-darwin','game_sha256':{side:digest(args[f'--{side}-game']) for side in ('before','after')},
                       'package_sha256':digest(args['--package']), 'library_sha256':h,'fixture_sha256':h,'scene_sha256':h,'callbacks_sha256':h,
                       'world_seed':314159, 'logical_render_size':[960,540], 'render_size':[1920,1080], 'render_distance':4,
                       'warmup_laps':2, 'measured_laps':3, 'lap_seconds':4, 'witness_sweeps':5, 'witness_gates':15}, 'pairs':rows}
if scenario == 'no-witness-proof': del summary['evidence']['witness_sweeps']
if scenario == 'partial-witness': summary['evidence']['witness_sweeps'] = 4
if scenario == 'empty-pairs': summary['pairs'] = []
if scenario == 'duplicate': rows[1]['pair'] = 1
if scenario == 'unbalanced': rows[1]['order'] = ['before','after']
if scenario == 'bad-sign': summary['one_sided_sign_p'] = 0
if scenario == 'bad-dimensions': summary['evidence']['render_size'] = [1280,720]
if scenario == 'bad-evidence': del summary['evidence']['callbacks_sha256']
if scenario == 'bad-means': rows[1]['after']['p95_ms'] = float('nan')
if scenario == 'bad-image-hash': summary['evidence']['game_sha256']['after'] = '0'*64
if scenario == 'wrong-sha': summary['after_rev'] = 'f'*40
if scenario == 'unexpected-public-field': summary['private_raw_log'] = 'private'
if scenario == 'nested-private': summary['evidence'] = {'target':str(root/'private.log')}
Path(args['--report']).write_text(json.dumps(summary)); sys.exit(int(scenario == 'slow'))
'''


if __name__ == '__main__':
    unittest.main()
