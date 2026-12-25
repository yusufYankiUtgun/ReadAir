#!/bin/sh
# ReadAir menü girdisini, ikonlarını ve ikilisini kaldırır (ayarlar ve kitaplık kaydı kalır).
SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$SHARE/applications/com.yanki.ReadAir.desktop" \
      "$SHARE/icons/hicolor/16x16/apps/com.yanki.ReadAir.png" \
      "$SHARE/icons/hicolor/24x24/apps/com.yanki.ReadAir.png" \
      "$SHARE/icons/hicolor/32x32/apps/com.yanki.ReadAir.png" \
      "$SHARE/icons/hicolor/scalable/apps/com.yanki.ReadAir.svg" \
      "$SHARE/icons/hicolor/symbolic/apps/readair-page-theme-symbolic.svg" \
      "$HOME/.local/bin/readair" \
      "$HOME/.local/lib/readair/readair-convert" \
      "$HOME/.local/lib/readair/readair-dialog"
rmdir "$HOME/.local/lib/readair" 2>/dev/null || true
update-desktop-database "$SHARE/applications" 2>/dev/null || true
echo "ReadAir kaldırıldı. Ayarlar: ~/.config/readair, kitaplık: ~/.local/share/readair"
