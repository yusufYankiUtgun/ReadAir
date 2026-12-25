//! Arka plan iş parçacığı: belge, karo render'ı, küçük resimler, arama, kapaklar.
//!
//! MuPDF nesneleri iş parçacıkları arasında taşınamadığı için belge yalnızca bu
//! iş parçacığında yaşar. Ana döngüyle kanal üzerinden konuşur; kuyruklar Python
//! sürümündeki gibi toplu olarak değiştirilir.

use std::collections::{HashMap, HashSet, VecDeque};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mupdf::{Document, IRect};

use crate::doc::{self, Content, DocInfo, DocxEngine, OpenError, Image, PageInfo, Source, Tile};
use crate::esign::{self, Integrity};
use crate::export::ExportTheme;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TileKey {
    pub gen: u64,
    pub page: usize,
    /// Ölçek × 1000 (yuvarlanmış).
    pub scale: u32,
    pub rot: i32,
    pub tx: i32,
    pub ty: i32,
    pub thumb: bool,
}

impl TileKey {
    pub fn scale_f(&self) -> f32 {
        self.scale as f32 / 1000.0
    }
}

#[derive(Clone, Debug)]
pub struct TileReq {
    pub key: TileKey,
    /// Cihaz uzayında çizilecek bölge.
    pub area: [i32; 4],
    /// Şu an ekranda; önden hazırlananlardan ve metin bilgisinden önce gelir.
    pub visible: bool,
}

pub enum Cmd {
    Open { gen: u64, path: PathBuf, password: Option<String>, engine: DocxEngine },
    Tiles(Vec<TileReq>),
    Thumbs(Vec<TileReq>),
    /// Önbellekten atılan karoları `recent` tablosundan çıkar (hemen geri dönülürse yeniden çizilsin).
    Forget(Vec<TileKey>),
    NeedInfo(Vec<usize>),
    /// Resimler tema dışında tutuluyor: sayfadaki resimlerin yeri ilk karodan önce bildirilir.
    KeepImages(bool),
    Search { sid: u64, text: String, start: usize },
    SearchCancel,
    Covers { jobs: Vec<(PathBuf, PathBuf, f32)>, engine: DocxEngine },
    Export { id: u64, out: PathBuf, pages: Option<Vec<usize>>, theme: Option<ExportTheme> },
    ExportPreview { id: u64, page: usize, max_w: u32, max_h: u32 },
    /// Arka plana geçen sekmenin geçici MuPDF önbelleklerini boşaltır (belge açık kalır).
    Purge,
    Close,
    Quit,
}

pub enum Msg {
    Opened { gen: u64, info: DocInfo },
    NeedsPassword { gen: u64, retry: bool },
    OpenFailed { gen: u64, error: String },
    Tile { key: TileKey, image: Image },
    PageInfo { gen: u64, page: usize, info: PageInfo },
    SearchHits { sid: u64, page: usize, rects: Vec<[f32; 4]> },
    SearchDone { sid: u64 },
    Cover { path: PathBuf, png: PathBuf, ok: bool, pages: usize, title: String },
    Exported { id: u64, out: PathBuf, result: Result<(), String> },
    ExportPreview { id: u64, tile: Tile, images: Vec<[i32; 4]> },
    /// E-imza bütünlük denetimi bitti (sonuçlar `DocInfo::esign` imzalarıyla aynı sırada).
    Signatures { gen: u64, results: Vec<Integrity> },
}

const RECENT: Duration = Duration::from_millis(500);
/// Aktif sayfa + komşusunun DisplayList'i; daha eski sayfalar bırakılır ki
/// içlerindeki çözülmüş resimler MuPDF deposundan atılabilsin.
const LIST_CACHE: usize = 2;
/// Tek seferde çizilen en büyük bölge (piksel): tam ekran genişliğinde bir sıra karo. Taranmış
/// sayfalarda bellek tepesini bu belirler, çünkü resmin bölgeye düşen parçası çizim boyunca
/// çözülmüş durur (ekrandaki piksel başına 12 bayta kadar).
const MAX_REGION: i64 = 2048 * 512;
/// MuPDF deposu (varsayılan 256 MB) üst sınırı: %2 ≈ 5 MB.
const STORE_KEEP_PCT: u32 = 2;
/// Sırada iş varken depoda kalabilecek en çok: %4 ≈ 10 MB. Sayfalarda yinelenen küçük resimler
/// kalır, taranmış sayfaların çözülmüş resimleri birikmez.
const STORE_BUSY_PCT: u32 = 4;
/// Bu kadar süre hiçbir şey istenmezse çözülmüş sayfa, yazı tipleri ve harf görüntüleri de
/// bırakılır; ekrandaki karolar durur, sonraki istekte sayfa yeniden okunur. Bakılan sayfa ağırsa
/// (okunması `SLOW_LIST`'ten uzun sürdüyse) o bırakılmaz ki yakınlaştırma beklemesin.
const IDLE_FREE: Duration = Duration::from_secs(4);
const SLOW_LIST: Duration = Duration::from_millis(30);

struct Search {
    sid: u64,
    text: String,
    order: VecDeque<usize>,
}

fn union(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// `first` ile birlikte çizilecek karoların `queue` içindeki sıraları: önce aynı satırda yan yana
/// duranlar, sonra aynı sütunları kaplayan komşu satırlar; toplam `MAX_REGION`'ı aşmaz.
fn tile_group(first: &TileReq, queue: &[TileReq]) -> Vec<usize> {
    let k = first.key;
    let at: HashMap<(i32, i32), usize> = queue
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let q = r.key;
            r.visible == first.visible && q.tx >= 0 && (q.gen, q.page, q.scale, q.rot) == (k.gen, k.page, k.scale, k.rot)
        })
        .map(|(i, r)| ((r.key.tx, r.key.ty), i))
        .collect();
    let size = |a: [i32; 4]| (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64;
    let mut picked = Vec::new();
    let mut area = first.area;
    let (mut x0, mut x1) = (k.tx, k.tx);
    for step in [-1, 1] {
        let mut x = k.tx + step;
        while let Some(&i) = at.get(&(x, k.ty)) {
            let grown = union(area, queue[i].area);
            if size(grown) > MAX_REGION {
                break;
            }
            area = grown;
            picked.push(i);
            (x0, x1) = (x0.min(x), x1.max(x));
            x += step;
        }
    }
    for step in [-1, 1] {
        let mut y = k.ty + step;
        while let Some(row) = (x0..=x1).map(|x| at.get(&(x, y)).copied()).collect::<Option<Vec<usize>>>() {
            let grown = row.iter().fold(area, |a, i| union(a, queue[*i].area));
            if size(grown) > MAX_REGION {
                break;
            }
            area = grown;
            picked.extend(row);
            y += step;
        }
    }
    picked
}

struct Worker {
    rx: mpsc::Receiver<Cmd>,
    tx: async_channel::Sender<Msg>,
    doc: Option<Document>,
    source: Option<Source>,
    password: Option<String>,
    gen: u64,
    bounds: Vec<mupdf::Rect>,
    /// Sayfa, içeriği ve okunmasının ne kadar sürdüğü.
    lists: VecDeque<(usize, Content, Duration)>,
    view_q: VecDeque<TileReq>,
    thumb_q: VecDeque<TileReq>,
    info_q: VecDeque<usize>,
    recent: HashMap<TileKey, Instant>,
    info_sent: HashSet<usize>,
    page_images: HashMap<usize, Vec<[f32; 4]>>,
    keep_images: bool,
    search: Option<Search>,
    covers: VecDeque<(PathBuf, PathBuf, f32)>,
    cover_engine: DocxEngine,
    dirty_mem: bool,
    /// Bakılan sayfa.
    focus: usize,
    /// Boşta kalınca bırakılacak çözülmüş sayfa/yazı tipi var.
    idle_mem: bool,
}

impl Worker {
    fn send(&self, msg: Msg) {
        let _ = self.tx.send_blocking(msg);
    }

    fn has_work(&self) -> bool {
        !self.view_q.is_empty()
            || !self.thumb_q.is_empty()
            || !self.info_q.is_empty()
            || self.search.is_some()
            || !self.covers.is_empty()
    }

    fn run(mut self) {
        loop {
            // Bekleyen tüm komutları al; iş yoksa belleği toparlayıp yeni komut bekle.
            if !self.has_work() {
                if self.dirty_mem {
                    self.dirty_mem = false;
                    doc::shrink_store(STORE_KEEP_PCT);
                    Self::trim_heap();
                    self.idle_mem = true;
                }
                let next = if self.idle_mem {
                    match self.rx.recv_timeout(IDLE_FREE) {
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            self.idle_mem = false;
                            let focus = self.focus;
                            self.lists.retain(|(p, _, cost)| *p == focus && *cost > SLOW_LIST);
                            doc::empty_store();
                            if let Some(d) = &self.doc {
                                doc::forget_objects(d);
                            }
                            Self::trim_heap();
                            continue;
                        }
                        r => r.map_err(|_| mpsc::RecvError),
                    }
                } else {
                    self.rx.recv()
                };
                match next {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
            loop {
                match self.rx.try_recv() {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            return;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            }
            self.step();
        }
    }

    fn filter_recent(&mut self, reqs: Vec<TileReq>) -> VecDeque<TileReq> {
        let now = Instant::now();
        self.recent.retain(|_, t| now.duration_since(*t) < RECENT);
        reqs.into_iter()
            .filter(|r| r.key.gen == self.gen && !self.recent.contains_key(&r.key))
            .collect()
    }

    fn release_doc(&mut self) {
        self.doc = None;
        self.source = None;
        self.bounds.clear();
        self.lists.clear();
        self.view_q.clear();
        self.thumb_q.clear();
        self.info_q.clear();
        self.recent.clear();
        self.info_sent.clear();
        self.page_images.clear();
        self.search = None;
        self.dirty_mem = false;
        doc::empty_store();
        Self::trim_heap();
    }

    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Quit => {
                self.release_doc();
                return false;
            }
            Cmd::Open { gen, path, password, engine } => self.open(gen, path, password, engine),
            Cmd::Close => self.release_doc(),
            Cmd::Purge => {
                self.lists.clear();
                self.view_q.clear();
                self.thumb_q.clear();
                self.recent.clear();
                self.dirty_mem = false;
                doc::shrink_store(STORE_KEEP_PCT);
                Self::trim_heap();
            }
            Cmd::Tiles(reqs) => {
                // İlk istenen karo bakılan sayfanındır.
                if let Some(r) = reqs.first() {
                    self.focus = r.key.page;
                }
                self.view_q = self.filter_recent(reqs);
            }
            Cmd::Thumbs(reqs) => self.thumb_q = self.filter_recent(reqs),
            Cmd::Forget(keys) => {
                for k in keys {
                    self.recent.remove(&k);
                }
            }
            Cmd::NeedInfo(pages) => {
                self.info_q.clear();
                for p in pages {
                    self.info_sent.remove(&p);
                    self.info_q.push_back(p);
                }
            }
            Cmd::KeepImages(on) => self.keep_images = on,
            Cmd::Search { sid, text, start } => {
                let n = self.bounds.len();
                let order = (0..n).map(|i| (start + i) % n.max(1)).collect();
                self.search = Some(Search { sid, text, order });
            }
            Cmd::SearchCancel => self.search = None,
            Cmd::Covers { jobs, engine } => {
                self.covers = jobs.into();
                self.cover_engine = engine;
            }
            Cmd::Export { id, out, pages, theme } => {
                let Some(src) = self.source.clone() else {
                    self.send(Msg::Exported { id, out, result: Err("belge açık değil".into()) });
                    return true;
                };
                let pw = self.password.clone();
                let tx = self.tx.clone();
                let out_bg = out.clone();
                let spawned = std::thread::Builder::new().name("readair-export".into()).spawn(move || {
                    let result = crate::export::export_pdf(&src, pw.as_deref(), &out_bg, pages.as_deref(), theme.as_ref());
                    let _ = tx.send_blocking(Msg::Exported { id, out: out_bg, result });
                });
                if let Err(e) = spawned {
                    self.send(Msg::Exported { id, out, result: Err(format!("iş parçacığı başlatılamadı: {e}")) });
                }
            }
            Cmd::ExportPreview { id, page, max_w, max_h } => self.render_export_preview(id, page, max_w, max_h),
        }
        true
    }

    /// Dışa aktar diyaloğu için seçili sayfayı temasız RGB olarak çizer; diyalog tema dönüşümünü anlık uygular.
    fn render_export_preview(&mut self, id: u64, page: usize, max_w: u32, max_h: u32) {
        let Some(bounds) = self.bounds.get(page).copied() else { return };
        self.ensure_page_info(page);
        let bw = bounds.width().max(1.0);
        let bh = bounds.height().max(1.0);
        let mw = max_w.max(1) as f32;
        let mh = max_h.max(1) as f32;
        // Uzun (Markdown) sayfalarda genişliğe göre ölçekleyip üst kısmı kırp.
        let (scale, area) = if bh / bw > 2.2 {
            let s = mw / bw;
            let h = (bh * s).min(mh).ceil().max(1.0) as i32;
            (s, IRect { x0: 0, y0: 0, x1: mw.round().max(1.0) as i32, y1: h })
        } else {
            let s = (mw / bw).min(mh / bh);
            let w = (bw * s).round().max(1.0) as i32;
            let h = (bh * s).round().max(1.0) as i32;
            (s, IRect { x0: 0, y0: 0, x1: w, y1: h })
        };
        let images = self.page_images.get(&page).map(|v| doc::image_rects(v, bounds, scale, 0, [area.x0, area.y0, area.x1, area.y1]));
        let Some(list) = self.list(page) else { return };
        if let Ok(r) = doc::render_area(list, bounds, scale, 0, area) {
            self.send(Msg::ExportPreview { id, tile: r.tile(r.all()), images: images.unwrap_or_default() });
        }
        self.dirty_mem = true;
    }

    fn trim_heap() {
        // Dönüştürme ve belge değişiminden sonra boşalan belleği işletim sistemine geri ver.
        unsafe {
            libc::malloc_trim(0);
        }
    }

    fn open(&mut self, gen: u64, path: PathBuf, password: Option<String>, engine: DocxEngine) {
        self.gen = gen;
        self.release_doc();
        let prepared = doc::prepare(&path, engine);
        Self::trim_heap();
        let doc::Prepared { source, layout, warnings, engine, engine_note } = match prepared {
            Ok(v) => v,
            Err(e) => return self.send(Msg::OpenFailed { gen, error: e }),
        };
        let document = match doc::open(&source, password.as_deref()) {
            Ok(d) => d,
            Err(OpenError::NeedsPassword { retry }) => return self.send(Msg::NeedsPassword { gen, retry }),
            Err(OpenError::Other(e)) => return self.send(Msg::OpenFailed { gen, error: e }),
        };
        match doc::info(&document, &path, &source, layout, warnings, password.is_some()) {
            Ok((mut info, bounds)) => {
                info.engine = engine;
                info.engine_note = engine_note;
                // E-imzalar yalnızca gerçek PDF dosyalarında aranır (MD/DOCX bellekte dizilir).
                let checks = if matches!(source, Source::File(_)) && document.is_pdf() {
                    let (found, checks) = esign::scan(&document);
                    info.esign = Some(found);
                    info.c2pa = crate::c2pa::scan(&document);
                    checks
                } else {
                    Vec::new()
                };
                self.bounds = bounds;
                self.doc = Some(document);
                self.source = Some(source);
                self.password = password;
                self.send(Msg::Opened { gen, info });
                if checks.iter().any(Option::is_some) {
                    self.spawn_verify(gen, path, checks);
                }
            }
            Err(e) => self.send(Msg::OpenFailed { gen, error: e }),
        }
    }

    /// İmza denetimi dosyanın tamamını okuyabildiği için ayrı iş parçacığında yapılır;
    /// belge açılışını ve sayfa çizimini bekletmez.
    fn spawn_verify(&self, gen: u64, path: PathBuf, checks: Vec<Option<esign::Check>>) {
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new().name("readair-esign".into()).spawn(move || {
            let results = esign::verify(&path, &checks);
            let _ = tx.send_blocking(Msg::Signatures { gen, results });
        });
        if let Err(e) = spawned {
            eprintln!("readair: e-imza denetimi başlatılamadı: {e}");
        }
    }

    fn list(&mut self, page: usize) -> Option<&Content> {
        if let Some(pos) = self.lists.iter().position(|(p, ..)| *p == page) {
            let item = self.lists.remove(pos).unwrap();
            self.lists.push_back(item);
        } else {
            let doc = self.doc.as_ref()?;
            let start = Instant::now();
            let list = Content::load(&doc.load_page(page as i32).ok()?).ok()?;
            self.lists.push_back((page, list, start.elapsed()));
            let mut evicted = false;
            while self.lists.len() > LIST_CACHE {
                self.lists.pop_front();
                evicted = true;
            }
            if evicted {
                doc::shrink_store(STORE_KEEP_PCT);
            }
        }
        self.lists.back().map(|(_, l, _)| l)
    }

    fn ensure_page_info(&mut self, page: usize) {
        if self.info_sent.contains(&page) {
            return;
        }
        self.info_sent.insert(page);
        if let Some(doc) = &self.doc {
            let info = doc::page_info(doc, page as i32);
            self.page_images.insert(page, info.images.clone());
            self.send(Msg::PageInfo { gen: self.gen, page, info });
        }
    }

    /// Sıradaki karo; aynı sayfada onunla dikdörtgen oluşturan karolar da alınır ki bölge tek
    /// seferde çizilsin (sayfa içeriği bir kez taranır, büyük resimler bir kez çözülür).
    fn next_tiles(&mut self) -> Vec<TileReq> {
        let Some(first) = self.view_q.pop_front() else { return Vec::new() };
        if first.key.tx < 0 {
            return vec![first];
        }
        let picked = tile_group(&first, self.view_q.make_contiguous());
        let mut out = vec![first];
        let mut i = 0;
        self.view_q.retain(|r| {
            i += 1;
            let take = picked.contains(&(i - 1));
            if take {
                out.push(r.clone());
            }
            !take
        });
        out
    }

    /// Aynı sayfa ve ölçekteki karoları çizer.
    fn render(&mut self, reqs: Vec<TileReq>) {
        let Some(area) = reqs.iter().map(|r| r.area).reduce(union) else { return };
        let key = reqs[0].key;
        if key.gen != self.gen {
            return;
        }
        let page = key.page;
        let Some(bounds) = self.bounds.get(page).copied() else { return };
        if !key.thumb && !self.info_sent.contains(&page) {
            if self.keep_images {
                // Resimlerin yeri ilk karo boyanmadan önce belli olsun.
                self.ensure_page_info(page);
            } else if !self.info_q.contains(&page) {
                // Metin ve bağlantılar görünen karolardan sonra okunur; ilk görüntü beklemez.
                self.info_q.push_back(page);
            }
        }
        let rect = |a: [i32; 4]| IRect { x0: a[0], y0: a[1], x1: a[2], y1: a[3] };
        let Some(list) = self.list(page) else { return };
        // Karolar özgün renkleriyle çıkar; sayfa teması ekrana çizilirken uygulanır.
        let drawn = doc::render_area(list, bounds, key.scale_f(), key.rot, rect(area));
        // Büyük resimlerin çözülmüş hâli sıradaki bölge çizilirken birikmesin.
        doc::shrink_store(STORE_BUSY_PCT);
        match drawn {
            Ok(region) => {
                for req in &reqs {
                    let a = req.area;
                    let image = region.image([a[0] - area[0], a[1] - area[1], a[2] - area[0], a[3] - area[1]]);
                    self.recent.insert(req.key, Instant::now());
                    self.send(Msg::Tile { key: req.key, image });
                }
            }
            Err(e) => eprintln!("readair: sayfa {} render edilemedi: {e}", page + 1),
        }
        self.dirty_mem = true;
    }

    fn step(&mut self) {
        let urgent = self.view_q.front().is_some_and(|r| r.visible);
        if let (false, Some(page)) = (urgent, self.info_q.pop_front()) {
            self.ensure_page_info(page);
            self.dirty_mem = true;
        } else if !self.view_q.is_empty() {
            let reqs = self.next_tiles();
            self.render(reqs);
        } else if let Some(req) = self.thumb_q.pop_front() {
            self.render(vec![req]);
        } else if self.search.is_some() {
            self.search_step();
            self.dirty_mem = true;
        } else if let Some((path, png, width)) = self.covers.pop_front() {
            let msg = match doc::make_cover(&path, &png, width, self.cover_engine) {
                Ok((pages, title)) => Msg::Cover { path, png, ok: true, pages, title },
                Err(_) => Msg::Cover { path, png, ok: false, pages: 0, title: String::new() },
            };
            self.send(msg);
            self.dirty_mem = true;
        }
    }

    fn search_step(&mut self) {
        let Some(search) = self.search.as_mut() else { return };
        let sid = search.sid;
        match search.order.pop_front() {
            Some(page) => {
                let text = search.text.clone();
                if let Some(doc) = &self.doc {
                    let rects = doc::search(doc, page as i32, &text);
                    if !rects.is_empty() {
                        self.send(Msg::SearchHits { sid, page, rects });
                    }
                }
            }
            None => {
                self.search = None;
                self.send(Msg::SearchDone { sid });
            }
        }
    }
}

/// Ana iş parçacığı tarafındaki uç.
pub struct Renderer {
    tx: mpsc::Sender<Cmd>,
    /// Pencere kurulmadan açılmaya başlanmış belge (`prewarm`), `gen` 1 ile.
    early: RefCell<Option<(PathBuf, DocxEngine)>>,
}

type Channel = (Renderer, async_channel::Receiver<Msg>);
thread_local! {
    static EARLY: RefCell<Option<Channel>> = const { RefCell::new(None) };
}

/// Komut satırıyla gelen belgeyi, arayüz kurulurken arka planda açmaya başlar.
pub fn prewarm(path: PathBuf, engine: DocxEngine) {
    let (r, rx) = Renderer::spawn();
    r.send(Cmd::Open { gen: 1, path: path.clone(), password: None, engine });
    *r.early.borrow_mut() = Some((path, engine));
    EARLY.with(|e| *e.borrow_mut() = Some((r, rx)));
}

impl Renderer {
    /// Önden başlatılmış iş parçacığı varsa onu, yoksa yenisini verir.
    pub fn take_or_spawn() -> Channel {
        EARLY.with(|e| e.borrow_mut().take()).unwrap_or_else(Renderer::spawn)
    }

    /// Belgeyi açtırır; gerçekte kullanılan kuşak numarasını döndürür. Aynı belge önden açılmaya
    /// başlandıysa ikinci kez istenmez.
    pub fn open(&self, gen: u64, path: PathBuf, password: Option<String>, engine: DocxEngine) -> u64 {
        let early = self.early.borrow_mut().take();
        let gen = match early {
            Some((p, e)) if gen == 1 && p == path && e == engine && password.is_none() => return 1,
            Some(_) => gen + 1,
            None => gen,
        };
        self.send(Cmd::Open { gen, path, password, engine });
        gen
    }

    pub fn spawn() -> (Renderer, async_channel::Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        let (mtx, mrx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name("readair-render".into())
            .spawn(move || {
                let worker = Worker {
                    rx,
                    tx: mtx,
                    doc: None,
                    source: None,
                    password: None,
                    gen: 0,
                    bounds: Vec::new(),
                    lists: VecDeque::new(),
                    view_q: VecDeque::new(),
                    thumb_q: VecDeque::new(),
                    info_q: VecDeque::new(),
                    recent: HashMap::new(),
                    info_sent: HashSet::new(),
                    page_images: HashMap::new(),
                    keep_images: false,
                    search: None,
                    covers: VecDeque::new(),
                    cover_engine: DocxEngine::Native,
                    dirty_mem: false,
                    focus: 0,
                    idle_mem: false,
                };
                worker.run();
            })
            .expect("render iş parçacığı başlatılamadı");
        (Renderer { tx, early: RefCell::new(None) }, mrx)
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(tx: i32, ty: i32, visible: bool) -> TileReq {
        let key = TileKey { gen: 1, page: 0, scale: 2000, rot: 0, tx, ty, thumb: false };
        TileReq { key, area: [tx * 512, ty * 512, (tx + 1) * 512, (ty + 1) * 512], visible }
    }

    /// Gruplar her zaman dolu dikdörtgendir, sınırı aşmaz ve her karoyu tam bir kez kapsar.
    #[test]
    fn groups_are_full_rectangles() {
        let mut q: Vec<TileReq> = Vec::new();
        for (tx, ty) in [(1, 1), (2, 1), (1, 2), (2, 2), (0, 1), (3, 1), (0, 2), (3, 2), (1, 0), (2, 0), (0, 0), (3, 0), (1, 3), (0, 3), (3, 3)] {
            q.push(req(tx, ty, true));
        }
        q.extend((0..4).map(|x| req(x, 4, false)));
        let mut seen = HashSet::new();
        let mut groups = 0;
        while !q.is_empty() {
            let first = q.remove(0);
            let picked = tile_group(&first, &q);
            let all: Vec<TileReq> = std::iter::once(first.clone()).chain(picked.iter().map(|i| q[*i].clone())).collect();
            let a = all.iter().map(|r| r.area).reduce(union).unwrap();
            let px = (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64;
            assert_eq!(px, all.len() as i64 * 512 * 512);
            assert!(px <= MAX_REGION);
            for r in &all {
                assert_eq!(r.visible, first.visible);
                assert!(seen.insert(r.key));
            }
            q.retain(|r| !all.iter().any(|x| x.key == r.key));
            groups += 1;
        }
        assert_eq!(seen.len(), 19);
        assert_eq!(groups, 6);
    }
}
