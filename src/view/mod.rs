//! PdfView: sanal yerleşimli, karo tabanlı, sürekli kaydırmalı sayfa görüntüleyici.
//!
//! Yalnızca görünen sayfa karoları istenir ve çizilir. Tema, sayfalar çizilirken GPU
//! renk matrisiyle uygulanır; arama ve seçim katmanları matristen sonra çizildiği
//! için renkleri her temada aynı kalır.

pub mod geom;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use serde_json::{json, Map, Value};

use crate::doc::{Layout, PageInfo};
use crate::render::{Cmd, Renderer, TileKey, TileReq};
use geom::{rot_point, rot_rect, unrot_point};

pub const MARGIN: f64 = 20.0;
pub const GAP: f64 = 16.0;
const RADIUS: f32 = 3.0;
/// Görünür alanın dışında da çizime katılan pay (gölge, köşe).
const EDGE: f64 = 32.0;
const TILE: i32 = 512;
const TILE_BUDGET: usize = 12 * 1024 * 1024;
const INFO_BUDGET: usize = 24;
const FIRST_WAIT: std::time::Duration = std::time::Duration::from_millis(45);
const BASE_WIDTH: f64 = 360.0;
const MIN_ZOOM: f64 = 0.1;
const MAX_ZOOM: f64 = 10.0;
pub const PT_TO_PX: f64 = 96.0 / 72.0;
const ZOOM_STEP: f64 = 1.2;
/// Yakınlaştırma bu kadar (ms) durunca net karolar istenir.
const ZOOM_SETTLE: u64 = 90;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZoomMode {
    /// Açılış boyutu: %100, pencereye sığmıyorsa genişliğe sığacak kadar küçültülür.
    Natural,
    FitWidth,
    FitPage,
    Free,
}

impl ZoomMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ZoomMode::Natural => "natural",
            ZoomMode::FitWidth => "fit-width",
            ZoomMode::FitPage => "fit-page",
            ZoomMode::Free => "free",
        }
    }

    pub fn parse(s: &str) -> ZoomMode {
        match s {
            "natural" => ZoomMode::Natural,
            "fit-page" => ZoomMode::FitPage,
            "free" => ZoomMode::Free,
            _ => ZoomMode::FitWidth,
        }
    }
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> gdk::RGBA {
    gdk::RGBA::new(r, g, b, a)
}

fn white() -> gdk::RGBA {
    rgba(1.0, 1.0, 1.0, 1.0)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> graphene::Rect {
    graphene::Rect::new(x as f32, y as f32, w as f32, h as f32)
}

fn rounded(r: &graphene::Rect, radius: f32) -> gsk::RoundedRect {
    gsk::RoundedRect::from_rect(*r, radius)
}

struct CachedTile {
    tex: gdk::Texture,
    area: [i32; 4],
    used: u64,
    bytes: usize,
}

struct Anim {
    start: f64,
    target: f64,
    t0: Instant,
    dur: f64,
}

pub struct State {
    renderer: Option<Rc<Renderer>>,
    gen: u64,
    sizes: Vec<(f64, f64)>,
    layout_kind: Layout,
    rotation: i32,
    zoom_mode: ZoomMode,
    zoom: f64,
    max_w: f64,
    max_h: f64,
    ys: Vec<f64>,
    pws: Vec<f64>,
    phs: Vec<f64>,
    content_w: f64,
    content_h: f64,
    layout_size: (i32, i32),
    tiles: HashMap<TileKey, CachedTile>,
    tile_bytes: usize,
    /// Yeni açılan belgenin ilk görüntüsü için beklenen net karolar.
    first_want: std::collections::HashSet<TileKey>,
    use_counter: u64,
    info: HashMap<usize, PageInfo>,
    /// Sayfa temasının renk dönüşümü; karolar özgün renkte durur, çizilirken çevrilir.
    tint: Option<gtk::Tint>,
    /// Sayfalardaki resimler (pt) özgün renkte kalsın.
    keep_images: bool,
    images: HashMap<usize, Vec<[f32; 4]>>,
    page_bg: gdk::RGBA,
    brightness: f32,
    bg: gdk::RGBA,
    shadow: gdk::RGBA,
    hits: HashMap<usize, Vec<[f32; 4]>>,
    hit_order: Vec<(usize, usize)>,
    cur_hit: Option<usize>,
    sel: Option<((usize, usize), (usize, usize))>,
    sel_rects: HashMap<usize, Vec<[f32; 4]>>,
    current_page: Option<usize>,
    req_source: Option<glib::SourceId>,
    req_delayed: bool,
    last_want: Vec<TileKey>,
    pending_restore: Option<Map<String, Value>>,
    history: Vec<(usize, f64)>,
    future: Vec<(usize, f64)>,
    anim: Option<Anim>,
    tick: Option<gtk::TickCallbackId>,
    pointer: (f64, f64),
    /// Son "etkinlik" (alt çubuğu gösteren hareket) bildirilen imleç konumu.
    activity_at: Option<(f64, f64)>,
    cursor: Option<&'static str>,
    n_press: i32,
    dragging: bool,
    /// Metin olmayan yerden başlayan sürükleme: sayfa el ile kaydırılıyor; son sürükleme ofseti.
    panning: Option<(f64, f64)>,
    drag_start: (f64, f64),
    sel_anchor: Option<(usize, usize)>,
    autoscroll: Option<glib::SourceId>,
    autoscroll_speed: f64,
    /// Orta tuşla açılan tarayıcı tarzı kaydırma.
    middle: Option<MiddleScroll>,
    /// Dokunmatik yüzey sürekli kaydırması: ölü bölge ve duraklama sonrası yeniden kilitleme.
    touchpad_scroll: TouchpadScroll,
    pinch_zoom0: f64,
}

/// Tarayıcı tarzı orta tuş kaydırması: imleç çapadan ne kadar uzaksa o yöne o kadar hızlı kayar.
struct MiddleScroll {
    anchor: (f64, f64),
    /// Orta tuş hâlâ basılı (basılı tutup sürükleme kipi olabilir).
    pressed: bool,
    /// Basılıyken çapadan uzaklaşıldı: tuş bırakılınca kip kapanır.
    moved: bool,
    last_frame: Option<i64>,
    tick: Option<gtk::TickCallbackId>,
}

/// Çapa çevresinde kaydırmanın başlamadığı ölü bölge (px).
const MIDDLE_DEAD: f64 = 12.0;
/// Alt çubuğu göstermek için imlecin en az bu kadar (px) hareket etmesi gerekir.
const ACTIVITY_MOVE: f64 = 4.0;
/// Dokunmatik yüzey kaydırma ölçeği: birim (≈ 15 libinput px) başına ekran pikseli (15 × 1.6).
const TOUCHPAD_SCALE: f64 = 24.0;
/// Dokunmatik yüzey kaydırmasının başlaması için gereken en küçük hareket (ekran px).
/// Parmak dinlenirken veya parmak kaldırılırken oluşan mikro titreşimleri emer.
const TOUCHPAD_DEADZONE: f64 = 6.0;
/// Dokunmatik yüzeyde bu süre boyunca hareket gelmezse ölü bölge yeniden kurulur;
/// böylece sayfayı durdurup eli çekerken oluşan küçük kaymalar sayfayı oynatmaz.
const TOUCHPAD_REARM: Duration = Duration::from_millis(90);

#[derive(Default)]
struct TouchpadScroll {
    unlocked: bool,
    acc_x: f64,
    acc_y: f64,
    last_at: Option<Instant>,
}

impl TouchpadScroll {
    fn reset(&mut self) {
        self.unlocked = false;
        self.acc_x = 0.0;
        self.acc_y = 0.0;
        self.last_at = None;
    }

    fn step(&mut self, px: f64, py: f64, now: Instant) -> (f64, f64) {
        if self.last_at.is_some_and(|t| now.saturating_duration_since(t) >= TOUCHPAD_REARM) {
            self.unlocked = false;
            self.acc_x = 0.0;
            self.acc_y = 0.0;
        }
        self.last_at = Some(now);
        if self.unlocked {
            return (px, py);
        }
        self.acc_x += px;
        self.acc_y += py;
        let dist = self.acc_x.hypot(self.acc_y);
        if dist < TOUCHPAD_DEADZONE {
            return (0.0, 0.0);
        }
        self.unlocked = true;
        // Ölü bölge eşiği aşıldığında sıçrama yapmadan 0'dan yumuşak başla.
        let keep = (dist - TOUCHPAD_DEADZONE) / dist;
        let out = (self.acc_x * keep, self.acc_y * keep);
        self.acc_x = 0.0;
        self.acc_y = 0.0;
        out
    }
}

/// Çapaya uzaklığa göre hız (px/sn): yakında yavaş ve hassas, uzakta hızlı.
fn middle_speed(d: f64) -> f64 {
    let a = d.abs() - MIDDLE_DEAD;
    if a <= 0.0 {
        0.0
    } else {
        d.signum() * (a * 6.0 + a * a * 0.05).min(8000.0)
    }
}

impl Default for State {
    fn default() -> Self {
        State {
            renderer: None,
            gen: 0,
            sizes: Vec::new(),
            layout_kind: Layout::Paged,
            rotation: 0,
            zoom_mode: ZoomMode::Natural,
            zoom: 1.0,
            max_w: 1.0,
            max_h: 1.0,
            ys: Vec::new(),
            pws: Vec::new(),
            phs: Vec::new(),
            content_w: 0.0,
            content_h: 0.0,
            layout_size: (-1, -1),
            tiles: HashMap::new(),
            tile_bytes: 0,
            first_want: Default::default(),
            use_counter: 0,
            info: HashMap::new(),
            tint: None,
            keep_images: false,
            images: HashMap::new(),
            page_bg: white(),
            brightness: 1.0,
            bg: rgba(0.9, 0.9, 0.9, 1.0),
            shadow: rgba(0.0, 0.0, 0.0, 0.2),
            hits: HashMap::new(),
            hit_order: Vec::new(),
            cur_hit: None,
            sel: None,
            sel_rects: HashMap::new(),
            current_page: None,
            req_source: None,
            req_delayed: false,
            last_want: Vec::new(),
            pending_restore: None,
            history: Vec::new(),
            future: Vec::new(),
            anim: None,
            tick: None,
            pointer: (0.0, 0.0),
            activity_at: None,
            cursor: None,
            n_press: 1,
            dragging: false,
            panning: None,
            drag_start: (0.0, 0.0),
            sel_anchor: None,
            autoscroll: None,
            autoscroll_speed: 0.0,
            middle: None,
            touchpad_scroll: TouchpadScroll::default(),
            pinch_zoom0: 1.0,
        }
    }
}

impl State {
    fn disp_size(&self, i: usize) -> (f64, f64) {
        let (w, h) = self.sizes[i];
        if self.rotation == 90 || self.rotation == 270 { (h, w) } else { (w, h) }
    }

    fn update_max_size(&mut self) {
        if self.sizes.is_empty() {
            self.max_w = 1.0;
            self.max_h = 1.0;
            return;
        }
        let (mut mw, mut mh) = (1.0f64, 1.0f64);
        for i in 0..self.sizes.len() {
            let (w, h) = self.disp_size(i);
            mw = mw.max(w);
            mh = mh.max(h);
        }
        self.max_w = mw;
        self.max_h = mh;
    }

    fn fit_zoom(&self, w: f64, h: f64) -> f64 {
        let aw = (w - 2.0 * MARGIN).max(50.0);
        let ah = (h - 2.0 * MARGIN).max(50.0);
        match self.zoom_mode {
            ZoomMode::Natural => (aw / self.max_w).min(PT_TO_PX),
            ZoomMode::FitPage if self.layout_kind == Layout::Paged => (aw / self.max_w).min(ah / self.max_h),
            _ => {
                let z = aw / self.max_w;
                // Tek uzun sayfa (Markdown): geniş pencerede yazı aşırı büyümesin.
                if self.layout_kind == Layout::Continuous { z.min(PT_TO_PX * 1.15) } else { z }
            }
        }
    }

    fn page_at(&self, cy: f64) -> usize {
        if self.ys.is_empty() {
            return 0;
        }
        let i = self.ys.partition_point(|y| *y <= cy);
        i.saturating_sub(1).min(self.ys.len() - 1)
    }

    fn page_x(&self, i: usize, width: f64) -> f64 {
        let inner = width.max(self.content_w);
        ((inner - self.pws[i]) / 2.0).floor()
    }
}

type Cb0 = Rc<dyn Fn()>;
type Cb1<T> = Rc<dyn Fn(T)>;

#[derive(Default)]
pub struct Callbacks {
    page_changed: RefCell<Vec<Cb1<usize>>>,
    zoom_changed: RefCell<Vec<Cb0>>,
    open_uri: RefCell<Vec<Cb1<String>>>,
    history_changed: RefCell<Vec<Cb0>>,
    activity: RefCell<Vec<Cb0>>,
}

#[derive(Default)]
pub struct ViewData {
    hadj: RefCell<Option<gtk::Adjustment>>,
    vadj: RefCell<Option<gtk::Adjustment>>,
    handlers: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
    st: RefCell<State>,
    cbs: Callbacks,
    /// Çizimin kullandığı kaydırma konumu (aygıt pikseli); ekrandaki görüntü bununla kayar.
    off: std::cell::Cell<(i64, i64)>,
}

impl gtk::Imp for ViewData {
    fn measure(&self, _w: &gtk::Widget, _o: gtk::Orientation, _for_size: i32) -> (i32, i32) {
        (0, 400)
    }

    fn allocate(&self, w: &gtk::Widget, width: i32, height: i32) {
        PdfView::from_widget(w.clone()).on_allocate(width, height);
    }

    fn draw(&self, w: &gtk::Widget, s: &mut gtk::Snapshot) {
        PdfView::from_widget(w.clone()).draw(s);
    }

    fn set_adjustments(&self, w: &gtk::Widget, h: &gtk::Adjustment, v: &gtk::Adjustment) -> bool {
        let view = PdfView::from_widget(w.clone());
        view.set_adjustment(false, Some(h.clone()));
        view.set_adjustment(true, Some(v.clone()));
        true
    }

    fn dispose(&self, _w: &gtk::Widget) {
        *self.st.borrow_mut() = State::default();
        for l in [&self.cbs.zoom_changed, &self.cbs.history_changed, &self.cbs.activity] {
            l.borrow_mut().clear();
        }
        self.cbs.page_changed.borrow_mut().clear();
        self.cbs.open_uri.borrow_mut().clear();
        for (a, id) in self.handlers.borrow_mut().drain(..) {
            a.disconnect(id);
        }
    }
}

gtk::widget_class!(PdfView, ViewData, gtk::Widget);

impl Default for PdfView {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfView {
    pub fn new() -> Self {
        let w = gtk::Widget::create(&["PdfView", "Widget"], "pdfview", Box::new(ViewData::default()), vec![]);
        w.set_focusable(true);
        w.set_overflow(gtk::Overflow::Hidden);
        let v = PdfView::from_widget(w);
        v.setup_controllers();
        v
    }

    fn imp(&self) -> &ViewData {
        self.d()
    }

    fn st(&self) -> std::cell::RefMut<'_, State> {
        self.imp().st.borrow_mut()
    }

    fn hval(&self) -> f64 {
        self.imp().hadj.borrow().as_ref().map(|a| a.value()).unwrap_or(0.0)
    }

    fn vval(&self) -> f64 {
        self.imp().vadj.borrow().as_ref().map(|a| a.value()).unwrap_or(0.0)
    }

    pub fn vadj(&self) -> Option<gtk::Adjustment> {
        self.imp().vadj.borrow().clone()
    }

    fn hadj(&self) -> Option<gtk::Adjustment> {
        self.imp().hadj.borrow().clone()
    }

    // ------------------------------------------------------------------
    // Geri çağrılar
    // ------------------------------------------------------------------

    pub fn connect_page_changed(&self, f: impl Fn(usize) + 'static) {
        self.imp().cbs.page_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn connect_zoom_changed(&self, f: impl Fn() + 'static) {
        self.imp().cbs.zoom_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn connect_open_uri(&self, f: impl Fn(String) + 'static) {
        self.imp().cbs.open_uri.borrow_mut().push(Rc::new(f));
    }

    pub fn connect_history_changed(&self, f: impl Fn() + 'static) {
        self.imp().cbs.history_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn connect_activity(&self, f: impl Fn() + 'static) {
        self.imp().cbs.activity.borrow_mut().push(Rc::new(f));
    }

    fn emit_page_changed(&self, p: usize) {
        let cbs: Vec<_> = self.imp().cbs.page_changed.borrow().clone();
        for cb in cbs {
            cb(p);
        }
    }

    fn emit_zoom_changed(&self) {
        let cbs: Vec<_> = self.imp().cbs.zoom_changed.borrow().clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_history_changed(&self) {
        let cbs: Vec<_> = self.imp().cbs.history_changed.borrow().clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_activity(&self) {
        let cbs: Vec<_> = self.imp().cbs.activity.borrow().clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_open_uri(&self, uri: String) {
        let cbs: Vec<_> = self.imp().cbs.open_uri.borrow().clone();
        for cb in cbs {
            cb(uri.clone());
        }
    }

    // ------------------------------------------------------------------
    // Kaydırma ayarları
    // ------------------------------------------------------------------

    fn set_adjustment(&self, vertical: bool, adj: Option<gtk::Adjustment>) {
        let imp = self.imp();
        let slot = if vertical { &imp.vadj } else { &imp.hadj };
        if *slot.borrow() == adj {
            return;
        }
        if let Some(old) = slot.borrow().as_ref() {
            let mut handlers = imp.handlers.borrow_mut();
            if let Some(pos) = handlers.iter().position(|(a, _)| a == old) {
                let (a, id) = handlers.remove(pos);
                a.disconnect(id);
            }
        }
        if let Some(adj) = &adj {
            let this = self.downgrade();
            let id = adj.connect_value_changed(move |_| {
                if let Some(v) = this.upgrade() {
                    v.on_scrolled();
                }
            });
            imp.handlers.borrow_mut().push((adj.clone(), id));
        }
        *slot.borrow_mut() = adj;
        self.imp().off.set(self.device_offset());
        self.queue_draw();
        self.configure_adjustments();
    }

    fn configure_adjustments(&self) {
        let (w, h) = (self.width() as f64, self.height() as f64);
        let (cw, ch) = {
            let st = self.imp().st.borrow();
            (st.content_w, st.content_h)
        };
        if let Some(v) = self.vadj() {
            let upper = ch.max(h);
            v.configure(v.value().clamp(0.0, (upper - h).max(0.0)), 0.0, upper, 48.0, (h * 0.9).max(1.0), h);
        }
        if let Some(a) = self.hadj() {
            let upper = cw.max(w);
            a.configure(a.value().clamp(0.0, (upper - w).max(0.0)), 0.0, upper, 48.0, (w * 0.9).max(1.0), w);
        }
    }

    // ------------------------------------------------------------------
    // Belge
    // ------------------------------------------------------------------

    pub fn set_renderer(&self, renderer: Rc<Renderer>) {
        self.st().renderer = Some(renderer);
    }

    /// Yeni belge ya da yeniden yükleme (keep: eski karolar yeniden render edilene kadar
    /// gösterilmez ama konum korunur).
    pub fn set_document(&self, gen: u64, sizes: &[(f32, f32)], layout: Layout, restore: Option<Map<String, Value>>, keep: bool) {
        if !keep {
            self.stop_middle_scroll();
        }
        let anchor = if keep { self.doc_anchor(0.0, 0.0) } else { None };
        {
            let mut st = self.st();
            st.gen = gen;
            st.sizes = sizes.iter().map(|(w, h)| (*w as f64, *h as f64)).collect();
            st.layout_kind = layout;
            if !keep {
                st.rotation = 0;
                st.zoom_mode = ZoomMode::Natural;
                st.history.clear();
                st.future.clear();
                st.current_page = None;
                st.touchpad_scroll.reset();
            }
            st.tiles.clear();
            st.tile_bytes = 0;
            st.info.clear();
            st.images.clear();
            st.hits.clear();
            st.hit_order.clear();
            st.cur_hit = None;
            st.sel = None;
            st.sel_rects.clear();
            st.last_want.clear();
            if let Some(r) = &restore {
                st.rotation = r.get("rotation").and_then(|v| v.as_i64()).unwrap_or(0) as i32 % 360;
            }
            st.pending_restore = restore;
            st.update_max_size();
            st.layout_size = (-1, -1);
        }
        if self.width() > 0 {
            self.relayout();
            if self.st().pending_restore.is_some() {
                self.apply_restore();
            } else if let Some(a) = anchor {
                self.restore_anchor(a, 0.0, 0.0);
            } else if !keep {
                if let Some(v) = self.vadj() {
                    v.set_value(0.0);
                }
            }
        }
        self.update_current_page();
        self.queue_requests(0);
        self.queue_draw();
        self.emit_history_changed();
    }

    pub fn close_document(&self) {
        self.stop_middle_scroll();
        {
            let mut st = self.st();
            st.sizes.clear();
            st.tiles.clear();
            st.tile_bytes = 0;
            st.info.clear();
            st.images.clear();
            st.ys.clear();
            st.pws.clear();
            st.phs.clear();
            st.content_w = 0.0;
            st.content_h = 0.0;
            st.gen = 0;
            st.touchpad_scroll.reset();
        }
        self.configure_adjustments();
        self.queue_draw();
    }

    pub fn n_pages(&self) -> usize {
        self.imp().st.borrow().sizes.len()
    }

    pub fn layout_kind(&self) -> Layout {
        self.imp().st.borrow().layout_kind
    }

    pub fn current_page(&self) -> usize {
        self.imp().st.borrow().current_page.unwrap_or(0)
    }

    pub fn page_size(&self, page: usize) -> Option<(f64, f64)> {
        self.imp().st.borrow().sizes.get(page).copied()
    }

    // ------------------------------------------------------------------
    // Yerleşim
    // ------------------------------------------------------------------

    fn relayout(&self) {
        let (w, h) = (self.width() as f64, self.height() as f64);
        let zoom_changed;
        {
            let mut st = self.st();
            if st.sizes.is_empty() || w <= 0.0 {
                return;
            }
            let old = st.zoom;
            if st.zoom_mode != ZoomMode::Free {
                st.zoom = st.fit_zoom(w, h).clamp(MIN_ZOOM, MAX_ZOOM);
            }
            let z = st.zoom;
            let n = st.sizes.len();
            let (mut ys, mut pws, mut phs) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
            let mut y = MARGIN;
            let mut maxpw: f64 = 0.0;
            for i in 0..n {
                let (dw, dh) = st.disp_size(i);
                let (pw, ph) = ((dw * z).round().max(1.0), (dh * z).round().max(1.0));
                ys.push(y);
                pws.push(pw);
                phs.push(ph);
                y += ph + GAP;
                maxpw = maxpw.max(pw);
            }
            st.ys = ys;
            st.pws = pws;
            st.phs = phs;
            st.content_h = y - GAP + MARGIN;
            st.content_w = maxpw + 2.0 * MARGIN;
            st.layout_size = (w as i32, h as i32);
            zoom_changed = (old - z).abs() > 1e-9;
        }
        self.configure_adjustments();
        if zoom_changed {
            self.emit_zoom_changed();
        }
    }

    fn on_allocate(&self, width: i32, height: i32) {
        // Ekran ölçeği değişmiş olabilir.
        let off = self.device_offset();
        if self.imp().off.replace(off) != off {
            self.queue_draw();
        }
        let (has_doc, layout_size, has_ys) = {
            let st = self.imp().st.borrow();
            (!st.sizes.is_empty(), st.layout_size, !st.ys.is_empty())
        };
        if !has_doc {
            self.configure_adjustments();
            return;
        }
        if (width, height) != layout_size {
            let anchor = if has_ys && layout_size.0 > 0 { self.doc_anchor(width as f64 / 2.0, 0.0) } else { None };
            self.relayout();
            if self.st().pending_restore.is_some() {
                self.apply_restore();
            } else if let Some(a) = anchor {
                self.restore_anchor(a, width as f64 / 2.0, 0.0);
            }
            self.queue_requests(if anchor.is_some() { 120 } else { 0 });
        } else {
            self.configure_adjustments();
        }
    }

    fn visible_pages(&self) -> Vec<usize> {
        let st = self.imp().st.borrow();
        if st.ys.is_empty() {
            return Vec::new();
        }
        let (top, h) = (self.vval(), self.height() as f64);
        let mut i = st.page_at(top);
        if st.ys[i] + st.phs[i] < top && i + 1 < st.ys.len() {
            i += 1;
        }
        let mut out = Vec::new();
        while i < st.ys.len() && st.ys[i] < top + h {
            out.push(i);
            i += 1;
        }
        out
    }

    /// Sayfanın widget koordinatlarındaki dikdörtgeni.
    fn page_rect(&self, i: usize) -> (f64, f64, f64, f64) {
        let st = self.imp().st.borrow();
        (st.page_x(i, self.width() as f64) - self.hval(), st.ys[i] - self.vval(), st.pws[i], st.phs[i])
    }

    fn doc_anchor(&self, ax: f64, ay: f64) -> Option<(usize, f64, f64)> {
        let st = self.imp().st.borrow();
        if st.ys.is_empty() {
            return None;
        }
        let cy = self.vval() + ay;
        let i = st.page_at(cy);
        let fy = (cy - st.ys[i]) / st.phs[i];
        let fx = (self.hval() + ax - st.page_x(i, self.width() as f64)) / st.pws[i];
        Some((i, fx, fy))
    }

    fn restore_anchor(&self, anchor: (usize, f64, f64), ax: f64, ay: f64) {
        let (vy, vx) = {
            let st = self.imp().st.borrow();
            if st.ys.is_empty() {
                return;
            }
            let i = anchor.0.min(st.ys.len() - 1);
            (st.ys[i] + anchor.2 * st.phs[i] - ay, st.page_x(i, self.width() as f64) + anchor.1 * st.pws[i] - ax)
        };
        if let Some(v) = self.vadj() {
            v.set_value(vy);
        }
        if let Some(h) = self.hadj() {
            h.set_value(vx);
        }
    }

    // ------------------------------------------------------------------
    // Durum
    // ------------------------------------------------------------------

    /// Okuma ilerlemesi (0–1): kaydırma konumunun kaydırılabilir yüksekliğe oranı.
    /// Belgenin sonu görünüyorsa (ya da belge pencereye sığıyorsa) 1.
    pub fn progress(&self) -> Option<f64> {
        if self.imp().st.borrow().ys.is_empty() {
            return None;
        }
        let a = self.vadj()?;
        let range = a.upper() - a.lower() - a.page_size();
        Some(if range <= 0.5 { 1.0 } else { ((a.value() - a.lower()) / range).clamp(0.0, 1.0) })
    }

    pub fn state_map(&self) -> Option<Map<String, Value>> {
        let st = self.imp().st.borrow();
        if st.ys.is_empty() {
            return None;
        }
        let i = st.page_at(self.vval());
        let frac = (self.vval() - st.ys[i]) / st.phs[i];
        let mut m = Map::new();
        m.insert("page".into(), json!(i));
        m.insert("frac".into(), json!((frac * 10000.0).round() / 10000.0));
        if let Some(p) = self.progress() {
            m.insert("progress".into(), json!((p * 10000.0).round() / 10000.0));
        }
        m.insert("zoom_mode".into(), json!(st.zoom_mode.as_str()));
        m.insert("zoom".into(), json!((st.zoom * 10000.0).round() / 10000.0));
        m.insert("rotation".into(), json!(st.rotation));
        Some(m)
    }

    fn apply_restore(&self) {
        let Some(r) = self.st().pending_restore.take() else { return };
        {
            let mut st = self.st();
            // Her belge %100 açılır (kullanıcı isteği); kayıtlı yakınlaştırma yerine yalnızca konum geri gelir.
            st.zoom_mode = ZoomMode::Natural;
        }
        self.relayout();
        let target = {
            let st = self.imp().st.borrow();
            let n = st.sizes.len();
            let page = (r.get("page").and_then(|v| v.as_u64()).unwrap_or(0) as usize).min(n.saturating_sub(1));
            let frac = r.get("frac").and_then(|v| v.as_f64()).unwrap_or(0.0);
            st.ys[page] + frac * st.phs[page]
        };
        if let Some(v) = self.vadj() {
            v.set_value(target);
        }
        self.emit_zoom_changed();
    }

    // ------------------------------------------------------------------
    // Tema ve bellek yönetimi
    // ------------------------------------------------------------------

    pub fn set_theme(&self, tint: Option<gtk::Tint>, keep_images: bool, page_bg: gdk::RGBA) {
        {
            let mut st = self.st();
            st.tint = tint;
            st.keep_images = keep_images;
            st.page_bg = page_bg;
        }
        self.queue_draw();
    }

    /// Sekme arka plana geçince yüksek çözünürlüklü karoları bırakır;
    /// yalnızca görünen sayfanın düşük çözünürlüklü önizlemesi (~200 KB) kalır.
    pub fn trim_background(&self) {
        let vis: std::collections::HashSet<usize> = self.visible_pages().into_iter().collect();
        let mut st = self.st();
        if st.sizes.is_empty() {
            return;
        }
        let drop_keys: Vec<TileKey> = st
            .tiles
            .keys()
            .filter(|k| !(k.tx < 0 && vis.contains(&k.page)))
            .copied()
            .collect();
        for k in drop_keys {
            if let Some(t) = st.tiles.remove(&k) {
                st.tile_bytes -= t.bytes;
            }
        }
        st.last_want.clear();
        let sel_range = st.sel.map(Self::ordered).map(|((p0, _), (p1, _))| (p0, p1));
        st.info.retain(|&p, _| vis.contains(&p) || sel_range.is_some_and(|(a, b)| p >= a && p <= b));
    }

    /// Sekme yeniden öne geldiğinde görünür karoları ister.
    pub fn resume_foreground(&self) {
        if !self.imp().st.borrow().sizes.is_empty() {
            self.queue_requests(0);
            self.queue_draw();
        }
    }

    pub fn set_colors(&self, bg: gdk::RGBA, shadow: gdk::RGBA) {
        {
            let mut st = self.st();
            st.bg = bg;
            st.shadow = shadow;
        }
        self.queue_draw();
    }

    /// Okuma alanı parlaklığı (`0.25..=1.0`); karoları yeniden çizmeden anında uygulanır.
    pub fn set_brightness(&self, brightness: f32) {
        let b = brightness.clamp(crate::themes::MIN_BRIGHTNESS as f32, crate::themes::MAX_BRIGHTNESS as f32);
        let changed = {
            let mut st = self.st();
            let c = (st.brightness - b).abs() > 1e-4;
            st.brightness = b;
            c
        };
        if changed {
            self.queue_draw();
        }
    }

    // ------------------------------------------------------------------
    // Render istekleri
    // ------------------------------------------------------------------

    fn device_scale(&self) -> f64 {
        self.scale_factor() as f64
    }

    fn queue_requests(&self, delay: u64) {
        {
            let mut st = self.st();
            if let Some(id) = st.req_source.take() {
                if delay == 0 && st.req_delayed {
                    st.req_source = Some(id);
                    return; // zoom sürerken bekleyen gecikmeli isteği bozma
                }
                id.remove();
            }
            st.req_delayed = delay > 0;
        }
        let this = self.downgrade();
        let cb = move || {
            if let Some(v) = this.upgrade() {
                v.st().req_source = None;
                v.st().req_delayed = false;
                v.send_requests();
            }
        };
        let id = if delay > 0 {
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay), cb)
        } else {
            glib::idle_add_local_once(cb)
        };
        self.st().req_source = Some(id);
    }

    /// Bekleyen karo isteğini boş zamanı beklemeden gönderir (belge yeni açıldı). Karolar hemen gelirse
    /// boş sayfalı ara kare hiç çizilmez; gecikirse sayfa yeri `FIRST_WAIT` sonra görünür.
    pub fn flush_requests(&self) {
        let id = self.st().req_source.take();
        if let Some(id) = id {
            id.remove();
            self.st().req_delayed = false;
            self.send_requests();
            if !self.st().first_want.is_empty() {
                gtk::hold_frame(self.upcast_ref(), FIRST_WAIT);
            }
        }
    }

    fn quant(scale: f64) -> u32 {
        (scale * 1000.0).round().max(1.0) as u32
    }

    fn base_scale(w: f64, h: f64) -> f64 {
        (BASE_WIDTH / w).min((2_500_000.0 / (w * h)).sqrt())
    }

    /// Görünen bölgenin karolarını öncelik sırasıyla ister.
    fn send_requests(&self) {
        self.prune_stale();
        let vis = self.visible_pages();
        let (width, height) = (self.width() as f64, self.height() as f64);
        let (hv, vv) = self.drawn_offset();
        let dev = self.device_scale();
        let mut st = self.st();
        let Some(renderer) = st.renderer.clone() else { return };
        if vis.is_empty() || st.ys.is_empty() {
            return;
        }
        let target = Self::quant(st.zoom * dev);
        let s = target as f64 / 1000.0;
        let center = vv + height / 2.0;
        let mut order = vis.clone();
        order.sort_by(|a, b| {
            let da = (st.ys[*a] + st.phs[*a] / 2.0 - center).abs();
            let db = (st.ys[*b] + st.phs[*b] / 2.0 - center).abs();
            da.partial_cmp(&db).unwrap()
        });
        let n = st.sizes.len();
        let mut reqs: Vec<TileReq> = Vec::new();
        let (gen, rot) = (st.gen, st.rotation);

        // 1) Görünen sayfaların düşük çözünürlüklü önizlemesi (hızlı kaydırmada boşluk olmasın).
        let base_req = |st: &State, i: usize, visible: bool| -> Option<TileReq> {
            let (dw, dh) = st.disp_size(i);
            let bs = Self::quant(Self::base_scale(dw, dh));
            let key = TileKey { gen, page: i, scale: bs, rot, tx: -1, ty: -1, thumb: false };
            if st.tiles.contains_key(&key) {
                return None;
            }
            let sf = bs as f64 / 1000.0;
            Some(TileReq { key, area: [0, 0, (dw * sf).ceil() as i32, (dh * sf).ceil() as i32], visible })
        };
        // Belge yeni açılmışken net karolar öne alınır: ilk görüntü doğrudan keskin gelir.
        let fresh = st.tiles.is_empty();
        let previews: Vec<TileReq> = order.iter().filter_map(|&i| base_req(&st, i, !fresh)).collect();
        if !fresh {
            reqs.extend(previews.iter().cloned());
        }

        // 2) Görünen karolar (merkezden dışa), 3) ekranın biraz yukarısı/aşağısı.
        let tiles_for = |st: &State, i: usize, margin_y: f64| -> Vec<TileReq> {
            let Some((tx0, tx1, ty0, ty1, wd, hd, cx, cy)) = Self::tile_bounds(st, i, width, height, hv, vv, s, margin_y) else {
                return Vec::new();
            };
            let mut cells = Vec::new();
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    let mx = (tx * TILE + TILE / 2) as f64 - cx;
                    let my = (ty * TILE + TILE / 2) as f64 - cy;
                    cells.push((mx * mx + my * my, tx, ty));
                }
            }
            cells.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let mut out = Vec::new();
            for (_, tx, ty) in cells {
                let key = TileKey { gen, page: i, scale: target, rot, tx, ty, thumb: false };
                if st.tiles.contains_key(&key) {
                    continue;
                }
                let area = [tx * TILE, ty * TILE, ((tx + 1) * TILE).min(wd), ((ty + 1) * TILE).min(hd)];
                if area[2] > area[0] && area[3] > area[1] {
                    out.push(TileReq { key, area, visible: margin_y == 0.0 });
                }
            }
            out
        };
        for &i in &order {
            reqs.extend(tiles_for(&st, i, 0.0));
        }
        if fresh {
            st.first_want = reqs.iter().map(|r| r.key).collect();
            reqs.extend(previews);
        }
        let mut near: Vec<usize> = Vec::new();
        if let (Some(&first), Some(&last)) = (vis.first(), vis.last()) {
            for p in [last + 1, first.wrapping_sub(1), last + 2] {
                if p < n {
                    near.push(p);
                }
            }
        }
        for &i in &near {
            if let Some(r) = base_req(&st, i, false) {
                reqs.push(r);
            }
        }
        for &i in &order {
            let more: Vec<TileReq> = tiles_for(&st, i, height * 0.35);
            for r in more {
                if !reqs_contains(&reqs, &r.key) {
                    reqs.push(r);
                }
            }
        }

        // LRU'dan düşmüş görünür sayfaların metin/bağlantı bilgisini yeniden iste.
        let missing_info: Vec<usize> = order.iter().copied().filter(|p| !st.info.contains_key(p)).collect();

        let keys: Vec<TileKey> = reqs.iter().map(|r| r.key).collect();
        let send_tiles = keys != st.last_want;
        if send_tiles {
            st.last_want = keys;
        }
        drop(st);
        if send_tiles {
            renderer.send(Cmd::Tiles(reqs));
        }
        if !missing_info.is_empty() {
            renderer.send(Cmd::NeedInfo(missing_info));
        }
    }

    /// Render iş parçacığından gelen karo.
    pub fn on_tile(&self, key: TileKey, tex: gdk::Texture, bytes: usize) {
        let dev = self.device_scale();
        let (ox, oy) = self.imp().off.get();
        let (ox, oy) = (ox as f64 / dev, oy as f64 / dev);
        let place;
        {
            let mut st = self.st();
            if key.gen != st.gen || key.page >= st.sizes.len() || key.rot != st.rotation {
                return;
            }
            let w = tex.width();
            let h = tex.height();
            let area = if key.tx < 0 {
                [0, 0, w, h]
            } else {
                [key.tx * TILE, key.ty * TILE, key.tx * TILE + w, key.ty * TILE + h]
            };
            st.use_counter += 1;
            let used = st.use_counter;
            if let Some(old) = st.tiles.insert(key, CachedTile { tex, area, used, bytes }) {
                st.tile_bytes -= old.bytes;
            }
            st.tile_bytes += bytes;
            // Yalnız karonun ekrandaki yeri yeniden çizilir.
            place = if st.ys.is_empty() {
                None
            } else {
                let (dw, dh) = st.disp_size(key.page);
                let sf = key.scale as f64 / 1000.0;
                let (sx, sy) = (st.pws[key.page] / (dw * sf), st.phs[key.page] / (dh * sf));
                let x = st.page_x(key.page, self.width() as f64) - ox;
                let y = st.ys[key.page] - oy;
                let a = area.map(f64::from);
                Some((x + a[0] * sx - 1.0, y + a[1] * sy - 1.0, (a[2] - a[0]) * sx + 2.0, (a[3] - a[1]) * sy + 2.0))
            };
            if st.first_want.remove(&key) && st.first_want.is_empty() {
                gtk::release_frame(self.upcast_ref());
            }
        }
        self.prune_stale();
        self.evict();
        match place {
            Some((x, y, w, h)) => {
                let (x0, y0) = (x.max(0.0), y.max(0.0));
                let (x1, y1) = ((x + w).min(self.width() as f64), (y + h).min(self.height() as f64));
                if x1 > x0 && y1 > y0 {
                    self.queue_draw_area(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
                }
            }
            None => self.queue_draw(),
        }
    }

    /// Eski ölçekli karolar yalnız net karolar gelene kadar yedektir. Sayfa başına çizimde kullanılanlar
    /// (`fallbacks`) ve küçültmeye dönülürse kenarları dolduracak en geniş ölçek kalır, gerisi bırakılır:
    /// birikirlerse her karede üst üste yeniden ölçeklenip hem yakınlaştırmayı yavaşlatır hem bellekte dururlar.
    fn prune_stale(&self) {
        let vis = self.visible_pages();
        let (width, height) = (self.width() as f64, self.height() as f64);
        let (hv, vv) = self.drawn_offset();
        let dev = self.device_scale();
        let (renderer, dropped) = {
            let mut st = self.st();
            let target = Self::quant(st.zoom * dev);
            let (gen, rot) = (st.gen, st.rotation);
            if st.ys.is_empty() || !st.tiles.keys().any(|k| k.tx >= 0 && (k.scale != target || k.rot != rot)) {
                return;
            }
            let s = target as f64 / 1000.0;
            let mut keep: HashMap<usize, Vec<u32>> = HashMap::new();
            for &p in &vis {
                let Some((tx0, tx1, ty0, ty1, ..)) = Self::tile_bounds(&st, p, width, height, hv, vv, s, 0.0) else { continue };
                let sharp = (ty0..=ty1).all(|ty| {
                    (tx0..=tx1).all(|tx| st.tiles.contains_key(&TileKey { gen, page: p, scale: target, rot, tx, ty, thumb: false }))
                });
                if !sharp {
                    keep.insert(p, Self::fallbacks(&st, p, target, Self::visible_part(&st, p, width, height, hv, vv)).0);
                }
            }
            if let (Some(&a), Some(&b)) = (vis.first(), vis.last()) {
                for p in a.saturating_sub(1)..=(b + 1).min(st.sizes.len() - 1) {
                    let (dw, dh) = st.disp_size(p);
                    let area = Self::scale_areas(&st, p, [0.0, 0.0, dw, dh]);
                    let sharp = area.get(&target).copied().unwrap_or(0.0);
                    let wide = area.iter().filter(|(k, _)| **k != target).max_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)));
                    if let Some((scale, _)) = wide.filter(|(_, a)| **a > sharp) {
                        keep.entry(p).or_default().push(*scale);
                    }
                }
            }
            let dropped: Vec<TileKey> = st
                .tiles
                .keys()
                .filter(|k| k.tx >= 0 && (k.rot != rot || k.scale != target && !keep.get(&k.page).is_some_and(|v| v.contains(&k.scale))))
                .copied()
                .collect();
            for k in &dropped {
                if let Some(t) = st.tiles.remove(k) {
                    st.tile_bytes -= t.bytes;
                }
            }
            (st.renderer.clone(), dropped)
        };
        // Aynı ölçeğe hemen dönülürse yeniden çizilebilsinler.
        if let (Some(r), false) = (renderer, dropped.is_empty()) {
            r.send(Cmd::Forget(dropped));
        }
    }

    /// Sayfanın pencerede görünen parçası, görünen (döndürülmüş) sayfanın pt koordinatlarında.
    fn visible_part(st: &State, i: usize, width: f64, height: f64, hv: f64, vv: f64) -> [f64; 4] {
        let (dw, dh) = st.disp_size(i);
        let (px, py) = (st.page_x(i, width) - hv, st.ys[i] - vv);
        let (pw, ph) = (st.pws[i].max(1.0), st.phs[i].max(1.0));
        [(-px).max(0.0) * dw / pw, (-py).max(0.0) * dh / ph, (width - px).min(pw) * dw / pw, (height - py).min(ph) * dh / ph]
    }

    /// Sayfada her ölçeğin karolarının kapladığı alan (pt²), `part` ile sınırlı.
    fn scale_areas(st: &State, i: usize, part: [f64; 4]) -> HashMap<u32, f64> {
        let mut area: HashMap<u32, f64> = HashMap::new();
        for (k, t) in &st.tiles {
            if k.page == i && k.tx >= 0 && k.rot == st.rotation && k.gen == st.gen {
                let a = t.area.map(|v| v as f64 / k.scale_f() as f64);
                let on = (a[2].min(part[2]) - a[0].max(part[0])).max(0.0) * (a[3].min(part[3]) - a[1].max(part[1])).max(0.0);
                if on > 0.0 {
                    *area.entry(k.scale).or_default() += on;
                }
            }
        }
        area
    }

    /// Net karolar gelene kadar çizilecek eski ölçekler (alttan üste, en çok iki): görünen parçayı
    /// (`part`, pt) en çok kaplayan ve ondan daha keskin duran, güncel ölçeğe en yakın olan. İkinci
    /// değer: alttaki, parçanın tamamını kaplıyor.
    fn fallbacks(st: &State, i: usize, target: u32, part: [f64; 4]) -> (Vec<u32>, bool) {
        let total = (part[2] - part[0]).max(0.0) * (part[3] - part[1]).max(0.0);
        let mut area = Self::scale_areas(st, i, part);
        area.remove(&target);
        let far = |v: u32| (v as f64 / target as f64).ln().abs();
        let share = |a: f64| (a / total * 1000.0) as i64;
        let Some((&wide, &on)) = area.iter().max_by(|a, b| share(*a.1).cmp(&share(*b.1)).then(far(*b.0).total_cmp(&far(*a.0)))) else {
            return (Vec::new(), false);
        };
        let mut out = vec![wide];
        out.extend(area.keys().copied().filter(|s| far(*s) < far(wide)).min_by(|a, b| far(*a).total_cmp(&far(*b))));
        (out, on >= total * (1.0 - 1e-6))
    }

    /// Belirtilen sayfanın görünür (veya marjlı) karo aralığını `(tx0, tx1, ty0, ty1, wd, hd, cx, cy)` olarak verir.
    #[allow(clippy::too_many_arguments)]
    fn tile_bounds(
        st: &State,
        i: usize,
        width: f64,
        height: f64,
        hv: f64,
        vv: f64,
        s: f64,
        margin_y: f64,
    ) -> Option<(i32, i32, i32, i32, i32, i32, f64, f64)> {
        if i >= st.ys.len() || i >= st.pws.len() || st.pws[i] <= 0.0 || st.phs[i] <= 0.0 {
            return None;
        }
        let (dw, dh) = st.disp_size(i);
        let (px, py) = (st.page_x(i, width) - hv, st.ys[i] - vv);
        let (pw, ph) = (st.pws[i], st.phs[i]);
        let (wd, hd) = ((dw * s).ceil() as i32, (dh * s).ceil() as i32);
        let sx = (dw * s) / pw;
        let sy = (dh * s) / ph;
        let x0 = ((-px).max(0.0) * sx).floor() as i32;
        let x1 = (((width - px).min(pw)) * sx).ceil() as i32;
        let y0 = (((-py - margin_y).max(0.0)) * sy).floor() as i32;
        let y1 = (((height - py + margin_y).min(ph)) * sy).ceil() as i32;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (cx, cy) = ((width / 2.0 - px) * sx, (height / 2.0 - py) * sy);
        Some((x0 / TILE, (x1 - 1) / TILE, y0 / TILE, (y1 - 1) / TILE, wd, hd, cx, cy))
    }

    fn evict(&self) {
        let vis = self.visible_pages();
        let (width, height) = (self.width() as f64, self.height() as f64);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let (hv, vv) = self.drawn_offset();
        let dev = self.device_scale();
        let (renderer, evicted) = {
            let mut st = self.st();
            if st.tile_bytes <= TILE_BUDGET {
                return;
            }
            let target = Self::quant(st.zoom * dev);
            let s = target as f64 / 1000.0;
            let rot = st.rotation;
            // Görünen sayfaların ekrana düşen gerçek karo aralıkları (uzun Markdown sayfasında
            // ekran dışındaki karolar atılabilsin, ekrandakiler asla atılmasın).
            let vis_ranges: HashMap<usize, (i32, i32, i32, i32)> = vis
                .iter()
                .filter_map(|&p| {
                    Self::tile_bounds(&st, p, width, height, hv, vv, s, 0.0)
                        .map(|(tx0, tx1, ty0, ty1, _, _, _, _)| (p, (tx0, tx1, ty0, ty1)))
                })
                .collect();
            let vis_set: std::collections::HashSet<usize> = vis.into_iter().collect();
            // Önce eski ölçekli/döndürmeli, sonra en eski kullanılan ekran dışı karolar atılır.
            let mut items: Vec<(bool, u64, TileKey)> = st
                .tiles
                .iter()
                .map(|(k, t)| {
                    let cur_scale = k.rot == rot && (k.tx < 0 || k.scale == target);
                    (cur_scale, t.used, *k)
                })
                .collect();
            items.sort_unstable_by_key(|(cs, u, _)| (*cs, *u));
            let mut evicted = Vec::new();
            for (_, _, k) in items {
                if st.tile_bytes <= TILE_BUDGET {
                    break;
                }
                if k.rot == rot {
                    if k.tx < 0 && vis_set.contains(&k.page) {
                        continue;
                    }
                    if k.scale == target {
                        if let Some(&(tx0, tx1, ty0, ty1)) = vis_ranges.get(&k.page) {
                            if k.tx >= tx0 && k.tx <= tx1 && k.ty >= ty0 && k.ty <= ty1 {
                                continue;
                            }
                        }
                    }
                }
                if let Some(t) = st.tiles.remove(&k) {
                    st.tile_bytes -= t.bytes;
                    evicted.push(k);
                }
            }
            if !evicted.is_empty() {
                let evicted_set: std::collections::HashSet<TileKey> = evicted.iter().copied().collect();
                st.last_want.retain(|k| !evicted_set.contains(k));
            }
            (st.renderer.clone(), evicted)
        };
        if !evicted.is_empty() {
            if let Some(r) = renderer {
                r.send(Cmd::Forget(evicted));
            }
        }
    }

    pub fn on_pageinfo(&self, gen: u64, page: usize, info: PageInfo) {
        let vis = self.visible_pages();
        let mut redraw = false;
        {
            let mut st = self.st();
            if gen != st.gen {
                return;
            }
            if info.images.is_empty() {
                st.images.remove(&page);
            } else {
                st.images.insert(page, info.images.clone());
                redraw = st.keep_images;
            }
            st.info.insert(page, info);
            if st.info.len() > INFO_BUDGET {
                let cur = st.current_page.unwrap_or(page);
                let sel_range = st.sel.map(Self::ordered).map(|((p0, _), (p1, _))| (p0, p1));
                let mut victims: Vec<(usize, usize)> = st
                    .info
                    .keys()
                    .copied()
                    .filter(|&p| !vis.contains(&p) && !sel_range.is_some_and(|(a, b)| p >= a && p <= b))
                    .map(|p| (p.abs_diff(cur), p))
                    .collect();
                victims.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                for (_, p) in victims {
                    if st.info.len() <= INFO_BUDGET {
                        break;
                    }
                    st.info.remove(&p);
                }
            }
        }
        if redraw && vis.contains(&page) {
            self.queue_draw();
        }
    }

    // ------------------------------------------------------------------
    // Çizim
    // ------------------------------------------------------------------

    fn draw(&self, s: &mut gtk::Snapshot) {
        let (w, h) = (self.width() as f64, self.height() as f64);
        let dev = self.device_scale();
        let (ox, oy) = self.imp().off.get();
        let (ox, oy) = (ox as f64 / dev, oy as f64 / dev);
        let mut st = self.st();
        s.append_color(&st.bg, &rect(0.0, 0.0, w, h));
        if st.sizes.is_empty() || st.ys.is_empty() {
            return;
        }
        // Kenarı az dışarıda kalan sayfanın gölgesi görünür: kaydırılan görüntü ile yeni çizilen
        // şerit her konumda aynı pikselleri vermeli.
        let rects: Vec<(usize, graphene::Rect)> = (st.page_at(oy - EDGE)..st.ys.len())
            .take_while(|&i| st.ys[i] < oy + h + EDGE)
            .filter(|&i| st.ys[i] + st.phs[i] > oy - EDGE)
            .map(|i| (i, rect(st.page_x(i, w) - ox, st.ys[i] - oy, st.pws[i], st.phs[i])))
            .collect();
        // Çok uzun sayfalarda (Markdown) ara yüzeyler görünür alanla sınırlı kalsın.
        s.push_clip(&rect(0.0, 0.0, w, h));
        let visible_rects: Vec<(usize, graphene::Rect)> = rects
            .iter()
            .map(|(i, r)| {
                let top = (r.y() as f64).max(-EDGE);
                let bottom = ((r.y() + r.height()) as f64).min(h + EDGE);
                (*i, rect(r.x() as f64, top, r.width() as f64, (bottom - top).max(0.0)))
            })
            .collect();
        for (_, r) in &visible_rects {
            s.append_outset_shadow(&rounded(r, RADIUS), &st.shadow, 0.0, 1.0, 0.0, 8.0);
        }
        for ((i, r), (_, vr)) in rects.iter().zip(&visible_rects) {
            if vr.y() as f64 >= h || vr.y() + vr.height() <= 0.0 {
                continue;
            }
            s.push_rounded_clip(&rounded(r, RADIUS));
            s.push_clip(vr);
            Self::draw_page(&mut st, s, *i, r, vr, (w, h), dev);
            s.pop();
            s.pop();
        }

        let dark = crate::themes::luminance([st.page_bg.red(), st.page_bg.green(), st.page_bg.blue()]) < 0.5;
        let ink = if dark { rgba(1.0, 0.81, 0.36, 1.0) } else { rgba(0.68, 0.31, 0.0, 1.0) };
        // Sayfanın kendisi bir fotoğraf veya renkli bir kapak olabilir.
        let outline = if dark { rgba(0.10, 0.08, 0.04, 1.0) } else { rgba(1.0, 0.97, 0.88, 1.0) };
        // Küçültülen sayfada komşu sözcüğün harflerine taşma.
        let stroke = (st.zoom / PT_TO_PX * 2.0).round().clamp(1.0, 2.0) as f32;
        let hit_current = st.cur_hit.and_then(|c| st.hit_order.get(c).copied());
        for (i, r) in &rects {
            if let Some(hits) = st.hits.get(i) {
                for (j, hr) in hits.iter().enumerate() {
                    let cur = hit_current == Some((*i, j));
                    // Harflerin üstüne renk bindirme. Diğer sonuçların altını çiz,
                    // seçili sonucu renk dışında biçimle de ayır.
                    let hit = Self::to_widget(&st, *i, *hr, r, 0.0);
                    if hit.y() > h as f32 || hit.y() + hit.height() < 0.0 { continue; }
                    if cur {
                        // Dikey payı daraltmadan kenarları piksele oturt.
                        let pad = stroke - 1.0;
                        let x = hit.x().round() - pad;
                        let y = (hit.y() - 1.5).floor();
                        let right = (hit.x() + hit.width()).round() + pad;
                        let bottom = (hit.y() + hit.height() + 1.5).ceil();
                        let edge = rounded(&graphene::Rect::new(x, y, right - x, bottom - y), 2.0);
                        s.append_outset_shadow(&edge, &outline, 0.0, 0.0, stroke + 1.0, 0.0);
                        s.append_outset_shadow(&edge, &ink, 0.0, 0.0, stroke, 0.0);
                    } else {
                        let line = graphene::Rect::new(hit.x(), (hit.y() + hit.height()).round(), hit.width(), stroke);
                        s.append_color(&ink, &line);
                    }
                }
            }
            if let Some(sr) = st.sel_rects.get(i) {
                for x in sr {
                    Self::fill_round(s, &Self::to_widget(&st, *i, *x, r, 1.0), &rgba(0.21, 0.52, 0.89, 0.34));
                }
            }
        }
        if st.brightness < 0.999 {
            // Siyah yarı-saydam katman (OVER) her kanalı `brightness` ile çarpmaya eşdeğerdir;
            // tüm sayfa/resim/arka planı karo yeniden çizimi olmadan anında kısar.
            s.append_color(&rgba(0.0, 0.0, 0.0, 1.0 - st.brightness), &rect(0.0, 0.0, w, h));
        }
        if let Some(m) = &st.middle {
            let horizontal = self.hadj().map(|a| a.upper() - a.page_size() > 1.0).unwrap_or(false);
            Self::draw_middle_anchor(s, m.anchor, horizontal);
        }
        s.pop();
    }

    /// Orta tuş kaydırmasının çapası: koyu daire, kaydırılabilen yönlerde oklar, ortada nokta.
    fn draw_middle_anchor(s: &mut gtk::Snapshot, (ax, ay): (f64, f64), horizontal: bool) {
        let (ax, ay) = (ax as f32, ay as f32);
        let circle = gsk::PathBuilder::new();
        circle.add_circle(&graphene::Point::new(ax, ay), 15.0);
        let circle = circle.to_path();
        s.append_fill(&circle, gsk::FillRule::Winding, &rgba(0.1, 0.1, 0.1, 0.78));
        s.append_stroke(&circle, &gsk::Stroke::new(1.5), &rgba(1.0, 1.0, 1.0, 0.85));
        let arrows = gsk::PathBuilder::new();
        let mut dirs = vec![(0.0f32, -1.0f32), (0.0, 1.0)];
        if horizontal {
            dirs.extend([(-1.0, 0.0), (1.0, 0.0)]);
        }
        for (dx, dy) in dirs {
            // Uç merkezden 11 px, taban 6 px uzakta; taban genişliği 8 px.
            let (tx, ty) = (ax + dx * 11.0, ay + dy * 11.0);
            let (bx, by) = (ax + dx * 6.0, ay + dy * 6.0);
            let (px, py) = (-dy * 4.0, dx * 4.0);
            arrows.move_to(tx, ty);
            arrows.line_to(bx + px, by + py);
            arrows.line_to(bx - px, by - py);
            arrows.close();
        }
        arrows.add_circle(&graphene::Point::new(ax, ay), 1.8);
        s.append_fill(&arrows.to_path(), gsk::FillRule::Winding, &rgba(1.0, 1.0, 1.0, 0.95));
    }

    fn start_middle_scroll(&self, x: f64, y: f64) {
        self.stop_anim();
        self.grab_focus();
        let tick = self.add_tick_callback(|v, clock| {
            PdfView::from_widget(v.clone()).middle_scroll_step(clock.frame_time());
            glib::ControlFlow::Continue
        });
        {
            let mut st = self.st();
            st.pointer = (x, y);
            st.middle = Some(MiddleScroll { anchor: (x, y), pressed: true, moved: false, last_frame: None, tick: Some(tick) });
        }
        self.update_cursor();
        self.queue_draw();
    }

    /// Test: orta tuş kaydırmasını olay olmadan sürer (başsız ekranda kare saati ilerlemez).
    pub fn middle_scroll_for_tests(&self, cmd: &str, x: f64, y: f64, frames: u32) {
        match cmd {
            "start" => self.start_middle_scroll(x, y),
            "pointer" => {
                self.st().pointer = (x, y);
                self.update_cursor();
            }
            "run" => {
                for k in 0..=frames as i64 {
                    self.middle_scroll_step(k * 16_667);
                }
            }
            _ => self.stop_middle_scroll(),
        }
    }

    /// Sol tuşla (x, y)'den (dx, dy) kadar sürükler; ne olduğunu (seçim / kaydırma) yazar.
    pub fn drag_for_tests(&self, x: f64, y: f64, dx: f64, dy: f64) -> String {
        let before = (self.hadj().map(|a| a.value()).unwrap_or(0.0), self.vadj().map(|a| a.value()).unwrap_or(0.0));
        {
            let mut st = self.st();
            st.n_press = 1;
            st.dragging = false;
            st.panning = None;
            st.drag_start = (x, y);
            st.pointer = (x, y);
        }
        for k in 1..=10 {
            let f = k as f64 / 10.0;
            self.on_drag_update(dx * f, dy * f);
        }
        let cursor = self.imp().st.borrow().cursor.unwrap_or("-");
        let panned = self.imp().st.borrow().panning.is_some();
        self.on_drag_end();
        let after = (self.hadj().map(|a| a.value()).unwrap_or(0.0), self.vadj().map(|a| a.value()).unwrap_or(0.0));
        format!(
            "{} (imleç {cursor}), kayma ({:.0}, {:.0}), seçim {:?}",
            if panned { "el ile kaydırma" } else { "seçim" },
            after.0 - before.0,
            after.1 - before.1,
            self.selected_text().chars().take(40).collect::<String>()
        )
    }

    /// Görünür alanda bir kelime noktası, kelime arası boşluk ve metinsiz nokta bulur.
    pub fn probe_for_tests(&self) -> [Option<(f64, f64)>; 3] {
        let mut out = [None; 3];
        let (w, h) = (self.width() as f64, self.height() as f64);
        let mut y = 60.0;
        while y < h - 60.0 {
            let mut x = 20.0;
            while x < w - 220.0 {
                let word = self.word_at(x, y).is_some();
                let text = self.over_text(x, y);
                let slot = if word { 0 } else if text { 1 } else { 2 };
                if out[slot].is_none() && (slot != 1 || self.word_at(x - 6.0, y).is_some()) {
                    out[slot] = Some((x, y));
                }
                x += 2.0;
            }
            y += 3.0;
        }
        out
    }

    pub fn middle_scroll_state_for_tests(&self) -> String {
        let st = self.imp().st.borrow();
        match &st.middle {
            Some(m) => format!("açık, çapa ({:.0},{:.0}), imleç {}", m.anchor.0, m.anchor.1, st.cursor.unwrap_or("-")),
            None => "kapalı".into(),
        }
    }

    pub fn stop_middle_scroll(&self) {
        let Some(mut m) = self.st().middle.take() else { return };
        if let Some(t) = m.tick.take() {
            t.remove();
        }
        self.st().cursor = None;
        self.update_cursor();
        self.queue_draw();
    }

    fn middle_scroll_step(&self, now_us: i64) {
        let (dx, dy) = {
            let mut st = self.st();
            let p = st.pointer;
            let Some(m) = st.middle.as_mut() else { return };
            let dt = m.last_frame.map(|l| ((now_us - l) as f64 / 1e6).clamp(0.0, 0.1)).unwrap_or(0.0);
            m.last_frame = Some(now_us);
            (middle_speed(p.0 - m.anchor.0) * dt, middle_speed(p.1 - m.anchor.1) * dt)
        };
        if dx != 0.0 || dy != 0.0 {
            self.scroll_by(dx, dy);
        }
    }

    fn fill_round(s: &mut gtk::Snapshot, r: &graphene::Rect, color: &gdk::RGBA) {
        s.push_rounded_clip(&rounded(r, 2.0));
        s.append_color(color, r);
        s.pop();
    }

    fn draw_page(st: &mut State, s: &mut gtk::Snapshot, i: usize, r: &graphene::Rect, vr: &graphene::Rect, (width, height): (f64, f64), dev: f64) {
        s.append_color(&st.page_bg, r);
        let (dw, dh) = st.disp_size(i);
        let target = Self::quant(st.zoom * dev);
        let (rot, gen) = (st.rotation, st.gen);
        let (rx, ry, rw, rh) = (r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
        let (vx0, vy0) = (vr.x() as f64, vr.y() as f64);
        let (vx1, vy1) = (vx0 + vr.width() as f64, vy0 + vr.height() as f64);
        // Önce önizleme, sonra eski ölçekli karolar, en son güncel net karolar.
        let mut items: Vec<(u8, u32, TileKey)> = st
            .tiles
            .keys()
            .filter(|k| k.page == i && !k.thumb && k.rot == rot && k.gen == gen)
            .map(|k| {
                let layer = if k.tx < 0 {
                    1
                } else if k.scale == target {
                    3
                } else {
                    2
                };
                (layer, k.scale, *k)
            })
            .collect();
        // Güncel net karolar pencerede görünen alanı tamamen örtüyorsa altlarındaki yedekler çizilmez.
        // Sayfanın pencere dışına taşan kısmı sayılmaz: karoları istenmediği için hiç tamamlanmaz.
        let part = Self::visible_part(st, i, width, height, st.page_x(i, width) - rx, st.ys[i] - ry);
        let total = (part[2] - part[0]).max(0.0) * (part[3] - part[1]).max(0.0);
        let covered = Self::scale_areas(st, i, part).get(&target).copied().unwrap_or(0.0);
        let full = covered > 0.0 && covered >= total * (1.0 - 1e-6);
        // Eski ölçeklerin hepsi değil en çok ikisi yedek olur; önizleme onların kaplamadığı yeri doldurur.
        let (stale, filled) = if full { (Vec::new(), true) } else { Self::fallbacks(st, i, target, part) };
        items.retain(|(layer, scale, _)| *layer != 2 || stale.contains(scale));
        items.sort_unstable_by_key(|(layer, scale, _)| (*layer, stale.iter().position(|s| s == scale)));
        st.use_counter += 1;
        let used = st.use_counter;
        for (layer, scale, key) in items {
            let Some(t) = st.tiles.get_mut(&key) else { continue };
            let sf = scale as f64 / 1000.0;
            let (sx, sy) = (rw / (dw * sf), rh / (dh * sf));
            let mut x0 = rx + t.area[0] as f64 * sx;
            let mut y0 = ry + t.area[1] as f64 * sy;
            let mut x1 = rx + t.area[2] as f64 * sx;
            let mut y1 = ry + t.area[3] as f64 * sy;
            // Uzun sayfalarda ekran dışındaki karoları çizme ve `used` sayacını yenileme.
            if key.tx >= 0 && (x1 <= vx0 || x0 >= vx1 || y1 <= vy0 || y0 >= vy1) {
                continue;
            }
            if layer == 3 {
                // Komşu karolar ortak kenarı aynı biçimde yuvarlar: dikiş oluşmaz.
                x0 = (x0 * dev).round() / dev;
                y0 = (y0 * dev).round() / dev;
                x1 = (x1 * dev).round() / dev;
                y1 = (y1 * dev).round() / dev;
                t.used = used;
            } else if layer == 1 {
                t.used = used;
                if filled {
                    continue;
                }
            }
            let filter = if layer == 3 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Fast };
            let r = rect(x0, y0, x1 - x0, y1 - y0);
            match st.tint {
                None => s.append_scaled_texture(&t.tex, filter, &r),
                Some(tint) => {
                    let keep = st.images.get(&i).filter(|_| st.keep_images).map(|v| {
                        let (w, h) = st.sizes[i];
                        let page = mupdf::Rect { x0: 0.0, y0: 0.0, x1: w as f32, y1: h as f32 };
                        crate::doc::image_rects(v, page, key.scale_f(), rot, t.area)
                    });
                    s.append_scaled_texture(&t.tex.tinted(tint, keep.unwrap_or_default()), filter, &r);
                }
            }
        }
    }

    /// Sayfa koordinatındaki (pt) dikdörtgeni widget koordinatına çevirir.
    fn to_widget(st: &State, i: usize, prect: [f32; 4], r: &graphene::Rect, pad: f64) -> graphene::Rect {
        let (w, h) = st.sizes[i];
        let q = rot_rect(prect, w, h, st.rotation);
        let (dw, dh) = st.disp_size(i);
        let (sx, sy) = (r.width() as f64 / dw, r.height() as f64 / dh);
        rect(
            r.x() as f64 + q[0] * sx - pad,
            r.y() as f64 + q[1] * sy - pad,
            (q[2] - q[0]) * sx + 2.0 * pad,
            (q[3] - q[1]) * sy + 2.0 * pad,
        )
    }

    /// Widget noktası → (sayfa, px, py); sayfa dışındaysa None.
    fn widget_to_page(&self, x: f64, y: f64, clamp_page: bool) -> Option<(usize, f64, f64)> {
        let (vv, width) = (self.vval(), self.width() as f64);
        let hv = self.hval();
        let st = self.imp().st.borrow();
        if st.ys.is_empty() {
            return None;
        }
        let cy = vv + y;
        let mut i = st.page_at(cy);
        if clamp_page && i + 1 < st.ys.len() && cy > st.ys[i] + st.phs[i] && cy - (st.ys[i] + st.phs[i]) > GAP / 2.0 {
            i += 1;
        }
        let (px0, py0, pw, ph) = (st.page_x(i, width) - hv, st.ys[i] - vv, st.pws[i], st.phs[i]);
        let (dx, dy) = (x - px0, y - py0);
        if !clamp_page && !(0.0..=pw).contains(&dx) || !clamp_page && !(0.0..=ph).contains(&dy) {
            return None;
        }
        let (dw, dh) = st.disp_size(i);
        let (xx, yy) = (dx.clamp(0.0, pw) * dw / pw, dy.clamp(0.0, ph) * dh / ph);
        let (w, h) = st.sizes[i];
        let (px, py) = unrot_point(xx, yy, w, h, st.rotation);
        Some((i, px, py))
    }

    // ------------------------------------------------------------------
    // Kaydırma ve gezinme
    // ------------------------------------------------------------------

    fn device_offset(&self) -> (i64, i64) {
        let dev = self.device_scale();
        ((self.hval() * dev).round() as i64, (self.vval() * dev).round() as i64)
    }

    /// Çizimin kullandığı, aygıt pikseline oturmuş kaydırma; istenen karolar çizilen alanla tam örtüşür.
    fn drawn_offset(&self) -> (f64, f64) {
        let dev = self.device_scale();
        let (x, y) = self.device_offset();
        (x as f64 / dev, y as f64 / dev)
    }

    fn on_scrolled(&self) {
        let now = self.device_offset();
        let old = self.imp().off.replace(now);
        let lim = |v: i64| v.clamp(-1_000_000, 1_000_000) as i32;
        // Orta tuş kaydırmasının çapası yerinde durur.
        let anchor = self.imp().st.borrow().middle.as_ref().map(|m| rect(m.anchor.0 - 24.0, m.anchor.1 - 24.0, 48.0, 48.0));
        gtk::shift_content(self.upcast_ref(), lim(old.0 - now.0), lim(old.1 - now.1), anchor.as_slice());
        self.queue_requests(0);
        self.update_current_page();
    }

    fn update_current_page(&self) {
        let vis = self.visible_pages();
        if vis.is_empty() {
            return;
        }
        let (top, h) = (self.vval(), self.height() as f64);
        let upper = self.vadj().map(|a| a.upper()).unwrap_or(0.0);
        let best = {
            let st = self.imp().st.borrow();
            if top + h >= upper - 1.0 && top > 0.0 {
                *vis.last().unwrap()
            } else {
                *vis
                    .iter()
                    .max_by(|a, b| {
                        let shown = |i: usize| (st.ys[i] + st.phs[i]).min(top + h) - st.ys[i].max(top);
                        shown(**a).partial_cmp(&shown(**b)).unwrap()
                    })
                    .unwrap()
            }
        };
        let changed = {
            let mut st = self.st();
            let changed = st.current_page != Some(best);
            st.current_page = Some(best);
            changed
        };
        if changed {
            self.emit_page_changed(best);
        }
    }

    fn animate_to(&self, target: f64) {
        let Some(v) = self.vadj() else { return };
        let target = target.clamp(0.0, (v.upper() - v.page_size()).max(0.0));
        let animations = gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
        if !animations {
            v.set_value(target);
            return;
        }
        let has_tick = {
            let mut st = self.st();
            st.anim = Some(Anim { start: v.value(), target, t0: Instant::now(), dur: 0.2 });
            st.tick.is_some()
        };
        if !has_tick {
            let id = self.add_tick_callback(|view, _clock| {
                let view = PdfView::from_widget(view.clone());
                let step = {
                    let st = view.imp().st.borrow();
                    st.anim.as_ref().map(|a| {
                        let t = (a.t0.elapsed().as_secs_f64() / a.dur).min(1.0);
                        let e = 1.0 - (1.0 - t).powi(3);
                        (a.start + (a.target - a.start) * e, t >= 1.0)
                    })
                };
                match step {
                    Some((value, done)) => {
                        if let Some(v) = view.vadj() {
                            v.set_value(value);
                        }
                        if done {
                            let mut st = view.st();
                            st.anim = None;
                            st.tick = None;
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    }
                    None => {
                        view.st().tick = None;
                        glib::ControlFlow::Break
                    }
                }
            });
            self.st().tick = Some(id);
        }
    }

    fn stop_anim(&self) {
        self.st().anim = None;
    }

    pub fn scroll_pages(&self, direction: f64) {
        let Some(v) = self.vadj() else { return };
        let base = self.imp().st.borrow().anim.as_ref().map(|a| a.target).unwrap_or(v.value());
        self.animate_to(base + direction * v.page_increment());
    }

    pub fn scroll_by(&self, dx: f64, dy: f64) {
        self.stop_anim();
        if dy != 0.0 {
            if let Some(v) = self.vadj() {
                v.set_value(v.value() + dy);
            }
        }
        if dx != 0.0 {
            if let Some(h) = self.hadj() {
                h.set_value(h.value() + dx);
            }
        }
    }

    pub fn goto_page(&self, i: usize, y: Option<f32>, history: bool, animate: bool) {
        let target = {
            let st = self.imp().st.borrow();
            if st.ys.is_empty() {
                return;
            }
            let i = i.min(st.ys.len() - 1);
            match y {
                None => st.ys[i] - MARGIN / 2.0,
                Some(y) => {
                    let (w, h) = st.sizes[i];
                    let (_, yy) = rot_point(0.0, (y as f64).clamp(0.0, h), w, h, st.rotation);
                    st.ys[i] + yy * st.phs[i] / st.disp_size(i).1 - 24.0
                }
            }
        };
        if history {
            self.push_history();
        }
        if animate {
            self.animate_to(target);
        } else {
            self.stop_anim();
            if let Some(v) = self.vadj() {
                v.set_value(target);
            }
        }
    }

    pub fn goto_start(&self) {
        self.animate_to(0.0);
    }

    pub fn goto_end(&self) {
        if let Some(v) = self.vadj() {
            self.animate_to(v.upper());
        }
    }

    pub fn next_page(&self) {
        self.goto_page(self.current_page() + 1, None, false, true);
    }

    pub fn prev_page(&self) {
        let cur = self.current_page();
        let at_start = {
            let st = self.imp().st.borrow();
            st.ys.is_empty() || self.vval() <= st.ys[cur] - MARGIN / 2.0 + 4.0 || cur != st.page_at(self.vval())
        };
        if at_start {
            self.goto_page(cur.saturating_sub(1), None, false, true);
        } else {
            self.goto_page(cur, None, false, true);
        }
    }

    fn position(&self) -> Option<(usize, f64)> {
        self.doc_anchor(0.0, 0.0).map(|(i, _, fy)| (i, fy))
    }

    fn push_history(&self) {
        if let Some(pos) = self.position() {
            {
                let mut st = self.st();
                st.history.push(pos);
                let n = st.history.len();
                if n > 50 {
                    st.history.drain(..n - 50);
                }
                st.future.clear();
            }
            self.emit_history_changed();
        }
    }

    fn jump_to(&self, pos: (usize, f64)) {
        self.stop_anim();
        let target = {
            let st = self.imp().st.borrow();
            let i = pos.0.min(st.ys.len().saturating_sub(1));
            st.ys[i] + pos.1 * st.phs[i]
        };
        if let Some(v) = self.vadj() {
            v.set_value(target);
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.imp().st.borrow().history.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.imp().st.borrow().future.is_empty()
    }

    pub fn go_back(&self) {
        let pos = self.position();
        let target = self.st().history.pop();
        if let (Some(t), Some(p)) = (target, pos) {
            self.st().future.push(p);
            self.jump_to(t);
            self.emit_history_changed();
        }
    }

    pub fn go_forward(&self) {
        let pos = self.position();
        let target = self.st().future.pop();
        if let (Some(t), Some(p)) = (target, pos) {
            self.st().history.push(p);
            self.jump_to(t);
            self.emit_history_changed();
        }
    }

    // ------------------------------------------------------------------
    // Yakınlaştırma ve döndürme
    // ------------------------------------------------------------------

    pub fn zoom_percent(&self) -> f64 {
        self.imp().st.borrow().zoom / PT_TO_PX * 100.0
    }

    pub fn zoom_mode(&self) -> ZoomMode {
        self.imp().st.borrow().zoom_mode
    }

    pub fn set_zoom(&self, z: f64, anchor: Option<(f64, f64)>, mode: ZoomMode) {
        if self.n_pages() == 0 || self.width() <= 0 {
            let mut st = self.st();
            st.zoom_mode = mode;
            if mode == ZoomMode::Free {
                st.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM);
            }
            drop(st);
            self.emit_zoom_changed();
            return;
        }
        let (w, h) = (self.width() as f64, self.height() as f64);
        let (ax, ay) = anchor.unwrap_or((w / 2.0, h / 2.0));
        let a = self.doc_anchor(ax, ay);
        self.stop_anim();
        {
            let mut st = self.st();
            st.zoom_mode = mode;
            if mode == ZoomMode::Free {
                st.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM);
            }
        }
        self.relayout();
        if let Some(a) = a {
            self.restore_anchor(a, ax, ay);
        }
        self.queue_requests(ZOOM_SETTLE);
        self.queue_draw();
        self.emit_zoom_changed();
    }

    pub fn set_zoom_percent(&self, pct: f64) {
        self.set_zoom(pct / 100.0 * PT_TO_PX, None, ZoomMode::Free);
    }

    pub fn set_zoom_mode(&self, mode: ZoomMode) {
        let z = self.imp().st.borrow().zoom;
        self.set_zoom(z, None, mode);
    }

    pub fn zoom_by(&self, factor: f64, anchor: Option<(f64, f64)>) {
        let z = self.imp().st.borrow().zoom;
        self.set_zoom(z * factor, anchor, ZoomMode::Free);
    }

    pub fn zoom_in(&self) {
        self.zoom_by(ZOOM_STEP, None);
    }

    pub fn zoom_out(&self) {
        self.zoom_by(1.0 / ZOOM_STEP, None);
    }

    pub fn rotate(&self, delta: i32) {
        if self.n_pages() == 0 {
            return;
        }
        let page = self.current_page();
        {
            let mut st = self.st();
            st.rotation = (st.rotation + delta).rem_euclid(360);
            st.update_max_size();
            st.last_want.clear();
        }
        self.relayout();
        self.goto_page(page, None, false, false);
        self.queue_requests(0);
        self.queue_draw();
    }

    // ------------------------------------------------------------------
    // Arama
    // ------------------------------------------------------------------

    pub fn clear_search(&self) {
        {
            let mut st = self.st();
            st.hits.clear();
            st.hit_order.clear();
            st.cur_hit = None;
        }
        self.queue_draw();
    }

    pub fn add_hits(&self, page: usize, rects: Vec<[f32; 4]>) {
        {
            let mut st = self.st();
            let new: Vec<(usize, usize)> = (0..rects.len()).map(|j| (page, j)).collect();
            st.hits.insert(page, rects);
            let pos = st.hit_order.partition_point(|h| *h < (page, 0));
            let count = new.len();
            st.hit_order.splice(pos..pos, new);
            if let Some(c) = st.cur_hit {
                if c >= pos {
                    st.cur_hit = Some(c + count);
                }
            }
        }
        if self.visible_pages().contains(&page) {
            self.queue_draw();
        }
    }

    pub fn hit_count(&self) -> usize {
        self.imp().st.borrow().hit_order.len()
    }

    pub fn current_hit(&self) -> Option<usize> {
        self.imp().st.borrow().cur_hit
    }

    pub fn select_hit(&self, index: isize) {
        let target = {
            let mut st = self.st();
            let n = st.hit_order.len();
            if n == 0 {
                return;
            }
            let i = index.rem_euclid(n as isize) as usize;
            st.cur_hit = Some(i);
            let (page, j) = st.hit_order[i];
            (page, st.hits[&page][j])
        };
        self.reveal_rect(target.0, target.1);
        self.queue_draw();
    }

    pub fn first_hit_from(&self, page: usize) -> isize {
        let st = self.imp().st.borrow();
        let pos = st.hit_order.partition_point(|h| *h < (page, 0));
        if pos < st.hit_order.len() { pos as isize } else { 0 }
    }

    fn reveal_rect(&self, page: usize, prect: [f32; 4]) {
        let (x, y, pw, ph) = self.page_rect(page);
        let r = {
            let st = self.imp().st.borrow();
            Self::to_widget(&st, page, prect, &rect(x, y, pw, ph), 0.0)
        };
        let (h, w) = (self.height() as f64, self.width() as f64);
        let (top, bottom) = (r.y() as f64, (r.y() + r.height()) as f64);
        if top < 40.0 || bottom > h - 80.0 {
            self.animate_to(self.vval() + top - h / 3.0);
        }
        let (left, right) = (r.x() as f64, (r.x() + r.width()) as f64);
        if left < 0.0 || right > w {
            if let Some(a) = self.hadj() {
                a.set_value(a.value() + left - w / 3.0);
            }
        }
    }

    // ------------------------------------------------------------------
    // Metin seçimi
    // ------------------------------------------------------------------

    pub fn clear_selection(&self) {
        let had = {
            let mut st = self.st();
            let had = st.sel.is_some();
            st.sel = None;
            st.sel_rects.clear();
            had
        };
        if had {
            self.queue_draw();
        }
    }

    pub fn has_selection(&self) -> bool {
        self.imp().st.borrow().sel.is_some()
    }

    fn ordered(sel: ((usize, usize), (usize, usize))) -> ((usize, usize), (usize, usize)) {
        if sel.0 <= sel.1 { sel } else { (sel.1, sel.0) }
    }

    fn set_selection(&self, a: (usize, usize), b: (usize, usize)) {
        {
            let mut st = self.st();
            // Fare aynı sözcüğün üstünde gezinirken yeniden çizilmez.
            let ((p0, _), (p1, _)) = Self::ordered((a, b));
            if st.sel == Some((a, b)) && (p0..=p1).all(|p| st.sel_rects.contains_key(&p)) {
                return;
            }
            st.sel = Some((a, b));
            let ((p0, i0), (p1, i1)) = Self::ordered((a, b));
            let mut rects = HashMap::new();
            for p in p0..=p1 {
                let Some(info) = st.info.get(&p) else { continue };
                if info.words.is_empty() {
                    continue;
                }
                let s = if p == p0 { i0 } else { 0 };
                let e = if p == p1 { i1 } else { info.words.len() - 1 };
                let mut lines: Vec<[f32; 4]> = Vec::new();
                let mut prev = None;
                for wd in info.words.iter().take(e + 1).skip(s) {
                    let lk = (wd.block, wd.line);
                    if prev == Some(lk) {
                        if let Some(r) = lines.last_mut() {
                            *r = [r[0].min(wd.rect[0]), r[1].min(wd.rect[1]), r[2].max(wd.rect[2]), r[3].max(wd.rect[3])];
                        }
                    } else {
                        lines.push(wd.rect);
                    }
                    prev = Some(lk);
                }
                rects.insert(p, lines);
            }
            st.sel_rects = rects;
        }
        self.queue_draw();
    }

    pub fn selected_text(&self) -> String {
        let st = self.imp().st.borrow();
        let Some(sel) = st.sel else { return String::new() };
        let ((p0, i0), (p1, i1)) = Self::ordered(sel);
        let mut out = String::new();
        let mut prev: Option<(usize, u32, u32)> = None;
        for p in p0..=p1 {
            let Some(info) = st.info.get(&p) else { continue };
            if info.words.is_empty() {
                continue;
            }
            let s = if p == p0 { i0 } else { 0 };
            let e = if p == p1 { i1 } else { info.words.len() - 1 };
            for wd in info.words.iter().take(e + 1).skip(s) {
                let lk = (p, wd.block, wd.line);
                if let Some(pr) = prev {
                    out.push(if pr == lk { ' ' } else { '\n' });
                }
                out.push_str(&wd.text);
                prev = Some(lk);
            }
        }
        out
    }

    pub fn select_all_page(&self) {
        let p = self.current_page();
        let n = self.imp().st.borrow().info.get(&p).map(|i| i.words.len()).unwrap_or(0);
        if n > 0 {
            self.set_selection((p, 0), (p, n - 1));
        }
    }

    fn word_at(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let (p, px, py) = self.widget_to_page(x, y, false)?;
        let st = self.imp().st.borrow();
        let info = st.info.get(&p)?;
        info.words
            .iter()
            .position(|w| {
                (w.rect[0] as f64 - 1.0..=w.rect[2] as f64 + 1.0).contains(&px)
                    && (w.rect[1] as f64 - 1.0..=w.rect[3] as f64 + 1.0).contains(&py)
            })
            .map(|j| (p, j))
    }

    /// İmleç metnin üstünde mi: kelime kutuları, aradaki boşlukları ve satır aralığının yarısını
    /// kapsayacak kadar genişletilir ki kelime arasından başlayan sürükleme de seçim yapsın.
    fn over_text(&self, x: f64, y: f64) -> bool {
        let Some((p, px, py)) = self.widget_to_page(x, y, false) else { return false };
        let st = self.imp().st.borrow();
        let Some(info) = st.info.get(&p) else { return false };
        info.words.iter().any(|w| {
            let h = (w.rect[3] - w.rect[1]) as f64;
            (w.rect[0] as f64 - h * 0.6..=w.rect[2] as f64 + h * 0.6).contains(&px)
                && (w.rect[1] as f64 - h * 0.35..=w.rect[3] as f64 + h * 0.35).contains(&py)
        })
    }

    fn nearest_word(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let (p, px, py) = self.widget_to_page(x, y, true)?;
        let st = self.imp().st.borrow();
        let info = st.info.get(&p)?;
        let mut best: Option<(f64, usize)> = None;
        for (j, w) in info.words.iter().enumerate() {
            let r = [w.rect[0] as f64, w.rect[1] as f64, w.rect[2] as f64, w.rect[3] as f64];
            let dy = if (r[1]..=r[3]).contains(&py) { 0.0 } else { (py - r[1]).abs().min((py - r[3]).abs()) };
            let dx = if (r[0]..=r[2]).contains(&px) { 0.0 } else { (px - r[0]).abs().min((px - r[2]).abs()) };
            let d = dy * 4.0 + dx;
            if best.map(|b| d < b.0).unwrap_or(true) {
                best = Some((d, j));
            }
        }
        best.map(|(_, j)| (p, j))
    }

    fn link_at(&self, x: f64, y: f64) -> Option<crate::doc::LinkInfo> {
        let (p, px, py) = self.widget_to_page(x, y, false)?;
        let st = self.imp().st.borrow();
        st.info.get(&p)?.links.iter().find(|l| {
            (l.rect[0] as f64..=l.rect[2] as f64).contains(&px) && (l.rect[1] as f64..=l.rect[3] as f64).contains(&py)
        }).cloned()
    }

    /// Test sürücüsü için: geçerli sayfadaki ilk iç linki izler.
    pub fn follow_first_link_for_tests(&self) -> bool {
        let page = self.current_page();
        let link = self.imp().st.borrow().info.get(&page).and_then(|i| i.links.iter().find(|l| l.page.is_some()).cloned());
        match link {
            Some(l) => {
                self.activate_link(l);
                true
            }
            None => false,
        }
    }

    fn activate_link(&self, ln: crate::doc::LinkInfo) {
        if let Some(uri) = ln.uri {
            self.emit_open_uri(uri);
        } else if let Some(page) = ln.page {
            self.goto_page(page, ln.y, true, false);
        }
    }

    // ------------------------------------------------------------------
    // Olay denetleyicileri
    // ------------------------------------------------------------------

    fn setup_controllers(&self) {
        let click = gtk::GestureClick::builder().button(1).build();
        let this = self.downgrade();
        click.connect_pressed(move |_, n, x, y| {
            if let Some(v) = this.upgrade() {
                v.on_click(n, x, y);
            }
        });
        self.add_controller(click);

        let drag = gtk::GestureDrag::builder().button(1).build();
        let this = self.downgrade();
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(v) = this.upgrade() {
                let mut st = v.st();
                st.dragging = false;
                st.panning = None;
                st.drag_start = (x, y);
                st.anim = None;
            }
        });
        let this = self.downgrade();
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some(v) = this.upgrade() {
                v.on_drag_update(dx, dy);
            }
        });
        let this = self.downgrade();
        drag.connect_drag_end(move |_, _, _| {
            if let Some(v) = this.upgrade() {
                v.on_drag_end();
            }
        });
        self.add_controller(drag);

        // Orta tuş: tarayıcı tarzı kaydırma. Yakalama aşamasında çalışır ki kip açıkken
        // yapılan tıklama yalnızca kipi kapatsın, seçim ya da link olarak işlenmesin.
        let middle = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        let this = self.downgrade();
        middle.connect_pressed(move |g, _, x, y| {
            let Some(v) = this.upgrade() else { return };
            if v.imp().st.borrow().middle.is_some() {
                v.stop_middle_scroll();
                g.set_state(gtk::EventSequenceState::Claimed);
            } else if g.current_button() == gdk::BUTTON_MIDDLE {
                v.start_middle_scroll(x, y);
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        let this = self.downgrade();
        middle.connect_released(move |g, _, _, _| {
            if g.current_button() != gdk::BUTTON_MIDDLE {
                return;
            }
            let Some(v) = this.upgrade() else { return };
            // Basılı tutup sürüklendiyse bırakınca biter; yerinde tıklandıysa kip açık kalır.
            let moved = match v.st().middle.as_mut() {
                Some(m) => {
                    m.pressed = false;
                    m.moved
                }
                None => false,
            };
            if moved {
                v.stop_middle_scroll();
            }
        });
        self.add_controller(middle);

        let focus = gtk::EventControllerFocus::new();
        let this = self.downgrade();
        focus.connect_leave(move |_| {
            if let Some(v) = this.upgrade() {
                v.stop_middle_scroll();
            }
        });
        self.add_controller(focus);
        self.connect_unmap(|v| {
            let v = PdfView::from_widget(v.clone());
            v.stop_middle_scroll();
            v.st().touchpad_scroll.reset();
        });

        let motion = gtk::EventControllerMotion::new();
        let this = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            if let Some(v) = this.upgrade() {
                let (busy, moved) = {
                    let mut st = v.st();
                    st.pointer = (x, y);
                    // Fare dururken gelen yerinde/1 piksellik hareket olayları (hassas fare
                    // sensörü, yeniden seçilen widget) alt çubuğu gösterip gizleyip titretiyordu:
                    // yalnızca gerçek hareket etkinlik sayılır.
                    let moved = st.activity_at.map_or(true, |(ax, ay)| (x - ax).hypot(y - ay) >= ACTIVITY_MOVE);
                    if moved {
                        st.activity_at = Some((x, y));
                    }
                    if let Some(m) = st.middle.as_mut() {
                        let (dx, dy) = (x - m.anchor.0, y - m.anchor.1);
                        if m.pressed && dx.hypot(dy) > 2.0 * MIDDLE_DEAD {
                            m.moved = true;
                        }
                    }
                    (st.dragging || st.panning.is_some(), moved)
                };
                if moved {
                    v.emit_activity();
                }
                if !busy {
                    v.update_cursor();
                }
            }
        });
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new();
        let this = self.downgrade();
        scroll.connect_scroll_begin(move |_| {
            if let Some(v) = this.upgrade() {
                v.st().touchpad_scroll.reset();
            }
        });
        let this = self.downgrade();
        scroll.connect_scroll_end(move |_| {
            if let Some(v) = this.upgrade() {
                v.st().touchpad_scroll.reset();
            }
        });
        let this = self.downgrade();
        scroll.connect_scroll(move |c, dx, dy| {
            let Some(v) = this.upgrade() else { return glib::Propagation::Proceed };
            v.stop_middle_scroll();
            let state = c.current_event_state();
            if state.contains(gdk::ModifierType::CONTROL_MASK) {
                v.st().touchpad_scroll.reset();
                let factor = 1.1f64.powf(-dy);
                let p = v.imp().st.borrow().pointer;
                v.zoom_by(factor, Some(p));
                return glib::Propagation::Stop;
            }
            v.stop_anim();
            // Yalnızca dokunmatik yüzeyin sürekli (Smooth) kaydırmasını doğrudan işliyoruz:
            // fare tekeri (ayrık) kaydırma kabına bırakılır.
            if !c.is_smooth() {
                return glib::Propagation::Proceed;
            }
            let (dx, dy) = if state.contains(gdk::ModifierType::SHIFT_MASK) { (dy, dx) } else { (dx, dy) };
            let can_h = v.hadj().is_some_and(|a| a.upper() - a.page_size() > 1.0);
            let can_v = v.vadj().is_some_and(|a| a.upper() - a.page_size() > 1.0);
            let px = if can_h { dx * TOUCHPAD_SCALE } else { 0.0 };
            let py = if can_v { dy * TOUCHPAD_SCALE } else { 0.0 };
            if px != 0.0 || py != 0.0 {
                let (ox, oy) = v.st().touchpad_scroll.step(px, py, Instant::now());
                if ox != 0.0 || oy != 0.0 {
                    v.scroll_by(ox, oy);
                }
            }
            glib::Propagation::Stop
        });
        self.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        let this = self.downgrade();
        pinch.connect_begin(move |_, _| {
            if let Some(v) = this.upgrade() {
                let z = v.imp().st.borrow().zoom;
                v.st().pinch_zoom0 = z;
            }
        });
        let this = self.downgrade();
        pinch.connect_scale_changed(move |g, scale| {
            if let Some(v) = this.upgrade() {
                let z0 = v.imp().st.borrow().pinch_zoom0;
                let anchor = g.bounding_box_center();
                v.set_zoom(z0 * scale, anchor, ZoomMode::Free);
            }
        });
        self.add_controller(pinch);

        let keys = gtk::EventControllerKey::new();
        let this = self.downgrade();
        keys.connect_key_pressed(move |_, keyval, _, state| match this.upgrade() {
            Some(v) => v.on_key(keyval, state),
            None => glib::Propagation::Proceed,
        });
        self.add_controller(keys);

        self.set_has_tooltip(true);
        self.connect_query_tooltip(|v, x, y, keyboard, tooltip| {
            let v = PdfView::from_widget(v.clone());
            if keyboard {
                return false;
            }
            match v.link_at(x as f64, y as f64) {
                Some(l) if l.uri.is_some() => {
                    tooltip.set_text(l.uri.as_deref());
                    true
                }
                Some(l) if l.page.is_some() => {
                    tooltip.set_text(Some(&format!("Sayfa {}", l.page.unwrap() + 1)));
                    true
                }
                _ => false,
            }
        });
    }

    fn on_click(&self, n: i32, x: f64, y: f64) {
        self.st().n_press = n;
        self.grab_focus();
        if n == 2 {
            if let Some(w) = self.word_at(x, y) {
                self.set_selection(w, w);
            }
        } else if n >= 3 {
            if let Some((p, j)) = self.word_at(x, y) {
                let range = {
                    let st = self.imp().st.borrow();
                    let words = &st.info[&p].words;
                    let lk = (words[j].block, words[j].line);
                    let idx: Vec<usize> =
                        words.iter().enumerate().filter(|(_, w)| (w.block, w.line) == lk).map(|(k, _)| k).collect();
                    (idx[0], *idx.last().unwrap())
                };
                self.set_selection((p, range.0), (p, range.1));
            }
        }
    }

    fn on_drag_update(&self, dx: f64, dy: f64) {
        let (n, start, dragging, panning) = {
            let st = self.imp().st.borrow();
            (st.n_press, st.drag_start, st.dragging, st.panning)
        };
        if n > 1 {
            return;
        }
        if let Some((lx, ly)) = panning {
            self.st().panning = Some((dx, dy));
            self.scroll_by(lx - dx, ly - dy);
            return;
        }
        let (x, y) = (start.0 + dx, start.1 + dy);
        if !dragging {
            if dx.hypot(dy) < 4.0 {
                return;
            }
            if !self.over_text(start.0, start.1) {
                // Metin yoksa el ile tutup kaydırma; eşiğe kadarki hareket de uygulanır.
                {
                    let mut st = self.st();
                    st.panning = Some((dx, dy));
                    st.cursor = Some("grabbing");
                }
                self.set_cursor_from_name(Some("grabbing"));
                self.scroll_by(-dx, -dy);
                return;
            }
            let anchor = self.nearest_word(start.0, start.1);
            let mut st = self.st();
            st.dragging = true;
            st.sel_anchor = anchor;
            drop(st);
            self.set_cursor_from_name(Some("text"));
        }
        self.st().pointer = (x, y);
        self.extend_selection();
        let h = self.height() as f64;
        let speed = if y < 24.0 {
            -(40.0f64).min((24.0 - y) * 1.5)
        } else if y > h - 24.0 {
            (40.0f64).min((y - (h - 24.0)) * 1.5)
        } else {
            0.0
        };
        let start_timer = {
            let mut st = self.st();
            st.autoscroll_speed = speed;
            speed != 0.0 && st.autoscroll.is_none()
        };
        if start_timer {
            let this = self.downgrade();
            let id = glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let Some(v) = this.upgrade() else { return glib::ControlFlow::Break };
                let (dragging, speed) = {
                    let st = v.imp().st.borrow();
                    (st.dragging, st.autoscroll_speed)
                };
                if !dragging || speed == 0.0 {
                    v.st().autoscroll = None;
                    return glib::ControlFlow::Break;
                }
                v.scroll_by(0.0, speed);
                v.extend_selection();
                glib::ControlFlow::Continue
            });
            self.st().autoscroll = Some(id);
        }
    }

    fn extend_selection(&self) {
        let (anchor, p) = {
            let st = self.imp().st.borrow();
            (st.sel_anchor, st.pointer)
        };
        if let Some(a) = anchor {
            if let Some(end) = self.nearest_word(p.0, p.1) {
                self.set_selection(a, end);
            }
        }
    }

    fn on_drag_end(&self) {
        if self.st().panning.take().is_some() {
            self.update_cursor();
            return;
        }
        let (dragging, n, start) = {
            let mut st = self.st();
            st.autoscroll_speed = 0.0;
            let d = st.dragging;
            st.dragging = false;
            (d, st.n_press, st.drag_start)
        };
        if dragging || n != 1 {
            return;
        }
        match self.link_at(start.0, start.1) {
            Some(ln) => self.activate_link(ln),
            None => self.clear_selection(),
        }
    }

    fn update_cursor(&self) {
        let (x, y) = self.imp().st.borrow().pointer;
        let anchor = self.imp().st.borrow().middle.as_ref().map(|m| m.anchor);
        let name = if let Some((ax, ay)) = anchor {
            let horizontal = self.hadj().map(|a| a.upper() - a.page_size() > 1.0).unwrap_or(false);
            let (dx, dy) = (x - ax, y - ay);
            let v = if dy < -MIDDLE_DEAD { 'n' } else if dy > MIDDLE_DEAD { 's' } else { ' ' };
            let h = if !horizontal { ' ' } else if dx < -MIDDLE_DEAD { 'w' } else if dx > MIDDLE_DEAD { 'e' } else { ' ' };
            Some(match (v, h) {
                ('n', ' ') => "n-resize",
                ('s', ' ') => "s-resize",
                (' ', 'w') => "w-resize",
                (' ', 'e') => "e-resize",
                ('n', 'w') => "nw-resize",
                ('n', 'e') => "ne-resize",
                ('s', 'w') => "sw-resize",
                ('s', 'e') => "se-resize",
                _ => "all-scroll",
            })
        } else if self.link_at(x, y).is_some() {
            Some("pointer")
        } else if self.over_text(x, y) {
            Some("text")
        } else {
            None
        };
        let changed = {
            let mut st = self.st();
            let changed = st.cursor != Some(name.unwrap_or(""));
            st.cursor = Some(name.unwrap_or(""));
            changed
        };
        if changed {
            self.set_cursor_from_name(name);
        }
    }

    fn on_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use gdk::Key;
        if self.imp().st.borrow().middle.is_some() {
            self.stop_middle_scroll();
            if keyval == Key::Escape {
                return glib::Propagation::Stop;
            }
        }
        let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        if !(mods - gdk::ModifierType::SHIFT_MASK).is_empty() {
            return glib::Propagation::Proceed;
        }
        let wide = { let st = self.imp().st.borrow(); st.content_w > self.width() as f64 };
        match keyval {
            Key::Page_Down | Key::KP_Page_Down => self.scroll_pages(1.0),
            Key::space if !shift => self.scroll_pages(1.0),
            Key::Page_Up | Key::KP_Page_Up => self.scroll_pages(-1.0),
            Key::space => self.scroll_pages(-1.0),
            Key::Home | Key::KP_Home => self.goto_start(),
            Key::End | Key::KP_End => self.goto_end(),
            Key::Down | Key::KP_Down | Key::j => self.scroll_by(0.0, 56.0),
            Key::Up | Key::KP_Up | Key::k => self.scroll_by(0.0, -56.0),
            Key::Right | Key::KP_Right if !shift && wide => self.scroll_by(56.0, 0.0),
            Key::Left | Key::KP_Left if !shift && wide => self.scroll_by(-56.0, 0.0),
            Key::Right | Key::KP_Right if !shift => self.next_page(),
            Key::Left | Key::KP_Left if !shift => self.prev_page(),
            Key::n => self.next_page(),
            Key::p => self.prev_page(),
            Key::Escape if self.has_selection() => self.clear_selection(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }
}

fn reqs_contains(reqs: &[TileReq], key: &TileKey) -> bool {
    reqs.iter().any(|r| r.key == *key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_bounds_distinguishes_visible_and_offscreen_on_long_page() {
        // Tek uzun Markdown sayfası (600x12000 pt), %150 yakınlaştırma (s=1.5 → 900x18000 px).
        let mut st = State::default();
        st.sizes = vec![(600.0, 12000.0)];
        st.zoom = 1.5;
        st.pws = vec![900.0];
        st.phs = vec![18000.0];
        st.ys = vec![MARGIN];
        st.content_w = 900.0 + 2.0 * MARGIN;

        // Görünür pencere: 1000x800, y = 4000 px civarına kaydırılmış.
        let (tx0, tx1, ty0, ty1, _, _, _, _) =
            PdfView::tile_bounds(&st, 0, 1000.0, 800.0, 0.0, 4000.0, 1.5, 0.0).expect("görünür karo aralığı");
        assert_eq!((tx0, tx1), (0, 1));
        assert!(ty0 >= 7 && ty1 <= 10, "beklenmedik görünür y karo aralığı: {ty0}..={ty1}");
        // Sayfanın başındaki (ty = 0..2) ekran dışı karolar bu aralıkta değil; atılabilirler.
        assert!(ty0 > 2);
    }

    /// Sayfa pencereden genişken de "görünen alan kaplandı" sonucu çıkar ve tek yedek ölçek seçilir.
    #[test]
    fn stale_scale_covers_only_the_window() {
        let zoom = 4.0;
        let mut st = State { gen: 1, zoom, sizes: vec![(720.0, 405.0)], ys: vec![0.0], pws: vec![720.0 * zoom], phs: vec![405.0 * zoom], content_w: 720.0 * zoom, ..Default::default() };
        let (w, h, hv, vv) = (1000.0, 700.0, 900.0, 300.0);
        let part = PdfView::visible_part(&st, 0, w, h, hv, vv);
        assert_eq!(part, [225.0, 75.0, 475.0, 250.0]);
        let tex = gdk::Texture::from_argb(1, 1, vec![0]);
        for (scale, cols) in [(4000u32, 0..9), (3000, 0..9), (3500, 1..2)] {
            let (x0, x1, y0, y1, wd, hd, ..) = PdfView::tile_bounds(&st, 0, w, h, hv, vv, scale as f64 / 1000.0, 0.0).unwrap();
            for tx in (x0..=x1).filter(|x| cols.contains(&(x - x0))) {
                for ty in y0..=y1 {
                    let key = TileKey { gen: 1, page: 0, scale, rot: 0, tx, ty, thumb: false };
                    let area = [tx * TILE, ty * TILE, ((tx + 1) * TILE).min(wd), ((ty + 1) * TILE).min(hd)];
                    st.tiles.insert(key, CachedTile { tex: tex.clone(), area, used: 0, bytes: 0 });
                }
            }
        }
        // 3000 her yeri kaplar; 3500 daha yakındır ama bir sütunu vardır, onun üstüne çizilir.
        assert_eq!(PdfView::fallbacks(&st, 0, 4000, part), (vec![3000, 3500], true));
        let total = (part[2] - part[0]) * (part[3] - part[1]);
        assert!((PdfView::scale_areas(&st, 0, part)[&3000] - total).abs() < 1e-6);
        // Güncel ölçek de pencereyi kaplar: sayfanın dışarıda kalan kısmı hesaba girmez.
        assert!((PdfView::scale_areas(&st, 0, part)[&4000] - total).abs() < 1e-6);
    }

    #[test]
    fn touchpad_scroll_absorbs_micro_jitter_and_rearms_after_pause() {
        let mut tp = TouchpadScroll::default();
        let t0 = Instant::now();

        // Eşik altındaki küçük titreşimler sayfayı oynatmaz.
        assert_eq!(tp.step(0.0, 2.0, t0), (0.0, 0.0));
        assert_eq!(tp.step(0.0, 3.0, t0 + Duration::from_millis(10)), (0.0, 0.0));

        // Eşik (6 px) aşıldığında sıçrama olmadan yalnızca eşiği aşan kısım uygulanır.
        let (ox, oy) = tp.step(0.0, 4.0, t0 + Duration::from_millis(20));
        assert_eq!(ox, 0.0);
        assert!((oy - 3.0).abs() < 1e-6, "beklenen 3.0, gelen {oy}");

        // Aktif kaydırma sürerken küçük adımlar bile kayıpsız geçer.
        assert_eq!(tp.step(0.0, 1.5, t0 + Duration::from_millis(35)), (0.0, 1.5));

        // Duraklama sonrası (parmak kaldırılırkenki mikro kayma) ölü bölge yeniden kurulur.
        let t_pause = t0 + Duration::from_millis(35) + TOUCHPAD_REARM;
        assert_eq!(tp.step(0.0, 2.5, t_pause), (0.0, 0.0));

        // scroll-end ile sıfırlandığında yeni hareket de ölü bölgeden geçer.
        tp.reset();
        assert_eq!(tp.step(0.0, 4.0, t_pause + Duration::from_millis(10)), (0.0, 0.0));
    }
}
