"""Adw.Application: eylemler, kısayollar, dosya açma."""

import os

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Gsk", "4.0")
gi.require_version("Graphene", "1.0")
gi.require_version("Adw", "1")

from gi.repository import Adw, Gdk, Gio, GLib, Gtk  # noqa: E402

from . import APP_ID, APP_NAME, DATA_DIR, PKG_DIR, VERSION  # noqa: E402
from .library import LibraryStore  # noqa: E402
from .settings import Settings  # noqa: E402

UI_STYLES = {
    "system": Adw.ColorScheme.DEFAULT,
    "light": Adw.ColorScheme.FORCE_LIGHT,
    "dark": Adw.ColorScheme.FORCE_DARK,
}

ACCELS = {
    "win.open": ["<Control>o"],
    "win.print": ["<Control>p"],
    "win.properties": ["<Alt>Return"],
    "win.reload": ["<Control>r"],
    "win.find": ["<Control>f"],
    "win.find-next": ["<Control>g", "F3"],
    "win.find-prev": ["<Control><Shift>g", "<Shift>F3"],
    "win.zoom-in": ["<Control>plus", "<Control>equal", "<Control>KP_Add"],
    "win.zoom-out": ["<Control>minus", "<Control>KP_Subtract"],
    "win.zoom-reset": ["<Control>0", "<Control>KP_0"],
    "win.sidebar": ["F9"],
    "win.fullscreen": ["F11"],
    "win.back": ["<Alt>Left"],
    "win.forward": ["<Alt>Right"],
    "win.goto-page": ["<Control>l"],
    "win.close": ["<Control>w"],
    "win.show-help-overlay": ["<Control>question"],
    "app.new-window": ["<Control>n"],
    "app.quit": ["<Control>q"],
}


class Application(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.HANDLES_OPEN)
        GLib.set_application_name(APP_NAME)
        self.settings = None
        self.library = None

    # --- yaşam döngüsü ---

    def do_startup(self):
        Adw.Application.do_startup(self)
        self.settings = Settings()
        self.library = LibraryStore()

        display = Gdk.Display.get_default()
        css = Gtk.CssProvider()
        css.load_from_path(os.path.join(PKG_DIR, "style.css"))
        Gtk.StyleContext.add_provider_for_display(display, css,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        Gtk.IconTheme.get_for_display(display).add_search_path(os.path.join(DATA_DIR, "icons"))
        Gtk.Window.set_default_icon_name(APP_ID)

        self._add_action("quit", lambda *a: self._quit())
        self._add_action("about", lambda *a: self._about())
        self._add_action("new-window", lambda *a: self.new_window().present())
        style = Gio.SimpleAction.new_stateful(
            "ui-style", GLib.VariantType("s"), GLib.Variant("s", self.settings.get("ui_style")))
        style.connect("change-state", self._on_ui_style)
        self.add_action(style)
        for action, accels in ACCELS.items():
            self.set_accels_for_action(action, accels)
        self._apply_ui_style()

    def do_activate(self):
        win = self.get_active_window() or self.new_window()
        win.present()

    def do_open(self, files, n_files, hint):
        for f in files:
            path = f.get_path()
            if path:
                self.open_in_window(path)

    def do_shutdown(self):
        if self.settings:
            self.settings.save_now()
        if self.library:
            self.library.save_now()
        for win in self.get_windows():
            backend = getattr(win, "backend", None)
            if backend:
                backend.shutdown()
        Adw.Application.do_shutdown(self)

    # --- pencereler ---

    def new_window(self):
        from .window import Window

        return Window(self)

    def open_in_window(self, path):
        candidates = [self.get_active_window()] + list(self.get_windows())
        win = next((w for w in candidates if w is not None and not w.has_document()), None)
        if win is None:
            win = self.new_window()
        win.open_file(path)
        win.present()

    def open_in_new_window(self, path):
        win = self.new_window()
        win.open_file(path)
        win.present()

    # --- eylemler ---

    def _add_action(self, name, callback):
        action = Gio.SimpleAction.new(name, None)
        action.connect("activate", callback)
        self.add_action(action)

    def _quit(self):
        for win in list(self.get_windows()):
            win.close()
        self.quit()

    def _on_ui_style(self, action, value):
        action.set_state(value)
        self.settings.set("ui_style", value.get_string())
        self._apply_ui_style()

    def _apply_ui_style(self):
        scheme = UI_STYLES.get(self.settings.get("ui_style"), Adw.ColorScheme.DEFAULT)
        Adw.StyleManager.get_default().set_color_scheme(scheme)

    def _about(self):
        about = Adw.AboutDialog(
            application_name=APP_NAME,
            application_icon=APP_ID,
            version=VERSION,
            comments="PDF, EPUB, Markdown ve DOCX belgelerini göz yormayan temalarla okumak "
                     "için hafif bir görüntüleyici.",
            license_type=Gtk.License.AGPL_3_0,
        )
        about.add_credit_section("Altyapı", ["MuPDF / PyMuPDF", "GTK 4 ve libadwaita",
                                             "Python-Markdown", "Mammoth"])
        about.present(self.get_active_window())
