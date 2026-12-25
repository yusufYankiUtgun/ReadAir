"""Kitaplık: kapaklı PDF kartları ve sanal klasörler.

Klasörler yalnızca uygulamanın kaydıdır; dosyalar diskte oldukları yerde kalır.
Bir klasörü silmek ya da bir PDF'i kitaplıktan kaldırmak dosyayı silmez.
"""

import hashlib
import json
import os
import time
import uuid

from gi.repository import Adw, Gdk, Gio, GLib, GObject, Graphene, Gsk, Gtk

from . import APP_ID
from . import dialogs

DATA_DIR = os.path.join(GLib.get_user_data_dir(), "readair")
LIB_FILE = os.path.join(DATA_DIR, "library.json")
COVER_DIR = os.path.join(GLib.get_user_cache_dir(), "readair", "covers")
COVER_W = 300
CARD_W = 148
CARD_H = 200
RECENT_LIMIT = 40

SUPPORTED = (".pdf", ".epub", ".md", ".markdown", ".docx", ".xps", ".oxps", ".cbz", ".fb2", ".mobi")


def is_supported(path):
    return path.lower().endswith(SUPPORTED)


def display_name(path):
    name = os.path.basename(path)
    stem, ext = os.path.splitext(name)
    return stem if ext.lower() in SUPPORTED else name


def _mtime(path):
    try:
        return os.path.getmtime(path)
    except OSError:
        return None


class LibraryStore(GObject.Object):
    __gsignals__ = {
        "changed": (GObject.SignalFlags.RUN_FIRST, None, ()),
    }

    def __init__(self):
        super().__init__()
        self.folders = []  # [{"id": str, "name": str}]
        self.items = {}  # yol -> {"folder", "added", "opened", "pages", "title"}
        self._save_id = 0
        try:
            with open(LIB_FILE, encoding="utf-8") as f:
                data = json.load(f)
            self.folders = [f for f in data.get("folders", []) if "id" in f and "name" in f]
            self.items = {p: v for p, v in data.get("items", {}).items() if isinstance(v, dict)}
        except (OSError, ValueError):
            pass

    # --- kayıt ---

    def _changed(self):
        if not self._save_id:
            self._save_id = GLib.timeout_add(600, self._save_cb)
        self.emit("changed")

    def _save_cb(self):
        self._save_id = 0
        self.save_now()
        return GLib.SOURCE_REMOVE

    def save_now(self):
        if self._save_id:
            GLib.source_remove(self._save_id)
            self._save_id = 0
        try:
            os.makedirs(DATA_DIR, exist_ok=True)
            tmp = LIB_FILE + ".tmp"
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump({"folders": self.folders, "items": self.items}, f,
                          ensure_ascii=False, indent=1)
            os.replace(tmp, LIB_FILE)
        except OSError:
            pass

    # --- öğeler ---

    def add(self, path, folder=None):
        if path in self.items:
            if folder is not None:
                self.items[path]["folder"] = folder
                self._changed()
            return False
        self.items[path] = {"folder": folder, "added": time.time(), "opened": 0,
                            "pages": 0, "title": ""}
        self._changed()
        return True

    def opened(self, path, pages, title):
        item = self.items.setdefault(path, {"folder": None, "added": time.time()})
        item["opened"] = time.time()
        item["pages"] = pages
        item["title"] = title or ""
        self._changed()

    def remove(self, path):
        if self.items.pop(path, None) is not None:
            try:
                os.remove(self.cover_path(path))
            except OSError:
                pass
            self._changed()

    def move(self, path, folder):
        item = self.items.get(path)
        if item is not None and item.get("folder") != folder:
            item["folder"] = folder
            self._changed()

    def set_meta(self, path, pages, title, failed=False):
        item = self.items.get(path)
        if item is None:
            return
        if failed:
            item["cover_failed"] = _mtime(path)
        else:
            item.pop("cover_failed", None)
            item["pages"] = pages or item.get("pages", 0)
            if title and not item.get("title"):
                item["title"] = title
        self._changed()

    # --- klasörler ---

    def create_folder(self, name):
        fid = uuid.uuid4().hex[:10]
        self.folders.append({"id": fid, "name": name})
        self._changed()
        return fid

    def rename_folder(self, fid, name):
        for f in self.folders:
            if f["id"] == fid:
                f["name"] = name
                self._changed()

    def delete_folder(self, fid):
        self.folders = [f for f in self.folders if f["id"] != fid]
        for item in self.items.values():
            if item.get("folder") == fid:
                item["folder"] = None
        self._changed()

    def folder_name(self, fid):
        for f in self.folders:
            if f["id"] == fid:
                return f["name"]
        return None

    def count(self, fid):
        return sum(1 for v in self.items.values() if v.get("folder") == fid)

    # --- kapaklar ---

    @staticmethod
    def cover_path(path):
        return os.path.join(COVER_DIR, hashlib.sha1(path.encode()).hexdigest() + ".png")

    def cover_state(self, path):
        """'ok' | 'missing' (dosya yok) | 'failed' | 'stale' (üretilmeli)."""
        mtime = _mtime(path)
        if mtime is None:
            return "missing"
        item = self.items.get(path, {})
        if item.get("cover_failed") == mtime:
            return "failed"
        cover_mtime = _mtime(self.cover_path(path))
        if cover_mtime is not None and cover_mtime >= mtime:
            return "ok"
        return "stale"


# ----------------------------------------------------------------------
# Arayüz
# ----------------------------------------------------------------------


class CoverView(Gtk.Widget):
    """Sabit boyutlu kapak: sayfanın üst kısmını kırparak gösterir (belgenin başlığı görünsün)."""

    __gtype_name__ = "RaCoverView"

    def __init__(self):
        super().__init__(overflow=Gtk.Overflow.HIDDEN)
        self.texture = None

    def set_texture(self, texture):
        self.texture = texture
        self.queue_draw()

    def do_measure(self, orientation, for_size):
        size = CARD_W if orientation == Gtk.Orientation.HORIZONTAL else CARD_H
        return size, size, -1, -1

    def do_snapshot(self, s):
        if self.texture is None:
            return
        w, h = self.get_width(), self.get_height()
        tw, th = self.texture.get_width(), self.texture.get_height()
        scale = max(w / tw, h / th)
        dw, dh = tw * scale, th * scale
        s.push_clip(Graphene.Rect().init(0, 0, w, h))
        s.append_scaled_texture(self.texture, Gsk.ScalingFilter.TRILINEAR,
                                Graphene.Rect().init((w - dw) / 2, 0, dw, dh))
        s.pop()


class BookCard(Gtk.Box):
    __gtype_name__ = "RaBookCard"

    def __init__(self, view, path, item, progress):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8,
                         css_classes=["book-card"], width_request=CARD_W,
                         halign=Gtk.Align.CENTER, valign=Gtk.Align.START)
        self.view = view
        self.path = path

        self.picture = CoverView()
        ext = os.path.splitext(path)[1].lstrip(".").upper() or "PDF"
        placeholder = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6,
                              valign=Gtk.Align.CENTER, css_classes=["cover-placeholder"])
        placeholder.append(Gtk.Image(icon_name="x-office-document-symbolic", pixel_size=40))
        placeholder.append(Gtk.Label(label=ext, css_classes=["caption-heading"]))
        self.cover_stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        self.cover_stack.add_named(placeholder, "placeholder")
        self.cover_stack.add_named(self.picture, "picture")

        cover = Gtk.Overlay(child=self.cover_stack, css_classes=["book-cover"],
                            halign=Gtk.Align.CENTER, overflow=Gtk.Overflow.HIDDEN)
        if progress is not None:
            bar = Gtk.ProgressBar(fraction=progress, valign=Gtk.Align.END,
                                  css_classes=["book-progress"])
            cover.add_overlay(bar)
        self.missing = not os.path.exists(path)
        if self.missing:
            self.add_css_class("missing")
            cover.add_overlay(Gtk.Image(icon_name="dialog-warning-symbolic",
                                        css_classes=["missing-badge"],
                                        halign=Gtk.Align.END, valign=Gtk.Align.START))
        self.cover = cover
        self.append(cover)

        title = Gtk.Label(label=display_name(path), xalign=0, wrap=True,
                          wrap_mode=2, lines=2, ellipsize=3, max_width_chars=1,
                          width_request=CARD_W, css_classes=["book-title"])
        self.append(title)

        pages = item.get("pages") or 0
        if self.missing:
            sub = "Dosya bulunamadı"
        elif progress is not None:
            sub = f"%{round(progress * 100)} · {pages} sayfa" if pages else f"%{round(progress * 100)}"
        else:
            sub = f"{pages} sayfa" if pages else "Okunmadı"
        self.append(Gtk.Label(label=sub, xalign=0, ellipsize=3, max_width_chars=1,
                              width_request=CARD_W,
                              css_classes=["caption", "dim-label", "numeric"]))
        meta_title = item.get("title") or ""
        self.set_tooltip_text(f"{meta_title}\n{path}" if meta_title else path)

        menu_click = Gtk.GestureClick(button=Gdk.BUTTON_SECONDARY)
        menu_click.connect("pressed", lambda g, n, x, y: self.view.show_card_menu(self, x, y))
        self.add_controller(menu_click)
        long_press = Gtk.GestureLongPress()
        long_press.connect("pressed", lambda g, x, y: self.view.show_card_menu(self, x, y))
        self.add_controller(long_press)

        drag = Gtk.DragSource(actions=Gdk.DragAction.MOVE | Gdk.DragAction.COPY)
        drag.connect("prepare", self._on_drag_prepare)
        drag.connect("drag-begin", self._on_drag_begin)
        self.add_controller(drag)

        self.load_cover()

    def load_cover(self):
        cover = LibraryStore.cover_path(self.path)
        if os.path.exists(cover):
            try:
                self.picture.set_texture(Gdk.Texture.new_from_filename(cover))
            except GLib.Error:
                return
            self.cover_stack.set_visible_child_name("picture")

    def _on_drag_prepare(self, source, x, y):
        value = GObject.Value(GObject.TYPE_STRING, self.path)
        return Gdk.ContentProvider.new_for_value(value)

    def _on_drag_begin(self, source, drag):
        source.set_icon(Gtk.WidgetPaintable.new(self.cover), CARD_W // 2, CARD_H // 2)


class SidebarRow(Gtk.ListBoxRow):
    __gtype_name__ = "RaLibrarySidebarRow"

    def __init__(self, key, icon, title, count=None):
        super().__init__(css_classes=["library-row"])
        self.key = key
        box = Gtk.Box(spacing=12)
        box.append(Gtk.Image(icon_name=icon))
        self.label = Gtk.Label(label=title, xalign=0, hexpand=True, ellipsize=3)
        box.append(self.label)
        self.count = Gtk.Label(css_classes=["dim-label", "numeric", "caption"])
        if count is not None:
            self.count.set_label(str(count))
        box.append(self.count)
        self.set_child(box)


class LibraryView(Adw.Bin):
    __gtype_name__ = "RaLibraryView"

    def __init__(self, window):
        super().__init__()
        self.window = window
        self.store = window.library
        self.settings = window.settings
        self.selected = "all"  # "all" | "recent" | klasör kimliği
        self.cards = {}
        self.filter_text = ""

        self._setup_actions()
        self.split = Adw.OverlaySplitView(sidebar=self._build_sidebar(),
                                          content=self._build_content(),
                                          min_sidebar_width=200, max_sidebar_width=260,
                                          sidebar_width_fraction=0.22)
        self.split.set_show_sidebar(bool(self.settings.get("library_sidebar")))
        self.split.bind_property("show-sidebar", self._sidebar_btn, "active",
                                 GObject.BindingFlags.BIDIRECTIONAL
                                 | GObject.BindingFlags.SYNC_CREATE)
        self.split.connect("notify::show-sidebar", lambda s, p: self.settings.set(
            "library_sidebar", s.get_show_sidebar()))
        self.set_child(self.split)

        self.store.connect("changed", lambda s: self._schedule_refresh())
        self.settings.connect("changed", self._on_setting_changed)
        window.backend.connect("cover", self._on_cover)
        self._refresh_id = 0
        self._rebuild_sidebar()
        self.refresh()

    # --- eylemler ---

    def _setup_actions(self):
        group = Gio.SimpleActionGroup()

        def add(name, cb, ptype=None):
            a = Gio.SimpleAction.new(name, GLib.VariantType(ptype) if ptype else None)
            a.connect("activate", cb)
            group.add_action(a)

        add("add", lambda a, p: self.add_files())
        add("new-folder", lambda a, p: self.new_folder())
        add("open", lambda a, p: self._open(p.get_string()), "s")
        add("move", lambda a, p: self._move(*p.unpack()), "(ss)")
        add("reveal", lambda a, p: self._reveal(p.get_string()), "s")
        add("remove", lambda a, p: self._remove(p.get_string()), "s")
        add("rename-folder", lambda a, p: self.rename_folder(p.get_string()), "s")
        add("delete-folder", lambda a, p: self.delete_folder(p.get_string()), "s")
        sort = Gio.SimpleAction.new_stateful(
            "sort", GLib.VariantType("s"), GLib.Variant("s", self.settings.get("library_sort")))
        sort.connect("change-state", self._on_sort)
        group.add_action(sort)
        self.insert_action_group("lib", group)

    # --- kenar çubuğu ---

    def _build_sidebar(self):
        self.listbox = Gtk.ListBox(css_classes=["navigation-sidebar"])
        self.listbox.connect("row-selected", self._on_row_selected)
        self.listbox.set_header_func(self._row_header)

        new_btn = Gtk.Button(css_classes=["flat"], action_name="lib.new-folder",
                             margin_start=6, margin_end=6, margin_bottom=6, margin_top=6)
        content = Adw.ButtonContent(icon_name="folder-new-symbolic", label="Yeni Klasör")
        new_btn.set_child(content)

        header = Adw.HeaderBar(show_end_title_buttons=False,
                               title_widget=Adw.WindowTitle(title="Kitaplık"))
        tv = Adw.ToolbarView(content=Gtk.ScrolledWindow(child=self.listbox, vexpand=True,
                                                        hscrollbar_policy=Gtk.PolicyType.NEVER))
        tv.add_top_bar(header)
        bottom = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        bottom.append(new_btn)
        tv.add_bottom_bar(bottom)
        return tv

    def _row_header(self, row, before):
        if isinstance(row, SidebarRow) and row.key not in ("all", "recent") and \
                (before is None or before.key in ("all", "recent")):
            row.set_header(Gtk.Label(label="Klasörler", xalign=0,
                                     css_classes=["heading", "dim-label", "sidebar-heading"]))
        else:
            row.set_header(None)

    def _rebuild_sidebar(self):
        self._rebuilding = True
        while (child := self.listbox.get_first_child()) is not None:
            self.listbox.remove(child)
        rows = [SidebarRow("all", "view-grid-symbolic", "Tüm Belgeler", len(self.store.items)),
                SidebarRow("recent", "document-open-recent-symbolic", "Son Okunanlar")]
        for f in self.store.folders:
            row = SidebarRow(f["id"], "folder-symbolic", f["name"], self.store.count(f["id"]))
            self._attach_folder_row(row)
            rows.append(row)
        rows[0].set_tooltip_text("Belgeleri buraya bırakmak klasörden çıkarır")
        self._attach_drop(rows[0], None)
        selected = None
        for row in rows:
            self.listbox.append(row)
            if row.key == self.selected:
                selected = row
        if selected is None:
            self.selected = "all"
            selected = rows[0]
        self.listbox.select_row(selected)
        self._rebuilding = False

    def _attach_folder_row(self, row):
        self._attach_drop(row, row.key)
        click = Gtk.GestureClick(button=Gdk.BUTTON_SECONDARY)
        click.connect("pressed", lambda g, n, x, y: self._folder_menu(row, x, y))
        row.add_controller(click)

    def _attach_drop(self, row, folder):
        target = Gtk.DropTarget.new(GObject.TYPE_NONE, Gdk.DragAction.MOVE | Gdk.DragAction.COPY)
        target.set_gtypes([GObject.TYPE_STRING, Gdk.FileList])
        target.connect("enter", lambda *a: (row.add_css_class("drop-hover"), Gdk.DragAction.MOVE)[1])
        target.connect("leave", lambda *a: row.remove_css_class("drop-hover"))
        target.connect("drop", lambda t, value, x, y: self._on_drop(row, folder, value))
        row.add_controller(target)

    def _on_drop(self, row, folder, value):
        row.remove_css_class("drop-hover")
        if isinstance(value, str):
            if value in self.store.items:
                self.store.move(value, folder)
                where = self.store.folder_name(folder) if folder else "Klasörsüz"
                self.window.toast(f"“{display_name(value)}” → {where}")
                return True
            return False
        paths = [f.get_path() for f in value.get_files() if f.get_path()]
        self._add_paths(paths, folder)
        return True

    def _folder_menu(self, row, x, y):
        menu = Gio.Menu()
        menu.append("Yeniden Adlandır…", f"lib.rename-folder('{row.key}')")
        menu.append("Klasörü Sil", f"lib.delete-folder('{row.key}')")
        self._popup(menu, row, x, y)

    def _on_row_selected(self, listbox, row):
        if row is None or getattr(self, "_rebuilding", False):
            return
        self.selected = row.key
        self.refresh()

    # --- içerik ---

    def _build_content(self):
        sidebar_btn = Gtk.ToggleButton(icon_name="sidebar-show-symbolic",
                                       tooltip_text="Kenar Çubuğu")
        add_btn = Gtk.Button(icon_name="list-add-symbolic", tooltip_text="Belge Ekle",
                             action_name="lib.add")
        self.title = Adw.WindowTitle()

        sort_menu = Gio.Menu()
        sort_menu.append("Son Okunan", "lib.sort::recent")
        sort_menu.append("Ada Göre", "lib.sort::name")
        sort_menu.append("Eklenme Tarihi", "lib.sort::added")
        sort_btn = Gtk.MenuButton(icon_name="view-sort-descending-symbolic",
                                  menu_model=sort_menu, tooltip_text="Sırala")

        self.search_entry = Gtk.SearchEntry(placeholder_text="Kitaplıkta ara",
                                            width_chars=30)
        self.search_entry.connect("search-changed", self._on_search)
        self.search_bar = Gtk.SearchBar(child=self.search_entry)
        self.search_bar.connect_entry(self.search_entry)
        search_btn = Gtk.ToggleButton(icon_name="system-search-symbolic",
                                      tooltip_text="Ara")
        search_btn.bind_property("active", self.search_bar, "search-mode-enabled",
                                 GObject.BindingFlags.BIDIRECTIONAL)

        header = Adw.HeaderBar(title_widget=self.title)
        header.pack_start(sidebar_btn)
        header.pack_start(add_btn)
        header.pack_end(self.window.make_menu_button(library=True))
        header.pack_end(sort_btn)
        header.pack_end(search_btn)

        self.flowbox = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE,
                                   activate_on_single_click=True, homogeneous=True,
                                   column_spacing=20, row_spacing=28,
                                   min_children_per_line=1, max_children_per_line=12,
                                   valign=Gtk.Align.START, css_classes=["library-grid"])
        self.flowbox.connect("child-activated", self._on_card_activated)
        grid_scroller = Gtk.ScrolledWindow(child=self.flowbox, vexpand=True,
                                           hscrollbar_policy=Gtk.PolicyType.NEVER)

        self.empty = Adw.StatusPage()
        self.empty_button = Gtk.Button(label="Belge Ekle", halign=Gtk.Align.CENTER,
                                       action_name="lib.add",
                                       css_classes=["pill", "suggested-action"])
        self.empty.set_child(self.empty_button)

        self.content_stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        self.content_stack.add_named(grid_scroller, "grid")
        self.content_stack.add_named(self.empty, "empty")

        drop = Gtk.DropTarget.new(Gdk.FileList, Gdk.DragAction.COPY)
        drop.connect("drop", self._on_files_dropped)
        self.content_stack.add_controller(drop)

        tv = Adw.ToolbarView(content=self.content_stack)
        tv.add_top_bar(header)
        tv.add_top_bar(self.search_bar)
        self._sidebar_btn = sidebar_btn
        return tv

    def _schedule_refresh(self):
        if not self._refresh_id:
            self._refresh_id = GLib.idle_add(self._do_refresh)

    def _do_refresh(self):
        self._refresh_id = 0
        self._rebuild_sidebar()
        self.refresh()
        return GLib.SOURCE_REMOVE

    def _on_setting_changed(self, settings, key):
        if key == "library_sort":
            self.refresh()

    def _visible_items(self):
        items = self.store.items
        sel = self.selected
        if sel == "all":
            paths = list(items)
        elif sel == "recent":
            paths = [p for p, v in items.items() if v.get("opened")]
        else:
            paths = [p for p, v in items.items() if v.get("folder") == sel]
        if self.filter_text:
            q = self.filter_text.casefold()
            paths = [p for p in paths
                     if q in display_name(p).casefold() or q in (items[p].get("title") or "").casefold()]
        mode = "recent" if sel == "recent" else self.settings.get("library_sort")
        if mode == "name":
            paths.sort(key=lambda p: display_name(p).casefold())
        elif mode == "added":
            paths.sort(key=lambda p: items[p].get("added", 0), reverse=True)
        else:
            paths.sort(key=lambda p: (items[p].get("opened", 0), items[p].get("added", 0)),
                       reverse=True)
        if sel == "recent":
            paths = paths[:RECENT_LIMIT]
        return paths

    def refresh(self):
        paths = self._visible_items()
        sel = self.selected
        if sel == "all":
            name = "Tüm Belgeler"
        elif sel == "recent":
            name = "Son Okunanlar"
        else:
            name = self.store.folder_name(sel) or "Klasör"
        self.title.set_title(name)
        self.title.set_subtitle(f"{len(paths)} belge" if paths else "")

        self.flowbox.remove_all()
        self.cards = {}
        for p in paths:
            item = self.store.items[p]
            state = self.window.settings.get_file_state(p)
            pages = item.get("pages") or 0
            progress = None
            if state and pages:
                page = int(state.get("page", 0))
                progress = 1.0 if page >= pages - 1 else (page + float(state.get("frac", 0))) / pages
                if progress < 0.01:
                    progress = None
            card = BookCard(self, p, item, progress)
            self.flowbox.append(card)
            self.cards[p] = card

        if paths:
            self.content_stack.set_visible_child_name("grid")
        else:
            self._set_empty_state()
            self.content_stack.set_visible_child_name("empty")
        self._request_covers(paths)

    def _set_empty_state(self):
        if self.filter_text:
            self.empty.set_icon_name("system-search-symbolic")
            self.empty.set_title("Sonuç yok")
            self.empty.set_description("Başka bir arama dene.")
            self.empty_button.set_visible(False)
        elif self.selected == "recent":
            self.empty.set_icon_name("document-open-recent-symbolic")
            self.empty.set_title("Henüz bir şey okumadın")
            self.empty.set_description("Açtığın belgeler burada görünür.")
            self.empty_button.set_visible(False)
        elif self.selected == "all":
            self.empty.set_icon_name(APP_ID)
            self.empty.set_title("Kitaplığın boş")
            self.empty.set_description(
                "PDF, EPUB, Markdown ya da DOCX eklemek için aşağıdaki düğmeye tıkla "
                "ya da dosyaları buraya sürükle.")
            self.empty_button.set_visible(True)
        else:
            self.empty.set_icon_name("folder-symbolic")
            self.empty.set_title("Bu klasör boş")
            self.empty.set_description(
                "Kartları soldaki klasöre sürükleyerek ya da sağ tık menüsündeki "
                "“Klasöre Taşı” ile buraya ekleyebilirsin.")
            self.empty_button.set_visible(True)

    def _request_covers(self, paths):
        jobs = []
        os.makedirs(COVER_DIR, exist_ok=True)
        for p in paths:
            if self.store.cover_state(p) == "stale":
                jobs.append((p, LibraryStore.cover_path(p), COVER_W))
        if jobs:
            self.window.backend.covers(jobs)

    def _on_cover(self, backend, path, png, ok, pages, title):
        if ok:
            item = self.store.items.get(path)
            if item is not None:
                item["pages"] = pages or item.get("pages", 0)
                if title and not item.get("title"):
                    item["title"] = title
                item.pop("cover_failed", None)
                self.store.save_now()
        else:
            item = self.store.items.get(path)
            if item is not None:
                item["cover_failed"] = _mtime(path)
                self.store.save_now()
        card = self.cards.get(path)
        if card is not None and ok:
            card.load_cover()

    # --- kart eylemleri ---

    def _on_card_activated(self, flowbox, child):
        self._open(child.get_child().path)

    def _open(self, path):
        if not os.path.exists(path):
            self.window.toast(f"“{display_name(path)}” bulunamadı. Taşınmış ya da silinmiş olabilir.")
            return
        self.window.open_file(path)

    def show_card_menu(self, card, x, y):
        path = card.path
        menu = Gio.Menu()
        menu.append("Aç", self._target("lib.open", path))
        move = Gio.Menu()
        current = self.store.items.get(path, {}).get("folder")
        if current:
            move.append("Klasörden Çıkar", self._target("lib.move", (path, "")))
        for f in self.store.folders:
            if f["id"] != current:
                move.append(f["name"], self._target("lib.move", (path, f["id"])))
        move.append("Yeni Klasör…", self._target("lib.move", (path, "\x00new")))
        menu.append_submenu("Klasöre Taşı", move)
        section = Gio.Menu()
        section.append("Dosya Konumunu Aç", self._target("lib.reveal", path))
        section.append("Kitaplıktan Kaldır", self._target("lib.remove", path))
        menu.append_section(None, section)
        self._popup(menu, card, x, y)

    @staticmethod
    def _target(action, value):
        v = GLib.Variant("(ss)", value) if isinstance(value, tuple) else GLib.Variant("s", value)
        return f"{action}({v.print_(True)})"

    def _popup(self, menu, widget, x, y):
        pop = Gtk.PopoverMenu.new_from_model(menu)
        pop.set_parent(widget)
        pop.set_has_arrow(False)
        rect = Gdk.Rectangle()
        rect.x, rect.y, rect.width, rect.height = int(x), int(y), 1, 1
        pop.set_pointing_to(rect)
        pop.connect("closed", lambda p: GLib.idle_add(lambda: p.unparent() and False))
        pop.popup()

    def _move(self, path, folder):
        if folder == "\x00new":
            dialogs.ask_text(self.window, "Yeni Klasör", "Klasör adı", "", "Oluştur",
                             lambda name: self._move(path, self.store.create_folder(name)))
            return
        self.store.move(path, folder or None)
        where = self.store.folder_name(folder) if folder else "Klasörsüz"
        self.window.toast(f"“{display_name(path)}” → {where}")

    def _reveal(self, path):
        launcher = Gtk.FileLauncher(file=Gio.File.new_for_path(path))
        launcher.open_containing_folder(self.window, None, None)

    def _remove(self, path):
        self.store.remove(path)
        toast = Adw.Toast(title=f"“{display_name(path)}” kitaplıktan kaldırıldı",
                          button_label="Geri Al", timeout=5)
        item_folder = self.selected if self.selected not in ("all", "recent") else None
        toast.connect("button-clicked", lambda t: self.store.add(path, item_folder))
        self.window.toast_obj(toast)

    # --- klasör eylemleri ---

    def new_folder(self):
        def create(name):
            self.selected = self.store.create_folder(name)
            self._schedule_refresh()
        dialogs.ask_text(self.window, "Yeni Klasör", "Klasör adı", "", "Oluştur", create)

    def rename_folder(self, fid):
        name = self.store.folder_name(fid) or ""
        dialogs.ask_text(self.window, "Klasörü Yeniden Adlandır", "Klasör adı", name,
                         "Yeniden Adlandır", lambda n: self.store.rename_folder(fid, n))

    def delete_folder(self, fid):
        name = self.store.folder_name(fid) or ""
        dialogs.confirm(self.window, f"“{name}” silinsin mi?",
                        "İçindeki belgeler kitaplıkta kalır; diskteki dosyalar silinmez.",
                        "Sil", lambda: self.store.delete_folder(fid), destructive=True)

    # --- ekleme ---

    def add_files(self):
        dialog = Gtk.FileDialog(title="Belge Ekle", modal=True)
        dialog.set_filters(self.window.file_filters())
        dialog.open_multiple(self.window, None, self._on_files_chosen)

    def _on_files_chosen(self, dialog, result):
        try:
            files = dialog.open_multiple_finish(result)
        except GLib.Error:
            return
        paths = [files.get_item(i).get_path() for i in range(files.get_n_items())]
        self._add_paths([p for p in paths if p], self._current_folder())

    def _current_folder(self):
        return self.selected if self.selected not in ("all", "recent") else None

    def _on_files_dropped(self, target, value, x, y):
        paths = [f.get_path() for f in value.get_files() if f.get_path()]
        self._add_paths(paths, self._current_folder())
        return True

    def _add_paths(self, paths, folder):
        added = 0
        for p in paths:
            if os.path.isdir(p):
                for root, _, names in os.walk(p):
                    for n in sorted(names):
                        if is_supported(n):
                            added += self.store.add(os.path.realpath(os.path.join(root, n)), folder)
            elif is_supported(p):
                added += self.store.add(os.path.realpath(p), folder)
        if added:
            self.window.toast(f"{added} belge eklendi")
        elif paths:
            self.window.toast("Yeni belge eklenmedi (zaten kitaplıkta ya da desteklenmiyor)")

    def _on_search(self, entry):
        self.filter_text = entry.get_text().strip()
        self.refresh()

    def _on_sort(self, action, value):
        action.set_state(value)
        self.settings.set("library_sort", value.get_string())
