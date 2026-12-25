"""PdfView: sanal yerleşimli, sürekli kaydırmalı sayfa görüntüleyici.

Yalnızca görünen sayfalar çizilir. Tema, sayfalar çizilirken GPU renk
matrisiyle uygulanır; arama ve seçim katmanları matristen sonra çizildiği için
renkleri her temada aynı kalır.
"""

import bisect
import math
import time
from collections import OrderedDict

from gi.repository import Gdk, GLib, GObject, Graphene, Gsk, Gtk

MARGIN = 20
GAP = 16
RADIUS = 3
MAX_FULL_PIXELS = 4_500_000
CACHE_BUDGET = 64 * 1024 * 1024
MIN_ZOOM, MAX_ZOOM = 0.1, 10.0
PT_TO_PX = 96 / 72  # %100 yakınlaştırma = gerçek boyut
ZOOM_STEP = 1.2


def _rgba(r, g, b, a=1.0):
    c = Gdk.RGBA()
    c.red, c.green, c.blue, c.alpha = r, g, b, a
    return c


WHITE = _rgba(1, 1, 1)
HIT = _rgba(1.0, 0.78, 0.0, 0.38)
HIT_CURRENT = _rgba(1.0, 0.47, 0.0, 0.58)
SELECTION = _rgba(0.21, 0.52, 0.89, 0.34)


def rounded(rect, radius):
    """Gsk.RoundedRect sade bir C yapısı: geçici nesneyi zincirlemek bozuk bellek bırakır."""
    rr = Gsk.RoundedRect()
    rr.init_from_rect(rect, radius)
    return rr


def _clamp(v, lo, hi):
    return max(lo, min(hi, v))


def rot_point(x, y, w, h, rot):
    """Sayfa noktası -> kullanıcı döndürmesi uygulanmış nokta (saat yönü)."""
    if rot == 90:
        return h - y, x
    if rot == 180:
        return w - x, h - y
    if rot == 270:
        return y, w - x
    return x, y


def unrot_point(x, y, w, h, rot):
    if rot == 90:
        return y, h - x
    if rot == 180:
        return w - x, h - y
    if rot == 270:
        return w - y, x
    return x, y


def _norm(ax, ay, bx, by):
    return min(ax, bx), min(ay, by), max(ax, bx), max(ay, by)


def rot_rect(r, w, h, rot):
    ax, ay = rot_point(r[0], r[1], w, h, rot)
    bx, by = rot_point(r[2], r[3], w, h, rot)
    return _norm(ax, ay, bx, by)


def _contains(outer, inner):
    return (outer[0] <= inner[0] + 0.5 and outer[1] <= inner[1] + 0.5
            and outer[2] >= inner[2] - 0.5 and outer[3] >= inner[3] - 0.5)


class PdfView(Gtk.Widget, Gtk.Scrollable):
    __gtype_name__ = "RaPdfView"

    __gsignals__ = {
        "page-changed": (GObject.SignalFlags.RUN_FIRST, None, (int,)),
        "zoom-changed": (GObject.SignalFlags.RUN_FIRST, None, ()),
        "open-uri": (GObject.SignalFlags.RUN_FIRST, None, (str,)),
        "selection-changed": (GObject.SignalFlags.RUN_FIRST, None, (bool,)),
        "history-changed": (GObject.SignalFlags.RUN_FIRST, None, ()),
        "activity": (GObject.SignalFlags.RUN_FIRST, None, ()),
    }

    # --- Gtk.Scrollable ---

    def _get_hadj(self):
        return self._hadj

    def _set_hadj(self, adj):
        self._set_adjustment("h", adj)

    def _get_vadj(self):
        return self._vadj

    def _set_vadj(self, adj):
        self._set_adjustment("v", adj)

    hadjustment = GObject.Property(type=Gtk.Adjustment, getter=_get_hadj, setter=_set_hadj)
    vadjustment = GObject.Property(type=Gtk.Adjustment, getter=_get_vadj, setter=_set_vadj)
    hscroll_policy = GObject.Property(type=Gtk.ScrollablePolicy,
                                      default=Gtk.ScrollablePolicy.MINIMUM)
    vscroll_policy = GObject.Property(type=Gtk.ScrollablePolicy,
                                      default=Gtk.ScrollablePolicy.MINIMUM)

    def __init__(self):
        self._hadj = None
        self._vadj = None
        self._adj_handlers = {}
        super().__init__()
        self.set_focusable(True)
        self.set_overflow(Gtk.Overflow.HIDDEN)
        self.add_css_class("pdf-view")

        self.backend = None
        self.doc_id = 0
        self.sizes = []
        self.rotation = 0
        self.zoom_mode = "fit-width"
        self.zoom = 1.0
        self._max_w = self._max_h = 1.0

        self._ys, self._pws, self._phs = [], [], []
        self._content_w = self._content_h = 0
        self._layout_size = (-1, -1)

        self.tex = OrderedDict()  # sayfa -> (doc_id, scale, rot, texture)
        self.detail = {}  # sayfa -> (doc_id, scale, rot, clip, texture)
        self.cache_bytes = 0
        self.info = {}

        self.matrix = None
        self.preserve_images = True
        self.bg = _rgba(0.9, 0.9, 0.9)
        self.shadow = _rgba(0, 0, 0, 0.2)

        self.hits = {}
        self.hit_order = []
        self.cur_hit = -1

        self.sel = None  # ((p0, i0), (p1, i1)) — sıralı değil, kullanırken sıralanır
        self._sel_rects = {}

        self._current_page = -1
        self._req_source = 0
        self._req_delayed = False
        self._last_want = None
        self._pending_restore = None
        self._history, self._future = [], []
        self._anim = None
        self._tick_id = 0
        self._pointer = (0.0, 0.0)
        self._cursor = None
        self._n_press = 1
        self._dragging = False
        self._drag_start = (0.0, 0.0)
        self._sel_anchor = None
        self._autoscroll_id = 0
        self._autoscroll_speed = 0.0
        self._pan_start = None
        self._pinch_zoom0 = 1.0

        self._setup_controllers()

    # ------------------------------------------------------------------
    # Ayarlar / ayarlamalar
    # ------------------------------------------------------------------

    def _set_adjustment(self, which, adj):
        old = self._hadj if which == "h" else self._vadj
        if old is adj:
            return
        if old is not None and which in self._adj_handlers:
            old.disconnect(self._adj_handlers.pop(which))
        if which == "h":
            self._hadj = adj
        else:
            self._vadj = adj
        if adj is not None:
            self._adj_handlers[which] = adj.connect("value-changed", self._on_scrolled)
        self._configure_adjustments()

    def _configure_adjustments(self):
        w, h = self.get_width(), self.get_height()
        if self._vadj is not None:
            upper = max(self._content_h, h)
            self._vadj.configure(_clamp(self._vadj.get_value(), 0, max(0, upper - h)),
                                 0, upper, 48, max(1, h * 0.9), h)
        if self._hadj is not None:
            upper = max(self._content_w, w)
            self._hadj.configure(_clamp(self._hadj.get_value(), 0, max(0, upper - w)),
                                 0, upper, 48, max(1, w * 0.9), w)

    @property
    def hval(self):
        return self._hadj.get_value() if self._hadj else 0.0

    @property
    def vval(self):
        return self._vadj.get_value() if self._vadj else 0.0

    # ------------------------------------------------------------------
    # Belge
    # ------------------------------------------------------------------

    def set_document(self, backend, sizes, restore=None, keep=False):
        """Yeni belge ya da yeniden yükleme (keep=True: eski dokular yeniden
        render edilene kadar gösterilir, konum korunur)."""
        anchor = self._doc_anchor(0, 0) if keep and self._ys else None
        self.backend = backend
        self.doc_id += 1
        self.sizes = list(sizes)
        n = len(self.sizes)
        if keep:
            for i in [p for p in self.tex if p >= n]:
                self._drop_tex(i)
        else:
            self.tex.clear()
            self.cache_bytes = 0
            self.rotation = 0
            self.zoom_mode = "fit-width"
            self._history, self._future = [], []
            self._current_page = -1
        self.detail.clear()
        self.info.clear()
        self.clear_search()
        self.clear_selection()
        self._last_want = None
        self._update_max_size()
        if restore:
            self._pending_restore = restore
            self.rotation = restore.get("rotation", 0) % 360
            self._update_max_size()
        self._layout_size = (-1, -1)
        if self.get_width() > 0:
            self._relayout()
            if self._pending_restore:
                self._apply_restore()
            elif anchor:
                self._restore_anchor(anchor, 0, 0)
            elif not keep:
                self._vadj and self._vadj.set_value(0)
        self._update_current_page()
        self._queue_requests()
        self.queue_draw()
        self.emit("history-changed")

    def close_document(self):
        self.sizes = []
        self.tex.clear()
        self.detail.clear()
        self.info.clear()
        self.cache_bytes = 0
        self._ys = []
        self._content_w = self._content_h = 0
        self._configure_adjustments()
        self.queue_draw()

    @property
    def n_pages(self):
        return len(self.sizes)

    @property
    def current_page(self):
        return max(0, self._current_page)

    def _update_max_size(self):
        if not self.sizes:
            self._max_w = self._max_h = 1.0
            return
        sw = [self._disp_size(i) for i in range(len(self.sizes))]
        self._max_w = max(s[0] for s in sw)
        self._max_h = max(s[1] for s in sw)

    def _disp_size(self, i):
        w, h = self.sizes[i]
        return (h, w) if self.rotation in (90, 270) else (w, h)

    # ------------------------------------------------------------------
    # Yerleşim
    # ------------------------------------------------------------------

    def _fit_zoom(self, mode, w, h):
        avail_w = max(50, w - 2 * MARGIN)
        avail_h = max(50, h - 2 * MARGIN)
        if mode == "fit-page":
            return min(avail_w / self._max_w, avail_h / self._max_h)
        return avail_w / self._max_w

    def _relayout(self):
        w, h = self.get_width(), self.get_height()
        if not self.sizes or w <= 0:
            return
        old_zoom = self.zoom
        if self.zoom_mode != "free":
            self.zoom = _clamp(self._fit_zoom(self.zoom_mode, w, h), MIN_ZOOM, MAX_ZOOM)
        z = self.zoom
        ys, pws, phs = [], [], []
        y = MARGIN
        maxpw = 0
        for i in range(len(self.sizes)):
            dw, dh = self._disp_size(i)
            pw, ph = max(1, round(dw * z)), max(1, round(dh * z))
            ys.append(y)
            pws.append(pw)
            phs.append(ph)
            y += ph + GAP
            maxpw = max(maxpw, pw)
        self._ys, self._pws, self._phs = ys, pws, phs
        self._content_h = y - GAP + MARGIN
        self._content_w = maxpw + 2 * MARGIN
        self._layout_size = (w, h)
        self._configure_adjustments()
        if abs(old_zoom - z) > 1e-6:
            self.emit("zoom-changed")

    def do_measure(self, orientation, for_size):
        return 0, 400, -1, -1

    def do_size_allocate(self, width, height, baseline):
        if not self.sizes:
            self._configure_adjustments()
            return
        if (width, height) != self._layout_size:
            anchor = None
            if self._ys and self._layout_size[0] > 0:
                anchor = self._doc_anchor(width / 2, 0)
            self._relayout()
            if self._pending_restore:
                self._apply_restore()
            elif anchor:
                self._restore_anchor(anchor, width / 2, 0)
            self._queue_requests(120 if anchor else 0)
        else:
            self._configure_adjustments()

    def _page_at(self, cy):
        if not self._ys:
            return 0
        i = bisect.bisect_right(self._ys, cy) - 1
        return _clamp(i, 0, len(self._ys) - 1)

    def _page_x(self, i):
        inner = max(self.get_width(), self._content_w)
        return (inner - self._pws[i]) // 2

    def _visible_pages(self):
        if not self._ys:
            return []
        h = self.get_height()
        top = self.vval
        i = self._page_at(top)
        if self._ys[i] + self._phs[i] < top and i + 1 < len(self._ys):
            i += 1
        out = []
        while i < len(self._ys) and self._ys[i] < top + h:
            out.append(i)
            i += 1
        return out

    def _page_widget_rect(self, i):
        return (self._page_x(i) - self.hval, self._ys[i] - self.vval,
                self._pws[i], self._phs[i])

    def _doc_anchor(self, ax, ay):
        """Ekrandaki (ax, ay) noktasının belge içindeki yeri (zoom'dan bağımsız)."""
        if not self._ys:
            return None
        cy = self.vval + ay
        i = self._page_at(cy)
        fy = (cy - self._ys[i]) / self._phs[i]
        fx = (self.hval + ax - self._page_x(i)) / self._pws[i]
        return i, fx, fy

    def _restore_anchor(self, anchor, ax, ay):
        if not anchor or not self._ys:
            return
        i, fx, fy = anchor
        i = _clamp(i, 0, len(self._ys) - 1)
        if self._vadj:
            self._vadj.set_value(self._ys[i] + fy * self._phs[i] - ay)
        if self._hadj:
            self._hadj.set_value(self._page_x(i) + fx * self._pws[i] - ax)

    # ------------------------------------------------------------------
    # Durum kaydet / geri yükle
    # ------------------------------------------------------------------

    def get_state(self):
        if not self._ys:
            return None
        i = self._page_at(self.vval)
        return {
            "page": i,
            "frac": round((self.vval - self._ys[i]) / self._phs[i], 4),
            "zoom_mode": self.zoom_mode,
            "zoom": round(self.zoom, 4),
            "rotation": self.rotation,
        }

    def _apply_restore(self):
        r = self._pending_restore
        self._pending_restore = None
        mode = r.get("zoom_mode", "fit-width")
        if mode not in ("fit-width", "fit-page", "free"):
            mode = "fit-width"
        self.zoom_mode = mode
        if mode == "free":
            self.zoom = _clamp(float(r.get("zoom", 1.0)), MIN_ZOOM, MAX_ZOOM)
        self._relayout()
        page = _clamp(int(r.get("page", 0)), 0, len(self.sizes) - 1)
        frac = float(r.get("frac", 0.0))
        if self._vadj:
            self._vadj.set_value(self._ys[page] + frac * self._phs[page])
        self.emit("zoom-changed")

    # ------------------------------------------------------------------
    # Tema
    # ------------------------------------------------------------------

    def set_theme(self, floats, offset, preserve_images):
        if floats is None:
            self.matrix = None
        else:
            m = Graphene.Matrix().init_from_float(floats)
            o = Graphene.Vec4().init(offset[0], offset[1], offset[2], 0.0)
            self.matrix = (m, o)
        self.preserve_images = preserve_images
        self.queue_draw()

    def set_colors(self, bg, shadow):
        self.bg = bg
        self.shadow = shadow
        self.queue_draw()

    # ------------------------------------------------------------------
    # Render istekleri
    # ------------------------------------------------------------------

    def _device_scale(self):
        native = self.get_native()
        if native is not None:
            surface = native.get_surface()
            if surface is not None and hasattr(surface, "get_scale"):
                return surface.get_scale()
        return float(self.get_scale_factor())

    def _target_scale(self):
        return self.zoom * self._device_scale()

    def _full_scale(self, i, target):
        w, h = self.sizes[i]
        return min(target, math.sqrt(MAX_FULL_PIXELS / max(1.0, w * h)))

    def _queue_requests(self, delay=0):
        if self._req_source:
            if delay == 0 and self._req_delayed:
                return  # zoom sürerken bekleyen gecikmeli isteği bozma
            GLib.source_remove(self._req_source)
        self._req_delayed = bool(delay)
        if delay:
            self._req_source = GLib.timeout_add(delay, self._send_requests)
        else:
            self._req_source = GLib.idle_add(self._send_requests)

    def _send_requests(self):
        self._req_source = 0
        self._req_delayed = False
        if self.backend is None or not self._ys:
            return GLib.SOURCE_REMOVE
        vis = self._visible_pages()
        if not vis:
            return GLib.SOURCE_REMOVE
        target = round(self._target_scale(), 4)
        center = self.vval + self.get_height() / 2
        order = sorted(vis, key=lambda i: abs(self._ys[i] + self._phs[i] / 2 - center))
        n = len(self.sizes)
        prefetch = [p for p in (vis[-1] + 1, vis[0] - 1, vis[-1] + 2) if 0 <= p < n]

        def full_req(i):
            fs = round(self._full_scale(i, target), 4)
            t = self.tex.get(i)
            if t and t[0] == self.doc_id and t[2] == self.rotation and abs(t[1] - fs) < 1e-3:
                return None
            return (("v", self.doc_id, i, fs, self.rotation), i, fs, self.rotation, None)

        reqs = [r for r in map(full_req, order) if r]

        visible = set(vis)
        for p in [p for p in self.detail if p not in visible]:
            del self.detail[p]
        for i in order:
            if target <= self._full_scale(i, target) * 1.01:
                self.detail.pop(i, None)
                continue
            need = self._visible_clip(i, 0.0)
            d = self.detail.get(i)
            if (d and d[0] == self.doc_id and d[2] == self.rotation
                    and abs(d[1] - target) < 1e-3 and _contains(d[3], need)):
                continue
            clip = self._visible_clip(i, 0.35)
            reqs.append((("d", self.doc_id, i, target, self.rotation, clip),
                         i, target, self.rotation, clip))

        reqs += [r for r in map(full_req, prefetch) if r]
        if reqs != self._last_want:
            self._last_want = reqs
            self.backend.want(reqs)
        return GLib.SOURCE_REMOVE

    def _visible_clip(self, i, margin):
        """Sayfanın ekranda görünen kısmı, sayfa koordinatlarında (pt)."""
        x, y, pw, ph = self._page_widget_rect(i)
        w, h = self.get_width(), self.get_height()
        dw, dh = self._disp_size(i)
        sx, sy = pw / dw, ph / dh
        mx, my = w * margin, h * margin
        x0 = _clamp((-x - mx) / sx, 0, dw)
        x1 = _clamp((w - x + mx) / sx, 0, dw)
        y0 = _clamp((-y - my) / sy, 0, dh)
        y1 = _clamp((h - y + my) / sy, 0, dh)
        pw_, ph_ = self.sizes[i]
        ax, ay = unrot_point(x0, y0, pw_, ph_, self.rotation)
        bx, by = unrot_point(x1, y1, pw_, ph_, self.rotation)
        r = _norm(ax, ay, bx, by)
        return (math.floor(r[0]), math.floor(r[1]), math.ceil(r[2]), math.ceil(r[3]))

    def on_rendered(self, key, tex):
        kind = key[0]
        if key[1] != self.doc_id:
            return
        i = key[2]
        if i >= len(self.sizes):
            return
        if kind == "v":
            if key[4] != self.rotation:
                return
            self._drop_tex(i)
            self.tex[i] = (self.doc_id, key[3], key[4], tex)
            self.cache_bytes += tex.get_width() * tex.get_height() * 3
            self._evict()
        elif kind == "d":
            if key[4] != self.rotation:
                return
            self.detail[i] = (self.doc_id, key[3], key[4], key[5], tex)
        if i in self._visible_pages():
            self.queue_draw()

    def on_pageinfo(self, page, info):
        self.info[page] = info
        if page in self._visible_pages():
            self.queue_draw()

    def _drop_tex(self, i):
        old = self.tex.pop(i, None)
        if old:
            t = old[3]
            self.cache_bytes -= t.get_width() * t.get_height() * 3

    def _evict(self):
        if self.cache_bytes <= CACHE_BUDGET:
            return
        keep = set(self._visible_pages())
        for i in list(self.tex):
            if self.cache_bytes <= CACHE_BUDGET:
                break
            if i not in keep:
                self._drop_tex(i)

    # ------------------------------------------------------------------
    # Çizim
    # ------------------------------------------------------------------

    def do_snapshot(self, s):
        w, h = self.get_width(), self.get_height()
        s.append_color(self.bg, Graphene.Rect().init(0, 0, w, h))
        if not self.sizes or not self._ys:
            return
        rects = {}
        for i in self._visible_pages():
            x, y, pw, ph = self._page_widget_rect(i)
            rects[i] = Graphene.Rect().init(x, y, pw, ph)
        scale = self._device_scale()

        for r in rects.values():
            s.append_outset_shadow(rounded(r, RADIUS),
                                   self.shadow, 0, 1, 0, 8)

        if self.matrix:
            s.push_color_matrix(*self.matrix)
        for i, r in rects.items():
            s.push_rounded_clip(rounded(r, RADIUS))
            self._draw_page(s, i, r, scale)
            s.pop()
        if self.matrix:
            s.pop()

        if self.matrix and self.preserve_images:
            for i, r in rects.items():
                info = self.info.get(i)
                if not info or not info["images"]:
                    continue
                s.push_rounded_clip(rounded(r, RADIUS))
                for im in info["images"]:
                    s.push_clip(self._to_widget(i, im, r))
                    self._draw_page(s, i, r, scale)
                    s.pop()
                s.pop()

        for i, r in rects.items():
            for j, hr in enumerate(self.hits.get(i, ())):
                cur = (self.cur_hit >= 0 and self.hit_order[self.cur_hit] == (i, j))
                self._fill_round(s, self._to_widget(i, hr, r, pad=1.5),
                                 HIT_CURRENT if cur else HIT)
            for sr in self._sel_rects.get(i, ()):
                self._fill_round(s, self._to_widget(i, sr, r, pad=1.0), SELECTION)

    def _fill_round(self, s, rect, color):
        s.push_rounded_clip(rounded(rect, 2))
        s.append_color(color, rect)
        s.pop()

    def _draw_page(self, s, i, r, scale):
        t = self.tex.get(i)
        if t is None:
            s.append_color(WHITE, r)
        else:
            self.tex.move_to_end(i)
            tex = t[3]
            delta = (self.rotation - t[2]) % 360
            if delta == 0:
                big = tex.get_width() > r.get_width() * scale * 1.5
                s.append_scaled_texture(
                    tex, Gsk.ScalingFilter.TRILINEAR if big else Gsk.ScalingFilter.LINEAR, r)
            else:
                # Döndürme sonrası yeni render gelene kadar eskisini döndürerek göster.
                s.append_color(WHITE, r)
                cx = r.get_x() + r.get_width() / 2
                cy = r.get_y() + r.get_height() / 2
                tw, th = r.get_width(), r.get_height()
                if delta in (90, 270):
                    tw, th = th, tw
                s.save()
                s.translate(Graphene.Point().init(cx, cy))
                s.rotate(delta)
                s.append_texture(tex, Graphene.Rect().init(-tw / 2, -th / 2, tw, th))
                s.restore()
        d = self.detail.get(i)
        if (d and d[0] == self.doc_id and d[2] == self.rotation
                and abs(d[1] - self._target_scale()) < 1e-2):
            s.append_texture(d[4], self._to_widget(i, d[3], r))

    def _to_widget(self, i, prect, r, pad=0.0):
        """Sayfa koordinatındaki dikdörtgeni widget koordinatına çevirir."""
        w, h = self.sizes[i]
        x0, y0, x1, y1 = rot_rect(prect, w, h, self.rotation)
        dw, dh = self._disp_size(i)
        sx, sy = r.get_width() / dw, r.get_height() / dh
        return Graphene.Rect().init(r.get_x() + x0 * sx - pad, r.get_y() + y0 * sy - pad,
                                    (x1 - x0) * sx + 2 * pad, (y1 - y0) * sy + 2 * pad)

    def _widget_to_page(self, x, y, clamp_page=False):
        """Widget noktası -> (sayfa, px, py) sayfa koordinatında; sayfa dışındaysa None."""
        if not self._ys:
            return None
        cy = self.vval + y
        i = self._page_at(cy)
        if clamp_page and i + 1 < len(self._ys) and cy > self._ys[i] + self._phs[i]:
            # sayfa arasındaki boşluk: yakın olan sayfayı seç
            if cy - (self._ys[i] + self._phs[i]) > GAP / 2:
                i += 1
        px0, py0, pw, ph = self._page_widget_rect(i)
        dx, dy = x - px0, y - py0
        if not clamp_page and not (0 <= dx <= pw and 0 <= dy <= ph):
            return None
        dw, dh = self._disp_size(i)
        X, Y = _clamp(dx, 0, pw) * dw / pw, _clamp(dy, 0, ph) * dh / ph
        w, h = self.sizes[i]
        px, py = unrot_point(X, Y, w, h, self.rotation)
        return i, px, py

    # ------------------------------------------------------------------
    # Kaydırma ve gezinme
    # ------------------------------------------------------------------

    def _on_scrolled(self, adj):
        self.queue_draw()
        self._queue_requests()
        self._update_current_page()

    def _update_current_page(self):
        vis = self._visible_pages()
        if not vis:
            return
        top, h = self.vval, self.get_height()
        if self._vadj and top + h >= self._vadj.get_upper() - 1 and len(vis) > 0:
            best = vis[-1] if top > 0 else vis[0]
        else:
            def shown(i):
                return min(self._ys[i] + self._phs[i], top + h) - max(self._ys[i], top)
            best = max(vis, key=shown)
        if best != self._current_page:
            self._current_page = best
            self.emit("page-changed", best)

    def _animate_to(self, target):
        if not self._vadj:
            return
        target = _clamp(target, 0, max(0, self._vadj.get_upper() - self._vadj.get_page_size()))
        settings = Gtk.Settings.get_default()
        if settings is not None and not settings.props.gtk_enable_animations:
            self._vadj.set_value(target)
            return
        self._anim = (self._vadj.get_value(), target, time.monotonic(), 0.2)
        if not self._tick_id:
            self._tick_id = self.add_tick_callback(self._on_tick)

    def _on_tick(self, widget, clock):
        if not self._anim:
            self._tick_id = 0
            return GLib.SOURCE_REMOVE
        start, target, t0, dur = self._anim
        t = min(1.0, (time.monotonic() - t0) / dur)
        e = 1 - (1 - t) ** 3
        self._vadj.set_value(start + (target - start) * e)
        if t >= 1.0:
            self._anim = None
            self._tick_id = 0
            return GLib.SOURCE_REMOVE
        return GLib.SOURCE_CONTINUE

    def _stop_anim(self):
        self._anim = None

    def scroll_pages(self, direction):
        if self._vadj:
            base = self._anim[1] if self._anim else self.vval
            self._animate_to(base + direction * self._vadj.get_page_increment())

    def scroll_by(self, dx, dy):
        self._stop_anim()
        if dy and self._vadj:
            self._vadj.set_value(self.vval + dy)
        if dx and self._hadj:
            self._hadj.set_value(self.hval + dx)

    def goto_page(self, i, y=None, history=True, animate=False):
        if not self._ys:
            return
        i = _clamp(i, 0, len(self._ys) - 1)
        if history:
            self._push_history()
        if y is None:
            target = self._ys[i] - MARGIN / 2
        else:
            w, h = self.sizes[i]
            _, Y = rot_point(0, _clamp(y, 0, h), w, h, self.rotation)
            target = self._ys[i] + Y * self._phs[i] / self._disp_size(i)[1] - 24
        if animate:
            self._animate_to(target)
        else:
            self._stop_anim()
            self._vadj.set_value(target)

    def goto_start(self):
        self._animate_to(0)

    def goto_end(self):
        if self._vadj:
            self._animate_to(self._vadj.get_upper())

    def next_page(self):
        self.goto_page(self.current_page + 1, history=False, animate=True)

    def prev_page(self):
        cur = self.current_page
        # Sayfanın ortasındaysak önce o sayfanın başına dön.
        if self._ys and self.vval > self._ys[cur] - MARGIN / 2 + 4 and cur == self._page_at(self.vval):
            self.goto_page(cur, history=False, animate=True)
        else:
            self.goto_page(cur - 1, history=False, animate=True)

    # --- geçmiş (link sıçramaları) ---

    def _position(self):
        a = self._doc_anchor(0, 0)
        return (a[0], a[2]) if a else None

    def _push_history(self):
        pos = self._position()
        if pos:
            self._history.append(pos)
            del self._history[:-50]
            self._future.clear()
            self.emit("history-changed")

    def _jump_to(self, pos):
        i, fy = pos
        self._stop_anim()
        self._vadj.set_value(self._ys[i] + fy * self._phs[i])

    def can_go_back(self):
        return bool(self._history)

    def can_go_forward(self):
        return bool(self._future)

    def go_back(self):
        if self._history and self._ys:
            self._future.append(self._position())
            self._jump_to(self._history.pop())
            self.emit("history-changed")

    def go_forward(self):
        if self._future and self._ys:
            self._history.append(self._position())
            self._jump_to(self._future.pop())
            self.emit("history-changed")

    # ------------------------------------------------------------------
    # Yakınlaştırma ve döndürme
    # ------------------------------------------------------------------

    @property
    def zoom_percent(self):
        return self.zoom / PT_TO_PX * 100

    def set_zoom(self, z, anchor=None, mode="free"):
        if not self.sizes or self.get_width() <= 0:
            self.zoom_mode = mode
            if mode == "free":
                self.zoom = _clamp(z, MIN_ZOOM, MAX_ZOOM)
            self.emit("zoom-changed")
            return
        w, h = self.get_width(), self.get_height()
        ax, ay = anchor if anchor else (w / 2, h / 2)
        a = self._doc_anchor(ax, ay)
        self._stop_anim()
        self.zoom_mode = mode
        if mode == "free":
            self.zoom = _clamp(z, MIN_ZOOM, MAX_ZOOM)
        self._relayout()
        self._restore_anchor(a, ax, ay)
        self._queue_requests(140)
        self.queue_draw()
        self.emit("zoom-changed")

    def set_zoom_percent(self, pct):
        self.set_zoom(pct / 100 * PT_TO_PX)

    def set_zoom_mode(self, mode):
        self.set_zoom(self.zoom, mode=mode)

    def zoom_by(self, factor, anchor=None):
        self.set_zoom(self.zoom * factor, anchor)

    def zoom_in(self):
        self.zoom_by(ZOOM_STEP)

    def zoom_out(self):
        self.zoom_by(1 / ZOOM_STEP)

    def rotate(self, delta):
        if not self.sizes:
            return
        page = self.current_page
        self.rotation = (self.rotation + delta) % 360
        self._update_max_size()
        self._relayout()
        self.goto_page(page, history=False)
        self._last_want = None
        self._queue_requests()
        self.queue_draw()

    # ------------------------------------------------------------------
    # Arama
    # ------------------------------------------------------------------

    def clear_search(self):
        self.hits = {}
        self.hit_order = []
        self.cur_hit = -1
        self.queue_draw()

    def add_hits(self, page, rects):
        self.hits[page] = list(rects)
        new = [(page, j) for j in range(len(rects))]
        pos = bisect.bisect_left(self.hit_order, (page, 0))
        self.hit_order[pos:pos] = new
        if self.cur_hit >= pos:
            self.cur_hit += len(new)
        if page in self._visible_pages():
            self.queue_draw()

    def select_hit(self, index):
        if not self.hit_order:
            return
        self.cur_hit = index % len(self.hit_order)
        page, j = self.hit_order[self.cur_hit]
        self._reveal_rect(page, self.hits[page][j])
        self.queue_draw()

    def first_hit_from(self, page):
        """`page` sayfasından itibaren ilk eşleşmenin indeksi."""
        pos = bisect.bisect_left(self.hit_order, (page, 0))
        return pos if pos < len(self.hit_order) else 0

    def _reveal_rect(self, page, prect):
        if not self._ys:
            return
        x, y, pw, ph = self._page_widget_rect(page)
        r = self._to_widget(page, prect, Graphene.Rect().init(x, y, pw, ph))
        h, w = self.get_height(), self.get_width()
        top, bottom = r.get_y(), r.get_y() + r.get_height()
        if top < 40 or bottom > h - 80:
            self._animate_to(self.vval + top - h / 3)
        left, right = r.get_x(), r.get_x() + r.get_width()
        if self._hadj and (left < 0 or right > w):
            self._hadj.set_value(self.hval + left - w / 3)

    # ------------------------------------------------------------------
    # Metin seçimi
    # ------------------------------------------------------------------

    def clear_selection(self):
        had = self.sel is not None
        self.sel = None
        self._sel_rects = {}
        if had:
            self.emit("selection-changed", False)
            self.queue_draw()

    def has_selection(self):
        return self.sel is not None

    def _ordered_sel(self):
        a, b = self.sel
        return (a, b) if a <= b else (b, a)

    def _set_selection(self, a, b):
        self.sel = (a, b)
        (p0, i0), (p1, i1) = self._ordered_sel()
        rects = {}
        for p in range(p0, p1 + 1):
            info = self.info.get(p)
            if not info or not info["words"]:
                continue
            words = info["words"]
            s = i0 if p == p0 else 0
            e = i1 if p == p1 else len(words) - 1
            lines = []
            prev = None
            for wd in words[s:e + 1]:
                lk = (wd[5], wd[6])
                if lines and lk == prev:
                    r = lines[-1]
                    lines[-1] = (min(r[0], wd[0]), min(r[1], wd[1]),
                                 max(r[2], wd[2]), max(r[3], wd[3]))
                else:
                    lines.append(tuple(wd[:4]))
                prev = lk
            rects[p] = lines
        self._sel_rects = rects
        self.emit("selection-changed", True)
        self.queue_draw()

    def selected_text(self):
        if not self.sel:
            return ""
        (p0, i0), (p1, i1) = self._ordered_sel()
        parts = []
        prev = None
        for p in range(p0, p1 + 1):
            info = self.info.get(p)
            if not info:
                continue
            words = info["words"]
            s = i0 if p == p0 else 0
            e = i1 if p == p1 else len(words) - 1
            for wd in words[s:e + 1]:
                lk = (p, wd[5], wd[6])
                if prev is not None:
                    parts.append(" " if lk == prev else "\n")
                parts.append(wd[4])
                prev = lk
        return "".join(parts)

    def select_all_page(self):
        p = self.current_page
        info = self.info.get(p)
        if info and info["words"]:
            self._set_selection((p, 0), (p, len(info["words"]) - 1))

    def _word_at(self, x, y):
        hit = self._widget_to_page(x, y)
        if not hit:
            return None
        p, px, py = hit
        info = self.info.get(p)
        if not info:
            return None
        for j, wd in enumerate(info["words"]):
            if wd[0] - 1 <= px <= wd[2] + 1 and wd[1] - 1 <= py <= wd[3] + 1:
                return p, j
        return None

    def _nearest_word(self, x, y):
        hit = self._widget_to_page(x, y, clamp_page=True)
        if not hit:
            return None
        p, px, py = hit
        info = self.info.get(p)
        if not info or not info["words"]:
            return None
        best, best_d = None, None
        for j, wd in enumerate(info["words"]):
            dy = 0 if wd[1] <= py <= wd[3] else min(abs(py - wd[1]), abs(py - wd[3]))
            dx = 0 if wd[0] <= px <= wd[2] else min(abs(px - wd[0]), abs(px - wd[2]))
            d = dy * 4 + dx
            if best_d is None or d < best_d:
                best, best_d = j, d
        return p, best

    def _link_at(self, x, y):
        hit = self._widget_to_page(x, y)
        if not hit:
            return None
        p, px, py = hit
        info = self.info.get(p)
        if not info:
            return None
        for ln in info["links"]:
            r = ln["rect"]
            if r[0] <= px <= r[2] and r[1] <= py <= r[3]:
                return ln
        return None

    def _activate_link(self, ln):
        if "uri" in ln:
            self.emit("open-uri", ln["uri"])
        elif "page" in ln:
            self.goto_page(ln["page"], ln.get("y"), history=True)

    # ------------------------------------------------------------------
    # Olay denetleyicileri
    # ------------------------------------------------------------------

    def _setup_controllers(self):
        click = Gtk.GestureClick(button=1)
        click.connect("pressed", self._on_click_pressed)
        self.add_controller(click)

        drag = Gtk.GestureDrag(button=1)
        drag.connect("drag-begin", self._on_drag_begin)
        drag.connect("drag-update", self._on_drag_update)
        drag.connect("drag-end", self._on_drag_end)
        self.add_controller(drag)

        pan = Gtk.GestureDrag(button=2)
        pan.connect("drag-begin", self._on_pan_begin)
        pan.connect("drag-update", self._on_pan_update)
        pan.connect("drag-end", self._on_pan_end)
        self.add_controller(pan)

        motion = Gtk.EventControllerMotion()
        motion.connect("motion", self._on_motion)
        self.add_controller(motion)

        scroll = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.BOTH_AXES)
        scroll.connect("scroll", self._on_scroll)
        self.add_controller(scroll)

        pinch = Gtk.GestureZoom()
        pinch.connect("begin", self._on_pinch_begin)
        pinch.connect("scale-changed", self._on_pinch_scale)
        self.add_controller(pinch)

        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self._on_key)
        self.add_controller(keys)

        self.set_has_tooltip(True)
        self.connect("query-tooltip", self._on_query_tooltip)

    def _on_click_pressed(self, gesture, n_press, x, y):
        self._n_press = n_press
        self.grab_focus()
        if n_press == 2:
            w = self._word_at(x, y)
            if w:
                self._set_selection(w, w)
        elif n_press >= 3:
            w = self._word_at(x, y)
            if w:
                p, j = w
                words = self.info[p]["words"]
                lk = (words[j][5], words[j][6])
                idx = [k for k, wd in enumerate(words) if (wd[5], wd[6]) == lk]
                self._set_selection((p, idx[0]), (p, idx[-1]))

    def _on_drag_begin(self, gesture, x, y):
        self._dragging = False
        self._drag_start = (x, y)
        self._stop_anim()

    def _on_drag_update(self, gesture, dx, dy):
        if self._n_press > 1:
            return
        x0, y0 = self._drag_start
        x, y = x0 + dx, y0 + dy
        if not self._dragging:
            if math.hypot(dx, dy) < 4:
                return
            self._dragging = True
            self._sel_anchor = self._nearest_word(x0, y0)
            self.set_cursor_from_name("text")
        self._pointer = (x, y)
        self._extend_selection()
        h = self.get_height()
        if y < 24:
            self._autoscroll_speed = -min(40, (24 - y) * 1.5)
        elif y > h - 24:
            self._autoscroll_speed = min(40, (y - (h - 24)) * 1.5)
        else:
            self._autoscroll_speed = 0
        if self._autoscroll_speed and not self._autoscroll_id:
            self._autoscroll_id = GLib.timeout_add(16, self._autoscroll)

    def _extend_selection(self):
        if not self._sel_anchor:
            return
        end = self._nearest_word(*self._pointer)
        if end:
            self._set_selection(self._sel_anchor, end)

    def _autoscroll(self):
        if not self._dragging or not self._autoscroll_speed:
            self._autoscroll_id = 0
            return GLib.SOURCE_REMOVE
        self.scroll_by(0, self._autoscroll_speed)
        self._extend_selection()
        return GLib.SOURCE_CONTINUE

    def _on_drag_end(self, gesture, dx, dy):
        self._autoscroll_speed = 0
        if self._dragging:
            self._dragging = False
            return
        if self._n_press != 1:
            return
        x0, y0 = self._drag_start
        ln = self._link_at(x0, y0)
        if ln:
            self._activate_link(ln)
        else:
            self.clear_selection()

    def _on_pan_begin(self, gesture, x, y):
        self._pan_start = (self.hval, self.vval)
        self._stop_anim()
        self.set_cursor_from_name("grabbing")

    def _on_pan_update(self, gesture, dx, dy):
        if self._pan_start:
            if self._hadj:
                self._hadj.set_value(self._pan_start[0] - dx)
            if self._vadj:
                self._vadj.set_value(self._pan_start[1] - dy)

    def _on_pan_end(self, gesture, dx, dy):
        self._pan_start = None
        self._cursor = None
        self._update_cursor()

    def _on_motion(self, controller, x, y):
        self._pointer = (x, y)
        self.emit("activity")
        if not self._dragging and self._pan_start is None:
            self._update_cursor()

    def _update_cursor(self):
        x, y = self._pointer
        name = None
        if self._link_at(x, y):
            name = "pointer"
        elif self._word_at(x, y):
            name = "text"
        if name != self._cursor:
            self._cursor = name
            self.set_cursor_from_name(name)

    def _on_query_tooltip(self, widget, x, y, keyboard, tooltip):
        if keyboard:
            return False
        ln = self._link_at(x, y)
        if ln and "uri" in ln:
            tooltip.set_text(ln["uri"])
            return True
        if ln and "page" in ln:
            tooltip.set_text(f"Sayfa {ln['page'] + 1}")
            return True
        return False

    def _on_scroll(self, controller, dx, dy):
        state = controller.get_current_event_state()
        if not state & Gdk.ModifierType.CONTROL_MASK:
            self._stop_anim()
            return False
        if controller.get_unit() == Gdk.ScrollUnit.SURFACE:
            factor = math.pow(1.1, -dy / 12)
        else:
            factor = math.pow(1.1, -dy)
        self.zoom_by(factor, self._pointer)
        return True

    def _on_pinch_begin(self, gesture, sequence):
        self._pinch_zoom0 = self.zoom

    def _on_pinch_scale(self, gesture, scale):
        ok, x, y = gesture.get_bounding_box_center()
        self.set_zoom(self._pinch_zoom0 * scale, (x, y) if ok else None)

    def _on_key(self, controller, keyval, keycode, state):
        mods = state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.ALT_MASK
                        | Gdk.ModifierType.SHIFT_MASK)
        shift = bool(mods & Gdk.ModifierType.SHIFT_MASK)
        if mods & ~Gdk.ModifierType.SHIFT_MASK:
            return False
        K = Gdk
        if keyval in (K.KEY_Page_Down, K.KEY_KP_Page_Down) or (keyval == K.KEY_space and not shift):
            self.scroll_pages(1)
        elif keyval in (K.KEY_Page_Up, K.KEY_KP_Page_Up) or (keyval == K.KEY_space and shift):
            self.scroll_pages(-1)
        elif keyval in (K.KEY_Home, K.KEY_KP_Home):
            self.goto_start()
        elif keyval in (K.KEY_End, K.KEY_KP_End):
            self.goto_end()
        elif keyval in (K.KEY_Down, K.KEY_KP_Down, K.KEY_j):
            self.scroll_by(0, 56)
        elif keyval in (K.KEY_Up, K.KEY_KP_Up, K.KEY_k):
            self.scroll_by(0, -56)
        elif keyval in (K.KEY_Right, K.KEY_KP_Right, K.KEY_Left, K.KEY_KP_Left):
            sign = 1 if keyval in (K.KEY_Right, K.KEY_KP_Right) else -1
            if self._content_w > self.get_width():
                self.scroll_by(sign * 56, 0)
            elif sign > 0:
                self.next_page()
            else:
                self.prev_page()
        elif keyval == K.KEY_n:
            self.next_page()
        elif keyval == K.KEY_p:
            self.prev_page()
        elif keyval == K.KEY_Escape and self.sel:
            self.clear_selection()
        else:
            return False
        return True
