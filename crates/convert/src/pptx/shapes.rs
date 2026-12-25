//! DrawingML şekil geometrileri (`prstGeom`, `custGeom`), bağlayıcı çizgiler ve ok uçları → Typst.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::fmt::Write as _;

use super::dom::Element;
use super::styles::Xfrm;
use super::theme::{ArrowEnd, Fill, LineStyle};

pub fn pt(v: f32) -> String {
    format!("{v:.2}pt")
}

/// Şeklin ayar değerlerini (`a:avLst/a:gd`) okur (`"adj" -> 16667.0` gibi).
pub fn parse_adjusts(prst_geom: &Element) -> HashMap<String, f32> {
    let mut map = HashMap::new();
    if let Some(av) = prst_geom.child_local("avLst") {
        for gd in av.children_local("gd") {
            let (Some(name), Some(fmla)) = (gd.attr("name"), gd.attr("fmla")) else { continue };
            if let Some(rest) = fmla.strip_prefix("val ") {
                if let Ok(v) = rest.trim().parse::<f32>() {
                    map.insert(name.to_string(), v);
                }
            }
        }
    }
    map
}

/// Çizgi / bağlayıcı şeklini (`prst="line"`, `straightConnector1`, `bentConnector*`, `curvedConnector*`) çizer.
/// Döndürme ve ters çevirme doğrudan uç noktalara uygulanır; ok uçları vektör poligon olarak eklenir.
pub fn emit_connector(
    xfrm: Xfrm,
    prst: &str,
    adjusts: &HashMap<String, f32>,
    line: &LineStyle,
    out: &mut String,
) {
    let Some(stroke) = line.to_typst() else { return };
    let color = line.fill.to_typst().unwrap_or_else(|| "black".into());

    // Şekil-yerel koordinatlarda kırık çizgi noktaları
    let mut pts: Vec<(f32, f32)> = match prst {
        "bentConnector2" => vec![(0.0, 0.0), (xfrm.w, 0.0), (xfrm.w, xfrm.h)],
        "bentConnector3" => {
            let adj = adjusts.get("adj1").copied().unwrap_or(50000.0) / 100000.0;
            let mx = xfrm.w * adj;
            vec![(0.0, 0.0), (mx, 0.0), (mx, xfrm.h), (xfrm.w, xfrm.h)]
        }
        "bentConnector4" | "bentConnector5" => {
            let a1 = adjusts.get("adj1").copied().unwrap_or(50000.0) / 100000.0;
            let a2 = adjusts.get("adj2").copied().unwrap_or(50000.0) / 100000.0;
            vec![
                (0.0, 0.0),
                (xfrm.w * a1, 0.0),
                (xfrm.w * a1, xfrm.h * a2),
                (xfrm.w, xfrm.h * a2),
                (xfrm.w, xfrm.h),
            ]
        }
        _ => vec![(0.0, 0.0), (xfrm.w, xfrm.h)],
    };

    // Ters çevirme ve slayt koordinatına taşıma + merkez etrafında döndürme
    let cx = xfrm.x + xfrm.w * 0.5;
    let cy = xfrm.y + xfrm.h * 0.5;
    let rad = xfrm.rot.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    for p in &mut pts {
        if xfrm.flip_h {
            p.0 = xfrm.w - p.0;
        }
        if xfrm.flip_v {
            p.1 = xfrm.h - p.1;
        }
        let mut sx = xfrm.x + p.0;
        let mut sy = xfrm.y + p.1;
        if xfrm.rot.abs() > 0.01 {
            let dx = sx - cx;
            let dy = sy - cy;
            sx = cx + dx * cos - dy * sin;
            sy = cy + dx * sin + dy * cos;
        }
        *p = (sx, sy);
    }

    if pts.len() < 2 {
        return;
    }

    // Ok ucu varsa çizgi ucunu ok ucu kadar kısalt ki küt çizgi ucu üçgenin ucundan taşmasın.
    let mut draw_pts = pts.clone();
    if let Some(head) = line.head.as_ref().filter(|a| a.is_active()) {
        let (_, len) = head.dims(line.width);
        let dx = draw_pts[1].0 - draw_pts[0].0;
        let dy = draw_pts[1].1 - draw_pts[0].1;
        let d = (dx * dx + dy * dy).sqrt();
        if d > len * 0.7 {
            let trim = len * 0.55;
            draw_pts[0].0 += dx / d * trim;
            draw_pts[0].1 += dy / d * trim;
        }
    }
    if let Some(tail) = line.tail.as_ref().filter(|a| a.is_active()) {
        let n = draw_pts.len();
        let (_, len) = tail.dims(line.width);
        let dx = draw_pts[n - 1].0 - draw_pts[n - 2].0;
        let dy = draw_pts[n - 1].1 - draw_pts[n - 2].1;
        let d = (dx * dx + dy * dy).sqrt();
        if d > len * 0.7 {
            let trim = len * 0.55;
            draw_pts[n - 1].0 -= dx / d * trim;
            draw_pts[n - 1].1 -= dy / d * trim;
        }
    }

    if draw_pts.len() == 2 && !prst.starts_with("curvedConnector") {
        let (x0, y0) = draw_pts[0];
        let (x1, y1) = draw_pts[1];
        let _ = writeln!(
            out,
            "#place(top + left, line(start: ({}, {}), end: ({}, {}), stroke: {stroke}))",
            pt(x0), pt(y0), pt(x1), pt(y1)
        );
    } else if prst.starts_with("curvedConnector") && draw_pts.len() == 2 {
        let (x0, y0) = draw_pts[0];
        let (x1, y1) = draw_pts[1];
        let mx = (x0 + x1) * 0.5;
        let _ = writeln!(
            out,
            "#place(top + left, curve(stroke: {stroke}, curve.move(({}, {})), curve.cubic(({}, {}), ({}, {}), ({}, {}))))",
            pt(x0), pt(y0), pt(mx), pt(y0), pt(mx), pt(y1), pt(x1), pt(y1)
        );
    } else {
        let mut segs = format!("curve.move(({}, {}))", pt(draw_pts[0].0), pt(draw_pts[0].1));
        for &(px, py) in &draw_pts[1..] {
            let _ = write!(segs, ", curve.line(({}, {}))", pt(px), pt(py));
        }
        let _ = writeln!(out, "#place(top + left, curve(stroke: {stroke}, {segs}))");
    }

    // Ok uçları (orijinal uç noktalara göre)
    if let Some(head) = line.head.as_ref().filter(|a| a.is_active()) {
        emit_arrow_head(pts[0], (pts[0].0 - pts[1].0, pts[0].1 - pts[1].1), head, line.width, &color, out);
    }
    if let Some(tail) = line.tail.as_ref().filter(|a| a.is_active()) {
        let n = pts.len();
        emit_arrow_head(pts[n - 1], (pts[n - 1].0 - pts[n - 2].0, pts[n - 1].1 - pts[n - 2].1), tail, line.width, &color, out);
    }
}

fn emit_arrow_head(
    tip: (f32, f32),
    dir: (f32, f32),
    end: &ArrowEnd,
    stroke_w: f32,
    color: &str,
    out: &mut String,
) {
    let d = (dir.0 * dir.0 + dir.1 * dir.1).sqrt();
    if d < 1e-4 {
        return;
    }
    let (ux, uy) = (dir.0 / d, dir.1 / d);
    let (px, py) = (-uy, ux);
    let (aw, al) = end.dims(stroke_w);
    let hw = aw * 0.5;
    let bx = tip.0 - ux * al;
    let by = tip.1 - uy * al;
    match end.kind.as_str() {
        "oval" => {
            let r = aw.max(al) * 0.4;
            let _ = writeln!(
                out,
                "#place(top + left, dx: {}, dy: {}, ellipse(width: {}, height: {}, fill: {color}))",
                pt(tip.0 - r), pt(tip.1 - r), pt(r * 2.0), pt(r * 2.0)
            );
        }
        "diamond" => {
            let mx = tip.0 - ux * (al * 0.5);
            let my = tip.1 - uy * (al * 0.5);
            let _ = writeln!(
                out,
                "#place(top + left, polygon(fill: {color}, ({}, {}), ({}, {}), ({}, {}), ({}, {})))",
                pt(tip.0), pt(tip.1),
                pt(mx + px * hw), pt(my + py * hw),
                pt(bx), pt(by),
                pt(mx - px * hw), pt(my - py * hw),
            );
        }
        "arrow" => {
            // Açık V ok
            let _ = writeln!(
                out,
                "#place(top + left, curve(stroke: (paint: {color}, thickness: {}, cap: \"round\"), curve.move(({}, {})), curve.line(({}, {})), curve.line(({}, {}))))",
                pt(stroke_w.max(0.75)),
                pt(bx + px * hw), pt(by + py * hw),
                pt(tip.0), pt(tip.1),
                pt(bx - px * hw), pt(by - py * hw),
            );
        }
        "stealth" => {
            let ix = tip.0 - ux * (al * 0.72);
            let iy = tip.1 - uy * (al * 0.72);
            let _ = writeln!(
                out,
                "#place(top + left, polygon(fill: {color}, ({}, {}), ({}, {}), ({}, {}), ({}, {})))",
                pt(tip.0), pt(tip.1),
                pt(bx + px * hw), pt(by + py * hw),
                pt(ix), pt(iy),
                pt(bx - px * hw), pt(by - py * hw),
            );
        }
        _ => {
            // triangle (varsayılan)
            let _ = writeln!(
                out,
                "#place(top + left, polygon(fill: {color}, ({}, {}), ({}, {}), ({}, {})))",
                pt(tip.0), pt(tip.1),
                pt(bx + px * hw), pt(by + py * hw),
                pt(bx - px * hw), pt(by - py * hw),
            );
        }
    }
}

/// Dolu/çizgili şekil geometrisini yerel `(0..w, 0..h)` kutusu içinde Typst ifadesi olarak üretir.
pub fn shape_graphic(
    w: f32,
    h: f32,
    prst: Option<&str>,
    adjusts: &HashMap<String, f32>,
    cust_geom: Option<&Element>,
    fill: &Fill,
    line: &LineStyle,
    flip_h: bool,
    flip_v: bool,
) -> Option<String> {
    let fill_arg = fill.to_typst();
    let stroke_arg = line.to_typst();
    if fill_arg.is_none() && stroke_arg.is_none() {
        return None;
    }

    let mut style = Vec::new();
    if let Some(f) = &fill_arg {
        style.push(format!("fill: {f}"));
    }
    if let Some(s) = &stroke_arg {
        style.push(format!("stroke: {s}"));
    }
    let style_str = style.join(", ");

    if let Some(cg) = cust_geom {
        if let Some(code) = emit_custom_geom(w, h, cg, &style_str, flip_h, flip_v) {
            return Some(code);
        }
    }

    let prst = prst.unwrap_or("rect");
    let min_d = w.min(h);
    let adj = |k: &str, def: f32| adjusts.get(k).copied().unwrap_or(def) / 100000.0;

    let poly = |pts: &[(f32, f32)]| -> String {
        let mut s = format!("polygon({style_str}");
        for &(mut px, mut py) in pts {
            if flip_h { px = w - px; }
            if flip_v { py = h - py; }
            let _ = write!(s, ", ({}, {})", pt(px), pt(py));
        }
        s.push(')');
        s
    };

    let code = match prst {
        "rect" | "flowChartProcess" | "textBox" => {
            format!("rect(width: {}, height: {}, {style_str})", pt(w), pt(h))
        }
        "roundRect" | "flowChartAlternateProcess" => {
            let r = (min_d * adj("adj", 16667.0).clamp(0.0, 0.5)).max(0.0);
            format!("rect(width: {}, height: {}, radius: {}, {style_str})", pt(w), pt(h), pt(r))
        }
        "round1Rect" => {
            let r = min_d * adj("adj", 16667.0).clamp(0.0, 0.5);
            format!("rect(width: {}, height: {}, radius: (top-right: {}), {style_str})", pt(w), pt(h), pt(r))
        }
        "round2SameRect" => {
            let r1 = min_d * adj("adj1", 16667.0).clamp(0.0, 0.5);
            let r2 = min_d * adj("adj2", 0.0).clamp(0.0, 0.5);
            format!(
                "rect(width: {}, height: {}, radius: (top-left: {}, top-right: {}, bottom-left: {}, bottom-right: {}), {style_str})",
                pt(w), pt(h), pt(r1), pt(r1), pt(r2), pt(r2)
            )
        }
        "round2DiagRect" => {
            let r1 = min_d * adj("adj1", 16667.0).clamp(0.0, 0.5);
            let r2 = min_d * adj("adj2", 0.0).clamp(0.0, 0.5);
            format!(
                "rect(width: {}, height: {}, radius: (top-left: {}, bottom-right: {}, top-right: {}, bottom-left: {}), {style_str})",
                pt(w), pt(h), pt(r1), pt(r1), pt(r2), pt(r2)
            )
        }
        "ellipse" | "flowChartConnector" | "flowChartTerminator" => {
            if prst == "flowChartTerminator" {
                let r = min_d * 0.5;
                format!("rect(width: {}, height: {}, radius: {}, {style_str})", pt(w), pt(h), pt(r))
            } else {
                format!("ellipse(width: {}, height: {}, {style_str})", pt(w), pt(h))
            }
        }
        "triangle" | "flowChartExtract" => {
            let a = adj("adj", 50000.0).clamp(0.0, 1.0);
            poly(&[(w * a, 0.0), (w, h), (0.0, h)])
        }
        "rtTriangle" => poly(&[(0.0, 0.0), (w, h), (0.0, h)]),
        "diamond" | "flowChartDecision" => poly(&[(w * 0.5, 0.0), (w, h * 0.5), (w * 0.5, h), (0.0, h * 0.5)]),
        "parallelogram" | "flowChartInputOutput" => {
            let dx = (min_d * adj("adj", 25000.0)).clamp(0.0, w * 0.48);
            poly(&[(dx, 0.0), (w, 0.0), (w - dx, h), (0.0, h)])
        }
        "trapezoid" | "flowChartManualOperation" => {
            let dx = (min_d * adj("adj", 25000.0)).clamp(0.0, w * 0.45);
            poly(&[(dx, 0.0), (w - dx, 0.0), (w, h), (0.0, h)])
        }
        "pentagon" => regular_polygon(w, h, 5, -PI * 0.5, &style_str, flip_h, flip_v),
        "hexagon" | "flowChartPreparation" => {
            let dx = (min_d * adj("adj", 25000.0)).clamp(0.0, w * 0.48);
            poly(&[(dx, 0.0), (w - dx, 0.0), (w, h * 0.5), (w - dx, h), (dx, h), (0.0, h * 0.5)])
        }
        "heptagon" => regular_polygon(w, h, 7, -PI * 0.5, &style_str, flip_h, flip_v),
        "octagon" => {
            let d = (min_d * adj("adj", 29289.0)).clamp(0.0, min_d * 0.48);
            poly(&[(d, 0.0), (w - d, 0.0), (w, d), (w, h - d), (w - d, h), (d, h), (0.0, h - d), (0.0, d)])
        }
        "decagon" => regular_polygon(w, h, 10, -PI * 0.5, &style_str, flip_h, flip_v),
        "dodecagon" => regular_polygon(w, h, 12, -PI * 0.5, &style_str, flip_h, flip_v),
        "homePlate" => {
            let tip = (min_d * adj("adj", 50000.0)).min(w);
            poly(&[(0.0, 0.0), (w - tip, 0.0), (w, h * 0.5), (w - tip, h), (0.0, h)])
        }
        "chevron" => {
            let tip = (min_d * adj("adj", 50000.0)).min(w * 0.8);
            poly(&[(0.0, 0.0), (w - tip, 0.0), (w, h * 0.5), (w - tip, h), (0.0, h), (tip, h * 0.5)])
        }
        "rightArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(w);
            let sy = h * (1.0 - a1) * 0.5;
            poly(&[(0.0, sy), (w - hl, sy), (w - hl, 0.0), (w, h * 0.5), (w - hl, h), (w - hl, h - sy), (0.0, h - sy)])
        }
        "leftArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(w);
            let sy = h * (1.0 - a1) * 0.5;
            poly(&[(w, sy), (hl, sy), (hl, 0.0), (0.0, h * 0.5), (hl, h), (hl, h - sy), (w, h - sy)])
        }
        "downArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(h);
            let sx = w * (1.0 - a1) * 0.5;
            poly(&[(sx, 0.0), (w - sx, 0.0), (w - sx, h - hl), (w, h - hl), (w * 0.5, h), (0.0, h - hl), (sx, h - hl)])
        }
        "upArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(h);
            let sx = w * (1.0 - a1) * 0.5;
            poly(&[(sx, h), (w - sx, h), (w - sx, hl), (w, hl), (w * 0.5, 0.0), (0.0, hl), (sx, hl)])
        }
        "leftRightArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(w * 0.45);
            let sy = h * (1.0 - a1) * 0.5;
            poly(&[
                (0.0, h * 0.5), (hl, 0.0), (hl, sy), (w - hl, sy), (w - hl, 0.0),
                (w, h * 0.5), (w - hl, h), (w - hl, h - sy), (hl, h - sy), (hl, h),
            ])
        }
        "upDownArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(h * 0.45);
            let sx = w * (1.0 - a1) * 0.5;
            poly(&[
                (w * 0.5, 0.0), (w, hl), (w - sx, hl), (w - sx, h - hl), (w, h - hl),
                (w * 0.5, h), (0.0, h - hl), (sx, h - hl), (sx, hl), (0.0, hl),
            ])
        }
        "notchedRightArrow" => {
            let a1 = adj("adj1", 50000.0).clamp(0.0, 1.0);
            let hl = (min_d * adj("adj2", 50000.0)).min(w * 0.8);
            let sy = h * (1.0 - a1) * 0.5;
            let notch = (h * a1 * 0.45).min(w - hl);
            poly(&[
                (0.0, sy), (w - hl, sy), (w - hl, 0.0), (w, h * 0.5),
                (w - hl, h), (w - hl, h - sy), (0.0, h - sy), (notch, h * 0.5),
            ])
        }
        "plus" | "mathPlus" => {
            let t = min_d * adj("adj", 25000.0).clamp(0.05, 0.45);
            let x0 = (w - t) * 0.5;
            let x1 = (w + t) * 0.5;
            let y0 = (h - t) * 0.5;
            let y1 = (h + t) * 0.5;
            poly(&[
                (x0, 0.0), (x1, 0.0), (x1, y0), (w, y0), (w, y1), (x1, y1),
                (x1, h), (x0, h), (x0, y1), (0.0, y1), (0.0, y0), (x0, y0),
            ])
        }
        "star4" => star_polygon(w, h, 4, 0.35, &style_str, flip_h, flip_v),
        "star5" => star_polygon(w, h, 5, 0.382, &style_str, flip_h, flip_v),
        "star6" => star_polygon(w, h, 6, 0.5, &style_str, flip_h, flip_v),
        "star8" => star_polygon(w, h, 8, 0.45, &style_str, flip_h, flip_v),
        "snip1Rect" => {
            let d = min_d * adj("adj", 16667.0).clamp(0.0, 0.5);
            poly(&[(0.0, 0.0), (w - d, 0.0), (w, d), (w, h), (0.0, h)])
        }
        "snip2SameRect" => {
            let d = min_d * adj("adj1", 16667.0).clamp(0.0, 0.5);
            poly(&[(d, 0.0), (w - d, 0.0), (w, d), (w, h), (0.0, h), (0.0, d)])
        }
        "leftBracket" => {
            let r = (w * 0.5).min(h * 0.15);
            format!(
                "curve(stroke: {}, curve.move(({}, 0pt)), curve.line(({}, 0pt)), curve.line(({}, {})), curve.line(({}, {})))",
                stroke_arg.as_deref().unwrap_or("0.75pt"),
                pt(w), pt(r), pt(r), pt(h), pt(w), pt(h)
            )
        }
        "rightBracket" => {
            let r = (w * 0.5).min(h * 0.15);
            format!(
                "curve(stroke: {}, curve.move((0pt, 0pt)), curve.line(({}, 0pt)), curve.line(({}, {})), curve.line((0pt, {})))",
                stroke_arg.as_deref().unwrap_or("0.75pt"),
                pt(w - r), pt(w - r), pt(h), pt(h)
            )
        }
        "leftBrace" => {
            let s = stroke_arg.as_deref().unwrap_or("0.75pt");
            let mx = w * 0.5;
            format!(
                "curve(stroke: {s}, curve.move(({}, 0pt)), curve.quad(({}, 0pt), ({}, {})), curve.line(({}, {})), curve.quad(({}, {}), (0pt, {})), curve.quad(({}, {}), ({}, {})), curve.line(({}, {})), curve.quad(({}, {}), ({}, {})))",
                pt(w), pt(mx), pt(mx), pt(h * 0.12),
                pt(mx), pt(h * 0.42),
                pt(mx), pt(h * 0.5), pt(h * 0.5),
                pt(mx), pt(h * 0.5), pt(mx), pt(h * 0.58),
                pt(mx), pt(h * 0.88),
                pt(mx), pt(h), pt(w), pt(h)
            )
        }
        "rightBrace" => {
            let s = stroke_arg.as_deref().unwrap_or("0.75pt");
            let mx = w * 0.5;
            format!(
                "curve(stroke: {s}, curve.move((0pt, 0pt)), curve.quad(({}, 0pt), ({}, {})), curve.line(({}, {})), curve.quad(({}, {}), ({}, {})), curve.quad(({}, {}), ({}, {})), curve.line(({}, {})), curve.quad(({}, {}), (0pt, {})))",
                pt(mx), pt(mx), pt(h * 0.12),
                pt(mx), pt(h * 0.42),
                pt(mx), pt(h * 0.5), pt(w), pt(h * 0.5),
                pt(mx), pt(h * 0.5), pt(mx), pt(h * 0.58),
                pt(mx), pt(h * 0.88),
                pt(mx), pt(h), pt(h)
            )
        }
        // Bilinmeyen hazır geometriler: düzgün dikdörtgen yedek.
        _ => format!("rect(width: {}, height: {}, {style_str})", pt(w), pt(h)),
    };
    Some(code)
}

fn regular_polygon(w: f32, h: f32, n: usize, start_rad: f32, style: &str, flip_h: bool, flip_v: bool) -> String {
    let mut s = format!("polygon({style}");
    let (rx, ry) = (w * 0.5, h * 0.5);
    for i in 0..n {
        let ang = start_rad + 2.0 * PI * (i as f32) / (n as f32);
        let mut px = rx + rx * ang.cos();
        let mut py = ry + ry * ang.sin();
        if flip_h { px = w - px; }
        if flip_v { py = h - py; }
        let _ = write!(s, ", ({}, {})", pt(px), pt(py));
    }
    s.push(')');
    s
}

fn star_polygon(w: f32, h: f32, points: usize, inner_ratio: f32, style: &str, flip_h: bool, flip_v: bool) -> String {
    let mut s = format!("polygon({style}");
    let (rx, ry) = (w * 0.5, h * 0.5);
    let total = points * 2;
    for i in 0..total {
        let ang = -PI * 0.5 + 2.0 * PI * (i as f32) / (total as f32);
        let r = if i % 2 == 0 { 1.0 } else { inner_ratio };
        let mut px = rx + rx * r * ang.cos();
        let mut py = ry + ry * r * ang.sin();
        if flip_h { px = w - px; }
        if flip_v { py = h - py; }
        let _ = write!(s, ", ({}, {})", pt(px), pt(py));
    }
    s.push(')');
    s
}

/// `<a:custGeom>` yol listesini (`a:pathLst/a:path`) Typst `curve(...)` komutuna çevirir.
fn emit_custom_geom(
    w: f32,
    h: f32,
    cg: &Element,
    style: &str,
    flip_h: bool,
    flip_v: bool,
) -> Option<String> {
    let path_lst = cg.child_local("pathLst")?;
    let mut curves = Vec::new();
    for path in path_lst.children_local("path") {
        let pw = path.attr_f32("w").filter(|v| *v > 0.0).unwrap_or(w * 12700.0);
        let ph = path.attr_f32("h").filter(|v| *v > 0.0).unwrap_or(h * 12700.0);
        let sx = w / pw;
        let sy = h / ph;
        let map = |pt_el: &Element| -> Option<(f32, f32)> {
            let mut x = pt_el.attr_f32("x")? * sx;
            let mut y = pt_el.attr_f32("y")? * sy;
            if flip_h { x = w - x; }
            if flip_v { y = h - y; }
            Some((x, y))
        };
        let mut cmds = Vec::new();
        for cmd in path.elems() {
            match cmd.local_name() {
                "moveTo" => {
                    if let Some((x, y)) = cmd.child_local("pt").and_then(map) {
                        cmds.push(format!("curve.move(({}, {}))", pt(x), pt(y)));
                    }
                }
                "lnTo" => {
                    if let Some((x, y)) = cmd.child_local("pt").and_then(map) {
                        cmds.push(format!("curve.line(({}, {}))", pt(x), pt(y)));
                    }
                }
                "cubicBezTo" => {
                    let pts: Vec<(f32, f32)> = cmd.children_local("pt").filter_map(map).collect();
                    if pts.len() == 3 {
                        cmds.push(format!(
                            "curve.cubic(({}, {}), ({}, {}), ({}, {}))",
                            pt(pts[0].0), pt(pts[0].1),
                            pt(pts[1].0), pt(pts[1].1),
                            pt(pts[2].0), pt(pts[2].1),
                        ));
                    }
                }
                "quadBezTo" => {
                    let pts: Vec<(f32, f32)> = cmd.children_local("pt").filter_map(map).collect();
                    if pts.len() == 2 {
                        cmds.push(format!(
                            "curve.quad(({}, {}), ({}, {}))",
                            pt(pts[0].0), pt(pts[0].1),
                            pt(pts[1].0), pt(pts[1].1),
                        ));
                    }
                }
                "close" => cmds.push("curve.close()".into()),
                _ => {}
            }
        }
        if !cmds.is_empty() {
            curves.push(format!("curve({style}, {})", cmds.join(", ")));
        }
    }
    if curves.is_empty() {
        return None;
    }
    if curves.len() == 1 {
        Some(curves.pop().unwrap())
    } else {
        let mut out = format!("box(width: {}, height: {})[", pt(w), pt(h));
        for c in curves {
            let _ = write!(out, "#place(top + left, {c})");
        }
        out.push(']');
        Some(out)
    }
}

/// Şekil bağlayıcı / çizgi türü mü?
pub fn is_line_geom(prst: Option<&str>) -> bool {
    matches!(
        prst,
        Some(
            "line"
                | "lineInv"
                | "straightConnector1"
                | "bentConnector2"
                | "bentConnector3"
                | "bentConnector4"
                | "bentConnector5"
                | "curvedConnector2"
                | "curvedConnector3"
                | "curvedConnector4"
                | "curvedConnector5"
        )
    )
}
