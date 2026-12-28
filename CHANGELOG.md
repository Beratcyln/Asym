# Changelog

## v1.0-rc2 (2026-12-28) — Beating 7-Zip Ultra on Official 212 MB Silesia Corpus
- **Smart POSIX/GNU `.tar` Container Filter (`TAR1`, `src/asym-t10-opt/tarroute.rs`):** 100% bit-exact lossless `.tar` router (`mode=17`) with full 512-byte header checksum verification, separated header/padding metadata stream, parallel recompression of embedded `ZIP`/`JAR`/`PDF`/`JPEG`/`PNG`/`PE`/`ELF` members, unified sorted text/code/web bucketing, parallel binary-library chained matching, `extract-file` fast-seek support, and full-archive CRC32 + 1-bit corruption rejection.
- **Native Adaptive BWT Production Defaults (`src/native29/native29.cpp`):** Fixed compile-time `#ifndef` defaults (`AS6_POLICY=4`, `AS6_TUNE=6`, `AS7_PROFILE=20`, `AS7_SAMPLE=16384`, `AS8_RAW=0`) directly inside `native29.cpp` so all 5 CI platforms (Windows x64/ARM64, Linux x64/ARM64, macOS Apple Silicon) automatically get the full adaptive BWT profile.
- **Text & High-Entropy Routing Fixes (`main.rs`, `early.rs`):** Prevented tiny 32 KiB BWT samples from falsely skipping full BWT on large natural text (`webster`, `dickens`, `nci`, `xml`, `reymont`) and high-entropy binary streams (`sao`), while skipping redundant LZ trials when BWT already compresses text below 32%.
- **Official 212 MB Silesia Corpus (`211.94 MB` / `202.12 MiB`, 12 files, 3-run median open, 100% SHA-256):**
  - **Asym Balanced (1C / 4C / 8C):** **`47.68 / 47.79 / 47.79 MB` · `63.44 / 16.23 / 13.80s` pack · `9.56 / 1.87 / 1.65s` open** — smaller than 7-Zip Ultra (`48.69 MB`) AND faster packing than RAR5 Max across ALL core counts (`95.67 / 17.45 / 14.17s`), **`8.7×` faster pack** than 7-Zip Ultra on 8C!
  - **Asym Max (1C / 4C / 8C):** **`45.42 / 45.51 / 45.51 MB` · `137.30 / 31.63 / 17.33s` pack · `14.41 / 3.13 / 1.20s` open** — **`-3.17..-3.27 MB` (`-6.5%..-6.7%`) smaller than 7-Zip Ultra**, **`6.9×` faster pack** and **`2.8×` faster open** than 7-Zip on 8C (even faster open than RAR5 Max `1.57s`)!
- **Zero Compiler Warnings & 112/112 Unit Tests PASS:** Clean ThinLTO build with `0` Rust warnings and verified zero-regression across open mixed (`25.01 MB`: Max `5.114 MB`), GPU DDS (`10 MB`), and Game+GPU+Mixed (`84.16 MB`) corpora.

## v1.0-rc1 (2026-12-28) — Zero Compiler Warnings, 1-Core Unpack Speedups & Universal Large-File Fallback
- Eliminated all ~90 Rust compiler warnings (`0` warnings, `111/111` unit tests PASS).
- Added register-pinned 2-event unrolled `r12_unpack_v5`, branchless 64-bit MTF + fused histogram `mat6::unpack_impl`, stack Huffman + 64-bit `FastBits` PNG reader, specialized `w=2` stride inverse, 4-window uniform `STR1` verification, and universal `>16 MiB` `pack_plain_chunks` fallback.

## v0.9.8-beta (2026-12-27) — Full Multi-Platform Parity (Linux, macOS Apple Silicon & Native Windows ARM64)
- **Linux & macOS Desktop App Full Parity (`linux-app/asym_gui.py`):** Upgraded to match Windows `Asym.exe` feature-for-feature with zero external pip dependencies:
  - Automatic Turkish / English language detection + live `Options → Language` switcher.
  - Column header sort indicators (`▲` / `▼`) across Name, Size, and Type (folders always grouped first).
  - Full Add-to-Archive dialog with `Fast`/`Balanced`/`Max` presets, **Reed-Solomon Recovery Record (`3%`/`5%`/`10%`)**, **AES-256-GCM password**, archive comment, and permanent lock.
  - Live `--progress` determinate progress bar with active filename and ETA, **Repair Damaged Archive (`Alt+R`)**, collapsible **Archive Comment Side Panel (`Alt+M`)**, **Permanent Lock (`Alt+L`)**, **Batch Convert (`.zip`/`.tar`/`.tar.gz` → `.ayz`)**, and discreet **`♥ Donate` (`♥ Destekle`)** dialog.
- **Native Windows ARM64 Desktop App (`AnyCPU` / `MSIL`):** Switched `Asym.exe`, `AsymSfxStub.exe`, and `Asym-Setup.exe` to `AnyCPU` so the desktop app runs 100% natively on both **Windows x64** and **Windows 11 ARM64** (paired with native NEON `asym-cli.exe` & `native29.dll`).
- **Fresh 5-Platform CI Release Bundles:** All downloadable Release assets (`Win64 Setup`, `Win64 Portable`, `Win-ARM64 Portable`, `Linux x64+ARM64`, `macOS Apple Silicon`) are now assembled directly from the verified `v0.9.8-beta` 5/5 Green CI build with `SHA256SUMS.txt`.

## v0.9.7-beta (2026-12-27) — GPU Textures (`DDS1`), Embedded Zlib Game Packages (`ZLB1`), Instant Media Bypass & Unpack Speedups
- **Original Lossless GPU Texture Filter (`DDS1`):** Block-aware lossless splitter for `DDS` `BC1`/`BC2`/`BC3`/`BC4`/`BC5`/`BC7` (`DX10`) textures separating smooth spatial endpoints (delta + span encoded) from high-entropy pixel index planes, with automatic hybrid `STR1` selection on smooth/UI mipmaps. On **10 MB realistic noisy GPU textures (BC1/BC3/BC5, 4C)**: Asym **`8.176 MB | 0.14s pack | 0.06s open`** vs 7-Zip Ultra (`9.422 MB | 0.50s | 0.31s`) and RAR Max (`9.532 MB | 0.50s | 0.15s`) — **`-1.25 MB` smaller, `3.6×` faster pack, `5.2×` faster open**.
- **Embedded Zlib Stream Recompressor (`ZLB1`):** 100% bit-exact parallel Deflate re-tokenizer for Unreal Engine (`.upk`/`.umap`/`.pak`), Unity bundles, Git `.pack`, and Minecraft `.mca` archives (with automatic incompressible extra-bit channel skip). On an **84.16 MB Real Game + GPU + Mixed Corpus** across **1/2/4/8 cores**: Asym Balanced **`39.235 MB`** & Max **`38.627 MB`** beat 7-Zip Ultra (`43.453 MB`) by **`-4.22..-4.83 MB`** and RAR Max (`43.61 MB`) by **`-4.37..-4.98 MB`** while packing faster than RAR at 1C/2C/4C (`3.58s` vs `4.34s` at 4C) and unpacking `2.56×` faster than 7-Zip (`0.43s` vs `1.10s`).
- **Instant Pre-Compressed Media Bypass (`faststore`):** Magic + Shannon entropy + 32 KiB safety-verified fast store for `.mp4`, `.mkv` (non-FFV1), `.webm`, `.bk2`/`.bik`, `.flac`, `.mp3`, `.ogg`, `.opus`, `.zst`, `.xz`, `.7z`, `.rar`, `.webp` (lossy), `.avif`, `.heic`. On **68.80 MB real video & audio (4C)**: **`0.10–0.11s` pack / `0.06–0.08s` open** (**31–35× faster pack** than 7-Zip Ultra `3.49s` & RAR Max `3.38s`, **4–12× faster open**), while fake-extension compressible files still compress normally.
- **Unpack & Core Speedups (`native29.cpp`, `main.rs`, `peb2.rs`):** Branchless 64-bit MTF updates for ranks `1..15`, fused `r12` histogram pass eliminating a full memory scan in `bwt_decode_chains`, 16-chain BWT from `256 KiB+`, universal `may_skip_raw_history` for `mode=16/17` (`history_ns` → `0 ms`, `-64 MB` unpack RAM), 6-thread parallel tiny-file writer (`2,500` tiny files open `0.53–0.60s`), `PEB2` threshold lowered to `1 MiB` (`-256 KB` on `3.98 MB` DLLs), and `6 MiB` L3-friendly BWT blocks in Balanced mode (`111/111` unit tests PASS).

## v0.9.6-beta (2026-12-27) — Core Engine Breakthroughs (`AMF3`, 2nd-Order Linear Predictor & Fast Unpack)
- **Group-Level Cryptographic Manifest (`AMF3`):** Eliminates per-file 32-byte hash overhead on solid tiny-file groups (`8+` files) while cryptographically verifying every byte of every group with 256-bit SHA-256 (plus strict head/member structural validation and 1-bit corruption rejection). On **2,500 tiny files**, archive size dropped from `70 KB` → **`8 KB` (`0.008 MB`)** — **2.5× smaller than 7-Zip Ultra (`20 KB`)** and **24× smaller than RAR Max (`194 KB`)**, while unpacking faster than both (`1.58–3.08s` vs `5.45s` / `4.18s`).
- **2nd-Order Linear Delta Predictor (`STR1 op=3`):** Automatically detects smooth numeric ramps and curves in scientific float/int arrays, medical CT scans, camera RAW, 24-bit audio, and 3D vertex buffers:
  - **6 Specialist Formats (`24.00 MB`: `.dcm`, `.exr`, `.psd`, `.dng`, `.parquet`, `.uasset`, 4C):** Asym Balanced **`1.736 MB | 0.46s | 0.13s`** & Asym Max **`1.633 MB | 1.16s | 0.24s`** (beating BOTH 7-Zip Ultra `6.622 MB | 4.54s | 0.29s` and RAR Max `1.978 MB | 0.66s | 0.18s` on size, pack speed, AND unpack speed).
  - **Reproducible Open Mixed Benchmark (`25.01 MB`, 4C):** Asym Balanced shrank `-893 KB` (`6.333 → 5.440 MB | 0.47s | 0.15s`) and Asym Max reached **`5.167 MB`**, beating BOTH 7-Zip Ultra (`8.802 MB | 3.76s | 0.37s`) and RAR Max (`6.674 MB | 0.82s | 0.20s`).
- **Native SIMD Unpack Speedups (`native29.cpp`):** Pointer-decrement BWT multi-chain decoding, unrolled MTF ranks `1..15` avoiding libc `memmove`, 8-byte `u64` run-fill in `r12_unpack_core`, and MSVC `_M_ARM64` NEON vectorization.

## v0.9.5-beta (2026-12-27) — Core Engine Upgrades (`AMF2` & New Specialist Formats)
- **Compressed & Hash-Deduped Manifest (`AMF2`):** Automatically compresses archive manifests and deduplicates SHA-256 digests on 64+ file archives (massive size reduction on 10,000+ small-file collections like `node_modules` and game asset trees, 100% backward-compatible with `AMF1`).
- **Expanded Specialist Format Support:** Enabled automatic byte-plane/delta/XOR routing (`STR1`, 64 KiB+ threshold) on Apache Parquet (`.parquet`), OpenEXR HDR (`.exr`), DICOM 16-bit medical scans (`.dcm`), Photoshop (`.psd`), and Unreal/Unity game assets (`.uasset`/`.assets`), plus TIFF-based RAW camera support (`.dng`/`.cr2`/`.nef`/`.arw`) and expanded solid small-file grouping.

## v0.9.4-beta (2026-12-27) — Self-Extracting Archives (SFX), Comments, Lock & Batch Convert
- **Self-Extracting Archive (`.exe` SFX):** Create standalone native Windows `.exe` archives (`AsymSfxStub.exe`) that extract with a modern dark/light Win11 UI and 100% SHA-256 verification on any PC without Asym installed (supports AES-256-GCM passwords and silent CLI mode `-y -o"..."`).
- **Archive Comments & Archive Lock (`ASYM1`):** Embed/edit notes inside `.ayz` archives with a collapsible WinRAR-style right-side Comment Panel (`Alt+M`) and permanent read-only Archive Lock (`Alt+L`) that prevents any accidental modification or deletion.
- **Batch Convert & Safe PC Shutdown:** Convert multiple `.zip`/`.rar`/`.7z`/`.tar.gz` archives or an entire folder to `.ayz` in one pass with total savings report; optional cancelable 15-second PC shutdown countdown after long Pack, Extract, or Batch Convert tasks.

## v0.9.3-beta (2026-12-27) — Reed-Solomon Recovery Record (`ASYR1`) & Archive Repair
- **Pure-Rust GF(256) Reed-Solomon Recovery Record (`--recovery 3|5|10`):** Interleaved Cauchy parity stripes with per-sector & per-parity integrity tags, duplicated headers, and full 256-bit SHA-256 verification — repairs multi-kilobyte contiguous burst damage AND scattered bit flips on both plain and AES-256-GCM encrypted `.ayz` archives (`asym repair` / `Alt+R`).
- **5/5 Multi-Platform Green CI:** Added MSVC ARM64 compatibility in `native29.cpp`; all 5 GitHub Actions targets (**Windows x64, Windows ARM64 NEON, macOS Apple Silicon ARM64, Linux x64, Linux ARM64 NEON**) build and pass tests automatically.

## v0.9.2-beta (2026-12-27) — Asym Archiver Rebrand & Live WinRAR-Style UX
- **Official Product Name:** Standardized branding to **Asym Archiver** across Windows app, Setup wizard, Explorer context menu, Linux desktop app, and docs.
- **Instant Live Progress & ETA:** Added real-time `scan`, `hash`, `pack`, and `unpack` progress events with active filenames and estimated time remaining in the WinRAR-style compact mini progress window (eliminating startup delay perception on large folders).
- **UI Polish:** Added column header sort direction indicators (`▲` / `▼`), flat dark/light dropdown menus, duplicate-free cascading Explorer submenus (`Asym Archiver ▸`), and a discreet `♥ Donate` (`♥ Destekle`) menu option beside `Help`.

## v0.9.1-beta (2026-12-27) — Initial Public Release Candidate
- **Independent Lossless Compression Core (`.ayz`):**
  - Built from scratch in Rust + C++17 SIMD (`AVX2`/`SSE2` + `ARM64 NEON`) with zero third-party compression libraries.
  - Format-aware lossless filters for executables (`PE` x64/x86-32, `ELF64` x64/ARM64), extension-free structured binary/float/24-bit WAV (`STR1`), PDF streams (`PDF2`), 3D models (`GLB2`), WebAssembly (`WSM1`), SQLite (`SDB1`), CJK font collections (`TTC2`), icons (`ICO2`), ZIP/OOXML/APK (`ZPD3`), GZIP (`GZR1`), Chromium `.pak` (`CPK1`), and content deduplication (`DUP0`).
  - Authenticated streaming **AES-256-GCM + PBKDF2-HMAC-SHA256** (`ASYE1`) encrypting both filenames and payload, cross-verified bit-for-bit across Windows CNG and portable pure-Rust Linux/ARM64.
  - Automatic low-RAM protection (`--mem-limit`) and full security/fuzz hardening (39/39 tests PASS).
- **Native Windows 11 Desktop App (`Asym.exe`) & Zero-UAC Setup Installer (`Asym-Setup.exe`):**
  - Automatic Windows Light/Dark theme & System Language (English / Turkish) detection on first launch.
  - Classic WinRAR / 7-Zip file & archive manager with F9 Dual-Pane, flat dark/light context-aware right-click menus, rubber-band marquee multi-select, drag-out extraction, selective extract, in-place `.ayz`/`.zip` archive editing, split volumes (`.001`), live benchmark, and WinRAR-style extension picker during setup (all checked by default).
- **Linux & ARM64 Support:**
  - Native Linux x64 & Linux ARM64 (NEON) CLI binaries + dark-mode Linux desktop GUI (`linux-app/asym_gui.py`) and one-command user installer (`linux-app/install-linux.sh`).
