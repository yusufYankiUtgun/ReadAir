//! Deneme: cargo run --example convert -- <girdi> <çıktı.pdf>
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    readair_convert::warm_up();
    let fonts = t.elapsed();
    let t = Instant::now();
    let path = std::path::Path::new(&args[1]);
    let result = if args[1].ends_with(".md") {
        readair_convert::markdown::convert(path)
    } else if args[1].ends_with(".docx") {
        readair_convert::docx::convert(path)
    } else if args[1].ends_with(".pptx") {
        readair_convert::pptx::convert(path)
    } else {
        panic!("desteklenmeyen")
    };
    if args.len() > 3 {
        let (src, _) = if args[1].ends_with(".pptx") {
            readair_convert::pptx::to_typst(path).unwrap()
        } else {
            readair_convert::docx::to_typst(path).unwrap()
        };
        std::fs::write(&args[3], src).unwrap();
    }
    let conv = t.elapsed();
    match result {
        Ok(c) => {
            std::fs::write(&args[2], &c.pdf).unwrap();
            println!("yazı tipi tarama: {fonts:?}, dönüştürme: {conv:?}, {} bayt", c.pdf.len());
            for w in c.warnings {
                println!("uyarı: {w}");
            }
        }
        Err(e) => println!("HATA ({conv:?}): {e}"),
    }
}
