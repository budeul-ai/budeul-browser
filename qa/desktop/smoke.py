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
import subprocess
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from desktop_mcp import check_desktop_mcp, mcp_snapshot
from installed import DESKTOP_ENTRY, MAC, MAC_SERVICE, InstalledApp, wait
from workspace_isolation import PAGES, Rendezvous, check_popup, check_workspaces, thread_page


def overview_files(assets):
    """Run the packaged renderer in a fixture tab. No preload, native IPC or live profile data."""
    page = (assets / "index.html").read_bytes()
    bridge = b'<script defer src="overview.js"></script>'
    shell = b'<script defer src="shell.js"></script>'
    assert page.count(shell) == 1
    script = b"const fixtureLabels = " + (assets / "ko.json").read_bytes() + b";\n"
    script += Path(__file__).with_name("overview.js").read_bytes()
    files = {
        "index.html": ("text/html", page.replace(shell, bridge + shell)),
        "overview.js": ("text/javascript", script),
    }
    for filename, mime in (("shell.js", "text/javascript"), ("workspace-model.js", "text/javascript"),
                           ("removal.js", "text/javascript"),
                           ("shell.css", "text/css"), ("agent-glow.css", "text/css"), ("icon.svg", "image/svg+xml")):
        files[filename] = (mime, (assets / filename).read_bytes())
    for art in (assets / "sora").rglob("*.webp"):
        files[art.relative_to(assets).as_posix()] = ("image/webp", art.read_bytes())
    return {"overview/" + name: value for name, value in files.items()}


class FixtureServer(ThreadingHTTPServer):
    # Chromium can fetch the scripts, styles and icon in one parallel burst.
    request_queue_size = 32


class Fixture(BaseHTTPRequestHandler):
    alpha_request = threading.Event()
    start_navigation = threading.Event()
    receipt_requested = threading.Event()
    send_headers = threading.Event()
    send_result = threading.Event()
    overview = {}
    personal = threading.Event()
    observed = threading.Event()
    wheel = threading.Event()
    scrolled = threading.Event()
    sandboxed = threading.Event()
    painted = threading.Event()
    show_window = not MAC
    cancelled = threading.Event()
    width = 0
    typing_visits = 0
    focused = {path: threading.Event() for path in ("company", "native", "native/restored", "extra", "typing")}

    focused.update({"thread/" + page: threading.Event() for page in PAGES})
    rendezvous = Rendezvous()

    def log_message(self, *_):
        pass

    def do_GET(self):
        path = self.path.strip("/")
        cookie = self.headers.get("Cookie", "")
        if path == "receipt":
            self.receipt_requested.set()
            if not self.send_headers.wait(10):
                self.send_error(503)
                return
        self.send_response(200)
        if path in self.overview:
            mime, data = self.overview[path]
            self.send_header("Content-Type", mime if mime.startswith("image/") else mime + "; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)
            return
        if path in ("file/alpha", "file/beta"):
            name = path[5:]
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Disposition", f'attachment; filename="{name}.txt"')
            self.end_headers()
            self.wfile.write(name.encode())
            return
        if path == "thread/alpha":
            self.alpha_request.set()
            self.send_header("Set-Cookie", "shared_thread=alpha; Max-Age=3600; Path=/; SameSite=Strict")
        if path in ("personal", "company"):
            self.send_header("Set-Cookie", f"identity={path}; Max-Age=3600; Path=/; SameSite=Strict")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        signals = {"personal-edited": self.personal, "changed": self.observed, "wheel": self.wheel,
                   "scrolled": self.scrolled, "sandboxed": self.sandboxed, "painted": self.painted,
                   "cancelled": self.cancelled}
        if path.startswith("join/"):
            # Both fetches stay pending until a trusted click arrives from each tab.
            self.wfile.write(self.rendezvous.join(path[5:]).encode())
            return
        if path == "reload/arm":
            self.alpha_request.clear()
            self.wfile.write(b"armed")
            return
        if path == "reload/wait":
            self.wfile.write(b"received" if self.alpha_request.wait(timeout=5) else b"timeout")
            return
        if path == "receipt/start":
            body = """<title>Waiting</title><script>
            fetch('/receipt/arm').then(r => r.text()).then(() => location.replace('/receipt'))
            </script>"""
        elif path == "receipt/arm":
            self.start_navigation.wait(10)
            body = "go"
        elif path == "receipt":
            self.wfile.write(b"<!doctype html><title>Orders</title><body><header>Orders</header>" + b" " * 4096)
            if self.send_result.wait(10):
                self.wfile.write(b"<p>Receipt T528 confirmed</p>")
            return
        elif path in ("remember", "recall"):
            body = """<main></main><script>
            if (location.pathname === '/remember') localStorage.setItem('qa-marker', 'retained');
            document.querySelector('main').textContent = 'Site data ' + (localStorage.getItem('qa-marker') || 'empty');
            </script>"""
        elif path.startswith("thread/"):
            body = thread_page(path[7:], cookie)
        elif path in signals:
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
                # A hidden web view can suspend animation frames indefinitely.
                # Check its sandbox directly. Visible runs also require a paint.
                paint = ('requestAnimationFrame(() => requestAnimationFrame(() => fetch("/painted")));'
                         if self.show_window else "")
                body += f"""<script>
                if (typeof require === "undefined" && typeof process === "undefined" &&
                    typeof window.budeul === "undefined") {{
                    void fetch("/sandboxed");
                    {paint}
                }}
                document.querySelector("button").onclick = () => fetch("/personal-edited");
                </script>"""
            if path == "native":
                body += """<style>body {height: 3800px}</style><script>
                addEventListener("keydown", event => {
                    if (event.isTrusted && event.key === "F8" && !confirm("Confirm keyboard test?"))
                        void fetch("/cancelled");
                });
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


def check_pending_snapshot(call, cli, env, work, origin):
    """Hold headers until a read is pending and the final bytes until the new document commits."""
    call("work", "act", "--until-load", "--observe", "none", "goto", origin + "/receipt/start")
    start = work.page(origin + "/receipt/start")
    Fixture.start_navigation.set()
    assert Fixture.receipt_requested.wait(10)
    with ThreadPoolExecutor(max_workers=1) as worker:
        result = worker.submit(mcp_snapshot, cli, env, "work")
        try:
            wait(lambda: work.read().get("activity") == "snapshot", "pending MCP read", seconds=5)
            Fixture.send_headers.set()
            page = work.page(origin + "/receipt", tab=start["id"])
            assert page["document"] != start["document"]
        finally:
            Fixture.send_headers.set()
            Fixture.send_result.set()
        reply = result.result()
    text = reply["content"][0]["text"]
    assert not reply["isError"] and "Receipt T528 confirmed" in text.partition("[view]")[2], text
    print("The pending MCP snapshot read the receipt from the new document", flush=True)


def installed_test(args, root, origin):
    binaries = args.bin_dir.resolve()
    if MAC:
        with (binaries.parent / "Info.plist").open("rb") as stream:
            info = plistlib.load(stream)
        assert info["CFBundleName"] == info["CFBundleDisplayName"] == "budeul Browser"
        icon = binaries.parent / "Resources" / info["CFBundleIconFile"]
        assert icon.read_bytes().startswith(b"icns")
        assert {"en", "ko"} <= set(info["CFBundleLocalizations"])
        assert info["CFBundleDevelopmentRegion"] in info["CFBundleLocalizations"]
        with (binaries.parent / "Resources" / "app" / "ko.json").open(encoding="utf-8") as stream:
            assert json.load(stream)["Window"] == "윈도우"
    cli = binaries / "budeul-browser"
    helper = binaries / "budeul-browser-desktop"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))}
    env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_ALLOW_LOOPBACK="1",
               PODMAN_HOST="unix:///nonexistent/budeul-test", DOCKER_HOST="unix:///nonexistent/budeul-test")
    if args.no_trace:
        env["BUDEUL_BROWSER_TRACE"] = "0"

    app = InstalledApp(binaries, env, args.desktop_entry, show_window=args.show_window)
    Fixture.show_window = app.show_window
    run, desktop, workspace = app.run, app.desktop, app.workspace

    assets = binaries.parent / "Resources/app" if MAC else binaries / "runtime/resources/app"
    version = json.loads((assets / "package.json").read_text(encoding="utf-8"))["version"]
    assert version and run(cli, "--version").stdout.strip() == f"budeul-browser {version}"
    if MAC:
        assert info["CFBundleVersion"] == info["CFBundleShortVersionString"] == version
    print("PASS packaged Electron app version matches CLI", version, flush=True)

    workspaces = app.workspaces

    def active_title(profile):
        return next((tab["title"] for tab in workspaces()[profile]["tabs"] if tab["active"]), None)

    def overview_result():
        title = active_title("default") or ""
        return title if title.startswith("Overview QA") else None

    def call(profile, *params, check=True):
        options = ["--profile", profile] if profile else []
        return run(cli, *options, *params, check=check)

    def app_quit():
        app.quit()
        wait(lambda: not desktop("state", "default")["open"] and not desktop("state", "work")["open"],
             "application shutdown")

    def native_input():
        from x11 import X11Window

        window = X11Window(app, Fixture.focused)
        key, type_text, pointer = window.key, window.type_text, window.pointer
        focused, agent_edge = window.focused, window.agent_edge

        def page(profile, title):
            wait(lambda: active_title(profile) == title, f"X11 {profile} tab {title!r}", seconds=15)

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
            # A dialog unmounts the focused native view. Verify that Escape
            # reaches the shell without a click and the page regains focus.
            key("F8")
            dialog = workspace("default").page(origin + "/native", dialog=True)
            assert dialog["dialog"]["kind"] == "confirm"
            for _ in range(8):
                key("Escape")
                if Fixture.cancelled.wait(.25):
                    break
            assert Fixture.cancelled.is_set(), "Escape did not cancel the page dialog"
            focused("native")
            # Check both a real vertical wheel event and actual content movement.
            # A keyboard scroll or a dispatched JS event cannot satisfy both.
            pointer(5)
            assert Fixture.wheel.wait(10), "no native vertical wheel event reached the page"
            assert Fixture.scrolled.wait(10), "the page did not scroll in response to the wheel"
            wait(lambda: 0 < Fixture.width < window.width - 100, "the expanded tab sidebar", seconds=10)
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
            key("slash")
            type_text("work")
            key("Escape")  # Clear the filter before returning to the same page.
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
            # Both "Work fixture" and "Extra work tab" match on this host.
            type_text("work 127.0.0.1")
            key("Down")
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
        source = Path(__file__).resolve().parents[2] / "packaging/desktop"
        for filename in ("icon.svg", "icon-32.png"):
            assert (assets / filename).read_bytes() == (source / filename).read_bytes()
        for pose in ("hello", "idle", "think", "work", "listen", "review", "retry", "done"):
            for directory in ("sora", "sora/motion"):
                path = Path(directory) / (pose + ".webp")
                assert (assets / path).read_bytes() == (source / "app" / path).read_bytes()
        if not MAC:
            launcher = Path("/usr/share/icons/hicolor/scalable/apps/budeul-browser.svg")
            assert launcher.read_bytes() == (assets / "icon.svg").read_bytes()
        Fixture.overview = overview_files(assets)
        call(None, "act", "goto", origin + "/overview/index.html")
        title = wait(overview_result, "the packaged overview renderer", seconds=15)
        assert title == "Overview QA passed", title
        Fixture.overview = {}
        print("Two-level overview kept focus, scoped previews and limited visitor actions", flush=True)
        Fixture.sandboxed.clear()
        Fixture.painted.clear()
        call(None, "act", "goto", origin + "/personal")
        home = personal.page(origin + "/personal", tab=initial["id"])
        assert home["target"] == initial["target"] and home["document"] != initial["document"]
        assert "Personal fixture" in call(None, "snapshot").stdout
        assert Fixture.sandboxed.wait(15), "the page did not confirm Node and shell IPC isolation"
        if app.show_window:
            assert Fixture.painted.wait(15), "an isolated page never rendered in the desktop window"
        else:
            app.check_background()
        print("The OS application opened a native tab without exposing Node or shell IPC to the page", flush=True)

        desktop("create", "work", "--agent-instance-id", "instance/work")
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
        check_pending_snapshot(call, cli, env, work, origin)
        if args.check_pictures:
            from pictures import check_pictures

            check_pictures(args.check_pictures, app.home, call, origin, Fixture.overview)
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
        if MAC and app.show_window:
            run("swift", MAC_SERVICE, "dock", app.bundle, app.pid)
        elif MAC:
            app.check_background()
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
        print("CLI and stdio MCP stayed on the work profile while the personal workspace was selected", flush=True)
        help_args = [cli, "--profile", "work", "request-help", "other", "Review the work fixture"]
        with subprocess.Popen(help_args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as help_call:
            try:
                wait(lambda: desktop("state", "work").get("control") == "help_requested", "help request")
                rows = workspaces()
                assert rows["work"]["help"] == "Review the work fixture"
                assert rows["work"]["control"] == "help_requested"
                assert work.read()["help"] == rows["work"]["help"]
                assert rows["default"]["control"] == "agent" and not rows["default"]["help"]
                app.check_background()
                desktop("take", "work")
                assert workspaces()["work"]["control"] == "human"
                app.check_background()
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
        # Emulate an existing installation with login data but no workspace
        # catalog. The test profile was created in this run's temporary home.
        catalog = personal.data / "workspaces.json"
        if catalog.exists():
            catalog.rename(root / "initial-catalog.json")
        assert not workspaces()["default"]["open"] and not catalog.exists()
        app.launch(agent_start=args.native_input and not MAC)
        call(None, "act", "goto", origin + "/cookie")
        assert "Restored identity=personal" in call(None, "snapshot").stdout
        if args.native_input and not MAC:
            from x11 import check_agent_launch

            check_agent_launch(app, workspace("default"), origin + "/cookie")
        desktop("open", "work")
        call("work", "act", "goto", origin + "/cookie")
        assert "Restored identity=company" in call("work", "snapshot").stdout
        check_popup(app, origin)
        app.check_background()
        check_desktop_mcp(root, run, helper, desktop, call, wait, origin, workspace)
        check_workspaces(app, root, origin, Fixture, native_input=args.native_input and not MAC)
        app.check_background()
        if args.no_trace:
            assert not any(p.is_file() for p in app.home.glob("profiles/**/trace/**/*"))
            print("Background input completed without trace recording", flush=True)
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
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--bin-dir", type=Path, required=True, help="Contents/MacOS or /usr/lib/budeul-browser")
    parser.add_argument("--desktop-entry", default=DESKTOP_ENTRY)
    parser.add_argument("--show-window", action="store_true",
                        help="show the macOS app and verify its Dock window (default: run in the background)")
    parser.add_argument("--native-input", action="store_true", help="exercise OS keyboard, wheel and click events on X11")
    parser.add_argument("--no-trace", action="store_true", help="check that input works with trace recording disabled")
    parser.add_argument("--check-pictures", type=int, metavar="N",
                        help="verify before, after and visual JPEGs on N background pages (requires Pillow)")
    parser.add_argument("--private-bus", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.check_pictures is not None and (args.no_trace or args.check_pictures < 1):
        parser.error("--check-pictures needs a positive count and trace recording")
    if not MAC and not args.private_bus:
        os.execvp("dbus-run-session", ["dbus-run-session", "--", sys.executable, __file__,
                                      "--private-bus", *sys.argv[1:]])
    with tempfile.TemporaryDirectory(prefix="budeul-desktop-qa-") as tmp, FixtureServer(("127.0.0.1", 0), Fixture) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            installed_test(args, Path(tmp), f"http://127.0.0.1:{srv.server_port}")
        finally:
            srv.shutdown()
