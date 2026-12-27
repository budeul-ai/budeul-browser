"""Run only in the disposable container created by run.sh."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import errno
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile

from desktop_mcp import check_listener, connect_mcp, listener_closed, owner_mcp, private_token
from installed import wait
from smoke import Fixture
from workspace_isolation import button, check_diagnostics, start_diagnostics

ROOT = Path("/run/budeul-browser")
CLI = ["budeul-browser", "--run-dir", str(ROOT)]
HOST = "127.0.0.1"
ORIGIN = f"http://{HOST}:18080"
DEFAULT, ALPHA, BETA = 7310, 17311, 17312
THREAD = "room/with spaces/대화"
NAME = "같은 표시 이름"


def cli(*args, workspace=None, denied=False):
    target = [] if workspace is None else ["--workspace", workspace]
    proc = subprocess.run([*CLI, *target, *args], capture_output=True, text=True, timeout=40)
    if denied:
        assert proc.returncode in (1, 2, 3), f"unexpected success: {args[0]}"
    elif proc.returncode:
        reason = (proc.stderr or proc.stdout)[:300]
        raise RuntimeError(f"{args[0]} on {workspace} failed: {reason}")
    return proc.stdout


def manage(*args):
    return json.loads(cli("--json", "workspace", *args))


def state(workspace=None):
    return json.loads(cli("--json", "state", workspace=workspace))


def catalog():
    rows = manage("list")
    result = {row["workspace"]: row for row in rows}
    assert len(result) == len(rows) and all(row["profile"] == "default" for row in rows)
    return result


def single_browser():
    """Count browser processes, not renderers. Require the same pair through close/reopen."""
    pids = {"budeul-browserd": [], "chromium": []}
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            comm = (proc / "comm").read_text().strip()
            if comm not in pids:
                continue
            # Zygotes can rewrite argv into one space-separated process title.
            args = (proc / "cmdline").read_bytes().replace(b"\0", b" ").split()
        except (FileNotFoundError, ProcessLookupError):
            continue
        if not args or any(arg.startswith(b"--type=") for arg in args):
            continue
        if comm == "chromium":
            assert b"--remote-debugging-pipe" in args and b"--no-sandbox" not in args
        pids[comm].append(int(proc.name))
    assert all(len(group) == 1 for group in pids.values()), pids
    return pids


def status(port, method, path, token, expected):
    with closing(HTTPConnection(HOST, port, timeout=10)) as conn:
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        conn.request(method, path, b"{}" if method == "POST" else None, headers)
        response = conn.getresponse()
        assert response.status in expected, (port, method, path, response.status)
        assert token.encode() not in response.read()


def routes():
    control = Path(os.environ["BUDEUL_BROWSER_CONTROL_TOKEN_FILE"]).read_text().strip()
    status(DEFAULT, "GET", "/v1/state", control, (200,))
    for path, method in (("/live/", "GET"), ("/v1/live", "GET"), ("/v1/live/state", "GET"),
                         ("/v1/live-tokens", "POST"),
                         ("/v1/dev/cdp", "POST"), ("/v1/workspaces", "GET"),
                         ("/v1/workspaces/delete", "POST")):
        status(DEFAULT, method, path, control, (403, 404))
    print("PASS no shared live view, live tokens, raw CDP or public manager")


def ensure():
    return manage("ensure", "--thread-id", THREAD, "--name", NAME)["workspace"]


def register():
    assert set(catalog()) == {"default"}
    manage("create", "alpha", "--thread-id", "thread-a", "--name", NAME)
    with ThreadPoolExecutor(max_workers=4) as pool:
        registrations = [pool.submit(ensure) for _ in range(4)]
        ids = {future.result() for future in registrations}
    assert len(ids) == 1
    beta = ids.pop()
    retry = manage("ensure", "--thread-id", THREAD, "--name", "다른 제목")
    assert retry["workspace"] == beta and retry["name"] == NAME
    cli("workspace", "create", "duplicate", "--thread-id", THREAD, denied=True)
    cli("workspace", "open", "missing", denied=True)
    cli("workspace", "close", "default", denied=True)
    rows = catalog()
    assert set(rows) == {"default", "alpha", beta} and rows["default"]["open"]
    assert rows[beta]["thread_id"] == THREAD and rows[beta]["name"] == rows["alpha"]["name"]
    assert not rows[beta]["open"] and not rows["alpha"]["open"]
    for missing in (beta, "missing", "../alpha"):
        cli("snapshot", workspace=missing, denied=True)
    print("PASS concurrent ensure, names, duplicate rejection and closed-target isolation")
    return beta


def shared(workspace, port, file, *, denied=False):
    cli("workspace", "open", workspace, "--mcp-port", str(port), "--mcp-token-file", str(file), denied=denied)


def open_pair(beta, root):
    token_a, file_a = private_token(root, "key-a")
    token_b, file_b = private_token(root, "key-b")
    for path in (file_a, file_b):
        assert path.stat().st_uid == 1000 and path.stat().st_mode & 0o777 == 0o600
    shared("alpha", ALPHA, file_a)
    shared(beta, BETA, file_a, denied=True)
    assert not catalog()[beta]["open"] and listener_closed(BETA)
    shared(beta, BETA, file_b)
    rows = catalog()
    default_key = Path(os.environ["BUDEUL_BROWSER_AGENT_TOKEN_FILE"]).read_text().strip()
    for workspace, port, key in (("alpha", ALPHA, token_a), (beta, BETA, token_b)):
        assert rows[workspace]["open"] and rows[workspace]["mcp_port"] == port
        check_listener(None, port)
        status(DEFAULT, "POST", "/mcp", key, (401,))
        status(port, "POST", "/mcp", default_key, (401,))
        status(port, "GET", "/v1/workspaces", key, (404,))
        status(port, "POST", "/v1/dev/cdp", key, (404,))
        status(port, "POST", "/v1/live-tokens", key, (404,))
        path = ROOT / "ws" / workspace
        assert path.stat().st_mode & 0o777 == 0o700
        for name in ("control.sock", "agent.sock"):
            assert (path / name).is_socket() and (path / name).stat().st_mode & 0o777 == 0o600
    a = connect_mcp(ALPHA, token_a, ORIGIN, other_token=token_b)
    b = connect_mcp(BETA, token_b, ORIGIN, other_token=token_a)
    assert "invalid_argument" in a("snapshot", {"workspace": beta}, denied=True)
    print("PASS MCP handshake, five tools, separate tokens, owner-only sockets and MCP-only ports")
    return a, b


def concurrent_clicks(beta, a, b):
    cli("act", "goto", ORIGIN + "/thread/home")
    cli("act", "goto", ORIGIN + "/thread/alpha", workspace="alpha")
    cli("act", "goto", ORIGIN + "/thread/beta", workspace=beta)
    assert "shared_thread=alpha" in b("snapshot", {})
    assert "Thread home" in cli("snapshot", workspace="default")

    start_diagnostics(ORIGIN, a, b)

    # The fixture replies only after BOTH tabs have sent a trusted click.
    # Identical call ids must not coalesce across two journals.
    def join(workspace, name, tool):
        ref = button(tool("find", {"role": "button", "text": "Join"}), "Join")
        expected = f"Joined {name}"
        output = cli("act", "--call-id", "joined", "--until-text", expected, "click", ref, workspace=workspace)
        assert expected in output and expected in tool("extract", {"what": "text"})

    with ThreadPoolExecutor(max_workers=2) as pool:
        first = pool.submit(join, "alpha", "alpha", a)
        second = pool.submit(join, beta, "beta", b)
        first.result()
        second.result()
    print("PASS shared cookie and concurrent, mutually dependent clicks in separate tabs")


def handoff(beta, a, b):
    stale = button(a("snapshot", {}), "Advance")
    other = button(b("snapshot", {}), "Advance")
    with ThreadPoolExecutor(max_workers=1) as pool:
        help_call = pool.submit(a, "request_help", {"reason": "other", "message": "Review only alpha"})
        wait(lambda: state("alpha")["control"] == "help_requested", "alpha help", seconds=10)
        cli("control", "take", workspace="alpha")
        try:
            assert "human_in_control" in a("snapshot", {}, denied=True)
            assert state(beta)["control"] == state()["control"] == "agent"
            b("act", {"steps": [{"do": "click", "ref": other}], "until": {"text": "Advanced beta"}})
            assert not help_call.done() and "Advanced beta" in cli("snapshot", workspace=beta)
        finally:
            cli("control", "release", workspace="alpha")
        assert "handed" in help_call.result()
    assert "stale_ref" in a("act", {"steps": [{"do": "click", "ref": stale}]}, denied=True)
    assert "Joined alpha" in a("snapshot", {})
    print("PASS requesting help or taking alpha does not block beta; handback invalidates old refs")


def browser_events(beta, a, b, root):
    for workspace, name, tool in (("alpha", "alpha", a), (beta, "beta", b)):
        ref = re.search(rf'link "Save {name}" \[ref=(e\d+)\]', tool("snapshot", {}))
        assert ref, f"missing download link for {name}"
        # The normal file-transfer policy is enabled. Exercise it on a fixed
        # synthetic loopback fixture, including the sibling's approval queue.
        refusal = tool("act", {"steps": [{"do": "click", "ref": ref[1]}]}, denied=True)
        assert "approval_required" in refusal and "file_transfer" in refusal
        waiting, = json.loads(cli("--json", "approvals", workspace=workspace))["approvals"]
        facts = waiting["facts"]
        assert facts["category"] == "file_transfer" and facts["url"] == ORIGIN + "/thread/" + name
        other = beta if workspace == "alpha" else "alpha"
        assert not json.loads(cli("--json", "approvals", workspace=other))["approvals"]
        approval = root / f"{name}.approval"
        cli("approve", facts["approval_id"], "--by", "fixture", "--out", str(approval), workspace=workspace)
        cli("act", "--approval-file", str(approval), "click", ref[1], workspace=workspace)
    for workspace, name in (("alpha", "alpha"), (beta, "beta")):
        directory = Path("/data/workspaces") / workspace / "downloads"
        file = directory / f"{name}.txt"
        wait(file.exists, f"{name} download", seconds=12)
        assert file.read_text() == name and list(directory.iterdir()) == [file]
    assert not list(Path("/data/downloads").iterdir())

    parent = cli("act", "goto", ORIGIN + "/parent", workspace="alpha")
    cli("act", "click", button(parent, "Open child"), workspace="alpha")

    def opened_child():
        tabs = state("alpha")["tabs"]
        if len(tabs) == 2:
            return next((t for t in tabs if t["url"] == ORIGIN + "/child"), None)

    child = wait(opened_child, "alpha popup", seconds=10)
    assert "Child" in a("snapshot", {"tab": child["id"]})
    assert len(state(beta)["tabs"]) == len(state()["tabs"]) == 1
    assert "Advanced beta" in b("snapshot", {})
    print("PASS approval queues, popup and downloads remain in the originating workspace")


def deletion(beta, peer):
    cli("workspace", "delete", "default", "--yes", denied=True)
    cli("workspace", "delete", beta, "--yes", denied=True)
    cli("profile", "delete", "default", "--yes", denied=True)
    manage("create", "temporary")
    before = manage("delete-closed")
    assert before["count"] == 1 and not before["deleted"]
    manage("open", "temporary")
    cli("workspace", "delete-closed", "--confirm", before["confirm"], denied=True)
    cli("act", "goto", ORIGIN + "/cookie", workspace="temporary")
    run = ROOT / "ws" / "temporary"
    assert run.is_dir()
    manage("close", "temporary")
    manage("create", "unused")
    with owner_mcp(CLI) as owner:
        owner("profile_delete", denied=True)
        owner("workspace_delete", workspace=beta, denied=True)
        one = owner("workspace_delete", workspace="temporary")
        assert owner("workspace_delete", workspace="temporary", confirm=one["confirm"])["deleted"]
        assert not run.exists()
        plan = owner("workspace_delete_closed")
        assert [w["workspace"] for w in plan["workspaces"]] == ["unused"]
        assert manage("delete-closed", "--confirm", plan["confirm"])["deleted"]
        assert owner("workspace_delete_closed")["count"] == 0
    assert set(catalog()) == {"default", "alpha", beta}
    assert "Advanced beta" in peer("snapshot", {})
    assert "shared_thread=alpha" in cli("act", "goto", ORIGIN + "/cookie")
    cli("act", "goto", ORIGIN + "/thread/home")
    print("PASS owner-only removal with live siblings, stale preview rejection and shared login")


def exercise():
    routes()
    manager = ROOT / "manager.sock"
    assert manager.is_socket() and manager.stat().st_mode & 0o777 == 0o600
    pids = single_browser()
    print("Process IDs", pids)
    beta = register()
    with tempfile.TemporaryDirectory(prefix="workspace-tokens-") as tmp:
        a, b = open_pair(beta, Path(tmp))
        assert single_browser() == pids
        concurrent_clicks(beta, a, b)
        check_diagnostics(a, b)
        handoff(beta, a, b)
        assert "wrong_state" in a("extract", {"what": "requests"}, denied=True)
        browser_events(beta, a, b, Path(tmp))
        deletion(beta, b)
        cli("workspace", "close", "alpha")
        wait(lambda: listener_closed(ALPHA), "alpha port shutdown", seconds=10)
        cli("snapshot", workspace="alpha", denied=True)
        assert "Advanced beta" in b("snapshot", {}) and "Thread home" in cli("snapshot")
        cli("workspace", "open", "alpha")
        assert len(state("alpha")["tabs"]) == 1 and "about:blank" in cli("snapshot", workspace="alpha")
        assert listener_closed(ALPHA) and not catalog()["alpha"].get("mcp_port")
        assert "Advanced beta" in b("snapshot", {}) and single_browser() == pids
        print("PASS independent close and clean reopen with the same daemon and Chromium")


def recovery():
    rows = catalog()
    assert len(rows) == 3 and rows["default"]["open"]
    beta = next(key for key, row in rows.items() if row.get("thread_id") == THREAD)
    assert beta == ensure() and not rows[beta]["open"] and not rows["alpha"]["open"]
    assert listener_closed(ALPHA) and listener_closed(BETA)
    assert len(state()["tabs"]) == 1 and "about:blank" in cli("snapshot")
    cli("workspace", "open", beta)
    assert len(state(beta)["tabs"]) == 1 and "about:blank" in cli("snapshot", workspace=beta)
    assert "shared_thread=alpha" in cli("act", "goto", ORIGIN + "/cookie", workspace=beta)
    assert listener_closed(BETA)
    print("PASS restart preserves catalog and login, discards old pages and requires MCP opt-in")


def permissions():
    assert os.getuid() == 65534
    for path in ("manager.sock", "control.sock", "agent.sock", "ws/alpha/agent.sock"):
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
            assert client.connect_ex(str(ROOT / path)) == errno.EACCES, path
    cli("workspace", "list", denied=True)
    cli("workspace", "delete-closed", "--yes", denied=True)
    cli("mcp", "--management", denied=True)
    cli("snapshot", denied=True)
    cli("snapshot", workspace="alpha", denied=True)
    cli("state", denied=True)
    print("PASS unprivileged process cannot use manager, control or private named sockets")


def ready():
    with socket.socket() as probe:
        probe.settimeout(1)
        if probe.connect_ex((HOST, 18080)) != 0:
            return False
    return subprocess.run([*CLI, "health", "--ready"], capture_output=True, timeout=5).returncode == 0


if __name__ == "__main__":
    mode, = sys.argv[1:]
    if mode == "fixture":
        assert os.getuid() == 65534
        ThreadingHTTPServer((HOST, 18080), Fixture).serve_forever()
    elif mode == "permissions":
        permissions()
    else:
        assert os.getuid() == 1000
        wait(ready, "the server and local test fixture")
        {"exercise": exercise, "recovery": recovery}[mode]()
