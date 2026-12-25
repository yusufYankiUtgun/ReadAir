//! PPTX → Typst: yerel, anında çalışan slayt dizgisi.

mod dom;
mod emit;
mod shapes;
mod styles;
mod theme;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

use rayon::prelude::*;

use dom::Element;
use emit::{effective_font, font_list, resolve_zip_path, PresCtx, Rels, SlideCtx, SlideLayout, SlideMaster};
use shapes::pt;
use styles::{parse_table_styles, LevelStyles, PhTemplate};
use theme::Theme;
use crate::typst_text::string_literal;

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
        for r in root.children_local("Relationship") {
            if let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) {
                let external = r.attr("TargetMode") == Some("External");
                let ty = r.attr("Type").unwrap_or("").to_string();
                rels.insert(id.to_string(), (target.to_string(), external, ty));
            }
        }
    }
    rels
}

/// PPTX dosyasını tek parça Typst kaynağına çevirir; (kaynak, gömülü resimler) döndürür.
pub fn to_typst(path: &Path) -> Result<(String, Vec<(String, Vec<u8>)>), String> {
    let (parts, files) = to_parts(path, |_, part| part)?;
    Ok((parts.concat(), files))
}

type Parts<T> = (Vec<T>, Vec<(String, Vec<u8>)>);

/// Kaynağı parça parça üretir (0: belge ayarları, sonra her slayt) ve her parçaya `done`
/// uygular; slaytlar birbirinden bağımsız olduğu için hepsi aynı anda işlenir.
fn to_parts<T: Send>(path: &Path, done: impl Fn(usize, String) -> T + Sync) -> Result<Parts<T>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("PPTX açılamadı: {e}"))?;

    let pres_root = parse_part(&mut zip, "ppt/presentation.xml").ok_or("ppt/presentation.xml bulunamadı")?;
    let pres_rels = load_rels(&mut zip, "ppt/presentation.xml");
    let core_props = parse_part(&mut zip, "docProps/core.xml");
    let table_styles_root = parse_part(&mut zip, "ppt/tableStyles.xml");

    // Slayt boyutları (varsayılan 4:3 — 720×540 pt)
    let (slide_w, slide_h) = pres_root
        .child_local("sldSz")
        .map(|s| (s.emu("cx").unwrap_or(720.0), s.emu("cy").unwrap_or(540.0)))
        .unwrap_or((720.0, 540.0));

    // Medya, grafik ve diyagram parçalarını yükle.
    let all_names: Vec<String> = zip.file_names().filter_map(|n| n.ok().map(String::from)).collect();
    let mut media: HashMap<String, Vec<u8>> = HashMap::new();
    let mut xml_parts: HashMap<String, Element> = HashMap::new();
    let mut rels_parts: HashMap<String, Rels> = HashMap::new();

    for name in &all_names {
        if name.starts_with("ppt/media/") {
            if let Some(data) = read_part(&mut zip, name) {
                media.insert(name.clone(), data);
            }
        } else if (name.starts_with("ppt/charts/") || name.starts_with("ppt/diagrams/")) && name.ends_with(".xml") {
            if let Some(el) = parse_part(&mut zip, name) {
                xml_parts.insert(name.clone(), el);
                let r = load_rels(&mut zip, name);
                if !r.is_empty() {
                    rels_parts.insert(name.clone(), r);
                }
            }
        }
    }

    // Temalar, asıl slaytlar ve slayt düzenleri (önbellekli)
    let mut themes: HashMap<String, Theme> = HashMap::new();
    let mut masters: HashMap<String, SlideMaster> = HashMap::new();
    let mut layouts: HashMap<String, SlideLayout> = HashMap::new();

    // Sunum düzeyinde varsayılan tema (varsa theme1.xml)
    let default_theme = parse_part(&mut zip, "ppt/theme/theme1.xml")
        .map(|el| Theme::parse(&el))
        .unwrap_or_default();
    let default_text_style = pres_root
        .child_local("defaultTextStyle")
        .map(|e| LevelStyles::parse(e, &default_theme))
        .unwrap_or_default();

    // Slayt listesi sırası (`<p:sldIdLst>`)
    let mut slide_paths: Vec<String> = Vec::new();
    if let Some(sld_lst) = pres_root.child_local("sldIdLst") {
        for sld_id in sld_lst.children_local("sldId") {
            if let Some(rid) = sld_id.attr("r:id").or_else(|| sld_id.attr_local("id")) {
                if let Some((target, false, _)) = pres_rels.get(rid) {
                    slide_paths.push(resolve_zip_path("ppt/presentation.xml", target));
                }
            }
        }
    }
    if slide_paths.is_empty() {
        return Err("sunumda slayt bulunamadı".into());
    }

    let slide_index_by_path: HashMap<String, usize> = slide_paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clone(), i + 1))
        .collect();

    // Her slayt için düzen → asıl slayt → tema zincirini önceden yükle.
    struct LoadedSlide {
        path: String,
        root: Element,
        rels: Rels,
        layout_path: Option<String>,
        theme: Theme,
    }
    let mut slides: Vec<LoadedSlide> = Vec::with_capacity(slide_paths.len());

    // Slaytların XML'i birbirinden bağımsızdır; hepsi aynı anda ayrıştırılır.
    let raw: Vec<Option<Vec<u8>>> = slide_paths.iter().map(|p| read_part(&mut zip, p)).collect();
    let roots: Vec<Option<Element>> = raw.into_par_iter().map(|d| dom::parse(&d?).ok()).collect();

    for (spath, root) in slide_paths.iter().zip(roots) {
        let Some(root) = root else { continue };
        let rels = load_rels(&mut zip, spath);
        let layout_path = rels.values().find_map(|(target, ext, ty)| {
            if !ext && (ty.contains("slideLayout") || target.contains("slideLayout")) {
                Some(resolve_zip_path(spath, target))
            } else {
                None
            }
        });

        let mut slide_theme = default_theme.clone();
        if let Some(lp) = &layout_path {
            if !layouts.contains_key(lp) {
                if let Some(lroot) = parse_part(&mut zip, lp) {
                    let lrels = load_rels(&mut zip, lp);
                    let master_path = lrels
                        .values()
                        .find_map(|(t, ext, ty)| {
                            if !ext && (ty.contains("slideMaster") || t.contains("slideMaster")) {
                                Some(resolve_zip_path(lp, t))
                            } else {
                                None
                            }
                        })
                        .unwrap_or_default();

                    if !master_path.is_empty() && !masters.contains_key(&master_path) {
                        if let Some(mroot) = parse_part(&mut zip, &master_path) {
                            let mrels = load_rels(&mut zip, &master_path);
                            let theme_path = mrels.values().find_map(|(t, ext, ty)| {
                                if !ext && (ty.contains("theme") || t.contains("theme/")) {
                                    Some(resolve_zip_path(&master_path, t))
                                } else {
                                    None
                                }
                            });
                            let mut mtheme = if let Some(tp) = theme_path {
                                if let Some(cached) = themes.get(&tp) {
                                    cached.clone()
                                } else {
                                    let parsed = parse_part(&mut zip, &tp)
                                        .map(|e| Theme::parse(&e))
                                        .unwrap_or_else(|| default_theme.clone());
                                    themes.insert(tp, parsed.clone());
                                    parsed
                                }
                            } else {
                                default_theme.clone()
                            };
                            if let Some(cm) = mroot.child_local("clrMap") {
                                mtheme = mtheme.with_clr_map(cm);
                            }
                            let tx_styles = mroot.child_local("txStyles");
                            let title_style = tx_styles
                                .and_then(|t| t.child_local("titleStyle"))
                                .map(|e| LevelStyles::parse(e, &mtheme))
                                .unwrap_or_default();
                            let body_style = tx_styles
                                .and_then(|t| t.child_local("bodyStyle"))
                                .map(|e| LevelStyles::parse(e, &mtheme))
                                .unwrap_or_default();
                            let other_style = tx_styles
                                .and_then(|t| t.child_local("otherStyle"))
                                .map(|e| LevelStyles::parse(e, &mtheme))
                                .unwrap_or_default();
                            let placeholders = mroot
                                .child_local("cSld")
                                .and_then(|c| c.child_local("spTree"))
                                .map(|tree| {
                                    tree.children_local("sp")
                                        .filter_map(|sp| PhTemplate::from_sp(sp, &mtheme))
                                        .collect()
                                })
                                .unwrap_or_default();
                            masters.insert(
                                master_path.clone(),
                                SlideMaster {
                                    path: master_path.clone(),
                                    root: mroot,
                                    rels: mrels,
                                    theme: mtheme,
                                    title_style,
                                    body_style,
                                    other_style,
                                    placeholders,
                                },
                            );
                        }
                    }

                    let mut ltheme = masters
                        .get(&master_path)
                        .map(|m| m.theme.clone())
                        .unwrap_or_else(|| default_theme.clone());
                    if let Some(ovr) = lroot
                        .child_local("clrMapOvr")
                        .and_then(|o| o.child_local("overrideClrMapping"))
                    {
                        ltheme = ltheme.with_clr_map(ovr);
                    }
                    let placeholders = lroot
                        .child_local("cSld")
                        .and_then(|c| c.child_local("spTree"))
                        .map(|tree| {
                            tree.children_local("sp")
                                .filter_map(|sp| PhTemplate::from_sp(sp, &ltheme))
                                .collect()
                        })
                        .unwrap_or_default();
                    let show_master_sp = lroot.attr_bool("showMasterSp").unwrap_or(true);
                    layouts.insert(
                        lp.clone(),
                        SlideLayout {
                            path: lp.clone(),
                            root: lroot,
                            rels: lrels,
                            master_path,
                            theme: ltheme,
                            placeholders,
                            show_master_sp,
                        },
                    );
                }
            }
            if let Some(lay) = layouts.get(lp) {
                slide_theme = lay.theme.clone();
            }
        }
        if let Some(ovr) = root
            .child_local("clrMapOvr")
            .and_then(|o| o.child_local("overrideClrMapping"))
        {
            slide_theme = slide_theme.with_clr_map(ovr);
        }
        slides.push(LoadedSlide { path: spath.clone(), root, rels, layout_path, theme: slide_theme });
    }

    if slides.is_empty() {
        return Err("geçerli slayt bulunamadı".into());
    }

    let pres = PresCtx {
        slide_w,
        slide_h,
        default_text_style,
        media: &media,
        xml_parts: &xml_parts,
        rels_parts: &rels_parts,
        table_styles_root: table_styles_root.as_ref(),
        slide_index_by_path: &slide_index_by_path,
        used_media: Default::default(),
    };

    let mut src = String::new();
    // Belge üst verileri (`docProps/core.xml`)
    if let Some(core) = &core_props {
        let mut doc_args = Vec::new();
        if let Some(t) = core.child_local("title").map(Element::text).filter(|s| !s.trim().is_empty()) {
            doc_args.push(format!("title: {}", string_literal(t.trim())));
        }
        if let Some(a) = core.child_local("creator").map(Element::text).filter(|s| !s.trim().is_empty()) {
            doc_args.push(format!("author: {}", string_literal(a.trim())));
        }
        if !doc_args.is_empty() {
            let _ = writeln!(src, "#set document({})", doc_args.join(", "));
        }
    }

    let base_font = effective_font(&default_theme.minor_latin, "Liberation Sans");
    let _ = writeln!(
        src,
        "#set page(width: {}, height: {}, margin: 0pt, fill: white)",
        pt(slide_w),
        pt(slide_h),
    );
    let _ = writeln!(
        src,
        "#set text(font: {}, size: 18pt, top-edge: \"ascender\", bottom-edge: \"descender\", hyphenate: false, overhang: false, fill: black)",
        font_list(&base_font, None)
    );
    src.push_str("#set smartquote(enabled: false)\n#set par(spacing: 0pt, justify: false, linebreaks: \"simple\")\n#set block(spacing: 0pt)\n#set table(stroke: none)\n");

    let mut parts = vec![done(0, src)];
    let slide_part = |(idx, sld): (usize, &LoadedSlide)| {
        let mut src = String::with_capacity(16 * 1024);
        if idx > 0 {
            src.push_str("#pagebreak(weak: false)\n");
        }
        let layout = sld.layout_path.as_deref().and_then(|lp| layouts.get(lp));
        let master = layout.and_then(|l| masters.get(&l.master_path));
        let table_styles = pres
            .table_styles_root
            .map(|r| parse_table_styles(r, &sld.theme))
            .unwrap_or_default();

        let mut sctx = SlideCtx {
            pres: &pres,
            theme: &sld.theme,
            master,
            layout,
            part_path: &sld.path,
            rels: &sld.rels,
            slide_num: idx + 1,
            table_styles,
        };
        sctx.emit_slide(&sld.root, &mut src);
        done(idx + 1, src)
    };
    parts.extend(slides.par_iter().enumerate().map(slide_part).collect::<Vec<T>>());

    let files = pres.used_files();
    // XML ağaçlarını düğüm düğüm boşaltmak boşuna zaman; dönüştürücü süreç birazdan kapanıyor.
    std::mem::forget((slides, masters, layouts, xml_parts, pres_root, table_styles_root));
    Ok((parts, files))
}

pub fn convert(path: &Path) -> Result<crate::Converted, String> {
    let (parts, files) = to_parts(path, crate::world::part_source)?;
    let mut world = crate::world::DocWorld::from_parts(parts);
    for (name, data) in files {
        world.add_file(&name, data);
    }
    world.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_pptx(entries: &[(&str, &[u8])]) -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("readair-pptx-test-{}-{id}.pptx", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let mut z = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            z.start_file(*name, opt).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
        path
    }

    #[test]
    fn converts_slides_shapes_tables_bullets_and_math() {
        let pres = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
</Relationships>"#;

        let slide1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="F8F9FA"/></a:solidFill></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="635000" y="381000"/><a:ext cx="10922000" cy="1143000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/>
          <a:p><a:r><a:rPr sz="4000" b="1"/><a:t>Merhaba ReadAir</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Body"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="635000" y="1700000"/><a:ext cx="10000000" cy="3000000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>
          <a:solidFill><a:schemeClr val="accent1"><a:tint val="20000"/></a:schemeClr></a:solidFill>
          <a:ln w="19050"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:ln>
        </p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/>
          <a:p><a:pPr marL="228600" indent="-228600"><a:buAutoNum type="alphaLcPeriod"/></a:pPr>
            <a:r><a:rPr sz="2400"><a:sym typeface="Wingdings"/></a:rPr><a:t>&#xF0E0; i-düğüm</a:t></a:r>
          </a:p>
          <a:p><a:pPr marL="228600" indent="-228600"><a:buAutoNum type="alphaLcPeriod"/></a:pPr>
            <a:r><a:rPr sz="2400"/><a:t>Kolon1&#x9;Kolon2</a:t></a:r>
          </a:p>
          <a:p>
            <m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>
          </a:p>
        </p:txBody>
      </p:sp>
      <p:cxnSp>
        <p:nvCxnSpPr><p:cNvPr id="4" name="Arrow"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr>
        <p:spPr>
          <a:xfrm><a:off x="635000" y="5000000"/><a:ext cx="3810000" cy="0"/></a:xfrm>
          <a:prstGeom prst="line"><a:avLst/></a:prstGeom>
          <a:ln w="25400"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="dash"/><a:tailEnd type="triangle"/></a:ln>
        </p:spPr>
      </p:cxnSp>
    </p:spTree>
  </p:cSld>
</p:sld>"#.as_bytes();

        let slide2 = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="2" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="635000" y="635000"/><a:ext cx="6350000" cy="2540000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
          <a:tbl>
            <a:tblPr firstRow="1" bandRow="1"><a:tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</a:tableStyleId></a:tblPr>
            <a:tblGrid><a:gridCol w="3175000"/><a:gridCol w="3175000"/></a:tblGrid>
            <a:tr h="635000">
              <a:tc gridSpan="2"><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Başlık</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc hMerge="1"><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>
            </a:tr>
            <a:tr h="635000">
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Sol</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Sağ</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
            </a:tr>
          </a:tbl>
        </a:graphicData></a:graphic>
      </p:graphicFrame>
    </p:spTree>
  </p:cSld>
</p:sld>"#.as_bytes();

        let path = make_pptx(&[
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide1),
            ("ppt/slides/slide2.xml", slide2),
        ]);
        let (src, _) = to_typst(&path).expect("to_typst");
        assert!(src.contains("➔ i\\-düğüm"), "Wingdings PUA eşlenmeli, Türkçe harfler bozulmamalı: {src}");
        assert!(src.contains("frac(a, b)"), "OMML kesir dönüşmeli");
        let converted = convert(&path).expect("convert");
        assert!(converted.pdf.starts_with(b"%PDF-"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn color_transforms_tint_shade_and_lum() {
        let xml = br#"<a:srgbClr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" val="4472C4"><a:tint val="50000"/></a:srgbClr>"#;
        let el = dom::parse(xml).unwrap();
        let c = Theme::default().resolve_color_elem(&el, None).unwrap();
        assert_eq!((c.r, c.g, c.b), (162, 185, 226));
    }
}
