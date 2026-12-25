//! adw::Application: eylemler, kısayollar, arayüz teması, pencere yönetimi.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::library::LibraryStore;
use crate::settings::Settings;
use crate::window::{Shell, Window};
use crate::{APP_ID, APP_NAME, VERSION};

struct AppState {
    settings: Settings,
    library: LibraryStore,
    /// Bütün sekmeler (hangi pencerede olursa olsun).
    windows: Vec<Window>,
    /// Pencereler; en son kullanılan başta.
    shells: Vec<Shell>,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

const ACCELS: &[(&str, &[&str])] = &[
    ("win.open", &["<Control>o"]),
    ("win.export-pdf", &["<Control><Shift>e"]),
    ("win.print", &["<Control>p"]),
    ("win.properties", &["<Alt>Return"]),
    ("win.reload", &["<Control>r"]),
    ("win.find", &["<Control>f"]),
    ("win.find-next", &["<Control>g", "F3"]),
    ("win.find-prev", &["<Control><Shift>g", "<Shift>F3"]),
    ("win.zoom-in", &["<Control>plus", "<Control>equal", "<Control>KP_Add"]),
    ("win.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
    ("win.zoom-reset", &["<Control>0", "<Control>KP_0"]),
    ("win.sidebar", &["F9"]),
    ("win.fullscreen", &["F11"]),
    ("win.back", &["<Alt>Left"]),
    ("win.forward", &["<Alt>Right"]),
    ("win.goto-page", &["<Control>l"]),
    ("win.close", &["<Control>w"]),
    ("win.new-tab", &["<Control>t"]),
    ("win.show-help-overlay", &["<Control>question"]),
    ("app.new-window", &["<Control>n"]),
    ("app.quit", &["<Control>q"]),
];

pub fn run() -> glib::ExitCode {
    // Test senaryosu ayrı bir kimlikle çalışır: GNOME test pencerelerini gerçek uygulamayla
    // karıştırıp simgeye tıklanınca yeni pencere açmak yerine onları öne getirmesin.
    let test = std::env::var_os("READAIR_SCRIPT").is_some();
    let app_id = if test { "com.yanki.ReadAir.SelfTest" } else { APP_ID };
    glib::set_prgname(Some(app_id));
    glib::set_application_name(APP_NAME);
    let mut flags = gio::ApplicationFlags::HANDLES_OPEN;
    if test {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder().application_id(app_id).flags(flags).build();
    app.connect_startup(startup);
    app.connect_activate(|app| {
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        let w = new_window(app);
        w.present();
        if let Some(lines) = crate::selftest::script() {
            crate::selftest::run(w, lines);
        }
    });
    app.connect_open(|app, files, _| {
        let mut last = None;
        for f in files {
            if let Some(p) = f.path() {
                last = Some(open_in_window(app, &p.to_string_lossy()));
            }
        }
        // Dosyaya tıklanarak açılış yolunu da test edebilmek için.
        if let (Some(w), Some(lines)) = (last, crate::selftest::script()) {
            crate::selftest::run(w, lines);
        }
    });
    app.connect_shutdown(|_| {
        // Durumu iş parçacığına özel depo hâlâ yaşarken boşalt: pencereler program çıkışında,
        // depo yok edilirken serbest bırakılırsa "destroy" işleyicisi depoya erişip çöker.
        let state = STATE.with(|s| s.borrow_mut().take());
        if let Some(st) = state {
            st.settings.save_now();
            st.library.save_now();
            drop(st.windows);
            drop(st.shells);
        }
        crate::printing::forget_settings();
    });
    app.run()
}

fn startup(app: &adw::Application) {
    let settings = Settings::load();
    let library = LibraryStore::load();
    if let Some(real) = app.launch_files().first().and_then(|f| std::fs::canonicalize(f).ok()).filter(|f| f.is_file()) {
        let real = library.resolve(&real.to_string_lossy());
        crate::render::prewarm(real.into(), crate::doc::DocxEngine::parse(&settings.str("docx_engine")));
    }
    let s = settings.clone();
    library.connect_renamed(move |old, new| s.rename_file(old, new));
    library.init_root();

    let display = gdk::Display::default().expect("ekran");
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("../data/style.css"));
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let palette = gtk::CssProvider::new();
    palette.load_from_string(&crate::library::palette_css());
    gtk::style_context_add_provider_for_display(&display, &palette, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    gtk::dialog::set_helper(dialog_helper());

    let action = |name: &str, f: fn(&adw::Application)| {
        let a = gio::SimpleAction::new(name, None);
        let app2 = app.clone();
        a.connect_activate(move |_, _| f(&app2));
        app.add_action(&a);
    };
    action("quit", |app| {
        for w in app.windows() {
            w.close();
        }
        app.quit();
    });
    action("about", about);
    action("new-window", |app| new_window(app).present());

    let style = gio::SimpleAction::new_stateful("ui-style", Some(glib::VariantTy::STRING), &settings.str("ui_style").to_variant());
    let s = settings.clone();
    style.connect_change_state(move |a, v| {
        if let Some(v) = v {
            a.set_state(v);
            s.set("ui_style", v.get::<String>().unwrap_or_default());
            apply_ui_style(&s);
        }
    });
    app.add_action(&style);

    // Yeni açılan DOCX'ler için varsayılan motor (açık belgeler etkilenmez).
    let engine = gio::SimpleAction::new_stateful("docx-engine", Some(glib::VariantTy::STRING), &settings.str("docx_engine").to_variant());
    let s = settings.clone();
    engine.connect_change_state(move |a, v| {
        if let Some(v) = v {
            a.set_state(v);
            s.set("docx_engine", v.get::<String>().unwrap_or_default());
        }
    });
    app.add_action(&engine);
    for (action, accels) in ACCELS {
        app.set_accels_for_action(action, accels);
    }
    apply_ui_style(&settings);
    STATE.with(|st| *st.borrow_mut() = Some(AppState { settings, library, windows: Vec::new(), shells: Vec::new() }));
}

/// Dosya seçici, renk ve yazdırma pencerelerini açan yardımcı program: ana programın yanında ya da
/// `../lib/readair/` altında.
fn dialog_helper() -> Option<std::path::PathBuf> {
    crate::helper_path("readair-dialog")
}

fn apply_ui_style(s: &Settings) {
    let scheme = match s.str("ui_style").as_str() {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

fn about(app: &adw::Application) {
    let about = adw::AboutDialog::builder()
        .application_name(APP_NAME)
        .application_icon(APP_ID)
        .version(VERSION)
        .comments("PDF, EPUB, Markdown, DOCX ve PPTX belgelerini göz yormayan temalarla okumak için hafif, yerel bir görüntüleyici.")
        .license_type(gtk::License::Agpl30)
        .build();
    about.add_credit_section(Some("Altyapı"), &["MuPDF", "Typst", "GTK 4 ve libadwaita", "mitex"]);
    about.present(app.active_window().as_ref());
}

fn state() -> (Settings, LibraryStore) {
    STATE.with(|s| {
        let st = s.borrow();
        let st = st.as_ref().expect("uygulama başlatılmadı");
        (st.settings.clone(), st.library.clone())
    })
}

/// Yeni pencere (kitaplık sekmesiyle); dönen değer o sekme.
pub fn new_window(app: &adw::Application) -> Window {
    let (settings, library) = state();
    Shell::new(app, settings, library).add_tab(true)
}

/// Pencereyi listeye alır; kapanınca listeden çıkar (ödünç alma bırakıldıktan sonra, iç içe
/// sinyallere karşı; depo kapanışta yok olmuşsa sessizce geçilir).
pub fn register_shell(shell: &Shell) {
    let win = shell.0.win.clone();
    win.connect_destroy(|win| {
        let removed: Vec<Shell> = STATE
            .try_with(|s| match s.try_borrow_mut() {
                Ok(mut st) => match st.as_mut() {
                    Some(st) => {
                        let (gone, keep): (Vec<Shell>, Vec<Shell>) =
                            std::mem::take(&mut st.shells).into_iter().partition(|s| s.0.win.upcast_ref::<gtk::Widget>() == win.upcast_ref::<gtk::Widget>());
                        st.shells = keep;
                        gone
                    }
                    None => Vec::new(),
                },
                Err(_) => Vec::new(),
            })
            .unwrap_or_default();
        drop(removed);
    });
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.shells.insert(0, shell.clone());
        }
    });
}

/// Pencere kapandı: dosyalar artık onda açılmaz.
pub fn unregister_shell(shell: &Shell) {
    let removed: Vec<Shell> = STATE
        .try_with(|s| match s.try_borrow_mut() {
            Ok(mut st) => match st.as_mut() {
                Some(st) => {
                    let (gone, keep): (Vec<Shell>, Vec<Shell>) =
                        std::mem::take(&mut st.shells).into_iter().partition(|x| Rc::ptr_eq(&x.0, &shell.0));
                    st.shells = keep;
                    gone
                }
                None => Vec::new(),
            },
            Err(_) => Vec::new(),
        })
        .unwrap_or_default();
    drop(removed);
}

/// Pencere öne geldi: dosyalar artık onda açılır.
pub fn shell_activated(shell: &Shell) {
    STATE.with(|s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            if let Some(st) = st.as_mut() {
                if let Some(pos) = st.shells.iter().position(|x| Rc::ptr_eq(&x.0, &shell.0)) {
                    let s = st.shells.remove(pos);
                    st.shells.insert(0, s);
                }
            }
        }
    });
}

pub fn register_unit(w: &Window) {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.windows.push(w.clone());
        }
    });
}

/// Sekme kapandı. Sekme listeden ödünç alma bırakıldıktan sonra serbest bırakılır.
pub fn unregister_unit(w: &Window) {
    let removed: Vec<Window> = STATE
        .try_with(|s| match s.try_borrow_mut() {
            Ok(mut st) => match st.as_mut() {
                Some(st) => {
                    let (gone, keep): (Vec<Window>, Vec<Window>) =
                        std::mem::take(&mut st.windows).into_iter().partition(|x| Rc::ptr_eq(&x.0, &w.0));
                    st.windows = keep;
                    gone
                }
                None => Vec::new(),
            },
            Err(_) => Vec::new(),
        })
        .unwrap_or_default();
    drop(removed);
}

/// Test: pencereler, en son kullanılan başta.
pub fn shells_for_tests() -> Vec<Shell> {
    STATE.with(|s| s.borrow().as_ref().map(|st| st.shells.clone()).unwrap_or_default())
}

/// Sekme sayfasının içeriğinden sekmeyi bulur.
pub fn unit_for(child: &gtk::Widget) -> Option<Window> {
    STATE
        .try_with(|s| s.try_borrow().ok().and_then(|st| st.as_ref()?.windows.iter().find(|w| w.is_root(child)).cloned()))
        .ok()
        .flatten()
}

/// Dosyayı en son kullanılan pencerede açar (seçili sekme boş kitaplıksa onda, değilse yeni sekmede).
pub fn open_in_window(app: &adw::Application, path: &str) -> Window {
    let shell = STATE.with(|s| s.borrow().as_ref().and_then(|st| st.shells.first().cloned()));
    let shell = shell.unwrap_or_else(|| {
        let (settings, library) = state();
        Shell::new(app, settings, library)
    });
    shell.open_tab(path)
}
