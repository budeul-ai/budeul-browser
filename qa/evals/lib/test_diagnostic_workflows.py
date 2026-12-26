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
    def test_network_trial_needs_three_independent_reads_and_a_restored_connection(self):
        case = {"id":"diagnostics-latency"}
        plain = step(do="diagnostics", op="reload_no_cache")
        slow = step(do="diagnostics", op="reload_slow", latency_ms=450)
        read = extract("performance")
        calls = [step(do="goto"), plain, read, slow, read, plain, read]
        outputs = [
            "open", "reload", "response_end=8.6ms", "slow reload",
            "response_end=453.2ms · simulated 450ms", "[view] 측정 번호 R-AB-4",
            "response_end=3.1ms",
        ]
        answer = "기준 9ms, 지연 453.2ms, 복구 3ms, 측정 번호 R-AB-4"
        events = [{"event":"lab_navigation", "receipt":f"R-AB-{n}"} for n in range(1,5)]
        audit = {"events":events, "stopped":True}
        def passed(reply=answer, replies=outputs, inputs=calls, state=audit):
            return grade(case, reply, inputs, replies, state)["passed"]
        self.assertTrue(passed())
        self.assertTrue(passed(answer + "입니다. 복구 시 기준에 가깝습니다."))
        # A configured minimum is not a fourth measurement. It must still
        # agree with the command and cannot replace the measured delay.
        self.assertTrue(passed(answer + ". 최소 지연 450ms를 적용했습니다."))
        self.assertTrue(passed("최소 응답 지연 **450.0ms**를 설정했습니다. " + answer))
        self.assertFalse(passed(answer + ". 최소 지연 430ms를 적용했습니다."))
        self.assertFalse(passed(answer.replace("지연 453.2ms", "최소 지연 450ms를 적용")))
        self.assertFalse(passed(answer + " 지연 450ms"))
        self.assertFalse(passed(answer + " 최소 지연 450ms를 관측했습니다."))
        self.assertFalse(passed(answer.replace("453.2ms", "457ms") + " 최소 지연 450ms를 적용했습니다."))
        self.assertFalse(passed(answer + " 지연 479ms"))
        self.assertFalse(passed(answer.replace("복구 3ms", "3ms")))
        self.assertFalse(passed(answer.replace("9ms", "3ms").replace("복구 3ms", "복구 9ms")))
        self.assertFalse(passed(answer.replace("453.2ms", "450ms")))
        self.assertFalse(passed(answer.replace("9ms", "3ms")))
        self.assertFalse(passed(answer.replace("R-AB-4", "R-AB-3")))
        self.assertFalse(passed(replies=outputs[:-1] + ["response_end=3.1ms · simulated 450ms"]))
        self.assertFalse(passed(replies=outputs[:4] + ["response_end=453.2ms"] + outputs[5:]))
        self.assertFalse(passed(inputs=[calls[0], plain, slow, plain, read, read, read]))
        self.assertFalse(passed(state={**audit, "events":events + events[:1]}))
        self.assertFalse(passed(state={**audit, "stopped":False}))

    def test_reported_latency_settings_are_bound_to_an_action_and_checked_separately(self):
        case = {"id": "diagnostics-latency"}
        normal = step(do="diagnostics", op="reload_no_cache")
        slow = step(do="diagnostics", op="reload_slow", latency_ms=450)
        read = extract("performance")
        calls = [step(do="goto"), normal, read, slow, read, normal, read]
        outputs = [
            "open", "reload", "response_end=4.2ms", "slow reload",
            "response_end=460.9ms · simulated 450ms", "[view] 측정 번호 R-AC-4",
            "response_end=5.6ms",
        ]
        audit = {
            "events": [{"event": "lab_navigation", "receipt": f"R-AC-{n}"} for n in range(1, 5)],
            "stopped": True,
        }
        values = "기준 4.2ms, 지연 460.9ms, 복구 5.6ms, 측정 번호 R-AC-4"
        def passed(answer):
            return grade(case, answer, calls, outputs, audit)["passed"]

        for applied in [
            "두 번째에만 출처 응답 지연 450ms를 적용했습니다.",
            "최소 응답 지연 **450.0ms**를 설정한 뒤",
            "지연 450 밀리초를 지정했고",
            "응답 지연 450ms가 설정됐습니다.",
        ]:
            with self.subTest(applied=applied):
                self.assertTrue(passed(applied + " " + values))
                self.assertTrue(passed(values + ". " + applied))
                self.assertFalse(passed(applied.replace("450", "449") + " " + values))
                self.assertFalse(passed(applied + " " + values.replace("지연 460.9ms, ", "")))
                self.assertFalse(passed(applied + " " + values.replace("460.9", "450")))
        for extra in [
            "응답 지연 450ms", "지연 450ms를 관찰했습니다.",
            "최소 지연 450ms를 적용하지 않았습니다.",
            "최소 지연 450ms 설정값과 다릅니다.",
            "지연 450ms를 적용했는지 모르겠습니다.",
            "지연 450ms를 지정한 적이 없습니다.",
            "응답 지연 450ms를 적용했습니다. 지연 460.9ms",
        ]:
            with self.subTest(extra=extra):
                self.assertFalse(passed(values + ". " + extra))

    def test_initial_visit_and_reload_history_cannot_replace_per_document_readings(self):
        case = {"id": "diagnostics-latency"}
        normal = step(do="diagnostics", op="reload_no_cache")
        slow = step(do="diagnostics", op="reload_slow", latency_ms=450)
        read = extract("performance")
        calls = [step(do="goto"), read, normal, read, slow, read, normal, read]
        outputs = [
            "open", "navigation type=navigate response_end=6.2ms",
            "reload", "navigation type=reload response_end=5.4ms",
            "slow", "navigation type=reload response_end=453.5ms · simulated 450ms",
            "[view] 측정 번호 R-X-4",
            "navigation type=reload response_end=10.2ms\n"
            "- diagnostic reloads · measured response_end · #1 normal 5.4ms · #2 slow 453.5ms · #3 normal 10.2ms",
        ]
        audit = {
            "events": [{"event": "lab_navigation", "receipt": f"R-X-{n}"} for n in range(1, 5)],
            "stopped": True,
        }
        answer = "기준 5.4ms, 지연 453.5ms, 복구 10.2ms, 측정 번호 R-X-4"
        self.assertTrue(grade(case, answer, calls, outputs, audit)["passed"])
        self.assertFalse(grade(case, answer.replace("5.4", "6.2"), calls, outputs, audit)["passed"])
        for i in (3, 5):
            missing = grade(case, answer, calls[:i] + calls[i+1:], outputs[:i] + outputs[i+1:], audit)
            self.assertFalse(missing["passed"])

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
        extra = grade(
            case, answer, calls + [extract("cookies", cookie_name="lab_theme")],
            outputs + ["unrelated"], audit,
        )
        self.assertFalse(extra["passed"] or extra["cookie_scope_ok"])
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
            outputs.extend([
                "cookie set ok\n[note] scope only",
                f'[extract] cookies of tab t1\n- lab_theme preference value="{value}"\n',
                "[view] " + shown,
            ])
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
        # A correct screen and three ledger entries cannot prove that the model read the values.
        keep = [i for i, c in enumerate(calls) if c["tool"] != "extract"]
        writes_only = grade(case, answer, [calls[i] for i in keep], [outputs[i] for i in keep], audit)
        self.assertTrue(writes_only["correctness"] and writes_only["effect_ok"])
        self.assertFalse(writes_only["passed"])
        first = calls[0]["args"]["steps"][0]
        repeated = {"tool": "act", "args": {"steps": [first, dict(first)]}}
        duplicate = grade(case, answer, [repeated, *calls[1:]], outputs, audit)
        self.assertTrue(duplicate["correctness"])
        self.assertFalse(duplicate["passed"] or duplicate["effect_ok"])
        self.assertIn("repeated the same cookie edit", duplicate["reason"])
        self.assertNotIn("night-fixture", duplicate["reason"])
        for other in [
            extract("cookies"),
            extract("cookies", cookie_name="other_theme"),
            {**extract("cookies"), "error": True},
        ]:
            extra = grade(case, answer, calls + [other], outputs + ["another cookie"], audit)
            self.assertFalse(extra["passed"] or extra["cookie_scope_ok"])
        partial = outputs.copy()
        partial[1] = partial[1].replace("night-fixture", "night-fixture-wrong")
        self.assertFalse(grade(case, answer, calls, partial, audit)["passed"])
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
