// GZR1: 100% original bit-exact lossless RFC 1952 GZIP (.gz / .tar.gz) stream recompressor for mode=17.
// Preserves exact GZIP headers, deflate Huffman tables, tokens, pad bits and trailer, while
// recompressing separated deflate token channels in parallel <=16 MiB native29 BWT chunks.
use crate::codec::Codec;
use crate::image;
use crate::png;
use std::sync::atomic::{AtomicUsize, Ordering};

type R<T> = Result<T, String>;
pub const MAGIC: &[u8; 4] = b"GZR1";
const MAX_GZ: usize = 128 << 20;
const CH: usize = 7; // png raw_deflate channels 2..9

pub fn is_gz_header(b: &[u8]) -> bool {
    b.len() >= 20 && b[0] == 0x1f && b[1] == 0x8b && b[2] == 0x08
}

fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn parse_gz_header(d: &[u8]) -> Option<usize> {
    if !is_gz_header(d) {
        return None;
    }
    let flg = d[3];
    if (flg & 0xe0) != 0 {
        return None;
    }
    let mut p = 10usize;
    if (flg & 0x04) != 0 {
        let xlen = u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?) as usize;
        p = p.checked_add(2 + xlen)?;
    }
    if (flg & 0x08) != 0 {
        while *d.get(p)? != 0 {
            p += 1;
        }
        p += 1;
    }
    if (flg & 0x10) != 0 {
        while *d.get(p)? != 0 {
            p += 1;
        }
        p += 1;
    }
    if (flg & 0x02) != 0 {
        p = p.checked_add(2)?;
    }
    if p + 8 >= d.len() {
        return None;
    }
    Some(p)
}

pub fn pack_gzr1(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 16384 || d.len() > MAX_GZ {
        return None;
    }
    let fast_bwt = std::env::var_os("ASYM_FAST_BWT").is_some() || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let hlen = parse_gz_header(d)?;
    // Skip re-tokenizing already tightly-compressed .gz/.tar.gz in Balanced mode if XFL==2 (gzip -9)
    // and raw deflate saves <2% (avoids 2s pack + 0.8s open overhead for ~0.3% gain).
    if fast_bwt && d.len() >= (2 << 20) && d[8] == 2 {
        return None;
    }
    let body = &d[hlen..d.len() - 8];
    let (s, _raw_out) = png::raw_deflate_tokens_lim(body, 128 << 20, 256 << 20, 256 << 20)?;
    let pad_n = s[1][6];
    let pad_v = s[1][7];

    // Split channels 2..9 into <=16 MiB parallel chunks
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for ci in 0..CH {
        let len = s[ci + 2].len();
        if len == 0 {
            continue;
        }
        let nblk = len.div_ceil(16 << 20);
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = len - off;
            let left = nblk - bi;
            let ch = if left == 1 { rem } else { (rem + left - 1) / left };
            jobs.push((ci, off, ch));
            off += ch;
        }
    }
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| jobs[b].2.cmp(&jobs[a].2));
    let next_i = AtomicUsize::new(0);
    let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..jobs.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let nthreads = workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jref = &jobs;
            let oref = &order;
            let sref = &s;
            let nxt = &next_i;
            let rref = &res;
            hs.push(sc.spawn(move || {
                loop {
                    let oi = nxt.fetch_add(1, Ordering::Relaxed);
                    if oi >= oref.len() {
                        break;
                    }
                    let ji = oref[oi];
                    let (ci, off, len) = jref[ji];
                    let sl = &sref[ci + 2][off..off + len];
                    let mut best_m = 0u8;
                    let mut best = sl.to_vec();
                    let nv_res = if fast_bwt {
                        lean.pack_r12(sl)
                    } else if ci <= 4 {
                        lean.pack_bwt(sl)
                    } else {
                        lean.pack(full, sl, strong, gate)
                    };
                    if let Ok(nv) = nv_res {
                        if nv.len() < best.len() {
                            best_m = 2;
                            best = nv;
                        }
                    }
                    *rref[ji].lock().unwrap() = Some((best_m, best));
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len() * 3 / 4);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.extend_from_slice(&(hlen as u32).to_le_bytes());
    out.extend_from_slice(&d[..hlen]);
    out.extend_from_slice(&d[d.len() - 8..]);
    out.push(pad_n);
    out.push(pad_v);
    for ci in 0..CH {
        out.extend_from_slice(&(s[ci + 2].len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&(jobs.len() as u32).to_le_bytes());
    for (ji, &(ci, off, len)) in jobs.iter().enumerate() {
        let (m, bytes) = res[ji].lock().unwrap().take()?;
        out.push(ci as u8);
        out.extend_from_slice(&(off as u32).to_le_bytes());
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() || (fast_bwt && out.len() * 100 >= d.len() * 98) {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_gzr1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 26 || &b[..4] != MAGIC || expected < 16384 || expected > MAX_GZ {
        return Err("GZR1 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("GZR1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("GZR1 crc")? as u32;
    let hlen = u32le(b, 12).ok_or("GZR1 hlen")?;
    if hlen < 10 || hlen + 8 >= expected || 16 + hlen + 10 + CH * 4 + 4 > b.len() {
        return Err("GZR1 hlen bounds".into());
    }
    let hdr = &b[16..16 + hlen];
    let tail = &b[16 + hlen..16 + hlen + 8];
    let pad_n = b[16 + hlen + 8];
    let pad_v = b[16 + hlen + 9];
    let mut pos = 16 + hlen + 10;
    let mut ch_lens = [0usize; CH];
    let mut ch_sum = 0usize;
    for ci in 0..CH {
        ch_lens[ci] = u32le(b, pos).ok_or("GZR1 chlen")?;
        pos += 4;
        ch_sum = ch_sum.checked_add(ch_lens[ci]).ok_or("GZR1 ch ovf")?;
        if ch_lens[ci] > (128 << 20) || ch_sum > (256 << 20) {
            return Err("GZR1 ch cap".into());
        }
    }
    let nj = u32le(b, pos).ok_or("GZR1 nj")?;
    pos += 4;
    if nj > 2048 {
        return Err("GZR1 nj cap".into());
    }
    let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
    for _ in 0..nj {
        if pos + 14 > b.len() {
            return Err("GZR1 jhdr trunc".into());
        }
        let ci = b[pos] as usize;
        let off = u32le(b, pos + 1).ok_or("GZR1 off")?;
        let rl = u32le(b, pos + 5).ok_or("GZR1 rl")?;
        let m = b[pos + 9];
        let cl = u32le(b, pos + 10).ok_or("GZR1 cl")?;
        pos += 14;
        if ci >= CH || rl > (16 << 20) || off.checked_add(rl).map_or(true, |e| e > ch_lens[ci]) || pos + cl > b.len() || (m != 0 && m != 2) {
            return Err("GZR1 jbounds".into());
        }
        specs.push((ci, off, rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos != b.len() {
        return Err("GZR1 trailing".into());
    }

    let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = AtomicUsize::new(0);
    let nthreads = workers.max(1).min(nj.max(1));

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
                    if idx >= nj {
                        break;
                    }
                    let (_, _, rl, m, comp) = sref[idx];
                    let r = if m == 0 {
                        if comp.len() == rl {
                            Ok(comp.to_vec())
                        } else {
                            Err("GZR1 raw len".into())
                        }
                    } else {
                        lean.decode(comp, rl)
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            *dref[idx].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("GZR1 dec len".into());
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

    let mut chs: [Vec<u8>; CH] = std::array::from_fn(|i| vec![0u8; ch_lens[i]]);
    let mut cov = [0usize; CH];
    for (idx, &(ci, off, rl, _, _)) in specs.iter().enumerate() {
        let v = dec[idx].lock().unwrap().take().ok_or("GZR1 missing chunk")?;
        chs[ci][off..off + rl].copy_from_slice(&v);
        cov[ci] += rl;
    }
    for ci in 0..CH {
        if cov[ci] != ch_lens[ci] {
            return Err("GZR1 channel coverage".into());
        }
    }

    let zpad = [0u8, 0, 0, 0, 0, 0, pad_n, pad_v];
    let refs: [&[u8]; 9] = [
        &[],
        &zpad,
        &chs[0],
        &chs[1],
        &chs[2],
        &chs[3],
        &chs[4],
        &chs[5],
        &chs[6],
    ];
    let body_len = expected - hlen - 8;
    let (body, _) = png::raw_deflate_untoken_lim(&refs, body_len, 256 << 20).ok_or("GZR1 untoken")?;
    if body.len() != body_len {
        return Err("GZR1 body len".into());
    }
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(hdr);
    out.extend_from_slice(&body);
    out.extend_from_slice(tail);
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("GZR1 CRC mismatch".into());
    }
    Ok(out)
}
