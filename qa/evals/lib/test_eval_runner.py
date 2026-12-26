"""Offline regression checks for workflow scheduling, resume and replay."""

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from workflow_browser import potential_documents

import qa

SPEC = importlib.util.spec_from_file_location(
    "workflow_eval_runner", Path(__file__).resolve().parents[1] / "run.py"
)
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class RunnerTest(unittest.TestCase):
    def test_local_pairs_take_turns_going_first(self):
        pair = ["budeul", "ego"]
        self.assertEqual(runner.backend_order(pair, True, 0, 0, 1), pair)
        for task, model, repeat in [(1, 0, 1), (0, 1, 1), (0, 0, 2)]:
            self.assertEqual(runner.backend_order(pair, True, task, model, repeat), pair[::-1])
            self.assertEqual(runner.backend_order(pair, False, task, model, repeat), pair)

    def test_replay_rejects_changed_expected_values_with_the_same_prompt(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            case = {"id": "a", "prompt": "choose", "fixture": True, "expected": "first"}
            row = {"run_id": "test", "task": "a", "started_at": "now",
                   "task_sha256": runner.digest(case)}
            runner.persist(out, row, {"outputs": []})
            with (
                patch.object(runner, "catalogue", return_value={"a": {**case, "expected": "second"}}),
                self.assertRaisesRegex(ValueError, "task definition"),
            ):
                runner.scored_records(out, True)

    def test_pin_requires_compatible_image_prompts_and_guides(self):
        c = {"id": "a", "prompt": "choose", "fixture": True}
        backends = {"budeul": "image1", "ego": {"guide": "h1"}}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            runner.pin_cohort(out, [c], "base", "dev", backends, [])
            runner.pin_cohort(out, [{**c, "id": "b"}], "base", "dev", backends, [])
            runner.pin_cohort(out, [c], "base", "dev", backends, [])
            for task, base, dev, backend in [
                ({**c, "prompt": "changed"}, "base", "dev", backends),
                (c, "new", "dev", backends),
                (c, "base", "new", backends),
                (c, "base", "dev", {"budeul": "changed"}),
                (c, "base", "dev", {"ego": {"guide": "h2"}}),
            ]:
                with self.subTest(task=task, backend=backend), self.assertRaises(ValueError):
                    runner.pin_cohort(out, [task], base, dev, backend, [])
            (out / "cohort.json").unlink()
            with self.assertRaises(ValueError):
                runner.pin_cohort(out, [c], "base", "dev", backends, [{"run_id": "historical"}])

    def test_resume_does_not_mix_different_local_pages(self):
        case = {"id": "slot", "fixture": True}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            with patch.object(runner, "fixture_digest", side_effect=["old", "new"]):
                runner.pin_cohort(out, [case], "base", "dev", {}, [])
                with self.assertRaisesRegex(ValueError, "fixture sources changed"):
                    runner.pin_cohort(out, [case], "base", "dev", {}, [{"tier": "local"}])

    def test_public_timeout_and_verified_block_keep_their_operational_status(self):
        with patch(
            "public_workflows.grade",
            return_value={"status": "fail", "passed": False, "grounded": False},
        ):
            case = {"fixture": False}
            for status in ("timeout", "call_limit"):
                result = runner.verdict(case, {"status": status}, {})
                self.assertEqual(result["status"], status)
                self.assertFalse(result["passed"])
                self.assertEqual(
                    runner.verdict(case, {"status": status, "observed_block": "challenge"}, {})[
                        "status"
                    ],
                    "blocked",
                )

    def test_nonstarted_cells_remain_separate_in_summary_and_rejudge(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            for i, status in enumerate(("unsupported", "skipped_budget", "skipped_blocked"), 1):
                runner.skipped(
                    {"id": "unstarted", "tier": "local", "surface": "fixture"},
                    "gpt-6-luna",
                    "ego",
                    i,
                    status,
                    status,
                    out,
                )
            with patch.object(runner, "catalogue", return_value={}):
                rows = runner.write_summary(out, True)
            self.assertEqual(
                (rows[0]["scheduled"], rows[0]["attempted"], rows[0]["unstarted"]), (3, 0, 3)
            )
            self.assertEqual(
                rows[0]["results"], {"unsupported": 1, "skipped_budget": 1, "skipped_blocked": 1}
            )
            self.assertEqual(len(runner.read_rows(out / "judgments.jsonl")), 3)

    def test_measured_tokens_and_delays_keep_setup_review_and_missing_usage_separate(self):
        row = {
            "tier": "local", "task": "pick-time", "backend": "ego", "requested_model": "gpt-6.1-terra",
            "started_at": "start", "verdict": {"status": "pass"}, "calls": [{"error": True}],
            "model_rounds": 1, "wall_s": 4, "tool_wait_s": 1, "other_wall_s": 3, "review_wait_s": 20,
            "usage": {"inputTokens": 100, "cachedInputTokens": 80, "outputTokens": 5, "totalTokens": 105},
        }
        missing = dict(row, verdict={"status": "timeout"}, calls=[], usage={}, wall_s=10,
                       tool_wait_s=4, other_wall_s=6, review_wait_s=0)
        with tempfile.TemporaryDirectory() as tmp, patch.object(runner, "scored_records", return_value=[row, missing]):
            stats, = runner.write_summary(Path(tmp))
        self.assertEqual((stats["wall_median_s"], stats["tool_wait_median_s"]), (7, 2.5))
        self.assertEqual((stats["tool_errors"], stats["review_wait_s"]), (1, 20))
        self.assertEqual((stats["metered"], stats["mean_total_tokens"], stats["uncached_input_tokens"]), (1, 105, 20))

    def test_public_loads_count_custom_output_and_do_not_double_count_nested_copy(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            canonical = root / "qa-results"
            canonical.mkdir()
            external = root / "caller-choice"
            external.mkdir()
            record = {
                "run_id": "once",
                "started_at": qa.utc_now(),
                "page_loads": {"shop.site": 1},
                "backend": "ego",
                "calls": [{"review": {"decision": "approve", "command_s": 0.8}}],
            }
            task = {
                "start_url": "https://shop.site/",
                "load_budget": {"per_run": 4, "hosts": ["shop.site"]},
            }
            record["budget_page_loads"] = runner.budget_loads(record, task)
            self.assertEqual(record["page_loads"], {"shop.site": 1})
            self.assertEqual(record["budget_page_loads"], {"shop.site": 4})
            with patch.object(qa, "RESULTS_DIR", str(canonical)):
                (external / "runs.jsonl").write_text(json.dumps(record) + "\n")
                runner.record_public_loads(record)
                self.assertEqual(qa.recent_loads(["shop.site"]), 4)
                (canonical / "runs.jsonl").write_text(json.dumps(record) + "\n")
                self.assertEqual(qa.recent_loads(["shop.site"]), 4)
                self.assertEqual(runner.budget_loads({**record, "calls": []}, task), {"shop.site": 1})

    def test_navigation_budget_checks_a_whole_batch(self):
        self.assertEqual(
            potential_documents(
                {
                    "steps": [
                        {"do": "goto"},
                        {"do": "fill"},
                        {"do": "press", "key": "Enter"},
                        {"do": "click"},
                    ]
                }
            ),
            3,
        )


if __name__ == "__main__":
    unittest.main()
