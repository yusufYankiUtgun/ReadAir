fn main() {
    let spec = include_str!("../assets/typst/mitex/specs/latex/standard.typ");
    let mut names: Vec<String> = Vec::new();
    for part in spec.split("define-sym(\"").skip(1) {
        if let Some(end) = part.find('"') {
            names.push(part[..end].to_string());
        }
    }
    names.sort();
    names.dedup();
    let mut bad = Vec::new();
    for n in &names {
        let src = format!("#import \"@readair/mitex:0.2.4\": mitex-scope\n#math.equation(eval(\"{n}\", mode: \"math\", scope: mitex-scope))\n");
        if readair_convert::world::DocWorld::new(src).compile().is_err() {
            bad.push(n.clone());
        }
    }
    println!("{} sembolden {} tanesi bozuk: {:?}", names.len(), bad.len(), bad);
}
