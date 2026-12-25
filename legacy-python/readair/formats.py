"""Belge açıcı (yalnızca render sürecinde kullanılır).

PDF, XPS, EPUB, MOBI, FB2 ve CBZ dosyalarını MuPDF doğrudan açar. Markdown ve
DOCX dosyaları hızlıca HTML'e çevrilip MuPDF'in HTML motoruyla sayfalara
dökülür. Bunlar yalnızca görüntülenir, düzenlenmez.
"""

import base64
import html
import mimetypes
import os
import re

import pymupdf

MARKDOWN_EXT = (".md", ".markdown", ".mdown", ".mkd", ".mkdn")
DOCX_EXT = (".docx",)

# Yeniden akışlı belgelerin (EPUB, MD, DOCX) sayfa boyutu: pt
EPUB_LAYOUT = {"width": 480, "height": 680, "fontsize": 12}
DOC_LAYOUT = {"width": 595, "height": 842, "fontsize": 11}  # A4

DOC_CSS = """
@page { margin: 56pt 60pt 56pt 60pt; }
body { font-family: sans-serif; font-size: 11pt; line-height: 1.5; color: #1d1d1f; }
h1, h2, h3, h4, h5, h6 { font-family: sans-serif; line-height: 1.25; color: #111; }
h1 { font-size: 1.9em; margin: 0 0 0.6em 0; }
h2 { font-size: 1.45em; margin: 1.3em 0 0.5em 0; }
h3 { font-size: 1.2em; margin: 1.2em 0 0.4em 0; }
h4, h5, h6 { font-size: 1.05em; margin: 1em 0 0.3em 0; }
p { margin: 0 0 0.75em 0; }
ul, ol { margin: 0 0 0.75em 0; padding-left: 1.6em; }
li { margin: 0 0 0.25em 0; }
a { color: #1a5fb4; text-decoration: none; }
code { font-family: monospace; font-size: 0.9em; background-color: #eeeeee; }
pre { font-family: monospace; font-size: 0.86em; line-height: 1.4; background-color: #f2f2f2;
      padding: 8pt 10pt; margin: 0 0 0.9em 0; white-space: pre-wrap; }
pre code { background-color: transparent; }
blockquote { margin: 0 0 0.9em 0; padding: 2pt 0 2pt 12pt; border-left: 3pt solid #c8c8c8;
             color: #555; }
table { border-collapse: collapse; margin: 0 0 1em 0; }
th, td { border: 0.75pt solid #b8b8b8; padding: 3pt 7pt; vertical-align: top; }
th { background-color: #efefef; font-weight: bold; }
hr { border: none; border-top: 0.75pt solid #c8c8c8; margin: 1.2em 0; }
img { max-width: 100%; }
"""

_IMG_SRC = re.compile(r'(<img\b[^>]*?\bsrc=")([^"]+)(")', re.IGNORECASE)


def _inline_local_images(markup, base_dir):
    """Göreli resim yollarını data: URI'ye çevirir (MuPDF bellekten açtığı için)."""
    def repl(m):
        src = html.unescape(m.group(2))
        if re.match(r"^[a-z][a-z0-9+.-]*:", src, re.IGNORECASE):
            return m.group(0)
        path = os.path.normpath(os.path.join(base_dir, src.split("#")[0].split("?")[0]))
        try:
            with open(path, "rb") as f:
                data = base64.b64encode(f.read()).decode("ascii")
        except OSError:
            return m.group(0)
        mime = mimetypes.guess_type(path)[0] or "image/png"
        return f"{m.group(1)}data:{mime};base64,{data}{m.group(3)}"
    return _IMG_SRC.sub(repl, markup)


def _wrap(body, title):
    return (f"<!DOCTYPE html><html><head><meta charset='utf-8'><title>{html.escape(title)}"
            f"</title><style>{DOC_CSS}</style></head><body>{body}</body></html>")


def markdown_to_html(path):
    import markdown

    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read()
    body = markdown.markdown(text, extensions=["extra", "sane_lists", "nl2br"],
                             output_format="html")
    body = _inline_local_images(body, os.path.dirname(path))
    return _wrap(body, os.path.basename(path))


def docx_to_html(path):
    import mammoth

    with open(path, "rb") as f:
        result = mammoth.convert_to_html(f)
    return _wrap(result.value, os.path.basename(path))


def open_document(path):
    ext = os.path.splitext(path)[1].lower()
    if ext in MARKDOWN_EXT:
        doc = pymupdf.open(stream=markdown_to_html(path).encode("utf-8"), filetype="html")
        doc.layout(**DOC_LAYOUT)
    elif ext in DOCX_EXT:
        doc = pymupdf.open(stream=docx_to_html(path).encode("utf-8"), filetype="html")
        doc.layout(**DOC_LAYOUT)
    else:
        doc = pymupdf.open(path)
        if doc.is_reflowable:
            doc.layout(**EPUB_LAYOUT)
    return doc
