"""Kalıcı ayarlar: ~/.config/readair/settings.json"""

import json
import os

from gi.repository import GLib, GObject

from . import themes

CONFIG_DIR = os.path.join(GLib.get_user_config_dir(), "readair")
CONFIG_FILE = os.path.join(CONFIG_DIR, "settings.json")

MAX_RECENT = 12
MAX_FILES = 300

DEFAULTS = {
    "page_theme": themes.DEFAULT_THEME,
    "custom_bg": themes.DEFAULT_CUSTOM_BG,
    "custom_fg": themes.DEFAULT_CUSTOM_FG,
    "vibrance": themes.DEFAULT_VIBRANCE,
    "preserve_images": True,
    "ui_style": "system",  # system | light | dark
    "sidebar": True,
    "library_sort": "recent",  # recent | name | added
    "library_sidebar": True,
    "window": [1100, 820, False],
    "recent": [],
    "files": {},
}


class Settings(GObject.Object):
    __gsignals__ = {
        "changed": (GObject.SignalFlags.RUN_FIRST, None, (str,)),
    }

    def __init__(self):
        super().__init__()
        self._data = dict(DEFAULTS)
        self._save_id = 0
        try:
            with open(CONFIG_FILE, encoding="utf-8") as f:
                loaded = json.load(f)
            if isinstance(loaded, dict):
                self._data.update({k: v for k, v in loaded.items() if k in DEFAULTS})
        except (OSError, ValueError):
            pass

    def get(self, key):
        return self._data.get(key, DEFAULTS.get(key))

    def set(self, key, value):
        if self._data.get(key) == value:
            return
        self._data[key] = value
        self.save_later()
        self.emit("changed", key)

    # --- son dosyalar ve dosya başına konum ---

    def add_recent(self, path):
        recent = [p for p in self.get("recent") if p != path]
        recent.insert(0, path)
        self._data["recent"] = recent[:MAX_RECENT]
        self.save_later()
        self.emit("changed", "recent")

    def remove_recent(self, path):
        self._data["recent"] = [p for p in self.get("recent") if p != path]
        self.save_later()
        self.emit("changed", "recent")

    def get_file_state(self, path):
        return self._data["files"].get(path)

    def set_file_state(self, path, state):
        files = self._data["files"]
        files.pop(path, None)
        files[path] = state  # sona ekle: en yenisi en sonda
        while len(files) > MAX_FILES:
            files.pop(next(iter(files)))
        self.save_later()

    # --- kaydetme ---

    def save_later(self):
        if not self._save_id:
            self._save_id = GLib.timeout_add(800, self._save_cb)

    def _save_cb(self):
        self._save_id = 0
        self.save_now()
        return GLib.SOURCE_REMOVE

    def save_now(self):
        if self._save_id:
            GLib.source_remove(self._save_id)
            self._save_id = 0
        try:
            os.makedirs(CONFIG_DIR, exist_ok=True)
            tmp = CONFIG_FILE + ".tmp"
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump(self._data, f, ensure_ascii=False, indent=1)
            os.replace(tmp, CONFIG_FILE)
        except OSError:
            pass
