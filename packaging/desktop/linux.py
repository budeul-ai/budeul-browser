#!/usr/bin/python3
"""Ubuntu Desktop workspaces. Only the installed Rust helper talks to browsers."""
import json
import re
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk, Pango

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


def label(text="", *styles, clipped=False):
    widget = Gtk.Label(label=text, xalign=0)
    for style in styles:
        widget.get_style_context().add_class(style)
    if clipped:
        widget.set_single_line_mode(True)
        widget.set_ellipsize(Pango.EllipsizeMode.END)
    return widget


def button(text, callback):
    widget = Gtk.Button(label=text)
    widget.connect("clicked", callback)
    return widget


def scrolled(child):
    scroll = Gtk.ScrolledWindow()
    scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
    scroll.add(child)
    return scroll


class ProfileRow(Gtk.ListBoxRow):
    def __init__(self, profile):
        super().__init__()
        self.profile = profile
        row = Gtk.Box(spacing=10)
        row.set_border_width(10)
        self.add(row)
        self.icon = Gtk.Image()
        row.add(self.icon)
        info = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        row.pack_start(info, True, True, 0)
        name = label(profile, "heading", clipped=True)
        name.set_max_width_chars(17)
        name.set_tooltip_text(profile)
        info.add(name)
        self.detail = label("", "small")
        info.add(self.detail)
        self.show_all()

    def update(self, state):
        icon, text = status(state)
        self.icon.set_from_icon_name(icon, Gtk.IconSize.BUTTON)
        style = self.detail.get_style_context()
        if state.get("error") or state.get("control") == "help_requested":
            style.add_class("heading")
        else:
            style.remove_class("heading")
        self.detail.set_text(text)
        self.get_accessible().set_name(f"{self.profile}, {text}")


class TabRow(Gtk.ListBoxRow):
    def __init__(self):
        super().__init__()
        self.set_activatable(False)
        self.set_selectable(False)
        row = Gtk.Box(spacing=12)
        row.set_border_width(8)
        self.add(row)
        self.number = label("", "dim-label", "mono")
        row.add(self.number)
        self.title = label(clipped=True)
        row.pack_start(self.title, True, True, 0)
        self.active = label("Active", "small", "heading")
        row.add(self.active)
        self.show_all()

    def update(self, tab):
        title = tab["title"].strip() or "Untitled tab"
        self.number.set_text(tab["id"])
        self.title.set_text(title)
        self.title.set_tooltip_text(title)
        self.active.set_visible(tab["active"])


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
        self.rows = {}
        self.copy_timer = None

    def do_activate(self):
        if self.window:
            self.window.present()
            return
        quit_action = Gio.SimpleAction.new("quit", None)
        quit_action.connect("activate", self.on_close)
        self.add_action(quit_action)
        self.window = Gtk.ApplicationWindow(application=self, title="Budeul Browser — Workspaces")
        self.window.connect("delete-event", self.on_close)
        self.window.set_default_size(740, 450)
        styles = Gtk.CssProvider()
        styles.load_from_data(b"""
            .workspace-title { font-weight: bold; font-size: 1.35em; }
            .heading { font-weight: bold; }
            .small { font-size: 0.9em; }
            .mono { font-family: monospace; font-size: 0.9em; }
        """)
        Gtk.StyleContext.add_provider_for_screen(
            self.window.get_screen(), styles, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        layout = Gtk.Box()
        self.window.add(layout)
        layout.add(self.sidebar())
        layout.add(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))
        layout.pack_start(self.workspace(), True, True, 0)
        self.window.show_all()
        self.apply([{"profile": "default"}], "default")
        self.action("open")
        GLib.timeout_add(1500, self.refresh)

    def sidebar(self):
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        column.set_size_request(200, -1)
        heading = label("Profiles", "heading")
        heading.set_margin_start(16)
        heading.set_margin_top(18)
        heading.set_margin_bottom(12)
        column.add(heading)
        self.profiles = Gtk.ListBox()
        self.profiles.get_style_context().add_class("sidebar")
        self.profiles.get_accessible().set_name("Profiles")
        self.profiles.set_selection_mode(Gtk.SelectionMode.BROWSE)
        self.on_select = self.profiles.connect("row-selected", self.selection_changed)
        column.pack_start(scrolled(self.profiles), True, True, 0)
        self.create = button("New Profile…", self.on_create)
        footer = Gtk.Box()
        footer.set_border_width(12)
        footer.pack_start(self.create, True, True, 0)
        column.add(footer)
        return column

    def workspace(self):
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        column.set_border_width(20)
        header = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.title = label("", "workspace-title", clipped=True)
        self.title.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
        header.add(self.title)
        status_line = Gtk.Box(spacing=6)
        self.icon = Gtk.Image()
        self.status = label("", clipped=True)
        status_line.add(self.icon)
        status_line.pack_start(self.status, True, True, 0)
        header.add(status_line)
        column.add(header)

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

        actions = Gtk.Box(spacing=8)
        self.open = button("Open Browser", lambda _: self.action("focus" if self.opened else "open"))
        self.take = button("Take Control", lambda _: self.action("release" if self.human else "take"))
        self.close = button("Close Browser", lambda _: self.action("quit"))
        actions.add(self.open)
        actions.add(self.take)
        actions.pack_end(self.close, False, False, 0)
        column.add(actions)

        self.tab_heading = label("Open tabs", "heading")
        self.tab_heading.set_margin_top(6)
        column.add(self.tab_heading)
        self.tabs = Gtk.ListBox()
        self.tabs.set_selection_mode(Gtk.SelectionMode.NONE)
        self.tabs.get_accessible().set_name("Open tabs")
        self.empty = label("", "dim-label")
        self.empty.set_xalign(0.5)
        self.tabs.set_placeholder(self.empty)
        self.tab_scroll = scrolled(self.tabs)
        self.tab_scroll.set_shadow_type(Gtk.ShadowType.IN)
        column.pack_start(self.tab_scroll, True, True, 0)

        footer = Gtk.Box(spacing=10)
        self.command = label("", "mono", clipped=True)
        self.command.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
        self.command.set_selectable(True)
        self.copy = button("Copy MCP Command", self.on_copy)
        footer.pack_start(self.command, True, True, 0)
        footer.add(self.copy)
        column.add(footer)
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
        # Reuse rows so a background refresh preserves keyboard focus and scroll.
        self.profiles.handler_block(self.on_select)
        for name in self.rows.keys() - self.states.keys():
            self.profiles.remove(self.rows.pop(name))
        for index, (name, state) in enumerate(self.states.items()):
            if name not in self.rows:
                self.rows[name] = ProfileRow(name)
                self.profiles.insert(self.rows[name], index)
            self.rows[name].update(state)
        if selected not in self.states:
            selected = "default" if "default" in self.states else next(iter(self.states), None)
        row = self.rows.get(selected)
        if row and self.profiles.get_selected_row() != row:
            self.profiles.select_row(row)
        self.profiles.handler_unblock(self.on_select)
        self.show_profile(selected)

    def selection_changed(self, _, row):
        if row and not self.busy:
            self.show_profile(row.profile)

    def show_profile(self, profile):
        if self.selected != profile:
            self.tab_scroll.get_vadjustment().set_value(0)
            if self.copy_timer:
                GLib.source_remove(self.copy_timer)
                self.restore_copy()
        self.selected = profile
        state = self.states.get(profile, {})
        error = state.get("error")
        self.opened = state.get("open", False)
        self.human = state.get("control") == "human"
        self.title.set_text(f"Workspace · {profile}" if profile else "No profiles")
        self.title.set_tooltip_text(profile)
        icon, description = status(state)
        self.icon.set_from_icon_name(icon, Gtk.IconSize.MENU)
        self.status.set_text(description if profile else "Create a profile to get started.")
        message = error or state.get("help") or ""
        if self.message.get_text() != message:
            self.message.set_text(message)
            self.message_scroll.get_vadjustment().set_value(0)
        self.notice.set_message_type(Gtk.MessageType.ERROR if error else Gtk.MessageType.WARNING)
        self.notice.set_visible(bool(message))
        self.profiles.set_sensitive(True)
        self.create.set_sensitive(True)
        usable = bool(profile and not error)
        self.open.set_label("Show Browser" if self.opened else "Open Browser")
        self.open.set_sensitive(usable)
        self.close.set_sensitive(usable and self.opened)
        self.take.set_label("Return to Agent" if self.human else "Take Control")
        self.take.set_sensitive(usable and self.opened and state.get("control") in STATES)
        for widget in (self.open, self.take):
            widget.get_style_context().remove_class("suggested-action")
        primary = self.take if self.human or state.get("control") == "help_requested" else self.open
        primary.get_style_context().add_class("suggested-action")

        tabs = state.get("tabs", [])
        self.tab_heading.set_text(f"Open tabs ({len(tabs)})" if tabs else "Open tabs")
        self.empty.set_text("Tabs unavailable" if error else
                            "No open tabs" if self.opened else "Open the browser to see its tabs.")
        rows = self.tabs.get_children()
        for row in rows[len(tabs):]:
            self.tabs.remove(row)
        for index, tab in enumerate(tabs):
            if index == len(rows):
                rows.append(TabRow())
                self.tabs.add(rows[-1])
            rows[index].update(tab)
        command = f"budeul-browser --profile {profile} mcp" if profile else ""
        if self.command.get_text() != command:
            self.command.set_text(command)
            self.command.set_tooltip_text(command)
        self.copy.set_sensitive(usable)

    def on_copy(self, _):
        clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        clipboard.set_text(self.command.get_text(), -1)
        clipboard.store()
        self.copy.set_label("Copied")
        if self.copy_timer:
            GLib.source_remove(self.copy_timer)
        self.copy_timer = GLib.timeout_add(1600, self.restore_copy)

    def restore_copy(self):
        self.copy.set_label("Copy MCP Command")
        self.copy_timer = None
        return False

    def begin(self, message):
        self.revision += 1
        self.polling = False
        self.busy = True
        for widget in (self.profiles, self.create, self.open, self.take, self.close, self.copy):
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
        messages = {"open": "Opening", "focus": "Showing", "quit": "Closing"}
        self.begin(f"{messages.get(action, 'Updating')} {profile}…")

        def perform():
            selected = previous
            failure = None
            try:
                if create is not None:
                    invoke("create", profile)
                selected = profile
                invoke(action, profile)
                if action == "take":
                    invoke("focus", profile)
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
