//! Tuş simgelerinden karaktere çeviri, kısayol ayrıştırma ve ölü tuş birleştirme.

/// Eski (Unicode dışı) keysym blokları: Latin-2 … Latin-9 ve Türkçe.
const LEGACY: &[(u32, u32)] = &[
    (0x1a1, 0x104), (0x1a2, 0x2d8), (0x1a3, 0x141), (0x1a5, 0x13d), (0x1a6, 0x15a), (0x1a9, 0x160), (0x1aa, 0x15e), (0x1ab, 0x164),
    (0x1ac, 0x179), (0x1ae, 0x17d), (0x1af, 0x17b), (0x1b1, 0x105), (0x1b2, 0x2db), (0x1b3, 0x142), (0x1b5, 0x13e), (0x1b6, 0x15b),
    (0x1b7, 0x2c7), (0x1b9, 0x161), (0x1ba, 0x15f), (0x1bb, 0x165), (0x1bc, 0x17a), (0x1bd, 0x2dd), (0x1be, 0x17e), (0x1bf, 0x17c),
    (0x1c0, 0x154), (0x1c3, 0x102), (0x1c5, 0x139), (0x1c6, 0x106), (0x1c8, 0x10c), (0x1ca, 0x118), (0x1cc, 0x11a), (0x1cf, 0x10e),
    (0x1d0, 0x110), (0x1d1, 0x143), (0x1d2, 0x147), (0x1d5, 0x150), (0x1d8, 0x158), (0x1d9, 0x16e), (0x1db, 0x170), (0x1de, 0x162),
    (0x1e0, 0x155), (0x1e3, 0x103), (0x1e5, 0x13a), (0x1e6, 0x107), (0x1e8, 0x10d), (0x1ea, 0x119), (0x1ec, 0x11b), (0x1ef, 0x10f),
    (0x1f0, 0x111), (0x1f1, 0x144), (0x1f2, 0x148), (0x1f5, 0x151), (0x1f8, 0x159), (0x1f9, 0x16f), (0x1fb, 0x171), (0x1fe, 0x163),
    (0x1ff, 0x2d9), (0x2a9, 0x130), (0x2ab, 0x11e), (0x2b9, 0x131), (0x2bb, 0x11f), (0x20ac, 0x20ac), (0x13bc, 0x152), (0x13bd, 0x153),
    (0x13be, 0x178), (0xaa9, 0x2014), (0xaaa, 0x2013), (0xad0, 0x2018), (0xad1, 0x2019), (0xad2, 0x201c), (0xad3, 0x201d), (0xaae, 0x2026),
    (0xac9, 0x2122), (0x8a1, 0x23b7), (0x3b3, 0x157), (0x3bf, 0x14b), (0x3bd, 0x14a),
];

pub fn unicode(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_0000..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        0xffaa..=0xffaf | 0xffb0..=0xffb9 => char::from_u32(sym - 0xff80),
        0xffbd => Some('='),
        0xff80 => Some(' '),
        // Kiril ve Yunan blokları.
        0x6c0..=0x6ff => {
            const K: &str = "юабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
            K.chars().nth((sym - 0x6c0) as usize)
        }
        _ => LEGACY.iter().find(|l| l.0 == sym).and_then(|l| char::from_u32(l.1)),
    }
}

/// `<Control><Shift>e` biçimindeki kısayol → (değiştiriciler, keysym).
pub fn parse_accel(s: &str) -> Option<(u32, u32)> {
    let mut m = 0;
    let mut r = s;
    while let Some(i) = r.strip_prefix('<') {
        let (n, rest) = i.split_once('>')?;
        m |= match n.to_ascii_lowercase().as_str() {
            "control" | "ctrl" | "primary" => 4,
            "shift" => 1,
            "alt" => 8,
            "super" => 1 << 26,
            _ => return None,
        };
        r = rest;
    }
    let k = match r {
        "Return" => 0xff0d,
        "Escape" => 0xff1b,
        "Tab" => 0xff09,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Home" => 0xff50,
        "End" => 0xff57,
        "Page_Up" => 0xff55,
        "Page_Down" => 0xff56,
        "Delete" => 0xffff,
        "BackSpace" => 0xff08,
        "Insert" => 0xff63,
        "space" => 0x20,
        "plus" => 0x2b,
        "minus" => 0x2d,
        "equal" => 0x3d,
        "question" => 0x3f,
        "comma" => 0x2c,
        "period" => 0x2e,
        "KP_Add" => 0xffab,
        "KP_Subtract" => 0xffad,
        "KP_0" => 0xffb0,
        f if f.starts_with('F') && f[1..].parse::<u32>().is_ok() => 0xffbd + f[1..].parse::<u32>().ok()?,
        c if c.chars().count() == 1 => c.chars().next()? as u32,
        _ => return None,
    };
    Some((m, k))
}
/// Menülerde ve kısayol penceresinde görünen ad parçaları.
pub fn accel_parts(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut r = s;
    while let Some(i) = r.strip_prefix('<') {
        let Some((n, rest)) = i.split_once('>') else { break };
        v.push(
            match n.to_ascii_lowercase().as_str() {
                "control" | "ctrl" | "primary" => "Ctrl",
                "shift" => "Shift",
                "alt" => "Alt",
                _ => "Super",
            }
            .to_string(),
        );
        r = rest;
    }
    v.push(match r {
        "Return" => "Enter".into(),
        "Left" => "←".into(),
        "Right" => "→".into(),
        "Up" => "↑".into(),
        "Down" => "↓".into(),
        "plus" => "+".into(),
        "minus" => "-".into(),
        "equal" => "=".into(),
        "question" => "?".into(),
        "comma" => ",".into(),
        "space" => "Boşluk".into(),
        "Escape" => "Esc".into(),
        "Page_Up" => "Page Up".into(),
        "Page_Down" => "Page Down".into(),
        "KP_Add" => "KP +".into(),
        "KP_Subtract" => "KP -".into(),
        "KP_0" => "KP 0".into(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_string(),
    });
    v
}
/// Menüdeki yazım (GTK ile aynı): `Shift+Ctrl+E`, `Ctrl+Left`.
pub fn accel_label(s: &str) -> String {
    let mut v = accel_parts(s);
    let key = match s.rsplit('>').next().unwrap_or("") {
        k @ ("Return" | "Left" | "Right" | "Up" | "Down" | "Escape") => k.to_string(),
        _ => v.last().cloned().unwrap_or_default(),
    };
    v.pop();
    v.sort_by_key(|m| ["Shift", "Ctrl", "Alt", "Super"].iter().position(|x| x == m));
    v.push(key);
    v.join("+")
}

/// Ölü tuş (`dead_*`) ve sonraki harf.
pub fn compose(dead: u32, c: char) -> Option<char> {
    let (from, to): (&str, &str) = match dead {
        0xfe50 => ("aeiouAEIOU ", "àèìòùÀÈÌÒÙ`"),
        0xfe51 => ("aeiouyAEIOUYcCnNsSzZ ", "áéíóúýÁÉÍÓÚÝćĆńŃśŚźŹ´"),
        0xfe52 => ("aeiouAEIOU ", "âêîôûÂÊÎÔÛ^"),
        0xfe53 => ("anoANO ", "ãñõÃÑÕ~"),
        0xfe55 => ("aguAGU ", "ăğŭĂĞŬ˘"),
        0xfe56 => ("zZiIcCgGeE ", "żŻiİċĊġĠėĖ˙"),
        0xfe57 => ("aeiouyAEIOU ", "äëïöüÿÄËÏÖÜ¨"),
        0xfe58 => ("auAU ", "åůÅŮ°"),
        0xfe59 => ("ouOU ", "őűŐŰ˝"),
        0xfe5a => ("csznrdteCSZNRDTE ", "čšžňřďťěČŠŽŇŘĎŤĚˇ"),
        0xfe5b => ("csCStT ", "çşÇŞţŢ¸"),
        0xfe5c => ("aeAE ", "ąęĄĘ˛"),
        _ => return None,
    };
    from.chars().position(|x| x == c).and_then(|i| to.chars().nth(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkce_tuslar() {
        assert_eq!(unicode(0x2b9), Some('ı'));
        assert_eq!(unicode(0x2bb), Some('ğ'));
        assert_eq!(unicode(0x1ba), Some('ş'));
        assert_eq!(unicode(0x2a9), Some('İ'));
        assert_eq!(unicode(0xfc), Some('ü'));
        assert_eq!(unicode(0xffb7), Some('7'));
        assert_eq!(compose(0xfe52, 'a'), Some('â'));
    }
    #[test]
    fn kisayol() {
        assert_eq!(parse_accel("<Control><Shift>e"), Some((5, 0x65)));
        assert_eq!(parse_accel("F11"), Some((0, 0xffc8)));
        assert_eq!(accel_label("<Control>question"), "Ctrl+?");
        for (d, p) in [(0xfe52u32, "aeiou"), (0xfe5b, "cs")] {
            for c in p.chars() {
                assert!(compose(d, c).is_some());
            }
        }
    }
}
