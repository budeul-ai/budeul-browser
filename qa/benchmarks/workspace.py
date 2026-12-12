"""Time a packaged desktop browser using disposable loopback fixtures, without a model."""
import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time

QA = Path(__file__).resolve().parents[1]


def checked_json(env, *argv):
    return json.loads(subprocess.check_output(argv, env=env, text=True, timeout=65))


def action_sample(cli, env, origin, index, explicit):
    def act(until, *step):
        flags = ["--until-text", until] if explicit else []
        result = checked_json(env, cli, "--profile", "default", "--json", "act", *flags, *step)
        if not result["ok"]:
            raise RuntimeError(result["text"])
        return result["text"].split("[view]")[-1]

    start = time.perf_counter()
    first = act("눌러 보기", "goto", f"{origin}/nav/busy.html?sample={index}")
    target = re.search(r'button "눌러 보기".*?\[ref=(e[0-9]+)\]', first)
    if not target or "움직이는 중" not in first or "버튼을 눌렀습니다" in first:
        raise RuntimeError("The page was not in its initial state")
    click = time.perf_counter()
    if "버튼을 눌렀습니다" not in act("버튼을 눌렀습니다", "click", target[1]):
        raise RuntimeError("Click result was not visible")
    end = time.perf_counter()
    return {"load_ms": (click - start) * 1000, "click_ms": (end - click) * 1000,
            "total_ms": (end - start) * 1000}


def frame_samples(helper, env, count):
    result = {"full_frame": [], "previous_frame": []}
    with subprocess.Popen([helper, "bridge", "default"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as bridge:
        try:
            previous = None
            for index in range(2 * (count + 1)):
                request = {"op": "frame"}
                if index % 2:
                    request["previous"] = previous
                start = time.perf_counter()
                bridge.stdin.write(json.dumps(request).encode() + b"\n")
                bridge.stdin.flush()
                raw = bridge.stdout.readline()
                elapsed = (time.perf_counter() - start) * 1000
                frame = json.loads(raw)
                if frame.get("jpeg") and frame.get("token"):
                    previous = frame["token"]
                elif not (index % 2 and frame.get("unchanged")):
                    raise RuntimeError(frame.get("error", "Missing a page frame"))
                if index >= 2:  # Exclude the first full/conditional pair.
                    group = "previous_frame" if index % 2 else "full_frame"
                    result[group].append({"bytes": len(raw), "ms": elapsed})
        finally:
            bridge.stdin.close()
            bridge.wait(timeout=10)
    return result


def measure(args):
    cli = args.bin_dir / "budeul-browser"
    helper = args.bin_dir / "budeul-browser-desktop"
    with tempfile.TemporaryDirectory(prefix="budeul-measure-") as tmp:
        env = {k: v for k, v in os.environ.items() if not k.startswith("BUDEUL_BROWSER_")}
        env.update(BUDEUL_BROWSER_ALLOW_LOOPBACK="1", BUDEUL_BROWSER_DESKTOP_HOME=tmp)
        command = [args.fixture, "--root", QA / "fixtures/site", "--port-a", "0", "--port-b", "0"]
        with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              text=True) as server:
            try:
                ready = server.stdout.readline()
                match = re.search(r"ORIGIN_A (http://127.0.0.1:[0-9]+)", ready)
                if not match:
                    raise RuntimeError("Fixture server did not report its local address")
                origin = match[1]
                checked_json(env, helper, "open", "default")
                try:
                    results = {"default": [], "until": []}
                    for index in range(args.repeat):
                        order = ("until", "default") if index % 2 == 0 else ("default", "until")
                        for mode in order:
                            results[mode].append(action_sample(cli, env, origin, index, mode == "until"))
                    checked_json(env, cli, "--profile", "default", "--json", "act", "goto",
                                 origin + "/real/result-list.html")
                    results.update(frame_samples(helper, env, args.frames))
                    return results
                finally:
                    checked_json(env, helper, "quit", "default")
            finally:
                server.terminate()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True, help="Contents/MacOS or /usr/lib/budeul-browser")
    parser.add_argument("--fixture", type=Path, default=QA.parent / "target/debug/budeul-browser-fixture")
    parser.add_argument("--repeat", type=int, default=7)
    parser.add_argument("--frames", type=int, default=20)
    args = parser.parse_args()
    if min(args.repeat, args.frames) < 1:
        parser.error("repeat and frames must be positive")
    samples = measure(args)
    for label, rows in samples.items():
        medians = {key: round(statistics.median(row[key] for row in rows), 2) for key in rows[0]}
        print(json.dumps({"mode": label, "n": len(rows), "median": medians}))
