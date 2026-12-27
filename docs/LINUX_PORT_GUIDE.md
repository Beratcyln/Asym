# Asym — Linux & ARM64 Build & Usage Guide

Asym's compression engine is written in pure standard-library Rust + a self-contained C++17 SIMD core (`native29.cpp` with x86 SSE2/AVX2 and ARM64 NEON SIMD), with **zero third-party crates** and **zero external compression libraries**.

## Ready-to-Run Cross-Compiled Targets
All binaries embed their matching native SIMD core library (`native29.dll` / `libnative29.so`) as a standalone single executable:
- **Windows x86_64:** `bin/asym-t10-opt.exe` (`dist/Asym-v0.9-beta-Win64/asym-cli.exe`)
- **Windows ARM64 (Snapdragon / Surface):** `bin/asym-cli-win-arm64.exe` + `bin/native29-win-arm64.dll` (ARM64 NEON)
- **Linux x86_64 (glibc 2.28+, Ubuntu/Debian/Fedora/Arch):** `bin/asym-cli-linux-x64` + `bin/libnative29-linux-x64.so`
- **Linux ARM64 (Raspberry Pi 4/5, Graviton, Ampere, Android/Termux):** `bin/asym-cli-linux-arm64` + `bin/libnative29-linux-arm64.so` (ARM64 NEON)

## Linux Desktop App (`linux-app/`)
A native dark-mode Linux desktop archiver matching Asym Windows (WinRAR/7-Zip file & archive manager layout, zero pip dependencies — uses Python 3 + `tkinter`/`ttk`):

```bash
# One-command user-level install (no sudo required):
bash linux-app/install-linux.sh

# Launch GUI or CLI:
asym
asym-cli pack archive.ayz ./myfolder --preset balanced
```

## Full Cross-Platform Compatibility
1. **SHA-256 (`src/asym-t10-opt/sha.rs`):** Pure-Rust FIPS 180-4 SHA-256 on Linux/macOS, hardware CNG on Windows.
2. **AES-256-GCM + PBKDF2-HMAC-SHA256 (`src/asym-t10-opt/crypto.rs`):** Pure-Rust portable implementation on Linux/ARM64 bit-for-bit verified against Windows CNG (`ASYE1` encrypted `.ayz` archives open seamlessly across Windows and Linux!).
3. **ARM64 ELF64 Transform (`src/asym-t10-opt/elf_route.rs`):** Bijective `B`/`BL`/`ADRP` branch & page normalization for both x86_64 (`EM_X86_64`) and ARM64 (`EM_AARCH64`) Linux/Android `.so` binaries.
4. **ARM64 NEON SIMD (`src/native29/native29.cpp`):** Hardware NEON vectorized MTF rank updates on AArch64.

## Building from Source on Linux
```bash
bash src/native29/build-linux.sh
rustc --edition 2021 -C opt-level=3 -C codegen-units=8 -C strip=symbols -o bin/asym-cli src/asym-t10-opt/main.rs
```
