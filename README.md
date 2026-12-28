<p align="center">
  <img src="app/assets/asym-icon-256.png" width="104" alt="Asym Archiver Logo" />
</p>

<h1 align="center">Asym Archiver</h1>

<p align="center">
  <b>Independent, 100% lossless compression engine (<code>.ayz</code>) &amp; modern multi-format desktop archiver — built from scratch with zero third-party compression libraries.</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v1.0--rc2-0078D4?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/license-GPL--3.0%20%2B%20Commercial-2ea44f?style=flat-square" alt="License" />
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20ARM64%20%7C%20macOS-555555?style=flat-square" alt="Platforms" />
  <img src="https://img.shields.io/badge/compression%20deps-ZERO-blueviolet?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/compiler%20warnings-0-brightgreen?style=flat-square" alt="Zero Warnings" />
</p>

<p align="center">
  <a href="https://github.com/Beratcyln/Asym/releases/latest">
    <img src="https://img.shields.io/badge/⬇_Download_Latest_Release-v1.0--rc2_(Win64_%7C_Win--ARM64_%7C_Linux_%7C_macOS)-0078D4?style=for-the-badge" alt="Download Latest Release" />
  </a>
</p>

<p align="center">
  <a href="README.tr.md">Türkçe README</a> ·
  <a href="https://github.com/Beratcyln/Asym/releases/latest"><b>Download (Releases)</b></a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#desktop-app">Desktop App</a> ·
  <a href="#cli-quickstart">CLI Usage</a> ·
  <a href="#security--encryption">Security</a> ·
  <a href="COMMERCIAL-LICENSE.md">Commercial License</a>
</p>

---

## Why Asym?

- **7-Zip Ultra** achieves strong ratios, but packs slowly and demands **2.5 GB+ RAM** (crashing on low-memory systems).
- **RAR Max** is fast, but produces **10–15% larger** archives and is closed-source.
- **Asym** combines an original Rust + C++17 SIMD (`AVX2`/`SSE2` & `ARM64 NEON`) compression engine with a sleek, ultra-lightweight native desktop app:
  - **Smaller than 7-Zip Ultra** on real-world mixed workloads, executables, scientific/3D data, PDFs, and fonts
  - **3–4× faster packing** than 7-Zip Ultra (matching RAR Max speed)
  - **Near-RAR decompression speed** with automatic **low-RAM protection**
  - **Zero third-party compression libraries** (no LZMA SDK, no Zstd, no Zlib bindings in the core)

> **Status (`v1.0-rc2`):** Release Candidate — zero Rust compiler warnings, 112/112 unit tests passing. **Asym Balanced** beats 7-Zip Ultra on size, pack speed, AND open speed across **Silesia (`212 MB`: `48.04 MB · 7.17s · 0.78s` on 8C)**, **Enwik8 (`100 MB` Wikipedia XML: `24.64 MB · 3.92s · 0.61s` on 8C)**, and **Modern 10-Domain Mix (`125.5 MB`: `37.35 MB · 7.45s · 0.47s` on 8C)** — while **Asym Max** goes even smaller (`45.51 MB` on Silesia, `23.56 MB` on Enwik8, `34.80 MB` on Modern Mix). Full 5-platform CI (Win64, Win-ARM64 NEON, Linux x64/ARM64 NEON, macOS Apple Silicon). 100% backward compatible with older `.ayz` and `.asyc` archives.

---

## Benchmarks

All results verified with **100% per-file SHA-256** under identical CPU thread budgets.

### 1. Real-World 10-Format Mixed Corpus (`243.77 MB`, 515 files)

| Threads | Engine | Archive MB | Pack (s) | Open (s) | vs 7-Zip Ultra |
|---|---|---:|---:|---:|---|
| **4C** | **Asym Balanced** | **55.89** | **11.61** | **1.52** | **-4.25 MB · 3.0× faster pack · 1.4× faster open** |
| **4C** | **Asym Max** | **55.11** | 30.56 | 1.65 | **-5.03 MB** |
| 4C | 7-Zip Ultra | 60.14 | 35.19 | 2.14 | baseline |
| 4C | RAR Max | 62.63 | 10.38 | 0.87 | +2.49 MB |
| **8C** | **Asym Balanced** | **55.92** | **9.08** | **1.19** | **-4.22 MB · 3.8× faster pack · 1.8× faster open** |
| **8C** | **Asym Max** | **55.11** | 22.65 | 1.28 | **-5.03 MB · 1.5× faster pack** |
| 8C | 7-Zip Ultra | 60.14 | 34.62 | 2.12 | baseline |
| 8C | RAR Max | 62.66 | 7.49 | 0.87 | +2.52 MB |

### 2. Combined ~1 GB Multi-Domain Archive (`965.16 MB`, 1,001 files, 12 formats, 4C)

| Engine | Archive MB | Pack (s) | Open (s) |
|---|---:|---:|---:|
| **Asym Balanced** | **269.07** | **69.29** | **9.45** |
| **Asym Max** | **262.61** | **92.11** | 11.29 |
| 7-Zip Ultra | 274.19 | 209.20 | ~10.0 |
| RAR Max | 322.79 | 88.97 | — |

### 3. Reproducible Open Mixed Benchmark (`25.01 MB`: Float64 `.npy`, 3D Mesh, 24-bit WAV, `.jsonl`, `.rs` — 4C)

| Engine | Archive MB | Pack (s) | Open (s) |
|---|---:|---:|---:|
| **Asym Balanced** | **5.440** | **0.47** | **0.12** |
| **Asym Max** | **5.167** | **1.64** | 0.38 |
| 7-Zip Ultra | 8.802 | 3.20 | 0.34 |
| RAR Max | 6.674 | 0.82 | 0.19 |

### 4. Official Public Standard: Full Silesia Corpus (`211.94 MB` / `202.12 MiB`, 12 files — side-by-side `1C / 4C / 8C`, 3-run median open)

| Threads | Engine | Archive MiB (`MB`) | Pack (s) | Open (s) | Notes |
|---|---|---:|---:|---:|---|
| **1C** | **Asym Balanced** | **`45.89`** (**`48.12`**) | **`29.74`** | `3.62` | **Smaller than 7z (`-0.57 MB`) · `1.53×` faster pack & `-5.00 MB` vs RAR5!** |
| **1C** | **Asym Max** | **`43.32`** (**`45.42`**) | `55.42` | `5.15` | **`-3.27 MB` (`-6.7%`) smaller than 7z & `-7.69 MB` vs RAR5!** |
| 1C | RAR Max | `50.65` (`53.11`) | `45.49` | `0.84` | baseline |
| **4C** | **Asym Balanced** | **`45.81`** (**`48.04`**) | **`8.06`** | **`0.99`** | **Smaller than 7z (`-0.65 MB`) · `6.9×` faster pack & `1.65×` faster open vs 7z · `1.61×` faster pack vs RAR5!** |
| **4C** | **Asym Max** | **`43.41`** (**`45.51`**) | **`17.01`** | **`1.45`** | **`-3.17 MB` (`-6.5%`) smaller than 7z · `3.25×` faster pack & faster open vs 7z!** |
| 4C | 7-Zip Ultra | `46.43` (`48.69`) | `55.26` | `1.63` | baseline |
| 4C | RAR Max | `50.65` (`53.12`) | `13.00` | `0.66` | baseline |
| **8C** | **Asym Balanced** | **`45.81`** (**`48.04`**) | **`7.17`** | **`0.78`** | **Smaller than 7z (`-0.65 MB`) · `7.6×` faster pack & `2.1×` faster open vs 7z · faster pack than RAR5!** |
| **8C** | **Asym Max** | **`43.41`** (**`45.51`**) | **`17.05`** | **`1.03`** | **`-3.17 MB` (`-6.5%`) smaller than 7z · `3.2×` faster pack & `1.6×` faster open vs 7z!** |
| 8C | 7-Zip Ultra | `46.43` (`48.69`) | `54.75` | `1.64` | baseline |
| 8C | RAR Max | `50.66` (`53.12`) | `8.47` | `0.61` | baseline |

### 4b. Additional Public & Modern Corpora (`enwik8` 100 MB Wikipedia XML + Modern 10-Domain Mix `125.54 MB` — 8C, 3-run median open)

| Corpus | Asym Balanced | Asym Max | 7-Zip Ultra | RAR5 Max |
|---|---|---|---|---|
| **Hutter Prize `enwik8` (`100.00 MB` XML, 8C)** | **`24.64 MB` · `3.92s` · `0.61s`** | **`23.56 MB` · `4.51s` · `0.90s`** | `24.80 MB` · `61.96s` · `0.85s` | `27.35 MB` · `6.04s` · `0.38s` |
| **Modern 10-Domain Mix (`125.54 MB`, 14 files, 8C)** | **`37.35 MB` · `7.45s` · `0.47s`** | **`34.80 MB` · `9.46s` · `0.81s`** | `43.72 MB` · `19.61s` · `1.42s` | `41.05 MB` · `4.72s` · `0.48s` |

### 5. Game Assets, GPU Textures (`DDS`), Media & 2,500 Tiny Files (4C, 100% SHA-256)

| Workload | Asym Balanced | Asym Max | 7-Zip Ultra | RAR Max |
|---|---|---|---|---|
| **Game + GPU + Mixed (`84.16 MB`, 4C)** | **`39.235 MB` · `3.58s` · `0.43s`** | **`38.627 MB` · `10.24s` · `0.66s`** | `43.453 MB` · `8.73s` · `1.10s` | `43.609 MB` · `4.34s` · `0.39s` |
| **Noisy GPU Textures (`10.00 MB` BC1/3/5)** | **`8.176 MB` · `0.14s` · `0.06s`** | **`8.176 MB` · `0.14s` · `0.07s`** | `9.422 MB` · `0.50s` · `0.31s` | `9.532 MB` · `0.50s` · `0.15s` |
| **Pre-Compressed Video/Audio (`68.80 MB`)** | **`68.802 MB` · `0.11s` · `0.08s`** | **`68.802 MB` · `0.10s` · `0.06s`** | `68.631 MB` · `3.49s` · `0.75s` | `68.755 MB` · `3.38s` · `0.33s` |
| **6 Specialist Formats (`24.00 MB`)** | **`1.736 MB` · `0.46s` · `0.13s`** | **`1.633 MB` · `1.16s` · `0.24s`** | `6.622 MB` · `4.54s` · `0.29s` | `1.978 MB` · `0.66s` · `0.18s` |
| **2,500 Tiny Files (`0.16 MB`)** | **`0.008 MB` (8 KB) · `0.80s` open** | **`0.008 MB` (8 KB) · `0.53s` open** | `0.020 MB` (20 KB) · `1.36s` open | `0.194 MB` (194 KB) · `1.06s` open |

### 6. OS-Enforced Low-RAM Stress Test (Windows Job Object `JobMemoryLimit`)

| Workload | OS RAM Cap | Asym Result | 7-Zip Ultra Result |
|---|---:|---|---|
| `243.8 MB` mixed corpus | **768 MB** | **PASS** (peak `490.2 MB` pack / `221.6 MB` open, 100% SHA-256) | **OOM CRASH** in `0.05 s` (requested `2,478 MB`) |
| `383.0 MB` single `msedge.dll` | **1536 MB** | **PASS** (peak `1,404 MB` pack / `865.2 MB` open, 100% SHA-256) | **OOM CRASH** |

### Reproduce on Your Own Machine

```bash
python benchmarks/run_benchmark.py              # runs on deterministic 25 MB corpus
python benchmarks/run_benchmark.py /your/folder # benchmarks your own files
```

---

## Desktop App

<p align="center">
  <img src="docs/screenshots/01_desktop_dark.png" width="48%" alt="Asym Archiver Windows 11 Dark UI" />
  <img src="docs/screenshots/03_dualpane_light.png" width="48%" alt="Asym Archiver Dual-Pane Light UI" />
</p>
<p align="center">
  <img src="docs/screenshots/02_archive_dark.png" width="76%" alt="Asym Archiver Open Archive View" />
</p>

- **Download Ready-to-Run Binaries:** Grab the 1-click **Windows Setup Wizard (`.exe`, zero-UAC)**, **Windows Portable (`.zip`)**, or **Linux x64/ARM64 (`.tar.gz`)** from the [**Releases page**](https://github.com/Beratcyln/Asym/releases/latest).
- **Lightweight Native Windows 11 App (`Asym.exe`, ~425 KB) + Zero-UAC Setup Installer:**
  - Automatically matches your **Windows Light/Dark theme** and **System Language (English / Turkish)** on first launch.
  - Classic WinRAR / 7-Zip file & archive manager layout with **F9 Dual-Pane**, column sort arrows (`▲/▼`), flat dark/light context-aware right-click menus, **rubber-band marquee multi-select**, **drag-out extraction** to Desktop/Explorer, **selective extract**, **in-place archive editing** (Add/Delete inside `.ayz` & `.zip`), and compact **WinRAR-style mini progress window** for Explorer right-click actions.
  - **Pro Archiver Features:** Pure-Rust **Reed-Solomon Recovery Record (`3%/5%/10%`) & Repair (`Alt+R`)**, **Self-Extracting `.exe` SFX**, **Archive Comments Panel (`Alt+M`) & Lock (`Alt+L`)**, **Batch Convert**, and **cancelable PC shutdown** after long tasks.
  - **Multi-Format:** Native `.ayz` (AES-256-GCM + split volumes `.001`), `.asyc`, `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.gz` + seamless `.7z`, `.rar`, `.xz`, `.bz2`, `.cab`, `.iso` open/extract/convert.
  - **Zero-UAC Windows Shell Integration:** 1-click cascading right-click submenu (`Asym Archiver ▸`) & default file associations in Setup and Settings.
- **Linux Desktop App (`linux-app/asym_gui.py`):** Zero-dependency dark-mode GUI + `install-linux.sh` with `.desktop` launcher and `.ayz` MIME registration for **Linux x64** and **Linux ARM64**.

---

## CLI Quickstart

```bash
# Pack files/folders (fast, balanced, or max)
asym-cli pack archive.ayz MyFolder --preset balanced --threads 4

# Pack with AES-256-GCM password encryption (encrypts filenames & contents)
asym-cli pack secret.ayz MyFolder --preset balanced --password "MyStrongPassword"

# Unpack with full SHA-256 verification
asym-cli unpack archive.ayz OutputFolder --threads 4

# List contents (human or JSON) & verify integrity
asym-cli list archive.ayz --json
asym-cli test archive.ayz

# Extract a single member cleanly
asym-cli extract-file archive.ayz "path/inside/file.txt" restored.txt

# Enforce a strict memory budget (MB)
asym-cli pack archive.ayz HugeFolder --preset balanced --mem-limit 1024
```

---

## Security & Encryption

- **Authenticated Encryption (`ASYE1`):** Password-protected `.ayz` archives wrap the entire stream (including filenames & directory structure) in **AES-256-GCM** (4 MiB streaming chunks, per-chunk nonces, AAD order/finality binding, 200,000-iteration **PBKDF2-HMAC-SHA256**). Cross-verified bit-for-bit between Windows CNG hardware AES-NI and portable pure-Rust Linux/ARM64 crypto.
- **Hardened Against Malicious Archives:** Verified against 39/39 edge-case, security, and fuzz tests — including 4.5 GiB files, 407-char Windows paths, empty directories, Zip-Slip traversal, Windows reserved names (`CON`, `NUL`, `COM¹`, `LPT²`), OOM header bombs (rejected in `0.01 s`), and 120+ randomized corruptions with **0 panics and 0 false accepts**.

---

## Building from Source

See [docs/LINUX_PORT_GUIDE.md](docs/LINUX_PORT_GUIDE.md) and [.github/workflows/ci-build.yml](.github/workflows/ci-build.yml) for exact single-command builds on Windows (x64/ARM64), Linux (x64/ARM64), and macOS (Apple Silicon).

---

## License

**Asym** is dual-licensed:
- **Open Source (`GNU GPL v3.0`)** — Free for personal, academic, and GPL-3.0-compatible open-source use. See [LICENSE](LICENSE).
- **Commercial License** — Required for embedding Asym's engine inside closed-source commercial software, games, or enterprise products. See [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).
