// T8: bounded, reversible, independent whole-file specializations.
// Preserve the incumbent unless the entire framed candidate is smaller.
// The outer archive still verifies exact bytes with its normal SHA-256.
use crate::{codec::Codec, CAP};
const TAG: &[u8; 4] = b"TX81";
const HEAD: usize = 10;
pub fn kind(name: &str) -> Option<(u8, &str)> {
    let ext = name.rsplit('.').next()?;
    if ext.eq_ignore_ascii_case("ply") {
        Some((1, "ply"))
    } else if ext.eq_ignore_ascii_case("obj") {
        Some((1, "obj"))
    } else if ext.eq_ignore_ascii_case("wav") {
        Some((2, "wav"))
    } else if ext.eq_ignore_ascii_case("tiff")
        || ext.eq_ignore_ascii_case("tif")
        || ext.eq_ignore_ascii_case("dng")
        || ext.eq_ignore_ascii_case("cr2")
        || ext.eq_ignore_ascii_case("nef")
        || ext.eq_ignore_ascii_case("arw")
    {
        Some((3, "tiff"))
    } else if ext.eq_ignore_ascii_case("pyd") {
        Some((4, "pyd"))
    } else if ext.eq_ignore_ascii_case("bmp") {
        Some((5, "bmp"))
    } else if ext.eq_ignore_ascii_case("ppm") {
        Some((5, "ppm"))
    } else if ext.eq_ignore_ascii_case("pgm") {
        Some((5, "pgm"))
    } else if ext.eq_ignore_ascii_case("pbm") {
        Some((5, "pbm"))
    } else if ext.eq_ignore_ascii_case("pnm") {
        Some((5, "pnm"))
    } else if ext.eq_ignore_ascii_case("tga") {
        Some((5, "tga"))
    } else if ext.eq_ignore_ascii_case("npy") {
        Some((6, "npy"))
    } else if ext.eq_ignore_ascii_case("mat") {
        Some((6, "mat"))
    } else if ext.eq_ignore_ascii_case("gz") {
        Some((7, "gz"))
    } else if ext.eq_ignore_ascii_case("jpg")
        || ext.eq_ignore_ascii_case("jpeg")
        || ext.eq_ignore_ascii_case("jpe")
    {
        Some((8, "jpeg"))
    } else if ext.eq_ignore_ascii_case("mkv") || ext.eq_ignore_ascii_case("webm") {
        Some((10, "mkv"))
    } else if ext.eq_ignore_ascii_case("pak") {
        Some((11, "pak"))
    } else if ext.eq_ignore_ascii_case("ico") {
        Some((12, "ico"))
    } else {
        None
    }
}
pub fn enabled(name: &str) -> Option<(u8, &str)> {
    let v = kind(name)?;
    if let Ok(s) = std::env::var("ASYM_T8_TYPES") {
        if !s.split(',').any(|t| t == v.1 || t == "all") {
            return None;
        }
    }
    Some(v)
}
fn progressive_hint(d: &[u8]) -> bool {
    if !d.starts_with(b"\xff\xd8") {
        return false;
    }
    let mut p = 2usize;
    while p + 4 <= d.len() && p < 1024 * 1024 {
        if d[p] != 0xff {
            return false;
        }
        while p < d.len() && d[p] == 0xff {
            p += 1
        }
        let Some(&m) = d.get(p) else { return false };
        p += 1;
        if m == 0xc2 {
            return true;
        }
        if matches!(m, 0xda | 0xd9) {
            return false;
        }
        if matches!(m, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let Some(b) = d.get(p..p + 2) else {
            return false;
        };
        let n = u16::from_be_bytes([b[0], b[1]]) as usize;
        if n < 2 {
            return false;
        }
        let Some(q) = p.checked_add(n) else {
            return false;
        };
        if q > d.len() {
            return false;
        }
        p = q;
    }
    false
}
fn ffv1_hint(src: &[u8]) -> bool {
    src.starts_with(b"\x1a\x45\xdf\xa3")
        && src[..src.len().min(1024 * 1024)]
            .windows(6)
            .any(|x| x == b"V_FFV1")
}
pub fn eligible_video_prefix(name: &str, src: &[u8]) -> bool {
    matches!(enabled(name), Some((10, _))) && src.len() <= CAP && ffv1_hint(src)
}
pub fn eligible(name: &str, src: &[u8]) -> bool {
    if src.len() < 128 || src.len() > CAP {
        return false;
    }
    let Some((k, e)) = enabled(name) else {
        return false;
    };
    match k {
        1 if e == "ply" => src.starts_with(b"ply"),
        2 => src.starts_with(b"RIFF") && src.get(8..12) == Some(b"WAVE"),
        3 => src.starts_with(b"II") || src.starts_with(b"MM"),
        4 => src.len() >= 128 * 1024 && src.starts_with(b"MZ"),
        5 if e == "bmp" => src.starts_with(b"BM"),
        6 if e == "npy" => src.starts_with(b"\x93NUMPY"),
        7 => src.starts_with(b"\x1f\x8b"),
        8 => progressive_hint(src),
        10 => ffv1_hint(src),
        11 => crate::pakroute::hint(src),
        12 => crate::icoroute::hint(src),
        _ => true,
    }
}
fn transform(typ: u8, extension: &str, src: &[u8]) -> Option<Vec<u8>> {
    match typ {
        1 => crate::t8mesh::encode(src, extension),
        2 => crate::t8wav::encode(src, extension),
        3 => crate::t8tiff::encode(src, extension),
        5 => crate::raster9::encode(src, extension),
        6 => crate::numeric9::encode(src, extension),
        7 => crate::gzip9::encode(src, extension),
        12 => crate::icoroute::encode(src),
        _ => None,
    }
}
fn restore(typ: u8, t: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    match typ {
        1 => crate::t8mesh::decode(t, expected),
        2 => crate::t8wav::decode(t, expected),
        3 => crate::t8tiff::decode(t, expected),
        5 => crate::raster9::decode(t, expected),
        6 => crate::numeric9::decode(t, expected),
        7 => crate::gzip9::decode(t, expected),
        12 => crate::icoroute::decode(t, expected),
        _ => Err("T8 type".into()),
    }
}
pub fn candidate(
    name: &str,
    src: &[u8],
    limit: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<(u8, Vec<u8>)> {
    let (typ, ext) = enabled(name)?;
    if src.len() < 128 || src.len() > CAP || limit <= HEAD {
        return None;
    }
    if typ == 4 {
        return crate::pegroup::single_pyd(src, |q| lean.pack(full, q, strong, gate).ok())
            .filter(|z| z.len() < limit)
            .map(|z| (12, z));
    }
    if typ == 8 {
        return crate::image::encode_progressive(src)
            .filter(|z| z.len() < limit)
            .map(|z| (15, z));
    }
    if typ == 10 {
        // Codec-specific hint only: the data is still compressed byte-for-byte.
        // FFV1 packet separation trials lost; an own BWT incumbent trial was better.
        if ffv1_hint(src) {
            return lean
                .pack_bwt(src)
                .ok()
                .filter(|z| z.len() < limit)
                .map(|z| (1, z));
        }
        return None;
    }
    if typ == 11 {
        let t = crate::pakroute::encode(src, lean, full, strong, gate)?;
        if t.is_empty() || t.len() > CAP || t.len().checked_add(HEAD)? >= limit {
            return None;
        }
        let mut out = Vec::with_capacity(HEAD + t.len());
        out.extend_from_slice(TAG);
        out.push(typ);
        out.push(0u8);
        out.extend_from_slice(&(t.len() as u32).to_le_bytes());
        out.extend(t);
        return Some((12, out));
    }
    let t = transform(typ, ext, src)?;
    if t.is_empty() || t.len() > CAP {
        return None;
    }
    // Already-encoded type transforms can be returned directly, without
    // forcing a second compression trial on a high-entropy coded payload.
    let mut best = if t.len().checked_add(HEAD)? < limit {
        Some((0u8, t.clone()))
    } else {
        None
    };
    if !matches!(typ, 2 | 7) || best.is_none() {
        if let Ok(z) = lean.pack(full, &t, strong, gate) {
            if z.len() < t.len()
                && z.len().checked_add(HEAD)? < limit
                && best.as_ref().is_none_or(|(_, b)| z.len() < b.len())
            {
                best = Some((1, z));
            }
        }
    }
    if let Some(alt) = std::env::var_os("ASYM_T8_ALT") {
        if alt == "1" && !matches!(typ, 2 | 7) {
            if let Some(z) = crate::ultra::encode_mode(&t, 2) {
                if z.len() < t.len()
                    && z.len().checked_add(HEAD)? < limit
                    && best.as_ref().is_none_or(|(_, b)| z.len() < b.len())
                {
                    best = Some((2, z));
                }
            }
        }
    }
    let (coding, z) = best?;
    let mut out = Vec::with_capacity(HEAD + z.len());
    out.extend_from_slice(TAG);
    out.push(typ);
    out.push(coding);
    out.extend_from_slice(&(t.len() as u32).to_le_bytes());
    out.extend(z);
    Some((12, out))
}
pub fn decode(b: &[u8], expected: usize, lean: &Codec) -> Result<Vec<u8>, String> {
    if b.len() < HEAD || &b[..4] != TAG || expected > CAP || b.len() >= expected {
        return Err("T8 frame geometry".into());
    }
    let typ = b[4];
    let coding = b[5];
    let n = u32::from_le_bytes(b[6..10].try_into().unwrap()) as usize;
    if !(1..=CAP).contains(&n) {
        return Err("T8 transform cap".into());
    }
    let z = &b[HEAD..];
    let t = match coding {
        0 if z.len() == n => z.to_vec(),
        1 if z.len() < n => lean.decode(z, n)?,
        2 if z.len() < n => crate::ultra::decode(z, n)?,
        _ => return Err("T8 payload length".into()),
    };
    let d = if typ == 11 {
        crate::pakroute::decode(&t, expected, lean)?
    } else {
        restore(typ, &t, expected)?
    };
    if d.len() != expected {
        return Err("T8 inverse length".into());
    }
    Ok(d)
}
// Experimental speed profile only; this is a heuristic, NOT a proof against
// a smaller baseline archive. Default always compares complete candidates.
pub fn fast_enough(name: &str, raw: usize, packed: usize) -> bool {
    match kind(name) {
        Some((1, "ply")) => packed.saturating_mul(16) < raw,
        Some((1, "obj")) => packed.saturating_mul(14) < raw,
        Some((2, _)) => packed.saturating_mul(100) < raw.saturating_mul(44),
        Some((3, _)) => packed.saturating_mul(10) < raw,
        Some((4, _)) => packed.saturating_mul(100) < raw.saturating_mul(26),
        _ => false,
    }
}
