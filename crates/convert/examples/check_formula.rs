fn main() {
    let latex = std::env::args().nth(1).unwrap();
    let code = mitex::convert_math(&latex, Some(mitex_spec_gen::DEFAULT_SPEC.clone())).unwrap();
    println!("typst: {code}");
    let src = format!("#import \"@readair/mitex:0.2.4\": mitex-scope\n#math.equation(eval(\"{}\", mode: \"math\", scope: mitex-scope))\n", code.replace('\\', "\\\\").replace('"', "\\\""));
    match readair_convert::world::DocWorld::new(src).compile() {
        Ok(_) => println!("tamam"),
        Err(e) => for (m, _) in e { println!("HATA: {m}") },
    }
}
