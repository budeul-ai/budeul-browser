#!/usr/bin/env python3
"""Exercise the installed app, its native browser tabs and both MCP transports.
Only a temporary data home and a loopback fixture are used.
"""
import argparse
import base64
import contextlib
import json
import os
import plistlib
import re
import select
import subprocess
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from desktop_mcp import check_desktop_mcp
from installed import DESKTOP_ENTRY, MAC, MAC_SERVICE, InstalledApp, wait


class Fixture(BaseHTTPRequestHandler):
    personal = threading.Event()
    observed = threading.Event()
    wheel = threading.Event()
    scrolled = threading.Event()
    painted = threading.Event()
    width = 0
    typing_visits = 0
    focused = {path: threading.Event() for path in ("company", "native", "native/restored", "extra", "typing")}

    def log_message(self, *_):
        pass

    def do_GET(self):
        path = self.path.strip("/")
        cookie = self.headers.get("Cookie", "")
        self.send_response(200)
        if path in ("personal", "company"):
            self.send_header("Set-Cookie", f"identity={path}; Max-Age=3600; Path=/; SameSite=Strict")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        signals = {"personal-edited": self.personal, "changed": self.observed, "wheel": self.wheel,
                   "scrolled": self.scrolled, "painted": self.painted}
        if path in signals:
            signals[path].set()
            body = "ok"
        elif path.startswith("focused/") and path[8:] in self.focused:
            self.focused[path[8:]].set()
            body = "ok"
        elif path.startswith("width/") and path[6:].isdigit():
            Fixture.width = int(path[6:])
            body = "ok"
        elif path == "typing":
            Fixture.typing_visits += 1
            body = """<title>Typing fixture</title>
            <input autofocus oninput="document.title = 'Typed ' + this.value">"""
        elif path == "parent":
            body = """<title>Parent</title><button onclick="window.open('/child')">Open child</button>
            <script>addEventListener('message', event => {
                if (event.origin === location.origin && event.data === 'ready') document.title = 'Child replied';
            });</script>"""
        elif path == "child":
            body = """<title>Child</title><script>
            if (typeof require === 'undefined' && !window.budeul && window.opener) {
                window.opener.postMessage('ready', location.origin);
            }
            </script>"""
        elif path == "editor":
            # The page creates real dialogs. A cancelled confirm and its replacement
            # have identical text, so only the dialog id distinguishes them.
            body = """<title>Editor</title><h1>Editor</h1><script>
            addEventListener("load", async () => {
                await fetch("/ready");
                if (!confirm("작업 공간을 선택할까요?")) {
                    document.title = "Cancelled";
                    await fetch("/ready");
                    if (confirm("작업 공간을 선택할까요?") && prompt("Name", "Default") === null) {
                        document.title = prompt("Name") ?? "Cancelled twice";
                    }
                }
            });
            </script>"""
        else:
            title = {"personal": "Personal fixture", "company": "Work fixture",
                     "native": "Address bar fixture", "native/restored": "Address restored",
                     "reviewed": "Work changed", "shared": "Shared workspace", "extra": "Extra work tab",
                     "cookie": "Restored " + cookie}.get(path, "Fixture")
            body = f"<title>{title}</title><h1>{title}</h1><button autofocus>Update</button>"
            if path in ("personal", "company", "shared"):
                body += "<style>button {position:fixed;inset:20% 4% 4%}</style>"
            if path == "personal":
                body += """<script>
                // Check an actual render in the web view, without Node or the app's IPC.
                if (typeof require === "undefined" && typeof process === "undefined" &&
                    typeof window.budeul === "undefined") {
                    requestAnimationFrame(() => requestAnimationFrame(() => fetch("/painted")));
                }
                document.querySelector("button").onclick = () => fetch("/personal-edited");
                </script>"""
            if path == "native":
                body += """<style>body {height: 3800px}</style><script>
                const size = () => fetch("/width/" + innerWidth);
                addEventListener("resize", size);
                size();
                addEventListener("wheel", event => {
                    if (event.isTrusted && event.deltaY > 0 && event.deltaX === 0) void fetch("/wheel");
                }, {passive:true});
                addEventListener("scroll", () => { if (scrollY > 0) void fetch("/scrolled"); }, {once:true});
                </script>"""
            if path in ("company", "shared"):
                body += """<script>
                document.querySelector("button").onclick = event => {
                    if (!event.isTrusted) return;
                    const work = location.pathname === "/company";
                    document.title = work ? "Work changed" : "MCP changed";
                    document.querySelector("h1").textContent = document.title;
                    if (work) void fetch("/changed");
                };
                </script>"""
        if path in self.focused:
            body += """<script>addEventListener('keydown', event => {
                if (event.isTrusted && event.key === 'End') {
                    event.preventDefault();
                    void fetch('/focused' + location.pathname);
                }
            });</script>"""
        with contextlib.suppress(BrokenPipeError, ConnectionResetError):
            self.wfile.write(("<!doctype html><meta charset=utf-8>" + body).encode())


def mcp_snapshot(cli, env, profile):
    messages = [
        {"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                                                     "clientInfo": {"name": "desktop-smoke", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/call", "params": {"name": "snapshot", "arguments": {}}},
    ]
    with subprocess.Popen([cli, "--profile", profile, "mcp"], env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as proc:
        try:
            for message in messages:
                proc.stdin.write(json.dumps(dict(jsonrpc="2.0", **message)) + "\n")
                proc.stdin.flush()
                if "id" in message:
                    if not select.select([proc.stdout], [], [], 35)[0]:
                        raise RuntimeError("the stdio MCP server did not respond")
                    reply = json.loads(proc.stdout.readline())
                    assert reply["id"] == message["id"]
            proc.stdin.close()
            assert proc.wait(timeout=10) == 0
            return reply["result"]
        finally:
            if proc.poll() is None:
                proc.kill()


def installed_test(args, root, origin):
    binaries = args.bin_dir.resolve()
    if MAC:
        with (binaries.parent / "Info.plist").open("rb") as stream:
            info = plistlib.load(stream)
        assert info["CFBundleName"] == info["CFBundleDisplayName"] == "budeul Browser"
        assert {"en", "ko"} <= set(info["CFBundleLocalizations"])
        assert info["CFBundleDevelopmentRegion"] in info["CFBundleLocalizations"]
        with (binaries.parent / "Resources" / "app" / "ko.json").open(encoding="utf-8") as stream:
            assert json.load(stream)["Window"] == "윈도우"
    cli = binaries / "budeul-browser"
    helper = binaries / "budeul-browser-desktop"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))}
    env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_ALLOW_LOOPBACK="1",
               PODMAN_HOST="unix:///nonexistent/budeul-test", DOCKER_HOST="unix:///nonexistent/budeul-test")

    app = InstalledApp(binaries, env, args.desktop_entry)
    run, desktop, workspace = app.run, app.desktop, app.workspace

    def workspaces():
        rows = desktop("workspaces")
        profiles = [row["profile"] for row in rows]
        assert profiles == sorted(set(profiles))
        for row in rows:
            assert not {"data", "run", "token"}.intersection(row)
            for tab in row["tabs"]:
                assert set(tab) - {"kind"} == {"id", "title", "active"}
                assert tab.get("kind") in (None, "start", "untitled")
        return {row["profile"]: row for row in rows}

    def active_title(profile):
        return next((tab["title"] for tab in workspaces()[profile]["tabs"] if tab["active"]), None)

    def call(profile, *params, check=True):
        options = ["--profile", profile] if profile else []
        return run(cli, *options, *params, check=check)

    def app_quit():
        app.quit()
        wait(lambda: not desktop("state", "default")["open"] and not desktop("state", "work")["open"],
             "application shutdown")

    def native_input():
        from PIL import ImageGrab

        windows = run("xdotool", "search", "--onlyvisible", "--all", "--pid", app.pid,
                      "--name", "^budeul Browser — Workspaces$").stdout.splitlines()
        assert len(windows) == 1, windows
        window = windows[0]
        assert run("xdotool", "getwindowname", window).stdout.strip() == "budeul Browser — Workspaces"
        assert run("xprop", "-id", window, "WM_CLASS").stdout.strip().endswith('"ai.budeul.Browser"')
        run("xdotool", "windowactivate", "--sync", window)
        geometry = run("xdotool", "getwindowgeometry", "--shell", window).stdout
        width = int(re.search(r"^WIDTH=(\d+)$", geometry, re.MULTILINE)[1])
        height = int(re.search(r"^HEIGHT=(\d+)$", geometry, re.MULTILINE)[1])

        # The fixture has a neutral right margin. Sample the actual X11
        # client area: a CDP screenshot would omit the separate input shield.
        client = run("xwininfo", "-id", window).stdout
        right = int(re.search(r"Absolute upper-left X:\s*(-?\d+)", client)[1]) + width
        middle = int(re.search(r"Absolute upper-left Y:\s*(-?\d+)", client)[1]) + height // 2

        def agent_edge():
            strip = ImageGrab.grab(bbox=(right - 6, middle, right, middle + 1), xdisplay=os.environ["DISPLAY"])
            return any(g > r + 45 and b > r + 30 for r, g, b in strip.convert("RGB").getdata())

        def input_to_app(command, *values):
            if app.process.poll() is not None or run("xdotool", "getactivewindow").stdout.strip() != window:
                raise RuntimeError("the test workspace lost focus")
            run("xdotool", command, *values)

        def key(shortcut):
            input_to_app("key", shortcut)

        def type_text(text):
            input_to_app("type", "--delay", "10", text)

        def pointer(button):
            input_to_app("mousemove", "--window", window, str(width * 3 // 5), str(height // 2))
            input_to_app("click", str(button))

        def page(profile, title):
            wait(lambda: active_title(profile) == title, f"X11 {profile} tab {title!r}", seconds=15)

        def focused(path):
            # A WebContents can be alive without being attached or focused. Require
            # acknowledgement from the exact page. Its listener suppresses End.
            ack = Fixture.focused[path]
            ack.clear()
            for _ in range(20):
                key("End")
                if ack.wait(.25):
                    return
            raise RuntimeError(f"the app did not deliver the OS keystroke to /{path}")

        def new_tab(path, title, *, immediate=False):
            key("ctrl+t")
            if not immediate:
                work.page("about:blank")
            # Do not send Ctrl+L. A draft typed before the new tab is ready must
            # reach that tab exactly once, including when Enter is already queued.
            type_text(origin + path)
            key("Return")
            page("work", title)
            work.page(origin + path)
            focused(path.lstrip("/"))

        desktop("create", "idle")  # Sorts between the two open profiles.
        wait(agent_edge, "the agent highlight on the active tab", seconds=10)
        call(None, "control", "pause")
        wait(lambda: not agent_edge(), "a clear edge while paused", seconds=10)
        call(None, "control", "resume")
        wait(agent_edge, "the agent highlight after resume", seconds=10)
        # A click inside the mounted WebContents must not reach it while the
        # agent owns it. The same page must respond once the person takes over.
        pointer(1)
        assert not Fixture.personal.wait(.5), "an OS click reached the agent-controlled page"
        desktop("take", "default")
        desktop("take", "work")
        try:
            wait(lambda: not agent_edge(), "a clear edge under direct control", seconds=10)
            for _ in range(12):
                if Fixture.personal.wait(.4):
                    break
                key("Return")
            assert Fixture.personal.wait(1), "the native view did not receive Return"
            key("ctrl+l")
            type_text(origin + "/native")
            key("Return")
            page("default", "Address bar fixture")
            focused("native")
            # Check both a real vertical wheel event and actual content movement.
            # A keyboard scroll or a dispatched JS event cannot satisfy both.
            pointer(5)
            assert Fixture.wheel.wait(10), "no native vertical wheel event reached the page"
            assert Fixture.scrolled.wait(10), "the page did not scroll in response to the wheel"
            wait(lambda: 0 < Fixture.width < width - 100, "the expanded tab sidebar", seconds=10)
            expanded = Fixture.width
            key("ctrl+shift+s")
            wait(lambda: Fixture.width > expanded + 60, "the collapsed tab sidebar", seconds=10)
            key("ctrl+shift+s")
            wait(lambda: Fixture.width == expanded, "the restored tab sidebar", seconds=10)
            key("ctrl+l")
            type_text(origin + "/unsubmitted")
            key("Escape")
            # Append to the restored URL. A stale draft would visit /unsubmitted/restored.
            key("ctrl+l")
            key("End")
            type_text("/restored")
            key("Return")
            page("default", "Address restored")
            personal.page(origin + "/native/restored")
            key("ctrl+1")
            key("ctrl+t")  # The overview must not forward this to a hidden browser.
            key("Escape")
            focused("native/restored")
            key("alt+s")
            focused("company")
            new_tab("/extra", "Extra work tab")
            new_tab("/typing", "Typing fixture", immediate=True)
            # Three tabs make the two directions of cycling distinguishable.
            key("ctrl+Tab")
            page("work", "Work fixture")
            focused("company")
            key("ctrl+shift+Tab")
            page("work", "Typing fixture")
            focused("typing")
            key("ctrl+shift+a")
            type_text("extra")
            key("Return")
            page("work", "Extra work tab")
            focused("extra")
            key("ctrl+Tab")
            page("work", "Typing fixture")
            focused("typing")
            type_text("last")
            key("alt+s")
            page("work", "Typed last")
            page("default", "Address restored")
            rows = workspaces()
            assert not rows["idle"]["open"]
            assert Fixture.typing_visits == 1, "the new tab navigated more than once"
            assert len(rows["default"]["tabs"]) == 1 and len(rows["work"]["tabs"]) == 3
            assert rows["default"]["control"] == rows["work"]["control"] == "human"
            focused("native/restored")
            key("alt+s")
            focused("typing")
            key("ctrl+w")
            wait(lambda: len(workspaces()["work"]["tabs"]) == 2, "closing the typing tab")
            if active_title("work") == "Work fixture":
                focused("company")
                key("ctrl+Tab")
            page("work", "Extra work tab")
            focused("extra")
            key("ctrl+w")
            page("work", "Work fixture")
            focused("company")
            key("alt+s")
            focused("native/restored")
            key("ctrl+l")
            type_text(origin + "/native")
            key("Return")
            page("default", "Address bar fixture")
            page("work", "Work fixture")
            assert len(workspaces()["work"]["tabs"]) == 1
        finally:
            desktop("release", "work")
            desktop("release", "default")
        assert "Address bar fixture" in call(None, "snapshot").stdout
        call(None, "act", "goto", origin + "/personal")
        print("X11 sent OS wheel and keyboard input through the sidebar, address bar and tabs", flush=True)

        def change_work():
            key("alt+s")
            focused("company")
            pointer(1)
            assert Fixture.observed.wait(10), "the work page did not receive a trusted click"

        return change_work

    def edit_work_tab(new):
        tab = new["id"]
        work.send("navigate", new, url=origin + "/editor")
        first = work.page(origin + "/editor", tab=tab, dialog=True)
        assert first["target"] == new["target"] and first["document"] != new["document"]
        work.send("back", new, reject="wrong_state")
        assert first["dialog"]["kind"] == "confirm" and first["dialog"]["message"] == "작업 공간을 선택할까요?"
        old_id = first["dialog"]["id"]
        work.send("dialog", first, id=old_id, accept=False)
        second = work.page(origin + "/editor", tab=tab, dialog=True)
        identifier = second["dialog"]["id"]
        assert identifier != old_id
        work.send("dialog", first, id=old_id, accept=False, reject="wrong_state")
        work.send("dialog", second, id=identifier, accept=True)
        for answer in (None, "작업 공간"):
            prompt = work.page(origin + "/editor", tab=tab, dialog=True)
            assert prompt["dialog"]["kind"] == "prompt" and prompt["dialog"]["message"] == "Name"
            assert prompt["dialog"]["id"] != identifier
            identifier = prompt["dialog"]["id"]
            work.send("dialog", prompt, id=identifier, accept=answer is not None, text=answer)
        wait(lambda: active_title("work") == "작업 공간", "accepted Korean prompt response")

        editor = work.page(origin + "/editor", tab=tab)
        work.send("navigate", editor, url=origin + "/history")
        history = work.page(origin + "/history", tab=tab)
        work.send("navigate", history, url=origin + "/second")
        last = work.page(origin + "/second", tab=tab)
        work.send("back", last)
        prior = work.page(origin + "/history", tab=tab)
        work.send("forward", prior)
        return work.page(origin + "/second", tab=tab)

    try:
        assert not workspaces() and not desktop("overview") and not desktop("hosts")
        assert not Path(env["BUDEUL_BROWSER_DESKTOP_HOME"]).exists()
        app.launch()
        personal = workspace("default")
        initial = personal.page("about:blank")
        personal.request("/v1/desktop/native", agent=True, expected=403)
        personal.request("/v1/desktop/frame", expected=404)
        assert personal.read()["mcp_port"] is None
        call(None, "act", "goto", origin + "/personal")
        home = personal.page(origin + "/personal", tab=initial["id"])
        assert home["target"] == initial["target"] and home["document"] != initial["document"]
        assert "Personal fixture" in call(None, "snapshot").stdout
        assert Fixture.painted.wait(15), "an isolated page never rendered in the desktop window"
        print("The OS application opened a native tab without exposing Node or shell IPC to the page", flush=True)

        desktop("create", "work")
        closed = workspaces()["work"]
        assert not closed["open"] and closed["tabs"] == [] and not closed["error"]
        assert "work" not in desktop("overview")
        assert run(helper, "create", "work", check=False).returncode
        assert call("Work", "health", check=False).returncode
        with ThreadPoolExecutor(max_workers=2) as opens:
            for result in opens.map(lambda _: desktop("open", "work"), range(2)):
                assert result["open"]
        work = workspace("work")
        assert work.run != personal.run
        call("work", "act", "goto", origin + "/company")
        company = work.page(origin + "/company")
        assert home["target"] != company["target"]
        wait(lambda: active_title("work") == "Work fixture", "work tab in the workspace")
        call("work", "act", "tab", "new", origin + "/second")
        wait(lambda: active_title("work") == "Fixture", "new tab in the workspace")
        rows = workspaces()
        assert len(rows["work"]["tabs"]) == 2 and len(rows["default"]["tabs"]) == 1
        assert sum(tab["active"] for tab in rows["work"]["tabs"]) == 1
        assert work.page(origin + "/second")["target"] != company["target"]
        call("work", "act", "tab", "close")
        wait(lambda: active_title("work") == "Work fixture", "previous tab in the workspace")
        call("work", "act", "tab", "new")
        assert work.page("about:blank")["target"] != company["target"]
        call("work", "act", "tab", "close")
        wait(lambda: active_title("work") == "Work fixture", "work tab after agent-created blank")
        desktop("open", "default")

        last_previews = None

        def both_previews():
            nonlocal last_previews
            previews = desktop("overview")
            available = set(previews)
            if available == {"default", "work"}:
                return previews
            if available != last_previews:
                print("Waiting for workspace previews", sorted({"default", "work"} - available), flush=True)
                last_previews = available
            return None

        previews = wait(both_previews, "workspace thumbnails", seconds=15)
        for name, preview in previews.items():
            active = next(tab for tab in workspaces()[name]["tabs"] if tab["active"])
            assert set(preview) == {"id", "title", "jpeg"}
            assert (preview["id"], preview["title"]) == (active["id"], active["title"])
            assert base64.b64decode(preview["jpeg"]).startswith(b"\xff\xd8")
            browser = json.loads(call(name, "--json", "info").stdout)["browser"]
            assert browser["status"] == "running" and browser.get("pid") is None
        change_work = None
        if MAC:
            run("swift", MAC_SERVICE, "dock", app.bundle, app.pid)
        elif args.native_input:
            change_work = native_input()
        print("Both profiles owned separate native tabs without a standalone Chromium process", flush=True)

        original = work.page(origin + "/company")
        assert original["target"] == company["target"]
        work.send("new", original, reject="wrong_state")
        desktop("take", "work")
        try:
            assert "work" not in desktop("overview")
            assert work.read()["control"] == "human"
            # The native surface receives page input from the OS. The private
            # command interface must not replay keys, clicks, scroll or resizes.
            work.send("key", original, key="Enter", modifiers=0, reject="forbidden")
            work.send("text", original, text="unused", reject="forbidden")
            work.send("mouse", original, kind="down", x=5, y=5, buttons=1, count=1, reject="forbidden")
            work.send("scroll", original, x=5, y=5, dx=0, dy=45, reject="forbidden")
            work.send("resize", original, width=960, height=640, reject="forbidden")
            created = work.send("new", original)
            new = work.page("about:blank", tab=created["created_tab"])
            assert original["target"] != new["target"]
            work.send("close", original, target=new["id"], reject="wrong_state")
            edited = edit_work_tab(new)
            assert edited["target"] == new["target"]
            work.send("focus", edited, target=original["id"])
            restored = work.page(original["url"], tab=original["id"])
            assert restored["target"] == original["target"]
            work.send("close", restored, target=edited["id"])
            wait(lambda: len(workspaces()["work"]["tabs"]) == 1, "editor closed")
        finally:
            desktop("release", "work")
        work.send("new", restored, reject="wrong_state")
        print("Native navigation, history and dialogs reject stale tabs, documents and dialog ids", flush=True)
        assert "Work fixture" in call("work", "snapshot").stdout
        assert "Work fixture" in mcp_snapshot(cli, env, "work")["content"][0]["text"]
        print("CLI and stdio MCP stayed on the work profile while the app showed the personal workspace", flush=True)
        help_args = [cli, "--profile", "work", "request-help", "other", "Review the work fixture"]
        with subprocess.Popen(help_args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as help_call:
            try:
                wait(lambda: desktop("state", "work").get("control") == "help_requested", "help request")
                rows = workspaces()
                assert rows["work"]["help"] == "Review the work fixture"
                assert rows["work"]["control"] == "help_requested"
                assert work.read()["help"] == rows["work"]["help"]
                assert rows["default"]["control"] == "agent" and not rows["default"]["help"]
                desktop("take", "work")
                assert workspaces()["work"]["control"] == "human"
                denied = call("work", "snapshot", check=False)
                assert denied.returncode and "human_in_control" in (denied.stdout + denied.stderr)
                assert mcp_snapshot(cli, env, "work")["isError"]
                assert "Personal fixture" in call(None, "snapshot").stdout
                if change_work:
                    change_work()
                    updated = work.page(origin + "/company")
                else:
                    # The non-X11 checks use only native browser commands. An OS
                    # click requires the explicit --native-input test on X11.
                    work.send("navigate", restored, url=origin + "/reviewed")
                    updated = work.page(origin + "/reviewed")
                assert updated["target"] == restored["target"]
                wait(lambda: active_title("work") == "Work changed", "the review in the same tab")
                desktop("release", "work")
                assert "work" not in desktop("overview")
                reply, err = help_call.communicate(timeout=10)
                assert help_call.returncode == 0 and "handed" in reply, (reply, err)
            finally:
                if help_call.poll() is None:
                    help_call.kill()
        assert workspaces()["work"]["control"] == "agent" and not workspaces()["work"]["help"]
        assert "Work changed" in call("work", "snapshot").stdout
        assert "Work changed" in mcp_snapshot(cli, env, "work")["content"][0]["text"]
        assert "Personal fixture" in call(None, "snapshot").stdout
        print("Human takeover blocked the work agent, then resumed on the changed tab", flush=True)
        app_quit()
        app.launch()
        call(None, "act", "goto", origin + "/cookie")
        assert "Restored identity=personal" in call(None, "snapshot").stdout
        desktop("open", "work")
        call("work", "act", "goto", origin + "/cookie")
        assert "Restored identity=company" in call("work", "snapshot").stdout
        parent = call(None, "act", "goto", origin + "/parent").stdout
        button = re.search(r'button "Open child" \[ref=(e\d+)\]', parent)
        assert button, parent
        call(None, "act", "click", button[1])
        def popup_tabs():
            items = workspaces()["default"]["tabs"]
            if {t["title"] for t in items} == {"Child replied", "Child"}:
                return items

        tabs = wait(popup_tabs, "popup with its original opener")
        child = next(t for t in tabs if t["title"] == "Child")
        call(None, "act", "tab", "close", child["id"])
        wait(lambda: len(workspaces()["default"]["tabs"]) == 1, "child tab closed")
        assert active_title("default") == "Child replied"
        print("Popup stayed in the profile and could reply to its opener", flush=True)
        check_desktop_mcp(root, run, helper, desktop, call, wait, origin, workspace)
        desktop("create", "aaa-unavailable")
        broken = Path(env["BUDEUL_BROWSER_DESKTOP_HOME"]) / "profiles" / "aaa-unavailable"
        broken.chmod(0o755)
        try:
            rows = workspaces()
            assert rows["aaa-unavailable"]["error"] and not rows["aaa-unavailable"]["open"]
            assert not any(host["profile"] == "aaa-unavailable" for host in desktop("hosts"))
            assert rows["default"]["open"] and rows["work"]["open"]
            failed = run(helper, "quit-all", check=False)
            assert failed.returncode and "aaa-unavailable" in failed.stderr
            assert not desktop("state", "default")["open"] and not desktop("state", "work")["open"]
        finally:
            broken.chmod(0o700)
        app_quit()
        print("Closing the app stopped both sessions; relaunch restored separate cookies", flush=True)
    finally:
        with contextlib.suppress(RuntimeError, subprocess.SubprocessError):
            app.quit()
        for name in ("work", "default"):
            run(helper, "quit", name, check=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True, help="Contents/MacOS or /usr/lib/budeul-browser")
    parser.add_argument("--desktop-entry", default=DESKTOP_ENTRY)
    parser.add_argument("--native-input", action="store_true", help="exercise OS keyboard, wheel and click events on X11")
    parser.add_argument("--private-bus", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not MAC and not args.private_bus:
        os.execvp("dbus-run-session", ["dbus-run-session", "--", sys.executable, __file__,
                                      "--private-bus", *sys.argv[1:]])
    with tempfile.TemporaryDirectory(prefix="budeul-desktop-qa-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            installed_test(args, Path(tmp), f"http://127.0.0.1:{srv.server_port}")
        finally:
            srv.shutdown()
