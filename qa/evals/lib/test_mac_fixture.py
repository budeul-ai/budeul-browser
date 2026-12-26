"""Guard the same-host experiment from trial contamination."""

import unittest
from contextlib import ExitStack
from unittest.mock import Mock, patch

from local_workflows import ROOT, load_tasks
from mac_fixture import COMMON, DELAYED, LocalPage, local_arguments


class DesktopModelFixture(unittest.TestCase):
    def test_only_the_exact_local_start_url_is_materialized_in_a_copy(self):
        start = ROOT + "/example"
        actual = "http://127.0.0.1:37901/example"
        args = {"steps": [{"do": "goto", "url": start}, {"do": "fill", "text": start}]}
        sent = local_arguments("act", args, start, actual)
        self.assertEqual(args["steps"][0]["url"], start)
        self.assertEqual(sent["steps"][0]["url"], actual)
        self.assertEqual(sent["steps"][1]["text"], start)
        self.assertEqual(local_arguments("act", sent, start, actual), sent)
        for url in [ROOT + "/neighbour", actual + "/extra", "https://example.org/", "file:///tmp/"]:
            with self.assertRaises(ValueError):
                local_arguments("act", {"steps": [{"do": "goto", "url": url}]}, start, actual)

    def test_only_the_designated_common_local_fixtures_can_open(self):
        tasks = load_tasks()
        with (
            ExitStack() as stack,
            patch("qa.loopback_fixture", return_value=("http://127.0.0.1:18734", None)),
        ):
            for key, case in tasks.items():
                if key in COMMON + DELAYED:
                    self.assertEqual(
                        LocalPage(stack, case).actual, "http://127.0.0.1:18734" + case["path"]
                    )
                else:
                    with self.assertRaises(ValueError):
                        LocalPage(stack, case)
            item = tasks[COMMON[0]]
            for case in [{**item, "url": "https://example.org"}, {**item, "fixture": False}]:
                with self.assertRaises(ValueError):
                    LocalPage(stack, case)

    def test_an_invalid_step_list_cannot_escape_diagnostic_validation(self):
        from mac_fixture import MacBrowser

        browser = MacBrowser.__new__(MacBrowser)
        browser.case = load_tasks()["pick-time"]
        browser.controller = Mock()
        for steps in [123, None, {"do": "goto"}, [{"do": "diagnostics", "op": "start"}]]:
            self.assertTrue(browser.call("act", {"steps": steps})[1])
        browser.controller.call.assert_not_called()

    def test_no_action_in_an_out_of_scope_batch_is_sent(self):
        invoke = Mock()
        with (
            ExitStack() as stack,
            patch("qa.loopback_fixture", return_value=("http://127.0.0.1:33333", None)),
        ):
            case = load_tasks()["pick-time"]
            page = LocalPage(stack, case)
            for op in ["upload", "tab", "back", "forward", "goto"]:
                args = {"steps": [{"do": "click", "ref": "e1"}, {"do": op}]}
                self.assertTrue(page.call("act", args, invoke)[1])
            self.assertTrue(page.call("request_help", {}, invoke)[1])
        invoke.assert_not_called()
