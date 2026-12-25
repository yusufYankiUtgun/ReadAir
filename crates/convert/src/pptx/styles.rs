//! PresentationML konum, yer tutucu mirası, paragraf/metin stil zinciri ve tablo stilleri.

use std::collections::HashMap;

use super::dom::Element;
use super::theme::{Color, Fill, LineStyle, Theme};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Xfrm {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Saat yönünde dönüş açısı (derece).
    pub rot: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Xfrm {
    pub fn parse(xfrm: &Element) -> Option<Xfrm> {
        let off = xfrm.child_local("off")?;
        let ext = xfrm.child_local("ext")?;
        Some(Xfrm {
            x: off.emu("x").unwrap_or(0.0),
            y: off.emu("y").unwrap_or(0.0),
            w: ext.emu("cx").unwrap_or(0.0),
            h: ext.emu("cy").unwrap_or(0.0),
            rot: xfrm.attr_f32("rot").map(|v| v / 60000.0).unwrap_or(0.0),
            flip_h: xfrm.attr_bool("flipH").unwrap_or(false),
            flip_v: xfrm.attr_bool("flipV").unwrap_or(false),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Caps {
    #[default]
    None,
    All,
    Small,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VertText {
    #[default]
    Horz,
    Vert,
    Vert270,
}

#[derive(Clone, Debug, Default)]
pub struct BodyProps {
    pub l_ins: Option<f32>,
    pub t_ins: Option<f32>,
    pub r_ins: Option<f32>,
    pub b_ins: Option<f32>,
    pub anchor: Option<VAlign>,
    pub anchor_ctr: Option<bool>,
    pub wrap: Option<bool>,
    pub vert: Option<VertText>,
    pub font_scale: Option<f32>,
    pub ln_spc_reduction: Option<f32>,
    pub sp_autofit: bool,
}

impl BodyProps {
    pub fn parse(bp: &Element) -> BodyProps {
        let mut p = BodyProps::default();
        p.l_ins = bp.emu("lIns");
        p.t_ins = bp.emu("tIns");
        p.r_ins = bp.emu("rIns");
        p.b_ins = bp.emu("bIns");
        if let Some(a) = bp.attr("anchor") {
            p.anchor = Some(match a {
                "ctr" => VAlign::Middle,
                "b" => VAlign::Bottom,
                _ => VAlign::Top,
            });
        }
        p.anchor_ctr = bp.attr_bool("anchorCtr");
        if let Some(w) = bp.attr("wrap") {
            p.wrap = Some(w != "none");
        }
        if let Some(v) = bp.attr("vert") {
            p.vert = Some(match v {
                "vert" | "eaVert" | "mongolianVert" => VertText::Vert,
                "vert270" => VertText::Vert270,
                _ => VertText::Horz,
            });
        }
        if let Some(af) = bp.child_local("normAutofit") {
            p.font_scale = Some(af.attr_f32("fontScale").map(|v| v / 100000.0).unwrap_or(1.0));
            p.ln_spc_reduction = Some(af.attr_f32("lnSpcReduction").map(|v| v / 100000.0).unwrap_or(0.0));
        }
        if bp.child_local("spAutoFit").is_some() {
            p.sp_autofit = true;
        }
        p
    }

    pub fn merge(&mut self, o: &BodyProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f; } )* };
        }
        take!(l_ins, t_ins, r_ins, b_ins, anchor, anchor_ctr, wrap, vert, font_scale, ln_spc_reduction);
        if o.sp_autofit {
            self.sp_autofit = true;
        }
    }

    pub fn insets(&self) -> [f32; 4] {
        // PowerPoint varsayılan metin kutusu iç boşlukları: sol/sağ 0.1 inç (7.2 pt), üst/alt 0.05 inç (3.6 pt).
        [
            self.l_ins.unwrap_or(7.2),
            self.t_ins.unwrap_or(3.6),
            self.r_ins.unwrap_or(7.2),
            self.b_ins.unwrap_or(3.6),
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Bullet {
    None,
    Char(String),
    AutoNum { kind: String, start_at: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineSpacing {
    Pct(f32),
    Pts(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParaSpacing {
    Pct(f32),
    Pts(f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunStyle {
    pub font: Option<String>,
    pub ea_font: Option<String>,
    pub cs_font: Option<String>,
    pub sym_font: Option<String>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub caps: Option<Caps>,
    pub baseline: Option<f32>,
    pub spc: Option<f32>,
    pub fill: Option<Fill>,
    pub highlight: Option<Color>,
    pub link_rid: Option<String>,
}

impl RunStyle {
    pub fn parse(rpr: &Element, theme: &Theme, ph_clr: Option<Color>) -> RunStyle {
        let mut r = RunStyle::default();
        if let Some(sz) = rpr.attr_f32("sz") {
            r.size = Some(sz / 100.0);
        }
        r.bold = rpr.attr_bool("b");
        r.italic = rpr.attr_bool("i");
        if let Some(u) = rpr.attr("u") {
            r.underline = Some(u != "none");
        }
        if let Some(s) = rpr.attr("strike") {
            r.strike = Some(s != "noStrike");
        }
        if let Some(c) = rpr.attr("cap") {
            r.caps = Some(match c {
                "all" => Caps::All,
                "small" => Caps::Small,
                _ => Caps::None,
            });
        }
        if let Some(bl) = rpr.attr_f32("baseline") {
            r.baseline = Some(bl / 1000.0);
        }
        if let Some(spc) = rpr.attr_f32("spc") {
            r.spc = Some(spc / 100.0);
        }
        if let Some(f) = theme.resolve_fill(rpr, ph_clr) {
            r.fill = Some(f);
        }
        if let Some(hl) = rpr.child_local("highlight").and_then(|h| theme.resolve_child_color(h, ph_clr)) {
            r.highlight = Some(hl);
        }
        if let Some(lat) = rpr.child_local("latin").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
            r.font = Some(theme.resolve_font(lat));
        }
        if let Some(ea) = rpr.child_local("ea").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
            r.ea_font = Some(theme.resolve_font(ea));
        }
        if let Some(cs) = rpr.child_local("cs").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
            r.cs_font = Some(theme.resolve_font(cs));
        }
        if let Some(sym) = rpr.child_local("sym").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
            r.sym_font = Some(theme.resolve_font(sym));
        }
        if let Some(hl) = rpr.child_local("hlinkClick").and_then(|h| h.attr("r:id").or_else(|| h.attr_local("id"))) {
            r.link_rid = Some(hl.to_string());
        }
        r
    }

    pub fn merge(&mut self, o: &RunStyle) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(font, ea_font, cs_font, sym_font, size, bold, italic, underline, strike, caps, baseline, spc, fill, highlight, link_rid);
    }
}

#[derive(Clone, Debug, Default)]
pub struct ParaStyle {
    pub mar_l: Option<f32>,
    pub mar_r: Option<f32>,
    pub indent: Option<f32>,
    pub align: Option<HAlign>,
    pub def_tab_sz: Option<f32>,
    pub tabs: Vec<(f32, HAlign)>,
    pub ln_spc: Option<LineSpacing>,
    pub spc_bef: Option<ParaSpacing>,
    pub spc_aft: Option<ParaSpacing>,
    pub bullet: Option<Bullet>,
    pub bu_font: Option<String>,
    pub bu_clr: Option<Color>,
    pub bu_sz_pct: Option<f32>,
    pub bu_sz_pts: Option<f32>,
    pub def_rpr: RunStyle,
}

fn parse_spacing(el: &Element) -> Option<ParaSpacing> {
    if let Some(p) = el.child_local("spcPct").and_then(|e| e.attr_f32("val")) {
        Some(ParaSpacing::Pct(p / 100000.0))
    } else if let Some(p) = el.child_local("spcPts").and_then(|e| e.attr_f32("val")) {
        Some(ParaSpacing::Pts(p / 100.0))
    } else {
        None
    }
}

fn parse_line_spacing(el: &Element) -> Option<LineSpacing> {
    if let Some(p) = el.child_local("spcPct").and_then(|e| e.attr_f32("val")) {
        Some(LineSpacing::Pct(p / 100000.0))
    } else if let Some(p) = el.child_local("spcPts").and_then(|e| e.attr_f32("val")) {
        Some(LineSpacing::Pts(p / 100.0))
    } else {
        None
    }
}

impl ParaStyle {
    pub fn parse(ppr: &Element, theme: &Theme, ph_clr: Option<Color>) -> ParaStyle {
        let mut p = ParaStyle::default();
        p.mar_l = ppr.emu("marL");
        p.mar_r = ppr.emu("marR");
        p.indent = ppr.emu("indent");
        p.def_tab_sz = ppr.emu("defTabSz");
        if let Some(algn) = ppr.attr("algn") {
            p.align = Some(match algn {
                "ctr" => HAlign::Center,
                "r" => HAlign::Right,
                "just" | "justLow" | "dist" => HAlign::Justify,
                _ => HAlign::Left,
            });
        }
        if let Some(ls) = ppr.child_local("lnSpc") {
            p.ln_spc = parse_line_spacing(ls);
        }
        if let Some(sb) = ppr.child_local("spcBef") {
            p.spc_bef = parse_spacing(sb);
        }
        if let Some(sa) = ppr.child_local("spcAft") {
            p.spc_aft = parse_spacing(sa);
        }
        if let Some(tl) = ppr.child_local("tabLst") {
            for t in tl.children_local("tab") {
                if let Some(pos) = t.emu("pos") {
                    let algn = match t.attr("algn") {
                        Some("ctr") => HAlign::Center,
                        Some("r") => HAlign::Right,
                        _ => HAlign::Left,
                    };
                    p.tabs.push((pos, algn));
                }
            }
        }
        if ppr.child_local("buNone").is_some() {
            p.bullet = Some(Bullet::None);
        } else if let Some(bc) = ppr.child_local("buChar") {
            if let Some(ch) = bc.attr("char") {
                p.bullet = Some(Bullet::Char(ch.to_string()));
            }
        } else if let Some(ba) = ppr.child_local("buAutoNum") {
            let kind = ba.attr("type").unwrap_or("arabicPeriod").to_string();
            let start_at = ba.attr_i64("startAt").unwrap_or(1) as i32;
            p.bullet = Some(Bullet::AutoNum { kind, start_at });
        }
        if let Some(bf) = ppr.child_local("buFont").and_then(|e| e.attr("typeface")).filter(|s| !s.is_empty()) {
            p.bu_font = Some(theme.resolve_font(bf));
        }
        if let Some(bc) = ppr.child_local("buClr").and_then(|c| theme.resolve_child_color(c, ph_clr)) {
            p.bu_clr = Some(bc);
        }
        if let Some(bs) = ppr.child_local("buSzPct").and_then(|e| e.attr_f32("val")) {
            p.bu_sz_pct = Some(bs / 100000.0);
        }
        if let Some(bs) = ppr.child_local("buSzPts").and_then(|e| e.attr_f32("val")) {
            p.bu_sz_pts = Some(bs / 100.0);
        }
        if let Some(dr) = ppr.child_local("defRPr") {
            p.def_rpr = RunStyle::parse(dr, theme, ph_clr);
        }
        p
    }

    pub fn merge(&mut self, o: &ParaStyle) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(mar_l, mar_r, indent, align, def_tab_sz, ln_spc, spc_bef, spc_aft, bullet, bu_font, bu_clr, bu_sz_pct, bu_sz_pts);
        if !o.tabs.is_empty() {
            self.tabs = o.tabs.clone();
        }
        self.def_rpr.merge(&o.def_rpr);
    }
}

/// 9 seviyeli paragraf stili listesi (`lstStyle`, `titleStyle`, `bodyStyle`, `otherStyle`, `defaultTextStyle`).
#[derive(Clone, Debug, Default)]
pub struct LevelStyles {
    pub def: ParaStyle,
    pub levels: [ParaStyle; 9],
}

impl LevelStyles {
    pub fn parse(el: &Element, theme: &Theme) -> LevelStyles {
        let mut ls = LevelStyles::default();
        if let Some(d) = el.child_local("defPPr") {
            ls.def = ParaStyle::parse(d, theme, None);
        }
        for i in 0..9 {
            let tag = format!("lvl{}pPr", i + 1);
            if let Some(p) = el.child_local(&tag) {
                ls.levels[i] = ParaStyle::parse(p, theme, None);
            }
        }
        ls
    }

    pub fn apply(&self, lvl: usize, out: &mut ParaStyle) {
        out.merge(&self.def);
        if let Some(l) = self.levels.get(lvl.min(8)) {
            out.merge(l);
        }
    }
}

/// Yer tutucu kimliği (`<p:ph type="..." idx="..."/>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placeholder {
    pub kind: Option<String>,
    pub idx: Option<String>,
}

impl Placeholder {
    pub fn from_shape(sp: &Element) -> Option<Placeholder> {
        let ph = sp
            .child_local("nvSpPr")
            .or_else(|| sp.child_local("nvPicPr"))
            .or_else(|| sp.child_local("nvGraphicFramePr"))?
            .child_local("nvPr")?
            .child_local("ph")?;
        Some(Placeholder {
            kind: ph.attr("type").map(str::to_string),
            idx: ph.attr("idx").map(str::to_string),
        })
    }

    /// Asıl slayt `txStyles` kategorisi: `"title"`, `"body"` ya da `"other"`.
    pub fn master_category(&self) -> &'static str {
        match self.kind.as_deref() {
            Some("title") | Some("ctrTitle") => "title",
            Some("body") | Some("subTitle") | Some("obj") | Some("tbl") | Some("chart") | Some("dgm")
            | Some("pic") | Some("clipArt") | Some("media") | None => "body",
            _ => "other",
        }
    }
}

/// Bir düzen ya da asıl slayttaki yer tutucu şablonu.
#[derive(Clone, Debug)]
pub struct PhTemplate {
    pub ph: Placeholder,
    pub xfrm: Option<Xfrm>,
    pub sp_pr: Option<Element>,
    pub style: Option<Element>,
    pub body_pr: Option<BodyProps>,
    pub lst_style: Option<LevelStyles>,
}

impl PhTemplate {
    pub fn from_sp(sp: &Element, theme: &Theme) -> Option<PhTemplate> {
        let ph = Placeholder::from_shape(sp)?;
        let sp_pr = sp.child_local("spPr").cloned();
        let xfrm = sp_pr.as_ref().and_then(|s| s.child_local("xfrm")).and_then(Xfrm::parse);
        let style = sp.child_local("style").cloned();
        let tx = sp.child_local("txBody");
        let body_pr = tx.and_then(|t| t.child_local("bodyPr")).map(BodyProps::parse);
        let lst_style = tx.and_then(|t| t.child_local("lstStyle")).map(|l| LevelStyles::parse(l, theme));
        Some(PhTemplate { ph, xfrm, sp_pr, style, body_pr, lst_style })
    }
}

/// Bir yer tutucuyu düzen/asıl şablonları arasında OOXML kurallarına göre eşleştirir.
pub fn match_placeholder<'a>(ph: &Placeholder, templates: &'a [PhTemplate], is_master: bool) -> Option<&'a PhTemplate> {
    if !is_master {
        // Düzende önce `idx` eşleşmesine bak (slayt `idx="1"` verip `type` vermeyebilir).
        if let Some(idx) = &ph.idx {
            if let Some(t) = templates.iter().find(|t| t.ph.idx.as_deref() == Some(idx.as_str())) {
                return Some(t);
            }
        }
        if let Some(k) = &ph.kind {
            if let Some(t) = templates.iter().find(|t| t.ph.kind.as_deref() == Some(k.as_str())) {
                return Some(t);
            }
        }
    }
    // Asıl slaytta (ya da düzende tam eşleşme yoksa) tür eşleşmesi:
    // ctrTitle → title, subTitle/obj/idx-only → body.
    if let Some(k) = &ph.kind {
        if let Some(t) = templates.iter().find(|t| t.ph.kind.as_deref() == Some(k.as_str())) {
            return Some(t);
        }
        let mapped = match k.as_str() {
            "ctrTitle" => Some("title"),
            "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "pic" | "clipArt" | "media" => Some("body"),
            _ => None,
        };
        if let Some(mk) = mapped {
            if let Some(t) = templates.iter().find(|t| t.ph.kind.as_deref() == Some(mk)) {
                return Some(t);
            }
        }
    }
    if ph.idx.is_some() {
        if let Some(t) = templates.iter().find(|t| t.ph.idx == ph.idx) {
            return Some(t);
        }
        if let Some(t) = templates.iter().find(|t| t.ph.kind.as_deref() == Some("body")) {
            return Some(t);
        }
    }
    None
}

// ------------------------------------------------------------------
// Tablo stilleri (`ppt/tableStyles.xml` + yerleşik PowerPoint GUID'leri)
// ------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct TablePartStyle {
    pub fill: Option<Fill>,
    pub text_color: Option<Color>,
    pub bold: Option<bool>,
    pub left: Option<LineStyle>,
    pub right: Option<LineStyle>,
    pub top: Option<LineStyle>,
    pub bottom: Option<LineStyle>,
    pub inside_h: Option<LineStyle>,
    pub inside_v: Option<LineStyle>,
}

#[derive(Clone, Debug, Default)]
pub struct TableStyle {
    pub whole: TablePartStyle,
    pub first_row: TablePartStyle,
    pub last_row: TablePartStyle,
    pub first_col: TablePartStyle,
    pub last_col: TablePartStyle,
    pub band1_h: TablePartStyle,
    pub band2_h: TablePartStyle,
    pub band1_v: TablePartStyle,
    pub band2_v: TablePartStyle,
}

fn parse_table_part(part: &Element, theme: &Theme) -> TablePartStyle {
    let mut ps = TablePartStyle::default();
    if let Some(tc_tx) = part.child_local("tcTxStyle") {
        ps.bold = match tc_tx.attr("b") {
            Some("on") | Some("1") => Some(true),
            Some("off") | Some("0") => Some(false),
            _ => None,
        };
        ps.text_color = theme.resolve_child_color(tc_tx, None);
    }
    if let Some(tc_st) = part.child_local("tcStyle") {
        if let Some(f) = tc_st.child_local("fill").and_then(|fe| theme.resolve_fill(fe, None)) {
            ps.fill = Some(f);
        } else if let Some(fr) = tc_st.child_local("fillRef") {
            let idx = fr.attr_i64("idx").unwrap_or(0) as u32;
            let ph = theme.resolve_child_color(fr, None);
            ps.fill = theme.resolve_style_fill(idx, ph);
        }
        if let Some(bd) = tc_st.child_local("tcBdr") {
            let parse_edge = |name: &str| -> Option<LineStyle> {
                let e = bd.child_local(name)?;
                if let Some(ln) = e.child_local("ln") {
                    Some(theme.resolve_line(ln, None))
                } else if let Some(lr) = e.child_local("lnRef") {
                    let idx = lr.attr_i64("idx").unwrap_or(0) as u32;
                    let ph = theme.resolve_child_color(lr, None);
                    theme.resolve_style_line(idx, ph)
                } else {
                    None
                }
            };
            ps.left = parse_edge("left");
            ps.right = parse_edge("right");
            ps.top = parse_edge("top");
            ps.bottom = parse_edge("bottom");
            ps.inside_h = parse_edge("insideH");
            ps.inside_v = parse_edge("insideV");
        }
    }
    ps
}

pub fn parse_table_styles(root: &Element, theme: &Theme) -> HashMap<String, TableStyle> {
    let mut out = HashMap::new();
    for ts in root.children_local("tblStyle") {
        let Some(id) = ts.attr("styleId") else { continue };
        let mut s = TableStyle::default();
        if let Some(p) = ts.child_local("wholeTbl") { s.whole = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("firstRow") { s.first_row = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("lastRow") { s.last_row = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("firstCol") { s.first_col = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("lastCol") { s.last_col = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("band1H") { s.band1_h = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("band2H") { s.band2_h = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("band1V") { s.band1_v = parse_table_part(p, theme); }
        if let Some(p) = ts.child_local("band2V") { s.band2_v = parse_table_part(p, theme); }
        out.insert(id.to_ascii_uppercase(), s);
    }
    out
}

/// PowerPoint'in `tableStyles.xml`'e açmadığı yerleşik tablo stili GUID'leri için yaklaşık stil.
pub fn builtin_table_style(id: &str, theme: &Theme) -> Option<TableStyle> {
    let id = id.to_ascii_uppercase();
    let solid = |c: Color, w: f32| LineStyle { width: w, fill: Fill::Solid(c), ..Default::default() };
    let dk1 = theme.scheme_color("tx1", None).unwrap_or(Color::BLACK);
    let lt1 = theme.scheme_color("bg1", None).unwrap_or(Color::WHITE);

    if id == "{2D5ABB26-0587-4C30-8999-92F81FD0307C}" {
        // No Style, No Grid
        return Some(TableStyle::default());
    }
    if id == "{5940675A-B579-460E-94D1-54222C63F5DA}" {
        // No Style, Table Grid
        let b = solid(dk1, 0.75);
        let mut s = TableStyle::default();
        s.whole.left = Some(b.clone());
        s.whole.right = Some(b.clone());
        s.whole.top = Some(b.clone());
        s.whole.bottom = Some(b.clone());
        s.whole.inside_h = Some(b.clone());
        s.whole.inside_v = Some(b);
        return Some(s);
    }

    // Medium Style 2 - Accent 1..6 (PowerPoint varsayılanı ve en yaygın stiller)
    let accent_slot = match id.as_str() {
        "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"
        | "{9DCAF9ED-07DC-4A11-8D7F-57B35C25682E}"
        | "{69C7853C-536D-4A76-A0AE-DD22124D55A5}"
        | "{3B4B98B0-60AC-42C2-AFA5-B58CD77FA1E5}" => Some("accent1"),
        "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}"
        | "{C083E6E3-FA7D-4D7B-A595-EF9225AFEA82}"
        | "{7E9639D4-E3E2-4D34-9284-5A2195B3D0D7}" => Some("accent2"),
        "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}"
        | "{2D5ABB26-0587-4C30-8999-92F81FD0307D}" => Some("accent3"),
        "{00A15C55-8517-42AA-B614-E9B94910E393}" => Some("accent4"),
        "{7DF18680-E054-41AD-8BC1-D1AEF772440D}" => Some("accent5"),
        "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}" => Some("accent6"),
        _ => None,
    }?;
    let acc = theme.scheme_color(accent_slot, None).unwrap_or(Color::from_hex("4472C4").unwrap());
    let band1 = acc.tint(0.20);
    let band2 = acc.tint(0.10);
    let white_line = solid(lt1, 1.0);
    let mut s = TableStyle::default();
    s.whole.fill = Some(Fill::Solid(band2));
    s.whole.left = Some(white_line.clone());
    s.whole.right = Some(white_line.clone());
    s.whole.top = Some(white_line.clone());
    s.whole.bottom = Some(white_line.clone());
    s.whole.inside_h = Some(white_line.clone());
    s.whole.inside_v = Some(white_line);
    s.first_row.fill = Some(Fill::Solid(acc));
    s.first_row.text_color = Some(lt1);
    s.first_row.bold = Some(true);
    s.band1_h.fill = Some(Fill::Solid(band1));
    s.first_col.fill = Some(Fill::Solid(acc));
    s.first_col.text_color = Some(lt1);
    s.first_col.bold = Some(true);
    Some(s)
}
