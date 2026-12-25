"""Sayfa temaları ve renk matrisi.

Sayfa her zaman orijinal renkleriyle render edilir; tema çizim anında GPU'da
bir renk matrisiyle uygulanır. Her çıkış kanalı için:

    out_c = fg_c + (bg_c - fg_c) * L + k * (in_c - L)
    L     = 0.299 r + 0.587 g + 0.114 b

Beyaz kağıt -> bg, siyah yazı -> fg olur; (in_c - L) terimi renk tonunu korur.
"""

from dataclasses import dataclass

LUMA = (0.299, 0.587, 0.114)


@dataclass(frozen=True)
class PageTheme:
    id: str
    name: str
    bg: str
    fg: str


ORIGINAL = "original"
CUSTOM = "custom"

PRESETS = [
    PageTheme(ORIGINAL, "Orijinal", "#FFFFFF", "#000000"),
    PageTheme("sepia", "Sepya", "#F4ECD8", "#5B4636"),
    PageTheme("paper", "Kağıt", "#E9E6DF", "#2E2E2E"),
    PageTheme("dark-sepia", "Koyu Sepya", "#2B2621", "#E3D9C6"),
    PageTheme("dark-gray", "Koyu Gri", "#2E3033", "#D6D6D6"),
    PageTheme("charcoal", "Kömür", "#1E1F22", "#C9CCD1"),
    PageTheme("nord", "Gece Mavisi", "#2E3440", "#D8DEE9"),
    PageTheme("solarized", "Solarized", "#002B36", "#93A1A1"),
    PageTheme("oled", "OLED Siyah", "#000000", "#B8B8B8"),
]

DEFAULT_THEME = "dark-gray"
DEFAULT_CUSTOM_BG = "#262A2E"
DEFAULT_CUSTOM_FG = "#E6DCC8"
DEFAULT_VIBRANCE = 0.85


def find(theme_id, custom_bg=DEFAULT_CUSTOM_BG, custom_fg=DEFAULT_CUSTOM_FG):
    if theme_id == CUSTOM:
        return PageTheme(CUSTOM, "Özel", custom_bg, custom_fg)
    for t in PRESETS:
        if t.id == theme_id:
            return t
    return find(DEFAULT_THEME)


def hex_to_rgb(color):
    c = color.lstrip("#")
    return tuple(int(c[i:i + 2], 16) / 255.0 for i in (0, 2, 4))


def rgb_to_hex(rgb):
    return "#" + "".join(f"{round(max(0.0, min(1.0, v)) * 255):02X}" for v in rgb)


def luminance(rgb):
    return sum(w * v for w, v in zip(LUMA, rgb))


def is_dark(color):
    return luminance(hex_to_rgb(color)) < 0.5


def mix(a, b, t):
    """a ile b arasında doğrusal karışım (t=0 -> a)."""
    return tuple(x + (y - x) * t for x, y in zip(a, b))


def color_matrix(bg, fg, k=DEFAULT_VIBRANCE):
    """3x3 katsayı matrisi A[c][j] (giriş j -> çıkış c) ve ofset döndürür."""
    bg, fg = hex_to_rgb(bg), hex_to_rgb(fg)
    a = [[(bg[c] - fg[c] - k) * LUMA[j] + (k if c == j else 0.0) for j in range(3)]
         for c in range(3)]
    return a, fg


def apply(a, offset, rgb):
    """Matrisi bir renge uygular (test ve önizleme için), [0,1]'e kırpar."""
    return tuple(max(0.0, min(1.0, offset[c] + sum(a[c][j] * rgb[j] for j in range(3))))
                 for c in range(3))


def gsk_floats(a):
    """GSK'nın beklediği 16 float: floats[j*4 + c] = giriş j'nin çıkış c'ye katsayısı."""
    f = [0.0] * 16
    for c in range(3):
        for j in range(3):
            f[j * 4 + c] = a[c][j]
    f[15] = 1.0
    return f
