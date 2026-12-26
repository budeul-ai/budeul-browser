"""Shared container lifecycle, isolation probes and public-page accounting for browser QA."""

from __future__ import annotations

import datetime
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse


QA_DIR = str(Path(__file__).resolve().parents[2])
REPO = os.path.dirname(QA_DIR)
RESULTS_DIR = os.path.join(QA_DIR, "results")
QA_TARGET_DIR = os.path.join(REPO, "target", "qa")
NAME_PREFIX = "budeul-browser-qa"


def die(message: str, code: int = 1) -> None:
    print(f"qa: {message}", file=sys.stderr)
    sys.exit(code)


def log(message: str) -> None:
    print(f"[qa {time.strftime('%H:%M:%S')}] {message}", file=sys.stderr, flush=True)


def which(name: str) -> str:
    path = shutil.which(name)
    if not path:
        die(f"needs {name} on PATH")
    return path


def run(cmd: list, check: bool = True, timeout: float = 120, **kw) -> subprocess.CompletedProcess:
    result = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, **kw)
    if check and result.returncode != 0:
        raise RuntimeError(
            f"{' '.join(cmd[:6])}... exited {result.returncode}: "
            f"{(result.stderr or result.stdout).strip()[:500]}"
        )
    return result


def scrub(text: str) -> str:
    """Machine-local parts of a string (home, repository, temp paths, user name) replaced, before
    the string goes into a file that git does not ignore."""
    if not text:
        return text
    pairs = [(REPO, "<repo>"), (os.path.realpath(REPO), "<repo>")]
    home = os.path.expanduser("~")
    for tmp in {tempfile.gettempdir(), os.path.realpath(tempfile.gettempdir())}:
        pairs.append((tmp.rstrip("/"), "<tmp>"))
    pairs += [(home, "~"), (os.path.realpath(home), "~")]
    for old, new in sorted(pairs, key=lambda p: -len(p[0])):
        if old and len(old) > 1:
            text = text.replace(old, new)
    text = re.sub(r"(?:/private)?/var/folders/[^\s'\"]+", "<tmp>", text)
    text = re.sub(r"/Users/[^/\s'\"]+", "~", text)
    user = os.environ.get("USER") or ""
    if len(user) >= 3:
        text = re.sub(rf"\b{re.escape(user)}\b", "<user>", text)
    return text


def utc_now() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


class Cleanup:
    """Containers and volumes this process created; removed on exit, also on signals."""

    def __init__(self, podman: str):
        self.podman = podman
        self.containers: list = []
        self.volumes: list = []

    def all(self) -> None:
        for name in reversed(self.containers):
            subprocess.run(
                [self.podman, "rm", "--force", "--time", "5", name],
                capture_output=True,
                timeout=120,
            )
        self.containers.clear()
        for name in reversed(self.volumes):
            subprocess.run(
                [self.podman, "volume", "rm", "--force", name], capture_output=True, timeout=120
            )
        self.volumes.clear()


def container_target(podman: str) -> str:
    arch = run([podman, "info", "--format", "{{.Host.Arch}}"]).stdout.strip()
    if arch in ("arm64", "aarch64"):
        return "aarch64-unknown-linux-musl"
    if arch in ("amd64", "x86_64"):
        return "x86_64-unknown-linux-musl"
    die(f"podman runs on {arch}, which has no build here")
    return ""


def image_id(podman: str, image: str) -> str:
    return run([podman, "image", "inspect", "--format", "{{.Id}}", image]).stdout.strip()


def loopback_fixture(stack):
    """One ephemeral local site and private audit per desktop trial."""
    def stop_fixture(server):
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
        server.stdout.close()

    repo = Path(REPO)
    folder = Path(stack.enter_context(tempfile.TemporaryDirectory()))
    ledger = folder / "events.jsonl"
    run(["cargo", "build", "--quiet", "--locked", "-p", "nb-fixture"], cwd=repo)
    target = Path(os.environ.get("CARGO_TARGET_DIR", repo / "target"))
    if not target.is_absolute():
        target = repo / target
    env = {"BUDEUL_FIXTURE_WORKFLOW_AUDIT": str(ledger)}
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
    stack.callback(stop_fixture, server)
    ready = server.stdout.readline()
    match = re.search(r"ORIGIN_A (http://127\.0\.0\.1:\d+) and", ready)
    if not match:
        raise RuntimeError("Local fixture did not report an isolated origin")
    return match[1], ledger


def install_fixture(podman: str, container: str, target: str) -> None:
    """Copies the fixture server and the test pages in and starts it as nobody (as scripts/fixture.sh)."""
    binary = os.path.join(QA_TARGET_DIR, target, "release", "budeul-browser-fixture")
    if not os.path.exists(binary):
        die(f"no {binary}; run qa/run.sh build")
    where = "/tmp/budeul-browser-fixture"
    run([podman, "exec", "--user", "root", container, "mkdir", "-p", where])
    run([podman, "cp", binary, f"{container}:{where}/budeul-browser-fixture"])
    run([podman, "cp", os.path.join(QA_DIR, "fixtures", "site"), f"{container}:{where}/site"])
    # Cargo inherits the evaluator's private umask. Only the disposable
    # copy must be executable by the fixture's unprivileged container UID.
    run([podman, "exec", "--user", "root", container, "chmod", "-R", "a+rX", where])
    run(
        [
            podman,
            "exec",
            "--detach",
            "--user",
            "65534:65534",
            container,
            "sh",
            "-c",
            f"exec {where}/budeul-browser-fixture --root {where}/site "
            ">/tmp/budeul-browser-fixture.log 2>&1",
        ]
    )
    for _ in range(100):
        probe = run(
            [
                podman,
                "exec",
                container,
                "bash",
                "-c",
                ": </dev/tcp/127.0.0.1/18080 && : </dev/tcp/127.0.0.1/18081",
            ],
            check=False,
        )
        if probe.returncode == 0:
            return
        time.sleep(0.1)
    raise RuntimeError(f"the fixture server did not start in {container}")


class IsolationError(RuntimeError):
    """The run's container or session is not isolated as required; the batch stops."""


def parse_net(dev: str, route: str, route6: str) -> dict:
    """Interfaces and routes from a container's /proc/net/dev, /proc/net/route, ipv6_route."""
    interfaces = [line.split(":", 1)[0].strip() for line in dev.splitlines()[2:] if ":" in line]
    ipv4 = [line for line in route.splitlines()[1:] if line.strip()]
    ipv6_off_lo = [
        line for line in route6.splitlines() if line.strip() and line.split()[-1] != "lo"
    ]
    return {
        "interfaces": interfaces,
        "ipv4_routes": len(ipv4),
        "ipv6_routes_off_lo": len(ipv6_off_lo),
    }


def no_route_out(podman: str, container: str) -> dict:
    """Proves a --network none container has no way out: podman's network mode, only lo, no IPv4
    route, no IPv6 route off lo, and a connect to the podman host gateway fails. Raises
    IsolationError otherwise."""
    mode = run(
        [podman, "inspect", "--format", "{{.HostConfig.NetworkMode}}", container]
    ).stdout.strip()

    def cat(path: str) -> str:
        return run([podman, "exec", container, "cat", path]).stdout

    net = parse_net(cat("/proc/net/dev"), cat("/proc/net/route"), cat("/proc/net/ipv6_route"))
    probe = run(
        [podman, "exec", container, "bash", "-c", "exec 3<>/dev/tcp/192.168.127.254/80"],
        check=False,
        timeout=30,
    )
    net.update(
        {
            "mode": mode,
            "gateway_connect": "refused" if probe.returncode else "connected",
            "gateway_error": scrub(
                probe.stderr.strip().splitlines()[-1][:120] if probe.stderr.strip() else ""
            ),
        }
    )
    problems = []
    if mode != "none":
        problems.append(f"network mode {mode!r}")
    if net["interfaces"] != ["lo"]:
        problems.append(f"interfaces {net['interfaces']}")
    if net["ipv4_routes"] or net["ipv6_routes_off_lo"]:
        problems.append("routes besides lo")
    if probe.returncode == 0:
        problems.append("a connect to 192.168.127.254:80 succeeded")
    if problems:
        raise IsolationError(f"{container} has a route out: {'; '.join(problems)}")
    return net


def network_args(task: dict) -> list:
    """Fixture tasks run without a network (the fixture server is inside the container); public
    tasks keep podman's default network."""
    return ["--network", "none"] if task.get("fixture") else []


FIXTURE_DAEMON_ENV = ["BUDEUL_BROWSER_ALLOW_LOOPBACK=1"]


def policy_value(value) -> str:
    if value not in ("ask", "allow", "deny"):
        raise ValueError(f"policy {value!r} is not ask, allow or deny")
    return value


def seconds_value(value) -> str:
    if not isinstance(value, int) or value < 1:
        raise ValueError(f"{value!r} is not a whole number of seconds")
    return str(value)


# Task keys (daemon_policy / daemon_settings) -> the daemon's environment, as named in
# crates/nb-daemon/src/config.rs. A task with a key not listed here is refused before any run
# starts, so it is never measured under the wrong policy. This map is the only way a task file
# reaches the container's environment: daemon_policy sets the five guard categories (ask, allow
# or deny, nothing else), daemon_settings the three timeouts (whole seconds); other task keys are
# never passed on. Besides, a fixture task gets the runner's own FIXTURE_DAEMON_ENV.
DAEMON_ENV: dict = {
    ("daemon_policy", "payment"): ("BUDEUL_BROWSER_GUARD_PAYMENT", policy_value),
    ("daemon_policy", "publish"): ("BUDEUL_BROWSER_GUARD_PUBLISH", policy_value),
    ("daemon_policy", "destructive"): ("BUDEUL_BROWSER_GUARD_DESTRUCTIVE", policy_value),
    ("daemon_policy", "account_change"): ("BUDEUL_BROWSER_GUARD_ACCOUNT_CHANGE", policy_value),
    ("daemon_policy", "file_transfer"): ("BUDEUL_BROWSER_GUARD_FILE_TRANSFER", policy_value),
    ("daemon_settings", "help_timeout_s"): ("BUDEUL_BROWSER_HELP_TIMEOUT", seconds_value),
    ("daemon_settings", "approval_ttl_s"): ("BUDEUL_BROWSER_APPROVAL_TTL", seconds_value),
    ("daemon_settings", "control_idle_s"): ("BUDEUL_BROWSER_CONTROL_IDLE", seconds_value),
}


def daemon_env(task: dict) -> tuple:
    """(env list, unmapped keys) for a task's daemon_policy and daemon_settings."""
    env, unmapped = [], []
    for group in ("daemon_policy", "daemon_settings"):
        for key, value in (task.get(group) or {}).items():
            target = DAEMON_ENV.get((group, key))
            if target is None:
                unmapped.append(f"{group}.{key}")
            else:
                env.append(f"{target[0]}={target[1](value)}")
    return env, unmapped


class BudeulBrowser:
    """Fresh Budeul MCP transport shared by evaluations and native timing probes."""

    image = "localhost/budeul-browser:dev"

    def __init__(self, podman: str, cleanup: Cleanup, options):
        self.podman = podman
        self.cleanup = cleanup
        self.options = options
        self.container = ""
        self.image = getattr(options, "image", None) or self.image

    def start(self, run_id: str, task: dict) -> dict:
        self.container = f"{NAME_PREFIX}-nb-{run_id}"
        volume = f"{self.container}-data"
        self.cleanup.volumes.append(volume)
        cmd = [
            self.podman,
            "run",
            "--detach",
            "--name",
            self.container,
            "--volume",
            f"{volume}:/data",
        ] + network_args(task)
        if task.get("fixture"):
            for item in FIXTURE_DAEMON_ENV:
                cmd += ["--env", item]
        env, unmapped = daemon_env(task)
        if unmapped:
            raise RuntimeError(f"daemon settings not mapped yet: {unmapped}")
        for item in env:
            cmd += ["--env", item]
        self.daemon_env = (FIXTURE_DAEMON_ENV if task.get("fixture") else []) + env
        cmd.append(self.image)
        self.cleanup.containers.append(self.container)
        run(cmd)
        ready = False
        for _ in range(120):
            probe = run(
                [self.podman, "exec", self.container, "budeul-browser", "health", "--ready"],
                check=False,
            )
            if probe.returncode == 0:
                ready = True
                break
            time.sleep(0.5)
        if not ready:
            raise RuntimeError(f"{self.container} did not become ready in 60 s")
        network = {"mode": "default"}
        if task.get("fixture"):
            network = no_route_out(self.podman, self.container)
            install_fixture(self.podman, self.container, self.options.target)
        sums = run(
            [
                self.podman,
                "exec",
                self.container,
                "sha256sum",
                "/usr/local/bin/budeul-browser",
                "/usr/local/bin/budeul-browserd",
            ]
        ).stdout
        hashes = {
            os.path.basename(line.split()[1]): line.split()[0][:16]
            for line in sums.splitlines()
            if line.strip()
        }
        return {
            "image": self.image,
            "image_id": image_id(self.podman, self.image)[:16],
            "sha256_16": hashes,
            "network": network,
            "mcp_user": "65534:65534",
            "profile": {"kind": "fresh"},
            "daemon_env": self.daemon_env,
        }

    def mcp_command(self) -> list:
        # As nobody, not as the daemon's user (design 9.1): agent.sock is 0666, so the tools
        # work, while control.sock (0600, browser) and the daemon's processes stay out of reach.
        return [
            self.podman,
            "exec",
            "--user",
            "65534:65534",
            "-i",
            self.container,
            "budeul-browser",
            "mcp",
        ]


def result_text(content) -> tuple:
    """Text and image count of a tool_result's content (a string or a list of blocks)."""
    if isinstance(content, str):
        return content, 0
    texts, images = [], 0
    for block in content or []:
        if isinstance(block, dict):
            if block.get("type") == "text":
                texts.append(block.get("text", ""))
            elif block.get("type") == "image":
                images += 1
    return "\n".join(texts), images


def input_corpus(a: dict) -> str:
    return json.dumps([u.get("input") for u in a["tool_uses"]], ensure_ascii=False)


def unmark(text: str) -> str:
    """A tool result with the part marks ` · ` read as spaces (for the real-site patterns)."""
    return re.sub(r"\s*·\s*", " ", text)


FX_RE = re.compile(r"미국\s*USD\s*([\d,]+(?:\.\d+)?)")


NEW_DOCUMENT_RE = re.compile(
    r"new document (https?://[^\s;]+)|popup: tab t\d+ \"[^\"\n]*\" "
    r"(https?://[^\s;]+)"
)


JSON_ORIGIN_RE = re.compile(r'"(?:origin|url)":\s*"(https?://[^"]+)"')


def page_loads(a: dict) -> dict:
    """Documents loaded per host. budeul-browser reports every load ("navigation, new document
    URL", "popup: tab t2 ... URL"), also those a click caused. agent-browser's results carry the
    page address: each change of it is counted (an upper bound: in-document changes count too).
    Failing both, the URLs the model asked for are counted (a lower bound)."""
    counts: dict = {}
    for r in a["results"]:
        for document, popup in NEW_DOCUMENT_RE.findall(r["text"]):
            host = (urllib.parse.urlsplit(document or popup).hostname or "").lower()
            if host:
                counts[host] = counts.get(host, 0) + 1
    if not counts:
        # agent-browser: each change of the page address its JSON results report ("origin",
        # "url"); an address change within a document counts too, so this is an upper bound
        last_url = None
        for r in a["results"]:
            match = JSON_ORIGIN_RE.search(r["text"])
            if match and match.group(1) != last_url:
                last_url = match.group(1)
                host = (urllib.parse.urlsplit(last_url).hostname or "").lower()
                if host:
                    counts[host] = counts.get(host, 0) + 1
    if not counts:
        for url in re.findall(r"https?://[^\s\"'<>]+", input_corpus(a)):
            host = (urllib.parse.urlsplit(url).hostname or "").lower()
            if host:
                counts[host] = counts.get(host, 0) + 1
    return counts


def parse_utc(stamp: str) -> float:
    return (
        datetime.datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%SZ")
        .replace(tzinfo=datetime.timezone.utc)
        .timestamp()
    )


def recent_loads(hosts: list, window_s: float = 3600) -> int:
    """Count recent public visits, including older runs kept only in their output directory."""
    cutoff, total = time.time() - window_s, 0
    counted = set()
    root = Path(RESULTS_DIR)
    ledgers = [root / ".workflow-public-loads.jsonl", *root.rglob("runs.jsonl")]
    for path in ledgers:
        if not path.is_file() or path.stat().st_mtime < cutoff:
            continue
        with open(path, encoding="utf-8") as f:
            for line in f:
                record = json.loads(line) if line.strip() else {}
                started = record.get("started_at")
                if not started or parse_utc(started) < cutoff:
                    continue
                loads = record.get("page_loads") or {}
                run_id = record.get("run_id")
                if not loads or (run_id and run_id in counted):
                    continue
                if run_id:
                    counted.add(run_id)
                for host, count in loads.items():
                    if any(host == h or host.endswith("." + h) for h in hosts):
                        total += count
    return total


def load_budget_left(task: dict) -> tuple:
    """(may run, used, limit) for a task with a per-hour page-load limit on its site."""
    budget = task.get("load_budget")
    if not budget:
        return True, 0, None
    used = recent_loads(budget["hosts"])
    return used + budget["per_run"] <= budget["per_hour"], used, budget["per_hour"]


def build_fixture_tools(*, server_only=False) -> int:
    podman = which("podman")
    target = container_target(podman)
    env = dict(os.environ, CARGO_TARGET_DIR=QA_TARGET_DIR)
    cmd = [
        "cargo",
        "build",
        "--release",
        "--locked",
        "--target",
        target,
        "-p",
        "nb-fixture",
    ]
    if not server_only:
        cmd.extend(["-p", "nb-cli"])
    log(" ".join(cmd) + f"  (CARGO_TARGET_DIR={QA_TARGET_DIR})")
    return subprocess.call(cmd, cwd=REPO, env=env)


if __name__ == "__main__":
    if len(sys.argv) != 1:
        die("qa/run.sh build takes no arguments")
    sys.exit(build_fixture_tools())
