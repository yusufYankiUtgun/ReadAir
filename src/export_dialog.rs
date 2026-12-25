//! Temalı PDF dışa aktar diyaloğu (Taslak A: solda canlı sayfa önizlemesi, sağda tema kartları).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{gdk, glib};

use crate::doc::Tile;
use crate::export::ExportTheme;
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
    if id == themes::CUSTOM {
        swatch.add_css_class("export-swatch-custom");
    } else {
        swatch.add_css_class(&format!("swatch-{id}"));
    }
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
    let label = gtk::Label::builder()
        .label(name)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(9)
        .build();
    label.add_css_class("caption");
    label.add_css_class("theme-name");
    bx.append(&label);
    button.set_child(Some(&bx));
    Card { id, button, check }
}

/// Dışa aktar diyaloğu açıkken arka plandan gelen temasız sayfa önizlemesini alır.
pub struct PreviewSink {
    set_raw: Rc<dyn Fn(Tile, Vec<[i32; 4]>)>,
}

impl PreviewSink {
    pub fn set_preview(&self, tile: Tile, images: Vec<[i32; 4]>) {
        (self.set_raw)(tile, images);
    }
}

struct State {
    theme_id: RefCell<String>,
    custom_bg: RefCell<String>,
    custom_fg: RefCell<String>,
    preserve_images: Cell<bool>,
    vibrance: Cell<f64>,
    raw_preview: RefCell<Option<(Tile, Vec<[i32; 4]>)>>,
}

impl State {
    fn to_export_theme(&self) -> ExportTheme {
        let id = self.theme_id.borrow().clone();
        let cbg = self.custom_bg.borrow().clone();
        let cfg = self.custom_fg.borrow().clone();
        let t = themes::find(&id, &cbg, &cfg);
        ExportTheme {
            id: t.id.to_string(),
            bg: t.bg,
            fg: t.fg,
            vibrance: self.vibrance.get() as f32,
            preserve_images: self.preserve_images.get(),
        }
    }
}

/// Taslak A: solda canlı sayfa önizlemesi, sağda tema kartları ve ince ayarlar.
pub fn present(
    parent: &gtk::Window,
    settings: &Settings,
    page_count: usize,
    on_export: impl Fn(ExportTheme) + 'static,
) -> PreviewSink {
    thread_local! {
        static EXPORT_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    }
    let css = EXPORT_CSS.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let provider = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
        }
        *slot.borrow_mut() = Some(provider.clone());
        provider
    });

    let initial = ExportTheme::from_settings(settings);
    let state = Rc::new(State {
        theme_id: RefCell::new(initial.id),
        custom_bg: RefCell::new(settings.str("custom_bg")),
        custom_fg: RefCell::new(settings.str("custom_fg")),
        preserve_images: Cell::new(initial.preserve_images),
        vibrance: Cell::new(settings.f64("vibrance")),
        raw_preview: RefCell::new(None),
    });

    // --- Üst çubuk: Vazgeç | PDF Olarak Dışa Aktar | Dışa Aktar… ---
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let cancel_btn = gtk::Button::with_label("Vazgeç");
    let export_btn = gtk::Button::with_label("Dışa Aktar…");
    export_btn.add_css_class("suggested-action");
    header.pack_start(&cancel_btn);
    header.pack_end(&export_btn);

    // --- Sol sütun: canlı sayfa önizlemesi ---
    let picture = gtk::Picture::builder()
        .hexpand(true)
        .vexpand(true)
        .build();
    let paper = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .overflow(gtk::Overflow::Hidden)
        .width_request(186)
        .height_request(254)
        .build();
    paper.add_css_class("export-preview-paper");
    paper.append(&picture);

    let caption = gtk::Label::builder().halign(gtk::Align::Center).build();
    caption.add_css_class("caption");
    caption.add_css_class("dim-label");

    let preview_well = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .valign(gtk::Align::Fill)
        .halign(gtk::Align::Fill)
        .width_request(214)
        .build();
    preview_well.add_css_class("export-preview-well");
    let paper_wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .vexpand(true)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    paper_wrap.append(&paper);
    preview_well.append(&paper_wrap);
    preview_well.append(&caption);

    // --- Sağ sütun: tema kartları ve ince ayarlar ---
    let controls = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .hexpand(true)
        .build();
    let heading = gtk::Label::builder().label("Sayfa Teması").xalign(0.0).build();
    heading.add_css_class("heading");
    controls.append(&heading);

    let grid = gtk::Grid::builder().column_spacing(4).row_spacing(6).column_homogeneous(true).build();
    let mut entries: Vec<(&'static str, &'static str)> = themes::PRESETS.iter().map(|p| (p.0, p.1)).collect();
    entries.push((themes::CUSTOM, "Özel"));
    let cards: Rc<Vec<Card>> = Rc::new(entries.iter().map(|(id, name)| card(id, name)).collect());
    for (i, c) in cards.iter().enumerate() {
        grid.attach(&c.button, i as i32 % COLUMNS, i as i32 / COLUMNS, 1, 1);
    }
    controls.append(&grid);

    let color_dlg = gtk::ColorDialog::builder().with_alpha(false).build();
    let bg_button = gtk::ColorDialogButton::builder().dialog(&color_dlg).valign(gtk::Align::Center).build();
    let fg_button = gtk::ColorDialogButton::builder().dialog(&color_dlg).valign(gtk::Align::Center).build();

    let group = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    group.add_css_class("boxed-list");

    let custom_row = adw::ActionRow::builder().title("Özel renkler").subtitle("Arka plan ve yazı rengi").build();
    custom_row.add_suffix(&bg_button);
    custom_row.add_suffix(&fg_button);
    group.append(&custom_row);

    let preserve_row = adw::SwitchRow::builder()
        .title("Resimleri koru")
        .subtitle("Fotoğraflar orijinal renginde kalır")
        .build();
    group.append(&preserve_row);

    let vibrance = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
    vibrance.set_hexpand(true);
    vibrance.set_draw_value(false);
    vibrance.set_valign(gtk::Align::Center);
    vibrance.set_width_request(140);
    let vib_row = adw::ActionRow::builder()
        .title("Renk canlılığı")
        .subtitle("Renkli yazı ve vurguların tonu")
        .build();
    vib_row.add_suffix(&vibrance);
    group.append(&vib_row);

    controls.append(&group);

    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(16)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    body.append(&preview_well);
    body.append(&controls);

    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&body));

    let dialog = adw::Dialog::builder()
        .title("PDF Olarak Dışa Aktar")
        .content_width(660)
        .child(&tv)
        .build();

    let updating = Rc::new(Cell::new(false));
    let sync = {
        let state = state.clone();
        let cards = cards.clone();
        let (bg_button, fg_button, preserve_row, vibrance) =
            (bg_button.clone(), fg_button.clone(), preserve_row.clone(), vibrance.clone());
        let (picture, paper, caption) = (picture.clone(), paper.clone(), caption.clone());
        let updating = updating.clone();
        let css = css.clone();
        Rc::new(move || {
            updating.set(true);
            let export_theme = state.to_export_theme();
            for c in cards.iter() {
                let selected = c.id == export_theme.id;
                c.check.set_visible(selected);
                if selected {
                    c.button.add_css_class("selected");
                } else {
                    c.button.remove_css_class("selected");
                }
            }
            bg_button.set_rgba(&parse_rgba(&state.custom_bg.borrow()));
            fg_button.set_rgba(&parse_rgba(&state.custom_fg.borrow()));
            preserve_row.set_active(state.preserve_images.get());
            vibrance.set_value(state.vibrance.get());

            let original = export_theme.is_original();
            preserve_row.set_sensitive(!original);
            vibrance.set_sensitive(!original);

            caption.set_label(&format!("{} · {page_count} sayfa", export_theme.label()));

            let mut rules = String::new();
            for p in themes::PRESETS {
                rules.push_str(&format!(".swatch-{} {{ background-color: {}; color: {}; }}\n", p.0, p.2, p.3));
            }
            rules.push_str(&format!(
                ".export-swatch-custom {{ background-color: {}; color: {}; }}\n",
                state.custom_bg.borrow(),
                state.custom_fg.borrow()
            ));
            rules.push_str(&format!(".export-preview-paper {{ background-color: {}; }}\n", export_theme.bg));
            css.load_from_string(&rules);

            // Canlı önizleme dokusunu anlık güncelle (<1 ms).
            if let Some((ref tile, ref images)) = *state.raw_preview.borrow() {
                let mut data = tile.data.clone();
                if let Some(tf) = export_theme.transform() {
                    let preserve: &[[i32; 4]] = if export_theme.preserve_images { images.as_slice() } else { &[] };
                    tf.apply_rgb(&mut data, tile.stride, tile.width as usize, tile.height as usize, preserve);
                }
                let tex = gdk::Texture::from_rgb(tile.width as i32, tile.height as i32, glib::Bytes::from_owned(data), tile.stride);
                // Önizleme kutusunun en-boy oranını sayfa oranına uydur.
                let (tw, th) = (tile.width as f64, tile.height as f64);
                let scale = (186.0 / tw.max(1.0)).min(264.0 / th.max(1.0));
                paper.set_size_request((tw * scale).round().max(80.0) as i32, (th * scale).round().max(80.0) as i32);
                picture.set_paintable(Some(&tex));
            }
            updating.set(false);
        })
    };
    sync();

    for c in cards.iter() {
        let state = state.clone();
        let sync = sync.clone();
        let id = c.id;
        c.button.connect_clicked(move |_| {
            *state.theme_id.borrow_mut() = id.to_string();
            sync();
        });
    }

    for button in [&bg_button, &fg_button] {
        let state = state.clone();
        let sync = sync.clone();
        let updating = updating.clone();
        let (bg, fg) = (bg_button.clone(), fg_button.clone());
        button.connect_rgba_notify(move |_| {
            if updating.get() {
                return;
            }
            *state.custom_bg.borrow_mut() = to_hex(&bg.rgba());
            *state.custom_fg.borrow_mut() = to_hex(&fg.rgba());
            *state.theme_id.borrow_mut() = themes::CUSTOM.to_string();
            sync();
        });
    }

    {
        let state = state.clone();
        let sync = sync.clone();
        let updating = updating.clone();
        preserve_row.connect_active_notify(move |row| {
            if !updating.get() {
                state.preserve_images.set(row.is_active());
                sync();
            }
        });
    }

    {
        let state = state.clone();
        let sync = sync.clone();
        let updating = updating.clone();
        vibrance.connect_value_changed(move |scale| {
            if !updating.get() {
                state.vibrance.set((scale.value() * 100.0).round() / 100.0);
                sync();
            }
        });
    }

    {
        let d = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            d.close();
        });
    }

    {
        let d = dialog.clone();
        let state = state.clone();
        export_btn.connect_clicked(move |_| {
            let chosen = state.to_export_theme();
            d.close();
            on_export(chosen);
        });
    }

    dialog.set_default_widget(Some(&export_btn));
    dialog.present(Some(parent));

    let set_raw = {
        let state = state.clone();
        let sync = sync.clone();
        Rc::new(move |tile: Tile, images: Vec<[i32; 4]>| {
            *state.raw_preview.borrow_mut() = Some((tile, images));
            sync();
        })
    };
    PreviewSink { set_raw }
}
