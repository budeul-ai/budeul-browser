"""Presentation for the GTK workspace. The application owns each browser connection."""
import json
import math
import re
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, GLib, Gtk, Pango


def _catalog():
    # Respect the first language, even when Korean is a later fallback.
    for name in GLib.get_language_names():
        language = re.split(r"[-_.@]", name, 1)[0].lower()
        if language == "ko":
            break
        if language in ("c", "posix") or re.fullmatch("[a-z]{2,3}", language):
            return {}
    else:
        return {}
    try:
        messages = json.loads(Path(__file__).with_name("ko.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return messages if isinstance(messages, dict) else {}


_MESSAGES = _catalog()


def ui(english, *values):
    """Look up only app-owned strings. Format variable content after translation."""
    template = _MESSAGES.get(english, english)
    return template.format(*values) if values else template


def tab_title(tab):
    # A website may deliberately have the same title as a built-in tab.
    if tab.get("kind") == "start":
        return ui("New tab")
    if tab.get("kind") == "untitled":
        return ui("Untitled tab")
    return tab["title"]


def styled(widget, *styles):
    for style in styles:
        widget.get_style_context().add_class(style)
    return widget


def label(text="", *styles, clipped=False, **properties):
    widget = styled(Gtk.Label(label=text, xalign=0, **properties), *styles)
    if clipped:
        widget.set_single_line_mode(True)
        widget.set_ellipsize(Pango.EllipsizeMode.END)
    return widget


def symbol(icon, pixels=16):
    image = Gtk.Image.new_from_icon_name(icon + "-symbolic", Gtk.IconSize.MENU)
    image.set_pixel_size(pixels)
    return image


def theme(window):
    # Blend with the desktop theme, including its dark variant and high-contrast colors.
    css = Gtk.CssProvider()
    css.load_from_data(b"""
        @define-color accent #087652;
        @define-color green mix(@theme_fg_color, #0fb77b, 0.57);
        @define-color muted mix(@theme_fg_color, @theme_base_color, 0.27);
        @define-color mint mix(@theme_bg_color, #30ac85, 0.055);
        @define-color rim alpha(@theme_fg_color, 0.15);
        .heading { font-weight: bold; }
        .small { font-size: 0.9em; }
        .subtle { color: @muted; }
        .top { background: @mint; }
        .top button, .switcher button {
            background: transparent; border: 1px solid transparent; box-shadow: none;
            min-height: 28px; min-width: 28px; padding: 1px 3px; border-radius: 9px;
            color: @theme_fg_color; text-shadow: none; -gtk-icon-shadow: none;
        }
        .top button:hover, .switcher button:hover { background: alpha(@theme_fg_color, 0.065); }
        .top button:disabled { color: @muted; opacity: 0.94; }
        .top button.primary { background: @accent; color: white; padding: 1px 14px; font-weight: bold; }
        .top button.primary:hover { background: #056041; }
        .top button.spaces { color: @green; padding: 1px 10px; border-color: alpha(@green, 0.25); }
        .nav { border-bottom: 1px solid @rim; }
        .nav entry { background: @theme_base_color; color: @theme_text_color; box-shadow: none;
                     min-height: 32px; padding: 0 14px; border-radius: 18px; border: 1px solid @rim; }
        .nav entry:disabled { color: @muted; opacity: 1; }
        .nav entry:focus { border-color: @green; box-shadow: 0 0 0 1px @green; }
        .tab { border-radius: 9px; padding: 0 2px; }
        .tab button { padding: 1px; min-width: 22px; }
        .active-tab { background: @theme_base_color; box-shadow: 0 1px 3px alpha(black, 0.13); }
        .active-tab button:disabled { color: @theme_fg_color; opacity: 1; }
        .active-tab button:first-child { color: @theme_text_color; font-weight: bold; }
        .control-state { border-radius: 16px; padding: 5px 10px; color: @muted; }
        .mcp-badge { font-size: 0.87em; font-weight: bold; border-radius: 8px;
                     padding: 4px 8px; color: @green; border: 1px solid alpha(@green,0.25); }
        .control-state.human { background: alpha(@green, 0.14); color: @green; }
        .control-state.help_requested { background: alpha(#e79c27, 0.20); font-weight: bold; }
        .requests { color: white; background: #bb4c08; border-radius: 12px;
                    font-size: 0.85em; font-weight: bold; min-width: 16px; min-height: 20px; padding: 0 2px; }
        .workspace-side, .workspace-side viewport { background: mix(@theme_base_color, @mint, 0.66); }
        .workspace-side { border-right: 1px solid @rim; }
        .workspace-side .section { color: @muted; font-size: 0.9em; font-weight: bold; }
        .workspace-side .total { font-weight: bold; font-size: 0.86em; border-radius: 8px;
            color: @green; padding: 1px 6px; background: alpha(@green, 0.10); }
        .workspace-side button {
            background: transparent; border: 0; box-shadow: none; text-shadow: none; -gtk-icon-shadow: none;
            border-radius: 8px; color: @theme_fg_color; padding: 4px 8px; min-height: 25px; min-width: 18px;
        }
        .workspace-side button:hover { background: alpha(@theme_fg_color, 0.065); }
        .workspace-side button:focus { box-shadow: inset 0 0 0 1px @green; }
        .workspace-side button.add { color: @green; font-weight: bold; }
        .workspace-side button.add:hover { background: alpha(@green, 0.11); }
        .workspace-side button.add:disabled, .workspace-side button.remove:disabled { opacity: 0.46; }
        .workspace-side entry { background: @theme_base_color; color: @theme_text_color;
            border: 1px solid @rim; border-radius: 9px; min-height: 31px; padding: 0 9px; box-shadow: none; }
        .workspace-side entry:focus { border-color: @green; }
        .workspace-side .tab-row { border-radius: 9px; }
        .workspace-side .tab-row button { min-height: 28px; }
        .workspace-side .tab-row image { color: @muted; }
        .workspace-side .current-row { background: alpha(@green,0.105); }
        .workspace-side .current-row button, .workspace-side .current-row image { color: @green; font-weight: bold; }
        .workspace-side button.remove { min-width: 21px; min-height: 21px; padding: 2px; border-radius: 7px; }
        .workspace-side button.remove:hover { background: alpha(@theme_fg_color,0.105); }
        .workspace-side .profile-name { font-weight: bold; }
        .workspace-side .profile-state { color: @muted; font-size: 0.84em; }
        .workspace-side .attention .profile-state, .workspace-side .attention image { color: mix(@theme_fg_color, #d77400, 0.62); font-weight: bold; }
        .workspace-side .attention .initial { background: alpha(#db8318,0.17);
            color: mix(@theme_fg_color, #d77400, 0.62); }
        .workspace-side .initial { border-radius: 10px; font-weight: bold; color: @green;
            background: alpha(@green,0.12); min-width: 30px; min-height: 30px; }
        .workspace-side .offline .initial { color: @muted; background: alpha(@theme_fg_color, 0.075); }
        .workspace-side button.offline:disabled { opacity: 0.7; }
        .workspace-side .profile-actions { border-top: 1px solid @rim; }
        .start { background: mix(@theme_base_color, #64c395, 0.046); }
        .wordmark { color: @theme_fg_color; font-size: 2.45em; font-weight: 800; }
        .start .identity { background: alpha(@green, 0.09); color: @green; font-size: 0.94em;
                           border-radius: 16px; padding: 5px 12px; }
        .start button { background: transparent; border-radius: 11px; min-height: 32px;
            color: @muted; box-shadow: none; text-shadow: none; border: none; -gtk-icon-shadow: none; }
        .start button:hover { color: @green; background: alpha(@green, 0.09); }
        .start button:focus { box-shadow: inset 0 0 0 1px @green; }
        .start button image { margin-right: 6px; }
        .start button.start-control { background: @accent; color: white; font-weight: bold;
            min-height: 42px; padding: 2px 30px; box-shadow: 0 3px 9px alpha(@accent,0.12); }
        .start button.start-control:hover { background: #056041; }
        .start button.start-address { color: @theme_fg_color; min-height: 44px; padding: 4px 15px;
            background: @theme_base_color; border: 1px solid @rim; box-shadow: 0 2px 9px alpha(black,0.055); }
        .start button.start-address:hover { border-color: @green; }
        .keycap { padding: 3px 7px; color: @muted; background: @theme_bg_color;
            border: 1px solid @rim; border-radius: 6px; }
        .switcher, .switcher viewport { background: mix(@theme_base_color, #57b396, 0.045); }
        .brand { color: @green; font-size: 1.35em; font-weight: 800; }
        .title { font-size: 1.6em; font-weight: bold; }
        .count { background: alpha(@green,0.1); color: @green; border-radius: 16px; padding: 4px 10px; }
        .switcher button.back { border-color: @rim; padding: 1px 12px; background: @theme_base_color; }
        .switcher button.card { border: 2px solid @rim; border-radius: 16px;
            padding: 5px; background: @theme_base_color; box-shadow: 0 3px 10px alpha(black,0.035); }
        .switcher button.add-card { border-style: dashed; background: alpha(@green, 0.025); color: @green; }
        .switcher button.card:hover, .switcher button.back:hover { border-color: @green; }
        .switcher button.current { border-color: @accent; box-shadow: 0 0 0 3px alpha(@green,0.14); }
        .avatar { background: alpha(@green,0.12); color: @green; min-width: 36px; min-height: 36px;
                  border-radius: 20px; font-weight: bold; font-size: 1.15em; }
        .card-name { font-size: 1.07em; font-weight: bold; }
        .placeholder { color: @muted; }
        .add-card .placeholder { color: @green; }
        .card-icon { background: alpha(@theme_base_color,0.9); border-radius: 14px; padding: 10px; }
        .switcher .card:disabled { opacity: 0.78; }
        .switcher .card:focus { border-color: @green; }
        .switcher .control-state.help_requested { color: mix(@theme_fg_color, #c56b04, 0.6); }
    """)
    Gtk.StyleContext.add_provider_for_screen(window.get_screen(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


def logo(size):
    path = Path(__file__).with_name("icon.svg")
    if not path.is_file():
        path = Path("/usr/share/icons/hicolor/scalable/apps/budeul-browser.svg")
    if path.is_file():
        return Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_size(str(path), size, size))
    return symbol("web-browser", size)


class Sidebar(Gtk.Box):
    """Local filtering is available even while the agent owns the workspace."""

    def __init__(self, app, status):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, width_request=222)
        styled(self, "workspace-side")
        self.app = app
        self.status = status
        self.selected = None
        self.interactive = False
        self.tab_data = self.profile_data = None
        self.rows = []
        header = Gtk.Box(spacing=7, margin_start=16, margin_end=10, margin_top=9, margin_bottom=7)
        header.add(label(ui("Tabs"), "section"))
        self.count = label("", "total")
        self.count.set_valign(Gtk.Align.CENTER)
        header.add(self.count)
        self.new = styled(Gtk.Button(label=ui("New Tab"), image=symbol("list-add", 14),
                                     always_show_image=True), "add", "small")
        self.new.set_tooltip_text(ui("New tab (Ctrl+T)"))
        self.new.connect("clicked", lambda _: self.activate("new"))
        header.pack_end(self.new, False, False, 0)
        self.add(header)

        self.search = Gtk.SearchEntry(width_chars=1, margin_start=11, margin_end=11, margin_bottom=9)
        self.search.set_placeholder_text(ui("Search tabs"))
        self.search.set_tooltip_text(ui("Search tabs") + " (Ctrl+Shift+A)")
        self.search.get_accessible().set_name(ui("Search tabs"))
        self.search.connect("changed", self.filter_tabs)
        self.search.connect("stop-search", lambda entry: entry.set_text(""))
        self.search.connect("activate", self.open_match)
        self.add(self.search)
        self.empty = label("", "small", "subtle", clipped=True)
        self.empty.set_margin_start(16)
        self.empty.set_margin_end(12)
        self.empty.set_no_show_all(True)
        self.add(self.empty)

        self.tabs = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3, margin_start=9, margin_end=9)
        self.tab_scroll = self.scroll(self.tabs)
        self.pack_start(self.tab_scroll, True, True, 0)

        self.footer = styled(Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=7,
                                     margin_start=10, margin_end=10), "profile-actions")
        self.footer.add(label(ui("Other profiles"), "section", margin_top=13, margin_start=6))
        self.profiles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        scroll = self.scroll(self.profiles)
        scroll.set_propagate_natural_height(True)
        scroll.set_max_content_height(140)
        self.footer.add(scroll)
        self.add(self.footer)
        self.create = styled(Gtk.Button(label=ui("New Profile…"), image=symbol("list-add", 15),
                                        always_show_image=True, margin=10), "add")
        self.create.connect("clicked", lambda _: app.on_create(None))
        self.add(self.create)

    @staticmethod
    def scroll(child):
        view = Gtk.ScrolledWindow()
        view.set_policy(Gtk.PolicyType.EXTERNAL, Gtk.PolicyType.AUTOMATIC)
        view.add(child)
        return view

    def activate(self, op, **fields):
        if self.interactive and self.app.selected == self.selected:
            if op in ("focus", "new"):
                self.search.set_text("")
            self.app.send(op, **fields)

    def open_match(self, _):
        for row, _, target in self.rows:
            if row.get_visible():
                self.activate("focus", target=target)
                break

    def filter_tabs(self, _=None):
        query = self.search.get_text().strip().casefold()
        for row, title, _target in self.rows:
            row.set_visible(query in title)
        self.empty.set_text(ui("No matching tabs") if query else ui("No open tabs"))
        self.empty.set_visible(not any(row.get_visible() for row, _, _ in self.rows))
        self.tab_scroll.get_vadjustment().set_value(0)

    def tab_row(self, tab):
        title = tab_title(tab)
        target = tab["id"]
        row = styled(Gtk.Box(), "tab-row")
        if tab["active"]:
            styled(row, "current-row")
        show = Gtk.Button()
        show.set_tooltip_text(title)
        show.get_accessible().set_name(ui("Active tab, {0}", title) if tab["active"] else title)
        show.connect("clicked", lambda _: self.activate("focus", target=target))
        content = Gtk.Box(spacing=9)
        content.add(symbol("tab-new" if tab.get("kind") == "start" else "web-browser", 15))
        content.pack_start(label(title, clipped=True), True, True, 0)
        show.add(content)
        row.pack_start(show, True, True, 0)
        close = styled(Gtk.Button(image=symbol("window-close", 12), valign=Gtk.Align.CENTER,
                                  margin_end=5), "remove")
        close.connect("clicked", lambda _: self.activate("close", target=target))
        close.get_accessible().set_name(ui("Close tab, {0}", title))
        close.set_tooltip_text(ui("Close tab (Ctrl+W)") if tab["active"] else ui("Close tab"))
        row.add(close)
        self.tabs.add(row)
        self.rows.append((row, title.casefold(), target))
        if tab["active"]:
            row.connect("map", lambda widget: GLib.idle_add(self.reveal, widget))

    def reveal(self, row):
        if row.get_mapped() and not self.search.get_text():
            rect = row.get_allocation()
            self.tab_scroll.get_vadjustment().clamp_page(rect.y, rect.y + rect.height)
        return False

    def profile_row(self, profile, item):
        status = self.status(item)[1]
        button = Gtk.Button()
        row = Gtk.Box(spacing=9, margin_top=2, margin_bottom=2)
        initial = label(profile[0].upper(), "initial")
        initial.set_xalign(0.5)
        initial.set_valign(Gtk.Align.CENTER)
        row.add(initial)
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        text.add(label(profile, "profile-name", clipped=True))
        text.add(label(status, "profile-state", clipped=True))
        row.pack_start(text, True, True, 0)
        if item.get("error") or not item.get("open"):
            styled(button, "offline")
        elif item.get("control") == "help_requested":
            styled(button, "attention")
            row.add(symbol("dialog-warning", 14))
        button.add(row)
        button.get_accessible().set_name(f"{profile}, {status}")
        button.set_tooltip_text(f"{profile} · {status}")
        button.connect("clicked", lambda _: self.app.choose(profile))
        button.set_sensitive(not item.get("error"))
        self.profiles.add(button)

    def update(self, states, selected, interactive):
        if selected != self.selected:
            self.selected = selected
            self.search.set_text("")
            self.tab_data = None
        self.interactive = bool(interactive and states.get(selected, {}).get("control") == "human")
        self.new.set_sensitive(self.interactive)
        self.tabs.set_sensitive(self.interactive)
        tabs = states.get(selected, {}).get("tabs", [])
        if tabs != self.tab_data:
            self.tab_data = tabs
            self.count.set_text(str(len(tabs)))
            for child in self.tabs.get_children():
                child.destroy()
            self.rows.clear()
            for tab in tabs:
                self.tab_row(tab)
            self.tabs.show_all()
            self.filter_tabs()
        profiles = [(name, self.status(item)[1]) for name, item in states.items() if name != selected]
        if profiles != self.profile_data:
            self.profile_data = profiles
            for child in self.profiles.get_children():
                child.destroy()
            for name, _status in profiles:
                self.profile_row(name, states[name])
            self.profiles.show_all()
            self.footer.set_visible(bool(profiles))


class Start(Gtk.Overlay):
    """Local landing view for the browser's own new-tab URL."""
    def __init__(self, app):
        super().__init__()
        self.app = app
        styled(self, "start")
        backdrop = styled(Gtk.DrawingArea(), "start")
        backdrop.connect("draw", self.background)
        self.add(backdrop)
        center = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=17,
                         halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER, margin_bottom=22)
        heading = Gtk.Box(spacing=11, halign=Gtk.Align.CENTER, margin_bottom=2)
        heading.add(logo(48))
        heading.add(label("budeul", "wordmark"))
        center.add(heading)
        profile = styled(Gtk.Box(spacing=7, halign=Gtk.Align.CENTER, margin_bottom=6), "identity")
        profile.add(symbol("avatar-default", 14))
        self.name = label("", "heading", clipped=True)
        self.name.set_max_width_chars(26)
        profile.add(self.name)
        center.add(profile)
        self.take = styled(Gtk.Button(label=ui("Take Control"), halign=Gtk.Align.CENTER,
                                      image=symbol("input-mouse", 17), always_show_image=True), "start-control")
        self.take.connect("clicked", lambda _: app.action("take"))
        center.add(self.take)
        self.address = styled(Gtk.Button(), "start-address")
        self.address.set_size_request(354, -1)
        self.address.connect("clicked", lambda _: app.focus_address())
        row = Gtk.Box(spacing=12)
        row.add(symbol("web-browser", 18))
        row.pack_start(label(ui("Enter a web address")), True, True, 0)
        row.add(label("Ctrl+L", "keycap", "small", "heading", valign=Gtk.Align.CENTER))
        self.address.add(row)
        center.add(self.address)
        commands = Gtk.Box(spacing=8, halign=Gtk.Align.CENTER)
        spaces = Gtk.Button(label=ui("Workspaces"), image=symbol("view-grid"), always_show_image=True)
        spaces.connect("clicked", app.toggle_overview)
        spaces.set_tooltip_text(ui("Workspaces (Ctrl+1)"))
        self.copy = Gtk.Button(label=ui("Copy MCP Command"), image=symbol("edit-copy"), always_show_image=True)
        self.copy.connect("clicked", app.on_copy)
        commands.add(spaces)
        commands.add(self.copy)
        center.add(commands)
        hints = Gtk.Box(spacing=9, halign=Gtk.Align.CENTER, margin_top=4)
        hints.add(label("Ctrl+Shift+S", "keycap", "small"))
        hints.add(label(ui("Sidebar"), "small", "subtle"))
        hints.add(label("Alt+S", "keycap", "small", margin_start=12))
        hints.add(label(ui("Switch profile"), "small", "subtle"))
        center.add(hints)
        self.add_overlay(center)

    def update(self, human):
        profile = self.app.selected or ""
        self.name.set_text(profile)
        self.name.set_tooltip_text(profile)
        self.copy.set_tooltip_text(ui("Copy the local MCP command for {0}", profile))
        self.take.set_visible(not human)
        self.address.set_visible(human)

    @staticmethod
    def background(canvas, cr):
        w, h = canvas.get_allocated_width(), canvas.get_allocated_height()
        Gtk.render_background(canvas.get_style_context(), cr, 0, 0, w, h)
        for x, y, r in [(0, h * 1.12, h * 0.62), (w, -h * 0.06, h * 0.5)]:
            cr.set_source_rgba(0.08, 0.63, 0.43, 0.045)
            cr.arc(x, y, min(r, w * 0.32), 0, math.tau)
            cr.fill()
            cr.set_line_width(1.2)
            for step in range(1, 4):
                cr.arc(x, y, min(r, w * 0.32) + step * 22, 0, math.tau)
                cr.stroke()
        return False


def active(state):
    return next((t for t in state.get("tabs", []) if t["active"]), None)


def preview_key(item):
    tab = active(item)
    if (tab and tab.get("kind") != "start" and item.get("open")
            and not item.get("error") and item.get("control") != "human"):
        return tab["id"], tab["title"], item["control"]
    return None


class Preview(Gtk.Overlay):
    """Keep 16:9 previews and a compact fallback without imposing a minimum width."""
    def __init__(self, extra=False):
        super().__init__()
        self.picture = None
        self.canvas = Gtk.DrawingArea()
        # The card owns all pointer input, including the center of its thumbnail.
        self.canvas.set_has_window(False)
        self.canvas.connect("draw", self.paint)
        self.canvas.connect("size-allocate", self.fit)
        self.add(self.canvas)
        self.caption = styled(Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12), "placeholder")
        self.caption.set_halign(Gtk.Align.CENTER)
        self.caption.set_valign(Gtk.Align.CENTER)
        self.icon = styled(symbol("list-add" if extra else "web-browser", 28), "card-icon")
        self.icon.set_halign(Gtk.Align.CENTER)
        self.caption.add(self.icon)
        self.note = label(ui("New Profile") if extra else "", "card-name")
        self.note.set_xalign(0.5)
        self.note.set_line_wrap(True)
        self.note.set_max_width_chars(30)
        self.note.set_justify(Gtk.Justification.CENTER)
        self.caption.add(self.note)
        self.add_overlay(self.caption)
        self.set_overlay_pass_through(self.caption, True)

    def fit(self, canvas, rect):
        height = (max(112, round(rect.width * 9 / 16)) if self.picture else
                  max(120, min(156, round(rect.width * 0.35))))
        if canvas.get_size_request()[1] != height:
            GLib.idle_add(canvas.set_size_request, -1, height)

    def display(self, picture=None):
        self.picture = picture
        self.fit(self.canvas, self.canvas.get_allocation())
        self.caption.set_visible(picture is None)
        self.canvas.queue_draw()

    def paint(self, canvas, cr):
        w, h = canvas.get_allocated_width(), canvas.get_allocated_height()
        for i, (x, y) in enumerate(((w - 10, 10), (w - 10, h - 10), (10, h - 10), (10, 10))):
            cr.arc(x, y, 10, (i - 1) * math.pi / 2, i * math.pi / 2)
        cr.clip()
        if self.picture:
            tw, th = self.picture.get_width(), self.picture.get_height()
            scale = min(w / tw, h / th)
            cr.translate((w - tw * scale) / 2, (h - th * scale) / 2)
            cr.scale(scale, scale)
            Gdk.cairo_set_source_pixbuf(cr, self.picture, 0, 0)
            cr.paint()
        else:
            cr.set_source_rgba(0.08, 0.58, 0.43, 0.065)
            cr.paint()
            for x, y in ((0, h), (w, 0)):
                cr.arc(x, y, h * 0.74, 0, math.tau)
                cr.fill()
                cr.set_line_width(1)
                cr.arc(x, y, h * 0.88, 0, math.tau)
                cr.stroke()
        return False


class Card(Gtk.Button):
    def __init__(self, name, choose):
        super().__init__()
        styled(self, "card")
        self.set_hexpand(True)
        self.connect("clicked", lambda _: choose(name))
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.add(column)
        self.preview = Preview(extra=name is None)
        column.pack_start(self.preview, True, True, 0)
        if name is None:
            styled(self, "add-card")
            self.get_accessible().set_name(ui("New Profile"))
            self.show_all()
            return
        info = Gtk.Box(spacing=10, margin=10)
        avatar = label(name[:1].upper(), "avatar")
        avatar.set_xalign(0.5)
        info.add(avatar)
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        text.add(label(name, "card-name", clipped=True))
        self.caption = label("", "subtle", "small", clipped=True)
        self.caption.set_max_width_chars(48)
        text.add(self.caption)
        info.pack_start(text, True, True, 0)
        self.state = label("", "control-state", "small")
        self.state.set_valign(Gtk.Align.CENTER)
        info.add(self.state)
        column.add(info)
        self.show_all()

    def update(self, item, selected, status):
        name = item["profile"]
        tab = active(item)
        title = tab_title(tab) if tab else ""
        count = len(item.get("tabs", []))
        if item.get("error"):
            subtitle = ui(item["error"])
        elif not item.get("open"):
            subtitle = ui("Open browser")
        else:
            subtitle = ui("{0} tab" if count == 1 else "{0} tabs", count)
            if title:
                subtitle += f"  ·  {title}"
        self.caption.set_text(subtitle)
        self.get_accessible().set_name(f"{name}, {status}, {subtitle}")
        self.set_tooltip_text(f"{name} · {subtitle}")
        self.set_sensitive(not item.get("error"))
        self.state.set_text(status)
        style = self.state.get_style_context()
        for control in ("help_requested", "human"):
            (style.add_class if item.get("control") == control else style.remove_class)(control)
        current = self.get_style_context()
        (current.add_class if selected else current.remove_class)("current")
        if item.get("error"):
            icon, hint = "dialog-error", ui("Unavailable")
        elif not item.get("open"):
            icon, hint = "window-new", ui("Browser closed")
        elif item.get("control") == "human":
            icon, hint = "avatar-default", ui("Private while you’re in control")
        elif tab and tab.get("kind") == "start":
            icon, hint = "tab-new", ui("New tab")
        else:
            icon, hint = "web-browser", ui("No preview")
        self.preview.icon.set_from_icon_name(icon + "-symbolic", Gtk.IconSize.DIALOG)
        self.preview.note.set_text(hint)


class Overview(Gtk.Box):
    def __init__(self, choose, done):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        styled(self, "switcher")
        self.choose = choose
        self.columns = 0
        self.cards = {}
        self.keys = {}
        self.expected = {}
        self.head = Gtk.Box(spacing=12)
        self.head.set_margin_top(22)
        self.head.set_margin_bottom(22)
        self.head.add(logo(32))
        self.head.add(label("budeul", "brand"))
        self.head.add(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))
        self.head.add(label(ui("Workspaces"), "title"))
        self.count = label("", "count", "heading")
        self.head.add(self.count)
        close = styled(Gtk.Button(label=ui("Back to browser   Esc")), "back")
        close.connect("clicked", lambda _: done())
        self.head.pack_end(close, False, False, 0)
        self.add(self.head)
        scroll = Gtk.ScrolledWindow()
        # Let the overview reflow to one column before the previous grid's
        # minimum width can prevent the desktop window from being narrowed.
        scroll.set_policy(Gtk.PolicyType.EXTERNAL, Gtk.PolicyType.AUTOMATIC)
        self.grid = Gtk.Grid(column_spacing=24, row_spacing=24, column_homogeneous=True,
                             margin_top=6, margin_bottom=32, valign=Gtk.Align.START)
        scroll.add(self.grid)
        self.pack_start(scroll, True, True, 0)
        self.width = 0
        self.connect("size-allocate", self.resize)
        self.connect("map", lambda _: GLib.idle_add(self.arrange))
        self.show_all()

    def layout(self):
        for child in self.grid.get_children():
            self.grid.remove(child)
        for i, card in enumerate(self.cards.values()):
            self.grid.attach(card, i % self.columns, i // self.columns, 1, 1)

    def resize(self, _, rect):
        if self.width != rect.width:
            self.width = rect.width
            GLib.idle_add(self.arrange)

    def arrange(self):
        if not self.get_mapped():
            return False
        wide = self.width >= 1130 and len(self.cards) > 4
        columns = 3 if wide else 2 if self.width >= 780 else 1
        # Center a short row without stretching its cards across a wide screen.
        inset = max(24, (self.width - 500 * columns) // 2)
        for item in (self.grid, self.head):
            item.set_margin_start(inset)
            item.set_margin_end(inset)
        if self.columns != columns:
            self.columns = columns
            self.layout()
        return False

    def update(self, states, selected, status):
        self.count.set_text(str(len(states)))
        count = ui("{0} workspace" if len(states) == 1 else "{0} workspaces", len(states))
        self.count.get_accessible().set_name(count)
        if list(self.cards) != [*states, None]:
            for name in self.cards.keys() - states.keys():
                self.cards[name].preview.display(None)
            self.cards = {name: self.cards.get(name) or Card(name, self.choose) for name in [*states, None]}
            if self.columns:
                self.columns = 0
                self.arrange()
        for name, item in states.items():
            card = self.cards[name]
            key = preview_key(item)
            if self.keys.get(name) != key:
                card.preview.display(None)
                self.expected.pop(name, None)
            card.update(item, name == selected, status(item)[1])
        self.keys = {name: preview_key(item) for name, item in states.items()}
        for name in self.expected.keys() - self.keys.keys():
            del self.expected[name]

    def discard(self):
        for card in self.cards.values():
            card.preview.display(None)
        self.destroy()

    def accept(self, images):
        for name, (key, picture) in images.items():
            if key is not None and key == self.expected.get(name) == self.keys.get(name):
                self.cards[name].preview.display(picture)
