//! Yazdırma: orijinal belge (temasız, vektör kalitesinde) doğrudan yazıcıya gönderilir.
//!
//! Sistem yazdırma penceresi yardımcı süreçte (`readair-dialog yazdir`) açılır: seçilen sayfalar
//! bildirilir, basılacak PDF'in yolu verilir, işi o süreç yazıcıya gönderir.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::glib;

/// Pencerenin yazdırma için sağladıkları.
pub trait PrintHost {
    fn window(&self) -> gtk::Window;
    fn current_page(&self) -> usize;
    fn page_count(&self) -> usize;
    fn doc_path(&self) -> Option<String>;
    /// Orijinal dosya doğrudan gönderilebilir mi (şifresiz PDF)?
    fn direct_printable(&self) -> bool;
    /// Geçici PDF üretir; sonuç `done` ile bildirilir.
    fn export(&self, out: PathBuf, pages: Option<Vec<usize>>, done: Box<dyn FnOnce(Result<(), String>)>);
    fn toast(&self, text: &str);
}

/// Yazıcı ve ayar seçimi oturum boyunca hatırlanır.
fn settings_file() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(glib::tmp_dir);
    dir.join(format!("readair-print-{}.ini", std::process::id()))
}

/// Oturum bitince yazdırma ayarları silinir.
pub fn forget_settings() {
    let _ = std::fs::remove_file(settings_file());
}

/// `0-3,5-5` → sayfa listesi (belge dışındakiler atılır).
fn parse_ranges(s: &str, n: usize) -> Option<Vec<usize>> {
    let mut v = Vec::new();
    for r in s.split(',') {
        let (a, b) = r.split_once('-')?;
        let (a, b) = (a.parse::<i64>().ok()?.max(0), b.parse::<i64>().ok()?);
        v.extend((a..=b).map(|p| p as usize).take_while(|p| *p < n));
    }
    (!v.is_empty()).then_some(v)
}

pub fn print(host: Rc<dyn PrintHost>) {
    let title = host.doc_path().map(|p| crate::library::display_name(&p)).unwrap_or_default();
    let (page, store) = (host.current_page().to_string(), settings_file());
    let tmp: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    let h = host.clone();
    let started = gtk::Helper::spawn(Some(host.window().as_ref()), &["yazdir", &page, &title, &store.to_string_lossy()], move |helper, line| {
        let Some(line) = line else {
            // İş bitti; yazıcı kuyruğu dosyayı okumuş olsa da kısa bir pay bırakılır.
            if let Some(t) = tmp.borrow_mut().take() {
                glib::timeout_add_seconds_local_once(30, move || {
                    let _ = std::fs::remove_file(&t);
                });
            }
            return;
        };
        match line.split_once(' ').unwrap_or((line, "")) {
            ("sayfalar", spec) => {
                let pages = match spec {
                    "hepsi" => None,
                    "gecerli" => Some(vec![h.current_page()]),
                    r => parse_ranges(r, h.page_count()),
                };
                let Some(path) = h.doc_path() else { return helper.close() };
                if pages.is_none() && h.direct_printable() {
                    return helper.send(&gtk::dialog::escape(&path));
                }
                // Sayfa aralığı, şifreli PDF ya da PDF olmayan belge: geçici PDF üret.
                let out = glib::tmp_dir().join(format!("readair-{}.pdf", glib::monotonic_time()));
                *tmp.borrow_mut() = Some(out.clone());
                h.toast("Yazdırma hazırlanıyor…");
                let (h2, helper) = (h.clone(), helper.clone());
                h.export(
                    out.clone(),
                    pages,
                    Box::new(move |result| match result {
                        Ok(()) => helper.send(&gtk::dialog::escape(&out.to_string_lossy())),
                        Err(e) => {
                            helper.close();
                            h2.toast(&format!("Yazdırma hazırlanamadı: {e}"));
                        }
                    }),
                );
            }
            ("gonderildi", _) => h.toast("Yazıcıya gönderildi"),
            ("hata", e) => h.toast(e),
            _ => {}
        }
    });
    if started.is_none() {
        host.toast("Yazdırma penceresi açılamadı.");
    }
}

#[cfg(test)]
mod tests {
    use super::parse_ranges;

    #[test]
    fn sayfa_araliklari() {
        assert_eq!(parse_ranges("0-2,5-5", 10), Some(vec![0, 1, 2, 5]));
        assert_eq!(parse_ranges("8-20", 10), Some(vec![8, 9]));
        assert_eq!(parse_ranges("12-14", 10), None);
    }
}
