"""GTK styling and the on-demand workspace switcher. No helper processes or browser input."""
import math
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, GLib, Gtk, Pango


def styled(widget, *styles):
    for style in styles:
        widget.get_style_context().add_class(style)
    return widget


def label(text="", *styles, clipped=False):
    widget = styled(Gtk.Label(label=text, xalign=0), *styles)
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
        .control-state.human { background: alpha(@green, 0.14); color: @green; }
        .control-state.help_requested { background: alpha(#e79c27, 0.20); font-weight: bold; }
        .requests { color: white; background: #bb4c08; border-radius: 12px;
                    font-size: 0.85em; font-weight: bold; min-width: 16px; min-height: 20px; padding: 0 2px; }
        .start { background: mix(@theme_base_color, #64c395, 0.075); }
        .wordmark { color: @theme_fg_color; font-size: 3em; font-weight: 800; }
        .start button { background: transparent; border-radius: 12px; min-height: 33px;
            color: @muted; box-shadow: none; text-shadow: none; border: none; -gtk-icon-shadow: none; }
        .start button:hover { color: @green; background: alpha(@green, 0.09); }
        .start button image { margin-right: 6px; }
        .start button.start-control { background: @accent; color: white; font-weight: bold;
            min-height: 43px; padding: 2px 30px; box-shadow: 0 4px 12px alpha(@accent,0.15); }
        .start button.start-control:hover { background: #056041; }
        .start button.start-address { color: @theme_fg_color; min-height: 44px; padding: 4px 17px;
            background: @theme_base_color; border: 1px solid @rim; box-shadow: 0 2px 9px alpha(black,0.055); }
        .start button.start-address:hover { border-color: @green; }
        .keycap { padding: 3px 8px; color: @muted; background: @theme_bg_color;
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
        .card-icon { background: alpha(@theme_base_color,0.9); border-radius: 18px; padding: 14px; }
    """)
    Gtk.StyleContext.add_provider_for_screen(window.get_screen(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


def logo(size):
    path = Path(__file__).with_name("icon.svg")
    if not path.is_file():
        path = Path("/usr/share/icons/hicolor/scalable/apps/budeul-browser.svg")
    if path.is_file():
        return Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_size(str(path), size, size))
    return symbol("web-browser", size)


class Start(Gtk.Overlay):
    """Local landing view for the browser's own new-tab URL."""
    def __init__(self, app):
        super().__init__()
        styled(self, "start")
        backdrop = styled(Gtk.DrawingArea(), "start")
        backdrop.connect("draw", self.background)
        self.add(backdrop)
        center = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18,
                         halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER, margin_bottom=48)
        heading = Gtk.Box(spacing=14, halign=Gtk.Align.CENTER, margin_bottom=12)
        heading.add(logo(54))
        heading.add(label("budeul", "wordmark"))
        center.add(heading)
        self.take = styled(Gtk.Button(label="Take Control", halign=Gtk.Align.CENTER), "start-control")
        self.take.connect("clicked", lambda _: app.action("take"))
        center.add(self.take)
        self.address = styled(Gtk.Button(), "start-address")
        self.address.set_size_request(384, -1)
        self.address.connect("clicked", lambda _: app.focus_address())
        row = Gtk.Box(spacing=14)
        row.add(symbol("web-browser", 18))
        row.pack_start(label("Enter a web address"), True, True, 0)
        row.add(label("Ctrl+L", "keycap", "small", "heading"))
        self.address.add(row)
        center.add(self.address)
        commands = Gtk.Box(spacing=16, halign=Gtk.Align.CENTER)

        def command(icon, title, callback):
            action = Gtk.Button(label=title, image=symbol(icon), always_show_image=True)
            action.connect("clicked", callback)
            commands.add(action)
            return action

        command("view-grid", "Workspaces", app.toggle_overview)
        self.copy = command("edit-copy", "Copy MCP Command", app.on_copy)
        center.add(commands)
        self.add_overlay(center)

    def update(self, human):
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
    if tab and item.get("open") and not item.get("error") and item.get("control") != "human":
        return tab["id"], tab["title"], item["control"]
    return None


class Preview(Gtk.Overlay):
    """A 16:9 tile. Images never determine the switcher's requested width."""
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
        self.note = label("New Profile" if extra else "", "card-name")
        self.note.set_xalign(0.5)
        self.caption.add(self.note)
        self.add_overlay(self.caption)
        self.set_overlay_pass_through(self.caption, True)

    @staticmethod
    def fit(canvas, rect):
        height = max(100, round(rect.width * 9 / 16))
        if canvas.get_size_request()[1] != height:
            GLib.idle_add(canvas.set_size_request, -1, height)

    def display(self, picture=None):
        self.picture = picture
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
            self.get_accessible().set_name("New Profile")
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
        title = tab["title"] if tab else ""
        count = len(item.get("tabs", []))
        if item.get("error"):
            subtitle = item["error"]
        elif not item.get("open"):
            subtitle = "Open browser"
        else:
            subtitle = f"{count} tab{'s' if count != 1 else ''}" + (f"  ·  {title}" if title else "")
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
            icon, hint = "dialog-error", "Unavailable"
        elif not item.get("open"):
            icon, hint = "window-new", "Browser closed"
        elif item.get("control") == "human":
            icon, hint = "avatar-default", "Private while you’re in control"
        elif title == "New tab":
            icon, hint = "tab-new", "New tab"
        else:
            icon, hint = "web-browser", "No preview"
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
        self.head.add(label("Workspaces", "title"))
        self.count = label("", "count", "heading")
        self.head.add(self.count)
        close = styled(Gtk.Button(label="Back to browser   Esc"), "back")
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
        columns = 3 if self.width >= 1480 else 2 if self.width >= 820 else 1
        # On narrow screens leave room for the header and scroll vertically.
        inset = 24 if columns == 1 else max(24, min(90, (self.width - 500 * columns) // 2))
        for item in (self.grid, self.head):
            item.set_margin_start(inset)
            item.set_margin_end(inset)
        if self.columns != columns:
            self.columns = columns
            self.layout()
        return False

    def update(self, states, selected, status):
        self.count.set_text(str(len(states)))
        self.count.get_accessible().set_name(f"{len(states)} workspaces")
        if list(self.cards) != [*states, None]:
            for name in self.cards.keys() - states.keys():
                self.cards[name].preview.display(None)
            self.cards = {name: self.cards.get(name) or Card(name, self.choose) for name in [*states, None]}
            if self.columns:
                self.layout()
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
            expected = self.expected.get(name)
            if key == self.expected.get(name) == self.keys.get(name):
                self.cards[name].preview.display(picture)
