//! Sembolik simgeler: Adwaita (`icons.txt`) ve Yaru (`icons-yaru.txt`) yol verisi derlemeye gömülüdür,
//! istenen boyutta çizilir. Masaüstünün simge teması Yaru ise önce onun çizimi aranır.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::gfx::{IRect, Point, Texture, RGBA};
use crate::paint::{rasterize_rule, Painter};

const DATA: &str = include_str!("icons.txt");
const YARU: &str = include_str!("icons-yaru.txt");
/// Hakkında penceresindeki uygulama simgesi.
const APP_ICON: &[u8] = include_bytes!("app-icon.png");

struct Mask {
    px: i32,
    m: Vec<u8>,
}
type Cache = HashMap<(String, u32), Option<Rc<Mask>>>;
thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(HashMap::new());
}

fn find_in(data: &'static str, name: &str) -> Option<&'static str> {
    let i = data.find(&format!("@{name} "))?;
    let r = &data[i + 1..];
    Some(&r[..r.find('@').unwrap_or(r.len())])
}
fn find(name: &str) -> Option<&'static str> {
    if crate::settings::yaru_icons() {
        if let Some(d) = find_in(YARU, name) {
            return Some(d);
        }
    }
    find_in(DATA, name)
}
/// Simge teması değişince.
pub(crate) fn forget() {
    CACHE.with(|c| c.borrow_mut().clear());
}

fn flatten(d: &str, k: f32) -> Vec<Vec<Point>> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut cmd = ' ';
    let mut n: Vec<f32> = Vec::new();
    let steps = ((k * 6.0) as usize).clamp(6, 32);
    let run = |cmd: char, n: &[f32], out: &mut Vec<Vec<Point>>| {
        let p = |i: usize| Point::new(n[i] * k, n[i + 1] * k);
        let last = out.last().and_then(|v| v.last()).copied().unwrap_or_default();
        match (cmd, n.len()) {
            ('M', 2) => out.push(vec![p(0)]),
            ('L', 2) => out.last_mut().unwrap().push(p(0)),
            ('Q', 4) => {
                let (a, b, c) = (last, p(0), p(2));
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    out.last_mut().unwrap().push(Point::new(u * u * a.x + 2.0 * u * t * b.x + t * t * c.x, u * u * a.y + 2.0 * u * t * b.y + t * t * c.y));
                }
            }
            ('C', 6) => {
                let (a, b, c, d) = (last, p(0), p(2), p(4));
                let m = |a: f32, b: f32, c: f32, d: f32, t: f32| {
                    let u = 1.0 - t;
                    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                };
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    out.last_mut().unwrap().push(Point::new(m(a.x, b.x, c.x, d.x, t), m(a.y, b.y, c.y, d.y, t)));
                }
            }
            _ => {}
        }
    };
    for w in d.split_ascii_whitespace() {
        let c = w.as_bytes()[0] as char;
        if c.is_ascii_uppercase() {
            run(cmd, &n, &mut out);
            n.clear();
            cmd = c;
            if w.len() > 1 {
                n.push(w[1..].parse().unwrap_or(0.0));
            }
        } else {
            n.push(w.parse().unwrap_or(0.0));
        }
    }
    run(cmd, &n, &mut out);
    out
}

fn mask(name: &str, px: u32) -> Option<Rc<Mask>> {
    let key = (name.to_string(), px);
    if let Some(m) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return m;
    }
    let m = find(name).map(|t| {
        let mut l = t.lines();
        let size: f32 = l.next().and_then(|h| h.rsplit(' ').next()).and_then(|s| s.parse().ok()).unwrap_or(16.0);
        let k = px as f32 / size;
        let n = px as i32;
        let mut m = vec![0u8; (n * n) as usize];
        for p in l {
            let mut f = p.splitn(3, ' ');
            let (Some(o), Some(rule), Some(d)) = (f.next(), f.next(), f.next()) else { continue };
            let o: f32 = o.parse().unwrap_or(1.0);
            let part = rasterize_rule(&flatten(d, k), IRect::new(0, 0, n, n), rule == "e");
            for (a, b) in m.iter_mut().zip(part) {
                let b = (b as f32 * o) as u32;
                *a = (*a as u32 + b - *a as u32 * b / 255) as u8;
            }
        }
        Rc::new(Mask { px: n, m })
    });
    CACHE.with(|c| c.borrow_mut().insert(key, m.clone()));
    m
}

/// `(x, y)` mantıksal konumuna `size` mantıksal piksellik simge.
pub fn draw(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, c: &RGBA) {
    if name == "com.yanki.ReadAir" {
        if let Some(t) = app_icon() {
            p.append_texture(&t, &crate::gfx::Rect::new(x, y, size, size));
        }
        return;
    }
    let px = (size * p.scale_factor()).round().max(1.0) as u32;
    if let Some(m) = mask(name, px).or_else(|| mask("image-missing-symbolic", px)) {
        p.mask(x, y, m.px, m.px, &m.m, c);
    }
}

fn app_icon() -> Option<Texture> {
    thread_local!(static T: RefCell<Option<Texture>> = const { RefCell::new(None) });
    T.with(|t| {
        if t.borrow().is_none() {
            *t.borrow_mut() = Texture::from_png(APP_ICON).ok();
        }
        t.borrow().clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simgeler_doluyor() {
        for l in DATA.lines().chain(YARU.lines()).filter_map(|l| l.strip_prefix('@')) {
            let n = l.split(' ').next().unwrap();
            let m = mask(n, 16).unwrap();
            let s: u32 = m.m.iter().map(|v| *v as u32).sum();
            assert!(s > 255 * 3 && s < 255 * 230, "{n}: {s}");
        }
    }
}
