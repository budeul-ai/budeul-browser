#!/usr/bin/env python3
"""Exercise the installed desktop entry, independent Chromium profiles, CLI and stdio MCP.
Uses only a temporary data home and a loopback fixture served by this process.
"""
import argparse
import base64
import contextlib
import json
import os
import platform
import plistlib
import re
import select
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from desktop_mcp import check_desktop_mcp

MAC = platform.system() == "Darwin"


def wait(check, description, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(.15)
    raise RuntimeError("timed out waiting for " + description)


class Fixture(BaseHTTPRequestHandler):
    personal = threading.Event()
    observed = threading.Event()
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
        if path.startswith("focused/") and path[8:] in self.focused:
            self.focused[path[8:]].set()
            body = "ok"
        elif path in ("changed", "personal-edited"):
            (self.observed if path == "changed" else self.personal).set()
            body = "ok"
        elif path == "typing":
            Fixture.typing_visits += 1
            body = """<title>Typing fixture</title>
            <input autofocus oninput="document.title = 'Typed ' + this.value">"""
        elif path == "editor":
            body = """<title>Editor</title>
            <input style="position:fixed;left:40px;top:40px;width:260px;height:52px"
             onkeyup="document.title = this.value">
            <button style="position:fixed;left:40px;top:120px;width:150px;height:52px"
             onclick="document.title = prompt('Workspace name') ?? 'Cancelled'">Rename</button>
            <select style="position:fixed;left:40px;top:200px;width:160px;height:40px"
                    onchange="document.title = 'Chosen ' + this.value">
              <option>one</option><option disabled>unavailable</option><option>two</option>
            </select>"""
        else:
            title = {"personal": "Personal fixture", "company": "Work fixture",
                     "native": "Address bar fixture", "native/restored": "Address restored",
                     "shared": "Shared workspace", "extra": "Extra work tab",
                     "cookie": "Restored " + cookie}.get(path, "Fixture")
            script = """
            document.querySelector("button").onclick = () => {
                if (location.pathname === "/personal") { void fetch("/personal-edited"); return; }
                if (location.pathname === "/shared") {
                    document.title = "MCP changed"; document.querySelector("h1").textContent = document.title;
                    return;
                }
                document.title = "Work changed"; document.querySelector("h1").textContent = document.title;
                void fetch("/changed");
            };
            """
            body = f"<title>{title}</title><h1>{title}</h1><button autofocus>Update</button><script>{script}</script>"
        if path in self.focused:
            body += """<script>addEventListener('keydown', event => {
                if (event.key === 'End') void fetch('/focused' + location.pathname);
            });</script>"""
        with contextlib.suppress(BrokenPipeError, ConnectionResetError):
            self.wfile.write(body.encode())


def mcp_snapshot(cli, env, profile):
    with subprocess.Popen([cli, "--profile", profile, "mcp"], env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as proc:
        def send(request):
            proc.stdin.write(json.dumps(dict(jsonrpc="2.0", **request)) + "\n")
            proc.stdin.flush()
            if "id" in request:
                line = proc.stdout.readline()
                reply = json.loads(line)
                assert reply["id"] == request["id"], reply
                return reply["result"]
        send(dict(id=1, method="initialize", params=dict(protocolVersion="2025-11-25", capabilities={},
                                                         clientInfo=dict(name="desktop-smoke", version="1"))))
        send(dict(method="notifications/initialized"))
        result = send(dict(id=2, method="tools/call", params=dict(name="snapshot", arguments={})))
        proc.stdin.close()
        proc.wait(timeout=10)
        return result


def wait_frame(send, *, url=None, tab=None, other_than=None, dialog=False, start=False):
    """Use the matching frame itself. A transition can invalidate an in-flight capture."""
    def matches():
        frame = send("frame")
        if not frame.get("tab") or frame["tab"] == other_than:
            return None
        if (url and frame["url"] != url) or (tab and frame["tab"] != tab):
            return None
        if ("dialog" in frame) != dialog or bool(frame.get("start")) != start:
            return None
        assert isinstance(frame["document"], int)
        if dialog or start:
            assert not {"jpeg", "width", "height", "token"}.intersection(frame)
        else:
            assert frame["width"] > 0 and frame["height"] > 0
            assert base64.b64decode(frame["jpeg"]).startswith(b"\xff\xd8")
            assert re.fullmatch("[0-9a-f]{16}", frame["token"])
        return frame

    return wait(matches, f"workspace {'dialog' if dialog else 'frame'} for {tab or 'active tab'} at {url}")


def check_reuse(send, frame):
    # Initial paint and font loading can change the first frame of a static page.
    def unchanged():
        nonlocal frame
        next_frame = send("frame", previous=frame["token"])
        if "error" in next_frame:
            return False
        if next_frame == {"unchanged": True}:
            return True
        assert next_frame["token"] != frame["token"]
        assert next_frame["tab"] == frame["tab"] and next_frame["document"] == frame["document"]
        frame = next_frame
        return False

    wait(unchanged, "an unchanged frame without a second image", seconds=15)


def click(send, frame, x, y):
    for kind, buttons in [("down", 1), ("up", 0)]:
        send("mouse", frame, kind=kind, x=x, y=y, buttons=buttons, count=1)


def installed_test(args, root, origin):
    binaries = args.bin_dir.resolve()
    if MAC:
        with (binaries.parent / "Info.plist").open("rb") as stream:
            info = plistlib.load(stream)
        assert info["CFBundleName"] == info["CFBundleDisplayName"] == "budeul Browser"
        assert {"en", "ko"} <= set(info["CFBundleLocalizations"])
        assert info["CFBundleDevelopmentRegion"] in info["CFBundleLocalizations"]
        with (binaries.parent / "Resources" / "ko.json").open(encoding="utf-8") as stream:
            assert json.load(stream)["Window"] == "윈도우"
    else:
        assert "Name=budeul Browser" in Path(args.desktop_entry).read_text().splitlines()
    cli = binaries / "budeul-browser"
    helper = binaries / "budeul-browser-desktop"
    env = {k: v for k, v in os.environ.items() if not k.startswith("BUDEUL_BROWSER_")}
    # A runtime override is only needed to exercise an unpackaged development bundle.
    if override := os.environ.get("BUDEUL_BROWSER_CHROMIUM"):
        env["BUDEUL_BROWSER_CHROMIUM"] = override
    env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_ALLOW_LOOPBACK="1",
               PODMAN_HOST="unix:///nonexistent/budeul-test", DOCKER_HOST="unix:///nonexistent/budeul-test")

    def run(*cmd, check=True):
        p = subprocess.run(cmd, env=env, text=True, capture_output=True, timeout=70)
        if check and p.returncode:
            raise RuntimeError(f"{cmd} failed ({p.returncode}): {p.stderr} {p.stdout}")
        return p

    def desktop(*params):
        return json.loads(run(helper, *params).stdout)

    def workspaces():
        rows = desktop("workspaces")
        profiles = [row["profile"] for row in rows]
        assert profiles == sorted(set(profiles))
        for row in rows:
            for tab in row["tabs"]:
                assert set(tab) - {"kind"} == {"id", "title", "active"}
                assert tab.get("kind") in (None, "start", "untitled")
        return {row["profile"]: row for row in rows}

    def active_title(profile):
        return next((tab["title"] for tab in workspaces()[profile]["tabs"] if tab["active"]), None)

    @contextlib.contextmanager
    def bridge(profile):
        with subprocess.Popen([helper, "bridge", profile], env=env, text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as child:
            def exchange(op, frame=None, *, reject=False, **fields):
                if op != "frame":
                    fields.update(tab=frame["tab"], document=frame["document"])
                child.stdin.write(json.dumps(dict(op=op, **fields)) + "\n")
                child.stdin.flush()
                if not select.select([child.stdout], [], [], 35)[0]:
                    child.kill()
                    raise RuntimeError(f"the workspace did not answer {op}")
                response = json.loads(child.stdout.readline())
                if op != "frame":
                    if reject:
                        assert "error" in response, op
                    else:
                        assert response.get("ok"), (op, response.get("error"))
                return response

            try:
                yield exchange
            finally:
                child.stdin.close()
                child.wait(timeout=8)

    def call(profile, *params, check=True):
        options = ["--profile", profile] if profile else []
        return run(cli, *options, *params, check=check)

    app_pid = None
    launched = False
    mac_app = Path(__file__).with_name("app.swift")

    def launch():
        nonlocal app_pid, launched
        if MAC:
            app_pid = run("swift", mac_app, "launch", binaries.parent.parent).stdout.strip()
            assert app_pid.isdecimal(), app_pid
        else:
            # gio hands its output streams to the long-lived GTK process. Capturing them
            # would wait for the app to quit even after desktop activation has succeeded.
            subprocess.run(["gio", "launch", args.desktop_entry], env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=30)
        launched = True
        wait(lambda: call("default", "health", "--ready", check=False).returncode == 0, "app menu launch")

    def request_quit():
        nonlocal launched
        if MAC:
            run("swift", mac_app, "quit", binaries.parent.parent, app_pid)
        else:
            run("gapplication", "action", "ai.budeul.Browser", "quit")
            wait(lambda: run("gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                             "--object-path", "/org/freedesktop/DBus", "--method",
                             "org.freedesktop.DBus.NameHasOwner", "ai.budeul.Browser").stdout.strip() == "(false,)",
                 "profile manager to leave its private session bus")
        launched = False

    def app_quit():
        request_quit()
        wait(lambda: not desktop("state", "default")["open"] and not desktop("state", "work")["open"],
             "application shutdown")

    def native_input():
        # Identify the instance on our private bus. Another desktop session can have a
        # Workspaces window of the same name on the shared X display.
        reply = run("gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                    "--object-path", "/org/freedesktop/DBus",
                    "--method", "org.freedesktop.DBus.GetConnectionUnixProcessID", "ai.budeul.Browser")
        pid = re.fullmatch(r"\(uint32 (\d+),\)", reply.stdout.strip())
        assert pid, reply.stdout
        windows = run("xdotool", "search", "--onlyvisible", "--all", "--pid", pid[1],
                      "--name", "budeul Browser — Workspaces").stdout.splitlines()
        assert len(windows) == 1, windows
        window = windows[0]
        assert run("xdotool", "getwindowname", window).stdout.strip() == "budeul Browser — Workspaces"
        assert run("xprop", "-id", window, "WM_CLASS").stdout.strip().endswith('"ai.budeul.Browser"')
        for profile in ("default", "work"):
            browser = json.loads(call(profile, "--json", "info").stdout)["browser"]["pid"]
            visible = run("xdotool", "search", "--onlyvisible", "--pid", str(browser), check=False)
            assert visible.returncode == 1 and not visible.stdout, "a standalone Chromium window is visible"
        run("xdotool", "windowactivate", "--sync", window)

        def input_to_app(command, *values):
            if run("xdotool", "getactivewindow").stdout.strip() != window:
                raise RuntimeError("the test workspace lost focus")
            # GTK can discard XSendEvent (xdotool --window). XTEST delivers the
            # keystroke through the focused window just like a physical key.
            run("xdotool", command, *values)

        def key(shortcut):
            input_to_app("key", shortcut)

        def type_text(text):
            input_to_app("type", "--delay", "10", text)

        def page(profile, title):
            wait(lambda: active_title(profile) == title, f"X11 {profile} tab {title!r}", seconds=15)

        def focused(path):
            # Unlike the helper's active tab, this acknowledges both GTK focus and
            # frame readiness. The End key has no other effect on these fixtures.
            ack = Fixture.focused[path]
            ack.clear()
            for _ in range(20):
                key("End")
                if ack.wait(.25):
                    return
            raise RuntimeError(f"the GTK workspace did not forward keys to /{path}")

        def new_tab(send, path, title, *, immediate=False):
            key("ctrl+t")
            if not immediate:
                page("work", "New tab")
                wait_frame(send, start=True)
            # Do not send Ctrl+L. A draft typed before the new tab is ready must
            # reach that tab exactly once, including when Enter is already queued.
            type_text(origin + path)
            key("Return")
            page("work", title)
            wait_frame(send, url=origin + path)
            focused(path.lstrip("/"))

        desktop("create", "idle")  # Sorts between the two open profiles.
        desktop("take", "default")
        desktop("take", "work")
        try:
            # The GUI notices ownership on its next poll. The fixture's button only
            # acknowledges the key, so a repeat while waiting is harmless.
            for _ in range(12):
                if Fixture.personal.wait(.4):
                    break
                key("Return")
            assert Fixture.personal.wait(1), "the GTK view did not relay Return"
            key("ctrl+l")
            type_text(origin + "/native")
            key("Return")
            page("default", "Address bar fixture")
            # The title comes from the daemon before GTK has necessarily painted
            # the new document or switched focus back from the address field.
            focused("native")
            with bridge("default") as send:
                geometry = run("xdotool", "getwindowgeometry", "--shell", window).stdout
                width = int(re.search(r"^WIDTH=(\d+)$", geometry, re.MULTILINE)[1])

                def viewport():
                    return wait_frame(send, url=origin + "/native")["width"]

                # The real page viewport follows the sidebar after the resize debounce.
                wait(lambda: viewport() < width - 100, "the expanded tab sidebar", seconds=10)
                expanded = viewport()
                key("ctrl+shift+s")
                wait(lambda: viewport() > expanded + 60, "the collapsed tab sidebar", seconds=10)
                key("ctrl+shift+s")
                wait(lambda: viewport() == expanded, "the restored tab sidebar", seconds=10)
                key("ctrl+l")
                type_text(origin + "/unsubmitted")
                key("Escape")
                # Append to the restored URL. A stale draft would visit /unsubmitted/restored.
                key("ctrl+l")
                key("End")
                type_text("/restored")
                key("Return")
                page("default", "Address restored")
                wait_frame(send, url=origin + "/native/restored")

            key("ctrl+1")
            key("ctrl+t")  # The overview must not forward this to a hidden browser.
            key("Escape")
            focused("native/restored")
            key("alt+s")
            with bridge("work") as send:
                focused("company")
                new_tab(send, "/extra", "Extra work tab")
                new_tab(send, "/typing", "Typing fixture", immediate=True)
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
                # A fresh navigation proves the quick switch returned to default.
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
        print("X11 kept input in its profile across sidebar, overview, tab and address shortcuts", flush=True)

    def edit_work_tab(send, new):
        tab = new["tab"]
        send("navigate", new, url=origin + "/editor")
        wait(lambda: active_title("work") == "Editor", "editor navigation")
        editor = wait_frame(send, tab=tab, url=origin + "/editor")
        assert editor["document"] != new["document"]
        send("text", new, text="stale document", reject=True)
        send("resize", editor, width=960, height=640)

        def resized():
            frame = wait_frame(send, tab=tab, url=editor["url"])
            return frame if (frame["width"], frame["height"]) == (960, 640) else None

        editor = wait(resized, "workspace viewport resize", seconds=10)
        click(send, editor, 85, 65)
        send("text", editor, text="작업 공간")
        wait(lambda: active_title("work") == "작업 공간", "Korean text delivered before keyup")
        click(send, editor, 85, 220)
        send("key", editor, key="ArrowDown", modifiers=0)
        send("key", editor, key="Enter", modifiers=0)
        wait(lambda: active_title("work") == "Chosen two", "native dropdown selection", seconds=10)

        def prompt():
            click(send, editor, 85, 145)
            shown = wait_frame(send, tab=tab, url=editor["url"], dialog=True)
            dialog = shown["dialog"]
            assert dialog["kind"] == "prompt" and dialog["message"] == "Workspace name"
            return shown

        first = prompt()
        old_id = first["dialog"]["id"]
        send("dialog", first, id=old_id, accept=False)
        wait(lambda: active_title("work") == "Cancelled", "dismissed prompt")
        editor = wait_frame(send, tab=tab, url=editor["url"])
        second = prompt()
        identifier = second["dialog"]["id"]
        assert identifier != old_id
        send("dialog", first, id=old_id, accept=False, reject=True)
        send("dialog", second, id=identifier, accept=True, text="Reviewed")
        wait(lambda: active_title("work") == "Reviewed", "accepted prompt")

        frame = wait_frame(send, tab=tab, url=editor["url"])
        send("navigate", frame, url=origin + "/second")
        frame = wait_frame(send, tab=tab, url=origin + "/second")
        send("back", frame)
        frame = wait_frame(send, tab=tab, url=editor["url"])
        send("forward", frame)
        return wait_frame(send, tab=tab, url=origin + "/second")

    try:
        assert not workspaces() and not desktop("overview")
        assert not Path(env["BUDEUL_BROWSER_DESKTOP_HOME"]).exists()
        launch()
        with bridge("default") as send:
            initial = wait_frame(send, start=True)
            assert "jpeg" not in initial and initial["url"].startswith("chrome://")
            assert active_title("default") == "New tab"
        print("OS application entry opened the native start page without a screenshot", flush=True)
        call(None, "act", "goto", origin + "/personal")
        assert "Personal fixture" in call(None, "snapshot").stdout
        desktop("create", "work")
        closed = workspaces()["work"]
        assert not closed["open"] and closed["tabs"] == [] and not closed["error"]
        assert "work" not in desktop("overview")
        assert run(helper, "create", "work", check=False).returncode
        assert call("Work", "health", check=False).returncode
        with ThreadPoolExecutor(max_workers=2) as opens:
            for result in opens.map(lambda _: desktop("open", "work"), range(2)):
                assert result["open"]
        call("work", "act", "goto", origin + "/company")
        wait(lambda: active_title("work") == "Work fixture", "work tab in the workspace")
        call("work", "act", "tab", "new", origin + "/second")
        wait(lambda: active_title("work") == "Fixture", "new tab in the workspace")
        rows = workspaces()
        assert len(rows["work"]["tabs"]) == 2 and len(rows["default"]["tabs"]) == 1
        assert sum(tab["active"] for tab in rows["work"]["tabs"]) == 1
        call("work", "act", "tab", "close")
        wait(lambda: active_title("work") == "Work fixture", "previous tab in the workspace")
        # An agent-created blank tab remains a regular page, even in the desktop shell.
        call("work", "act", "tab", "new")
        with bridge("work") as send:
            wait_frame(send, url="about:blank")
        call("work", "act", "tab", "close")
        wait(lambda: active_title("work") == "Work fixture", "work tab after agent-created blank")
        desktop("open", "default")

        def both_previews():
            previews = desktop("overview")
            return previews if set(previews) == {"default", "work"} else None

        previews = wait(both_previews, "workspace thumbnails", seconds=15)
        for name, preview in previews.items():
            active = next(tab for tab in workspaces()[name]["tabs"] if tab["active"])
            assert set(preview) == {"id", "title", "jpeg"}
            assert (preview["id"], preview["title"]) == (active["id"], active["title"])
            assert base64.b64decode(preview["jpeg"]).startswith(b"\xff\xd8")
        print("Workspaces tracked separate tabs and the active tab without switching profiles", flush=True)
        if MAC and "BUDEUL_BROWSER_CHROMIUM" not in env:
            pids = [str(json.loads(call(profile, "--json", "info").stdout)["browser"]["pid"])
                    for profile in ("default", "work")]
            run("swift", mac_app, "dock", binaries.parent.parent, app_pid, *pids)
            print("No standalone Chromium window is visible", flush=True)
        elif not MAC and args.native_input:
            native_input()
        with bridge("work") as send:
            original = wait_frame(send, url=origin + "/company")
            check_reuse(send, original)
            send("new", original, reject=True)
            desktop("take", "work")
            try:
                assert "work" not in desktop("overview")
                created = send("new", original)
                new = wait_frame(send, other_than=original["tab"], start=True)
                assert created["created_tab"] == new["tab"], "the new frame belongs to another tab"
                send("text", original, text="stale tab", reject=True)
                edited = edit_work_tab(send, new)
                send("focus", edited, target=original["tab"])
                restored = wait_frame(send, tab=original["tab"], url=original["url"])
                send("close", restored, target=edited["tab"])
                wait(lambda: len(workspaces()["work"]["tabs"]) == 1, "editor closed")
            finally:
                desktop("release", "work")
            send("new", restored, reject=True)
        print("The workspace reused a frame, navigated history, typed Korean and handled prompts", flush=True)
        assert "Work fixture" in call("work", "snapshot").stdout
        assert "Work fixture" in mcp_snapshot(cli, env, "work")["content"][0]["text"]
        print("CLI and MCP stayed on the company profile while the app showed the personal workspace", flush=True)
        help_args = [cli, "--profile", "work", "request-help", "other", "Review the work fixture"]
        with subprocess.Popen(help_args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as help_call:
            try:
                wait(lambda: desktop("state", "work").get("control") == "help_requested", "help request")
                rows = workspaces()
                assert rows["work"]["help"] == "Review the work fixture"
                assert rows["work"]["control"] == "help_requested"
                assert rows["default"]["control"] == "agent" and not rows["default"]["help"]
                desktop("take", "work")
                assert workspaces()["work"]["control"] == "human"
                denied = call("work", "snapshot", check=False)
                assert denied.returncode and "human_in_control" in (denied.stdout + denied.stderr)
                assert mcp_snapshot(cli, env, "work")["isError"]
                assert "Personal fixture" in call(None, "snapshot").stdout
                with bridge("work") as send:
                    frame = wait_frame(send, url=origin + "/company")
                    send("key", frame, key="Enter", modifiers=0)
                wait(Fixture.observed.is_set, "company fixture to acknowledge the human edit", seconds=20)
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
        print("Human takeover blocked the work agent, then resumed on the changed tab", flush=True)
        app_quit()
        launch()
        call(None, "act", "goto", origin + "/cookie")
        assert "Restored identity=personal" in call(None, "snapshot").stdout
        desktop("open", "work")
        call("work", "act", "goto", origin + "/cookie")
        assert "Restored identity=company" in call("work", "snapshot").stdout
        check_desktop_mcp(root, run, helper, desktop, call, wait, origin)
        desktop("create", "aaa-unavailable")
        broken = Path(env["BUDEUL_BROWSER_DESKTOP_HOME"]) / "profiles" / "aaa-unavailable"
        broken.chmod(0o755)
        try:
            rows = workspaces()
            assert rows["aaa-unavailable"]["error"] and not rows["aaa-unavailable"]["open"]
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
            if launched:
                request_quit()
        for name in ("work", "default"):
            run(helper, "quit", name, check=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True, help="Contents/MacOS or /usr/lib/budeul-browser")
    parser.add_argument("--desktop-entry", default="/usr/share/applications/ai.budeul.Browser.desktop")
    parser.add_argument("--native-input", action="store_true", help="use an OS key event for the human edit")
    parser.add_argument("--private-bus", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    # GApplication identifies a running app by its session bus name, independent of its
    # profile home. Keep launch and quit away from a user's already-open profile manager.
    if not MAC and not args.private_bus:
        os.execvp("dbus-run-session", ["dbus-run-session", "--", sys.executable, __file__,
                                      "--private-bus", *sys.argv[1:]])
    with tempfile.TemporaryDirectory(prefix="budeul-desktop-qa-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            installed_test(args, Path(tmp), f"http://127.0.0.1:{srv.server_port}")
        finally:
            srv.shutdown()
