//! Listeler: ListBox, FlowBox ve yalnız görünen satırları tutan `ListView`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::builder::Builder;
use crate::css::st;
use crate::glib::Signal;
use crate::paint::Painter;
use crate::scroll::Adjustment;
use crate::widget::{bin_measure, Class, Imp, KeyEvent, Orientation, Press, WeakRef, Widget};
use crate::{connect_signal, widget_class, Overflow};
use Orientation::{Horizontal, Vertical};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SelectionMode {
    None,
    #[default]
    Single,
}

// ---------------------------------------------------------------- ListBox

#[derive(Default)]
pub struct ListData {
    mode: Cell<SelectionMode>,
    sel: RefCell<Option<Widget>>,
    selected: Signal<dyn Fn(&ListBox, Option<&ListBoxRow>)>,
    activated: Signal<dyn Fn(&ListBox, &ListBoxRow)>,
}
widget_class!(ListBox, ListData, Widget);

pub struct RowData {
    selectable: Cell<bool>,
    activatable: Cell<bool>,
}
widget_class!(ListBoxRow, RowData, Widget);

/// Satır tıklaması: basışı üstlenmez ki sürükleme ve sağ tık denetleyicileri de çalışsın.
fn row_press(w: &Widget, e: &Press) {
    if e.button == 1 && w.is_sensitive() {
        w.set_state(st::ACTIVE, true);
        if w.focus_on_click() && w.focusable() {
            w.grab_focus();
        }
    }
}
impl Imp for RowData {
    fn press(&self, w: &Widget, e: &Press) -> bool {
        row_press(w, e);
        false
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        if w.has_state(st::ACTIVE) && !w.contains(x, y) {
            w.set_state(st::ACTIVE, false);
        }
    }
    fn release(&self, w: &Widget, e: &Press) {
        let on = w.has_state(st::ACTIVE);
        w.set_state(st::ACTIVE, false);
        if on && e.button == 1 && w.contains(e.x, e.y) {
            ListBoxRow::from_widget(w.clone()).activate();
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if w.has_focus() && e.state & 12 == 0 && matches!(e.sym, 0x20 | 0xff0d | 0xff8d) {
            ListBoxRow::from_widget(w.clone()).activate();
            return true;
        }
        false
    }
}
impl ListBoxRow {
    pub fn new() -> Self {
        Self::with_chain(&["ListBoxRow", "Widget"], vec![])
    }
    pub(crate) fn with_chain(chain: &'static [&'static str], data: Vec<Box<dyn std::any::Any>>) -> ListBoxRow {
        let w = Widget::create(chain, "row", Box::new(RowData { selectable: Cell::new(true), activatable: Cell::new(true) }), data);
        w.set_focusable(true);
        w.add_css_class("activatable");
        ListBoxRow::from_widget(w)
    }
    pub fn builder() -> Builder<ListBoxRow> {
        Builder(ListBoxRow::new())
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        for k in self.kids() {
            k.unparent();
        }
        if let Some(c) = c {
            self.add(c.as_ref());
        }
    }
    pub fn child(&self) -> Option<Widget> {
        self.first_child()
    }
    pub fn set_selectable(&self, on: bool) {
        self.d().selectable.set(on);
    }
    pub fn set_activatable(&self, on: bool) {
        self.d().activatable.set(on);
        self.toggle_class("activatable", on);
    }
    pub fn is_activatable(&self) -> bool {
        self.d().activatable.get()
    }
    pub fn is_selected(&self) -> bool {
        self.has_state(st::SELECTED)
    }
    pub fn index(&self) -> i32 {
        self.parent().and_then(|p| p.kids().iter().position(|k| *k == **self)).map_or(-1, |i| i as i32)
    }
    /// Tıklanmış gibi: seçer ve etkinleştirir.
    pub fn activate(&self) {
        let Some(l) = self.parent().and_then(|p| p.ancestor_of::<ListBox>()) else { return };
        let d = l.d();
        if d.mode.get() == SelectionMode::Single && self.d().selectable.get() {
            l.select_row(Some(self));
        }
        if self.d().activatable.get() {
            for f in d.activated.list() {
                f(&l, self);
            }
            self.notify("activated");
        }
    }
}
impl Builder<ListBoxRow> {
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
    pub fn selectable(self, on: bool) -> Self {
        self.0.set_selectable(on);
        self
    }
    pub fn activatable(self, on: bool) -> Self {
        self.0.set_activatable(on);
        self
    }
}

impl Imp for ListData {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        let m = w.kids().into_iter().map(|k| k.measure(o, f));
        if o == Horizontal { m.fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1))) } else { m.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)) }
    }
    fn allocate(&self, w: &Widget, width: i32, _h: i32) {
        let mut y = 0;
        for k in w.kids() {
            let h = k.measure(Vertical, width).0;
            k.allocate(0, y, width, h);
            y += h;
        }
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        let to = match e.sym {
            0xff52 | 0xff97 => -1,
            0xff54 | 0xff99 => 1,
            0xff50 | 0xff95 => i32::MIN,
            0xff57 | 0xff9c => i32::MAX,
            _ => return false,
        };
        if e.state & 13 != 0 {
            return false;
        }
        let v: Vec<Widget> = w.kids().into_iter().filter(|k| k.is_visible() && k.focusable() && k.is_sensitive()).collect();
        let Some(f) = w.focus() else { return false };
        let Some(i) = v.iter().position(|k| *k == f || f.is_ancestor(k)) else { return false };
        let j = match to {
            i32::MIN => 0,
            i32::MAX => v.len() as i32 - 1,
            d => i as i32 + d,
        };
        let Some(t) = usize::try_from(j).ok().and_then(|j| v.get(j)) else { return false };
        if let Some(s) = w.surface() {
            s.focus_visible.set(true);
        }
        t.grab_focus();
        t.set_state(st::FOCUS_VISIBLE, true);
        crate::scroll::reveal(t);
        let r = ListBoxRow::from_widget(t.clone());
        if self.mode.get() == SelectionMode::Single && r.d().selectable.get() {
            ListBox::from_widget(w.clone()).select_row(Some(&r));
        }
        true
    }
    fn dispose(&self, _w: &Widget) {
        self.selected.clear();
        self.activated.clear();
    }
}
impl ListBox {
    pub fn new() -> Self {
        ListBox::from_widget(Widget::create(&["ListBox", "Widget"], "list", Box::new(ListData::default()), vec![]))
    }
    pub fn builder() -> Builder<ListBox> {
        Builder(ListBox::new())
    }
    pub fn append(&self, r: &impl Class) {
        let r = r.as_ref();
        if r.ancestor("ListBoxRow").as_ref() == Some(r) {
            self.add(r);
        } else {
            let row = ListBoxRow::new();
            row.set_child(Some(r));
            self.add(&row);
        }
    }
    pub fn remove(&self, r: &impl Class) {
        if self.d().sel.borrow().as_ref() == Some(r.as_ref()) {
            // GTK gibi: silinen seçili satır için sinyal gönderilir.
            self.select_row(None);
        }
        r.as_ref().unparent();
    }
    pub fn selected_row(&self) -> Option<ListBoxRow> {
        self.d().sel.borrow().clone().map(ListBoxRow::from_widget)
    }
    pub fn select_row(&self, r: Option<&ListBoxRow>) {
        let new = r.map(|r| r.as_ref().clone());
        let old = std::mem::replace(&mut *self.d().sel.borrow_mut(), new.clone());
        if old == new {
            return;
        }
        if let Some(o) = &old {
            o.set_state(st::SELECTED, false);
        }
        if let Some(n) = &new {
            n.set_state(st::SELECTED, true);
        }
        for f in self.d().selected.list() {
            f(self, r);
        }
    }
    pub fn connect_row_selected<F: Fn(&ListBox, Option<&ListBoxRow>) + 'static>(&self, f: F) {
        self.d().selected.add(Rc::new(f));
    }
    pub fn connect_row_activated<F: Fn(&ListBox, &ListBoxRow) + 'static>(&self, f: F) {
        self.d().activated.add(Rc::new(f));
    }
}
impl Builder<ListBox> {
    pub fn selection_mode(self, m: SelectionMode) -> Self {
        self.0.d().mode.set(m);
        self
    }
}

// ---------------------------------------------------------------- FlowBox

pub struct FlowData {
    min: Cell<i32>,
    max: Cell<i32>,
    cs: Cell<i32>,
    rs: Cell<i32>,
    cols: Cell<i32>,
    activated: Signal<dyn Fn(&FlowBox, &FlowBoxChild)>,
}
widget_class!(FlowBox, FlowData, Widget);
struct FlowChild;
impl Imp for FlowChild {
    fn press(&self, w: &Widget, e: &Press) -> bool {
        row_press(w, e);
        false
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        if w.has_state(st::ACTIVE) && !w.contains(x, y) {
            w.set_state(st::ACTIVE, false);
        }
    }
    fn release(&self, w: &Widget, e: &Press) {
        let on = w.has_state(st::ACTIVE);
        w.set_state(st::ACTIVE, false);
        if on && e.button == 1 && w.contains(e.x, e.y) {
            FlowBoxChild::from_widget(w.clone()).activate();
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if w.has_focus() && e.state & 12 == 0 && matches!(e.sym, 0x20 | 0xff0d | 0xff8d) {
            FlowBoxChild::from_widget(w.clone()).activate();
            return true;
        }
        false
    }
}
widget_class!(FlowBoxChild, (), Widget);
impl FlowBoxChild {
    pub fn index(&self) -> i32 {
        self.parent().and_then(|p| p.kids().iter().position(|k| *k == **self)).map_or(-1, |i| i as i32)
    }
    pub fn child(&self) -> Option<Widget> {
        self.first_child()
    }
    pub fn activate(&self) {
        let Some(f) = self.parent().and_then(|p| p.ancestor_of::<FlowBox>()) else { return };
        for c in f.d().activated.list() {
            c(&f, self);
        }
    }
}
impl FlowData {
    fn item(w: &Widget) -> (i32, i32) {
        w.kids().iter().map(|k| k.measure(Horizontal, -1)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    }
    /// Verilen genişlikte satır başına öğe ve öğe genişliği (gtkflowbox.c ile aynı).
    fn fit(&self, w: &Widget, width: i32) -> (i32, i32) {
        let (min, nat) = Self::item(w);
        let g = self.cs.get();
        let nat = nat.max(1);
        let mut n = width / (nat + g).max(1);
        if n * g + (n + 1) * nat <= width {
            n += 1;
        }
        let n = n.max(self.min.get()).min(self.max.get()).max(1);
        let mut s = (width - (n - 1) * g) / n;
        if w.halign() != crate::Align::Fill {
            s = s.min(nat);
        }
        (n, s.max(min.min(s.max(1))))
    }
    fn line(w: &Widget, size: i32) -> i32 {
        w.kids().iter().map(|k| k.measure(Vertical, size).1).max().unwrap_or(0)
    }
}
impl Imp for FlowData {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        let n = w.n_kids() as i32;
        if n == 0 {
            return (0, 0);
        }
        if o == Horizontal {
            let (min, nat) = Self::item(w);
            let (a, b) = (self.min.get().max(1), self.max.get().max(self.min.get()).max(1));
            return (a * min + (a - 1) * self.cs.get(), b * nat + (b - 1) * self.cs.get());
        }
        let f = if f < 0 { self.measure(w, Horizontal, -1).1 } else { f };
        let (c, s) = self.fit(w, f);
        let lines = (n + c - 1) / c;
        let h = lines * Self::line(w, s) + (lines - 1) * self.rs.get();
        (h, h)
    }
    fn allocate(&self, w: &Widget, width: i32, _h: i32) {
        let (c, s) = self.fit(w, width);
        self.cols.set(c);
        let lh = Self::line(w, s);
        // Artan yer, kutunun kendi hizasına göre satırın başına/ortasına/sonuna bırakılır.
        let spare = (width - c * s - (c - 1) * self.cs.get()).max(0);
        let x0 = match w.halign() {
            crate::Align::Center => spare / 2,
            crate::Align::End => spare,
            _ => 0,
        };
        for (i, k) in w.kids().iter().enumerate() {
            let (x, y) = (i as i32 % c, i as i32 / c);
            k.allocate(x0 + x * (s + self.cs.get()), y * (lh + self.rs.get()), s, lh);
        }
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if e.state & 13 != 0 {
            return false;
        }
        let (n, c) = (w.n_kids() as i32, self.cols.get().max(1));
        let Some(f) = w.focus() else { return false };
        let v = w.kids();
        let Some(i) = v.iter().position(|k| *k == f || f.is_ancestor(k)).map(|i| i as i32) else { return false };
        let j = match e.sym {
            0xff51 | 0xff96 => i - 1,
            0xff53 | 0xff98 => i + 1,
            0xff52 | 0xff97 => i - c,
            0xff54 | 0xff99 => i + c,
            0xff50 | 0xff95 => 0,
            0xff57 | 0xff9c => n - 1,
            _ => return false,
        };
        if j < 0 || j >= n {
            return false;
        }
        if let Some(s) = w.surface() {
            s.focus_visible.set(true);
        }
        let t = &v[j as usize];
        t.grab_focus();
        crate::scroll::reveal(t);
        true
    }
    fn dispose(&self, _w: &Widget) {
        self.activated.clear();
    }
}
impl FlowBox {
    pub fn builder() -> Builder<FlowBox> {
        let d = FlowData { min: Cell::new(0), max: Cell::new(7), cs: Cell::new(0), rs: Cell::new(0), cols: Cell::new(1), activated: Signal::default() };
        Builder(FlowBox::from_widget(Widget::create(&["FlowBox", "Widget"], "flowbox", Box::new(d), vec![])))
    }
    pub fn append(&self, c: &impl Class) {
        let k = Widget::create(&["FlowBoxChild", "Widget"], "flowboxchild", Box::new(FlowChild), vec![Box::new(())]);
        k.set_focusable(true);
        k.add(c.as_ref());
        self.add(&k);
    }
    pub fn connect_child_activated<F: Fn(&FlowBox, &FlowBoxChild) + 'static>(&self, f: F) {
        self.d().activated.add(Rc::new(f));
    }
}
impl Builder<FlowBox> {
    pub fn selection_mode(self, _m: SelectionMode) -> Self {
        self
    }
    pub fn activate_on_single_click(self, _on: bool) -> Self {
        self
    }
    pub fn homogeneous(self, _on: bool) -> Self {
        self
    }
    pub fn column_spacing(self, s: u32) -> Self {
        self.0.d().cs.set(s as i32);
        self
    }
    pub fn row_spacing(self, s: u32) -> Self {
        self.0.d().rs.set(s as i32);
        self
    }
    pub fn min_children_per_line(self, n: u32) -> Self {
        self.0.d().min.set(n as i32);
        self
    }
    pub fn max_children_per_line(self, n: u32) -> Self {
        self.0.d().max.set(n as i32);
        self
    }
}

// ---------------------------------------------------------------- sanal liste

type RowFn = dyn Fn(&Widget, usize);
/// Yalnız görünen satırları tutan dikey liste. Satır içeriğini `setup` kurar, `bind`/`unbind`
/// sıraya bağlar; yükseklikler `heights` ile önceden bilinir.
pub struct ViewData {
    count: Cell<usize>,
    setup: Box<dyn Fn() -> Widget>,
    bind: Box<RowFn>,
    unbind: Box<RowFn>,
    height: RefCell<Box<dyn Fn(usize) -> i32>>,
    /// Satır üst kenarları; `count + 1` öğe.
    tops: RefCell<Vec<i32>>,
    stale: Cell<bool>,
    rows: RefCell<BTreeMap<usize, Widget>>,
    pool: RefCell<Vec<Widget>>,
    adj: RefCell<Option<Adjustment>>,
    selectable: bool,
    sel: Cell<Option<usize>>,
    cursor: Cell<usize>,
    selected: Signal<dyn Fn(&ListView, usize)>,
    activated: Signal<dyn Fn(&ListView, usize)>,
    goto: Cell<Option<usize>>,
}
widget_class!(ListView, ViewData, Widget);

struct ViewRow(Cell<usize>, WeakRef<Widget>);
impl Imp for ViewRow {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        bin_measure(w, o, f)
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button == 1 {
            w.set_state(st::ACTIVE, true);
        }
        false
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        if !w.contains(x, y) {
            w.set_state(st::ACTIVE, false);
        }
    }
    fn release(&self, w: &Widget, e: &Press) {
        let on = w.has_state(st::ACTIVE);
        w.set_state(st::ACTIVE, false);
        if let (true, 1, Some(l)) = (on && w.contains(e.x, e.y), e.button, self.1.upgrade()) {
            let l = ListView::from_widget(l);
            l.d().cursor.set(self.0.get());
            l.pick_row(self.0.get());
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
    }
}
impl Imp for ViewData {
    fn set_adjustments(&self, w: &Widget, _h: &Adjustment, v: &Adjustment) -> bool {
        *self.adj.borrow_mut() = Some(v.clone());
        let ww = w.weak();
        v.connect_value_changed(move |_| {
            if let Some(w) = ww.upgrade() {
                w.queue_allocate();
            }
        });
        true
    }
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        if o == Horizontal {
            return w.kids().iter().map(|k| k.measure(o, -1)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        }
        self.layout(w);
        (0, *self.tops.borrow().last().unwrap_or(&0))
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        self.layout(w);
        let adj = self.adj.borrow().clone();
        let tops = self.tops.borrow().clone();
        let total = *tops.last().unwrap_or(&0);
        // Listenin kendi dolgusu da kaydırılan içeriğe dahildir.
        let s = w.style();
        let (pt, pb) = (s.padding[0] as i32, s.padding[2] as i32);
        let page = height + pt + pb;
        let mut off = 0;
        if let Some(a) = &adj {
            let mut v = a.value();
            if let Some(i) = self.goto.take().filter(|i| *i < self.count.get()) {
                let (t, b) = (tops[i] as f64, (tops[i + 1] + pt + pb) as f64);
                if t < v {
                    v = t;
                } else if b > v + page as f64 {
                    v = b - page as f64;
                }
            }
            a.configure(v, 0.0, (total + pt + pb).max(page) as f64, 0.0, 0.0, page as f64);
            off = a.value().round() as i32;
        }
        let n = self.count.get();
        let first = tops.partition_point(|t| *t <= off - pt).saturating_sub(1).min(n);
        let last = tops.partition_point(|t| *t < off + page).min(n);
        let me = ListView::from_widget(w.clone());
        let gone: Vec<usize> = self.rows.borrow().keys().copied().filter(|i| *i < first || *i >= last).collect();
        for i in gone {
            me.retire(i);
        }
        for i in first..last {
            let have = self.rows.borrow().get(&i).cloned();
            let r = have.unwrap_or_else(|| me.make_row(i));
            r.allocate(0, tops[i] - off, width, tops[i + 1] - tops[i]);
        }
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        w.draw_kids(p);
    }
    fn focus_changed(&self, w: &Widget, _on: bool) {
        ListView::from_widget(w.clone()).mark_cursor();
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        let n = self.count.get();
        if !w.has_focus() || n == 0 || e.state & 12 != 0 {
            return false;
        }
        let me = ListView::from_widget(w.clone());
        let c = self.cursor.get().min(n - 1);
        let page = {
            let t = self.tops.borrow();
            let h = w.height();
            (t.partition_point(|y| *y < t[c] + h)).saturating_sub(c + 1).max(1)
        };
        let j = match e.sym {
            0xff52 | 0xff97 => c.saturating_sub(1),
            0xff54 | 0xff99 => (c + 1).min(n - 1),
            0xff55 | 0xff9a => c.saturating_sub(page),
            0xff56 | 0xff9b => (c + page).min(n - 1),
            0xff50 | 0xff95 => 0,
            0xff57 | 0xff9c => n - 1,
            0x20 | 0xff0d | 0xff8d => {
                me.pick_row(c);
                return true;
            }
            _ => return false,
        };
        if let Some(s) = w.surface() {
            s.focus_visible.set(true);
        }
        self.cursor.set(j);
        me.scroll_to(j);
        if self.selectable {
            me.set_selected(Some(j));
        }
        me.mark_cursor();
        true
    }
    fn dispose(&self, _w: &Widget) {
        self.selected.clear();
        self.activated.clear();
    }
}
impl ViewData {
    fn layout(&self, w: &Widget) {
        if !self.stale.replace(false) {
            return;
        }
        // Satırın CSS dolgusu/kenar boşluğu bir örnek satırdan okunur.
        let r = self.rows.borrow().values().next().cloned().or_else(|| self.pool.borrow().first().cloned());
        let r = r.unwrap_or_else(|| ListView::from_widget(w.clone()).blank());
        let s = r.style();
        let ex = [0, 2].map(|i| s.inset(i).round() as i32 + s.margin[i].round() as i32);
        let (min, h) = (s.min_h.ceil() as i32, self.height.borrow());
        let mut t = Vec::with_capacity(self.count.get() + 1);
        let mut y = 0;
        t.push(0);
        for i in 0..self.count.get() {
            y += h(i).max(min) + ex[0] + ex[1];
            t.push(y);
        }
        *self.tops.borrow_mut() = t;
    }
}
impl ListView {
    pub fn new(setup: impl Fn() -> Widget + 'static, bind: impl Fn(&Widget, usize) + 'static, unbind: impl Fn(&Widget, usize) + 'static, selectable: bool) -> Self {
        let d = ViewData {
            count: Cell::new(0),
            setup: Box::new(setup),
            bind: Box::new(bind),
            unbind: Box::new(unbind),
            height: RefCell::new(Box::new(|_| 0)),
            tops: RefCell::new(vec![0]),
            stale: Cell::new(true),
            rows: RefCell::default(),
            pool: RefCell::default(),
            adj: RefCell::default(),
            selectable,
            sel: Cell::new(None),
            cursor: Cell::new(0),
            selected: Signal::default(),
            activated: Signal::default(),
            goto: Cell::new(None),
        };
        let w = Widget::create(&["ListView", "Widget"], "listview", Box::new(d), vec![]);
        w.set_overflow(Overflow::Hidden);
        w.set_focusable(true);
        ListView::from_widget(w)
    }
    pub fn set_heights(&self, f: impl Fn(usize) -> i32 + 'static) {
        *self.d().height.borrow_mut() = Box::new(f);
        self.resized();
    }
    /// Yükseklikler değişti.
    pub fn resized(&self) {
        self.d().stale.set(true);
        self.queue_resize();
    }
    pub fn count(&self) -> usize {
        self.d().count.get()
    }
    /// Öğe sayısını değiştirir ve bütün satırları yeniden bağlar.
    pub fn set_count(&self, n: usize) {
        let d = self.d();
        let v: Vec<usize> = d.rows.borrow().keys().copied().collect();
        for i in v {
            self.retire(i);
        }
        d.count.set(n);
        if d.sel.get().is_some_and(|s| s >= n) {
            d.sel.set(None);
        }
        d.cursor.set(d.cursor.get().min(n.saturating_sub(1)));
        self.resized();
    }
    fn blank(&self) -> Widget {
        let r = Widget::part_with("row", Box::new(ViewRow(Cell::new(0), self.weak())));
        r.add_css_class("activatable");
        r.add(&(self.d().setup)());
        r.set_child_visible(false);
        self.add(&r);
        self.d().pool.borrow_mut().push(r.clone());
        r
    }
    fn make_row(&self, i: usize) -> Widget {
        let d = self.d();
        let r = d.pool.borrow_mut().pop();
        let r = r.unwrap_or_else(|| {
            self.blank();
            d.pool.borrow_mut().pop().expect("yeni satır")
        });
        r.data::<ViewRow>().0.set(i);
        r.set_state(st::SELECTED, d.sel.get() == Some(i));
        if let Some(c) = r.first_child() {
            (d.bind)(&c, i);
        }
        r.set_child_visible(true);
        d.rows.borrow_mut().insert(i, r.clone());
        self.mark_cursor();
        r
    }
    fn retire(&self, i: usize) {
        let d = self.d();
        let Some(r) = d.rows.borrow_mut().remove(&i) else { return };
        if let Some(c) = r.first_child() {
            (d.unbind)(&c, i);
        }
        r.set_state(st::HOVER | st::ACTIVE | st::SELECTED | st::FOCUS | st::FOCUS_VISIBLE, false);
        r.set_child_visible(false);
        d.pool.borrow_mut().push(r);
    }
    fn mark_cursor(&self) {
        let (on, c) = (self.has_state(st::FOCUS_VISIBLE), self.d().cursor.get());
        let v: Vec<(usize, Widget)> = self.d().rows.borrow().iter().map(|(i, r)| (*i, r.clone())).collect();
        for (i, r) in v {
            r.set_state(st::FOCUS | st::FOCUS_VISIBLE, on && i == c);
        }
    }
    fn pick_row(&self, i: usize) {
        if self.d().selectable {
            self.set_selected(Some(i));
        }
        for f in self.d().activated.list() {
            f(self, i);
        }
    }
    pub fn selected(&self) -> Option<usize> {
        self.d().sel.get()
    }
    pub fn set_selected(&self, i: Option<usize>) {
        let d = self.d();
        if d.sel.replace(i) == i {
            return;
        }
        let v: Vec<(usize, Widget)> = d.rows.borrow().iter().map(|(i, r)| (*i, r.clone())).collect();
        for (k, r) in v {
            r.set_state(st::SELECTED, Some(k) == i);
        }
        if let Some(i) = i {
            d.cursor.set(i);
            for f in d.selected.list() {
                f(self, i);
            }
        }
    }
    /// Satırı görünür alana getirir.
    pub fn scroll_to(&self, i: usize) {
        self.d().goto.set(Some(i));
        self.queue_allocate();
    }
    /// Bağlı satırların (sıra, içerik) listesi.
    pub fn bound(&self) -> Vec<(usize, Widget)> {
        self.d().rows.borrow().iter().filter_map(|(i, r)| Some((*i, r.first_child()?))).collect()
    }
}
connect_signal!(ListView {
    connect_selected => selected(usize);
    connect_activate => activated(usize);
});
