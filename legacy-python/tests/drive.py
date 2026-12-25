"""Uygulamayı senaryoyla sürer ve pencere görüntülerini PNG olarak kaydeder.

Kullanım: python tests/drive.py <örnek-klasörü> <çıktı-klasörü>

Ekranı meşgul etmemek için görünmez Broadway ekranında çalıştırılabilir:
  gtk4-broadwayd :7 &
  GDK_BACKEND=broadway BROADWAY_DISPLAY=:7 python tests/drive.py ...
"""

import os
import resource
import sys
import time
import traceback

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from gi.repository import GLib  # noqa: E402

from readair import APP_ID  # noqa: E402

GLib.set_prgname(APP_ID)

from readair.app import Application  # noqa: E402
from gi.repository import Graphene, Gtk  # noqa: E402

SAMPLES, OUT = sys.argv[1], sys.argv[2]
os.makedirs(OUT, exist_ok=True)

app = Application()
errors = []
T0 = time.monotonic()


def log(*a):
    print(f"[{time.monotonic() - T0:6.2f}s]", *a, flush=True)


def shot(name):
    win = app.get_active_window()
    content = win.get_content()
    w, h = content.get_width(), content.get_height()
    paintable = Gtk.WidgetPaintable.new(content)
    snap = Gtk.Snapshot()
    # İçerik şeffaf; pencere arka planını (tema rengi) altına çiz.
    ok, bg = win.get_style_context().lookup_color("window_bg_color")
    if ok:
        snap.append_color(bg, Graphene.Rect().init(0, 0, w, h))
    paintable.snapshot(snap, w, h)
    node = snap.to_node()
    if node is None:
        log("boş görüntü", name)
        return
    tex = win.get_renderer().render_texture(node, None)
    path = os.path.join(OUT, name + ".png")
    tex.save_to_png(path)
    log("görüntü:", path)


def rss_kb(pid):
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith("VmRSS"):
                    return int(line.split()[1])
    except OSError:
        return 0
    return 0


def win():
    return app.get_active_window()


def S(path):
    return os.path.join(SAMPLES, path)


steps = [
    (0.8, lambda: app.open_in_window(S("buyuk.pdf"))),
    (1.6, lambda: shot("01-koyu-gri")),
    (0.1, lambda: app.settings.set("page_theme", "sepia")),
    (0.4, lambda: shot("02-sepya")),
    (0.1, lambda: app.settings.set("page_theme", "original")),
    (0.4, lambda: shot("03-orijinal")),
    (0.1, lambda: (app.settings.set("page_theme", "charcoal"),
                   app.activate_action("ui-style", GLib.Variant("s", "dark")))),
    (0.5, lambda: shot("04-komur-koyu-arayuz")),
    (0.1, lambda: app.settings.set("page_theme", "dark-sepia")),
    (0.4, lambda: shot("05-koyu-sepya")),
    (0.1, lambda: (win().search_bar.set_search_mode(True),
                   win().search_entry.set_text("arama-kelimesi12"))),
    (1.5, lambda: shot("06-arama")),
    (0.1, lambda: log("arama:", win().search_count.get_label())),
    (0.1, lambda: win().search_bar.set_search_mode(False)),
    (0.1, lambda: win().view.set_zoom_percent(300)),
    (1.5, lambda: shot("07-zoom-300")),
    (0.1, lambda: win().view.set_zoom_mode("fit-page")),
    (0.1, lambda: win().view.rotate(90)),
    (1.2, lambda: shot("08-dondurulmus")),
    (0.1, lambda: (win().view.rotate(-90), win().view.set_zoom_mode("fit-width"))),
    (0.1, lambda: win().view.goto_page(149)),
    (1.0, lambda: log("sayfa:", win().page_entry.get_text(), win().page_total.get_label())),
    (0.1, lambda: shot("09-sayfa-150")),
    (0.1, lambda: log("RSS ana:", rss_kb(os.getpid()), "KB  render:",
                      rss_kb(win().backend.proc.pid) if win().backend.proc else 0, "KB")),
    (0.1, lambda: app.open_in_window(S("notlar.md")) if False else win().open_file(S("notlar.md"))),
    (1.2, lambda: shot("10-markdown")),
    (0.1, lambda: win().open_file(S("rapor.docx"))),
    (1.2, lambda: shot("11-docx")),
    (0.1, lambda: win().open_file(S("kitap.epub"))),
    (1.2, lambda: shot("12-epub")),
    (0.1, lambda: app.activate_action("ui-style", GLib.Variant("s", "light"))),
    (0.1, lambda: app.settings.set("page_theme", "nord")),
    (0.1, lambda: win().open_file(S("buyuk.pdf"))),
    (1.2, lambda: shot("13-nord-acik-arayuz")),
    (0.1, lambda: win().show_library()),
    (2.0, lambda: shot("14-kitaplik")),
    (0.1, lambda: app.activate_action("ui-style", GLib.Variant("s", "dark"))),
    (0.5, lambda: shot("15-kitaplik-koyu")),
    (0.1, lambda: log("RSS ana:", rss_kb(os.getpid()), "KB  render:",
                      rss_kb(win().backend.proc.pid) if win().backend.proc else 0, "KB")),
    (0.2, lambda: app.quit()),
]


def run_steps(i=0):
    if i >= len(steps):
        return GLib.SOURCE_REMOVE
    delay, fn = steps[i]

    def go():
        try:
            fn()
        except Exception:  # noqa: BLE001
            errors.append(traceback.format_exc())
            log("HATA:\n" + traceback.format_exc())
        run_steps(i + 1)
        return GLib.SOURCE_REMOVE

    GLib.timeout_add(int(delay * 1000), go)
    return GLib.SOURCE_REMOVE


def on_activate(*a):
    # Broadway sanal ekranında DPI tanımsız (-1) geliyor; normal masaüstü değerini ver.
    settings = Gtk.Settings.get_default()
    if settings is not None and settings.props.gtk_xft_dpi <= 0:
        settings.props.gtk_xft_dpi = 96 * 1024
    # İstemcisiz Broadway'de çerçeve saati ilerlemez; geçişler anında olsun.
    if os.environ.get("GDK_BACKEND") == "broadway" and settings is not None:
        settings.props.gtk_enable_animations = False
    GLib.idle_add(run_steps)


app.connect("activate", on_activate)
rc = app.run([sys.argv[0]])
log("bitti, hata sayısı:", len(errors), "maks RSS (KB):",
    resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
sys.exit(1 if errors else rc)
