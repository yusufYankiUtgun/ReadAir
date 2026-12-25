"""Kenar çubuğu: temalı küçük resimler ve içindekiler."""

from collections import OrderedDict

from gi.repository import Adw, Gio, GLib, GObject, Graphene, Gsk, Gtk

from .view import WHITE, _rgba, rounded

THUMB_W = 112
THUMB_BUDGET = 16 * 1024 * 1024


class ThumbView(Gtk.Widget):
    __gtype_name__ = "RaThumbView"

    def __init__(self, sidebar):
        super().__init__()
        self.sidebar = sidebar
        self.page = -1
        self.add_css_class("thumb")

    def set_page(self, page):
        self.page = page
        self.queue_resize()
        self.queue_draw()

    def do_measure(self, orientation, for_size):
        if orientation == Gtk.Orientation.HORIZONTAL:
            return THUMB_W, THUMB_W, -1, -1
        h = round(THUMB_W * self.sidebar.aspect(self.page))
        return h, h, -1, -1

    def do_snapshot(self, s):
        w, h = self.get_width(), self.get_height()
        r = Graphene.Rect().init(0, 0, w, h)
        rr = rounded(r, 3)
        s.append_outset_shadow(rr, self.sidebar.shadow, 0, 1, 0, 4)
        s.push_rounded_clip(rr)
        if self.sidebar.matrix:
            s.push_color_matrix(*self.sidebar.matrix)
        tex = self.sidebar.texture(self.page)
        if tex is None:
            s.append_color(WHITE, r)
        else:
            s.append_scaled_texture(tex, Gsk.ScalingFilter.TRILINEAR, r)
        if self.sidebar.matrix:
            s.pop()
        s.pop()


class OutlineItem(GObject.Object):
    __gtype_name__ = "RaOutlineItem"

    def __init__(self, title, page, y):
        super().__init__()
        self.title = title
        self.page = page
        self.y = y
        self.children = Gio.ListStore(item_type=OutlineItem)


class Sidebar(Adw.Bin):
    __gtype_name__ = "RaSidebar"

    __gsignals__ = {
        "page-activated": (GObject.SignalFlags.RUN_FIRST, None, (int,)),
        "outline-activated": (GObject.SignalFlags.RUN_FIRST, None, (int, float)),
    }

    def __init__(self):
        super().__init__()
        self.backend = None
        self.doc_id = 0
        self.sizes = []
        self.thumbs = OrderedDict()  # sayfa -> (doc_id, texture)
        self.thumb_bytes = 0
        self.bound = {}  # ThumbView -> sayfa
        self.matrix = None
        self.shadow = _rgba(0, 0, 0, 0.25)
        self._req_source = 0
        self._guard = False

        self.stack = Adw.ViewStack()
        self.stack.add_titled_with_icon(self._build_thumbs(), "thumbs", "Sayfalar",
                                        "view-grid-symbolic")
        self.stack.add_titled_with_icon(self._build_outline(), "outline", "İçindekiler",
                                        "view-list-bullet-symbolic")

        # Dar kenar çubuğunda yazılar sığmadığı için yalnızca simgeli bağlı düğmeler.
        self.switcher = Gtk.Box(css_classes=["linked"], halign=Gtk.Align.CENTER)
        group = None
        for name, icon, tip in (("thumbs", "view-grid-symbolic", "Sayfalar"),
                                ("outline", "view-list-bullet-symbolic", "İçindekiler")):
            b = Gtk.ToggleButton(icon_name=icon, tooltip_text=tip, group=group)
            b.connect("toggled", self._on_switch, name)
            group = group or b
            self.switcher.append(b)
        self._switch_buttons = {"thumbs": group, "outline": self.switcher.get_last_child()}
        group.set_active(True)
        self.title_label = Gtk.Label(label="Sayfalar", css_classes=["heading"])
        title_stack = Gtk.Stack()
        title_stack.add_named(self.switcher, "switcher")
        title_stack.add_named(self.title_label, "label")
        self.title_stack = title_stack

        header = Adw.HeaderBar(title_widget=title_stack, show_end_title_buttons=False)
        tv = Adw.ToolbarView(content=self.stack)
        tv.add_top_bar(header)
        self.set_child(tv)

    def _on_switch(self, button, name):
        if button.get_active():
            self.stack.set_visible_child_name(name)

    # --- küçük resimler ---

    def _build_thumbs(self):
        self.thumb_model = Gtk.StringList()
        self.thumb_sel = Gtk.SingleSelection(model=self.thumb_model)
        self.thumb_sel.connect("selection-changed", self._on_thumb_selected)

        factory = Gtk.SignalListItemFactory()
        factory.connect("setup", self._thumb_setup)
        factory.connect("bind", self._thumb_bind)
        factory.connect("unbind", self._thumb_unbind)

        self.thumb_list = Gtk.ListView(model=self.thumb_sel, factory=factory,
                                       css_classes=["thumbnails", "navigation-sidebar"])
        sw = Gtk.ScrolledWindow(child=self.thumb_list, vexpand=True,
                                hscrollbar_policy=Gtk.PolicyType.NEVER)
        return sw

    def _thumb_setup(self, factory, item):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6,
                      halign=Gtk.Align.CENTER, css_classes=["thumb-box"])
        tv = ThumbView(self)
        tv.set_halign(Gtk.Align.CENTER)
        label = Gtk.Label(css_classes=["caption", "numeric", "thumb-label"])
        box.append(tv)
        box.append(label)
        item.set_child(box)

    def _thumb_bind(self, factory, item):
        box = item.get_child()
        tv = box.get_first_child()
        label = box.get_last_child()
        page = item.get_position()
        tv.set_page(page)
        label.set_label(str(page + 1))
        self.bound[tv] = page
        self._queue_thumb_requests()

    def _thumb_unbind(self, factory, item):
        tv = item.get_child().get_first_child()
        self.bound.pop(tv, None)
        tv.set_page(-1)

    def aspect(self, page):
        if 0 <= page < len(self.sizes):
            w, h = self.sizes[page]
            return h / max(1.0, w)
        return 1.414

    def texture(self, page):
        t = self.thumbs.get(page)
        return t[1] if t else None

    def _queue_thumb_requests(self):
        if not self._req_source:
            self._req_source = GLib.timeout_add(30, self._send_thumb_requests)

    def _send_thumb_requests(self):
        self._req_source = 0
        if self.backend is None:
            return GLib.SOURCE_REMOVE
        scale_factor = self.get_scale_factor()
        reqs = []
        for page in sorted(set(self.bound.values())):
            t = self.thumbs.get(page)
            if t and t[0] == self.doc_id:
                self.thumbs.move_to_end(page)
                continue
            w, _ = self.sizes[page]
            scale = round(THUMB_W * scale_factor / max(1.0, w), 4)
            reqs.append((("t", self.doc_id, page, scale), page, scale, 0, None))
        self.backend.want_thumbs(reqs)
        return GLib.SOURCE_REMOVE

    def on_rendered(self, key, tex):
        if key[1] != self.doc_id:
            return
        page = key[2]
        old = self.thumbs.pop(page, None)
        if old:
            self.thumb_bytes -= old[1].get_width() * old[1].get_height() * 3
        self.thumbs[page] = (self.doc_id, tex)
        self.thumb_bytes += tex.get_width() * tex.get_height() * 3
        keep = set(self.bound.values())
        for p in list(self.thumbs):
            if self.thumb_bytes <= THUMB_BUDGET:
                break
            if p not in keep:
                t = self.thumbs.pop(p)
                self.thumb_bytes -= t[1].get_width() * t[1].get_height() * 3
        for tv, p in self.bound.items():
            if p == page:
                tv.queue_draw()

    def _on_thumb_selected(self, sel, position, n_items):
        if not self._guard:
            self.emit("page-activated", sel.get_selected())

    def set_current(self, page):
        if not 0 <= page < self.thumb_model.get_n_items() or self.thumb_sel.get_selected() == page:
            return
        self._guard = True
        self.thumb_sel.set_selected(page)
        self._guard = False
        if self.get_mapped() and hasattr(self.thumb_list, "scroll_to"):
            self.thumb_list.scroll_to(page, Gtk.ListScrollFlags.NONE, None)

    # --- içindekiler ---

    def _build_outline(self):
        self.outline_root = Gio.ListStore(item_type=OutlineItem)
        self.outline_model = Gtk.TreeListModel.new(self.outline_root, False, False,
                                                   self._outline_children)
        sel = Gtk.NoSelection(model=self.outline_model)
        factory = Gtk.SignalListItemFactory()
        factory.connect("setup", self._outline_setup)
        factory.connect("bind", self._outline_bind)
        lv = Gtk.ListView(model=sel, factory=factory, single_click_activate=True,
                          css_classes=["navigation-sidebar", "outline"])
        lv.connect("activate", self._on_outline_activate)
        return Gtk.ScrolledWindow(child=lv, vexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER)

    @staticmethod
    def _outline_children(item):
        return item.children if item.children.get_n_items() else None

    def _outline_setup(self, factory, item):
        expander = Gtk.TreeExpander()
        box = Gtk.Box(spacing=8)
        title = Gtk.Label(xalign=0, hexpand=True, ellipsize=3)  # Pango.EllipsizeMode.END
        num = Gtk.Label(css_classes=["dim-label", "numeric", "caption"])
        box.append(title)
        box.append(num)
        expander.set_child(box)
        item.set_child(expander)

    def _outline_bind(self, factory, item):
        expander = item.get_child()
        row = item.get_item()
        expander.set_list_row(row)
        it = row.get_item()
        box = expander.get_child()
        title, num = box.get_first_child(), box.get_last_child()
        title.set_label(it.title)
        title.set_tooltip_text(it.title)
        num.set_label(str(it.page + 1) if it.page >= 0 else "")

    def _on_outline_activate(self, lv, position):
        row = self.outline_model.get_item(position)
        it = row.get_item()
        if it.page >= 0:
            self.emit("outline-activated", it.page, it.y if it.y is not None else -1.0)

    def _set_outline(self, toc):
        self.outline_root.remove_all()
        stack = [(0, self.outline_root)]
        for lvl, title, page, y in toc:
            item = OutlineItem(title.strip() or "—", page, y)
            while len(stack) > 1 and stack[-1][0] >= lvl:
                stack.pop()
            stack[-1][1].append(item)
            stack.append((lvl, item.children))
        has = bool(toc)
        self.stack.get_page(self.stack.get_child_by_name("outline")).set_visible(has)
        self.title_stack.set_visible_child_name("switcher" if has else "label")
        if not has:
            self._switch_buttons["thumbs"].set_active(True)
        # Kısa içindekilerde ilk seviyeyi aç.
        if has and len(toc) <= 40:
            for i in range(self.outline_model.get_n_items() - 1, -1, -1):
                row = self.outline_model.get_row(i)
                if row and row.get_depth() == 0:
                    row.set_expanded(True)

    # --- belge ---

    def set_document(self, backend, info, keep=False):
        self.backend = backend
        self.doc_id += 1
        self.sizes = info["sizes"]
        n = len(self.sizes)
        if not keep:
            self.thumbs.clear()
            self.thumb_bytes = 0
        self._guard = True
        old = self.thumb_model.get_n_items()
        if old != n:
            self.thumb_model.splice(0, old, [str(i + 1) for i in range(n)])
        self._guard = False
        self._set_outline(info.get("toc") or [])
        self._queue_thumb_requests()
        for tv in self.bound:
            tv.queue_resize()

    def set_theme(self, matrix, shadow):
        self.matrix = matrix
        self.shadow = shadow
        for tv in self.bound:
            tv.queue_draw()
