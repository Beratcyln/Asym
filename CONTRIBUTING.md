# Contributing to Asym

Thank you for your interest in contributing to **Asym**!

## Core Engineering Rules
1. **100% Lossless:** Every single compression filter and codec route must be bit-exact reversible and verified with SHA-256 on extraction.
2. **Zero External Compression Dependencies:** Do not embed third-party compression libraries (`liblzma`, `zstd`, `zlib`, `brotli`, `unrar`) into the Asym core engine.
3. **Fair, Reproducible Benchmarks:** Any compression or speed claim must be measured against `7-Zip Ultra` and `RAR5 Max` at identical thread counts (`4C / 8C`), reporting: `Engine | Archive MiB | Pack s | Open s`, with consistent binary `MiB` units and 100% SHA-256 verification.
4. **Corrupt & Malformed Input Testing:** Every new format filter or route must reject truncated, bit-flipped, trailing-garbage, and header-OOM-bomb inputs without panicking.
5. **Extensible Architecture:** The compression core remains intentionally modular and versioned so new specialist filters can plug in without breaking older `.ayz` / `.asyc` archives.

## Building From Source
- **Engine (Windows x64, universal `x86-64-v3`):**
  ```powershell
  g++ -O3 -std=c++17 -march=x86-64-v3 -shared -s src\native29\native29.cpp -o bin\native29.dll -static-libgcc -static-libstdc++
  rustc --edition 2021 -C opt-level=3 -C lto=thin -C strip=symbols -C target-cpu=x86-64-v3 -o bin\asym-cli.exe src\asym-t10-opt\main.rs
  ```
- **Desktop GUI (Windows, zero external SDKs — uses built-in .NET 4.8 WPF):**
  ```powershell
  .\app\build-gui.ps1
  ```
- **Linux Core Prep:** See [docs/LINUX_PORT_GUIDE.md](docs/LINUX_PORT_GUIDE.md).
