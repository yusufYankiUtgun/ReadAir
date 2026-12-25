//! Döndürme ve dikdörtgen hesapları (saf fonksiyonlar, birim testli).

/// Sayfa noktası → kullanıcı döndürmesi uygulanmış nokta (saat yönü; MuPDF ile aynı yön).
pub fn rot_point(x: f64, y: f64, w: f64, h: f64, rot: i32) -> (f64, f64) {
    match rot {
        90 => (h - y, x),
        180 => (w - x, h - y),
        270 => (y, w - x),
        _ => (x, y),
    }
}

pub fn unrot_point(x: f64, y: f64, w: f64, h: f64, rot: i32) -> (f64, f64) {
    match rot {
        90 => (y, h - x),
        180 => (w - x, h - y),
        270 => (w - y, x),
        _ => (x, y),
    }
}

pub fn norm(ax: f64, ay: f64, bx: f64, by: f64) -> [f64; 4] {
    [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]
}

pub fn rot_rect(r: [f32; 4], w: f64, h: f64, rot: i32) -> [f64; 4] {
    let (ax, ay) = rot_point(r[0] as f64, r[1] as f64, w, h, rot);
    let (bx, by) = rot_point(r[2] as f64, r[3] as f64, w, h, rot);
    norm(ax, ay, bx, by)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_round_trips() {
        let (w, h) = (200.0, 400.0);
        for rot in [0, 90, 180, 270] {
            let (x, y) = rot_point(20.0, 50.0, w, h, rot);
            let (bx, by) = unrot_point(x, y, w, h, rot);
            assert!((bx - 20.0).abs() < 1e-9 && (by - 50.0).abs() < 1e-9, "rot {rot}");
        }
    }

    #[test]
    fn rotate_90_matches_mupdf() {
        // MuPDF: (x, y) → (-y, x), ardından +h öteleme.
        assert_eq!(rot_point(20.0, 50.0, 200.0, 400.0, 90), (350.0, 20.0));
    }

    #[test]
    fn rect_rotation_normalizes() {
        let r = rot_rect([10.0, 20.0, 30.0, 60.0], 200.0, 400.0, 90);
        assert_eq!(r, [340.0, 10.0, 380.0, 30.0]);
    }
}
