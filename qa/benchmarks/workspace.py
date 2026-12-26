"""Measure the installed desktop browser's response to a local, continuously changing page."""
import argparse
import contextlib
import json
import math
import os
import re
import select
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

QA = Path(__file__).resolve().parents[1]
# qa/run.sh uses Python isolated mode. Import only the local QA helpers.
sys.path.insert(0, str(QA / "desktop"))
from installed import DESKTOP_ENTRY, MAC, InstalledApp, wait

# Record the page-side interval independently of CLI startup and control-socket
# polling. Only the disposable copy gets this listener. The original click handler
# updates the result synchronously. Two animation frames allow a paint in between.
RENDER_PROBE = """
<script>
document.querySelector('#poke').addEventListener('click', event => {
  if (!event.isTrusted) return;
  const start = performance.now();
  requestAnimationFrame(() => requestAnimationFrame(() => {
    const status = document.querySelector('#status');
    const rect = status.getBoundingClientRect();
    if (document.visibilityState !== 'visible' || !status.checkVisibility() ||
        status.innerText !== '버튼을 눌렀습니다' || rect.bottom <= 0 || rect.top >= innerHeight ||
        rect.right <= 0 || rect.left >= innerWidth) return;
    const sample = new URLSearchParams(location.search).get('sample');
    document.title = 'Rendered ' + sample + ' ' + (performance.now() - start).toFixed(2);
  }));
}, {once: true});
</script>
"""


def checked_json(env, *argv):
    return json.loads(subprocess.check_output(argv, env=env, text=True, timeout=65))


def rendered_interval(workspace, tab, url, sample):
    def completed():
        state = workspace.read()
        current = next((item for item in state["tabs"] if item["active"]), None)
        if not current or current["id"] != tab or current["url"] != url:
            return None
        match = re.fullmatch(rf"Rendered {sample} (\d+\.\d+)", current["title"])
        return match

    match = wait(completed, f"rendered result on tab {tab} for sample {sample}", seconds=10)
    return float(match[1])


def action_sample(cli, env, origin, sample, mode, workspace, new_tab=False):
    url = f"{origin}/nav/busy.html?sample={sample}"

    def act(flags, *step):
        result = checked_json(env, cli, "--profile", "default", "--json", "act", *flags, *step)
        if not result["ok"]:
            raise RuntimeError(result["text"])
        page = result["data"]["observation"]["page"]
        if page["url"] != url:
            raise RuntimeError("The action observed a different page")
        return page["tab"], result["text"].split("[view]")[-1]

    initial = {"default": [], "until": ["--until-text", "눌러 보기"], "load": ["--until-load"]}
    completion = [] if mode == "default" else ["--until-text", "버튼을 눌렀습니다"]
    start = time.perf_counter()
    navigation = ("tab", "new") if new_tab else ("goto",)
    tab, first = act(initial[mode], *navigation, url)
    target = re.search(r'button "눌러 보기".*?\[ref=(e[0-9]+)\]', first)
    if not target or "움직이는 중" not in first or "버튼을 눌렀습니다" in first:
        raise RuntimeError("The page was not in its initial state")
    click = time.perf_counter()
    after, text = act(completion, "click", target[1])
    if after != tab or "버튼을 눌렀습니다" not in text:
        raise RuntimeError("Click result was not visible on the original tab")
    end = time.perf_counter()
    timing = {"load_ms": (click - start) * 1000, "click_ms": (end - click) * 1000,
              "total_ms": (end - start) * 1000}
    if workspace is not None:
        timing["render_ms"] = rendered_interval(workspace, tab, url, sample)
    if new_tab:
        checked_json(env, cli, "--profile", "default", "--json", "act", "tab", "close", tab)
    return timing


EGO_SAMPLE = r"""
const page = task.page("p1");
const start = performance.now();
await page.goto(url);
const first = await page.snapshot();
const target = first.match(/button \[ref=(\d+), loc=role:button\[name="눌러 보기"/);
if (!target || !first.includes("움직이는 중") || first.includes("버튼을 눌렀습니다"))
  throw Error("The page was not in its initial state");
const click = performance.now();
await page.click("@" + target[1]);
const text = await page.snapshot();
if (!text.includes("버튼을 눌렀습니다")) throw Error("Missing result in first observation");
const end = performance.now();
if ((await page.url()) !== url) throw Error("The action observed a different page");
console.log("EGO_FIXTURE_RESULT " + JSON.stringify({
  load_ms:click-start, click_ms:end-click, total_ms:end-start
}));
"""


def compare_defaults(cli, env, origin, args):
    """Alternate the two products on the same local server with no wait options."""
    sys.path.insert(0, str(QA / "evals/lib"))
    import ego_benchmark_adapter as ego

    if os.environ.get("BUDEUL_BENCH_EGO_SPACE_ID") or os.environ.get("BUDEUL_BENCH_EGO_KEEP_FOR_NEXT"):
        raise RuntimeError("The default comparison needs a fresh, disposable ego space")
    if args.matrix:
        sys.path.insert(0, str(QA / "benchmarks"))
        import observation_pairs

        return observation_pairs.compare(ego, cli, env, checked_json, origin, args)
    results = {"default": [], "ego": []}
    with contextlib.ExitStack() as stack:
        ego.benchmark_space(stack)
        for index in range(-args.warmup, args.repeat):
            for mode in (("default", "ego") if index % 2 else ("ego", "default")):
                sample = f"{index}-{mode}"
                if mode == "default":
                    row = action_sample(cli, env, origin, sample, mode, None)
                    row["cli_wall_ms"] = row["total_ms"]
                else:
                    url = f"{origin}/nav/busy.html?sample={sample}"
                    # Exclude the native Node process launch, as in the previous ego
                    # measurements. The lookup and both verified snapshots are timed.
                    script = ego.space_script() + f"const url={json.dumps(url)};\n" + EGO_SAMPLE
                    started = time.perf_counter()
                    row = ego.ego(script)
                    row["cli_wall_ms"] = (time.perf_counter() - started) * 1000
                if index >= 0:
                    results[mode].append(row)
    return results


def frame_samples(helper, env, count):
    """Only the explicitly requested external Chromium compatibility path has a frame API."""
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
                if not select.select([bridge.stdout], [], [], 15)[0]:
                    raise RuntimeError("The compatibility bridge did not return a frame")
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
            try:
                bridge.wait(timeout=10)
            except subprocess.TimeoutExpired:
                bridge.kill()
                raise
    return result


@contextlib.contextmanager
def browser(args, helper, env):
    if args.chromium is None:
        with InstalledApp(args.bin_dir, env, desktop_entry=args.desktop_entry, show_window=args.show_window) as app:
            workspace = app.workspace("default")
            # A single negative probe outside the timed section. No frame bridge.
            workspace.request("/v1/desktop/frame", expected=404)
            yield workspace if app.show_window else None
    else:
        env["BUDEUL_BROWSER_CHROMIUM"] = str(args.chromium)
        checked_json(env, helper, "open", "default")
        try:
            yield None
        finally:
            checked_json(env, helper, "quit", "default")


def measure(args):
    cli = args.bin_dir / "budeul-browser"
    helper = args.bin_dir / "budeul-browser-desktop"
    with tempfile.TemporaryDirectory(prefix="budeul-measure-") as tmp:
        root = Path(tmp)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))}
        env.update(BUDEUL_BROWSER_ALLOW_LOOPBACK="1", BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"))
        site = QA / "fixtures/site"
        if args.chromium is None and (not MAC or args.show_window):
            site = shutil.copytree(site, root / "site")
            busy = site / "nav/busy.html"
            html = busy.read_text(encoding="utf-8")
            busy.write_text(html.replace("</body>", RENDER_PROBE + "</body>"), encoding="utf-8")
        command = [args.fixture, "--root", site, "--port-a", "0", "--port-b", "0"]
        with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, text=True) as server:
            try:
                if not select.select([server.stdout], [], [], 15)[0]:
                    raise RuntimeError("Timed out starting the fixture server")
                match = re.search(r"ORIGIN_A (http://127.0.0.1:[0-9]+)", server.stdout.readline())
                if not match:
                    raise RuntimeError("Fixture server did not report its local address")
                origin = match[1]
                with browser(args, helper, env) as workspace:
                    if args.compare_ego:
                        return compare_defaults(cli, env, origin, args)
                    results = {"default": [], "until": []}
                    if args.include_load:
                        results["load"] = []
                    modes = list(reversed(results))
                    for index in range(-args.warmup, args.repeat):
                        offset = index % len(modes)
                        for mode in modes[offset:] + modes[:offset]:
                            timing = action_sample(cli, env, origin, f"{index}-{mode}", mode, workspace, args.new_tab)
                            if index >= 0:
                                results[mode].append(timing)
                    if args.chromium is not None:
                        checked_json(env, cli, "--profile", "default", "--json", "act", "goto",
                                     origin + "/real/result-list.html")
                        results.update(frame_samples(helper, env, args.frames or 20))
                    return results
            finally:
                server.terminate()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--bin-dir", type=Path, required=True, help="Contents/MacOS or /usr/lib/budeul-browser")
    parser.add_argument("--desktop-entry", default=DESKTOP_ENTRY, help="Ubuntu package's desktop entry")
    parser.add_argument("--show-window", action="store_true",
                        help="On macOS, show the test window and measure visible render_ms")
    parser.add_argument("--fixture", type=Path, default=QA.parent / "target/debug/budeul-browser-fixture")
    parser.add_argument("--samples", type=Path, help="Write individual measurements to a new JSON file")
    parser.add_argument("--compare-ego", action="store_true", help="Compare default goto and click with an isolated ego task")
    parser.add_argument("--matrix", action="store_true", help="Keep first-read misses on varied paired workloads")
    parser.add_argument("--new-tab", action="store_true", help="Open each sample in a fresh tab instead of navigating")
    parser.add_argument("--include-load", action="store_true", help="Also test --until-load followed by --until-text")
    parser.add_argument("--warmup", type=int, default=0, help="Extra rounds per mode to exclude from the results")
    parser.add_argument("--repeat", type=int, default=7)
    parser.add_argument("--chromium", type=Path, help="Use the compatibility path with this absolute executable path")
    parser.add_argument("--frames", type=int, help="Frame pairs for --chromium only (default 20)")
    args = parser.parse_args()
    if args.matrix and not args.compare_ego:
        parser.error("--matrix requires --compare-ego")
    if args.compare_ego and (args.new_tab or args.include_load or args.chromium or args.show_window):
        parser.error("--compare-ego requires the default installed-app path and same-tab navigation")
    if args.warmup < 0:
        parser.error("warmup must be nonnegative")
    if args.repeat < 1 or (args.frames is not None and args.frames < 1):
        parser.error("repeat and frames must be positive")
    if args.frames is not None and args.chromium is None:
        parser.error("--frames requires --chromium")
    if args.chromium is not None and not (args.chromium.is_absolute() and args.chromium.is_file()
                                           and os.access(args.chromium, os.X_OK)):
        parser.error("--chromium requires an absolute path to an executable file")
    if args.samples and (args.samples.exists() or not args.samples.parent.is_dir()):
        parser.error("--samples needs a new file in an existing directory")
    samples = measure(args)
    if args.samples:
        with args.samples.open("x", encoding="utf-8") as stream:
            json.dump(samples, stream, indent=2)
            stream.write("\n")
    for label, rows in samples.items():
        metrics = [key for key in rows[0] if not key.endswith("_ok")]
        correct = {key: sum(row[key] for row in rows) for key in rows[0] if key.endswith("_ok")}
        medians = {key: round(statistics.median(row[key] for row in rows), 2) for key in metrics}
        rank = math.ceil(.95 * len(rows)) - 1
        p95 = {key: round(sorted(row[key] for row in rows)[rank], 2) for key in metrics}
        engine = "ego" if label.split("/")[0] == "ego" else ("chromium" if args.chromium else "electron")
        print(json.dumps({"engine": engine,
                          "navigation": "tab new" if args.new_tab else "goto", "mode": label,
                          "n": len(rows), **correct, "median": medians, "p95": p95}))
