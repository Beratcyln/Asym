<p align="center">
  <img src="app/assets/asym-icon-256.png" width="96" alt="Asym Logo" />
</p>

<h1 align="center">Asym Archiver</h1>

<p align="center">
  <b>Sıfırdan geliştirilmiş %100 kayıpsız sıkıştırma motoru ve modern, çok formatlı masaüstü arşiv uygulaması.</b><br/>
  Gerçek dünya dosyalarında 7-Zip Ultra'dan daha küçük · 3–4× daha hızlı paketleme · RAR'a yakın açma hızı · Sıfır harici sıkıştırma kütüphanesi.
</p>

<p align="center">
  <a href="https://github.com/Beratcyln/Asym/releases/latest">
    <img src="https://img.shields.io/badge/⬇_Son_Sürümü_İndir-v1.0--rc2_(Win64_%7C_ARM64_%7C_Linux_%7C_macOS)-0078D4?style=for-the-badge" alt="Son Sürümü İndir" />
  </a>
</p>

<p align="center">
  <a href="README.md">English README</a> ·
  <a href="https://github.com/Beratcyln/Asym/releases/latest"><b>İndir (Releases)</b></a> ·
  <a href="#kıyaslama-sonuçları">Kıyaslamalar</a> ·
  <a href="#masaüstü-uygulaması">Masaüstü Uygulaması</a> ·
  <a href="#şifreleme-ve-güvenlik">Güvenlik</a> ·
  <a href="LICENSE">GPL-3.0 + Ticari Lisans</a>
</p>

---

## Neden Asym?

- **7-Zip Ultra** iyi sıkıştırır ama yavaştır ve **2,5 GB+** RAM ister (düşük RAM'li bilgisayarlarda çökebilir).
- **RAR Max** hızlıdır ama dosyaları **%10–15 daha büyük** bırakır ve kapalı kaynaktır.
- **Asym**, dışarıdan tek bir sıkıştırma kütüphanesi kullanmadan sıfırdan geliştirilmiş bağımsız bir motordur: gerçek dünya dosyalarında **7-Zip'ten daha küçük boyut**, **7-Zip'ten 3–4 kat daha hızlı paketleme**, **RAR'a çok yakın açma hızı** ve **otomatik RAM koruması** sunar.

> **Not:** `v1.0-rc2` — Sıfır derleyici uyarısı, 112/112 birim testi, resmi 212 MB Silesia korpusunda **hem 1, 4 ve 8 çekirdekte RAR5 Max'tan hızlı paketleme** (`63,44 / 16,23 / 13,80 sn`) hem **7-Zip Ultra'dan küçük boyut** (`47,79 MB` Dengeli · `45,51 MB` Maksimum, `1,20 sn` açma)! 5-platform tam CI (Win64, Win-ARM64 NEON, Linux x64/ARM64 NEON, macOS Apple Silicon). Modüler ve sürümlü mimarisi sayesinde gelecekteki yeni sıkıştırma geliştirmeleri eski `.ayz` ve `.asyc` arşivlerini bozmadan eklenebilir.

---

## Kıyaslama Sonuçları

Tüm sonuçlar her dosya için **%100 SHA-256** doğrulaması ve aynı çekirdek bütçeleriyle ölçülmüştür.

### 10 Türlü Gerçek Dünya Karma Paketi (`243,77 MB`, 515 dosya)

| Çekirdek | Motor | Arşiv MB | Paketleme (sn) | Açma (sn) | 7z Ultra'ya Göre |
|---|---|---:|---:|---:|---|
| **4 Çekirdek** | **Asym Dengeli** | **55,89** | **11,61** | **1,52** | **-4,25 MB · 3,0× hızlı paket · 1,4× hızlı açma** |
| **4 Çekirdek** | **Asym Maksimum** | **55,11** | 30,56 | 1,65 | **-5,03 MB** |
| 4 Çekirdek | 7-Zip Ultra | 60,14 | 35,19 | 2,14 | referans |
| 4 Çekirdek | RAR Max | 62,63 | 10,38 | 0,87 | +2,49 MB |
| **8 Çekirdek** | **Asym Dengeli** | **55,92** | **9,08** | **1,19** | **-4,22 MB · 3,8× hızlı paket · 1,8× hızlı açma** |
| **8 Çekirdek** | **Asym Maksimum** | **55,11** | 22,65 | 1,28 | **-5,03 MB · 1,5× hızlı paket** |
| 8 Çekirdek | 7-Zip Ultra | 60,14 | 34,62 | 2,12 | referans |
| 8 Çekirdek | RAR Max | 62,66 | 7,49 | 0,87 | +2,52 MB |

### Dünya Standardı Açık Test: Tam 212 MB Silesia Korpusu (`211,94 MB`, 12 dosya — `1 / 4 / 8` Çekirdek)

| Çekirdek | Motor | Arşiv MB | Paketleme (sn) | Açma (sn) | Özet |
|---|---|---:|---:|---:|---|
| **1 Çekirdek** | **Asym Dengeli** | **`47,68`** | **`63,44`** | `9,56` | **7-Zip'ten küçük (`-1,01 MB`) · 7z'den 3,2×, RAR5'ten %34 hızlı paket!** |
| **1 Çekirdek** | **Asym Maksimum** | **`45,42`** | **`137,30`** | `14,41` | **7-Zip'ten `-3,27 MB` (`-%6,7`) küçük · 1,5× hızlı paket!** |
| 1 Çekirdek | 7-Zip Ultra | `48,69` | `205,41` | `3,87` | referans |
| 1 Çekirdek | RAR Max | `53,11` | `95,67` | `2,18` | referans |
| **4 Çekirdek** | **Asym Dengeli** | **`47,79`** | **`16,23`** | **`1,87`** | **7z'den küçük (`-0,89 MB`) · 6,7× hızlı · RAR5'ten bile hızlı paket!** |
| **4 Çekirdek** | **Asym Maksimum** | **`45,51`** | **`31,63`** | **`3,13`** | **7z'den `-3,17 MB` küçük · 3,4× hızlı paket · daha hızlı açma!** |
| 4 Çekirdek | 7-Zip Ultra | `48,69` | `107,99` | `3,53` | referans |
| 4 Çekirdek | RAR Max | `53,12` | `17,45` | `1,50` | referans |
| **8 Çekirdek** | **Asym Dengeli** | **`47,79`** | **`13,80`** | **`1,65`** | **7z'den küçük (`-0,89 MB`) · 8,7× hızlı · RAR5'ten bile hızlı paket!** |
| **8 Çekirdek** | **Asym Maksimum** | **`45,51`** | **`17,33`** | **`1,20`** | **7z'den `-3,17 MB` küçük · 6,9× hızlı paket · RAR5'ten bile hızlı açma!** |
| 8 Çekirdek | 7-Zip Ultra | `48,69` | `120,39` | `3,39` | referans |
| 8 Çekirdek | RAR Max | `53,12` | `14,17` | `1,57` | referans |

### Düşük RAM Stres Testi (Gerçek Windows Bellek Sınırı)
- **`768 MB` OS bellek sınırında** (`243,8 MB` karma): **Asym %100 başarıyla geçti** (en fazla `490 MB` RAM kullandı) — **7-Zip Ultra 0,05 saniyede bellek yetmezliğinden çöktü!**

---

## Masaüstü Uygulaması

<p align="center">
  <img src="docs/screenshots/01_desktop_dark.png" width="48%" alt="Asym Dosya Yöneticisi" />
  <img src="docs/screenshots/02_archive_dark.png" width="48%" alt="Asym Arşiv İçi Görünüm" />
</p>

`Asym.exe`, Windows 10/11'de hiçbir ek kurulum gerektirmeyen, sadece **~348 KB** boyutunda, WinRAR ve 7-Zip tarzı modern bir dosya ve arşiv yöneticisidir (tek tıkla kurulan yönetici izinsiz `Asym-Setup-v0.9-beta-Win64.exe` kurulum paketi ve Linux masaüstü uygulaması `linux-app/` ile birlikte):
- **Çoklu Format:** `.ayz` (ana 3 harfli uzantımız + eski `.asyc`), `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.gz` doğal oluşturma/açma/göz atma + sistemde kuruluysa `.7z`, `.rar`, `.xz`, `.bz2`, `.cab`, `.iso` açma/çıkartma/dönüştürme.
- **Tam Dosya Yöneticisi Deneyimi:** Boşluktan sürükleyerek çoklu seçim, açık arşivden Masaüstüne/klasöre sürükleyip çıkartma, yalnız seçili öğeleri çıkartma, açık `.ayz`/`.zip` arşivine dosya ekleme/silme, F9 çift panel, koyu tema sağ tık menüsü.
- **Asym'e Dönüştür:** Mevcut `.zip`/`.7z`/`.rar`/`.tar.gz` arşivlerini tek tıkla `.ayz`'ye çevirip anında ne kadar yer kazandığını gösterir.
- **WinRAR Tarzı Uzantı & Sağ Tık Entegrasyonu (Yönetici İzni Gerektirmez):** Ayarlar'dan `.ayz`, `.zip`, `.rar`, `.7z`, `.tar`, `.gz`, `.tgz` ve diğer uzantıları seçip Asym logosuyla ilişkilendirebilir, Windows Varsayılan Uygulamalar olarak atayabilirsiniz.
- **Çoklu Platform & Mimari:** Windows x64, Windows ARM64, Linux x64 ve Linux ARM64 (NEON hızlandırmalı) hazır ikili dosyaları ve Linux masaüstü arayüzü.

---

## Şifreleme ve Güvenlik

- **AES-256-GCM Parolalı Şifreleme:** Parolalı `.ayz` arşivlerinde yalnızca içerikler değil, **dosya adları ve klasör yapısı da** şifrelenir (200.000 turlu PBKDF2-HMAC-SHA256 anahtar türetme + parça bazlı doğrulama).
- **Tam Bütünlük ve Güvenlik Doğrulaması:** Her dosya açılırken SHA-256 ile doğrulanır; klasör kaçışı (`../`), yasak Windows aygıt adları, bozuk başlıklar ve rastgele bozulmuş arşivler sıfır çökmeyle reddedilir.

---

## Lisans

**Çift Lisans** ile sunulmaktadır: Bireysel ve açık kaynak kullanım için **GNU GPL v3.0** ([LICENSE](LICENSE)), kapalı kaynak ticari ürünlere gömme için **Ticari Lisans** ([COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md)).
