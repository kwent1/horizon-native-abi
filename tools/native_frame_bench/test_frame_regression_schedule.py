"""Real local histories for the weekly selector. No downloads, checkouts by the selector, or game builds."""
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import frame_regression_schedule as weekly


UTC = timezone.utc
NOW = datetime(2027, 1, 7, 3, 6, 42, tzinfo=UTC)
CUT = int(NOW.timestamp()) - weekly.WEEK
GAME = 'crates/horizon-client/src/game.rs'
LOCK = {'minecraft': {'version': '26.4.1', 'java_major': 25, 'manifest_sha1': 'a' * 40,
                      'client_sha1': 'b' * 40, 'server_sha1': 'c' * 40,
                      'accepted_manifest_sha1': ['d' * 40]}}


# No Rust code is executed. These are the contracts of the actual build argv.
CARGO = {weekly.GAME_CARGO: '[package]\nname="horizon-game"\n[features]\ngenerated-native=[]\n',
         weekly.PREP_CARGO: '[package]\nname="horizon-prepare"\n',
         weekly.PACK_CARGO: '[package]\nname="cargo-horizon-mod"\n',
         weekly.GUEST_CARGO: '[package]\nname="horizon-mod-native-bridge"\n[features]\nguest=[]\n'
                             '[[example]]\nname="package_probe"\ncrate-type=["cdylib"]\n'}


class History(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.repo = self.tmp / 'repo'
        self.repo.mkdir()
        self.git('init', '-q', '-b', 'main', '--object-format=sha1')
        self.git('config', 'user.name', 'Weekly fixture')
        self.git('config', 'user.email', 'weekly@example.invalid')
        self.git('config', 'commit.gpgsign', 'false')
        for path, content in CARGO.items():
            self.write(path, content)
        self.write(GAME, 'initial game')
        self.write(weekly.RUST, '1.99.1\n')
        self.write(weekly.LOCK, json.dumps(LOCK))
        self.write(weekly.MANIFEST, 'stock package manifest')
        self.write(weekly.PROBE, 'original stock example')
        self.write(weekly.WITNESS, 'standalone reviewed overlay')

    def git(self, *args, when=None, author=None, offset='+0000'):
        env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
        if when is not None:
            env.update(GIT_COMMITTER_DATE=f'@{when} {offset}',
                       GIT_AUTHOR_DATE=f'@{when if author is None else author} {offset}')
        return subprocess.check_output(['git', '-C', str(self.repo), *args], env=env,
                                       stderr=subprocess.DEVNULL, timeout=10).decode().strip()

    def write(self, path, content):
        dest = self.repo / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content, encoding='utf-8')

    def commit(self, when, changes=None, **dates):
        for path, content in (changes or {}).items():
            self.write(path, content)
        self.git('add', '-A')
        self.git('commit', '-qm', 'weekly fixture', '--allow-empty', when=when, **dates)
        return self.git('rev-parse', 'HEAD')

    def expect(self, status, before, head, why, *, now=NOW, repo=None):
        self.assertEqual(weekly.select(repo or self.repo, head, now),
                         weekly.WeeklySelection(status, before, head, why))

    def test_fork_root_exact_168_hour_boundary_and_time_zone(self):
        # Actual start of this fork's main history, not an invented upstream ancestor.
        base = self.commit(CUT, author=CUT - weekly.WEEK, offset='-0800')
        head = self.commit(CUT + 1, {GAME: 'change'}, author=CUT - 99_999, offset='+1245')
        self.expect('skip_no_baseline', None, head, 'no_baseline', now=NOW - timedelta(microseconds=1))
        self.expect('compare', base, head, 'game_inputs_changed', now=NOW)
        self.expect('compare', base, head, 'game_inputs_changed',
                    now=NOW.astimezone(timezone(timedelta(hours=5, minutes=45))))

    def test_only_recent_first_parent_commits_has_no_younger_fallback(self):
        self.commit(CUT + 1, author=CUT - 10)
        head = self.commit(CUT + 2, {GAME: 'new'}, author=CUT - 11)
        self.expect('skip_no_baseline', None, head, 'no_baseline')

    def test_newest_in_first_parent_order_not_max_date_or_author_date(self):
        self.commit(CUT)
        self.commit(CUT + 1)  # nonmonotonic timestamps, even on main
        base = self.commit(CUT - 1000, author=CUT + 10)
        head = self.commit(CUT + 50, {GAME: 'change'}, author=CUT - 5000)
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_equal_eligible_committer_times_choose_nearest_parent(self):
        self.commit(CUT)
        base = self.commit(CUT)
        head = self.commit(CUT + 2, {GAME: 'change'})
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_merge_does_not_take_side_commit_or_leak_future_main(self):
        root = self.commit(CUT - 100)
        main = self.commit(CUT - 10, {GAME: 'main old'})
        self.git('switch', '-qc', 'side', root)
        side = self.commit(CUT, {'merged-game-input': 'side'})
        self.git('switch', '-q', 'main')
        self.git('merge', '-q', '--no-edit', '--no-ff', 'side', when=CUT + 60)
        event = self.git('rev-parse', 'HEAD')
        self.assertEqual(self.git('rev-parse', event + '^2'), side)
        self.commit(CUT + 61, {weekly.RUST: '9.9.9'})
        self.write(weekly.MANIFEST, 'dirty worktree must never become the control pin')
        self.expect('compare', main, event, 'game_inputs_changed')

    def test_stale_head_is_the_baseline_not_a_historical_remeasurement(self):
        self.commit(CUT - 86_400)
        head = self.commit(CUT, {GAME: 'new historical game'})
        self.expect('skip_no_game_change', head, head, 'no_game_change')

    def test_docs_ci_tests_proof_only_and_shared_controller_are_skipped(self):
        base = self.commit(CUT)
        paths = ('README.md', 'TODO.md', 'docs/guide.md', 'docs/nested/getting-started.md',
                 'docs/anticheat.md', 'docs/play-with-friends.md', '.github/workflows/native-abi-frame-regression.yml',
                 'tests/test_new_case.py', 'tools/test_prepare_output.py', 'prototype/results.md',
                 'prototype/run-3.csv', 'prototype/coverage.tsv', 'tools/native_frame_bench/frame_regression_ci.py',
                 'tools/native_frame_bench/frame_regression_schedule.py', 'tools/native_frame_bench/FRAME_REGRESSION.md',
                 'tools/native_frame_bench/bundle.py', 'tools/native_frame_bench/run.ps1',
                 'tools/native_frame_bench/test_frame_regression_ci.py', 'tools/native_frame_bench/two_builds.py',
                 'tools/prepare_output.py', 'tools/native_abi_mac_inputs.py', 'tools/shader_scenes/compare.py',
                 weekly.WITNESS, weekly.PROBE)
        head = self.commit(CUT + 1, dict.fromkeys(paths, 'not a change to either released game'))
        self.expect('skip_no_game_change', base, head, 'no_game_change')

    def test_game_changes_that_net_to_original_tree_do_not_build(self):
        base = self.commit(CUT)
        self.commit(CUT + 1, {GAME: 'temporary game', 'another/build-input': 'temporary'})
        (self.repo / 'another/build-input').unlink()
        head = self.commit(CUT + 2, {GAME: 'initial game'})
        self.assertEqual(self.git('rev-parse', base + '^{tree}'), self.git('rev-parse', head + '^{tree}'))
        self.expect('skip_no_game_change', base, head, 'no_game_change')

    def test_actual_inputs_assets_scripts_and_unknown_paths_fail_conservative(self):
        base = self.commit(CUT)
        for path in (GAME, 'crates/horizon-game/build.rs', 'crates/horizon-prepare/src/artifacts.rs',
                     'crates/horizon-client/assets/horizon/lang/en_us.json', 'crates/horizon-chunk-native/README.md',
                     'crates/horizon-mod-wasm/tests/fixture/build.rs', '.cargo/config.toml', 'Cargo.lock', 'Cargo.toml',
                     'tools/layering/mod_vocab_state.json', 'mods/horizon/src/test/java/dev/horizonlab/parity/Facts.java',
                     'packaging/windows/exe.rs', 'packaging/executable_link.rs', 'third_party/wgpu-hal/src/lib.rs',
                     'docs/modpacks/atm10-mods.csv', 'docs/parity/random-chance-seeded.jsonl',
                     'docs/modding/examples/src/worldgen.rs', 'docs/modding/examples/README.md',
                     'assets/with\na newline', 'native-api/next.rs', 'tools/new-game-builder.py', 'unknown/next'):
            with self.subTest(path=path):
                self.git('checkout', '-q', '--detach', base)
                head = self.commit(CUT + 1, {path: 'one real or unclassified change'})
                self.expect('compare', base, head, 'game_inputs_changed')

    def test_rename_either_direction_and_mode_only_change_are_game_changes(self):
        base = self.commit(CUT, {'docs/guide.md': 'prose'})
        for src, dest in [(GAME, 'docs/moved.md'), ('docs/guide.md', 'runtime-data')]:
            with self.subTest(src=src):
                self.git('checkout', '-q', '--detach', base)
                self.git('mv', src, dest)
                head = self.commit(CUT + 1)
                self.expect('compare', base, head, 'game_inputs_changed')
        self.git('checkout', '-q', '--detach', base)
        self.git('config', 'core.filemode', 'true')
        (self.repo / GAME).chmod(0o755)
        head = self.commit(CUT + 2)
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_changed_and_malformed_pins_do_not_build_or_choose_older(self):
        self.commit(CUT - 9000)
        base = self.commit(CUT)
        for path, value in (
            (weekly.MANIFEST, 'different manifest'), (weekly.RUST, '1.99.2\n'), (weekly.RUST, 'nightly'),
            (weekly.LOCK, json.dumps({'minecraft': {**LOCK['minecraft'], 'version': '26.4.2'}})),
            (weekly.LOCK, json.dumps({'minecraft': {**LOCK['minecraft'], 'client_sha1': '0' * 40}})),
            (weekly.LOCK, json.dumps({'minecraft': {**LOCK['minecraft'], 'java_major': True}})),
            (weekly.LOCK, json.dumps({'minecraft': {**LOCK['minecraft'], 'manifest_sha1': 'not a hash'}})),
            (weekly.LOCK, json.dumps({'minecraft': {**LOCK['minecraft'], 'accepted_manifest_sha1': ['e' * 40]}})),
            (weekly.LOCK, '{"minecraft":{},"minecraft":{}}'), (weekly.LOCK, '{"malformed":')
        ):
            with self.subTest(path=path, value=value):
                self.git('checkout', '-q', '--detach', base)
                head = self.commit(CUT + 2, {path: value, GAME: 'changed'})
                self.expect('skip_not_comparable', base, head, 'incompatible_pins')

    def test_pre_workflow_baseline_normalized_pins_and_stock_source_change(self):
        (self.repo / weekly.WITNESS).unlink()
        base = self.commit(CUT)
        head = self.commit(CUT + 1, {GAME: 'real game change', weekly.RUST: ' 1.99.1\n',
                                    weekly.LOCK: json.dumps({**LOCK, 'unrelated': 17}, sort_keys=True, indent=4),
                                    weekly.PROBE: 'different stock body that is never executed',
                                    weekly.WITNESS: 'standalone new overlay'})
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_pre_probe_baseline_is_not_comparable_even_when_later_commit_is(self):
        (self.repo / weekly.MANIFEST).unlink()
        (self.repo / weekly.PROBE).unlink()
        base = self.commit(CUT)
        self.commit(CUT + 1, {weekly.MANIFEST: 'stock manifest', weekly.PROBE: 'stock source'})
        head = self.commit(CUT + 2, {GAME: 'changed later'})
        self.expect('skip_not_comparable', base, head, 'incompatible_pins')

    def test_symlink_probe_and_missing_pins_do_not_follow_worktree_links(self):
        (self.repo / weekly.PROBE).unlink()
        (self.repo / weekly.PROBE).symlink_to(self.repo / GAME)
        base = self.commit(CUT)
        head = self.commit(CUT + 1, {GAME: 'change'})
        self.expect('skip_not_comparable', base, head, 'incompatible_pins')
        self.git('checkout', '-q', '--detach', base)
        (self.repo / weekly.LOCK).unlink()
        head = self.commit(CUT + 1, {GAME: 'another change'})
        self.expect('skip_not_comparable', base, head, 'incompatible_pins')

    def test_too_large_pins_and_unchanged_probe_overlay_are_not_comparable(self):
        base = self.commit(CUT)
        for key, value in ((weekly.RUST, '1' * 129), (weekly.LOCK, ' ' * 65_537),
                           (weekly.WITNESS, 'original stock example')):
            with self.subTest(key=key):
                self.git('checkout', '-q', '--detach', base)
                head = self.commit(CUT + 2, {key: value, GAME: 'game change'})
                self.expect('skip_not_comparable', base, head, 'incompatible_pins')

    def test_unavailable_cargo_inputs_or_actual_probe_target_skip_before_build(self):
        start = self.commit(CUT - 100)
        for path, content in (
            (weekly.GAME_CARGO, CARGO[weekly.GAME_CARGO].replace('generated-native', 'other-feature')),
            (weekly.GAME_CARGO, '[package]\nname="horizon-game"\n[dependencies]\ngenerated-native="1"\n'),
            (weekly.PREP_CARGO, CARGO[weekly.PREP_CARGO].replace('horizon-prepare', 'different')),
            (weekly.PACK_CARGO, 'not valid toml'),
            (weekly.GUEST_CARGO, CARGO[weekly.GUEST_CARGO].replace('guest=[]', 'other=[]')),
            (weekly.GUEST_CARGO, CARGO[weekly.GUEST_CARGO].replace('package_probe', 'unrelated_probe')),
            (weekly.GUEST_CARGO, CARGO[weekly.GUEST_CARGO].replace('cdylib', 'rlib')),
            (weekly.GUEST_CARGO, CARGO[weekly.GUEST_CARGO] + 'path="examples/different.rs"\n'),
        ):
            with self.subTest(path=path, content=content):
                self.git('checkout', '-q', '--detach', start)
                base = self.commit(CUT, {path: content})
                head = self.commit(CUT + 1, {GAME: 'real change', path: CARGO[path]})
                self.expect('skip_not_comparable', base, head, 'incompatible_pins')
        self.git('checkout', '-q', '--detach', start)
        (self.repo / weekly.GAME_CARGO).unlink()
        head = self.commit(CUT + 1, {GAME: 'candidate missing required game package'})
        self.expect('skip_not_comparable', start, head, 'incompatible_pins')

    def test_ordinary_cargo_dependency_changes_are_not_required_to_be_byte_equal(self):
        base = self.commit(CUT)
        head = self.commit(CUT + 1, {weekly.GAME_CARGO: CARGO[weekly.GAME_CARGO] + '[dependencies]\nnew_dep="1"\n'})
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_implicit_optional_feature_does_not_require_a_byte_identical_feature_table(self):
        base = self.commit(CUT)
        head = self.commit(CUT + 1, {weekly.GAME_CARGO:
            '[package]\nname="horizon-game"\n[target."cfg(unix)".dependencies]\n'
            'generated-native={workspace=true, optional=true}\n'})
        self.expect('compare', base, head, 'game_inputs_changed')

    def test_head_requires_exact_available_commit_not_reference_tag_or_tree(self):
        head = self.commit(CUT)
        self.git('tag', '-a', '-m', 'tag', 'annotated', head)
        for bad in (None, '', 'HEAD', 'main', head[:8], head + '^{}', head.upper(), 'f' * 40,
                    self.git('rev-parse', head + '^{tree}'), self.git('rev-parse', 'annotated')):
            with self.subTest(head=bad), self.assertRaises(weekly.Invalid):
                weekly.select(self.repo, bad, NOW)
        for bad_clock in (NOW.replace(tzinfo=None), None, int(NOW.timestamp())):
            with self.subTest(clock=bad_clock), self.assertRaises(weekly.Invalid):
                weekly.select(self.repo, head, bad_clock)

    def test_shallow_invalid_instead_of_younger_fallback_or_stale_head_skip(self):
        self.commit(CUT - 20)
        head = self.commit(CUT, {GAME: 'change'})
        dest = self.tmp / 'shallow'
        self.git('clone', '-q', '--no-tags', '--depth=1', self.repo.as_uri(), str(dest))
        with self.assertRaisesRegex(weekly.Invalid, 'shallow'):
            weekly.select(dest, head, NOW)

    def test_missing_first_parent_object_fails_closed(self):
        base = self.commit(CUT - 1)
        head = self.commit(CUT + 1, {GAME: 'real change'})
        (self.repo / '.git/objects' / base[:2] / base[2:]).unlink()
        with self.assertRaises(weekly.Invalid):
            weekly.select(self.repo, head, NOW)

    def test_search_limit_fails_closed_not_no_baseline(self):
        self.commit(CUT)
        head = self.commit(CUT + 1, {GAME: 'real change'})
        with patch.object(weekly, 'MAX_COMMITS', 1), self.assertRaisesRegex(weekly.Invalid, 'limit'):
            weekly.select(self.repo, head, NOW)

    def test_ambient_git_overrides_and_replacement_refs_cannot_change_history(self):
        base = self.commit(CUT)
        head = self.commit(CUT + 1, {GAME: 'change'})
        self.git('replace', head, base)
        with patch.dict(os.environ, {'GIT_DIR': str(self.tmp / 'not-a-repo'),
                                     'GIT_LITERAL_PATHSPECS': '1', 'GIT_SHALLOW_FILE': str(self.tmp / 'forced')}):
            self.expect('compare', base, head, 'game_inputs_changed')


if __name__ == '__main__':
    unittest.main()
