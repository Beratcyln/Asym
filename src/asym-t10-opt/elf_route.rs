//! Lossless ELF64/x86 section lanes, relocation/symbol table planes and reversible
//! relative-address rotation. No external codec. Geometry is validated before
//! allocation; all accepted payloads reconstruct exact original bytes.
use std::{fs::File, io::Read, path::PathBuf};
type E = (PathBuf, String, u64);
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const LANES: usize = 11;
const MAX_MEMBERS: usize = 128;
const MAX_SECS: usize = 256;
const MAX_SPANS: usize = 2 * MAX_SECS + 1;
const MAGIC: &[u8; 4] = b"ELF1";
fn u16le(d: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        d.get(p..p.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32le(d: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn u64le(d: &[u8], p: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        d.get(p..p.checked_add(8)?)?.try_into().ok()?,
    ))
}
fn put32(d: &mut Vec<u8>, v: usize) {
    d.extend_from_slice(&(v as u32).to_le_bytes())
}
fn header(d: &[u8], n: usize) -> Option<(usize, usize, usize, usize, u16)> {
    if n > CAP
        || n < 64
        || d.get(..7)? != b"\x7fELF\x02\x01\x01"
        || !matches!(u16le(d, 16)?, 2 | 3)
        || u32le(d, 20)? != 1
        || u16le(d, 52)? != 64
    {
        return None;
    }
    let mach = u16le(d, 18)?;
    if !matches!(mach, 62 | 183) {
        return None;
    }
    let off = usize::try_from(u64le(d, 40)?).ok()?;
    let ent = u16le(d, 58)? as usize;
    let num = u16le(d, 60)? as usize;
    let strid = u16le(d, 62)? as usize;
    if ent != 64
        || num == 0
        || num > MAX_SECS
        || strid >= num
        || off < 64
        || off.checked_add(num.checked_mul(ent)?)? > n
    {
        return None;
    }
    Some((off, ent, num, strid, mach))
}
fn elf_type(e: &E) -> R<Option<String>> {
    if e.2 < 4096 || e.2 > ((8 << 20) - 65536) {
        return Ok(None);
    }
    // Don't read all text or media files during planning. All actual ELF
    // members, including .so.N names, are validated by ELF magic and table geometry.
    let name = e.1.to_ascii_lowercase();
    if !name.contains(".so")
        && !name.ends_with(".elf")
        && !name.ends_with(".bin")
        && name.rsplit('/').next().unwrap_or("").contains('.')
    {
        return Ok(None);
    }
    let mut f = File::open(&e.0).map_err(|e| e.to_string())?;
    let mut b = [0u8; 64];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    let Some((_, _, _, _, mach)) = header(&b, e.2 as usize) else {
        return Ok(None);
    };
    // Prefer related native extension families; separate x86_64 vs ARM64 ABI cleanly.
    let arch = if mach == 183 { "arm64" } else { "x64" };
    let family = if name.contains("vtk") {
        "vtk"
    } else if name.contains("cpython") || name.contains(".abi3") {
        "python"
    } else {
        "native"
    };
    Ok(Some(format!("{arch}:{family}")))
}
/// Preserve preexisting groups. Only ELF singles move, in bounded bins.
pub fn arrange(entries: &mut Vec<E>, starts: &[usize], cap: usize, policy: u8) -> R<Vec<usize>> {
    if starts.len() != entries.len() || matches!(policy, 3 | 6) {
        return Ok(starts.to_vec());
    }
    let group_mib = std::env::var("ASYM_T_ELF_CAP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|x| matches!(x, 4 | 5 | 6 | 7 | 8))
        .unwrap_or(if policy >= 7 { 4 } else { 8 });
    let cap = cap.min(group_mib << 20);
    let mut bins: Vec<(Vec<usize>, usize, String)> = Vec::new();
    let mut plans = Vec::<Vec<usize>>::new();
    let mut p = 0usize;
    while p < entries.len() {
        let n = starts[p];
        if n == 0 || p + n > entries.len() {
            return Err("ELF plan geometry".into());
        }
        let key = if n == 1 && entries[p].2 + 65536 <= cap as u64 {
            elf_type(&entries[p])?
        } else {
            None
        };
        if let Some(k) = key {
            let len = entries[p].2 as usize;
            // Similar sections naturally align across different families as well.
            let best = bins
                .iter()
                .enumerate()
                .filter(|(_, b)| b.0.len() < MAX_MEMBERS && b.1 + len + 65536 <= cap)
                .max_by_key(|(_, b)| (b.2 == k, b.1))
                .map(|(i, _)| i);
            if let Some(i) = best {
                bins[i].0.push(p);
                bins[i].1 += len;
            } else {
                bins.push((vec![p], len, k))
            }
        } else {
            plans.push((p..p + n).collect())
        }
        p += n;
    }
    for (mut ids, _, _) in bins {
        // Deterministic family/name order in a lane; the manifest records this exact order.
        ids.sort_by_key(|&i| entries[i].1.clone());
        plans.push(ids)
    }
    plans.sort_by_key(|v| *v.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut st = vec![0; entries.len()];
    for ids in plans {
        st[out.len()] = ids.len();
        for i in ids {
            out.push(entries[i].clone())
        }
    }
    if out.len() != entries.len() {
        return Err("ELF plan lost members".into());
    }
    *entries = out;
    Ok(st)
}
#[derive(Clone, Copy, Debug)]
struct Span {
    lane: usize,
    mode: u8,
    size: usize,
}
fn append_span(out: &mut Vec<Span>, lane: usize, mode: u8, size: usize) {
    if size == 0 {
        return;
    }
    if mode == 0 {
        if let Some(s) = out.last_mut() {
            if s.mode == 0 && s.lane == lane {
                s.size += size;
                return;
            }
        }
    }
    out.push(Span { lane, mode, size });
}
fn sections(d: &[u8], normalized: bool) -> Option<Vec<Span>> {
    let (sh, ent, num, sid, mach) = header(d, d.len())?;
    let q = sh + sid * ent;
    let code_mode = if mach == 183 { 7u8 } else { 1u8 };
    if u32le(d, q + 4)? != 3 {
        return None;
    }
    let off = usize::try_from(u64le(d, q + 24)?).ok()?;
    let size = usize::try_from(u64le(d, q + 32)?).ok()?;
    let strs = d.get(off..off.checked_add(size)?)?;
    let mut ranges = Vec::<(usize, usize, usize, u8)>::new();
    for i in 1..num {
        let p = sh + i * ent;
        let typ = u32le(d, p + 4)?;
        if typ == 0 || typ == 8 {
            continue;
        } // SHT_NULL, NOBITS
        let at = usize::try_from(u64le(d, p + 24)?).ok()?;
        let len = usize::try_from(u64le(d, p + 32)?).ok()?;
        if len == 0 {
            continue;
        }
        let end = at.checked_add(len)?;
        if at < 64 || end > d.len() || (at < sh + num * ent && end > sh) {
            return None;
        }
        let ns = u32le(d, p)? as usize;
        let tmp = strs.get(ns..)?;
        let name = &tmp[..tmp.iter().position(|x| *x == 0)?];
        let flags = u64le(d, p + 8)?;
        let stride = usize::try_from(u64le(d, p + 56)?).ok()?;
        let (lane, m) = if flags & 4 != 0 {
            (1, code_mode)
        } else if typ == 4 && (stride == 24 && len % 24 == 0) {
            (2, 2)
        } else if typ == 9 && (stride == 16 && len % 16 == 0) {
            (2, 3)
        } else if matches!(typ, 2 | 11) && stride == 24 && len % 24 == 0 {
            (3, 4)
        } else if typ == 6 && stride == 16 && len % 16 == 0 {
            (4, 5)
        } else if typ == 3 {
            (5, 0)
        } else if matches!(typ, 14 | 15 | 16) && len % 8 == 0 {
            (4, 6)
        } else if name.starts_with(b".eh_frame") || name.starts_with(b".gcc_except") {
            (6, 0)
        } else if name.starts_with(b".rodata") {
            (7, 0)
        } else if flags & 1 != 0 {
            (8, 0)
        } else if name.starts_with(b".debug") || name.starts_with(b".zdebug") {
            (9, 0)
        } else {
            (10, 0)
        };
        ranges.push((at, end, lane, if normalized { m } else { 0 }));
    }
    ranges.sort_by_key(|r| r.0);
    let mut spans = Vec::new();
    let mut pos = 0;
    for (a, b, l, m) in ranges {
        if a < pos {
            return None;
        }
        append_span(&mut spans, 0, 0, a - pos);
        append_span(&mut spans, l, m, b - a);
        pos = b
    }
    append_span(&mut spans, 0, 0, d.len() - pos);
    if spans.is_empty() || spans.len() > MAX_SPANS || !spans.iter().any(|s| s.lane == 1) {
        return None;
    }
    Some(spans)
}
#[inline]
fn rotation(x: u32, b: u32, n: u32, inv: bool) -> u32 {
    if b == 0 || b > n || n as u64 + b as u64 > 1u64 << 32 {
        return x;
    }
    let high = 0u32.wrapping_sub(b);
    if inv {
        if x < n {
            x.wrapping_sub(b)
        } else if x >= high {
            x.wrapping_add(n)
        } else {
            x
        }
    } else if x < n - b || x >= high {
        x.wrapping_add(b)
    } else if x < n {
        x.wrapping_sub(n)
    } else {
        x
    }
}
fn opcode(d: &[u8], p: usize) -> Option<usize> {
    if p + 5 <= d.len() && matches!(d[p], 0xe8 | 0xe9) {
        return Some(p + 1);
    }
    if p + 6 <= d.len() && d[p] == 0x0f && (0x80..=0x8f).contains(&d[p + 1]) {
        return Some(p + 2);
    }
    // RIP-relative data addressing. Scan always skips 4 operand bytes,
    // irrespective of whether rotation changes them, making both passes identical.
    let mut q = p;
    for _ in 0..3 {
        if matches!(*d.get(q)?, 0x40..=0x4f | 0x66 | 0xf2 | 0xf3) {
            q += 1
        } else {
            break;
        }
    }
    let op = *d.get(q)?;
    let r = if op == 0x0f {
        if !matches!(
            *d.get(q + 1)?,
            0xb6 | 0xb7 | 0xbe | 0xbf | 0x10 | 0x11 | 0x28 | 0x29 | 0x6f | 0x7f
        ) {
            return None;
        }
        q + 2
    } else {
        if !matches!(
            op,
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
        ) {
            return None;
        }
        q + 1
    };
    if r + 5 <= d.len() && d[r] & 0xc7 == 5 {
        Some(r + 1)
    } else {
        None
    }
}
fn branch(d: &mut [u8], off: usize, n: usize, inv: bool) {
    let mut p = 0usize;
    let bound = (n + 65536) as u32;
    while p + 5 <= d.len() {
        if let Some(q) = opcode(d, p) {
            let end = q + 4;
            let x = u32le(d, q).unwrap();
            let y = rotation(x, (off + end) as u32, bound, inv);
            d[q..end].copy_from_slice(&y.to_le_bytes());
            p = end
        } else {
            p += 1
        }
    }
}
// 100% bijective/lossless ARM64 (AArch64) B/BL (imm26) and ADRP (imm21 page) PC-relative normalization
fn arm64_branch(d: &mut [u8], off: usize, inv: bool) {
    let mut p = 0usize;
    while p + 4 <= d.len() {
        let w = u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]);
        let pc = off + p;
        if (w & 0x7c00_0000) == 0x1400_0000 {
            let imm = w & 0x03ff_ffff;
            let step = (pc >> 2) as u32;
            let out_imm = if inv {
                imm.wrapping_sub(step)
            } else {
                imm.wrapping_add(step)
            } & 0x03ff_ffff;
            let nw = (w & 0xfc00_0000) | out_imm;
            d[p..p + 4].copy_from_slice(&nw.to_le_bytes());
        } else if (w & 0x9f00_0000) == 0x9000_0000 {
            let immlo = (w >> 29) & 3;
            let immhi = (w >> 5) & 0x7ffff;
            let imm = (immhi << 2) | immlo;
            let page = (pc >> 12) as u32;
            let out_imm = if inv {
                imm.wrapping_sub(page)
            } else {
                imm.wrapping_add(page)
            } & 0x1f_ffff;
            let nw = (w & 0x9f00_001f) | ((out_imm & 3) << 29) | (((out_imm >> 2) & 0x7ffff) << 5);
            d[p..p + 4].copy_from_slice(&nw.to_le_bytes());
        }
        p += 4;
    }
}
#[cfg(test)]
fn planes(d: &[u8], widths: &[(usize, bool)], inv: bool) -> Option<Vec<u8>> {
    let stride = widths.iter().map(|x| x.0).sum::<usize>();
    if stride == 0 || d.len() % stride != 0 {
        return None;
    }
    let n = d.len() / stride;
    let mut out = vec![0; d.len()];
    let (mut col, mut p) = (0, 0);
    for &(w, delta) in widths {
        if !matches!(w, 1 | 2 | 4 | 8) {
            return None;
        }
        let mut prev = 0u64;
        for i in 0..n {
            if inv {
                let mut v = 0u64;
                for j in 0..w {
                    v |= (d[p + j * n + i] as u64) << (8 * j)
                }
                if delta {
                    v = v.wrapping_add(prev);
                    prev = match w {
                        1 => v & 255,
                        2 => v & 65535,
                        4 => v & 0xffffffff,
                        _ => v,
                    };
                }
                out[i * stride + col..i * stride + col + w].copy_from_slice(&v.to_le_bytes()[..w]);
            } else {
                let mut b = [0u8; 8];
                b[..w].copy_from_slice(&d[i * stride + col..i * stride + col + w]);
                let v = u64::from_le_bytes(b);
                let z = if delta { v.wrapping_sub(prev) } else { v };
                prev = v;
                for j in 0..w {
                    out[p + j * n + i] = (z >> (8 * j)) as u8
                }
            }
        }
        p += n * w;
        col += w;
    }
    Some(out)
}
#[cfg(test)]
fn filter(d: &[u8], mode: u8, off: usize, n: usize, inv: bool) -> Option<Vec<u8>> {
    match mode {
        0 => Some(d.to_vec()),
        1 => {
            let mut q = d.to_vec();
            branch(&mut q, off, n, inv);
            Some(q)
        }
        7 => {
            let mut q = d.to_vec();
            arm64_branch(&mut q, off, inv);
            Some(q)
        }
        2 => planes(d, &[(8, true), (4, false), (4, false), (8, true)], inv), // Rela, split r_info type & sym
        3 => planes(d, &[(8, true), (4, false), (4, false)], inv),
        4 => planes(
            d,
            &[
                (4, true),
                (1, false),
                (1, false),
                (2, false),
                (8, true),
                (8, false),
            ],
            inv,
        ), // Sym
        5 => planes(d, &[(8, false), (8, false)], inv),
        6 => planes(d, &[(8, true)], inv),
        _ => None,
    }
}
// Fixed-width column transform, directly into the final destination. All
// widths and delta choices are compile-time constants at the call sites.
#[inline]
fn column<const W: usize, const D: bool>(
    src: &[u8],
    dst: &mut [u8],
    rows: usize,
    stride: usize,
    col: usize,
    plane: usize,
    inv: bool,
) {
    if !D {
        for k in 0..W {
            let a = plane + k * rows;
            if inv {
                for i in 0..rows {
                    dst[i * stride + col + k] = src[a + i]
                }
            } else {
                for i in 0..rows {
                    dst[a + i] = src[i * stride + col + k]
                }
            }
        }
    } else if inv {
        let mut prev = 0u64;
        for i in 0..rows {
            let mut v = 0u64;
            for k in 0..W {
                v |= (src[plane + k * rows + i] as u64) << (8 * k)
            }
            let z = v.wrapping_add(prev);
            let value = z.to_le_bytes();
            let at = i * stride + col;
            dst[at..at + W].copy_from_slice(&value[..W]);
            prev = if W == 8 {
                z
            } else {
                z & ((1u64 << (8 * W)) - 1)
            };
        }
    } else {
        let mut prev = 0u64;
        for i in 0..rows {
            let at = i * stride + col;
            let v = if W == 4 {
                u32::from_le_bytes(src[at..at + 4].try_into().unwrap()) as u64
            } else if W == 8 {
                u64::from_le_bytes(src[at..at + 8].try_into().unwrap())
            } else {
                let mut a = [0u8; 8];
                a[..W].copy_from_slice(&src[at..at + W]);
                u64::from_le_bytes(a)
            };
            let z = v.wrapping_sub(prev);
            prev = v;
            let b = z.to_le_bytes();
            for k in 0..W {
                dst[plane + k * rows + i] = b[k]
            }
        }
    }
}
fn filter_into(
    src: &[u8],
    dst: &mut [u8],
    mode: u8,
    off: usize,
    n: usize,
    inv: bool,
) -> Option<()> {
    if src.len() != dst.len() {
        return None;
    }
    match mode {
        0 => {
            dst.copy_from_slice(src);
            return Some(());
        }
        1 => {
            dst.copy_from_slice(src);
            branch(dst, off, n, inv);
            return Some(());
        }
        7 => {
            dst.copy_from_slice(src);
            arm64_branch(dst, off, inv);
            return Some(());
        }
        _ => {}
    }
    let stride = match mode {
        2 | 4 => 24,
        3 | 5 => 16,
        6 => 8,
        _ => return None,
    };
    if src.len() % stride != 0 {
        return None;
    }
    let rows = src.len() / stride;
    let (mut col, mut plane) = (0usize, 0usize);
    macro_rules! c {
        ($w:literal,$d:literal) => {{
            column::<$w, $d>(src, dst, rows, stride, col, plane, inv);
            col += $w;
            plane += $w * rows;
        }};
    }
    match mode {
        2 => {
            c!(8, true);
            c!(4, false);
            c!(4, false);
            c!(8, true)
        }
        3 => {
            c!(8, true);
            c!(4, false);
            c!(4, false)
        }
        4 => {
            c!(4, true);
            c!(1, false);
            c!(1, false);
            c!(2, false);
            c!(8, true);
            c!(8, false)
        }
        5 => {
            c!(8, false);
            c!(8, false)
        }
        6 => {
            c!(8, true)
        }
        _ => return None,
    }
    if col != stride || plane != src.len() {
        return None;
    }
    Some(())
}
fn geometry(s: &[usize], expected: usize) -> bool {
    s.len() > 0
        && s.len() <= MAX_MEMBERS
        && s.iter().all(|&n| n >= 64 && n <= CAP)
        && s.iter().try_fold(0usize, |a, &b| a.checked_add(b)) == Some(expected)
        && expected <= CAP
}
/// Byte streams of similar semantics cluster across ELF members.
#[cfg(test)]
fn transform_original(d: &[u8], sizes: &[usize], normalized: bool) -> Option<Vec<u8>> {
    if !geometry(sizes, d.len()) {
        return None;
    }
    let mut lanes: [Vec<u8>; LANES] = std::array::from_fn(|_| Vec::new());
    let mut out = b"ELT1".to_vec();
    put32(&mut out, sizes.len());
    let mut at = 0usize;
    for &n in sizes {
        let file = d.get(at..at.checked_add(n)?)?;
        let spec = sections(file, normalized)?;
        out.extend_from_slice(&(spec.len() as u16).to_le_bytes());
        let mut p = 0usize;
        for s in spec {
            out.push(s.lane as u8);
            out.push(s.mode);
            put32(&mut out, s.size);
            let q = filter(file.get(p..p.checked_add(s.size)?)?, s.mode, p, n, false)?;
            lanes[s.lane].extend(q);
            p += s.size;
        }
        if p != n {
            return None;
        }
        at += n;
    }
    if out.len().checked_add(d.len())? > CAP {
        return None;
    }
    for l in lanes {
        out.extend(l)
    }
    Some(out)
}
/// Prepare the identical ELT1 descriptor, then write each section directly
/// to its final lane; no per-section allocation or Vec growth.
fn transform(d: &[u8], sizes: &[usize], normalized: bool) -> Option<Vec<u8>> {
    if !geometry(sizes, d.len()) {
        return None;
    }
    let mut totals = [0usize; LANES];
    let mut specs = Vec::with_capacity(sizes.len());
    let mut head = b"ELT1".to_vec();
    put32(&mut head, sizes.len());
    let mut at = 0usize;
    for &n in sizes {
        let file = d.get(at..at.checked_add(n)?)?;
        let spec = sections(file, normalized)?;
        head.extend_from_slice(&(spec.len() as u16).to_le_bytes());
        let mut sum = 0usize;
        for r in &spec {
            head.push(r.lane as u8);
            head.push(r.mode);
            put32(&mut head, r.size);
            totals[r.lane] = totals[r.lane].checked_add(r.size)?;
            sum = sum.checked_add(r.size)?;
        }
        if sum != n {
            return None;
        }
        at += n;
        specs.push(spec)
    }
    let total = head.len().checked_add(d.len())?;
    if total > CAP {
        return None;
    }
    let mut cur = [0usize; LANES];
    let mut end = [0usize; LANES];
    let mut p = head.len();
    for l in 0..LANES {
        cur[l] = p;
        p = p.checked_add(totals[l])?;
        end[l] = p
    }
    if p != total {
        return None;
    }
    head.resize(total, 0);
    let mut at = 0usize;
    for (&n, spec) in sizes.iter().zip(specs) {
        let file = &d[at..at + n];
        let mut off = 0;
        for r in spec {
            let a = cur[r.lane];
            let b = a.checked_add(r.size)?;
            if b > end[r.lane] {
                return None;
            }
            let q = off + r.size;
            filter_into(&file[off..q], &mut head[a..b], r.mode, off, n, false)?;
            cur[r.lane] = b;
            off = q;
        }
        at += n;
    }
    if cur != end {
        return None;
    }
    Some(head)
}
fn inverse(t: &[u8], sizes: &[usize], expected: usize) -> R<Vec<u8>> {
    if !geometry(sizes, expected)
        || t.len() > CAP
        || t.get(..4) != Some(b"ELT1")
        || u32le(t, 4) != Some(sizes.len() as u32)
    {
        return Err("ELF transform header".into());
    }
    let mut p = 8;
    let mut spec = Vec::with_capacity(sizes.len());
    let mut totals = [0usize; LANES];
    for &n in sizes {
        let count = u16le(t, p).ok_or("ELF member truncated")? as usize;
        p += 2;
        if count == 0 || count > MAX_SPANS {
            return Err("ELF span count".into());
        }
        let mut spans = Vec::with_capacity(count);
        let mut sum = 0usize;
        for _ in 0..count {
            let lane = *t.get(p).ok_or("ELF span lane")? as usize;
            let mode = *t.get(p + 1).ok_or("ELF span mode")?;
            let size = u32le(t, p + 2).ok_or("ELF span size")? as usize;
            p += 6;
            if lane >= LANES || mode > 7 || size == 0 || size > n {
                return Err("ELF span bounds".into());
            }
            sum = sum.checked_add(size).ok_or("ELF span overflow")?;
            if sum > n {
                return Err("ELF member overflow".into());
            }
            totals[lane] = totals[lane].checked_add(size).ok_or("ELF lane overflow")?;
            spans.push(Span { lane, mode, size })
        }
        if sum != n {
            return Err("ELF member sum".into());
        }
        spec.push(spans)
    }
    if t.len().checked_sub(p) != Some(expected) {
        return Err("ELF lane geometry".into());
    }
    let mut curs = [0usize; LANES];
    let mut ends = [0usize; LANES];
    for i in 0..LANES {
        curs[i] = p;
        p = p.checked_add(totals[i]).ok_or("ELF total overflow")?;
        ends[i] = p
    }
    if p != t.len() {
        return Err("ELF lane size".into());
    }
    let mut output = vec![0; expected];
    let mut write = 0usize;
    // Member outputs are disjoint, even though their input spans share lanes.
    // Compute per-member cursors once and split work at a raw-size boundary.
    if std::env::var_os("ASYM_T3_ELF_INV_PAR").as_deref() != Some(std::ffi::OsStr::new("0"))
        && sizes.len() >= 4
        && expected >= 2 << 20
    {
        let mut starts = Vec::with_capacity(sizes.len());
        let mut next = curs;
        let mut out_off = 0usize;
        let mut mid = 1usize;
        let mut mid_off = 0usize;
        let mut closest = usize::MAX;
        for (i, (&n, spans)) in sizes.iter().zip(&spec).enumerate() {
            if i > 0 && out_off.abs_diff(expected / 2) < closest {
                closest = out_off.abs_diff(expected / 2);
                mid = i;
                mid_off = out_off;
            }
            starts.push(next);
            for s in spans {
                next[s.lane] = next[s.lane]
                    .checked_add(s.size)
                    .ok_or("ELF parallel cursor")?;
                if next[s.lane] > ends[s.lane] {
                    return Err("ELF parallel lane bounds".into());
                }
            }
            out_off = out_off.checked_add(n).ok_or("ELF parallel output")?;
        }
        if next != ends || out_off != expected {
            return Err("ELF parallel geometry".into());
        }
        let run = |first: usize, last: usize, out: &mut [u8]| -> R<()> {
            let mut write = 0usize;
            for i in first..last {
                let n = sizes[i];
                let mut off = 0usize;
                let mut cur = starts[i];
                for s in &spec[i] {
                    let a = cur[s.lane];
                    let b = a.checked_add(s.size).ok_or("ELF span range")?;
                    let z = write.checked_add(s.size).ok_or("ELF write range")?;
                    filter_into(
                        t.get(a..b).ok_or("ELF span slice")?,
                        out.get_mut(write..z).ok_or("ELF output slice")?,
                        s.mode,
                        off,
                        n,
                        true,
                    )
                    .ok_or("ELF inverse parallel")?;
                    cur[s.lane] = b;
                    write = z;
                    off += s.size;
                }
            }
            if write != out.len() {
                return Err("ELF parallel terminal".into());
            }
            Ok(())
        };
        let (left, right) = output.split_at_mut(mid_off);
        std::thread::scope(|scope| -> R<()> {
            match std::thread::Builder::new().spawn_scoped(scope, || run(0, mid, left)) {
                Ok(h) => {
                    run(mid, sizes.len(), right)?;
                    h.join().map_err(|_| "ELF inverse worker")??;
                    Ok(())
                }
                Err(_) => Err("ELF inverse thread creation".into()),
            }
        })?;
        return Ok(output);
    }
    for (&n, spans) in sizes.iter().zip(spec) {
        let mut off = 0;
        for s in spans {
            let a = curs[s.lane];
            let b = a.checked_add(s.size).ok_or("ELF cursor overflow")?;
            if b > ends[s.lane] {
                return Err("ELF lane exhausted".into());
            }
            let z = write.checked_add(s.size).ok_or("ELF output overflow")?;
            filter_into(
                &t[a..b],
                output.get_mut(write..z).ok_or("ELF output bounds")?,
                s.mode,
                off,
                n,
                true,
            )
            .ok_or("ELF bad inverse filter")?;
            curs[s.lane] = b;
            off += s.size;
            write = z;
        }
    }
    if curs != ends || write != expected {
        return Err("ELF inverse length".into());
    }
    Ok(output)
}

// T3: retain the wide cross-file semantic transform, but code the executable
// lane and all non-code lanes as two independent jobs. This combines the
// wide dictionary's ratio with the short job's parallel pack/open scheduling.
fn code_span(t: &[u8]) -> Option<(usize, usize)> {
    if t.get(..4) != Some(b"ELT1") {
        return None;
    }
    let n = u32le(t, 4)? as usize;
    if n == 0 || n > MAX_MEMBERS {
        return None;
    }
    let mut p = 8;
    let mut totals = [0usize; LANES];
    for _ in 0..n {
        let c = u16le(t, p)? as usize;
        p += 2;
        if c == 0 || c > MAX_SPANS {
            return None;
        }
        for _ in 0..c {
            let lane = *t.get(p)? as usize;
            let len = u32le(t, p + 2)? as usize;
            p += 6;
            if lane >= LANES || len == 0 {
                return None;
            }
            totals[lane] = totals[lane].checked_add(len)?;
        }
    }
    if totals.iter().try_fold(p, |a, &b| a.checked_add(b)) != Some(t.len()) {
        return None;
    }
    let a = p.checked_add(totals[0])?;
    let b = a.checked_add(totals[1])?;
    Some((a, b))
}
fn split_encode<F>(t: &[u8], limit: usize, pack: &F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    let (a, b) = code_span(t)?;
    let ctx = |var: &str, default| {
        std::env::var(var)
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 94 | 102 | 108 | 110 | 112 | 116 | 126..=137))
            .unwrap_or(default)
    };
    split_encode_range(
        t,
        a,
        b,
        limit,
        ctx("ASYM_T3_CODE_CONTEXT", 112),
        ctx("ASYM_T3_REST_CONTEXT", 133),
        pack,
    )
}
pub(crate) fn split_encode_range<F>(
    t: &[u8],
    a: usize,
    b: usize,
    limit: usize,
    cc: u8,
    rc: u8,
    pack: &F,
) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    let code = t.get(a..b)?;
    let rest_len = t.len().checked_sub(code.len())?;
    if code.len() < 256 * 1024 || rest_len < 256 * 1024 || t.len() < 1024 * 1024 {
        return None;
    }
    let mut rest = Vec::with_capacity(rest_len);
    rest.extend_from_slice(&t[..a]);
    rest.extend_from_slice(&t[b..]);
    let price = |code: bool| {
        let var = if t.starts_with(b"PGO1") {
            if code {
                "ASYM_T3_PE_CODE_BONUS"
            } else {
                "ASYM_T3_PE_REST_BONUS"
            }
        } else {
            if code {
                "ASYM_T3_ELF_CODE_BONUS"
            } else {
                "ASYM_T3_ELF_REST_BONUS"
            }
        };
        std::env::var(var)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v <= 40)
    };
    let cp = price(true);
    let rp = price(false);
    let run = |d: &[u8], cx: u8, pr: Option<usize>| -> Option<(u8, Vec<u8>)> {
        if let Some(q) = crate::match9::encode_pe_routed_priced_hint(
            d,
            &[],
            4,
            d.len(),
            9,
            cx,
            pr,
            |q| pack(q),
            t.starts_with(b"PGO1"),
        ) {
            return Some((2, q));
        }
        if let Some(q) = pack(d).filter(|q| q.len() < d.len()) {
            Some((1, q))
        } else {
            Some((0, d.to_vec()))
        }
    };
    let ((ck, c), (rk, r)) = std::thread::scope(|scope| -> Option<_> {
        match std::thread::Builder::new().spawn_scoped(scope, || run(code, cc, cp)) {
            Ok(h) => {
                let r = run(&rest, rc, rp)?;
                Some((h.join().ok()??, r))
            }
            Err(_) => Some((run(code, cc, cp)?, run(&rest, rc, rp)?)),
        }
    })?;
    let n = 16usize.checked_add(c.len())?.checked_add(r.len())?;
    if n >= limit {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    put32(&mut out, a);
    put32(&mut out, code.len());
    put32(&mut out, c.len());
    out.extend_from_slice(&[ck, rk, 0, 0]);
    out.extend(c);
    out.extend(r);
    if std::env::var_os("ASYM_R_ELF_TRACE").is_some() {
        eprintln!(
            "ELF_SPLIT code={} rest={} stored={} contexts={}/{}",
            code.len(),
            rest_len,
            n,
            cc,
            rc
        );
    }
    Some(out)
}
fn split_decode<F>(d: &[u8], n: usize, unpack: &F) -> R<Vec<u8>>
where
    F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
{
    let (out, a, b) = split_decode_range(d, n, unpack)?;
    if code_span(&out) != Some((a, b)) {
        return Err("ELF split lane geometry".into());
    }
    Ok(out)
}
pub(crate) fn split_decode_range<F>(d: &[u8], n: usize, unpack: &F) -> R<(Vec<u8>, usize, usize)>
where
    F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
{
    if d.len() < 16 || d[14..16] != [0, 0] {
        return Err("ELF split header".into());
    }
    let a = u32le(d, 0).ok_or("ELF split a")? as usize;
    let c_len = u32le(d, 4).ok_or("ELF split raw")? as usize;
    let stored = u32le(d, 8).ok_or("ELF split stored")? as usize;
    let r_len = n.checked_sub(c_len).ok_or("ELF split size")?;
    if a > r_len || c_len == 0 || r_len == 0 || stored > d.len() - 16 {
        return Err("ELF split bounds".into());
    }
    let c = &d[16..16 + stored];
    let r = &d[16 + stored..];
    let run = |kind: u8, b: &[u8], len: usize| -> R<Vec<u8>> {
        if len > CAP || b.is_empty() || b.len() > len {
            return Err("ELF split chunk bounds".into());
        }
        match kind {
            0 if b.len() == len => Ok(b.to_vec()),
            1 if b.len() < len => unpack(b, len),
            2 if b.len() < len => crate::match9::decode_with(b, len, &[], |q, k| unpack(q, k)),
            _ => Err("ELF split codec".into()),
        }
    };
    let (code, rest) = std::thread::scope(|scope| -> R<_> {
        match std::thread::Builder::new().spawn_scoped(scope, || run(d[12], c, c_len)) {
            Ok(h) => {
                let r = run(d[13], r, r_len)?;
                let c = h.join().map_err(|_| "ELF split worker")??;
                Ok((c, r))
            }
            Err(_) => Ok((run(d[12], c, c_len)?, run(d[13], r, r_len)?)),
        }
    })?;
    if code.len() != c_len || rest.len() != r_len {
        return Err("ELF split output size".into());
    }
    let mut out = Vec::with_capacity(n);
    out.extend_from_slice(&rest[..a]);
    out.extend_from_slice(&code);
    out.extend_from_slice(&rest[a..]);
    Ok((out, a, a + c_len))
}
/// Operating mode 1: normalize + native; 2: also test existing dictionary
/// matcher against actual incumbent; 3: like mode2 but no regrouping; 4:
/// section lanes alone (no branch/table normalization), plus matcher.
/// 5/6: matcher first (grouped/individual). 7/8: 4MiB grouping,
/// respectively native+matcher compare or matcher-first.
pub fn encode<F>(d: &[u8], sizes: &[usize], policy: u8, pack: F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    if policy == 0 || policy > 8 || d.len() < 4096 {
        return None;
    }
    let start = std::time::Instant::now();
    let t = transform(d, sizes, policy != 4)?;
    let transform_ns = start.elapsed().as_nanos();
    // Candidate body must be smaller than raw and under exact existing codec cap.
    // 1..4 preserve the previous exact candidate ordering; 5/6 test a
    // matcher-first experiment and run native only if the matcher fails.
    // 7/8 use 4MiB groups instead of 8MiB; 8 is matcher-first.
    let lim = d.len().checked_sub(9)?;
    if crate::t3_split_allowed() && std::env::var_os("ASYM_T3_ELF_SPLIT").is_some() {
        if let Some(v) = split_encode(&t, lim, &pack) {
            let mut out = MAGIC.to_vec();
            out.push(3);
            put32(&mut out, t.len());
            out.extend(v);
            return Some(out);
        }
    }
    let mut native_ns = 0;
    let mut match_ns = 0;
    let mut native_len = 0;
    let mut match_len = 0;
    let mut kind = 1u8;
    let first = matches!(policy, 5 | 6 | 8);
    let mut best = if !first {
        let t0 = std::time::Instant::now();
        let b = pack(&t).filter(|q| q.len() < lim);
        native_ns = t0.elapsed().as_nanos();
        native_len = b.as_ref().map_or(0, Vec::len);
        b
    } else {
        None
    };
    if policy >= 2 {
        let bound = best.as_ref().map_or(lim, Vec::len);
        let t0 = std::time::Instant::now();
        let ctx = std::env::var("ASYM_S_ELF_CONTEXT")
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 94 | 102 | 108 | 110 | 112 | 116 | 118 | 126..=137))
            .unwrap_or(94);
        if let Some(z) = crate::match9::encode_pe_routed(&t, &[], 4, bound, 9, ctx, |q| pack(q)) {
            if z.len() < bound {
                match_len = z.len();
                best = Some(z);
                kind = 2;
            }
        }
        match_ns = t0.elapsed().as_nanos();
    }
    if first && best.is_none() {
        let t0 = std::time::Instant::now();
        best = pack(&t).filter(|q| q.len() < lim);
        native_ns = t0.elapsed().as_nanos();
        native_len = best.as_ref().map_or(0, Vec::len);
    }
    if std::env::var_os("ASYM_R_ELF_TRACE").is_some() {
        eprintln!("ELF_TRACE raw={} members={} transformed={} mode={} transform_ns={} native_ns={} native_len={} match_ns={} match_len={}",d.len(),sizes.len(),t.len(),kind,transform_ns,native_ns,native_len,match_ns,match_len)
    }
    let best = best?;
    let mut out = MAGIC.to_vec();
    out.push(kind);
    put32(&mut out, t.len());
    out.extend(best);
    (out.len() < d.len()).then_some(out)
}
pub fn decode<F>(b: &[u8], sizes: &[usize], expected: usize, unpack: F) -> R<Vec<u8>>
where
    F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
{
    if b.len() < 10
        || b.len() >= expected
        || b.get(..4) != Some(MAGIC)
        || !geometry(sizes, expected)
    {
        return Err("ELF envelope header".into());
    }
    let n = u32le(b, 5).ok_or("ELF transform size")? as usize;
    if n < expected || n > CAP || n - expected > 8 + sizes.len() * (2 + 6 * MAX_SPANS) {
        return Err("ELF transform envelope bound".into());
    }
    let start = std::time::Instant::now();
    let t = match b[4] {
        1 => unpack(&b[9..], n)?,
        2 => crate::match9::decode_with(&b[9..], n, &[], |q, k| unpack(q, k))?,
        3 => split_decode(&b[9..], n, &unpack)?,
        _ => return Err("ELF codec selector".into()),
    };
    let decode_ns = start.elapsed().as_nanos();
    if t.len() != n {
        return Err("ELF transform size mismatch".into());
    }
    let t0 = std::time::Instant::now();
    let out = inverse(&t, sizes, expected);
    if std::env::var_os("ASYM_R_ELF_TRACE").is_some() {
        eprintln!(
            "ELF_OPEN_TRACE raw={} members={} codec={} decode_ns={} inverse_ns={}",
            expected,
            sizes.len(),
            b[4],
            decode_ns,
            t0.elapsed().as_nanos()
        )
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rotation() {
        for n in [200, 20000, 2500000] {
            for b in [1, 10, n / 2, n] {
                for v in [
                    0,
                    1,
                    n - 1,
                    n,
                    u32::MAX - b,
                    u32::MAX - b + 1,
                    u32::MAX - 1,
                    u32::MAX,
                ] {
                    assert_eq!(rotation(rotation(v, b, n, false), b, n, true), v)
                }
            }
        }
    }
    #[test]
    fn tables_exact() {
        let mut x = 42u32;
        for m in 2..=6 {
            let stride = match m {
                2 | 4 => 24,
                3 | 5 => 16,
                _ => 8,
            };
            let raw = (0..stride * 513)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    x as u8
                })
                .collect::<Vec<_>>();
            let t = filter(&raw, m, 0, raw.len(), false).unwrap();
            assert_eq!(filter(&t, m, 0, raw.len(), true).unwrap(), raw)
        }
    }
    #[test]
    fn real_elf_if_available() {
        let path = "/bin/ls";
        if let Ok(d) = std::fs::read(path) {
            if let Some(t) = transform(&d, &[d.len()], true) {
                assert_eq!(inverse(&t, &[d.len()], d.len()).unwrap(), d);
                for n in [0, 4, 8, 16, t.len() - 1] {
                    assert!(inverse(&t[..n], &[d.len()], d.len()).is_err())
                }
            }
        }
    }
}
#[cfg(test)]
mod corpus_tests {
    use super::*;
    #[test]
    fn fresh_corpus_transforms() {
        let Some(root) = std::env::var_os("ASYM_ELF_TEST_CORPUS") else {
            return;
        };
        for lab in ["JJ3-fresh-no-photo", "KK3-fresh-media"] {
            let mut entries = std::fs::read_dir(PathBuf::from(&root).join(lab).join("input"))
                .unwrap()
                .filter_map(|x| x.ok())
                .filter_map(|x| {
                    let name = x.file_name().to_string_lossy().into_owned();
                    if !name.starts_with("elf-") {
                        return None;
                    }
                    Some((x.path(), name, x.metadata().unwrap().len()))
                })
                .collect::<Vec<_>>();
            entries.sort_by_key(|x| x.1.clone());
            let count = entries.len();
            let starts = arrange(&mut entries, &vec![1; count], 8 << 20, 2).unwrap();
            let mut p = 0;
            let mut groups = 0;
            let mut good = 0;
            while p < count {
                let n = starts[p];
                assert!(n > 0);
                let mut sizes = Vec::new();
                let mut d = Vec::new();
                for e in &entries[p..p + n] {
                    let bytes = std::fs::read(&e.0).unwrap();
                    sizes.push(bytes.len());
                    d.extend(bytes)
                }
                let t = transform(&d, &sizes, true).unwrap_or_else(|| {
                    panic!(
                        "transform {lab} {p} {n} names: {:?}",
                        entries[p..p + n].iter().map(|e| &e.1).collect::<Vec<_>>()
                    )
                });
                assert_eq!(t, transform_original(&d, &sizes, true).unwrap());
                assert_eq!(inverse(&t, &sizes, d.len()).unwrap(), d);
                assert!(inverse(&t[..t.len() - 1], &sizes, d.len()).is_err());
                good += n;
                groups += 1;
                p += n;
            }
            println!("{lab}: {good}/{count} exact inputs, {groups} grouped frames");
            assert_eq!(good, count);
        }
    }
}
#[cfg(test)]
mod t3_split_tests {
    use super::*;
    #[test]
    fn exact_split_and_corrupt_geometry() {
        let n = 1024 * 1024;
        let mut t = b"ELT1".to_vec();
        put32(&mut t, 1);
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&[1, 0]);
        put32(&mut t, 512 * 1024);
        t.extend_from_slice(&[3, 0]);
        put32(&mut t, 512 * 1024);
        t.extend((0..n).map(|i| ((i / 33) % 37) as u8));
        let (a, b) = code_span(&t).unwrap();
        let enc = split_encode_range(&t, a, b, t.len(), 112, 133, &|_| None).unwrap();
        let (out, x, y) =
            split_decode_range(&enc, t.len(), &|_, _| Err("native unexpected".into())).unwrap();
        assert_eq!((x, y), (a, b));
        assert_eq!(out, t);
        for n in [0, 3, 15, enc.len() - 1] {
            assert!(
                split_decode_range(&enc[..n], t.len(), &|_, _| Err("native unexpected".into()))
                    .is_err()
            )
        }
        let mut bad = enc.clone();
        bad[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(
            split_decode_range(&bad, t.len(), &|_, _| Err("native unexpected".into())).is_err()
        );
    }
}
