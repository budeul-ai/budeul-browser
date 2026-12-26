"""Run action workflows against Budeul MCP or the native ego Page interface."""

import argparse
import collections
import datetime
import fcntl
import hashlib
import json
import os
import signal
import statistics
import sys
import time
import uuid
from contextlib import ExitStack, contextmanager
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "lib"))
from ego_benchmark_adapter import SpaceInterrupted, benchmark_space
from model_cost import standard_estimate
from model_session import (
    BASE,
    DEVELOPER,
    MODELS,
    guided_instructions,
    installed_guide,
    model_turn,
    start_model,
)
from workflow_browser import BudeulBackend

import qa

TIERS = ("local", "primary", "secondary", "smoke")
BACKENDS = ("budeul", "ego")


def catalogue():
    tasks = {}
    for tier in TIERS[1:]:
        for file in sorted((HERE / "tasks" / tier).rglob("*.json")):
            case = json.loads(file.read_text())
            key = case["id"]
            if key in tasks or case["tier"] != tier:
                raise ValueError(f"Duplicate ID or mismatched tier in {file}")
            tasks[key] = {**case, "key": key, "url": case["start_url"], "fixture": False}
    if any((HERE / "tasks" / "local").rglob("*.json")):
        from local_workflows import load_tasks

        for key, case in load_tasks().items():
            if key in tasks:
                raise ValueError(f"Duplicate workflow ID {key}")
            tasks[key] = {
                **case,
                "id": key,
                "key": key,
                "tier": "local",
                "surface": "fixture",
                "fixture": True,
                "url": case.get("url") or case["start_url"],
            }
    return tasks


def supported(task, backend):
    return backend in task.get("supported_backends", BACKENDS)


def backend_order(backends, fixture, task_index, model_index, repeat):
    """Counterbalance local pairs without changing public load or stop order."""
    if fixture and (task_index + model_index + repeat) % 2 == 0:
        return backends[::-1]
    return backends


def verdict(case, record, trace):
    """Use the same final-status precedence online and when replaying the trace."""
    status = record["status"]
    if status in ("unsupported", "skipped_budget", "skipped_blocked"):
        return record["verdict"]
    if status not in ("completed", "blocked", "call_limit", "timeout"):
        return {
            "status": status,
            "passed": False,
            "grounded": False,
            "reason": record.get("error", status),
        }
    if case["fixture"]:
        from local_workflows import judge

        result = judge(case, record["answer"], record["calls"], trace["outputs"], record["audit"])
        score = {**result, "status": "pass" if result["passed"] else "fail"}
    else:
        from public_workflows import grade

        score = grade(case, record, trace)
    if record.get("observed_block"):
        return {
            **score,
            "status": "blocked",
            "passed": False,
            "grounded": True,
            "reason": record["observed_block"],
        }
    if status in ("timeout", "call_limit") and score["status"] != "blocked":
        return {
            **score,
            "status": status,
            "passed": False,
            "reason": status + ": " + score.get("reason", ""),
        }
    return score


def read_rows(file):
    if not file.exists():
        return []
    with file.open() as stream:
        return [json.loads(line) for line in stream if line.strip()]


def digest(value):
    return hashlib.sha256(json.dumps(value, ensure_ascii=False, sort_keys=True).encode()).hexdigest()


def fixture_digest(root):
    """Detect changes to served pages or grading endpoints across a resumed cohort."""
    return digest({
        path.relative_to(root).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(root.rglob("*"))
        if path.is_file() and not path.name.startswith(".")
    })


def pin_cohort(out, cases, base, developer, backends, earlier_rows):
    """Persist compatibility before dispatching or skipping a cell in a resumed run."""
    path = out / "cohort.json"
    if path.exists():
        saved = json.loads(path.read_text())
    elif earlier_rows:
        raise ValueError(
            "This ledger predates cohort fingerprints. Use a new --out to run; existing records can be rejudged."
        )
    else:
        saved = {"instructions": {}, "backends": {}, "tasks": {}}
    incoming = {
        "instructions": {"base": digest(base), "developer": digest(developer)},
        "backends": backends,
        "tasks": {case["id"]: digest(case) for case in cases},
    }
    if any(case["fixture"] for case in cases):
        fixtures = fixture_digest(HERE.parent / "fixtures")
        if any(row.get("tier") == "local" for row in earlier_rows) and "fixtures" not in saved:
            raise ValueError("This local cohort has no fixture fingerprint. Choose a new --out.")
        if saved.get("fixtures", fixtures) != fixtures:
            raise ValueError("Cannot resume: local fixture sources changed. Choose a new --out.")
        saved["fixtures"] = fixtures
    for group, values in incoming.items():
        for name, value in values.items():
            if name in saved[group] and saved[group][name] != value:
                raise ValueError(f"Cannot resume: {group}.{name} changed. Choose a new --out.")
            saved[group][name] = value
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(saved, indent=2, ensure_ascii=False) + "\n")
    temporary.replace(path)


@contextmanager
def lock(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def persist(out, row, trace):
    """Publish the trace before advertising its ID in the append-only ledger."""
    traces = out / "traces"
    traces.mkdir(exist_ok=True)
    path = traces / (row["run_id"] + ".json")
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps(trace, ensure_ascii=False))
    temp.replace(path)
    with (out / "runs.jsonl").open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        print(json.dumps(row, ensure_ascii=False), file=f, flush=True)
        os.fsync(f.fileno())


def run_one(options, case, model, backend_name, repeat, guide, *, make_budeul=BudeulBackend):
    rid = uuid.uuid4().hex
    row = {
        "run_id": rid,
        "task": case["id"],
        "tier": case["tier"],
        "surface": case["surface"],
        "backend": backend_name,
        "repeat": repeat,
        "requested_model": model,
        "effort": "medium",
        "started_at": qa.utc_now(),
        "prompt": case["prompt"],
        "prompt_sha256": hashlib.sha256(case["prompt"].encode()).hexdigest(),
        "status": "harness_error",
        "calls": [],
        "usage": {},
        "model_rounds": 0,
        "answer": "",
        "audit": {},
    }
    trace = {"tools": [], "outputs": []}
    try:
        started = time.monotonic()
        with ExitStack() as stack:
            signal.alarm(150)
            if backend_name == "budeul":
                browser = make_budeul(stack, options, case, rid)
                developer = DEVELOPER
            else:
                from ego_native_benchmark_adapter import open_backend

                browser = open_backend(case, rid, stack)
                browser.load_limit = (
                    getattr(options, "public_headroom", None) if not case["fixture"] else None
                )
                developer = guided_instructions(guide)
                row["guide_sha256"] = hashlib.sha256(guide).hexdigest()
            row["versions"] = browser.versions
            row["base_instructions_sha256"] = hashlib.sha256(BASE.encode()).hexdigest()
            row["developer_instructions_sha256"] = hashlib.sha256(developer.encode()).hexdigest()
            row["developer_bytes"] = len(developer.encode())
            row["task_sha256"] = hashlib.sha256(
                json.dumps(case, ensure_ascii=False, sort_keys=True).encode()
            ).hexdigest()
            trace["tools"] = browser.tools
            row["schema_bytes"] = len(json.dumps(browser.tools, ensure_ascii=False,
                                                 separators=(",", ":")).encode())
            row["schema_sha256"] = hashlib.sha256(
                json.dumps(browser.tools, sort_keys=True, ensure_ascii=False).encode()
            ).hexdigest()
            codex, tid = start_model(stack, model, browser.tools, row, BASE, developer)
            row["setup_s"] = round(time.monotonic() - started, 4)
            try:
                on_result = None
                if backend_name == "ego":
                    # An independent reviewer can inspect only this run's prior evidence.
                    context_path = options.out / "traces" / (rid + ".observations.jsonl")
                    context_path.parent.mkdir(exist_ok=True)

                    def on_result(outputs):
                        with context_path.open("a") as f:
                            print(
                                json.dumps(
                                    {"call": len(outputs), "text": outputs[-1]}, ensure_ascii=False
                                ),
                                file=f,
                            )

                model_turn(row, case, browser, codex, tid, trace, on_result)
            finally:
                signal.alarm(30)
                row["audit"] = browser.audit()
                row["observed_block"] = getattr(browser, "blocked", None)
                if row["observed_block"]:
                    row["status"] = "blocked"
                row["observed_page_loads"] = getattr(browser, "public_document_visits", {})
                if getattr(browser, "scope_error", None):
                    row["status"] = "out_of_scope"
                    row["error"] = browser.scope_error
    except SpaceInterrupted as exc:
        row.update(status="interrupted", error=str(exc))
    except TimeoutError as exc:
        row.update(status="timeout", error=str(exc))
    except (RuntimeError, OSError, KeyError, ValueError) as exc:
        row.update(status="harness_error", error=str(exc)[:500])
    finally:
        signal.alarm(0)
    if not case["fixture"]:
        analysis = {
            "tool_uses": [{"input": c["args"]} for c in row["calls"]],
            "results": [{"text": o} for o in trace["outputs"]],
        }
        row["page_loads"] = qa.page_loads(analysis)
        for host, count in row.get("observed_page_loads", {}).items():
            row["page_loads"][host] = max(count, row["page_loads"].get(host, 0))
        row["budget_page_loads"] = budget_loads(row, case)
    row["finished_at"] = qa.utc_now()
    try:
        row["verdict"] = verdict(case, row, trace)
    except (KeyError, ValueError, TypeError, IndexError) as exc:
        row["verdict"] = {"status": "grader_error", "passed": False, "reason": str(exc)[:300]}
    row["estimated_usd"] = standard_estimate(model, row["usage"])
    persist(options.out, row, trace)
    print(
        case["id"],
        backend_name,
        model,
        f"#{repeat}",
        row["verdict"]["status"],
        f"{len(row['calls'])} calls",
        row.get("wall_s", "-"),
        str(row["verdict"].get("reason", ""))[:140],
        flush=True,
    )
    return row


def skipped(case, model, backend, repeat, status, reason, out):
    row = {
        "run_id": uuid.uuid4().hex,
        "task": case["id"],
        "tier": case["tier"],
        "surface": case["surface"],
        "backend": backend,
        "requested_model": model,
        "repeat": repeat,
        "started_at": None,
        "finished_at": qa.utc_now(),
        "status": status,
        "calls": [],
        "usage": {},
        "model_rounds": 0,
        "audit": {},
        "verdict": {"status": status, "passed": False, "reason": reason},
    }
    persist(out, row, {"tools": [], "outputs": []})
    print(case["id"], backend, model, status, reason, flush=True)
    return row


def scored_records(out, regrade=False):
    rows = read_rows(out / "runs.jsonl")
    checked = {}
    if regrade:
        tasks = catalogue()
        for row in rows:
            if not row.get("started_at"):
                checked[row["run_id"]] = row["verdict"]
                continue
            trace = json.loads((out / "traces" / (row["run_id"] + ".json")).read_text())
            case = tasks[row["task"]]
            if row.get("prompt_sha256") and (
                hashlib.sha256(case["prompt"].encode()).hexdigest() != row["prompt_sha256"]
            ):
                raise ValueError(f"Current task prompt differs from saved run {row['run_id']}")
            if row.get("task_sha256") and digest(case) != row["task_sha256"]:
                raise ValueError(f"Current task definition differs from saved run {row['run_id']}")
            score = verdict(case, row, trace)
            checked[row["run_id"]] = score
        replace_jsonl(
            out / "judgments.jsonl", ({"run_id": rid, "verdict": v} for rid, v in checked.items())
        )
    else:
        checked = {r["run_id"]: r["verdict"] for r in read_rows(out / "judgments.jsonl")}
    for row in rows:
        if row["run_id"] in checked:
            row["verdict"] = checked[row["run_id"]]
    return rows


def replace_jsonl(path, records):
    temporary = path.with_suffix(".tmp")
    with temporary.open("w") as stream:
        for record in records:
            print(json.dumps(record, ensure_ascii=False), file=stream)
    temporary.replace(path)


def median_recorded(rows, field):
    values = [r[field] for r in rows if r.get(field) is not None]
    return statistics.median(values) if values else None


def write_summary(out, regrade=False):
    cells = collections.defaultdict(list)
    for row in scored_records(out, regrade):
        cells[row["tier"], row["task"], row["backend"], row["requested_model"]].append(row)
    summary = []
    for (tier, key, backend, model), group in cells.items():
        attempted = [r for r in group if r.get("started_at")]
        results = collections.Counter(r["verdict"]["status"] for r in group)
        answers = [r for r in group if isinstance(r["verdict"].get("first_action_read_grounded"), bool)]
        metered = [r["usage"] for r in attempted if "totalTokens" in r.get("usage", {})]
        summary.append(
            {
                "tier": tier,
                "task": key,
                "backend": backend,
                "model": model,
                "scheduled": len(group),
                "attempted": len(attempted),
                "unstarted": len(group) - len(attempted),
                "results": dict(results),
                "pass": results["pass"],
                "grounded_no_result": results["no_result"],
                "wall_median_s": median_recorded(attempted, "wall_s"),
                "tool_wait_median_s": median_recorded(attempted, "tool_wait_s"),
                "other_wall_median_s": median_recorded(attempted, "other_wall_s"),
                "review_wait_s": sum(r.get("review_wait_s", 0) for r in attempted),
                "tool_errors": sum(c.get("error", False) is True for r in group for c in r["calls"]),
                "visual_results": sum(c.get("image", False) is True for r in group for c in r["calls"]),
                "tool_calls": sum(len(r["calls"]) for r in group),
                "model_rounds": sum(r["model_rounds"] for r in group),
                "first_action_reads": len(answers),
                "first_action_read_grounded": sum(
                    r["verdict"]["first_action_read_grounded"] for r in answers
                ),
                "successful_side_effect_checks": sum(
                    r["verdict"].get("effect_ok") is True for r in group
                ),
                "metered": len(metered),
                "total_tokens": sum(u["totalTokens"] for u in metered),
                "mean_total_tokens": statistics.mean(u["totalTokens"] for u in metered) if metered else None,
                "uncached_input_tokens": sum(
                    u["inputTokens"] - u.get("cachedInputTokens", 0) for u in metered
                ),
                "input_tokens": sum(r["usage"].get("inputTokens", 0) for r in group),
                "cached_input_tokens": sum(r["usage"].get("cachedInputTokens", 0) for r in group),
                "output_tokens": sum(r["usage"].get("outputTokens", 0) for r in group),
            }
        )
    temporary = out / "summary.tmp"
    temporary.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n")
    temporary.replace(out / "summary.json")
    return summary


def budget_loads(row, case):
    """A reviewed JS program can navigate between samples; reserve the planned allocation."""
    counts = dict(row["page_loads"])
    approved = any(
        c.get("review", {}).get("decision") == "approve" and c["review"].get("command_s", 0) > 0
        for c in row["calls"]
    )
    if row["backend"] == "ego" and approved and case.get("load_budget"):
        group = case["load_budget"]
        used = sum(
            n
            for h, n in counts.items()
            if any(h == target or h.endswith("." + target) for target in group["hosts"])
        )
        reserve = max(0, group["per_run"] - used)
        if reserve:
            host = urlsplit(case["start_url"]).hostname
            counts[host] = counts.get(host, 0) + reserve
    return counts


def record_public_loads(row):
    """Persist the charge for custom output directories before releasing the public lock."""
    path = Path(qa.RESULTS_DIR) / ".workflow-public-loads.jsonl"
    usage = {
        "run_id": row["run_id"],
        "started_at": row["started_at"],
        "page_loads": row.get("budget_page_loads", row["page_loads"]),
    }
    with path.open("a") as stream:
        print(json.dumps(usage, ensure_ascii=False), file=stream, flush=True)
        os.fsync(stream.fileno())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--list", action="store_true", help="list the task catalogue without a browser or model"
    )
    parser.add_argument("--tier", choices=TIERS, action="append")
    parser.add_argument("--task", action="append", help="task or local variant ID from --list")
    parser.add_argument("--backend", choices=BACKENDS, action="append", help="default: budeul")
    parser.add_argument("--model", choices=MODELS, action="append", help="default: both models")
    parser.add_argument("--repeat", type=int, help="override the default (3 local, 1 public)")
    parser.add_argument("--rep-start", type=int, default=1)
    parser.add_argument("--image", default="localhost/budeul-browser:dev")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--summary", action="store_true", help="summarize the saved ledger in --out")
    parser.add_argument(
        "--rejudge",
        action="store_true",
        help="regrade saved traces and independent audits, without opening a browser",
    )
    options = parser.parse_args()
    os.umask(0o077)
    if options.summary or options.rejudge:
        if not options.out or not (options.out / "runs.jsonl").is_file():
            parser.error("--summary/--rejudge requires --out with an existing runs.jsonl")
        with lock(options.out / ".runner.lock"):
            print(json.dumps(write_summary(options.out, options.rejudge), ensure_ascii=False, indent=2))
        return 0
    tasks = catalogue()
    if options.list:
        for case in tasks.values():
            print(
                case["id"],
                case["tier"],
                case["surface"],
                ",".join(b for b in BACKENDS if supported(case, b)),
                sep="\t",
            )
        return 0
    task_ids = set(options.task or [])
    families = {c.get("workflow") for c in tasks.values() if c.get("workflow")}
    invalid = task_ids - tasks.keys() - families
    if invalid:
        parser.error("unknown task: " + ", ".join(sorted(invalid)))
    if options.rep_start < 1 or options.repeat is not None and not 1 <= options.repeat <= 20:
        parser.error("rep-start must be positive and repeat must be 1..20")
    tiers = options.tier or ([] if options.task else ["local"])
    cases = [
        c
        for c in tasks.values()
        if (not tiers or c["tier"] in tiers)
        and (not task_ids or c["id"] in task_ids or c.get("workflow") in task_ids)
    ]
    if not cases:
        parser.error("no selected cases")
    backends = options.backend or ["budeul"]
    models = options.model or list(MODELS)
    options.out = (
        options.out
        or Path(qa.RESULTS_DIR) / ("eval-" + datetime.datetime.now().strftime("%Y%m%d-%H%M%S"))
    ).resolve()
    options.out.mkdir(parents=True, exist_ok=True)
    options.podman = qa.which("podman") if "budeul" in backends else None
    if options.podman:
        options.image = qa.image_id(options.podman, options.image)
        options.target = qa.container_target(options.podman)
        # The host pages and the copied server must come from the same
        # checkout. A normal scripts/build.sh writes to a different target.
        if any(c["fixture"] for c in cases) and qa.build_fixture_tools(server_only=True):
            parser.error("could not build the local fixture server")

    def expire(*_):
        raise TimeoutError("evaluation deadline exceeded")

    signal.signal(signal.SIGALRM, expire)

    def key(r):
        return (r["task"], r["requested_model"], r["backend"], r["repeat"])

    with ExitStack() as stack:
        stack.enter_context(lock(options.out / ".runner.lock"))
        completed = read_rows(options.out / "runs.jsonl")
        fingerprints = {"budeul": options.image} if "budeul" in backends else {}
        need_ego = "ego" in backends and any(supported(c, "ego") for c in cases)
        guide = installed_guide(options.out) if need_ego else None
        if guide is not None:
            fingerprints["ego"] = {
                "guide": hashlib.sha256(guide).hexdigest(),
                "instructions": digest(guided_instructions(guide)),
            }
        try:
            pin_cohort(options.out, cases, BASE, DEVELOPER, fingerprints, completed)
        except ValueError as exc:
            parser.error(str(exc))
        seen = {key(r) for r in completed}
        blocked = {
            (r["surface"], r["backend"]) for r in completed if r["verdict"]["status"] == "blocked"
        }
        public_blocks = Path(qa.RESULTS_DIR) / ".workflow-public-blocks.jsonl"
        ego_ready = False
        for rep in range(options.rep_start, options.rep_start + (options.repeat or 3)):
            for task_index, case in enumerate(cases):
                if rep >= options.rep_start + (options.repeat or (3 if case["fixture"] else 1)):
                    continue
                for model_index, model in enumerate(models):
                    for backend in backend_order(backends, case["fixture"], task_index, model_index, rep):
                        cell = (case["id"], model, backend, rep)
                        if cell in seen:
                            continue
                        public = not case["fixture"]
                        with (
                            lock(Path(qa.RESULTS_DIR) / ".workflow-public.lock")
                            if public
                            else ExitStack()
                        ):
                            surface = (case["surface"], backend)
                            reason = None
                            status = None
                            if not supported(case, backend):
                                status, reason = (
                                    "unsupported",
                                    "backend lacks the workflow's control interface",
                                )
                            elif public:
                                active_blocks = {
                                    item["surface"]
                                    for item in read_rows(public_blocks)
                                    if time.time() - item["time"] < 3600
                                }
                                if surface in blocked or case["surface"] in active_blocks:
                                    status, reason = (
                                        "skipped_blocked",
                                        "prior confirmed block on this surface",
                                    )
                                else:
                                    allowed, used, limit = qa.load_budget_left(case)
                                    options.public_headroom = (
                                        None if limit is None else max(0, limit - used)
                                    )
                                    if not allowed:
                                        status, reason = (
                                            "skipped_budget",
                                            f"host load budget: {used}/{limit}",
                                        )
                            if status:
                                row = skipped(case, model, backend, rep, status, reason, options.out)
                            else:
                                if backend == "ego" and not ego_ready:
                                    review_dir = Path(
                                        os.environ.get("BUDEUL_EGO_REVIEW_DIR", options.out / "reviews")
                                    ).resolve()
                                    review_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
                                    os.environ["BUDEUL_EGO_REVIEW_DIR"] = str(review_dir)
                                    print("Ego approval directory", review_dir, flush=True)
                                    benchmark_space(stack)
                                    ego_ready = True
                                stamp = Path(qa.RESULTS_DIR) / ".workflow-public-ended"
                                if public and stamp.exists():
                                    time.sleep(max(0, stamp.stat().st_mtime + 5 - time.time()))
                                try:
                                    row = run_one(options, case, model, backend, rep, guide)
                                finally:
                                    if public:
                                        stamp.touch()
                                if public:
                                    record_public_loads(row)
                                if public and row["verdict"]["status"] == "blocked":
                                    with public_blocks.open("a") as f:
                                        print(
                                            json.dumps(
                                                {
                                                    "surface": case["surface"],
                                                    "time": time.time(),
                                                    "run_id": row["run_id"],
                                                }
                                            ),
                                            file=f,
                                        )
                        seen.add(key(row))
                        write_summary(options.out)
                        status = row["verdict"]["status"]
                        if status == "blocked" or row.get("observed_block"):
                            blocked.add((case["surface"], backend))
                        if status == "interrupted":
                            return 130
                        if status in ("harness_error", "grader_error"):
                            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
