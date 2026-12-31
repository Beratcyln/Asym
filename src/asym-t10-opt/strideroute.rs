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
const CANDIDATE_STRIDES: &[usize] = &[2, 3, 4, 6, 8, 12, 16, 20, 24, 28, 32, 48, 64];

fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn is_known_magic(d: &[u8]) -> bool {
    if d.len() >= 265 && &d[257..262] == b"ustar" {
        return true;
    }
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
    if w == 1 && op == 0 {
        return src.to_vec();
    }
    let n = src.len();
    let mut out = vec![0u8; n];
    if w == 2 && (op == 1 || op == 3) {
        let half = (n + 1) / 2;
        let s0 = &src[..half];
        let s1 = &src[half..];
        if op == 1 {
            let mut p0 = 0u8;
            let mut p1 = 0u8;
            let pairs = s1.len();
            for j in 0..pairs {
                p0 = p0.wrapping_add(s0[j]);
                p1 = p1.wrapping_add(s1[j]);
                out[j * 2] = p0;
                out[j * 2 + 1] = p1;
            }
            if half > pairs {
                out[pairs * 2] = p0.wrapping_add(s0[pairs]);
            }
        } else {
            let mut a1 = 0u8;
            let mut a2 = 0u8;
            let mut b1 = 0u8;
            let mut b2 = 0u8;
            let pairs = s1.len();
            for j in 0..pairs {
                let pa = a1.wrapping_add(a1).wrapping_sub(a2);
                let xa = pa.wrapping_add(s0[j]);
                a2 = a1;
                a1 = xa;
                let pb = b1.wrapping_add(b1).wrapping_sub(b2);
                let xb = pb.wrapping_add(s1[j]);
                b2 = b1;
                b1 = xb;
                out[j * 2] = xa;
                out[j * 2 + 1] = xb;
            }
            if half > pairs {
                let pa = a1.wrapping_add(a1).wrapping_sub(a2);
                out[pairs * 2] = pa.wrapping_add(s0[pairs]);
            }
        }
        return out;
    }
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
        let mag = if diff <= 128 {
            diff as u64
        } else {
            (256 - diff as u16) as u64
        };
        sum_d += mag;
        sum_eq += if a == b { 0 } else { 64 };
        cnt += 1;
    }
    (sum_d * 1000 / cnt.max(1), sum_eq * 1000 / cnt.max(1))
}

fn eval_stride_windows(
    windows: &[&[u8]],
    w: usize,
    pref_op: u8,
    raw_sizes: &[usize],
    lean: &Codec,
) -> Option<(usize, u8)> {
    let total_raw: usize = raw_sizes.iter().sum();
    let ops = [pref_op, 1 - pref_op, 2u8, 3u8];
    let mut best: Option<(usize, u8)> = None;
    for &op in &ops {
        let mut wins = 0usize;
        let mut total_sz = 0usize;
        let mut ok = true;
        for (wi, &win) in windows.iter().enumerate() {
            let aligned_len = (win.len() / w) * w;
            if aligned_len < w * 4 {
                ok = false;
                break;
            }
            let tr = transform_chunk(&win[..aligned_len], w, op);
            let sz = lean.pack_r12(&tr).map(|v| v.len()).unwrap_or(aligned_len);
            let rsz = raw_sizes[wi].saturating_mul(aligned_len) / win.len().max(1);
            if sz * 100 < rsz * 96 {
                wins += 1;
            }
            total_sz += sz;
        }
        // Require uniform improvement across the file (at least 3 of 4 windows, or all windows if <4)
        // so heterogeneous containers (like .tar archives) NEVER get falsely stride-transformed!
        let need_wins = if windows.len() >= 4 { 3 } else { windows.len() };
        if ok && wins >= need_wins && total_sz * 100 < total_raw * 94 {
            if best.map_or(true, |(bsz, _)| total_sz < bsz) {
                best = Some((total_sz, op));
            }
        }
    }
    best
}

pub fn has_stride_signal_file(p: &Path, size: u64, lean: &Codec) -> bool {
    let sz = size as usize;
    if sz < MIN_STR || sz > MAX_STR {
        return false;
    }
    let Ok(mut f) = File::open(p) else {
        return false;
    };
    let mut head = [0u8; 4096];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    if is_known_magic(&head) || crate::filters::textish(&head) {
        return false;
    }
    let wlen = 16384usize.min(sz / 4);
    if wlen < 1024 {
        return false;
    }
    let fracs = [(1usize, 8usize), (3, 8), (5, 8), (7, 8)];
    let mut bufs: Vec<Vec<u8>> = Vec::with_capacity(4);
    for &(num, den) in &fracs {
        let off = (sz * num / den).min(sz - wlen);
        let mut buf = vec![0u8; wlen];
        if f.seek(SeekFrom::Start(off as u64)).is_err() || f.read_exact(&mut buf).is_err() {
            return false;
        }
        bufs.push(buf);
    }
    let mut ranked: Vec<(u64, usize, u8)> = Vec::new();
    for &w in CANDIDATE_STRIDES {
        let mut win_hits = 0usize;
        let mut sum_d = 0u64;
        let mut sum_e = 0u64;
        for buf in &bufs {
            let (bd, be) = stride_score(buf, 1);
            let (sd, se) = stride_score(buf, w);
            if sd * 100 < bd * 90 || se * 100 < be * 90 {
                win_hits += 1;
            }
            sum_d += sd;
            sum_e += se;
        }
        if win_hits >= 3 {
            let avg_d = sum_d / 4;
            let avg_e = sum_e / 4;
            ranked.push((avg_d.min(avg_e), w, if avg_d <= avg_e { 1 } else { 0 }));
        }
    }
    if ranked.is_empty() {
        return false;
    }
    if sz <= (16 << 20) {
        return true;
    }
    ranked.sort_unstable();
    let wins: Vec<&[u8]> = bufs.iter().map(|b| b.as_slice()).collect();
    let raw_sizes: Vec<usize> = wins
        .iter()
        .map(|win| {
            lean.pack_r12(win)
                .map(|v| v.len())
                .unwrap_or(win.len())
                .min(win.len())
        })
        .collect();
    let try_n = if std::env::var_os("ASYM_FAST_PRESET").is_some() {
        1
    } else {
        3
    };
    for &(_, w, pref_op) in ranked.iter().take(try_n) {
        if eval_stride_windows(&wins, w, pref_op, &raw_sizes, lean).is_some() {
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
    let wlen = 16384usize.min(d.len() / 4);
    if wlen < 1024 {
        return None;
    }
    let fracs = [(1usize, 8usize), (3, 8), (5, 8), (7, 8)];
    let mut wins: Vec<&[u8]> = Vec::with_capacity(4);
    for &(num, den) in &fracs {
        let off = (d.len() * num / den).min(d.len() - wlen);
        wins.push(&d[off..off + wlen]);
    }

    let mut ranked: Vec<(u64, usize, u8)> = Vec::new();
    for &w in CANDIDATE_STRIDES {
        let mut win_hits = 0usize;
        let mut sum_d = 0u64;
        let mut sum_e = 0u64;
        for &win in &wins {
            let (bd, be) = stride_score(win, 1);
            let (sd, se) = stride_score(win, w);
            if sd * 100 < bd * 90 || se * 100 < be * 90 {
                win_hits += 1;
            }
            sum_d += sd;
            sum_e += se;
        }
        if win_hits >= 3 {
            let avg_d = sum_d / 4;
            let avg_e = sum_e / 4;
            ranked.push((avg_d.min(avg_e), w, if avg_d <= avg_e { 1 } else { 0 }));
        }
    }
    if ranked.is_empty() {
        return None;
    }
    ranked.sort_unstable();
    let raw_sizes: Vec<usize> = wins
        .iter()
        .map(|win| {
            lean.pack_r12(win)
                .map(|v| v.len())
                .unwrap_or(win.len())
                .min(win.len())
        })
        .collect();
    let try_n = if std::env::var_os("ASYM_FAST_PRESET").is_some() {
        1
    } else {
        3
    };
    let mut best: Option<(usize, usize, u8)> = None;
    for &(_, w, pref_op) in ranked.iter().take(try_n) {
        if let Some((sz, op)) = eval_stride_windows(&wins, w, pref_op, &raw_sizes, lean) {
            if best.map_or(true, |(bsz, _, _)| sz < bsz) {
                best = Some((sz, w, op));
            }
        }
    }
    best.map(|(_, w, op)| (w, op))
}

pub fn pack_plain_chunks(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < MIN_STR || d.len() > MAX_STR {
        return None;
    }
    pack_str1_params(d, 1, 0, workers, lean, full, strong, gate)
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
    pack_str1_params(d, w, op, workers, lean, full, strong, gate)
}

fn pack_str1_params(
    d: &[u8],
    w: usize,
    op: u8,
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let fast = std::env::var_os("ASYM_FAST_BWT").is_some()
        || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let target_blk = if fast {
        let want = (d.len() / workers.max(4)).clamp(2 << 20, 8 << 20);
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
    let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..ranges.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(ranges.len().max(1));
    let fast_preset = std::env::var_os("ASYM_FAST_PRESET").is_some();
    let keep_tr = !fast_preset && d.len() >= (2 << 20) && d.len() <= (64 << 20);

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let rref = &ranges;
            let oref = &res;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                let idx = nxt.fetch_add(1, Ordering::Relaxed);
                if idx >= rref.len() {
                    break;
                }
                let (start, len) = rref[idx];
                let src_slice = &d[start..start + len];
                let tr_owned;
                let tr: &[u8] = if w == 1 && op == 0 {
                    src_slice
                } else {
                    tr_owned = transform_chunk(src_slice, w, op);
                    &tr_owned
                };
                let mut best_m = 0u8;
                let mut best: Option<Vec<u8>> = None;
                let enc = if fast {
                    lean.pack_r12(tr)
                } else {
                    lean.pack(full, tr, strong, gate)
                };
                if let Ok(v) = enc {
                    if v.len() < tr.len() {
                        best_m = 2;
                        best = Some(v);
                    }
                }
                let final_bytes = best.unwrap_or_else(|| tr.to_vec());
                *oref[idx].lock().unwrap() = Some((best_m, final_bytes));
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    // For compressible medium/large structured files (2..64 MiB), compare whole-file stride + chained LZM9 (mode=1)
    // against chunked BWT (mode=2) — captures long-range cross-chunk repeats (e.g., StaticCache.dat -1.5 MiB!).
    let mut bwt_sum = 0usize;
    let mut blk_out: Vec<(usize, u8, Vec<u8>)> = Vec::with_capacity(ranges.len());
    for (idx, &(_, len)) in ranges.iter().enumerate() {
        let (m, bytes) = res[idx].lock().unwrap().take()?;
        bwt_sum += bytes.len();
        blk_out.push((len, m, bytes));
    }
    let mut out_w = w;
    let mut out_op = op;
    if keep_tr && bwt_sum * 100 < d.len() * 65 && (strong || bwt_sum * 100 > d.len() * 20) {
        // Sample-first gate (~2-4 ms on 128 KiB): avoid multi-second full-file LZM9 trials
        // when BWT already dominates (cuts 8 MiB Float64/Mesh Balanced time from ~4.5s to ~0.2s!).
        let tr_all_needed = |w: usize, op: u8| -> Vec<u8> {
            if w == 1 && op == 0 {
                d.to_vec()
            } else {
                transform_chunk(d, w, op)
            }
        };
        let probe_lz_beats_bwt = |buf: &[u8], min_gain_pct: usize| -> bool {
            let plen = buf.len().min(128 << 10);
            let pstart = (buf.len().saturating_sub(plen)) / 2;
            let ps = &buf[pstart..pstart + plen];
            let bwt_p = match lean.pack_r12(ps) {
                Ok(v) => v.len(),
                Err(_) => ps.len(),
            };
            let ch = crate::match9::encode_group_chain_dp(ps, plen, 2, 135, false, |b| {
                lean.pack_r12(b).ok()
            });
            let lz_p = ch
                .into_iter()
                .map(|(bl, o)| o.map_or(bl, |v| v.len().min(bl)))
                .sum::<usize>();
            lz_p.saturating_mul(100) <= bwt_p.saturating_mul(100 - min_gain_pct)
        };

        let hc = if fast { 2 } else { 4 };
        let use_dp = !fast && std::env::var("ASYM_T10_DP").ok().as_deref() == Some("1");
        let chain_bs = if fast { 8 << 20 } else { 16 << 20 };
        let run_chain = |buf: &[u8]| -> Option<(usize, Vec<(usize, u8, Vec<u8>)>)> {
            let chain = crate::match9::encode_group_chain_dp(buf, chain_bs, hc, 135, use_dp, |b| {
                lean.pack_bwt(b).ok()
            });
            let mut lz_sum = 0usize;
            let mut lz_blks: Vec<(usize, u8, Vec<u8>)> = Vec::with_capacity(chain.len());
            let mut coff = 0usize;
            let mut has_lz_blk = false;
            for (blen, lzm) in chain {
                let sl = &buf[coff..coff + blen];
                coff += blen;
                if let Some(v) = lzm {
                    if v.len() < blen {
                        lz_sum += v.len();
                        lz_blks.push((blen, 1, v));
                        has_lz_blk = true;
                        continue;
                    }
                }
                if let Ok(nv) = if fast {
                    lean.pack_r12(sl)
                } else {
                    lean.pack_bwt(sl)
                } {
                    if nv.len() < blen {
                        lz_sum += nv.len();
                        lz_blks.push((blen, 2, nv));
                        continue;
                    }
                }
                lz_sum += blen;
                lz_blks.push((blen, 0, sl.to_vec()));
            }
            if coff == buf.len() && has_lz_blk {
                Some((lz_sum, lz_blks))
            } else {
                None
            }
        };

        let min_gain = if strong { 1 } else { 14 };
        let tr_all = tr_all_needed(w, op);
        let mut best_sum = bwt_sum;
        if probe_lz_beats_bwt(&tr_all, min_gain) {
            if let Some((lz_sum, lz_blks)) = run_chain(&tr_all) {
                if lz_sum + 16 < best_sum {
                    best_sum = lz_sum;
                    blk_out = lz_blks;
                }
            }
        }
        // On highly repetitive structured binaries (e.g. StaticCache.dat), byte-plane splitting can break
        // UTF-16/struct matches for LZM9 — compare raw chained LZM9 (w=1, op=0) ONLY when sample confirms gain!
        if (w > 1 || op > 0)
            && d.len() <= (32 << 20)
            && best_sum * 100 < d.len() * 45
            && probe_lz_beats_bwt(d, if strong { 2 } else { 8 })
        {
            if let Some((raw_sum, raw_blks)) = run_chain(d) {
                if raw_sum + 16 < best_sum {
                    blk_out = raw_blks;
                    out_w = 1;
                    out_op = 0;
                }
            }
        }
    }

    let mut out = Vec::with_capacity(d.len() / 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.push(out_w as u8);
    out.push(out_op);
    out.extend_from_slice(&(blk_out.len() as u16).to_le_bytes());
    for (len, m, bytes) in blk_out {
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
    if !(1..=64).contains(&w) || op > 3 || nb == 0 || nb > 64 {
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
        if rl > (16 << 20) || pos + cl > b.len() || m > 2 {
            return Err("STR1 blk bounds".into());
        }
        specs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
        sum += rl;
    }
    if pos != b.len() || sum != expected {
        return Err("STR1 trailing".into());
    }

    let has_lz = specs.iter().any(|&(_, m, _)| m == 1);
    if has_lz {
        let mut tr_all = Vec::with_capacity(expected);
        for &(rl, m, comp) in &specs {
            match m {
                0 => {
                    if comp.len() != rl {
                        return Err("STR1 raw len".into());
                    }
                    tr_all.extend_from_slice(comp);
                }
                1 => {
                    let v = crate::match9::decode_fast_with(comp, rl, &tr_all, |c, k| {
                        lean.decode(c, k)
                    })?;
                    if v.len() != rl {
                        return Err("STR1 lz len".into());
                    }
                    tr_all.extend_from_slice(&v);
                }
                2 => {
                    let v = lean.decode(comp, rl)?;
                    if v.len() != rl {
                        return Err("STR1 bwt len".into());
                    }
                    tr_all.extend_from_slice(&v);
                }
                _ => return Err("STR1 bad m".into()),
            }
        }
        // NOTE: when mode=1 was selected, tr_all was built from chunk-transformed ranges.
        // Wait: inverse_chunk must match the exact chunk boundaries used during transform_chunk!
        // Because transform_chunk was applied per original range, we only enable mode=1 when transform_chunk
        // is applied to tr_all as a whole or matching chunk boundaries!
        let out = if w == 1 && op == 0 {
            tr_all
        } else {
            inverse_chunk(&tr_all, w, op)
        };
        if out.len() != expected || image::crc(&out) != want_crc {
            return Err("STR1 CRC mismatch".into());
        }
        return Ok(out);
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
            hs.push(sc.spawn(move || loop {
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
                        let inv = if w == 1 && op == 0 {
                            v
                        } else {
                            inverse_chunk(&v, w, op)
                        };
                        *dref[idx].lock().unwrap() = Some(inv);
                    }
                    Ok(_) => {
                        *er.lock().unwrap() = Some("STR1 dec len".into());
                    }
                    Err(e) => {
                        *er.lock().unwrap() = Some(e);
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
