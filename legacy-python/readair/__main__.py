import sys


def main():
    from gi.repository import GLib

    from . import APP_ID

    # Pencere sınıfı (WM_CLASS) .desktop dosyasıyla eşleşsin: dock ikonu doğru görünür.
    GLib.set_prgname(APP_ID)
    # GTK yalnızca ana süreçte yüklenir; render süreci bu modülü içe aktarmaz.
    from .app import Application

    return Application().run(sys.argv)


if __name__ == "__main__":
    sys.exit(main())
