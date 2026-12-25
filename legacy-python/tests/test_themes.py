"""Renk matrisi testleri: python -m pytest tests/ ya da python tests/test_themes.py"""

import colorsys
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from readair import themes  # noqa: E402


def close(a, b, eps=1e-6):
    return all(abs(x - y) < eps for x, y in zip(a, b))


def test_white_becomes_bg_black_becomes_fg():
    for t in themes.PRESETS:
        a, off = themes.color_matrix(t.bg, t.fg, 0.85)
        assert close(themes.apply(a, off, (1, 1, 1)), themes.hex_to_rgb(t.bg)), t.id
        assert close(themes.apply(a, off, (0, 0, 0)), themes.hex_to_rgb(t.fg)), t.id


def test_hue_preserved_in_dark_theme():
    t = themes.find("dark-gray")
    a, off = themes.color_matrix(t.bg, t.fg, 1.0)
    for color in [(0.85, 0.1, 0.1), (0.1, 0.3, 0.9), (0.1, 0.6, 0.2)]:
        out = themes.apply(a, off, color)
        h_in = colorsys.rgb_to_hsv(*color)[0]
        h_out = colorsys.rgb_to_hsv(*out)[0]
        diff = min(abs(h_in - h_out), 1 - abs(h_in - h_out))
        assert diff < 0.05, (color, out)
        # koyu temada renkli yazı açık renge dönmeli
        assert themes.luminance(out) > themes.luminance(color) or themes.luminance(color) > 0.5


def test_gsk_layout():
    a = [[1, 2, 3], [4, 5, 6], [7, 8, 9]]
    f = themes.gsk_floats(a)
    # floats[j*4 + c] = giriş j -> çıkış c
    assert f[0 * 4 + 1] == a[1][0]
    assert f[2 * 4 + 0] == a[0][2]
    assert f[15] == 1.0


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
            print("ok", name)
