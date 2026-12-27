# Asym Archiver — Roadmap

## Completed (`v0.9.1` – `v0.9.5-beta`)
- Independent Rust + C++17 SIMD (`AVX2`/`SSE2` + `ARM64 NEON`) lossless compression engine (`.ayz`) with zero third-party compression libraries.
- Format-aware lossless filters: PE x64/x86-32 & ELF64 x64/ARM64 (`APEB2`), automatic structured binary/float/audio/HDR/DICOM/Parquet (`STR1`), PDF (`PDF2`), 3D glTF/GLB (`GLB2`), WebAssembly (`WSM1`), SQLite (`SDB1`), CJK font collections (`TTC2`), icons (`ICO2`), ZIP/OOXML/APK (`ZPD3`), GZIP (`GZR1`), Chromium `.pak` (`CPK1`), and content deduplication (`DUP0`).
- Streaming **AES-256-GCM + PBKDF2-HMAC-SHA256** (`ASYE1`) encryption (encrypts filenames and payload; cross-verified between Windows CNG and portable pure-Rust).
- Pure-Rust GF(256) **Reed-Solomon Recovery Record** (`ASYR1`, 3%/5%/10%) & archive repair (`asym repair`).
- Compressed & hash-deduplicated manifests (`AMF2`), archive comments & permanent read-only lock (`ASYM1`).
- Native Windows 11 desktop archiver (`Asym.exe`), Self-Extracting `.exe` SFX (`AsymSfxStub.exe`), zero-UAC Setup wizard, and Linux desktop app (`linux-app/asym_gui.py`).
- 5-platform automated CI builds: Windows x64, Windows ARM64 (NEON), macOS Apple Silicon (ARM64), Linux x64, Linux ARM64 (NEON).

## Upcoming (`v1.0`)
- **Ultra-Compact Tiny-File Manifests (`AMF3`):** Group-level SHA-256 + per-file CRC32 to beat both 7-Zip Ultra and RAR Max on 10,000+ small-file trees while keeping full cryptographic integrity.
- **2D Lossless Image & PNG Filters:** Full 2D Paeth/MED pixel prediction for PNG, PSD, camera RAW (`.dng`), and 16-bit medical scans (`.dcm`).
- **Decompression Speed Optimization:** Vectorized multi-lane inverse BWT and single-pass executable reconstruction to match or exceed RAR Max unpack speed on 1–4 cores.
- **Core Slimming & v1.0 Format Freeze:** Prune legacy experimental R&D paths for a smaller, faster single-file engine (~2.5 MB).
- **Signed Distribution & Native Windows 11 Context Menu:** Open-source code signing (SignPath Foundation), modern Windows 11 top-level Explorer context menu, and `winget` / `Homebrew` packages.
