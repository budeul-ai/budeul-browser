"""Run with python3 -m unittest discover -s qa/lib -p test_ego_benchmark_takeover.py."""
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import ego_benchmark_adapter as ego
import ego_native_benchmark_adapter as native
import ego_nodeul_benchmark as benchmark


USER_CONTROL = ("Control of this task space is with the user, either through task.handOff() "
                "or a takeover in the browser, so browser commands are paused.")


class TakeoverTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(patch.stopall)
        patch.object(ego, "control_lost", False).start()
        patch.object(ego, "SPACE_ID", None).start()
        patch.object(ego, "SPACE_NAME", None).start()

    def test_interruption_stops_cohort_without_reset_or_finish(self):
        # The real adapter and model loop see a takeover at the first tool call. A
        # subsequent process invocation (including during ExitStack cleanup) is a failure.
        name = "Nodeul browser comparison fake"
        patch.dict("os.environ", {"NODEUL_BENCH_EGO_SPACE_ID": "12",
                                  "NODEUL_BENCH_EGO_SPACE_NAME": name,
                                  "NODEUL_BENCH_EGO_KEEP_FOR_NEXT": ""}).start()
        replies = [
            {"id": 12, "name": name, "owner": "agent"},
            {"width": 1280, "height": 713, "dpr": 1},
        ]
        expected = [subprocess.CompletedProcess([], 0, "", ego.MARK + json.dumps(r)) for r in replies]
        expected.append(subprocess.CompletedProcess([], 1, "", "Error: " + USER_CONTROL))
        cli = patch.object(ego.subprocess, "run", side_effect=expected).start()
        patch.object(ego, "fixture_origin", return_value=SimpleNamespace(authority="127.0.0.1:12345")).start()
        for func in ("which", "image_id", "container_target"):
            patch.object(benchmark.qa, func, return_value="unused").start()
        codex = Mock()
        codex.read.side_effect = [{"id": 11, "method": "item/tool/call", "params": {
            "tool": "ego_run", "arguments": {"steps": [{"op": "snapshot"}]}}}]
        start = patch.object(benchmark, "start_model", return_value=(codex, "test")).start()
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(sys, "argv", ["runner", "--out", directory, "--arm", "ego",
                                            "--task", "busy", "--task", "popup", "--repeat", "1"]):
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

    def test_page_text_and_ordinary_errors_do_not_interrupt(self):
        program_frame = ego.MARK + json.dumps({"kind": "text", "text": USER_CONTROL})
        ego.check_space_diagnostics(program_frame + "\nElementResolutionError: page.click timed out")
        self.assertFalse(ego.control_lost)


if __name__ == "__main__":
    unittest.main()
