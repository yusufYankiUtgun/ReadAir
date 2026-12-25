//! Typst kaynağı üretirken metin kaçışları.

/// Metni Typst işaretlemesine güvenle yerleştirir: özel karakterler ters eğik çizgiyle kaçışlanır.
/// Tırnaklar kaçışlanmaz; Typst onları tipografik tırnağa çevirir.
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        match c {
            '\\' | '/' | '[' | ']' | '{' | '}' | '#' | '*' | '_' | '+' | '=' | '-' | '~' | '`'
            | '$' | '<' | '>' | '@' | '.' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

/// Typst dize sabiti (`"..."`).
pub fn string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup() {
        assert_eq!(escape_markup("a*b_c #x"), "a\\*b\\_c \\#x");
        assert_eq!(escape_markup("1. madde"), "1\\. madde");
    }

    #[test]
    fn string_literal_escapes() {
        assert_eq!(string_literal("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}
