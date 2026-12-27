"""Send OS input only to the single X11 window owned by the test process."""
import os
import re

from installed import wait


def check_agent_launch(app, workspace, url):
    """An agent can work in a minimized window. The app entry restores the same tab."""
    before = workspace.page(url)

    def managed_window():
        ids = app.run("xdotool", "search", "--all", "--pid", app.pid,
                      "--name", "^budeul Browser — Workspaces$", check=False).stdout.splitlines()
        if ids:
            assert len(ids) == 1, ids
            return ids[0]

    window = wait(managed_window, "an X11 window for the agent session", seconds=10)

    def iconic():
        return "window state: Iconic" in app.run("xprop", "-id", window, "WM_STATE",
                                                env=dict(app.env, LC_ALL="C")).stdout

    wait(iconic, "the initial minimized state", seconds=10)
    app.run(app.command[0], "--background")
    assert iconic(), "a second agent launch restored the window"
    app.run(*app.command)
    wait(lambda: app.run("xdotool", "getactivewindow", check=False).stdout.strip() == window,
         "the app icon to activate the original window", seconds=10)
    after = workspace.page(url)
    assert all(after[key] == before[key] for key in ("id", "target", "document"))
    print("X11 restored the same agent tab only on explicit launch", flush=True)


class X11Window:
    def __init__(self, app, acknowledgements):
        self.app = app
        self.acks = acknowledgements
        run = app.run
        windows = run("xdotool", "search", "--onlyvisible", "--all", "--pid", app.pid,
                      "--name", "^budeul Browser — Workspaces$").stdout.splitlines()
        assert len(windows) == 1, windows
        self.window = windows[0]
        assert run("xdotool", "getwindowname", self.window).stdout.strip() == "budeul Browser — Workspaces"
        assert run("xprop", "-id", self.window, "WM_CLASS").stdout.strip().endswith('"ai.budeul.Browser"')
        run("xdotool", "windowactivate", "--sync", self.window)
        client = run("xwininfo", "-id", self.window).stdout

        def metric(label):
            return int(re.search(rf"{label}:\s*(-?\d+)", client)[1])

        self.width, self.height = metric("Width"), metric("Height")
        self.left, self.top = metric("Absolute upper-left X"), metric("Absolute upper-left Y")

    def agent_edge(self):
        # A CDP screenshot would omit the separate input shield.
        from PIL import ImageGrab

        right = self.left + self.width
        middle = self.top + self.height // 2
        strip = ImageGrab.grab(bbox=(right - 6, middle, right, middle + 1), xdisplay=os.environ["DISPLAY"])
        return any(g > r + 45 and b > r + 30 for r, g, b in strip.convert("RGB").getdata())

    def input(self, command, *values):
        if self.app.process.poll() is not None or self.app.run("xdotool", "getactivewindow").stdout.strip() != self.window:
            raise RuntimeError("the test workspace lost focus")
        self.app.run("xdotool", command, *values)

    def key(self, shortcut):
        self.input("key", shortcut)

    def type_text(self, text):
        self.input("type", "--delay", "10", text)

    def pointer(self, button, x=None, y=None):
        self.input("mousemove", "--window", self.window,
                   str(self.width * 3 // 5 if x is None else x), str(self.height // 2 if y is None else y))
        self.input("click", str(button))

    def focused(self, path):
        # A live WebContents can be detached. Only the exact page may
        # acknowledge End. The fixture suppresses its default scroll.
        ack = self.acks[path]
        ack.clear()
        for _ in range(20):
            self.key("End")
            if ack.wait(.25):
                return
        raise RuntimeError(f"the app did not deliver the OS keystroke to /{path}")


def check_switchers(app, acknowledgements, origin):
    """Check actual popup menus and workspace memory with all targets open."""
    window = X11Window(app, acknowledgements)
    desktop = app.desktop
    rows = app.workspaces()
    targets = {key: row for key, row in rows.items() if row["open"]}
    profiles = sorted({row["profile"] for row in rows.values()})

    def choose(kind, steps, destination):
        print(f"X11 {kind} menu → {destination}", flush=True)
        # The opened menu focuses the current row. Use its normal keyboard
        # navigation so that this works across locales and font metrics.
        window.pointer(1, 110, 32 if kind == "workspace" else window.height - 37)
        for _ in range(steps):
            window.key("Down")
        window.key("Return")
        window.focused("thread/" + destination)

    def download(name):
        directory = app.workspace("work", name).data / "downloads"
        window.pointer(1)
        wait(lambda: any(f.read_bytes() == name.encode() for f in directory.glob("*.txt")),
             f"{name}'s own native download", seconds=15)
        assert len(list(directory.glob("*.txt"))) == 1

    def browse_profile(profile):
        window.key("ctrl+1")
        window.key("Home")
        for _ in range(profiles.index(profile)):
            window.key("Right")
        window.key("Return")

    def pick_card(index, page):
        browse_profile("work")
        window.key("Home")
        for _ in range(index):
            window.key("Right")
        window.key("Return")
        window.focused("thread/" + page)

    for row in targets.values():
        desktop("take", row["profile"], "--workspace", row["workspace"])
    try:
        window.focused("thread/home")
        choose("workspace", 1, "peer")
        # Include the closed idle profile in the menu order without opening it.
        choose("profile", profiles.index("work"), "work")
        choose("workspace", 1, "alpha")
        download("alpha")
        window.key("ctrl+l")
        window.type_text(origin + "/unsubmitted")
        choose("workspace", 1, "beta")
        download("beta")
        window.key("alt+s")
        window.focused("thread/peer")
        window.key("alt+s")
        window.focused("thread/beta")
        # Browsing even a single closed workspace must not launch it.
        # Escape first returns to the profile card, then to the live tab.
        browse_profile("idle")
        window.key("Escape")
        window.key("Return")
        window.key("Escape")
        window.key("Escape")
        window.focused("thread/beta")
        assert not app.workspaces()["idle"]["open"]
        pick_card(1, "alpha")
        window.key("alt+s")
        window.focused("thread/peer")
        # The live workspace belongs to default. Browse work and move
        # from search to New Workspace without switching first.
        browse_profile("work")
        window.key("slash")
        window.key("shift+Tab")
        window.key("Return")
        window.type_text("overview-check")
        window.key("Return")

        def created():
            found = [row for row in app.workspaces().values() if row["name"] == "overview-check"]
            if found:
                assert len(found) == 1 and found[0]["profile"] == "work", found
                if found[0]["open"]:
                    return found[0]["workspace"]

        added = wait(created, "new workspace in the browsed profile", seconds=15)
        pick_card(2, "beta")
        desktop("quit", "work", "--workspace", added)
        after = app.workspaces()
        assert not after["idle"]["open"]
        for key, row in targets.items():
            assert after[key]["control"] == "human" and after[key]["tabs"] == row["tabs"], key
            assert after[key].get("mcp_port") == row.get("mcp_port"), key
    finally:
        for row in targets.values():
            desktop("release", row["profile"], "--workspace", row["workspace"])
    print("X11 browsed profiles, backed out and created in work, preserving tabs, control and MCP targets", flush=True)
    return added
