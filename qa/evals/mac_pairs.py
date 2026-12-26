"""Matched macOS model trials. Only run through the macOS archive QA launcher."""

import argparse
import hashlib
import json
import os
import signal
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE / "lib"), str(HERE.parent / "desktop")]
import run
from installed import MAC, InstalledApp
from mac_fixture import COMMON, DELAYED, MacBrowser

import qa


def expire(*_):
    raise TimeoutError("evaluation deadline exceeded")


def measure(options, stack):
    cases = run.catalogue()
    tasks = [cases[name] for name in COMMON + (DELAYED if options.include_delayed else ())]
    options.out = options.out.resolve()
    options.out.mkdir(parents=True, exist_ok=True)
    stack.enter_context(run.lock(options.out / ".runner.lock"))
    if (options.out / "runs.jsonl").exists() or (options.out / "cohort.json").exists():
        raise ValueError("Each paired comparison needs a new output directory")
    with options.archive.open("rb") as archive:
        options.fingerprint = hashlib.file_digest(archive, "sha256").hexdigest()
    # Compile before timing. Each backend also checks the same fixture build before serving it.
    qa.run(["cargo", "build", "--quiet", "--locked", "-p", "nb-fixture"], cwd=qa.REPO)
    temp = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="budeul-model-")))
    env = {
        k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))
    }
    env.update(BUDEUL_BROWSER_ALLOW_LOOPBACK="1", BUDEUL_BROWSER_DESKTOP_HOME=str(temp / "data"))
    began = time.monotonic()
    options.app = stack.enter_context(InstalledApp(options.bin_dir, env))
    launch = {"budeul_archive_launch_s": time.monotonic() - began}
    if options.probe:
        for case in tasks:
            with ExitStack() as trial:
                browser = MacBrowser(trial, options, case, "probe")
                output, error = browser.call("act", {"steps": [{"do": "goto", "url": case["url"]}]})
                if error or browser.controller.actual not in output or browser.audit()["events"]:
                    raise RuntimeError(f"Unexpected initial state of {case['id']}")
                print(case["id"], "PASS isolated opening")
        return 0
    # The Space and app start once. No retained or borrowed personal space is accepted.
    if any(
        k in os.environ for k in ("BUDEUL_BENCH_EGO_SPACE_ID", "BUDEUL_BENCH_EGO_KEEP_FOR_NEXT")
    ):
        raise ValueError("Use a fresh benchmark space for the desktop comparison")
    guide = run.installed_guide(options.out)
    review_dir = options.out / "reviews"
    review_dir.mkdir(mode=0o700)
    os.environ["BUDEUL_EGO_REVIEW_DIR"] = str(review_dir)
    print("Ego approval directory", review_dir, flush=True)
    run.pin_cohort(
        options.out,
        tasks,
        run.BASE,
        run.DEVELOPER,
        {
            "budeul": {"macos_zip": options.fingerprint},
            "ego": {
                "guide": hashlib.sha256(guide).hexdigest(),
                "instructions": run.digest(run.guided_instructions(guide)),
            },
        },
        [],
    )
    began = time.monotonic()
    run.benchmark_space(stack)
    launch["ego_space_creation_s"] = time.monotonic() - began
    (options.out / "startup.json").write_text(json.dumps(launch, indent=2) + "\n")
    signal.signal(signal.SIGALRM, expire)
    for index, case in enumerate(tasks):
        for i, model in enumerate(run.MODELS):
            for engine in run.backend_order(run.BACKENDS, True, index, i, 1):
                row = run.run_one(options, case, model, engine, 1, guide, make_budeul=MacBrowser)
                run.write_summary(options.out)
                if row["status"] == "interrupted":
                    return 130
                if row["verdict"]["status"] in (
                    "harness_error",
                    "grader_error",
                    "out_of_scope",
                    "blocked",
                ):
                    return 1
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--include-delayed", action="store_true")
    parser.add_argument(
        "--probe",
        action="store_true",
        help="Open local fixtures in the isolated app without models or ego.",
    )
    args = parser.parse_args()
    if not MAC or args.bin_dir.resolve().parent.parent.parent.name != "qa.noindex":
        parser.error("Use qa/run.sh desktop --macos-archive ZIP --model-pairs")
    os.umask(0o077)
    with ExitStack() as stack:
        return measure(args, stack)


if __name__ == "__main__":
    raise SystemExit(main())
