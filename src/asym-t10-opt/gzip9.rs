// GZ91: byte-exact GZIP/DEFLATE token channel transform.
use crate::{image, ultra};
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const SUM: usize = 64 << 20;
const PIX_CAP: usize = 128 << 20;
const N: usize = 11;
const HDR: usize = 16 + 9 * N;
const LB: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LE: [usize; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DB: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DE: [usize; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn put(out: &mut [u8], p: usize, v: usize) {
    out[p..p + 4].copy_from_slice(&(v as u32).to_le_bytes())
}
fn var(v: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        v.push((n as u8) | 128);
        n >>= 7;
    }
    v.push(n as u8)
}
fn readvar(d: &[u8], p: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    for i in 0..5 {
        let b = *d.get(*p)?;
        *p += 1;
        if i == 4 && b > 15 {
            return None;
        }
        n |= ((b & 127) as usize) << (7 * i);
        if b < 128 {
            return Some(n);
        }
    }
    None
}
struct Bits<'a> {
    d: &'a [u8],
    p: usize,
    lim: usize,
}
impl<'a> Bits<'a> {
    fn full(d: &'a [u8]) -> Self {
        Self {
            d,
            p: 0,
            lim: d.len() * 8,
        }
    }
    fn bounded(d: &'a [u8], lim: usize) -> Option<Self> {
        (lim <= d.len() * 8).then_some(Self { d, p: 0, lim })
    }
    #[inline(always)]
    fn peek(&self, n: usize) -> u32 {
        debug_assert!(n <= 16);
        let i = self.p / 8;
        let x = if let Some(q) = self.d.get(i..i + 3) {
            u32::from_le_bytes([q[0], q[1], q[2], 0])
        } else {
            (*self.d.get(i).unwrap_or(&0) as u32) | (*self.d.get(i + 1).unwrap_or(&0) as u32) << 8
        };
        (x >> (self.p % 8)) & ((1 << n) - 1)
    }
    #[inline(always)]
    fn take(&mut self, n: usize) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        if n > 16 || self.p.checked_add(n)? > self.lim {
            return None;
        }
        let v = self.peek(n);
        self.p += n;
        Some(v)
    }
}
// Fast exact writer: accumulate at most 47 bits, flush four bytes in one
// bounds check. Final byte and nonzero padding retain original bit order.
#[derive(Default)]
struct Writer {
    d: Vec<u8>,
    acc: u64,
    n: usize,
}
impl Writer {
    #[inline(always)]
    fn add(&mut self, v: u32, n: usize) {
        debug_assert!(n <= 16 && v < (1 << n));
        self.acc |= (v as u64) << self.n;
        self.n += n;
        if self.n >= 32 {
            self.d.extend_from_slice(&(self.acc as u32).to_le_bytes());
            self.acc >>= 32;
            self.n -= 32
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.d
                .extend_from_slice(&self.acc.to_le_bytes()[..self.n.div_ceil(8)])
        }
        self.d
    }
}
struct Huff {
    table: Vec<u16>,
    code: Vec<u32>,
    max: usize,
}
impl Huff {
    fn from(lens: &[u8], reader: bool) -> Option<Self> {
        let max = *lens.iter().max()? as usize;
        if max == 0 || max > 15 {
            return None;
        }
        let mut cnt = [0u32; 16];
        for &l in lens {
            if l > 15 {
                return None;
            }
            if l > 0 {
                cnt[l as usize] += 1
            }
        }
        let mut next = [0u32; 16];
        let mut c = 0;
        for l in 1..=max {
            c = (c + cnt[l - 1]) << 1;
            if c + cnt[l] > 1 << l {
                return None;
            }
            next[l] = c;
        }
        let mut table = if reader {
            vec![0u16; 1 << max]
        } else {
            Vec::new()
        };
        let mut code = vec![0u32; lens.len()];
        for (sym, &l) in lens.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let p = l as usize;
            let k = next[p] as u16;
            next[p] += 1;
            let rev = k.reverse_bits() >> (16 - p);
            code[sym] = (p as u32) << 16 | rev as u32;
            if reader {
                let mut i = rev as usize;
                while i < table.len() {
                    table[i] = ((p as u16) << 10) | sym as u16;
                    i += 1 << p;
                }
            }
        }
        Some(Self { table, code, max })
    }
    fn read(&self, b: &mut Bits<'_>) -> Option<usize> {
        let v = *self.table.get(b.peek(self.max) as usize)?;
        let l = (v >> 10) as usize;
        if l == 0 {
            return None;
        }
        b.take(l)?;
        Some((v & 1023) as usize)
    }
    #[inline(always)]
    fn write(&self, w: &mut Writer, sym: usize) -> Option<()> {
        let c = *self.code.get(sym)?;
        let n = (c >> 16) as usize;
        if n == 0 {
            return None;
        }
        w.add(c & 65535, n);
        Some(())
    }
}
fn header(b: &mut Bits<'_>, reader: bool) -> Option<(bool, Huff, Option<Huff>)> {
    let last = b.take(1)? != 0;
    let kind = b.take(2)?;
    if kind == 1 {
        let lens: Vec<u8> = (0..288)
            .map(|i| {
                if i < 144 {
                    8
                } else if i < 256 {
                    9
                } else if i < 280 {
                    7
                } else {
                    8
                }
            })
            .collect();
        return Some((
            last,
            Huff::from(&lens, reader)?,
            Huff::from(&[5; 32], reader),
        ));
    }
    if kind != 2 {
        return None;
    } // stored blocks conservatively fall back
    let hlit = b.take(5)? as usize + 257;
    let hdist = b.take(5)? as usize + 1;
    let hclen = b.take(4)? as usize + 4;
    if hlit > 286 {
        return None;
    }
    let mut cl = [0u8; 19];
    let order = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    for i in 0..hclen {
        cl[order[i]] = b.take(3)? as u8;
    }
    let h = Huff::from(&cl, true)?;
    let mut ls = Vec::<u8>::with_capacity(hlit + hdist);
    while ls.len() < hlit + hdist {
        let x = h.read(b)?;
        let (v, n) = match x {
            0..=15 => (x as u8, 1),
            16 => (*ls.last()?, 3 + b.take(2)? as usize),
            17 => (0, 3 + b.take(3)? as usize),
            18 => (0, 11 + b.take(7)? as usize),
            _ => return None,
        };
        if n > hlit + hdist - ls.len() {
            return None;
        }
        ls.resize(ls.len() + n, v);
    }
    if ls[256] == 0 {
        return None;
    }
    let lit = Huff::from(&ls[..hlit], reader)?;
    let dist = Huff::from(&ls[hlit..], reader);
    Some((last, lit, dist))
}
fn copy_bits(d: &[u8], start: usize, end: usize, out: &mut Vec<u8>) -> Option<()> {
    let mut r = Bits {
        d,
        p: start,
        lim: end,
    };
    let mut w = Writer::default();
    while r.p < end {
        let n = (end - r.p).min(8);
        w.add(r.take(n)?, n)
    }
    out.extend_from_slice(&w.finish());
    Some(())
}
fn header_end(d: &[u8], mut p: usize) -> Option<usize> {
    let start = p;
    let x = d.get(p..p.checked_add(10)?)?;
    if x[..3] != [0x1f, 0x8b, 8] || x[3] & 0xe0 != 0 {
        return None;
    }
    let fl = x[3];
    p += 10;
    if fl & 4 != 0 {
        let n = u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?) as usize;
        p = p.checked_add(2 + n)?;
        d.get(start..p)?;
    }
    for flag in [8, 16] {
        if fl & flag != 0 {
            let n = d.get(p..)?.iter().take(65536).position(|&v| v == 0)?;
            p += n + 1;
        }
    }
    if fl & 2 != 0 {
        let crc = u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?);
        if image::crc(d.get(start..p)?) as u16 != crc {
            return None;
        }
        p += 2
    }
    if p - start > 262144 {
        return None;
    }
    Some(p)
}
fn append_match(out: &mut Vec<u8>, distance: usize, length: usize) -> Option<()> {
    if distance == 0 || distance > out.len() || out.len().checked_add(length)? > PIX_CAP {
        return None;
    }
    let (mut rem, mut copied) = (length, 0usize);
    let start = out.len() - distance;
    while rem > 0 {
        let count = rem.min(distance + copied);
        out.extend_from_within(start..start + count);
        rem -= count;
        copied += count
    }
    Some(())
}
type Lanes = [Vec<u8>; N];
fn lanes() -> Lanes {
    std::array::from_fn(|_| Vec::new())
}
struct Tok {
    ls: Lanes,
    body: usize,
    raw: usize,
    pad_n: u8,
    pad_v: u8,
    crc: u32,
}
fn scan_prefix(body: &[u8]) -> Option<Tok> {
    let mut r = Bits::full(body);
    let mut s = lanes();
    let mut expanded = Vec::new();
    let mut count = 0;
    loop {
        count += 1;
        if count > 65536 {
            return None;
        }
        let start = r.p;
        if r.peek(3) >> 1 == 0 {
            let last = r.take(1)? != 0;
            r.take(2)?;
            let pad = (8 - r.p % 8) % 8;
            r.take(pad)?;
            let len = r.take(16)? as usize;
            let inv = r.take(16)? as usize;
            if len ^ inv != 65535 {
                return None;
            }
            var(&mut s[1], r.p - start);
            copy_bits(body, start, r.p, &mut s[1])?;
            let i = r.p / 8;
            let x = body.get(i..i.checked_add(len)?)?;
            r.p += len * 8;
            if expanded.len().checked_add(len)? > PIX_CAP || s[9].len().checked_add(len)? > CAP {
                return None;
            }
            expanded.extend_from_slice(x);
            s[9].extend_from_slice(x);
            if last {
                break;
            } else {
                continue;
            }
        }
        let (last, lit, dist) = header(&mut r, true)?;
        let end = r.p;
        var(&mut s[1], end - start);
        copy_bits(body, start, end, &mut s[1])?;
        let mut gap = 0usize;
        loop {
            let v = lit.read(&mut r)?;
            match v {
                0..=255 => {
                    s[2].push(v as u8);
                    expanded.push(v as u8);
                    gap += 1;
                }
                256 => {
                    var(&mut s[3], gap);
                    s[4].push(255);
                    break;
                }
                257..=285 => {
                    var(&mut s[3], gap);
                    gap = 0;
                    let l = v - 257;
                    let a = r.take(LE[l])?;
                    let length = LB[l] + a as usize;
                    let di = dist.as_ref()?.read(&mut r)?;
                    if di >= 30 {
                        return None;
                    }
                    let b = r.take(DE[di])?;
                    let distance = DB[di] + b as usize;
                    append_match(&mut expanded, distance, length)?;
                    s[4].push(l as u8);
                    s[5].push(di as u8);
                    if LE[l] > 0 {
                        s[6].push(a as u8)
                    }
                    if DE[di] > 0 {
                        s[7].push(b as u8)
                    }
                    if DE[di] > 8 {
                        s[8].push((b >> 8) as u8)
                    }
                }
                _ => return None,
            }
            if expanded.len() > PIX_CAP || s[2].len() > CAP || s[3].len() > CAP || s[4].len() > CAP
            {
                return None;
            }
        }
        if last {
            break;
        }
    }
    let pad = (8 - r.p % 8) % 8;
    let pad_v = r.take(pad)? as u8;
    let body = r.p / 8;
    if s.iter().any(|v| v.len() > CAP) || s.iter().map(Vec::len).sum::<usize>() > SUM {
        return None;
    }
    Some(Tok {
        ls: s,
        body,
        raw: expanded.len(),
        pad_n: pad as u8,
        pad_v,
        crc: image::crc(&expanded),
    })
}
fn tokenize(d: &[u8]) -> Option<Lanes> {
    if d.len() < 128 || d.len() > CAP {
        return None;
    }
    let mut members = 0;
    let mut desc = Vec::new();
    let mut p = 0;
    let mut lanes = lanes();
    let mut totalraw = 0usize;
    while p < d.len() {
        if d[p..].iter().all(|&v| v == 0) {
            var(&mut desc, d.len() - p);
            p = d.len();
            break;
        }
        members += 1;
        if members > 8192 {
            return None;
        }
        let start = header_end(d, p)?;
        let t = scan_prefix(d.get(start..)?)?;
        let tail = start.checked_add(t.body)?;
        let end = tail.checked_add(8)?;
        let footer = d.get(tail..end)?;
        if u32le(footer, 0)? != t.crc as usize || u32le(footer, 4)? != t.raw {
            return None;
        }
        totalraw = totalraw.checked_add(t.raw)?;
        if totalraw > PIX_CAP {
            return None;
        }
        var(&mut desc, start - p);
        var(&mut desc, t.body);
        var(&mut desc, t.raw);
        desc.extend_from_slice(&[t.pad_n, t.pad_v]);
        lanes[10].extend_from_slice(&d[p..start]);
        lanes[10].extend_from_slice(footer);
        for i in 1..10 {
            let x = &t.ls[i];
            var(&mut desc, x.len());
            lanes[i].extend_from_slice(x);
        }
        if lanes.iter().any(|v| v.len() > CAP) || lanes.iter().map(Vec::len).sum::<usize>() > SUM {
            return None;
        }
        p = end;
        if p == d.len() {
            var(&mut desc, 0);
            break;
        }
    }
    if p != d.len() || members == 0 {
        return None;
    }
    var(&mut lanes[0], members);
    lanes[0].extend_from_slice(&desc);
    Some(lanes)
}
fn getbyte(d: &[u8], p: &mut usize) -> Option<u8> {
    let v = *d.get(*p)?;
    *p += 1;
    Some(v)
}
fn take<'a>(d: &'a [u8], p: &mut usize, n: usize) -> Option<&'a [u8]> {
    let end = p.checked_add(n)?;
    let b = d.get(*p..end)?;
    *p = end;
    Some(b)
}
fn emit_body(
    s: &[&[u8]; N],
    expected: usize,
    raw: usize,
    pad_n: u8,
    pad_v: u8,
) -> Option<(Vec<u8>, u32)> {
    let mut w = Writer::default();
    let mut pos = [0usize; N];
    let mut expanded = Vec::with_capacity(raw);
    let mut count = 0;
    loop {
        count += 1;
        if count > 65536 {
            return None;
        }
        let bits = readvar(s[1], &mut pos[1])?;
        if bits < 3 || bits > 4096 {
            return None;
        }
        let h = take(s[1], &mut pos[1], bits.div_ceil(8))?;
        let mut hr = Bits::bounded(h, bits)?;
        let kind = hr.peek(3) >> 1;
        if kind == 0 {
            let last = hr.take(1)? != 0;
            hr.take(2)?;
            let pad = (8 - (w.n + 3) % 8) % 8;
            hr.take(pad)?;
            let len = hr.take(16)? as usize;
            let inv = hr.take(16)? as usize;
            if len ^ inv != 65535 || hr.p != bits {
                return None;
            }
            hr.p = 0;
            while hr.p < bits {
                let n = (bits - hr.p).min(8);
                w.add(hr.take(n)?, n)
            }
            if w.n % 8 != 0 || expanded.len().checked_add(len)? > raw {
                return None;
            }
            let vals = take(s[9], &mut pos[9], len)?;
            for &b in vals {
                w.add(b as u32, 8)
            }
            expanded.extend_from_slice(vals);
            if last {
                break;
            } else {
                continue;
            }
        }
        let (last, lit, dist) = header(&mut hr, false)?;
        if hr.p != bits {
            return None;
        }
        hr.p = 0;
        while hr.p < bits {
            let n = (bits - hr.p).min(8);
            w.add(hr.take(n)?, n)
        }
        loop {
            let gap = readvar(s[3], &mut pos[3])?;
            if expanded.len().checked_add(gap)? > raw {
                return None;
            }
            let vals = take(s[2], &mut pos[2], gap)?;
            for &v in vals {
                lit.write(&mut w, v as usize)?
            }
            expanded.extend_from_slice(vals);
            let token = getbyte(s[4], &mut pos[4])? as usize;
            if token == 255 {
                lit.write(&mut w, 256)?;
                break;
            }
            if token >= 29 {
                return None;
            }
            lit.write(&mut w, 257 + token)?;
            let a = if LE[token] > 0 {
                getbyte(s[6], &mut pos[6])? as u32
            } else {
                0
            };
            if a >= 1 << LE[token] {
                return None;
            }
            w.add(a, LE[token]);
            let di = getbyte(s[5], &mut pos[5])? as usize;
            if di >= 30 {
                return None;
            }
            dist.as_ref()?.write(&mut w, di)?;
            let mut b = if DE[di] > 0 {
                getbyte(s[7], &mut pos[7])? as u32
            } else {
                0
            };
            if DE[di] > 8 {
                b |= (getbyte(s[8], &mut pos[8])? as u32) << 8
            }
            if b >= 1 << DE[di] {
                return None;
            }
            w.add(b, DE[di]);
            let length = LB[token] + a as usize;
            if expanded.len().checked_add(length)? > raw {
                return None;
            }
            append_match(&mut expanded, DB[di] + b as usize, length)?;
            if w.d.len() > expected {
                return None;
            }
        }
        if last {
            break;
        }
    }
    if expanded.len() != raw
        || (1..10).any(|i| pos[i] != s[i].len())
        || pad_n > 7
        || pad_v as u32 >= 1u32 << pad_n
    {
        return None;
    }
    w.add(pad_v as u32, pad_n as usize);
    if w.n % 8 != 0 {
        return None;
    }
    let b = w.finish();
    if b.len() != expected {
        return None;
    }
    Some((b, image::crc(&expanded)))
}
fn untoken(s: &Lanes, expected: usize) -> Option<Vec<u8>> {
    let mut pos = [0usize; N];
    let mut out = Vec::with_capacity(expected);
    let members = readvar(&s[0], &mut pos[0])?;
    if members == 0 || members > 8192 {
        return None;
    }
    let mut totalraw = 0usize;
    for _ in 0..members {
        let hl = readvar(&s[0], &mut pos[0])?;
        let bl = readvar(&s[0], &mut pos[0])?;
        let raw = readvar(&s[0], &mut pos[0])?;
        totalraw = totalraw.checked_add(raw)?;
        if totalraw > PIX_CAP
            || hl < 10
            || hl.checked_add(bl)?.checked_add(8)? > expected.checked_sub(out.len())?
        {
            return None;
        }
        let pad_n = getbyte(&s[0], &mut pos[0])?;
        let pad_v = getbyte(&s[0], &mut pos[0])?;
        let h = take(&s[10], &mut pos[10], hl)?;
        if header_end(h, 0)? != h.len() {
            return None;
        }
        let footer = take(&s[10], &mut pos[10], 8)?;
        if u32le(footer, 4)? != raw {
            return None;
        }
        let mut refs: [&[u8]; N] = [&[]; N];
        for i in 1..10 {
            let n = readvar(&s[0], &mut pos[0])?;
            refs[i] = take(&s[i], &mut pos[i], n)?;
        }
        let (body, crc) = emit_body(&refs, bl, raw, pad_n, pad_v)?;
        if u32le(footer, 0)? != crc as usize {
            return None;
        }
        out.extend_from_slice(h);
        out.extend_from_slice(&body);
        out.extend_from_slice(footer);
    }
    let zeros = readvar(&s[0], &mut pos[0])?;
    if (0..N).any(|i| pos[i] != s[i].len()) || out.len().checked_add(zeros)? != expected {
        return None;
    }
    out.resize(expected, 0);
    Some(out)
}
pub(crate) struct MemberTok {
    pub hdr_len: usize,
    pub body_len: usize,
    pub raw_len: usize,
    pub pad_n: u8,
    pub pad_v: u8,
    pub ls: [Vec<u8>; 9],
}
pub(crate) fn scan_single_member(sl: &[u8]) -> Option<MemberTok> {
    let start = header_end(sl, 0)?;
    let t = scan_prefix(sl.get(start..)?)?;
    let tail = start.checked_add(t.body)?;
    let end = tail.checked_add(8)?;
    if end != sl.len() {
        return None;
    }
    let footer = sl.get(tail..end)?;
    if u32le(footer, 0)? != t.crc as usize || u32le(footer, 4)? != t.raw {
        return None;
    }
    let [_, l1, l2, l3, l4, l5, l6, l7, l8, l9, _] = t.ls;
    Some(MemberTok {
        hdr_len: start,
        body_len: t.body,
        raw_len: t.raw,
        pad_n: t.pad_n,
        pad_v: t.pad_v,
        ls: [l1, l2, l3, l4, l5, l6, l7, l8, l9],
    })
}
pub(crate) fn emit_single_member(
    hdr: &[u8],
    footer: &[u8],
    ls: &[&[u8]; 9],
    body_len: usize,
    raw_len: usize,
    pad_n: u8,
    pad_v: u8,
) -> Option<Vec<u8>> {
    if header_end(hdr, 0)? != hdr.len() || footer.len() != 8 || u32le(footer, 4)? != raw_len {
        return None;
    }
    let refs: [&[u8]; N] = [
        &[],
        ls[0],
        ls[1],
        ls[2],
        ls[3],
        ls[4],
        ls[5],
        ls[6],
        ls[7],
        ls[8],
        &[],
    ];
    let (body, crc) = emit_body(&refs, body_len, raw_len, pad_n, pad_v)?;
    if u32le(footer, 0)? != crc as usize {
        return None;
    }
    let mut out = Vec::with_capacity(hdr.len() + body.len() + 8);
    out.extend_from_slice(hdr);
    out.extend_from_slice(&body);
    out.extend_from_slice(footer);
    Some(out)
}
pub fn encode(d: &[u8], extension: &str) -> Option<Vec<u8>> {
    if !(extension.eq_ignore_ascii_case("gz") || extension.eq_ignore_ascii_case("gzip"))
        || d.get(..3) != Some(&[31, 139, 8])
    {
        return None;
    }
    let lanes = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"GZ91");
    put(&mut out, 4, d.len());
    put(&mut out, 8, image::crc(d) as usize);
    for (i, x) in lanes.iter().enumerate() {
        let mut best = ultra::encode_mode(x, if i == 2 && x.len() >= 1 << 20 { 13 } else { 2 })
            .map(|v| (1u8, v));
        if i >= 2 && i <= 8 && x.len() >= 64 {
            if let Some(v) = image::rans_encode(x, i < 8) {
                if best.as_ref().is_none_or(|(_, q)| v.len() < q.len()) {
                    best = Some((2, v));
                }
            }
        }
        let p = 16 + i * 9;
        put(&mut out, p + 1, x.len());
        let b = if let Some((k, v)) = &best {
            out[p] = *k;
            v
        } else {
            x
        };
        put(&mut out, p + 5, b.len());
        out.extend_from_slice(b);
        if out.len() >= d.len() {
            return None;
        }
    }
    let crc = image::crc(&out[HDR..]);
    put(&mut out, 12, crc as usize);
    Some(out)
}
pub fn decode(d: &[u8], expected: usize) -> R<Vec<u8>> {
    if expected < 128
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"GZ91")
        || u32le(d, 4) != Some(expected)
        || u32le(d, 12) != Some(image::crc(&d[HDR..]) as usize)
    {
        return Err("GZ91 header/checksum".into());
    }
    let mut s = lanes();
    let mut pos = HDR;
    let mut sum = 0usize;
    for i in 0..N {
        let p = 16 + i * 9;
        let raw = u32le(d, p + 1).ok_or("GZ91 raw")?;
        let z = u32le(d, p + 5).ok_or("GZ91 stored")?;
        sum = sum.checked_add(raw).ok_or("GZ91 total")?;
        if raw > CAP || sum > SUM || z > raw || z > d.len() - pos {
            return Err("GZ91 bounds".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        s[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => image::rans_decode(b, raw)?,
            _ => return Err("GZ91 lane".into()),
        };
    }
    if pos != d.len() {
        return Err("GZ91 tail".into());
    }
    let out = untoken(&s, expected).ok_or("GZ91 reconstruction")?;
    if u32le(d, 8) != Some(image::crc(&out) as usize) {
        return Err("GZ91 content CRC".into());
    }
    Ok(out)
}
