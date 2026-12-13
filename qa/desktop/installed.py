"""Launch an installed desktop app in an isolated data home for QA and benchmarks."""
import contextlib
import http.client
import json
from pathlib import Path
import platform
import shlex
import socket
import struct
import subprocess
import time

MAC = platform.system() == "Darwin"
DESKTOP_ENTRY = "/usr/share/applications/ai.budeul.Browser.desktop"
MAC_SERVICE = Path(__file__).with_name("app.swift")


def workspace_key(row):
    profile, workspace = row["profile"], row["workspace"]
    return profile if workspace == "default" else f"{profile}/{workspace}"


def wait(check, description, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(.15)
    raise RuntimeError("timed out waiting for " + description)


class Workspace:
    """Exercise the private interface used by the app. No synthesized page input."""

    def __init__(self, host):
        self.name = workspace_key(host)
        self.data = Path(host["data"])
        self.run = Path(host["run"])
        assert self.run.is_absolute() and not (self.run / "native.sock").exists()
        assert (self.run / "control.sock").is_socket()
        assert (self.run / "agent.sock").is_socket()

    def daemon_pid(self):
        # Ask the kernel who actually owns this workspace's control connection.
        # The native Chromium tabs have no independently launched browser PID.
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
            peer.settimeout(5)
            peer.connect(str(self.run / "control.sock"))
            if MAC:
                pid = peer.getsockopt(0, 2)  # Darwin SOL_LOCAL, LOCAL_PEERPID
            else:
                creds = peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("iII"))
                pid, _, _ = struct.unpack("iII", creds)
            assert pid > 0
            return pid

    def request(self, path, body=None, *, expected=200, agent=False):
        with contextlib.closing(http.client.HTTPConnection("localhost", timeout=30)) as con:
            con.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            con.sock.settimeout(con.timeout)
            con.sock.connect(str(self.run / ("agent.sock" if agent else "control.sock")))
            if body is None:
                con.request("GET", path)
            else:
                con.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
            response = con.getresponse()
            raw = response.read()
            assert response.status == expected, (path, response.status, expected)
            if path == "/v1/desktop/native" and expected == 200:
                assert response.getheader("Cache-Control") == "no-store"
            return json.loads(raw)

    def read(self):
        state = self.request("/v1/desktop/native")
        assert not {"jpeg", "token", "width", "height"}.intersection(state)
        tabs = state["tabs"]
        assert len({tab["target"] for tab in tabs}) == len(tabs)
        assert len({tab["id"] for tab in tabs}) == len(tabs)
        assert sum(tab["active"] for tab in tabs) <= 1
        for tab in tabs:
            assert tab["target"] and isinstance(tab["document"], int)
            assert not {"jpeg", "token"}.intersection(tab)
        return state

    def page(self, url, *, tab=None, dialog=False):
        def match():
            state = self.read()
            active = next((item for item in state["tabs"] if item["active"]), None)
            if not active or active["url"] != url or (tab and active["id"] != tab):
                return None
            if bool(state.get("dialog")) != dialog:
                return None
            return dict(active, dialog=state.get("dialog"))

        return wait(match, f"{self.name} native tab at {url} (dialog={dialog})")

    def send(self, op, tab, *, reject=None, **fields):
        payload = dict(fields, op=op, tab=tab["id"], document=tab["document"])
        expected = {None: 200, "wrong_state": 409, "forbidden": 403}[reject]
        reply = self.request("/v1/desktop/input", payload, expected=expected)
        if reject:
            assert reply["error"]["code"] == reject
        else:
            assert reply["ok"]
        return reply


class InstalledApp:
    """Operate only the instance we launched. Never target an app by name alone."""

    def __init__(self, bin_dir, env, desktop_entry=DESKTOP_ENTRY, *, show_window=False):
        self.binaries = Path(bin_dir).resolve()
        self.bundle = self.binaries.parent.parent
        self.home = Path(env["BUDEUL_BROWSER_DESKTOP_HOME"])
        if not self.home.is_absolute() or env.get("BUDEUL_BROWSER_CHROMIUM"):
            raise ValueError("native tests need their own absolute desktop home and the packaged browser")
        self.env = env
        # Ubuntu's installed app entry explicitly requests a visible window.
        # macOS callers, including the StoneTread probe, opt in individually.
        self.show_window = not MAC or show_window
        self.pid = None
        self.process = None
        if not MAC:
            entry = dict(line.split("=", 1) for line in Path(desktop_entry).read_text().splitlines()
                         if "=" in line)
            assert entry["Name"] == "budeul Browser" and entry["StartupWMClass"] == "ai.budeul.Browser"
            self.command = shlex.split(entry["Exec"])
            if not Path(self.command[0]).resolve().is_relative_to(self.binaries):
                raise ValueError("the desktop entry points outside the installation")

    def run(self, *cmd, check=True, env=None):
        result = subprocess.run(cmd, env=self.env if env is None else env, text=True, capture_output=True, timeout=70)
        if check and result.returncode:
            raise RuntimeError(f"{cmd} failed ({result.returncode}): {result.stderr} {result.stdout}")
        return result

    def desktop(self, *params):
        return json.loads(self.run(self.binaries / "budeul-browser-desktop", *params).stdout)

    def workspaces(self):
        rows = self.desktop("workspaces")
        profiles = [row["profile"] for row in rows]
        assert profiles == sorted(profiles)
        by_key = {workspace_key(row): row for row in rows}
        assert len(by_key) == len(rows), "duplicate profile/workspace pair"
        for row in rows:
            assert not {"data", "profile_data", "run", "token"}.intersection(row)
            for tab in row["tabs"]:
                assert set(tab) - {"kind"} == {"id", "title", "active"}
                assert tab.get("kind") in (None, "start", "untitled")
        return by_key

    def workspace(self, profile, workspace="default"):
        hosts = {item["workspace"]: item for item in self.desktop("hosts") if item["profile"] == profile}
        host = hosts[workspace]
        base = (self.home / "profiles" / profile).resolve()
        assert Path(host["profile_data"]).resolve() == base
        if workspace != "default":
            base = base / "workspaces" / workspace
            assert Path(host["run"]) == Path(hosts["default"]["run"]) / "ws" / workspace
        assert Path(host["data"]).resolve() == base
        return Workspace(host)

    def check_background(self):
        if MAC and not self.show_window:
            if not self.pid:
                raise RuntimeError("the background test instance is not running")
            self.run("swift", MAC_SERVICE, "hidden", self.bundle, self.pid)

    def launch(self, *, agent_start=False):
        if self.pid:
            raise RuntimeError("this test app is already running")
        if MAC:
            if agent_start:
                raise ValueError("X11 launch test requires an isolated Linux display")
            options = ["--show-window"] if self.show_window else []
            pid = self.run("swift", MAC_SERVICE, "launch", self.bundle, *options).stdout.strip()
            assert pid.isdecimal(), pid
            self.pid = pid
        else:
            # Start the installed .desktop command without a shell. A child
            # handle also identifies this app for shutdown under Wayland.
            command = self.command
            if agent_start:
                command = [arg for arg in command if arg != "--show"] + ["--background"]
            self.process = subprocess.Popen(command, env=self.env, stdin=subprocess.DEVNULL)
            self.pid = str(self.process.pid)

        def ready():
            if self.process and self.process.poll() is not None:
                raise RuntimeError(f"the desktop app exited early ({self.process.returncode})")
            result = self.run(self.binaries / "budeul-browser", "--profile", "default",
                              "health", "--ready", check=False)
            return result.returncode == 0

        try:
            self.check_background()
            wait(ready, "desktop app launch")
            self.check_background()
        except BaseException:
            with contextlib.suppress(RuntimeError, OSError, subprocess.SubprocessError):
                self.quit()
            raise

    def quit(self):
        if not self.pid:
            return
        if MAC:
            # A failed visibility check must never strand a foreground app.
            try:
                self.check_background()
            finally:
                self.run("swift", MAC_SERVICE, "quit", self.bundle, self.pid)
                self.pid = None
        else:
            child = self.process
            self.process = None
            self.pid = None
            if child.poll() is not None:
                raise RuntimeError(f"the desktop app exited early ({child.returncode})")
            child.terminate()
            try:
                status = child.wait(timeout=45)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise
            if status:
                raise RuntimeError(f"the desktop app did not exit cleanly ({status})")

    def __enter__(self):
        self.launch()
        return self

    def __exit__(self, *_):
        self.quit()
