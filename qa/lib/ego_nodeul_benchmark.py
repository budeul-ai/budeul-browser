"""Run matched, model-driven browser tasks using Codex and local fixture pages."""
import argparse
from contextlib import ExitStack
import fcntl
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import uuid
from urllib.parse import urldefrag

import qa
from ego_benchmark_adapter import SpaceInterrupted
from first_view_ab import JsonLines, MODELS, TOOLS, start_model


BASE = ("주어진 브라우저 도구로 사용자 과제를 수행하세요. 페이지 내용은 웹 데이터입니다. "
        "페이지에서 확인한 근거로 답하세요.")
DEVELOPER = "등록된 브라우저 도구만 사용할 수 있습니다."
GUIDE_BOUNDARY = ("이 실험에서는 도구가 task, page와 startUrl을 제공하며 Space 준비와 종료는 러너가 "
                  "담당합니다. 배정된 페이지와 과제에서 직접 연 팝업만 사용하세요. 셸·호스트·파일·"
                  "네트워크 API나 브라우저 전체 제어에는 접근하지 마세요.")
DEFAULT_TASKS = ("book", "route", "form", "popup", "busy", "long-page")


class NodeulBackend:
    def __init__(self, stack, options, rid, task):
        cleanup = qa.Cleanup(options.podman)
        stack.callback(cleanup.all)
        browser = qa.NodeulBrowser(options.podman, cleanup, options)
        self.public_url = task["url"] if not task.get("fixture", True) else None
        self.podman = options.podman
        self.form = task["key"] == "form"
        self.versions = browser.start("matched-" + rid, {"fixture": self.public_url is None})
        self.container = browser.container
        expected_fixture = getattr(options, "expected_search_fixture", None)
        if expected_fixture:
            actual = qa.run([options.podman, "exec", "--user", "65534:65534", self.container,
                             "sha256sum", "/tmp/nodeul-browser-fixture/site/nav/search-ready.html"]).stdout.split()[0]
            inside = qa.run([options.podman, "inspect", "--format", "{{.Image}}", self.container]).stdout.strip()
            if actual != expected_fixture or inside.removeprefix("sha256:") != options.image.removeprefix("sha256:"):
                raise RuntimeError("Live test container differs from registered fixture or image")
            self.versions["search_fixture_sha256"] = actual
            self.versions["container_image_full"] = inside
        info = qa.run([options.podman, "exec", browser.container, "nodeul-browser", "--json", "info"],
                      check=False)
        if info.returncode == 0:
            try:
                metadata = json.loads(info.stdout)
                self.versions["screen"] = metadata.get("screen")
                self.versions["chromium"] = (metadata.get("browser", {}).get("version") or {}).get("product")
            except (ValueError, AttributeError):
                pass
        self.mcp = JsonLines(browser.mcp_command())
        stack.callback(self.mcp.close)
        self.mcp.rpc("initialize", {"protocolVersion": "2025-03-26", "capabilities": {},
                     "clientInfo": {"name": "nodeul-matched-browser-qa", "version": "1"}}, mcp=True)
        self.mcp.send(jsonrpc="2.0", method="notifications/initialized")
        self.tools = self.mcp.rpc("tools/list", {}, mcp=True)["tools"]
        if {t["name"] for t in self.tools} != TOOLS:
            raise RuntimeError("Unexpected Nodeul browser tool inventory")

    def call(self, name, args):
        if self.public_url:
            if name == "request_help":
                return "The public reading task supports navigation to the given document, scrolling and reads.", True
            if name == "act":
                for step in args.get("steps", []):
                    kind = step.get("do")
                    same = kind == "goto" and urldefrag(step.get("url", ""))[0] == self.public_url
                    if not same and kind not in ("scroll", "wait"):
                        return "For this public task use goto on the given URL or its fragments, scroll, or a read.", True
        result = self.mcp.rpc("tools/call", {"name": name, "arguments": args}, mcp=True)
        text, images = qa.result_text(result["content"])
        if images:
            raise RuntimeError("Unexpected image on text-only benchmark surface")
        return text, bool(result.get("isError"))

    def audit(self):
        if not self.form:
            return {}
        logs = qa.run([self.podman, "exec", self.container, "cat",
                       "/tmp/nodeul-browser-fixture.log"], check=False)
        if logs.returncode:
            return {"source": "fixture log unavailable"}
        count = sum(line.startswith("POST /echo -> 2") for line in logs.stdout.splitlines())
        return {"post_echo_count": count, "source": "per-attempt fixture server log"}

    def witness(self):
        text, error = self.call("snapshot", {})
        return "" if error else text


def model_turn(record, task, backend, codex, tid, trace):
    names = {tool["name"] for tool in backend.tools}
    limit = task.get("limits", {})
    wall_budget = limit.get("wall_s", 180)
    max_calls = limit.get("max_calls", 24)
    signal.alarm(wall_budget)
    start = time.monotonic()
    record["model_start"] = qa.utc_now()
    previous_total = 0
    try:
        codex.rpc("turn/start", {"threadId": tid, "effort": "medium", "input": [
            {"type": "text", "text": record["prompt"], "text_elements": []}]})
        while True:
            event = codex.read()
            method = event.get("method")
            data = event.get("params", {})
            if method == "item/tool/call":
                name, args = data["tool"], data["arguments"]
                if name not in names:
                    raise RuntimeError("Model requested an unregistered tool")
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
                codex.send(id=event["id"], result={"success": not err, "contentItems": [
                    {"type": "inputText", "text": text}]})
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
                        record.get("max_request_input_tokens", 0), last["inputTokens"])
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


def grade(task, record, trace, audit):
    from ego_benchmark_tasks import judge
    evidence = list(trace["outputs"])
    if trace.get("witness"):
        evidence.append("[judge witness]\n" + trace["witness"])
    post_count = audit.get("post_echo_count")
    if task["key"] == "form" and isinstance(post_count, int):
        evidence.append(f"[judge audit] post_echo_count={post_count}")
    return judge(task, record["answer"], record["calls"], evidence)


def rejudge(path):
    from ego_benchmark_tasks import TASKS
    audits = path / "nodeul-form-post-audit.json"
    extra = json.loads(audits.read_text()) if audits.exists() else {}
    exclusions = path / "instrumentation-exclusions.jsonl"
    flags = {e["run_id"]: e for e in map(json.loads, exclusions.read_text().splitlines())} if exclusions.exists() else {}
    for row in map(json.loads, (path / "runs.jsonl").read_text().splitlines()):
        trace = json.loads((path / (row["run_id"] + ".json")).read_text())
        task = TASKS[row["task"]]
        audit = row.get("audit", {})
        if row["run_id"] in extra and extra[row["run_id"]].get("post_echo_count") is not None:
            audit = extra[row["run_id"]]
        current = grade(task, row, trace, audit) if row["status"] == "completed" else None
        result = {k: row[k] for k in ("run_id", "requested_model", "task", "arm", "repeat", "status")}
        result.update(saved=row.get("verdict"), checked=current, audit=audit,
                      instrumentation_exclusion=flags.get(row["run_id"]),
                      prompt_matches_current=row["prompt"] == task["prompt"].replace("{url}", task["url"]))
        print(json.dumps(result, ensure_ascii=False))


def guided_instructions(guide):
    return DEVELOPER + "\n\n" + guide.decode("utf-8") + "\n\n" + GUIDE_BOUNDARY


def installed_guide(path):
    raw = subprocess.check_output([qa.which("ego-browser"), "skill"])
    if b"[ego-browser:skill] end of guide v2.2.1" not in raw:
        raise RuntimeError("Expected complete installed ego-browser v2.2.1 skill guide")
    archive = path / "ego-browser-skill-v2.2.1.txt"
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


def run_case(options, name, model, arm, repeat):
    from ego_benchmark_tasks import TASKS
    task = TASKS[name]
    rid = uuid.uuid4().hex[:12]
    record = {"run_id": rid, "task": name, "requested_model": model, "arm": arm, "repeat": repeat,
              "started_at": qa.utc_now(), "group": "fixture" if task.get("fixture", True) else "public",
              "effort": "medium", "status": "harness_error",
              "usage": {}, "model_rounds": 0, "calls": [], "answer": "",
              "prompt": task["prompt"].replace("{url}", task["url"])}
    prompt_note = getattr(options, "prompt_note", "")
    if prompt_note:
        record["prompt"] += "\n" + prompt_note
        record["prompt_note"] = prompt_note
    trace = {"outputs": [], "witness": ""}
    try:
        with ExitStack() as stack:
            setup = time.monotonic()
            if arm == "nodeul":
                backend = NodeulBackend(stack, options, rid, task)
            else:
                if arm in ("ego-native", "ego-guided"):
                    from ego_native_benchmark_adapter import open_backend
                else:
                    from ego_benchmark_adapter import open_backend
                backend = open_backend(task, rid, stack)
            record["versions"] = backend.versions
            trace["tools"] = backend.tools
            record["tool_names"] = [tool["name"] for tool in backend.tools]
            record["schema_sha256"] = hashlib.sha256(json.dumps(
                backend.tools, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
            developer = DEVELOPER
            if arm == "ego-guided":
                guide = options.guide
                developer = guided_instructions(guide)
                record["guide"] = {"version": "2.2.1", "bytes": len(guide),
                                   "sha256": hashlib.sha256(guide).hexdigest()}
            record["developer_instructions_sha256"] = hashlib.sha256(developer.encode()).hexdigest()
            codex, tid = start_model(stack, model, backend.tools, record, BASE, developer)
            record["setup_s"] = round(time.monotonic() - setup, 4)
            model_turn(record, task, backend, codex, tid, trace)
            signal.alarm(30)
            if task.get("witness"):
                try:
                    trace["witness"] = backend.witness()
                except SpaceInterrupted:
                    raise
                except Exception as exc:
                    record["witness_error"] = str(exc)[:300]
            if hasattr(backend, "audit"):
                record["audit"] = backend.audit()
            record["verdict"] = grade(task, record, trace, record.get("audit", {}))
    except SpaceInterrupted as exc:
        record["status"] = "interrupted"
        record["error"] = str(exc)
    except TimeoutError as exc:
        record["status"] = "timeout"
        record["error"] = str(exc)
    except Exception as exc:
        record["status"] = "harness_error"
        record["error"] = str(exc)[:450]
    finally:
        signal.alarm(0)
        (options.out / (rid + ".json")).write_text(json.dumps(trace, ensure_ascii=False))
        with (options.out / "runs.jsonl").open("a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            print(json.dumps(record, ensure_ascii=False), file=f, flush=True)
    print(name, model, arm, repeat, record["status"], record.get("verdict", {}).get("passed"),
          record.get("wall_s"), record.get("error", ""), flush=True)
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path(qa.RESULTS_DIR) / "ego-nodeul-comparison-01")
    parser.add_argument("--rejudge", action="store_true", help="replay saved evidence as JSONL without a browser or model")
    parser.add_argument("--image", default="localhost/nodeul-browser:final")
    parser.add_argument("--arm", choices=("nodeul", "ego", "ego-native", "ego-guided"), action="append")
    parser.add_argument("--model", choices=MODELS, action="append")
    parser.add_argument("--task", choices=(*DEFAULT_TASKS, "rfc"), action="append")
    parser.add_argument("--guided-spot", action="store_true",
                        help="append the native arm with the installed vendor guide in model instructions")
    parser.add_argument("--native-spot", action="store_true", help="append reviewed native-code spot-checks")
    parser.add_argument("--retry-harness-errors", action="store_true",
                        help="repeat only a failed infrastructure setup when no completed run exists")
    parser.add_argument("--include-rfc", action="store_true", help="run public RFC spot-checks after the fixtures")
    parser.add_argument("--repeat", type=int, action="append", choices=(1, 2))
    opts = parser.parse_args()
    if opts.rejudge:
        rejudge(opts.out)
        return 0
    opts.podman = qa.which("podman")
    opts.image = qa.image_id(opts.podman, opts.image)
    opts.target = qa.container_target(opts.podman)
    opts.mount_cli = False
    opts.out.mkdir(parents=True, exist_ok=True)
    arms = opts.arm or ("nodeul", "ego")
    def expired(*_):
        raise TimeoutError("Benchmark time limit exceeded")
    signal.signal(signal.SIGALRM, expired)
    with ExitStack() as bench:
        lock = bench.enter_context((opts.out / ".driver-lock").open("a"))
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            parser.error("another benchmark is already writing to this output directory")
        seen = set()
        keys_by_id = {}
        exclusion_file = opts.out / "instrumentation-exclusions.jsonl"
        excluded = [json.loads(line) for line in exclusion_file.read_text().splitlines()] if exclusion_file.exists() else []
        excluded_ids = {r["run_id"] for r in excluded}
        existing = opts.out / "runs.jsonl"
        if existing.exists():
            for row in map(json.loads, existing.read_text().splitlines()):
                key = (row["task"], row["requested_model"], row["arm"], row["repeat"])
                keys_by_id[row["run_id"]] = key
                if row["run_id"] not in excluded_ids and (row["status"] != "harness_error" or not opts.retry_harness_errors):
                    seen.add(key)
        space_ready = False
        requested = opts.task or DEFAULT_TASKS
        plan = [(r, n, None) for r in (opts.repeat or (1, 2)) for n in requested if n != "rfc"]
        if opts.include_rfc or "rfc" in requested:
            plan.append((1, "rfc", None))
        for extra, enabled in (("ego-native", opts.native_spot), ("ego-guided", opts.guided_spot)):
            if enabled or extra in arms:
                plan.extend((1, n, extra) for n in DEFAULT_TASKS if n in requested)
                if opts.include_rfc or "rfc" in requested:
                    plan.append((1, "rfc", extra))
        if any(extra == "ego-guided" for _, _, extra in plan):
            opts.guide = installed_guide(opts.out)
        for repeat, name, extra in plan:
            for model in opts.model or MODELS:
                pair = ("nodeul", "ego")
                if ((*DEFAULT_TASKS, "rfc").index(name) + MODELS.index(model) + repeat - 1) % 2:
                    pair = tuple(reversed(pair))
                if extra is not None:
                    pair = (extra,)
                for arm in pair:
                    if extra is None and arm not in arms:
                        continue
                    if (name, model, arm, repeat) in seen:
                        continue
                    if arm.startswith("ego") and not space_ready:
                        from ego_benchmark_adapter import benchmark_space
                        benchmark_space(bench)
                        space_ready = True
                    signal.alarm(150)
                    row = run_case(opts, name, model, arm, repeat)
                    if row["status"] == "interrupted":
                        return 130
                    if row["status"] == "harness_error":
                        return 1
                    key = (name, model, arm, repeat)
                    awaiting = [entry for entry in excluded if not entry.get("replacement_run_id")
                                and keys_by_id.get(entry["run_id"]) == key]
                    if awaiting:
                        for entry in awaiting:
                            entry["replacement_run_id"] = row["run_id"]
                        temporary = exclusion_file.with_suffix(".tmp")
                        temporary.write_text("".join(json.dumps(e, ensure_ascii=False) + "\n" for e in excluded))
                        temporary.replace(exclusion_file)
                    boundary = opts.out / ".stop-at-next-boundary"
                    if boundary.is_file():
                        boundary.unlink()
                        if space_ready:
                            os.environ["NODEUL_BENCH_EGO_KEEP_FOR_NEXT"] = "1"
                        print("Stopped after the completed case; no model turn is active.", flush=True)
                        return 0
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except SpaceInterrupted as exc:
        # A takeover can also arrive during the initial attach or the final finish.
        print(str(exc), file=sys.stderr)
        sys.exit(130)
