<p align="center">
  <img src="app/assets/asym-icon-256.png" width="96" alt="Asym Logo" />
</p>

<h1 align="center">Asym Archiver</h1>

<p align="center">
  <b>Rust ve C++17 SIMD ile sıfırdan geliştirilmiş %100 kayıpsız sıkıştırma motoru (<code>.ayz</code>) ve modern, çok formatlı masaüstü arşiv uygulaması.</b><br/>
  Sıfır harici sıkıştırma kütüphanesi · Hızlı / Dengeli / Maksimum modlar · Otomatik RAM koruması · 116/116 birim testi.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/sürüm-v1.0.0-0078D4?style=flat-square" alt="Sürüm" />
  <img src="https://img.shields.io/badge/lisans-GPL--3.0%20%2B%20Ticari-2ea44f?style=flat-square" alt="Lisans" />
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20ARM64%20%7C%20macOS-555555?style=flat-square" alt="Platformlar" />
  <img src="https://img.shields.io/badge/sıkıştırma%20bağımlılığı-SIFIR-blueviolet?style=flat-square" alt="Sıfır Bağımlılık" />
</p>

<p align="center">
  <a href="https://github.com/Beratcyln/Asym/releases/latest">
    <img src="https://img.shields.io/badge/⬇_Son_Sürümü_İndir-v1.0.0_(Win64_%7C_ARM64_%7C_Linux_%7C_macOS)-0078D4?style=for-the-badge" alt="Son Sürümü İndir" />
  </a>
</p>

<p align="center">
  <a href="README.md">English README</a> ·
  <a href="https://github.com/Beratcyln/Asym/releases/latest"><b>İndir (Releases)</b></a> ·
  <a href="#kıyaslama-sonuçları">Kıyaslamalar</a> ·
  <a href="#dürüst-karşılaştırma">Nerede Güçlü / Nerede Geride?</a> ·
  <a href="#masaüstü-uygulaması">Masaüstü Uygulaması</a> ·
  <a href="#şifreleme-ve-güvenlik">Güvenlik</a> ·
  <a href="COMMERCIAL-LICENSE.md">GPL-3.0 + Ticari Lisans</a>
</p>

<p align="center">
  <img src="docs/screenshots/asym-demo.gif" width="88%" alt="Asym Archiver v1.0.0 — Kıyaslama & Masaüstü Uygulama Demosu" />
</p>

---

## Neden Asym?

- **7-Zip Ultra** iyi sıkıştırır ama yavaştır ve **2,5 GB+** RAM ister (düşük RAM'li bilgisayarlarda bellek yetmezliğinden çökebilir).
- **RAR5 Max** hızlıdır ama dosyaları **%5–15 daha büyük** bırakır ve kapalı kaynaktır.
- **Asym**, dışarıdan tek bir sıkıştırma kütüphanesi (LZMA, Zstd, Zlib vb.) kullanmadan sıfırdan yazılmış bağımsız bir motordur:
  - **3 net mod (`Hızlı`, `Dengeli`, `Maksimum`):** anlık hız, günlük dengeli kullanım veya en küçük boyut.
  - Orta ve büyük gerçek dünya dosyalarında **7-Zip Ultra'dan daha küçük boyut**, **2–6 kat daha hızlı paketleme** ve **2–4 kat daha hızlı açma**.
  - **Otomatik düşük RAM koruması** (`--mem-limit`) ve %100 SHA-256 dosya bütünlük doğrulaması.

---

## Kıyaslama Sonuçları

Tüm testler **birebir aynı dosyalar**, **aynı işlemci çekirdek sayısı**, tutarlı **ikili MiB (`1 MiB = 1.048.576 bayt`)** birimi ve açma sonrası **%100 SHA-256 doğrulaması** ile yan yana ölçülmüştür.

### 1. 5 Alanlı Orta & Büyük Gerçek Dünya Paketi (`573,6 MiB`, 127 dosya, 56 uzantı — 8 Çekirdek)

| Alan (Ham · Dosya · Tür) | Asym Dengeli | Asym Maksimum | 7-Zip Ultra (`-mx=9`) | RAR5 Max (`-m5 -s`) |
|---|---|---|---|---|
| **Oyun Varlıkları & Ses** (`.upk .bnk .wem .dds .wav .pak`)<br>`122,0 MiB` · 10 dosya · 7 tür | **`102,47 MiB`**<br>`9,62 sn` · `0,46 sn` | **`102,56 MiB`**<br>`12,53 sn` · `0,45 sn` | `102,56 MiB`<br>`27,43 sn` · `1,57 sn` | **`102,44 MiB`**<br>`9,24 sn` · `0,91 sn` |
| **Yazılım Derlemeleri & SDK** (`.so .rlib .pdb .jar .pyd .jmod`)<br>`120,4 MiB` · 34 dosya · 8 tür | **`35,36 MiB`**<br>`5,90 sn` · `0,70 sn` | **`34,18 MiB`**<br>`11,64 sn` · `0,50 sn` | `40,02 MiB`<br>`32,57 sn` · `2,68 sn` | `41,46 MiB`<br>`8,37 sn` · `1,13 sn` |
| **Belgeler, Kurulum & Veritabanı** (`.pdf .msi .docx .sqlite .appx`)<br>`107,2 MiB` · 51 dosya · 9 tür | **`61,72 MiB`**<br>`7,17 sn` · `0,47 sn` | **`60,94 MiB`**<br>`12,21 sn` · `0,85 sn` | `63,63 MiB`<br>`22,36 sn` · `1,84 sn` | `64,00 MiB`<br>`7,07 sn` · `0,88 sn` |
| **Büyük Bilinmeyen & Sistem İkilileri** (`.dat .bin .pri .cat .mui`)<br>`118,3 MiB` · 15 dosya · 15 tür | `44,96 MiB`<br>`10,20 sn` · `1,42 sn` | **`43,18 MiB`**<br>`15,02 sn` · `2,04 sn` | `43,23 MiB`<br>`20,42 sn` · `2,99 sn` | `45,53 MiB`<br>`6,69 sn` · `1,10 sn` |
| **Büyük Kod, Web & Loglar** (`.js .json .xml .html .log .map`)<br>`105,6 MiB` · 17 dosya · 17 tür | `10,82 MiB`<br>`3,07 sn` · `0,45 sn` | `10,32 MiB`<br>`6,81 sn` · `0,84 sn` | **`9,18 MiB`**<br>`30,76 sn` · `0,90 sn` | `10,46 MiB`<br>`4,13 sn` · `0,57 sn` |
| **GENEL TOPLAM (`573,6 MiB`)** | **`255,33 MiB`**<br>**`35,96 sn` · `3,50 sn`** | **`251,18 MiB`**<br>**`58,21 sn` · `4,68 sn`** | `258,62 MiB`<br>`133,54 sn` · `9,98 sn` | `263,89 MiB`<br>`35,50 sn` · `4,59 sn` |

- **Asym Dengeli**, 7-Zip Ultra'yı **üç alanda birden geçti** (`-3,29 MiB` daha küçük, **`3,71×` hızlı paketleme**, **`2,85×` hızlı açma**); RAR5 Max'tan **`-8,56 MiB` daha küçük** ve **`1,31×` daha hızlı** açıldı.
- **Asym Maksimum**, 7-Zip Ultra'ya **`-7,44 MiB` fark attı**, **`2,29×` hızlı paketledi** ve **`2,13×` hızlı açtı** — buna karşın **saf büyük metin/log klasöründe 7-Zip Ultra boyutta önde (`9,18` vs `10,32 MiB`)** ama `4,5×` daha yavaş.

---

### 2. Resmî 50 MiB Silesia Testi (`47,68 MiB`, 12 klasik dosya — 8 Çekirdek, Tüm Modlar)

| Motor | Arşiv (MiB) | Paketleme (sn) | Açma (sn) | Not |
|---|---:|---:|---:|---|
| **Asym Hızlı (`--preset fast`)** | `10,626` | **`1,79`** | **`0,25`** | **RAR5 Max'tan `-0,75 MiB` küçük · RAR5 açma hızına eşit · 7z'den `4,7×` hızlı** |
| **Asym Dengeli (`--preset balanced`)** | **`10,315`** | **`3,59`** | `0,48` | **7-Zip Ultra'dan küçük (`-0,07 MiB`) · `2,36×` hızlı paketleme** |
| **Asym Maksimum (`--preset max`)** | **`9,725`** | **`7,74`** | **`0,38`** | **7-Zip Ultra'dan `-0,66 MiB` küçük · daha hızlı paketleme · eşit açma** |
| 7-Zip Normal (`-mx=5`) | `10,559` | `7,12` | `0,40` | referans |
| 7-Zip Ultra (`-mx=9`) | `10,383` | `8,48` | `0,38` | referans |
| RAR5 Normal (`-m3 -s`) | `11,523` | **`1,02`** | **`0,23`** | en hızlı paket/açma |
| RAR5 Max (`-m5 -s`) | `11,373` | `1,59` | `0,25` | referans |

---

### 3. Kendi Bilgisayarında Doğrulanabilir Açık Karma Test (`25,01 MiB`, `benchmarks/run_benchmark.py` — 4C & 8C)

Float64 sensör verisi (`.npy`), 3B mesh, 24-bit WAV, JSONL log ve Rust kaynak kodu:

| Çekirdek | Motor | Arşiv (MiB) | Paketleme (sn) | Açma (sn) | 7-Zip Ultra'ya Göre |
|---|---|---:|---:|---:|---|
| **4C** | **Asym Hızlı** | **`5,531`** | **`0,37`** | **`0,12`** | **`-3,27 MiB` · `8,1×` hızlı paket · `2,6×` hızlı açma (RAR5'i de 3/3 geçer!)** |
| **4C** | **Asym Dengeli** | **`5,339`** | `3,26` | **`0,23`** | **`-3,46 MiB` · `1,35×` hızlı açma** |
| **4C** | **Asym Maksimum** | **`4,684`** | `5,02` | `0,51` | **`-4,12 MiB` (7-Zip Ultra'dan `%46,8` daha küçük!)** |
| 4C | 7-Zip Ultra | `8,802` | `2,98` | `0,31` | referans |
| 4C | RAR5 Max | `6,674` | `0,80` | `0,17` | `-2,13 MiB` |
| **8C** | **Asym Hızlı** | **`5,531`** | **`0,32`** | **`0,11`** | **`-3,27 MiB` · `9,5×` hızlı paket · `2,9×` hızlı açma (RAR5'i de 3/3 geçer!)** |
| **8C** | **Asym Dengeli** | **`5,339`** | `3,26` | **`0,19`** | **`-3,46 MiB` · `1,68×` hızlı açma** |
| **8C** | **Asym Maksimum** | **`4,684`** | `5,09` | `0,52` | **`-4,12 MiB` (`%46,8` daha küçük!)** |
| 8C | 7-Zip Ultra | `8,802` | `3,03` | `0,32` | referans |
| 8C | RAR5 Max | `6,682` | `0,70` | `0,16` | `-2,12 MiB` |

---

### 4. 10 Setlik `1.021 MiB` Kaos & Küçük Dosya Stres Testi (`10.149` dosya, `223` uzantı — 8 Çekirdek)

6.371 adet minik dosya, 159 uzantılı karma klasör, bilinmeyen ikililer, fontlar, iç içe paketler ve medya dosyalarını içeren ağır stres testi:

| Motor | Toplam Boyut (`1.021 MiB` ham) | Paketleme (sn) | Açma (sn) | Özet |
|---|---:|---:|---:|---|
| **Asym Dengeli** | `332,81 MiB` | `57,73 sn` | `16,60 sn` | **RAR5'ten `-16,38 MiB` küçük · 7-Zip'ten `2,30×` hızlı paketleme** |
| **Asym Maksimum** | **`324,67 MiB`** | **`123,89 sn`** | `15,00 sn` | **Genel boyut birincisi (`-4,39 MiB` & daha hızlı paketleme vs 7z; 6/10 set kazanır)** |
| 7-Zip Ultra (`-mx=9`) | `329,06 MiB` | `133,04 sn` | `14,46 sn` | 4/10 sette önde (6.371 minik dosya ve küçük dosyalı metin/ikili kümeleri) |
| RAR5 Max (`-m5 -s`) | `349,19 MiB` | **`41,31 sn`** | **`8,61 sn`** | **10.000+ küçük dosyada en hızlı paketleme ve açma** (Asym Maks'tan `+24,5 MiB` büyük) |

### 5. Ağır Orta/Büyük Set (`510,7 MiB`, 8C) & Gerçek Düşük RAM Stres Testi

- **4 Setlik Ağır Orta/Büyük Paket (`510,7 MiB`, 8C):** Asym Dengeli **`282,84 MiB · 24,78 sn · 2,46 sn`** (7-Zip Ultra `281,28 MiB · 164,44 sn · 11,76 sn`'den **`6,6×` hızlı paket & `4,8×` hızlı açma**; RAR5 `291,86 MiB · 44,38 sn · 5,23 sn`'den **`-9,0 MiB` küçük, `1,8×` hızlı paket & `2,1×` hızlı açma**); Asym Maksimum **`275,63 MiB · 55,83 sn · 4,85 sn`** (7-Zip'ten `-5,65 MiB` küçük ve `2,95×` hızlı!).
- **`768 MB` OS bellek sınırında** (`243,8 MB` karma): **Asym %100 başarıyla geçti** (en fazla `490 MB` RAM kullandı) — **7-Zip Ultra 0,05 saniyede bellek yetmezliğinden çöktü!**

---

## Dürüst Karşılaştırma

Sadece kazandığımız değil, rakiplerin hâlâ önde olduğu alanları da açıkça paylaşıyoruz:

### Asym'in Öne Çıktığı Alanlar
- **Orta ve büyük gerçek dünya dosyaları:** Yazılım/SDK derlemeleri, oyun varlıkları (`.upk`, `.dds`, `.glb`, `.wav`), iç içe paketler (`.jmod`, `.appx`, `.docx`, `.thmx`), PDF'ler, çalıştırılabilir dosyalar (`.exe`/`.dll`/`.elf`), fontlar (`.ttf`/`.ttc`) ve bilimsel/yapısal verilerde **7-Zip Ultra'dan daha küçük boyut, 2–6× daha hızlı paketleme ve 2–4× daha hızlı açma**.
- **Hızlı Mod (`--preset fast`):** Bağımsız paralel 4 MiB bloklarla RAR5 hızında (çoğu karma sette RAR5'ten bile hızlı ve daha küçük!) sıkıştırma ve açma.
- **Düşük RAM Güvenliği:** 4–8 GB RAM'li cihazlarda `--mem-limit` koruması sayesinde çökmeden büyük arşivleri işler.

### 7-Zip Ultra ve RAR5'in Hâlâ Önde Olduğu Alanlar
- **Saf büyük metin/kod/log klasörleri:** `105 MiB` saf kod/log setinde 7-Zip Ultra'nın 64 MiB tek çekirdekli sözlüğü ~%10 daha küçük çıktı verebiliyor (`9,18 MiB` vs Asym Maks `10,32 MiB`), ancak `4,5×–10×` daha yavaş paketliyor.
- **Binlerce minik dosya (`6.000+` dosya, `1–64 KB`):** Windows'ta 6.371 küçük dosyayı açarken RAR5 daha hızlı (`2,67 sn` vs Asym `5,75–7,93 sn`), boyutta ise 7-Zip Ultra bir miktar önde (`12,84 MiB` vs Asym Maks `13,69 MiB`).
- **Windows SmartScreen Uyarısı (`v1.0.0`):** Bağımsız ve yeni bir yazılım olduğu için, Windows kod imzalama (Authenticode) sertifikası eklenene kadar Windows ilk çalıştırmada "Bilinmeyen Yayıncı" uyarısı gösterebilir. `SHA256SUMS.txt` ile doğrulayabilir veya kaynak koddan tek komutla kendiniz derleyebilirsiniz.

---

## Masaüstü Uygulaması

<p align="center">
  <img src="docs/screenshots/01_desktop_dark.png" width="48%" alt="Asym Dosya Yöneticisi (Koyu)" />
  <img src="docs/screenshots/03_dualpane_light.png" width="48%" alt="Asym Çift Panel (Açık)" />
</p>
<p align="center">
  <img src="docs/screenshots/02_archive_dark.png" width="76%" alt="Asym Arşiv İçi Görünüm" />
</p>

`Asym.exe`, Windows 10/11'de hiçbir ek kurulum gerektirmeyen, sadece **~430 KB** boyutunda modern bir dosya ve arşiv yöneticisidir (yönetici izinsiz `Asym-Setup-v1.0.0-Win64.exe` kurulum sihirbazı, Windows ARM64, Linux ve macOS masaüstü uygulaması `linux-app/` ile birlikte):
- **Otomatik Tema & Dil:** İlk açılışta Windows'un açık/koyu temasını ve sistem dilini (Türkçe / İngilizce) otomatik algılar.
- **Çoklu Format:** `.ayz` (ana 3 harfli uzantı + eski `.asyc`), `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.gz` doğal oluşturma/açma/düzenleme + `.7z`, `.rar`, `.xz`, `.bz2`, `.cab`, `.iso` açma/çıkartma/dönüştürme.
- **Tam Dosya Yöneticisi Deneyimi:** Gerçek değiştirilme tarihleri, sütun sıralama okları (`▲/▼`), boşluktan sürükleyerek çoklu seçim, açık arşivden Masaüstüne/klasöre sürükleyip çıkartma, çoklu dosya seçip sağ tıkla tek arşive sıkıştırma, akıllı çakışma penceresi (`ad (1).uzantı` / Değiştir / Atla), arşiv içinden `.exe`/`.html`/`.py` akıllı çalıştırma, F9 çift panel ve WinRAR tarzı mini ilerleme penceresi.
- **Profesyonel Arşiv Özellikleri:** Saf Rust **Reed-Solomon Kurtarma Kaydı (`%3/%5/%10`) ve Onarım (`Alt+R`)**, **Kendini Açan `.exe` (SFX)** oluşturma, **Arşiv Yorumu Paneli (`Alt+M`) ve Kalıcı Kilit (`Alt+L`)**, **Toplu Dönüştürme** ve uzun işlem bitiminde iptal edilebilir otomatik PC kapatma.
- **Yönetici İzinsiz Kurulum & Uzantı İlişkilendirme:** Kurulumda hangi uzantıların Asym ile açılacağını tek tıkla seçebilir, sağ tık menüsünü (`Asym Archiver ▸`) yönetici izni olmadan ekleyip kaldırabilirsiniz.

---

## Şifreleme ve Güvenlik

- **AES-256-GCM Parolalı Şifreleme:** Parolalı `.ayz` arşivlerinde yalnızca içerikler değil, **dosya adları ve klasör yapısı da** şifrelenir (200.000 turlu PBKDF2-HMAC-SHA256 anahtar türetme + 4 MiB parça bazlı doğrulama).
- **Tam Bütünlük ve Güvenlik Doğrulaması:** **116/116 birim testi** ile doğrulandı; her dosya açılırken SHA-256 ile denetlenir, klasör kaçışı (`../`), yasak Windows aygıt adları, bozuk başlıklar ve rastgele bozulmuş arşivler sıfır çökmeyle reddedilir.

---

## Lisans

**Çift Lisans** ile sunulmaktadır: Bireysel ve açık kaynak kullanım için **GNU GPL v3.0** ([LICENSE](LICENSE)), kapalı kaynak ticari ürünlere gömme için **Ticari Lisans** ([COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md)).
