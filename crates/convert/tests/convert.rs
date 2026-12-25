//! Dönüştürme testleri. `tests/yerel-belgeler.txt` (git dışı) varsa oradaki belgelerle de denenir;
//! her satırı `ad=/belgenin/yolu` biçimindedir (adlar: formuller, form, metin-kutulari).

use std::path::PathBuf;

/// Yerel deneme belgesi; listede ya da diskte yoksa testi atlamak için `None`.
fn local_doc(name: &str) -> Option<PathBuf> {
    let list = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/yerel-belgeler.txt")).ok()?;
    let path = list.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == name)?.1.trim();
    Some(PathBuf::from(path)).filter(|p| p.exists())
}

fn page_count(pdf: &[u8]) -> usize {
    // Basit sayım: sayfa nesneleri ("/Type/Page", "/Type/Pages" hariç).
    let s = String::from_utf8_lossy(pdf).replace("/Type /", "/Type/");
    s.matches("/Type/Page").count() - s.matches("/Type/Pages").count()
}

#[test]
fn markdown_math_and_single_page() {
    let dir = std::env::temp_dir().join("readair-test-md");
    std::fs::create_dir_all(&dir).unwrap();
    let md = dir.join("t.md");
    std::fs::write(
        &md,
        "# Başlık\n\nMetin $P(A\\mid B)=\\frac{P(A\\cap B)}{P(B)}$ ve\n\n$$\\int_0^1 x^2\\,dx=\\frac13$$\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n",
    )
    .unwrap();
    let out = readair_convert::markdown::convert(&md).expect("dönüşmeli");
    assert!(out.warnings.is_empty(), "uyarı: {:?}", out.warnings);
    assert_eq!(page_count(&out.pdf), 1, "Markdown tek uzun sayfa olmalı");
}

#[test]
fn markdown_boxed_math_and_scaled_image() {
    let dir = std::env::temp_dir().join("readair-test-md-box");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("g.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 340 218\"><circle cx=\"9\" cy=\"9\" r=\"9\"/></svg>").unwrap();
    let md = dir.join("t.md");
    std::fs::write(
        &md,
        "Metin $\\boxed{\\frac{a}{b}}$ ve $\\fbox{x}$.\n\n$$\\boxed{\\sum_{i=1}^n x_i}$$\n\n$$\\colorbox{yellow}{x}$$\n\n![g](g.svg)\n",
    )
    .unwrap();
    let out = readair_convert::markdown::convert(&md).expect("dönüşmeli");
    assert!(out.warnings.is_empty(), "uyarı: {:?}", out.warnings);
}

#[test]
fn markdown_local_images() {
    let md = "![a](img/a.png) ![b](https://x/b.png) ![c](/abs.png) ![d](b.svg#x)\n\n![e][r]\n\n[r]: ../up.png\n";
    assert_eq!(readair_convert::markdown::local_images(md), ["img/a.png", "b.svg", "../up.png"]);
}

#[test]
fn markdown_bad_formula_falls_back() {
    let dir = std::env::temp_dir().join("readair-test-md2");
    std::fs::create_dir_all(&dir).unwrap();
    let md = dir.join("t.md");
    std::fs::write(&md, "Önce $\\frac{a}{b}$ sonra $\\undefinedcommandxyz{}$ bitti.\n").unwrap();
    let out = readair_convert::markdown::convert(&md).expect("hatalı formül belgeyi düşürmemeli");
    assert_eq!(page_count(&out.pdf), 1);
}

#[test]
fn markdown_standard_math_delimiters_and_ams() {
    let dir = std::env::temp_dir().join("readair-test-md-std");
    std::fs::create_dir_all(&dir).unwrap();
    let md = dir.join("std.md");
    std::fs::write(
        &md,
        r#"---
title: Frontmatter
---

# Başlık

Bitişik $x^2$, boşluklu $ a + b = c $, LaTeX \(\alpha \le \beta\), GitHub $` \sum_i x_i `$.
Para birimi: Fiyat $5 ile $10 arasındadır ($ 5 ve $ 10); `$HOME`.

$$
P(X \leq a \mid Y \leq b)
=
\frac{P(X \leq a,\ Y \leq b)}{P(Y \leq b)}
$$

\[
\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2} \tag{1}
\]

```math
E = mc^2 \tag*{(*)}
```

\begin{align*}
f(x) &= x^2 + 2x + 1 \\[6pt]
     &= (x + 1)^2
\end{align*}

$$\begin{gather*} a = b \\ c = d \end{gather*}$$

$$f(x) = \begin{cases*} \frac{1}{x} & if $x > 0$ \\ 0 & otherwise \end{cases*} \quad \left(\begin{array}{cc|c} 1 & 2 & 3 \\ 4 & 5 & 6 \end{array}\right)$$

$$A \xrightarrow{f} B \xrightarrow[n\to\infty]{\text{a.s.}} C + \Var(X) + \argmax_x f(x) + \mathscr{F} + \mathbbm{1}_A + \cancelto{0}{w} + \abs*{\frac{a}{b}} + \norm*{v}_2$$

$$\textcolor{red}{x} + \textcolor{#00aa55}{y} + \text{A \& B, \$5, \#1, a\_b, 50\%}$$

| Formül | Açıklama |
|---|---|
| $P(A | B)$ | Koşullu |
| $|x|$ | Mutlak |

> [!NOTE]
> Bilgi kutusu.

- [x] Görev tamam
- [ ] Kalan görev

HTML: H<sub>2</sub>O, x<sup>2</sup>, <kbd>Ctrl</kbd>, <mark>vurgu</mark>, [Başa](#baslik), [Boş]().
"#,
    )
    .unwrap();
    let out = readair_convert::markdown::convert(&md).expect("dönüşmeli");
    assert!(out.warnings.is_empty(), "uyarı: {:?}", out.warnings);
    assert_eq!(page_count(&out.pdf), 1);
}

#[test]
fn local_markdown_all_formulas() {
    let Some(path) = local_doc("formuller") else {
        return;
    };
    let out = readair_convert::markdown::convert(&path).expect("dönüşmeli");
    assert!(out.warnings.is_empty(), "dizilemeyen formüller: {:?}", out.warnings);
}

#[test]
fn local_docx_converts() {
    let Some(path) = local_doc("form") else {
        return;
    };
    let t = std::time::Instant::now();
    let out = readair_convert::docx::convert(&path).expect("dönüşmeli");
    let elapsed = t.elapsed();
    assert_eq!(page_count(&out.pdf), 5, "OnlyOffice referansı 5 sayfa");
    assert!(elapsed.as_millis() < 2000, "çok yavaş: {elapsed:?}");
}

#[test]
fn local_docx_page_breaks_and_text_boxes() {
    // Paragraf içi sayfa sonları ve sütuna göre konumlu renkli metin kutuları.
    let Some(path) = local_doc("metin-kutulari") else {
        return;
    };
    let (src, _) = readair_convert::docx::to_typst(&path).expect("dönüşmeli");
    assert!(src.contains("rgb(\"#25C6FF\")"), "şekil dolgusu işlenmeli");
    assert!(src.contains("here().position()"), "çapalar sayfaya göre konumlanmalı");
    let out = readair_convert::docx::convert(&path).expect("dönüşmeli");
    assert_eq!(page_count(&out.pdf), 6, "OnlyOffice referansı 6 sayfa: kutular ve sonnotlar ayrı sayfalarda");
}
