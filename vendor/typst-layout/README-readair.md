# typst-layout 0.15.1 — ReadAir yaması

[Typst](https://github.com/typst/typst) projesinin `typst-layout` 0.15.1 paketinin kopyasıdır
(Apache-2.0, bkz. `LICENSE`). Kök `Cargo.toml`'daki `[patch.crates-io]` ile kullanılır.

Değişenler:

- `src/flow/collect.rs`: `prelayout` — kök akışın paragraflarını, bloklarını ve yerleştirilmiş
  öğelerini çok çekirdekte önceden dizer. Sonuçlar atılır; asıl, sıralı geçiş aynı girdilerle aynı
  sonucu `comemo` önbelleğinden alır. Üretilen PDF yamasız Typst'inkiyle bayt bayt aynıdır.
- `src/flow/mod.rs`: kök akışta `collect`'ten önce `prelayout` çağrısı.
- `Cargo.toml`: `rayon` bağımlılığı.

Typst sürümü yükseltilirken: yeni sürümün kaynağını buraya kopyala, bu üç değişikliği yeniden uygula
ya da yamayı `Cargo.toml`'dan kaldır (çıktı değişmez, yalnız dönüştürme yavaşlar).
