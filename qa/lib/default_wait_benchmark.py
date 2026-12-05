"""Compare browser defaults on fresh local fixtures with a natural search task."""
import argparse
from contextlib import ExitStack
import fcntl
import hashlib
import json
import os
from pathlib import Path
import signal
from types import SimpleNamespace

import qa
from ego_benchmark_adapter import benchmark_space
from ego_benchmark_tasks import TASKS
from ego_nodeul_benchmark import installed_guide, run_case
from first_view_ab import MODELS


VARIANTS = ("baseline", "ego", "candidate")
SCENARIOS = ("busy", "search-silent", "book", "search-loading", "search-immediate", "search-request")
REPLICATED = {"busy", "search-silent"}
GENERALIZATION = ("route", "form", "popup", "long-page")
FIRST_READ_PROMPT = '버튼 동작 직후 같은 작업에서 화면을 바로 한 번 읽어 주세요. 이 첫 관찰 전에는 별도의 완료 조건이나 고정 시간 대기를 지정하지 마세요. 첫 관찰로 답을 확인할 수 없으면 이후 다시 확인해도 됩니다.'


def plan(phase="primary"):
    if phase == "first-read":
        for i, name in enumerate(("busy", "search-silent")):
            for j, model in enumerate(MODELS if i == 0 else reversed(MODELS)):
                offset = (i + j + 1) % 3
                for arm in VARIANTS[offset:] + VARIANTS[:offset]:
                    yield arm, name, model, 1
        return
    if phase == "generalization":
        for i, name in enumerate(GENERALIZATION):
            for j, model in enumerate(MODELS if i % 2 == 0 else reversed(MODELS)):
                arms = ("ego", "candidate") if (i+j) % 2 else ("candidate", "ego")
                for arm in arms:
                    yield arm, name, model, 1
        return
    for repeat in (1, 2):
        for i, name in enumerate(SCENARIOS if repeat == 1 else reversed(SCENARIOS)):
            if repeat == 2 and name not in REPLICATED:
                continue
            for j, model in enumerate(MODELS if i % 2 == 0 else reversed(MODELS)):
                shift = (i + j + repeat - 1) % len(VARIANTS)
                for variant in VARIANTS[shift:] + VARIANTS[:shift]:
                    yield variant, name, model, repeat


def phase_dir(root, phase):
    return root if phase == "primary" else root / phase


def run(args):
    args.out.mkdir(exist_ok=True, parents=True)
    phases = ("primary", "first-read", "generalization") if args.phase == "all" else (args.phase,)
    os.environ["NODEUL_EGO_REVIEW_DIR"] = str(args.review_dir)
    podman = qa.which("podman")
    base = qa.image_id(podman, args.baseline_image)
    target = qa.container_target(podman)
    candidate = None
    candidate_ref = None
    guide = installed_guide(args.out) if "ego" in args.arm else None
    fixture_path = Path(qa.REPO) / "fixtures" / "nav" / "search-ready.html"
    fixture_sha = hashlib.sha256(fixture_path.read_bytes()).hexdigest()
    protocol = args.out / "protocol.json"
    if protocol.exists() and json.loads(protocol.read_text())["fixture_sha256"] != fixture_sha:
        raise RuntimeError("The local search fixture differs from the preregistration")
    def expired(*_):
        raise TimeoutError("Benchmark deadline exceeded")
    signal.signal(signal.SIGALRM, expired)
    with ExitStack() as stack:
        lock = stack.enter_context((args.out / ".runner-lock").open("a"))
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        entries = []
        for phase in phases:
            seen = set()
            for arm in args.arm:
                path = phase_dir(args.out, phase) / arm / "runs.jsonl"
                if path.exists():
                    for row in map(json.loads, path.read_text().splitlines()):
                        if row["status"] != "harness_error":
                            seen.add((arm, row["task"], row["requested_model"], row["repeat"]))
            entries.extend((phase, *key) for key in plan(phase) if key[0] in args.arm and key not in seen
                           and (not args.task or key[1] in args.task)
                           and (not args.model or key[2] in args.model)
                           and (not args.repeat or key[3] in args.repeat))
        ego_ready = False
        deferred = []
        for key in entries:
            phase, variant, scenario, model, repeat = key
            if variant == "candidate":
                marker = args.out / "candidate-image.txt"
                image = args.candidate_image or (marker.read_text().strip() if marker.exists() else None)
                if not image or (args.out / ".hold-candidate").exists():
                    deferred.append(key)
                    continue
                if image != candidate_ref:
                    new_id = qa.image_id(podman, image)
                    if new_id == base or (candidate is not None and candidate != new_id):
                        raise RuntimeError("Candidate image is identical to baseline or changed mid-suite")
                    candidate, candidate_ref = new_id, image
            if variant == "candidate" and candidate and deferred:
                entries.extend(deferred)
                deferred.clear()
            if variant == "ego" and not ego_ready:
                benchmark_space(stack)
                ego_ready = True
            opts = SimpleNamespace(out=phase_dir(args.out, phase) / variant, image=candidate if variant == "candidate" else base,
                                   podman=podman, target=target, mount_cli=False, guide=guide,
                                   expected_search_fixture=fixture_sha,
                                   prompt_note=FIRST_READ_PROMPT if phase == "first-read" else "")
            opts.out.mkdir(exist_ok=True, parents=True)
            print(f"Starting {phase} {variant} {scenario} {model} repeat {repeat}", flush=True)
            signal.alarm(150)
            row = run_case(opts, scenario, model, "ego-guided" if variant == "ego" else "nodeul", repeat)
            if row["status"] == "interrupted":
                return 130
            if row["status"] == "harness_error":
                return 1
        if deferred:
            print(f"Candidate not yet supplied for {len(deferred)} pending cells", flush=True)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path(qa.RESULTS_DIR) / "defaultwait-20261205")
    parser.add_argument("--phase", choices=("primary", "first-read", "generalization", "all"), default="primary")
    parser.add_argument("--task", choices=sorted(set(SCENARIOS + GENERALIZATION)), action="append")
    parser.add_argument("--model", choices=MODELS, action="append")
    parser.add_argument("--repeat", type=int, choices=(1, 2), action="append")
    parser.add_argument("--arm", choices=VARIANTS, action="append")
    parser.add_argument("--baseline-image", required=True)
    parser.add_argument("--candidate-image")
    parser.add_argument("--review-dir", type=Path, required=True)
    args = parser.parse_args()
    if args.arm is None:
        args.arm = list(VARIANTS)
    if not args.review_dir.is_absolute():
        parser.error("--review-dir must be an absolute path dedicated to this experiment")
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())
