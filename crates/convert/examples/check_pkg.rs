fn main() {
    let src = "#import \"@readair/mitex:0.2.4\": mitex-scope\n#let _ = mitex-scope\nok\n".to_string();
    let w = readair_convert::world::DocWorld::new(src);
    match w.compile() {
        Ok(_) => println!("paket tamam"),
        Err(e) => for (m, _) in e { println!("HATA: {m}") },
    }
}
