//! Slayt, metin kutusu, madde işaretleri, sekmeler, tablolar, resimler, gruplar,
//! SmartArt, OMML denklem ve temel grafiklerin Typst kaynağına dönüşümü.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Mutex;

use super::dom::{unwrap_alternate, Element, Node};
use super::shapes::{emit_connector, is_line_geom, parse_adjusts, pt, shape_graphic};
use super::styles::{
    builtin_table_style, match_placeholder, BodyProps, Bullet, Caps, HAlign, LevelStyles, LineSpacing,
    ParaSpacing, ParaStyle, PhTemplate, Placeholder, RunStyle, TableStyle, VAlign, VertText, Xfrm,
};
use super::theme::{Color, Fill, LineStyle, Theme};
use crate::typst_text::{escape_markup, string_literal};

/// Bir ilişki dosyasındaki hedefler (rId → hedef, dış bağlantı mı, ilişki türü).
pub type Rels = HashMap<String, (String, bool, String)>;

const TAB_MARK: &str = "\u{E000}TAB\u{E000}";

const FALLBACK_FONTS: &[&str] = &["Calibri", "Carlito", "Liberation Sans", "Noto Sans CJK KR", "DejaVu Sans", "Noto Sans"];

pub fn effective_font(name: &str, default_font: &str) -> String {
    if !name.is_empty() && crate::world::font_installed(name) {
        return name.to_string();
    }
    let alias = match name {
        "Calibri Light" => {
            if crate::world::font_installed("Calibri") {
                "Calibri"
            } else {
                "Carlito"
            }
        }
        "Calibri" => "Carlito",
        "Cambria" => "Caladea",
        "Arial" | "Helvetica" | "Segoe UI" | "Tahoma" => "Liberation Sans",
        "Times New Roman" | "Times" | "Georgia" => "Liberation Serif",
        "Courier New" | "Consolas" => "Liberation Mono",
        "Verdana" => "DejaVu Sans",
        // CJK varsayılan yazı tipleri kurulu değilse Latin/Türkçe glifler için Calibri/Liberation,
        // CJK glifleri için yedek listedeki Noto Sans CJK devreye girer.
        "맑은 고딕" | "Malgun Gothic" | "Gulim" | "Dotum" | "Batang"
        | "Meiryo" | "Yu Gothic" | "MS PGothic" | "MS Gothic"
        | "Microsoft YaHei" | "SimSun" | "SimHei" | "DengXian" => {
            if crate::world::font_installed("Calibri") {
                "Calibri"
            } else {
                "Liberation Sans"
            }
        }
        _ => default_font,
    };
    if crate::world::font_installed(alias) {
        alias.to_string()
    } else {
        default_font.to_string()
    }
}

pub fn font_list(name: &str, ea: Option<&str>) -> String {
    let mut fonts = Vec::new();
    let mut push = |f: &str| {
        if !f.is_empty() {
            let lit = string_literal(f);
            if !fonts.contains(&lit) {
                fonts.push(lit);
            }
        }
    };
    push(name);
    let alias = match name {
        "Calibri Light" => Some("Calibri"),
        "Calibri" => Some("Carlito"),
        "Cambria" => Some("Caladea"),
        "Arial" | "Helvetica" | "Segoe UI" | "Tahoma" => Some("Liberation Sans"),
        "Times New Roman" | "Times" | "Georgia" => Some("Liberation Serif"),
        "Courier New" | "Consolas" => Some("Liberation Mono"),
        "Verdana" => Some("DejaVu Sans"),
        "맑은 고딕" | "Malgun Gothic" => Some("Calibri"),
        _ => None,
    };
    if let Some(a) = alias {
        push(a);
    }
    if let Some(e) = ea {
        if crate::world::font_installed(e) {
            push(e);
        } else if e.contains("맑은") || e.contains("Malgun") {
            push("Noto Sans CJK KR");
        }
    }
    for f in FALLBACK_FONTS {
        push(f);
    }
    format!("({})", fonts.join(", "))
}

fn line_factor(font: &str) -> f32 {
    let f = font.to_ascii_lowercase();
    if f.contains("calibri") || f.contains("cambria") || f.contains("carlito") {
        1.22
    } else if f.contains("verdana") || f.contains("tahoma") || f.contains("segoe") {
        1.21
    } else if f.contains("noto sans cjk") {
        1.20
    } else {
        1.16
    }
}

fn map_symbol(c: char, font: Option<&str>) -> char {
    let code = c as u32;
    let base = if (0xF000..=0xF0FF).contains(&code) { code - 0xF000 } else { code };
    let font = font.unwrap_or("").to_ascii_lowercase();
    if font.contains("wingdings") {
        return match base {
            0xA8 => '☐',
            0xFE | 0xFD => '☒',
            0x6F => '□',
            0x6E => '■',
            0xA7 => '▪',
            0x9F => '•',
            0xD8 => '➢',
            0xFC => '✓',
            0xFB => '✗',
            0x76 => '❖',
            0x71 => '❑',
            0x77 => '◆',
            0xE0 | 0xE8 => '➔',
            0x6C => '●',
            _ => c,
        };
    }
    if font.contains("symbol") {
        return match base {
            0xB7 => '•',
            0x2D => '−',
            0xB0 => '°',
            0xD7 => '×',
            0xAE => '→',
            _ => c,
        };
    }
    if (0xF000..=0xF0FF).contains(&code) {
        return match base {
            0xB7 => '•',
            0xA7 => '▪',
            0xD8 => '➢',
            0x76 => '❖',
            _ => '•',
        };
    }
    c
}

fn format_autonum(n: i32, kind: &str) -> String {
    let n = n.max(1);
    let roman = |mut v: i32, upper: bool| {
        let mut s = String::new();
        for (val, sym) in [
            (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"),
            (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
        ] {
            while v >= val {
                s.push_str(sym);
                v -= val;
            }
        }
        if upper { s.to_uppercase() } else { s }
    };
    let alpha = |v: i32, upper: bool| {
        let idx = ((v - 1) % 26) as u8;
        let reps = ((v - 1) / 26 + 1) as usize;
        let ch = if upper { b'A' + idx } else { b'a' + idx } as char;
        std::iter::repeat_n(ch, reps).collect::<String>()
    };
    match kind {
        "alphaLcPeriod" => format!("{}.", alpha(n, false)),
        "alphaUcPeriod" => format!("{}.", alpha(n, true)),
        "alphaLcParenR" => format!("{})", alpha(n, false)),
        "alphaUcParenR" => format!("{})", alpha(n, true)),
        "alphaLcParenBoth" => format!("({})", alpha(n, false)),
        "alphaUcParenBoth" => format!("({})", alpha(n, true)),
        "romanLcPeriod" => format!("{}.", roman(n, false)),
        "romanUcPeriod" => format!("{}.", roman(n, true)),
        "romanLcParenR" => format!("{})", roman(n, false)),
        "romanUcParenR" => format!("{})", roman(n, true)),
        "romanLcParenBoth" => format!("({})", roman(n, false)),
        "romanUcParenBoth" => format!("({})", roman(n, true)),
        "arabicParenR" => format!("{n})"),
        "arabicParenBoth" => format!("({n})"),
        "arabicPlain" => format!("{n}"),
        _ => format!("{n}."),
    }
}

/// Göreli ZIP yolunu (`../media/image1.png`) taban parçaya (`ppt/slides/slide1.xml`) göre çözer.
pub fn resolve_zip_path(base_part: &str, target: &str) -> String {
    let target = target.trim_start_matches('/');
    if target.starts_with("ppt/") || target.starts_with("docProps/") {
        return target.to_string();
    }
    let mut segs: Vec<&str> = match base_part.rsplit_once('/') {
        Some((dir, _)) => dir.split('/').filter(|s| !s.is_empty()).collect(),
        None => Vec::new(),
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            p => segs.push(p),
        }
    }
    segs.join("/")
}

/// Yüklenmiş asıl slayt bilgisi.
pub struct SlideMaster {
    pub path: String,
    pub root: Element,
    pub rels: Rels,
    pub theme: Theme,
    pub title_style: LevelStyles,
    pub body_style: LevelStyles,
    pub other_style: LevelStyles,
    pub placeholders: Vec<PhTemplate>,
}

/// Yüklenmiş slayt düzeni bilgisi.
pub struct SlideLayout {
    pub path: String,
    pub root: Element,
    pub rels: Rels,
    pub master_path: String,
    pub theme: Theme,
    pub placeholders: Vec<PhTemplate>,
    pub show_master_sp: bool,
}

/// Tüm sunum boyunca paylaşılan kaynaklar.
pub struct PresCtx<'a> {
    pub slide_w: f32,
    pub slide_h: f32,
    pub default_text_style: LevelStyles,
    pub media: &'a HashMap<String, Vec<u8>>,
    pub xml_parts: &'a HashMap<String, Element>,
    pub rels_parts: &'a HashMap<String, Rels>,
    pub table_styles_root: Option<&'a Element>,
    pub slide_index_by_path: &'a HashMap<String, usize>,
    /// Belge kaynağında adı geçen resimler.
    pub used_media: Mutex<BTreeSet<String>>,
}

impl PresCtx<'_> {
    /// Resmin Typst kaynağındaki adı. Slaytlar aynı anda üretildiği için ad sıraya bağlı değildir.
    pub fn register_media(&self, zip_path: &str) -> Option<String> {
        if !self.media.contains_key(zip_path) {
            return None;
        }
        let ext = zip_path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp") {
            return None;
        }
        self.used_media.lock().unwrap().insert(zip_path.to_string());
        Some(format!("/{zip_path}"))
    }

    /// Kullanılan resimler: (kaynaktaki ad, içerik).
    pub fn used_files(&self) -> Vec<(String, Vec<u8>)> {
        self.used_media.lock().unwrap().iter().filter_map(|p| Some((format!("/{p}"), self.media.get(p)?.clone()))).collect()
    }
}

/// Tek slayt bağlamı.
pub struct SlideCtx<'a, 'b> {
    pub pres: &'a PresCtx<'b>,
    pub theme: &'a Theme,
    pub master: Option<&'a SlideMaster>,
    pub layout: Option<&'a SlideLayout>,
    pub part_path: &'a str,
    pub rels: &'a Rels,
    pub slide_num: usize,
    pub table_styles: HashMap<String, TableStyle>,
}

/// Grup koordinat dönüşümü (yinelemeli gruplar için).
#[derive(Clone, Copy, Debug)]
struct GroupMap {
    off_x: f32,
    off_y: f32,
    ch_x: f32,
    ch_y: f32,
    sx: f32,
    sy: f32,
}

impl GroupMap {
    fn map(&self, mut x: Xfrm) -> Xfrm {
        x.x = self.off_x + (x.x - self.ch_x) * self.sx;
        x.y = self.off_y + (x.y - self.ch_y) * self.sy;
        x.w *= self.sx;
        x.h *= self.sy;
        x
    }
}

/// Slaytın başlık yer tutucusundan (İçindekiler için) başlık metni çıkarır.
pub fn extract_slide_title(slide_root: &Element) -> Option<String> {
    let sp_tree = slide_root.child_local("cSld")?.child_local("spTree")?;
    for sp in sp_tree.children_local("sp") {
        let Some(ph) = Placeholder::from_shape(sp) else { continue };
        if matches!(ph.kind.as_deref(), Some("title") | Some("ctrTitle")) {
            let mut parts = Vec::new();
            if let Some(tb) = sp.child_local("txBody") {
                for p in tb.children_local("p") {
                    let mut line = String::new();
                    for node in &p.children {
                        if let Node::Elem(e) = node {
                            match e.local_name() {
                                "r" | "fld" => {
                                    if let Some(t) = e.child_local("t") {
                                        line.push_str(&t.text());
                                    }
                                }
                                "br" => line.push(' '),
                                _ => {}
                            }
                        }
                    }
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
            let clean: String = parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

impl<'a, 'b> SlideCtx<'a, 'b> {
    pub fn emit_slide(&mut self, slide_root: &Element, out: &mut String) {
        let w = self.pres.slide_w;
        let h = self.pres.slide_h;

        // Slayt etiketi (slayt içi bağlantılar için) ve gizli PDF yer imi (İçindekiler).
        let title = extract_slide_title(slide_root).unwrap_or_else(|| format!("Slayt {}", self.slide_num));
        let _ = writeln!(
            out,
            "#place(top + left)[#box(width: 0pt, height: 0pt, clip: true)[#heading(level: 1, outlined: true, bookmarked: true)[{}] <slide-{}>]]",
            escape_markup(&title),
            self.slide_num
        );

        // 1. Arka plan (slayt → düzen → asıl slayt)
        if let Some((bg_fill, bg_media)) = self.resolve_background(slide_root) {
            self.emit_background(&bg_fill, bg_media.as_deref(), w, h, out);
        }

        let show_master_on_slide = slide_root.attr_bool("showMasterSp").unwrap_or(true);

        // 2. Asıl slayttaki yer tutucu olmayan süsleme şekilleri
        if show_master_on_slide {
            let show_master_on_layout = self.layout.map(|l| l.show_master_sp).unwrap_or(true);
            if show_master_on_layout {
                if let Some(master) = self.master {
                    if let Some(tree) = master.root.child_local("cSld").and_then(|c| c.child_local("spTree")) {
                        let prev_path = self.part_path;
                        let prev_rels = self.rels;
                        self.part_path = &master.path;
                        self.rels = &master.rels;
                        self.emit_sp_tree(tree, None, true, out);
                        self.part_path = prev_path;
                        self.rels = prev_rels;
                    }
                }
            }
            // 3. Düzendeki yer tutucu olmayan süsleme şekilleri
            if let Some(layout) = self.layout {
                if let Some(tree) = layout.root.child_local("cSld").and_then(|c| c.child_local("spTree")) {
                    let prev_path = self.part_path;
                    let prev_rels = self.rels;
                    self.part_path = &layout.path;
                    self.rels = &layout.rels;
                    self.emit_sp_tree(tree, None, true, out);
                    self.part_path = prev_path;
                    self.rels = prev_rels;
                }
            }
        }

        // 4. Slaytın kendi şekil ağacı
        if let Some(tree) = slide_root.child_local("cSld").and_then(|c| c.child_local("spTree")) {
            self.emit_sp_tree(tree, None, false, out);
        }
    }

    fn resolve_background(&self, slide_root: &Element) -> Option<(Fill, Option<String>)> {
        let check = |root: &Element, path: &str, rels: &Rels| -> Option<(Fill, Option<String>)> {
            let bg = root.child_local("cSld")?.child_local("bg")?;
            let fill = if let Some(bp) = bg.child_local("bgPr") {
                self.theme.resolve_fill(bp, None)?
            } else if let Some(br) = bg.child_local("bgRef") {
                let idx = br.attr_i64("idx").unwrap_or(0) as u32;
                let ph = self.theme.resolve_child_color(br, None);
                self.theme.resolve_style_fill(idx, ph)?
            } else {
                return None;
            };
            let media_zip = if let Fill::Picture { r_id, .. } = &fill {
                rels.get(r_id)
                    .filter(|(_, ext, _)| !ext)
                    .map(|(target, _, _)| resolve_zip_path(path, target))
            } else {
                None
            };
            Some((fill, media_zip))
        };
        check(slide_root, self.part_path, self.rels)
            .or_else(|| self.layout.and_then(|l| check(&l.root, &l.path, &l.rels)))
            .or_else(|| self.master.and_then(|m| check(&m.root, &m.path, &m.rels)))
    }

    fn emit_background(&mut self, fill: &Fill, media_zip: Option<&str>, w: f32, h: f32, out: &mut String) {
        match fill {
            Fill::None => {}
            Fill::Solid(c) if *c == Color::WHITE => {}
            Fill::Picture { src_rect, .. } => {
                if let Some(zp) = media_zip {
                    if let Some(name) = self.pres.register_media(zp) {
                        let img = emit_cropped_image(&name, w, h, *src_rect);
                        let _ = writeln!(out, "#place(top + left)[{img}]");
                    }
                }
            }
            _ => {
                if let Some(f) = fill.to_typst() {
                    let _ = writeln!(out, "#place(top + left, rect(width: {}, height: {}, fill: {f}))", pt(w), pt(h));
                }
            }
        }
    }

    fn emit_sp_tree(&mut self, tree: &Element, gmap: Option<GroupMap>, skip_placeholders: bool, out: &mut String) {
        for child in tree.elems() {
            match child.local_name() {
                "sp" => {
                    if skip_placeholders && Placeholder::from_shape(child).is_some() {
                        continue;
                    }
                    self.emit_sp(child, gmap, out);
                }
                "cxnSp" => self.emit_cxn(child, gmap, out),
                "pic" => {
                    if skip_placeholders && Placeholder::from_shape(child).is_some() {
                        continue;
                    }
                    self.emit_pic(child, gmap, out);
                }
                "graphicFrame" => {
                    if skip_placeholders && Placeholder::from_shape(child).is_some() {
                        continue;
                    }
                    self.emit_graphic_frame(child, gmap, out);
                }
                "grpSp" => self.emit_group(child, gmap, skip_placeholders, out),
                "AlternateContent" => {
                    if let Some(inner) = unwrap_alternate(child) {
                        self.emit_sp_tree(inner, gmap, skip_placeholders, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn emit_group(&mut self, grp: &Element, parent_map: Option<GroupMap>, skip_ph: bool, out: &mut String) {
        let Some(xfrm_el) = grp.child_local("grpSpPr").and_then(|g| g.child_local("xfrm")) else {
            self.emit_sp_tree(grp, parent_map, skip_ph, out);
            return;
        };
        let Some(mut outer) = Xfrm::parse(xfrm_el) else {
            self.emit_sp_tree(grp, parent_map, skip_ph, out);
            return;
        };
        if let Some(pm) = parent_map {
            outer = pm.map(outer);
        }
        let ch_off = xfrm_el.child_local("chOff");
        let ch_ext = xfrm_el.child_local("chExt");
        let ch_x = ch_off.and_then(|e| e.emu("x")).unwrap_or(0.0);
        let ch_y = ch_off.and_then(|e| e.emu("y")).unwrap_or(0.0);
        let ch_w = ch_ext.and_then(|e| e.emu("cx")).unwrap_or(outer.w).max(1e-3);
        let ch_h = ch_ext.and_then(|e| e.emu("cy")).unwrap_or(outer.h).max(1e-3);
        let map = GroupMap {
            off_x: outer.x,
            off_y: outer.y,
            ch_x,
            ch_y,
            sx: outer.w / ch_w,
            sy: outer.h / ch_h,
        };
        self.emit_sp_tree(grp, Some(map), skip_ph, out);
    }

    fn resolve_shape_style(
        &self,
        sp: &Element,
        layout_ph: Option<&PhTemplate>,
        master_ph: Option<&PhTemplate>,
    ) -> (Fill, LineStyle, Option<String>, Option<Color>) {
        // 1. `<p:style>` (şekil stil referansları: fillRef, lnRef, fontRef)
        let style_el = sp
            .child_local("style")
            .or_else(|| layout_ph.and_then(|t| t.style.as_ref()))
            .or_else(|| master_ph.and_then(|t| t.style.as_ref()));

        let mut fill = Fill::None;
        let mut line = LineStyle::default();
        let mut style_font: Option<String> = None;
        let mut style_font_color: Option<Color> = None;

        if let Some(st) = style_el {
            if let Some(fr) = st.child_local("fillRef") {
                let idx = fr.attr_i64("idx").unwrap_or(0) as u32;
                let ph = self.theme.resolve_child_color(fr, None);
                if let Some(f) = self.theme.resolve_style_fill(idx, ph) {
                    fill = f;
                }
            }
            if let Some(lr) = st.child_local("lnRef") {
                let idx = lr.attr_i64("idx").unwrap_or(0) as u32;
                let ph = self.theme.resolve_child_color(lr, None);
                if let Some(l) = self.theme.resolve_style_line(idx, ph) {
                    line = l;
                }
            }
            if let Some(fnr) = st.child_local("fontRef") {
                style_font = match fnr.attr("idx") {
                    Some("major") => Some(self.theme.major_latin.clone()),
                    Some("minor") => Some(self.theme.minor_latin.clone()),
                    _ => None,
                };
                style_font_color = self.theme.resolve_child_color(fnr, None);
            }
        }

        // 2. Asıl → düzen → slayt `spPr` üzerine yazma
        let layers: [Option<&Element>; 3] = [
            master_ph.and_then(|t| t.sp_pr.as_ref()),
            layout_ph.and_then(|t| t.sp_pr.as_ref()),
            sp.child_local("spPr"),
        ];
        for sp_pr in layers.into_iter().flatten() {
            if let Some(f) = self.theme.resolve_fill(sp_pr, None) {
                fill = f;
            }
            if let Some(ln) = sp_pr.child_local("ln") {
                let mut merged = line.clone();
                if let Some(w) = ln.emu("w") {
                    merged.width = w;
                }
                if let Some(cap) = ln.attr("cap") {
                    merged.cap = cap.to_string();
                }
                if let Some(f) = self.theme.resolve_fill(ln, None) {
                    merged.fill = f;
                }
                if let Some(d) = ln.child_local("prstDash").and_then(|e| e.attr("val")) {
                    merged.dash = d.to_string();
                }
                let parsed = self.theme.resolve_line(ln, None);
                if parsed.head.is_some() {
                    merged.head = parsed.head;
                }
                if parsed.tail.is_some() {
                    merged.tail = parsed.tail;
                }
                line = merged;
            }
        }
        (fill, line, style_font, style_font_color)
    }

    fn emit_cxn(&mut self, cxn: &Element, gmap: Option<GroupMap>, out: &mut String) {
        let Some(sp_pr) = cxn.child_local("spPr") else { return };
        let Some(mut xfrm) = sp_pr.child_local("xfrm").and_then(Xfrm::parse) else { return };
        if let Some(gm) = gmap {
            xfrm = gm.map(xfrm);
        }
        let (_, line, _, _) = self.resolve_shape_style(cxn, None, None);
        let prst_el = sp_pr.child_local("prstGeom");
        let prst = prst_el.and_then(|p| p.attr("prst")).unwrap_or("line");
        let adjusts = prst_el.map(parse_adjusts).unwrap_or_default();
        emit_connector(xfrm, prst, &adjusts, &line, out);
    }

    fn emit_sp(&mut self, sp: &Element, gmap: Option<GroupMap>, out: &mut String) {
        let ph = Placeholder::from_shape(sp);
        let layout_ph = ph.as_ref().and_then(|p| self.layout.and_then(|l| match_placeholder(p, &l.placeholders, false)));
        let master_ph = ph.as_ref().and_then(|p| self.master.and_then(|m| match_placeholder(p, &m.placeholders, true)));

        let sp_pr = sp.child_local("spPr");
        let Some(mut xfrm) = sp_pr
            .and_then(|s| s.child_local("xfrm"))
            .and_then(Xfrm::parse)
            .or_else(|| layout_ph.and_then(|t| t.xfrm))
            .or_else(|| master_ph.and_then(|t| t.xfrm))
        else {
            return;
        };
        if let Some(gm) = gmap {
            xfrm = gm.map(xfrm);
        }

        let (fill, line, style_font, style_font_color) = self.resolve_shape_style(sp, layout_ph, master_ph);

        let prst_el = sp_pr
            .and_then(|s| s.child_local("prstGeom"))
            .or_else(|| layout_ph.and_then(|t| t.sp_pr.as_ref()).and_then(|s| s.child_local("prstGeom")))
            .or_else(|| master_ph.and_then(|t| t.sp_pr.as_ref()).and_then(|s| s.child_local("prstGeom")));
        let prst = prst_el.and_then(|p| p.attr("prst"));
        let adjusts = prst_el.map(parse_adjusts).unwrap_or_default();
        let cust_geom = sp_pr.and_then(|s| s.child_local("custGeom"));

        if is_line_geom(prst) && sp.child_local("txBody").is_none() {
            emit_connector(xfrm, prst.unwrap_or("line"), &adjusts, &line, out);
            return;
        }

        // Şekil arka planı / çerçevesi (varsa)
        let mut layers = String::new();
        if let Fill::Picture { r_id, src_rect, .. } = &fill {
            if let Some((target, false, _)) = self.rels.get(r_id) {
                let zp = resolve_zip_path(self.part_path, target);
                if let Some(name) = self.pres.register_media(&zp) {
                    let img = emit_cropped_image(&name, xfrm.w, xfrm.h, *src_rect);
                    let _ = write!(layers, "#place(top + left)[{img}]");
                }
            }
        }
        if let Some(gfx) = shape_graphic(xfrm.w, xfrm.h, prst, &adjusts, cust_geom, &fill, &line, xfrm.flip_h, xfrm.flip_v) {
            let _ = write!(layers, "#place(top + left, {gfx})");
        }

        // Metin gövdesi (varsa)
        if let Some(tx) = sp.child_local("txBody") {
            let mut body_pr = BodyProps::default();
            if let Some(bp) = master_ph.and_then(|t| t.body_pr.as_ref()) {
                body_pr.merge(bp);
            }
            if let Some(bp) = layout_ph.and_then(|t| t.body_pr.as_ref()) {
                body_pr.merge(bp);
            }
            if let Some(bp) = tx.child_local("bodyPr") {
                body_pr.merge(&BodyProps::parse(bp));
            }
            // Dolu şekillerde (metin kutusu değilse) PowerPoint metni varsayılan olarak dikey/yatay ortalar.
            let is_txbox = sp
                .child_local("nvSpPr")
                .and_then(|n| n.child_local("cNvSpPr"))
                .and_then(|c| c.attr_bool("txBox"))
                .unwrap_or(false);
            let default_shape_center = !is_txbox && ph.is_none() && (fill.is_visible() || line.is_visible());
            if default_shape_center && body_pr.anchor.is_none() {
                body_pr.anchor = Some(VAlign::Middle);
            }

            let shape_lst = tx.child_local("lstStyle").map(|l| LevelStyles::parse(l, self.theme));
            let text_box = self.emit_tx_body(
                tx,
                xfrm.w,
                xfrm.h,
                &body_pr,
                ph.as_ref(),
                layout_ph,
                master_ph,
                shape_lst.as_ref(),
                style_font.as_deref(),
                style_font_color,
                default_shape_center,
                false,
            );
            if !text_box.is_empty() {
                let _ = write!(layers, "#place(top + left)[{text_box}]");
            }
        }

        if layers.is_empty() {
            return;
        }
        place_box(xfrm, &layers, out);
    }

    fn emit_pic(&mut self, pic: &Element, gmap: Option<GroupMap>, out: &mut String) {
        let ph = Placeholder::from_shape(pic);
        let layout_ph = ph.as_ref().and_then(|p| self.layout.and_then(|l| match_placeholder(p, &l.placeholders, false)));
        let master_ph = ph.as_ref().and_then(|p| self.master.and_then(|m| match_placeholder(p, &m.placeholders, true)));

        let sp_pr = pic.child_local("spPr");
        let Some(mut xfrm) = sp_pr
            .and_then(|s| s.child_local("xfrm"))
            .and_then(Xfrm::parse)
            .or_else(|| layout_ph.and_then(|t| t.xfrm))
            .or_else(|| master_ph.and_then(|t| t.xfrm))
        else {
            return;
        };
        if let Some(gm) = gmap {
            xfrm = gm.map(xfrm);
        }
        let Some(bf) = pic.child_local("blipFill") else { return };
        let Some(blip) = bf.child_local("blip") else { return };

        // Önce gömülü SVG varsa onu, yoksa normal resmi al.
        let svg_rid = blip.find_local("svgBlip").and_then(|s| s.attr_local("embed"));
        let main_rid = blip.attr_local("embed").or_else(|| blip.attr_local("link"));

        let resolve_rid = |rid: &str| -> Option<String> {
            let (target, external, _) = self.rels.get(rid)?;
            if *external {
                return None;
            }
            Some(resolve_zip_path(self.part_path, target))
        };

        let media_name = svg_rid
            .and_then(resolve_rid)
            .and_then(|zp| self.pres.register_media(&zp))
            .or_else(|| main_rid.and_then(resolve_rid).and_then(|zp| self.pres.register_media(&zp)));
        let Some(media_name) = media_name else { return };

        let src_rect = bf
            .child_local("srcRect")
            .map(|sr| {
                let p = |k| sr.attr_f32(k).unwrap_or(0.0) / 100000.0;
                [p("l"), p("t"), p("r"), p("b")]
            })
            .unwrap_or([0.0; 4]);

        let mut img = emit_cropped_image(&media_name, xfrm.w, xfrm.h, src_rect);
        if xfrm.flip_h || xfrm.flip_v {
            let sx = if xfrm.flip_h { "-100%" } else { "100%" };
            let sy = if xfrm.flip_v { "-100%" } else { "100%" };
            img = format!("#scale(x: {sx}, y: {sy}, reflow: false)[{img}]");
        }

        // Yuvarlak/oval kırpma desteği
        let prst = sp_pr.and_then(|s| s.child_local("prstGeom")).and_then(|p| p.attr("prst"));
        if prst == Some("ellipse") {
            img = format!("#box(width: {}, height: {}, radius: 50%, clip: true)[{img}]", pt(xfrm.w), pt(xfrm.h));
        } else if prst == Some("roundRect") {
            let r = xfrm.w.min(xfrm.h) * 0.167;
            img = format!("#box(width: {}, height: {}, radius: {}, clip: true)[{img}]", pt(xfrm.w), pt(xfrm.h), pt(r));
        }

        let mut layers = format!("#place(top + left)[{img}]");
        if let Some(ln) = sp_pr.and_then(|s| s.child_local("ln")) {
            let ls = self.theme.resolve_line(ln, None);
            if let Some(gfx) = shape_graphic(xfrm.w, xfrm.h, prst, &HashMap::new(), None, &Fill::None, &ls, false, false) {
                let _ = write!(layers, "#place(top + left, {gfx})");
            }
        }
        place_box(xfrm, &layers, out);
    }

    fn emit_graphic_frame(&mut self, gf: &Element, gmap: Option<GroupMap>, out: &mut String) {
        let Some(mut xfrm) = gf.child_local("xfrm").and_then(Xfrm::parse) else { return };
        if let Some(gm) = gmap {
            xfrm = gm.map(xfrm);
        }
        let Some(gd) = gf.child_local("graphic").and_then(|g| g.child_local("graphicData")) else { return };

        if let Some(tbl) = gd.child_local("tbl") {
            self.emit_table(tbl, xfrm, out);
            return;
        }
        if let Some(chart_ref) = gd.child_local("chart") {
            if let Some(rid) = chart_ref.attr("r:id").or_else(|| chart_ref.attr_local("id")) {
                if let Some((target, false, _)) = self.rels.get(rid) {
                    let zp = resolve_zip_path(self.part_path, target);
                    if let Some(chart_root) = self.pres.xml_parts.get(&zp).cloned() {
                        self.emit_chart(&chart_root, xfrm, out);
                    }
                }
            }
            return;
        }
        // SmartArt diyagramı: PowerPoint'in önceden dizdiği `ppt/diagrams/drawing*.xml` yedeği.
        if gd.child_local("relIds").is_some() {
            let drawing_path = self.rels.values().find_map(|(target, ext, ty)| {
                if !ext && (ty.contains("diagramDrawing") || target.contains("diagrams/drawing")) {
                    Some(resolve_zip_path(self.part_path, target))
                } else {
                    None
                }
            });
            if let Some(dp) = drawing_path {
                if let (Some(draw_root), Some(draw_rels)) =
                    (self.pres.xml_parts.get(&dp).cloned(), self.pres.rels_parts.get(&dp).cloned())
                {
                    if let Some(tree) = draw_root.child_local("spTree") {
                        let prev_path = self.part_path;
                        let prev_rels = self.rels;
                        let map = GroupMap { off_x: xfrm.x, off_y: xfrm.y, ch_x: 0.0, ch_y: 0.0, sx: 1.0, sy: 1.0 };
                        // SmartArt çizimlerinin ilişkileri kendi `.rels` dosyasındadır.
                        let owned_path = dp.clone();
                        let mut sub = SlideCtx {
                            pres: self.pres,
                            theme: self.theme,
                            master: self.master,
                            layout: self.layout,
                            part_path: &owned_path,
                            rels: &draw_rels,
                            slide_num: self.slide_num,
                            table_styles: self.table_styles.clone(),
                        };
                        sub.emit_sp_tree(tree, Some(map), false, out);
                        let _ = (prev_path, prev_rels);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Metin gövdesi, paragraflar, madde işaretleri ve sekmeler
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn emit_tx_body(
        &mut self,
        tx: &Element,
        box_w: f32,
        box_h: f32,
        body_pr: &BodyProps,
        ph: Option<&Placeholder>,
        layout_ph: Option<&PhTemplate>,
        master_ph: Option<&PhTemplate>,
        shape_lst: Option<&LevelStyles>,
        style_font: Option<&str>,
        style_font_color: Option<Color>,
        default_center: bool,
        in_table: bool,
    ) -> String {
        let [l_ins, t_ins, r_ins, b_ins] = body_pr.insets();
        let font_scale = body_pr.font_scale.unwrap_or(1.0).clamp(0.1, 2.0);
        let ln_reduction = body_pr.ln_spc_reduction.unwrap_or(0.0).clamp(0.0, 0.8);

        let paras: Vec<&Element> = tx.children_local("p").collect();
        if paras.is_empty() {
            return String::new();
        }
        // Sadece boş tek paragraf varsa metin bloğu üretme.
        let has_any_content = paras.iter().any(|p| p.elems().any(|e| matches!(e.local_name(), "r" | "fld" | "br" | "AlternateContent" | "oMath" | "oMathPara")));
        if !has_any_content {
            return String::new();
        }

        let mut auto_counters: [i32; 9] = [0; 9];
        let mut auto_active: [Option<String>; 9] = Default::default();
        let mut content = String::new();

        for (pi, p) in paras.iter().enumerate() {
            let ppr = p.child_local("pPr");
            let lvl = ppr.and_then(|e| e.attr_i64("lvl")).unwrap_or(0).clamp(0, 8) as usize;

            let mut ps = self.resolve_para_style(
                lvl,
                ph,
                layout_ph,
                master_ph,
                shape_lst,
                style_font,
                style_font_color,
                default_center,
                in_table,
                ppr,
            );

            // Satır içi parçaları topla
            let mut has_text = false;
            let mut has_non_ws = false;
            let mut first_run_style: Option<RunStyle> = None;
            let mut max_size: f32 = 0.0;
            let mut buf = InlineBuf::new();

            self.emit_para_runs(p, &ps.def_rpr, font_scale, &mut buf, &mut has_text, &mut has_non_ws, &mut first_run_style, &mut max_size);
            buf.flush(self.pres);

            // Paragraf boşsa (son işaretinin boyutuyla tek boş satır)
            let end_rpr = p.child_local("endParaRPr").map(|e| RunStyle::parse(e, self.theme, None));
            let base_rpr = {
                let mut r = ps.def_rpr.clone();
                if let Some(er) = &end_rpr {
                    r.merge(er);
                }
                if let Some(fr) = &first_run_style {
                    r.merge(fr);
                }
                r
            };
            let base_size = (if max_size > 0.0 {
                max_size
            } else {
                base_rpr.size.unwrap_or(18.0) * font_scale
            })
            .max(1.0);
            let base_font = effective_font(
                base_rpr.font.as_deref().unwrap_or(&self.theme.minor_latin),
                &effective_font(&self.theme.minor_latin, "Liberation Sans"),
            );

            // Satır aralığı (Word/PowerPoint satır kutusu farkı hesabı)
            let factor = line_factor(&base_font);
            let line_box = crate::world::line_box(&base_font).unwrap_or(1.0) * base_size;
            let leading = match ps.ln_spc {
                Some(LineSpacing::Pct(pct)) => {
                    let eff = (pct - ln_reduction).max(0.5);
                    (eff * factor * base_size - line_box).max(0.0)
                }
                Some(LineSpacing::Pts(pts)) => (pts - line_box).max(0.0),
                None => ((1.0 - ln_reduction).max(0.5) * factor * base_size - line_box).max(0.0),
            };

            // Paragraf öncesi ve sonrası boşluk (ilk paragrafta spcBef uygulanmaz!)
            let spc_pts = |sp: Option<ParaSpacing>| match sp {
                Some(ParaSpacing::Pts(v)) => v.max(0.0),
                Some(ParaSpacing::Pct(f)) => (f * factor * base_size).max(0.0),
                None => 0.0,
            };
            let bef = if pi == 0 { 0.0 } else { spc_pts(ps.spc_bef) };
            let aft = if pi + 1 == paras.len() { 0.0 } else { spc_pts(ps.spc_aft) };

            // Madde işareti / otomatik numara (yalnızca boş olmayan paragraflarda görünür)
            let bullet_markup = if !has_text {
                auto_active[lvl] = None;
                String::new()
            } else {
                match &ps.bullet {
                    Some(Bullet::Char(ch)) if !ch.is_empty() => {
                        auto_active[lvl] = None;
                        let mapped: String = ch.chars().map(|c| map_symbol(c, ps.bu_font.as_deref())).collect();
                        let mut br = base_rpr.clone();
                        let bsize = if let Some(pts) = ps.bu_sz_pts {
                            pts * font_scale
                        } else if let Some(pct) = ps.bu_sz_pct {
                            base_size * pct
                        } else {
                            base_size
                        };
                        br.size = Some(bsize);
                        if let Some(bc) = ps.bu_clr {
                            br.fill = Some(Fill::Solid(bc));
                        }
                        // Wingdings/Symbol eşlendiyse standart yazı tipini kullan ki tofu çıkmasın.
                        let is_sym = ps.bu_font.as_deref().is_some_and(|f| {
                            let fl = f.to_ascii_lowercase();
                            fl.contains("wingdings") || fl.contains("symbol")
                        });
                        if !is_sym {
                            if let Some(bf) = &ps.bu_font {
                                br.font = Some(bf.clone());
                            }
                        }
                        br.bold = Some(false);
                        br.italic = Some(false);
                        br.underline = Some(false);
                        br.strike = Some(false);
                        format_run(&br, &escape_markup(&mapped), &self.theme.minor_latin)
                    }
                    Some(Bullet::AutoNum { kind, start_at }) => {
                        if auto_active[lvl].as_deref() != Some(kind.as_str()) {
                            auto_active[lvl] = Some(kind.clone());
                            auto_counters[lvl] = *start_at;
                        } else {
                            auto_counters[lvl] += 1;
                        }
                        for d in (lvl + 1)..9 {
                            auto_active[d] = None;
                            auto_counters[d] = 0;
                        }
                        let label = format_autonum(auto_counters[lvl], kind);
                        let mut br = base_rpr.clone();
                        let bsize = if let Some(pts) = ps.bu_sz_pts {
                            pts * font_scale
                        } else if let Some(pct) = ps.bu_sz_pct {
                            base_size * pct
                        } else {
                            base_size
                        };
                        br.size = Some(bsize);
                        if let Some(bc) = ps.bu_clr {
                            br.fill = Some(Fill::Solid(bc));
                        }
                        br.underline = Some(false);
                        br.strike = Some(false);
                        format_run(&br, &escape_markup(&label), &self.theme.minor_latin)
                    }
                    _ => {
                        auto_active[lvl] = None;
                        String::new()
                    }
                }
            };

            let align = match ps.align.unwrap_or(HAlign::Left) {
                HAlign::Left => "left",
                HAlign::Center => "center",
                HAlign::Right => "right",
                HAlign::Justify => "left",
            };
            let justify = matches!(ps.align, Some(HAlign::Justify));

            let mar_l = ps.mar_l.unwrap_or(0.0).max(0.0);
            let mar_r = ps.mar_r.unwrap_or(0.0).max(0.0);
            let indent = ps.indent.unwrap_or(0.0);
            let def_tab = ps.def_tab_sz.unwrap_or(72.0).max(8.0);
            let wrap = body_pr.wrap.unwrap_or(true);
            let para_w = if !in_table && !wrap { "auto" } else { "100%" };
            let avail_w = (box_w - l_ins - r_ins - mar_l - mar_r).max(40.0);

            let seg = if !has_text || !has_non_ws {
                // Boş paragraf / yalnızca boşluk: görünmez yükseklik tutucu
                format!("{}#text(font: {}, size: {})[#hide[x]]", buf.out, font_list(&base_font, None), pt(base_size))
            } else if buf.out.contains(TAB_MARK) {
                let x0 = if !bullet_markup.is_empty() && indent < 0.0 {
                    mar_l
                } else {
                    (mar_l + indent).max(0.0)
                };
                emit_tabbed(&ps.tabs, def_tab, avail_w, &buf.out, x0, align)
            } else {
                buf.out
            };

            // Ardışık paragraflar arasında da satır aralığı (`leading`) korunur.
            let top_ins = if pi == 0 { 0.0 } else { bef + leading };
            let _ = write!(
                content,
                "#block(width: {para_w}, inset: (top: {}, bottom: {}, right: {}))[#set par(leading: {}, justify: {justify}); #set align({align}); ",
                pt(top_ins),
                pt(aft),
                pt(mar_r),
                pt(leading),
            );
            if !bullet_markup.is_empty() {
                if indent < 0.0 && matches!(ps.align.unwrap_or(HAlign::Left), HAlign::Left | HAlign::Justify) {
                    let bullet_x = (mar_l + indent).max(0.0);
                    let hang = (mar_l - bullet_x).max(6.0);
                    let _ = write!(
                        content,
                        "#pad(left: {})[#grid(columns: ({}, 1fr), column-gutter: 0pt, align: (left, {align}), [{bullet_markup}], [{seg}])]",
                        pt(bullet_x),
                        pt(hang),
                    );
                } else {
                    let left = (mar_l + indent).max(0.0);
                    let _ = write!(content, "#pad(left: {})[{bullet_markup}#h(4pt){seg}]", pt(left));
                }
            } else if indent > 0.5 {
                let _ = write!(
                    content,
                    "#pad(left: {})[#par(first-line-indent: (amount: {}, all: true))[{seg}]]",
                    pt(mar_l),
                    pt(indent)
                );
            } else if indent < -0.5 {
                let left = (mar_l + indent).max(0.0);
                let hang = (mar_l - left).max(0.0);
                let _ = write!(
                    content,
                    "#pad(left: {})[#par(hanging-indent: {})[{seg}]]",
                    pt(left),
                    pt(hang)
                );
            } else if mar_l > 0.1 {
                let _ = write!(content, "#pad(left: {})[{seg}]", pt(mar_l));
            } else {
                content.push_str(&seg);
            }
            content.push_str("]\n");
            let _ = &mut ps;
        }

        if in_table {
            return content;
        }

        let wrap = body_pr.wrap.unwrap_or(true);
        let valign = match body_pr.anchor.unwrap_or(VAlign::Top) {
            VAlign::Top => "top",
            VAlign::Middle => "horizon",
            VAlign::Bottom => "bottom",
        };
        let width_expr = if wrap && box_w > 1.0 { pt(box_w) } else { "9999pt".into() };
        let height_expr = if matches!(body_pr.anchor, Some(VAlign::Middle) | Some(VAlign::Bottom)) && box_h > 1.0 {
            format!(", height: {}", pt(box_h))
        } else {
            String::new()
        };
        let mut inner = if matches!(body_pr.anchor, Some(VAlign::Middle) | Some(VAlign::Bottom)) {
            format!("#align({valign})[{content}]")
        } else {
            content
        };
        if let Some(v) = body_pr.vert {
            match v {
                VertText::Vert => inner = format!("#rotate(90deg, reflow: true)[{inner}]"),
                VertText::Vert270 => inner = format!("#rotate(-90deg, reflow: true)[{inner}]"),
                VertText::Horz => {}
            }
        }
        format!(
            "#block(width: {width_expr}{height_expr}, inset: (left: {}, top: {}, right: {}, bottom: {}))[{inner}]",
            pt(l_ins), pt(t_ins), pt(r_ins), pt(b_ins)
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_para_style(
        &self,
        lvl: usize,
        ph: Option<&Placeholder>,
        layout_ph: Option<&PhTemplate>,
        master_ph: Option<&PhTemplate>,
        shape_lst: Option<&LevelStyles>,
        style_font: Option<&str>,
        style_font_color: Option<Color>,
        default_center: bool,
        in_table: bool,
        ppr: Option<&Element>,
    ) -> ParaStyle {
        // 1. PowerPoint temel varsayılanları
        let mut ps = ParaStyle::default();
        ps.def_rpr.size = Some(18.0);
        ps.def_rpr.font = Some(self.theme.minor_latin.clone());
        ps.def_rpr.fill = Some(Fill::Solid(self.theme.scheme_color("tx1", None).unwrap_or(Color::BLACK)));
        ps.def_tab_sz = Some(72.0);
        if default_center {
            ps.align = Some(HAlign::Center);
        }

        // 2. Sunum varsayılan metin stili (`presentation.xml/defaultTextStyle`)
        if !in_table {
            self.pres.default_text_style.apply(lvl, &mut ps);
        }

        // 3. Asıl slayt `txStyles` (`titleStyle` / `bodyStyle` / `otherStyle`)
        if !in_table {
            if let Some(m) = self.master {
                match ph.map(Placeholder::master_category) {
                    Some("title") => m.title_style.apply(lvl, &mut ps),
                    Some("body") => m.body_style.apply(lvl, &mut ps),
                    _ => m.other_style.apply(lvl, &mut ps),
                }
            }
        }

        // 4. Asıl slayt yer tutucu `lstStyle`
        if let Some(ls) = master_ph.and_then(|t| t.lst_style.as_ref()) {
            ls.apply(lvl, &mut ps);
        }
        // 5. Düzen yer tutucu `lstStyle`
        if let Some(ls) = layout_ph.and_then(|t| t.lst_style.as_ref()) {
            ls.apply(lvl, &mut ps);
        }
        // 6. Şekil `<p:style><a:fontRef>`
        if let Some(f) = style_font {
            ps.def_rpr.font = Some(f.to_string());
        }
        if let Some(c) = style_font_color {
            ps.def_rpr.fill = Some(Fill::Solid(c));
        }
        // 7. Slayt şekli `txBody/a:lstStyle`
        if let Some(ls) = shape_lst {
            ls.apply(lvl, &mut ps);
        }
        // 8. Paragrafın doğrudan `<a:pPr>` özellikleri
        if let Some(el) = ppr {
            ps.merge(&ParaStyle::parse(el, self.theme, None));
        }
        ps
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_para_runs(
        &mut self,
        p: &Element,
        base_rpr: &RunStyle,
        font_scale: f32,
        buf: &mut InlineBuf,
        has_text: &mut bool,
        has_non_ws: &mut bool,
        first_run: &mut Option<RunStyle>,
        max_size: &mut f32,
    ) {
        for node in &p.children {
            let Node::Elem(e) = node else { continue };
            match e.local_name() {
                "r" => {
                    let mut r = base_rpr.clone();
                    if let Some(rpr) = e.child_local("rPr") {
                        r.merge(&RunStyle::parse(rpr, self.theme, None));
                    }
                    let sz = r.size.unwrap_or(18.0) * font_scale;
                    r.size = Some(sz);
                    if first_run.is_none() {
                        *first_run = Some(r.clone());
                    }
                    *max_size = max_size.max(sz);
                    let txt = e.child_local("t").map(Element::text).unwrap_or_default();
                    if !txt.is_empty() {
                        *has_text = true;
                        if txt.chars().any(|c| !c.is_whitespace()) {
                            *has_non_ws = true;
                        }
                        self.push_run_text(buf, &r, &txt);
                    }
                }
                "fld" => {
                    let mut r = base_rpr.clone();
                    if let Some(rpr) = e.child_local("rPr") {
                        r.merge(&RunStyle::parse(rpr, self.theme, None));
                    }
                    let sz = r.size.unwrap_or(18.0) * font_scale;
                    r.size = Some(sz);
                    if first_run.is_none() {
                        *first_run = Some(r.clone());
                    }
                    *max_size = max_size.max(sz);
                    let txt = if e.attr("type") == Some("slidenum") {
                        self.slide_num.to_string()
                    } else {
                        e.child_local("t").map(Element::text).unwrap_or_default()
                    };
                    if !txt.is_empty() {
                        *has_text = true;
                        *has_non_ws = true;
                        self.push_run_text(buf, &r, &txt);
                    }
                }
                "br" => {
                    *has_text = true;
                    let mut br_r = base_rpr.clone();
                    if let Some(rpr) = e.child_local("rPr") {
                        br_r.merge(&RunStyle::parse(rpr, self.theme, None));
                    }
                    let sz = br_r.size.unwrap_or(18.0) * font_scale;
                    *max_size = max_size.max(sz);
                    // PowerPoint'te ardışık veya sondaki `<a:br/>` tam bir satır yüksekliği kaplar (0pt genişlikli tutucu).
                    buf.raw(&format!("#linebreak()#box(width: 0pt)[#text(size: {})[#hide[x]]]", pt(sz)), &self.theme.minor_latin);
                }
                "AlternateContent" => {
                    if let Some(inner) = unwrap_alternate(e) {
                        if let Some(math) = inner.find_local("oMath").or_else(|| inner.find_local("oMathPara")) {
                            let eq = omml_to_typst(math);
                            if !eq.is_empty() {
                                *has_text = true;
                                *has_non_ws = true;
                                let sz = base_rpr.size.unwrap_or(18.0) * font_scale;
                                *max_size = max_size.max(sz);
                                buf.raw(&format!("#text(size: {})[${eq}$]", pt(sz)), &self.theme.minor_latin);
                            }
                        } else {
                            self.emit_para_runs(inner, base_rpr, font_scale, buf, has_text, has_non_ws, first_run, max_size);
                        }
                    }
                }
                "oMath" | "oMathPara" => {
                    let eq = omml_to_typst(e);
                    if !eq.is_empty() {
                        *has_text = true;
                        *has_non_ws = true;
                        let sz = base_rpr.size.unwrap_or(18.0) * font_scale;
                        *max_size = max_size.max(sz);
                        buf.raw(&format!("#text(size: {})[${eq}$]", pt(sz)), &self.theme.minor_latin);
                    }
                }
                _ => {}
            }
        }
    }

    fn push_run_text(&self, buf: &mut InlineBuf, r: &RunStyle, txt: &str) {
        let link_target = r.link_rid.as_deref().and_then(|rid| self.rels.get(rid)).and_then(|(target, ext, _)| {
            if *ext {
                Some(LinkTarget::Url(target.clone()))
            } else {
                let zp = resolve_zip_path(self.part_path, target);
                self.pres.slide_index_by_path.get(&zp).map(|&idx| LinkTarget::Slide(idx))
            }
        });
        if txt.contains('\t') {
            let mut first = true;
            for part in txt.split('\t') {
                if !first {
                    buf.raw(TAB_MARK, &self.theme.minor_latin);
                }
                first = false;
                if !part.is_empty() {
                    buf.text(r, part, link_target.clone(), &self.theme.minor_latin);
                }
            }
        } else {
            buf.text(r, txt, link_target, &self.theme.minor_latin);
        }
    }

    // ------------------------------------------------------------------
    // Tablolar (`a:tbl`)
    // ------------------------------------------------------------------

    fn emit_table(&mut self, tbl: &Element, xfrm: Xfrm, out: &mut String) {
        let tbl_pr = tbl.child_local("tblPr");
        let first_row = tbl_pr.and_then(|p| p.attr_bool("firstRow")).unwrap_or(false);
        let last_row = tbl_pr.and_then(|p| p.attr_bool("lastRow")).unwrap_or(false);
        let first_col = tbl_pr.and_then(|p| p.attr_bool("firstCol")).unwrap_or(false);
        let last_col = tbl_pr.and_then(|p| p.attr_bool("lastCol")).unwrap_or(false);
        let band_row = tbl_pr.and_then(|p| p.attr_bool("bandRow")).unwrap_or(false);
        let band_col = tbl_pr.and_then(|p| p.attr_bool("bandCol")).unwrap_or(false);

        let style_id = tbl_pr
            .and_then(|p| p.child_local("tableStyleId"))
            .map(Element::text)
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let tstyle = self
            .table_styles
            .get(&style_id)
            .cloned()
            .or_else(|| builtin_table_style(&style_id, self.theme))
            .unwrap_or_default();

        let mut cols: Vec<f32> = tbl
            .child_local("tblGrid")
            .map(|g| g.children_local("gridCol").filter_map(|c| c.emu("w")).collect())
            .unwrap_or_default();

        let trs: Vec<&Element> = tbl.children_local("tr").collect();
        let nrows = trs.len();
        let ncols = cols
            .len()
            .max(trs.iter().map(|tr| tr.children_local("tc").count()).max().unwrap_or(0));
        if nrows == 0 || ncols == 0 {
            return;
        }
        if cols.len() < ncols {
            let def_w = (xfrm.w / ncols as f32).max(20.0);
            cols.resize(ncols, def_w);
        }
        let col_sum: f32 = cols.iter().sum();
        if col_sum <= 0.0 {
            return;
        }

        // 2B kenarlık ızgarası: komşu hücreler arası kenarlık çakışmalarını engeller.
        let mut h_edges: Vec<Vec<Option<LineStyle>>> = vec![vec![None; ncols]; nrows + 1];
        let mut v_edges: Vec<Vec<Option<LineStyle>>> = vec![vec![None; ncols + 1]; nrows];
        // Bir hücre açıkça görünür kenarlık tanımladıysa, komşunun `noFill`'i onu silmesin.
        let mut h_locked: Vec<Vec<bool>> = vec![vec![false; ncols]; nrows + 1];
        let mut v_locked: Vec<Vec<bool>> = vec![vec![false; ncols + 1]; nrows];

        // Tablo stili varsayılan kenarlıkları
        for r in 0..=nrows {
            let def = if r == 0 {
                tstyle.whole.top.as_ref()
            } else if r == nrows {
                tstyle.whole.bottom.as_ref()
            } else {
                tstyle.whole.inside_h.as_ref()
            };
            if let Some(ls) = def.filter(|l| l.is_visible()) {
                for c in 0..ncols {
                    h_edges[r][c] = Some(ls.clone());
                }
            }
        }
        for c in 0..=ncols {
            let def = if c == 0 {
                tstyle.whole.left.as_ref()
            } else if c == ncols {
                tstyle.whole.right.as_ref()
            } else {
                tstyle.whole.inside_v.as_ref()
            };
            if let Some(ls) = def.filter(|l| l.is_visible()) {
                for r in 0..nrows {
                    v_edges[r][c] = Some(ls.clone());
                }
            }
        }

        let mut cells_code = String::new();
        for (ri, tr) in trs.iter().enumerate() {
            let row_h = tr.emu("h").unwrap_or(0.0);
            let tcs: Vec<&Element> = tr.children_local("tc").collect();
            for (ci, tc) in tcs.iter().enumerate() {
                if ci >= ncols {
                    break;
                }
                if tc.attr_bool("hMerge").unwrap_or(false) || tc.attr_bool("vMerge").unwrap_or(false) {
                    continue;
                }
                let colspan = tc.attr_i64("gridSpan").unwrap_or(1).max(1) as usize;
                let rowspan = tc.attr_i64("rowSpan").unwrap_or(1).max(1) as usize;
                let c_end = (ci + colspan).min(ncols);
                let r_end = (ri + rowspan).min(nrows);

                let tc_pr = tc.child_local("tcPr");

                // Kenarlıklar (açık `lnL`/`lnR`/`lnT`/`lnB` tablo stilini ezer)
                if let Some(pr) = tc_pr {
                    let apply_h = |edge: Option<&Element>, row_idx: usize, h_edges: &mut Vec<Vec<Option<LineStyle>>>, h_locked: &mut Vec<Vec<bool>>| {
                        let Some(ln) = edge else { return };
                        let ls = self.theme.resolve_line(ln, None);
                        for c in ci..c_end {
                            if ls.is_visible() {
                                h_edges[row_idx][c] = Some(ls.clone());
                                h_locked[row_idx][c] = true;
                            } else if ln.child_local("noFill").is_some() && !h_locked[row_idx][c] {
                                h_edges[row_idx][c] = None;
                            }
                        }
                    };
                    let apply_v = |edge: Option<&Element>, col_idx: usize, v_edges: &mut Vec<Vec<Option<LineStyle>>>, v_locked: &mut Vec<Vec<bool>>| {
                        let Some(ln) = edge else { return };
                        let ls = self.theme.resolve_line(ln, None);
                        for r in ri..r_end {
                            if ls.is_visible() {
                                v_edges[r][col_idx] = Some(ls.clone());
                                v_locked[r][col_idx] = true;
                            } else if ln.child_local("noFill").is_some() && !v_locked[r][col_idx] {
                                v_edges[r][col_idx] = None;
                            }
                        }
                    };
                    apply_h(pr.child_local("lnT"), ri, &mut h_edges, &mut h_locked);
                    apply_h(pr.child_local("lnB"), r_end, &mut h_edges, &mut h_locked);
                    apply_v(pr.child_local("lnL"), ci, &mut v_edges, &mut v_locked);
                    apply_v(pr.child_local("lnR"), c_end, &mut v_edges, &mut v_locked);
                }

                // Hücre dolgusu: açık dolgu (noFill dahil) > tablo stili
                let explicit_fill = tc_pr.and_then(|pr| self.theme.resolve_fill(pr, None));
                let mut part_fill = tstyle.whole.fill.clone();
                let mut part_color = tstyle.whole.text_color;
                let mut part_bold = tstyle.whole.bold;
                let mut apply_part = |p: &super::styles::TablePartStyle| {
                    if p.fill.is_some() { part_fill = p.fill.clone(); }
                    if p.text_color.is_some() { part_color = p.text_color; }
                    if p.bold.is_some() { part_bold = p.bold; }
                };
                if band_row {
                    let body_row = if first_row { ri.saturating_sub(1) } else { ri };
                    if body_row % 2 == 0 { apply_part(&tstyle.band1_h); } else { apply_part(&tstyle.band2_h); }
                }
                if band_col {
                    let body_col = if first_col { ci.saturating_sub(1) } else { ci };
                    if body_col % 2 == 0 { apply_part(&tstyle.band1_v); } else { apply_part(&tstyle.band2_v); }
                }
                if first_col && ci == 0 { apply_part(&tstyle.first_col); }
                if last_col && c_end == ncols { apply_part(&tstyle.last_col); }
                if last_row && r_end == nrows { apply_part(&tstyle.last_row); }
                if first_row && ri == 0 { apply_part(&tstyle.first_row); }

                let cell_fill = explicit_fill.or(part_fill).unwrap_or(Fill::None);
                let fill_arg = cell_fill.to_typst().map(|f| format!(", fill: {f}")).unwrap_or_default();

                // Hücre iç boşlukları (PowerPoint varsayılanı: sol/sağ 7.2pt, üst/alt 3.6pt)
                let ml = tc_pr.and_then(|p| p.emu("marL")).unwrap_or(7.2);
                let mr = tc_pr.and_then(|p| p.emu("marR")).unwrap_or(7.2);
                let mt = tc_pr.and_then(|p| p.emu("marT")).unwrap_or(3.6);
                let mb = tc_pr.and_then(|p| p.emu("marB")).unwrap_or(3.6);
                let valign = match tc_pr.and_then(|p| p.attr("anchor")) {
                    Some("ctr") => "horizon",
                    Some("b") => "bottom",
                    _ => "top",
                };

                // Hücre metni
                let mut cell_body = String::new();
                if let Some(tx) = tc.child_local("txBody") {
                    let mut bp = tx.child_local("bodyPr").map(BodyProps::parse).unwrap_or_default();
                    bp.l_ins = Some(0.0);
                    bp.r_ins = Some(0.0);
                    bp.t_ins = Some(0.0);
                    bp.b_ins = Some(0.0);
                    let mut ls = tx.child_local("lstStyle").map(|l| LevelStyles::parse(l, self.theme)).unwrap_or_default();
                    if let Some(b) = part_bold {
                        if ls.def.def_rpr.bold.is_none() {
                            ls.def.def_rpr.bold = Some(b);
                        }
                    }
                    let cell_w: f32 = cols[ci..c_end].iter().sum();
                    cell_body = self.emit_tx_body(
                        tx,
                        (cell_w - ml - mr).max(1.0),
                        (row_h - mt - mb).max(1.0),
                        &bp,
                        None,
                        None,
                        None,
                        Some(&ls),
                        None,
                        part_color,
                        false,
                        true,
                    );
                }
                if rowspan == 1 && row_h > 0.5 {
                    let min_h = (row_h - mt - mb).max(0.0);
                    cell_body = format!(
                        "#grid(columns: (0pt, 1fr), align: (top, {valign}), box(height: {}), [{cell_body}])",
                        pt(min_h)
                    );
                }

                let _ = write!(
                    cells_code,
                    "table.cell(x: {ci}, y: {ri}, colspan: {colspan}, rowspan: {rowspan}, align: {valign}{fill_arg}, inset: (left: {}, right: {}, top: {}, bottom: {}))[{cell_body}], ",
                    pt(ml), pt(mr), pt(mt), pt(mb)
                );
            }
        }

        // Birleştirilmiş yatay/dikey çizgiler (`table.hline`, `table.vline`)
        let mut lines_code = String::new();
        for (r, row_edges) in h_edges.iter().enumerate() {
            let mut c = 0;
            while c < ncols {
                if let Some(stroke) = row_edges[c].as_ref().and_then(LineStyle::to_typst) {
                    let start = c;
                    c += 1;
                    while c < ncols && row_edges[c].as_ref().and_then(LineStyle::to_typst).as_deref() == Some(stroke.as_str()) {
                        c += 1;
                    }
                    let _ = write!(lines_code, "table.hline(y: {r}, start: {start}, end: {c}, stroke: {stroke}), ");
                } else {
                    c += 1;
                }
            }
        }
        for c in 0..=ncols {
            let mut r = 0;
            while r < nrows {
                if let Some(stroke) = v_edges[r][c].as_ref().and_then(LineStyle::to_typst) {
                    let start = r;
                    r += 1;
                    while r < nrows && v_edges[r][c].as_ref().and_then(LineStyle::to_typst).as_deref() == Some(stroke.as_str()) {
                        r += 1;
                    }
                    let _ = write!(lines_code, "table.vline(x: {c}, start: {start}, end: {r}, stroke: {stroke}), ");
                } else {
                    r += 1;
                }
            }
        }

        let col_str = cols.iter().map(|w| pt(*w)).collect::<Vec<_>>().join(", ");
        let col_tuple = if cols.len() == 1 { format!("({col_str},)") } else { format!("({col_str})") };
        let _ = writeln!(
            out,
            "#place(top + left, dx: {}, dy: {})[#table(columns: {col_tuple}, stroke: none, inset: 0pt, {lines_code}{cells_code})]",
            pt(xfrm.x),
            pt(xfrm.y),
        );
    }

    // ------------------------------------------------------------------
    // Temel grafik (`c:chart`) desteği (çubuk / çizgi / pasta)
    // ------------------------------------------------------------------

    fn emit_chart(&self, chart_root: &Element, xfrm: Xfrm, out: &mut String) {
        let Some(chart) = chart_root.child_local("chart") else { return };
        let title = chart
            .child_local("title")
            .map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let Some(plot) = chart.child_local("plotArea") else { return };

        let mut series: Vec<(String, Vec<f32>)> = Vec::new();
        let mut cats: Vec<String> = Vec::new();
        for child in plot.elems() {
            if !child.local_name().ends_with("Chart") {
                continue;
            }
            for ser in child.children_local("ser") {
                let name = ser.child_local("tx").map(|t| t.text().trim().to_string()).unwrap_or_default();
                if cats.is_empty() {
                    if let Some(cat) = ser.child_local("cat") {
                        for pt_el in cat.find_local("strCache").into_iter().flat_map(|c| c.children_local("pt")) {
                            if let Some(v) = pt_el.child_local("v") {
                                cats.push(v.text());
                            }
                        }
                    }
                }
                let mut vals = Vec::new();
                if let Some(val) = ser.child_local("val") {
                    for pt_el in val.find_local("numCache").into_iter().flat_map(|c| c.children_local("pt")) {
                        if let Some(v) = pt_el.child_local("v").and_then(|v| v.text().trim().parse::<f32>().ok()) {
                            vals.push(v);
                        }
                    }
                }
                if !vals.is_empty() {
                    series.push((name, vals));
                }
            }
        }
        if series.is_empty() {
            return;
        }
        let max_v = series
            .iter()
            .flat_map(|(_, vs)| vs.iter().copied())
            .fold(0.0f32, f32::max)
            .max(1.0);
        let n_cats = series.iter().map(|(_, vs)| vs.len()).max().unwrap_or(1).max(1);
        let palette = ["accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];

        let pad_top = if title.is_empty() { 14.0 } else { 30.0 };
        let pad_bot = 26.0;
        let pad_side = 24.0;
        let pw = (xfrm.w - pad_side * 2.0).max(20.0);
        let ph = (xfrm.h - pad_top - pad_bot).max(20.0);

        let mut inner = String::new();
        if !title.is_empty() {
            let _ = write!(
                inner,
                "#place(top + center, dy: 6pt)[#text(size: 12pt, weight: \"bold\")[{}]]",
                escape_markup(&title)
            );
        }
        // Eksen çizgisi
        let _ = write!(
            inner,
            "#place(top + left, line(start: ({}, {}), end: ({}, {}), stroke: 0.75pt + luma(160)))",
            pt(pad_side), pt(pad_top + ph), pt(pad_side + pw), pt(pad_top + ph)
        );
        let group_w = pw / n_cats as f32;
        let bar_w = (group_w * 0.72 / series.len() as f32).max(2.0);
        let group_off = (group_w - bar_w * series.len() as f32) * 0.5;
        for (si, (_, vals)) in series.iter().enumerate() {
            let color = self
                .theme
                .scheme_color(palette[si % palette.len()], None)
                .unwrap_or(Color::from_hex("4472C4").unwrap())
                .to_typst();
            for (ci, &v) in vals.iter().enumerate() {
                let bh = (v.max(0.0) / max_v) * ph;
                let bx = pad_side + ci as f32 * group_w + group_off + si as f32 * bar_w;
                let by = pad_top + ph - bh;
                let _ = write!(
                    inner,
                    "#place(top + left, dx: {}, dy: {}, rect(width: {}, height: {}, fill: {color}))",
                    pt(bx), pt(by), pt(bar_w * 0.9), pt(bh)
                );
            }
        }
        for (ci, label) in cats.iter().take(n_cats).enumerate() {
            let lx = pad_side + ci as f32 * group_w;
            let _ = write!(
                inner,
                "#place(top + left, dx: {}, dy: {})[#box(width: {})[#align(center)[#text(size: 8pt)[{}]]]]",
                pt(lx), pt(pad_top + ph + 4.0), pt(group_w), escape_markup(label)
            );
        }
        let _ = writeln!(
            out,
            "#place(top + left, dx: {}, dy: {})[#box(width: {}, height: {}, stroke: 0.5pt + luma(210))[{inner}]]",
            pt(xfrm.x), pt(xfrm.y), pt(xfrm.w), pt(xfrm.h)
        );
    }
}

// ------------------------------------------------------------------
// Yardımcılar
// ------------------------------------------------------------------

fn place_box(xfrm: Xfrm, layers: &str, out: &mut String) {
    if xfrm.rot.abs() > 0.01 {
        let _ = writeln!(
            out,
            "#place(top + left, dx: {}, dy: {})[#rotate({:.2}deg, origin: center, reflow: false)[#box(width: {}, height: {})[{layers}]]]",
            pt(xfrm.x), pt(xfrm.y), xfrm.rot, pt(xfrm.w), pt(xfrm.h)
        );
    } else {
        let _ = writeln!(
            out,
            "#place(top + left, dx: {}, dy: {})[#box(width: {}, height: {})[{layers}]]",
            pt(xfrm.x), pt(xfrm.y), pt(xfrm.w), pt(xfrm.h)
        );
    }
}

fn emit_cropped_image(name: &str, w: f32, h: f32, src_rect: [f32; 4]) -> String {
    let [l, t, r, b] = src_rect;
    let vis_w = (1.0 - l - r).max(0.01);
    let vis_h = (1.0 - t - b).max(0.01);
    if l.abs() < 1e-4 && t.abs() < 1e-4 && r.abs() < 1e-4 && b.abs() < 1e-4 {
        format!("#image({}, width: {}, height: {}, fit: \"stretch\")", string_literal(name), pt(w), pt(h))
    } else {
        let full_w = w / vis_w;
        let full_h = h / vis_h;
        let dx = -l * full_w;
        let dy = -t * full_h;
        format!(
            "#box(width: {}, height: {}, clip: true)[#place(top + left, dx: {}, dy: {})[#image({}, width: {}, height: {}, fit: \"stretch\")]]",
            pt(w), pt(h), pt(dx), pt(dy), string_literal(name), pt(full_w), pt(full_h)
        )
    }
}

fn emit_tabbed(tabs: &[(f32, HAlign)], def_tab: f32, avail_w: f32, content: &str, x0: f32, align: &str) -> String {
    if align != "left" {
        return content.replace(TAB_MARK, &format!("#h({})", pt(def_tab * 0.5)));
    }
    let mut stops: Vec<f32> = tabs.iter().map(|(p, _)| *p).collect();
    stops.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let stops_str = if stops.is_empty() {
        String::new()
    } else {
        format!("{},", stops.iter().map(|s| pt(*s)).collect::<Vec<_>>().join(", "))
    };
    let parts: Vec<String> = content.split(TAB_MARK).map(|p| format!("[{p}]")).collect();
    format!(
        "#context {{ let stops = ({stops_str}); let d = {}; let aw = {}; let x = {}; let out = []; for (i, p) in ({},).enumerate() {{ if i > 0 {{ let t = stops.find(s => s > x + 0.01pt); if t == none {{ t = (calc.floor(x / d + 0.001) + 1) * d }}; if t > aw + 0.5pt {{ out += linebreak(); x = 0pt; let t2 = stops.find(s => s > 0.01pt); if t2 == none {{ t2 = d }}; out += box(width: t2); x = t2 }} else {{ out += box(width: t - x); x = t }} }}; out += p; let pw = measure(p).width; if x + pw > aw + 0.5pt {{ let rem = (x + pw) - calc.floor((x + pw) / aw) * aw; x = if rem < 0.01pt {{ 0pt }} else {{ rem }} }} else {{ x += pw }} }}; out }}",
        pt(def_tab),
        pt(avail_w),
        pt(x0),
        parts.join(", "),
    )
}

#[derive(Clone, PartialEq)]
enum LinkTarget {
    Url(String),
    Slide(usize),
}

struct InlineBuf {
    out: String,
    cur: Option<(RunStyle, Option<LinkTarget>)>,
    text: String,
    after_space: bool,
}

impl InlineBuf {
    fn new() -> Self {
        InlineBuf { out: String::new(), cur: None, text: String::new(), after_space: true }
    }

    fn text(&mut self, r: &RunStyle, t: &str, link: Option<LinkTarget>, default_font: &str) {
        if t.is_empty() {
            return;
        }
        let key = (r.clone(), link);
        if self.cur.as_ref() != Some(&key) {
            self.flush_with(default_font);
            self.cur = Some(key);
        }
        // Ardışık ve satır başı boşlukları koru; özel alan (PUA) veya doğrudan Wingdings/Symbol
        // Latin yazı tipindeki karakterleri Unicode'a çevir. (`a:sym` yalnızca PUA glifler içindir.)
        let sym_font = r.sym_font.as_deref().or(r.font.as_deref());
        let latin_is_sym = r.font.as_deref().is_some_and(|f| {
            let fl = f.to_ascii_lowercase();
            fl.contains("wingdings") || fl.contains("symbol")
        });
        let mut kept = String::with_capacity(t.len());
        for c in t.chars() {
            let c = if (0xF000..=0xF0FF).contains(&(c as u32)) || latin_is_sym {
                map_symbol(c, sym_font)
            } else {
                c
            };
            kept.push(if c == ' ' && self.after_space { '\u{A0}' } else { c });
            self.after_space = c == ' ';
        }
        self.text.push_str(&escape_markup(&kept));
    }

    fn raw(&mut self, code: &str, default_font: &str) {
        self.flush_with(default_font);
        self.out.push_str(code);
        self.after_space = false;
    }

    fn flush(&mut self, _pres: &PresCtx) {
        self.flush_with("Calibri");
    }

    fn flush_with(&mut self, default_font: &str) {
        if let Some((r, link)) = self.cur.take() {
            let body = std::mem::take(&mut self.text);
            let mut styled = format_run(&r, &body, default_font);
            if let Some(lt) = link {
                styled = match lt {
                    LinkTarget::Url(u) => format!("#link({})[{styled}]", string_literal(&u)),
                    LinkTarget::Slide(n) => format!("#link(<slide-{n}>)[{styled}]"),
                };
            }
            self.out.push_str(&styled);
        }
    }
}

fn format_run(r: &RunStyle, body: &str, default_font: &str) -> String {
    if body.is_empty() {
        return String::new();
    }
    let raw_font = r.font.as_deref().unwrap_or(default_font);
    let font = effective_font(raw_font, &effective_font(default_font, "Liberation Sans"));
    let size = r.size.unwrap_or(18.0).max(1.0);
    let weight = if r.bold.unwrap_or(false) {
        "bold"
    } else if raw_font.eq_ignore_ascii_case("Calibri Light") && !crate::world::font_installed("Calibri Light") {
        "regular"
    } else {
        "regular"
    };
    let mut s = format!(
        "#text(font: {}, size: {}, weight: \"{weight}\", style: \"{}\"",
        font_list(&font, r.ea_font.as_deref()),
        pt(size),
        if r.italic.unwrap_or(false) { "italic" } else { "normal" },
    );
    if let Some(fill) = r.fill.as_ref().and_then(Fill::to_typst) {
        let _ = write!(s, ", fill: {fill}");
    }
    if let Some(spc) = r.spc {
        if spc.abs() > 0.05 {
            let _ = write!(s, ", tracking: {}", pt(spc));
        }
    }
    let _ = write!(s, ")[{body}]");
    match r.caps {
        Some(Caps::All) => s = format!("#upper[{s}]"),
        Some(Caps::Small) => s = format!("#smallcaps[{s}]"),
        _ => {}
    }
    if let Some(bl) = r.baseline {
        if bl > 5.0 {
            s = format!("#super(typographic: false)[{s}]");
        } else if bl < -5.0 {
            s = format!("#sub(typographic: false)[{s}]");
        }
    }
    if r.underline.unwrap_or(false) {
        s = format!("#underline(offset: 1.5pt)[{s}]");
    }
    if r.strike.unwrap_or(false) {
        s = format!("#strike[{s}]");
    }
    if let Some(h) = r.highlight {
        s = format!("#highlight(fill: {}, extent: 0.5pt)[{s}]", h.to_typst());
    }
    s
}

/// OMML (`m:oMath` / `m:oMathPara`) ağacını Typst matematik sözdizimine çevirir.
fn omml_to_typst(el: &Element) -> String {
    match el.local_name() {
        "oMathPara" | "oMath" | "e" | "num" | "den" | "sup" | "sub" | "deg" | "lim" | "fName" => {
            el.elems().map(omml_to_typst).collect::<Vec<_>>().join(" ")
        }
        "r" => {
            let t = el.child_local("t").map(Element::text).unwrap_or_default();
            if t.is_empty() {
                String::new()
            } else if t.chars().all(|c| c.is_ascii_alphanumeric()) && t.len() == 1 {
                t
            } else {
                string_literal(&t)
            }
        }
        "f" => {
            let num = el.child_local("num").map(omml_to_typst).unwrap_or_default();
            let den = el.child_local("den").map(omml_to_typst).unwrap_or_default();
            format!("frac({num}, {den})")
        }
        "sSup" => {
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            let sup = el.child_local("sup").map(omml_to_typst).unwrap_or_default();
            format!("({base})^({sup})")
        }
        "sSub" => {
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            let sub = el.child_local("sub").map(omml_to_typst).unwrap_or_default();
            format!("({base})_({sub})")
        }
        "sSubSup" => {
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            let sub = el.child_local("sub").map(omml_to_typst).unwrap_or_default();
            let sup = el.child_local("sup").map(omml_to_typst).unwrap_or_default();
            format!("({base})_({sub})^({sup})")
        }
        "rad" => {
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            let deg = el.child_local("deg").map(omml_to_typst).unwrap_or_default();
            if deg.trim().is_empty() {
                format!("sqrt({base})")
            } else {
                format!("root({deg}, {base})")
            }
        }
        "d" => {
            let dpr = el.child_local("dPr");
            let beg = dpr.and_then(|d| d.child_local("begChr")).and_then(|c| c.attr_local("val")).unwrap_or("(");
            let end = dpr.and_then(|d| d.child_local("endChr")).and_then(|c| c.attr_local("val")).unwrap_or(")");
            let inner: Vec<String> = el.children_local("e").map(omml_to_typst).collect();
            format!("lr({beg} {} {end})", inner.join(", "))
        }
        "nary" => {
            let op = el
                .child_local("naryPr")
                .and_then(|p| p.child_local("chr"))
                .and_then(|c| c.attr_local("val"))
                .unwrap_or("∑");
            let sym = match op {
                "∑" => "sum",
                "∏" => "product",
                "∫" => "integral",
                "⋃" => "union.big",
                "⋂" => "sect.big",
                other => other,
            };
            let sub = el.child_local("sub").map(omml_to_typst).unwrap_or_default();
            let sup = el.child_local("sup").map(omml_to_typst).unwrap_or_default();
            let body = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            let mut s = sym.to_string();
            if !sub.trim().is_empty() { let _ = write!(s, "_({sub})"); }
            if !sup.trim().is_empty() { let _ = write!(s, "^({sup})"); }
            format!("{s} {body}")
        }
        "m" => {
            let rows: Vec<String> = el
                .children_local("mr")
                .map(|mr| mr.children_local("e").map(omml_to_typst).collect::<Vec<_>>().join(", "))
                .collect();
            format!("mat({})", rows.join("; "))
        }
        "acc" => {
            let ch = el.child_local("accPr").and_then(|p| p.child_local("chr")).and_then(|c| c.attr_local("val")).unwrap_or("^");
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            match ch {
                "\u{0302}" | "^" => format!("hat({base})"),
                "\u{0304}" | "¯" => format!("macron({base})"),
                "\u{0303}" | "~" => format!("tilde({base})"),
                "\u{20D7}" | "→" => format!("arrow({base})"),
                "\u{0307}" => format!("dot({base})"),
                _ => format!("accent({base}, {})", string_literal(ch)),
            }
        }
        "bar" => {
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            format!("overline({base})")
        }
        "func" => {
            let fname = el.child_local("fName").map(omml_to_typst).unwrap_or_default();
            let base = el.child_local("e").map(omml_to_typst).unwrap_or_default();
            format!("{fname}({base})")
        }
        _ => el.elems().map(omml_to_typst).collect::<Vec<_>>().join(" "),
    }
}
