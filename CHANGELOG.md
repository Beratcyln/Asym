# Changelog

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
