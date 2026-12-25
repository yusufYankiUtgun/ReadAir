//! Yazı tipi listesi: Typst'in gömülü yazı tipleri ve sistemde kurulu olanlar.
//!
//! Her yazı tipinin adını ve harf kapsamını okumak ~60 ms sürüyor. Sonuç
//! `~/.cache/readair/yazi-tipleri.bin` dosyasında saklanır; yazı tipi klasörlerinde, dosyalarında ya
//! da fontconfig ayarında en ufak değişiklik olunca baştan çıkarılır. Yalnız bu liste saklanır;
//! belgelerin kendisi ve dizgi çıktıları hiçbir yere yazılmaz.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use typst::foundations::Bytes;
use typst::text::{Coverage, Font, FontAxis, FontFlags, FontInfo, FontVariant};
use typst_kit::fonts::{FontPath, FontSource, FontStore};

/// Biçim ya da Typst sürümü değişince eski liste geçersiz sayılır.
const VERSION: &str = concat!("readair-yazi-tipleri-1 typst-0.15 ", env!("CARGO_PKG_VERSION"));

/// Yazı tipinin nerede olduğu. Dosya ancak yazı tipi gerçekten kullanılınca açılır.
#[derive(Serialize, Deserialize)]
enum Place {
    /// Typst ile gelen kaçıncı dosya.
    Embedded(u32),
    File(PathBuf),
}

#[derive(Serialize, Deserialize)]
struct Entry {
    place: Place,
    index: u32,
    family: String,
    variant: FontVariant,
    flags: FontFlags,
    axes: Vec<FontAxis>,
    coverage: Coverage,
}

/// İzlenen dosya ya da klasörün son hâli (yoksa sıfırlar).
type Stamp = (PathBuf, i64, i64, u64);

#[derive(Serialize, Deserialize)]
struct Index {
    version: String,
    config: String,
    watch: Vec<Stamp>,
    fonts: Vec<Entry>,
}

struct Slot {
    place: Place,
    index: u32,
}

impl FontSource for Slot {
    fn load(&self) -> Option<Font> {
        match &self.place {
            Place::Embedded(n) => Font::new(Bytes::new(typst_assets::fonts().nth(*n as usize)?), self.index),
            Place::File(path) => FontPath { path: path.clone(), index: self.index }.load(),
        }
    }
}

pub fn store() -> FontStore {
    let file = cache_file();
    let index = file.as_deref().and_then(load).unwrap_or_else(|| {
        let index = scan();
        if let Some(f) = &file {
            save(f, &index);
        }
        index
    });
    let mut store = FontStore::new();
    store.extend(index.fonts.into_iter().map(|e| {
        let info = FontInfo { family: e.family, variant: e.variant, flags: e.flags, axes: e.axes, coverage: e.coverage };
        (Slot { place: e.place, index: e.index }, info)
    }));
    store
}

fn cache_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    Some(base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?.join("readair/yazi-tipleri.bin"))
}

/// Taramayı etkileyen ortam değişkenleri.
fn config_key() -> String {
    ["FONTCONFIG_FILE", "XDG_CONFIG_HOME", "HOME"].map(|k| std::env::var(k).unwrap_or_default()).join("\n")
}

fn load(file: &Path) -> Option<Index> {
    let index: Index = bincode::deserialize(&std::fs::read(file).ok()?).ok()?;
    let fresh = index.version == VERSION && index.config == config_key() && index.watch.iter().all(|w| stamp(&w.0) == *w);
    fresh.then_some(index)
}

fn save(file: &Path, index: &Index) {
    let Ok(data) = bincode::serialize(index) else { return };
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&tmp, data)).and_then(|_| std::fs::rename(&tmp, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn stamp(path: &Path) -> Stamp {
    match std::fs::metadata(path) {
        Ok(m) => (path.to_path_buf(), m.mtime(), m.mtime_nsec(), if m.is_dir() { 0 } else { m.len() }),
        Err(_) => (path.to_path_buf(), 0, 0, 0),
    }
}

fn scan() -> Index {
    // İzleme listesi taramadan önce çıkarılır: o sırada bir şey değişirse liste bir dahaki sefere yenilenir.
    let mut watch = Vec::new();
    let mut seen = HashSet::new();
    for path in config_files() {
        watch_tree(&path, 1, &mut seen, &mut watch);
    }
    for dir in font_dirs() {
        watch_tree(&dir, 16, &mut seen, &mut watch);
    }
    let mut fonts = Vec::new();
    let mut push = |place: Place, index: u32, i: FontInfo| {
        fonts.push(Entry { place, index, family: i.family, variant: i.variant, flags: i.flags, axes: i.axes, coverage: i.coverage });
    };
    for (n, data) in typst_assets::fonts().enumerate() {
        for font in Font::iter(Bytes::new(data)) {
            push(Place::Embedded(n as u32), font.index(), font.info().clone());
        }
    }
    for (path, info) in typst_kit::fonts::system() {
        push(Place::File(path.path), path.index, info);
    }
    Index { version: VERSION.into(), config: config_key(), watch, fonts }
}

/// `path`'i ve klasörse içindekileri (sembolik bağlar dahil) izleme listesine ekler.
fn watch_tree(path: &Path, depth: usize, seen: &mut HashSet<PathBuf>, out: &mut Vec<Stamp>) {
    if !seen.insert(path.to_path_buf()) {
        return;
    }
    out.push(stamp(path));
    if depth == 0 || !path.is_dir() {
        return;
    }
    // Aynı klasöre dönen bağlar sonsuz döngü kurmasın.
    if let Ok(real) = path.canonicalize() {
        if real != path && !seen.insert(real) {
            return;
        }
    }
    for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
        watch_tree(&e.path(), depth - 1, seen, out);
    }
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
}

fn config_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var_os("FONTCONFIG_FILE").map(PathBuf::from).into_iter().collect();
    if let Some(c) = config_home() {
        v.extend([c.join("fontconfig"), c.join("fontconfig/conf.d")]);
    }
    v.extend(["/etc/fonts", "/etc/fonts/conf.d"].map(PathBuf::from));
    v
}

/// Typst'in tarayıcısının (fontdb) baktığı klasörler; aynı kurallarla bulunur.
fn font_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut config = fontconfig_parser::FontConfig::default();
    if let Some(f) = std::env::var_os("FONTCONFIG_FILE") {
        let _ = config.merge_config(Path::new(&f));
    } else {
        if config_home().map_or(true, |c| config.merge_config(&c.join("fontconfig/fonts.conf")).is_err()) {
            let _ = config.merge_config(Path::new("/etc/fonts/local.conf"));
        }
        let _ = config.merge_config(Path::new("/etc/fonts/fonts.conf"));
    }
    let mut dirs: Vec<PathBuf> = config
        .dirs
        .into_iter()
        .filter_map(|d| match d.path.strip_prefix("~") {
            Ok(rest) => Some(home.as_ref()?.join(rest)),
            Err(_) => Some(d.path),
        })
        .collect();
    // fontconfig ayarı yoksa fontdb'nin baktığı yerler.
    dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
    if let Some(h) = home {
        dirs.extend([h.join(".fonts"), h.join(".local/share/fonts")]);
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_round_trips_and_notices_changes() {
        let dir = std::env::temp_dir().join(format!("readair-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut index = scan();
        assert!(index.fonts.len() > 10);
        index.watch.push(stamp(&dir));
        let file = dir.with_extension("bin");
        save(&file, &index);
        let back = load(&file).expect("taze liste okunur");
        assert_eq!(back.fonts.len(), index.fonts.len());
        for (a, b) in index.fonts.iter().zip(&back.fonts) {
            assert_eq!((&a.family, a.index, a.variant, a.flags, &a.axes, &a.coverage), (&b.family, b.index, b.variant, b.flags, &b.axes, &b.coverage));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("yeni.ttf"), b"x").unwrap();
        assert!(load(&file).is_none(), "klasör değişince liste eskir");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&file);
    }
}
