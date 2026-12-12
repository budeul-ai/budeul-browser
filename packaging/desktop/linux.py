#!/usr/bin/python3
"""Ubuntu Desktop workspaces. Only the installed Rust helper talks to browsers."""
import base64
import json
import re
import subprocess
import time
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango

from workspace_ui import Overview, Start, label, preview_key, styled, symbol, theme

HELPER = Path(__file__).resolve().with_name("budeul-browser-desktop")
STATES = {
    "agent": ("system-run-symbolic", "Agent in control"),
    "human": ("avatar-default-symbolic", "You’re in control"),
    "help_requested": ("dialog-warning-symbolic", "Help requested"),
    "paused": ("media-playback-pause-symbolic", "Agent paused"),
}


def invoke(*args):
    process = subprocess.run([HELPER, *args], capture_output=True, text=True, check=False)
    if process.returncode:
        raise RuntimeError(process.stderr.strip() or "Browser operation failed")
    return json.loads(process.stdout)


def status(state):
    if state.get("error"):
        return "dialog-error-symbolic", "Unavailable"
    if not state.get("open"):
        return "window-close-symbolic", "Browser closed"
    return STATES.get(state["control"], ("dialog-question-symbolic", "Unknown control state"))


def decode_jpeg(data):
    loader = GdkPixbuf.PixbufLoader.new_with_type("jpeg")
    loader.write(base64.b64decode(data))
    loader.close()
    return loader.get_pixbuf()


def load_previews():
    captures = invoke("overview")
    # A different profile's slow capture may outlive this one's active tab or owner.
    current = {item["profile"]: preview_key(item) for item in invoke("workspaces")}
    images = {}
    for name, image in captures.items():
        try:
            key = current.get(name)
            if key and key[:2] == (image["id"], image["title"]):
                images[name] = key, decode_jpeg(image["jpeg"])
        except (GLib.Error, KeyError, ValueError, TypeError):
            continue
    return images


def button(text, callback):
    widget = Gtk.Button(label=text)
    widget.connect("clicked", callback)
    return widget


def scrolled(child):
    scroll = Gtk.ScrolledWindow()
    scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
    scroll.add(child)
    return scroll


def icon_button(icon, title, clicked):
    widget = Gtk.Button.new_from_icon_name(icon, Gtk.IconSize.MENU)
    widget.set_tooltip_text(title)
    widget.get_accessible().set_name(title)
    widget.connect("clicked", clicked)
    return widget


class Bridge:
    """One ordered pipe per visible browser. GTK owns the queue and one worker does I/O."""
    def __init__(self, profile, receive):
        self.receive = receive
        self.process = subprocess.Popen([HELPER, "bridge", profile], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.worker = ThreadPoolExecutor(max_workers=1)
        self.pending = deque()
        self.running = False
        self.closed = False
        self.fetching = False
        self.when_idle = None

    def close(self):
        self.closed = True
        self.pending.clear()
        if self.process.poll() is None:
            self.process.terminate()

        def reap():
            try:
                self.process.stdin.close()
            except BrokenPipeError:
                pass
            self.process.stdout.close()
            self.process.wait()

        self.worker.submit(reap)
        self.worker.shutdown(wait=False)

    def request(self, message):
        if message["op"] == "frame":
            if self.fetching:
                return
            self.fetching = True
        # Keep only the newest unsent pointer position between ordered events.
        if (message.get("kind") == "move" and self.pending
                and self.pending[-1].get("kind") == "move"):
            self.pending.pop()
        self.pending.append(message)
        if not self.running:
            self.dispatch()

    def dispatch(self):
        request = self.pending.popleft()
        self.running = True

        def exchange():
            self.process.stdin.write(json.dumps(request).encode() + b"\n")
            self.process.stdin.flush()
            result = json.loads(self.process.stdout.readline())
            if "jpeg" in result:
                result["picture"] = decode_jpeg(result.pop("jpeg"))
            return result

        def complete(future):
            if self.closed:
                return False
            if request["op"] == "frame":
                self.fetching = False
            try:
                value = future.result()
            except Exception:
                value = None
            self.receive(request, value)
            self.running = False
            if not self.closed and self.pending:
                self.dispatch()
            elif self.when_idle:
                self.when_idle()
            return False

        self.worker.submit(exchange).add_done_callback(lambda f: GLib.idle_add(complete, f))


KEY_NAMES = {
    "Return": "Enter", "KP_Enter": "Enter", "BackSpace": "Backspace", "ISO_Left_Tab": "Tab",
    "Left": "ArrowLeft", "Right": "ArrowRight", "Up": "ArrowUp", "Down": "ArrowDown",
    "Page_Up": "PageUp", "Page_Down": "PageDown",
}


class SiteDialog(Gtk.Box):
    """Keep website messages inside the browser area, separate from native alerts."""

    def __init__(self, reply):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        self.set_halign(Gtk.Align.CENTER)
        self.set_valign(Gtk.Align.CENTER)
        self.set_border_width(16)
        self.heading = label("", "heading")
        self.add(self.heading)
        self.message = label()
        self.message.set_selectable(True)
        self.message.set_line_wrap(True)
        self.message.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        self.message.set_max_width_chars(58)
        self.scroll = scrolled(self.message)
        self.scroll.set_propagate_natural_height(True)
        self.scroll.set_max_content_height(180)
        self.scroll.set_min_content_width(380)
        self.add(self.scroll)
        self.prompt = Gtk.Entry()
        self.prompt.get_accessible().set_name("Reply to website")
        self.add(self.prompt)
        self.buttons = Gtk.Box(spacing=8)
        self.cancel = button("Cancel", lambda _: reply(False))
        self.accept = button("OK", lambda _: reply(True))
        self.buttons.pack_end(self.accept, False, False, 0)
        self.buttons.pack_end(self.cancel, False, False, 0)
        self.add(self.buttons)
        self.current = None

    def clear(self):
        self.current = None
        self.prompt.set_text("")
        self.message.set_text("")

    def present(self, frame, human):
        dialog = frame["dialog"]
        key = (frame["tab"], frame["document"], dialog["id"])
        if key == self.current:
            return  # Repeated frames must not erase an edit or move the cursor.
        self.clear()
        self.current = key
        kind = dialog["kind"]
        title = {"alert": "Alert", "confirm": "Confirmation", "prompt": "Prompt",
                 "beforeunload": "Leave this page?"}[kind]
        self.heading.set_text(f"Website dialog · {title}")
        self.message.set_text(dialog["message"])
        self.scroll.get_vadjustment().set_value(0)
        self.accept.set_label("Leave page" if kind == "beforeunload" else "OK")
        self.cancel.set_label("Stay on page" if kind == "beforeunload" else "Cancel")
        self.buttons.set_sensitive(human)
        self.prompt.set_visible(kind == "prompt")
        self.prompt.set_sensitive(human)
        if human and kind == "prompt":
            self.prompt.grab_focus()


class Page(Gtk.DrawingArea):
    def __init__(self, send):
        super().__init__()
        self.send = send
        self.frame = None
        self.pressed = False
        self.last_press = None
        self.count = 1
        self.set_can_focus(True)
        self.get_accessible().set_name("Browser page")
        self.set_size_request(320, 180)
        masks = Gdk.EventMask
        self.add_events(masks.BUTTON_PRESS_MASK | masks.BUTTON_RELEASE_MASK |
                        masks.POINTER_MOTION_MASK | masks.SCROLL_MASK | masks.SMOOTH_SCROLL_MASK |
                        masks.KEY_PRESS_MASK | masks.KEY_RELEASE_MASK | masks.FOCUS_CHANGE_MASK)
        self.connect("draw", self.draw_page)
        self.connect("button-press-event", self.mouse, "down")
        self.connect("button-release-event", self.mouse, "up")
        self.connect("motion-notify-event", self.mouse, "move")
        self.connect("scroll-event", self.scroll)
        self.im = Gtk.IMMulticontext()
        self.im.connect("commit", lambda _, text: self.send("text", text=text))
        self.connect("realize", lambda page: self.im.set_client_window(page.get_window()))
        self.connect("focus-in-event", lambda *_: self.im.focus_in())
        self.connect("focus-out-event", lambda *_: self.im.focus_out())
        self.connect("key-press-event", self.key)
        self.connect("key-release-event", lambda _, event: self.im.filter_keypress(event))

    def display(self, frame):
        if not frame or (self.frame and (self.frame["tab"], self.frame["document"])
                         != (frame["tab"], frame["document"])):
            self.frame = None
            self.pressed = False
            self.im.reset()
            self.last_press = None
        self.frame = frame
        self.queue_draw()

    def bounds(self):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        picture = self.frame["picture"]
        w, h = picture.get_width(), picture.get_height()
        scale = min(width / w, height / h)
        return (width - w * scale) / 2, (height - h * scale) / 2, w * scale, h * scale

    def draw_page(self, _, cr):
        Gtk.render_background(self.get_style_context(), cr, 0, 0,
                              self.get_allocated_width(), self.get_allocated_height())
        if self.frame and "picture" in self.frame:
            x, y, w, h = self.bounds()
            picture = self.frame["picture"]
            cr.translate(x, y)
            cr.scale(w / picture.get_width(), h / picture.get_height())
            Gdk.cairo_set_source_pixbuf(cr, picture, 0, 0)
            cr.paint()
        return False

    def point(self, event, release=False):
        if not self.frame or "picture" not in self.frame:
            return None
        x, y, w, h = self.bounds()
        if w <= 0 or h <= 0:
            return None
        if release or (x <= event.x < x + w and y <= event.y < y + h):
            width, height = self.frame["width"], self.frame["height"]
            return {"x": min(width - 1, max(0, (event.x - x) * width / w)),
                    "y": min(height - 1, max(0, (event.y - y) * height / h))}
        return None

    def mouse(self, _, event, kind):
        if kind != "move" and event.button != 1:
            return False
        if kind == "down" and event.type != Gdk.EventType.BUTTON_PRESS:
            return True
        # An in-page drag can end in a margin. Release at the nearest edge,
        # without sending an unpaired release for presses outside the page.
        if kind == "up" and not self.pressed:
            return False
        point = self.point(event, release=kind == "up")
        if not point:
            return False
        if kind == "down":
            self.grab_focus()
            last = self.last_press
            double = (last and event.time - last[0] < 350
                      and abs(event.x - last[1]) < 5 and abs(event.y - last[2]) < 5)
            self.count = 2 if double else 1
            self.last_press = None if double else (event.time, event.x, event.y)
        if kind != "move":
            self.pressed = kind == "down"
        self.send("mouse", kind=kind, buttons=int(self.pressed), count=self.count, **point)
        return True

    def scroll(self, _, event):
        point = self.point(event)
        if not point:
            return False
        smooth, dx, dy = event.get_scroll_deltas()
        if not smooth:
            direction = Gdk.ScrollDirection
            dx, dy = {direction.UP: (0, -1), direction.DOWN: (0, 1),
                      direction.LEFT: (-1, 0), direction.RIGHT: (1, 0)}.get(event.direction, (0, 0))
        self.send("scroll", dx=dx * 80, dy=dy * 80, **point)
        return True

    def key(self, _, event):
        if self.im.filter_keypress(event):
            return True
        masks = Gdk.ModifierType
        mods = sum(bit for bit, mask in [(1, masks.MOD1_MASK), (2, masks.CONTROL_MASK),
                                         (4, masks.META_MASK | masks.SUPER_MASK), (8, masks.SHIFT_MASK)]
                   if event.state & mask)
        name = Gdk.keyval_name(event.keyval)
        char = Gdk.keyval_to_unicode(event.keyval)
        if name in KEY_NAMES or name in ("Tab", "Escape", "Delete", "Home", "End"):
            self.send("key", key=KEY_NAMES.get(name, name), modifiers=mods)
        elif char >= 32:
            if mods & 7:
                self.send("key", key=chr(char), modifiers=mods)
            else:
                self.send("text", text=chr(char))
        return True


class Workspaces(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="ai.budeul.Browser", flags=Gio.ApplicationFlags.FLAGS_NONE)
        self.window = None
        self.worker = ThreadPoolExecutor(max_workers=1)
        self.busy = False
        self.polling = False
        self.quitting = False
        self.revision = 0
        self.selected = "default"
        self.states = {}
        self.overview = None
        self.preview_worker = ThreadPoolExecutor(max_workers=1)
        self.preview_job = None
        self.copy_timer = None
        self.viewport_sizes = {}
        self.resize_pending = None
        self.focus_new_address = False

    def do_activate(self):
        if self.window:
            self.window.present()
            return
        quit_action = Gio.SimpleAction.new("quit", None)
        quit_action.connect("activate", self.on_close)
        self.add_action(quit_action)
        self.window = Gtk.ApplicationWindow(application=self, title="Budeul Browser — Workspaces")
        self.window.connect("delete-event", self.on_close)
        self.window.connect("key-press-event", self.shortcut)
        self.window.set_default_size(1180, 800)
        self.bridge = None
        self.next_frame = 0
        self.human = False
        self.opened = False
        theme(self.window)
        self.layout = Gtk.Stack(homogeneous=False)
        self.window.add(self.layout)
        self.layout.add_named(self.workspace(), "browser")
        self.window.show_all()
        self.apply([{"profile": "default"}], "default")
        self.action("open")
        GLib.timeout_add(1000, self.refresh)
        GLib.timeout_add(50, self.tick)

    def toggle_overview(self, *_):
        if self.busy:
            return
        if self.overview:
            self.choose(self.selected, reopen=False)
            return
        self.disconnect_page()
        self.overview = Overview(self.choose, self.toggle_overview)
        self.overview.update(self.states, self.selected, status)
        self.overview.expected = self.overview.keys.copy()
        self.layout.add_named(self.overview, "overview")
        self.layout.set_visible_child_name("overview")

        # A slow preview must never block switching, opening a profile or quitting.
        def complete(job):
            if job is self.preview_job and self.overview:
                self.preview_job = None
                if not job.exception():
                    self.overview.accept(job.result())
            return False

        self.preview_job = self.preview_worker.submit(load_previews)
        self.preview_job.add_done_callback(lambda job: GLib.idle_add(complete, job))

    def hide_overview(self):
        if self.overview:
            if self.preview_job:
                self.preview_job.cancel()
                self.preview_job = None
            self.layout.set_visible_child_name("browser")
            self.overview.discard()
            self.overview = None

    def choose(self, name, reopen=True):
        if self.busy:
            return
        if name is None and reopen:
            self.on_create(None)
            return
        self.hide_overview()
        self.show_profile(name)
        if reopen and name and not self.opened:
            self.action("open")

    def workspace(self):
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        header = styled(Gtk.Box(spacing=8), "top")
        tools = Gtk.Box(spacing=8, margin_start=12, margin_end=12, margin_top=8, margin_bottom=6)
        header.pack_start(tools, True, True, 0)
        self.spaces = styled(Gtk.Button(), "spaces")
        self.spaces.set_tooltip_text("Workspaces (Ctrl+1) · Switch profile (Alt+S)")
        self.spaces.get_accessible().set_name("Workspaces")
        self.spaces.connect("clicked", self.toggle_overview)
        profile = Gtk.Box(spacing=8)
        profile.add(symbol("view-grid", 18))
        self.title = label("", "heading", clipped=True)
        self.title.set_max_width_chars(16)
        self.title.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
        profile.add(self.title)
        self.requests = label("", "requests")
        self.requests.set_xalign(0.5)
        self.requests.set_valign(Gtk.Align.CENTER)
        profile.add(self.requests)
        self.spaces.add(profile)
        tools.add(self.spaces)
        self.tabs = Gtk.Box(spacing=5)
        self.tab_scroll = Gtk.ScrolledWindow()
        self.tab_scroll.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.NEVER)
        self.tab_scroll.set_propagate_natural_width(True)
        self.tab_scroll.add(self.tabs)
        self.tab_data = None
        self.bar = Gtk.Box(spacing=4)
        self.bar.pack_start(self.tab_scroll, False, True, 0)
        self.bar.add(icon_button("list-add-symbolic", "New tab (Ctrl+T)", lambda _: self.send("new")))
        tools.pack_start(self.bar, True, True, 0)
        self.status_line = styled(Gtk.Box(spacing=6), "control-state")
        self.icon = Gtk.Image()
        self.status = label("", "small", clipped=True)
        self.status.set_max_width_chars(22)
        self.status_line.add(self.icon)
        self.status_line.add(self.status)
        tools.add(self.status_line)
        self.open = styled(button("Open Browser", lambda _: self.action("open")), "primary")
        self.take = styled(button("Take Control", lambda _: self.action("release" if self.human else "take")), "primary")
        tools.add(self.open)
        tools.add(self.take)
        self.more = Gtk.MenuButton()
        self.more.set_image(symbol("view-more-horizontal", 20))
        self.more.get_accessible().set_name("Workspace menu")
        self.more.set_tooltip_text("Workspace menu")
        menu = Gtk.Menu()
        self.create = Gtk.MenuItem(label="New Profile…")
        self.create.connect("activate", self.on_create)
        menu.add(self.create)
        self.copy = Gtk.MenuItem(label="Copy MCP Command")
        self.copy.connect("activate", self.on_copy)
        menu.add(self.copy)
        menu.add(Gtk.SeparatorMenuItem())
        self.close = Gtk.MenuItem(label="Close Browser")
        self.close.connect("activate", lambda _: self.action("quit"))
        menu.add(self.close)
        menu.show_all()
        self.more.set_popup(menu)
        tools.add(self.more)
        column.add(header)

        nav_row = styled(Gtk.Box(), "top", "nav")
        self.nav = Gtk.Box(spacing=3, margin_start=12, margin_end=12,
                           margin_top=2, margin_bottom=8)
        for name, tip, op in (("go-previous", "Back", "back"), ("go-next", "Forward", "forward"),
                              ("view-refresh", "Reload (Ctrl+R)", "reload")):
            self.nav.add(icon_button(name + "-symbolic", tip, lambda _, op=op: self.send(op)))
        self.address = Gtk.Entry()
        self.address.set_margin_start(5)
        self.address.get_accessible().set_name("Address")
        self.address.set_tooltip_text("Enter a web address (Ctrl+L)")
        self.address.set_placeholder_text("Enter a web address")
        self.address.connect("activate", self.navigate)
        self.nav.pack_start(self.address, True, True, 0)
        nav_row.pack_start(self.nav, True, True, 0)
        column.add(nav_row)

        # A long help request must remain readable without resizing the window.
        self.message = label()
        self.message.set_line_wrap(True)
        self.message.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        self.message.set_width_chars(1)
        self.message.set_max_width_chars(48)
        self.message.set_selectable(True)
        self.message_scroll = scrolled(self.message)
        self.message_scroll.set_propagate_natural_height(True)
        self.message_scroll.set_max_content_height(78)
        self.notice = Gtk.InfoBar()
        self.notice.get_content_area().pack_start(self.message_scroll, True, True, 0)
        column.add(self.notice)

        viewport = Gtk.Overlay()
        self.page = Page(self.send)
        viewport.add(self.page)
        self.empty = label("", "dim-label", clipped=True)
        self.empty.set_xalign(0.5)
        viewport.add_overlay(self.empty)
        self.content = Gtk.Stack()
        self.content.add_named(viewport, "page")
        self.start = Start(self)
        self.content.add_named(self.start, "start")
        self.site = SiteDialog(self.reply)
        self.content.add_named(self.site, "dialog")
        column.pack_start(self.content, True, True, 0)
        return column

    def submit(self, work, done):
        # A poll queued before an action must never undo the newer state.
        revision = self.revision

        def complete(future):
            if revision == self.revision:
                try:
                    value, error = future.result(), None
                except Exception as exc:
                    value, error = None, str(exc)
                done(value, error)
            return False

        self.worker.submit(work).add_done_callback(lambda future: GLib.idle_add(complete, future))

    def refresh(self):
        if self.busy or self.polling:
            return True
        self.polling = True

        def update(items, error):
            self.polling = False
            if error or items != list(self.states.values()):
                self.apply(items, self.selected, error)

        self.submit(lambda: invoke("workspaces"), update)
        return True

    def apply(self, items, selected, error=None):
        if error:
            # Clear stale data and disable actions until the next successful poll.
            items = [{"profile": name, "error": error} for name in self.states or [selected or "default"]]
        self.states = {item["profile"]: item for item in items}
        live_tabs = {(name, tab["id"]) for name, item in self.states.items()
                     for tab in item.get("tabs", [])}
        for key in self.viewport_sizes.keys() - live_tabs:
            del self.viewport_sizes[key]
        if selected not in self.states:
            selected = "default" if "default" in self.states else next(iter(self.states), None)
        if self.overview:
            self.selected = selected
            self.overview.update(self.states, selected, status)
        else:
            self.show_profile(selected)

    def show_profile(self, profile):
        if self.selected != profile:
            self.disconnect_page()
            self.tab_scroll.get_hadjustment().set_value(0)
            if self.copy_timer:
                GLib.source_remove(self.copy_timer)
                self.restore_copy()
        self.selected = profile
        state = self.states.get(profile, {})
        error = state.get("error")
        self.opened = state.get("open", False) and not error
        human = self.opened and state.get("control") == "human"
        if not self.opened or self.human != human:
            self.disconnect_page()
        self.human = human
        self.title.set_text(profile or "Workspaces")
        requests = sum(name != profile and row.get("control") == "help_requested"
                       for name, row in self.states.items())
        self.requests.set_visible(requests > 0)
        self.requests.set_text(str(requests))
        hint = f", {requests} other profile{'s need' if requests != 1 else ' needs'} help" if requests else ""
        self.spaces.get_accessible().set_name(f"Workspaces, {profile or 'none'}{hint}")
        self.spaces.set_tooltip_text(f"Workspaces (Ctrl+1){hint} · Switch profile (Alt+S)")
        icon, description = status(state)
        self.icon.set_from_icon_name(icon, Gtk.IconSize.MENU)
        self.status.set_text(description if profile else "No profile selected")
        style = self.status_line.get_style_context()
        for control in ("human", "help_requested"):
            if state.get("control") == control:
                style.add_class(control)
            else:
                style.remove_class(control)
        message = error or state.get("help") or ""
        if self.message.get_text() != message:
            self.message.set_text(message)
            self.message_scroll.get_vadjustment().set_value(0)
        self.notice.set_message_type(Gtk.MessageType.ERROR if error else Gtk.MessageType.WARNING)
        self.notice.set_visible(bool(message))
        self.spaces.set_sensitive(True)
        self.more.set_sensitive(True)
        self.create.set_sensitive(True)
        usable = bool(profile and not error)
        self.open.set_visible(not self.opened)
        self.open.set_sensitive(usable)
        self.close.set_visible(self.opened)
        self.close.set_sensitive(self.opened)
        self.take.set_visible(self.opened)
        self.take.set_label("Return to Agent" if self.human else "Take Control")
        self.take.set_sensitive(self.opened and state.get("control") in STATES)

        self.show_tabs(state.get("tabs", []))
        self.nav.set_visible(self.opened)
        if not self.page.frame and not self.site.current:
            self.empty.set_text("Page unavailable" if error else
                                "Loading page…" if self.opened else "Open the browser to view this workspace.")
            self.empty.show()
        self.tick()
        self.copy.set_sensitive(usable)

    def show_tabs(self, tabs):
        if tabs == self.tab_data:
            return
        self.tab_data = tabs
        for child in self.tabs.get_children():
            self.tabs.remove(child)
        for tab in tabs:
            target = tab["id"]
            box = styled(Gtk.Box(), "tab")
            title = tab["title"].strip() or "Untitled tab"
            tab_button = Gtk.Button()
            name = label(title, clipped=True)
            name.set_max_width_chars(24)
            name.set_width_chars(18)
            name.set_margin_start(8)
            tab_button.add(name)
            tab_button.get_accessible().set_name(f"Active tab, {title}" if tab["active"] else title)
            tab_button.set_tooltip_text(title)
            tab_button.connect("clicked", lambda _, target=target: self.send("focus", target=target))
            if tab["active"]:
                styled(box, "active-tab")
                box.connect("size-allocate", self.reveal_active_tab)
            box.add(tab_button)
            tip = "Close tab (Ctrl+W)" if tab["active"] else "Close tab"
            box.add(icon_button("window-close-symbolic", tip,
                                lambda _, target=target: self.send("close", target=target)))
            self.tabs.add(box)
        self.tabs.show_all()

    def reveal_active_tab(self, box, _):
        # The viewport's adjustment is updated after its children have been laid out.
        def reveal():
            if box.get_mapped():
                bounds = box.get_allocation()
                self.tab_scroll.get_hadjustment().clamp_page(bounds.x, bounds.x + bounds.width)
            return False
        GLib.idle_add(reveal)

    def disconnect_page(self):
        if self.bridge:
            self.bridge.close()
            self.bridge = None
        self.clear_dialog()
        self.content.set_visible_child_name("page")
        self.frame_retries = 0
        self.page.display(None)
        self.address.set_text("")
        self.next_frame = 0
        self.switching = False
        self.focus_new_address = False
        self.resize_pending = None
        self.interactive(False)

    def interactive(self, enabled):
        self.bar.set_sensitive(enabled)
        self.nav.set_sensitive(enabled)
        self.page.set_sensitive(enabled)

    def clear_dialog(self):
        if self.site.current:
            self.site.clear()
            self.content.set_visible_child_name("page")

    def reply(self, accept):
        if not self.human or self.busy or self.switching or not self.bridge or not self.site.current:
            return
        tab, document, identifier = self.site.current
        message = {"op": "dialog", "tab": tab, "document": document,
                   "id": identifier, "accept": accept}
        if accept and self.site.prompt.get_visible():
            message["text"] = self.site.prompt.get_text()
        self.switching = True
        self.site.buttons.set_sensitive(False)
        self.site.prompt.set_sensitive(False)
        self.bridge.request(message)

    def resize_page(self, now):
        # GTK allocations are in logical pixels. The returned viewport can be a
        # scrollbar narrower than requested, so compare requests, not screenshots.
        frame = self.page.frame
        if not self.human or not frame or not self.page.get_mapped():
            self.resize_pending = None
            return
        width = min(2560, max(360, self.page.get_allocated_width()))
        height = min(1600, max(240, self.page.get_allocated_height()))
        key = (self.selected, frame["tab"])
        size = (frame["document"], width, height)
        if self.viewport_sizes.get(key) == size:
            self.resize_pending = None
        elif not self.resize_pending or self.resize_pending[:2] != (key, size):
            self.resize_pending = (key, size, now + 0.15)
        elif now >= self.resize_pending[2] and not self.bridge.running and not self.page.pressed:
            # Never queue a resize behind navigation or input destined for another tab.
            self.resize_pending = None
            self.send("resize", width=width, height=height)

    def tick(self):
        if (self.overview or self.busy or not self.opened or self.switching
                or not self.window.get_mapped()
                or self.window.get_window().get_state() & Gdk.WindowState.ICONIFIED):
            self.resize_pending = None
            return True
        now = time.monotonic()
        if self.bridge:
            self.resize_page(now)
        if now < self.next_frame:
            return True
        if not self.bridge:
            try:
                self.bridge = Bridge(self.selected, self.receive)
            except OSError:
                self.empty.set_text("Cannot connect to the browser")
                self.next_frame = time.monotonic() + 1
                return True
        if not self.bridge.fetching:
            on_start = self.page.frame and self.page.frame.get("start")
            self.next_frame = time.monotonic() + (0.1 if self.human and not on_start else 0.5)
            request = {"op": "frame"}
            if self.page.frame and self.page.frame.get("token"):
                request["previous"] = self.page.frame["token"]
            self.bridge.request(request)
        return True

    def receive(self, request, result):
        if self.busy:
            return
        if not result or "error" in result:
            message = result.get("error") if result else "Connection interrupted"
            if (request["op"] == "frame" and result and self.frame_retries < 3
                    and (result.get("code") == "busy" or message in ("the active page changed", "no active tab"))):
                # A navigation raced the capture. Wait for its first frame on the same pipe.
                self.frame_retries += 1
                self.next_frame = time.monotonic() + 0.05 * self.frame_retries
                return
            self.disconnect_page()
            self.empty.set_text(message)
            self.empty.show()
            self.next_frame = time.monotonic() + 0.5
            self.refresh()
            return
        if request["op"] != "frame":
            if request["op"] == "resize":
                self.viewport_sizes[self.selected, request["tab"]] = (
                    request["document"], request["width"], request["height"])
            if request["op"] in ("new", "close", "focus", "dialog"):
                # Do not address the old tab between an acknowledged switch
                # and the first frame from its replacement.
                self.switching = False
                self.focus_new_address = request["op"] == "new"
                self.resize_pending = None
                self.clear_dialog()
                self.content.set_visible_child_name("page")
                self.page.display(None)
                self.address.set_text("")
                self.interactive(False)
            if request["op"] in ("new", "close", "focus", "navigate", "back", "forward", "reload"):
                self.refresh()
            # Coalesce a burst of keys into one prompt repaint behind all queued input.
            if request.get("kind") != "move":
                self.next_frame = 0
                self.tick()
            return
        self.frame_retries = 0
        if self.switching or result.get("unchanged"):
            return
        if "dialog" in result:
            if not self.site.current:
                self.page.display(None)
                self.interactive(False)
                self.content.set_visible_child_name("dialog")
            if self.address.get_text() != result["url"]:
                self.address.set_text(result["url"])
                self.address.set_position(0)
            self.site.present(result, self.human)
            return
        self.clear_dialog()
        start = result.get("start", False)
        if start and self.page.frame == result:
            return
        changed = (not self.page.frame or self.page.frame["tab"] != result["tab"]
                   or start != (self.content.get_visible_child_name() == "start"))
        self.content.set_visible_child_name("start" if start else "page")
        if start:
            self.start.update(self.human)
        self.page.display(result)
        self.empty.hide()
        self.interactive(self.human and not self.switching)
        if changed or not self.address.has_focus():
            address = "" if start else result["url"]
            if self.address.get_text() != address:
                self.address.set_text(address)
                self.address.set_position(0)
        if changed and self.human:
            if self.focus_new_address or start:
                self.focus_address()
            else:
                self.page.grab_focus()
        self.focus_new_address = False

    def send(self, op, **fields):
        if not self.human or self.busy or self.switching or not self.bridge or not self.page.frame:
            return
        self.bridge.request({"op": op, "tab": self.page.frame["tab"],
                             "document": self.page.frame["document"], **fields})
        if op in ("new", "close", "focus"):
            self.switching = True
            self.interactive(False)
        if op in ("new", "close", "focus", "navigate", "back", "forward", "reload"):
            self.resize_pending = None
            self.page.grab_focus()

    def focus_address(self):
        self.address.grab_focus()
        self.address.select_region(0, -1)

    def shortcut(self, _, event):
        mods = event.state & Gtk.accelerator_get_default_mod_mask()
        key = Gdk.keyval_to_lower(event.keyval)
        if mods == Gdk.ModifierType.CONTROL_MASK and key in (Gdk.KEY_1, Gdk.KEY_KP_1):
            self.toggle_overview()
            return True
        if self.overview and key == Gdk.KEY_Escape:
            self.toggle_overview()
            return True
        if mods == Gdk.ModifierType.MOD1_MASK:
            # A non-Latin input group can give the S key a different symbol.
            keymap = Gdk.Keymap.get_for_display(self.window.get_display())
            base = keymap.translate_keyboard_state(event.hardware_keycode, Gdk.ModifierType(0), 0)
            if key != Gdk.KEY_s and (not base[0] or base[1] != Gdk.KEY_s):
                return False
            opened = [name for name, item in self.states.items()
                      if item.get("open") and not item.get("error")]
            if opened and not self.busy:
                index = opened.index(self.selected) + 1 if self.selected in opened else 0
                self.choose(opened[index % len(opened)])
            return True
        if mods != Gdk.ModifierType.CONTROL_MASK or not self.page.is_sensitive():
            return False
        if key == Gdk.KEY_l:
            self.focus_address()
        elif key == Gdk.KEY_t:
            self.send("new")
        elif key == Gdk.KEY_w:
            self.send("close", target=self.page.frame["tab"])
        elif key == Gdk.KEY_r:
            self.send("reload")
        elif key == Gdk.KEY_v and self.page.has_focus():
            bridge, tab, document = self.bridge, self.page.frame["tab"], self.page.frame["document"]

            def paste(_, text, __):
                if (text and self.bridge is bridge and self.page.frame
                        and self.page.frame["tab"] == tab and self.page.frame["document"] == document
                        and self.page.has_focus()):
                    self.send("text", text=text)

            Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).request_text(paste, None)
        else:
            return False
        return True

    def navigate(self, entry):
        url = entry.get_text().strip()
        if url:
            if "://" not in url and url != "about:blank":
                url = "https://" + url
            self.send("navigate", url=url)

    def on_copy(self, _):
        clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        clipboard.set_text(f"budeul-browser --profile {self.selected} mcp", -1)
        clipboard.store()
        self.copy.set_label("Copied")
        self.start.copy.set_label("Copied")
        if self.copy_timer:
            GLib.source_remove(self.copy_timer)
        self.copy_timer = GLib.timeout_add(1600, self.restore_copy)

    def restore_copy(self):
        self.copy.set_label("Copy MCP Command")
        self.start.copy.set_label("Copy MCP Command")
        self.copy_timer = None
        return False

    def begin(self, message, drain=False):
        self.hide_overview()
        self.revision += 1
        self.polling = False
        self.busy = True
        if drain:
            self.interactive(False)
        else:
            self.disconnect_page()
        for widget in (self.spaces, self.more, self.create, self.open, self.take, self.close, self.copy):
            widget.set_sensitive(False)
        self.icon.set_from_icon_name("content-loading-symbolic", Gtk.IconSize.MENU)
        self.status.set_text(message)

    def action(self, action, create=None):
        if self.busy or self.quitting:
            return
        previous = self.selected
        profile = create if create is not None else previous
        if not profile or (create is None and self.states[profile].get("error")):
            return
        messages = {"open": "Opening", "quit": "Closing"}
        drain = action == "release" and self.bridge and self.bridge.running
        self.begin(f"{messages.get(action, 'Updating')} {profile}…", drain)

        def perform():
            selected = previous
            failure = None
            try:
                if create is not None:
                    invoke("create", profile)
                selected = profile
                invoke(action, profile)
            except (OSError, ValueError, RuntimeError) as exc:
                failure = str(exc)
            return invoke("workspaces"), selected, failure

        def finish(result, error):
            self.busy = False
            if error:
                self.apply(None, previous, error)
            else:
                items, selected, failure = result
                self.apply(items, selected)
                if failure:
                    self.alert(failure)

        if drain:
            # Stop collecting events now, but deliver the person's last queued keys
            # before the daemon hands the browser back to the agent.
            def after_input():
                self.disconnect_page()
                self.submit(perform, finish)
            self.bridge.when_idle = after_input
        else:
            self.submit(perform, finish)

    def alert(self, message):
        dialog = Gtk.MessageDialog(transient_for=self.window, modal=True, message_type=Gtk.MessageType.ERROR,
                                   buttons=Gtk.ButtonsType.CLOSE, text="Budeul Browser")
        dialog.format_secondary_text(message)
        dialog.run()
        dialog.destroy()

    def on_create(self, _):
        dialog = Gtk.Dialog(title="New Profile", transient_for=self.window, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Create and Open", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        dialog.set_response_sensitive(Gtk.ResponseType.OK, False)
        content = dialog.get_content_area()
        content.set_border_width(16)
        content.set_spacing(8)
        content.add(label("Profile ID", "heading"))
        field = Gtk.Entry()
        field.get_accessible().set_name("Profile ID")
        field.set_placeholder_text("e.g. work")
        field.set_activates_default(True)
        field.connect("changed", lambda entry: dialog.set_response_sensitive(
            Gtk.ResponseType.OK, bool(re.fullmatch("[a-z0-9][a-z0-9_-]{0,39}", entry.get_text()))))
        content.add(field)
        content.add(label("Use 1–40 lowercase letters, digits, hyphens or underscores.\n"
                          "Start with a letter or digit.", "small", "dim-label"))
        dialog.show_all()
        result = dialog.run()
        profile = field.get_text()
        dialog.destroy()
        if result == Gtk.ResponseType.OK:
            self.action("open", create=profile)

    def on_close(self, *_):
        if self.quitting:
            return True
        self.quitting = True
        self.begin("Closing browser windows…")

        def finish(_, error):
            if error:
                self.quitting = False
                self.busy = False
                self.apply(None, self.selected, error)
                self.refresh()
                self.alert(error)
            else:
                self.window.destroy()
                self.quit()

        self.submit(lambda: invoke("quit-all"), finish)
        return True


if __name__ == "__main__":
    GLib.set_prgname("ai.budeul.Browser")
    Gdk.set_program_class("ai.budeul.Browser")
    raise SystemExit(Workspaces().run())
