// Fast pre-compressed media & incompressible container detector.
// Prevents wasting CPU on already-compressed video, audio, and archive streams
// while guaranteeing safety via dispersed Shannon entropy + 32 KiB fast probe.
use crate::codec::Codec;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub fn is_precompressed_container(d: &[u8]) -> bool {
    if d.len() < 32 {
        return false;
    }
    // MP4 / M4V / M4A / MOV / AVIF / HEIC (ISO BMFF 'ftyp')
    if d.get(4..8) == Some(b"ftyp") {
        return true;
    }
    // Bink Video (BIK / KB2 — common in PC/console games)
    if d.starts_with(b"BIK") || d.starts_with(b"KB2") {
        return true;
    }
    // Matroska / WebM (EBML) — NEVER bypass lossless FFV1 video!
    if d.starts_with(b"\x1a\x45\xdf\xa3") {
        let head = &d[..d.len().min(65536)];
        if head.windows(6).any(|w| w == b"V_FFV1") {
            return false;
        }
        return true;
    }
    // FLAC, Ogg/Opus/Vorbis, MP3 (ID3 or frame sync)
    if d.starts_with(b"fLaC")
        || d.starts_with(b"OggS")
        || d.starts_with(b"ID3")
        || (d[0] == 0xFF && (d[1] & 0xE0) == 0xE0 && (d[1] & 0x06) != 0)
    {
        return true;
    }
    // Lossy WebP (RIFF....WEBPVP8 ) and Wwise compressed game audio (.wem: Vorbis 0xFFFF / Opus 0x3041)
    if d.starts_with(b"RIFF") && d.get(8..16) == Some(b"WEBPVP8 ") {
        return true;
    }
    if d.starts_with(b"RIFF")
        && d.get(8..12) == Some(b"WAVE")
        && d.get(12..16) == Some(b"fmt ")
        && matches!(
            d.get(20..22),
            Some([0xff, 0xff] | [0x41, 0x30] | [0x40, 0x30])
        )
    {
        return true;
    }
    // Already-compressed archive containers (7z, RAR, XZ, Zstd, LZ4, BZip2)
    if d.starts_with(b"7z\xbc\xaf\x27\x1c")
        || d.starts_with(b"Rar!\x1a\x07")
        || d.starts_with(b"\xfd7zXZ\x00")
        || d.starts_with(b"\x28\xb5\x2f\xfd")
        || d.starts_with(b"\x04\x22\x4d\x18")
        || d.starts_with(b"BZh")
    {
        return true;
    }
    false
}

fn dispersed_sample(d: &[u8]) -> Vec<u8> {
    let w = 4096usize.min(d.len());
    let count = 8usize.min(d.len() / w.max(1));
    if count <= 1 {
        return d.to_vec();
    }
    let mut out = Vec::with_capacity(w * count);
    for i in 0..count {
        let off = (d.len() - w) * i / (count - 1);
        out.extend_from_slice(&d[off..off + w]);
    }
    out
}

fn shannon_entropy(s: &[u8]) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut hist = [0u32; 256];
    for &b in s {
        hist[b as usize] += 1;
    }
    let n = s.len() as f64;
    let mut ent = 0.0f64;
    for &c in &hist {
        if c > 0 {
            let p = c as f64 / n;
            ent -= p * p.log2();
        }
    }
    ent
}

/// Returns true if this data block is verified incompressible and should be stored raw (`mode=0`)
/// immediately at disk/memory speed instead of running multi-second BWT/LZ/DP trials.
pub fn should_fast_store(d: &[u8], name: &str, lean: &Codec, strong: bool) -> bool {
    if d.len() < 65536 {
        return false;
    }
    // Never bypass JPEG/PNG/GZIP/PDF/PE/ELF/DDS — we have lossless recompressors for those!
    // Bypass ZIP (`PK\x03\x04`) ONLY when ZIP replay is explicitly disabled (Fast preset: ASYM_R_ZIP=0).
    let zip_replay_off = std::env::var("ASYM_R_ZIP").ok().as_deref() == Some("0");
    if d.starts_with(b"\xff\xd8\xff")
        || d.starts_with(b"\x89PNG\r\n\x1a\n")
        || (!zip_replay_off && d.starts_with(b"PK\x03\x04"))
        || d.starts_with(b"\x1f\x8b")
        || d.starts_with(b"%PDF-")
        || d.starts_with(b"MZ")
        || d.starts_with(b"\x7fELF")
        || d.starts_with(b"DDS ")
    {
        return false;
    }
    let ext = name.rsplit('.').next().unwrap_or("");
    let known_media_ext = ext.eq_ignore_ascii_case("mp4")
        || ext.eq_ignore_ascii_case("m4v")
        || ext.eq_ignore_ascii_case("mov")
        || ext.eq_ignore_ascii_case("mkv")
        || ext.eq_ignore_ascii_case("webm")
        || ext.eq_ignore_ascii_case("bk2")
        || ext.eq_ignore_ascii_case("bik")
        || ext.eq_ignore_ascii_case("mp3")
        || ext.eq_ignore_ascii_case("m4a")
        || ext.eq_ignore_ascii_case("aac")
        || ext.eq_ignore_ascii_case("ogg")
        || ext.eq_ignore_ascii_case("opus")
        || ext.eq_ignore_ascii_case("flac")
        || ext.eq_ignore_ascii_case("7z")
        || ext.eq_ignore_ascii_case("rar")
        || ext.eq_ignore_ascii_case("xz")
        || ext.eq_ignore_ascii_case("zst")
        || ext.eq_ignore_ascii_case("lz4")
        || ext.eq_ignore_ascii_case("avif")
        || ext.eq_ignore_ascii_case("heic");

    let known_magic = is_precompressed_container(d);
    if !known_magic && !known_media_ext {
        // For unknown binary blocks (e.g. streaming chunks of large .zip/.cab/.iso/installer .exe):
        // Fast-store only when dispersed entropy + 32 KiB probe prove near-zero compression gain.
        if strong {
            if d.len() < (1 << 20) {
                return false;
            }
        } else if d.len() < 262144 {
            return false;
        }
    }

    let samp = dispersed_sample(d);
    let ent = shannon_entropy(&samp);
    let ent_thresh = if known_magic || known_media_ext {
        if strong {
            7.82
        } else {
            7.60
        }
    } else if strong {
        7.975
    } else {
        7.95
    };
    if ent < ent_thresh {
        return false;
    }

    // Confirm with ultra-fast 32 KiB probe (~0.7 ms): only fast-store if virtually zero compression gain!
    let ratio_thresh = if known_magic || known_media_ext {
        if strong {
            990
        } else {
            972
        }
    } else if strong {
        997
    } else {
        995
    };
    match lean.pack_r12(&samp) {
        Ok(z) => z.len().saturating_mul(1000) >= samp.len().saturating_mul(ratio_thresh),
        Err(_) => true,
    }
}

/// Fast (~0.7 ms) detector for incompressible data slices (e.g. compressed installer overlays inside PEB2 lane 1).
/// Strictly conservative: requires >= 256 KiB, dispersed Shannon entropy >= 7.95, and < 0.7% gain on 32 KiB probe.
pub fn is_incompressible_payload(d: &[u8], lean: &Codec) -> bool {
    if d.len() < 262144 {
        return false;
    }
    let samp = dispersed_sample(d);
    if shannon_entropy(&samp) < 7.95 {
        return false;
    }
    match lean.pack_r12(&samp) {
        Ok(z) => z.len().saturating_mul(1000) >= samp.len().saturating_mul(993),
        Err(_) => true,
    }
}

/// Zero-RAM file probe (~0.5 ms) for large (>= 8 MiB) self-extracting / installer executables whose payload
/// is already compressed (InnoSetup, NSIS, Electron, NVIDIA 7z SFX, etc.). Reads only 8 x 4 KiB via Seek
/// so huge 160–900 MB installers stream directly instead of loading into RAM for multi-minute PEB2 trials.
pub fn is_incompressible_file(path: &Path, size: u64, lean: &Codec) -> bool {
    if size < (8 << 20) {
        return false;
    }
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    const W: usize = 4096;
    const COUNT: usize = 8;
    let mut samp = Vec::with_capacity(W * COUNT);
    let mut buf = [0u8; W];
    // Sample across [10% .. 98%] to skip the small PE stub header at offset 0
    let start = size / 10;
    let end = size.saturating_sub(W as u64);
    if end <= start {
        return false;
    }
    for i in 0..COUNT {
        let off = start + (end - start) * (i as u64) / ((COUNT - 1) as u64);
        if f.seek(SeekFrom::Start(off)).is_err() || f.read_exact(&mut buf).is_err() {
            return false;
        }
        samp.extend_from_slice(&buf);
    }
    if shannon_entropy(&samp) < 7.95 {
        return false;
    }
    match lean.pack_r12(&samp) {
        Ok(z) => z.len().saturating_mul(1000) >= samp.len().saturating_mul(993),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_media_magic_and_excludes_ffv1() {
        let mut mp4 = vec![0u8; 64];
        mp4[4..8].copy_from_slice(b"ftyp");
        assert!(is_precompressed_container(&mp4));

        let mut bk2 = vec![0u8; 64];
        bk2[..4].copy_from_slice(b"KB2n");
        assert!(is_precompressed_container(&bk2));

        let mut mkv_vp9 = vec![0u8; 64];
        mkv_vp9[..4].copy_from_slice(b"\x1a\x45\xdf\xa3");
        assert!(is_precompressed_container(&mkv_vp9));

        let mut mkv_ffv1 = mkv_vp9.clone();
        mkv_ffv1[16..22].copy_from_slice(b"V_FFV1");
        assert!(!is_precompressed_container(&mkv_ffv1));
    }
}
