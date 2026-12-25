//! Etiket: kısaltma, satır kaydırma, basit biçim ve (istenirse) seçilebilir metin.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::builder::Builder;
use crate::gfx::Rect;
use crate::gio::{Menu, SimpleAction, SimpleActionGroup};
use crate::paint::Painter;
use crate::text::{self, Ellipsize, Font, Layout, Span, Wrap};
use crate::widget::{Class, Imp, KeyEvent, Orientation, Press, Widget};
use crate::widget_class;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Justification {
    #[default]
    Left,
    Center,
    Right,
}

pub struct LabelData {
    text: RefCell<String>,
    spans: RefCell<Vec<Span>>,
    xalign: Cell<f32>,
    yalign: Cell<f32>,
    wrap: Cell<bool>,
    mode: Cell<Wrap>,
    ell: Cell<Ellipsize>,
    chars: Cell<i32>,
    max_chars: Cell<i32>,
    lines: Cell<i32>,
    justify: Cell<Justification>,
    selectable: Cell<bool>,
    /// (seçim başlangıcı, imleç) bayt konumları.
    sel: Cell<(usize, usize)>,
    cache: RefCell<Vec<(i32, Font, Rc<Layout>)>>,
}
widget_class!(Label, LabelData, Widget);

impl LabelData {
    fn lay(&self, w: &Widget, width: i32) -> Rc<Layout> {
        let f = w.style().font;
        let one = !self.wrap.get() && self.ell.get() == Ellipsize::None;
        // Sarmayan ve kısalmayan metin her genişlikte aynıdır.
        let width = if one { -1 } else { width };
        let mut c = self.cache.borrow_mut();
        if let Some(l) = c.iter().find(|l| l.0 == width && l.1 == f) {
            return l.2.clone();
        }
        let wrap = if self.wrap.get() { self.mode.get() } else { Wrap::None };
        let lines = match self.lines.get() {
            _ if !self.wrap.get() => None,
            n if n > 0 && self.ell.get() != Ellipsize::None => Some(n as usize),
            _ => None,
        };
        let l = Rc::new(text::layout(&self.text.borrow(), &f, &self.spans.borrow(), (width >= 0).then_some(width as f32), wrap, self.ell.get(), lines));
        if c.len() >= 3 {
            c.remove(0);
        }
        c.push((width, f, l.clone()));
        l
    }
    /// Bloğun içerik kutusundaki yeri.
    fn at(&self, w: &Widget, l: &Layout) -> (f32, f32) {
        let x = (w.width() as f32 - l.width.ceil()).max(0.0) * self.xalign.get();
        let y = (w.height() as f32 - l.height).max(0.0) * self.yalign.get();
        (x.floor(), y.floor())
    }
    fn just(&self) -> f32 {
        match self.justify.get() {
            Justification::Left => 0.0,
            Justification::Center => 0.5,
            Justification::Right => 1.0,
        }
    }
    fn index(&self, w: &Widget, x: f64, y: f64) -> usize {
        let l = self.lay(w, w.width());
        let (ox, oy) = self.at(w, &l);
        let (x, y) = (x as f32 - ox, y as f32 - oy);
        let i = l.lines.iter().rposition(|n| y >= n.y).unwrap_or(0);
        let Some(n) = l.lines.get(i) else { return 0 };
        l.index_at(i, x - (l.width - n.width) * self.just())
    }
    fn select(&self, w: &Widget, a: usize, b: usize) {
        self.sel.set((a, b));
        if a != b {
            crate::x11::set_primary(&self.text.borrow()[a.min(b)..a.max(b)]);
        }
        w.queue_draw();
    }
}
/// İmlecin bulunduğu sözcüğün sınırları.
pub(crate) fn word_at(t: &str, at: usize) -> (usize, usize) {
    let is = |c: char| c.is_alphanumeric() || c == '_';
    let kind = t[at..].chars().next().or_else(|| t[..at].chars().next_back()).is_some_and(is);
    let a = t[..at].char_indices().rev().take_while(|(_, c)| is(*c) == kind).last().map_or(at, |(i, _)| i);
    let b = t[at..].char_indices().find(|(_, c)| is(*c) != kind).map_or(t.len(), |(i, _)| at + i);
    (a, b)
}

impl Imp for LabelData {
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        if o == Orientation::Vertical {
            let h = self.lay(w, for_size).height.ceil() as i32;
            return (h, h);
        }
        let f = w.style().font;
        let need = self.chars.get() > 0 || self.max_chars.get() > 0;
        let cw = if need { text::char_width(&f) } else { 0.0 };
        let floor = (self.chars.get().max(0) as f32 * cw).ceil() as i32;
        let full = self.lay(w, -1).width.ceil() as i32;
        let cap = if self.max_chars.get() > 0 { (self.max_chars.get() as f32 * cw).ceil() as i32 } else { i32::MAX };
        if !self.wrap.get() && self.ell.get() == Ellipsize::None {
            let n = full.max(floor);
            return (n, n);
        }
        let mut nat = full.min(cap).max(floor);
        let min = if self.ell.get() != Ellipsize::None {
            let dots = text::layout("…", &f, &[], None, Wrap::None, Ellipsize::None, None).width.ceil() as i32;
            dots.min(full).max(floor)
        } else {
            let t = self.text.borrow();
            let word = match self.mode.get() {
                Wrap::Char => text::char_width(&f),
                _ => t
                    .split_whitespace()
                    .map(|p| text::layout(p, &f, &[], None, Wrap::None, Ellipsize::None, None).width)
                    .fold(0.0, f32::max)
                    .min(if self.mode.get() == Wrap::WordChar { 14.0 * text::char_width(&f) } else { f32::MAX }),
            };
            (word.ceil() as i32).min(full).max(floor)
        };
        if self.wrap.get() && cap < full {
            // Sarınca gerçekte kapladığı genişlik.
            nat = (self.lay(w, nat).width.ceil() as i32).max(floor);
        }
        (min, nat.max(min))
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let l = self.lay(w, w.width());
        let (x, y) = self.at(w, &l);
        let s = w.shown_style();
        let j = self.just();
        let (a, b) = self.sel.get();
        if a != b {
            let (a, b) = (a.min(b), a.max(b));
            let c = crate::widget::theme_color("accent_bg_color").unwrap_or(s.color).with_alpha(0.3);
            for (i, n) in l.lines.iter().enumerate() {
                if a < n.end.max(n.start + 1) && b > n.start {
                    let lx = x + (l.width - n.width) * j;
                    let (x0, x1) = (l.x_at(i, a.max(n.start)), if b >= n.end { n.width } else { l.x_at(i, b) });
                    p.append_color(&c, &Rect::new(lx + x0, y + n.y, (x1 - x0).max(2.0), l.line_height));
                }
            }
        }
        l.draw(p, x, y, l.width, j, &s.color);
        if s.underline {
            for n in &l.lines {
                p.append_color(&s.color, &Rect::new(x + (l.width - n.width) * j, (y + n.y + l.ascent + 2.0).round(), n.width, 1.0));
            }
        }
    }
    fn style_changed(&self, _w: &Widget) {
        self.cache.borrow_mut().clear();
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if !self.selectable.get() || !w.is_sensitive() {
            return false;
        }
        w.grab_focus();
        let at = self.index(w, e.x, e.y);
        if e.button == 3 {
            self.menu(w, e.x, e.y);
            return true;
        }
        if e.button != 1 {
            return false;
        }
        let n = self.text.borrow().len();
        let (a, b) = match e.n {
            1 if e.state & 1 != 0 => (self.sel.get().0, at),
            1 => (at, at),
            2 => word_at(&self.text.borrow(), at),
            _ => (0, n),
        };
        self.select(w, a, b);
        true
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {
        if self.selectable.get() {
            let at = self.index(w, x, y);
            if self.sel.get().1 != at {
                self.select(w, self.sel.get().0, at);
            }
        }
    }
    fn focus_changed(&self, w: &Widget, on: bool) {
        if !on && self.selectable.get() && w.surface().is_some_and(|s| s.active.get()) {
            self.sel.set((0, 0));
            w.queue_draw();
        }
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if !self.selectable.get() || e.state & 4 == 0 {
            return false;
        }
        match e.sym {
            0x61 | 0x41 => {
                let n = self.text.borrow().len();
                self.select(w, 0, n);
                true
            }
            0x63 | 0x43 | 0xff63 => {
                self.copy();
                true
            }
            _ => false,
        }
    }
}
impl LabelData {
    fn copy(&self) {
        let (a, b) = self.sel.get();
        if a != b {
            crate::x11::set_clipboard(&self.text.borrow()[a.min(b)..a.max(b)]);
        }
    }
    fn menu(&self, w: &Widget, x: f64, y: f64) {
        let g = SimpleActionGroup::new();
        for (n, f) in [("copy", LabelData::copy as fn(&LabelData)), ("all", |d: &LabelData| d.sel.set((0, d.text.borrow().len())))] {
            let a = SimpleAction::new(n, None);
            let ww = w.weak();
            a.connect_activate(move |_, _| {
                if let Some(w) = ww.upgrade() {
                    f(w.data::<LabelData>());
                    w.queue_draw();
                }
            });
            a.set_enabled(n != "copy" || self.sel.get().0 != self.sel.get().1);
            g.add_action(&a);
        }
        w.insert_action_group("label", Some(&g));
        let m = Menu::new();
        m.append(Some("Kopyala"), Some("label.copy"));
        m.append(Some("Tümünü Seç"), Some("label.all"));
        crate::popover::context_menu(&m, w, x, y);
    }
}

impl Label {
    pub fn new(t: Option<&str>) -> Self {
        let d = LabelData {
            text: RefCell::new(t.unwrap_or("").to_string()),
            spans: RefCell::new(Vec::new()),
            xalign: Cell::new(0.5),
            yalign: Cell::new(0.5),
            wrap: Cell::new(false),
            mode: Cell::new(Wrap::Word),
            ell: Cell::new(Ellipsize::None),
            chars: Cell::new(-1),
            max_chars: Cell::new(-1),
            lines: Cell::new(-1),
            justify: Cell::new(Justification::Left),
            selectable: Cell::new(false),
            sel: Cell::new((0, 0)),
            cache: RefCell::new(Vec::new()),
        };
        Label::from_widget(Widget::create(&["Label", "Widget"], "label", Box::new(d), vec![]))
    }
    pub fn builder() -> Builder<Label> {
        Builder(Label::new(None))
    }
    fn changed(&self) {
        self.d().cache.borrow_mut().clear();
        self.queue_resize();
    }
    pub fn set_label(&self, t: &str) {
        let d = self.d();
        if *d.text.borrow() == t && d.spans.borrow().is_empty() {
            return;
        }
        *d.text.borrow_mut() = t.to_string();
        d.spans.borrow_mut().clear();
        d.sel.set((0, 0));
        // Yazıyı değiştiren sık güncellemelerde (sayaçlar) boyut aynıysa yalnız yeniden çizilir.
        self.changed();
        self.queue_draw();
    }
    pub fn set_text(&self, t: &str) {
        self.set_label(t);
    }
    /// Pango işaretlemesi (kalın ve varlıklar).
    pub fn set_markup(&self, t: &str) {
        let (t, s) = text::parse_markup(t);
        self.set_label(&t);
        *self.d().spans.borrow_mut() = s;
        self.changed();
    }
    pub fn label(&self) -> String {
        self.d().text.borrow().clone()
    }
    pub fn text(&self) -> String {
        self.label()
    }
    pub fn set_xalign(&self, v: f32) {
        self.d().xalign.set(v);
        self.queue_draw();
    }
    pub fn set_wrap(&self, v: bool) {
        self.d().wrap.set(v);
        self.changed();
    }
    pub fn set_wrap_mode(&self, v: Wrap) {
        self.d().mode.set(v);
        self.changed();
    }
    pub fn set_ellipsize(&self, v: Ellipsize) {
        self.d().ell.set(v);
        self.changed();
    }
    pub fn set_width_chars(&self, v: i32) {
        if self.d().chars.replace(v) != v {
            self.changed();
        }
    }
    pub fn set_max_width_chars(&self, v: i32) {
        self.d().max_chars.set(v);
        self.changed();
    }
    pub fn set_lines(&self, v: i32) {
        self.d().lines.set(v);
        self.changed();
    }
    pub fn set_justify(&self, v: Justification) {
        self.d().justify.set(v);
        self.queue_draw();
    }
    pub fn set_selectable(&self, v: bool) {
        self.d().selectable.set(v);
        self.set_focusable(v);
        self.set_cursor_from_name(v.then_some("text"));
    }
}
impl Builder<Label> {
    pub fn label(self, t: impl Into<String>) -> Self {
        self.0.set_label(&t.into());
        self
    }
    pub fn xalign(self, v: f32) -> Self {
        self.0.set_xalign(v);
        self
    }
    pub fn yalign(self, v: f32) -> Self {
        self.0.d().yalign.set(v);
        self
    }
    pub fn wrap(self, v: bool) -> Self {
        self.0.set_wrap(v);
        self
    }
    pub fn wrap_mode(self, v: Wrap) -> Self {
        self.0.set_wrap_mode(v);
        self
    }
    pub fn ellipsize(self, v: Ellipsize) -> Self {
        self.0.set_ellipsize(v);
        self
    }
    pub fn width_chars(self, v: i32) -> Self {
        self.0.set_width_chars(v);
        self
    }
    pub fn max_width_chars(self, v: i32) -> Self {
        self.0.set_max_width_chars(v);
        self
    }
    pub fn lines(self, v: i32) -> Self {
        self.0.set_lines(v);
        self
    }
    pub fn justify(self, v: Justification) -> Self {
        self.0.set_justify(v);
        self
    }
    pub fn selectable(self, v: bool) -> Self {
        self.0.set_selectable(v);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::word_at;

    #[test]
    fn sozcuk() {
        assert_eq!(word_at("bir iki_üç, dört", 5), (4, 12));
        assert_eq!(word_at("bir", 3), (0, 3));
        assert_eq!(word_at("", 0), (0, 0));
    }
}
