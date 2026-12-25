//! Kenar çubuğu: temalı küçük resimler ve içindekiler.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::doc::TocEntry;
use crate::render::{Cmd, Renderer, TileKey, TileReq};

pub const THUMB_W: i32 = 112;
const THUMB_BUDGET: usize = 4 * 1024 * 1024;
/// İçindekilerde her düzeyin girintisi (ok + aralık).
const INDENT: i32 = 20;

/// Küçük resim widget'larının paylaştığı durum.
pub struct Shared {
    pub sizes: RefCell<Vec<(f32, f32)>>,
    pub thumbs: RefCell<HashMap<usize, (u64, gdk::Texture, usize)>>,
    /// Sayfa temasının renk dönüşümü; küçük resimler çizilirken uygulanır.
    pub tint: Cell<Option<gtk::Tint>>,
    pub bytes: Cell<usize>,
    pub page_bg: RefCell<gdk::RGBA>,
    pub shadow: RefCell<Option<gdk::RGBA>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            sizes: RefCell::new(Vec::new()),
            thumbs: RefCell::new(HashMap::new()),
            tint: Cell::new(None),
            bytes: Cell::new(0),
            page_bg: RefCell::new(gdk::RGBA::WHITE),
            shadow: RefCell::new(None),
        }
    }
}

impl Shared {
    fn aspect(&self, page: i32) -> f64 {
        let sizes = self.sizes.borrow();
        match usize::try_from(page).ok().and_then(|p| sizes.get(p)) {
            Some((w, h)) => (*h / w.max(1.0)).min(4.0) as f64,
            None => 1.414,
        }
    }
}

pub struct ThumbData {
    page: Cell<i32>,
    shared: Rc<Shared>,
}

impl gtk::Imp for ThumbData {
    fn measure(&self, _w: &gtk::Widget, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
        if orientation == gtk::Orientation::Horizontal {
            return (THUMB_W, THUMB_W);
        }
        let h = thumb_height(&self.shared, self.page.get());
        (h, h)
    }

    fn draw(&self, w: &gtk::Widget, s: &mut gtk::Snapshot) {
        let (ww, h) = (w.width() as f32, w.height() as f32);
        let r = graphene::Rect::new(0.0, 0.0, ww, h);
        let rr = gsk::RoundedRect::from_rect(r, 3.0);
        let shared = &self.shared;
        let shadow = shared.shadow.borrow().unwrap_or(gdk::RGBA::new(0.0, 0.0, 0.0, 0.25));
        s.append_outset_shadow(&rr, &shadow, 0.0, 1.0, 0.0, 4.0);
        s.push_rounded_clip(&rr);
        match usize::try_from(self.page.get()).ok().and_then(|p| shared.thumbs.borrow().get(&p).map(|t| t.1.clone())) {
            Some(tex) => {
                let tex = shared.tint.get().map_or(tex.clone(), |t| tex.tinted(t, Vec::new()));
                s.append_scaled_texture(&tex, gsk::ScalingFilter::Linear, &r);
            }
            None => s.append_color(&shared.page_bg.borrow(), &r),
        }
        s.pop();
    }
}

fn thumb_height(shared: &Shared, page: i32) -> i32 {
    (THUMB_W as f64 * shared.aspect(page)).round() as i32
}

gtk::widget_class!(ThumbView, ThumbData, gtk::Widget);

impl ThumbView {
    fn new(shared: Rc<Shared>) -> Self {
        ThumbView::from_widget(gtk::Widget::create(&["ThumbView", "Widget"], "thumb", Box::new(ThumbData { page: Cell::new(-1), shared }), vec![]))
    }

    fn set_page(&self, page: i32) {
        self.d().page.set(page);
        self.queue_resize();
        self.queue_draw();
    }
}

// --- içindekiler ağacı ---

/// İçindekiler satırı. Ağaç, belge sırasında düz liste olarak tutulur; alt başlıklar bir sonraki
/// satırlardır (`depth` daha büyük).
struct OutlineRow {
    title: String,
    page: i32,
    y: Option<f32>,
    depth: usize,
    /// Alt başlığı var mı?
    parent: bool,
    open: Cell<bool>,
}

/// Açık dallara göre görünen satırlar.
#[derive(Default)]
struct Outline {
    rows: RefCell<Vec<OutlineRow>>,
    shown: RefCell<Vec<usize>>,
}

impl Outline {
    fn set(&self, toc: &[TocEntry]) {
        let mut rows: Vec<OutlineRow> = Vec::with_capacity(toc.len());
        let mut stack: Vec<usize> = Vec::new();
        for (i, e) in toc.iter().enumerate() {
            while stack.last().is_some_and(|l| toc[*l].level >= e.level) {
                stack.pop();
            }
            if let Some(p) = stack.last() {
                rows[*p].parent = true;
            }
            let title = if e.title.is_empty() { "—".to_string() } else { e.title.clone() };
            rows.push(OutlineRow { title, page: e.page, y: e.y, depth: stack.len(), parent: false, open: Cell::new(false) });
            stack.push(i);
        }
        *self.rows.borrow_mut() = rows;
        self.refresh();
    }

    fn refresh(&self) {
        let rows = self.rows.borrow();
        let mut shown = Vec::new();
        // Kapalı bir dalın altındaki satırlar atlanır.
        let mut hidden: Option<usize> = None;
        for (i, r) in rows.iter().enumerate() {
            if hidden.is_some_and(|d| r.depth > d) {
                continue;
            }
            hidden = (!r.open.get()).then_some(r.depth);
            shown.push(i);
        }
        *self.shown.borrow_mut() = shown;
    }
}

pub struct SidebarInner {
    pub widget: adw::ToolbarView,
    stack: adw::ViewStack,
    title_stack: gtk::Stack,
    thumbs_button: gtk::ToggleButton,
    thumb_list: gtk::ListView,
    outline: Rc<Outline>,
    outline_list: gtk::ListView,
    shared: Rc<Shared>,
    renderer: RefCell<Option<Rc<Renderer>>>,
    gen: Cell<u64>,
    /// Satırı ekranda kurulu olan sayfalar.
    bound: RefCell<HashSet<usize>>,
    req_source: RefCell<Option<glib::SourceId>>,
    guard: Cell<bool>,
    on_page: RefCell<Vec<Rc<dyn Fn(usize)>>>,
    on_outline: RefCell<Vec<Rc<dyn Fn(usize, Option<f32>)>>>,
}

#[derive(Clone)]
pub struct Sidebar(pub Rc<SidebarInner>);

impl Sidebar {
    pub fn new() -> Sidebar {
        let shared = Rc::new(Shared::default());
        let stack = adw::ViewStack::new();

        // Küçük resimler. Satırlar kenar çubuğu kurulduktan sonra bağlanır.
        let hook: Rc<RefCell<std::rc::Weak<SidebarInner>>> = Rc::new(RefCell::new(std::rc::Weak::new()));
        let sh = shared.clone();
        let setup = move || -> gtk::Widget {
            let bx = gtk::Box::new(gtk::Orientation::Vertical, 6);
            bx.set_halign(gtk::Align::Center);
            let tv = ThumbView::new(sh.clone());
            tv.set_halign(gtk::Align::Center);
            let label = gtk::Label::new(None);
            for c in ["caption", "numeric", "thumb-label"] {
                label.add_css_class(c);
            }
            bx.append(&tv);
            bx.append(&label);
            bx.into()
        };
        let h = hook.clone();
        let bind = move |bx: &gtk::Widget, page: usize| {
            let tv = bx.first_child().and_downcast::<ThumbView>().unwrap();
            let label = bx.last_child().and_downcast::<gtk::Label>().unwrap();
            tv.set_page(page as i32);
            label.set_label(&(page + 1).to_string());
            let Some(inner) = h.borrow().upgrade() else { return };
            inner.bound.borrow_mut().insert(page);
            Sidebar(inner).queue_thumb_requests();
        };
        let h = hook.clone();
        let unbind = move |bx: &gtk::Widget, page: usize| {
            bx.first_child().and_downcast::<ThumbView>().unwrap().set_page(-1);
            if let Some(inner) = h.borrow().upgrade() {
                inner.bound.borrow_mut().remove(&page);
            }
        };
        let thumb_list = gtk::ListView::new(setup, bind, unbind, true);
        let sh = shared.clone();
        // Küçük resim + 6 px aralık + sayfa numarası.
        let label_h = {
            let l = gtk::Label::new(Some("0"));
            l.add_css_class("caption");
            move || l.measure(gtk::Orientation::Vertical, -1).1
        };
        thumb_list.set_heights(move |p| thumb_height(&sh, p as i32) + 6 + label_h());
        thumb_list.add_css_class("thumbnails");
        thumb_list.add_css_class("navigation-sidebar");
        let thumbs_sw = gtk::ScrolledWindow::builder()
            .child(&thumb_list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        stack.add_titled_with_icon(&thumbs_sw, Some("thumbs"), "Sayfalar", "view-grid-symbolic");

        // İçindekiler
        let outline = Rc::new(Outline::default());
        let slot: Rc<RefCell<gtk::WeakRef<gtk::ListView>>> = Rc::default();
        let (o, sl) = (outline.clone(), slot.clone());
        let setup = move || -> gtk::Widget {
            let expander = gtk::Box::tagged("treeexpander", gtk::Orientation::Horizontal);
            let arrow = gtk::Widget::part("expander");
            let click = gtk::GestureClick::builder().button(1).build();
            let (o, sl, a) = (o.clone(), sl.clone(), arrow.downgrade());
            click.connect_pressed(move |g, _, _, _| {
                let Some(i) = a.upgrade().and_then(|a| a.widget_name().parse::<usize>().ok()) else { return };
                let toggled = o.rows.borrow().get(i).filter(|r| r.parent).map(|r| r.open.set(!r.open.get())).is_some();
                if toggled {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    o.refresh();
                    if let Some(l) = sl.borrow().upgrade() {
                        l.set_count(o.shown.borrow().len());
                    }
                }
            });
            arrow.add_controller(click);
            arrow.set_valign(gtk::Align::Center);
            let title = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
            let num = gtk::Label::new(None);
            for c in ["dim-label", "numeric", "caption"] {
                num.add_css_class(c);
            }
            num.set_margin_start(4);
            expander.append(&arrow);
            expander.append(&title);
            expander.append(&num);
            expander.into()
        };
        let o = outline.clone();
        let bind = move |w: &gtk::Widget, pos: usize| {
            let Some(i) = o.shown.borrow().get(pos).copied() else { return };
            let rows = o.rows.borrow();
            let r = &rows[i];
            let arrow = w.first_child().unwrap();
            arrow.set_widget_name(&i.to_string());
            arrow.set_margin_start(r.depth as i32 * INDENT);
            arrow.set_opacity(if r.parent { 1.0 } else { 0.0 });
            arrow.set_checked_state(r.open.get());
            let title = arrow.next_sibling().and_downcast::<gtk::Label>().unwrap();
            title.set_label(&r.title);
            title.set_tooltip_text(Some(&r.title));
            let num = w.last_child().and_downcast::<gtk::Label>().unwrap();
            num.set_label(&if r.page >= 0 { (r.page + 1).to_string() } else { String::new() });
        };
        let outline_list = gtk::ListView::new(setup, bind, |_, _| {}, false);
        *slot.borrow_mut() = outline_list.downgrade();
        let row_h = gtk::Label::new(Some("X")).measure(gtk::Orientation::Vertical, -1).1;
        outline_list.set_heights(move |_| row_h);
        outline_list.add_css_class("navigation-sidebar");
        let outline_sw = gtk::ScrolledWindow::builder()
            .child(&outline_list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        stack.add_titled_with_icon(&outline_sw, Some("outline"), "İçindekiler", "view-list-bullet-symbolic");

        // Başlık: dar kenar çubuğunda yalnızca simgeli bağlı düğmeler.
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switcher.add_css_class("linked");
        switcher.set_halign(gtk::Align::Center);
        let thumbs_button = gtk::ToggleButton::builder().icon_name("view-grid-symbolic").tooltip_text("Sayfalar").active(true).build();
        let outline_button = gtk::ToggleButton::builder().icon_name("view-list-bullet-symbolic").tooltip_text("İçindekiler").group(&thumbs_button).build();
        switcher.append(&thumbs_button);
        switcher.append(&outline_button);
        let title_label = gtk::Label::new(Some("Sayfalar"));
        title_label.add_css_class("heading");
        let title_stack = gtk::Stack::new();
        title_stack.add_named(&switcher, Some("switcher"));
        title_stack.add_named(&title_label, Some("label"));

        let header = adw::HeaderBar::builder().title_widget(&title_stack).show_end_title_buttons(false).build();
        let widget = adw::ToolbarView::new();
        widget.add_top_bar(&header);
        widget.set_content(Some(&stack));

        let inner = Rc::new(SidebarInner {
            widget,
            stack: stack.clone(),
            title_stack,
            thumbs_button: thumbs_button.clone(),
            thumb_list: thumb_list.clone(),
            outline: outline.clone(),
            outline_list: outline_list.clone(),
            shared: shared.clone(),
            renderer: RefCell::new(None),
            gen: Cell::new(0),
            bound: RefCell::default(),
            req_source: RefCell::new(None),
            guard: Cell::new(false),
            on_page: RefCell::new(Vec::new()),
            on_outline: RefCell::new(Vec::new()),
        });
        let this = Sidebar(inner);

        for (button, name) in [(thumbs_button, "thumbs"), (outline_button, "outline")] {
            let stack = stack.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    stack.set_visible_child_name(name);
                }
            });
        }

        *hook.borrow_mut() = Rc::downgrade(&this.0);

        let weak = Rc::downgrade(&this.0);
        thumb_list.connect_selected(move |_, page| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.guard.get() {
                return;
            }
            let cbs: Vec<_> = inner.on_page.borrow().clone();
            for cb in cbs {
                cb(page);
            }
        });

        let weak = Rc::downgrade(&this.0);
        outline_list.connect_activate(move |_, pos| {
            let Some(inner) = weak.upgrade() else { return };
            let Some(i) = inner.outline.shown.borrow().get(pos).copied() else { return };
            let (page, y) = {
                let rows = inner.outline.rows.borrow();
                (rows[i].page, rows[i].y)
            };
            if page >= 0 {
                let cbs: Vec<_> = inner.on_outline.borrow().clone();
                for cb in cbs {
                    cb(page as usize, y);
                }
            }
        });
        let weak = Rc::downgrade(&this.0);
        this.0.thumb_list.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).queue_thumb_requests();
            }
        });
        let weak = Rc::downgrade(&this.0);
        this.0.thumb_list.connect_unmap(move |_| {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).clear_thumbs();
            }
        });
        this
    }

    pub fn widget(&self) -> &adw::ToolbarView {
        &self.0.widget
    }

    pub fn connect_page_activated(&self, f: impl Fn(usize) + 'static) {
        self.0.on_page.borrow_mut().push(Rc::new(f));
    }

    pub fn connect_outline_activated(&self, f: impl Fn(usize, Option<f32>) + 'static) {
        self.0.on_outline.borrow_mut().push(Rc::new(f));
    }

    pub fn set_renderer(&self, r: Rc<Renderer>) {
        *self.0.renderer.borrow_mut() = Some(r);
    }

    fn queue_thumb_requests(&self) {
        if self.0.req_source.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || {
            if let Some(inner) = weak.upgrade() {
                *inner.req_source.borrow_mut() = None;
                Sidebar(inner).send_thumb_requests();
            }
        });
        *self.0.req_source.borrow_mut() = Some(id);
    }

    fn send_thumb_requests(&self) {
        let inner = &self.0;
        if !inner.thumb_list.is_mapped() || inner.stack.visible_child_name().as_deref() != Some("thumbs") {
            return;
        }
        let Some(renderer) = inner.renderer.borrow().clone() else { return };
        let gen = inner.gen.get();
        let sf = inner.thumb_list.scale_factor().max(1) as f32;
        let sizes = inner.shared.sizes.borrow();
        let thumbs = inner.shared.thumbs.borrow();
        let mut pages: Vec<usize> = inner.bound.borrow().iter().copied().collect();
        pages.sort_unstable();
        let mut reqs = Vec::new();
        for page in pages {
            if thumbs.get(&page).map(|t| t.0 == gen).unwrap_or(false) {
                continue;
            }
            let Some((w, h)) = sizes.get(page) else { continue };
            let scale = THUMB_W as f32 * sf / w.max(1.0);
            let q = (scale * 1000.0).round() as u32;
            let s = q as f32 / 1000.0;
            // Çok uzun sayfalarda (Markdown) yalnızca üst kısım.
            let hh = (h * s).min(THUMB_W as f32 * sf * 4.0);
            let key = TileKey { gen, page, scale: q, rot: 0, tx: -1, ty: -1, thumb: true };
            reqs.push(TileReq { key, area: [0, 0, (w * s).ceil() as i32, hh.ceil() as i32], visible: false });
        }
        drop(sizes);
        drop(thumbs);
        if !reqs.is_empty() {
            renderer.send(Cmd::Thumbs(reqs));
        }
    }

    pub fn clear_thumbs(&self) {
        let inner = &self.0;
        if let Some(id) = inner.req_source.borrow_mut().take() {
            id.remove();
        }
        inner.shared.thumbs.borrow_mut().clear();
        inner.shared.bytes.set(0);
        if let Some(renderer) = inner.renderer.borrow().clone() {
            renderer.send(Cmd::Thumbs(Vec::new()));
        }
    }

    /// Belge kapatıldığında küçük resimleri, sayfa listesini ve içindekileri boşaltır.
    pub fn clear(&self) {
        let inner = &self.0;
        self.clear_thumbs();
        inner.gen.set(0);
        inner.shared.sizes.borrow_mut().clear();
        inner.guard.set(true);
        inner.thumb_list.set_count(0);
        inner.guard.set(false);
        inner.outline.set(&[]);
        inner.outline_list.set_count(0);
    }

    pub fn refresh_thumbs(&self) {
        if self.0.thumb_list.is_mapped() {
            self.queue_thumb_requests();
        }
    }

    pub fn on_thumb(&self, key: TileKey, tex: gdk::Texture, bytes: usize) {
        let inner = &self.0;
        if key.gen != inner.gen.get() || !inner.thumb_list.is_mapped() {
            return;
        }
        {
            let mut thumbs = inner.shared.thumbs.borrow_mut();
            if let Some(old) = thumbs.insert(key.page, (key.gen, tex, bytes)) {
                inner.shared.bytes.set(inner.shared.bytes.get() - old.2);
            }
            inner.shared.bytes.set(inner.shared.bytes.get() + bytes);
            if inner.shared.bytes.get() > THUMB_BUDGET {
                let keep: Vec<usize> = inner.bound.borrow().iter().copied().collect();
                let victims: Vec<usize> = thumbs.keys().filter(|p| !keep.contains(p)).copied().collect();
                for p in victims {
                    if inner.shared.bytes.get() <= THUMB_BUDGET {
                        break;
                    }
                    if let Some(t) = thumbs.remove(&p) {
                        inner.shared.bytes.set(inner.shared.bytes.get() - t.2);
                    }
                }
            }
        }
        self.redraw_thumbs();
    }

    /// Görünen satırların küçük resimlerini yeniden çizer.
    fn redraw_thumbs(&self) {
        for (_, bx) in self.0.thumb_list.bound() {
            if let Some(tv) = bx.first_child() {
                tv.queue_draw();
            }
        }
    }

    pub fn set_current(&self, page: usize) {
        let inner = &self.0;
        if page >= inner.thumb_list.count() || inner.thumb_list.selected() == Some(page) {
            return;
        }
        inner.guard.set(true);
        inner.thumb_list.set_selected(Some(page));
        inner.guard.set(false);
        if inner.widget.is_mapped() {
            inner.thumb_list.scroll_to(page);
        }
    }

    fn set_outline(&self, toc: &[TocEntry]) {
        let inner = &self.0;
        inner.outline.set(toc);
        let has = !toc.is_empty();
        inner.title_stack.set_visible_child_name(if has { "switcher" } else { "label" });
        if !has {
            inner.thumbs_button.set_active(true);
            inner.stack.set_visible_child_name("thumbs");
        }
        if has && toc.len() <= 40 {
            inner.outline.rows.borrow().iter().filter(|r| r.depth == 0).for_each(|r| r.open.set(true));
            inner.outline.refresh();
        }
        inner.outline_list.set_count(inner.outline.shown.borrow().len());
    }

    /// Belge açıldığında ya da yeniden yüklendiğinde.
    pub fn set_document(&self, gen: u64, sizes: &[(f32, f32)], toc: &[TocEntry], show_thumbs: bool, keep: bool) {
        let inner = &self.0;
        inner.gen.set(gen);
        *inner.shared.sizes.borrow_mut() = sizes.to_vec();
        if !keep {
            inner.shared.thumbs.borrow_mut().clear();
            inner.shared.bytes.set(0);
        }
        inner.guard.set(true);
        let n = if show_thumbs { sizes.len() } else { 0 };
        if inner.thumb_list.count() != n {
            inner.thumb_list.set_count(n);
        } else {
            // Yeniden yüklenen belgede sayfa boyutları değişmiş olabilir.
            inner.thumb_list.resized();
        }
        inner.guard.set(false);
        self.set_outline(toc);
        if let Some(label) = inner.title_stack.child_by_name("label").and_downcast::<gtk::Label>() {
            label.set_label(if show_thumbs { "Sayfalar" } else { "İçindekiler" });
        }
        if !show_thumbs && !toc.is_empty() {
            // Tek uzun sayfada küçük resim anlamsız: doğrudan içindekiler.
            inner.title_stack.set_visible_child_name("label");
            inner.stack.set_visible_child_name("outline");
        }
        self.queue_thumb_requests();
    }

    pub fn set_theme(&self, tint: Option<gtk::Tint>, page_bg: gdk::RGBA, shadow: gdk::RGBA) {
        let shared = &self.0.shared;
        shared.tint.set(tint);
        *shared.page_bg.borrow_mut() = page_bg;
        *shared.shadow.borrow_mut() = Some(shadow);
        self.redraw_thumbs();
    }
}
