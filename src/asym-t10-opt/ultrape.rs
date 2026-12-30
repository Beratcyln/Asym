//! Independent reversible PE x86/x64 structural filter. No execution, no codec.
const CAP: usize = 16 << 20;
const WIDE_CAP: usize = 256 << 20;
fn get16(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(p..p.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn get32(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn get64(b: &[u8], p: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(p..p.checked_add(8)?)?.try_into().ok()?,
    ))
}
fn add32(v: &mut Vec<u8>, x: usize) -> Option<()> {
    v.extend_from_slice(&u32::try_from(x).ok()?.to_le_bytes());
    Some(())
}
#[derive(Clone, Copy)]
struct Sec {
    off: usize,
    end: usize,
    rva: u32,
    flags: u32,
}
struct Pe {
    machine: u16,
    base: u64,
    image: u32,
    secs: Vec<Sec>,
    dirs: [(u32, u32); 16],
}
impl Pe {
    fn parse(b: &[u8]) -> Option<Self> {
        Self::parse_cap(b, CAP)
    }
    fn parse_cap(b: &[u8], cap: usize) -> Option<Self> {
        if b.len() > cap || b.get(..2)? != b"MZ" {
            return None;
        }
        let p = get32(b, 0x3c)? as usize;
        if p < 64 || b.get(p..p.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let machine = get16(b, p + 4)?;
        let count = get16(b, p + 6)? as usize;
        let opt = get16(b, p + 20)? as usize;
        if !matches!(machine, 0x14c | 0x8664) || count == 0 || count > 96 {
            return None;
        }
        let o = p.checked_add(24)?;
        let magic = get16(b, o)?;
        let (base, ndir, dd) = if machine == 0x8664 && magic == 0x20b {
            (get64(b, o + 24)?, 108, 112)
        } else if machine == 0x14c && magic == 0x10b {
            (u64::from(get32(b, o + 28)?), 92, 96)
        } else {
            return None;
        };
        if opt < dd {
            return None;
        }
        let image = get32(b, o + 56)?;
        if image == 0 {
            return None;
        }
        let n = (get32(b, o + ndir)? as usize).min(16);
        if dd + n * 8 > opt {
            return None;
        }
        let mut dirs = [(0, 0); 16];
        for i in 0..n {
            dirs[i] = (get32(b, o + dd + i * 8)?, get32(b, o + dd + i * 8 + 4)?);
        }
        let tab = o.checked_add(opt)?;
        let end = tab.checked_add(count.checked_mul(40)?)?;
        if end > b.len() {
            return None;
        }
        let mut secs = Vec::new();
        for i in 0..count {
            let q = tab + i * 40;
            let rva = get32(b, q + 12)?;
            let sz = get32(b, q + 16)? as usize;
            let off = get32(b, q + 20)? as usize;
            let flags = get32(b, q + 36)?;
            if sz == 0 {
                continue;
            }
            let e = off.checked_add(sz)?;
            if off < end || e > b.len() {
                return None;
            }
            secs.push(Sec {
                off,
                end: e,
                rva,
                flags,
            });
        }
        secs.sort_by_key(|x| x.off);
        if secs.windows(2).any(|x| x[0].end > x[1].off) {
            return None;
        }
        Some(Self {
            machine,
            base,
            image,
            secs,
            dirs,
        })
    }
    fn map(&self, rva: u32, len: usize) -> Option<usize> {
        for s in &self.secs {
            if rva >= s.rva {
                let d = (rva - s.rva) as usize;
                if d <= s.end - s.off && len <= s.end - s.off - d {
                    return Some(s.off + d);
                }
            }
        }
        None
    }
    fn section(&self, off: usize, w: usize) -> Option<&Sec> {
        self.secs
            .iter()
            .find(|s| off >= s.off && off <= s.end && w <= s.end - off)
    }
}
fn align4(n: usize) -> Option<usize> {
    Some(n.checked_add(3)? & !3)
}
#[derive(Clone)]
struct Table {
    off: usize,
    rows: usize,
    widths: Vec<usize>,
    stride: usize,
}
fn md_tables(b: &[u8], pe: &Pe) -> Option<Vec<Table>> {
    let (crva, csz) = pe.dirs[14];
    if crva == 0 || csz < 24 {
        return None;
    }
    let cli = pe.map(crva, 24)?;
    let mrva = get32(b, cli + 8)?;
    let msz = get32(b, cli + 12)? as usize;
    if msz < 32 {
        return None;
    }
    let m = pe.map(mrva, msz)?;
    if b.get(m..m + 4)? != b"BSJB" {
        return None;
    }
    let ver = get32(b, m + 12)? as usize;
    let h = m.checked_add(align4(16usize.checked_add(ver)?)?)?;
    if h + 4 > m + msz {
        return None;
    }
    let ns = get16(b, h + 2)? as usize;
    if ns == 0 || ns > 32 {
        return None;
    }
    let mut p = h + 4;
    let mut tab = None;
    let mut ranges = Vec::new();
    for _ in 0..ns {
        if p + 8 > m + msz {
            return None;
        }
        let off = get32(b, p)? as usize;
        let sz = get32(b, p + 4)? as usize;
        p += 8;
        let mut end = p;
        while end < m + msz && end - p < 32 && b[end] != 0 {
            end += 1
        }
        if end >= m + msz || end - p >= 32 {
            return None;
        }
        let name = &b[p..end];
        p = m.checked_add(align4(end + 1 - m)?)?;
        if off > msz || sz > msz - off {
            return None;
        }
        if sz > 0 {
            ranges.push((m + off, m + off + sz));
        }
        if name == b"#~" || name == b"#-" {
            if tab.is_some() {
                return None;
            }
            tab = Some((m + off, sz));
        }
    }
    ranges.sort();
    if ranges.iter().any(|x| x.0 < p) || ranges.windows(2).any(|x| x[0].1 > x[1].0) {
        return None;
    }
    let (t, sz) = tab?;
    if sz < 24 || b[t + 4] != 2 {
        return None;
    }
    let heaps = b[t + 6];
    if heaps & !7 != 0 {
        return None;
    }
    let valid = get64(b, t + 8)?;
    if valid >> 45 != 0 {
        return None;
    }
    let mut rows = [0usize; 45];
    let mut p = t + 24;
    for i in 0..45 {
        if valid >> i & 1 != 0 {
            if p + 4 > t + sz {
                return None;
            }
            rows[i] = get32(b, p)? as usize;
            if rows[i] > 1_000_000 {
                return None;
            }
            p += 4;
        }
    }
    let st = if heaps & 1 != 0 { 4 } else { 2 };
    let gu = if heaps & 2 != 0 { 4 } else { 2 };
    let bl = if heaps & 4 != 0 { 4 } else { 2 };
    let ix = |i: usize| if rows[i] >= 65536 { 4 } else { 2 };
    let co = |bits: u32, ids: &[usize]| {
        if ids.iter().any(|&i| rows[i] >= (1usize << (16 - bits))) {
            4
        } else {
            2
        }
    };
    let td = co(2, &[2, 1, 27]);
    let hc = co(2, &[4, 8, 23]);
    let ha = co(
        5,
        &[
            6, 4, 1, 2, 8, 9, 10, 0, 14, 23, 20, 17, 26, 27, 32, 35, 38, 39, 40, 42, 44, 43,
        ],
    );
    let hm = co(1, &[4, 8]);
    let hd = co(2, &[2, 6, 32]);
    let mp = co(3, &[2, 1, 26, 6, 27]);
    let hs = co(1, &[20, 23]);
    let md = co(1, &[6, 10]);
    let mf = co(1, &[4, 6]);
    let im = co(2, &[38, 35, 39]);
    let ca = co(3, &[6, 10]);
    let rs = co(2, &[0, 26, 35, 1]);
    let tm = co(1, &[2, 6]);
    let mut out = Vec::new();
    for i in 0..45 {
        if valid >> i & 1 == 0 {
            continue;
        }
        let w = match i {
            0 => vec![2, st, gu, gu, gu],
            1 => vec![rs, st, st],
            2 => vec![4, st, st, td, ix(4), ix(6)],
            3 => vec![ix(4)],
            4 => vec![2, st, bl],
            5 => vec![ix(6)],
            6 => vec![4, 2, 2, st, bl, ix(8)],
            7 => vec![ix(8)],
            8 => vec![2, 2, st],
            9 => vec![ix(2), td],
            10 => vec![mp, st, bl],
            11 => vec![1, 1, hc, bl],
            12 => vec![ha, ca, bl],
            13 => vec![hm, bl],
            14 => vec![2, hd, bl],
            15 => vec![2, 4, ix(2)],
            16 => vec![4, ix(4)],
            17 => vec![bl],
            18 => vec![ix(2), ix(20)],
            19 => vec![ix(20)],
            20 => vec![2, st, td],
            21 => vec![ix(2), ix(23)],
            22 => vec![ix(23)],
            23 => vec![2, st, bl],
            24 => vec![2, ix(6), hs],
            25 => vec![ix(2), md, md],
            26 => vec![st],
            27 => vec![bl],
            28 => vec![2, mf, st, ix(26)],
            29 => vec![4, ix(4)],
            30 => vec![4, 4],
            31 => vec![4],
            32 => vec![4, 2, 2, 2, 2, 4, bl, st, st],
            33 => vec![4],
            34 => vec![4, 4, 4],
            35 => vec![2, 2, 2, 2, 4, bl, st, st, bl],
            36 => vec![4, ix(35)],
            37 => vec![4, 4, 4, ix(35)],
            38 => vec![4, st, bl],
            39 => vec![4, 4, st, st, im],
            40 => vec![4, 4, st, im],
            41 => vec![ix(2), ix(2)],
            42 => vec![2, 2, tm, st],
            43 => vec![md, bl],
            44 => vec![ix(42), td],
            _ => return None,
        };
        let stride: usize = w.iter().sum();
        let bytes = rows[i].checked_mul(stride)?;
        if bytes > t + sz - p {
            return None;
        }
        if rows[i] >= 2 {
            out.push(Table {
                off: p,
                rows: rows[i],
                widths: w,
                stride,
            });
        }
        p += bytes;
    }
    if out.iter().map(|x| x.rows * x.stride).sum::<usize>() < 512 {
        return None;
    }
    Some(out)
}
fn num(b: &[u8]) -> u64 {
    match b.len() {
        1 => b[0] as u64,
        2 => u16::from_le_bytes(b.try_into().unwrap()) as u64,
        4 => u32::from_le_bytes(b.try_into().unwrap()) as u64,
        8 => u64::from_le_bytes(b.try_into().unwrap()),
        _ => b
            .iter()
            .enumerate()
            .fold(0, |a, (i, &x)| a | ((x as u64) << (8 * i))),
    }
}
fn mask(w: usize) -> u64 {
    if w == 8 {
        u64::MAX
    } else {
        (1u64 << (w * 8)) - 1
    }
}
fn entropy_cost(b: &[u8], w: usize, n: usize) -> f64 {
    let mut c = 0.;
    for j in 0..w {
        let mut h = [0usize; 256];
        for &x in &b[j * n..(j + 1) * n] {
            h[x as usize] += 1;
        }
        for &x in &h {
            if x > 0 {
                c += x as f64 * (n as f64 / x as f64).log2();
            }
        }
    }
    c
}
fn planes(vals: &[u64], w: usize, delta: bool) -> Vec<u8> {
    let n = vals.len();
    let mut b = vec![0; n * w];
    let mut prev = 0;
    for (i, &x) in vals.iter().enumerate() {
        let d = if delta {
            x.wrapping_sub(prev) & mask(w)
        } else {
            x
        };
        prev = x;
        for j in 0..w {
            b[j * n + i] = (d >> (8 * j)) as u8;
        }
    }
    b
}
fn unplanes(b: &[u8], w: usize, n: usize, delta: bool) -> Option<Vec<u64>> {
    if b.len() != w.checked_mul(n)? {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut prev = 0u64;
    for i in 0..n {
        let mut x = 0u64;
        for j in 0..w {
            x |= (b[j * n + i] as u64) << (8 * j);
        }
        if delta {
            x = x.wrapping_add(prev) & mask(w);
        }
        prev = x;
        out.push(x);
    }
    Some(out)
}
fn choose_plane(vals: &[u64], w: usize) -> (Vec<u8>, bool) {
    let a = planes(vals, w, false);
    let b = planes(vals, w, true);
    if entropy_cost(&b, w, vals.len()) + 8. < entropy_cost(&a, w, vals.len()) {
        (b, true)
    } else {
        (a, false)
    }
}
fn table_forward(b: &mut [u8], tables: &[Table]) -> Option<Vec<u16>> {
    let mut masks = Vec::new();
    for t in tables {
        let size = t.rows * t.stride;
        let original = b.get(t.off..t.off + size)?;
        let mut dst = Vec::with_capacity(size);
        let mut col = 0;
        let mut m = 0u16;
        for (k, &w) in t.widths.iter().enumerate() {
            let vals: Vec<u64> = (0..t.rows)
                .map(|i| num(&original[i * t.stride + col..i * t.stride + col + w]))
                .collect();
            let (plane, delta) = choose_plane(&vals, w);
            if delta {
                m |= 1 << k;
            }
            dst.extend_from_slice(&plane);
            col += w;
        }
        b[t.off..t.off + size].copy_from_slice(&dst);
        masks.push(m);
    }
    Some(masks)
}
fn table_inverse(b: &mut [u8], tables: &[Table], masks: &[u16]) -> Option<()> {
    if tables.len() != masks.len() {
        return None;
    }
    for (t, &m) in tables.iter().zip(masks) {
        if (m as usize) >> t.widths.len() != 0 {
            return None;
        }
        let size = t.rows * t.stride;
        let src = b.get(t.off..t.off + size)?.to_vec();
        let mut dst = vec![0; size];
        let (mut pos, mut col) = (0, 0);
        for (k, &w) in t.widths.iter().enumerate() {
            let n = t.rows * w;
            let vals = unplanes(&src[pos..pos + n], w, t.rows, m >> k & 1 != 0)?;
            for (i, &x) in vals.iter().enumerate() {
                for j in 0..w {
                    dst[i * t.stride + col + j] = (x >> (8 * j)) as u8;
                }
            }
            pos += n;
            col += w;
        }
        b[t.off..t.off + size].copy_from_slice(&dst);
    }
    Some(())
}

// Reconstruct one row/column numeric value directly into the final
// member from a copied immutable plane. No per-column values or second
// destination allocation. All dimensions validated before writing.
fn table_inverse_direct(b: &mut [u8], tables: &[Table], masks: &[u16]) -> Option<()> {
    if tables.len() != masks.len() {
        return None;
    }
    for (t, &m) in tables.iter().zip(masks) {
        if t.widths.len() > 16
            || (m as usize) >> t.widths.len() != 0
            || t.widths.iter().sum::<usize>() != t.stride
        {
            return None;
        }
        let size = t.rows.checked_mul(t.stride)?;
        let end = t.off.checked_add(size)?;
        let dst = b.get_mut(t.off..end)?;
        let src = dst.to_vec();
        let (mut pos, mut col) = (0usize, 0usize);
        for (k, &w) in t.widths.iter().enumerate() {
            if !matches!(w, 1 | 2 | 4 | 8) {
                return None;
            }
            let bytes = w.checked_mul(t.rows)?;
            let plane = src.get(pos..pos.checked_add(bytes)?)?;
            let mut prev = 0u64;
            for row in 0..t.rows {
                let mut x = 0u64;
                for j in 0..w {
                    x |= (plane[j * t.rows + row] as u64) << (8 * j)
                }
                if (m >> k) & 1 != 0 {
                    x = x.wrapping_add(prev) & mask(w)
                }
                prev = x;
                let at = row * t.stride + col;
                dst[at..at + w].copy_from_slice(&x.to_le_bytes()[..w])
            }
            pos += bytes;
            col += w
        }
        if pos != size || col != t.stride {
            return None;
        }
    }
    Some(())
}
#[derive(Clone, Copy)]
struct Address {
    off: usize,
    kind: u8,
    target: u64,
}
fn aw(k: u8) -> usize {
    if k == 5 {
        8
    } else {
        4
    }
}
fn branch_at(b: &[u8], i: usize, e: usize, x64: bool) -> Option<(usize, u8)> {
    if i + 5 <= e && matches!(b[i], 0xe8 | 0xe9) {
        return Some((i + 1, if b[i] == 0xe8 { 0 } else { 1 }));
    }
    if i + 6 <= e && b[i] == 0x0f && (0x80..=0x8f).contains(&b[i + 1]) {
        return Some((i + 2, 2));
    }
    if !x64 {
        return None;
    }
    let mut p = i;
    for _ in 0..3 {
        if p >= e {
            return None;
        }
        if matches!(b[p], 0x40..=0x4f | 0x66 | 0xf2 | 0xf3) {
            p += 1
        } else {
            break;
        }
    }
    if p + 6 > e {
        return None;
    }
    let op = b[p];
    let modrm = if op == 0x0f {
        if p + 7 > e
            || !matches!(
                b[p + 1],
                0xb6 | 0xb7 | 0xbe | 0xbf | 0x10 | 0x11 | 0x28 | 0x29 | 0x6f | 0x7f
            )
        {
            return None;
        }
        p + 2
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
        p + 1
    };
    if b[modrm] & 0xc7 == 5 {
        Some((modrm + 1, 3))
    } else {
        None
    }
}
fn addresses(b: &[u8], pe: &Pe, tables: &[Table], flags: u8) -> Vec<Address> {
    let mut a = Vec::new();
    if flags & 1 != 0 {
        for s in &pe.secs {
            if s.flags & 0x20000000 == 0 {
                continue;
            }
            let mut i = s.off;
            while i + 5 <= s.end {
                if let Some((off, k)) =
                    branch_at(b, i, s.end, pe.machine == 0x8664 && flags & 4 != 0)
                {
                    let end = off + 4;
                    let v = get32(b, off).unwrap();
                    let rva = s.rva.wrapping_add((end - s.off) as u32);
                    let t = v.wrapping_add(rva);
                    if t < pe.image {
                        a.push(Address {
                            off,
                            kind: k,
                            target: t as u64,
                        });
                        if a.len() > 1_000_000 {
                            return Vec::new();
                        }
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
        }
    }
    if flags & 2 != 0 {
        let (rva, size) = pe.dirs[5];
        if rva != 0 && size >= 8 {
            if let Some(off) = pe.map(rva, size as usize) {
                let mut p = off;
                let end = off + size as usize;
                while p + 8 <= end {
                    let page = get32(b, p).unwrap();
                    let z = get32(b, p + 4).unwrap() as usize;
                    if z < 8 || z % 2 != 0 || z > end - p {
                        break;
                    }
                    for j in (p + 8..p + z).step_by(2) {
                        let q = get16(b, j).unwrap();
                        let typ = q >> 12;
                        let k = if typ == 3 && pe.machine == 0x14c {
                            4
                        } else if typ == 10 && pe.machine == 0x8664 {
                            5
                        } else {
                            continue;
                        };
                        let w = aw(k);
                        if let Some(r) = page.checked_add((q & 4095) as u32) {
                            if let Some(x) = pe.map(r, w) {
                                let v = if w == 8 {
                                    get64(b, x).unwrap()
                                } else {
                                    get32(b, x).unwrap() as u64
                                };
                                if let Some(t) = v.checked_sub(pe.base) {
                                    if t < pe.image as u64 {
                                        a.push(Address {
                                            off: x,
                                            kind: k,
                                            target: t,
                                        });
                                        if a.len() > 1_000_000 {
                                            return Vec::new();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p += z;
                }
            }
        }
    }
    a.sort_by_key(|x| (x.off, x.kind));
    let mut out = Vec::new();
    let mut end = 0;
    for x in a {
        let w = aw(x.kind);
        if x.off < end
            || tables
                .iter()
                .any(|t| x.off < t.off + t.rows * t.stride && x.off + w > t.off)
        {
            continue;
        }
        end = x.off + w;
        out.push(x);
    }
    out
}
fn var(v: &mut Vec<u8>, mut x: usize) {
    while x >= 128 {
        v.push((x as u8 & 127) | 128);
        x >>= 7;
    }
    v.push(x as u8)
}
fn unvar(b: &[u8], p: &mut usize) -> Option<usize> {
    let mut x = 0usize;
    for i in 0..5 {
        let z = *b.get(*p)?;
        *p += 1;
        x |= ((z & 127) as usize) << (i * 7);
        if z < 128 {
            if i > 0 && z == 0 {
                return None;
            }
            return Some(x);
        }
    }
    None
}
/// Variant: metadata table transform (bit 3), branch/Jcc (bit 0), reloc (bit 1), x64 RIP (bit 2).
pub fn encode_variant(data: &[u8], variant: u8) -> Option<Vec<u8>> {
    let pe = Pe::parse(data)?;
    let tables = if variant & 8 != 0 {
        md_tables(data, &pe).unwrap_or_default()
    } else {
        Vec::new()
    };
    encode_preparsed(data, &pe, &tables, variant)
}
fn encode_preparsed(data: &[u8], pe: &Pe, tables: &[Table], variant: u8) -> Option<Vec<u8>> {
    let mut work = data.to_vec();
    let masks = table_forward(&mut work, tables)?;
    let entries = addresses(data, pe, tables, variant);
    if entries.len() < 16 && tables.is_empty() {
        return None;
    }
    let entries = if entries.len() < 16 {
        Vec::new()
    } else {
        entries
    };
    let mut channels: [Vec<u64>; 6] = std::array::from_fn(|_| Vec::new());
    let mut positions = Vec::new();
    let mut residual_len = work.len();
    let mut end = 0;
    for x in &entries {
        let w = aw(x.kind);
        if x.off < end {
            return None;
        }
        var(&mut positions, ((x.off - end) << 3) | x.kind as usize);
        residual_len -= w;
        end = x.off + w;
        channels[x.kind as usize].push(x.target);
    }
    let mut ch = Vec::new();
    let mut dm = 0u8;
    for k in 0..6 {
        if channels[k].is_empty() {
            continue;
        }
        let (p, d) = choose_plane(&channels[k], aw(k as u8));
        if d {
            dm |= 1 << k;
        }
        ch.extend_from_slice(&p);
    }
    let total = 24 + masks.len() * 2 + positions.len() + residual_len + ch.len();
    if total > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"PET2");
    out.push(if tables.is_empty() { 0 } else { 1 });
    out.push(dm);
    out.extend_from_slice(&(masks.len() as u16).to_le_bytes());
    add32(&mut out, data.len())?;
    add32(&mut out, entries.len())?;
    add32(&mut out, positions.len())?;
    add32(&mut out, residual_len)?;
    for m in masks {
        out.extend_from_slice(&m.to_le_bytes());
    }
    out.extend_from_slice(&positions);
    let mut end = 0;
    for x in &entries {
        out.extend_from_slice(&work[end..x.off]);
        end = x.off + aw(x.kind);
    }
    out.extend_from_slice(&work[end..]);
    out.extend_from_slice(&ch);
    if out.len() > CAP {
        return None;
    }
    Some(out)
}
// Selective modular-domain rotation. Relative values whose target is in
// [0,n) map to the target, as an ordinary BCJ transform would. Values
// outside that domain keep their original bytes, except the equally sized
// collision interval: rotate those into the vacated high-offset interval.
// This is a permutation on u32, so inverse decisions need no side bitmap.
#[inline]
fn selective_address(x: u32, b: u32, n: u32, inverse: bool) -> u32 {
    if n == 0 || b == 0 || b > n || u64::from(b) + u64::from(n) > 1u64 << 32 {
        return x;
    }
    let high = 0u32.wrapping_sub(b);
    if inverse {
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

// Destination-section domain remap. Each real RVA interval exchanges
// places with a disjoint synthetic interval whose high byte identifies
// semantic section class and ordinal. The low 24 bits become section-
// relative rather than image-relative. Swapping is an involution,
// including on non-address inputs that happen to occupy a tag interval.
// Derive all domains from the immutable PE header and never store a map.
#[derive(Clone, Copy, Debug)]
struct TargetRange {
    start: u32,
    end: u32,
    tag: u8,
}
struct TargetMap {
    ranges: Vec<TargetRange>,
    page: Vec<u8>,
    tags: [u8; 256],
}
fn target_kind(name: &[u8], flags: u32) -> usize {
    if flags & 0x20000000 != 0 {
        0
    } else if name.starts_with(b".pdata") || name.starts_with(b".xdata") {
        3
    } else if name.starts_with(b".rsrc") {
        4
    } else if name.starts_with(b".reloc") {
        5
    } else if flags & 0x80000000 != 0 {
        2
    } else if name.starts_with(b".rdata")
        || name.starts_with(b".idata")
        || name.starts_with(b".edata")
    {
        1
    } else {
        6
    }
}
impl TargetMap {
    fn build(raw: &[u8], pe: &Pe) -> Option<Self> {
        // Restrict page table to 16 KiB. All generated tag ranges are far
        // outside these valid images and cannot overlap one another.
        if pe.image == 0 || pe.image > 64 << 20 {
            return None;
        }
        let p = get32(raw, 60)? as usize;
        let count = get16(raw, p + 6)? as usize;
        let opt = get16(raw, p + 20)? as usize;
        let table = p.checked_add(24 + opt)?;
        let end = table.checked_add(count.checked_mul(40)?)?;
        if end > raw.len() || count > 96 {
            return None;
        }
        // Include only sections with file-backed data, and only their mapped
        // span inside the PE image. PE header/zero-filled targets use mode 1.
        let mut specs = Vec::<(u32, u32, usize)>::new();
        for i in 0..count {
            let q = table + i * 40;
            let len = get32(raw, q + 16)?;
            let rv = get32(raw, q + 12)?;
            let flags = get32(raw, q + 36)?;
            if len == 0 || rv >= pe.image {
                continue;
            }
            let n = len.min(pe.image - rv);
            if n == 0 || n > 1 << 24 {
                return None;
            }
            specs.push((
                rv,
                rv.checked_add(n)?,
                target_kind(raw.get(q..q + 8)?, flags),
            ))
        }
        specs.sort_unstable_by_key(|x| x.0);
        if specs.is_empty() || specs.windows(2).any(|q| q[0].1 > q[1].0) {
            return None;
        }
        let mut ord = [0u8; 7];
        let mut ranges = Vec::with_capacity(specs.len());
        let mut page = vec![255u8; ((pe.image as usize) + 4095) / 4096];
        let mut tags = [255u8; 256];
        for (start, end, kind) in specs {
            if ord[kind] >= 16 {
                return None;
            }
            let tag = 0x40 + (kind as u8) * 16 + ord[kind];
            ord[kind] += 1;
            let idx = ranges.len() as u8;
            ranges.push(TargetRange { start, end, tag });
            tags[tag as usize] = idx;
            for p in ((start >> 12) as usize)..=(((end - 1) >> 12) as usize) {
                // Two short sections can share a virtual 4 KiB page; binary-search
                // only those boundary pages, not every operand.
                page[p] = if page[p] == 255 { idx } else { 254 }
            }
        }
        Some(Self { ranges, page, tags })
    }
    #[inline]
    fn swap(&self, x: u32) -> u32 {
        let tag = (x >> 24) as usize;
        let i = self.tags[tag];
        if i != 255 {
            let r = self.ranges[i as usize];
            let off = x & 0x00ff_ffff;
            if off < r.end - r.start {
                return r.start + off;
            }
            return x;
        }
        let Some(&idx) = self.page.get((x >> 12) as usize) else {
            return x;
        };
        if idx == 255 {
            return x;
        }
        let r = if idx == 254 {
            let i = self.ranges.partition_point(|r| r.start <= x);
            if i == 0 {
                return x;
            }
            self.ranges[i - 1]
        } else {
            self.ranges[idx as usize]
        };
        if x >= r.start && x < r.end {
            ((r.tag as u32) << 24) | (x - r.start)
        } else {
            x
        }
    }
}
fn apply_branches(
    out: &mut [u8],
    pe: &Pe,
    inverse: bool,
    variant: u8,
    select: u8,
    fast: bool,
) -> Option<()> {
    let target_map = if select >= 3 {
        TargetMap::build(out, pe)
    } else {
        None
    };
    let mut count = 0usize;
    for s in &pe.secs {
        if s.flags & 0x20000000 == 0 {
            continue;
        }
        let mut i = s.off;
        let full = pe.machine == 0x8664 && variant & 4 != 0;
        let mut scanner = fast.then(|| crate::scanbyte::Scan::new(full));
        while i + 5 <= s.end {
            if let Some(scanner) = scanner.as_mut() {
                i = scanner.next(out, i, s.end);
                if i + 5 > s.end {
                    break;
                }
            }
            if let Some((off, k)) = branch_at(out, i, s.end, full) {
                if k == 0 || variant & 1 != 0 {
                    let old = get32(out, off)?;
                    let end = off + 4;
                    let rel = (end - s.off) as u32;
                    let base = s.rva.wrapping_add(rel);
                    let new = if select == 2 && k < 3 {
                        selective_address(old, rel, (s.end - s.off) as u32, inverse)
                    } else if let Some(map) = target_map.as_ref().filter(|_| select == 4 || k == 3)
                    {
                        if inverse {
                            selective_address(map.swap(old), base, pe.image, true)
                        } else {
                            map.swap(selective_address(old, base, pe.image, false))
                        }
                    } else if select != 0 {
                        selective_address(old, base, pe.image, inverse)
                    } else if inverse {
                        old.wrapping_sub(base)
                    } else {
                        old.wrapping_add(base)
                    };
                    out[off..end].copy_from_slice(&new.to_le_bytes());
                    count += 1;
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }
    if count >= 16 {
        Some(())
    } else {
        None
    }
}
fn inplace_mode(data: &[u8], inverse: bool, variant: u8, select: u8) -> Option<Vec<u8>> {
    let pe = Pe::parse(data)?;
    let mut out = data.to_vec();
    apply_branches(&mut out, &pe, inverse, variant, select, false)?;
    Some(out)
}
fn inplace(data: &[u8], inverse: bool, variant: u8) -> Option<Vec<u8>> {
    inplace_mode(data, inverse, variant, 0)
}
#[allow(dead_code)]
pub fn encode_inplace(data: &[u8], variant: u8) -> Option<Vec<u8>> {
    if data.len() + 12 > CAP || variant & !5 != 0 {
        return None;
    }
    let b = inplace(data, false, variant)?;
    let mut out = b"PEI1".to_vec();
    out.push(variant);
    out.extend_from_slice(&[0; 3]);
    add32(&mut out, data.len())?;
    out.extend_from_slice(&b);
    Some(out)
}
#[allow(dead_code)]
pub fn encode(data: &[u8]) -> Option<Vec<u8>> {
    let pe = Pe::parse(data)?;
    let tables = md_tables(data, &pe)?;
    encode_preparsed(data, &pe, &tables, 15)
}
fn decode_inner(data: &[u8], expected: usize) -> Option<Vec<u8>> {
    if expected > CAP || data.len() > CAP || data.get(..4)? != b"PET2" || data.len() < 24 {
        return None;
    }
    let flag = data[4];
    let dm = data[5];
    let nm = get16(data, 6)? as usize;
    if flag > 1 || dm & !63 != 0 || nm > 45 || (flag == 0) != (nm == 0) {
        return None;
    }
    let n = get32(data, 8)? as usize;
    let count = get32(data, 12)? as usize;
    let ps = get32(data, 16)? as usize;
    let res = get32(data, 20)? as usize;
    if n != expected || count > n / 4 || count > 1_000_000 {
        return None;
    }
    let mut p = 24;
    let mut masks = Vec::new();
    for _ in 0..nm {
        masks.push(get16(data, p)?);
        p += 2
    }
    let posdata = data.get(p..p.checked_add(ps)?)?;
    p += ps;
    let residual = data.get(p..p.checked_add(res)?)?;
    p += res;
    let mut entries = Vec::with_capacity(count);
    let mut nums = [0usize; 6];
    let (mut at, mut end, mut removed) = (0usize, 0usize, 0usize);
    for _ in 0..count {
        let x = unvar(posdata, &mut at)?;
        let k = (x & 7) as u8;
        if k > 5 {
            return None;
        }
        let off = end.checked_add(x >> 3)?;
        let w = aw(k);
        end = off.checked_add(w)?;
        if end > n {
            return None;
        }
        removed += w;
        nums[k as usize] += 1;
        entries.push((off, k));
    }
    if at != ps || res != n.checked_sub(removed)? {
        return None;
    }
    let mut vals: [Vec<u64>; 6] = std::array::from_fn(|_| Vec::new());
    for k in 0..6 {
        let w = aw(k as u8);
        let z = nums[k].checked_mul(w)?;
        vals[k] = unplanes(
            data.get(p..p.checked_add(z)?)?,
            w,
            nums[k],
            dm >> k & 1 != 0,
        )?;
        p += z;
    }
    if p != data.len() {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut r = 0;
    for &(off, k) in &entries {
        let z = off - out.len();
        out.extend_from_slice(residual.get(r..r + z)?);
        r += z;
        out.resize(out.len() + aw(k), 0);
    }
    out.extend_from_slice(residual.get(r..)?);
    if out.len() != n {
        return None;
    }
    let pe = Pe::parse(&out)?;
    let mut idx = [0usize; 6];
    for &(off, k) in &entries {
        let w = aw(k);
        let sec = pe.section(off, w)?;
        let v = vals[k as usize][idx[k as usize]];
        idx[k as usize] += 1;
        if v >= pe.image as u64 {
            return None;
        }
        let old = if k < 4 {
            if sec.flags & 0x20000000 == 0 {
                return None;
            }
            u64::from((v as u32).wrapping_sub(sec.rva.wrapping_add((off + w - sec.off) as u32)))
        } else {
            if (k == 4 && pe.machine != 0x14c) || (k == 5 && pe.machine != 0x8664) {
                return None;
            }
            v.checked_add(pe.base)?
        };
        for j in 0..w {
            out[off + j] = (old >> (8 * j)) as u8;
        }
    }
    if flag != 0 {
        let tables = md_tables(&out, &pe)?;
        if entries.iter().any(|&(off, k)| {
            tables
                .iter()
                .any(|t| off < t.off + t.rows * t.stride && off + aw(k) > t.off)
        }) {
            return None;
        }
        table_inverse(&mut out, &tables, &masks)?;
    }
    Some(out)
}
pub fn decode(encoded: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let r = if encoded.get(..4) == Some(b"PEX3") {
        decode_executable(encoded, expected)
    } else if encoded.get(..4) == Some(b"PEI1") {
        if encoded.len() < 12
            || encoded.len() > CAP
            || expected > CAP
            || encoded[4] & !5 != 0
            || encoded[5..8] != [0; 3]
            || get32(encoded, 8) != Some(expected as u32)
            || encoded.len() - 12 != expected
        {
            None
        } else {
            inplace(&encoded[12..], true, encoded[4])
        }
    } else {
        decode_inner(encoded, expected)
    };
    r.ok_or("invalid PE transform".into())
}

/// Metadata-only PE candidate. No instruction scanning or address maps.
/// Exact same PET2 metadata format, cheap bounded per-column delta choice.
pub fn encode_meta_fast(data: &[u8]) -> Option<Vec<u8>> {
    let pe = Pe::parse(data)?;
    let tables = md_tables(data, &pe)?;
    let total: usize = tables.iter().map(|t| t.rows * t.stride).sum();
    if total < 4096 || total < data.len() / 64 {
        return None;
    }
    let head = 24 + tables.len() * 2;
    if head.checked_add(data.len())? > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(head + data.len());
    out.extend_from_slice(b"PET2");
    out.extend_from_slice(&[1, 0]);
    out.extend_from_slice(&(tables.len() as u16).to_le_bytes());
    add32(&mut out, data.len())?;
    add32(&mut out, 0)?;
    add32(&mut out, 0)?;
    add32(&mut out, data.len())?;
    out.resize(head, 0);
    out.extend_from_slice(data);
    for (ti, t) in tables.iter().enumerate() {
        let mut col = 0;
        let mut off = head + t.off;
        let mut flags = 0u16;
        for (k, &w) in t.widths.iter().enumerate() {
            let n = t.rows;
            let mut rawscore = 0usize;
            let mut dscore = 0usize;
            let step = (n / 128).max(1);
            // Favor delta only with substantially more predictable high bytes.
            for i in (0..n).step_by(step) {
                let at = t.off + i * t.stride + col;
                let x = num(data.get(at..at + w)?);
                let p = if i == 0 {
                    0
                } else {
                    num(data.get(at - t.stride..at - t.stride + w)?)
                };
                let q = x.wrapping_sub(p) & mask(w);
                for j in 0..w {
                    let a = (x >> (8 * j)) as u8;
                    let b = (q >> (8 * j)) as u8;
                    rawscore += usize::from(a == 0 || a == 255);
                    dscore += usize::from(b == 0 || b == 255);
                }
            }
            let delta = dscore > rawscore + 2;
            if delta {
                flags |= 1 << k;
            }
            let mut prev = 0u64;
            for i in 0..n {
                let at = t.off + i * t.stride + col;
                let x = num(data.get(at..at + w)?);
                let v = if delta {
                    x.wrapping_sub(prev) & mask(w)
                } else {
                    x
                };
                prev = x;
                for j in 0..w {
                    out[off + j * n + i] = (v >> (8 * j)) as u8;
                }
            }
            off += n * w;
            col += w;
        }
        out[24 + ti * 2..26 + ti * 2].copy_from_slice(&flags.to_le_bytes());
    }
    Some(out)
}

// PEX3: byte-exact code normalization and x64 exception table field planes.
// flags 1=call/Jcc, 2=RIP-displacement, 4=exception table, 8=CLR tables.
const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = (c >> 1) ^ if c & 1 != 0 { 0xedb88320 } else { 0 };
            j += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}
const CRC: [u32; 256] = crc_table();
fn crc(d: &[u8]) -> u32 {
    if std::env::var("ASYM_XL_CRC_FAST").ok().as_deref() != Some("0") {
        return crate::match9::crc(d);
    }
    let mut c = !0u32;
    for &b in d {
        c = (c >> 8) ^ CRC[((c ^ b as u32) & 255) as usize];
    }
    !c
}
fn pdata(pe: &Pe) -> Option<Table> {
    if pe.machine != 0x8664 {
        return None;
    }
    let (r, z) = pe.dirs[3];
    let n = z as usize;
    if n < 768 || n % 12 != 0 {
        return None;
    }
    let off = pe.map(r, n)?;
    let sec = pe.section(off, n)?;
    if sec.flags & 0x20000000 != 0 {
        return None;
    }
    Some(Table {
        off,
        rows: n / 12,
        widths: vec![4, 4, 4],
        stride: 12,
    })
}
fn pdata_valid(d: &[u8], pe: &Pe, t: &Table) -> bool {
    let mut prev = 0u32;
    for row in d[t.off..t.off + t.rows * 12].chunks_exact(12) {
        let a = get32(row, 0).unwrap();
        let b = get32(row, 4).unwrap();
        let c = get32(row, 8).unwrap();
        if a < prev || a > b || b > pe.image || c >= pe.image {
            return false;
        }
        prev = a;
    }
    true
}

// PEX3 relocation extension: recover address positions from the validated PE
// base-relocation directory rather than guessing instruction boundaries.
// File headers and the relocation section are never modified. All positions
// are byte offsets in file-backed sections, and every slot is non-overlapping.
// A section may keep slots in place (subtract image base modulo 2^w), or
// stably separate its pointer bytes into low-to-high planes at its end.
fn reloc_plan(d: &[u8], pe: &Pe) -> Option<(usize, Vec<Vec<usize>>)> {
    let w = if pe.machine == 0x14c {
        4
    } else if pe.machine == 0x8664 {
        8
    } else {
        return None;
    };
    let kind = if w == 4 { 3 } else { 10 };
    let (rv, sz) = pe.dirs[5];
    let n = sz as usize;
    if rv == 0 || n < 8 {
        return None;
    }
    let first = pe.map(rv, n)?;
    let end = first.checked_add(n)?;
    let relocsec = pe.section(first, n)?;
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); pe.secs.len()];
    let mut p = first;
    let mut count = 0usize;
    while p < end {
        // Some linkers emit a zero-filled terminal pad.
        if d[p..end].iter().take((end - p).min(8)).all(|&x| x == 0) {
            if d[p..end].iter().all(|&x| x == 0) {
                break;
            } else {
                return None;
            }
        }
        if end - p < 8 {
            return None;
        }
        let page = get32(d, p)?;
        let k = get32(d, p + 4)? as usize;
        if k < 8 || k % 2 != 0 || k > end - p {
            return None;
        }
        for j in (p + 8..p + k).step_by(2) {
            let v = get16(d, j)?;
            if v >> 12 != kind {
                continue;
            }
            let rva = page.checked_add((v & 4095) as u32)?;
            let Some(off) = pe.map(rva, w) else { continue };
            let idx = pe
                .secs
                .iter()
                .position(|s| off >= s.off && off + w <= s.end)?;
            // A relocation pointing into the relocation section itself cannot
            // participate: moving the directory would change the inverse plan.
            if pe.secs[idx].off == relocsec.off {
                continue;
            }
            groups[idx].push(off);
            count += 1;
            if count > 1_000_000 {
                return None;
            }
        }
        p += k
    }
    if count < 16 {
        return None;
    }
    for g in &mut groups {
        g.sort_unstable();
        g.dedup();
        if g.windows(2).any(|q| q[0] + w > q[1]) {
            return None;
        }
    }
    Some((w, groups))
}
fn reloc_worth(d: &[u8], pe: &Pe, w: usize, groups: &[Vec<usize>]) -> bool {
    // Matchable addresses should mostly be real image VA values; packed or
    // unconventional data with many unrelated values falls back unmodified.
    let mut total = 0usize;
    let mut valid = 0usize;
    for g in groups {
        for &p in g.iter().step_by((g.len() / 512).max(1)) {
            let v = if w == 4 {
                get32(d, p).unwrap() as u64
            } else {
                get64(d, p).unwrap()
            };
            total += 1;
            valid += usize::from(v.checked_sub(pe.base).is_some_and(|x| x < pe.image as u64));
        }
    }
    total >= 16 && valid * 16 >= total * 11
}
fn reloc_apply(
    d: &mut [u8],
    pe: &Pe,
    w: usize,
    groups: &[Vec<usize>],
    mode: u8,
    inverse: bool,
) -> Option<()> {
    if !(1..=3).contains(&mode) || groups.len() != pe.secs.len() {
        return None;
    }
    let base = pe.base;
    let mw = mask(w);
    for (s, g) in pe.secs.iter().zip(groups) {
        if g.is_empty() {
            continue;
        }
        let trans = mode == 3 || (mode == 2 && s.flags & 0x20000000 == 0);
        let trans = trans && g.len() >= 16;
        if !trans {
            for &p in g {
                let v = num(d.get(p..p + w)?);
                let u = if inverse {
                    v.wrapping_add(base) & mw
                } else {
                    v.wrapping_sub(base) & mw
                };
                d.get_mut(p..p + w)?.copy_from_slice(&u.to_le_bytes()[..w]);
            }
            continue;
        }
        let n = s.end - s.off;
        let q = g.len().checked_mul(w)?;
        if q > n {
            return None;
        }
        let body = n - q;
        let input = d.get(s.off..s.end)?.to_vec();
        let dst = d.get_mut(s.off..s.end)?;
        let mut at = 0usize;
        let mut cur = 0usize;
        if inverse {
            for (i, &off) in g.iter().enumerate() {
                let p = off - s.off;
                let k = p - cur;
                if at + k > body {
                    return None;
                }
                dst[cur..p].copy_from_slice(&input[at..at + k]);
                at += k;
                let mut x = 0u64;
                for j in 0..w {
                    x |= (input[body + j * g.len() + i] as u64) << (8 * j)
                }
                let v = x.wrapping_add(base) & mw;
                dst[p..p + w].copy_from_slice(&v.to_le_bytes()[..w]);
                cur = p + w;
            }
            if body - at != n - cur {
                return None;
            }
            dst[cur..].copy_from_slice(&input[at..body]);
        } else {
            for (i, &off) in g.iter().enumerate() {
                let p = off - s.off;
                let k = p - cur;
                if at + k > body {
                    return None;
                }
                dst[at..at + k].copy_from_slice(&input[cur..p]);
                at += k;
                let x = num(&input[p..p + w]).wrapping_sub(base) & mw;
                for j in 0..w {
                    dst[body + j * g.len() + i] = (x >> (8 * j)) as u8
                }
                cur = p + w;
            }
            if body - at != n - cur {
                return None;
            }
            dst[at..body].copy_from_slice(&input[cur..]);
        }
    }
    Some(())
}
pub fn encode_executable(data: &[u8], policy: u8) -> Option<Vec<u8>> {
    if policy == 0 || policy & !15 != 0 || data.len() + 16 > CAP {
        return None;
    }
    let pe = Pe::parse(data)?;
    let select = std::env::var("ASYM_PE_SELECT_BRANCH")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|v| (1..=4).contains(v))
        .unwrap_or(0);
    let mut flags = 0u8;
    let mut work = if policy & 1 != 0 {
        let variant = 1 | (if policy & 2 != 0 { 4 } else { 0 });
        let x = if crate::pegroup::pyd_fast() {
            let mut w = data.to_vec();
            apply_branches(&mut w, &pe, false, variant, select, true).map(|()| w)
        } else {
            inplace_mode(data, false, variant, select)
        };
        if let Some(x) = x {
            flags |= policy & 3;
            if select != 0 {
                flags |= 64
            }
            x
        } else {
            data.to_vec()
        }
    } else {
        data.to_vec()
    };
    let mut pm = 0u16;
    if policy & 4 != 0 {
        if let Some(t) = pdata(&pe) {
            if pdata_valid(data, &pe, &t) {
                let m = table_forward(&mut work, &[t])?;
                pm = m[0];
                flags |= 4;
            }
        }
    }
    if policy & 8 != 0 {
        if let Some(x) = encode_meta_fast(&work) {
            flags |= 8;
            work = x;
        }
    }
    // Mode 1 normalizes in place; 2 separates data pointers; 3 also
    // separates code pointers. Metadata-wrapped files retain the old route.
    let reloc_mode = std::env::var("ASYM_PE_RELOC")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|v| (1..=3).contains(v))
        .unwrap_or(0);
    if reloc_mode != 0 && flags & 8 == 0 {
        if let Some((w, plan)) = reloc_plan(data, &pe) {
            if reloc_worth(data, &pe, w, &plan) {
                // Validate the transformed directory too; its offsets must agree.
                if reloc_plan(&work, &pe).is_some_and(|(ww, pp)| ww == w && pp == plan) {
                    reloc_apply(&mut work, &pe, w, &plan, reloc_mode, false)?;
                    flags |= reloc_mode << 4;
                }
            }
        }
    }
    if flags == 0 || work.len() + 16 > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(work.len() + 16);
    out.extend_from_slice(b"PEX3");
    out.push(flags);
    out.push(pm as u8);
    out.extend_from_slice(&[if flags & 64 != 0 { select } else { 0 }, 0]);
    add32(&mut out, data.len())?;
    out.extend_from_slice(&crc(data).to_le_bytes());
    out.extend_from_slice(&work);
    Some(out)
}

fn executable_header(d: &[u8], expected: usize) -> Option<(u8, u8, u8, u32)> {
    executable_header_cap(d, expected, CAP)
}
fn executable_header_cap(d: &[u8], expected: usize, cap: usize) -> Option<(u8, u8, u8, u32)> {
    if d.len() < 16
        || d.len() > cap
        || expected > cap
        || d.get(..4)? != b"PEX3"
        || get32(d, 8)? as usize != expected
        || d[7] != 0
    {
        return None;
    }
    let f = d[4];
    let pm = d[5];
    let select = d[6];
    if f == 0
        || f & !127 != 0
        || f & 2 != 0 && f & 1 == 0
        || pm & !7 != 0
        || f & 4 == 0 && pm != 0
        || f & 8 != 0 && f & 48 != 0
        || if f & 64 != 0 {
            f & 1 == 0 || !(1..=4).contains(&select)
        } else {
            select != 0
        }
    {
        return None;
    }
    Some((f, pm, select, get32(d, 12)?))
}
fn finish_executable_direct_cap(
    out: &mut [u8],
    f: u8,
    pm: u8,
    select: u8,
    checksum: u32,
    cap: usize,
) -> Option<()> {
    if f & 48 != 0 {
        let pe = Pe::parse_cap(out, cap)?;
        let (w, plan) = reloc_plan(out, &pe)?;
        reloc_apply(out, &pe, w, &plan, (f >> 4) & 3, true)?;
    }
    if f & 4 != 0 {
        let pe = Pe::parse_cap(out, cap)?;
        let t = pdata(&pe)?;
        table_inverse_direct(out, &[t.clone()], &[pm as u16])?;
        if !pdata_valid(out, &pe, &t) {
            return None;
        }
    }
    if f & 1 != 0 {
        let pe = Pe::parse_cap(out, cap)?;
        let fast =
            std::env::var_os("ASYM_PE_SCAN_FAST").as_deref() != Some(std::ffi::OsStr::new("0"));
        apply_branches(
            out,
            &pe,
            true,
            1 | (if f & 2 != 0 { 4 } else { 0 }),
            select,
            fast,
        )?;
    }
    if crc(out) != checksum {
        return None;
    }
    Some(())
}
fn finish_executable_direct(
    out: &mut [u8],
    f: u8,
    pm: u8,
    select: u8,
    checksum: u32,
) -> Option<()> {
    finish_executable_direct_cap(out, f, pm, select, checksum, CAP)
}
pub fn decode_wide_pex(d: &[u8]) -> Result<Vec<u8>, String> {
    if d.len() < 16 || d.get(..4) != Some(b"PEX3") {
        return Err("PEX3 wide header".into());
    }
    let expected = get32(d, 8).ok_or("PEX3 wide length")? as usize;
    let (f, pm, select, checksum) =
        executable_header_cap(d, expected, WIDE_CAP).ok_or("PEX3 wide meta")?;
    if f & 8 != 0 || d.len() - 16 != expected {
        return Err("PEX3 wide payload".into());
    }
    let mut out = d[16..].to_vec();
    finish_executable_direct_cap(&mut out, f, pm, select, checksum, WIDE_CAP)
        .ok_or("PEX3 wide inverse")?;
    Ok(out)
}
// PGS lane reconstruction already placed the complete unwrapped body in
// its final output member. Keep the same header and all inverse checks.
pub(crate) fn decode_executable_body(
    header: &[u8; 16],
    out: &mut [u8],
    expected: usize,
) -> Result<(), String> {
    let (f, pm, select, crc) = executable_header(header, expected).ok_or("PEX3 header")?;
    if f & 8 != 0 || out.len() != expected || expected.checked_add(16).is_none_or(|n| n > CAP) {
        return Err("PEX3 direct geometry".into());
    }
    finish_executable_direct(out, f, pm, select, crc).ok_or("PEX3 direct inverse".into())
}
fn decode_executable(d: &[u8], expected: usize) -> Option<Vec<u8>> {
    let (f, pm, select, checksum) = executable_header(d, expected)?;
    let mut out = if f & 8 != 0 {
        decode_inner(&d[16..], expected)?
    } else {
        if d.len() - 16 != expected {
            return None;
        }
        d[16..].to_vec()
    };
    if std::env::var_os("ASYM_PE_INVERSE_FAST").as_deref() != Some(std::ffi::OsStr::new("0"))
        || std::env::var_os("ASYM_PE_SCAN_FAST").as_deref() != Some(std::ffi::OsStr::new("0"))
    {
        finish_executable_direct(&mut out, f, pm, select, checksum)?;
        return Some(out);
    }
    if f & 48 != 0 {
        let pe = Pe::parse(&out)?;
        let (w, plan) = reloc_plan(&out, &pe)?;
        reloc_apply(&mut out, &pe, w, &plan, (f >> 4) & 3, true)?;
    }
    if f & 4 != 0 {
        let pe = Pe::parse(&out)?;
        let t = pdata(&pe)?;
        table_inverse(&mut out, &[t.clone()], &[pm as u16])?;
        if !pdata_valid(&out, &pe, &t) {
            return None;
        }
    }
    if f & 1 != 0 {
        out = inplace_mode(&out, true, 1 | (if f & 2 != 0 { 4 } else { 0 }), select)?;
    }
    if crc(&out) != checksum {
        return None;
    }
    Some(out)
}
#[cfg(test)]
mod direct_inverse_tests {
    use super::*;
    #[test]
    fn table_direct_exact() {
        for width in [1, 2, 4, 8] {
            let t = Table {
                off: 3,
                rows: 257,
                widths: vec![width, 4],
                stride: width + 4,
            };
            let mut d: Vec<u8> = (0..3 + t.rows * t.stride + 11)
                .map(|i| (i * 31 + i / 17) as u8)
                .collect();
            let original = d.clone();
            let m = table_forward(&mut d, &[t.clone()]).unwrap();
            let mut a = d.clone();
            table_inverse(&mut a, &[t.clone()], &m).unwrap();
            table_inverse_direct(&mut d, &[t], &m).unwrap();
            assert_eq!(a, original);
            assert_eq!(d, original)
        }
    }
}
#[cfg(test)]
mod reloc_tests {
    use super::*;
    #[test]
    fn relocation_permutation_exact() {
        let mut d = vec![0u8; 512];
        let mut x = 0x12345678u32;
        for v in &mut d {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *v = x as u8;
        }
        let pe = Pe {
            machine: 0x14c,
            base: 0x400000,
            image: 1 << 20,
            secs: vec![
                Sec {
                    off: 0,
                    end: 256,
                    rva: 0x1000,
                    flags: 0x20000000,
                },
                Sec {
                    off: 256,
                    end: 512,
                    rva: 0x2000,
                    flags: 0,
                },
            ],
            dirs: [(0, 0); 16],
        };
        let g = vec![
            (1..128).step_by(7).collect(),
            (257..384).step_by(7).collect(),
        ];
        for mode in 1..=3 {
            let mut q = d.clone();
            reloc_apply(&mut q, &pe, 4, &g, mode, false).unwrap();
            assert_ne!(q, d);
            reloc_apply(&mut q, &pe, 4, &g, mode, true).unwrap();
            assert_eq!(q, d)
        }
    }
}

#[cfg(test)]
mod selective_tests {
    use super::*;
    #[test]
    fn address_rotation_exact() {
        let mut rng = 0x7bce23da_u32;
        for n in [
            1u32,
            2,
            3,
            7,
            100,
            0xffff,
            0x10_0000,
            0x1000_0000,
            0x8000_0000,
            0xffff_fffe,
        ] {
            for b in [0, 1, n / 2, n, n.wrapping_sub(1), n.wrapping_add(1)] {
                for x in [
                    0,
                    1,
                    n.wrapping_sub(b),
                    n.wrapping_sub(b).wrapping_sub(1),
                    n - 1,
                    n,
                    u32::MAX,
                    u32::MAX.wrapping_sub(b),
                    0u32.wrapping_sub(b),
                ] {
                    let y = selective_address(x, b, n, false);
                    assert_eq!(selective_address(y, b, n, true), x, "{x:#x} {b:#x} {n:#x}");
                }
                for _ in 0..8192 {
                    rng ^= rng << 13;
                    rng ^= rng >> 17;
                    rng ^= rng << 5;
                    let y = selective_address(rng, b, n, false);
                    assert_eq!(selective_address(y, b, n, true), rng)
                }
            }
        }
    }
    #[test]
    fn selective_targets_match_absolute() {
        for n in [4096u32, 65536, 1234567] {
            for b in [1, n / 3, n - 1, n] {
                for t in (0..n).step_by(17) {
                    let x = t.wrapping_sub(b);
                    assert_eq!(selective_address(x, b, n, false), t);
                }
            }
        }
    }
    #[test]
    fn selective_avoids_modifying_far_immediates() {
        for x in [0x12345678, 0xdeadbeef, 0x01020304, 0x5a5a5a5a] {
            assert_eq!(selective_address(x, 0x1234, 0x100000, false), x);
        }
    }
}

#[cfg(test)]
mod branch_scan_tests {
    use super::*;
    #[test]
    fn scan_inverse_exact() {
        let n = 65536;
        let mut d = vec![0u8; n];
        let mut seed = 17u32;
        for v in &mut d {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *v = seed as u8
        }
        for i in (0..n - 16).step_by(57) {
            d[i..i + 5].copy_from_slice(&[0xe8, 1, 2, 3, 4]);
            d[i + 5..i + 12].copy_from_slice(&[0x48, 0x8b, 0x05, 7, 6, 5, 4]);
        }
        for machine in [0x14c, 0x8664] {
            let pe = Pe {
                machine,
                base: 0x400000,
                image: 1 << 20,
                secs: vec![Sec {
                    off: 0,
                    end: n,
                    rva: 0x1000,
                    flags: 0x20000000,
                }],
                dirs: [(0, 0); 16],
            };
            for variant in [1, 5] {
                for select in [0, 1, 2] {
                    let mut base = d.clone();
                    apply_branches(&mut base, &pe, false, variant, select, false).unwrap();
                    let mut a = base.clone();
                    let mut b = base.clone();
                    apply_branches(&mut a, &pe, true, variant, select, false).unwrap();
                    apply_branches(&mut b, &pe, true, variant, select, true).unwrap();
                    assert_eq!(a, d);
                    assert_eq!(b, d)
                }
            }
        }
    }
}

#[cfg(test)]
mod target_map_tests {
    use super::*;
    #[test]
    fn destination_domains_are_permutations() {
        let mut tags = [255u8; 256];
        tags[0x40] = 0;
        tags[0x50] = 1;
        tags[0x60] = 2;
        let m = TargetMap {
            ranges: vec![
                TargetRange {
                    start: 0x1000,
                    end: 0x1800,
                    tag: 0x40,
                },
                TargetRange {
                    start: 0x1800,
                    end: 0x3000,
                    tag: 0x50,
                },
                TargetRange {
                    start: 0x4800,
                    end: 0x5800,
                    tag: 0x60,
                },
            ],
            page: vec![255, 254, 1, 255, 2, 2],
            tags,
        };
        for x in 0u32..0x7000 {
            assert_eq!(m.swap(m.swap(x)), x)
        }
        for (i, r) in m.ranges.iter().enumerate() {
            assert_eq!(i, m.tags[r.tag as usize] as usize);
            for p in 0..r.end - r.start {
                assert_eq!(m.swap(r.start + p), ((r.tag as u32) << 24) | p);
                assert_eq!(m.swap(((r.tag as u32) << 24) | p), r.start + p)
            }
        }
        let mut rng = 0x7cd1254b_u32;
        for _ in 0..65536 {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            assert_eq!(m.swap(m.swap(rng)), rng);
            let y = m.swap(selective_address(rng, 0x2020, 0x6000, false));
            assert_eq!(selective_address(m.swap(y), 0x2020, 0x6000, true), rng)
        }
    }
}
