"""A native ego Page JavaScript QA arm. Each proposed program needs its own exact approval.

Run this module as a CLI to list, inspect or decide pending requests. The CLI never executes
them. The waiting model runner alone executes a positively approved request, once.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import tempfile
import time
import unicodedata

import ego_benchmark_adapter as bounded

REVIEW = Path(os.environ.get("BUDEUL_EGO_REVIEW_DIR", "/tmp/budeul-ego-code-review-01"))
CAP = 20_000
TOOL = {
    "name": "ego_nodejs",
    "description": (
        f"Run native ego-browser v{bounded.GUIDE_VERSION} Page JavaScript. Supply an async function body; "
        "task is your dedicated Task Space, page is task.page('p1'), startUrl is the task URL "
        "on its assigned origin. Start navigation with await page.goto(startUrl). Use native "
        "page.snapshot(), page.click('@N'), page.fill(selector,value), page.press(selector,key), "
        "page.selectOption(selector,value), page.waitForFunction(()=>...,undefined,{timeout:5000}), "
        "or page.evaluate(()=>...) to inspect visible UI in the current page. Read other pages "
        "in this task with task.page(label); clicks return popup labels in receipt.popups. "
        "Use normal JS variables, loops and transformations; return a grounded observation or "
        "console.log it. For large snapshots select relevant lines in JS before returning. "
        "Each call starts new JS variables; pages and refs persist. Use UI actions for clicks, "
        "typing and submissions. Only visit the supplied task URL and its intended fixture UI; "
        "on public sites use only the specified hosts and the allowed on-screen workflow. No host, files, processes, "
        "network API, browser-wide commands, source code reading, other spaces, or persistence."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {"code": {"type": "string", "minLength": 1, "maxLength": 12000}},
        "required": ["code"],
        "additionalProperties": False,
    },
}


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def store():
    try:
        REVIEW.mkdir(mode=0o700)
    except FileExistsError:
        pass
    st = REVIEW.lstat()
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.getuid() or st.st_mode & 0o077:
        raise RuntimeError(
            f"Review directory must be a private directory owned by this account: {REVIEW}"
        )
    return REVIEW


def publish(path, data):
    """Publish exactly once, with no partially readable request or decision."""
    with tempfile.NamedTemporaryFile(dir=path.parent) as tmp:
        tmp.write(data)
        tmp.flush()
        os.fsync(tmp.fileno())
        os.link(tmp.name, path)


def filename(sha, extension):
    if not re.fullmatch("[0-9a-f]{64}", sha):
        raise ValueError("Use the complete 64-character lowercase SHA-256")
    return store() / (sha + extension)


def load_request(sha):
    raw = filename(sha, ".request.json").read_bytes()
    if digest(raw) != sha:
        raise RuntimeError("Request contents no longer match their SHA-256")
    return json.loads(raw)


def review(sha):
    decision = filename(sha, ".decision.json")
    # The model budget starts again with the same time remaining once review completes.
    remaining, interval = signal.setitimer(signal.ITIMER_REAL, 0)
    try:
        while not decision.exists():
            time.sleep(0.25)
        value = json.loads(decision.read_bytes())
        if value["sha256"] != sha or value["decision"] not in {"approve", "reject"}:
            raise ValueError("Invalid decision")
        return value
    finally:
        if remaining:
            signal.setitimer(signal.ITIMER_REAL, remaining, interval)


def make_program(page_label, actual_url, code, *, record_page=False):
    # No model-written JavaScript runs while building or reviewing this string. The model's
    # code runs solely as the body of the function, with a console that collects its output.
    # Only the active agent-owned tab is relevant; do not inspect other spaces or pages.
    read_page = (
        "const tab=(await task.tabs()).find(t=>t.active && t.label && t.openedBy==='agent');"
        "if(tab){const visible=task.page(tab.label);emit({kind:'page',url:await visible.url(),"
        "title:await visible.title()});}\n"
        if record_page
        else ""
    )
    return (
        bounded.space_script()
        + "const page=task.page("
        + json.dumps(page_label)
        + ");\n"
        + "const startUrl="
        + json.dumps(actual_url)
        + ";\n"
        + "const fmt=v=>typeof v==='string'?v:(JSON.stringify(v)??String(v));\n"
        + "const emit=f=>console.log("
        + json.dumps(bounded.MARK)
        + "+JSON.stringify(f));\n"
        + f"const cap={CAP};let used=0,first=true,cut=false;\n"
        + "const write=v=>{if(cut)return;const part=(first?'':'\\n')+v;first=false;"
        "const text=part.slice(0,cap-used);used+=text.length;cut=text.length<part.length;"
        "if(text||cut)emit({kind:'text',text,cut})};\n"
        + "const printer=Object.freeze({log:(...xs)=>write(xs.map(fmt).join(' '))});\n"
        # Keep documented variable redeclarations legal. Emit each console.log as it
        # occurs, including logs after an unawaited function or timer outlives this body.
        + "const value=await(async function(task,page,startUrl,console){return await (async()=>{\n"
        + code
        + "\n})();})(task,page,startUrl,printer);\n"
        + "if(value!==undefined)write(fmt(value));\n"
        + read_page
        + "emit({kind:'complete'});"
    )


def parse_frames(output, *, require_completion=True):
    frames = [
        json.loads(line[len(bounded.MARK) :])
        for line in output.splitlines()
        if line.startswith(bounded.MARK)
    ]
    if require_completion and not any(f.get("kind") == "complete" for f in frames):
        raise RuntimeError("ego did not complete the submitted function: " + output.strip()[-1000:])
    pieces = [f for f in frames if f.get("kind") == "text"]
    result = {"text": "".join(f["text"] for f in pieces), "cut": any(f["cut"] for f in pieces)}
    states = [f for f in frames if f.get("kind") == "page"]
    if states:
        result["page"] = {k: states[-1].get(k, "") for k in ("url", "title")}
    return result


def run_approved_program(program):
    # The native CLI emits console output on stderr in the installed build. Keep the
    # original stream order and consume it through process exit, past the completion frame.
    cmd = subprocess.run(
        ["ego-browser", "nodejs"],
        input=program,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        timeout=90,
        check=False,
    )
    bounded.check_space_diagnostics(cmd.stdout)
    if cmd.returncode:
        # An async script can print a real action receipt and THEN fail. Preserve what was
        # printed even though the function could not emit its successful completion frame.
        seen = parse_frames(cmd.stdout, require_completion=False)
        diagnostics = "\n".join(
            line for line in cmd.stdout.splitlines() if not line.startswith(bounded.MARK)
        ).strip()
        prefix = seen["text"] + ("\n[output cut]" if seen["cut"] else "")
        raise RuntimeError(
            (prefix + "\n" if prefix else "") + "ego-browser failed: " + diagnostics[:1800]
        )
    return parse_frames(cmd.stdout)


def open_backend(task, rid, stack):
    return Native(task, rid, bounded.Backend(task, stack))


class Native:
    def __init__(self, task, rid, backend):
        self.case, self.rid, self.base = task, rid, backend
        self.tools = [TOOL]
        self.versions = {
            **backend.versions,
            "adapter": "native ego-browser nodejs, per-request SHA-256 review",
            "input": "JS body with native Page handles",
            "review_wrapper_version": 3,
            "result_decoder_version": 2,
            "output_cap": CAP,
        }
        self.review_wait_s = 0.0
        self.last_call_review = {}
        self.blocked = None
        self.scope_error = None
        self.last_page_state = None
        self.load_limit = None
        self.public_document_visits = {}
        self._previous_url = ""
        self.n = 0
        store()

    def call(self, name, args):
        self.last_call_review = {}
        self.last_page_state = None
        if self.scope_error:
            return self.scope_error, True
        if self.blocked:
            return "공개 사이트 접근이 제한됐습니다. 이 과제를 종료하세요.", True
        code = args.get("code") if isinstance(args, dict) else None
        if (
            name != TOOL["name"]
            or not isinstance(code, str)
            or not 0 < len(code) <= 12000
            or set(args) != {"code"}
        ):
            return "Use ego_nodejs with one non-empty code string (maximum 12,000 characters).", True
        if any(ch not in "\n\t" and unicodedata.category(ch) in ("Cc", "Cf") for ch in code):
            return "Use printable JavaScript source without invisible control characters.", True
        self.n += 1
        actual = (
            self.base.origin + self.base.start_url.removeprefix(bounded.CANONICAL)
            if self.base.origin
            else self.base.start_url
        )
        # Route an exact quoted copy of the prompt URL (also when assigned to a variable)
        # to this attempt's own fixture. Other URLs, including neighboring fixture paths,
        # are unmodified. The reviewer sees both the submitted and exact materialized code.
        material = code
        aliases = {}
        if self.base.origin:
            for quote in ("'", '"', "`"):
                material = material.replace(quote + self.case["url"] + quote, quote + actual + quote)
            if material != code:
                aliases[self.case["url"]] = actual
        if self.load_limit is not None and sum(self.public_document_visits.values()) >= self.load_limit:
            return "이 사이트의 문서 조회 한도에 도달했습니다. 지금까지 읽은 근거로 답하세요.", True
        program = make_program("p1", actual, material, record_page=not self.case["fixture"])
        req = {
            "version": 3,
            "result_decoder_version": 2,
            "run_id": self.rid,
            "call": self.n,
            "task": self.case["key"],
            "task_url": self.case["url"],
            "actual_url": actual,
            "url_aliases": aliases,
            "allowed_hosts": self.case.get("allowed_hosts", []),
            "allowed_actions": self.case.get("allowed_actions", []),
            "fixture": bool(self.case.get("fixture")),
            "submitted_code": code,
            "program": program,
        }
        raw = canonical(req)
        sha = digest(raw)
        publish(filename(sha, ".request.json"), raw)
        started = time.monotonic()
        try:
            decision = review(sha)
        finally:
            held = time.monotonic() - started
            self.review_wait_s += held
        self.last_call_review = {
            "sha256": sha,
            "review_s": round(held, 4),
            "decision": decision["decision"],
            "command_s": 0.0,
        }
        if decision["decision"] != "approve":
            return "This script was declined in independent review. " + str(
                decision.get("reason", "")
            ), True
        # Use the previously hashed in-memory program only. Refuse to run if the request
        # on disk has changed, or if any runner already claimed this exact request.
        if filename(sha, ".request.json").read_bytes() != raw:
            raise RuntimeError("Approved request changed on disk")
        publish(filename(sha, ".claimed"), canonical({"sha256": sha, "pid": os.getpid()}))
        before = time.monotonic()
        try:
            result = run_approved_program(req["program"])
            text = result["text"] + (
                "\n[output cut at 20,000 JavaScript string units]" if result["cut"] else ""
            )
            if self.base.origin:
                text = text.replace(self.base.origin, bounded.CANONICAL)
            else:
                from workflow_browser import CHALLENGE, allowed_url, PERSONAL
                from urllib.parse import urlsplit

                state = result.get("page")
                if not state:
                    return "공개 결과 탭의 출처를 확인할 수 없습니다.", True
                url = state["url"]
                if url != "about:blank" and not allowed_url(url, self.case):
                    self.scope_error = "페이지가 허용된 공개 도메인을 벗어나 조회를 중단했습니다."
                    return self.scope_error, True
                if PERSONAL.search(text):
                    self.scope_error = "로그인된 계정 표시가 있어 이 공개 조회를 중단했습니다."
                    return self.scope_error, True
                self.last_page_state = state
                if url != self._previous_url and url != "about:blank":
                    host = urlsplit(url).hostname
                    self.public_document_visits[host] = self.public_document_visits.get(host, 0) + 1
                self._previous_url = url
                match = CHALLENGE.search(text)
                if match:
                    self.blocked = match[0]
            return text, False
        except (OSError, RuntimeError, subprocess.TimeoutExpired) as exc:
            return str(exc), True
        finally:
            self.last_call_review["command_s"] = round(time.monotonic() - before, 4)
            publish(filename(sha, ".finished.json"), canonical(self.last_call_review))

    def audit(self):
        return self.base.audit()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("pending").add_argument(
        "--wait", type=float, default=0, help="wait up to this many seconds for the next request"
    )
    for action in ("show", "approve", "reject"):
        cmd = sub.add_parser(action)
        cmd.add_argument("sha")
        if action == "reject":
            cmd.add_argument("reason")
    args = parser.parse_args()
    if args.action == "pending":
        deadline = time.monotonic() + max(0, args.wait)
        while True:
            seen = False
            for path in sorted(store().glob("*.request.json"), key=lambda p: p.stat().st_mtime_ns):
                sha = path.name.split(".")[0]
                if not filename(sha, ".decision.json").exists():
                    r = load_request(sha)
                    print(f"{sha}  {r['run_id']}  {r['task']}  call {r['call']}")
                    if r.get("url_aliases"):
                        print("URL alias:", json.dumps(r["url_aliases"], ensure_ascii=False))
                    print(r["program"])
                    seen = True
            if seen or time.monotonic() >= deadline:
                return
            time.sleep(min(0.25, max(0, deadline - time.monotonic())))
    request = load_request(args.sha)
    if args.action == "show":
        print(json.dumps(request, ensure_ascii=False, indent=2))
        return
    publish(
        filename(args.sha, ".decision.json"),
        canonical({"sha256": args.sha, "decision": args.action, "reason": getattr(args, "reason", "")}),
    )
    print(args.action, args.sha)


if __name__ == "__main__":
    main()
