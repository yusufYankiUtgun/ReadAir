//! Sayfa teması seçici (başlık çubuğundaki düğme).

use std::cell::Cell;
use std::rc::Rc;

use gtk::{gdk, glib};

use crate::settings::Settings;
use crate::themes;

const COLUMNS: i32 = 5;

fn parse_rgba(hex: &str) -> gdk::RGBA {
    gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::BLACK)
}

fn to_hex(c: &gdk::RGBA) -> String {
    themes::rgb_to_hex([c.red(), c.green(), c.blue()])
}

struct Card {
    id: &'static str,
    button: gtk::Button,
    check: gtk::Image,
}

fn card(id: &'static str, name: &str) -> Card {
    let button = gtk::Button::builder().tooltip_text(name).build();
    button.add_css_class("flat");
    button.add_css_class("theme-card");

    let swatch = gtk::Box::new(gtk::Orientation::Vertical, 4);
    swatch.add_css_class("swatch");
    swatch.add_css_class(&format!("swatch-{id}"));
    let aa = gtk::Label::builder().label("Aa").xalign(0.0).build();
    aa.add_css_class("swatch-text");
    swatch.append(&aa);
    for width in [34, 26] {
        let line = gtk::Box::builder().width_request(width).halign(gtk::Align::Start).build();
        line.add_css_class("swatch-line");
        swatch.append(&line);
    }
    let check = gtk::Image::builder()
        .icon_name("object-select-symbolic")
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .visible(false)
        .build();
    check.add_css_class("swatch-check");
    let overlay = gtk::Overlay::builder().child(&swatch).build();
    overlay.add_overlay(&check);

    let bx = gtk::Box::new(gtk::Orientation::Vertical, 6);
    bx.append(&overlay);
    let label = gtk::Label::builder().label(name).justify(gtk::Justification::Center).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(9).build();
    label.add_css_class("caption");
    label.add_css_class("theme-name");
    bx.append(&label);
    button.set_child(Some(&bx));
    Card { id, button, check }
}

pub fn build(settings: &Settings) -> gtk::Popover {
    let popover = gtk::Popover::new();
    popover.add_css_class("theme-popover");
    thread_local! {
        static SWATCH_CSS: std::cell::RefCell<Option<gtk::CssProvider>> = const { std::cell::RefCell::new(None) };
    }
    let css = SWATCH_CSS.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let provider = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        *slot.borrow_mut() = Some(provider.clone());
        provider
    });
    let updating = Rc::new(Cell::new(false));

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let heading = gtk::Label::builder().label("Sayfa Teması").xalign(0.0).build();
    heading.add_css_class("heading");
    root.append(&heading);

    let grid = gtk::Grid::builder().column_spacing(4).row_spacing(6).column_homogeneous(true).build();
    let mut entries: Vec<(&'static str, &'static str)> = themes::PRESETS.iter().map(|p| (p.0, p.1)).collect();
    entries.push((themes::CUSTOM, "Özel"));
    let cards: Rc<Vec<Card>> = Rc::new(entries.iter().map(|(id, name)| card(id, name)).collect());
    for (i, c) in cards.iter().enumerate() {
        grid.attach(&c.button, i as i32 % COLUMNS, i as i32 / COLUMNS, 1, 1);
        let s = settings.clone();
        let id = c.id;
        c.button.connect_clicked(move |_| s.set("page_theme", id));
    }
    root.append(&grid);

    let dialog = gtk::ColorDialog::builder().with_alpha(false).build();
    let bg_button = gtk::ColorDialogButton::builder().dialog(&dialog).valign(gtk::Align::Center).build();
    let fg_button = gtk::ColorDialogButton::builder().dialog(&dialog).valign(gtk::Align::Center).build();

    let group = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    group.add_css_class("boxed-list");
    let brightness = gtk::Scale::with_range(gtk::Orientation::Horizontal, themes::MIN_BRIGHTNESS, themes::MAX_BRIGHTNESS, 0.01);
    brightness.set_hexpand(false);
    brightness.set_draw_value(false);
    brightness.set_valign(gtk::Align::Center);
    brightness.set_width_request(120);
    let bright_val = gtk::Label::builder().width_request(44).xalign(1.0).valign(gtk::Align::Center).build();
    bright_val.add_css_class("dim-label");
    bright_val.add_css_class("numeric");
    let bright_box = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(6).valign(gtk::Align::Center).build();
    bright_box.append(&brightness);
    bright_box.append(&bright_val);
    let bright_row = adw::ActionRow::builder()
        .title("Sayfa parlaklığı")
        .subtitle("Ekran parlaklığından bağımsız")
        .build();
    bright_row.add_suffix(&bright_box);
    group.append(&bright_row);
    let custom_row = adw::ActionRow::builder().title("Özel renkler").build();
    for (name, tip, button) in [("Zemin", "Sayfa zemin rengi", &bg_button), ("Yazı", "Yazı rengi", &fg_button)] {
        let label = gtk::Label::new(Some(name));
        label.add_css_class("caption");
        button.set_tooltip_text(Some(tip));
        custom_row.add_suffix(&label);
        custom_row.add_suffix(button);
    }
    let preserve_row = adw::SwitchRow::builder().title("Resimleri koru").subtitle("Fotoğraflar orijinal renginde kalır").build();
    group.append(&preserve_row);
    let vibrance = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
    vibrance.set_hexpand(false);
    vibrance.set_draw_value(false);
    vibrance.set_valign(gtk::Align::Center);
    vibrance.set_width_request(120);
    let vib_val = gtk::Label::builder().width_request(44).xalign(1.0).valign(gtk::Align::Center).build();
    vib_val.add_css_class("dim-label");
    vib_val.add_css_class("numeric");
    let vib_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    vib_box.append(&vibrance);
    vib_box.append(&vib_val);
    let vib_row = adw::ActionRow::builder().title("Renk canlılığı").subtitle("Renkli yazı ve vurguların tonu").build();
    vib_row.add_suffix(&vib_box);
    group.append(&vib_row);
    group.append(&custom_row);
    root.append(&group);
    let scroll = gtk::ScrolledWindow::builder().child(&root)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true).propagate_natural_height(true).build();
    popover.set_child(Some(&scroll));

    let sync = {
        let settings = settings.clone();
        let cards = cards.clone();
        let (bg_button, fg_button, preserve_row, vibrance, brightness, bright_val) = (
            bg_button.clone(),
            fg_button.clone(),
            preserve_row.clone(),
            vibrance.clone(),
            brightness.clone(),
            bright_val.clone(),
        );
        let updating = updating.clone();
        let css = css.clone();
        let vib_val = vib_val.clone();
        Rc::new(move || {
            updating.set(true);
            let current = settings.str("page_theme");
            for c in cards.iter() {
                let selected = c.id == current;
                c.check.set_visible(selected);
                if selected {
                    c.button.add_css_class("selected");
                } else {
                    c.button.remove_css_class("selected");
                }
            }
            bg_button.set_rgba(&parse_rgba(&settings.str("custom_bg")));
            fg_button.set_rgba(&parse_rgba(&settings.str("custom_fg")));
            preserve_row.set_active(settings.bool("preserve_images"));
            let value = settings.f64("vibrance");
            vibrance.set_value(value);
            vib_val.set_label(&format!("%{:.0}", value * 100.0));
            let b = settings.f64("page_brightness").clamp(themes::MIN_BRIGHTNESS, themes::MAX_BRIGHTNESS);
            brightness.set_value(b);
            bright_val.set_label(&format!("%{:.0}", b * 100.0));
            let original = current == themes::ORIGINAL;
            preserve_row.set_sensitive(!original);
            vib_row.set_sensitive(!original);
            let mut rules = String::new();
            for p in themes::PRESETS {
                rules.push_str(&format!(".swatch-{} {{ background-color: {}; color: {}; }}\n", p.0, p.2, p.3));
            }
            rules.push_str(&format!(
                ".swatch-custom {{ background-color: {}; color: {}; }}\n",
                settings.str("custom_bg"),
                settings.str("custom_fg")
            ));
            css.load_from_string(&rules);
            updating.set(false);
        })
    };
    sync();

    {
        let sync = sync.clone();
        let updating = updating.clone();
        settings.connect_changed(move |key| {
            if !updating.get()
                && matches!(key, "page_theme" | "custom_bg" | "custom_fg" | "preserve_images" | "vibrance" | "page_brightness")
            {
                sync();
            }
        });
    }
    for button in [&bg_button, &fg_button] {
        let settings = settings.clone();
        let updating = updating.clone();
        let (bg, fg) = (bg_button.clone(), fg_button.clone());
        button.connect_rgba_notify(move |_| {
            if updating.get() {
                return;
            }
            updating.set(true);
            settings.set("custom_bg", to_hex(&bg.rgba()));
            settings.set("custom_fg", to_hex(&fg.rgba()));
            updating.set(false);
            settings.set("page_theme", themes::CUSTOM);
        });
    }
    {
        let settings = settings.clone();
        let updating = updating.clone();
        preserve_row.connect_active_notify(move |row| {
            if !updating.get() {
                settings.set("preserve_images", row.is_active());
            }
        });
    }
    {
        let settings = settings.clone();
        let updating = updating.clone();
        vibrance.connect_value_changed(move |scale| {
            if !updating.get() {
                let pct = (scale.value() * 100.0).round();
                vib_val.set_label(&format!("%{pct:.0}"));
                settings.set("vibrance", pct / 100.0);
            }
        });
    }
    {
        let settings = settings.clone();
        let updating = updating.clone();
        let bright_val = bright_val.clone();
        brightness.connect_value_changed(move |scale| {
            if !updating.get() {
                let val = (scale.value() * 100.0).round() / 100.0;
                bright_val.set_label(&format!("%{:.0}", val * 100.0));
                settings.set("page_brightness", val);
            }
        });
    }
    let _ = glib::MainContext::default();
    popover
}
