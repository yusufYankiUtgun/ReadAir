//! Yazı: sistem FreeType'ı (hafif hinting) ile glif maskeleri, rustybuzz ile şekillendirme, satır kırma.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::gfx::RGBA;
use crate::paint::Painter;

// ---------------------------------------------------------------- FreeType

#[repr(C)]
struct FtBitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *mut u8,
    num_grays: u16,
    pixel_mode: u8,
    palette_mode: u8,
    palette: *mut c_void,
}
#[repr(C)]
struct FtOutline {
    n_contours: i16,
    n_points: i16,
    points: *mut c_void,
    tags: *mut c_void,
    contours: *mut c_void,
    flags: c_int,
}
#[repr(C)]
struct FtSlot {
    library: *mut c_void,
    face: *mut c_void,
    next: *mut c_void,
    glyph_index: c_uint,
    generic: [*mut c_void; 2],
    metrics: [c_long; 8],
    linear_h: c_long,
    linear_v: c_long,
    advance: [c_long; 2],
    format: c_uint,
    bitmap: FtBitmap,
    left: c_int,
    top: c_int,
    outline: FtOutline,
}
#[repr(C)]
struct FtFace {
    num_faces: c_long,
    face_index: c_long,
    face_flags: c_long,
    style_flags: c_long,
    num_glyphs: c_long,
    family: *mut c_char,
    style: *mut c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut FtSize,
    num_charmaps: c_int,
    charmaps: *mut c_void,
    generic: [*mut c_void; 2],
    bbox: [c_long; 4],
    upem: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    max_adv_w: i16,
    max_adv_h: i16,
    ul_pos: i16,
    ul_thick: i16,
    glyph: *mut FtSlot,
}
#[repr(C)]
struct FtSize {
    height: i16,
    width: i16,
    size: c_long,
    x_ppem: c_long,
    y_ppem: c_long,
}

type Lib = *mut c_void;
struct Ft {
    lib: Lib,
    new_memory_face: unsafe extern "C" fn(Lib, *const u8, c_long, c_long, *mut *mut FtFace) -> c_int,
    set_char_size: unsafe extern "C" fn(*mut FtFace, c_long, c_long, c_uint, c_uint) -> c_int,
    select_size: unsafe extern "C" fn(*mut FtFace, c_int) -> c_int,
    set_var: unsafe extern "C" fn(*mut FtFace, c_uint, *mut c_long) -> c_int,
    load_glyph: unsafe extern "C" fn(*mut FtFace, c_uint, i32) -> c_int,
    render: unsafe extern "C" fn(*mut FtSlot, c_int) -> c_int,
    translate: unsafe extern "C" fn(*mut FtOutline, c_long, c_long),
    embolden: unsafe extern "C" fn(*mut FtOutline, c_long) -> c_int,
}
const LOAD_NO_BITMAP: i32 = 1 << 3;
const LOAD_COLOR: i32 = 1 << 20;
const TARGET_LIGHT: i32 = 1 << 16;

fn load_ft() -> Option<Ft> {
    unsafe {
        let h = libc::dlopen(c"libfreetype.so.6".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if h.is_null() {
            return None;
        }
        macro_rules! sym {
            ($n:literal) => {{
                let p = libc::dlsym(h, $n.as_ptr());
                if p.is_null() {
                    return None;
                }
                std::mem::transmute(p)
            }};
        }
        let init: unsafe extern "C" fn(*mut Lib) -> c_int = sym!(c"FT_Init_FreeType");
        let mut lib: Lib = std::ptr::null_mut();
        if init(&mut lib) != 0 {
            return None;
        }
        Some(Ft {
            lib,
            new_memory_face: sym!(c"FT_New_Memory_Face"),
            set_char_size: sym!(c"FT_Set_Char_Size"),
            select_size: sym!(c"FT_Select_Size"),
            set_var: sym!(c"FT_Set_Var_Design_Coordinates"),
            load_glyph: sym!(c"FT_Load_Glyph"),
            render: sym!(c"FT_Render_Glyph"),
            translate: sym!(c"FT_Outline_Translate"),
            embolden: sym!(c"FT_Outline_Embolden"),
        })
    }
}

// ---------------------------------------------------------------- yazı tipleri

struct Face {
    hb: rustybuzz::Face<'static>,
    ft: *mut FtFace,
    /// Sabit boyutlu renkli (emoji) yazı tipi mi?
    color: bool,
    /// Değişken olmayan yazı tipinde kalın istenirse yapay kalınlaştırma.
    fake_bold: bool,
    upem: f32,
    ascent: f32,
    descent: f32,
}

struct GlyphBmp {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    data: GlyphData,
}
enum GlyphData {
    Mask(Box<[u8]>),
    Color(Box<[u32]>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Family {
    #[default]
    Ui,
    Serif,
    Mono,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    pub family: Family,
    /// Mantıksal piksel.
    pub size: f32,
    pub weight: u16,
    pub tnum: bool,
}

struct Files {
    map: Vec<(&'static [u8], PathBuf)>,
}
struct Fonts {
    ft: Option<Ft>,
    files: RefCell<Files>,
    /// (dosya, dizin, ağırlık) → yüz.
    faces: RefCell<Vec<(PathBuf, u32, u16, Rc<Face>)>>,
    /// Aile adı → dosya; diskte de saklanır (fc-match ayrı süreç olduğundan pahalı).
    resolved: RefCell<HashMap<String, (PathBuf, u32)>>,
    fallback: RefCell<HashMap<(char, Family), Option<(PathBuf, u32)>>>,
    glyphs: RefCell<HashMap<(usize, u32, u32, u8), Rc<GlyphBmp>>>,
    glyph_bytes: Cell<usize>,
    ui_name: RefCell<String>,
}

thread_local! {
    static FONTS: Fonts = Fonts {
        ft: load_ft(),
        files: RefCell::new(Files { map: Vec::new() }),
        faces: RefCell::new(Vec::new()),
        resolved: RefCell::new(read_cache()),
        fallback: RefCell::new(HashMap::new()),
        glyphs: RefCell::new(HashMap::new()),
        glyph_bytes: Cell::new(0),
        ui_name: RefCell::new("Ubuntu Sans".into()),
    };
}

fn cache_file() -> PathBuf {
    crate::glib::user_cache_dir().join("readair").join("fonts.tsv")
}
fn read_cache() -> HashMap<String, (PathBuf, u32)> {
    let mut m = HashMap::new();
    for l in std::fs::read_to_string(cache_file()).unwrap_or_default().lines() {
        let mut p = l.split('\t');
        if let (Some(n), Some(f), Some(i)) = (p.next(), p.next(), p.next().and_then(|i| i.parse().ok())) {
            m.insert(n.to_string(), (PathBuf::from(f), i));
        }
    }
    m
}
fn fc_match(pattern: &str) -> Option<(PathBuf, u32)> {
    let o = std::process::Command::new("fc-match").args(["-f", "%{file}\t%{index}", pattern]).stderr(std::process::Stdio::null()).output().ok()?;
    let s = String::from_utf8(o.stdout).ok()?;
    let (f, i) = s.split_once('\t')?;
    // Üst 16 bit değişken yazı tipi örneğidir; ağırlığı kendimiz ayarlıyoruz.
    Some((PathBuf::from(f), i.trim().parse::<u32>().unwrap_or(0) & 0xffff))
}

/// Arayüz yazı tipi ailesi (XSETTINGS `Gtk/FontName`).
pub(crate) fn set_ui_family(name: &str) {
    FONTS.with(|f| {
        if *f.ui_name.borrow() != name {
            *f.ui_name.borrow_mut() = name.to_string();
            f.fallback.borrow_mut().clear();
        }
    });
}

impl Fonts {
    fn resolve(&self, name: &str) -> (PathBuf, u32) {
        if let Some(r) = self.resolved.borrow().get(name) {
            if r.0.exists() {
                return r.clone();
            }
        }
        let r = fc_match(name).unwrap_or_else(|| (PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"), 0));
        self.resolved.borrow_mut().insert(name.to_string(), r.clone());
        let t: String = self.resolved.borrow().iter().map(|(n, (f, i))| format!("{n}\t{}\t{i}\n", f.display())).collect();
        let p = cache_file();
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, t);
        r
    }
    fn data(&self, p: &Path) -> Option<&'static [u8]> {
        if let Some(f) = self.files.borrow().map.iter().find(|f| f.1 == p) {
            return Some(f.0);
        }
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(p).ok()?;
        let len = f.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        // Yazı tipi program boyunca açık kalır; sayfalar yalnız dokunuldukça belleğe gelir.
        let m = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        if m == libc::MAP_FAILED {
            return None;
        }
        unsafe { libc::madvise(m, len, libc::MADV_RANDOM) };
        let s: &'static [u8] = unsafe { std::slice::from_raw_parts(m as *const u8, len) };
        self.files.borrow_mut().map.push((s, p.to_path_buf()));
        Some(s)
    }
    fn face(&self, file: &(PathBuf, u32), weight: u16) -> Option<Rc<Face>> {
        if let Some(f) = self.faces.borrow().iter().find(|f| f.0 == file.0 && f.1 == file.1 && f.2 == weight) {
            return Some(f.3.clone());
        }
        let data = self.data(&file.0)?;
        let mut hb = rustybuzz::Face::from_slice(data, file.1)?;
        let mut ft: *mut FtFace = std::ptr::null_mut();
        if let Some(l) = &self.ft {
            unsafe {
                if (l.new_memory_face)(l.lib, data.as_ptr(), data.len() as c_long, file.1 as c_long, &mut ft) != 0 {
                    ft = std::ptr::null_mut();
                }
            }
        }
        let axes: Vec<_> = hb.variation_axes().into_iter().collect();
        let wght = rustybuzz::ttf_parser::Tag::from_bytes(b"wght");
        let mut has_weight = false;
        if !axes.is_empty() {
            let mut coords: Vec<c_long> = Vec::new();
            for a in &axes {
                let v = if a.tag == wght {
                    has_weight = true;
                    (weight as f32).clamp(a.min_value, a.max_value)
                } else {
                    a.def_value
                };
                hb.set_variation(a.tag, v);
                coords.push((v * 65536.0) as c_long);
            }
            if let (Some(l), false) = (&self.ft, ft.is_null()) {
                unsafe { (l.set_var)(ft, coords.len() as c_uint, coords.as_mut_ptr()) };
            }
        }
        let color = !ft.is_null() && unsafe { (*ft).num_fixed_sizes > 0 && (*ft).face_flags & 1 == 0 };
        let own_bold = hb.is_bold() || hb.weight().to_number() >= 600;
        let upem = hb.units_per_em() as f32;
        let f = Rc::new(Face {
            color,
            fake_bold: weight >= 600 && !has_weight && !own_bold && !color,
            upem,
            ascent: hb.ascender() as f32,
            descent: -(hb.descender() as f32),
            hb,
            ft,
        });
        self.faces.borrow_mut().push((file.0.clone(), file.1, weight, f.clone()));
        Some(f)
    }
    fn primary(&self, font: &Font) -> Option<Rc<Face>> {
        let n = match font.family {
            Family::Ui => self.ui_name.borrow().clone(),
            Family::Serif => "serif".into(),
            Family::Mono => "monospace".into(),
        };
        // Değişken olmayan ailede kalın ayrı dosyadır.
        let r = self.resolve(&n);
        let f = self.face(&r, font.weight)?;
        if f.fake_bold {
            let b = self.resolve(&format!("{n}:bold"));
            if b != r {
                return self.face(&b, font.weight);
            }
        }
        Some(f)
    }
    fn face_for(&self, c: char, font: &Font, prim: &Rc<Face>) -> Rc<Face> {
        if prim.hb.glyph_index(c).is_some() || c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}') {
            return prim.clone();
        }
        let hit = self.fallback.borrow().get(&(c, font.family)).cloned();
        let hit = match hit {
            Some(h) => h,
            None => {
                // Önce zaten açık yazı tiplerine bakılır.
                let open = self.faces.borrow().iter().find(|f| f.3.hb.glyph_index(c).is_some()).map(|f| (f.0.clone(), f.1));
                let h = open.or_else(|| fc_match(&format!("{}:charset={:x}", self.ui_name.borrow(), c as u32)));
                self.fallback.borrow_mut().insert((c, font.family), h.clone());
                h
            }
        };
        hit.and_then(|h| self.face(&h, font.weight)).filter(|f| f.hb.glyph_index(c).is_some()).unwrap_or_else(|| prim.clone())
    }
    fn glyph(&self, f: &Rc<Face>, gid: u32, px: f32, sub: u8) -> Rc<GlyphBmp> {
        let key = (Rc::as_ptr(f) as usize, gid, (px * 64.0).round() as u32, sub);
        if let Some(g) = self.glyphs.borrow().get(&key) {
            return g.clone();
        }
        let g = Rc::new(self.render(f, gid, px, sub));
        let n = match &g.data {
            GlyphData::Mask(m) => m.len(),
            GlyphData::Color(m) => m.len() * 4,
        } + 96;
        if self.glyph_bytes.get() + n > 700_000 {
            self.glyphs.borrow_mut().clear();
            self.glyph_bytes.set(0);
        }
        self.glyph_bytes.set(self.glyph_bytes.get() + n);
        self.glyphs.borrow_mut().insert(key, g.clone());
        g
    }
    fn render(&self, f: &Face, gid: u32, px: f32, sub: u8) -> GlyphBmp {
        let empty = GlyphBmp { left: 0, top: 0, w: 0, h: 0, data: GlyphData::Mask(Box::new([])) };
        let (Some(l), false) = (&self.ft, f.ft.is_null()) else { return self.outline(f, gid, px, sub) };
        unsafe {
            if f.color {
                // Renkli emoji: en yakın sabit boyut küçültülür.
                let sizes = std::slice::from_raw_parts((*f.ft).available_sizes, (*f.ft).num_fixed_sizes as usize);
                let i = sizes.iter().enumerate().max_by_key(|s| s.1.height).map_or(0, |s| s.0);
                let ppem = sizes[i].y_ppem as f32 / 64.0;
                if (l.select_size)(f.ft, i as c_int) != 0 || (l.load_glyph)(f.ft, gid, LOAD_COLOR) != 0 {
                    return empty;
                }
                let s = &*(*f.ft).glyph;
                if s.bitmap.pixel_mode != 7 {
                    return empty;
                }
                let (w, h) = (s.bitmap.width as i32, s.bitmap.rows as i32);
                let mut v = Vec::with_capacity((w * h) as usize);
                for y in 0..h {
                    let r = std::slice::from_raw_parts(s.bitmap.buffer.offset((y * s.bitmap.pitch) as isize), w as usize * 4);
                    v.extend(r.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])));
                }
                let k = px / ppem;
                let t = crate::gfx::Texture::from_argb(w, h, v).resized((w as f32 * k).round() as i32, (h as f32 * k).round() as i32);
                let (tw, th) = (t.width(), t.height());
                let mut out = vec![0u32; (tw * th) as usize];
                for y in 0..th as usize {
                    t.row(y, 0, tw as usize, &mut out[y * tw as usize..][..tw as usize]);
                }
                return GlyphBmp {
                    left: (s.left as f32 * k).round() as i32,
                    top: (s.top as f32 * k).round() as i32,
                    w: tw,
                    h: th,
                    data: GlyphData::Color(out.into()),
                };
            }
            (l.set_char_size)(f.ft, 0, (px * 64.0).round() as c_long, 72, 72);
            if (l.load_glyph)(f.ft, gid, TARGET_LIGHT | LOAD_NO_BITMAP) != 0 {
                return empty;
            }
            let s = (*f.ft).glyph;
            if f.fake_bold {
                (l.embolden)(&mut (*s).outline, (px * 64.0 / 24.0) as c_long);
            }
            if sub > 0 {
                (l.translate)(&mut (*s).outline, sub as c_long * 16, 0);
            }
            if (l.render)(s, 0) != 0 {
                return empty;
            }
            let s = &*s;
            let (w, h) = (s.bitmap.width as i32, s.bitmap.rows as i32);
            let mut v = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                v.extend_from_slice(std::slice::from_raw_parts(s.bitmap.buffer.offset((y * s.bitmap.pitch) as isize), w as usize));
            }
            GlyphBmp { left: s.left, top: s.top, w, h, data: GlyphData::Mask(v.into()) }
        }
    }
    /// FreeType yoksa: yazı tipi çizgisinden kendi doldurucumuzla.
    fn outline(&self, f: &Face, gid: u32, px: f32, sub: u8) -> GlyphBmp {
        use crate::gfx::{IRect, Point};
        struct B {
            p: Vec<Vec<Point>>,
            k: f32,
            dx: f32,
        }
        impl B {
            fn at(&self, x: f32, y: f32) -> Point {
                Point::new(x * self.k + self.dx, -y * self.k)
            }
            fn last(&self) -> Point {
                self.p.last().and_then(|p| p.last()).copied().unwrap_or_default()
            }
            fn push(&mut self, p: Point) {
                if let Some(l) = self.p.last_mut() {
                    l.push(p);
                }
            }
        }
        impl rustybuzz::ttf_parser::OutlineBuilder for B {
            fn move_to(&mut self, x: f32, y: f32) {
                let p = self.at(x, y);
                self.p.push(vec![p]);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                let p = self.at(x, y);
                self.push(p);
            }
            fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
                let (a, b, c) = (self.last(), self.at(x1, y1), self.at(x, y));
                for i in 1..=8 {
                    let t = i as f32 / 8.0;
                    let u = 1.0 - t;
                    self.push(Point::new(u * u * a.x + 2.0 * u * t * b.x + t * t * c.x, u * u * a.y + 2.0 * u * t * b.y + t * t * c.y));
                }
            }
            fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
                let (a, b, c, d) = (self.last(), self.at(x1, y1), self.at(x2, y2), self.at(x, y));
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    let u = 1.0 - t;
                    let m = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
                    self.push(Point::new(m(a.x, b.x, c.x, d.x), m(a.y, b.y, c.y, d.y)));
                }
            }
            fn close(&mut self) {}
        }
        let mut b = B { p: Vec::new(), k: px / f.upem, dx: sub as f32 / 4.0 };
        f.hb.outline_glyph(rustybuzz::ttf_parser::GlyphId(gid as u16), &mut b);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in b.p.iter().flatten() {
            x0 = x0.min(p.x);
            x1 = x1.max(p.x);
            y0 = y0.min(p.y);
            y1 = y1.max(p.y);
        }
        if x0 > x1 {
            return GlyphBmp { left: 0, top: 0, w: 0, h: 0, data: GlyphData::Mask(Box::new([])) };
        }
        let r = IRect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
        let m = crate::paint::rasterize(&b.p, r);
        GlyphBmp { left: r.x0, top: -r.y0, w: r.w(), h: r.h(), data: GlyphData::Mask(m.into()) }
    }
}

// ---------------------------------------------------------------- yerleşim

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Wrap {
    #[default]
    None,
    Word,
    WordChar,
    Char,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ellipsize {
    #[default]
    None,
    Start,
    Middle,
    End,
}

#[derive(Clone)]
struct Glyph {
    face: Rc<Face>,
    gid: u32,
    /// Satır başına göre konum ve ilerleme (mantıksal piksel).
    x: f32,
    dx: f32,
    dy: f32,
    adv: f32,
    /// Metindeki bayt konumu.
    at: usize,
    size: f32,
}
pub struct Line {
    pub start: usize,
    pub end: usize,
    pub width: f32,
    pub y: f32,
    glyphs: Vec<Glyph>,
}
/// Yerleştirilmiş metin; satır yüksekliği yazı tipinin çıkış + iniş değeridir.
pub struct Layout {
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub line_height: f32,
}

/// Biçim parçası: `[start, end)` bayt aralığı kendi ağırlığıyla yazılır.
#[derive(Clone, PartialEq, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub weight: u16,
}

/// (çıkış, iniş) mantıksal piksel.
pub fn metrics(font: &Font) -> (f32, f32) {
    FONTS.with(|f| match f.primary(font) {
        // FreeType gibi: üst ve alt pay ayrı ayrı yukarı yuvarlanır.
        Some(p) => ((p.ascent * font.size / p.upem).ceil(), (p.descent * font.size / p.upem).ceil()),
        None => (font.size * 0.9, font.size * 0.3),
    })
}
/// Rakam ve harf ortalama genişliği (Pango'nun yaklaşık karakter genişliği karşılığı).
pub fn char_width(font: &Font) -> f32 {
    let a = layout("aaaaeeeeiiiinnnnrrrrllllttttkkkkmmssuu  ", font, &[], None, Wrap::None, Ellipsize::None, None);
    let d = layout("0123456789", font, &[], None, Wrap::None, Ellipsize::None, None);
    (a.width / 40.0).max(d.width / 10.0)
}

fn rtl(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff)
}

fn shape(fs: &Fonts, text: &str, range: std::ops::Range<usize>, font: &Font) -> Vec<Glyph> {
    let Some(prim) = fs.primary(font) else { return Vec::new() };
    let mut out: Vec<Glyph> = Vec::new();
    // Aynı yazı tipi ve yöndeki parçalar birlikte şekillenir.
    let mut runs: Vec<(usize, usize, Rc<Face>, bool)> = Vec::new();
    for (i, c) in text[range.clone()].char_indices() {
        let i = range.start + i;
        let (mut f, mut r) = (fs.face_for(c, font, &prim), rtl(c));
        if let Some(l) = runs.last() {
            if c.is_whitespace() || matches!(c, '\u{200d}' | '\u{fe0f}') {
                (f, r) = (l.2.clone(), l.3);
            }
        }
        match runs.last_mut() {
            Some(l) if Rc::ptr_eq(&l.2, &f) && l.3 == r => l.1 = i + c.len_utf8(),
            _ => runs.push((i, i + c.len_utf8(), f, r)),
        }
    }
    let mut x = 0.0;
    let mut buf = rustybuzz::UnicodeBuffer::new();
    for (a, b, face, r) in runs {
        buf.push_str(&text[a..b]);
        buf.guess_segment_properties();
        buf.set_direction(if r { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
        let mut feats = Vec::new();
        if font.tnum {
            feats.push(rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(b"tnum"), 1, ..));
        }
        let g = rustybuzz::shape(&face.hb, &feats, buf);
        let k = font.size / face.upem;
        for (i, p) in g.glyph_infos().iter().zip(g.glyph_positions()) {
            // Pango gibi: harf konumları tam piksele yuvarlanır.
            let adv = (p.x_advance as f32 * k).round();
            out.push(Glyph {
                face: face.clone(),
                gid: i.glyph_id,
                x,
                dx: (p.x_offset as f32 * k).round(),
                dy: (p.y_offset as f32 * k).round(),
                adv,
                at: a + i.cluster as usize,
                size: font.size,
            });
            x += adv;
        }
        buf = g.clear();
    }
    out
}

/// Metni yerleştirir. `width` satır genişliği sınırıdır; `max_lines` aşılırsa son satır kısaltılır.
pub fn layout(text: &str, font: &Font, spans: &[Span], width: Option<f32>, wrap: Wrap, ell: Ellipsize, max_lines: Option<usize>) -> Layout {
    let (asc, desc) = metrics(font);
    let lh = asc + desc;
    FONTS.with(|fs| {
        let mut lines: Vec<Line> = Vec::new();
        let shape_all = |a: usize, b: usize| -> Vec<Glyph> {
            if spans.is_empty() {
                return shape(fs, text, a..b, font);
            }
            let mut cut: Vec<usize> = vec![a, b];
            cut.extend(spans.iter().flat_map(|s| [s.start, s.end]).filter(|p| *p > a && *p < b));
            cut.sort_unstable();
            cut.dedup();
            let mut v: Vec<Glyph> = Vec::new();
            let mut x = 0.0;
            for w in cut.windows(2) {
                let f = spans.iter().find(|s| s.start <= w[0] && w[1] <= s.end).map_or(*font, |s| Font { weight: s.weight, ..*font });
                let mut g = shape(fs, text, w[0]..w[1], &f);
                let end = g.iter().map(|g| g.adv).sum::<f32>();
                g.iter_mut().for_each(|g| g.x += x);
                x += end;
                v.extend(g);
            }
            v
        };
        let w_of = |g: &[Glyph]| g.iter().map(|g| g.adv).sum::<f32>();
        let mut p0 = 0;
        for para in text.split('\n') {
            let (a, b) = (p0, p0 + para.len());
            p0 = b + 1;
            let g = shape_all(a, b);
            let total = w_of(&g);
            let max = width.unwrap_or(f32::MAX) + 0.02;
            if total <= max || wrap == Wrap::None {
                lines.push(Line { start: a, end: b, width: total, y: 0.0, glyphs: g });
                continue;
            }
            // Açgözlü kırma; aday konumlar boşluk sonrası ve tire/eğik çizgi sonrası.
            let mut start = 0usize;
            while start < g.len() {
                let mut x = 0.0;
                let mut last: Option<usize> = None;
                let mut i = start;
                while i < g.len() {
                    let c = text[g[i].at..].chars().next().unwrap_or(' ');
                    if i > start {
                        let pc = text[..g[i].at].chars().next_back().unwrap_or(' ');
                        let after = pc == ' ' && c != ' ' || (matches!(pc, '-' | '/' | '–' | '—') && c.is_alphabetic()) || (c as u32) >= 0x2e80 && (c as u32) < 0xfb00;
                        if after && wrap != Wrap::Char {
                            last = Some(i);
                        }
                    }
                    if x + g[i].adv > max && c != ' ' && i > start {
                        break;
                    }
                    x += g[i].adv;
                    i += 1;
                }
                let mut end = if i >= g.len() {
                    g.len()
                } else {
                    match (last, wrap) {
                        (Some(l), _) => l,
                        (None, Wrap::Word) => {
                            // Kelime sığmıyor: taşsa da bölünmez.
                            let mut j = i;
                            while j < g.len() && !text[..g[j].at].ends_with(' ') {
                                j += 1;
                            }
                            j
                        }
                        _ => i,
                    }
                };
                if end <= start {
                    end = start + 1;
                }
                let x0 = g[start].x;
                let mut l: Vec<Glyph> = g[start..end].to_vec();
                l.iter_mut().for_each(|q| q.x -= x0);
                let (sa, sb) = (g[start].at, g.get(end).map_or(b, |q| q.at));
                // Satır sonu boşluğu genişliğe katılmaz.
                let trail: f32 = l.iter().rev().take_while(|q| text[q.at..].starts_with(' ')).map(|q| q.adv).sum();
                lines.push(Line { start: sa, end: sb, width: w_of(&l) - trail, y: 0.0, glyphs: l });
                start = end;
            }
        }
        // Satır sınırı ve kısaltma.
        let mut force = false;
        if let Some(m) = max_lines {
            if lines.len() > m && m > 0 {
                let end = lines.last().map_or(0, |l| l.end);
                lines.truncate(m);
                if ell != Ellipsize::None {
                    let l = lines.last_mut().unwrap();
                    l.end = end;
                    l.glyphs = shape_all(l.start, end);
                    l.width = w_of(&l.glyphs);
                    force = true;
                }
            }
        }
        if let (Some(max), true) = (width, ell != Ellipsize::None) {
            for l in &mut lines {
                if l.width <= max + 0.02 && !force {
                    continue;
                }
                if l.width <= max + 0.02 {
                    continue;
                }
                let dots = shape(fs, "…", 0..3, &font_at(font, spans, l.start));
                let dw = w_of(&dots);
                let room = (max - dw).max(0.0);
                let g = std::mem::take(&mut l.glyphs);
                let take_front = |lim: f32| {
                    let mut x = 0.0;
                    let mut n = 0;
                    while n < g.len() && x + g[n].adv <= lim {
                        x += g[n].adv;
                        n += 1;
                    }
                    while n > 0 && text[g[n - 1].at..].starts_with(' ') {
                        n -= 1;
                        x -= g[n].adv;
                    }
                    (n, x)
                };
                let (n, x) = match ell {
                    Ellipsize::End => take_front(room),
                    Ellipsize::Middle => take_front(room / 2.0),
                    _ => (0, 0.0),
                };
                let mut v: Vec<Glyph> = g[..n].to_vec();
                let at = g.get(n).map_or(l.end, |q| q.at);
                for mut d in dots {
                    d.x += x;
                    d.at = at;
                    v.push(d);
                }
                let mut x = x + dw;
                if ell != Ellipsize::End {
                    let mut k = g.len();
                    let mut back = 0.0;
                    while k > n && x + back + g[k - 1].adv <= max {
                        k -= 1;
                        back += g[k].adv;
                    }
                    for q in &g[k..] {
                        let mut q = q.clone();
                        q.x = x;
                        x += q.adv;
                        v.push(q);
                    }
                }
                l.width = x;
                l.glyphs = v;
            }
        }
        for (i, l) in lines.iter_mut().enumerate() {
            l.y = i as f32 * lh;
        }
        Layout {
            width: lines.iter().map(|l| l.width).fold(0.0, f32::max),
            height: lines.len() as f32 * lh,
            lines,
            ascent: asc,
            line_height: lh,
        }
    })
}
fn font_at(font: &Font, spans: &[Span], at: usize) -> Font {
    spans.iter().find(|s| s.start <= at && at < s.end).map_or(*font, |s| Font { weight: s.weight, ..*font })
}

impl Layout {
    /// `align` 0..1: satırların `width` içindeki yatay yeri.
    pub fn draw(&self, p: &mut Painter, x: f32, y: f32, width: f32, align: f32, c: &RGBA) {
        let clip = p.clip_bounds();
        let s = p.scale_factor();
        let col = c.premul();
        FONTS.with(|fs| {
            for l in &self.lines {
                if y + l.y > clip.b() || y + l.y + self.line_height < clip.y {
                    continue;
                }
                let lx = x + (width - l.width).max(0.0) * align;
                let (bx, by) = p.to_dev(lx, y + l.y + self.ascent);
                let by = by.round();
                for g in &l.glyphs {
                    let gx = bx + (g.x + g.dx) * s;
                    let mut ix = gx.floor();
                    let mut sub = ((gx - ix) * 4.0).round() as u8;
                    if sub == 4 {
                        sub = 0;
                        ix += 1.0;
                    }
                    if g.face.color {
                        sub = 0;
                    }
                    let b = fs.glyph(&g.face, g.gid, g.size * s, sub);
                    if b.w == 0 {
                        continue;
                    }
                    let (dx, dy) = (ix as i32 + b.left, (by - g.dy * s).round() as i32 - b.top);
                    match &b.data {
                        GlyphData::Mask(m) => p.glyph(dx, dy, b.w, b.h, m, col),
                        GlyphData::Color(m) => p.bitmap(dx, dy, b.w, b.h, m, c.a),
                    }
                }
            }
        });
    }
    /// Bayt konumunun satır içi x'i (tek satırlık metinler ve seçim için).
    pub fn x_at(&self, line: usize, at: usize) -> f32 {
        let l = &self.lines[line];
        for g in &l.glyphs {
            if g.at >= at {
                return g.x;
            }
        }
        l.glyphs.last().map_or(0.0, |g| g.x + g.adv)
    }
    /// x konumuna en yakın bayt sınırı.
    pub fn index_at(&self, line: usize, x: f32) -> usize {
        let l = &self.lines[line];
        for (i, g) in l.glyphs.iter().enumerate() {
            if x < g.x + g.adv / 2.0 {
                return g.at;
            }
            if x < g.x + g.adv {
                return l.glyphs[i + 1..].iter().map(|q| q.at).find(|a| *a > g.at).unwrap_or(l.end);
            }
        }
        l.end
    }
}

/// Pango işaretlemesinin kullanılan alt kümesi: `<b>`, varlıklar; öteki etiketler atılır.
pub fn parse_markup(s: &str) -> (String, Vec<Span>) {
    let mut out = String::with_capacity(s.len());
    let mut spans = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut r = s;
    while let Some(i) = r.find(['<', '&']) {
        out.push_str(&r[..i]);
        r = &r[i..];
        if r.starts_with('<') {
            let Some(e) = r.find('>') else { break };
            match &r[1..e] {
                "b" => open.push(out.len()),
                "/b" => {
                    if let Some(st) = open.pop() {
                        spans.push(Span { start: st, end: out.len(), weight: 700 });
                    }
                }
                _ => {}
            }
            r = &r[e + 1..];
        } else {
            let Some(e) = r.find(';') else {
                out.push('&');
                r = &r[1..];
                continue;
            };
            let c = match &r[1..e] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                h if h.starts_with("#x") => u32::from_str_radix(&h[2..], 16).ok().and_then(char::from_u32),
                d if d.starts_with('#') => d[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            match c {
                Some(c) => {
                    out.push(c);
                    r = &r[e + 1..];
                }
                None => {
                    out.push('&');
                    r = &r[1..];
                }
            }
        }
    }
    out.push_str(r);
    (out, spans)
}
