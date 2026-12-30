# Asym Archiver — Roadmap

## Completed (`v1.0.0`)
- **Independent Core Engine (`.ayz`):** Zero external compression libraries; original Rust + C++17 SIMD (`AVX2`/`SSE2` & `ARM64 NEON`) engine with 3 distinct presets (`Fast`, `Balanced`, `Max`), `116/116` unit tests passing, and `0` compiler warnings.
- **Format-Aware Lossless Filters:**
  - Executables & Libraries: PE x64/x86-32 & ELF64 x64/ARM64 (`APEB2`) + shared cross-executable dictionary.
  - Containers & Packages: Parallel ZIP/JAR/APK/JMOD/APPX/MSIX/OOXML/THMX (`ZPD4` with ZIP64 & embedded media dedup), POSIX/GNU `.tar` (`TAR1`), embedded Zlib streams in `.upk`/`.pak`/`.unity3d` (`ZLB2` with duplicate stream dedup), GZIP (`GZR1`), Chromium `.pak` (`CPK1`), and global file deduplication (`DUP0`).
  - Structured & Specialist Data: Automatic stride/float/audio/HDR/DICOM/Parquet (`STR1` with chained LZ), GPU Block Textures (`DDS1`), 3D glTF/GLB (`GLB2`), PDF (`PDF2`), WebAssembly (`WSM1`), SQLite (`SDB1`), TrueType/CJK Font Collections (`TTC2`), and icons (`ICO2`).
  - Solid Max Engine (`SLD1`): 64 MiB multi-file solid chained pools for fonts, text, tiny files, and general binaries in `--preset max`.
- **Compact Manifests with Per-File Timestamps (`AMF4`):** Instant `<0.5 ms` listing, exact Modified timestamp preservation, and 100% backward compatibility with `.ayz` / `.asyc` (`AMF1`–`AMF4`).
- **Security & Recovery:** Streaming **AES-256-GCM + PBKDF2-HMAC-SHA256** (`ASYE1`, encrypts filenames and payload), pure-Rust GF(256) **Reed-Solomon Recovery Record** (`ASYR1`, 3%–20%) & repair (`asym repair`), archive comments & permanent read-only lock (`ASYM1`), and OS memory-limit enforcement (`--mem-limit`).
- **Cross-Platform Desktop & CI:** Lightweight native Windows 11 app (`Asym.exe`, AnyCPU for x64 & ARM64), Self-Extracting `.exe` SFX (`AsymSfxStub.exe`), zero-UAC Setup wizard, full-parity Linux/macOS GUI (`linux-app/asym_gui.py`), and 5-platform GitHub Actions CI.

## Post-v1.0 Roadmap (`v1.1+`)
- **Signed Releases & Package Managers:** Windows Authenticode code signing (Trusted Signing / OV/EV certificate), plus official `winget`, `Homebrew`, and `AUR` distribution packages.
- **Native Windows 11 Top-Level Context Menu:** Signed MSIX sparse package exposing `Asym Archiver` directly in the modern Windows 11 Explorer menu (without clicking "Show more options").
- **Pure Large Text & Tiny-File Polish:** Further narrow the remaining ~10% gap against 7-Zip Ultra on massive single-stream text/log corpora and speed up extraction of 6,000+ tiny files on NTFS.
- **2D Lossless Image Filters:** Full 2D Paeth/MED pixel prediction for PNG, PSD, camera RAW (`.dng`), and 16-bit medical scans (`.dcm`).
- **Embeddable Streaming SDK / C-ABI:** Clean C/Rust/Python streaming library API for developers and commercial licensees.
