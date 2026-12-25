#!/bin/sh
# SVG kaynaklarını yalnız simge değiştiğinde yeniden üret. Normal derleme için gerekmez.
set -eu
cd "$(dirname "$0")"
gdk-pixbuf-thumbnailer -s 16 com.yanki.ReadAir-16.svg hicolor/16x16/apps/com.yanki.ReadAir.png
gdk-pixbuf-thumbnailer -s 24 com.yanki.ReadAir-24.svg hicolor/24x24/apps/com.yanki.ReadAir.png
gdk-pixbuf-thumbnailer -s 32 com.yanki.ReadAir-32.svg hicolor/32x32/apps/com.yanki.ReadAir.png
gdk-pixbuf-thumbnailer -s 128 hicolor/scalable/apps/com.yanki.ReadAir.svg ../../crates/hafif/src/app-icon.png
