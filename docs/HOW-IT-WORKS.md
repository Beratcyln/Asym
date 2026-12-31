# How Asym Archiver works

Asym is a lossless file archiver. The desktop app passes source paths and options to a Rust CLI, which writes an Asym archive (`.ayz`). The engine builds a manifest of the file tree and chooses how to encode each payload. A successful extraction reconstructs the original file bytes, including the original encoding of supported compressed inputs.

```mermaid
flowchart TD
    A["Files and directories"] --> M["Enumerate entries and record SHA-256 in the manifest"]
    M --> D{"Eligible duplicate payload?"}
    D -->|Yes| REF["Dedup reference to an earlier payload"]
    D -->|No| R{"Format-aware routing"}
    R --> PE["PE / ELF executable transforms"]
    R --> ZIP["ZIP / Deflate reconstruction"]
    R --> WAV["WAV sample transforms"]
    R --> STR["Float / mesh stride transforms"]
    R --> IMG["PNG / JPEG recompression"]
    R --> FONT["Font table transforms"]
    R --> GEN["Generic compression or store"]
    GEN --> SOLID["Group eligible files into solid blocks"]
    SOLID --> WORK["Encode independent blocks in parallel"]
    PE & ZIP & WAV & STR & IMG & FONT --> WORK
    REF & WORK --> CORE["Archive manifest and encoded blocks"]
    CORE --> ENC{"Password set?"}
    ENC -->|Yes| AES["Wrap archive stream in AES-256-GCM"]
    ENC -->|No| REC{"Recovery enabled?"}
    AES --> REC
    REC -->|Yes| RS["Append pure-Rust Reed-Solomon recovery record"]
    REC -->|No| OUT["Asym archive"]
    RS --> OUT
    OUT --> READ["Repair if needed, then authenticate and decrypt if encrypted"]
    READ --> DECODE["Decode blocks, resolve references and reverse transforms"]
    DECODE --> CHECK["Verify reconstructed files or groups against SHA-256"]
```

## Routing and solid blocks

Routes use file structure or patterns in the bytes to expose redundancy. PE and ELF routes can normalize branch operands or separate executable sections. Supported ZIP and Deflate streams can be split into content and the information needed to rebuild the original stream. WAV and fixed-stride numeric data can benefit from separating byte lanes and predicting values across samples or records. PNG and JPEG routes handle supported image streams, and font routes separate tables with different byte patterns. Unsupported inputs can fall back to generic compression or storage.

Eligible identical whole files can share one encoded payload. Solid blocks let eligible small files share compression history, while independent blocks give workers units to encode or decode in parallel. Extracting a single member of a solid block can require decoding bytes that belong to its neighbors.

## Verification, encryption and repair

The manifest records SHA-256 digests for files or groups. Extraction and archive testing compare decoded bytes with those digests. Password protection uses an AES-256-GCM wrapper around the core archive stream, including the manifest and filenames. The optional Reed-Solomon recovery record is appended after encryption when both options are enabled, so repair can operate on the stored bytes before decryption. The parity takes extra space and can reconstruct damaged data within the correction capacity of each protected group.

## Trade-offs

- **Memory.** Parallel workers may hold input, transformed data, compressed output and codec state at the same time. More workers and larger solid blocks can raise peak RAM. Startup scans and format detection also cost time, especially on large trees of small files.
- **Format maturity.** Asym uses its own container and route encodings. Long-term access depends on a compatible Asym decoder. 7-Zip wins when readers already have a 7z-compatible tool. Its solid LZMA2 mode is also a good baseline for collections with long-range repetition. [7z format](https://www.7-zip.org/7z.html)
- **Streaming.** zstd is a better fit when low latency and a bounded streaming working set matter more than testing format-specific routes. Pairing it with tar provides a general file-tree baseline. [Zstandard](https://github.com/meta/zstd)
- **Ratio on specific corpora.** Furl reports small archives on several public corpora with its Ultra preset, at the cost of higher decode time on some workloads. That makes it worth measuring when archive size dominates. Which tool wins on an Asym workload depends on input, settings and hardware. Compare size, pack and unpack time, peak memory, and byte-for-byte extraction on the same inputs. [Furl benchmarks](https://github.com/rockenrooster/Furl/blob/main/docs/BENCHMARKS.md)
