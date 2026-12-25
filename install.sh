#!/bin/sh
# ReadAir kurulumu: programı derleyip ~/.local/bin altına, yardımcılarını (belge dönüştürücü,
# dosya seçici/yazdırma pencereleri) ~/.local/lib/readair altına kurar, menü girdisi ekler.
# Varsayılan uygulamaları DEĞİŞTİRMEZ: kurulumdan önceki varsayılanlar kaydedilip
# geri sabitlenir; ReadAir yalnızca "Birlikte Aç" listesine eklenir.
#
# Gerekenler: Rust (cargo) ve sudo apt install libgtk-4-dev libclang-dev
set -e
ROOT="$(cd "$(dirname "$0")" && pwd)"
SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS="$SHARE/applications"
ICONS="$SHARE/icons/hicolor"
BIN="$HOME/.local/bin"
LIB="$HOME/.local/lib/readair"
DESKTOP_IN="$ROOT/data/com.yanki.ReadAir.desktop.in"

cargo build --release --manifest-path "$ROOT/Cargo.toml"
mkdir -p "$BIN" "$LIB"
# Önce yardımcılar: ana program onlarla aynı sürümde olmalı.
install -m 755 "$ROOT/target/release/readair-convert" "$ROOT/target/release/readair-dialog" "$LIB/"
install -m 755 "$ROOT/target/release/readair" "$BIN/readair"

# Mevcut varsayılanları kaydet.
TYPES=$(grep '^MimeType=' "$DESKTOP_IN" | cut -d= -f2 | tr ';' ' ')
PREV=""
for m in $TYPES; do
    d=$(xdg-mime query default "$m" 2>/dev/null || true)
    case "$d" in
        "" | com.yanki.ReadAir.desktop) ;;
        *) PREV="$PREV $m=$d" ;;
    esac
done

mkdir -p "$APPS" "$ICONS/scalable/apps" "$ICONS/symbolic/apps"
sed "s#@EXEC@#$BIN/readair#" "$DESKTOP_IN" > "$APPS/com.yanki.ReadAir.desktop"
for size in 16x16 24x24 32x32; do
    install -Dm644 "$ROOT/data/icons/hicolor/$size/apps/com.yanki.ReadAir.png" "$ICONS/$size/apps/com.yanki.ReadAir.png"
done
cp "$ROOT/data/icons/hicolor/scalable/apps/com.yanki.ReadAir.svg" "$ICONS/scalable/apps/"
cp "$ROOT/data/icons/hicolor/symbolic/apps/readair-page-theme-symbolic.svg" "$ICONS/symbolic/apps/"
update-desktop-database "$APPS" 2>/dev/null || true
gtk-update-icon-cache -q -t "$ICONS" 2>/dev/null || true

# Önceki varsayılanları geri sabitle.
for pair in $PREV; do
    xdg-mime default "${pair#*=}" "${pair%%=*}"
done

echo "ReadAir kuruldu: $BIN/readair (uygulama menüsünden de açılabilir)"
