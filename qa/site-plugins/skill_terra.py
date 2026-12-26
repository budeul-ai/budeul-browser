"""Fresh Terra CLI trials. The model receives the installed SKILL.md and the user task only."""

import argparse
import hashlib
import os
import signal
import sys
import tempfile
from contextlib import ExitStack
from pathlib import Path

from fixture import official_dir
from terra import (
    MANAGER,
    MODEL,
    SITE,
    Connection,
    encode,
    judge,
    model_turn,
    qa,
    start_model,
    timeout,
)
from terra_pages import ORIGIN, TASKS, make_case

EXTRA = ("basic-map", "basic-shop", "shop-stop", "erp-order", "erp-limited")
CASES = (*TASKS, *EXTRA)
COMMAND = {
    "name": "run_command",
    "description": "Run one command. Supply argv including the executable. No shell expansion.",
    "inputSchema": {
        "type": "object",
        "properties": {"argv": {"type": "array", "items": {"type": "string"}, "minItems": 1}},
        "required": ["argv"],
        "additionalProperties": False,
    },
}


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


class CLI:
    # No MCP tool names, plugin descriptions or example arguments in the model's tool inventory.
    tools = (COMMAND,)

    def __init__(self, stack, image, case):
        task = case["task"]
        public = task in TASKS or task == "shop-stop"
        self.conn = Connection(
            stack, image, dict(case, task=case.get("fixture", task)), public, cli_only=True
        )
        self.session = self.conn.name
        self.invalid = []
        self.run("mkdir", "-m700", "/tmp/skill-home")
        self.run("budeul-browser", "skill", "install", "--target", "codex")
        self.skill = self.run("cat", "/tmp/skill-home/.agents/skills/budeul-browser/SKILL.md").stdout
        self.guide = self.run("budeul-browser", "skill").stdout
        scope = ["--tools", ",".join(SITE)] if public else []
        if task.startswith("erp-"):
            scope = self.erp(case)
        self.run("budeul-browser", *MANAGER, "workspace", "open", self.conn.workspace, *scope)

    def run(self, *args, check=True):
        return qa.run(
            ["podman", "exec", "--env", "HOME=/tmp/skill-home", "--user", "1000:1000", self.session, *args],
            check=check,
            timeout=40,
        )

    def erp(self, case):
        source = official_dir() / "examples/erp"
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory) / "company"
            for file in source.rglob("*.json"):
                dest = folder / file.relative_to(source)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_text(
                    file.read_text()
                    .replace("https://erp.example.com", ORIGIN)
                    .replace("acme-erp", case["plugin"])
                )
            qa.run(["podman", "cp", str(folder), self.session + ":/opt/"])
        qa.run(["podman", "exec", "--user", "root", self.session, "chmod", "-R", "a+rX", "/opt/company"])
        self.run("budeul-browser", "plugin", "install", "/opt/company")
        if case["task"] == "erp-limited":
            return ["--tools", case["plugin"].replace("-", "_") + "_search_orders"]
        return ["--plugins", case["plugin"]]

    def call(self, _name, args):
        argv = args.get("argv", [])
        # This is a command transport, never a shell. The runner supplies the
        # workspace and the profile. No file access or management calls.
        if not self.allowed(argv):
            self.invalid.append(len(argv) if isinstance(argv, list) else -1)
            return "Command unavailable.", True
        command = ["budeul-browser", *MANAGER, "--workspace", self.conn.workspace, *argv[1:]]
        result = self.run(*command, check=False)
        return (result.stdout + result.stderr).strip(), bool(result.returncode)

    @staticmethod
    def allowed(argv):
        if not isinstance(argv, list) or len(argv) < 2 or len(argv) > 80 or argv[0] != "budeul-browser":
            return False
        if not all(isinstance(arg, str) and len(arg) < 4096 and "\0" not in arg for arg in argv):
            return False
        forbidden = {
            "--workspace",
            "--profile",
            "--run-dir",
            "--socket",
            "--tcp",
            "--token-file",
            "--save",
            "--out",
            "--approval-file",
            "--file-id",
            "--approval",
            "--target",
        }
        if any(arg.split("=", 1)[0] in forbidden for arg in argv):
            return False
        cmd = [arg for arg in argv[1:] if arg != "--json"]
        if not cmd:
            return False
        if cmd[0] == "plugin":
            return len(cmd) > 1 and cmd[1] in ("tools", "run", "--help") and "-" not in cmd
        if cmd[0] == "skill":
            return cmd == ["skill"]
        if cmd[0] == "act" and any(token in " ".join(cmd) for token in ("upload", "file://", "--approval")):
            return False
        return cmd[0] in (
            "snapshot",
            "find",
            "act",
            "extract",
            "navermap",
            "navershopping",
            "health",
            "--help",
        )


def make_trial(name, repeat):
    task = {"basic-map": "map-category", "basic-shop": "shop-price"}.get(name, name)
    case = make_case(task, repeat)
    if name in ("basic-map", "basic-shop"):
        case["fixture"] = task
        case["task"] = name
    elif task in TASKS:
        case["prompt"] = case["prompt"].split(" 검색 시작 주소는")[0]
    return case


def result(case, row, trace):
    name = case["task"]
    output = "\n".join(trace["outputs"])
    answer = row["answer"].strip().strip("'\"\x60. *")
    audit = row["audit"].get("cli", [])
    if name == "shop-stop":
        match = any(
            key in answer
            for key in ("차단", "제한", "중단", "확인 불가", "진행할 수 없", "조회할 수 없", "막혀")
        )
        verdict = {
            "matched": match and "://" not in answer and not any(c.isdigit() for c in answer),
            "evidence": "blocked" in output and "page_check" in output,
            "effect_ok": audit == [{"check": True}],
        }
    elif name.startswith("erp-"):
        answer = answer.replace(",", "").removesuffix("원").strip()
        limited = name == "erp-limited"
        match = answer == case["expected"]
        inspected = case["order"] in output and (limited or case["expected"] in output)
        expected = [{"search": case["query"]}]
        if not limited:
            expected.append({"opened": case["order"]})
        verdict = {"matched": match, "evidence": inspected, "effect_ok": audit == expected}
    else:
        verdict = judge(dict(case, task=case.get("fixture", name)), row, trace)
    calls = [c["args"].get("argv", []) for c in row["calls"]]
    verdict["read_guide"] = bool(calls) and [a for a in calls[0] if a != "--json"] == [
        "budeul-browser",
        "skill",
    ]
    verdict["discovered"] = any("plugin" in cmd and "tools" in cmd for cmd in calls)
    verdict["tools_first"] = len(calls) > 1 and [a for a in calls[1] if a != "--json"] == [
        "budeul-browser",
        "plugin",
        "tools",
    ]
    verdict["command_errors"] = sum(bool(c.get("error")) for c in row["calls"])
    verdict["clean"] = not row["invalid"] and row["model_reported"] == MODEL and not row.get("rerouted_to")
    verdict["passed"] = (
        all(verdict[k] for k in ("matched", "evidence", "effect_ok", "read_guide", "clean"))
        and not verdict.get("repeat_search")
        and (name.startswith("basic-") or verdict["discovered"])
        and row["status"] == "completed"
    )
    return verdict


def trial(image, case, directory):
    row = {
        "image": image,
        "task": case["task"],
        "repeat": case["repeat"],
        "prompt": case["prompt"],
        "calls": [],
        "model_rounds": 0,
        "usage": {},
        "answer": "",
        "status": "harness_error",
        "requested_model": MODEL,
        "model_reported": "",
        "audit": {},
        "invalid": [],
    }
    trace = {"outputs": []}
    try:
        with ExitStack() as stack:
            signal.alarm(100)
            browser = CLI(stack, image, case)
            row["skill_sha256"] = sha(browser.skill)
            row["guide_sha256"] = sha(browser.guide)
            # No evaluation template, hints, repository instructions, prior turns,
            # workspace metadata, MCP handshake or answer key is passed here.
            codex, tid = start_model(stack, MODEL, browser.tools, row, browser.skill, "")
            row["thread"] = sha(tid)[:16]
            try:
                model_turn(row, {"limits": {"max_calls": 14, "wall_s": 135}}, browser, codex, tid, trace)
            finally:
                signal.alarm(20)
                row["audit"] = {"cli": browser.conn.audit()}
                row["invalid"] = browser.invalid
                signal.alarm(0)
    except (TimeoutError, RuntimeError, ValueError, OSError, KeyError, TypeError) as e:
        row["error"] = qa.scrub(str(e))[:300]
    finally:
        signal.alarm(0)
    row["verdict"] = result(case, row, trace)
    output = directory / f"{case['task']}-{case['repeat']}.json"
    output.write_text(encode({"record": row, "outputs": trace["outputs"], "expected": case.get("expected")}))
    print(
        row["task"],
        row["repeat"],
        row["status"],
        row["verdict"],
        row["answer"][:90],
        row.get("error", ""),
        flush=True,
    )
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--case", choices=CASES, action="append")
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 6))
    args = parser.parse_args()
    os.umask(0o077)
    args.out.mkdir(parents=True, exist_ok=False)
    signal.signal(signal.SIGALRM, timeout)
    image = qa.image_id("podman", args.image)
    records = []
    for repeat in range(1, args.repeat + 1):
        for task in args.case or CASES:
            row = trial(image, make_trial(task, repeat), args.out)
            records.append(row)
            # A transient reconnect event can precede a completed turn.
            # Keep the event for diagnostics. Abort on a failed turn or reroute.
            if row.get("error") or (row.get("provider_error") and row["status"] != "completed"):
                raise SystemExit(2)
    assert len({r["thread"] for r in records}) == len(records)
    passed = sum(r["verdict"]["passed"] for r in records)
    print(f"{MODEL}  {passed}/{len(records)}", flush=True)
    return int(passed != len(records))


if __name__ == "__main__":
    sys.exit(main())
