//! graphene / gsk / gdk'nın kullanılan küçük parçaları: geometri, renk, doku, yol.

use std::cell::RefCell;
use std::path::Path as FsPath;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }
    pub fn x(&self) -> f32 {
        self.x
    }
    pub fn y(&self) -> f32 {
        self.y
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn x(&self) -> f32 {
        self.x
    }
    pub fn y(&self) -> f32 {
        self.y
    }
    pub fn width(&self) -> f32 {
        self.w
    }
    pub fn height(&self) -> f32 {
        self.h
    }
    pub fn r(&self) -> f32 {
        self.x + self.w
    }
    pub fn b(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, t: f32, r: f32, b: f32, l: f32) -> Rect {
        Rect { x: self.x + l, y: self.y + t, w: (self.w - l - r).max(0.0), h: (self.h - t - b).max(0.0) }
    }
    pub fn grow(&self, d: f32) -> Rect {
        self.inset(-d, -d, -d, -d)
    }
    pub fn shift(&self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.r() && y < self.b()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.r() && o.x < self.r() && self.y < o.b() && o.y < self.b()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect { x, y, w: (self.r().min(o.r()) - x).max(0.0), h: (self.b().min(o.b()) - y).max(0.0) }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.w <= 0.0 || self.h <= 0.0 {
            return *o;
        }
        if o.w <= 0.0 || o.h <= 0.0 {
            return *self;
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect { x, y, w: self.r().max(o.r()) - x, h: self.b().max(o.b()) - y }
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// Tam sayılı aygıt pikseli dikdörtgeni (sağ ve alt hariç).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}
impl IRect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        IRect { x0, y0, x1, y1 }
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }
    pub fn shift(&self, dx: i32, dy: i32) -> IRect {
        IRect { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }
    pub fn area(&self) -> i64 {
        if self.is_empty() { 0 } else { self.w() as i64 * self.h() as i64 }
    }
    pub fn intersect(&self, o: &IRect) -> IRect {
        IRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        IRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    /// Verilen dikdörtgeni kapsayan en küçük tam sayılı dikdörtgen.
    pub fn cover(r: &Rect) -> IRect {
        IRect { x0: r.x.floor() as i32, y0: r.y.floor() as i32, x1: r.r().ceil() as i32, y1: r.b().ceil() as i32 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RGBA {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
impl RGBA {
    pub const BLACK: RGBA = RGBA { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub const WHITE: RGBA = RGBA { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const TRANSPARENT: RGBA = RGBA { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        RGBA { r, g, b, a }
    }
    pub fn red(&self) -> f32 {
        self.r
    }
    pub fn green(&self) -> f32 {
        self.g
    }
    pub fn blue(&self) -> f32 {
        self.b
    }
    pub fn alpha(&self) -> f32 {
        self.a
    }
    pub fn with_alpha(&self, a: f32) -> Self {
        RGBA { a, ..*self }
    }
    pub fn mul_alpha(&self, a: f32) -> Self {
        RGBA { a: self.a * a, ..*self }
    }
    pub fn parse(s: impl AsRef<str>) -> Result<RGBA, crate::glib::BoolError> {
        crate::css::parse_color_literal(s.as_ref()).ok_or_else(|| crate::glib::BoolError(format!("renk değil: {}", s.as_ref())))
    }
    pub fn to_str(&self) -> String {
        let b = |v: f32| (v * 255.0).round() as i32;
        if self.a >= 0.999 { format!("rgb({},{},{})", b(self.r), b(self.g), b(self.b)) } else { format!("rgba({},{},{},{})", b(self.r), b(self.g), b(self.b), self.a) }
    }
    /// Ön çarpılmış BGRA (bellekte B,G,R,A; u32 olarak 0xAARRGGBB).
    pub fn premul(&self) -> u32 {
        let a = self.a.clamp(0.0, 1.0);
        let c = |v: f32| ((v.clamp(0.0, 1.0) * a * 255.0) + 0.5) as u32;
        (((a * 255.0 + 0.5) as u32) << 24) | (c(self.r) << 16) | (c(self.g) << 8) | c(self.b)
    }
    pub fn lerp(&self, o: &RGBA, t: f32) -> RGBA {
        // Saydamlıkla ön çarpılmış karışım; saydam uçta renk tonu kaymaz.
        let a = self.a + (o.a - self.a) * t;
        if a <= 0.0 {
            return RGBA::TRANSPARENT;
        }
        let m = |x: f32, y: f32| (x * self.a + (y * o.a - x * self.a) * t) / a;
        RGBA { r: m(self.r, o.r), g: m(self.g, o.g), b: m(self.b, o.b), a }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rectangle {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rectangle {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rectangle { x, y, w, h }
    }
    pub fn x(&self) -> i32 {
        self.x
    }
    pub fn y(&self) -> i32 {
        self.y
    }
    pub fn width(&self) -> i32 {
        self.w
    }
    pub fn height(&self) -> i32 {
        self.h
    }
}

// ---------------------------------------------------------------- doku

/// Kayıpsız satır sıkıştırması: metin sayfalarında ham RGB'nin onda biri kadar yer tutar.
///
/// Her satır paketlerden oluşur: `u16` başlık (üst bit: tekrar), ardından tek piksel (tekrar) ya da
/// `n` piksel (düz). Sıkışmayan (fotoğraflı) içerik ham saklanır.
#[derive(Clone)]
pub struct Rle {
    data: Vec<u8>,
    rows: Vec<u32>,
}
impl Rle {
    pub fn encode(px: &[u8], w: usize, h: usize, stride: usize) -> Option<Rle> {
        let budget = w * h * 3 * 3 / 4;
        let mut data: Vec<u8> = Vec::with_capacity(w * h * 3 / 8);
        let mut rows: Vec<u32> = Vec::with_capacity(h + 1);
        let mut prev: Option<(usize, usize)> = None;
        for y in 0..h {
            let row = &px[y * stride..y * stride + w * 3];
            // Önceki satırın aynısı ise yalnız adresi paylaşılır.
            if y > 0 && row == &px[(y - 1) * stride..(y - 1) * stride + w * 3] {
                if let Some((s, _)) = prev {
                    rows.push(s as u32);
                    continue;
                }
            }
            let start = data.len();
            let p = |i: usize| [row[i * 3], row[i * 3 + 1], row[i * 3 + 2]];
            let mut x = 0;
            let mut lit = 0;
            let flush = |data: &mut Vec<u8>, a: usize, b: usize| {
                let mut a = a;
                while a < b {
                    let n = (b - a).min(0x7fff);
                    data.extend_from_slice(&(n as u16).to_le_bytes());
                    data.extend_from_slice(&row[a * 3..(a + n) * 3]);
                    a += n;
                }
            };
            while x < w {
                let c = p(x);
                let mut n = 1;
                while x + n < w && n < 0x7fff && p(x + n) == c {
                    n += 1;
                }
                if n >= 3 {
                    flush(&mut data, lit, x);
                    data.extend_from_slice(&(n as u16 | 0x8000).to_le_bytes());
                    data.extend_from_slice(&c);
                    lit = x + n;
                }
                x += n;
            }
            flush(&mut data, lit, w);
            if data.len() > budget {
                return None;
            }
            rows.push(start as u32);
            prev = Some((start, data.len()));
        }
        data.shrink_to_fit();
        Some(Rle { data, rows })
    }
    pub fn size(&self) -> usize {
        self.data.len() + self.rows.len() * 4
    }
    /// Satırın `[x0, x1)` aralığını BGRA (opak) olarak `out`'a yazar; `tint` verilirse renkler
    /// onunla çevrilir (tek renkli uzun parçalarda bir kez hesaplanır).
    pub fn row(&self, y: usize, x0: usize, x1: usize, out: &mut [u32], tint: Option<&Tint>) {
        let mut at = self.rows[y] as usize;
        let mut x = 0;
        while x < x1 {
            let h = u16::from_le_bytes([self.data[at], self.data[at + 1]]);
            at += 2;
            let n = (h & 0x7fff) as usize;
            let (a, b) = (x.max(x0), (x + n).min(x1));
            if h & 0x8000 != 0 {
                if a < b {
                    let mut c = [rgb(&self.data[at..at + 3])];
                    if let Some(t) = tint {
                        t.apply(&mut c);
                    }
                    out[a - x0..b - x0].fill(c[0]);
                }
                at += 3;
            } else {
                if a < b {
                    let s = &self.data[at + (a - x) * 3..at + (b - x) * 3];
                    let out = &mut out[a - x0..b - x0];
                    for (o, p) in out.iter_mut().zip(s.chunks_exact(3)) {
                        *o = rgb(p);
                    }
                    if let Some(t) = tint {
                        t.apply(out);
                    }
                }
                at += n * 3;
            }
            x += n;
        }
    }
}
#[inline(always)]
fn rgb(p: &[u8]) -> u32 {
    0xff00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
}

/// Çizerken uygulanan sabit noktalı (Q12) renk dönüşümü: `c' = (off + m·rgb) >> 12`, 0–255'e kırpılır.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tint {
    /// Satırlar r, g, b; katsayılar × 4096.
    pub m: [[i32; 3]; 3],
    pub off: [i32; 3],
}
impl Tint {
    /// Opak BGRA pikselleri yerinde çevirir.
    pub fn apply(&self, px: &mut [u32]) {
        #[cfg(target_arch = "x86_64")]
        if self.m.iter().flatten().all(|v| i16::try_from(*v).is_ok()) {
            return self.apply_sse2(px);
        }
        self.apply_plain(px);
    }
    fn apply_plain(&self, px: &mut [u32]) {
        for p in px {
            let (r, g, b) = ((*p >> 16 & 255) as i32, (*p >> 8 & 255) as i32, (*p & 255) as i32);
            let c = |i: usize| ((self.off[i] + self.m[i][0] * r + self.m[i][1] * g + self.m[i][2] * b) >> 12).clamp(0, 255) as u32;
            *p = 0xff00_0000 | c(0) << 16 | c(1) << 8 | c(2);
        }
    }
    /// `apply_plain` ile aynı sonuç, dört piksel birden. Katsayılar 16 bite sığmalı.
    #[cfg(target_arch = "x86_64")]
    fn apply_sse2(&self, px: &mut [u32]) {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 her x86_64 işlemcide vardır; okuma ve yazma dört `u32`'lik dilimin içindedir.
        unsafe {
            let pair = |a: i32, b: i32| _mm_set1_epi32((a & 0xffff) | b << 16);
            let rg: [__m128i; 3] = std::array::from_fn(|i| pair(self.m[i][0], self.m[i][1]));
            let b0: [__m128i; 3] = std::array::from_fn(|i| pair(self.m[i][2], 0));
            let off: [__m128i; 3] = std::array::from_fn(|i| _mm_set1_epi32(self.off[i]));
            let (lo, mid, full) = (_mm_set1_epi32(0xff), _mm_set1_epi32(0xff00), _mm_set1_epi32(255));
            let four = |p: &mut [u32; 4]| {
                let v = _mm_loadu_si128(p.as_ptr().cast());
                let vrg = _mm_or_si128(_mm_and_si128(_mm_srli_epi32::<16>(v), lo), _mm_slli_epi32::<8>(_mm_and_si128(v, mid)));
                let vb = _mm_and_si128(v, lo);
                let c = |i: usize| {
                    let s = _mm_add_epi32(_mm_madd_epi16(vrg, rg[i]), _mm_madd_epi16(vb, b0[i]));
                    _mm_srai_epi32::<12>(_mm_add_epi32(s, off[i]))
                };
                // b×4 r×4 g×4 a×4 → bgra×4
                let q = _mm_packus_epi16(_mm_packs_epi32(c(2), c(0)), _mm_packs_epi32(c(1), full));
                let q = _mm_unpacklo_epi8(q, _mm_srli_si128::<8>(q));
                let q = _mm_unpacklo_epi16(q, _mm_srli_si128::<8>(q));
                _mm_storeu_si128(p.as_mut_ptr().cast(), q);
            };
            let mut it = px.chunks_exact_mut(4);
            for p in &mut it {
                four(p.try_into().unwrap());
            }
            let rest = it.into_remainder();
            if !rest.is_empty() {
                let mut p = [0u32; 4];
                p[..rest.len()].copy_from_slice(rest);
                four(&mut p);
                rest.copy_from_slice(&p[..rest.len()]);
            }
        }
    }
}

/// Dokuyu çizerken uygulanacak renk dönüşümü ve özgün kalacak `[x0, y0, x1, y1]` dikdörtgenleri.
struct Tinted {
    tint: Tint,
    keep: Vec<[i32; 4]>,
}

pub enum Pixels {
    /// R8G8B8, `stride` baytlık satırlar.
    Rgb(crate::glib::Bytes, usize),
    Rle(Rc<Rle>),
    /// Ön çarpılmış BGRA.
    Argb(Vec<u32>),
}
/// Çizerin ön çarpılmış ARGB pikselini düz RGBA bileşenlerine dönüştürür.
pub(crate) fn straight_rgba(p: u32) -> [u8; 4] {
    let a = p >> 24;
    let u = |v: u32| if a == 0 { 0 } else { ((v * 255 + a / 2) / a).min(255) as u8 };
    [u(p >> 16 & 255), u(p >> 8 & 255), u(p & 255), a as u8]
}

pub struct TextureData {
    pub w: i32,
    pub h: i32,
    pub px: Pixels,
}
#[derive(Clone)]
pub struct Texture(pub(crate) Rc<TextureData>, Option<Rc<Tinted>>);
impl Texture {
    fn new(w: i32, h: i32, px: Pixels) -> Self {
        Texture(Rc::new(TextureData { w, h, px }), None)
    }
    /// Aynı pikseller, çizerken `tint` ile renklendirilmiş; `keep` içindeki pikseller özgün kalır.
    /// Yalnız opak dokular için.
    pub fn tinted(&self, tint: Tint, keep: Vec<[i32; 4]>) -> Texture {
        debug_assert!(self.opaque());
        Texture(self.0.clone(), Some(Rc::new(Tinted { tint, keep })))
    }
    pub fn width(&self) -> i32 {
        self.0.w
    }
    pub fn height(&self) -> i32 {
        self.0.h
    }
    pub fn from_rgb(w: i32, h: i32, data: crate::glib::Bytes, stride: usize) -> Self {
        Texture::new(w, h, Pixels::Rgb(data, stride))
    }
    pub fn from_rle(w: i32, h: i32, r: Rle) -> Self {
        Texture::new(w, h, Pixels::Rle(Rc::new(r)))
    }
    pub fn from_argb(w: i32, h: i32, px: Vec<u32>) -> Self {
        Texture::new(w, h, Pixels::Argb(px))
    }
    /// PNG dosyası.
    pub fn from_filename(p: impl AsRef<FsPath>) -> Result<Self, crate::glib::Error> {
        let f = std::fs::File::open(p).map_err(|x| crate::glib::Error(x.to_string()))?;
        Self::decode(std::io::BufReader::new(f))
    }
    pub fn from_png(d: &[u8]) -> Result<Self, crate::glib::Error> {
        Self::decode(std::io::Cursor::new(d))
    }
    fn decode(r: impl std::io::BufRead + std::io::Seek) -> Result<Self, crate::glib::Error> {
        let e = |e: &dyn std::fmt::Display| crate::glib::Error(e.to_string());
        let mut d = png::Decoder::new(r);
        d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut r = d.read_info().map_err(|x| e(&x))?;
        let mut buf = vec![0u8; r.output_buffer_size().ok_or_else(|| crate::glib::Error("resim çok büyük".into()))?];
        let i = r.next_frame(&mut buf).map_err(|x| e(&x))?;
        let (w, h) = (i.width as usize, i.height as usize);
        buf.truncate(i.buffer_size());
        Ok(match i.color_type {
            png::ColorType::Rgb => Self::from_rgb(w as i32, h as i32, crate::glib::Bytes::from_owned(buf), i.line_size),
            t => {
                let n = t.samples();
                let mut px = Vec::with_capacity(w * h);
                for row in buf.chunks_exact(i.line_size) {
                    for p in row.chunks_exact(n) {
                        let (r, g, b, a) = match n {
                            1 => (p[0], p[0], p[0], 255),
                            2 => (p[0], p[0], p[0], p[1]),
                            _ => (p[0], p[1], p[2], p[3]),
                        };
                        let m = |v: u8| (v as u32 * a as u32 + 127) / 255;
                        px.push((a as u32) << 24 | m(r) << 16 | m(g) << 8 | m(b));
                    }
                }
                Self::from_argb(w as i32, h as i32, px)
            }
        })
    }
    /// Bellekte tuttuğu piksel baytı.
    pub fn bytes(&self) -> usize {
        match &self.0.px {
            Pixels::Rgb(_, s) => s * self.0.h as usize,
            Pixels::Rle(r) => r.size(),
            Pixels::Argb(v) => v.len() * 4,
        }
    }
    /// `[x0, x1)` aralığını BGRA olarak okur.
    pub fn row(&self, y: usize, x0: usize, x1: usize, out: &mut [u32]) {
        let Some(t) = &self.1 else { return self.plain_row(y, x0, x1, out, None) };
        // Bu satırda özgün kalacak aralıklar.
        let mut keep: Vec<(usize, usize)> = Vec::new();
        for r in &t.keep {
            if (r[1]..r[3]).contains(&(y as i32)) {
                let c = |v: i32| (v.max(0) as usize).clamp(x0, x1);
                if c(r[0]) < c(r[2]) {
                    keep.push((c(r[0]), c(r[2])));
                }
            }
        }
        if keep.is_empty() {
            return self.plain_row(y, x0, x1, out, Some(&t.tint));
        }
        self.plain_row(y, x0, x1, out, None);
        keep.sort_unstable();
        let mut x = x0;
        for (a, b) in keep {
            if a > x {
                t.tint.apply(&mut out[x - x0..a - x0]);
            }
            x = x.max(b);
        }
        t.tint.apply(&mut out[x - x0..x1 - x0]);
    }
    fn plain_row(&self, y: usize, x0: usize, x1: usize, out: &mut [u32], tint: Option<&Tint>) {
        match &self.0.px {
            Pixels::Rgb(b, stride) => {
                let b: &[u8] = (*b.0).as_ref();
                let s = &b[y * stride + x0 * 3..y * stride + x1 * 3];
                let out = &mut out[..x1 - x0];
                for (o, p) in out.iter_mut().zip(s.chunks_exact(3)) {
                    *o = rgb(p);
                }
                if let Some(t) = tint {
                    t.apply(out);
                }
            }
            Pixels::Rle(r) => r.row(y, x0, x1, out, tint),
            Pixels::Argb(v) => {
                let w = self.0.w as usize;
                out[..x1 - x0].copy_from_slice(&v[y * w + x0..y * w + x1]);
            }
        }
    }
    pub(crate) fn opaque(&self) -> bool {
        !matches!(self.0.px, Pixels::Argb(_))
    }
    /// Alan ortalamalı küçültme / çift doğrusal büyütme ile yeni boyut.
    pub fn resized(&self, w: i32, h: i32) -> Texture {
        let (sw, sh) = (self.0.w as usize, self.0.h as usize);
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        let out = resample(self, sw, sh, w, h, 0, 0, w, h);
        Texture::from_argb(w as i32, h as i32, out)
    }
    pub fn save_to_png(&self, p: impl AsRef<FsPath>) -> Result<(), crate::glib::BoolError> {
        let e = |e: &dyn std::fmt::Display| crate::glib::BoolError(e.to_string());
        let f = std::fs::File::create(p).map_err(|x| e(&x))?;
        let (w, h) = (self.0.w as usize, self.0.h as usize);
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_compression(png::Compression::Fast);
        let mut wr = enc.write_header().map_err(|x| e(&x))?;
        let mut line = vec![0u32; w];
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            self.row(y, 0, w, &mut line);
            for p in &line {
                out.extend_from_slice(&straight_rgba(*p));
            }
        }
        wr.write_image_data(&out).map_err(|x| e(&x))
    }
}

/// Kaynak dokunun `dw`×`dh` boyutuna ölçeklenmiş hâlinin `[x0,x1)×[y0,y1)` parçası.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resample(t: &Texture, sw: usize, sh: usize, dw: usize, dh: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Vec<u32> {
    // Her eksen için: hedef piksel → (ilk kaynak, ağırlıklar 0..256)
    fn axis(s: usize, d: usize, a: usize, b: usize) -> Vec<(usize, Vec<u32>)> {
        let k = s as f64 / d as f64;
        (a..b)
            .map(|i| {
                let (lo, hi) = if k > 1.0 {
                    (i as f64 * k, (i + 1) as f64 * k)
                } else {
                    // Büyütme: iki komşu kaynak pikseli arasında doğrusal geçiş.
                    let c = (i as f64 + 0.5) * k;
                    (c - 0.5, c + 0.5)
                };
                let f = lo.floor().max(0.0) as usize;
                let l = (hi.ceil() as usize).clamp(f + 1, s.max(f + 1)).min(s);
                let mut w: Vec<f64> = (f..l.max(f + 1)).map(|p| (hi.min((p + 1) as f64) - lo.max(p as f64)).max(0.0)).collect();
                if lo < 0.0 {
                    w[0] += -lo;
                }
                if hi > s as f64 {
                    *w.last_mut().unwrap() += hi - s as f64;
                }
                let sum: f64 = w.iter().sum::<f64>().max(1e-9);
                let mut iw: Vec<u32> = w.iter().map(|v| (v / sum * 1024.0).round() as u32).collect();
                let tot: u32 = iw.iter().sum();
                let m = iw.iter().enumerate().max_by_key(|(_, v)| **v).map_or(0, |(i, _)| i);
                iw[m] = (iw[m] + 1024).saturating_sub(tot);
                (f.min(s - 1), iw)
            })
            .collect()
    }
    let xs = axis(sw, dw, x0, x1);
    let ys = axis(sh, dh, y0, y1);
    let (cx0, cx1) = (xs.first().map_or(0, |v| v.0), xs.last().map_or(sw, |v| (v.0 + v.1.len()).min(sw)));
    let n = x1 - x0;
    let mut out = Vec::with_capacity(n * (y1 - y0));
    let mut line = vec![0u32; cx1 - cx0];
    // Yatayda ölçeklenmiş kaynak satırları; büyütmede art arda kullanılan satırlar yeniden hesaplanmaz.
    let mut cache: Vec<(usize, Vec<[u32; 4]>)> = Vec::new();
    for (sy, wy) in &ys {
        let mut acc = vec![[0u32; 4]; n];
        for (j, wv) in wy.iter().enumerate() {
            let y = (sy + j).min(sh - 1);
            if *wv == 0 {
                continue;
            }
            if !cache.iter().any(|c| c.0 == y) {
                t.row(y, cx0, cx1, &mut line);
                let mut r = if cache.len() > 2 { cache.remove(0).1 } else { vec![[0u32; 4]; n] };
                for (o, (sx, wx)) in r.iter_mut().zip(&xs) {
                    let mut c = [0u32; 4];
                    for (k, w) in wx.iter().enumerate() {
                        let p = line[(sx + k).min(cx1 - 1) - cx0];
                        c[0] += (p & 255) * w;
                        c[1] += (p >> 8 & 255) * w;
                        c[2] += (p >> 16 & 255) * w;
                        c[3] += (p >> 24) * w;
                    }
                    *o = c;
                }
                cache.push((y, r));
            }
            let r = &cache.iter().find(|c| c.0 == y).unwrap().1;
            for (a, c) in acc.iter_mut().zip(r) {
                for k in 0..4 {
                    a[k] += (c[k] >> 4) * wv;
                }
            }
        }
        out.extend(acc.iter().map(|a| {
            let v = |x: u32| ((x + (1 << 15)) >> 16).min(255);
            v(a[3]) << 24 | v(a[2]) << 16 | v(a[1]) << 8 | v(a[0])
        }));
    }
    out
}

/// `resample`'ın opak dokular için hızlı biçimi: sonuç satır satır `out(satır, pikseller)` ile verilir.
/// Ağırlıklar ve ara değerler 8 bittir, piksel başına bellek ayrılmaz.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resample_opaque(t: &Texture, dw: usize, dh: usize, x0: usize, y0: usize, x1: usize, y1: usize, mut out: impl FnMut(usize, &[u8])) {
    /// Hedef piksel başına (ilk kaynak, ağırlık sayısı); toplamı 256 olan ağırlıklar art arda durur.
    fn axis(s: usize, d: usize, a: usize, b: usize) -> (Vec<(u32, u32)>, Vec<u32>) {
        let k = s as f64 / d as f64;
        let (mut at, mut ws) = (Vec::with_capacity(b - a), Vec::with_capacity((b - a) * (k.ceil() as usize + 1)));
        for i in a..b {
            let (lo, hi) = if k > 1.0 {
                (i as f64 * k, (i + 1) as f64 * k)
            } else {
                let c = (i as f64 + 0.5) * k;
                (c - 0.5, c + 0.5)
            };
            // Kenardan taşan pay ilk ve son kaynağa eklenir.
            let first = (lo.floor().max(0.0) as usize).min(s - 1);
            let last = (hi.ceil() as usize).clamp(first + 1, s);
            // Birikimli yuvarlama: ağırlıklar eksiye düşmez, toplamı her zaman 256 olur.
            let mut done = 0;
            for p in first..last {
                let h = if p + 1 == last { hi } else { (p + 1) as f64 };
                let upto = ((h - lo) / (hi - lo) * 256.0).round() as u32;
                ws.push(upto - done);
                done = upto;
            }
            at.push((first as u32, (last - first) as u32));
        }
        (at, ws)
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (sw, sh) = (t.0.w as usize, t.0.h as usize);
    let (xs, xw) = axis(sw, dw, x0, x1);
    let (ys, yw) = axis(sh, dh, y0, y1);
    let (cx0, cx1) = (xs[0].0 as usize, xs.last().map_or(sw, |v| (v.0 + v.1) as usize));
    let n = x1 - x0;
    const LANES: u64 = 0x00ff_00ff_00ff_00ff;
    let wide = |p: u32| (p as u64 | (p as u64) << 24) & LANES;
    let mut line = vec![0u32; cx1 - cx0];
    // Yatayda ölçeklenmiş son iki kaynak satırı: komşu hedef satırlar bunları paylaşır.
    let mut rows = [(usize::MAX, vec![0u8; n * 4]), (usize::MAX, vec![0u8; n * 4])];
    let (mut acc, mut px) = (vec![0u16; n * 4], vec![0u8; n * 4]);
    let mut used = 0;
    for (j, (sy, cnt)) in ys.iter().enumerate() {
        let weights = &yw[used..used + *cnt as usize];
        used += weights.len();
        let mut whole = None;
        acc.fill(128);
        for (y, &w) in (*sy as usize..).zip(weights) {
            if w == 0 {
                continue;
            }
            let i = match rows.iter().position(|r| r.0 == y) {
                Some(i) => i,
                None => {
                    t.row(y, cx0, cx1, &mut line);
                    // Yukarıdan aşağı gidilir; küçük numaralı satır bir daha gerekmez.
                    let i = usize::from(rows[0].0 != usize::MAX && (rows[1].0 == usize::MAX || rows[1].0 < rows[0].0));
                    rows[i].0 = y;
                    let mut at = 0;
                    for (o, (sx, k)) in rows[i].1.chunks_exact_mut(4).zip(&xs) {
                        let (a, k) = (*sx as usize - cx0, *k as usize);
                        let mut c = 0x0080_0080_0080_0080u64;
                        for (p, w) in line[a..a + k].iter().zip(&xw[at..at + k]) {
                            c += wide(*p) * *w as u64;
                        }
                        at += k;
                        let c = (c >> 8) & LANES;
                        o.copy_from_slice(&((c | c >> 24) as u32).to_le_bytes());
                    }
                    i
                }
            };
            if w == 256 {
                whole = Some(i);
                break;
            }
            for (a, v) in acc.iter_mut().zip(&rows[i].1) {
                *a += *v as u16 * w as u16;
            }
        }
        match whole {
            Some(i) => out(j, &rows[i].1),
            None => {
                for (o, a) in px.iter_mut().zip(&acc) {
                    *o = (*a >> 8) as u8;
                }
                out(j, &px);
            }
        }
    }
}

// ---------------------------------------------------------------- gsk

#[derive(Clone, Copy, Debug)]
pub struct RoundedRect {
    pub rect: Rect,
    /// Sol üst, sağ üst, sağ alt, sol alt.
    pub r: [f32; 4],
}
impl RoundedRect {
    pub fn from_rect(rect: Rect, r: f32) -> Self {
        RoundedRect { rect, r: [r; 4] }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScalingFilter {
    Linear,
    Nearest,
    /// Her karede yeniden ölçeklenen geçici görüntüler (yakınlaştırma sürerken eski karolar):
    /// `Linear` ile aynı yöntem, 8 bit ara değerlerle; yalnız opak dokularda ayrı yol izler.
    Fast,
}
pub enum FillRule {
    Winding,
}
pub struct Stroke(pub f32);
impl Stroke {
    pub fn new(w: f32) -> Self {
        Stroke(w)
    }
}
/// Düzleştirilmiş çokgenler (eğriler doğru parçalarına bölünür).
#[derive(Clone, Default, Debug)]
pub struct Path {
    pub polys: Vec<Vec<Point>>,
}
#[derive(Default)]
pub struct PathBuilder(RefCell<Path>);
impl PathBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn move_to(&self, x: f32, y: f32) {
        self.0.borrow_mut().polys.push(vec![Point::new(x, y)]);
    }
    pub fn line_to(&self, x: f32, y: f32) {
        if let Some(p) = self.0.borrow_mut().polys.last_mut() {
            p.push(Point::new(x, y));
        }
    }
    pub fn close(&self) {
        if let Some(p) = self.0.borrow_mut().polys.last_mut() {
            let f = p[0];
            p.push(f);
        }
    }
    pub fn add_circle(&self, c: &Point, r: f32) {
        let n = ((r * 8.0).ceil() as usize).clamp(16, 128);
        let v = (0..=n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                Point::new(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect();
        self.0.borrow_mut().polys.push(v);
    }
    pub fn to_path(self) -> Path {
        self.0.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hızlı ölçekleyici, büyütme ve küçültmede yavaş olanla (yuvarlama payı dışında) aynı sonucu verir.
    #[test]
    fn fast_resample_matches_exact() {
        let (w, h) = (97usize, 61usize);
        let mut seed = 7u32;
        let rgb: Vec<u8> = (0..w * h * 3)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if i / 3 % 11 < 5 { 255 } else { (seed >> 24) as u8 }
            })
            .collect();
        let t = Texture::from_rgb(w as i32, h as i32, crate::glib::Bytes::from_owned(rgb), w * 3);
        for (dw, dh) in [(97, 61), (98, 62), (250, 160), (900, 566), (60, 38), (31, 20), (9, 6), (1, 1)] {
            for (x0, y0, x1, y1) in [(0, 0, dw, dh), (dw / 3, dh / 4, (dw / 3 + dw / 2).max(dw / 3 + 1), (dh / 4 + dh / 2).max(dh / 4 + 1))] {
                let slow = resample(&t, w, h, dw, dh, x0, y0, x1, y1);
                let mut fast = Vec::new();
                resample_opaque(&t, dw, dh, x0, y0, x1, y1, |i, px| {
                    assert_eq!(i * (x1 - x0), fast.len());
                    fast.extend(px.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])));
                });
                assert_eq!(slow.len(), fast.len());
                for (a, b) in slow.iter().zip(&fast) {
                    assert_eq!(b >> 24, 255);
                    for s in [0, 8, 16] {
                        let d = (a >> s & 255) as i32 - (b >> s & 255) as i32;
                        // Çok küçültmede pay, ağırlıkların 8 bitlik adımından gelir.
                        assert!(d.abs() <= if dw > 8 { 4 } else { 8 }, "{dw}x{dh}: {a:08x} {b:08x}");
                    }
                }
            }
        }
    }
}
