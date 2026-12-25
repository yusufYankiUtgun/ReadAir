//! Yerleşim kapları: Box, Overlay, Stack, Revealer, Grid, Clamp, CenterBox.

use std::boxed::Box as B;
use std::cell::{Cell, RefCell};
use std::time::Instant;

use crate::builder::Builder;
use crate::gfx::Rect;
use crate::glib::ControlFlow;
use crate::paint::Painter;
use crate::widget::{bin_measure, Class, Imp, Orientation, WeakRef, Widget};
use crate::{connect_notify, widget_class};
use Orientation::{Horizontal, Vertical};

/// En küçük boyutlardan kalan yeri doğal boyutlara, artanı genişleyenlere dağıtır.
pub(crate) fn distribute(avail: i32, sizes: &[(i32, i32)], expand: &[bool]) -> Vec<i32> {
    let mut v: Vec<i32> = sizes.iter().map(|s| s.0).collect();
    let mut extra = avail - v.iter().sum::<i32>();
    if extra <= 0 {
        return v;
    }
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse((sizes[*i].1 - sizes[*i].0, *i)));
    for k in (0..order.len()).rev() {
        if extra <= 0 {
            break;
        }
        let i = order[k];
        let glue = (extra + k as i32) / (k as i32 + 1);
        let add = glue.min(sizes[i].1 - sizes[i].0).max(0);
        v[i] += add;
        extra -= add;
    }
    let n = expand.iter().filter(|e| **e).count() as i32;
    if extra > 0 && n > 0 {
        let (each, mut left) = (extra / n, extra % n);
        for (i, e) in expand.iter().enumerate() {
            if *e {
                v[i] += each + i32::from(left > 0);
                left -= 1;
            }
        }
    }
    v
}

// ---------------------------------------------------------------- Box

pub struct BoxData {
    o: Cell<Orientation>,
    spacing: Cell<i32>,
    homogeneous: Cell<bool>,
}
widget_class!(Box, BoxData, Widget);
fn shown(w: &Widget) -> Vec<Widget> {
    let mut k = w.kids();
    k.retain(|k| k.is_visible());
    k
}
impl BoxData {
    /// Kendi davranışı olan yatay kutular (menü öğesi, liste satırı) için.
    pub(crate) fn row() -> BoxData {
        BoxData { o: Cell::new(Horizontal), spacing: Cell::new(0), homogeneous: Cell::new(false) }
    }
    fn gap(&self, w: &Widget) -> i32 {
        self.spacing.get() + w.style().spacing.round() as i32
    }
    fn sizes(&self, w: &Widget, k: &[Widget], main: i32, cross: i32) -> Vec<i32> {
        let o = self.o.get();
        let gaps = self.gap(w) * (k.len() as i32 - 1).max(0);
        let mut m: Vec<(i32, i32)> = k.iter().map(|k| k.measure(o, cross)).collect();
        if self.homogeneous.get() {
            let n = k.len().max(1) as i32;
            let each = ((main - gaps) / n).max(m.iter().map(|m| m.0).max().unwrap_or(0));
            return vec![each; k.len()];
        }
        m.iter_mut().for_each(|m| m.1 = m.1.max(m.0));
        let e: Vec<bool> = k.iter().map(|k| k.expands(o)).collect();
        distribute(main - gaps, &m, &e)
    }
}
impl Imp for BoxData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        let k = shown(w);
        let gaps = self.gap(w) * (k.len() as i32 - 1).max(0);
        if o == self.o.get() {
            let m: Vec<(i32, i32)> = k.iter().map(|k| k.measure(o, for_size)).collect();
            if self.homogeneous.get() {
                let n = k.len() as i32;
                let (a, b) = m.iter().fold((0, 0), |s, m| (s.0.max(m.0), s.1.max(m.1)));
                return (a * n + gaps, b * n + gaps);
            }
            let (a, b) = m.iter().fold((0, 0), |s, m| (s.0 + m.0, s.1 + m.1));
            return (a + gaps, b + gaps);
        }
        if o == Horizontal || for_size < 0 {
            return bin_measure(w, o, for_size);
        }
        // Yatay kutunun yüksekliği: verilen genişlikte çocukların payına göre.
        let ws = self.sizes(w, &k, for_size, -1);
        k.iter().zip(ws).map(|(k, s)| k.measure(Vertical, s)).fold((0, 0), |s, m| (s.0.max(m.0), s.1.max(m.1)))
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let k = shown(w);
        let hor = self.o.get() == Horizontal;
        let (main, cross) = if hor { (width, height) } else { (height, width) };
        let s = self.sizes(w, &k, main, if hor { -1 } else { cross });
        let gap = self.gap(w);
        let mut p = 0;
        for (k, s) in k.iter().zip(s) {
            if hor { k.allocate(p, 0, s, height) } else { k.allocate(0, p, width, s) }
            p += s + gap;
        }
    }
}
impl Box {
    pub fn new(o: Orientation, spacing: i32) -> Self {
        let d = BoxData { o: Cell::new(o), spacing: Cell::new(spacing), homogeneous: Cell::new(false) };
        let w = Widget::create(&["Box", "Widget"], "box", B::new(d), vec![]);
        w.add_css_class(if o == Horizontal { "horizontal" } else { "vertical" });
        Box::from_widget(w)
    }
    pub fn builder() -> Builder<Box> {
        Builder(Box::new(Horizontal, 0))
    }
    pub fn tagged(tag: &'static str, o: Orientation) -> Box {
        let b = Box::new(o, 0);
        b.set_css_name(tag);
        b
    }
    pub fn append(&self, c: &impl Class) {
        self.add(c.as_ref());
    }
    pub fn prepend(&self, c: &impl Class) {
        self.insert_kid(c.as_ref(), Some(0));
    }
    pub fn remove(&self, c: &impl Class) {
        if c.as_ref().parent().as_ref() == Some(self.as_ref()) {
            c.as_ref().unparent();
        }
    }
    pub fn set_spacing(&self, s: i32) {
        self.d().spacing.set(s);
        self.queue_resize();
    }
    pub fn set_homogeneous(&self, h: bool) {
        self.d().homogeneous.set(h);
        self.queue_resize();
    }
    pub fn set_orientation(&self, o: Orientation) {
        self.d().o.set(o);
        self.toggle_class("horizontal", o == Horizontal);
        self.toggle_class("vertical", o == Vertical);
        self.queue_resize();
    }
}
impl Builder<Box> {
    pub fn orientation(self, o: Orientation) -> Self {
        self.0.set_orientation(o);
        self
    }
    pub fn spacing(self, s: i32) -> Self {
        self.0.set_spacing(s);
        self
    }
    pub fn homogeneous(self, h: bool) -> Self {
        self.0.set_homogeneous(h);
        self
    }
}

// ---------------------------------------------------------------- CenterBox

/// Başlangıç, orta ve son çocuk; orta olabildiğince tam ortada durur.
pub(crate) struct Center;
impl Center {
    /// Belge adı ve varsa motor / imza, düğmeler arasında okunamayacak
    /// kadar az yer kaldığında ikinci satıra iner.
    fn second_row(w: &Widget, width: i32) -> Option<i32> {
        if width < 0 { return None; }
        let children = w.kids();
        let middle = children.get(1)?;
        let heading = middle.first_child()?;
        if !heading.has_css_class("document-heading") { return None; }
        let sizes = Self::m(w);
        let available = width - sizes[0].0 - sizes[2].0;
        if available >= sizes[1].0 + 115 { return None; }
        if heading.first_child()?.has_css_class("searching") && heading.kids().iter().skip(1).all(|k| !k.is_visible()) {
            return Some(0);
        }
        Some(middle.measure(Vertical, width).1.max(26) + 4)
    }

    fn m(w: &Widget) -> [(i32, i32); 3] {
        let k = w.kids();
        [0, 1, 2].map(|i| k.get(i).map_or((0, 0), |k| k.measure(Horizontal, -1)))
    }
}
impl Imp for Center {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        if o == Vertical {
            if let Some(extra) = Self::second_row(w, for_size) {
                let h = w.kids().iter().step_by(2).map(|k| k.measure(Vertical, -1).1).max().unwrap_or(0) + extra;
                return (h, h);
            }
            return bin_measure(w, o, -1);
        }
        let m = Self::m(w);
        (m.iter().map(|m| m.0).sum(), m.iter().map(|m| m.1).sum())
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let k = w.kids();
        let m = Self::m(w);
        let extra = Self::second_row(w, width);
        if let Some(middle) = k.get(1) {
            middle.set_child_visible(extra != Some(0));
        }
        if let Some(extra) = extra {
            let h = (height - extra).max(0);
            k[0].allocate(0, 0, m[0].1, h);
            k[2].allocate(width - m[2].1, 0, m[2].1, h);
            let mid = m[1].1.min(width);
            if extra > 0 { k[1].allocate((width - mid) / 2, h + 4, mid, extra - 4); }
            return;
        }
        let s = distribute(width, &m, &[false; 3]);
        let mid = k.get(1).is_some_and(|k| k.expands(Horizontal));
        let mw = if mid {
            // Genişleyen orta: iki yanın büyüğü kadar pay bırakıp kalanı alır.
            (width - 2 * s[0].max(s[2])).max(s[1]).min(width - s[0] - s[2])
        } else {
            s[1]
        };
        if let Some(c) = k.first() {
            c.allocate(0, 0, s[0], height);
        }
        if let Some(c) = k.get(2) {
            c.allocate(width - s[2], 0, s[2], height);
        }
        if let Some(c) = k.get(1) {
            let x = ((width - mw) / 2).clamp(s[0], (width - s[2] - mw).max(s[0]));
            c.allocate(x, 0, mw, height);
        }
    }
}
pub(crate) fn center_box(tag: &'static str, a: &Widget, b: &Widget, c: &Widget) -> Widget {
    let w = Widget::part_with(tag, B::new(Center));
    for k in [a, b, c] {
        w.add(k);
    }
    w
}

// ---------------------------------------------------------------- Overlay

pub struct OverlayData {
    child: RefCell<Option<Widget>>,
}
widget_class!(Overlay, OverlayData, Widget);
impl Imp for OverlayData {
    fn measure(&self, _w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        self.child.borrow().as_ref().map_or((0, 0), |c| c.measure(o, for_size))
    }
}
impl Overlay {
    pub fn new() -> Self {
        Overlay::from_widget(Widget::create(&["Overlay", "Widget"], "overlay", B::new(OverlayData { child: RefCell::new(None) }), vec![]))
    }
    pub fn builder() -> Builder<Overlay> {
        Builder(Overlay::new())
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        let old = self.d().child.borrow_mut().take();
        if let Some(o) = old {
            o.unparent();
        }
        if let Some(c) = c {
            self.insert_kid(c.as_ref(), Some(0));
            *self.d().child.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    pub fn child(&self) -> Option<Widget> {
        self.d().child.borrow().clone()
    }
    pub fn add_overlay(&self, c: &impl Class) {
        self.add(c.as_ref());
    }
    pub fn remove_overlay(&self, c: &impl Class) {
        c.as_ref().unparent();
    }
}
impl Builder<Overlay> {
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
}

// ---------------------------------------------------------------- canlandırma

/// 0 → 1 ilerleyen, çıkışta yavaşlayan geçiş.
#[derive(Default)]
pub(crate) struct Anim {
    start: Cell<Option<Instant>>,
    ms: Cell<f32>,
    from: Cell<f32>,
    to: Cell<f32>,
    pos: Cell<f32>,
    ticking: Cell<bool>,
}
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let p = t - 1.0;
    p * p * p + 1.0
}
impl Anim {
    pub fn pos(&self) -> f32 {
        self.pos.get()
    }
    pub fn target(&self) -> f32 {
        self.to.get()
    }
    pub fn running(&self) -> bool {
        self.start.get().is_some()
    }
    pub fn set(&self, v: f32) {
        self.start.set(None);
        self.pos.set(v);
        self.to.set(v);
    }
    /// Hedefe doğru başlatır. `step(w)` her karede, `done` durumu `running()` ile anlaşılır.
    pub fn go(&self, w: &Widget, to: f32, ms: f32, get: fn(&Widget) -> &Anim, step: fn(&Widget)) {
        if self.to.get() == to && (self.running() || self.pos.get() == to) {
            return;
        }
        self.from.set(self.pos.get());
        self.to.set(to);
        if ms <= 0.0 || !w.is_mapped() || !crate::settings::animations() {
            self.set(to);
            step(w);
            return;
        }
        self.ms.set(ms);
        self.start.set(Some(Instant::now()));
        step(w);
        if self.ticking.replace(true) {
            return;
        }
        w.add_tick_callback(move |w, _| {
            let a = get(w);
            let Some(s) = a.start.get() else {
                a.ticking.set(false);
                return ControlFlow::Break;
            };
            let t = (s.elapsed().as_secs_f32() * 1000.0 / a.ms.get()).min(1.0);
            a.pos.set(a.from.get() + (a.to.get() - a.from.get()) * ease_out_cubic(t));
            if t >= 1.0 {
                a.pos.set(a.to.get());
                a.start.set(None);
                a.ticking.set(false);
                step(w);
                return ControlFlow::Break;
            }
            step(w);
            ControlFlow::Continue
        });
    }
    /// Widget gizlendi: canlandırma sonuna atlar.
    pub fn finish(&self) -> bool {
        self.ticking.set(false);
        let r = self.start.take().is_some();
        if r {
            self.pos.set(self.to.get());
        }
        r
    }
}

// ---------------------------------------------------------------- Revealer

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RevealerTransitionType {
    None,
    Crossfade,
    SlideDown,
    SlideUp,
}
pub struct RevealerData {
    kind: Cell<RevealerTransitionType>,
    ms: Cell<u32>,
    reveal: Cell<bool>,
    a: Anim,
    revealed: Cell<bool>,
}
widget_class!(Revealer, RevealerData, Widget);
connect_notify!(Revealer { connect_child_revealed_notify => "child-revealed"; connect_reveal_child_notify => "reveal-child"; });
impl RevealerData {
    fn slides(&self) -> bool {
        matches!(self.kind.get(), RevealerTransitionType::SlideDown | RevealerTransitionType::SlideUp)
    }
}
impl Imp for RevealerData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        let m = bin_measure(w, o, for_size);
        if self.slides() && o == Vertical {
            let p = self.a.pos();
            return ((m.0 as f32 * p).round() as i32, (m.1 as f32 * p).round() as i32);
        }
        m
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        for k in w.kids() {
            if self.slides() && self.a.pos() < 1.0 {
                let h = k.measure(Vertical, width).1.max(height);
                // Aşağı kayan içerik üstten iner.
                let y = if self.kind.get() == RevealerTransitionType::SlideDown { height - h } else { 0 };
                k.allocate(0, y, width, h);
            } else {
                k.allocate(0, 0, width, height);
            }
        }
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let v = self.a.pos();
        if v <= 0.0 {
            return;
        }
        if self.kind.get() == RevealerTransitionType::Crossfade && v < 1.0 {
            p.push_opacity(v as f64);
            w.draw_kids(p);
            p.pop();
        } else if self.slides() && v < 1.0 {
            p.push_clip(&Rect::new(0.0, 0.0, w.width() as f32, w.height() as f32));
            w.draw_kids(p);
            p.pop();
        } else {
            w.draw_kids(p);
        }
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if !on && self.a.finish() {
            step_revealer(w);
        }
    }
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "reveal-child").then(|| self.reveal.get())
    }
}
fn step_revealer(w: &Widget) {
    let d = w.data::<RevealerData>();
    let vis = d.a.pos() > 0.0 || d.a.target() > 0.0;
    for k in w.kids() {
        k.set_child_visible(vis);
    }
    if d.slides() { w.queue_resize() } else { w.queue_draw() }
    let done = d.a.pos() >= 1.0;
    if d.revealed.replace(done) != done {
        w.notify("child-revealed");
    }
}
impl Revealer {
    pub fn new() -> Self {
        let d = RevealerData {
            kind: Cell::new(RevealerTransitionType::SlideDown),
            ms: Cell::new(250),
            reveal: Cell::new(false),
            a: Anim::default(),
            revealed: Cell::new(false),
        };
        Revealer::from_widget(Widget::create(&["Revealer", "Widget"], "revealer", B::new(d), vec![]))
    }
    pub fn builder() -> Builder<Revealer> {
        Builder(Revealer::new())
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        for k in self.kids() {
            k.unparent();
        }
        if let Some(c) = c {
            self.add(c.as_ref());
            step_revealer(self);
        }
    }
    pub fn child(&self) -> Option<Widget> {
        self.first_child()
    }
    pub fn set_reveal_child(&self, on: bool) {
        let d = self.d();
        if d.reveal.replace(on) == on {
            return;
        }
        let ms = if d.kind.get() == RevealerTransitionType::None { 0 } else { d.ms.get() };
        d.a.go(self, on as i32 as f32, ms as f32, |w| &w.data::<RevealerData>().a, step_revealer);
        self.notify("reveal-child");
    }
    pub fn reveals_child(&self) -> bool {
        self.d().reveal.get()
    }
    pub fn is_child_revealed(&self) -> bool {
        self.d().a.pos() >= 1.0
    }
    pub fn set_transition_type(&self, t: RevealerTransitionType) {
        self.d().kind.set(t);
    }
    pub fn set_transition_duration(&self, ms: u32) {
        self.d().ms.set(ms);
    }
}
impl Builder<Revealer> {
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
    pub fn reveal_child(self, on: bool) -> Self {
        self.0.set_reveal_child(on);
        self
    }
    pub fn transition_type(self, t: RevealerTransitionType) -> Self {
        self.0.set_transition_type(t);
        self
    }
    pub fn transition_duration(self, ms: u32) -> Self {
        self.0.set_transition_duration(ms);
        self
    }
}

// ---------------------------------------------------------------- Stack

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StackTransitionType {
    None,
    Crossfade,
    SlideLeft,
    SlideRight,
}
pub struct StackData {
    pages: RefCell<Vec<(Widget, String)>>,
    cur: RefCell<Option<Widget>>,
    prev: RefCell<WeakRef<Widget>>,
    /// `keep_frame`: sonraki geçişte eski sayfanın yerine sönen görüntü.
    still: RefCell<Option<crate::Texture>>,
    kind: Cell<StackTransitionType>,
    now: Cell<StackTransitionType>,
    ms: Cell<u32>,
    a: Anim,
    homogeneous: Cell<bool>,
}
widget_class!(Stack, StackData, Widget);
connect_notify!(Stack { connect_visible_child_name_notify => "visible-child"; });
impl Imp for StackData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        if self.homogeneous.get() {
            return bin_measure(w, o, for_size);
        }
        self.cur.borrow().as_ref().map_or((0, 0), |c| c.measure(o, for_size))
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        for k in w.kids() {
            if k.child_visible() {
                k.allocate(0, 0, width, height);
            }
        }
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let (cur, prev) = (self.cur.borrow().clone(), self.prev.borrow().upgrade());
        let (Some(cur), v) = (cur, self.a.pos()) else { return };
        let Some(prev) = prev.filter(|_| v < 1.0) else {
            cur.render(p);
            return;
        };
        match self.now.get() {
            StackTransitionType::Crossfade => {
                let still = self.still.borrow();
                let old = |p: &mut Painter| match &*still {
                    Some(t) => p.append_texture(t, &Rect::new(0.0, 0.0, t.width() as f32 / p.scale_factor(), t.height() as f32 / p.scale_factor())),
                    None => prev.render(p),
                };
                p.cross_fade(v as f64, old, |p| cur.render(p));
            }
            k => {
                let (ww, hh) = (w.width() as f32, w.height() as f32);
                let d = if k == StackTransitionType::SlideLeft { 1.0 } else { -1.0 };
                p.push_clip(&Rect::new(0.0, 0.0, ww, hh));
                for (k, x) in [(&prev, -v * ww * d), (&cur, (1.0 - v) * ww * d)] {
                    p.translate(&crate::gfx::Point::new(x.round(), 0.0));
                    k.render(p);
                    p.pop();
                }
                p.pop();
            }
        }
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if !on && self.a.finish() {
            step_stack(w);
        }
    }
}
fn step_stack(w: &Widget) {
    let d = w.data::<StackData>();
    if !d.a.running() {
        let prev = d.prev.borrow().upgrade();
        if let Some(p) = prev {
            if d.cur.borrow().as_ref() != Some(&p) {
                p.set_child_visible(false);
            }
            *d.prev.borrow_mut() = WeakRef::default();
        }
        *d.still.borrow_mut() = None;
    }
    w.queue_draw();
}
impl Stack {
    pub fn new() -> Self {
        let d = StackData {
            pages: RefCell::new(Vec::new()),
            cur: RefCell::new(None),
            prev: RefCell::new(WeakRef::default()),
            still: RefCell::new(None),
            kind: Cell::new(StackTransitionType::None),
            now: Cell::new(StackTransitionType::None),
            ms: Cell::new(200),
            a: Anim::default(),
            homogeneous: Cell::new(true),
        };
        d.a.set(1.0);
        Stack::from_widget(Widget::create(&["Stack", "Widget"], "stack", B::new(d), vec![]))
    }
    pub fn builder() -> Builder<Stack> {
        Builder(Stack::new())
    }
    pub fn add_named(&self, c: &impl Class, name: Option<&str>) {
        let c = c.as_ref();
        let d = self.d();
        d.pages.borrow_mut().push((c.clone(), name.unwrap_or("").to_string()));
        let first = d.cur.borrow().is_none();
        c.set_child_visible(first);
        self.add(c);
        if first {
            *d.cur.borrow_mut() = Some(c.clone());
            self.notify("visible-child");
        }
    }
    pub fn remove(&self, c: &impl Class) {
        let c = c.as_ref();
        let d = self.d();
        d.pages.borrow_mut().retain(|p| p.0 != *c);
        if d.prev.borrow().upgrade().as_ref() == Some(c) {
            d.a.set(1.0);
            *d.prev.borrow_mut() = WeakRef::default();
        }
        if d.cur.borrow().as_ref() == Some(c) {
            let n = d.pages.borrow().first().map(|p| p.0.clone());
            if let Some(n) = &n {
                n.set_child_visible(true);
            }
            *d.cur.borrow_mut() = n;
        }
        c.unparent();
        c.set_child_visible(true);
        self.queue_resize();
    }
    pub fn child_by_name(&self, n: &str) -> Option<Widget> {
        self.d().pages.borrow().iter().find(|p| p.1 == n).map(|p| p.0.clone())
    }
    pub fn visible_child(&self) -> Option<Widget> {
        self.d().cur.borrow().clone()
    }
    pub fn visible_child_name(&self) -> Option<String> {
        let d = self.d();
        let c = d.cur.borrow().clone()?;
        let n = d.pages.borrow().iter().find(|p| p.0 == c).map(|p| p.1.clone());
        n
    }
    /// Görünen sayfanın şu anki görüntüsünü saklar: içeriği birazdan boşalacak olsa da sonraki
    /// geçiş bu görüntüden başlar.
    pub fn keep_frame(&self) {
        let d = self.d();
        let c = d.cur.borrow().clone();
        *d.still.borrow_mut() = c.filter(|c| c.is_mapped() && crate::settings::animations()).map(|c| crate::snapshot(&c, crate::settings::scale()));
    }
    pub fn set_visible_child_name(&self, n: &str) {
        self.set_visible_child_full(n, self.d().kind.get());
    }
    pub fn set_visible_child_full(&self, n: &str, t: StackTransitionType) {
        let Some(c) = self.child_by_name(n) else { return };
        let d = self.d();
        let old = d.cur.borrow().clone();
        if old.as_ref() == Some(&c) {
            // Süren geçiş kesilsin istendi.
            if t == StackTransitionType::None && d.a.running() {
                d.a.set(1.0);
                step_stack(self);
            }
            return;
        }
        if d.a.running() {
            d.a.set(1.0);
            step_stack(self);
        }
        d.now.set(t);
        *d.cur.borrow_mut() = Some(c.clone());
        c.set_child_visible(true);
        let animate = t != StackTransitionType::None && d.ms.get() > 0 && self.is_mapped() && crate::settings::animations() && old.is_some();
        if let Some(o) = old {
            // Odak görünmeyen sayfada kalmasın.
            if let Some(s) = self.surface() {
                if s.focus().is_some_and(|f| f == o || f.is_ancestor(&o)) {
                    s.set_focus(None);
                }
            }
            if animate {
                *d.prev.borrow_mut() = WeakRef::new(&o);
                d.a.set(0.0);
                d.a.go(self, 1.0, d.ms.get() as f32, |w| &w.data::<StackData>().a, step_stack);
            } else {
                o.set_child_visible(false);
                d.a.set(1.0);
                *d.still.borrow_mut() = None;
            }
        }
        if d.homogeneous.get() { self.queue_allocate() } else { self.queue_resize() }
        self.queue_draw();
        self.notify("visible-child");
    }
    pub fn set_transition_type(&self, t: StackTransitionType) {
        self.d().kind.set(t);
    }
    pub fn set_transition_duration(&self, ms: u32) {
        self.d().ms.set(ms);
    }
    /// `false`: boyut yalnız görünen sayfaya göre.
    pub fn set_homogeneous(&self, h: bool) {
        self.d().homogeneous.set(h);
    }
}
impl Builder<Stack> {
    pub fn transition_type(self, t: StackTransitionType) -> Self {
        self.0.set_transition_type(t);
        self
    }
    pub fn transition_duration(self, ms: u32) -> Self {
        self.0.set_transition_duration(ms);
        self
    }
}

// ---------------------------------------------------------------- Grid

#[derive(Default)]
pub struct GridData {
    cells: RefCell<Vec<(Widget, i32, i32)>>,
    cs: Cell<i32>,
    rs: Cell<i32>,
    homogeneous: Cell<bool>,
}
widget_class!(Grid, GridData, Widget);
impl GridData {
    fn dims(&self) -> (usize, usize) {
        let c = self.cells.borrow();
        (c.iter().map(|c| c.1 + 1).max().unwrap_or(0) as usize, c.iter().map(|c| c.2 + 1).max().unwrap_or(0) as usize)
    }
    fn cols(&self, width: Option<i32>) -> Vec<(i32, i32)> {
        let (n, _) = self.dims();
        let mut v = vec![(0, 0); n];
        for (w, c, _) in self.cells.borrow().iter() {
            let m = w.measure(Horizontal, -1);
            let e = &mut v[*c as usize];
            *e = (e.0.max(m.0), e.1.max(m.1));
        }
        if self.homogeneous.get() {
            let m = v.iter().fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            v.iter_mut().for_each(|e| *e = m);
        }
        if let Some(w) = width {
            let gaps = self.cs.get() * (n as i32 - 1).max(0);
            let s = if self.homogeneous.get() {
                vec![((w - gaps) / n.max(1) as i32).max(0); n]
            } else {
                distribute(w - gaps, &v, &vec![false; n])
            };
            return s.into_iter().map(|s| (s, s)).collect();
        }
        v
    }
    fn rows(&self, cols: &[(i32, i32)]) -> Vec<i32> {
        let mut v = vec![0; self.dims().1];
        for (w, c, r) in self.cells.borrow().iter() {
            v[*r as usize] = v[*r as usize].max(w.measure(Vertical, cols[*c as usize].1).1);
        }
        v
    }
}
impl Imp for GridData {
    fn measure(&self, _w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        let (n, m) = self.dims();
        let c = self.cols((o == Vertical && for_size >= 0).then_some(for_size));
        if o == Horizontal {
            let g = self.cs.get() * (n as i32 - 1).max(0);
            return (c.iter().map(|c| c.0).sum::<i32>() + g, c.iter().map(|c| c.1).sum::<i32>() + g);
        }
        let h = self.rows(&c).iter().sum::<i32>() + self.rs.get() * (m as i32 - 1).max(0);
        (h, h)
    }
    fn allocate(&self, _w: &Widget, width: i32, _height: i32) {
        let c = self.cols(Some(width));
        let r = self.rows(&c);
        for (w, x, y) in self.cells.borrow().iter() {
            let px = c[..*x as usize].iter().map(|c| c.1 + self.cs.get()).sum();
            let py = r[..*y as usize].iter().map(|r| r + self.rs.get()).sum();
            w.allocate(px, py, c[*x as usize].1, r[*y as usize]);
        }
    }
}
impl Grid {
    pub fn new() -> Self {
        Grid::from_widget(Widget::create(&["Grid", "Widget"], "grid", B::new(GridData::default()), vec![]))
    }
    pub fn builder() -> Builder<Grid> {
        Builder(Grid::new())
    }
    /// Birden çok hücreye yayılma kullanılmıyor.
    pub fn attach(&self, c: &impl Class, x: i32, y: i32, _w: i32, _h: i32) {
        self.d().cells.borrow_mut().push((c.as_ref().clone(), x, y));
        self.add(c.as_ref());
    }
}
impl Builder<Grid> {
    pub fn column_spacing(self, s: i32) -> Self {
        self.0.d().cs.set(s);
        self
    }
    pub fn row_spacing(self, s: i32) -> Self {
        self.0.d().rs.set(s);
        self
    }
    pub fn column_homogeneous(self, h: bool) -> Self {
        self.0.d().homogeneous.set(h);
        self
    }
}

// ---------------------------------------------------------------- Clamp

pub struct ClampData {
    max: Cell<i32>,
    tight: Cell<i32>,
}
widget_class!(Clamp, ClampData, Widget);
impl ClampData {
    /// libadwaita'nın eğrisi: eşiğe kadar tam genişlik, sonra yavaşlayarak en büyüğe.
    fn child(&self, w: &Widget, width: i32) -> i32 {
        let (min, nat) = bin_measure(w, Horizontal, -1);
        let (max, lower) = (self.max.get().max(min) as f64, self.tight.get().min(self.max.get()).max(min) as f64);
        let upper = lower + 3.0 * (max - lower);
        let x = width as f64;
        let _ = nat;
        let r = if x <= lower {
            x
        } else if x >= upper {
            max
        } else {
            let p = (x - lower) / (upper - lower);
            lower + (max - lower) * ease_out_cubic(p as f32) as f64
        };
        r.round() as i32
    }
}
impl Imp for ClampData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        if o == Horizontal {
            let (a, b) = bin_measure(w, o, -1);
            return (a, b.min(self.max.get().max(a)));
        }
        bin_measure(w, o, if for_size < 0 { -1 } else { self.child(w, for_size) })
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let c = self.child(w, width);
        for k in w.kids() {
            k.allocate((width - c) / 2, 0, c, height);
        }
    }
}
impl Clamp {
    pub fn new() -> Self {
        let d = ClampData { max: Cell::new(600), tight: Cell::new(400) };
        Clamp::from_widget(Widget::create(&["Clamp", "Widget"], "clamp", B::new(d), vec![]))
    }
    pub fn builder() -> Builder<Clamp> {
        Builder(Clamp::new())
    }
}
impl Builder<Clamp> {
    pub fn child(self, c: &impl Class) -> Self {
        self.0.add(c.as_ref());
        self
    }
    pub fn maximum_size(self, v: i32) -> Self {
        self.0.d().max.set(v);
        self
    }
    pub fn tightening_threshold(self, v: i32) -> Self {
        self.0.d().tight.set(v);
        self
    }
}


#[cfg(test)]
mod tests {
    use super::distribute;

    #[test]
    fn dagitim() {
        assert_eq!(distribute(100, &[(10, 30), (10, 50)], &[false, false]), vec![30, 50]);
        assert_eq!(distribute(100, &[(10, 30), (10, 50)], &[true, false]), vec![50, 50]);
        assert_eq!(distribute(50, &[(10, 30), (10, 50)], &[false, false]).iter().sum::<i32>(), 50);
        assert_eq!(distribute(5, &[(10, 30), (10, 50)], &[false, true]), vec![10, 10]);
    }
}
