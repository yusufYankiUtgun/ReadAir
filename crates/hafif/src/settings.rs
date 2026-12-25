//! Masaüstü ayarları: XSETTINGS (yazı tipi, tema, ölçek), yoksa dconf; renk düzeni her zaman dconf'tan.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::glib::Signal;
use crate::widget::{restyle_all, THEME};
use crate::x11::try_x;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorScheme {
    Default,
    ForceLight,
    ForceDark,
}

struct Desk {
    scale: Cell<i32>,
    anim: Cell<bool>,
    dpi: Cell<i32>,
    font: RefCell<String>,
    theme: RefCell<String>,
    yaru: Cell<bool>,
    system_dark: Cell<bool>,
    scheme: Cell<ColorScheme>,
    dark: Cell<bool>,
    blink: Cell<bool>,
    /// Başlık çubuğu düğme düzeni: `sol:sağ`.
    buttons: RefCell<String>,
    changed: Signal<dyn Fn()>,
    owner: Cell<u32>,
    watch: RefCell<Option<crate::gio::FileMonitor>>,
}
thread_local! {
    static DESK: Desk = Desk {
        scale: Cell::new(1),
        anim: Cell::new(true),
        dpi: Cell::new(96 * 1024),
        font: RefCell::new("Ubuntu Sans 11".into()),
        theme: RefCell::new("Yaru".into()),
        yaru: Cell::new(true),
        system_dark: Cell::new(false),
        scheme: Cell::new(ColorScheme::Default),
        dark: Cell::new(false),
        blink: Cell::new(true),
        buttons: RefCell::new("menu:minimize,maximize,close".into()),
        changed: Signal::default(),
        owner: Cell::new(0),
        watch: RefCell::new(None),
    };
}

pub fn scale() -> i32 {
    DESK.with(|d| d.scale.get())
}
pub fn animations() -> bool {
    DESK.with(|d| d.anim.get())
}
/// Başlık çubuğunun iki yanındaki pencere düğmeleri.
pub fn window_buttons(end: bool) -> Vec<String> {
    DESK.with(|d| {
        let b = d.buttons.borrow();
        let (l, r) = b.split_once(':').unwrap_or(("", &b));
        (if end { r } else { l }).split(',').map(|s| s.trim().to_string()).filter(|s| matches!(s.as_str(), "minimize" | "maximize" | "close")).collect()
    })
}
pub fn cursor_blink() -> bool {
    DESK.with(|d| d.blink.get())
}

pub(crate) fn yaru_icons() -> bool {
    DESK.with(|d| d.yaru.get())
}

enum V {
    Int(i32),
    Str(String),
}
fn parse_xsettings(d: &[u8]) -> Option<HashMap<String, V>> {
    let le = d.first()? == &0;
    let u32_ = |i: usize| -> Option<u32> {
        let b: [u8; 4] = d.get(i..i + 4)?.try_into().ok()?;
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    let u16_ = |i: usize| -> Option<usize> {
        let b: [u8; 2] = d.get(i..i + 2)?.try_into().ok()?;
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as usize)
    };
    let n = u32_(8)?;
    let mut m = HashMap::new();
    let mut i = 12;
    for _ in 0..n {
        let ty = *d.get(i)?;
        let nl = u16_(i + 2)?;
        let name = String::from_utf8_lossy(d.get(i + 4..i + 4 + nl)?).to_string();
        i += 4 + nl.next_multiple_of(4) + 4;
        match ty {
            0 => {
                m.insert(name, V::Int(u32_(i)? as i32));
                i += 4;
            }
            1 => {
                let l = u32_(i)? as usize;
                m.insert(name, V::Str(String::from_utf8_lossy(d.get(i + 4..i + 4 + l)?).to_string()));
                i += 4 + l.next_multiple_of(4);
            }
            _ => i += 8,
        }
    }
    Some(m)
}

/// dconf veritabanındaki (GVDB) bir metin değeri.
fn dconf(db: &[u8], key: &str) -> Option<String> {
    let u = |i: usize| -> Option<u32> { Some(u32::from_le_bytes(db.get(i..i + 4)?.try_into().ok()?)) };
    if db.get(..8)? != b"GVariant" {
        return None;
    }
    let (start, end) = (u(16)? as usize, u(20)? as usize);
    let bloom = (u(start)? & 0x07ff_ffff) as usize;
    let buckets = u(start + 4)? as usize;
    let items = start + 8 + bloom * 4 + buckets * 4;
    let hash = key.bytes().fold(5381u32, |h, b| h.wrapping_mul(33).wrapping_add(b as i8 as i32 as u32));
    let mut i = items;
    while i + 24 <= end {
        if u(i)? == hash && *db.get(i + 14)? == b'v' {
            let v = db.get(u(i + 16)? as usize..u(i + 20)? as usize)?;
            // Metin: veri, NUL, NUL, "s"
            let s = v.split(|b| *b == 0).next()?;
            return (v.last() == Some(&b's')).then(|| String::from_utf8_lossy(s).to_string());
        }
        i += 24;
    }
    None
}

/// İlk açılışta ve ayar değişince çağrılır.
pub fn load() {
    let mut xs = HashMap::new();
    if let Some(x) = try_x() {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt, EventMask};
        let o = x.conn.get_selection_owner(x.a._XSETTINGS_S0).ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.owner);
        if o != 0 {
            if DESK.with(|d| d.owner.replace(o)) != o {
                let _ = x.conn.change_window_attributes(o, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY));
            }
            xs = parse_xsettings(&x.get8(o, x.a._XSETTINGS_SETTINGS)).unwrap_or_default();
            let _ = x.conn.flush();
        }
    }
    let path = crate::glib::user_config_dir().join("dconf").join("user");
    let db = std::fs::read(&path).unwrap_or_default();
    let dc = |k: &str| dconf(&db, &format!("/org/gnome/desktop/interface/{k}"));
    let int = |k: &str| if let Some(V::Int(i)) = xs.get(k) { Some(*i) } else { None };
    let st = |k: &str| if let Some(V::Str(s)) = xs.get(k) { Some(s.clone()) } else { None };
    DESK.with(|d| {
        d.scale.set(std::env::var("GDK_SCALE").ok().and_then(|s| s.parse().ok()).or(int("Gdk/WindowScalingFactor")).unwrap_or(1).clamp(1, 4));
        d.anim.set(int("Gtk/EnableAnimations").unwrap_or(1) != 0);
        d.blink.set(int("Net/CursorBlink").unwrap_or(1) != 0);
        d.dpi.set(int("Gdk/UnscaledDPI").or(int("Xft/DPI")).filter(|v| *v > 0).unwrap_or(96 * 1024));
        *d.font.borrow_mut() = st("Gtk/FontName").or_else(|| dc("font-name")).unwrap_or_else(|| "Ubuntu Sans 11".into());
        *d.buttons.borrow_mut() = st("Gtk/DecorationLayout").unwrap_or_else(|| "menu:minimize,maximize,close".into());
        *d.theme.borrow_mut() = st("Net/ThemeName").or_else(|| dc("gtk-theme")).unwrap_or_else(|| "Yaru".into());
        let icons = st("Net/IconThemeName").or_else(|| dc("icon-theme")).is_none_or(|n| n.starts_with("Yaru"));
        if d.yaru.replace(icons) != icons {
            crate::icons::forget();
        }
        d.system_dark.set(dc("color-scheme").as_deref() == Some("prefer-dark"));
        if d.watch.borrow().is_none() {
            if let Ok(m) = crate::gio::File::for_path(&path).monitor_file(crate::gio::FileMonitorFlags::WATCH_MOVES, None) {
                m.connect_changed(|_, _, _, _| {
                    crate::glib::timeout_add_local_once(std::time::Duration::from_millis(60), load);
                });
                *d.watch.borrow_mut() = Some(m);
            }
        }
    });
    apply();
}

fn apply() {
    let changed = DESK.with(|d| {
        let dark = match d.scheme.get() {
            ColorScheme::Default => d.system_dark.get(),
            ColorScheme::ForceDark => true,
            ColorScheme::ForceLight => false,
        };
        let f = d.font.borrow().clone();
        // "Ubuntu Sans 11", "Cantarell Bold 11"
        let (name, size) = f.rsplit_once(' ').and_then(|(n, s)| Some((n.to_string(), s.parse::<f32>().ok()?))).unwrap_or((f.clone(), 11.0));
        crate::text::set_ui_family(name.trim_end_matches([',', ' ']));
        THEME.with(|t| {
            let mut t = t.borrow_mut();
            t.font.size = size * (d.dpi.get() as f32 / 1024.0) / 72.0;
            let c = crate::colors::defs(&d.theme.borrow(), dark);
            t.sheet.set_colors(&c, 201);
        });
        d.dark.replace(dark) != dark
    });
    restyle_all();
    if changed {
        for f in DESK.with(|d| d.changed.list()) {
            f();
        }
    }
}
pub(crate) fn property_changed(win: u32, atom: u32) {
    if let Some(x) = try_x() {
        if win == DESK.with(|d| d.owner.get()) && atom == x.a._XSETTINGS_SETTINGS {
            load();
        }
    }
}

/// adw::StyleManager karşılığı.
pub struct StyleManager;
impl StyleManager {
    pub fn default() -> StyleManager {
        StyleManager
    }
    pub fn is_dark(&self) -> bool {
        DESK.with(|d| d.dark.get())
    }
    pub fn set_color_scheme(&self, s: ColorScheme) {
        if DESK.with(|d| d.scheme.replace(s)) != s {
            apply();
        }
    }
    pub fn connect_dark_notify<F: Fn(&StyleManager) + 'static>(&self, f: F) {
        DESK.with(|d| d.changed.add(Rc::new(move || f(&StyleManager))));
    }
}

/// gtk::Settings karşılığı.
pub struct Settings;
impl Settings {
    pub fn default() -> Option<Settings> {
        Some(Settings)
    }
    pub fn is_gtk_enable_animations(&self) -> bool {
        animations()
    }
    pub fn set_gtk_enable_animations(&self, on: bool) {
        DESK.with(|d| d.anim.set(on));
    }
    pub fn gtk_xft_dpi(&self) -> i32 {
        DESK.with(|d| d.dpi.get())
    }
    pub fn set_gtk_xft_dpi(&self, v: i32) {
        DESK.with(|d| d.dpi.set(v));
        apply();
    }
}
pub(crate) fn drop_all() {
    DESK.with(|d| {
        d.changed.clear();
        d.watch.borrow_mut().take();
    });
}
