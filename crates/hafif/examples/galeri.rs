//! Bileşenleri tek pencerede gösterir (elle deneme ve ekran görüntüsü için).
use hafif as gtk;
use hafif::adw;
use gtk::prelude::*;
use gtk::{gio, glib};

fn main() -> glib::ExitCode {
    glib::set_prgname(Some("galeri"));
    let app = adw::Application::builder().application_id("galeri").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(|app| {
        let win = adw::ApplicationWindow::new(app);
        win.set_title(Some("Galeri"));
        win.set_default_size(900, 640);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Galeri", "Alt başlık")));
        header.pack_start(&gtk::Button::from_icon_name("go-previous-symbolic"));
        let menu = gio::Menu::new();
        let s = gio::Menu::new();
        s.append(Some("Dosya Aç…"), Some("win.open"));
        s.append(Some("Diyalog"), Some("win.dialog"));
        s.append(Some("Bildirim"), Some("win.toast"));
        menu.append_section(None, &s);
        let sub = gio::Menu::new();
        sub.append(Some("Bir"), Some("win.sec::bir"));
        sub.append(Some("İki"), Some("win.sec::iki"));
        let s = gio::Menu::new();
        s.append_submenu(Some("Seçenekler"), &sub);
        menu.append_section(None, &s);
        header.pack_end(&gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).primary(true).tooltip_text("Ana Menü").build());
        header.pack_end(&gtk::ToggleButton::builder().icon_name("system-search-symbolic").build());
        let toasts = adw::ToastOverlay::new();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_start(24);
        body.set_margin_end(24);
        body.set_margin_top(18);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for (l, c) in [("Düğme", ""), ("Önerilen", "suggested-action"), ("Sil", "destructive-action"), ("Düz", "flat"), ("Hap", "pill")] {
            let b = gtk::Button::with_label(l);
            if !c.is_empty() {
                b.add_css_class(c);
            }
            row.append(&b);
        }
        row.append(&gtk::Switch::new());
        row.append(&gtk::CheckButton::builder().label("Onay").active(true).build());
        body.append(&row);
        body.append(&gtk::Label::builder().label("Pijamalı hasta yağız şoföre çabucak güvendi. İĞÜŞÖÇ ığüşöç").xalign(0.0).selectable(true).build());
        body.append(&gtk::Entry::builder().placeholder_text("Yaz bakalım").build());
        body.append(&gtk::SearchEntry::builder().placeholder_text("Ara").build());
        let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        sc.set_value(0.4);
        body.append(&sc);
        body.append(&gtk::ProgressBar::builder().fraction(0.6).build());
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        list.add_css_class("boxed-list");
        list.append(&adw::ActionRow::builder().title("Satır").subtitle("Açıklama").build());
        list.append(&adw::SwitchRow::builder().title("Resimleri koru").subtitle("Fotoğraflar orijinal renginde kalır").build());
        list.append(&adw::EntryRow::builder().title("Klasör adı").text("").build());
        body.append(&list);
        for i in 0..20 {
            body.append(&gtk::Label::new(Some(&format!("Uzun içerik satırı {i}"))));
        }
        let sw = gtk::ScrolledWindow::builder().child(&body).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        toasts.set_child(Some(&sw));
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&header);
        tv.set_content(Some(&toasts));
        win.set_content(Some(&tv));
        let act = |n: &str, f: Box<dyn Fn()>| {
            let a = gio::SimpleAction::new(n, None);
            a.connect_activate(move |_, _| f());
            win.add_action(&a);
        };
        act("open", Box::new(|| println!("aç")));
        let w = win.downgrade();
        act("dump", Box::new(move || print!("{}", w.upgrade().unwrap().dump())));
        app.set_accels_for_action("win.dump", &["F12"]);
        let t = toasts.clone();
        act("toast", Box::new(move || t.add_toast(adw::Toast::builder().title("“Belge” çöpe taşındı").button_label("Geri Al").build())));
        let w = win.downgrade();
        act(
            "dialog",
            Box::new(move || {
                let d = adw::AlertDialog::new(Some("Klasörü Sil"), Some("“Ders” klasörü ve içindeki 3 belge çöpe taşınacak."));
                d.add_response("cancel", "Vazgeç");
                d.add_response("ok", "Sil");
                d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
                d.set_close_response("cancel");
                d.connect_response(None, |_, r| println!("yanıt {r}"));
                d.present(w.upgrade().as_ref());
            }),
        );
        let a = gio::SimpleAction::new_stateful("sec", Some(glib::VariantTy::STRING), &"bir".to_variant());
        a.connect_change_state(|a, v| a.set_state(v.unwrap()));
        win.add_action(&a);
        app.set_accels_for_action("win.toast", &["<Control>t"]);
        app.set_accels_for_action("win.dialog", &["<Control><Shift>d"]);
        win.present();
    });
    app.run()
}
