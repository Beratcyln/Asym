// DDS1: Original 100% lossless GPU block-compressed texture filter (BC1/BC2/BC3/BC4/BC5/BC7).
// Separates smooth spatial endpoints (delta + span encoded) from high-entropy pixel index planes,
// compressing each stream in parallel and storing incompressible index streams raw for instant unpack.
use crate::{codec::Codec, image, R};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const MAGIC: &[u8; 4] = b"DDS1";
const MIN_DDS: usize = 4096;
const MAX_DDS: usize = 256 << 20;

#[inline]
fn u32le(d: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(off..off.checked_add(4)?)?.try_into().ok()?,
    ))
}

#[inline]
fn u16le(d: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([d[off], d[off + 1]])
}

pub fn is_dds_header(d: &[u8]) -> bool {
    d.len() >= MIN_DDS && d.len() <= MAX_DDS && d.starts_with(b"DDS ") && u32le(d, 4) == Some(124)
}

/// Returns `(kind, hdr_len, block_bytes)` if supported BC1..BC7 GPU texture.
/// kind: 1=BC1(8B), 2=BC3(16B), 3=BC4(8B), 4=BC5(16B), 5=BC2(16B), 6=BC7(16B)
fn parse_dds_format(d: &[u8]) -> Option<(u8, usize, usize)> {
    if !is_dds_header(d) {
        return None;
    }
    let pf_flags = u32le(d, 80)?;
    if (pf_flags & 0x4) == 0 {
        return None; // Not DDPF_FOURCC
    }
    let fourcc = d.get(84..88)?;
    match fourcc {
        b"DXT1" => Some((1, 128, 8)),
        b"DXT5" => Some((2, 128, 16)),
        b"ATI1" | b"BC4U" | b"BC4S" => Some((3, 128, 8)),
        b"ATI2" | b"BC5U" | b"BC5S" => Some((4, 128, 16)),
        b"DXT3" => Some((5, 128, 16)),
        b"DX10" => {
            if d.len() < 148 {
                return None;
            }
            let dxgi = u32le(d, 128)?;
            match dxgi {
                70..=72 => Some((1, 148, 8)),  // BC1
                73..=75 => Some((5, 148, 16)), // BC2
                76..=78 => Some((2, 148, 16)), // BC3
                79..=81 => Some((3, 148, 8)),  // BC4
                82..=84 => Some((4, 148, 16)), // BC5
                97..=99 => Some((6, 148, 16)), // BC7
                _ => None,
            }
        }
        _ => None,
    }
}

fn split_blocks(body: &[u8], kind: u8) -> Vec<Vec<u8>> {
    match kind {
        1 => {
            // BC1 (8 B/blk): [c0:u16, c1:u16, idx:u32]
            let nb = body.len() / 8;
            let mut ep = vec![0u8; nb * 4];
            let mut idx = vec![0u8; nb * 4];
            let mut p0_lo = 0u8;
            let mut p0_hi = 0u8;
            for i in 0..nb {
                let b = &body[i * 8..i * 8 + 8];
                let c0 = u16le(b, 0);
                let c1 = u16le(b, 2);
                let dc = c1.wrapping_sub(c0);
                let c0_lo = c0 as u8;
                let c0_hi = (c0 >> 8) as u8;
                ep[i] = c0_lo.wrapping_sub(p0_lo);
                ep[nb + i] = c0_hi.wrapping_sub(p0_hi);
                ep[2 * nb + i] = dc as u8;
                ep[3 * nb + i] = (dc >> 8) as u8;
                p0_lo = c0_lo;
                p0_hi = c0_hi;
                idx[i * 4..i * 4 + 4].copy_from_slice(&b[4..8]);
            }
            vec![ep, idx]
        }
        2 => {
            // BC3 (16 B/blk): [a0:u8, a1:u8, aidx:6B, c0:u16, c1:u16, cidx:4B]
            let nb = body.len() / 16;
            let mut ep = vec![0u8; nb * 6];
            let mut aidx = vec![0u8; nb * 6];
            let mut cidx = vec![0u8; nb * 4];
            let (mut pa0, mut pc0_lo, mut pc0_hi) = (0u8, 0u8, 0u8);
            for i in 0..nb {
                let b = &body[i * 16..i * 16 + 16];
                let a0 = b[0];
                let a1 = b[1];
                let c0 = u16le(b, 8);
                let c1 = u16le(b, 10);
                let dc = c1.wrapping_sub(c0);
                let c0_lo = c0 as u8;
                let c0_hi = (c0 >> 8) as u8;
                ep[i] = a0.wrapping_sub(pa0);
                ep[nb + i] = a1.wrapping_sub(a0);
                ep[2 * nb + i] = c0_lo.wrapping_sub(pc0_lo);
                ep[3 * nb + i] = c0_hi.wrapping_sub(pc0_hi);
                ep[4 * nb + i] = dc as u8;
                ep[5 * nb + i] = (dc >> 8) as u8;
                pa0 = a0;
                pc0_lo = c0_lo;
                pc0_hi = c0_hi;
                aidx[i * 6..i * 6 + 6].copy_from_slice(&b[2..8]);
                cidx[i * 4..i * 4 + 4].copy_from_slice(&b[12..16]);
            }
            vec![ep, aidx, cidx]
        }
        3 => {
            // BC4 (8 B/blk): [v0:u8, v1:u8, idx:6B]
            let nb = body.len() / 8;
            let mut ep = vec![0u8; nb * 2];
            let mut idx = vec![0u8; nb * 6];
            let mut pv0 = 0u8;
            for i in 0..nb {
                let b = &body[i * 8..i * 8 + 8];
                let v0 = b[0];
                ep[i] = v0.wrapping_sub(pv0);
                ep[nb + i] = b[1].wrapping_sub(v0);
                pv0 = v0;
                idx[i * 6..i * 6 + 6].copy_from_slice(&b[2..8]);
            }
            vec![ep, idx]
        }
        4 => {
            // BC5 (16 B/blk): [x0, x1, xidx:6B, y0, y1, yidx:6B]
            let nb = body.len() / 16;
            let mut ep = vec![0u8; nb * 4];
            let mut idx = vec![0u8; nb * 12];
            let (mut px0, mut py0) = (0u8, 0u8);
            for i in 0..nb {
                let b = &body[i * 16..i * 16 + 16];
                let x0 = b[0];
                let y0 = b[8];
                ep[i] = x0.wrapping_sub(px0);
                ep[nb + i] = b[1].wrapping_sub(x0);
                ep[2 * nb + i] = y0.wrapping_sub(py0);
                ep[3 * nb + i] = b[9].wrapping_sub(y0);
                px0 = x0;
                py0 = y0;
                idx[i * 12..i * 12 + 6].copy_from_slice(&b[2..8]);
                idx[i * 12 + 6..i * 12 + 12].copy_from_slice(&b[10..16]);
            }
            vec![ep, idx]
        }
        5 => {
            // BC2 (16 B/blk): [alpha4:8B, c0:u16, c1:u16, cidx:4B]
            let nb = body.len() / 16;
            let mut ep = vec![0u8; nb * 4];
            let mut alpha = vec![0u8; nb * 8];
            let mut cidx = vec![0u8; nb * 4];
            let (mut pc0_lo, mut pc0_hi) = (0u8, 0u8);
            for i in 0..nb {
                let b = &body[i * 16..i * 16 + 16];
                let c0 = u16le(b, 8);
                let c1 = u16le(b, 10);
                let dc = c1.wrapping_sub(c0);
                let c0_lo = c0 as u8;
                let c0_hi = (c0 >> 8) as u8;
                ep[i] = c0_lo.wrapping_sub(pc0_lo);
                ep[nb + i] = c0_hi.wrapping_sub(pc0_hi);
                ep[2 * nb + i] = dc as u8;
                ep[3 * nb + i] = (dc >> 8) as u8;
                pc0_lo = c0_lo;
                pc0_hi = c0_hi;
                alpha[i * 8..i * 8 + 8].copy_from_slice(&b[0..8]);
                cidx[i * 4..i * 4 + 4].copy_from_slice(&b[12..16]);
            }
            vec![ep, alpha, cidx]
        }
        6 => {
            // BC7 (16 B/blk): low 6 bytes (mode/partition/endpoints) transposed + delta; high 10 bytes (indices) transposed
            let nb = body.len() / 16;
            let mut low = vec![0u8; nb * 6];
            let mut high = vec![0u8; nb * 10];
            for c in 0..6 {
                let mut prev = 0u8;
                let base = c * nb;
                for i in 0..nb {
                    let x = body[i * 16 + c];
                    low[base + i] = x.wrapping_sub(prev);
                    prev = x;
                }
            }
            for c in 0..10 {
                let base = c * nb;
                for i in 0..nb {
                    high[base + i] = body[i * 16 + 6 + c];
                }
            }
            vec![low, high]
        }
        _ => Vec::new(),
    }
}

fn join_blocks(streams: &[Vec<u8>], kind: u8, nb: usize) -> R<Vec<u8>> {
    match kind {
        1 => {
            if streams.len() != 2 || streams[0].len() != nb * 4 || streams[1].len() != nb * 4 {
                return Err("DDS1 BC1 stream geometry".into());
            }
            let (ep, idx) = (&streams[0], &streams[1]);
            let mut out = vec![0u8; nb * 8];
            let (mut p0_lo, mut p0_hi) = (0u8, 0u8);
            for i in 0..nb {
                let c0_lo = p0_lo.wrapping_add(ep[i]);
                let c0_hi = p0_hi.wrapping_add(ep[nb + i]);
                let c0 = u16::from_le_bytes([c0_lo, c0_hi]);
                let dc = u16::from_le_bytes([ep[2 * nb + i], ep[3 * nb + i]]);
                let c1 = c0.wrapping_add(dc);
                p0_lo = c0_lo;
                p0_hi = c0_hi;
                let o = &mut out[i * 8..i * 8 + 8];
                o[0..2].copy_from_slice(&c0.to_le_bytes());
                o[2..4].copy_from_slice(&c1.to_le_bytes());
                o[4..8].copy_from_slice(&idx[i * 4..i * 4 + 4]);
            }
            Ok(out)
        }
        2 => {
            if streams.len() != 3
                || streams[0].len() != nb * 6
                || streams[1].len() != nb * 6
                || streams[2].len() != nb * 4
            {
                return Err("DDS1 BC3 stream geometry".into());
            }
            let (ep, aidx, cidx) = (&streams[0], &streams[1], &streams[2]);
            let mut out = vec![0u8; nb * 16];
            let (mut pa0, mut pc0_lo, mut pc0_hi) = (0u8, 0u8, 0u8);
            for i in 0..nb {
                let a0 = pa0.wrapping_add(ep[i]);
                let a1 = a0.wrapping_add(ep[nb + i]);
                let c0_lo = pc0_lo.wrapping_add(ep[2 * nb + i]);
                let c0_hi = pc0_hi.wrapping_add(ep[3 * nb + i]);
                let c0 = u16::from_le_bytes([c0_lo, c0_hi]);
                let dc = u16::from_le_bytes([ep[4 * nb + i], ep[5 * nb + i]]);
                let c1 = c0.wrapping_add(dc);
                pa0 = a0;
                pc0_lo = c0_lo;
                pc0_hi = c0_hi;
                let o = &mut out[i * 16..i * 16 + 16];
                o[0] = a0;
                o[1] = a1;
                o[2..8].copy_from_slice(&aidx[i * 6..i * 6 + 6]);
                o[8..10].copy_from_slice(&c0.to_le_bytes());
                o[10..12].copy_from_slice(&c1.to_le_bytes());
                o[12..16].copy_from_slice(&cidx[i * 4..i * 4 + 4]);
            }
            Ok(out)
        }
        3 => {
            if streams.len() != 2 || streams[0].len() != nb * 2 || streams[1].len() != nb * 6 {
                return Err("DDS1 BC4 stream geometry".into());
            }
            let (ep, idx) = (&streams[0], &streams[1]);
            let mut out = vec![0u8; nb * 8];
            let mut pv0 = 0u8;
            for i in 0..nb {
                let v0 = pv0.wrapping_add(ep[i]);
                let v1 = v0.wrapping_add(ep[nb + i]);
                pv0 = v0;
                let o = &mut out[i * 8..i * 8 + 8];
                o[0] = v0;
                o[1] = v1;
                o[2..8].copy_from_slice(&idx[i * 6..i * 6 + 6]);
            }
            Ok(out)
        }
        4 => {
            if streams.len() != 2 || streams[0].len() != nb * 4 || streams[1].len() != nb * 12 {
                return Err("DDS1 BC5 stream geometry".into());
            }
            let (ep, idx) = (&streams[0], &streams[1]);
            let mut out = vec![0u8; nb * 16];
            let (mut px0, mut py0) = (0u8, 0u8);
            for i in 0..nb {
                let x0 = px0.wrapping_add(ep[i]);
                let x1 = x0.wrapping_add(ep[nb + i]);
                let y0 = py0.wrapping_add(ep[2 * nb + i]);
                let y1 = y0.wrapping_add(ep[3 * nb + i]);
                px0 = x0;
                py0 = y0;
                let o = &mut out[i * 16..i * 16 + 16];
                o[0] = x0;
                o[1] = x1;
                o[2..8].copy_from_slice(&idx[i * 12..i * 12 + 6]);
                o[8] = y0;
                o[9] = y1;
                o[10..16].copy_from_slice(&idx[i * 12 + 6..i * 12 + 12]);
            }
            Ok(out)
        }
        5 => {
            if streams.len() != 3
                || streams[0].len() != nb * 4
                || streams[1].len() != nb * 8
                || streams[2].len() != nb * 4
            {
                return Err("DDS1 BC2 stream geometry".into());
            }
            let (ep, alpha, cidx) = (&streams[0], &streams[1], &streams[2]);
            let mut out = vec![0u8; nb * 16];
            let (mut pc0_lo, mut pc0_hi) = (0u8, 0u8);
            for i in 0..nb {
                let c0_lo = pc0_lo.wrapping_add(ep[i]);
                let c0_hi = pc0_hi.wrapping_add(ep[nb + i]);
                let c0 = u16::from_le_bytes([c0_lo, c0_hi]);
                let dc = u16::from_le_bytes([ep[2 * nb + i], ep[3 * nb + i]]);
                let c1 = c0.wrapping_add(dc);
                pc0_lo = c0_lo;
                pc0_hi = c0_hi;
                let o = &mut out[i * 16..i * 16 + 16];
                o[0..8].copy_from_slice(&alpha[i * 8..i * 8 + 8]);
                o[8..10].copy_from_slice(&c0.to_le_bytes());
                o[10..12].copy_from_slice(&c1.to_le_bytes());
                o[12..16].copy_from_slice(&cidx[i * 4..i * 4 + 4]);
            }
            Ok(out)
        }
        6 => {
            if streams.len() != 2 || streams[0].len() != nb * 6 || streams[1].len() != nb * 10 {
                return Err("DDS1 BC7 stream geometry".into());
            }
            let (low, high) = (&streams[0], &streams[1]);
            let mut out = vec![0u8; nb * 16];
            for c in 0..6 {
                let mut prev = 0u8;
                let base = c * nb;
                for i in 0..nb {
                    let x = prev.wrapping_add(low[base + i]);
                    out[i * 16 + c] = x;
                    prev = x;
                }
            }
            for c in 0..10 {
                let base = c * nb;
                for i in 0..nb {
                    out[i * 16 + 6 + c] = high[base + i];
                }
            }
            Ok(out)
        }
        _ => Err("DDS1 unknown kind".into()),
    }
}

fn quick_incompressible(s: &[u8], lean: &Codec) -> bool {
    if s.len() < 65536 {
        return false;
    }
    let w = 4096usize;
    let mut samp = Vec::with_capacity(w * 4);
    for i in 0..4 {
        let off = (s.len() - w) * i / 3;
        samp.extend_from_slice(&s[off..off + w]);
    }
    let mut hist = [0u32; 256];
    for &b in &samp {
        hist[b as usize] += 1;
    }
    let n = samp.len() as f64;
    let mut ent = 0.0f64;
    for &c in &hist {
        if c > 0 {
            let p = c as f64 / n;
            ent -= p * p.log2();
        }
    }
    if ent < 7.88 {
        return false;
    }
    match lean.pack_r12(&samp) {
        Ok(z) => z.len().saturating_mul(1000) >= samp.len().saturating_mul(990),
        Err(_) => true,
    }
}

pub fn pack_dds1(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let (kind, hdr_len, blk_sz) = parse_dds_format(d)?;
    let rem = d.len().checked_sub(hdr_len)?;
    let nb = rem / blk_sz;
    if nb < 128 {
        return None;
    }
    let body_len = nb * blk_sz;
    let tail_len = rem - body_len;
    if tail_len > 65535 {
        return None;
    }
    let body = &d[hdr_len..hdr_len + body_len];
    let streams = split_blocks(body, kind);
    if streams.is_empty() {
        return None;
    }

    // Build chunk jobs across all streams (<= 8 MiB per chunk for parallel pack & unpack!)
    let fast = !strong || std::env::var_os("ASYM_FAST_BWT").is_some();
    let max_chunk = 8 << 20;
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new(); // (stream_idx, offset, len)
    for (si, st) in streams.iter().enumerate() {
        let mut off = 0usize;
        while off < st.len() {
            let len = (st.len() - off).min(max_chunk);
            jobs.push((si, off, len));
            off += len;
        }
    }

    let next_j = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nt = workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let jref = &jobs;
            let sref = &streams;
            let rref = &results;
            let nxt = &next_j;
            hs.push(sc.spawn(move || loop {
                let ji = nxt.fetch_add(1, Ordering::Relaxed);
                if ji >= jref.len() {
                    break;
                }
                let (si, off, len) = jref[ji];
                let slice = &sref[si][off..off + len];
                // Stream 1.. (pixel indices) can be pure high-entropy noise: skip BWT instantly if incompressible!
                let mut mode = 0u8;
                let mut best = slice.to_vec();
                if !(si > 0 && quick_incompressible(slice, lean)) {
                    let enc = if fast {
                        lean.pack_r12(slice)
                    } else {
                        lean.pack(full, slice, strong, gate)
                    };
                    if let Ok(z) = enc {
                        // Only accept compressed chunk if it saves at least 1% (avoids slow unpack for tiny gain!)
                        if z.len().saturating_mul(100) < slice.len().saturating_mul(99) {
                            mode = 1;
                            best = z;
                        }
                    }
                }
                *rref[ji].lock().unwrap() = Some((mode, best));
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
    out.push(kind);
    out.extend_from_slice(&(hdr_len as u16).to_le_bytes());
    out.extend_from_slice(&(tail_len as u16).to_le_bytes());
    out.extend_from_slice(&d[..hdr_len]);
    if tail_len > 0 {
        out.extend_from_slice(&d[hdr_len + body_len..]);
    }
    out.push(streams.len() as u8);
    out.extend_from_slice(&(jobs.len() as u16).to_le_bytes());
    for (ji, &(si, _, len)) in jobs.iter().enumerate() {
        let (mode, bytes) = results[ji].lock().unwrap().take()?;
        out.push(si as u8);
        out.push(mode);
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_dds1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 20 || &b[..4] != MAGIC || expected < MIN_DDS || expected > MAX_DDS {
        return Err("DDS1 header".into());
    }
    if u32le(b, 4).map(|x| x as usize) != Some(expected) {
        return Err("DDS1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("DDS1 crc")?;
    let kind = b[12];
    let hdr_len = u16le(b, 13) as usize;
    let tail_len = u16le(b, 15) as usize;
    let blk_sz = match kind {
        1 | 3 => 8usize,
        2 | 4 | 5 | 6 => 16usize,
        _ => return Err("DDS1 kind".into()),
    };
    if hdr_len != 128 && hdr_len != 148 {
        return Err("DDS1 hdr_len".into());
    }
    let mut p = 17usize;
    let hdr = b
        .get(p..p.checked_add(hdr_len).ok_or("DDS1 hdr ovf")?)
        .ok_or("DDS1 hdr trunc")?;
    p += hdr_len;
    let tail = b
        .get(p..p.checked_add(tail_len).ok_or("DDS1 tail ovf")?)
        .ok_or("DDS1 tail trunc")?;
    p += tail_len;
    if p + 3 > b.len() {
        return Err("DDS1 stream hdr trunc".into());
    }
    let n_streams = b[p] as usize;
    let n_jobs = u16le(b, p + 1) as usize;
    p += 3;
    if !(2..=3).contains(&n_streams) || n_jobs == 0 || n_jobs > 256 {
        return Err("DDS1 counts".into());
    }
    let body_len = expected
        .checked_sub(hdr_len)
        .and_then(|v| v.checked_sub(tail_len))
        .ok_or("DDS1 body len")?;
    if body_len % blk_sz != 0 {
        return Err("DDS1 body align".into());
    }
    let nb = body_len / blk_sz;

    struct DecJob<'a> {
        si: usize,
        mode: u8,
        raw_len: usize,
        comp: &'a [u8],
    }
    let mut jobs: Vec<DecJob<'_>> = Vec::with_capacity(n_jobs);
    for _ in 0..n_jobs {
        if p + 10 > b.len() {
            return Err("DDS1 job hdr trunc".into());
        }
        let si = b[p] as usize;
        let mode = b[p + 1];
        let raw_len = u32le(b, p + 2).ok_or("DDS1 rlen")? as usize;
        let comp_len = u32le(b, p + 6).ok_or("DDS1 clen")? as usize;
        p += 10;
        if si >= n_streams || mode > 1 || raw_len == 0 || raw_len > (16 << 20) {
            return Err("DDS1 job bounds".into());
        }
        let end = p.checked_add(comp_len).ok_or("DDS1 comp ovf")?;
        let comp = b.get(p..end).ok_or("DDS1 comp trunc")?;
        p = end;
        jobs.push(DecJob {
            si,
            mode,
            raw_len,
            comp,
        });
    }
    if p != b.len() {
        return Err("DDS1 trailing bytes".into());
    }

    let next_j = AtomicUsize::new(0);
    let decs: Vec<std::sync::Mutex<Option<R<Vec<u8>>>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nt = workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let jref = &jobs;
            let dref = &decs;
            let nxt = &next_j;
            hs.push(sc.spawn(move || loop {
                let ji = nxt.fetch_add(1, Ordering::Relaxed);
                if ji >= jref.len() {
                    break;
                }
                let job = &jref[ji];
                let res = match job.mode {
                    0 => {
                        if job.comp.len() == job.raw_len {
                            Ok(job.comp.to_vec())
                        } else {
                            Err("DDS1 raw mismatch".into())
                        }
                    }
                    1 => lean.decode(job.comp, job.raw_len),
                    _ => Err("DDS1 bad mode".into()),
                };
                *dref[ji].lock().unwrap() = Some(res);
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut streams: Vec<Vec<u8>> = vec![Vec::new(); n_streams];
    for (ji, job) in jobs.iter().enumerate() {
        let chunk = decs[ji]
            .lock()
            .unwrap()
            .take()
            .ok_or("DDS1 missing chunk")??;
        streams[job.si].extend_from_slice(&chunk);
    }

    let body = join_blocks(&streams, kind, nb)?;
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(hdr);
    out.extend_from_slice(&body);
    out.extend_from_slice(tail);
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("DDS1 CRC mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_join_all_6_bc_formats_bit_exact() {
        let kinds = [(1u8, 8usize), (2, 16), (3, 8), (4, 16), (5, 16), (6, 16)];
        for (kind, blk) in kinds {
            let nb = 257usize;
            let mut body = vec![0u8; nb * blk];
            let mut s = 0x12345678u32 ^ (kind as u32 * 997);
            for b in &mut body {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                *b = (s >> 24) as u8;
            }
            let streams = split_blocks(&body, kind);
            let rebuilt = join_blocks(&streams, kind, nb).unwrap();
            assert_eq!(body, rebuilt, "mismatch for DDS kind {}", kind);
        }
    }
}
