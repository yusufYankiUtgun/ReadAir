"""Sayfa teması seçici (başlık çubuğundaki palet düğmesi)."""

from gi.repository import Adw, Gdk, Gtk

from . import themes

COLUMNS = 5


def _rgba(hex_color):
    c = Gdk.RGBA()
    c.parse(hex_color)
    return c


def _hex(rgba):
    return themes.rgb_to_hex((rgba.red, rgba.green, rgba.blue))


class ThemeCard(Gtk.Button):
    __gtype_name__ = "RaThemeCard"

    def __init__(self, theme_id, name):
        super().__init__(css_classes=["flat", "theme-card"], tooltip_text=name)
        self.theme_id = theme_id

        swatch = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4,
                         css_classes=["swatch", f"swatch-{theme_id}"])
        swatch.append(Gtk.Label(label="Aa", xalign=0, css_classes=["swatch-text"]))
        for width in (34, 26):
            swatch.append(Gtk.Box(css_classes=["swatch-line"], width_request=width,
                                  halign=Gtk.Align.START))

        self.check = Gtk.Image(icon_name="object-select-symbolic", css_classes=["swatch-check"],
                               halign=Gtk.Align.END, valign=Gtk.Align.START, visible=False)
        overlay = Gtk.Overlay(child=swatch)
        overlay.add_overlay(self.check)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        box.append(overlay)
        box.append(Gtk.Label(label=name, css_classes=["caption", "theme-name"],
                             ellipsize=3, max_width_chars=9))
        self.set_child(box)

    def set_selected(self, selected):
        self.check.set_visible(selected)
        if selected:
            self.add_css_class("selected")
        else:
            self.remove_css_class("selected")


class ThemePopover(Gtk.Popover):
    __gtype_name__ = "RaThemePopover"

    def __init__(self, settings):
        super().__init__(css_classes=["theme-popover"])
        self.settings = settings
        self._updating = False
        self.css = Gtk.CssProvider()
        display = Gdk.Display.get_default()
        if display is not None:
            Gtk.StyleContext.add_provider_for_display(
                display, self.css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14,
                      margin_top=8, margin_bottom=8, margin_start=8, margin_end=8)

        box.append(Gtk.Label(label="Sayfa Teması", xalign=0, css_classes=["heading"]))

        grid = Gtk.Grid(column_spacing=4, row_spacing=6, column_homogeneous=True)
        self.cards = []
        entries = [(t.id, t.name) for t in themes.PRESETS] + [(themes.CUSTOM, "Özel")]
        for idx, (tid, name) in enumerate(entries):
            card = ThemeCard(tid, name)
            card.connect("clicked", self._on_card_clicked)
            grid.attach(card, idx % COLUMNS, idx // COLUMNS, 1, 1)
            self.cards.append(card)
        box.append(grid)

        # Özel renkler
        dialog = Gtk.ColorDialog(with_alpha=False)
        self.bg_button = Gtk.ColorDialogButton(dialog=dialog, valign=Gtk.Align.CENTER)
        self.fg_button = Gtk.ColorDialogButton(dialog=dialog, valign=Gtk.Align.CENTER)
        self.bg_button.connect("notify::rgba", self._on_custom_color)
        self.fg_button.connect("notify::rgba", self._on_custom_color)

        group = Gtk.ListBox(css_classes=["boxed-list"], selection_mode=Gtk.SelectionMode.NONE)

        custom_row = Adw.ActionRow(title="Özel renkler",
                                   subtitle="Arka plan ve yazı rengi")
        custom_row.add_suffix(self.bg_button)
        custom_row.add_suffix(self.fg_button)
        group.append(custom_row)

        self.preserve_row = Adw.SwitchRow(title="Resimleri koru",
                                          subtitle="Fotoğraflar orijinal renginde kalır")
        self.preserve_row.connect("notify::active", self._on_preserve)
        group.append(self.preserve_row)

        self.vibrance = Gtk.Scale(orientation=Gtk.Orientation.HORIZONTAL, hexpand=True,
                                  draw_value=False, valign=Gtk.Align.CENTER,
                                  width_request=150)
        self.vibrance.set_range(0.0, 1.0)
        self.vibrance.set_increments(0.05, 0.1)
        self.vibrance.connect("value-changed", self._on_vibrance)
        vib_row = Adw.ActionRow(title="Renk canlılığı",
                                subtitle="Renkli yazı ve vurguların tonu")
        vib_row.add_suffix(self.vibrance)
        group.append(vib_row)
        box.append(group)

        self.set_child(box)
        settings.connect("changed", self._on_setting_changed)
        self._sync()

    # --- ayarlarla eşitleme ---

    def _sync(self):
        self._updating = True
        s = self.settings
        current = s.get("page_theme")
        for card in self.cards:
            card.set_selected(card.theme_id == current)
        self.bg_button.set_rgba(_rgba(s.get("custom_bg")))
        self.fg_button.set_rgba(_rgba(s.get("custom_fg")))
        self.preserve_row.set_active(bool(s.get("preserve_images")))
        self.vibrance.set_value(float(s.get("vibrance")))
        original = current == themes.ORIGINAL
        self.preserve_row.set_sensitive(not original)
        self.vibrance.set_sensitive(not original)
        self._update_css()
        self._updating = False

    def _update_css(self):
        rules = []
        entries = list(themes.PRESETS) + [themes.find(themes.CUSTOM, self.settings.get("custom_bg"),
                                                      self.settings.get("custom_fg"))]
        for t in entries:
            rules.append(f".swatch-{t.id} {{ background-color: {t.bg}; color: {t.fg}; }}")
        css = "\n".join(rules)
        try:
            self.css.load_from_string(css)
        except AttributeError:  # GTK < 4.12
            self.css.load_from_data(css, -1)

    def _on_setting_changed(self, settings, key):
        if key in ("page_theme", "custom_bg", "custom_fg", "preserve_images", "vibrance"):
            if not self._updating:
                self._sync()

    # --- olaylar ---

    def _on_card_clicked(self, card):
        self.settings.set("page_theme", card.theme_id)

    def _on_custom_color(self, button, pspec):
        if self._updating:
            return
        self._updating = True
        self.settings.set("custom_bg", _hex(self.bg_button.get_rgba()))
        self.settings.set("custom_fg", _hex(self.fg_button.get_rgba()))
        self._updating = False
        self.settings.set("page_theme", themes.CUSTOM)

    def _on_preserve(self, row, pspec):
        if not self._updating:
            self.settings.set("preserve_images", row.get_active())

    def _on_vibrance(self, scale):
        if not self._updating:
            self.settings.set("vibrance", round(scale.get_value(), 2))
