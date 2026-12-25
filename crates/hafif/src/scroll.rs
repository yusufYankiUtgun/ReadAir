//! Kaydırma: Adjustment, ScrolledWindow (ince kaydırma çubukları), Viewport.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::builder::Builder;
use crate::css::st;
use crate::gfx::Rect;
use crate::glib::{self, ControlFlow, Signal, SourceId};
use crate::paint::Painter;
use crate::widget::{bin_measure, Class, Imp, Orientation, Press, ScrollEvent, Widget};
use crate::{widget_class, Overflow};
use Orientation::{Horizontal, Vertical};

#[derive(Default)]
struct Adj {
    value: Cell<f64>,
    lower: Cell<f64>,
    upper: Cell<f64>,
    page: Cell<f64>,
    page_inc: Cell<f64>,
    changed: Signal<dyn Fn(&Adjustment)>,
    value_changed: Signal<dyn Fn(&Adjustment)>,
}
#[derive(Clone, Default)]
pub struct Adjustment(Rc<Adj>);
impl PartialEq for Adjustment {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl Adjustment {
    pub fn new(value: f64, lower: f64, upper: f64, _step: f64, page_inc: f64, page: f64) -> Self {
        let a = Adjustment::default();
        a.configure(value, lower, upper, 0.0, page_inc, page);
        a
    }
    pub fn value(&self) -> f64 {
        self.0.value.get()
    }
    pub fn lower(&self) -> f64 {
        self.0.lower.get()
    }
    pub fn upper(&self) -> f64 {
        self.0.upper.get()
    }
    pub fn page_size(&self) -> f64 {
        self.0.page.get()
    }
    pub fn page_increment(&self) -> f64 {
        self.0.page_inc.get()
    }
    fn clamp(&self, v: f64) -> f64 {
        v.min(self.upper() - self.page_size()).max(self.lower())
    }
    pub fn set_value(&self, v: f64) {
        let v = self.clamp(v);
        if self.0.value.replace(v) != v {
            for f in self.0.value_changed.list() {
                f(self);
            }
        }
    }
    pub fn configure(&self, v: f64, lower: f64, upper: f64, _step: f64, page_inc: f64, page: f64) {
        let a = &self.0;
        a.page_inc.set(page_inc);
        let c = a.lower.replace(lower) != lower;
        let c = a.upper.replace(upper) != upper || c;
        let c = a.page.replace(page) != page || c;
        let v = self.clamp(v);
        let vc = a.value.replace(v) != v;
        if c {
            for f in a.changed.list() {
                f(self);
            }
        }
        if vc {
            for f in a.value_changed.list() {
                f(self);
            }
        }
    }
    pub fn connect_changed<F: Fn(&Adjustment) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.0.changed.add(Rc::new(f))
    }
    pub fn connect_value_changed<F: Fn(&Adjustment) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.0.value_changed.add(Rc::new(f))
    }
    pub fn disconnect(&self, id: glib::SignalHandlerId) {
        if !self.0.changed.remove(&id) {
            self.0.value_changed.remove(&id);
        }
    }
    pub(crate) fn clear(&self) {
        self.0.changed.clear();
        self.0.value_changed.clear();
    }
    /// Bir tekerlek çentiğinin kaydırdığı mesafe (GtkScrolledWindow'daki gibi).
    pub fn wheel_step(&self) -> f64 {
        self.page_size().powf(2.0 / 3.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PolicyType {
    Always,
    Automatic,
    Never,
}

/// Kendi kaydıramayan içeriği taşıyan pencere.
pub struct ViewportData {
    h: Adjustment,
    v: Adjustment,
}
impl Imp for ViewportData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        bin_measure(w, o, for_size)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let Some(k) = w.first_child() else { return };
        let s = w.ancestor_of::<ScrolledWindow>();
        let hor = s.as_ref().is_some_and(|s| s.d().hp.get() != PolicyType::Never);
        let cw = if hor { width.max(k.measure(Horizontal, -1).0) } else { width };
        let ver = s.as_ref().is_none_or(|s| s.d().vp.get() != PolicyType::Never);
        let ch = if ver { height.max(k.measure(Vertical, cw).1) } else { height };
        self.h.configure(self.h.value(), 0.0, cw as f64, 0.0, 0.0, width as f64);
        self.v.configure(self.v.value(), 0.0, ch as f64, 0.0, 0.0, height as f64);
        let (x, y) = (-self.h.value().round() as i32, -self.v.value().round() as i32);
        k.scroll_to(x, y, cw, ch, w);
        k.allocate(x, y, cw, ch);
    }
}

pub struct ScrolledData {
    h: Adjustment,
    v: Adjustment,
    hp: Cell<PolicyType>,
    vp: Cell<PolicyType>,
    child: RefCell<Option<Widget>>,
    bars: RefCell<Vec<Widget>>,
    under: RefCell<Option<Widget>>,
    prop_h: Cell<bool>,
    prop_w: Cell<bool>,
    min_h: Cell<i32>,
    max_h: Cell<i32>,
    min_w: Cell<i32>,
    /// Dokunmatik kaydırma izi (zaman, dx, dy) ve atalet.
    track: RefCell<Vec<(Instant, f64, f64)>>,
    kinetic: Cell<Option<(Instant, f64, f64, f64, f64)>>,
    ticking: Cell<bool>,
    hide: RefCell<Option<SourceId>>,
    fade: Cell<Option<Instant>>,
    native: Cell<bool>,
}
widget_class!(ScrolledWindow, ScrolledData, Widget);

/// Kaydırma çubuğu; iz ve başı kendisi yerleştirir.
struct Bar {
    o: Orientation,
    adj: Adjustment,
    grab: Cell<Option<f64>>,
}
const BAR: i32 = 20;
impl Bar {
    fn hovering(&self, w: &Widget) -> bool {
        w.has_css_class("hovering")
    }
    /// Başın iz içindeki (yer, uzunluk) değeri.
    fn slider(&self, len: i32) -> (i32, i32) {
        let a = &self.adj;
        let range = (a.upper() - a.lower()).max(1.0);
        let l = ((a.page_size() / range * len as f64).round() as i32).clamp(40.min(len), len);
        let free = (range - a.page_size()).max(1.0);
        (((a.value() - a.lower()) / free * (len - l) as f64).round() as i32, l)
    }
}
impl Imp for Bar {
    fn measure(&self, _w: &Widget, _o: Orientation, _f: i32) -> (i32, i32) {
        (BAR, BAR)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let Some(t) = w.first_child() else { return };
        let Some(s) = t.first_child() else { return };
        let wide = self.hovering(w);
        let (gap, thick) = if wide { (6, 8) } else { (3, 3) };
        if self.o == Vertical {
            let len = (height - 14).max(1);
            t.allocate(width - gap - thick, 7, thick, len);
            let (p, l) = self.slider(len);
            s.allocate(0, p, thick, l);
        } else {
            let len = (width - 14).max(1);
            t.allocate(7, height - gap - thick, len, thick);
            let (p, l) = self.slider(len);
            s.allocate(p, 0, l, thick);
        }
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button != 1 {
            return false;
        }
        let Some(s) = w.first_child().and_then(|t| t.first_child()) else { return false };
        let b = s.compute_bounds(w).unwrap_or_default();
        let (p, a, l) = if self.o == Vertical { (e.y, b.y as f64, b.h as f64) } else { (e.x, b.x as f64, b.w as f64) };
        if p >= a && p < a + l {
            self.grab.set(Some(p - a));
        } else {
            // İze tıklama başı oraya getirir.
            self.grab.set(Some(l / 2.0));
            self.drag(w, e.x, e.y);
        }
        s.set_state(st::ACTIVE, true);
        w.add_css_class("dragging");
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        let Some(g) = self.grab.get() else { return };
        let (p, len) = if self.o == Vertical { (y, w.height()) } else { (x, w.width()) };
        let len = (len - 14).max(1);
        let (_, l) = self.slider(len);
        let f = ((p - 7.0 - g) / (len - l).max(1) as f64).clamp(0.0, 1.0);
        self.adj.set_value(self.adj.lower() + f * (self.adj.upper() - self.adj.lower() - self.adj.page_size()));
    }
    fn release(&self, w: &Widget, _e: &Press) {
        self.cancel(w);
    }
    fn cancel(&self, w: &Widget) {
        self.grab.set(None);
        w.remove_css_class("dragging");
        if let Some(s) = w.first_child().and_then(|t| t.first_child()) {
            s.set_state(st::ACTIVE, false);
        }
        if let Some(s) = w.ancestor_of::<ScrolledWindow>() {
            s.flash();
        }
    }
    fn motion(&self, w: &Widget, x: f64, y: f64) {
        let near = if self.o == Vertical { x > w.width() as f64 - 20.0 } else { y > w.height() as f64 - 20.0 };
        if near && !self.hovering(w) {
            w.add_css_class("hovering");
            w.queue_allocate();
        }
    }
    fn leave(&self, w: &Widget) {
        if self.grab.get().is_none() {
            w.remove_css_class("hovering");
            w.queue_allocate();
        }
    }
}

impl Imp for ScrolledData {
    fn measure(&self, _w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        let c = self.child.borrow();
        let Some(c) = c.as_ref() else { return (0, 0) };
        let m = c.measure(o, for_size);
        if o == Horizontal {
            let never = self.hp.get() == PolicyType::Never;
            let floor = self.min_w.get().max(if never { m.0 } else { 0 });
            let nat = if never || self.prop_w.get() { m.1.max(floor) } else { floor };
            return (floor, nat);
        }
        let never = self.vp.get() == PolicyType::Never;
        let floor = self.min_h.get().max(if never { m.0 } else { 0 });
        let mut nat = if never || self.prop_h.get() { m.1.max(floor) } else { floor };
        if self.max_h.get() >= 0 {
            nat = nat.min(self.max_h.get()).max(floor);
        }
        (floor, nat)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        if let Some(c) = self.child.borrow().as_ref() {
            c.allocate(0, 0, width, height);
        }
        self.place_bars(w, width, height);
    }
    fn scroll(&self, w: &Widget, e: &ScrollEvent) -> bool {
        if e.stop {
            self.launch(w);
            return true;
        }
        self.kinetic.set(None);
        let (mut dx, mut dy) = (e.dx, e.dy);
        if e.state & 1 != 0 && !e.smooth {
            (dx, dy) = (dy, dx);
        }
        let can = |a: &Adjustment| a.upper() - a.lower() > a.page_size() + 0.5;
        let (ch, cv) = (can(&self.h) && self.hp.get() != PolicyType::Never, can(&self.v) && self.vp.get() != PolicyType::Never);
        if !(ch && dx != 0.0 || cv && dy != 0.0) {
            return false;
        }
        let (mx, my) = (if ch { dx * self.h.wheel_step() } else { 0.0 }, if cv { dy * self.v.wheel_step() } else { 0.0 });
        if e.smooth {
            let now = Instant::now();
            let mut t = self.track.borrow_mut();
            t.retain(|p| now - p.0 < Duration::from_millis(150));
            t.push((now, mx, my));
        }
        self.h.set_value(self.h.value() + mx);
        self.v.set_value(self.v.value() + my);
        true
    }
    fn motion(&self, w: &Widget, _x: f64, _y: f64) {
        ScrolledWindow::from_widget(w.clone()).flash();
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        p.push_clip(&Rect::new(0.0, 0.0, w.width() as f32, w.height() as f32));
        w.draw_kids(p);
        p.pop();
    }
    fn mapped(&self, _w: &Widget, on: bool) {
        if !on {
            self.kinetic.set(None);
            self.ticking.set(false);
            self.fade.set(None);
            if let Some(i) = self.hide.borrow_mut().take() {
                i.remove();
            }
            for b in self.bars.borrow().iter() {
                b.set_opacity(0.0);
                b.set_can_target(false);
            }
        }
    }
    fn dispose(&self, _w: &Widget) {
        self.h.clear();
        self.v.clear();
    }
}
impl ScrolledData {
    fn place_bars(&self, w: &Widget, width: i32, height: i32) {
        let mut fresh = false;
        for (b, a, p, v) in self.bars.borrow().iter().zip([(&self.v, self.vp.get(), true), (&self.h, self.hp.get(), false)]).map(|(b, x)| (b, x.0, x.1, x.2)) {
            let on = p != PolicyType::Never && a.upper() - a.lower() > a.page_size() + 0.5;
            fresh |= on && !b.child_visible();
            b.set_child_visible(on);
            if on {
                if v { b.allocate(width - BAR, 0, BAR, height) } else { b.allocate(0, height - BAR, width, BAR) }
            }
        }
        if let Some(u) = self.under.borrow().as_ref() {
            u.set_child_visible(self.v.value() > self.v.lower() + 0.5);
            u.allocate(0, 0, width, 5.min(height));
        }
        // İçerik kaydırılabilir olunca çubuk kendini bir kez gösterir.
        if fresh || w.has_css_class("persistent-scrollbars") {
            ScrolledWindow::from_widget(w.clone()).flash();
        }
    }
    /// Dokunmatik hareketin son hızıyla kaymayı sürdürür.
    fn launch(&self, w: &Widget) {
        let t = std::mem::take(&mut *self.track.borrow_mut());
        let (Some(a), Some(b)) = (t.first(), t.last()) else { return };
        let dt = (b.0 - a.0).as_secs_f64();
        if dt < 0.005 || b.0.elapsed() > Duration::from_millis(80) {
            return;
        }
        let (vx, vy) = t[1..].iter().fold((0.0, 0.0), |s, p| (s.0 + p.1, s.1 + p.2));
        let (vx, vy) = (vx / dt, vy / dt);
        if vx.hypot(vy) < 50.0 {
            return;
        }
        self.kinetic.set(Some((Instant::now(), self.h.value(), self.v.value(), vx, vy)));
        if self.ticking.replace(true) {
            return;
        }
        w.add_tick_callback(|w, _| {
            let d = w.data::<ScrolledData>();
            let Some((t0, x, y, vx, vy)) = d.kinetic.get() else {
                d.ticking.set(false);
                return ControlFlow::Break;
            };
            const F: f64 = 4.0;
            let e = (-F * t0.elapsed().as_secs_f64()).exp();
            let k = (1.0 - e) / F;
            d.h.set_value(x + vx * k);
            d.v.set_value(y + vy * k);
            if vx.hypot(vy) * e < 5.0 {
                d.kinetic.set(None);
                d.ticking.set(false);
                return ControlFlow::Break;
            }
            ControlFlow::Continue
        });
    }
}
impl ScrolledWindow {
    pub fn new() -> Self {
        let (h, v) = (Adjustment::default(), Adjustment::default());
        let d = ScrolledData {
            h: h.clone(),
            v: v.clone(),
            hp: Cell::new(PolicyType::Automatic),
            vp: Cell::new(PolicyType::Automatic),
            child: RefCell::new(None),
            bars: RefCell::default(),
            under: RefCell::default(),
            prop_h: Cell::new(false),
            prop_w: Cell::new(false),
            min_h: Cell::new(0),
            max_h: Cell::new(-1),
            min_w: Cell::new(0),
            track: RefCell::default(),
            kinetic: Cell::new(None),
            ticking: Cell::new(false),
            hide: RefCell::new(None),
            fade: Cell::new(None),
            native: Cell::new(false),
        };
        let w = Widget::create(&["ScrolledWindow", "Widget"], "scrolledwindow", Box::new(d), vec![]);
        w.set_overflow(Overflow::Visible);
        let d = w.data::<ScrolledData>();
        let u = Widget::part("undershoot");
        u.add_css_class("top");
        u.set_can_target(false);
        w.add(&u);
        *d.under.borrow_mut() = Some(u);
        for (o, a) in [(Vertical, &v), (Horizontal, &h)] {
            let b = Widget::part_with("scrollbar", Box::new(Bar { o, adj: a.clone(), grab: Cell::new(None) }));
            b.add_css_class(if o == Vertical { "vertical" } else { "horizontal" });
            let t = Widget::part("trough");
            t.add(&Widget::part("slider"));
            b.add(&t);
            b.set_opacity(0.0);
            b.set_can_target(false);
            b.set_cursor_from_name(Some("default"));
            w.add(&b);
            d.bars.borrow_mut().push(b);
            for value in [true, false] {
                let ww = w.weak();
                let f = move |_: &Adjustment| {
                    if let Some(w) = ww.upgrade() {
                        let d = w.data::<ScrolledData>();
                        if let (true, Some(c)) = (value && !d.native.get(), d.child.borrow().as_ref()) {
                            c.queue_allocate();
                        }
                        for b in d.bars.borrow().iter() {
                            b.0.touch();
                        }
                        w.queue_allocate();
                        if value {
                            ScrolledWindow::from_widget(w).flash();
                        }
                    }
                };
                if value { a.connect_value_changed(f) } else { a.connect_changed(f) };
            }
        }
        ScrolledWindow::from_widget(w)
    }
    pub fn builder() -> Builder<ScrolledWindow> {
        Builder(ScrolledWindow::new())
    }
    /// Kaydırma çubuklarını gösterir; hareketsizlikte söner.
    pub(crate) fn flash(&self) {
        let d = self.d();
        d.fade.set(None);
        for b in d.bars.borrow().iter() {
            if b.child_visible() {
                b.set_opacity(1.0);
                b.set_can_target(true);
            }
        }
        if let Some(i) = d.hide.borrow_mut().take() {
            i.remove();
        }
        // Kısa menülerde alttaki eylemler, fare kıpırdamadan da keşfedilebilsin.
        if self.has_css_class("persistent-scrollbars") {
            return;
        }
        let w = self.downgrade();
        *d.hide.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(2000), move || {
            let Some(s) = w.upgrade() else { return };
            s.d().hide.borrow_mut().take();
            let busy = s.d().bars.borrow().iter().any(|b| b.has_css_class("hovering") || b.has_css_class("dragging"));
            if busy {
                s.flash();
                return;
            }
            for b in s.d().bars.borrow().iter() {
                b.set_can_target(false);
            }
            // Bir saniyede söner; yeni hareket (`flash`) sönmeyi iptal eder.
            let t0 = Instant::now();
            s.d().fade.set(Some(t0));
            s.add_tick_callback(move |w, _| {
                let d = w.data::<ScrolledData>();
                if d.fade.get() != Some(t0) {
                    return ControlFlow::Break;
                }
                let left = 1.0 - t0.elapsed().as_secs_f64();
                for b in d.bars.borrow().iter() {
                    b.set_opacity(left.max(0.0));
                }
                if left <= 0.0 {
                    d.fade.set(None);
                    return ControlFlow::Break;
                }
                ControlFlow::Continue
            });
        }));
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        let d = self.d();
        if let Some(o) = d.child.borrow_mut().take() {
            o.unparent();
        }
        let Some(c) = c.map(|c| c.as_ref()) else { return };
        let native = c.imp().set_adjustments(c, &d.h, &d.v);
        d.native.set(native);
        let k = if native {
            c.clone()
        } else {
            let v = Widget::part_with("viewport", Box::new(ViewportData { h: d.h.clone(), v: d.v.clone() }));
            v.set_overflow(Overflow::Hidden);
            v.add(c);
            v
        };
        self.insert_kid(&k, Some(0));
        *d.child.borrow_mut() = Some(k);
    }
    pub fn vadjustment(&self) -> Adjustment {
        self.d().v.clone()
    }
    pub fn hadjustment(&self) -> Adjustment {
        self.d().h.clone()
    }
    pub fn set_policy(&self, h: PolicyType, v: PolicyType) {
        self.d().hp.set(h);
        self.d().vp.set(v);
        self.queue_resize();
    }
    pub fn set_propagate_natural_height(&self, on: bool) {
        self.d().prop_h.set(on);
    }
    pub fn set_propagate_natural_width(&self, on: bool) {
        self.d().prop_w.set(on);
    }
    pub fn set_max_content_height(&self, h: i32) {
        self.d().max_h.set(h);
        self.queue_resize();
    }
}
impl Builder<ScrolledWindow> {
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
    pub fn hscrollbar_policy(self, p: PolicyType) -> Self {
        self.0.d().hp.set(p);
        self
    }
    pub fn vscrollbar_policy(self, p: PolicyType) -> Self {
        self.0.d().vp.set(p);
        self
    }
    pub fn min_content_height(self, h: i32) -> Self {
        self.0.d().min_h.set(h);
        self
    }
    pub fn max_content_height(self, h: i32) -> Self {
        self.0.d().max_h.set(h);
        self
    }
    pub fn min_content_width(self, h: i32) -> Self {
        self.0.d().min_w.set(h);
        self
    }
    pub fn propagate_natural_height(self, on: bool) -> Self {
        self.0.d().prop_h.set(on);
        self
    }
    pub fn propagate_natural_width(self, on: bool) -> Self {
        self.0.d().prop_w.set(on);
        self
    }
}

/// Odaklanan widget görünmüyorsa çevreleyen kaydırma alanlarını kaydırır.
pub(crate) fn reveal(w: &Widget) {
    let mut p = w.parent();
    while let Some(x) = p {
        if let Some(d) = x.try_data::<ScrolledData>() {
            if !d.native.get() {
                if let (Some(b), (ww, hh)) = (w.compute_bounds(&x), (x.width() as f32, x.height() as f32)) {
                    for (a, lo, hi, size) in [(&d.h, b.x, b.r(), ww), (&d.v, b.y, b.b(), hh)] {
                        if lo < 0.0 {
                            a.set_value(a.value() + lo as f64);
                        } else if hi > size {
                            a.set_value(a.value() + (hi - size).min(lo) as f64);
                        }
                    }
                }
            }
        }
        p = x.parent();
    }
}
