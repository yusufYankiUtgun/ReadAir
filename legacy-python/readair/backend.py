"""Ana süreç tarafı: render sürecini başlatır, mesajları GTK sinyallerine çevirir."""

import os
import socket
import subprocess
import sys
import time
from multiprocessing.connection import Connection

from gi.repository import Gdk, GLib, GObject

from . import ROOT_DIR

PY = GObject.TYPE_PYOBJECT


class Backend(GObject.Object):
    __gsignals__ = {
        "opened": (GObject.SignalFlags.RUN_FIRST, None, (PY,)),
        "needs-password": (GObject.SignalFlags.RUN_FIRST, None, (bool,)),
        "error": (GObject.SignalFlags.RUN_FIRST, None, (str,)),
        "rendered": (GObject.SignalFlags.RUN_FIRST, None, (PY, Gdk.Texture)),
        "pageinfo": (GObject.SignalFlags.RUN_FIRST, None, (int, PY)),
        "search-hits": (GObject.SignalFlags.RUN_FIRST, None, (int, int, PY)),
        "search-done": (GObject.SignalFlags.RUN_FIRST, None, (int,)),
        "exported": (GObject.SignalFlags.RUN_FIRST, None, (str, bool, str)),
        "cover": (GObject.SignalFlags.RUN_FIRST, None, (str, str, bool, int, str)),
        "crashed": (GObject.SignalFlags.RUN_FIRST, None, ()),
    }

    def __init__(self):
        super().__init__()
        self.proc = None
        self.conn = None
        self.watch = 0
        self.path = None
        self.password = None

    # --- süreç yönetimi ---

    def _spawn(self):
        parent, child = socket.socketpair()
        env = dict(os.environ)
        env["PYTHONPATH"] = ROOT_DIR + os.pathsep + env.get("PYTHONPATH", "")
        self.proc = subprocess.Popen(
            [sys.executable, "-m", "readair.worker", str(child.fileno())],
            pass_fds=(child.fileno(),), env=env, close_fds=True)
        child.close()
        self.conn = Connection(parent.detach())
        self.watch = GLib.unix_fd_add_full(
            GLib.PRIORITY_DEFAULT, self.conn.fileno(),
            GLib.IOCondition.IN | GLib.IOCondition.HUP | GLib.IOCondition.ERR,
            self._on_readable)

    def _teardown(self):
        if self.watch:
            GLib.source_remove(self.watch)
            self.watch = 0
        if self.conn is not None:
            try:
                self.conn.send(("quit",))
            except OSError:
                pass
            self.conn.close()
            self.conn = None
        if self.proc is not None:
            proc = self.proc
            self.proc = None
            # Zombi bırakmamak için arka planda topla.
            GLib.child_watch_add(GLib.PRIORITY_DEFAULT, proc.pid, lambda *a: proc.poll())

    def shutdown(self):
        self._teardown()

    def send(self, *msg):
        if self.conn is None:
            self._spawn()
        try:
            self.conn.send(msg)
        except OSError:
            self._crashed()

    # --- API ---

    def open(self, path, password=None):
        self.path, self.password = path, password
        self.send("open", path, password)

    def want(self, reqs):
        self.send("want", reqs)

    def want_thumbs(self, reqs):
        self.send("thumbs", reqs)

    def search(self, sid, text, start):
        self.send("search", sid, text, start)

    def search_cancel(self):
        if self.conn is not None:
            self.send("search_cancel")

    def export(self, out_path, pages):
        self.send("export", out_path, pages)

    def covers(self, jobs):
        self.send("covers", jobs)

    # --- gelen mesajlar ---

    def _on_readable(self, fd, cond):
        if self.conn is None:
            return GLib.SOURCE_REMOVE
        deadline = time.monotonic() + 0.012
        try:
            while self.conn.poll(0):
                self._dispatch(self.conn.recv())
                if time.monotonic() > deadline:
                    break  # arayüze nefes aldır, kalanlar bir sonraki turda
        except (EOFError, OSError):
            self._crashed()
            return GLib.SOURCE_REMOVE
        if cond & (GLib.IOCondition.HUP | GLib.IOCondition.ERR) and self.conn is not None \
                and not self.conn.poll(0):
            self._crashed()
            return GLib.SOURCE_REMOVE
        return GLib.SOURCE_CONTINUE

    def _crashed(self):
        if self.watch:
            GLib.source_remove(self.watch)
            self.watch = 0
        if self.conn is not None:
            self.conn.close()
            self.conn = None
        if self.proc is not None:
            proc = self.proc
            self.proc = None
            GLib.child_watch_add(GLib.PRIORITY_DEFAULT, proc.pid, lambda *a: proc.poll())
        self.emit("crashed")

    def _dispatch(self, msg):
        kind = msg[0]
        if kind == "rendered":
            _, key, w, h, stride, samples = msg
            tex = Gdk.MemoryTexture.new(w, h, Gdk.MemoryFormat.R8G8B8,
                                        GLib.Bytes.new(samples), stride)
            self.emit("rendered", key, tex)
        elif kind == "pageinfo":
            self.emit("pageinfo", msg[1], msg[2])
        elif kind == "opened":
            self.emit("opened", msg[1])
        elif kind == "needs_password":
            self.emit("needs-password", msg[1])
        elif kind == "error":
            self.emit("error", msg[1])
        elif kind == "search_hits":
            self.emit("search-hits", msg[1], msg[2], msg[3])
        elif kind == "search_done":
            self.emit("search-done", msg[1])
        elif kind == "exported":
            self.emit("exported", msg[1], msg[2], msg[3])
        elif kind == "cover":
            self.emit("cover", *msg[1:])
