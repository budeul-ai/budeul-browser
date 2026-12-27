"""Exercise independent conversations in one profile and across profile daemons."""
from concurrent.futures import ThreadPoolExecutor
from html import escape
import json
import re
import subprocess
import threading
import time
from urllib.request import urlopen

from desktop_mcp import (check_listener, connect_mcp, free_port, listener_closed, mcp_snapshot,
                         open_shared, owner_mcp, private_token)
from installed import wait


class Rendezvous:
    """Neither HTTP response can finish until both distinct pages have clicked."""

    def __init__(self, names=("alpha", "beta")):
        self.names = names
        self.arrived = set()
        self.lock = threading.Lock()
        self.barrier = threading.Barrier(2, timeout=8)

    def join(self, name):
        with self.lock:
            if name not in self.names or name in self.arrived:
                return "duplicate"
            self.arrived.add(name)
        try:
            self.barrier.wait()
        except threading.BrokenBarrierError:
            return "timeout"
        return "ready"


PAGES = ("home", "work", "peer", "alpha", "beta")


def thread_page(name, cookie):
    assert name in PAGES
    link = (f'<a style="position:fixed;inset:25% 5%" href="/file/{name}" download>Save {name}</a>'
            if name in ("alpha", "beta") else "")
    return f"""<title>Thread {name}</title><h1>Thread {name}</h1><p>{escape(cookie)}</p>
    <button id="join">Join</button><button id="advance">Advance</button>
    <button id="count">Count</button><span id="result"></span>{link}
    <script>
    const show = text => document.title = document.querySelector("h1").textContent = text;
    document.querySelector("#join").onclick = async event => {{
        if (!event.isTrusted) return;
        console.warn("Joining {name}");
        const result = await fetch("/join/{name}");
        show((await result.text()) === "ready" ? "Joined {name}" : "Failed {name}");
    }};
    document.querySelector("#advance").onclick = event => {{
        if (event.isTrusted) show("Advanced {name}");
    }};
    let count = 0;
    document.querySelector("#count").onclick = event => {{
        if (event.isTrusted) document.querySelector("#result").textContent = "Count {name} " + (++count);
    }};
    </script>"""


def button(snapshot, label):
    match = re.search(rf'button "{label}" \[ref=(e\d+)\]', snapshot)
    assert match, snapshot
    return match[1]


class Target:
    """Keep all three clients bound to the same explicit (profile, workspace)."""

    def __init__(self, app, profile, workspace):
        self.app, self.profile, self.workspace = app, profile, workspace
        self.cli = app.binaries / "budeul-browser"
        self.args = [self.cli, "--profile", profile, "--workspace", workspace]
        self.live = app.workspace(profile, workspace)

    def call(self, *args, check=True):
        return self.app.run(*self.args, *args, check=check)

    def desktop(self, op):
        return self.app.desktop(op, self.profile, "--workspace", self.workspace)

    def stdio(self):
        return mcp_snapshot(self.cli, self.app.env, self.profile, self.workspace)

    def goto(self, url):
        self.call("act", "goto", url)
        return self.live.page(url)


def check_popup(app, origin, target=None):
    """Exercise both the legacy default command and a named background workspace."""
    if target is None:
        cli = app.binaries / "budeul-browser"
        key = "default"

        def call(*args):
            return app.run(cli, *args)
    else:
        key, call = target.live.name, target.call

    def tabs():
        return app.workspaces()[key]["tabs"]

    parent = call("act", "goto", origin + "/parent").stdout
    call("act", "click", button(parent, "Open child"))

    def replied():
        items = tabs()
        if len(items) == 2 and {t["title"] for t in items} == {"Child replied", "Child"}:
            return items

    items = wait(replied, f"{key} popup with its original opener")
    child = next(t for t in items if t["title"] == "Child")
    call("act", "tab", "close", child["id"])
    wait(lambda: len(tabs()) == 1, "child tab closed")
    assert next(t["title"] for t in tabs() if t["active"]) == "Child replied"
    print(f"Popup stayed in {key} and could reply to its opener", flush=True)


def create_conversations(app):
    cli = app.binaries / "budeul-browser"
    primary = app.workspace("work")

    def run_dirs():
        # Linux can reuse the inode of a removed temporary home. Its private
        # /tmp run tree may still have empty directories from a previous test.
        found = {}
        for name in ("alpha", "beta"):
            path = primary.run / "ws" / name
            if path.exists():
                assert path.is_dir() and not path.is_symlink() and not any(path.iterdir()), path
                found[name] = path.stat().st_ino
        return found

    before = run_dirs()

    def manage(*args, profile="work", check=True):
        return app.run(cli, "--profile", profile, "--json", "workspace", *args, check=check)

    # External identifiers and human names are metadata, never socket or directory names.
    fields = ["--name", "산책 일정", "--thread-id", "conversation/산책"]
    manage("create", "alpha", *fields)
    manage("create", "alpha", *fields, profile="default")
    app.desktop("create-workspace", "work", "beta", "--name", "독서 모임", "--thread-id", "conversation/books")
    assert manage("create", "duplicate", "--thread-id", "conversation/산책", check=False).returncode
    assert manage("create", "beta", check=False).returncode
    assert manage("open", "missing", check=False).returncode
    for invalid in ("missing", "../alpha", "alpha"):
        assert app.run(cli, "--profile", "work", "--workspace", invalid, "snapshot", check=False).returncode
    listing = json.loads(manage("list").stdout)
    assert len(listing) == 3 and all(row["profile"] == "work" for row in listing)
    by_id = {row["workspace"]: row for row in listing}
    assert set(by_id) == {"default", "alpha", "beta"}
    assert by_id["alpha"]["thread_id"] == "conversation/산책"
    assert by_id["alpha"]["name"] == "산책 일정"
    assert all(row["agent_instance_id"] == "instance/work" for row in listing)
    assert by_id["default"]["open"]
    assert run_dirs() == before, "registration allocated a workspace runtime"
    for name in ("alpha", "beta"):
        assert not by_id[name]["open"] and not by_id[name]["tabs"]
        assert not (primary.data / "workspaces" / name).exists()


def concurrent_cookie_delete(a, b, cookie):
    gate = threading.Barrier(2, timeout=10)

    def erase(call):
        gate.wait()
        error, text = call("act", {"steps": [{**cookie, "op": "delete"}],
                                    "observe": "none"}, denied=None)
        if error:
            assert "not_found" in text, text
        return error

    with ThreadPoolExecutor(max_workers=2) as pool:
        for _ in range(3):
            a("act", {"steps": [{**cookie, "op": "set", "value": "temporary"}],
                      "observe": "none"})
            assert sorted(pool.map(erase, (a, b))) == [False, True]
            assert cookie["name"] not in b("extract", {"what": "cookies"})
    print("PASS simultaneous cookie deletions report one success per cookie")


def start_diagnostics(origin, a, b, peer=None):
    # Use only synthetic preferences on the disposable fixture. Profile
    # cookies cross workspaces. Debugger buffers and workspace tokens do not.
    cookie = {"do": "cookie", "origin": origin, "name": "diagnostics_probe", "path": "/"}
    value = "qa-theme-contents"
    reply = a("act", {"steps": [{**cookie, "op": "set", "value": value, "http_only": True}]})
    assert value not in reply
    attributes = b("extract", {"what": "cookies"})
    assert cookie["name"] in attributes and value not in attributes and "httpOnly=true" in attributes
    if peer:
        assert cookie["name"] not in peer("extract", {"what": "cookies"})
    b("act", {"steps": [{**cookie, "op": "delete"}]})
    assert cookie["name"] not in a("extract", {"what": "cookies"})
    concurrent_cookie_delete(a, b, cookie)
    check_slow_reload(origin, a, b)
    start = {"steps": [{"do": "diagnostics", "op": "start"}], "observe": "none"}
    a("act", start)
    assert "wrong_state" in b("extract", {"what": "requests"}, denied=True)
    assert "navigation" in a("extract", {"what": "performance"})
    b("act", start)


def check_slow_reload(origin, a, b):
    """Use the document's own timing. Command time includes observation and IPC."""
    def response_end(call, simulated=False, previous=None):
        text = call("extract", {"what": "performance"})
        assert ("simulated 800ms" in text) == simulated, text
        value = float(re.search(r"\bresponse_end=([\d.]+)ms", text)[1])
        rows = [f"#1 slow {previous:.1f}ms"] if previous is not None else []
        kind = "slow" if simulated else "normal"
        rows.append(f"#{len(rows)+1} {kind} {value:.1f}ms")
        expected = "- diagnostic reloads · measured response_end · " + " · ".join(rows)
        assert expected in text.splitlines(), text
        return value

    slow = {"steps": [{"do": "diagnostics", "op": "reload_slow", "latency_ms": 800}]}
    plain = {"steps": [{"do": "diagnostics", "op": "reload_no_cache"}]}
    def signal(op):
        with urlopen(origin + "/reload/" + op, timeout=7) as reply:
            return reply.read()

    assert signal("arm") == b"armed"
    with ThreadPoolExecutor(max_workers=1) as pool:
        reply = pool.submit(a, "act", slow)
        # A racing parallel launch can send beta before the rule exists.
        # Start beta once the server has the delayed alpha navigation.
        assert signal("wait") == b"received" and not reply.done()
        b("act", plain)
        assert "800ms minimum" in reply.result()
    during, sibling = response_end(a, simulated=True), response_end(b)
    a("act", plain)
    after = response_end(a, previous=during)
    assert response_end(b) == sibling
    print(f"Slow reload response end in ms, target {during}, sibling {sibling}, restored {after}", flush=True)
    assert during >= 750 and max(sibling, after) < 750
    assert "wrong_state" in a("extract", {"what": "requests"}, denied=True)


def check_diagnostics(a, b):
    for tool, name, other in ((a, "alpha", "beta"), (b, "beta", "alpha")):
        requests = tool("extract", {"what": "requests"})
        messages = tool("extract", {"what": "console"})
        assert "/join/" + name in requests and "/join/" + other not in requests, requests
        assert "Joining " + name in messages and "Joining " + other not in messages, messages
    b("act", {"steps": [{"do": "diagnostics", "op": "stop"}]})
    assert "wrong_state" in b("extract", {"what": "console"}, denied=True)
    assert "/join/alpha" in a("extract", {"what": "requests"})
    print("PASS HTTP MCP shares cookie state only within a profile and isolates request and console recordings")


def join_profiles(fixture, origin, alpha, peer):
    """One client with two authorized HTTP MCP targets, both named alpha."""
    previous = fixture.rendezvous
    gate = fixture.rendezvous = Rendezvous(("alpha", "peer"))

    def click(target, name, action, expected):
        snapshot = target.http("snapshot", {})
        ref = button(snapshot, action)
        result = target.http("act", {"steps": [{"do": "click", "ref": ref}], "until": {"text": expected}})
        assert expected in result, (name, result)

    try:
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = [pool.submit(click, target, name, "Join", "Joined " + name)
                    for target, name in ((alpha, "alpha"), (peer, "peer"))]
            for job in jobs:
                job.result()
        assert gate.arrived == {"alpha", "peer"} and not gate.barrier.broken
        alpha.desktop("take")
        try:
            assert "human_in_control" in alpha.http("snapshot", {}, denied=True)
            click(peer, "peer", "Advance", "Advanced peer")
            assert alpha.live.read()["control"] == "human" and peer.live.read()["control"] == "agent"
        finally:
            alpha.desktop("release")
    finally:
        fixture.rendezvous = previous
    assert "Joined alpha" in alpha.http("snapshot", {})
    assert "Advanced peer" in peer.http("snapshot", {})
    alpha.goto(origin + "/thread/alpha")
    peer.goto(origin + "/thread/peer")
    print("Two profiles joined through separate MCP connections; default/alpha advanced during work/alpha takeover", flush=True)


def join_conversations(alpha, beta, rendezvous):
    refs = {t: button(t.call("snapshot").stdout, "Join") for t in (alpha, beta)}

    def join(target):
        # The same call ID must be independent in each workspace's journal.
        expected = f"Joined {target.workspace}"
        result = target.call("act", "--call-id", "simultaneous", "--until-text", expected, "click", refs[target])
        assert expected in result.stdout, result.stdout

    with ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(join, (alpha, beta)))
        # Keep both tabs in the background and exercise repeated input before
        # the first preview. A detached tab used to stall on every mouse move.
        def count(target):
            times = []
            for i in range(1, 4):
                ref = button(target.call("snapshot").stdout, "Count")
                expected = f"Count {target.workspace} {i}"
                began = time.monotonic()
                result = target.call("act", "--until-text", expected, "click", ref)
                times.append(round(1000 * (time.monotonic() - began)))
                assert expected in result.stdout, result.stdout
            return times
        durations = list(pool.map(count, (alpha, beta)))
        print("Consecutive background clicks in ms", durations, flush=True)
    assert rendezvous.arrived == {"alpha", "beta"} and not rendezvous.barrier.broken
    print("Two active pages in one daemon completed mutually dependent trusted clicks", flush=True)


def check_handoff(app, origin, alpha, beta):
    before = alpha.live.page(origin + "/thread/alpha")
    stale = button(alpha.call("snapshot").stdout, "Advance")
    other = button(beta.call("snapshot").stdout, "Advance")
    a_turn, b_turn = alpha.live.read()["turn"], beta.live.read()["turn"]
    message = "Review alpha only"
    with subprocess.Popen([*alpha.args, "request-help", "other", message], env=app.env,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as help_call:
        try:
            wait(lambda: alpha.live.read()["control"] == "help_requested", "alpha help request")
            assert alpha.call("control", "reclaim", check=False).returncode == 1
            assert alpha.live.read()["control"] == "help_requested"
            rows = app.workspaces()
            assert rows["work/alpha"]["help"] == message
            assert all(not row["help"] for key, row in rows.items() if key != "work/alpha")
            alpha.desktop("take")
            try:
                state = alpha.live.read()
                assert state["turn"] == a_turn + 1 and state["control"] == "human"
                assert beta.live.read()["turn"] == b_turn and beta.live.read()["control"] == "agent"
                assert "work/alpha" not in app.desktop("overview")
                assert alpha.stdio()["isError"] and "human_in_control" in alpha.http("snapshot", {}, denied=True)
                assert "Joined beta" in beta.http("snapshot", {})
                assert "Thread peer" in app.run(alpha.cli, "--workspace", "alpha", "snapshot").stdout

                # Hold a real modal in a second alpha tab. Its original document
                # survives, so the old ref must be invalidated by the takeover.
                created = alpha.live.send("new", before)["created_tab"]
                blank = alpha.live.page("about:blank", tab=created)
                alpha.live.send("navigate", blank, url=origin + "/editor")
                modal = alpha.live.page(origin + "/editor", tab=created, dialog=True)
                assert modal["dialog"]["kind"] == "confirm"
                beta.call("act", "--until-text", "Advanced beta", "click", other)
                assert "Advanced beta" in beta.http("snapshot", {})
                assert help_call.poll() is None
                alpha.live.send("dialog", modal, id=modal["dialog"]["id"], accept=True)
                editor = alpha.live.page(origin + "/editor", tab=created)
                alpha.live.send("focus", editor, target=before["id"])
                current = alpha.live.page(before["url"], tab=before["id"])
                assert current["document"] == before["document"]
                alpha.live.send("close", current, target=created)
                # Simulate the owner finishing in chat. No click on the app's
                # return button is necessary, even on a background workspace.
                result = alpha.call("--json", "control", "reclaim")
                assert json.loads(result.stdout) == {"control": "agent", "reclaimed": True}
                assert alpha.live.page(before["url"], tab=before["id"])["document"] == before["document"]
                again = alpha.call("--json", "control", "reclaim")
                assert json.loads(again.stdout) == {"control": "agent", "reclaimed": False}
            finally:
                if alpha.live.read()["control"] == "human":
                    alpha.desktop("release")
            reply, err = help_call.communicate(timeout=10)
            assert help_call.returncode == 0 and "handed" in reply, (reply, err)
        finally:
            if help_call.poll() is None:
                help_call.kill()
    rejected = alpha.call("act", "click", stale, check=False)
    assert rejected.returncode and "stale_ref" in rejected.stdout + rejected.stderr
    assert "Joined alpha" in alpha.http("snapshot", {})
    assert beta.live.read()["turn"] == b_turn
    print("CLI reclaim resumed the same tab once and left the sibling workspace untouched", flush=True)


def check_closing(app, origin, alpha, beta, peer, pid):
    cli = alpha.cli
    manager = app.workspace("work").run / "manager.sock"
    assert manager.is_socket() and manager.stat().st_mode & 0o777 == 0o600
    # An explicit default is one workspace. Bare profile-only tool calls must
    # now fail rather than implicitly selecting a running named workspace.
    app.desktop("quit", "work", "--workspace", "default")
    assert app.run(cli, "--profile", "work", "snapshot", check=False).returncode
    assert "Thread alpha" in alpha.call("snapshot").stdout
    assert beta.live.daemon_pid() == pid

    previous = alpha.live.page(origin + "/thread/alpha")
    app.run(cli, "--profile", "work", "workspace", "close", "alpha")
    wait(lambda: listener_closed(alpha.port), "closed alpha MCP listener", seconds=10)
    assert not alpha.desktop("state")["open"]
    assert not (alpha.live.run / "control.sock").exists()
    assert alpha.call("snapshot", check=False).returncode
    assert "Thread beta" in beta.http("snapshot", {}) and beta.live.daemon_pid() == pid
    assert "Thread peer" in peer.call("snapshot").stdout

    app.run(cli, "--profile", "work", "workspace", "open", "alpha")
    live = app.workspace("work", "alpha")
    current = live.page("about:blank")
    assert current["target"] != previous["target"] and live.daemon_pid() == pid
    assert live.read()["mcp_port"] is None and listener_closed(alpha.port)
    assert app.workspaces()["work/alpha"]["thread_id"] == "conversation/산책"
    alpha.desktop("take")
    try:
        live.send("new", previous, reject="wrong_state")
    finally:
        alpha.desktop("release")
    alpha.goto(origin + "/cookie")
    assert "shared_thread=alpha" in alpha.call("snapshot").stdout

    # Closing the last tab ends beta alone. A subsequent profile quit must
    # tear down the manager as well, without touching default/alpha.
    only = beta.live.page(origin + "/thread/beta")
    beta.desktop("take")
    beta.live.send("close", only, target=only["id"])
    # The close response acknowledges the tab, before the workspace has
    # drained. An HTTP state probe here can race the socket shutting down.
    wait(lambda: not (beta.live.run / "control.sock").exists() and listener_closed(beta.port),
         "last tab closing only beta", seconds=15)
    assert not beta.desktop("state")["open"]
    assert live.daemon_pid() == pid and "shared_thread=alpha" in alpha.call("snapshot").stdout
    app.desktop("quit", "work")
    wait(lambda: not manager.exists(), "workspace manager shutdown", seconds=10)
    assert not alpha.desktop("state")["open"] and "Thread peer" in peer.call("snapshot").stdout
    assert "Thread peer" in peer.http("snapshot", {})

    # A named workspace can also be the daemon's first and only workspace.
    app.run(cli, "--profile", "work", "workspace", "open", "beta")
    assert not app.desktop("state", "work")["open"] and not alpha.desktop("state")["open"]
    fresh = app.workspace("work", "beta")
    assert fresh.page("about:blank")["target"] != only["target"]
    assert fresh.read()["mcp_port"] is None
    app.run(cli, "--profile", "work", "workspace", "close", "beta")
    wait(lambda: not manager.exists(), "last workspace releasing its manager", seconds=10)
    app.desktop("open", "work")
    assert not alpha.desktop("state")["open"] and not beta.desktop("state")["open"]
    print("Workspace close, fresh reopen, last tab and whole-profile shutdown were independent", flush=True)


def check_deletion(app, origin, alpha, beta, peer, created_in_ui):
    """The work profile still has a live default. The other profile keeps an active MCP tab."""
    cli = alpha.cli
    work = [cli, "--profile", "work"]
    active = app.workspace("work")
    pid = active.daemon_pid()
    peer_pid = peer.live.daemon_pid()
    original = peer.live.page(origin + "/thread/peer")
    # Native X11 input also created and closed a real workspace in work.
    # Capture its ID from the creation step, not from the preview under test.
    extra = {created_in_ui} if created_in_ui else set()
    if created_in_ui:
        assert (active.data / "workspaces" / created_in_ui).is_dir()

    def command(*args):
        return json.loads(app.run(*work, "--json", *args).stdout)

    def cookie():
        app.run(*work, "act", "goto", origin + "/cookie")
        return app.run(*work, "snapshot").stdout

    def storage(target, path, expected):
        app.run(*target, "act", "goto", origin + "/" + path)
        assert "Site data " + expected in app.run(*target, "snapshot").stdout

    assert "identity=company" in cookie()
    storage(work, "remember", "retained")
    with owner_mcp(work, desktop=True, env=app.env) as owner:
        owner("profile_delete", denied=True)
        assert app.run(cli, "profile", "delete", "work", "--yes", check=False).returncode
        initial = owner("workspace_list")
        assert not any("tabs" in r or "thread_id" in r for r in initial["workspaces"])
        stale = owner("workspace_delete_closed")
        assert {r["workspace"] for r in stale["workspaces"]} == {"alpha", "beta"} | extra
        command("workspace", "open", "beta")
        storage(beta.args, "recall", "retained")
        owner("workspace_delete_closed", confirm=stale["confirm"], denied=True)
        owner("workspace_delete", workspace="beta", denied=True)
        assert alpha.live.data.is_dir()
        before = command("workspace", "delete", "alpha")
        deleted = owner("workspace_delete", workspace="alpha", confirm=before["confirm"])
        assert deleted["deleted"] and not alpha.live.data.exists() and not alpha.live.run.exists()
        assert beta.live.data.is_dir() and "Site data retained" in beta.call("snapshot").stdout
        assert active.daemon_pid() == pid and "shared_thread=alpha" in cookie()
        command("workspace", "close", "beta")
        command("workspace", "create", "never-opened")
        plan = owner("workspace_delete_closed")
        assert {r["workspace"] for r in plan["workspaces"]} == {"beta", "never-opened"} | extra
        assert owner("workspace_delete_closed", confirm=plan["confirm"])["deleted"]
        assert command("workspace", "delete-closed")["count"] == 0
        assert not beta.live.data.exists() and not beta.live.run.exists()
        if created_in_ui:
            assert not (active.data / "workspaces" / created_in_ui).exists()
            assert not (active.run / "ws" / created_in_ui).exists()
        assert active.daemon_pid() == pid and "identity=company" in cookie()
        storage(work, "recall", "retained")
    assert "Thread peer" in peer.http("snapshot", {})
    assert peer.live.daemon_pid() == peer_pid and peer.live.page(origin + "/thread/peer") == original
    print("PASS single and bulk removal kept sibling daemons, live tabs, MCP and profile login", flush=True)

    # Reusing a profile label in this same Electron process must never revive its session.
    temporary = [cli, "--profile", "erase"]
    app.desktop("create", "erase")
    app.desktop("open", "erase")
    app.run(*temporary, "act", "goto", origin + "/company")
    storage(temporary, "remember", "retained")
    app.run(*temporary, "act", "goto", origin + "/cookie")
    assert "identity=company" in app.run(*temporary, "snapshot").stdout
    deleted_profile = app.workspace("erase")
    app.desktop("quit", "erase")
    with owner_mcp(temporary, desktop=True, env=app.env) as owner:
        plan = owner("profile_delete")
        assert not plan["deleted"] and deleted_profile.data.is_dir()
        assert owner("profile_delete", confirm=plan["confirm"])["deleted"]
        assert not deleted_profile.data.exists() and not deleted_profile.run.exists()
        app.desktop("create", "erase")
        owner("workspace_list", denied=True)
        owner("workspace_delete_closed", denied=True)
        owner("profile_delete", confirm=plan["confirm"], denied=True)
    app.desktop("open", "erase")
    app.run(*temporary, "act", "goto", origin + "/cookie")
    assert "identity=" not in app.run(*temporary, "snapshot").stdout
    storage(temporary, "recall", "empty")
    app.desktop("quit", "erase")
    app.run(cli, "profile", "delete", "erase", "--yes")
    assert "identity=company" in cookie() and active.daemon_pid() == pid
    storage(work, "recall", "retained")
    assert "Thread peer" in peer.http("snapshot", {}) and peer.live.daemon_pid() == peer_pid
    assert "identity=personal" in peer.stdio()["content"][0]["text"]
    assert "erase" not in app.desktop("list")
    print("PASS profile removal and same-name recreation isolated the prior and sibling sign-ins", flush=True)


def check_workspaces(app, root, origin, fixture, *, native_input):
    cli = app.binaries / "budeul-browser"
    helper = app.binaries / "budeul-browser-desktop"
    create_conversations(app)
    duplicate_owner = app.run(helper, "create", "other", "--agent-instance-id", "instance/work", check=False)
    assert duplicate_owner.returncode and "already belongs to a profile" in duplicate_owner.stderr
    peer_token, peer_file = private_token(root, "peer-token")
    peer_port, _ = open_shared(app.run, helper, peer_file, workspace="alpha", profile="default")
    a_token, a_file = private_token(root, "alpha-token")
    b_token, b_file = private_token(root, "beta-token")
    a_port, args = open_shared(app.run, helper, a_file, workspace="alpha")
    duplicate = app.run(helper, "open", "work", "--workspace", "beta", "--mcp-port", str(free_port()),
                        "--mcp-token-file", a_file, check=False)
    assert duplicate.returncode and "wrong_state" in duplicate.stderr
    assert not app.desktop("state", "work", "--workspace", "beta")["open"]
    b_port, _ = open_shared(app.run, helper, b_file, workspace="beta")
    check_listener(app.run, peer_port)
    check_listener(app.run, a_port)
    check_listener(app.run, b_port)
    assert app.run(*args, check=False).returncode, "a second open must not change MCP access"

    alpha = Target(app, "work", "alpha")
    beta = Target(app, "work", "beta")
    peer = Target(app, "default", "alpha")
    default = app.workspace("work")
    pid = default.daemon_pid()
    assert alpha.live.daemon_pid() == beta.live.daemon_pid() == pid
    assert peer.live.daemon_pid() == app.workspace("default").daemon_pid() != pid
    assert len({w.run for w in (alpha.live, beta.live, default, peer.live)}) == 4
    assert alpha.live.read()["mcp_port"] == a_port and beta.live.read()["mcp_port"] == b_port
    assert default.read()["mcp_port"] is None and app.workspace("default").read()["mcp_port"] is None
    assert peer.live.read()["mcp_port"] == peer_port and len({peer_port, a_port, b_port}) == 3
    alpha.port, beta.port = a_port, b_port
    alpha.http = connect_mcp(a_port, a_token, origin, other_token=b_token)
    beta.http = connect_mcp(b_port, b_token, origin, other_token=a_token)
    peer.http = connect_mcp(peer_port, peer_token, origin, other_token=a_token)

    app.run(cli, "act", "goto", origin + "/thread/home")
    app.run(cli, "--profile", "work", "act", "goto", origin + "/thread/work")
    tabs = [target.goto(origin + "/thread/" + page)
            for target, page in ((alpha, "alpha"), (beta, "beta"), (peer, "peer"))]
    assert len({tab["target"] for tab in tabs}) == 3
    assert "Thread alpha" in alpha.http("snapshot", {})
    assert "invalid_argument" in alpha.http("snapshot", {"workspace": "beta"}, denied=True)
    shared, isolated = beta.http("snapshot", {}), peer.stdio()["content"][0]["text"]
    assert "Thread beta" in shared and "shared_thread=alpha" in shared and "identity=company" in shared
    assert "Thread peer" in isolated and "shared_thread=" not in isolated and "identity=personal" in isolated
    env = dict(app.env, BUDEUL_BROWSER_PROFILE="work", BUDEUL_BROWSER_WORKSPACE="beta")
    assert "Thread beta" in app.run(cli, "snapshot", env=env).stdout
    assert "Thread work" in app.run(cli, "--profile", "work", "snapshot").stdout
    assert "Thread home" in app.run(cli, "snapshot").stdout

    start_diagnostics(origin, alpha.http, beta.http, peer.http)
    join_profiles(fixture, origin, alpha, peer)
    # join_profiles deliberately gives alpha to a person. Its recording
    # ends at that point. Beta must still be recording independently.
    assert "wrong_state" in alpha.http("extract", {"what": "requests"}, denied=True)
    assert "recording on" in beta.http("extract", {"what": "requests"})
    alpha.http("act", {"steps": [{"do": "diagnostics", "op": "start"}], "observe": "none"})
    join_conversations(alpha, beta, fixture.rendezvous)
    check_diagnostics(alpha.http, beta.http)
    # The two profiles have the same workspace and conversation IDs. Match
    # composite preview keys to page titles, even if their tab IDs coincide.
    def previews():
        pictures = app.desktop("overview")
        return all(pictures.get(key, {}).get("title") == title
                   for key, title in (("work/alpha", "Joined alpha"), ("work/beta", "Joined beta"),
                                      ("default/alpha", "Thread peer")))

    wait(previews, "distinct workspace previews", seconds=15)
    print("One daemon per profile, shared cookies and independent CLI/MCP targets verified", flush=True)
    check_handoff(app, origin, alpha, beta)
    assert "wrong_state" in alpha.http("extract", {"what": "requests"}, denied=True)
    before = alpha.live.read()["tabs"]
    check_popup(app, origin, beta)
    assert alpha.live.read()["tabs"] == before and len(peer.live.read()["tabs"]) == 1
    alpha.goto(origin + "/thread/alpha")
    beta.goto(origin + "/thread/beta")
    created_in_ui = None
    if native_input:
        from x11 import check_switchers

        created_in_ui = check_switchers(app, fixture.focused, origin)
        assert created_in_ui
    assert "Thread work" in app.run(cli, "--profile", "work", "snapshot").stdout
    assert "Thread alpha" in alpha.http("snapshot", {}) and "Thread beta" in beta.http("snapshot", {})
    check_closing(app, origin, alpha, beta, peer, pid)
    check_deletion(app, origin, alpha, beta, peer, created_in_ui)
