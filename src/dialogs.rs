//! Küçük diyaloglar: metin girişi, onay, parola, belge özellikleri, kısayollar.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::doc::DocInfo;

/// Metin/parola kutulu diyaloglarda alanın sabit genişliği (px).
const DIALOG_FIELD_W: i32 = 300;

/// Pencerede zaten açık bir diyalog var mı? (Çift tıklama aynı diyaloğu iki kez açmasın.)
fn dialog_open(parent: &gtk::Window) -> bool {
    parent.downcast_ref::<adw::ApplicationWindow>().and_then(|w| w.visible_dialog()).is_some()
}

pub fn ask_text(parent: &gtk::Window, heading: &str, placeholder: &str, initial: &str, ok: &str, callback: impl Fn(String) + 'static) {
    if dialog_open(parent) {
        return;
    }
    let dialog = adw::AlertDialog::new(Some(heading), None);
    let entry = adw::EntryRow::builder().title(placeholder).text(initial).build();
    // Sabit genişlik: giriş satırı odak alınca/kaybedince doğal genişliği değişiyor; diyalog da
    // yeniden boyutlanınca "Vazgeç" basılıyken imlecin altından kayıyor ve tıklama boşa gidiyordu.
    let group = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(DIALOG_FIELD_W).build();
    group.add_css_class("boxed-list");
    group.append(&entry);
    dialog.set_extra_child(Some(&group));
    dialog.add_response("cancel", "Vazgeç");
    dialog.add_response("ok", ok);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("cancel");
    let update = {
        let (d, e) = (dialog.clone(), entry.clone());
        move || d.set_response_enabled("ok", !e.text().trim().is_empty())
    };
    update();
    entry.connect_changed(move |_| update());
    let callback = Rc::new(callback);
    {
        let (d, cb) = (dialog.clone(), callback.clone());
        entry.connect_entry_activated(move |e| {
            let name = e.text().trim().to_string();
            if !name.is_empty() {
                d.close();
                cb(name);
            }
        });
    }
    let e = entry.clone();
    dialog.connect_response(None, move |_, r| {
        let name = e.text().trim().to_string();
        if r == "ok" && !name.is_empty() {
            callback(name);
        }
    });
    dialog.present(Some(parent));
    glib::idle_add_local_once(move || {
        entry.grab_focus();
    });
}

pub fn confirm(parent: &gtk::Window, heading: &str, body: &str, ok: &str, destructive: bool, callback: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_response("cancel", "Vazgeç");
    dialog.add_response("ok", ok);
    dialog.set_response_appearance(
        "ok",
        if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested },
    );
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, r| {
        if r == "ok" {
            callback();
        }
    });
    dialog.present(Some(parent));
}

pub fn ask_password(
    parent: &gtk::Window,
    filename: &str,
    retry: bool,
    callback: impl Fn(String) + 'static,
    cancel: impl Fn() + 'static,
) {
    let body = if retry { "Parola yanlış. Lütfen tekrar deneyin.".to_string() } else { format!("“{filename}” parola korumalı.") };
    let dialog = adw::AlertDialog::new(Some("Parola Gerekli"), Some(&body));
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).placeholder_text("Parola").build();
    dialog.set_extra_child(Some(&entry));
    dialog.add_response("cancel", "Vazgeç");
    dialog.add_response("unlock", "Kilidi Aç");
    dialog.set_response_appearance("unlock", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("unlock"));
    dialog.set_close_response("cancel");
    let callback = Rc::new(callback);
    {
        let (d, cb) = (dialog.clone(), callback.clone());
        entry.connect_activate(move |e| {
            d.close();
            cb(e.text().to_string());
        });
    }
    let e = entry.clone();
    dialog.connect_response(None, move |_, r| {
        if r == "unlock" {
            callback(e.text().to_string());
        } else {
            cancel();
        }
    });
    dialog.present(Some(parent));
    glib::idle_add_local_once(move || {
        entry.grab_focus();
    });
}

fn human_size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 || unit == "GB" {
            return if unit == "B" { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") };
        }
        v /= 1024.0;
    }
    n.to_string()
}

fn pdf_date(value: &str) -> String {
    let d: String = value.trim_start_matches("D:").chars().take_while(|c| c.is_ascii_digit()).collect();
    if d.len() < 8 {
        return value.to_string();
    }
    let mut out = format!("{}.{}.{}", &d[6..8], &d[4..6], &d[0..4]);
    if d.len() >= 12 {
        out.push_str(&format!(" {}:{}", &d[8..10], &d[10..12]));
    }
    out
}

pub fn show_properties(parent: &gtk::Window, info: &DocInfo, page_size: (f64, f64)) {
    let page = adw::PreferencesPage::new();
    let group = |title: &str, rows: Vec<(&str, Option<String>)>| {
        let g = adw::PreferencesGroup::builder().title(title).build();
        for (label, value) in rows {
            let Some(value) = value.filter(|v| !v.is_empty()) else { continue };
            let row = adw::ActionRow::builder().title(label).subtitle(&value).subtitle_selectable(true).build();
            row.add_css_class("property");
            g.add(&row);
        }
        page.add(&g);
    };
    let m = |k: &str| info.meta(k).map(str::to_string);
    group("Belge", vec![("Başlık", m("title")), ("Yazar", m("author")), ("Konu", m("subject")), ("Anahtar kelimeler", m("keywords"))]);
    let ext = Path::new(&info.path).extension().and_then(|e| e.to_str()).unwrap_or("").to_uppercase();
    group(
        "Ayrıntılar",
        vec![
            ("Sayfa sayısı", Some(info.page_count().to_string())),
            ("Sayfa boyutu", Some(format!("{:.0} × {:.0} mm", page_size.0 * 25.4 / 72.0, page_size.1 * 25.4 / 72.0))),
            ("Biçim", m("format").or(Some(ext))),
            ("Oluşturan", m("creator")),
            ("Üretici", m("producer")),
            ("Oluşturulma", m("creationDate").map(|d| pdf_date(&d))),
            ("Değiştirilme", m("modDate").map(|d| pdf_date(&d))),
            ("Şifreli", info.encrypted.then(|| "Evet".to_string())),
        ],
    );
    if let Some(esign) = &info.esign {
        if esign.signatures.is_empty() {
            let status = match esign.empty_fields {
                0 => "E-imza yok".to_string(),
                n => format!("E-imza yok ({n} boş imza alanı)"),
            };
            group("E-imza", vec![("Durum", Some(status))]);
        }
        let n = esign.signatures.len();
        for (k, s) in esign.signatures.iter().enumerate() {
            let title = if n > 1 { format!("E-imza {}/{n}", k + 1) } else { "E-imza".to_string() };
            group(
                &title,
                vec![
                    (if s.timestamp { "Zaman damgası" } else { "İmzalayan" }, Some(s.who())),
                    ("İmza tarihi", s.time.map(|t| t.text())),
                    ("Sertifikayı veren", s.issuer.clone()),
                    ("Neden", s.reason.clone()),
                    ("Yer", s.location.clone()),
                    ("Bütünlük", Some(s.integrity.text().to_string())),
                ],
            );
        }
    }
    if let Some(c) = &info.c2pa {
        group(
            "İçerik Kimliği (C2PA)",
            vec![
                ("Oluşturan", c.generator.clone()),
                ("Kaynak", c.source.clone()),
                ("Model / yazılım", c.agent.clone()),
                ("Tarih", c.when.map(|t| t.text())),
                ("İmzalayan", c.signer.as_ref().map(|s| format!("{s} (doğrulanmadı)"))),
            ],
        );
    }
    group("Dosya", vec![("Konum", Some(info.path.clone())), ("Boyut", Some(human_size(info.file_size)))]);
    let header = adw::HeaderBar::new();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&page));
    let dialog = adw::Dialog::builder().title("Belge Özellikleri").content_width(460).content_height(600).child(&tv).build();
    dialog.present(Some(parent));
}

const SHORTCUTS: gtk::shortcuts::Groups = &[
    (
        "Belge",
        &[
            ("Dosya aç", "<Control>o"),
            ("PDF olarak dışa aktar", "<Control><Shift>e"),
            ("Yazdır", "<Control>p"),
            ("Belgede ara", "<Control>f"),
            ("Sonraki / önceki eşleşme", "<Control>g <Control><Shift>g"),
            ("Seçili metni kopyala", "<Control>c"),
            ("Sayfadaki tüm metni seç", "<Control>a"),
            ("Yeniden yükle", "<Control>r"),
            ("Belge özellikleri", "<Alt>Return"),
            ("Kitaplığa dön", "<Alt>Home"),
            ("Yeni sekme (kitaplık)", "<Control>t"),
            ("Sekmeyi kapat", "<Control>w"),
            ("Yeni pencere", "<Control>n"),
        ],
    ),
    (
        "Gezinme",
        &[
            ("Sayfaya git", "<Control>l"),
            ("Sonraki / önceki sayfa", "Page_Down Page_Up"),
            ("Sonraki / önceki belge", "<Shift>Right <Shift>Left"),
            ("Belgenin başı / sonu", "Home End"),
            ("Geri / ileri (kitaplıkta önceki klasör)", "<Alt>Left <Alt>Right"),
        ],
    ),
    (
        "Görünüm",
        &[
            ("Yakınlaştır / uzaklaştır", "<Control>plus <Control>minus"),
            ("Genişliğe sığdır", "<Control>0"),
            ("Döndür", "<Control>Left <Control>Right"),
            ("Kenar çubuğu", "F9"),
            ("Tam ekran", "F11"),
            ("Klavye kısayolları", "<Control>question"),
        ],
    ),
];

pub fn show_shortcuts(parent: &gtk::Widget) {
    gtk::shortcuts::show(parent, SHORTCUTS);
}
