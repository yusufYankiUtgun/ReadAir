//! DrawingML tema, renk dönüşümleri, dolgu, gradyan ve çizgi çözümleyici.

use std::collections::HashMap;

use super::dom::Element;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Color = Color { r: 255, g: 255, b: 255, a: 255 };

    pub fn from_hex(s: &str) -> Option<Color> {
        let hex = s.trim().trim_start_matches('#');
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Color { r, g, b, a: 255 })
        } else if hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Color { r, g, b, a })
        } else {
            None
        }
    }

    pub fn to_typst(self) -> String {
        if self.a == 255 {
            format!("rgb(\"#{:02x}{:02x}{:02x}\")", self.r, self.g, self.b)
        } else {
            format!("rgb(\"#{:02x}{:02x}{:02x}{:02x}\")", self.r, self.g, self.b, self.a)
        }
    }

    pub fn with_alpha(mut self, a: f32) -> Color {
        self.a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        self
    }

    pub fn tint(self, frac: f32) -> Color {
        let f = frac.clamp(0.0, 1.0);
        let mix = |v: u8| ((v as f32) * f + 255.0 * (1.0 - f)).round().clamp(0.0, 255.0) as u8;
        Color { r: mix(self.r), g: mix(self.g), b: mix(self.b), a: self.a }
    }

    pub fn shade(self, frac: f32) -> Color {
        let f = frac.clamp(0.0, 1.0);
        let mul = |v: u8| ((v as f32) * f).round().clamp(0.0, 255.0) as u8;
        Color { r: mul(self.r), g: mul(self.g), b: mul(self.b), a: self.a }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    None,
    Solid(Color),
    Gradient {
        stops: Vec<(f32, Color)>,
        /// OOXML açısı (derece, 0 = soldan sağa, 90 = yukarıdan aşağı).
        angle_deg: f32,
        radial: bool,
    },
    Picture {
        r_id: String,
        /// Kırpma oranları: [left, top, right, bottom] (0..1).
        src_rect: [f32; 4],
        alpha: f32,
    },
    Pattern {
        fg: Color,
        bg: Color,
    },
}

impl Fill {
    pub fn is_visible(&self) -> bool {
        !matches!(self, Fill::None)
    }

    /// Dolguyu Typst `fill:` ifadesine çevirir (resim dolgusu hariç; o ayrı çizilir).
    pub fn to_typst(&self) -> Option<String> {
        match self {
            Fill::None | Fill::Picture { .. } => None,
            Fill::Solid(c) => Some(c.to_typst()),
            Fill::Pattern { fg, bg } => {
                // Desen dolgusunda yumuşak karışım.
                let mix = |a: u8, b: u8| (a as f32 * 0.35 + b as f32 * 0.65).round() as u8;
                Some(Color { r: mix(fg.r, bg.r), g: mix(fg.g, bg.g), b: mix(fg.b, bg.b), a: fg.a.max(bg.a) }.to_typst())
            }
            Fill::Gradient { stops, angle_deg, radial } => {
                if stops.is_empty() {
                    return None;
                }
                if stops.len() == 1 {
                    return Some(stops[0].1.to_typst());
                }
                let mut sorted = stops.clone();
                sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let args: Vec<String> = sorted
                    .iter()
                    .map(|(p, c)| format!("({}, {:.1}%)", c.to_typst(), (p.clamp(0.0, 1.0)) * 100.0))
                    .collect();
                if *radial {
                    Some(format!("gradient.radial({})", args.join(", ")))
                } else {
                    Some(format!("gradient.linear({}, angle: {:.1}deg)", args.join(", "), angle_deg))
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArrowEnd {
    pub kind: String,
    pub w: String,
    pub len: String,
}

impl ArrowEnd {
    pub fn is_active(&self) -> bool {
        !self.kind.is_empty() && self.kind != "none"
    }

    /// Ok ucu genişliği ve uzunluğu (çizgi kalınlığına göre, pt).
    pub fn dims(&self, stroke_w: f32) -> (f32, f32) {
        let base = stroke_w.max(1.0);
        let wm = match self.w.as_str() {
            "sm" => 2.5,
            "lg" => 5.0,
            _ => 3.5,
        };
        let lm = match self.len.as_str() {
            "sm" => 2.8,
            "lg" => 5.5,
            _ => 4.0,
        };
        ((base * wm).max(4.5), (base * lm).max(5.0))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineStyle {
    pub width: f32,
    pub fill: Fill,
    pub dash: String,
    pub cap: String,
    pub head: Option<ArrowEnd>,
    pub tail: Option<ArrowEnd>,
}

impl Default for LineStyle {
    fn default() -> Self {
        LineStyle {
            width: 0.75,
            fill: Fill::None,
            dash: "solid".into(),
            cap: "flat".into(),
            head: None,
            tail: None,
        }
    }
}

impl LineStyle {
    pub fn is_visible(&self) -> bool {
        self.fill.is_visible() && self.width > 0.0
    }

    /// Çizgiyi Typst `stroke(...)` ifadesine çevirir.
    pub fn to_typst(&self) -> Option<String> {
        if !self.is_visible() {
            return None;
        }
        let paint = self.fill.to_typst()?;
        let dash = match self.dash.as_str() {
            "" | "solid" => None,
            "dot" | "sysDot" => Some("\"dotted\""),
            "dash" | "sysDash" => Some("\"dashed\""),
            "lgDash" => Some("\"loosely-dashed\""),
            "dashDot" | "sysDashDot" => Some("\"dash-dotted\""),
            "lgDashDot" | "lgDashDotDot" => Some("\"loosely-dash-dotted\""),
            _ => Some("\"dashed\""),
        };
        let cap = match self.cap.as_str() {
            "rnd" => Some("\"round\""),
            "sq" => Some("\"square\""),
            _ => None,
        };
        let mut parts = vec![format!("paint: {paint}"), format!("thickness: {:.2}pt", self.width.max(0.25))];
        if let Some(d) = dash {
            parts.push(format!("dash: {d}"));
        }
        if let Some(c) = cap {
            parts.push(format!("cap: {c}"));
        }
        Some(format!("({})", parts.join(", ")))
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub colors: HashMap<String, Color>,
    pub clr_map: HashMap<String, String>,
    pub major_latin: String,
    pub major_ea: String,
    pub major_cs: String,
    pub minor_latin: String,
    pub minor_ea: String,
    pub minor_cs: String,
    pub fill_styles: Vec<Element>,
    pub bg_fill_styles: Vec<Element>,
    pub line_styles: Vec<Element>,
}

impl Default for Theme {
    fn default() -> Self {
        let mut colors = HashMap::new();
        for (k, hex) in [
            ("dk1", "000000"),
            ("lt1", "FFFFFF"),
            ("dk2", "44546A"),
            ("lt2", "E7E6E6"),
            ("accent1", "4472C4"),
            ("accent2", "ED7D31"),
            ("accent3", "A5A5A5"),
            ("accent4", "FFC000"),
            ("accent5", "5B9BD5"),
            ("accent6", "70AD47"),
            ("hlink", "0563C1"),
            ("folHlink", "954F72"),
        ] {
            colors.insert(k.to_string(), Color::from_hex(hex).unwrap());
        }
        let mut clr_map = HashMap::new();
        for (k, v) in [
            ("bg1", "lt1"),
            ("tx1", "dk1"),
            ("bg2", "lt2"),
            ("tx2", "dk2"),
            ("accent1", "accent1"),
            ("accent2", "accent2"),
            ("accent3", "accent3"),
            ("accent4", "accent4"),
            ("accent5", "accent5"),
            ("accent6", "accent6"),
            ("hlink", "hlink"),
            ("folHlink", "folHlink"),
        ] {
            clr_map.insert(k.to_string(), v.to_string());
        }
        Theme {
            colors,
            clr_map,
            major_latin: "Calibri Light".into(),
            major_ea: String::new(),
            major_cs: String::new(),
            minor_latin: "Calibri".into(),
            minor_ea: String::new(),
            minor_cs: String::new(),
            fill_styles: Vec::new(),
            bg_fill_styles: Vec::new(),
            line_styles: Vec::new(),
        }
    }
}

impl Theme {
    pub fn parse(root: &Element) -> Theme {
        let mut t = Theme::default();
        let Some(te) = root.child_local("themeElements") else { return t };
        if let Some(cs) = te.child_local("clrScheme") {
            for slot in cs.elems() {
                if let Some(c) = slot.elems().next().and_then(|e| parse_raw_color(e)) {
                    t.colors.insert(slot.local_name().to_string(), c);
                }
            }
        }
        if let Some(fs) = te.child_local("fontScheme") {
            if let Some(mj) = fs.child_local("majorFont") {
                if let Some(v) = mj.child_local("latin").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.major_latin = v.to_string();
                }
                if let Some(v) = mj.child_local("ea").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.major_ea = v.to_string();
                }
                if let Some(v) = mj.child_local("cs").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.major_cs = v.to_string();
                }
            }
            if let Some(mn) = fs.child_local("minorFont") {
                if let Some(v) = mn.child_local("latin").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.minor_latin = v.to_string();
                }
                if let Some(v) = mn.child_local("ea").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.minor_ea = v.to_string();
                }
                if let Some(v) = mn.child_local("cs").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
                    t.minor_cs = v.to_string();
                }
            }
        }
        if let Some(fmt) = te.child_local("fmtScheme") {
            if let Some(lst) = fmt.child_local("fillStyleLst") {
                t.fill_styles = lst.elems().cloned().collect();
            }
            if let Some(lst) = fmt.child_local("bgFillStyleLst") {
                t.bg_fill_styles = lst.elems().cloned().collect();
            }
            if let Some(lst) = fmt.child_local("lnStyleLst") {
                t.line_styles = lst.elems().cloned().collect();
            }
        }
        t
    }

    pub fn with_clr_map(&self, map_el: &Element) -> Theme {
        let mut t = self.clone();
        for (k, v) in &map_el.attrs {
            let local = k.split_once(':').map(|(_, l)| l).unwrap_or(k);
            t.clr_map.insert(local.to_string(), v.clone());
        }
        t
    }

    /// Tema yazı tipi takma adlarını (`+mj-lt`, `+mn-lt`, …) gerçek yazı tipi adına çözer.
    pub fn resolve_font(&self, name: &str) -> String {
        match name {
            "+mj-lt" => self.major_latin.clone(),
            "+mn-lt" => self.minor_latin.clone(),
            "+mj-ea" => if !self.major_ea.is_empty() { self.major_ea.clone() } else { self.major_latin.clone() },
            "+mn-ea" => if !self.minor_ea.is_empty() { self.minor_ea.clone() } else { self.minor_latin.clone() },
            "+mj-cs" => if !self.major_cs.is_empty() { self.major_cs.clone() } else { self.major_latin.clone() },
            "+mn-cs" => if !self.minor_cs.is_empty() { self.minor_cs.clone() } else { self.minor_latin.clone() },
            other => other.to_string(),
        }
    }

    pub fn scheme_color(&self, name: &str, ph_clr: Option<Color>) -> Option<Color> {
        if name == "phClr" {
            return ph_clr;
        }
        let mapped = self.clr_map.get(name).map(String::as_str).unwrap_or(name);
        self.colors.get(mapped).or_else(|| self.colors.get(name)).copied()
    }

    /// Bir renk öğesini (`a:srgbClr`, `a:schemeClr`, `a:sysClr`, `a:prstClr`, `a:scrgbClr`, `a:hslClr`) çözer.
    pub fn resolve_color_elem(&self, el: &Element, ph_clr: Option<Color>) -> Option<Color> {
        let base = match el.local_name() {
            "srgbClr" => el.attr("val").and_then(Color::from_hex)?,
            "schemeClr" => self.scheme_color(el.attr("val")?, ph_clr)?,
            "sysClr" => el
                .attr("lastClr")
                .and_then(Color::from_hex)
                .or_else(|| match el.attr("val") {
                    Some("windowText") => Some(Color::BLACK),
                    Some("window") => Some(Color::WHITE),
                    _ => None,
                })?,
            "prstClr" => preset_color(el.attr("val")?)?,
            "scrgbClr" => {
                let ch = |k| ((el.attr_f32(k).unwrap_or(0.0) / 100000.0).clamp(0.0, 1.0) * 255.0).round() as u8;
                Color { r: ch("r"), g: ch("g"), b: ch("b"), a: 255 }
            }
            "hslClr" => {
                let h = el.attr_f32("hue").unwrap_or(0.0) / 60000.0;
                let s = (el.attr_f32("sat").unwrap_or(0.0) / 100000.0).clamp(0.0, 1.0);
                let l = (el.attr_f32("lum").unwrap_or(0.0) / 100000.0).clamp(0.0, 1.0);
                hsl_to_rgb(h, s, l, 255)
            }
            _ => return None,
        };
        Some(apply_color_transforms(base, el))
    }

    /// Kapsayıcı içindeki ilk renk alt öğesini çözer.
    pub fn resolve_child_color(&self, parent: &Element, ph_clr: Option<Color>) -> Option<Color> {
        parent.elems().find_map(|e| self.resolve_color_elem(e, ph_clr))
    }

    /// Dolgu öğesini (`noFill`, `solidFill`, `gradFill`, `blipFill`, `pattFill`) çözer.
    pub fn resolve_fill_elem(&self, el: &Element, ph_clr: Option<Color>) -> Option<Fill> {
        match el.local_name() {
            "noFill" => Some(Fill::None),
            "solidFill" => self.resolve_child_color(el, ph_clr).map(Fill::Solid),
            "gradFill" => {
                let mut stops = Vec::new();
                if let Some(gs_lst) = el.child_local("gsLst") {
                    for gs in gs_lst.children_local("gs") {
                        let pos = gs.attr_f32("pos").unwrap_or(0.0) / 100000.0;
                        if let Some(c) = self.resolve_child_color(gs, ph_clr) {
                            stops.push((pos, c));
                        }
                    }
                }
                if stops.is_empty() {
                    return None;
                }
                let radial = el.child_local("path").is_some();
                let angle_deg = el
                    .child_local("lin")
                    .and_then(|l| l.attr_f32("ang"))
                    .map(|a| a / 60000.0)
                    .unwrap_or(90.0);
                Some(Fill::Gradient { stops, angle_deg, radial })
            }
            "blipFill" => {
                let blip = el.child_local("blip")?;
                let r_id = blip.attr_local("embed").or_else(|| blip.attr_local("link"))?.to_string();
                let mut alpha = 1.0f32;
                if let Some(am) = blip.child_local("alphaModFix").and_then(|a| a.attr_f32("amt")) {
                    alpha = (am / 100000.0).clamp(0.0, 1.0);
                }
                let src_rect = el
                    .child_local("srcRect")
                    .map(|sr| {
                        let p = |k| sr.attr_f32(k).unwrap_or(0.0) / 100000.0;
                        [p("l"), p("t"), p("r"), p("b")]
                    })
                    .unwrap_or([0.0; 4]);
                Some(Fill::Picture { r_id, src_rect, alpha })
            }
            "pattFill" => {
                let fg = el
                    .child_local("fgClr")
                    .and_then(|c| self.resolve_child_color(c, ph_clr))
                    .unwrap_or(Color::BLACK);
                let bg = el
                    .child_local("bgClr")
                    .and_then(|c| self.resolve_child_color(c, ph_clr))
                    .unwrap_or(Color::WHITE);
                Some(Fill::Pattern { fg, bg })
            }
            _ => None,
        }
    }

    /// Bir kapsayıcı (`spPr`, `tcPr`, `bgPr`, `rPr`, …) içindeki dolgu öğesini çözer.
    pub fn resolve_fill(&self, container: &Element, ph_clr: Option<Color>) -> Option<Fill> {
        container.elems().find_map(|e| self.resolve_fill_elem(e, ph_clr))
    }

    /// `fillRef` / `bgRef` indeksini (`1..=3` veya `1001..=1003`) tema stilinden çözer.
    pub fn resolve_style_fill(&self, idx: u32, ph_clr: Option<Color>) -> Option<Fill> {
        let el = if idx >= 1001 {
            self.bg_fill_styles.get((idx - 1001) as usize)
        } else if idx >= 1 {
            self.fill_styles.get((idx - 1) as usize)
        } else {
            return Some(Fill::None);
        };
        match el {
            Some(e) => self.resolve_fill_elem(e, ph_clr),
            None => ph_clr.map(Fill::Solid),
        }
    }

    /// `<a:ln>` öğesini çözer.
    pub fn resolve_line(&self, ln: &Element, ph_clr: Option<Color>) -> LineStyle {
        let mut ls = LineStyle::default();
        if let Some(w) = ln.emu("w") {
            ls.width = w;
        }
        if let Some(cap) = ln.attr("cap") {
            ls.cap = cap.to_string();
        }
        if let Some(fill) = self.resolve_fill(ln, ph_clr) {
            ls.fill = fill;
        }
        if let Some(dash) = ln.child_local("prstDash").and_then(|d| d.attr("val")) {
            ls.dash = dash.to_string();
        }
        if let Some(he) = ln.child_local("headEnd") {
            let end = ArrowEnd {
                kind: he.attr("type").unwrap_or("none").to_string(),
                w: he.attr("w").unwrap_or("med").to_string(),
                len: he.attr("len").unwrap_or("med").to_string(),
            };
            if end.is_active() {
                ls.head = Some(end);
            }
        }
        if let Some(te) = ln.child_local("tailEnd") {
            let end = ArrowEnd {
                kind: te.attr("type").unwrap_or("none").to_string(),
                w: te.attr("w").unwrap_or("med").to_string(),
                len: te.attr("len").unwrap_or("med").to_string(),
            };
            if end.is_active() {
                ls.tail = Some(end);
            }
        }
        ls
    }

    /// `lnRef` indeksini (`1..=3`) tema çizgi stilinden çözer.
    pub fn resolve_style_line(&self, idx: u32, ph_clr: Option<Color>) -> Option<LineStyle> {
        if idx == 0 {
            return Some(LineStyle::default());
        }
        let el = self.line_styles.get((idx - 1) as usize)?;
        Some(self.resolve_line(el, ph_clr))
    }
}

fn parse_raw_color(el: &Element) -> Option<Color> {
    match el.local_name() {
        "srgbClr" => el.attr("val").and_then(Color::from_hex),
        "sysClr" => el.attr("lastClr").and_then(Color::from_hex).or_else(|| match el.attr("val") {
            Some("windowText") => Some(Color::BLACK),
            Some("window") => Some(Color::WHITE),
            _ => None,
        }),
        "prstClr" => el.attr("val").and_then(preset_color),
        _ => None,
    }
}

fn rgb_to_hsl(c: Color) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d.abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32, a: u8) -> Color {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s < 1e-6 {
        let v = (l * 255.0).round() as u8;
        return Color { r: v, g: v, b: v, a };
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let hn = h / 360.0;
    Color {
        r: (hue2rgb(hn + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: (hue2rgb(hn) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: (hue2rgb(hn - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        a,
    }
}

fn apply_color_transforms(mut c: Color, el: &Element) -> Color {
    for tr in el.elems() {
        let pct = || tr.attr_f32("val").unwrap_or(0.0) / 100000.0;
        match tr.local_name() {
            "tint" => c = c.tint(pct()),
            "shade" => c = c.shade(pct()),
            "lumMod" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h, s, (l * pct()).clamp(0.0, 1.0), c.a);
            }
            "lumOff" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h, s, (l + pct()).clamp(0.0, 1.0), c.a);
            }
            "satMod" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h, (s * pct()).clamp(0.0, 1.0), l, c.a);
            }
            "satOff" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h, (s + pct()).clamp(0.0, 1.0), l, c.a);
            }
            "hueMod" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h * pct(), s, l, c.a);
            }
            "hueOff" => {
                let (h, s, l) = rgb_to_hsl(c);
                let deg = tr.attr_f32("val").unwrap_or(0.0) / 60000.0;
                c = hsl_to_rgb(h + deg, s, l, c.a);
            }
            "alpha" => c = c.with_alpha(pct()),
            "alphaMod" => c = c.with_alpha((c.a as f32 / 255.0) * pct()),
            "alphaOff" => c = c.with_alpha((c.a as f32 / 255.0) + pct()),
            "inv" => c = Color { r: 255 - c.r, g: 255 - c.g, b: 255 - c.b, a: c.a },
            "comp" => {
                let (h, s, l) = rgb_to_hsl(c);
                c = hsl_to_rgb(h + 180.0, s, l, c.a);
            }
            "gray" => {
                let g = (0.2126 * c.r as f32 + 0.7152 * c.g as f32 + 0.0722 * c.b as f32).round() as u8;
                c = Color { r: g, g, b: g, a: c.a };
            }
            _ => {}
        }
    }
    c
}

fn preset_color(name: &str) -> Option<Color> {
    let hex = match name {
        "black" => "000000",
        "white" => "FFFFFF",
        "red" => "FF0000",
        "green" => "008000",
        "lime" => "00FF00",
        "blue" => "0000FF",
        "yellow" => "FFFF00",
        "cyan" | "aqua" => "00FFFF",
        "magenta" | "fuchsia" => "FF00FF",
        "gray" | "grey" => "808080",
        "dkGray" | "darkGray" | "darkGrey" => "A9A9A9",
        "ltGray" | "lightGray" | "lightGrey" => "D3D3D3",
        "silver" => "C0C0C0",
        "maroon" => "800000",
        "olive" => "808000",
        "purple" => "800080",
        "teal" => "008080",
        "navy" => "000080",
        "orange" => "FFA500",
        "dkOrange" | "darkOrange" => "FF8C00",
        "orangeRed" => "FF4500",
        "gold" => "FFD700",
        "pink" => "FFC0CB",
        "hotPink" => "FF69B4",
        "deepPink" => "FF1493",
        "brown" => "A52A2A",
        "saddleBrown" => "8B4513",
        "sienna" => "A0522D",
        "chocolate" => "D2691E",
        "tan" => "D2B48C",
        "beige" => "F5F5DC",
        "ivory" => "FFFFF0",
        "wheat" => "F5DEB3",
        "linen" => "FAF0E6",
        "snow" => "FFFAFA",
        "honeydew" => "F0FFF0",
        "mintCream" => "F5FFFA",
        "azure" => "F0FFFF",
        "aliceBlue" => "F0F8FF",
        "ghostWhite" => "F8F8FF",
        "whiteSmoke" => "F5F5F5",
        "lavender" => "E6E6FA",
        "dimGray" | "dimGrey" => "696969",
        "slateGray" | "slateGrey" => "708090",
        "dkSlateGray" | "darkSlateGray" => "2F4F4F",
        "ltSlateGray" | "lightSlateGray" => "778899",
        "dkBlue" | "darkBlue" => "00008B",
        "medBlue" | "mediumBlue" => "0000CD",
        "royalBlue" => "4169E1",
        "steelBlue" => "4682B4",
        "cornflowerBlue" => "6495ED",
        "dodgerBlue" => "1E90FF",
        "deepSkyBlue" => "00BFFF",
        "skyBlue" => "87CEEB",
        "ltSkyBlue" | "lightSkyBlue" => "87CEFA",
        "ltBlue" | "lightBlue" => "ADD8E6",
        "powderBlue" => "B0E0E6",
        "midnightBlue" => "191970",
        "indigo" => "4B0082",
        "violet" => "EE82EE",
        "plum" => "DDA0DD",
        "orchid" => "DA70D6",
        "dkViolet" | "darkViolet" => "9400D3",
        "blueViolet" => "8A2BE2",
        "dkOrchid" | "darkOrchid" => "9932CC",
        "dkMagenta" | "darkMagenta" => "8B008B",
        "crimson" => "DC143C",
        "firebrick" => "B22222",
        "dkRed" | "darkRed" => "8B0000",
        "indianRed" => "CD5C5C",
        "coral" => "FF7F50",
        "tomato" => "FF6347",
        "salmon" => "FA8072",
        "dkGreen" | "darkGreen" => "006400",
        "forestGreen" => "228B22",
        "seaGreen" => "2E8B57",
        "medSeaGreen" | "mediumSeaGreen" => "3CB371",
        "limeGreen" => "32CD32",
        "ltGreen" | "lightGreen" => "90EE90",
        "yellowGreen" => "9ACD32",
        "oliveDrab" => "6B8E23",
        "dkCyan" | "darkCyan" => "008B8B",
        "ltCyan" | "lightCyan" => "E0FFFF",
        "turquoise" => "40E0D0",
        "dkTurquoise" | "darkTurquoise" => "00CED1",
        "ltYellow" | "lightYellow" => "FFFFE0",
        "khaki" => "F0E68C",
        "dkKhaki" | "darkKhaki" => "BDB76B",
        _ => return None,
    };
    Color::from_hex(hex)
}
