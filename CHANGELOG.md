# Changelog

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
