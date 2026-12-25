# ReadAir

PDF, EPUB, Markdown, DOCX ve PPTX belgelerini göz yormayan temalarla okumak için hafif,
yerel (Rust) bir görüntüleyici. Arayüz kendi küçük arayüz katmanıyla (`crates/hafif`) doğrudan X11'e
çizilir (Wayland'de XWayland üzerinden).

## Kurulum

```sh
sudo apt install libgtk-4-dev libclang-dev   # bir kez (GTK yalnız dosya seçici ve yazdırma pencereleri için)
./install.sh      # derler; ~/.local/bin/readair ve yardımcıları ~/.local/lib/readair/ altına kurar,
                  # menüye ekler (varsayılanları değiştirmez)
./uninstall.sh    # menü girdisini, ikiliyi ve yardımcıları kaldırır
```

## Özellikler

- **Sayfa temaları:** Orijinal, Sepya, Kağıt, Koyu Sepya, Koyu Gri, Kömür, Gece Mavisi,
  Solarized, OLED Siyah ve Özel. Tema renk matrisiyle uygulanır: geçiş anında olur,
  renkli yazılar tonunu korur. "Resimleri koru" fotoğrafları orijinal renginde bırakır;
  sayfanın yarısından büyük resimler (taranmış sayfa, slayt arka planı) temalanır.
  "Sayfa parlaklığı" (%25–%100) ekran parlaklığından bağımsız olarak okuma alanını anında kısar
  (Orijinal tema dahil tüm temalarda çalışır).
- **Arayüz teması** sayfa temasından bağımsızdır: ana menüdeki Sistem / Açık / Koyu.
- **Kitaplık (Samsung Notes tarzı):** açılış ekranı **Ana Menü** (kökteki klasörler ve
  belgeler); kenar çubuğunda Tüm Belgeler, Son Kullanılanlar, Sabitlenenler ve açılıp kapanan
  "Klasörler" ağacı (son hâli hatırlanır). Klasör görünümünde renkli klasör kutucukları, yol
  çubuğu ve "Bu hafta / Bu ay / aylar" diye gruplanmış kapaklı kartlar. Kartları ve klasörleri
  sürükleyip klasörlere bırakabilir, yeniden adlandırabilir, renk değiştirebilirsin. Bir klasörü
  başka bir klasörün ortasına bırakınca içine girer; kenarına (kenar çubuğunda üst/alt, kutucukta
  sol/sağ) bırakınca önüne/arkasına yerleşir. Kenar çubuğunun genişliği, içeriğin sol kenarı
  sürüklenerek değişir ve hatırlanır. Dar pencerede F9 ile içeriğin üstüne açılır.
  Esc ile veya panelin dışına tıklayarak kapatabilirsin. **Belge Ekle** ve **Yeni Klasör**
  düğmeleri kitaplıkta ve sağ tık menüsünde yer alır. Kartı **Sabitlenenler** başlığına
  bırakabilir ya da sağ tık menüsünden **Sabitle** seçeneğini kullanabilirsin. Sabitlenen
  belgeler sürüklenerek sıralanır. Kenar çubuğunda klasöre basmak onu açar, seçiliyken yeniden
  basmak alt klasörlerini gizler ya da gösterir. Soldaki geri düğmesi önceki görünüme döner. Ctrl+F kitaplıkta arar. F10 ana menüyü açar.
  **Klasörler gerçek klasördür:** ana klasörün (varsayılan `~/Documents/readAir`, menüde
  "Ana Klasörü Değiştir…") alt klasörleri kitaplıkta görünür; uygulamada oluşturma, yeniden adlandırma ve
  taşıma diske de yansır, dosya yöneticisinde yapılan değişiklikler de kitaplığa gelir. Ana Menü ana
  klasörün köküdür. Dışarıdaki bir dosyayı Ana Menü'ye ya da bir klasöre eklemek onu oraya kopyalar;
  yalnızca açılan dosya kitaplığa (Son Kullanılanlar dahil) hiç girmez. Kitaplıktaki bir dosyanın
  aslı sonradan açılırsa kitaplıktaki kopyası açılır. Markdown eklenince göreli yolla bağladığı
  resimler de kopyalanır; yalnız resim içeren klasörler (ör. `img/`) kitaplıkta klasör olarak
  görünmez. Klasör silmek ya da klasördeki bir belgeyi kaldırmak çöpe taşır; bildirimdeki
  **Geri Al** onu eski yerine, rengi ve sabitlemesiyle döndürür.
- **E-imza:** PDF e-imzalıysa başlık çubuğunda "E-imzalı" rozeti çıkar; imzalayan, tarih,
  sertifikayı veren ve imzadan sonra değiştirilip değiştirilmediği görünür (sertifika
  güvenilirliği denetlenmez). Belge Özellikleri'nde imzasız PDF için "E-imza yok" yazar.
- **İçerik Kimliği (C2PA):** PDF'e gömülü "Content Credentials" kaydı varsa (ör. ChatGPT'den
  indirilen PDF) Belge Özellikleri'nde oluşturan uygulama, yapay zekâ ile üretilip üretilmediği,
  model, tarih ve imzalayan görünür (imza doğrulanmaz).
- **Markdown:** sayfa kesintisi olmayan tek uzun kağıt; `$…$` ve `$$…$$` LaTeX formülleri
  Typst ile metinle uyumlu boyutta dizilir (hatalı formül ham hâliyle gösterilir, belge yine açılır).
- **DOCX ve PPTX:** iki motor. **ReadAir** (varsayılan) yerel dizgi motoruyla anında PDF üretir:
  DOCX'te "print layout" (sayfa boyutu ve kenar boşlukları, stiller, tablolar, onay kutuları,
  numaralı listeler, üst/alt bilgi, sonnotlar, sayfa sonları ve metin kutuları); PPTX'te tam slayt
  yerleşimi (asıl slayt/düzen/tema renk mirası, şekiller ve oklar, tablolar, madde işaretleri ve
  numaralandırma, sekmeler, kırpılmış resimler, gruplar, SmartArt, OMML denklemleri, bağlantılar ve
  İçindekiler yer imleri). **OnlyOffice** kuruluysa onun dönüştürücüsü (`x2t`) isteğe bağlı yedek
  olarak kullanılabilir (~1–2 sn sürer). Varsayılan motor ana menüdeki "Varsayılan Office Motoru"ndan
  seçilir; DOCX veya PPTX açıkken başlık çubuğundaki **ReadAir | OnlyOffice** düğmesiyle anında
  geçilir. Diğer motor yalnızca geçiş yapılınca çalışır; önbellek tutulmaz.
- **Temalı PDF dışa aktarma:** ana menüdeki **PDF Olarak Dışa Aktar…** (`Ctrl+Shift+E`)
  PDF, DOCX (o sekmede aktif motorla), Markdown, EPUB ve diğer açık belgeleri seçtiğin sayfa
  temasıyla gerçek vektör PDF olarak kaydeder. Diyalog solda aktif sayfanın canlı önizlemesini
  gösterir; metin seçimi/arama, bağlantılar ve içindekiler korunur, okuma teman değişmez.
- **Okuma ilerlemesi:** başlık çubuğunun alt kenarında ince bir çizgi (tam ekranda ekranın
  tepesinde); kitaplık kartlarındaki yüzdeyle aynı değer.
- Her belge **%100** boyutta açılır (pencere dar kalırsa sayfa kesilmesin diye sığacak kadar
  küçülür); kaldığın sayfa hatırlanır.
- Karo tabanlı render (yüksek zoom ve çok uzun sayfalarda akıcı), küçük resimli kenar çubuğu,
  içindekiler, arama, metin seçip kopyalama, linkler ve geri dönme, zoom / döndürme, yazdırma,
  şifreli PDF, son konumu hatırlama, dosya değişince otomatik yenileme, tam ekran.

## Kısayollar

Ctrl+O aç · Ctrl+Shift+E PDF olarak dışa aktar · Ctrl+F ara · Ctrl+L sayfaya git · Ctrl +/− yakınlaştır · Ctrl+0 genişliğe sığdır ·
Shift+←/→ önceki/sonraki belge · Ctrl+←/→ döndür · Alt+← geri (kitaplıkta önceki klasör), Alt+→ ileri · F9 kenar çubuğu · F11 tam ekran · Alt+Home kitaplık ·
Ctrl+? tüm kısayollar

**Fare:** yazının üstünden sürüklemek metni seçer; yazı olmayan yerde tutup sürükleyince imleç
tutan el olur ve sayfa her yöne kayar (boştayken normal imleç). Sağ tık: Kopyala, Belgede Ara.

**Sekmeler:** açılan dosyalar en son kullanılan pencerede yeni sekmede açılır (seçili sekme boş
kitaplıksa onda). Başlık çubuğunun solundaki `+` düğmesi yeni sekme açar; birden çok sekmede
sekme çubuğu başlığın altında belirir. Ctrl+T yeni sekme (kitaplık), Ctrl+W sekmeyi
kapatır, Ctrl+N yeni pencere. Sekmeye sağ tık → "Yeni Pencerede Aç" sekmeyi kendi penceresine
taşır; sekme pencerenin dışına sürüklenerek de ayrılır.

**Orta tuş (tekerleğe basma):** tarayıcılardaki gibi otomatik kaydırma. Bastığın yerde bir çapa
belirir; fareyi çapadan uzaklaştırdıkça o yöne, uzaklıkla artan hızda kayar. Tekrar orta tuşa,
başka bir tuşa ya da Esc'e basınca biter; orta tuşu basılı tutup sürükleyip bırakırsan da biter.

## Mimari

| Dosya | Görev |
|---|---|
| `src/view/` | karo tabanlı sayfa görüntüleyici (Scrollable, renk matrisi, seçim, arama, hareketler) |
| `src/render.rs` | arka plan iş parçacığı: MuPDF belgesi, karolar, küçük resimler, arama, kapaklar |
| `src/image_align.rs` | büyük resimlerin parça parça çizilirken tam piksele oturması |
| `src/doc.rs` | biçim yönlendirme, sayfa bilgisi, PDF dışa aktarma |
| `src/export.rs`, `src/export_dialog.rs` | temalı vektör PDF dışa aktarımı ve canlı önizlemeli diyalog |
| `src/library.rs` | kitaplık deposu ve görünümü |
| `src/window.rs`, `src/app.rs` | pencere, eylemler, kısayollar |
| `src/convert.rs` | belge dönüştürmeyi yardımcı sürece yaptırır |
| `crates/convert/` | `readair-convert`: Markdown/DOCX/PPTX → Typst → PDF (mitex ile LaTeX); iş bitince kapanır |
| `crates/hafif/`, `crates/hafif-adw/` | arayüz katmanı: GTK4/libadwaita ile aynı adlar ve davranış, X11'e yazılımla çizim |
| `crates/diyalog/` | `readair-dialog`: dosya seçici, renk ve yazdırma pencereleri (gerçek GTK4, yalnız gerekince) |
| `vendor/typst-layout/` | çok çekirdekte dizen küçük Typst yaması |
| `src/office.rs` | isteğe bağlı OnlyOffice motoru (`x2t` ile DOCX/PPTX → PDF) |

Ayarlar `~/.config/readair/`, kitaplık `~/.local/share/readair/`, kapaklar `~/.cache/readair/`
altındadır. Eski Python sürümü `legacy-python/` klasöründedir.

## Testler

```sh
cargo test --release --workspace
# Görsel/işlev senaryosu, ekranı meşgul etmeden (görünmez X ekranında; gerçek ayar ve kitaplık
# kullanılmasın diye HOME geçici bir dizin olsun):
Xvfb :7 -screen 0 1400x900x24 &
HOME=/tmp/ev DISPLAY=:7 READAIR_SCRIPT=senaryo.txt READAIR_SHOTS=/tmp/x target/release/readair
```

Senaryo komutları `src/selftest.rs` başında listelenir (`open`, `shot`, `search`, `goto`,
`link`, `back`, `engine`, `middle`, `dialog`, `mem`, …).

## Lisans

ReadAir **AGPL-3.0-or-later** ile lisanslıdır (bkz. `LICENSE`); belgeleri çizen MuPDF de AGPL'dir.
Depodaki üçüncü taraf parçalar kendi lisanslarıyla gelir:

| Parça | Kaynak | Lisans |
|---|---|---|
| `vendor/typst-layout/` | [Typst](https://github.com/typst/typst) (küçük bir yamayla) | Apache-2.0 |
| `crates/convert/assets/typst/mitex/` | [MiTeX](https://github.com/mitex-rs/mitex) | Apache-2.0 |
| `crates/convert/assets/typst/xarrow/` | xarrow (Typst paketi) | GPL-3.0 |
| `crates/hafif/src/icons.txt` | [Adwaita simgeleri](https://gitlab.gnome.org/GNOME/adwaita-icon-theme) (yol verisine çevrildi) | CC-BY-SA-3.0 ya da LGPL-3.0 |
| `crates/hafif/src/icons-yaru.txt` | [Yaru simgeleri](https://github.com/ubuntu/yaru) (yol verisine çevrildi) | CC-BY-SA-4.0 |
| `crates/hafif/src/theme.css` | [libadwaita](https://gitlab.gnome.org/GNOME/libadwaita) stilinden uyarlandı | LGPL-2.1-or-later |
