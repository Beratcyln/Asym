// STR1: 100% original, extension-free automatic fixed-stride byte-plane/delta lossless container for mode=17.
// Detects structured binary arrays (telemetry, sensor records, float/int tables, monotonic counters, unknown binary formats)
// in <2 ms via lag-w correlation + real sample compression probe, transforms in parallel <=16 MiB chunks, and verifies CRC32.
use crate::codec::Codec;
use crate::image;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

type R<T> = Result<T, String>;
pub const MAGIC: &[u8; 4] = b"STR1";
const MIN_STR: usize = 64 << 10;
const MAX_STR: usize = 256 << 20;
const CANDIDATE_STRIDES: &[usize] = &[2, 3, 4, 6, 8, 12, 16, 20, 24, 32, 48, 64];

fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn is_known_magic(d: &[u8]) -> bool {
    d.len() >= 16
        && (d.starts_with(b"MZ")
            || d.starts_with(b"\x7fELF")
            || d.starts_with(b"PK\x03\x04")
            || d.starts_with(b"%PDF-")
            || d.starts_with(b"glTF")
            || d.starts_with(b"\0asm\x01\x00\x00\x00")
            || d.starts_with(b"SQLite format 3\0")
            || d.starts_with(b"ttcf")
            || d.starts_with(b"\xff\xd8\xff")
            || d.starts_with(b"\x89PNG\r\n\x1a\n")
            || d.starts_with(b"\x1f\x8b\x08")
            || d.starts_with(b"7z\xbc\xaf\x27\x1c")
            || d.starts_with(b"Rar!\x1a\x07")
            || d.starts_with(b"OggS")
            || d.starts_with(b"fLaC"))
}

fn transform_chunk(src: &[u8], w: usize, op: u8) -> Vec<u8> {
    let n = src.len();
    let mut out = vec![0u8; n];
    let mut pos = 0usize;
    if op == 1 {
        for c in 0..w {
            let mut prev = 0u8;
            let mut i = c;
            while i < n {
                let x = src[i];
                out[pos] = x.wrapping_sub(prev);
                prev = x;
                pos += 1;
                i += w;
            }
        }
    } else if op == 2 {
        for c in 0..w {
            let mut prev = 0u8;
            let mut i = c;
            while i < n {
                let x = src[i];
                out[pos] = x ^ prev;
                prev = x;
                pos += 1;
                i += w;
            }
        }
    } else if op == 3 {
        // 2nd-order linear delta predictor: collapses smooth ramps/curves (16-bit medical/RAW, 24-bit WAV, timestamps, 3D grids)
        for c in 0..w {
            let mut p1 = 0u8;
            let mut p2 = 0u8;
            let mut i = c;
            while i < n {
                let x = src[i];
                let pred = p1.wrapping_add(p1).wrapping_sub(p2);
                out[pos] = x.wrapping_sub(pred);
                p2 = p1;
                p1 = x;
                pos += 1;
                i += w;
            }
        }
    } else {
        for c in 0..w {
            let mut i = c;
            while i < n {
                out[pos] = src[i];
                pos += 1;
                i += w;
            }
        }
    }
    out
}

fn inverse_chunk(src: &[u8], w: usize, op: u8) -> Vec<u8> {
    let n = src.len();
    let mut out = vec![0u8; n];
    let mut pos = 0usize;
    if op == 1 {
        for c in 0..w {
            let mut prev = 0u8;
            let mut i = c;
            while i < n {
                let x = prev.wrapping_add(src[pos]);
                out[i] = x;
                prev = x;
                pos += 1;
                i += w;
            }
        }
    } else if op == 2 {
        for c in 0..w {
            let mut prev = 0u8;
            let mut i = c;
            while i < n {
                let x = prev ^ src[pos];
                out[i] = x;
                prev = x;
                pos += 1;
                i += w;
            }
        }
    } else if op == 3 {
        for c in 0..w {
            let mut p1 = 0u8;
            let mut p2 = 0u8;
            let mut i = c;
            while i < n {
                let pred = p1.wrapping_add(p1).wrapping_sub(p2);
                let x = pred.wrapping_add(src[pos]);
                out[i] = x;
                p2 = p1;
                p1 = x;
                pos += 1;
                i += w;
            }
        }
    } else {
        for c in 0..w {
            let mut i = c;
            while i < n {
                out[i] = src[pos];
                pos += 1;
                i += w;
            }
        }
    }
    out
}

// Fast O(N_sample) score: lower is better (counts absolute small-delta / equality correlation at stride w).
fn stride_score(sample: &[u8], w: usize) -> (u64, u64) {
    let n = sample.len();
    if n <= w * 4 {
        return (u64::MAX, u64::MAX);
    }
    let mut sum_d = 0u64;
    let mut sum_eq = 0u64;
    let mut cnt = 0u64;
    for i in w..n {
        let a = sample[i];
        let b = sample[i - w];
        let diff = a.wrapping_sub(b);
        let mag = if diff <= 128 { diff as u64 } else { (256 - diff as u16) as u64 };
        sum_d += mag;
        sum_eq += if a == b { 0 } else { 64 };
        cnt += 1;
    }
    (sum_d * 1000 / cnt.max(1), sum_eq * 1000 / cnt.max(1))
}

pub fn has_stride_signal_file(p: &Path, size: u64) -> bool {
    let sz = size as usize;
    if sz < MIN_STR || sz > MAX_STR {
        return false;
    }
    let Ok(mut f) = File::open(p) else { return false };
    let mut head = [0u8; 4096];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    if is_known_magic(&head) || crate::filters::textish(&head) {
        return false;
    }
    let wlen = 16384usize.min(sz / 2);
    let a0 = ((sz / 4) / 32) * 32;
    let a1 = ((sz * 3 / 4) / 32) * 32;
    let mut s0 = vec![0u8; wlen];
    let mut s1 = vec![0u8; wlen];
    if f.seek(SeekFrom::Start(a0 as u64)).is_err() || f.read_exact(&mut s0).is_err() {
        return false;
    }
    if a1 + wlen <= sz {
        if f.seek(SeekFrom::Start(a1 as u64)).is_err() || f.read_exact(&mut s1).is_err() {
            return false;
        }
    } else {
        s1.copy_from_slice(&s0);
    }
    let (base_d, base_eq) = stride_score(&s0, 1);
    for &w in CANDIDATE_STRIDES {
        let (sd0, se0) = stride_score(&s0, w);
        let (sd1, se1) = stride_score(&s1, w);
        let sd = (sd0 + sd1) / 2;
        let se = (se0 + se1) / 2;
        if sd * 100 < base_d * 88 || se * 100 < base_eq * 88 {
            return true;
        }
    }
    false
}

fn detect_stride(d: &[u8], lean: &Codec) -> Option<(usize, u8)> {
    if d.len() < MIN_STR || d.len() > MAX_STR || is_known_magic(d) {
        return None;
    }
    // Skip textish files (handled cleanly by text/BWT/TXR1)
    let head = &d[..d.len().min(8192)];
    if crate::filters::textish(head) {
        return None;
    }
    // Take 2 aligned 32 KiB windows (1/4 and 3/4) to detect periodic binary records reliably
    let wlen = 32768usize.min(d.len() / 2);
    let a0 = (d.len() / 4 / 32) * 32;
    let a1 = (d.len() * 3 / 4 / 32) * 32;
    let s0 = &d[a0..a0 + wlen];
    let s1 = &d[a1..(a1 + wlen).min(d.len())];

    let (base_d, base_eq) = stride_score(s0, 1);
    let mut ranked: Vec<(u64, usize, u8)> = Vec::new();
    for &w in CANDIDATE_STRIDES {
        let (sd0, se0) = stride_score(s0, w);
        let (sd1, se1) = stride_score(s1, w);
        let sd = (sd0 + sd1) / 2;
        let se = (se0 + se1) / 2;
        // Require a genuine correlation drop vs lag-1 (or very high byte-plane equality)
        if sd * 100 < base_d * 88 || se * 100 < base_eq * 88 {
            ranked.push((sd.min(se), w, if sd <= se { 1 } else { 0 }));
        }
    }
    if ranked.is_empty() {
        return None;
    }
    ranked.sort_unstable();
    // Build a 64 KiB sample aligned to 960 bytes (divisible by 2,3,4,6,8,12,16,20,24,32,48,64 -> use 1920)
    let slen = (65536 / 1920) * 1920;
    let mut samp = Vec::with_capacity(slen);
    let half = slen / 2;
    samp.extend_from_slice(&d[a0..a0 + half]);
    if a1 + half <= d.len() {
        samp.extend_from_slice(&d[a1..a1 + half]);
    } else {
        samp.extend_from_slice(&d[d.len() - half..]);
    }
    let raw_sz = lean.pack_r12(&samp).map(|v| v.len()).unwrap_or(samp.len()).min(samp.len());
    let mut best: Option<(usize, usize, u8)> = None;
    // Test top 3 candidate strides across transpose (0), 1st-order delta (1), XOR (2), and 2nd-order linear delta (3)
    for &(_, w, pref_op) in ranked.iter().take(3) {
        let ops = [pref_op, 1 - pref_op, 2u8, 3u8];
        for &op in &ops {
            let tr = transform_chunk(&samp, w, op);
            let sz = lean.pack_r12(&tr).map(|v| v.len()).unwrap_or(samp.len());
            if sz * 100 < raw_sz * 94 {
                if best.map_or(true, |(bsz, _, _)| sz < bsz) {
                    best = Some((sz, w, op));
                }
            }
        }
    }
    best.map(|(_, w, op)| (w, op))
}

pub fn pack_str1(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let (w, op) = detect_stride(d, lean)?;
    let fast = std::env::var_os("ASYM_FAST_BWT").is_some() || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let target_blk = if fast {
        let want = (d.len() / workers.max(4)).clamp(2 << 20, 6 << 20);
        (want / w).max(1) * w
    } else {
        ((16 << 20) / w) * w
    };
    let nblk = d.len().div_ceil(target_blk).max(1);
    let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(nblk);
    let mut off = 0usize;
    for bi in 0..nblk {
        let rem = d.len() - off;
        let left = nblk - bi;
        let len = if left == 1 {
            rem
        } else {
            let raw_ch = (rem + left - 1) / left;
            ((raw_ch + w - 1) / w) * w
        }
        .min(rem);
        ranges.push((off, len));
        off += len;
    }

    let next_i = AtomicUsize::new(0);
    let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..ranges.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let nthreads = workers.max(1).min(ranges.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let rref = &ranges;
            let oref = &res;
            let nxt = &next_i;
            hs.push(sc.spawn(move || {
                loop {
                    let idx = nxt.fetch_add(1, Ordering::Relaxed);
                    if idx >= rref.len() {
                        break;
                    }
                    let (start, len) = rref[idx];
                    let tr = transform_chunk(&d[start..start + len], w, op);
                    let mut best_m = 0u8;
                    let mut best = tr;
                    let enc = if fast {
                        lean.pack_r12(&best)
                    } else {
                        lean.pack(full, &best, strong, gate)
                    };
                    if let Ok(v) = enc {
                        if v.len() < best.len() {
                            best_m = 2;
                            best = v;
                        }
                    }
                    *oref[idx].lock().unwrap() = Some((best_m, best));
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len() / 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.push(w as u8);
    out.push(op);
    out.extend_from_slice(&(ranges.len() as u16).to_le_bytes());
    for (idx, &(_, len)) in ranges.iter().enumerate() {
        let (m, bytes) = res[idx].lock().unwrap().take()?;
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_str1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 16 || &b[..4] != MAGIC || expected < MIN_STR || expected > MAX_STR {
        return Err("STR1 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("STR1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("STR1 crc")? as u32;
    let w = b[12] as usize;
    let op = b[13];
    let nb = u16::from_le_bytes(b[14..16].try_into().unwrap()) as usize;
    if !(2..=32).contains(&w) || op > 3 || nb == 0 || nb > 64 {
        return Err("STR1 params".into());
    }
    let mut pos = 16usize;
    let mut specs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nb);
    let mut sum = 0usize;
    for _ in 0..nb {
        if pos + 9 > b.len() {
            return Err("STR1 bhdr trunc".into());
        }
        let rl = u32le(b, pos).ok_or("STR1 rl")?;
        let m = b[pos + 4];
        let cl = u32le(b, pos + 5).ok_or("STR1 cl")?;
        pos += 9;
        if rl > (16 << 20) || pos + cl > b.len() || (m != 0 && m != 2) {
            return Err("STR1 blk bounds".into());
        }
        specs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
        sum += rl;
    }
    if pos != b.len() || sum != expected {
        return Err("STR1 trailing".into());
    }

    let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nb).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = AtomicUsize::new(0);
    let nthreads = workers.max(1).min(nb);

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let sref = &specs;
            let dref = &dec;
            let er = &err_slot;
            let nxt = &next_i;
            hs.push(sc.spawn(move || {
                loop {
                    if er.lock().unwrap().is_some() {
                        break;
                    }
                    let idx = nxt.fetch_add(1, Ordering::Relaxed);
                    if idx >= nb {
                        break;
                    }
                    let (rl, m, comp) = sref[idx];
                    let r = if m == 0 {
                        if comp.len() == rl {
                            Ok(comp.to_vec())
                        } else {
                            Err("STR1 raw len".into())
                        }
                    } else {
                        lean.decode(comp, rl)
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            let inv = inverse_chunk(&v, w, op);
                            *dref[idx].lock().unwrap() = Some(inv);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("STR1 dec len".into());
                        }
                        Err(e) => {
                            *er.lock().unwrap() = Some(e);
                        }
                    }
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });
    if let Some(e) = err_slot.into_inner().unwrap() {
        return Err(e);
    }

    let mut out = Vec::with_capacity(expected);
    for idx in 0..nb {
        let v = dec[idx].lock().unwrap().take().ok_or("STR1 missing blk")?;
        out.extend_from_slice(&v);
    }
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("STR1 CRC mismatch".into());
    }
    Ok(out)
}
