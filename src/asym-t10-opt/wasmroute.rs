// WSM1: 100% original lossless WebAssembly (.wasm) section-separated full-window container for mode=17.
// Separates Code section (id=10) from Data/Headers so large >16 MiB .wasm modules compress across their
// full window without 16 MiB chopping or ULZ2 fallback, and unpack in parallel via match9::prepare_with.
use crate::codec::Codec;
use crate::image;
use crate::match9;
use std::sync::atomic::{AtomicUsize, Ordering};

type R<T> = Result<T, String>;
pub const MAGIC: &[u8; 4] = b"WSM1";
const MAX_WASM: usize = 256 << 20;

pub fn is_wasm_header(b: &[u8]) -> bool {
    b.len() >= 16 && &b[..8] == b"\0asm\x01\x00\x00\x00"
}

fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn read_uleb(d: &[u8], p: &mut usize) -> Option<usize> {
    let mut v = 0u64;
    let mut sh = 0u32;
    for _ in 0..5 {
        let b = *d.get(*p)?;
        *p += 1;
        v |= u64::from(b & 0x7f) << sh;
        if (b & 0x80) == 0 {
            return usize::try_from(v).ok();
        }
        sh += 7;
    }
    None
}

fn find_code_section(d: &[u8]) -> Option<(usize, usize)> {
    if !is_wasm_header(d) {
        return None;
    }
    let mut p = 8usize;
    let mut best: Option<(usize, usize)> = None;
    while p < d.len() {
        let sid = d[p];
        p += 1;
        let sz = read_uleb(d, &mut p)?;
        let end = p.checked_add(sz)?;
        if end > d.len() {
            return None;
        }
        if sid == 10 && sz >= (512 << 10) {
            best = Some((p, sz));
        }
        p = end;
    }
    best
}

pub fn pack_wasm(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < (1 << 20) || d.len() > MAX_WASM || !is_wasm_header(d) {
        return None;
    }
    let (code_off, code_len) = find_code_section(d).unwrap_or((0, 0));
    let mut lanes: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    if code_len > 0 {
        lanes[0].extend_from_slice(&d[code_off..code_off + code_len]);
        lanes[1].reserve(d.len() - code_len);
        lanes[1].extend_from_slice(&d[..code_off]);
        lanes[1].extend_from_slice(&d[code_off + code_len..]);
    } else {
        lanes[0].extend_from_slice(d);
    }

    let fast = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let use_dp = std::env::var_os("ASYM_PEB2_NODP").is_none();
    let hc = if fast { 8usize } else { 16usize };
    let block_size = 16 << 20;

    let lane_res: Vec<std::sync::Mutex<Vec<(usize, u8, Vec<u8>)>>> =
        (0..2).map(|_| std::sync::Mutex::new(Vec::new())).collect();
    let nthreads = workers.max(1).min(2);
    let next_i = AtomicUsize::new(0);

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let lref = &lanes;
            let rref = &lane_res;
            let nxt = &next_i;
            hs.push(sc.spawn(move || {
                loop {
                    let lid = nxt.fetch_add(1, Ordering::Relaxed);
                    if lid >= 2 {
                        break;
                    }
                    let data = &lref[lid];
                    if data.is_empty() {
                        continue;
                    }
                    let chain = match9::encode_group_chain_dp(data, block_size, hc, 135, use_dp, |b| {
                        lean.pack(full, b, strong, gate).ok()
                    });
                    let mut blks = Vec::with_capacity(chain.len());
                    let mut boff = 0usize;
                    for (blen, lzm) in chain {
                        let bslice = &data[boff..boff + blen];
                        boff += blen;
                        let mut best_m = 0u8;
                        let mut best = bslice.to_vec();
                        if let Some(v) = lzm {
                            if v.len() < best.len() {
                                best_m = 1;
                                best = v;
                            }
                        }
                        if blen <= (16 << 20) && (lid == 1 || !fast) {
                            if let Ok(nv) = lean.pack(full, bslice, strong, gate) {
                                if nv.len() < best.len() {
                                    best_m = 2;
                                    best = nv;
                                }
                            }
                        }
                        blks.push((blen, best_m, best));
                    }
                    *rref[lid].lock().unwrap() = blks;
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len() / 3);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.extend_from_slice(&(code_off as u32).to_le_bytes());
    out.extend_from_slice(&(code_len as u32).to_le_bytes());
    for lid in 0..2 {
        let blks = lane_res[lid].lock().unwrap();
        out.extend_from_slice(&(lanes[lid].len() as u32).to_le_bytes());
        out.extend_from_slice(&(blks.len() as u16).to_le_bytes());
        for (rl, m, bytes) in blks.iter() {
            out.extend_from_slice(&(*rl as u32).to_le_bytes());
            out.push(*m);
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
    }
    if out.len() >= d.len() {
        return None;
    }
    Some(out)
}

enum ReadyW {
    Raw(usize),
    Bytes(Vec<u8>),
    Prepared(match9::PreparedMatch),
}

pub fn unpack_wasm(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 20 || &b[..4] != MAGIC || expected < (1 << 20) || expected > MAX_WASM {
        return Err("WSM1 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("WSM1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("WSM1 crc")? as u32;
    let code_off = u32le(b, 12).ok_or("WSM1 coff")?;
    let code_len = u32le(b, 16).ok_or("WSM1 clen")?;
    if code_off.checked_add(code_len).map_or(true, |e| e > expected) {
        return Err("WSM1 code bounds".into());
    }

    let mut pos = 20usize;
    let mut lane_lens = [0usize; 2];
    let mut flat: Vec<(usize, usize, usize, u8, &[u8])> = Vec::new();
    let mut lane_counts = [0usize; 2];
    for lid in 0..2 {
        if pos + 6 > b.len() {
            return Err("WSM1 lhdr trunc".into());
        }
        lane_lens[lid] = u32le(b, pos).ok_or("WSM1 llen")?;
        let nb = u16::from_le_bytes(b[pos + 4..pos + 6].try_into().unwrap()) as usize;
        pos += 6;
        if nb > 64 {
            return Err("WSM1 nb cap".into());
        }
        lane_counts[lid] = nb;
        let mut sum = 0usize;
        for bi in 0..nb {
            if pos + 9 > b.len() {
                return Err("WSM1 bhdr trunc".into());
            }
            let rl = u32le(b, pos).ok_or("WSM1 rl")?;
            let m = b[pos + 4];
            let cl = u32le(b, pos + 5).ok_or("WSM1 cl")?;
            pos += 9;
            if rl > (16 << 20) || pos + cl > b.len() || m > 2 {
                return Err("WSM1 blk bounds".into());
            }
            flat.push((lid, bi, rl, m, &b[pos..pos + cl]));
            pos += cl;
            sum += rl;
        }
        if sum != lane_lens[lid] {
            return Err("WSM1 lane sum".into());
        }
    }
    if pos != b.len() || lane_lens[0] + lane_lens[1] != expected {
        return Err("WSM1 trailing".into());
    }
    if code_len > 0 && lane_lens[0] != code_len {
        return Err("WSM1 code len mismatch".into());
    }

    let total_blks = flat.len();
    let ready: Vec<std::sync::Mutex<Option<ReadyW>>> =
        (0..total_blks).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = AtomicUsize::new(0);
    let nthreads = workers.max(1).min(total_blks.max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let fref = &flat;
            let rref = &ready;
            let er = &err_slot;
            let nxt = &next_i;
            let lc = lane_counts;
            hs.push(sc.spawn(move || {
                loop {
                    if er.lock().unwrap().is_some() {
                        break;
                    }
                    let idx = nxt.fetch_add(1, Ordering::Relaxed);
                    if idx >= total_blks {
                        break;
                    }
                    let (lid, _, rl, m, comp) = fref[idx];
                    let res: R<ReadyW> = match m {
                        0 => {
                            if comp.len() == rl {
                                Ok(ReadyW::Raw(idx))
                            } else {
                                Err("WSM1 raw len".into())
                            }
                        }
                        1 => {
                            if lc[lid] == 1 {
                                match9::decode_fast_with(comp, rl, &[], |c, k| lean.decode(c, k))
                                    .map(ReadyW::Bytes)
                            } else {
                                match9::prepare_with(comp, rl, |c, k| lean.decode(c, k))
                                    .map(ReadyW::Prepared)
                            }
                        }
                        2 => lean.decode(comp, rl).map(ReadyW::Bytes),
                        _ => Err("WSM1 mode".into()),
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

    let mut decoded: [Vec<u8>; 2] = [Vec::with_capacity(lane_lens[0]), Vec::with_capacity(lane_lens[1])];
    for (idx, &(lid, _, _, _, comp)) in flat.iter().enumerate() {
        let item = ready[idx].lock().unwrap().take().ok_or("WSM1 missing blk")?;
        match item {
            ReadyW::Raw(_) => decoded[lid].extend_from_slice(comp),
            ReadyW::Bytes(v) => decoded[lid].extend_from_slice(&v),
            ReadyW::Prepared(pm) => {
                let dec = match9::finish_prepared(pm, &decoded[lid])?;
                decoded[lid].extend_from_slice(&dec);
            }
        }
    }
    if decoded[0].len() != lane_lens[0] || decoded[1].len() != lane_lens[1] {
        return Err("WSM1 decoded len".into());
    }

    let out = if code_len > 0 {
        let mut v = Vec::with_capacity(expected);
        v.extend_from_slice(&decoded[1][..code_off]);
        v.extend_from_slice(&decoded[0]);
        v.extend_from_slice(&decoded[1][code_off..]);
        v
    } else {
        std::mem::take(&mut decoded[0])
    };
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("WSM1 CRC mismatch".into());
    }
    Ok(out)
}
