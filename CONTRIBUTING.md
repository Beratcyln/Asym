# Contributing to Asym

Thank you for your interest in contributing to **Asym**!

## Core Engineering Rules
1. **100% Lossless:** Every single compression filter and codec route must be bit-exact reversible and verified with SHA-256 on extraction.
2. **Zero External Compression Dependencies:** Do not embed third-party compression libraries (`liblzma`, `zstd`, `zlib`, `brotli`, `unrar`) into the Asym core engine.
3. **Fair, Reproducible Benchmarks:** Any compression or speed claim must be measured against `7-Zip Ultra` and `RAR Max` at identical thread counts (`1C / 2C / 4C / 8C`), reporting: `Engine | Archive MB | Pack s | Open s`, with median of repeated runs and SHA-256 verification.
4. **Corrupt & Malformed Input Testing:** Every new format filter or route must reject truncated, bit-flipped, trailing-garbage, and header-OOM-bomb inputs without panicking.
5. **Extensible Architecture:** The compression core remains intentionally modular and versioned so new specialist filters can plug in without breaking older `.asyc` archives.

## Building From Source
- **Engine (Windows x64, universal `x86-64-v3`):**
  ```powershell
  rustc --edition 2021 -C opt-level=3 -C lto=thin -C codegen-units=1 -C strip=symbols -C target-cpu=x86-64-v3 -o bin\asym-t10-opt.exe src\asym-t10-opt\main.rs
  ```
- **Desktop GUI (Windows, zero external SDKs — uses built-in .NET 4.8 WPF):**
  ```powershell
  .\app\build-gui.ps1
  ```
- **Linux Core Prep:** See [docs/LINUX_PORT_GUIDE.md](docs/LINUX_PORT_GUIDE.md).
