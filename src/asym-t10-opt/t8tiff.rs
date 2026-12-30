//! Classic uncompressed, 8-bit chunky TIFF predictor.
//! All TIFF bytes outside validated strip ranges remain unchanged.  Pixel
//! bytes are reordered to channel planes, with a reversible spatial predictor
//! per channel.  No image re-encoding, lossy step, or external codec.
const CAP: usize = 16 << 20;
const MAGIC: &[u8; 4] = b"TIF8";
const HEADER: usize = 8;

#[derive(Clone, Copy)]
struct Endian {
    le: bool,
}
impl Endian {
    fn u16(self, d: &[u8], p: usize) -> Option<usize> {
        let q: [u8; 2] = d.get(p..p.checked_add(2)?)?.try_into().ok()?;
        Some(if self.le {
            u16::from_le_bytes(q)
        } else {
            u16::from_be_bytes(q)
        } as usize)
    }
    fn u32(self, d: &[u8], p: usize) -> Option<usize> {
        let q: [u8; 4] = d.get(p..p.checked_add(4)?)?.try_into().ok()?;
        Some(if self.le {
            u32::from_le_bytes(q)
        } else {
            u32::from_be_bytes(q)
        } as usize)
    }
}
#[derive(Clone, Copy)]
struct Field {
    ty: usize,
    count: usize,
    off: usize,
}
impl Field {
    fn values(self, e: Endian, d: &[u8], cap: usize) -> Option<Vec<usize>> {
        if !matches!(self.ty, 3 | 4) || self.count > cap || self.count == 0 {
            return None;
        }
        let s = if self.ty == 3 { 2 } else { 4 };
        let mut out = Vec::with_capacity(self.count);
        for i in 0..self.count {
            out.push(if s == 2 {
                e.u16(d, self.off.checked_add(i.checked_mul(s)?)?)?
            } else {
                e.u32(d, self.off.checked_add(i.checked_mul(s)?)?)?
            });
        }
        Some(out)
    }
    fn scalar(self, e: Endian, d: &[u8]) -> Option<usize> {
        if self.count != 1 {
            return None;
        }
        if self.ty == 3 {
            e.u16(d, self.off)
        } else if self.ty == 4 {
            e.u32(d, self.off)
        } else {
            None
        }
    }
}
#[derive(Debug)]
struct Geometry {
    w: usize,
    h: usize,
    c: usize,
    size: usize,
    spans: Vec<(usize, usize)>,
}
fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 < b.1 && b.0 < a.1
}
fn parse(d: &[u8]) -> Option<Geometry> {
    if d.len() < 8 || d.len() > CAP - HEADER {
        return None;
    }
    let e = match d.get(..4)? {
        b"II\x2a\0" => Endian { le: true },
        b"MM\0\x2a" => Endian { le: false },
        _ => return None,
    };
    let ifd = e.u32(d, 4)?;
    if ifd < 8 {
        return None;
    }
    let n = e.u16(d, ifd)?;
    if n == 0 || n > 4096 {
        return None;
    }
    let entries = ifd.checked_add(2)?;
    let end = entries.checked_add(n.checked_mul(12)?)?;
    let next = end.checked_add(4)?;
    if next > d.len() || e.u32(d, end)? != 0 {
        return None;
    } // Multipage intentionally falls back.
    let mut meta = vec![(0, 8), (ifd, next)];
    let mut width = None;
    let mut height = None;
    let mut bits = None;
    let mut compression = None;
    let mut photo = None;
    let mut strip_off = None;
    let mut spp = None;
    let mut rows = None;
    let mut strip_len = None;
    let mut planar = None;
    let mut predictor = None;
    let mut sample_format = None;
    for i in 0..n {
        let p = entries + i * 12;
        let tag = e.u16(d, p)?;
        let ty = e.u16(d, p + 2)?;
        let count = e.u32(d, p + 4)?;
        let unit: usize = match ty {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        };
        let bytes = count.checked_mul(unit)?;
        let off = if bytes <= 4 {
            p + 8
        } else {
            let q = e.u32(d, p + 8)?;
            let r = q.checked_add(bytes)?;
            if q < 8 || r > d.len() {
                return None;
            }
            meta.push((q, r));
            q
        };
        let f = Field { ty, count, off };
        let v = match tag {
            256 => &mut width,
            257 => &mut height,
            258 => &mut bits,
            259 => &mut compression,
            262 => &mut photo,
            273 => &mut strip_off,
            277 => &mut spp,
            278 => &mut rows,
            279 => &mut strip_len,
            284 => &mut planar,
            317 => &mut predictor,
            339 => &mut sample_format,
            322 | 323 | 324 | 325 => return None, // Tile layouts not supported.
            _ => continue,
        };
        if v.replace(f).is_some() {
            return None;
        }
    }
    let w = width?.scalar(e, d)?;
    let h = height?.scalar(e, d)?;
    let opt = |f: Option<Field>, def| -> Option<usize> {
        match f {
            Some(x) => x.scalar(e, d),
            None => Some(def),
        }
    };
    let c = opt(spp, 1)?;
    if w == 0
        || h == 0
        || !matches!(c, 1 | 3 | 4)
        || opt(compression, 1)? != 1
        || opt(planar, 1)? != 1
        || opt(predictor, 1)? != 1
    {
        return None;
    }
    let color = photo?.scalar(e, d)?;
    if (c == 1 && color > 1) || (c > 1 && color != 2) {
        return None;
    }
    let b = bits?.values(e, d, 4)?;
    if b.len() != c || b.iter().any(|x| *x != 8) {
        return None;
    }
    if let Some(f) = sample_format {
        let a = f.values(e, d, 4)?;
        if a.len() != c || a.iter().any(|x| *x != 1) {
            return None;
        }
    }
    let stride = w.checked_mul(c)?;
    let size = stride.checked_mul(h)?;
    if size < 4096 || size > d.len() {
        return None;
    }
    let rps = opt(rows, h)?.min(h);
    if rps == 0 {
        return None;
    }
    let ns = 1 + (h - 1) / rps;
    if ns > 65536 {
        return None;
    }
    let offs = strip_off?.values(e, d, ns)?;
    let lens = strip_len?.values(e, d, ns)?;
    if offs.len() != ns || lens.len() != ns {
        return None;
    }
    let mut spans = Vec::with_capacity(ns);
    let mut remain = h;
    for (off, len) in offs.into_iter().zip(lens) {
        let nr = remain.min(rps);
        remain -= nr;
        if len != nr.checked_mul(stride)? || off < 8 {
            return None;
        }
        let end = off.checked_add(len)?;
        if end > d.len() || meta.iter().any(|&m| overlaps(m, (off, end))) {
            return None;
        }
        spans.push((off, end));
    }
    if remain != 0 {
        return None;
    }
    let mut test = spans.clone();
    test.sort_unstable();
    if test.windows(2).any(|x| overlaps(x[0], x[1])) {
        return None;
    }
    Some(Geometry {
        w,
        h,
        c,
        size,
        spans,
    })
}
fn gather(d: &[u8], g: &Geometry) -> Vec<u8> {
    let mut v = Vec::with_capacity(g.size);
    for &(a, b) in &g.spans {
        v.extend_from_slice(&d[a..b]);
    }
    v
}
fn scatter(d: &mut [u8], g: &Geometry, p: &[u8]) {
    let mut i = 0;
    for &(a, b) in &g.spans {
        let n = b - a;
        d[a..b].copy_from_slice(&p[i..i + n]);
        i += n;
    }
}
#[inline(always)]
fn predictor<const MODE: u8>(data: &[u8], x: usize, y: usize, j: usize, w: usize, c: usize) -> u8 {
    if MODE == 0 {
        return 0;
    }
    let a = if x != 0 { data[j - c] } else { 0 };
    if MODE == 1 {
        return a;
    }
    let b = if y != 0 { data[j - w * c] } else { 0 };
    if MODE == 2 {
        return b;
    }
    if MODE == 4 {
        return ((a as u16 + b as u16) / 2) as u8;
    }
    let corner = if x != 0 && y != 0 {
        data[j - (w + 1) * c]
    } else {
        0
    };
    if MODE == 3 {
        let z = (a as i16 + b as i16 - corner as i16).clamp(a.min(b) as i16, a.max(b) as i16);
        return z as u8;
    }
    0
}
#[inline]
fn all_pred(d: &[u8], x: usize, y: usize, j: usize, w: usize, c: usize) -> [u8; 5] {
    let a = if x != 0 { d[j - c] } else { 0 };
    let b = if y != 0 { d[j - w * c] } else { 0 };
    let q = if x != 0 && y != 0 {
        d[j - (w + 1) * c]
    } else {
        0
    };
    let z = (a as i16 + b as i16 - q as i16).clamp(a.min(b) as i16, a.max(b) as i16) as u8;
    [0, a, b, z, ((a as u16 + b as u16) / 2) as u8]
}
fn modes(d: &[u8], g: &Geometry) -> [u8; 4] {
    let n = g.w * g.h;
    let step = (n / 8192).max(1);
    let mut hist = [[[0u32; 256]; 5]; 4];
    let mut count = 0;
    for i in (0..n).step_by(step) {
        let x = i % g.w;
        let y = i / g.w;
        for c in 0..g.c {
            let j = i * g.c + c;
            for (m, a) in all_pred(d, x, y, j, g.w, g.c).iter().enumerate() {
                hist[c][m][d[j].wrapping_sub(*a) as usize] += 1;
            }
        }
        count += 1;
    }
    let mut out = [0; 4];
    let n = count as f64;
    for c in 0..g.c {
        let mut best = f64::INFINITY;
        // Slightly favor low-cost simple predictor when sampled entropy ties.
        for m in 0..5 {
            let h = hist[c][m]
                .iter()
                .filter(|x| **x != 0)
                .map(|x| {
                    let z = *x as f64;
                    z * (n / z).log2()
                })
                .sum::<f64>()
                + n * if m >= 3 { 0.03 } else { 0.0 };
            if h < best {
                best = h;
                out[c] = m as u8;
            }
        }
    }
    out
}
fn to_plane<const M: u8>(d: &[u8], g: &Geometry, c: usize, o: &mut [u8]) {
    let mut pos = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let j = pos * g.c + c;
            o[pos] = d[j].wrapping_sub(predictor::<M>(d, x, y, j, g.w, g.c));
            pos += 1;
        }
    }
}
fn from_plane<const M: u8>(plane: &[u8], g: &Geometry, c: usize, o: &mut [u8]) {
    let mut pos = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let j = pos * g.c + c;
            let p = predictor::<M>(o, x, y, j, g.w, g.c);
            o[j] = plane[pos].wrapping_add(p);
            pos += 1;
        }
    }
}
pub fn encode(src: &[u8], extension: &str) -> Option<Vec<u8>> {
    let ext = extension.trim_start_matches('.');
    if !ext.eq_ignore_ascii_case("tiff") && !ext.eq_ignore_ascii_case("tif") {
        return None;
    }
    let g = parse(src)?;
    let raw = gather(src, &g);
    let m = modes(&raw, &g);
    let n = g.size / g.c;
    let mut t = vec![0; g.size];
    let mut mask = 0u16;
    for c in 0..g.c {
        mask |= (m[c] as u16) << (3 * c);
        let p = &mut t[c * n..(c + 1) * n];
        match m[c] {
            0 => to_plane::<0>(&raw, &g, c, p),
            1 => to_plane::<1>(&raw, &g, c, p),
            2 => to_plane::<2>(&raw, &g, c, p),
            3 => to_plane::<3>(&raw, &g, c, p),
            4 => to_plane::<4>(&raw, &g, c, p),
            _ => return None,
        }
    }
    let mut out = Vec::with_capacity(src.len() + HEADER);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(src);
    scatter(&mut out[HEADER..], &g, &t);
    Some(out)
}
pub fn decode(transformed: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    fn inner(t: &[u8], expected: usize) -> Option<Vec<u8>> {
        if t.len() != expected.checked_add(HEADER)?
            || t.len() > CAP
            || t.get(..4)? != MAGIC
            || t.get(6..8)? != [0, 0]
        {
            return None;
        }
        let mask = u16::from_le_bytes(t.get(4..6)?.try_into().ok()?);
        let body = t.get(HEADER..)?;
        let g = parse(body)?;
        if mask >> (g.c * 3) != 0 {
            return None;
        }
        let q = gather(body, &g);
        let n = g.size / g.c;
        let mut raw = vec![0; g.size];
        for c in 0..g.c {
            let p = &q[c * n..(c + 1) * n];
            match (mask >> (c * 3)) & 7 {
                0 => from_plane::<0>(p, &g, c, &mut raw),
                1 => from_plane::<1>(p, &g, c, &mut raw),
                2 => from_plane::<2>(p, &g, c, &mut raw),
                3 => from_plane::<3>(p, &g, c, &mut raw),
                4 => from_plane::<4>(p, &g, c, &mut raw),
                _ => return None,
            }
        }
        let mut out = body.to_vec();
        scatter(&mut out, &g, &raw);
        Some(out)
    }
    inner(transformed, expected).ok_or_else(|| "TIFF transform malformed or unsupported".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pix_fixture(w: u32, h: u32, le: bool) -> Vec<u8> {
        let c = 3u32;
        let n = 10u16;
        let off = 8u32 + 2 + (n as u32) * 12 + 4 + 6;
        let put16 = |d: &mut Vec<u8>, x: u16| {
            d.extend(if le { x.to_le_bytes() } else { x.to_be_bytes() });
        };
        let put32 = |d: &mut Vec<u8>, x: u32| {
            d.extend(if le { x.to_le_bytes() } else { x.to_be_bytes() });
        };
        let mut d = Vec::new();
        d.extend(if le { b"II" } else { b"MM" });
        put16(&mut d, 42);
        put32(&mut d, 8);
        put16(&mut d, n);
        for (tag, ty, count, v) in [
            (256, 4, 1, w),
            (257, 4, 1, h),
            (258, 3, 3, off - 6),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, off),
            (277, 3, 1, c),
            (278, 4, 1, h),
            (279, 4, 1, w * h * c),
            (284, 3, 1, 1),
        ] {
            put16(&mut d, tag);
            put16(&mut d, ty);
            put32(&mut d, count);
            if ty == 3 && count == 1 {
                put16(&mut d, v as u16);
                put16(&mut d, 0);
            } else {
                put32(&mut d, v);
            }
        }
        put32(&mut d, 0);
        for _ in 0..3 {
            put16(&mut d, 8);
        }
        assert_eq!(d.len(), off as usize);
        for y in 0..h {
            for x in 0..w {
                d.extend([(x / 4) as u8, (y * 7) as u8, ((x + y * 5) & 255) as u8]);
            }
        }
        d.extend(b"trailing bytes\x00\xff");
        d
    }
    #[test]
    fn exact_both_endian() {
        for le in [true, false] {
            let d = pix_fixture(91, 73, le);
            let t = encode(&d, ".tif").unwrap();
            assert_eq!(decode(&t, d.len()).unwrap(), d);
            assert!(decode(&t[..t.len() - 1], d.len()).is_err());
            assert!(decode(&t, d.len() + 1).is_err());
            let mut bad = t.clone();
            bad[4] = 255;
            assert!(decode(&bad, d.len()).is_err());
            let mut bad = t;
            bad[HEADER + 4..HEADER + 8].fill(255);
            assert!(decode(&bad, d.len()).is_err());
        }
    }
    #[test]
    fn all_predictors_exact() {
        let d = pix_fixture(91, 73, true);
        let g = parse(&d).unwrap();
        let raw = gather(&d, &g);
        let n = g.size / g.c;
        fn test<const M: u8>(raw: &[u8], g: &Geometry, n: usize) {
            let mut restored = vec![0; raw.len()];
            let mut p = vec![0; n];
            for c in 0..g.c {
                to_plane::<M>(raw, g, c, &mut p);
                from_plane::<M>(&p, g, c, &mut restored);
            }
            assert_eq!(raw, restored);
        }
        test::<0>(&raw, &g, n);
        test::<1>(&raw, &g, n);
        test::<2>(&raw, &g, n);
        test::<3>(&raw, &g, n);
        test::<4>(&raw, &g, n);
    }
}
