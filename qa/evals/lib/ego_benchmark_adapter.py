"""Model QA adapter for the installed ego Page API. The model supplies data, never Node code."""

import tempfile
import qa
import json
import os
from pathlib import Path
import re
import subprocess
import uuid

GUIDE_VERSION = "2.3.1"
CANONICAL = "http://127.0.0.1:18080"
SPACE_ID = None
SPACE_NAME = None
control_lost = False
MARK = "EGO_FIXTURE_RESULT "


class SpaceInterrupted(Exception):
    """Ego stopped the task, including when the user takes control."""


def stop_for_space():
    global control_lost
    control_lost = True
    raise SpaceInterrupted(
        "Ego task space is inactive or no longer under benchmark control; benchmark stopped."
    )


def check_space_diagnostics(output):
    # Ego emits its hard-stop guidance even if the submitted JS catches the
    # exception and exits successfully. Page/model output is framed separately.
    for line in output.splitlines():
        if line.startswith(MARK):
            continue
        if re.match(
            r"^(?:Error: )?(?:[\w.]+: )?(?:"
            r"Benchmark space is no longer under agent control$|"
            r"This task space is no longer assigned to the agent: its task has ended|"
            r"Control of this task space is with the user, either through task\.handOff\(\)|"
            r"EGO_TASK_SPACE_(?:USER_IN_CONTROL|INACTIVE|NOT_FOUND)\b)",
            line.strip(),
        ):
            stop_for_space()


def ego(script):
    result = subprocess.run(
        ["ego-browser", "nodejs"], input=script, text=True, capture_output=True, timeout=90, check=False
    )
    output = result.stdout + "\n" + result.stderr
    check_space_diagnostics(output)
    lines = [line[len(MARK) :] for line in output.splitlines() if line.startswith(MARK)]
    if result.returncode or not lines:
        raise RuntimeError(
            "ego-browser did not finish the script: " + (result.stderr or result.stdout).strip()[-1000:]
        )
    return json.loads(lines[-1])


def space_script():
    if control_lost:
        stop_for_space()
    if SPACE_ID is None:
        raise RuntimeError("initialize the benchmark TaskSpace first")
    return (
        f"const task=await useTaskSpace({int(SPACE_ID)});"
        f"if(task.ownership!=='agent'||task.name!=={json.dumps(SPACE_NAME)})"
        "throw Error('Benchmark space is no longer under agent control');\n"
    )


def benchmark_space(stack):
    """Use one space throughout a run. An explicitly resumed smoke space must have its exact name."""
    global SPACE_ID, SPACE_NAME
    if control_lost:
        stop_for_space()
    if SPACE_ID is not None:
        raise RuntimeError("a benchmark space is already active")
    resume = os.environ.get("BUDEUL_BENCH_EGO_SPACE_ID")
    SPACE_NAME = (
        os.environ.get("BUDEUL_BENCH_EGO_SPACE_NAME")
        if resume
        else "Budeul browser comparison " + uuid.uuid4().hex[:12]
    )
    if resume and (
        not resume.isdecimal()
        or not SPACE_NAME
        or not SPACE_NAME.startswith("Budeul browser comparison ")
    ):
        raise ValueError("bad benchmark space identity")
    key = int(resume) if resume else SPACE_NAME
    operation = "useTaskSpace" if resume else "createTaskSpace"
    info = ego(
        f"const task=await {operation}(" + json.dumps(key) + ");"
        "console.log("
        + json.dumps(MARK)
        + "+JSON.stringify({id:task.spaceId,name:task.name,owner:task.ownership}));"
    )
    if info["name"] != SPACE_NAME or info["owner"] != "agent" or (resume and info["id"] != key):
        stop_for_space()
    SPACE_ID = info["id"]

    def finish():
        global SPACE_ID, SPACE_NAME
        try:
            if control_lost or os.environ.get("BUDEUL_BENCH_EGO_KEEP_FOR_NEXT") == "1":
                return
            ego(space_script() + "await task.finish({keep:[]});console.log('" + MARK + "true');")
        finally:
            SPACE_ID = SPACE_NAME = None

    stack.callback(finish)
    return SPACE_ID


class Backend:
    """Prepare only an agent-owned space. Each local case gets its own loopback fixture."""

    def __init__(self, task, stack):
        self.start_url = task["url"]
        self.origin = None
        self.ledger = None
        self.task = task
        self.versions = {"browser": "ego lite", "space": "agent-owned", "guide": GUIDE_VERSION}
        if task.get("fixture"):
            repo = Path(qa.REPO)
            folder = Path(stack.enter_context(tempfile.TemporaryDirectory()))
            self.ledger = folder / "events.jsonl"
            qa.run(["cargo", "build", "--quiet", "--locked", "-p", "nb-fixture"], cwd=repo)
            target = Path(os.environ.get("CARGO_TARGET_DIR", repo / "target"))
            if not target.is_absolute():
                target = repo / target
            env = {"BUDEUL_FIXTURE_WORKFLOW_AUDIT": str(self.ledger)}
            server = subprocess.Popen(
                [
                    str(target / "debug/budeul-browser-fixture"),
                    "--root",
                    str(repo / "qa/fixtures/site"),
                    "--port-a",
                    "0",
                    "--port-b",
                    "0",
                ],
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                env=env,
            )
            stack.callback(self.stop_fixture, server)
            ready = server.stdout.readline()
            match = re.search(r"ORIGIN_A (http://127\.0\.0\.1:\d+) and", ready)
            if not match:
                raise RuntimeError("Local fixture did not report an isolated origin")
            self.origin = match[1]
            self.versions["fixture_origin"] = "per-run loopback server"
        # Use only this benchmark's managed tab; never enumerate another space.
        self.reset()
        stack.callback(self.reset)

    @staticmethod
    def stop_fixture(server):
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
        server.stdout.close()

    def reset(self):
        if control_lost:
            return
        ego(
            space_script()
            + """
const pages=await task.tabs();
for (const p of pages) {
  if (p.label && p.label !== 'p1' && p.openedBy === 'agent') await task.page(p.label).close();
}
const first=pages.find(p=>p.label==='p1');
if (!first || first.openedBy !== 'agent') throw Error('Missing owned benchmark page');
await task.page('p1').goto('about:blank');
console.log('EGO_FIXTURE_RESULT true');
"""
        )

    def audit(self):
        if self.ledger:
            from local_workflows import read_audit

            return read_audit(self.ledger)
        return {}
