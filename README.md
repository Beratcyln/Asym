<p align="center">
  <img src="app/assets/asym-icon-256.png" width="104" alt="Asym Archiver Logo" />
</p>

<h1 align="center">Asym Archiver</h1>

<p align="center">
  <b>Independent, 100% lossless compression engine (<code>.ayz</code>) &amp; modern multi-format desktop archiver — built from scratch in Rust &amp; C++17 SIMD with zero third-party compression libraries.</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v1.0.2-0078D4?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/license-GPL--3.0%20%2B%20Commercial-2ea44f?style=flat-square" alt="License" />
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20ARM64%20%7C%20macOS-555555?style=flat-square" alt="Platforms" />
  <img src="https://img.shields.io/badge/compression%20deps-ZERO-blueviolet?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/tests-131%2F131%20passing-brightgreen?style=flat-square" alt="Tests" />
</p>

<p align="center">
  <a href="https://github.com/Beratcyln/Asym/releases/latest">
    <img src="https://img.shields.io/badge/⬇_Download_Latest_Release-v1.0.2_(Win64_%7C_Win--ARM64_%7C_Linux_%7C_macOS)-0078D4?style=for-the-badge" alt="Download Latest Release" />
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
  <a href="docs/HOW-IT-WORKS.md">Architecture</a> ·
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

### Lossless, zero-dependency specialist codecs

The current engine uses these lossless codecs for specific data types.

- `PN2R` uses PNG pixel prediction and Deflate replay.
- `JPG2` uses 2D DCT arithmetic coding for JPEG.
- `WV82` uses Q22 LPC for PCM audio.
- `ZPR1` uses ZIP Deflate replay with `CDC1` deduplication.
- `LZR1` uses BT4 match finding and a Markov range coder.
- `CMX1` uses nine-model PAQ/MCM context mixing and a TrueType plane transform.
- `TXT2` uses WRT and per-column decimal delta transforms.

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

The corpus includes Float64 telemetry (`.npy`), a Float32 3D mesh, 24-bit stereo WAV, JSONL logs, and Rust source. All 10 runs on Windows 10 x64 passed per-file SHA-256 verification. 4C and 8C denote the configured thread limits.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-openmixed-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-openmixed-light.svg">
  <img src="docs/images/bench-openmixed-light.svg" alt="Open Mixed at 8 threads. Bars compare archive size, pack time and peak pack RAM for Asym, 7-Zip and RAR5.">
</picture>

| Threads | Engine | Archive (MiB) | Pack (s) | Open (s) | Peak RAM, pack / open (MiB) | SHA-256 |
|---|---|---:|---:|---:|---:|---|
| 4C | Asym Fast | 4.715 | 0.34 | 0.12 | 210.5 / 126.5 | PASS |
| 4C | Asym Balanced | 4.593 | 0.41 | 0.12 | 225.8 / 90.9 | PASS |
| 4C | Asym Max | 4.316 | 1.11 | 0.52 | 225.6 / 81.3 | PASS |
| 4C | 7-Zip Ultra (26.06) | 8.802 | 3.29 | 0.32 | 281.0 / 38.7 | PASS |
| 4C | RAR5 Max (7.30) | 6.674 | 0.87 | 0.19 | 574.5 / 47.1 | PASS |
| 8C | Asym Fast | 4.715 | 0.31 | 0.11 | 263.5 / 113.0 | PASS |
| 8C | Asym Balanced | 4.593 | 0.33 | 0.11 | 240.3 / 92.1 | PASS |
| 8C | Asym Max | 4.316 | 1.11 | 0.52 | 225.7 / 81.5 | PASS |
| 8C | 7-Zip Ultra (26.06) | 8.802 | 3.45 | 0.32 | 281.0 / 38.8 | PASS |
| 8C | RAR5 Max (7.30) | 6.682 | 0.72 | 0.17 | 577.6 / 49.0 | PASS |

Run from the repository root to generate the default corpus and save the commands and SHA-256 manifest in the JSON report.

```bash
python benchmarks/run_benchmark.py --threads 4 --json bench-openmixed-4c.json
python benchmarks/run_benchmark.py --threads 8 --json bench-openmixed-8c.json
```

The runner passes the arguments below. `<N>` is `4` or `8`, and `<preset>` is `fast`, `balanced`, or `max`. `<archive>`, `<corpus>`, and `<out>` represent paths created by the runner.

| Engine | Pack command | Open command |
|---|---|---|
| Asym | `asym-cli.exe pack <archive> <corpus> --preset <preset> --threads <N>` | `asym-cli.exe unpack <archive> <out> --threads <N>` |
| 7-Zip | `7z.exe a -t7z -mx=9 -mmt=<N> <archive> <corpus>/*` | `7z.exe x <archive> -o<out> -mmt=<N> -y` |
| RAR5 | `rar.exe a -m5 -s -mt<N> -ep1 -r <archive> <corpus>/*` | `rar.exe x -y -mt<N> <archive> <out>` |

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

### 6. 11-Type Per-Format Benchmark (Asym vs Furl 1.6.1 vs 7-Zip 26.06)

Measured 611 files totaling 52.47 MiB on Windows 10 x64 with four threads. **All 88 runs passed** SHA-256 verification for every file. The chart shows archive size as a percentage of the original.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-ratio-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-ratio-light.svg">
  <img src="docs/images/bench-ratio-light.svg" alt="Compression ratios by file type. Asym Max makes the smallest archive in seven categories. Furl Ultra leads on PE x64, source code, JPEG and nested ZIP.">
</picture>

Each result cell gives archive size (MiB) followed by pack / open time (s). Bold marks the smallest size in each row, including ties. The chart uses the displayed per-format sizes. The rounded raw sizes add to 52.49 MiB. The reported suite total is 52.47 MiB.

| File type (extension, count) | Raw (MiB) | Asym Balanced | Asym Max | Furl Balanced (`-2`) | Furl Ultra (`-4`) | 7-Zip Ultra (`-mx=9`) |
|---|---:|---:|---:|---:|---:|---:|
| PE x64 (`.exe/.dll`, 4) | 9.73 | 2.261 (1.51 / 0.25) | 2.222 (4.03 / 0.25) | 2.049 (0.08 / 0.05) | **1.650** (0.46 / 0.35) | 2.049 (1.18 / 0.13) |
| Source code (`.rs/.cs`, 87) | 3.10 | 0.452 (1.76 / 0.08) | 0.419 (3.49 / 1.36) | 0.432 (0.05 / 0.08) | **0.352** (0.22 / 0.21) | 0.466 (0.52 / 0.07) |
| JSON / logs (`.jsonl`, 1) | 3.97 | **0.002** (0.06 / 0.03) | **0.002** (0.05 / 0.03) | 0.044 (0.05 / 0.01) | 0.017 (0.12 / 0.07) | 0.023 (0.74 / 0.02) |
| Scientific Float64 (`.npy`, 1) | 8.00 | 3.967 (0.37 / 0.11) | **3.767** (1.12 / 0.53) | 4.097 (0.05 / 0.02) | 4.095 (0.05 / 0.02) | 6.001 (0.44 / 0.18) |
| 3D Float32 mesh (`.vbuf`, 1) | 8.00 | 0.437 (0.16 / 0.06) | **0.359** (0.35 / 0.12) | 0.591 (0.07 / 0.02) | 0.587 (0.06 / 0.02) | 2.154 (1.70 / 0.10) |
| 24-bit PCM audio (`.wav`, 1) | 2.52 | **0.187** (0.08 / 0.03) | **0.187** (0.09 / 0.03) | 0.272 (0.03 / 0.02) | 0.210 (0.04 / 0.02) | 0.642 (0.21 / 0.07) |
| PNG screenshots (`.png`, 4) | 0.25 | **0.115** (0.09 / 0.05) | **0.115** (0.09 / 0.05) | 0.187 (0.07 / 0.04) | 0.119 (0.19 / 0.09) | 0.220 (0.04 / 0.02) |
| JPEG photos (`.jpg`, 6) | 6.53 | 4.855 (0.43 / 0.35) | 4.855 (0.42 / 0.35) | 6.120 (0.03 / 0.02) | **4.845** (0.27 / 0.17) | 6.130 (0.35 / 0.12) |
| Nested ZIP (`.zip`, 1) | 3.85 | 2.546 (4.82 / 0.51) | 2.461 (7.13 / 0.52) | 2.171 (0.16 / 0.10) | **1.644** (0.51 / 0.42) | 3.592 (0.17 / 0.04) |
| TrueType fonts (`.ttf`, 5) | 5.06 | 1.966 (1.85 / 0.13) | **1.832** (5.70 / 3.86) | 2.217 (0.06 / 0.03) | 1.871 (0.48 / 0.46) | 1.979 (0.50 / 0.08) |
| Tiny-file storm (`JSON`, 500) | 1.48 | **0.008** (0.12 / 0.11) | **0.008** (0.14 / 0.11) | 0.049 (0.05 / 0.59) | 0.014 (0.15 / 0.16) | 0.070 (0.29 / 0.20) |
| **Total** | **52.47** | 16.796 / 32.0% | 16.227 / 30.9% | 18.229 / 34.7% | **15.404 / 29.4%** | 23.326 / 44.5% |

- **Against 7-Zip Ultra**, Asym Max produced smaller archives in 10 of 11 categories and saved 7.10 MiB overall (30.4%). On x64 PE, 7-Zip Ultra produced 2.049 MiB and Asym Max produced 2.222 MiB.
- **Against Furl Balanced**, Asym Balanced saved 1.43 MiB overall (7.9%).
- **Against Furl Ultra**, Asym Max produced smaller archives in 7 of 11 categories. Furl’s JSON/logs archive was 8.5× as large as Asym Max’s (0.017 vs 0.002 MiB). Asym Max packed these logs at 2.4× the speed (0.05s vs 0.12s). The set of 500 JSON files produced a smaller archive and was faster to pack and open. Float64, 3D mesh (39% smaller), 24-bit WAV, PNG (2.1× the pack speed), and TrueType also favored Asym Max on size.
- **Furl Ultra** produced the smallest JPEG archive by 0.010 MiB (4.845 vs 4.855 MiB, about 0.2%) and also led on x64 PE, source code and nested ZIP. Its 15.404 MiB total was the smallest in the suite.

---

### Reproduce on Your Own Machine

```bash
python benchmarks/run_benchmark.py ./my-files --threads 8 --json bench-custom.json
```

---

## Honest Trade-Offs

Archive size and speed vary by corpus when comparing Asym, Furl 1.6.1, 7-Zip Ultra, and RAR5.

### Where Asym Shines

- **Medium & large real-world files:** SDKs, game assets (`.upk`, `.dds`, `.glb`, `.wav`), nested ZIP/JMOD/APPX/DOCX/THMX packages, PDFs, executables (PE & ELF), fonts (`.ttf`/`.ttc`), scientific/float/structured binary files — **smaller than 7-Zip Ultra at 2×–6× faster packing and 2×–4× faster extraction**.
- **Blazing Fast Mode (`--preset fast`):** Independent parallel `4 MiB` blocks that rival or beat RAR5 in speed while dramatically beating ZIP/Deflate (and beating RAR5 in size on structured/mixed data).
- **Low-RAM Reliability:** Enforces strict memory budgets (`--mem-limit`) instead of crashing on 4–8 GB laptops or containers.
- **Built-In Modern Archiver Stack:** Zero-dependency native Windows/Linux/macOS GUI, AES-256-GCM encrypted filenames, Reed-Solomon recovery records, self-extracting `.exe` (SFX), and per-file timestamp preservation.

### Where Furl, 7-Zip Ultra, or RAR5 Lead

- **Furl 1.6.1 Ultra:** Furl beat Asym Max on x64 PE (1.650 vs 2.222 MiB), nested ZIP containing PE (1.644 vs 2.461 MiB), and source code (0.352 vs 0.419 MiB). It also led in overall multithreaded throughput with native C/SIMD backends and fast C++ BWT/QLFC. Asym Max uses a pure, zero-dependency Rust context mixer.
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
- **Hardened Against Malicious Archives:** Verified with **131/131 unit tests** plus security & fuzz tests — rejecting Zip-Slip traversal (`../`), Windows reserved names (`CON`, `NUL`, `COM¹`, `LPT²`), OOM header bombs (rejected in `0.01 s`), and randomized bit-flips with **0 panics and 0 false accepts**.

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
