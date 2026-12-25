//! DOCX ağacından Typst kaynağı üretimi.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::dom::{Element, Node};
use super::props::{
    attr_twip, Align, Border, Borders, LineRule, Margins, ParaProps, RunProps, Styles, VertAlign,
};
use crate::typst_text::{escape_markup, string_literal};

/// Bir ilişki dosyasındaki hedefler (rId → hedef, dış bağlantı mı).
pub type Rels = HashMap<String, (String, bool)>;

/// Sayfa boyutu ve kenar boşlukları (pt): serbest konumlu çizimlerin mutlak yerleşimi için.
#[derive(Clone, Copy, Debug)]
pub struct PageGeom {
    pub width: f32,
    pub height: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Default for PageGeom {
    fn default() -> Self {
        PageGeom { width: 595.3, height: 841.9, left: 72.0, right: 72.0, top: 72.0, bottom: 72.0 }
    }
}

/// Paragraf içindeki sayfa sonu işareti; paragraf bu noktalardan bölünüp sonlar üst düzeyde üretilir.
const PAGE_MARK: &str = "\u{E000}PB\u{E000}";
/// Metnin etrafından akması gereken serbest çizimlerin sayfadaki alt kenarı. Typst metni bir
/// nesnenin yanından akıtamadığı için, yanında metne yer kalmayan çizimlerde sonraki
/// paragraflar çizimin altından başlar (Word'ün "üstte ve altta" kaydırması gibi).
const WRAP_STATE: &str = "readair-wrap";
/// Sekme yeri: paragraf yazılırken sekme duraklarına göre boşluğa çevrilir.
const TAB_MARK: &str = "\u{E000}TAB\u{E000}";

enum Geom {
    Rect { radius: f32 },
    Ellipse,
    Line { flip_h: bool, flip_v: bool },
}

/// Şekil kutusunun görünümü (pt).
struct Frame {
    w: f32,
    h: f32,
    fill: Option<String>,
    stroke: Option<(f32, String)>,
    geom: Geom,
    /// sol, üst, sağ, alt
    inset: [f32; 4],
    valign: &'static str,
}

/// VML renk değeri ("#25c6ff", "#25c6ff [3204]", "red") → "RRGGBB".
fn vml_color(v: Option<&str>) -> Option<String> {
    let v = v?.split_whitespace().next()?.trim();
    if let Some(hex) = v.strip_prefix('#') {
        return match hex.len() {
            6 => Some(hex.to_uppercase()),
            3 => Some(hex.chars().flat_map(|c| [c, c]).collect::<String>().to_uppercase()),
            _ => None,
        };
    }
    Some(
        match v {
            "white" => "FFFFFF",
            "black" => "000000",
            "red" => "FF0000",
            "green" => "008000",
            "blue" => "0000FF",
            "yellow" => "FFFF00",
            "gray" | "grey" => "808080",
            "silver" => "C0C0C0",
            "navy" => "000080",
            "maroon" => "800000",
            "teal" => "008080",
            "lime" => "00FF00",
            "aqua" => "00FFFF",
            "fuchsia" => "FF00FF",
            "purple" => "800080",
            "olive" => "808000",
            _ => return None,
        }
        .to_string(),
    )
}

/// Çizimin satır içi mi yoksa serbest konumlu mu olduğu.
enum Placed {
    Inline(String),
    /// `place(...)` çağrısı; `p` (paragrafın mutlak konumu) bağlamında değerlendirilir.
    Anchor(String),
}

pub struct Ctx<'a> {
    pub styles: &'a Styles,
    pub media: &'a HashMap<String, Vec<u8>>,
    pub footnotes: HashMap<String, &'a Element>,
    pub endnotes: HashMap<String, &'a Element>,
    pub rels: &'a Rels,
    /// Typst dünyasına eklenecek resimler (sanal ad → bayt).
    pub files: Vec<(String, Vec<u8>)>,
    file_names: HashMap<String, String>,
    counters: HashMap<String, Vec<i64>>,
    pub endnote_order: Vec<String>,
    pub hyphenate: bool,
    pub default_tab: f32,
    /// Belgenin ana yazı tipi (eksik yazı tiplerinin yerine geçer).
    pub doc_font: String,
    /// Dipnot içindeyken Typst `footnote` iç içe kullanılamaz.
    in_note: bool,
    pub page: PageGeom,
    /// Word varsayılanı: ardışık paragraflar arasında "sonra" ve "önce" boşluklarının büyüğü
    /// kullanılır (doNotUseHTMLParagraphAutoSpacing açıksa toplanır).
    pub collapse_spacing: bool,
    /// Gövdede metni altına iten serbest bir çizim yerleştirildi (bkz. `WRAP_STATE`).
    wrap_active: bool,
    /// 0: gövde akışı; tablo hücresi, metin kutusu, üst/alt bilgi ve dipnotta > 0.
    /// Typst sayfa sonunu yalnızca üst düzeyde kabul eder.
    pub depth: u32,
}

impl<'a> Ctx<'a> {
    pub fn new(styles: &'a Styles, media: &'a HashMap<String, Vec<u8>>, rels: &'a Rels) -> Self {
        Ctx {
            styles,
            media,
            footnotes: HashMap::new(),
            endnotes: HashMap::new(),
            rels,
            files: Vec::new(),
            file_names: HashMap::new(),
            counters: HashMap::new(),
            endnote_order: Vec::new(),
            hyphenate: false,
            default_tab: 36.0,
            doc_font: "Calibri".into(),
            in_note: false,
            page: PageGeom::default(),
            collapse_spacing: true,
            wrap_active: false,
            depth: 0,
        }
    }
}

fn pt(v: f32) -> String {
    format!("{:.2}pt", v)
}

fn rgb(hex: &str) -> String {
    format!("rgb(\"#{}\")", hex)
}

const FALLBACK_FONTS: &[&str] = &["Carlito", "Liberation Sans", "DejaVu Sans", "Noto Sans"];

/// Kurulu değilse yazı tipi yerine geçecek ad: metrik uyumlu karşılık ya da belgenin ana yazı tipi
/// (OnlyOffice ve Word de eksik yazı tipini benzer şekilde değiştirir).
pub fn effective_font(name: &str, doc_font: &str) -> String {
    if crate::world::font_installed(name) {
        return name.to_string();
    }
    let alias = match name {
        "Calibri" => "Carlito",
        "Cambria" => "Caladea",
        "Arial" | "Helvetica" => "Liberation Sans",
        "Times New Roman" | "Times" => "Liberation Serif",
        "Courier New" => "Liberation Mono",
        // Verdana'nın açık kaynak akrabası (Bitstream Vera tabanlı, benzer genişlik).
        "Verdana" => "DejaVu Sans",
        _ => doc_font,
    };
    if crate::world::font_installed(alias) { alias.to_string() } else { doc_font.to_string() }
}

pub fn font_list(name: &str) -> String {
    let mut fonts = vec![string_literal(name)];
    // Metrik uyumlu açık kaynak karşılıklar.
    let alias = match name {
        "Calibri" => Some("Carlito"),
        "Cambria" => Some("Caladea"),
        "Arial" | "Helvetica" => Some("Liberation Sans"),
        "Times New Roman" | "Times" => Some("Liberation Serif"),
        "Courier New" => Some("Liberation Mono"),
        "Verdana" => Some("DejaVu Sans"),
        _ => None,
    };
    if let Some(a) = alias {
        fonts.push(string_literal(a));
    }
    for f in FALLBACK_FONTS {
        if *f != name && Some(*f) != alias {
            fonts.push(string_literal(f));
        }
    }
    format!("({})", fonts.join(", "))
}

/// Yazı tipinin Word'deki tek satır yüksekliği / punto oranı (yaklaşık).
fn line_factor(font: &str) -> f32 {
    let f = font.to_ascii_lowercase();
    if f.contains("calibri") || f.contains("cambria") || f.contains("carlito") {
        1.22
    } else if f.contains("verdana") || f.contains("tahoma") || f.contains("segoe") {
        1.215
    } else {
        1.15
    }
}

/// Symbol/Wingdings özel alan karakterlerini Unicode karşılıklarına çevirir.
fn map_symbol(c: char, font: Option<&str>) -> char {
    let code = c as u32;
    let base = if (0xF000..=0xF0FF).contains(&code) { code - 0xF000 } else { code };
    let font = font.unwrap_or("").to_ascii_lowercase();
    if font.contains("wingdings") {
        return match base {
            0xA8 => '☐',
            0xFE => '☒',
            0xFD => '☒',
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
            0xE0 => '➔',
            0xE8 => '➔',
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
            _ => '•',
        };
    }
    c
}

fn roman(mut n: i64, upper: bool) -> String {
    let table = [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"),
        (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    if upper { s.to_uppercase() } else { s }
}

fn letters(n: i64, upper: bool) -> String {
    if n <= 0 {
        return String::new();
    }
    let idx = ((n - 1) % 26) as u8;
    let reps = ((n - 1) / 26 + 1) as usize;
    let c = if upper { b'A' + idx } else { b'a' + idx } as char;
    std::iter::repeat_n(c, reps).collect()
}

fn format_num(n: i64, fmt: &str) -> String {
    match fmt {
        "lowerLetter" => letters(n, false),
        "upperLetter" => letters(n, true),
        "lowerRoman" => roman(n, false),
        "upperRoman" => roman(n, true),
        "decimalZero" => format!("{n:02}"),
        "none" => String::new(),
        _ => n.to_string(),
    }
}

/// Bir metin parçası grubunu biçimiyle birlikte Typst'e yazar.
fn styled(ctx: &Ctx, r: &RunProps, body: &str) -> String {
    if body.is_empty() {
        return String::new();
    }
    let font = effective_font(&ctx.styles.font_name(r), &ctx.doc_font);
    let size = r.size.unwrap_or(11.0);
    let mut s = format!(
        "#text(font: {}, size: {}, weight: \"{}\", style: \"{}\"",
        font_list(&font),
        pt(size),
        if r.bold.unwrap_or(false) { "bold" } else { "regular" },
        if r.italic.unwrap_or(false) { "italic" } else { "normal" },
    );
    if let Some(c) = r.color.as_deref().filter(|c| *c != "auto") {
        let _ = write!(s, ", fill: {}", rgb(c));
    }
    let _ = write!(s, ")[{body}]");
    if r.caps.unwrap_or(false) {
        s = format!("#upper[{s}]");
    } else if r.small_caps.unwrap_or(false) {
        s = format!("#smallcaps[{s}]");
    }
    match r.vert {
        Some(VertAlign::Super) => s = format!("#super(typographic: false)[{s}]"),
        Some(VertAlign::Sub) => s = format!("#sub(typographic: false)[{s}]"),
        _ => {}
    }
    if r.underline.unwrap_or(false) {
        s = format!("#underline(offset: 1.5pt)[{s}]");
    }
    if r.strike.unwrap_or(false) {
        s = format!("#strike[{s}]");
    }
    if let Some(h) = &r.highlight {
        s = format!("#highlight(fill: {}, extent: 0.5pt)[{s}]", rgb(h));
    }
    s
}

/// Paragraf içi parçaları biriktirir: aynı biçimli ardışık metinler tek gruba girer.
struct InlineBuf {
    out: String,
    cur: Option<RunProps>,
    text: String,
    visible: bool,
    /// Sayfa sonu işaretinden önceki parçaların görünürlüğü.
    seg_visible: Vec<bool>,
    /// Boşluk dışında bir şey yazıldı mı; yalnız boşluk içeren satır Word'de yine bir satır
    /// yüksekliği kaplar (Typst'te boş kalırdı).
    glyph: bool,
    seg_glyph: Vec<bool>,
    /// Köprü gibi sarmalanan iç tamponlar sayfa sonu işareti taşıyamaz.
    nested: bool,
    /// Son yazılan karakter boşluk muydu (paragraf başı da sayılır).
    after_space: bool,
}

impl InlineBuf {
    fn new() -> Self {
        InlineBuf { out: String::new(), cur: None, text: String::new(), visible: false, seg_visible: Vec::new(), glyph: false, seg_glyph: Vec::new(), nested: false, after_space: true }
    }

    fn text(&mut self, ctx: &Ctx, r: &RunProps, t: &str) {
        if r.hidden.unwrap_or(false) || t.is_empty() {
            return;
        }
        if self.cur.as_ref() != Some(r) {
            self.flush(ctx);
            self.cur = Some(r.clone());
        }
        // Word her boşluğu gösterir, Typst ardışık boşlukları (ve satır başındakileri) yutar:
        // boşluktan sonraki boşluklar bölünmez boşluk olur. Formlarda hizalama böyle yapılır.
        let mut kept = String::with_capacity(t.len());
        for c in t.chars() {
            kept.push(if c == ' ' && self.after_space { '\u{A0}' } else { c });
            self.after_space = c == ' ';
        }
        self.text.push_str(&escape_markup(&kept));
        self.visible = true;
        self.glyph |= t.chars().any(|c| !c.is_whitespace());
    }

    fn raw(&mut self, ctx: &Ctx, code: &str) {
        self.flush(ctx);
        self.out.push_str(code);
        self.visible = true;
        self.glyph = true;
        self.after_space = false;
    }

    /// Sayfa sonu işareti koyar; iç içe tamponda satır sonuna düşer (false döner).
    fn page_mark(&mut self, ctx: &Ctx) -> bool {
        if self.nested {
            self.raw(ctx, "#linebreak()");
            return false;
        }
        self.flush(ctx);
        self.out.push_str(PAGE_MARK);
        self.seg_visible.push(std::mem::replace(&mut self.visible, false));
        self.seg_glyph.push(std::mem::replace(&mut self.glyph, false));
        true
    }

    fn flush(&mut self, ctx: &Ctx) {
        if let Some(r) = self.cur.take() {
            let body = std::mem::take(&mut self.text);
            self.out.push_str(&styled(ctx, &r, &body));
        }
    }
}

#[derive(Default)]
struct Field {
    instr: String,
    checkbox: Option<(bool, Option<f32>)>,
    in_result: bool,
    emitted: bool,
}

/// Bir paragrafın (ya da metin kutusunun) satır içi içeriğini yazar.
struct Para<'p> {
    props: &'p ParaProps,
    fields: Vec<Field>,
    /// Serbest konumlu çizimler: (sayfa sonuna göre parça indeksi, place kodu).
    anchors: Vec<(usize, String)>,
    breaks: usize,
}

impl Para<'_> {
    fn hiding(&self) -> bool {
        self.fields.iter().any(|f| !f.in_result || is_special(&f.instr))
    }
}

/// Ortalanmış ya da sağa yaslı paragrafın sonundaki boşluklar Word'de hizayı etkilemez.
fn trim_trailing_space<'a>(seg: &'a str, align: &str) -> std::borrow::Cow<'a, str> {
    if align == "left" || !seg.ends_with("\u{A0}]") {
        return seg.into();
    }
    let body = seg[..seg.len() - 1].trim_end_matches('\u{A0}');
    format!("{body}]").into()
}

fn is_special(instr: &str) -> bool {
    let first = instr.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    matches!(first.as_str(), "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "FORMCHECKBOX")
}

fn special_field(ctx: &Ctx, f: &Field, r: &RunProps) -> String {
    let first = f.instr.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    match first.as_str() {
        "PAGE" => styled_code(ctx, r, "context counter(page).display()"),
        "NUMPAGES" | "SECTIONPAGES" => styled_code(ctx, r, "context counter(page).final().first()"),
        "FORMCHECKBOX" => {
            let (checked, size) = f.checkbox.unwrap_or((false, None));
            checkbox(size.unwrap_or(r.size.unwrap_or(11.0)), checked)
        }
        _ => String::new(),
    }
}

fn styled_code(ctx: &Ctx, r: &RunProps, code: &str) -> String {
    let font = effective_font(&ctx.styles.font_name(r), &ctx.doc_font);
    format!(
        "#text(font: {}, size: {})[#{code}]",
        font_list(&font),
        pt(r.size.unwrap_or(11.0))
    )
}

fn checkbox(size: f32, checked: bool) -> String {
    let s = size.max(9.5);
    let mut out = format!("#box(width: {w}, height: {w}, stroke: 0.6pt, baseline: 12%)[", w = pt(s));
    if checked {
        let _ = write!(
            out,
            "#place(top + left, line(start: (0pt, 0pt), end: ({w}, {w}), stroke: 0.6pt))#place(top + left, line(start: ({w}, 0pt), end: (0pt, {w}), stroke: 0.6pt))",
            w = pt(s)
        );
    }
    out.push(']');
    out
}

const EMU_PER_PT: f32 = 12700.0;

fn emu(v: Option<&str>) -> f32 {
    v.and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0) / EMU_PER_PT
}

/// VML stil özniteliğindeki `ad:değer` çiftleri (pt cinsine çevrilmiş uzunluklar).
fn vml_style(style: &str) -> HashMap<String, String> {
    style
        .split(';')
        .filter_map(|kv| {
            let (k, v) = kv.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

fn vml_len(v: Option<&String>) -> Option<f32> {
    let v = v?;
    let num: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    let n: f32 = num.parse().ok()?;
    let unit = &v[num.len()..];
    Some(match unit {
        "pt" => n,
        "in" => n * 72.0,
        "cm" => n * 72.0 / 2.54,
        "mm" => n * 72.0 / 25.4,
        "px" => n * 0.75,
        "" => n / EMU_PER_PT,
        _ => n,
    })
}

impl<'a> Ctx<'a> {
    fn image_name(&mut self, rid: &str) -> Option<String> {
        let (target, external) = self.rels.get(rid)?;
        if *external {
            return None;
        }
        let path = normalize_target(target);
        if let Some(name) = self.file_names.get(&path) {
            return Some(name.clone());
        }
        let data = self.media.get(&path)?;
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp") {
            return None;
        }
        let name = format!("/media/{}.{}", self.files.len(), ext);
        self.files.push((name.clone(), data.clone()));
        self.file_names.insert(path, name.clone());
        Some(name)
    }

    fn image(&mut self, rid: Option<&str>, w: f32, h: f32) -> String {
        match rid.and_then(|r| self.image_name(r)) {
            Some(name) => format!(
                "#box(width: {}, height: {}, image({}, width: {}, height: {}, fit: \"stretch\"))",
                pt(w), pt(h), string_literal(&name), pt(w), pt(h)
            ),
            // Desteklenmeyen biçim (EMF/WMF): yer tutucu olarak boş alan.
            None => format!("#box(width: {}, height: {})", pt(w), pt(h)),
        }
    }

    // ------------------------------------------------------------------
    // Bloklar
    // ------------------------------------------------------------------

    /// Paragraf, tablo ve içerik denetimlerinden oluşan bir kapsayıcıyı yazar.
    pub fn blocks(&mut self, container: &Element, out: &mut String, table: Option<&ParaProps>) {
        let mut items: Vec<&Element> = Vec::new();
        flatten_blocks(container, &mut items);
        let props: Vec<Option<ParaProps>> = items
            .iter()
            .map(|e| {
                (e.name == "w:p").then(|| {
                    let direct = e.child("w:pPr").map(ParaProps::parse).unwrap_or_default();
                    self.styles.resolve_para(&direct, table)
                })
            })
            .collect();
        let mut prev_after: Option<f32> = None;
        for (i, item) in items.iter().enumerate() {
            match item.name.as_str() {
                "w:p" => {
                    let mut p = props[i].clone().unwrap();
                    // Bitişik aynı stilli paragraflar arasında aralık yok sayılır.
                    if p.contextual.unwrap_or(false) {
                        if let Some(Some(prev)) = i.checked_sub(1).map(|j| &props[j]) {
                            if prev.style == p.style {
                                p.before = Some(0.0);
                            }
                        }
                        if let Some(Some(next)) = props.get(i + 1) {
                            if next.style == p.style {
                                p.after = Some(0.0);
                            }
                        }
                    }
                    if let (true, Some(pa)) = (self.collapse_spacing, prev_after) {
                        p.before = Some((p.before.unwrap_or(0.0) - pa).max(0.0));
                    }
                    prev_after = Some(p.after.unwrap_or(0.0));
                    self.paragraph(item, &p, out);
                }
                "w:tbl" => {
                    prev_after = None;
                    self.table(item, out)
                }
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: &Element, props: &ParaProps, out: &mut String) {
        if props.page_break_before.unwrap_or(false) && self.depth == 0 {
            out.push_str("#pagebreak(weak: true)\n");
        }
        let mut para = Para { props, fields: Vec::new(), anchors: Vec::new(), breaks: 0 };
        let mut buf = InlineBuf::new();
        let mut tail = String::new();
        self.inlines(p, &mut para, &mut buf, &mut tail);
        buf.flush(self);

        let mark_font = effective_font(&self.styles.font_name(&props.mark), &self.doc_font);
        let size = props.mark.size.or(props.run.size).unwrap_or(11.0);
        let factor = line_factor(&mark_font);
        // Satır aralığı = Word'deki satır yüksekliği − Typst'in satır kutusu (yazı tipine göre).
        let line_box = crate::world::line_box(&mark_font).unwrap_or(1.0) * size;
        let leading = match props.line {
            Some((m, LineRule::Auto)) => m * factor * size - line_box,
            Some((v, LineRule::Exact)) => v - line_box,
            Some((v, LineRule::AtLeast)) => (v - line_box).max(factor * size - line_box),
            None => factor * size - line_box,
        }
        .max(0.0);

        let left = props.ind_left.unwrap_or(0.0);
        let right = props.ind_right.unwrap_or(0.0).max(0.0);
        let hanging = props.hanging.unwrap_or(0.0);
        let first = props.first_line.unwrap_or(0.0);
        let inset_left = (left - hanging).max(0.0);
        let align = match props.align.unwrap_or_default() {
            Align::Left | Align::Justify => "left",
            Align::Center => "center",
            Align::Right => "right",
        };

        let mut label = String::new();
        if let Some((num_id, lvl)) = props.num.clone() {
            label = self.number_label(&num_id, lvl, props);
            if !label.is_empty() {
                // Word: numaradan sonra sekme; numara asılı girintiye sığmazsa sonraki sekme durağına geçer.
                label = format!(
                    "#context {{ let l = [{label}]; let w = measure(l).width; box(l); h(if w < {h} {{ {h} - w }} else {{ {tab} - calc.rem(w.pt(), {tabn}) * 1pt }}) }}",
                    h = pt(hanging),
                    tab = pt(self.default_tab),
                    tabn = self.default_tab,
                );
            }
        }

        // Paragraf içindeki sayfa sonları: her parça ayrı blok, sonlar üst düzeyde.
        let mut seg_visible = std::mem::take(&mut buf.seg_visible);
        seg_visible.push(buf.visible);
        let mut seg_glyph = std::mem::take(&mut buf.seg_glyph);
        seg_glyph.push(buf.glyph);
        let segments: Vec<&str> = buf.out.split(PAGE_MARK).collect();
        let n = segments.len();
        let has_anchor = |i: usize| para.anchors.iter().any(|(s, _)| *s == i);
        // Son parça paragraf işaretini taşır; boş ara parçalar yer kaplamaz.
        let keep: Vec<bool> = (0..n).map(|i| i == n - 1 || seg_visible[i] || has_anchor(i)).collect();
        let first_kept = keep.iter().position(|k| *k).unwrap_or(n - 1);
        let fill = props.shading.as_ref().map(|c| format!(", fill: {}", rgb(c))).unwrap_or_default();
        let justify = props.align == Some(Align::Justify);
        let hyphenate = self.hyphenate && !props.no_hyphen.unwrap_or(false);
        // Yalnız çizimden sonraki ilk dolu paragraf iner (boş paragraf Word'de çizimin yanındaki
        // dar boşluğa sığar). Tek iniş noktası, yerleşimin iki turda oturmasını sağlar.
        if self.depth == 0 && self.wrap_active && para.anchors.is_empty() && seg_visible.iter().any(|v| *v) {
            self.wrap_active = false;
            let _ = writeln!(
                out,
                "#context {{ let b = state(\"{WRAP_STATE}\").get(); let q = here().position(); if b != none and b.page == q.page and b.y > q.y {{ v(b.y - q.y) }} }}"
            );
        }
        for (i, seg) in segments.iter().enumerate() {
            if i > 0 {
                out.push_str("#pagebreak(weak: true)\n");
            }
            if !keep[i] {
                continue;
            }
            let opening = i == first_kept;
            // Devam parçası aynı paragrafın sonraki satırlarıdır: ilk satır girintisi yok.
            let (seg_left, seg_hanging, seg_first) = if opening { (inset_left, hanging, first) } else { (left.max(0.0), 0.0, 0.0) };
            let top = if opening { props.before.unwrap_or(0.0) + leading } else { leading };
            // Gövdede paragraf sonrası boşluk, sayfa sonuna denk gelirse Word gibi kesilir (zayıf
            // aralık); kutu ve hücre içinde kutunun parçasıdır.
            let after = if i == n - 1 { props.after.unwrap_or(0.0) } else { 0.0 };
            let weak_after = self.depth == 0 && after > 0.0;
            let _ = write!(
                out,
                "#block(width: 100%, inset: (top: {}, bottom: {}, left: {}, right: {}){fill})[#set par(leading: {}, justify: {justify}{}{}); #set align({align}); #set text(hyphenate: {hyphenate}); ",
                // Word satır aralığı fazlasını ilk satır dahil her satırın üstüne koyar.
                pt(top),
                pt(if weak_after { 0.0 } else { after }),
                pt(seg_left),
                pt(right),
                pt(leading),
                if seg_hanging > 0.0 { format!(", hanging-indent: {}", pt(seg_hanging)) } else { String::new() },
                if seg_first > 0.0 { format!(", first-line-indent: (amount: {}, all: true)", pt(seg_first)) } else { String::new() },
            );
            if has_anchor(i) {
                // Serbest konumlu çizimler: paragrafın (dış kutusunun) sol üst köşesine göre.
                let cx = if self.depth == 0 { pt(self.page.left) } else { format!("(p.x - {})", pt(seg_left)) };
                let _ = write!(
                    out,
                    "#block(width: 100%, height: 0pt)[#context {{ let p = here().position(); let cx = {cx}; let py = p.y - {}; ",
                    pt(top)
                );
                for (_, code) in para.anchors.iter().filter(|(s, _)| *s == i) {
                    out.push_str(code);
                    out.push_str("; ");
                }
                out.push_str("}]");
            }
            let lead = if opening { label.as_str() } else { "" };
            // Asılı girinti (numaralı satırlar dahil) ve ilk satır girintisi yalnız gerçek
            // paragrafta çalışır; blok içindeki düz satır içi içerik paragraf sayılmaz.
            let as_par = (seg_first > 0.0 || seg_hanging > 0.0) && !seg.contains("#block(") && !seg.contains("#table(");
            if as_par {
                out.push_str("#par[");
            }
            if seg.contains(TAB_MARK) {
                // Sekme sonraki durağa kadar boşluk bırakır. Satırdaki konum, satır başından
                // itibaren parçaların ölçülen genişliğiyle bulunur (sütun kenarına göre).
                let x0 = if opening { seg_left + seg_first } else { seg_left };
                out.push_str(&self.tabbed(props, &format!("{lead}{seg}"), x0, align));
            } else {
                out.push_str(lead);
            }
            if seg.contains(TAB_MARK) {
            } else if seg_visible[i] && seg_glyph[i] {
                out.push_str(&trim_trailing_space(seg, align));
            } else {
                // Boş paragraf: işaretin yazı tipinde görünmez bir satır kadar yer kaplar.
                let _ = write!(out, "{seg}#text(font: {}, size: {})[#hide[x]]", font_list(&mark_font), pt(size));
            }
            if as_par {
                out.push(']');
            }
            if i == n - 1 {
                out.push_str(&tail);
            }
            out.push_str("]\n");
            if weak_after {
                let _ = writeln!(out, "#v({}, weak: true)", pt(after));
            }
        }
        // Bölüm sonu (paragraf içindeki sectPr): yeni sayfa.
        if self.depth == 0 && p.child("w:pPr").and_then(|ppr| ppr.child("w:sectPr")).is_some() {
            out.push_str("#pagebreak(weak: true)\n");
        }
    }

    /// Sekmeli satır: `TAB_MARK`'larla ayrılmış parçalar sırayla yazılır, her sekme Word gibi
    /// sonraki durağa (özel duraklar, yoksa varsayılan aralığın katları) kadar boşluk bırakır.
    /// Satır kırılırsa sonraki satırlardaki sekmeler yaklaşık kalır.
    fn tabbed(&self, props: &ParaProps, content: &str, x0: f32, align: &str) -> String {
        if align != "left" {
            return content.replace(TAB_MARK, &format!("#h({})", pt(self.default_tab * 0.5)));
        }
        let mut stops: Vec<f32> = props.tabs.iter().filter(|(_, k)| k != "bar").map(|(p, _)| *p).collect();
        // Asılı girintide girinti konumu da bir duraktır (Word).
        if props.hanging.unwrap_or(0.0) > 0.0 {
            stops.push(props.ind_left.unwrap_or(0.0));
        }
        stops.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let stops: Vec<String> = stops.iter().map(|s| pt(*s)).collect();
        let parts: Vec<String> = content.split(TAB_MARK).map(|p| format!("[{p}]")).collect();
        format!(
            "#context {{ let stops = ({}); let d = {}; let x = {}; let out = []; for (i, p) in ({}).enumerate() {{ if i > 0 {{ let t = stops.find(s => s > x + 0.01pt); if t == none {{ t = (calc.floor(x / d + 0.001) + 1) * d }}; out += h(t - x); x = t }}; out += p; x += measure(p).width }}; out }}",
            if stops.is_empty() { String::new() } else { format!("{},", stops.join(", ")) },
            pt(self.default_tab),
            pt(x0),
            parts.join(", ") + ",",
        )
    }

    fn number_label(&mut self, num_id: &str, lvl: usize, props: &ParaProps) -> String {
        let styles = self.styles;
        let Some((abs, overrides)) = styles.nums.get(num_id) else { return String::new() };
        let Some(levels) = styles.abstracts.get(abs) else { return String::new() };
        let Some(level) = levels.get(lvl) else { return String::new() };
        let counters = self.counters.entry(abs.clone()).or_default();
        if counters.len() <= lvl {
            counters.resize(lvl + 1, i64::MIN);
        }
        let start = overrides.get(&lvl).copied().unwrap_or(level.start);
        counters[lvl] = if counters[lvl] == i64::MIN { start } else { counters[lvl] + 1 };
        for c in counters.iter_mut().skip(lvl + 1) {
            *c = i64::MIN;
        }
        let mut text = String::new();
        if level.format == "bullet" {
            let font = level.para.run.font.as_deref();
            text = level.text.chars().map(|c| map_symbol(c, font)).collect();
        } else {
            let mut chars = level.text.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '%' {
                    if let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
                        chars.next();
                        let i = (d as usize).saturating_sub(1);
                        let n = counters.get(i).copied().filter(|v| *v != i64::MIN).unwrap_or_else(|| {
                            levels.get(i).map(|l| l.start).unwrap_or(1)
                        });
                        let fmt = levels.get(i).map(|l| l.format.as_str()).unwrap_or("decimal");
                        text.push_str(&format_num(n, fmt));
                        continue;
                    }
                }
                text.push(c);
            }
        }
        // Numara, paragraf işaretinin biçimiyle (ve seviyenin kendi biçimiyle) çizilir.
        let mut r = props.mark.clone();
        let mut lr = level.para.run.clone();
        if level.format == "bullet" {
            lr.font = None;
            lr.font_theme = None;
        }
        r.merge(&lr);
        r.underline = None;
        r.highlight = None;
        styled(self, &r, &escape_markup(&text))
    }

    // ------------------------------------------------------------------
    // Satır içi
    // ------------------------------------------------------------------

    fn inlines(&mut self, container: &Element, para: &mut Para, buf: &mut InlineBuf, tail: &mut String) {
        for node in &container.children {
            let Node::Elem(e) = node else { continue };
            match e.name.as_str() {
                "w:r" => self.run(e, para, buf, tail),
                "w:hyperlink" => {
                    let url = e
                        .attr("r:id")
                        .and_then(|id| self.rels.get(id))
                        .filter(|(_, ext)| *ext)
                        .map(|(t, _)| t.clone());
                    match url {
                        Some(url) => {
                            buf.flush(self);
                            let mut inner = InlineBuf::new();
                            inner.nested = true;
                            self.inlines(e, para, &mut inner, tail);
                            inner.flush(self);
                            buf.raw(self, &format!("#link({})[{}]", string_literal(&url), inner.out));
                        }
                        None => self.inlines(e, para, buf, tail),
                    }
                }
                "w:sdt" => {
                    if let Some(c) = e.child("w:sdtContent") {
                        self.inlines(c, para, buf, tail);
                    }
                }
                "w:smartTag" | "w:customXml" | "w:ins" | "w:moveTo" | "w:dir" | "w:bdo" => {
                    self.inlines(e, para, buf, tail)
                }
                "w:fldSimple" => {
                    let instr = e.attr("w:instr").unwrap_or("").to_string();
                    if is_special(&instr) {
                        let f = Field { instr, ..Default::default() };
                        let r = para.props.run.clone();
                        let code = special_field(self, &f, &r);
                        buf.raw(self, &code);
                    } else {
                        self.inlines(e, para, buf, tail);
                    }
                }
                "m:oMathPara" | "m:oMath" => {
                    let text = e.text();
                    let r = para.props.run.clone();
                    let mut ri = r.clone();
                    ri.italic = Some(true);
                    buf.text(self, &ri, &text);
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, run: &Element, para: &mut Para, buf: &mut InlineBuf, tail: &mut String) {
        let rpr = run.child("w:rPr");
        let direct = rpr.map(RunProps::parse).unwrap_or_default();
        let char_style = rpr.and_then(|r| r.child("w:rStyle")).and_then(|s| s.val());
        let r = self.styles.resolve_run(para.props, char_style, &direct);
        for node in &run.children {
            let Node::Elem(e) = node else { continue };
            match e.name.as_str() {
                "w:fldChar" => match e.attr("w:fldCharType") {
                    Some("begin") => {
                        let mut f = Field::default();
                        if let Some(cb) = e.find("w:checkBox") {
                            let checked = cb
                                .child("w:checked")
                                .map(|c| c.on())
                                .or_else(|| cb.child("w:default").map(|d| d.val() == Some("1")))
                                .unwrap_or(false);
                            let size = cb.child("w:size").and_then(|s| s.val()).and_then(|v| v.parse::<f32>().ok()).map(|v| v / 2.0);
                            f.checkbox = Some((checked, size));
                        }
                        para.fields.push(f);
                    }
                    Some("separate") => {
                        if let Some(f) = para.fields.last_mut() {
                            f.in_result = true;
                        }
                        self.emit_special(para, buf, &r);
                    }
                    Some("end") => {
                        self.emit_special(para, buf, &r);
                        para.fields.pop();
                    }
                    _ => {}
                },
                "w:instrText" => {
                    if let Some(f) = para.fields.last_mut() {
                        f.instr.push_str(&e.text());
                    }
                }
                _ if para.hiding() => {}
                "w:t" => {
                    let t = e.text();
                    buf.text(self, &r, &t);
                }
                "w:tab" | "w:ptab" => {
                    let right_tab = para.props.tabs.iter().any(|(_, k)| k == "right" || k == "end");
                    if right_tab || e.name == "w:ptab" {
                        buf.raw(self, "#h(1fr)");
                    } else if buf.nested {
                        buf.raw(self, &format!("#h({})", pt(self.default_tab * 0.5)));
                    } else {
                        buf.raw(self, TAB_MARK);
                    }
                }
                "w:br" | "w:cr" => match e.attr("w:type") {
                    Some("page") | Some("column") if self.depth == 0 => {
                        if buf.page_mark(self) {
                            para.breaks += 1;
                        }
                    }
                    _ => buf.raw(self, "#linebreak()"),
                },
                "w:noBreakHyphen" => buf.text(self, &r, "\u{2011}"),
                "w:softHyphen" => buf.text(self, &r, "\u{00AD}"),
                "w:sym" => {
                    let ch = e
                        .attr("w:char")
                        .and_then(|c| u32::from_str_radix(c, 16).ok())
                        .and_then(char::from_u32)
                        .map(|c| map_symbol(c, e.attr("w:font")))
                        .unwrap_or('□');
                    let mut rr = r.clone();
                    rr.font = None;
                    rr.font_theme = None;
                    buf.text(self, &rr, &ch.to_string());
                }
                "w:footnoteReference" => {
                    if let Some(note) = e.attr("w:id").and_then(|id| self.footnotes.get(id).copied()) {
                        if self.in_note {
                            continue;
                        }
                        self.in_note = true;
                        self.depth += 1;
                        let mut content = String::new();
                        self.blocks(note, &mut content, None);
                        self.depth -= 1;
                        self.in_note = false;
                        buf.raw(self, &format!("#footnote[{content}]"));
                    }
                }
                "w:endnoteReference" => {
                    if let Some(id) = e.attr("w:id") {
                        let n = match self.endnote_order.iter().position(|x| x == id) {
                            Some(i) => i + 1,
                            None => {
                                self.endnote_order.push(id.to_string());
                                self.endnote_order.len()
                            }
                        };
                        buf.text(self, &r, &n.to_string());
                    }
                }
                "w:endnoteRef" | "w:footnoteRef" => {
                    // Not metninin başındaki numara: endnotes yazılırken `note_number` ile verilir.
                    if let Some(n) = NOTE_NUMBER.with(|c| c.get()) {
                        buf.text(self, &r, &n.to_string());
                    }
                }
                "w:drawing" | "w:pict" | "w:object" | "mc:AlternateContent" => {
                    let mut items = Vec::new();
                    match e.name.as_str() {
                        "w:drawing" => items.extend(self.drawing(e)),
                        "mc:AlternateContent" => {
                            if let Some(c) = e.child("mc:Choice").or_else(|| e.child("mc:Fallback")) {
                                for inner in c.elems() {
                                    match inner.name.as_str() {
                                        "w:drawing" => items.extend(self.drawing(inner)),
                                        "w:pict" => items.extend(self.vml(inner)),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        _ => items.extend(self.vml(e)),
                    }
                    for item in items {
                        match item {
                            Placed::Inline(code) => buf.raw(self, &code),
                            Placed::Anchor(code) => para.anchors.push((para.breaks, code)),
                        }
                    }
                }
                _ => {}
            }
        }
        let _ = tail;
    }

    fn emit_special(&mut self, para: &mut Para, buf: &mut InlineBuf, r: &RunProps) {
        let Some(f) = para.fields.last_mut() else { return };
        if f.emitted || !is_special(&f.instr) {
            return;
        }
        f.emitted = true;
        let snapshot = Field { instr: f.instr.clone(), checkbox: f.checkbox, in_result: f.in_result, emitted: true };
        let code = special_field(self, &snapshot, r);
        buf.raw(self, &code);
    }

    // ------------------------------------------------------------------
    // Çizimler ve metin kutuları
    // ------------------------------------------------------------------

    /// Metin kutusu içeriğini iç içe akış olarak yazar (sayfa sonu yok sayılır).
    fn nested_blocks(&mut self, container: &Element) -> String {
        let mut inner = String::new();
        self.depth += 1;
        self.blocks(container, &mut inner, None);
        self.depth -= 1;
        inner
    }

    /// Dolgu, çizgi, köşe ve iç boşluklu şekil kutusu.
    fn frame(&self, f: &Frame, inner: &str) -> String {
        let fill = f.fill.as_ref().map(|c| format!(", fill: {}", rgb(c))).unwrap_or_default();
        let stroke = match &f.stroke {
            Some((w, c)) => format!(", stroke: (paint: {}, thickness: {})", rgb(c), pt(*w)),
            None => String::new(),
        };
        let inset = format!(
            ", inset: (left: {}, top: {}, right: {}, bottom: {})",
            pt(f.inset[0]), pt(f.inset[1]), pt(f.inset[2]), pt(f.inset[3])
        );
        let body = match (inner.is_empty(), f.valign) {
            (true, _) => String::new(),
            (false, "top") => inner.to_string(),
            (false, v) => format!("#align({v})[{inner}]"),
        };
        match f.geom {
            Geom::Ellipse => format!("#ellipse(width: {}, height: {}{fill}{stroke}{inset})[{body}]", pt(f.w), pt(f.h)),
            Geom::Line { flip_h, flip_v } => {
                let (x0, x1) = if flip_h { (f.w, 0.0) } else { (0.0, f.w) };
                let (y0, y1) = if flip_v { (f.h, 0.0) } else { (0.0, f.h) };
                let stroke = match &f.stroke {
                    Some((w, c)) => format!("(paint: {}, thickness: {})", rgb(c), pt(*w)),
                    None => "0.75pt".into(),
                };
                format!(
                    "#box(width: {}, height: {}, place(line(start: ({}, {}), end: ({}, {}), stroke: {stroke})))",
                    pt(f.w), pt(f.h), pt(x0), pt(y0), pt(x1), pt(y1)
                )
            }
            Geom::Rect { radius } => format!(
                "#box(width: {}, height: {}{fill}{stroke}{inset}{})[{body}]",
                pt(f.w),
                pt(f.h),
                if radius > 0.0 { format!(", radius: {}", pt(radius)) } else { String::new() }
            ),
        }
    }

    /// wps:wsp şekli: DrawingML dolgu/çizgi, bodyPr iç boşlukları ve metin kutusu.
    fn shape(&mut self, wsp: &Element, w: f32, h: f32) -> Option<String> {
        let sp = wsp.child("wps:spPr");
        let style = wsp.child("wps:style");
        let fill = match sp.and_then(|s| s.elems().find(|e| e.name.ends_with("Fill"))) {
            Some(f) if f.name == "a:noFill" => None,
            Some(f) if f.name == "a:solidFill" => self.styles.drawing_color(f),
            Some(f) if f.name == "a:gradFill" => f.find("a:gs").and_then(|gs| self.styles.drawing_color(gs)),
            Some(_) => None,
            None => style.and_then(|s| s.child("a:fillRef")).filter(|r| r.attr("idx") != Some("0")).and_then(|r| self.styles.drawing_color(r)),
        };
        let stroke = match sp.and_then(|s| s.child("a:ln")) {
            Some(ln) => {
                let width = ln.attr("w").map(|v| emu(Some(v))).unwrap_or(0.75);
                if ln.child("a:noFill").is_some() {
                    None
                } else if let Some(c) = ln.child("a:solidFill").and_then(|f| self.styles.drawing_color(f)) {
                    Some((width, c))
                } else {
                    style.and_then(|s| s.child("a:lnRef")).filter(|r| r.attr("idx") != Some("0")).and_then(|r| self.styles.drawing_color(r)).map(|c| (width, c))
                }
            }
            None => style.and_then(|s| s.child("a:lnRef")).filter(|r| r.attr("idx") != Some("0")).and_then(|r| self.styles.drawing_color(r)).map(|c| (0.75, c)),
        };
        let xfrm = sp.and_then(|s| s.child("a:xfrm"));
        let flip = |name: &str| xfrm.and_then(|x| x.attr(name)).map(|v| v == "1" || v == "true").unwrap_or(false);
        let geom = match sp.and_then(|s| s.child("a:prstGeom")).and_then(|g| g.attr("prst")).unwrap_or("rect") {
            "ellipse" => Geom::Ellipse,
            "line" | "straightConnector1" => Geom::Line { flip_h: flip("flipH"), flip_v: flip("flipV") },
            "roundRect" => Geom::Rect { radius: w.min(h) * 0.1667 },
            _ => Geom::Rect { radius: 0.0 },
        };
        let body_pr = wsp.child("wps:bodyPr");
        let ins = |name: &str, d: f32| body_pr.and_then(|b| b.attr(name)).map(|v| emu(Some(v))).unwrap_or(d);
        let valign = match body_pr.and_then(|b| b.attr("anchor")) {
            Some("ctr") => "horizon",
            Some("b") => "bottom",
            _ => "top",
        };
        let inner = match wsp.find("w:txbxContent") {
            Some(t) => self.nested_blocks(t),
            None => String::new(),
        };
        if inner.is_empty() && fill.is_none() && stroke.is_none() {
            return None;
        }
        let f = Frame { w, h, fill, stroke, geom, inset: [ins("lIns", 7.2), ins("tIns", 3.6), ins("rIns", 7.2), ins("bIns", 3.6)], valign };
        Some(self.frame(&f, &inner))
    }

    fn drawing(&mut self, d: &Element) -> Option<Placed> {
        let holder = d.elems().next()?;
        let extent = holder.child("wp:extent");
        let w = emu(extent.and_then(|e| e.attr("cx")));
        let h = emu(extent.and_then(|e| e.attr("cy")));
        let body = if let Some(wsp) = holder.find("wps:wsp").filter(|_| holder.find("wpg:wgp").is_none()) {
            self.shape(wsp, w, h)?
        } else if let Some(blip) = holder.find("a:blip") {
            self.image(blip.attr("r:embed"), w, h)
        } else if let Some(txbx) = holder.find("w:txbxContent") {
            let inner = self.nested_blocks(txbx);
            format!("#box(width: {}, height: {}, inset: (x: 7.2pt, y: 3.6pt))[{inner}]", pt(w), pt(h))
        } else {
            return None;
        };
        if holder.name != "wp:anchor" {
            return Some(Placed::Inline(body));
        }
        let pos = |name: &str| -> (Option<String>, f32, Option<String>) {
            let Some(p) = holder.child(name) else { return (None, 0.0, None) };
            let offset = p.child("wp:posOffset").map(|o| emu(Some(&o.text()))).unwrap_or(0.0);
            (p.attr("relativeFrom").map(str::to_string), offset, p.child("wp:align").map(|a| a.text()))
        };
        let (x, y) = if holder.attr("simplePos") == Some("1") {
            let sp = holder.child("wp:simplePos");
            let v = |n: &str| emu(sp.and_then(|s| s.attr(n)));
            (pt(v("x")), pt(v("y")))
        } else {
            let (hr, hoff, ha) = pos("wp:positionH");
            let (vr, voff, va) = pos("wp:positionV");
            (
                self.anchor_x(hr.as_deref().unwrap_or("column"), hoff, ha.as_deref(), w),
                self.anchor_y(vr.as_deref().unwrap_or("paragraph"), voff, va.as_deref(), h),
            )
        };
        let mut code = format!("place(top + left, dx: {x} - p.x, dy: {y} - p.y)[{body}]");
        if self.depth == 0 && self.pushes_text(holder, w) {
            let dist_b = emu(holder.attr("distB"));
            let _ = write!(
                code,
                "; {{ let wy = {y} + {}; let wpg = p.page; state(\"{WRAP_STATE}\").update(b => if b == none or b.page != wpg or b.y < wy {{ (page: wpg, y: wy) }} else {{ b }}) }}",
                pt(h + dist_b)
            );
            self.wrap_active = true;
        }
        Some(Placed::Anchor(code))
    }

    /// Kaydırmalı çizimin yanında metne yer kalmıyorsa (ya da "üstte ve altta" ise) metin
    /// çizimin altına iner. Yanında yer varsa çizim metnin üstünde kalır (yaklaşık).
    fn pushes_text(&self, holder: &Element, w: f32) -> bool {
        if holder.attr("behindDoc") == Some("1") {
            return false;
        }
        if holder.child("wp:wrapTopAndBottom").is_some() {
            return true;
        }
        if !["wp:wrapSquare", "wp:wrapTight", "wp:wrapThrough"].iter().any(|n| holder.child(n).is_some()) {
            return false;
        }
        let text_w = self.page.width - self.page.left - self.page.right;
        let h = holder.child("wp:positionH");
        let off = h.and_then(|p| p.child("wp:posOffset")).map(|o| emu(Some(&o.text())));
        let left = match (h.and_then(|p| p.attr("relativeFrom")), off) {
            (Some("page"), Some(o)) => o - self.page.left,
            (_, Some(o)) => o,
            // Hizalı (sol/orta/sağ) çizimde yan boşluk ortadaysa ikiye bölünür.
            (_, None) => match h.and_then(|p| p.child("wp:align")).map(|a| a.text()).as_deref() {
                Some("center") => (text_w - w) / 2.0,
                Some("right") | Some("outside") => text_w - w,
                _ => 0.0,
            },
        };
        let room = left.max(text_w - left - w);
        room < text_w * 0.35
    }

    /// Yatay çapa: sayfa başlangıcına göre mutlak x (Typst ifadesi; `p`, `cx` bağlamda tanımlı).
    fn anchor_x(&self, rel: &str, off: f32, align: Option<&str>, w: f32) -> String {
        let g = self.page;
        let text_w = g.width - g.left - g.right;
        let (start, width) = match rel {
            "page" => ("0pt".to_string(), g.width),
            "margin" | "insideMargin" | "outsideMargin" => (pt(g.left), text_w),
            "leftMargin" => ("0pt".to_string(), g.left),
            "rightMargin" => (pt(g.width - g.right), g.right),
            "character" => ("p.x".to_string(), 0.0),
            _ => ("cx".to_string(), text_w),
        };
        match align {
            Some("center") => format!("({start} + {})", pt((width - w) / 2.0)),
            Some("right") | Some("outside") => format!("({start} + {})", pt(width - w)),
            Some(_) => start,
            None => format!("({start} + {})", pt(off)),
        }
    }

    /// Dikey çapa: sayfa başlangıcına göre mutlak y (`p`, `py` bağlamda tanımlı).
    fn anchor_y(&self, rel: &str, off: f32, align: Option<&str>, h: f32) -> String {
        let g = self.page;
        let (start, height) = match rel {
            "page" => ("0pt".to_string(), g.height),
            "margin" => (pt(g.top), g.height - g.top - g.bottom),
            "topMargin" | "insideMargin" => ("0pt".to_string(), g.top),
            "bottomMargin" | "outsideMargin" => (pt(g.height - g.bottom), g.bottom),
            "line" => ("p.y".to_string(), 0.0),
            _ => ("py".to_string(), 0.0),
        };
        match align {
            Some("center") => format!("({start} + {})", pt((height - h) / 2.0)),
            Some("bottom") | Some("outside") => format!("({start} + {})", pt(height - h)),
            Some(_) => start,
            None => format!("({start} + {})", pt(off)),
        }
    }

    fn vml(&mut self, pict: &Element) -> Option<Placed> {
        let shape = pict.elems().find(|e| matches!(e.name.as_str(), "v:shape" | "v:rect" | "v:roundrect" | "v:oval"))?;
        let style = vml_style(shape.attr("style").unwrap_or(""));
        let w = vml_len(style.get("width")).unwrap_or(0.0);
        let h = vml_len(style.get("height")).unwrap_or(0.0);
        let body = if let Some(img) = shape.find("v:imagedata") {
            self.image(img.attr("r:id"), w, h)
        } else {
            let off = |a: &str| matches!(shape.attr(a), Some("f") | Some("false"));
            let fill = if off("filled") { None } else { Some(vml_color(shape.attr("fillcolor")).unwrap_or_else(|| "FFFFFF".into())) };
            let stroke = if off("stroked") {
                None
            } else {
                let width = vml_len(shape.attr("strokeweight").map(str::to_string).as_ref()).unwrap_or(0.75);
                Some((width, vml_color(shape.attr("strokecolor")).unwrap_or_else(|| "000000".into())))
            };
            let inner = match shape.find("w:txbxContent") {
                Some(t) => self.nested_blocks(t),
                None => String::new(),
            };
            let inset = shape
                .find("v:textbox")
                .and_then(|t| t.attr("inset"))
                .map(|s| s.split(',').map(|v| vml_len(Some(&v.trim().to_string())).unwrap_or(0.0)).collect::<Vec<_>>())
                .unwrap_or_default();
            let get = |i: usize, d: f32| inset.get(i).copied().unwrap_or(d);
            let geom = match shape.name.as_str() {
                "v:oval" => Geom::Ellipse,
                "v:roundrect" => Geom::Rect { radius: w.min(h) * 0.1 },
                _ => Geom::Rect { radius: 0.0 },
            };
            if inner.is_empty() && shape.name == "v:shape" && shape.find("v:textbox").is_none() {
                // Yolu bilinmeyen serbest şekil: çizilmez, yeri boş kalır.
                return Some(Placed::Inline(format!("#box(width: {}, height: {})", pt(w), pt(h))))
                    .filter(|_| style.get("position").map(|p| p != "absolute").unwrap_or(true));
            }
            let f = Frame { w, h, fill, stroke, geom, inset: [get(0, 7.2), get(1, 3.6), get(2, 7.2), get(3, 3.6)], valign: "top" };
            self.frame(&f, &inner)
        };
        if !style.get("position").map(|p| p == "absolute").unwrap_or(false) {
            return Some(Placed::Inline(body));
        }
        let hrel = match style.get("mso-position-horizontal-relative").map(String::as_str) {
            Some("page") => "page",
            Some("margin") => "margin",
            Some("left-margin-area") => "leftMargin",
            Some("right-margin-area") => "rightMargin",
            Some("char") => "character",
            _ => "column",
        };
        let vrel = match style.get("mso-position-vertical-relative").map(String::as_str) {
            Some("page") => "page",
            Some("margin") => "margin",
            Some("top-margin-area") => "topMargin",
            Some("bottom-margin-area") => "bottomMargin",
            Some("line") => "line",
            _ => "paragraph",
        };
        let dx = vml_len(style.get("margin-left")).or_else(|| vml_len(style.get("left"))).unwrap_or(0.0);
        let dy = vml_len(style.get("margin-top")).or_else(|| vml_len(style.get("top"))).unwrap_or(0.0);
        let ha = style.get("mso-position-horizontal").map(String::as_str).filter(|a| *a != "absolute");
        let va = style.get("mso-position-vertical").map(String::as_str).filter(|a| *a != "absolute");
        let x = self.anchor_x(hrel, dx, ha, w);
        let y = self.anchor_y(vrel, dy, va, h);
        Some(Placed::Anchor(format!("place(top + left, dx: {x} - p.x, dy: {y} - p.y)[{body}]")))
    }

    // ------------------------------------------------------------------
    // Tablolar
    // ------------------------------------------------------------------

    fn table(&mut self, tbl: &Element, out: &mut String) {
        let tblpr = tbl.child("w:tblPr");
        let style = tblpr
            .and_then(|p| p.child("w:tblStyle"))
            .and_then(|s| s.val())
            .map(|id| self.styles.table_style(id))
            .unwrap_or_default();
        let mut borders = style.borders.clone();
        if let Some(b) = tblpr.and_then(|p| p.child("w:tblBorders")) {
            borders.merge(&Borders::parse(b));
        }
        let mut margins = Margins { top: Some(0.0), bottom: Some(0.0), left: Some(5.4), right: Some(5.4) };
        margins.merge(&style.margins);
        if let Some(m) = tblpr.and_then(|p| p.child("w:tblCellMar")) {
            margins.merge(&Margins::parse(m));
        }
        let align = tblpr.and_then(|p| p.child("w:jc")).and_then(|j| j.val()).unwrap_or("left");
        let indent = tblpr.and_then(|p| p.child("w:tblInd")).and_then(|i| attr_twip(i, "w:w")).unwrap_or(0.0);

        let mut cols: Vec<f32> = tbl
            .child("w:tblGrid")
            .map(|g| g.children_named("w:gridCol").filter_map(|c| attr_twip(c, "w:w")).collect())
            .unwrap_or_default();

        // Satırlar ve hücre konumları
        struct CellInfo<'e> {
            el: &'e Element,
            col: usize,
            span: usize,
            restart: bool,
            cont: bool,
        }
        struct RowInfo<'e> {
            cells: Vec<CellInfo<'e>>,
            height: Option<f32>,
        }
        let mut rows: Vec<RowInfo> = Vec::new();
        for tr in tbl.children_named("w:tr").chain(tbl.children_named("w:sdt").flat_map(|s| {
            s.child("w:sdtContent").into_iter().flat_map(|c| c.children_named("w:tr"))
        })) {
            let trpr = tr.child("w:trPr");
            let grid_before = trpr
                .and_then(|p| p.child("w:gridBefore"))
                .and_then(|g| g.val())
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let height = trpr.and_then(|p| p.child("w:trHeight")).and_then(|h| h.val()).and_then(super::props::twip);
            let mut col = grid_before;
            let mut cells = Vec::new();
            let mut tcs: Vec<&Element> = Vec::new();
            for c in tr.elems() {
                match c.name.as_str() {
                    "w:tc" => tcs.push(c),
                    "w:sdt" => {
                        if let Some(sc) = c.child("w:sdtContent") {
                            tcs.extend(sc.children_named("w:tc"));
                        }
                    }
                    _ => {}
                }
            }
            for tc in tcs {
                let tcpr = tc.child("w:tcPr");
                let span = tcpr
                    .and_then(|p| p.child("w:gridSpan"))
                    .and_then(|g| g.val())
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                let vmerge = tcpr.and_then(|p| p.child("w:vMerge"));
                let restart = vmerge.map(|v| v.val() == Some("restart")).unwrap_or(false);
                let cont = vmerge.map(|v| v.val() != Some("restart")).unwrap_or(false);
                cells.push(CellInfo { el: tc, col, span, restart, cont });
                col += span;
            }
            rows.push(RowInfo { cells, height });
        }
        let ncols = rows.iter().map(|r| r.cells.last().map(|c| c.col + c.span).unwrap_or(0)).max().unwrap_or(0).max(cols.len());
        if cols.len() < ncols {
            // Izgara eksikse hücre genişliklerinden tamamla.
            cols.resize(ncols, 0.0);
            for row in &rows {
                for c in &row.cells {
                    let w = c.el.child("w:tcPr").and_then(|p| p.child("w:tcW")).and_then(|w| attr_twip(w, "w:w"));
                    if let Some(w) = w {
                        if c.span == 1 && cols[c.col] == 0.0 {
                            cols[c.col] = w;
                        }
                    }
                }
            }
            for c in cols.iter_mut() {
                if *c == 0.0 {
                    *c = 40.0;
                }
            }
        }
        if ncols == 0 {
            return;
        }
        let nrows = rows.len();

        let mut code = format!(
            "#table(columns: ({}), stroke: none, inset: 0pt, ",
            cols.iter().map(|w| pt(*w)).collect::<Vec<_>>().join(", ") + if cols.len() == 1 { "," } else { "" }
        );
        for (ri, row) in rows.iter().enumerate() {
            for cell in &row.cells {
                if cell.cont {
                    continue;
                }
                let mut rowspan = 1;
                if cell.restart {
                    for below in rows.iter().skip(ri + 1) {
                        if below.cells.iter().any(|c| c.col == cell.col && c.cont) {
                            rowspan += 1;
                        } else {
                            break;
                        }
                    }
                }
                let tcpr = cell.el.child("w:tcPr");
                let mut cb = Borders::default();
                if let Some(b) = tcpr.and_then(|p| p.child("w:tcBorders")) {
                    cb = Borders::parse(b);
                }
                let edge = |own: &Option<Option<Border>>, outer: bool, outer_b: &Option<Option<Border>>, inner_b: &Option<Option<Border>>| {
                    own.clone().or_else(|| if outer { outer_b.clone() } else { inner_b.clone() }).flatten()
                };
                let top = edge(&cb.top, ri == 0, &borders.top, &borders.inside_h);
                let bottom = edge(&cb.bottom, ri + rowspan >= nrows, &borders.bottom, &borders.inside_h);
                let left = edge(&cb.left, cell.col == 0, &borders.left, &borders.inside_v);
                let right = edge(&cb.right, cell.col + cell.span >= ncols, &borders.right, &borders.inside_v);
                let stroke = |b: &Option<Border>| match b {
                    Some(b) => format!("{} + {}", pt(if b.double { b.width * 2.0 } else { b.width }), rgb(&b.color)),
                    None => "none".into(),
                };
                let mut m = margins.clone();
                if let Some(cm) = tcpr.and_then(|p| p.child("w:tcMar")) {
                    m.merge(&Margins::parse(cm));
                }
                let fill = tcpr
                    .and_then(|p| p.child("w:shd"))
                    .and_then(|s| s.attr("w:fill"))
                    .filter(|f| *f != "auto" && f.len() == 6)
                    .map(|f| format!(", fill: {}", rgb(f)))
                    .unwrap_or_default();
                let valign = match tcpr.and_then(|p| p.child("w:vAlign")).and_then(|v| v.val()) {
                    Some("center") => "horizon",
                    Some("bottom") => "bottom",
                    _ => "top",
                };
                let mut content = String::new();
                self.depth += 1;
                self.blocks(cell.el, &mut content, Some(&style.para));
                self.depth -= 1;
                if let Some(h) = row.height {
                    let min = (h - m.top.unwrap_or(0.0) - m.bottom.unwrap_or(0.0)).max(0.0);
                    content = format!("#grid(columns: (0pt, 1fr), box(height: {}), [{content}])", pt(min));
                }
                let _ = write!(
                    code,
                    "table.cell(x: {}, y: {ri}, colspan: {}, rowspan: {rowspan}, align: {valign}{fill}, stroke: (top: {}, bottom: {}, left: {}, right: {}), inset: (top: {}, bottom: {}, left: {}, right: {}))[{content}], ",
                    cell.col,
                    cell.span,
                    stroke(&top),
                    stroke(&bottom),
                    stroke(&left),
                    stroke(&right),
                    pt(m.top.unwrap_or(0.0)),
                    pt(m.bottom.unwrap_or(0.0)),
                    pt(m.left.unwrap_or(5.4)),
                    pt(m.right.unwrap_or(5.4)),
                );
            }
        }
        code.push(')');
        let code = match align {
            "center" => format!("#align(center)[{code}]"),
            "right" | "end" => format!("#align(right)[{code}]"),
            _ if indent.abs() > 0.1 => format!("#pad(left: {})[{code}]", pt(indent)),
            _ => code,
        };
        out.push_str(&code);
        out.push('\n');
    }
}

thread_local! {
    /// Not metni yazılırken başındaki `w:endnoteRef` için gösterilecek numara.
    pub static NOTE_NUMBER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Gövdedeki blok öğelerini (paragraf, tablo) içerik denetimlerini açarak sıralar.
fn flatten_blocks<'e>(container: &'e Element, out: &mut Vec<&'e Element>) {
    for e in container.elems() {
        match e.name.as_str() {
            "w:p" | "w:tbl" => out.push(e),
            "w:sdt" => {
                if let Some(c) = e.child("w:sdtContent") {
                    flatten_blocks(c, out);
                }
            }
            "w:customXml" | "w:ins" | "w:moveTo" => flatten_blocks(e, out),
            _ => {}
        }
    }
}

/// İlişki hedefini zip içindeki yola çevirir (`media/image1.png` → `word/media/image1.png`).
pub fn normalize_target(target: &str) -> String {
    let t = target.trim_start_matches('/');
    if t.starts_with("word/") {
        return t.to_string();
    }
    let mut parts: Vec<&str> = vec!["word"];
    for seg in t.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}
