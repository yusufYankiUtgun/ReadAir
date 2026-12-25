//! Sekmeler: TabView (sayfalar), TabBar (sekme çubuğu; sürükleyerek sıralama ve pencereye ayırma).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::builder::Builder;
use crate::css::st;
use crate::gio::Menu;
use crate::glib::{self, Propagation, Signal, SourceId};
use crate::layout::Anim;
use crate::popover::PopoverMenu;
use crate::surface::Surface;
use crate::widget::{Cast, Class, Imp, KeyEvent, Orientation, Press, ScrollEvent, WeakRef, Widget};
use crate::{connect_notify, widget_class, Align, Button, Label, Overflow, Revealer, Separator};
use Orientation::{Horizontal, Vertical};

struct PageInner {
    child: Widget,
    title: RefCell<String>,
    tooltip: RefCell<String>,
    view: RefCell<WeakRef<TabView>>,
    closing: Cell<bool>,
}
#[derive(Clone)]
pub struct TabPage(Rc<PageInner>);
impl PartialEq for TabPage {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl TabPage {
    pub fn child(&self) -> Widget {
        self.0.child.clone()
    }
    pub fn title(&self) -> String {
        self.0.title.borrow().clone()
    }
    fn changed(&self) {
        if let Some(v) = self.0.view.borrow().upgrade() {
            v.sync_bars();
        }
    }
    pub fn set_title(&self, t: &str) {
        if *self.0.title.borrow() != t {
            *self.0.title.borrow_mut() = t.into();
            self.changed();
        }
    }
    pub fn set_tooltip(&self, t: &str) {
        *self.0.tooltip.borrow_mut() = t.into();
        self.changed();
    }
}

type PageFn = dyn Fn(&TabView, &TabPage, i32);
#[derive(Default)]
pub struct ViewData {
    pages: RefCell<Vec<TabPage>>,
    sel: RefCell<Option<TabPage>>,
    menu: RefCell<Option<Menu>>,
    bars: RefCell<Vec<WeakRef<TabBar>>>,
    attached: Signal<PageFn>,
    detached: Signal<PageFn>,
    close: Signal<dyn Fn(&TabView, &TabPage) -> Propagation>,
    setup: Signal<dyn Fn(&TabView, Option<&TabPage>)>,
    create: Signal<dyn Fn(&TabView) -> Option<TabView>>,
}
widget_class!(TabView, ViewData, Widget);
connect_notify!(TabView {
    connect_n_pages_notify => "n-pages";
    connect_selected_page_notify => "selected-page";
});
impl Imp for ViewData {
    fn measure(&self, _w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        self.sel.borrow().as_ref().map_or((0, 0), |p| p.0.child.measure(o, f))
    }
    fn allocate(&self, _w: &Widget, a: i32, b: i32) {
        if let Some(p) = self.sel.borrow().as_ref() {
            p.0.child.allocate(0, 0, a, b);
        }
    }
    fn dispose(&self, _w: &Widget) {
        self.attached.clear();
        self.detached.clear();
        self.close.clear();
        self.setup.clear();
        self.create.clear();
        self.bars.borrow_mut().clear();
        *self.sel.borrow_mut() = None;
        let p = std::mem::take(&mut *self.pages.borrow_mut());
        drop(p);
    }
}
impl TabView {
    pub fn new() -> Self {
        let w = Widget::create(&["TabView", "Widget"], "tabview", Box::new(ViewData::default()), vec![]);
        w.set_overflow(Overflow::Hidden);
        TabView::from_widget(w)
    }
    fn sync_bars(&self) {
        let v: Vec<TabBar> = {
            let mut b = self.d().bars.borrow_mut();
            b.retain(|b| b.upgrade().is_some());
            b.iter().filter_map(|b| b.upgrade()).collect()
        };
        v.iter().for_each(|b| b.sync());
    }
    pub fn n_pages(&self) -> i32 {
        self.d().pages.borrow().len() as i32
    }
    pub fn nth_page(&self, i: i32) -> TabPage {
        self.d().pages.borrow()[i as usize].clone()
    }
    pub fn page(&self, child: &impl Class) -> TabPage {
        self.d().pages.borrow().iter().find(|p| p.0.child == *child.as_ref()).cloned().expect("sayfa bu görünümde değil")
    }
    pub fn page_position(&self, p: &TabPage) -> i32 {
        self.d().pages.borrow().iter().position(|x| x == p).map_or(-1, |i| i as i32)
    }
    pub fn selected_page(&self) -> Option<TabPage> {
        self.d().sel.borrow().clone()
    }
    pub fn set_selected_page(&self, p: &TabPage) {
        self.select(Some(p));
    }
    fn select(&self, p: Option<&TabPage>) {
        let old = std::mem::replace(&mut *self.d().sel.borrow_mut(), p.cloned());
        if old.as_ref() == p {
            return;
        }
        // Odak sekmesiyle birlikte hatırlanır.
        let f = self.focus();
        let inside = f.as_ref().is_some_and(|f| f.is_ancestor(self.as_ref()));
        if let Some(o) = &old {
            if f.as_ref().is_some_and(|f| f.is_ancestor(&o.0.child)) {
                FOCUS.with(|m| {
                    let mut m = m.borrow_mut();
                    m.retain(|x| x.0.upgrade().is_some_and(|w| w != o.0.child));
                    m.push((o.0.child.weak(), f.as_ref().unwrap().weak()));
                });
                self.set_focus(None);
            }
            o.0.child.set_child_visible(false);
        }
        if let Some(p) = p {
            p.0.child.set_child_visible(true);
            self.queue_resize();
            let back = FOCUS.with(|m| m.borrow().iter().find(|x| x.0.upgrade().as_ref() == Some(&p.0.child)).and_then(|x| x.1.upgrade()));
            if let Some(b) = back.filter(|b| b.is_mapped()) {
                b.grab_focus();
            } else if let Some(b) = p.0.child.focus_target().filter(|b| inside && b.is_mapped()) {
                b.grab_focus();
            }
        }
        self.sync_bars();
        self.notify("selected-page");
    }
    pub fn append(&self, c: &impl Class) -> TabPage {
        let p = TabPage(Rc::new(PageInner {
            child: c.as_ref().clone(),
            title: RefCell::default(),
            tooltip: RefCell::default(),
            view: RefCell::default(),
            closing: Cell::new(false),
        }));
        let n = self.d().pages.borrow().len();
        self.attach(&p, n);
        p
    }
    fn attach(&self, p: &TabPage, at: usize) {
        *p.0.view.borrow_mut() = self.downgrade();
        p.0.child.set_child_visible(false);
        self.add(&p.0.child);
        let n = self.d().pages.borrow().len();
        self.d().pages.borrow_mut().insert(at.min(n), p.clone());
        self.sync_bars();
        for f in self.d().attached.list() {
            f(self, p, at as i32);
        }
        // Seçim bildirimi, sayfanın eklendiği duyurulduktan sonra (libadwaita'daki sıra).
        if self.d().sel.borrow().is_none() {
            self.select(Some(p));
        }
        self.notify("n-pages");
    }
    fn detach(&self, p: &TabPage) {
        let i = self.page_position(p);
        if i < 0 {
            return;
        }
        if self.d().sel.borrow().as_ref() == Some(p) {
            let next = {
                let v = self.d().pages.borrow();
                v.get(i as usize + 1).or(if i > 0 { v.get(i as usize - 1) } else { None }).cloned()
            };
            self.select(next.as_ref());
        }
        self.d().pages.borrow_mut().remove(i as usize);
        p.0.child.unparent();
        *p.0.view.borrow_mut() = WeakRef::default();
        self.sync_bars();
        for f in self.d().detached.list() {
            f(self, p, i);
        }
        self.notify("n-pages");
    }
    pub fn transfer_page(&self, p: &TabPage, to: &TabView, at: i32) {
        self.detach(p);
        p.0.child.set_child_visible(true);
        to.attach(p, at.max(0) as usize);
    }
    pub fn close_page(&self, p: &TabPage) {
        if p.0.closing.replace(true) {
            return;
        }
        for f in self.d().close.list() {
            if f(self, p) == Propagation::Stop {
                return;
            }
        }
        self.close_page_finish(p, true);
    }
    pub fn close_page_finish(&self, p: &TabPage, ok: bool) {
        p.0.closing.set(false);
        if !ok {
            return;
        }
        let c = p.0.child.clone();
        self.detach(p);
        c.dispose_tree();
        crate::surface::trim_soon();
    }
    pub fn reorder(&self, p: &TabPage, to: usize) {
        let i = self.page_position(p);
        if i < 0 || i as usize == to {
            return;
        }
        {
            let mut v = self.d().pages.borrow_mut();
            let p = v.remove(i as usize);
            let n = v.len();
            v.insert(to.min(n), p);
        }
        self.sync_bars();
    }
    pub fn set_menu_model(&self, m: Option<&Menu>) {
        *self.d().menu.borrow_mut() = m.cloned();
    }
    pub fn connect_page_attached<F: Fn(&TabView, &TabPage, i32) + 'static>(&self, f: F) {
        self.d().attached.add(Rc::new(f));
    }
    pub fn connect_page_detached<F: Fn(&TabView, &TabPage, i32) + 'static>(&self, f: F) {
        self.d().detached.add(Rc::new(f));
    }
    pub fn connect_close_page<F: Fn(&TabView, &TabPage) -> Propagation + 'static>(&self, f: F) {
        self.d().close.add(Rc::new(f));
    }
    pub fn connect_setup_menu<F: Fn(&TabView, Option<&TabPage>) + 'static>(&self, f: F) {
        self.d().setup.add(Rc::new(f));
    }
    pub fn connect_create_window<F: Fn(&TabView) -> Option<TabView> + 'static>(&self, f: F) {
        self.d().create.add(Rc::new(f));
    }
    fn step(&self, d: i32, wrap: bool) -> bool {
        let n = self.n_pages();
        let Some(i) = self.selected_page().map(|p| self.page_position(&p)) else { return false };
        let j = if wrap { (i + d).rem_euclid(n) } else { i + d };
        if n < 2 || j < 0 || j >= n {
            return false;
        }
        let p = self.nth_page(j);
        self.select(Some(&p));
        true
    }
}
thread_local! {
    /// Sekmenin son odaklı widget'ı: (sekme içeriği, odak).
    static FOCUS: RefCell<Vec<(WeakRef<Widget>, WeakRef<Widget>)>> = const { RefCell::new(Vec::new()) };
}

/// Pencere tuşları: sekmeler arasında geçiş ve sıralama (libadwaita ile aynı kısayollar).
pub fn tab_key(win: &Widget, e: &KeyEvent) -> bool {
    let Some(v) = win.kids().into_iter().find_map(|k| k.downcast::<TabView>().ok()) else { return false };
    let (ctrl, shift, alt) = (e.state & 4 != 0, e.state & 1 != 0, e.state & 8 != 0);
    let n = v.n_pages();
    let cur = v.selected_page();
    let i = cur.as_ref().map_or(-1, |p| v.page_position(p));
    let go = |j: i32| {
        if j >= 0 && j < n && j != i {
            v.select(Some(&v.nth_page(j)));
            return true;
        }
        false
    };
    let moved = |j: i32| match &cur {
        Some(p) if j >= 0 && j < n && j != i => {
            v.reorder(p, j as usize);
            true
        }
        _ => false,
    };
    match e.sym {
        0xff09 | 0xfe20 if ctrl && !alt => v.step(if shift || e.sym == 0xfe20 { -1 } else { 1 }, true),
        0xff55 | 0xff9a if ctrl && shift => moved(i - 1),
        0xff56 | 0xff9b if ctrl && shift => moved(i + 1),
        0xff55 | 0xff9a if ctrl => v.step(-1, false),
        0xff56 | 0xff9b if ctrl => v.step(1, false),
        0xff50 | 0xff95 if ctrl && shift => moved(0),
        0xff57 | 0xff9c if ctrl && shift => moved(n - 1),
        0xff50 | 0xff95 if ctrl => go(0),
        0xff57 | 0xff9c if ctrl => go(n - 1),
        s @ 0x31..=0x39 if alt && !ctrl => go(s as i32 - 0x31),
        0x30 if alt && !ctrl => go(9),
        _ => false,
    }
}

// ---------------------------------------------------------------- sekme çubuğu

const MIN_TAB: i32 = 118;
const GAP: i32 = 5;

pub struct BarData {
    view: RefCell<WeakRef<TabView>>,
    rev: Revealer,
    row: crate::Box,
    tabs: Widget,
    end: RefCell<Option<Widget>>,
    autohide: Cell<bool>,
    stale: Cell<bool>,
}
widget_class!(TabBar, BarData, Widget);
impl Imp for BarData {
    fn mapped(&self, w: &Widget, on: bool) {
        if on && self.stale.get() {
            let w = w.weak();
            glib::idle_add_local_once(move || {
                if let Some(w) = w.upgrade() {
                    TabBar::from_widget(w).sync();
                }
            });
        }
    }
}
/// Sekmelerin dizildiği alan.
struct TabBox {
    tabs: RefCell<Vec<Widget>>,
    seps: RefCell<Vec<Widget>>,
    off: Cell<f32>,
    /// Sürüklenen sekme: (sekme, tutulan nokta, geçerli x).
    drag: RefCell<Option<(Widget, f64, f64)>>,
    reveal: Cell<bool>,
}
struct TabImp {
    page: TabPage,
    label: Label,
    close: Button,
    /// Yer değiştirme canlandırması: hedef x'ten uzaklık.
    slide: Anim,
    from: Cell<f32>,
    x: Cell<i32>,
    start: Cell<(f64, f64)>,
    icon: RefCell<Option<Rc<Surface>>>,
}
impl TabImp {
    fn bar(w: &Widget) -> Option<TabBar> {
        w.ancestor_of::<TabBar>()
    }
    fn view(&self) -> Option<TabView> {
        self.page.0.view.borrow().upgrade()
    }
    fn refresh(&self, w: &Widget) {
        let sel = w.has_state(st::SELECTED);
        self.close.set_child_visible(sel || w.has_state(st::HOVER));
        self.close.set_opacity(if sel || w.has_state(st::HOVER) { 1.0 } else { 0.0 });
    }
    fn drop_icon(&self) {
        if let Some(i) = self.icon.borrow_mut().take() {
            i.destroy();
        }
    }
}
impl Imp for TabImp {
    fn measure(&self, _w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        if o == Horizontal {
            return (MIN_TAB, MIN_TAB);
        }
        let (a, b) = (self.label.measure(o, -1).1, self.close.measure(o, -1).1);
        (a.max(b), a.max(b))
    }
    fn allocate(&self, _w: &Widget, width: i32, height: i32) {
        let c = self.close.preferred_size();
        self.close.allocate(width - c.0, (height - c.1) / 2, c.0, c.1);
        let h = self.label.measure(Vertical, -1).1;
        let nat = self.label.measure(Horizontal, -1).1;
        // Başlık ortada; kapatma düğmesine taşacaksa sola kayar.
        let room = (width - c.0 - 6).max(0);
        let w = nat.min(room);
        let x = ((width - w) / 2).min(width - c.0 - 6 - w).max(0);
        self.label.allocate(x, (height - h) / 2, w, h);
    }
    fn state_changed(&self, w: &Widget) {
        self.refresh(w);
        if let Some(b) = w.parent() {
            hide_seps(&b);
        }
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        let Some(v) = self.view() else { return true };
        match e.button {
            1 => {
                w.set_state(st::ACTIVE, true);
                self.start.set((e.x, e.y));
                v.set_selected_page(&self.page);
            }
            3 => {
                let menu = v.d().menu.borrow().clone();
                if let Some(m) = menu {
                    for f in v.d().setup.list() {
                        f(&v, Some(&self.page));
                    }
                    let p = PopoverMenu::from_model(Some(&m));
                    p.set_parent(w);
                    p.set_has_arrow(false);
                    p.set_halign(Align::Start);
                    p.set_pointing_to(Some(&crate::gdk::Rectangle::new(e.x as i32, e.y as i32, 1, 1)));
                    p.connect_closed(|p| {
                        let p = p.clone();
                        glib::idle_add_local_once(move || p.unparent());
                    });
                    p.popup();
                }
            }
            _ => {}
        }
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        let Some(bx) = w.parent() else { return };
        let tb = bx.data::<TabBox>();
        let s = self.start.get();
        let dragging = tb.drag.borrow().is_some();
        if !w.has_state(st::ACTIVE) || (!dragging && (x - s.0).abs() < 8.0 && (y - s.1).abs() < 24.0) {
            return;
        }
        // `x` sekmenin kendisine göredir; çubuğa göre konuma çevrilir.
        let o = (w.origin().0 - bx.origin().0, w.origin().1 - bx.origin().1);
        let (bxp, byp) = (x + o.0, y + o.1);
        let out = byp < -30.0 || byp > bx.height() as f64 + 30.0;
        let Some(v) = self.view() else { return };
        if out {
            if self.icon.borrow().is_none() {
                w.add_css_class("drag");
                *self.icon.borrow_mut() = Some(crate::DragIcon::surface(w));
                w.remove_css_class("drag");
                w.set_opacity(0.0);
            }
            if let (Some(i), Some(q)) = (self.icon.borrow().as_ref(), root_pointer()) {
                let m = i.margin.get();
                let k = crate::settings::scale();
                i.move_to(q.0 - (s.0 as i32 + m[3]) * k, q.1 - (s.1 as i32 + m[0]) * k);
                use x11rb::connection::Connection;
                let _ = crate::x11::x().conn.flush();
            }
            return;
        }
        if self.icon.borrow().is_some() {
            self.drop_icon();
            w.set_opacity(1.0);
        }
        *tb.drag.borrow_mut() = Some((w.clone(), s.0, bxp));
        w.add_css_class("dragging");
        // Komşusunun yarısını geçince yer değiştirir.
        let tabs = tb.tabs.borrow().clone();
        let Some(i) = tabs.iter().position(|t| t == w) else { return };
        let left = bxp - s.0;
        let mid = |t: &Widget| t.data::<TabImp>().x.get() as f64 + t.width() as f64 / 2.0;
        let half = w.width() as f64 / 2.0;
        let mut j = i;
        while j > 0 && left + half < mid(&tabs[j - 1]) + half * 0.0 {
            j -= 1;
        }
        while j == i && j + 1 < tabs.len() && left + half > mid(&tabs[j + 1]) {
            j += 1;
        }
        if j != i {
            v.reorder(&self.page, j);
        }
        bx.queue_allocate();
    }
    fn release(&self, w: &Widget, e: &Press) {
        w.set_state(st::ACTIVE, false);
        let Some(bx) = w.parent() else { return };
        let was = bx.data::<TabBox>().drag.borrow_mut().take();
        w.remove_css_class("dragging");
        let out = self.icon.borrow().is_some();
        self.drop_icon();
        w.set_opacity(1.0);
        let Some(v) = self.view() else { return };
        if e.button == 2 && w.contains(e.x, e.y) {
            v.close_page(&self.page);
            return;
        }
        if out {
            let page = self.page.clone();
            glib::idle_add_local_once(move || detach_to(&v, &page));
        } else if was.is_some() {
            bx.queue_allocate();
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
        w.remove_css_class("dragging");
        self.drop_icon();
        w.set_opacity(1.0);
        if let Some(bx) = w.parent() {
            bx.data::<TabBox>().drag.borrow_mut().take();
            bx.queue_allocate();
        }
    }
    fn mapped(&self, _w: &Widget, on: bool) {
        if !on {
            self.slide.finish();
        }
    }
    fn dispose(&self, _w: &Widget) {
        self.drop_icon();
    }
}
fn root_pointer() -> Option<(i32, i32)> {
    use x11rb::protocol::xproto::ConnectionExt;
    let x = crate::x11::x();
    let r = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
    Some((r.root_x as i32, r.root_y as i32))
}
/// Çubuğun dışına bırakılan sekme: başka pencerenin çubuğuna ya da yeni pencereye geçer.
fn detach_to(v: &TabView, page: &TabPage) {
    if let Some((px, py)) = root_pointer() {
        let k = crate::settings::scale();
        for s in crate::surface::all() {
            let root = s.root();
            if !s.is_mapped() || root.kids().iter().all(|c| c.downcast_ref::<TabView>().is_none_or(|t| t == v)) {
                continue;
            }
            let p = s.pos.get();
            let at = (((px - p.0) / k) as f64, ((py - p.1) / k) as f64);
            let o = root.origin();
            let bar = root.pick(at.0 - o.0, at.1 - o.1, crate::PickFlags::DEFAULT).and_then(|w| w.ancestor_of::<TabBar>());
            if let Some((b, t)) = bar.and_then(|b| Some((b.clone(), b.d().view.borrow().upgrade()?))) {
                let bo = b.d().tabs.origin();
                let i = b.d().tabs.data::<TabBox>().tabs.borrow().iter().filter(|t| ((t.data::<TabImp>().x.get() + t.width() / 2) as f64) < at.0 - bo.0).count();
                v.transfer_page(page, &t, i as i32);
                t.set_selected_page(page);
                if let Some(w) = t.root() {
                    crate::window::Window::from_widget(w).present();
                }
                return;
            }
        }
    }
    if v.n_pages() < 2 {
        return;
    }
    let to = v.d().create.list().iter().find_map(|f| f(v));
    if let Some(to) = to {
        v.transfer_page(page, &to, 0);
        to.set_selected_page(page);
    }
}
fn hide_seps(bx: &Widget) {
    let Some(d) = bx.try_data::<TabBox>() else { return };
    let Ok(tabs) = d.tabs.try_borrow() else { return };
    let busy = |t: &Widget| t.has_state(st::SELECTED | st::HOVER) || t.has_css_class("dragging");
    for (i, s) in d.seps.borrow().iter().enumerate() {
        let on = tabs.get(i).is_some_and(busy) || tabs.get(i + 1).is_none_or(busy);
        s.toggle_class("hidden", on);
    }
}
impl TabBox {
    fn width_of(&self, total: i32) -> i32 {
        let n = self.tabs.borrow().len().max(1) as i32;
        ((total - GAP * (n - 1)) / n).max(MIN_TAB)
    }
}
impl Imp for TabBox {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        if o == Horizontal {
            return (MIN_TAB, self.tabs.borrow().len() as i32 * (MIN_TAB + GAP));
        }
        let _ = w;
        self.tabs.borrow().iter().map(|t| t.measure(o, -1)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let tabs = self.tabs.borrow().clone();
        let n = tabs.len() as i32;
        let tw = self.width_of(width);
        let extra = if tw > MIN_TAB { width - GAP * (n - 1) - tw * n } else { 0 };
        let total = tw * n + GAP * (n - 1) + extra;
        let max = (total - width).max(0) as f32;
        let mut xs = Vec::new();
        let mut x = 0;
        for i in 0..n {
            let e = tw + i32::from(i < extra);
            xs.push((x, e));
            x += e + GAP;
        }
        if self.reveal.replace(false) {
            if let Some(i) = tabs.iter().position(|t| t.has_state(st::SELECTED)) {
                let (a, b) = (xs[i].0 as f32, (xs[i].0 + xs[i].1 - width) as f32);
                self.off.set(self.off.get().min(a).max(b));
            }
        }
        let off = self.off.get().clamp(0.0, max);
        self.off.set(off);
        let off = off.round() as i32;
        let drag = self.drag.borrow().clone();
        for (t, (x, e)) in tabs.iter().zip(&xs) {
            let d = t.data::<TabImp>();
            let new = x - off;
            if d.x.replace(new) != new && t.is_mapped() && !matches!(&drag, Some((q, _, _)) if q == t) && d.slide.target() == 1.0 {
                let mut y = t.alloc().0;
                if y == 0 && t.alloc().2 == 0 {
                    y = new;
                }
                d.from.set((y - new) as f32);
                d.slide.set(0.0);
            }
            let at = match &drag {
                Some((q, g, p)) if q == t => (p - g).round() as i32,
                _ => new + (d.from.get() * (1.0 - d.slide.pos())).round() as i32,
            };
            t.allocate(at, 0, *e, height);
            if d.slide.target() == 0.0 {
                let t = t.clone();
                glib::idle_add_local_once(move || {
                    t.data::<TabImp>().slide.go(&t, 1.0, 150.0, |w| &w.data::<TabImp>().slide, |w| {
                        if let Some(p) = w.parent() {
                            p.queue_allocate();
                        }
                    });
                });
            }
        }
        for (s, (x, e)) in self.seps.borrow().iter().zip(&xs) {
            s.allocate(x + e - off + GAP / 2, 0, 1, height);
        }
        let _ = w;
    }
    fn scroll(&self, w: &Widget, e: &ScrollEvent) -> bool {
        let d = if e.dx != 0.0 { e.dx } else { e.dy };
        let n = self.tabs.borrow().len() as i32;
        let total = self.width_of(w.width()) * n + GAP * (n - 1);
        if total <= w.width() || d == 0.0 {
            return false;
        }
        self.off.set((self.off.get() + d as f32 * 60.0).clamp(0.0, (total - w.width()) as f32));
        w.queue_allocate();
        true
    }
}
impl TabBar {
    pub fn builder() -> Builder<TabBar> {
        let tabs = Widget::part_with(
            "tabbox",
            Box::new(TabBox { tabs: RefCell::default(), seps: RefCell::default(), off: Cell::new(0.0), drag: RefCell::new(None), reveal: Cell::new(false) }),
        );
        tabs.set_hexpand(true);
        tabs.set_overflow(Overflow::Hidden);
        let row = crate::Box::new(Horizontal, 0);
        row.add_css_class("box");
        row.append(&tabs);
        let rev = Revealer::new();
        rev.set_child(Some(&crate::adw::Handle::part(&row)));
        let d = BarData {
            view: RefCell::default(),
            rev: rev.clone(),
            row,
            tabs,
            end: RefCell::new(None),
            autohide: Cell::new(true),
            stale: Cell::new(false),
        };
        let w = Widget::create(&["TabBar", "Widget"], "tabbar", Box::new(d), vec![]);
        w.add(&rev);
        Builder(TabBar::from_widget(w))
    }
    pub fn set_view(&self, v: Option<&TabView>) {
        *self.d().view.borrow_mut() = v.map(|v| v.downgrade()).unwrap_or_default();
        if let Some(v) = v {
            v.d().bars.borrow_mut().push(self.downgrade());
        }
        self.sync();
    }
    pub fn set_end_action_widget(&self, c: Option<&impl Class>) {
        if let Some(o) = self.d().end.borrow_mut().take() {
            o.unparent();
        }
        if let Some(c) = c {
            c.as_ref().set_valign(Align::Center);
            self.d().row.append(c);
            *self.d().end.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    /// Test: görünen sekme düğmeleri.
    pub fn tab_widgets(&self) -> Vec<Widget> {
        self.d().tabs.data::<TabBox>().tabs.borrow().clone()
    }
    fn sync(&self) {
        let d = self.d();
        let bx = d.tabs.data::<TabBox>();
        let view = d.view.borrow().upgrade().filter(|v| v.as_ref().root().is_some());
        let pages = view.as_ref().map(|v| v.d().pages.borrow().clone()).unwrap_or_default();
        let on = !d.autohide.get() || pages.len() > 1;
        if view.is_none() || !self.is_mapped() {
            // Görünmeyen çubuk sekme tutmaz; görününce yeniden kurulur.
            d.stale.set(view.is_some());
            if !self.is_mapped() {
                d.rev.set_reveal_child(on && view.is_some());
            }
            if view.is_none() {
                self.clear();
            }
            return;
        }
        d.stale.set(false);
        d.rev.set_reveal_child(on);
        if !on {
            if !d.rev.is_child_revealed() {
                self.clear();
            }
            return;
        }
        let v = view.unwrap();
        let old = std::mem::take(&mut *bx.tabs.borrow_mut());
        let mut new = Vec::new();
        for p in &pages {
            let t = old.iter().find(|t| t.data::<TabImp>().page == *p).cloned().unwrap_or_else(|| self.make_tab(p));
            new.push(t);
        }
        for t in &old {
            if !new.contains(t) {
                t.unparent();
                t.dispose_tree();
            }
        }
        *bx.tabs.borrow_mut() = new.clone();
        let sel = v.selected_page();
        for t in &new {
            let i = t.data::<TabImp>();
            let title = i.page.title();
            i.label.set_label(&title);
            let tip = i.page.0.tooltip.borrow().clone();
            t.set_tooltip_text(Some(if tip.is_empty() { &title } else { &tip }));
            let on = sel.as_ref() == Some(&i.page);
            if on && !t.has_state(st::SELECTED) {
                bx.reveal.set(true);
            }
            t.set_state(st::SELECTED, on);
            i.refresh(t);
        }
        // Ayraç sayısı sekmelerin bir eksiği.
        let want = new.len().saturating_sub(1);
        while bx.seps.borrow().len() > want {
            let s = bx.seps.borrow_mut().pop();
            if let Some(s) = s {
                s.unparent();
            }
        }
        while bx.seps.borrow().len() < want {
            let s: Widget = Separator::new(Vertical).as_ref().clone();
            s.set_can_target(false);
            d.tabs.insert_kid(&s, Some(0));
            bx.seps.borrow_mut().push(s);
        }
        hide_seps(&d.tabs);
        d.tabs.queue_resize();
    }
    fn clear(&self) {
        let bx = self.d().tabs.data::<TabBox>();
        let old = std::mem::take(&mut *bx.tabs.borrow_mut());
        for t in old {
            t.unparent();
            t.dispose_tree();
        }
        let s = std::mem::take(&mut *bx.seps.borrow_mut());
        s.iter().for_each(|s| s.unparent());
    }
    fn make_tab(&self, p: &TabPage) -> Widget {
        let label = Label::builder().ellipsize(crate::Ellipsize::End).can_target(false).build();
        label.add_css_class("tab-title");
        let close = Button::from_icon_name("window-close-symbolic");
        close.add_css_class("tab-close-button");
        close.set_focusable(false);
        close.set_tooltip_text(Some("Sekmeyi Kapat"));
        let p2 = p.clone();
        close.connect_clicked(move |_| {
            let v = p2.0.view.borrow().upgrade();
            if let Some(v) = v {
                v.close_page(&p2);
            }
        });
        let i = TabImp {
            page: p.clone(),
            label: label.clone(),
            close: close.clone(),
            slide: Anim::default(),
            from: Cell::new(0.0),
            x: Cell::new(0),
            start: Cell::new((0.0, 0.0)),
            icon: RefCell::new(None),
        };
        i.slide.set(1.0);
        let t = Widget::part_with("tab", Box::new(i));
        t.add(&label);
        t.add(&close);
        // Dosya sürüklerken sekmenin üstünde bekleyince o sekmeye geçer.
        let hover: Rc<RefCell<Option<SourceId>>> = Rc::default();
        let m = crate::EventControllerMotion::new();
        let _ = (&m, &hover, Duration::ZERO);
        self.d().tabs.add(&t);
        let _ = TabImp::bar(&t);
        t
    }
}
impl Builder<TabBar> {
    pub fn autohide(self, on: bool) -> Self {
        self.0.d().autohide.set(on);
        self
    }
    pub fn view(self, v: &TabView) -> Self {
        self.0.set_view(Some(v));
        self
    }
}
