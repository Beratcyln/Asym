use crate::{filters, match9, pe9};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};
type R<T> = Result<T, String>;
type Entry = (PathBuf, String, u64);
const CAP: usize = 16 << 20;
const MAX_GROUP: usize = 8 << 20;
const MAX_MEMBERS: usize = 32;
const MIN_MEMBER: usize = 64 << 10;
const MAX_MEMBER: usize = 2 << 20;
const MIN_GROUP: usize = 128 << 10;
const HEADER: usize = 9;
fn le16(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?))
}
fn le32(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?))
}
fn p32(b: &mut Vec<u8>, v: usize) {
    b.extend_from_slice(&(v as u32).to_le_bytes())
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    machine: u16,
    managed: bool,
    dll: bool,
    family: String,
}
struct Candidate {
    id: usize,
    size: usize,
    h: [f32; 256],
}
struct Bin {
    ids: Vec<usize>,
    size: usize,
    h: [f32; 256],
}
fn family(name: &str) -> String {
    let n = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let n = n
        .split_once('-')
        .filter(|(a, _)| !a.is_empty() && a.bytes().all(|x| x.is_ascii_digit()))
        .map_or(n.as_str(), |(_, x)| x);
    let stem = n.rsplit_once('.').map_or(n, |(x, _)| x);
    if let Some(v) = stem.strip_suffix(".resources") {
        return format!("res:{v}");
    }
    stem.split('.').next().unwrap_or(stem).to_owned()
}
fn header(b: &[u8]) -> Option<(u16, bool, bool)> {
    if !b.starts_with(b"MZ") {
        return None;
    }
    let p = le32(b, 0x3c)? as usize;
    if b.get(p..p.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let machine = le16(b, p + 4)?;
    if !matches!(machine, 0x14c | 0x8664) {
        return None;
    }
    let sections = le16(b, p + 6)?;
    if sections == 0 || sections > 96 {
        return None;
    }
    let opt = le16(b, p + 20)? as usize;
    let ch = le16(b, p + 22)?;
    let o = p + 24;
    let end = o.checked_add(opt)?;
    if end > b.len() {
        return None;
    }
    let (dir, count) = match le16(b, o)? {
        0x10b => (96, 92),
        0x20b => (112, 108),
        _ => return None,
    };
    if opt < dir {
        return None;
    }
    let nr = le32(b, o + count)?;
    let managed = nr > 14
        && opt >= dir + 15 * 8
        && le32(b, o + dir + 14 * 8)? != 0
        && le32(b, o + dir + 14 * 8 + 4)? >= 72;
    Some((machine, managed, ch & 0x2000 != 0))
}
// PYD is a Windows DLL extension, but the name alone is not sufficient.
// Opt in at packing only. Existing archives and normalized-history rules
// are unchanged; group membership is already explicit in their manifests.
pub fn pyd_fast() -> bool {
    std::env::var_os("ASYM_PYD_FAST").as_deref() == Some(std::ffi::OsStr::new("1"))
}
pub fn pyd_enabled() -> bool {
    std::env::var_os("ASYM_PE_PYD").as_deref() == Some(std::ffi::OsStr::new("1"))
}
fn is_pyd(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("pyd") && pyd_enabled()
}
fn is_pe_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe" | "dll" | "sys" | "efi" | "mui" | "cpl" | "ocx" | "ax" | "drv" | "scr"
    ) || is_pyd(ext)
}
fn pyd_header(b: &[u8], size: usize) -> Option<(u16, bool, bool)> {
    let h = header(b)?;
    if !h.2 {
        return None;
    } // DLL characteristic required
    let p = le32(b, 60)? as usize;
    if p < 64 {
        return None;
    }
    let opt = le16(b, p + 20)? as usize;
    let count = le16(b, p + 6)? as usize;
    let o = p.checked_add(24)?;
    let magic = le16(b, o)?;
    if !matches!((h.0, magic), (0x14c, 0x10b) | (0x8664, 0x20b)) {
        return None;
    }
    let table = o.checked_add(opt)?;
    let end = table.checked_add(count.checked_mul(40)?)?;
    if end > b.len() || end > size {
        return None;
    }
    let mut spans = Vec::new();
    for i in 0..count {
        let q = table + 40 * i;
        let n = le32(b, q + 16)? as usize;
        if n == 0 {
            continue;
        }
        let a = le32(b, q + 20)? as usize;
        if a < end || a > size || n > size - a {
            return None;
        }
        spans.push((a, a + n));
    }
    if spans.is_empty() {
        return None;
    }
    spans.sort_unstable();
    if spans.windows(2).any(|x| x[0].1 > x[1].0) {
        return None;
    }
    Some(h)
}
fn entry_header(b: &[u8], size: usize, ext: &str) -> Option<(u16, bool, bool)> {
    if ext.eq_ignore_ascii_case("pyd") {
        pyd_header(b, size)
    } else {
        header(b)
    }
}
fn classify(x: &Entry, cap: usize) -> R<Option<(Key, Candidate)>> {
    let size = usize::try_from(x.2).map_err(|_| "PE size")?;
    if !(MIN_MEMBER..=MAX_MEMBER.min(cap / 2)).contains(&size) {
        return Ok(None);
    }
    let ext = x.1.rsplit('.').next().unwrap_or("");
    if !is_pe_ext(ext) {
        return Ok(None);
    }
    let mut f = File::open(&x.0).map_err(|e| e.to_string())?;
    let mut prefix = vec![0; size.min(65536)];
    f.read_exact(&mut prefix).map_err(|e| e.to_string())?;
    let Some((machine, managed, dll)) = entry_header(&prefix, size, ext) else {
        return Ok(None);
    };
    let mut h = [0f32; 256];
    let mut total = 0usize;
    for q in 1..=3 {
        let pos = (size - 4096) * q / 4;
        let mut b = [0u8; 4096];
        f.seek(SeekFrom::Start(pos as u64))
            .map_err(|e| e.to_string())?;
        f.read_exact(&mut b).map_err(|e| e.to_string())?;
        for x in b {
            h[x as usize] += 1.;
            total += 1
        }
    }
    let mut ent = 0.;
    for p in &mut h {
        *p /= total as f32;
        if *p > 0. {
            ent -= *p * p.log2();
        }
    }
    if ent > 7.5 {
        return Ok(None);
    }
    Ok(Some((
        Key {
            machine,
            managed,
            dll,
            family: family(&x.1),
        },
        Candidate { id: 0, size, h },
    )))
}
fn emit(b: Bin, plans: &mut Vec<(Vec<usize>, bool)>) {
    if b.ids.len() >= 2 && b.size >= MIN_GROUP {
        plans.push((b.ids, true))
    } else {
        for id in b.ids {
            plans.push((vec![id], false))
        }
    }
}
// Preserve existing text groups and apply PE grouping only to singleton entries.
pub fn arrange(
    entries: &mut Vec<Entry>,
    starts: &[usize],
    cap: usize,
) -> R<(Vec<usize>, Vec<bool>)> {
    let cap = cap.min(MAX_GROUP);
    if starts.len() != entries.len() || cap < MIN_GROUP {
        return Ok((starts.to_vec(), vec![false; entries.len()]));
    }
    let mut fam = BTreeMap::<Key, Vec<Candidate>>::new();
    let mut plans = Vec::<(Vec<usize>, bool)>::new();
    let mut i = 0;
    while i < entries.len() {
        let n = starts[i];
        if n == 0 || n > entries.len() - i {
            return Err("PE group plan".into());
        }
        if n > 1 {
            plans.push(((i..i + n).collect(), false));
            i += n;
            continue;
        }
        if let Some((k, mut c)) = classify(&entries[i], cap)? {
            c.id = i;
            fam.entry(k).or_default().push(c)
        } else {
            plans.push((vec![i], false))
        }
        i += 1
    }
    for (key, mut cs) in fam {
        cs.sort_by(|a, b| entries[a.id].1.cmp(&entries[b.id].1));
        let mut bins: Vec<Bin> = Vec::new();
        for c in cs {
            let mut best = None;
            let mut dist = if key.managed { 0.24 } else { 0.16 };
            for (i, b) in bins.iter().enumerate() {
                if b.size + c.size > cap || b.ids.len() >= MAX_MEMBERS {
                    continue;
                }
                let d =
                    b.h.iter()
                        .zip(c.h.iter())
                        .map(|(x, y)| (x - y).abs())
                        .sum::<f32>()
                        * 0.5;
                if d <= dist {
                    best = Some(i);
                    dist = d
                }
            }
            if let Some(i) = best {
                let b = &mut bins[i];
                let n = b.size + c.size;
                let a = b.size as f32 / n as f32;
                for j in 0..256 {
                    b.h[j] = b.h[j] * a + c.h[j] * (1. - a)
                }
                b.size = n;
                b.ids.push(c.id)
            } else {
                if bins.len() == 4 {
                    let i = bins
                        .iter()
                        .enumerate()
                        .max_by_key(|(i, b)| (b.size, std::cmp::Reverse(*i)))
                        .unwrap()
                        .0;
                    emit(bins.remove(i), &mut plans)
                }
                bins.push(Bin {
                    ids: vec![c.id],
                    size: c.size,
                    h: c.h,
                })
            }
        }
        for b in bins {
            emit(b, &mut plans)
        }
    }
    plans.sort_by_key(|(p, _)| *p.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut gs = vec![0; entries.len()];
    let mut pg = vec![false; entries.len()];
    let mut seen = vec![false; entries.len()];
    for (ids, pe) in plans {
        gs[out.len()] = ids.len();
        pg[out.len()] = pe;
        for id in ids {
            if seen[id] {
                return Err("duplicate PE group".into());
            }
            seen[id] = true;
            out.push(entries[id].clone())
        }
    }
    if out.len() != entries.len() || seen.iter().any(|&x| !x) {
        return Err("incomplete PE group".into());
    }
    *entries = out;
    Ok((gs, pg))
}
fn geometry(sizes: &[usize], expected: usize) -> bool {
    sizes.len() >= 2
        && sizes.len() <= MAX_MEMBERS
        && sizes
            .iter()
            .all(|&n| (MIN_MEMBER..=MAX_MEMBER).contains(&n))
        && sizes.iter().try_fold(0usize, |a, &n| a.checked_add(n)) == Some(expected)
        && expected <= MAX_GROUP
}
pub fn transform(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
    if !geometry(sizes, d.len()) {
        return None;
    }
    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(b"PGI1");
    p32(&mut out, sizes.len());
    let mut pos = 0;
    for &n in sizes {
        let member = &d[pos..pos + n];
        pos += n;
        let (kind, t) = if let Some(z) = pe9::encode(member) {
            (2, z)
        } else if let Some(z) = filters::pe_forward(member) {
            (1, z)
        } else {
            (0, member.to_vec())
        };
        if t.is_empty() || t.len() > CAP || out.len().checked_add(5 + t.len())? > CAP {
            return None;
        }
        out.push(kind);
        p32(&mut out, t.len());
        out.extend_from_slice(&t)
    }
    Some(out)
}
pub fn inverse(t: &[u8], sizes: &[usize], expected: usize) -> R<Vec<u8>> {
    if !geometry(sizes, expected)
        || t.len() < 8
        || t.len() > CAP
        || &t[..4] != b"PGI1"
        || le32(t, 4) != Some(sizes.len() as u32)
    {
        return Err("PE group transform header".into());
    }
    let mut p = 8;
    let mut out = Vec::with_capacity(expected);
    for &n in sizes {
        if t.len() - p < 5 {
            return Err("PE group member header".into());
        }
        let mode = t[p];
        let len = le32(t, p + 1).unwrap() as usize;
        p += 5;
        if len == 0 || len > t.len() - p {
            return Err("PE group member length".into());
        }
        let q = &t[p..p + len];
        p += len;
        let v = match mode {
            0 if len == n => q.to_vec(),
            1 if len == n => filters::pe_inverse(q, n).ok_or("PE group native inverse")?,
            2 => pe9::decode(q, n)?,
            _ => return Err("PE group transform mode".into()),
        };
        if v.len() != n {
            return Err("PE group member size".into());
        }
        out.extend_from_slice(&v)
    }
    if p != t.len() || out.len() != expected {
        return Err("PE group transform tail".into());
    }
    Ok(out)
}
// Resource-heavy CLI assemblies have a declared managed Resources RVA/size.
// Verify file-backed section extents, not a filename or codec outcome.
fn resource_heavy(d: &[u8]) -> Option<bool> {
    let (_, managed, _) = header(d)?;
    if !managed {
        return Some(false);
    }
    let p = le32(d, 60)? as usize;
    let n = le16(d, p + 6)? as usize;
    let opt = le16(d, p + 20)? as usize;
    let o = p + 24;
    let dir = if le16(d, o)? == 0x10b { 96 } else { 112 };
    let clr = le32(d, o + dir + 14 * 8)? as usize;
    let map = |rva: usize, len: usize| -> Option<usize> {
        for j in 0..n {
            let q = o.checked_add(opt)?.checked_add(j * 40)?;
            let va = le32(d, q + 12)? as usize;
            let rs = le32(d, q + 16)? as usize;
            let ro = le32(d, q + 20)? as usize;
            if rva >= va && rva - va <= rs && len <= rs - (rva - va) {
                let off = ro.checked_add(rva - va)?;
                if off <= d.len() && len <= d.len() - off {
                    return Some(off);
                }
            }
        }
        None
    };
    let off = map(clr, 72)?;
    let res = le32(d, off + 24)? as usize;
    let len = le32(d, off + 28)? as usize;
    if len < d.len() / 2 {
        return Some(false);
    }
    map(res, len)?;
    Some(true)
}
// policy1 single native, 2 native+own local LZM9, 3 resource metadata adaptive. No external history or codec.
#[allow(dead_code)]
pub fn encode<F>(d: &[u8], sizes: &[usize], policy: u8, pack: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    encode_with_gate(d, sizes, policy, false, pack).map(|(v, _)| v)
}
pub fn encode_with_gate<F>(
    d: &[u8],
    sizes: &[usize],
    policy: u8,
    fast: bool,
    mut pack: F,
) -> Option<(Vec<u8>, bool)>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(policy, 1 | 2 | 3) {
        return None;
    }
    let t = transform(d, sizes)?;
    let use_match = if policy == 3 {
        let mut off = 0;
        let mut total = 0;
        for &n in sizes {
            if resource_heavy(&d[off..off + n]) == Some(true) {
                total += n
            }
            off += n
        }
        total * 2 >= d.len()
    } else {
        policy == 2
    };
    let mut best = pack(&t).filter(|v| v.len() < t.len());
    let mut mode = 1;
    // Optional gate: require all four weak LZ indicators after actual native size.
    let skip = fast
        && use_match
        && best.as_ref().is_some_and(|v| {
            let f = crate::gate::features(&t, &[], v.len());
            f.byte_entropy >= 6.0
                && f.coverage <= 0.67
                && f.far <= 0.15
                && f.prediction > f.base + 0.04
        });
    if use_match && !skip {
        let lim = best
            .as_ref()
            .map_or(t.len(), |v| v.len())
            .min(d.len().saturating_sub(HEADER));
        if let Some(v) = match9::encode_with_stride_limit(&t, &[], 8, lim, |b| pack(b)) {
            best = Some(v);
            mode = 2
        }
    }
    let best = best?;
    if HEADER + best.len() >= d.len() {
        return None;
    }
    let mut out = Vec::with_capacity(HEADER + best.len());
    out.extend_from_slice(b"PGT1");
    out.push(mode);
    p32(&mut out, t.len());
    out.extend_from_slice(&best);
    Some((out, skip))
}
pub fn decode<F>(b: &[u8], sizes: &[usize], expected: usize, mut unpack: F) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if !geometry(sizes, expected) || b.len() < HEADER || b.len() >= expected || &b[..4] != b"PGT1" {
        return Err("PE group header".into());
    }
    let len = le32(b, 5).unwrap() as usize;
    if len == 0 || len > CAP || b.len() - HEADER >= len {
        return Err("PE group envelope size".into());
    }
    let t = match b[4] {
        1 => unpack(&b[HEADER..], len)?,
        2 => match9::decode_with(&b[HEADER..], len, &[], |q, k| unpack(q, k))?,
        _ => return Err("PE group compression mode".into()),
    };
    if t.len() != len {
        return Err("PE group envelope output".into());
    }
    inverse(&t, sizes, expected)
}

// v25 independent solid PE group. Broader than family-name grouping: all
// structurally validated PE members share one normalized local dictionary.
// Deterministically sort stripped basenames; ordinary non-PE group order stays.
const SOLID_MEMBERS: usize = 128;
const SOLID_MIN: usize = 512;
pub fn arrange_solid(
    entries: &mut Vec<Entry>,
    starts: &[usize],
    cap: usize,
) -> R<(Vec<usize>, Vec<bool>)> {
    if !(cap == 8 << 20 || cap == 16 << 20) || starts.len() != entries.len() {
        return Err("PE solid geometry".into());
    }
    let mut members = Vec::new();
    let mut plans = Vec::<(Vec<usize>, bool)>::new();
    let mut p = 0;
    while p < entries.len() {
        let n = starts[p];
        if n == 0 || n > entries.len() - p {
            return Err("PE solid plan".into());
        }
        let e = &entries[p];
        let ext = e.1.rsplit('.').next().unwrap_or("");
        let eligible =
            n == 1 && e.2 >= SOLID_MIN as u64 && e.2 <= cap as u64 - 65536 && is_pe_ext(ext);
        let valid = if eligible {
            let mut f = File::open(&e.0).map_err(|x| x.to_string())?;
            let mut b = vec![0; 65536.min(e.2 as usize)];
            f.read_exact(&mut b).map_err(|x| x.to_string())?;
            entry_header(&b, e.2 as usize, ext).is_some()
        } else {
            false
        };
        if valid {
            members.push(p)
        } else {
            plans.push(((p..p + n).collect(), false))
        }
        p += n;
    }
    members.sort_by_key(|&i| {
        let n = entries[i]
            .1
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let base = n
            .split_once('-')
            .filter(|(a, _)| !a.is_empty() && a.bytes().all(|x| x.is_ascii_digit()))
            .map_or(n.as_str(), |(_, v)| v)
            .to_owned();
        (base, n)
    });
    let mut ids = Vec::new();
    let mut sz = 0usize;
    let emit = |ids: &mut Vec<usize>, plans: &mut Vec<(Vec<usize>, bool)>| {
        if !ids.is_empty() {
            let solid = ids.len() > 1;
            plans.push((std::mem::take(ids), solid))
        }
    };
    for id in members {
        let n = entries[id].2 as usize;
        if ids.len() == SOLID_MEMBERS || sz + n + 65536 > cap {
            emit(&mut ids, &mut plans);
            sz = 0;
        }
        ids.push(id);
        sz += n;
    }
    emit(&mut ids, &mut plans);
    plans.sort_by_key(|(v, _)| *v.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut gs = vec![0; entries.len()];
    let mut pg = vec![false; entries.len()];
    let mut seen = vec![false; entries.len()];
    for (ids, pe) in plans {
        gs[out.len()] = ids.len();
        pg[out.len()] = pe;
        for id in ids {
            if seen[id] {
                return Err("PE solid duplicate".into());
            }
            seen[id] = true;
            out.push(entries[id].clone())
        }
    }
    if out.len() != entries.len() || seen.iter().any(|x| !*x) {
        return Err("PE solid incomplete".into());
    }
    *entries = out;
    Ok((gs, pg))
}
fn solid_geometry(sizes: &[usize], n: usize) -> bool {
    sizes.len() >= 1
        && sizes.len() <= SOLID_MEMBERS
        && sizes.iter().all(|&n| n >= SOLID_MIN && n <= CAP)
        && sizes.iter().try_fold(0usize, |a, &n| a.checked_add(n)) == Some(n)
        && n <= CAP
}
fn transform_solid(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
    if !solid_geometry(sizes, d.len()) {
        return None;
    }
    let mut out = b"PGI2".to_vec();
    p32(&mut out, sizes.len());
    let mut pos = 0;
    for &n in sizes {
        let member = &d[pos..pos + n];
        pos += n;
        let (kind, t) = if let Some(z) = crate::ultrape::encode_executable(member, 15) {
            (3, z)
        } else if let Some(z) = pe9::encode_variant(member, 15) {
            (2, z)
        } else if let Some(z) = filters::pe_forward(member) {
            (1, z)
        } else {
            (0, member.to_vec())
        };
        if t.is_empty() || out.len().checked_add(5 + t.len())? > CAP {
            return None;
        }
        out.push(kind);
        p32(&mut out, t.len());
        out.extend_from_slice(&t);
    }
    Some(out)
}

// PGS1: independent per-group section lanes. Keep exact normalization
// results, then bring matching PE section types together. No extra history,
// no position-dependent data changes. A tiny span table is the permutation.
const NLANE: usize = 10;
#[path = "peoperand.rs"]
mod peoperand;
fn section_spans(raw: &[u8], kind: u8, t: &[u8]) -> Option<Vec<(usize, usize)>> {
    if kind != 3 || t.get(..4) != Some(b"PEX3") || *t.get(4)? & 8 != 0 || t.len() != raw.len() + 16
    {
        return Some(vec![(9, t.len())]);
    }
    let pe = le32(raw, 60)? as usize;
    let machine = le16(raw, pe + 4)?;
    let n = le16(raw, pe + 6)? as usize;
    let opt = le16(raw, pe + 20)? as usize;
    if n == 0 || n > 96 || !matches!(machine, 0x14c | 0x8664) {
        return Some(vec![(9, t.len())]);
    }
    let p = pe.checked_add(24 + opt)?;
    let mut sections = Vec::<(usize, usize, usize)>::new();
    for i in 0..n {
        let q = p.checked_add(i * 40)?;
        let name = raw.get(q..q + 8)?;
        let len = le32(raw, q + 16)? as usize;
        let off = le32(raw, q + 20)? as usize;
        let flags = le32(raw, q + 36)?;
        if len == 0 {
            continue;
        }
        if off == 0 || off.checked_add(len)? > raw.len() {
            return None;
        }
        let lane = if flags & 0x20000000 != 0 {
            if machine == 0x14c {
                1
            } else {
                2
            }
        } else if name.starts_with(b".pdata") || name.starts_with(b".xdata") {
            5
        } else if name.starts_with(b".reloc") {
            6
        } else if name.starts_with(b".rsrc") {
            7
        } else if flags & 0x80000000 != 0 {
            4
        } else if name.starts_with(b".rdata")
            || name.starts_with(b".idata")
            || name.starts_with(b".edata")
        {
            3
        } else {
            8
        };
        sections.push((off + 16, len, lane))
    }
    sections.sort_unstable_by_key(|x| x.0);
    let mut out = Vec::new();
    let mut pos = 0;
    for (off, len, lane) in sections {
        if off < pos {
            return None;
        }
        if off > pos {
            out.push((0, off - pos))
        }
        out.push((lane, len));
        pos = off + len
    }
    if pos < t.len() {
        out.push((0, t.len() - pos))
    }
    if out.is_empty() {
        Some(vec![(9, t.len())])
    } else {
        Some(out)
    }
}
fn transform_sections(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
    if !solid_geometry(sizes, d.len()) {
        return None;
    }
    let mut desc = b"PGS1".to_vec();
    p32(&mut desc, sizes.len());
    let mut lanes: [Vec<u8>; NLANE] = std::array::from_fn(|_| Vec::new());
    let mut pos = 0;
    let mut code_n = 0;
    for &n in sizes {
        let m = &d[pos..pos + n];
        pos += n;
        let (kind, t) = if let Some(z) = crate::ultrape::encode_executable(m, 15) {
            (3, z)
        } else if let Some(z) = pe9::encode_variant(m, 15) {
            (2, z)
        } else if let Some(z) = filters::pe_forward(m) {
            (1, z)
        } else {
            (0, m.to_vec())
        };
        let spans = section_spans(m, kind, &t).unwrap_or_else(|| vec![(9, t.len())]);
        if spans.iter().any(|x| matches!(x.0, 1 | 2)) {
            code_n += 1
        }
        if spans.len() > 200
            || spans.iter().try_fold(0usize, |a, x| a.checked_add(x.1)) != Some(t.len())
        {
            return None;
        }
        desc.push(kind);
        p32(&mut desc, t.len());
        desc.push(spans.len() as u8);
        let mut at = 0;
        for (lane, len) in spans {
            if lane >= NLANE || len == 0 {
                return None;
            }
            desc.push(lane as u8);
            p32(&mut desc, len);
            lanes[lane].extend_from_slice(&t[at..at + len]);
            at += len;
        }
    }
    if code_n < sizes.len().min(2) {
        return None;
    }
    let needed = desc
        .len()
        .checked_add(lanes.iter().map(|x| x.len()).sum::<usize>())?;
    if needed > CAP {
        return None;
    }
    desc.reserve(needed - desc.len());
    for v in lanes {
        desc.extend_from_slice(&v)
    }
    Some(desc)
}
fn inverse_sections(t: &[u8], sizes: &[usize], expected: usize) -> R<Vec<u8>> {
    if !solid_geometry(sizes, expected)
        || t.len() < 8
        || t.len() > CAP
        || t.get(..4) != Some(b"PGS1")
        || le32(t, 4) != Some(sizes.len() as u32)
    {
        return Err("PE section lane header".into());
    }
    let mut p = 8;
    let mut totals = [0usize; NLANE];
    let mut specs = Vec::new();
    for &n in sizes {
        if t.len() - p < 6 {
            return Err("PE section member".into());
        }
        let kind = t[p];
        let len = le32(t, p + 1).unwrap() as usize;
        let count = t[p + 5] as usize;
        p += 6;
        if kind > 3 || len == 0 || len > CAP || count == 0 || count > 200 || t.len() - p < count * 5
        {
            return Err("PE section member bounds".into());
        }
        let mut spans = Vec::with_capacity(count);
        let mut sum = 0usize;
        for _ in 0..count {
            let lane = t[p] as usize;
            let z = le32(t, p + 1).unwrap() as usize;
            p += 5;
            if lane >= NLANE || z == 0 || z > CAP {
                return Err("PE section lane bounds".into());
            }
            totals[lane] = totals[lane].checked_add(z).ok_or("PE lane overflow")?;
            sum = sum.checked_add(z).ok_or("PE member overflow")?;
            spans.push((lane, z));
        }
        if sum != len || ((kind == 0 || kind == 1) && len != n) {
            return Err("PE section member sum".into());
        }
        specs.push((kind, len, spans, n));
    }
    if totals.iter().try_fold(p, |a, &b| a.checked_add(b)) != Some(t.len()) {
        return Err("PE section payload size".into());
    }
    let mut curs = [0usize; NLANE];
    let mut ends = [0usize; NLANE];
    let mut off = p;
    for i in 0..NLANE {
        curs[i] = off;
        off += totals[i];
        ends[i] = off
    }
    let mut out = Vec::with_capacity(expected);
    for (kind, len, spans, n) in specs {
        let mut q = Vec::with_capacity(len);
        for (lane, z) in spans {
            let at = curs[lane];
            if z > ends[lane] - at {
                return Err("PE lane range".into());
            }
            q.extend_from_slice(&t[at..at + z]);
            curs[lane] += z;
        }
        let v = match kind {
            0 => q,
            1 => filters::pe_inverse(&q, n).ok_or("PE lane native inverse")?,
            2 => pe9::decode(&q, n)?,
            3 => crate::ultrape::decode(&q, n)?,
            _ => unreachable!(),
        };
        if v.len() != n {
            return Err("PE lane restored member size".into());
        }
        out.extend_from_slice(&v)
    }
    if out.len() != expected || curs != ends {
        return Err("PE lane incomplete".into());
    }
    Ok(out)
}

// Reconstruct directly from validated lane views, without materializing
// another full PGS1 buffer. For normal PEX3 section members, retain only
// the 16-byte metadata header and place the complete unwrapped body in
// final group storage before inverse. Other formats keep old decoders.
fn inverse_sections_fast(
    desc: &[u8],
    lanes: &[std::borrow::Cow<'_, [u8]>; NLANE],
    sizes: &[usize],
    expected: usize,
) -> R<Vec<u8>> {
    if !solid_geometry(sizes, expected)
        || desc.len() < 8
        || desc.len() > CAP
        || !matches!(desc.get(..4),Some(x)if x==b"PGS1"||x==b"PGO1"||x==b"PGO2")
        || le32(desc, 4) != Some(sizes.len() as u32)
    {
        return Err("PE direct lane header".into());
    }
    let mut p = 8;
    let mut totals = [0usize; NLANE];
    let mut specs = Vec::with_capacity(sizes.len());
    for &n in sizes {
        if desc.len() - p < 6 {
            return Err("PE direct member".into());
        }
        let kind = desc[p];
        let len = le32(desc, p + 1).unwrap() as usize;
        let count = desc[p + 5] as usize;
        p += 6;
        if kind > 3
            || len == 0
            || len > CAP
            || count == 0
            || count > 200
            || desc.len() - p < count * 5
        {
            return Err("PE direct member bounds".into());
        }
        let mut spans = Vec::with_capacity(count);
        let mut sum = 0usize;
        for _ in 0..count {
            let lane = desc[p] as usize;
            let z = le32(desc, p + 1).unwrap() as usize;
            p += 5;
            if lane >= NLANE || z == 0 || z > CAP {
                return Err("PE direct lane bounds".into());
            }
            totals[lane] = totals[lane].checked_add(z).ok_or("PE lane overflow")?;
            sum = sum.checked_add(z).ok_or("PE member overflow")?;
            spans.push((lane, z));
        }
        if sum != len || ((kind == 0 || kind == 1) && len != n) {
            return Err("PE direct member sum".into());
        }
        specs.push((kind, len, spans, n));
    }
    if p != desc.len()
        || (0..NLANE).any(|i| totals[i] != lanes[i].len())
        || totals
            .iter()
            .try_fold(p, |a, &x| a.checked_add(x))
            .is_none_or(|n| n > CAP)
    {
        return Err("PE direct lane geometry".into());
    }
    let mut curs = [0usize; NLANE];
    let mut out = Vec::with_capacity(expected);
    let (mut direct, mut fallback) = (0usize, 0usize);
    let parallel = std::env::var_os("ASYM_PYD_PARINV").as_deref()
        != Some(std::ffi::OsStr::new("0"))
        && sizes.len() >= 4
        && expected >= 512 * 1024;
    let mut tasks = Vec::new();
    for (kind, len, spans, n) in specs {
        let start = out.len();
        if n > expected - start {
            return Err("PE direct group cap".into());
        }
        let mut header = [0u8; 16];
        let mut head_len = 0usize;
        if kind == 3 && n.checked_add(16) == Some(len) {
            // Peek only the header, without advancing actual lane cursors; spans
            // can cross arbitrary lane boundaries and repeat a lane.
            let mut peek = curs;
            for &(lane, z) in &spans {
                let at = peek[lane];
                let end = at.checked_add(z).ok_or("PE direct peek overflow")?;
                let b = lanes[lane].get(at..end).ok_or("PE direct peek bounds")?;
                let amount = z.min(16 - head_len);
                header[head_len..head_len + amount].copy_from_slice(&b[..amount]);
                head_len += amount;
                peek[lane] = end;
                if head_len == 16 {
                    break;
                }
            }
        }
        let direct_pex = head_len == 16 && header[..4] == *b"PEX3" && header[4] & 8 == 0;
        if kind == 0 || direct_pex {
            let mut skip = if direct_pex { 16 } else { 0 };
            for (lane, z) in spans {
                let at = curs[lane];
                let end = at.checked_add(z).ok_or("PE direct copy overflow")?;
                let b = lanes[lane].get(at..end).ok_or("PE direct copy bounds")?;
                let k = skip.min(z);
                skip -= k;
                out.extend_from_slice(&b[k..]);
                curs[lane] = end;
            }
            if skip != 0 || out.len() - start != n {
                return Err("PE direct member size".into());
            }
            if direct_pex {
                if parallel {
                    tasks.push((start, n, header));
                } else {
                    crate::ultrape::decode_executable_body(&header, &mut out[start..], n)?;
                }
                direct += 1
            }
            continue;
        }
        let mut q = Vec::with_capacity(len);
        for (lane, z) in spans {
            let at = curs[lane];
            let end = at.checked_add(z).ok_or("PE fallback copy overflow")?;
            let b = lanes[lane].get(at..end).ok_or("PE fallback copy bounds")?;
            q.extend_from_slice(b);
            curs[lane] = end
        }
        if q.len() != len {
            return Err("PE fallback member size".into());
        }
        let v = match kind {
            1 => filters::pe_inverse(&q, n).ok_or("PE lane native inverse")?,
            2 => pe9::decode(&q, n)?,
            3 => crate::ultrape::decode(&q, n)?,
            _ => return Err("PE direct member kind".into()),
        };
        if v.len() != n {
            return Err("PE direct restored size".into());
        }
        out.extend_from_slice(&v);
        fallback += 1;
    }
    if out.len() != expected || curs != totals {
        return Err("PE direct lane terminal".into());
    }
    if !tasks.is_empty() {
        inverse_tasks(&mut out, &tasks)?;
    }
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PE_DIRECT members={} pex_direct={} fallback={}",
            sizes.len(),
            direct,
            fallback
        )
    }
    Ok(out)
}
// Direct PEX tasks own disjoint member bytes. Reconstruct in manifest
// order first; only the independent inverse/CRC loops are parallel.
fn inverse_tasks(out: &mut [u8], tasks: &[(usize, usize, [u8; 16])]) -> R<()> {
    fn run(out: &mut [u8], base: usize, tasks: &[(usize, usize, [u8; 16])]) -> R<()> {
        for &(start, n, ref h) in tasks {
            let at = start.checked_sub(base).ok_or("PEX task offset")?;
            let end = at.checked_add(n).ok_or("PEX task overflow")?;
            crate::ultrape::decode_executable_body(
                h,
                out.get_mut(at..end).ok_or("PEX task bounds")?,
                n,
            )?;
        }
        Ok(())
    }
    let bytes: usize = tasks.iter().map(|x| x.1).sum();
    if tasks.len() < 2 || bytes < 256 * 1024 {
        return run(out, 0, tasks);
    }
    let mut sum = 0;
    let mut mid = 1;
    for (i, t) in tasks.iter().enumerate().take(tasks.len() - 1) {
        sum += t.1;
        mid = i + 1;
        if sum >= bytes / 2 {
            break;
        }
    }
    let split = tasks[mid].0;
    let (left, right) = out.split_at_mut(split);
    let (a, b) = tasks.split_at(mid);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| run(left, 0, a));
        let r = run(right, split, b);
        let l = worker.join().map_err(|_| "PEX inverse worker panic")?;
        l?;
        r
    })
}
fn inverse_solid(t: &[u8], sizes: &[usize], expected: usize) -> R<Vec<u8>> {
    if std::env::var_os("ASYM_PE_INVERSE_FAST").as_deref() != Some(std::ffi::OsStr::new("0")) {
        if matches!(t.get(..4),Some(x)if x==b"PGO1"||x==b"PGO2"||x==b"PGS1") {
            let profile = std::env::var_os("ASYM_DETAIL_PROFILE").is_some();
            let start = std::time::Instant::now();
            let (desc, lanes) = if t.get(..4) == Some(b"PGS1") {
                peoperand::descriptor_parts(t, sizes.len())?
            } else {
                peoperand::decode_lanes(t, sizes.len())?
            };
            let lane_ns = start.elapsed().as_nanos();
            let t1 = std::time::Instant::now();
            let out = inverse_sections_fast(desc, &lanes, sizes, expected);
            if profile {
                eprintln!(
                    "PE_DIRECT_PROFILE lane_ns={} member_ns={}",
                    lane_ns,
                    t1.elapsed().as_nanos()
                )
            }
            return out;
        }
    }
    if t.get(..4) == Some(b"PGO2") {
        let q = peoperand::decode_width(t, sizes.len())?;
        return inverse_sections(&q, sizes, expected);
    }
    if t.get(..4) == Some(b"PGO1") {
        let q = peoperand::decode(t, sizes.len())?;
        return inverse_sections(&q, sizes, expected);
    }
    if t.get(..4) == Some(b"PGS1") {
        return inverse_sections(t, sizes, expected);
    }
    if !solid_geometry(sizes, expected)
        || t.len() < 8
        || t.len() > CAP
        || &t[..4] != b"PGI2"
        || le32(t, 4) != Some(sizes.len() as u32)
    {
        return Err("PE solid transform header".into());
    }
    let mut p = 8;
    let mut out = Vec::with_capacity(expected);
    for &n in sizes {
        if t.len() - p < 5 {
            return Err("PE solid member header".into());
        }
        let kind = t[p];
        let len = le32(t, p + 1).unwrap() as usize;
        p += 5;
        if len == 0 || len > t.len() - p {
            return Err("PE solid member bounds".into());
        }
        let q = &t[p..p + len];
        p += len;
        let v = match kind {
            0 if len == n => q.to_vec(),
            1 if len == n => filters::pe_inverse(q, n).ok_or("PE solid native inverse")?,
            2 => pe9::decode(q, n)?,
            3 => crate::ultrape::decode(q, n)?,
            _ => return Err("PE solid member mode".into()),
        };
        if v.len() != n {
            return Err("PE solid member size".into());
        }
        out.extend_from_slice(&v);
    }
    if p != t.len() || out.len() != expected {
        return Err("PE solid transform tail".into());
    }
    Ok(out)
}
pub fn encode_solid_group<F>(d: &[u8], sizes: &[usize], policy: u8, mut pack: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let t = transform_solid(d, sizes)?;
    let limit = d.len().saturating_sub(HEADER);
    // Single shared dictionary + original native literal residual. Compare
    // actual packed lengths with independent native transformed candidate,
    // then retain only the smallest complete, invertible envelope.
    let mut mode = 2;
    let mut best = match9::encode_with_stride_limit(&t, &[], 8, limit, |x| pack(x));
    // Policy 4/5: avoid redoing a whole native encode when a strong match
    // result is available; policy 6 is the explicit native/solid best-of.
    if best.is_none() || policy == 6 {
        if let Some(x) = pack(&t).filter(|x| {
            x.len() < limit && x.len() < t.len() && best.as_ref().is_none_or(|b| x.len() < b.len())
        }) {
            best = Some(x);
            mode = 1
        }
    }
    let best = best?;
    if HEADER + best.len() >= d.len() {
        return None;
    }
    let mut out = b"PGT2".to_vec();
    out.push(mode);
    p32(&mut out, t.len());
    out.extend_from_slice(&best);
    Some(out)
}

// PE split boundary follows the existing PGO1 descriptor and the complete
// code lanes, never an arbitrary per-file offset. All bytes remain exact.
fn pe_code_span(t: &[u8]) -> Option<(usize, usize)> {
    if t.get(..4)? != b"PGO1" {
        return None;
    }
    let n = le32(t, 4)? as usize;
    if n == 0 || n > 128 {
        return None;
    }
    let mut p = 8;
    let mut totals = [0usize; NLANE];
    for _ in 0..n {
        let count = *t.get(p + 5)? as usize;
        p += 6;
        if count == 0 || count > 200 {
            return None;
        }
        for _ in 0..count {
            let l = *t.get(p)? as usize;
            let len = le32(t, p + 1)? as usize;
            p += 5;
            if l >= NLANE || len == 0 {
                return None;
            }
            totals[l] = totals[l].checked_add(len)?;
        }
    }
    let a = p.checked_add(totals[0])?;
    let mut b = a;
    for i in [1, 2] {
        let mode = *t.get(b)?;
        if mode > 1 {
            return None;
        }
        b = b.checked_add(1 + totals[i] + if mode == 1 { 17 } else { 0 })?;
    }
    if b.checked_add(totals[3..].iter().sum::<usize>())? != t.len() {
        return None;
    }
    Some((a, b))
}
fn pe_split<F>(t: &[u8], raw: usize, pack: &F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    if raw < 6 << 20 {
        return None;
    }
    let (a, b) = pe_code_span(t)?;
    let ctx = |k: &str, d| {
        std::env::var(k)
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 94 | 102 | 108 | 110 | 112 | 116 | 126..=137))
            .unwrap_or(d)
    };
    let v = crate::elf_route::split_encode_range(
        t,
        a,
        b,
        raw.checked_sub(HEADER)?,
        ctx("ASYM_T3_PE_CODE_CONTEXT", 133),
        ctx("ASYM_T3_PE_REST_CONTEXT", 94),
        pack,
    )?;
    let mut out = b"PGT2".to_vec();
    out.push(3);
    p32(&mut out, t.len());
    out.extend(v);
    Some(out)
}
pub fn decode_solid_group<F>(b: &[u8], sizes: &[usize], expected: usize, unpack: F) -> R<Vec<u8>>
where
    F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
{
    if !solid_geometry(sizes, expected)
        || b.len() < HEADER
        || b.len() >= expected
        || &b[..4] != b"PGT2"
    {
        return Err("PE solid group header".into());
    }
    let n = le32(b, 5).unwrap() as usize;
    if n == 0 || n > CAP || b.len() - HEADER >= n {
        return Err("PE solid envelope size".into());
    }
    let t = match b[4] {
        1 => unpack(&b[HEADER..], n)?,
        2 => match9::decode_with(&b[HEADER..], n, &[], |q, k| unpack(q, k))?,
        3 => {
            let (t, a, z) = crate::elf_route::split_decode_range(&b[HEADER..], n, &unpack)?;
            if pe_code_span(&t) != Some((a, z)) {
                return Err("PE split lane geometry".into());
            }
            t
        }
        _ => return Err("PE solid codec".into()),
    };
    if t.len() != n {
        return Err("PE solid envelope output".into());
    }
    inverse_solid(&t, sizes, expected)
}

// v26 planner: bounded normalized content samples, not filename families.
// Every signature is advisory only. Stored bytes use unmodified v25 PGT2
// framing; no fingerprint is needed by the decoder.
struct PeSig {
    id: usize,
    size: usize,
    key: (u16, bool),
    anchors: Vec<u64>,
    hist: [f32; 256],
}
#[inline]
fn hword16(b: &[u8], p: usize) -> u64 {
    let a = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
    let c = u64::from_le_bytes(b[p + 8..p + 16].try_into().unwrap());
    let x = a ^ c.rotate_left(17);
    let z = (x ^ (x >> 29)).wrapping_mul(0xbf58476d1ce4e5b9);
    z ^ (z >> 31)
}
fn sample_sig(e: &Entry, id: usize) -> R<Option<PeSig>> {
    if e.2 < SOLID_MIN as u64 || e.2 > (CAP - 65536) as u64 {
        return Ok(None);
    }
    let ext = e.1.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if !is_pe_ext(&ext) {
        return Ok(None);
    }
    let mut f = File::open(&e.0).map_err(|x| x.to_string())?;
    let mut prefix = vec![0; 65536.min(e.2 as usize)];
    f.read_exact(&mut prefix).map_err(|x| x.to_string())?;
    let Some((machine, managed, _)) = entry_header(&prefix, e.2 as usize, &ext) else {
        return Ok(None);
    };
    let Some(p) = le32(&prefix, 60).map(|x| x as usize) else {
        return Ok(None);
    };
    let Some(opt) = le16(&prefix, p + 20).map(|x| x as usize) else {
        return Ok(None);
    };
    let Some(count) = le16(&prefix, p + 6).map(|x| x as usize) else {
        return Ok(None);
    };
    let table = p + 24 + opt;
    let end = table + 40 * count;
    if end > prefix.len() {
        return Ok(None);
    }
    let mut sections = Vec::new();
    for i in 0..count {
        let q = table + 40 * i;
        let n = le32(&prefix, q + 16).unwrap() as usize;
        let a = le32(&prefix, q + 20).unwrap() as usize;
        let flags = le32(&prefix, q + 36).unwrap();
        if n == 0 {
            continue;
        }
        if a < end || a > e.2 as usize || n > e.2 as usize - a {
            return Ok(None);
        }
        sections.push((a, n, flags))
    }
    let mut check = sections.clone();
    check.sort_unstable_by_key(|x| x.0);
    if check.windows(2).any(|q| q[0].0 + q[0].1 > q[1].0) {
        return Ok(None);
    }
    // The first 16 file-backed sections are enough to sample normal PE
    // images. More complicated files are routed through the old planner.
    if sections.len() > 16 {
        return Ok(None);
    }
    let mut anchors = Vec::<u64>::new();
    let mut hist = [0u32; 256];
    let mut total = 0u32;
    for (a, n, flags) in sections {
        let exec = flags & 0x20000000 != 0;
        let windows = if n <= 24576 {
            vec![(a, n)]
        } else {
            vec![(a, 8192), (a + (n - 8192) / 2, 8192), (a + n - 8192, 8192)]
        };
        for (p, n) in windows {
            let mut b = vec![0; n];
            if p + n <= prefix.len() {
                b.copy_from_slice(&prefix[p..p + n])
            } else {
                f.seek(SeekFrom::Start(p as u64))
                    .map_err(|x| x.to_string())?;
                f.read_exact(&mut b).map_err(|x| x.to_string())?
            }
            // Erase only heuristic branch immediates in the advisory sample.
            // This is not used to reconstruct or change the source executable.
            if exec && !managed {
                let mut i = 0;
                let mut scanner = pyd_fast().then(|| crate::scanbyte::Scan::new(false));
                while i + 5 <= b.len() {
                    if let Some(scan) = scanner.as_mut() {
                        i = scan.next(&b, i, b.len());
                        if i + 5 > b.len() {
                            break;
                        }
                    }
                    if matches!(b[i], 0xe8 | 0xe9) {
                        b[i + 1..i + 5].fill(0);
                        i += 5
                    } else if b[i] == 0x0f && matches!(b[i + 1], 0x80..=0x8f) && i + 6 <= b.len() {
                        b[i + 2..i + 6].fill(0);
                        i += 6
                    } else {
                        i += 1
                    }
                }
            }
            if exec {
                for &x in &b {
                    hist[x as usize] += 1;
                    total += 1;
                }
            }
            if b.len() >= 16 {
                for i in 0..=b.len() - 16 {
                    let z = hword16(&b, i);
                    if z & 127 != 0 {
                        continue;
                    }
                    let x = u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
                        ^ u64::from_le_bytes(b[i + 8..i + 16].try_into().unwrap()).rotate_left(17);
                    if x == 0 || x == (x & 255).wrapping_mul(0x0101010101010101) {
                        continue;
                    }
                    let mut seen = [0u8; 4];
                    let mut n = 0;
                    for &v in &b[i..i + 16] {
                        if !seen[..n].contains(&v) {
                            seen[n] = v;
                            n += 1;
                            if n == 4 {
                                break;
                            }
                        }
                    }
                    if n >= 4 {
                        anchors.push(z)
                    }
                }
            }
        }
    }
    anchors.sort_unstable();
    anchors.dedup();
    if anchors.len() > 4096 {
        anchors.truncate(4096)
    }
    let h = std::array::from_fn(|i| hist[i] as f32 / total.max(1) as f32);
    Ok(Some(PeSig {
        id,
        size: e.2 as usize,
        key: (machine, managed),
        anchors,
        hist: h,
    }))
}
fn pair_sig(a: &PeSig, b: &PeSig) -> (f32, f32) {
    if a.key != b.key {
        return (0., 0.);
    }
    let (mut i, mut j, mut same) = (0, 0, 0);
    while i < a.anchors.len() && j < b.anchors.len() {
        use std::cmp::Ordering::*;
        match a.anchors[i].cmp(&b.anchors[j]) {
            Less => i += 1,
            Greater => j += 1,
            Equal => {
                i += 1;
                j += 1;
                same += 1
            }
        }
    }
    let overlap = same as f32 / a.anchors.len().min(b.anchors.len()).max(1) as f32;
    let delta = a
        .hist
        .iter()
        .zip(b.hist.iter())
        .map(|(x, y)| (x - y).abs())
        .sum::<f32>()
        * 0.5;
    (overlap, overlap + 0.01 * (1. - delta) + 0.012)
}
// None means choose the proven former PE grouping. Preserve old ordering
// and do not mutate entries until a complete candidate plan is accepted.
pub fn arrange_auto(
    entries: &mut Vec<Entry>,
    starts: &[usize],
    policy: u8,
) -> R<Option<(Vec<usize>, Vec<bool>)>> {
    if starts.len() != entries.len() {
        return Err("PE auto geometry".into());
    }
    // Fast count of PE singletons: when >128 PE files exist (e.g. Windows/System32 trees),
    // avoid O(N^2) pairwise anchor sampling and pack valid PE files (<8 MiB) directly into
    // 16 MiB / 128-member solid PE groups sorted by (machine, managed, ext, dir, name).
    let mut pe_elig = 0usize;
    {
        let mut q = 0;
        while q < entries.len() {
            let n = starts[q];
            if n == 0 || n > entries.len() - q {
                return Err("PE auto plan".into());
            }
            if n == 1 && entries[q].2 >= SOLID_MIN as u64 && entries[q].2 <= (CAP - 65536) as u64 {
                let ext = entries[q].1.rsplit('.').next().unwrap_or("");
                if is_pe_ext(ext) {
                    pe_elig += 1;
                }
            }
            q += n;
        }
    }
    if pe_elig > 128 {
        let mut members: Vec<(u16, bool, String, String, String, usize)> = Vec::new();
        let mut plans = Vec::<(Vec<usize>, bool)>::new();
        let mut q = 0;
        while q < entries.len() {
            let n = starts[q];
            if n == 1 && entries[q].2 >= SOLID_MIN as u64 && entries[q].2 < (8 << 20) as u64 {
                let ext = entries[q].1.rsplit('.').next().unwrap_or("");
                if is_pe_ext(ext) {
                    let mut f = File::open(&entries[q].0).map_err(|x| x.to_string())?;
                    let mut b = vec![0; 4096.min(entries[q].2 as usize)];
                    f.read_exact(&mut b).map_err(|x| x.to_string())?;
                    if let Some((machine, managed, _)) =
                        entry_header(&b, entries[q].2 as usize, ext)
                    {
                        let nm = entries[q].1.as_str();
                        let (dir, file) = nm.rsplit_once('/').unwrap_or(("", nm));
                        members.push((
                            machine,
                            managed,
                            ext.to_ascii_lowercase(),
                            dir.to_ascii_lowercase(),
                            file.to_ascii_lowercase(),
                            q,
                        ));
                        q += 1;
                        continue;
                    }
                }
            }
            plans.push(((q..q + n).collect(), false));
            q += n;
        }
        if members.len() < 2 {
            return Ok(None);
        }
        members.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
                .then(a.4.cmp(&b.4))
        });
        let mut cur_ids = Vec::new();
        let mut cur_sz = 0usize;
        let mut cur_key = (0u16, false);
        let mut c_multi = 0usize;
        let flush = |ids: &mut Vec<usize>, plans: &mut Vec<(Vec<usize>, bool)>, cm: &mut usize| {
            if !ids.is_empty() {
                let multi = ids.len() > 1;
                if multi {
                    *cm += 1
                }
                plans.push((std::mem::take(ids), multi));
            }
        };
        for (mach, man, _, _, _, id) in members {
            let sz = entries[id].2 as usize;
            if !cur_ids.is_empty()
                && ((mach, man) != cur_key
                    || cur_ids.len() >= SOLID_MEMBERS
                    || cur_sz + sz + 65536 > CAP)
            {
                flush(&mut cur_ids, &mut plans, &mut c_multi);
                cur_sz = 0;
            }
            cur_key = (mach, man);
            cur_ids.push(id);
            cur_sz += sz;
        }
        flush(&mut cur_ids, &mut plans, &mut c_multi);
        if c_multi == 0 {
            return Ok(None);
        }
        plans.sort_by_key(|(v, _)| *v.iter().min().unwrap());
        let mut out = Vec::with_capacity(entries.len());
        let mut st = vec![0; entries.len()];
        let mut pg = vec![false; entries.len()];
        let mut seen = vec![false; entries.len()];
        for (ids, pe) in plans {
            st[out.len()] = ids.len();
            pg[out.len()] = pe;
            for id in ids {
                if seen[id] {
                    return Err("PE auto duplicate".into());
                }
                seen[id] = true;
                out.push(entries[id].clone())
            }
        }
        if out.len() != entries.len() || seen.iter().any(|x| !*x) {
            return Err("PE auto incomplete".into());
        }
        *entries = out;
        return Ok(Some((st, pg)));
    }
    let mut files = Vec::<PeSig>::new();
    let mut plans = Vec::<(Vec<usize>, bool)>::new();
    let mut p = 0;
    while p < entries.len() {
        let n = starts[p];
        if n == 0 || n > entries.len() - p {
            return Err("PE auto plan".into());
        }
        if n == 1 {
            if let Some(x) = sample_sig(&entries[p], p)? {
                files.push(x);
                if files.len() > 128 {
                    return Ok(None);
                }
                p += 1;
                continue;
            }
        }
        plans.push(((p..p + n).collect(), false));
        p += n;
    }
    let m = files.len();
    if m < 2 {
        return Ok(None);
    }
    let total = files.iter().map(|f| f.size as u64).sum::<u64>();
    let mut sim = vec![vec![0f32; m]; m];
    let mut raw = sim.clone();
    let mut strong = 0f32;
    for i in 0..m {
        for j in i + 1..m {
            let (r, s) = pair_sig(&files[i], &files[j]);
            raw[i][j] = r;
            raw[j][i] = r;
            sim[i][j] = s;
            sim[j][i] = s;
            strong = strong.max(r);
        }
    }
    // A tiny number of dominant binaries makes regrouping expensive and
    // brittle unless there is direct evidence of a close homolog. Don't
    // trade individual optimized routes for a giant weakly related group.
    let mut sz: Vec<_> = files.iter().map(|f| f.size as u64).collect();
    sz.sort_unstable_by(|a, b| b.cmp(a));
    let dominant = sz[0] + sz[1];
    if dominant * 100 >= total * 48 && strong < 0.20 {
        if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
            eprintln!(
                "PEAUTO old members={} dominant={:.3} strongest={:.3}",
                m,
                dominant as f64 / total as f64,
                strong
            );
        }
        return Ok(None);
    }
    let mut gs: Vec<Vec<usize>> = (0..m).map(|i| vec![i]).collect();
    let mut bytes: Vec<usize> = files.iter().map(|f| f.size).collect();
    // v30 uses the already sampled anchors, weighted by actual member bytes.
    // A minor but very similar DLL must not outweigh a large moderately
    // shared section. Match contribution is still estimated, never a stored
    // dictionary. The histogram/key tie contributes only a few hundred bytes.
    let mut weight = vec![vec![0f32; m]; m];
    if policy >= 8 {
        for i in 0..m {
            for j in i + 1..m {
                let n = files[i].size.min(files[j].size) as f32;
                let r = raw[i][j];
                let tie = (sim[i][j] - r).max(0.);
                let q = n * (r * (1. + r) + 0.02 * tie);
                weight[i][j] = q;
                weight[j][i] = q;
            }
        }
    }
    let affinity = if policy >= 8 { &weight } else { &sim };
    let total_archive = entries.iter().map(|e| e.2).sum::<u64>();
    let adaptive_cap = if std::env::var_os("ASYM_T6_PE_AUTO").is_some()
        && total >= 8 * 1024 * 1024
        && total.saturating_mul(100) < total_archive.saturating_mul(65)
    {
        15
    } else {
        12
    };
    let cap_first = if policy == 11 {
        std::env::var("ASYM_PE_GROUP_MIB")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&x| matches!(x, 12 | 13 | 14 | 15))
            .unwrap_or(adaptive_cap)
            << 20
    } else {
        8 << 20
    };
    // Max-link agglomeration with mean-link tie weight, capped at 8MiB.
    // Large members remain standalone unless the second phase has
    // substantial direct similarity evidence for a valid 16MiB group.
    loop {
        let mut best: Option<(f32, usize, usize)> = None;
        for i in 0..gs.len() {
            for j in i + 1..gs.len() {
                if bytes[i] + bytes[j] + 65536 > cap_first
                    || gs[i].len() + gs[j].len() > SOLID_MEMBERS
                {
                    continue;
                }
                let mut max = 0f32;
                let mut sum = 0f32;
                for &a in &gs[i] {
                    for &b in &gs[j] {
                        let s = affinity[a][b];
                        max = max.max(s);
                        sum += s
                    }
                }
                let q = if policy >= 8 {
                    max + (0.15 * sum).min(max * 0.75)
                } else {
                    max + 0.15 * sum / (gs[i].len() * gs[j].len()) as f32
                };
                if best.as_ref().is_none_or(|v| q > v.0) {
                    best = Some((q, i, j))
                }
            }
        }
        let Some((_, i, j)) = best else { break };
        let tail = gs.remove(j);
        gs[i].extend(tail);
        let n = bytes.remove(j);
        bytes[i] += n;
    }
    // Policy 9 repairs locally suboptimal greedy assignments with at most two
    // best pair swaps. It preserves the number of groups, member counts and
    // 8MiB cap, and only moves a pair if the weighted repeat objective gains
    // at least 4KiB. No transforms, extra source reads or full encode passes.
    let repair = policy == 11 && std::env::var_os("ASYM_PE_GROUP_REPAIR").is_some();
    if policy == 9 || repair {
        for _ in 0..if repair { 4 } else { 2 } {
            let mut best: Option<(f32, usize, usize, usize, usize)> = None;
            for i in 0..gs.len() {
                for j in i + 1..gs.len() {
                    for (ia, &a) in gs[i].iter().enumerate() {
                        for (ib, &b) in gs[j].iter().enumerate() {
                            let na = bytes[i] - files[a].size + files[b].size;
                            let nb = bytes[j] - files[b].size + files[a].size;
                            let cap = if repair { cap_first } else { 8 << 20 };
                            if na + 65536 > cap || nb + 65536 > cap {
                                continue;
                            }
                            let mut improve = 0f32;
                            for &x in &gs[i] {
                                if x != a {
                                    improve += weight[b][x] - weight[a][x]
                                }
                            }
                            for &y in &gs[j] {
                                if y != b {
                                    improve += weight[a][y] - weight[b][y]
                                }
                            }
                            if improve >= 4096. && best.as_ref().is_none_or(|t| improve > t.0) {
                                best = Some((improve, i, j, ia, ib))
                            }
                        }
                    }
                }
            }
            let Some((gain, i, j, ia, ib)) = best else {
                break;
            };
            let a = gs[i][ia];
            let b = gs[j][ib];
            gs[i][ia] = b;
            gs[j][ib] = a;
            bytes[i] = bytes[i] - files[a].size + files[b].size;
            bytes[j] = bytes[j] - files[b].size + files[a].size;
            if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
                eprintln!("PEAUTO swap estimated_gain={:.0}", gain);
            }
        }
    }
    // Escalate only if directly linked, sizable homologous members would
    // otherwise be separated. This is the inexpensive PE16 selection.
    loop {
        let mut best: Option<(f32, usize, usize)> = None;
        for i in 0..gs.len() {
            for j in i + 1..gs.len() {
                if bytes[i] + bytes[j] + 65536 > CAP || gs[i].len() + gs[j].len() > SOLID_MEMBERS {
                    continue;
                }
                let mut estimated = 0f32;
                if policy >= 10 {
                    // Coverage estimate per member: best counterpart only. Average the
                    // two directions to avoid double-counting the same repeat. A number
                    // of weak overlaps can jointly justify a bigger bounded group.
                    let side = |a: &[usize], b: &[usize]| -> f32 {
                        a.iter()
                            .map(|&x| {
                                b.iter()
                                    .map(|&y| {
                                        if raw[x][y] >= 0.025 {
                                            raw[x][y] * files[x].size.min(files[y].size) as f32
                                        } else {
                                            0.
                                        }
                                    })
                                    .fold(0f32, f32::max)
                            })
                            .sum()
                    };
                    estimated = (side(&gs[i], &gs[j]) + side(&gs[j], &gs[i])) * 0.5;
                } else {
                    for &a in &gs[i] {
                        for &b in &gs[j] {
                            if raw[a][b] >= 0.20 {
                                estimated = estimated
                                    .max(raw[a][b] * files[a].size.min(files[b].size) as f32)
                            }
                        }
                    }
                }
                if estimated >= (if policy >= 10 { 96. } else { 128. }) * 1024.
                    && best.as_ref().is_none_or(|v| estimated > v.0)
                {
                    best = Some((estimated, i, j))
                }
            }
        }
        let Some((_, i, j)) = best else { break };
        let tail = gs.remove(j);
        gs[i].extend(tail);
        let n = bytes.remove(j);
        bytes[i] += n;
    }
    let mut c8 = 0;
    let mut c16 = 0;
    for mut g in gs {
        let n = g.iter().map(|&i| files[i].size).sum::<usize>();
        let multi = g.len() > 1;
        if multi {
            if n <= 8 << 20 {
                c8 += 1
            } else {
                c16 += 1
            }
        }
        // Largest seed, then nearest-neighbor order. Stable ties keep input
        // order; no filename-derived affinity.
        let mut at = 0;
        for i in 1..g.len() {
            if files[g[i]].size > files[g[at]].size {
                at = i
            }
        }
        let mut ids = vec![g.remove(at)];
        while !g.is_empty() {
            let a = *ids.last().unwrap();
            let mut best = 0;
            for i in 1..g.len() {
                if affinity[a][g[i]] > affinity[a][g[best]] {
                    best = i
                }
            }
            ids.push(g.remove(best))
        }
        plans.push((ids.into_iter().map(|i| files[i].id).collect(), multi))
    }
    if c8 + c16 == 0 {
        return Ok(None);
    }
    plans.sort_by_key(|(v, _)| *v.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut st = vec![0; entries.len()];
    let mut pg = vec![false; entries.len()];
    let mut seen = vec![false; entries.len()];
    for (ids, pe) in plans {
        st[out.len()] = ids.len();
        pg[out.len()] = pe;
        for id in ids {
            if seen[id] {
                return Err("PE auto duplicate".into());
            }
            seen[id] = true;
            out.push(entries[id].clone())
        }
    }
    if out.len() != entries.len() || seen.iter().any(|x| !*x) {
        return Err("PE auto incomplete".into());
    }
    *entries = out;
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PEAUTO policy={} solid members={} PE8={} PE16={} strongest={:.3}",
            policy, m, c8, c16, strong
        );
    }
    Ok(Some((st, pg)))
}

pub fn normalized_history(
    h: &[u8],
    j: usize,
    rows: &[crate::manifest::Row],
    starts: &[usize],
    lanes: bool,
) -> Vec<u8> {
    let mut end = j;
    let mut off = h.len();
    let mut spans = Vec::new();
    while end > 0 && off > 0 {
        let mut i = end - 1;
        while i > 0 && starts[i] == 0 {
            i -= 1
        }
        if starts[i] != end - i {
            break;
        }
        let Some(n) = rows[i..end]
            .iter()
            .try_fold(0usize, |a, r| a.checked_add(r.size as usize))
        else {
            break;
        };
        if n > off {
            break;
        }
        let begin = off - n;
        if end - i >= 2
            && n <= CAP
            && rows[i..end]
                .iter()
                .all(|r| is_pe_ext(r.name.rsplit('.').next().unwrap_or("")))
        {
            let sizes: Vec<_> = rows[i..end].iter().map(|r| r.size as usize).collect();
            spans.push((begin, off, sizes));
        }
        off = begin;
        end = i;
    }
    let mut out = Vec::new();
    for (a, b, sizes) in spans.into_iter().rev() {
        if let Some(t) = if lanes {
            transform_lanes(&h[a..b], &sizes)
        } else {
            transform_solid(&h[a..b], &sizes)
        } {
            out.extend_from_slice(&t);
        }
    }
    if out.len() > match9::MAX_HISTORY {
        out.drain(..out.len() - match9::MAX_HISTORY);
    }
    out
}
pub fn cross_encode<F>(
    d: &[u8],
    sizes: &[usize],
    policy: u8,
    h: &[u8],
    raw_history: usize,
    mut best: Vec<u8>,
    mut pack: F,
) -> Vec<u8>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let Some(t) = transform_solid(d, sizes) else {
        return best;
    };
    // Existing PGT2 kept as actual incumbent. A local deep trial uses unchanged
    // framing; normalized history trial has explicit PGT3 marker and raw cap.
    let mut trial = |history: &[u8], stride: usize, cost: u8, cross: bool, best: &mut Vec<u8>| {
        let header = if cross { 13 } else { 9 };
        let lim = best.len().saturating_sub(header).min(t.len());
        if lim <= match9::HEADER {
            return;
        }
        let v = if cost == 0 {
            match9::encode_with_stride_limit(&t, history, stride, lim, |x| pack(x))
        } else if cost == 7 {
            match9::encode_pe_context(&t, history, stride, lim, 5, |x| pack(x))
        } else {
            match9::encode_with_stride_limit_cost(&t, history, stride, lim, cost, |x| pack(x))
        };
        if let Some(v) = v {
            if v.len() + header < best.len() {
                let mut z = if cross {
                    b"PGT3".to_vec()
                } else {
                    b"PGT2".to_vec()
                };
                z.push(2);
                p32(&mut z, t.len());
                if cross {
                    p32(&mut z, raw_history);
                }
                z.extend_from_slice(&v);
                if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
                    eprintln!(
                        "PECROSS win cross={} cost={} stride={} old={} new={} normalized={}",
                        cross,
                        cost,
                        stride,
                        best.len(),
                        z.len(),
                        history.len()
                    );
                }
                *best = z;
            }
        }
    };
    if policy == 2 || policy == 3 {
        trial(&[], 4, 5, false, &mut best);
    }
    if policy == 6 {
        trial(&[], 4, 7, false, &mut best);
    }
    if !h.is_empty() && policy != 3 {
        trial(h, 8, 0, true, &mut best);
        if policy == 2 {
            trial(h, 4, 5, true, &mut best);
        }
        if policy == 6 {
            trial(h, 4, 7, true, &mut best);
        }
    }
    best
}
pub fn required_raw_history(b: &[u8]) -> Option<usize> {
    if b.len() < 13 + match9::HEADER || !b.starts_with(b"PGT3") || !matches!(b[4], 2 | 3) {
        return None;
    }
    let n = le32(b, 9)? as usize;
    (n <= match9::MAX_HISTORY && (n != 0 || b[4] == 3)).then_some(n)
}
pub fn cross_decode<F>(
    b: &[u8],
    sizes: &[usize],
    expected: usize,
    h: &[u8],
    mut unpack: F,
) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if !solid_geometry(sizes, expected)
        || required_raw_history(b).is_none()
        || b.len() >= expected
        || h.is_empty() && required_raw_history(b) != Some(0)
    {
        return Err("PE cross header".into());
    }
    let len = le32(b, 5).unwrap() as usize;
    if len == 0 || len > CAP || b.len() - 13 >= len {
        return Err("PE cross transform size".into());
    }
    let t = match9::decode_with(&b[13..], len, h, |q, k| unpack(q, k))?;
    if t.len() != len {
        return Err("PE cross length".into());
    }
    if b[4] == 3 {
        inverse_lanes(&t, sizes, expected)
    } else {
        inverse_solid(&t, sizes, expected)
    }
}

// PGI3: lane-major reversible PE representation. Instead of putting the
// address map and targets back beside each member's code, combine each
// field class across the group, keeping each member's exact geometry.
fn transform_lanes(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
    if !solid_geometry(sizes, d.len()) {
        return None;
    }
    let mut lanes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![]);
    let mut out = b"PGI3".to_vec();
    p32(&mut out, sizes.len());
    let mut pos = 0;
    for &n in sizes {
        let member = &d[pos..pos + n];
        pos += n;
        let (kind, t) = if let Some(z) = crate::ultrape::encode_variant(member, 15) {
            (3, z)
        } else if let Some(z) = crate::ultrape::encode_executable(member, 15) {
            (3, z)
        } else if let Some(z) = pe9::encode_variant(member, 15) {
            (2, z)
        } else if let Some(z) = filters::pe_forward(member) {
            (1, z)
        } else {
            (0, member.to_vec())
        };
        let parts: [&[u8]; 4] = if t.starts_with(b"PET2") && kind == 3 {
            let head = 24usize.checked_add(2 * le16(&t, 6)? as usize)?;
            let ps = le32(&t, 16)? as usize;
            let rs = le32(&t, 20)? as usize;
            let q = head.checked_add(ps)?;
            let r = q.checked_add(rs)?;
            if r > t.len() {
                return None;
            }
            [&t[..head], &t[head..q], &t[q..r], &t[r..]]
        } else {
            [&[], &[], &t, &[]]
        };
        out.push(kind);
        for k in 0..4 {
            p32(&mut out, parts[k].len());
            lanes[k].extend_from_slice(parts[k]);
        }
    }
    for x in lanes {
        if out.len().checked_add(x.len())? > CAP {
            return None;
        }
        out.extend_from_slice(&x);
    }
    Some(out)
}
fn inverse_lanes(t: &[u8], sizes: &[usize], expected: usize) -> R<Vec<u8>> {
    if !solid_geometry(sizes, expected)
        || t.len() < 8
        || t.len() > CAP
        || !t.starts_with(b"PGI3")
        || le32(t, 4) != Some(sizes.len() as u32)
    {
        return Err("PE lanes header".into());
    }
    let mut p = 8;
    let mut sizes4 = Vec::new();
    let mut total = [0usize; 4];
    for _ in sizes {
        if t.len() - p < 17 {
            return Err("PE lanes member header".into());
        }
        let kind = t[p];
        let mut len = [0usize; 4];
        p += 1;
        for k in 0..4 {
            len[k] = le32(t, p).unwrap() as usize;
            p += 4;
            total[k] = total[k].checked_add(len[k]).ok_or("PE lane overflow")?;
        }
        if kind > 3 || len.iter().sum::<usize>() == 0 {
            return Err("PE lanes kind".into());
        }
        sizes4.push((kind, len));
    }
    if total.iter().try_fold(p, |a, &b| a.checked_add(b)) != Some(t.len()) {
        return Err("PE lanes extent".into());
    }
    let mut cursor = [
        p,
        p + total[0],
        p + total[0] + total[1],
        p + total[0] + total[1] + total[2],
    ];
    let mut out = Vec::with_capacity(expected);
    for (&n, (kind, len)) in sizes.iter().zip(sizes4) {
        let mut m = Vec::with_capacity(len.iter().sum());
        for k in 0..4 {
            let at = cursor[k];
            m.extend_from_slice(&t[at..at + len[k]]);
            cursor[k] += len[k];
        }
        let v = match kind {
            0 if m.len() == n => m,
            1 if m.len() == n => filters::pe_inverse(&m, n).ok_or("PE lane native inverse")?,
            2 => pe9::decode(&m, n)?,
            3 => crate::ultrape::decode(&m, n)?,
            _ => return Err("PE lane member kind".into()),
        };
        if v.len() != n {
            return Err("PE lane member size".into());
        }
        out.extend_from_slice(&v);
    }
    if out.len() != expected {
        return Err("PE lanes output size".into());
    }
    Ok(out)
}
pub fn lane_encode<F>(
    d: &[u8],
    sizes: &[usize],
    h: &[u8],
    raw_history: usize,
    mut best: Vec<u8>,
    mut pack: F,
) -> Vec<u8>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let Some(t) = transform_lanes(d, sizes) else {
        return best;
    };
    for (hist, raw) in [(&[][..], 0), (h, raw_history)] {
        if raw != 0 && hist.is_empty() {
            continue;
        }
        if raw == 0 && !hist.is_empty() {
            continue;
        }
        let lim = best.len().saturating_sub(13).min(t.len());
        if let Some(v) = match9::encode_with_stride_limit_cost(&t, hist, 4, lim, 5, |x| pack(x)) {
            if v.len() + 13 < best.len() {
                let mut z = b"PGT3".to_vec();
                z.push(3);
                p32(&mut z, t.len());
                p32(&mut z, raw);
                z.extend(v);
                if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
                    eprintln!(
                        "PELANE win raw_history={} old={} new={}",
                        raw,
                        best.len(),
                        z.len()
                    );
                }
                best = z;
            }
        }
        if h.is_empty() {
            break;
        }
    }
    best
}

// One local pass rather than trying old, deep, and cross candidates.
// Policy 7: ordinary lookup; policy 8: adaptive deeper lookup. Exact fallback.
pub fn local_context_first<F>(d: &[u8], sizes: &[usize], deep: bool, mut pack: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let t = transform_solid(d, sizes)?;
    let limit = d.len().saturating_sub(HEADER).min(t.len());
    let (stride, cost) = if deep { (4, 5) } else { (8, 0) };
    let best = match9::encode_pe_context(&t, &[], stride, limit, cost, |x| pack(x))?;
    if best.len() + HEADER >= d.len() {
        return None;
    }
    let mut out = b"PGT2".to_vec();
    out.push(2);
    p32(&mut out, t.len());
    out.extend(best);
    Some(out)
}

pub fn local_routed_first<F>(d: &[u8], sizes: &[usize], policy: u8, pack: F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    let (t, policy) = if matches!(policy, 246 | 254) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), peoperand::default_mode()).unwrap_or(t);
        (t, policy)
    } else if matches!(policy, 224 | 226 | 228 | 230 | 232) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), peoperand::default_mode()).unwrap_or(t);
        (t, policy)
    } else if matches!(policy, 220 | 222) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), peoperand::default_mode()).unwrap_or(t);
        (t, policy)
    } else if matches!(policy, 212 | 214 | 216 | 218) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), if policy <= 214 { 5 } else { 3 }).unwrap_or(t);
        (t, policy)
    } else if matches!(policy, 204 | 206 | 208 | 210) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), peoperand::default_mode()).unwrap_or(t);
        (t, policy)
    } else if matches!(policy, 196 | 198 | 200 | 202) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode_width(&t, sizes.len(), (policy - 174) / 2).unwrap_or(t);
        (t, 144)
    } else if matches!(
        policy,
        168 | 170 | 172 | 174 | 176 | 178 | 180 | 182 | 184 | 186
    ) {
        let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        let t = peoperand::encode(&t, sizes.len(), (policy - 166) / 2).unwrap_or(t);
        (t, 144)
    } else if matches!(policy,82|83|98|99|102|103|116..=119|140..=141|144..=147|160|162) {
        let v = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
        (
            v,
            match policy {
                82 => 21,
                83 => 25,
                98 => 96,
                99 => 97,
                102 => 100,
                103 => 101,
                116 => 116,
                117 => 117,
                118 => 118,
                119 => 119,
                140 => 140,
                141 => 141,
                144 => 144,
                145 => 145,
                146 => 146,
                147 => 147,
                160 => 160,
                _ => 162,
            },
        )
    } else {
        (transform_solid(d, sizes)?, policy)
    };
    let limit = d.len().saturating_sub(HEADER).min(t.len());
    if matches!(policy,40..=47|64..=70) {
        let (cost, context, min_prefix) = match policy {
            40 => (5, 10, 16),
            41 => (6, 13, 16),
            42 => (5, 10, 8),
            43 => (6, 13, 8),
            44 => (5, 10, 48),
            45 => (6, 14, 48),
            46 => (5, 10, 40),
            47 => (6, 14, 40),
            64 => (5, 50, 48),
            65 => (5, 51, 48),
            66 => (6, 52, 48),
            67 => (6, 53, 48),
            68 => (5, 60, 48),
            69 => (6, 61, 48),
            70 => (6, 62, 48),
            _ => unreachable!(),
        };
        let best = match9::encode_pe_patch(&t, limit, cost, context, min_prefix, |x| pack(x))?;
        if best.len() + HEADER >= d.len() {
            return None;
        }
        let mut out = b"PGT2".to_vec();
        out.push(2);
        p32(&mut out, t.len());
        out.extend(best);
        return Some(out);
    }
    if crate::t3_split_allowed() && std::env::var_os("ASYM_T3_PE_SPLIT").is_some() {
        if let Some(v) = pe_split(&t, d.len(), &pack) {
            return Some(v);
        }
    }
    let (stride, cost, context) = match policy {
        9 => (8, 0, 3),
        10 => (4, 5, 3),
        11 => (4, 5, 4),
        12 => (4, 5, 2),
        13 => (4, 5, 5),
        14 => (4, 5, 6),
        15 => (8, 0, 6),
        16 => (4, 5, 7),
        17 => (4, 5, 8),
        18 => (4, 5, 9),
        19 => (4, 6, 9),
        20 => (4, 6, 7),
        21 => (4, 5, 10),
        22 => (4, 6, 11),
        23 => (4, 6, 12),
        24 => (4, 6, 13),
        25 => (4, 6, 14),
        26 => (4, 6, 15),
        96 => (4, 5, 70),
        97 => (4, 6, 71),
        100 => (4, 5, 72),
        101 => (4, 6, 73),
        116 => (4, 5, 78),
        117 => (4, 6, 79),
        118 => (4, 5, 80),
        119 => (4, 6, 81),
        140 => (4, 5, 90),
        141 => (4, 6, 91),
        144 => (4, 5, 94),
        220 => (4, 9, if d.len() >= 12 << 20 { 102 } else { 94 }),
        246 => (4, 9, if d.len() >= 12 << 20 { 118 } else { 94 }),
        254 => (4, 9, if d.len() >= 6 << 20 { 118 } else { 94 }),
        224 => (4, 9, if d.len() >= 12 << 20 { 108 } else { 94 }),
        226 => (4, 9, if d.len() >= 12 << 20 { 110 } else { 94 }),
        228 => (4, 9, if d.len() >= 12 << 20 { 112 } else { 94 }),
        230 => (4, 9, if d.len() >= 12 << 20 { 114 } else { 94 }),
        232 => (4, 9, if d.len() >= 12 << 20 { 116 } else { 94 }),
        222 => (4, 9, if d.len() >= 10 << 20 { 102 } else { 94 }),
        212 => (4, 5, 102),
        214 => (4, 9, 102),
        216 => (4, 5, 102),
        218 => (4, 9, 102),
        204 => (4, 7, 94),
        206 => (4, 8, 94),
        208 => (4, 9, 94),
        210 => (4, 10, 94),
        145 => (4, 6, 95),
        146 => (4, 5, 96),
        147 => (4, 6, 97),
        160 => (4, 5, 91),
        162 => (4, 5, 95),
        50 => (4, 6, 50),
        51 => (4, 6, 51),
        52 => (4, 6, 52),
        53 => (4, 6, 53),
        60 => (4, 6, 60),
        61 => (4, 6, 61),
        62 => (4, 6, 62),
        63 => (4, 5, 60),
        _ => return None,
    };
    let best = match9::encode_pe_routed(&t, &[], stride, limit, cost, context, |x| pack(x))?;
    if best.len() + HEADER >= d.len() {
        return None;
    }
    let mut out = b"PGT2".to_vec();
    out.push(2);
    p32(&mut out, t.len());
    out.extend(best);
    Some(out)
}

pub fn prepare_global(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
    let t = transform_sections(d, sizes).or_else(|| transform_solid(d, sizes))?;
    Some(peoperand::encode(&t, sizes.len(), peoperand::default_mode()).unwrap_or(t))
}
pub fn encode_global_prepared<F>(
    raw_size: usize,
    t: &[u8],
    history: &[u8],
    policy: u8,
    pack: F,
) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    let (cost, context) = match policy {
        140 => (5, 90),
        141 => (6, 91),
        144 => (5, 94),
        220 => (9, if raw_size >= 12 << 20 { 102 } else { 94 }),
        228 => (9, if raw_size >= 12 << 20 { 112 } else { 94 }),
        246 => (9, if raw_size >= 12 << 20 { 118 } else { 94 }),
        254 => (9, if raw_size >= 6 << 20 { 118 } else { 94 }),
        _ => return None,
    };
    let limit = raw_size.saturating_sub(HEADER).min(t.len());
    if history.is_empty()
        && crate::t3_split_allowed()
        && std::env::var_os("ASYM_T3_PE_SPLIT").is_some()
    {
        if let Some(v) = pe_split(t, raw_size, &pack) {
            return Some(v);
        }
    }
    let best = match9::encode_pe_routed(t, history, 4, limit, cost, context, |x| pack(x))?;
    if best.len() + HEADER >= raw_size {
        return None;
    }
    let mut out = if history.is_empty() {
        b"PGT2".to_vec()
    } else {
        b"PGX1".to_vec()
    };
    out.push(2);
    p32(&mut out, t.len());
    out.extend(best);
    Some(out)
}
pub fn decode_global<F>(
    b: &[u8],
    sizes: &[usize],
    expected: usize,
    history: &[u8],
    mut unpack: F,
) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if history.is_empty()
        || history.len() > crate::globaldict::MAX_DICT
        || !solid_geometry(sizes, expected)
        || b.len() < HEADER
        || b.len() >= expected
        || b.get(..4) != Some(b"PGX1")
        || b[4] != 2
    {
        return Err("PE global group header".into());
    }
    let n = le32(b, 5).unwrap() as usize;
    if n == 0 || n > CAP || b.len() - HEADER >= n {
        return Err("PE global envelope size".into());
    }
    let t0 = std::time::Instant::now();
    let t = match9::decode_with(&b[HEADER..], n, history, |q, k| unpack(q, k))?;
    if t.len() != n {
        return Err("PE global envelope output".into());
    }
    let a = t0.elapsed().as_nanos();
    let t1 = std::time::Instant::now();
    let out = inverse_solid(&t, sizes, expected);
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PE_PROFILE raw={} lzm_ns={} inverse_ns={}",
            expected,
            a,
            t1.elapsed().as_nanos()
        );
    }
    out
}

#[cfg(test)]
mod pyd_route_tests {
    use super::*;
    fn example() -> Vec<u8> {
        let mut b = vec![0; 1024];
        b[..2].copy_from_slice(b"MZ");
        b[60..64].copy_from_slice(&64u32.to_le_bytes());
        b[64..68].copy_from_slice(b"PE\0\0");
        b[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
        b[70..72].copy_from_slice(&1u16.to_le_bytes());
        b[84..86].copy_from_slice(&112u16.to_le_bytes());
        b[86..88].copy_from_slice(&0x2000u16.to_le_bytes());
        b[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        let q = 200;
        b[q + 16..q + 20].copy_from_slice(&512u32.to_le_bytes());
        b[q + 20..q + 24].copy_from_slice(&512u32.to_le_bytes());
        b
    }
    #[test]
    fn independent_inverse_tasks_exact() {
        let mut b = example();
        let n = 128 * 1024;
        b.resize(n, 0x90);
        b[88 + 56..88 + 60].copy_from_slice(&((n as u32) + 0x2000).to_le_bytes());
        b[200 + 12..200 + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        b[200 + 16..200 + 20].copy_from_slice(&((n - 512) as u32).to_le_bytes());
        b[200 + 36..200 + 40].copy_from_slice(&0x60000020u32.to_le_bytes());
        for i in (512..n - 5).step_by(31) {
            b[i..i + 5].copy_from_slice(&[0xe8, 1, 2, 3, 4]);
        }
        let z = crate::ultrape::encode_executable(&b, 1).unwrap();
        assert_eq!(z.len(), n + 16);
        let header: [u8; 16] = z[..16].try_into().unwrap();
        let mut group = z[16..].repeat(4);
        let tasks: Vec<_> = (0..4).map(|i| (i * n, n, header)).collect();
        assert!(inverse_tasks(&mut group, &tasks).is_ok());
        assert_eq!(group, b.repeat(4));
        let mut bad = z[16..].repeat(4);
        bad[n + 500] ^= 1;
        assert!(inverse_tasks(&mut bad, &tasks).is_err());
    }
    #[test]
    fn valid_pe_dll_required() {
        let b = example();
        assert_eq!(pyd_header(&b, b.len()), Some((0x8664, false, true)));
        assert!(pyd_header(&b[..239], b.len()).is_none());
        let mut z = b.clone();
        z[86..88].fill(0);
        assert!(pyd_header(&z, z.len()).is_none());
        let mut z = b.clone();
        z[68..70].copy_from_slice(&0x14cu16.to_le_bytes());
        assert!(pyd_header(&z, z.len()).is_none());
        let mut z = b.clone();
        z[220..224].copy_from_slice(&768u32.to_le_bytes());
        assert!(pyd_header(&z, z.len()).is_none());
        assert!(pyd_header(b"not a PE", 1024).is_none());
    }
}
#[cfg(test)]
mod t3_pe_split_tests {
    use super::*;
    #[test]
    fn split_pgo_lanes_exact() {
        let a = 512 * 1024;
        let b = 512 * 1024;
        let mut d = b"PGO1".to_vec();
        p32(&mut d, 2);
        for _ in 0..2 {
            d.push(0);
            p32(&mut d, (a + b) / 2);
            d.push(2);
            d.push(1);
            p32(&mut d, a / 2);
            d.push(3);
            p32(&mut d, b / 2);
        }
        d.push(0);
        d.extend((0..a).map(|i| ((i / 31) % 19) as u8));
        d.push(0);
        d.extend((0..b).map(|i| ((i / 7) % 13) as u8));
        let (x, y) = pe_code_span(&d).unwrap();
        let enc =
            crate::elf_route::split_encode_range(&d, x, y, d.len(), 112, 133, &|_| None).unwrap();
        let (decoded, u, v) = crate::elf_route::split_decode_range(&enc, d.len(), &|_, _| {
            Err("native unexpected".into())
        })
        .unwrap();
        assert_eq!((x, y), (u, v));
        assert_eq!(decoded, d);
        assert_eq!(pe_code_span(&decoded), Some((u, v)));
    }
}

// T8: reuse existing standalone normalized PE section/operand lanes.
// Marker PYS1 is a single whole-file route separate from group records.
pub fn single_pyd<F>(d: &[u8], pack: F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    if d.len() < 128 * 1024 || d.len() > CAP - 65536 || pyd_header(d, d.len()).is_none() {
        return None;
    }
    let mode = std::env::var("ASYM_T8_PYD_MODE").unwrap_or_else(|_| {
        if d.len() >= 1024 * 1024 {
            "split".into()
        } else {
            "routed".into()
        }
    });
    let operand = std::env::var("ASYM_T8_PYD_OPERAND")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(5);
    let raw = transform_sections(d, &[d.len()])?;
    let t = if operand == 0 {
        raw
    } else {
        peoperand::encode(&raw, 1, operand).unwrap_or(raw)
    };
    let len = t.len();
    let start = std::time::Instant::now();
    let limit = d.len().checked_sub(HEADER + 4)?;
    let split = if mode == "split" {
        pe_code_span(&t).and_then(|(a, b)| {
            let ctx = |key: &str, def| {
                std::env::var(key)
                    .ok()
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or(def)
            };
            crate::elf_route::split_encode_range(
                &t,
                a,
                b,
                limit,
                ctx("ASYM_T8_PYD_CODE_CONTEXT", 94),
                ctx("ASYM_T8_PYD_REST_CONTEXT", 94),
                &pack,
            )
        })
    } else {
        None
    };
    let (k, z) = if let Some(z) = split {
        (3, z)
    } else if mode == "native" {
        (1, pack(&t)?)
    } else {
        let ctx = std::env::var("ASYM_T8_PYD_CONTEXT")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(94);
        let bonus = std::env::var("ASYM_T8_PYD_BONUS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        (
            2,
            match9::encode_pe_routed_priced(&t, &[], 4, limit, 9, ctx, Some(bonus), &pack)?,
        )
    };
    if z.len() >= limit || z.len() >= len {
        return None;
    }
    let mut out = b"PYS1PGT2".to_vec();
    out.push(k);
    p32(&mut out, len);
    out.extend(z);
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PYS1 raw={} mode={} operand={} bytes={} route_ms={:.2}",
            d.len(),
            mode,
            operand,
            out.len(),
            start.elapsed().as_secs_f64() * 1000.
        );
    }
    Some(out)
}
pub fn single_pyd_decode<F>(b: &[u8], expected: usize, unpack: F) -> R<Vec<u8>>
where
    F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
{
    if expected < 128 * 1024 || expected > CAP - 65536 || !b.starts_with(b"PYS1") {
        return Err("PYD single bounds".into());
    }
    let v = decode_solid_group(&b[4..], &[expected], expected, unpack)?;
    if pyd_header(&v, expected).is_none() {
        return Err("PYD single restored structure".into());
    }
    Ok(v)
}
