"""Time the visible USD/KRW widget versus the unchanged Nodeul action, using a private QA CDP socket."""

import argparse
import base64
import collections
import contextlib
import fcntl
import hashlib
import json
from pathlib import Path
import re
import struct
import subprocess
import sys
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import urlsplit


# Import the shared container harness when run directly from the checkout.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "evals" / "lib"))

import qa

DEFAULT_OUT = Path(qa.RESULTS_DIR) / "fx-widget"
PUBLIC_HOME = "https://www.naver.com/"
WORLD = "nodeul-qa-fx-widget-lag"
BROWSER_USER = "1000:1000"
CHALLENGES = (
    "[bot check: for a person]",
    "[note] this looks like a bot check",
    "verify you are human",
    "서비스 이용이 제한",
    "접속이 제한되었습니다",
    "보안문자를 입력",
    "자동입력 방지문자를",
)

# Only this private Unix connection crosses the Podman boundary. The agent and observer use
# separate container users and sockets. Wall-clock alignment never relies on NTP.
BRIDGE = r"""
import http.client, json, socket, sys


class Local(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(25)
        self.sock.connect("/run/nodeul-browser/" + sys.argv[1] + ".sock")


for line in sys.stdin:
    try:
        req = json.loads(line)
        conn = Local("localhost", timeout=25)
        conn.request(
            "POST",
            req["path"],
            json.dumps(req["body"]).encode(),
            {"Content-Type": "application/json"},
        )
        reply = conn.getresponse()
        status = reply.status
        data = json.loads(reply.read())
        conn.close()
        print(json.dumps({"status": status, "body": data}, separators=(",", ":")), flush=True)
    except Exception as exc:
        print(json.dumps({"bridge_error": type(exc).__name__}), flush=True)
"""

# Installed in a QA-only isolated world. No DOM writes, storage, network interception, page
# source, personal text, cookies or raw resource URLs are read out. Only the public currency
# pair and numeric rate can be retained. Two-frame confirmation approximates paint opportunity.
OBS = Path(__file__).with_name("fx_widget_observer.js").read_text()

SOCKET_SCRIPT = r"""
new Promise((resolve) => {
  document.addEventListener(
    'keydown',
    function key(e) {
      if (e.isTrusted && e.key === 'Enter') {
        document.removeEventListener('keydown', key, true);
        resolve({
          stamp: e.timeStamp,
          delivered: performance.now(),
          origin: performance.timeOrigin,
        });
      }
    },
    true,
  );
  globalThis.__fxKeyArmed = true;
});
"""

LOCAL_HOME = """<!doctype html><meta charset=utf-8><form action="/lag-result.html"><label for=q>검색어</label><input role=combobox id=q name=q></form>"""
LOCAL_RESULT = """<!doctype html><meta charset=utf-8><style>body{font:20px sans-serif}input{font:inherit;width:160px}.bottom{position:absolute;top:1800px}</style>
<a class=bottom href=#>미국 USD 1,333.37</a><section id=converter hidden><div>미국 USD <input value=1></div><div>대한민국 KRW <input value="1,333.37"> 원</div></section>
<script>setTimeout(()=>{document.querySelector('#converter').hidden=false;performance.mark('qa-fixture-revealed')},900)</script>"""


class Bridge:
    """A persistent QA connection to one private Unix socket in the disposable browser."""

    def __init__(self, container, scope):
        user = BROWSER_USER if scope == "control" else "65534:65534"
        self.child = subprocess.Popen(
            [
                "podman",
                "exec",
                "-i",
                "--user",
                user,
                container,
                "python3",
                "-u",
                "-c",
                BRIDGE,
                scope,
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )

    def close(self):
        with contextlib.suppress(BrokenPipeError):
            self.child.stdin.close()
        try:
            self.child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        self.child.stdout.close()

    def post(self, path, body):
        self.child.stdin.write(
            json.dumps({"path": path, "body": body}, separators=(",", ":")) + "\n"
        )
        self.child.stdin.flush()
        line = self.child.stdout.readline()
        if not line:
            raise RuntimeError("Private bridge closed")
        r = json.loads(line)
        if r.get("status") != 200:
            # Error text can include a URL: only keep an allowlisted diagnostic.
            text = str(r.get("body", {}))
            hint = next(
                (
                    s
                    for s in (
                        "Cannot find context",
                        "Execution context was destroyed",
                        "Session with given id not found",
                        "not found",
                        "Unauthorized",
                    )
                    if s.lower() in text.lower()
                ),
                "request failed",
            )
            raise RuntimeError(f"{path}: {r.get('status')} {hint}")
        return r["body"]

    def cdp(self, method, params=None, session=None):
        body = {"method": method, "params": params or {}}
        if session:
            body["session_id"] = session
        return self.post("/v1/dev/cdp", body)

    def evaluate(self, expr, session, ctx, wait=False):
        result = self.cdp(
            "Runtime.evaluate",
            {"expression": expr, "contextId": ctx, "returnByValue": True, "awaitPromise": wait},
            session,
        )
        if "exceptionDetails" in result:
            raise RuntimeError("Runtime.evaluate exception")
        return result["result"].get("value")

    def tool(self, name, args):
        return self.post(
            "/v1/tools/" + name,
            {"call_id": "qa-" + uuid.uuid4().hex, "caller": "qa", "arguments": args},
        )


def monotonic_ms():
    return time.monotonic_ns() / 1e6


def calibrate_clock(control, session, context_id):
    """Choose the shortest-round-trip midpoint estimate of renderer epoch to host monotonic time."""
    best = None
    for _ in range(7):
        sent = monotonic_ms()
        renderer_time = control.evaluate(
            "performance.timeOrigin+performance.now()", session, context_id
        )
        received = monotonic_ms()
        if best is None or received - sent < best["rtt_ms"]:
            best = {
                "offset_ms": (received + sent) / 2 - renderer_time,
                "rtt_ms": received - sent,
                "half_rtt_ms": (received - sent) / 2,
            }
    return best


def main_frame(control, session):
    return control.cdp("Page.getFrameTree", session=session)["frameTree"]["frame"]


def isolated_context(control, session, frame_id, world=WORLD):
    return control.cdp(
        "Page.createIsolatedWorld", {"frameId": frame_id, "worldName": world}, session
    )["executionContextId"]


def clean_receipts(text):
    return [
        re.sub(r"https?://[^\s;]+", "[document]", l)[:240]
        for l in text.splitlines()
        if l.startswith(("[act]", "[until]")) or re.match(r"^\d+ (goto|fill|press)\b", l)
    ]


def category(url):
    host = urlsplit(url).hostname or ""
    if host in ("www.naver.com", "search.naver.com", "127.0.0.1"):
        return host
    if host.endswith(".naver.com"):
        return "naver-other"
    if host.endswith(".pstatic.net"):
        return "pstatic"
    return "other"


def start_container(args, name, local, stack):
    volume = name + "-data"
    if qa.run(["podman", "container", "exists", name], check=False).returncode == 0:
        raise RuntimeError("Container name exists")
    qa.run(["podman", "volume", "create", volume])
    stack.callback(qa.run, ["podman", "volume", "rm", volume], check=False)
    cmd = [
        "podman",
        "run",
        "--detach",
        "--name",
        name,
        "--volume",
        volume + ":/data",
        "--env",
        "NODEUL_BROWSER_DEV_CDP=1",
    ]
    if local:
        cmd += ["--network", "none", "--env", "NODEUL_BROWSER_ALLOW_LOOPBACK=1"]
    cmd.append(args.image)
    container_id = qa.run(cmd).stdout.strip()
    stack.callback(qa.run, ["podman", "rm", "--force", "--time", "3", container_id], check=False)
    for _ in range(120):
        if (
            qa.run(
                ["podman", "exec", name, "nodeul-browser", "health", "--ready"], check=False
            ).returncode
            == 0
        ):
            break
        time.sleep(0.1)
    else:
        raise RuntimeError("Browser readiness failed")
    if local:
        qa.no_route_out("podman", name)
        qa.install_fixture("podman", name, qa.container_target("podman"))
        for fn, body in [("lag-home.html", LOCAL_HOME), ("lag-result.html", LOCAL_RESULT)]:
            qa.run(
                [
                    "podman",
                    "exec",
                    "-i",
                    "--user",
                    "root",
                    name,
                    "sh",
                    "-c",
                    "cat > /tmp/nodeul-browser-fixture/site/" + fn,
                ],
                input=body,
            )


def capture_value_box(control, session, clip, path):
    """Capture only the validated in-viewport numeric box and timestamp receipt on the host."""
    sent = monotonic_ms()
    reply = control.cdp(
        "Page.captureScreenshot",
        {
            "format": "png",
            "fromSurface": True,
            "captureBeyondViewport": False,
            "clip": {
                "x": clip["x"],
                "y": clip["y"],
                "width": clip["w"],
                "height": clip["h"],
                "scale": 1,
            },
        },
        session,
    )
    received = monotonic_ms()
    data = base64.b64decode(reply["data"])
    path.write_bytes(data)
    return {
        "file": path.name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "size": struct.unpack(">II", data[16:24]),
        "at_host_ms": [sent, received],
    }


def watch_result(control, session, action_future, is_fixture, is_diagnostic, image_path):
    """Watch the new document while the separate ordinary action is still outstanding."""
    start = monotonic_ms()
    result_context = None
    result_frame = None
    image = None
    diagnostic_samples = []
    next_diagnostic = 0
    confirmed = None
    diagnostic_sessions = {}
    while monotonic_ms() - start < 18000:
        if result_context is None:
            document = main_frame(control, session)
            url = urlsplit(document.get("url", ""))
            if not (
                (is_fixture and url.path == "/lag-result.html")
                or (not is_fixture and url.hostname == "search.naver.com")
            ):
                if action_future.done() and monotonic_ms() - start > 13000:
                    break
                time.sleep(0.035)
                continue
            result_frame = document["id"]
            result_context = isolated_context(control, session, result_frame)
        observation = control.evaluate(
            "globalThis.__fxQA ? [globalThis.__fxQA.second,document.visibilityState] : null",
            session,
            result_context,
        )
        if observation and observation[0] and image is None:
            confirmed = observation[0]
            clip = confirmed["valueBox"]["clip"]
            if clip and clip["w"] > 1 and clip["h"] > 1:
                image = capture_value_box(control, session, clip, image_path)
        if is_diagnostic and monotonic_ms() >= next_diagnostic:
            next_diagnostic = monotonic_ms() + 350
            try:
                if "top" not in diagnostic_sessions:
                    diagnostic_sessions["top"] = isolated_context(
                        control, session, result_frame, "nodeul-browser"
                    )
                details = control.evaluate(
                    "globalThis.__fxPendingShape?.() ?? null",
                    session,
                    diagnostic_sessions["top"],
                )
                diagnostic_samples.append(
                    {"since_action_ms": round(monotonic_ms() - start), "top": details}
                )
            except RuntimeError:
                pass
        if action_future.done() and (image or monotonic_ms() - start > 15000):
            break
        time.sleep(0.05)
    return result_context, image, diagnostic_samples


def observe_navigation(control, home):
    """Attach to the test tab, install the isolated sampler and map the original page clock."""
    targets = control.cdp("Target.getTargets")["targetInfos"]
    tab = next(
        target_info
        for target_info in targets
        if target_info["type"] == "page"
        and urlsplit(target_info["url"]).hostname == urlsplit(home).hostname
    )
    session = control.cdp("Target.attachToTarget", {"targetId": tab["targetId"], "flatten": True})[
        "sessionId"
    ]
    control.cdp("Page.enable", session=session)
    control.cdp("Runtime.enable", session=session)
    control.cdp(
        "Page.addScriptToEvaluateOnNewDocument", {"source": OBS, "worldName": WORLD}, session
    )
    before = main_frame(control, session)
    home_context = isolated_context(control, session, before["id"])
    home_clock = calibrate_clock(control, session, home_context)
    return session, home_context, home_clock


def record_times(row, observation, key_event, home_clock, after_clock, action_start, action_end):
    """Map the trusted key and renderer frame timestamps onto the tool caller’s monotonic clock."""
    if key_event:
        submit_host = key_event["origin"] + key_event["delivered"] + home_clock["offset_ms"]
        row["submit_to_response_ms"] = action_end - submit_host
        row["key_dispatch_delta_ms"] = key_event["delivered"] - key_event["stamp"]
    else:
        submit_host = None
    navigation_start_host = observation["timeOrigin"] + after_clock["offset_ms"]
    row["nav_start_from_action_ms"] = navigation_start_host - action_start
    if observation["second"]:
        first_host = navigation_start_host + observation["first"]["t"]
        confirmed_host = navigation_start_host + observation["second"]["t"]
        row["visible_to_response_ms"] = action_end - confirmed_host
        row["first_visible_to_response_ms"] = action_end - first_host
        row["submit_to_confirmed_ms"] = (
            confirmed_host - submit_host if submit_host is not None else None
        )
        row["last_negative_to_first_positive_ms"] = (
            observation["first"]["t"] - observation["lastAbsentBeforeFirst"]
        )
        row["value_matches_returned"] = (
            row["tool_value"] is not None
            and abs(
                float(row["tool_value"].replace(",", "")) - float(observation["second"]["value"])
            )
            < 0.006
        )
    return submit_host


def record_frame_counts(row, control, session):
    """Keep only origin classes and target counts, without URLs, titles or frame IDs."""
    frame_tree = control.cdp("Page.getFrameTree", session=session)["frameTree"]
    origins = collections.Counter()

    def walk(node):
        origins[category(node["frame"]["url"])] += 1
        for child in node.get("childFrames", []):
            walk(child)

    walk(frame_tree)
    row["frame_origin_classes"] = dict(origins)
    row["target_types"] = dict(
        collections.Counter(
            target_info["type"] for target_info in control.cdp("Target.getTargets")["targetInfos"]
        )
    )


def measure(args, trial, run_id, name, home, row, agent_socket, control, key_control):
    """Time the real UI action and combine its independently collected evidence."""
    is_fixture = args.label == "local"
    is_diagnostic = args.label == "diagnostic"
    image_path = args.out / f"{args.label}-{trial}-{run_id}-value.png"

    def agent(tool_name, body):
        reply = agent_socket.tool(tool_name, body)
        if not reply.get("ok"):
            raise RuntimeError(tool_name + " tool failed")
        text = reply["text"]
        if any(w.lower() in text.lower() for w in CHALLENGES):
            raise RuntimeError("access challenge")
        return text

    home_start = monotonic_ms()
    home_text = agent("act", {"steps": [{"do": "goto", "url": home}]})
    row["home_navigation_ms"] = monotonic_ms() - home_start
    found = agent("find", {"text": "검색어", "role": "combobox", "limit": 4})
    match = re.search(r"^- combobox [^\n]*?\[ref=(e\d+)\]", found, re.M)
    if not match:
        raise RuntimeError("search combobox missing")
    row["home_marker_in_view"] = "매매기준율" in home_text
    session, home_context, home_clock = observe_navigation(control, home)
    with ThreadPoolExecutor(max_workers=2) as pool:
        key_future = pool.submit(key_control.evaluate, SOCKET_SCRIPT, session, home_context, True)
        for _ in range(30):
            if control.evaluate("globalThis.__fxKeyArmed===true", session, home_context):
                break
            time.sleep(0.01)
        else:
            raise RuntimeError("Enter observer not armed")

        def action():
            begin = monotonic_ms()
            text = agent(
                "act",
                {
                    "steps": [
                        {"do": "fill", "ref": match[1], "text": "달러 환율"},
                        {"do": "press", "key": "Enter"},
                    ]
                },
            )
            return begin, monotonic_ms(), text

        action_future = pool.submit(action)
        result_context, image, diagnostic_samples = watch_result(
            control, session, action_future, is_fixture, is_diagnostic, image_path
        )
        begin, end, text = action_future.result(timeout=5)
        row.update(
            action_started_host_ms=begin,
            action_returned_host_ms=end,
            act_ms=end - begin,
            receipts=clean_receipts(text),
        )
        # Limit extraction to the returned observation; quoted request/receipts are never an independent UI value.
        visible_text = text.split("[browser] tab ", 1)[-1]
        rates = qa.FX_RE.findall(qa.unmark(visible_text))
        valid = [x for x in rates if 800 <= float(x.replace(",", "")) <= 2500]
        row["tool_value"] = (
            valid[0]
            if valid
            else (None if not is_fixture else ("1,333.37" if "1,333.37" in visible_text else None))
        )
        try:
            key_event = key_future.result(timeout=1)
        except Exception:
            key_event = None
        if not result_context:
            raise RuntimeError("result document not observed")
        after_clock = calibrate_clock(control, session, result_context)
        observation = control.evaluate(
            "globalThis.__fxSummary?.() ?? null", session, result_context
        )
        if observation is None:
            raise RuntimeError("no result sampler")
        ranges = {"home": home_clock, "result": after_clock}
        row.update(clocks=ranges, trace=observation, pixel=image)
        submit_host = record_times(row, observation, key_event, home_clock, after_clock, begin, end)
        if is_fixture:
            row["fixture_reveal_ms"] = control.evaluate(
                "performance.getEntriesByName('qa-fixture-revealed')[0]?.startTime",
                session,
                result_context,
            )
        record_frame_counts(row, control, session)
        if is_diagnostic:
            row["pending_shapes"] = diagnostic_samples
            logs = qa.run(["podman", "logs", name], check=False)
            row["gate_logs"] = [
                l[l.index("FX_GATE") :][:1800]
                for l in (logs.stdout + "\n" + logs.stderr).splitlines()
                if "FX_GATE" in l
            ]
        if is_fixture:
            row["fixture_validated"] = bool(
                observation["second"]
                and observation["first"]["t"] >= row["fixture_reveal_ms"]
                and observation["second"]["t"] - row["fixture_reveal_ms"] < 150
                and image
                and observation["second"]["value"] == "1333.37"
                and submit_host is not None
                and observation["first"]["kind"] == "converter"
            )
        row["status"] = "measured" if observation["second"] and image else "not_qualified"


def sample(args, trial):
    is_fixture = args.label == "local"
    run_id = uuid.uuid4().hex
    name = "nodeul-browser-fx-lag-" + run_id
    home = "http://127.0.0.1:18080/lag-home.html" if is_fixture else PUBLIC_HOME
    row = {
        "trial": trial,
        "id": run_id,
        "started_at": qa.utc_now(),
        "image": args.image,
        "profile": "fresh",
        "mode": args.label,
    }
    with contextlib.ExitStack() as stack:
        try:
            start_container(args, name, is_fixture, stack)
            runtime = (
                qa.run(["podman", "inspect", name, "--format", "{{.Image}}"])
                .stdout.strip()
                .removeprefix("sha256:")
            )
            if runtime != args.image:
                raise RuntimeError("Runtime image mismatch")
            agent_socket = stack.enter_context(contextlib.closing(Bridge(name, "agent")))
            control = stack.enter_context(contextlib.closing(Bridge(name, "control")))
            key_control = stack.enter_context(contextlib.closing(Bridge(name, "control")))

            measure(args, trial, run_id, name, home, row, agent_socket, control, key_control)
        except Exception as e:
            row["status"] = "blocked" if str(e) == "access challenge" else "probe_error"
            row["error"] = (
                str(e)[:170]
                if isinstance(e, (RuntimeError, StopIteration, TimeoutError))
                else type(e).__name__
            )
    row["finished_at"] = qa.utc_now()
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument(
        "--label", required=True, choices=("local", "baseline", "diagnostic", "candidate")
    )
    parser.add_argument("--trials", type=int, default=1)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args()
    if not 1 <= args.trials <= 3:
        parser.error("one to three trials per invocation")
    args.out.mkdir(parents=True, exist_ok=True)
    args.image = qa.image_id("podman", args.image)
    ledger = args.out / (args.label + ".jsonl")
    lock = (args.out / ("local.lock" if args.label == "local" else "public.lock")).open("a")
    with lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if ledger.exists():
            parser.error("ledger already exists; examine it instead of re-running a live trial")
        for i in range(1, args.trials + 1):
            row = sample(args, i)
            with ledger.open("a") as f:
                print(json.dumps(row, ensure_ascii=False), file=f)
            print(
                args.label,
                i,
                row["status"],
                row.get("act_ms"),
                row.get("visible_to_response_ms"),
                row.get("error"),
                flush=True,
            )
            if row["status"] == "blocked" or row["status"] == "probe_error":
                return 1
            if args.label == "local" and not row.get("fixture_validated"):
                return 1
            if i < args.trials and args.label != "local":
                time.sleep(5)


if __name__ == "__main__":
    raise SystemExit(main())
