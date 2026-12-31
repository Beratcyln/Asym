//! CDC1: Fast 100% pure-Rust Content-Defined Chunking (Gear rolling hash) cross-file deduplicator.
//! Finds identical >= 512 B chunks across multiple files (e.g. shared Rust/C++ stdlib across EXEs/DLLs,
//! duplicate DLLs, repeated assets/templates) and stores them once with fast linear memcpy reconstruction.

use std::collections::HashMap;

#[allow(dead_code)]
pub const MAGIC: &[u8; 4] = b"CDC1";
const MIN_CHUNK: usize = 512;
const MAX_CHUNK: usize = 8192;
// Average chunk size ~2048 bytes (11-bit mask on Gear hash)
const GEAR_MASK: u64 = 0x0000_07FF_0000_0000;

const fn make_gear_table() -> [u64; 256] {
    let mut t = [0u64; 256];
    let mut x = 0x243F_6A88_85A3_08D3u64;
    let mut i = 0usize;
    while i < 256 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        t[i] = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        i += 1;
    }
    t
}

static GEAR: [u64; 256] = make_gear_table();

#[inline(always)]
fn chunk_hash(d: &[u8]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for &b in d {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn find_chunk_end(data: &[u8], start: usize) -> usize {
    let rem = data.len() - start;
    if rem <= MIN_CHUNK {
        return data.len();
    }
    let limit = data.len().min(start + MAX_CHUNK);
    let mut h = 0u64;
    let mut p = start + MIN_CHUNK;
    while p < limit {
        h = (h << 1).wrapping_add(GEAR[data[p] as usize]);
        p += 1;
        if (h & GEAR_MASK) == 0 {
            return p;
        }
    }
    limit
}

fn push_var(out: &mut Vec<u8>, mut v: usize) {
    while v >= 128 {
        out.push(((v as u8) & 127) | 128);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_var(d: &[u8], p: &mut usize) -> Result<usize, String> {
    let mut v = 0usize;
    let mut sh = 0u32;
    loop {
        let b = *d.get(*p).ok_or("CDC1 varint trunc")?;
        *p += 1;
        v |= ((b & 127) as usize) << sh;
        if b < 128 {
            return Ok(v);
        }
        sh += 7;
        if sh >= 35 {
            return Err("CDC1 varint overflow".into());
        }
    }
}

#[allow(dead_code)]
pub struct CdcSplit {
    pub unique: Vec<u8>,
    pub plan: Vec<u8>,
    pub dup_bytes: usize,
}

/// Content-defined chunk deduplication across a byte stream.
/// Returns `Some(CdcSplit)` only if at least 2% (and >= 4 KiB) of bytes are deduplicated.
pub fn dedup(data: &[u8]) -> Option<CdcSplit> {
    if data.len() < 8192 {
        return None;
    }
    // Map chunk_hash -> list of (offset_in_unique, len)
    let mut seen: HashMap<u64, Vec<(usize, usize)>> = HashMap::with_capacity(data.len() / 2048);
    let mut unique = Vec::with_capacity(data.len());
    // Ops: (is_dup, offset_or_unused, len)
    let mut ops: Vec<(bool, usize, usize)> = Vec::with_capacity(data.len() / 1536);
    let mut dup_bytes = 0usize;
    let mut pos = 0usize;

    while pos < data.len() {
        let end = find_chunk_end(data, pos);
        let chunk = &data[pos..end];
        let clen = chunk.len();
        let h = chunk_hash(chunk);
        let mut found = None;
        if let Some(cands) = seen.get(&h) {
            for &(uoff, ulen) in cands {
                if ulen == clen && &unique[uoff..uoff + ulen] == chunk {
                    found = Some(uoff);
                    break;
                }
            }
        }
        if let Some(uoff) = found {
            dup_bytes += clen;
            ops.push((true, uoff, clen));
        } else {
            let uoff = unique.len();
            unique.extend_from_slice(chunk);
            seen.entry(h).or_default().push((uoff, clen));
            if let Some(last) = ops.last_mut() {
                if !last.0 {
                    last.2 += clen;
                } else {
                    ops.push((false, 0, clen));
                }
            } else {
                ops.push((false, 0, clen));
            }
        }
        pos = end;
    }

    if dup_bytes < 4096 || dup_bytes * 100 < data.len() * 2 {
        return None;
    }

    let mut plan = Vec::with_capacity(ops.len() * 6 + 16);
    push_var(&mut plan, ops.len());
    for (is_dup, uoff, len) in ops {
        if is_dup {
            push_var(&mut plan, (len << 1) | 1);
            push_var(&mut plan, uoff);
        } else {
            push_var(&mut plan, len << 1);
        }
    }
    if unique.len() + plan.len() >= data.len() {
        return None;
    }
    Some(CdcSplit {
        unique,
        plan,
        dup_bytes,
    })
}

pub fn restore(unique: &[u8], plan: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut p = 0usize;
    let nops = read_var(plan, &mut p)?;
    let mut out = Vec::with_capacity(expected);
    let mut upos = 0usize;
    for _ in 0..nops {
        let tag = read_var(plan, &mut p)?;
        let is_dup = (tag & 1) != 0;
        let len = tag >> 1;
        if is_dup {
            let uoff = read_var(plan, &mut p)?;
            let slice = unique
                .get(uoff..uoff.checked_add(len).ok_or("CDC1 uoff ovf")?)
                .ok_or("CDC1 dup bounds")?;
            out.extend_from_slice(slice);
        } else {
            let slice = unique
                .get(upos..upos.checked_add(len).ok_or("CDC1 upos ovf")?)
                .ok_or("CDC1 lit bounds")?;
            out.extend_from_slice(slice);
            upos += len;
        }
        if out.len() > expected {
            return Err("CDC1 output overflow".into());
        }
    }
    if p != plan.len() || upos != unique.len() || out.len() != expected {
        return Err("CDC1 length mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdc1_dedup_and_restore_exact() {
        let mut data = Vec::new();
        let mut block = vec![0u8; 16384];
        for (i, b) in block.iter_mut().enumerate() {
            *b = ((i * 73 + (i >> 5) * 19) & 0xFF) as u8;
        }
        data.extend_from_slice(&block);
        data.extend_from_slice(b"UNIQUE_MIDDLE_GAP_12345");
        data.extend_from_slice(&block);
        data.extend_from_slice(b"ANOTHER_GAP");
        data.extend_from_slice(&block);
        let sp = dedup(&data).expect("should dedup repeated 16K blocks");
        assert!(sp.dup_bytes >= 16000, "dup_bytes={}", sp.dup_bytes);
        assert!(sp.unique.len() < data.len() * 2 / 3);
        let back = restore(&sp.unique, &sp.plan, data.len()).expect("restore");
        assert_eq!(back, data);
    }
}
