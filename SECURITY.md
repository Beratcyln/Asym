# Security Policy

## Supported Versions
Asym is currently in **v0.9-beta** (active core & desktop app development). Security fixes are applied directly to the latest beta build.

## Cryptographic & Archive Safety Guarantees
- **Integrity:** Every extracted file is verified against its SHA-256 digest before publishing to the destination directory.
- **Encryption (`ASYE1`):** Password-protected `.asyc` archives use authenticated **AES-256-GCM** in 4 MiB streaming chunks with per-chunk unique nonces, full AAD header/order/finality binding, CSPRNG 16-byte salts + 12-byte nonces, and **PBKDF2-HMAC-SHA256** (200,000 iterations). Even filenames and directory structures are encrypted.
- **Path & DoS Hardening:** Strict rejection of Zip-Slip traversal (`../`), drive-prefixed paths, Windows reserved device names (including Unicode superscripts `COM¹`/`LPT²`/`COM³`), trailing dots/spaces, case-insensitive collisions, file/directory conflicts, truncated streams, and header OOM bombs.

## Reporting a Vulnerability
Please report suspected security issues responsibly by opening a private security advisory on GitHub (or emailing the maintainer directly) with:
- A minimal reproducing archive or steps
- Expected vs observed behavior
- Asym version (`asym --version`) and OS version
