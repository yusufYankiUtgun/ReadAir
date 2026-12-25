//! DOCX → Typst: yerel, anında çalışan "print layout" dizgisi.

mod dom;
mod emit;
mod props;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

use dom::Element;
use emit::{font_list, normalize_target, Ctx, Rels, NOTE_NUMBER};
use props::{attr_twip, Styles};

fn read_part(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut data = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut data).ok()?;
    Some(data)
}

fn parse_part(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Element> {
    read_part(zip, name).and_then(|d| dom::parse(&d).ok())
}

fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn load_rels(zip: &mut zip::ZipArchive<std::fs::File>, part: &str) -> Rels {
    let mut rels = Rels::new();
    if let Some(root) = parse_part(zip, &rels_path(part)) {
        for r in root.children_named("Relationship") {
            if let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) {
                let external = r.attr("TargetMode") == Some("External");
                rels.insert(id.to_string(), (target.to_string(), external));
            }
        }
    }
    rels
}

struct Part {
    root: Element,
    rels: Rels,
}

fn load_part(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Part> {
    let root = parse_part(zip, name)?;
    let rels = load_rels(zip, name);
    Some(Part { root, rels })
}

/// DOCX dosyasını Typst kaynağına çevirir; (kaynak, resimler) döndürür.
pub fn to_typst(path: &Path) -> Result<(String, Vec<(String, Vec<u8>)>), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("DOCX açılamadı: {e}"))?;

    let doc = load_part(&mut zip, "word/document.xml").ok_or("word/document.xml bulunamadı")?;
    let styles_el = parse_part(&mut zip, "word/styles.xml");
    let numbering_el = parse_part(&mut zip, "word/numbering.xml");
    let theme_el = parse_part(&mut zip, "word/theme/theme1.xml");
    let settings = parse_part(&mut zip, "word/settings.xml");
    let styles = Styles::load(styles_el.as_ref(), numbering_el.as_ref(), theme_el.as_ref());

    let mut media = HashMap::new();
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| n.starts_with("word/media/"))
        .collect();
    for n in names {
        if let Some(data) = read_part(&mut zip, &n) {
            media.insert(n, data);
        }
    }

    let footnotes = load_part(&mut zip, "word/footnotes.xml");
    let endnotes = load_part(&mut zip, "word/endnotes.xml");

    let body = doc.root.child("w:body").ok_or("belge gövdesi yok")?;
    let sect = body.child("w:sectPr");
    let (mut page_w, mut page_h) = (595.3, 841.9);
    let (mut m_top, mut m_bottom, mut m_left, mut m_right, mut m_header, mut m_footer) = (72.0, 72.0, 72.0, 72.0, 36.0, 36.0);
    let mut title_pg = false;
    let mut header_refs: HashMap<String, String> = HashMap::new();
    let mut footer_refs: HashMap<String, String> = HashMap::new();
    if let Some(s) = sect {
        if let Some(sz) = s.child("w:pgSz") {
            page_w = attr_twip(sz, "w:w").unwrap_or(page_w);
            page_h = attr_twip(sz, "w:h").unwrap_or(page_h);
        }
        if let Some(m) = s.child("w:pgMar") {
            m_top = attr_twip(m, "w:top").unwrap_or(m_top).abs();
            m_bottom = attr_twip(m, "w:bottom").unwrap_or(m_bottom).abs();
            m_left = attr_twip(m, "w:left").unwrap_or(m_left);
            m_right = attr_twip(m, "w:right").unwrap_or(m_right);
            m_header = attr_twip(m, "w:header").unwrap_or(m_header);
            m_footer = attr_twip(m, "w:footer").unwrap_or(m_footer);
        }
        title_pg = s.child("w:titlePg").map(|t| t.on()).unwrap_or(false);
        for h in s.children_named("w:headerReference") {
            if let (Some(t), Some(id)) = (h.attr("w:type"), h.attr("r:id")) {
                header_refs.insert(t.to_string(), id.to_string());
            }
        }
        for f in s.children_named("w:footerReference") {
            if let (Some(t), Some(id)) = (f.attr("w:type"), f.attr("r:id")) {
                footer_refs.insert(t.to_string(), id.to_string());
            }
        }
    }
    let even_odd = settings.as_ref().and_then(|s| s.child("w:evenAndOddHeaders")).map(|e| e.on()).unwrap_or(false);
    let hyphenate = settings.as_ref().and_then(|s| s.child("w:autoHyphenation")).map(|e| e.on()).unwrap_or(false);
    let default_tab = settings
        .as_ref()
        .and_then(|s| s.child("w:defaultTabStop"))
        .and_then(|t| t.val())
        .and_then(props::twip)
        .unwrap_or(36.0);

    // Üst/alt bilgi parçaları
    let mut hf_parts: HashMap<String, Part> = HashMap::new();
    for id in header_refs.values().chain(footer_refs.values()) {
        if let Some((target, _)) = doc.rels.get(id) {
            let name = normalize_target(target);
            if let Some(p) = load_part(&mut zip, &name) {
                hf_parts.insert(id.clone(), p);
            }
        }
    }

    // Tek bağlam: resim kaydı ve numaralandırma sayaçları tüm parçalarda ortak;
    // her parçada yalnızca ilişki tablosu değişir.
    let default_run = styles.resolve_para(&props::ParaProps::default(), None).run;
    let default_font = emit::effective_font(&styles.font_name(&default_run), "Liberation Sans");
    let mut ctx = Ctx::new(&styles, &media, &doc.rels);
    ctx.doc_font = default_font.clone();
    ctx.hyphenate = hyphenate;
    ctx.default_tab = default_tab;
    ctx.collapse_spacing = !settings
        .as_ref()
        .and_then(|s| s.child("w:compat"))
        .and_then(|c| c.child("w:doNotUseHTMLParagraphAutoSpacing"))
        .map(|e| e.on())
        .unwrap_or(false);
    ctx.page = emit::PageGeom { width: page_w, height: page_h, left: m_left, right: m_right, top: m_top, bottom: m_bottom };
    if let Some(n) = &footnotes {
        for note in n.root.children_named("w:footnote") {
            if let (Some(id), None) = (note.attr("w:id"), note.attr("w:type")) {
                ctx.footnotes.insert(id.to_string(), note);
            }
        }
    }
    if let Some(n) = &endnotes {
        for note in n.root.children_named("w:endnote") {
            if let (Some(id), None) = (note.attr("w:id"), note.attr("w:type")) {
                ctx.endnotes.insert(id.to_string(), note);
            }
        }
    }

    // Gövde
    let mut body_src = String::new();
    ctx.blocks(body, &mut body_src, None);

    // Sonnotlar (belgenin sonunda, gövdedeki sırayla)
    let mut notes_src = String::new();
    if let Some(en) = endnotes.as_ref().filter(|_| !ctx.endnote_order.is_empty()) {
        ctx.rels = &en.rels;
        let order = ctx.endnote_order.clone();
        for note in en.root.children_named("w:endnote") {
            let Some(id) = note.attr("w:id") else { continue };
            if let Some(i) = order.iter().position(|x| x == id) {
                NOTE_NUMBER.with(|c| c.set(Some(i + 1)));
                ctx.blocks(note, &mut notes_src, None);
            }
        }
        NOTE_NUMBER.with(|c| c.set(None));
    }

    // Üst/alt bilgiler
    let mut hf_src: HashMap<String, String> = HashMap::new();
    ctx.depth = 1;
    for (id, part) in &hf_parts {
        ctx.rels = &part.rels;
        let mut s = String::new();
        ctx.blocks(&part.root, &mut s, None);
        hf_src.insert(id.clone(), s);
    }
    let files = std::mem::take(&mut ctx.files);
    let pick = |refs: &HashMap<String, String>, kind: &str| -> Option<String> {
        refs.get(kind).and_then(|id| hf_src.get(id)).cloned()
    };
    // Üst/alt bilgi içerikleri değişken olarak: hem ölçülür hem sayfaya konur.
    let mut hf_vars = String::new();
    let mut hf_var = |refs: &HashMap<String, String>, prefix: &str| {
        let default = pick(refs, "default").unwrap_or_default();
        let first = if title_pg { pick(refs, "first").unwrap_or_default() } else { default.clone() };
        let even = if even_odd { pick(refs, "even").unwrap_or_else(|| default.clone()) } else { default.clone() };
        for (k, c) in [("first", first), ("even", even), ("default", default)] {
            let _ = writeln!(hf_vars, "#let {prefix}-{k} = [{c}]");
        }
    };
    hf_var(&header_refs, "hdr");
    hf_var(&footer_refs, "ftr");
    // Word: üst bilgi üst kenar boşluğuna sığmazsa gövde üst bilginin altından başlar
    // (alt bilgide de aynısı). `mt`/`mb` ölçülen yükseklikle büyüyen kenar boşluklarıdır.
    let hf = |prefix: &str, header: bool| -> String {
        let (height, inset, align) = if header { ("mt", format!("(top: {m_header:.2}pt)"), "top") } else { ("mb", format!("(bottom: {m_footer:.2}pt)"), "bottom") };
        let wrap = |k: &str| format!("block(width: 100%, height: {height}, inset: {inset})[#align({align})[#{prefix}-{k}]]");
        format!(
            "context {{ let p = here().page(); if p == 1 {{ {} }} else if calc.even(p) {{ {} }} else {{ {} }} }}",
            wrap("first"),
            wrap("even"),
            wrap("default")
        )
    };

    let lang = "en";

    let mut src = String::with_capacity(body_src.len() + notes_src.len() + 4096);
    // Ölçüm metin stillerinden sonra yapılmalı: sayfa ayarı aşağıdaki gösterim kuralında.
    let page_rule = format!(
        "#show: doc => context {{ let hh(..xs) = xs.pos().map(x => measure(block(width: {text_w:.2}pt, x)).height).fold(0pt, calc.max); let edge(m, h) = if h > 0pt {{ m + h }} else {{ 0pt }}; let mt = calc.max({m_top:.2}pt, edge({m_header:.2}pt, hh(hdr-first, hdr-even, hdr-default))); let mb = calc.max({m_bottom:.2}pt, edge({m_footer:.2}pt, hh(ftr-first, ftr-even, ftr-default))); set page(width: {page_w:.2}pt, height: {page_h:.2}pt, margin: (top: mt, bottom: mb, left: {m_left:.2}pt, right: {m_right:.2}pt), header-ascent: 0pt, footer-descent: 0pt, header: {}, footer: {}, fill: white); doc }}\n",
        hf("hdr", true),
        hf("ftr", false),
        text_w = page_w - m_left - m_right,
    );
    src.push_str(&hf_vars);
    let _ = writeln!(
        src,
        "#set text(font: {}, size: {:.2}pt, top-edge: \"ascender\", bottom-edge: \"descender\", lang: \"{lang}\", hyphenate: false, overhang: false, fill: black)",
        font_list(&default_font),
        default_run.size.unwrap_or(11.0),
    );
    // Word gibi: satırlar açgözlü (ilk sığan yerden) kırılır, noktalama kenar boşluğuna taşmaz.
    src.push_str("#set par(spacing: 0pt, justify: false, linebreaks: \"simple\")\n#set block(spacing: 0pt)\n#set table(stroke: none)\n#set footnote.entry(separator: line(length: 30%, stroke: 0.5pt))\n");
    src.push_str(&page_rule);
    src.push_str(&body_src);
    if !notes_src.is_empty() {
        src.push_str("\n#v(12pt)\n#line(length: 30%, stroke: 0.5pt)\n#v(4pt)\n");
        src.push_str(&notes_src);
    }
    Ok((src, files))
}

pub fn convert(path: &Path) -> Result<crate::Converted, String> {
    let (source, files) = to_typst(path)?;
    let mut world = crate::world::DocWorld::new(source);
    for (name, data) in files {
        world.add_file(&name, data);
    }
    world.finish()
}
