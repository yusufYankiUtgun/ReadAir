"""Küçük diyaloglar: metin girişi, onay, parola, belge özellikleri, kısayollar."""

import os
import re

from gi.repository import Adw, GLib, Gtk


def ask_text(parent, heading, placeholder, initial, ok_label, callback):
    dialog = Adw.AlertDialog(heading=heading)
    entry = Adw.EntryRow(title=placeholder, text=initial)
    group = Gtk.ListBox(css_classes=["boxed-list"], selection_mode=Gtk.SelectionMode.NONE)
    group.append(entry)
    dialog.set_extra_child(group)
    dialog.add_response("cancel", "Vazgeç")
    dialog.add_response("ok", ok_label)
    dialog.set_response_appearance("ok", Adw.ResponseAppearance.SUGGESTED)
    dialog.set_default_response("ok")
    dialog.set_close_response("cancel")

    def update(*_):
        dialog.set_response_enabled("ok", bool(entry.get_text().strip()))

    def on_response(d, response):
        name = entry.get_text().strip()
        if response == "ok" and name:
            callback(name)

    entry.connect("changed", update)
    entry.connect("entry-activated", lambda e: dialog.get_response_enabled("ok") and (
        dialog.close(), on_response(dialog, "ok")))
    dialog.connect("response", on_response)
    update()
    dialog.present(parent)
    GLib.idle_add(lambda: entry.grab_focus() and False)


def confirm(parent, heading, body, ok_label, callback, destructive=False):
    dialog = Adw.AlertDialog(heading=heading, body=body)
    dialog.add_response("cancel", "Vazgeç")
    dialog.add_response("ok", ok_label)
    dialog.set_response_appearance(
        "ok", Adw.ResponseAppearance.DESTRUCTIVE if destructive else Adw.ResponseAppearance.SUGGESTED)
    dialog.set_close_response("cancel")
    dialog.connect("response", lambda d, r: r == "ok" and callback())
    dialog.present(parent)


def ask_password(parent, filename, retry, callback, cancel_callback=None):
    body = f"“{filename}” parola korumalı."
    if retry:
        body = "Parola yanlış. Lütfen tekrar deneyin."
    dialog = Adw.AlertDialog(heading="Parola Gerekli", body=body)
    entry = Gtk.PasswordEntry(show_peek_icon=True, activates_default=True,
                              placeholder_text="Parola")
    dialog.set_extra_child(entry)
    dialog.add_response("cancel", "Vazgeç")
    dialog.add_response("unlock", "Kilidi Aç")
    dialog.set_response_appearance("unlock", Adw.ResponseAppearance.SUGGESTED)
    dialog.set_default_response("unlock")
    dialog.set_close_response("cancel")

    def on_response(d, response):
        if response == "unlock":
            callback(entry.get_text())
        elif cancel_callback:
            cancel_callback()

    entry.connect("activate", lambda e: (dialog.close(), on_response(dialog, "unlock")))
    dialog.connect("response", on_response)
    dialog.present(parent)
    GLib.idle_add(lambda: entry.grab_focus() and False)


def _human_size(n):
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1024 or unit == "GB":
            return f"{n:.0f} {unit}" if unit == "B" else f"{n:.1f} {unit}"
        n /= 1024
    return str(n)


def _pdf_date(value):
    m = re.match(r"D?:?(\d{4})(\d{2})?(\d{2})?(\d{2})?(\d{2})?", value or "")
    if not m:
        return value
    y, mo, d, h, mi = m.groups()
    out = f"{d or '01'}.{mo or '01'}.{y}"
    if h:
        out += f" {h}:{mi or '00'}"
    return out


def show_properties(parent, info, page_size):
    meta = info.get("metadata", {})
    path = info["path"]
    page = Adw.PreferencesPage()

    def group(title, rows):
        g = Adw.PreferencesGroup(title=title)
        for label, value in rows:
            if not value:
                continue
            row = Adw.ActionRow(title=label, subtitle=str(value), subtitle_selectable=True,
                                css_classes=["property"])
            g.add(row)
        page.add(g)

    group("Belge", [
        ("Başlık", meta.get("title")),
        ("Yazar", meta.get("author")),
        ("Konu", meta.get("subject")),
        ("Anahtar kelimeler", meta.get("keywords")),
    ])
    w_pt, h_pt = page_size
    group("Ayrıntılar", [
        ("Sayfa sayısı", info["page_count"]),
        ("Sayfa boyutu", f"{w_pt * 25.4 / 72:.0f} × {h_pt * 25.4 / 72:.0f} mm"),
        ("Biçim", meta.get("format") or os.path.splitext(path)[1].lstrip(".").upper()),
        ("Oluşturan", meta.get("creator")),
        ("Üretici", meta.get("producer")),
        ("Oluşturulma", _pdf_date(meta.get("creationDate"))),
        ("Değiştirilme", _pdf_date(meta.get("modDate"))),
        ("Şifreli", "Evet" if info.get("encrypted") else None),
    ])
    group("Dosya", [
        ("Konum", path),
        ("Boyut", _human_size(info.get("file_size", 0))),
    ])

    header = Adw.HeaderBar()
    tv = Adw.ToolbarView(content=page)
    tv.add_top_bar(header)
    dialog = Adw.Dialog(title="Belge Özellikleri", content_width=460, content_height=600,
                        child=tv)
    dialog.present(parent)


SHORTCUTS_UI = """
<interface>
  <object class="GtkShortcutsWindow" id="shortcuts">
    <property name="modal">1</property>
    <child>
      <object class="GtkShortcutsSection">
        <property name="section-name">main</property>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Belge</property>
            %(document)s
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Gezinme</property>
            %(navigation)s
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Görünüm</property>
            %(view)s
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>
"""

SHORTCUT_ITEM = """
<child><object class="GtkShortcutsShortcut">
  <property name="title">%s</property><property name="accelerator">%s</property>
</object></child>"""

SHORTCUTS = {
    "document": [
        ("Dosya aç", "&lt;Control&gt;o"),
        ("Yazdır", "&lt;Control&gt;p"),
        ("Belgede ara", "&lt;Control&gt;f"),
        ("Sonraki / önceki eşleşme", "&lt;Control&gt;g &lt;Control&gt;&lt;Shift&gt;g"),
        ("Seçili metni kopyala", "&lt;Control&gt;c"),
        ("Sayfadaki tüm metni seç", "&lt;Control&gt;a"),
        ("Yeniden yükle", "&lt;Control&gt;r"),
        ("Belge özellikleri", "&lt;Alt&gt;Return"),
        ("Kitaplığa dön", "&lt;Alt&gt;Home"),
        ("Pencereyi kapat", "&lt;Control&gt;w"),
    ],
    "navigation": [
        ("Sayfaya git", "&lt;Control&gt;l"),
        ("Sonraki / önceki sayfa", "Page_Down Page_Up"),
        ("Belgenin başı / sonu", "Home End"),
        ("Link sıçramasından geri / ileri", "&lt;Alt&gt;Left &lt;Alt&gt;Right"),
    ],
    "view": [
        ("Yakınlaştır / uzaklaştır", "&lt;Control&gt;plus &lt;Control&gt;minus"),
        ("Genişliğe sığdır", "&lt;Control&gt;0"),
        ("Döndür", "&lt;Control&gt;Left &lt;Control&gt;Right"),
        ("Kenar çubuğu", "F9"),
        ("Tam ekran", "F11"),
        ("Klavye kısayolları", "&lt;Control&gt;question"),
    ],
}


def build_shortcuts_window():
    parts = {k: "".join(SHORTCUT_ITEM % (t, a) for t, a in v) for k, v in SHORTCUTS.items()}
    builder = Gtk.Builder.new_from_string(SHORTCUTS_UI % parts, -1)
    return builder.get_object("shortcuts")
