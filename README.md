<p align="center">
  <img src="app/assets/asym-icon-256.png" width="104" alt="Asym Archiver Logo" />
</p>

<h1 align="center">Asym Archiver</h1>

<p align="center">
  <b>Independent, 100% lossless compression engine (<code>.ayz</code>) &amp; modern multi-format desktop archiver — built from scratch in Rust &amp; C++17 SIMD with zero third-party compression libraries.</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v1.0.0-0078D4?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/license-GPL--3.0%20%2B%20Commercial-2ea44f?style=flat-square" alt="License" />
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20ARM64%20%7C%20macOS-555555?style=flat-square" alt="Platforms" />
  <img src="https://img.shields.io/badge/compression%20deps-ZERO-blueviolet?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/tests-116%2F116%20passing-brightgreen?style=flat-square" alt="Tests" />
</p>

<p align="center">
  <a href="https://github.com/Beratcyln/Asym/releases/latest">
    <img src="https://img.shields.io/badge/⬇_Download_Latest_Release-v1.0.0_(Win64_%7C_Win--ARM64_%7C_Linux_%7C_macOS)-0078D4?style=for-the-badge" alt="Download Latest Release" />
  </a>
</p>

<p align="center">
  <a href="README.tr.md">Türkçe README</a> ·
  <a href="https://github.com/Beratcyln/Asym/releases/latest"><b>Download (Releases)</b></a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#honest-trade-offs">Honest Trade-Offs</a> ·
  <a href="#desktop-app">Desktop App</a> ·
  <a href="#cli-quickstart">CLI Usage</a> ·
  <a href="#security--encryption">Security</a> ·
  <a href="COMMERCIAL-LICENSE.md">Commercial License</a>
</p>

<p align="center">
  <img src="docs/screenshots/asym-demo.gif" width="88%" alt="Asym Archiver v1.0.0 — Benchmark & Desktop App Demo" />
</p>

---

## Why Asym?

- **7-Zip Ultra** achieves strong ratios, but packs slowly and demands **2.5 GB+ RAM** (often failing on low-memory systems).
- **RAR5 Max** is fast, but produces **5–15% larger** archives and is closed-source.
- **Asym** pairs an original Rust + C++17 SIMD (`AVX2`/`SSE2` & `ARM64 NEON`) compression engine with a lightweight native desktop app (`~430 KB` on Windows, zero-dependency Python/Tk on Linux & macOS):
  - **Three distinct presets (`Fast`, `Balanced`, `Max`):** choose instant parallel speed, everyday RAR-speed + 7z-beating size, or maximum compression.
  - **Smaller than 7-Zip Ultra** across mixed medium/large workloads, SDK builds, game assets, nested containers (`.jmod`/`.appx`/`.docx`/`.upk`), fonts, PDFs, 3D meshes, and scientific data — at **2×–6× faster packing** and **2×–4× faster extraction**.
  - **Automatic low-RAM protection** (`--mem-limit`) so huge archives never crash memory-constrained machines.
  - **Zero third-party compression libraries** in the core (no LZMA SDK, no Zstd, no Zlib, no Brotli bindings).

---

## Benchmarks

Every benchmark below is measured **side-by-side on the exact same files**, with **identical CPU thread counts**, consistent **binary MiB (`1 MiB = 1,048,576 B`)** units, and **100% per-file SHA-256 verification** on unpack.

### 1. 5-Domain Medium & Large Real-World Suite (`573.6 MiB`, 127 files, 56 extensions — 8C)

| Domain (Raw · Files · Exts) | Asym Balanced | Asym Max | 7-Zip Ultra (`-mx=9`) | RAR5 Max (`-m5 -s`) |
|---|---|---|---|---|
| **Game Assets & Audio** (`.upk .bnk .wem .dds .wav .pak`)<br>`122.0 MiB` · 10 files · 7 exts | **`102.47 MiB`**<br>`9.62s` · `0.46s` | **`102.56 MiB`**<br>`12.53s` · `0.45s` | `102.56 MiB`<br>`27.43s` · `1.57s` | **`102.44 MiB`**<br>`9.24s` · `0.91s` |
| **Dev Builds & SDK Libs** (`.so .rlib .pdb .jar .pyd .jmod`)<br>`120.4 MiB` · 34 files · 8 exts | **`35.36 MiB`**<br>`5.90s` · `0.70s` | **`34.18 MiB`**<br>`11.64s` · `0.50s` | `40.02 MiB`<br>`32.57s` · `2.68s` | `41.46 MiB`<br>`8.37s` · `1.13s` |
| **Docs, Installers & DB** (`.pdf .msi .docx .sqlite .appx .thmx`)<br>`107.2 MiB` · 51 files · 9 exts | **`61.72 MiB`**<br>`7.17s` · `0.47s` | **`60.94 MiB`**<br>`12.21s` · `0.85s` | `63.63 MiB`<br>`22.36s` · `1.84s` | `64.00 MiB`<br>`7.07s` · `0.88s` |
| **Large Unknown & System Binaries** (`.dat .bin .pri .cat .mui .efi`)<br>`118.3 MiB` · 15 files · 15 exts | `44.96 MiB`<br>`10.20s` · `1.42s` | **`43.18 MiB`**<br>`15.02s` · `2.04s` | `43.23 MiB`<br>`20.42s` · `2.99s` | `45.53 MiB`<br>`6.69s` · `1.10s` |
| **Large Code, Web & Logs** (`.js .json .xml .html .log .map`)<br>`105.6 MiB` · 17 files · 17 exts | `10.82 MiB`<br>`3.07s` · `0.45s` | `10.32 MiB`<br>`6.81s` · `0.84s` | **`9.18 MiB`**<br>`30.76s` · `0.90s` | `10.46 MiB`<br>`4.13s` · `0.57s` |
| **TOTAL (`573.6 MiB`)** | **`255.33 MiB`**<br>**`35.96s` pack · `3.50s` open** | **`251.18 MiB`**<br>**`58.21s` pack · `4.68s` open** | `258.62 MiB`<br>`133.54s` pack · `9.98s` open | `263.89 MiB`<br>`35.50s` pack · `4.59s` open |

- **Asym Balanced** beats 7-Zip Ultra on **all three metrics** (`-3.29 MiB` smaller, **`3.71×` faster pack**, **`2.85×` faster open**) and beats RAR5 Max by **`-8.56 MiB`** with **`1.31×` faster extraction**.
- **Asym Max** beats 7-Zip Ultra by **`-7.44 MiB`** while packing **`2.29×` faster** and extracting **`2.13×` faster** — while **7-Zip Ultra still wins pure single-stream text/logs (`9.18` vs `10.32 MiB`)** at `4.5×` slower packing.

---

### 2. Official 50 MiB Silesia Benchmark (`47.68 MiB`, 12 classic files — 8C, All Presets)

| Engine | Archive MiB | Pack (s) | Open (s) | Notes |
|---|---:|---:|---:|---|
| **Asym Fast (`--preset fast`)** | `10.626` | **`1.79`** | **`0.25`** | **`-0.75 MiB` smaller than RAR5 Max · ties RAR5 Max open · `4.7×` faster pack than 7z** |
| **Asym Balanced (`--preset balanced`)** | **`10.315`** | **`3.59`** | `0.48` | **Smaller than 7-Zip Ultra (`-0.07 MiB`) · `2.36×` faster pack** |
| **Asym Max (`--preset max`)** | **`9.725`** | **`7.74`** | **`0.38`** | **`-0.66 MiB` smaller than 7-Zip Ultra · faster pack · ties open speed** |
| 7-Zip Normal (`-mx=5`) | `10.559` | `7.12` | `0.40` | baseline |
| 7-Zip Ultra (`-mx=9`) | `10.383` | `8.48` | `0.38` | baseline |
| RAR5 Normal (`-m3 -s`) | `11.523` | **`1.02`** | **`0.23`** | fastest pack & open |
| RAR5 Max (`-m5 -s`) | `11.373` | `1.59` | `0.25` | baseline |

---

### 3. Reproducible Open Mixed Benchmark (`25.01 MiB`, `benchmarks/run_benchmark.py` — 4C & 8C)

Float64 scientific telemetry (`.npy`), 3D float32 vertex mesh, 24-bit stereo WAV, NDJSON logs, and Rust source — anyone can run this locally in ~10 seconds:

| Threads | Engine | Archive MiB | Pack (s) | Open (s) | vs 7-Zip Ultra |
|---|---|---:|---:|---:|---|
| **4C** | **Asym Fast** | **`5.531`** | **`0.37`** | **`0.12`** | **`-3.27 MiB` · `8.1×` faster pack · `2.6×` faster open (beats RAR5 on all 3!)** |
| **4C** | **Asym Balanced** | **`5.339`** | `3.26` | **`0.23`** | **`-3.46 MiB` · `1.35×` faster open** |
| **4C** | **Asym Max** | **`4.684`** | `5.02` | `0.51` | **`-4.12 MiB` (`-46.8%` smaller than 7-Zip Ultra!)** |
| 4C | 7-Zip Ultra | `8.802` | `2.98` | `0.31` | baseline |
| 4C | RAR5 Max | `6.674` | `0.80` | `0.17` | `-2.13 MiB` |
| **8C** | **Asym Fast** | **`5.531`** | **`0.32`** | **`0.11`** | **`-3.27 MiB` · `9.5×` faster pack · `2.9×` faster open (beats RAR5 on all 3!)** |
| **8C** | **Asym Balanced** | **`5.339`** | `3.26` | **`0.19`** | **`-3.46 MiB` · `1.68×` faster open** |
| **8C** | **Asym Max** | **`4.684`** | `5.09` | `0.52` | **`-4.12 MiB` (`-46.8%` smaller!)** |
| 8C | 7-Zip Ultra | `8.802` | `3.03` | `0.32` | baseline |
| 8C | RAR5 Max | `6.682` | `0.70` | `0.16` | `-2.12 MiB` |

---

### 4. 10-Set Chaos & Small-File Stress Suite (`1,021.0 MiB`, `10,149` files, `223` extensions — 8C)

Tests 10 harsh ~100 MiB categories — including **6,371 tiny files**, 159-extension chaos, unknown binaries, executables, fonts, nested packages, media, and big files:

| Engine | Total Size (`1,021 MiB` raw) | Total Pack (s) | Total Open (s) | Category Wins vs 7-Zip Ultra |
|---|---:|---:|---:|---|
| **Asym Balanced** | `332.81 MiB` | `57.73 s` | `16.60 s` | **`-16.38 MiB` smaller than RAR5 · `2.30×` faster pack than 7-Zip** |
| **Asym Max** | **`324.67 MiB`** | **`123.89 s`** | `15.00 s` | **Overall size winner (`-4.39 MiB` & faster pack vs 7-Zip; wins 6/10 sets)** |
| 7-Zip Ultra (`-mx=9`) | `329.06 MiB` | `133.04 s` | `14.46 s` | Wins 4/10 sets (tiny-file storm, small-file text/exotic/exe trees) |
| RAR5 Max (`-m5 -s`) | `349.19 MiB` | **`41.31 s`** | **`8.61 s`** | **Fastest pack & open on 10,000+ small files** (`+24.5 MiB` larger than Asym Max) |

### 5. Heavy Medium & Large Workload (`510.7 MiB`, 92 files, 31 extensions — 8C) & Low-RAM Stress

| Workload | Asym Balanced | Asym Max | 7-Zip Ultra | RAR5 Max |
|---|---|---|---|---|
| **4-Set Heavy Medium/Large (`510.7 MiB`, 8C)**<br>Exotic binaries, mixed apps, large DLL/EXE, large fonts/packages | **`282.84 MiB`**<br>**`24.78s` · `2.46s`** | **`275.63 MiB`**<br>**`55.83s` · `4.85s`** | `281.28 MiB`<br>`164.44s` · `11.76s` | `291.86 MiB`<br>`44.38s` · `5.23s` |
| **OS-Enforced `768 MB` RAM Cap** (`243.8 MB` mixed) | **PASS** (peak `490 MB` pack / `222 MB` open) | **PASS** | **OOM CRASH** (`0.05 s`, asked `2.48 GB`) | — |
| **OS-Enforced `1536 MB` RAM Cap** (`383 MB` `msedge.dll`) | **PASS** (peak `1,404 MB` pack / `865 MB` open) | **PASS** | **OOM CRASH** | — |

### Reproduce on Your Own Machine

```bash
python benchmarks/run_benchmark.py              # deterministic 25 MiB mixed corpus (Fast / Balanced / Max vs 7z & RAR5)
python benchmarks/run_benchmark.py /your/folder # benchmark your own files
```

---

## Honest Trade-Offs

We publish both wins and losses so you know exactly when Asym is the best tool and when 7-Zip or RAR5 still has an edge:

### Where Asym Shines
- **Medium & large real-world files:** SDKs, game assets (`.upk`, `.dds`, `.glb`, `.wav`), nested ZIP/JMOD/APPX/DOCX/THMX packages, PDFs, executables (PE & ELF), fonts (`.ttf`/`.ttc`), scientific/float/structured binary files — **smaller than 7-Zip Ultra at 2×–6× faster packing and 2×–4× faster extraction**.
- **Blazing Fast Mode (`--preset fast`):** Independent parallel `4 MiB` blocks that rival or beat RAR5 in speed while dramatically beating ZIP/Deflate (and beating RAR5 in size on structured/mixed data).
- **Low-RAM Reliability:** Enforces strict memory budgets (`--mem-limit`) instead of crashing on 4–8 GB laptops or containers.
- **Built-In Modern Archiver Stack:** Zero-dependency native Windows/Linux/macOS GUI, AES-256-GCM encrypted filenames, Reed-Solomon recovery records, self-extracting `.exe` (SFX), and per-file timestamp preservation.

### Where 7-Zip Ultra or RAR5 Still Win
- **Pure homogeneous large text/code/log archives:** On a `105 MiB` pure text/JS/XML/log folder, 7-Zip Ultra's 64 MiB single-threaded LZMA2 dictionary still achieves ~10% smaller output (`9.18 MiB` vs Asym Max `10.32 MiB`), though at `4.5×–10×` slower packing.
- **Massive tiny-file storms (`6,000+` files under `64 KB`):** RAR5 extracts `6,371` tiny Windows files faster (`2.67s` vs Asym `5.75–7.93s`) and 7-Zip Ultra compresses them slightly tighter (`12.84 MiB` vs Asym Max `13.69 MiB`).
- **Windows SmartScreen (`v1.0.0`):** Because `v1.0.0` is an independent open-source release without a Windows code-signing certificate yet, Windows SmartScreen may show an "Unknown Publisher" prompt until Authenticode code signing is added. You can verify `SHA256SUMS.txt` or build from source in 1 command.

---

## Desktop App

<p align="center">
  <img src="docs/screenshots/01_desktop_dark.png" width="48%" alt="Asym Archiver Windows 11 Dark UI" />
  <img src="docs/screenshots/03_dualpane_light.png" width="48%" alt="Asym Archiver Dual-Pane Light UI" />
</p>
<p align="center">
  <img src="docs/screenshots/02_archive_dark.png" width="76%" alt="Asym Archiver Open Archive View" />
</p>

- **Download Ready-to-Run Binaries:** Grab the 1-click **Windows Setup Wizard (`.exe`, zero-UAC)**, **Windows Portable (`.zip`)**, **Windows ARM64**, **Linux x64/ARM64**, or **macOS Apple Silicon** builds from the [**Releases page**](https://github.com/Beratcyln/Asym/releases/latest).
- **Lightweight Native Windows 11 App (`Asym.exe`, `~430 KB`) + Zero-UAC Setup Installer:**
  - Automatically matches your **Windows Light/Dark theme** and **System Language (English / Turkish)** on first launch.
  - Classic WinRAR / 7-Zip file & archive manager layout with **F9 Dual-Pane**, column sort arrows (`▲/▼`), real **per-file Modified timestamps**, flat dark/light context-aware right-click menus, **rubber-band marquee multi-select**, **drag-out extraction** to Desktop/Explorer, **selective extract**, **in-place archive editing** (Add/Delete with smart conflict dialog), **smart executable launch** (unpacks sibling DLLs/assets cleanly), and compact **WinRAR-style mini progress window** for Explorer right-click actions.
  - **Multi-Select Explorer Menu:** Select multiple files/folders in Windows Explorer → right-click → `Asym Archiver ▸` to compress them together into one `.ayz` archive.
  - **Pro Archiver Features:** Pure-Rust **Reed-Solomon Recovery Record (`3%/5%/10%`) & Repair (`Alt+R`)**, **Self-Extracting `.exe` SFX**, **Archive Comments Panel (`Alt+M`) & Permanent Lock (`Alt+L`)**, **Batch Convert**, and **cancelable PC shutdown** after long tasks.
  - **Multi-Format:** Native `.ayz` (AES-256-GCM + split volumes `.001`), `.asyc`, `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.gz` + seamless `.7z`, `.rar`, `.xz`, `.bz2`, `.cab`, `.iso` open/extract/convert.
- **Linux & macOS Desktop App (`linux-app/asym_gui.py`):** Zero-dependency full-parity GUI (TR/EN, column sorting, Recovery/Repair, Comments/Lock, Batch Convert, live progress bar) + `install-linux.sh` with `.desktop` launcher and `.ayz` MIME registration.

---

## CLI Quickstart

```bash
# Pack files/folders (fast, balanced, or max)
asym-cli pack archive.ayz MyFolder --preset balanced --threads 8

# Pack with AES-256-GCM password encryption (encrypts filenames & contents)
asym-cli pack secret.ayz MyFolder --preset balanced --password "MyStrongPassword"

# Pack with 5% Reed-Solomon recovery record & comment
asym-cli pack backup.ayz MyFolder --preset max --recovery 5 --comment "Monthly backup"

# Repair a physically damaged archive using its recovery record
asym-cli repair backup.ayz backup_repaired.ayz

# Unpack with full SHA-256 verification & timestamp restoration
asym-cli unpack archive.ayz OutputFolder --threads 8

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
- **Hardened Against Malicious Archives:** Verified with **116/116 unit tests** plus security & fuzz tests — rejecting Zip-Slip traversal (`../`), Windows reserved names (`CON`, `NUL`, `COM¹`, `LPT²`), OOM header bombs (rejected in `0.01 s`), and randomized bit-flips with **0 panics and 0 false accepts**.

---

## Building from Source

```bash
# 1. Build the C++17 SIMD backend (Windows example; see ci-build.yml for Linux/macOS/ARM64)
g++ -O3 -std=c++17 -march=x86-64-v3 -shared -s src/native29/native29.cpp -o bin/native29.dll -static-libgcc -static-libstdc++

# 2. Build & test the zero-dependency Rust engine via Cargo
cargo build --release
cargo test
```

See [docs/LINUX_PORT_GUIDE.md](docs/LINUX_PORT_GUIDE.md) and [.github/workflows/ci-build.yml](.github/workflows/ci-build.yml) for all 5 platforms (Windows x64/ARM64, Linux x64/ARM64, macOS Apple Silicon).

---

## License

**Asym** is dual-licensed:
- **Open Source (`GNU GPL v3.0`)** — Free for personal, academic, and GPL-3.0-compatible open-source use. See [LICENSE](LICENSE).
- **Commercial License** — Required for embedding Asym's engine inside closed-source commercial software, games, or enterprise products. See [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).
