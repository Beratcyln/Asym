//! Asym M1: bounded, independent adaptive binary range model.
const CAP: usize = 16 << 20;
const TOP: u32 = 1 << 24;
const TABLE: usize = 1 << 19;
#[derive(Clone, Copy)]
struct Cell {
    tag: u32,
    p: u16,
    n: u16,
}
impl Cell {
    const EMPTY: Self = Self {
        tag: 0,
        p: 2048,
        n: 0,
    };
    #[inline]
    fn get(&mut self, tag: u32) -> (u32, u32) {
        if self.tag != tag {
            *self = Self { tag, p: 2048, n: 0 }
        }
        (self.p as u32, self.n as u32)
    }
    #[inline]
    fn learn(&mut self, b: u8) {
        let p = self.p as i32;
        let t = if b == 0 { 4095 } else { 1 };
        let s = if self.n < 8 {
            2
        } else if self.n < 32 {
            4
        } else {
            5
        };
        self.p = (p + ((t - p) >> s)).clamp(1, 4095) as u16;
        self.n = self.n.saturating_add(1)
    }
}
#[inline]
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}
struct Model {
    o0: [Cell; 256],
    o1: Vec<Cell>,
    o2: Vec<Cell>,
    o4: Vec<Cell>,
    o8: Vec<Cell>,
    matched: [Cell; 256],
    last: Vec<u32>,
    ctx: u64,
}
impl Model {
    fn new() -> Self {
        Self {
            o0: [Cell::EMPTY; 256],
            o1: vec![Cell::EMPTY; 65536],
            o2: vec![Cell::EMPTY; TABLE],
            o4: vec![Cell::EMPTY; TABLE],
            o8: vec![Cell::EMPTY; TABLE],
            matched: [Cell::EMPTY; 256],
            last: vec![u32::MAX; TABLE],
            ctx: 0,
        }
    }
    fn candidate(&mut self, d: &[u8], i: usize) -> Option<(u8, usize, usize)> {
        if i < 4 {
            return None;
        }
        let k = hash(self.ctx as u32) as usize & (TABLE - 1);
        let old = self.last[k] as usize;
        self.last[k] = i as u32;
        if old >= i || old < 4 || d[old - 4..old] != d[i - 4..i] {
            return None;
        }
        let mut n = 4;
        while n < 64 && old > n && i > n && d[old - 1 - n] == d[i - 1 - n] {
            n += 1
        }
        Some((d[old], n, old))
    }
    #[inline]
    fn indices(&self, t: usize) -> [(usize, u32); 3] {
        let a = hash(((self.ctx as u32 & 65535) << 8) ^ t as u32);
        let b = hash((self.ctx as u32).rotate_left(11) ^ t as u32);
        let c = hash(
            (self.ctx as u32).rotate_left(5) ^ ((self.ctx >> 32) as u32).rotate_left(19) ^ t as u32,
        );
        [
            (a as usize & (TABLE - 1), a),
            (b as usize & (TABLE - 1), b),
            (c as usize & (TABLE - 1), c),
        ]
    }
    #[inline]
    fn predict(
        &mut self,
        t: usize,
        pos: usize,
        c: Option<(u8, usize, usize)>,
    ) -> (u32, [(usize, u32); 3], Option<usize>) {
        let ix = self.indices(t);
        let (p0, _) = self.o0[t].get(1);
        let (p1, n1) = self.o1[((self.ctx as usize & 255) << 8) | t].get(1);
        let (p2, n2) = self.o2[ix[0].0].get(ix[0].1);
        let (p4, n4) = self.o4[ix[1].0].get(ix[1].1);
        let (p8, n8) = self.o8[ix[2].0].get(ix[2].1);
        let blend = |base: u32, p: u32, n: u32, max: u32| {
            let w = n * max / (n + 5);
            (base * (256 - w) + p * w + 128) >> 8
        };
        let mut p = blend(p0, p1, n1, 220);
        p = blend(p, p2, n2, 224);
        p = blend(p, p4, n4, 236);
        p = blend(p, p8, n8, 240);
        let mi = c.and_then(|(v, n, _)| {
            if (v as usize >> (pos + 1)) != t - (1usize << (7 - pos)) {
                return None;
            }
            let e = (v as usize >> pos) & 1;
            let b = (n.ilog2().saturating_sub(2) as usize).min(5);
            Some((b * 16 + pos * 2 + e, e, b))
        });
        if let Some((k, e, b)) = mi {
            if self.matched[k].n == 0 {
                self.matched[k] = Cell {
                    tag: 1,
                    p: if e == 0 { 3800 } else { 296 },
                    n: 1,
                }
            }
            let (q, n) = self.matched[k].get(1);
            p = blend(p, q, n, if b >= 2 { 250 } else { 230 })
        }
        (p.clamp(1, 4095), ix, mi.map(|(k, _, _)| k))
    }
    #[inline]
    fn update(&mut self, t: usize, b: u8, ix: [(usize, u32); 3], mi: Option<usize>) {
        self.o0[t].learn(b);
        self.o1[((self.ctx as usize & 255) << 8) | t].learn(b);
        self.o2[ix[0].0].learn(b);
        self.o4[ix[1].0].learn(b);
        self.o8[ix[2].0].learn(b);
        if let Some(k) = mi {
            self.matched[k].learn(b)
        }
    }
    #[inline]
    fn advance(&mut self, b: u8) {
        self.ctx = (self.ctx << 8) | b as u64
    }
}
struct Enc {
    low: u64,
    r: u32,
    cache: u8,
    pending: usize,
    out: Vec<u8>,
}
impl Enc {
    fn new() -> Self {
        Self {
            low: 0,
            r: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }
    #[inline]
    fn shift(&mut self) {
        let lo = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if lo < 0xff000000 || carry != 0 {
            self.out.push(self.cache.wrapping_add(carry));
            for _ in 1..self.pending {
                self.out.push(0xffu8.wrapping_add(carry))
            }
            self.cache = (lo >> 24) as u8;
            self.pending = 0
        }
        self.pending += 1;
        self.low = (lo << 8) as u64
    }
    #[inline]
    fn put(&mut self, b: u8, p: u32) {
        let bound = (self.r >> 12) * p;
        if b == 0 {
            self.r = bound
        } else {
            self.low += bound as u64;
            self.r -= bound
        }
        while self.r < TOP {
            self.r <<= 8;
            self.shift()
        }
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift()
        }
        self.out
    }
}
struct Dec<'a> {
    code: u32,
    r: u32,
    input: &'a [u8],
    pos: usize,
}
impl<'a> Dec<'a> {
    fn new(input: &'a [u8]) -> Result<Self, String> {
        if input.len() < 5 || input[0] != 0 {
            return Err("M range header".into());
        }
        Ok(Self {
            code: u32::from_be_bytes(input[1..5].try_into().unwrap()),
            r: u32::MAX,
            input,
            pos: 5,
        })
    }
    #[inline]
    fn get(&mut self, p: u32) -> Result<u8, String> {
        let bound = (self.r >> 12) * p;
        let b = if self.code < bound {
            self.r = bound;
            0
        } else {
            self.code -= bound;
            self.r -= bound;
            1
        };
        while self.r < TOP {
            self.r <<= 8;
            self.code =
                (self.code << 8) | *self.input.get(self.pos).ok_or("M truncated range")? as u32;
            self.pos += 1
        }
        Ok(b)
    }
}
pub fn encode(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    if data.len() < 1024 || data.len() > CAP || limit <= 13 {
        return None;
    }
    let mut e = Enc::new();
    let mut m = Model::new();
    for (i, &b) in data.iter().enumerate() {
        let c = m.candidate(data, i);
        let mut t = 1usize;
        for pos in (0..8).rev() {
            let bit = (b >> pos) & 1;
            let (p, ix, mi) = m.predict(t, pos, c);
            e.put(bit, p);
            m.update(t, bit, ix, mi);
            t = t * 2 + bit as usize
        }
        m.advance(b);
        if e.out.len() + 8 >= limit {
            return None;
        }
    }
    let body = e.finish();
    if body.len() + 8 >= limit {
        return None;
    }
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend_from_slice(b"AMC1");
    v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    v.extend_from_slice(&body);
    Some(v)
}
pub fn decode(input: &[u8], size: usize) -> Result<Vec<u8>, String> {
    if size == 0
        || size > CAP
        || input.len() < 13
        || input.len() >= size
        || &input[..4] != b"AMC1"
        || u32::from_le_bytes(input[4..8].try_into().unwrap()) as usize != size
    {
        return Err("M frame geometry".into());
    }
    let mut d = Dec::new(&input[8..])?;
    let mut m = Model::new();
    let mut out = Vec::with_capacity(size);
    for i in 0..size {
        let c = m.candidate(&out, i);
        let mut t = 1usize;
        for pos in (0..8).rev() {
            let (p, ix, mi) = m.predict(t, pos, c);
            let bit = d.get(p)?;
            m.update(t, bit, ix, mi);
            t = t * 2 + bit as usize
        }
        let b = t as u8;
        out.push(b);
        m.advance(b)
    }
    if d.pos != d.input.len() {
        return Err("M trailing range bytes".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        for data in [
            b"hello adaptive contexts ".repeat(400),
            vec![0; 100000],
            (0..50000u64)
                .map(|i| ((i * i + 17) % 251) as u8)
                .collect::<Vec<u8>>(),
        ] {
            let z = encode(&data, data.len()).unwrap();
            assert_eq!(decode(&z, data.len()).unwrap(), data);
            assert!(decode(&z[..z.len() - 1], data.len()).is_err());
            let mut q = z.clone();
            q.push(0);
            assert!(decode(&q, data.len()).is_err());
        }
    }
}

// AMC2: implicit-distance exact-copy tokens. The matched position is computed
// from the identical previous context on both sides, so no distance is stored.
pub fn encode_lz(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    if data.len() < 1024 || data.len() > CAP || limit <= 13 {
        return None;
    }
    let mut e = Enc::new();
    let mut m = Model::new();
    let mut flag = [Cell::EMPTY; 8];
    let mut i = 0;
    while i < data.len() {
        let candidate = m.candidate(data, i);
        if let Some((_, back, old)) = candidate {
            let k = (back.ilog2() as usize).min(7);
            let p = flag[k].get(1).0;
            let mut len = 0;
            while i + len < data.len() && data[old + len] == data[i + len] {
                len += 1
            }
            let copy = (len >= 8) as u8;
            e.put(copy, p);
            flag[k].learn(copy);
            if copy != 0 {
                let v = (len - 7) as u32;
                let bits = v.ilog2();
                for _ in 0..bits {
                    e.put(0, 2048)
                }
                e.put(1, 2048);
                for b in (0..bits).rev() {
                    e.put(((v >> b) & 1) as u8, 2048)
                }
                for j in i..i + len {
                    if j != i {
                        m.candidate(data, j);
                    }
                    m.advance(data[j]);
                }
                i += len;
                if e.out.len() + 8 >= limit {
                    return None;
                }
                continue;
            }
        }
        let b = data[i];
        let mut t = 1usize;
        for pos in (0..8).rev() {
            let bit = (b >> pos) & 1;
            let (p, ix, mi) = m.predict(t, pos, candidate);
            e.put(bit, p);
            m.update(t, bit, ix, mi);
            t = t * 2 + bit as usize
        }
        m.advance(b);
        i += 1;
        if e.out.len() + 8 >= limit {
            return None;
        }
    }
    let body = e.finish();
    if body.len() + 8 >= limit {
        return None;
    }
    let mut out = b"AMC2".to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Some(out)
}
pub fn decode_lz(input: &[u8], size: usize) -> Result<Vec<u8>, String> {
    if size == 0
        || size > CAP
        || input.len() < 13
        || input.len() >= size
        || !input.starts_with(b"AMC2")
        || u32::from_le_bytes(input[4..8].try_into().unwrap()) as usize != size
    {
        return Err("M2 frame geometry".into());
    }
    let mut d = Dec::new(&input[8..])?;
    let mut m = Model::new();
    let mut flag = [Cell::EMPTY; 8];
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let i = out.len();
        let candidate = m.candidate(&out, i);
        if let Some((_, back, old)) = candidate {
            let k = (back.ilog2() as usize).min(7);
            let p = flag[k].get(1).0;
            let copy = d.get(p)?;
            flag[k].learn(copy);
            if copy != 0 {
                let mut bits = 0;
                while d.get(2048)? == 0 {
                    bits += 1;
                    if bits > 24 {
                        return Err("M2 match length".into());
                    }
                }
                let mut v = 1usize;
                for _ in 0..bits {
                    v = v * 2 + d.get(2048)? as usize
                }
                let len = v + 7;
                if len > size - i || old >= i {
                    return Err("M2 copy geometry".into());
                }
                for j in 0..len {
                    if j != 0 {
                        m.candidate(&out, i + j);
                    }
                    let b = out[old + j];
                    out.push(b);
                    m.advance(b)
                }
                continue;
            }
        }
        let mut t = 1usize;
        for pos in (0..8).rev() {
            let (p, ix, mi) = m.predict(t, pos, candidate);
            let bit = d.get(p)?;
            m.update(t, bit, ix, mi);
            t = t * 2 + bit as usize
        }
        let b = t as u8;
        out.push(b);
        m.advance(b)
    }
    if d.pos != d.input.len() {
        return Err("M2 trailing bytes".into());
    }
    Ok(out)
}
pub fn encode_best(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut best = encode_lz(data, limit);
    let bound = best.as_ref().map_or(limit, Vec::len);
    if let Some(z) = encode(data, bound) {
        best = Some(z)
    }
    best
}
pub fn decode_any(input: &[u8], size: usize) -> Result<Vec<u8>, String> {
    if input.starts_with(b"AMC2") {
        decode_lz(input, size)
    } else {
        decode(input, size)
    }
}
#[cfg(test)]
mod lz_tests {
    use super::*;
    #[test]
    fn lz_roundtrip() {
        let mut d = b"some text ".repeat(2000);
        d.extend((0..20000u64).map(|i| ((i * i + 3) % 251) as u8));
        d.extend_from_within(..10000);
        let a = encode_lz(&d, d.len()).unwrap();
        assert_eq!(decode_lz(&a, d.len()).unwrap(), d);
        assert!(decode_lz(&a[..a.len() - 1], d.len()).is_err());
        let mut x = a.clone();
        x.push(0);
        assert!(decode_lz(&x, d.len()).is_err());
    }
}

// PL1: context of actual reconstructed bytes, not the concatenated literal
// residual stream. Short-context backoff and aligned-source bit prediction.
// No external codec. Only literal events train probabilities; exact-copy
// tokens are recovered by LZM9, so both sides see identical context.

// The exact blend n*W/(n+6) reaches W-1 at n>=6W-6.
// A 1536-entry table therefore gives identical rounded probabilities for
// every possible u16 training count, eliminating three divisions per bit.
const fn pl_weights(w: u32) -> [u8; 1536] {
    let mut a = [0u8; 1536];
    let mut i = 0;
    while i < 1536 {
        a[i] = (i as u32 * w / (i as u32 + 6)) as u8;
        i += 1;
    }
    a
}
static PLW1: [u8; 1536] = pl_weights(232);
static PLW2: [u8; 1536] = pl_weights(240);
static PLWS: [u8; 1536] = pl_weights(218);
// Exact packed model. AVX2 computes all 3/4 independent state updates at once.
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
#[repr(transparent)]
#[derive(Clone, Copy)]
struct PlProb(u32);
impl PlProb {
    const INIT: Self = Self(2048);
    #[inline(always)]
    fn p(self) -> u32 {
        self.0 & 65535
    }
    #[inline(always)]
    fn n(self) -> u16 {
        (self.0 >> 16) as u16
    }
}
#[derive(Clone, Copy)]
struct PlTagged {
    tag: u32,
    q: PlProb,
}
#[inline(always)]
fn pl_blend(a: u32, b: PlProb, w: &[u8; 1536]) -> u32 {
    let v = w[(b.n() as usize).min(1535)] as u32;
    (((a as i32) << 8) + (b.p() as i32 - a as i32) * v as i32 + 128 >> 8) as u32
}
struct PlStep<'a> {
    root: &'a mut PlProb,
    o1: &'a mut PlProb,
    o2: &'a mut PlProb,
    src: Option<&'a mut PlProb>,
    p: u32,
}
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn pl_simd(a: u32, b: u32, c: u32, d: u32, bit: u8) -> [u32; 4] {
    let q = _mm_setr_epi32(a as i32, b as i32, c as i32, d as i32);
    let n = _mm_srli_epi32::<16>(q);
    let p = _mm_and_si128(q, _mm_set1_epi32(65535));
    let shift = _mm_add_epi32(
        _mm_set1_epi32(5),
        _mm_add_epi32(
            _mm_cmpgt_epi32(_mm_set1_epi32(32), n),
            _mm_slli_epi32::<1>(_mm_cmpgt_epi32(_mm_set1_epi32(8), n)),
        ),
    );
    let t = _mm_set1_epi32(4095 - bit as i32 * 4094);
    let np = _mm_add_epi32(p, _mm_srav_epi32(_mm_sub_epi32(t, p), shift));
    let nn = _mm_slli_epi32::<16>(_mm_min_epi32(
        _mm_add_epi32(n, _mm_set1_epi32(1)),
        _mm_set1_epi32(65535),
    ));
    std::mem::transmute(_mm_or_si128(np, nn))
}
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
unsafe fn pl_simd(a: u32, b: u32, c: u32, d: u32, bit: u8) -> [u32; 4] {
    let t = 4095i32 - (bit as i32) * 4094;
    let upd = |x: u32| -> u32 {
        let n = x >> 16;
        let p = (x & 65535) as i32;
        let shift = if n < 8 {
            2
        } else if n < 32 {
            4
        } else {
            5
        };
        let np = (p + ((t - p) >> shift)) as u32;
        (((n + 1).min(65535)) << 16) | np
    };
    [upd(a), upd(b), upd(c), upd(d)]
}
impl PlStep<'_> {
    #[inline(always)]
    fn train(self, b: u8) {
        let q = unsafe {
            pl_simd(
                self.root.0,
                self.o1.0,
                self.o2.0,
                self.src.as_ref().map_or(2048, |q| q.0),
                b,
            )
        };
        self.root.0 = q[0];
        self.o1.0 = q[1];
        self.o2.0 = q[2];
        if let Some(v) = self.src {
            v.0 = q[3]
        }
    }
}
struct PlModel {
    root: [PlProb; 256],
    o1: Vec<PlProb>,
    o2: Vec<PlTagged>,
    src: [PlProb; 512],
}
impl PlModel {
    fn new() -> Self {
        Self {
            root: [PlProb::INIT; 256],
            o1: vec![PlProb::INIT; 65536],
            o2: vec![
                PlTagged {
                    tag: 0,
                    q: PlProb::INIT
                };
                1 << 18
            ],
            src: [PlProb::INIT; 512],
        }
    }
    #[inline(always)]
    fn step(&mut self, t: usize, bit: usize, c: u16, source: Option<u8>) -> PlStep<'_> {
        let k = ((c as usize & 255) << 8) | t;
        let hash_tag = hash(((c as u32) << 8) | t as u32);
        let i = (hash_tag as usize) & ((1 << 18) - 1);
        let tag = hash_tag | 1;
        let a = &mut self.root[t];
        let b = &mut self.o1[k];
        let d = &mut self.o2[i];
        if d.tag != tag {
            *d = PlTagged {
                tag,
                q: PlProb::INIT,
            }
        }
        let mut p = pl_blend(a.p(), *b, &PLW1);
        p = pl_blend(p, d.q, &PLW2);
        let src = if let Some(z) = source {
            let k = (((c as usize) & 31) << 4) | bit * 2 | ((z as usize >> bit) & 1);
            Some(&mut self.src[k])
        } else {
            None
        };
        if let Some(q) = src.as_ref() {
            p = pl_blend(p, **q, &PLWS);
        }
        PlStep {
            root: a,
            o1: b,
            o2: &mut d.q,
            src,
            p,
        }
    }
}
pub struct LiteralEncoder {
    model: PlModel,
    range: Enc,
    count: usize,
}
impl LiteralEncoder {
    pub fn new() -> Self {
        Self {
            model: PlModel::new(),
            range: Enc::new(),
            count: 0,
        }
    }
    #[inline(always)]
    pub fn push(&mut self, b: u8, context: u16, source: Option<u8>) {
        let mut t = 1usize;
        let mut candidate = source;
        for bit in (0..8).rev() {
            let x = (b >> bit) & 1;
            let step = self.model.step(t, bit, context, candidate);
            self.range.put(x, step.p);
            step.train(x);
            if candidate.is_some_and(|q| ((q >> bit) & 1) != x) {
                candidate = None;
            }
            t = t * 2 + x as usize;
        }
        self.count += 1;
    }
    pub fn finish(self, limit: usize) -> Option<Vec<u8>> {
        let v = self.range.finish();
        if v.len() + 8 >= limit {
            return None;
        }
        let mut out = b"LPC1".to_vec();
        out.extend_from_slice(&(self.count as u32).to_le_bytes());
        out.extend_from_slice(&v);
        Some(out)
    }
}
pub struct LiteralDecoder {
    model: PlModel,
    code: u32,
    r: u32,
    input: Vec<u8>,
    pos: usize,
    left: usize,
}
impl LiteralDecoder {
    pub fn new(d: &[u8], expected: usize) -> Result<Self, String> {
        if d.len() < 13
            || !(d.starts_with(b"LPC1") || d.starts_with(b"LPN1") || d.starts_with(b"LPN2"))
            || expected > CAP
            || d.len() >= expected
            || u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize != expected
            || d[8] != 0
        {
            return Err("LPC geometry".into());
        }
        Ok(Self {
            model: PlModel::new(),
            code: u32::from_be_bytes(d[9..13].try_into().unwrap()),
            r: u32::MAX,
            input: d[8..].to_vec(),
            pos: 5,
            left: expected,
        })
    }
    #[inline(always)]
    pub fn pop(&mut self, c: u16, source: Option<u8>) -> Result<u8, String> {
        if self.left == 0 {
            return Err("LPC literal count".into());
        }
        let mut t = 1usize;
        let mut candidate = source;
        for bit in (0..8).rev() {
            let step = self.model.step(t, bit, c, candidate);
            let bound = (self.r >> 12) * step.p;
            let x = if self.code < bound {
                self.r = bound;
                0
            } else {
                self.code -= bound;
                self.r -= bound;
                1
            };
            while self.r < TOP {
                self.r <<= 8;
                self.code =
                    (self.code << 8) | *self.input.get(self.pos).ok_or("LPC truncated")? as u32;
                self.pos += 1;
            }
            step.train(x);
            if candidate.is_some_and(|q| ((q >> bit) & 1) != x) {
                candidate = None;
            }
            t = t * 2 + x as usize;
        }
        self.left -= 1;
        Ok(t as u8)
    }
    pub fn finish(&self) -> Result<(), String> {
        if self.left != 0 || self.pos != self.input.len() {
            Err("LPC terminal".into())
        } else {
            Ok(())
        }
    }
}
#[cfg(test)]
mod literal_tests {
    use super::*;
    #[test]
    fn literal_context_roundtrip() {
        let d = b"literal context from previous two bytes and matched source".repeat(300);
        let mut e = LiteralEncoder::new();
        for (i, &b) in d.iter().enumerate() {
            let c = if i >= 2 {
                (d[i - 2] as u16) << 8 | d[i - 1] as u16
            } else {
                0
            };
            e.push(b, c, if i >= 56 { Some(d[i - 56]) } else { None });
        }
        let x = e.finish(d.len()).unwrap();
        let mut de = LiteralDecoder::new(&x, d.len()).unwrap();
        let mut out = Vec::new();
        for i in 0..d.len() {
            let c = if i >= 2 {
                (out[i - 2] as u16) << 8 | out[i - 1] as u16
            } else {
                0
            };
            let src = if i >= 56 { Some(out[i - 56]) } else { None };
            out.push(de.pop(c, src).unwrap())
        }
        de.finish().unwrap();
        assert_eq!(d, out);
    }
}

#[cfg(test)]
mod pl_simd_tests {
    use super::*;
    #[test]
    fn exact_updates() {
        for n in [0, 1, 7, 8, 31, 32, 255, 1535, 65534, 65535] {
            for p in 1..=4095 {
                for bit in 0..=1 {
                    let mut a = Cell { tag: 1, p, n };
                    let x = p as u32 | ((n as u32) << 16);
                    a.learn(bit);
                    let v = unsafe { pl_simd(x, x, x, x, bit) };
                    assert_eq!([a.p as u32 | ((a.n as u32) << 16); 4], v);
                }
            }
        }
    }
}
