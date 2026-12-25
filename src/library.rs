//! Kitaplık: Samsung Notes tarzı klasör ağacı, renkli klasör kutucukları ve
//! zamana göre gruplanmış kapaklı belge kartları.
//!
//! Kitaplık, ana klasörün (varsayılan ~/Documents/readAir) içindekilerdir: Ana Menü ana
//! klasörün kökü, klasörler onun gerçek alt klasörleri. Disk esastır: elle eklenen klasör ve
//! belgeler de görünür. Renk, sıra, sabitleme ve okuma bilgileri `library.json`'da tutulur.
//! Dışarıdaki bir dosya kitaplığa (Ana Menü ya da bir klasör) eklenince oraya kopyalanır;
//! yalnızca açılan dosya kitaplığa hiç girmez. Aynı içerikli dosya dışarıdan açılınca
//! kitaplıktaki kopyası açılır. Klasör silme ve belge kaldırma çöpe taşır.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use serde_json::{json, Map, Value};

use crate::settings::Settings;

pub const COVER_W: f32 = 300.0;
const CARD_W: i32 = 150;
const CARD_H: i32 = 168;
const GRID_GAP: i32 = 16;
const GRID_PAD: i32 = 6;
const CELL_W: i32 = CARD_W + 2 * GRID_PAD;

/// Rafın bir satırına en çok bu kadar kart sığar.
const MAX_COLS: i32 = 14;

/// Tam sütunlara yuvarlanan raf genişliği. Yalnız pencereye bağlıdır: başlık, klasörler ve
/// belgeler öğe sayısı ne olursa olsun aynı sol kenardan başlar. Tek sütunda başlığı sıkıştırma.
fn shelf_width(available: i32) -> i32 {
    let cols = (available + GRID_GAP) / (CELL_W + GRID_GAP);
    if cols < 2 { available } else { cols.min(MAX_COLS) * (CELL_W + GRID_GAP) - GRID_GAP }
}

struct Shelf;
impl gtk::Imp for Shelf {
    fn measure(&self, w: &gtk::Widget, o: gtk::Orientation, size: i32) -> (i32, i32) {
        let width = if o == gtk::Orientation::Vertical { shelf_width(size) } else { size };
        w.first_child().map_or((0, 0), |page| page.measure(o, width))
    }

    fn allocate(&self, w: &gtk::Widget, width: i32, height: i32) {
        if let Some(page) = w.first_child() {
            let used = shelf_width(width);
            page.allocate((width - used) / 2, 0, used, height);
        }
    }
}
const RECENT_LIMIT: usize = 40;
const HISTORY_LIMIT: usize = 50;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Kitaplık kenar çubuğunun sürüklenerek ayarlanabilen genişlik sınırları.
const SIDEBAR_MIN_W: f64 = 180.0;
const SIDEBAR_MAX_W: f64 = 520.0;
pub const SUPPORTED: &[&str] = &["pdf", "epub", "md", "markdown", "docx", "pptx", "xps", "oxps", "cbz", "fb2", "mobi"];

/// Klasör renk paleti (Samsung Notes'a yakın tonlar).
pub const PALETTE: &[(&str, &str, &str)] = &[
    ("blue", "Mavi", "#4F7BD9"),
    ("green", "Yeşil", "#1E9E7C"),
    ("brown", "Kahverengi", "#8A7466"),
    ("periwinkle", "Lavanta", "#8FA3F0"),
    ("yellow", "Sarı", "#F2C12E"),
    ("orange", "Mercan", "#E8704F"),
    ("purple", "Mor", "#B05FC4"),
    ("red", "Kırmızı", "#E0453C"),
    ("pink", "Pembe", "#E86A9A"),
    ("gray", "Gri", "#8D8F94"),
];

const MONTHS: &[&str] = &["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
const MONTHS_SHORT: &[&str] = &["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"];

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn display_name(path: &str) -> String {
    let p = Path::new(path);
    if is_supported(p) {
        p.file_stem().and_then(|s| s.to_str()).unwrap_or(path).to_string()
    } else {
        p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string()
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn mtime(path: &Path) -> Option<f64> {
    std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

fn data_dir() -> PathBuf {
    glib::user_data_dir().join("readair")
}

pub fn cover_dir() -> PathBuf {
    glib::user_cache_dir().join("readair").join("covers")
}

/// Python sürümüyle aynı kapak adı: yolun SHA-1 özeti.
pub fn cover_path(path: &str) -> PathBuf {
    cover_dir().join(format!("{}.png", glib::compute_checksum_for_string(glib::ChecksumType::Sha1, path).unwrap()))
}

/// Klasör kutucukları ve ağaç ikonları için palet CSS'i.
pub fn palette_css() -> String {
    let mut css = String::new();
    for (id, _, hex) in PALETTE {
        css.push_str(&format!(
            ".folder-c-{id} .folder-back {{ background-color: mix({hex}, black, 0.17); }}\n\
             .folder-c-{id} .folder-front {{ background-image: linear-gradient(to bottom, mix({hex}, white, 0.22), {hex}); }}\n\
             .folder-icon.c-{id} {{ color: {hex}; }}\n\
             .color-dot.c-{id} {{ background-color: {hex}; }}\n"
        ));
    }
    css
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CoverState {
    Ok,
    Missing,
    Failed,
    Stale,
}

/// Çöpe taşınan belge ya da klasörün geri alınması için kitaplık kayıtları.
pub struct Trashed {
    path: PathBuf,
    items: Vec<(String, Value)>,
    /// Klasör ve klasör listesindeki sırası.
    folders: Vec<(usize, Folder)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub color: String,
}

pub struct StoreInner {
    pub folders: Vec<Folder>,
    pub items: Map<String, Value>,
    /// Ana klasör (kanonik yol). `root_set` false ise eski sanal klasörler henüz taşınmadı.
    root: PathBuf,
    root_set: bool,
    save_source: Option<glib::SourceId>,
    listeners: Vec<Rc<dyn Fn()>>,
    /// Belge yolu değişince (taşıma, yeniden adlandırma, kopyaya devretme) çağrılır.
    rename_listeners: Vec<Rc<dyn Fn(&str, &str)>>,
}

/// Varsayılan ana klasör: ~/Documents/readAir.
pub fn default_root() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Documents).unwrap_or_else(|| glib::home_dir().join("Documents")).join("readAir")
}

/// Klasör adı diskte de ad olacağı için geçerli bir dosya adı olmalı (gizli klasörler taranmaz).
fn check_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." || n.contains('/') {
        return Err("Geçersiz klasör adı".into());
    }
    if n.starts_with('.') {
        return Err("Nokta ile başlayan adlar gizli klasör olur".into());
    }
    Ok(n.to_string())
}

/// `dir` içinde `name` adı boşsa onu, doluysa "ad (2).uzantı" gibi boş bir ad verir.
fn unique_path(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|c| !c.exists())
        .unwrap()
}

/// İki dosyanın içeriği bayt bayt aynı mı (boyutu farklıysa okumadan hayır).
fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = match fa.read(&mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return true;
        }
        if fb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

/// Dosyayı önce gizli geçici bir ada kopyalar, bitince asıl adına çevirir: yarım kopya
/// kitaplıkta görünmez.
fn copy_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.readair-part", dest.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    if let Err(e) = std::fs::copy(src, &tmp).and_then(|_| std::fs::rename(&tmp, dest)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Yalnız belge olmayan dosyalar (ör. Markdown'ın `img/` resimleri) içeren klasör: kitaplıkta
/// klasör olarak gösterilmez. Boş klasör (kullanıcının yeni açtığı) gösterilir.
fn is_asset_dir(dir: &Path, depth: usize) -> bool {
    fn walk(dir: &Path, depth: usize, has_file: &mut bool) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else { return true };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_file() {
                if is_supported(&e.path()) {
                    return false;
                }
                *has_file = true;
            } else if ft.is_dir() && depth > 0 && !walk(&e.path(), depth - 1, has_file) {
                return false;
            }
        }
        true
    }
    let mut has_file = false;
    walk(dir, depth, &mut has_file) && has_file
}

/// Markdown kopyalanınca göreli yolla bağlı resimleri de aynı göreli yere kopyalar ki kopyada
/// görünsünler. Klasörün dışına çıkan (`..`) yollar ve hedefte zaten olan dosyalar atlanır.
fn copy_markdown_images(src: &Path, dest_dir: &Path) {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "md" | "markdown") {
        return;
    }
    let Some(base) = src.parent() else { return };
    if base == dest_dir {
        return;
    }
    for rel in crate::convert::markdown_images(src) {
        let rel = Path::new(&rel);
        if !rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            continue;
        }
        let (from, to) = (base.join(rel), dest_dir.join(rel));
        if !from.is_file() || to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = copy_file(&from, &to) {
            eprintln!("readair: {} kopyalanamadı: {e}", from.display());
        }
    }
}

/// Ev çöpünde (freedesktop Trash) `orig` yolundan atılmış en son öğeyi eski yerine taşır.
fn untrash(orig: &Path) -> Result<(), String> {
    let trash = glib::user_data_dir().join("Trash");
    let mut best: Option<(String, PathBuf, PathBuf)> = None;
    for e in std::fs::read_dir(trash.join("info")).map_err(|e| e.to_string())?.flatten() {
        let info = e.path();
        let Some(name) = info.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".trashinfo")) else { continue };
        let Ok(text) = std::fs::read_to_string(&info) else { continue };
        let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        let Some(p) = field("Path=").and_then(|p| glib::Uri::unescape_string(p, None::<&str>)) else { continue };
        if Path::new(p.as_str()) != orig {
            continue;
        }
        let date = field("DeletionDate=").unwrap_or("").to_string();
        if best.as_ref().map_or(true, |b| date > b.0) {
            best = Some((date, trash.join("files").join(name), info.clone()));
        }
    }
    let (_, file, info) = best.ok_or("çöpte bulunamadı")?;
    if let Some(parent) = orig.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&file, orig).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(info);
    Ok(())
}

/// Dosyayı freedesktop çöp düzenine göre atar: ev diskindekiler ev çöpüne, başka disktekiler o
/// diskin kendi çöpüne (`.Trash-<uid>`) gider.
fn trash(path: &Path) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let fail = |e: std::io::Error| format!("Çöpe taşınamadı: {e}");
    let dev = std::fs::symlink_metadata(path).map_err(fail)?.dev();
    let home = glib::user_data_dir().join("Trash");
    std::fs::create_dir_all(&home).map_err(fail)?;
    // Üst dizin (bağlama noktası) çöpünde yol o dizine göre yazılır.
    let (dir, shown) = if std::fs::metadata(&home).map_err(fail)?.dev() == dev {
        (home, path.to_path_buf())
    } else {
        let mut top = path.parent().unwrap_or(path);
        while let Some(up) = top.parent().filter(|u| std::fs::metadata(u).is_ok_and(|m| m.dev() == dev)) {
            top = up;
        }
        let uid = unsafe { libc::getuid() };
        (top.join(format!(".Trash-{uid}")), path.strip_prefix(top).unwrap_or(path).to_path_buf())
    };
    let (files, infos) = (dir.join("files"), dir.join("info"));
    std::fs::create_dir_all(&files).map_err(fail)?;
    std::fs::create_dir_all(&infos).map_err(fail)?;
    let name = path.file_name().ok_or("Çöpe taşınamadı: dosya adı yok")?.to_string_lossy().into_owned();
    let (stem, ext) = match name.split_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let when = glib::DateTime::now_local().and_then(|d| d.format("%Y-%m-%dT%H:%M:%S")).map(|s| s.to_string()).unwrap_or_default();
    let uri = glib::path_to_uri(&shown);
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={when}\n", uri.strip_prefix("file://").unwrap_or(&uri));
    for n in 1..10_000 {
        let name = if n == 1 { name.clone() } else { format!("{stem}.{n}{ext}") };
        let info = infos.join(format!("{name}.trashinfo"));
        if files.join(&name).symlink_metadata().is_ok() {
            continue;
        }
        // Bilgi dosyası önce ve yalnız yoksa yaratılır: ad böylece ayrılmış olur.
        let mut f = match std::fs::File::create_new(&info) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(fail(e)),
        };
        let done = f.write_all(text.as_bytes()).and_then(|_| std::fs::rename(path, files.join(&name)));
        return done.map_err(|e| {
            let _ = std::fs::remove_file(&info);
            fail(e)
        });
    }
    Err("Çöpe taşınamadı: uygun ad bulunamadı".into())
}

#[derive(Clone)]
pub struct LibraryStore(pub Rc<RefCell<StoreInner>>);

impl LibraryStore {
    pub fn load() -> LibraryStore {
        let mut folders = Vec::new();
        let mut items = Map::new();
        let mut root = None;
        if let Ok(text) = std::fs::read_to_string(data_dir().join("library.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                for (i, f) in v.get("folders").and_then(|f| f.as_array()).cloned().unwrap_or_default().iter().enumerate() {
                    let (Some(id), Some(name)) = (f.get("id").and_then(|x| x.as_str()), f.get("name").and_then(|x| x.as_str())) else {
                        continue;
                    };
                    let color = f
                        .get("color")
                        .and_then(|c| c.as_str())
                        .filter(|c| PALETTE.iter().any(|p| p.0 == *c))
                        .unwrap_or(PALETTE[i % PALETTE.len()].0);
                    folders.push(Folder {
                        id: id.into(),
                        name: name.into(),
                        parent: f.get("parent").and_then(|p| p.as_str()).map(str::to_string),
                        color: color.into(),
                    });
                }
                if let Some(obj) = v.get("items").and_then(|i| i.as_object()) {
                    items = obj.clone();
                }
                root = v.get("root").and_then(|r| r.as_str()).map(PathBuf::from);
            }
        }
        let root_set = root.is_some();
        let root = root.unwrap_or_else(default_root);
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        LibraryStore(Rc::new(RefCell::new(StoreInner {
            folders,
            items,
            root,
            root_set,
            save_source: None,
            listeners: Vec::new(),
            rename_listeners: Vec::new(),
        })))
    }

    pub fn connect_renamed(&self, f: impl Fn(&str, &str) + 'static) {
        self.0.borrow_mut().rename_listeners.push(Rc::new(f));
    }

    /// Açılışta: eski sanal klasörleri bir kez ana klasöre taşır, sonra diski tarar.
    pub fn init_root(&self) {
        if !self.0.borrow().root_set {
            self.migrate();
        }
        self.sync();
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.0.borrow_mut().listeners.push(Rc::new(f));
    }

    fn changed(&self) {
        if self.0.borrow().save_source.is_none() {
            let this = self.clone();
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                this.0.borrow_mut().save_source = None;
                this.save_now();
            });
            self.0.borrow_mut().save_source = Some(id);
        }
        let listeners: Vec<_> = self.0.borrow().listeners.clone();
        for l in listeners {
            l();
        }
    }

    pub fn save_now(&self) {
        if let Some(id) = self.0.borrow_mut().save_source.take() {
            id.remove();
        }
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let inner = self.0.borrow();
        let folders: Vec<Value> = inner
            .folders
            .iter()
            .map(|f| json!({"id": f.id, "name": f.name, "parent": f.parent, "color": f.color}))
            .collect();
        let mut v = json!({"folders": folders, "items": Value::Object(inner.items.clone())});
        if inner.root_set {
            v["root"] = json!(inner.root.to_string_lossy());
        }
        let tmp = dir.join("library.json.tmp");
        if std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("library.json"));
        }
    }

    // --- belgeler ---

    pub fn item(&self, path: &str) -> Option<Map<String, Value>> {
        self.0.borrow().items.get(path).and_then(|v| v.as_object().cloned())
    }

    fn num(&self, path: &str, key: &str) -> f64 {
        self.0.borrow().items.get(path).and_then(|v| v.get(key)).and_then(|v| v.as_f64()).unwrap_or(0.0)
    }

    /// Son etkinlik zamanı: açıldıysa açılma, yoksa eklenme zamanı.
    pub fn activity(&self, path: &str) -> f64 {
        let opened = self.num(path, "opened");
        if opened > 0.0 { opened } else { self.num(path, "added") }
    }

    pub fn pages(&self, path: &str) -> usize {
        self.0.borrow().items.get(path).and_then(|v| v.get("pages")).and_then(|v| v.as_u64()).unwrap_or(0) as usize
    }

    /// Belge listesini verilen kitaplık sıralama moduna göre sıralar.
    pub fn sort_docs(&self, docs: &mut [String], mode: &str) {
        let name = |p: &str| display_name(p).to_lowercase();
        match mode {
            "name" => docs.sort_by_key(|p| name(p)),
            "added" => docs.sort_by(|a, b| {
                self.num(b, "added")
                    .partial_cmp(&self.num(a, "added"))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| name(a).cmp(&name(b)))
            }),
            "pages-desc" => docs.sort_by(|a, b| {
                self.pages(b).cmp(&self.pages(a)).then_with(|| name(a).cmp(&name(b)))
            }),
            "pages-asc" => docs.sort_by(|a, b| {
                let (pa, pb) = (self.pages(a), self.pages(b));
                // Sayfa sayısı henüz bilinmeyenler (0) listenin sonunda dursun.
                (pa == 0, pa).cmp(&(pb == 0, pb)).then_with(|| name(a).cmp(&name(b)))
            }),
            _ => docs.sort_by(|a, b| {
                self.activity(b)
                    .partial_cmp(&self.activity(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| name(a).cmp(&name(b)))
            }),
        }
    }

    pub fn paths(&self) -> Vec<String> {
        self.0.borrow().items.keys().cloned().collect()
    }

    pub fn docs_in(&self, folder: Option<&str>) -> Vec<String> {
        self.0
            .borrow()
            .items
            .iter()
            .filter(|(_, v)| v.get("folder").and_then(|f| f.as_str()) == folder)
            .map(|(p, _)| p.clone())
            .collect()
    }

    pub fn doc_folder(&self, path: &str) -> Option<String> {
        self.0.borrow().items.get(path).and_then(|v| v.get("folder")).and_then(|f| f.as_str()).map(str::to_string)
    }

    /// Sabitlenen belgeler, sabitlenme sırasıyla.
    pub fn pinned(&self) -> Vec<String> {
        let mut v: Vec<(String, f64)> = self
            .0
            .borrow()
            .items
            .iter()
            .filter_map(|(p, v)| v.get("pinned").and_then(|t| t.as_f64()).map(|t| (p.clone(), t)))
            .collect();
        v.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        v.into_iter().map(|(p, _)| p).collect()
    }

    pub fn is_pinned(&self, path: &str) -> bool {
        self.num(path, "pinned") > 0.0
    }

    pub fn set_pinned(&self, path: &str, pinned: bool) {
        {
            let mut inner = self.0.borrow_mut();
            let Some(item) = inner.items.get_mut(path).and_then(|v| v.as_object_mut()) else { return };
            if pinned {
                item.insert("pinned".into(), json!(now()));
            } else {
                item.shift_remove("pinned");
            }
        }
        self.changed();
    }

    /// Belgeyi sabitlenenlerde `index` konumuna koyar (konum, belge henüz yerinden
    /// alınmamış listeye göredir); sabitli değilse sabitler.
    pub fn pin_at(&self, path: &str, index: usize) {
        let mut order = self.pinned();
        let mut index = index.min(order.len());
        if let Some(j) = order.iter().position(|p| p == path) {
            order.remove(j);
            if j < index {
                index -= 1;
            }
        }
        order.insert(index, path.to_string());
        {
            let mut inner = self.0.borrow_mut();
            if !inner.items.contains_key(path) {
                return;
            }
            for (i, p) in order.iter().enumerate() {
                if let Some(item) = inner.items.get_mut(p).and_then(|v| v.as_object_mut()) {
                    item.insert("pinned".into(), json!((i + 1) as f64));
                }
            }
        }
        self.changed();
    }

    pub fn add(&self, path: &str, folder: Option<&str>) -> bool {
        let added = {
            let mut inner = self.0.borrow_mut();
            if let Some(item) = inner.items.get_mut(path).and_then(|v| v.as_object_mut()) {
                if let Some(f) = folder {
                    item.insert("folder".into(), json!(f));
                }
                false
            } else {
                inner.items.insert(
                    path.to_string(),
                    json!({"folder": folder, "added": now(), "opened": 0, "pages": 0, "title": ""}),
                );
                true
            }
        };
        self.changed();
        added
    }

    /// Açılan belgenin okuma bilgisi. Ana klasör dışındaki dosyalar kitaplığa girmez.
    pub fn opened(&self, path: &str, pages: usize, title: &str) {
        if !self.in_root(path) {
            return;
        }
        // Ana klasörde olup henüz taranmamış bir dosya kendi klasörüne girer.
        let folder = Path::new(path).parent().and_then(|d| self.dir_folder(d)).flatten();
        {
            let mut inner = self.0.borrow_mut();
            let entry = inner.items.entry(path.to_string()).or_insert_with(|| json!({"folder": folder, "added": now()}));
            if let Some(item) = entry.as_object_mut() {
                item.insert("opened".into(), json!(now()));
                item.insert("pages".into(), json!(pages));
                item.insert("title".into(), json!(title));
            }
        }
        self.changed();
    }

    /// Kaydı kaldırır. Ana klasördeki belge kitaplığın kendi dosyası olduğundan çöpe de taşınır;
    /// o zaman geri almak için gereken bilgi döner.
    pub fn remove(&self, path: &str) -> Result<Option<Trashed>, String> {
        let mut trashed = None;
        if self.in_root(path) && Path::new(path).exists() {
            let snap = self.snapshot(Path::new(path), &HashSet::new());
            trash(Path::new(path))?;
            trashed = Some(snap);
        }
        self.forget(path);
        Ok(trashed)
    }

    /// `path` altındaki kayıtların ve `folders` klasörlerinin çöpe taşımadan önceki hâli.
    fn snapshot(&self, path: &Path, folders: &HashSet<String>) -> Trashed {
        let inner = self.0.borrow();
        Trashed {
            path: path.to_path_buf(),
            items: inner.items.iter().filter(|(k, _)| Path::new(k).starts_with(path)).map(|(k, v)| (k.clone(), v.clone())).collect(),
            folders: inner.folders.iter().enumerate().filter(|(_, f)| folders.contains(&f.id)).map(|(i, f)| (i, f.clone())).collect(),
        }
    }

    /// Çöpe taşınanı eski yerine geri getirir; klasör kimlikleri, renkleri, sabitlemeler ve okuma
    /// bilgileri de geri gelir.
    pub fn restore(&self, t: &Trashed) -> Result<(), String> {
        let name = t.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if t.path.exists() {
            return Err(format!("“{name}” geri alınamadı: aynı adda bir dosya var"));
        }
        untrash(&t.path).map_err(|e| format!("“{name}” geri alınamadı ({e}); Dosyalar → Çöp'ten geri yükleyebilirsin"))?;
        {
            let mut inner = self.0.borrow_mut();
            for (i, f) in &t.folders {
                if !inner.folders.iter().any(|x| x.id == f.id) {
                    let at = (*i).min(inner.folders.len());
                    inner.folders.insert(at, f.clone());
                }
            }
            for (k, v) in &t.items {
                if !inner.items.contains_key(k) {
                    inner.items.insert(k.clone(), v.clone());
                }
            }
        }
        self.sync();
        self.changed();
        Ok(())
    }

    fn forget(&self, path: &str) {
        let removed = self.0.borrow_mut().items.shift_remove(path).is_some();
        if removed {
            let _ = std::fs::remove_file(cover_path(path));
            self.changed();
        }
    }

    pub fn set_cover_result(&self, path: &str, ok: bool, pages: usize, title: &str) -> bool {
        let mut pages_changed = false;
        {
            let mut inner = self.0.borrow_mut();
            let Some(item) = inner.items.get_mut(path).and_then(|v| v.as_object_mut()) else { return false };
            if ok {
                item.shift_remove("cover_failed");
                if pages > 0 {
                    let prev = item.get("pages").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    if prev != pages {
                        item.insert("pages".into(), json!(pages));
                        pages_changed = true;
                    }
                }
                if !title.is_empty() && item.get("title").and_then(|t| t.as_str()).unwrap_or("").is_empty() {
                    item.insert("title".into(), json!(title));
                }
            } else {
                item.insert("cover_failed".into(), json!(mtime(Path::new(path))));
            }
        }
        self.save_now();
        pages_changed
    }

    pub fn cover_state(&self, path: &str) -> CoverState {
        let Some(m) = mtime(Path::new(path)) else { return CoverState::Missing };
        let failed = self.0.borrow().items.get(path).and_then(|v| v.get("cover_failed")).and_then(|f| f.as_f64());
        if failed.map(|f| (f - m).abs() < 1e-3).unwrap_or(false) {
            return CoverState::Failed;
        }
        match mtime(&cover_path(path)) {
            Some(c) if c >= m => CoverState::Ok,
            _ => CoverState::Stale,
        }
    }

    // --- klasörler ---

    pub fn folders(&self) -> Vec<Folder> {
        self.0.borrow().folders.clone()
    }

    pub fn folder(&self, id: &str) -> Option<Folder> {
        self.0.borrow().folders.iter().find(|f| f.id == id).cloned()
    }

    pub fn children(&self, parent: Option<&str>) -> Vec<Folder> {
        self.0.borrow().folders.iter().filter(|f| f.parent.as_deref() == parent).cloned().collect()
    }

    /// Kökten bu klasöre kadar olan zincir (yol çubuğu için).
    pub fn ancestry(&self, id: &str) -> Vec<Folder> {
        let mut chain = Vec::new();
        let mut cur = self.folder(id);
        while let Some(f) = cur {
            if chain.iter().any(|c: &Folder| c.id == f.id) {
                break;
            }
            cur = f.parent.as_deref().and_then(|p| self.folder(p));
            chain.push(f);
        }
        chain.reverse();
        chain
    }

    /// Klasördeki öğe sayısı: alt klasörler + belgeler (Samsung Notes gibi).
    pub fn item_count(&self, id: &str) -> usize {
        self.children(Some(id)).len() + self.docs_in(Some(id)).len()
    }

    fn is_descendant(&self, id: &str, ancestor: &str) -> bool {
        self.ancestry(id).iter().any(|f| f.id == ancestor)
    }

    pub fn create_folder(&self, name: &str, parent: Option<&str>) -> Result<String, String> {
        let name = check_name(name)?;
        let base = match parent {
            Some(p) => self.folder_dir(p).ok_or("Üst klasör bulunamadı")?,
            None => self.root(),
        };
        let dir = base.join(&name);
        if dir.exists() {
            return Err(format!("“{name}” adında bir klasör zaten var"));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("Klasör oluşturulamadı: {e}"))?;
        let id = self.insert_folder(&name, parent);
        self.changed();
        Ok(id)
    }

    fn insert_folder(&self, name: &str, parent: Option<&str>) -> String {
        let id = glib::uuid_string_random().replace('-', "")[..10].to_string();
        let mut inner = self.0.borrow_mut();
        let color = PALETTE[inner.folders.len() % PALETTE.len()].0.to_string();
        inner.folders.push(Folder { id: id.clone(), name: name.into(), parent: parent.map(str::to_string), color });
        id
    }

    fn update_folder(&self, id: &str, f: impl FnOnce(&mut Folder)) {
        if let Some(folder) = self.0.borrow_mut().folders.iter_mut().find(|x| x.id == id) {
            f(folder);
        }
        self.changed();
    }

    pub fn rename_folder(&self, id: &str, name: &str) -> Result<(), String> {
        let name = check_name(name)?;
        let old = self.folder_dir(id).ok_or("Klasör bulunamadı")?;
        let new = old.with_file_name(&name);
        if new == old {
            return Ok(());
        }
        self.move_dir(&old, &new)?;
        self.update_folder(id, |f| f.name = name);
        Ok(())
    }

    pub fn set_folder_color(&self, id: &str, color: &str) {
        self.update_folder(id, |f| f.color = color.into());
    }

    /// Klasörü başka bir klasörün altına taşır (kendi altına taşınamaz); diskte de taşınır.
    pub fn move_folder(&self, id: &str, parent: Option<&str>) -> Result<(), String> {
        if let Some(p) = parent {
            if p == id || self.is_descendant(p, id) {
                return Err("Klasör kendi içine taşınamaz".into());
            }
        }
        self.reparent_dir(id, parent)?;
        self.update_folder(id, |f| f.parent = parent.map(str::to_string));
        Ok(())
    }

    /// Klasörün diskteki yerini `parent`ın altına taşır (zaten oradaysa bir şey yapmaz).
    fn reparent_dir(&self, id: &str, parent: Option<&str>) -> Result<(), String> {
        let f = self.folder(id).ok_or("Klasör bulunamadı")?;
        if f.parent.as_deref() == parent {
            return Ok(());
        }
        let old = self.folder_dir(id).ok_or("Klasör bulunamadı")?;
        let base = match parent {
            Some(p) => self.folder_dir(p).ok_or("Üst klasör bulunamadı")?,
            None => self.root(),
        };
        self.move_dir(&old, &base.join(&f.name))
    }

    /// Klasörü diskte taşır/yeniden adlandırır ve içindeki belgelerin kayıtlarını yeni yola aktarır.
    fn move_dir(&self, old: &Path, new: &Path) -> Result<(), String> {
        // Yalnızca büyük/küçük harf değişiyorsa (aynı klasör) üzerine yazma sayılmaz.
        let same = std::fs::canonicalize(new).ok().as_deref() == Some(old);
        if new.exists() && !same {
            let name = new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return Err(format!("Orada “{name}” adında bir klasör zaten var"));
        }
        std::fs::rename(old, new).map_err(|e| format!("Klasör taşınamadı: {e}"))?;
        self.rekey_prefix(old, new);
        Ok(())
    }

    /// Klasörü `target`ın önüne ya da arkasına, onunla aynı üst klasöre taşır
    /// (kendi altına taşınamaz).
    pub fn place_folder(&self, id: &str, target: &str, after: bool) -> Result<(), String> {
        let t = self.folder(target).ok_or("Klasör bulunamadı")?;
        if id == target {
            return Ok(());
        }
        if t.parent.as_deref().is_some_and(|p| p == id || self.is_descendant(p, id)) {
            return Err("Klasör kendi içine taşınamaz".into());
        }
        self.reparent_dir(id, t.parent.as_deref())?;
        {
            let mut inner = self.0.borrow_mut();
            let Some(pos) = inner.folders.iter().position(|f| f.id == id) else { return Ok(()) };
            let mut f = inner.folders.remove(pos);
            f.parent = t.parent.clone();
            let tpos = inner.folders.iter().position(|x| x.id == target).unwrap_or(inner.folders.len());
            inner.folders.insert(if after { tpos + 1 } else { tpos }, f);
        }
        self.changed();
        Ok(())
    }

    /// Klasörü içindekilerle birlikte çöpe taşır; geri almak için gereken bilgi döner.
    pub fn delete_folder(&self, id: &str) -> Result<Trashed, String> {
        let dir = self.folder_dir(id).ok_or("Klasör bulunamadı")?;
        let gone = {
            let inner = self.0.borrow();
            let mut gone: HashSet<String> = HashSet::from([id.to_string()]);
            // Alt klasörler: ebeveyni silinenler kümesinde olanlar, sabit noktaya kadar.
            loop {
                let more: Vec<String> = inner
                    .folders
                    .iter()
                    .filter(|f| !gone.contains(&f.id) && f.parent.as_ref().is_some_and(|p| gone.contains(p)))
                    .map(|f| f.id.clone())
                    .collect();
                if more.is_empty() {
                    break;
                }
                gone.extend(more);
            }
            gone
        };
        let snap = self.snapshot(&dir, &gone);
        if dir.exists() {
            trash(&dir)?;
        }
        {
            let mut inner = self.0.borrow_mut();
            inner.folders.retain(|f| !gone.contains(&f.id));
            inner.items.retain(|k, _| !Path::new(k).starts_with(&dir));
        }
        self.changed();
        Ok(snap)
    }

    // --- ana klasör ---

    pub fn root(&self) -> PathBuf {
        self.0.borrow().root.clone()
    }

    /// Yol ana klasörün içinde mi (kitaplığın kendi dosyası mı)?
    pub fn in_root(&self, path: &str) -> bool {
        let root = &self.0.borrow().root;
        let p = Path::new(path);
        p.starts_with(root) && p != root
    }

    /// Klasörün diskteki yolu: ana klasör + kökten bu klasöre kadar olan adlar.
    pub fn folder_dir(&self, id: &str) -> Option<PathBuf> {
        let chain = self.ancestry(id);
        if chain.last().map(|f| f.id.as_str()) != Some(id) {
            return None;
        }
        Some(chain.iter().fold(self.root(), |dir, f| dir.join(&f.name)))
    }

    /// Diskteki bir klasörün kitaplıktaki karşılığı: ana klasör = `Some(None)`.
    fn dir_folder(&self, dir: &Path) -> Option<Option<String>> {
        let rel = dir.strip_prefix(self.root()).ok()?;
        let mut cur: Option<String> = None;
        for part in rel.components() {
            let name = part.as_os_str().to_str()?;
            cur = Some(self.children(cur.as_deref()).into_iter().find(|f| f.name == name)?.id);
        }
        Some(cur)
    }

    /// Belge kaydını yeni yola aktarır (kapak ve okuma konumu da taşınır).
    fn rekey(&self, old: &str, new: &str) {
        {
            let mut inner = self.0.borrow_mut();
            if let Some(v) = inner.items.shift_remove(old) {
                inner.items.insert(new.to_string(), v);
            }
        }
        let _ = std::fs::rename(cover_path(old), cover_path(new));
        let listeners = self.0.borrow().rename_listeners.clone();
        for l in listeners {
            l(old, new);
        }
    }

    fn rekey_prefix(&self, old: &Path, new: &Path) {
        let moved: Vec<(String, String)> = self
            .paths()
            .into_iter()
            .filter_map(|k| {
                let rel = Path::new(&k).strip_prefix(old).ok()?.to_path_buf();
                Some((k.clone(), new.join(rel).to_string_lossy().into_owned()))
            })
            .collect();
        for (o, n) in moved {
            self.rekey(&o, &n);
        }
    }

    /// Ana klasörü diskten yeniden okur: yeni klasörler ve belgeler eklenir, diskten
    /// kalkanlar kitaplıktan da kalkar. Ana klasör yoksa (ör. takılı olmayan disk) hiçbir şey
    /// silinmez.
    pub fn sync(&self) {
        let root = self.root();
        if !root.is_dir() {
            return;
        }
        const MAX_DEPTH: usize = 16;
        let mut changed = false;
        let mut alive: HashSet<String> = HashSet::new();
        let mut files: Vec<(String, Option<String>)> = Vec::new();
        let mut stack: Vec<(PathBuf, Option<String>, usize)> = vec![(root.clone(), None, 0)];
        while let Some((dir, id, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut subdirs = Vec::new();
            for e in entries.flatten() {
                let Ok(name) = e.file_name().into_string() else { continue };
                // Sembolik bağlantılar izlenmez (döngü ve "bağımsız kopya" güvencesi için).
                let Ok(ft) = e.file_type() else { continue };
                if name.starts_with('.') {
                    continue;
                }
                if ft.is_dir() {
                    subdirs.push(name);
                } else if ft.is_file() && is_supported(&e.path()) {
                    files.push((e.path().to_string_lossy().into_owned(), id.clone()));
                }
            }
            if depth >= MAX_DEPTH {
                continue;
            }
            subdirs.sort();
            for name in subdirs {
                if is_asset_dir(&dir.join(&name), MAX_DEPTH - depth) {
                    continue;
                }
                let existing = self.0.borrow().folders.iter().find(|f| f.parent == id && f.name == name).map(|f| f.id.clone());
                let fid = existing.unwrap_or_else(|| {
                    changed = true;
                    self.insert_folder(&name, id.as_deref())
                });
                alive.insert(fid.clone());
                stack.push((dir.join(&name), Some(fid), depth + 1));
            }
        }
        {
            let mut inner = self.0.borrow_mut();
            let before = inner.folders.len();
            inner.folders.retain(|f| alive.contains(&f.id));
            changed |= inner.folders.len() != before;
            let mut seen = HashSet::new();
            for (path, folder) in files {
                match inner.items.get_mut(&path).and_then(|v| v.as_object_mut()) {
                    Some(item) => {
                        if item.get("folder").and_then(|f| f.as_str()) != folder.as_deref() {
                            item.insert("folder".into(), json!(folder));
                            changed = true;
                        }
                    }
                    None => {
                        let added = mtime(Path::new(&path)).unwrap_or_else(now);
                        inner.items.insert(path.clone(), json!({"folder": folder, "added": added, "opened": 0, "pages": 0, "title": ""}));
                        changed = true;
                    }
                }
                seen.insert(path);
            }
            // Kitaplık yalnız ana klasördeki dosyalardır: diskten kalkanlar ve dışarıdaki
            // (eski sürümlerde yalnızca açıldığı için kaydedilmiş) dosyalar düşer.
            let gone: Vec<String> = inner.items.keys().filter(|k| !Path::new(k.as_str()).starts_with(&root) || !seen.contains(*k)).cloned().collect();
            for k in &gone {
                inner.items.shift_remove(k);
                let _ = std::fs::remove_file(cover_path(k));
            }
            changed |= !gone.is_empty();
        }
        if changed {
            self.changed();
        }
    }

    /// Ana klasörü değiştirir: eski ana klasörün klasör ve belge kayıtları bırakılır, yenisi taranır.
    pub fn set_root(&self, root: &Path) {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        {
            let mut inner = self.0.borrow_mut();
            if inner.root == root && inner.root_set {
                return;
            }
            let old = inner.root.clone();
            inner.items.retain(|k, _| !Path::new(k).starts_with(&old));
            inner.folders.clear();
            inner.root = root;
            inner.root_set = true;
        }
        self.sync();
        self.changed();
    }

    /// Dışarıdan açılan dosyanın kitaplıktaki aynı içerikli kopyası (birden çoksa en son
    /// kullanılanı); yoksa yolun kendisi.
    pub fn resolve(&self, path: &str) -> String {
        if self.in_root(path) {
            return path.to_string();
        }
        let Ok(size) = std::fs::metadata(path).map(|m| m.len()) else { return path.to_string() };
        let mut candidates: Vec<String> = self
            .paths()
            .into_iter()
            .filter(|k| self.in_root(k) && std::fs::metadata(k).is_ok_and(|m| m.len() == size))
            .collect();
        candidates.sort_by(|a, b| self.activity(b).partial_cmp(&self.activity(a)).unwrap_or(std::cmp::Ordering::Equal));
        candidates.into_iter().find(|c| same_content(Path::new(path), Path::new(c))).unwrap_or_else(|| path.to_string())
    }

    /// Dosyayı klasöre (`None`: ana klasörün köküne, Ana Menü) kopyalar. Klasörde aynı içerikli
    /// dosya varsa kopyalamaz (`false`). Kaynak ana klasör dışındaysa okuma konumu kopyaya
    /// devredilir: bundan sonra o belge kitaplıktaki kopyadır.
    pub fn copy_in(&self, src: &str, folder: Option<&str>) -> Result<(String, bool), String> {
        let dir = match folder {
            Some(f) => self.folder_dir(f).ok_or("Klasör bulunamadı")?,
            None => self.root(),
        };
        let src_path = Path::new(src);
        let name = src_path.file_name().ok_or("Geçersiz dosya")?;
        if !src_path.is_file() {
            return Err(format!("“{}” bulunamadı", display_name(src)));
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                if e.file_type().is_ok_and(|t| t.is_file()) && is_supported(&p) && same_content(src_path, &p) {
                    copy_markdown_images(src_path, &dir);
                    return Ok((p.to_string_lossy().into_owned(), false));
                }
            }
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("Klasör oluşturulamadı: {e}"))?;
        let dest = unique_path(&dir, name);
        copy_file(src_path, &dest).map_err(|e| format!("“{}” kopyalanamadı: {e}", display_name(src)))?;
        copy_markdown_images(src_path, &dir);
        let dest = dest.to_string_lossy().into_owned();
        if !self.in_root(src) {
            self.rekey(src, &dest);
        }
        {
            let mut inner = self.0.borrow_mut();
            let item = inner.items.entry(dest.clone()).or_insert_with(|| json!({"added": now(), "opened": 0, "pages": 0, "title": ""}));
            if let Some(item) = item.as_object_mut() {
                item.insert("folder".into(), json!(folder));
            }
        }
        self.changed();
        Ok((dest, true))
    }

    /// Ana klasördeki bir belgeyi diskte başka bir klasöre taşır (`None`: ana klasörün kökü).
    pub fn move_into(&self, path: &str, folder: Option<&str>) -> Result<String, String> {
        let dir = match folder {
            Some(f) => self.folder_dir(f).ok_or("Klasör bulunamadı")?,
            None => self.root(),
        };
        let p = Path::new(path);
        if p.parent() == Some(dir.as_path()) {
            return Ok(path.to_string());
        }
        let dest = unique_path(&dir, p.file_name().ok_or("Geçersiz dosya")?);
        std::fs::rename(p, &dest).map_err(|e| format!("“{}” taşınamadı: {e}", display_name(path)))?;
        let dest = dest.to_string_lossy().into_owned();
        self.rekey(path, &dest);
        if let Some(item) = self.0.borrow_mut().items.get_mut(&dest).and_then(|v| v.as_object_mut()) {
            item.insert("folder".into(), json!(folder));
        }
        self.changed();
        Ok(dest)
    }

    /// Eski sürümün sanal klasörlerini ana klasöre bir kez taşır. Bir klasörün belgeleri zaten
    /// ana klasördeki tek bir klasörde duruyorsa o klasör uygulamadaki adıyla yeniden
    /// adlandırılır; dışarıdaki belgeler klasöre kopyalanır, artık var olmayanların kaydı kalkar.
    fn migrate(&self) {
        let dir = data_dir();
        let _ = std::fs::copy(dir.join("library.json"), dir.join("library.json.before-root"));
        let root = self.root();
        if std::fs::create_dir_all(&root).is_err() {
            return;
        }
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        {
            let mut inner = self.0.borrow_mut();
            inner.root = root.clone();
            inner.root_set = true;
        }
        let mut order = self.folders();
        order.sort_by_key(|f| self.ancestry(&f.id).len());
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        for f in &order {
            let Some(target) = self.folder_dir(&f.id) else { continue };
            if !target.exists() {
                let dirs: HashSet<PathBuf> = self
                    .docs_in(Some(&f.id))
                    .iter()
                    .map(Path::new)
                    .filter(|p| p.is_file() && p.starts_with(&root))
                    .filter_map(|p| p.parent().map(Path::to_path_buf))
                    .collect();
                if let [d] = dirs.into_iter().collect::<Vec<_>>().as_slice() {
                    if d.parent() == target.parent() && !claimed.contains(d) {
                        let _ = self.move_dir(d, &target);
                    }
                }
                let _ = std::fs::create_dir_all(&target);
            }
            claimed.insert(target);
        }
        let outside: Vec<(String, String)> = self
            .paths()
            .into_iter()
            .filter(|p| !Path::new(p).starts_with(&root))
            .filter_map(|p| self.doc_folder(&p).map(|f| (p, f)))
            .collect();
        for (path, folder) in outside {
            if Path::new(&path).is_file() {
                if let Err(e) = self.copy_in(&path, Some(&folder)) {
                    eprintln!("readair: geçiş: {e}");
                }
            } else {
                eprintln!("readair: geçiş: bulunamadı, kaydı kaldırıldı: {path}");
                self.0.borrow_mut().items.shift_remove(&path);
            }
        }
        self.save_now();
    }
}

// ----------------------------------------------------------------------
// Kapak widget'ı
// ----------------------------------------------------------------------

#[derive(Default)]
pub struct CoverData {
    texture: RefCell<Option<gdk::Texture>>,
}

impl gtk::Imp for CoverData {
    fn measure(&self, _w: &gtk::Widget, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32) {
        let s = if orientation == gtk::Orientation::Horizontal { CARD_W } else { CARD_H };
        (s, s)
    }

    fn draw(&self, w: &gtk::Widget, s: &mut gtk::Snapshot) {
        let Some(tex) = self.texture.borrow().clone() else { return };
        let (w, h) = (w.width() as f32, w.height() as f32);
        let (tw, th) = (tex.width() as f32, tex.height() as f32);
        let scale = (w / tw).max(h / th);
        let (dw, dh) = (tw * scale, th * scale);
        // Belgenin başlığı görünsün: üstten hizalı kırpma.
        s.push_clip(&graphene::Rect::new(0.0, 0.0, w, h));
        s.append_scaled_texture(&tex, gsk::ScalingFilter::Linear, &graphene::Rect::new((w - dw) / 2.0, 0.0, dw, dh));
        s.pop();
    }
}

gtk::widget_class!(CoverView, CoverData, gtk::Widget);

impl CoverView {
    fn new() -> Self {
        CoverView::from_widget(gtk::Widget::create(&["CoverView", "Widget"], "widget", Box::<CoverData>::default(), vec![]))
    }

    fn set_texture(&self, tex: gdk::Texture) {
        *self.d().texture.borrow_mut() = Some(tex);
        self.queue_draw();
    }
}

fn load_cover(path: &str, picture: &CoverView, stack: &gtk::Stack) {
    let file = cover_path(path);
    if file.exists() {
        if let Ok(tex) = gdk::Texture::from_filename(&file) {
            picture.set_texture(tex);
            stack.set_visible_child_name("picture");
        }
    }
}

// ----------------------------------------------------------------------
// Tarih yardımcıları
// ----------------------------------------------------------------------

fn local(ts: f64) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_local(ts as i64).ok()
}

/// Zaman grubu: "Bu hafta", "Bu ay", "Eylül", "Eylül 2025"; sıralama anahtarıyla.
fn time_group(ts: f64) -> (i64, String) {
    let (Some(d), Ok(today)) = (local(ts), glib::DateTime::now_local()) else { return (0, "Daha eski".into()) };
    let same_year = d.year() == today.year();
    if same_year && d.week_of_year() == today.week_of_year() && (today.day_of_year() - d.day_of_year()).abs() < 8 {
        return (i64::MAX, "Bu hafta".into());
    }
    if same_year && d.month() == today.month() {
        return (i64::MAX - 1, "Bu ay".into());
    }
    let key = (d.year() as i64) * 12 + d.month() as i64;
    let month = MONTHS[(d.month() - 1) as usize];
    (key, if same_year { month.to_string() } else { format!("{month} {}", d.year()) })
}

fn short_date(ts: f64) -> String {
    let (Some(d), Ok(today)) = (local(ts), glib::DateTime::now_local()) else { return String::new() };
    let m = MONTHS_SHORT[(d.month() - 1) as usize];
    if d.year() == today.year() { format!("{} {m}", d.day_of_month()) } else { format!("{} {m} {}", d.day_of_month(), d.year()) }
}

// ----------------------------------------------------------------------
// Görünüm
// ----------------------------------------------------------------------

/// Klavye odağı `container` içindeyse bırakır. Odaktaki satır ya da kart yeniden kurulurken
/// kaldırılınca GTK odağı ağaçtan kopmuş widget'ta tutuyor, tuşlar pencereye hiç ulaşmıyordu
/// (kitaplıkta Ctrl+F, Ctrl+O… çalışmıyordu). Odak içerideyse true döner.
fn release_focus_within(container: &gtk::Widget) -> bool {
    let Some(root) = container.root() else { return false };
    let inside = root.focus().is_some_and(|f| &f == container || f.is_ancestor(container));
    if inside {
        root.set_focus(None::<&gtk::Widget>);
    }
    inside
}

/// Klasörün başka bir klasöre bırakıldığı yer: içine, önüne ya da arkasına.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DropZone {
    Into,
    Before,
    After,
}

pub trait Host {
    fn toast(&self, text: &str);
    fn toast_undo(&self, text: &str, undo: Box<dyn Fn()>);
    fn open_file(&self, path: &str, nav_list: Option<Vec<String>>);
    fn request_covers(&self, jobs: Vec<(PathBuf, PathBuf, f32)>);
    fn window(&self) -> gtk::Window;
    fn file_filters(&self) -> Vec<gtk::FileFilter>;
}

/// Seçili görünüm: "all", "recent", "folders" (kök = Ana Menü) ya da klasör kimliği.
/// Okuyucudan dönünce kitaplığın kaldığı yer.
#[derive(Clone, Debug)]
pub struct NavState {
    selected: String,
    expanded: HashSet<String>,
    history: Vec<String>,
}

impl Default for NavState {
    fn default() -> Self {
        Self { selected: "folders".into(), expanded: HashSet::new(), history: Vec::new() }
    }
}

pub struct LibraryInner {
    pub widget: adw::OverlaySplitView,
    store: LibraryStore,
    settings: Settings,
    host: RefCell<Option<Rc<dyn Host>>>,
    selected: RefCell<String>,
    filter: RefCell<String>,
    expanded: RefCell<HashSet<String>>,
    /// Geri düğmesinin döneceği görünümler, en yenisi sonda.
    history: RefCell<Vec<String>>,
    back: gio::SimpleAction,
    /// Son gezinme anı: klasöre çift tıklama açılan dalı geri kapatmasın.
    navigated: Cell<Option<Instant>>,
    listbox: gtk::ListBox,
    side_scroller: gtk::ScrolledWindow,
    search_bar: gtk::SearchBar,
    search_entry: gtk::SearchEntry,
    page: gtk::Box,
    scroller: gtk::ScrolledWindow,
    rebuilding: Cell<bool>,
    refresh_source: RefCell<Option<glib::SourceId>>,
    row_keys: RefCell<Vec<(gtk::ListBoxRow, String)>>,
    cards: RefCell<Vec<(String, CoverView, gtk::Stack, gtk::Label)>>,
    /// Ekranda görünen sırayla belgeler (okuyucuda komşu dosyaya geçiş için).
    visible_docs: RefCell<Vec<String>>,
    sort_btn: gtk::MenuButton,
    /// Test: son çöpe taşıma (`op_for_tests` "undo" ile geri alınır).
    last_trashed: RefCell<Option<Trashed>>,
    /// İçeriğin üst çubukları (başlık, sekme çubuğu, arama).
    content: adw::ToolbarView,
}

#[derive(Clone)]
pub struct LibraryView(pub Rc<LibraryInner>);

const DOC_PREFIX: &str = "doc:";
const FOLDER_PREFIX: &str = "folder:";
/// Kenar çubuğundaki sabitlenmiş belge satırlarının anahtarı.
const PIN_PREFIX: &str = "pin:";
/// Kenar çubuğunda klasör ağacını açıp kapatan "Klasörler" satırı.
const FOLDERS_TOGGLE: &str = "folders-toggle";

impl LibraryView {
    pub fn new(store: LibraryStore, settings: Settings, menu_button: gtk::MenuButton) -> LibraryView {
        // Kenar çubuğu
        let listbox = gtk::ListBox::new();
        listbox.add_css_class("navigation-sidebar");
        listbox.add_css_class("library-nav");
        let side_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        side_box.append(&listbox);
        let brand = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        brand.add_css_class("library-brand");
        brand.append(&gtk::Image::builder().icon_name(crate::APP_ID).pixel_size(32).build());
        brand.append(&gtk::Label::new(Some(crate::APP_NAME)));
        let side_header = adw::HeaderBar::builder().show_end_title_buttons(false).title_widget(&gtk::Label::new(None)).build();
        side_header.pack_start(&brand);
        let side = adw::ToolbarView::new();
        side.add_top_bar(&side_header);
        let side_scroller = gtk::ScrolledWindow::builder().child(&side_box).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        side.set_content(Some(&side_scroller));

        // İçerik
        let sidebar_btn = gtk::ToggleButton::builder().icon_name("sidebar-show-symbolic").tooltip_text("Kenar Çubuğu (F9)").build();
        let new_tab_btn = gtk::Button::builder().icon_name("tab-new-symbolic").tooltip_text("Yeni Sekme (Ctrl+T)").action_name("win.new-tab").build();
        let sort_menu = gio::Menu::new();
        sort_menu.append(Some("Son Kullanıma Göre"), Some("lib.sort::recent"));
        sort_menu.append(Some("Ada Göre"), Some("lib.sort::name"));
        sort_menu.append(Some("Eklenme Tarihi"), Some("lib.sort::added"));
        sort_menu.append(Some("Sayfa Sayısı (Çok → Az)"), Some("lib.sort::pages-desc"));
        sort_menu.append(Some("Sayfa Sayısı (Az → Çok)"), Some("lib.sort::pages-asc"));
        let sort_btn = gtk::MenuButton::builder().icon_name("view-sort-descending-symbolic").menu_model(&sort_menu).tooltip_text("Sırala").build();
        let search_entry = gtk::SearchEntry::builder().placeholder_text("Bu görünümde ara").width_chars(8).max_width_chars(34).build();
        let search_bar = gtk::SearchBar::builder().child(&search_entry).build();
        search_bar.connect_entry(&search_entry);
        let search_btn = gtk::ToggleButton::builder().icon_name("system-search-symbolic").tooltip_text("Bu görünümde ara (Ctrl+F)").build();
        search_btn.bind_property("active", &search_bar, "search-mode-enabled").bidirectional().build();
        let header = adw::HeaderBar::builder().title_widget(&gtk::Label::new(None)).build();
        let back_btn = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text("Geri (Alt+←)").action_name("lib.back").build();
        sidebar_btn.add_css_class("sidebar-toggle");
        header.pack_start(&back_btn);
        header.pack_start(&sidebar_btn);
        header.pack_end(&menu_button);
        header.pack_end(&sort_btn);
        header.pack_end(&search_btn);
        header.pack_start(&new_tab_btn);

        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.add_css_class("library-page");
        let shelf = gtk::Widget::create(&["Shelf", "Widget"], "shelf", Box::new(Shelf), vec![]);
        page.set_parent(&shelf);
        let scroller = gtk::ScrolledWindow::builder().child(&shelf).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
        let content = adw::ToolbarView::new();
        content.add_top_bar(&header);
        content.add_top_bar(&search_bar);
        content.set_content(Some(&scroller));
        // Kenar çubuğu genişliği: içeriğin sol kenarındaki ince tutamaç sürüklenerek değişir.
        let handle = gtk::Box::builder().width_request(5).halign(gtk::Align::Start).build();
        handle.add_css_class("sidebar-handle");
        handle.set_cursor_from_name(Some("col-resize"));
        handle.set_tooltip_text(Some("Genişliği değiştirmek için sürükle"));
        let content_overlay = gtk::Overlay::builder().child(&content).build();
        content_overlay.add_overlay(&handle);

        let widget = adw::OverlaySplitView::builder()
            .sidebar(&side)
            .content(&content_overlay)
            .min_sidebar_width(220.0)
            .max_sidebar_width(300.0)
            .sidebar_width_fraction(0.24)
            .show_sidebar(settings.bool("library_sidebar"))
            .build();
        widget.bind_property("show-sidebar", &sidebar_btn, "active").bidirectional().sync_create().build();
        {
            let s = settings.clone();
            widget.connect_show_sidebar_notify(move |w| {
                if !w.is_collapsed() {
                    s.set("library_sidebar", w.shows_sidebar());
                }
            });
        }
        let grip = handle.clone();
        widget.connect_show_sidebar_notify(move |w| grip.set_visible(w.shows_sidebar() && !w.is_collapsed()));
        handle.set_visible(widget.shows_sidebar());
        let saved = settings.f64("library_sidebar_width");
        if saved > 0.0 {
            widget.set_min_sidebar_width(saved);
            widget.set_max_sidebar_width(saved);
        }
        {
            let drag = gtk::GestureDrag::new();
            let width = Rc::new(Cell::new(0.0));
            let (split, w2) = (widget.downgrade(), width.clone());
            drag.connect_drag_update(move |g, _, _| {
                // Tutamaç kenarla birlikte kaydığı için konum bölünmüş görünüme göre ölçülür.
                let (Some(split), Some(h), Some((x, y))) = (split.upgrade(), g.widget(), Some(g.position())) else { return };
                if split.is_collapsed() { return; }
                let Some(p) = h.compute_point(&split, &graphene::Point::new(x as f32, y as f32)) else { return };
                let w = (p.x() as f64).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W.min((split.width() - 460) as f64).max(SIDEBAR_MIN_W));
                w2.set(w);
                split.set_min_sidebar_width(w);
                split.set_max_sidebar_width(w);
            });
            let s = settings.clone();
            drag.connect_drag_end(move |_, _, _| {
                if width.get() > 0.0 {
                    s.set("library_sidebar_width", width.get());
                }
            });
            handle.add_controller(drag);
        }

        let inner = Rc::new(LibraryInner {
            widget,
            store: store.clone(),
            settings: settings.clone(),
            host: RefCell::new(None),
            selected: RefCell::new("folders".into()),
            filter: RefCell::new(String::new()),
            expanded: RefCell::new(HashSet::new()),
            history: RefCell::new(Vec::new()),
            back: gio::SimpleAction::new("back", None),
            navigated: Cell::new(None),
            listbox: listbox.clone(),
            side_scroller: side_scroller.clone(),
            search_bar: search_bar.clone(),
            search_entry: search_entry.clone(),
            page,
            scroller,
            rebuilding: Cell::new(false),
            refresh_source: RefCell::new(None),
            row_keys: RefCell::new(Vec::new()),
            cards: RefCell::new(Vec::new()),
            visible_docs: RefCell::new(Vec::new()),
            sort_btn,
            last_trashed: RefCell::new(None),
            content: content.clone(),
        });
        let view = LibraryView(inner);

        let weak = Rc::downgrade(&view.0);
        listbox.connect_row_selected(move |_, row| {
            let (Some(inner), Some(row)) = (weak.upgrade(), row) else { return };
            if inner.rebuilding.get() {
                return;
            }
            let key = inner.row_keys.borrow().iter().find(|(r, _)| r == row).map(|(_, k)| k.clone());
            if let Some(k) = key {
                LibraryView(inner).navigate(&k);
            }
        });
        // Sabitlenmiş belge satırları seçilmez; tıklayınca belge açılır.
        let weak = Rc::downgrade(&view.0);
        listbox.connect_row_activated(move |_, row| {
            let Some(inner) = weak.upgrade() else { return };
            let key = inner.row_keys.borrow().iter().find(|(r, _)| r == row).map(|(_, k)| k.clone());
            if let Some(path) = key.as_deref().and_then(|k| k.strip_prefix(PIN_PREFIX)) {
                if inner.widget.is_collapsed() {
                    inner.widget.set_show_sidebar(false);
                }
                let pinned = inner.store.pinned();
                let list = (pinned.len() > 1).then_some(pinned);
                LibraryView(inner).open_with_list(path, list);
            } else if key.as_deref() == Some(FOLDERS_TOGGLE) {
                // Yalnızca kenar çubuğundaki klasör ağacını açar/kapatır; içerik değişmez.
                let open = inner.settings.bool("library_folders_open");
                inner.settings.set("library_folders_open", !open);
                let weak = Rc::downgrade(&inner);
                glib::idle_add_local_once(move || {
                    if let Some(inner) = weak.upgrade() {
                        LibraryView(inner).rebuild_sidebar();
                    }
                });
            } else if let Some(id) = key.filter(|k| *k == *inner.selected.borrow() && !inner.store.children(Some(k)).is_empty()) {
                // Seçili klasöre yeniden basmak dalını açar/kapatır (ilk basışta `navigate` açar).
                if inner.navigated.get().is_some_and(|t| t.elapsed() < DOUBLE_CLICK) {
                    return;
                }
                let weak = Rc::downgrade(&inner);
                glib::idle_add_local_once(move || {
                    if let Some(inner) = weak.upgrade() {
                        LibraryView(inner).toggle_branch(&id);
                    }
                });
            }
        });
        // Sağ tık: kenar çubuğunda yeni klasör, içerikte boş yerde yeni klasör / belge ekle.
        for (scroller, side) in [(&side_scroller, true), (&view.0.scroller, false)] {
            let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
            let weak = Rc::downgrade(&view.0);
            click.connect_pressed(move |g, _, x, y| {
                let (Some(inner), Some(w)) = (weak.upgrade(), g.widget()) else { return };
                let v = LibraryView(inner);
                let menu = if side { v.sidebar_menu(&w, x, y) } else { v.page_menu(&w, x, y) };
                if let Some(menu) = menu {
                    v.popup(&menu, &w, x, y);
                }
            });
            scroller.add_controller(click);
        }
        let weak = Rc::downgrade(&view.0);
        search_entry.connect_search_changed(move |e| {
            if let Some(inner) = weak.upgrade() {
                *inner.filter.borrow_mut() = e.text().trim().to_string();
                LibraryView(inner).refresh();
            }
        });
        let drop = gtk::DropTarget::with(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(&view.0);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(inner), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            let v = LibraryView(inner);
            let folder = v.current_folder();
            v.add_paths(&paths, folder.as_deref());
            true
        });
        view.0.scroller.add_controller(drop);

        view.setup_actions();
        let weak = Rc::downgrade(&view.0);
        store.connect_changed(move || {
            if let Some(inner) = weak.upgrade() {
                LibraryView(inner).schedule_refresh();
            }
        });
        let weak = Rc::downgrade(&view.0);
        settings.connect_changed(move |key| {
            if key == "library_sort" {
                if let Some(inner) = weak.upgrade() {
                    LibraryView(inner).refresh();
                }
            }
        });
        view.rebuild_sidebar();
        view
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.0.host.borrow_mut() = Some(host);
        self.refresh();
    }

    fn host(&self) -> Option<Rc<dyn Host>> {
        self.0.host.borrow().clone()
    }

    /// Pencerenin sekme çubuğunu başlığın hemen altına (aramanın üstüne) yerleştirir.
    pub fn add_tab_bar(&self, bar: &adw::TabBar) {
        let i = &self.0;
        i.content.remove(&i.search_bar);
        i.content.add_top_bar(bar);
        i.content.add_top_bar(&i.search_bar);
    }

    pub fn widget(&self) -> &adw::OverlaySplitView {
        &self.0.widget
    }

    pub fn nav_state(&self) -> NavState {
        NavState {
            selected: self.0.selected.borrow().clone(),
            expanded: self.0.expanded.borrow().clone(),
            history: self.0.history.borrow().clone(),
        }
    }

    pub fn restore_nav_state(&self, state: NavState) {
        *self.0.selected.borrow_mut() = state.selected;
        *self.0.expanded.borrow_mut() = state.expanded;
        *self.0.history.borrow_mut() = state.history;
        self.rebuild_sidebar();
    }

    fn setup_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, ptype: Option<&glib::VariantTy>, f: Box<dyn Fn(&LibraryView, Option<&glib::Variant>)>| {
            let a = gio::SimpleAction::new(name, ptype);
            let weak = Rc::downgrade(&self.0);
            a.connect_activate(move |_, p| {
                if let Some(inner) = weak.upgrade() {
                    f(&LibraryView(inner), p);
                }
            });
            group.add_action(&a);
        };
        let s = |p: Option<&glib::Variant>| p.and_then(|v| v.get::<String>()).unwrap_or_default();
        add("add", None, Box::new(|v, _| v.add_files()));
        add("choose-root", None, Box::new(|v, _| v.choose_root()));
        add("new-folder", None, Box::new(|v, _| {
            let parent = v.current_folder();
            v.new_folder(parent, None);
        }));
        add("new-root-folder", None, Box::new(|v, _| v.new_folder(None, None)));
        add("new-subfolder", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.new_folder(Some(s(p)), None)));
        add("pin", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.0.store.set_pinned(&s(p), true)));
        add("unpin", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.0.store.set_pinned(&s(p), false)));
        add("open", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.open(&s(p))));
        add("open-folder", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.navigate(&s(p))));
        add(
            "move",
            Some(glib::VariantTy::new("(ss)").unwrap()),
            Box::new(|v, p| {
                if let Some((path, folder)) = p.and_then(|p| p.get::<(String, String)>()) {
                    v.move_doc(&path, &folder);
                }
            }),
        );
        add("reveal", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.reveal(&s(p))));
        add("remove", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.remove(&s(p))));
        add("rename-folder", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.rename_folder(&s(p))));
        add("color-folder", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.color_folder(&s(p))));
        add("delete-folder", Some(glib::VariantTy::STRING), Box::new(move |v, p| v.delete_folder(&s(p))));
        let sort = gio::SimpleAction::new_stateful("sort", Some(glib::VariantTy::STRING), &self.0.settings.str("library_sort").to_variant());
        let st = self.0.settings.clone();
        sort.connect_change_state(move |a, v| {
            if let Some(v) = v {
                a.set_state(v);
                st.set("library_sort", v.get::<String>().unwrap_or_default());
            }
        });
        group.add_action(&sort);
        let weak = Rc::downgrade(&self.0);
        self.0.back.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                LibraryView(inner).go_back();
            }
        });
        group.add_action(&self.0.back);
        self.0.widget.insert_action_group("lib", Some(&group));
    }

    /// Ctrl+F: kitaplık aramasını açar.
    pub fn start_search(&self) {
        self.0.search_bar.set_search_mode(true);
        self.0.search_entry.grab_focus();
        self.0.search_entry.select_region(0, -1);
    }

    pub fn search_open_for_tests(&self) -> String {
        let focus = self.0.search_entry.root().and_then(|r| r.focus()).map(|f| f.is_ancestor(&self.0.search_entry) || f == *self.0.search_entry.upcast_ref::<gtk::Widget>());
        format!("arama çubuğu açık={} odak aramada={:?}", self.0.search_bar.is_search_mode(), focus)
    }

    /// Kenar çubuğunda klasörün dalını açar/kapatır; içerik değişmez.
    fn toggle_branch(&self, id: &str) {
        {
            let mut e = self.0.expanded.borrow_mut();
            if !e.remove(id) {
                e.insert(id.to_string());
            }
        }
        self.rebuild_sidebar();
    }

    /// Geri düğmesinin hedefi: önceki görünüm; geçmiş boşsa üst klasör ya da Ana Menü.
    fn back_target(&self) -> Option<String> {
        let sel = self.0.selected.borrow();
        let store = &self.0.store;
        let exists = |k: &str| matches!(k, "all" | "recent" | "folders") || store.folder(k).is_some();
        if let Some(k) = self.0.history.borrow().iter().rev().find(|k| **k != *sel && exists(k)) {
            return Some(k.clone());
        }
        let chain = store.ancestry(&sel);
        match chain.len() {
            0 | 1 => (*sel != "folders").then(|| "folders".to_string()),
            n => Some(chain[n - 2].id.clone()),
        }
    }

    pub fn go_back(&self) {
        let Some(target) = self.back_target() else { return };
        {
            // Silinmiş klasörler de hedefle birlikte geçmişten düşer.
            let mut h = self.0.history.borrow_mut();
            let at = h.iter().rposition(|k| *k == target).unwrap_or(0);
            h.truncate(at);
        }
        self.show(&target);
    }

    pub fn navigate(&self, key: &str) {
        {
            let sel = self.0.selected.borrow();
            let mut h = self.0.history.borrow_mut();
            if *sel != key {
                h.push(sel.clone());
                if h.len() > HISTORY_LIMIT {
                    h.remove(0);
                }
            }
        }
        self.show(key);
    }

    fn show(&self, key: &str) {
        self.0.navigated.set(Some(Instant::now()));
        if self.0.widget.is_collapsed() {
            self.0.widget.set_show_sidebar(false);
        }
        *self.0.selected.borrow_mut() = key.to_string();
        // Seçilen klasörün atalarını ağaçta aç.
        if !matches!(key, "all" | "recent" | "folders") {
            // Samsung Notes gibi: seçilen klasörün dalı ve ataları ağaçta açılır.
            let chain = self.0.store.ancestry(key);
            let mut exp = self.0.expanded.borrow_mut();
            for f in &chain {
                exp.insert(f.id.clone());
            }
        }
        self.rebuild_sidebar();
        self.refresh();
        self.0.scroller.vadjustment().set_value(0.0);
    }

    // ------------------------------------------------------------------
    // Kenar çubuğu
    // ------------------------------------------------------------------

    fn nav_row(icon: &str, icon_classes: &[&str], title: &str, count: Option<usize>, depth: usize, expander: Option<(bool, Box<dyn Fn()>)>) -> gtk::ListBoxRow {
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        bx.set_margin_start((depth.saturating_sub(1) * 14) as i32);
        match expander {
            Some((open, toggle)) => {
                let b = gtk::Button::builder().icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }).valign(gtk::Align::Center).build();
                b.add_css_class("flat");
                b.add_css_class("tree-expander");
                b.connect_clicked(move |_| toggle());
                bx.append(&b);
            }
            None if depth > 0 => bx.append(&gtk::Box::builder().width_request(18).build()),
            None => {}
        }
        let img = gtk::Image::from_icon_name(icon);
        for c in icon_classes {
            img.add_css_class(c);
        }
        bx.append(&img);
        bx.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let c = gtk::Label::new(count.filter(|n| *n > 0).map(|c| c.to_string()).as_deref());
        for cl in ["nav-count", "numeric"] {
            c.add_css_class(cl);
        }
        bx.append(&c);
        let row = gtk::ListBoxRow::builder().child(&bx).build();
        row.add_css_class("library-row");
        row
    }

    fn rebuild_sidebar(&self) {
        let inner = &self.0;
        inner.rebuilding.set(true);
        let had_focus = release_focus_within(inner.listbox.upcast_ref());
        while let Some(child) = inner.listbox.first_child() {
            inner.listbox.remove(&child);
        }
        let store = &inner.store;
        let recent_count = store.paths().iter().filter(|p| store.num(p, "opened") > 0.0).count().min(RECENT_LIMIT);
        let home = Self::nav_row("go-home-symbolic", &[], "Ana Menü", None, 0, None);
        self.attach_drop(home.upcast_ref(), None);
        let mut rows: Vec<(gtk::ListBoxRow, String)> = vec![
            (home, "folders".into()),
            (Self::nav_row("view-grid-symbolic", &[], "Tüm Belgeler", Some(store.paths().len()), 0, None), "all".into()),
            (Self::nav_row("document-open-recent-symbolic", &[], "Son Kullanılanlar", Some(recent_count), 0, None), "recent".into()),
        ];
        // Boşken de başlığın tamamı bırakma hedefidir.
        let pinned = store.pinned();
        let title = Self::nav_row("readair-pin", &[], "Sabitlenenler", Some(pinned.len()), 0, None);
        title.set_selectable(false);
        title.set_activatable(false);
        title.set_focusable(false);
        title.add_css_class("pinned-title");
        self.attach_pin_drop(title.upcast_ref(), None);
        rows.push((title, "pinned-title".into()));
        for (i, p) in pinned.iter().enumerate() {
            let row = Self::nav_row("x-office-document-symbolic", &[], &display_name(p), None, 0, None);
            row.set_selectable(false);
            row.set_tooltip_text(Some(p));
            self.attach_pin_drop(row.upcast_ref(), Some(i));
            let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
            let key = format!("{DOC_PREFIX}{p}");
            drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&key.to_value())));
            let r = row.downgrade();
            drag.connect_drag_begin(move |src, _| {
                if let Some(r) = r.upgrade() {
                    src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&r))), 20, 20);
                }
            });
            row.add_controller(drag);
            rows.push((row, format!("{PIN_PREFIX}{p}")));
        }
        let folders_open = inner.settings.bool("library_folders_open");
        let folder_count = store.children(None).len();
        let folders_row = Self::nav_row(
            if folder_count == 0 { "folder-symbolic" } else if folders_open { "pan-down-symbolic" } else { "pan-end-symbolic" },
            &[],
            "Klasörler",
            Some(folder_count),
            0,
            None,
        );
        folders_row.set_selectable(false);
        folders_row.add_css_class("folders-toggle");
        if folder_count > 0 {
            folders_row.set_tooltip_text(Some(if folders_open { "Klasörleri gizle" } else { "Klasörleri göster" }));
        } else {
            folders_row.set_activatable(false);
            folders_row.set_focusable(false);
        }
        self.attach_drop(folders_row.upcast_ref(), None);
        rows.push((folders_row, FOLDERS_TOGGLE.into()));

        // Klasör ağacı (açık dallar)
        fn walk(view: &LibraryView, parent: Option<&str>, depth: usize, rows: &mut Vec<(gtk::ListBoxRow, String)>) {
            let store = &view.0.store;
            for f in store.children(parent) {
                let has_children = !store.children(Some(&f.id)).is_empty();
                let open = view.0.expanded.borrow().contains(&f.id);
                let expander = has_children.then(|| {
                    let weak = Rc::downgrade(&view.0);
                    let id = f.id.clone();
                    let toggle: Box<dyn Fn()> = Box::new(move || {
                        if let Some(inner) = weak.upgrade() {
                            LibraryView(inner).toggle_branch(&id);
                        }
                    });
                    (open, toggle)
                });
                let icon = if open { "folder-open-symbolic" } else { "folder-symbolic" };
                let color_class = format!("c-{}", f.color);
                let row = LibraryView::nav_row(icon, &["folder-icon", &color_class], &f.name, Some(store.item_count(&f.id)), depth + 1, expander);
                view.attach_folder_drop(row.upcast_ref(), Some(f.id.clone()), Some(gtk::Orientation::Vertical));
                view.attach_folder_drag(row.upcast_ref(), &f.id);
                let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
                let weak = Rc::downgrade(&view.0);
                let (id, row2) = (f.id.clone(), row.clone());
                click.connect_pressed(move |_, _, x, y| {
                    if let Some(inner) = weak.upgrade() {
                        LibraryView(inner).folder_menu(&id, row2.upcast_ref(), x, y);
                    }
                });
                row.add_controller(click);
                rows.push((row, f.id.clone()));
                if open {
                    walk(view, Some(&f.id), depth + 1, rows);
                }
            }
        }
        if folders_open {
            walk(self, None, 0, &mut rows);
        }

        let selected = inner.selected.borrow().clone();
        let valid = rows.iter().any(|(_, k)| *k == selected);
        if !valid {
            // Seçili klasör daraltılmış bir dalda (ya da kapalı klasör ağacında) kalmış olabilir.
            if store.folder(&selected).is_none() {
                *inner.selected.borrow_mut() = "folders".into();
            }
        }
        let selected = inner.selected.borrow().clone();
        let mut sel_row = None;
        for (row, key) in &rows {
            inner.listbox.append(row);
            if *key == selected {
                sel_row = Some(row.clone());
            }
        }
        inner.listbox.select_row(sel_row.as_ref());
        if had_focus {
            if let Some(r) = &sel_row {
                r.grab_focus();
            }
        }
        *inner.row_keys.borrow_mut() = rows;
        inner.rebuilding.set(false);
    }

    /// Sabitlenenlere belge bırakma hedefi. `index`: bu satırdaki sabitlenmiş belgenin sırası
    /// (üst yarısına bırakılırsa önüne, alt yarısına bırakılırsa arkasına); `None`: sona.
    fn attach_pin_drop(&self, widget: &gtk::Widget, index: Option<usize>) {
        let target = gtk::DropTarget::with(glib::Type::STRING, gdk::DragAction::MOVE | gdk::DragAction::COPY);
        let below = Rc::new(Cell::new(false));
        let mark = {
            let (w, below) = (widget.clone(), below.clone());
            move |y: f64| {
                if index.is_some() {
                    below.set(y > w.height() as f64 / 2.0);
                    w.remove_css_class(if below.get() { "drop-above" } else { "drop-below" });
                    w.add_css_class(if below.get() { "drop-below" } else { "drop-above" });
                } else {
                    w.add_css_class("drop-hover");
                }
                gdk::DragAction::MOVE
            }
        };
        let m = mark.clone();
        target.connect_enter(move |_, _, y| m(y));
        target.connect_motion(move |_, _, y| mark(y));
        let clear = |w: &gtk::Widget| {
            for c in ["drop-hover", "drop-above", "drop-below"] {
                w.remove_css_class(c);
            }
        };
        let w = widget.clone();
        target.connect_leave(move |_| clear(&w));
        let weak = Rc::downgrade(&self.0);
        let w = widget.clone();
        target.connect_drop(move |_, value, _, _| {
            clear(&w);
            let (Some(inner), Ok(key)) = (weak.upgrade(), value.get::<String>()) else { return false };
            let Some(path) = key.strip_prefix(DOC_PREFIX) else { return false };
            let at = match index {
                Some(i) => i + usize::from(below.get()),
                None => usize::MAX,
            };
            inner.store.pin_at(path, at);
            true
        });
        widget.add_controller(target);
    }

    /// Belge ya da klasör bırakılabilecek hedef (klasör = None: kök).
    fn attach_drop(&self, widget: &gtk::Widget, folder: Option<String>) {
        self.attach_folder_drop(widget, folder, None);
    }

    /// `edges` verilirse (klasör satırı: dikey, klasör kutucuğu: yatay) sürüklenen klasör hedefin
    /// kenarına bırakılınca içine değil önüne/arkasına yerleşir; ortasına bırakılınca içine girer.
    /// Belgeler her zaman içine bırakılır.
    fn attach_folder_drop(&self, widget: &gtk::Widget, folder: Option<String>, edges: Option<gtk::Orientation>) {
        let target = gtk::DropTarget::with(glib::Type::INVALID, gdk::DragAction::MOVE | gdk::DragAction::COPY);
        target.set_types(&[glib::Type::STRING, gdk::FileList::static_type()]);
        target.set_preload(edges.is_some());
        let zone = Rc::new(Cell::new(DropZone::Into));
        const CLASSES: [&str; 5] = ["drop-hover", "drop-above", "drop-below", "drop-left", "drop-right"];
        let mark = {
            let (w, zone) = (widget.clone(), zone.clone());
            move |t: &gtk::DropTarget, x: f64, y: f64| {
                let dragging_folder =
                    t.value().and_then(|v| v.get::<String>().ok()).is_some_and(|k| k.starts_with(FOLDER_PREFIX));
                let z = match edges {
                    Some(o) if dragging_folder => {
                        let (pos, size) = if o == gtk::Orientation::Vertical { (y, w.height()) } else { (x, w.width()) };
                        let size = size as f64;
                        if pos < size * 0.3 {
                            DropZone::Before
                        } else if pos > size * 0.7 {
                            DropZone::After
                        } else {
                            DropZone::Into
                        }
                    }
                    _ => DropZone::Into,
                };
                zone.set(z);
                let class = match (z, edges) {
                    (DropZone::Into, _) => "drop-hover",
                    (DropZone::Before, Some(gtk::Orientation::Vertical)) => "drop-above",
                    (DropZone::After, Some(gtk::Orientation::Vertical)) => "drop-below",
                    (DropZone::Before, _) => "drop-left",
                    (DropZone::After, _) => "drop-right",
                };
                for c in CLASSES {
                    if c != class {
                        w.remove_css_class(c);
                    }
                }
                w.add_css_class(class);
                gdk::DragAction::MOVE
            }
        };
        let m = mark.clone();
        target.connect_enter(move |t, x, y| m(t, x, y));
        target.connect_motion(move |t, x, y| mark(t, x, y));
        let w = widget.clone();
        target.connect_leave(move |_| {
            for c in CLASSES {
                w.remove_css_class(c);
            }
        });
        let weak = Rc::downgrade(&self.0);
        let w = widget.clone();
        target.connect_drop(move |_, value, _, _| {
            for c in CLASSES {
                w.remove_css_class(c);
            }
            let Some(inner) = weak.upgrade() else { return false };
            let v = LibraryView(inner);
            if let Ok(key) = value.get::<String>() {
                if let Some(path) = key.strip_prefix(DOC_PREFIX) {
                    v.move_doc(path, folder.as_deref().unwrap_or(""));
                    return true;
                }
                if let Some(id) = key.strip_prefix(FOLDER_PREFIX) {
                    let res = match (folder.as_deref(), zone.get()) {
                        (Some(t), DropZone::Before | DropZone::After) => v.0.store.place_folder(id, t, zone.get() == DropZone::After),
                        _ => v.0.store.move_folder(id, folder.as_deref()),
                    };
                    if let Err(e) = res {
                        if let Some(h) = v.host() {
                            h.toast(&e);
                        }
                        return false;
                    }
                    if matches!(zone.get(), DropZone::Before | DropZone::After) && folder.is_some() {
                        return true;
                    }
                    if let Some(p) = &folder {
                        v.0.expanded.borrow_mut().insert(p.clone());
                    }
                    return true;
                }
                return false;
            }
            if let Ok(list) = value.get::<gdk::FileList>() {
                let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
                v.add_paths(&paths, folder.as_deref());
                return true;
            }
            false
        });
        widget.add_controller(target);
    }

    fn attach_folder_drag(&self, widget: &gtk::Widget, id: &str) {
        let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        let key = format!("{FOLDER_PREFIX}{id}");
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&key.to_value())));
        let w = widget.clone();
        drag.connect_drag_begin(move |src, _| {
            src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&w))), 20, 20);
        });
        widget.add_controller(drag);
    }

    // ------------------------------------------------------------------
    // İçerik sayfası
    // ------------------------------------------------------------------

    fn schedule_refresh(&self) {
        if self.0.refresh_source.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        let id = glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                *inner.refresh_source.borrow_mut() = None;
                let v = LibraryView(inner);
                v.rebuild_sidebar();
                v.refresh();
            }
        });
        *self.0.refresh_source.borrow_mut() = Some(id);
    }

    fn current_folder(&self) -> Option<String> {
        let s = self.0.selected.borrow();
        (!matches!(s.as_str(), "all" | "recent" | "folders")).then(|| s.clone())
    }

    fn matches_filter(&self, text: &str) -> bool {
        let q = self.0.filter.borrow().to_lowercase();
        q.is_empty() || text.to_lowercase().contains(&q)
    }

    pub fn refresh(&self) {
        let inner = &self.0;
        let store = &inner.store;
        release_focus_within(inner.page.upcast_ref());
        while let Some(c) = inner.page.first_child() {
            inner.page.remove(&c);
        }
        inner.cards.borrow_mut().clear();
        inner.visible_docs.borrow_mut().clear();
        let sel = inner.selected.borrow().clone();
        inner.back.set_enabled(self.back_target().is_some());

        let (title, folders, mut docs): (String, Vec<Folder>, Vec<String>) = match sel.as_str() {
            "all" => ("Tüm Belgeler".into(), Vec::new(), store.paths()),
            "recent" => {
                let mut d: Vec<String> = store.paths().into_iter().filter(|p| store.num(p, "opened") > 0.0).collect();
                d.sort_by(|a, b| store.num(b, "opened").partial_cmp(&store.num(a, "opened")).unwrap());
                d.truncate(RECENT_LIMIT);
                ("Son Kullanılanlar".into(), Vec::new(), d)
            }
            "folders" => ("Ana Menü".into(), store.children(None), store.docs_in(None)),
            id => {
                let name = store.folder(id).map(|f| f.name).unwrap_or_else(|| "Klasör".into());
                (name, store.children(Some(id)), store.docs_in(Some(id)))
            }
        };
        let folders: Vec<Folder> = folders.into_iter().filter(|f| self.matches_filter(&f.name)).collect();
        docs.retain(|p| {
            let t = store.item(p).and_then(|i| i.get("title").and_then(|t| t.as_str().map(str::to_string))).unwrap_or_default();
            self.matches_filter(&display_name(p)) || self.matches_filter(&t)
        });

        let empty = docs.is_empty() && folders.is_empty();
        let searching = !inner.filter.borrow().is_empty();
        inner.sort_btn.set_sensitive(sel != "recent" && docs.len() > 1);
        let title = if searching { "Arama Sonuçları".to_string() } else { title };
        let hero = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let heading = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).build();
        hero.add_css_class("library-hero");
        let t = gtk::Label::builder().label(&title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
        t.set_tooltip_text(Some(&title));
        t.add_css_class("hero-title");
        heading.append(&t);
        let mut parts = Vec::new();
        if !folders.is_empty() {
            parts.push(format!("{} klasör", folders.len()));
        }
        if !docs.is_empty() {
            parts.push(format!("{} belge", docs.len()));
        }
        let sub = gtk::Label::builder().label(parts.join("  ·  ")).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
        sub.add_css_class("hero-sub");
        if !empty { heading.append(&sub); }
        hero.append(&heading);
        if !empty && !searching && !matches!(sel.as_str(), "all" | "recent") {
            let create = gtk::Button::builder().icon_name("readair-folder-new").tooltip_text("Yeni Klasör").valign(gtk::Align::Center).action_name("lib.new-folder").build();
            create.add_css_class("create-folder");
            hero.append(&create);
        }
        if !empty && !searching && sel != "recent" {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 7);
            content.append(&gtk::Image::from_icon_name("readair-plus"));
            content.append(&gtk::Label::new(Some("Belge Ekle")));
            let add = gtk::Button::builder().child(&content).valign(gtk::Align::Center).action_name("lib.add").build();
            add.set_tooltip_text(Some(if self.current_folder().is_some() { "Dosyaları bu klasöre kopyala" } else { "Dosyaları ana klasöre kopyala" }));
            add.add_css_class("suggested-action");
            hero.append(&add);
        }
        inner.page.append(&hero);

        // Yol çubuğu (klasör içinde)
        if store.folder(&sel).is_some() {
            inner.page.append(&self.breadcrumb(&sel));
        }

        if !folders.is_empty() {
            let flow = Self::flowbox("folder-grid", folders.len());
            for f in &folders {
                let tile = self.folder_tile(f);
                flow.append(&tile);
            }
            let weak = Rc::downgrade(&self.0);
            let ids: Vec<String> = folders.iter().map(|f| f.id.clone()).collect();
            flow.connect_child_activated(move |_, child| {
                if let (Some(inner), Some(id)) = (weak.upgrade(), ids.get(child.index() as usize)) {
                    LibraryView(inner).navigate(id);
                }
            });
            inner.page.append(&flow);
        }

        // Belgeler, zamana göre gruplu
        if empty {
            inner.page.append(&self.empty_state(&sel));
        } else {
            let mode = if sel == "recent" { "recent".to_string() } else { inner.settings.str("library_sort") };
            let mut groups: Vec<(i64, String, Vec<String>)> = Vec::new();
            match mode.as_str() {
                "name" => {
                    store.sort_docs(&mut docs, "name");
                    if !docs.is_empty() {
                        groups.push((0, "A – Z".into(), docs));
                    }
                }
                "pages-desc" => {
                    store.sort_docs(&mut docs, "pages-desc");
                    if !docs.is_empty() {
                        groups.push((0, "Sayfa Sayısı (Çok → Az)".into(), docs));
                    }
                }
                "pages-asc" => {
                    store.sort_docs(&mut docs, "pages-asc");
                    if !docs.is_empty() {
                        groups.push((0, "Sayfa Sayısı (Az → Çok)".into(), docs));
                    }
                }
                m => {
                    store.sort_docs(&mut docs, m);
                    let ts = |p: &str| if m == "added" { store.num(p, "added") } else { store.activity(p) };
                    for p in docs {
                        let (key, label) = time_group(ts(&p));
                        match groups.iter_mut().find(|g| g.1 == label) {
                            Some(g) => g.2.push(p),
                            None => groups.push((key, label, vec![p])),
                        }
                    }
                    groups.sort_by(|a, b| b.0.cmp(&a.0));
                }
            }
            let mut visible = Vec::new();
            for (_, label, paths) in groups {
                visible.extend(paths.iter().cloned());
                let group = gtk::Box::builder().orientation(gtk::Orientation::Vertical).halign(gtk::Align::Start).build();
                let h = gtk::Label::builder().label(&label).xalign(0.0).wrap(true).build();
                h.add_css_class("section-title");
                group.append(&h);
                let flow = Self::flowbox("library-grid", paths.len());
                for p in &paths {
                    flow.append(&self.doc_card(p, if mode == "added" { store.num(p, "added") } else { store.activity(p) }));
                }
                let weak = Rc::downgrade(&self.0);
                flow.connect_child_activated(move |_, child| {
                    if let (Some(inner), Some(p)) = (weak.upgrade(), paths.get(child.index() as usize)) {
                        LibraryView(inner).open(p);
                    }
                });
                group.append(&flow);
                inner.page.append(&group);
            }
            *inner.visible_docs.borrow_mut() = visible;
        }

        let _ = std::fs::create_dir_all(cover_dir());
        let jobs: Vec<(PathBuf, PathBuf, f32)> = inner
            .cards
            .borrow()
            .iter()
            .filter(|(p, _, _, _)| store.cover_state(p) == CoverState::Stale)
            .map(|(p, _, _, _)| (PathBuf::from(p), cover_path(p), COVER_W))
            .collect();
        if !jobs.is_empty() {
            if let Some(h) = self.host() {
                h.request_covers(jobs);
            }
        }
    }

    /// Sola yaslı kutucuk ızgarası. Satır başına en çok `count` öğe: ızgaranın doğal genişliği
    /// öğe sayısı kadar olsun, az öğe satıra yayılmasın.
    fn flowbox(class: &str, count: usize) -> gtk::FlowBox {
        let flow = gtk::FlowBox::builder()
            .halign(gtk::Align::Start)
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .homogeneous(true)
            .column_spacing(GRID_GAP as u32)
            .row_spacing(if class == "folder-grid" { 4 } else { 14 })
            .min_children_per_line(1)
            .max_children_per_line(count.clamp(1, MAX_COLS as usize) as u32)
            .valign(gtk::Align::Start)
            .vexpand(false)
            .build();
        flow.add_css_class(class);
        flow
    }

    fn breadcrumb(&self, id: &str) -> gtk::Widget {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        bar.add_css_class("breadcrumb");
        bar.set_halign(gtk::Align::Start);
        let home = gtk::Button::builder().icon_name("go-home-symbolic").tooltip_text("Ana Menü").action_name("lib.open-folder").action_target(&"folders".to_variant()).build();
        home.add_css_class("flat");
        self.attach_drop(home.upcast_ref(), None);
        bar.append(&home);
        let chain = self.0.store.ancestry(id);
        let last = chain.len().saturating_sub(1);
        // Derin dizinlerde dar pencerede de son klasör ve üstü erişilebilir.
        if chain.len() > 2 {
            let parents = gio::Menu::new();
            for f in &chain[..chain.len() - 2] {
                let target = f.id.to_variant().print(true);
                parents.append(Some(&f.name), Some(&format!("lib.open-folder({target})")));
            }
            let more = gtk::MenuButton::builder().label("…").tooltip_text("Üst klasörler").menu_model(&parents).build();
            more.add_css_class("flat");
            bar.append(&more);
        }
        for (i, f) in chain.iter().enumerate().skip(chain.len().saturating_sub(2)) {
            let sep = gtk::Image::from_icon_name("pan-end-symbolic");
            sep.add_css_class("crumb-sep");
            bar.append(&sep);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let icon = gtk::Image::from_icon_name("folder-symbolic");
            icon.add_css_class("folder-icon");
            icon.add_css_class(&format!("c-{}", f.color));
            content.append(&icon);
            let label = gtk::Label::builder().label(&f.name).ellipsize(gtk::pango::EllipsizeMode::End).build();
            if i == last {
                label.add_css_class("heading");
            }
            content.append(&label);
            let b = gtk::Button::builder().child(&content).action_name("lib.open-folder").action_target(&f.id.to_variant()).build();
            b.add_css_class("flat");
            b.set_tooltip_text(Some(&f.name));
            if i != last {
                self.attach_drop(b.upcast_ref(), Some(f.id.clone()));
            }
            bar.append(&b);
        }
        bar.upcast()
    }

    fn folder_tile(&self, f: &Folder) -> gtk::Widget {
        // Renk klasör simgesinde kalır, ad her palette aynı kontrastla okunur.
        let base = gtk::Box::builder().width_request(32).height_request(27).build();
        let icon = gtk::Overlay::builder().child(&base).valign(gtk::Align::Center).build();
        let tab = gtk::Box::builder().margin_end(17).build();
        tab.add_css_class("folder-back");
        icon.add_overlay(&tab);
        let back = gtk::Box::builder().margin_top(4).build();
        back.add_css_class("folder-back");
        icon.add_overlay(&back);
        let paper = gtk::Box::builder().margin_start(3).margin_end(3).margin_top(7).build();
        paper.add_css_class("folder-paper");
        icon.add_overlay(&paper);
        let front = gtk::Box::builder().margin_top(10).build();
        front.add_css_class("folder-front");
        icon.add_overlay(&front);

        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).valign(gtk::Align::Center).hexpand(true).build();
        let name = gtk::Label::builder().label(&f.name).xalign(0.0).wrap(true).lines(2)
            .wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).build();
        name.add_css_class("folder-name");
        let count = gtk::Label::builder().label(format!("{} öğe", self.0.store.item_count(&f.id))).xalign(0.0).build();
        count.add_css_class("folder-count");
        body.append(&name);
        body.append(&count);
        let tile = gtk::Box::builder().spacing(10).width_request(CARD_W).height_request(78).halign(gtk::Align::Center).build();
        tile.append(&icon);
        tile.append(&body);
        tile.add_css_class("folder-tile");
        tile.add_css_class(&format!("folder-c-{}", f.color));
        tile.set_tooltip_text(Some(&f.name));

        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let weak = Rc::downgrade(&self.0);
        let (id, t) = (f.id.clone(), tile.clone());
        click.connect_pressed(move |_, _, x, y| {
            if let Some(inner) = weak.upgrade() {
                LibraryView(inner).folder_menu(&id, t.upcast_ref(), x, y);
            }
        });
        tile.add_controller(click);
        self.attach_folder_drop(tile.upcast_ref(), Some(f.id.clone()), Some(gtk::Orientation::Horizontal));
        self.attach_folder_drag(tile.upcast_ref(), &f.id);
        tile.upcast()
    }

    fn doc_card(&self, path: &str, ts: f64) -> gtk::Widget {
        let item = self.0.store.item(path).unwrap_or_default();
        let pages = item.get("pages").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        // Okuyucudaki ilerleme çubuğuyla aynı değer; eski kayıtlarda sayfa konumundan tahmin edilir.
        let missing = !Path::new(path).exists();
        let progress = self.0.settings.file_state(path).and_then(|s| {
            let p = match s.get("progress").and_then(|v| v.as_f64()) {
                Some(p) => p.clamp(0.0, 1.0),
                None => {
                    if pages == 0 {
                        return None;
                    }
                    let page = s.get("page").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let frac = s.get("frac").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    if pages > 1 && page + 1 >= pages { 1.0 } else { (page as f64 + frac) / pages as f64 }
                }
            };
            (!missing && p >= 0.01).then_some(p)
        });

        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).width_request(CARD_W).halign(gtk::Align::Center).valign(gtk::Align::Start).build();
        root.add_css_class("doc-card");
        let picture = CoverView::new();
        let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("pdf").to_uppercase();
        let placeholder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).valign(gtk::Align::Center).build();
        placeholder.add_css_class("cover-placeholder");
        placeholder.append(&gtk::Image::builder().icon_name("x-office-document-symbolic").pixel_size(40).build());
        let ext_label = gtk::Label::new(Some(&ext));
        ext_label.add_css_class("caption-heading");
        placeholder.append(&ext_label);
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        stack.add_named(&placeholder, Some("placeholder"));
        stack.add_named(&picture, Some("picture"));
        let cover = gtk::Overlay::builder().child(&stack).halign(gtk::Align::Center).overflow(gtk::Overflow::Hidden).build();
        cover.add_css_class("book-cover");
        if let Some(p) = progress {
            let bar = gtk::ProgressBar::builder().fraction(p).valign(gtk::Align::End).build();
            bar.add_css_class("book-progress");
            cover.add_overlay(&bar);
        }
        if missing {
            root.add_css_class("missing");
            let badge = gtk::Image::builder().icon_name("dialog-warning-symbolic").halign(gtk::Align::End).valign(gtk::Align::Start).build();
            badge.add_css_class("missing-badge");
            cover.add_overlay(&badge);
        }
        root.append(&cover);
        let title = gtk::Label::builder()
            .label(display_name(path))
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .width_request(CARD_W)
            .build();
        title.add_css_class("doc-title");
        root.append(&title);
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        meta.add_css_class("doc-date");
        let sub = if missing {
            "Dosya bulunamadı".to_string()
        } else if progress.is_some() {
            ext.clone()
        } else {
            format!("{ext}  ·  {}", short_date(ts))
        };
        let date = gtk::Label::builder().label(&sub).xalign(0.0).hexpand(progress.is_none())
            .ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(if progress.is_none() { 1 } else { 9 }).build();
        meta.append(&date);
        let page_badge = gtk::Label::builder().visible(pages > 0 && !missing).build();
        page_badge.add_css_class("numeric");
        page_badge.set_label(&format!("{pages} s."));
        if let Some(p) = progress {
            meta.append(&gtk::Label::new(Some("·")));
            let percent = gtk::Label::builder().label(format!("%{}", (p * 100.0).round())).xalign(0.0).hexpand(true).build();
            percent.add_css_class("doc-percent");
            meta.append(&percent);
        }
        meta.append(&page_badge);
        root.append(&meta);
        let meta_title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let tip = match (meta_title.is_empty(), pages > 0) {
            (true, false) => path.to_string(),
            (true, true) => format!("{pages} sayfa\n{path}"),
            (false, false) => format!("{meta_title}\n{path}"),
            (false, true) => format!("{meta_title} · {pages} sayfa\n{path}"),
        };
        root.set_tooltip_text(Some(&format!("{tip}\n{}", short_date(ts))));

        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let weak = Rc::downgrade(&self.0);
        let (p, r) = (path.to_string(), root.clone());
        click.connect_pressed(move |_, _, x, y| {
            if let Some(inner) = weak.upgrade() {
                LibraryView(inner).card_menu(&p, r.upcast_ref(), x, y);
            }
        });
        root.add_controller(click);
        let long = gtk::GestureLongPress::new();
        let weak = Rc::downgrade(&self.0);
        let (p, r) = (path.to_string(), root.clone());
        long.connect_pressed(move |_, x, y| {
            if let Some(inner) = weak.upgrade() {
                LibraryView(inner).card_menu(&p, r.upcast_ref(), x, y);
            }
        });
        root.add_controller(long);
        let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE | gdk::DragAction::COPY).build();
        let key = format!("{DOC_PREFIX}{path}");
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&key.to_value())));
        let c = cover.clone();
        drag.connect_drag_begin(move |src, _| {
            src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&c))), CARD_W / 2, CARD_H / 2);
        });
        root.add_controller(drag);

        load_cover(path, &picture, &stack);
        self.0.cards.borrow_mut().push((path.to_string(), picture, stack, page_badge));
        root.upcast()
    }

    fn empty_state(&self, sel: &str) -> gtk::Widget {
        let searching = !self.0.filter.borrow().is_empty();
        let (icon, title, desc, button) = if searching {
            ("system-search-symbolic", "Sonuç bulunamadı", "Farklı bir adla ara.", false)
        } else {
            match sel {
                "recent" => ("document-open-recent-symbolic", "Henüz bir şey okumadın", "Kitaplıktan açtığın belgeler burada görünür.", false),
                "all" | "folders" => (
                    crate::APP_ID,
                    "Kitaplığın boş",
                    "Belgelerini buraya sürükle veya eklemek istediğin dosyaları seç.",
                    true,
                ),
                _ => (
                    "folder-symbolic",
                    "Bu klasör boş",
                    "Dosyaları buraya sürükle veya kitaplıktan bu klasöre taşı.",
                    true,
                ),
            }
        };
        let page = adw::StatusPage::builder().icon_name(icon).title(title).description(desc).vexpand(true).build();
        page.add_css_class("library-empty");
        if searching {
            let clear = gtk::Button::builder().label("Aramayı Temizle").halign(gtk::Align::Center).build();
            let weak = Rc::downgrade(&self.0);
            clear.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.search_entry.set_text("");
                    inner.search_entry.grab_focus();
                }
            });
            page.set_child(Some(&clear));
        } else if button {
            let b = gtk::Button::builder().label("Belge Ekle").halign(gtk::Align::Center).action_name("lib.add").build();
            b.set_tooltip_text(Some("Seçtiğin dosyalar kitaplığa kopyalanır"));
            b.add_css_class("suggested-action");
            let actions = gtk::Box::builder().spacing(10).halign(gtk::Align::Center).build();
            if sel != "all" {
                let folder = gtk::Button::builder().label("Yeni Klasör").action_name("lib.new-folder").build();
                actions.append(&folder);
            }
            actions.append(&b);
            page.set_child(Some(&actions));
        }
        page.upcast()
    }

    /// Render iş parçacığından gelen kapak sonucu.
    pub fn on_cover(&self, path: &Path, ok: bool, pages: usize, title: &str) {
        let p = path.to_string_lossy().to_string();
        let pages_changed = self.0.store.set_cover_result(&p, ok, pages, title);
        if ok {
            for (cp, picture, stack, badge) in self.0.cards.borrow().iter() {
                if *cp == p {
                    load_cover(&p, picture, stack);
                    if pages > 0 {
                        badge.set_label(&format!("{pages} s."));
                        badge.set_visible(true);
                    }
                }
            }
            if pages_changed && matches!(self.0.settings.str("library_sort").as_str(), "pages-desc" | "pages-asc") {
                self.schedule_refresh();
            }
        }
    }

    // ------------------------------------------------------------------
    // Menüler ve eylemler
    // ------------------------------------------------------------------

    fn popup(&self, menu: &gio::Menu, widget: &gtk::Widget, x: f64, y: f64) {
        let pop = gtk::PopoverMenu::from_model(Some(menu));
        pop.set_parent(widget);
        pop.set_has_arrow(false);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let target = widget.downgrade();
        widget.add_css_class("menu-open");
        pop.connect_closed(move |p| {
            if let Some(w) = target.upgrade() { w.remove_css_class("menu-open"); }
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    /// Tıklanan noktadaki kenar çubuğu satırının anahtarı.
    fn sidebar_key_at(&self, widget: &gtk::Widget, x: f64, y: f64) -> Option<String> {
        let row = widget.pick(x, y, gtk::PickFlags::DEFAULT)?.ancestor_of::<gtk::ListBoxRow>()?;
        self.0.row_keys.borrow().iter().find(|(r, _)| r == &row).map(|(_, k)| k.clone())
    }

    /// Kenar çubuğunda sağ tık: sabitlenmiş belgede aç / sabitlemeyi kaldır, başka yerde yeni klasör.
    /// Klasör satırlarının kendi menüsü vardır (`None`).
    fn sidebar_menu(&self, widget: &gtk::Widget, x: f64, y: f64) -> Option<gio::Menu> {
        let key = self.sidebar_key_at(widget, x, y);
        let menu = gio::Menu::new();
        match key.as_deref() {
            Some(k) if self.0.store.folder(k).is_some() => return None,
            Some(k) if k.starts_with(PIN_PREFIX) => {
                let v = k[PIN_PREFIX.len()..].to_variant().print(true).to_string();
                menu.append(Some("Aç"), Some(&format!("lib.open({v})")));
                menu.append(Some("Sabitlemeyi Kaldır"), Some(&format!("lib.unpin({v})")));
            }
            _ => menu.append(Some("Yeni Klasör…"), Some("lib.new-root-folder")),
        }
        Some(menu)
    }

    /// İçerikte boş yere sağ tık: yeni klasör ve belge ekle (açık klasörün içine).
    /// Kartların ve klasör kutucuklarının kendi menüsü vardır (`None`).
    fn page_menu(&self, widget: &gtk::Widget, x: f64, y: f64) -> Option<gio::Menu> {
        let mut w = widget.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(cur) = w {
            if ["doc-card", "folder-tile"].iter().any(|c| cur.has_css_class(c)) {
                return None;
            }
            if &cur == widget {
                break;
            }
            w = cur.parent();
        }
        let menu = gio::Menu::new();
        menu.append(Some("Yeni Klasör…"), Some("lib.new-folder"));
        menu.append(Some("Belge Ekle…"), Some("lib.add"));
        Some(menu)
    }

    /// Test: `side`/`page` alanında `label` yazılı öğenin (ya da `empty`: alanın alt köşesinin)
    /// üzerinde sağ tıklanınca açılacak menünün öğeleri.
    pub fn context_menu_for_tests(&self, area: &str, label: &str) -> String {
        let scroller: gtk::Widget = if area == "side" { self.0.side_scroller.clone().upcast() } else { self.0.scroller.clone().upcast() };
        fn find(w: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
            if w.downcast_ref::<gtk::Label>().map(|l| l.label() == text).unwrap_or(false) && w.is_drawable() {
                return Some(w.clone());
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                if let Some(f) = find(&x, text) {
                    return Some(f);
                }
                c = x.next_sibling();
            }
            None
        }
        let card = || {
            fn first(w: &gtk::Widget) -> Option<gtk::Widget> {
                if w.has_css_class("doc-card") {
                    return Some(w.clone());
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    if let Some(f) = first(&x) {
                        return Some(f);
                    }
                    c = x.next_sibling();
                }
                None
            }
            first(&scroller).and_then(|t| t.compute_bounds(&scroller)).map(|b| (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0))
        };
        let point = if label == "card" {
            card()
        } else if label == "empty" {
            Some(((scroller.width() - 20) as f32, (scroller.height() - 20) as f32))
        } else {
            find(&scroller, label).and_then(|t| t.compute_bounds(&scroller)).map(|b| (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0))
        };
        let Some((x, y)) = point else { return format!("“{label}” bulunamadı") };
        let menu = if area == "side" { self.sidebar_menu(&scroller, x as f64, y as f64) } else { self.page_menu(&scroller, x as f64, y as f64) };
        let Some(menu) = menu else { return "kendi menüsü (bu menü açılmaz)".into() };
        let items: Vec<String> = (0..menu.n_items())
            .filter_map(|i| {
                let label = menu.item_attribute_value(i, "label", Some(glib::VariantTy::STRING))?.get::<String>()?;
                let action = menu.item_attribute_value(i, "action", Some(glib::VariantTy::STRING)).and_then(|a| a.get::<String>()).unwrap_or_default();
                Some(format!("{label} [{action}]"))
            })
            .collect();
        self.popup(&menu, &scroller, x as f64, y as f64);
        items.join(", ")
    }

    /// Test: `işlem|arg|arg` biçiminde kitaplık işlemi. Klasörler ana klasöre göreli yolla
    /// verilir ("Dersler/notlar"); boş = ana klasörün kökü.
    pub fn op_for_tests(&self, arg: &str) -> String {
        let store = &self.0.store;
        let id = |rel: &str| (!rel.is_empty()).then(|| store.dir_folder(&store.root().join(rel)).flatten()).flatten();
        let res = |r: Result<(), String>| r.map(|_| "tamam".to_string()).unwrap_or_else(|e| format!("HATA: {e}"));
        let parts: Vec<&str> = arg.split('|').map(str::trim).collect();
        match parts.as_slice() {
            ["newfolder", name, parent] => res(store.create_folder(name, id(parent).as_deref()).map(|_| ())),
            ["rename", folder, name] => res(id(folder).ok_or("yok".to_string()).and_then(|f| store.rename_folder(&f, name))),
            ["movefolder", folder, parent] => res(id(folder).ok_or("yok".to_string()).and_then(|f| store.move_folder(&f, id(parent).as_deref()))),
            ["delete", folder] => res(id(folder).ok_or("yok".to_string()).and_then(|f| store.delete_folder(&f)).map(|t| {
                *self.0.last_trashed.borrow_mut() = Some(t);
            })),
            ["trashdoc", path] => res(store.remove(path).map(|t| *self.0.last_trashed.borrow_mut() = t)),
            ["undo"] => match self.0.last_trashed.borrow_mut().take() {
                Some(t) => res(store.restore(&t)),
                None => "geri alınacak yok".into(),
            },
            ["add", path, folder] => {
                self.add_paths(&[PathBuf::from(path)], id(folder).as_deref());
                "tamam".into()
            }
            ["move", path, folder] => {
                self.move_doc(path, &id(folder).unwrap_or_default());
                "tamam".into()
            }
            ["remove", path] => {
                self.remove(path);
                "tamam".into()
            }
            ["resolve", path] => store.resolve(path),
            ["sync"] => {
                store.sync();
                "tamam".into()
            }
            ["tree"] => {
                let mut out = Vec::new();
                fn walk(store: &LibraryStore, parent: Option<&str>, prefix: &str, out: &mut Vec<String>) {
                    let mut docs: Vec<String> = store.docs_in(parent).iter().map(|p| display_name(p)).collect();
                    docs.sort();
                    out.push(format!("{}=[{}]", if prefix.is_empty() { "/" } else { prefix }, docs.join(",")));
                    for f in store.children(parent) {
                        walk(store, Some(&f.id), &format!("{prefix}/{}", f.name), out);
                    }
                }
                walk(store, None, "", &mut out);
                out.join(" ")
            }
            _ => format!("bilinmeyen işlem: {arg}"),
        }
    }

    pub fn place_folder_for_tests(&self, id: &str, target: &str, after: bool) -> bool {
        self.0.store.place_folder(id, target, after).is_ok()
    }

    pub fn folder_order_for_tests(&self) -> String {
        fn walk(store: &LibraryStore, parent: Option<&str>, depth: usize, out: &mut Vec<String>) {
            for f in store.children(parent) {
                out.push(format!("{}{}", "-".repeat(depth), f.name));
                walk(store, Some(&f.id), depth + 1, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.0.store, None, 0, &mut out);
        out.join(" ")
    }

    pub fn pin_at_for_tests(&self, path: &str, index: usize) {
        self.0.store.pin_at(path, index);
    }

    pub fn pin_for_tests(&self, path: &str, pinned: bool) {
        self.0.store.set_pinned(path, pinned);
    }

    /// Test: kenar çubuğunda anahtarı `key` olan satıra tıklanmış gibi etkinleştirir.
    pub fn activate_row_for_tests(&self, key: &str) {
        let row = self.0.row_keys.borrow().iter().find(|(_, k)| k == key).map(|(r, _)| r.clone());
        if let Some(r) = row {
            r.activate();
        }
    }

    pub fn sidebar_for_tests(&self) -> String {
        self.0.row_keys.borrow().iter().map(|(_, k)| k.clone()).collect::<Vec<_>>().join(" | ")
    }

    pub fn open_visible_for_tests(&self, idx: usize) {
        let path = self.0.visible_docs.borrow().get(idx).cloned();
        if let Some(p) = path {
            self.open(&p);
        }
    }

    fn folder_menu(&self, id: &str, widget: &gtk::Widget, x: f64, y: f64) {
        let v = id.to_variant().print(true).to_string();
        let menu = gio::Menu::new();
        menu.append(Some("Aç"), Some(&format!("lib.open-folder({v})")));
        menu.append(Some("Yeni Alt Klasör…"), Some(&format!("lib.new-subfolder({v})")));
        let edit = gio::Menu::new();
        edit.append(Some("Yeniden Adlandır…"), Some(&format!("lib.rename-folder({v})")));
        edit.append(Some("Renk…"), Some(&format!("lib.color-folder({v})")));
        menu.append_section(None, &edit);
        let danger = gio::Menu::new();
        danger.append_destructive("Klasörü Çöpe Taşı", &format!("lib.delete-folder({v})"));
        menu.append_section(None, &danger);
        self.popup(&menu, widget, x, y);
    }

    fn card_menu(&self, path: &str, widget: &gtk::Widget, x: f64, y: f64) {
        let v = |s: &str| s.to_variant().print(true).to_string();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string()).to_variant().print(true).to_string();
        let menu = gio::Menu::new();
        menu.append(Some("Aç"), Some(&format!("lib.open({})", v(path))));
        if self.0.store.is_pinned(path) {
            menu.append(Some("Sabitlemeyi Kaldır"), Some(&format!("lib.unpin({})", v(path))));
        } else {
            menu.append(Some("Sabitle"), Some(&format!("lib.pin({})", v(path))));
        }
        let mv = gio::Menu::new();
        let current = self.0.store.doc_folder(path);
        let own = self.0.store.in_root(path);
        if current.is_some() {
            mv.append(Some("Klasörden Çıkar"), Some(&format!("lib.move({})", pair(path, ""))));
        }
        // Ağaç sırasıyla, girintili adlar.
        fn add_folders(store: &LibraryStore, parent: Option<&str>, depth: usize, path: &str, current: &Option<String>, mv: &gio::Menu, pair: &dyn Fn(&str, &str) -> String) {
            for f in store.children(parent) {
                if Some(&f.id) != current.as_ref() {
                    let label = format!("{}{}", "    ".repeat(depth), f.name);
                    mv.append(Some(&label), Some(&format!("lib.move({})", pair(path, &f.id))));
                }
                add_folders(store, Some(&f.id), depth + 1, path, current, mv, pair);
            }
        }
        add_folders(&self.0.store, None, 0, path, &current, &mv, &pair);
        mv.append(Some("Yeni Klasör…"), Some(&format!("lib.move({})", pair(path, "\u{1}new"))));
        // Ana klasördeki belge taşınır; dışarıdaki dosya klasöre kopyalanır.
        menu.append_submenu(Some(if own { "Klasöre Taşı" } else { "Klasöre Ekle" }), &mv);
        let section = gio::Menu::new();
        section.append(Some("Dosya Konumunu Aç"), Some(&format!("lib.reveal({})", v(path))));
        menu.append_section(None, &section);
        let danger = gio::Menu::new();
        danger.append_destructive(if own { "Çöpe Taşı" } else { "Kitaplıktan Kaldır" }, &format!("lib.remove({})", v(path)));
        menu.append_section(None, &danger);
        self.popup(&menu, widget, x, y);
    }

    fn open(&self, path: &str) {
        let visible = self.0.visible_docs.borrow().clone();
        let list = visible.iter().any(|p| p == path).then_some(visible);
        self.open_with_list(path, list);
    }

    fn open_with_list(&self, path: &str, nav_list: Option<Vec<String>>) {
        let Some(h) = self.host() else { return };
        if !Path::new(path).exists() {
            h.toast(&format!("“{}” bulunamadı. Taşınmış ya da silinmiş olabilir.", display_name(path)));
            return;
        }
        h.open_file(path, nav_list);
    }

    fn move_doc(&self, path: &str, folder: &str) {
        if folder == "\u{1}new" {
            let parent = self.current_folder();
            self.new_folder(parent, Some(path.to_string()));
            return;
        }
        let folder = (!folder.is_empty()).then_some(folder);
        let store = &self.0.store;
        let where_ = folder.and_then(|f| store.folder(f)).map(|f| f.name).unwrap_or_else(|| "Ana Menü".into());
        let msg = if store.in_root(path) {
            store.move_into(path, folder).map(|_| format!("“{}” → {where_}", display_name(path)))
        } else {
            store.copy_in(path, folder).map(|(_, copied)| {
                if copied {
                    format!("“{}” {where_} içine kopyalandı", display_name(path))
                } else {
                    format!("“{}” zaten {where_} içinde", display_name(path))
                }
            })
        };
        if let Some(h) = self.host() {
            h.toast(&msg.unwrap_or_else(|e| e));
        }
    }

    fn reveal(&self, path: &str) {
        gtk::dialog::show_in_folder(Path::new(path));
    }

    fn remove(&self, path: &str) {
        let folder = self.0.store.doc_folder(path);
        if self.0.store.in_root(path) {
            let Some(h) = self.host() else { return };
            match self.0.store.remove(path) {
                Ok(Some(t)) => {
                    let (store, h2) = (self.0.store.clone(), h.clone());
                    h.toast_undo(
                        &format!("“{}” çöpe taşındı", display_name(path)),
                        Box::new(move || {
                            if let Err(e) = store.restore(&t) {
                                h2.toast(&e);
                            }
                        }),
                    );
                }
                Ok(None) => h.toast(&format!("“{}” kitaplıktan kaldırıldı", display_name(path))),
                Err(e) => h.toast(&e),
            }
            return;
        }
        let _ = self.0.store.remove(path);
        if let Some(h) = self.host() {
            let store = self.0.store.clone();
            let p = path.to_string();
            h.toast_undo(
                &format!("“{}” kitaplıktan kaldırıldı", display_name(path)),
                Box::new(move || {
                    store.add(&p, folder.as_deref());
                }),
            );
        }
    }

    fn new_folder(&self, parent: Option<String>, then_move: Option<String>) {
        let Some(h) = self.host() else { return };
        let weak = Rc::downgrade(&self.0);
        let heading = match parent.as_deref().and_then(|p| self.0.store.folder(p)) {
            Some(p) => format!("“{}” İçinde Yeni Klasör", p.name),
            None => "Yeni Klasör".to_string(),
        };
        crate::dialogs::ask_text(&h.window(), &heading, "Klasör adı", "", "Oluştur", move |name| {
            let Some(inner) = weak.upgrade() else { return };
            let v = LibraryView(inner);
            let id = match v.0.store.create_folder(&name, parent.as_deref()) {
                Ok(id) => id,
                Err(e) => {
                    if let Some(h) = v.host() {
                        h.toast(&e);
                    }
                    return;
                }
            };
            if let Some(p) = &parent {
                v.0.expanded.borrow_mut().insert(p.clone());
            }
            if let Some(path) = &then_move {
                v.move_doc(path, &id);
            }
            v.schedule_refresh();
        });
    }

    fn rename_folder(&self, id: &str) {
        let Some(h) = self.host() else { return };
        let name = self.0.store.folder(id).map(|f| f.name).unwrap_or_default();
        let store = self.0.store.clone();
        let id = id.to_string();
        let h2 = h.clone();
        crate::dialogs::ask_text(&h.window(), "Klasörü Yeniden Adlandır", "Klasör adı", &name, "Yeniden Adlandır", move |n| {
            if let Err(e) = store.rename_folder(&id, &n) {
                h2.toast(&e);
            }
        });
    }

    fn color_folder(&self, id: &str) {
        let Some(h) = self.host() else { return };
        let Some(folder) = self.0.store.folder(id) else { return };
        let dialog = adw::AlertDialog::new(Some("Klasör Rengi"), Some(&format!("“{}” için bir renk seç.", folder.name)));
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(5)
            .min_children_per_line(5)
            .column_spacing(10)
            .row_spacing(10)
            .halign(gtk::Align::Center)
            .build();
        for (cid, name, _) in PALETTE {
            let b = gtk::Button::builder().tooltip_text(*name).width_request(40).height_request(40).build();
            b.add_css_class("color-dot");
            b.add_css_class(&format!("c-{cid}"));
            if *cid == folder.color {
                b.set_child(Some(&gtk::Image::from_icon_name("object-select-symbolic")));
            }
            let (store, fid, d) = (self.0.store.clone(), id.to_string(), dialog.clone());
            b.connect_clicked(move |_| {
                store.set_folder_color(&fid, cid);
                d.close();
            });
            flow.append(&b);
        }
        dialog.set_extra_child(Some(&flow));
        dialog.add_response("cancel", "Vazgeç");
        dialog.set_close_response("cancel");
        dialog.present(Some(&h.window()));
    }

    fn delete_folder(&self, id: &str) {
        let Some(h) = self.host() else { return };
        let name = self.0.store.folder(id).map(|f| f.name).unwrap_or_default();
        let store = self.0.store.clone();
        let id = id.to_string();
        let h2 = h.clone();
        crate::dialogs::confirm(
            &h.window(),
            &format!("“{name}” silinsin mi?"),
            "Klasör, içindeki alt klasörler ve belgelerle birlikte çöpe taşınır.",
            "Çöpe Taşı",
            true,
            move || match store.delete_folder(&id) {
                Ok(t) => {
                    let (store, h3) = (store.clone(), h2.clone());
                    h2.toast_undo(
                        &format!("“{name}” çöpe taşındı"),
                        Box::new(move || {
                            if let Err(e) = store.restore(&t) {
                                h3.toast(&e);
                            }
                        }),
                    );
                }
                Err(e) => h2.toast(&e),
            },
        );
    }

    fn choose_root(&self) {
        let Some(h) = self.host() else { return };
        let dialog = gtk::FileDialog::builder()
            .title("Ana Klasörü Seç")
            .modal(true)
            .initial_folder(&gio::File::for_path(self.0.store.root()))
            .build();
        let weak = Rc::downgrade(&self.0);
        dialog.select_folder(Some(&h.window()), gio::Cancellable::NONE, move |res| {
            let (Some(inner), Ok(dir)) = (weak.upgrade(), res) else { return };
            let Some(path) = dir.path() else { return };
            inner.store.set_root(&path);
            let v = LibraryView(inner);
            v.navigate("folders");
            if let Some(h) = v.host() {
                h.toast(&format!("Ana klasör: {}", path.display()));
            }
        });
    }

    fn add_files(&self) {
        let Some(h) = self.host() else { return };
        let dialog = gtk::FileDialog::builder().title("Belge Ekle").modal(true).filters(&h.file_filters()).build();
        let weak = Rc::downgrade(&self.0);
        dialog.open_multiple(Some(&h.window()), gio::Cancellable::NONE, move |res| {
            let (Some(inner), Ok(files)) = (weak.upgrade(), res) else { return };
            let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
            let v = LibraryView(inner);
            let folder = v.current_folder();
            v.add_paths(&paths, folder.as_deref());
        });
    }

    /// Eklenen dosyalar o klasöre (`None`: Ana Menü = ana klasörün kökü) kopyalanır.
    fn add_paths(&self, paths: &[PathBuf], folder: Option<&str>) {
        let mut added = 0;
        let mut error = None;
        let mut add = |p: &Path| {
            if is_supported(p) {
                let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let real = real.to_string_lossy();
                match self.0.store.copy_in(&real, folder) {
                    Ok((_, true)) => added += 1,
                    Ok((_, false)) => {}
                    Err(e) => error = Some(e),
                }
            }
        };
        for p in paths {
            if p.is_dir() {
                let mut stack = vec![p.clone()];
                while let Some(dir) = stack.pop() {
                    let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                    files.sort();
                    for f in files {
                        if f.is_dir() {
                            stack.push(f);
                        } else {
                            add(&f);
                        }
                    }
                }
            } else {
                add(p);
            }
        }
        if let Some(h) = self.host() {
            if let Some(e) = error {
                h.toast(&e);
            } else if added > 0 {
                h.toast(&format!("{added} belge kopyalandı"));
            } else if !paths.is_empty() {
                h.toast("Yeni belge eklenmedi (zaten burada ya da desteklenmiyor)");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store(entries: &[(&str, f64, f64, usize)]) -> LibraryStore {
        let mut items = Map::new();
        for &(path, added, opened, pages) in entries {
            items.insert(
                path.to_string(),
                json!({"folder": null, "added": added, "opened": opened, "pages": pages, "title": ""}),
            );
        }
        LibraryStore(Rc::new(RefCell::new(StoreInner {
            folders: Vec::new(),
            items,
            root: PathBuf::from("/tmp/readair-test"),
            root_set: true,
            save_source: None,
            listeners: Vec::new(),
            rename_listeners: Vec::new(),
        })))
    }

    #[test]
    fn grid_keeps_whole_columns_and_allows_a_narrow_window() {
        assert_eq!(shelf_width(880), 874);
        assert_eq!(shelf_width(-1), -1);
        assert_eq!(shelf_width(340), 340);
        assert_eq!(shelf_width(517), 340);
        assert_eq!(shelf_width(518), 518);
        assert_eq!(shelf_width(5000), MAX_COLS * CELL_W + (MAX_COLS - 1) * GRID_GAP);
        for w in 340..4096 {
            assert!(shelf_width(w) <= w);
            assert_eq!((shelf_width(w) + GRID_GAP) % (CELL_W + GRID_GAP), 0);
        }
    }

    #[test]
    fn sort_docs_by_pages_and_ties() {
        let store = test_store(&[
            ("/tmp/readair-test/beta.pdf", 10.0, 100.0, 20),
            ("/tmp/readair-test/alpha.pdf", 30.0, 50.0, 20),
            ("/tmp/readair-test/thick.pdf", 20.0, 0.0, 150),
            ("/tmp/readair-test/unknown.pdf", 40.0, 0.0, 0),
            ("/tmp/readair-test/thin.pdf", 5.0, 0.0, 3),
        ]);
        let base: Vec<String> = store.paths();
        let names = |v: &[String]| v.iter().map(|p| display_name(p)).collect::<Vec<_>>();

        let mut d = base.clone();
        store.sort_docs(&mut d, "pages-desc");
        assert_eq!(names(&d), vec!["thick", "alpha", "beta", "thin", "unknown"]);

        let mut a = base.clone();
        store.sort_docs(&mut a, "pages-asc");
        assert_eq!(names(&a), vec!["thin", "alpha", "beta", "thick", "unknown"]);

        let mut n = base.clone();
        store.sort_docs(&mut n, "name");
        assert_eq!(names(&n), vec!["alpha", "beta", "thick", "thin", "unknown"]);

        let mut r = base.clone();
        store.sort_docs(&mut r, "recent");
        assert_eq!(names(&r), vec!["beta", "alpha", "unknown", "thick", "thin"]);

        let mut ad = base;
        store.sort_docs(&mut ad, "added");
        assert_eq!(names(&ad), vec!["unknown", "alpha", "thick", "beta", "thin"]);
    }
}
