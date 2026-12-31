//! Independent reversible PE CALL normalization and bounded cross-file exact refs.
use std::collections::HashMap;
pub const CAP: usize = 16 << 20;
const ANCHOR: usize = 64;
const MIN_MATCH: usize = 256;
const STRIDE: usize = 32;
const BASE: u64 = 257;
fn u16at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn be32(v: &mut Vec<u8>, x: usize) -> Option<()> {
    v.extend_from_slice(&u32::try_from(x).ok()?.to_le_bytes());
    Some(())
}
fn exec_ranges(b: &[u8]) -> Option<Vec<(usize, usize, u32)>> {
    if b.len() > CAP || b.get(..2)? != b"MZ" {
        return None;
    }
    let p = u32at(b, 0x3c)?;
    if p < 64 || b.get(p..p.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let machine = u16at(b, p + 4)?;
    if machine != 0x14c && machine != 0x8664 {
        return None;
    }
    let count = u16at(b, p + 6)?;
    let opt = u16at(b, p + 20)?;
    if count == 0 || count > 96 {
        return None;
    }
    let optional = p.checked_add(24)?;
    let magic = u16at(b, optional)?;
    if (machine == 0x14c && magic != 0x10b) || (machine == 0x8664 && magic != 0x20b) || opt < 2 {
        return None;
    }
    let tab = optional.checked_add(opt)?;
    let end = tab.checked_add(count.checked_mul(40)?)?;
    if end > b.len() {
        return None;
    }
    let mut all = Vec::new();
    let mut out = Vec::new();
    for i in 0..count {
        let q = tab + i * 40;
        let rva = u32at(b, q + 12)?;
        let n = u32at(b, q + 16)?;
        let off = u32at(b, q + 20)?;
        let flags = u32at(b, q + 36)?;
        if n == 0 {
            continue;
        }
        let e = off.checked_add(n)?;
        if off < end || e > b.len() {
            return None;
        }
        all.push((off, e));
        if flags & 0x20000000 != 0 {
            out.push((off, e, rva as u32));
        }
    }
    all.sort();
    if all.windows(2).any(|a| a[0].1 > a[1].0) {
        return None;
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}
fn pe_apply(b: &[u8], inverse: bool) -> Option<(Vec<u8>, usize)> {
    let ranges = exec_ranges(b)?;
    let mut v = b.to_vec();
    let mut hits = 0;
    for (off, end, rva) in ranges {
        let mut i = off;
        while i + 5 <= end {
            if v[i] != 0xe8 {
                // Eight-byte zero detection after XOR: only skip when no byte is E8.
                // False positive carry chains can cause extra scalar checks, never a missed E8.
                if i + 8 <= end {
                    let w =
                        u64::from_le_bytes(v[i..i + 8].try_into().unwrap()) ^ 0xe8e8e8e8e8e8e8e8;
                    if w.wrapping_sub(0x0101010101010101) & !w & 0x8080808080808080 == 0 {
                        i += 8;
                        continue;
                    }
                }
                i += 1;
                continue;
            }
            let x = u32::from_le_bytes(v[i + 1..i + 5].try_into().ok()?);
            let delta = rva.wrapping_add((i - off + 5) as u32);
            let y = if inverse {
                x.wrapping_sub(delta)
            } else {
                x.wrapping_add(delta)
            };
            v[i + 1..i + 5].copy_from_slice(&y.to_le_bytes());
            hits += 1;
            i += 5;
        }
    }
    Some((v, hits))
}
pub fn pe_forward(b: &[u8]) -> Option<Vec<u8>> {
    let (v, h) = pe_apply(b, false)?;
    if h >= 16 {
        Some(v)
    } else {
        None
    }
}
pub fn pe_inverse(b: &[u8], expected: usize) -> Option<Vec<u8>> {
    if b.len() != expected {
        return None;
    }
    let (v, h) = pe_apply(b, true)?;
    if h >= 16 {
        Some(v)
    } else {
        None
    }
}

/// 100% bijective in-place x86/x86-64 PE filter normalizing CALL (E8), JMP (E9),
/// Jcc (0F 80..8F), and RIP-relative (REX + op + ModRM(00,*,101) + rel32) displacements.
/// Header bytes are never modified and 4-byte operands are always skipped, guaranteeing
/// identical instruction boundaries in both forward and inverse passes.
fn pe64_apply(b: &[u8], inverse: bool) -> Option<(Vec<u8>, usize)> {
    let ranges = exec_ranges(b)?;
    let p = u32at(b, 0x3c)?;
    let is_x64 = u16at(b, p + 4)? == 0x8664;
    let mut v = b.to_vec();
    let mut hits = 0usize;
    for (off, end, rva) in ranges {
        let mut i = off;
        while i + 5 <= end {
            let b0 = v[i];
            if b0 == 0xe8 || b0 == 0xe9 {
                let x = u32::from_le_bytes(v[i + 1..i + 5].try_into().ok()?);
                let delta = rva.wrapping_add((i - off + 5) as u32);
                let y = if inverse {
                    x.wrapping_sub(delta)
                } else {
                    x.wrapping_add(delta)
                };
                v[i + 1..i + 5].copy_from_slice(&y.to_le_bytes());
                hits += 1;
                i += 5;
                continue;
            }
            if b0 == 0x0f && i + 6 <= end && (0x80..=0x8f).contains(&v[i + 1]) {
                let x = u32::from_le_bytes(v[i + 2..i + 6].try_into().ok()?);
                let delta = rva.wrapping_add((i - off + 6) as u32);
                let y = if inverse {
                    x.wrapping_sub(delta)
                } else {
                    x.wrapping_add(delta)
                };
                v[i + 2..i + 6].copy_from_slice(&y.to_le_bytes());
                hits += 1;
                i += 6;
                continue;
            }
            if is_x64
                && (0x40..=0x4f).contains(&b0)
                && i + 7 <= end
                && matches!(
                    v[i + 1],
                    0x8b | 0x8d
                        | 0x89
                        | 0x8a
                        | 0x88
                        | 0x3b
                        | 0x39
                        | 0x85
                        | 0x31
                        | 0x33
                        | 0x29
                        | 0x2b
                        | 0x01
                        | 0x03
                        | 0x21
                        | 0x23
                        | 0x09
                        | 0x0b
                        | 0xff
                )
                && (v[i + 2] & 0xc7) == 0x05
            {
                let x = u32::from_le_bytes(v[i + 3..i + 7].try_into().ok()?);
                let delta = rva.wrapping_add((i - off + 7) as u32);
                let y = if inverse {
                    x.wrapping_sub(delta)
                } else {
                    x.wrapping_add(delta)
                };
                v[i + 3..i + 7].copy_from_slice(&y.to_le_bytes());
                hits += 1;
                i += 7;
                continue;
            }
            i += 1;
        }
    }
    Some((v, hits))
}

pub fn pe64_forward(b: &[u8]) -> Option<Vec<u8>> {
    let (v, h) = pe64_apply(b, false)?;
    if h >= 16 {
        Some(v)
    } else {
        None
    }
}

pub fn pe64_inverse(b: &[u8], expected: usize) -> Option<Vec<u8>> {
    if b.len() != expected {
        return None;
    }
    let (v, h) = pe64_apply(b, true)?;
    if h >= 16 {
        Some(v)
    } else {
        None
    }
}
pub fn family(name: &str) -> Option<String> {
    let e = name
        .rsplit('/')
        .next()?
        .rsplit_once('.')?
        .1
        .to_ascii_lowercase();
    if matches!(
        e.as_str(),
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "inl"
    ) {
        return Some("c-family".into());
    }
    if matches!(
        e.as_str(),
        "txt"
            | "md"
            | "csv"
            | "tsv"
            | "geojson"
            | "json"
            | "xml"
            | "html"
            | "htm"
            | "js"
            | "ts"
            | "css"
            | "py"
            | "rs"
            | "sql"
            | "java"
            | "go"
            | "rb"
            | "php"
            | "log"
    ) {
        Some(e)
    } else {
        None
    }
}
pub fn textish(data: &[u8]) -> bool {
    if data.is_empty() {
        return false;
    }
    let n = data.len().min(65536);
    let s = &data[..n];
    s.iter()
        .filter(|&&b| b == 9 || b == 10 || b == 13 || b >= 32)
        .count()
        * 100
        >= n * 97
        && s.iter().filter(|&&b| b == 0).count() == 0
}
fn hash(s: &[u8]) -> u64 {
    s.iter().fold(0u64, |h, &v| {
        h.wrapping_mul(BASE).wrapping_add(v as u64 + 1)
    })
}
fn power() -> u64 {
    (1..ANCHOR).fold(1u64, |h, _| h.wrapping_mul(BASE))
}
pub struct RefIndex {
    pub id: usize,
    pub data: Vec<u8>,
    map: HashMap<u64, u32>,
}
impl RefIndex {
    pub fn new(id: usize, data: Vec<u8>) -> Option<Self> {
        if data.len() < MIN_MATCH || data.len() > CAP || !textish(&data) {
            return None;
        }
        let mut map = HashMap::with_capacity(data.len() / STRIDE + 1);
        for i in (0..=data.len() - ANCHOR).step_by(STRIDE) {
            map.entry(hash(&data[i..i + ANCHOR])).or_insert(i as u32);
        }
        Some(Self { id, data, map })
    }
    fn anchor_hit(&self, b: &[u8]) -> bool {
        if b.len() < ANCHOR {
            return false;
        }
        let mut h = hash(&b[..ANCHOR]);
        let p = power();
        for i in 0..=b.len() - ANCHOR {
            if let Some(&j) = self.map.get(&h) {
                let j = j as usize;
                if b[i..i + ANCHOR] == self.data[j..j + ANCHOR] {
                    return true;
                }
            }
            if i + ANCHOR < b.len() {
                h = h
                    .wrapping_sub((b[i] as u64 + 1).wrapping_mul(p))
                    .wrapping_mul(BASE)
                    .wrapping_add(b[i + ANCHOR] as u64 + 1);
            }
        }
        false
    }
    pub fn forward(&self, b: &[u8]) -> Option<Vec<u8>> {
        if b.len() < MIN_MATCH || b.len() > CAP || !textish(b) {
            return None;
        }
        // Small samples cheaply reject unrelated documents. For small files scan all.
        let w = 16384.min(b.len());
        let mid = (b.len() - w) / 2;
        if !self.anchor_hit(&b[..w])
            && !self.anchor_hit(&b[mid..mid + w])
            && !self.anchor_hit(&b[b.len() - w..])
        {
            return None;
        }
        let mut out = b"XRF1".to_vec();
        be32(&mut out, self.id)?;
        be32(&mut out, 0)?;
        let (mut pos, mut literal, mut count, mut covered) = (0usize, 0usize, 0usize, 0usize);
        let p = power();
        let mut h = hash(&b[..ANCHOR]);
        while pos + ANCHOR <= b.len() {
            if let Some(&off) = self.map.get(&h) {
                let off = off as usize;
                if b[pos..pos + ANCHOR] == self.data[off..off + ANCHOR] {
                    let mut back = 0;
                    while back < STRIDE
                        && back < pos - literal
                        && back < off
                        && b[pos - back - 1] == self.data[off - back - 1]
                    {
                        back += 1
                    }
                    let mut end = pos + ANCHOR;
                    let max = (b.len() - pos).min(self.data.len() - off) + pos;
                    // Only extend after testing a viable minimum match.
                    let min_end = pos + (MIN_MATCH - back);
                    if min_end <= max
                        && b[end..min_end] == self.data[off + ANCHOR..off + min_end - pos]
                    {
                        end = min_end;
                        while end < max && b[end] == self.data[off + end - pos] {
                            end += 1
                        }
                        let start = pos - back;
                        if start > literal {
                            out.push(0);
                            be32(&mut out, start - literal)?;
                            out.extend_from_slice(&b[literal..start]);
                            count += 1;
                        }
                        out.push(1);
                        be32(&mut out, end - start)?;
                        be32(&mut out, off - back)?;
                        count += 1;
                        covered += end - start;
                        literal = end;
                        pos = end;
                        if pos + ANCHOR <= b.len() {
                            h = hash(&b[pos..pos + ANCHOR]);
                        }
                        continue;
                    }
                }
            }
            if pos + ANCHOR < b.len() {
                h = h
                    .wrapping_sub((b[pos] as u64 + 1).wrapping_mul(p))
                    .wrapping_mul(BASE)
                    .wrapping_add(b[pos + ANCHOR] as u64 + 1);
            }
            pos += 1;
        }
        if literal < b.len() {
            out.push(0);
            be32(&mut out, b.len() - literal)?;
            out.extend_from_slice(&b[literal..]);
            count += 1;
        }
        if covered < 512 || out.len() >= b.len() || count > b.len() / MIN_MATCH * 2 + 2 {
            return None;
        }
        out[8..12].copy_from_slice(&(count as u32).to_le_bytes());
        Some(out)
    }
}
pub fn reference_id(data: &[u8]) -> Option<usize> {
    if data.get(..4)? != b"XRF1" {
        return None;
    }
    u32at(data, 4)
}
pub fn ref_inverse(data: &[u8], reference: &[u8], expected: usize) -> Option<Vec<u8>> {
    if expected > CAP || reference.len() > CAP || data.len() > CAP || data.get(..4)? != b"XRF1" {
        return None;
    }
    let count = u32at(data, 8)?;
    if count == 0 || count > expected / MIN_MATCH * 2 + 2 {
        return None;
    }
    let mut i = 12;
    let mut out = Vec::with_capacity(expected);
    for _ in 0..count {
        let op = *data.get(i)?;
        let n = u32at(data, i + 1)?;
        i += 5;
        if n == 0 || n > expected - out.len() {
            return None;
        }
        match op {
            0 => {
                let e = i.checked_add(n)?;
                out.extend_from_slice(data.get(i..e)?);
                i = e;
            }
            1 => {
                let off = u32at(data, i)?;
                i += 4;
                if n < MIN_MATCH {
                    return None;
                }
                let e = off.checked_add(n)?;
                out.extend_from_slice(reference.get(off..e)?);
            }
            _ => return None,
        }
    }
    if out.len() == expected && i == data.len() {
        Some(out)
    } else {
        None
    }
}
