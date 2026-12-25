//! Üst düzey pencere: çerçeve (gölge, köşe), pencere yöneticisi özellikleri, içerik ve diyaloglar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use x11rb::connection::Connection;
use x11rb::properties::{WmHints, WmSizeHints};
use x11rb::protocol::sync::{ConnectionExt as _, Int64};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, EventMask, InputFocus};

use crate::app::Application;
use crate::builder::Builder;
use crate::gio::{SimpleAction, SimpleActionGroup};
use crate::glib::{self, Propagation, Signal};
use crate::surface::{Kind, Surface};
use crate::widget::{Class, Imp, KeyEvent, Orientation, WeakRef, Widget};
use crate::{connect_notify, widget_class, Overflow};

/// Gölge payı (üst, sağ, alt, sol): libadwaita penceresininkiyle aynı.
const SHADOW: [i32; 4] = [31, 37, 43, 37];
const TILED: [i32; 4] = [20; 4];

pub struct WindowData {
    surface: RefCell<Option<Rc<Surface>>>,
    content: RefCell<Option<Widget>>,
    /// Büyütülmemiş içerik boyutu.
    size: Cell<(i32, i32)>,
    title: RefCell<String>,
    max: Cell<bool>,
    full: Cell<bool>,
    tiled: Cell<bool>,
    closed: Cell<bool>,
    close: Signal<dyn Fn(&ApplicationWindow) -> Propagation>,
    actions: SimpleActionGroup,
    app: RefCell<Option<Application>>,
    /// Açık diyaloglar; en üstteki sonda.
    pub(crate) dialogs: RefCell<Vec<Widget>>,
    help: RefCell<Option<Rc<dyn Fn(&Widget)>>>,
}
widget_class!(Window, WindowData, Widget);
widget_class!(ApplicationWindow, WindowData, Window, Widget);
connect_notify!(ApplicationWindow {
    connect_is_active_notify => "is-active";
    connect_fullscreened_notify => "fullscreened";
    connect_maximized_notify => "maximized";
});

impl Imp for WindowData {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        crate::widget::bin_measure(w, o, f)
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        // Sekme kısayolları (odak hiçbir yerde değilken de çalışır).
        crate::adw::tab_key(w, e)
    }
    fn dispose(&self, _w: &Widget) {
        self.close.clear();
        self.actions.clear();
        *self.help.borrow_mut() = None;
        *self.app.borrow_mut() = None;
    }
}

/// `Widget::set_visible` pencerede çağrıldı.
pub(crate) fn visibility(w: &Widget, on: bool) {
    let s = w.data::<WindowData>().surface.borrow().clone();
    if let Some(s) = s {
        if on { s.map() } else { s.unmap() }
    }
}

impl Window {
    pub fn set_default_icon_name(_n: &str) {}
    fn margins(&self) -> [i32; 4] {
        let d = self.d();
        if d.max.get() || d.full.get() {
            [0; 4]
        } else if d.tiled.get() {
            TILED
        } else {
            SHADOW
        }
    }
    pub(crate) fn xid(&self) -> u32 {
        self.d().surface.borrow().as_ref().map_or(0, |s| s.win)
    }
    fn realize(&self) -> Rc<Surface> {
        let d = self.d();
        if let Some(s) = d.surface.borrow().as_ref() {
            return s.clone();
        }
        let m = self.margins();
        let (w, h) = d.size.get();
        let s = Surface::new(self, Kind::Toplevel, w + m[1] + m[3], h + m[0] + m[2], m);
        *d.surface.borrow_mut() = Some(s.clone());
        let x = crate::x11::x();
        let a = &x.a;
        let id = glib::prgname();
        let class = format!("{id}\0{id}\0");
        x.prop8(s.win, u32::from(AtomEnum::WM_CLASS), AtomEnum::STRING, class.as_bytes());
        x.prop8(s.win, a._GTK_APPLICATION_ID, a.UTF8_STRING, id.as_bytes());
        if let Some(icon) = crate::icons::window_icon() {
            x.prop32(s.win, a._NET_WM_ICON, AtomEnum::CARDINAL, &icon);
        }
        x.prop32(s.win, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW, a._NET_WM_PING, a._NET_WM_SYNC_REQUEST]);
        x.prop32(s.win, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[a._NET_WM_WINDOW_TYPE_NORMAL]);
        x.prop32(s.win, a._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()]);
        x.prop32(s.win, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0]);
        x.prop32(s.win, a.XdndAware, AtomEnum::ATOM, &[5]);
        let mut host = [0u8; 256];
        unsafe { libc::gethostname(host.as_mut_ptr().cast(), 255) };
        let n = host.iter().position(|b| *b == 0).unwrap_or(0);
        x.prop8(s.win, a.WM_CLIENT_MACHINE, AtomEnum::STRING, &host[..n]);
        let hints = WmHints { input: Some(true), initial_state: Some(x11rb::properties::WmHintsState::Normal), ..Default::default() };
        let _ = hints.set(&*x.conn, s.win);
        if x.has_sync {
            if let Ok(c) = x.conn.generate_id() {
                let _ = x.conn.sync_create_counter(c, Int64 { hi: 0, lo: 0 });
                x.prop32(s.win, a._NET_WM_SYNC_REQUEST_COUNTER, AtomEnum::CARDINAL, &[c]);
                s.sync.set((c, None));
            }
        }
        crate::app::startup_id(s.win);
        self.write_title();
        self.frame();
        if d.max.get() {
            s.wm_state(true, a._NET_WM_STATE_MAXIMIZED_VERT, a._NET_WM_STATE_MAXIMIZED_HORZ);
        }
        if d.full.get() {
            s.wm_state(true, a._NET_WM_STATE_FULLSCREEN, 0);
        }
        let w = self.downgrade();
        *s.on_close.borrow_mut() = Some(Rc::new(move || {
            if let Some(w) = w.upgrade() {
                w.close();
            }
        }));
        let w = self.downgrade();
        *s.on_state.borrow_mut() = Some(Rc::new(move || {
            if let Some(w) = w.upgrade() {
                w.sync_state();
            }
        }));
        let w = self.downgrade();
        *s.on_size.borrow_mut() = Some(Rc::new(move || {
            if let Some(w) = w.upgrade() {
                w.note_size();
            }
        }));
        let w = self.downgrade();
        *s.on_key.borrow_mut() = Some(Rc::new(move |e| w.upgrade().is_some_and(|w| crate::app::accel_key(&w, e))));
        s
    }
    fn write_title(&self) {
        if let Some(s) = self.d().surface.borrow().as_ref() {
            let x = crate::x11::x();
            let t = self.d().title.borrow();
            x.prop8(s.win, x.a._NET_WM_NAME, x.a.UTF8_STRING, t.as_bytes());
            x.prop8(s.win, u32::from(AtomEnum::WM_NAME), x.a.UTF8_STRING, t.as_bytes());
            let _ = x.conn.flush();
        }
    }
    /// Gölge payını ve boyut sınırlarını pencere yöneticisine bildirir.
    fn frame(&self) {
        let d = self.d();
        let Some(s) = d.surface.borrow().clone() else { return };
        let (x, k) = (crate::x11::x(), crate::settings::scale());
        let m = self.margins();
        s.margin.set(m);
        x.prop32(s.win, x.a._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL, &[m[3], m[1], m[0], m[2]].map(|v| (v * k) as u32));
        let h = WmSizeHints { min_size: Some(((360 + m[1] + m[3]) * k, (240 + m[0] + m[2]) * k)), ..Default::default() };
        let _ = h.set_normal_hints(&*x.conn, s.win);
        s.set_input_region();
        let special = m == [0; 4];
        self.set_overflow(if special { Overflow::Visible } else { Overflow::Hidden });
        self.toggle_class("maximized", d.max.get());
        self.toggle_class("fullscreen", d.full.get());
        self.toggle_class("tiled", d.tiled.get() && !special);
        self.queue_resize();
        s.damage_all();
        let _ = x.conn.flush();
    }
    /// Pencere yöneticisinin durumunu (büyütülmüş, tam ekran, kenara yaslı, etkin) okur.
    fn sync_state(&self) {
        let d = self.d();
        let Some(s) = d.surface.borrow().clone() else { return };
        let x = crate::x11::x();
        let v = x.get32(s.win, x.a._NET_WM_STATE);
        let max = v.contains(&x.a._NET_WM_STATE_MAXIMIZED_HORZ) && v.contains(&x.a._NET_WM_STATE_MAXIMIZED_VERT);
        let full = v.contains(&x.a._NET_WM_STATE_FULLSCREEN);
        // Bitler: üst, sağ, alt, sol için (yaslı, boyutlanabilir).
        let tiled = x.get32(s.win, x.a._GTK_EDGE_CONSTRAINTS).first().is_some_and(|c| c & 0b0101_0101 != 0);
        let (m, f, t) = (d.max.replace(max), d.full.replace(full), d.tiled.replace(tiled));
        if (m, f, t) != (max, full, tiled) {
            self.frame();
        }
        if m != max {
            self.notify("maximized");
        }
        if f != full {
            self.notify("fullscreened");
        }
        self.notify("is-active");
    }
    fn note_size(&self) {
        let d = self.d();
        if d.max.get() || d.full.get() || d.tiled.get() {
            return;
        }
        if let Some(s) = d.surface.borrow().as_ref() {
            let (m, (w, h)) = (s.margin.get(), s.size());
            // Durum değişimi henüz bildirilmemiş olabilir: büyütülmüş boyut saklanmaz.
            let x = crate::x11::x();
            let v = x.get32(s.win, x.a._NET_WM_STATE);
            if v.contains(&x.a._NET_WM_STATE_MAXIMIZED_HORZ) || v.contains(&x.a._NET_WM_STATE_FULLSCREEN) {
                return;
            }
            d.size.set(((w - m[1] - m[3]).max(1), (h - m[0] - m[2]).max(1)));
        }
    }
    pub fn set_title(&self, t: Option<&str>) {
        let t = t.unwrap_or("");
        if *self.d().title.borrow() != t {
            *self.d().title.borrow_mut() = t.to_string();
            self.write_title();
            self.notify("title");
        }
    }
    pub fn title(&self) -> String {
        self.d().title.borrow().clone()
    }
    pub fn set_default_size(&self, w: i32, h: i32) {
        self.d().size.set((w.max(200), h.max(150)));
        if let Some(s) = self.d().surface.borrow().as_ref() {
            let m = s.margin.get();
            s.resize(w + m[1] + m[3], h + m[0] + m[2]);
        }
    }
    pub fn default_size(&self) -> (i32, i32) {
        self.d().size.get()
    }
    fn wm(&self, on: bool, a: u32, b: u32) {
        if let Some(s) = self.d().surface.borrow().as_ref() {
            s.wm_state(on, a, b);
        }
    }
    pub fn maximize(&self) {
        let a = crate::x11::x();
        if self.d().surface.borrow().is_none() {
            self.d().max.set(true);
        }
        self.wm(true, a.a._NET_WM_STATE_MAXIMIZED_VERT, a.a._NET_WM_STATE_MAXIMIZED_HORZ);
    }
    pub fn unmaximize(&self) {
        let a = crate::x11::x();
        self.wm(false, a.a._NET_WM_STATE_MAXIMIZED_VERT, a.a._NET_WM_STATE_MAXIMIZED_HORZ);
    }
    pub fn fullscreen(&self) {
        if self.d().surface.borrow().is_none() {
            self.d().full.set(true);
        }
        self.wm(true, crate::x11::x().a._NET_WM_STATE_FULLSCREEN, 0);
    }
    pub fn unfullscreen(&self) {
        self.wm(false, crate::x11::x().a._NET_WM_STATE_FULLSCREEN, 0);
    }
    pub fn minimize(&self) {
        let x = crate::x11::x();
        x.client_message(x.root, self.xid(), x.a.WM_CHANGE_STATE, [3, 0, 0, 0, 0], EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
        let _ = x.conn.flush();
    }
    pub fn is_maximized(&self) -> bool {
        self.d().max.get()
    }
    pub fn is_fullscreen(&self) -> bool {
        self.d().full.get()
    }
    pub fn is_active(&self) -> bool {
        self.d().surface.borrow().as_ref().is_some_and(|s| s.active.get())
    }
    pub(crate) fn toggle_maximized(&self) {
        if self.is_maximized() { self.unmaximize() } else { self.maximize() }
    }
    /// Pencereyi gösterir ya da öne getirir.
    pub fn present(&self) {
        if self.d().closed.get() {
            return;
        }
        let s = self.realize();
        let x = crate::x11::x();
        if s.is_mapped() {
            let t = crate::app::present_time();
            x.client_message(x.root, s.win, x.a._NET_ACTIVE_WINDOW, [1, t, 0, 0, 0], EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
            // Pencere yöneticisi yoksa (test ekranı) odak doğrudan verilir.
            if !crate::app::has_wm() {
                let _ = x.conn.set_input_focus(InputFocus::PARENT, s.win, x11rb::CURRENT_TIME);
            }
            let _ = x.conn.flush();
            return;
        }
        self.0.set_visible(true);
        s.map();
        if s.focus().is_none() {
            s.move_focus(false);
            s.focus_visible.set(false);
            if let Some(f) = s.focus() {
                f.set_state(crate::css::st::FOCUS_VISIBLE, false);
            }
        }
        if !crate::app::has_wm() {
            let _ = x.conn.get_input_focus().ok().and_then(|c| c.reply().ok());
            let _ = x.conn.set_input_focus(InputFocus::PARENT, s.win, x11rb::CURRENT_TIME);
            let _ = x.conn.flush();
        }
    }
    /// Kapatma isteği: işleyiciler durdurmazsa pencere yok edilir.
    pub fn close(&self) {
        let d = self.d();
        if d.closed.get() {
            return;
        }
        let me = ApplicationWindow::from_widget(self.as_ref().clone());
        for f in d.close.list() {
            if f(&me) == Propagation::Stop {
                return;
            }
        }
        self.destroy();
    }
    pub fn destroy(&self) {
        let d = self.d();
        if d.closed.replace(true) {
            return;
        }
        while let Some(p) = crate::surface::open_popup() {
            let f = p.on_close.borrow().clone();
            match f {
                Some(f) => f(),
                None => break,
            }
        }
        let keep = self.as_ref().clone();
        let s = d.surface.borrow_mut().take();
        self.as_ref().dispose_tree();
        if let Some(c) = d.content.borrow_mut().take() {
            c.unparent();
        }
        d.dialogs.borrow_mut().clear();
        for k in self.kids() {
            k.unparent();
        }
        if let Some(s) = s {
            s.destroy();
        }
        if let Some(a) = Application::current() {
            a.forget(&keep);
        }
        crate::surface::trim_soon();
    }
    pub fn set_content(&self, c: Option<&impl Class>) {
        if let Some(o) = self.d().content.borrow_mut().take() {
            o.unparent();
        }
        if let Some(c) = c {
            self.insert_kid(c.as_ref(), Some(0));
            *self.d().content.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    pub fn content(&self) -> Option<Widget> {
        self.d().content.borrow().clone()
    }
    pub fn visible_dialog(&self) -> Option<Widget> {
        self.d().dialogs.borrow().last().cloned()
    }
    pub fn application(&self) -> Option<Application> {
        self.d().app.borrow().clone()
    }
    pub fn add_action(&self, a: &SimpleAction) {
        self.d().actions.add_action(a);
    }
    pub fn lookup_action(&self, n: &str) -> Option<SimpleAction> {
        self.d().actions.lookup_action(n)
    }
    /// Penceredeki `win.` eylemi (yoksa sessizce geçilir).
    pub fn run_action(&self, n: &str, p: Option<&glib::Variant>) {
        self.d().actions.activate_action(n, p);
    }
    /// Klavye kısayolları penceresini açan işlev (`win.show-help-overlay`).
    pub fn set_help_overlay(&self, f: impl Fn(&Widget) + 'static) {
        *self.d().help.borrow_mut() = Some(Rc::new(f));
        let a = SimpleAction::new("show-help-overlay", None);
        let w = self.downgrade();
        a.connect_activate(move |_, _| {
            if let Some(w) = w.upgrade() {
                let f = w.d().help.borrow().clone();
                if let Some(f) = f {
                    f(&w);
                }
            }
        });
        self.add_action(&a);
    }
    /// Yüzeyin içerik başlangıcı (gölge payı).
    pub fn surface_transform(&self) -> (f64, f64) {
        let m = self.margins();
        (m[3] as f64, m[0] as f64)
    }
}
impl ApplicationWindow {
    pub fn new(app: &Application) -> Self {
        let d = WindowData {
            surface: RefCell::new(None),
            content: RefCell::new(None),
            size: Cell::new((900, 700)),
            title: RefCell::default(),
            max: Cell::new(false),
            full: Cell::new(false),
            tiled: Cell::new(false),
            closed: Cell::new(false),
            close: Signal::default(),
            actions: SimpleActionGroup::new(),
            app: RefCell::new(Some(app.clone())),
            dialogs: RefCell::default(),
            help: RefCell::new(None),
        };
        let g = d.actions.clone();
        let w = Widget::create(&["ApplicationWindow", "Window", "Widget"], "window", Box::new(d), vec![]);
        w.add_css_class("background");
        w.add_css_class("csd");
        w.insert_action_group("win", Some(&g));
        let w = ApplicationWindow::from_widget(w);
        w.set_overflow(Overflow::Hidden);
        app.adopt(&w);
        w
    }
    pub fn builder(app: &Application) -> Builder<ApplicationWindow> {
        Builder(ApplicationWindow::new(app))
    }
    pub fn connect_close_request<F: Fn(&ApplicationWindow) -> Propagation + 'static>(&self, f: F) {
        self.d().close.add(Rc::new(f));
    }
}
#[allow(dead_code)]
pub(crate) type WeakWindow = WeakRef<Window>;
