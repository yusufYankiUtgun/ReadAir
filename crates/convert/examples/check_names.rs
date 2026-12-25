fn main() {
    for n in std::env::args().skip(1) {
        let src = format!("$ {n} $\n");
        let ok = readair_convert::world::DocWorld::new(src).compile().is_ok();
        println!("{n:22} {}", if ok { "var" } else { "YOK" });
    }
}
