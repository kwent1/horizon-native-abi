"""Regression tests for the independent historical and canonical API checks."""
import contextlib
import copy
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import mod_api_before_abi as gate


class Compatibility(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.contract = gate.load_contract()
        cls.current = set(cls.contract["calls"]) | set(cls.contract["fork_only_calls"])

    def check(self, old=None, new=None, hooks=None, match=None):
        with contextlib.redirect_stdout(io.StringIO()):
            args = (set() if old is None else old, self.current if new is None else new,
                    self.contract["catalog"] if hooks is None else hooks, self.contract)
            if match is None:
                gate.check(*args)
            else:
                with self.assertRaisesRegex(SystemExit, match):
                    gate.check(*args)

    def test_exact_contract_passes(self):
        self.check(old={self.contract["calls"][0]})

    def test_independent_historical_import_cannot_be_removed(self):
        self.check(old={"old_only#1234"}, match="compiled mods that use them are refused")

    def test_canonical_import_cannot_be_removed(self):
        lost = self.contract["calls"][0]
        self.check(new=self.current - {lost}, match="missing or changed canonical")

    def test_canonical_signature_cannot_change(self):
        observed = set(self.current)
        name = self.contract["calls"][0]
        observed.remove(name)
        changed = name.rsplit("#", 1)[0] + "#abcd1234"
        self.assertNotIn(changed, self.current)
        observed.add(changed)
        self.check(new=observed, match="missing or changed canonical")

    def test_unknown_extra_import_cannot_be_added(self):
        extra = "not_in_upstream#12345678"
        self.assertNotIn(extra, self.current)
        self.check(new=self.current | {extra}, match="unexpected non-canonical import")

    def test_audited_fork_only_import_is_required(self):
        contract = copy.deepcopy(self.contract)
        allowed = "audited_fork_extension#1234"
        self.assertNotIn(allowed, self.current)
        contract["fork_only_calls"][allowed] = "An explicitly reviewed fork-only call"
        with contextlib.redirect_stdout(io.StringIO()):
            gate.check(set(), self.current | {allowed}, contract["catalog"], contract)
            with self.assertRaisesRegex(SystemExit, "missing or changed canonical"):
                gate.check(set(), self.current, contract["catalog"], contract)

    def test_removed_added_or_modified_hook_fail(self):
        for alteration in (
            lambda hooks: hooks.pop(),
            lambda hooks: hooks.append({"name": "unexpected_hook"}),
            lambda hooks: hooks[0].update({"name": "changed_hook", "labels": ["new_label"]}),
        ):
            with self.subTest(alteration=alteration):
                hooks = copy.deepcopy(self.contract["catalog"])
                alteration(hooks["hooks"])
                self.check(hooks=hooks, match="hook catalog differs")

    def test_changed_hook_order_fails(self):
        hooks = copy.deepcopy(self.contract["catalog"])
        self.assertGreaterEqual(len(hooks["hooks"]), 2)
        hooks["hooks"][0], hooks["hooks"][1] = hooks["hooks"][1], hooks["hooks"][0]
        self.check(hooks=hooks, match="hook catalog differs")

    def test_changed_hook_metadata_fails(self):
        hooks = copy.deepcopy(self.contract["catalog"])
        self.assertIn("neoforge", hooks["hooks"][0])
        hooks["hooks"][0]["neoforge"] = "changed historical label"
        self.check(hooks=hooks, match="hook catalog differs")

    def test_wrong_source_commit_and_tree_rejected(self):
        for key in ("commit", "tree", "repository"):
            with self.subTest(key=key), tempfile.TemporaryDirectory() as folder:
                contract = copy.deepcopy(self.contract)
                contract["upstream"][key] = "untrusted"
                path = Path(folder, "contract.json")
                path.write_text(json.dumps(contract), encoding="utf-8")
                with self.assertRaisesRegex(SystemExit, "pinned canonical upstream"):
                    gate.load_contract(path)

    def test_corrupted_contract_rejected_even_with_correct_source_pin(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "contract.json")
            contract = copy.deepcopy(self.contract)
            contract["calls"].append("unaudited#1234")
            path.write_text(json.dumps(contract), encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "contract digest"):
                gate.load_contract(path)

    def test_historical_hook_rows_labels_and_relative_order_are_required(self):
        old = {"hooks": [{"name": "old_a", "neoforge": "a"}, {"name": "old_b", "neoforge": "b"}]}
        current = {"hooks": [old["hooks"][0], {"name": "new"}, old["hooks"][1]]}
        with contextlib.redirect_stdout(io.StringIO()):
            gate.check_historical_hooks(old, current)
            for rows in (current["hooks"][1:], list(reversed(current["hooks"])),
                         [{"name": "old_a", "neoforge": "changed"}, old["hooks"][1]]):
                with self.assertRaisesRegex(SystemExit, "historical hook row, label or relative order"):
                    gate.check_historical_hooks(old, {"hooks": rows})

    def test_historical_inventory_digest_is_independent(self):
        old, hooks = {"old#1234"}, {"hooks": [{"name": "old_hook"}]}
        contract = {"historical": {
            "commit": gate.BEFORE_ABI, "tree": gate.BEFORE_TREE,
            "call_count": len(old), "hook_count": len(hooks["hooks"]),
            "calls_sha256": gate.semantic_sha256(sorted(old)),
            "catalog_sha256": gate.semantic_sha256(hooks),
        }}
        gate.check_historical(old, hooks, contract)
        with self.assertRaisesRegex(SystemExit, "rebuilt historical import/catalog"):
            gate.check_historical(set(), hooks, contract)
        with self.assertRaisesRegex(SystemExit, "rebuilt historical import/catalog"):
            gate.check_historical(old, {"hooks": []}, contract)

    def test_wrong_historical_pin_rejected(self):
        with patch.object(gate.subprocess, "check_output", return_value="wrong\n"):
            with self.assertRaisesRegex(SystemExit, "historical pre-ABI baseline"):
                gate.verify_pin(Path("."), "wrong")


if __name__ == "__main__":
    unittest.main()
