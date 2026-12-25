//! ReadAir'in sistem pencereleri: dosya seçici, renk seçici ve yazdırma.
//!
//! Ana program GTK yüklemez; bu küçük süreç yalnız böyle bir pencere istendiğinde başlar,
//! yanıtı standart çıktıya satır satır yazar ve kapanır.
//!
//! `readair-dialog <komut> <üst pencere kimliği> …`
//! - `ac|coklu|klasor|kaydet <başlık> <klasör> <dosya adı> [Süzgeç|uzantı,uzantı]…` → seçilen yollar
//! - `renk <renk>` → seçilen renk
//! - `yazdir <sayfa> <iş adı> <ayar dosyası>` → `sayfalar hepsi|gecerli|0-3,5-5`; ardından girişten
//!   basılacak PDF'in yolu okunur → `gonderildi`, `hata <metin>`

use std::cell::{Cell, RefCell};
use std::ffi::c_ulong;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

extern "C" {
    fn gdk_x11_surface_get_xid(surface: *mut gdk::ffi::GdkSurface) -> c_ulong;
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}
fn say(s: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{s}");
    let _ = o.flush();
}

/// Açılan pencereyi ReadAir penceresine bağlar (önünde durur, onunla birlikte taşınır).
fn attach(parent: u32) {
    if parent == 0 {
        return;
    }
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let Some(display) = gdk::Display::default() else { return };
    display.sync();
    let Ok((conn, _)) = x11rb::connect(None) else { return };
    for w in gtk::Window::list_toplevels() {
        let Some(s) = w.downcast_ref::<gtk::Window>().and_then(|w| w.surface()) else { continue };
        let xid = unsafe { gdk_x11_surface_get_xid(s.as_ptr()) } as u32;
        let _ = conn.change_property32(PropMode::REPLACE, xid, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[parent]);
        let _ = conn.get_input_focus().map(|c| c.reply());
    }
    let _ = conn.flush();
}

/// Ana programdan gelen, basılacak PDF'in yolu.
static INPUT: Mutex<Option<String>> = Mutex::new(None);

/// Ana programın yazdığı satırı bekler. Girdi hiç satır gelmeden kapanırsa ana program kapanmıştır;
/// açık pencere sahipsiz kalmasın diye süreç de biter. İş alınmışsa yazıcıya gönderim tamamlanır.
fn watch_parent() {
    std::thread::spawn(|| match std::io::stdin().lock().lines().next() {
        Some(Ok(l)) => *INPUT.lock().unwrap() = Some(l),
        _ => std::process::exit(0),
    });
}

fn files(kind: &str, a: &[String], quit: Rc<dyn Fn()>) {
    let get = |i: usize| a.get(i).cloned().unwrap_or_default();
    let d = gtk::FileDialog::builder().title(get(0)).modal(true).build();
    if !get(1).is_empty() {
        d.set_initial_folder(Some(&gio::File::for_path(get(1))));
    }
    if !get(2).is_empty() {
        d.set_initial_name(Some(&get(2)));
    }
    if a.len() > 3 {
        let l = gio::ListStore::new::<gtk::FileFilter>();
        for f in &a[3..] {
            let (name, ext) = f.split_once('|').unwrap_or((f, ""));
            let ff = gtk::FileFilter::new();
            ff.set_name(Some(name));
            for e in ext.split(',').filter(|e| !e.is_empty()) {
                if e == "*" { ff.add_pattern("*") } else { ff.add_suffix(e) }
            }
            l.append(&ff);
        }
        d.set_default_filter(l.item(0).and_downcast_ref::<gtk::FileFilter>());
        d.set_filters(Some(&l));
    }
    let none = None::<&gtk::Window>;
    let c = None::<&gio::Cancellable>;
    let put = |f: &gio::File| {
        if let Some(p) = f.path() {
            say(&escape(&p.to_string_lossy()));
        }
    };
    let one = move |r: Result<gio::File, glib::Error>| {
        if let Ok(f) = r {
            put(&f);
        }
        quit();
    };
    match kind {
        "ac" => d.open(none, c, one),
        "kaydet" => d.save(none, c, one),
        "klasor" => d.select_folder(none, c, one),
        _ => d.open_multiple(none, c, move |r| match r {
            Ok(l) => {
                let v: Vec<gio::File> = (0..l.n_items()).filter_map(|i| l.item(i).and_downcast()).collect();
                let mut it = v.into_iter();
                let last = it.next_back();
                it.for_each(|f| put(&f));
                one(last.ok_or_else(|| glib::Error::new(gio::IOErrorEnum::Cancelled, "")));
            }
            Err(e) => one(Err(e)),
        }),
    }
}

fn color(a: &[String], quit: Rc<dyn Fn()>) {
    let start = a.first().and_then(|c| gdk::RGBA::parse(c.as_str()).ok());
    let d = gtk::ColorDialog::builder().with_alpha(false).modal(true).build();
    d.choose_rgba(None::<&gtk::Window>, start.as_ref(), None::<&gio::Cancellable>, move |r| {
        if let Ok(c) = r {
            say(&c.to_str());
        }
        quit();
    });
}

fn print(a: &[String], parent: u32, quit: Rc<dyn Fn()>) {
    let get = |i: usize| a.get(i).cloned().unwrap_or_default();
    let (page, title, store) = (get(0).parse::<i32>().unwrap_or(0), get(1), PathBuf::from(get(2)));
    let d = gtk::PrintUnixDialog::new(Some("Yazdır"), None::<&gtk::Window>);
    d.set_modal(true);
    d.set_current_page(page);
    if let Ok(s) = gtk::PrintSettings::from_file(&store) {
        d.set_settings(Some(&s));
    }
    WidgetExt::realize(&d);
    attach(parent);
    let handled = Rc::new(Cell::new(false));
    #[allow(deprecated)]
    d.connect_response(move |d, r| {
        if handled.replace(true) {
            return;
        }
        let picked = (r == gtk::ResponseType::Ok).then(|| Some((d.selected_printer()?, d.settings(), d.page_setup()))).flatten();
        d.destroy();
        let Some((printer, settings, setup)) = picked else { return quit() };
        let _ = settings.to_file(&store);
        if !printer.accepts_pdf() {
            say("hata Seçilen yazıcı PDF kabul etmiyor.");
            return quit();
        }
        say(&match settings.print_pages() {
            gtk::PrintPages::Current => "sayfalar gecerli".to_string(),
            gtk::PrintPages::Ranges => {
                let v: Vec<String> = settings.page_ranges().iter().map(|r| format!("{}-{}", r.start(), r.end())).collect();
                format!("sayfalar {}", if v.is_empty() { "hepsi".into() } else { v.join(",") })
            }
            _ => "sayfalar hepsi".to_string(),
        });
        // Sayfa seçimi ReadAir'de uygulanır; gelen PDF'in tamamı basılır.
        settings.set_print_pages(gtk::PrintPages::All);
        let (quit, title) = (quit.clone(), title.clone());
        let job = RefCell::new(Some((printer, settings, setup)));
        glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
            let Some(file) = INPUT.lock().unwrap().take() else { return glib::ControlFlow::Continue };
            let Some((printer, settings, setup)) = job.borrow_mut().take() else { return glib::ControlFlow::Break };
            let j = gtk::PrintJob::new(&title, &printer, &settings, &setup);
            if let Err(e) = j.set_source_file(file.replace("\\n", "\n").replace("\\\\", "\\")) {
                say(&format!("hata Yazdırılamadı: {e}"));
                quit();
                return glib::ControlFlow::Break;
            }
            let q = quit.clone();
            j.send(move |_, r| {
                if let Err(e) = r {
                    say(&format!("hata Yazdırma hatası: {e}"));
                }
                q();
            });
            say("gonderildi");
            glib::ControlFlow::Break
        });
    });
    d.present();
}

fn main() {
    // Ana uygulamayla aynı sebeple: 2B çizim yeter, ekran kartı sürücüleri yüklenmesin.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
        std::env::set_var("GDK_DEBUG", "gl-disable,vulkan-disable");
    }
    // Üst pencereye bağlanmak için ReadAir ile aynı görüntü sistemi (X11) kullanılır.
    if std::env::var_os("DISPLAY").is_some() {
        gdk::set_allowed_backends("x11,*");
    }
    glib::set_prgname(Some("com.yanki.ReadAir"));
    glib::set_application_name("ReadAir");
    if gtk::init().is_err() {
        eprintln!("readair-dialog: ekrana bağlanılamadı");
        std::process::exit(1);
    }
    gtk::Window::set_default_icon_name("com.yanki.ReadAir");
    let a: Vec<String> = std::env::args().skip(1).collect();
    let parent = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let rest = a.get(2..).unwrap_or(&[]).to_vec();
    let main = glib::MainLoop::new(None, false);
    let m = main.clone();
    let quit: Rc<dyn Fn()> = Rc::new(move || m.quit());
    match a.first().map(|s| s.as_str()) {
        Some("renk") => {
            color(&rest, quit);
            attach(parent);
        }
        Some("yazdir") => print(&rest, parent, quit),
        Some(k @ ("ac" | "coklu" | "klasor" | "kaydet")) => {
            files(k, &rest, quit);
            attach(parent);
        }
        _ => {
            eprintln!("kullanım: readair-dialog ac|coklu|klasor|kaydet|renk|yazdir <üst pencere> …");
            std::process::exit(2);
        }
    }
    watch_parent();
    main.run();
}
