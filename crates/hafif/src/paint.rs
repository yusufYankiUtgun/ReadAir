//! Yazılım çizici: ön çarpılmış BGRA tampona kenar yumuşatmalı dikdörtgen, gölge, doku, yazı maskesi.
//!
//! Bütün girdiler mantıksal pikseldir; çizici içeride pencere ölçeğiyle çarpar. Yuvarlak kırpma ve grup
//! saydamlığı ayrı katman açmaz: etkilenen pikseller önce saklanır, çizimden sonra geri karıştırılır.

use std::cell::RefCell;
use std::rc::Rc;

use crate::gfx::{resample, resample_opaque, FillRule, IRect, Path, Point, Rect, RoundedRect, ScalingFilter, Stroke, Texture, RGBA};

enum Op {
    Clip(IRect),
    Round { prev: IRect, rect: Rect, r: [f32; 4], saved: Vec<(IRect, Vec<u32>)> },
    Opacity { rect: IRect, saved: Vec<u32>, a: f32 },
    Shift(f32, f32),
}

pub struct Painter {
    buf: *mut u32,
    stride: usize,
    /// Tamponun yüzeydeki yeri (aygıt pikseli).
    area: IRect,
    clip: IRect,
    tx: f32,
    ty: f32,
    scale: f32,
    ops: Vec<Op>,
}

#[inline(always)]
fn over(dst: u32, src: u32) -> u32 {
    let ia = 255 - (src >> 24);
    if ia == 0 {
        return src;
    }
    let rb = (dst & 0x00ff_00ff) * ia + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let ag = ((dst >> 8) & 0x00ff_00ff) * ia + 0x0080_0080;
    let ag = (ag + ((ag >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    src.wrapping_add(rb | ag)
}
#[inline(always)]
fn scale8(c: u32, k: u32) -> u32 {
    let rb = (c & 0x00ff_00ff) * k + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let ag = ((c >> 8) & 0x00ff_00ff) * k + 0x0080_0080;
    let ag = (ag + ((ag >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    rb | ag
}
#[inline(always)]
fn mix8(a: u32, b: u32, k: u32) -> u32 {
    scale8(a, 255 - k).wrapping_add(scale8(b, k))
}

/// Yuvarlatılmış dikdörtgenin `(x, y)` pikselindeki kapsamı.
#[inline]
fn coverage(x: i32, y: i32, r: &Rect, rad: &[f32; 4]) -> f32 {
    let (fx, fy) = (x as f32, y as f32);
    let cx = fx + 0.5;
    let cy = fy + 0.5;
    let q = |rr: f32, dx: f32, dy: f32| -> f32 { (rr - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) };
    if rad[0] > 0.0 && cx < r.x + rad[0] && cy < r.y + rad[0] {
        return q(rad[0], r.x + rad[0] - cx, r.y + rad[0] - cy);
    }
    if rad[1] > 0.0 && cx > r.r() - rad[1] && cy < r.y + rad[1] {
        return q(rad[1], cx - r.r() + rad[1], r.y + rad[1] - cy);
    }
    if rad[2] > 0.0 && cx > r.r() - rad[2] && cy > r.b() - rad[2] {
        return q(rad[2], cx - r.r() + rad[2], cy - r.b() + rad[2]);
    }
    if rad[3] > 0.0 && cx < r.x + rad[3] && cy > r.b() - rad[3] {
        return q(rad[3], r.x + rad[3] - cx, cy - r.b() + rad[3]);
    }
    let ox = ((fx + 1.0).min(r.r()) - fx.max(r.x)).clamp(0.0, 1.0);
    let oy = ((fy + 1.0).min(r.b()) - fy.max(r.y)).clamp(0.0, 1.0);
    ox * oy
}

/// `y` satırında kapsamı tam olan sütun aralığı; satır kenarda ya da köşelerdeyse daralır.
fn solid(y: i32, r: &Rect, rad: &[f32; 4]) -> (i32, i32) {
    let fy = y as f32;
    if fy < r.y || fy + 1.0 > r.b() {
        return (0, 0);
    }
    let cy = fy + 0.5;
    let mut l: f32 = 0.0;
    let mut rr: f32 = 0.0;
    if cy < r.y + rad[0] {
        l = l.max(rad[0]);
    }
    if cy > r.b() - rad[3] {
        l = l.max(rad[3]);
    }
    if cy < r.y + rad[1] {
        rr = rr.max(rad[1]);
    }
    if cy > r.b() - rad[2] {
        rr = rr.max(rad[2]);
    }
    let a = (r.x + l).ceil() as i32;
    let b = (r.r() - rr).floor() as i32;
    if b > a { (a, b) } else { (0, 0) }
}

fn clamp_radii(r: &Rect, rad: &[f32; 4]) -> [f32; 4] {
    if rad.iter().all(|v| *v <= 0.0) {
        return [0.0; 4];
    }
    let mut f: f32 = 1.0;
    for (a, b, len) in [(0, 1, r.w), (3, 2, r.w), (0, 3, r.h), (1, 2, r.h)] {
        let s = rad[a] + rad[b];
        if s > len && s > 0.0 {
            f = f.min(len / s);
        }
    }
    rad.map(|v| v.max(0.0) * f)
}

fn erf(x: f32) -> f32 {
    let s = x.signum();
    let x = x.abs();
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (x * x)) * x) * x;
    let t = t * t;
    s - s / (t * t)
}

/// Gauss bulanıklığı uygulanmış yuvarlatılmış kutunun bir noktadaki değeri (Evan Wallace yöntemi).
fn blurred(px: f32, py: f32, hw: f32, hh: f32, sigma: f32, corner: f32) -> f32 {
    let (lo, hi) = (py - hh, py + hh);
    let a = (-3.0 * sigma).clamp(lo, hi);
    let b = (3.0 * sigma).clamp(lo, hi);
    const N: usize = 10;
    let step = (b - a) / N as f32;
    let mut y = a + step * 0.5;
    let mut v = 0.0;
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    let g = 1.0 / ((std::f32::consts::TAU).sqrt() * sigma);
    for _ in 0..N {
        let yy = py - y;
        let d = (hh - corner - yy.abs()).min(0.0);
        let c = hw - corner + (corner * corner - d * d).max(0.0).sqrt();
        let i = 0.5 * (erf((px + c) * k) - erf((px - c) * k));
        v += i * g * (-(y * y) / (2.0 * sigma * sigma)).exp() * step;
        y += step;
    }
    v.clamp(0.0, 1.0)
}

struct Corner {
    key: (i32, i32, i32),
    /// Köşe parçasının satır sayısı.
    rows: i32,
    m: Vec<u8>,
}
thread_local! {
    static CORNERS: RefCell<Vec<Rc<Corner>>> = const { RefCell::new(Vec::new()) };
}
fn eighth(v: f32) -> f32 {
    (v * 8.0).round() / 8.0
}
/// `rad` ve `sigma` 1/8 pikselin katı olmalı (`eighth`). Köşe parçası: `(i, j)` = kutunun köşesinden `pad` dışarıdan başlayan piksel. Kutu, üst ve alt
/// kenarın bulanıklığı birbirine karışacak kadar kısaysa (`h` > 0) parça yarım kutu boyudur.
fn corner(rad: f32, sigma: f32, h: i32) -> Rc<Corner> {
    let key = ((rad * 8.0).round() as i32, (sigma * 8.0).round() as i32, h);
    CORNERS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(i) = c.iter().position(|x| x.key == key) {
            let v = c.remove(i);
            c.push(v.clone());
            return v;
        }
        let pad = (3.0 * sigma).ceil();
        let n = (pad + rad + 3.0 * sigma).ceil() as i32 + 1;
        let half = n as f32 * 2.0;
        let hh = if h > 0 { h as f32 / 2.0 } else { half };
        let rows = if h > 0 { (h + 2 * pad as i32 + 1) / 2 } else { n };
        let mut m = Vec::with_capacity((n * rows) as usize);
        for j in 0..rows {
            for i in 0..n {
                // Yeterince büyük bir kutunun sol üst köşesi.
                let x = i as f32 + 0.5 - pad - half;
                let y = j as f32 + 0.5 - pad - hh;
                m.push((blurred(x, y, half, hh, sigma, rad.min(hh)) * 255.0 + 0.5) as u8);
            }
        }
        let v = Rc::new(Corner { key, rows, m });
        if c.len() >= 24 {
            c.remove(0);
        }
        c.push(v.clone());
        v
    })
}

impl Painter {
    /// `area` yüzeydeki aygıt pikseli alanıdır; `buf` en az `stride * area.h()` uzunlukta olmalı.
    pub(crate) fn new(buf: &mut [u32], stride: usize, area: IRect, scale: f32) -> Self {
        assert!(buf.len() >= stride * area.h().max(0) as usize && stride >= area.w().max(0) as usize);
        Painter { buf: buf.as_mut_ptr(), stride, area, clip: area, tx: 0.0, ty: 0.0, scale, ops: Vec::new() }
    }
    pub fn scale_factor(&self) -> f32 {
        self.scale
    }
    #[inline(always)]
    fn row(&mut self, y: i32) -> &mut [u32] {
        debug_assert!(y >= self.area.y0 && y < self.area.y1);
        let off = (y - self.area.y0) as usize * self.stride;
        // Güvenli: `new` tampon boyutunu denetler, y her zaman kırpma (⊆ alan) içindedir.
        unsafe { std::slice::from_raw_parts_mut(self.buf.add(off), self.area.w() as usize) }
    }
    fn dev(&self, r: &Rect) -> Rect {
        Rect { x: r.x * self.scale + self.tx, y: r.y * self.scale + self.ty, w: r.w * self.scale, h: r.h * self.scale }
    }
    /// Çizilecek yer var mı (mantıksal, geçerli kaydırmayla)?
    pub fn visible(&self, r: &Rect) -> bool {
        !IRect::cover(&self.dev(r)).intersect(&self.clip).is_empty()
    }
    /// Geçerli kırpmanın mantıksal koordinatlardaki karşılığı.
    pub fn clip_bounds(&self) -> Rect {
        Rect {
            x: (self.clip.x0 as f32 - self.tx) / self.scale,
            y: (self.clip.y0 as f32 - self.ty) / self.scale,
            w: self.clip.w().max(0) as f32 / self.scale,
            h: self.clip.h().max(0) as f32 / self.scale,
        }
    }

    // ------------------------------------------------ yığın

    pub fn translate(&mut self, p: &Point) {
        self.ops.push(Op::Shift(self.tx, self.ty));
        self.tx += p.x * self.scale;
        self.ty += p.y * self.scale;
    }
    pub fn push_clip(&mut self, r: &Rect) {
        self.ops.push(Op::Clip(self.clip));
        let d = self.dev(r);
        let c = IRect { x0: (d.x + 0.01).round() as i32, y0: (d.y + 0.01).round() as i32, x1: (d.r() + 0.01).round() as i32, y1: (d.b() + 0.01).round() as i32 };
        self.clip = self.clip.intersect(&c);
    }
    pub fn push_rounded_clip(&mut self, rr: &RoundedRect) {
        let rect = self.dev(&rr.rect);
        let r = clamp_radii(&rect, &rr.r.map(|v| v * self.scale));
        let prev = self.clip;
        self.clip = self.clip.intersect(&IRect::cover(&rect));
        let mut saved = Vec::new();
        for (i, rad) in r.iter().enumerate() {
            if *rad <= 0.0 {
                continue;
            }
            let (x, y) = match i {
                0 => (rect.x, rect.y),
                1 => (rect.r() - rad, rect.y),
                2 => (rect.r() - rad, rect.b() - rad),
                _ => (rect.x, rect.b() - rad),
            };
            let c = IRect::cover(&Rect::new(x, y, *rad, *rad)).intersect(&self.clip);
            if !c.is_empty() {
                let v = self.grab(&c);
                saved.push((c, v));
            }
        }
        self.ops.push(Op::Round { prev, rect, r, saved });
    }
    pub fn push_opacity(&mut self, a: f64) {
        let rect = self.clip;
        let saved = if rect.is_empty() { Vec::new() } else { self.grab(&rect) };
        self.ops.push(Op::Opacity { rect, saved, a: a as f32 });
    }
    /// Yalnız verilen alanı etkileyen grup saydamlığı.
    pub fn push_opacity_in(&mut self, a: f64, r: &Rect) {
        let rect = IRect::cover(&self.dev(r)).intersect(&self.clip);
        let saved = if rect.is_empty() { Vec::new() } else { self.grab(&rect) };
        self.ops.push(Op::Opacity { rect, saved, a: a as f32 });
    }
    /// İki çizim arasında geçiş: `from` söner, `to` belirir (`v`: 0 → 1). Saydam yerlerinden ikisinin
    /// de altındaki zemin görünür; sönen çizim diğerinin altında kalmaz.
    pub(crate) fn cross_fade(&mut self, v: f64, from: impl FnOnce(&mut Painter), to: impl FnOnce(&mut Painter)) {
        let c = self.clip;
        if c.is_empty() {
            return;
        }
        let w = c.w() as usize;
        let x = (c.x0 - self.area.x0) as usize;
        let base = self.grab(&c);
        from(self);
        let old = self.grab(&c);
        for (y, s) in (c.y0..c.y1).zip(base.chunks_exact(w)) {
            self.row(y)[x..x + w].copy_from_slice(s);
        }
        drop(base);
        to(self);
        let k = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        for (y, s) in (c.y0..c.y1).zip(old.chunks_exact(w)) {
            for (d, s) in self.row(y)[x..x + w].iter_mut().zip(s) {
                if *d != *s {
                    *d = mix8(*s, *d, k);
                }
            }
        }
    }
    fn grab(&mut self, c: &IRect) -> Vec<u32> {
        let mut v = Vec::with_capacity((c.w() * c.h()) as usize);
        let ax = self.area.x0;
        for y in c.y0..c.y1 {
            v.extend_from_slice(&self.row(y)[(c.x0 - ax) as usize..(c.x1 - ax) as usize]);
        }
        v
    }
    pub fn pop(&mut self) {
        let ax = self.area.x0;
        match self.ops.pop() {
            Some(Op::Clip(c)) => self.clip = c,
            Some(Op::Shift(x, y)) => {
                self.tx = x;
                self.ty = y;
            }
            Some(Op::Round { prev, rect, r, saved }) => {
                for (c, v) in saved {
                    let w = c.w() as usize;
                    for y in c.y0..c.y1 {
                        let s = &v[(y - c.y0) as usize * w..][..w];
                        let row = &mut self.row(y)[(c.x0 - ax) as usize..(c.x1 - ax) as usize];
                        for (i, (d, s)) in row.iter_mut().zip(s).enumerate() {
                            let k = coverage(c.x0 + i as i32, y, &rect, &r);
                            if k < 1.0 {
                                *d = mix8(*s, *d, (k * 255.0 + 0.5) as u32);
                            }
                        }
                    }
                }
                self.clip = prev;
            }
            Some(Op::Opacity { rect, saved, a }) => {
                let k = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                if !rect.is_empty() {
                    let w = rect.w() as usize;
                    for y in rect.y0..rect.y1 {
                        let s = &saved[(y - rect.y0) as usize * w..][..w];
                        let row = &mut self.row(y)[(rect.x0 - ax) as usize..(rect.x1 - ax) as usize];
                        for (d, s) in row.iter_mut().zip(s) {
                            if *d != *s {
                                *d = mix8(*s, *d, k);
                            }
                        }
                    }
                }
            }
            None => {}
        }
    }

    // ------------------------------------------------ dolgu

    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, c: u32) {
        let (x0, x1) = (x0.max(self.clip.x0), x1.min(self.clip.x1));
        if x0 >= x1 {
            return;
        }
        let ax = self.area.x0;
        let r = &mut self.row(y)[(x0 - ax) as usize..(x1 - ax) as usize];
        if c >> 24 == 255 {
            r.fill(c);
        } else if c != 0 {
            for d in r {
                *d = over(*d, c);
            }
        }
    }
    #[inline]
    fn dot(&mut self, x: i32, y: i32, c: u32, k: f32) {
        if k <= 0.0 || x < self.clip.x0 || x >= self.clip.x1 {
            return;
        }
        let ax = self.area.x0;
        let d = &mut self.row(y)[(x - ax) as usize];
        *d = over(*d, if k >= 1.0 { c } else { scale8(c, (k * 255.0 + 0.5) as u32) });
    }
    fn fill_dev(&mut self, r: &Rect, rad: &[f32; 4], c: u32) {
        let b = IRect::cover(r).intersect(&self.clip);
        if b.is_empty() || c == 0 {
            return;
        }
        for y in b.y0..b.y1 {
            let (a, e) = solid(y, r, rad);
            if e > a {
                self.span(y, a, e, c);
                for x in b.x0..a.min(b.x1) {
                    let k = coverage(x, y, r, rad);
                    self.dot(x, y, c, k);
                }
                for x in e.max(b.x0)..b.x1 {
                    let k = coverage(x, y, r, rad);
                    self.dot(x, y, c, k);
                }
            } else {
                for x in b.x0..b.x1 {
                    let k = coverage(x, y, r, rad);
                    self.dot(x, y, c, k);
                }
            }
        }
    }
    pub fn append_color(&mut self, c: &RGBA, r: &Rect) {
        let d = self.dev(r);
        self.fill_dev(&d, &[0.0; 4], c.premul());
    }
    pub fn fill_round(&mut self, r: &Rect, rad: [f32; 4], c: &RGBA) {
        let d = self.dev(r);
        let rad = clamp_radii(&d, &rad.map(|v| v * self.scale));
        self.fill_dev(&d, &rad, c.premul());
    }
    /// Renk işleviyle doldurma (renk geçişleri).
    pub fn fill_round_with(&mut self, r: &Rect, rad: [f32; 4], f: impl Fn(f32, f32) -> RGBA) {
        let d = self.dev(r);
        let rad = clamp_radii(&d, &rad.map(|v| v * self.scale));
        let b = IRect::cover(&d).intersect(&self.clip);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let k = coverage(x, y, &d, &rad);
                if k > 0.0 {
                    let c = f((x as f32 + 0.5 - d.x) / self.scale, (y as f32 + 0.5 - d.y) / self.scale);
                    self.dot(x, y, c.premul(), k);
                }
            }
        }
    }
    /// Dış şekil eksi iç şekil: kenarlık, dış çizgi, bulanıksız iç/dış gölge.
    pub fn fill_ring(&mut self, o: &Rect, or: [f32; 4], i: &Rect, ir: [f32; 4], c: &RGBA) {
        let (od, id) = (self.dev(o), self.dev(i));
        let or = clamp_radii(&od, &or.map(|v| v * self.scale));
        let ir = clamp_radii(&id, &ir.map(|v| v * self.scale));
        self.ring_dev(&od, &or, &id, &ir, c.premul());
    }
    fn ring_dev(&mut self, od: &Rect, or: &[f32; 4], id: &Rect, ir: &[f32; 4], c: u32) {
        let b = IRect::cover(od).intersect(&self.clip);
        if b.is_empty() || c == 0 {
            return;
        }
        let hollow = id.is_empty();
        for y in b.y0..b.y1 {
            let (sa, sb) = solid(y, od, or);
            let (ha, hb) = if hollow { (0, 0) } else { solid(y, id, ir) };
            let inner_row = !hollow && (y as f32) < id.b() && (y + 1) as f32 > id.y;
            let mut x = b.x0;
            while x < b.x1 {
                if hb > ha && x >= ha && x < hb {
                    x = hb;
                    continue;
                }
                if !inner_row && sb > sa && x >= sa && x < sb {
                    self.span(y, sa, sb, c);
                    x = sb;
                    continue;
                }
                let k = coverage(x, y, od, or) * if hollow { 1.0 } else { 1.0 - coverage(x, y, id, ir) };
                self.dot(x, y, c, k);
                x += 1;
            }
        }
    }
    /// CSS dış gölgesi; kutunun içi boyanmaz.
    #[allow(clippy::too_many_arguments)]
    pub fn shadow(&mut self, r: &Rect, rad: [f32; 4], dx: f32, dy: f32, blur: f32, spread: f32, c: &RGBA) {
        if c.a <= 0.0 {
            return;
        }
        let s = self.scale;
        let hole = self.dev(r);
        let hr = clamp_radii(&hole, &rad.map(|v| v * s));
        let sh = self.dev(&r.grow(spread).shift(dx, dy));
        let sr = clamp_radii(&sh, &hr.map(|v| if v > 0.0 { (v + spread * s).max(0.0) } else { 0.0 }));
        let sigma = blur * s / 2.0;
        let col = c.premul();
        if sigma < 0.05 {
            self.ring_dev(&sh, &sr, &hole, &hr, col);
            return;
        }
        // Köşe önbelleği 1/8 piksel adımlıdır; burada da aynı değerler kullanılmalı ki parça boyu tutsun.
        let sigma = eighth(sigma).max(0.125);
        let pad = (3.0 * sigma).ceil();
        let b = IRect::cover(&sh.grow(pad)).intersect(&self.clip);
        if b.is_empty() {
            return;
        }
        let rad0 = eighth(sr.iter().copied().fold(0.0f32, f32::max));
        let n = (pad + rad0 + 3.0 * sigma).ceil() as i32 + 1;
        // Dar kutu (köşe parçaları yatayda çakışır) doğrudan hesaplanır; kısa kutunun parçası boyuna özeldir.
        let big = sh.w + 2.0 * pad >= 2.0 * n as f32;
        let short = sh.h + 2.0 * pad < 2.0 * n as f32;
        let co = big.then(|| corner(rad0, sigma, if short { sh.h.round() as i32 } else { 0 }));
        let (x0, y0) = ((sh.x - pad).round() as i32, (sh.y - pad).round() as i32);
        let (x1, y1) = ((sh.r() + pad).round() as i32, (sh.b() + pad).round() as i32);
        let (cx, cy, hw, hh) = (sh.x + sh.w / 2.0, sh.y + sh.h / 2.0, sh.w / 2.0, sh.h / 2.0);
        let ax = self.area.x0;
        for y in b.y0..b.y1 {
            let (ha, hb) = solid(y, &hole, &hr);
            let edge = (y as f32) < hole.b() && (y + 1) as f32 > hole.y;
            let j = (y - y0).min(y1 - 1 - y);
            let mut x = b.x0;
            while x < b.x1 {
                if hb > ha && x >= ha && x < hb {
                    x = hb;
                    continue;
                }
                let mut run = 1;
                let v = if let Some(co) = &co {
                    let i = (x - x0).min(x1 - 1 - x);
                    if i < 0 || j < 0 {
                        0
                    } else {
                        if i >= n - 1 && !edge {
                            // Düz kenar: aynı değer sağ köşe parçasına kadar sürer.
                            run = (x1 - n - x).clamp(1, b.x1 - x);
                        }
                        co.m[(j.min(co.rows - 1) * n + i.min(n - 1)) as usize] as u32
                    }
                } else {
                    (blurred(x as f32 + 0.5 - cx, y as f32 + 0.5 - cy, hw, hh, sigma, rad0.min(hw).min(hh)) * 255.0 + 0.5) as u32
                };
                if v > 0 {
                    let mut p = if v == 255 { col } else { scale8(col, v) };
                    if edge {
                        let k = 1.0 - coverage(x, y, &hole, &hr);
                        if k < 1.0 {
                            p = scale8(p, (k * 255.0 + 0.5) as u32);
                        }
                    }
                    let row = &mut self.row(y)[(x - ax) as usize..(x + run - ax) as usize];
                    for d in row {
                        *d = over(*d, p);
                    }
                }
                x += run;
            }
        }
    }
    pub fn append_outset_shadow(&mut self, o: &RoundedRect, c: &RGBA, dx: f32, dy: f32, spread: f32, blur: f32) {
        self.shadow(&o.rect, o.r, dx, dy, blur, spread, c);
    }

    // ------------------------------------------------ doku

    pub fn append_texture(&mut self, t: &Texture, r: &Rect) {
        self.append_scaled_texture(t, ScalingFilter::Linear, r);
    }
    pub fn append_scaled_texture(&mut self, t: &Texture, filter: ScalingFilter, r: &Rect) {
        let d = self.dev(r);
        let (sw, sh) = (t.width() as usize, t.height() as usize);
        if sw == 0 || sh == 0 || d.is_empty() {
            return;
        }
        // Dokular piksel ızgarasına oturtulur.
        let full = IRect { x0: d.x.round() as i32, y0: d.y.round() as i32, x1: d.r().round() as i32, y1: d.b().round() as i32 };
        let b = full.intersect(&self.clip);
        if b.is_empty() {
            return;
        }
        let (dw, dh) = (full.w() as usize, full.h() as usize);
        let ax = self.area.x0;
        let (lx0, lx1) = ((b.x0 - full.x0) as usize, (b.x1 - full.x0) as usize);
        let opaque = t.opaque();
        if dw == sw && dh == sh {
            if opaque {
                for y in b.y0..b.y1 {
                    let sy = (y - full.y0) as usize;
                    let row = &mut self.row(y)[(b.x0 - ax) as usize..(b.x1 - ax) as usize];
                    t.row(sy, lx0, lx1, row);
                }
            } else {
                let mut line = vec![0u32; lx1 - lx0];
                for y in b.y0..b.y1 {
                    t.row((y - full.y0) as usize, lx0, lx1, &mut line);
                    self.blend(y, b.x0, &line);
                }
            }
            return;
        }
        if filter == ScalingFilter::Nearest {
            let mut src = vec![0u32; sw];
            let mut last = usize::MAX;
            let mut line = vec![0u32; lx1 - lx0];
            for y in b.y0..b.y1 {
                let sy = ((y - full.y0) as usize * 2 + 1) * sh / (2 * dh);
                if sy != last {
                    t.row(sy, 0, sw, &mut src);
                    for (i, o) in line.iter_mut().enumerate() {
                        *o = src[((lx0 + i) * 2 + 1) * sw / (2 * dw)];
                    }
                    last = sy;
                }
                self.blend(y, b.x0, &line);
            }
            return;
        }
        if filter == ScalingFilter::Fast && opaque {
            let (y0, y1) = ((b.y0 - full.y0) as usize, (b.y1 - full.y0) as usize);
            resample_opaque(t, dw, dh, lx0, y0, lx1, y1, |i, px| {
                let row = &mut self.row(b.y0 + i as i32)[(b.x0 - ax) as usize..(b.x1 - ax) as usize];
                for (d, s) in row.iter_mut().zip(px.chunks_exact(4)) {
                    *d = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                }
            });
            return;
        }
        let v = resample(t, sw, sh, dw, dh, lx0, (b.y0 - full.y0) as usize, lx1, (b.y1 - full.y0) as usize);
        for (i, line) in v.chunks_exact(lx1 - lx0).enumerate() {
            self.blend(b.y0 + i as i32, b.x0, line);
        }
    }
    fn blend(&mut self, y: i32, x: i32, line: &[u32]) {
        let ax = self.area.x0;
        let row = &mut self.row(y)[(x - ax) as usize..][..line.len()];
        for (d, s) in row.iter_mut().zip(line) {
            *d = over(*d, *s);
        }
    }

    // ------------------------------------------------ maske ve yol

    /// 8 bit kapsam maskesi; `(x, y)` aygıt pikseli (kaydırma dahil değil).
    fn mask_dev(&mut self, x: i32, y: i32, w: i32, h: i32, m: &[u8], c: u32) {
        let b = IRect::new(x, y, x + w, y + h).intersect(&self.clip);
        if b.is_empty() {
            return;
        }
        let ax = self.area.x0;
        for yy in b.y0..b.y1 {
            let s = &m[((yy - y) * w + b.x0 - x) as usize..((yy - y) * w + b.x1 - x) as usize];
            let row = &mut self.row(yy)[(b.x0 - ax) as usize..(b.x1 - ax) as usize];
            for (d, k) in row.iter_mut().zip(s) {
                match *k {
                    0 => {}
                    255 => *d = over(*d, c),
                    k => *d = over(*d, scale8(c, k as u32)),
                }
            }
        }
    }
    /// Mantıksal konumda, aygıt çözünürlüğünde hazırlanmış maske.
    pub(crate) fn mask(&mut self, x: f32, y: f32, w: i32, h: i32, m: &[u8], c: &RGBA) {
        let (dx, dy) = ((x * self.scale + self.tx).round() as i32, (y * self.scale + self.ty).round() as i32);
        self.mask_dev(dx, dy, w, h, m, c.premul());
    }
    /// Aygıt pikseline çevrilmiş konum (yazı çizimi alt piksel konumunu kendisi yuvarlar).
    pub(crate) fn to_dev(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale + self.tx, y * self.scale + self.ty)
    }
    pub(crate) fn glyph(&mut self, x: i32, y: i32, w: i32, h: i32, m: &[u8], c: u32) {
        self.mask_dev(x, y, w, h, m, c);
    }
    pub(crate) fn bitmap(&mut self, x: i32, y: i32, w: i32, h: i32, px: &[u32], a: f32) {
        let b = IRect::new(x, y, x + w, y + h).intersect(&self.clip);
        if b.is_empty() {
            return;
        }
        let k = (a * 255.0 + 0.5) as u32;
        let ax = self.area.x0;
        for yy in b.y0..b.y1 {
            let s = &px[((yy - y) * w + b.x0 - x) as usize..((yy - y) * w + b.x1 - x) as usize];
            let row = &mut self.row(yy)[(b.x0 - ax) as usize..(b.x1 - ax) as usize];
            for (d, s) in row.iter_mut().zip(s) {
                *d = over(*d, if k >= 255 { *s } else { scale8(*s, k) });
            }
        }
    }
    pub fn append_fill(&mut self, p: &Path, _rule: FillRule, c: &RGBA) {
        let polys: Vec<Vec<Point>> = p.polys.iter().map(|v| v.iter().map(|q| Point::new(q.x * self.scale + self.tx, q.y * self.scale + self.ty)).collect()).collect();
        let mut bb: Option<Rect> = None;
        for q in polys.iter().flatten() {
            let r = Rect::new(q.x, q.y, 0.001, 0.001);
            bb = Some(bb.map_or(r, |b| b.union(&r)));
        }
        let Some(bb) = bb else { return };
        let b = IRect::cover(&bb);
        if b.intersect(&self.clip).is_empty() || b.w() > 8192 || b.h() > 8192 {
            return;
        }
        let m = rasterize(&polys, b);
        self.mask_dev(b.x0, b.y0, b.w(), b.h(), &m, c.premul());
    }
    /// Yuvarlak uçlu ve birleşimli çizgi (piksel merkezinin çizgiye uzaklığından).
    pub fn append_stroke(&mut self, p: &Path, st: &Stroke, c: &RGBA) {
        let hw = st.0 * self.scale / 2.0;
        let c = c.premul();
        for v in &p.polys {
            let q: Vec<Point> = v.iter().map(|q| Point::new(q.x * self.scale + self.tx, q.y * self.scale + self.ty)).collect();
            let mut bb = Rect::default();
            for a in &q {
                bb = bb.union(&Rect::new(a.x, a.y, 0.001, 0.001));
            }
            let b = IRect::cover(&bb.grow(hw + 1.0)).intersect(&self.clip);
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let mut best = f32::MAX;
                    for s in q.windows(2) {
                        let (dx, dy) = (s[1].x - s[0].x, s[1].y - s[0].y);
                        let l = dx * dx + dy * dy;
                        let t = if l > 0.0 { (((px - s[0].x) * dx + (py - s[0].y) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
                        let (ex, ey) = (px - s[0].x - t * dx, py - s[0].y - t * dy);
                        best = best.min(ex * ex + ey * ey);
                    }
                    self.dot(x, y, c, (hw - best.sqrt() + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }
}

/// Çokgenlerin işaretli alan birikimiyle kapsam maskesi (sıfır olmayan sarım kuralına yakın).
pub(crate) fn rasterize(polys: &[Vec<Point>], b: IRect) -> Vec<u8> {
    rasterize_rule(polys, b, false)
}
pub(crate) fn rasterize_rule(polys: &[Vec<Point>], b: IRect, even_odd: bool) -> Vec<u8> {
    let (w, h) = (b.w().max(0) as usize, b.h().max(0) as usize);
    let mut a = vec![0f32; w * h + 4];
    let mut line = |p0: Point, p1: Point| {
        if p0.y == p1.y {
            return;
        }
        let (dir, p0, p1) = if p0.y < p1.y { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.x - p0.x) / (p1.y - p0.y);
        let mut x = p0.x;
        if p0.y < 0.0 {
            x -= p0.y * dxdy;
        }
        for y in p0.y.max(0.0) as usize..h.min(p1.y.ceil().max(0.0) as usize) {
            let ls = y * w;
            let dy = ((y + 1) as f32).min(p1.y) - (y as f32).max(p0.y);
            let xn = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xn { (x, xn) } else { (xn, x) };
            let (x0, x1) = (x0.clamp(0.0, w as f32), x1.clamp(0.0, w as f32));
            let x0f = x0.floor();
            let x0i = x0f as usize;
            let x1c = x1.ceil();
            let x1i = x1c as usize;
            let mut add = |i: usize, v: f32| {
                // Satır sonunu aşan pay bir sonraki satıra sızmasın.
                if i < w {
                    a[ls + i] += v;
                }
            };
            if x1i <= x0i + 1 {
                let xm = 0.5 * (x + xn).clamp(0.0, 2.0 * w as f32) - x0f;
                let xm = xm.clamp(0.0, 1.0);
                add(x0i, d - d * xm);
                add(x0i + 1, d * xm);
            } else {
                let s = 1.0 / (x1 - x0);
                let x0q = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - x0q) * (1.0 - x0q);
                let x1q = x1 - x1c + 1.0;
                let am = 0.5 * s * x1q * x1q;
                add(x0i, d * a0);
                if x1i == x0i + 2 {
                    add(x0i + 1, d * (1.0 - a0 - am));
                } else {
                    let a1 = s * (1.5 - x0q);
                    add(x0i + 1, d * (a1 - a0));
                    for xi in x0i + 2..x1i - 1 {
                        add(xi, d * s);
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    add(x1i - 1, d * (1.0 - a2 - am));
                }
                add(x1i, d * am);
            }
            x = xn;
        }
    };
    let (ox, oy) = (b.x0 as f32, b.y0 as f32);
    for p in polys {
        if p.len() < 2 {
            continue;
        }
        let q = |p: &Point| Point::new(p.x - ox, p.y - oy);
        for s in p.windows(2) {
            line(q(&s[0]), q(&s[1]));
        }
        let (f, l) = (p[0], p[p.len() - 1]);
        if f != l {
            line(q(&l), q(&f));
        }
    }
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let mut acc: f32 = 0.0;
        for x in 0..w {
            acc += a[y * w + x];
            let mut c: f32 = acc.abs();
            if even_odd {
                c %= 2.0;
                if c > 1.0 {
                    c = 2.0 - c;
                }
            }
            out[y * w + x] = (c.min(1.0) * 255.0 + 0.5) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::PathBuilder;

    /// Basit, tekrarlanabilir rastgele sayı.
    struct Rng(u64);
    impl Rng {
        fn f(&mut self, a: f32, b: f32) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            a + (b - a) * ((self.0 >> 40) as f32 / (1u64 << 24) as f32)
        }
    }

    #[test]
    fn shadows_of_any_size_stay_in_bounds() {
        let mut g = Rng(7);
        let (w, h) = (90, 70);
        let mut buf = vec![0u32; (w * h) as usize];
        for i in 0..6000 {
            let scale = [1.0, 1.25, 1.5, 2.0][i % 4];
            let mut p = Painter::new(&mut buf, w as usize, IRect { x0: 0, y0: 0, x1: w, y1: h }, scale);
            let r = Rect::new(g.f(-40.0, 60.0), g.f(-40.0, 60.0), g.f(0.5, 120.0), g.f(0.5, 120.0));
            let rad = g.f(0.0, 30.0);
            let (dx, dy, blur, spread) = (g.f(-4.0, 4.0), g.f(-4.0, 9.0), g.f(0.0, 26.0), g.f(-3.0, 6.0));
            p.shadow(&r, [rad, rad, rad * g.f(0.0, 1.0), 0.0], dx, dy, blur, spread, &RGBA::new(0.0, 0.0, 0.0, 0.5));
        }
    }

    /// Kesirli ölçü, taşan konum, iç içe kırpma ve saydamlıkla hiçbir çizim sınır dışına çıkmamalı.
    #[test]
    fn random_drawing_never_panics() {
        let mut g = Rng(99);
        let (w, h) = (70, 60);
        let mut buf = vec![0u32; (w * h) as usize];
        let rgb: Vec<u8> = (0..23 * 17 * 3).map(|i| if i / 9 % 2 == 0 { 255 } else { (i * 7) as u8 }).collect();
        let flat = vec![250u8; 23 * 17 * 3];
        let textures = [
            Texture::from_rgb(23, 17, crate::glib::Bytes::from_owned(rgb), 69),
            Texture::from_rle(23, 17, crate::Rle::encode(&flat, 23, 17, 69).expect("düz renk sıkışır")),
            Texture::from_argb(5, 4, vec![0x80402010; 20]),
        ];
        for i in 0..6000 {
            let area = IRect { x0: 5, y0: 3, x1: 5 + w, y1: 3 + h };
            let mut p = Painter::new(&mut buf, w as usize, area, [1.0, 1.25, 1.5, 1.75, 2.0][i % 5]);
            let mut r = || Rect::new(g.f(-50.0, 70.0), g.f(-50.0, 70.0), g.f(0.0, 90.0), g.f(0.0, 90.0));
            let (a, b, c) = (r(), r(), r());
            let rad = [g.f(0.0, 40.0), g.f(0.0, 9.0), 0.0, g.f(0.0, 60.0)];
            let col = RGBA::new(g.f(0.0, 1.0), 0.4, 0.9, g.f(0.0, 1.0));
            match i % 3 {
                0 => p.push_clip(&a),
                1 => p.push_rounded_clip(&RoundedRect { rect: a, r: rad }),
                _ => p.push_opacity_in(g.f(0.0, 1.0) as f64, &a),
            }
            match i % 7 {
                0 => p.fill_round(&b, rad, &col),
                1 => p.fill_ring(&b, rad, &b.grow(-g.f(0.0, 8.0)), rad, &col),
                2 => p.append_scaled_texture(&textures[i % 3], ScalingFilter::Linear, &c),
                3 => p.append_scaled_texture(&textures[i % 3], ScalingFilter::Nearest, &c),
                4 | 5 => {
                    let pb = PathBuilder::new();
                    pb.move_to(b.x, b.y);
                    pb.line_to(c.x, c.y);
                    pb.line_to(b.r(), c.b());
                    pb.add_circle(&Point::new(c.x, b.y), g.f(0.0, 30.0));
                    let path = pb.to_path();
                    if i % 7 == 4 { p.append_fill(&path, FillRule::Winding, &col) } else { p.append_stroke(&path, &Stroke::new(g.f(0.1, 6.0)), &col) }
                }
                _ => p.append_color(&col, &c),
            }
            p.pop();
        }
    }

    /// Önbellekli köşeyle çizilen gölge, doğrudan hesaplananla aynı görünmeli.
    #[test]
    fn cached_corner_matches_direct_blur() {
        let (w, h) = (200, 160);
        for (rad, blur, rh) in [(12.0, 9.0, 90.0), (6.0, 5.0, 60.0), (9.0, 14.0, 24.0), (0.0, 7.0, 30.0)] {
            let mut buf = vec![0u32; (w * h) as usize];
            let mut p = Painter::new(&mut buf, w as usize, IRect { x0: 0, y0: 0, x1: w, y1: h }, 1.0);
            let r = Rect::new(40.0, 35.0, 120.0, rh);
            p.shadow(&r, [rad; 4], 0.0, 0.0, blur, 0.0, &RGBA::new(0.0, 0.0, 0.0, 1.0));
            let sigma = eighth(blur / 2.0);
            for y in 0..h {
                for x in 0..w {
                    let inside = (40..160).contains(&x) && (35..35 + rh as i32).contains(&y);
                    if inside {
                        continue;
                    }
                    let want = blurred(x as f32 + 0.5 - 100.0, y as f32 + 0.5 - 35.0 - rh / 2.0, 60.0, rh / 2.0, sigma, rad) * 255.0;
                    let got = (buf[(y * w + x) as usize] >> 24) as f32;
                    assert!((want - got).abs() <= 3.0, "({x},{y}) {want} ≠ {got} [{rad} {blur} {rh}]");
                }
            }
        }
    }
}
