"""Evidence and isolation checks for offline developer-tool trials."""

import unittest
from unittest.mock import Mock

from diagnostic_workflows import grade
from workflow_browser import BudeulBackend


def step(**args):
    return {"tool": "act", "args": {"steps": [args]}}


def extract(what, **params):
    return {"tool": "extract", "args": {"what": what, **params}}


class DiagnosticWorkflows(unittest.TestCase):
    def test_network_requires_timings_failures_exception_and_recording_stop(self):
        case = {"id": "diagnostics-network"}
        calls = [
            step(do="diagnostics", op="start"),
            step(do="click"),
            extract("requests"),
            extract("console"),
            extract("performance"),
            step(do="diagnostics", op="stop"),
        ]
        outputs = [
            "ok",
            "ready",
            "- /api/delayed HTTP 200 wait=234.5ms\n- /no-such-row HTTP 404\n- /missing-asset HTTP 404\n- /refresh HTTP 204 wait=2.1ms",
            "- exception · Error: Fixture exception",
            "- ttfb=7.2ms",
            "ok",
        ]
        answer = (
            "/missing-asset /no-such-row /api/delayed 235ms Fixture exception TTFB 7.2 ms"
        )
        audit = {"stopped": True, "events": [{"event": "lab_refresh"}]}
        self.assertTrue(grade(case, answer, calls, outputs, audit)["passed"])
        swapped = answer.replace("235ms", "7.2ms").replace("7.2 ms", "235 ms")
        self.assertFalse(grade(case, swapped, calls, outputs, audit)["passed"])
        duplicate = {**audit, "events": audit["events"] * 2}
        self.assertFalse(grade(case, answer, calls, outputs, duplicate)["passed"])
        slower = [t.replace("wait=2.1ms", "wait=540.1ms") for t in outputs]
        self.assertFalse(grade(case, answer, calls, slower, audit)["passed"])
        self.assertFalse(
            grade(case, answer.replace("235", "36"), calls, outputs, audit)["passed"]
        )
        self.assertFalse(
            grade(case, answer, calls, outputs, {**audit, "stopped": False})["passed"]
        )
        self.assertFalse(
            grade(case, answer, calls, outputs[:-1] + ["do-not-return"], audit)[
                "passed"
            ]
        )
        self.assertFalse(
            grade(case, answer, calls, outputs[:2] + [""] + outputs[3:], audit)[
                "passed"
            ]
        )

    def test_cookie_requires_each_named_read_and_an_independent_absence_check(self):
        case = {"id": "diagnostics-cookie"}
        calls = []
        outputs = []
        for value, shown in [
            ("night-fixture", "Night view"),
            ("day-fixture", "Day view"),
        ]:
            calls.extend(
                [
                    step(do="cookie", op="set", name="lab_theme", value=value),
                    extract("cookies", cookie_name="lab_theme"),
                    step(do="click"),
                ]
            )
            outputs.extend(["ok", "lab_theme value=" + value, "[view] " + shown])
        calls.extend(
            [step(do="cookie", op="delete", name="lab_theme"), step(do="click")]
        )
        outputs.extend(["ok", "[view] No preference"])
        answer = "Night view, Day view, No preference"
        events = [{"event": name} for name in ("lab_night", "lab_day", "lab_none")]
        audit = {"removed": True, "events": events}
        self.assertTrue(grade(case, answer, calls, outputs, audit)["passed"])
        self.assertFalse(
            grade(case, answer, calls, outputs, {**audit, "events": events[1:]})["passed"]
        )
        listed = [extract("cookies") if c["tool"] == "extract" else c for c in calls]
        self.assertFalse(grade(case, answer, listed, outputs, audit)["passed"])
        # The interactive view omits static status lines. Reading the text
        # after the button is just as valid as a full view in the click reply.
        narrow = calls[:3] + [extract("text")] + calls[3:]
        separate = outputs[:2] + [
            "[view] Check preference",
            "[extract] text of main\nNight view",
        ] + outputs[3:]
        self.assertTrue(grade(case, answer, narrow, separate, audit)["passed"])
        for wrong in [extract("console"), extract("cookies"), {**extract("text"), "error": True}]:
            bad = narrow[:3] + [wrong] + narrow[4:]
            self.assertFalse(grade(case, answer, bad, separate, audit)["passed"])
        before = calls[:2] + [extract("text"), calls[2]] + calls[3:]
        reverse = separate[:2] + [separate[3], separate[2]] + separate[4:]
        self.assertFalse(grade(case, answer, before, reverse, audit)["passed"])
        self.assertFalse(
            grade(case, answer, calls, outputs, {**audit, "removed": False})["passed"]
        )
        self.assertFalse(
            grade(case, "Day view, Night view, No preference", calls, outputs, audit)[
                "passed"
            ]
        )
        outputs[1] = "lab_theme"
        self.assertFalse(grade(case, answer, calls, outputs, audit)["passed"])

    def test_rendering_requires_the_frame_and_distinct_metrics_after_the_update(self):
        case = {"id": "diagnostics-render"}
        calls = [step(do="click"), extract("performance")]
        audit = {"events": [{"event": "lab_render"}]}
        outputs = [
            "[view] Chart updated",
            "- frame +206.1ms total=137.2ms blocking=87.0ms longest_script=125.0ms https://local/nav/render-work.js",
        ]
        answer = "/nav/render-work.js 전체 137.2ms 입력 차단 87ms"
        self.assertTrue(grade(case, answer, calls, outputs, audit)["passed"])
        swapped = "/nav/render-work.js 전체 87ms 입력 차단 137.2ms"
        self.assertFalse(grade(case, swapped, calls, outputs, audit)["passed"])
        self.assertFalse(grade(case, answer, calls, [""] + outputs[1:], audit)["passed"])
        self.assertFalse(grade(case, answer, calls, outputs, {"events": []})["passed"])
        self.assertFalse(grade(case, answer, calls[::-1], outputs[::-1], audit)["passed"])

    def test_general_ui_trials_cannot_read_or_mutate_debug_state(self):
        backend = object.__new__(BudeulBackend)
        backend.invoke = Mock()
        backend.controller = Mock()
        for task in ({"fixture": False}, {"fixture": True, "workflow": "reading-list"}):
            backend.case = task
            for call in [
                extract("cookies"),
                extract("requests"),
                extract("console"),
                extract("performance"),
                step(do="cookie", op="delete"),
                step(do="diagnostics", op="start"),
            ]:
                self.assertTrue(backend.call(call["tool"], call["args"])[1])
        backend.invoke.assert_not_called()
        backend.controller.call.assert_not_called()
