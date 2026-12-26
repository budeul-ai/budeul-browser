"""Run with python3 -m unittest discover -s qa/evals/lib -p test_ego_benchmark_takeover.py."""

from contextlib import ExitStack
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import ego_benchmark_adapter as ego
import ego_native_benchmark_adapter as native

spec = importlib.util.spec_from_file_location(
    "workflow_eval_test", Path(__file__).resolve().parents[1] / "run.py"
)
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)


USER_CONTROL = (
    "Control of this task space is with the user, either through task.handOff() "
    "or a takeover in the browser, so browser commands are paused."
)


class TakeoverTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(patch.stopall)
        patch.object(ego, "control_lost", False).start()
        patch.object(ego, "SPACE_ID", None).start()
        patch.object(ego, "SPACE_NAME", None).start()

    def test_interruption_stops_cohort_without_reset_or_finish(self):
        # The real adapter and model loop see a takeover at the first tool call. A
        # subsequent process invocation (including during ExitStack cleanup) is a failure.
        name = "Budeul browser comparison fake"
        patch.dict(
            "os.environ",
            {
                "BUDEUL_BENCH_EGO_SPACE_ID": "12",
                "BUDEUL_BENCH_EGO_SPACE_NAME": name,
                "BUDEUL_BENCH_EGO_KEEP_FOR_NEXT": "",
            },
        ).start()
        reply = subprocess.CompletedProcess(
            [], 0, ego.MARK + json.dumps({"id": 12, "name": name, "owner": "agent"}), ""
        )
        reset = subprocess.CompletedProcess([], 0, ego.MARK + "true", "")
        stopped = subprocess.CompletedProcess([], 1, "Error: " + USER_CONTROL, "")
        cli = patch.object(ego.subprocess, "run", side_effect=[reply, reset, stopped]).start()
        task = {
            "id": "takeover-test",
            "tier": "smoke",
            "start_url": "https://example.test/",
            "url": "https://example.test/",
            "fixture": False,
            "surface": "test",
            "prompt": "Read the page",
            "key": "takeover-test",
            "allowed_hosts": ["example.test"],
            "allowed_actions": ["goto"],
        }
        patch.object(benchmark, "catalogue", return_value={task["id"]: task}).start()
        patch.object(benchmark, "installed_guide", return_value=b"guide").start()
        patch.object(native, "review", return_value={"decision": "approve"}).start()
        codex = Mock()
        codex.read.side_effect = [
            {
                "id": 11,
                "method": "item/tool/call",
                "params": {
                    "tool": "ego_nodejs",
                    "arguments": {"code": "return await page.snapshot();"},
                },
            }
        ]
        start = patch.object(benchmark, "start_model", return_value=(codex, "test")).start()
        with tempfile.TemporaryDirectory() as directory:
            patch.object(native, "REVIEW", Path(directory) / "reviews").start()
            patch.object(benchmark.qa, "RESULTS_DIR", directory).start()
            with patch.object(
                sys,
                "argv",
                [
                    "runner",
                    "--out",
                    directory,
                    "--backend",
                    "ego",
                    "--task",
                    task["id"],
                    "--repeat",
                    "2",
                ],
            ):
                self.assertEqual(benchmark.main(), 130)
            rows = [json.loads(s) for s in (Path(directory) / "runs.jsonl").read_text().splitlines()]
        self.assertEqual([r["status"] for r in rows], ["interrupted"])
        self.assertEqual(len(rows[0]["calls"]), 1)
        self.assertEqual(cli.call_count, 3)
        start.assert_called_once()
        codex.send.assert_not_called()
        with ExitStack() as stack, self.assertRaises(ego.SpaceInterrupted):
            ego.benchmark_space(stack)
        self.assertEqual(cli.call_count, 3)

    def test_native_hard_stop_is_not_returned_to_model_as_a_script_error(self):
        # The SDK's output sink reports an inactive space even after JS caught the error.
        text = "This task space is no longer assigned to the agent: its task has ended."
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, text)):
            with self.assertRaises(ego.SpaceInterrupted):
                native.run_approved_program("unused")
        self.assertTrue(ego.control_lost)

    def test_gone_space_cannot_be_silently_recreated(self):
        with self.assertRaises(ego.SpaceInterrupted):
            ego.check_space_diagnostics("Error: EGO_TASK_SPACE_NOT_FOUND: closed")
        self.assertTrue(ego.control_lost)

    def test_resume_verifies_identity_before_registering_cleanup(self):
        name = "Budeul browser comparison audit"
        with patch.dict("os.environ", {"BUDEUL_BENCH_EGO_SPACE_ID": "14",
                                       "BUDEUL_BENCH_EGO_SPACE_NAME": name}), ExitStack() as stack:
            with patch.object(ego, "ego", return_value={"name": name, "id": 15, "owner": "agent"}) as run:
                with self.assertRaises(ego.SpaceInterrupted):
                    ego.benchmark_space(stack)
                self.assertIn("useTaskSpace(14)", run.call_args.args[0])
                self.assertIsNone(ego.SPACE_ID)

    def test_page_text_and_ordinary_errors_do_not_interrupt(self):
        program_frame = ego.MARK + json.dumps({"kind": "text", "text": USER_CONTROL})
        ego.check_space_diagnostics(program_frame + "\nElementResolutionError: page.click timed out")
        self.assertFalse(ego.control_lost)


if __name__ == "__main__":
    unittest.main()
