//! Geliştirici test sürücüsü: `READAIR_SCRIPT=<dosya>` ayarlıyken senaryoyu çalıştırır.
//! Normal kullanımda devre dışıdır. Görünmez bir X ekranında kullanılır:
//!
//! ```text
//! Xvfb :7 -screen 0 1400x900x24 &
//! DISPLAY=:7 READAIR_SCRIPT=senaryo.txt READAIR_SHOTS=/tmp/x readair
//! ```
//!
//! Komutlar (satır başına bir tane): `wait ms`, `open yol`, `shot ad`, `set anahtar değer`,
//! `ui system|light|dark`, `zoom yüzde`, `fit width|page|natural`, `rotate derece`, `goto sayfa`,
//! `search metin`, `nosearch`, `library`, `select`, `engine native|onlyoffice`, `mem`, `log metin`, `quit`,
//! `esign` (e-imza durumu), `esignpop` (rozetin ayrıntılarını aç), `properties`,
//! `shotw popover|dialog ad` (pencere içeriği dışında çizilen açılır pencere/diyalog görüntüsü),
//! `pin|unpin yol`, `sidebar` (kitaplık kenar çubuğu satırları), `ctxmenu side|page etiket|empty`,
//! `lib işlem|arg…` (kitaplık işlemi; `trashdoc|yol`, `delete|klasör`, `undo` dahil), `curpath`,
//! `viewmenu x y` (görüntüleyicide sağ tık), `shotw viewmenu ad`, `unselect`, `findsel`,
//! `drag x y dx dy` (sol tuşla sürükleme), `dragprobe` (kelime / kelime arası / metinsiz yerden
//! sürükler), `viewpos` (görüntüleyicinin penceredeki yeri), `c2pa` (İçerik Kimliği),
//! `tabopen yol` (dosyayı en son kullanılan pencerede açar), `tabs` (pencereler ve sekmeleri),
//! `tabwin` (seçili sekmeyi yeni pencereye taşır), `newwin`, `newtab`, `closetab`, `presentwin N`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib;

use crate::window::Window;

pub fn script() -> Option<Vec<String>> {
    let path = std::env::var("READAIR_SCRIPT").ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect())
}

fn mem() -> String {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let get = |k: &str| {
        text.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    format!(
        "RSS={} MB PSS={} MB özel={} MB",
        get("Rss:") / 1024,
        get("Pss:") / 1024,
        (get("Private_Clean:") + get("Private_Dirty:")) / 1024
    )
}

/// Pencereyi PNG olarak kaydeder. Yerleşim henüz bitmediyse içerik boyutsuz gelir; o zaman false döner ve çağıran yeniden dener.
fn shot(w: &Window, name: &str, force: bool) -> bool {
    let Some(content) = w.win_for_tests().content() else { return true };
    shot_widget(w, &content, name, force)
}

fn shot_widget(w: &Window, content: &gtk::Widget, name: &str, force: bool) -> bool {
    let dir = PathBuf::from(std::env::var("READAIR_SHOTS").unwrap_or_else(|_| "/tmp".into()));
    let _ = std::fs::create_dir_all(&dir);
    let (width, height) = (content.width(), content.height());
    if width <= 0 || height <= 0 {
        if !force {
            return false;
        }
        println!("[selftest] UYARI: {name} boş yakalandı");
        return true;
    }
    // Ekrandakiyle aynı ölçekte: yazılar ve karolar yeniden örneklenmez.
    let tex = gtk::snapshot(content, w.win_for_tests().scale_factor());
    let path = dir.join(format!("{name}.png"));
    let _ = tex.save_to_png(&path);
    println!("[selftest] görüntü: {}", path.display());
    true
}

thread_local! {
    static SHOT_TRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn run(w: Window, lines: Vec<String>) {
    let t0 = Instant::now();
    // Ekran değişimlerini kaydet: dosyayla açılışta kitaplık hiç görünmemeli.
    let stack = w.0.stack_for_tests();
    println!(
        "[selftest] ilk ekran: {} (pencere görünür: {})",
        stack.visible_child_name().unwrap_or_default(),
        w.win_for_tests().is_visible()
    );
    stack.connect_visible_child_name_notify(move |s| {
        println!("[selftest] {:6.2}s ekran → {}", t0.elapsed().as_secs_f64(), s.visible_child_name().unwrap_or_default());
    });
    step(w, lines, 0, t0);
}

fn step(w: Window, lines: Vec<String>, i: usize, t0: Instant) {
    let Some(line) = lines.get(i).cloned() else { return };
    let (cmd, arg) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line.as_str(), ""));
    let mut delay = 50;
    let v = &w.0.view_for_tests();
    match cmd {
        "wait" => delay = arg.parse().unwrap_or(500),
        "open" => w.open_file(arg),
        "shot" => {
            let tries = SHOT_TRIES.with(|t| t.get());
            if !shot(&w, arg, tries >= 40) {
                SHOT_TRIES.with(|t| t.set(tries + 1));
                glib::timeout_add_local_once(Duration::from_millis(100), move || step(w, lines, i, t0));
                return;
            }
            SHOT_TRIES.with(|t| t.set(0));
        }
        "shotw" => {
            let (kind, name) = arg.split_once(' ').unwrap_or((arg, arg));
            let target: Option<gtk::Widget> = match kind {
                "popover" => Some(w.esign_popover_for_tests().upcast()),
                "themepop" => w.theme_popover_for_tests().map(|p| p.upcast()),
                "viewmenu" => {
                    let mut c = v.first_child();
                    while let Some(x) = c.as_ref().filter(|x| !x.is::<gtk::PopoverMenu>()) {
                        c = x.next_sibling();
                    }
                    c
                }
                _ => w.win_for_tests().visible_dialog().map(|d| d.upcast()),
            };
            let tries = SHOT_TRIES.with(|t| t.get());
            match target.filter(|t| t.is_visible() && t.width() > 0) {
                Some(t) if shot_widget(&w, &t, name, tries >= 40) => SHOT_TRIES.with(|t| t.set(0)),
                Some(_) if tries < 40 => {
                    SHOT_TRIES.with(|t| t.set(tries + 1));
                    glib::timeout_add_local_once(Duration::from_millis(100), move || step(w, lines, i, t0));
                    return;
                }
                Some(_) => SHOT_TRIES.with(|t| t.set(0)),
                None => println!("[selftest] {kind} görünmüyor"),
            }
        }
        "esign" => println!("[selftest] e-imza: {}", w.esign_for_tests()),
        "c2pa" => println!("[selftest] c2pa: {}", w.c2pa_for_tests()),
        "esignpop" => w.esign_popover_for_tests().popup(),
        "themepop" => {
            if let Some(p) = w.theme_popover_for_tests() {
                p.popup();
            }
        }
        "properties" => {
            w.win_for_tests().run_action("properties", None);
        }
        "exportdlg" => {
            w.win_for_tests().run_action("export-pdf", None);
        }
        "exportpdf" => {
            let (theme_id, out) = arg.split_once(' ').unwrap_or(("dark-gray", arg));
            let s = w.settings_for_tests();
            let t = crate::themes::find(theme_id, &s.str("custom_bg"), &s.str("custom_fg"));
            let theme = crate::export::ExportTheme {
                id: t.id.to_string(),
                bg: t.bg,
                fg: t.fg,
                vibrance: s.f64("vibrance") as f32,
                preserve_images: s.bool("preserve_images"),
            };
            let out_path = PathBuf::from(out.trim());
            let label = out_path.display().to_string();
            w.export_pdf(
                out_path,
                None,
                Some(theme),
                Box::new(move |res| match res {
                    Ok(()) => println!("[selftest] exportpdf tamam: {label}"),
                    Err(e) => println!("[selftest] exportpdf HATA: {e}"),
                }),
            );
        }
        "set" => {
            let (k, val) = arg.split_once(' ').unwrap_or((arg, ""));
            let value = match val {
                "true" => serde_json::Value::Bool(true),
                "false" => serde_json::Value::Bool(false),
                v => v.parse::<f64>().map(serde_json::Value::from).unwrap_or_else(|_| v.into()),
            };
            w.settings_for_tests().set(k, value);
        }
        "ui" => {
            if let Some(app) = w.win_for_tests().application() {
                app.activate_action("ui-style", Some(&arg.to_variant()));
            }
        }
        "zoom" => v.set_zoom_percent(arg.parse().unwrap_or(100.0)),
        "fit" => v.set_zoom_mode(crate::view::ZoomMode::parse(match arg {
            "page" => "fit-page",
            "natural" => "natural",
            _ => "fit-width",
        })),
        "rotate" => v.rotate(arg.parse().unwrap_or(90)),
        "goto" => v.goto_page(arg.parse::<usize>().unwrap_or(1).saturating_sub(1), None, true, false),
        "search" => w.search_for_tests(arg),
        "nosearch" => w.search_for_tests(""),
        "link" => println!("[selftest] link izlendi: {}", v.follow_first_link_for_tests()),
        "back" => v.go_back(),
        "openpw" => {
            let (path, pw) = arg.rsplit_once(' ').unwrap_or((arg, ""));
            w.open_password_for_tests(path, pw);
        }
        "append" => {
            let (path, text) = arg.split_once(' ').unwrap_or((arg, ""));
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
                let _ = writeln!(f, "\n{}", text.replace("\\n", "\n"));
            }
        }
        "folders" => {
            if let Some(l) = w.library_for_tests() {
                println!("[selftest] klasör sırası: {}", l.folder_order_for_tests());
            }
        }
        "placefolder" => {
            // placefolder kimlik before|after hedef_kimlik
            let parts: Vec<&str> = arg.split_whitespace().collect();
            if let (Some(l), [id, side, target]) = (w.library_for_tests(), parts.as_slice()) {
                println!("[selftest] klasör yerleştirme: {}", l.place_folder_for_tests(id, target, *side == "after"));
            }
        }
        "lib" => {
            if let Some(l) = w.library_for_tests() {
                println!("[selftest] lib {arg}: {}", l.op_for_tests(arg));
            }
        }
        "curpath" => println!("[selftest] açık belge: {}", w.path_for_tests()),
        "pinat" => {
            // pinat sıra yol: sürükle-bırakla aynı (sıra, belge yerinden alınmadan önceki listeye göre).
            let (idx, path) = arg.split_once(' ').unwrap_or(("0", arg));
            if let Some(l) = w.library_for_tests() {
                l.pin_at_for_tests(path, idx.parse().unwrap_or(0));
            }
        }
        "pin" | "unpin" => {
            if let Some(l) = w.library_for_tests() {
                l.pin_for_tests(arg, cmd == "pin");
            }
        }
        "key" => {
            // key ctrl+f: pencerenin kısayolunu (uygulama hızlandırıcısı) etkinleştirir.
            if arg == "ctrl+f" {
                w.win_for_tests().run_action("find", None);
            }
            if let Some(l) = w.library_for_tests() {
                let enabled = w.win_for_tests().lookup_action("find").map(|a| a.is_enabled());
                let mut chain = Vec::new();
                let mut f = w.win_for_tests().focus();
                while let Some(x) = f {
                    chain.push(format!("{}{}", x.css_name(), if x.is_mapped() { "" } else { "(gizli)" }));
                    f = x.parent();
                }
                println!("[selftest] Ctrl+F (find etkin={enabled:?}): {} | odak: {}", l.search_open_for_tests(), chain.join(" < "));
            }
        }
        "osdwatch" => {
            // osdwatch ms: alt çubuğun görünürlük değişimlerini zamanıyla yazar.
            let (shown, center) = w.osd_for_tests();
            println!("[selftest] osd başlangıç: görünür={shown} merkez={center:?}");
            let start = Instant::now();
            let limit = Duration::from_millis(arg.parse().unwrap_or(8000));
            let last = std::cell::Cell::new(shown);
            let w2 = w.clone();
            glib::timeout_add_local(Duration::from_millis(20), move || {
                let (now, _) = w2.osd_for_tests();
                if now != last.get() {
                    println!("[selftest] osd {:5} ms: görünür={now}", start.elapsed().as_millis());
                    last.set(now);
                }
                if start.elapsed() >= limit { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
        }
        "rowclick" => {
            if let Some(l) = w.library_for_tests() {
                l.activate_row_for_tests(arg);
            }
        }
        "sidebar" => {
            if let Some(l) = w.library_for_tests() {
                println!("[selftest] kenar çubuğu: {}", l.sidebar_for_tests());
            }
        }
        "ctxmenu" => {
            // ctxmenu side|page etiket|empty: sağ tık menüsünün öğelerini yazar ve menüyü açar.
            let (area, label) = arg.split_once(' ').unwrap_or((arg, "empty"));
            if let Some(l) = w.library_for_tests() {
                println!("[selftest] sağ tık {area} “{label}”: {}", l.context_menu_for_tests(area, label));
            }
        }
        "navfolders" => {
            if let Some(l) = w.library_for_tests() {
                l.navigate("folders");
            }
        }
        "navfolder" => {
            if let Some(l) = w.library_for_tests() {
                l.navigate(arg);
            }
        }
        "find" => {
            // Yazısı `arg` olan ilk etiketin/düğmenin merkezini yüzey koordinatlarında yazar
            // (gerçek ekranda XTEST ile tıklamak için).
            fn find(w: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
                let hit = w.downcast_ref::<gtk::Label>().map(|l| l.label() == text).unwrap_or(false)
                    || w.downcast_ref::<gtk::Button>().and_then(|b| b.label()).map(|l| l == text).unwrap_or(false);
                if hit && w.is_drawable() {
                    return Some(w.clone());
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    if let Some(f) = find(&x, text) {
                        return Some(f);
                    }
                    c = x.next_sibling();
                }
                None
            }
            let win_obj = w.win_for_tests();
            let win = win_obj.upcast_ref::<gtk::Widget>();
            match find(win, arg).and_then(|t| t.compute_bounds(win)) {
                Some(b) => {
                    let (ox, oy) = w.win_for_tests().surface_transform();
                    println!(
                        "[selftest] konum {arg}: {:.0} {:.0}",
                        ox + (b.x() + b.width() / 2.0) as f64,
                        oy + (b.y() + b.height() / 2.0) as f64
                    );
                }
                None => println!("[selftest] konum {arg}: yok"),
            }
        }
        "dialogwatch" => {
            // `arg` ms boyunca açık diyalog sayısını izler, her değişimi zamanıyla yazar.
            fn ids(w: &gtk::Widget, out: &mut Vec<String>) {
                if w.is::<adw::AlertDialog>() {
                    out.push(format!("{:p}", w.id()));
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    ids(&x, out);
                    c = x.next_sibling();
                }
            }
            let win = w.win_for_tests().clone();
            let start = Instant::now();
            let limit = Duration::from_millis(arg.parse().unwrap_or(1500));
            let last = RefCell::new(None::<Vec<String>>);
            glib::timeout_add_local(Duration::from_millis(5), move || {
                let mut now = Vec::new();
                ids(win.upcast_ref(), &mut now);
                if last.borrow().as_ref() != Some(&now) {
                    println!("[selftest] izleme {:4} ms: {:?}", start.elapsed().as_millis(), now);
                    *last.borrow_mut() = Some(now);
                }
                if start.elapsed() >= limit { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
        }
        "dialog" => {
            // Açık diyaloğun başlığı (diyaloglar pencere içeriğinin dışında çizildiği için görüntüye girmez).
            let heading = w.win_for_tests().visible_dialog().and_downcast::<adw::AlertDialog>().map(|d| d.heading());
            fn count(w: &gtk::Widget) -> usize {
                let mut n = usize::from(w.is::<adw::AlertDialog>());
                let mut c = w.first_child();
                while let Some(x) = c {
                    n += count(&x);
                    c = x.next_sibling();
                }
                n
            }
            println!(
                "[selftest] diyalog: {} (açık diyalog sayısı: {})",
                heading.unwrap_or_else(|| "yok".into()),
                count(w.win_for_tests().upcast_ref())
            );
            if arg == "close" {
                if let Some(d) = w.win_for_tests().visible_dialog() {
                    adw::Dialog::from_widget(d).dismiss();
                }
            }
        }
        "library" => {
            w.win_for_tests().run_action("library", None);
        }
        "fullscreen" => {
            w.win_for_tests().run_action("fullscreen", None);
        }
        "viewmenu" => {
            // viewmenu x y: görüntüleyicide o noktaya sağ tık.
            let mut p = arg.split_whitespace().map(|s| s.parse::<f64>().unwrap_or(100.0));
            let (x, y) = (p.next().unwrap_or(100.0), p.next().unwrap_or(100.0));
            println!("[selftest] görüntüleyici menüsü {}", w.view_menu(x, y));
        }
        "unselect" => v.clear_selection(),
        "viewpos" => {
            let b = v.compute_bounds(&w.win_for_tests()).map(|r| (r.x(), r.y(), r.width(), r.height()));
            println!("[selftest] görüntüleyici pencerede: {b:?}");
        }
        "drag" => {
            // drag x y dx dy: sol tuşla sürükleme (seçim ya da el ile kaydırma).
            let p: Vec<f64> = arg.split_whitespace().map(|s| s.parse().unwrap_or(0.0)).collect();
            println!("[selftest] sürükleme: {}", v.drag_for_tests(p[0], p[1], p[2], p[3]));
        }
        "dragprobe" => {
            // Kelime üstünden, kelime arasından ve metinsiz yerden sürükler.
            for (name, p) in ["kelime", "kelime arası", "metinsiz"].iter().zip(v.probe_for_tests()) {
                match p {
                    Some((x, y)) => {
                        v.clear_selection();
                        println!("[selftest] {name} ({x:.0},{y:.0}): {}", v.drag_for_tests(x, y, 150.0, 40.0));
                    }
                    None => println!("[selftest] {name}: nokta bulunamadı"),
                }
            }
        }
        "tabopen" => {
            // Dosyayı uygulamadan açılmış gibi (en son kullanılan pencerede) açar.
            if let Some(app) = w.win_for_tests().application() {
                crate::app::open_in_window(&app, arg);
            }
        }
        "tabs" => {
            for (k, s) in crate::app::shells_for_tests().iter().enumerate() {
                println!("[selftest] pencere {k}: {}", s.tabs_for_tests());
            }
        }
        "tabwin" => {
            if let Some(s) = crate::app::shells_for_tests().first() {
                s.move_current_for_tests();
            }
        }
        "newwin" => {
            if let Some(app) = w.win_for_tests().application() {
                app.activate_action("new-window", None);
            }
        }
        "newtab" => {
            if let Some(s) = crate::app::shells_for_tests().first() {
                s.0.win.run_action("new-tab", None);
            }
        }
        "closetab" => {
            if let Some(s) = crate::app::shells_for_tests().first() {
                s.0.win.run_action("close", None);
            }
        }
        "presentwin" => {
            // presentwin N: N. pencereyi (tabs listesindeki sırayla) öne getirir.
            if let Some(s) = crate::app::shells_for_tests().get(arg.parse::<usize>().unwrap_or(0)) {
                s.present();
                crate::app::shell_activated(s);
            }
        }
        "findsel" => w.win_for_tests().run_action("find-selection", None),
        "select" => {
            v.select_all_page();
            println!("[selftest] seçim: {:?}", v.selected_text().chars().take(60).collect::<String>());
        }
        "engine" => {
            // Başlık çubuğundaki motor geçişine tıklamakla aynı.
            w.win_for_tests().run_action("docx-engine", Some(&arg.to_variant()));
        }
        "scroll" => v.scroll_by(0.0, arg.parse().unwrap_or(400.0)),
        "middle" => {
            // middle start x y | pointer x y | run kare | stop
            let parts: Vec<&str> = arg.split_whitespace().collect();
            let num = |i: usize| parts.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            let cmd = parts.first().copied().unwrap_or("stop");
            let frames = if cmd == "run" { num(1) as u32 } else { 0 };
            v.middle_scroll_for_tests(cmd, num(1), num(2), frames);
            println!("[selftest] orta tuş: {}", v.middle_scroll_state_for_tests());
        }
        "trim" => unsafe {
            libc::malloc_trim(0);
        },
        "mem" => println!("[selftest] {:6.2}s {}", t0.elapsed().as_secs_f64(), mem()),
        "scrolltest" => {
            // 2 saniye boyunca her karede kaydır; çizilen kare sayısından FPS hesapla.
            let start = Instant::now();
            let frames = std::rc::Rc::new(std::cell::Cell::new(0u32));
            let f2 = frames.clone();
            v.add_tick_callback(move |view, _| {
                f2.set(f2.get() + 1);
                crate::view::PdfView::from_widget(view.clone()).scroll_by(0.0, 24.0);
                if start.elapsed() >= Duration::from_secs(2) {
                    println!("[selftest] kaydırma: {} kare / 2 sn = {:.0} FPS", f2.get(), f2.get() as f64 / 2.0);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
            delay = 2300;
        }
        "smaps" => {
            // Bellek bölgelerini ada göre toplayıp en büyükleri yazdır.
            let text = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
            let mut totals: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
            let mut name = String::new();
            for line in text.lines() {
                let first = line.split_whitespace().next().unwrap_or("");
                if first.contains('-') && first.chars().next().map(|c| c.is_ascii_hexdigit()).unwrap_or(false) {
                    name = line.split_whitespace().nth(5).unwrap_or("[anon]").to_string();
                } else if let Some(v) = line.strip_prefix("Pss:") {
                    *totals.entry(name.clone()).or_default() += v.split_whitespace().next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                }
            }
            let mut v: Vec<_> = totals.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            for (n, kb) in v.iter().take(10) {
                println!("[selftest]   {:>7} KB  {n}", kb);
            }
        }
        "log" => println!(
            "[selftest] {:6.2}s {} | sayfa {}/{} | zoom %{:.0} | arama {} | içindekiler {} | motor {} | ilerleme %{:.0}",
            t0.elapsed().as_secs_f64(),
            arg,
            v.current_page() + 1,
            v.n_pages(),
            v.zoom_percent(),
            v.hit_count(),
            w.toc_len_for_tests(),
            w.engine_for_tests().unwrap_or("-"),
            v.progress().unwrap_or(0.0) * 100.0
        ),
        "close" => {
            // Son pencereyi kullanıcı gibi kapat: uygulama kendiliğinden çıkmalı.
            w.win_for_tests().close();
            return;
        }
        "nextdoc" => w.win_for_tests().run_action("next-doc", None),
        "prevdoc" => w.win_for_tests().run_action("prev-doc", None),
        "edgenav" => w.reveal_edge_nav_for_tests(arg.contains("left"), arg.contains("right")),
        "docnav" => println!("[selftest] docnav: {} | {}", crate::library::display_name(&w.path_for_tests()), w.doc_nav_for_tests()),
        "libopen" => {
            // Kitaplıktaki görünür listeden N. (0-tabanlı) belgeyi tıklanmış gibi açar.
            let idx: usize = arg.parse().unwrap_or(0);
            if let Some(l) = w.library_for_tests() {
                l.open_visible_for_tests(idx);
            }
        }
        "quit" => {
            if let Some(app) = w.win_for_tests().application() {
                app.quit();
            }
            return;
        }
        other => println!("[selftest] bilinmeyen komut: {other}"),
    }
    glib::timeout_add_local_once(Duration::from_millis(delay), move || step(w, lines, i + 1, t0));
}
