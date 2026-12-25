fn main() {
    let spec = Some(mitex_spec_gen::DEFAULT_SPEC.clone());
    for f in [
        r"P(A\mid B)=\frac{P(A\cap B)}{P(B)}\qquad(P(B)>0)",
        r"f(x,y)=\frac{\binom3x\binom2y\binom3{2-x-y}}{\binom82}",
        r"F_X(x)=\int_{-\infty}^{x}f_X(t)\,dt",
        r"\text{Var}(X)=E[X^2]-(E[X])^2",
        r"\begin{cases} 1 & x>0 \\ 0 & \text{aksi} \end{cases}",
    ] {
        println!("{f}\n  => {:?}", mitex::convert_math(f, spec.clone()));
    }
}
