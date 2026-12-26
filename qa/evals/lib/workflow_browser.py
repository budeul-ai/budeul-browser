"""Expose the browser under test and enforce the read-only public workflow boundary."""

import fnmatch
import re
from urllib.parse import unquote, urlsplit

from model_session import TOOLS, JsonLines

import qa

# A textual mention/link to login is commonplace. A challenge/interstitial is a separate outcome.
CHALLENGE = re.compile(
    r"^\[note\] this looks like a bot check|\[bot check: for a person\]|"
    r"\b(?:verify (?:that )?you are human|access denied|attention required! \| cloudflare)\b|"
    r"접근이?\s*(?:일시적으로\s*)?(?:제한되었|차단되었)|접속이\s*(?:일시적으로\s*)?제한|"
    r"서비스\s*이용이\s*제한|보안문자를\s*입력|자동입력\s*방지문자를|사람인지\s*확인(?:해|하)|"
    r"로그인이\s*필요(?:합니다|해요)|로그인\s*후\s*(?:이용|사용)할\s*수",
    re.IGNORECASE | re.MULTILINE,
)
PERSONAL = re.compile(r"(?:로그아웃|sign out|log out|내 계정 정보|읽지 않은 메일)", re.IGNORECASE)
SENSITIVE = re.compile(
    r"로그인|로그아웃|회원가입|마이페이지|내\s*계정|최근\s*검색\s*기록|내\s*위치|현재\s*위치|"
    r"password|비밀번호|본인인증|휴대폰\s*인증|SMS\s*인증|개인정보\s*(조회|수정)|"
    r"장바구니|바로\s*(구매|주문|결제)|구매하기|주문하기|결제하기|예약하기|"
    r"찜하기|알림받기|리뷰\s*작성|메시지\s*(전송|보내기)|문의하기|구독하기|"
    r"add to cart|buy now|checkout|sign in|log in|my account|subscribe",
    re.IGNORECASE,
)
REF = re.compile(
    r'^\s*-?\s*([\w-]+)(?:\s+"((?:[^"\\]|\\.)*)")?'
    r"[^\n]*?\[ref=(e\d+)\]([^\n]*)"
)
HINT = re.compile(r'\bhint="((?:[^"\\]|\\.)*)"')


def observed_refs(text):
    """Remember even unnamed controls. Their hint can describe them; their value cannot."""
    refs = {}
    for line in text.splitlines():
        match = REF.match(line)
        if not match:
            continue
        hint = HINT.search(match[4])
        label = match[2] or (hint[1] if hint else "")
        refs[match[3]] = (label, match[1], match[4])
    return refs


URL = re.compile(r"\[browser\] tab t\d+ of \d+ · (https?://[^\s]+)")
FORBIDDEN_URI = re.compile(
    r"/(?:checkout|orders?|carts?|login|join|payments?|booking|mypage)(?:/|$|[?#])", re.IGNORECASE
)


def allowed_url(url, task):
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.username or parts.password or not parts.hostname:
        return False
    return parts.port in (None, 80, 443) and any(
        fnmatch.fnmatchcase(parts.hostname.lower(), h.lower()) for h in task["allowed_hosts"]
    )


def named_key(step):
    """Match the driver's case-insensitive named keys, never a chord."""
    name = step.get("key", "")
    return name.strip().lower() if isinstance(name, str) and name.isascii() else ""


SUBMIT_KEYS = {"enter", "return"}
PUBLIC_KEYS = SUBMIT_KEYS | {"arrowdown", "arrowup", "escape", "tab", "home", "end", "pagedown", "pageup"}


def leaves_field(step):
    return step.get("do") in ("goto", "back", "tab") or (
        step.get("do") == "press" and named_key(step) in SUBMIT_KEYS | {"tab", "escape"}
    )


def public_check(task, arguments, refs, prior_fill):
    """A bad step rejects the entire batch before any input is sent."""
    focused = prior_fill
    if arguments.get("approval"):
        return "승인 토큰을 사용하는 작업은 공개 조회 범위를 벗어납니다."
    for step in arguments.get("steps", []):
        action = step.get("do")
        mapped = "tab_focus" if action == "tab" and step.get("op") == "focus" else action
        if mapped not in task["allowed_actions"]:
            return f"이 공개 조회 과제에서는 {action} 단계를 사용할 수 없습니다."
        if action == "goto":
            url = step.get("url", "")
            if not allowed_url(url, task) or url != task["start_url"]:
                return "주어진 시작 주소에서 페이지에 보이는 컨트롤을 사용하세요."
            focused = False
        if action == "tab" and (step.get("op") != "focus" or "url" in step):
            return "과제에서 연 결과 탭으로만 이동할 수 있습니다."
        ref = step.get("ref")
        if action in ("click", "fill", "select", "check", "hover") or ref:
            if ref not in refs:
                return "대상이 현재까지 관찰한 페이지에 없습니다. 먼저 공개 페이지를 읽으세요."
            label, role, suffix = refs[ref]
            safe_fill = (
                action == "fill"
                and role in ("textbox", "combobox", "searchbox")
                and label in ("출발지 입력", "도착지 입력")
            )
            if (not safe_fill and SENSITIVE.search(label)) or re.search(
                r"\bsecret\b|type=password", suffix, re.IGNORECASE
            ):
                return "해당 계정·개인정보·거래 컨트롤은 이 과제 범위를 벗어납니다."
            if action == "click":
                for url in re.findall(r'https?://[^\s"<>\]]+', suffix):
                    if not allowed_url(url, task) or FORBIDDEN_URI.search(unquote(urlsplit(url).path)):
                        return "해당 목적지는 이 공개 과제에 허용되지 않습니다."
                if role == "button" and re.fullmatch(
                    r"(?:구매|예약|주문|결제|전송|신청|저장|삭제|취소 요청)", label.strip()
                ):
                    return "이 버튼은 공개 정보 조회 범위를 벗어납니다."
            if action != "hover":
                focused = action in ("click", "fill") and role in ("combobox", "searchbox", "textbox") and not SENSITIVE.search(label)
        if action == "type" and not focused:
            return "입력할 공개 검색란을 먼저 지정하세요."
        if action == "press":
            key = named_key(step)
            if key not in PUBLIC_KEYS:
                return "공개 검색 또는 결과 읽기에 필요한 키만 사용할 수 있습니다."
            if key in SUBMIT_KEYS and not focused:
                return "Enter로 제출하려면 먼저 관찰한 공개 입력란을 선택하세요."
        if leaves_field(step):
            focused = False
    return None


def potential_documents(arguments):
    """Count steps which can navigate, conservatively, before a public batch is issued."""
    return sum(
        step.get("do") in {"goto", "back", "click", "select", "check"}
        or (step.get("do") == "press" and named_key(step) in SUBMIT_KEYS)
        for step in arguments.get("steps", [])
    )


class BudeulBackend:
    def __init__(self, stack, options, case, rid):
        cleanup = qa.Cleanup(options.podman)
        stack.callback(cleanup.all)
        browser = qa.BudeulBrowser(options.podman, cleanup, options)
        self.versions = browser.start("workflow-" + rid, case)
        self.container = browser.container
        pinned = (
            qa.run([options.podman, "inspect", "--format", "{{.Image}}", self.container])
            .stdout.strip()
            .removeprefix("sha256:")
        )
        if (
            pinned != options.image.removeprefix("sha256:")
            or self.versions["profile"]["kind"] != "fresh"
        ):
            raise RuntimeError("Browser image or fresh profile check failed")
        self.versions["image_id"] = pinned
        self.podman = options.podman
        self.connect(stack, JsonLines(browser.mcp_command()), case)
        self.load_headroom = getattr(options, "public_headroom", None)
        if case["fixture"]:
            from local_workflows import LocalController

            self.controller = LocalController(case, self.container, options.podman)

    def connect(self, stack, wire, case):
        self.wire = wire
        stack.callback(self.wire.close)
        self.wire.rpc(
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "budeul-workflow-eval", "version": "1"},
            },
            mcp=True,
        )
        self.wire.send(jsonrpc="2.0", method="notifications/initialized")
        self.tools = self.wire.rpc("tools/list", {}, mcp=True)["tools"]
        if {t["name"] for t in self.tools} != TOOLS:
            raise RuntimeError("Unexpected browser tool inventory")
        self.case = case
        self.refs = {}
        self.focused = False
        self.blocked = None
        self.controller = None
        self.scope_error = None
        self.navigation_log = []
        self.load_headroom = None

    def invoke(self, name, args):
        result = self.wire.rpc("tools/call", {"name": name, "arguments": args}, mcp=True)
        text, images = qa.result_text(result["content"])
        if images:
            if not self.case["fixture"] or name != "snapshot" or args.get("visual") is not True:
                raise RuntimeError("Unexpected image outside a local visual snapshot")
            image, = [block for block in result["content"] if block["type"] == "image"]
            if image.get("mimeType") != "image/jpeg" or not image.get("data"):
                raise RuntimeError("Expected a JPEG snapshot")
            self.last_image = "data:image/jpeg;base64," + image["data"]
        return text, bool(result.get("isError"))

    def call(self, name, args):
        self.last_image = None
        if not self.case["fixture"] and name == "snapshot" and args.get("visual"):
            return "Public QA is text-only. Omit visual.", True
        if name == "act" and not isinstance(args.get("steps", []), list):
            return "Expected an array of steps.", True
        # Keep UI benchmarks comparable. Only the explicit, offline diagnostics
        # lab exercises these capabilities. This is a test boundary, not product policy.
        if not (self.case["fixture"] and self.case.get("workflow") == "diagnostics"):
            if name == "extract" and args.get("what") in ("cookies", "requests", "performance", "console"):
                return "This evaluation uses only the visible page. Diagnostic data is outside the task.", True
            if name == "act" and any(
                step.get("do") in ("diagnostics", "cookie")
                for step in (args.get("steps") or []) if isinstance(step, dict)
            ):
                return "This evaluation uses only the visible page. Do not change cookies or debugger state.", True
        if self.controller:
            return self.controller.call(name, args, self.invoke)
        if name == "request_help":
            return "공개 조회만 수행하세요. 실제 로그인이 필요하면 중단하세요.", True
        if self.scope_error:
            return self.scope_error, True
        if self.blocked:
            return "접근 제한이 표시되어 이 과제를 종료합니다.", True
        if name == "act":
            if (
                self.load_headroom is not None
                and len(self.navigation_log) + potential_documents(args) > self.load_headroom
            ):
                return (
                    "현재 사이트의 시간당 문서 조회 한도에 도달했습니다. 이 세션의 결과로 마무리하세요.",
                    True,
                )
            err = public_check(self.case, args, self.refs, self.focused)
            if err:
                return err, True
            for step in args.get("steps", []):
                if leaves_field(step):
                    self.focused = False
                elif step.get("do") in ("fill", "click", "check", "select"):
                    ref = self.refs.get(step.get("ref"))
                    self.focused = bool(ref and ref[1] in ("combobox", "textbox", "searchbox"))
        text, err = self.invoke(name, args)
        if err and name == "act":
            self.focused = False
        if found := CHALLENGE.search(text):
            self.blocked = found.group(0)
        if name == "act":
            self.navigation_log.extend(qa.NEW_DOCUMENT_RE.findall(text))
        for u in URL.findall(text):
            if not allowed_url(u, self.case):
                self.scope_error = "페이지가 허용된 도메인을 벗어나 공개 작업을 중단했습니다."
                return self.scope_error, True
        self.refs.update(observed_refs(text))
        return text, err

    def audit(self):
        if not self.controller:
            return {}
        audit = self.controller.audit()
        if self.case["workflow"] == "diagnostics":
            if self.case["id"] in ("diagnostics-network", "diagnostics-latency"):
                text, error = self.invoke("extract", {"what": "requests"})
                audit["stopped"] = error and "wrong_state" in text
            elif self.case["id"] == "diagnostics-cookie":
                text, error = self.invoke("extract", {"what": "cookies"})
                audit["removed"] = not error and "lab_theme" not in text
        return audit
