"""Render süreci.

PyMuPDF render sırasında GIL'i bıraktığı için çizim ayrı bir süreçte yapılır;
böylece arayüz hiç takılmaz. Ana süreçle bir soket üzerinden
multiprocessing.connection mesajlarıyla konuşur. Bu modül GTK yüklemez.

Gelen mesajlar:
  ("open", path, password)
  ("want", [req, ...])      görüntüleyici kuyruğunu değiştirir
  ("thumbs", [req, ...])    küçük resim kuyruğunu değiştirir
      req = (key, page, scale, rot, clip|None)
  ("search", sid, text, start_page)
  ("search_cancel",)
  ("export", out_path, pages|None)
  ("covers", [(path, out_png, width), ...])  kütüphane kapakları (en düşük öncelik)
  ("quit",)

Giden mesajlar:
  ("opened", info) / ("needs_password", retry) / ("error", msg)
  ("rendered", key, width, height, stride, samples)
  ("pageinfo", page, {"links": [...], "images": [...], "words": [...]})
  ("search_hits", sid, page, [rect, ...]) / ("search_done", sid)
  ("exported", out_path, ok, error)
  ("cover", path, out_png, ok, page_count, title)
"""

import os
import sys
import time
from multiprocessing.connection import Connection

import pymupdf

from readair.formats import open_document

RECENT_SECONDS = 3.0


def _rect(r):
    return (round(r.x0, 2), round(r.y0, 2), round(r.x1, 2), round(r.y1, 2))


class Worker:
    def __init__(self, conn):
        self.conn = conn
        self.doc = None
        self.view_q = []
        self.thumb_q = []
        self.recent = {}
        self.info_sent = set()
        self.search = None
        self.cover_q = []

    # --- ana döngü ---

    def run(self):
        while True:
            timeout = 0 if self.has_work() else None
            while self.conn.poll(timeout):
                if not self.handle(self.conn.recv()):
                    return
                timeout = 0
            self.step()

    def has_work(self):
        return bool(self.view_q or self.thumb_q or self.search or self.cover_q)

    def step(self):
        if self.view_q:
            self.render(self.view_q.pop(0), with_info=True)
        elif self.thumb_q:
            self.render(self.thumb_q.pop(0), with_info=False)
        elif self.search:
            self.search_step()
        elif self.cover_q:
            self.make_cover(*self.cover_q.pop(0))

    def send(self, *msg):
        self.conn.send(msg)

    # --- mesajlar ---

    def handle(self, msg):
        kind = msg[0]
        if kind == "quit":
            return False
        if kind == "open":
            self.open(msg[1], msg[2])
        elif kind == "want":
            self.view_q = self.filter_recent(msg[1])
        elif kind == "thumbs":
            self.thumb_q = self.filter_recent(msg[1])
        elif kind == "search":
            _, sid, text, start = msg
            n = len(self.doc) if self.doc else 0
            order = [(start + i) % n for i in range(n)] if n else []
            self.search = {"sid": sid, "text": text, "order": order, "pos": 0}
        elif kind == "search_cancel":
            self.search = None
        elif kind == "export":
            self.export(msg[1], msg[2])
        elif kind == "covers":
            self.cover_q = list(msg[1])
        return True

    def filter_recent(self, reqs):
        now = time.monotonic()
        self.recent = {k: t for k, t in self.recent.items() if now - t < RECENT_SECONDS}
        return [r for r in reqs if r[0] not in self.recent]

    # --- belge ---

    def open(self, path, password):
        self.view_q, self.thumb_q, self.search = [], [], None
        self.recent.clear()
        self.info_sent.clear()
        if self.doc is not None:
            self.doc.close()
            self.doc = None
        try:
            doc = open_document(path)
        except Exception as e:  # noqa: BLE001 - hata mesajı kullanıcıya gösterilir
            self.send("error", str(e))
            return
        if doc.needs_pass:
            if not password or not doc.authenticate(password):
                doc.close()
                self.send("needs_password", bool(password))
                return
        self.doc = doc
        try:
            sizes = []
            for i in range(len(doc)):
                r = doc[i].rect
                sizes.append((r.width, r.height))
            toc = []
            for entry in doc.get_toc(simple=False):
                lvl, title, page = entry[0], entry[1], entry[2]
                dest = entry[3] if len(entry) > 3 and isinstance(entry[3], dict) else {}
                to = dest.get("to")
                y = float(to.y) if to is not None else None
                toc.append((lvl, title, page - 1, y))
            meta = {k: v for k, v in (doc.metadata or {}).items() if v}
            info = {
                "path": path,
                "page_count": len(doc),
                "sizes": sizes,
                "toc": toc,
                "metadata": meta,
                "is_pdf": doc.is_pdf,
                "encrypted": bool(doc.is_encrypted or password),
                "file_size": os.path.getsize(path),
            }
        except Exception as e:  # noqa: BLE001
            self.send("error", str(e))
            return
        self.send("opened", info)

    # --- render ---

    def render(self, req, with_info):
        key, page, scale, rot, clip = req
        if self.doc is None or not 0 <= page < len(self.doc):
            return
        try:
            p = self.doc[page]
            mat = pymupdf.Matrix(scale, scale).prerotate(rot)
            pix = p.get_pixmap(matrix=mat, clip=pymupdf.Rect(clip) if clip else None,
                               alpha=False)
            self.recent[key] = time.monotonic()
            self.send("rendered", key, pix.width, pix.height, pix.stride, pix.samples)
            if with_info and page not in self.info_sent:
                self.info_sent.add(page)
                self.send("pageinfo", page, self.page_info(p))
        except Exception as e:  # noqa: BLE001 - bozuk sayfa: diğerlerine devam
            print(f"readair: sayfa {page + 1} render edilemedi: {e}", file=sys.stderr)

    def page_info(self, p):
        rot_m = p.rotation_matrix if p.rotation else None
        area = p.rect.width * p.rect.height

        def fix(r):
            r = pymupdf.Rect(r)
            return r * rot_m if rot_m is not None else r

        links = []
        for ln in p.get_links():
            kind = ln.get("kind")
            item = {"rect": _rect(ln["from"])}
            if kind == pymupdf.LINK_URI and ln.get("uri"):
                item["uri"] = ln["uri"]
            elif kind == pymupdf.LINK_LAUNCH and ln.get("file"):
                item["uri"] = ln["file"]
            elif ln.get("page", -1) is not None and ln.get("page", -1) >= 0:
                item["page"] = ln["page"]
                to = ln.get("to")
                item["y"] = float(to.y) if to is not None else None
            else:
                continue
            links.append(item)

        images = []
        for img in p.get_image_info():
            r = fix(img["bbox"]) & p.rect
            if r.is_empty or r.width < 8 or r.height < 8:
                continue
            # Sayfayı kaplayan resim (taranmış belge) temalansın, korunmasın.
            if r.width * r.height > 0.8 * area:
                continue
            images.append(_rect(r))

        words = []
        for w in p.get_text("words", sort=False):
            words.append((*_rect(fix(w[:4])), w[4], w[5], w[6]))
        return {"links": links, "images": images, "words": words}

    # --- arama ---

    def search_step(self):
        s = self.search
        if self.doc is None or s["pos"] >= len(s["order"]):
            self.send("search_done", s["sid"])
            self.search = None
            return
        page = s["order"][s["pos"]]
        s["pos"] += 1
        try:
            p = self.doc[page]
            rot_m = p.rotation_matrix if p.rotation else None
            hits = []
            for r in p.search_for(s["text"]):
                hits.append(_rect(r * rot_m if rot_m is not None else r))
            if hits:
                self.send("search_hits", s["sid"], page, hits)
        except Exception:  # noqa: BLE001
            pass

    # --- dışa aktarma (yazdırma için) ---

    def export(self, out_path, pages):
        try:
            if self.doc.is_pdf:
                src = self.doc
            else:
                src = pymupdf.open("pdf", self.doc.convert_to_pdf())
            out = pymupdf.open()
            if pages is None:
                out.insert_pdf(src)
            else:
                for p in pages:
                    out.insert_pdf(src, from_page=p, to_page=p)
            out.save(out_path, garbage=1, deflate=True)
            out.close()
            self.send("exported", out_path, True, "")
        except Exception as e:  # noqa: BLE001
            self.send("exported", out_path, False, str(e))


    # --- kütüphane kapakları ---

    def make_cover(self, path, out_png, width):
        try:
            with open_document(path) as doc:
                if doc.needs_pass:
                    self.send("cover", path, out_png, False, 0, "")
                    return
                page = doc[0]
                scale = width / max(1.0, page.rect.width)
                pix = page.get_pixmap(matrix=pymupdf.Matrix(scale, scale), alpha=False)
                tmp = out_png + ".tmp.png"
                pix.save(tmp)
                os.replace(tmp, out_png)
                title = (doc.metadata or {}).get("title") or ""
                self.send("cover", path, out_png, True, len(doc), title.strip())
        except Exception:  # noqa: BLE001 - açılamayan dosya: kapaksız kart
            self.send("cover", path, out_png, False, 0, "")


def main():
    fd = int(sys.argv[1])
    conn = Connection(fd)
    try:
        Worker(conn).run()
    except (EOFError, BrokenPipeError, ConnectionResetError, KeyboardInterrupt):
        pass


if __name__ == "__main__":
    main()
