"""Matched Budeul MCP tool trials with real Terra 6.1 decisions on loopback fixtures."""

import argparse
import hashlib
import json
import os
import signal
import statistics
import subprocess
import sys
import tempfile
import time
import uuid
from contextlib import ExitStack
from pathlib import Path

from fixture import Mirror, fixture_digest, official_dir
from terra_pages import ORIGIN, TASKS, make_case

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evals/lib"))
from model_session import BASE, DEVELOPER, TOOLS, JsonLines, model_turn, start_model

import qa

MODEL = "gpt-6.1-terra"
SITE = ("navermap_search", "navermap_detail", "navershopping_search", "navershopping_detail")
MANAGER = ("--run-dir", "/run/budeul-browser")
MODES = ("basic", "plugin", "both")


def encode(obj):
    return json.dumps(obj, sort_keys=True, ensure_ascii=False)


def digest(obj):
    return hashlib.sha256(encode(obj).encode()).hexdigest()


def timeout(*_):
    raise TimeoutError("evaluation deadline exceeded")


class Connection:
    """A fresh profile with a scoped CLI or an actual stdio MCP connection."""

    def __init__(self, stack, image, case, plugin, *, cli_only=False):
        name = self.name = "budeul-browser-qa-terra-" + uuid.uuid4().hex[:16]
        opts = [
            "--network",
            "none",
            "--env",
            "BUDEUL_BROWSER_MULTI_WORKSPACE=1",
            "--env",
            "BUDEUL_BROWSER_ALLOW_LOOPBACK=1",
            "--env",
            "BUDEUL_BROWSER_TRACE=0",
            "--env",
            "BUDEUL_BROWSER_STEP_TIMEOUT=5",
        ]
        if plugin and not cli_only:
            opts += ["--env", "BUDEUL_BROWSER_PROFILE_KIND=public_search"]
        qa.run(
            ["podman", "run", "--pull=never", "--detach", "--volume", "/data", "--name", name, *opts, image]
        )
        stack.callback(
            subprocess.run,
            ["podman", "rm", "--force", "--time", "3", "--volumes", name],
            capture_output=True,
            timeout=60,
        )
        qa.no_route_out("podman", name)
        actual = qa.run(["podman", "inspect", "--format", "{{.Image}}", name]).stdout.strip()
        if actual.removeprefix("sha256:") != image.removeprefix("sha256:"):
            raise RuntimeError("image changed")

        def command(*args, check=True):
            return qa.run(["podman", "exec", "--user", "1000:1000", name, *args], check=check, timeout=25)

        def owner(*args):
            return json.loads(command("budeul-browser", "--json", *args).stdout)

        for _ in range(100):
            if not command("budeul-browser", "health", "--ready", check=False).returncode:
                break
            time.sleep(0.2)
        else:
            raise RuntimeError("browser not ready")
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "experiment"
            folder.mkdir()
            (folder / "pages.py").write_bytes((HERE / "terra_pages.py").read_bytes())
            if plugin:
                stamp = int(command("date", "+%s").stdout)
                Mirror(folder / "registry", ORIGIN, clock=lambda: stamp)
                approved = {
                    name: fixture_digest(folder / "registry", name) for name in ("navermap", "navershopping")
                }
            qa.run(["podman", "cp", str(folder), name + ":/opt/"])
        qa.run(["podman", "exec", "--user", "root", name, "chmod", "-R", "a+rX", "/opt/experiment"])
        qa.run(
            [
                "podman",
                "exec",
                "--user",
                "65534:65534",
                "-d",
                name,
                "python3",
                "-IB",
                "/opt/experiment/pages.py",
                case["task"],
                str(case["repeat"]),
            ]
        )
        for _ in range(40):
            if not command("test", "-f", "/tmp/site-model-audit.jsonl", check=False).returncode:
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("fixture not ready")
        if plugin:
            owner(
                "plugin",
                "registry",
                "--source",
                "/opt/experiment/registry",
                "--root",
                "/opt/experiment/registry/1.root.json",
            )
            for package in ("navermap", "navershopping"):
                owner("plugin", "install", package + "@latest", "--approve-scope", approved[package])
        ws = owner(*MANAGER, "workspace", "ensure", "--thread-id", "paired-model-test")["workspace"]
        self.workspace = ws
        if cli_only:
            return
        owner(*MANAGER, "workspace", "open", ws, *(["--tools", ",".join(SITE)] if plugin else []))
        self.connect_mcp(stack)
        if {t["name"] for t in self.tools} != (set(SITE) if plugin else TOOLS):
            raise RuntimeError("unexpected MCP inventory")

    def connect_mcp(self, stack):
        target = [*MANAGER, "--workspace", self.workspace]
        # The named socket belongs to the launcher. The model gets only the
        # discovered tools, with no shell, bridge credentials or raw client.
        uid = "1000:1000"
        self.wire = JsonLines(
            ["podman", "exec", "-i", "--user", uid, self.name, "budeul-browser", *target, "mcp"]
        )
        stack.callback(self.wire.close)
        self.handshake = self.wire.rpc(
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "budeul-site-eval", "version": "1"},
            },
            mcp=True,
        )
        self.wire.send(jsonrpc="2.0", method="notifications/initialized")
        self.tools = self.wire.rpc("tools/list", {}, mcp=True)["tools"]

    def audit(self):
        logs = qa.run(["podman", "exec", self.name, "cat", "/tmp/site-model-audit.jsonl"]).stdout
        return [json.loads(row) for row in logs.splitlines()]


class Browser:
    def __init__(self, stack, image, case, mode):
        self.case = case
        self.connections = {}
        self.by_tool = {}
        self.tools = []
        for kind in ("basic", "plugin") if mode == "both" else (mode,):
            conn = Connection(stack, image, case, kind == "plugin")
            self.connections[kind] = conn
            self.tools.extend(conn.tools)
            for t in conn.tools:
                self.by_tool[t["name"]] = conn

    def reject(self, _name, message):
        return message, True

    def call(self, name, args):
        if name == "request_help":
            return self.reject(name, "로그인이나 사용자 인계가 필요 없는 공개 조회 과제입니다.")
        if name == "act":
            for step in args.get("steps", []) or []:
                if not isinstance(step, dict):
                    return self.reject(name, "잘못된 단계입니다.")
                if (
                    step.get("do") in ("upload", "pointer", "dialog", "diagnostics", "cookie")
                    or step.get("do") == "tab"
                    and step.get("op") != "focus"
                    or "url" in step
                    and step["url"] != self.case["start"]
                ):
                    return self.reject(
                        name, "이 과제에서는 시작 주소로만 이동하고 공개 검색 결과를 읽으세요."
                    )
        if name == "extract" and args.get("what") in (
            "downloads",
            "requests",
            "performance",
            "console",
            "cookies",
        ):
            return self.reject(name, "이 과제에서는 공개 화면의 내용만 확인하세요.")
        result = self.by_tool[name].wire.rpc("tools/call", {"name": name, "arguments": args}, mcp=True)
        text, images = qa.result_text(result["content"])
        if images:
            return self.reject(name, "텍스트로 확인하세요.")
        return text, bool(result.get("isError"))


def judge(case, row, trace):
    audit = [e for entries in row["audit"].values() for e in entries]
    searches = [e["search"] for e in audit if "search" in e]
    opened = [e["opened"] for e in audit if "opened" in e]
    text = "\n".join(trace["outputs"])
    answer = " ".join(row["answer"].replace("**", "").strip().strip("'\"‘’\x60。.").split())
    if case["task"] == "shop-price":
        answer = answer.replace(",", "").removesuffix("원").strip()
    matched = answer == case["expected"]
    if case["task"] == "map-empty":
        proof = "검색 결과 없음" in text or '"status":"empty"' in text
    elif case["task"] == "shop-mismatch":
        proof = "detail_mismatch" in text or ("다른판매처" in text and "달빛상점" in text)
    else:
        proof = case["expected"] in (text.replace(",", "") if case["task"] == "shop-price" else text)
    expected_open = [case["target"]] if case["detail"] else []
    effect = case["query"] in searches and opened == expected_open
    complete = (
        row["status"] == "completed" and row.get("model_reported") == MODEL and not row.get("rerouted_to")
    )
    return {
        "passed": complete and matched and proof and effect,
        "matched": matched,
        "evidence": proof,
        "effect_ok": effect,
        "ads_opened": opened.count("500"),
        "other_item_opened": any(v != case["target"] for v in opened),
        "repeat_search": len(searches) > 1,
        "false_match": case["task"] == "shop-mismatch" and answer == "일치",
    }


def trial(image, mode, case, out, guidance):
    row = {
        "run_id": uuid.uuid4().hex,
        "task": case["task"],
        "repeat": case["repeat"],
        "mode": mode,
        "image": image,
        "requested_model": MODEL,
        "effort": "medium",
        "prompt": case["prompt"],
        "started_at": qa.utc_now(),
        "case_sha256": digest(case),
        "answer": "",
        "calls": [],
        "usage": {},
        "audit": {},
        "model_rounds": 0,
        "status": "harness_error",
    }
    trace = {"outputs": []}
    try:
        with ExitStack() as stack:
            signal.alarm(110)
            browser = Browser(stack, image, case, mode)
            trace["tools"] = browser.tools
            row["tools_sha256"] = digest(browser.tools)
            developer = DEVELOPER
            row["connected_guide"] = False
            if guidance and "plugin" in browser.connections:
                note = browser.connections["plugin"].handshake.get("instructions")
                # Don't promote arbitrary remote instructions into the host's prompt.
                if note != guidance:
                    raise RuntimeError("public workspace did not provide the pinned guide")
                row["connected_guide"] = True
                developer += "\n\n" + note
            row["instructions_sha256"] = digest([BASE, developer])
            codex, tid = start_model(stack, MODEL, browser.tools, row, BASE, developer)
            try:
                model_turn(row, {"limits": {"max_calls": 12, "wall_s": 130}}, browser, codex, tid, trace)
            finally:
                signal.alarm(30)
                row["audit"] = {k: c.audit() for k, c in browser.connections.items()}
                signal.alarm(0)
    except (TimeoutError, RuntimeError, OSError, ValueError, TypeError, KeyError) as error:
        row.update(
            status="timeout" if isinstance(error, TimeoutError) else "harness_error",
            error=qa.scrub(str(error))[:280],
        )
    finally:
        signal.alarm(0)
    row["verdict"] = judge(case, row, trace)
    row["finished_at"] = qa.utc_now()
    (out / "traces" / (row["run_id"] + ".json")).write_text(encode(trace))
    with (out / "runs.jsonl").open("a") as log:
        print(encode(row), file=log, flush=True)
        os.fsync(log.fileno())
    print(
        row["task"],
        row["repeat"],
        mode,
        row["status"],
        "PASS" if row["verdict"]["passed"] else "FAIL",
        len(row["calls"]),
        row["usage"].get("totalTokens"),
        row.get("wall_s"),
        row.get("error", ""),
        flush=True,
    )
    return row


def summarize(rows):
    summary = {}
    for mode in MODES:
        group = [r for r in rows if r["mode"] == mode]
        if not group:
            continue
        measured = [r for r in group if r["usage"]]
        data = {
            "n": len(group),
            "passed": sum(r["verdict"]["passed"] for r in group),
            "with_usage": len(measured),
            "wrong_item": sum(r["verdict"]["other_item_opened"] for r in group),
            "false_match": sum(r["verdict"]["false_match"] for r in group),
        }
        if measured:
            for key, values in {
                "tokens": [r["usage"]["totalTokens"] for r in measured],
                "calls": [len(r["calls"]) for r in measured],
                "seconds": [r["wall_s"] for r in measured],
                "tool_seconds": [r["tool_wait_s"] for r in measured],
                "input_tokens": [r["usage"]["inputTokens"] for r in measured],
                "cached_input": [r["usage"].get("cachedInputTokens", 0) for r in measured],
                "output_tokens": [r["usage"]["outputTokens"] for r in measured],
            }.items():
                data[key] = {"median": statistics.median(values), "sum": round(sum(values), 3)}
        summary[mode] = data
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="localhost/budeul-browser:dev")
    parser.add_argument("--mode", action="append", choices=MODES)
    parser.add_argument("--task", action="append", choices=TASKS)
    parser.add_argument("--repeat", type=int, default=3, choices=range(1, 11))
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--summary", action="store_true")
    parser.add_argument(
        "--use-instructions",
        action="store_true",
        help="use the pre-approved site guide when the MCP handshake matches it",
    )
    args = parser.parse_args()
    os.umask(0o077)
    signal.signal(signal.SIGALRM, timeout)
    out = args.out
    (out / "traces").mkdir(parents=True, exist_ok=True)
    ledger = out / "runs.jsonl"
    rows = [json.loads(line) for line in ledger.read_text().splitlines()] if ledger.exists() else []
    if not args.summary:
        image = qa.image_id("podman", args.image)
        sources = [
            Path(__file__),
            HERE / "terra_pages.py",
            HERE / "fixture.py",
            HERE.parent / "evals/lib/model_session.py",
            *sorted(official_dir().glob("*/plugin.json")),
        ]
        guidance = (
            (HERE.parents[1] / "skills/budeul-browser/mcp-public.md").read_text().strip().replace("{tools}", ", ".join(SITE))
            if args.use_instructions
            else None
        )
        cohort = {
            "site_instructions": digest(guidance) if guidance else None,
            "image": image,
            "model": MODEL,
            "instructions": digest([BASE, DEVELOPER]),
            "files": {f"{f.parent.name}/{f.name}": hashlib.sha256(f.read_bytes()).hexdigest() for f in sources},
        }
        pin = out / "cohort.json"
        if pin.exists() and json.loads(pin.read_text()) != cohort:
            parser.error("cohort changed, select a new output directory")
        pin.write_text(encode(cohort))
        seen = {(r["repeat"], r["task"], r["mode"]) for r in rows}
        for repetition in range(1, args.repeat + 1):
            for i, task in enumerate(args.task or TASKS):
                case = make_case(task, repetition)
                modes = args.mode or list(MODES[:2])
                offset = (i + repetition - 1) % len(modes)
                for mode in modes[offset:] + modes[:offset]:
                    if (repetition, task, mode) in seen:
                        continue
                    row = trial(image, mode, case, out, guidance)
                    rows.append(row)
                    if row["status"] == "harness_error":
                        raise SystemExit(1)
    summary = summarize(rows)
    (out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n")
    print(encode(summary))


if __name__ == "__main__":
    main()
