//! Pencere içi diyaloglar (Dialog, AlertDialog, AboutDialog, kısayollar) ve dış yardımcı süreçle
//! açılan yerel diyaloglar (dosya seçici, renk seçici, yazdırma).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;

use crate::adw::{HeaderBar, PreferencesGroup, ToolbarView};
use crate::builder::Builder;
use crate::gfx::RGBA;
use crate::gio::{Cancellable, File};
use crate::glib::{self, Signal};
use crate::layout::Anim;
use crate::paint::Painter;
use crate::widget::{Class, Imp, KeyEvent, Orientation, Press, Widget};
use crate::window::{Window, WindowData};
use crate::{widget_class, Align, Button, Image, Label, Overflow, PolicyType, ScrolledWindow, Wrap};
use Orientation::{Horizontal, Vertical};

// ---------------------------------------------------------------- Dialog

type Hook = RefCell<Option<Rc<dyn Fn(&Widget)>>>;
pub struct DialogData {
    dim: Widget,
    sheet: Widget,
    title: RefCell<String>,
    /// İstenen içerik boyutu (-1: içeriğin doğal boyutu).
    want: Cell<(i32, i32)>,
    limits: Cell<(i32, i32)>,
    default: RefCell<Option<Widget>>,
    shown: Anim,
    open: Cell<bool>,
    closing: Cell<bool>,
    old_focus: RefCell<crate::WeakRef<Widget>>,
    /// Escape ve dışarıdan kapatma isteği.
    dismiss: Hook,
    closed: Signal<dyn Fn(&Dialog)>,
}
widget_class!(Dialog, DialogData, Widget);

/// Arkadaki içeriği karartır ve bütün girdiyi yutar.
struct Dim;
impl Imp for Dim {
    fn press(&self, _w: &Widget, _e: &Press) -> bool {
        true
    }
    fn scroll(&self, _w: &Widget, _e: &crate::widget::ScrollEvent) -> bool {
        true
    }
}
/// Diyalog yüzeyine basış arkaya geçmez.
struct Sheet;
impl Imp for Sheet {
    fn measure(&self, w: &Widget, o: Orientation, f: i32) -> (i32, i32) {
        crate::widget::bin_measure(w, o, f)
    }
    fn press(&self, _w: &Widget, _e: &Press) -> bool {
        true
    }
    fn scroll(&self, _w: &Widget, _e: &crate::widget::ScrollEvent) -> bool {
        true
    }
}
const EDGE: i32 = 30;
impl Imp for DialogData {
    fn measure(&self, _w: &Widget, o: Orientation, _f: i32) -> (i32, i32) {
        // Pencerenin en küçük boyutunu etkilemez.
        let _ = o;
        (0, 0)
    }
    fn allocate(&self, _w: &Widget, width: i32, height: i32) {
        self.dim.allocate(0, 0, width, height);
        let (ww, wh) = self.want.get();
        let (min, max) = self.limits.get();
        let (a, b) = self.sheet.measure(Horizontal, -1);
        let mut w = if ww >= 0 { ww.max(a) } else { b };
        w = w.max(min);
        if max > 0 {
            w = w.min(max.max(a));
        }
        let w = w.min((width - 2 * EDGE).max(a)).min(width);
        let (a, b) = self.sheet.measure(Vertical, w);
        let h = if wh >= 0 { wh.max(a) } else { b };
        let h = h.min((height - 2 * EDGE).max(120)).min(height);
        self.sheet.allocate((width - w) / 2, (height - h) / 2, w, h);
    }
    fn draw(&self, w: &Widget, p: &mut Painter) {
        w.draw_kids(p);
    }
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        if e.sym == 0xff1b && e.state & 13 == 0 {
            Dialog::from_widget(w.clone()).dismiss();
            return true;
        }
        if matches!(e.sym, 0xff0d | 0xff8d) && e.state & 13 == 0 {
            return activate_default(w);
        }
        false
    }
    fn mapped(&self, _w: &Widget, on: bool) {
        if !on {
            self.shown.finish();
        }
    }
    fn dispose(&self, _w: &Widget) {
        self.closed.clear();
        *self.dismiss.borrow_mut() = None;
        *self.default.borrow_mut() = None;
    }
}
/// Diyaloğun varsayılan düğmesini çalıştırır.
pub(crate) fn activate_default(w: &Widget) -> bool {
    let Some(d) = w.ancestor_of::<Dialog>() else { return false };
    let b = d.d().default.borrow().clone();
    match b {
        Some(b) if b.is_sensitive() => {
            Button::from_widget(b).emit_clicked();
            true
        }
        _ => false,
    }
}
/// Tab gezinmesinin sınırlandığı bölüm: en üstteki diyalog.
pub(crate) fn focus_scope(root: &Widget) -> Option<Widget> {
    root.try_data::<WindowData>().and_then(|d| d.dialogs.borrow().last().cloned())
}

impl Dialog {
    fn make(chain: &'static [&'static str], data: Vec<Box<dyn std::any::Any>>) -> Widget {
        let d = DialogData {
            dim: Widget::part_with("dimming", Box::new(Dim)),
            sheet: Widget::part_with("sheet", Box::new(Sheet)),
            title: RefCell::default(),
            want: Cell::new((-1, -1)),
            limits: Cell::new((0, 0)),
            default: RefCell::new(None),
            shown: Anim::default(),
            open: Cell::new(false),
            closing: Cell::new(false),
            old_focus: RefCell::default(),
            dismiss: RefCell::new(None),
            closed: Signal::default(),
        };
        d.sheet.set_overflow(Overflow::Hidden);
        let (a, b) = (d.dim.clone(), d.sheet.clone());
        let w = Widget::create(chain, "dialog", Box::new(d), data);
        w.add(&a);
        w.add(&b);
        w
    }
    pub fn new() -> Self {
        Dialog::from_widget(Self::make(&["Dialog", "Widget"], vec![]))
    }
    pub fn builder() -> Builder<Dialog> {
        Builder(Dialog::new())
    }
    pub fn set_child(&self, c: Option<&impl Class>) {
        let s = &self.d().sheet;
        for k in s.kids() {
            k.unparent();
        }
        if let Some(c) = c {
            s.add(c.as_ref());
        }
    }
    pub(crate) fn sheet(&self) -> &Widget {
        &self.d().sheet
    }
    pub fn title(&self) -> String {
        self.d().title.borrow().clone()
    }
    pub fn set_default_widget(&self, w: Option<&impl Class>) {
        *self.d().default.borrow_mut() = w.map(|w| w.as_ref().clone());
    }
    pub fn connect_closed<F: Fn(&Dialog) + 'static>(&self, f: F) {
        self.d().closed.add(Rc::new(f));
    }
    pub fn present(&self, parent: Option<&impl Class>) {
        let d = self.d();
        if d.open.replace(true) {
            return;
        }
        let Some(root) = parent.and_then(|p| p.as_ref().root()) else {
            d.open.set(false);
            return;
        };
        *d.old_focus.borrow_mut() = root.focus().map(|f| f.weak()).unwrap_or_default();
        root.data::<WindowData>().dialogs.borrow_mut().push(self.as_ref().clone());
        d.dim.set_opacity(0.0);
        d.sheet.set_opacity(0.0);
        root.add(self);
        d.shown.go(self, 1.0, 200.0, |w| &w.data::<DialogData>().shown, |w| {
            let d = w.data::<DialogData>();
            let p = d.shown.pos() as f64;
            d.dim.set_opacity(p);
            d.sheet.set_opacity(p);
        });
        let t = d.default.borrow().clone().filter(|b| b.is_sensitive()).or_else(|| d.sheet.focus_target());
        match (t, root.surface()) {
            (Some(t), Some(s)) => s.set_focus(Some(&t)),
            (None, Some(s)) => s.set_focus(None),
            _ => {}
        }
    }
    /// Esc ya da kapatma düğmesiyle aynı: uyarı diyaloglarında "kapat" yanıtını da verir.
    pub fn dismiss(&self) {
        let f = self.d().dismiss.borrow().clone();
        match f {
            Some(f) => f(self),
            None => {
                self.close();
            }
        }
    }
    pub fn close(&self) -> bool {
        let d = self.d();
        if !d.open.get() || d.closing.replace(true) {
            return false;
        }
        self.set_can_target(false);
        if let Some(r) = self.root() {
            r.data::<WindowData>().dialogs.borrow_mut().retain(|x| x != self.as_ref());
            if let Some(f) = d.old_focus.borrow().upgrade().filter(|f| f.is_mapped()) {
                f.grab_focus();
            } else if let Some(s) = r.surface() {
                s.set_focus(None);
            }
        }
        for f in d.closed.list() {
            f(self);
        }
        d.shown.go(self, 0.0, 150.0, |w| &w.data::<DialogData>().shown, |w| {
            let d = w.data::<DialogData>();
            let p = d.shown.pos() as f64;
            d.dim.set_opacity(p);
            d.sheet.set_opacity(p);
            if !d.shown.running() {
                let w = w.clone();
                glib::idle_add_local_once(move || {
                    w.unparent();
                    w.dispose_tree();
                    crate::surface::trim_soon();
                });
            }
        });
        true
    }
    pub fn force_close(&self) {
        self.close();
    }
}
impl Builder<Dialog> {
    pub fn title(self, t: &str) -> Self {
        *self.0.d().title.borrow_mut() = t.into();
        self
    }
    pub fn content_width(self, v: i32) -> Self {
        let w = self.0.d().want.get();
        self.0.d().want.set((v, w.1));
        self
    }
    pub fn content_height(self, v: i32) -> Self {
        let w = self.0.d().want.get();
        self.0.d().want.set((w.0, v));
        self
    }
    pub fn child(self, c: &impl Class) -> Self {
        self.0.set_child(Some(c));
        self
    }
}

// ---------------------------------------------------------------- AlertDialog

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResponseAppearance {
    Default,
    Suggested,
    Destructive,
}
pub struct AlertData {
    message: crate::Box,
    heading: Label,
    body: Label,
    extra: RefCell<Option<Widget>>,
    responses: crate::Box,
    ids: RefCell<Vec<(String, Button)>>,
    close_id: RefCell<String>,
    #[allow(clippy::type_complexity)]
    response: Signal<dyn Fn(&AlertDialog, &str)>,
}
widget_class!(AlertDialog, AlertData, Dialog, Widget);
impl AlertDialog {
    pub fn heading(&self) -> String {
        self.d().heading.text()
    }
    pub fn new(heading: Option<&str>, body: Option<&str>) -> Self {
        let text = |t: Option<&str>, class: &str| {
            let l = Label::builder().label(t.unwrap_or("")).wrap(true).wrap_mode(Wrap::WordChar).justify(crate::Justification::Center).max_width_chars(if class == "body" { 60 } else { 20 }).build();
            l.add_css_class(class);
            l.set_visible(t.is_some_and(|t| !t.is_empty()));
            l
        };
        let d = AlertData {
            message: crate::Box::new(Vertical, 0),
            heading: text(heading, "title-2"),
            body: text(body, "body"),
            extra: RefCell::new(None),
            responses: crate::Box::new(Horizontal, 0),
            ids: RefCell::default(),
            close_id: RefCell::new("close".into()),
            response: Signal::default(),
        };
        let (m, h, b, r) = (d.message.clone(), d.heading.clone(), d.body.clone(), d.responses.clone());
        h.set_max_width_chars(20);
        b.set_max_width_chars(40);
        m.add_css_class("message-area");
        if h.is_visible() {
            m.add_css_class("has-heading");
        }
        if b.is_visible() {
            m.add_css_class("has-body");
        }
        m.append(&h);
        m.append(&b);
        r.add_css_class("response-area");
        r.set_homogeneous(true);
        let w = Dialog::make(&["AlertDialog", "Dialog", "Widget"], vec![Box::new(d)]);
        let a = AlertDialog::from_widget(w);
        a.sheet().add_css_class("alert");
        let col = crate::Box::new(Vertical, 0);
        m.set_vexpand(true);
        col.append(&m);
        col.append(&r);
        a.set_child(Some(&col));
        let dd = AsRef::<Widget>::as_ref(&a).data::<DialogData>();
        dd.limits.set((300, 0));
        let ww = a.downgrade();
        *dd.dismiss.borrow_mut() = Some(Rc::new(move |_| {
            if let Some(a) = ww.upgrade() {
                let id = a.d().close_id.borrow().clone();
                a.respond(&id);
            }
        }));
        a
    }
    fn respond(&self, id: &str) {
        if !self.close() {
            return;
        }
        for f in self.d().response.list() {
            f(self, id);
        }
    }
    pub fn add_response(&self, id: &str, label: &str) {
        let b = Button::with_label(label);
        let (w, i) = (self.downgrade(), id.to_string());
        b.connect_clicked(move |_| {
            if let Some(a) = w.upgrade() {
                a.respond(&i);
            }
        });
        self.d().responses.append(&b);
        self.d().ids.borrow_mut().push((id.into(), b));
    }
    fn button(&self, id: &str) -> Option<Button> {
        self.d().ids.borrow().iter().find(|x| x.0 == id).map(|x| x.1.clone())
    }
    pub fn set_response_appearance(&self, id: &str, a: ResponseAppearance) {
        if let Some(b) = self.button(id) {
            b.toggle_class("suggested", a == ResponseAppearance::Suggested);
            b.toggle_class("destructive", a == ResponseAppearance::Destructive);
        }
    }
    pub fn set_response_enabled(&self, id: &str, on: bool) {
        if let Some(b) = self.button(id) {
            b.set_sensitive(on);
        }
    }
    pub fn set_default_response(&self, id: Option<&str>) {
        let b = id.and_then(|i| self.button(i));
        self.set_default_widget(b.as_ref());
    }
    pub fn set_close_response(&self, id: &str) {
        *self.d().close_id.borrow_mut() = id.into();
    }
    pub fn set_extra_child(&self, c: Option<&impl Class>) {
        if let Some(o) = self.d().extra.borrow_mut().take() {
            o.unparent();
        }
        if let Some(c) = c {
            self.d().message.append(c);
            *self.d().extra.borrow_mut() = Some(c.as_ref().clone());
        }
    }
    pub fn connect_response<F: Fn(&AlertDialog, &str) + 'static>(&self, _detail: Option<&str>, f: F) {
        self.d().response.add(Rc::new(f));
    }
}

// ---------------------------------------------------------------- AboutDialog

#[derive(Default)]
pub struct AboutBuilder {
    name: String,
    icon: String,
    version: String,
    comments: String,
}
#[derive(Clone, Copy)]
pub enum License {
    Agpl30,
}
pub struct AboutDialog {
    b: AboutBuilder,
    credits: RefCell<Vec<(String, Vec<String>)>>,
}
impl AboutDialog {
    pub fn builder() -> AboutBuilder {
        AboutBuilder::default()
    }
    pub fn add_credit_section(&self, title: Option<&str>, names: &[&str]) {
        self.credits.borrow_mut().push((title.unwrap_or("").into(), names.iter().map(|s| s.to_string()).collect()));
    }
    /// Ana sayfa; ayrıntı, emeği geçenler ve yasal bilgi aynı diyalogda alt sayfadır.
    pub fn present(&self, parent: Option<&impl Class>) {
        let d = Dialog::builder().content_width(360).content_height(-1).title("").build();
        let stack = crate::Stack::builder().transition_type(crate::StackTransitionType::SlideLeft).transition_duration(200).build();
        let scroll = |c: &Widget| ScrolledWindow::builder().child(c).hscrollbar_policy(PolicyType::Never).vexpand(true).propagate_natural_height(true).max_content_height(620).build();
        let page = |title: &str, back: bool, body: &Widget| {
            let h = HeaderBar::new();
            h.set_title_widget(Some(&crate::adw::WindowTitle::new(title, "")));
            if back {
                let b = Button::from_icon_name("go-previous-symbolic");
                b.set_tooltip_text(Some("Geri"));
                let s = stack.downgrade();
                b.connect_clicked(move |_| {
                    if let Some(s) = s.upgrade() {
                        s.set_visible_child_full("main", crate::StackTransitionType::SlideRight);
                    }
                });
                h.pack_start(&b);
            }
            let t = ToolbarView::new();
            t.add_top_bar(&h);
            t.set_content(Some(&scroll(body)));
            t
        };
        let main = crate::Box::new(Vertical, 6);
        main.add_css_class("about-page");
        let icon = Image::builder().icon_name(&self.b.icon).pixel_size(128).build();
        let head = crate::Box::new(Vertical, 0);
        head.add_css_class("about-head");
        main.append(&head);
        head.append(&icon);
        let titles = crate::Box::new(Vertical, 6);
        head.append(&titles);
        let name = Label::builder().label(&self.b.name).justify(crate::Justification::Center).build();
        name.add_css_class("title-1");
        titles.append(&name);
        let ver = Button::with_label(&self.b.version);
        ver.add_css_class("app-version");
        ver.set_halign(Align::Center);
        ver.set_tooltip_text(Some("Sürümü kopyala"));
        let v = self.b.version.clone();
        ver.connect_clicked(move |_| crate::x11::set_clipboard(&v));
        titles.append(&ver);
        let list = |rows: &[(&str, &str)]| {
            let l = crate::ListBox::builder().selection_mode(crate::SelectionMode::None).margin_top(6).margin_bottom(6).build();
            l.add_css_class("boxed-list");
            for (label, to) in rows {
                let r = crate::adw::ActionRow::builder().title(*label).activatable(true).build();
                r.add_suffix(&Image::from_icon_name("go-next-symbolic"));
                l.append(&r);
                let _ = to;
            }
            let (s, t) = (stack.downgrade(), rows.iter().map(|r| r.1.to_string()).collect::<Vec<_>>());
            l.connect_row_activated(move |_, r| {
                if let (Some(s), Some(t)) = (s.upgrade(), t.get(r.index() as usize)) {
                    s.set_visible_child_full(t, crate::StackTransitionType::SlideLeft);
                }
            });
            l
        };
        main.append(&list(&[("Ayrıntılar", "details")]));
        main.append(&list(&[("Oluşturanlar", "credits"), ("Yasal", "legal")]));
        stack.add_named(&page("", false, &main), Some("main"));

        let text = |t: &str| {
            let b = crate::Box::new(Vertical, 12);
            b.add_css_class("about-page");
            b.append(&Label::builder().label(t).wrap(true).xalign(0.0).selectable(true).build());
            b
        };
        stack.add_named(&page("Ayrıntılar", true, &text(&self.b.comments)), Some("details"));
        let cr = crate::Box::new(Vertical, 24);
        cr.add_css_class("about-page");
        for (t, names) in self.credits.borrow().iter() {
            let g = PreferencesGroup::builder().title(t).build();
            for n in names {
                g.add(&crate::adw::ActionRow::builder().title(n).build());
            }
            cr.append(&g);
        }
        stack.add_named(&page("Oluşturanlar", true, &cr), Some("credits"));
        stack.add_named(
            &page(
                "Yasal",
                true,
                &text("Bu uygulama hiçbir garanti verilmeden sunulur. Ayrıntılar için GNU Affero Genel Kamu Lisansı, sürüm 3 (yalnızca) metnine bakın: https://www.gnu.org/licenses/agpl-3.0.html"),
            ),
            Some("legal"),
        );
        stack.set_visible_child_full("main", crate::StackTransitionType::None);
        d.set_child(Some(&stack));
        d.present(parent);
    }
}
impl AboutBuilder {
    pub fn application_name(mut self, v: &str) -> Self {
        self.name = v.into();
        self
    }
    pub fn application_icon(mut self, v: &str) -> Self {
        self.icon = v.into();
        self
    }
    pub fn version(mut self, v: &str) -> Self {
        self.version = v.into();
        self
    }
    pub fn comments(mut self, v: &str) -> Self {
        self.comments = v.into();
        self
    }
    pub fn license_type(self, _l: License) -> Self {
        self
    }
    pub fn build(self) -> AboutDialog {
        AboutDialog { b: self, credits: RefCell::default() }
    }
}

// ---------------------------------------------------------------- dış yardımcı

struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
}
/// Çalışan yardımcı süreç; satır satır konuşulur.
#[derive(Clone)]
pub struct Helper(Rc<RefCell<Proc>>);
thread_local! {
    static HELPER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static RUNNING: RefCell<HashMap<i32, Helper>> = RefCell::new(HashMap::new());
}
/// Yerel diyalogları açan ikilinin yolu.
pub fn set_helper(p: Option<PathBuf>) {
    HELPER.with(|h| *h.borrow_mut() = p);
}
pub(crate) fn drop_all() {
    let v = RUNNING.with(|r| std::mem::take(&mut *r.borrow_mut()));
    for (fd, h) in v {
        glib::remove_fd(fd);
        h.0.borrow_mut().stdin.take();
    }
}
impl Helper {
    /// Girdiyi kapatır; yardımcı beklediği yanıtı alamayınca çıkar.
    pub fn close(&self) {
        self.0.borrow_mut().stdin.take();
    }
    /// Yardımcıyı başlatır. `line` her çıktı satırında, sonda bir kez `None` ile çağrılır.
    pub fn spawn(parent: Option<&Widget>, args: &[&str], line: impl Fn(&Helper, Option<&str>) + 'static) -> Option<Helper> {
        let bin = HELPER.with(|h| h.borrow().clone())?;
        let xid = parent.and_then(|p| p.root()).map_or(0, |r| Window::from_widget(r).xid());
        let mut child = match Command::new(&bin).arg(args[0]).arg(xid.to_string()).args(&args[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ReadAir: {} başlatılamadı: {e}", bin.display());
                return None;
            }
        };
        let out = child.stdout.take()?;
        let fd = out.as_raw_fd();
        let h = Helper(Rc::new(RefCell::new(Proc { stdin: child.stdin.take(), child })));
        RUNNING.with(|r| r.borrow_mut().insert(fd, h.clone()));
        let buf = RefCell::new(Vec::new());
        let me = h.clone();
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
        let out = RefCell::new(out);
        glib::add_fd(
            fd,
            Rc::new(move || {
                let mut tmp = [0u8; 4096];
                let mut end = false;
                loop {
                    match out.borrow_mut().read(&mut tmp) {
                        Ok(0) => {
                            end = true;
                            break;
                        }
                        Ok(n) => buf.borrow_mut().extend_from_slice(&tmp[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            end = true;
                            break;
                        }
                    }
                }
                loop {
                    let l = {
                        let mut b = buf.borrow_mut();
                        let Some(i) = b.iter().position(|c| *c == b'\n') else { break };
                        let l: Vec<u8> = b.drain(..=i).collect();
                        String::from_utf8_lossy(&l[..i]).to_string()
                    };
                    line(&me, Some(&l));
                }
                if end {
                    glib::remove_fd(fd);
                    let h = RUNNING.with(|r| r.borrow_mut().remove(&fd));
                    if let Some(h) = h {
                        let _ = h.0.borrow_mut().child.wait();
                    }
                    line(&me, None);
                }
            }),
        );
        Some(h)
    }
    pub fn send(&self, l: &str) {
        if let Some(i) = self.0.borrow_mut().stdin.as_mut() {
            let _ = i.write_all(l.as_bytes()).and_then(|_| i.write_all(b"\n")).and_then(|_| i.flush());
        }
    }
}
/// Dosya yolundaki satır sonu ve ters bölü kaçışları.
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}
pub fn unescape(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => o.push('\n'),
                Some(c) => o.push(c),
                None => {}
            },
            c => o.push(c),
        }
    }
    o
}
/// Renk seçici; seçilirse `done` çağrılır.
pub(crate) fn choose_color(root: Option<&Widget>, c: &RGBA, done: impl Fn(RGBA) + 'static) {
    Helper::spawn(root, &["renk", &c.to_str()], move |_, l| {
        if let Some(c) = l.and_then(|l| RGBA::parse(l).ok()) {
            done(c);
        }
    });
}

#[derive(Clone, Default)]
pub struct FileFilter(Rc<RefCell<(String, Vec<String>)>>);
impl FileFilter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_name(&self, n: Option<&str>) {
        self.0.borrow_mut().0 = n.unwrap_or("").into();
    }
    pub fn add_suffix(&self, s: &str) {
        self.0.borrow_mut().1.push(s.into());
    }
}
#[derive(Clone, Default)]
pub struct FileDialog(Rc<RefCell<FileOpts>>);
#[derive(Clone, Default)]
struct FileOpts {
    title: String,
    filters: Vec<FileFilter>,
    folder: Option<PathBuf>,
    name: Option<String>,
}
pub struct FileDialogBuilder(FileOpts);
impl FileDialogBuilder {
    pub fn title(mut self, t: &str) -> Self {
        self.0.title = t.into();
        self
    }
    pub fn modal(self, _on: bool) -> Self {
        self
    }
    pub fn filters(mut self, f: &[FileFilter]) -> Self {
        self.0.filters = f.to_vec();
        self
    }
    pub fn initial_folder(mut self, f: &File) -> Self {
        self.0.folder = f.path();
        self
    }
    pub fn initial_name(mut self, n: &str) -> Self {
        self.0.name = Some(n.into());
        self
    }
    pub fn build(self) -> FileDialog {
        FileDialog(Rc::new(RefCell::new(self.0)))
    }
}
type Res<T> = Result<T, glib::Error>;
impl FileDialog {
    pub fn builder() -> FileDialogBuilder {
        FileDialogBuilder(FileOpts::default())
    }
    pub fn set_initial_folder(&self, f: Option<&File>) {
        self.0.borrow_mut().folder = f.and_then(|f| f.path());
    }
    fn run(&self, kind: &str, parent: Option<&Widget>, done: impl FnOnce(Res<Vec<File>>) + 'static) {
        let o = self.0.borrow().clone();
        let mut a: Vec<String> = vec![kind.into(), o.title.clone()];
        a.push(o.folder.map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        a.push(o.name.unwrap_or_default());
        for f in &o.filters {
            let f = f.0.borrow();
            a.push(format!("{}|{}", f.0, f.1.join(",")));
        }
        let (got, slot) = (RefCell::new(Vec::new()), RefCell::new(Some(done)));
        let r: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
        let slot = Rc::new(slot);
        let s2 = slot.clone();
        let ok = Helper::spawn(parent, &r, move |_, l| match l {
            Some(l) => got.borrow_mut().push(File::for_path(unescape(l))),
            None => {
                let v = std::mem::take(&mut *got.borrow_mut());
                let f = s2.borrow_mut().take();
                if let Some(f) = f {
                    f(if v.is_empty() { Err(glib::Error("vazgeçildi".into())) } else { Ok(v) });
                }
            }
        });
        if ok.is_none() {
            let f = slot.borrow_mut().take();
            if let Some(f) = f {
                f(Err(glib::Error("dosya seçici başlatılamadı".into())));
            }
        }
    }
    fn one(&self, kind: &str, p: Option<&impl Class>, done: impl FnOnce(Res<File>) + 'static) {
        self.run(kind, p.map(|p| p.as_ref()), move |r| done(r.map(|mut v| v.remove(0))));
    }
    pub fn open(&self, p: Option<&impl Class>, _c: Option<&Cancellable>, done: impl FnOnce(Res<File>) + 'static) {
        self.one("ac", p, done);
    }
    pub fn save(&self, p: Option<&impl Class>, _c: Option<&Cancellable>, done: impl FnOnce(Res<File>) + 'static) {
        self.one("kaydet", p, done);
    }
    pub fn select_folder(&self, p: Option<&impl Class>, _c: Option<&Cancellable>, done: impl FnOnce(Res<File>) + 'static) {
        self.one("klasor", p, done);
    }
    pub fn open_multiple(&self, p: Option<&impl Class>, _c: Option<&Cancellable>, done: impl FnOnce(Res<Vec<File>>) + 'static) {
        self.run("coklu", p.map(|p| p.as_ref()), done);
    }
}
fn detached(cmd: &str, args: &[&str]) {
    match Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        // Süreç bitince zombi kalmasın.
        Ok(mut c) => {
            std::thread::Builder::new().stack_size(64 * 1024).spawn(move || c.wait()).ok();
        }
        Err(e) => eprintln!("ReadAir: {cmd} çalıştırılamadı: {e}"),
    }
}
/// Bağlantıyı varsayılan uygulamada açar.
pub fn open_uri(uri: &str) {
    detached("xdg-open", &[uri]);
}
/// Dosya yöneticisinde dosyayı seçili gösterir; servis yoksa klasörü açar.
pub fn show_in_folder(p: &std::path::Path) {
    let uri = File::for_path(p).uri().replace('\'', "%27");
    let dir = p.parent().map(|d| d.to_path_buf());
    let work = move || {
        let ok = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1"])
            .args(["--method", "org.freedesktop.FileManager1.ShowItems", &format!("['{uri}']"), ""])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if let (false, Some(d)) = (ok, dir) {
            let _ = Command::new("xdg-open").arg(d).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    };
    std::thread::Builder::new().stack_size(128 * 1024).spawn(work).ok();
}
