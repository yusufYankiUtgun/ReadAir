//! Markdown → Typst. Tek, kesintisiz uzun sayfa; LaTeX matematik mitex ile dizilir.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use crate::md_math::{self, ExtractedMath, TextPart};
use crate::typst_text::{escape_markup, string_literal};
use crate::world::{DocWorld, MITEX_IMPORT};

/// Markdown sayfasının genişliği (pt). Yükseklik içeriğe göre büyür.
pub const PAGE_WIDTH: f64 = 680.0;

const PREAMBLE: &str = r##"
#set page(width: 680pt, height: auto, margin: (x: 58pt, top: 54pt, bottom: 72pt), fill: white)
#set text(font: ("Noto Sans", "Ubuntu", "DejaVu Sans", "Libertinus Serif"), size: 11.5pt, fill: rgb("#1d1d1f"), lang: "tr", hyphenate: false)
#set par(leading: 0.75em, spacing: 1.1em)
#show heading: set text(fill: rgb("#111111"))
#show heading: it => block(above: 1.5em, below: 0.75em, it)
#show heading.where(level: 1): set text(size: 1.8em)
#show heading.where(level: 2): set text(size: 1.42em)
#show heading.where(level: 3): set text(size: 1.18em)
#show heading.where(level: 4): set text(size: 1.06em)
#show heading.where(level: 5): set text(size: 0.98em)
#show heading.where(level: 6): set text(size: 0.92em, fill: rgb("#555555"))
#show raw: set text(font: ("DejaVu Sans Mono", "Fira Code", "Ubuntu Mono"), size: 0.92em)
#show raw.where(block: true): it => block(fill: rgb("#f2f2f2"), inset: (x: 12pt, y: 10pt), radius: 4pt, width: 100%, it)
#show raw.where(block: false): box.with(fill: rgb("#ededed"), inset: (x: 3pt), outset: (y: 3pt), radius: 2pt)
#show quote.where(block: true): it => block(stroke: (left: 3pt + rgb("#c6c6c6")), inset: (left: 12pt, y: 4pt), text(fill: rgb("#555555"), it.body))
#set table(
  fill: (_, y) => if y == 0 { rgb("#f4f5f7") } else { none },
  stroke: 0.7pt + rgb("#b5b5b5"),
  inset: (x: 8pt, y: 6pt),
)
#show table.cell.where(y: 0): set text(weight: "bold")
#show link: set text(fill: rgb("#1a5fb4"))
#show math.equation: set text(font: ("New Computer Modern Math",))
#show math.equation.where(block: true): set block(above: 0pt, below: 0pt)
#show math.equation.where(block: false): set text(top-edge: "bounds", bottom-edge: "bounds")
#set list(indent: 4pt, body-indent: 7pt, spacing: 0.75em)
#set enum(indent: 4pt, body-indent: 7pt, spacing: 0.75em)
#let md-block-math(eq) = block(width: 100%, above: 1em, below: 1em, layout(avail => {
  let m = measure(eq)
  if m.width > avail.width and m.width > 0pt {
    let ratio = avail.width / m.width
    align(center, scale(x: ratio * 100%, y: ratio * 100%, reflow: true, eq))
  } else {
    align(center, eq)
  }
}))
#let md-alert(title, accent, bg, body) = block(
  width: 100%,
  fill: bg,
  stroke: (left: 3pt + accent),
  inset: (left: 12pt, right: 10pt, y: 8pt),
  radius: (right: 4pt),
  above: 1em,
  below: 1em,
)[
  #text(weight: "bold", fill: accent, size: 0.95em)[#title]
  #v(0.35em, weak: true)
  #body
]
#let md-kbd(body) = box(
  fill: rgb("#f3f4f6"),
  stroke: 0.6pt + rgb("#c8ccd0"),
  inset: (x: 4pt, y: 1.5pt),
  outset: (y: 1.5pt),
  radius: 3pt,
  text(font: ("DejaVu Sans Mono", "Fira Code", "Ubuntu Mono"), size: 0.85em, body),
)
#let md-code-inline(body) = box(
  fill: rgb("#ededed"),
  inset: (x: 3pt),
  outset: (y: 3pt),
  radius: 2pt,
  text(font: ("DejaVu Sans Mono", "Fira Code", "Ubuntu Mono"), size: 0.92em, body),
)
#let md-image(path, max-w: none) = box(layout(size => {
  let w = measure(image(path)).width
  let target = if max-w != none { calc.min(max-w, size.width) } else { calc.min(w * 1.3, size.width) }
  image(path, width: target)
}))
"##;

/// Dönüştürülen bir formülün kaynakta nereye yazıldığı.
struct Formula {
    range: std::ops::Range<usize>,
    latex: String,
    block: bool,
}

struct PendingImage {
    url: String,
    title: String,
    alt: String,
}

struct HtmlTag {
    name: &'static str,
    close: &'static str,
}

struct Writer<'a> {
    out: String,
    formulas: Vec<Formula>,
    images: Vec<(String, Vec<u8>)>,
    base: std::path::PathBuf,
    math_prefix: &'a str,
    math_items: &'a [ExtractedMath],
    heading_labels: HashSet<String>,
    /// Kod bloğunun içindeyiz: metin dize gövdesi olarak yazılır.
    in_code: bool,
    /// YAML ön bilgi bloğunun içindeyiz: çıktıya yazılmaz.
    in_metadata: bool,
    /// Açık resim etiketleri yığını (alt metin toplanır, belgeye sızmaz).
    pending_images: Vec<PendingImage>,
    /// Açık satır içi/blok HTML etiket yığını (dengesiz parantezi önler).
    html_stack: Vec<HtmlTag>,
    /// `<style>` veya `<script>` bloğu içindeyiz: atlanır.
    skip_html_tag: Option<&'static str>,
}

impl<'a> Writer<'a> {
    fn push(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn close_all_html(&mut self) {
        while let Some(tag) = self.html_stack.pop() {
            self.out.push_str(tag.close);
        }
    }

    fn math(&mut self, latex: &str, block: bool) {
        let start = self.out.len();
        let pre = crate::mathfix::preprocess_latex(latex);
        let spec = Some(mitex_spec_gen::DEFAULT_SPEC.clone());
        match mitex::convert_math(&pre, spec) {
            Ok(code) => {
                let code = crate::mathfix::modernize(&code);
                let eq = format!(
                    "{{ set text(size: 1.2em); math.equation(block: {block}, eval({}, mode: \"math\", scope: mitex-scope)) }}",
                    string_literal(&code)
                );
                if block {
                    self.out.push_str(&format!("#md-block-math({eq})"));
                } else {
                    self.out.push_str(&format!("#{eq}"));
                }
            }
            Err(_) => self.out.push_str(&math_fallback(latex, block)),
        }
        self.formulas.push(Formula {
            range: start..self.out.len(),
            latex: latex.to_string(),
            block,
        });
    }

    /// Düz metin içindeki matematik yer tutucularını açarak yazar.
    fn push_text_with_math(&mut self, text: &str) {
        for part in md_math::split_placeholders(text, self.math_prefix, self.math_items.len()) {
            match part {
                TextPart::Text(s) => {
                    if !s.is_empty() {
                        self.push(&escape_markup(s));
                    }
                }
                TextPart::Math(idx) => {
                    let item = &self.math_items[idx];
                    if item.block {
                        self.push("\n");
                        self.math(&item.latex, true);
                        self.push("\n");
                    } else {
                        self.math(&item.latex, false);
                    }
                }
            }
        }
    }

    fn emit_image(&mut self, url: &str, alt: &str, title: &str, width_pt: Option<f64>) {
        let lower = url.to_ascii_lowercase();
        let local = !(lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("data:"));
        let clean = url.split(['#', '?']).next().unwrap_or(url);
        let mut path = self.base.join(clean);
        if local && !path.exists() && clean.contains('%') {
            let decoded = percent_decode(clean);
            let candidate = self.base.join(decoded);
            if candidate.exists() {
                path = candidate;
            }
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let supported = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp");
        match (local && supported).then(|| std::fs::read(&path).ok()).flatten() {
            Some(data) => {
                let name = format!("/img/{}.{}", self.images.len(), ext);
                self.images.push((name.clone(), data));
                match width_pt {
                    Some(w) if w > 0.0 => {
                        self.push(&format!("#md-image({}, max-w: {w:.1}pt)", string_literal(&name)));
                    }
                    _ => {
                        self.push(&format!("#md-image({})", string_literal(&name)));
                    }
                }
            }
            None => {
                let label = if !alt.trim().is_empty() {
                    alt.trim()
                } else if !title.trim().is_empty() {
                    title.trim()
                } else {
                    url
                };
                self.push(&format!(
                    "#text(fill: rgb(\"#777777\"))[\\[{}\\]]",
                    escape_markup(label)
                ));
            }
        }
    }

    fn push_link_open(&mut self, dest_url: &str) {
        let trimmed = dest_url.trim();
        if trimmed.is_empty() {
            self.push("#text(fill: rgb(\"#1a5fb4\"))[");
            return;
        }
        if let Some(frag) = trimmed.strip_prefix('#') {
            let slug = slugify(frag);
            if !slug.is_empty() && self.heading_labels.contains(&slug) {
                self.push(&format!("#link(<md-h-{slug}>)["));
                return;
            }
            self.push("#text(fill: rgb(\"#1a5fb4\"))[");
            return;
        }
        if is_safe_typst_url(trimmed) {
            self.push(&format!("#link({})[", string_literal(trimmed)));
        } else {
            self.push("#text(fill: rgb(\"#1a5fb4\"))[");
        }
    }

    /// Ham HTML parçasını (tek bir etiket veya birden çok etiket + metin) işler.
    fn handle_html(&mut self, html: &str) {
        let mut rest = html;
        while !rest.is_empty() {
            // `<style>` veya `<script>` içindeysek kapanış etiketine kadar atla.
            if let Some(skip_tag) = self.skip_html_tag {
                let close_pat = format!("</{skip_tag}");
                let lower = rest.to_ascii_lowercase();
                if let Some(pos) = lower.find(&close_pat) {
                    if let Some(gt) = rest[pos..].find('>') {
                        rest = &rest[pos + gt + 1..];
                        self.skip_html_tag = None;
                        continue;
                    }
                }
                return;
            }

            if let Some(lt) = rest.find('<') {
                if lt > 0 {
                    let before = &rest[..lt];
                    if !before.trim().is_empty() || before.contains(' ') {
                        self.push_text_with_math(before);
                    }
                }
                let from_lt = &rest[lt..];
                // HTML yorumu `<!-- ... -->`
                if from_lt.starts_with("<!--") {
                    if let Some(end) = from_lt.find("-->") {
                        rest = &from_lt[end + 3..];
                        continue;
                    } else {
                        return;
                    }
                }
                // Etiket kapanışı `>` ara (tırnak içi `>` atla).
                let Some(gt) = find_tag_end(from_lt) else {
                    // Gerçek HTML etiketi değil (ör. `x < y`), metin olarak yaz.
                    self.push_text_with_math(from_lt);
                    return;
                };
                let tag_body = &from_lt[1..gt];
                self.process_html_tag(tag_body);
                rest = &from_lt[gt + 1..];
            } else {
                if !rest.trim().is_empty() || rest.contains(' ') {
                    self.push_text_with_math(rest);
                }
                break;
            }
        }
    }

    fn process_html_tag(&mut self, tag_body: &str) {
        let trimmed = tag_body.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
            return;
        }
        let closing = trimmed.starts_with('/');
        let inner = if closing {
            trimmed[1..].trim()
        } else {
            trimmed.trim_end_matches('/').trim()
        };
        let name_end = inner
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(inner.len());
        let name = inner[..name_end].to_ascii_lowercase();
        let attrs = &inner[name_end..];
        let self_closing = trimmed.ends_with('/');

        if closing {
            if let Some(pos) = self.html_stack.iter().rposition(|t| t.name == name) {
                while self.html_stack.len() > pos {
                    if let Some(tag) = self.html_stack.pop() {
                        self.out.push_str(tag.close);
                    }
                }
            }
            return;
        }

        match name.as_str() {
            "style" => {
                if !self_closing {
                    self.skip_html_tag = Some("style");
                }
            }
            "script" => {
                if !self_closing {
                    self.skip_html_tag = Some("script");
                }
            }
            "br" => self.push("#linebreak()"),
            "hr" => self.push("\n#line(length: 100%, stroke: 0.7pt + rgb(\"#c8c8c8\"))\n"),
            "img" => {
                if let Some(src) = html_attr(attrs, "src") {
                    let alt = html_attr(attrs, "alt").unwrap_or_default();
                    let title = html_attr(attrs, "title").unwrap_or_default();
                    let width_pt = html_attr(attrs, "width").and_then(|w| parse_html_width_pt(&w));
                    self.emit_image(&src, &alt, &title, width_pt);
                }
            }
            "sub" if !self_closing => {
                self.push("#sub[");
                self.html_stack.push(HtmlTag { name: "sub", close: "]" });
            }
            "sup" if !self_closing => {
                self.push("#super[");
                self.html_stack.push(HtmlTag { name: "sup", close: "]" });
            }
            "b" | "strong" if !self_closing => {
                let tag_name = if name == "b" { "b" } else { "strong" };
                self.push("#strong[");
                self.html_stack.push(HtmlTag { name: tag_name, close: "]" });
            }
            "i" | "em" if !self_closing => {
                let tag_name = if name == "i" { "i" } else { "em" };
                self.push("#emph[");
                self.html_stack.push(HtmlTag { name: tag_name, close: "]" });
            }
            "u" | "ins" if !self_closing => {
                let tag_name = if name == "u" { "u" } else { "ins" };
                self.push("#underline[");
                self.html_stack.push(HtmlTag { name: tag_name, close: "]" });
            }
            "s" | "del" | "strike" if !self_closing => {
                let tag_name = match name.as_str() {
                    "s" => "s",
                    "del" => "del",
                    _ => "strike",
                };
                self.push("#strike[");
                self.html_stack.push(HtmlTag { name: tag_name, close: "]" });
            }
            "code" if !self_closing => {
                self.push("#md-code-inline[");
                self.html_stack.push(HtmlTag { name: "code", close: "]" });
            }
            "kbd" if !self_closing => {
                self.push("#md-kbd[");
                self.html_stack.push(HtmlTag { name: "kbd", close: "]" });
            }
            "mark" if !self_closing => {
                self.push("#highlight(fill: rgb(\"#fff3a8\"))[");
                self.html_stack.push(HtmlTag { name: "mark", close: "]" });
            }
            "a" if !self_closing => {
                let href = html_attr(attrs, "href").unwrap_or_default();
                self.push_link_open(&href);
                self.html_stack.push(HtmlTag { name: "a", close: "]" });
            }
            "center" if !self_closing => {
                self.push("\n#align(center)[\n");
                self.html_stack.push(HtmlTag { name: "center", close: "\n]\n" });
            }
            "div" | "p" if !self_closing => {
                let align = html_attr(attrs, "align").map(|a| a.to_ascii_lowercase());
                if let Some(a) = align.as_deref() {
                    if matches!(a, "center" | "right" | "left") {
                        let tag_name = if name == "div" { "div" } else { "p" };
                        self.push(&format!("\n#align({a})[\n"));
                        self.html_stack.push(HtmlTag { name: tag_name, close: "\n]\n" });
                    }
                }
            }
            "summary" if !self_closing => {
                self.push("\n#strong[");
                self.html_stack.push(HtmlTag { name: "summary", close: "]\n\n" });
            }
            _ => {}
        }
    }
}

fn find_tag_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate().skip(1) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        } else if b == b'<' {
            return None;
        }
    }
    None
}

fn html_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(name) {
        let start = pos + rel;
        let before_ok = start == 0 || attrs.as_bytes()[start - 1].is_ascii_whitespace();
        let after = start + name.len();
        if before_ok {
            let rest = attrs[after..].trim_start();
            if let Some(val_part) = rest.strip_prefix('=') {
                let val_part = val_part.trim_start();
                if let Some(q) = val_part.as_bytes().first().copied().filter(|&b| b == b'"' || b == b'\'') {
                    if let Some(end) = val_part[1..].find(q as char) {
                        return Some(val_part[1..1 + end].to_string());
                    }
                } else {
                    let end = val_part
                        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                        .unwrap_or(val_part.len());
                    if end > 0 {
                        return Some(val_part[..end].to_string());
                    }
                }
            }
        }
        pos = after;
    }
    None
}

fn parse_html_width_pt(raw: &str) -> Option<f64> {
    let t = raw.trim().to_ascii_lowercase();
    if let Some(pct) = t.strip_suffix('%') {
        let p: f64 = pct.trim().parse().ok()?;
        return Some((PAGE_WIDTH - 116.0) * (p / 100.0));
    }
    let num = t.strip_suffix("px").or_else(|| t.strip_suffix("pt")).unwrap_or(&t).trim();
    let v: f64 = num.parse().ok()?;
    if t.ends_with("pt") {
        Some(v)
    } else {
        // HTML `width="400"` pikseldir: 1px = 0.75pt
        Some(v * 0.75)
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Typst `#link("...")` için güvenli URL mi? (Boş, boşluk içeren veya geçersiz şemalı URL'ler
/// Typst derlemesini düşürebilir.)
fn is_safe_typst_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
}

/// Başlık metninden GitHub tarzı çapa etiketi üretir (ASCII harf/rakam/`-` ile sınırlı ki
/// Typst `<md-h-...>` sözdizimi her zaman geçerli olsun).
fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in text.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if matches!(ch, 'ç' | 'Ç') {
            out.push('c');
            prev_dash = false;
        } else if matches!(ch, 'ğ' | 'Ğ') {
            out.push('g');
            prev_dash = false;
        } else if matches!(ch, 'ı' | 'İ') {
            out.push('i');
            prev_dash = false;
        } else if matches!(ch, 'ö' | 'Ö') {
            out.push('o');
            prev_dash = false;
        } else if matches!(ch, 'ş' | 'Ş') {
            out.push('s');
            prev_dash = false;
        } else if matches!(ch, 'ü' | 'Ü') {
            out.push('u');
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Başlıkların her biri için tekil çapa etiketlerini ön-taramayla hesaplar.
fn collect_heading_slugs(
    events: &[Event<'_>],
    math_prefix: &str,
    math_items: &[ExtractedMath],
) -> (Vec<String>, HashSet<String>) {
    let mut per_heading = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut all = HashSet::new();
    let mut in_heading = false;
    let mut buf = String::new();

    for ev in events {
        match ev {
            Event::Start(Tag::Heading { .. }) => {
                in_heading = true;
                buf.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                in_heading = false;
                let base = slugify(&buf);
                let slug = if base.is_empty() {
                    String::new()
                } else {
                    let c = counts.entry(base.clone()).or_insert(0);
                    let unique = if *c == 0 {
                        base
                    } else {
                        format!("{base}-{}", *c)
                    };
                    *c += 1;
                    all.insert(unique.clone());
                    unique
                };
                per_heading.push(slug);
            }
            Event::Text(t) if in_heading => {
                for part in md_math::split_placeholders(t, math_prefix, math_items.len()) {
                    if let TextPart::Text(s) = part {
                        buf.push_str(s);
                    }
                }
            }
            Event::Code(c) if in_heading => buf.push_str(c),
            Event::SoftBreak | Event::HardBreak if in_heading => buf.push(' '),
            _ => {}
        }
    }

    (per_heading, all)
}

/// Verilen `Tag::List` başlangıç konumunda, bu listenin doğrudan öğelerinden herhangi biri
/// görev kutusu (`- [x]` / `- [ ]`) içeriyor mu?
fn list_has_task_items(events: &[Event<'_>], list_start_idx: usize) -> bool {
    let mut depth = 0usize;
    for ev in &events[list_start_idx + 1..] {
        match ev {
            Event::Start(Tag::List(_)) => depth += 1,
            Event::End(TagEnd::List(_)) => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Event::TaskListMarker(_) if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn math_fallback(latex: &str, block: bool) -> String {
    let delim = if block { "$$" } else { "$" };
    format!(
        "#raw(block: {block}, {})",
        string_literal(&format!("{delim}{latex}{delim}"))
    )
}

/// Markdown'ın göreli yolla bağladığı yerel resimler (dizgede yazıldığı gibi, `#`/`?` kuyruğu atılmış).
/// Bağlantılar, mutlak yollar ve web adresleri dahil edilmez.
pub fn local_images(markdown: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for event in Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_GFM,
    ) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            let url = dest_url.split(['#', '?']).next().unwrap_or("");
            let lower = url.to_ascii_lowercase();
            if url.is_empty()
                || url.starts_with('/')
                || lower.contains("://")
                || lower.starts_with("data:")
            {
                continue;
            }
            if !out.iter().any(|u| u == url) {
                out.push(url.to_string());
            }
        }
    }
    out
}

fn heading_level(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn alert_style(kind: BlockQuoteKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("Note", "#1a5fb4", "#f0f6fc"),
        BlockQuoteKind::Tip => ("Tip", "#1a7f37", "#f0faf3"),
        BlockQuoteKind::Important => ("Important", "#8250df", "#f6f2fc"),
        BlockQuoteKind::Warning => ("Warning", "#9a6700", "#fdf8ec"),
        BlockQuoteKind::Caution => ("Caution", "#cf222e", "#fdf2f2"),
    }
}

/// Markdown metnini Typst kaynağına çevirir. Resimler `base` klasörüne göre çözülür.
pub fn to_typst(
    markdown: &str,
    base: &Path,
    title: &str,
) -> (String, Vec<(String, Vec<u8>)>, Vec<(std::ops::Range<usize>, String, bool)>) {
    let extracted = md_math::extract(markdown);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;

    let events: Vec<Event<'_>> = Parser::new_ext(&extracted.markdown, options).collect();
    let (heading_slugs, heading_labels) =
        collect_heading_slugs(&events, &extracted.prefix, &extracted.items);
    let mut heading_idx = 0usize;

    let mut w = Writer {
        out: String::with_capacity(markdown.len() * 2),
        formulas: Vec::new(),
        images: Vec::new(),
        base: base.to_path_buf(),
        math_prefix: &extracted.prefix,
        math_items: &extracted.items,
        heading_labels,
        in_code: false,
        in_metadata: false,
        pending_images: Vec::new(),
        html_stack: Vec::new(),
        skip_html_tag: None,
    };
    w.push(&format!("#import {}: mitex-scope\n", string_literal(MITEX_IMPORT)));
    w.push(&format!("#set document(title: {})\n", string_literal(title)));
    w.push(PREAMBLE);
    w.push("\n");

    for (ev_idx, event) in events.iter().enumerate() {
        if w.in_metadata {
            if matches!(event, Event::End(TagEnd::MetadataBlock(_))) {
                w.in_metadata = false;
            }
            continue;
        }

        // Resim alt metni toplanırken belgeye hiçbir şey sızmasın.
        if !w.pending_images.is_empty() {
            match event {
                Event::Start(Tag::Image { dest_url, title, .. }) => {
                    w.pending_images.push(PendingImage {
                        url: dest_url.to_string(),
                        title: title.to_string(),
                        alt: String::new(),
                    });
                }
                Event::End(TagEnd::Image) => {
                    if let Some(img) = w.pending_images.pop() {
                        if let Some(parent) = w.pending_images.last_mut() {
                            parent.alt.push_str(&img.alt);
                        } else {
                            w.emit_image(&img.url, &img.alt, &img.title, None);
                        }
                    }
                }
                Event::Text(t) => {
                    if let Some(img) = w.pending_images.last_mut() {
                        for part in md_math::split_placeholders(t, w.math_prefix, w.math_items.len()) {
                            match part {
                                TextPart::Text(s) => img.alt.push_str(s),
                                TextPart::Math(i) => img.alt.push_str(&w.math_items[i].latex),
                            }
                        }
                    }
                }
                Event::Code(c) => {
                    if let Some(img) = w.pending_images.last_mut() {
                        img.alt.push_str(c);
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some(img) = w.pending_images.last_mut() {
                        img.alt.push(' ');
                    }
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(tag) => match tag {
                Tag::MetadataBlock(_) => {
                    w.in_metadata = true;
                }
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => {
                    w.push(&format!("\n#heading(level: {})[", heading_level(*level)));
                }
                Tag::BlockQuote(kind) => match kind {
                    Some(k) => {
                        let (label, accent, bg) = alert_style(*k);
                        w.push(&format!(
                            "\n#md-alert({}, rgb(\"{accent}\"), rgb(\"{bg}\"))[\n",
                            string_literal(label)
                        ));
                    }
                    None => w.push("\n#quote(block: true)[\n"),
                },
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => {
                            l.split_whitespace().next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    w.push(&format!("\n#raw(block: true, lang: {}, \"", string_literal(&lang)));
                    w.in_code = true;
                }
                Tag::List(start) => match start {
                    Some(n) => w.push(&format!("\n#enum(start: {n}, ")),
                    None => {
                        if list_has_task_items(&events, ev_idx) {
                            w.push("\n#list(marker: none, ");
                        } else {
                            w.push("\n#list(");
                        }
                    }
                },
                Tag::Item => w.push("["),
                Tag::Table(aligns) => {
                    let cols = aligns.len().max(1);
                    let align = aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => "center",
                            Alignment::Right => "right",
                            _ => "left",
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    w.push(&format!("\n#table(columns: {cols}, align: ({align},), "));
                }
                Tag::TableHead => w.push("table.header("),
                Tag::TableRow => {}
                Tag::TableCell => w.push("["),
                Tag::Emphasis => w.push("#emph["),
                Tag::Strong => w.push("#strong["),
                Tag::Strikethrough => w.push("#strike["),
                Tag::Superscript => w.push("#super["),
                Tag::Subscript => w.push("#sub["),
                Tag::Link { dest_url, .. } => {
                    w.push_link_open(dest_url);
                }
                Tag::Image { dest_url, title, .. } => {
                    w.pending_images.push(PendingImage {
                        url: dest_url.to_string(),
                        title: title.to_string(),
                        alt: String::new(),
                    });
                }
                Tag::FootnoteDefinition(label) => {
                    w.push(&format!("\n#text(size: 0.85em)[#super[{}] ", escape_markup(label)));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    w.close_all_html();
                    w.push("\n\n");
                }
                TagEnd::Heading(_) => {
                    w.close_all_html();
                    let slug = heading_slugs.get(heading_idx).map(String::as_str).unwrap_or("");
                    heading_idx += 1;
                    if slug.is_empty() {
                        w.push("]\n");
                    } else {
                        w.push(&format!("] <md-h-{slug}>\n"));
                    }
                }
                TagEnd::BlockQuote(_) => {
                    w.close_all_html();
                    w.push("\n]\n");
                }
                TagEnd::CodeBlock => {
                    // Kod bloğunun sonundaki satır sonunu at.
                    if w.out.ends_with("\\n") {
                        w.out.truncate(w.out.len() - 2);
                    }
                    w.push("\")\n");
                    w.in_code = false;
                }
                TagEnd::List(_) => w.push(")\n"),
                TagEnd::Item => {
                    w.close_all_html();
                    w.push("], ");
                }
                TagEnd::Table => w.push(")\n"),
                TagEnd::TableHead => w.push("), "),
                TagEnd::TableRow => {}
                TagEnd::TableCell => {
                    w.close_all_html();
                    w.push("], ");
                }
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Superscript
                | TagEnd::Subscript
                | TagEnd::Link => w.push("]"),
                TagEnd::FootnoteDefinition => {
                    w.close_all_html();
                    w.push("]\n\n");
                }
                _ => {}
            },
            Event::Text(text) => {
                if w.in_code {
                    w.push(&string_body(text));
                } else {
                    w.push_text_with_math(text);
                }
            }
            Event::Code(code) => w.push(&format!("#raw({})", string_literal(code))),
            Event::InlineMath(m) => w.math(m, false),
            Event::DisplayMath(m) => {
                w.push("\n");
                w.math(m, true);
                w.push("\n");
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                w.handle_html(html);
            }
            Event::FootnoteReference(label) => {
                w.push(&format!("#super[{}]", escape_markup(label)));
            }
            Event::SoftBreak => w.push(" "),
            Event::HardBreak => w.push("#linebreak()"),
            Event::Rule => w.push("\n#line(length: 100%, stroke: 0.7pt + rgb(\"#c8c8c8\"))\n"),
            Event::TaskListMarker(done) => w.push(if *done { "☑ " } else { "☐ " }),
        }
    }
    w.close_all_html();
    let formulas = w.formulas.into_iter().map(|f| (f.range, f.latex, f.block)).collect();
    (w.out, w.images, formulas)
}

fn string_body(s: &str) -> String {
    let lit = string_literal(s);
    lit[1..lit.len() - 1].to_string()
}

/// Markdown dosyasını tek uzun sayfalık PDF'e dizer.
pub fn convert(path: &Path) -> Result<crate::Converted, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let base = path.parent().unwrap_or(Path::new("."));
    let title = path.file_name().and_then(|n| n.to_str()).unwrap_or("Belge");
    let (source, images, formulas) = to_typst(&text, base, title);
    compile_with_fallback(source, images, formulas)
}

/// Derler; hata veren formülleri ham koda çevirip yeniden dener.
pub(crate) fn compile_with_fallback(
    mut source: String,
    images: Vec<(String, Vec<u8>)>,
    mut formulas: Vec<(std::ops::Range<usize>, String, bool)>,
) -> Result<crate::Converted, String> {
    let mut world = DocWorld::new(source.clone());
    for (name, data) in images {
        world.add_file(&name, data);
    }
    let mut warnings = Vec::new();
    let mut last_errors = String::new();
    let max_attempts = formulas.len().saturating_add(4).max(6);
    for _attempt in 0..max_attempts {
        match world.compile() {
            Ok(doc) => {
                let pdf = crate::world::to_pdf(&doc);
                // Süreç birazdan kapanıyor; dizilmiş belgeyi parça parça boşaltmak boşuna zaman.
                std::mem::forget((doc, world));
                return Ok(crate::Converted { pdf: pdf?, warnings });
            }
            Err(errors) => {
                last_errors = errors.iter().map(|e| e.0.clone()).collect::<Vec<_>>().join("; ");
                let mut bad: Vec<usize> = Vec::new();
                for (_, range) in &errors {
                    if let Some(r) = range {
                        if let Some(i) = formulas
                            .iter()
                            .position(|f| f.0.start <= r.start && r.end <= f.0.end)
                        {
                            bad.push(i);
                        }
                    }
                }
                if bad.is_empty() {
                    // Konum bulunamadıysa formülleri tek tek dene.
                    bad = formulas
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| !formula_compiles(&source[f.0.clone()]))
                        .map(|(i, _)| i)
                        .collect();
                }
                if bad.is_empty() {
                    return Err(errors.into_iter().map(|e| e.0).collect::<Vec<_>>().join("; "));
                }
                bad.sort_unstable();
                bad.dedup();
                // Sondan başa değiştir ki önceki aralıklar kaymasın.
                for &i in bad.iter().rev() {
                    let (range, latex, block) = formulas[i].clone();
                    let replacement = math_fallback(&latex, block);
                    let delta = replacement.len() as isize - range.len() as isize;
                    source.replace_range(range.clone(), &replacement);
                    formulas[i].0 = range.start..range.start + replacement.len();
                    for f in formulas.iter_mut().skip(i + 1) {
                        f.0 = (f.0.start as isize + delta) as usize
                            ..(f.0.end as isize + delta) as usize;
                    }
                    warnings.push(format!("Formül dizilemedi: {latex}"));
                }
                world.set_text(source.clone());
            }
        }
    }
    Err(format!("belge derlenemedi: {last_errors}"))
}

fn formula_compiles(code: &str) -> bool {
    let src = format!(
        "#import {}: mitex-scope\n#let md-block-math(eq) = eq\n{code}\n",
        string_literal(MITEX_IMPORT)
    );
    DocWorld::new(src).compile().is_ok()
}
