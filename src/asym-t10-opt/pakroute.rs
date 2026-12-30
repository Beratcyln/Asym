// CPK1: Lossless Chromium/Electron/Steam/CEF .pak (v4/v5) GZIP-token channel recompression.
// 100% original, zero external dependencies, byte-exact reconstruction verified by CRC32 + outer SHA-256.
use crate::{codec::Codec, gzip9, image, match9, ultra};

type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const LANE_CAP: usize = 32 << 20;
const SUM_CAP: usize = 96 << 20;
const N: usize = 12;
const HDR: usize = 16 + 9 * N;

#[inline(always)]
fn u16le(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
#[inline(always)]
fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
#[inline(always)]
fn put32(out: &mut [u8], p: usize, v: usize) {
    out[p..p + 4].copy_from_slice(&(v as u32).to_le_bytes());
}
#[inline(always)]
fn var(v: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        v.push((n as u8) | 128);
        n >>= 7;
    }
    v.push(n as u8);
}
#[inline(always)]
fn readvar(d: &[u8], p: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    for i in 0..5 {
        let b = *d.get(*p)?;
        *p += 1;
        if i == 4 && b > 15 {
            return None;
        }
        n |= ((b & 127) as usize) << (7 * i);
        if b < 128 {
            return Some(n);
        }
    }
    None
}
#[inline(always)]
fn take<'a>(d: &'a [u8], p: &mut usize, n: usize) -> Option<&'a [u8]> {
    let end = p.checked_add(n)?;
    let s = d.get(*p..end)?;
    *p = end;
    Some(s)
}

pub fn hint(d: &[u8]) -> bool {
    if d.len() < 32 || d.len() > CAP {
        return false;
    }
    matches!(u32le(d, 0), Some(4) | Some(5))
}

fn parse_offsets(d: &[u8]) -> Option<Vec<usize>> {
    if d.len() < 32 || d.len() > CAP {
        return None;
    }
    let ver = u32le(d, 0)?;
    let (rcnt, tab_start, tab_end) = match ver {
        5 => {
            if d.len() < 12 {
                return None;
            }
            let rcnt = u16le(d, 8)?;
            let acnt = u16le(d, 10)?;
            let te = 12usize
                .checked_add((rcnt + 1).checked_mul(6)?)?
                .checked_add(acnt.checked_mul(4)?)?;
            (rcnt, 12usize, te)
        }
        4 => {
            if d.len() < 9 {
                return None;
            }
            let rcnt = u32le(d, 4)?;
            if rcnt > 65535 {
                return None;
            }
            let te = 9usize.checked_add((rcnt + 1).checked_mul(6)?)?;
            (rcnt, 9usize, te)
        }
        _ => return None,
    };
    if rcnt < 4 || tab_end > d.len() {
        return None;
    }
    let mut offs = Vec::with_capacity(rcnt + 1);
    let mut prev = tab_end;
    for i in 0..=rcnt {
        let off = u32le(d, tab_start + i * 6 + 2)?;
        if off < prev || off > d.len() {
            return None;
        }
        offs.push(off);
        prev = off;
    }
    if *offs.last()? != d.len() {
        return None;
    }
    Some(offs)
}

fn tokenize(d: &[u8]) -> Option<[Vec<u8>; N]> {
    let offs = parse_offsets(d)?;
    let rcnt = offs.len() - 1;
    let first_off = offs[0];
    let mut lanes: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    var(&mut lanes[0], rcnt);
    var(&mut lanes[0], first_off);
    lanes[11].extend_from_slice(&d[..first_off]);

    let mut gz_count = 0usize;
    for i in 0..rcnt {
        let a = offs[i];
        let b = offs[i + 1];
        let sl = &d[a..b];
        if sl.len() >= 24 && sl.starts_with(&[0x1f, 0x8b, 0x08]) {
            if let Some(tok) = gzip9::scan_single_member(sl) {
                gz_count += 1;
                lanes[0].push(1);
                var(&mut lanes[0], tok.hdr_len);
                var(&mut lanes[0], tok.body_len);
                var(&mut lanes[0], tok.raw_len);
                lanes[0].push(tok.pad_n);
                lanes[0].push(tok.pad_v);
                lanes[10].extend_from_slice(&sl[..tok.hdr_len]);
                lanes[10].extend_from_slice(&sl[sl.len() - 8..]);
                for k in 0..9 {
                    var(&mut lanes[0], tok.ls[k].len());
                    lanes[k + 1].extend_from_slice(&tok.ls[k]);
                }
                if lanes.iter().any(|v| v.len() > LANE_CAP)
                    || lanes.iter().map(Vec::len).sum::<usize>() > SUM_CAP
                {
                    return None;
                }
                continue;
            }
        }
        lanes[0].push(0);
        var(&mut lanes[0], sl.len());
        lanes[11].extend_from_slice(sl);
        if lanes[11].len() > LANE_CAP {
            return None;
        }
    }
    if gz_count < 4 {
        return None;
    }
    Some(lanes)
}

fn untoken(s: &[Vec<u8>; N], expected: usize) -> Option<Vec<u8>> {
    let mut pos = [0usize; N];
    let rcnt = readvar(&s[0], &mut pos[0])?;
    if rcnt < 4 || rcnt > 65535 {
        return None;
    }
    let first_off = readvar(&s[0], &mut pos[0])?;
    let prefix = take(&s[11], &mut pos[11], first_off)?;
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(prefix);

    for _ in 0..rcnt {
        let mode = *take(&s[0], &mut pos[0], 1)?.first()?;
        match mode {
            0 => {
                let len = readvar(&s[0], &mut pos[0])?;
                let sl = take(&s[11], &mut pos[11], len)?;
                if out.len().checked_add(len)? > expected {
                    return None;
                }
                out.extend_from_slice(sl);
            }
            1 => {
                let hl = readvar(&s[0], &mut pos[0])?;
                let bl = readvar(&s[0], &mut pos[0])?;
                let rl = readvar(&s[0], &mut pos[0])?;
                let pn = *take(&s[0], &mut pos[0], 1)?.first()?;
                let pv = *take(&s[0], &mut pos[0], 1)?.first()?;
                let hdr = take(&s[10], &mut pos[10], hl)?;
                let foot = take(&s[10], &mut pos[10], 8)?;
                let mut refs: [&[u8]; 9] = [&[]; 9];
                for k in 0..9 {
                    let n = readvar(&s[0], &mut pos[0])?;
                    refs[k] = take(&s[k + 1], &mut pos[k + 1], n)?;
                }
                let member = gzip9::emit_single_member(hdr, foot, &refs, bl, rl, pn, pv)?;
                if out.len().checked_add(member.len())? > expected {
                    return None;
                }
                out.extend_from_slice(&member);
            }
            _ => return None,
        }
    }
    if (0..N).any(|i| pos[i] != s[i].len()) || out.len() != expected {
        return None;
    }
    Some(out)
}

pub fn encode(
    d: &[u8],
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if !hint(d) {
        return None;
    }
    let lanes = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"CPK1");
    put32(&mut out, 4, d.len());
    put32(&mut out, 8, image::crc(d) as usize);

    for (i, x) in lanes.iter().enumerate() {
        let mut best: Option<(u8, Vec<u8>)> = None;
        if x.len() >= 32 {
            // 1. Ultra fast LZ
            if let Some(v) =
                ultra::encode_mode(x, if i == 2 && x.len() >= 1 << 20 { 13 } else { 2 })
            {
                if v.len() < x.len() {
                    best = Some((1, v));
                }
            }
            // 2. rANS on token lanes
            if (2..=8).contains(&i) && x.len() >= 64 {
                if let Some(v) = image::rans_encode(x, i < 8) {
                    if v.len() < x.len() && best.as_ref().is_none_or(|(_, q)| v.len() < q.len()) {
                        best = Some((2, v));
                    }
                }
            }
            // 3. Native29 (BWT/CM) — crushes pooled HTML/JS/CSS literals & headers!
            if x.len() >= 512 && x.len() <= CAP {
                if let Ok(v) = lean.pack(full, x, strong, gate) {
                    if v.len() < x.len() && best.as_ref().is_none_or(|(_, q)| v.len() < q.len()) {
                        best = Some((3, v));
                    }
                }
            }
            // 4. LZM9+RLC1+JAR1 on large literal/raw lanes (often beats BWT on structured JS/CSS/mixed!)
            if matches!(i, 2 | 11) && x.len() >= 16384 && x.len() <= match9::MAX_DATA {
                let lim = best.as_ref().map_or(x.len(), |(_, q)| q.len());
                if let Some(v) = match9::encode_pe_routed(x, &[], 1, lim, 9, 135, |b| {
                    lean.pack(full, b, strong, gate).ok()
                }) {
                    if v.len() < lim {
                        best = Some((4, v));
                    }
                }
            }
        }
        let p = 16 + i * 9;
        put32(&mut out, p + 1, x.len());
        let b = if let Some((k, v)) = &best {
            out[p] = *k;
            v.as_slice()
        } else {
            x.as_slice()
        };
        put32(&mut out, p + 5, b.len());
        out.extend_from_slice(b);
        if out.len() >= d.len() {
            return None;
        }
    }
    let crc = image::crc(&out[HDR..]);
    put32(&mut out, 12, crc as usize);
    Some(out)
}

pub fn decode(d: &[u8], expected: usize, lean: &Codec) -> R<Vec<u8>> {
    if expected < 32
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"CPK1")
        || u32le(d, 4) != Some(expected)
        || u32le(d, 12) != Some(image::crc(&d[HDR..]) as usize)
    {
        return Err("CPK1 header/checksum".into());
    }
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    let mut pos = HDR;
    let mut sum = 0usize;
    for i in 0..N {
        let p = 16 + i * 9;
        let raw = u32le(d, p + 1).ok_or("CPK1 raw")?;
        let z = u32le(d, p + 5).ok_or("CPK1 stored")?;
        sum = sum.checked_add(raw).ok_or("CPK1 total")?;
        if raw > LANE_CAP || sum > SUM_CAP || z > raw || z > d.len() - pos {
            return Err("CPK1 bounds".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        s[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => image::rans_decode(b, raw)?,
            3 if z < raw => lean.decode(b, raw)?,
            4 if z < raw => match9::decode_fast_with(b, raw, &[], |c, k| lean.decode(c, k))?,
            _ => return Err("CPK1 lane coding".into()),
        };
    }
    if pos != d.len() {
        return Err("CPK1 tail".into());
    }
    let out = untoken(&s, expected).ok_or("CPK1 reconstruction")?;
    if u32le(d, 8) != Some(image::crc(&out) as usize) {
        return Err("CPK1 content CRC".into());
    }
    Ok(out)
}
