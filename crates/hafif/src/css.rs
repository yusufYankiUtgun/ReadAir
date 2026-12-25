//! Küçük CSS motoru: GTK CSS'inin bu uygulamada kullanılan alt kümesi.

use std::collections::HashMap;
use std::rc::Rc;

use crate::gfx::RGBA;
use crate::text::{Family, Font};

pub mod st {
    pub const HOVER: u32 = 1;
    pub const ACTIVE: u32 = 2;
    pub const FOCUS: u32 = 4;
    pub const FOCUS_VISIBLE: u32 = 8;
    pub const FOCUS_WITHIN: u32 = 16;
    pub const CHECKED: u32 = 32;
    pub const SELECTED: u32 = 64;
    pub const DISABLED: u32 = 128;
    pub const BACKDROP: u32 = 256;
    pub const INDETERMINATE: u32 = 512;
    pub const FIRST: u32 = 1024;
    pub const LAST: u32 = 2048;
    pub const NEVER: u32 = 1 << 30;
}

// ---------------------------------------------------------------- değerler

#[derive(Clone, Debug)]
enum Col {
    Lit(RGBA),
    Name(String),
    Current,
    Alpha(Box<Col>, f32),
    Mix(Box<Col>, Box<Col>, f32),
    Shade(Box<Col>, f32),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Len {
    Px(f32),
    Em(f32),
    Pct(f32),
}
impl Len {
    fn px(self, em: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Em(v) => v * em,
            // Yalnız köşe yarıçapında kullanılıyor: tam yuvarlak.
            Len::Pct(v) => v * 100.0,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: RGBA,
    pub inset: bool,
}
#[derive(Clone, Debug)]
struct ShadowSrc {
    v: [f32; 4],
    color: Col,
    inset: bool,
}
#[derive(Clone, PartialEq, Debug)]
pub enum BgImage {
    None,
    Fill(RGBA),
    /// Açı (derece, CSS yönü) ve duraklar: (renk, konum yüzde ya da piksel).
    Linear(f32, Vec<(RGBA, f32, bool)>),
}
#[derive(Clone, Debug)]
enum ImgSrc {
    None,
    Fill(Col),
    Linear(f32, Vec<(Col, f32, bool)>),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Clip {
    Border,
    Padding,
    Content,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineStyle {
    None,
    Solid,
    Dashed,
    Dotted,
}
#[derive(Clone, Copy, Debug)]
enum FSize {
    Len(Len),
    Smaller,
    Pct(f32),
}

#[derive(Clone, Debug)]
enum Decl {
    Color(Col),
    Bg(Col),
    BgImg(ImgSrc),
    BgClip(Clip),
    Margin(usize, Len),
    Padding(usize, Len),
    BorderW(usize, Len),
    BorderS(usize, LineStyle),
    BorderC(Col),
    Radius(usize, Len),
    MinW(Len),
    MinH(Len),
    Spacing(Len),
    Shadows(Vec<ShadowSrc>),
    OutW(f32),
    OutOff(f32),
    OutC(Col),
    OutNone,
    Opacity(f32),
    Filter(f32),
    FSize(FSize),
    Weight(Option<u16>),
    Family(Family),
    Tnum,
    IconSize(f32),
    Icon(Option<String>),
    Move(f32, f32),
    Trans(f32),
    Underline(bool),
}

/// Hesaplanmış stil. Sıra: üst, sağ, alt, sol; köşeler sol üstten saat yönünde.
#[derive(Clone, PartialEq, Debug)]
pub struct Style {
    pub color: RGBA,
    pub bg: RGBA,
    pub bg_image: BgImage,
    pub bg_clip: Clip,
    pub margin: [f32; 4],
    pub padding: [f32; 4],
    pub border: [f32; 4],
    pub border_style: LineStyle,
    pub border_color: RGBA,
    pub radius: [f32; 4],
    pub min_w: f32,
    pub min_h: f32,
    pub spacing: f32,
    pub shadows: Vec<Shadow>,
    pub outline_w: f32,
    pub outline_off: f32,
    pub outline_color: RGBA,
    pub opacity: f32,
    pub font: Font,
    pub icon_size: f32,
    /// `Some("")`: simge hiç çizilmez.
    pub icon: Option<String>,
    pub shift: (f32, f32),
    pub transition: f32,
    pub underline: bool,
}
impl Style {
    pub fn initial(font: Font) -> Style {
        Style {
            color: RGBA::BLACK,
            bg: RGBA::TRANSPARENT,
            bg_image: BgImage::None,
            bg_clip: Clip::Border,
            margin: [0.0; 4],
            padding: [0.0; 4],
            border: [0.0; 4],
            border_style: LineStyle::None,
            border_color: RGBA::BLACK,
            radius: [0.0; 4],
            min_w: 0.0,
            min_h: 0.0,
            spacing: 0.0,
            shadows: Vec::new(),
            outline_w: 0.0,
            outline_off: 0.0,
            outline_color: RGBA::TRANSPARENT,
            opacity: 1.0,
            font,
            icon_size: 16.0,
            icon: None,
            shift: (0.0, 0.0),
            transition: 0.0,
            underline: false,
        }
    }
    /// Yerleşimi etkileyen alanlar aynı mı?
    pub fn same_layout(&self, o: &Style) -> bool {
        self.margin == o.margin
            && self.padding == o.padding
            && self.border == o.border
            && self.min_w == o.min_w
            && self.min_h == o.min_h
            && self.spacing == o.spacing
            && self.font == o.font
            && self.icon_size == o.icon_size
    }
    /// Geçiş ara değeri: yalnız boyama özellikleri.
    pub fn lerp(&self, o: &Style, t: f32) -> Style {
        let mut s = o.clone();
        let f = |a: f32, b: f32| a + (b - a) * t;
        s.color = self.color.lerp(&o.color, t);
        s.bg = self.bg.lerp(&o.bg, t);
        s.border_color = self.border_color.lerp(&o.border_color, t);
        s.outline_color = self.outline_color.lerp(&o.outline_color, t);
        s.opacity = f(self.opacity, o.opacity);
        s.bg_image = match (&self.bg_image, &o.bg_image) {
            (BgImage::Fill(a), BgImage::Fill(b)) => BgImage::Fill(a.lerp(b, t)),
            (BgImage::None, BgImage::Fill(b)) => BgImage::Fill(b.mul_alpha(t)),
            (BgImage::Fill(a), BgImage::None) => BgImage::Fill(a.mul_alpha(1.0 - t)),
            (_, b) => b.clone(),
        };
        if self.shadows != o.shadows {
            let n = self.shadows.len().max(o.shadows.len());
            s.shadows = (0..n)
                .filter_map(|i| {
                    let (a, b) = (self.shadows.get(i), o.shadows.get(i));
                    Some(match (a, b) {
                        (Some(a), Some(b)) if a.inset == b.inset => Shadow {
                            dx: f(a.dx, b.dx),
                            dy: f(a.dy, b.dy),
                            blur: f(a.blur, b.blur),
                            spread: f(a.spread, b.spread),
                            color: a.color.lerp(&b.color, t),
                            inset: b.inset,
                        },
                        (_, Some(b)) => Shadow { color: b.color.mul_alpha(t), ..*b },
                        (Some(a), None) => Shadow { color: a.color.mul_alpha(1.0 - t), ..*a },
                        _ => return None,
                    })
                })
                .collect();
        }
        s
    }
    pub fn inset(&self, i: usize) -> f32 {
        self.border[i] + self.padding[i]
    }
}

// ---------------------------------------------------------------- seçiciler

#[derive(Clone, Default, Debug)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    states: u32,
    not_states: u32,
    not_classes: Vec<String>,
    not_tags: Vec<String>,
}
#[derive(Clone, Debug)]
struct Selector {
    /// Sağdan sola; `bool`: solundaki parçayla doğrudan üst ilişkisi (`>`).
    parts: Vec<(Compound, bool)>,
    spec: u32,
}
struct Rule {
    prio: u32,
    spec: u32,
    order: u32,
    sel: Selector,
    decls: Rc<Vec<Decl>>,
}

/// Seçici eşleştirmesinin gördüğü düğüm.
pub trait Element: Clone {
    fn tag(&self) -> &str;
    fn has_class(&self, c: &str) -> bool;
    fn each_class(&self, f: &mut dyn FnMut(&str));
    fn id(&self) -> Option<String>;
    /// `FIRST`/`LAST` dahil bütün durumlar.
    fn states(&self) -> u32;
    fn up(&self) -> Option<Self>;
}

impl Compound {
    fn matches<E: Element>(&self, e: &E) -> bool {
        if self.tag.as_ref().is_some_and(|t| t != e.tag()) || self.not_tags.iter().any(|t| t == e.tag()) {
            return false;
        }
        if self.states | self.not_states != 0 {
            let s = e.states();
            if s & self.states != self.states || s & self.not_states != 0 {
                return false;
            }
        }
        self.classes.iter().all(|c| e.has_class(c))
            && !self.not_classes.iter().any(|c| e.has_class(c))
            && self.id.as_ref().is_none_or(|i| e.id().as_ref() == Some(i))
    }
}
impl Selector {
    fn matches<E: Element>(&self, e: &E) -> bool {
        self.parts[0].0.matches(e) && self.rest(1, e)
    }
    fn rest<E: Element>(&self, i: usize, e: &E) -> bool {
        let Some((c, _)) = self.parts.get(i) else { return true };
        let direct = self.parts[i - 1].1;
        let mut p = e.up();
        while let Some(x) = p {
            if c.matches(&x) && self.rest(i + 1, &x) {
                return true;
            }
            if direct {
                return false;
            }
            p = x.up();
        }
        false
    }
}

// ---------------------------------------------------------------- stil sayfası

#[derive(Default)]
pub struct Sheet {
    rules: Vec<Rule>,
    colors: HashMap<String, Vec<(u32, Col)>>,
    /// En sağdaki parçanın sınıfı ya da etiketine göre dizin.
    by_class: HashMap<String, Vec<u32>>,
    by_tag: HashMap<String, Vec<u32>>,
    any: Vec<u32>,
    /// Soydan seçicilerde geçen (parça, durumlar): durum değişince alt ağaç da yenilenir.
    ancestors: Vec<Compound>,
}

struct Lex<'a> {
    s: &'a str,
}
impl<'a> Lex<'a> {
    fn ws(&mut self) {
        loop {
            self.s = self.s.trim_start();
            if let Some(r) = self.s.strip_prefix("/*") {
                self.s = r.find("*/").map_or("", |i| &r[i + 2..]);
            } else {
                return;
            }
        }
    }
    fn until(&mut self, stop: &[char]) -> &'a str {
        let i = self.s.find(stop).unwrap_or(self.s.len());
        let (a, b) = self.s.split_at(i);
        self.s = b;
        a
    }
}

/// Üst düzey (parantez dışı) ayraçtan böler.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut d, mut st, mut v) = (0, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => d += 1,
            ')' => d -= 1,
            c if d == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) => {
                if sep != ' ' || i > st {
                    v.push(s[st..i].trim());
                }
                st = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if sep != ' ' || st < s.len() {
        v.push(s[st..].trim());
    }
    v
}

fn named(s: &str) -> Option<RGBA> {
    Some(match s {
        "white" => RGBA::WHITE,
        "black" => RGBA::BLACK,
        "transparent" => RGBA::TRANSPARENT,
        "red" => RGBA::new(1.0, 0.0, 0.0, 1.0),
        "yellow" => RGBA::new(1.0, 1.0, 0.0, 1.0),
        "orange" => RGBA::new(1.0, 0.647, 0.0, 1.0),
        "green" => RGBA::new(0.0, 0.5, 0.0, 1.0),
        "blue" => RGBA::new(0.0, 0.0, 1.0, 1.0),
        "gray" | "grey" => RGBA::new(0.5, 0.5, 0.5, 1.0),
        _ => return None,
    })
}
pub fn parse_color_literal(s: &str) -> Option<RGBA> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        if !h.is_ascii() {
            return None;
        }
        let d = |i: usize, n: usize| -> Option<f32> {
            let v = u32::from_str_radix(h.get(i * n..i * n + n)?, 16).ok()?;
            Some(if n == 1 { v as f32 / 15.0 } else { v as f32 / 255.0 })
        };
        let n = match h.len() {
            3 | 4 => 1,
            6 | 8 => 2,
            _ => return None,
        };
        let a = if h.len() / n == 4 { d(3, n)? } else { 1.0 };
        return Some(RGBA::new(d(0, n)?, d(1, n)?, d(2, n)?, a));
    }
    if let Some(r) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
        let v: Vec<f32> = r.trim_end_matches(')').split(',').filter_map(|p| p.trim().trim_end_matches('%').parse().ok()).collect();
        if v.len() < 3 {
            return None;
        }
        return Some(RGBA::new(v[0] / 255.0, v[1] / 255.0, v[2] / 255.0, v.get(3).copied().unwrap_or(1.0)));
    }
    named(s)
}
fn color(s: &str) -> Option<Col> {
    let s = s.trim();
    if let Some(n) = s.strip_prefix('@') {
        return Some(Col::Name(n.to_string()));
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(Col::Current);
    }
    let f = |p: &str| s.strip_prefix(p).and_then(|r| r.strip_suffix(')'));
    if let Some(a) = f("alpha(") {
        let v = split_top(a, ',');
        return Some(Col::Alpha(Box::new(color(v[0])?), v.get(1)?.parse().ok()?));
    }
    if let Some(a) = f("shade(") {
        let v = split_top(a, ',');
        return Some(Col::Shade(Box::new(color(v[0])?), v.get(1)?.parse().ok()?));
    }
    if let Some(a) = f("mix(") {
        let v = split_top(a, ',');
        return Some(Col::Mix(Box::new(color(v[0])?), Box::new(color(v.get(1)?)?), v.get(2)?.parse().ok()?));
    }
    parse_color_literal(s).map(Col::Lit)
}
fn len(s: &str) -> Option<Len> {
    let s = s.trim();
    let n = |t: &str| t.parse::<f32>().ok();
    if let Some(v) = s.strip_suffix("px") {
        return n(v).map(Len::Px);
    }
    if let Some(v) = s.strip_suffix("pt") {
        return n(v).map(|v| Len::Px(v * 96.0 / 72.0));
    }
    if let Some(v) = s.strip_suffix("em") {
        return n(v).map(Len::Em);
    }
    if let Some(v) = s.strip_suffix('%') {
        return n(v).map(Len::Pct);
    }
    n(s).map(Len::Px)
}
fn px(s: &str) -> Option<f32> {
    len(s).map(|l| l.px(14.667))
}
fn ms(s: &str) -> Option<f32> {
    s.strip_suffix("ms").and_then(|v| v.parse().ok()).or_else(|| s.strip_suffix('s').and_then(|v| v.parse::<f32>().ok()).map(|v| v * 1000.0))
}
fn four(v: &[Len]) -> Option<[Len; 4]> {
    Some(match *v {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}
fn line_style(s: &str) -> Option<LineStyle> {
    Some(match s {
        "none" => LineStyle::None,
        "solid" => LineStyle::Solid,
        "dashed" => LineStyle::Dashed,
        "dotted" => LineStyle::Dotted,
        _ => return None,
    })
}
fn image(s: &str) -> Option<ImgSrc> {
    if s == "none" {
        return Some(ImgSrc::None);
    }
    if let Some(a) = s.strip_prefix("image(").and_then(|r| r.strip_suffix(')')) {
        return color(a).map(ImgSrc::Fill);
    }
    let a = s.strip_prefix("linear-gradient(")?.strip_suffix(')')?;
    let v = split_top(a, ',');
    let (ang, st) = match v[0] {
        "to bottom" => (180.0, 1),
        "to top" => (0.0, 1),
        "to right" => (90.0, 1),
        "to left" => (270.0, 1),
        d if d.ends_with("deg") => (d.trim_end_matches("deg").parse().ok()?, 1),
        _ => (180.0, 0),
    };
    let n = v.len() - st;
    let mut stops = Vec::new();
    for (i, p) in v[st..].iter().enumerate() {
        let w = split_top(p, ' ');
        let (pos, abs) = match w.get(1).and_then(|w| len(w)) {
            Some(Len::Pct(v)) => (v / 100.0, false),
            Some(l) => (l.px(14.667), true),
            None => (i as f32 / (n.max(2) - 1) as f32, false),
        };
        stops.push((color(w[0])?, pos, abs));
    }
    Some(ImgSrc::Linear(ang, stops))
}
fn shadows(v: &str) -> Vec<ShadowSrc> {
    if v == "none" {
        return Vec::new();
    }
    split_top(v, ',')
        .into_iter()
        .filter_map(|p| {
            let mut n = Vec::new();
            let mut s = ShadowSrc { v: [0.0; 4], color: Col::Current, inset: false };
            for w in split_top(p, ' ') {
                if w == "inset" {
                    s.inset = true;
                } else if let Some(l) = px(w) {
                    n.push(l);
                } else {
                    s.color = color(w)?;
                }
            }
            for (i, x) in n.iter().take(4).enumerate() {
                s.v[i] = *x;
            }
            Some(s)
        })
        .collect()
}

fn decl(name: &str, v: &str, out: &mut Vec<Decl>) -> Option<()> {
    let side = |n: &str| ["top", "right", "bottom", "left"].iter().position(|s| *s == n);
    match name {
        "color" => {
            if v == "inherit" {
                return None;
            }
            out.push(Decl::Color(color(v)?));
        }
        "background-color" => out.push(Decl::Bg(color(v)?)),
        "background-image" => out.push(Decl::BgImg(image(v)?)),
        "background" => {
            if v == "none" {
                out.push(Decl::Bg(Col::Lit(RGBA::TRANSPARENT)));
                out.push(Decl::BgImg(ImgSrc::None));
            } else if let Some(c) = color(v) {
                out.push(Decl::Bg(c));
                out.push(Decl::BgImg(ImgSrc::None));
            } else {
                out.push(Decl::Bg(Col::Lit(RGBA::TRANSPARENT)));
                out.push(Decl::BgImg(image(v)?));
            }
        }
        "background-clip" => out.push(Decl::BgClip(match v {
            "padding-box" => Clip::Padding,
            "content-box" => Clip::Content,
            _ => Clip::Border,
        })),
        "margin" | "padding" | "border-width" => {
            let l: Option<Vec<Len>> = split_top(v, ' ').into_iter().map(len).collect();
            for (i, l) in four(&l?)?.into_iter().enumerate() {
                out.push(match name {
                    "margin" => Decl::Margin(i, l),
                    "padding" => Decl::Padding(i, l),
                    _ => Decl::BorderW(i, l),
                });
            }
        }
        "border-radius" => {
            let l: Option<Vec<Len>> = split_top(v, ' ').into_iter().map(len).collect();
            for (i, l) in four(&l?)?.into_iter().enumerate() {
                out.push(Decl::Radius(i, l));
            }
        }
        "border-top-left-radius" => out.push(Decl::Radius(0, len(v)?)),
        "border-top-right-radius" => out.push(Decl::Radius(1, len(v)?)),
        "border-bottom-right-radius" => out.push(Decl::Radius(2, len(v)?)),
        "border-bottom-left-radius" => out.push(Decl::Radius(3, len(v)?)),
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            out.push(Decl::BorderW(name[7..].strip_suffix("-width").and_then(side)?, len(v)?));
        }
        "border-color" => out.push(Decl::BorderC(color(v)?)),
        "border-style" => (0..4).for_each(|i| out.push(Decl::BorderS(i, line_style(v).unwrap_or(LineStyle::None)))),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides: Vec<usize> = name.strip_prefix("border-").and_then(side).map_or((0..4).collect(), |s| vec![s]);
            let (mut w, mut s, mut c) = (Len::Px(0.0), LineStyle::None, None);
            for p in split_top(v, ' ') {
                if let Some(l) = line_style(p) {
                    s = l;
                } else if let Some(l) = len(p) {
                    w = l;
                } else {
                    c = color(p);
                }
            }
            for i in sides {
                out.push(Decl::BorderW(i, w));
                out.push(Decl::BorderS(i, s));
            }
            if let Some(c) = c {
                out.push(Decl::BorderC(c));
            }
        }
        "min-width" => out.push(Decl::MinW(len(v)?)),
        "min-height" => out.push(Decl::MinH(len(v)?)),
        "border-spacing" => out.push(Decl::Spacing(len(split_top(v, ' ')[0])?)),
        "box-shadow" => out.push(Decl::Shadows(shadows(v))),
        "outline" => {
            if v == "none" {
                out.push(Decl::OutNone);
            } else {
                for p in split_top(v, ' ') {
                    if line_style(p).is_some() {
                    } else if let Some(l) = px(p) {
                        out.push(Decl::OutW(l));
                    } else {
                        out.push(Decl::OutC(color(p)?));
                    }
                }
            }
        }
        "outline-color" => out.push(Decl::OutC(color(v)?)),
        "outline-width" => out.push(Decl::OutW(px(v)?)),
        "outline-offset" => out.push(Decl::OutOff(px(v)?)),
        "opacity" => out.push(Decl::Opacity(v.parse().ok()?)),
        "filter" => out.push(Decl::Filter(v.strip_prefix("opacity(").and_then(|r| r.trim_end_matches(')').parse().ok()).unwrap_or(1.0))),
        "font-size" => out.push(Decl::FSize(match v {
            "smaller" => FSize::Smaller,
            "inherit" => FSize::Pct(1.0),
            v => match len(v)? {
                Len::Pct(p) => FSize::Pct(p / 100.0),
                l => FSize::Len(l),
            },
        })),
        "font-weight" => out.push(Decl::Weight(match v {
            "bold" => Some(700),
            "normal" => Some(400),
            "inherit" => None,
            v => Some(v.parse().ok()?),
        })),
        "font-family" => out.push(Decl::Family(match v {
            "serif" => Family::Serif,
            "monospace" => Family::Mono,
            _ => Family::Ui,
        })),
        "font-feature-settings" => out.push(Decl::Tnum),
        "-gtk-icon-size" => out.push(Decl::IconSize(px(v)?)),
        "-gtk-icon-source" => out.push(Decl::Icon(if v == "none" {
            Some(String::new())
        } else {
            Some(v.split('"').nth(1)?.to_string())
        })),
        "transform" => {
            let a = v.strip_prefix("translate(")?.trim_end_matches(')');
            let p: Vec<f32> = a.split(',').filter_map(px).collect();
            out.push(Decl::Move(*p.first()?, p.get(1).copied().unwrap_or(0.0)));
        }
        "transition" => out.push(Decl::Trans(if v == "none" { 0.0 } else { split_top(split_top(v, ',')[0], ' ').into_iter().find_map(ms).unwrap_or(0.0) })),
        "text-decoration" => out.push(Decl::Underline(v.contains("underline"))),
        _ => {
            let (a, s) = name.rsplit_once('-')?;
            let i = side(s)?;
            match a {
                "margin" => out.push(Decl::Margin(i, len(v)?)),
                "padding" => out.push(Decl::Padding(i, len(v)?)),
                _ => return None,
            }
        }
    }
    Some(())
}

fn state(s: &str) -> u32 {
    match s {
        "hover" => st::HOVER,
        "active" => st::ACTIVE,
        "focus" => st::FOCUS,
        "focus-visible" => st::FOCUS_VISIBLE,
        "focus-within" => st::FOCUS_WITHIN,
        "checked" => st::CHECKED,
        "selected" => st::SELECTED,
        "disabled" => st::DISABLED,
        "backdrop" => st::BACKDROP,
        "indeterminate" => st::INDETERMINATE,
        "first-child" => st::FIRST,
        "last-child" => st::LAST,
        "only-child" => st::FIRST | st::LAST,
        "dir(ltr)" => 0,
        _ => st::NEVER,
    }
}
fn compound(s: &str) -> Compound {
    let mut c = Compound::default();
    let mut r = s;
    let ident = |r: &str| r.find(['.', ':', '#']).unwrap_or(r.len());
    if !r.starts_with(['.', ':', '#']) {
        let n = ident(r);
        if &r[..n] != "*" {
            c.tag = Some(r[..n].to_string());
        }
        r = &r[n..];
    }
    while !r.is_empty() {
        let k = r.as_bytes()[0];
        r = &r[1..];
        if k == b':' && r.starts_with("not(") {
            let e = r.find(')').unwrap_or(r.len());
            let a = &r[4..e];
            if let Some(x) = a.strip_prefix('.') {
                c.not_classes.push(x.to_string());
            } else if let Some(x) = a.strip_prefix(':') {
                c.not_states |= state(x);
            } else {
                c.not_tags.push(a.to_string());
            }
            r = r.get(e + 1..).unwrap_or("");
            continue;
        }
        if k == b':' && r.starts_with("dir(") {
            r = r.get(8..).unwrap_or("");
            continue;
        }
        let n = ident(r);
        match k {
            b'.' => c.classes.push(r[..n].to_string()),
            b'#' => c.id = Some(r[..n].to_string()),
            _ => c.states |= state(&r[..n]),
        }
        r = &r[n..];
    }
    c
}
fn selector(s: &str) -> Selector {
    let s = s.replace('>', " > ");
    let mut parts: Vec<(Compound, bool)> = Vec::new();
    let mut direct = false;
    for w in s.split_whitespace() {
        if w == ">" {
            direct = true;
            continue;
        }
        // `parts` soldan sağa; işaret, parçanın solundakiyle ilişkisidir.
        parts.push((compound(w), direct));
        direct = false;
    }
    parts.reverse();
    let mut spec = 0;
    for (c, _) in &parts {
        spec += c.id.is_some() as u32 * 10000;
        spec += (c.classes.len() + c.not_classes.len()) as u32 * 100 + (c.states.count_ones() + c.not_states.count_ones()) * 100;
        spec += c.tag.is_some() as u32 + c.not_tags.len() as u32;
    }
    Selector { parts, spec }
}

impl Sheet {
    pub fn add(&mut self, css: &str, prio: u32) {
        let mut l = Lex { s: css };
        loop {
            l.ws();
            if l.s.is_empty() {
                break;
            }
            if let Some(r) = l.s.strip_prefix("@define-color") {
                l.s = r;
                let t = l.until(&[';']).trim();
                l.s = l.s.get(1..).unwrap_or("");
                if let Some((n, v)) = t.split_once(char::is_whitespace) {
                    if let Some(c) = color(v) {
                        let e = self.colors.entry(n.to_string()).or_default();
                        e.retain(|x| x.0 != prio);
                        e.push((prio, c));
                        e.sort_by_key(|x| x.0);
                    }
                }
                continue;
            }
            let sel = l.until(&['{']).trim().to_string();
            l.s = l.s.get(1..).unwrap_or("");
            let body = l.until(&['}']);
            l.s = l.s.get(1..).unwrap_or("");
            let mut d = Vec::new();
            let clean = strip_comments(body);
            for p in clean.split(';') {
                if let Some((n, v)) = p.split_once(':') {
                    let v = v.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")");
                    decl(n.trim(), &v, &mut d);
                }
            }
            let d = Rc::new(d);
            for s in split_top(&sel, ',') {
                let sel = selector(&strip_comments(s));
                if sel.parts.is_empty() || sel.parts.iter().any(|p| p.0.states & st::NEVER != 0) {
                    continue;
                }
                for (c, _) in &sel.parts[1..] {
                    if c.states | c.not_states != 0 {
                        self.ancestors.push(c.clone());
                    }
                }
                let i = self.rules.len() as u32;
                let k = &sel.parts[0].0;
                if let Some(c) = k.classes.first() {
                    self.by_class.entry(c.clone()).or_default().push(i);
                } else if let Some(t) = &k.tag {
                    self.by_tag.entry(t.clone()).or_default().push(i);
                } else {
                    self.any.push(i);
                }
                self.rules.push(Rule { prio, spec: sel.spec, order: i, sel, decls: d.clone() });
            }
        }
    }
    /// Verilen öncelikteki kuralları ve renkleri siler.
    pub fn remove(&mut self, prio: u32) {
        for v in self.colors.values_mut() {
            v.retain(|x| x.0 != prio);
        }
        self.colors.retain(|_, v| !v.is_empty());
        let old = std::mem::take(&mut self.rules);
        self.by_class.clear();
        self.by_tag.clear();
        self.any.clear();
        for mut r in old {
            if r.prio == prio {
                continue;
            }
            let i = self.rules.len() as u32;
            let k = &r.sel.parts[0].0;
            if let Some(c) = k.classes.first() {
                self.by_class.entry(c.clone()).or_default().push(i);
            } else if let Some(t) = &k.tag {
                self.by_tag.entry(t.clone()).or_default().push(i);
            } else {
                self.any.push(i);
            }
            r.order = i;
            self.rules.push(r);
        }
    }
    /// Verilen öncelikteki bütün renk tanımlarını değiştirir (açık/koyu geçişi).
    pub fn set_colors(&mut self, css: &str, prio: u32) {
        for v in self.colors.values_mut() {
            v.retain(|x| x.0 != prio);
        }
        self.add(css, prio);
    }
    /// Eşleşen kurallar, uygulama sırasıyla.
    pub fn matching<E: Element>(&self, e: &E) -> Vec<u32> {
        let mut v: Vec<u32> = Vec::new();
        let mut test = |l: &Vec<u32>| v.extend(l.iter().filter(|i| self.rules[**i as usize].sel.matches(e)));
        if let Some(l) = self.by_tag.get(e.tag()) {
            test(l);
        }
        e.each_class(&mut |c| {
            if let Some(l) = self.by_class.get(c) {
                test(l);
            }
        });
        test(&self.any);
        v.sort_unstable_by_key(|i| {
            let r = &self.rules[*i as usize];
            (r.prio, r.spec, r.order)
        });
        v.dedup();
        v
    }
    /// Durumu değişen düğümün alt ağacı da etkilenir mi?
    pub fn state_affects_children<E: Element>(&self, e: &E, changed: u32) -> bool {
        self.ancestors.iter().any(|c| {
            (c.states | c.not_states) & changed != 0
                && c.tag.as_ref().is_none_or(|t| t == e.tag())
                && c.classes.iter().all(|k| e.has_class(k))
        })
    }
    fn eval(&self, c: &Col, cur: &RGBA) -> RGBA {
        match c {
            Col::Lit(c) => *c,
            Col::Current => *cur,
            Col::Name(n) => self.colors.get(n).and_then(|v| v.last()).map_or(RGBA::TRANSPARENT, |c| self.eval(&c.1, cur)),
            Col::Alpha(c, a) => self.eval(c, cur).mul_alpha(*a),
            Col::Mix(a, b, t) => self.eval(a, cur).lerp(&self.eval(b, cur), *t),
            Col::Shade(c, f) => {
                let c = self.eval(c, cur);
                let m = |v: f32| (v * f).clamp(0.0, 1.0);
                RGBA::new(m(c.r), m(c.g), m(c.b), c.a)
            }
        }
    }
    pub fn color(&self, name: &str) -> Option<RGBA> {
        let c = self.colors.get(name)?.last()?;
        Some(self.eval(&c.1, &RGBA::BLACK))
    }
    pub fn compute(&self, parent: Option<&Style>, rules: &[u32], base: &Font) -> Style {
        let mut s = Style::initial(*base);
        if let Some(p) = parent {
            s.color = p.color;
            s.font = p.font;
            s.icon_size = p.icon_size;
        }
        let pf = s.font;
        let decls = || rules.iter().flat_map(|r| self.rules[*r as usize].decls.iter());
        // Renk ve yazı boyutu önce: currentColor ve em bunlara bakar.
        for d in decls() {
            match d {
                Decl::Color(c) => {
                    let cur = parent.map_or(s.color, |p| p.color);
                    s.color = self.eval(c, &cur);
                }
                Decl::FSize(f) => {
                    s.font.size = match f {
                        FSize::Len(l) => l.px(pf.size),
                        FSize::Smaller => pf.size / 1.2,
                        FSize::Pct(p) => pf.size * p,
                    }
                }
                Decl::Weight(w) => s.font.weight = w.unwrap_or(pf.weight),
                Decl::Family(f) => s.font.family = *f,
                Decl::Tnum => s.font.tnum = true,
                _ => {}
            }
        }
        let em = s.font.size;
        let cur = s.color;
        let mut bc = None;
        let mut bs = [LineStyle::None; 4];
        let mut filter = 1.0;
        for d in decls() {
            match d {
                Decl::Bg(c) => s.bg = self.eval(c, &cur),
                Decl::BgImg(i) => {
                    s.bg_image = match i {
                        ImgSrc::None => BgImage::None,
                        ImgSrc::Fill(c) => BgImage::Fill(self.eval(c, &cur)),
                        ImgSrc::Linear(a, v) => BgImage::Linear(*a, v.iter().map(|(c, p, k)| (self.eval(c, &cur), *p, *k)).collect()),
                    }
                }
                Decl::BgClip(c) => s.bg_clip = *c,
                Decl::Margin(i, l) => s.margin[*i] = l.px(em),
                Decl::Padding(i, l) => s.padding[*i] = l.px(em),
                Decl::BorderW(i, l) => s.border[*i] = l.px(em),
                Decl::BorderS(i, l) => bs[*i] = *l,
                Decl::BorderC(c) => bc = Some(self.eval(c, &cur)),
                Decl::Radius(i, l) => s.radius[*i] = l.px(em),
                Decl::MinW(l) => s.min_w = l.px(em),
                Decl::MinH(l) => s.min_h = l.px(em),
                Decl::Spacing(l) => s.spacing = l.px(em),
                Decl::Shadows(v) => {
                    s.shadows = v
                        .iter()
                        .map(|h| Shadow { dx: h.v[0], dy: h.v[1], blur: h.v[2], spread: h.v[3], color: self.eval(&h.color, &cur), inset: h.inset })
                        .filter(|h| h.color.a > 0.0)
                        .collect()
                }
                Decl::OutW(w) => s.outline_w = *w,
                Decl::OutOff(w) => s.outline_off = *w,
                Decl::OutC(c) => s.outline_color = self.eval(c, &cur),
                Decl::OutNone => {
                    s.outline_w = 0.0;
                    s.outline_color = RGBA::TRANSPARENT;
                }
                Decl::Opacity(o) => s.opacity = *o,
                Decl::Filter(f) => filter = *f,
                Decl::IconSize(v) => s.icon_size = *v,
                Decl::Icon(i) => s.icon = i.clone(),
                Decl::Move(x, y) => s.shift = (*x, *y),
                Decl::Trans(t) => s.transition = *t,
                Decl::Underline(u) => s.underline = *u,
                _ => {}
            }
        }
        s.opacity *= filter;
        s.border_color = bc.unwrap_or(cur);
        for i in 0..4 {
            if bs[i] == LineStyle::None {
                s.border[i] = 0.0;
            } else {
                s.border_style = bs[i];
            }
        }
        s
    }
}
fn strip_comments(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find("/*") {
        o.push_str(&r[..i]);
        r = r[i..].find("*/").map_or("", |j| &r[i + j + 2..]);
    }
    o.push_str(r);
    o
}
