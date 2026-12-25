"""Yazdırma: orijinal belge (temasız, vektör kalitesinde) doğrudan yazıcıya gönderilir."""

import os
import tempfile

from gi.repository import GLib, Gtk


class PrintJob:
    def __init__(self, window):
        self.window = window
        self.printer = None
        self.settings = None
        self.page_setup = None
        self.tmp = None
        self._export_handler = 0

    def run(self):
        win = self.window
        dialog = Gtk.PrintUnixDialog(title="Yazdır", transient_for=win, modal=True)
        dialog.set_current_page(win.view.current_page)
        if win.print_settings is not None:
            dialog.set_settings(win.print_settings)
        dialog.connect("response", self._on_response)
        dialog.present()

    def _on_response(self, dialog, response):
        if response != Gtk.ResponseType.OK:
            dialog.destroy()
            return
        self.printer = dialog.get_selected_printer()
        self.settings = dialog.get_settings()
        self.page_setup = dialog.get_page_setup()
        self.window.print_settings = self.settings.copy()
        dialog.destroy()

        info = self.window.info
        n = info["page_count"]
        mode = self.settings.get_print_pages()
        pages = None
        if mode == Gtk.PrintPages.CURRENT:
            pages = [self.window.view.current_page]
        elif mode == Gtk.PrintPages.RANGES:
            pages = []
            for r in self.settings.get_page_ranges():
                pages.extend(p for p in range(r.start, r.end + 1) if 0 <= p < n)
            pages = pages or None

        if pages is None and info.get("is_pdf") and not info.get("encrypted"):
            self._send(info["path"])
            return
        # Sayfa aralığı, şifreli PDF ya da PDF olmayan belge: geçici PDF üret.
        fd, self.tmp = tempfile.mkstemp(prefix="readair-", suffix=".pdf")
        os.close(fd)
        self.settings.set_print_pages(Gtk.PrintPages.ALL)
        backend = self.window.backend
        self._export_handler = backend.connect("exported", self._on_exported)
        backend.export(self.tmp, pages)
        self.window.toast("Yazdırma hazırlanıyor…")

    def _on_exported(self, backend, path, ok, error):
        if path != self.tmp:
            return
        backend.disconnect(self._export_handler)
        if ok:
            self._send(path)
        else:
            self.window.toast(f"Yazdırma hazırlanamadı: {error}")
            self._cleanup()

    def _send(self, path):
        if not self.printer.accepts_pdf():
            self.window.toast("Seçilen yazıcı PDF kabul etmiyor.")
            self._cleanup()
            return
        title = os.path.basename(self.window.info["path"])
        job = Gtk.PrintJob.new(title, self.printer, self.settings, self.page_setup)
        try:
            job.set_source_file(path)
        except GLib.Error as e:
            self.window.toast(f"Yazdırılamadı: {e.message}")
            self._cleanup()
            return
        job.send(self._on_sent)
        self.window.toast("Yazıcıya gönderildi")

    def _on_sent(self, job, *args):
        error = args[-1] if args else None
        if isinstance(error, GLib.Error):
            self.window.toast(f"Yazdırma hatası: {error.message}")
        GLib.timeout_add_seconds(30, self._cleanup)

    def _cleanup(self):
        if self.tmp:
            try:
                os.remove(self.tmp)
            except OSError:
                pass
            self.tmp = None
        return GLib.SOURCE_REMOVE


def print_document(window):
    PrintJob(window).run()
