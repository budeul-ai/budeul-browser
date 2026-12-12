"""The new directory layout must preserve isolation and cumulative public site budgets."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import qa


class HarnessTests(unittest.TestCase):
    def test_counts_each_recent_run_across_tiers_once(self):
        with TemporaryDirectory() as directory, patch.object(qa, "RESULTS_DIR", directory):
            root = Path(directory)
            record = {
                "run_id": "r1",
                "started_at": qa.utc_now(),
                "page_loads": {"shop.example.com": 3, "other.example": 12},
            }
            for label in ("primary/terra", "secondary/archived-copy"):
                folder = root / label
                folder.mkdir(parents=True)
                (folder / "runs.jsonl").write_text(json.dumps(record) + "\n")
            self.assertEqual(qa.recent_loads(["example.com"]), 3)
            index = root / ".workflow-public-loads.jsonl"
            external = {**record, "run_id": "outside-results", "page_loads": {"example.com": 2}}
            index.write_text(json.dumps(record) + "\n" + json.dumps(external) + "\n")
            self.assertEqual(qa.recent_loads(["example.com"]), 5)
            self.assertEqual(
                qa.load_budget_left(
                    {"load_budget": {"hosts": ["example.com"], "per_run": 3, "per_hour": 5}}
                ),
                (False, 5, 5),
            )

    def test_fixture_network_and_guard_configuration(self):
        self.assertEqual(qa.network_args({"fixture": True}), ["--network", "none"])
        self.assertEqual(qa.network_args({"fixture": False}), [])
        self.assertEqual(
            qa.daemon_env({"daemon_policy": {"payment": "ask"}}),
            (["BUDEUL_BROWSER_GUARD_PAYMENT=ask"], []),
        )
        with self.assertRaises(ValueError):
            qa.daemon_env({"daemon_policy": {"payment": "invalid"}})
        self.assertEqual(
            qa.daemon_env({"daemon_settings": {"unknown": 42}}), ([], ["daemon_settings.unknown"])
        )
