//! Markdown içindeki matematik ifadelerini `pulldown-cmark` blok ayrıştırmasından önce çıkarır.
//!
//! `pulldown-cmark`'ın yerleşik `ENABLE_MATH` eklentisi `$$...$$` bloklarını paragraf içi öğe
//! gibi işlediğinden çok satırlı formüllerdeki `=` (H1), `-` (H2/liste), `>` (alıntı), boş satır
//! veya tablo içi `|` karakterleri formülü parçalar; ayrıca `\[...\]`, `\(...\)`, `` $`...`$ ``,
//! ` ```math ` blokları ve çıplak `\begin{align}...\end{align}` ortamları desteklenmez.
//!
//! Bu modül kod blokları, satır içi kod ve YAML ön bilgisini koruyarak tüm standart Markdown
//! matematik biçimlerini ayıklar ve yerlerine Markdown'da etkisiz birer yer tutucu koyar.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedMath {
    pub latex: String,
    pub block: bool,
}

#[derive(Debug, Clone)]
pub struct ExtractedDoc {
    pub markdown: String,
    pub prefix: String,
    pub items: Vec<ExtractedMath>,
}

const BARE_ENVS: &[&str] = &[
    "equation",
    "equation*",
    "align",
    "align*",
    "alignat",
    "alignat*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "eqnarray",
    "eqnarray*",
    "split",
];

fn unique_prefix(input: &str) -> String {
    let mut prefix = String::from("RDMATH");
    while input.contains(&prefix) {
        prefix.push('Q');
    }
    prefix
}

/// Bir yer tutucu dizgesi üretir (yalnızca ASCII büyük harf ve rakam içerir).
pub fn placeholder(prefix: &str, idx: usize) -> String {
    format!("{prefix}X{idx}X")
}

/// `text` içindeki yer tutucuları ayırır; sırayla düz metin ve matematik dizini üretir.
pub enum TextPart<'a> {
    Text(&'a str),
    Math(usize),
}

pub fn split_placeholders<'a>(text: &'a str, prefix: &str, count: usize) -> Vec<TextPart<'a>> {
    if count == 0 || !text.contains(prefix) {
        return vec![TextPart::Text(text)];
    }
    let marker = format!("{prefix}X");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find(&marker) {
        let start = pos + rel;
        let digits_start = start + marker.len();
        let rest = &text[digits_start..];
        let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_len > 0 && rest.as_bytes().get(digits_len) == Some(&b'X') {
            if let Ok(idx) = rest[..digits_len].parse::<usize>() {
                if idx < count {
                    if start > pos {
                        out.push(TextPart::Text(&text[pos..start]));
                    }
                    out.push(TextPart::Math(idx));
                    pos = digits_start + digits_len + 1;
                    continue;
                }
            }
        }
        // Gerçek yer tutucu değil: marker'ı düz metin olarak ilerlet.
        out.push(TextPart::Text(&text[pos..digits_start]));
        pos = digits_start;
    }
    if pos < text.len() {
        out.push(TextPart::Text(&text[pos..]));
    }
    out
}

/// Satır başındaki alıntı öneklerini (`> `) ayırır; önek dilimini ve geri kalanı döndürür.
fn split_quote_prefix(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut last_quote_end = 0;
    loop {
        let mut j = i;
        let mut spaces = 0;
        while j < bytes.len() && bytes[j] == b' ' && spaces < 3 {
            j += 1;
            spaces += 1;
        }
        if j < bytes.len() && bytes[j] == b'>' {
            j += 1;
            if j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            i = j;
            last_quote_end = j;
        } else {
            break;
        }
    }
    (&line[..last_quote_end], &line[last_quote_end..])
}

/// Alıntı derinliği (kaç tane `>` var).
fn quote_depth(prefix: &str) -> usize {
    prefix.bytes().filter(|&b| b == b'>').count()
}

/// Satırın başından en fazla `depth` adet `>` alıntı önekini soyar.
fn strip_quote_depth(line: &str, depth: usize) -> &str {
    if depth == 0 {
        return line;
    }
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut stripped = 0;
    while stripped < depth {
        let mut j = i;
        let mut spaces = 0;
        while j < bytes.len() && bytes[j] == b' ' && spaces < 3 {
            j += 1;
            spaces += 1;
        }
        if j < bytes.len() && bytes[j] == b'>' {
            j += 1;
            if j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            i = j;
            stripped += 1;
        } else {
            break;
        }
    }
    &line[i..]
}

/// Kod bloğu çiti açılışı mı? (` ``` ` veya `~~~`, en az 3 karakter).
/// Dönen değer: `(çit karakteri, uzunluk, bilgi dizgesi)`.
fn parse_fence_open(after_quote: &str) -> Option<(u8, usize, &str)> {
    let bytes = after_quote.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' && i < 3 {
        i += 1;
    }
    let ch = *bytes.get(i)?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let mut len = 0;
    while i + len < bytes.len() && bytes[i + len] == ch {
        len += 1;
    }
    if len < 3 {
        return None;
    }
    let info = after_quote[i + len..].trim();
    // Backtick çitlerinin bilgi dizgesinde backtick olamaz (CommonMark kuralı).
    if ch == b'`' && info.contains('`') {
        return None;
    }
    Some((ch, len, info))
}

/// Kod bloğu çiti kapanışı mı?
fn is_fence_close(after_quote: &str, ch: u8, min_len: usize) -> bool {
    let bytes = after_quote.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' && i < 3 {
        i += 1;
    }
    let mut len = 0;
    while i + len < bytes.len() && bytes[i + len] == ch {
        len += 1;
    }
    if len < min_len {
        return false;
    }
    after_quote[i + len..].trim().is_empty()
}

/// Satırın `\begin{ENV}` ile başlayıp başlamadığını denetler (yalnızca bilinen üst düzey ortamlar).
fn parse_bare_env_start(trimmed: &str) -> Option<&'static str> {
    let rest = trimmed.strip_prefix("\\begin{")?;
    let end = rest.find('}')?;
    let env_name = rest[..end].trim();
    BARE_ENVS.iter().copied().find(|&e| e == env_name)
}

/// Metinde kaçışlanmamış `needle` aranır (`\` çiftlerini atlayarak).
fn find_unescaped(s: &str, needle: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let nbytes = needle.as_bytes();
    if nbytes.is_empty() || bytes.len() < nbytes.len() {
        return None;
    }
    let mut i = 0;
    while i + nbytes.len() <= bytes.len() {
        if bytes[i] == b'\\' {
            // Eğer needle'ın kendisi `\` ile başlıyorsa (ör. `\]`, `\)`), önce needle'ı dene!
            if nbytes[0] == b'\\' && bytes[i..].starts_with(nbytes) {
                return Some(i);
            }
            // Aksi hâlde `\\` veya `\$` gibi kaçışı atla.
            i += if i + 1 < bytes.len() { 2 } else { 1 };
            continue;
        }
        if bytes[i..].starts_with(nbytes) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Tek satırlık satır içi `\[ ... \]` ifadesinin kaçışlı köşeli ayraç değil, gerçek matematik
/// olup olmadığını belirler.
fn looks_like_inline_bracket_math(content: &str) -> bool {
    let t = content.trim();
    if t.is_empty() {
        return false;
    }
    // LaTeX komutu (`\frac`, `\alpha`, `\sum` vb.)
    let bytes = t.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'\\' && bytes[i + 1].is_ascii_alphabetic() {
            return true;
        }
    }
    // Yaygın matematik işleçleri
    t.chars().any(|c| matches!(c, '=' | '^' | '_' | '+' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '∑' | '∫' | '√' | '∞'))
}

/// Markdown metninden tüm matematik bloklarını ve satır içi formülleri çıkarır.
pub fn extract(input: &str) -> ExtractedDoc {
    let prefix = unique_prefix(input);
    let mut items: Vec<ExtractedMath> = Vec::new();

    // Satır sonlarını koruyarak satırlara ayır (\r\n'i \n'e normalize et).
    let normalized = if input.contains('\r') {
        std::borrow::Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(input)
    };
    let lines: Vec<&str> = normalized.split('\n').collect();
    let n = lines.len();

    let mut out_lines: Vec<String> = Vec::with_capacity(n);
    let mut i = 0;

    // 1) Belge başındaki YAML ön bilgisini (`---\n...\n---`) dokunmadan koru.
    if n >= 2 && lines[0].trim() == "---" {
        let mut end = None;
        for (j, line) in lines.iter().enumerate().skip(1) {
            let t = line.trim();
            if t == "---" || t == "..." {
                end = Some(j);
                break;
            }
        }
        if let Some(end_idx) = end {
            for line in &lines[..=end_idx] {
                out_lines.push((*line).to_string());
            }
            i = end_idx + 1;
        }
    }

    // Blok düzeyinde tarama: kod çitleri, çok satırlı `$$`, `\[`, ` ```math `, çıplak ortamlar.
    let mut para_buf: Vec<String> = Vec::new();
    let flush_para = |buf: &mut Vec<String>,
                      out: &mut Vec<String>,
                      items: &mut Vec<ExtractedMath>,
                      prefix: &str| {
        if buf.is_empty() {
            return;
        }
        let joined = buf.join("\n");
        let processed = extract_inline_in_paragraph(&joined, prefix, items);
        out.push(processed);
        buf.clear();
    };

    while i < n {
        let line = lines[i];
        let (qprefix, after_quote) = split_quote_prefix(line);
        let qdepth = quote_depth(qprefix);

        // 2) Kod çiti (``` veya ~~~)
        if let Some((fch, flen, info)) = parse_fence_open(after_quote) {
            flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
            let lang = info.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
            let is_math_fence = matches!(lang.as_str(), "math" | "texmath" | "katex");

            // Kapanış çitini bul.
            let mut close = None;
            for j in (i + 1)..n {
                let inner = strip_quote_depth(lines[j], qdepth);
                if is_fence_close(inner, fch, flen) {
                    close = Some(j);
                    break;
                }
            }
            let end_idx = close.unwrap_or(n - 1);

            if is_math_fence && close.is_some() {
                let body: Vec<&str> = lines[(i + 1)..end_idx]
                    .iter()
                    .map(|l| strip_quote_depth(l, qdepth))
                    .collect();
                let latex = body.join("\n").trim().to_string();
                if !latex.is_empty() {
                    let idx = items.len();
                    items.push(ExtractedMath { latex, block: true });
                    out_lines.push(format!("{qprefix}{}", placeholder(&prefix, idx)));
                }
            } else {
                for l in &lines[i..=end_idx] {
                    out_lines.push((*l).to_string());
                }
            }
            i = end_idx + 1;
            continue;
        }

        // Boş satır (veya yalnız alıntı öneki) paragrafı kapatır.
        if after_quote.trim().is_empty() {
            flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
            out_lines.push(line.to_string());
            i += 1;
            continue;
        }

        let leading_ws_len = after_quote.len() - after_quote.trim_start().len();
        let leading_ws = &after_quote[..leading_ws_len];
        let trimmed = after_quote[leading_ws_len..].trim_end();

        // 3) Satır başı `$$` blok matematiği
        if let Some(after_open) = trimmed.strip_prefix("$$") {
            // Aynı satırda kapanıyor mu? (Örn. `$$E = mc^2$$`)
            if let Some(close_pos) = find_unescaped(after_open, "$$") {
                let latex = after_open[..close_pos].trim();
                let trailing = after_open[close_pos + 2..].trim();
                if !latex.is_empty() {
                    flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
                    let idx = items.len();
                    items.push(ExtractedMath { latex: latex.to_string(), block: true });
                    if trailing.is_empty() {
                        out_lines.push(format!("{qprefix}{leading_ws}{}", placeholder(&prefix, idx)));
                    } else {
                        let tail = extract_inline_in_paragraph(trailing, &prefix, &mut items);
                        out_lines.push(format!("{qprefix}{leading_ws}{} {tail}", placeholder(&prefix, idx)));
                    }
                    i += 1;
                    continue;
                }
            } else {
                // Çok satırlı `$$ ... $$` bloğu: kapanış `$$` satırını ara.
                let mut close_line = None;
                let mut close_col = 0;
                for j in (i + 1)..n {
                    let inner = strip_quote_depth(lines[j], qdepth);
                    if let Some(pos) = find_unescaped(inner, "$$") {
                        close_line = Some(j);
                        close_col = pos;
                        break;
                    }
                }
                if let Some(end_idx) = close_line {
                    flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
                    let mut body = String::new();
                    if !after_open.trim().is_empty() {
                        body.push_str(after_open.trim());
                        body.push('\n');
                    }
                    for l in &lines[(i + 1)..end_idx] {
                        body.push_str(strip_quote_depth(l, qdepth));
                        body.push('\n');
                    }
                    let last_inner = strip_quote_depth(lines[end_idx], qdepth);
                    let before_close = &last_inner[..close_col];
                    if !before_close.trim().is_empty() {
                        body.push_str(before_close);
                    }
                    let trailing = last_inner[close_col + 2..].trim();
                    let latex = body.trim().to_string();
                    if !latex.is_empty() {
                        let idx = items.len();
                        items.push(ExtractedMath { latex, block: true });
                        if trailing.is_empty() {
                            out_lines.push(format!("{qprefix}{leading_ws}{}", placeholder(&prefix, idx)));
                        } else {
                            let tail = extract_inline_in_paragraph(trailing, &prefix, &mut items);
                            out_lines.push(format!("{qprefix}{leading_ws}{} {tail}", placeholder(&prefix, idx)));
                        }
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
        }

        // 4) Satır başı `\[` blok matematiği
        if let Some(after_open) = trimmed.strip_prefix("\\[") {
            if let Some(close_pos) = find_unescaped(after_open, "\\]") {
                let latex = after_open[..close_pos].trim();
                let trailing = after_open[close_pos + 2..].trim();
                if !latex.is_empty() && (trailing.is_empty() || looks_like_inline_bracket_math(latex)) {
                    flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
                    let idx = items.len();
                    items.push(ExtractedMath { latex: latex.to_string(), block: true });
                    if trailing.is_empty() {
                        out_lines.push(format!("{qprefix}{leading_ws}{}", placeholder(&prefix, idx)));
                    } else {
                        let tail = extract_inline_in_paragraph(trailing, &prefix, &mut items);
                        out_lines.push(format!("{qprefix}{leading_ws}{} {tail}", placeholder(&prefix, idx)));
                    }
                    i += 1;
                    continue;
                }
            } else {
                // Çok satırlı `\[ ... \]`
                let mut close_line = None;
                let mut close_col = 0;
                for j in (i + 1)..n {
                    let inner = strip_quote_depth(lines[j], qdepth);
                    if parse_fence_open(inner).is_some() {
                        break;
                    }
                    if let Some(pos) = find_unescaped(inner, "\\]") {
                        close_line = Some(j);
                        close_col = pos;
                        break;
                    }
                }
                if let Some(end_idx) = close_line {
                    flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
                    let mut body = String::new();
                    if !after_open.trim().is_empty() {
                        body.push_str(after_open.trim());
                        body.push('\n');
                    }
                    for l in &lines[(i + 1)..end_idx] {
                        body.push_str(strip_quote_depth(l, qdepth));
                        body.push('\n');
                    }
                    let last_inner = strip_quote_depth(lines[end_idx], qdepth);
                    let before_close = &last_inner[..close_col];
                    if !before_close.trim().is_empty() {
                        body.push_str(before_close);
                    }
                    let trailing = last_inner[close_col + 2..].trim();
                    let latex = body.trim().to_string();
                    if !latex.is_empty() {
                        let idx = items.len();
                        items.push(ExtractedMath { latex, block: true });
                        if trailing.is_empty() {
                            out_lines.push(format!("{qprefix}{leading_ws}{}", placeholder(&prefix, idx)));
                        } else {
                            let tail = extract_inline_in_paragraph(trailing, &prefix, &mut items);
                            out_lines.push(format!("{qprefix}{leading_ws}{} {tail}", placeholder(&prefix, idx)));
                        }
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
        }

        // 5) Çıplak üst düzey LaTeX matematik ortamı (`\begin{align}...\end{align}` vb.)
        if let Some(env_name) = parse_bare_env_start(trimmed) {
            let end_tag = format!("\\end{{{env_name}}}");
            let mut found = None;
            for j in i..n {
                let inner = strip_quote_depth(lines[j], qdepth);
                if let Some(pos) = inner.find(&end_tag) {
                    found = Some((j, pos + end_tag.len()));
                    break;
                }
            }
            if let Some((end_idx, end_col)) = found {
                flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);
                let mut body = String::new();
                if end_idx == i {
                    body.push_str(&after_quote[leading_ws_len..end_col]);
                } else {
                    body.push_str(trimmed);
                    body.push('\n');
                    for l in &lines[(i + 1)..end_idx] {
                        body.push_str(strip_quote_depth(l, qdepth));
                        body.push('\n');
                    }
                    let last_inner = strip_quote_depth(lines[end_idx], qdepth);
                    body.push_str(&last_inner[..end_col]);
                }
                let last_inner = strip_quote_depth(lines[end_idx], qdepth);
                let trailing = last_inner[end_col..].trim();
                let idx = items.len();
                items.push(ExtractedMath { latex: body.trim().to_string(), block: true });
                if trailing.is_empty() {
                    out_lines.push(format!("{qprefix}{leading_ws}{}", placeholder(&prefix, idx)));
                } else {
                    let tail = extract_inline_in_paragraph(trailing, &prefix, &mut items);
                    out_lines.push(format!("{qprefix}{leading_ws}{} {tail}", placeholder(&prefix, idx)));
                }
                i = end_idx + 1;
                continue;
            }
        }

        para_buf.push(line.to_string());
        i += 1;
    }

    flush_para(&mut para_buf, &mut out_lines, &mut items, &prefix);

    ExtractedDoc {
        markdown: out_lines.join("\n"),
        prefix,
        items,
    }
}

/// Bir paragraf (veya tablo/liste bloğu) içindeki satır içi matematikleri çıkarır:
/// `$$...$$`, `\[...\]`, `\(...\)`, `` $`...`$ `` ve `$...$`.
/// Satır içi kod aralıklarına (`` `...` ``) ve kaçışlı karakterlere (`\$`, `\\`) dokunmaz.
fn extract_inline_in_paragraph(
    text: &str,
    prefix: &str,
    items: &mut Vec<ExtractedMath>,
) -> String {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // Satır içi kod aralığı (`` `...` ``) -> tamamen dokunmadan kopyala.
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < len && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(close_end) = find_closing_backticks(bytes, i + ticks, ticks) {
                out.push_str(&text[i..close_end]);
                i = close_end;
                continue;
            } else {
                out.push_str(&text[i..i + ticks]);
                i += ticks;
                continue;
            }
        }

        // Ters eğik çizgi: `\(` satır içi, `\[` blok, diğer kaçışlar (`\\`, `\$`, vb.) dokunulmaz.
        if bytes[i] == b'\\' && i + 1 < len {
            let next = bytes[i + 1];
            if next == b'(' {
                if let Some(rel) = find_unescaped(&text[i + 2..], "\\)") {
                    let latex = text[i + 2..i + 2 + rel].trim();
                    if !latex.is_empty() {
                        let idx = items.len();
                        items.push(ExtractedMath { latex: latex.to_string(), block: false });
                        out.push_str(&placeholder(prefix, idx));
                        i = i + 2 + rel + 2;
                        continue;
                    }
                }
            } else if next == b'[' {
                if let Some(rel) = find_unescaped(&text[i + 2..], "\\]") {
                    let raw = &text[i + 2..i + 2 + rel];
                    let latex = raw.trim();
                    if !latex.is_empty() && (raw.contains('\n') || looks_like_inline_bracket_math(latex)) {
                        let idx = items.len();
                        items.push(ExtractedMath { latex: latex.to_string(), block: true });
                        out.push_str(&placeholder(prefix, idx));
                        i = i + 2 + rel + 2;
                        continue;
                    }
                }
            }
            // Diğer kaçış ikilisi (`\\`, `\$`, `\` + noktalama vb.): ikisini birden kopyala.
            let ch_len = text[i + 1..].chars().next().map_or(0, |c| c.len_utf8());
            out.push_str(&text[i..i + 1 + ch_len]);
            i += 1 + ch_len;
            continue;
        }

        // Dolar işaretleri: `$$...$$`, `` $`...`$ ``, `$...$`
        if bytes[i] == b'$' {
            // 1) Satır içi `$$...$$`
            if i + 1 < len && bytes[i + 1] == b'$' {
                if let Some(rel) = find_unescaped(&text[i + 2..], "$$") {
                    let latex = text[i + 2..i + 2 + rel].trim();
                    if !latex.is_empty() {
                        let idx = items.len();
                        items.push(ExtractedMath { latex: latex.to_string(), block: true });
                        out.push_str(&placeholder(prefix, idx));
                        i = i + 2 + rel + 2;
                        continue;
                    }
                }
                out.push_str("$$");
                i += 2;
                continue;
            }

            // 2) GitHub `` $`...`$ `` satır içi matematiği
            if i + 1 < len && bytes[i + 1] == b'`' {
                if let Some(rel) = text[i + 2..].find("`$") {
                    let latex = text[i + 2..i + 2 + rel].trim();
                    if !latex.is_empty() {
                        let idx = items.len();
                        items.push(ExtractedMath { latex: latex.to_string(), block: false });
                        out.push_str(&placeholder(prefix, idx));
                        i = i + 2 + rel + 2;
                        continue;
                    }
                }
            }

            // 3) Standart `$...$` satır içi matematiği.
            // A) Bitişik biçim: `$x + y$` (açılış sonrası boşluk yok, kapanış öncesi boşluk yok).
            // B) Boşluklu biçim: `$ x + y $` (aynı satırda iki yanda da boşluk, para birimi değil,
            //    içerik gerçek matematik ifadesi — ChatGPT/LLM ve ders notlarında çok yaygın).
            let next_ch = text[i + 1..].chars().next();
            if let Some(nc) = next_ch {
                if !nc.is_whitespace() {
                    if let Some(close_idx) = find_inline_dollar_close(text, i + 1) {
                        let latex = &text[i + 1..close_idx];
                        if !latex.is_empty() {
                            let idx = items.len();
                            items.push(ExtractedMath {
                                latex: latex.to_string(),
                                block: false,
                            });
                            out.push_str(&placeholder(prefix, idx));
                            i = close_idx + 1;
                            continue;
                        }
                    }
                } else if nc == ' ' || nc == '\t' {
                    let prev_alnum = text[..i]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphanumeric);
                    if !prev_alnum {
                        if let Some(close_idx) = find_spaced_inline_dollar_close(text, i + 1) {
                            let latex = text[i + 1..close_idx].trim();
                            if !latex.is_empty() {
                                let idx = items.len();
                                items.push(ExtractedMath {
                                    latex: latex.to_string(),
                                    block: false,
                                });
                                out.push_str(&placeholder(prefix, idx));
                                i = close_idx + 1;
                                continue;
                            }
                        }
                    }
                }
            }

            out.push('$');
            i += 1;
            continue;
        }

        let ch_len = text[i..].chars().next().map_or(1, |c| c.len_utf8());
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }

    out
}

/// `start`'tan başlayarak tam `ticks` uzunluğunda kapanış backtick dizisini arar.
fn find_closing_backticks(bytes: &[u8], start: usize, ticks: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut run = 0;
            while i + run < bytes.len() && bytes[i + run] == b'`' {
                run += 1;
            }
            if run == ticks {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// `start` konumundan itibaren `$...$` için geçerli kapanış `$` konumunu bulur.
/// Kapanış `$`:
/// - `\$` ile kaçışlanmamış olmalı
/// - hemen önünde boşluk olmamalı
/// - hemen ardından ASCII rakam gelmemeli (`$5 ve $10` gibi para ifadelerini korur)
fn find_inline_dollar_close(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = start;
    while i < len {
        if bytes[i] == b'\\' {
            i += if i + 1 < len { 2 } else { 1 };
            continue;
        }
        // Satır içi kod aralığını atla ki açılmamış `$5` ile `` `kod$` `` eşleşmesin.
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < len && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(close_end) = find_closing_backticks(bytes, i + ticks, ticks) {
                i = close_end;
                continue;
            }
            i += ticks;
            continue;
        }
        if bytes[i] == b'$' {
            // `$$` satır içi kapanış değildir.
            if i + 1 < len && bytes[i + 1] == b'$' {
                return None;
            }
            let prev = text[start..i].chars().next_back();
            let prev_is_ws = prev.is_none_or(char::is_whitespace);
            let next_is_digit = bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit());
            // `($ 5` gibi parantez içi boşluklu para birimi açılışı kapanış değildir.
            let open_paren_currency = prev == Some('(')
                && text[i + 1..]
                    .strip_prefix(' ')
                    .and_then(|r| r.as_bytes().first())
                    .is_some_and(u8::is_ascii_digit);
            if !prev_is_ws && !next_is_digit && !open_paren_currency {
                return Some(i);
            }
            // Gerçek bir satır içi matematik içinde kaçışlanmamış ikinci bir `$` bulunmaz;
            // geçersiz bir `$`'ı (ör. `$10`) aşıp ilerideki başka bir `$` ile eşleşmeyelim.
            return None;
        }
        i += 1;
    }
    None
}

/// Aynı satırdaki `$ x + y $` biçimli boşluklu satır içi matematik için kapanış `$` arar.
/// Para birimlerini (`$ 5 ile $ 10`) korumak için kapanış `$` önünde boşluk olmalı,
/// ardından harf/rakam gelmemeli (ve ` 10` gibi para tutarı izlememeli), içerik ise
/// matematik sözdizimi veya tek bir simge olmalıdır.
fn find_spaced_inline_dollar_close(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = start;
    while i < len {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            return None;
        }
        if bytes[i] == b'\\' {
            i += if i + 1 < len { 2 } else { 1 };
            continue;
        }
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < len && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(close_end) = find_closing_backticks(bytes, i + ticks, ticks) {
                i = close_end;
                continue;
            }
            i += ticks;
            continue;
        }
        if bytes[i] == b'$' {
            if i + 1 < len && bytes[i + 1] == b'$' {
                return None;
            }
            let prev_is_space = matches!(bytes.get(i.wrapping_sub(1)), Some(b' ' | b'\t'));
            let next_ch = text[i + 1..].chars().next();
            let next_is_alnum = next_ch.is_some_and(char::is_alphanumeric);
            // `$ 5 ile $ 10` gibi: kapanış `$` sonrasında yalnız boşluk + rakam varsa para birimidir.
            let next_is_space_digit = text[i + 1..]
                .strip_prefix(' ')
                .and_then(|r| r.as_bytes().first())
                .is_some_and(u8::is_ascii_digit);
            if prev_is_space && !next_is_alnum && !next_is_space_digit {
                let inner = text[start..i].trim();
                if looks_like_spaced_inline_math(inner) {
                    return Some(i);
                }
            }
            return None;
        }
        i += 1;
    }
    None
}

fn looks_like_spaced_inline_math(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    // Tek harf / tek değişken (`x`, `n`, `α`, `X`)
    let mut chars = s.chars();
    if let (Some(first), None) = (chars.next(), chars.next()) {
        return first.is_alphabetic();
    }
    // Rakam + düz sözcük (`5 ile`, `10 and`) para ifadesidir.
    if s.as_bytes()[0].is_ascii_digit()
        && s.split_whitespace().nth(1).is_some_and(|w| w.chars().all(char::is_alphabetic) && w.len() >= 2)
    {
        return false;
    }
    // LaTeX komutu veya matematik işleçleri/ayraçları
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'\\' && (bytes[i + 1].is_ascii_alphabetic() || matches!(bytes[i + 1], b'{' | b'}' | b'|' | b',' | b';' | b':')) {
            return true;
        }
    }
    s.chars().any(|c| {
        matches!(
            c,
            '=' | '^' | '_' | '+' | '-' | '*' | '/' | '<' | '>' | '{' | '}' | '|' | '(' | ')' | '[' | ']'
                | '≤' | '≥' | '≠' | '≈' | '∑' | '∫' | '√' | '∞' | '∈' | '∉' | '⊂' | '⊆' | '∪' | '∩'
                | '→' | '⇒' | '⇔' | '×' | '·' | '±' | '∂' | '∇' | '∀' | '∃'
        ) || ('α'..='ω').contains(&c)
            || ('Α'..='Ω').contains(&c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_multiline_display_math_with_equals_and_blank_lines() {
        let md = "Intro:\n\n$$\nP(X \\leq a \\mid Y \\leq b)\n=\n\\frac{a}{b}\n$$\n\nAfter.";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 1);
        assert!(doc.items[0].block);
        assert!(doc.items[0].latex.contains("\n=\n"));
        assert!(!doc.markdown.contains("$$"));
    }

    #[test]
    fn extracts_latex_paren_and_bracket_and_fenced_math() {
        let md = "Inline \\(x^2\\) and\n\\[\n\\int_0^1 x\\,dx\n\\]\n```math\na + b\n```\n";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 3);
        assert!(!doc.items[0].block);
        assert_eq!(doc.items[0].latex, "x^2");
        assert!(doc.items[1].block);
        assert_eq!(doc.items[1].latex, "\\int_0^1 x\\,dx");
        assert!(doc.items[2].block);
        assert_eq!(doc.items[2].latex, "a + b");
    }

    #[test]
    fn ignores_code_blocks_inline_code_and_currency() {
        let md = "Cost $5 and $10 ($ 5 ve $ 10); bash $HOME ve $PATH.\n\n`$x^2$` and `` $$y$$ ``\n\n```python\nx = '$a$'\n```\n";
        let doc = extract(md);
        assert!(doc.items.is_empty(), "items: {:?}", doc.items);
    }

    #[test]
    fn extracts_spaced_inline_math() {
        let md = "Formül $ a + b = c $ ve $ x $ ile $ \\frac{1}{2} $ burada.";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 3);
        assert_eq!(doc.items[0].latex, "a + b = c");
        assert_eq!(doc.items[1].latex, "x");
        assert_eq!(doc.items[2].latex, "\\frac{1}{2}");
    }

    #[test]
    fn preserves_table_pipes_inside_inline_math() {
        let md = "| Formül | Not |\n|---|---|\n| $P(A | B)$ | ok |\n| $|x|$ | abs |\n";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 2);
        assert_eq!(doc.items[0].latex, "P(A | B)");
        assert_eq!(doc.items[1].latex, "|x|");
        // Tablo satırında fazladan `|` kalmamalı.
        assert_eq!(doc.markdown.lines().nth(2).unwrap().matches('|').count(), 3);
    }

    #[test]
    fn extracts_bare_align_and_github_backtick_math() {
        let md = "Inline $` a + b `$.\n\n\\begin{align*}\na &= b \\\\\nc &= d\n\\end{align*}\n";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 2);
        assert!(!doc.items[0].block);
        assert_eq!(doc.items[0].latex, "a + b");
        assert!(doc.items[1].block);
        assert!(doc.items[1].latex.starts_with("\\begin{align*}"));
    }

    #[test]
    fn skips_yaml_frontmatter() {
        let md = "---\ntitle: $5 guide\n---\n\nReal $x=1$.\n";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 1);
        assert_eq!(doc.items[0].latex, "x=1");
        assert!(doc.markdown.starts_with("---\ntitle: $5 guide\n---"));
    }

    #[test]
    fn leaves_escaped_markdown_brackets_alone() {
        let md = "See \\[Figure 1\\] for details and \\[ E = mc^2 \\] for math.\n";
        let doc = extract(md);
        assert_eq!(doc.items.len(), 1);
        assert_eq!(doc.items[0].latex, "E = mc^2");
        assert!(doc.markdown.contains("\\[Figure 1\\]"));
    }
}
