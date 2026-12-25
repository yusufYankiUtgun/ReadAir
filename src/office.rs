//! İsteğe bağlı OnlyOffice motoru: DOCX ve PPTX belgelerini kurulu OnlyOffice'in `x2t`
//! dönüştürücüsüyle PDF'e çevirir.
//!
//! Yalnızca kullanıcı bu motoru seçtiğinde (varsayılan ayar ya da başlık çubuğundaki geçiş)
//! çalışır. Her dönüştürme ayrı geçici klasörde yapılır, sonuç bellekte kalır, önbellek yoktur.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);
/// x2t'nin PDF çıktı biçimi kodu.
const FORMAT_PDF: u32 = 513;

struct Install {
    x2t: PathBuf,
    fonts: Option<PathBuf>,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn find() -> Option<Install> {
    let candidates = [
        std::env::var_os("READAIR_X2T").map(PathBuf::from),
        Some("/snap/onlyoffice-desktopeditors/current/opt/onlyoffice/desktopeditors/converter/x2t".into()),
        Some("/opt/onlyoffice/desktopeditors/converter/x2t".into()),
        Some("/usr/lib/onlyoffice/desktopeditors/converter/x2t".into()),
    ];
    let x2t = candidates.into_iter().flatten().find(|p| p.is_file())?;
    // OnlyOffice ilk açılışta yazı tipi listesini (AllFonts.js) kullanıcı klasörüne üretir.
    let h = home();
    let fonts = [
        h.join("snap/onlyoffice-desktopeditors/current/.local/share/onlyoffice/desktopeditors/data/fonts"),
        h.join(".local/share/onlyoffice/desktopeditors/data/fonts"),
        h.join(".var/app/org.onlyoffice.desktopeditors/data/onlyoffice/desktopeditors/data/fonts"),
    ]
    .into_iter()
    .find(|d| d.join("AllFonts.js").is_file());
    Some(Install { x2t, fonts })
}

fn install() -> Option<&'static Install> {
    static INSTALL: OnceLock<Option<Install>> = OnceLock::new();
    INSTALL.get_or_init(find).as_ref()
}

/// OnlyOffice kurulu mu (dönüştürücü bulundu mu)?
pub fn available() -> bool {
    install().is_some()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// DOCX dosyasını OnlyOffice ile PDF baytlarına çevirir.
pub fn convert(path: &Path) -> Result<Vec<u8>, String> {
    let inst = install().ok_or("OnlyOffice bulunamadı")?;
    let fonts = inst
        .fonts
        .as_ref()
        .ok_or("OnlyOffice yazı tipi listesi yok; OnlyOffice'i bir kez açıp kapatın")?;
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "readair-x2t-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = run(inst, fonts, path, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn run(inst: &Install, fonts: &Path, path: &Path, dir: &Path) -> Result<Vec<u8>, String> {
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let out = dir.join("out.pdf");
    let params = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<TaskQueueDataConvert>\n  <m_sFileFrom>{}</m_sFileFrom>\n  <m_sFileTo>{}</m_sFileTo>\n  <m_nFormatTo>{FORMAT_PDF}</m_nFormatTo>\n  <m_sAllFontsPath>{}</m_sAllFontsPath>\n  <m_sFontDir>{}</m_sFontDir>\n  <m_sTempDir>{}</m_sTempDir>\n  <m_bIsNoBase64>true</m_bIsNoBase64>\n</TaskQueueDataConvert>\n",
        xml_escape(&path.to_string_lossy()),
        xml_escape(&out.to_string_lossy()),
        xml_escape(&fonts.join("AllFonts.js").to_string_lossy()),
        xml_escape(&fonts.to_string_lossy()),
        xml_escape(&tmp.to_string_lossy()),
    );
    let params_path = dir.join("params.xml");
    std::fs::write(&params_path, params).map_err(|e| e.to_string())?;
    let mut child = Command::new(&inst.x2t)
        .arg(&params_path)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("OnlyOffice başlatılamadı: {e}"))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("OnlyOffice zaman aşımına uğradı".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => return Err(e.to_string()),
        }
    };
    match std::fs::read(&out) {
        Ok(pdf) if status.success() && !pdf.is_empty() => Ok(pdf),
        _ => Err(format!("OnlyOffice dönüştüremedi (kod {})", status.code().unwrap_or(-1))),
    }
}
