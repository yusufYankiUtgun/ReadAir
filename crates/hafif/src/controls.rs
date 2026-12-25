//! Basit denetimler: simge, resim, ayırıcı, dönen simge, ilerleme çubuğu, düğmeler, anahtar, kaydırıcı.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use crate::builder::Builder;
use crate::css::st;
use crate::gfx::{Rect, Texture};
use crate::glib::{ControlFlow, Signal, Variant};
use crate::layout;
use crate::paint::Painter;
use crate::widget::{Class, Imp, KeyEvent, Orientation, Press, ScrollEvent, WeakRef, Widget};
use crate::{connect_notify, connect_signal, widget_class, Label};
use Orientation::{Horizontal, Vertical};

// ---------------------------------------------------------------- simge

#[derive(Default)]
pub struct ImageData {
    name: RefCell<Option<String>>,
    px: Cell<i32>,
}
widget_class!(Image, ImageData, Widget);
impl ImageData {
    fn size(&self, w: &Widget) -> i32 {
        if self.px.get() > 0 { self.px.get() } else { w.style().icon_size.round() as i32 }
    }
}
impl Imp for ImageData {
    fn measure(&self, w: &Widget, _o: Orientation, _f: i32) -> (i32, i32) {
        let s = self.size(w);
        (s, s)
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let s = w.shown_style();
        let name = s.icon.clone().or_else(|| self.name.borrow().clone()).unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let k = self.size(w);
        crate::icons::draw(p, &name, ((w.width() - k) / 2) as f32, ((w.height() - k) / 2) as f32, k as f32, &s.color);
    }
}
impl Image {
    pub fn new() -> Self {
        Image::from_widget(Widget::create(&["Image", "Widget"], "image", Box::new(ImageData::default()), vec![]))
    }
    pub fn from_icon_name(n: &str) -> Self {
        let i = Image::new();
        i.set_icon_name(Some(n));
        i
    }
    pub fn builder() -> Builder<Image> {
        Builder(Image::new())
    }
    /// Simgesini CSS'ten (`-gtk-icon-source`) alan parça: ok, onay işareti…
    pub(crate) fn part(tag: &'static str, classes: &[&str]) -> Image {
        let i = Image::new();
        i.set_css_name(tag);
        for c in classes {
            i.add_css_class(c);
        }
        i
    }
    pub fn set_icon_name(&self, n: Option<&str>) {
        *self.d().name.borrow_mut() = n.map(str::to_string);
        self.queue_draw();
    }
    pub fn icon_name(&self) -> Option<String> {
        self.d().name.borrow().clone()
    }
    pub fn set_pixel_size(&self, px: i32) {
        self.d().px.set(px);
        self.queue_resize();
    }
}
impl Builder<Image> {
    pub fn icon_name(self, n: &str) -> Self {
        self.0.set_icon_name(Some(n));
        self
    }
    pub fn pixel_size(self, px: i32) -> Self {
        self.0.set_pixel_size(px);
        self
    }
}

// ---------------------------------------------------------------- resim

#[derive(Default)]
pub struct PictureData {
    tex: RefCell<Option<Texture>>,
}
widget_class!(Picture, PictureData, Widget);
impl Imp for PictureData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        let t = self.tex.borrow();
        let Some(t) = t.as_ref() else { return (0, 0) };
        let k = w.scale_factor();
        let (tw, th) = (t.width() / k, t.height() / k);
        match o {
            Horizontal => (0, tw),
            Vertical if for_size > 0 && for_size < tw => (0, th * for_size / tw.max(1)),
            Vertical => (0, th),
        }
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        if let Some(t) = self.tex.borrow().as_ref() {
            let (ww, hh) = (w.width() as f32, w.height() as f32);
            let k = (ww / t.width() as f32).min(hh / t.height() as f32);
            let (tw, th) = (t.width() as f32 * k, t.height() as f32 * k);
            p.append_texture(t, &Rect::new(((ww - tw) / 2.0).floor(), ((hh - th) / 2.0).floor(), tw, th));
        }
    }
}
impl Picture {
    pub fn new() -> Self {
        Picture::from_widget(Widget::create(&["Picture", "Widget"], "picture", Box::new(PictureData::default()), vec![]))
    }
    pub fn builder() -> Builder<Picture> {
        Builder(Picture::new())
    }
    pub fn set_paintable(&self, t: Option<&Texture>) {
        *self.d().tex.borrow_mut() = t.cloned();
        self.queue_resize();
        self.queue_draw();
    }
}

// ---------------------------------------------------------------- ayırıcı

widget_class!(Separator, layout::BoxData, Widget);
impl Separator {
    pub fn new(o: Orientation) -> Self {
        let w = Widget::create(&["Separator", "Widget"], "separator", Box::new(crate::widget::Bin), vec![]);
        w.add_css_class(if o == Horizontal { "horizontal" } else { "vertical" });
        Separator::from_widget(w)
    }
}

// ---------------------------------------------------------------- dönen simge

#[derive(Default)]
pub struct SpinnerData {
    on: Cell<bool>,
    ticking: Cell<bool>,
    from: Cell<Option<Instant>>,
}
widget_class!(Spinner, SpinnerData, Widget);
impl Imp for SpinnerData {
    fn draw(&self, w: &Widget, p: &mut Painter) {
        if !self.on.get() {
            return;
        }
        let (ww, hh) = (w.width() as f32, w.height() as f32);
        let s = ww.min(hh);
        let t = self.from.get().map_or(0.0, |t| t.elapsed().as_secs_f32()).fract();
        // Adwaita'nın çarkı: soluk halka üzerinde dönen yay.
        let c = w.color();
        let k = s / 16.0;
        let (cx, cy) = (ww / 2.0, hh / 2.0);
        let ring = |a0: f32, a1: f32| {
            let b = crate::gfx::PathBuilder::new();
            let n = 40;
            for i in 0..=n {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                let (x, y) = (cx + a.cos() * 6.0 * k, cy + a.sin() * 6.0 * k);
                if i == 0 { b.move_to(x, y) } else { b.line_to(x, y) }
            }
            b.to_path()
        };
        let st = crate::gfx::Stroke::new(2.0 * k);
        p.append_stroke(&ring(0.0, std::f32::consts::TAU), &st, &c.mul_alpha(0.15));
        let a = t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        p.append_stroke(&ring(a, a + 1.9), &st, &c);
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if on {
            tick_spinner(w);
        }
    }
}
fn tick_spinner(w: &Widget) {
    let d = w.data::<SpinnerData>();
    if !d.on.get() || !w.is_mapped() || d.ticking.replace(true) {
        return;
    }
    d.from.set(Some(Instant::now()));
    w.add_tick_callback(|w, _| {
        let d = w.data::<SpinnerData>();
        if !d.on.get() || !w.is_mapped() {
            d.ticking.set(false);
            return ControlFlow::Break;
        }
        w.queue_draw();
        ControlFlow::Continue
    });
}
impl Spinner {
    pub fn new() -> Self {
        Spinner::from_widget(Widget::create(&["Spinner", "Widget"], "spinner", Box::new(SpinnerData::default()), vec![]))
    }
    pub fn builder() -> Builder<Spinner> {
        Builder(Spinner::new())
    }
    pub fn start(&self) {
        self.set_spinning(true);
    }
    pub fn stop(&self) {
        self.set_spinning(false);
    }
    pub fn set_spinning(&self, on: bool) {
        if self.d().on.replace(on) != on {
            tick_spinner(self);
            self.queue_draw();
        }
    }
}
impl Builder<Spinner> {
    pub fn spinning(self, on: bool) -> Self {
        self.0.set_spinning(on);
        self
    }
}

// ---------------------------------------------------------------- ilerleme çubuğu

#[derive(Default)]
pub struct ProgressData {
    f: Cell<f64>,
}
widget_class!(ProgressBar, ProgressData, Widget);
struct Trough;
impl Imp for Trough {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        if o == Horizontal { (0, 0) } else { crate::widget::bin_measure(w, o, f) }
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let f = w.parent().map_or(0.0, |p| p.data::<ProgressData>().f.get());
        if let Some(k) = w.first_child() {
            k.allocate(0, 0, (width as f64 * f).round() as i32, height);
        }
    }
}
impl Imp for ProgressData {
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        // İz, çubuğun yüksekliğinde ortalanır.
        if let Some(k) = w.first_child() {
            let h = k.measure(Vertical, width).1.min(height.max(1));
            k.allocate(0, (height - h) / 2, width, h);
        }
    }
}
impl ProgressBar {
    pub fn new() -> Self {
        let w = Widget::create(&["ProgressBar", "Widget"], "progressbar", Box::new(ProgressData::default()), vec![]);
        w.add_css_class("horizontal");
        let t = Widget::part_with("trough", Box::new(Trough));
        t.set_overflow(crate::Overflow::Hidden);
        t.add(&Widget::part("progress"));
        w.add(&t);
        ProgressBar::from_widget(w)
    }
    pub fn builder() -> Builder<ProgressBar> {
        Builder(ProgressBar::new())
    }
    pub fn set_fraction(&self, f: f64) {
        let f = f.clamp(0.0, 1.0);
        if self.d().f.replace(f) != f {
            if let Some(t) = self.first_child() {
                t.queue_allocate();
            }
        }
    }
    pub fn fraction(&self) -> f64 {
        self.d().f.get()
    }
}
impl Builder<ProgressBar> {
    pub fn fraction(self, f: f64) -> Self {
        self.0.set_fraction(f);
        self
    }
}

// ---------------------------------------------------------------- düğmeler

/// Aynı gruptaki düğmelerden yalnız biri açık olur.
type Group = Rc<RefCell<Vec<WeakRef<Widget>>>>;

#[derive(Default)]
pub struct ButtonData {
    clicked: Signal<dyn Fn(&Button)>,
    toggled: Signal<dyn Fn(&ToggleButton)>,
    toggle: bool,
    active: Cell<bool>,
    group: RefCell<Option<Group>>,
    label: RefCell<Option<Label>>,
}
widget_class!(Button, ButtonData, Widget);
widget_class!(ToggleButton, ButtonData, Button, Widget);
connect_signal!(Button { connect_clicked => clicked(); });
connect_signal!(ToggleButton { connect_toggled => toggled(); });
connect_notify!(ToggleButton { connect_active_notify => "active"; });

impl Imp for ButtonData {
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button != 1 || !w.is_sensitive() {
            return false;
        }
        w.set_state(st::ACTIVE, true);
        if w.focus_on_click() {
            w.grab_focus();
        }
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        w.set_state(st::ACTIVE, w.contains(x, y));
    }
    fn release(&self, w: &Widget, e: &Press) {
        w.set_state(st::ACTIVE, false);
        if w.contains(e.x, e.y) && w.is_sensitive() {
            click(w);
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if !w.has_focus() || e.state & 12 != 0 || !matches!(e.sym, 0x20 | 0xff0d | 0xff8d) {
            return false;
        }
        click(w);
        true
    }
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "active").then(|| self.active.get())
    }
    fn set_bool(&self, w: &Widget, n: &str, v: bool) {
        if self.toggle && matches!(n, "active" | "action-state") {
            ToggleButton::from_widget(w.clone()).set_active(v);
        }
    }
    fn dispose(&self, _w: &Widget) {
        self.clicked.clear();
        self.toggled.clear();
    }
}
fn click(w: &Widget) {
    let d = w.data::<ButtonData>();
    let bound = w.0.action.borrow().as_ref().is_some_and(|a| a.bound.borrow().is_some());
    if d.toggle && !bound {
        // Gruptaki açık düğmeye basmak onu kapatmaz.
        if !(d.active.get() && d.group.borrow().is_some()) {
            ToggleButton::from_widget(w.clone()).set_active(!d.active.get());
        }
    }
    let b = Button::from_widget(w.clone());
    for f in d.clicked.list() {
        f(&b);
    }
    crate::actions::fire(w);
}
impl Button {
    fn make(chain: &'static [&'static str], toggle: bool) -> Widget {
        let w = Widget::create(chain, "button", Box::new(ButtonData { toggle, ..Default::default() }), vec![]);
        w.set_focusable(true);
        w
    }
    pub fn new() -> Self {
        Button::from_widget(Self::make(&["Button", "Widget"], false))
    }
    pub fn with_label(t: &str) -> Self {
        let b = Button::new();
        b.set_label(t);
        b
    }
    pub fn from_icon_name(n: &str) -> Self {
        let b = Button::new();
        b.set_icon_name(n);
        b
    }
    pub fn builder() -> Builder<Button> {
        Builder(Button::new())
    }
    fn put(&self, c: Option<&Widget>, class: Option<&str>) {
        for k in self.kids() {
            k.unparent();
        }
        *self.d().label.borrow_mut() = None;
        for k in ["image-button", "text-button"] {
            self.toggle_class(k, class == Some(k));
        }
        if let Some(c) = c {
            self.add(c);
        }
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        self.put(c.map(|c| c.as_ref()), None);
    }
    pub fn child(&self) -> Option<Widget> {
        self.first_child()
    }
    pub fn set_label(&self, t: &str) {
        if let Some(l) = self.d().label.borrow().as_ref() {
            l.set_label(t);
            return;
        }
        let l = Label::new(Some(t));
        self.put(Some(&l), Some("text-button"));
        *self.d().label.borrow_mut() = Some(l);
    }
    pub fn label(&self) -> Option<String> {
        self.d().label.borrow().as_ref().map(|l| l.label())
    }
    pub fn set_icon_name(&self, n: &str) {
        self.put(Some(&Image::from_icon_name(n)), Some("image-button"));
    }
    pub fn set_action_name(&self, n: Option<&str>) {
        crate::actions::set_name(self, n);
    }
    pub fn set_action_target_value(&self, v: Option<&Variant>) {
        crate::actions::set_target(self, v);
    }
    pub fn emit_clicked(&self) {
        click(self);
    }
}
macro_rules! button_builder {
    ($($t:ident),*) => { $(
        impl Builder<$t> {
            pub fn label(self, t: impl Into<String>) -> Self {
                self.0.set_label(&t.into());
                self
            }
            pub fn icon_name(self, n: &str) -> Self {
                self.0.set_icon_name(n);
                self
            }
            pub fn child(self, c: &impl Class) -> Self {
                self.0.set_child(Some(c));
                self
            }
        }
    )* };
}
button_builder!(Button, ToggleButton);

fn join(w: &Widget, slot: &RefCell<Option<Group>>, other: &RefCell<Option<Group>>, ow: &Widget) {
    let g = other.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(vec![ow.weak()]))).clone();
    g.borrow_mut().push(w.weak());
    *slot.borrow_mut() = Some(g);
}
fn others(w: &Widget, slot: &RefCell<Option<Group>>) -> Vec<Widget> {
    slot.borrow().as_ref().map(|g| g.borrow().iter().filter_map(|x| x.upgrade()).filter(|x| x != w).collect()).unwrap_or_default()
}
impl ToggleButton {
    pub fn new() -> Self {
        ToggleButton::from_widget(Button::make(&["ToggleButton", "Button", "Widget"], true)).tagged()
    }
    fn tagged(self) -> Self {
        self.add_css_class("toggle");
        self
    }
    pub fn builder() -> Builder<ToggleButton> {
        Builder(ToggleButton::new())
    }
    pub fn is_active(&self) -> bool {
        self.d().active.get()
    }
    pub fn set_active(&self, on: bool) {
        let d = self.d();
        if d.active.replace(on) == on {
            return;
        }
        self.set_state(st::CHECKED, on);
        if on {
            for o in others(self, &d.group) {
                ToggleButton::from_widget(o).set_active(false);
            }
        }
        for f in d.toggled.list() {
            f(self);
        }
        self.notify("active");
    }
    pub fn set_group(&self, g: Option<&ToggleButton>) {
        if let Some(g) = g {
            join(self, &self.d().group, &g.d().group, g);
        }
    }
}
impl Builder<ToggleButton> {
    pub fn active(self, on: bool) -> Self {
        self.0.set_active(on);
        self
    }
    pub fn group(self, g: &ToggleButton) -> Self {
        self.0.set_group(Some(g));
        self
    }
}

// ---------------------------------------------------------------- onay düğmesi

#[derive(Default)]
pub struct CheckData {
    active: Cell<bool>,
    toggled: Signal<dyn Fn(&CheckButton)>,
    group: RefCell<Option<Group>>,
}
widget_class!(CheckButton, CheckData, Widget);
connect_signal!(CheckButton { connect_toggled => toggled(); });
/// Yan yana parçalar: işaret ve yazı.
impl Imp for CheckData {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let k = w.kids();
        let m: Vec<(i32, i32)> = k.iter().map(|k| k.measure(o, -1)).collect();
        if o == Vertical {
            return m.iter().fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        }
        let g = w.style().spacing as i32 * (k.len() as i32 - 1).max(0);
        (m.iter().map(|m| m.0).sum::<i32>() + g, m.iter().map(|m| m.1).sum::<i32>() + g)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let g = w.style().spacing as i32;
        let mut x = 0;
        for (i, k) in w.kids().iter().enumerate() {
            let s = if i == 0 { k.measure(Horizontal, -1).1 } else { width - x };
            // İşaret kendi boyutunda, dikeyde ortalı.
            let h = if i == 0 { k.measure(Vertical, s).1.min(height) } else { height };
            k.allocate(x, (height - h) / 2, s, h);
            x += s + g;
        }
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button != 1 || !w.is_sensitive() {
            return false;
        }
        w.set_state(st::ACTIVE, true);
        if let Some(k) = w.first_child() {
            k.set_state(st::ACTIVE, true);
        }
        if w.focus_on_click() {
            w.grab_focus();
        }
        true
    }
    fn release(&self, w: &Widget, e: &Press) {
        self.cancel(w);
        if w.contains(e.x, e.y) && w.is_sensitive() {
            check(w);
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
        if let Some(k) = w.first_child() {
            k.set_state(st::ACTIVE, false);
        }
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if !w.has_focus() || e.state & 12 != 0 || !matches!(e.sym, 0x20 | 0xff0d | 0xff8d) {
            return false;
        }
        check(w);
        true
    }
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "active").then(|| self.active.get())
    }
    fn set_bool(&self, w: &Widget, _n: &str, v: bool) {
        CheckButton::from_widget(w.clone()).set_active(v);
    }
}
fn check(w: &Widget) {
    let d = w.data::<CheckData>();
    if crate::actions::fire(w) {
        return;
    }
    let grouped = d.group.borrow().is_some();
    if !(grouped && d.active.get()) {
        CheckButton::from_widget(w.clone()).set_active(!d.active.get());
    }
}
impl CheckButton {
    pub fn new() -> Self {
        let w = Widget::create(&["CheckButton", "Widget"], "checkbutton", Box::new(CheckData::default()), vec![]);
        w.set_focusable(true);
        w.add(&Image::part("check", &[]));
        CheckButton::from_widget(w)
    }
    pub fn builder() -> Builder<CheckButton> {
        Builder(CheckButton::new())
    }
    pub fn set_label(&self, t: &str) {
        let k = self.kids();
        if let Some(l) = k.get(1) {
            l.unparent();
        }
        let l = Label::new(Some(t));
        l.set_xalign(0.0);
        self.add(&l);
        self.add_css_class("text-button");
    }
    pub fn is_active(&self) -> bool {
        self.d().active.get()
    }
    pub fn set_active(&self, on: bool) {
        let d = self.d();
        if d.active.replace(on) == on {
            return;
        }
        self.set_state(st::CHECKED, on);
        if let Some(k) = self.first_child() {
            k.set_state(st::CHECKED, on);
        }
        if on {
            for o in others(self, &d.group) {
                CheckButton::from_widget(o).set_active(false);
            }
        }
        for f in d.toggled.list() {
            f(self);
        }
        self.notify("active");
    }
    pub fn set_group(&self, g: Option<&CheckButton>) {
        if let Some(g) = g {
            join(self, &self.d().group, &g.d().group, g);
            for w in [self, g] {
                if let Some(k) = w.first_child() {
                    k.set_css_name("radio");
                    k.clear_style();
                    k.queue_resize();
                }
            }
        }
    }
    pub fn set_action_name(&self, n: Option<&str>) {
        crate::actions::set_name(self, n);
    }
    pub fn set_action_target_value(&self, v: Option<&Variant>) {
        crate::actions::set_target(self, v);
    }
}
impl Builder<CheckButton> {
    pub fn label(self, t: impl Into<String>) -> Self {
        self.0.set_label(&t.into());
        self
    }
    pub fn active(self, on: bool) -> Self {
        self.0.set_active(on);
        self
    }
    pub fn group(self, g: &CheckButton) -> Self {
        self.0.set_group(Some(g));
        self
    }
}

// ---------------------------------------------------------------- anahtar

#[derive(Default)]
pub struct SwitchData {
    on: Cell<bool>,
    a: layout::Anim,
    /// Sürükleme: (basış x'i, başlangıç konumu, sürüklendi mi).
    grab: Cell<(f64, f32, bool)>,
}
widget_class!(Switch, SwitchData, Widget);
connect_notify!(Switch { connect_active_notify => "active"; });
impl Imp for SwitchData {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let s = w.first_child().map_or(20, |k| k.measure(o, -1).1);
        // libadwaita: düğmenin iki katı ve biraz pay.
        let n = if o == Horizontal { s * 2 } else { s };
        (n, n)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        if let Some(k) = w.first_child() {
            let s = k.measure(Horizontal, -1).1;
            k.allocate(((width - s) as f32 * self.a.pos()).round() as i32, 0, s, height);
        }
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button != 1 || !w.is_sensitive() {
            return false;
        }
        w.set_state(st::ACTIVE, true);
        self.grab.set((e.x, self.a.pos(), false));
        w.grab_focus();
        true
    }
    fn drag(&self, w: &Widget, x: f64, _y: f64) {
        let (x0, p, moved) = self.grab.get();
        if moved || (x - x0).abs() > 8.0 {
            self.grab.set((x0, p, true));
            let r = (w.width() / 2).max(1) as f32;
            self.a.set((p + (x - x0) as f32 / r).clamp(0.0, 1.0));
            w.queue_allocate();
        }
    }
    fn release(&self, w: &Widget, e: &Press) {
        w.set_state(st::ACTIVE, false);
        let s = Switch::from_widget(w.clone());
        if self.grab.get().2 {
            let on = self.a.pos() > 0.5;
            slide(w, on);
            s.set_active(on);
        } else if w.contains(e.x, e.y) {
            s.set_active(!self.on.get());
        }
    }
    fn cancel(&self, w: &Widget) {
        w.set_state(st::ACTIVE, false);
        slide(w, self.on.get());
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if !w.has_focus() || e.state & 12 != 0 || !matches!(e.sym, 0x20 | 0xff0d | 0xff8d) {
            return false;
        }
        Switch::from_widget(w.clone()).set_active(!self.on.get());
        true
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if !on && self.a.finish() {
            w.queue_allocate();
        }
    }
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "active").then(|| self.on.get())
    }
    fn set_bool(&self, w: &Widget, _n: &str, v: bool) {
        Switch::from_widget(w.clone()).set_active(v);
    }
}
fn slide(w: &Widget, on: bool) {
    w.data::<SwitchData>().a.go(w, on as i32 as f32, 100.0, |w| &w.data::<SwitchData>().a, |w| w.queue_allocate());
}
impl Switch {
    pub fn new() -> Self {
        let w = Widget::create(&["Switch", "Widget"], "switch", Box::new(SwitchData::default()), vec![]);
        w.set_focusable(true);
        w.add(&Widget::part("slider"));
        Switch::from_widget(w)
    }
    pub fn is_active(&self) -> bool {
        self.d().on.get()
    }
    pub fn set_active(&self, on: bool) {
        if self.d().on.replace(on) == on {
            return;
        }
        self.set_state(st::CHECKED, on);
        slide(self, on);
        self.notify("active");
    }
}

// ---------------------------------------------------------------- kaydırıcı

pub struct ScaleData {
    min: f64,
    max: f64,
    step: f64,
    value: Cell<f64>,
    changed: Signal<dyn Fn(&Scale)>,
    /// Basış noktasının düğmenin ortasından kayması; `None`: basılı değil.
    grab: Cell<Option<f64>>,
}
widget_class!(Scale, ScaleData, Widget);
connect_signal!(Scale { connect_value_changed => changed(); });
const KNOB: i32 = 20;
/// Düğme CSS'te -8 px paylıdır: ölçüye 4 px katılır, oluk da 4 px kalınlıktadır.
const KNOB_BOX: i32 = 4;
struct ScaleTrough;
impl Imp for ScaleTrough {
    fn measure(&self, _w: &Widget, _o: Orientation, _f: i32) -> (i32, i32) {
        (KNOB_BOX, KNOB_BOX)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let f = w.parent().map_or(0.0, |p| p.data::<ScaleData>().frac());
        let k = w.kids();
        let x = ((width - KNOB_BOX) as f64 * f).round() as i32;
        k[0].allocate(0, 0, x + KNOB_BOX / 2, height);
        k[1].allocate(x + (KNOB_BOX - KNOB) / 2, (height - KNOB) / 2, KNOB, KNOB);
    }
}
impl ScaleData {
    fn frac(&self) -> f64 {
        if self.max > self.min { (self.value.get() - self.min) / (self.max - self.min) } else { 0.0 }
    }
    fn at(&self, w: &Widget, x: f64) -> f64 {
        let r = (w.width() - KNOB_BOX).max(1) as f64;
        self.min + ((x - KNOB_BOX as f64 / 2.0) / r).clamp(0.0, 1.0) * (self.max - self.min)
    }
}
impl Imp for ScaleData {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        if o == Horizontal { (KNOB_BOX, KNOB_BOX) } else { crate::widget::bin_measure(w, o, f) }
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        if let Some(t) = w.first_child() {
            let h = t.measure(Vertical, width).1;
            t.allocate(0, (height - h) / 2, width, h);
        }
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if e.button != 1 || !w.is_sensitive() {
            return false;
        }
        w.set_state(st::ACTIVE, true);
        w.grab_focus();
        let knob = (w.width() - KNOB_BOX) as f64 * self.frac() + KNOB_BOX as f64 / 2.0;
        let off = e.x - knob;
        if off.abs() <= KNOB as f64 / 2.0 {
            self.grab.set(Some(off));
        } else {
            self.grab.set(Some(0.0));
            Scale::from_widget(w.clone()).set_value(self.at(w, e.x));
        }
        true
    }
    fn drag(&self, w: &Widget, x: f64, _y: f64) {
        if let Some(o) = self.grab.get() {
            Scale::from_widget(w.clone()).set_value(self.at(w, x - o));
        }
    }
    fn release(&self, w: &Widget, _e: &Press) {
        self.cancel(w);
    }
    fn cancel(&self, w: &Widget) {
        self.grab.set(None);
        w.set_state(st::ACTIVE, false);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if e.state & 12 != 0 {
            return false;
        }
        let page = (self.max - self.min) / 10.0;
        let v = self.value.get();
        let n = match e.sym {
            0xff51 | 0xff54 | 0xff96 | 0xff99 => v - self.step,
            0xff52 | 0xff53 | 0xff97 | 0xff98 => v + self.step,
            0xff55 => v + page,
            0xff56 => v - page,
            0xff50 => self.min,
            0xff57 => self.max,
            _ => return false,
        };
        Scale::from_widget(w.clone()).set_value(n);
        true
    }
    fn scroll(&self, w: &Widget, e: &ScrollEvent) -> bool {
        if e.stop || !w.is_sensitive() {
            return false;
        }
        let d = e.dx - e.dy;
        let k = ((self.max - self.min) / 30.0).max(self.step);
        Scale::from_widget(w.clone()).set_value(self.value.get() + d * k);
        true
    }
}
impl Scale {
    pub fn with_range(_o: Orientation, min: f64, max: f64, step: f64) -> Self {
        let d = ScaleData { min, max, step, value: Cell::new(min), changed: Signal::default(), grab: Cell::new(None) };
        let w = Widget::create(&["Scale", "Widget"], "scale", Box::new(d), vec![]);
        w.add_css_class("horizontal");
        w.set_focusable(true);
        let t = Widget::part_with("trough", Box::new(ScaleTrough));
        t.add(&Widget::part("highlight"));
        t.add(&Widget::part("slider"));
        w.add(&t);
        Scale::from_widget(w)
    }
    pub fn value(&self) -> f64 {
        self.d().value.get()
    }
    pub fn set_value(&self, v: f64) {
        let d = self.d();
        // Adıma yuvarlanır (GtkScale'in basamak sayısı gibi).
        let digits = (-d.step.log10()).ceil().max(0.0);
        let p = 10f64.powf(digits);
        let v = ((v * p).round() / p).clamp(d.min, d.max);
        if (d.value.replace(v) - v).abs() < 1e-9 {
            return;
        }
        if let Some(t) = self.first_child() {
            t.queue_allocate();
        }
        for f in d.changed.list() {
            f(self);
        }
    }
    /// Değer yazısı kullanılmıyor.
    pub fn set_draw_value(&self, _on: bool) {}
}

// ---------------------------------------------------------------- renk düğmesi

pub struct ColorDialog;
impl ColorDialog {
    pub fn builder() -> ColorDialog {
        ColorDialog
    }
    pub fn with_alpha(self, _a: bool) -> Self {
        self
    }
    pub fn build(self) -> Self {
        self
    }
}
pub struct ColorButtonData {
    rgba: Cell<crate::gfx::RGBA>,
}
widget_class!(ColorDialogButton, ColorButtonData, Widget);
connect_notify!(ColorDialogButton { connect_rgba_notify => "rgba"; });
impl Imp for ColorButtonData {}
struct Swatch;
impl Imp for Swatch {
    fn measure(&self, _w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        if o == Horizontal { (35, 35) } else { (24, 24) }
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let c = w.ancestor_of::<ColorDialogButton>().map(|b| b.rgba()).unwrap_or(crate::gfx::RGBA::BLACK);
        let r = Rect::new(0.0, 0.0, w.width() as f32, w.height() as f32);
        p.fill_round(&r, [2.5; 4], &c);
        let edge = w.color().mul_alpha(0.15);
        p.fill_ring(&r, [2.5; 4], &r.inset(1.0, 1.0, 1.0, 1.0), [2.0; 4], &edge);
    }
}
impl ColorDialogButton {
    pub fn builder() -> Builder<ColorDialogButton> {
        let d = ColorButtonData { rgba: Cell::new(crate::gfx::RGBA::BLACK) };
        let w = Widget::create(&["ColorDialogButton", "Widget"], "colorbutton", Box::new(d), vec![]);
        let b = Button::new();
        b.set_child(Some(&Widget::part_with("colorswatch", Box::new(Swatch))));
        b.add_css_class("color");
        w.add(&b);
        let ww = w.weak();
        b.connect_clicked(move |b| {
            let Some(w) = ww.upgrade().map(ColorDialogButton::from_widget) else { return };
            let we = w.downgrade();
            crate::dialog::choose_color(b.root().as_ref(), &w.rgba(), move |c| {
                if let Some(w) = we.upgrade() {
                    w.set_rgba(&c);
                }
            });
        });
        Builder(ColorDialogButton::from_widget(w))
    }
    pub fn rgba(&self) -> crate::gfx::RGBA {
        self.d().rgba.get()
    }
    pub fn set_rgba(&self, c: &crate::gfx::RGBA) {
        if self.d().rgba.replace(*c) != *c {
            self.queue_draw();
            self.notify("rgba");
        }
    }
}
impl Builder<ColorDialogButton> {
    pub fn dialog(self, _d: &ColorDialog) -> Self {
        self
    }
}
