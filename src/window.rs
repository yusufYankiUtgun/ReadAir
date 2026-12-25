//! Ana pencere: kitaplık + okuyucu.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::doc::{DocInfo, DocxEngine, Layout};
use crate::esign_popover::Badge;
use crate::export::ExportTheme;
use crate::library::{display_name, LibraryStore, LibraryView, NavState};
use crate::render::{Cmd, Msg, Renderer};
use crate::settings::Settings;
use crate::sidebar::Sidebar;
use crate::view::{PdfView, ZoomMode};
use crate::{dialogs, export, export_dialog, printing, theme_popover, themes, APP_NAME};

const ZOOM_PRESETS: &[u32] = &[50, 75, 100, 125, 150, 200, 300, 400];
const OSD_HIDE: Duration = Duration::from_millis(2200);
/// Yüzen kenar dosya geçişi oklarının tetiklendiği dar kenar genişliği (px).
const EDGE_NAV_X: f64 = 68.0;
const DOC_ACTIONS: &[&str] = &[
    "export-pdf", "print", "properties", "reload", "find", "find-next", "find-prev", "zoom-in", "zoom-out", "zoom-reset",
    "zoom-mode", "zoom-percent", "rotate-left", "rotate-right", "sidebar", "back", "forward", "goto-page",
    "next-page", "prev-page", "library",
];

/// Açılır menünün içindeki kaydırma alanını kapatır: kısa menü hep tam boyunda görünsün.
fn no_scroll(w: &gtk::Widget) {
    if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>() {
        sw.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        sw.set_propagate_natural_height(true);
        sw.set_propagate_natural_width(true);
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        no_scroll(&x);
        c = x.next_sibling();
    }
}

fn rgba(c: [f32; 3], a: f32) -> gdk::RGBA {
    gdk::RGBA::new(c[0], c[1], c[2], a)
}

/// Bir sekme: belge okuyucu ve kitaplık. Sekmeyi taşıyan pencere `Shell`'dir.
pub struct WindowInner {
    /// Sekmenin şu an bulunduğu pencere (sekme başka pencereye taşınabilir).
    shell: RefCell<Weak<ShellInner>>,
    /// Okuyucu başlığının altındaki sekme çubuğu (tek sekmede gizli).
    reader_tab_bar: adw::TabBar,
    /// Kitaplık görünümü kuruluysa onun sekme çubuğu.
    lib_tab_bar: RefCell<Option<adw::TabBar>>,
    /// Kitaplık bellekten bırakıldığında korunan gezinme durumu (seçili görünüm, açık klasörler).
    lib_state: RefCell<NavState>,
    settings: Settings,
    library: LibraryStore,
    renderer: Rc<Renderer>,
    gen: Cell<u64>,
    keep_images: Cell<bool>,
    path: RefCell<Option<String>>,
    pending_path: RefCell<Option<String>>,
    /// Komşu belge geçişi (`Shift+←/→`) için sabitlenmiş sıralı dosya listesi.
    doc_list: RefCell<Vec<String>>,
    info: RefCell<Option<DocInfo>>,
    password: RefCell<Option<String>>,
    search_id: Cell<u64>,
    search_jumped: Cell<bool>,
    searching: Cell<bool>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    reload_source: RefCell<Option<glib::SourceId>>,
    state_source: RefCell<Option<glib::SourceId>>,
    osd_source: RefCell<Option<glib::SourceId>>,
    osd_hover: Cell<bool>,
    opening_reload: Cell<bool>,
    /// Belge yokken açılış sürüyor: okuyucu boş gösteriliyor, gecikirse ortada dönen simge.
    loading_source: RefCell<Option<glib::SourceId>>,
    /// Sonraki açma/yeniden yüklemede kullanılacak DOCX motoru.
    docx_engine: Cell<DocxEngine>,
    /// Motor geçişi sürüyor (yeniden yükleme bittiğinde bildirilir).
    switching_engine: Cell<bool>,
    export_seq: Cell<u64>,
    export_done: RefCell<HashMap<u64, Box<dyn FnOnce(Result<(), String>)>>>,
    export_preview: RefCell<Option<(u64, export_dialog::PreviewSink)>>,

    stack: gtk::Stack,
    toasts: adw::ToastOverlay,
    library_view: RefCell<Option<LibraryView>>,
    view: PdfView,
    sidebar: Sidebar,
    split: adw::OverlaySplitView,
    reader_toolbar: adw::ToolbarView,
    reader_overlay: gtk::Overlay,
    prev_doc_rev: gtk::Revealer,
    next_doc_rev: gtk::Revealer,
    prev_doc_btn: gtk::Button,
    next_doc_btn: gtk::Button,
    has_prev_doc: Cell<bool>,
    has_next_doc: Cell<bool>,
    title: adw::WindowTitle,
    search_bar: gtk::SearchBar,
    search_entry: gtk::SearchEntry,
    search_count: gtk::Label,
    osd: gtk::Revealer,
    page_entry: gtk::Entry,
    page_total: gtk::Label,
    page_nav: gtk::Box,
    zoom_button: gtk::MenuButton,
    theme_btn: gtk::MenuButton,
    engine_switch: gtk::Box,
    engine_spinner: gtk::Spinner,
    /// Belge e-imzalıysa başlık çubuğunda görünen rozet.
    esign_badge: Badge,
    loading: gtk::Spinner,
    progress: gtk::ProgressBar,
}

#[derive(Clone)]
pub struct Window(pub Rc<WindowInner>);

/// Sayfa temasından bağımsız, seçili değeri gösteren arayüz tercihleri.
fn style_selector() -> gtk::Box {
    let bx = gtk::Box::builder().homogeneous(true).spacing(3).build();
    bx.add_css_class("style-selector");
    for (value, label) in [("system", "Sistem"), ("light", "Açık"), ("dark", "Koyu")] {
        let b = gtk::ToggleButton::builder()
            .label(label)
            .action_name("app.ui-style")
            .action_target(&value.to_variant())
            .focus_on_click(false)
            .build();
        bx.append(&b);
    }
    bx
}

pub fn menu_button(library: bool) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let open = gio::Menu::new();
    open.append(Some("Dosya Aç…"), Some("win.open"));
    open.append(Some("Yeni Sekme"), Some("win.new-tab"));
    open.append(Some("Yeni Pencere"), Some("app.new-window"));
    if !library {
        let home = gio::MenuItem::new(Some("Kitaplığa Dön"), Some("win.library"));
        home.set_attribute_value("accel", Some(&"<Alt>Home".to_variant()));
        open.append_item(&home);
    }
    menu.append_section(None, &open);
    let prefs = gio::Menu::new();
    if library {
        let files = gio::Menu::new();
        files.append(Some("Belge Ekle…"), Some("lib.add"));
        files.append(Some("Yeni Klasör…"), Some("lib.new-folder"));
        menu.append_section(Some("Kitaplık"), &files);
        prefs.append(Some("Ana Klasörü Değiştir…"), Some("lib.choose-root"));
    }
    if !library {
        let s2 = gio::Menu::new();
        s2.append(Some("PDF Olarak Dışa Aktar…"), Some("win.export-pdf"));
        s2.append(Some("Yazdır…"), Some("win.print"));
        s2.append(Some("Belge Özellikleri"), Some("win.properties"));
        s2.append(Some("Yeniden Yükle"), Some("win.reload"));
        menu.append_section(Some("Belge"), &s2);
        let s3 = gio::Menu::new();
        for (label, action, accel) in [
            ("Sola Döndür", "win.rotate-left", "<Control>Left"),
            ("Sağa Döndür", "win.rotate-right", "<Control>Right"),
        ] {
            let item = gio::MenuItem::new(Some(label), Some(action));
            item.set_attribute_value("accel", Some(&accel.to_variant()));
            s3.append_item(&item);
        }
        s3.append(Some("Tam Ekran"), Some("win.fullscreen"));
        menu.append_section(Some("Görünüm"), &s3);
    }
    if crate::office::available() {
        let engines = gio::Menu::new();
        engines.append(Some("ReadAir (anında açılır)"), Some("app.docx-engine::native"));
        engines.append(Some("OnlyOffice (Office ile birebir)"), Some("app.docx-engine::onlyoffice"));
        prefs.append_submenu(Some("Varsayılan Office Motoru"), &engines);
    }
    if prefs.n_items() > 0 {
        menu.append_section(Some("Tercihler"), &prefs);
    }
    let style = gio::MenuItem::new(None, None);
    style.set_attribute_value("custom", Some(&"style".to_variant()));
    let appearance = gio::Menu::new();
    appearance.append_item(&style);
    menu.append_section(Some("Arayüz Teması"), &appearance);
    let s4 = gio::Menu::new();
    s4.append(Some("Klavye Kısayolları"), Some("win.show-help-overlay"));
    s4.append(Some(&format!("{APP_NAME} Hakkında")), Some("app.about"));
    menu.append_section(None, &s4);
    let button = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).primary(true).tooltip_text("Ana Menü").build();
    if let Some(pop) = button.popover().and_downcast::<gtk::PopoverMenu>() {
        pop.add_css_class("main-menu");
        pop.add_child(&style_selector(), "style");
    }
    button
}

impl Window {
    pub fn new(settings: Settings, library: LibraryStore, with_library: bool) -> Window {
        let (renderer, rx) = Renderer::take_or_spawn();
        let renderer = Rc::new(renderer);

        // --- okuyucu ---
        let view = PdfView::new();
        view.set_renderer(renderer.clone());
        let scroller = gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).build();

        let prev_b = gtk::Button::builder().icon_name("go-up-symbolic").tooltip_text("Önceki sayfa").action_name("win.prev-page").build();
        let next_b = gtk::Button::builder().icon_name("go-down-symbolic").tooltip_text("Sonraki sayfa").action_name("win.next-page").build();
        for b in [&prev_b, &next_b] {
            b.add_css_class("flat");
            b.add_css_class("circular");
        }
        let page_entry = gtk::Entry::builder()
            .width_chars(3)
            .max_width_chars(5)
            .xalign(0.5)
            .input_purpose(gtk::InputPurpose::Digits)
            .tooltip_text("Sayfaya git (Ctrl+L)")
            .build();
        page_entry.add_css_class("page-entry");
        page_entry.add_css_class("numeric");
        let page_total = gtk::Label::new(None);
        for c in ["dim-label", "numeric", "page-total"] {
            page_total.add_css_class(c);
        }
        let zoom_menu = gio::Menu::new();
        let fit = gio::Menu::new();
        fit.append(Some("Genişliğe Sığdır"), Some("win.zoom-mode::fit-width"));
        fit.append(Some("Sayfaya Sığdır"), Some("win.zoom-mode::fit-page"));
        zoom_menu.append_section(None, &fit);
        let presets = gio::Menu::new();
        for p in ZOOM_PRESETS {
            presets.append(Some(&format!("%{p}")), Some(&format!("win.zoom-percent::{p}")));
        }
        zoom_menu.append_section(None, &presets);
        let zoom_button = gtk::MenuButton::builder().label("%100").menu_model(&zoom_menu).tooltip_text("Yakınlaştırma").direction(gtk::ArrowType::Up).build();
        for c in ["flat", "numeric", "zoom-button"] {
            zoom_button.add_css_class(c);
        }
        let zoom_out = gtk::Button::builder().icon_name("zoom-out-symbolic").tooltip_text("Uzaklaştır (Ctrl+−)").action_name("win.zoom-out").build();
        let zoom_in = gtk::Button::builder().icon_name("zoom-in-symbolic").tooltip_text("Yakınlaştır (Ctrl++)").action_name("win.zoom-in").build();
        for b in [&zoom_out, &zoom_in] {
            b.add_css_class("flat");
            b.add_css_class("circular");
        }
        let page_nav = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        page_nav.append(&prev_b);
        page_nav.append(&page_entry);
        page_nav.append(&page_total);
        page_nav.append(&next_b);
        let sep = gtk::Separator::new(gtk::Orientation::Vertical);
        sep.add_css_class("osd-sep");
        page_nav.append(&sep);
        let osd_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        osd_box.add_css_class("osd-bar");
        osd_box.append(&page_nav);
        osd_box.append(&zoom_out);
        osd_box.append(&zoom_button);
        osd_box.append(&zoom_in);
        let osd = gtk::Revealer::builder()
            .child(&osd_box)
            .reveal_child(true)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(20)
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(220)
            .build();
        osd.connect_child_revealed_notify(|r| r.set_can_target(r.is_child_revealed()));
        let overlay = gtk::Overlay::builder().child(&scroller).build();
        overlay.add_overlay(&osd);
        let prev_doc_btn = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text("Önceki belge (Shift+←)")
            .action_name("win.prev-doc")
            .focus_on_click(false)
            .build();
        let next_doc_btn = gtk::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text("Sonraki belge (Shift+→)")
            .action_name("win.next-doc")
            .focus_on_click(false)
            .build();
        for b in [&prev_doc_btn, &next_doc_btn] {
            b.add_css_class("flat");
            b.add_css_class("circular");
            b.add_css_class("edge-doc-btn");
        }
        let prev_doc_rev = gtk::Revealer::builder()
            .child(&prev_doc_btn)
            .reveal_child(false)
            .can_target(false)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .margin_start(14)
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(180)
            .build();
        let next_doc_rev = gtk::Revealer::builder()
            .child(&next_doc_btn)
            .reveal_child(false)
            .can_target(false)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .margin_end(18)
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(180)
            .build();
        for r in [&prev_doc_rev, &next_doc_rev] {
            r.connect_child_revealed_notify(|rev| rev.set_can_target(rev.is_child_revealed()));
            overlay.add_overlay(r);
        }
        let loading = gtk::Spinner::builder()
            .visible(false)
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .can_target(false)
            .build();
        overlay.add_overlay(&loading);
        // Okuma ilerlemesi: içerik alanının üst kenarında (başlık çubuğunun hemen altında;
        // tam ekranda başlık gizlenince ekranın tepesinde) ince çizgi.
        let progress = gtk::ProgressBar::builder()
            .valign(gtk::Align::Start)
            .hexpand(true)
            .can_target(false)
            .visible(false)
            .build();
        progress.add_css_class("reading-progress");
        overlay.add_overlay(&progress);

        let search_entry = gtk::SearchEntry::builder().placeholder_text("Belgede ara").width_chars(6).max_width_chars(30).search_delay(200).build();
        let search_count = gtk::Label::builder().width_chars(9).build();
        for c in ["dim-label", "numeric", "search-count"] {
            search_count.add_css_class(c);
        }
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        nav.add_css_class("linked");
        nav.append(&gtk::Button::builder().icon_name("go-up-symbolic").tooltip_text("Önceki (Shift+Enter)").action_name("win.find-prev").build());
        nav.append(&gtk::Button::builder().icon_name("go-down-symbolic").tooltip_text("Sonraki (Enter)").action_name("win.find-next").build());
        let sbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        sbox.append(&search_entry);
        sbox.append(&search_count);
        sbox.append(&nav);
        let search_bar = gtk::SearchBar::builder().child(&sbox).build();
        search_bar.connect_entry(&search_entry);

        let header = adw::HeaderBar::new();
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Kitaplık (Alt+Home)").action_name("win.library").build();
        let sidebar_btn = gtk::ToggleButton::builder().icon_name("sidebar-show-symbolic").tooltip_text("Kenar Çubuğu (F9)").build();
        sidebar_btn.add_css_class("sidebar-toggle");
        header.pack_start(&back);
        header.pack_start(&sidebar_btn);
        let title = adw::WindowTitle::new("", "");
        let document = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        document.add_css_class("document-heading");
        document.append(&title);
        let compact_title = title.downgrade();
        search_bar.connect_search_mode_enabled_notify(move |bar| {
            if let Some(title) = compact_title.upgrade() {
                if bar.is_search_mode() {
                    title.add_css_class("searching");
                } else {
                    title.remove_css_class("searching");
                }
                title.queue_resize();
            }
        });
        header.set_title_widget(Some(&document));
        let theme_btn = gtk::MenuButton::builder()
            .icon_name("readair-page-theme-symbolic")
            .tooltip_text("Sayfa Teması")
            .popover(&theme_popover::build(&settings))
            .build();
        let search_btn = gtk::ToggleButton::builder().icon_name("system-search-symbolic").tooltip_text("Ara (Ctrl+F)").build();
        search_btn.bind_property("active", &search_bar, "search-mode-enabled").bidirectional().build();
        let reader_new_tab_btn = gtk::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text("Yeni Sekme (Ctrl+T)")
            .action_name("win.new-tab")
            .build();
        header.pack_end(&menu_button(false));
        header.pack_end(&theme_btn);
        header.pack_end(&search_btn);
        header.pack_start(&reader_new_tab_btn);

        // Office motor geçişi: DOCX/PPTX açıkken ve OnlyOffice kuruluyken görünür.
        let engine_spinner = gtk::Spinner::builder().visible(false).margin_end(6).build();
        let engine_switch = gtk::Box::builder().visible(false).valign(gtk::Align::Center).build();
        let engine_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        engine_buttons.add_css_class("linked");
        engine_buttons.add_css_class("engine-switch");
        for (engine, tip) in [
            (DocxEngine::Native, "ReadAir motoru: anında açılır"),
            (DocxEngine::OnlyOffice, "OnlyOffice motoru: Office ile birebir sayfa düzeni"),
        ] {
            let b = gtk::ToggleButton::builder().label(engine.label()).tooltip_text(tip).focus_on_click(false).build();
            b.set_action_name(Some("win.docx-engine"));
            b.set_action_target_value(Some(&engine.as_str().to_variant()));
            engine_buttons.append(&b);
        }
        engine_switch.append(&engine_spinner);
        engine_switch.append(&engine_buttons);
        header.pack_end(&engine_switch);
        let esign_badge = Badge::new();
        header.pack_end(&esign_badge.button);
        // Dar pencerede sağda yer kalmaz: ikisi belge adının satırına iner, genişleyince geri döner.
        let (heading, engine, badge) = (document.downgrade(), engine_switch.downgrade(), esign_badge.button.downgrade());
        header.connect_narrow_notify(move |h| {
            let (h, heading, engine, badge) = (h.clone(), heading.clone(), engine.clone(), badge.clone());
            glib::idle_add_local_once(move || {
                let (Some(heading), Some(engine), Some(badge)) = (heading.upgrade(), engine.upgrade(), badge.upgrade()) else { return };
                engine.unparent();
                badge.unparent();
                if h.is_narrow() {
                    heading.append(&engine);
                    heading.append(&badge);
                } else {
                    h.pack_end(&engine);
                    h.pack_end(&badge);
                }
            });
        });

        let reader_tab_bar = new_tab_bar();
        let reader_toolbar = adw::ToolbarView::new();
        reader_toolbar.add_top_bar(&header);
        reader_toolbar.add_top_bar(&reader_tab_bar);
        reader_toolbar.add_top_bar(&search_bar);
        reader_toolbar.set_content(Some(&overlay));

        let sidebar = Sidebar::new();
        sidebar.set_renderer(renderer.clone());
        let split = adw::OverlaySplitView::builder()
            .sidebar(sidebar.widget())
            .content(&reader_toolbar)
            .min_sidebar_width(160.0)
            .max_sidebar_width(220.0)
            .sidebar_width_fraction(0.17)
            .show_sidebar(settings.bool("sidebar"))
            .build();
        split.bind_property("show-sidebar", &sidebar_btn, "active").bidirectional().sync_create().build();

        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(160).build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&stack));

        let inner = Rc::new(WindowInner {
            shell: RefCell::new(Weak::new()),
            reader_tab_bar,
            lib_tab_bar: RefCell::new(None),
            lib_state: RefCell::new(NavState::default()),
            settings: settings.clone(),
            library: library.clone(),
            renderer,
            gen: Cell::new(0),
            keep_images: Cell::new(false),
            path: RefCell::new(None),
            pending_path: RefCell::new(None),
            doc_list: RefCell::new(Vec::new()),
            info: RefCell::new(None),
            password: RefCell::new(None),
            search_id: Cell::new(0),
            search_jumped: Cell::new(false),
            searching: Cell::new(false),
            monitor: RefCell::new(None),
            reload_source: RefCell::new(None),
            state_source: RefCell::new(None),
            osd_source: RefCell::new(None),
            osd_hover: Cell::new(false),
            opening_reload: Cell::new(false),
            loading_source: RefCell::new(None),
            docx_engine: Cell::new(DocxEngine::parse(&settings.str("docx_engine"))),
            switching_engine: Cell::new(false),
            export_seq: Cell::new(0),
            export_done: RefCell::new(HashMap::new()),
            export_preview: RefCell::new(None),
            stack: stack.clone(),
            toasts,
            library_view: RefCell::new(None),
            view: view.clone(),
            sidebar: sidebar.clone(),
            split: split.clone(),
            reader_toolbar: reader_toolbar.clone(),
            reader_overlay: overlay,
            prev_doc_rev,
            next_doc_rev,
            prev_doc_btn,
            next_doc_btn,
            has_prev_doc: Cell::new(false),
            has_next_doc: Cell::new(false),
            title,
            search_bar: search_bar.clone(),
            search_entry: search_entry.clone(),
            search_count,
            osd: osd.clone(),
            page_entry: page_entry.clone(),
            page_total,
            page_nav,
            zoom_button: zoom_button.clone(),
            theme_btn,
            engine_switch,
            engine_spinner,
            esign_badge,
            loading,
            progress,
        });
        let this = Window(inner);

        stack.add_named(&split, Some("reader"));
        if with_library {
            this.ensure_library();
            stack.set_visible_child_name("library");
        } else {
            stack.set_visible_child_name("reader");
        }

        this.connect_signals(&search_btn);
        this.listen(rx);
        this.apply_theme();
        this.update_actions();
        this.update_title();
        this
    }

    /// Kitaplık görünümünü yalnızca gerektiğinde kurar (dosya açılışında kapaklar belleğe yüklenmez).
    fn ensure_library(&self) -> LibraryView {
        if let Some(lv) = self.0.library_view.borrow().as_ref() {
            return lv.clone();
        }
        let i = &self.0;
        let lv = LibraryView::new(i.library.clone(), i.settings.clone(), menu_button(true));
        lv.restore_nav_state(i.lib_state.borrow().clone());
        let bar = new_tab_bar();
        if let Some(shell) = self.shell() {
            bar.set_view(Some(&shell.0.tabs));
        }
        lv.add_tab_bar(&bar);
        *i.lib_tab_bar.borrow_mut() = Some(bar);
        i.stack.add_named(lv.widget(), Some("library"));
        lv.set_host(Rc::new(LibHost(self.weak())));
        *i.library_view.borrow_mut() = Some(lv.clone());
        lv
    }

    /// Okuyucuya geçildiğinde kitaplık widget'larını ve kapak dokularını bellekten bırakır.
    fn release_library(&self) {
        let i = &self.0;
        let lv = i.library_view.borrow_mut().take();
        if let Some(bar) = i.lib_tab_bar.borrow_mut().take() {
            bar.set_view(None::<&adw::TabView>);
        }
        if let Some(lv) = lv {
            *i.lib_state.borrow_mut() = lv.nav_state();
            i.stack.remove(lv.widget());
            drop(lv);
            unsafe {
                libc::malloc_trim(0);
            }
        }
    }

    fn weak(&self) -> Weak<WindowInner> {
        Rc::downgrade(&self.0)
    }

    /// Belge yok ve açılmıyor: sekme kitaplığı gösteriyor.
    fn is_blank(&self) -> bool {
        self.0.path.borrow().is_none() && self.0.stack.visible_child_name().as_deref() == Some("library")
    }

    /// Sekmeyi kapatır; son sekmeyse pencere de kapanır.
    fn close_tab(&self) {
        if let (Some(shell), Some(page)) = (self.shell(), self.page()) {
            shell.0.tabs.close_page(&page);
        }
    }

    /// Sekmenin en dıştaki widget'ı (sekme sayfasının içeriği).
    fn root(&self) -> gtk::Widget {
        self.0.toasts.clone().upcast()
    }

    pub fn is_root(&self, w: &gtk::Widget) -> bool {
        &self.root() == w
    }

    fn shell(&self) -> Option<Shell> {
        self.0.shell.borrow().upgrade().map(Shell)
    }

    /// Sekmenin bulunduğu pencere.
    pub fn win(&self) -> Option<adw::ApplicationWindow> {
        self.shell().map(|s| s.0.win.clone())
    }

    /// Pencerede seçili sekme bu mu (pencere eylemleri ve başlığı yalnız ona bakar).
    fn is_current(&self) -> bool {
        self.shell().and_then(|s| s.0.tabs.selected_page()).is_some_and(|p| p.child() == self.root())
    }

    fn page(&self) -> Option<adw::TabPage> {
        self.shell().map(|s| s.0.tabs.page(&self.root()))
    }

    /// Sekmeyi bir pencereye bağlar (ilk eklenişte ya da başka pencereye taşınınca).
    fn attach(&self, shell: &Shell) {
        *self.0.shell.borrow_mut() = Rc::downgrade(&shell.0);
        self.0.reader_tab_bar.set_view(Some(&shell.0.tabs));
        if let Some(bar) = self.0.lib_tab_bar.borrow().as_ref() {
            bar.set_view(Some(&shell.0.tabs));
        }
        self.update_title();
    }

    /// Sekme arka plana geçti: geçici karo/küçük resim ve MuPDF önbelleklerini boşalt.
    fn on_background(&self) {
        self.0.view.trim_background();
        self.0.sidebar.clear_thumbs();
        self.0.renderer.send(Cmd::Purge);
    }

    /// Sekme yeniden öne geldi: görünen karoları ve açıksa küçük resimleri tamamla.
    fn on_foreground(&self) {
        self.0.view.resume_foreground();
        self.0.sidebar.refresh_thumbs();
    }

    pub fn present(&self) {
        if let Some(shell) = self.shell() {
            if let Some(page) = self.page() {
                shell.0.tabs.set_selected_page(&page);
            }
            shell.0.win.present();
        }
    }

    // ------------------------------------------------------------------
    // Sinyaller
    // ------------------------------------------------------------------

    fn connect_signals(&self, _search_btn: &gtk::ToggleButton) {
        let i = &self.0;
        macro_rules! w {
            ($body:expr) => {{
                let weak = self.weak();
                move || {
                    if let Some(inner) = weak.upgrade() {
                        let this = Window(inner);
                        #[allow(clippy::redundant_closure_call)]
                        ($body)(&this);
                    }
                }
            }};
        }
        let f = w!(|w: &Window| w.on_page_changed());
        i.view.connect_page_changed(move |_| f());
        // Kaydırma ve yerleşim (yakınlaştırma, pencere boyu) değişince ilerleme güncellenir.
        if let Some(adj) = i.view.vadj() {
            let f = w!(|w: &Window| w.update_progress());
            adj.connect_value_changed(move |_| f());
            let f = w!(|w: &Window| w.update_progress());
            adj.connect_changed(move |_| f());
        }
        let f = w!(|w: &Window| w.on_zoom_changed());
        i.view.connect_zoom_changed(f);
        let f = w!(|w: &Window| w.update_history_actions());
        i.view.connect_history_changed(f);
        let f = w!(|w: &Window| w.show_osd());
        i.view.connect_activity(f);
        // Açık belge başka bir pencerenin kitaplığından taşınır ya da klasörü yeniden adlandırılırsa
        // yeni yolu izle: konum eski yola kaydedilmesin, dosya izleyici kopmasın.
        let weak = self.weak();
        i.library.connect_renamed(move |old, new| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).on_path_moved(old, new);
            }
        });
        let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let weak = self.weak();
        menu.connect_pressed(move |g, _, x, y| {
            if let Some(inner) = weak.upgrade() {
                g.set_state(gtk::EventSequenceState::Claimed);
                Window(inner).view_menu(x, y);
            }
        });
        i.view.add_controller(menu);
        let weak = self.weak();
        i.view.connect_open_uri(move |uri| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).open_uri(&uri);
            }
        });

        let weak = self.weak();
        i.sidebar.connect_page_activated(move |p| {
            if let Some(inner) = weak.upgrade() {
                inner.view.goto_page(p, None, false, false);
                if inner.split.is_collapsed() {
                    inner.split.set_show_sidebar(false);
                }
            }
        });
        let weak = self.weak();
        i.sidebar.connect_outline_activated(move |p, y| {
            if let Some(inner) = weak.upgrade() {
                inner.view.goto_page(p, y, true, false);
                if inner.split.is_collapsed() {
                    inner.split.set_show_sidebar(false);
                }
            }
        });
        let s = i.settings.clone();
        i.split.connect_show_sidebar_notify(move |sp| {
            if !sp.is_collapsed() {
                s.set("sidebar", sp.shows_sidebar());
            }
        });

        let weak = self.weak();
        i.page_entry.connect_activate(move |e| {
            if let Some(inner) = weak.upgrade() {
                if let Ok(n) = e.text().trim().parse::<usize>() {
                    inner.view.goto_page(n.saturating_sub(1), None, true, false);
                }
                inner.view.grab_focus();
                Window(inner).update_page_label();
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let f = w!(|w: &Window| w.update_page_label());
        focus.connect_leave(move |_| f());
        i.page_entry.add_controller(focus);

        let hover = gtk::EventControllerMotion::new();
        let weak = self.weak();
        hover.connect_enter(move |_, _, _| {
            if let Some(inner) = weak.upgrade() {
                inner.osd_hover.set(true);
                Window(inner).show_osd();
            }
        });
        let weak = self.weak();
        hover.connect_leave(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.osd_hover.set(false);
            }
        });
        if let Some(child) = i.osd.child() {
            child.add_controller(hover);
        }

        // Sol/sağ orta kenara gelince (dar tetikleme bölgesi, sürükleme yokken) yüzen komşu belge okları.
        let edge_motion = gtk::EventControllerMotion::new();
        let weak = self.weak();
        edge_motion.connect_motion(move |ctrl, x, y| {
            let Some(inner) = weak.upgrade() else { return };
            let pressed = ctrl
                .current_event_state()
                .intersects(gdk::ModifierType::BUTTON1_MASK | gdk::ModifierType::BUTTON2_MASK | gdk::ModifierType::BUTTON3_MASK);
            if pressed {
                inner.prev_doc_rev.set_reveal_child(false);
                inner.next_doc_rev.set_reveal_child(false);
                return;
            }
            let w = inner.reader_overlay.width() as f64;
            let h = inner.reader_overlay.height() as f64;
            let half_band = (h * 0.28).clamp(72.0, 200.0);
            let in_band = (y - h * 0.5).abs() <= half_band;
            let show_prev = inner.has_prev_doc.get() && in_band && x <= EDGE_NAV_X;
            let show_next = inner.has_next_doc.get() && in_band && x >= (w - EDGE_NAV_X);
            if inner.prev_doc_rev.reveals_child() != show_prev {
                inner.prev_doc_rev.set_reveal_child(show_prev);
            }
            if inner.next_doc_rev.reveals_child() != show_next {
                inner.next_doc_rev.set_reveal_child(show_next);
            }
        });
        let weak = self.weak();
        edge_motion.connect_leave(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.prev_doc_rev.set_reveal_child(false);
                inner.next_doc_rev.set_reveal_child(false);
            }
        });
        i.reader_overlay.add_controller(edge_motion);

        // Arama
        let f = w!(|w: &Window| w.start_search());
        i.search_entry.connect_search_changed(move |_| f());
        let f = w!(|w: &Window| w.search_step(1));
        i.search_entry.connect_activate(move |_| f());
        let f = w!(|w: &Window| w.search_step(1));
        i.search_entry.connect_next_match(move |_| f());
        let f = w!(|w: &Window| w.search_step(-1));
        i.search_entry.connect_previous_match(move |_| f());
        let bar = i.search_bar.clone();
        i.search_entry.connect_stop_search(move |_| bar.set_search_mode(false));
        let keys = gtk::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, state| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && state.contains(gdk::ModifierType::SHIFT_MASK) {
                if let Some(inner) = weak.upgrade() {
                    Window(inner).search_step(-1);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        i.search_entry.add_controller(keys);
        let f = w!(|w: &Window| w.on_search_mode());
        i.search_bar.connect_search_mode_enabled_notify(move |_| f());

        // Tam ekran: başlık çubuğunu gizle, fare üst kenara gelince göster.
        let motion = gtk::EventControllerMotion::new();
        let weak = self.weak();
        motion.connect_motion(move |_, _, y| {
            if let Some(inner) = weak.upgrade() {
                if Window(inner.clone()).win().is_some_and(|w| w.is_fullscreen()) {
                    if y < 6.0 {
                        inner.reader_toolbar.set_reveal_top_bars(true);
                    } else if y > 140.0 && !inner.search_bar.is_search_mode() {
                        inner.reader_toolbar.set_reveal_top_bars(false);
                    }
                }
            }
        });
        i.reader_toolbar.add_controller(motion);

        let drop = gtk::DropTarget::with(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = self.weak();
        drop.connect_drop(move |_, value, _, _| {
            let (Some(inner), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
            let files: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            let Some(first) = files.first() else { return false };
            let w = Window(inner);
            w.open_file(&first.to_string_lossy());
            if let Some(shell) = w.shell() {
                for extra in &files[1..] {
                    shell.open_tab(&extra.to_string_lossy());
                }
            }
            true
        });
        i.split.add_controller(drop);

        let weak = self.weak();
        i.settings.connect_changed(move |key| {
            if matches!(key, "page_theme" | "custom_bg" | "custom_fg" | "preserve_images" | "vibrance" | "page_brightness") {
                if let Some(inner) = weak.upgrade() {
                    Window(inner).apply_theme();
                }
            }
        });
        let weak = self.weak();
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).apply_theme();
            }
        });
        let weak = self.weak();
        i.stack.connect_visible_child_name_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).update_title();
            }
        });
    }

    /// Render iş parçacığından gelen mesajları işler.
    fn listen(&self, rx: async_channel::Receiver<Msg>) {
        let weak = self.weak();
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                Window(inner).dispatch(msg);
            }
        });
    }

    fn dispatch(&self, msg: Msg) {
        let i = &self.0;
        match msg {
            Msg::Tile { key, image } => {
                let (tex, bytes) = image.into_texture();
                if key.thumb {
                    i.sidebar.on_thumb(key, tex, bytes);
                } else {
                    i.view.on_tile(key, tex, bytes);
                }
            }
            // Kopyalanır: bkz. `Image::into_texture`.
            Msg::PageInfo { gen, page, info } => i.view.on_pageinfo(gen, page, info.clone()),
            Msg::Opened { gen, info } if gen == i.gen.get() => self.on_opened(info),
            Msg::NeedsPassword { gen, retry } if gen == i.gen.get() => {
                let path = i.pending_path.borrow().clone().unwrap_or_default();
                let weak = self.weak();
                let p = path.clone();
                self.hide_loading();
                let weak2 = weak.clone();
                let Some(win) = self.win() else { return };
                dialogs::ask_password(
                    win.upcast_ref(),
                    &display_name(&path),
                    retry,
                    move |pw| {
                        if let Some(inner) = weak.upgrade() {
                            Window(inner).open_with_password(&p, Some(pw));
                        }
                    },
                    move || {
                        if let Some(inner) = weak2.upgrade() {
                            Window(inner).abandon_loading();
                        }
                    },
                );
            }
            Msg::OpenFailed { gen, error } if gen == i.gen.get() => {
                self.finish_engine_switch();
                let name = i.pending_path.borrow().as_deref().map(display_name).unwrap_or_default();
                self.abandon_loading();
                self.toast(&format!("“{name}” açılamadı: {error}"));
            }
            Msg::SearchHits { sid, page, rects } if sid == i.search_id.get() => {
                i.view.add_hits(page, rects);
                if !i.search_jumped.get() {
                    i.search_jumped.set(true);
                    i.view.select_hit(i.view.first_hit_from(i.view.current_page()));
                }
                self.update_search_count();
            }
            Msg::SearchDone { sid } if sid == i.search_id.get() => {
                i.searching.set(false);
                self.update_search_count();
                if i.view.hit_count() == 0 {
                    i.search_entry.add_css_class("error");
                }
            }
            Msg::Cover { path, ok, pages, title, .. } => {
                if let Some(lv) = i.library_view.borrow().as_ref() {
                    lv.on_cover(&path, ok, pages, &title);
                }
            }
            Msg::Exported { id, result, .. } => {
                if let Some(done) = i.export_done.borrow_mut().remove(&id) {
                    done(result);
                }
            }
            Msg::ExportPreview { id, tile, images } => {
                let sink = i.export_preview.borrow();
                if let Some((expected, sink)) = sink.as_ref() {
                    if *expected == id {
                        sink.set_preview(tile, images);
                    }
                }
            }
            Msg::Signatures { gen, results } if gen == i.gen.get() => {
                if let Some(esign) = i.info.borrow_mut().as_mut().and_then(|inf| inf.esign.as_mut()) {
                    for (sig, result) in esign.signatures.iter_mut().zip(results) {
                        sig.integrity = result;
                    }
                }
                self.update_esign();
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Eylemler
    // ------------------------------------------------------------------

    /// Pencere eylemi; yalnız seçili sekme için (arka plandaki sekme pencerenin durumunu değiştirmez).
    fn action(&self, name: &str) -> Option<gio::SimpleAction> {
        if !self.is_current() {
            return None;
        }
        self.win()?.lookup_action(name)
    }

    /// Sekme seçilince pencerenin eylemlerini, başlığını ve durumlarını bu sekmeye göre kurar.
    fn sync_window(&self) {
        self.update_actions();
        self.update_title();
        self.on_zoom_changed();
        self.on_fullscreen_changed();
        if let Some(a) = self.action("docx-engine") {
            a.set_state(&self.0.docx_engine.get().as_str().to_variant());
        }
    }

    fn update_actions(&self) {
        let reader = self.0.stack.visible_child_name().as_deref() == Some("reader");
        let has_doc = self.0.info.borrow().is_some() && reader;
        for name in DOC_ACTIONS {
            if let Some(a) = self.action(name) {
                // Belge yüklenirken de kitaplığa dönülebilsin.
                // Kitaplıkta Ctrl+F kitaplık aramasını açar.
                a.set_enabled(has_doc || (*name == "library" && reader) || (matches!(*name, "find" | "sidebar") && !reader));
            }
        }
        self.update_history_actions();
        self.update_doc_nav();
    }

    fn update_doc_nav(&self) {
        let i = &self.0;
        let reader = i.stack.visible_child_name().as_deref() == Some("reader");
        let cur = i.pending_path.borrow().clone().or_else(|| i.path.borrow().clone());
        let list = i.doc_list.borrow();
        let pos = cur.as_deref().and_then(|p| list.iter().position(|x| x == p));
        let prev = pos.and_then(|k| k.checked_sub(1)).and_then(|k| list.get(k));
        let next = pos.and_then(|k| list.get(k + 1));
        let has_prev = reader && prev.is_some();
        let has_next = reader && next.is_some();
        i.has_prev_doc.set(has_prev);
        i.has_next_doc.set(has_next);
        if !has_prev {
            i.prev_doc_rev.set_reveal_child(false);
        }
        if !has_next {
            i.next_doc_rev.set_reveal_child(false);
        }
        i.prev_doc_btn.set_tooltip_text(Some(&match prev {
            Some(p) => format!("Önceki belge: {} (Shift+←)", display_name(p)),
            None => "Önceki belge yok".into(),
        }));
        i.next_doc_btn.set_tooltip_text(Some(&match next {
            Some(p) => format!("Sonraki belge: {} (Shift+→)", display_name(p)),
            None => "Sonraki belge yok".into(),
        }));
        if let Some(a) = self.action("prev-doc") {
            a.set_enabled(has_prev);
        }
        if let Some(a) = self.action("next-doc") {
            a.set_enabled(has_next);
        }
    }

    fn update_history_actions(&self) {
        let has_doc = self.0.info.borrow().is_some();
        if let Some(a) = self.action("back") {
            a.set_enabled(self.shown_library().is_some() || (has_doc && self.0.view.can_go_back()));
        }
        if let Some(a) = self.action("forward") {
            a.set_enabled(has_doc && self.0.view.can_go_forward());
        }
    }

    // ------------------------------------------------------------------
    // Dosya açma
    // ------------------------------------------------------------------

    pub fn file_filters() -> Vec<gtk::FileFilter> {
        let mut store = Vec::new();
        let docs = gtk::FileFilter::new();
        docs.set_name(Some("Belgeler"));
        for s in crate::library::SUPPORTED {
            docs.add_suffix(s);
        }
        store.push(docs);
        for (name, suffixes) in [
            ("PDF", &["pdf"][..]),
            ("EPUB", &["epub"][..]),
            ("Markdown", &["md", "markdown"][..]),
            ("Word (DOCX)", &["docx"][..]),
            ("PowerPoint (PPTX)", &["pptx"][..]),
        ] {
            let f = gtk::FileFilter::new();
            f.set_name(Some(name));
            for s in suffixes {
                f.add_suffix(s);
            }
            store.push(f);
        }
        store
    }

    fn choose_file(&self) {
        let dialog = gtk::FileDialog::builder().title("Belge Aç").modal(true).filters(&Self::file_filters()).build();
        if let Some(p) = self.0.path.borrow().as_deref() {
            if let Some(dir) = Path::new(p).parent() {
                dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
            }
        }
        let weak = self.weak();
        dialog.open(self.win().as_ref(), gio::Cancellable::NONE, move |res| {
            if let (Some(inner), Ok(file)) = (weak.upgrade(), res) {
                if let Some(p) = file.path() {
                    Window(inner).open_file(&p.to_string_lossy());
                }
            }
        });
    }

    pub fn open_file(&self, path: &str) {
        self.open_with_list(path, None);
    }

    /// Belgeyi açar ve komşu geçiş listesini (verilmişse onu, yoksa klasörün güncel sırasını) kurar.
    pub fn open_with_list(&self, path: &str, nav_list: Option<Vec<String>>) {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        if !real.is_file() {
            self.toast(&format!("“{}” bulunamadı", display_name(path)));
            return;
        }
        let real = self.0.library.resolve(&real.to_string_lossy());
        let list = match nav_list {
            Some(v) if v.iter().any(|p| p == &real) => v,
            _ => self.build_doc_list(&real),
        };
        *self.0.doc_list.borrow_mut() = list;
        self.open_resolved(real, None);
    }

    /// Dışarıdan açılan belge için komşu listesi: kitaplıktaysa aynı klasörün güncel kitaplık
    /// sırası; dışarıdaysa aynı disk klasöründeki desteklenen dosyalar.
    fn build_doc_list(&self, path: &str) -> Vec<String> {
        let i = &self.0;
        let sort = i.settings.str("library_sort");
        if i.library.in_root(path) {
            let folder = i.library.doc_folder(path);
            let mut docs = i.library.docs_in(folder.as_deref());
            if !docs.iter().any(|p| p == path) {
                docs.push(path.to_string());
            }
            i.library.sort_docs(&mut docs, &sort);
            return docs;
        }
        let Some(dir) = Path::new(path).parent() else { return vec![path.to_string()] };
        let Ok(entries) = std::fs::read_dir(dir) else { return vec![path.to_string()] };
        let mut docs: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (e.file_type().is_ok_and(|t| t.is_file()) && crate::library::is_supported(&p))
                    .then(|| std::fs::canonicalize(&p).unwrap_or(p).to_string_lossy().into_owned())
            })
            .collect();
        if !docs.iter().any(|p| p == path) {
            docs.push(path.to_string());
        }
        if matches!(sort.as_str(), "added" | "recent") {
            let mt = |p: &str| {
                std::fs::metadata(p)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0)
            };
            docs.sort_by(|a, b| {
                mt(b)
                    .partial_cmp(&mt(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| display_name(a).to_lowercase().cmp(&display_name(b).to_lowercase()))
            });
        } else {
            docs.sort_by_key(|p| display_name(p).to_lowercase());
        }
        docs
    }

    /// Sabitlenmiş listede bir önceki (`-1`) ya da sonraki (`+1`) belgeye geçer.
    pub fn step_doc(&self, delta: isize) {
        let cur = self.0.pending_path.borrow().clone().or_else(|| self.0.path.borrow().clone());
        let target = {
            let list = self.0.doc_list.borrow();
            cur.as_deref()
                .and_then(|p| list.iter().position(|x| x == p))
                .and_then(|pos| pos.checked_add_signed(delta))
                .and_then(|idx| list.get(idx).cloned())
        };
        if let Some(next) = target {
            self.open_resolved(next, None);
        }
    }

    fn open_with_password(&self, path: &str, password: Option<String>) {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        if !real.is_file() {
            self.toast(&format!("“{}” bulunamadı", display_name(path)));
            return;
        }
        // Kitaplıktaki bir belgenin dışarıdaki aslı açılırsa kitaplıktaki kopyası açılır.
        let real = self.0.library.resolve(&real.to_string_lossy());
        self.open_resolved(real, password);
    }

    fn open_resolved(&self, real: String, password: Option<String>) {
        if !Path::new(&real).is_file() {
            self.toast(&format!("“{}” bulunamadı", display_name(&real)));
            return;
        }
        if self.0.path.borrow().as_deref() != Some(real.as_str()) {
            self.save_state();
        }
        *self.0.pending_path.borrow_mut() = Some(real.clone());
        self.0.opening_reload.set(false);
        self.0.docx_engine.set(DocxEngine::parse(&self.0.settings.str("docx_engine")));
        if self.0.info.borrow().is_none() {
            self.show_loading(&real);
        } else {
            self.update_doc_nav();
        }
        self.send_open(real, password);
    }

    fn send_open(&self, path: String, password: Option<String>) {
        *self.0.password.borrow_mut() = password.clone();
        let engine = self.0.docx_engine.get();
        self.0.gen.set(self.0.renderer.open(self.0.gen.get() + 1, PathBuf::from(path), password, engine));
    }

    /// Belge hazırlanırken kitaplık yerine hemen (geçiş efekti olmadan) okuyucuyu gösterir;
    /// dosyaya tıklayınca arada kitaplık görünmez.
    fn show_loading(&self, path: &str) {
        let i = &self.0;
        i.progress.set_visible(false);
        i.stack.set_visible_child_full("reader", gtk::StackTransitionType::None);
        let name = display_name(path);
        i.title.set_title(&name);
        i.title.set_subtitle("");
        self.set_tab_title(&name, Some(path));
        i.osd.set_reveal_child(false);
        i.engine_switch.set_visible(false);
        i.esign_badge.update(None);
        self.update_actions();
        if let Some(id) = i.loading_source.borrow_mut().take() {
            id.remove();
        }
        // Hızlı açılışlarda (çoğu belge) simge hiç görünmesin.
        let weak = self.weak();
        let id = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(inner) = weak.upgrade() {
                *inner.loading_source.borrow_mut() = None;
                inner.loading.set_visible(true);
                inner.loading.start();
            }
        });
        *i.loading_source.borrow_mut() = Some(id);
    }

    fn hide_loading(&self) {
        let i = &self.0;
        if let Some(id) = i.loading_source.borrow_mut().take() {
            id.remove();
        }
        i.loading.stop();
        i.loading.set_visible(false);
    }

    /// Açılış başarısız ya da iptal: gösterilen belge yoksa kitaplığa dön.
    fn abandon_loading(&self) {
        self.hide_loading();
        *self.0.pending_path.borrow_mut() = None;
        if self.0.info.borrow().is_none() && self.0.stack.visible_child_name().as_deref() == Some("reader") {
            self.show_library();
        } else {
            self.update_doc_nav();
        }
    }

    pub fn reload(&self) {
        let path = self.0.path.borrow().clone();
        if let Some(p) = path {
            self.0.opening_reload.set(true);
            *self.0.pending_path.borrow_mut() = Some(p.clone());
            let pw = self.0.password.borrow().clone();
            self.send_open(p, pw);
        }
    }

    fn show_library(&self) {
        self.hide_loading();
        self.save_state();
        if self.0.stack.visible_child_name().as_deref() == Some("reader") {
            // Belge kapanınca sayfalar silinir; boş tema zemini görünmeden kitaplığa geçilir.
            self.0.stack.keep_frame();
        }
        self.close_document();
        let existed = self.0.library_view.borrow().is_some();
        let lv = self.ensure_library();
        self.0.stack.set_visible_child_name("library");
        if existed {
            lv.refresh();
        }
        self.update_actions();
    }

    fn close_document(&self) {
        let i = &self.0;
        if let Some(m) = i.monitor.borrow_mut().take() {
            m.cancel();
        }
        i.search_bar.set_search_mode(false);
        *i.path.borrow_mut() = None;
        *i.pending_path.borrow_mut() = None;
        i.doc_list.borrow_mut().clear();
        *i.info.borrow_mut() = None;
        *i.export_preview.borrow_mut() = None;
        i.progress.set_visible(false);
        i.esign_badge.update(None);
        i.view.close_document();
        i.sidebar.clear();
        i.gen.set(i.gen.get() + 1);
        i.renderer.send(Cmd::Close);
        if let Some(win) = self.win().filter(|w| w.is_fullscreen() && self.is_current()) {
            win.unfullscreen();
        }
    }

    fn on_opened(&self, info: DocInfo) {
        let i = &self.0;
        self.hide_loading();
        let keep = i.opening_reload.get() && i.path.borrow().as_deref() == Some(info.path.as_str());
        i.opening_reload.set(false);
        *i.pending_path.borrow_mut() = None;
        *i.path.borrow_mut() = Some(info.path.clone());
        let gen = i.gen.get();
        let restore = if keep { None } else { i.settings.file_state(&info.path) };
        i.view.set_document(gen, &info.sizes, info.layout, restore, keep);
        let paged = info.layout == Layout::Paged;
        i.sidebar.set_document(gen, &info.sizes, &info.toc, paged, keep);
        i.page_nav.set_visible(paged);
        for w in &info.warnings {
            eprintln!("readair: {w}");
        }
        if !info.warnings.is_empty() {
            self.toast(&format!("{} formül dizilemedi; ham hâliyle gösteriliyor", info.warnings.len()));
        }
        let switched = self.finish_engine_switch();
        if let Some(e) = info.engine {
            i.docx_engine.set(e);
            if let Some(a) = self.action("docx-engine") {
                a.set_state(&e.as_str().to_variant());
            }
        }
        i.engine_switch.set_visible(info.engine.is_some() && crate::office::available());
        if let Some(note) = &info.engine_note {
            eprintln!("readair: OnlyOffice: {note}");
            self.toast(&format!("OnlyOffice kullanılamadı ({note}); ReadAir motoruyla açıldı"));
        } else if switched {
            if let Some(e) = info.engine {
                self.toast(&format!("{} motoruyla gösteriliyor", e.label()));
            }
        } else if keep {
            self.toast("Belge yeniden yüklendi");
        }
        if keep {
            *i.info.borrow_mut() = Some(info);
            if i.search_bar.is_search_mode() {
                self.start_search();
            }
        } else {
            i.settings.add_recent(&info.path);
            let title = info.meta("title").unwrap_or("").to_string();
            i.library.opened(&info.path, info.page_count(), &title);
            *i.info.borrow_mut() = Some(info);
            i.search_bar.set_search_mode(false);
            self.watch_file();
        }
        i.stack.set_visible_child_name("reader");
        self.release_library();
        self.update_title();
        self.update_esign();
        self.update_page_label();
        self.on_zoom_changed();
        self.update_actions();
        self.show_osd();
        let weak = self.weak();
        glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                inner.sidebar.set_current(inner.view.current_page());
            }
        });
        if !keep {
            i.view.grab_focus();
        }
        self.update_progress();
        // Sayfanın yeri hemen belli olsun: karolar pencerenin ilk karesi çizilirken hazırlanır.
        gtk::settle();
        i.view.flush_requests();
    }

    /// Motor geçişi göstergesini kapatır; geçiş sürüyorduysa true döner.
    fn finish_engine_switch(&self) -> bool {
        let i = &self.0;
        i.engine_spinner.stop();
        i.engine_spinner.set_visible(false);
        i.switching_engine.replace(false)
    }

    fn on_path_moved(&self, old: &str, new: &str) {
        let i = &self.0;
        for entry in i.doc_list.borrow_mut().iter_mut() {
            if entry == old {
                *entry = new.to_string();
            }
        }
        if i.pending_path.borrow().as_deref() == Some(old) {
            *i.pending_path.borrow_mut() = Some(new.to_string());
        }
        if i.path.borrow().as_deref() != Some(old) {
            self.update_doc_nav();
            return;
        }
        *i.path.borrow_mut() = Some(new.to_string());
        if let Some(info) = i.info.borrow_mut().as_mut() {
            info.path = new.to_string();
        }
        self.watch_file();
        self.update_title();
        self.update_doc_nav();
    }

    fn watch_file(&self) {
        let Some(path) = self.0.path.borrow().clone() else { return };
        if let Some(m) = self.0.monitor.borrow_mut().take() {
            m.cancel();
        }
        let Ok(monitor) = gio::File::for_path(&path).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        else {
            return;
        };
        let weak = self.weak();
        monitor.connect_changed(move |_, _, _, event| {
            use gio::FileMonitorEvent as E;
            if !matches!(event, E::ChangesDoneHint | E::Created | E::Renamed | E::MovedIn) {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            if let Some(id) = inner.reload_source.borrow_mut().take() {
                id.remove();
            }
            let weak2 = Rc::downgrade(&inner);
            let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
                if let Some(inner) = weak2.upgrade() {
                    *inner.reload_source.borrow_mut() = None;
                    let exists = inner.path.borrow().as_deref().map(|p| Path::new(p).exists()).unwrap_or(false);
                    if exists {
                        Window(inner).reload();
                    }
                }
            });
            *inner.reload_source.borrow_mut() = Some(id);
        });
        *self.0.monitor.borrow_mut() = Some(monitor);
    }

    // ------------------------------------------------------------------
    // Durum
    // ------------------------------------------------------------------

    fn save_state(&self) {
        let path = self.0.path.borrow().clone();
        if let (Some(p), Some(mut state)) = (path, self.0.view.state_map()) {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            state.insert("time".into(), now.into());
            self.0.settings.set_file_state(&p, state);
        }
    }

    fn save_state_later(&self) {
        if let Some(id) = self.0.state_source.borrow_mut().take() {
            id.remove();
        }
        let weak = self.weak();
        let id = glib::timeout_add_local_once(Duration::from_millis(1200), move || {
            if let Some(inner) = weak.upgrade() {
                *inner.state_source.borrow_mut() = None;
                Window(inner).save_state();
            }
        });
        *self.0.state_source.borrow_mut() = Some(id);
    }

    /// Sekme kapanıyor: konumu kaydet, önbellekleri bırak, render iş parçacığını bitir.
    fn on_close(&self) {
        let i = &self.0;
        self.save_state();
        i.settings.save_now();
        i.library.save_now();
        i.view.close_document();
        i.sidebar.clear();
        self.release_library();
        i.renderer.send(Cmd::Quit);
    }

    fn update_esign(&self) {
        let info = self.0.info.borrow();
        self.0.esign_badge.update(info.as_ref().and_then(|inf| inf.esign.as_ref()));
    }

    fn update_title(&self) {
        let i = &self.0;
        let reader = i.stack.visible_child_name().as_deref() == Some("reader");
        match (reader, i.path.borrow().as_deref()) {
            (true, Some(p)) => {
                let name = display_name(p);
                let meta = i.info.borrow().as_ref().and_then(|inf| inf.meta("title").map(str::to_string)).unwrap_or_default();
                i.title.set_title(&name);
                i.title.set_subtitle(if !meta.is_empty() && meta != name { &meta } else { "" });
                self.set_tab_title(&name, Some(p));
            }
            _ => self.set_tab_title("Kitaplık", None),
        }
    }

    fn set_tab_title(&self, name: &str, path: Option<&str>) {
        if let Some(page) = self.page() {
            page.set_title(name);
            page.set_tooltip(&path.map(|p| glib::markup_escape_text(p).to_string()).unwrap_or_default());
        }
        if self.is_current() {
            if let Some(win) = self.win() {
                win.set_title(Some(&format!("{name} — {APP_NAME}")));
            }
        }
    }

    // ------------------------------------------------------------------
    // Tema
    // ------------------------------------------------------------------

    fn apply_theme(&self) {
        let i = &self.0;
        let s = &i.settings;
        let theme = themes::find(&s.str("page_theme"), &s.str("custom_bg"), &s.str("custom_fg"));
        let dark_ui = adw::StyleManager::default().is_dark();
        // Karolar özgün renkleriyle durur, tema çizerken uygulanır; tema değişince sayfa yeniden
        // işlenmez, yalnız ekran tazelenir.
        let (tint, keep) = if theme.id == themes::ORIGINAL {
            (None, false)
        } else {
            let (a, off) = themes::color_matrix(&theme.bg, &theme.fg, s.f64("vibrance") as f32);
            (Some(themes::ThemeTransform::from_matrix(&a, off).tint()), s.bool("preserve_images"))
        };
        if i.keep_images.replace(keep) != keep {
            i.renderer.send(Cmd::KeepImages(keep));
        }
        let page_bg_rgb = if theme.id == themes::ORIGINAL { [1.0; 3] } else { themes::hex_to_rgb(&theme.bg) };
        let page_bg = rgba(page_bg_rgb, 1.0);
        let (base, shadow) = if theme.id != themes::ORIGINAL && themes::is_dark(&theme.bg) {
            // Koyu sayfa teması: zemin sayfanın biraz daha koyusu.
            (themes::mix(page_bg_rgb, [0.0; 3], 0.38), rgba([0.0; 3], 0.6))
        } else if dark_ui {
            (themes::mix([0.08, 0.082, 0.09], page_bg_rgb, 0.06), rgba([0.0; 3], 0.55))
        } else {
            (themes::mix([0.85, 0.87, 0.91], page_bg_rgb, 0.18), rgba([0.0; 3], 0.22))
        };
        i.view.set_theme(tint, keep, page_bg);
        i.view.set_colors(rgba(base, 1.0), shadow);
        i.view.set_brightness(s.f64("page_brightness") as f32);
        i.sidebar.set_theme(tint, page_bg, shadow);
    }

    // ------------------------------------------------------------------
    // Sayfa ve yakınlaştırma göstergeleri
    // ------------------------------------------------------------------

    fn on_page_changed(&self) {
        self.update_page_label();
        self.0.sidebar.set_current(self.0.view.current_page());
        self.save_state_later();
    }

    fn update_page_label(&self) {
        let i = &self.0;
        let n = i.view.n_pages();
        if !i.page_entry.has_focus() {
            i.page_entry.set_text(&if n > 0 { (i.view.current_page() + 1).to_string() } else { String::new() });
        }
        i.page_total.set_label(&if n > 0 { format!("/ {n}") } else { String::new() });
        i.page_entry.set_width_chars((n.to_string().len() as i32).max(2));
    }

    fn focus_page_entry(&self) {
        self.show_osd();
        self.0.page_entry.grab_focus();
        self.0.page_entry.select_region(0, -1);
    }

    fn on_zoom_changed(&self) {
        let i = &self.0;
        i.zoom_button.set_label(&format!("%{}", i.view.zoom_percent().round()));
        if let Some(a) = self.action("zoom-mode") {
            a.set_state(&i.view.zoom_mode().as_str().to_variant());
        }
        self.save_state_later();
    }

    fn show_osd(&self) {
        let i = &self.0;
        i.osd.set_reveal_child(true);
        if let Some(id) = i.osd_source.borrow_mut().take() {
            id.remove();
        }
        self.schedule_osd_hide();
    }

    fn schedule_osd_hide(&self) {
        let weak = self.weak();
        let id = glib::timeout_add_local_once(OSD_HIDE, move || {
            let Some(inner) = weak.upgrade() else { return };
            *inner.osd_source.borrow_mut() = None;
            let popover_open = inner.zoom_button.popover().map(|p| p.is_visible()).unwrap_or(false);
            if inner.osd_hover.get() || inner.page_entry.has_focus() || popover_open {
                Window(inner).schedule_osd_hide();
            } else {
                inner.osd.set_reveal_child(false);
            }
        });
        *self.0.osd_source.borrow_mut() = Some(id);
    }

    fn update_progress(&self) {
        let i = &self.0;
        match i.view.progress().filter(|_| i.info.borrow().is_some()) {
            Some(p) => {
                i.progress.set_fraction(p);
                i.progress.set_visible(true);
            }
            None => i.progress.set_visible(false),
        }
    }

    fn on_fullscreen_changed(&self) {
        let fs = self.win().is_some_and(|w| w.is_fullscreen());
        if let Some(a) = self.action("fullscreen") {
            a.set_state(&fs.to_variant());
        }
        self.0.reader_toolbar.set_reveal_top_bars(!fs);
    }

    // ------------------------------------------------------------------
    // Arama
    // ------------------------------------------------------------------

    fn start_find(&self) {
        if self.0.stack.visible_child_name().as_deref() != Some("reader") {
            if let Some(lv) = self.0.library_view.borrow().as_ref() {
                lv.start_search();
            }
            return;
        }
        self.0.search_bar.set_search_mode(true);
        self.0.search_entry.grab_focus();
        self.0.search_entry.select_region(0, -1);
    }

    fn on_search_mode(&self) {
        let i = &self.0;
        if !i.search_bar.is_search_mode() {
            i.search_id.set(i.search_id.get() + 1);
            i.renderer.send(Cmd::SearchCancel);
            i.view.clear_search();
            i.search_count.set_label("");
            i.view.grab_focus();
        } else if self.win().is_some_and(|w| w.is_fullscreen()) {
            i.reader_toolbar.set_reveal_top_bars(true);
        }
    }

    fn start_search(&self) {
        let i = &self.0;
        i.search_id.set(i.search_id.get() + 1);
        i.renderer.send(Cmd::SearchCancel);
        i.view.clear_search();
        i.search_entry.remove_css_class("error");
        let text = i.search_entry.text().trim().to_string();
        if text.is_empty() || i.info.borrow().is_none() {
            i.search_count.set_label("");
            i.searching.set(false);
            return;
        }
        i.searching.set(true);
        i.search_jumped.set(false);
        i.search_count.set_label("Aranıyor…");
        i.renderer.send(Cmd::Search { sid: i.search_id.get(), text, start: i.view.current_page() });
    }

    fn update_search_count(&self) {
        let i = &self.0;
        let total = i.view.hit_count();
        if total == 0 {
            i.search_count.set_label(if i.searching.get() { "Aranıyor…" } else { "Bulunamadı" });
            return;
        }
        let cur = i.view.current_hit().map(|c| c + 1).unwrap_or(0);
        i.search_count.set_label(&format!("{cur} / {total}{}", if i.searching.get() { "+" } else { "" }));
    }

    fn search_step(&self, dir: isize) {
        let v = &self.0.view;
        if v.hit_count() == 0 {
            return;
        }
        let cur = v.current_hit().map(|c| c as isize).unwrap_or(-1);
        v.select_hit(cur + dir);
        self.update_search_count();
    }

    // ------------------------------------------------------------------
    // Diğer
    // ------------------------------------------------------------------

    /// Ekranda kitaplık varsa o.
    fn shown_library(&self) -> Option<LibraryView> {
        let shown = self.0.stack.visible_child_name().as_deref() == Some("library");
        self.0.library_view.borrow().as_ref().filter(|_| shown).cloned()
    }

    fn active_split(&self) -> adw::OverlaySplitView {
        self.shown_library().map_or_else(|| self.0.split.clone(), |lv| lv.widget().clone())
    }

    fn on_window_key(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let i = &self.0;
        if key == gdk::Key::Escape {
            let split = self.active_split();
            if split.is_collapsed() && split.shows_sidebar() {
                split.set_show_sidebar(false);
                return glib::Propagation::Stop;
            }
        }
        if let Some(win) = self.win().filter(|w| w.is_fullscreen() && key == gdk::Key::Escape) {
            win.unfullscreen();
            return glib::Propagation::Stop;
        }
        let reader = i.stack.visible_child_name().as_deref() == Some("reader")
            && (i.info.borrow().is_some() || i.pending_path.borrow().is_some());
        if !reader {
            return glib::Propagation::Proceed;
        }
        let has_doc = i.info.borrow().is_some();
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        if key == gdk::Key::Home && alt {
            self.show_library();
        } else if shift && !ctrl && !alt && matches!(key, gdk::Key::Left | gdk::Key::KP_Left) {
            self.step_doc(-1);
        } else if shift && !ctrl && !alt && matches!(key, gdk::Key::Right | gdk::Key::KP_Right) {
            self.step_doc(1);
        } else if has_doc && ctrl && matches!(key, gdk::Key::c | gdk::Key::C | gdk::Key::Insert) {
            self.copy();
        } else if has_doc && ctrl && matches!(key, gdk::Key::a | gdk::Key::A) {
            i.view.select_all_page();
        } else if has_doc && ctrl && key == gdk::Key::Left {
            i.view.rotate(-90);
        } else if has_doc && ctrl && key == gdk::Key::Right {
            i.view.rotate(90);
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    }

    /// Görüntüleyicide sağ tık: Kopyala ve Belgede Ara yalnız seçim varken etkin.
    pub fn view_menu(&self, x: f64, y: f64) -> String {
        let has_sel = self.0.view.has_selection();
        for name in ["copy", "find-selection"] {
            if let Some(a) = self.action(name) {
                a.set_enabled(has_sel);
            }
        }
        let menu = gio::Menu::new();
        let copy = gio::MenuItem::new(Some("Kopyala"), Some("win.copy"));
        copy.set_attribute_value("accel", Some(&"<Control>c".to_variant()));
        menu.append_item(&copy);
        menu.append(Some("Belgede Ara"), Some("win.find-selection"));

        let pop = gtk::PopoverMenu::from_model(Some(&menu));
        pop.set_parent(&self.0.view);
        pop.set_has_arrow(false);
        pop.set_halign(gtk::Align::Start);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        no_scroll(pop.upcast_ref());
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
        let state = if has_sel { "seçim var" } else { "seçim yok" };
        format!("{state}: Kopyala, Belgede Ara")
    }

    /// Seçili metni arama çubuğuna koyup belgede arar.
    fn find_selection(&self) {
        let text = self.0.view.selected_text().split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(100).collect();
        self.0.search_entry.set_text(&text);
        self.start_find();
    }

    fn copy(&self) {
        let text = self.0.view.selected_text();
        if !text.is_empty() {
            self.0.view.clipboard().set_text(&text);
            self.toast("Metin kopyalandı");
        }
    }

    fn open_uri(&self, uri: &str) {
        let mut uri = uri.to_string();
        if !uri.contains("://") && !uri.starts_with("mailto:") {
            if uri.starts_with("www.") {
                uri = format!("https://{uri}");
            } else if let Some(p) = self.0.path.borrow().as_deref() {
                let base = Path::new(p).parent().unwrap_or(Path::new("/"));
                uri = gio::File::for_path(base.join(&uri)).uri().to_string();
            }
        }
        gtk::dialog::open_uri(&uri);
    }

    fn show_properties(&self) {
        let info = self.0.info.borrow().clone();
        if let Some(info) = info {
            let page = self.0.view.page_size(self.0.view.current_page()).unwrap_or((0.0, 0.0));
            if let Some(win) = self.win() {
                dialogs::show_properties(win.upcast_ref(), &info, page);
            }
        }
    }

    pub fn show_export_dialog(&self) {
        let page_count = self.0.info.borrow().as_ref().map(|i| i.page_count()).unwrap_or(0);
        if page_count == 0 {
            return;
        }
        let Some(win) = self.win() else { return };
        if win.visible_dialog().is_some() {
            return;
        }
        let weak = self.weak();
        let sink = export_dialog::present(win.upcast_ref(), &self.0.settings, page_count, move |theme| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).save_exported_pdf(theme);
            }
        });
        let id = self.0.export_seq.get() + 1;
        self.0.export_seq.set(id);
        *self.0.export_preview.borrow_mut() = Some((id, sink));
        self.0.renderer.send(Cmd::ExportPreview {
            id,
            page: self.0.view.current_page(),
            max_w: 372,
            max_h: 528,
        });
    }

    fn save_exported_pdf(&self, theme: ExportTheme) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("PDF Belgeleri"));
        filter.add_suffix("pdf");

        let doc_path = self.0.path.borrow().clone();
        let initial_name = export::suggested_filename(doc_path.as_deref(), &theme);
        let dialog = gtk::FileDialog::builder()
            .title("PDF Olarak Kaydet")
            .modal(true)
            .filters(&[filter])
            .initial_name(&initial_name)
            .build();
        if let Some(dir) = doc_path.as_deref().and_then(|p| Path::new(p).parent()) {
            dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
        }
        let weak = self.weak();
        dialog.save(self.win().as_ref(), gio::Cancellable::NONE, move |res| {
            let (Some(inner), Ok(file)) = (weak.upgrade(), res) else { return };
            let Some(mut path) = file.path() else { return };
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            let w = Window(inner);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("PDF").to_string();
            w.toast("PDF dışa aktarılıyor…");
            let weak2 = w.weak();
            w.export_pdf(
                path,
                None,
                Some(theme),
                Box::new(move |result| {
                    if let Some(inner) = weak2.upgrade() {
                        let w = Window(inner);
                        match result {
                            Ok(()) => w.toast(&format!("“{name}” kaydedildi")),
                            Err(e) => w.toast(&format!("PDF dışa aktarılamadı: {e}")),
                        }
                    }
                }),
            );
        });
    }

    pub fn export_pdf(
        &self,
        out: PathBuf,
        pages: Option<Vec<usize>>,
        theme: Option<ExportTheme>,
        done: Box<dyn FnOnce(Result<(), String>)>,
    ) {
        let id = self.0.export_seq.get() + 1;
        self.0.export_seq.set(id);
        self.0.export_done.borrow_mut().insert(id, done);
        self.0.renderer.send(Cmd::Export { id, out, pages, theme });
    }

    pub fn toast(&self, text: &str) {
        self.0.toasts.add_toast(adw::Toast::builder().title(text).timeout(3).build());
    }

    pub fn request_covers(&self, jobs: Vec<(PathBuf, PathBuf, f32)>) {
        let engine = DocxEngine::parse(&self.0.settings.str("docx_engine"));
        self.0.renderer.send(Cmd::Covers { jobs, engine });
    }

    pub fn path_for_tests(&self) -> String {
        self.0.path.borrow().clone().unwrap_or_default()
    }

    pub fn doc_nav_for_tests(&self) -> String {
        let i = &self.0;
        let list = i.doc_list.borrow();
        let cur = i.path.borrow().clone().unwrap_or_default();
        let pos = list.iter().position(|p| p == &cur).map(|k| format!("{}/{}", k + 1, list.len())).unwrap_or_else(|| "-".into());
        let prev = self.action("prev-doc").map(|a| a.is_enabled()).unwrap_or(false);
        let next = self.action("next-doc").map(|a| a.is_enabled()).unwrap_or(false);
        format!(
            "konum={pos} kenar=({},{}) önce={prev} sonra={next}",
            i.prev_doc_rev.reveals_child(),
            i.next_doc_rev.reveals_child()
        )
    }

    pub fn reveal_edge_nav_for_tests(&self, left: bool, right: bool) {
        let i = &self.0;
        i.prev_doc_rev.set_reveal_child(left && i.has_prev_doc.get());
        i.next_doc_rev.set_reveal_child(right && i.has_next_doc.get());
    }

    pub fn engine_for_tests(&self) -> Option<&'static str> {
        self.0.info.borrow().as_ref().and_then(|i| i.engine).map(|e| e.as_str())
    }

    pub fn open_password_for_tests(&self, path: &str, pw: &str) {
        self.open_with_password(path, Some(pw.to_string()));
    }

    /// "rozet=E-imzalı | 1 imza | Ad, tarih, veren, bütünlük" ya da "pdf değil".
    pub fn c2pa_for_tests(&self) -> String {
        let info = self.0.info.borrow();
        match info.as_ref().and_then(|inf| inf.c2pa.as_ref()) {
            Some(c) => format!(
                "oluşturan={:?} kaynak={:?} model={:?} tarih={:?} imzalayan={:?}",
                c.generator,
                c.source,
                c.agent,
                c.when.map(|t| t.text()),
                c.signer
            ),
            None => "yok".into(),
        }
    }

    pub fn esign_for_tests(&self) -> String {
        let info = self.0.info.borrow();
        let Some(e) = info.as_ref().and_then(|inf| inf.esign.as_ref()) else { return "pdf değil".into() };
        let mut out = format!(
            "rozet={} | imza {} | boş alan {}",
            self.0.esign_badge.label_for_tests().unwrap_or_else(|| "gizli".into()),
            e.signatures.len(),
            e.empty_fields
        );
        for s in &e.signatures {
            out.push_str(&format!(
                " | {} · {} · {} · {:?}",
                s.who(),
                s.time.map(|t| t.text()).unwrap_or_default(),
                s.issuer.as_deref().unwrap_or("-"),
                s.integrity
            ));
        }
        out
    }

    /// Test: sekmenin bulunduğu pencere.
    pub fn win_for_tests(&self) -> adw::ApplicationWindow {
        self.win().expect("sekme bir pencerede değil")
    }

    pub fn esign_popover_for_tests(&self) -> gtk::Popover {
        self.0.esign_badge.popover_for_tests()
    }

    pub fn theme_popover_for_tests(&self) -> Option<gtk::Popover> {
        self.0.theme_btn.popover()
    }

    /// (görünüyor mu, alt çubuğun yüzey koordinatlarında merkezi)
    pub fn osd_for_tests(&self) -> (bool, Option<(f64, f64)>) {
        let i = &self.0;
        let Some(win) = self.win() else { return (false, None) };
        let (ox, oy) = win.surface_transform();
        let center = i.osd.child().and_then(|c| c.compute_bounds(&win)).map(|b| {
            (ox + (b.x() + b.width() / 2.0) as f64, oy + (b.y() + b.height() / 2.0) as f64)
        });
        (i.osd.reveals_child(), center)
    }

    pub fn toc_len_for_tests(&self) -> usize {
        self.0.info.borrow().as_ref().map(|i| i.toc.len()).unwrap_or(0)
    }

    pub fn library_for_tests(&self) -> Option<LibraryView> {
        Some(self.ensure_library())
    }

    pub fn settings_for_tests(&self) -> Settings {
        self.0.settings.clone()
    }

    pub fn search_for_tests(&self, text: &str) {
        self.0.search_bar.set_search_mode(!text.is_empty());
        self.0.search_entry.set_text(text);
        self.start_search();
    }
}

impl WindowInner {
    pub fn view_for_tests(&self) -> PdfView {
        self.view.clone()
    }

    pub fn stack_for_tests(&self) -> gtk::Stack {
        self.stack.clone()
    }
}

/// Kitaplık ve yazdırma modüllerine pencereyi zayıf referansla sunar.
struct LibHost(Weak<WindowInner>);

impl LibHost {
    fn w(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

impl crate::library::Host for LibHost {
    fn toast(&self, text: &str) {
        if let Some(w) = self.w() {
            w.toast(text);
        }
    }

    fn toast_undo(&self, text: &str, undo: Box<dyn Fn()>) {
        if let Some(w) = self.w() {
            let toast = adw::Toast::builder().title(text).button_label("Geri Al").timeout(5).build();
            toast.connect_button_clicked(move |_| undo());
            w.0.toasts.add_toast(toast);
        }
    }

    fn open_file(&self, path: &str, nav_list: Option<Vec<String>>) {
        if let Some(w) = self.w() {
            w.open_with_list(path, nav_list);
        }
    }

    fn request_covers(&self, jobs: Vec<(PathBuf, PathBuf, f32)>) {
        if let Some(w) = self.w() {
            w.request_covers(jobs);
        }
    }

    fn window(&self) -> gtk::Window {
        self.w().and_then(|w| w.win()).map(|w| w.upcast()).expect("pencere")
    }

    fn file_filters(&self) -> Vec<gtk::FileFilter> {
        Window::file_filters()
    }
}

impl printing::PrintHost for LibHost {
    fn window(&self) -> gtk::Window {
        crate::library::Host::window(self)
    }

    fn current_page(&self) -> usize {
        self.w().map(|w| w.0.view.current_page()).unwrap_or(0)
    }

    fn page_count(&self) -> usize {
        self.w().map(|w| w.0.view.n_pages()).unwrap_or(0)
    }

    fn doc_path(&self) -> Option<String> {
        self.w().and_then(|w| w.0.path.borrow().clone())
    }

    fn direct_printable(&self) -> bool {
        self.w()
            .and_then(|w| {
                w.0.info.borrow().as_ref().map(|i| {
                    i.path.to_ascii_lowercase().ends_with(".pdf") && !i.encrypted
                })
            })
            .unwrap_or(false)
    }

    fn export(&self, out: PathBuf, pages: Option<Vec<usize>>, done: Box<dyn FnOnce(Result<(), String>)>) {
        if let Some(w) = self.w() {
            w.export_pdf(out, pages, None, done);
        }
    }

    fn toast(&self, text: &str) {
        crate::library::Host::toast(self, text);
    }
}

// ----------------------------------------------------------------------
// Pencere: sekmeleri taşır
// ----------------------------------------------------------------------

/// Okuyucunun ve kitaplığın başlığının altındaki sekme çubuğu; tek sekmede gizlenir.
fn new_tab_bar() -> adw::TabBar {
    adw::TabBar::builder().autohide(true).build()
}

pub struct ShellInner {
    pub win: adw::ApplicationWindow,
    tabs: adw::TabView,
    settings: Settings,
    library: LibraryStore,
    /// Sağ tık menüsünün açıldığı sekme.
    menu_page: RefCell<Option<adw::TabPage>>,
    /// Son seçili sekme: başka sekmeye geçilince belleği boşaltılır.
    active_unit: RefCell<Option<Weak<WindowInner>>>,
    /// Pencere kapanıyor: boşalan sekme listesi pencereyi ikinci kez kapatmaya çalışmasın.
    closing: Cell<bool>,
}

/// Bir uygulama penceresi: sekmeler (`Window`) ve pencere eylemleri; eylemler seçili sekmede çalışır.
#[derive(Clone)]
pub struct Shell(pub Rc<ShellInner>);

impl Shell {
    pub fn new(app: &adw::Application, settings: Settings, library: LibraryStore) -> Shell {
        let win = adw::ApplicationWindow::new(app);
        let size = settings.get("window");
        let (w, h, maximized) = (
            size.get(0).and_then(|v| v.as_i64()).unwrap_or(1100) as i32,
            size.get(1).and_then(|v| v.as_i64()).unwrap_or(820) as i32,
            size.get(2).and_then(|v| v.as_bool()).unwrap_or(false),
        );
        win.set_default_size(w, h);
        if maximized {
            win.maximize();
        }
        win.set_title(Some(APP_NAME));
        let tabs = adw::TabView::new();
        let menu = gio::Menu::new();
        menu.append(Some("Yeni Pencerede Aç"), Some("tab.new-window"));
        menu.append(Some("Sekmeyi Kapat"), Some("tab.close"));
        tabs.set_menu_model(Some(&menu));
        win.set_content(Some(&tabs));
        win.set_help_overlay(dialogs::show_shortcuts);
        let shell = Shell(Rc::new(ShellInner {
            win,
            tabs,
            settings,
            library,
            menu_page: RefCell::new(None),
            active_unit: RefCell::new(None),
            closing: Cell::new(false),
        }));
        shell.setup_actions();
        shell.connect_signals();
        crate::app::register_shell(&shell);
        shell
    }

    fn weak(&self) -> Weak<ShellInner> {
        Rc::downgrade(&self.0)
    }

    /// Seçili sekme.
    pub fn current(&self) -> Option<Window> {
        self.0.tabs.selected_page().and_then(|p| crate::app::unit_for(&p.child()))
    }

    fn units(&self) -> Vec<Window> {
        let tabs = &self.0.tabs;
        (0..tabs.n_pages()).filter_map(|i| crate::app::unit_for(&tabs.nth_page(i).child())).collect()
    }

    /// Kitaplıkla açılan yeni sekme.
    pub fn add_tab(&self, select: bool) -> Window {
        self.add_tab_with(select, true)
    }

    fn add_tab_with(&self, select: bool, with_library: bool) -> Window {
        let unit = Window::new(self.0.settings.clone(), self.0.library.clone(), with_library);
        crate::app::register_unit(&unit);
        let page = self.0.tabs.append(&unit.root());
        if select {
            self.0.tabs.set_selected_page(&page);
        }
        unit
    }

    /// Dosyayı bu pencerede açar: seçili sekme boş bir kitaplıksa onda, değilse yeni sekmede.
    pub fn open_tab(&self, path: &str) -> Window {
        let unit = match self.current() {
            Some(w) if w.is_blank() => w,
            _ => self.add_tab_with(true, false),
        };
        unit.open_file(path);
        unit.present();
        unit
    }

    pub fn present(&self) {
        self.0.win.present();
    }

    /// Sekmeyi kendi penceresine taşır.
    fn move_to_new_window(&self, page: &adw::TabPage) {
        let Some(app) = self.0.win.application() else { return };
        let new = Shell::new(&app, self.0.settings.clone(), self.0.library.clone());
        self.0.tabs.transfer_page(page, &new.0.tabs, 0);
        new.0.tabs.set_selected_page(page);
        new.present();
    }

    fn setup_actions(&self) {
        let win = &self.0.win;
        let add = |name: &str, f: Box<dyn Fn(&Window)>| {
            let a = gio::SimpleAction::new(name, None);
            let weak = self.weak();
            a.connect_activate(move |_, _| {
                if let Some(w) = weak.upgrade().and_then(|inner| Shell(inner).current()) {
                    f(&w);
                }
            });
            win.add_action(&a);
        };
        add("open", Box::new(|w| w.choose_file()));
        add("library", Box::new(|w| w.show_library()));
        add("export-pdf", Box::new(|w| w.show_export_dialog()));
        add("print", Box::new(|w| printing::print(Rc::new(LibHost(w.weak())))));
        add("properties", Box::new(|w| w.show_properties()));
        add("reload", Box::new(|w| w.reload()));
        add("find", Box::new(|w| w.start_find()));
        add("find-next", Box::new(|w| w.search_step(1)));
        add("find-prev", Box::new(|w| w.search_step(-1)));
        add("copy", Box::new(|w| w.copy()));
        add("find-selection", Box::new(|w| w.find_selection()));
        add("zoom-in", Box::new(|w| w.0.view.zoom_in()));
        add("zoom-out", Box::new(|w| w.0.view.zoom_out()));
        add("zoom-reset", Box::new(|w| w.0.view.set_zoom_mode(ZoomMode::FitWidth)));
        add("rotate-left", Box::new(|w| w.0.view.rotate(-90)));
        add("rotate-right", Box::new(|w| w.0.view.rotate(90)));
        add("sidebar", Box::new(|w| {
            let split = w.active_split();
            split.set_show_sidebar(!split.shows_sidebar());
        }));
        add("back", Box::new(|w| match w.shown_library() {
            Some(lv) => lv.go_back(),
            None => w.0.view.go_back(),
        }));
        add("forward", Box::new(|w| w.0.view.go_forward()));
        add("goto-page", Box::new(|w| w.focus_page_entry()));
        add("next-page", Box::new(|w| w.0.view.next_page()));
        add("prev-page", Box::new(|w| w.0.view.prev_page()));
        add("next-doc", Box::new(|w| w.step_doc(1)));
        add("prev-doc", Box::new(|w| w.step_doc(-1)));
        add("close", Box::new(|w| w.close_tab()));

        let new_tab = gio::SimpleAction::new("new-tab", None);
        let weak = self.weak();
        new_tab.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                Shell(inner).add_tab(true);
            }
        });
        win.add_action(&new_tab);

        let mode = gio::SimpleAction::new_stateful("zoom-mode", Some(glib::VariantTy::STRING), &"fit-width".to_variant());
        let weak = self.weak();
        mode.connect_change_state(move |_, v| {
            if let (Some(w), Some(v)) = (weak.upgrade().and_then(|i| Shell(i).current()), v) {
                w.0.view.set_zoom_mode(ZoomMode::parse(&v.get::<String>().unwrap_or_default()));
            }
        });
        win.add_action(&mode);
        let pct = gio::SimpleAction::new("zoom-percent", Some(glib::VariantTy::STRING));
        let weak = self.weak();
        pct.connect_activate(move |_, v| {
            if let (Some(w), Some(v)) = (weak.upgrade().and_then(|i| Shell(i).current()), v) {
                if let Ok(p) = v.get::<String>().unwrap_or_default().parse::<f64>() {
                    w.0.view.set_zoom_percent(p);
                }
            }
        });
        win.add_action(&pct);
        let fs = gio::SimpleAction::new_stateful("fullscreen", None, &false.to_variant());
        let weak = self.weak();
        fs.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                if inner.win.is_fullscreen() {
                    inner.win.unfullscreen();
                } else {
                    inner.win.fullscreen();
                }
            }
        });
        win.add_action(&fs);

        // Açık DOCX'in motoru; değişince belge yalnızca seçilen motorla yeniden dizilir.
        let engine = gio::SimpleAction::new_stateful(
            "docx-engine",
            Some(glib::VariantTy::STRING),
            &DocxEngine::parse(&self.0.settings.str("docx_engine")).as_str().to_variant(),
        );
        let weak = self.weak();
        engine.connect_change_state(move |a, v| {
            let (Some(w), Some(v)) = (weak.upgrade().and_then(|i| Shell(i).current()), v) else { return };
            let new = DocxEngine::parse(&v.get::<String>().unwrap_or_default());
            let docx_open = w.0.info.borrow().as_ref().map(|i| i.engine.is_some()).unwrap_or(false);
            if !docx_open || w.0.switching_engine.get() || a.state().and_then(|s| s.get::<String>()).as_deref() == Some(new.as_str()) {
                return;
            }
            a.set_state(v);
            w.0.docx_engine.set(new);
            w.0.switching_engine.set(true);
            w.0.engine_spinner.set_visible(true);
            w.0.engine_spinner.start();
            w.reload();
        });
        win.add_action(&engine);

        // Sekmenin sağ tık menüsü.
        let group = gio::SimpleActionGroup::new();
        let target = |weak: Weak<ShellInner>| {
            weak.upgrade().and_then(|inner| {
                let page = inner.menu_page.borrow().clone().or_else(|| inner.tabs.selected_page());
                page.map(|p| (Shell(inner), p))
            })
        };
        let a = gio::SimpleAction::new("new-window", None);
        let weak = self.weak();
        a.connect_activate(move |_, _| {
            if let Some((shell, page)) = target(weak.clone()) {
                shell.move_to_new_window(&page);
            }
        });
        group.add_action(&a);
        let a = gio::SimpleAction::new("close", None);
        let weak = self.weak();
        a.connect_activate(move |_, _| {
            if let Some((shell, page)) = target(weak.clone()) {
                shell.0.tabs.close_page(&page);
            }
        });
        group.add_action(&a);
        win.insert_action_group("tab", Some(&group));
    }

    fn connect_signals(&self) {
        let i = &self.0;
        let weak = self.weak();
        i.tabs.connect_page_attached(move |_, page, _| {
            if let (Some(inner), Some(unit)) = (weak.upgrade(), crate::app::unit_for(&page.child())) {
                unit.attach(&Shell(inner));
            }
        });
        // Son sekme kapanınca ya da başka pencereye taşınınca pencere de kapanır.
        let weak = self.weak();
        i.tabs.connect_page_detached(move |tabs, _, _| {
            let Some(inner) = weak.upgrade() else { return };
            if tabs.n_pages() == 0 && !inner.closing.get() {
                let win = inner.win.clone();
                glib::idle_add_local_once(move || win.close());
            }
        });
        i.tabs.connect_close_page(|tabs, page| {
            if let Some(unit) = crate::app::unit_for(&page.child()) {
                unit.on_close();
                crate::app::unregister_unit(&unit);
            }
            tabs.close_page_finish(page, true);
            glib::Propagation::Stop
        });
        let weak = self.weak();
        i.tabs.connect_selected_page_notify(move |_| {
            let Some(inner) = weak.upgrade() else { return };
            let shell = Shell(inner.clone());
            let next = shell.current();
            let prev = inner.active_unit.borrow_mut().take().and_then(|w| w.upgrade());
            if let Some(w) = &next {
                *inner.active_unit.borrow_mut() = Some(w.weak());
            }
            if let Some(prev_inner) = prev {
                let same = next.as_ref().is_some_and(|w| Rc::ptr_eq(&w.0, &prev_inner));
                if !same {
                    Window(prev_inner).on_background();
                }
            }
            if let Some(w) = next {
                w.on_foreground();
                w.sync_window();
            }
        });
        let weak = self.weak();
        i.tabs.connect_setup_menu(move |_, page| {
            if let Some(inner) = weak.upgrade() {
                *inner.menu_page.borrow_mut() = page.cloned();
            }
        });
        // Sekme pencerenin dışına sürüklenince yeni pencere.
        let weak = self.weak();
        i.tabs.connect_create_window(move |_| {
            let inner = weak.upgrade()?;
            let app = inner.win.application()?;
            let new = Shell::new(&app, inner.settings.clone(), inner.library.clone());
            new.present();
            Some(new.0.tabs.clone())
        });

        // Ana klasörde dışarıdan yapılan değişiklikler pencereye dönünce görünür; dosyalar en son
        // kullanılan pencerede açılır.
        let weak = self.weak();
        i.win.connect_is_active_notify(move |win| {
            if let (true, Some(inner)) = (win.is_active(), weak.upgrade()) {
                inner.library.sync();
                crate::app::shell_activated(&Shell(inner));
            }
        });
        let weak = self.weak();
        i.win.connect_fullscreened_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                for w in Shell(inner).units() {
                    w.on_fullscreen_changed();
                }
            }
        });
        // Pencere tuşları (kabarcık aşamasında: metin kutuları önce kullanır).
        let keys = gtk::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, state| match weak.upgrade().and_then(|inner| Shell(inner).current()) {
            Some(w) => w.on_window_key(key, state),
            None => glib::Propagation::Proceed,
        });
        i.win.add_controller(keys);
        let weak = self.weak();
        i.win.connect_close_request(move |_| {
            if let Some(inner) = weak.upgrade() {
                Shell(inner).on_close();
            }
            glib::Propagation::Proceed
        });
    }

    fn on_close(&self) {
        let i = &self.0;
        i.closing.set(true);
        for w in self.units() {
            w.on_close();
            crate::app::unregister_unit(&w);
        }
        if !i.win.is_maximized() && !i.win.is_fullscreen() {
            let (w, h) = i.win.default_size();
            i.settings.set("window", serde_json::json!([w, h, false]));
        } else {
            let old = i.settings.get("window");
            let (w, h) = (old.get(0).cloned().unwrap_or(1100.into()), old.get(1).cloned().unwrap_or(820.into()));
            i.settings.set("window", serde_json::json!([w, h, i.win.is_maximized()]));
        }
        i.settings.save_now();
        crate::app::unregister_shell(self);
    }

    /// Test: pencerenin sekme başlıkları, seçili olan `*` ile.
    pub fn tabs_for_tests(&self) -> String {
        let tabs = &self.0.tabs;
        (0..tabs.n_pages())
            .map(|k| {
                let p = tabs.nth_page(k);
                let mark = if tabs.selected_page().as_ref() == Some(&p) { "*" } else { "" };
                format!("{mark}{}", p.title())
            })
            .collect::<Vec<_>>()
            .join(", ")
            + if self.0.win.is_visible() { "" } else { " (pencere görünmüyor)" }
    }

    /// Test: seçili sekmeyi sağ tık menüsündeki "Yeni Pencerede Aç" ile taşır.
    pub fn move_current_for_tests(&self) {
        *self.0.menu_page.borrow_mut() = None;
        let _ = self.0.win.activate_action("tab.new-window", None);
    }
}
