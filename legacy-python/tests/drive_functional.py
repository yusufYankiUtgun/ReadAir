"""İşlev testleri: linkler, seçim/kopyalama, şifreli PDF, klasörler, yeniden yükleme.

Kullanım: python tests/drive_functional.py <örnek-klasörü>
(Görünmez çalıştırmak için tests/drive.py içindeki Broadway notuna bakın.)
"""

import os
import shutil
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from gi.repository import GLib  # noqa: E402

from readair import APP_ID  # noqa: E402

GLib.set_prgname(APP_ID)
from readair.app import Application  # noqa: E402

SAMPLES = sys.argv[1]
app = Application()
results = []


def check(name, cond, detail=""):
    results.append((name, bool(cond)))
    print(("✔" if cond else "✘"), name, detail, flush=True)


def win():
    return app.get_active_window()


def S(p):
    return os.path.join(SAMPLES, p)


state = {}


def t_links():
    v = win().view
    info = v.info.get(0)
    check("sayfa bilgisi geldi (linkler/kelimeler)", info is not None)
    links = info["links"] if info else []
    uri = [ln for ln in links if "uri" in ln]
    goto = [ln for ln in links if "page" in ln]
    check("harici link bulundu", uri and uri[0]["uri"].startswith("https://"), uri[:1])
    check("iç link bulundu", goto and goto[0]["page"] == 149, goto[:1])
    v._activate_link(goto[0])


def t_link_result():
    v = win().view
    check("iç link sayfa 150'ye götürdü", v.current_page == 149, v.current_page)
    check("geri gidilebilir", v.can_go_back())
    v.go_back()


def t_back_result():
    check("geri dönünce sayfa 1", win().view.current_page == 0, win().view.current_page)


def t_select():
    v = win().view
    v.select_all_page()
    text = v.selected_text()
    check("sayfanın metni seçildi", "Lorem ipsum" in text and "\n" in text, repr(text[:50]))
    win()._copy()


def t_clipboard():
    cb = win().get_clipboard()

    def done(c, res):
        try:
            txt = c.read_text_finish(res)
        except GLib.Error as e:
            txt = str(e)
        check("panoya kopyalandı", txt and "Lorem ipsum" in txt, repr((txt or "")[:40]))
    cb.read_text_async(None, done)


def t_password():
    win().open_file(S("sifreli.pdf"), "1234")


def t_password_result():
    w = win()
    check("şifreli PDF parolayla açıldı", w.info and w.info["path"].endswith("sifreli.pdf")
          and w.info["page_count"] == 1)


def t_folders():
    lib = app.library
    fid = lib.create_folder("Ders Notları")
    lib.add(os.path.realpath(S("notlar.md")), fid)
    lib.add(os.path.realpath(S("rapor.docx")), fid)
    state["fid"] = fid
    check("klasör oluşturuldu", lib.folder_name(fid) == "Ders Notları")
    check("klasörde 2 belge", lib.count(fid) == 2, lib.count(fid))


def t_library_view():
    w = win()
    w.show_library()
    lv = w.library_view
    lv.selected = state["fid"]
    lv.refresh()
    check("klasör görünümü 2 kart gösteriyor", len(lv.cards) == 2, list(lv.cards))
    app.library.delete_folder(state["fid"])
    check("klasör silinince belgeler kitaplıkta kaldı",
          os.path.realpath(S("notlar.md")) in app.library.items)


def t_reload():
    state["md"] = S("notlar.md")
    win().open_file(state["md"])


def t_reload_modify():
    with open(state["md"], "a", encoding="utf-8") as f:
        f.write("\n\n## Yeni Eklenen Bölüm\n\nDosya değişince otomatik yenilenmeli.\n")


def t_reload_result():
    w = win()
    toc = [t[1] for t in (w.info or {}).get("toc", [])]
    check("dosya değişince otomatik yeniden yüklendi", "Yeni Eklenen Bölüm" in toc, toc)


def t_docx():
    win().open_file(S("rapor.docx"))


def t_docx_result():
    w = win()
    check("DOCX açıldı ve içindekiler başlıklardan üretildi",
          w.info and w.info["path"].endswith("rapor.docx") and len(w.info["toc"]) > 10)


steps = [
    (0.8, lambda: app.open_in_window(S("buyuk.pdf"))),
    (1.5, t_links),
    (0.6, t_link_result),
    (0.4, t_back_result),
    (0.6, t_select),
    (0.4, t_clipboard),
    (0.4, t_password),
    (1.0, t_password_result),
    (0.2, t_folders),
    (0.2, t_library_view),
    (0.3, t_reload),
    (1.2, t_reload_modify),
    (1.8, t_reload_result),
    (0.2, t_docx),
    (1.2, t_docx_result),
    (0.3, lambda: app.quit()),
]


def run(i=0):
    if i >= len(steps):
        return

    def go():
        try:
            steps[i][1]()
        except Exception:  # noqa: BLE001
            results.append((f"adım {i}", False))
            traceback.print_exc()
        run(i + 1)
        return False
    GLib.timeout_add(int(steps[i][0] * 1000), go)


app.connect("activate", lambda *a: GLib.idle_add(lambda: run() or False))
app.run([sys.argv[0]])
failed = [n for n, ok in results if not ok]
print(f"\n{len(results) - len(failed)}/{len(results)} başarılı", "BAŞARISIZ: " + ", ".join(failed) if failed else "")
sys.exit(1 if failed else 0)
