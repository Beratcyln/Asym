//! UFX1 optional Ultra6 wrapper; unchanged inner ULZ and existing transforms.
//! Caller supplies exact member lengths in group order; singletons use [len].
use crate::{ultra, ultraglb, ultrape};
const CAP: usize = 16 << 20;
const MAX_MEMBERS: usize = 128;
fn read32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn put32(o: &mut Vec<u8>, n: usize) {
    o.extend_from_slice(&(n as u32).to_le_bytes());
}
#[allow(dead_code)]
pub fn transform(d: &[u8], members: &[usize]) -> Option<Vec<u8>> {
    transform_policy(d, members, 3)
}
pub fn transform_policy(d: &[u8], members: &[usize], policy: u8) -> Option<Vec<u8>> {
    if policy == 0
        || policy > 15
        || d.len() > CAP
        || members.is_empty()
        || members.len() > MAX_MEMBERS
        || members.iter().any(|&n| n == 0)
        || members.iter().try_fold(0usize, |a, &b| a.checked_add(b))? != d.len()
    {
        return None;
    }
    let mut parts: Vec<(u8, Option<Vec<u8>>)> = Vec::with_capacity(members.len());
    let (mut at, mut count, mut total) = (0usize, 0usize, 0usize);
    for &n in members {
        let src = d.get(at..at + n)?;
        let (kind, c) = if policy & 1 != 0 && src.starts_with(b"glTF") {
            (1, ultraglb::encode_fast(src))
        } else if policy & 8 != 0 && src.starts_with(b"MZ") {
            (
                2,
                ultrape::encode_variant(src, 15).or_else(|| ultrape::encode_meta_fast(src)),
            )
        } else if policy & 4 != 0 && src.starts_with(b"MZ") {
            (
                2,
                ultrape::encode_executable(src, 15).or_else(|| ultrape::encode_meta_fast(src)),
            )
        } else if policy & 2 != 0 && src.starts_with(b"MZ") {
            (2, ultrape::encode_meta_fast(src))
        } else {
            (0, None)
        };
        if c.is_some() {
            count += 1;
        }
        total = total.checked_add(c.as_ref().map_or(n, Vec::len))?;
        parts.push((if c.is_some() { kind } else { 0 }, c));
        at += n;
        if total > CAP {
            return None;
        }
    }
    let head = 12 + 9 * members.len();
    if count == 0 || head + total > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(head + total);
    out.extend_from_slice(b"UFT1");
    put32(&mut out, d.len());
    put32(&mut out, members.len());
    for (&n, (kind, v)) in members.iter().zip(&parts) {
        out.push(*kind);
        put32(&mut out, n);
        put32(&mut out, v.as_ref().map_or(n, Vec::len));
    }
    let mut at = 0;
    for (&n, (_, v)) in members.iter().zip(parts) {
        if let Some(v) = v {
            out.extend_from_slice(&v)
        } else {
            out.extend_from_slice(d.get(at..at + n)?)
        }
        at += n;
    }
    Some(out)
}
fn inverse_inner(d: &[u8], expected: usize) -> Option<Vec<u8>> {
    if d.len() > CAP || expected > CAP || d.get(..4)? != b"UFT1" || read32(d, 4)? != expected {
        return None;
    }
    let count = read32(d, 8)?;
    if count == 0 || count > MAX_MEMBERS {
        return None;
    }
    let mut p = 12 + count * 9;
    let mut out = Vec::with_capacity(expected);
    for i in 0..count {
        let at = 12 + i * 9;
        let kind = *d.get(at)?;
        let n = read32(d, at + 1)?;
        let z = read32(d, at + 5)?;
        if n == 0 || n > expected - out.len() || z == 0 {
            return None;
        }
        let v = d.get(p..p.checked_add(z)?)?;
        p += z;
        match kind {
            0 => {
                if z != n {
                    return None;
                }
                out.extend_from_slice(v);
            }
            1 => {
                let x = ultraglb::decode(v, n).ok()?;
                if x.len() != n {
                    return None;
                }
                out.extend(x);
            }
            2 => {
                let x = ultrape::decode(v, n).ok()?;
                if x.len() != n {
                    return None;
                }
                out.extend(x);
            }
            _ => return None,
        }
    }
    if p != d.len() || out.len() != expected {
        return None;
    }
    Some(out)
}
pub fn inverse(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    inverse_inner(d, expected).ok_or_else(|| "UFT1 geometry".into())
}
/// Strict size gate against already encoded original Ultra payload (or raw).
/// This is a bounded competing candidate only on validated static GLB/CLR.
#[allow(dead_code)]
pub fn encode(d: &[u8], members: &[usize], mode: u8, limit: usize) -> Option<Vec<u8>> {
    encode_policy(d, members, mode, limit, 3)
}
pub fn encode_policy(
    d: &[u8],
    members: &[usize],
    mode: u8,
    limit: usize,
    policy: u8,
) -> Option<Vec<u8>> {
    let t = transform_policy(d, members, policy)?;
    let f = ultra::encode_mode(&t, mode)?;
    let lim = limit.min(d.len());
    if f.len() + 8 >= lim {
        return None;
    }
    let mut out = Vec::with_capacity(f.len() + 8);
    out.extend_from_slice(b"UFX1");
    put32(&mut out, t.len());
    out.extend_from_slice(&f);
    Some(out)
}
pub fn decode(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if d.len() < 9 || d.get(..4) != Some(b"UFX1") || expected > CAP || d.len() >= expected {
        return Err("UFX1 header/size".into());
    }
    let n = read32(d, 4).ok_or("UFX1 length")?;
    if n > CAP || n < 12 {
        return Err("UFX1 transform cap".into());
    }
    let t = ultra::decode(&d[8..], n)?;
    inverse(&t, expected)
}
