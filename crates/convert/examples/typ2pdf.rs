//! Deneme: cargo run --example typ2pdf -- <girdi.typ> <çıktı.pdf> (resim yok, yalnız metin)
fn main() {
    let args: Vec<String> = std::env::args().collect();
    readair_convert::warm_up();
    let world = readair_convert::world::DocWorld::new(std::fs::read_to_string(&args[1]).unwrap());
    match world.compile() {
        Ok(doc) => std::fs::write(&args[2], readair_convert::world::to_pdf(&doc).unwrap()).unwrap(),
        Err(e) => println!("HATA: {e:?}"),
    }
}
