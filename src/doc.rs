//! Belge açma ve sayfa bilgisi (yalnızca render iş parçacığında kullanılır).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mupdf::{Colorspace, Device, DisplayList, Document, IRect, Matrix, MetadataName, Pixmap, TextPageFlags};

use crate::image_align;

pub fn raw_ctx() -> *mut mupdf_sys::fz_context {
    // mupdf::Context tek bir `*mut fz_context` alanı taşır (mupdf-0.8.0/src/context.rs).
    const {
        assert!(std::mem::size_of::<mupdf::Context>() == std::mem::size_of::<*mut mupdf_sys::fz_context>());
        assert!(std::mem::align_of::<mupdf::Context>() == std::mem::align_of::<*mut mupdf_sys::fz_context>());
    }
    let ctx = mupdf::Context::get();
    // SAFETY: mupdf::Context yalnızca *mut fz_context içerir ve Drop uygulamaz.
    unsafe { std::mem::transmute_copy(&ctx) }
}

/// MuPDF'in paylaşılan kaynak deposunu (varsayılan tavan 256 MB) belirtilen yüzdeye indirir.
/// Aktif kullanılan nesnelere (DisplayList vb.) dokunmaz, yalnızca eski önbelleği bırakır.
pub fn shrink_store(percent: u32) {
    let ctx = raw_ctx();
    if !ctx.is_null() {
        unsafe {
            mupdf_sys::fz_shrink_store(ctx, percent);
        }
    }
}

/// MuPDF kaynak deposundaki kullanılmayan tüm çözülmüş resimleri/yazı tiplerini ve çizilmiş harf
/// görüntülerini bırakır.
pub fn empty_store() {
    let ctx = raw_ctx();
    if !ctx.is_null() {
        unsafe {
            mupdf_sys::fz_empty_store(ctx);
            mupdf_sys::fz_purge_glyph_cache(ctx);
        }
    }
}

/// PDF'in şimdiye dek okunmuş nesnelerini bırakır; gerekince dosyadan yeniden okunurlar. Bellekte
/// değiştirilmiş ya da onarılmış belgelere dokunulmaz, çünkü o nesnelerin dosyada karşılığı yoktur.
pub fn forget_objects(doc: &Document) {
    const {
        assert!(std::mem::size_of::<Document>() == std::mem::size_of::<*mut mupdf_sys::fz_document>());
        assert!(std::mem::align_of::<Document>() == std::mem::align_of::<*mut mupdf_sys::fz_document>());
    }
    let ctx = raw_ctx();
    if ctx.is_null() {
        return;
    }
    // SAFETY: mupdf::Document tek bir `*mut fz_document` taşır (mupdf-0.8.0/src/document.rs); belge
    // yalnız bu iş parçacığında kullanılır ve iki işlev de MuPDF hatası fırlatmaz.
    unsafe {
        let raw = *(doc as *const Document as *const *mut mupdf_sys::fz_document);
        let pdf = mupdf_sys::pdf_specifics(ctx, raw);
        if !pdf.is_null() && (*pdf).num_incremental_sections == 0 && (*pdf).repair_attempted == 0 {
            mupdf_sys::pdf_clear_xref(ctx, pdf);
        }
    }
}

/// Görüntüleyicinin anladığı tek biçim MuPDF belgesidir; MD ve DOCX bellekte PDF'e dizilir.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    Bytes(Arc<Vec<u8>>),
}

/// DOCX dizgi motoru: yerel (Typst, anında) ya da kurulu OnlyOffice (x2t, birebir).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocxEngine {
    Native,
    OnlyOffice,
}

impl DocxEngine {
    pub fn parse(s: &str) -> DocxEngine {
        if s == "onlyoffice" { DocxEngine::OnlyOffice } else { DocxEngine::Native }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DocxEngine::Native => "native",
            DocxEngine::OnlyOffice => "onlyoffice",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DocxEngine::Native => "ReadAir",
            DocxEngine::OnlyOffice => "OnlyOffice",
        }
    }
}

/// Belgenin görünüm biçimi: sayfalı ya da tek uzun sayfa (Markdown).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Paged,
    Continuous,
}

#[derive(Clone, Debug)]
pub struct TocEntry {
    pub level: usize,
    pub title: String,
    pub page: i32,
    pub y: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct DocInfo {
    pub path: String,
    pub sizes: Vec<(f32, f32)>,
    pub toc: Vec<TocEntry>,
    pub metadata: Vec<(&'static str, String)>,
    pub is_pdf: bool,
    pub encrypted: bool,
    pub file_size: u64,
    pub layout: Layout,
    pub warnings: Vec<String>,
    /// DOCX ise gerçekte kullanılan motor.
    pub engine: Option<DocxEngine>,
    /// İstenen motor çalışmadıysa nedeni (yerel motora düşüldü).
    pub engine_note: Option<String>,
    /// Gerçek PDF dosyalarında e-imza durumu (diğer biçimlerde `None`).
    pub esign: Option<crate::esign::ESign>,
    /// PDF'e gömülü C2PA "Content Credentials" kaydı.
    pub c2pa: Option<crate::c2pa::Credentials>,
}

impl DocInfo {
    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    pub fn meta(&self, key: &str) -> Option<&str> {
        self.metadata.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }
}

#[derive(Clone, Debug)]
pub struct LinkInfo {
    pub rect: [f32; 4],
    pub uri: Option<String>,
    pub page: Option<usize>,
    pub y: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Word {
    pub rect: [f32; 4],
    pub text: String,
    pub block: u32,
    pub line: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PageInfo {
    pub links: Vec<LinkInfo>,
    pub images: Vec<[f32; 4]>,
    pub words: Vec<Word>,
}

pub enum OpenError {
    NeedsPassword { retry: bool },
    Other(String),
}

pub const MARKDOWN_EXT: &[&str] = &["md", "markdown", "mdown", "mkd", "mkdn"];

pub fn ext(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Dönüştürülmüş kaynak ve nasıl üretildiği.
pub struct Prepared {
    pub source: Source,
    pub layout: Layout,
    pub warnings: Vec<String>,
    pub engine: Option<DocxEngine>,
    pub engine_note: Option<String>,
}

/// Dosyayı görüntülenebilir kaynağa çevirir (MD için Typst; DOCX/PPTX için seçilen motor).
/// Yalnızca istenen motor çalışır; OnlyOffice başarısız olursa yerel motora düşülür.
pub fn prepare(path: &Path, engine: DocxEngine) -> Result<Prepared, String> {
    let e = ext(path);
    let bytes = |pdf: Vec<u8>| Source::Bytes(Arc::new(pdf));
    if MARKDOWN_EXT.contains(&e.as_str()) {
        let out = crate::convert::convert(path)?;
        Ok(Prepared { source: bytes(out.pdf), layout: Layout::Continuous, warnings: out.warnings, engine: None, engine_note: None })
    } else if matches!(e.as_str(), "docx" | "pptx") {
        let mut note = None;
        if engine == DocxEngine::OnlyOffice {
            match crate::office::convert(path) {
                Ok(pdf) => {
                    return Ok(Prepared { source: bytes(pdf), layout: Layout::Paged, warnings: Vec::new(), engine: Some(engine), engine_note: None })
                }
                Err(err) => note = Some(err),
            }
        }
        let out = crate::convert::convert(path)?;
        Ok(Prepared { source: bytes(out.pdf), layout: Layout::Paged, warnings: out.warnings, engine: Some(DocxEngine::Native), engine_note: note })
    } else {
        Ok(Prepared { source: Source::File(path.to_path_buf()), layout: Layout::Paged, warnings: Vec::new(), engine: None, engine_note: None })
    }
}

pub fn open(source: &Source, password: Option<&str>) -> Result<Document, OpenError> {
    let mut doc = match source {
        Source::File(p) => Document::open(p.to_string_lossy().as_ref()),
        Source::Bytes(b) => Document::from_bytes(b, "application/pdf"),
    }
    .map_err(|e| OpenError::Other(e.to_string()))?;
    if doc.needs_password().unwrap_or(false) {
        match password {
            Some(pw) if doc.authenticate(pw).unwrap_or(false) => {}
            Some(_) => return Err(OpenError::NeedsPassword { retry: true }),
            None => return Err(OpenError::NeedsPassword { retry: false }),
        }
    }
    if doc.is_reflowable().unwrap_or(false) {
        let _ = doc.layout(480.0, 680.0, 12.0);
    }
    Ok(doc)
}

/// PDF sayfalarının boyutlarını sayfaları yüklemeden (ek açıklama, kaynak ve betik okumadan) sayfa
/// sözlüklerinden hesaplar; MuPDF'in `pdf_bound_page` işleviyle aynı sonucu verir. Beklenmedik bir
/// yapıda `None` döner ve sayfalar tek tek yüklenir.
fn pdf_bounds(doc: &Document, n: i32) -> Option<Vec<mupdf::Rect>> {
    use mupdf::pdf::{PdfDocument, PdfObject};
    if n < 3 || !doc.is_pdf() {
        return None;
    }
    let pdf = PdfDocument::try_from(doc.clone()).ok()?;
    let array = |page: &PdfObject, key: &str| -> Option<Option<mupdf::Rect>> {
        let Some(a) = page.get_dict_inheritable(key).ok()? else { return Some(None) };
        if !a.is_array().ok()? {
            return Some(None);
        }
        let mut v = [0.0f32; 4];
        for (i, o) in v.iter_mut().enumerate() {
            *o = a.get_array(i as i32).ok()?.map_or(Ok(0.0), |x| x.as_float()).ok()?;
        }
        Some(Some(mupdf::Rect { x0: v[0].min(v[2]), y0: v[1].min(v[3]), x1: v[0].max(v[2]), y1: v[1].max(v[3]) }))
    };
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        let page = pdf.find_page(i).ok()?;
        let media = array(&page, "MediaBox")??;
        let r = match array(&page, "CropBox")? {
            Some(c) => mupdf::Rect { x0: c.x0.max(media.x0), y0: c.y0.max(media.y0), x1: c.x1.min(media.x1), y1: c.y1.min(media.y1) },
            None => media,
        };
        if !(r.x1 - r.x0 >= 1.0 && r.y1 - r.y0 >= 1.0) {
            return None;
        }
        out.push(r.transform(&page.page_ctm().ok()?));
    }
    // Yerleşim bir bütün olarak doğrulanır: ilk ve son sayfa gerçek yüklemeyle aynı olmalı.
    for i in [0, n - 1] {
        let b = doc.load_page(i).and_then(|p| p.bounds()).ok()?;
        let q = out[i as usize];
        if (b.x0 - q.x0).abs() + (b.y0 - q.y0).abs() + (b.x1 - q.x1).abs() + (b.y1 - q.y1).abs() > 0.01 {
            return None;
        }
    }
    Some(out)
}

fn flatten_toc(items: &[mupdf::Outline], level: usize, out: &mut Vec<TocEntry>) {
    for o in items {
        let (page, y) = match &o.dest {
            Some(d) => {
                let y = match d.kind {
                    mupdf::DestinationKind::XYZ { top, .. } => top,
                    mupdf::DestinationKind::FitH { top } | mupdf::DestinationKind::FitBH { top } => top,
                    mupdf::DestinationKind::FitR { top, .. } => Some(top),
                    _ => None,
                };
                (d.loc.page_number as i32, y)
            }
            None => (-1, None),
        };
        out.push(TocEntry { level, title: o.title.trim().to_string(), page, y });
        flatten_toc(&o.down, level + 1, out);
    }
}

pub fn info(
    doc: &Document,
    path: &Path,
    source: &Source,
    layout: Layout,
    warnings: Vec<String>,
    password: bool,
) -> Result<(DocInfo, Vec<mupdf::Rect>), String> {
    let n = doc.page_count().map_err(|e| e.to_string())?;
    let mut sizes = Vec::with_capacity(n as usize);
    let mut bounds = Vec::with_capacity(n as usize);
    let quick = pdf_bounds(doc, n);
    for i in 0..n {
        let r = match quick.as_ref().map(|q| q[i as usize]) {
            Some(r) => r,
            None => doc.load_page(i).and_then(|p| p.bounds()).map_err(|e| e.to_string())?,
        };
        sizes.push((r.width().max(1.0), r.height().max(1.0)));
        bounds.push(r);
    }
    let mut toc = Vec::new();
    if let Ok(outlines) = doc.outlines() {
        flatten_toc(&outlines, 1, &mut toc);
    }
    let keys = [
        ("title", MetadataName::Title),
        ("author", MetadataName::Author),
        ("subject", MetadataName::Subject),
        ("keywords", MetadataName::Keywords),
        ("creator", MetadataName::Creator),
        ("producer", MetadataName::Producer),
        ("creationDate", MetadataName::CreationDate),
        ("modDate", MetadataName::ModDate),
        ("format", MetadataName::Format),
        ("encryption", MetadataName::Encryption),
    ];
    let metadata = keys
        .into_iter()
        .map(|(k, m)| (k, doc.metadata(m).unwrap_or_default()))
        .filter(|(_, v)| !v.is_empty())
        .collect::<Vec<_>>();
    let encrypted = password || metadata.iter().any(|(k, v)| *k == "encryption" && v != "None");
    Ok((
        DocInfo {
            path: path.to_string_lossy().into_owned(),
            sizes,
            toc,
            metadata,
            is_pdf: matches!(source, Source::Bytes(_)) || doc.is_pdf(),
            encrypted,
            file_size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            layout,
            warnings,
            engine: None,
            engine_note: None,
            esign: None,
            c2pa: None,
        },
        bounds,
    ))
}

fn rect(r: mupdf::Rect) -> [f32; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

pub fn page_info(doc: &Document, page_no: i32) -> PageInfo {
    let Ok(page) = doc.load_page(page_no) else { return PageInfo::default() };
    let bounds = page.bounds().unwrap_or(mupdf::Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 });
    let area = bounds.width() * bounds.height();
    let mut info = PageInfo::default();
    if let Ok(links) = page.links() {
        for l in links {
            let mut item = LinkInfo { rect: rect(l.bounds), uri: None, page: None, y: None };
            match l.dest {
                Some(d) => {
                    item.page = Some(d.loc.page_number as usize);
                    item.y = match d.kind {
                        mupdf::DestinationKind::XYZ { top, .. } => top,
                        mupdf::DestinationKind::FitH { top } | mupdf::DestinationKind::FitBH { top } => top,
                        _ => None,
                    };
                }
                None if !l.uri.is_empty() => item.uri = Some(l.uri.clone()),
                None => continue,
            }
            info.links.push(item);
        }
    }
    if let Ok(tp) = page.to_text_page(TextPageFlags::PRESERVE_IMAGES) {
        for block in tp.blocks() {
            if block.r#type() == mupdf::text_page::TextBlockType::Image {
                let b = block.bounds();
                let w = (b.x1.min(bounds.x1) - b.x0.max(bounds.x0)).max(0.0);
                let h = (b.y1.min(bounds.y1) - b.y0.max(bounds.y0)).max(0.0);
                // Sayfanın yarısından büyük resim (taranmış sayfa, slayt arka planı) temalansın.
                if w >= 8.0 && h >= 8.0 && w * h <= 0.5 * area {
                    info.images.push(rect(b));
                }
            }
        }
        for w in tp.words() {
            info.words.push(Word { rect: rect(w.bounds), text: w.text, block: w.block as u32, line: w.line as u32 });
        }
    }
    info
}

pub fn search(doc: &Document, page_no: i32, needle: &str) -> Vec<[f32; 4]> {
    let Ok(page) = doc.load_page(page_no) else { return Vec::new() };
    match page.search(needle, 500) {
        Ok(quads) => quads
            .iter()
            .map(|q| {
                let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
                let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
                [
                    xs.iter().cloned().fold(f32::MAX, f32::min),
                    ys.iter().cloned().fold(f32::MAX, f32::min),
                    xs.iter().cloned().fold(f32::MIN, f32::max),
                    ys.iter().cloned().fold(f32::MIN, f32::max),
                ]
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Sayfayı ölçek ve döndürmeyle cihaz uzayına taşıyan matris; sonuç (0,0)'dan başlar.
pub fn page_ctm(bounds: mupdf::Rect, scale: f32, rotation: i32) -> Matrix {
    let mut m = Matrix::new_scale(scale, scale);
    m.rotate(rotation as f32);
    let r = bounds.transform(&m);
    m.concat(Matrix::new_translate(-r.x0, -r.y0));
    m
}

pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub data: Vec<u8>,
}

/// Bir sayfanın çizilmeye hazır içeriği.
pub struct Content {
    list: DisplayList,
    images: Vec<image_align::Placed>,
}

impl Content {
    pub fn load(page: &mupdf::Page) -> Result<Content, String> {
        let list = page.to_display_list(true).map_err(|e| e.to_string())?;
        let images = image_align::placements(&list);
        Ok(Content { list, images })
    }
}

/// MuPDF'in çizdiği bölge. Karolar doğrudan bundan çıkarılır; bölgenin ikinci bir kopyası oluşmaz.
pub struct Region(Pixmap);

impl Region {
    /// `[x0, x1) × [y0, y1)` parçasının ilk baytı, eni, boyu ve satır adımı; sınırlar bölgenin
    /// içine çekilir.
    fn part(&self, a: [i32; 4]) -> (usize, usize, usize, usize) {
        let (w, h) = (self.0.width() as i32, self.0.height() as i32);
        let (x0, y0) = (a[0].clamp(0, w), a[1].clamp(0, h));
        let (x1, y1) = (a[2].clamp(x0, w), a[3].clamp(y0, h));
        let stride = self.0.stride() as usize;
        (y0 as usize * stride + x0 as usize * 3, (x1 - x0) as usize, (y1 - y0) as usize, stride)
    }

    /// Bölgenin tamamı.
    pub fn all(&self) -> [i32; 4] {
        [0, 0, self.0.width() as i32, self.0.height() as i32]
    }

    /// Parçanın ham kopyası.
    pub fn tile(&self, a: [i32; 4]) -> Tile {
        let (at, w, h, stride) = self.part(a);
        let px = self.0.samples();
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            data.extend_from_slice(&px[at + y * stride..at + y * stride + w * 3]);
        }
        Tile { width: w as u32, height: h as u32, stride: w * 3, data }
    }

    /// Parçanın ekrana gidecek hâli.
    pub fn image(&self, a: [i32; 4]) -> Image {
        let (at, w, h, stride) = self.part(a);
        match gtk::Rle::encode(&self.0.samples()[at.min(self.0.samples().len())..], w, h, stride) {
            Some(r) => Image::Packed(w as u32, h as u32, r),
            None => Image::Raw(self.tile(a)),
        }
    }
}

/// Sayfadaki resim dikdörtgenlerini (pt) `area` bölgesine göre piksel dikdörtgenlerine çevirir.
pub fn image_rects(images: &[[f32; 4]], bounds: mupdf::Rect, scale: f32, rotation: i32, area: [i32; 4]) -> Vec<[i32; 4]> {
    if images.is_empty() {
        return Vec::new();
    }
    let ctm = page_ctm(bounds, scale, rotation);
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    images
        .iter()
        .filter_map(|r| {
            let d = mupdf::Rect { x0: r[0], y0: r[1], x1: r[2], y1: r[3] }.transform(&ctm);
            let x0 = (d.x0.floor() as i32 - area[0]).clamp(0, w);
            let y0 = (d.y0.floor() as i32 - area[1]).clamp(0, h);
            let x1 = (d.x1.ceil() as i32 - area[0]).clamp(0, w);
            let y1 = (d.y1.ceil() as i32 - area[1]).clamp(0, h);
            (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
        })
        .collect()
}

/// Ekrana gidecek resim: metin sayfaları kayıpsız sıkıştırılır (ham boyutun onda biri kadar);
/// sıkışmayan fotoğraflı karolar ham kalır.
pub enum Image {
    Packed(u32, u32, gtk::Rle),
    Raw(Tile),
}

impl Image {
    /// Doku ve bellekte tuttuğu bayt.
    pub fn into_texture(self) -> (gtk::Texture, usize) {
        let tex = match self {
            // Kopya bu iş parçacığının belleğine geçer. Uzun ömürlü karolar çizim iş parçacığının geçici
            // belleği arasında kalırsa oradaki boş sayfalar sisteme geri verilemiyor.
            Image::Packed(w, h, r) => gtk::Texture::from_rle(w as i32, h as i32, r.clone()),
            Image::Raw(t) => gtk::Texture::from_rgb(t.width as i32, t.height as i32, gtk::glib::Bytes::from_owned(t.data), t.stride),
        };
        let n = tex.bytes();
        (tex, n)
    }
}

/// Görüntü listesinin cihaz uzayındaki bir dikdörtgenini RGB olarak çizer.
pub fn render_area(page: &Content, bounds: mupdf::Rect, scale: f32, rotation: i32, area: IRect) -> Result<Region, String> {
    let ctm = page_ctm(bounds, scale, rotation);
    let mut pix = Pixmap::new_with_rect(&Colorspace::device_rgb(), area, false).map_err(|e| e.to_string())?;
    pix.clear_with(255).map_err(|e| e.to_string())?;
    {
        let dev = Device::from_pixmap(&pix).map_err(|e| e.to_string())?;
        let clip = mupdf::Rect { x0: area.x0 as f32, y0: area.y0 as f32, x1: area.x1 as f32, y1: area.y1 as f32 };
        image_align::with(&page.images, &ctm, || page.list.run(&dev, &ctm, clip)).map_err(|e| e.to_string())?;
    }
    Ok(Region(pix))
}

/// Kütüphane kapağı: ilk sayfayı `width` piksel genişliğinde PNG olarak kaydeder.
pub fn make_cover(path: &Path, out_png: &Path, width: f32, engine: DocxEngine) -> Result<(usize, String), String> {
    let source = prepare(path, engine)?.source;
    let doc = open(&source, None).map_err(|e| match e {
        OpenError::NeedsPassword { .. } => "parolalı".to_string(),
        OpenError::Other(s) => s,
    })?;
    let pages = doc.page_count().map_err(|e| e.to_string())? as usize;
    let title = doc.metadata(MetadataName::Title).unwrap_or_default();
    let page = doc.load_page(0).map_err(|e| e.to_string())?;
    let b = page.bounds().map_err(|e| e.to_string())?;
    let scale = width / b.width().max(1.0);
    // Uzun (Markdown) sayfalarda yalnızca üst kısım gerekir.
    let h = (b.height() * scale).min(width * 1.6);
    let area = IRect { x0: 0, y0: 0, x1: width as i32, y1: h.ceil().max(1.0) as i32 };
    let ctm = page_ctm(b, scale, 0);
    let mut pix = Pixmap::new_with_rect(&Colorspace::device_rgb(), area, false).map_err(|e| e.to_string())?;
    pix.clear_with(255).map_err(|e| e.to_string())?;
    {
        let dev = Device::from_pixmap(&pix).map_err(|e| e.to_string())?;
        let clip = mupdf::Rect { x0: area.x0 as f32, y0: area.y0 as f32, x1: area.x1 as f32, y1: area.y1 as f32 };
        let list = page.to_display_list(true).map_err(|e| e.to_string())?;
        list.run(&dev, &ctm, clip).map_err(|e| e.to_string())?;
    }
    let tmp = out_png.with_extension("tmp.png");
    pix.save_as(tmp.to_string_lossy().as_ref(), mupdf::ImageFormat::PNG).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, out_png).map_err(|e| e.to_string())?;
    drop(pix);
    drop(page);
    drop(doc);
    empty_store();
    Ok((pages, title.trim().to_string()))
}

/// Yazdırma için PDF üretir: sayfa aralığı, şifre çözümü ya da PDF olmayan biçimler için.
/// Canlı belgeyi değiştirmemek için kaynak yeniden açılır.
pub fn export_pdf(source: &Source, password: Option<&str>, out: &Path, pages: Option<&[usize]>) -> Result<(), String> {
    use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
    let err = |e: mupdf::Error| e.to_string();
    let mut pdf = match source {
        Source::Bytes(b) => PdfDocument::from_bytes(b).map_err(err)?,
        Source::File(path) => {
            let mut doc = Document::open(path.to_string_lossy().as_ref()).map_err(err)?;
            if doc.needs_password().unwrap_or(false) {
                doc.authenticate(password.unwrap_or("")).map_err(err)?;
            }
            if doc.is_pdf() {
                PdfDocument::try_from(doc).map_err(err)?
            } else {
                if doc.is_reflowable().unwrap_or(false) {
                    let _ = doc.layout(480.0, 680.0, 12.0);
                }
                doc.convert_to_pdf(0, -1, 0).map_err(err)?
            }
        }
    };
    if let Some(p) = pages {
        pdf.select_pages(p.to_vec()).map_err(err)?;
    }
    let mut options = PdfWriteOptions::default();
    options.set_encryption(Encryption::None);
    pdf.save_with_options(out.to_string_lossy().as_ref(), options).map_err(err)
}
