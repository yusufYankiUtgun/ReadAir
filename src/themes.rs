//! Sayfa temaları ve renk matrisi.
//!
//! Tema dönüşümü karo piksellerine tek seferlik sabit-noktalı matrisle uygulanır;
//! böylece çizim anında pahalı bir renk matrisi katmanı gerekmez. Her çıkış kanalı için:
//!
//! ```text
//! out_c = fg_c + (bg_c - fg_c) * L + k * (in_c - L)
//! L     = 0.299 r + 0.587 g + 0.114 b
//! ```
//!
//! Beyaz kağıt → bg, siyah yazı → fg olur; (in_c - L) terimi renk tonunu korur.

pub const LUMA: [f32; 3] = [0.299, 0.587, 0.114];

#[derive(Clone, Debug, PartialEq)]
pub struct PageTheme {
    pub id: &'static str,
    pub name: &'static str,
    pub bg: String,
    pub fg: String,
}

pub const ORIGINAL: &str = "original";
pub const CUSTOM: &str = "custom";
pub const DEFAULT_THEME: &str = "dark-gray";
pub const DEFAULT_CUSTOM_BG: &str = "#262A2E";
pub const DEFAULT_CUSTOM_FG: &str = "#E6DCC8";
pub const DEFAULT_VIBRANCE: f64 = 0.85;
pub const DEFAULT_BRIGHTNESS: f64 = 1.0;
pub const MIN_BRIGHTNESS: f64 = 0.25;
pub const MAX_BRIGHTNESS: f64 = 1.0;

pub const PRESETS: &[(&str, &str, &str, &str)] = &[
    (ORIGINAL, "Orijinal", "#FFFFFF", "#000000"),
    ("sepia", "Sepya", "#F4ECD8", "#5B4636"),
    ("paper", "Kağıt", "#E9E6DF", "#2E2E2E"),
    ("dark-sepia", "Koyu Sepya", "#2B2621", "#E3D9C6"),
    ("dark-gray", "Koyu Gri", "#262A31", "#E3E6EC"),
    ("charcoal", "Kömür", "#1E1F22", "#C9CCD1"),
    ("nord", "Gece Mavisi", "#2E3440", "#D8DEE9"),
    ("solarized", "Solarized", "#002B36", "#93A1A1"),
    ("oled", "OLED Siyah", "#000000", "#B8B8B8"),
];

pub fn find(id: &str, custom_bg: &str, custom_fg: &str) -> PageTheme {
    if id == CUSTOM {
        return PageTheme { id: CUSTOM, name: "Özel", bg: custom_bg.into(), fg: custom_fg.into() };
    }
    let p = PRESETS.iter().find(|p| p.0 == id).unwrap_or_else(|| {
        PRESETS.iter().find(|p| p.0 == DEFAULT_THEME).expect("varsayılan tema")
    });
    PageTheme { id: p.0, name: p.1, bg: p.2.into(), fg: p.3.into() }
}

pub fn hex_to_rgb(color: &str) -> [f32; 3] {
    let c = color.trim_start_matches('#');
    let ch = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f32 / 255.0;
    [ch(0), ch(2), ch(4)]
}

pub fn rgb_to_hex(rgb: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", b(rgb[0]), b(rgb[1]), b(rgb[2]))
}

pub fn luminance(rgb: [f32; 3]) -> f32 {
    LUMA[0] * rgb[0] + LUMA[1] * rgb[1] + LUMA[2] * rgb[2]
}

pub fn is_dark(color: &str) -> bool {
    luminance(hex_to_rgb(color)) < 0.5
}

pub fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 3x3 katsayı matrisi A[c][j] (giriş j → çıkış c) ve ofset.
pub fn color_matrix(bg: &str, fg: &str, k: f32) -> ([[f32; 3]; 3], [f32; 3]) {
    let (bg, fg) = (hex_to_rgb(bg), hex_to_rgb(fg));
    let mut a = [[0.0; 3]; 3];
    for c in 0..3 {
        for j in 0..3 {
            a[c][j] = (bg[c] - fg[c] - k) * LUMA[j] + if c == j { k } else { 0.0 };
        }
    }
    (a, fg)
}

/// Sabit noktalı (Q12) 3×3 renk dönüşümü; karo piksellerine tek geçişte uygulanır.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThemeTransform {
    /// Katsayılar × 4096.
    m: [[i32; 3]; 3],
    /// Ofset × 255 × 4096 + 2048 (yuvarlama için).
    off: [i32; 3],
}

impl ThemeTransform {
    pub fn from_matrix(a: &[[f32; 3]; 3], off: [f32; 3]) -> Self {
        let mut m = [[0i32; 3]; 3];
        for c in 0..3 {
            for j in 0..3 {
                m[c][j] = (a[c][j] * 4096.0).round() as i32;
            }
        }
        let off = [
            (off[0] * 255.0 * 4096.0).round() as i32 + 2048,
            (off[1] * 255.0 * 4096.0).round() as i32 + 2048,
            (off[2] * 255.0 * 4096.0).round() as i32 + 2048,
        ];
        Self { m, off }
    }

    /// Ekrana çizerken uygulanan hâli; `apply_rgb` ile bit bit aynı sonucu verir.
    pub fn tint(&self) -> gtk::Tint {
        gtk::Tint { m: self.m, off: self.off }
    }

    #[inline(always)]
    fn apply_slice(&self, px: &mut [u8]) {
        let m00 = self.m[0][0];
        let m01 = self.m[0][1];
        let m02 = self.m[0][2];
        let m10 = self.m[1][0];
        let m11 = self.m[1][1];
        let m12 = self.m[1][2];
        let m20 = self.m[2][0];
        let m21 = self.m[2][1];
        let m22 = self.m[2][2];
        let o0 = self.off[0];
        let o1 = self.off[1];
        let o2 = self.off[2];
        for p in px.chunks_exact_mut(3) {
            let r = p[0] as i32;
            let g = p[1] as i32;
            let b = p[2] as i32;
            p[0] = ((o0 + m00 * r + m01 * g + m02 * b) >> 12).clamp(0, 255) as u8;
            p[1] = ((o1 + m10 * r + m11 * g + m12 * b) >> 12).clamp(0, 255) as u8;
            p[2] = ((o2 + m20 * r + m21 * g + m22 * b) >> 12).clamp(0, 255) as u8;
        }
    }

    /// RGB karo piksellerine tema matrisini uygular; `preserve` içindeki `[x0, y0, x1, y1]`
    /// dikdörtgenlerine düşen resim piksellerine dokunmaz.
    pub fn apply_rgb(&self, data: &mut [u8], stride: usize, width: usize, height: usize, preserve: &[[i32; 4]]) {
        if preserve.is_empty() {
            let row_bytes = width * 3;
            for y in 0..height {
                let row = &mut data[y * stride..y * stride + row_bytes];
                self.apply_slice(row);
            }
            return;
        }
        let mut skips: Vec<(usize, usize)> = Vec::new();
        for y in 0..height {
            let yi = y as i32;
            skips.clear();
            for r in preserve {
                if yi >= r[1] && yi < r[3] {
                    let x0 = r[0].clamp(0, width as i32) as usize;
                    let x1 = r[2].clamp(0, width as i32) as usize;
                    if x1 > x0 {
                        skips.push((x0, x1));
                    }
                }
            }
            let row = &mut data[y * stride..y * stride + width * 3];
            if skips.is_empty() {
                self.apply_slice(row);
                continue;
            }
            if skips.len() > 1 {
                skips.sort_unstable_by_key(|&(a, _)| a);
            }
            let mut cur = 0usize;
            for &(x0, x1) in &skips {
                if x0 > cur {
                    self.apply_slice(&mut row[cur * 3..x0 * 3]);
                }
                if x1 > cur {
                    cur = x1;
                }
            }
            if cur < width {
                self.apply_slice(&mut row[cur * 3..width * 3]);
            }
        }
    }
}

pub fn apply(a: &[[f32; 3]; 3], off: [f32; 3], rgb: [f32; 3]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for c in 0..3 {
        out[c] = (off[c] + a[c][0] * rgb[0] + a[c][1] * rgb[1] + a[c][2] * rgb[2]).clamp(0.0, 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn white_to_bg_black_to_fg() {
        for p in PRESETS {
            let (a, off) = color_matrix(p.2, p.3, 0.85);
            assert!(close(apply(&a, off, [1.0; 3]), hex_to_rgb(p.2)), "{}", p.0);
            assert!(close(apply(&a, off, [0.0; 3]), hex_to_rgb(p.3)), "{}", p.0);
        }
    }

    fn hue(rgb: [f32; 3]) -> f32 {
        let max = rgb.iter().cloned().fold(f32::MIN, f32::max);
        let min = rgb.iter().cloned().fold(f32::MAX, f32::min);
        let d = max - min;
        if d < 1e-6 {
            return 0.0;
        }
        let h = if max == rgb[0] {
            ((rgb[1] - rgb[2]) / d).rem_euclid(6.0)
        } else if max == rgb[1] {
            (rgb[2] - rgb[0]) / d + 2.0
        } else {
            (rgb[0] - rgb[1]) / d + 4.0
        };
        h / 6.0
    }

    #[test]
    fn hue_is_preserved() {
        let t = find("dark-gray", DEFAULT_CUSTOM_BG, DEFAULT_CUSTOM_FG);
        let (a, off) = color_matrix(&t.bg, &t.fg, 1.0);
        for c in [[0.85, 0.1, 0.1], [0.1, 0.3, 0.9], [0.1, 0.6, 0.2]] {
            let out = apply(&a, off, c);
            let d = (hue(c) - hue(out)).abs();
            assert!(d.min(1.0 - d) < 0.05, "{c:?} → {out:?}");
        }
    }

    /// Ekrana çizilen tema, piksellere doğrudan uygulananla bit bit aynı olmalı (dışa aktarma bunu kullanır).
    #[test]
    fn drawing_matches_apply_rgb() {
        let (w, h) = (61usize, 40usize);
        // Üstte düz zemin (sıkışan), altta gürültü (sıkışmayan) satırlar.
        let mut seed = 7u32;
        let src: Vec<u8> = (0..w * h * 3)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if i < w * 3 * 25 && (i / 3) % 19 > 4 { 255 } else { (seed >> 24) as u8 }
            })
            .collect();
        let flat = vec![255u8; w * h * 3];
        let keeps: [&[[i32; 4]]; 3] = [&[], &[[5, 3, 20, 30]], &[[-4, 10, 9, 33], [6, 12, 30, 20], [50, 0, 99, 99]]];
        for t in PRESETS.iter().filter(|p| p.0 != ORIGINAL).map(|p| find(p.0, "", "")) {
            for vibrance in [0.0, 0.85, 1.0] {
                let (a, off) = color_matrix(&t.bg, &t.fg, vibrance);
                let tf = ThemeTransform::from_matrix(&a, off);
                for keep in keeps {
                    for px in [&src, &flat] {
                        let mut want = px.clone();
                        tf.apply_rgb(&mut want, w * 3, w, h, keep);
                        let raw = gtk::Texture::from_rgb(w as i32, h as i32, gtk::glib::Bytes::from_owned(px.clone()), w * 3);
                        let mut both = vec![raw];
                        both.extend(gtk::Rle::encode(px, w, h, w * 3).map(|r| gtk::Texture::from_rle(w as i32, h as i32, r)));
                        for tex in both {
                            let tex = tex.tinted(tf.tint(), keep.to_vec());
                            for (x0, x1) in [(0, w), (3, w - 6), (17, 18)] {
                                for y in 0..h {
                                    let mut got = vec![0u32; x1 - x0];
                                    tex.row(y, x0, x1, &mut got);
                                    for (x, g) in (x0..x1).zip(&got) {
                                        let p = &want[(y * w + x) * 3..][..3];
                                        assert_eq!(*g, 0xff00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32, "{} {x},{y}", t.id);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_point_matches_float_and_preserves_rects() {
        let t = find("dark-gray", DEFAULT_CUSTOM_BG, DEFAULT_CUSTOM_FG);
        let (a, off) = color_matrix(&t.bg, &t.fg, 0.85);
        let tf = ThemeTransform::from_matrix(&a, off);
        let samples = [[0u8, 0, 0], [255, 255, 255], [220, 40, 30], [35, 160, 75], [40, 90, 210], [128, 128, 128]];
        let mut buf: Vec<u8> = samples.iter().flatten().copied().collect();
        tf.apply_rgb(&mut buf, samples.len() * 3, samples.len(), 1, &[]);
        for (i, &rgb) in samples.iter().enumerate() {
            let expected = apply(&a, off, [rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0]);
            for c in 0..3 {
                let want = (expected[c] * 255.0).round() as i32;
                let got = buf[i * 3 + c] as i32;
                assert!((got - want).abs() <= 1, "sample {i} ch {c}: got {got} want {want}");
            }
        }
        // Korunan dikdörtgen içindeki pikseller değişmemeli.
        let mut img = vec![200u8; 4 * 4 * 3];
        tf.apply_rgb(&mut img, 4 * 3, 4, 4, &[[1, 1, 3, 3]]);
        assert_eq!(&img[(1 * 4 + 1) * 3..(1 * 4 + 1) * 3 + 3], &[200, 200, 200]);
        assert_ne!(&img[0..3], &[200, 200, 200]);
    }
}
