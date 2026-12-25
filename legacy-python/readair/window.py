"""Ana pencere: kitaplık + okuyucu."""

import os
import time

from gi.repository import Adw, Gdk, Gio, GLib, GObject, Gtk

from . import APP_NAME, dialogs, themes
from .backend import Backend
from .library import LibraryView, display_name
from .printing import print_document
from .sidebar import Sidebar
from .theme_popover import ThemePopover
from .view import PdfView, _rgba

ZOOM_PRESETS = (50, 75, 100, 125, 150, 200, 300, 400)
OSD_HIDE_MS = 2200

DOC_ACTIONS = ("print", "properties", "reload", "find", "find-next", "find-prev", "zoom-in",
               "zoom-out", "zoom-reset", "zoom-mode", "zoom-percent", "rotate-left",
               "rotate-right", "sidebar", "back", "forward", "goto-page", "next-page",
               "prev-page", "copy", "select-all", "library")


class StyleSelector(Gtk.Box):
    """GNOME Metin Düzenleyici tarzı arayüz teması seçici (Sistem / Açık / Koyu)."""

    __gtype_name__ = "RaStyleSelector"

    def __init__(self):
        super().__init__(halign=Gtk.Align.CENTER, spacing=18, css_classes=["style-selector"])
        group = None
        for value, tip in (("system", "Sistemi izle"), ("light", "Açık arayüz"),
                           ("dark", "Koyu arayüz")):
            b = Gtk.CheckButton(css_classes=[value], tooltip_text=tip, focus_on_click=False)
            b.set_action_name("app.ui-style")
            b.set_action_target_value(GLib.Variant("s", value))
            if group:
                b.set_group(group)
            group = group or b
            self.append(b)


class Window(Adw.ApplicationWindow):
    __gtype_name__ = "RaWindow"

    def __init__(self, app):
        super().__init__(application=app)
        self.settings = app.settings
        self.library = app.library
        self.backend = Backend()
        self.path = None
        self.pending_path = None
        self.info = None
        self.password = None
        self.print_settings = None
        self.search_id = 0
        self._search_jumped = False
        self._searching = False
        self.monitor = None
        self._reload_id = 0
        self._state_id = 0
        self._osd_id = 0
        self._osd_hover = False
        self._last_crash = 0.0
        self._opening_reload = False

        w, h, maximized = self.settings.get("window")
        self.set_default_size(w, h)
        if maximized:
            self.maximize()
        self.set_title(APP_NAME)

        self.backend.connect("opened", self._on_opened)
        self.backend.connect("needs-password", self._on_needs_password)
        self.backend.connect("error", self._on_error)
        self.backend.connect("rendered", self._on_rendered)
        self.backend.connect("pageinfo", lambda b, p, i: self.view.on_pageinfo(p, i))
        self.backend.connect("search-hits", self._on_search_hits)
        self.backend.connect("search-done", self._on_search_done)
        self.backend.connect("crashed", self._on_crashed)

        self._setup_actions()
        self._build_ui()
        self.set_help_overlay(dialogs.build_shortcuts_window())
        self._apply_theme()
        self._update_actions()

        self.settings.connect("changed", self._on_setting_changed)
        Adw.StyleManager.get_default().connect("notify::dark", lambda *a: self._apply_theme())
        self.connect("close-request", self._on_close_request)
        self.connect("notify::fullscreened", self._on_fullscreen_changed)

    # ------------------------------------------------------------------
    # Arayüz
    # ------------------------------------------------------------------

    def _build_ui(self):
        self.stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE,
                               transition_duration=160)
        self.library_view = LibraryView(self)
        self.stack.add_named(self.library_view, "library")
        self.stack.add_named(self._build_reader(), "reader")
        self.stack.set_visible_child_name("library")
        self.stack.connect("notify::visible-child-name", lambda *a: self._update_title())

        self.toasts = Adw.ToastOverlay(child=self.stack)
        self.set_content(self.toasts)

        drop = Gtk.DropTarget.new(Gdk.FileList, Gdk.DragAction.COPY)
        drop.connect("drop", self._on_drop)
        self.reader_box.add_controller(drop)

        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self._on_window_key)
        self.add_controller(keys)
        self._update_title()

    def make_menu_button(self, library=False):
        menu = Gio.Menu()
        style = Gio.MenuItem()
        style.set_attribute_value("custom", GLib.Variant("s", "style"))
        menu.append_item(style)

        s1 = Gio.Menu()
        if library:
            s1.append("Belge Ekle…", "lib.add")
            s1.append("Yeni Klasör…", "lib.new-folder")
        s1.append("Dosya Aç…", "win.open")
        s1.append("Yeni Pencere", "app.new-window")
        if not library:
            s1.append("Kitaplık", "win.library")
        menu.append_section(None, s1)
        if not library:
            s2 = Gio.Menu()
            s2.append("Yazdır…", "win.print")
            s2.append("Belge Özellikleri", "win.properties")
            s2.append("Yeniden Yükle", "win.reload")
            menu.append_section(None, s2)
            s3 = Gio.Menu()
            # Döndürme tuşları metin kutularını bozmasın diye pencere tuş denetleyicisinde;
            # menüde yalnızca kısayol etiketi gösterilir.
            for label, action, accel in (("Sola Döndür", "win.rotate-left", "<Control>Left"),
                                         ("Sağa Döndür", "win.rotate-right", "<Control>Right")):
                item = Gio.MenuItem.new(label, action)
                item.set_attribute_value("accel", GLib.Variant("s", accel))
                s3.append_item(item)
            s3.append("Tam Ekran", "win.fullscreen")
            menu.append_section(None, s3)
        s4 = Gio.Menu()
        s4.append("Klavye Kısayolları", "win.show-help-overlay")
        s4.append(f"{APP_NAME} Hakkında", "app.about")
        menu.append_section(None, s4)

        button = Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu,
                                primary=True, tooltip_text="Ana Menü")
        button.get_popover().add_child(StyleSelector(), "style")
        return button

    def _build_reader(self):
        self.view = PdfView()
        self.view.connect("page-changed", self._on_page_changed)
        self.view.connect("zoom-changed", self._on_zoom_changed)
        self.view.connect("open-uri", self._on_open_uri)
        self.view.connect("history-changed", lambda v: self._update_history_actions())
        self.view.connect("activity", lambda v: self._show_osd())

        self.scroller = Gtk.ScrolledWindow(child=self.view, hexpand=True, vexpand=True)

        overlay = Gtk.Overlay(child=self.scroller)
        overlay.add_overlay(self._build_osd())

        # --- arama çubuğu ---
        self.search_entry = Gtk.SearchEntry(placeholder_text="Belgede ara", width_chars=30,
                                            search_delay=200)
        self.search_entry.connect("search-changed", self._on_search_changed)
        self.search_entry.connect("activate", lambda e: self._search_step(1))
        self.search_entry.connect("next-match", lambda e: self._search_step(1))
        self.search_entry.connect("previous-match", lambda e: self._search_step(-1))
        self.search_entry.connect("stop-search", lambda e: self.search_bar.set_search_mode(False))
        shift_enter = Gtk.EventControllerKey()
        shift_enter.connect("key-pressed", self._on_search_key)
        self.search_entry.add_controller(shift_enter)

        self.search_count = Gtk.Label(css_classes=["dim-label", "numeric", "search-count"],
                                      width_chars=9)
        prev_b = Gtk.Button(icon_name="go-up-symbolic", tooltip_text="Önceki (Shift+Enter)",
                            action_name="win.find-prev")
        next_b = Gtk.Button(icon_name="go-down-symbolic", tooltip_text="Sonraki (Enter)",
                            action_name="win.find-next")
        nav = Gtk.Box(css_classes=["linked"])
        nav.append(prev_b)
        nav.append(next_b)
        sbox = Gtk.Box(spacing=8)
        sbox.append(self.search_entry)
        sbox.append(self.search_count)
        sbox.append(nav)
        self.search_bar = Gtk.SearchBar(child=sbox)
        self.search_bar.connect_entry(self.search_entry)
        self.search_bar.connect("notify::search-mode-enabled", self._on_search_mode)

        # --- başlık çubuğu ---
        header = Adw.HeaderBar()
        back = Gtk.Button(icon_name="go-previous-symbolic", tooltip_text="Kitaplık (Alt+Home)",
                          action_name="win.library")
        sidebar_btn = Gtk.ToggleButton(icon_name="sidebar-show-symbolic",
                                       tooltip_text="Kenar Çubuğu (F9)")
        header.pack_start(back)
        header.pack_start(sidebar_btn)
        self.title_widget = Adw.WindowTitle()
        header.set_title_widget(self.title_widget)

        theme_btn = Gtk.MenuButton(icon_name="readair-page-theme-symbolic",
                                   tooltip_text="Sayfa Teması",
                                   popover=ThemePopover(self.settings))
        search_btn = Gtk.ToggleButton(icon_name="system-search-symbolic",
                                      tooltip_text="Ara (Ctrl+F)")
        search_btn.bind_property("active", self.search_bar, "search-mode-enabled",
                                 GObject.BindingFlags.BIDIRECTIONAL)
        header.pack_end(self.make_menu_button())
        header.pack_end(theme_btn)
        header.pack_end(search_btn)

        self.reader_toolbar = Adw.ToolbarView(content=overlay)
        self.reader_toolbar.add_top_bar(header)
        self.reader_toolbar.add_top_bar(self.search_bar)
        motion = Gtk.EventControllerMotion()
        motion.connect("motion", self._on_reader_motion)
        self.reader_toolbar.add_controller(motion)

        # --- kenar çubuğu ---
        self.sidebar = Sidebar()
        self.sidebar.connect("page-activated",
                             lambda s, p: self.view.goto_page(p, history=False))
        self.sidebar.connect("outline-activated", self._on_outline_activated)

        self.split = Adw.OverlaySplitView(sidebar=self.sidebar, content=self.reader_toolbar,
                                          min_sidebar_width=160, max_sidebar_width=220,
                                          sidebar_width_fraction=0.17)
        self.split.set_show_sidebar(bool(self.settings.get("sidebar")))
        sidebar_btn.bind_property("active", self.split, "show-sidebar",
                                  GObject.BindingFlags.BIDIRECTIONAL
                                  | GObject.BindingFlags.SYNC_CREATE)
        sidebar_btn.set_active(bool(self.settings.get("sidebar")))
        self.split.connect("notify::show-sidebar", self._on_sidebar_toggled)
        self.reader_box = self.split
        return self.split

    def _build_osd(self):
        prev_b = Gtk.Button(icon_name="go-up-symbolic", tooltip_text="Önceki sayfa",
                            action_name="win.prev-page", css_classes=["flat", "circular"])
        next_b = Gtk.Button(icon_name="go-down-symbolic", tooltip_text="Sonraki sayfa",
                            action_name="win.next-page", css_classes=["flat", "circular"])
        self.page_entry = Gtk.Entry(width_chars=3, max_width_chars=5, xalign=0.5,
                                    input_purpose=Gtk.InputPurpose.DIGITS,
                                    css_classes=["page-entry", "numeric"],
                                    tooltip_text="Sayfaya git (Ctrl+L)")
        self.page_entry.connect("activate", self._on_page_entry)
        focus = Gtk.EventControllerFocus()
        focus.connect("leave", lambda c: self._update_page_label())
        self.page_entry.add_controller(focus)
        self.page_total = Gtk.Label(css_classes=["dim-label", "numeric", "page-total"])

        zoom_menu = Gio.Menu()
        fit = Gio.Menu()
        fit.append("Genişliğe Sığdır", "win.zoom-mode::fit-width")
        fit.append("Sayfaya Sığdır", "win.zoom-mode::fit-page")
        zoom_menu.append_section(None, fit)
        presets = Gio.Menu()
        for p in ZOOM_PRESETS:
            presets.append(f"%{p}", f"win.zoom-percent::{p}")
        zoom_menu.append_section(None, presets)
        self.zoom_button = Gtk.MenuButton(label="%100", menu_model=zoom_menu,
                                          css_classes=["flat", "numeric", "zoom-button"],
                                          tooltip_text="Yakınlaştırma", direction=Gtk.ArrowType.UP)
        zoom_out = Gtk.Button(icon_name="zoom-out-symbolic", tooltip_text="Uzaklaştır (Ctrl+−)",
                              action_name="win.zoom-out", css_classes=["flat", "circular"])
        zoom_in = Gtk.Button(icon_name="zoom-in-symbolic", tooltip_text="Yakınlaştır (Ctrl++)",
                             action_name="win.zoom-in", css_classes=["flat", "circular"])

        box = Gtk.Box(spacing=2, css_classes=["osd-bar"])
        box.append(prev_b)
        box.append(self.page_entry)
        box.append(self.page_total)
        box.append(next_b)
        box.append(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL, css_classes=["osd-sep"]))
        box.append(zoom_out)
        box.append(self.zoom_button)
        box.append(zoom_in)

        hover = Gtk.EventControllerMotion()
        hover.connect("enter", lambda *a: self._set_osd_hover(True))
        hover.connect("leave", lambda *a: self._set_osd_hover(False))
        box.add_controller(hover)

        self.osd = Gtk.Revealer(child=box, reveal_child=True, halign=Gtk.Align.CENTER,
                                valign=Gtk.Align.END, margin_bottom=20,
                                transition_type=Gtk.RevealerTransitionType.CROSSFADE,
                                transition_duration=220)
        self.osd.connect("notify::child-revealed",
                         lambda r, p: r.set_can_target(r.get_child_revealed()))
        return self.osd

    # ------------------------------------------------------------------
    # Eylemler
    # ------------------------------------------------------------------

    def _setup_actions(self):
        def add(name, cb, ptype=None):
            a = Gio.SimpleAction.new(name, GLib.VariantType(ptype) if ptype else None)
            a.connect("activate", cb)
            self.add_action(a)
            return a

        add("open", lambda a, p: self.choose_file())
        add("library", lambda a, p: self.show_library())
        add("print", lambda a, p: print_document(self))
        add("properties", lambda a, p: self._show_properties())
        add("reload", lambda a, p: self.reload())
        add("find", lambda a, p: self._start_find())
        add("find-next", lambda a, p: self._search_step(1))
        add("find-prev", lambda a, p: self._search_step(-1))
        add("zoom-in", lambda a, p: self.view.zoom_in())
        add("zoom-out", lambda a, p: self.view.zoom_out())
        add("zoom-reset", lambda a, p: self.view.set_zoom_mode("fit-width"))
        mode = Gio.SimpleAction.new_stateful("zoom-mode", GLib.VariantType("s"),
                                             GLib.Variant("s", "fit-width"))
        mode.connect("change-state", lambda a, v: self.view.set_zoom_mode(v.get_string()))
        self.add_action(mode)
        add("zoom-percent", lambda a, p: self.view.set_zoom_percent(float(p.get_string())), "s")
        add("rotate-left", lambda a, p: self.view.rotate(-90))
        add("rotate-right", lambda a, p: self.view.rotate(90))
        sidebar = Gio.SimpleAction.new("sidebar", None)
        sidebar.connect("activate", lambda a, p: self.split.set_show_sidebar(
            not self.split.get_show_sidebar()))
        self.add_action(sidebar)
        fs = Gio.SimpleAction.new_stateful("fullscreen", None, GLib.Variant("b", False))
        fs.connect("activate", lambda a, p: self.unfullscreen() if self.is_fullscreen()
                   else self.fullscreen())
        self.add_action(fs)
        add("back", lambda a, p: self.view.go_back())
        add("forward", lambda a, p: self.view.go_forward())
        add("goto-page", lambda a, p: self._focus_page_entry())
        add("next-page", lambda a, p: self.view.next_page())
        add("prev-page", lambda a, p: self.view.prev_page())
        add("copy", lambda a, p: self._copy())
        add("select-all", lambda a, p: self.view.select_all_page())
        add("close", lambda a, p: self.close())

    def _update_actions(self):
        has_doc = self.info is not None and self.stack.get_visible_child_name() == "reader"
        for name in DOC_ACTIONS:
            action = self.lookup_action(name)
            if action is not None:
                action.set_enabled(has_doc)
        self.lookup_action("fullscreen").set_enabled(True)
        self._update_history_actions()

    def _update_history_actions(self):
        has_doc = self.info is not None
        self.lookup_action("back").set_enabled(has_doc and self.view.can_go_back())
        self.lookup_action("forward").set_enabled(has_doc and self.view.can_go_forward())

    # ------------------------------------------------------------------
    # Dosya açma
    # ------------------------------------------------------------------

    def file_filters(self):
        store = Gio.ListStore(item_type=Gtk.FileFilter)
        docs = Gtk.FileFilter(name="Belgeler")
        for pattern in ("*.pdf", "*.epub", "*.md", "*.markdown", "*.docx", "*.xps",
                        "*.oxps", "*.cbz", "*.fb2", "*.mobi"):
            docs.add_suffix(pattern[2:])
        store.append(docs)
        for name, suffixes in (("PDF", ("pdf",)), ("EPUB", ("epub",)),
                               ("Markdown", ("md", "markdown")), ("Word (DOCX)", ("docx",))):
            f = Gtk.FileFilter(name=name)
            for s in suffixes:
                f.add_suffix(s)
            store.append(f)
        return store

    def choose_file(self):
        dialog = Gtk.FileDialog(title="Belge Aç", modal=True)
        dialog.set_filters(self.file_filters())
        if self.path:
            dialog.set_initial_folder(Gio.File.new_for_path(os.path.dirname(self.path)))
        dialog.open(self, None, self._on_file_chosen)

    def _on_file_chosen(self, dialog, result):
        try:
            f = dialog.open_finish(result)
        except GLib.Error:
            return
        if f and f.get_path():
            self.open_file(f.get_path())

    def has_document(self):
        return self.path is not None

    def open_file(self, path, password=None):
        path = os.path.realpath(path)
        if not os.path.isfile(path):
            self.toast(f"“{os.path.basename(path)}” bulunamadı")
            return
        if path != self.path:
            self._save_state()
        self.pending_path = path
        self._opening_reload = False
        self.backend.open(path, password)

    def reload(self):
        if self.path:
            self._opening_reload = True
            self.pending_path = self.path
            self.backend.open(self.path, self.password)

    def show_library(self):
        self._save_state()
        self._close_document()
        self.stack.set_visible_child_name("library")
        self.library_view.refresh()
        self._update_actions()

    def _close_document(self):
        if self.monitor is not None:
            self.monitor.cancel()
            self.monitor = None
        self.search_bar.set_search_mode(False)
        self.path = None
        self.info = None
        self.password = None
        self.view.close_document()
        if self.is_fullscreen():
            self.unfullscreen()

    def _on_opened(self, backend, info):
        keep = self._opening_reload and info["path"] == self.path
        self._opening_reload = False
        self.path = info["path"]
        self.password = backend.password
        self.info = info
        restore = None if keep else self.settings.get_file_state(self.path)
        self.view.set_document(backend, info["sizes"], restore, keep=keep)
        self.sidebar.set_document(backend, info, keep=keep)
        GLib.idle_add(lambda: self.sidebar.set_current(self.view.current_page) and False)
        if keep:
            self.toast("Belge yeniden yüklendi")
            if self.search_bar.get_search_mode():
                self._start_search(self.search_entry.get_text())
        else:
            self.settings.add_recent(self.path)
            meta_title = (info.get("metadata") or {}).get("title", "")
            self.library.opened(self.path, info["page_count"], meta_title)
            self.search_bar.set_search_mode(False)
            self._watch_file()
        self.stack.set_visible_child_name("reader")
        self._update_title()
        self._update_page_label()
        self._on_zoom_changed(self.view)
        self._update_actions()
        self._show_osd()
        if not keep:
            self.view.grab_focus()

    def _on_needs_password(self, backend, retry):
        path = self.pending_path
        dialogs.ask_password(self, os.path.basename(path), retry,
                             lambda pw: self.open_file(path, pw))

    def _on_error(self, backend, message):
        name = os.path.basename(self.pending_path or "")
        self.toast(f"“{name}” açılamadı: {message}")

    def _on_crashed(self, backend):
        now = time.monotonic()
        if self.path and now - self._last_crash > 10:
            self._last_crash = now
            self.toast("Render süreci yeniden başlatıldı")
            self._opening_reload = True
            self.pending_path = self.path
            backend.open(self.path, self.password)
        elif self.path:
            self.toast("Bu belge render edilirken sorun çıkıyor")

    def _on_rendered(self, backend, key, tex):
        if key[0] == "t":
            self.sidebar.on_rendered(key, tex)
        else:
            self.view.on_rendered(key, tex)

    def _watch_file(self):
        if self.monitor is not None:
            self.monitor.cancel()
        try:
            self.monitor = Gio.File.new_for_path(self.path).monitor_file(
                Gio.FileMonitorFlags.WATCH_MOVES, None)
            self.monitor.connect("changed", self._on_file_changed)
        except GLib.Error:
            self.monitor = None

    def _on_file_changed(self, monitor, f, other, event):
        if event in (Gio.FileMonitorEvent.CHANGES_DONE_HINT, Gio.FileMonitorEvent.CREATED,
                     Gio.FileMonitorEvent.RENAMED, Gio.FileMonitorEvent.MOVED_IN):
            if self._reload_id:
                GLib.source_remove(self._reload_id)
            self._reload_id = GLib.timeout_add(400, self._reload_cb)

    def _reload_cb(self):
        self._reload_id = 0
        if self.path and os.path.exists(self.path):
            self.reload()
        return GLib.SOURCE_REMOVE

    def _on_drop(self, target, value, x, y):
        files = [f.get_path() for f in value.get_files() if f.get_path()]
        if not files:
            return False
        self.open_file(files[0])
        app = self.get_application()
        for extra in files[1:]:
            app.open_in_new_window(extra)
        return True

    # ------------------------------------------------------------------
    # Durum
    # ------------------------------------------------------------------

    def _save_state(self):
        if self.path and self.info:
            state = self.view.get_state()
            if state:
                state["time"] = int(time.time())
                self.settings.set_file_state(self.path, state)

    def _save_state_later(self):
        if self._state_id:
            GLib.source_remove(self._state_id)
        self._state_id = GLib.timeout_add(1200, self._save_state_cb)

    def _save_state_cb(self):
        self._state_id = 0
        self._save_state()
        return GLib.SOURCE_REMOVE

    def _on_close_request(self, *args):
        self._save_state()
        if not self.is_maximized() and not self.is_fullscreen():
            w, h = self.get_default_size()
            self.settings.set("window", [w, h, False])
        else:
            w, h, _ = self.settings.get("window")
            self.settings.set("window", [w, h, self.is_maximized()])
        self.settings.save_now()
        self.library.save_now()
        self.backend.shutdown()
        return False

    def _update_title(self):
        if self.stack.get_visible_child_name() == "reader" and self.path:
            name = display_name(self.path)
            meta = ((self.info or {}).get("metadata") or {}).get("title", "").strip()
            self.title_widget.set_title(name)
            self.title_widget.set_subtitle(meta if meta and meta != name else "")
            self.set_title(f"{name} — {APP_NAME}")
        else:
            self.set_title(f"Kitaplık — {APP_NAME}")

    # ------------------------------------------------------------------
    # Tema
    # ------------------------------------------------------------------

    def _on_setting_changed(self, settings, key):
        if key in ("page_theme", "custom_bg", "custom_fg", "preserve_images", "vibrance"):
            self._apply_theme()

    def _apply_theme(self):
        s = self.settings
        theme = themes.find(s.get("page_theme"), s.get("custom_bg"), s.get("custom_fg"))
        dark_ui = Adw.StyleManager.get_default().get_dark()
        if theme.id == themes.ORIGINAL:
            self.view.set_theme(None, None, False)
        else:
            a, offset = themes.color_matrix(theme.bg, theme.fg, float(s.get("vibrance")))
            self.view.set_theme(themes.gsk_floats(a), offset, bool(s.get("preserve_images")))

        page_bg = themes.hex_to_rgb(theme.bg)
        if theme.id != themes.ORIGINAL and themes.is_dark(theme.bg):
            # Koyu sayfa teması: zemin sayfanın biraz daha koyusu, okuma alanı bütünleşik görünür.
            base = themes.mix(page_bg, (0.0, 0.0, 0.0), 0.38)
            shadow = _rgba(0, 0, 0, 0.6)
        elif dark_ui:
            base = themes.mix((0.13, 0.13, 0.14), page_bg, 0.06)
            shadow = _rgba(0, 0, 0, 0.55)
        else:
            base = themes.mix((0.87, 0.87, 0.88), page_bg, 0.18)
            shadow = _rgba(0, 0, 0, 0.22)
        self.view.set_colors(_rgba(*base), shadow)
        self.sidebar.set_theme(self.view.matrix, shadow)

    # ------------------------------------------------------------------
    # Sayfa ve yakınlaştırma göstergeleri
    # ------------------------------------------------------------------

    def _on_page_changed(self, view, page):
        self._update_page_label()
        self.sidebar.set_current(page)
        self._save_state_later()

    def _update_page_label(self):
        n = self.view.n_pages
        if not self.page_entry.has_focus() or not self.page_entry.get_realized():
            self.page_entry.set_text(str(self.view.current_page + 1) if n else "")
        self.page_total.set_label(f"/ {n}" if n else "")
        self.page_entry.set_width_chars(max(2, len(str(n))))

    def _on_page_entry(self, entry):
        text = entry.get_text().strip()
        if text.isdigit():
            self.view.goto_page(int(text) - 1, history=True)
        self.view.grab_focus()
        self._update_page_label()

    def _focus_page_entry(self):
        self._show_osd()
        self.page_entry.grab_focus()
        self.page_entry.select_region(0, -1)

    def _on_zoom_changed(self, view):
        self.zoom_button.set_label(f"%{round(view.zoom_percent)}")
        self.lookup_action("zoom-mode").set_state(GLib.Variant("s", view.zoom_mode))
        self._save_state_later()

    def _on_outline_activated(self, sidebar, page, y):
        self.view.goto_page(page, None if y < 0 else y, history=True)
        if self.split.get_collapsed():
            self.split.set_show_sidebar(False)

    def _on_sidebar_toggled(self, split, pspec):
        self.settings.set("sidebar", split.get_show_sidebar())

    # --- yüzen araç çubuğu ---

    def _show_osd(self):
        self.osd.set_reveal_child(True)
        if self._osd_id:
            GLib.source_remove(self._osd_id)
        self._osd_id = GLib.timeout_add(OSD_HIDE_MS, self._hide_osd)

    def _hide_osd(self):
        self._osd_id = 0
        popover = self.zoom_button.get_popover()
        busy = self._osd_hover or self.page_entry.has_focus() or (
            popover is not None and popover.get_visible())
        if busy:
            self._osd_id = GLib.timeout_add(OSD_HIDE_MS, self._hide_osd)
        else:
            self.osd.set_reveal_child(False)
        return GLib.SOURCE_REMOVE

    def _set_osd_hover(self, hover):
        self._osd_hover = hover
        if hover:
            self._show_osd()

    # --- tam ekran ---

    def _on_fullscreen_changed(self, *args):
        fs = self.is_fullscreen()
        self.lookup_action("fullscreen").set_state(GLib.Variant("b", fs))
        self.reader_toolbar.set_reveal_top_bars(not fs)

    def _on_reader_motion(self, controller, x, y):
        if self.is_fullscreen():
            if y < 6:
                self.reader_toolbar.set_reveal_top_bars(True)
            elif y > 140 and not self.search_bar.get_search_mode():
                self.reader_toolbar.set_reveal_top_bars(False)

    # ------------------------------------------------------------------
    # Arama
    # ------------------------------------------------------------------

    def _start_find(self):
        self.search_bar.set_search_mode(True)
        self.search_entry.grab_focus()
        self.search_entry.select_region(0, -1)

    def _on_search_mode(self, bar, pspec):
        if not bar.get_search_mode():
            self.search_id += 1
            self.backend.search_cancel()
            self.view.clear_search()
            self.search_count.set_label("")
            self.view.grab_focus()
        elif self.is_fullscreen():
            self.reader_toolbar.set_reveal_top_bars(True)

    def _on_search_changed(self, entry):
        self._start_search(entry.get_text())

    def _start_search(self, text):
        self.search_id += 1
        self.backend.search_cancel()
        self.view.clear_search()
        self.search_entry.remove_css_class("error")
        text = text.strip()
        if not text or not self.info:
            self.search_count.set_label("")
            self._searching = False
            return
        self._searching = True
        self._search_jumped = False
        self.search_count.set_label("Aranıyor…")
        self.backend.search(self.search_id, text, self.view.current_page)

    def _on_search_hits(self, backend, sid, page, rects):
        if sid != self.search_id:
            return
        self.view.add_hits(page, rects)
        if not self._search_jumped:
            self._search_jumped = True
            self.view.select_hit(self.view.first_hit_from(self.view.current_page))
        self._update_search_count()

    def _on_search_done(self, backend, sid):
        if sid != self.search_id:
            return
        self._searching = False
        self._update_search_count()
        if not self.view.hit_order:
            self.search_entry.add_css_class("error")

    def _update_search_count(self):
        total = len(self.view.hit_order)
        if not total:
            self.search_count.set_label("Aranıyor…" if self._searching else "Bulunamadı")
            return
        cur = self.view.cur_hit + 1
        self.search_count.set_label(f"{cur} / {total}{'+' if self._searching else ''}")

    def _search_step(self, direction):
        if not self.view.hit_order:
            return
        self.view.select_hit(self.view.cur_hit + direction)
        self._update_search_count()

    def _on_search_key(self, controller, keyval, keycode, state):
        if keyval in (Gdk.KEY_Return, Gdk.KEY_KP_Enter) and state & Gdk.ModifierType.SHIFT_MASK:
            self._search_step(-1)
            return True
        return False

    # ------------------------------------------------------------------
    # Diğer
    # ------------------------------------------------------------------

    def _on_window_key(self, controller, keyval, keycode, state):
        # Bu denetleyici kabarcık aşamasında çalışır: odaktaki metin kutusu (arama,
        # sayfa numarası) Ctrl+C / Ctrl+A / Ctrl+← gibi tuşları önce kendisi kullanır.
        reader = self.stack.get_visible_child_name() == "reader" and self.info is not None
        ctrl = bool(state & Gdk.ModifierType.CONTROL_MASK)
        if keyval == Gdk.KEY_Escape and self.is_fullscreen():
            self.unfullscreen()
            return True
        if not reader:
            return False
        if keyval == Gdk.KEY_Home and state & Gdk.ModifierType.ALT_MASK:
            self.show_library()
        elif ctrl and keyval in (Gdk.KEY_c, Gdk.KEY_C, Gdk.KEY_Insert):
            self._copy()
        elif ctrl and keyval in (Gdk.KEY_a, Gdk.KEY_A):
            self.view.select_all_page()
        elif ctrl and keyval == Gdk.KEY_Left:
            self.view.rotate(-90)
        elif ctrl and keyval == Gdk.KEY_Right:
            self.view.rotate(90)
        else:
            return False
        return True

    def _copy(self):
        focus = self.get_focus()
        if isinstance(focus, Gtk.Text) or isinstance(focus, Gtk.Editable):
            focus.activate_action("clipboard.copy", None)
            return
        text = self.view.selected_text()
        if text:
            self.get_clipboard().set(text)
            self.toast("Metin kopyalandı")

    def _on_open_uri(self, view, uri):
        if "://" not in uri and not uri.startswith("mailto:"):
            if uri.startswith("www."):
                uri = "https://" + uri
            elif self.path:
                uri = Gio.File.new_for_path(
                    os.path.join(os.path.dirname(self.path), uri)).get_uri()
        Gtk.UriLauncher(uri=uri).launch(self, None, None)

    def _show_properties(self):
        if self.info:
            dialogs.show_properties(self, self.info, self.info["sizes"][self.view.current_page])

    def toast(self, text):
        self.toasts.add_toast(Adw.Toast(title=text, timeout=3))

    def toast_obj(self, toast):
        self.toasts.add_toast(toast)
