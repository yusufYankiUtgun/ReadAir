"""Test belgeleri üretir: python tests/make_samples.py <çıktı-klasörü>"""

import os
import sys
import zipfile

import pymupdf

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

# --- büyük PDF: renkli yazı, resim, linkler, içindekiler ---
doc = pymupdf.open()
toc = []
for i in range(300):
    p = doc.new_page(width=595, height=842)
    p.insert_text((60, 80), f"Bölüm {i // 10 + 1} — Sayfa {i + 1}", fontsize=22, fontname="helv")
    y = 120
    for line in range(30):
        color = (0, 0, 0)
        if line == 3:
            color = (0.85, 0.1, 0.1)
        elif line == 5:
            color = (0.1, 0.3, 0.9)
        p.insert_text((60, y), f"Satır {line + 1}: Lorem ipsum dolor sit amet, şğüıöç İĞÜŞÖÇ arama-kelimesi{i}",
                      fontsize=11, color=color)
        y += 18
    p.draw_rect(pymupdf.Rect(60, 700, 300, 720), color=None, fill=(1, 0.95, 0.4))
    p.insert_text((64, 714), "Sarı vurgulu alan", fontsize=11)
    if i % 5 == 0:
        pm = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, 64, 48))
        for x in range(64):
            for yy in range(48):
                pm.set_pixel(x, yy, (x * 4, yy * 5, 200 - x * 2))
        p.insert_image(pymupdf.Rect(360, 640, 540, 775), pixmap=pm)
    if i == 0:
        p.insert_link({"kind": pymupdf.LINK_URI, "from": pymupdf.Rect(60, 740, 300, 760),
                       "uri": "https://pymupdf.readthedocs.io"})
        p.insert_text((60, 755), "Harici link: pymupdf.readthedocs.io", fontsize=11, color=(0, 0, 0.8))
        p.insert_text((60, 785), "İç link: sayfa 150'ye git", fontsize=11, color=(0, 0, 0.8))
    if i % 10 == 0:
        toc.append([1, f"Bölüm {i // 10 + 1}", i + 1])
        toc.append([2, f"Alt başlık {i // 10 + 1}.1", i + 3])
doc[0].insert_link({"kind": pymupdf.LINK_GOTO, "from": pymupdf.Rect(60, 770, 300, 790),
                    "page": 149, "to": pymupdf.Point(0, 100)})
doc.set_toc(toc)
doc.set_metadata({"title": "Test Belgesi", "author": "ReadAir"})
doc.save(os.path.join(out, "buyuk.pdf"))

# --- şifreli PDF ---
d2 = pymupdf.open()
d2.new_page().insert_text((72, 72), "Gizli içerik", fontsize=20)
d2.save(os.path.join(out, "sifreli.pdf"), encryption=pymupdf.PDF_ENCRYPT_AES_256,
        user_pw="1234", owner_pw="owner")

# --- Markdown ---
with open(os.path.join(out, "notlar.md"), "w", encoding="utf-8") as f:
    f.write("""# Markdown Başlığı

Bu bir **Markdown** belgesi. Türkçe karakterler: ğüşıöç İĞÜŞÖÇ.

## Liste

- Birinci madde
- İkinci madde
  - İç içe madde

1. Numaralı
2. Liste

## Kod

```python
def merhaba():
    print("dünya")
```

> Bu bir alıntı bloğudur.

| Sütun A | Sütun B |
|---------|---------|
| 1       | iki     |
| 3       | dört    |

[Bağlantı](https://example.com) ve `satır içi kod`.
""" + "\n\nParagraf metni. " * 200)

# --- DOCX (elle üretilmiş en küçük belge) ---
body = "".join(
    f'<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Başlık {i}</w:t></w:r></w:p>'
    f'<w:p><w:r><w:t xml:space="preserve">Word belgesi paragrafı {i}. </w:t></w:r>'
    f'<w:r><w:rPr><w:b/></w:rPr><w:t>Kalın metin</w:t></w:r></w:p>'
    for i in range(1, 40))
document = ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
            f'<w:body>{body}</w:body></w:document>')
styles = ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
          '<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
          '<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>'
          '</w:styles>')
with zipfile.ZipFile(os.path.join(out, "rapor.docx"), "w") as z:
    z.writestr("[Content_Types].xml",
               '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
               '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
               '<Default Extension="xml" ContentType="application/xml"/>'
               '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
               '<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>'
               '</Types>')
    z.writestr("_rels/.rels",
               '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
               '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>'
               '</Relationships>')
    z.writestr("word/_rels/document.xml.rels",
               '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
               '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
               '</Relationships>')
    z.writestr("word/document.xml", document)
    z.writestr("word/styles.xml", styles)

# --- EPUB: PyMuPDF ile HTML -> PDF yerine küçük bir EPUB ---
with zipfile.ZipFile(os.path.join(out, "kitap.epub"), "w") as z:
    z.writestr("mimetype", "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    z.writestr("META-INF/container.xml",
               '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
               '<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
    z.writestr("OEBPS/content.opf",
               '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">'
               '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Örnek Kitap</dc:title><dc:identifier id="id">x</dc:identifier></metadata>'
               '<manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest>'
               '<spine><itemref idref="c1"/></spine></package>')
    z.writestr("OEBPS/c1.xhtml",
               '<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>'
               '<h1>Birinci Bölüm</h1>' + "<p>Kitap metni, ğüşıöç. Uzun bir paragraf.</p>" * 120 +
               '</body></html>')
print("tamam:", sorted(os.listdir(out)))
