//! Markdown / DOCX / PPTX → PDF dönüştürmesini `readair-convert` yardımcı sürecine yaptırır
//! (biçim: `crates/convert/src/main.rs`). Dizgi motoru ana programa hiç yüklenmez; belleği iş
//! bitince süreçle birlikte gider.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug)]
pub struct Converted {
    pub pdf: Vec<u8>,
    pub warnings: Vec<String>,
}

fn helper() -> Result<Command, String> {
    let exe = crate::helper_path("readair-convert").ok_or("Dönüştürücü (readair-convert) bulunamadı; ReadAir'i yeniden kurun.")?;
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null()).stderr(Stdio::inherit());
    Ok(cmd)
}

pub fn convert(path: &Path) -> Result<Converted, String> {
    let mut cmd = helper()?;
    if crate::doc::ext(path) == "pptx" {
        // Slaytlar çok çekirdekte dizilir; iş parçacıklarının belleği büyük adımlarla alınırsa
        // çekirdekler sistem çağrısında birbirini beklemez (~%15 daha hızlı, tepe bellek aynı).
        cmd.env("GLIBC_TUNABLES", "glibc.malloc.hugetlb=1:glibc.malloc.top_pad=4194304");
    }
    let mut child = cmd.arg(path).stdout(Stdio::piped()).spawn().map_err(|e| format!("Dönüştürücü başlatılamadı: {e}"))?;
    let out = child.stdout.take().map(|o| parse(BufReader::new(o)));
    if let Some(Ok(result)) = out {
        // Sonuç elde; sürecin belleğini geri verip kapanması beklenmez.
        std::thread::spawn(move || child.wait());
        return result;
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Err(format!("Dönüştürücü beklenmedik biçimde kapandı ({status})."))
}

/// Markdown'daki göreli resim yolları.
pub fn markdown_images(md: &Path) -> Vec<String> {
    let Ok(out) = helper().and_then(|mut c| c.arg("--resimler").arg(md).output().map_err(|e| e.to_string())) else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
}

/// Yardımcının çıktısını okur. Dış sonuç okuma hatası (yarıda kapanan süreç), iç sonuç dönüştürmenindir.
fn parse(mut r: impl Read) -> std::io::Result<Result<Converted, String>> {
    let mut status = [0u8];
    r.read_exact(&mut status)?;
    let mut num = [0u8; 4];
    r.read_exact(&mut num)?;
    let mut warnings = Vec::new();
    for _ in 0..u32::from_le_bytes(num) {
        r.read_exact(&mut num)?;
        warnings.push(text(&mut r, u32::from_le_bytes(num) as usize)?);
    }
    let mut len = [0u8; 8];
    r.read_exact(&mut len)?;
    let len = u64::from_le_bytes(len) as usize;
    if status[0] != 1 {
        return Ok(Err(text(&mut r, len)?));
    }
    let mut pdf = vec![0; len];
    r.read_exact(&mut pdf)?;
    Ok(Ok(Converted { pdf, warnings }))
}

fn text(r: &mut impl Read, len: usize) -> std::io::Result<String> {
    let mut b = vec![0; len];
    r.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_helper_output() {
        let mut d = vec![1, 1, 0, 0, 0, 3, 0, 0, 0];
        d.extend(b"abc\x04\0\0\0\0\0\0\0%PDF");
        let c = parse(&d[..]).unwrap().unwrap();
        assert_eq!((c.pdf.as_slice(), c.warnings.as_slice()), (&b"%PDF"[..], &["abc".to_string()][..]));
        assert_eq!(parse(&b"\0\0\0\0\0\x04\0\0\0\0\0\0\0hata"[..]).unwrap().err().unwrap(), "hata");
        // Yarıda kesilen çıktı hata sayılır.
        for n in 0..d.len() {
            assert!(parse(&d[..n]).is_err());
        }
    }
}
