//! Yüzey = bir X penceresi: kare döngüsü, kirli alan, girdi dağıtımı, odak, sürükle-bırak.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::present::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::sync::ConnectionExt as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::{CURRENT_TIME, NONE};

use crate::css::st;
use crate::gdk::DragAction;
use crate::gfx::{IRect, Rect};
use crate::glib::{self, ControlFlow, Value};
use crate::input::{Ctrl, DragSource, DropTarget, PropagationPhase};
use crate::paint::Painter;
use crate::widget::{FrameClock, KeyEvent, PickFlags, Press, ScrollEvent, TickCallbackId, WeakRef, Widget};
use crate::x11::{try_x, x, X};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Toplevel,
    Popup,
    /// Girdi almayan küçük pencere (ipucu, sürükleme simgesi).
    Passive,
}

enum Handler {
    Own(Widget),
    Ctrl(Widget, Ctrl),
}
impl Handler {
    fn widget(&self) -> &Widget {
        match self {
            Handler::Own(w) | Handler::Ctrl(w, _) => w,
        }
    }
}
struct Seq {
    button: u32,
    n: i32,
    chain: Vec<Widget>,
    live: Vec<Rc<Handler>>,
}

pub struct Surface {
    pub win: u32,
    pub kind: Kind,
    root: Widget,
    /// Mantıksal boyut (gölge payı dahil).
    size: Cell<(i32, i32)>,
    /// Gölge payı: üst, sağ, alt, sol.
    pub margin: Cell<[i32; 4]>,
    /// İçeriğin yüzeydeki (kök penceredeki) yeri; ConfigureNotify ile güncellenir.
    pub pos: Cell<(i32, i32)>,
    mapped: Cell<bool>,
    dirty: RefCell<Vec<IRect>>,
    /// Bir sonraki karede ekrandaki görüntüsü kaydırılacak içerik.
    shift: RefCell<Option<Shift>>,
    /// En son ne zaman kaydırma ile çizildi.
    shifted: Cell<Option<Instant>>,
    layout: Cell<bool>,
    wait: Cell<Option<Instant>>,
    early: Cell<u8>,
    /// Bu ana kadar kare çizilmez (`hold`).
    hold: Cell<Option<Instant>>,
    serial: Cell<u32>,
    trans: RefCell<Vec<WeakRef<Widget>>>,
    focus: RefCell<Option<Widget>>,
    /// Pencere etkin değilken de hatırlanan odak.
    pub active: Cell<bool>,
    pub focus_visible: Cell<bool>,
    hover: RefCell<Vec<Widget>>,
    seq: RefCell<Option<Seq>>,
    last_click: Cell<(u32, i32, f64, f64, u32)>,
    pub pointer: Cell<(f64, f64)>,
    pub inside: Cell<bool>,
    mods: Cell<u32>,
    cursor: RefCell<String>,
    edge: Cell<u32>,
    pub sync: Cell<(u32, Option<i64>)>,
    dead_key: Cell<u32>,
    /// Kapatma isteği (WM_DELETE_WINDOW ya da dışarı tıklama).
    pub on_close: RefCell<Option<Rc<dyn Fn()>>>,
    pub on_state: RefCell<Option<Rc<dyn Fn()>>>,
    pub on_size: RefCell<Option<Rc<dyn Fn()>>>,
    pub on_key: RefCell<Option<Rc<dyn Fn(&KeyEvent) -> bool>>>,
    /// Yerleşimden hemen önce: içeriğine göre boyutlanan açılır pencereler için.
    pub on_layout: RefCell<Option<Rc<dyn Fn()>>>,
}

struct Shift {
    w: WeakRef<Widget>,
    dx: i32,
    dy: i32,
    /// İçerikle birlikte kaymayan, widget'ın kendi çizdiği parçalar.
    fixed: Vec<Rect>,
}
type Tick = (u64, WeakRef<Widget>, Rc<dyn Fn(&Widget, &FrameClock) -> ControlFlow>);
struct Dnd {
    source: DragSource,
    value: Value,
    icon: Option<Rc<Surface>>,
    hot: (i32, i32),
    over: Option<(DropTarget, Widget)>,
    action: DragAction,
    from: Weak<Surface>,
}
#[derive(Default)]
struct Xdnd {
    from: u32,
    files: Option<Value>,
    pos: (i32, i32),
    over: Option<(DropTarget, Widget)>,
    accept: bool,
    dropped: bool,
}

thread_local! {
    static SURFACES: RefCell<Vec<Rc<Surface>>> = const { RefCell::new(Vec::new()) };
    static TICKS: RefCell<Vec<Tick>> = const { RefCell::new(Vec::new()) };
    static NEXT_TICK: Cell<u64> = const { Cell::new(1) };
    static DND: RefCell<Option<Dnd>> = const { RefCell::new(None) };
    static XDND: RefCell<Xdnd> = RefCell::new(Xdnd::default());
    static LAST_PAINT: Cell<Option<Instant>> = const { Cell::new(None) };
    static FREE: Cell<bool> = const { Cell::new(false) };
    pub static POPUP_CLOSED: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn all() -> Vec<Rc<Surface>> {
    SURFACES.with(|s| s.borrow().clone())
}
fn by_window(w: u32) -> Option<Rc<Surface>> {
    SURFACES.with(|s| s.borrow().iter().find(|s| s.win == w).cloned())
}
/// En üstteki (en son açılan) girdi alan açılır pencere.
fn top_popup() -> Option<Rc<Surface>> {
    SURFACES.with(|s| s.borrow().iter().rev().find(|s| s.kind == Kind::Popup && s.mapped.get()).cloned())
}

pub fn add_tick(w: &Widget, f: Rc<dyn Fn(&Widget, &FrameClock) -> ControlFlow>) -> TickCallbackId {
    let id = NEXT_TICK.with(|n| n.replace(n.get() + 1));
    TICKS.with(|t| t.borrow_mut().push((id, WeakRef::new(w), f)));
    TickCallbackId(id)
}
pub fn remove_tick(id: u64) {
    let dead = TICKS.try_with(|t| {
        let mut t = t.borrow_mut();
        t.iter().position(|t| t.0 == id).map(|i| t.remove(i))
    });
    drop(dead);
}

/// Olay döngüsüne bağlanır.
pub fn start() {
    let Some(x) = try_x() else { return };
    use std::os::fd::AsRawFd;
    glib::add_fd(x.conn.stream().as_raw_fd(), Rc::new(|| {}));
    glib::set_frame_hook(Rc::new(frames), Rc::new(pump));
}

// ---------------------------------------------------------------- kareler

fn frames() -> Option<Duration> {
    let now = Instant::now();
    let mut next: Option<Duration> = None;
    let mut soon = |d: Duration| next = Some(next.map_or(d, |n: Duration| n.min(d)));
    for s in all() {
        if !s.mapped.get() {
            continue;
        }
        if let Some(t) = s.hold.get() {
            if now < t {
                soon(t - now);
                continue;
            }
            s.hold.set(None);
        }
        if let Some(t) = s.wait.get() {
            if now < t {
                if s.needs_frame() {
                    soon(t - now);
                }
                continue;
            }
            s.wait.set(None);
        }
        if s.needs_frame() {
            s.frame();
            if s.needs_frame() {
                soon(s.wait.get().map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now())));
            }
        }
    }
    // Bir saniye çizim yoksa tampon ve boş yığın sayfaları sisteme döner.
    if let Some(t) = LAST_PAINT.with(|l| l.get()) {
        let e = t.elapsed();
        if e >= Duration::from_millis(700) {
            LAST_PAINT.with(|l| l.set(None));
            x().free_buffer();
            trim();
        } else {
            soon(Duration::from_millis(700) - e);
        }
    }
    if FREE.with(|f| f.replace(false)) {
        trim();
    }
    next
}
fn trim() {
    unsafe { libc::malloc_trim(0) };
}
/// Büyük bir şey serbest bırakıldı; bir sonraki turda yığın sisteme döner.
pub fn trim_soon() {
    FREE.with(|f| f.set(true));
}

impl Surface {
    pub fn new(root: &Widget, kind: Kind, w: i32, h: i32, margin: [i32; 4]) -> Rc<Surface> {
        let x = x();
        let sc = crate::settings::scale();
        let win = x.window((w * sc) as u32, (h * sc) as u32, kind != Kind::Toplevel);
        let s = Rc::new(Surface {
            win,
            kind,
            root: root.clone(),
            size: Cell::new((w, h)),
            margin: Cell::new(margin),
            pos: Cell::new((0, 0)),
            mapped: Cell::new(false),
            dirty: RefCell::new(Vec::new()),
            shift: RefCell::new(None),
            shifted: Cell::new(None),
            layout: Cell::new(true),
            wait: Cell::new(None),
            hold: Cell::new(None),
            early: Cell::new(if kind == Kind::Toplevel { 3 } else { 0 }),
            serial: Cell::new(0),
            trans: RefCell::new(Vec::new()),
            focus: RefCell::new(None),
            active: Cell::new(kind != Kind::Toplevel),
            focus_visible: Cell::new(false),
            hover: RefCell::new(Vec::new()),
            seq: RefCell::new(None),
            last_click: Cell::new((0, 0, 0.0, 0.0, 0)),
            pointer: Cell::new((-1.0, -1.0)),
            inside: Cell::new(false),
            mods: Cell::new(0),
            cursor: RefCell::new(String::new()),
            edge: Cell::new(u32::MAX),
            sync: Cell::new((0, None)),
            dead_key: Cell::new(0),
            on_close: RefCell::new(None),
            on_state: RefCell::new(None),
            on_size: RefCell::new(None),
            on_key: RefCell::new(None),
            on_layout: RefCell::new(None),
        });
        *root.0.surface.borrow_mut() = Rc::downgrade(&s);
        if x.has_present && kind != Kind::Passive {
            if let Ok(id) = x.conn.generate_id() {
                let _ = x.conn.present_select_input(id, win, present::EventMask::COMPLETE_NOTIFY);
            }
        }
        if kind == Kind::Passive && x.has_shape {
            let _ = x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[]);
        }
        SURFACES.with(|v| v.borrow_mut().push(s.clone()));
        s
    }
    pub fn root(&self) -> Widget {
        self.root.clone()
    }
    pub fn is_mapped(&self) -> bool {
        self.mapped.get()
    }
    pub fn size(&self) -> (i32, i32) {
        self.size.get()
    }
    fn needs_frame(&self) -> bool {
        self.layout.get()
            || !self.dirty.borrow().is_empty()
            || self.shift.borrow().is_some()
            || !self.trans.borrow().is_empty()
            || TICKS.with(|t| t.borrow().iter().any(|t| t.1.upgrade().is_some_and(|w| w.is_mapped() && self.owns(&w))))
    }
    fn owns(&self, w: &Widget) -> bool {
        w.surface().is_some_and(|s| std::ptr::eq(&*s, self))
    }
    pub fn request_layout(&self) {
        self.layout.set(true);
    }
    pub fn damage(&self, r: &Rect) {
        if !self.mapped.get() {
            return;
        }
        let (w, h) = self.size.get();
        let k = crate::settings::scale();
        let i = IRect::cover(&Rect::new(r.x * k as f32, r.y * k as f32, r.w * k as f32, r.h * k as f32)).intersect(&IRect::new(0, 0, w * k, h * k));
        if i.is_empty() {
            return;
        }
        self.damage_dev(i);
    }
    fn damage_dev(&self, i: IRect) {
        if i.is_empty() {
            return;
        }
        let mut d = self.dirty.borrow_mut();
        // Kesişen ya da birleştirilince fazla büyümeyen parçalar tek dikdörtgen olur.
        let mut i = i;
        while let Some(p) = d.iter().position(|o| o.union(&i).area() <= (o.area() + i.area()) * 5 / 4 + 4096) {
            i = d.swap_remove(p).union(&i);
        }
        d.push(i);
        // Çok parça olunca birleşmesi en ucuz iki parça birleşir.
        while d.len() > 10 {
            let mut best = (i64::MAX, 0, 1);
            for a in 0..d.len() {
                for b in a + 1..d.len() {
                    let cost = d[a].union(&d[b]).area() - d[a].area() - d[b].area();
                    if cost < best.0 {
                        best = (cost, a, b);
                    }
                }
            }
            let b = d.swap_remove(best.2);
            d[best.1] = d[best.1].union(&b);
        }
    }
    /// `w`'nin görünen içeriği (aygıt pikseli); yüzeyle sınırlı.
    fn shift_area(&self, w: &Widget) -> IRect {
        let k = crate::settings::scale();
        let (sw, sh) = self.size.get();
        let r = w.shown_rect();
        let r = Rect::new(r.x * k as f32, r.y * k as f32, r.w * k as f32, r.h * k as f32);
        IRect { x0: r.x.ceil() as i32, y0: r.y.ceil() as i32, x1: r.r().floor() as i32, y1: r.b().floor() as i32 }.intersect(&IRect::new(0, 0, sw * k, sh * k))
    }
    /// İçerik aygıt pikseli olarak `(dx, dy)` kaydı: bir sonraki karede ekrandaki görüntü kaydırılır,
    /// yalnız açılan şerit ve yerinde duran parçalar çizilir.
    pub fn shift(&self, w: &Widget, dx: i32, dy: i32, fixed: &[Rect]) {
        if !self.mapped.get() || (dx, dy) == (0, 0) {
            return;
        }
        let r = self.shift_area(w);
        if r.is_empty() {
            return;
        }
        let mut s = self.shift.borrow_mut();
        if s.as_ref().is_some_and(|s| s.w.upgrade().as_ref() != Some(w)) {
            // Aynı karede ikinci bir içerik kayıyor: o baştan çizilir.
            drop(s);
            self.damage_dev(r);
            return;
        }
        // Bekleyen kirli parçalar içerikle birlikte kayar.
        self.damage_moved(&r, dx, dy);
        let s = s.get_or_insert_with(|| Shift { w: WeakRef::new(w), dx: 0, dy: 0, fixed: Vec::new() });
        s.dx += dx;
        s.dy += dy;
        s.fixed.extend_from_slice(fixed);
    }
    fn damage_moved(&self, r: &IRect, dx: i32, dy: i32) {
        let old: Vec<IRect> = self.dirty.borrow().iter().map(|d| d.intersect(r)).filter(|d| !d.is_empty()).collect();
        for d in old {
            self.damage_dev(d.shift(dx, dy).intersect(r));
        }
    }
    /// Bekleyen kaydırmayı hazırlar: kopyalanacak hedef alan ve miktar. Kazanç yoksa alan baştan çizilir.
    fn take_shift(&self) -> Option<(IRect, i32, i32)> {
        let s = self.shift.borrow_mut().take()?;
        let w = s.w.upgrade().filter(|w| w.is_mapped() && self.owns(w))?;
        let r = self.shift_area(&w);
        if r.is_empty() || (s.dx, s.dy) == (0, 0) {
            return None;
        }
        let dst = r.shift(s.dx, s.dy).intersect(&r);
        let k = crate::settings::scale() as f32;
        let mut fixed = Vec::new();
        let (ox, oy) = w.origin();
        if dst.area() * 3 < r.area() || !w.fixed_over(&w.shown_rect(), &mut fixed) {
            self.damage_dev(r);
            return None;
        }
        fixed.extend(s.fixed.iter().map(|f| f.shift(ox as f32, oy as f32)));
        self.damage_moved(&r, s.dx, s.dy);
        for f in fixed {
            let f = IRect::cover(&Rect::new(f.x * k, f.y * k, f.w * k, f.h * k)).intersect(&r);
            if !f.is_empty() {
                self.damage_dev(f);
                self.damage_dev(f.shift(s.dx, s.dy).intersect(&r));
            }
        }
        // Açılan şeritler.
        self.damage_dev(IRect { y1: dst.y0, ..r });
        self.damage_dev(IRect { y0: dst.y1, ..r });
        self.damage_dev(IRect { x1: dst.x0, y0: dst.y0, y1: dst.y1, ..r });
        self.damage_dev(IRect { x0: dst.x1, y0: dst.y0, y1: dst.y1, ..r });
        let part: i64 = self.dirty.borrow().iter().map(|d| d.intersect(&r).area().max(0)).sum();
        if part * 5 > r.area() * 3 {
            self.damage_dev(r);
            return None;
        }
        self.shifted.set(Some(Instant::now()));
        Some((dst, s.dx, s.dy))
    }
    pub fn damage_all(&self) {
        let (w, h) = self.size.get();
        self.damage(&Rect::new(0.0, 0.0, w as f32, h as f32));
        self.layout.set(true);
    }
    pub fn animate(&self, w: &Widget) {
        let mut t = self.trans.borrow_mut();
        if !t.iter().any(|x| x.upgrade().as_ref() == Some(w)) {
            t.push(WeakRef::new(w));
        }
    }
    fn frame(self: &Rc<Self>) {
        // Yenileme bildirimi çizimden önce istenir: uzun süren kare sonraki yenilemeyi kaçırmaz.
        self.pace();
        let clock = FrameClock(glib::monotonic_time());
        let ticks: Vec<Tick> = TICKS.with(|t| t.borrow().iter().map(|t| (t.0, t.1.clone(), t.2.clone())).collect());
        let mut dead = Vec::new();
        for (id, w, f) in ticks {
            match w.upgrade() {
                Some(w) if w.is_mapped() && self.owns(&w) => {
                    if f(&w, &clock) == ControlFlow::Break {
                        remove_tick(id);
                    }
                }
                Some(_) => {}
                None => dead.push(id),
            }
        }
        dead.into_iter().for_each(remove_tick);
        if !self.trans.borrow().is_empty() {
            let v = std::mem::take(&mut *self.trans.borrow_mut());
            for w in v {
                if let Some(x) = w.upgrade() {
                    if x.step_transition() {
                        self.trans.borrow_mut().push(w);
                    }
                }
            }
        }
        self.relayout();
        self.paint();
    }
    /// Yerleşimi hemen günceller (konum sorgulayan kod için).
    pub fn relayout(self: &Rc<Self>) {
        if self.layout.get() {
            let f = self.on_layout.borrow().clone();
            if let Some(f) = f {
                f();
            }
        }
        // Yerleşim sırasında yeni istek gelebilir (kaydırma sınırları gibi); birkaç turda oturur.
        for _ in 0..4 {
            if !self.layout.replace(false) {
                return;
            }
            let (w, h) = self.size.get();
            let m = self.margin.get();
            let cw = (w - m[1] - m[3]).max(1);
            self.root.allocate(m[3], m[0], cw, (h - m[0] - m[2]).max(1));
        }
        // Yerleşim sonrası işaretçinin altındaki widget değişmiş olabilir.
        if self.inside.get() && self.seq.borrow().is_none() {
            let (px, py) = self.pointer.get();
            self.update_hover(px, py, false);
        }
    }
    fn paint(self: &Rc<Self>) {
        let shift = self.take_shift();
        let rects = std::mem::take(&mut *self.dirty.borrow_mut());
        if rects.is_empty() && shift.is_none() {
            return;
        }
        let x = x();
        let k = crate::settings::scale() as f32;
        x.present(self.win, shift, &rects, |r, buf, stride| {
            let mut p = Painter::new(buf, stride, r, k);
            self.root.render(&mut p);
        });
        if let (c, Some(v)) = self.sync.get() {
            if c != 0 {
                let _ = x.conn.sync_set_counter(c, x11rb::protocol::sync::Int64 { hi: (v >> 32) as i32, lo: v as u32 });
            }
            self.sync.set((c, None));
        }
        let _ = x.conn.flush();
        LAST_PAINT.with(|l| l.set(Some(Instant::now())));
    }
    /// Bir sonraki kareyi ekran yenilemesine bağlar.
    fn pace(&self) {
        // Pencere yeni açılmışken içerik (belgenin ilk sayfası) gelir gelmez çizilir.
        if self.early.get() > 0 && self.trans.borrow().is_empty() {
            self.early.set(self.early.get() - 1);
            return;
        }
        let x = x();
        let limit = if x.has_present {
            self.serial.set(self.serial.get().wrapping_add(1));
            let _ = x.conn.present_notify_msc(self.win, self.serial.get(), 0, 1, 0);
            let _ = x.conn.flush();
            Duration::from_millis(40)
        } else {
            Duration::from_micros(16_600)
        };
        self.wait.set(Some(Instant::now() + limit));
    }

    // ------------------------------------------------ pencere yaşamı

    pub fn map(self: &Rc<Self>) {
        let x = x();
        if self.mapped.replace(true) {
            return;
        }
        let _ = x.conn.map_window(self.win);
        self.root.update_mapped();
        self.layout.set(true);
        self.damage_all();
        // İlk kare pencere görünmeden hazırlanıp hemen ardından çizilir.
        self.relayout();
        let _ = x.conn.flush();
    }
    pub fn unmap(self: &Rc<Self>) {
        if !self.mapped.replace(false) {
            return;
        }
        let x = x();
        let _ = x.conn.unmap_window(self.win);
        self.dirty.borrow_mut().clear();
        *self.shift.borrow_mut() = None;
        self.clear_hover();
        self.root.update_mapped();
        let _ = x.conn.flush();
    }
    pub fn destroy(self: &Rc<Self>) {
        self.unmap();
        let x = x();
        let _ = x.conn.destroy_window(self.win);
        let _ = x.conn.flush();
        SURFACES.with(|v| v.borrow_mut().retain(|s| !Rc::ptr_eq(s, self)));
        *self.root.0.surface.borrow_mut() = Weak::new();
        *self.focus.borrow_mut() = None;
        *self.seq.borrow_mut() = None;
        *self.on_close.borrow_mut() = None;
        *self.on_state.borrow_mut() = None;
        *self.on_size.borrow_mut() = None;
        *self.on_key.borrow_mut() = None;
        *self.on_layout.borrow_mut() = None;
    }
    pub fn resize(self: &Rc<Self>, w: i32, h: i32) {
        if self.size.get() == (w, h) {
            return;
        }
        let k = crate::settings::scale();
        let _ = x().conn.configure_window(self.win, &ConfigureWindowAux::new().width((w * k).max(1) as u32).height((h * k).max(1) as u32));
        self.size.set((w, h));
        self.damage_all();
    }
    pub fn move_to(&self, px: i32, py: i32) {
        self.pos.set((px, py));
        let _ = x().conn.configure_window(self.win, &ConfigureWindowAux::new().x(px).y(py));
    }

    // ------------------------------------------------ odak

    pub fn focus(&self) -> Option<Widget> {
        self.focus.borrow().clone()
    }
    pub fn set_focus(self: &Rc<Self>, w: Option<&Widget>) {
        let old = self.focus.borrow().clone();
        if old.as_ref() == w {
            return;
        }
        *self.focus.borrow_mut() = w.cloned();
        let act = self.active.get();
        let oc = old.as_ref().map(|o| chain(o, &self.root)).unwrap_or_default();
        let nc = w.map(|o| chain(o, &self.root)).unwrap_or_default();
        if let Some(o) = &old {
            o.set_state(st::FOCUS | st::FOCUS_VISIBLE, false);
        }
        for k in oc.iter().filter(|k| !nc.contains(k)) {
            k.set_state(st::FOCUS_WITHIN, false);
        }
        if act {
            if let Some(o) = &old {
                o.imp().focus_changed(o, false);
            }
            for k in oc.iter().filter(|k| !nc.contains(k)) {
                k.controllers().iter().for_each(|c| c.focus(false));
            }
        }
        if let Some(n) = w {
            n.set_state(st::FOCUS, true);
            n.set_state(st::FOCUS_VISIBLE, self.focus_visible.get());
            for k in &nc {
                k.set_state(st::FOCUS_WITHIN, true);
            }
            if act {
                n.imp().focus_changed(n, true);
                for k in nc.iter().rev().filter(|k| !oc.contains(k)) {
                    k.controllers().iter().for_each(|c| c.focus(true));
                }
            }
        }
    }
    fn set_active(self: &Rc<Self>, on: bool) {
        if self.active.replace(on) == on {
            return;
        }
        self.root.set_state(st::BACKDROP, !on);
        if let Some(f) = self.focus() {
            f.imp().focus_changed(&f, on);
            let c = chain(&f, &self.root);
            for k in &c {
                k.controllers().iter().for_each(|c| c.focus(on));
            }
        }
        if !on {
            crate::tooltip::hide();
        }
        let f = self.on_state.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }
    /// Ağaçtan çıkan widget odak/üzerine gelme/basış kayıtlarından silinir.
    pub fn forget(self: &Rc<Self>, w: &Widget) {
        let inside = |x: &Widget| x == w || x.is_ancestor(w);
        if self.focus().as_ref().is_some_and(inside) {
            self.set_focus(None);
        }
        self.hover.borrow_mut().retain(|h| !inside(h));
        if self.seq.borrow().as_ref().is_some_and(|s| s.chain.first().is_some_and(inside)) {
            self.cancel_press(None);
            *self.seq.borrow_mut() = None;
        }
    }
    pub fn unmapped(self: &Rc<Self>, w: &Widget) {
        if self.focus().as_ref() == Some(w) {
            self.set_focus(None);
        }
        if self.hover.borrow().contains(w) {
            w.set_state(st::HOVER | st::ACTIVE, false);
            self.hover.borrow_mut().retain(|h| h != w);
            w.controllers().iter().for_each(|c| c.crossing(false, 0.0, 0.0));
        }
    }
    /// Tab / Shift+Tab.
    pub fn move_focus(self: &Rc<Self>, back: bool) -> bool {
        let mut v = Vec::new();
        let scope = crate::dialog::focus_scope(&self.root).unwrap_or_else(|| self.root.clone());
        scope.focus_order(&mut v);
        if v.is_empty() {
            return false;
        }
        let cur = self.focus().and_then(|f| v.iter().position(|w| *w == f));
        let next = |i: usize| if back { (i + v.len() - 1) % v.len() } else { (i + 1) % v.len() };
        let mut i = cur.map_or(if back { v.len() - 1 } else { 0 }, next);
        // Listelerde Tab bir sonraki öğeye değil listenin dışına gider.
        if let Some(c) = cur {
            if let Some(g) = group_of(&v[c]) {
                let mut n = 0;
                while n < v.len() && group_of(&v[i]).as_ref() == Some(&g) && !v[i].is_ancestor(&v[c]) {
                    i = next(i);
                    n += 1;
                }
            }
        }
        if let Some(g) = group_of(&v[i]) {
            if cur.is_none_or(|c| group_of(&v[c]).as_ref() != Some(&g)) {
                // Listeye girişte seçili öğe.
                if let Some(j) = v.iter().position(|w| w.has_state(st::SELECTED) && group_of(w).as_ref() == Some(&g)) {
                    i = j;
                }
            }
        }
        self.focus_visible.set(true);
        let w = v[i].clone();
        self.set_focus(Some(&w));
        crate::scroll::reveal(&w);
        true
    }

    // ------------------------------------------------ işaretçi

    fn pick(&self, px: f64, py: f64) -> Option<Widget> {
        let (ox, oy) = self.root.origin();
        self.root.pick(px - ox, py - oy, PickFlags::DEFAULT)
    }
    fn local(w: &Widget, px: f64, py: f64) -> (f64, f64) {
        let o = w.origin();
        (px - o.0, py - o.1)
    }
    pub fn clear_hover(&self) {
        let v = std::mem::take(&mut *self.hover.borrow_mut());
        for w in v {
            w.set_state(st::HOVER, false);
            w.imp().leave(&w);
            w.controllers().iter().for_each(|c| c.crossing(false, 0.0, 0.0));
        }
    }
    fn update_hover(self: &Rc<Self>, px: f64, py: f64, moved: bool) {
        let t = if self.inside.get() { self.pick(px, py) } else { None };
        let new = t.map(|t| chain(&t, &self.root)).unwrap_or_default();
        let old = self.hover.borrow().clone();
        if new != old {
            *self.hover.borrow_mut() = new.clone();
            for w in old.iter().filter(|w| !new.contains(w)) {
                w.set_state(st::HOVER, false);
                w.imp().leave(w);
                w.controllers().iter().for_each(|c| c.crossing(false, 0.0, 0.0));
            }
            for w in new.iter().rev().filter(|w| !old.contains(w)) {
                w.set_state(st::HOVER, true);
                let (x, y) = Self::local(w, px, py);
                w.controllers().iter().for_each(|c| c.crossing(true, x, y));
            }
            self.update_cursor();
        }
        if moved {
            let s = self.mods.get();
            for w in &new {
                let (x, y) = Self::local(w, px, py);
                w.imp().motion(w, x, y);
                w.controllers().iter().for_each(|c| c.pointer(x, y, s));
            }
        }
        // Düğme basılıyken (sürükleme, seçim) ipucu açılmaz.
        crate::tooltip::hover(self, new.first().filter(|_| self.seq.borrow().is_none()));
    }
    pub fn update_cursor(&self) {
        let mut name = None;
        if let Some(e) = edge_cursor(self.edge.get()) {
            name = Some(e.to_string());
        } else {
            for w in self.hover.borrow().iter() {
                if let Some(c) = w.0.cursor.borrow().clone() {
                    name = Some(c);
                    break;
                }
            }
        }
        let name = name.unwrap_or_else(|| "default".into());
        if *self.cursor.borrow() != name {
            x().set_cursor(self.win, &name);
            let _ = x().conn.flush();
            *self.cursor.borrow_mut() = name;
        }
    }
    /// Gölge payındaki boyutlandırma kenarı (_NET_WM_MOVERESIZE yönü) ya da `u32::MAX`.
    fn edge_at(&self, px: f64, py: f64) -> u32 {
        let m = self.margin.get();
        if self.kind != Kind::Toplevel || m == [0; 4] {
            return u32::MAX;
        }
        let (w, h) = self.size.get();
        let (l, t, r, b) = (m[3] as f64, m[0] as f64, (w - m[1]) as f64, (h - m[2]) as f64);
        if px >= l && px < r && py >= t && py < b {
            return u32::MAX;
        }
        const C: f64 = 20.0;
        let (left, right) = (px < l + C, px >= r - C);
        let (top, bottom) = (py < t + C, py >= b - C);
        match (left, right, top, bottom) {
            (true, _, true, _) => 0,
            (_, true, true, _) => 2,
            (_, true, _, true) => 4,
            (true, _, _, true) => 6,
            _ if py < t => 1,
            _ if px >= r => 3,
            _ if py >= b => 5,
            _ => 7,
        }
    }
    pub(crate) fn motion(self: &Rc<Self>, px: f64, py: f64, mods: u32) {
        self.pointer.set((px, py));
        self.mods.set(mods);
        if dnd_motion(self, px, py) {
            return;
        }
        let live = self.seq.borrow().as_ref().map(|s| s.live.clone());
        if let Some(live) = live {
            for h in live {
                let (x, y) = Self::local(h.widget(), px, py);
                match &*h {
                    Handler::Own(w) => w.imp().drag(w, x, y),
                    Handler::Ctrl(_, c) => {
                        if let Some((src, content)) = c.moved(x, y) {
                            self.cancel_press(None);
                            *self.seq.borrow_mut() = None;
                            self.begin_dnd(src, content.0, px, py);
                            return;
                        }
                        if c.take_claim() {
                            self.cancel_press(Some(&h));
                        }
                    }
                }
                if self.seq.borrow().is_none() {
                    break;
                }
            }
            // Basış sürerken üzerine gelme yalnız basılan widget'ta güncellenir.
            let first = self.seq.borrow().as_ref().and_then(|s| s.chain.first().cloned());
            if let Some(w) = first {
                let (x, y) = Self::local(&w, px, py);
                w.controllers().iter().for_each(|c| c.pointer(x, y, mods));
            }
            return;
        }
        let e = self.edge_at(px, py);
        if e != self.edge.replace(e) {
            self.update_cursor();
        }
        self.update_hover(px, py, true);
    }
    /// Basışı izleyenlerden `keep` dışındakileri bırakır.
    fn cancel_press(&self, keep: Option<&Rc<Handler>>) {
        let gone: Vec<Rc<Handler>> = {
            let mut s = self.seq.borrow_mut();
            let Some(s) = s.as_mut() else { return };
            let (k, g): (Vec<_>, Vec<_>) = s.live.drain(..).partition(|h| keep.is_some_and(|k| Rc::ptr_eq(k, h)));
            s.live = k;
            g
        };
        for h in gone {
            match &*h {
                Handler::Own(w) => w.imp().cancel(w),
                Handler::Ctrl(_, c) => c.cancel(),
            }
        }
    }
    pub fn claim_press(&self, c: &Ctrl) {
        let k = self.seq.borrow().as_ref().and_then(|s| s.live.iter().find(|h| matches!(&***h, Handler::Ctrl(_, x) if x.same(c))).cloned());
        if k.is_some() {
            self.cancel_press(k.as_ref());
        }
    }
    pub(crate) fn press(self: &Rc<Self>, button: u32, px: f64, py: f64, mods: u32, time: u32) {
        self.pointer.set((px, py));
        self.focus_visible.set(false);
        if let Some(f) = self.focus() {
            f.set_state(st::FOCUS_VISIBLE, false);
        }
        if self.seq.borrow().is_some() {
            // Sürerken ikinci düğme: basış iptal.
            return;
        }
        let e = self.edge_at(px, py);
        if e != u32::MAX && button == 1 {
            self.begin_moveresize(e);
            return;
        }
        self.inside.set(true);
        self.update_hover(px, py, false);
        crate::tooltip::hide();
        let l = self.last_click.get();
        let n = if l.0 == button && time.wrapping_sub(l.4) <= 400 && (l.2 - px).hypot(l.3 - py) <= 5.0 { l.1 + 1 } else { 1 };
        self.last_click.set((button, n, px, py, time));
        let chain = self.hover.borrow().clone();
        *self.seq.borrow_mut() = Some(Seq { button, n, chain: chain.clone(), live: Vec::new() });
        let run = |h: Handler, me: &Rc<Self>| -> bool {
            let (x, y) = Self::local(h.widget(), px, py);
            let e = Press { button, n, x, y, state: mods };
            let h = Rc::new(h);
            if let Some(s) = me.seq.borrow_mut().as_mut() {
                s.live.push(h.clone());
            } else {
                return true;
            }
            match &*h {
                Handler::Own(w) => {
                    if w.imp().press(w, &e) {
                        return true;
                    }
                    false
                }
                Handler::Ctrl(_, c) => {
                    c.press(&e);
                    if c.take_claim() {
                        me.cancel_press(Some(&h));
                        return true;
                    }
                    false
                }
            }
        };
        for w in chain.iter().rev() {
            for c in w.controllers() {
                if c.phase() == PropagationPhase::Capture && c.wants_press(button) && run(Handler::Ctrl(w.clone(), c), self) {
                    return;
                }
            }
        }
        for w in &chain {
            if run(Handler::Own(w.clone()), self) {
                return;
            }
            for c in w.controllers() {
                if c.phase() == PropagationPhase::Bubble && c.wants_press(button) && run(Handler::Ctrl(w.clone(), c), self) {
                    return;
                }
            }
        }
    }
    pub(crate) fn release(self: &Rc<Self>, button: u32, px: f64, py: f64, mods: u32) {
        self.pointer.set((px, py));
        if button == 1 && dnd_drop(self, px, py) {
            return;
        }
        let (n, live) = {
            let s = self.seq.borrow();
            let Some(s) = s.as_ref() else { return };
            if s.button != button {
                return;
            }
            (s.n, s.live.clone())
        };
        for h in live {
            // Önceki işleyici basışı üstlenmiş olabilir.
            if self.seq.borrow().as_ref().is_none_or(|s| !s.live.iter().any(|l| Rc::ptr_eq(l, &h))) {
                continue;
            }
            let (x, y) = Self::local(h.widget(), px, py);
            let e = Press { button, n, x, y, state: mods };
            match &*h {
                Handler::Own(w) => w.imp().release(w, &e),
                Handler::Ctrl(_, c) => {
                    c.release(&e);
                    if c.take_claim() {
                        self.cancel_press(Some(&h));
                    }
                }
            }
        }
        *self.seq.borrow_mut() = None;
        self.update_hover(px, py, false);
    }
    pub(crate) fn scroll(self: &Rc<Self>, e: ScrollEvent) {
        crate::tooltip::hide();
        let (px, py) = self.pointer.get();
        let Some(t) = self.pick(px, py) else { return };
        let ch = chain(&t, &self.root);
        for w in ch.iter().rev() {
            if w.controllers().iter().any(|c| c.phase() == PropagationPhase::Capture && c.scroll(&e)) {
                return;
            }
        }
        for w in &ch {
            if w.controllers().iter().any(|c| c.phase() == PropagationPhase::Bubble && c.scroll(&e)) || w.imp().scroll(w, &e) {
                return;
            }
        }
    }
    fn pinch(self: &Rc<Self>, begin: bool, scale: f64, px: f64, py: f64) {
        let Some(t) = self.pick(px, py) else { return };
        for w in chain(&t, &self.root) {
            let (x, y) = Self::local(&w, px, py);
            if w.controllers().iter().any(|c| c.pinch(begin, scale, x, y)) {
                return;
            }
        }
    }

    // ------------------------------------------------ klavye

    pub(crate) fn key(self: &Rc<Self>, e: &KeyEvent) -> bool {
        crate::tooltip::hide();
        if DND.with(|d| d.borrow().is_some()) {
            if e.sym == 0xff1b {
                end_dnd(false, 0.0, 0.0);
            }
            return true;
        }
        let f = self.on_key.borrow().clone();
        if f.is_some_and(|f| f(e)) {
            return true;
        }
        let t = self.focus().unwrap_or_else(|| self.root.clone());
        let ch = chain(&t, &self.root);
        for w in ch.iter().rev() {
            if w.controllers().iter().any(|c| c.phase() == PropagationPhase::Capture && c.key(e.sym, e.code, e.state)) {
                return true;
            }
        }
        for w in &ch {
            if w.imp().key(w, e) || w.controllers().iter().any(|c| c.phase() == PropagationPhase::Bubble && c.key(e.sym, e.code, e.state)) {
                return true;
            }
        }
        if matches!(e.sym, 0xff09 | 0xfe20) && e.state & 12 == 0 {
            return self.move_focus(e.sym == 0xfe20 || e.state & 1 != 0);
        }
        false
    }

    // ------------------------------------------------ pencere yöneticisi

    /// Taşıma (yön 8) ya da kenardan boyutlandırma (0–7).
    pub fn begin_moveresize(self: &Rc<Self>, dir: u32) {
        let x = x();
        self.cancel_press(None);
        *self.seq.borrow_mut() = None;
        let (rx, ry) = match x.conn.query_pointer(x.root).ok().and_then(|c| c.reply().ok()) {
            Some(r) => (r.root_x as i32, r.root_y as i32),
            None => return,
        };
        ungrab(&x);
        x.client_message(x.root, self.win, x.a._NET_WM_MOVERESIZE, [rx as u32, ry as u32, dir, 1, 1], EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
        let _ = x.conn.flush();
        self.last_click.set((0, 0, 0.0, 0.0, 0));
        self.clear_hover();
    }
    /// Pencere yöneticisinin menüsü (başlığa sağ tık).
    pub fn window_menu(&self) {
        let x = x();
        if let Some(r) = x.conn.query_pointer(x.root).ok().and_then(|c| c.reply().ok()) {
            ungrab(&x);
            x.client_message(x.root, self.win, x.a._GTK_SHOW_WINDOW_MENU, [2, r.root_x as u32, r.root_y as u32, 0, 0], EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
            let _ = x.conn.flush();
        }
    }
    pub fn wm_state(&self, on: bool, a: u32, b: u32) {
        let x = x();
        if self.mapped.get() {
            x.client_message(x.root, self.win, x.a._NET_WM_STATE, [on as u32, a, b, 1, 0], EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
        } else {
            let mut v = x.get32(self.win, x.a._NET_WM_STATE);
            v.retain(|p| *p != a && *p != b);
            if on {
                v.extend([a, b].iter().filter(|p| **p != 0));
            }
            x.prop32(self.win, x.a._NET_WM_STATE, AtomEnum::ATOM, &v);
        }
        let _ = x.conn.flush();
    }
    /// Girdi alanı: içerik ve çevresindeki boyutlandırma payı.
    pub fn set_input_region(&self) {
        let x = x();
        if !x.has_shape {
            return;
        }
        let k = crate::settings::scale();
        let (w, h) = self.size.get();
        let m = self.margin.get().map(|v| (v - 10).max(0));
        let r = Rectangle {
            x: (m[3] * k) as i16,
            y: (m[0] * k) as i16,
            width: ((w - m[1] - m[3]) * k).max(1) as u16,
            height: ((h - m[0] - m[2]) * k).max(1) as u16,
        };
        let _ = x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, self.win, 0, 0, &[r]);
    }

    // ------------------------------------------------ sürükle-bırak (uygulama içi)

    fn begin_dnd(self: &Rc<Self>, source: DragSource, value: Value, px: f64, py: f64) {
        source.emit_begin();
        let icon = source.0.icon.borrow().clone();
        let hot = icon.as_ref().map_or((0, 0), |i| (i.1, i.2));
        DND.with(|d| {
            *d.borrow_mut() = Some(Dnd { source, value, icon: None, hot, over: None, action: DragAction::empty(), from: Rc::downgrade(self) });
        });
        if let Some(w) = icon.and_then(|i| i.0.upgrade()) {
            let s = crate::DragIcon::surface(&w);
            DND.with(|d| {
                if let Some(d) = d.borrow_mut().as_mut() {
                    d.icon = Some(s);
                }
            });
        }
        dnd_motion(self, px, py);
        crate::tooltip::hide();
    }
}

/// En üstteki açık açılır pencere.
pub fn open_popup() -> Option<Rc<Surface>> {
    top_popup()
}

fn group_of(w: &Widget) -> Option<Widget> {
    let mut p = w.parent();
    while let Some(x) = p {
        if x.is_list() {
            return Some(x);
        }
        p = x.parent();
    }
    None
}
use crate::widget::Cast;
impl Widget {
    fn is_list(&self) -> bool {
        self.is::<crate::list::ListBox>() || self.is::<crate::list::FlowBox>() || self.is::<crate::adw::TabBar>()
    }
}

/// `w`'den yüzey köküne kadar zincir (en içteki başta).
fn chain(w: &Widget, root: &Widget) -> Vec<Widget> {
    let mut v = vec![w.clone()];
    let mut w = w.clone();
    while w != *root {
        let Some(p) = w.parent() else { break };
        v.push(p.clone());
        w = p;
    }
    v
}
fn edge_cursor(e: u32) -> Option<&'static str> {
    ["nw-resize", "n-resize", "ne-resize", "e-resize", "se-resize", "s-resize", "sw-resize", "w-resize"].get(e as usize).copied()
}
fn ungrab(x: &X) {
    let _ = x.conn.xinput_xi_ungrab_device(CURRENT_TIME, 2u16);
    let _ = x.conn.ungrab_pointer(CURRENT_TIME);
}
/// Açılır pencere için işaretçi ve klavye yakalama.
pub fn grab(s: &Surface) {
    let x = x();
    let _ = x.conn.xinput_xi_grab_device(
        s.win,
        CURRENT_TIME,
        NONE,
        2u16,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
        xinput::GrabOwner::OWNER,
        &[x.pointer_mask()],
    );
    let _ = x.conn.grab_keyboard(false, s.win, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
    let _ = x.conn.flush();
}
/// Üstteki açılır pencere kapandı: alttakine döner ya da yakalamayı bırakır.
pub fn regrab() {
    match top_popup() {
        Some(s) => grab(&s),
        None => {
            let x = x();
            ungrab(&x);
            let _ = x.conn.ungrab_keyboard(CURRENT_TIME);
            let _ = x.conn.flush();
        }
    }
}

// ---------------------------------------------------------------- sürükle-bırak

fn find_target(s: &Rc<Surface>, px: f64, py: f64, v: &Value) -> Option<(DropTarget, Widget)> {
    let t = s.pick(px, py)?;
    chain(&t, &s.root).into_iter().find_map(|w| {
        w.controllers().into_iter().find_map(|c| match c {
            Ctrl::Target(t) if t.accepts(v) => Some((t, w.clone())),
            _ => None,
        })
    })
}
/// Hedefi değiştirir ve hareketi bildirir; kabul edilen eylemi döndürür.
fn track(over: &mut Option<(DropTarget, Widget)>, new: Option<(DropTarget, Widget)>, v: &Value, px: f64, py: f64) -> DragAction {
    let same = match (&*over, &new) {
        (Some(a), Some(b)) => Rc::ptr_eq(&a.0 .0, &b.0 .0),
        (None, None) => true,
        _ => false,
    };
    if !same {
        if let Some((t, _)) = over.take() {
            t.emit_leave();
        }
    }
    let Some((t, w)) = new else { return DragAction::empty() };
    let (x, y) = Surface::local(&w, px, py);
    let mut a = DragAction::empty();
    if !same {
        a = t.emit_motion(true, v, x, y);
    }
    let b = t.emit_motion(false, v, x, y);
    *over = Some((t, w));
    if b.is_empty() { a } else { b }
}
fn dnd_motion(s: &Rc<Surface>, px: f64, py: f64) -> bool {
    let Some(mut d) = DND.with(|d| d.borrow_mut().take()) else { return false };
    if d.from.upgrade().is_none_or(|f| !Rc::ptr_eq(&f, s)) {
        DND.with(|c| *c.borrow_mut() = Some(d));
        return true;
    }
    let p = s.pos.get();
    let k = crate::settings::scale();
    let (rx, ry) = (p.0 + px as i32 * k, p.1 + py as i32 * k);
    // İşaretçi başka bir kendi penceremizin üstünde olabilir.
    let (mut t, mut at) = (s.clone(), (px, py));
    let (w, h) = s.size.get();
    if px < 0.0 || py < 0.0 || px >= w as f64 || py >= h as f64 {
        for o in all() {
            let (q, z) = (o.pos.get(), o.size.get());
            let (ox, oy) = ((rx - q.0) / k, (ry - q.1) / k);
            if o.kind == Kind::Toplevel && o.mapped.get() && ox >= 0 && oy >= 0 && ox < z.0 && oy < z.1 {
                at = (ox as f64, oy as f64);
                t = o;
                break;
            }
        }
    }
    let new = find_target(&t, at.0, at.1, &d.value);
    d.action = track(&mut d.over, new, &d.value, at.0, at.1);
    if let Some(i) = &d.icon {
        i.move_to(rx - (d.hot.0 + i.margin.get()[3]) * k, ry - (d.hot.1 + i.margin.get()[0]) * k);
        let _ = x().conn.flush();
    }
    let name = if d.action.is_empty() { "no-drop" } else if d.action == DragAction::MOVE { "grabbing" } else { "copy" };
    if *s.cursor.borrow() != name {
        x().set_cursor(s.win, name);
        *s.cursor.borrow_mut() = name.to_string();
    }
    DND.with(|c| *c.borrow_mut() = Some(d));
    true
}
fn dnd_drop(_s: &Rc<Surface>, px: f64, py: f64) -> bool {
    if DND.with(|d| d.borrow().is_none()) {
        return false;
    }
    end_dnd(true, px, py);
    true
}
fn end_dnd(drop_it: bool, px: f64, py: f64) {
    let Some(d) = DND.with(|d| d.borrow_mut().take()) else { return };
    let from = d.from.upgrade();
    if let Some((t, w)) = d.over {
        if drop_it && !d.action.is_empty() {
            let s = w.surface();
            let (x, y) = match (&s, &from) {
                (Some(s), Some(f)) if !Rc::ptr_eq(s, f) => s.pointer.get(),
                _ => (px, py),
            };
            let (x, y) = Surface::local(&w, x, y);
            t.emit_leave();
            t.emit_drop(&d.value, x, y);
        } else {
            t.emit_leave();
        }
    }
    if let Some(i) = d.icon {
        i.destroy();
    }
    d.source.emit_end();
    if let Some(f) = from {
        f.cursor.borrow_mut().clear();
        f.update_cursor();
        f.update_hover(px, py, false);
    }
}

fn xdnd(e: &ClientMessageEvent) -> bool {
    let x = x();
    let d = e.data.as_data32();
    let Some(s) = by_window(e.window) else { return false };
    let k = crate::settings::scale();
    if e.type_ == x.a.XdndEnter {
        let types: Vec<u32> = if d[1] & 1 != 0 { x.get32(d[0], x.a.XdndTypeList) } else { d[2..5].to_vec() };
        XDND.with(|q| *q.borrow_mut() = Xdnd { from: d[0], ..Default::default() });
        if types.contains(&x.a.URI_LIST) {
            let win = e.window;
            x.convert(x.a.XdndSelection, x.a.URI_LIST, move |data| {
                let files = data.map(|d| crate::x11::parse_uris(&d)).filter(|f| !f.is_empty());
                XDND.with(|q| q.borrow_mut().files = files.map(Value::Files));
                let late = XDND.with(|q| q.borrow().dropped);
                if let (true, Some(s)) = (late, by_window(win)) {
                    xdnd_drop(&s);
                }
            });
        }
    } else if e.type_ == x.a.XdndPosition {
        let (rx, ry) = ((d[2] >> 16) as i32, (d[2] & 0xffff) as i32);
        let p = x.root_pos(s.win);
        let (px, py) = ((rx - p.0) / k, (ry - p.1) / k);
        let (v, mut over) = XDND.with(|q| {
            let mut q = q.borrow_mut();
            q.pos = (px, py);
            (q.files.clone(), q.over.take())
        });
        let mut ok = false;
        if let Some(v) = v {
            let new = find_target(&s, px as f64, py as f64, &v);
            ok = !track(&mut over, new, &v, px as f64, py as f64).is_empty();
        }
        XDND.with(|q| {
            let mut q = q.borrow_mut();
            q.over = over;
            q.accept = ok;
        });
        x.client_message(d[0], d[0], x.a.XdndStatus, [s.win, ok as u32, 0, 0, if ok { x.a.XdndActionCopy } else { 0 }], EventMask::NO_EVENT);
    } else if e.type_ == x.a.XdndLeave {
        let o = XDND.with(|q| std::mem::take(&mut *q.borrow_mut()).over);
        if let Some((t, _)) = o {
            t.emit_leave();
        }
    } else if e.type_ == x.a.XdndDrop {
        XDND.with(|q| q.borrow_mut().dropped = true);
        if XDND.with(|q| q.borrow().files.is_some()) {
            xdnd_drop(&s);
        }
    } else {
        return false;
    }
    let _ = x.conn.flush();
    true
}
fn xdnd_drop(s: &Rc<Surface>) {
    let x = x();
    let q = XDND.with(|q| std::mem::take(&mut *q.borrow_mut()));
    let mut ok = false;
    if let (Some(v), Some((t, w))) = (&q.files, &q.over) {
        let (lx, ly) = Surface::local(w, q.pos.0 as f64, q.pos.1 as f64);
        t.emit_leave();
        if q.accept {
            ok = t.emit_drop(v, lx, ly);
        }
    }
    x.client_message(q.from, q.from, x.a.XdndFinished, [s.win, ok as u32, if ok { x.a.XdndActionCopy } else { 0 }, 0, 0], EventMask::NO_EVENT);
    let _ = x.conn.flush();
}

// ---------------------------------------------------------------- olaylar

/// Sunucudan gelen olayları işler; en az bir olay varsa `true`.
fn pump() -> bool {
    let x = x();
    let mut v = Vec::new();
    loop {
        match x.conn.poll_for_event() {
            Ok(Some(e)) => v.push(e),
            Ok(None) => break,
            Err(_) => {
                // Ekran sunucusu gitti.
                glib::quit();
                return false;
            }
        }
    }
    let any = !v.is_empty();
    let n = v.len();
    let mut it = v.into_iter().enumerate().peekable();
    while let Some((i, e)) = it.next() {
        let last_motion = !matches!((&e, it.peek()), (Event::XinputMotion(a), Some((_, Event::XinputMotion(b)))) if a.event == b.event && i + 1 < n);
        handle(&x, e, last_motion);
    }
    any
}

fn mods_of(e: &xinput::ButtonPressEvent) -> u32 {
    let mut m = e.mods.effective & 0xff;
    for b in 1..=5 {
        if e.button_mask.first().is_some_and(|k| k >> b & 1 != 0) {
            m |= 1 << (7 + b);
        }
    }
    m
}
fn p16(v: i32) -> f64 {
    v as f64 / 65536.0 / crate::settings::scale() as f64
}

fn handle(x: &Rc<X>, e: Event, last_motion: bool) {
    match e {
        Event::XinputMotion(e) => {
            x.time.set(e.time);
            let m = mods_of(&e);
            let (px, py) = (p16(e.event_x), p16(e.event_y));
            let sc = x.scroll_of(e.sourceid, e.sequence, &e.valuator_mask, &e.axisvalues);
            let Some(s) = by_window(e.event) else { return };
            if let Some((dx, dy, touch)) = sc {
                s.pointer.set((px, py));
                let ev = ScrollEvent { dx, dy, smooth: touch, stop: touch && dx == 0.0 && dy == 0.0, state: m };
                if ev.stop || dx != 0.0 || dy != 0.0 {
                    s.inside.set(true);
                    s.scroll(ev);
                }
                return;
            }
            if last_motion {
                s.inside.set(true);
                s.motion(px, py, m);
            }
        }
        Event::XinputButtonPress(e) => {
            x.time.set(e.time);
            let m = mods_of(&e);
            let (px, py) = (p16(e.event_x), p16(e.event_y));
            let b = e.detail;
            let Some(s) = by_window(e.event) else { return };
            if (4..=7).contains(&b) {
                if u32::from(e.flags) & u32::from(xinput::PointerEventFlags::POINTER_EMULATED) == 0 {
                    s.pointer.set((px, py));
                    let (dx, dy) = [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)][b as usize - 4];
                    s.scroll(ScrollEvent { dx, dy, smooth: false, stop: false, state: m });
                }
                return;
            }
            if let Some(t) = top_popup() {
                // Açık menünün dışına basış yalnız menüyü kapatır.
                let out = if t.win == s.win {
                    let (w, h) = t.size.get();
                    let g = t.margin.get();
                    px < g[3] as f64 || py < g[0] as f64 || px >= (w - g[1]) as f64 || py >= (h - g[2]) as f64
                } else {
                    s.kind != Kind::Popup
                };
                if out {
                    POPUP_CLOSED.with(|p| p.set(Some(Instant::now())));
                    while let Some(t) = top_popup() {
                        let f = t.on_close.borrow().clone();
                        match f {
                            Some(f) => f(),
                            None => t.unmap(),
                        }
                    }
                    return;
                }
            }
            s.press(b, px, py, m, e.time);
        }
        Event::XinputButtonRelease(e) => {
            x.time.set(e.time);
            if (4..=7).contains(&e.detail) {
                return;
            }
            let m = mods_of(&e);
            let Some(s) = by_window(e.event) else { return };
            // Yakalama değişmiş olabilir: basışı izleyen yüzey bulunur.
            let s = if s.seq.borrow().is_some() || DND.with(|d| d.borrow().is_some()) { s } else { all().into_iter().find(|o| o.seq.borrow().is_some()).unwrap_or(s) };
            s.release(e.detail, p16(e.event_x), p16(e.event_y), m);
        }
        Event::XinputEnter(e) => {
            if let Some(s) = by_window(e.event) {
                // Pencere dışındayken yapılan kaydırmalar sayılmaz; içerideyken (yakalama bitince de
                // bu olay gelir) izlenen değer zaten doğrudur.
                if !s.inside.get() {
                    x.seed_scroll();
                }
                s.inside.set(true);
                if s.seq.borrow().is_none() {
                    s.motion(p16(e.event_x), p16(e.event_y), e.mods.effective & 0xff);
                }
            }
        }
        Event::XinputLeave(e) => {
            if let Some(s) = by_window(e.event) {
                if s.seq.borrow().is_none() && DND.with(|d| d.borrow().is_none()) {
                    s.inside.set(false);
                    s.edge.set(u32::MAX);
                    s.clear_hover();
                    crate::tooltip::hide();
                }
            }
        }
        Event::XinputGesturePinchBegin(e) => {
            if let Some(s) = by_window(e.event) {
                s.pinch(true, 1.0, p16(e.event_x), p16(e.event_y));
            }
        }
        Event::XinputGesturePinchUpdate(e) => {
            if let Some(s) = by_window(e.event) {
                s.pinch(false, e.scale as f64 / 65536.0, p16(e.event_x), p16(e.event_y));
            }
        }
        Event::KeyPress(e) => {
            x.time.set(e.time);
            let s = top_popup().or_else(|| by_window(e.event));
            let Some(s) = s else { return };
            let st16 = u32::from(u16::from(e.state));
            let mut sym = x.keysym(e.detail, st16);
            let mut text = crate::keys::unicode(sym);
            if (0xfe50..=0xfe6f).contains(&sym) {
                s.dead_key.set(sym);
                return;
            }
            // Yalnız değiştirici tuşlar.
            if (0xffe1..=0xffee).contains(&sym) || sym == 0xfe03 || sym == 0xff7f {
                return;
            }
            let dead = s.dead_key.replace(0);
            if dead != 0 {
                if let Some(c) = text.and_then(|c| crate::keys::compose(dead, c)) {
                    text = Some(c);
                    sym = if (c as u32) < 0x100 { c as u32 } else { 0x0100_0000 + c as u32 };
                }
            }
            if st16 & (4 | 8 | 64) != 0 {
                text = None;
                // Türkçe/başka düzende Ctrl+harf Latin karşılığıyla da eşleşsin.
            }
            let m = (st16 & 0xf) | if st16 & 64 != 0 { 1 << 26 } else { 0 };
            s.key(&KeyEvent { sym, text, code: e.detail as u32, state: m });
        }
        Event::Expose(e) => {
            if let Some(s) = by_window(e.window) {
                let k = crate::settings::scale() as f32;
                s.damage(&Rect::new(e.x as f32 / k, e.y as f32 / k, e.width as f32 / k, e.height as f32 / k));
                // Olay yoldayken görüntü kaydırılmış olabilir; o zaman boş parça başka yere gitmiştir.
                if s.shifted.get().is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
                    s.damage(&Rect::new(0.0, 0.0, 1e6, 1e6));
                }
            }
        }
        // Kaydırılan görüntünün bir parçası örtülüydü (birleştiricisiz masaüstü).
        Event::GraphicsExposure(e) => {
            if let Some(s) = by_window(e.drawable) {
                s.damage(&Rect::new(0.0, 0.0, 1e6, 1e6));
            }
        }
        Event::ConfigureNotify(e) => {
            if let Some(s) = by_window(e.window) {
                let k = crate::settings::scale();
                if e.response_type & 0x80 != 0 {
                    s.pos.set((e.x as i32, e.y as i32));
                } else if s.kind == Kind::Toplevel {
                    s.pos.set(x.root_pos(s.win));
                }
                let n = (e.width as i32 / k, e.height as i32 / k);
                if s.kind == Kind::Toplevel && s.size.replace(n) != n {
                    s.set_input_region();
                    let f = s.on_size.borrow().clone();
                    if let Some(f) = f {
                        f();
                    }
                    s.root.queue_resize();
                    s.damage_all();
                }
            }
        }
        Event::PropertyNotify(e) => {
            if let Some(s) = by_window(e.window) {
                if e.atom == x.a._NET_WM_STATE || e.atom == x.a._GTK_EDGE_CONSTRAINTS {
                    let f = s.on_state.borrow().clone();
                    if let Some(f) = f {
                        f();
                    }
                }
            } else {
                crate::settings::property_changed(e.window, e.atom);
            }
        }
        Event::FocusIn(e) => {
            if e.mode != NotifyMode::GRAB && e.mode != NotifyMode::UNGRAB && e.detail != NotifyDetail::POINTER {
                if let Some(s) = by_window(e.event).filter(|s| s.kind == Kind::Toplevel) {
                    s.set_active(true);
                }
            }
        }
        Event::FocusOut(e) => {
            if e.mode != NotifyMode::GRAB && e.mode != NotifyMode::UNGRAB && e.detail != NotifyDetail::POINTER {
                if let Some(s) = by_window(e.event).filter(|s| s.kind == Kind::Toplevel) {
                    s.set_active(false);
                }
            }
        }
        Event::ClientMessage(e) => {
            if e.type_ == x.a.WM_PROTOCOLS {
                let d = e.data.as_data32();
                if d[0] == x.a._NET_WM_PING {
                    x.client_message(x.root, x.root, x.a.WM_PROTOCOLS, d, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
                    let _ = x.conn.flush();
                } else if let Some(s) = by_window(e.window) {
                    if d[0] == x.a.WM_DELETE_WINDOW {
                        let f = s.on_close.borrow().clone();
                        if let Some(f) = f {
                            f();
                        }
                    } else if d[0] == x.a._NET_WM_SYNC_REQUEST {
                        s.sync.set((s.sync.get().0, Some((d[3] as i64) << 32 | d[2] as i64)));
                    }
                }
            } else {
                xdnd(&e);
            }
        }
        Event::PresentCompleteNotify(e) => {
            if let Some(s) = by_window(e.window) {
                if e.serial == s.serial.get() {
                    s.wait.set(None);
                }
            }
        }
        Event::SelectionRequest(e) => {
            x.selection_request(&e);
            let _ = x.conn.flush();
        }
        Event::SelectionClear(e) => x.selection_clear(e.selection),
        Event::SelectionNotify(e) => x.selection_notify(&e),
        Event::MappingNotify(e) => {
            if e.request == Mapping::KEYBOARD {
                x.reload_keymap();
            }
        }
        Event::XinputDeviceChanged(_) | Event::XinputHierarchy(_) => x.devices_changed(),
        _ => {}
    }
}

/// İçerik birazdan geleceği için ara kareyi atlar: pencere en çok `max` süre çizilmez.
pub fn hold(w: &Widget, max: Duration) {
    if let Some(s) = w.surface() {
        s.hold.set(Some(Instant::now() + max));
    }
}
pub fn release(w: &Widget) {
    if let Some(s) = w.surface() {
        s.hold.set(None);
    }
}

/// `Surface::shift`
pub fn shift(w: &Widget, dx: i32, dy: i32, fixed: &[Rect]) {
    if w.is_mapped() {
        if let Some(s) = w.surface() {
            s.shift(w, dx, dy, fixed);
        }
    }
}

/// Bekleyen her şeyi işler (kısa süreli eşzamanlı bekleme gereken yerler için).
pub fn settle() {
    for s in all() {
        if s.is_mapped() {
            s.relayout();
        }
    }
}
/// Yüzeyin (gölgesiz) içeriğini dokuya çizer.
pub fn render_widget(w: &Widget, r: IRect, scale: i32) -> crate::Texture {
    let (pw, ph) = (r.w().max(1), r.h().max(1));
    let mut buf = vec![0u32; (pw * ph) as usize];
    let mut p = Painter::new(&mut buf, pw as usize, IRect::new(r.x0, r.y0, r.x0 + pw, r.y0 + ph), scale as f32);
    w.render(&mut p);
    drop(p);
    crate::Texture::from_argb(pw, ph, buf)
}
