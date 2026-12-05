"""Regression for launching valid ego scripts. Tests never open a browser or require review."""

import subprocess
import unittest
from unittest.mock import patch

import ego_native_benchmark_adapter as native


class NativeProgramTest(unittest.TestCase):
    def test_script_can_redeclare_documented_page_variable(self):
        prologue = "const task = { page: label => ({ label, snapshot: async () => 'seen' }) };"
        source = "const page = task.page('p1'); console.log(page.label); return await page.snapshot();"
        with patch.object(native.bounded, "space_script", return_value=prologue):
            program = native.make_program("p1", "http://fixture.invalid/", source)
        result = subprocess.run(
            ["node", "--input-type=module", "-"],
            input=program,
            text=True,
            capture_output=True,
            check=True,
        )
        reply = native.parse_frames(result.stdout)
        self.assertEqual(reply, {"text": "p1\nseen", "cut": False})

    def test_public_program_returns_assigned_active_tab_metadata_separately(self):
        prologue = """const task={tabs:async()=>[{label:'p1',active:true,openedBy:'agent'}],
            page:()=>({url:async()=>'https://example.test/result',title:async()=>'Result'})};"""
        with patch.object(native.bounded, "space_script", return_value=prologue):
            program = native.make_program(
                "p1", "https://example.test/", "return 'observed';", record_page=True
            )
        result = subprocess.run(
            ["node", "--input-type=module", "-"],
            input=program,
            text=True,
            capture_output=True,
            check=True,
        )
        reply = native.parse_frames(result.stdout)
        self.assertEqual(reply["text"], "observed")
        self.assertEqual(reply["page"], {"url": "https://example.test/result", "title": "Result"})

    def test_log_after_unawaited_function_is_not_lost(self):
        source = (
            "async function f(){await new Promise(r=>setTimeout(r,10)); console.log('later');} f();"
        )
        with patch.object(
            native.bounded, "space_script", return_value="const task = {page: () => ({})};"
        ):
            program = native.make_program("p1", "http://fixture.invalid/", source)
        result = subprocess.run(
            ["node", "--input-type=module", "-"],
            input=program,
            text=True,
            capture_output=True,
            check=True,
        )
        self.assertEqual(native.parse_frames(result.stdout), {"text": "later", "cut": False})

    def test_pre_error_receipt_is_returned_with_actual_exception(self):
        output = (
            native.bounded.MARK
            + '{"kind":"text","text":"real popup p7","cut":false}\nTypeError: wrong page label'
        )
        with patch.object(
            native.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, output)
        ):
            with self.assertRaisesRegex(
                RuntimeError, r"(?s)real popup p7.*TypeError: wrong page label"
            ):
                native.run_approved_program("unexecuted synthetic source")


if __name__ == "__main__":
    unittest.main()
