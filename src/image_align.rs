//! Büyük resimlerin parça parça çizilirken yerinde kalması.
//!
//! MuPDF bir bölge çizerken resmin yalnız o bölgeye düşen parçasını çözer, sonra parçayı tam piksel
//! sınırına oturtur. Parçanın kenarı iki pikselin arasına düşüyorsa görüntü bir piksele kadar kayar
//! ve komşu bölgeyle ek yeri görünür. Burada parça, kenarları zaten piksel sınırına denk gelecek
//! biçimde birkaç satır genişletilir; bölgeler küçük tutulabilir ve sonuç resmin tamamının
//! çizilmesiyle aynı olur.

use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::sync::Once;

use mupdf::device::NativeDevice;
use mupdf::{ColorParams, Colorspace, Device, DisplayList, Image, Matrix, Rect};

use crate::doc::raw_ctx;

/// Bundan küçük resimler (simge, çizgi parçası) izlenmez.
const MIN_PIXELS: i64 = 64 * 1024;
/// Uygun kenar için bakılan en çok satır/sütun.
const LOOK: i32 = 64;
/// Bu kadar kayma (piksel) gözle görülmez; daha iyisi aranmaz.
const GOOD: f64 = 0.02;

/// Sayfadaki bir resim: boyutu ve birim kareyi sayfaya taşıyan matris.
#[derive(Clone, Copy, PartialEq)]
pub struct Placed {
    w: i32,
    h: i32,
    ctm: [f32; 6],
}

#[derive(Default)]
struct Collect(std::rc::Rc<RefCell<Vec<Placed>>>);

impl Collect {
    fn add(&self, img: &Image, m: Matrix) {
        let p = Placed { w: img.width() as i32, h: img.height() as i32, ctm: [m.a, m.b, m.c, m.d, m.e, m.f] };
        let mut v = self.0.borrow_mut();
        if p.w as i64 * p.h as i64 >= MIN_PIXELS && !v.contains(&p) {
            v.push(p);
        }
    }
}

impl NativeDevice for Collect {
    fn fill_image(&mut self, img: &Image, m: Matrix, _: f32, _: ColorParams) {
        self.add(img, m);
    }
    fn fill_image_mask(&mut self, img: &Image, m: Matrix, _: &Colorspace, _: &[f32], _: f32, _: ColorParams) {
        self.add(img, m);
    }
    fn clip_image_mask(&mut self, img: &Image, m: Matrix, _: Rect) {
        self.add(img, m);
    }
}

/// Sayfadaki resimlerin yerleri.
pub fn placements(list: &DisplayList) -> Vec<Placed> {
    let c = Collect::default();
    let out = c.0.clone();
    if let Ok(dev) = Device::from_native(c) {
        let all = Rect { x0: -1e6, y0: -1e6, x1: 1e6, y1: 1e6 };
        let _ = list.run(&dev, &Matrix::IDENTITY, all);
    }
    out.take()
}

/// Resmin bir ekseninin çizim yüzeyindeki yeri; `n` kaynak piksel `at` ile `at + len` arasına
/// yayılır (`len` eksi olabilir). Resmin bütünü tam piksellere oturmuş durumdadır.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Axis {
    at: f32,
    len: f32,
    n: i32,
}

/// `fz_gridfit_matrix`'in tek eksendeki karşılığı: kenarlar dışa doğru tam piksele çekilir.
fn fit(at: f32, len: f32) -> (f32, f32) {
    const EPS: f32 = 0.001;
    let s = len.signum();
    let mut a = at.trunc();
    if (a - at) * s > EPS {
        a -= s;
    }
    let len = len + (at - a);
    let mut l = len.trunc();
    if (len - l) * s > EPS {
        l += s;
    }
    (a, l)
}

impl Axis {
    /// `[lo, hi)` parçası çizilince başlangıç ve bitiş kenarının kayması (piksel). Hesap MuPDF'teki
    /// gibi tek duyarlıklıdır; yuvarlama aynı yana düşer.
    fn shift(&self, lo: i32, hi: i32) -> (f64, f64) {
        let n = self.n as f32;
        let (a, l) = fit(lo as f32 / n * self.len + self.at, (hi - lo) as f32 / n * self.len);
        let place = |v: i32| self.at as f64 + v as f64 * self.len as f64 / self.n as f64;
        ((a as f64 - place(lo)).abs(), ((a + l) as f64 - place(hi)).abs())
    }

    /// `[lo, hi)` parçasını kenarları en az kayacak biçimde genişletir (`g`: çözme adımı).
    fn widen(&self, lo: i32, hi: i32, g: i32) -> (i32, i32) {
        let n = self.n;
        let pick = |start: i32, dir: i32, err: &dyn Fn(i32) -> f64| {
            let mut best = (f64::MAX, start);
            for i in 0..LOOK {
                let v = (start + dir * i * g).clamp(0, n);
                let e = err(v);
                if e < best.0 {
                    best = (e, v);
                }
                if e <= GOOD || v == 0 || v == n {
                    break;
                }
            }
            best.1
        };
        let lo = pick(lo & !(g - 1), -1, &|v| self.shift(v, hi).0);
        (lo, pick((hi + g - 1) & !(g - 1), 1, &|v| self.shift(lo, v).1))
    }
}

/// MuPDF'in varsayılanı (`fz_default_image_decode`): büyük bölümü isteniyorsa resmin tamamı,
/// kenara çok yakınsa kenarına kadarı.
fn default_area(r: &mut mupdf_sys::fz_irect, w: i32, h: i32) {
    let size = |w: i32, h: i32| w as i64 * h as i64;
    if size(r.x1 - r.x0, r.y1 - r.y0) >= size(w, h) / 10 * 9 {
        (r.x0, r.y0, r.x1, r.y1) = (0, 0, w, h);
        return;
    }
    if r.x0 <= w / 100 {
        r.x0 = 0;
    }
    if r.y0 <= h / 100 {
        r.y0 = 0;
    }
    if r.x1 as i64 >= size(w, 99) / 100 {
        r.x1 = w;
    }
    if r.y1 as i64 >= size(h, 99) / 100 {
        r.y1 = h;
    }
}

thread_local! {
    /// Çizilmekte olan bölgedeki resimlerin x ve y eksenleri.
    static ACTIVE: RefCell<Vec<[Axis; 2]>> = const { RefCell::new(Vec::new()) };
}

/// `f` çalışırken bu iş parçacığında çizilen resimleri hizalar; `m` sayfayı yüzeye taşıyan matris.
pub fn with<R>(images: &[Placed], m: &Matrix, f: impl FnOnce() -> R) -> R {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let ctx = raw_ctx();
        if !ctx.is_null() {
            // SAFETY: işlev `'static`, ek veri kullanmaz; MuPDF hatası fırlatmaz.
            unsafe { mupdf_sys::fz_tune_image_decode(ctx, Some(decode_area), std::ptr::null_mut()) }
        }
    });
    let axes = |p: &Placed| {
        let [a, b, c, d, e, f] = p.ctm;
        let mut q = Matrix { a, b, c, d, e, f };
        q.concat(m.clone());
        // SAFETY: saf hesap.
        let q = unsafe { mupdf_sys::fz_gridfit_matrix(0, mupdf_sys::fz_matrix { a: q.a, b: q.b, c: q.c, d: q.d, e: q.e, f: q.f }) };
        let ax = |at: f32, len: f32, n: i32| Axis { at, len, n };
        // Yalnız düz ya da çeyrek tur dönmüş resimler; ötekilerde MuPDF kenar oturtmaz.
        let r = if q.b == 0.0 && q.c == 0.0 {
            [ax(q.e, q.a, p.w), ax(q.f, q.d, p.h)]
        } else if q.a == 0.0 && q.d == 0.0 {
            [ax(q.f, q.b, p.w), ax(q.e, q.c, p.h)]
        } else {
            return None;
        };
        r.iter().all(|a| a.len != 0.0).then_some(r)
    };
    ACTIVE.with(|v| *v.borrow_mut() = images.iter().filter_map(axes).collect());
    let r = f();
    ACTIVE.with(|v| v.borrow_mut().clear());
    r
}

/// MuPDF çözeceği parçayı belirlerken çağırır.
unsafe extern "C" fn decode_area(_: *mut c_void, w: c_int, h: c_int, l2factor: c_int, area: *mut mupdf_sys::fz_irect) {
    // SAFETY: `area` çağrı boyunca geçerlidir ve başka yerden erişilmez.
    let area = unsafe { &mut *area };
    default_area(area, w, h);
    let _ = ACTIVE.try_with(|v| {
        let Ok(v) = v.try_borrow() else { return };
        let mut same = v.iter().filter(|[x, y]| (x.n, y.n) == (w, h));
        // Aynı boyutta birkaç resim varsa hangisi olduğu bilinemez.
        let (Some([x, y]), None) = (same.next(), same.next()) else { return };
        let g = 1 << l2factor.clamp(0, 6);
        (area.x0, area.x1) = x.widen(area.x0, area.x1, g);
        (area.y0, area.y1) = y.widen(area.y0, area.y1, g);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widened_edges_fall_on_pixels() {
        for (at, len) in [(0.0, 2717.0), (2717.0, -2717.0), (12.0, 1629.0), (-40.0, 8391.0), (3.0, 1234.0), (0.0, 2468.0)] {
            let a = Axis { at, len, n: 4936 };
            for (lo, hi) in [(937, 1890), (1, 500), (4000, 4930), (0, 4936)] {
                for g in [1, 2, 4] {
                    let (x, y) = a.widen(lo, hi, g);
                    assert!(x <= lo && y >= hi && x >= 0 && y <= 4936);
                    assert!(lo - x <= LOOK * g + g && y - hi <= LOOK * g + g);
                    let (p, q) = a.shift(x, y);
                    assert!(p < 0.2 && q < 0.2, "{len} {lo}-{hi} g{g}: {x}-{y} → {p} {q}");
                }
            }
        }
    }
}
