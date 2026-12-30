//! Independent reversible SFNT glyph and numeric-table lanes.
const CAP: usize = 16 << 20;
const HDR: usize = 40;
type Span = (usize, usize);
fn u16b(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32b(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn u32l(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn put(o: &mut Vec<u8>, x: usize) {
    o.extend_from_slice(&(x as u32).to_le_bytes())
}
#[derive(Default)]
struct Font {
    glyph: Option<Span>,
    loca: Vec<usize>,
    planes: Vec<Span>,
}
fn parse(d: &[u8]) -> Option<Font> {
    if d.len() < 12
        || d.len() > CAP
        || !(d.starts_with(b"\0\x01\0\0") || d.starts_with(b"OTTO") || d.starts_with(b"true"))
    {
        return None;
    }
    let n = u16b(d, 4)?;
    if n == 0 || n > 128 {
        return None;
    }
    let dir = 12 + n * 16;
    if dir > d.len() {
        return None;
    }
    let mut tables = Vec::<([u8; 4], Span)>::with_capacity(n);
    let mut ranges = Vec::with_capacity(n);
    for i in 0..n {
        let p = 12 + i * 16;
        let tag: [u8; 4] = d[p..p + 4].try_into().ok()?;
        let off = u32b(d, p + 8)?;
        let len = u32b(d, p + 12)?;
        let end = off.checked_add(len)?;
        if end > d.len() || len != 0 && off < dir || tables.iter().any(|(t, _)| *t == tag) {
            return None;
        }
        if len != 0 {
            ranges.push((off, end));
        }
        tables.push((tag, (off, len)));
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[0].1 > w[1].0) {
        return None;
    }
    let get =
        |tag: &[u8; 4]| -> Option<Span> { tables.iter().find(|(t, _)| t == tag).map(|(_, s)| *s) };
    let mut f = Font::default();
    for tag in [b"GPOS", b"GSUB", b"hmtx", b"vmtx", b"kern", b"cmap"] {
        if let Some((off, len)) = get(tag) {
            if len >= 1024 {
                f.planes.push((off, len));
            }
        }
    }
    if let Some((go, gl)) = get(b"glyf") {
        if gl != 0 {
            let (head, hl) = get(b"head")?;
            let (maxp, ml) = get(b"maxp")?;
            let (lo, ll) = get(b"loca")?;
            if hl < 54 || ml < 6 {
                return None;
            }
            let form = u16b(d, head + 50)?;
            let count = u16b(d, maxp + 4)?;
            let w = match form {
                0 => 2,
                1 => 4,
                _ => return None,
            };
            if count == 0 || (count + 1) * w > ll {
                return None;
            }
            let mut last = 0;
            for j in 0..=count {
                let q = lo + j * w;
                let z = if w == 2 { u16b(d, q)? * 2 } else { u32b(d, q)? };
                if z < last || z > gl || j == 0 && z != 0 {
                    return None;
                }
                f.loca.push(z);
                last = z;
            }
            f.glyph = Some((go, gl));
        }
    }
    Some(f)
}
fn flags(d: &[u8], points: usize) -> Option<(usize, usize, usize)> {
    let (mut p, mut seen, mut xs, mut ys) = (0usize, 0usize, 0usize, 0usize);
    while seen < points {
        let a = *d.get(p)?;
        p += 1;
        let count = if a & 8 != 0 {
            let x = *d.get(p)? as usize;
            p += 1;
            x + 1
        } else {
            1
        };
        if count > points - seen {
            return None;
        }
        seen += count;
        xs += count
            * if a & 2 != 0 {
                1
            } else if a & 16 != 0 {
                0
            } else {
                2
            };
        ys += count
            * if a & 4 != 0 {
                1
            } else if a & 32 != 0 {
                0
            } else {
                2
            };
    }
    Some((p, xs, ys))
}

// Coordinate widths are already implicit in TrueType point flags. Separate
// short deltas and the high/low planes of long deltas with no extra wire
// bytes. Preserve original flags, sign extension and exact encoding.
fn coord_runs(
    mut d: &[u8],
    mut points: usize,
    mut f: impl FnMut(u8, usize) -> Option<()>,
) -> Option<()> {
    while points > 0 {
        let a = *d.first()?;
        d = &d[1..];
        let n = if a & 8 != 0 {
            let n = *d.first()? as usize + 1;
            d = &d[1..];
            n
        } else {
            1
        };
        if n > points {
            return None;
        }
        f(a, n)?;
        points -= n;
    }
    Some(())
}
#[inline]
fn cw(a: u8, axis: usize) -> usize {
    let (short, same) = if axis == 0 { (2, 16) } else { (4, 32) };
    if a & short != 0 {
        1
    } else if a & same != 0 {
        0
    } else {
        2
    }
}
fn coord_split(
    flag: &[u8],
    points: usize,
    axis: usize,
    mut bytes: &[u8],
    out: &mut [Vec<u8>; 3],
) -> Option<()> {
    coord_runs(flag, points, |a, n| {
        match cw(a, axis) {
            1 => out[0].extend_from_slice(take(&mut bytes, n)?),
            2 => {
                let b = take(&mut bytes, n.checked_mul(2)?)?;
                for v in b.chunks_exact(2) {
                    out[1].push(v[0]);
                    out[2].push(v[1]);
                }
            }
            _ => {}
        }
        Some(())
    })?;
    if !bytes.is_empty() {
        return None;
    }
    Some(())
}
fn coord_restore(
    flag: &[u8],
    points: usize,
    axis: usize,
    lanes: &mut [&[u8]; 3],
    out: &mut [u8],
) -> Option<()> {
    let mut p = 0usize;
    coord_runs(flag, points, |a, n| {
        match cw(a, axis) {
            1 => {
                let end = p.checked_add(n)?;
                out.get_mut(p..end)?
                    .copy_from_slice(take(&mut lanes[0], n)?);
                p = end
            }
            2 => {
                let end = p.checked_add(n.checked_mul(2)?)?;
                let hi = take(&mut lanes[1], n)?;
                let lo = take(&mut lanes[2], n)?;
                for (i, b) in out.get_mut(p..end)?.chunks_exact_mut(2).enumerate() {
                    b[0] = hi[i];
                    b[1] = lo[i]
                }
                p = end
            }
            _ => {}
        }
        Some(())
    })?;
    if p != out.len() {
        return None;
    }
    Some(())
}
fn coord_totals(font: &Font, mut hdr: &[u8], mut fs: &[u8]) -> Option<[[usize; 3]; 2]> {
    let mut counts = [[0usize; 3]; 2];
    for w in font.loca.windows(2) {
        if w[0] == w[1] {
            continue;
        }
        let head = take(&mut hdr, 10)?;
        let nc = u16b(head, 0)? as i16;
        if nc < 0 {
            continue;
        }
        let rest = take(&mut hdr, nc as usize * 2 + 2)?;
        let points = if nc == 0 {
            0
        } else {
            u16b(rest, nc as usize * 2 - 2)? + 1
        };
        let (fl, _, _) = flags(fs, points)?;
        let f = take(&mut fs, fl)?;
        coord_runs(f, points, |a, n| {
            for axis in 0..2 {
                match cw(a, axis) {
                    1 => counts[axis][0] = counts[axis][0].checked_add(n)?,
                    2 => {
                        counts[axis][1] = counts[axis][1].checked_add(n)?;
                        counts[axis][2] = counts[axis][2].checked_add(n)?
                    }
                    _ => {}
                }
            }
            Some(())
        })?;
    }
    if !hdr.is_empty() || !fs.is_empty() {
        return None;
    }
    Some(counts)
}
fn plane(d: &mut [u8], inv: bool) {
    let n = d.len() / 2;
    let old = d[..n * 2].to_vec();
    if inv {
        for i in 0..n {
            d[2 * i] = old[i];
            d[2 * i + 1] = old[n + i];
        }
    } else {
        for i in 0..n {
            d[i] = old[2 * i];
            d[n + i] = old[2 * i + 1];
        }
    }
}

// loca is a monotone array of offsets. Store the increments in separate
// byte planes. The number and width are already in maxp/head; no header
// bytes or extra metadata, and exact original offsets are reconstructed.
fn font_table(d: &[u8], tag: &[u8; 4]) -> Option<Span> {
    let n = u16b(d, 4)?;
    if n == 0 || n > 128 || 12 + n * 16 > d.len() {
        return None;
    }
    for i in 0..n {
        let p = 12 + i * 16;
        if d.get(p..p + 4)? == tag {
            let off = u32b(d, p + 8)?;
            let len = u32b(d, p + 12)?;
            if off < 12 + n * 16 || off.checked_add(len)? > d.len() {
                return None;
            }
            return Some((off, len));
        }
    }
    None
}
fn loca_delta(d: &mut [u8], inv: bool) -> Option<()> {
    if font_table(d, b"glyf").is_none() {
        return Some(());
    }
    let (head, hl) = font_table(d, b"head")?;
    let (maxp, ml) = font_table(d, b"maxp")?;
    let (loca, ll) = font_table(d, b"loca")?;
    if hl < 54 || ml < 6 {
        return None;
    }
    let n = u16b(d, maxp + 4)?.checked_add(1)?;
    let w = match u16b(d, head + 50)? {
        0 => 2,
        1 => 4,
        _ => return None,
    };
    let count = n.checked_mul(w)?;
    if count > ll {
        return None;
    }
    let b = d.get_mut(loca..loca + count)?;
    let mut tmp = vec![0u8; count];
    let mut prev = 0u32;
    for i in 0..n {
        if !inv {
            let mut val = 0u32;
            for j in 0..w {
                val = (val << 8) | b[i * w + j] as u32
            }
            let delta = val.wrapping_sub(prev);
            prev = val;
            for j in 0..w {
                tmp[j * n + i] = (delta >> ((w - 1 - j) * 8)) as u8;
            }
        } else {
            let mut delta = 0u32;
            for j in 0..w {
                delta = (delta << 8) | b[j * n + i] as u32;
            }
            prev = prev.wrapping_add(delta);
            if w == 2 {
                prev &= 0xffff
            }
            for j in 0..w {
                tmp[i * w + j] = (prev >> ((w - 1 - j) * 8)) as u8;
            }
        }
    }
    b.copy_from_slice(&tmp);
    Some(())
}
pub(crate) fn forward_mode(d: &[u8], mode: u8) -> Option<Vec<u8>> {
    if !matches!(mode, 1 | 2 | 3 | 4 | 5) || d.len() < 4096 || d.len().checked_add(HDR)? > CAP {
        return None;
    }
    let f = parse(d)?;
    if f.glyph.is_none() && (mode == 1 || f.planes.is_empty()) {
        return None;
    }
    let (go, gl) = f.glyph.unwrap_or((0, 0));
    let mut lanes: [Vec<u8>; 6] = std::array::from_fn(|_| Vec::new());
    let mut coord: [[Vec<u8>; 3]; 2] = std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
    if gl != 0 {
        let g = &d[go..go + gl];
        for w in f.loca.windows(2) {
            let b = &g[w[0]..w[1]];
            if b.is_empty() {
                continue;
            }
            let head = b.get(..10)?;
            lanes[0].extend_from_slice(head);
            let nc = u16b(b, 0)? as u16 as i16;
            if nc < 0 {
                lanes[5].extend_from_slice(&b[10..]);
                continue;
            }
            let ne = 10 + nc as usize * 2;
            let il = u16b(b, ne)?;
            let start = ne + 2;
            let end = start.checked_add(il)?;
            let points = if nc == 0 { 0 } else { u16b(b, ne - 2)? + 1 };
            lanes[0].extend_from_slice(b.get(10..start)?);
            lanes[1].extend_from_slice(b.get(start..end)?);
            let (fl, xl, yl) = flags(b.get(end..)?, points)?;
            let a = end.checked_add(fl)?;
            let x = a.checked_add(xl)?;
            let y = x.checked_add(yl)?;
            lanes[2].extend_from_slice(b.get(end..a)?);
            if mode >= 3 {
                coord_split(b.get(end..a)?, points, 0, b.get(a..x)?, &mut coord[0])?;
                coord_split(b.get(end..a)?, points, 1, b.get(x..y)?, &mut coord[1])?;
            } else {
                lanes[3].extend_from_slice(b.get(a..x)?);
                lanes[4].extend_from_slice(b.get(x..y)?);
            }
            lanes[5].extend_from_slice(b.get(y..)?);
        }
        lanes[5].extend_from_slice(g.get(*f.loca.last()?..)?);
    }
    if mode >= 3 {
        for axis in 0..2 {
            for lane in &coord[axis] {
                lanes[3 + axis].extend_from_slice(lane)
            }
        }
    }
    if mode == 5 {
        plane(&mut lanes[0], false);
    }
    if lanes.iter().map(|v| v.len()).sum::<usize>() != gl {
        return None;
    }
    let mut raw = d.to_vec();
    if mode >= 4 {
        loca_delta(&mut raw, false)?;
    }
    if mode >= 2 {
        for &(o, n) in &f.planes {
            plane(&mut raw[o..o + n], false)
        }
    }
    let mut z = Vec::with_capacity(d.len() + HDR);
    z.extend_from_slice(b"FNT1");
    z.extend_from_slice(&[mode, 0, 0, 0]);
    put(&mut z, go);
    put(&mut z, gl);
    for x in &lanes {
        put(&mut z, x.len());
    }
    z.extend_from_slice(&raw[..go]);
    z.extend_from_slice(&raw[go + gl..]);
    for x in lanes {
        z.extend(x)
    }
    Some(z)
}
pub fn forward(d: &[u8]) -> Option<Vec<u8>> {
    let mode = match std::env::var("ASYM_R_OTHER").ok().as_deref() {
        Some("1") => 1,
        Some("2") => 2,
        _ => return None,
    };
    forward_mode(d, mode)
}
fn take<'a>(lane: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let a = lane.get(..n)?;
    *lane = &lane[n..];
    Some(a)
}
fn transfer(lane: &mut &[u8], g: &mut [u8], pos: &mut usize, n: usize) -> Option<()> {
    let end = pos.checked_add(n)?;
    g.get_mut(*pos..end)?.copy_from_slice(take(lane, n)?);
    *pos = end;
    Some(())
}
pub fn inverse(z: &[u8], expected: usize) -> Option<Vec<u8>> {
    if expected < 4096
        || expected.checked_add(HDR)? != z.len()
        || z.len() > CAP
        || z.get(..4)? != b"FNT1"
        || !matches!(z[4], 1 | 2 | 3 | 4 | 5)
        || z[5..8] != [0; 3]
    {
        return None;
    }
    let mode = z[4];
    let go = u32l(z, 8)?;
    let gl = u32l(z, 12)?;
    let ge = go.checked_add(gl)?;
    if ge > expected {
        return None;
    }
    let mut out = vec![0u8; expected];
    let mut tail = z.get(HDR..)?;
    out[..go].copy_from_slice(take(&mut tail, go)?);
    out[ge..].copy_from_slice(take(&mut tail, expected - ge)?);
    if mode >= 4 {
        loca_delta(&mut out, true)?;
    }
    let f = parse(&out)?;
    if f.glyph.unwrap_or((0, 0)) != (go, gl) || gl == 0 && (mode == 1 || f.planes.is_empty()) {
        return None;
    }
    let mut lanes: [&[u8]; 6] = [&[]; 6];
    for j in 0..6 {
        lanes[j] = take(&mut tail, u32l(z, 16 + j * 4)?)?;
    }
    if !tail.is_empty() {
        return None;
    }
    let mut header_raw;
    if mode == 5 {
        header_raw = lanes[0].to_vec();
        if header_raw.len() % 2 != 0 {
            return None;
        }
        plane(&mut header_raw, true);
        lanes[0] = &header_raw;
    }
    let mut coord: [[&[u8]; 3]; 2] = [[&[]; 3]; 2];
    if mode >= 3 && gl != 0 {
        let counts = coord_totals(&f, lanes[0], lanes[2])?;
        for axis in 0..2 {
            for j in 0..3 {
                coord[axis][j] = take(&mut lanes[3 + axis], counts[axis][j])?;
            }
            if !lanes[3 + axis].is_empty() {
                return None;
            }
        }
    }
    if gl != 0 {
        let g = &mut out[go..ge];
        for w in f.loca.windows(2) {
            let b = &mut g[w[0]..w[1]];
            if b.is_empty() {
                continue;
            }
            let mut pos = 0;
            transfer(&mut lanes[0], b, &mut pos, 10)?;
            let nc = u16b(b, 0)? as u16 as i16;
            if nc < 0 {
                let n = b.len().checked_sub(pos)?;
                transfer(&mut lanes[5], b, &mut pos, n)?;
                continue;
            }
            transfer(&mut lanes[0], b, &mut pos, nc as usize * 2 + 2)?;
            let il = u16b(b, pos - 2)?;
            let points = if nc == 0 { 0 } else { u16b(b, pos - 4)? + 1 };
            transfer(&mut lanes[1], b, &mut pos, il)?;
            let (fl, xl, yl) = flags(lanes[2], points)?;
            let flg = lanes[2].get(..fl)?;
            transfer(&mut lanes[2], b, &mut pos, fl)?;
            if mode >= 3 {
                let x = pos.checked_add(xl)?;
                let y = x.checked_add(yl)?;
                coord_restore(flg, points, 0, &mut coord[0], b.get_mut(pos..x)?)?;
                coord_restore(flg, points, 1, &mut coord[1], b.get_mut(x..y)?)?;
                pos = y
            } else {
                transfer(&mut lanes[3], b, &mut pos, xl)?;
                transfer(&mut lanes[4], b, &mut pos, yl)?;
            }
            let n = b.len().checked_sub(pos)?;
            transfer(&mut lanes[5], b, &mut pos, n)?;
        }
        let last = *f.loca.last()?;
        let n = gl - last;
        let mut pos = last;
        transfer(&mut lanes[5], g, &mut pos, n)?;
    }
    if lanes.iter().any(|x| !x.is_empty()) || coord.iter().flatten().any(|x| !x.is_empty()) {
        return None;
    }
    if mode >= 2 {
        for (o, n) in f.planes {
            plane(&mut out[o..o + n], true)
        }
    }
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn font() -> Vec<u8> {
        let mut glyf = vec![0u8; 10];
        glyf[1] = 1;
        glyf.extend_from_slice(&[0, 1, 0, 0, 0x37, 0x37, 1, 2, 3, 4]);
        glyf.extend_from_slice(&[255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 7, 9, 0, 1]);
        glyf.extend_from_slice(&[77, 88]);
        let mut head = vec![0; 54];
        head[50] = 0;
        let maxp = vec![0, 1, 0, 0, 0, 3];
        let loca = vec![0, 0, 0, 10, 0, 17, 0, 17];
        let gpos: Vec<u8> = (0..5000).map(|i| (i * 7) as u8).collect();
        let tab = [
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"maxp", maxp),
            (*b"loca", loca),
            (*b"GPOS", gpos),
        ];
        let mut d = vec![0; 12 + 16 * tab.len()];
        d[..4].copy_from_slice(b"\0\x01\0\0");
        d[4..6].copy_from_slice(&(tab.len() as u16).to_be_bytes());
        for (i, (tag, bytes)) in tab.into_iter().enumerate() {
            let a = 12 + i * 16;
            d[a..a + 4].copy_from_slice(&tag);
            let off = d.len() as u32;
            d[a + 8..a + 12].copy_from_slice(&off.to_be_bytes());
            d[a + 12..a + 16].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
            d.extend(bytes)
        }
        d
    }
    #[test]
    fn exact_and_invalid() {
        let d = font();
        for mode in [1, 2, 3, 4, 5] {
            let z = forward_mode(&d, mode).unwrap();
            assert_eq!(inverse(&z, d.len()).unwrap(), d);
            for k in [0, 4, 39, z.len() - 1] {
                assert!(inverse(&z[..k], d.len()).is_none())
            }
            let mut bad = z.clone();
            bad[4] = 6;
            assert!(inverse(&bad, d.len()).is_none());
            let mut bad = z.clone();
            bad[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(inverse(&bad, d.len()).is_none());
            let mut bad = z.clone();
            bad[8] = 255;
            assert!(inverse(&bad, d.len()).is_none());
        }
    }
    #[test]
    fn flags_repeat() {
        assert_eq!(flags(&[0x3f, 2], 3), Some((2, 3, 3)));
        assert!(flags(&[0x3f, 3], 3).is_none());
        assert!(flags(&[0x3f], 3).is_none());
    }
}
pub mod group {
    use super::*;
    use std::{collections::HashMap, fs::File, io::Read, path::PathBuf};
    type E = (PathBuf, String, u64);
    type R<T> = Result<T, String>;
    const MEMBERS: usize = 128;
    const MAX_SPANS: usize = 270;
    const TAGS: &[[u8; 4]] = &[
        *b"head", *b"hhea", *b"vhea", *b"maxp", *b"OS/2", *b"hmtx", *b"vmtx", *b"cmap", *b"loca",
        *b"name", *b"post", *b"GPOS", *b"GSUB", *b"GDEF", *b"kern", *b"fpgm", *b"prep", *b"cvt ",
        *b"gasp", *b"CFF ", *b"CFF2", *b"glyf", *b"MATH", *b"BASE", *b"STAT", *b"fvar", *b"avar",
        *b"gvar", *b"HVAR", *b"DSIG",
    ];
    const OTHER: usize = 1 + TAGS.len();
    const GL: usize = OTHER + 1;
    const LANES: usize = GL + 6;
    const GH: usize = 12 + LANES * 4;
    pub fn signature(d: &[u8]) -> bool {
        d.starts_with(b"\0\x01\0\0") || d.starts_with(b"OTTO") || d.starts_with(b"true")
    }
    fn geom(s: &[usize], n: usize) -> bool {
        s.len() >= 2
            && s.len() <= MEMBERS
            && n <= CAP
            && s.iter().all(|&v| v >= 4096 && v <= CAP)
            && s.iter().try_fold(0usize, |a, &b| a.checked_add(b)) == Some(n)
    }
    fn is_font(e: &E) -> R<bool> {
        let name = e.1.to_ascii_lowercase();
        if !name.ends_with(".ttf") && !name.ends_with(".otf") || e.2 < 4096 {
            return Ok(false);
        }
        let mut f = File::open(&e.0).map_err(|e| e.to_string())?;
        let mut b = [0u8; 12];
        f.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(signature(&b)
            && u16b(&b, 4).is_some_and(|n| n > 0 && n <= 128 && 12 + n * 16 <= e.2 as usize))
    }
    fn name(e: &E) -> String {
        let k = e.1.rsplit('/').next().unwrap_or(&e.1);
        let mut it = k.splitn(3, '-');
        let a = it.next().unwrap_or(k);
        let b = it.next().unwrap_or("");
        if a == "other" && !b.is_empty() && b.bytes().all(|x| x.is_ascii_digit()) {
            it.next().unwrap_or(k).to_ascii_lowercase()
        } else {
            k.to_ascii_lowercase()
        }
    }
    pub fn arrange(entries: &mut Vec<E>, starts: &[usize], cap: usize) -> R<Vec<usize>> {
        if starts.len() != entries.len() {
            return Err("font group plans".into());
        }
        let cap = cap.min(
            std::env::var("ASYM_T_FONT_CAP")
                .ok()
                .and_then(|x| x.parse::<usize>().ok())
                .filter(|x| (1..=16).contains(x))
                .unwrap_or(8)
                << 20,
        );
        let mut singles = Vec::new();
        let mut plans = Vec::<Vec<usize>>::new();
        let mut p = 0;
        while p < entries.len() {
            let n = starts[p];
            if n == 0 || n > entries.len() - p {
                return Err("font group geometry".into());
            }
            if n == 1 && entries[p].2 <= cap as u64 && is_font(&entries[p])? {
                singles.push(p)
            } else {
                plans.push((p..p + n).collect())
            }
            p += n
        }
        singles.sort_by_key(|&i| name(&entries[i]));
        let mut bin = Vec::new();
        let mut size = 0usize;
        for i in singles {
            let n = entries[i].2 as usize;
            if size + n > cap || bin.len() == MEMBERS {
                plans.push(std::mem::take(&mut bin));
                size = 0;
            }
            bin.push(i);
            size += n;
        }
        if !bin.is_empty() {
            plans.push(bin)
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
            return Err("font group lost records".into());
        }
        *entries = out;
        Ok(st)
    }
    fn spans(d: &[u8], skip: Option<Span>) -> Option<Vec<(usize, usize)>> {
        if !signature(d) || d.len() < 12 {
            return None;
        }
        let nt = u16b(d, 4)?;
        if nt == 0 || nt > 128 {
            return None;
        }
        let dir = 12 + nt * 16;
        if dir > d.len() {
            return None;
        }
        let mut r = Vec::with_capacity(nt);
        for i in 0..nt {
            let p = 12 + 16 * i;
            let tag = d.get(p..p + 4)?;
            let a = u32b(d, p + 8)?;
            let n = u32b(d, p + 12)?;
            if n == 0 {
                continue;
            }
            let e = a.checked_add(n)?;
            if a < dir || e > d.len() {
                return None;
            }
            let lane = 1 + TAGS
                .iter()
                .position(|t| t.as_slice() == tag)
                .unwrap_or(TAGS.len());
            r.push((a, e, lane));
        }
        r.sort_unstable();
        let mut out = Vec::new();
        let mut p = 0;
        let mut found = false;
        for (a, e, l) in r {
            if a < p {
                return None;
            }
            if a > p {
                out.push((0, a - p));
            }
            if skip == Some((a, e - a)) {
                found = true;
            } else {
                out.push((l, e - a));
            }
            p = e;
        }
        if p < d.len() {
            out.push((0, d.len() - p));
        }
        if skip.is_some() && !found {
            return None;
        }
        Some(out)
    }
    fn hash(d: &[u8]) -> u64 {
        let mut x = 0xcbf29ce484222325u64;
        for &b in d {
            x = (x ^ b as u64).wrapping_mul(0x100000001b3)
        }
        x
    }
    type Seen = HashMap<(usize, usize, u64), Vec<usize>>;
    fn span(
        desc: &mut Vec<u8>,
        lanes: &mut [Vec<u8>; LANES],
        seen: &mut Seen,
        l: usize,
        b: &[u8],
    ) -> Option<()> {
        if b.is_empty() || l >= LANES {
            return None;
        }
        let lane = &mut lanes[l];
        let key = if b.len() >= 128 {
            Some((l, b.len(), hash(b)))
        } else {
            None
        };
        if let Some(k) = key {
            if let Some(at) = seen.get(&k).and_then(|q| {
                q.iter()
                    .copied()
                    .find(|&p| lane.get(p..p + b.len()) == Some(b))
            }) {
                desc.push(l as u8 | 128);
                put(desc, b.len());
                put(desc, at);
                return Some(());
            }
            let v = seen.entry(k).or_default();
            if v.len() < 4 {
                v.push(lane.len());
            }
        }
        desc.push(l as u8);
        put(desc, b.len());
        lane.extend_from_slice(b);
        Some(())
    }
    fn transform(d: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
        if !geom(sizes, d.len()) {
            return None;
        }
        let mut desc = Vec::new();
        let mut lanes: [Vec<u8>; LANES] = std::array::from_fn(|_| Vec::new());
        let mut seen = Seen::new();
        let mut at = 0;
        for &n in sizes {
            let file = d.get(at..at + n)?;
            at += n;
            if !signature(file) {
                return None;
            }
            let v = forward_mode(
                file,
                if std::env::var_os("ASYM_T3_FONT_HEADER").is_some() {
                    5
                } else if std::env::var_os("ASYM_T_FONT_LOCA").is_some() {
                    4
                } else if std::env::var_os("ASYM_T_FONT_COORDS").is_some() {
                    3
                } else {
                    2
                },
            );
            let skip = v.as_ref().and_then(|z| {
                let o = u32l(z, 8)?;
                let l = u32l(z, 12)?;
                (l != 0).then_some((o, l))
            });
            let spec = spans(file, skip)?;
            let mut payload: Vec<(usize, &[u8])> = Vec::new();
            if let Some(z) = v.as_ref() {
                desc.push(1);
                desc.extend_from_slice(&z[..HDR]);
                let mut p = HDR;
                for (l, n) in spec {
                    payload.push((l, z.get(p..p + n)?));
                    p += n;
                }
                for j in 0..6 {
                    let len = u32l(z, 16 + j * 4)?;
                    if len != 0 {
                        payload.push((GL + j, z.get(p..p + len)?));
                        p += len;
                    }
                }
                if p != z.len() {
                    return None;
                }
            } else {
                desc.push(0);
                let mut p = 0;
                for (l, n) in spec {
                    payload.push((l, file.get(p..p + n)?));
                    p += n;
                }
                if p != file.len() {
                    return None;
                }
            }
            if payload.is_empty() || payload.len() > MAX_SPANS {
                return None;
            }
            desc.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            for (l, b) in payload {
                span(&mut desc, &mut lanes, &mut seen, l, b)?;
            }
        }
        let mut out = b"FTG1".to_vec();
        put(&mut out, sizes.len());
        put(&mut out, desc.len());
        for l in &lanes {
            put(&mut out, l.len())
        }
        out.extend(desc);
        for l in lanes {
            out.extend(l);
            if out.len() > CAP {
                return None;
            }
        }
        Some(out)
    }
    fn inverse_group(z: &[u8], sizes: &[usize], n: usize) -> Option<Vec<u8>> {
        if !geom(sizes, n)
            || z.len() < GH
            || z.len() > CAP
            || z.get(..4)? != b"FTG1"
            || u32l(z, 4)? != sizes.len()
        {
            return None;
        }
        let mut tail = z.get(GH..)?;
        let mut desc = take(&mut tail, u32l(z, 8)?)?;
        let mut lanes: [&[u8]; LANES] = [&[]; LANES];
        for l in 0..LANES {
            lanes[l] = take(&mut tail, u32l(z, 12 + 4 * l)?)?;
        }
        if !tail.is_empty() {
            return None;
        }
        let mut used = [0usize; LANES];
        let mut out = Vec::with_capacity(n);
        for &size in sizes {
            let kind = *take(&mut desc, 1)?.first()?;
            let mut b = Vec::with_capacity(size + HDR);
            match kind {
                0 => {}
                1 => b.extend_from_slice(take(&mut desc, HDR)?),
                _ => return None,
            }
            let ct = u16::from_le_bytes(take(&mut desc, 2)?.try_into().ok()?) as usize;
            if ct == 0 || ct > MAX_SPANS {
                return None;
            }
            let expected = size + if kind == 1 { HDR } else { 0 };
            for _ in 0..ct {
                let flag = *take(&mut desc, 1)?.first()?;
                let l = (flag & 127) as usize;
                if l >= LANES {
                    return None;
                }
                let len = u32l(take(&mut desc, 4)?, 0)?;
                if len == 0 || len > expected.checked_sub(b.len())? {
                    return None;
                }
                let p = if flag & 128 != 0 {
                    let p = u32l(take(&mut desc, 4)?, 0)?;
                    if p.checked_add(len)? > used[l] {
                        return None;
                    }
                    p
                } else {
                    let p = used[l];
                    used[l] = p.checked_add(len)?;
                    p
                };
                b.extend_from_slice(lanes[l].get(p..p.checked_add(len)?)?);
            }
            if b.len() != expected {
                return None;
            }
            if kind == 1 {
                out.extend(super::inverse(&b, size)?)
            } else {
                if !signature(&b) {
                    return None;
                }
                out.extend(b)
            }
        }
        if !desc.is_empty() || out.len() != n || (0..LANES).any(|l| used[l] != lanes[l].len()) {
            return None;
        }
        Some(out)
    }
    fn slice_ranges(t: &[u8], count: usize) -> Option<Vec<(usize, usize)>> {
        if !(2..=4).contains(&count) || t.len() < count * (512 << 10) || t.get(..4)? != b"FTG1" {
            return None;
        }
        let mut ranges = Vec::with_capacity(LANES);
        let mut p = GH.checked_add(u32l(t, 8)?)?;
        if p > t.len() {
            return None;
        }
        for j in 0..LANES {
            let end = p.checked_add(u32l(t, 12 + j * 4)?)?;
            if end > t.len() {
                return None;
            }
            ranges.push((if j == 0 { 0 } else { p }, end));
            p = end;
        }
        if p != t.len() {
            return None;
        }
        Some(ranges)
    }
    fn slice_wrap(t: &[u8], ranges: &[(usize, usize)], a: usize, b: usize) -> Option<Vec<u8>> {
        if a >= b || b > t.len() || ranges.len() != LANES {
            return None;
        }
        let mut z = b"FTS1".to_vec();
        put(&mut z, 2);
        put(&mut z, 0);
        let mut total = 0;
        for &(x, y) in ranges {
            let len = y.min(b).saturating_sub(x.max(a));
            put(&mut z, len);
            total += len;
        }
        if total != b - a {
            return None;
        }
        z.extend_from_slice(t.get(a..b)?);
        Some(z)
    }
    fn slice_unwrap(t: &[u8], n: usize) -> Option<&[u8]> {
        if t.len() != n.checked_add(GH)?
            || t.get(..4)? != b"FTS1"
            || u32l(t, 4)? != 2
            || u32l(t, 8)? != 0
        {
            return None;
        }
        let mut sum = 0usize;
        for l in 0..LANES {
            sum = sum.checked_add(u32l(t, 12 + l * 4)?)?;
        }
        if sum != n {
            return None;
        }
        t.get(GH..)
    }
    fn encode_slices<F>(
        t: &[u8],
        limit: usize,
        count: usize,
        policy: u8,
        pack: &F,
    ) -> Option<Vec<u8>>
    where
        F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
    {
        let ranges = slice_ranges(t, count)?;
        let mut cuts = vec![0usize];
        let min = 256 << 10;
        for k in 1..count {
            let lower = cuts[k - 1].checked_add(min)?;
            let upper = t.len().checked_sub((count - k) * min)?;
            if lower > upper {
                return None;
            }
            let target = (t.len() * k / count).clamp(lower, upper);
            let mut cut = target;
            let mut delta = t.len() / count / 3;
            for &(_, p) in &ranges {
                if p >= lower && p <= upper && p.abs_diff(target) < delta {
                    delta = p.abs_diff(target);
                    cut = p;
                }
            }
            cuts.push(cut);
        }
        cuts.push(t.len());
        let mut out = vec![count as u8, 0, 0, 0];
        let mut data = Vec::new();
        let ctx = std::env::var("ASYM_T_FONT_CONTEXT")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|v| matches!(v, 94 | 102 | 108 | 110 | 112 | 116 | 118 | 126..=137))
            .unwrap_or(118);
        let compress = |w: &[usize]| -> Option<(usize, u8, Vec<u8>)> {
            let a = w[0];
            let b = w[1];
            let raw = b - a;
            let z = slice_wrap(t, &ranges, a, b)?;
            let mut kind = 0u8;
            let mut best = t[a..b].to_vec();
            if policy != 3 {
                if let Some(v) = pack(&z).filter(|v| !v.is_empty() && v.len() < best.len()) {
                    kind = 1;
                    best = v;
                }
            }
            if policy != 1 {
                if let Some(v) =
                    crate::match9::encode_pe_routed(&z, &[], 4, best.len(), 9, ctx, |q| pack(q))
                {
                    kind = 2;
                    best = v;
                }
            }
            if policy == 3 && kind != 2 {
                if let Some(v) = pack(&z).filter(|v| !v.is_empty() && v.len() < best.len()) {
                    kind = 1;
                    best = v;
                }
            }
            Some((raw, kind, best))
        };
        let jobs = if count == 2 && std::env::var_os("ASYM_T_FONT_SLICE_PACK_PAR").is_some() {
            std::thread::scope(|scope| -> Option<Vec<(usize, u8, Vec<u8>)>> {
                match std::thread::Builder::new().spawn_scoped(scope, || compress(&cuts[..2])) {
                    Ok(task) => {
                        let b = compress(&cuts[1..3])?;
                        let a = task.join().ok()??;
                        Some(vec![a, b])
                    }
                    Err(_) => Some(vec![compress(&cuts[..2])?, compress(&cuts[1..3])?]),
                }
            })?
        } else {
            cuts.windows(2).map(compress).collect::<Option<Vec<_>>>()?
        };
        for (raw, kind, best) in jobs {
            out.extend_from_slice(&[kind, 0, 0, 0]);
            put(&mut out, raw);
            put(&mut out, best.len());
            data.extend(best);
            if out.len().checked_add(data.len())? >= limit {
                return None;
            }
        }
        out.extend(data);
        if out.len() >= limit {
            return None;
        }
        Some(out)
    }
    fn decode_slices<F>(d: &[u8], size: usize, unpack: &F) -> R<Vec<u8>>
    where
        F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
    {
        if d.len() < 4 || !(2..=4).contains(&d[0]) || d[1..4] != [0; 3] {
            return Err("font slices header".into());
        }
        let count = d[0] as usize;
        let head = 4 + 12 * count;
        if head > d.len() {
            return Err("font slices descriptors".into());
        }
        let mut jobs = Vec::with_capacity(count);
        let mut p = head;
        let mut sum = 0usize;
        for i in 0..count {
            let a = 4 + i * 12;
            let kind = d[a];
            let raw = u32l(d, a + 4).ok_or("font slice raw")?;
            let stored = u32l(d, a + 8).ok_or("font slice stored")?;
            let end = p.checked_add(stored).ok_or("font slice overflow")?;
            if kind > 2
                || d[a + 1..a + 4] != [0; 3]
                || raw == 0
                || raw > CAP - GH
                || stored == 0
                || end > d.len()
                || (kind == 0 && stored != raw)
                || (kind != 0 && stored >= raw)
            {
                return Err("font slice bounds".into());
            }
            sum = sum.checked_add(raw).ok_or("font slice sum")?;
            if sum > size {
                return Err("font slice sum cap".into());
            }
            jobs.push((kind, raw, &d[p..end]));
            p = end;
        }
        if sum != size || p != d.len() {
            return Err("font slice terminal".into());
        }
        let run = |jobs: &[(u8, usize, &[u8])]| -> R<Vec<u8>> {
            let mut out = Vec::with_capacity(jobs.iter().map(|v| v.1).sum());
            for &(kind, n, b) in jobs {
                if kind == 0 {
                    out.extend_from_slice(b);
                    continue;
                }
                let wrapped = n + GH;
                let q = if kind == 1 {
                    unpack(b, wrapped)?
                } else {
                    crate::match9::decode_with(b, wrapped, &[], |q, k| unpack(q, k))?
                };
                out.extend_from_slice(slice_unwrap(&q, n).ok_or("font slice geometry")?);
            }
            Ok(out)
        };
        if std::env::var("ASYM_T_FONT_SLICE_PAR").ok().as_deref() != Some("0") && size >= 1 << 20 {
            let mid = jobs.len() / 2;
            let (mut a, b) = std::thread::scope(|scope| -> R<(Vec<u8>, Vec<u8>)> {
                match std::thread::Builder::new().spawn_scoped(scope, || run(&jobs[..mid])) {
                    Ok(task) => {
                        let b = run(&jobs[mid..])?;
                        let a = task.join().map_err(|_| "font slice worker")??;
                        Ok((a, b))
                    }
                    Err(_) => Ok((run(&jobs[..mid])?, run(&jobs[mid..])?)),
                }
            })?;
            a.extend(b);
            Ok(a)
        } else {
            run(&jobs)
        }
    }
    #[cfg(test)]
    mod slice_tests {
        use super::*;
        #[test]
        fn exact_and_bad() {
            let mut t = b"FTG1".to_vec();
            put(&mut t, 2);
            put(&mut t, 0);
            for i in 0..LANES {
                put(&mut t, if i == 0 || i == 1 { 600000 } else { 0 })
            }
            t.extend((0..1200000).map(|i| (i % 251) as u8));
            let ranges = slice_ranges(&t, 2).unwrap();
            let q = slice_wrap(&t, &ranges, 200000, 800000).unwrap();
            assert_eq!(slice_unwrap(&q, 600000).unwrap(), &t[200000..800000]);
            let payload = encode_slices(&t, 2 << 20, 2, 1, &|_| None).unwrap();
            assert_eq!(
                decode_slices(&payload, t.len(), &|_, _| Err("not native".into())).unwrap(),
                t
            );
            for cut in [0, 4, 20, payload.len() - 1] {
                assert!(
                    decode_slices(&payload[..cut], t.len(), &|_, _| Err("not native".into()))
                        .is_err()
                )
            }
            let mut bad = payload.clone();
            bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(decode_slices(&bad, t.len(), &|_, _| Err("not native".into())).is_err());
        }
    }
    pub fn encode<F>(d: &[u8], sizes: &[usize], policy: u8, pack: F) -> Option<Vec<u8>>
    where
        F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
    {
        if !matches!(policy, 1 | 2 | 3 | 4 | 5) {
            return None;
        }
        let stamp = std::time::Instant::now();
        let t = transform(d, sizes)?;
        let transform_ns = stamp.elapsed().as_nanos();
        let lim = d.len().checked_sub(9)?;
        if let Some(count) = std::env::var("ASYM_T_FONT_SLICE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| (2..=4).contains(v))
        {
            if let Some(b) = encode_slices(&t, lim, count, policy, &pack) {
                let mut out = b"FGX1".to_vec();
                out.push(3);
                put(&mut out, t.len());
                out.extend(b);
                return Some(out);
            }
        }
        let mut kind = 0u8;
        let mut best = if t.len() < lim { Some(t.clone()) } else { None };
        let mut nsize = 0;
        let mut msize = 0;
        if policy != 3 {
            if let Some(b) = pack(&t).filter(|b| b.len() < best.as_ref().map_or(lim, Vec::len)) {
                nsize = b.len();
                kind = 1;
                best = Some(b);
            }
        }
        if policy != 1 {
            let bound = best.as_ref().map_or(lim, Vec::len);
            if let Some(b) = crate::match9::encode_pe_routed(
                &t,
                &[],
                4,
                bound,
                9,
                std::env::var("ASYM_T_FONT_CONTEXT")
                    .ok()
                    .and_then(|v| v.parse::<u8>().ok())
                    .filter(|v| matches!(v, 94 | 102 | 108 | 110 | 112 | 116 | 118 | 126..=137))
                    .unwrap_or(118),
                |b| pack(b),
            ) {
                msize = b.len();
                kind = 2;
                best = Some(b);
            }
        }
        if policy == 3 && kind != 2 {
            if let Some(b) = pack(&t).filter(|b| b.len() < best.as_ref().map_or(lim, Vec::len)) {
                nsize = b.len();
                kind = 1;
                best = Some(b);
            }
        }
        let b = best?;
        if b.len() >= lim {
            return None;
        }
        let mut out = b"FGX1".to_vec();
        out.push(kind);
        put(&mut out, t.len());
        out.extend(b);
        if std::env::var_os("ASYM_T_FONT_TRACE").is_some() {
            eprintln!("FONT_GROUP members={} raw={} transformed={} native={} match={} size={} kind={} transform_ns={}",sizes.len(),d.len(),t.len(),nsize,msize,out.len(),kind,transform_ns);
        }
        Some(out)
    }
    pub fn decode<F>(b: &[u8], sizes: &[usize], n: usize, unpack: F) -> R<Vec<u8>>
    where
        F: Fn(&[u8], usize) -> R<Vec<u8>> + Sync,
    {
        if !geom(sizes, n) || b.len() < 9 || b.len() >= n || b.get(..4) != Some(b"FGX1") {
            return Err("font group header".into());
        }
        let size = u32l(b, 5).ok_or("font group size")?;
        if size < GH || size > CAP {
            return Err("font group bounds".into());
        }
        let mut t = match b[4] {
            0 => {
                if b.len() - 9 != size {
                    return Err("font group raw".into());
                }
                b[9..].to_vec()
            }
            1 => {
                if b.len() - 9 >= size {
                    return Err("font group native".into());
                }
                unpack(&b[9..], size)?
            }
            2 => crate::match9::decode_with(&b[9..], size, &[], |q, k| unpack(q, k))?,
            3 => decode_slices(&b[9..], size, &unpack)?,
            _ => return Err("font group code".into()),
        };
        if t.len() != size {
            return Err("font group transformed length".into());
        }
        let out = inverse_group(&t, sizes, n).ok_or("font group geometry".into());
        t.clear();
        out
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn group_exact_and_bad() {
            let a = super::super::tests::font();
            let d = [a.clone(), a.clone(), a.clone()].concat();
            let sizes = [a.len(); 3];
            let t = transform(&d, &sizes).unwrap();
            assert!(t.len() < d.len());
            assert_eq!(inverse_group(&t, &sizes, d.len()).unwrap(), d);
            let b = encode(&d, &sizes, 1, |_| None).unwrap();
            assert_eq!(
                decode(&b, &sizes, d.len(), |_, _| Err("not native".into())).unwrap(),
                d
            );
            let mut z = t.clone();
            z[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(inverse_group(&z, &sizes, d.len()).is_none());
            for cut in [0, GH - 1, t.len() - 1] {
                assert!(inverse_group(&t[..cut], &sizes, d.len()).is_none())
            }
            assert!(inverse_group(&t, &[d.len()], d.len()).is_none());
        }
    }
}
