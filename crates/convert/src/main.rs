//! ReadAir'in dönüştürücü yardımcısı: belgeyi dizer, PDF'i standart çıktıya yazar ve kapanır.
//! Ayrı süreç olduğu için dizgi motorunun belleği iş biter bitmez sisteme geri döner.
//!
//! `readair-convert <belge>` çıktısı: durum baytı (1 tamam, 0 hata), uyarı sayısı (u32 LE), her uyarı
//! için uzunluk (u32 LE) + metin, gövde uzunluğu (u64 LE), ardından PDF baytları ya da hata metni.
//! `readair-convert --resimler <belge.md>` satır satır göreli resim yollarını yazar.

use std::io::Write;
use std::path::Path;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        eprintln!("kullanım: readair-convert [--resimler] <belge>");
        std::process::exit(2);
    };
    let mut out = std::io::stdout().lock();
    if first == "--resimler" {
        let text = args.next().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
        for rel in readair_convert::markdown::local_images(&String::from_utf8_lossy(&text)) {
            let _ = writeln!(out, "{rel}");
        }
        return;
    }
    // Yazı tipi listesi, belge okunurken arka planda hazırlanır.
    std::thread::spawn(readair_convert::warm_up);
    let path = Path::new(&first);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let result = match ext.as_str() {
        "docx" => readair_convert::docx::convert(path),
        "pptx" => readair_convert::pptx::convert(path),
        _ => readair_convert::markdown::convert(path),
    };
    let (ok, warnings, body) = match result {
        Ok(c) => (1u8, c.warnings, c.pdf),
        Err(e) => (0u8, Vec::new(), e.into_bytes()),
    };
    let mut head = vec![ok];
    head.extend((warnings.len() as u32).to_le_bytes());
    for w in &warnings {
        head.extend((w.len() as u32).to_le_bytes());
        head.extend(w.as_bytes());
    }
    head.extend((body.len() as u64).to_le_bytes());
    let done = out.write_all(&head).and_then(|_| out.write_all(&body)).and_then(|_| out.flush());
    // Bellek tek tek boşaltılmadan çıkılır; süreç zaten bitiyor.
    std::process::exit(if done.is_ok() { 0 } else { 1 });
}
