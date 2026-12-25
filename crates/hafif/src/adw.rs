//! libadwaita bileşenlerinin karşılıkları: başlık çubuğu, araç çubuğu görünümü, bölünmüş görünüm,
//! bildirim, liste satırları, durum sayfası. Sekmeler `tabs.rs`'te.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

pub use crate::app::Application;
pub use crate::dialog::{AboutDialog, AlertDialog, Dialog, ResponseAppearance};
pub use crate::layout::Clamp;
pub use crate::settings::{ColorScheme, StyleManager};
pub use crate::tabs::{tab_key, TabBar, TabPage, TabView};
pub use crate::window::ApplicationWindow;
pub mod prelude {
    pub use crate::prelude::*;
}

use crate::builder::Builder;
use crate::css::st;
use crate::entry::Edit;
use crate::glib::{self, Signal, SourceId};
use crate::layout::{center_box, Anim};
use crate::widget::{bin_measure, Class, Imp, Orientation, Press, Widget};
use crate::window::Window;
use crate::{connect_notify, widget_class, Align, Button, Ellipsize, Image, Label, ListBox, ListBoxRow, Overflow, PolicyType, ScrolledWindow, SelectionMode, Stack, Switch, Wrap};
use Orientation::{Horizontal, Vertical};

// ---------------------------------------------------------------- başlık çubuğu

/// Sürükleyince pencereyi taşıyan alan.
pub(crate) struct Handle;
impl Handle {
    pub(crate) fn part(child: &Widget) -> Widget {
        let w = Widget::part_with("windowhandle", Box::new(Handle));
        w.add(child);
        w.attach_data(Cell::new(None::<(f64, f64)>));
        w
    }
}
impl Imp for Handle {
    fn press(&self, w: &Widget, e: &Press) -> bool {
        let Some(r) = w.root() else { return false };
        let at = w.data::<Cell<Option<(f64, f64)>>>();
        at.set(None);
        match (e.button, e.n) {
            (1, 1) => at.set(Some((e.x, e.y))),
            (1, 2) => Window::from_widget(r).toggle_maximized(),
            (3, _) => {
                if let Some(s) = r.surface() {
                    s.window_menu();
                }
            }
            _ => return false,
        }
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        let at = w.data::<Cell<Option<(f64, f64)>>>();
        if let Some(a) = at.get() {
            if (x - a.0).hypot(y - a.1) >= 8.0 {
                at.set(None);
                if let Some(s) = w.surface() {
                    s.begin_moveresize(8);
                }
            }
        }
    }
}

/// Pencere düğmeleri (küçült, büyüt, kapat).
struct Controls;
impl Imp for Controls {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        w.data::<crate::layout::BoxData>().measure(w, o, f)
    }
    fn allocate(&self, w: &Widget, a: i32, b: i32) {
        w.data::<crate::layout::BoxData>().allocate(w, a, b);
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if on {
            sync_controls(w);
        }
    }
}
fn window_controls(end: bool) -> Widget {
    let w = Widget::part_with("windowcontrols", Box::new(Controls));
    w.attach_data(crate::layout::BoxData::row());
    w.add_css_class(if end { "end" } else { "start" });
    w.set_visible(false);
    w
}
/// Düğmeleri bulunduğu yere (pencere ya da diyalog) göre kurar.
fn sync_controls(w: &Widget) {
    let end = w.has_css_class("end");
    let dialog = w.ancestor_of::<Dialog>();
    let Some(root) = w.root() else { return };
    let win = Window::from_widget(root);
    let mut names = crate::settings::window_buttons(end);
    if dialog.is_some() {
        names.retain(|n| n == "close");
    }
    if w.n_kids() == 0 {
        for n in &names {
            let b = Button::new();
            b.set_focusable(false);
            b.add_css_class(n);
            let (dlg, ww, n2) = (dialog.as_ref().map(|d| d.downgrade()), win.downgrade(), n.clone());
            b.connect_clicked(move |_| {
                let Some(w) = ww.upgrade() else { return };
                match (n2.as_str(), &dlg) {
                    ("close", Some(d)) => {
                        if let Some(d) = d.upgrade() {
                            d.dismiss();
                        }
                    }
                    ("close", None) => w.close(),
                    ("maximize", _) => w.toggle_maximized(),
                    _ => w.minimize(),
                }
            });
            w.add(&b);
        }
        if dialog.is_none() {
            let me = w.weak();
            win.on_notify(
                "maximized",
                Rc::new(move || {
                    if let Some(w) = me.upgrade().filter(|w| w.is_mapped()) {
                        sync_controls(&w);
                    }
                }),
            );
        }
    }
    for k in w.kids() {
        let max = k.has_css_class("maximize");
        let (icon, tip) = if max {
            if win.is_maximized() { ("window-restore-symbolic", "Geri Yükle") } else { ("window-maximize-symbolic", "Büyüt") }
        } else if k.has_css_class("minimize") {
            ("window-minimize-symbolic", "Küçült")
        } else {
            ("window-close-symbolic", "Kapat")
        };
        let b = Button::from_widget(k);
        if b.child().and_then(|c| Image::from_widget(c).icon_name()).as_deref() != Some(icon) {
            b.set_icon_name(icon);
            b.set_tooltip_text(Some(tip));
        }
    }
}

pub struct HeaderData {
    start: crate::Box,
    end: crate::Box,
    title: Widget,
    ctl: [Widget; 2],
    custom: Cell<bool>,
}
widget_class!(HeaderBar, HeaderData, Widget);
connect_notify!(HeaderBar { connect_narrow_notify => "narrow"; });
impl Imp for HeaderData {
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        // Motor geçişi sağ grupta dururken bile iki yanın düğmeleri üst üste binmesin.
        let narrow = width < 500;
        if w.has_css_class("narrow") != narrow {
            w.toggle_class("narrow", narrow);
            w.notify("narrow");
        }
        for k in w.kids() {
            k.allocate(0, 0, width, height);
        }
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if on && !self.custom.get() {
            // Başlık verilmediyse diyaloğun ya da pencerenin adı.
            let t = match w.ancestor_of::<Dialog>() {
                Some(d) => d.title(),
                None => w.root().map(|r| Window::from_widget(r).title()).unwrap_or_default(),
            };
            let l = Label::builder().label(t).ellipsize(Ellipsize::End).build();
            l.add_css_class("title");
            HeaderBar::from_widget(w.clone()).put_title(Some(&l));
        }
    }
}
impl HeaderBar {
    pub fn new() -> Self {
        let (start, end) = (crate::Box::new(Horizontal, 0), crate::Box::new(Horizontal, 0));
        start.add_css_class("start");
        end.add_css_class("end");
        let ctl = [window_controls(false), window_controls(true)];
        start.append(&ctl[0]);
        end.append(&ctl[1]);
        let title = Widget::part_with("title", Box::new(crate::widget::Bin));
        title.set_valign(Align::Fill);
        let bx = center_box("box", &start, &title, &end);
        let d = HeaderData { start, end, title, ctl, custom: Cell::new(false) };
        let w = Widget::create(&["HeaderBar", "Widget"], "headerbar", Box::new(d), vec![]);
        w.add(&Handle::part(&bx));
        let h = HeaderBar::from_widget(w);
        h.d().ctl[0].set_visible(!crate::settings::window_buttons(false).is_empty());
        h.d().ctl[1].set_visible(!crate::settings::window_buttons(true).is_empty());
        h
    }
    pub fn builder() -> Builder<HeaderBar> {
        Builder(HeaderBar::new())
    }
    pub fn is_narrow(&self) -> bool {
        self.has_css_class("narrow")
    }
    pub fn pack_start(&self, c: &impl Class) {
        self.d().start.append(c);
    }
    pub fn pack_end(&self, c: &impl Class) {
        // Sağa eklenenler sağdan sola dizilir.
        self.d().end.prepend(c);
    }
    fn put_title(&self, c: Option<&Widget>) {
        for k in self.d().title.kids() {
            k.unparent();
        }
        if let Some(c) = c {
            c.set_valign(Align::Center);
            self.d().title.add(c);
        }
    }
    pub fn set_title_widget(&self, c: Option<&impl Class>) {
        self.d().custom.set(c.is_some());
        self.put_title(c.map(|c| c.as_ref()));
    }
}
impl Builder<HeaderBar> {
    pub fn title_widget(self, c: &impl Class) -> Self {
        self.0.set_title_widget(Some(c));
        self
    }
    pub fn show_start_title_buttons(self, on: bool) -> Self {
        if !on {
            self.0.d().ctl[0].set_visible(false);
        }
        self
    }
    pub fn show_end_title_buttons(self, on: bool) -> Self {
        if !on {
            self.0.d().ctl[1].set_visible(false);
        }
        self
    }
}

pub struct TitleData(Label, Label);
widget_class!(WindowTitle, TitleData, Widget);
impl Imp for TitleData {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let k: Vec<(i32, i32)> = w.kids().iter().map(|k| k.measure(o, -1)).collect();
        if o == Horizontal { k.iter().fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1))) } else { k.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)) }
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let hs: Vec<i32> = w.kids().iter().map(|k| k.measure(Vertical, width).1).collect();
        let mut y = (height - hs.iter().sum::<i32>()) / 2;
        for (k, h) in w.kids().iter().zip(hs) {
            k.allocate(0, y, width, h);
            y += h;
        }
    }
}
impl WindowTitle {
    pub fn new(t: &str, s: &str) -> Self {
        let l = |t: &str, c: &str| {
            let l = Label::builder().label(t).ellipsize(Ellipsize::End).build();
            l.add_css_class(c);
            l.set_visible(!t.is_empty());
            l
        };
        let (a, b) = (l(t, "title"), l(s, "subtitle"));
        let w = Widget::create(&["WindowTitle", "Widget"], "windowtitle", Box::new(TitleData(a.clone(), b.clone())), vec![]);
        w.add(&a);
        w.add(&b);
        WindowTitle::from_widget(w)
    }
    pub fn set_title(&self, t: &str) {
        self.d().0.set_label(t);
        self.d().0.set_visible(!t.is_empty());
    }
    pub fn set_subtitle(&self, t: &str) {
        self.d().1.set_label(t);
        self.d().1.set_visible(!t.is_empty());
    }
    pub fn title(&self) -> String {
        self.d().0.label()
    }
    pub fn subtitle(&self) -> String {
        self.d().1.label()
    }
}

// ---------------------------------------------------------------- ToolbarView

pub struct ToolbarData {
    top: crate::Box,
    content: RefCell<Option<Widget>>,
    shown: Anim,
}
widget_class!(ToolbarView, ToolbarData, Widget);
impl ToolbarData {
    fn top_height(&self, width: i32) -> (i32, i32) {
        let h = self.top.measure(Vertical, width).1;
        (h, (h as f32 * self.shown.pos()).round() as i32)
    }
    /// Birden çok görünür çubukta aradaki boşluk daralır.
    fn collapse(&self) {
        let n = self.top.kids().iter().filter(|k| k.is_visible() && k.measure(Vertical, -1).1 > 0).count();
        self.top.toggle_class("collapse-spacing", n > 1);
    }
}
impl Imp for ToolbarData {
    fn measure(&self, _w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        self.collapse();
        let c = self.content.borrow().as_ref().map_or((0, 0), |c| c.measure(o, f));
        let t = self.top.measure(o, f);
        if o == Horizontal {
            return (c.0.max(t.0), c.1.max(t.1));
        }
        let h = self.top_height(f).1;
        (c.0 + h, c.1 + h)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        self.collapse();
        let (full, h) = self.top_height(width);
        if let Some(c) = self.content.borrow().as_ref() {
            c.allocate(0, h, width, (height - h).max(0));
        }
        self.top.set_child_visible(h > 0);
        self.top.allocate(0, h - full, width, full);
        w.toggle_class("undershoot-top", h > 0);
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if !on && self.shown.finish() {
            w.queue_allocate();
        }
    }
}
impl ToolbarView {
    pub fn new() -> Self {
        let d = ToolbarData { top: crate::Box::new(Vertical, 0), content: RefCell::new(None), shown: Anim::default() };
        d.shown.set(1.0);
        d.top.add_css_class("top-bar");
        let t = d.top.clone();
        let w = Widget::create(&["ToolbarView", "Widget"], "toolbarview", Box::new(d), vec![]);
        w.set_overflow(Overflow::Hidden);
        w.add(&t);
        ToolbarView::from_widget(w)
    }
    pub fn add_top_bar(&self, c: &impl Class) {
        self.d().top.append(c);
    }
    pub fn remove(&self, c: &impl Class) {
        if self.d().content.borrow().as_ref() == Some(c.as_ref()) {
            *self.d().content.borrow_mut() = None;
        }
        c.as_ref().unparent();
    }
    pub fn set_content(&self, c: Option<&impl Class>) {
        if let Some(o) = self.d().content.borrow_mut().take() {
            o.unparent();
        }
        if let Some(c) = c {
            // Üst çubuk içeriğin üstünde çizilir (gölgesi görünsün).
            self.insert_kid(c.as_ref(), Some(0));
            *self.d().content.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    pub fn set_reveal_top_bars(&self, on: bool) {
        self.d().shown.go(self, on as i32 as f32, 200.0, |w| &w.data::<ToolbarData>().shown, |w| w.queue_resize());
    }
    pub fn reveals_top_bars(&self) -> bool {
        self.d().shown.target() > 0.5
    }
}

// ---------------------------------------------------------------- OverlaySplitView

/// Dar pencerede içeriğin üstüne açılan panelin dışına tıklayarak kapat.
struct Scrim;
impl Imp for Scrim {
    fn press(&self, w: &Widget, _event: &Press) -> bool {
        if let Some(split) = w.ancestor_of::<OverlaySplitView>() {
            split.set_show_sidebar(false);
        }
        true
    }
}

pub struct SplitData {
    scrim: Widget,
    collapsed: Cell<bool>,
    wide_open: Cell<bool>,
    side: RefCell<Option<Widget>>,
    content: RefCell<Option<Widget>>,
    min: Cell<f64>,
    max: Cell<f64>,
    frac: Cell<f64>,
    shown: Anim,
    on: Cell<bool>,
}
widget_class!(OverlaySplitView, SplitData, Widget);
connect_notify!(OverlaySplitView { connect_show_sidebar_notify => "show-sidebar"; });
impl SplitData {
    fn width(&self, total: i32) -> i32 {
        let side = self.side.borrow();
        let m = side.as_ref().map_or(0, |s| s.measure(Horizontal, -1).0);
        ((total as f64 * self.frac.get()).clamp(self.min.get(), self.max.get().max(self.min.get())).ceil() as i32).max(m).min(total)
    }
}
impl Imp for SplitData {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let m: Vec<(i32, i32)> = w.kids().iter().map(|k| k.measure(o, -1)).collect();
        if o == Horizontal { m.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)) } else { m.iter().fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1))) }
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        // Çok geniş bir kayıtlı panel, dar pencerede kapatma alanını örtmesin.
        let sw = self.width(width).min((width - 64).max(0));
        let collapsed = width - sw < 460;
        if self.collapsed.replace(collapsed) != collapsed {
            if collapsed {
                self.wide_open.set(self.on.get());
            }
            let open = !collapsed && self.wide_open.get();
            self.shown.set(open as i32 as f32);
            // Panel açık kalsa bile dar görünümden çıkınca genişlik tutamacı geri gelir.
            self.on.set(open);
            w.notify("show-sidebar");
        }
        let p = (sw as f32 * self.shown.pos()).round() as i32;
        self.scrim.set_child_visible(collapsed && p > 0);
        if collapsed && p > 0 {
            self.scrim.allocate(0, 0, width, height);
        }
        if let Some(s) = self.side.borrow().as_ref() {
            s.set_child_visible(p > 0);
            s.allocate(p - sw, 0, sw, height);
        }
        if let Some(c) = self.content.borrow().as_ref() {
            let offset = if collapsed { 0 } else { p };
            c.allocate(offset, 0, width - offset, height);
        }
    }
    fn mapped(&self, w: &Widget, on: bool) {
        if !on && self.shown.finish() {
            w.queue_allocate();
        }
    }
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "show-sidebar").then(|| self.on.get())
    }
    fn set_bool(&self, w: &Widget, _n: &str, v: bool) {
        OverlaySplitView::from_widget(w.clone()).set_show_sidebar(v);
    }
}
impl OverlaySplitView {
    pub fn builder() -> Builder<OverlaySplitView> {
        let scrim = Widget::part_with("dimming", Box::new(Scrim));
        scrim.set_child_visible(false);
        let d = SplitData {
            scrim: scrim.clone(),
            collapsed: Cell::new(false),
            wide_open: Cell::new(true),
            side: RefCell::new(None),
            content: RefCell::new(None),
            min: Cell::new(180.0),
            max: Cell::new(280.0),
            frac: Cell::new(0.25),
            shown: Anim::default(),
            on: Cell::new(true),
        };
        d.shown.set(1.0);
        let w = Widget::create(&["OverlaySplitView", "Widget"], "overlay-split-view", Box::new(d), vec![]);
        w.set_overflow(Overflow::Hidden);
        w.add(&scrim);
        Builder(OverlaySplitView::from_widget(w))
    }
    pub fn shows_sidebar(&self) -> bool {
        self.d().on.get()
    }
    pub fn set_show_sidebar(&self, on: bool) {
        if self.d().on.replace(on) == on {
            return;
        }
        self.d().shown.go(self, on as i32 as f32, 250.0, |w| &w.data::<SplitData>().shown, |w| w.queue_allocate());
        self.notify("show-sidebar");
    }
    pub fn is_collapsed(&self) -> bool {
        self.d().collapsed.get()
    }
    pub fn set_min_sidebar_width(&self, v: f64) {
        self.d().min.set(v);
        self.queue_resize();
    }
    pub fn set_max_sidebar_width(&self, v: f64) {
        self.d().max.set(v);
        self.queue_resize();
    }
    pub fn max_sidebar_width(&self) -> f64 {
        self.d().max.get()
    }
    /// Kenar çubuğunun geçerli genişliği.
    pub fn sidebar_width(&self) -> i32 {
        self.d().width(self.width())
    }
    fn put(&self, c: &Widget, side: bool) {
        let p = Widget::part("widget");
        p.add_css_class(if side { "sidebar-pane" } else { "content-pane" });
        p.set_overflow(Overflow::Hidden);
        p.add(c);
        let slot = if side { &self.d().side } else { &self.d().content };
        *slot.borrow_mut() = Some(p.clone());
        // Çizim ve isabet sırası: içerik, karartma, kenar çubuğu.
        self.insert_kid(&p, (!side).then_some(0));
    }
}
impl Builder<OverlaySplitView> {
    pub fn sidebar(self, c: &impl Class) -> Self {
        self.0.put(c.as_ref(), true);
        self
    }
    pub fn content(self, c: &impl Class) -> Self {
        self.0.put(c.as_ref(), false);
        self
    }
    pub fn min_sidebar_width(self, v: f64) -> Self {
        self.0.d().min.set(v);
        self
    }
    pub fn max_sidebar_width(self, v: f64) -> Self {
        self.0.d().max.set(v);
        self
    }
    pub fn sidebar_width_fraction(self, v: f64) -> Self {
        self.0.d().frac.set(v);
        self
    }
    pub fn show_sidebar(self, on: bool) -> Self {
        self.0.d().on.set(on);
        self.0.d().shown.set(on as i32 as f32);
        self
    }
}

#[test]
fn sidebar_drawer_preserves_wide_layout() {
    for wide_open in [true, false] {
        let split = OverlaySplitView::builder()
            .sidebar(&Widget::part("widget"))
            .content(&Widget::part("widget"))
            .min_sidebar_width(220.0)
            .max_sidebar_width(220.0)
            .show_sidebar(wide_open)
            .build();
        let content = split.d().content.borrow().as_ref().unwrap().clone();
        split.allocate(0, 0, 1000, 720);
        let wide_width = if wide_open { 780 } else { 1000 };
        assert_eq!(content.width(), wide_width);
        split.allocate(0, 0, 360, 570);
        assert!(split.is_collapsed() && !split.shows_sidebar());
        split.set_show_sidebar(true);
        split.allocate(0, 0, 360, 570);
        assert!(split.d().scrim.child_visible());
        assert_eq!(content.width(), 360);
        split.allocate(0, 0, 1000, 720);
        assert!(!split.is_collapsed() && !split.d().scrim.child_visible());
        assert_eq!(split.shows_sidebar(), wide_open);
        assert_eq!(content.width(), wide_width);
    }
}

// ---------------------------------------------------------------- bildirim

struct ToastInner {
    title: String,
    button: Option<String>,
    secs: u32,
    clicked: Signal<dyn Fn(&Toast)>,
}
#[derive(Clone)]
pub struct Toast(Rc<ToastInner>);
pub struct ToastBuilder(ToastInner);
impl Toast {
    pub fn builder() -> ToastBuilder {
        ToastBuilder(ToastInner { title: String::new(), button: None, secs: 5, clicked: Signal::default() })
    }
    pub fn connect_button_clicked<F: Fn(&Toast) + 'static>(&self, f: F) {
        self.0.clicked.add(Rc::new(f));
    }
}
impl ToastBuilder {
    pub fn title(mut self, t: &str) -> Self {
        self.0.title = t.into();
        self
    }
    pub fn button_label(mut self, t: &str) -> Self {
        self.0.button = Some(t.into());
        self
    }
    pub fn timeout(mut self, s: u32) -> Self {
        self.0.secs = s;
        self
    }
    pub fn build(self) -> Toast {
        Toast(Rc::new(self.0))
    }
}
#[derive(Default)]
pub struct ToastOverlayData {
    child: RefCell<Option<Widget>>,
    queue: RefCell<VecDeque<Toast>>,
    cur: RefCell<Option<(Widget, Toast)>>,
    pos: Anim,
    timer: RefCell<Option<SourceId>>,
}
widget_class!(ToastOverlay, ToastOverlayData, Widget);
impl Imp for ToastOverlayData {
    fn measure(&self, _w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        self.child.borrow().as_ref().map_or((0, 0), |c| c.measure(o, f))
    }
    fn allocate(&self, _w: &Widget, width: i32, height: i32) {
        if let Some(c) = self.child.borrow().as_ref() {
            c.allocate(0, 0, width, height);
        }
        if let Some((t, _)) = self.cur.borrow().as_ref() {
            // Düğmeli bildirim en az 450 px yer ister (iki yanda 12 px pay dahil).
            let nat = t.measure(Horizontal, -1).1;
            let button = self.cur.borrow().as_ref().is_some_and(|c| c.1 .0.button.is_some());
            let w = if button { nat.max(450) } else { nat }.min(width);
            let h = t.measure(Vertical, w).1;
            let y = height - (h as f32 * self.pos.pos()).round() as i32;
            t.allocate((width - w) / 2, y, w, h);
        }
    }
    fn dispose(&self, _w: &Widget) {
        if let Some(t) = self.timer.borrow_mut().take() {
            t.remove();
        }
        self.queue.borrow_mut().clear();
        *self.cur.borrow_mut() = None;
    }
}
impl ToastOverlay {
    pub fn new() -> Self {
        let w = Widget::create(&["ToastOverlay", "Widget"], "toastoverlay", Box::new(ToastOverlayData::default()), vec![]);
        w.set_overflow(Overflow::Hidden);
        ToastOverlay::from_widget(w)
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        if let Some(o) = self.d().child.borrow_mut().take() {
            o.unparent();
        }
        if let Some(c) = c {
            self.insert_kid(c.as_ref(), Some(0));
            *self.d().child.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    pub fn add_toast(&self, t: Toast) {
        self.d().queue.borrow_mut().push_back(t);
        if self.d().cur.borrow().is_none() {
            self.next();
        }
    }
    /// Test: görünen bildirimin metni.
    pub fn current(&self) -> Option<String> {
        self.d().cur.borrow().as_ref().map(|c| c.1 .0.title.clone())
    }
    fn next(&self) {
        let d = self.d();
        let Some(t) = d.queue.borrow_mut().pop_front() else { return };
        let w = crate::Box::tagged("toast", Horizontal);
        let l = Label::builder().label(&t.0.title).ellipsize(Ellipsize::End).hexpand(true).build();
        l.add_css_class("toast-title");
        w.append(&l);
        if let Some(b) = &t.0.button {
            let b = Button::with_label(b);
            b.set_valign(Align::Center);
            let (me, t2) = (self.downgrade(), t.clone());
            b.connect_clicked(move |_| {
                for f in t2.0.clicked.list() {
                    f(&t2);
                }
                if let Some(o) = me.upgrade() {
                    o.hide();
                }
            });
            w.append(&b);
        }
        let x = Button::from_icon_name("window-close-symbolic");
        x.add_css_class("circular");
        x.add_css_class("flat");
        x.set_valign(Align::Center);
        let me = self.downgrade();
        x.connect_clicked(move |_| {
            if let Some(o) = me.upgrade() {
                o.hide();
            }
        });
        w.append(&x);
        let w: Widget = w.as_ref().clone();
        d.pos.set(0.0);
        self.add(&w);
        *d.cur.borrow_mut() = Some((w, t.clone()));
        self.slide(1.0);
        if t.0.secs > 0 {
            self.arm(t.0.secs * 1000);
        }
    }
    fn arm(&self, ms: u32) {
        let me = self.downgrade();
        let id = glib::timeout_add_local_once(Duration::from_millis(ms as u64), move || {
            let Some(o) = me.upgrade() else { return };
            o.d().timer.borrow_mut().take();
            // Üzerinde beklerken kapanmaz.
            let hover = o.d().cur.borrow().as_ref().is_some_and(|c| c.0.has_state(st::HOVER));
            if hover { o.arm(1000) } else { o.hide() }
        });
        *self.d().timer.borrow_mut() = Some(id);
    }
    fn slide(&self, to: f32) {
        self.d().pos.go(self, to, 250.0, |w| &w.data::<ToastOverlayData>().pos, |w| {
            w.queue_allocate();
            let d = w.data::<ToastOverlayData>();
            if d.pos.target() == 0.0 && !d.pos.running() {
                let w = w.clone();
                glib::idle_add_local_once(move || {
                    let c = w.data::<ToastOverlayData>().cur.borrow_mut().take();
                    if let Some((t, _)) = c {
                        t.unparent();
                        t.dispose_tree();
                    }
                    ToastOverlay::from_widget(w).next();
                });
            }
        });
    }
    fn hide(&self) {
        if let Some(t) = self.d().timer.borrow_mut().take() {
            t.remove();
        }
        self.slide(0.0);
    }
}

// ---------------------------------------------------------------- satırlar

pub struct ActionRowData {
    title: Label,
    subtitle: Label,
    titles: crate::Box,
    prefixes: crate::Box,
    suffixes: crate::Box,
    switch: Option<Switch>,
}
widget_class!(ActionRow, ActionRowData, ListBoxRow, Widget);
widget_class!(SwitchRow, ActionRowData, ActionRow, ListBoxRow, Widget);
connect_notify!(SwitchRow { connect_active_notify => "active"; });
fn row_frame() -> (crate::Box, crate::Box, crate::Box) {
    let head = crate::Box::new(Horizontal, 0);
    head.add_css_class("header");
    let (p, s) = (crate::Box::new(Horizontal, 0), crate::Box::new(Horizontal, 0));
    p.add_css_class("prefixes");
    s.add_css_class("suffixes");
    p.set_visible(false);
    s.set_visible(false);
    (head, p, s)
}
impl ActionRow {
    fn make(chain: &'static [&'static str], switch: Option<Switch>) -> ListBoxRow {
        let (head, prefixes, suffixes) = row_frame();
        let l = |c: &str| {
            let l = Label::builder().xalign(0.0).wrap(true).wrap_mode(Wrap::WordChar).visible(false).build();
            l.add_css_class(c);
            l
        };
        let (title, subtitle) = (l("title"), l("subtitle"));
        let titles = crate::Box::new(Vertical, 0);
        titles.add_css_class("title");
        titles.set_valign(Align::Center);
        titles.set_hexpand(true);
        titles.append(&title);
        titles.append(&subtitle);
        head.append(&prefixes);
        head.append(&titles);
        head.append(&suffixes);
        if let Some(s) = &switch {
            s.set_valign(Align::Center);
            suffixes.append(s);
            suffixes.set_visible(true);
        }
        let d = ActionRowData { title, subtitle, titles, prefixes, suffixes, switch };
        let r = ListBoxRow::with_chain(chain, vec![Box::new(d)]);
        r.set_activatable(false);
        r.set_selectable(false);
        r.set_child(Some(&head));
        r
    }
    pub fn builder() -> Builder<ActionRow> {
        Builder(ActionRow::from_widget(Self::make(&["ActionRow", "ListBoxRow", "Widget"], None).as_ref().clone()))
    }
    fn a(&self) -> &ActionRowData {
        self.data::<ActionRowData>()
    }
    pub fn set_title(&self, t: &str) {
        self.a().title.set_label(t);
        self.a().title.set_visible(!t.is_empty());
    }
    pub fn set_subtitle(&self, t: &str) {
        self.a().subtitle.set_label(t);
        self.a().subtitle.set_visible(!t.is_empty());
        let _ = &self.a().titles;
    }
    pub fn add_suffix(&self, c: &impl Class) {
        self.a().suffixes.append(c);
        self.a().suffixes.set_visible(true);
    }
    pub fn add_prefix(&self, c: &impl Class) {
        self.a().prefixes.prepend(c);
        self.a().prefixes.set_visible(true);
    }
}
macro_rules! row_builder {
    ($($t:ident),*) => { $(
        impl Builder<$t> {
            pub fn title(self, t: impl AsRef<str>) -> Self {
                self.0.set_title(t.as_ref());
                self
            }
            pub fn subtitle(self, t: impl AsRef<str>) -> Self {
                self.0.set_subtitle(t.as_ref());
                self
            }
            pub fn subtitle_selectable(self, on: bool) -> Self {
                self.0.a().subtitle.set_selectable(on);
                self
            }
            pub fn activatable(self, on: bool) -> Self {
                self.0.set_activatable(on);
                self
            }
        }
    )* };
}
row_builder!(ActionRow, SwitchRow);
impl SwitchRow {
    pub fn builder() -> Builder<SwitchRow> {
        let s = Switch::new();
        s.set_can_focus(false);
        let r = ActionRow::make(&["SwitchRow", "ActionRow", "ListBoxRow", "Widget"], Some(s.clone()));
        r.set_activatable(true);
        let r = SwitchRow::from_widget(r.as_ref().clone());
        let w = s.downgrade();
        r.on_notify(
            "activated",
            Rc::new(move || {
                if let Some(s) = w.upgrade() {
                    s.set_active(!s.is_active());
                }
            }),
        );
        let w = r.downgrade();
        s.on_notify(
            "active",
            Rc::new(move || {
                if let Some(r) = w.upgrade() {
                    r.notify("active");
                }
            }),
        );
        Builder(r)
    }
    fn s(&self) -> &Switch {
        self.a().switch.as_ref().expect("anahtar")
    }
    pub fn is_active(&self) -> bool {
        self.s().is_active()
    }
    pub fn set_active(&self, on: bool) {
        self.s().set_active(on);
    }
}

/// Başlığı boşken yer tutucu, doluyken küçük etiket olan metin satırı.
pub struct EntryRowData {
    edit: Widget,
    big: Label,
    small: Label,
    icon: Image,
    area: RefCell<Option<Widget>>,
    float: Anim,
    changed: Signal<dyn Fn(&EntryRow)>,
}
widget_class!(EntryRow, EntryRowData, ListBoxRow, Widget);
struct EntryArea;
fn entry_of(w: &Widget) -> Option<EntryRow> {
    w.ancestor_of::<EntryRow>()
}
impl Imp for EntryArea {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let Some(r) = entry_of(w) else { return (0, 0) };
        let d = r.data::<EntryRowData>();
        let (a, b, c) = (d.edit.measure(o, -1), d.small.measure(o, -1), d.big.measure(o, -1));
        if o == Horizontal { (a.0.max(c.0.min(80)), a.1.max(b.1).max(c.1)) } else { (a.0 + b.0 + 3, a.1 + b.1 + 3) }
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let Some(r) = entry_of(w) else { return };
        let d = r.data::<EntryRowData>();
        let p = d.float.pos();
        let (hs, he, hb) = (d.small.measure(Vertical, width).1, d.edit.measure(Vertical, width).1, d.big.measure(Vertical, width).1);
        let top = (height - hs - he - 3) / 2;
        d.small.set_opacity(p as f64);
        d.big.set_opacity(1.0 - p as f64);
        // Yazı, etiket yukarı çıkarken ortadan yerine iner.
        let mid = (height - he) / 2;
        let ty = top + hs + 3;
        d.edit.allocate(0, mid + ((ty - mid) as f32 * p) as i32, width, he);
        let ms = (height - hs) / 2;
        d.small.allocate(0, ms + ((top - ms) as f32 * p) as i32, width, hs);
        d.big.allocate(0, (height - hb) / 2, width, hb);
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if let (Some(r), 1) = (entry_of(w), e.button) {
            r.grab_focus();
        }
        true
    }
}
impl EntryRow {
    pub fn builder() -> Builder<EntryRow> {
        let (head, prefixes, suffixes) = row_frame();
        head.append(&prefixes);
        let lab = |c: &str| {
            let l = Label::builder().xalign(0.0).ellipsize(Ellipsize::End).can_target(false).build();
            l.add_css_class(c);
            l
        };
        let d = EntryRowData {
            edit: Edit::node(),
            big: lab("placeholder"),
            small: lab("floating"),
            icon: Image::from_icon_name("document-edit-symbolic"),
            area: RefCell::new(None),
            float: Anim::default(),
            changed: Signal::default(),
        };
        let (edit, big, small, icon) = (d.edit.clone(), d.big.clone(), d.small.clone(), d.icon.clone());
        icon.add_css_class("edit-icon");
        let r = ListBoxRow::with_chain(&["EntryRow", "ListBoxRow", "Widget"], vec![Box::new(d)]);
        r.add_css_class("entry");
        r.set_focusable(false);
        r.set_selectable(false);
        let area = Widget::part_with("box", Box::new(EntryArea));
        area.set_hexpand(true);
        area.set_cursor_from_name(Some("text"));
        for k in [big.as_ref() as &Widget, small.as_ref(), &edit] {
            area.add(k);
        }
        head.append(&area);
        suffixes.append(&icon);
        suffixes.set_visible(true);
        head.append(&suffixes);
        r.set_child(Some(&head));
        let e = EntryRow::from_widget(r.as_ref().clone());
        *e.data::<EntryRowData>().area.borrow_mut() = Some(area);
        let w = e.downgrade();
        edit.data::<Edit>().changed.add(Rc::new(move || {
            if let Some(e) = w.upgrade() {
                e.sync();
                for f in e.data::<EntryRowData>().changed.list() {
                    f(&e);
                }
            }
        }));
        let f = crate::EventControllerFocus::new();
        let (a, b) = (e.downgrade(), e.downgrade());
        f.connect_enter(move |_| {
            if let Some(e) = a.upgrade() {
                e.add_css_class("focused");
                e.sync();
            }
        });
        f.connect_leave(move |_| {
            if let Some(e) = b.upgrade() {
                e.remove_css_class("focused");
                e.sync();
            }
        });
        edit.add_controller(f);
        Builder(e)
    }
    fn e(&self) -> &EntryRowData {
        self.data::<EntryRowData>()
    }
    fn sync(&self) {
        let on = self.has_css_class("focused") || !self.text().is_empty();
        self.e().icon.set_visible(!self.has_css_class("focused"));
        self.e().float.go(self, on as i32 as f32, 150.0, |w| &w.data::<EntryRowData>().float, |w| {
            if let Some(a) = w.data::<EntryRowData>().area.borrow().as_ref() {
                a.queue_allocate();
            }
        });
    }
    pub fn text(&self) -> String {
        self.e().edit.data::<Edit>().text()
    }
    pub fn set_text(&self, t: &str) {
        self.e().edit.data::<Edit>().set_text(&self.e().edit, t);
        self.sync();
    }
    /// Odaklanınca GTK'daki gibi bütün metin seçilir.
    pub fn grab_focus(&self) -> bool {
        crate::entry::focus_edit(&self.e().edit);
        true
    }
    pub fn connect_changed<F: Fn(&EntryRow) + 'static>(&self, f: F) {
        self.e().changed.add(Rc::new(f));
    }
    pub fn connect_entry_activated<F: Fn(&EntryRow) + 'static>(&self, f: F) {
        let w = self.downgrade();
        self.e().edit.data::<Edit>().activate.add(Rc::new(move || {
            if let Some(e) = w.upgrade() {
                f(&e);
            }
        }));
    }
}
impl Builder<EntryRow> {
    pub fn title(self, t: &str) -> Self {
        self.0.e().big.set_label(t);
        self.0.e().small.set_label(t);
        self
    }
    pub fn text(self, t: &str) -> Self {
        self.0.set_text(t);
        self
    }
}

// ---------------------------------------------------------------- tercih sayfası

pub struct GroupData(ListBox, crate::Box);
widget_class!(PreferencesGroup, GroupData, Widget);
struct Plain;
impl Imp for Plain {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        bin_measure(w, o, f)
    }
}
impl PreferencesGroup {
    pub fn builder() -> Builder<PreferencesGroup> {
        let bx = crate::Box::new(Vertical, 0);
        let head = crate::Box::new(Horizontal, 0);
        head.add_css_class("header");
        head.set_visible(false);
        let l = ListBox::builder().selection_mode(SelectionMode::None).build();
        l.add_css_class("boxed-list");
        l.set_visible(false);
        bx.append(&head);
        bx.append(&l);
        let w = Widget::create(&["PreferencesGroup", "Widget"], "preferencesgroup", Box::new(Plain), vec![Box::new(GroupData(l, head))]);
        w.add(&bx);
        Builder(PreferencesGroup::from_widget(w))
    }
    pub fn add(&self, r: &impl Class) {
        self.data::<GroupData>().0.append(r);
        self.data::<GroupData>().0.set_visible(true);
    }
}
impl Builder<PreferencesGroup> {
    pub fn title(self, t: &str) -> Self {
        let l = Label::builder().label(t).xalign(0.0).hexpand(true).build();
        l.add_css_class("heading");
        let h = &self.0.data::<GroupData>().1;
        h.append(&l);
        h.set_visible(!t.is_empty());
        self
    }
}
pub struct PageData(crate::Box);
widget_class!(PreferencesPage, PageData, Widget);
impl PreferencesPage {
    pub fn new() -> Self {
        let bx = crate::Box::new(Vertical, 0);
        let c = Clamp::builder().child(&bx).build();
        let s = ScrolledWindow::builder().child(&c).hscrollbar_policy(PolicyType::Never).build();
        let w = Widget::create(&["PreferencesPage", "Widget"], "preferencespage", Box::new(Plain), vec![Box::new(PageData(bx))]);
        w.add(&s);
        PreferencesPage::from_widget(w)
    }
    pub fn add(&self, g: &PreferencesGroup) {
        // Boş gruplar görünmez.
        if g.data::<GroupData>().0.first_child().is_some() {
            self.data::<PageData>().0.append(g);
        }
    }
}

// ---------------------------------------------------------------- durum sayfası, ViewStack

pub struct StatusData {
    icon: Image,
    title: Label,
    desc: Label,
    bx: crate::Box,
}
widget_class!(StatusPage, StatusData, Widget);
impl StatusPage {
    pub fn builder() -> Builder<StatusPage> {
        let text = |c: &[&str]| {
            let l = Label::builder().wrap(true).wrap_mode(Wrap::WordChar).justify(crate::Justification::Center).visible(false).build();
            c.iter().for_each(|c| l.add_css_class(c));
            l
        };
        let d = StatusData { icon: Image::new(), title: text(&["title"]), desc: text(&["body", "description"]), bx: crate::Box::new(Vertical, 0) };
        d.icon.add_css_class("icon");
        d.icon.set_visible(false);
        let inner = crate::Box::new(Vertical, 0);
        inner.add_css_class("inner");
        inner.append(&d.icon);
        inner.append(&d.title);
        inner.append(&d.desc);
        d.bx.append(&Clamp::builder().child(&inner).build());
        d.bx.set_valign(Align::Center);
        d.bx.set_vexpand(true);
        let s = ScrolledWindow::builder().child(&d.bx).hscrollbar_policy(PolicyType::Never).propagate_natural_height(true).build();
        let w = Widget::create(&["StatusPage", "Widget"], "statuspage", Box::new(Plain), vec![Box::new(d)]);
        w.add(&s);
        Builder(StatusPage::from_widget(w))
    }
    fn s(&self) -> &StatusData {
        self.data::<StatusData>()
    }
    pub fn set_title(&self, t: &str) {
        self.s().title.set_label(t);
        self.s().title.set_visible(!t.is_empty());
    }
    pub fn set_description(&self, t: Option<&str>) {
        self.s().desc.set_markup(t.unwrap_or(""));
        self.s().desc.set_visible(t.is_some_and(|t| !t.is_empty()));
    }
    pub fn set_icon_name(&self, n: Option<&str>) {
        self.s().icon.set_icon_name(n);
        self.s().icon.set_visible(n.is_some());
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        let b = &self.s().bx;
        for k in b.kids().into_iter().skip(1) {
            k.unparent();
        }
        if let Some(c) = c {
            b.append(c);
        }
    }
}
impl Builder<StatusPage> {
    pub fn icon_name(self, n: &str) -> Self {
        self.0.set_icon_name(Some(n));
        self
    }
    pub fn title(self, t: &str) -> Self {
        self.0.set_title(t);
        self
    }
    pub fn description(self, t: &str) -> Self {
        self.0.set_description(Some(t));
        self
    }
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
}

/// Geçişsiz yığın.
#[derive(Clone)]
pub struct ViewStack(Stack);
impl ViewStack {
    pub fn new() -> Self {
        let s = Stack::new();
        s.set_transition_type(crate::StackTransitionType::None);
        ViewStack(s)
    }
    pub fn add_titled_with_icon(&self, c: &impl Class, name: Option<&str>, _title: &str, _icon: &str) {
        self.0.add_named(c, name);
    }
}
impl std::ops::Deref for ViewStack {
    type Target = Stack;
    fn deref(&self) -> &Stack {
        &self.0
    }
}
impl AsRef<Widget> for ViewStack {
    fn as_ref(&self) -> &Widget {
        self.0.as_ref()
    }
}
// SAFETY: `Stack` ile aynı düğüm.
unsafe impl Class for ViewStack {
    const NAME: &'static str = "Stack";
    fn from_widget(w: Widget) -> Self {
        ViewStack(Stack::from_widget(w))
    }
}
