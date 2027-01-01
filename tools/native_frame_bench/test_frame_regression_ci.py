"""Real temporary Git histories plus synthetic programs; no network, game installation, GPU or build."""
import contextlib
from datetime import datetime, timedelta, timezone
import io
import hashlib
import json
import os
import shutil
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


class WorkflowEvents(unittest.TestCase):
    NOW = datetime(2027, 1, 11, 4, 17, tzinfo=timezone.utc)

    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.repo = self.work / 'repo'
        self.repo.mkdir()
        self.event_file = self.work / 'event.json'
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.name', 'Synthetic weekly fixture')
        self.git('config', 'user.email', 'weekly@example.invalid')
        self.git('remote', 'add', 'origin', 'https://github.com/kwent1/horizon-native-abi.git')
        self.lock = {'minecraft': {'version': '26.4.1', 'java_major': 25,
                    'manifest_sha1': '1' * 40, 'client_sha1': '2' * 40, 'server_sha1': '3' * 40}}
        self.write(ci.LOCK, json.dumps(self.lock))
        self.write(ci.RUST_PIN, '1.99.1\n')
        self.write(ci.MANIFEST, 'public fixture manifest')
        self.write(ci.PROBE, 'stock guest')
        # The old commit can predate the weekly harness itself.
        for crate in ('horizon-game', 'horizon-prepare', 'cargo-horizon-mod', 'horizon-mod-native-bridge'):
            path = f'crates/{crate}/Cargo.toml'
            self.write(path, (ci.ROOT / path).read_text(encoding='utf-8'))
        self.write('crates/horizon-game/src/main.rs', 'fn main() {}')
        self.base = self.commit(self.NOW - timedelta(days=8))
        self.witness = 'reviewed synthetic flight witness'
        self.write(ci.WITNESS, self.witness)
        self.enterContext(patch.object(ci, 'WITNESS_SHA', hashlib.sha256(self.witness.encode()).hexdigest()))
        self.write('crates/horizon-game/src/main.rs', 'fn main() { println!("changed"); }')
        self.head = self.commit(self.NOW - timedelta(hours=1))
        self.main(self.head)

    def write(self, path, value):
        p = self.repo / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(value, encoding='utf-8')

    def git(self, *args, env=None):
        return subprocess.check_output(['git', '-C', self.repo, *args], env=env,
                                       stderr=subprocess.DEVNULL).decode().strip()

    def commit(self, timestamp):
        self.git('add', '.')
        env = dict(os.environ, GIT_AUTHOR_DATE=timestamp.isoformat(), GIT_COMMITTER_DATE=timestamp.isoformat())
        self.git('commit', '-qm', 'weekly fixture', env=env)
        return self.git('rev-parse', 'HEAD')

    def main(self, oid):
        self.git('update-ref', 'refs/remotes/origin/main', oid)

    def event(self, kind='schedule', *, head=None, **changes):
        oid = head or self.head
        env = {'GITHUB_REPOSITORY': ci.ORIGIN, 'GITHUB_REF': 'refs/heads/main',
               'GITHUB_EVENT_NAME': kind, 'GITHUB_SHA': oid,
               'GITHUB_EVENT_PATH': str(self.event_file)}
        payload = {'repository': {'full_name': ci.ORIGIN}}
        if kind == 'schedule':
            payload['schedule'] = ci.WEEKLY_CRON
        else:
            payload['inputs'] = {'base_sha': self.base, 'head_sha': self.head}
        payload.update(changes)
        self.event_file.write_text(json.dumps(payload), encoding='utf-8')
        return env

    def select(self, env):
        return ci.event_pins(self.repo, env, now_utc=self.NOW)

    def test_manual_retains_full_reviewed_pin_controls(self):
        out = self.select(self.event('workflow_dispatch'))
        self.assertEqual(out, {'measure': 'true', 'status': 'manual', 'reason': 'reviewed_revision_pair',
                              'before': self.base, 'after': self.head, 'main': self.head,
                              'as_of_utc': '', 'rust': '1.99.1', 'java': 25})
        for bad in ({'base_sha': 'main', 'head_sha': self.head}, {'base_sha': self.base, 'head_sha': self.head[:7]},
                    {'base_sha': self.head, 'head_sha': self.head},
                    {'base_sha': self.base, 'head_sha': self.head, 'surprise': 'private'}):
            with self.subTest(bad=bad), self.assertRaises(ci.Invalid):
                self.select(self.event('workflow_dispatch', inputs=bad))

    def test_real_weekly_selection_is_immutable_even_when_origin_main_advances(self):
        out = self.select(self.event())
        self.assertEqual(out, {'measure': 'true', 'status': 'compare', 'reason': 'game_inputs_changed',
                              'before': self.base, 'after': self.head, 'main': self.head,
                              'as_of_utc': '2027-01-11T04:17:00Z', 'rust': '1.99.1', 'java': 25})
        self.write('crates/horizon-game/src/main.rs', 'fn main() { println!("later"); }')
        newest = self.commit(self.NOW)
        self.main(newest)
        self.git('checkout', '--detach', self.head)
        self.assertEqual(self.select(self.event()), out)

    def test_wrong_event_identity_payload_or_checkout_fails_before_selection(self):
        env = self.event()
        for update in ({'GITHUB_REPOSITORY': 'fork/horizon-native-abi'}, {'GITHUB_REF': 'refs/pull/4/merge'},
                       {'GITHUB_REF': 'refs/heads/astra/trial'}, {'GITHUB_EVENT_NAME': 'push'},
                       {'GITHUB_EVENT_NAME': 'pull_request'}, {'GITHUB_SHA': self.head[:7]},
                       {'GITHUB_SHA': self.base}, {'GITHUB_SHA': '0' * 40}):
            with (self.subTest(update=update),
                  patch.object(ci.schedule, 'select', side_effect=AssertionError('selected')),
                  self.assertRaises(ci.Invalid)):
                self.select(dict(env, **update))
        for update in ({'repository': {'full_name': 'fork/horizon-native-abi'}},
                       {'schedule': '0 * * * *'}, {'inputs': {'base_sha': self.base, 'head_sha': self.head}},
                       {'schedule': None}):
            with (self.subTest(update=update),
                  patch.object(ci.schedule, 'select', side_effect=AssertionError('selected')),
                  self.assertRaises(ci.Invalid)):
                self.select(self.event(**update))
        env = self.event()
        self.event_file.write_text('{"repository":' + json.dumps({'full_name': ci.ORIGIN})
                                   + ',"schedule":"bad","schedule":"17 4 * * 1"}')
        with self.assertRaisesRegex(ci.Invalid, 'invalid workflow event payload'):
            self.select(env)
        self.main(self.base)
        with self.assertRaisesRegex(ci.Invalid, 'main history'):
            self.select(self.event())

    def assert_skip(self, out, status, reason, before, after):
        self.assertEqual(out, {'measure': 'false', 'status': status, 'reason': reason,
                              'before': before, 'after': after, 'main': after,
                              'as_of_utc': '2027-01-11T04:17:00Z'})

    def test_recent_history_without_a_seven_day_baseline_skips_before_pins(self):
        env = dict(os.environ, GIT_AUTHOR_DATE=self.NOW.isoformat(), GIT_COMMITTER_DATE=self.NOW.isoformat())
        new_root = self.git('commit-tree', self.git('rev-parse', 'HEAD^{tree}'), '-m', 'recent root', env=env)
        self.git('checkout', '--detach', new_root)
        self.main(new_root)
        with patch.object(ci, 'plan', side_effect=AssertionError('skip entered build pin plan')):
            out = self.select(self.event(head=new_root))
        self.assert_skip(out, 'skip_no_baseline', 'no_baseline', '', new_root)

    def test_old_main_head_itself_skips_without_remeasuring_an_older_change(self):
        self.git('checkout', '--detach', self.base)
        self.write(ci.WITNESS, self.witness)
        old = self.commit(self.NOW - timedelta(days=7))
        self.main(old)
        with patch.object(ci, 'plan', side_effect=AssertionError('skip entered build pin plan')):
            out = self.select(self.event(head=old))
        self.assert_skip(out, 'skip_no_game_change', 'no_game_change', old, old)

    def test_harness_only_change_skips_before_pins(self):
        self.git('checkout', '--detach', self.base)
        self.write(ci.WITNESS, self.witness)
        self.write('tools/native_frame_bench/FRAME_REGRESSION.md', 'bench-only change')
        head = self.commit(self.NOW)
        self.main(head)
        with patch.object(ci, 'plan', side_effect=AssertionError('skip entered build pin plan')):
            out = self.select(self.event(head=head))
        self.assert_skip(out, 'skip_no_game_change', 'no_game_change', self.base, head)

    def test_actual_incompatible_pins_skip_instead_of_trying_a_younger_revision(self):
        self.lock['minecraft']['java_major'] = 26
        self.write(ci.LOCK, json.dumps(self.lock))
        head = self.commit(self.NOW)
        self.main(head)
        with patch.object(ci, 'plan', side_effect=AssertionError('skip entered build pin plan')):
            out = self.select(self.event(head=head))
        self.assert_skip(out, 'skip_not_comparable', 'incompatible_pins', self.base, head)

    def test_unverifiable_weekly_history_and_unrecognized_selection_fail_closed(self):
        with patch.object(ci.schedule, 'select', side_effect=ValueError('private unavailable path')):
            with self.assertRaisesRegex(ci.Invalid, '^weekly revision history could not be verified; no performance verdict$'):
                self.select(self.event())
        from types import SimpleNamespace
        for selected in (
                SimpleNamespace(status='compare', before=self.head, head=self.head, reason='game_inputs_changed'),
                SimpleNamespace(status='skip_no_game_change', before=self.base, head=self.head, reason='private message'),
                SimpleNamespace(status='skip_no_baseline', before=self.base, head=self.head, reason='no_baseline')):
            with (self.subTest(selected=selected),
                  patch.object(ci.schedule, 'select', return_value=selected),
                  self.assertRaisesRegex(ci.Invalid, 'invalid weekly revision selection')):
                self.select(self.event())
        with self.assertRaisesRegex(ci.Invalid, 'explicit UTC'):
            ci.event_pins(self.repo, self.event(), now_utc=self.NOW.replace(tzinfo=None))



@unittest.skipUnless(shutil.which('bash'), 'workflow Bash is not installed')
class WorkflowPublication(unittest.TestCase):
    def test_skip_step_reports_only_the_selection_and_no_performance_verdict(self):
        source = (ci.ROOT / '.github/workflows/native-abi-frame-regression.yml').read_text()
        body = source.split('      - name: Report weekly preflight skip\n', 1)[1].split('        run: |\n', 1)[1]
        body = body.split('\n      - ', 1)[0]
        script = '\n'.join(line[10:] for line in body.splitlines())
        with tempfile.TemporaryDirectory() as tmp:
            for status, reason in ci.WEEKLY_REASONS.items():
                if status == 'compare':
                    continue
                with self.subTest(status=status):
                    summary = Path(tmp) / f'{status}.md'
                    env = dict(os.environ, STATUS=status, REASON=reason,
                               BEFORE='' if status == 'skip_no_baseline' else '1' * 40,
                               AFTER='2' * 40, AS_OF='2027-01-11T04:17:00Z', GITHUB_STEP_SUMMARY=str(summary))
                    result = subprocess.run(['bash', '-c', script], env=env, text=True, capture_output=True)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout, summary.read_text())
                    self.assertIn(f'{status} ({reason})', result.stdout)
                    self.assertIn('no performance verdict', result.stdout)
                    self.assertNotIn('no_clear_regression', result.stdout)
                    self.assertNotIn('```json', result.stdout)

    def test_compare_step_does_not_echo_partial_or_missing_reports(self):
        # Drive the real checked-in shell step with a fake trusted driver. The
        # driver-level tests above independently exercise report validation.
        source = (ci.ROOT / '.github/workflows/native-abi-frame-regression.yml').read_text()
        body = source.split('      - name: Compare both release games on this Mac\n', 1)[1].split('        run: |\n', 1)[1]
        script = '\n'.join(line[10:] for line in body.splitlines())
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            bin_dir = root / 'bin'
            bin_dir.mkdir()
            fake = bin_dir / 'python3'
            fake.write_text(r'''#!/bin/bash
set -euo pipefail
while (( $# )); do
  case "$1" in
    --report) report=$2; shift 2 ;;
    --step-summary) summary=$2; shift 2 ;;
    *) shift ;;
  esac
done
case "$SCENARIO" in
  missing-zero) exit 0 ;;
  missing-one) exit 1 ;;
  partial) printf 'private partial raw diagnostic' > "$report"; exit 2 ;;
  valid-zero|valid-one)
    if [[ "$SCENARIO" == valid-zero ]]; then d=inconclusive; rc=0; else d=clear_regression; rc=1; fi
    printf '{"decision":"%s"}\n' "$d" > "$report"
    { printf '### Same-runner whole-game frame comparison\n```json\n'; cat "$report"; printf '```\n'; } | tee -a "$summary"
    exit "$rc" ;;
esac
''', encoding='utf-8')
            fake.chmod(0o700)
            head = subprocess.check_output(['git', '-C', ci.ROOT, 'rev-parse', 'HEAD'], text=True).strip()
            for scenario, expected in (('missing-zero', 2), ('missing-one', 2), ('partial', 2),
                                       ('valid-zero', 0), ('valid-one', 1)):
                with self.subTest(scenario=scenario):
                    summary = root / f'{scenario}.md'
                    env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ['PATH'],
                               RUNNER_TEMP=str(root), GITHUB_STEP_SUMMARY=str(summary), GITHUB_SHA=head,
                               BEFORE='1' * 40, AFTER='2' * 40, MAIN=head, SCENARIO=scenario)
                    result = subprocess.run(['bash', '-c', script], env=env, cwd=ci.ROOT,
                                            text=True, capture_output=True)
                    self.assertEqual(result.returncode, expected, result.stderr)
                    self.assertEqual(result.stdout, summary.read_text())
                    if expected == 2:
                        self.assertIn('No performance verdict', result.stdout)
                        self.assertNotIn('private partial', result.stdout)
                        self.assertNotIn('```json', result.stdout)
                    else:
                        self.assertEqual(result.stdout.count('```json'), 1)
                        self.assertIn('inconclusive' if expected == 0 else 'clear_regression', result.stdout)
                    self.assertFalse(list(root.glob('abi-frames-public.*')))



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

    def compare(self, *, summary=None, output=None):
        try:
            with contextlib.redirect_stdout(output):
                return ci.run_pair(self.repo, self.base, self.after, self.base, self.scratch, self.report,
                                   step_summary=summary)
        finally:
            self.assertEqual(list(self.scratch.iterdir()), [])
            self.assertEqual(self.git('worktree', 'list', '--porcelain').count('worktree '), 1)
            self.assertFalse((self.repo / '.local').exists())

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

    def test_same_validated_aggregate_is_logged_and_summarized_for_every_decision(self):
        summary = self.work / 'summary.md'
        for scenario, code, decision in ((None, 0, 'no_clear_regression'), ('slow', 1, 'clear_regression'),
                                         ('noisy', 0, 'inconclusive')):
            with self.subTest(decision=decision):
                if scenario is not None:
                    self.scenario(scenario)
                if self.report.exists():
                    self.report.unlink()
                if summary.exists():
                    summary.unlink()
                log = io.StringIO()
                self.assertEqual(self.compare(summary=summary, output=log), code)
                aggregate = self.report.read_text()
                self.assertEqual(json.loads(aggregate)['decision'], decision)
                block = '### Same-runner whole-game frame comparison\n```json\n' + aggregate + '```\n'
                self.assertEqual(summary.read_text(), block)
                self.assertTrue(log.getvalue().endswith(block))
                self.assertEqual(log.getvalue().count(block), 1)
                self.assertNotIn(str(self.work), block)
                self.assertNotIn('private', block)

    def test_invalid_or_partial_controller_evidence_is_never_emitted(self):
        summary = self.work / 'summary.md'
        for scenario in ('crash', 'empty-report', 'nested-private', 'false-clear', 'raw-reason'):
            with self.subTest(scenario=scenario):
                self.scenario(scenario)
                log = io.StringIO()
                with self.assertRaises(ci.Invalid):
                    self.compare(summary=summary, output=log)
                self.assertFalse(self.report.exists())
                self.assertFalse(summary.exists())
                self.assertNotIn('```json', log.getvalue())
                self.assertNotIn(str(self.work), log.getvalue())

    def test_summary_destination_is_distinct_and_outside_the_checkout(self):
        for summary in (self.report, self.repo / 'notes.md', self.scratch):
            with self.subTest(summary=summary), self.assertRaisesRegex(ci.Invalid, 'distinct workflow step summary'):
                self.compare(summary=summary)
            self.assertFalse(self.report.exists())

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
