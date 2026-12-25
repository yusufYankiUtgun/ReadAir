//! Açılır pencereler: Popover, PopoverMenu, MenuButton.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::AtomEnum;

use crate::builder::Builder;
use crate::css::st;
use crate::gdk::Rectangle;
use crate::gfx::{FillRule, PathBuilder, Stroke};
use crate::gio::Menu;
use crate::glib::{self, Signal};
use crate::layout::BoxData;
use crate::paint::Painter;
use crate::surface::{Kind, Surface};
use crate::widget::{Cast, Class, Imp, KeyEvent, Orientation, Press, Widget};
use crate::{widget_class, Align, Button, Image, Label, PolicyType, ScrolledWindow, Separator, Stack, StackTransitionType};
use Orientation::{Horizontal, Vertical};

const TAIL: i32 = 12;
const TAIL_W: i32 = 24;
/// Gölge payı.
const SHADOW: i32 = 30;

/// Kök koordinatlarındaki noktanın ekranı (panel hariç): x, y, en, boy.
pub(crate) fn monitor_at(px: i32, py: i32) -> (i32, i32, i32, i32) {
    let x = crate::x11::x();
    let full = (0, 0, x.screen.0 as i32, x.screen.1 as i32);
    let mon = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| {
            let inside = |m: &&x11rb::protocol::randr::MonitorInfo| {
                px >= m.x as i32 && py >= m.y as i32 && px < m.x as i32 + m.width as i32 && py < m.y as i32 + m.height as i32
            };
            r.monitors.iter().find(inside).or(r.monitors.first()).map(|m| (m.x as i32, m.y as i32, m.width as i32, m.height as i32))
        })
        .unwrap_or(full);
    let a = x.get32(x.root, x.a._NET_WORKAREA);
    if a.len() < 4 {
        return mon;
    }
    let (x0, y0) = (mon.0.max(a[0] as i32), mon.1.max(a[1] as i32));
    let (x1, y1) = ((mon.0 + mon.2).min((a[0] + a[2]) as i32), (mon.1 + mon.3).min((a[1] + a[3]) as i32));
    if x1 - x0 < mon.2 / 2 || y1 - y0 < mon.3 / 2 { mon } else { (x0, y0, x1 - x0, y1 - y0) }
}

pub struct PopData {
    contents: Widget,
    arrow: Widget,
    has_arrow: Cell<bool>,
    /// İstenen yön yukarı mı?
    up: Cell<bool>,
    /// Yer kalmadığı için ters açıldı mı? (Sonuç yön: `up`.)
    above: Cell<bool>,
    tip: Cell<i32>,
    point: Cell<Option<Rectangle>>,
    surface: RefCell<Option<Rc<Surface>>>,
    closed: Signal<dyn Fn(&Popover)>,
    size: Cell<(i32, i32)>,
}
widget_class!(Popover, PopData, Widget);

struct Arrow;
impl Imp for Arrow {
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let Some(pop) = w.parent() else { return };
        let d = pop.data::<PopData>();
        let s = d.contents.style();
        let (ww, h) = (w.width() as f32, w.height() as f32);
        let up = d.above.get();
        // Taban, içerik kenarlığını örtmek için 1 px içeri girer.
        let (base, tip) = if up { (-1.0, h) } else { (h + 1.0, 0.0) };
        let line = |b: f32| {
            let q = PathBuilder::new();
            q.move_to(0.0, b);
            q.line_to(ww / 2.0, tip);
            q.line_to(ww, b);
            q
        };
        let f = line(base);
        f.close();
        p.append_fill(&f.to_path(), FillRule::Winding, &s.bg);
        p.append_stroke(&line(if up { 0.0 } else { h }).to_path(), &Stroke::new(1.0), &s.border_color);
    }
}
impl Imp for PopData {
    fn measure(&self, _w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        let m = self.contents.measure(o, f);
        let t = if o == Vertical && self.has_arrow.get() { TAIL } else { 0 };
        (m.0 + t, m.1 + t)
    }
    fn allocate(&self, _w: &Widget, width: i32, height: i32) {
        let t = if self.has_arrow.get() { TAIL } else { 0 };
        let up = self.above.get();
        self.contents.allocate(0, if up { 0 } else { t }, width, height - t);
        let x = (self.tip.get() - TAIL_W / 2).clamp(10.min((width - TAIL_W).max(0)), (width - TAIL_W - 10).max(0));
        self.arrow.allocate(x, if up { height - t } else { 0 }, TAIL_W, TAIL);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if let Some(m) = w.try_data::<MenuData>() {
            if m.key(w, e) {
                return true;
            }
        }
        if e.sym == 0xff1b {
            Popover::from_widget(w.clone()).popdown();
            return true;
        }
        false
    }
    fn dispose(&self, _w: &Widget) {
        self.closed.clear();
    }
}
impl Popover {
    fn make(chain: &'static [&'static str], data: Vec<Box<dyn std::any::Any>>) -> Widget {
        let d = PopData {
            contents: Widget::part("contents"),
            arrow: Widget::part_with("arrow", Box::new(Arrow)),
            has_arrow: Cell::new(true),
            up: Cell::new(false),
            above: Cell::new(false),
            tip: Cell::new(0),
            point: Cell::new(None),
            surface: RefCell::new(None),
            closed: Signal::default(),
            size: Cell::new((0, 0)),
        };
        let (c, a) = (d.contents.clone(), d.arrow.clone());
        let w = Widget::create(chain, "popover", Box::new(d), data);
        w.add_css_class("background");
        w.add(&c);
        w.add(&a);
        w
    }
    pub fn new() -> Self {
        Popover::from_widget(Self::make(&["Popover", "Widget"], vec![]))
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        let b = &self.d().contents;
        for k in b.kids() {
            k.unparent();
        }
        if let Some(c) = c {
            b.add(c.as_ref());
        }
    }
    pub fn child(&self) -> Option<Widget> {
        self.d().contents.first_child()
    }
    pub fn set_has_arrow(&self, on: bool) {
        self.d().has_arrow.set(on);
        self.d().arrow.set_visible(on);
    }
    pub fn set_pointing_to(&self, r: Option<&Rectangle>) {
        self.d().point.set(r.copied());
    }
    pub(crate) fn set_up(&self, up: bool) {
        self.d().up.set(up);
    }
    pub fn connect_closed<F: Fn(&Popover) + 'static>(&self, f: F) {
        self.d().closed.add(Rc::new(f));
    }
    pub fn is_open(&self) -> bool {
        self.d().surface.borrow().is_some()
    }
    /// GTK'deki gibi: kapalı açılır pencere görünür sayılmaz.
    pub fn is_visible(&self) -> bool {
        self.is_open()
    }
    /// Boyutu ve konumu içeriğe göre yeniler.
    fn place(&self) {
        let d = self.d();
        let Some(s) = d.surface.borrow().clone() else { return };
        let Some(p) = self.parent() else { return };
        let Some(ps) = p.surface() else { return };
        let k = crate::settings::scale();
        let r = match d.point.get() {
            Some(q) => {
                let o = p.origin();
                (o.0 as i32 + q.x, o.1 as i32 + q.y, q.w, q.h)
            }
            None => {
                let b = p.abs_rect();
                (b.x as i32, b.y as i32, b.w as i32, b.h as i32)
            }
        };
        let o = if ps.kind == Kind::Toplevel { crate::x11::x().root_pos(ps.win) } else { ps.pos.get() };
        let r = (o.0 / k + r.0, o.1 / k + r.1, r.2, r.3);
        let m = monitor_at((r.0 + r.2 / 2) * k, (r.1 + r.3 / 2) * k);
        let m = (m.0 / k, m.1 / k, m.2 / k, m.3 / k);
        // Açan pencerenin sınırları içinde tut. Bağlam menülerinin
        // işaretçisi yine tıklanan noktayı izler.
        let parent = self.root().filter(|_| ps.kind == Kind::Toplevel).map(|w| w.abs_rect());
        let bounds = parent.map(|b| (o.0 / k + b.x as i32 + 8, b.w as i32 - 16));
        let available = bounds.map_or(m.2, |(_, width)| width.min(m.2));
        self.toggle_class("compact", available < 440);
        let (min, natural) = self.measure(Horizontal, -1);
        let w = natural.min(available.max(min)).min(m.2);
        let mut h = self.measure(Vertical, w).1.min(m.3);
        // Uzun menü kısa pencerede kayar. Araç çubuğu düğmesi ile
        // pencerenin alt kenarı arasında en az birkaç satır bırak.
        if d.point.get().is_none() && (self.has_css_class("menu") || self.has_css_class("theme-popover")) {
            if let Some(b) = parent {
                let top = o.1 / k + b.y as i32;
                let space = (top + b.h as i32 - r.1 - r.3).max(r.1 - top);
                let limit = (space - 8).max(150);
                self.toggle_class("scrolling", h > limit);
                h = h.min(limit);
            }
        }
        let (below, above) = (m.1 + m.3 - (r.1 + r.3), r.1 - m.1);
        let mut up = d.up.get();
        if (if up { above } else { below }) < h && (if up { below } else { above }) > (if up { above } else { below }) {
            up = !up;
        }
        d.above.set(up);
        let x = match self.halign() {
            Align::Start => r.0,
            Align::End => r.0 + r.2 - w,
            _ => r.0 + r.2 / 2 - w / 2,
        };
        let x = match bounds {
            Some((start, width)) if width >= w => x.clamp(start, start + width - w),
            _ => x,
        };
        let x = x.clamp(m.0, (m.0 + m.2 - w).max(m.0));
        let y = if up { r.1 - h } else { r.1 + r.3 };
        let y = y.clamp(m.1, (m.1 + m.3 - h).max(m.1));
        d.tip.set(r.0 + r.2 / 2 - x);
        if d.size.replace((w, h)) != (w, h) {
            s.resize(w + 2 * SHADOW, h + 2 * SHADOW);
        }
        let at = ((x - SHADOW) * k, (y - SHADOW) * k);
        if s.pos.get() != at {
            s.move_to(at.0, at.1);
        }
    }
    pub fn popup(&self) {
        let d = self.d();
        if self.is_open() || self.parent().is_none_or(|p| !p.is_mapped()) {
            return;
        }
        crate::tooltip::hide();
        if let Some(m) = self.try_data::<MenuData>() {
            m.build(self);
        }
        self.clear_style();
        d.size.set((0, 0));
        let s = Surface::new(self, Kind::Popup, 1 + 2 * SHADOW, 1 + 2 * SHADOW, [SHADOW; 4]);
        let x = crate::x11::x();
        x.prop32(s.win, x.a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[x.a._NET_WM_WINDOW_TYPE_POPUP_MENU]);
        if let Some(p) = self.root().and_then(|r| r.surface()) {
            x.prop32(s.win, u32::from(AtomEnum::WM_TRANSIENT_FOR), AtomEnum::WINDOW, &[p.win]);
        }
        let w = self.downgrade();
        *s.on_close.borrow_mut() = Some(Rc::new(move || {
            if let Some(p) = w.upgrade() {
                p.popdown();
            }
        }));
        let w = self.downgrade();
        *s.on_layout.borrow_mut() = Some(Rc::new(move || {
            if let Some(p) = w.upgrade() {
                p.place();
            }
        }));
        let w = self.downgrade();
        *s.on_key.borrow_mut() = Some(Rc::new(move |e| w.upgrade().and_then(|p| p.root()).is_some_and(|r| crate::app::accel_key(&r, e))));
        *d.surface.borrow_mut() = Some(s.clone());
        s.focus_visible.set(false);
        self.place();
        s.map();
        crate::surface::grab(&s);
        if self.try_data::<MenuData>().is_none() {
            // İlk odaklanabilir öğe (klavye ile kullanım için).
            if let Some(t) = d.contents.focus_target() {
                s.set_focus(Some(&t));
            }
        }
        self.notify("open");
    }
    pub fn popdown(&self) {
        let d = self.d();
        let Some(s) = d.surface.borrow_mut().take() else { return };
        // Üstündeki (iç içe) açılır pencereler önce kapanır.
        while let Some(t) = crate::surface::open_popup().filter(|t| t.win != s.win) {
            let f = t.on_close.borrow().clone();
            match f {
                Some(f) => f(),
                None => break,
            }
        }
        s.destroy();
        crate::surface::regrab();
        if let Some(m) = self.try_data::<MenuData>() {
            m.drop_pages(self);
        }
        self.notify("open");
        for f in d.closed.list() {
            f(self);
        }
    }
}

// ---------------------------------------------------------------- menü

#[derive(Default)]
pub struct MenuData {
    model: RefCell<Option<Menu>>,
    custom: RefCell<Vec<(String, Widget)>>,
    stack: RefCell<Option<Stack>>,
    active: RefCell<Option<Widget>>,
    n: Cell<u32>,
}
widget_class!(PopoverMenu, MenuData, Popover, Widget);

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Normal,
    /// Alt menüyü açar.
    Open,
    Back,
}
/// Menü öğesi.
struct Model {
    bx: BoxData,
    role: Role,
    page: String,
    mark: Option<Image>,
}
impl Imp for Model {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        self.bx.measure(w, o, f)
    }
    fn allocate(&self, w: &Widget, a: i32, b: i32) {
        self.bx.allocate(w, a, b);
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button == 1 && w.is_sensitive() {
            w.set_state(st::ACTIVE, true);
        }
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        w.set_state(st::ACTIVE, w.contains(x, y) && w.is_sensitive());
    }
    fn release(&self, w: &Widget, e: &Press) {
        w.set_state(st::ACTIVE, false);
        if w.contains(e.x, e.y) && w.is_sensitive() {
            self.click(w);
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
    }
    fn state_changed(&self, w: &Widget) {
        let Some(m) = w.ancestor_of::<PopoverMenu>() else { return };
        let hover = w.has_state(st::HOVER) && w.is_sensitive();
        let act = m.d().active.borrow().as_ref() == Some(w);
        if hover && !act {
            m.d().activate(Some(w));
        } else if !hover && act && !w.has_state(st::SELECTED) {
            m.d().activate(None);
        }
    }
    fn motion(&self, w: &Widget, _x: f64, _y: f64) {
        if let Some(m) = w.ancestor_of::<PopoverMenu>() {
            if w.is_sensitive() {
                m.d().activate(Some(w));
            }
        }
    }
    fn leave(&self, w: &Widget) {
        if let Some(m) = w.ancestor_of::<PopoverMenu>() {
            if m.d().active.borrow().as_ref() == Some(w) {
                m.d().activate(None);
            }
        }
    }
    fn set_bool(&self, _w: &Widget, n: &str, v: bool) {
        if let (Some(m), "action-state") = (&self.mark, n) {
            m.set_state(st::CHECKED, v);
        }
    }
}
impl Model {
    fn click(&self, w: &Widget) {
        let Some(m) = w.ancestor_of::<PopoverMenu>() else { return };
        match self.role {
            Role::Normal => {
                let a = crate::actions::bound(w);
                m.popdown();
                crate::actions::run(a);
            }
            Role::Open | Role::Back => m.d().show(&self.page, self.role == Role::Back),
        }
    }
}
fn model_button(role: Role, page: &str, mark: Option<&'static str>, space: bool, label: &str) -> Widget {
    let trailing = mark == Some("check");
    let mark = mark.map(|t| Image::part(t, &[]));
    let blank = (mark.is_none() && space).then(|| {
        let i = Image::part("check", &[]);
        i.set_opacity(0.0);
        i
    });
    let l = Label::builder().label(label).xalign(if role == Role::Back { 0.5 } else { 0.0 }).hexpand(true).build();
    let d = Model { bx: BoxData::row(), role, page: page.to_string(), mark: mark.clone() };
    let w = Widget::part_with("modelbutton", Box::new(d));
    w.add_css_class("flat");
    if role == Role::Back {
        w.add_css_class("title");
        w.add(&Image::part("arrow", &["left"]));
    }
    if trailing { w.add(&l); }
    for i in mark.iter().chain(blank.iter()) {
        i.set_valign(Align::Center);
        w.add(i);
    }
    if !trailing { w.add(&l); }
    w
}
impl MenuData {
    /// Etkin (vurgulu) öğe.
    fn activate(&self, w: Option<&Widget>) {
        let old = std::mem::replace(&mut *self.active.borrow_mut(), w.cloned());
        if old.as_ref() == w {
            return;
        }
        if let Some(o) = old {
            o.set_state(st::SELECTED, false);
        }
        if let Some(w) = w {
            w.set_state(st::SELECTED, true);
            crate::scroll::reveal(w);
        }
    }
    fn show(&self, page: &str, back: bool) {
        self.activate(None);
        let s = self.stack.borrow().clone();
        if let Some(s) = s {
            s.set_visible_child_full(page, if back { StackTransitionType::SlideRight } else { StackTransitionType::SlideLeft });
        }
    }
    fn build(&self, pop: &Popover) {
        let Some(m) = self.model.borrow().clone() else { return };
        let stack = Stack::new();
        stack.set_homogeneous(false);
        stack.set_transition_duration(200);
        *self.stack.borrow_mut() = Some(stack.clone());
        self.n.set(0);
        self.page(&stack, &m, "main", None);
        stack.set_visible_child_full("main", StackTransitionType::None);
        let sw = ScrolledWindow::builder().child(&stack).hscrollbar_policy(PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).build();
        sw.add_css_class("persistent-scrollbars");
        pop.set_child(Some(&sw));
    }
    fn page(&self, stack: &Stack, m: &Menu, name: &str, back: Option<(&str, &str)>) {
        let bx = crate::Box::new(Vertical, 0);
        if let Some((label, to)) = back {
            bx.append(&model_button(Role::Back, to, None, false, label));
        }
        let mut subs = Vec::new();
        let marks = Self::has_marks(pop_of(stack).as_ref(), m, self);
        self.fill(&bx, m, name, marks, &mut subs);
        // Önce sayfa ağaca girsin ki eylemler çözülsün.
        stack.add_named(&bx, Some(name));
        for (sub, label, id) in subs {
            self.page(stack, &sub, &id, Some((&label, name)));
        }
    }
    /// Seçim gruplarında yazıları radyo işaretine göre hizala. Aç/kapat işareti sağdadır.
    fn has_marks(at: Option<&Widget>, m: &Menu, me: &MenuData) -> bool {
        let at = at.cloned().or_else(|| me.stack.borrow().as_ref().and_then(|s| s.root()));
        m.items().iter().any(|i| {
            i.section.as_ref().is_some_and(|s| Self::has_marks(at.as_ref(), s, me)) || i.action.as_ref().is_some_and(|a| me.role(at.as_ref(), a, i.target.is_some()) == Some("radio"))
        })
    }
    fn role(&self, at: Option<&Widget>, action: &str, target: bool) -> Option<&'static str> {
        let a = at.and_then(|w| w.find_action(action)).or_else(|| self.owner().and_then(|w| w.find_action(action)))?;
        a.state()?;
        Some(if target { "radio" } else { "check" })
    }
    fn owner(&self) -> Option<Widget> {
        OWNER.with(|o| o.borrow().upgrade())
    }
    fn fill(&self, bx: &crate::Box, m: &Menu, page: &str, marks: bool, subs: &mut Vec<(Menu, String, String)>) {
        for i in m.items() {
            if let Some(s) = &i.section {
                if s.n_items() == 0 {
                    continue;
                }
                if let Some(t) = &i.label {
                    if bx.first_child().is_some() {
                        bx.append(&Separator::new(Horizontal));
                    }
                    let l = Label::builder().label(t).xalign(0.0).build();
                    l.add_css_class("title");
                    bx.append(&l);
                } else if bx.first_child().is_some() {
                    bx.append(&Separator::new(Horizontal));
                }
                self.fill(bx, s, page, marks, subs);
                continue;
            }
            if let Some(c) = &i.custom {
                if let Some((_, w)) = self.custom.borrow().iter().find(|x| x.0 == *c) {
                    bx.append(w);
                }
                continue;
            }
            let label = i.label.clone().unwrap_or_default();
            if let Some(s) = &i.submenu {
                self.n.set(self.n.get() + 1);
                let id = format!("alt{}", self.n.get());
                let b = model_button(Role::Open, &id, None, marks, &label);
                b.add(&Image::part("arrow", &["right"]));
                bx.append(&b);
                subs.push((s.clone(), label, id));
                continue;
            }
            let action = i.action.clone().unwrap_or_default();
            let b = model_button(Role::Normal, "", self.role(None, &action, i.target.is_some()), marks, &label);
            if i.destructive {
                b.add_css_class("destructive");
            }
            let accel = i.accel.as_deref().map(crate::keys::accel_label).or_else(|| crate::app::accel_label(&action, i.target.as_ref()));
            if let Some(a) = accel {
                let l = Label::new(Some(&a));
                l.set_css_name("accelerator");
                b.add(&l);
            }
            crate::actions::set_name(&b, Some(&action));
            if i.target.is_some() {
                crate::actions::set_target(&b, i.target.as_ref());
            }
            bx.append(&b);
        }
    }
    /// Kapalı menü bellek tutmaz; özel öğeler saklanır.
    fn drop_pages(&self, pop: &Popover) {
        self.activate(None);
        for (_, w) in self.custom.borrow().iter() {
            w.unparent();
        }
        *self.stack.borrow_mut() = None;
        pop.set_child(None::<&Widget>);
    }
    fn items(&self) -> Vec<Widget> {
        fn walk(w: &Widget, out: &mut Vec<Widget>) {
            if w.css_name() == "modelbutton" || w.is::<Button>() {
                if w.is_visible() && w.is_sensitive() {
                    out.push(w.clone());
                }
                return;
            }
            w.kids().iter().for_each(|k| walk(k, out));
        }
        let mut v = Vec::new();
        if let Some(p) = self.stack.borrow().as_ref().and_then(|s| s.visible_child()) {
            walk(&p, &mut v);
        }
        v
    }
    fn key(&self, _w: &Widget, e: &KeyEvent) -> bool {
        let v = self.items();
        let cur = self.active.borrow().clone();
        let i = cur.as_ref().and_then(|c| v.iter().position(|x| x == c));
        let n = v.len();
        if n == 0 {
            return false;
        }
        match e.sym {
            0xff54 | 0xff99 | 0xff09 => self.activate(v.get(i.map_or(0, |i| (i + 1) % n))),
            0xff52 | 0xff97 | 0xfe20 => self.activate(v.get(i.map_or(n - 1, |i| (i + n - 1) % n))),
            0xff50 | 0xff95 => self.activate(v.first()),
            0xff57 | 0xff9c => self.activate(v.last()),
            0xff0d | 0xff8d | 0x20 => {
                if let Some(c) = &cur {
                    if let Ok(button) = c.clone().downcast::<Button>() {
                        button.emit_clicked();
                        return true;
                    }
                    c.data::<Model>().click(c);
                    if self.stack.borrow().is_some() {
                        self.activate(self.items().first());
                    }
                }
            }
            0xff53 | 0xff98 | 0xff51 | 0xff96 if cur.as_ref().is_some_and(|c| c.is::<Button>()) => {
                let Some(i) = i else { return false };
                let next = if matches!(e.sym, 0xff53 | 0xff98) { (i + 1) % n } else { (i + n - 1) % n };
                if v[next].is::<Button>() { self.activate(v.get(next)); }
            }
            0xff53 | 0xff98 => match &cur {
                Some(c) if c.try_data::<Model>().is_some_and(|d| d.role == Role::Open) => {
                    c.data::<Model>().click(c);
                    self.activate(self.items().first());
                }
                _ => return false,
            },
            0xff51 | 0xff96 => match v.first().filter(|b| b.try_data::<Model>().is_some_and(|d| d.role == Role::Back)) {
                Some(b) => b.data::<Model>().click(b),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}
thread_local! {
    /// Kurulmakta olan menünün bağlı olduğu widget (eylem rollerini bulmak için).
    static OWNER: RefCell<crate::WeakRef<Widget>> = RefCell::new(crate::WeakRef::default());
}
fn pop_of(s: &Stack) -> Option<Widget> {
    s.ancestor("Popover")
}
impl PopoverMenu {
    pub fn from_model(m: Option<&Menu>) -> Self {
        let w = Popover::make(&["PopoverMenu", "Popover", "Widget"], vec![Box::new(MenuData::default())]);
        w.add_css_class("menu");
        let p = PopoverMenu::from_widget(w);
        *p.d().model.borrow_mut() = m.cloned();
        p
    }
    pub fn add_child(&self, w: &impl Class, id: &str) {
        self.d().custom.borrow_mut().push((id.to_string(), w.as_ref().clone()));
    }
    pub fn popup(&self) {
        let up = self.parent();
        OWNER.with(|o| *o.borrow_mut() = up.map(|p| p.weak()).unwrap_or_default());
        Popover::popup(self);
    }
    /// Test: görünen sayfadaki öğe yazıları.
    pub fn labels(&self) -> Vec<String> {
        self.d().items().iter().filter_map(|w| w.kids().into_iter().find_map(|k| k.downcast::<Label>().ok()).map(|l| l.label())).collect()
    }
}
/// `w` üzerinde (x, y) noktasında bir kerelik menü.
pub(crate) fn context_menu(m: &Menu, w: &Widget, x: f64, y: f64) {
    let p = PopoverMenu::from_model(Some(m));
    p.set_parent(w);
    p.set_has_arrow(false);
    p.set_halign(Align::Start);
    p.set_pointing_to(Some(&Rectangle::new(x as i32, y as i32, 1, 1)));
    p.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    p.popup();
    KEEP.with(|k| *k.borrow_mut() = Some(p));
}
thread_local! {
    static KEEP: RefCell<Option<PopoverMenu>> = const { RefCell::new(None) };
}
pub(crate) fn drop_all() {
    KEEP.with(|k| k.borrow_mut().take());
}

// ---------------------------------------------------------------- MenuButton

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArrowType {
    Up,
    Down,
}
pub struct MenuButtonData {
    button: Button,
    pop: RefCell<Option<Popover>>,
    label: RefCell<Option<Label>>,
    up: Cell<bool>,
    primary: Cell<bool>,
}
widget_class!(MenuButton, MenuButtonData, Widget);
impl Imp for MenuButtonData {
    fn dispose(&self, _w: &Widget) {
        if let Some(p) = self.pop.borrow_mut().take() {
            p.popdown();
            p.dispose_tree();
        }
    }
}
impl MenuButton {
    pub fn new() -> Self {
        let b = Button::new();
        b.add_css_class("toggle");
        let d = MenuButtonData { button: b.clone(), pop: RefCell::new(None), label: RefCell::new(None), up: Cell::new(false), primary: Cell::new(false) };
        let w = Widget::create(&["MenuButton", "Widget"], "menubutton", Box::new(d), vec![]);
        w.add(&b);
        let m = MenuButton::from_widget(w);
        let ww = m.downgrade();
        b.connect_clicked(move |_| {
            if let Some(m) = ww.upgrade() {
                m.popup();
            }
        });
        m
    }
    pub fn builder() -> Builder<MenuButton> {
        Builder(MenuButton::new())
    }
    pub fn popup(&self) {
        let Some(p) = self.d().pop.borrow().clone() else { return };
        match p.clone().upcast::<Widget>().downcast::<PopoverMenu>() {
            Ok(m) => m.popup(),
            Err(_) => p.popup(),
        }
    }
    pub fn popdown(&self) {
        if let Some(p) = self.popover() {
            p.popdown();
        }
    }
    pub fn set_icon_name(&self, n: &str) {
        *self.d().label.borrow_mut() = None;
        self.d().button.set_icon_name(n);
    }
    pub fn set_label(&self, t: &str) {
        if let Some(l) = self.d().label.borrow().as_ref() {
            l.set_label(t);
            return;
        }
        let l = Label::builder().label(t).hexpand(true).build();
        let bx = crate::Box::new(Horizontal, 0);
        bx.append(&l);
        bx.append(&Image::part("arrow", &[if self.d().up.get() { "up" } else { "down" }]));
        let b = &self.d().button;
        b.set_child(Some(&bx));
        b.add_css_class("text-button");
        b.add_css_class("arrow-button");
        *self.d().label.borrow_mut() = Some(l);
    }
    pub fn label(&self) -> Option<String> {
        self.d().label.borrow().as_ref().map(|l| l.label())
    }
    pub fn set_popover(&self, p: Option<&impl Class>) {
        let new = p.map(|p| Popover::from_widget(p.as_ref().clone()));
        if let Some(p) = &new {
            p.set_parent(self);
            p.set_up(self.d().up.get());
            let w = self.downgrade();
            let q = p.downgrade();
            p.on_notify(
                "open",
                Rc::new(move || {
                    if let (Some(m), Some(p)) = (w.upgrade(), q.upgrade()) {
                        m.d().button.set_state(st::CHECKED, p.is_open());
                        if let Some(header) = m.ancestor_of::<crate::adw::HeaderBar>() {
                            header.toggle_class("menu-open", p.is_open());
                        }
                    }
                }),
            );
        }
        let old = std::mem::replace(&mut *self.d().pop.borrow_mut(), new);
        if let Some(o) = old {
            o.unparent();
        }
    }
    pub fn popover(&self) -> Option<Popover> {
        self.d().pop.borrow().clone()
    }
    pub fn set_menu_model(&self, m: Option<&Menu>) {
        self.set_popover(Some(&PopoverMenu::from_model(m)));
    }
    pub(crate) fn is_primary(&self) -> bool {
        self.d().primary.get()
    }
}
impl Builder<MenuButton> {
    pub fn icon_name(self, n: &str) -> Self {
        self.0.set_icon_name(n);
        self
    }
    pub fn label(self, t: &str) -> Self {
        self.0.set_label(t);
        self
    }
    pub fn child(self, c: &impl Class) -> Self {
        self.0.d().button.set_child(Some(c));
        self
    }
    pub fn popover(self, p: &impl Class) -> Self {
        self.0.set_popover(Some(p));
        self
    }
    pub fn menu_model(self, m: &Menu) -> Self {
        self.0.set_menu_model(Some(m));
        self
    }
    pub fn primary(self, on: bool) -> Self {
        self.0.d().primary.set(on);
        self
    }
    pub fn direction(self, a: ArrowType) -> Self {
        let up = a == ArrowType::Up;
        self.0.d().up.set(up);
        if let Some(l) = self.0.d().label.borrow().as_ref() {
            if let Some(i) = l.next_sibling() {
                i.toggle_class("up", up);
                i.toggle_class("down", !up);
            }
        }
        if let Some(p) = self.0.popover() {
            p.set_up(up);
        }
        self
    }
}
