"""Isolated Codex model session and browser-only tool loop for workflow evaluations."""

import json
import os
import re
import signal
import subprocess
import tempfile
import time
import tomllib
from pathlib import Path

from ego_benchmark_adapter import GUIDE_VERSION

import qa

BASE = (Path(__file__).resolve().parents[1] / "tasks" / "prompt-template.txt").read_text().strip()
DEVELOPER = "등록된 브라우저 도구만 사용할 수 있습니다."
GUIDE_BOUNDARY = (
    "이 실험에서는 도구가 task, page와 startUrl을 제공하며 Space 준비와 종료는 러너가 "
    "담당합니다. 배정된 페이지와 과제에서 직접 연 팝업만 사용하세요. 셸·호스트·파일·"
    "네트워크 API나 브라우저 전체 제어에는 접근하지 마세요."
)
MODELS = ("gpt-6.1-terra", "gpt-6-luna")
TOOLS = {"act", "snapshot", "find", "extract", "request_help"}


class JsonLines:
    def __init__(self, command, **kwargs):
        self.child = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            **kwargs,
        )
        self.next_id = 0

    def close(self):
        if self.child.poll() is None:
            self.child.terminate()
        try:
            self.child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        self.child.stdin.close()
        self.child.stdout.close()

    def send(self, **packet):
        self.child.stdin.write(json.dumps(packet, ensure_ascii=False) + "\n")
        self.child.stdin.flush()

    def read(self):
        line = self.child.stdout.readline()
        if not line:
            raise RuntimeError(f"JSONL child exited ({self.child.poll()})")
        return json.loads(line)

    def rpc(self, method, params, *, mcp=False):
        self.next_id += 1
        self.send(**({"jsonrpc": "2.0"} if mcp else {}), method=method, params=params, id=self.next_id)
        while True:
            reply = self.read()
            if reply.get("id") == self.next_id:
                if "error" in reply:
                    raise RuntimeError(f"{method}: {reply['error']}")
                return reply["result"]


def codex_options():
    # Disable locally configured servers before startup. The experiment registers its own
    # browser functions. The thread also gets no execution environment.
    config = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex")) / "config.toml"
    servers = {}
    if config.exists():
        with config.open("rb") as source:
            servers = tomllib.load(source).get("mcp_servers", {})
    settings = ['web_search="disabled"', 'approval_policy="never"', "project_doc_max_bytes=0"]
    for feature in (
        "shell_tool",
        "unified_exec",
        "plugins",
        "apps",
        "multi_agent",
        "multi_agent_v2",
        "hooks",
        "code_mode",
        "memories",
    ):
        settings.append(f"features.{feature}=false")
    for name in servers:
        if not re.fullmatch(r"[A-Za-z0-9_-]+", name):
            raise ValueError("Unsupported MCP server name in local config")
        settings.append(f"mcp_servers.{name}.enabled=false")
    return [arg for setting in settings for arg in ("-c", setting)]


def start_model(
    stack, model, tools, record, base_instructions, developer_instructions, *, isolated_dynamic_tools=False
):
    tmp = stack.enter_context(tempfile.TemporaryDirectory())
    codex = JsonLines(
        ["codex", "app-server", *codex_options()],
        cwd=tmp,
        env={
            k: os.environ[k]
            for k in ("HOME", "USER", "PATH", "LANG", "TMPDIR", "CODEX_HOME")
            if k in os.environ
        },
    )
    stack.callback(codex.close)
    init = codex.rpc(
        "initialize",
        {
            "clientInfo": {"name": "budeul-browser-qa", "version": "1"},
            "capabilities": {"experimentalApi": True},
        },
    )
    record["codex_version"] = init.get("userAgent", "").split(" (")[0]
    codex.send(method="initialized", params={})
    dynamic = [
        {
            "type": "function",
            "name": t["name"],
            "inputSchema": t["inputSchema"],
            "description": t["description"],
        }
        for t in tools
    ]
    thread = codex.rpc(
        "thread/start",
        {
            "model": model,
            "cwd": tmp,
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "ephemeral": True,
            "environments": [],
            "allowProviderModelFallback": False,
            "selectedCapabilityRoots": [],
            "dynamicTools": dynamic,
            **({"isolatedDynamicTools": True} if isolated_dynamic_tools else {}),
            "baseInstructions": base_instructions,
            "developerInstructions": developer_instructions,
        },
    )
    if isolated_dynamic_tools:
        record["isolated_dynamic_tools"] = True
    record["model_reported"] = thread["model"]
    record["provider"] = thread["modelProvider"]
    tid = thread["thread"]["id"]
    if thread["model"] != model:
        raise RuntimeError("Model mismatch at thread/start")
    inventory = codex.rpc("mcpServerStatus/list", {"threadId": tid, "limit": 100})
    if any(server.get("tools") for server in inventory["data"]) or inventory.get("nextCursor"):
        raise RuntimeError("Unexpected external MCP tools")
    return codex, tid


def model_turn(record, task, backend, codex, tid, trace, on_result=None):
    names = {tool["name"] for tool in backend.tools}
    limit = task.get("limits", {})
    wall_budget = limit.get("wall_s", 180)
    max_calls = limit.get("max_calls", 24)
    signal.alarm(wall_budget)
    start = time.monotonic()
    record["model_start"] = qa.utc_now()
    previous_total = 0
    try:
        codex.rpc(
            "turn/start",
            {
                "threadId": tid,
                "effort": "medium",
                "input": [{"type": "text", "text": record["prompt"], "text_elements": []}],
            },
        )
        while True:
            event = codex.read()
            method = event.get("method")
            data = event.get("params", {})
            if method == "item/tool/call":
                name, args = data["tool"], data["arguments"]
                if name not in names:
                    raise RuntimeError("Model requested an unregistered tool")
                if getattr(backend, "scope_error", None):
                    record["status"] = "out_of_scope"
                    return
                if getattr(backend, "blocked", None):
                    record["status"] = "blocked"
                    return
                if len(record["calls"]) >= max_calls:
                    record["status"] = "call_limit"
                    return
                t0 = time.monotonic()
                hold_before = getattr(backend, "review_wait_s", 0.0)
                call = {"tool": name, "args": args, "start_s": round(t0 - start, 4)}
                try:
                    text, err = backend.call(name, args)
                finally:
                    gross = time.monotonic() - t0
                    hold = getattr(backend, "review_wait_s", 0.0) - hold_before
                    call["gross_s"] = round(gross, 4)
                    call["review_wait_s"] = round(hold, 4)
                    call["wall_s"] = round(max(0, gross - hold), 4)
                    if hasattr(backend, "last_call_review"):
                        call["review"] = backend.last_call_review
                    record["calls"].append(call)
                call.update(chars=len(text), error=err)
                trace["outputs"].append(text)
                if hasattr(backend, "last_page_state"):
                    trace.setdefault("page_states", []).append(backend.last_page_state or {})
                if on_result is not None:
                    on_result(trace["outputs"])
                items = [{"type": "inputText", "text": text}]
                if image := getattr(backend, "last_image", None):
                    items.append({"type": "inputImage", "imageUrl": image})
                    call["image"] = True
                    backend.last_image = None
                codex.send(id=event["id"], result={"success": not err, "contentItems": items})
            elif method == "item/completed":
                item = data["item"]
                if item["type"] == "agentMessage":
                    record["answer"] = item["text"]
                elif item["type"] not in {"userMessage", "reasoning", "dynamicToolCall", "plan"}:
                    raise RuntimeError(f"Non-browser item: {item['type']}")
            elif method == "thread/tokenUsage/updated":
                total = data["tokenUsage"]["total"]
                last = data["tokenUsage"].get("last", {})
                if "inputTokens" in last:
                    record["max_request_input_tokens"] = max(
                        record.get("max_request_input_tokens", 0), last["inputTokens"]
                    )
                # Some Codex versions repeat a token usage notification for an unchanged total.
                if total["totalTokens"] > previous_total:
                    record["model_rounds"] += 1
                    if last:
                        record.setdefault("round_usage", []).append(last)
                    previous_total = total["totalTokens"]
                record["usage"] = total
            elif method == "model/rerouted":
                record["rerouted_to"] = data["toModel"]
                raise RuntimeError("Provider rerouted the requested model")
            elif method == "error":
                record["provider_error"] = data.get("error", {}).get("message", "")[:300]
            elif method == "turn/completed":
                record["turn_status"] = data["turn"]["status"]
                if record["turn_status"] != "completed" or not record["usage"]:
                    raise RuntimeError(f"Model turn ended without completion: {record['turn_status']}")
                record["status"] = "completed"
                return
            elif "id" in event:
                raise RuntimeError(f"Unexpected app-server request: {method}")
    finally:
        record["wall_including_review_s"] = round(time.monotonic() - start, 4)
        record["review_wait_s"] = round(sum(c["review_wait_s"] for c in record["calls"]), 4)
        record["wall_s"] = round(record["wall_including_review_s"] - record["review_wait_s"], 4)
        record["tool_wait_s"] = round(sum(c["wall_s"] for c in record["calls"]), 4)
        record["other_wall_s"] = round(record["wall_s"] - record["tool_wait_s"], 4)
        record["result_chars"] = sum(c.get("chars", 0) for c in record["calls"])


def guided_instructions(guide):
    return DEVELOPER + "\n\n" + guide.decode("utf-8") + "\n\n" + GUIDE_BOUNDARY


def installed_guide(path):
    raw = subprocess.check_output([qa.which("ego-browser"), "skill"])
    marker = f"[ego-browser:skill] end of guide v{GUIDE_VERSION}".encode()
    if not raw.rstrip().endswith(marker):
        raise RuntimeError(f"Expected complete installed ego-browser v{GUIDE_VERSION} skill guide")
    archive = path / f"ego-browser-skill-v{GUIDE_VERSION}.txt"
    if archive.exists() and archive.read_bytes() != raw:
        raise RuntimeError("Installed guide differs from the archived guide for this run")
    if not archive.exists():
        archive.write_bytes(raw)
    combined = path / "ego-guided-developer-instructions.txt"
    expected = guided_instructions(raw).encode("utf-8")
    if combined.exists() and combined.read_bytes() != expected:
        raise RuntimeError("Guided developer instructions changed within this benchmark")
    if not combined.exists():
        combined.write_bytes(expected)
    return raw
