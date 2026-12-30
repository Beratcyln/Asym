// PND1: reversible PNG IDAT deflate-token channel transform.
// The exact zlib header/trailer, block header bits, symbol codes, extras,
// non-zero tail padding and PNG chunk framing/checksums are retained.
use crate::{image, ultra};
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const RAW_CAP: usize = 64 << 20;
const PIX_CAP: usize = 128 << 20;
const N: usize = 9;
const HDR: usize = 16 + N * 9;
const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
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
fn u32be(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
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
// Fast 64-bit buffered bit reader for hot Deflate extra-bit channels.
struct FastBits<'a> {
    d: &'a [u8],
    pos: usize,
    buf: u64,
    bits: usize,
}
impl<'a> FastBits<'a> {
    #[inline]
    fn full(d: &'a [u8]) -> Self {
        Self {
            d,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }
    #[inline(always)]
    fn take(&mut self, n: usize) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        if self.bits < n {
            if self.pos + 4 <= self.d.len() {
                let v = u32::from_le_bytes([
                    self.d[self.pos],
                    self.d[self.pos + 1],
                    self.d[self.pos + 2],
                    self.d[self.pos + 3],
                ]);
                self.buf |= (v as u64) << self.bits;
                self.pos += 4;
                self.bits += 32;
            } else {
                while self.bits < n && self.pos < self.d.len() {
                    self.buf |= (self.d[self.pos] as u64) << self.bits;
                    self.pos += 1;
                    self.bits += 8;
                }
                if self.bits < n {
                    return None;
                }
            }
        }
        let v = (self.buf as u32) & ((1u32 << n) - 1);
        self.buf >>= n;
        self.bits -= n;
        Some(v)
    }
    #[inline]
    fn tail_ok(&self) -> bool {
        let rem_bytes = self.d.len() - self.pos;
        rem_bytes == 0 && self.bits < 8 && self.buf == 0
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
    fn with_capacity(cap: usize) -> Self {
        Self {
            d: Vec::with_capacity(cap.saturating_add(16)),
            acc: 0,
            n: 0,
        }
    }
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
    fn flush_bytes(&mut self) {
        while self.n >= 8 {
            self.d.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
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
    code: [u32; 288],
    len: usize,
    max: usize,
}
impl Huff {
    fn from(lens: &[u8], reader: bool) -> Option<Self> {
        if lens.len() > 288 {
            return None;
        }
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
        let mut code = [0u32; 288];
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
        Some(Self {
            table,
            code,
            len: lens.len(),
            max,
        })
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
        if sym >= self.len {
            return None;
        }
        let c = self.code[sym];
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
        let mut lens = [8u8; 288];
        for i in 144..256 {
            lens[i] = 9
        }
        for i in 256..280 {
            lens[i] = 7
        }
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
    if hlit > 286 || hdist > 32 {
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
    let mut ls = [0u8; 320];
    let mut lsn = 0usize;
    let need = hlit + hdist;
    while lsn < need {
        let x = h.read(b)?;
        let (v, n) = match x {
            0..=15 => (x as u8, 1),
            16 => {
                if lsn == 0 {
                    return None;
                }
                (ls[lsn - 1], 3 + b.take(2)? as usize)
            }
            17 => (0, 3 + b.take(3)? as usize),
            18 => (0, 11 + b.take(7)? as usize),
            _ => return None,
        };
        if n > need - lsn {
            return None;
        }
        ls[lsn..lsn + n].fill(v);
        lsn += n;
    }
    if ls[256] == 0 {
        return None;
    }
    let lit = Huff::from(&ls[..hlit], reader)?;
    let dist = Huff::from(&ls[hlit..need], reader);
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
fn separate(d: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if !d.starts_with(SIG) {
        return None;
    }
    let mut meta = SIG.to_vec();
    let mut z = Vec::new();
    let mut p = 8;
    let mut chunks = 0usize;
    let mut seen = false;
    let mut closed = false;
    while p < d.len() {
        let n = u32be(d, p)?;
        let q = p.checked_add(n)?.checked_add(12)?;
        let all = d.get(p..q)?;
        chunks += 1;
        if chunks > 8192 {
            return None;
        }
        let ty = &all[4..8];
        if chunks == 1 && ty != b"IHDR" {
            return None;
        }
        if ty == b"IDAT" {
            if closed {
                return None;
            }
            seen = true;
            meta.extend_from_slice(&all[..8]);
            meta.extend_from_slice(&all[8 + n..]);
            z.extend_from_slice(&all[8..8 + n]);
        } else {
            if seen {
                closed = true
            }
            meta.extend_from_slice(all)
        }
        p = q;
        if ty == b"IEND" {
            if p != d.len() || n != 0 {
                return None;
            }
            break;
        }
    }
    if !seen || !closed || z.len() < 7 {
        return None;
    }
    Some((meta, z))
}
fn join(meta: &[u8], z: &[u8], expected: usize) -> Option<Vec<u8>> {
    if !meta.starts_with(SIG) || meta.len().checked_add(z.len())? != expected {
        return None;
    }
    let mut out = SIG.to_vec();
    let mut p = 8;
    let mut zp = 0usize;
    while p < meta.len() {
        let n = u32be(meta, p)?;
        let ty = meta.get(p + 4..p + 8)?;
        if ty == b"IDAT" {
            out.extend_from_slice(&meta[p..p + 8]);
            out.extend_from_slice(z.get(zp..zp.checked_add(n)?)?);
            zp += n;
            out.extend_from_slice(meta.get(p + 8..p + 12)?);
            p += 12;
        } else {
            let end = p.checked_add(n)?.checked_add(12)?;
            out.extend_from_slice(meta.get(p..end)?);
            p = end;
        }
    }
    (p == meta.len() && zp == z.len() && out.len() == expected).then_some(out)
}
pub(crate) fn raw_deflate_tokens(body: &[u8]) -> Option<([Vec<u8>; N], usize)> {
    raw_deflate_tokens_lim(body, CAP, PIX_CAP, RAW_CAP)
}
pub(crate) fn raw_deflate_tokens_prefix(
    body: &[u8],
    cap: usize,
    pix_cap: usize,
    raw_cap: usize,
) -> Option<([Vec<u8>; N], usize, usize)> {
    let mut r = Bits::full(body);
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    s[1] = vec![0; 6];
    let (mut lex, mut dex) = (Writer::default(), Writer::default());
    let (mut output, mut blocks) = (0usize, 0usize);
    loop {
        blocks += 1;
        if blocks > 262144 {
            return None;
        }
        let start = r.p;
        let btype_peek = {
            let mut t = Bits {
                d: r.d,
                p: r.p,
                lim: r.lim,
            };
            let last = t.take(1)? != 0;
            let kind = t.take(2)?;
            (last, kind, t.p)
        };
        if btype_peek.1 == 0 {
            r.p = btype_peek.2;
            let pad_bits = (8 - (r.p & 7)) & 7;
            let pad_val = r.take(pad_bits)?;
            let len = r.take(16)? as usize;
            let nlen = r.take(16)? as usize;
            if (len ^ nlen) != 0xffff {
                return None;
            }
            let byte_off = r.p >> 3;
            let byte_end = byte_off.checked_add(len)?;
            if byte_end > body.len() {
                return None;
            }
            r.p = byte_end << 3;
            var(&mut s[2], 0);
            s[2].push(u8::from(btype_peek.0));
            s[2].push(pad_val as u8);
            var(&mut s[2], len);
            s[3].extend_from_slice(&body[byte_off..byte_end]);
            output = output.checked_add(len)?;
            if output > pix_cap || s[3].len() > cap || s[2].len() > cap {
                return None;
            }
            if btype_peek.0 {
                break;
            }
            continue;
        }
        let (last, lit, dist) = header(&mut r, true)?;
        let end = r.p;
        var(&mut s[2], end - start);
        copy_bits(body, start, end, &mut s[2])?;
        let mut gap = 0usize;
        loop {
            let v = lit.read(&mut r)?;
            match v {
                0..=255 => {
                    s[3].push(v as u8);
                    gap += 1;
                    output += 1
                }
                256 => {
                    var(&mut s[4], gap);
                    s[5].push(255);
                    break;
                }
                257..=285 => {
                    var(&mut s[4], gap);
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
                    if distance > output {
                        return None;
                    }
                    s[5].push(l as u8);
                    s[6].push(di as u8);
                    lex.add(a, LE[l]);
                    dex.add(b, DE[di]);
                    output = output.checked_add(length)?;
                }
                _ => return None,
            }
            if output > pix_cap || s[3].len() > cap || s[4].len() > cap || s[5].len() > cap {
                return None;
            }
        }
        if last {
            break;
        }
    }
    let pad_n = (8 - (r.p & 7)) & 7;
    let pad = r.take(pad_n)?;
    let consumed = r.p >> 3;
    s[1].push(pad_n as u8);
    s[1].push(pad as u8);
    s[7] = lex.finish();
    s[8] = dex.finish();
    if s.iter().any(|v| v.len() > cap) || s.iter().map(Vec::len).sum::<usize>() > raw_cap {
        return None;
    }
    Some((s, output, consumed))
}
pub(crate) fn raw_deflate_tokens_lim(
    body: &[u8],
    cap: usize,
    pix_cap: usize,
    raw_cap: usize,
) -> Option<([Vec<u8>; N], usize)> {
    let mut r = Bits::full(body);
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    s[1] = vec![0; 6];
    let (mut lex, mut dex) = (Writer::default(), Writer::default());
    let (mut output, mut blocks) = (0usize, 0usize);
    loop {
        blocks += 1;
        if blocks > 262144 {
            return None;
        }
        let start = r.p;
        let btype_peek = {
            let mut t = Bits {
                d: r.d,
                p: r.p,
                lim: r.lim,
            };
            let last = t.take(1)? != 0;
            let kind = t.take(2)?;
            (last, kind, t.p)
        };
        if btype_peek.1 == 0 {
            r.p = btype_peek.2;
            let pad_bits = (8 - (r.p & 7)) & 7;
            let pad_val = r.take(pad_bits)?;
            let len = r.take(16)? as usize;
            let nlen = r.take(16)? as usize;
            if (len ^ nlen) != 0xffff {
                return None;
            }
            let byte_off = r.p >> 3;
            let byte_end = byte_off.checked_add(len)?;
            if byte_end > body.len() {
                return None;
            }
            r.p = byte_end << 3;
            var(&mut s[2], 0);
            s[2].push(u8::from(btype_peek.0));
            s[2].push(pad_val as u8);
            var(&mut s[2], len);
            s[3].extend_from_slice(&body[byte_off..byte_end]);
            output = output.checked_add(len)?;
            if output > pix_cap || s[3].len() > cap || s[2].len() > cap {
                return None;
            }
            if btype_peek.0 {
                break;
            }
            continue;
        }
        let (last, lit, dist) = header(&mut r, true)?;
        let end = r.p;
        var(&mut s[2], end - start);
        copy_bits(body, start, end, &mut s[2])?;
        let mut gap = 0usize;
        loop {
            let v = lit.read(&mut r)?;
            match v {
                0..=255 => {
                    s[3].push(v as u8);
                    gap += 1;
                    output += 1
                }
                256 => {
                    var(&mut s[4], gap);
                    s[5].push(255);
                    break;
                }
                257..=285 => {
                    var(&mut s[4], gap);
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
                    if distance > output {
                        return None;
                    }
                    s[5].push(l as u8);
                    s[6].push(di as u8);
                    lex.add(a, LE[l]);
                    dex.add(b, DE[di]);
                    output = output.checked_add(length)?;
                }
                _ => return None,
            }
            if output > pix_cap || s[3].len() > cap || s[4].len() > cap || s[5].len() > cap {
                return None;
            }
        }
        if last {
            break;
        }
    }
    let n = r.lim - r.p;
    if n >= 8 {
        return None;
    }
    let pad = r.take(n)?;
    s[1].push(n as u8);
    s[1].push(pad as u8);
    s[7] = lex.finish();
    s[8] = dex.finish();
    if s.iter().any(|v| v.len() > cap) || s.iter().map(Vec::len).sum::<usize>() > raw_cap {
        return None;
    }
    Some((s, output))
}
fn tokenize(d: &[u8]) -> Option<[Vec<u8>; N]> {
    let (meta, z) = separate(d)?;
    let cmf = z[0];
    let flg = z[1];
    if cmf & 15 != 8 || cmf >> 4 > 7 || flg & 32 != 0 || (cmf as u16 * 256 + flg as u16) % 31 != 0 {
        return None;
    }
    let (mut s, _) = raw_deflate_tokens(&z[2..z.len() - 4])?;
    s[0] = meta;
    s[1][..2].copy_from_slice(&z[..2]);
    s[1][2..6].copy_from_slice(&z[z.len() - 4..]);
    if s.iter().any(|v| v.len() > CAP) || s.iter().map(Vec::len).sum::<usize>() > RAW_CAP {
        return None;
    }
    Some(s)
}
fn getbyte(d: &[u8], p: &mut usize) -> Option<u8> {
    let b = *d.get(*p)?;
    *p += 1;
    Some(b)
}
pub(crate) fn raw_deflate_untoken(s: &[&[u8]; N], expected: usize) -> Option<(Vec<u8>, usize)> {
    raw_deflate_untoken_lim(s, expected, PIX_CAP)
}
pub(crate) fn raw_deflate_untoken_lim(
    s: &[&[u8]; N],
    expected: usize,
    pix_cap: usize,
) -> Option<(Vec<u8>, usize)> {
    if s[1].len() != 8 {
        return None;
    }
    let mut w = Writer::with_capacity(expected);
    let mut hp = 0;
    let (mut lp, mut gp, mut cp, mut dp) = (0usize, 0usize, 0usize, 0usize);
    let mut lex = FastBits::full(&s[7]);
    let mut dex = FastBits::full(&s[8]);
    let mut out_raw = 0usize;
    let mut blocks = 0;
    let s3 = s[3];
    let s4 = s[4];
    let s5 = s[5];
    let s6 = s[6];
    loop {
        blocks += 1;
        if blocks > 262144 {
            return None;
        }
        let bits = readvar(&s[2], &mut hp)?;
        if bits == 0 {
            let last_b = getbyte(&s[2], &mut hp)?;
            if last_b > 1 {
                return None;
            }
            let pad_val = getbyte(&s[2], &mut hp)? as u32;
            let slen = readvar(&s[2], &mut hp)?;
            if slen > 65535 {
                return None;
            }
            w.add(last_b as u32, 1);
            w.add(0, 2);
            let pad_bits = (8 - (w.n & 7)) & 7;
            if pad_val >= (1u32 << pad_bits) {
                return None;
            }
            w.add(pad_val, pad_bits);
            w.add(slen as u32 & 255, 8);
            w.add((slen as u32 >> 8) & 255, 8);
            let nslen = (!slen as u32) & 0xffff;
            w.add(nslen & 255, 8);
            w.add((nslen >> 8) & 255, 8);
            let end = lp.checked_add(slen)?;
            let raw_blk = s3.get(lp..end)?;
            lp = end;
            w.flush_bytes();
            w.d.extend_from_slice(raw_blk);
            out_raw = out_raw.checked_add(slen)?;
            if out_raw > pix_cap || w.d.len() > expected {
                return None;
            }
            if last_b != 0 {
                break;
            }
            continue;
        }
        if bits < 3 || bits > 4096 {
            return None;
        }
        let len = bits.div_ceil(8);
        let h = s[2].get(hp..hp.checked_add(len)?)?;
        hp += len;
        let mut hr = Bits::bounded(h, bits)?;
        let (last, lit, dist) = header(&mut hr, false)?;
        if hr.p != bits {
            return None;
        }
        hr.p = 0;
        while hr.p < bits {
            let n = (bits - hr.p).min(8);
            w.add(hr.take(n)?, n)
        }
        let lit_codes = &lit.code;
        let dist_h = dist.as_ref();
        loop {
            let gap = if let Some(&b0) = s4.get(gp) {
                if b0 < 128 {
                    gp += 1;
                    b0 as usize
                } else {
                    readvar(s4, &mut gp)?
                }
            } else {
                return None;
            };
            let end = lp.checked_add(gap)?;
            let l = s3.get(lp..end)?;
            if !l.is_empty() {
                let mut acc = w.acc;
                let mut wn = w.n;
                for &b in l {
                    let c = lit_codes[b as usize];
                    let cn = (c >> 16) as usize;
                    if cn == 0 {
                        return None;
                    }
                    acc |= ((c & 65535) as u64) << wn;
                    wn += cn;
                    if wn >= 32 {
                        w.d.extend_from_slice(&(acc as u32).to_le_bytes());
                        acc >>= 32;
                        wn -= 32;
                    }
                }
                w.acc = acc;
                w.n = wn;
            }
            lp = end;
            out_raw = out_raw.checked_add(gap)?;
            let token = *s5.get(cp)? as usize;
            cp += 1;
            if token == 255 {
                lit.write(&mut w, 256)?;
                break;
            }
            if token >= 29 {
                return None;
            }
            let lc = lit_codes[257 + token];
            let ln = (lc >> 16) as usize;
            if ln == 0 {
                return None;
            }
            w.add(lc & 65535, ln);
            let le_n = LE[token];
            let a = if le_n != 0 {
                let a = lex.take(le_n)?;
                w.add(a, le_n);
                a as usize
            } else {
                0
            };
            let di = *s6.get(dp)? as usize;
            dp += 1;
            if di >= 30 {
                return None;
            }
            let dc = dist_h?.code[di];
            let dn = (dc >> 16) as usize;
            if dn == 0 {
                return None;
            }
            w.add(dc & 65535, dn);
            let de_n = DE[di];
            let b = if de_n != 0 {
                let b = dex.take(de_n)?;
                w.add(b, de_n);
                b as usize
            } else {
                0
            };
            if DB[di] + b > out_raw {
                return None;
            }
            out_raw = out_raw.checked_add(LB[token] + a)?;
            if out_raw > pix_cap || w.d.len() > expected {
                return None;
            }
        }
        if last {
            break;
        }
    }
    if hp != s[2].len()
        || lp != s3.len()
        || gp != s4.len()
        || cp != s5.len()
        || dp != s6.len()
        || !lex.tail_ok()
        || !dex.tail_ok()
    {
        return None;
    }
    let n = s[1][6] as usize;
    let v = s[1][7] as u32;
    if n > 7 || v >= 1 << n {
        return None;
    }
    w.add(v, n);
    if w.n % 8 != 0 {
        return None;
    }
    Some((w.finish(), out_raw))
}
fn untoken(s: [Vec<u8>; N], expected: usize) -> Option<Vec<u8>> {
    let refs = std::array::from_fn(|i| s[i].as_slice());
    let (body, _) = raw_deflate_untoken(&refs, expected)?;
    let mut z = Vec::new();
    z.extend_from_slice(&s[1][..2]);
    z.extend_from_slice(&body);
    z.extend_from_slice(&s[1][2..6]);
    join(&s[0], &z, expected)
}
pub fn enabled(d: &[u8]) -> bool {
    d.starts_with(SIG) && std::env::var_os("ASYM_R_PNG").is_some_and(|x| x == "1")
}
pub fn encode(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() < 4096 || d.len() > CAP {
        return None;
    }
    let s = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"PND1");
    put(&mut out, 4, d.len());
    put(&mut out, 8, image::crc(d) as usize);
    for (i, x) in s.iter().enumerate() {
        let mut best = if i == 0 || i == 2 {
            ultra::encode_mode(x, 2).map(|v| (1, v))
        } else if i >= 3 {
            image::rans_encode(x, i == 3 || i == 4 || i == 5 || i == 6).map(|v| (2, v))
        } else {
            None
        };
        if i >= 3 && x.len() >= 512 {
            if let Some(v) = ultra::encode_mode(x, 2) {
                if best.as_ref().map_or(true, |(_, b)| v.len() < b.len()) {
                    best = Some((1, v));
                }
            }
        }
        let p = 16 + 9 * i;
        put(&mut out, p + 1, x.len());
        let b = if let Some((k, b)) = &best {
            out[p] = *k;
            b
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
    if expected < 4096
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"PND1")
        || u32le(d, 4) != Some(expected)
        || u32le(d, 12) != Some(image::crc(&d[HDR..]) as usize)
    {
        return Err("PND1 header/checksum".into());
    }
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    let mut pos = HDR;
    let mut total = 0usize;
    for i in 0..N {
        let p = 16 + i * 9;
        let raw = u32le(d, p + 1).ok_or("PND1 raw")?;
        let z = u32le(d, p + 5).ok_or("PND1 length")?;
        total = total.checked_add(raw).ok_or("PND1 total")?;
        if raw > CAP || total > RAW_CAP || z > raw || z > d.len() - pos {
            return Err("PND1 channel bounds".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        s[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => image::rans_decode(b, raw)?,
            _ => return Err("PND1 channel".into()),
        };
    }
    if pos != d.len() {
        return Err("PND1 tail".into());
    }
    let out = untoken(s, expected).ok_or("PND1 reconstruction")?;
    if u32le(d, 8) != Some(image::crc(&out) as usize) {
        return Err("PND1 content CRC".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_tokens_roundtrip() {
        // A fixed block with one literal and repeated length-258, distance-1.
        let mut w = Writer::default();
        w.add(1, 1);
        w.add(1, 2);
        let ls: Vec<_> = (0..288)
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
        let l = Huff::from(&ls, false).unwrap();
        let di = Huff::from(&[5; 32], false).unwrap();
        l.write(&mut w, 65).unwrap();
        for _ in 0..20000 {
            l.write(&mut w, 285).unwrap();
            di.write(&mut w, 0).unwrap()
        }
        l.write(&mut w, 256).unwrap();
        let mut z = vec![0x78, 0x01];
        z.extend_from_slice(&w.finish());
        z.extend_from_slice(&[1, 2, 3, 4]);
        let mut d = SIG.to_vec();
        fn chunk(d: &mut Vec<u8>, ty: &[u8], data: &[u8]) {
            d.extend_from_slice(&(data.len() as u32).to_be_bytes());
            d.extend_from_slice(ty);
            d.extend_from_slice(data);
            d.extend_from_slice(&[0; 4]);
        }
        chunk(&mut d, b"IHDR", &[0; 13]);
        chunk(&mut d, b"IDAT", &z[..100]);
        chunk(&mut d, b"IDAT", &z[100..]);
        chunk(&mut d, b"IEND", &[]);
        let s = tokenize(&d).unwrap();
        assert_eq!(untoken(s, d.len()).unwrap(), d);
        let p = encode(&d).unwrap();
        assert_eq!(decode(&p, d.len()).unwrap(), d);
        assert!(decode(&p[..p.len() - 1], d.len()).is_err());
    }
}
