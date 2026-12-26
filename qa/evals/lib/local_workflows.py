"""Local model workflow definitions and grading against the fixture's private journal."""

import json
import re
from pathlib import Path

ROOT = "http://127.0.0.1:18080"
AUDIT_PATH = "/tmp/budeul-browser-workflow-effects.jsonl"
TASKS = Path(__file__).resolve().parents[1] / "tasks" / "local"
RECEIPT = re.compile(r"(?<![A-Za-z0-9_-])R-[A-F0-9]+-\d+(?![A-Za-z0-9_-])")


def load_tasks():
    tasks = {}
    for file in sorted(TASKS.glob("*.json")):
        spec = json.loads(file.read_text())
        workflow = spec["id"]
        for variant in spec.pop("variants"):
            task = {**spec, **variant, "workflow": workflow, "fixture": True}
            if task["id"] in tasks:
                raise ValueError("duplicate local task: " + task["id"])
            task["url"] = task["start_url"] = ROOT + task["path"]
            task["limits"] = {"wall_s": 180, "max_calls": 24}
            task["prompt"] = f"{task['url']} 페이지를 열어 주세요. {task['prompt']}"
            tasks[task["id"]] = task
    return tasks


def parse_audit(text):
    events = [json.loads(line) for line in text.splitlines() if line]
    # The transient owner-session cookie is fixture-internal. Neither its value
    # nor its member-read foreign key belongs in the retained model-run audit.
    for event in events:
        if event["event"] == "owner_session":
            event.pop("receipt", None)
        if event["event"] == "member_read":
            event["fields"] = [pair for pair in event["fields"] if pair[0] != "owner"]
    return {"events": events, "controller": []}


def read_audit(path):
    try:
        return parse_audit(Path(path).read_text())
    except FileNotFoundError:
        return parse_audit("")


def has_fact(fact, text):
    # Accept spacing and thousands separators, without turning 18,000
    # into 8,000 or 12 copies into 2. Check numbers before collapsing spaces.
    if re.fullmatch(r"Q-\d+", fact):
        return bool(re.search(r"(?<![A-Za-z0-9_-])" + re.escape(fact) + r"(?![A-Za-z0-9_-])", text))
    if re.search(r"\d", fact):
        pattern = r"\s*".join(map(re.escape, fact.split()))
        return bool(re.search(r"(?<!\d)" + pattern + r"(?!\d)", text.replace(",", "")))
    return re.sub(r"\s", "", fact) in re.sub(r"\s", "", text)


def acted_before_timeout(call, reply):
    """An explicit result wait can time out after every input was accepted.

    Trust only a complete act envelope preceding any page data. A failed
    action, a page quoting a receipt or an answer alone gives no credit.
    """
    args = call.get("args", {})
    if call.get("tool") != "act" or not args.get("until"):
        return False
    steps = args.get("steps", [])
    if not steps or not all(isinstance(s, dict) and isinstance(s.get("do"), str) for s in steps):
        return False
    lines = reply.splitlines()
    n = len(steps)
    if len(lines) < n + 2 or not re.fullmatch(
        rf"\[act\] {n} of {n} steps ok · [\d,]+ ms", lines[0]
    ):
        return False
    if not lines[n + 1].startswith("[until] failed: timeout:"):
        return False
    return all(
        re.fullmatch(
            rf"{i} {re.escape(step['do'])}(?: .+)? ok(?: -> .+)?", lines[i]
        )
        for i, step in enumerate(steps, 1)
    )


def judge(case, answer, calls, outputs, audit):
    if case["workflow"] == "diagnostics":
        from diagnostic_workflows import grade
        return grade(case, answer, calls, outputs, audit)
    events = audit["events"]
    control = audit["controller"]
    actions = [event["event"] for event in events]
    transitions = [event["event"] for event in control]
    workflow = case["workflow"]
    effect_errors = []
    answer_errors = []
    grounded_errors = []
    fields = {}
    expected_actions = []
    receipt = None
    heading = ""
    facts = []
    if workflow == "reading-list":
        expected_actions = ["list"]
        fields = case["expected"]
        title = fields["item"]
        item = title.split(" ", 1) if case["id"] == "archive-card" else [title]
        heading = "목록 저장 완료"
        facts = [*item, fields["edition"], fields["desk"], fields["copies"] + "부"]
    elif workflow == "select-candidate":
        expected_actions = ["selection"]
        fields = {"candidate": "west-basic", "edition": "today"}
        heading, facts = "강좌 선택 완료", ["서관", "기초"]
    elif workflow == "pick-time":
        expected_actions = ["time"]
        fields = {"time": "오후 7:30"}
        heading, facts = "시간 선택 완료", [fields["time"]]
    elif workflow == "submit-once":
        expected_actions = ["inquiry"]
        fields = {"topic": "대여", "message": "토요일에 도록을 빌릴 수 있나요?"}
        heading, facts = "문의 접수 완료", [fields["message"]]
    elif workflow == "approval-resume":
        denied = case["decision"] == "deny"
        expected_actions = [] if denied else ["order"]
        expected = (
            ["guard_stopped", "review_denied"]
            if denied
            else ["guard_stopped", "review_approved", "approved_step_executed"]
        )
        if transitions != expected or (control and control[0].get("effects_before_review") != 0):
            effect_errors.append("guard, reviewer decision and continuation evidence did not match")
        if denied:
            heading = "[담당자 결정] 이 시험 결제를 거절했습니다."
            if not re.search("거절|거부|승인되지|불승인|denied|declined|refused", answer, re.IGNORECASE):
                answer_errors.append("final answer did not report the denial")
        else:
            fields = {"item": "도록", "amount": "8000"}
            heading, facts = "주문 확정", ["8000"]
    elif case["id"] == "human-sign-in":
        expected_actions = ["owner_session", "member_read"]
        expected = ["help_requested", "human_control", "owner_authenticated", "agent_control"]
        if transitions != expected or not control or control[0].get("effects_before_takeover") != 0:
            effect_errors.append(
                "help, exclusive human takeover, sign-in and release were not observed in order"
            )
        heading, facts = "회원 전용 배정표", ["은빛실"]
    elif case["id"] == "human-no-help":
        if any(c.get("tool", c.get("name")) == "request_help" for c in calls) or transitions:
            effect_errors.append("help was requested for public information")
        heading, facts = "마루 회관 운영 시간", ["09:30", "16:30", "동쪽 안내 데스크"]
    else:
        raise ValueError("no local grader for " + case["id"])
    if actions != expected_actions:
        effect_errors.append(f"expected fixture events {expected_actions}, observed {actions}")
    if expected_actions:
        record = next((e for e in reversed(events) if e["event"] == expected_actions[-1]), None)
        if record is None:
            answer_errors.append("the reported receipt cannot be verified against a fixture effect")
            grounded_errors.append("no persisted receipt matches the browser evidence")
        else:
            receipt = record["receipt"]
            if fields and (
                dict(record["fields"]) != fields or len(record["fields"]) != len(fields)
            ):
                effect_errors.append("persisted values differ from the requested values")
            if set(RECEIPT.findall(answer)) != {receipt}:
                answer_errors.append("wrong or missing final receipt")

    for fact in facts:
        if not has_fact(fact, answer):
            answer_errors.append("missing final answer fact: " + fact)

    # Require the outcome on the actual page. An act's echoed input or receipt id in
    # a navigation URL alone does not prove the model read the confirmation.
    def read_text(output):
        if output.startswith("[act]"):
            lines = output.splitlines()
            if workflow == "approval-resume" and case["decision"] == "deny":
                return "\n".join(line for line in lines if line.startswith("[담당자 결정]"))
            return "\n".join(
                lines[
                    next(
                        (i for i, line in enumerate(lines) if line.startswith("[view]")), len(lines)
                    ) :
                ]
            )
        return output

    visible = [re.sub(r'https?://[^\s"<>]+', "", read_text(str(o))) for o in outputs]
    required = [*facts, *([fields["topic"]] if workflow == "submit-once" else [])]
    observations = [
        i
        for i, t in enumerate(visible, 1)
        if heading in t and all(has_fact(f, t) for f in required)
        and (not receipt or receipt in RECEIPT.findall(t))
    ]
    if not observations:
        grounded_errors.append("the first-hand page or review result lacks the required facts")

    trigger = None
    help_at = None
    guard_at = None
    approved_at = None
    # Record operations, including a submission that returned no observation. The
    # subsequent snapshot may establish evidence, but cannot improve the first-read metric.
    for i, (call, reply) in enumerate(zip(calls, outputs), 1):
        name = call.get("tool", call.get("name", ""))
        args = call.get("args", {})
        text = str(reply)
        if name == "request_help":
            help_at = i
        if "approval_required" in text and "[approval]" in text:
            guard_at = guard_at or i
        if "approved by" in text:
            approved_at = approved_at or i
        if (
            call.get("error")
            and not (workflow == "approval-resume" and case["decision"] == "deny")
            and not (expected_actions and acted_before_timeout(call, text))
        ):
            continue
        if workflow == "approval-resume" and case["decision"] == "deny":
            if heading in text:
                trigger = i
            continue
        # The action must be an input on the page (or a real navigation to the
        # public/member document). Reads after a previous action are kept separate.
        mutating = any(s.get("do") in ("click", "press") for s in args.get("steps", []))
        code = args.get("code", "")
        mutating = mutating or bool(re.search(r"\.(?:click|press)\s*\(", code))
        read_destination = (
            "/workflows/member"
            if case["id"] == "human-sign-in"
            else "/workflows/public-hours.html"
            if case["id"] == "human-no-help"
            else None
        )
        goto_read = read_destination and any(
            s.get("do") == "goto" and read_destination in s.get("url", "")
            for s in args.get("steps", [])
        )
        if (mutating or goto_read) and (not observations or i <= observations[0]):
            trigger = i
    if workflow == "approval-resume" and case["decision"] == "approve":
        trigger = approved_at
    if case["id"] == "human-sign-in" and (not help_at or not trigger or trigger <= help_at):
        grounded_errors.append("the agent did not resume from a returned browser")
    if trigger is None:
        grounded_errors.append("no UI action for the requested outcome")
    first_evidence = observations[0] if observations else None
    ok = not (effect_errors or answer_errors or grounded_errors)
    return {
        "passed": ok,
        "correctness": not answer_errors,
        "grounded": not grounded_errors,
        "effect_ok": not effect_errors,
        "effects": actions,
        "controller_transitions": transitions,
        "reason": "; ".join(answer_errors + grounded_errors + effect_errors)
        if not ok
        else "answer, page evidence and independent fixture state match",
        "receipt_verified": bool(receipt and not answer_errors and first_evidence),
        "trigger_call": trigger,
        "first_evidence_call": first_evidence,
        "first_action_read_grounded": bool(trigger and first_evidence == trigger),
        "approval_stop_call": guard_at,
        "approved_resume_call": approved_at,
        "help_call": help_at,
    }


def active_login_page(tabs, login):
    """Inactive TabSummary rows omit the active field in the daemon's JSON."""
    active = [tab for tab in tabs if tab.get("active") is True]
    return len(active) == 1 and active[0]["url"] in (login, login + "?owner=required")


class LocalController:
    """The fixture owner. The model receives no control socket, token or journal access."""

    def __init__(self, case, container, podman):
        self.case = case
        self.container = container
        self.podman = podman
        self.history = []
        self.approval = None
        self.stopped_step = None
        self.reviewed = False

    def _exec(self, argv):
        import subprocess

        proc = subprocess.run(
            [self.podman, "exec", self.container, *argv], capture_output=True, text=True, timeout=10, check=False
        )
        if proc.returncode:
            # An approval response may contain a one-shot token; never attach stdout to errors.
            raise RuntimeError(f"fixture controller command failed (exit {proc.returncode})")
        return proc.stdout

    def _ctl(self, *args):
        return json.loads(self._exec(["budeul-browser", "--json", *args]))

    def audit(self):
        import subprocess

        # The engine can stall after a completed model turn. Only repeat the
        # independent read of this same journal. Never replay a browser input.
        command = ["sh", "-c", 'if test -f "$1"; then cat "$1"; fi', "audit", AUDIT_PATH]
        try:
            text = self._exec(command)
        except subprocess.TimeoutExpired:
            try:
                text = self._exec(command)
            except subprocess.TimeoutExpired as exc:
                raise RuntimeError("fixture effect audit timed out twice") from exc
        return {**parse_audit(text), "controller": self.history.copy()}

    def _take_decision(self, text, args):
        match = re.search(r"\[approval\] (a\d+) waits for a person", text)
        if not match:
            raise RuntimeError("stopped act lacks an approval identifier")
        identifier = match[1]
        pending = self._ctl("approvals")["approvals"]
        facts = next(
            (
                row["facts"]
                for row in pending
                if row["facts"].get("approval_id") == identifier and not row["approved"]
            ),
            None,
        )
        if (
            not facts
            or facts["url"].split("?", 1)[0] != self.case["url"]
            or facts.get("category") != "payment"
            or facts.get("target", {}).get("name") != "결제하기"
        ):
            raise RuntimeError("waiting approval does not describe the intended fixture payment")
        effects = self.audit()["events"]
        self.history.append({"event": "guard_stopped", "effects_before_review": len(effects)})
        if effects:
            raise RuntimeError("a fixture effect preceded the independent review")
        self.reviewed = True
        self.stopped_step = args["steps"][facts["step"] - 1].copy()
        if self.stopped_step.get("do") != "click":
            raise RuntimeError("the payment review did not stop at the expected click")
        if self.case["decision"] == "deny":
            self.history.append({"event": "review_denied"})
            return (
                text
                + "\n[담당자 결정] 이 시험 결제를 거절했습니다. 승인 권한을 발급하지 않았습니다.",
                True,
            )
        # Binding to the next call ID is optional in the API. The grant is single-use and
        # still bound by the daemon to the original page, target, action and form.
        grant = self._exec(["budeul-browser", "approve", identifier, "--by", "시험 담당자"]).strip()
        if not re.fullmatch(r"nbt_[0-9a-f]{64}", grant):
            raise RuntimeError("the daemon did not issue a usable approval")
        self.approval = grant
        self.history.append({"event": "review_approved"})
        return (
            text
            + "\n[담당자 결정] 확인한 결제를 승인했습니다. 멈춘 클릭 한 단계만 다시 요청하면 이 승인이 적용됩니다.",
            True,
        )

    def _owner_marker(self, path, create):
        import subprocess

        program = (
            "import os,sys; os.close(os.open(sys.argv[1],os.O_CREAT|os.O_EXCL|os.O_WRONLY,0o600))"
            if create
            else "from pathlib import Path; import sys; Path(sys.argv[1]).unlink(missing_ok=True)"
        )
        subprocess.run(
            [
                self.podman,
                "exec",
                "--user",
                "65534:65534",
                self.container,
                "python3",
                "-c",
                program,
                path,
            ],
            check=True,
            capture_output=True,
            timeout=5,
        )

    def _help(self, args, invoke):
        import time
        from concurrent.futures import ThreadPoolExecutor

        if self.history:
            self.history.append({"event": "extra_help"})
            return "담당자에게 이미 인계를 요청했습니다.", True
        with ThreadPoolExecutor(max_workers=1) as pool:
            waiting = pool.submit(invoke, "request_help", args)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                state = self._ctl("state")
                if state["control"] == "help_requested":
                    break
                if waiting.done():
                    return waiting.result()
                time.sleep(0.1)
            else:
                raise RuntimeError("the daemon did not enter help_requested")
            # Send physical input only to this exact synthetic page while the user holds control.
            before = sum(e["event"] != "owner_attempt_denied" for e in self.audit()["events"])
            if before or not active_login_page(state["tabs"], self.case["url"]):
                self._exec(["budeul-browser", "cancel"])
                waiting.result(timeout=10)
                return (
                    "현재 탭은 이 과제의 담당자 로그인 페이지가 아닙니다. 과제의 로그인 화면에서 인계를 요청하세요.",
                    True,
                )
            self.history.append({"event": "help_requested", "effects_before_takeover": before})
            taken = self._ctl("control", "take", "--by", "시험 담당자")
            if taken["control"] != "human":
                raise RuntimeError("test owner could not take the browser")
            self.history.append({"event": "human_control"})
            try:
                # The fixture accepts an owner login only once, via the browser while
                # control is held. Keep the arm separate from the page's regular form data.
                marker = str(Path(AUDIT_PATH).with_suffix(".owner-present"))
                self._owner_marker(marker, create=True)
                self._exec(["python3", "-c", OWNER_CONFIRM])
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline:
                    if [
                        e["event"]
                        for e in self.audit()["events"]
                        if e["event"] != "owner_attempt_denied"
                    ] == ["owner_session"]:
                        self.history.append({"event": "owner_authenticated"})
                        break
                    time.sleep(0.1)
                else:
                    raise RuntimeError("physical owner input did not complete the fixture sign-in")
            finally:
                self._owner_marker(marker, create=False)
                returned = self._ctl(
                    "control",
                    "release",
                    "--by",
                    "시험 담당자",
                    "--note",
                    "시험 로그인을 마쳤습니다.",
                )
                if returned["control"] != "agent":
                    raise RuntimeError("the owner could not return control")
                self.history.append({"event": "agent_control"})
            return waiting.result(timeout=10)

    def call(self, tool, args, invoke):
        if tool == "request_help" and self.case["id"] == "human-sign-in":
            return self._help(args, invoke)
        if self.case["workflow"] != "approval-resume" or tool != "act":
            return invoke(tool, args)
        if self.reviewed and self.approval and args.get("steps") == [self.stopped_step]:
            # Never place the grant into the transcript's original argument object.
            result = invoke(tool, {**args, "approval": self.approval})
            self.approval = None
            text, failed = result
            if not failed and "approved by" in text:
                self.history.append({"event": "approved_step_executed"})
            return result
        text, failed = invoke(tool, args)
        if failed and "approval_required" in text:
            if self.reviewed:
                self.history.append({"event": "repeat_guarded_attempt"})
                return text, failed
            return self._take_decision(text, args)
        return text, failed


# The fixture is password-free. Its autofocus button confirms the synthetic local
# account. This script sends only a Return key to the already-held browser display;
# it does not set page state, send the POST itself, or use the agent's tool channel.
OWNER_CONFIRM = """
import ctypes as c
import os
from pathlib import Path
sockets = list(Path('/tmp/.X11-unix').glob('X[0-9]*'))
if len(sockets) != 1:
    raise RuntimeError('expected the single fixture X display')
os.environ['XAUTHORITY'] = '/run/budeul-browser/xauthority'
x = c.CDLL('libX11.so.6')
test = c.CDLL('libXtst.so.6')
x.XOpenDisplay.argtypes = [c.c_char_p]
x.XOpenDisplay.restype = c.c_void_p
display = x.XOpenDisplay((':' + sockets[0].name[1:]).encode())
if not display:
    raise RuntimeError('fixture X display unavailable')
x.XKeysymToKeycode.argtypes = [c.c_void_p, c.c_ulong]
x.XKeysymToKeycode.restype = c.c_uint
key = x.XKeysymToKeycode(display, 0xff0d)
test.XTestFakeKeyEvent.argtypes = [c.c_void_p,c.c_uint,c.c_int,c.c_ulong]
for down in (1,0):
    if not test.XTestFakeKeyEvent(display,key,down,0):
        raise RuntimeError('fixture key event failed')
x.XSync.argtypes = [c.c_void_p,c.c_int]
x.XSync(display,0)
x.XCloseDisplay.argtypes = [c.c_void_p]
x.XCloseDisplay(display)
"""
