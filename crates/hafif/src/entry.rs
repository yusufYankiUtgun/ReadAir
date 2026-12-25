//! Metin girişi: düzenleme çekirdeği (`Edit`), Entry, SearchEntry, PasswordEntry, SearchBar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::builder::Builder;
use crate::gfx::Rect;
use crate::gio::{Menu, SimpleAction, SimpleActionGroup};
use crate::glib::{self, ControlFlow, Signal, SourceId};
use crate::label::word_at;
use crate::layout::center_box;
use crate::paint::Painter;
use crate::text::{self, Ellipsize, Layout, Wrap};
use crate::widget::{Class, Imp, KeyEvent, Orientation, Press, WeakRef, Widget};
use crate::{connect_notify, connect_signal, widget_class, Button, Image, Label, Revealer};

type TextFn = dyn Fn();
/// Tek satırlık düzenlenebilir metin. Kendi düğümü ("text") vardır; Entry ve EntryRow bunu barındırır.
pub struct Edit {
    text: RefCell<String>,
    /// (çapa, imleç) bayt konumları.
    sel: Cell<(usize, usize)>,
    /// Yatay kaydırma (px).
    off: Cell<f32>,
    pub hidden: Cell<bool>,
    pub xalign: Cell<f32>,
    pub chars: Cell<i32>,
    pub max_chars: Cell<i32>,
    pub digits: Cell<bool>,
    pub placeholder: RefCell<String>,
    pub changed: Signal<TextFn>,
    pub activate: Signal<TextFn>,
    undo: RefCell<Vec<(String, usize)>>,
    redo: RefCell<Vec<(String, usize)>>,
    /// Ardışık yazma tek geri alma adımıdır.
    typing: Cell<bool>,
    blink: Cell<bool>,
    timer: RefCell<Option<SourceId>>,
    lay: RefCell<Option<Rc<Layout>>>,
    word: Cell<Option<(usize, usize)>>,
    group: Cell<bool>,
}
const DOT: char = '●';

impl Edit {
    pub fn node() -> Widget {
        let e = Edit {
            text: RefCell::default(),
            sel: Cell::new((0, 0)),
            off: Cell::new(0.0),
            hidden: Cell::new(false),
            xalign: Cell::new(0.0),
            chars: Cell::new(-1),
            max_chars: Cell::new(-1),
            digits: Cell::new(false),
            placeholder: RefCell::default(),
            changed: Signal::default(),
            activate: Signal::default(),
            undo: RefCell::default(),
            redo: RefCell::default(),
            typing: Cell::new(false),
            blink: Cell::new(true),
            timer: RefCell::new(None),
            lay: RefCell::new(None),
            word: Cell::new(None),
            group: Cell::new(false),
        };
        let w = Widget::part_with("text", Box::new(e));
        w.set_focusable(true);
        w.set_cursor_from_name(Some("text"));
        w
    }
    pub fn text(&self) -> String {
        self.text.borrow().clone()
    }
    fn range(&self) -> (usize, usize) {
        let (a, b) = self.sel.get();
        (a.min(b), a.max(b))
    }
    pub fn set_text(&self, w: &Widget, t: &str) {
        if *self.text.borrow() == t {
            return;
        }
        *self.text.borrow_mut() = t.replace(['\n', '\r'], " ");
        let n = self.text.borrow().len();
        self.undo.borrow_mut().clear();
        self.redo.borrow_mut().clear();
        self.sel.set((n, n));
        self.after(w);
    }
    fn after(&self, w: &Widget) {
        *self.lay.borrow_mut() = None;
        self.reveal(w);
        w.queue_draw();
        for f in self.changed.list() {
            f();
        }
    }
    /// Karakter sayısıyla seçim; `-1`: sona kadar.
    pub fn select_region(&self, w: &Widget, a: i32, b: i32) {
        let t = self.text.borrow();
        let at = |n: i32| if n < 0 { t.len() } else { t.char_indices().nth(n as usize).map_or(t.len(), |c| c.0) };
        let s = (at(a), at(b));
        drop(t);
        self.sel.set(s);
        self.reveal(w);
        w.queue_draw();
    }
    fn shown(&self) -> String {
        if self.hidden.get() { self.text.borrow().chars().map(|_| DOT).collect() } else { self.text.borrow().clone() }
    }
    /// Metin konumu ↔ görünen konum (gizli metinde farklı).
    fn to_shown(&self, at: usize) -> usize {
        if self.hidden.get() { self.text.borrow()[..at].chars().count() * DOT.len_utf8() } else { at }
    }
    fn from_shown(&self, at: usize) -> usize {
        if !self.hidden.get() {
            return at;
        }
        let t = self.text.borrow();
        t.char_indices().nth(at / DOT.len_utf8()).map_or(t.len(), |c| c.0)
    }
    fn layout(&self, w: &Widget) -> Rc<Layout> {
        if let Some(l) = self.lay.borrow().as_ref() {
            return l.clone();
        }
        let l = Rc::new(text::layout(&self.shown(), &w.style().font, &[], None, Wrap::None, Ellipsize::None, None));
        *self.lay.borrow_mut() = Some(l.clone());
        l
    }
    /// Metnin sol kenarı (içerik koordinatı).
    fn left(&self, w: &Widget, l: &Layout) -> f32 {
        let free = w.width() as f32 - l.width;
        if free > 0.0 { (free * self.xalign.get()).floor() } else { -self.off.get() }
    }
    fn reveal(&self, w: &Widget) {
        let l = self.layout(w);
        let (cw, width) = (w.width() as f32, l.width + 1.0);
        if width <= cw {
            self.off.set(0.0);
            return;
        }
        let x = l.x_at(0, self.to_shown(self.sel.get().1));
        let mut o = self.off.get().min(width - cw).max(0.0);
        if x < o {
            o = x;
        } else if x > o + cw - 1.0 {
            o = x - cw + 1.0;
        }
        self.off.set(o);
    }
    fn index(&self, w: &Widget, x: f64) -> usize {
        let l = self.layout(w);
        self.from_shown(l.index_at(0, x as f32 - self.left(w, &l)))
    }
    fn save(&self, typing: bool) {
        if !(typing && self.typing.get()) {
            self.undo.borrow_mut().push((self.text(), self.sel.get().1));
            self.redo.borrow_mut().clear();
        }
        self.typing.set(typing);
    }
    fn replace(&self, w: &Widget, a: usize, b: usize, s: &str, typing: bool) {
        let s: String = s.chars().filter(|c| !c.is_control()).filter(|c| !self.digits.get() || c.is_ascii_digit()).collect();
        if a == b && s.is_empty() {
            return;
        }
        self.save(typing);
        self.text.borrow_mut().replace_range(a..b, &s);
        self.sel.set((a + s.len(), a + s.len()));
        self.after(w);
    }
    fn delete_sel(&self, w: &Widget) -> bool {
        let (a, b) = self.range();
        if a != b {
            self.replace(w, a, b, "", false);
        }
        a != b
    }
    fn step(&self, at: usize, d: i32, word: bool) -> usize {
        let t = self.text.borrow();
        if word {
            if d < 0 {
                let s = t[..at].trim_end();
                return if s.is_empty() { 0 } else { word_at(&t, s.len() - s.chars().next_back().unwrap().len_utf8()).0 };
            }
            let skip = t[at..].len() - t[at..].trim_start().len();
            return word_at(&t, at + skip).1;
        }
        if d < 0 {
            t[..at].char_indices().next_back().map_or(0, |c| c.0)
        } else {
            t[at..].chars().next().map_or(at, |c| at + c.len_utf8())
        }
    }
    fn goto(&self, w: &Widget, at: usize, extend: bool) {
        self.typing.set(false);
        let a = if extend { self.sel.get().0 } else { at };
        self.sel.set((a, at));
        if a != at && !self.hidden.get() {
            crate::x11::set_primary(&self.text.borrow()[a.min(at)..a.max(at)]);
        }
        self.restart_blink(w);
        self.reveal(w);
        w.queue_draw();
    }
    fn copy(&self) -> bool {
        let (a, b) = self.range();
        if a == b || self.hidden.get() {
            return false;
        }
        crate::x11::set_clipboard(&self.text.borrow()[a..b]);
        true
    }
    fn paste(&self, w: &Widget, primary: bool) {
        let ww = w.weak();
        crate::x11::read_text(primary, move |t| {
            if let Some(w) = ww.upgrade() {
                let e = w.data::<Edit>();
                let (a, b) = e.range();
                e.replace(&w, a, b, &t.replace(['\n', '\r'], " "), false);
            }
        });
    }
    fn history(&self, w: &Widget, from: &RefCell<Vec<(String, usize)>>, to: &RefCell<Vec<(String, usize)>>) {
        let Some((t, at)) = from.borrow_mut().pop() else { return };
        to.borrow_mut().push((self.text(), self.sel.get().1));
        *self.text.borrow_mut() = t;
        self.typing.set(false);
        self.sel.set((at, at));
        self.after(w);
    }
    fn restart_blink(&self, w: &Widget) {
        self.blink.set(true);
        if let Some(t) = self.timer.borrow_mut().take() {
            t.remove();
        }
        if !w.has_focus() || !crate::settings::cursor_blink() {
            return;
        }
        let ww = w.weak();
        let mut n = 0;
        *self.timer.borrow_mut() = Some(glib::timeout_add_local(Duration::from_millis(600), move || {
            let Some(w) = ww.upgrade() else { return ControlFlow::Break };
            let e = w.data::<Edit>();
            n += 1;
            // On saniye sonra imleç sabitlenir (boşta uyandırma olmasın).
            let end = n >= 16;
            e.blink.set(end || !e.blink.get());
            w.queue_draw();
            if end {
                e.timer.borrow_mut().take();
                return ControlFlow::Break;
            }
            ControlFlow::Continue
        }));
    }
    fn menu(&self, w: &Widget, x: f64, y: f64) {
        if !self.group.replace(true) {
            let g = SimpleActionGroup::new();
            let acts: [(&str, fn(&Edit, &Widget)); 5] = [
                ("cut", |e, w| {
                    if e.copy() {
                        e.delete_sel(w);
                    }
                }),
                ("copy", |e, _| {
                    e.copy();
                }),
                ("paste", |e, w| e.paste(w, false)),
                ("delete", |e, w| {
                    e.delete_sel(w);
                }),
                ("select-all", |e, w| e.select_region(w, 0, -1)),
            ];
            for (n, f) in acts {
                let a = SimpleAction::new(n, None);
                let ww = w.weak();
                a.connect_activate(move |_, _| {
                    if let Some(w) = ww.upgrade() {
                        f(w.data::<Edit>(), &w);
                    }
                });
                g.add_action(&a);
            }
            w.insert_action_group("text", Some(&g));
        }
        let (a, b) = self.range();
        for (n, on) in [("cut", a != b && !self.hidden.get()), ("copy", a != b && !self.hidden.get()), ("delete", a != b), ("select-all", !self.text.borrow().is_empty())] {
            if let Some(x) = w.find_action(&format!("text.{n}")) {
                x.set_enabled(on);
            }
        }
        let m = Menu::new();
        let s = Menu::new();
        s.append(Some("Kes"), Some("text.cut"));
        s.append(Some("Kopyala"), Some("text.copy"));
        s.append(Some("Yapıştır"), Some("text.paste"));
        s.append(Some("Sil"), Some("text.delete"));
        m.append_section(None, &s);
        let s = Menu::new();
        s.append(Some("Tümünü Seç"), Some("text.select-all"));
        m.append_section(None, &s);
        crate::popover::context_menu(&m, w, x, y);
    }
}
impl Drop for Edit {
    fn drop(&mut self) {
        if let Some(t) = self.timer.get_mut().take() {
            t.remove();
        }
    }
}
impl Imp for Edit {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let f = w.style().font;
        if o == Orientation::Vertical {
            let (a, d) = text::metrics(&f);
            let h = (a + d).ceil() as i32;
            return (h, h);
        }
        let cw = text::char_width(&f);
        let min = if self.chars.get() >= 0 { (self.chars.get() as f32 * cw).ceil() as i32 } else { 150 };
        let nat = if self.max_chars.get() >= 0 { min.max((self.max_chars.get() as f32 * cw).ceil() as i32) } else { min };
        (min, nat)
    }
    fn allocate(&self, w: &Widget, _wd: i32, _h: i32) {
        self.reveal(w);
    }
    fn style_changed(&self, _w: &Widget) {
        *self.lay.borrow_mut() = None;
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        let s = w.shown_style();
        let l = self.layout(w);
        let (ww, hh) = (w.width() as f32, w.height() as f32);
        let y = ((hh - l.height) / 2.0).floor();
        p.push_clip(&Rect::new(-1.0, 0.0, ww + 2.0, hh));
        if self.text.borrow().is_empty() && !self.placeholder.borrow().is_empty() {
            let f = s.font;
            let t = text::layout(&self.placeholder.borrow(), &f, &[], Some(ww), Wrap::None, Ellipsize::End, None);
            t.draw(p, 0.0, y, ww, self.xalign.get(), &s.color.mul_alpha(0.55));
        }
        let x = self.left(w, &l);
        let (a, b) = self.range();
        let active = w.surface().is_some_and(|s| s.active.get());
        if a != b {
            let c = crate::widget::theme_color("accent_bg_color").unwrap_or(s.color).with_alpha(if w.has_focus() && active { 0.3 } else { 0.18 });
            let (x0, x1) = (l.x_at(0, self.to_shown(a)), l.x_at(0, self.to_shown(b)));
            p.append_color(&c, &Rect::new(x + x0, y, x1 - x0, l.line_height));
        }
        l.draw(p, x, y, l.width, 0.0, &s.color);
        if w.has_focus() && active && self.blink.get() && w.is_sensitive() {
            let cx = x + l.x_at(0, self.to_shown(self.sel.get().1));
            p.append_color(&s.color, &Rect::new(cx.round(), y, 1.0, l.line_height));
        }
        p.pop();
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        if !w.is_sensitive() {
            return false;
        }
        let at = self.index(w, e.x);
        match e.button {
            1 => {
                w.grab_focus();
                self.word.set(None);
                match e.n {
                    1 => self.goto(w, at, e.state & 1 != 0),
                    2 if !self.hidden.get() => {
                        let r = word_at(&self.text.borrow(), at);
                        self.word.set(Some(r));
                        self.goto(w, r.0, false);
                        self.goto(w, r.1, true);
                    }
                    _ => self.select_region(w, 0, -1),
                }
                true
            }
            2 => {
                w.grab_focus();
                self.goto(w, at, false);
                self.paste(w, true);
                true
            }
            3 => {
                w.grab_focus();
                let (a, b) = self.range();
                if a == b || at < a || at > b {
                    self.goto(w, at, false);
                }
                self.menu(w, e.x, e.y);
                true
            }
            _ => false,
        }
    }
    fn drag(&self, w: &Widget, x: f64, _y: f64) {
        if self.sel.get() == (0, self.text.borrow().len()) && self.word.get().is_none() && !self.text.borrow().is_empty() {
            return;
        }
        let at = self.index(w, x);
        if let Some((a, b)) = self.word.get() {
            // Çift tıklayıp sürükleme sözcük sözcük seçer.
            let r = word_at(&self.text.borrow(), at);
            self.sel.set(if at < a { (b, r.0) } else { (a, r.1.max(b)) });
            self.goto(w, self.sel.get().1, true);
        } else if at != self.sel.get().1 {
            self.goto(w, at, true);
        }
    }
    fn focus_changed(&self, w: &Widget, on: bool) {
        if on {
            self.restart_blink(w);
        } else if let Some(t) = self.timer.borrow_mut().take() {
            t.remove();
        }
        w.queue_draw();
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if !w.has_focus() {
            return false;
        }
        let (ctrl, shift, alt) = (e.state & 4 != 0, e.state & 1 != 0, e.state & 8 != 0);
        let cur = self.sel.get().1;
        let (a, b) = self.range();
        if alt {
            return false;
        }
        match e.sym {
            0xff51 | 0xff96 => {
                let at = if a != b && !shift && !ctrl { a } else { self.step(cur, -1, ctrl) };
                self.goto(w, at, shift);
            }
            0xff53 | 0xff98 => {
                let at = if a != b && !shift && !ctrl { b } else { self.step(cur, 1, ctrl) };
                self.goto(w, at, shift);
            }
            0xff50 | 0xff95 => self.goto(w, 0, shift),
            0xff57 | 0xff9c => {
                let n = self.text.borrow().len();
                self.goto(w, n, shift);
            }
            0xff08 => {
                if !self.delete_sel(w) {
                    let p = self.step(cur, -1, ctrl);
                    self.replace(w, p, cur, "", false);
                }
            }
            0xffff | 0xff9f if shift && !ctrl => {
                if self.copy() {
                    self.delete_sel(w);
                }
            }
            0xffff | 0xff9f => {
                if !self.delete_sel(w) {
                    let n = self.step(cur, 1, ctrl);
                    self.replace(w, cur, n, "", false);
                }
            }
            0xff0d | 0xff8d => {
                let l = self.activate.list();
                if l.is_empty() || ctrl {
                    return false;
                }
                for f in l {
                    f();
                }
            }
            0xff63 if ctrl => {
                self.copy();
            }
            0xff63 if shift => self.paste(w, false),
            s if ctrl => match s {
                0x61 | 0x41 => self.select_region(w, 0, -1),
                0x63 | 0x43 => {
                    self.copy();
                }
                0x78 | 0x58 => {
                    if self.copy() {
                        self.delete_sel(w);
                    }
                }
                0x76 | 0x56 => self.paste(w, false),
                0x7a if !shift => self.history(w, &self.undo, &self.redo),
                0x7a | 0x5a | 0x79 => self.history(w, &self.redo, &self.undo),
                _ => return false,
            },
            0xff67 => self.menu(w, 0.0, w.height() as f64),
            _ => {
                let Some(c) = e.text.filter(|c| !c.is_control()) else { return false };
                self.replace(w, a, b, &c.to_string(), true);
                self.restart_blink(w);
            }
        }
        true
    }
}

// ---------------------------------------------------------------- Entry

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputPurpose {
    FreeForm,
    Digits,
}
/// Simge(ler) ve metin düğümü; `kind` türe özgü davranış.
pub struct EntryData {
    edit: Widget,
    left: Option<Image>,
    right: Option<Image>,
    changed: Signal<dyn Fn(&Entry)>,
    activate: Signal<dyn Fn(&Entry)>,
    stop: Signal<TextFn>,
    next: Signal<TextFn>,
    prev: Signal<TextFn>,
    search: Signal<TextFn>,
    delay: Cell<u32>,
    timer: RefCell<Option<SourceId>>,
    peek: Cell<bool>,
    default: Cell<bool>,
}
widget_class!(Entry, EntryData, Widget);
widget_class!(SearchEntry, EntryData, Entry, Widget);
widget_class!(PasswordEntry, EntryData, Entry, Widget);

impl Imp for EntryData {
    fn measure(&self, w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        let k: Vec<Widget> = w.kids().into_iter().filter(|k| k.is_visible()).collect();
        let m: Vec<(i32, i32)> = k.iter().map(|k| k.measure(o, -1)).collect();
        if o == Orientation::Vertical {
            return m.iter().fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        }
        let g = w.style().spacing as i32 * (k.len() as i32 - 1);
        (m.iter().map(|m| m.0).sum::<i32>() + g, m.iter().map(|m| m.1).sum::<i32>() + g)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        let g = w.style().spacing as i32;
        let (mut a, mut b) = (0, width);
        if let Some(i) = self.left.as_ref().filter(|i| i.is_visible()) {
            let s = i.measure(Orientation::Horizontal, -1).1;
            i.allocate(0, (height - s) / 2, s, s);
            a = s + g;
        }
        if let Some(i) = self.right.as_ref().filter(|i| i.is_visible()) {
            let s = i.measure(Orientation::Horizontal, -1).1;
            i.allocate(width - s, (height - s) / 2, s, s);
            b = width - s - g;
        }
        let h = self.edit.measure(Orientation::Vertical, -1).1.min(height.max(1));
        self.edit.allocate(a, (height - h) / 2, (b - a).max(0), h);
    }
    fn press(&self, w: &Widget, e: &Press) -> bool {
        // Kenar boşluğuna basış da metne odaklar.
        if e.button == 1 && w.is_sensitive() {
            self.edit.grab_focus();
            return true;
        }
        false
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if w.0.chain_is("SearchEntry") {
            match e.sym {
                0xff1b => {
                    let l = self.stop.list();
                    l.iter().for_each(|f| f());
                    return !l.is_empty();
                }
                0x67 | 0x47 if e.state & 4 != 0 => {
                    let l = if e.state & 1 != 0 { self.prev.list() } else { self.next.list() };
                    l.iter().for_each(|f| f());
                    return !l.is_empty();
                }
                _ => {}
            }
        }
        if matches!(e.sym, 0xff0d | 0xff8d) && self.default.get() {
            return crate::dialog::activate_default(w);
        }
        false
    }
    fn dispose(&self, _w: &Widget) {
        if let Some(t) = self.timer.borrow_mut().take() {
            t.remove();
        }
        let e = self.edit.data::<Edit>();
        e.changed.clear();
        e.activate.clear();
        for s in [&self.stop, &self.next, &self.prev, &self.search] {
            s.clear();
        }
        self.changed.clear();
        self.activate.clear();
    }
}
/// Entry içindeki tıklanabilir simge.
fn icon_button(name: &str, f: impl Fn() + 'static) -> Image {
    let i = Image::from_icon_name(name);
    let c = crate::GestureClick::new();
    c.set_button(1);
    c.connect_pressed(|g, _, _, _| {
        g.set_state(crate::EventSequenceState::Claimed);
    });
    c.connect_released(move |_, _, _, _| f());
    i.add_controller(c);
    i.set_cursor_from_name(Some("default"));
    i
}

impl Entry {
    fn make(chain: &'static [&'static str], left: Option<Image>, right: Option<Image>) -> Widget {
        let d = EntryData {
            edit: Edit::node(),
            left,
            right,
            changed: Signal::default(),
            activate: Signal::default(),
            stop: Signal::default(),
            next: Signal::default(),
            prev: Signal::default(),
            search: Signal::default(),
            delay: Cell::new(150),
            timer: RefCell::new(None),
            peek: Cell::new(false),
            default: Cell::new(false),
        };
        let kids: Vec<Widget> =
            d.left.iter().map(|i| i.as_ref().clone()).chain([d.edit.clone()]).chain(d.right.iter().map(|i| i.as_ref().clone())).collect();
        let edit = d.edit.clone();
        let w = Widget::create(chain, "entry", Box::new(d), vec![]);
        for k in &kids {
            w.add(k);
        }
        let ww = w.weak();
        edit.data::<Edit>().changed.add(Rc::new(move || {
            if let Some(w) = ww.upgrade() {
                let e = Entry::from_widget(w);
                for f in e.d().changed.list() {
                    f(&e);
                }
            }
        }));
        w
    }
    fn e(&self) -> &Edit {
        self.d().edit.data::<Edit>()
    }
    pub fn new() -> Self {
        Entry::from_widget(Self::make(&["Entry", "Widget"], None, None))
    }
    pub fn builder() -> Builder<Entry> {
        Builder(Entry::new())
    }
    pub fn text(&self) -> String {
        self.e().text()
    }
    pub fn set_text(&self, t: &str) {
        self.e().set_text(&self.d().edit, t);
    }
    pub fn select_region(&self, a: i32, b: i32) {
        self.e().select_region(&self.d().edit, a, b);
    }
    /// Odak içerideki metin düğümündedir; GTK'daki gibi yalnız girişin kendisi sorulur.
    pub fn has_focus(&self) -> bool {
        self.d().edit.has_focus()
    }
    pub fn set_width_chars(&self, n: i32) {
        if self.e().chars.replace(n) != n {
            self.d().edit.queue_resize();
        }
    }
    pub fn set_placeholder_text(&self, t: Option<&str>) {
        *self.e().placeholder.borrow_mut() = t.unwrap_or("").to_string();
        self.d().edit.queue_draw();
    }
    pub fn connect_changed<F: Fn(&Entry) + 'static>(&self, f: F) {
        self.d().changed.add(Rc::new(f));
    }
    pub fn connect_activate<F: Fn(&Entry) + 'static>(&self, f: F) {
        let w = self.downgrade();
        self.e().activate.add(Rc::new(move || {
            if let Some(w) = w.upgrade() {
                f(&w);
            }
        }));
    }
}
macro_rules! entry_builder {
    ($($t:ident),*) => { $(
        impl Builder<$t> {
            pub fn placeholder_text(self, t: &str) -> Self {
                self.0.set_placeholder_text(Some(t));
                self
            }
            pub fn width_chars(self, n: i32) -> Self {
                self.0.set_width_chars(n);
                self
            }
            pub fn max_width_chars(self, n: i32) -> Self {
                self.0.e().max_chars.set(n);
                self
            }
            pub fn xalign(self, v: f32) -> Self {
                self.0.e().xalign.set(v);
                self
            }
            pub fn text(self, t: &str) -> Self {
                self.0.set_text(t);
                self
            }
            pub fn activates_default(self, on: bool) -> Self {
                self.0.d().default.set(on);
                self
            }
        }
    )* };
}
entry_builder!(Entry, SearchEntry, PasswordEntry);
impl Builder<Entry> {
    pub fn input_purpose(self, p: InputPurpose) -> Self {
        // GTK yalnız ipucu olarak kullanır; harf girişini engellemez.
        let _ = p;
        self
    }
}

impl SearchEntry {
    pub fn new() -> Self {
        let slot: Rc<RefCell<WeakRef<Widget>>> = Rc::default();
        let s2 = slot.clone();
        let clear = icon_button("edit-clear-symbolic", move || {
            if let Some(w) = s2.borrow().upgrade() {
                Entry::from_widget(w).set_text("");
            }
        });
        clear.set_visible(false);
        let w = Entry::make(&["SearchEntry", "Entry", "Widget"], Some(Image::from_icon_name("system-search-symbolic")), Some(clear.clone()));
        w.add_css_class("search");
        *slot.borrow_mut() = w.weak();
        let e = SearchEntry::from_widget(w);
        let weak = e.downgrade();
        e.connect_changed(move |t| {
            let empty = t.text().is_empty();
            clear.set_visible(!empty);
            let d = t.d();
            if let Some(i) = d.timer.borrow_mut().take() {
                i.remove();
            }
            let fire = {
                let weak = weak.clone();
                move || {
                    if let Some(e) = weak.upgrade() {
                        e.d().timer.borrow_mut().take();
                        for f in e.d().search.list() {
                            f();
                        }
                    }
                }
            };
            if empty || d.delay.get() == 0 {
                fire();
            } else {
                *d.timer.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(d.delay.get() as u64), fire));
            }
        });
        e
    }
    pub fn builder() -> Builder<SearchEntry> {
        Builder(SearchEntry::new())
    }
}
macro_rules! search_signals {
    ($($f:ident => $s:ident),*) => {
        impl SearchEntry { $(
            pub fn $f<F: Fn(&SearchEntry) + 'static>(&self, f: F) {
                let w = self.downgrade();
                self.d().$s.add(Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        f(&w);
                    }
                }));
            }
        )* }
    };
}
search_signals!(connect_search_changed => search, connect_stop_search => stop, connect_next_match => next, connect_previous_match => prev);
impl Builder<SearchEntry> {
    pub fn search_delay(self, ms: u32) -> Self {
        self.0.d().delay.set(ms);
        self
    }
}

impl PasswordEntry {
    pub fn builder() -> Builder<PasswordEntry> {
        let slot: Rc<RefCell<WeakRef<Widget>>> = Rc::default();
        let s2 = slot.clone();
        let peek = icon_button("view-reveal-symbolic", move || {
            let Some(w) = s2.borrow().upgrade() else { return };
            let d = w.data::<EntryData>();
            let on = !d.peek.get();
            d.peek.set(on);
            let e = d.edit.data::<Edit>();
            e.hidden.set(!on);
            *e.lay.borrow_mut() = None;
            d.edit.queue_draw();
            if let Some(i) = &d.right {
                i.set_icon_name(Some(if on { "view-conceal-symbolic" } else { "view-reveal-symbolic" }));
                i.set_tooltip_text(Some(if on { "Metni gizle" } else { "Metni göster" }));
            }
        });
        peek.set_tooltip_text(Some("Metni göster"));
        peek.set_visible(false);
        let w = Entry::make(&["PasswordEntry", "Entry", "Widget"], None, Some(peek));
        w.add_css_class("password");
        *slot.borrow_mut() = w.weak();
        w.data::<EntryData>().edit.data::<Edit>().hidden.set(true);
        Builder(PasswordEntry::from_widget(w))
    }
}
impl Builder<PasswordEntry> {
    pub fn show_peek_icon(self, on: bool) -> Self {
        if let Some(i) = &self.0.d().right {
            i.set_visible(on);
        }
        self
    }
}

// ---------------------------------------------------------------- arama çubuğu

#[derive(Default)]
pub struct SearchBarData {
    on: Cell<bool>,
    entry: RefCell<WeakRef<Widget>>,
    slot: RefCell<Option<Widget>>,
}
widget_class!(SearchBar, SearchBarData, Widget);
connect_notify!(SearchBar { connect_search_mode_enabled_notify => "search-mode-enabled"; });
impl Imp for SearchBarData {
    fn get_bool(&self, _w: &Widget, n: &str) -> Option<bool> {
        (n == "search-mode-enabled").then(|| self.on.get())
    }
    fn set_bool(&self, w: &Widget, _n: &str, v: bool) {
        SearchBar::from_widget(w.clone()).set_search_mode(v);
    }
}
impl SearchBar {
    pub fn builder() -> Builder<SearchBar> {
        let w = Widget::create(&["SearchBar", "Widget"], "searchbar", Box::new(SearchBarData::default()), vec![]);
        let r = Revealer::new();
        w.add(&r);
        Builder(SearchBar::from_widget(w))
    }
    fn revealer(&self) -> Revealer {
        Revealer::from_widget(self.first_child().expect("arama çubuğu"))
    }
    pub fn is_search_mode(&self) -> bool {
        self.d().on.get()
    }
    pub fn set_search_mode(&self, on: bool) {
        if self.d().on.replace(on) == on {
            return;
        }
        self.revealer().set_reveal_child(on);
        if let Some(e) = self.d().entry.borrow().upgrade() {
            if on {
                e.grab_focus();
            } else {
                Entry::from_widget(e).set_text("");
            }
        }
        self.notify("search-mode-enabled");
    }
    pub fn connect_entry(&self, e: &impl Class) {
        *self.d().entry.borrow_mut() = e.as_ref().weak();
        if let Some(s) = e.as_ref().clone().try_data::<EntryData>() {
            let w = self.downgrade();
            s.stop.add(Rc::new(move || {
                if let Some(w) = w.upgrade() {
                    w.set_search_mode(false);
                }
            }));
        }
    }
}
impl Builder<SearchBar> {
    pub fn child(self, c: &impl Class) -> Self {
        let (a, b) = (Widget::part("box"), Widget::part("box"));
        let bx = center_box("box", &a, c.as_ref(), &b);
        self.0.revealer().set_child(Some(&bx));
        *self.0.d().slot.borrow_mut() = Some(c.as_ref().clone());
        self
    }
}

/// EntryRow gibi başka kaplar için: düzenleme düğümü ve kalem düğmesi.
pub(crate) fn focus_edit(w: &Widget) {
    w.grab_focus();
    let e = w.data::<Edit>();
    e.select_region(w, 0, -1);
}
#[allow(dead_code)]
pub(crate) fn plain_button(icon: &str) -> Button {
    let b = Button::from_icon_name(icon);
    b.add_css_class("flat");
    b
}
#[allow(dead_code)]
pub(crate) fn dim(t: &str) -> Label {
    let l = Label::new(Some(t));
    l.add_css_class("dim-label");
    l
}
connect_signal!(Entry { });
