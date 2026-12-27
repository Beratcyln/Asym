// SDB1: 100% original lossless SQLite3 parallel container for mode=17.
// Uses fast parallel BWT (mode=2) on text-heavy databases (e.g. logs/JSON/chat DBs)
// and parallel multi-group match9 DP (mode=1 chained, mode=3 independent group start)
// on large numeric/binary databases so all CPU cores stay busy on both pack and unpack.
use crate::codec::Codec;
use crate::image;
use crate::match9;
use std::sync::atomic::{AtomicUsize, Ordering};

type R<T> = Result<T, String>;
pub const MAGIC: &[u8; 4] = b"SDB1";
const MAX_SDB: usize = 256 << 20;

pub fn is_sqlite_header(b: &[u8]) -> bool {
    b.len() >= 100 && &b[..16] == b"SQLite format 3\0"
}

fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn is_text_heavy_db(d: &[u8]) -> bool {
    let wins = 8usize;
    let wlen = 4096usize.min(d.len() / wins.max(1));
    if wlen < 256 {
        return false;
    }
    let step = (d.len() - wlen) / wins.max(1);
    let mut pr = 0usize;
    let mut tot = 0usize;
    for wi in 0..wins {
        let off = wi * step;
        for &b in &d[off..off + wlen] {
            if (32..=126).contains(&b) || b == 9 || b == 10 || b == 13 {
                pr += 1;
            }
            tot += 1;
        }
    }
    pr * 100 >= tot * 60
}

pub fn pack_sdb1(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < (4 << 20) || d.len() > MAX_SDB || !is_sqlite_header(d) {
        return None;
    }
    let fast = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let use_dp = std::env::var_os("ASYM_PEB2_NODP").is_none();
    let text_heavy = fast && is_text_heavy_db(d);
    let low_mem = std::env::var_os("ASYM_LOW_MEM").is_some();

    let mut blks_out: Vec<(usize, u8, Vec<u8>)> = Vec::new();
    if text_heavy {
        // Text/JSON/log SQLite DB: parallel <=16 MiB BWT crushes LZ in both size and speed!
        let nb = d.len().div_ceil(16 << 20);
        let mut ranges = Vec::with_capacity(nb);
        let mut off = 0usize;
        for bi in 0..nb {
            let rem = d.len() - off;
            let left = nb - bi;
            let ch = if left == 1 { rem } else { (rem + left - 1) / left };
            ranges.push((off, ch));
            off += ch;
        }
        let next_i = AtomicUsize::new(0);
        let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
            (0..nb).map(|_| std::sync::Mutex::new(None)).collect();
        let nthreads = workers.max(1).min(nb);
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
                        let (st, len) = rref[idx];
                        let sl = &d[st..st + len];
                        let enc = if fast {
                            lean.pack_r12(sl)
                        } else {
                            lean.pack(full, sl, strong, gate)
                        };
                        let item = match enc {
                            Ok(v) if v.len() < len => (2u8, v),
                            _ => (0u8, sl.to_vec()),
                        };
                        *oref[idx].lock().unwrap() = Some(item);
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
        for (idx, &(_, len)) in ranges.iter().enumerate() {
            let (m, bytes) = res[idx].lock().unwrap().take()?;
            blks_out.push((len, m, bytes));
        }
    } else {
        // Numeric/relational SQLite DB: in Balanced split into parallel independent groups so 2-4 cores pack concurrently!
        // In Max keep 1 full continuous window (up to 64 MiB) for maximum compression ratio.
        let ng = if fast && !low_mem && workers >= 2 && d.len() >= (16 << 20) {
            workers.min((d.len() / (8 << 20)).max(2)).min(4)
        } else {
            d.len().div_ceil(64 << 20).max(1)
        };
        let mut granges: Vec<(usize, usize)> = Vec::with_capacity(ng);
        let mut off = 0usize;
        for gi in 0..ng {
            let rem = d.len() - off;
            let left = ng - gi;
            let ch = if left == 1 { rem } else { (rem + left - 1) / left };
            granges.push((off, ch));
            off += ch;
        }
        let hc = if fast { 2usize } else { 14usize };
        let block_size = 16 << 20;
        let next_g = AtomicUsize::new(0);
        let gres: Vec<std::sync::Mutex<Vec<(usize, u8, Vec<u8>)>>> =
            (0..ng).map(|_| std::sync::Mutex::new(Vec::new())).collect();
        let nthreads = if low_mem { 1 } else { workers.max(1).min(ng) };
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nthreads);
            for _ in 0..nthreads {
                let gr = &granges;
                let out_ref = &gres;
                let nxt = &next_g;
                hs.push(sc.spawn(move || {
                    loop {
                        let gi = nxt.fetch_add(1, Ordering::Relaxed);
                        if gi >= gr.len() {
                            break;
                        }
                        let (gst, glen) = gr[gi];
                        let gslice = &d[gst..gst + glen];
                        let chain = match9::encode_group_chain_dp(gslice, block_size, hc, 135, use_dp, |b| {
                            lean.pack(full, b, strong, gate).ok()
                        });
                        let mut local = Vec::with_capacity(chain.len());
                        let mut boff = 0usize;
                        for (bi, (blen, lzm)) in chain.into_iter().enumerate() {
                            let bslice = &gslice[boff..boff + blen];
                            boff += blen;
                            let mut best_m = 0u8;
                            let mut best = bslice.to_vec();
                            if let Some(v) = lzm {
                                if v.len() < best.len() {
                                    // mode=3 starts a fresh independent history group (0 history); mode=1 chains onto prior group blocks
                                    best_m = if bi == 0 { 3 } else { 1 };
                                    best = v;
                                }
                            }
                            if !fast && blen <= (16 << 20) && glen <= (16 << 20) {
                                if let Ok(nv) = lean.pack(full, bslice, strong, gate) {
                                    if nv.len() < best.len() {
                                        best_m = 2;
                                        best = nv;
                                    }
                                }
                            }
                            local.push((blen, best_m, best));
                        }
                        *out_ref[gi].lock().unwrap() = local;
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
        for gi in 0..ng {
            blks_out.extend(gres[gi].lock().unwrap().drain(..));
        }
    }

    let mut out = Vec::with_capacity(d.len() / 3);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.extend_from_slice(&(blks_out.len() as u16).to_le_bytes());
    for (blen, mode, bytes) in blks_out {
        out.extend_from_slice(&(blen as u32).to_le_bytes());
        out.push(mode);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

enum ReadyS {
    Raw(usize),
    Bytes(Vec<u8>),
    Prepared(match9::PreparedMatch),
}

pub fn unpack_sdb1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 14 || &b[..4] != MAGIC || expected < (4 << 20) || expected > MAX_SDB {
        return Err("SDB1 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("SDB1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("SDB1 crc")? as u32;
    let nb = u16::from_le_bytes(b[12..14].try_into().unwrap()) as usize;
    if nb == 0 || nb > 64 {
        return Err("SDB1 nb".into());
    }
    let mut pos = 14usize;
    let mut specs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nb);
    let mut sum = 0usize;
    for _ in 0..nb {
        if pos + 9 > b.len() {
            return Err("SDB1 bhdr trunc".into());
        }
        let rl = u32le(b, pos).ok_or("SDB1 rl")?;
        let m = b[pos + 4];
        let cl = u32le(b, pos + 5).ok_or("SDB1 cl")?;
        pos += 9;
        if rl > (16 << 20) || pos + cl > b.len() || m > 3 {
            return Err("SDB1 blk bounds".into());
        }
        specs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
        sum += rl;
    }
    if pos != b.len() || sum != expected {
        return Err("SDB1 trailing".into());
    }

    let ready: Vec<std::sync::Mutex<Option<ReadyS>>> =
        (0..nb).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = AtomicUsize::new(0);
    let nthreads = workers.max(1).min(nb);

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let sref = &specs;
            let rref = &ready;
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
                    let res: R<ReadyS> = match m {
                        0 => {
                            if comp.len() == rl {
                                Ok(ReadyS::Raw(idx))
                            } else {
                                Err("SDB1 raw len".into())
                            }
                        }
                        1 => {
                            if idx == 0 {
                                match9::decode_fast_with(comp, rl, &[], |c, k| lean.decode(c, k))
                                    .map(ReadyS::Bytes)
                            } else {
                                match9::prepare_with(comp, rl, |c, k| lean.decode(c, k))
                                    .map(ReadyS::Prepared)
                            }
                        }
                        2 => lean.decode(comp, rl).map(ReadyS::Bytes),
                        3 => match9::decode_fast_with(comp, rl, &[], |c, k| lean.decode(c, k))
                            .map(ReadyS::Bytes),
                        _ => Err("SDB1 mode".into()),
                    };
                    match res {
                        Ok(item) => {
                            *rref[idx].lock().unwrap() = Some(item);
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
    let mut group_start = 0usize;
    for (idx, &(_, m, comp)) in specs.iter().enumerate() {
        let item = ready[idx].lock().unwrap().take().ok_or("SDB1 missing blk")?;
        if m == 3 {
            group_start = out.len();
        }
        match item {
            ReadyS::Raw(_) => out.extend_from_slice(comp),
            ReadyS::Bytes(v) => out.extend_from_slice(&v),
            ReadyS::Prepared(pm) => {
                let dec = match9::finish_prepared(pm, &out[group_start..])?;
                out.extend_from_slice(&dec);
            }
        }
    }
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("SDB1 CRC mismatch".into());
    }
    Ok(out)
}
