//! Paragraf, metin parçası (run) ve tablo özellikleri; stil mirası.

use std::collections::HashMap;

use super::dom::Element;

/// twip (1/20 pt) → pt
pub fn twip(v: &str) -> Option<f32> {
    v.parse::<f32>().ok().map(|t| t / 20.0)
}

pub fn attr_twip(e: &Element, name: &str) -> Option<f32> {
    e.attr(name).and_then(twip)
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VertAlign {
    #[default]
    Baseline,
    Super,
    Sub,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunProps {
    pub font: Option<String>,
    pub font_theme: Option<String>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub hidden: Option<bool>,
    pub color: Option<String>,
    pub highlight: Option<String>,
    pub vert: Option<VertAlign>,
}

impl RunProps {
    pub fn merge(&mut self, o: &RunProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(size, bold, italic, underline, strike, caps, small_caps, hidden, color, highlight, vert);
        if o.font.is_some() || o.font_theme.is_some() {
            self.font = o.font.clone();
            self.font_theme = o.font_theme.clone();
        }
    }

    pub fn parse(rpr: &Element) -> RunProps {
        let mut p = RunProps::default();
        for e in rpr.elems() {
            match e.name.as_str() {
                "w:rFonts" => {
                    if let Some(f) = e.attr("w:ascii").or_else(|| e.attr("w:hAnsi")) {
                        p.font = Some(f.to_string());
                        p.font_theme = None;
                    } else if let Some(t) = e.attr("w:asciiTheme").or_else(|| e.attr("w:hAnsiTheme")) {
                        p.font_theme = Some(t.to_string());
                        p.font = None;
                    }
                }
                "w:sz" => p.size = e.val().and_then(|v| v.parse::<f32>().ok()).map(|v| v / 2.0),
                "w:b" => p.bold = Some(e.on()),
                "w:i" => p.italic = Some(e.on()),
                "w:u" => p.underline = Some(!matches!(e.val(), Some("none") | Some("0"))),
                "w:strike" | "w:dstrike" => p.strike = Some(e.on()),
                "w:caps" => p.caps = Some(e.on()),
                "w:smallCaps" => p.small_caps = Some(e.on()),
                "w:vanish" | "w:specVanish" => p.hidden = Some(e.on()),
                "w:color" => {
                    p.color = e.val().filter(|v| *v != "auto" && v.len() == 6).map(str::to_string);
                    if e.val() == Some("auto") {
                        p.color = Some("auto".into());
                    }
                }
                "w:highlight" => p.highlight = e.val().and_then(highlight_hex).map(str::to_string),
                "w:shd" => {
                    if let Some(fill) = e.attr("w:fill").filter(|f| *f != "auto" && f.len() == 6) {
                        if !fill.eq_ignore_ascii_case("FFFFFF") {
                            p.highlight = Some(fill.to_string());
                        }
                    }
                }
                "w:vertAlign" => {
                    p.vert = Some(match e.val() {
                        Some("superscript") => VertAlign::Super,
                        Some("subscript") => VertAlign::Sub,
                        _ => VertAlign::Baseline,
                    })
                }
                _ => {}
            }
        }
        p
    }
}

fn highlight_hex(name: &str) -> Option<&'static str> {
    Some(match name {
        "yellow" => "FFFF00",
        "green" => "00FF00",
        "cyan" => "00FFFF",
        "magenta" => "FF00FF",
        "blue" => "0000FF",
        "red" => "FF0000",
        "darkBlue" => "000080",
        "darkCyan" => "008080",
        "darkGreen" => "008000",
        "darkMagenta" => "800080",
        "darkRed" => "800000",
        "darkYellow" => "808000",
        "darkGray" => "808080",
        "lightGray" => "C0C0C0",
        "black" => "000000",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineRule {
    Auto,
    Exact,
    AtLeast,
}

#[derive(Clone, Debug, Default)]
pub struct ParaProps {
    pub style: Option<String>,
    pub align: Option<Align>,
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub line: Option<(f32, LineRule)>,
    pub ind_left: Option<f32>,
    pub ind_right: Option<f32>,
    pub first_line: Option<f32>,
    pub hanging: Option<f32>,
    pub num: Option<(String, usize)>,
    pub page_break_before: Option<bool>,
    pub contextual: Option<bool>,
    pub no_hyphen: Option<bool>,
    pub shading: Option<String>,
    pub tabs: Vec<(f32, String)>,
    /// Metin parçalarının stilden gelen varsayılan özellikleri.
    pub run: RunProps,
    /// Paragraf işaretinin özellikleri (boş paragrafın yüksekliği için); doğrudan biçim dahil.
    pub mark: RunProps,
}

impl ParaProps {
    pub fn merge(&mut self, o: &ParaProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(align, before, after, line, ind_left, ind_right, page_break_before, contextual, no_hyphen, shading, num);
        // Girinti: firstLine ve hanging birbirini dışlar.
        if o.first_line.is_some() {
            self.first_line = o.first_line;
            self.hanging = None;
        }
        if o.hanging.is_some() {
            self.hanging = o.hanging;
            self.first_line = None;
        }
        if !o.tabs.is_empty() {
            self.tabs = o.tabs.clone();
        }
        self.run.merge(&o.run);
    }

    pub fn parse(ppr: &Element) -> ParaProps {
        let mut p = ParaProps::default();
        for e in ppr.elems() {
            match e.name.as_str() {
                "w:pStyle" => p.style = e.val().map(str::to_string),
                "w:jc" => {
                    p.align = Some(match e.val() {
                        Some("center") => Align::Center,
                        Some("right") | Some("end") => Align::Right,
                        Some("both") | Some("distribute") => Align::Justify,
                        _ => Align::Left,
                    })
                }
                "w:spacing" => {
                    if e.attr("w:beforeAutospacing").map(|v| v == "1").unwrap_or(false) {
                        p.before = Some(14.0);
                    } else if let Some(v) = attr_twip(e, "w:before") {
                        p.before = Some(v);
                    }
                    if e.attr("w:afterAutospacing").map(|v| v == "1").unwrap_or(false) {
                        p.after = Some(14.0);
                    } else if let Some(v) = attr_twip(e, "w:after") {
                        p.after = Some(v);
                    }
                    if let Some(line) = e.attr("w:line").and_then(|v| v.parse::<f32>().ok()) {
                        let rule = match e.attr("w:lineRule") {
                            Some("exact") => LineRule::Exact,
                            Some("atLeast") => LineRule::AtLeast,
                            _ => LineRule::Auto,
                        };
                        let value = if rule == LineRule::Auto { line / 240.0 } else { line / 20.0 };
                        p.line = Some((value, rule));
                    }
                }
                "w:ind" => {
                    if let Some(v) = attr_twip(e, "w:left").or_else(|| attr_twip(e, "w:start")) {
                        p.ind_left = Some(v);
                    }
                    if let Some(v) = attr_twip(e, "w:right").or_else(|| attr_twip(e, "w:end")) {
                        p.ind_right = Some(v);
                    }
                    if let Some(v) = attr_twip(e, "w:hanging") {
                        p.hanging = Some(v);
                        p.first_line = None;
                    } else if let Some(v) = attr_twip(e, "w:firstLine") {
                        p.first_line = Some(v);
                        p.hanging = None;
                    }
                }
                "w:numPr" => {
                    let id = e.child("w:numId").and_then(|n| n.val()).map(str::to_string);
                    let lvl = e.child("w:ilvl").and_then(|n| n.val()).and_then(|v| v.parse().ok()).unwrap_or(0);
                    if let Some(id) = id {
                        p.num = Some((id, lvl));
                    }
                }
                "w:pageBreakBefore" => p.page_break_before = Some(e.on()),
                "w:contextualSpacing" => p.contextual = Some(e.on()),
                "w:suppressAutoHyphens" => p.no_hyphen = Some(e.on()),
                "w:shd" => {
                    p.shading = e.attr("w:fill").filter(|f| *f != "auto" && f.len() == 6).map(str::to_string)
                }
                "w:tabs" => {
                    for t in e.children_named("w:tab") {
                        if let (Some(kind), Some(pos)) = (t.val(), attr_twip(t, "w:pos")) {
                            if kind != "clear" {
                                p.tabs.push((pos, kind.to_string()));
                            }
                        }
                    }
                }
                "w:rPr" => p.run = RunProps::parse(e),
                _ => {}
            }
        }
        p
    }
}

/// Kenarlık çizgisi: kalınlık (pt) ve renk; `None` çizgisiz demek.
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: String,
    pub double: bool,
}

pub fn parse_border(e: &Element) -> Option<Option<Border>> {
    let val = e.val()?;
    if matches!(val, "nil" | "none") {
        return Some(None);
    }
    let sz = e.attr("w:sz").and_then(|v| v.parse::<f32>().ok()).unwrap_or(4.0) / 8.0;
    let color = e.attr("w:color").filter(|c| *c != "auto" && c.len() == 6).unwrap_or("000000");
    Some(Some(Border { width: sz.max(0.25), color: color.to_string(), double: val == "double" }))
}

#[derive(Clone, Debug, Default)]
pub struct Borders {
    pub top: Option<Option<Border>>,
    pub left: Option<Option<Border>>,
    pub bottom: Option<Option<Border>>,
    pub right: Option<Option<Border>>,
    pub inside_h: Option<Option<Border>>,
    pub inside_v: Option<Option<Border>>,
}

impl Borders {
    pub fn parse(e: &Element) -> Borders {
        let mut b = Borders::default();
        for c in e.elems() {
            let v = parse_border(c);
            match c.name.as_str() {
                "w:top" => b.top = v,
                "w:left" | "w:start" => b.left = v,
                "w:bottom" => b.bottom = v,
                "w:right" | "w:end" => b.right = v,
                "w:insideH" => b.inside_h = v,
                "w:insideV" => b.inside_v = v,
                _ => {}
            }
        }
        b
    }

    pub fn merge(&mut self, o: &Borders) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(top, left, bottom, right, inside_h, inside_v);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Margins {
    pub top: Option<f32>,
    pub left: Option<f32>,
    pub bottom: Option<f32>,
    pub right: Option<f32>,
}

impl Margins {
    pub fn parse(e: &Element) -> Margins {
        let mut m = Margins::default();
        for c in e.elems() {
            let v = c.attr("w:w").and_then(twip);
            match c.name.as_str() {
                "w:top" => m.top = v,
                "w:left" | "w:start" => m.left = v,
                "w:bottom" => m.bottom = v,
                "w:right" | "w:end" => m.right = v,
                _ => {}
            }
        }
        m
    }

    pub fn merge(&mut self, o: &Margins) {
        if o.top.is_some() {
            self.top = o.top;
        }
        if o.left.is_some() {
            self.left = o.left;
        }
        if o.bottom.is_some() {
            self.bottom = o.bottom;
        }
        if o.right.is_some() {
            self.right = o.right;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TableStyle {
    pub borders: Borders,
    pub margins: Margins,
    pub para: ParaProps,
}

#[derive(Default)]
pub struct Style {
    pub based_on: Option<String>,
    pub para: ParaProps,
    pub table: TableStyle,
}

/// Seviye tanımı (numbering.xml).
#[derive(Clone, Debug, Default)]
pub struct Level {
    pub start: i64,
    pub format: String,
    pub text: String,
    pub para: ParaProps,
}

#[derive(Default)]
pub struct Styles {
    pub styles: HashMap<String, Style>,
    pub default_para: Option<String>,
    pub doc_para: ParaProps,
    pub theme_minor: String,
    pub theme_major: String,
    /// Tema renkleri (accent1, dk1, lt1, …) → "RRGGBB".
    pub theme_colors: HashMap<String, String>,
    /// numId → (abstractNumId, seviye başlangıç geçersiz kılmaları)
    pub nums: HashMap<String, (String, HashMap<usize, i64>)>,
    pub abstracts: HashMap<String, Vec<Level>>,
}

impl Styles {
    pub fn load(styles: Option<&Element>, numbering: Option<&Element>, theme: Option<&Element>) -> Styles {
        let mut s = Styles { theme_minor: "Calibri".into(), theme_major: "Cambria".into(), ..Default::default() };
        if let Some(scheme) = theme.and_then(|t| t.find("a:clrScheme")) {
            for c in scheme.elems() {
                let name = c.name.trim_start_matches("a:").to_string();
                let hex = c
                    .child("a:srgbClr")
                    .and_then(|x| x.attr("val"))
                    .or_else(|| c.child("a:sysClr").and_then(|x| x.attr("lastClr")));
                if let Some(h) = hex {
                    s.theme_colors.insert(name, h.to_uppercase());
                }
            }
        }
        if let Some(theme) = theme {
            if let Some(f) = theme.find("a:minorFont").and_then(|m| m.child("a:latin")).and_then(|l| l.attr("typeface")) {
                s.theme_minor = f.to_string();
            }
            if let Some(f) = theme.find("a:majorFont").and_then(|m| m.child("a:latin")).and_then(|l| l.attr("typeface")) {
                s.theme_major = f.to_string();
            }
        }
        if let Some(root) = styles {
            if let Some(dd) = root.child("w:docDefaults") {
                if let Some(rpr) = dd.child("w:rPrDefault").and_then(|r| r.child("w:rPr")) {
                    s.doc_para.run = RunProps::parse(rpr);
                }
                if let Some(ppr) = dd.child("w:pPrDefault").and_then(|r| r.child("w:pPr")) {
                    let run = s.doc_para.run.clone();
                    s.doc_para = ParaProps::parse(ppr);
                    s.doc_para.run = run;
                }
            }
            for st in root.children_named("w:style") {
                let Some(id) = st.attr("w:styleId") else { continue };
                let mut style = Style { based_on: st.child("w:basedOn").and_then(|b| b.val()).map(str::to_string), ..Default::default() };
                if let Some(ppr) = st.child("w:pPr") {
                    style.para = ParaProps::parse(ppr);
                }
                if let Some(rpr) = st.child("w:rPr") {
                    style.para.run = RunProps::parse(rpr);
                }
                if let Some(tblpr) = st.child("w:tblPr") {
                    if let Some(b) = tblpr.child("w:tblBorders") {
                        style.table.borders = Borders::parse(b);
                    }
                    if let Some(m) = tblpr.child("w:tblCellMar") {
                        style.table.margins = Margins::parse(m);
                    }
                }
                style.table.para = style.para.clone();
                if st.attr("w:type") == Some("paragraph") && st.attr("w:default").map(|d| d == "1" || d == "true").unwrap_or(false) {
                    s.default_para = Some(id.to_string());
                }
                s.styles.insert(id.to_string(), style);
            }
        }
        if let Some(root) = numbering {
            for an in root.children_named("w:abstractNum") {
                let Some(id) = an.attr("w:abstractNumId") else { continue };
                let mut levels = Vec::new();
                for lvl in an.children_named("w:lvl") {
                    let idx: usize = lvl.attr("w:ilvl").and_then(|v| v.parse().ok()).unwrap_or(levels.len());
                    let mut level = Level {
                        start: lvl.child("w:start").and_then(|e| e.val()).and_then(|v| v.parse().ok()).unwrap_or(1),
                        format: lvl.child("w:numFmt").and_then(|e| e.val()).unwrap_or("decimal").to_string(),
                        text: lvl.child("w:lvlText").and_then(|e| e.val()).unwrap_or("").to_string(),
                        para: lvl.child("w:pPr").map(ParaProps::parse).unwrap_or_default(),
                    };
                    if let Some(rpr) = lvl.child("w:rPr") {
                        level.para.run = RunProps::parse(rpr);
                    }
                    if levels.len() <= idx {
                        levels.resize(idx + 1, Level::default());
                    }
                    levels[idx] = level;
                }
                s.abstracts.insert(id.to_string(), levels);
            }
            for num in root.children_named("w:num") {
                let (Some(id), Some(abs)) = (num.attr("w:numId"), num.child("w:abstractNumId").and_then(|a| a.val())) else {
                    continue;
                };
                let mut overrides = HashMap::new();
                for o in num.children_named("w:lvlOverride") {
                    let lvl: usize = o.attr("w:ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
                    if let Some(start) = o.child("w:startOverride").and_then(|e| e.val()).and_then(|v| v.parse().ok()) {
                        overrides.insert(lvl, start);
                    }
                }
                s.nums.insert(id.to_string(), (abs.to_string(), overrides));
            }
        }
        s
    }

    /// Bir stilin miras zinciriyle birleşmiş paragraf özellikleri (docDefaults dahil değil).
    pub fn style_para(&self, id: &str) -> ParaProps {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        while let Some(c) = cur {
            if chain.contains(&c) || chain.len() > 20 {
                break;
            }
            let next = self.styles.get(&c).and_then(|s| s.based_on.clone());
            chain.push(c);
            cur = next;
        }
        let mut p = ParaProps::default();
        for id in chain.iter().rev() {
            if let Some(st) = self.styles.get(id) {
                p.merge(&st.para);
            }
        }
        p
    }

    pub fn table_style(&self, id: &str) -> TableStyle {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        while let Some(c) = cur {
            if chain.contains(&c) || chain.len() > 20 {
                break;
            }
            let next = self.styles.get(&c).and_then(|s| s.based_on.clone());
            chain.push(c);
            cur = next;
        }
        let mut t = TableStyle::default();
        for id in chain.iter().rev() {
            if let Some(st) = self.styles.get(id) {
                t.borders.merge(&st.table.borders);
                t.margins.merge(&st.table.margins);
                t.para.merge(&st.table.para);
            }
        }
        t
    }

    /// Paragrafın son özellikleri: docDefaults → (tablo stili) → paragraf stili → numaralandırma → doğrudan.
    pub fn resolve_para(&self, direct: &ParaProps, table: Option<&ParaProps>) -> ParaProps {
        let mut p = self.doc_para.clone();
        if let Some(t) = table {
            p.merge(t);
        }
        let style = direct.style.clone().or_else(|| self.default_para.clone());
        if let Some(id) = &style {
            p.merge(&self.style_para(id));
        }
        // Numaralandırma seviyesinin girintisi, stilden sonra ama doğrudan biçimden önce gelir.
        let num = direct.num.clone().or_else(|| p.num.clone());
        if let Some((id, lvl)) = &num {
            if let Some(level) = self.level(id, *lvl) {
                let mut lp = level.para.clone();
                lp.run = RunProps::default();
                p.merge(&lp);
            }
        }
        // Paragraf işaretinin doğrudan biçimi metne uygulanmaz, yalnızca işarete.
        let style_run = p.run.clone();
        p.merge(direct);
        p.mark = p.run.clone();
        p.run = style_run;
        p.style = style;
        p.num = num.filter(|(id, _)| id != "0");
        p
    }

    pub fn resolve_run(&self, para: &ParaProps, char_style: Option<&str>, direct: &RunProps) -> RunProps {
        let mut r = para.run.clone();
        if let Some(id) = char_style {
            let st = self.style_para(id);
            r.merge(&st.run);
        }
        r.merge(direct);
        r
    }

    pub fn level(&self, num_id: &str, lvl: usize) -> Option<&Level> {
        let (abs, _) = self.nums.get(num_id)?;
        self.abstracts.get(abs)?.get(lvl)
    }

    pub fn font_name(&self, r: &RunProps) -> String {
        if let Some(f) = &r.font {
            return f.clone();
        }
        match r.font_theme.as_deref() {
            Some(t) if t.starts_with("major") => self.theme_major.clone(),
            _ => self.theme_minor.clone(),
        }
    }
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        t = t.rem_euclid(1.0);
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
    (hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

impl Styles {
    /// DrawingML renk öğesini (srgbClr, schemeClr, sysClr + lumMod/lumOff/shade/tint) "RRGGBB"ye çevirir.
    pub fn drawing_color(&self, fill: &Element) -> Option<String> {
        let c = fill.elems().find(|e| matches!(e.name.as_str(), "a:srgbClr" | "a:schemeClr" | "a:sysClr" | "a:prstClr"))?;
        let base = match c.name.as_str() {
            "a:srgbClr" => c.attr("val")?.to_uppercase(),
            "a:sysClr" => c.attr("lastClr").unwrap_or("000000").to_uppercase(),
            "a:prstClr" => match c.attr("val")? {
                "white" => "FFFFFF".into(),
                "black" => "000000".into(),
                "red" => "FF0000".into(),
                "green" => "008000".into(),
                "blue" => "0000FF".into(),
                "yellow" => "FFFF00".into(),
                "gray" => "808080".into(),
                _ => "000000".into(),
            },
            _ => {
                let name = match c.attr("val")? {
                    "tx1" => "dk1",
                    "bg1" => "lt1",
                    "tx2" => "dk2",
                    "bg2" => "lt2",
                    other => other,
                };
                self.theme_colors.get(name)?.clone()
            }
        };
        if base.len() != 6 {
            return None;
        }
        let ch = |i: usize| u8::from_str_radix(&base[i..i + 2], 16).unwrap_or(0) as f32 / 255.0;
        let (mut r, mut g, mut b) = (ch(0), ch(2), ch(4));
        let pct = |e: &Element| e.attr("val").and_then(|v| v.parse::<f32>().ok()).map(|v| v / 100000.0);
        for m in c.elems() {
            match m.name.as_str() {
                "a:lumMod" | "a:lumOff" => {
                    let (h, s, mut l) = rgb_to_hsl(r, g, b);
                    if let Some(v) = pct(m) {
                        if m.name == "a:lumMod" { l *= v } else { l += v }
                    }
                    (r, g, b) = hsl_to_rgb(h, s, l.clamp(0.0, 1.0));
                }
                "a:shade" => {
                    if let Some(v) = pct(m) {
                        (r, g, b) = (r * v, g * v, b * v);
                    }
                }
                "a:tint" => {
                    if let Some(v) = pct(m) {
                        (r, g, b) = (r + (1.0 - r) * (1.0 - v), g + (1.0 - g) * (1.0 - v), b + (1.0 - b) * (1.0 - v));
                    }
                }
                _ => {}
            }
        }
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(format!("{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b)))
    }
}
