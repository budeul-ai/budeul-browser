#!/usr/bin/python3
"""The Ubuntu Desktop profile window. All browser operations use the installed Rust helper."""
import json
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk

HELPER = Path(__file__).resolve().with_name("nodeul-browser-desktop")


def invoke(*args):
    process = subprocess.run([HELPER, *args], capture_output=True, text=True, check=False)
    if process.returncode:
        raise RuntimeError(process.stderr.strip() or "Browser operation failed")
    return json.loads(process.stdout)


class Profiles(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="ai.nodeul.Browser", flags=Gio.ApplicationFlags.FLAGS_NONE)
        self.window = None
        self.worker = ThreadPoolExecutor(max_workers=1)
        self.busy = False
        self.polling = False
        self.quitting = False
        self.human = False

    def do_activate(self):
        if self.window:
            self.window.present()
            return
        quit_action = Gio.SimpleAction.new("quit", None)
        quit_action.connect("activate", lambda *_: self.on_close())
        self.add_action(quit_action)
        self.window = Gtk.ApplicationWindow(application=self, title="Nodeul Browser — Profiles")
        self.window.connect("delete-event", self.on_close)
        self.window.set_border_width(18)
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        self.window.add(column)
        row = Gtk.Box(spacing=8)
        column.add(row)
        row.add(Gtk.Label(label="Profile"))
        self.select = Gtk.ComboBoxText()
        self.select.append_text("default")
        self.select.set_active(0)
        row.add(self.select)
        self.add = self.button(row, "New Profile…", self.on_create)
        self.status = Gtk.Label(xalign=0)
        self.status.set_line_wrap(True)
        self.status.set_max_width_chars(50)
        column.add(self.status)
        actions = Gtk.Box(spacing=8)
        column.add(actions)
        self.open = self.button(actions, "Open Browser", lambda _: self.action("open"))
        self.take = self.button(actions, "Take Control", lambda _: self.action("release" if self.human else "take"))
        self.close = self.button(actions, "Close Browser", lambda _: self.action("quit"))
        self.select.connect("changed", lambda _: self.selection_changed())
        self.window.show_all()
        self.action("open", "default")
        GLib.timeout_add(1500, self.refresh)

    @staticmethod
    def button(row, label, callback):
        button = Gtk.Button(label=label)
        button.connect("clicked", callback)
        row.add(button)
        return button

    def submit(self, work, done):
        def finished(future):
            try:
                value, err = future.result(), None
            except Exception as exc:
                value, err = None, str(exc)
            GLib.idle_add(done, value, err)
        self.worker.submit(work).add_done_callback(finished)

    def enable(self, idle, opened=False):
        for widget in (self.select, self.add, self.open):
            widget.set_sensitive(idle)
        for widget in (self.take, self.close):
            widget.set_sensitive(idle and opened)

    def alert(self, message):
        dialog = Gtk.MessageDialog(transient_for=self.window, modal=True, message_type=Gtk.MessageType.ERROR,
                                   buttons=Gtk.ButtonsType.CLOSE, text="Nodeul Browser")
        dialog.format_secondary_text(message)
        dialog.run()
        dialog.destroy()

    def selection_changed(self):
        if not self.busy and not self.quitting:
            self.enable(True)
            self.status.set_text("Reading profile…")
            self.refresh()

    def refresh(self):
        profile = self.select.get_active_text()
        if self.busy or self.polling or self.quitting or not profile:
            return True
        self.polling = True

        def update(state, error):
            self.polling = False
            if self.busy or self.quitting or profile != self.select.get_active_text():
                return False
            state = state or {}
            opened = state.get("open", False)
            owner = state.get("control")
            self.human = owner == "human"
            self.take.set_label("Return to Agent" if self.human else "Take Control")
            label = {"human": "You’re in control", "help_requested": "Agent requested help",
                     "paused": "Agent paused", "agent": "Agent in control"}.get(owner, "Browser closed")
            if state.get("help"):
                label += " — " + state["help"]
            self.status.set_text(error or label)
            self.enable(True, opened)
            return False

        self.submit(lambda: invoke("state", profile), update)
        return True

    def action(self, action, profile=None, create=False):
        if self.busy or self.quitting:
            return
        profile = profile if profile is not None else self.select.get_active_text()
        self.busy = True
        self.enable(False)
        self.status.set_text(f"Opening {profile}…" if action == "open" else f"Updating {profile}…")

        previous = self.select.get_active_text()

        def perform():
            selected = previous
            errors = []
            try:
                if create:
                    invoke("create", profile)
                selected = profile
                invoke(action, profile)
            except (OSError, ValueError, RuntimeError) as exc:
                errors.append(str(exc))
            try:
                profiles = invoke("list")
            except (OSError, ValueError, RuntimeError) as exc:
                errors.append(str(exc))
                profiles = []
            return profiles, selected, "\n".join(errors)

        def finish(result, error):
            if result:
                profiles, selected, error = result
                if profiles:
                    self.select.remove_all()
                    for name in profiles:
                        self.select.append_text(name)
                    self.select.set_active(profiles.index(selected) if selected in profiles else 0)
            self.busy = False
            if not self.quitting:
                self.enable(True)
                if error:
                    self.alert(error)
                self.refresh()
            return False

        self.submit(perform, finish)

    def on_create(self, _):
        dialog = Gtk.Dialog(title="Create a browser profile", transient_for=self.window, modal=True)
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Create and Open", Gtk.ResponseType.OK)
        field = Gtk.Entry()
        field.set_placeholder_text("Profile ID, e.g. work")
        field.set_activates_default(True)
        dialog.set_default_response(Gtk.ResponseType.OK)
        dialog.get_content_area().add(field)
        dialog.show_all()
        result = dialog.run()
        profile = field.get_text()
        dialog.destroy()
        if result == Gtk.ResponseType.OK:
            self.action("open", profile, create=True)

    def on_close(self, *_):
        if self.quitting:
            return True
        self.quitting = True
        self.enable(False)
        self.status.set_text("Closing browser windows…")

        def finish(_, error):
            if error:
                self.quitting = False
                self.alert(error)
                self.refresh()
            else:
                self.window.destroy()
                self.quit()
            return False

        self.submit(lambda: invoke("quit-all"), finish)
        return True


if __name__ == "__main__":
    GLib.set_prgname("ai.nodeul.Browser")
    Gdk.set_program_class("ai.nodeul.Browser")
    raise SystemExit(Profiles().run())
