/* JPR1 own reversible baseline JPEG entropy-token channels. No JPEG
re-encoding of pixels, external codec, or lossy operation. */
use crate::ultra;
#[path = "progressive.rs"]
mod progressive;
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const RAW_CAP: usize = 64 << 20;
const CHANNELS: usize = 18;
const HDR: usize = 20 + CHANNELS * 9;
pub(crate) fn crc(d: &[u8]) -> u32 {
    crate::match9::crc(d)
}
fn be16(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn le32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn put(d: &mut [u8], p: usize, n: usize) {
    d[p..p + 4].copy_from_slice(&(n as u32).to_le_bytes())
}
const SCALE: u32 = 12;
const TOT: usize = 1 << SCALE;
const RANS_L: u32 = 1 << 23;
const fn reciprocals() -> [u64; TOT + 1] {
    let mut a = [0; TOT + 1];
    let mut f = 1;
    while f <= TOT {
        a[f] = (1u64 << 32) / f as u64;
        f += 1;
    }
    a
}
static RECIP: [u64; TOT + 1] = reciprocals();
#[inline]
fn exact_div(x: u32, f: u32) -> u32 {
    let q = ((x as u64 * RECIP[f as usize]) >> 32) as u32;
    q + ((x - q * f >= f) as u32)
}

fn read32(d: &[u8], p: usize) -> R<usize> {
    let b = d.get(p..p + 4).ok_or("LZM9 truncated integer")?;
    Ok(u32::from_le_bytes(b.try_into().unwrap()) as usize)
}
fn var(out: &mut Vec<u8>, mut v: usize) {
    while v >= 128 {
        out.push((v as u8) | 128);
        v >>= 7
    }
    out.push(v as u8)
}
fn varlen(v: usize) -> usize {
    (usize::BITS as usize - v.leading_zeros() as usize)
        .max(1)
        .div_ceil(7)
}
fn getvar(d: &[u8], p: &mut usize) -> R<usize> {
    let mut v = 0u32;
    for i in 0..5 {
        let b = *d.get(*p).ok_or("LZM9 truncated varint")?;
        *p += 1;
        if i == 4 && b > 15 {
            return Err("LZM9 varint overflow".into());
        }
        v |= ((b & 127) as u32) << (7 * i);
        if b & 128 == 0 {
            if i > 0 && b == 0 {
                return Err("LZM9 noncanonical varint".into());
            }
            return Ok(v as usize);
        }
    }
    Err("LZM9 varint overflow".into())
}

struct Model {
    f: [u16; 256],
    start: [u16; 256],
}
fn model(h: &[u32; 256]) -> Model {
    let total: u64 = h.iter().map(|&x| x as u64).sum();
    let active = h.iter().filter(|&&x| x != 0).count();
    assert!(total != 0);
    let room = (TOT - active) as u64;
    let mut f = [0u16; 256];
    let mut remainders = Vec::with_capacity(active);
    let mut sum = 0;
    for (i, &n) in h.iter().enumerate() {
        if n != 0 {
            let q = (n as u64) * room;
            f[i] = (1 + q / total) as u16;
            sum += f[i] as usize;
            remainders.push((q % total, i));
        }
    }
    remainders.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, i) in remainders.iter().take(TOT - sum) {
        f[i] += 1
    }
    let mut start = [0u16; 256];
    let mut sum = 0;
    for i in 0..256 {
        start[i] = sum as u16;
        sum += f[i] as usize
    }
    assert_eq!(sum, TOT);
    Model { f, start }
}
fn model_bytes(m: &Model) -> Vec<u8> {
    let active = m.f.iter().filter(|&&x| x != 0).count();
    let mut v = Vec::new();
    var(&mut v, active);
    let mut left = active;
    for i in 0..256 {
        if m.f[i] > 0 {
            v.push(i as u8);
            left -= 1;
            if left > 0 {
                var(&mut v, m.f[i] as usize)
            }
        }
    }
    v
}
fn cost(h: &[u32; 256], m: &Model) -> f64 {
    static LOG: std::sync::OnceLock<[f64; TOT + 1]> = std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| {
        std::array::from_fn(|f| {
            if f == 0 {
                0.0
            } else {
                SCALE as f64 - (f as f64).log2()
            }
        })
    });
    h.iter()
        .zip(m.f.iter())
        .filter(|(&n, _)| n != 0)
        .map(|(&n, &f)| n as f64 * log[f as usize])
        .sum()
}
fn model_wire_len(m: &Model) -> usize {
    let active = m.f.iter().filter(|&&x| x != 0).count();
    let mut left = active;
    let mut n = varlen(active) + active;
    for &f in &m.f {
        if f > 0 {
            left -= 1;
            if left > 0 {
                n += varlen(f as usize)
            }
        }
    }
    n
}
fn read_table(d: &[u8], p: &mut usize) -> R<Box<[u32; TOT]>> {
    let n = getvar(d, p)?;
    if n == 0 || n > 256 {
        return Err("LZM9 model count".into());
    }
    let mut table = Box::new([0u32; TOT]);
    let mut last = None;
    let mut sum = 0usize;
    for i in 0..n {
        let c = *d.get(*p).ok_or("LZM9 model symbol")? as usize;
        *p += 1;
        if last.is_some_and(|x| c <= x) {
            return Err("LZM9 model order".into());
        }
        last = Some(c);
        let f = if i + 1 == n { TOT - sum } else { getvar(d, p)? };
        if f == 0 || f > TOT - sum {
            return Err("LZM9 frequency bounds".into());
        }
        for j in 0..f {
            table[sum + j] = (((f - 1) as u32) << 20) | ((j as u32) << 8) | c as u32;
        }
        sum += f;
    }
    if sum != TOT {
        return Err("LZM9 frequency sum".into());
    }
    Ok(table)
}
fn rans_frame(d: &[u8], global: &Model, contexts: &[Option<Model>]) -> Vec<u8> {
    let mut out = vec![if contexts.is_empty() { 0 } else { 1 }];
    out.extend_from_slice(&model_bytes(global));
    if !contexts.is_empty() {
        let count = contexts.iter().filter(|m| m.is_some()).count();
        var(&mut out, count);
        for (c, m) in contexts.iter().enumerate() {
            if let Some(m) = m {
                out.push(c as u8);
                out.extend_from_slice(&model_bytes(m));
            }
        }
    }
    let mut x = [RANS_L; 4];
    let mut rev = Vec::with_capacity(d.len() / 2);
    for i in (0..d.len()).rev() {
        let m = if i > 0 && !contexts.is_empty() {
            contexts[d[i - 1] as usize].as_ref().unwrap_or(global)
        } else {
            global
        };
        let sym = d[i] as usize;
        let f = m.f[sym] as u32;
        let c = m.start[sym] as u32;
        let state = &mut x[i & 3];
        let lim = ((RANS_L >> SCALE) << 8) * f;
        while *state >= lim {
            rev.push(*state as u8);
            *state >>= 8
        }
        let q = exact_div(*state, f);
        *state = (q << SCALE) + (*state - q * f) + c;
    }
    for state in x {
        out.extend_from_slice(&state.to_le_bytes())
    }
    out.extend(rev.into_iter().rev());
    out
}
pub(crate) fn rans_encode(d: &[u8], order1: bool) -> Option<Vec<u8>> {
    if d.len() < 64 {
        return None;
    }
    let mut h = [0u32; 256];
    for &b in d {
        h[b as usize] += 1
    }
    let global = model(&h);
    let base = cost(&h, &global) + 8.0 * (model_wire_len(&global) + 17) as f64;
    let mut contexts: Vec<Option<Model>> = Vec::new();
    let mut best = base;
    if order1 && d.len() >= 4096 {
        let mut hs = vec![[0u32; 256]; 256];
        for i in 1..d.len() {
            hs[d[i - 1] as usize][d[i] as usize] += 1
        }
        contexts = (0..256).map(|_| None).collect();
        let mut savings = 0.;
        for (c, h) in hs.iter().enumerate() {
            let n: u32 = h.iter().sum();
            if n < 96 {
                continue;
            }
            let m = model(h);
            let gain = cost(h, &global) - cost(h, &m) - 8.0 * (model_wire_len(&m) + 2) as f64;
            if gain > 16.0 {
                savings += gain;
                contexts[c] = Some(m)
            }
        }
        if savings > 64.0 {
            best -= savings - 16.
        } else {
            contexts.clear()
        }
    }
    if best / 8.0 + 8.0 >= d.len() as f64 {
        return None;
    }
    let v = rans_frame(d, &global, &contexts);
    (v.len() < d.len()).then_some(v)
}
pub(crate) fn rans_decode(d: &[u8], n: usize) -> R<Vec<u8>> {
    if n == 0 || n > CAP * 2 {
        return Err("LZM9 rANS size".into());
    }
    let mode = *d.first().ok_or("LZM9 rANS header")?;
    if mode > 1 {
        return Err("LZM9 rANS mode".into());
    }
    let mut p = 1;
    let global = read_table(d, &mut p)?;
    let mut contexts: Vec<Option<Box<[u32; TOT]>>> = (0..256).map(|_| None).collect();
    if mode == 1 {
        let count = getvar(d, &mut p)?;
        if count == 0 || count > 256 {
            return Err("LZM9 context count".into());
        }
        let mut last = None;
        for _ in 0..count {
            let c = *d.get(p).ok_or("LZM9 context id")? as usize;
            p += 1;
            if last.is_some_and(|x| c <= x) {
                return Err("LZM9 context order".into());
            }
            last = Some(c);
            contexts[c] = Some(read_table(d, &mut p)?);
        }
    }
    let mut x = [0u32; 4];
    for s in &mut x {
        *s = read32(d, p)? as u32;
        p += 4;
        if *s < RANS_L || *s >= (RANS_L << 8) {
            return Err("LZM9 rANS state".into());
        }
    }
    #[inline(always)]
    fn symbol(s: &mut u32, t: &[u32; TOT], d: &[u8], p: &mut usize) -> R<u8> {
        let v = t[(*s & (TOT as u32 - 1)) as usize];
        *s = ((v >> 20) + 1) * (*s >> SCALE) + ((v >> 8) & (TOT as u32 - 1));
        if *s < RANS_L {
            *s = (*s << 8) | (*d.get(*p).ok_or("LZM9 rANS truncated")? as u32);
            *p += 1;
            if *s < RANS_L {
                *s = (*s << 8) | (*d.get(*p).ok_or("LZM9 rANS truncated")? as u32);
                *p += 1;
            }
        }
        Ok(v as u8)
    }
    let mut out = Vec::with_capacity(n);
    if mode == 0 {
        for _ in 0..n / 4 {
            let a = symbol(&mut x[0], &global, d, &mut p)?;
            let b = symbol(&mut x[1], &global, d, &mut p)?;
            let c = symbol(&mut x[2], &global, d, &mut p)?;
            let e = symbol(&mut x[3], &global, d, &mut p)?;
            out.extend_from_slice(&[a, b, c, e]);
        }
        for i in 0..n % 4 {
            out.push(symbol(&mut x[i], &global, d, &mut p)?);
        }
    } else {
        let mut prev = 0;
        for i in 0..n {
            let t = if i > 0 {
                contexts[prev as usize].as_deref().unwrap_or(&global)
            } else {
                &global
            };
            prev = symbol(&mut x[i & 3], t, d, &mut p)?;
            out.push(prev);
        }
    }
    if p != d.len() || x.iter().any(|&s| s != RANS_L) {
        return Err("LZM9 rANS terminal".into());
    }
    Ok(out)
}

struct Huff {
    table: Box<[u16]>,
    code: [u16; 256],
    len: [u8; 256],
}
impl Huff {
    fn new(count: &[u8], symbols: &[u8], read: bool) -> Option<Self> {
        if count.len() != 16 || symbols.is_empty() || symbols.len() > 256 {
            return None;
        }
        let mut table = vec![0u16; if read { 65536 } else { 0 }].into_boxed_slice();
        let mut code = [0u16; 256];
        let mut len = [0u8; 256];
        let mut c = 0u32;
        let mut at = 0usize;
        for l in 1..=16 {
            let k = count[l - 1] as usize;
            if c + k as u32 > 1u32 << l {
                return None;
            }
            for _ in 0..k {
                let sym = *symbols.get(at)? as usize;
                at += 1;
                if len[sym] != 0 {
                    return None;
                }
                len[sym] = l as u8;
                code[sym] = c as u16;
                let start = (c << (16 - l)) as usize;
                let end = ((c + 1) << (16 - l)) as usize;
                if read {
                    table[start..end].fill(((l as u16) << 8) | sym as u16);
                }
                c += 1;
            }
            c <<= 1;
        }
        if at != symbols.len() {
            return None;
        }
        Some(Self { table, code, len })
    }
    #[inline]
    fn read(&self, b: &mut Bits) -> Option<u8> {
        let v = self.table[b.peek16()? as usize];
        let n = (v >> 8) as usize;
        if n == 0 || !b.advance(n) {
            return None;
        }
        Some(v as u8)
    }
    #[inline]
    fn write(&self, b: &mut Writer, s: u8) -> Option<()> {
        let n = self.len[s as usize];
        if n == 0 {
            return None;
        }
        b.push(self.code[s as usize] as u32, n as usize);
        Some(())
    }
}
#[derive(Clone, Copy)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
}
#[derive(Clone, Copy)]
struct Block {
    dc: usize,
    ac: usize,
    group: usize,
}
struct Plan {
    header: usize,
    mcus: usize,
    pattern: Vec<Block>,
    huff: [Option<Huff>; 8],
}
fn parse_header(d: &[u8], read: bool) -> Option<Plan> {
    if !d.starts_with(&[255, 216, 255]) {
        return None;
    }
    let (mut p, mut segments) = (2usize, 0usize);
    let mut comps = Vec::<Comp>::new();
    let (mut width, mut height) = (0usize, 0usize);
    let mut huff: [Option<Huff>; 8] = std::array::from_fn(|_| None);
    loop {
        if d.get(p) != Some(&255) {
            return None;
        }
        while d.get(p) == Some(&255) {
            p += 1
        }
        let m = *d.get(p)?;
        p += 1;
        segments += 1;
        if segments > 4096 || m == 0 || m == 216 || m == 217 || m == 1 || (208..=215).contains(&m) {
            return None;
        }
        let len = be16(d, p)?;
        if len < 2 {
            return None;
        }
        let end = p.checked_add(len)?;
        let s = d.get(p + 2..end)?;
        p = end;
        match m {
            192 => {
                if !comps.is_empty() || s.len() < 6 || s[0] != 8 {
                    return None;
                }
                height = be16(s, 1)?;
                width = be16(s, 3)?;
                let n = s[5] as usize;
                if !(1..=4).contains(&n) || s.len() != 6 + n * 3 || width == 0 || height == 0 {
                    return None;
                }
                for i in 0..n {
                    let id = s[6 + i * 3];
                    let h = (s[7 + i * 3] >> 4) as usize;
                    let v = (s[7 + i * 3] & 15) as usize;
                    if !(1..=4).contains(&h)
                        || !(1..=4).contains(&v)
                        || comps.iter().any(|c| c.id == id)
                    {
                        return None;
                    }
                    comps.push(Comp { id, h, v })
                }
            }
            193..=195 | 197..=199 | 201..=203 | 205..=207 => return None,
            196 => {
                let mut q = 0;
                while q < s.len() {
                    let id = *s.get(q)?;
                    q += 1;
                    if id >> 4 > 1 || id & 15 > 3 {
                        return None;
                    }
                    let counts = s.get(q..q + 16)?;
                    q += 16;
                    let n: usize = counts.iter().map(|&x| x as usize).sum();
                    let syms = s.get(q..q + n)?;
                    q += n;
                    huff[(id >> 4) as usize * 4 + (id & 15) as usize] =
                        Some(Huff::new(counts, syms, read)?);
                }
            }
            221 => {
                if s.len() != 2 || be16(s, 0)? != 0 {
                    return None;
                }
            }
            218 => {
                let n = *s.first()? as usize;
                if comps.is_empty()
                    || n != comps.len()
                    || s.len() != 1 + 2 * n + 3
                    || s[1 + 2 * n..] != [0, 63, 0]
                {
                    return None;
                }
                let maxh = comps.iter().map(|c| c.h).max()?;
                let maxv = comps.iter().map(|c| c.v).max()?;
                let mut pattern = Vec::new();
                let mut seen = [false; 4];
                let mcus = if n == 1 {
                    width.div_ceil(8).checked_mul(height.div_ceil(8))?
                } else {
                    width
                        .div_ceil(8 * maxh)
                        .checked_mul(height.div_ceil(8 * maxv))?
                };
                for i in 0..n {
                    let id = s[1 + 2 * i];
                    let j = comps.iter().position(|c| c.id == id)?;
                    if seen[j] {
                        return None;
                    }
                    seen[j] = true;
                    let tab = s[2 + 2 * i];
                    let dc = (tab >> 4) as usize;
                    let ac = (tab & 15) as usize + 4;
                    if dc >= 4 || ac >= 8 || huff[dc].is_none() || huff[ac].is_none() {
                        return None;
                    }
                    let blocks = if n == 1 { 1 } else { comps[j].h * comps[j].v };
                    for _ in 0..blocks {
                        pattern.push(Block {
                            dc,
                            ac,
                            group: usize::from(j != 0),
                        })
                    }
                }
                if pattern.is_empty()
                    || pattern.len() > 16
                    || mcus.checked_mul(pattern.len())? > 4_000_000
                {
                    return None;
                }
                return Some(Plan {
                    header: p,
                    mcus,
                    pattern,
                    huff,
                });
            }
            _ => {}
        }
    }
}
/// Unstuff entropy bytes. Only single baseline scan with EOI, optional
/// fill bytes/<=3 trailing zero bytes. Restarts/multiple scans fallback.
fn unstuff(d: &[u8], p: usize) -> Option<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(d.len() - p);
    let mut i = p;
    while i < d.len() {
        let x = d[i];
        if x != 255 {
            out.push(x);
            i += 1;
            continue;
        }
        if d.get(i + 1) == Some(&0) {
            out.push(255);
            i += 2;
            continue;
        }
        let mut q = i + 1;
        while d.get(q) == Some(&255) {
            q += 1
        }
        if d.get(q) != Some(&217) || d.len() - q - 1 > 3 || d[q + 1..].iter().any(|&x| x != 0) {
            return None;
        }
        return Some((out, i));
    }
    None
}
fn tail_ok(d: &[u8]) -> bool {
    if d.first() != Some(&255) {
        return false;
    }
    let mut p = 0;
    while d.get(p) == Some(&255) {
        p += 1
    }
    d.get(p) == Some(&217) && d.len() - p - 1 <= 3 && d[p + 1..].iter().all(|&x| x == 0)
}
struct Bits {
    d: Vec<u8>,
    pos: usize,
    n: usize,
}
impl Bits {
    fn new(mut d: Vec<u8>) -> Self {
        let n = d.len() * 8;
        d.extend_from_slice(&[0; 3]);
        Self { d, pos: 0, n }
    }
    #[inline]
    fn peek16(&self) -> Option<u16> {
        if self.pos >= self.n {
            return None;
        }
        let p = self.pos >> 3;
        let x = unsafe {
            u32::from_be(std::ptr::read_unaligned(
                self.d.as_ptr().add(p) as *const u32
            ))
        };
        Some(((x << (self.pos & 7)) >> 16) as u16)
    }
    #[inline]
    fn advance(&mut self, n: usize) -> bool {
        if n > self.n - self.pos {
            return false;
        }
        self.pos += n;
        true
    }
    #[inline]
    fn read(&mut self, n: usize) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        let x = (self.peek16()? >> (16 - n)) as u32;
        if !self.advance(n) {
            return None;
        }
        Some(x)
    }
    fn remaining(&self) -> usize {
        self.n - self.pos
    }
    fn zero_tail(&mut self) -> bool {
        let n = self.remaining();
        n < 8 && self.read(n) == Some(0)
    }
}
#[derive(Default)]
struct Writer {
    d: Vec<u8>,
    acc: u64,
    n: usize,
}
impl Writer {
    #[inline]
    fn push(&mut self, v: u32, n: usize) {
        if n == 0 {
            return;
        }
        self.acc = (self.acc << n) | v as u64;
        self.n += n;
        let bytes = self.n >> 3;
        self.n &= 7;
        if bytes != 0 {
            let pos = self.d.len();
            if self.d.capacity() - pos < 4 {
                self.d.reserve(4)
            }
            // Every caller pushes at most 26 bits, plus <=7 buffered: at most 4 emitted bytes.
            // Reserve four writable bytes, initialize all, then publish only emitted count.
            let v = ((self.acc >> self.n) as u32) << (32 - bytes * 8);
            unsafe {
                std::ptr::write_unaligned(self.d.as_mut_ptr().add(pos) as *mut u32, v.to_be());
                self.d.set_len(pos + bytes);
            }
        }
        self.acc &= (1u64 << self.n) - 1;
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n != 0 {
            self.d.push((self.acc << (8 - self.n)) as u8)
        }
        self.d
    }
}
#[inline]
fn band(k: usize) -> usize {
    if k <= 5 {
        0
    } else if k <= 20 {
        1
    } else {
        2
    }
}
fn tokenize(d: &[u8]) -> Option<([Vec<u8>; CHANNELS], usize, u32)> {
    let plan = parse_header(d, true)?;
    let (raw, tail) = unstuff(d, plan.header)?;
    let blocks = plan.mcus.checked_mul(plan.pattern.len())?;
    if blocks.checked_mul(2)? > raw.len() * 8 {
        return None;
    }
    let mut bits = Bits::new(raw);
    let mut streams: [Vec<u8>; CHANNELS] = std::array::from_fn(|_| Vec::new());
    streams[0] = d[..plan.header].to_vec();
    streams[1] = d[tail..].to_vec();
    let mut amp: [Writer; 8] = std::array::from_fn(|_| Writer::default());
    for _ in 0..plan.mcus {
        for b in &plan.pattern {
            let dc = plan.huff[b.dc].as_ref()?.read(&mut bits)?;
            if dc > 11 {
                return None;
            }
            streams[2 + b.group].push(dc);
            amp[b.group].push(bits.read(dc as usize)?, dc as usize);
            let mut k = 1usize;
            while k < 64 {
                let i = 2 + b.group * 3 + band(k);
                let sym = plan.huff[b.ac].as_ref()?.read(&mut bits)?;
                streams[2 + i].push(sym);
                if sym == 0 {
                    break;
                }
                let run = (sym >> 4) as usize;
                let n = (sym & 15) as usize;
                if n == 0 {
                    if sym != 0xf0 || k + 16 > 64 {
                        return None;
                    }
                    k += 16;
                    continue;
                }
                if n > 10 || k + run >= 64 {
                    return None;
                }
                k += run + 1;
                amp[i].push(bits.read(n)?, n);
            }
        }
    }
    let pad = bits.remaining();
    if pad >= 8 {
        return None;
    }
    let pv = bits.read(pad)?;
    for (i, w) in amp.into_iter().enumerate() {
        streams[10 + i] = w.finish()
    }
    if streams.iter().any(|x| x.len() > CAP)
        || streams.iter().map(Vec::len).sum::<usize>() > RAW_CAP
    {
        return None;
    }
    Some((streams, pad, pv))
}
fn untoken(
    mut streams: [Vec<u8>; CHANNELS],
    pad: usize,
    pv: u32,
    expected: usize,
) -> Option<Vec<u8>> {
    let plan = parse_header(&streams[0], false)?;
    if plan.header >= expected
        || plan.header != streams[0].len()
        || !tail_ok(&streams[1])
        || pad >= 8
        || pv >= 1u32 << pad
    {
        return None;
    }
    let mut cursors = [0usize; 8];
    let mut amp: [Bits; 8] =
        std::array::from_fn(|i| Bits::new(std::mem::take(&mut streams[10 + i])));
    let mut raw = Writer {
        d: Vec::with_capacity(expected),
        ..Writer::default()
    };
    #[inline]
    fn token(s: &[Vec<u8>; CHANNELS], c: &mut [usize; 8], i: usize) -> Option<u8> {
        let v = *s[2 + i].get(c[i])?;
        c[i] += 1;
        Some(v)
    }
    for _ in 0..plan.mcus {
        for b in &plan.pattern {
            let dc = token(&streams, &mut cursors, b.group)?;
            if dc > 11 {
                return None;
            }
            let h = plan.huff[b.dc].as_ref()?;
            let l = h.len[dc as usize] as usize;
            if l == 0 {
                return None;
            }
            let n = dc as usize;
            raw.push(
                ((h.code[dc as usize] as u32) << n) | amp[b.group].read(n)?,
                l + n,
            );
            let mut k = 1usize;
            while k < 64 {
                let i = 2 + b.group * 3 + band(k);
                let sym = token(&streams, &mut cursors, i)?;
                let h = plan.huff[b.ac].as_ref()?;
                let l = h.len[sym as usize] as usize;
                if l == 0 {
                    return None;
                }
                let code = h.code[sym as usize] as u32;
                if sym == 0 {
                    raw.push(code, l);
                    break;
                }
                let run = (sym >> 4) as usize;
                let n = (sym & 15) as usize;
                if n == 0 {
                    if sym != 0xf0 || k + 16 > 64 {
                        return None;
                    }
                    raw.push(code, l);
                    k += 16;
                    continue;
                }
                if n > 10 || k + run >= 64 {
                    return None;
                }
                k += run + 1;
                raw.push((code << n) | amp[i].read(n)?, l + n);
            }
            if raw.d.len() > expected {
                return None;
            }
        }
    }
    for i in 0..8 {
        if cursors[i] != streams[2 + i].len() || !amp[i].zero_tail() {
            return None;
        }
    }
    raw.push(pv, pad);
    if raw.n != 0 {
        return None;
    }
    let entropy = raw.finish();
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(&streams[0]);
    for b in entropy {
        if out.len() >= expected {
            return None;
        }
        out.push(b);
        if b == 255 {
            if out.len() >= expected {
                return None;
            }
            out.push(0)
        }
    }
    if streams[1].len() != expected - out.len() {
        return None;
    }
    out.extend_from_slice(&streams[1]);
    Some(out)
}
/// Own ULZ2/6 on homogeneous channels, exact raw fallback. New JPR1 frame.
/// Returns None on unsupported JPEG, size expansion, or bounded parse failure.
pub fn encode(d: &[u8]) -> Option<Vec<u8>> {
    if crate::png::enabled(d) {
        crate::png::encode(d)
    } else if crate::ziproute::enabled(d) {
        crate::ziproute::encode(d)
    } else if crate::pdfroute::enabled(d) {
        crate::pdfroute::encode(d)
    } else {
        encode_mode(d, 2)
    }
}
pub(crate) fn encode_progressive(d: &[u8]) -> Option<Vec<u8>> {
    progressive::encode(d)
}
pub fn encode_mode(d: &[u8], mode: u8) -> Option<Vec<u8>> {
    if d.len() < 4096 || d.len() > CAP || !(1..=2).contains(&mode) {
        return None;
    }
    let (streams, pad, pv) = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"JPR1");
    put(&mut out, 4, d.len());
    put(&mut out, 8, crc(d) as usize);
    out[16] = pad as u8;
    out[17] = pv as u8;
    for (i, x) in streams.iter().enumerate() {
        let (z, kind) = if i < 2 {
            (ultra::encode_mode(x, 2), 1)
        } else {
            (rans_encode(x, mode == 2 && i < 10), 2)
        };
        let p = 20 + i * 9;
        out[p] = if z.is_some() { kind } else { 0 };
        put(&mut out, p + 1, x.len());
        let b = z.as_deref().unwrap_or(x);
        put(&mut out, p + 5, b.len());
        out.extend_from_slice(b);
        if out.len() >= d.len() {
            return None;
        }
    }
    let check = crc(&out[HDR..]);
    put(&mut out, 12, check as usize);
    Some(out)
}
pub fn decode(d: &[u8], expected: usize) -> R<Vec<u8>> {
    if d.starts_with(b"JPP1") {
        return progressive::decode(d, expected);
    }
    if d.starts_with(b"PND1") {
        return crate::png::decode(d, expected);
    }
    if d.starts_with(b"ZPD1") {
        return crate::ziproute::decode(d, expected);
    }
    if d.starts_with(b"PDF1") {
        return crate::pdfroute::decode(d, expected);
    }
    if expected < 4096
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"JPR1")
        || le32(d, 4) != Some(expected)
        || d[18..20] != [0; 2]
        || crc(&d[HDR..]) as usize != le32(d, 12).unwrap_or(usize::MAX)
    {
        return Err("JPR1 header/checksum".into());
    }
    let pad = d[16] as usize;
    let pv = d[17] as u32;
    if pad >= 8 || pv >= 1u32 << pad {
        return Err("JPR1 pad".into());
    }
    let mut streams: [Vec<u8>; CHANNELS] = std::array::from_fn(|_| Vec::new());
    let mut pos = HDR;
    let mut total = 0usize;
    for i in 0..CHANNELS {
        let p = 20 + i * 9;
        let raw = le32(d, p + 1).ok_or("JPR1 raw")?;
        let z = le32(d, p + 5).ok_or("JPR1 stored")?;
        total = total.checked_add(raw).ok_or("JPR1 total")?;
        if raw > CAP || total > RAW_CAP || z > d.len() - pos || z > raw {
            return Err("JPR1 channel cap".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        streams[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => rans_decode(b, raw)?,
            _ => return Err("JPR1 channel mode".into()),
        };
    }
    if pos != d.len() {
        return Err("JPR1 trailing".into());
    }
    let out = untoken(streams, pad, pv, expected).ok_or("JPR1 entropy reconstruction")?;
    if crc(&out) as usize != le32(d, 8).unwrap_or(usize::MAX) {
        return Err("JPR1 content CRC".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn seg(d: &mut Vec<u8>, m: u8, p: &[u8]) {
        d.extend_from_slice(&[255, m]);
        d.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes());
        d.extend_from_slice(p)
    }
    fn jpeg_fixture() -> Vec<u8> {
        let mut d = vec![255, 216];
        seg(&mut d, 225, &vec![0; 5000]);
        let mut q = vec![0];
        q.extend(vec![1; 64]);
        seg(&mut d, 219, &q);
        seg(&mut d, 192, &[8, 0, 128, 0, 128, 1, 1, 0x11, 0]);
        let mut h = vec![0, 1];
        h.extend_from_slice(&[0; 15]);
        h.push(0);
        h.extend_from_slice(&[16, 1]);
        h.extend_from_slice(&[0; 15]);
        h.push(0);
        seg(&mut d, 196, &h);
        seg(&mut d, 218, &[1, 1, 0, 0, 63, 0]);
        d.extend_from_slice(&[0; 64]);
        d.extend_from_slice(&[255, 217]);
        d
    }
    #[test]
    fn fixture_exact() {
        let d = jpeg_fixture();
        for mode in 1..=2 {
            let v = encode_mode(&d, mode).unwrap();
            assert_eq!(decode(&v, d.len()).unwrap(), d);
            assert!(decode(&v[..v.len() - 1], d.len()).is_err());
            let mut bad = v.clone();
            bad.push(0);
            assert!(decode(&bad, d.len()).is_err());
        }
    }
    #[test]
    fn malformed_frames() {
        let d = jpeg_fixture();
        let v = encode(&d).unwrap();
        for p in [
            0,
            4,
            8,
            12,
            16,
            17,
            18,
            20,
            21,
            25,
            29,
            HDR - 1,
            v.len() - 1,
        ] {
            let mut x = v.clone();
            x[p] ^= 255;
            assert!(decode(&x, d.len()).is_err());
        }
        for p in [HDR, HDR + 1, v.len() - 1] {
            let mut x = v.clone();
            x[p] ^= 255;
            let c = crc(&x[HDR..]);
            put(&mut x, 12, c as usize);
            assert!(decode(&x, d.len()).is_err());
        }
    }
    #[test]
    fn unsupported() {
        let mut d = jpeg_fixture();
        let i = d.windows(2).position(|x| x == [255, 192]).unwrap();
        d[i + 1] = 194;
        assert!(encode(&d).is_none());
        for n in [0, 1, 2, 10, 100] {
            assert!(encode(&d[..n]).is_none())
        }
    }
}
