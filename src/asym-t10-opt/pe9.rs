//! Independent reversible PE x86/x64 structural filter. No execution, no codec.
const CAP: usize = 16 << 20;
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
        if b.len() > CAP || b.get(..2)? != b"MZ" {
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
fn inplace(data: &[u8], inverse: bool, variant: u8) -> Option<Vec<u8>> {
    let pe = Pe::parse(data)?;
    let mut out = data.to_vec();
    let mut count = 0usize;
    for s in &pe.secs {
        if s.flags & 0x20000000 == 0 {
            continue;
        }
        let mut i = s.off;
        while i + 5 <= s.end {
            if let Some((off, k)) =
                branch_at(&out, i, s.end, pe.machine == 0x8664 && variant & 4 != 0)
            {
                if k == 0 || variant & 1 != 0 {
                    let old = get32(&out, off)?;
                    let end = off + 4;
                    let base = s.rva.wrapping_add((end - s.off) as u32);
                    let new = if inverse {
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
        Some(out)
    } else {
        None
    }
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
    let r = if encoded.get(..4) == Some(b"PEI1") {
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
