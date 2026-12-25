//! ReadAir — PDF, EPUB, Markdown, DOCX ve PPTX belgelerini göz yormayan temalarla okumak
//! için hafif, yerel bir görüntüleyici.

mod app;
mod c2pa;
mod convert;
mod dialogs;
mod doc;
mod esign;
mod esign_popover;
mod export;
mod export_dialog;
mod image_align;
mod library;
mod office;
mod printing;
mod render;
mod selftest;
mod settings;
mod sidebar;
mod theme_popover;
mod themes;
mod view;
mod window;

pub const APP_ID: &str = "com.yanki.ReadAir";
pub const APP_NAME: &str = "ReadAir";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// ReadAir'in yardımcı programı: ana programın yanında ya da `../lib/readair/` altında.
pub fn helper_path(name: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(name), dir.join("../lib/readair").join(name)].into_iter().find(|p| p.is_file())
}

fn main() -> gtk::glib::ExitCode {
    // Sayfa karoları (~0,8 MB) her zaman doğrudan sistemden alınıp geri verilsin. glibc'nin
    // eşiği kendiliğinden yükseltmesi, iş parçacıkları arasında serbest bırakılan karoların
    // belleğini yığında tutuyordu (~13 MB). İşleve etkisi yok.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
    app::run()
}
