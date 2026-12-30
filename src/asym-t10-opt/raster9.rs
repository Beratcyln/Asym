//! RST9: reversible predictors and channel planes for raw BMP/PNM/TGA.
//! Pixel data only is transformed; row alignment bytes, packed-index tails,
//! color palettes, bit masks, image orientation and all metadata are preserved.
const CAP: usize = 16 << 20;
const HEADER: usize = 8;
const MAGIC: &[u8; 4] = b"RST9";

#[derive(Clone, Copy, Debug)]
struct Geom {
    kind: u8,
    off: usize,
    w: usize,
    h: usize,
    c: usize,
    stride: usize,
    end: usize,
}
impl Geom {
    fn row(self) -> usize {
        self.w * self.c
    }
    fn count(self) -> usize {
        self.w * self.h
    }
    fn data(self) -> usize {
        self.row() * self.h
    }
    fn bytes(self) -> usize {
        self.end - self.off
    }
    fn color(self) -> bool {
        self.c >= 3
    }
}
fn u16le(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn i32le(d: &[u8], p: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        d.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn geometry(
    kind: u8,
    d: &[u8],
    off: usize,
    w: usize,
    h: usize,
    c: usize,
    stride: usize,
) -> Option<Geom> {
    if d.len() > CAP - HEADER || w == 0 || h == 0 || !(1..=4).contains(&c) {
        return None;
    }
    let row = w.checked_mul(c)?;
    if row > stride {
        return None;
    }
    let bytes = stride.checked_mul(h)?;
    let end = off.checked_add(bytes)?;
    if bytes < 4096 || end > d.len() {
        return None;
    }
    Some(Geom {
        kind,
        off,
        w,
        h,
        c,
        stride,
        end,
    })
}
fn bmp(d: &[u8]) -> Option<Geom> {
    if d.get(..2)? != b"BM" || d.len() < 26 {
        return None;
    }
    let file_len = u32le(d, 2)?;
    let off = u32le(d, 10)?;
    let dib = u32le(d, 14)?;
    let min = 14usize.checked_add(dib)?;
    if min > off || off > d.len() {
        return None;
    }
    let (px, h, bpp, comp, colors, palette_stride, mask_bytes, size_img) = if dib == 12 {
        let w = u16le(d, 18)?;
        let h = u16le(d, 20)?;
        if u16le(d, 22)? != 1 {
            return None;
        }
        (w, h, u16le(d, 24)?, 0, 0, 3, 0, 0)
    } else if matches!(dib, 40 | 52 | 56 | 108 | 124) {
        let w = usize::try_from(i32le(d, 18)?).ok()?;
        let hs = i32le(d, 22)?;
        if hs == i32::MIN || u16le(d, 26)? != 1 {
            return None;
        }
        let h = hs.unsigned_abs() as usize;
        let bpp = u16le(d, 28)?;
        let comp = u32le(d, 30)?;
        let masks = match comp {
            0 => 0,
            3 if matches!(bpp, 16 | 32) => {
                if dib == 40 {
                    12
                } else {
                    0
                }
            }
            6 if matches!(bpp, 16 | 32) => {
                if dib == 40 {
                    16
                } else if dib >= 56 {
                    0
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        (w, h, bpp, comp, u32le(d, 46)?, 4, masks, u32le(d, 34)?)
    } else {
        return None;
    };
    if !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) || px == 0 || h == 0 {
        return None;
    }
    let palette = if bpp <= 8 {
        let cap = 1usize << bpp;
        if colors > cap {
            return None;
        }
        if colors == 0 {
            cap
        } else {
            colors
        }
    } else {
        colors
    };
    let m = 14usize
        .checked_add(dib)?
        .checked_add(mask_bytes)?
        .checked_add(palette.checked_mul(palette_stride)?)?;
    if off < m {
        return None;
    }
    if comp == 3 || comp == 6 {
        let at = 14 + 40;
        let mask_r = u32le(d, at)?;
        let mask_g = u32le(d, at + 4)?;
        let mask_b = u32le(d, at + 8)?;
        let max = if bpp == 32 {
            u32::MAX as usize
        } else {
            (1usize << bpp) - 1
        };
        if mask_r == 0
            || mask_g == 0
            || mask_b == 0
            || ((mask_r | mask_g | mask_b) & !max) != 0
            || (mask_r & mask_g) | (mask_r & mask_b) | (mask_g & mask_b) != 0
        {
            return None;
        }
        if comp == 6 {
            let mask_a = u32le(d, at + 12)?;
            if mask_a == 0 || (mask_a & !max) != 0 || mask_a & (mask_r | mask_g | mask_b) != 0 {
                return None;
            }
        }
    }
    let bits = px.checked_mul(bpp)?;
    let stride = bits.checked_add(31)?.checked_div(32)?.checked_mul(4)?;
    let (w, c) = if bpp < 8 {
        (bits.checked_add(7)? / 8, 1)
    } else {
        (px, bpp / 8)
    };
    let g = geometry(1, d, off, w, h, c, stride)?;
    if size_img != 0 && size_img != g.bytes() {
        return None;
    }
    if file_len != 0 && (file_len < g.end || file_len > d.len()) {
        return None;
    }
    Some(g)
}
fn ws(x: u8) -> bool {
    matches!(x, b' ' | b'\n' | b'\r' | b'\t' | 11 | 12)
}
fn pnum(d: &[u8], p: &mut usize) -> Option<usize> {
    // Never consume pixel bytes except the required final whitespace, dealt
    // with separately by pnm(). Comments are only accepted between numbers.
    loop {
        let b = *d.get(*p)?;
        if ws(b) {
            *p += 1;
        } else if b == b'#' {
            while !matches!(*d.get(*p)?, b'\n' | b'\r') {
                *p += 1;
            }
        } else {
            break;
        }
    }
    let mut value = 0usize;
    let mut count = 0usize;
    while d.get(*p).is_some_and(|x| x.is_ascii_digit()) {
        value = value
            .checked_mul(10)?
            .checked_add((d[*p] - b'0') as usize)?;
        *p += 1;
        count += 1;
        if count > 10 {
            return None;
        }
    }
    if count == 0 || !d.get(*p).is_some_and(|x| ws(*x) || *x == b'#') {
        return None;
    }
    Some(value)
}
fn pnm(d: &[u8]) -> Option<Geom> {
    if d.first() != Some(&b'P')
        || !matches!(d.get(1), Some(b'4' | b'5' | b'6'))
        || !d.get(2).is_some_and(|x| ws(*x))
    {
        return None;
    }
    let mut p = 2;
    let w = pnum(d, &mut p)?;
    let h = pnum(d, &mut p)?;
    let (w, c) = match d[1] {
        b'4' => (w.checked_add(7)? / 8, 1),
        m => {
            let max = pnum(d, &mut p)?;
            if max == 0 || max > 65535 {
                return None;
            }
            let c = if m == b'6' {
                if max > 255 {
                    return None;
                }
                3
            } else if max > 255 {
                2
            } else {
                1
            };
            (w, c)
        }
    };
    let sep = *d.get(p)?;
    if !ws(sep) {
        return None;
    }
    p += 1;
    // CRLF is allowed here only when exact raster geometry says one more
    // separator is needed; for PNM with trailing bytes this avoids dropping
    // an image's leading LF sample unintentionally.
    let stride = w.checked_mul(c)?;
    if sep == b'\r'
        && d.get(p) == Some(&b'\n')
        && d.len().checked_sub(p)? == stride.checked_mul(h)?.checked_add(1)?
    {
        p += 1;
    }
    geometry(2, d, p, w, h, c, stride)
}
fn tga(d: &[u8]) -> Option<Geom> {
    if d.len() < 18 || d[1] != 0 || !matches!(d[2], 2 | 3) || u16le(d, 5)? != 0 || d[17] & 0xc0 != 0
    {
        return None;
    }
    let w = u16le(d, 12)?;
    let h = u16le(d, 14)?;
    let bpp = d[16];
    if (d[2] == 2 && !matches!(bpp, 16 | 24 | 32)) || (d[2] == 3 && !matches!(bpp, 8 | 16)) {
        return None;
    }
    let c = (bpp / 8) as usize;
    let stride = w.checked_mul(c)?;
    let off = 18usize.checked_add(d[0] as usize)?;
    geometry(3, d, off, w, h, c, stride)
}
fn parse(kind: u8, d: &[u8]) -> Option<Geom> {
    match kind {
        1 => bmp(d),
        2 => pnm(d),
        3 => tga(d),
        _ => None,
    }
}
fn gather(d: &[u8], g: Geom) -> Vec<u8> {
    let mut out = Vec::with_capacity(g.data());
    for y in 0..g.h {
        let a = g.off + y * g.stride;
        out.extend_from_slice(&d[a..a + g.row()]);
    }
    out
}
fn scatter(d: &mut [u8], g: Geom, p: &[u8]) {
    for y in 0..g.h {
        let a = g.off + y * g.stride;
        let b = y * g.row();
        d[a..a + g.row()].copy_from_slice(&p[b..b + g.row()]);
    }
}
#[inline(always)]
fn colors(v: [u8; 4], m: u8) -> [u8; 4] {
    let [a, b, c, d] = v;
    match m {
        1 => [a.wrapping_sub(b), b, c.wrapping_sub(b), d], // B-G,G,R-G
        2 => [a, b.wrapping_sub(a), c.wrapping_sub(a), d],
        3 => [a.wrapping_sub(c), b.wrapping_sub(c), c, d],
        4 => {
            let co = c.wrapping_sub(a);
            let t = a.wrapping_add(((co as i8) >> 1) as u8);
            let cg = b.wrapping_sub(t);
            let y = t.wrapping_add(((cg as i8) >> 1) as u8);
            [co, y, cg, d]
        }
        _ => v,
    }
}
#[inline(always)]
fn uncolors(v: [u8; 4], m: u8) -> [u8; 4] {
    let [a, b, c, d] = v;
    match m {
        1 => [a.wrapping_add(b), b, c.wrapping_add(b), d],
        2 => [a, b.wrapping_add(a), c.wrapping_add(a), d],
        3 => [a.wrapping_add(c), b.wrapping_add(c), c, d],
        4 => {
            let t = b.wrapping_sub(((c as i8) >> 1) as u8);
            let g = c.wrapping_add(t);
            let bl = t.wrapping_sub(((a as i8) >> 1) as u8);
            [bl, g, a.wrapping_add(bl), d]
        }
        _ => v,
    }
}
#[inline(always)]
fn color_at(d: &[u8], i: usize, c: usize, m: u8) -> [u8; 4] {
    let mut v = [0u8; 4];
    if c == 3 {
        v[..3].copy_from_slice(&d[i * c..i * c + 3]);
    } else {
        v.copy_from_slice(&d[i * c..i * c + 4]);
    };
    colors(v, m)
}
#[inline(always)]
fn pred<const MODE: u8>(d: &[u8], x: usize, y: usize, j: usize, w: usize, c: usize) -> u8 {
    if MODE == 0 {
        return 0;
    }
    let a = if x != 0 { d[j - c] } else { 0 };
    if MODE == 1 {
        return a;
    }
    let b = if y != 0 { d[j - w * c] } else { 0 };
    if MODE == 2 {
        return b;
    }
    if MODE == 4 {
        return ((a as u16 + b as u16) / 2) as u8;
    }
    let q = if x != 0 && y != 0 {
        d[j - (w + 1) * c]
    } else {
        0
    };
    (a as i16 + b as i16 - q as i16).clamp(a.min(b) as i16, a.max(b) as i16) as u8
}
#[inline(always)]
fn all(a: u8, b: u8, q: u8) -> [u8; 5] {
    [
        0,
        a,
        b,
        (a as i16 + b as i16 - q as i16).clamp(a.min(b) as i16, a.max(b) as i16) as u8,
        ((a as u16 + b as u16) / 2) as u8,
    ]
}
fn sampled_modes(raw: &[u8], g: Geom, forced: Option<u8>) -> Option<(u8, [u8; 4])> {
    let step = (g.count() / 2048).max(1);
    let last_color = if g.color() { 4 } else { 0 };
    if forced.is_some_and(|m| m > last_color) {
        return None;
    }
    let mut best = f64::INFINITY;
    let mut result = (0, [0; 4]);
    for cm in 0..=last_color {
        if forced.is_some_and(|x| x != cm) {
            continue;
        }
        let mut hist = [[[0u32; 256]; 5]; 4];
        let mut n = 0;
        for i in (0..g.count()).step_by(step) {
            let x = i % g.w;
            let y = i / g.w;
            let get = |j| -> [u8; 4] {
                if g.color() {
                    color_at(raw, j, g.c, cm)
                } else {
                    let mut v = [0; 4];
                    v[..g.c].copy_from_slice(&raw[j * g.c..(j + 1) * g.c]);
                    v
                }
            };
            let v = get(i);
            let a = if x != 0 { get(i - 1) } else { [0; 4] };
            let b = if y != 0 { get(i - g.w) } else { [0; 4] };
            let q = if x != 0 && y != 0 {
                get(i - g.w - 1)
            } else {
                [0; 4]
            };
            for c in 0..g.c {
                for (k, p) in all(a[c], b[c], q[c]).iter().enumerate() {
                    hist[c][k][v[c].wrapping_sub(*p) as usize] += 1;
                }
            }
            n += 1;
        }
        let mut modes = [0; 4];
        let mut total = 0.;
        let nf = n as f64;
        for c in 0..g.c {
            let mut best_mode = f64::INFINITY;
            for k in 0..5 {
                let score = hist[c][k]
                    .iter()
                    .filter(|&&q| q != 0)
                    .map(|&q| {
                        let x = q as f64;
                        x * (nf / x).log2()
                    })
                    .sum::<f64>()
                    + nf * if k >= 3 { 0.03 } else { 0.0 };
                if score < best_mode {
                    best_mode = score;
                    modes[c] = k as u8;
                }
            }
            total += best_mode;
        }
        // Never spend a color transformation on an entropy tie; it can reduce
        // matches in an already correlated byte plane.
        total += nf * if cm == 0 { 0.0 } else { 0.12 };
        if total < best {
            best = total;
            result = (cm, modes);
        }
    }
    Some(result)
}
fn to_plane<const M: u8>(d: &[u8], g: Geom, c: usize, o: &mut [u8]) {
    let mut i = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let j = i * g.c + c;
            o[i] = d[j].wrapping_sub(pred::<M>(d, x, y, j, g.w, g.c));
            i += 1;
        }
    }
}
fn from_plane<const M: u8>(d: &[u8], g: Geom, c: usize, o: &mut [u8]) {
    let mut i = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let j = i * g.c + c;
            o[j] = d[i].wrapping_add(pred::<M>(o, x, y, j, g.w, g.c));
            i += 1;
        }
    }
}
fn kind(ext: &str) -> Option<u8> {
    let e = ext.trim_start_matches('.');
    if e.eq_ignore_ascii_case("bmp") || e.eq_ignore_ascii_case("dib") {
        Some(1)
    } else if ["pbm", "pgm", "ppm", "pnm"]
        .iter()
        .any(|x| e.eq_ignore_ascii_case(x))
    {
        Some(2)
    } else if e.eq_ignore_ascii_case("tga") {
        Some(3)
    } else {
        None
    }
}
pub fn encode(src: &[u8], extension: &str) -> Option<Vec<u8>> {
    encode_variant(src, extension, None)
}
/// Force optional color basis only for experimental comparisons.
pub fn encode_variant(src: &[u8], extension: &str, color_mode: Option<u8>) -> Option<Vec<u8>> {
    if src.len() > CAP - HEADER {
        return None;
    }
    let k = kind(extension)?;
    let g = parse(k, src)?;
    let mut raw = gather(src, g);
    let (cm, modes) = sampled_modes(&raw, g, color_mode)?;
    if cm != 0 {
        for q in raw.chunks_exact_mut(g.c) {
            let mut v = [0; 4];
            v[..g.c].copy_from_slice(q);
            q.copy_from_slice(&colors(v, cm)[..g.c]);
        }
    }
    let mut p = vec![0; g.data()];
    let mut mask = 0u16;
    let n = g.count();
    for c in 0..g.c {
        mask |= (modes[c] as u16) << (3 * c);
        let lane = &mut p[c * n..(c + 1) * n];
        match modes[c] {
            0 => to_plane::<0>(&raw, g, c, lane),
            1 => to_plane::<1>(&raw, g, c, lane),
            2 => to_plane::<2>(&raw, g, c, lane),
            3 => to_plane::<3>(&raw, g, c, lane),
            4 => to_plane::<4>(&raw, g, c, lane),
            _ => return None,
        }
    }
    let mut out = Vec::with_capacity(src.len() + HEADER);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&[g.kind, cm]);
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(src);
    scatter(&mut out[HEADER..], g, &p);
    Some(out)
}
pub fn decode(transformed: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    fn inner(t: &[u8], expected: usize) -> Option<Vec<u8>> {
        if t.len() != expected.checked_add(HEADER)? || t.len() > CAP || t.get(..4)? != MAGIC {
            return None;
        }
        let kind = *t.get(4)?;
        let cm = *t.get(5)?;
        let mask = u16::from_le_bytes(t.get(6..8)?.try_into().ok()?);
        let body = t.get(HEADER..)?;
        let g = parse(kind, body)?;
        if cm > 4 || cm != 0 && !g.color() || mask >> (3 * g.c) != 0 {
            return None;
        }
        let p = gather(body, g);
        let mut raw = vec![0; g.data()];
        let n = g.count();
        for c in 0..g.c {
            let lane = &p[c * n..(c + 1) * n];
            match (mask >> (3 * c)) & 7 {
                0 => from_plane::<0>(lane, g, c, &mut raw),
                1 => from_plane::<1>(lane, g, c, &mut raw),
                2 => from_plane::<2>(lane, g, c, &mut raw),
                3 => from_plane::<3>(lane, g, c, &mut raw),
                4 => from_plane::<4>(lane, g, c, &mut raw),
                _ => return None,
            }
        }
        if cm != 0 {
            for q in raw.chunks_exact_mut(g.c) {
                let mut v = [0; 4];
                v[..g.c].copy_from_slice(q);
                q.copy_from_slice(&uncolors(v, cm)[..g.c]);
            }
        }
        let mut out = body.to_vec();
        scatter(&mut out, g, &raw);
        Some(out)
    }
    inner(transformed, expected).ok_or_else(|| "RST9 malformed or unsupported raster".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(w: usize, h: usize, bpp: usize, top: bool) -> Vec<u8> {
        let palette = if bpp <= 8 { (1usize << bpp) * 4 } else { 0 };
        let off = 54 + palette + 7;
        let stride = (w * bpp + 31) / 32 * 4;
        let size = stride * h;
        let total = off + size + 9;
        let mut d = vec![0; total];
        d[..2].copy_from_slice(b"BM");
        let put = |d: &mut [u8], i, v: u32| d[i..i + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 2, total as u32);
        put(&mut d, 10, off as u32);
        put(&mut d, 14, 40);
        put(&mut d, 18, w as u32);
        put(
            &mut d,
            22,
            if top { (-(h as i32)) as u32 } else { h as u32 },
        );
        d[26..28].copy_from_slice(&1u16.to_le_bytes());
        d[28..30].copy_from_slice(&(bpp as u16).to_le_bytes());
        put(&mut d, 34, size as u32);
        for (i, x) in d[54..off].iter_mut().enumerate() {
            *x = (i * 39 + 17) as u8;
        }
        let mut q = 0xa37fb290u32;
        for x in &mut d[off..] {
            q ^= q << 13;
            q ^= q >> 17;
            q ^= q << 5;
            *x = q as u8;
        }
        d
    }
    #[test]
    fn bmp_exact_all_layouts() {
        for bpp in [1, 4, 8, 16, 24, 32] {
            for top in [true, false] {
                let d = fixture(139, 271, bpp, top);
                let t = encode(&d, "bmp").unwrap();
                assert_eq!(decode(&t, d.len()).unwrap(), d);
                let mut bad = t.clone();
                bad[5] = 7;
                assert!(decode(&bad, d.len()).is_err());
                let mut bad = t.clone();
                bad[6] = 255;
                assert!(decode(&bad, d.len()).is_err());
                assert!(decode(&t[..t.len() - 1], d.len()).is_err());
                let mut d2 = d;
                d2[10..14].fill(0);
                assert!(encode(&d2, "bmp").is_none());
            }
        }
    }
    #[test]
    fn forced_color_exact() {
        let d = fixture(117, 173, 24, false);
        for cm in 0..=4 {
            let t = encode_variant(&d, "BMP", Some(cm)).unwrap();
            assert_eq!(decode(&t, d.len()).unwrap(), d);
        }
    }
    #[test]
    fn color_roundtrip_dense() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                let c = a.wrapping_mul(17).wrapping_add(b.wrapping_mul(31));
                let v = [a, b, c, 0xaa];
                for m in 0..=4 {
                    assert_eq!(uncolors(colors(v, m), m), v);
                }
            }
        }
    }
    #[test]
    fn other_rasters_exact() {
        let mut p = b"P6\n# sample\n124 83\n255\n".to_vec();
        p.extend((0..124 * 83 * 3).map(|x| (x * 93 + x / 19) as u8));
        let t = encode(&p, "ppm").unwrap();
        assert_eq!(decode(&t, p.len()).unwrap(), p);
        let mut g = vec![0; 18];
        g[2] = 2;
        g[12..14].copy_from_slice(&124u16.to_le_bytes());
        g[14..16].copy_from_slice(&83u16.to_le_bytes());
        g[16] = 24;
        g.extend((0..124 * 83 * 3).map(|x| (x * 73 + x / 23) as u8));
        g.extend_from_slice(b"TGA tail\x00");
        let t = encode(&g, "tga").unwrap();
        assert_eq!(decode(&t, g.len()).unwrap(), g);
    }
}
