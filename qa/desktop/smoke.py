#!/usr/bin/env python3
"""Exercise the installed desktop entry, independent Chromium profiles, CLI and stdio MCP.
Uses only a temporary data home and a loopback fixture served by this process.
"""
import argparse
import contextlib
import json
import os
import platform
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MAC = platform.system() == "Darwin"


def wait(check, description, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(.15)
    raise RuntimeError("timed out waiting for " + description)


class Fixture(BaseHTTPRequestHandler):
    changed = threading.Event()
    observed = threading.Event()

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
        if path == "changed":
            self.observed.set()
            body = "ok"
        elif path == "update":
            body = "1" if self.changed.is_set() else "0"
        else:
            title = {"personal": "Personal fixture", "company": "Work fixture",
                     "cookie": "Restored " + cookie}.get(path, "Fixture")
            # Site-owned update while the company profile is held; the agent cannot change the
            # page until hand-back. The native-input case additionally exercises a physical key.
            script = """
            function change() {
                if (document.title === "Work changed") return;
                document.title = "Work changed"; document.querySelector("h1").textContent = document.title;
                void fetch("/changed");
            }
            document.querySelector("button").onclick = change;
            if (location.pathname === "/company") setInterval(async () => {
                if ((await (await fetch("/update")).text()) === "1") change();
            }, 180);
            """
            body = f"<title>{title}</title><h1>{title}</h1><button autofocus>Update</button><script>{script}</script>"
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


def installed_test(args, root, origin):
    binaries = args.bin_dir.resolve()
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
            assert all(set(tab) == {"id", "title", "active"} for tab in row["tabs"])
        return {row["profile"]: row for row in rows}

    def active_title(profile):
        return next((tab["title"] for tab in workspaces()[profile]["tabs"] if tab["active"]), None)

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

    try:
        assert not workspaces() and not Path(env["BUDEUL_BROWSER_DESKTOP_HOME"]).exists()
        launch()
        print("OS application entry opened the default Chromium", flush=True)
        call(None, "act", "goto", origin + "/personal")
        assert "Personal fixture" in call(None, "snapshot").stdout
        desktop("create", "work")
        closed = workspaces()["work"]
        assert not closed["open"] and closed["tabs"] == [] and not closed["error"]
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
        desktop("open", "default")
        print("Workspaces tracked separate tabs and the active tab without switching profiles", flush=True)
        if MAC and "BUDEUL_BROWSER_CHROMIUM" not in env:
            pids = [str(json.loads(call(profile, "--json", "info").stdout)["browser"]["pid"])
                    for profile in ("default", "work")]
            run("swift", mac_app, "dock", binaries.parent.parent, app_pid, *pids)
            print("Both browser windows share the single Budeul Dock entry", flush=True)
        elif not MAC and args.native_input:
            for title in ("Budeul Browser — Workspaces", "Personal fixture", "Work fixture"):
                windows = run("xdotool", "search", "--onlyvisible", "--name", title).stdout.splitlines()
                assert windows, title
                for window in windows:
                    wm_class = run("xprop", "-id", window, "WM_CLASS").stdout.strip()
                    assert wm_class.endswith('"ai.budeul.Browser"'), wm_class
        assert "Work fixture" in call("work", "snapshot").stdout
        assert "Work fixture" in mcp_snapshot(cli, env, "work")["content"][0]["text"]
        print("CLI and MCP stayed on the company profile with the personal window in front", flush=True)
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
                desktop("focus", "work")
                denied = call("work", "snapshot", check=False)
                assert denied.returncode and "human_in_control" in (denied.stdout + denied.stderr)
                assert mcp_snapshot(cli, env, "work")["isError"]
                assert "Personal fixture" in call(None, "snapshot").stdout
                if args.native_input:
                    if MAC:
                        pid = json.loads(call("work", "--json", "info").stdout)["browser"]["pid"]
                        script = """import CoreGraphics
let pid = pid_t(CommandLine.arguments[1])!
for down in [true, false] { CGEvent(keyboardEventSource: nil, virtualKey: 36, keyDown: down)?.postToPid(pid) }
"""
                        run("swift", "-e", script, str(pid))
                    else:
                        active = run("xdotool", "getactivewindow", "getwindowname").stdout
                        assert "Work fixture" in active, active
                        run("xdotool", "key", "Return")
                else:
                    Fixture.changed.set()
                wait(Fixture.observed.is_set, "company fixture to acknowledge the human edit", seconds=20)
                desktop("release", "work")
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
