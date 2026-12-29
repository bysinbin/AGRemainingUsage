# Antigravity Kota Widget (`ag-usage-widget`)

Google Antigravity model kotalarını (kalan yüzdeler, sıfırlanma geri sayımı ve AI kredisi) masaüstünde şeffaf/çerçevesiz bir HUD kartı ve sistem tepsisi ikonu olarak gösteren saf Rust (`eframe` / `egui`) Windows uygulaması.

## Veri Kaynağı

Uygulama yalnızca resmi **`agy usage --json`** komutunu (`CREATE_NO_WINDOW` bayrağıyla konsol penceresi açmadan) kullanır. Harici bir ağ isteği yapmaz ve dokümante edilmemiş iç RPC/portlara bağlanmaz.

Eğer `agy` henüz güncel değilse veya oturum açılmadıysa, widget sorunu üst banner'da net olarak bildirir ve isteğe bağlı olarak **Demo önizleme** gösterir.

### Canlı Veriye Geçmek İçin (`agy` Güncelleme & Giriş)

```powershell
agy update
agy
```

`agy usage --json` komutu Antigravity CLI **v1.5.22+** ile kullanılabilir.

## Derleme ve Çalıştırma

```powershell
# Geliştirme çalıştırması
cargo run

# Demo modu ile başlatma
cargo run -- --demo

# Sistem tepsisinde gizli başlatma
cargo run -- --start-hidden

# Arayüz açmadan tek seferlik CLI/parser kontrolü
cargo run -- --check
cargo run -- --check --demo

# Release derleme (target\release\ag-usage-widget.exe)
cargo build --release
```

## CLI Seçenekleri

- `--demo` — Demo verisi ile çalıştırır.
- `--mock-file <PATH>` — Kota JSON verisini yerel bir dosyadan okuyup ayrıştırır.
- `--start-hidden` — Pencereyi gizli, yalnızca sistem tepsisinde başlatır.
- `--refresh-secs <N>` — Otomatik yenileme aralığını saniye olarak ayarlar (`15`–`3600`).
- `--agy-path <PATH>` — Özel `agy.exe` yolunu belirtir.
- `--check` — GUI açmadan tek seferlik kontrol yapıp sonucu terminale yazar.

## Ekran Kenarlarına Yapışma & İnce Halka Şeridi (Sola / Sağa)

Widget, görev çubuğunu ve çoklu monitör / yüksek DPI ayarlarını dikkate alarak ekranın sol veya sağ kenarına yapışır ve ince dikey bir halka şeridine (`~58 pt`) küçülür:

- **İnce şerit görünümü:** Her kota kovası için dairesel ilerleme halkası + altında kısa kod (`g5`, `gw`, `c5`, `cw`). Üzerine gelince yüzde ve sıfırlanma geri sayımı görünür.
- **Genişlet / Küçült:** Herhangi bir halkaya veya alt oka tıklayarak aynı kenara hizalı tam HUD kartını açın; `Esc` tuşuyla veya aktif kenar butonuna tekrar basarak ince şeride dönün.
- **Sürükleyerek taşı / ayır:** Şeridi dikeyde sürükleyerek konumlandırabilir, ekranın ortasına doğru çektiğinizde otomatik olarak serbest pencereye dönüştürebilirsiniz.
- **Hızlı kontroller:** Üst çubuk mini ekran butonları, `Alt+Sol` / `Alt+Sağ` kısayolları ve sistem tepsisi menüsündeki **Sola Yapıştır** / **Sağa Yapıştır**.
- **Ayarlar:** `Kenara yapışınca ince halka şeridine küçült` ve `Kenar boşluğu` (`0 px` / `8 px` / `16 px`).

## Sistem Tepsisi Kontrolleri

Widget Windows görev çubuğunda ve Alt+Tab listesinde görünmez; yalnızca sistem tepsisi ikonu ile yönetilir.

- **Sol tık:** Widget'ı göster / gizle
- **Sağ tık menüsü:** Göster/Gizle, Şimdi Yenile, Sola Yapıştır, Sağa Yapıştır, Her Zaman Üstte, Demo Modu, Çıkış

## Yapılandırma

Ayarlar ve pencere konumu otomatik olarak `%APPDATA%\ag-usage-widget\config.json` dosyasına kaydedilir.
