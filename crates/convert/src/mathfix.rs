//! LaTeX ön işleme (mitex'in bilmediği standart AMS/mathtools komut ve ortamları)
//! ve mitex çıktısını Typst 0.15 sembol adlarına uyarlama.

const RENAMES: &[(&str, &str)] = &[
    ("angle.l", "chevron.l"),
    ("angle.r", "chevron.r"),
    ("arrow.l.dash", "arrow.l.dashed"),
    ("arrow.r.dash", "arrow.r.dashed"),
    ("ast.circle", "ast.op.o"),
    ("bracket.l.double", "bracket.l.stroked"),
    ("bracket.r.double", "bracket.r.stroked"),
    ("circle.nested", "compose.o"),
    ("dash.circle", "dash.o"),
    ("diff", "partial"),
    ("dot.circle", "dot.o"),
    ("dot.circle.big", "dot.o.big"),
    ("minus.circle", "minus.o"),
    ("ohm.inv", "Omega.inv"),
    ("planck.reduce", "planck"),
    ("plus.circle", "plus.o"),
    ("plus.circle.big", "plus.o.big"),
    ("sect", "inter"),
    ("sect.big", "inter.big"),
    ("sect.double", "inter.double"),
    ("sect.sq", "inter.sq"),
    ("times.circle", "times.o"),
    ("times.circle.big", "times.o.big"),
];

// mitex metin modunda `\$`, `\&`, `\#` gibi kaçışları `dollar`, `amp`, `hash` sözcüklerine
// dönüştürür. Bunları mitex öncesi özel kullanım karakterleriyle koruyup sonra geri yazarız.
const ESC_DOLLAR: char = '\u{E001}';
const ESC_AMP: char = '\u{E002}';
const ESC_HASH: char = '\u{E003}';
const ESC_UNDER: char = '\u{E004}';
const ESC_PERCENT: char = '\u{E005}';
const ESC_LBRACE: char = '\u{E006}';
const ESC_RBRACE: char = '\u{E007}';
const MARK_SCR: char = '\u{E010}';

const TEXT_CMDS: &[&str] = &[
    "text",
    "mbox",
    "hbox",
    "textbf",
    "textit",
    "textrm",
    "texttt",
    "textsf",
    "textnormal",
    "textmd",
    "textup",
];

const XARROW_CMDS: &[&str] = &[
    "xrightarrow",
    "xleftarrow",
    "xRightarrow",
    "xLeftarrow",
    "xleftrightarrow",
    "xLeftrightarrow",
    "xhookrightarrow",
    "xhookleftarrow",
    "xtwoheadrightarrow",
    "xtwoheadleftarrow",
    "xleftharpoonup",
    "xrightharpoonup",
    "xleftharpoondown",
    "xrightharpoondown",
    "xleftrightharpoons",
    "xrightleftharpoons",
    "xtofrom",
    "xmapsto",
    "xlongequal",
];

const NOT_COMBOS: &[(&str, &str)] = &[
    ("=", "\\neq"),
    ("\\in", "\\notin"),
    ("\\leq", "\\nleq"),
    ("\\le", "\\nleq"),
    ("\\geq", "\\ngeq"),
    ("\\ge", "\\ngeq"),
    ("\\sim", "\\nsim"),
    ("\\cong", "\\ncong"),
    ("\\mid", "\\nmid"),
    ("\\parallel", "\\nparallel"),
    ("\\vdash", "\\nvdash"),
    ("\\vDash", "\\nvDash"),
    ("\\prec", "\\nprec"),
    ("\\succ", "\\nsucc"),
    ("\\preceq", "\\npreceq"),
    ("\\succeq", "\\nsucceq"),
    ("\\subseteq", "\\nsubseteq"),
    ("\\supseteq", "\\nsupseteq"),
    ("\\rightarrow", "\\nrightarrow"),
    ("\\leftarrow", "\\nleftarrow"),
    ("\\Rightarrow", "\\nRightarrow"),
    ("\\Leftarrow", "\\nLeftarrow"),
    ("\\leftrightarrow", "\\nleftrightarrow"),
    ("\\Leftrightarrow", "\\nLeftrightarrow"),
    ("\\exists", "\\nexists"),
    ("<", "\\nless"),
    (">", "\\ngtr"),
];

const TRAILING_NEWLINE_ENVS: &[&str] = &[
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "cases",
    "rcases",
    "array",
    "subarray",
];

const OPERATOR_CMDS: &[&str] = &[
    "Var",
    "Cov",
    "Corr",
    "Bias",
    "MSE",
    "sign",
    "sgn",
    "tr",
    "rank",
    "diag",
    "supp",
    "dom",
    "codom",
    "coker",
    "arccot",
    "arcsec",
    "arccsc",
    "sech",
    "csch",
    "arsinh",
    "arcosh",
    "artanh",
    "erf",
    "erfc",
    "softmax",
    "ReLU",
    "sigmoid",
];

/// LaTeX formülünü mitex'e vermeden önce standart AMS/mathtools/KaTeX uyumlu biçime çevirir.
pub fn preprocess_latex(latex: &str) -> String {
    let step1 = rewrite_latex(latex);
    strip_trailing_row_breaks(&step1)
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// `{...}` dengeli grubunu okur; içerik dilimini ve kapanış `}` sonrası konumu döndürür.
fn read_braced(s: &str, pos: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let i = skip_ws(bytes, pos);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    let mut depth = 1usize;
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j += if j + 1 < bytes.len() { 2 } else { 1 };
            continue;
        }
        if bytes[j] == b'{' {
            depth += 1;
        } else if bytes[j] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((&s[i + 1..j], j + 1));
            }
        }
        j += 1;
    }
    None
}

/// `[...]` dengeli köşeli grubunu okur.
fn read_bracketed(s: &str, pos: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let i = skip_ws(bytes, pos);
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let mut depth = 1usize;
    let mut curly = 0usize;
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j += if j + 1 < bytes.len() { 2 } else { 1 };
            continue;
        }
        match bytes[j] {
            b'{' => curly += 1,
            b'}' => curly = curly.saturating_sub(1),
            b'[' if curly == 0 => depth += 1,
            b']' if curly == 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[i + 1..j], j + 1));
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Tek bir LaTeX argümanını okur: `{...}` veya tek karakter/komut.
fn read_arg(s: &str, pos: usize) -> Option<(&str, usize)> {
    if let Some(res) = read_braced(s, pos) {
        return Some(res);
    }
    let bytes = s.as_bytes();
    let i = skip_ws(bytes, pos);
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'\\' {
        let mut j = i + 1;
        if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
        } else if j < bytes.len() {
            j += 1;
        }
        return Some((&s[i..j], j));
    }
    let ch_len = s[i..].chars().next()?.len_utf8();
    Some((&s[i..i + ch_len], i + ch_len))
}

/// `\\[6pt]` gibi TeX uzunluğu mu?
fn looks_like_tex_dim(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 20 {
        return false;
    }
    let units = ["pt", "em", "ex", "mm", "cm", "in", "pc", "bp", "dd", "cc", "sp", "mu"];
    if let Some(u) = units.iter().find(|&&u| t.ends_with(u)) {
        let num = t[..t.len() - u.len()].trim();
        let num = num.strip_prefix('-').or_else(|| num.strip_prefix('+')).unwrap_or(num);
        return !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.');
    }
    false
}

/// `\text{...}` gövdesinde `\$`, `\&`, `\#`, `\_`, `\%`, `\{`, `\}` kaçışlarını korur;
/// içteki `$...$` matematik parçalarını ise normal ön işlemden geçirir.
fn preprocess_text_body(body: &str) -> String {
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        if bytes[i] == b'$' {
            // İç içe satır içi matematik (`\text{if $x > 0$}`)
            if let Some(rel) = find_closing_dollar_in_text(&body[i + 1..]) {
                let inner = &body[i + 1..i + 1 + rel];
                out.push('$');
                out.push_str(&rewrite_latex(inner));
                out.push('$');
                i = i + 1 + rel + 1;
                continue;
            }
        }
        if bytes[i] == b'\\' && i + 1 < len {
            let replacement = match bytes[i + 1] {
                b'$' => Some(ESC_DOLLAR),
                b'&' => Some(ESC_AMP),
                b'#' => Some(ESC_HASH),
                b'_' => Some(ESC_UNDER),
                b'%' => Some(ESC_PERCENT),
                b'{' => Some(ESC_LBRACE),
                b'}' => Some(ESC_RBRACE),
                _ => None,
            };
            if let Some(ch) = replacement {
                out.push(ch);
                i += 2;
                continue;
            }
        }
        let ch_len = body[i..].chars().next().map_or(1, |c| c.len_utf8());
        out.push_str(&body[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn find_closing_dollar_in_text(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += if i + 1 < bytes.len() { 2 } else { 1 };
            continue;
        }
        if bytes[i] == b'$' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// `cases*`, `dcases*`, `rcases*` gövdesinde her satırın `&` sonrası metin sütununu `\text{...}` ile sarar.
fn transform_starred_cases_body(body: &str) -> String {
    let mut rows: Vec<String> = Vec::new();
    let mut cur = String::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'\\' && depth == 0 {
                rows.push(cur);
                cur = String::new();
                i += 2;
                // İsteğe bağlı `*[6pt]` veya `[6pt]` atla
                if i < bytes.len() && bytes[i] == b'*' {
                    i += 1;
                }
                if let Some((dim, end)) = read_bracketed(body, i) {
                    if looks_like_tex_dim(dim) {
                        i = end;
                    }
                }
                continue;
            }
            let ch_len = body[i + 1..].chars().next().map_or(0, |c| c.len_utf8());
            cur.push_str(&body[i..i + 1 + ch_len]);
            i += 1 + ch_len;
            continue;
        }
        if bytes[i] == b'{' {
            depth += 1;
        } else if bytes[i] == b'}' {
            depth = depth.saturating_sub(1);
        }
        let ch_len = body[i..].chars().next().map_or(1, |c| c.len_utf8());
        cur.push_str(&body[i..i + ch_len]);
        i += ch_len;
    }
    if !cur.trim().is_empty() {
        rows.push(cur);
    }

    let mut out_rows = Vec::with_capacity(rows.len());
    for row in rows {
        // Üst düzey ilk `&` konumunu bul.
        let rb = row.as_bytes();
        let mut amp = None;
        let mut d = 0usize;
        let mut k = 0;
        while k < rb.len() {
            if rb[k] == b'\\' {
                k += if k + 1 < rb.len() { 2 } else { 1 };
                continue;
            }
            if rb[k] == b'{' {
                d += 1;
            } else if rb[k] == b'}' {
                d = d.saturating_sub(1);
            } else if rb[k] == b'&' && d == 0 {
                amp = Some(k);
                break;
            }
            k += 1;
        }
        if let Some(pos) = amp {
            let left = rewrite_latex(&row[..pos]);
            let right_raw = row[pos + 1..].trim();
            if right_raw.is_empty() {
                out_rows.push(left);
            } else {
                let right = preprocess_text_body(right_raw);
                out_rows.push(format!("{left} & \\text{{{right}}}"));
            }
        } else {
            out_rows.push(rewrite_latex(&row));
        }
    }
    out_rows.join(" \\\\ ")
}

/// `eqnarray` / `eqnarray*` gövdesindeki `& = &` çift hizalama sütununu tek `&=`'e indirir.
fn transform_eqnarray_body(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut amp_in_row = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'\\' && depth == 0 {
                amp_in_row = 0;
                out.push_str("\\\\");
                i += 2;
                continue;
            }
            let ch_len = body[i + 1..].chars().next().map_or(0, |c| c.len_utf8());
            out.push_str(&body[i..i + 1 + ch_len]);
            i += 1 + ch_len;
            continue;
        }
        if bytes[i] == b'{' {
            depth += 1;
        } else if bytes[i] == b'}' {
            depth = depth.saturating_sub(1);
        } else if bytes[i] == b'&' && depth == 0 {
            amp_in_row += 1;
            if amp_in_row == 2 {
                // İkinci `&` genelde `a &=& b`'deki kapanış; boşlukla değiştir.
                out.push(' ');
                i += 1;
                continue;
            }
        }
        let ch_len = body[i..].chars().next().map_or(1, |c| c.len_utf8());
        out.push_str(&body[i..i + ch_len]);
        i += ch_len;
    }
    rewrite_latex(&out)
}

/// Eşleşen `\end{env}` konumunu (başlangıç, bitiş) döndürür (iç içe aynı ortamı sayarak).
fn find_matching_end(s: &str, start: usize, env: &str) -> Option<(usize, usize)> {
    let begin_pat = format!("\\begin{{{env}}}");
    let end_pat = format!("\\end{{{env}}}");
    let mut depth = 1usize;
    let mut i = start;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if s[i..].starts_with(&begin_pat) {
                depth += 1;
                i += begin_pat.len();
                continue;
            }
            if s[i..].starts_with(&end_pat) {
                depth -= 1;
                if depth == 0 {
                    return Some((i, i + end_pat.len()));
                }
                i += end_pat.len();
                continue;
            }
            i += if i + 1 < bytes.len() { 2 } else { 1 };
            continue;
        }
        i += 1;
    }
    None
}

fn rewrite_latex(s: &str) -> String {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 8);
    let mut i = 0;

    while i < len {
        // Yorum satırı: `% ...` sonuna kadar olduğu gibi bırak (mitex yoksayar).
        if bytes[i] == b'%' {
            let nl = s[i..].find('\n').map_or(len, |p| i + p);
            out.push_str(&s[i..nl]);
            i = nl;
            continue;
        }

        if bytes[i] != b'\\' {
            let ch_len = s[i..].chars().next().map_or(1, |c| c.len_utf8());
            out.push_str(&s[i..i + ch_len]);
            i += ch_len;
            continue;
        }

        // Satır sonu `\\`, `\\*`, `\\[6pt]`, `\\*[6pt]`
        if i + 1 < len && bytes[i + 1] == b'\\' {
            out.push_str("\\\\");
            let mut next = i + 2;
            if next < len && bytes[next] == b'*' {
                next += 1;
            }
            if let Some((dim, end)) = read_bracketed(s, next) {
                if looks_like_tex_dim(dim) {
                    next = end;
                }
            }
            i = next;
            continue;
        }

        // Komut adını oku: `\foo` veya `\foo*`
        if i + 1 >= len {
            out.push('\\');
            break;
        }
        if !bytes[i + 1].is_ascii_alphabetic() {
            // Tek karakterli kaçış (`\,`, `\;`, `\{`, `\|`, `\ ` vb.)
            let ch_len = s[i + 1..].chars().next().map_or(0, |c| c.len_utf8());
            out.push_str(&s[i..i + 1 + ch_len]);
            i += 1 + ch_len;
            continue;
        }

        let mut end = i + 1;
        while end < len && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        let has_star = end < len && bytes[end] == b'*';
        let name = &s[i + 1..end];
        let full_end = if has_star { end + 1 } else { end };

        // 1) Ortamlar (`\begin{...}`)
        if name == "begin" && !has_star {
            if let Some((env_raw, after_begin)) = read_braced(s, end) {
                let env = env_raw.trim();
                // Özel gövde dönüşümü gereken ortamlar:
                if matches!(env, "cases*" | "dcases*" | "rcases*") {
                    if let Some((end_start, end_finish)) = find_matching_end(s, after_begin, env) {
                        let target = if env == "rcases*" { "rcases" } else { "cases" };
                        let body = transform_starred_cases_body(&s[after_begin..end_start]);
                        out.push_str(&format!("\\begin{{{target}}}{body}\\end{{{target}}}"));
                        i = end_finish;
                        continue;
                    }
                }
                if matches!(env, "eqnarray" | "eqnarray*") {
                    if let Some((end_start, end_finish)) = find_matching_end(s, after_begin, env) {
                        let body = transform_eqnarray_body(&s[after_begin..end_start]);
                        out.push_str(&format!("\\begin{{aligned}}{body}\\end{{aligned}}"));
                        i = end_finish;
                        continue;
                    }
                }
                if env == "subequations" {
                    if let Some((end_start, end_finish)) = find_matching_end(s, after_begin, env) {
                        out.push_str(&rewrite_latex(&s[after_begin..end_start]));
                        i = end_finish;
                        continue;
                    }
                }
                // Mathtools yıldızlı matrisler: `\begin{bmatrix*}[r]` -> `\begin{bmatrix}`
                if let Some(base) = env.strip_suffix('*') {
                    if matches!(base, "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "matrix") {
                        let mut next = after_begin;
                        if let Some((opt, after_opt)) = read_bracketed(s, next) {
                            if matches!(opt.trim(), "l" | "c" | "r") {
                                next = after_opt;
                            }
                        }
                        out.push_str(&format!("\\begin{{{base}}}"));
                        i = next;
                        continue;
                    }
                }
                // Doğrudan ad eşlemesi veya isteğe bağlı dikey hizalama `[t]`/`[b]`/`[c]` temizliği:
                let mapped = map_env_name(env);
                let target = mapped.unwrap_or(env);
                let mut next = after_begin;
                if matches!(target, "aligned" | "gathered" | "mitexarray" | "array" | "subarray") {
                    if let Some((opt, after_opt)) = read_bracketed(s, next) {
                        if matches!(opt.trim(), "t" | "b" | "c") {
                            next = after_opt;
                        }
                    }
                }
                if mapped.is_some() || next != after_begin {
                    out.push_str(&format!("\\begin{{{target}}}"));
                    i = next;
                    continue;
                }
            }
        }
        if name == "end" && !has_star {
            if let Some((env_raw, after_end)) = read_braced(s, end) {
                let env = env_raw.trim();
                if let Some(base) = env.strip_suffix('*') {
                    if matches!(base, "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "matrix") {
                        out.push_str(&format!("\\end{{{base}}}"));
                        i = after_end;
                        continue;
                    }
                }
                if let Some(mapped) = map_env_name(env) {
                    out.push_str(&format!("\\end{{{mapped}}}"));
                    i = after_end;
                    continue;
                }
            }
        }

        // 2) Metin komutları (`\text`, `\mbox`, `\textbf`, ...)
        if !has_star && TEXT_CMDS.contains(&name) {
            if let Some((body, after)) = read_braced(s, end) {
                let cmd = if name == "mbox" { "text" } else { name };
                out.push('\\');
                out.push_str(cmd);
                out.push('{');
                out.push_str(&preprocess_text_body(body));
                out.push('}');
                i = after;
                continue;
            }
        }

        // 3) `\mathscr{...}` -> `\mathcal{\u{E010}...}` (modernize'da `scr(...)` olur)
        if name == "mathscr" && !has_star {
            if let Some((arg, after)) = read_arg(s, end) {
                out.push_str("\\mathcal{");
                out.push(MARK_SCR);
                out.push_str(&rewrite_latex(arg));
                out.push('}');
                i = after;
                continue;
            }
        }

        // 4) `\mathbbm{...}` / `\mathds{...}` -> `\mathbb{...}`
        if matches!(name, "mathbbm" | "mathds") && !has_star {
            out.push_str("\\mathbb");
            i = end;
            continue;
        }

        // 5) `\tag{...}` ve `\tag*{...}` -> sağda parantezli / düz etiket
        if name == "tag" {
            if let Some((arg, after)) = read_braced(s, full_end) {
                let body = preprocess_text_body(arg);
                if has_star {
                    out.push_str(&format!("\\qquad\\text{{{body}}}"));
                } else {
                    out.push_str(&format!("\\qquad\\text{{({body})}}"));
                }
                i = after;
                continue;
            }
        }

        // 6) `\DeclareMathOperator{\cmd}{name}` yoksay (hata vermesin)
        if name == "DeclareMathOperator" {
            if let Some((_, a1)) = read_braced(s, full_end) {
                if let Some((_, a2)) = read_braced(s, a1) {
                    i = a2;
                    continue;
                }
            }
        }

        // 7) `\sfrac{a}{b}` / `\nicefrac{a}{b}` -> `\tfrac{a}{b}`
        if matches!(name, "sfrac" | "nicefrac") && !has_star {
            if let Some((a, after_a)) = read_arg(s, end) {
                if let Some((b, after_b)) = read_arg(s, after_a) {
                    out.push_str(&format!(
                        "\\tfrac{{{}}}{{{}}}",
                        rewrite_latex(a),
                        rewrite_latex(b)
                    ));
                    i = after_b;
                    continue;
                }
            }
        }

        // 8) `\abs{x}` / `\abs*{x}` ve `\norm{x}` / `\norm*{x}`
        if name == "abs" {
            if let Some((arg, after)) = read_arg(s, full_end) {
                let inner = rewrite_latex(arg);
                if has_star {
                    out.push_str(&format!("\\left|{inner}\\right|"));
                } else {
                    out.push_str(&format!("|{inner}|"));
                }
                i = after;
                continue;
            }
        }
        if name == "norm" {
            if let Some((arg, after)) = read_arg(s, full_end) {
                let inner = rewrite_latex(arg);
                if has_star {
                    out.push_str(&format!("\\left\\|{inner}\\right\\|"));
                } else {
                    out.push_str(&format!("\\|{inner}\\|"));
                }
                i = after;
                continue;
            }
        }

        // 9) `\cancelto{val}{expr}` -> `\overset{val}{\cancel{expr}}`
        if name == "cancelto" && !has_star {
            if let Some((val, after_v)) = read_arg(s, end) {
                if let Some((expr, after_e)) = read_arg(s, after_v) {
                    out.push_str(&format!(
                        "\\overset{{{}}}{{\\cancel{{{}}}}}",
                        rewrite_latex(val),
                        rewrite_latex(expr)
                    ));
                    i = after_e;
                    continue;
                }
            }
        }

        // 10) `\xrightarrow[below]{above}` ve diğer xarrow komutları
        if !has_star && XARROW_CMDS.contains(&name) {
            if let Some((below, after_b)) = read_bracketed(s, end) {
                if let Some((above, after_a)) = read_arg(s, after_b) {
                    let b = rewrite_latex(below);
                    let a = rewrite_latex(above);
                    if a.trim().is_empty() {
                        out.push_str(&format!("\\underset{{{b}}}{{\\{name}{{\\phantom{{{b}}}}}}}"));
                    } else {
                        out.push_str(&format!("\\underset{{{b}}}{{\\{name}{{{a}}}}}"));
                    }
                    i = after_a;
                    continue;
                }
            }
        }

        // 11) `\not=` -> `\neq`, `\not\in` -> `\notin` vb.
        if name == "not" && !has_star {
            let next_i = skip_ws(bytes, end);
            let rest = &s[next_i..];
            if let Some(&(pat, repl)) = NOT_COMBOS.iter().find(|&&(p, _)| {
                rest.starts_with(p)
                    && !(p.starts_with('\\')
                        && rest.as_bytes().get(p.len()).is_some_and(u8::is_ascii_alphabetic))
            }) {
                out.push_str(repl);
                i = next_i + pat.len();
                continue;
            }
        }

        // 12) Ek standart komut ve sembol eşlemeleri
        if !has_star {
            if name == "textsc" {
                if let Some((body, after)) = read_braced(s, end) {
                    out.push_str(&format!("\\text{{{}}}", preprocess_text_body(body)));
                    i = after;
                    continue;
                }
            }
            if matches!(name, "intertext" | "shortintertext") {
                if let Some((body, after)) = read_braced(s, end) {
                    out.push_str(&format!(" \\\\ \\text{{{}}} \\\\ ", preprocess_text_body(body)));
                    i = after;
                    continue;
                }
            }
            if name == "widebar" {
                out.push_str("\\overline");
                i = end;
                continue;
            }
            if name == "cfrac" {
                // `\cfrac[l]{a}{b}` isteğe bağlı hizalama argümanını temizle.
                if let Some((opt, after_opt)) = read_bracketed(s, end) {
                    if matches!(opt.trim(), "l" | "r" | "c") {
                        out.push_str("\\cfrac");
                        i = after_opt;
                        continue;
                    }
                }
            }
            if name == "cline" {
                if let Some((_, after)) = read_braced(s, end) {
                    i = after;
                    continue;
                }
            }
            if matches!(name, "mkern" | "kern" | "mskip" | "hskip") {
                // `\mkern-3mu` / `\kern 2pt` gibi komut + boyutu temizle.
                let mut j = skip_ws(bytes, end);
                if j < len && matches!(bytes[j], b'-' | b'+') {
                    j += 1;
                }
                let num_start = j;
                while j < len && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                    j += 1;
                }
                if j > num_start {
                    let unit_start = j;
                    while j < len && bytes[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                    if j > unit_start {
                        i = j;
                        continue;
                    }
                }
                i = end;
                continue;
            }
            if name == "textsuperscript" {
                if let Some((body, after)) = read_braced(s, end) {
                    out.push_str(&format!("^{{\\text{{{}}}}}", preprocess_text_body(body)));
                    i = after;
                    continue;
                }
            }
            if name == "textsubscript" {
                if let Some((body, after)) = read_braced(s, end) {
                    out.push_str(&format!("_{{\\text{{{}}}}}", preprocess_text_body(body)));
                    i = after;
                    continue;
                }
            }
            if name == "underrightarrow" {
                if let Some((arg, after)) = read_arg(s, end) {
                    out.push_str(&format!("\\underset{{\\to}}{{{}}}", rewrite_latex(arg)));
                    i = after;
                    continue;
                }
            }
            if name == "underleftarrow" {
                if let Some((arg, after)) = read_arg(s, end) {
                    out.push_str(&format!("\\underset{{\\leftarrow}}{{{}}}", rewrite_latex(arg)));
                    i = after;
                    continue;
                }
            }
            if OPERATOR_CMDS.contains(&name) {
                out.push_str(&format!("\\operatorname{{{name}}}"));
                i = end;
                continue;
            }
            match name {
                "C" => {
                    out.push_str("\\mathbb{C}");
                    i = end;
                    continue;
                }
                "dd" => {
                    out.push_str("\\,\\mathrm{d}");
                    i = end;
                    continue;
                }
                "varlimsup" => {
                    out.push_str("\\overline{\\lim}");
                    i = end;
                    continue;
                }
                "varliminf" => {
                    out.push_str("\\underline{\\lim}");
                    i = end;
                    continue;
                }
                "iddots" | "adots" => {
                    out.push('⋰');
                    i = end;
                    continue;
                }
                "iiiint" => {
                    out.push('⨌');
                    i = end;
                    continue;
                }
                "idotsint" => {
                    out.push_str("\\int\\cdots\\int");
                    i = end;
                    continue;
                }
                "defeq" => {
                    out.push_str("\\coloneqq");
                    i = end;
                    continue;
                }
                "eqdef" => {
                    out.push_str("\\triangleq");
                    i = end;
                    continue;
                }
                "indep" | "Perp" => {
                    out.push('⫫');
                    i = end;
                    continue;
                }
                "xlongrightarrow" => {
                    out.push_str("\\xrightarrow");
                    i = end;
                    continue;
                }
                "xlongleftarrow" => {
                    out.push_str("\\xleftarrow");
                    i = end;
                    continue;
                }
                "nleqslant" => {
                    out.push_str("\\nleq");
                    i = end;
                    continue;
                }
                "strut" | "allowbreak" | "qedhere" | "linebreak" | "hdashline" => {
                    i = end;
                    continue;
                }
                _ => {}
            }
        }

        // Bilinen diğer komutlar: olduğu gibi bırak (`*` yalnız bilinen yıldızlı komutlardaysa koru).
        if has_star && matches!(name, "operatorname" | "newcommand" | "renewcommand" | "providecommand") {
            out.push_str(&s[i..full_end]);
            i = full_end;
        } else {
            out.push_str(&s[i..end]);
            i = end;
        }
    }

    out
}

fn map_env_name(env: &str) -> Option<&'static str> {
    match env {
        "gather*" => Some("gather"),
        "multline" | "multline*" => Some("gathered"),
        "flalign" | "flalign*" => Some("aligned"),
        "alignat" | "alignat*" => Some("alignedat"),
        "dcases" => Some("cases"),
        _ => None,
    }
}

/// Matris / cases / array ortamlarının sonundaki gereksiz `\\` satır sonunu temizler.
fn strip_trailing_row_breaks(s: &str) -> String {
    let mut out = s.to_string();
    for env in TRAILING_NEWLINE_ENVS {
        let needle = format!("\\end{{{env}}}");
        let mut search_from = 0;
        while let Some(rel) = out[search_from..].find(&needle) {
            let pos = search_from + rel;
            let trimmed_end = out[..pos].trim_end().len();
            if trimmed_end >= 2 && out.as_bytes()[trimmed_end - 2] == b'\\' && out.as_bytes()[trimmed_end - 1] == b'\\' {
                // `\\\\` değil, tek `\\` olduğundan emin ol.
                let slash_count = out[..trimmed_end].bytes().rev().take_while(|&b| b == b'\\').count();
                if slash_count % 2 == 0 {
                    out.replace_range((trimmed_end - 2)..trimmed_end, "");
                    search_from = pos - 2 + needle.len();
                    continue;
                }
            }
            search_from = pos + needle.len();
        }
    }
    out
}

/// mitex'in ürettiği Typst çıktısını Typst 0.15'e uyarlar:
/// - Eski sembol adlarını (`sect`, `diff`, `angle.l`, ...) yenileriyle değiştirir
/// - `\mathscr` işaretini `scr(...)` çağrısına çevirir
/// - `\text{...}` içinde korunan kaçış karakterlerini gerçek Typst metin kaçışlarına döndürür
pub fn modernize(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut chars = code.char_indices().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some((i, c)) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            continue;
        }
        match c {
            ESC_DOLLAR => {
                out.push_str("\\$");
                continue;
            }
            ESC_AMP => {
                out.push('&');
                continue;
            }
            ESC_HASH => {
                out.push_str("\\#");
                continue;
            }
            ESC_UNDER => {
                out.push_str("\\_");
                continue;
            }
            ESC_PERCENT => {
                out.push('%');
                continue;
            }
            ESC_LBRACE => {
                out.push('{');
                continue;
            }
            ESC_RBRACE => {
                out.push('}');
                continue;
            }
            _ => {}
        }
        if c.is_ascii_alphabetic() {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if d.is_ascii_alphanumeric() || d == '.' {
                    end = j + d.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let ident = &code[i..end];
            // `cal(\u{E010} ...)` -> `scr(...)`
            if ident == "cal" && code[end..].starts_with('(') {
                let after_paren = &code[end + 1..];
                let ws_len = after_paren.len() - after_paren.trim_start().len();
                if after_paren[ws_len..].starts_with(MARK_SCR) {
                    out.push_str("scr(");
                    // `(` + boşluk + MARK_SCR + mitex'in eklediği tek boşluğu tüket
                    let mut skip = 1 + ws_len + MARK_SCR.len_utf8();
                    if code[end + skip..].starts_with(' ') {
                        skip += 1;
                    }
                    let target_pos = end + skip;
                    while let Some(&(pos, _)) = chars.peek() {
                        if pos < target_pos {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
            let trimmed = ident.trim_end_matches('.');
            match RENAMES.iter().find(|(old, _)| *old == trimmed) {
                Some((_, new)) => {
                    out.push_str(new);
                    out.push_str(&ident[trimmed.len()..]);
                }
                None => out.push_str(ident),
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{modernize, preprocess_latex};

    #[test]
    fn renames_whole_identifiers() {
        assert_eq!(modernize("A sect B"), "A inter B");
        assert_eq!(modernize("sect.big_(i)"), "inter.big_(i)");
        assert_eq!(modernize("section + \"sect\""), "section + \"sect\"");
        assert_eq!(modernize("x diff y"), "x partial y");
    }

    #[test]
    fn rewrites_ams_envs_and_spacing() {
        assert_eq!(
            preprocess_latex(r"\begin{gather*} a = b \\[6pt] c = d \end{gather*}"),
            r"\begin{gather} a = b \\ c = d \end{gather}"
        );
        assert_eq!(
            preprocess_latex(r"\begin{bmatrix*}[r] 1 & 2 \\ 3 & 4 \\ \end{bmatrix*}"),
            r"\begin{bmatrix} 1 & 2 \\ 3 & 4  \end{bmatrix}"
        );
    }

    #[test]
    fn rewrites_commands_and_xarrow_below() {
        assert_eq!(preprocess_latex(r"\mbox{hi}"), r"\text{hi}");
        assert_eq!(preprocess_latex(r"\abs*{x} + \norm{v}"), r"\left|x\right| + \|v\|");
        assert_eq!(
            preprocess_latex(r"\xrightarrow[n\to\infty]{a.s.}"),
            r"\underset{n\to\infty}{\xrightarrow{a.s.}}"
        );
        assert_eq!(preprocess_latex(r"a \not= b, x \not\in S"), r"a \neq b, x \notin S");
    }

    #[test]
    fn rewrites_starred_cases_and_scr() {
        let out = preprocess_latex(r"\begin{cases*} x^2 & if $x \ge 0$ \\ 0 & otherwise \end{cases*}");
        assert!(out.contains(r"\begin{cases}"));
        assert!(out.contains(r"\text{if $x \ge 0$}"));
        assert!(out.contains(r"\text{otherwise}"));

        let scr_pre = preprocess_latex(r"\mathscr{F}");
        let typst = mitex::convert_math(&scr_pre, Some(mitex_spec_gen::DEFAULT_SPEC.clone())).unwrap();
        assert_eq!(modernize(&typst).trim(), "scr(F )");
    }
}
