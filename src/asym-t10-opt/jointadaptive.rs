/* JAR1: independent adaptive joint integer event coder.  Contiguous stripes
restart integer probability trees; low residual bits bypass the arithmetic
state. Context derives only from earlier controls in decoding order. */
use super::{getvar, put32, read32, var};
type R<T> = Result<T, String>;
const TOP: u32 = 1 << 24;
const NCTX: usize = 32;
#[inline(always)]
fn nctx<const M: u8>() -> usize {
    if M >= 17 {
        NCTX
    } else if M >= 13 {
        128
    } else if M >= 11 {
        64
    } else {
        NCTX
    }
}
struct Enc {
    low: u64,
    range: u32,
    cache: u8,
    pending: usize,
    out: Vec<u8>,
}
impl Enc {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }
    #[inline]
    fn shift(&mut self) {
        let u = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if u < 0xff000000 || carry != 0 {
            self.out.push(self.cache.wrapping_add(carry));
            if self.pending > 1 {
                self.out
                    .resize(self.out.len() + self.pending - 1, 255u8.wrapping_add(carry));
            }
            self.cache = (u >> 24) as u8;
            self.pending = 0
        }
        self.pending += 1;
        self.low = (u << 8) as u64;
    }
    #[inline(always)]
    fn bit<const BL: bool>(&mut self, p: &mut u16, b: u32) {
        let bound = (self.range >> 12) * (*p as u32);
        if BL {
            let mask = 0u32.wrapping_sub(b);
            self.low += (bound & mask) as u64;
            self.range = bound ^ ((bound ^ (self.range - bound)) & mask);
        } else if b == 0 {
            self.range = bound
        } else {
            self.low += bound as u64;
            self.range -= bound
        }
        update::<BL>(p, b);
        if self.range < TOP {
            self.range <<= 8;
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
    range: u32,
    p: usize,
    d: &'a [u8],
}
impl<'a> Dec<'a> {
    fn new(d: &'a [u8]) -> R<Self> {
        if d.len() < 5 || d[0] != 0 {
            return Err("JAR1 range header".into());
        }
        Ok(Self {
            code: u32::from_be_bytes(d[1..5].try_into().unwrap()),
            range: u32::MAX,
            p: 5,
            d,
        })
    }
    #[inline(always)]
    fn bit<const BL: bool>(&mut self, p: &mut u16) -> R<u32> {
        let bound = (self.range >> 12) * (*p as u32);
        let b = if BL {
            let b = (self.code >= bound) as u32;
            let mask = 0u32.wrapping_sub(b);
            self.code -= bound & mask;
            self.range = bound ^ ((bound ^ (self.range - bound)) & mask);
            b
        } else if self.code < bound {
            self.range = bound;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            1
        };
        update::<BL>(p, b);
        if self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | (*self.d.get(self.p).ok_or("JAR1 range short")? as u32);
            self.p += 1
        }
        Ok(b)
    }
    #[inline(always)]
    unsafe fn bit_unchecked<const BL: bool>(&mut self, p: &mut u16) -> u32 {
        let bound = (self.range >> 12) * (*p as u32);
        let b = if BL {
            let b = (self.code >= bound) as u32;
            let mask = 0u32.wrapping_sub(b);
            self.code -= bound & mask;
            self.range = bound ^ ((bound ^ (self.range - bound)) & mask);
            b
        } else if self.code < bound {
            self.range = bound;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            1
        };
        update::<BL>(p, b);
        if self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | (*self.d.get_unchecked(self.p) as u32);
            self.p += 1
        }
        b
    }
    fn finish(&self) -> R<()> {
        if self.p != self.d.len() || self.code != 0 {
            return Err("JAR1 range terminal".into());
        }
        Ok(())
    }
}
// p starts at 2048, both updates keep it within 31..4065, so
// the old min/max clamps are unreachable (including on corrupt input).
#[inline(always)]
fn update<const BL: bool>(p: &mut u16, b: u32) {
    let a = *p as u32;
    *p = if BL {
        let zero = b ^ 1;
        (a - ((a + zero * 31) >> 5) + (zero << 7)) as u16
    } else if b == 0 {
        (a + ((4096 - a) >> 5)) as u16
    } else {
        (a - (a >> 5)) as u16
    }
}

struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: usize,
}
impl Bits {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            acc: 0,
            n: 0,
        }
    }
    fn push(&mut self, x: u32, k: usize) {
        self.acc |= (x as u64) << self.n;
        self.n += k;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n != 0 {
            self.out.push(self.acc as u8)
        }
        self.out
    }
}
struct ReadBits<'a> {
    d: &'a [u8],
    p: usize,
    acc: u64,
    n: usize,
}
impl<'a> ReadBits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self {
            d,
            p: 0,
            acc: 0,
            n: 0,
        }
    }
    #[inline(always)]
    fn pop(&mut self, k: usize) -> R<u32> {
        while self.n < k {
            self.acc |= (*self.d.get(self.p).ok_or("JAR1 bypass short")? as u64) << self.n;
            self.p += 1;
            self.n += 8
        }
        let x = self.acc & ((1u64 << k) - 1);
        self.acc >>= k;
        self.n -= k;
        Ok(x as u32)
    }
    #[inline(always)]
    unsafe fn pop_unchecked(&mut self, k: usize) -> u32 {
        while self.n < k {
            self.acc |= (*self.d.get_unchecked(self.p) as u64) << self.n;
            self.p += 1;
            self.n += 8
        }
        let x = self.acc & ((1u64 << k) - 1);
        self.acc >>= k;
        self.n -= k;
        x as u32
    }
    fn finish(&self) -> R<()> {
        if self.p != self.d.len() || self.acc != 0 {
            return Err("JAR1 bypass terminal".into());
        }
        Ok(())
    }
}
#[inline]
fn bucket(x: u32) -> usize {
    match x {
        0 => 0,
        1 => 1,
        2..=3 => 2,
        4..=7 => 3,
        8..=15 => 4,
        16..=63 => 5,
        64..=1023 => 6,
        _ => 7,
    }
}
#[inline(always)]
fn cx<const M: u8>(field: usize, prev: &[u32; 3], cur: &[u32; 3]) -> usize {
    let base = match field {
        0 => bucket(prev[0]) * 4 + usize::from(prev[1] >= 8) * 2 + usize::from(prev[2] < 4),
        1 => bucket(cur[0]) * 4 + bucket(prev[1]).min(3),
        _ => bucket(cur[1]) * 4 + usize::from(cur[0] != 0) * 2 + usize::from(prev[2] < 4),
    };
    if M < 11 || M >= 17 {
        return base;
    }
    // Distinguish last repeat-zero vs other near distance, and for length
    // and gap, distinguish immediate repeat zero (predictable short runs).
    if M >= 13 {
        let rep = match prev[2] {
            0 => 0,
            1 => 1,
            2 | 3 => 2,
            _ => 3,
        };
        base * 4 + rep
    } else {
        base * 2 + usize::from(prev[2] == 0)
    }
}
struct Models {
    tree: Vec<[u16; 256]>,
    res: Vec<[u16; 16]>,
    align: [[u16; 16]; 64],
}
impl Models {
    fn new<const M: u8>() -> Self {
        Self {
            tree: vec![[2048; 256]; 3 * nctx::<M>()],
            res: vec![[2048; 16]; 3 * 32 * 4],
            align: [[2048; 16]; 64],
        }
    }
}
#[inline(always)]
fn split(x: u32) -> (u32, usize, u32) {
    if x < 16 {
        return (x, 0, 0);
    }
    let w = (31 - x.leading_zeros()) as usize;
    let k = w - 2;
    let high = (x >> k) & 3;
    (
        (16 + 4 * (w - 4) + high as usize) as u32,
        k,
        x & ((1 << k) - 1),
    )
}
// JAR short-integer class tree: frequent 0..3 classes need only three
// range decisions, rather than always seven. Separate conditional subtrees
// preserve adaptive probability granularity; old 7-bit modes stay exact.
#[inline(always)]
fn bits_encode<const BL: bool>(a: &mut Enc, tree: &mut [u16; 256], base: usize, c: u32, n: usize) {
    let mut node = 1usize;
    for j in (0..n).rev() {
        let bit = (c >> j) & 1;
        a.bit::<BL>(unsafe { tree.get_unchecked_mut(base + node) }, bit);
        node = node * 2 + bit as usize
    }
}
#[inline(always)]
fn bits_decode<const BL: bool>(
    a: &mut Dec<'_>,
    tree: &mut [u16; 256],
    base: usize,
    n: usize,
) -> R<u32> {
    let mut node = 1usize;
    for _ in 0..n {
        node = node * 2 + a.bit::<BL>(unsafe { tree.get_unchecked_mut(base + node) })? as usize
    }
    Ok((node - (1 << n)) as u32)
}
#[inline(always)]
fn tree_encode<const BL: bool, const M: u8, const F: usize>(
    a: &mut Enc,
    tree: &mut [u16; 256],
    c: u32,
) {
    if M < 2 {
        bits_encode::<BL>(a, tree, 0, c, 7);
        return;
    }
    if M >= 4 && (F == 0 || (M >= 6 && F == 1) || (M >= 8 && M < 17)) {
        a.bit::<BL>(&mut tree[3], u32::from(c != 0));
        if c == 0 {
            return;
        }
        let small = c < 4;
        a.bit::<BL>(&mut tree[1], u32::from(!small));
        if small {
            a.bit::<BL>(&mut tree[5], u32::from(c != 1));
            if c != 1 {
                a.bit::<BL>(&mut tree[6], c - 2);
            }
            return;
        }
        let mid = c < 16;
        a.bit::<BL>(&mut tree[2], u32::from(!mid));
        if mid {
            bits_encode::<BL>(a, tree, 16, c - 4, 4)
        } else {
            bits_encode::<BL>(a, tree, 128, c - 16, 7)
        }
        return;
    }
    let small = c < 4;
    a.bit::<BL>(&mut tree[1], u32::from(!small));
    if small {
        bits_encode::<BL>(a, tree, 4, c, 2);
        return;
    }
    let mid = c < 16;
    a.bit::<BL>(&mut tree[2], u32::from(!mid));
    if mid {
        bits_encode::<BL>(a, tree, 16, c - 4, 4)
    } else {
        bits_encode::<BL>(a, tree, 128, c - 16, 7)
    }
}
#[inline(always)]
fn tree_decode<const BL: bool, const M: u8, const F: usize>(
    a: &mut Dec<'_>,
    tree: &mut [u16; 256],
) -> R<u32> {
    if M < 2 {
        return bits_decode::<BL>(a, tree, 0, 7);
    }
    if M >= 4 && (F == 0 || (M >= 6 && F == 1) || (M >= 8 && M < 17)) {
        if a.bit::<BL>(&mut tree[3])? == 0 {
            return Ok(0);
        }
        if a.bit::<BL>(&mut tree[1])? == 0 {
            return if a.bit::<BL>(&mut tree[5])? == 0 {
                Ok(1)
            } else {
                Ok(2 + a.bit::<BL>(&mut tree[6])?)
            };
        }
        if a.bit::<BL>(&mut tree[2])? == 0 {
            let c = bits_decode::<BL>(a, tree, 16, 4)?;
            if c >= 12 {
                return Err("JAR zero mid class".into());
            }
            return Ok(c + 4);
        }
        let c = bits_decode::<BL>(a, tree, 128, 7)?;
        if c >= 112 {
            return Err("JAR zero long class".into());
        }
        return Ok(c + 16);
    }
    if a.bit::<BL>(&mut tree[1])? == 0 {
        return bits_decode::<BL>(a, tree, 4, 2);
    }
    if a.bit::<BL>(&mut tree[2])? == 0 {
        let c = bits_decode::<BL>(a, tree, 16, 4)?;
        if c >= 12 {
            return Err("JAR short mid class".into());
        }
        return Ok(c + 4);
    }
    let c = bits_decode::<BL>(a, tree, 128, 7)?;
    if c >= 112 {
        return Err("JAR short long class".into());
    }
    Ok(c + 16)
}
#[inline(always)]
fn encode_field<const BL: bool, const M: u8, const F: usize>(
    a: &mut Enc,
    b: &mut Bits,
    m: &mut Models,
    prev: &[u32; 3],
    cur: &[u32; 3],
) -> Option<()> {
    let (c, k, low) = split(cur[F]);
    if c >= 128 {
        return None;
    }
    tree_encode::<BL, M, F>(a, &mut m.tree[F * nctx::<M>() + cx::<M>(F, prev, cur)], c);
    let top = if M & 1 == 1 { k.min(4) } else { 0 };
    if top != 0 {
        let mut rp = 1usize;
        let tab = &mut m.res[(F * 32 + k) * 4 + (c as usize & 3)];
        for j in (0..top).rev() {
            let bit = (low >> (k - top + j)) & 1;
            a.bit::<BL>(unsafe { tab.get_unchecked_mut(rp) }, bit);
            rp = rp * 2 + bit as usize
        }
    }
    let rest = k - top;
    let bottom = match M {
        15 | 17 => 2,
        19 | 23 => 3,
        21 => 4,
        _ => 0,
    };
    if bottom != 0 && F == 2 && rest >= bottom {
        let ix = if M == 23 {
            ((cur[0] as usize & 3) * 4 + (cur[1] as usize & 3)) * 4 + (prev[2] as usize & 3)
        } else {
            bucket(cur[1]) * 8 + usize::from(cur[0] != 0) * 4 + (prev[2] as usize & 3)
        };
        let tab = &mut m.align[ix];
        let mut node = 1usize;
        for j in (0..bottom).rev() {
            let v = (low >> j) & 1;
            a.bit::<BL>(&mut tab[node], v);
            node = node * 2 + v as usize
        }
        if rest > bottom {
            b.push(
                (low >> bottom) & ((1 << (rest - bottom)) - 1),
                rest - bottom,
            )
        }
    } else if rest != 0 {
        b.push(low & ((1 << rest) - 1), rest)
    }
    Some(())
}
#[inline(always)]
fn decode_value<const BL: bool, const M: u8, const F: usize>(
    a: &mut Dec<'_>,
    b: &mut ReadBits<'_>,
    m: &mut Models,
    prev: &[u32; 3],
    cur: &mut [u32; 3],
) -> R<()> {
    let c = tree_decode::<BL, M, F>(a, &mut m.tree[F * nctx::<M>() + cx::<M>(F, prev, cur)])?;
    cur[F] = if c < 16 {
        c
    } else {
        let w = 4 + (c as usize - 16) / 4;
        if w >= 30 {
            return Err("JAR1 class width".into());
        }
        let k = w - 2;
        let top = if M & 1 == 1 { k.min(4) } else { 0 };
        let (mut rp, mut hi) = (1usize, 0u32);
        if top != 0 {
            let tab = &mut m.res[(F * 32 + k) * 4 + (c as usize & 3)];
            for _ in 0..top {
                let bit = a.bit::<BL>(unsafe { tab.get_unchecked_mut(rp) })?;
                hi = hi * 2 + bit;
                rp = rp * 2 + bit as usize
            }
        }
        let rest = k - top;
        let bottom = match M {
            15 | 17 => 2,
            19 | 23 => 3,
            21 => 4,
            _ => 0,
        };
        let low = if bottom != 0 && F == 2 && rest >= bottom {
            let ix = if M == 23 {
                ((cur[0] as usize & 3) * 4 + (cur[1] as usize & 3)) * 4 + (prev[2] as usize & 3)
            } else {
                bucket(cur[1]) * 8 + usize::from(cur[0] != 0) * 4 + (prev[2] as usize & 3)
            };
            let tab = &mut m.align[ix];
            let mut node = 1usize;
            for _ in 0..bottom {
                node = node * 2 + a.bit::<BL>(&mut tab[node])? as usize
            }
            let tail = (node - (1 << bottom)) as u32;
            let middle = if rest > bottom {
                b.pop(rest - bottom)?
            } else {
                0
            };
            (middle << bottom) | tail
        } else if rest != 0 {
            b.pop(rest)?
        } else {
            0
        };
        (1 << w) | (((c - 16) & 3) << k) | (hi << rest) | low
    };
    Ok(())
}

#[inline(always)]
fn decode_field<const BL: bool, const M: u8, const F: usize>(
    a: &mut Dec<'_>,
    b: &mut ReadBits<'_>,
    m: &mut Models,
    prev: &[u32; 3],
    cur: &mut [u32; 3],
    out: &mut [Vec<u8>; 3],
    raw: [usize; 3],
) -> R<()> {
    decode_value::<BL, M, F>(a, b, m, prev, cur)?;
    var(&mut out[F], cur[F] as usize);
    if out[F].len() > raw[F] {
        return Err("JAR1 raw overflow".into());
    }
    Ok(())
}
fn stripe_encode<const BL: bool, const M: u8>(
    vals: &[[u32; 3]],
    cap: usize,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut a = Enc::new();
    let mut b = Bits::new();
    let mut m = Models::new::<M>();
    let mut prev = [0u32; 3];
    a.out.reserve(cap.min(vals.len() * 2));
    b.out.reserve(vals.len());
    for cur in vals {
        encode_field::<BL, M, 0>(&mut a, &mut b, &mut m, &prev, cur)?;
        encode_field::<BL, M, 1>(&mut a, &mut b, &mut m, &prev, cur)?;
        encode_field::<BL, M, 2>(&mut a, &mut b, &mut m, &prev, cur)?;
        prev = *cur;
        if a.out.len() + a.pending + b.out.len() >= cap {
            return None;
        }
    }
    Some((a.finish(), b.finish()))
}

// Consume exactly one canonical control tuple at a time. No temporary
// tuple array is necessary when encoding independently reset stripes.
fn stripe_encode_stream<const BL: bool, const M: u8>(
    streams: &[Vec<u8>; 4],
    pos: &mut [usize; 3],
    count: usize,
    cap: usize,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut a = Enc::new();
    let mut b = Bits::new();
    let mut m = Models::new::<M>();
    let mut prev = [0u32; 3];
    a.out.reserve(cap.min(count * 2));
    b.out.reserve(count);
    for _ in 0..count {
        let mut cur = [0u32; 3];
        for j in 0..3 {
            let x = getvar(&streams[j + 1], &mut pos[j]).ok()?;
            if x >= 1 << 30 {
                return None;
            }
            cur[j] = x as u32
        }
        encode_field::<BL, M, 0>(&mut a, &mut b, &mut m, &prev, &cur)?;
        encode_field::<BL, M, 1>(&mut a, &mut b, &mut m, &prev, &cur)?;
        encode_field::<BL, M, 2>(&mut a, &mut b, &mut m, &prev, &cur)?;
        prev = cur;
        if a.out.len() + a.pending + b.out.len() >= cap {
            return None;
        }
    }
    Some((a.finish(), b.finish()))
}
fn stripe_decode<const BL: bool, const M: u8>(
    a: &[u8],
    b: &[u8],
    count: usize,
    out: &mut [Vec<u8>; 3],
    raw: [usize; 3],
) -> R<()> {
    let (mut a, mut b, mut m) = (Dec::new(a)?, ReadBits::new(b), Models::new::<M>());
    let mut prev = [0u32; 3];
    for _ in 0..count {
        let mut cur = [0u32; 3];
        decode_field::<BL, M, 0>(&mut a, &mut b, &mut m, &prev, &mut cur, out, raw)?;
        decode_field::<BL, M, 1>(&mut a, &mut b, &mut m, &prev, &mut cur, out, raw)?;
        decode_field::<BL, M, 2>(&mut a, &mut b, &mut m, &prev, &mut cur, out, raw)?;
        prev = cur;
    }
    a.finish()?;
    b.finish()
}
fn branchless() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("ASYM_JAR_BRANCHLESS").ok().as_deref() != Some("0"))
}
pub(super) fn encode(
    streams: &[Vec<u8>; 4],
    count: usize,
    mode: u8,
    cap: usize,
) -> Option<Vec<u8>> {
    encode_impl(streams, count, mode, cap, true)
}
pub(super) fn encode_single(
    streams: &[Vec<u8>; 4],
    count: usize,
    mode: u8,
    cap: usize,
) -> Option<Vec<u8>> {
    encode_impl(streams, count, mode, cap, false)
}
fn encode_impl(
    streams: &[Vec<u8>; 4],
    count: usize,
    mode: u8,
    cap: usize,
    parallel: bool,
) -> Option<Vec<u8>> {
    if count < 2048 || mode > 1 || cap < 64 {
        return None;
    }
    let mode = if let Some(v) = std::env::var("ASYM_T_JAR_CONTEXT")
        .ok()
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|v| matches!(v, 9 | 11 | 13 | 15 | 17 | 19 | 21 | 23))
    {
        v
    } else {
        match std::env::var("ASYM_JAR_ZERO").ok().as_deref() {
            Some("gap") => mode + 4,
            Some("both") => mode + 6,
            _ => {
                if std::env::var("ASYM_XL_JAR_SHORT").ok().as_deref() == Some("1") {
                    mode + 2
                } else {
                    mode
                }
            }
        }
    };
    if parallel && count >= 131072 && std::env::var_os("ASYM_T_JAR_PACK").is_some() {
        if let Some(v) = encode_parallel(streams, count, mode, cap) {
            return Some(v);
        }
    }
    if std::env::var_os("ASYM_JAR_STREAM_PACK").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return encode_stream(streams, count, mode, cap);
    }
    let mut pos = [0usize; 3];
    let mut vals = Vec::with_capacity(count);
    for _ in 0..count {
        let mut v = [0u32; 3];
        for j in 0..3 {
            let x = getvar(&streams[j + 1], &mut pos[j]).ok()?;
            if x >= 1 << 30 {
                return None;
            }
            v[j] = x as u32
        }
        vals.push(v)
    }
    for j in 0..3 {
        if pos[j] != streams[j + 1].len() {
            return None;
        }
    }
    let mut z = b"JAR1".to_vec();
    z.extend_from_slice(&[mode, 4, 0, 0]);
    for s in 0..4 {
        let x = count * s / 4;
        let y = count * (s + 1) / 4;
        let c = cap.checked_sub(z.len() + 8)?;
        let v = &vals[x..y];
        let (a, b) = match (branchless(), mode) {
            (true, 0) => stripe_encode::<true, 0>(v, c),
            (true, 1) => stripe_encode::<true, 1>(v, c),
            (true, 2) => stripe_encode::<true, 2>(v, c),
            (true, 3) => stripe_encode::<true, 3>(v, c),
            (true, 4) => stripe_encode::<true, 4>(v, c),
            (true, 5) => stripe_encode::<true, 5>(v, c),
            (true, 6) => stripe_encode::<true, 6>(v, c),
            (true, 9) => stripe_encode::<true, 9>(v, c),
            (true, 11) => stripe_encode::<true, 11>(v, c),
            (true, 13) => stripe_encode::<true, 13>(v, c),
            (true, 15) => stripe_encode::<true, 15>(v, c),
            (true, 17) => stripe_encode::<true, 17>(v, c),
            (true, 19) => stripe_encode::<true, 19>(v, c),
            (true, 21) => stripe_encode::<true, 21>(v, c),
            (true, 23) => stripe_encode::<true, 23>(v, c),
            (true, _) => stripe_encode::<true, 7>(v, c),
            (false, 0) => stripe_encode::<false, 0>(v, c),
            (false, 1) => stripe_encode::<false, 1>(v, c),
            (false, 2) => stripe_encode::<false, 2>(v, c),
            (false, 3) => stripe_encode::<false, 3>(v, c),
            (false, 4) => stripe_encode::<false, 4>(v, c),
            (false, 5) => stripe_encode::<false, 5>(v, c),
            (false, 6) => stripe_encode::<false, 6>(v, c),
            (false, 9) => stripe_encode::<false, 9>(v, c),
            (false, 11) => stripe_encode::<false, 11>(v, c),
            (false, 13) => stripe_encode::<false, 13>(v, c),
            (false, 15) => stripe_encode::<false, 15>(v, c),
            (false, 17) => stripe_encode::<false, 17>(v, c),
            (false, 19) => stripe_encode::<false, 19>(v, c),
            (false, 21) => stripe_encode::<false, 21>(v, c),
            (false, 23) => stripe_encode::<false, 23>(v, c),
            _ => stripe_encode::<false, 7>(v, c),
        }?;
        put32(&mut z, a.len());
        put32(&mut z, b.len());
        z.extend(a);
        z.extend(b);
        if z.len() >= cap {
            return None;
        }
    }
    Some(z)
}

// Four independent adaptive stripes already exist on wire. Split canonical
// varints at stripe boundaries once, then encode two pairs concurrently.
// The original serial cap check is retained at ordered assembly; failure
// reuses the serial route without changing the format.
fn encode_parallel(streams: &[Vec<u8>; 4], count: usize, mode: u8, cap: usize) -> Option<Vec<u8>> {
    let mut pos = [0usize; 3];
    let mut starts = [[0usize; 3]; 4];
    for s in 0..4 {
        starts[s] = pos;
        for _ in count * s / 4..count * (s + 1) / 4 {
            for j in 0..3 {
                let _ = getvar(&streams[j + 1], &mut pos[j]).ok()?;
            }
        }
    }
    if (0..3).any(|j| pos[j] != streams[j + 1].len()) {
        return None;
    }
    let run = |begin: usize, end: usize| -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut result = Vec::with_capacity(end - begin);
        for s in begin..end {
            let mut pos = starts[s];
            let n = count * (s + 1) / 4 - count * s / 4;
            let (a, b) = match (branchless(), mode) {
                (true, 0) => stripe_encode_stream::<true, 0>(streams, &mut pos, n, cap),
                (true, 1) => stripe_encode_stream::<true, 1>(streams, &mut pos, n, cap),
                (true, 2) => stripe_encode_stream::<true, 2>(streams, &mut pos, n, cap),
                (true, 3) => stripe_encode_stream::<true, 3>(streams, &mut pos, n, cap),
                (true, 4) => stripe_encode_stream::<true, 4>(streams, &mut pos, n, cap),
                (true, 5) => stripe_encode_stream::<true, 5>(streams, &mut pos, n, cap),
                (true, 6) => stripe_encode_stream::<true, 6>(streams, &mut pos, n, cap),
                (true, 9) => stripe_encode_stream::<true, 9>(streams, &mut pos, n, cap),
                (true, 11) => stripe_encode_stream::<true, 11>(streams, &mut pos, n, cap),
                (true, 13) => stripe_encode_stream::<true, 13>(streams, &mut pos, n, cap),
                (true, 15) => stripe_encode_stream::<true, 15>(streams, &mut pos, n, cap),
                (true, 17) => stripe_encode_stream::<true, 17>(streams, &mut pos, n, cap),
                (true, 19) => stripe_encode_stream::<true, 19>(streams, &mut pos, n, cap),
                (true, 21) => stripe_encode_stream::<true, 21>(streams, &mut pos, n, cap),
                (true, 23) => stripe_encode_stream::<true, 23>(streams, &mut pos, n, cap),
                (true, _) => stripe_encode_stream::<true, 7>(streams, &mut pos, n, cap),
                (false, 0) => stripe_encode_stream::<false, 0>(streams, &mut pos, n, cap),
                (false, 1) => stripe_encode_stream::<false, 1>(streams, &mut pos, n, cap),
                (false, 2) => stripe_encode_stream::<false, 2>(streams, &mut pos, n, cap),
                (false, 3) => stripe_encode_stream::<false, 3>(streams, &mut pos, n, cap),
                (false, 4) => stripe_encode_stream::<false, 4>(streams, &mut pos, n, cap),
                (false, 5) => stripe_encode_stream::<false, 5>(streams, &mut pos, n, cap),
                (false, 6) => stripe_encode_stream::<false, 6>(streams, &mut pos, n, cap),
                (false, 9) => stripe_encode_stream::<false, 9>(streams, &mut pos, n, cap),
                (false, 11) => stripe_encode_stream::<false, 11>(streams, &mut pos, n, cap),
                (false, 13) => stripe_encode_stream::<false, 13>(streams, &mut pos, n, cap),
                (false, 15) => stripe_encode_stream::<false, 15>(streams, &mut pos, n, cap),
                (false, 17) => stripe_encode_stream::<false, 17>(streams, &mut pos, n, cap),
                (false, 19) => stripe_encode_stream::<false, 19>(streams, &mut pos, n, cap),
                (false, 21) => stripe_encode_stream::<false, 21>(streams, &mut pos, n, cap),
                (false, 23) => stripe_encode_stream::<false, 23>(streams, &mut pos, n, cap),
                _ => stripe_encode_stream::<false, 7>(streams, &mut pos, n, cap),
            }?;
            result.push((a, b));
        }
        Some(result)
    };
    let (mut a, b) = std::thread::scope(|scope| -> Option<_> {
        let t = std::thread::Builder::new()
            .spawn_scoped(scope, || run(0, 2))
            .ok()?;
        let b = run(2, 4)?;
        Some((t.join().ok()??, b))
    })?;
    a.extend(b);
    let mut z = b"JAR1".to_vec();
    z.extend_from_slice(&[mode, 4, 0, 0]);
    for (a, b) in a {
        if z.len().checked_add(8 + a.len() + b.len())? >= cap {
            return None;
        }
        put32(&mut z, a.len());
        put32(&mut z, b.len());
        z.extend(a);
        z.extend(b);
    }
    Some(z)
}
fn encode_stream(streams: &[Vec<u8>; 4], count: usize, mode: u8, cap: usize) -> Option<Vec<u8>> {
    let mut z = b"JAR1".to_vec();
    z.extend_from_slice(&[mode, 4, 0, 0]);
    let mut pos = [0usize; 3];
    for s in 0..4 {
        let n = count * (s + 1) / 4 - count * s / 4;
        let c = cap.checked_sub(z.len() + 8)?;
        let (a, b) = match (branchless(), mode) {
            (true, 0) => stripe_encode_stream::<true, 0>(streams, &mut pos, n, c),
            (true, 1) => stripe_encode_stream::<true, 1>(streams, &mut pos, n, c),
            (true, 2) => stripe_encode_stream::<true, 2>(streams, &mut pos, n, c),
            (true, 3) => stripe_encode_stream::<true, 3>(streams, &mut pos, n, c),
            (true, 4) => stripe_encode_stream::<true, 4>(streams, &mut pos, n, c),
            (true, 5) => stripe_encode_stream::<true, 5>(streams, &mut pos, n, c),
            (true, 6) => stripe_encode_stream::<true, 6>(streams, &mut pos, n, c),
            (true, 9) => stripe_encode_stream::<true, 9>(streams, &mut pos, n, c),
            (true, 11) => stripe_encode_stream::<true, 11>(streams, &mut pos, n, c),
            (true, 13) => stripe_encode_stream::<true, 13>(streams, &mut pos, n, c),
            (true, 15) => stripe_encode_stream::<true, 15>(streams, &mut pos, n, c),
            (true, 17) => stripe_encode_stream::<true, 17>(streams, &mut pos, n, c),
            (true, 19) => stripe_encode_stream::<true, 19>(streams, &mut pos, n, c),
            (true, 21) => stripe_encode_stream::<true, 21>(streams, &mut pos, n, c),
            (true, 23) => stripe_encode_stream::<true, 23>(streams, &mut pos, n, c),
            (true, _) => stripe_encode_stream::<true, 7>(streams, &mut pos, n, c),
            (false, 0) => stripe_encode_stream::<false, 0>(streams, &mut pos, n, c),
            (false, 1) => stripe_encode_stream::<false, 1>(streams, &mut pos, n, c),
            (false, 2) => stripe_encode_stream::<false, 2>(streams, &mut pos, n, c),
            (false, 3) => stripe_encode_stream::<false, 3>(streams, &mut pos, n, c),
            (false, 4) => stripe_encode_stream::<false, 4>(streams, &mut pos, n, c),
            (false, 5) => stripe_encode_stream::<false, 5>(streams, &mut pos, n, c),
            (false, 6) => stripe_encode_stream::<false, 6>(streams, &mut pos, n, c),
            (false, 9) => stripe_encode_stream::<false, 9>(streams, &mut pos, n, c),
            (false, 11) => stripe_encode_stream::<false, 11>(streams, &mut pos, n, c),
            (false, 13) => stripe_encode_stream::<false, 13>(streams, &mut pos, n, c),
            (false, 15) => stripe_encode_stream::<false, 15>(streams, &mut pos, n, c),
            (false, 17) => stripe_encode_stream::<false, 17>(streams, &mut pos, n, c),
            (false, 19) => stripe_encode_stream::<false, 19>(streams, &mut pos, n, c),
            (false, 21) => stripe_encode_stream::<false, 21>(streams, &mut pos, n, c),
            (false, 23) => stripe_encode_stream::<false, 23>(streams, &mut pos, n, c),
            _ => stripe_encode_stream::<false, 7>(streams, &mut pos, n, c),
        }?;
        put32(&mut z, a.len());
        put32(&mut z, b.len());
        z.extend(a);
        z.extend(b);
        if z.len() >= cap {
            return None;
        }
    }
    for j in 0..3 {
        if pos[j] != streams[j + 1].len() {
            return None;
        }
    }
    Some(z)
}
// Optional two-way execution of already-independent JAR1 stripes. Wire bytes
// and integer probability initialization remain identical.
fn decode_two(z: &[u8], count: usize, raw: [usize; 3]) -> R<[Vec<u8>; 3]> {
    let mut p = 8;
    let mut stripes = Vec::with_capacity(4);
    for s in 0..4 {
        let al = read32(z, p)?;
        let bl = read32(z, p + 4)?;
        p += 8;
        let end = p
            .checked_add(al)
            .and_then(|x| x.checked_add(bl))
            .ok_or("JAR1 lengths")?;
        if end > z.len() || al < 5 {
            return Err("JAR1 lengths".into());
        }
        stripes.push((
            &z[p..p + al],
            &z[p + al..end],
            count * (s + 1) / 4 - count * s / 4,
        ));
        p = end;
    }
    if p != z.len() {
        return Err("JAR1 trailing".into());
    }
    let run = |ss: &[(&[u8], &[u8], usize)]| -> R<[Vec<u8>; 3]> {
        let mut out = std::array::from_fn(|j| Vec::with_capacity(raw[j] / 2));
        for &(a, b, n) in ss {
            match (branchless(), z[4]) {
                (true, 0) => stripe_decode::<true, 0>(a, b, n, &mut out, raw),
                (true, 1) => stripe_decode::<true, 1>(a, b, n, &mut out, raw),
                (true, 2) => stripe_decode::<true, 2>(a, b, n, &mut out, raw),
                (true, 3) => stripe_decode::<true, 3>(a, b, n, &mut out, raw),
                (true, 4) => stripe_decode::<true, 4>(a, b, n, &mut out, raw),
                (true, 5) => stripe_decode::<true, 5>(a, b, n, &mut out, raw),
                (true, 6) => stripe_decode::<true, 6>(a, b, n, &mut out, raw),
                (true, 9) => stripe_decode::<true, 9>(a, b, n, &mut out, raw),
                (true, 11) => stripe_decode::<true, 11>(a, b, n, &mut out, raw),
                (true, 13) => stripe_decode::<true, 13>(a, b, n, &mut out, raw),
                (true, 15) => stripe_decode::<true, 15>(a, b, n, &mut out, raw),
                (true, 17) => stripe_decode::<true, 17>(a, b, n, &mut out, raw),
                (true, 19) => stripe_decode::<true, 19>(a, b, n, &mut out, raw),
                (true, 21) => stripe_decode::<true, 21>(a, b, n, &mut out, raw),
                (true, 23) => stripe_decode::<true, 23>(a, b, n, &mut out, raw),
                (true, _) => stripe_decode::<true, 7>(a, b, n, &mut out, raw),
                (false, 0) => stripe_decode::<false, 0>(a, b, n, &mut out, raw),
                (false, 1) => stripe_decode::<false, 1>(a, b, n, &mut out, raw),
                (false, 2) => stripe_decode::<false, 2>(a, b, n, &mut out, raw),
                (false, 3) => stripe_decode::<false, 3>(a, b, n, &mut out, raw),
                (false, 4) => stripe_decode::<false, 4>(a, b, n, &mut out, raw),
                (false, 5) => stripe_decode::<false, 5>(a, b, n, &mut out, raw),
                (false, 6) => stripe_decode::<false, 6>(a, b, n, &mut out, raw),
                (false, 9) => stripe_decode::<false, 9>(a, b, n, &mut out, raw),
                (false, 11) => stripe_decode::<false, 11>(a, b, n, &mut out, raw),
                (false, 13) => stripe_decode::<false, 13>(a, b, n, &mut out, raw),
                (false, 15) => stripe_decode::<false, 15>(a, b, n, &mut out, raw),
                (false, 17) => stripe_decode::<false, 17>(a, b, n, &mut out, raw),
                (false, 19) => stripe_decode::<false, 19>(a, b, n, &mut out, raw),
                (false, 21) => stripe_decode::<false, 21>(a, b, n, &mut out, raw),
                (false, 23) => stripe_decode::<false, 23>(a, b, n, &mut out, raw),
                _ => stripe_decode::<false, 7>(a, b, n, &mut out, raw),
            }?;
        }
        Ok(out)
    };
    let (mut out, other) = std::thread::scope(|scope| -> R<([Vec<u8>; 3], [Vec<u8>; 3])> {
        let job = std::thread::Builder::new().spawn_scoped(scope, || run(&stripes[..2]));
        match job {
            Ok(handle) => {
                let other = run(&stripes[2..])?;
                let out = handle.join().map_err(|_| "JAR1 stripe thread")??;
                Ok((out, other))
            }
            Err(_) => Ok((run(&stripes[..2])?, run(&stripes[2..])?)),
        }
    })?;
    for j in 0..3 {
        if out[j].len().checked_add(other[j].len()) != Some(raw[j]) {
            return Err("JAR1 stripe terminal".into());
        }
        out[j].extend_from_slice(&other[j]);
    }
    Ok(out)
}
pub(super) fn decode(z: &[u8], count: usize, raw: [usize; 3]) -> R<[Vec<u8>; 3]> {
    if z.len() < 8
        || z.get(..4) != Some(b"JAR1")
        || !matches!(z[4], 0..=7 | 9 | 11 | 13 | 15 | 17 | 19 | 21 | 23)
        || z[5..8] != [4, 0, 0]
        || count < 2048
        || count > super::MAX_DATA / 4
        || raw.iter().any(|&n| n < count || n > count * 5)
    {
        return Err("JAR1 header".into());
    }
    if count >= 32768 && std::env::var("ASYM_XL_STRIPES").ok().as_deref() != Some("0") {
        return decode_two(z, count, raw);
    }
    let mut out = std::array::from_fn(|j| Vec::with_capacity(raw[j]));
    let mut p = 8;
    for s in 0..4 {
        let al = read32(z, p)?;
        let bl = read32(z, p + 4)?;
        p += 8;
        let end = p
            .checked_add(al)
            .and_then(|x| x.checked_add(bl))
            .ok_or("JAR1 lengths")?;
        if end > z.len() || al < 5 {
            return Err("JAR1 lengths".into());
        }
        let a = &z[p..p + al];
        let b = &z[p + al..end];
        let n = count * (s + 1) / 4 - count * s / 4;
        match (branchless(), z[4]) {
            (true, 0) => stripe_decode::<true, 0>(a, b, n, &mut out, raw),
            (true, 1) => stripe_decode::<true, 1>(a, b, n, &mut out, raw),
            (true, 2) => stripe_decode::<true, 2>(a, b, n, &mut out, raw),
            (true, 3) => stripe_decode::<true, 3>(a, b, n, &mut out, raw),
            (true, 4) => stripe_decode::<true, 4>(a, b, n, &mut out, raw),
            (true, 5) => stripe_decode::<true, 5>(a, b, n, &mut out, raw),
            (true, 6) => stripe_decode::<true, 6>(a, b, n, &mut out, raw),
            (true, 9) => stripe_decode::<true, 9>(a, b, n, &mut out, raw),
            (true, 11) => stripe_decode::<true, 11>(a, b, n, &mut out, raw),
            (true, 13) => stripe_decode::<true, 13>(a, b, n, &mut out, raw),
            (true, 15) => stripe_decode::<true, 15>(a, b, n, &mut out, raw),
            (true, 17) => stripe_decode::<true, 17>(a, b, n, &mut out, raw),
            (true, 19) => stripe_decode::<true, 19>(a, b, n, &mut out, raw),
            (true, 21) => stripe_decode::<true, 21>(a, b, n, &mut out, raw),
            (true, 23) => stripe_decode::<true, 23>(a, b, n, &mut out, raw),
            (true, _) => stripe_decode::<true, 7>(a, b, n, &mut out, raw),
            (false, 0) => stripe_decode::<false, 0>(a, b, n, &mut out, raw),
            (false, 1) => stripe_decode::<false, 1>(a, b, n, &mut out, raw),
            (false, 2) => stripe_decode::<false, 2>(a, b, n, &mut out, raw),
            (false, 3) => stripe_decode::<false, 3>(a, b, n, &mut out, raw),
            (false, 4) => stripe_decode::<false, 4>(a, b, n, &mut out, raw),
            (false, 5) => stripe_decode::<false, 5>(a, b, n, &mut out, raw),
            (false, 6) => stripe_decode::<false, 6>(a, b, n, &mut out, raw),
            (false, 9) => stripe_decode::<false, 9>(a, b, n, &mut out, raw),
            (false, 11) => stripe_decode::<false, 11>(a, b, n, &mut out, raw),
            (false, 13) => stripe_decode::<false, 13>(a, b, n, &mut out, raw),
            (false, 15) => stripe_decode::<false, 15>(a, b, n, &mut out, raw),
            (false, 17) => stripe_decode::<false, 17>(a, b, n, &mut out, raw),
            (false, 19) => stripe_decode::<false, 19>(a, b, n, &mut out, raw),
            (false, 21) => stripe_decode::<false, 21>(a, b, n, &mut out, raw),
            (false, 23) => stripe_decode::<false, 23>(a, b, n, &mut out, raw),
            _ => stripe_decode::<false, 7>(a, b, n, &mut out, raw),
        }?;
        p = end
    }
    if p != z.len() || (0..3).any(|j| out[j].len() != raw[j]) {
        return Err("JAR1 terminal".into());
    }
    Ok(out)
}

// Exact typed tuples are an alternate materialization, not a new wire.
// Validate the same canonical-varint expanded lengths on every field,
// then preserve stripe terminals and total count. No reparse required.
#[inline(always)]
unsafe fn bits_decode_fast<const BL: bool>(
    a: &mut Dec<'_>,
    tree: &mut [u16; 256],
    base: usize,
    n: usize,
) -> u32 {
    let mut node = 1usize;
    for _ in 0..n {
        node = node * 2 + a.bit_unchecked::<BL>(tree.get_unchecked_mut(base + node)) as usize
    }
    (node - (1 << n)) as u32
}
#[inline(always)]
unsafe fn tree_decode_fast<const BL: bool, const M: u8, const F: usize>(
    a: &mut Dec<'_>,
    tree: &mut [u16; 256],
) -> R<u32> {
    if M < 2 {
        return Ok(bits_decode_fast::<BL>(a, tree, 0, 7));
    }
    if M >= 4 && (F == 0 || (M >= 6 && F == 1) || (M >= 8 && M < 17)) {
        if a.bit_unchecked::<BL>(tree.get_unchecked_mut(3)) == 0 {
            return Ok(0);
        }
        if a.bit_unchecked::<BL>(tree.get_unchecked_mut(1)) == 0 {
            return if a.bit_unchecked::<BL>(tree.get_unchecked_mut(5)) == 0 {
                Ok(1)
            } else {
                Ok(2 + a.bit_unchecked::<BL>(tree.get_unchecked_mut(6)))
            };
        }
        if a.bit_unchecked::<BL>(tree.get_unchecked_mut(2)) == 0 {
            let c = bits_decode_fast::<BL>(a, tree, 16, 4);
            if c >= 12 {
                return Err("JAR zero mid class".into());
            }
            return Ok(c + 4);
        }
        let c = bits_decode_fast::<BL>(a, tree, 128, 7);
        if c >= 112 {
            return Err("JAR zero long class".into());
        }
        return Ok(c + 16);
    }
    if a.bit_unchecked::<BL>(tree.get_unchecked_mut(1)) == 0 {
        return Ok(bits_decode_fast::<BL>(a, tree, 4, 2));
    }
    if a.bit_unchecked::<BL>(tree.get_unchecked_mut(2)) == 0 {
        let c = bits_decode_fast::<BL>(a, tree, 16, 4);
        if c >= 12 {
            return Err("JAR short mid class".into());
        }
        return Ok(c + 4);
    }
    let c = bits_decode_fast::<BL>(a, tree, 128, 7);
    if c >= 112 {
        return Err("JAR short long class".into());
    }
    Ok(c + 16)
}
#[inline(always)]
unsafe fn decode_value_fast<const BL: bool, const M: u8, const F: usize>(
    a: &mut Dec<'_>,
    b: &mut ReadBits<'_>,
    m: &mut Models,
    prev: &[u32; 3],
    cur: &mut [u32; 3],
) -> R<()> {
    let c = tree_decode_fast::<BL, M, F>(
        a,
        m.tree
            .get_unchecked_mut(F * nctx::<M>() + cx::<M>(F, prev, cur)),
    )?;
    cur[F] = if c < 16 {
        c
    } else {
        let w = 4 + (c as usize - 16) / 4;
        if w >= 30 {
            return Err("JAR1 class width".into());
        }
        let k = w - 2;
        let top = if M & 1 == 1 { k.min(4) } else { 0 };
        let (mut rp, mut hi) = (1usize, 0u32);
        if top != 0 {
            let tab = m.res.get_unchecked_mut((F * 32 + k) * 4 + (c as usize & 3));
            for _ in 0..top {
                let bit = a.bit_unchecked::<BL>(tab.get_unchecked_mut(rp));
                hi = hi * 2 + bit;
                rp = rp * 2 + bit as usize
            }
        }
        let rest = k - top;
        let bottom = match M {
            15 | 17 => 2,
            19 | 23 => 3,
            21 => 4,
            _ => 0,
        };
        let low = if bottom != 0 && F == 2 && rest >= bottom {
            let ix = if M == 23 {
                ((cur[0] as usize & 3) * 4 + (cur[1] as usize & 3)) * 4 + (prev[2] as usize & 3)
            } else {
                bucket(cur[1]) * 8 + usize::from(cur[0] != 0) * 4 + (prev[2] as usize & 3)
            };
            let tab = m.align.get_unchecked_mut(ix);
            let mut node = 1usize;
            for _ in 0..bottom {
                node = node * 2 + a.bit_unchecked::<BL>(tab.get_unchecked_mut(node)) as usize
            }
            let tail = (node - (1 << bottom)) as u32;
            let middle = if rest > bottom {
                b.pop_unchecked(rest - bottom)
            } else {
                0
            };
            (middle << bottom) | tail
        } else if rest != 0 {
            b.pop_unchecked(rest)
        } else {
            0
        };
        (1 << w) | (((c - 16) & 3) << k) | (hi << rest) | low
    };
    Ok(())
}
fn stripe_tuples<const BL: bool, const M: u8>(
    a: &[u8],
    b: &[u8],
    count: usize,
    out: &mut Vec<[u32; 3]>,
    used: &mut [usize; 3],
    raw: [usize; 3],
) -> R<()> {
    let (mut a, mut b, mut m) = (Dec::new(a)?, ReadBits::new(b), Models::new::<M>());
    let mut prev = [0u32; 3];
    let alim = a.d.len().saturating_sub(48);
    let blim = b.d.len().saturating_sub(16);
    for _ in 0..count {
        let mut cur = [0u32; 3];
        if a.p <= alim && b.p <= blim {
            unsafe {
                decode_value_fast::<BL, M, 0>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
                decode_value_fast::<BL, M, 1>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
                decode_value_fast::<BL, M, 2>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
            }
        } else {
            decode_value::<BL, M, 0>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
            decode_value::<BL, M, 1>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
            decode_value::<BL, M, 2>(&mut a, &mut b, &mut m, &prev, &mut cur)?;
        }
        for j in 0..3 {
            used[j] += super::varlen(cur[j] as usize);
            if used[j] > raw[j] {
                return Err("JAR1 raw overflow".into());
            }
        }
        out.push(cur);
        prev = cur;
    }
    a.finish()?;
    b.finish()
}
pub(super) fn decode_tuples(z: &[u8], count: usize, raw: [usize; 3]) -> R<Vec<[u32; 3]>> {
    if z.len() < 8
        || z.get(..4) != Some(b"JAR1")
        || !matches!(z[4], 0..=7 | 9 | 11 | 13 | 15 | 17 | 19 | 21 | 23)
        || z[5..8] != [4, 0, 0]
        || count < 2048
        || count > super::MAX_DATA / 4
        || raw.iter().any(|&n| n < count || n > count * 5)
    {
        return Err("JAR1 header".into());
    }
    let mut p = 8;
    let mut stripes = Vec::with_capacity(4);
    for s in 0..4 {
        let al = read32(z, p)?;
        let bl = read32(z, p + 4)?;
        p += 8;
        let end = p
            .checked_add(al)
            .and_then(|x| x.checked_add(bl))
            .ok_or("JAR1 lengths")?;
        if end > z.len() || al < 5 {
            return Err("JAR1 lengths".into());
        }
        stripes.push((
            &z[p..p + al],
            &z[p + al..end],
            count * (s + 1) / 4 - count * s / 4,
        ));
        p = end;
    }
    if p != z.len() {
        return Err("JAR1 trailing".into());
    }
    let run = |ss: &[(&[u8], &[u8], usize)]| -> R<(Vec<[u32; 3]>, [usize; 3])> {
        let mut out = Vec::with_capacity(ss.iter().map(|x| x.2).sum());
        let mut used = [0usize; 3];
        for &(a, b, n) in ss {
            match (branchless(), z[4]) {
                (true, 0) => stripe_tuples::<true, 0>(a, b, n, &mut out, &mut used, raw),
                (true, 1) => stripe_tuples::<true, 1>(a, b, n, &mut out, &mut used, raw),
                (true, 2) => stripe_tuples::<true, 2>(a, b, n, &mut out, &mut used, raw),
                (true, 3) => stripe_tuples::<true, 3>(a, b, n, &mut out, &mut used, raw),
                (true, 4) => stripe_tuples::<true, 4>(a, b, n, &mut out, &mut used, raw),
                (true, 5) => stripe_tuples::<true, 5>(a, b, n, &mut out, &mut used, raw),
                (true, 6) => stripe_tuples::<true, 6>(a, b, n, &mut out, &mut used, raw),
                (true, 9) => stripe_tuples::<true, 9>(a, b, n, &mut out, &mut used, raw),
                (true, 11) => stripe_tuples::<true, 11>(a, b, n, &mut out, &mut used, raw),
                (true, 13) => stripe_tuples::<true, 13>(a, b, n, &mut out, &mut used, raw),
                (true, 15) => stripe_tuples::<true, 15>(a, b, n, &mut out, &mut used, raw),
                (true, 17) => stripe_tuples::<true, 17>(a, b, n, &mut out, &mut used, raw),
                (true, 19) => stripe_tuples::<true, 19>(a, b, n, &mut out, &mut used, raw),
                (true, 21) => stripe_tuples::<true, 21>(a, b, n, &mut out, &mut used, raw),
                (true, 23) => stripe_tuples::<true, 23>(a, b, n, &mut out, &mut used, raw),
                (true, _) => stripe_tuples::<true, 7>(a, b, n, &mut out, &mut used, raw),
                (false, 0) => stripe_tuples::<false, 0>(a, b, n, &mut out, &mut used, raw),
                (false, 1) => stripe_tuples::<false, 1>(a, b, n, &mut out, &mut used, raw),
                (false, 2) => stripe_tuples::<false, 2>(a, b, n, &mut out, &mut used, raw),
                (false, 3) => stripe_tuples::<false, 3>(a, b, n, &mut out, &mut used, raw),
                (false, 4) => stripe_tuples::<false, 4>(a, b, n, &mut out, &mut used, raw),
                (false, 5) => stripe_tuples::<false, 5>(a, b, n, &mut out, &mut used, raw),
                (false, 6) => stripe_tuples::<false, 6>(a, b, n, &mut out, &mut used, raw),
                (false, 9) => stripe_tuples::<false, 9>(a, b, n, &mut out, &mut used, raw),
                (false, 11) => stripe_tuples::<false, 11>(a, b, n, &mut out, &mut used, raw),
                (false, 13) => stripe_tuples::<false, 13>(a, b, n, &mut out, &mut used, raw),
                (false, 15) => stripe_tuples::<false, 15>(a, b, n, &mut out, &mut used, raw),
                (false, 17) => stripe_tuples::<false, 17>(a, b, n, &mut out, &mut used, raw),
                (false, 19) => stripe_tuples::<false, 19>(a, b, n, &mut out, &mut used, raw),
                (false, 21) => stripe_tuples::<false, 21>(a, b, n, &mut out, &mut used, raw),
                (false, 23) => stripe_tuples::<false, 23>(a, b, n, &mut out, &mut used, raw),
                _ => stripe_tuples::<false, 7>(a, b, n, &mut out, &mut used, raw),
            }?
        }
        Ok((out, used))
    };
    if count >= 32768
        && std::env::var_os("ASYM_XL_STRIPES").as_deref() == Some(std::ffi::OsStr::new("1"))
    {
        let ((mut a, au), (mut b, bu)) = std::thread::scope(|scope| -> R<_> {
            match std::thread::Builder::new().spawn_scoped(scope, || run(&stripes[..2])) {
                Ok(handle) => {
                    let other = run(&stripes[2..])?;
                    Ok((
                        handle.join().map_err(|_| "JAR1 tuple stripe thread")??,
                        other,
                    ))
                }
                Err(_) => Ok((run(&stripes[..2])?, run(&stripes[2..])?)),
            }
        })?;
        if (0..3).any(|j| au[j].checked_add(bu[j]) != Some(raw[j]))
            || a.len().checked_add(b.len()) != Some(count)
        {
            return Err("JAR1 tuple stripe terminal".into());
        }
        a.append(&mut b);
        return Ok(a);
    }
    let (out, used) = run(&stripes)?;
    if used != raw || out.len() != count {
        return Err("JAR1 tuple terminal".into());
    }
    Ok(out)
}
// Stream the already independent JAR stripes to the literal/match replay
// worker. This avoids waiting for all four to materialize before replay.
fn decode_batches(
    z: &[u8],
    count: usize,
    raw: [usize; 3],
    tx: std::sync::mpsc::Sender<Vec<[u32; 3]>>,
) -> R<()> {
    if z.len() < 8
        || z.get(..4) != Some(b"JAR1")
        || !matches!(z[4], 0..=7 | 9 | 11 | 13 | 15 | 17 | 19 | 21 | 23)
        || z[5..8] != [4, 0, 0]
        || count < 2048
        || count > super::MAX_DATA / 4
        || raw.iter().any(|&n| n < count || n > count * 5)
    {
        return Err("JAR1 header".into());
    }
    let mut p = 8;
    let mut stripes = Vec::with_capacity(4);
    for s in 0..4 {
        let al = read32(z, p)?;
        let bl = read32(z, p + 4)?;
        p += 8;
        let end = p
            .checked_add(al)
            .and_then(|x| x.checked_add(bl))
            .ok_or("JAR1 lengths")?;
        if end > z.len() || al < 5 {
            return Err("JAR1 lengths".into());
        }
        stripes.push((
            &z[p..p + al],
            &z[p + al..end],
            count * (s + 1) / 4 - count * s / 4,
        ));
        p = end;
    }
    if p != z.len() {
        return Err("JAR1 trailing".into());
    }
    let run = |ss: &[(&[u8], &[u8], usize)]| -> R<(Vec<[u32; 3]>, [usize; 3])> {
        let mut out = Vec::with_capacity(ss.iter().map(|x| x.2).sum());
        let mut used = [0usize; 3];
        for &(a, b, n) in ss {
            match (branchless(), z[4]) {
                (true, 0) => stripe_tuples::<true, 0>(a, b, n, &mut out, &mut used, raw),
                (true, 1) => stripe_tuples::<true, 1>(a, b, n, &mut out, &mut used, raw),
                (true, 2) => stripe_tuples::<true, 2>(a, b, n, &mut out, &mut used, raw),
                (true, 3) => stripe_tuples::<true, 3>(a, b, n, &mut out, &mut used, raw),
                (true, 4) => stripe_tuples::<true, 4>(a, b, n, &mut out, &mut used, raw),
                (true, 5) => stripe_tuples::<true, 5>(a, b, n, &mut out, &mut used, raw),
                (true, 6) => stripe_tuples::<true, 6>(a, b, n, &mut out, &mut used, raw),
                (true, 9) => stripe_tuples::<true, 9>(a, b, n, &mut out, &mut used, raw),
                (true, 11) => stripe_tuples::<true, 11>(a, b, n, &mut out, &mut used, raw),
                (true, 13) => stripe_tuples::<true, 13>(a, b, n, &mut out, &mut used, raw),
                (true, 15) => stripe_tuples::<true, 15>(a, b, n, &mut out, &mut used, raw),
                (true, 17) => stripe_tuples::<true, 17>(a, b, n, &mut out, &mut used, raw),
                (true, 19) => stripe_tuples::<true, 19>(a, b, n, &mut out, &mut used, raw),
                (true, 21) => stripe_tuples::<true, 21>(a, b, n, &mut out, &mut used, raw),
                (true, 23) => stripe_tuples::<true, 23>(a, b, n, &mut out, &mut used, raw),
                (true, _) => stripe_tuples::<true, 7>(a, b, n, &mut out, &mut used, raw),
                (false, 0) => stripe_tuples::<false, 0>(a, b, n, &mut out, &mut used, raw),
                (false, 1) => stripe_tuples::<false, 1>(a, b, n, &mut out, &mut used, raw),
                (false, 2) => stripe_tuples::<false, 2>(a, b, n, &mut out, &mut used, raw),
                (false, 3) => stripe_tuples::<false, 3>(a, b, n, &mut out, &mut used, raw),
                (false, 4) => stripe_tuples::<false, 4>(a, b, n, &mut out, &mut used, raw),
                (false, 5) => stripe_tuples::<false, 5>(a, b, n, &mut out, &mut used, raw),
                (false, 6) => stripe_tuples::<false, 6>(a, b, n, &mut out, &mut used, raw),
                (false, 9) => stripe_tuples::<false, 9>(a, b, n, &mut out, &mut used, raw),
                (false, 11) => stripe_tuples::<false, 11>(a, b, n, &mut out, &mut used, raw),
                (false, 13) => stripe_tuples::<false, 13>(a, b, n, &mut out, &mut used, raw),
                (false, 15) => stripe_tuples::<false, 15>(a, b, n, &mut out, &mut used, raw),
                (false, 17) => stripe_tuples::<false, 17>(a, b, n, &mut out, &mut used, raw),
                (false, 19) => stripe_tuples::<false, 19>(a, b, n, &mut out, &mut used, raw),
                (false, 21) => stripe_tuples::<false, 21>(a, b, n, &mut out, &mut used, raw),
                (false, 23) => stripe_tuples::<false, 23>(a, b, n, &mut out, &mut used, raw),
                _ => stripe_tuples::<false, 7>(a, b, n, &mut out, &mut used, raw),
            }?
        }
        Ok((out, used))
    };

    let mut used = [0usize; 3];
    let mut total = 0usize;
    for stripe in &stripes {
        let (v, u) = run(std::slice::from_ref(stripe))?;
        for j in 0..3 {
            used[j] = used[j].checked_add(u[j]).ok_or("JAR batch length")?;
            if used[j] > raw[j] {
                return Err("JAR batch cap".into());
            }
        }
        total += v.len();
        tx.send(v).map_err(|_| "JAR batch disconnected")?;
    }
    if used != raw || total != count {
        return Err("JAR batch terminal".into());
    }
    Ok(())
}
pub(super) struct TuplePipe {
    rx: Option<std::sync::mpsc::Receiver<Vec<[u32; 3]>>>,
    it: std::vec::IntoIter<[u32; 3]>,
    job: Option<std::thread::JoinHandle<R<()>>>,
    seen: usize,
    count: usize,
}
impl TuplePipe {
    pub(super) fn new(z: &[u8], count: usize, raw: [usize; 3]) -> R<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let buf = z.to_vec();
        let job = std::thread::Builder::new()
            .spawn(move || decode_batches(&buf, count, raw, tx))
            .map_err(|_| "JAR batch thread")?;
        Ok(Self {
            rx: Some(rx),
            it: Vec::new().into_iter(),
            job: Some(job),
            seen: 0,
            count,
        })
    }
    pub(super) fn next(&mut self) -> R<[u32; 3]> {
        if self.seen >= self.count {
            return Err("JAR batch extra".into());
        }
        if self.it.len() == 0 {
            self.it = self
                .rx
                .as_ref()
                .ok_or("JAR batch closed")?
                .recv()
                .map_err(|_| "JAR batch short")?
                .into_iter()
        }
        let v = self.it.next().ok_or("JAR batch empty")?;
        self.seen += 1;
        Ok(v)
    }
    pub(super) fn finish(&mut self) -> R<()> {
        if self.seen != self.count || self.it.len() != 0 {
            return Err("JAR batch count".into());
        }
        self.rx.take();
        self.job
            .take()
            .ok_or("JAR batch job")?
            .join()
            .map_err(|_| "JAR batch panic")??;
        Ok(())
    }
}
impl Drop for TuplePipe {
    fn drop(&mut self) {
        self.rx.take();
        if let Some(j) = self.job.take() {
            let _ = j.join();
        }
    }
}
#[cfg(test)]
mod tuple_tests {
    use super::*;
    #[test]
    fn tuple_and_stream_wire_exact() {
        let count = 8193;
        let mut controls: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
        let vals: Vec<[u32; 3]> = (0..count as u32)
            .map(|i| [i % 19, (i * 1009) % 70000, (i * 214013) % 0x3ffffff])
            .collect();
        for v in &vals {
            for j in 0..3 {
                var(&mut controls[j + 1], v[j] as usize)
            }
        }
        let raw = std::array::from_fn(|j| controls[j + 1].len());
        for mode in 0..8 {
            let z = encode_stream(&controls, count, mode, 2000000).unwrap();
            let mut expected = b"JAR1".to_vec();
            expected.extend_from_slice(&[mode, 4, 0, 0]);
            for k in 0..4 {
                let slice = &vals[count * k / 4..count * (k + 1) / 4];
                let (a, b) = match mode {
                    0 => stripe_encode::<true, 0>(slice, 2000000),
                    1 => stripe_encode::<true, 1>(slice, 2000000),
                    2 => stripe_encode::<true, 2>(slice, 2000000),
                    3 => stripe_encode::<true, 3>(slice, 2000000),
                    4 => stripe_encode::<true, 4>(slice, 2000000),
                    5 => stripe_encode::<true, 5>(slice, 2000000),
                    6 => stripe_encode::<true, 6>(slice, 2000000),
                    _ => stripe_encode::<true, 7>(slice, 2000000),
                }
                .unwrap();
                put32(&mut expected, a.len());
                put32(&mut expected, b.len());
                expected.extend(a);
                expected.extend(b)
            }
            assert_eq!(z, expected);
            assert_eq!(decode_tuples(&z, count, raw).unwrap(), vals);
            assert_eq!(
                decode(&z, count, raw).unwrap(),
                [
                    controls[1].clone(),
                    controls[2].clone(),
                    controls[3].clone()
                ]
            );
            for cut in [0, 8, 16, z.len() - 1] {
                assert!(decode_tuples(&z[..cut], count, raw).is_err())
            }
            let mut bad = raw;
            bad[1] += 1;
            assert!(decode_tuples(&z, count, bad).is_err());
            let mut bad = z.clone();
            bad[4] = 8;
            assert!(decode_tuples(&bad, count, raw).is_err());
            let mut bad = z.clone();
            bad.push(0);
            assert!(decode_tuples(&bad, count, raw).is_err())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joint_exact_and_invalid() {
        let count = 8001;
        let mut streams: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
        let mut seed = 17u32;
        for i in 0..count {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let vals = [
                i % 9,
                if i % 17 == 0 {
                    (seed & 0x1ffff) as usize
                } else {
                    i % 16
                },
                if i % 3 == 0 {
                    (seed & 0x3ffffff) as usize
                } else {
                    i % 4
                },
            ];
            for j in 0..3 {
                var(&mut streams[j + 1], vals[j])
            }
        }
        let raw = std::array::from_fn(|j| streams[j + 1].len());
        for mode in 0..2 {
            let v = encode(&streams, count, mode, 1000000).unwrap();
            assert_eq!(
                decode(&v, count, raw).unwrap(),
                [streams[1].clone(), streams[2].clone(), streams[3].clone()]
            );
            for cut in [0, 4, 7, 8, 15, v.len() - 1] {
                assert!(decode(&v[..cut], count, raw).is_err())
            }
            let mut tail = v.clone();
            tail.push(0);
            assert!(decode(&tail, count, raw).is_err());
            let mut bad = v.clone();
            bad[4] = 8;
            assert!(decode(&bad, count, raw).is_err());
            let mut bad = v.clone();
            bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(decode(&bad, count, raw).is_err());
            assert!(decode(&v, count + 1, raw).is_err())
        }
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;
    fn generated(n: usize) -> [Vec<u8>; 4] {
        let mut d = std::array::from_fn(|_| Vec::new());
        let mut x = 17u32;
        for i in 0..n {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let gap = if x & 3 == 0 { (x >> 13) & 63 } else { x & 3 };
            let len = if x & 15 == 0 {
                (x >> 7) & 0x3fff
            } else {
                (x >> 9) & 31
            };
            let dist = if x & 3 == 0 {
                (x >> 3) & 0x1ffffff
            } else if i % 7 == 0 {
                (x >> 5) & 1023
            } else {
                x & 3
            };
            for (j, z) in [gap, len, dist].into_iter().enumerate() {
                var(&mut d[j + 1], z as usize)
            }
        }
        d
    }
    #[test]
    fn exact_reference() {
        for n in [2048, 8193, 65536] {
            let d = generated(n);
            let raw = std::array::from_fn(|i| d[i + 1].len());
            for mode in 0..=1 {
                let a = encode(&d, n, mode, 3000000).unwrap();
                let b = super::super::jointadaptive_ref::encode(&d, n, mode, 3000000).unwrap();
                assert_eq!(a, b);
                assert_eq!(
                    decode(&b, n, raw).unwrap(),
                    super::super::jointadaptive_ref::decode(&a, n, raw).unwrap()
                )
            }
        }
    }
    #[test]
    #[ignore]
    fn micro_speed() {
        let n = 600000;
        let d = generated(n);
        let raw = std::array::from_fn(|i| d[i + 1].len());
        let reference = super::super::jointadaptive_ref::encode(&d, n, 1, 15000000).unwrap();
        for i in 0..6 {
            for k in [i % 2, (i + 1) % 2] {
                let t = std::time::Instant::now();
                let a = if k == 0 {
                    super::super::jointadaptive_ref::encode(&d, n, 1, 15000000)
                } else {
                    encode(&d, n, 1, 15000000)
                }
                .unwrap();
                let pack = t.elapsed().as_secs_f64();
                let t = std::time::Instant::now();
                let b = if k == 0 {
                    super::super::jointadaptive_ref::decode(&reference, n, raw)
                } else {
                    decode(&reference, n, raw)
                }
                .unwrap();
                let open = t.elapsed().as_secs_f64();
                assert_eq!(a, reference);
                assert_eq!(b, [d[1].clone(), d[2].clone(), d[3].clone()]);
                println!("round {i} route {k} pack {pack:.6} open {open:.6}");
            }
        }
    }
}

#[cfg(test)]
mod short_tests {
    use super::*;
    #[test]
    fn short_tree_exact() {
        let vals: Vec<[u32; 3]> = (0u32..65536)
            .map(|i| [i % 20, i.wrapping_mul(1023) % 65536, i % 4])
            .collect();
        for m in 0..8 {
            let (a, b) = match m {
                0 => stripe_encode::<true, 0>(&vals, 1048576),
                1 => stripe_encode::<true, 1>(&vals, 1048576),
                2 => stripe_encode::<true, 2>(&vals, 1048576),
                3 => stripe_encode::<true, 3>(&vals, 1048576),
                4 => stripe_encode::<true, 4>(&vals, 1048576),
                5 => stripe_encode::<true, 5>(&vals, 1048576),
                6 => stripe_encode::<true, 6>(&vals, 1048576),
                _ => stripe_encode::<true, 7>(&vals, 1048576),
            }
            .unwrap();
            let mut expected: [Vec<u8>; 3] = std::array::from_fn(|_| Vec::new());
            for v in &vals {
                for j in 0..3 {
                    var(&mut expected[j], v[j] as usize)
                }
            }
            let raw = std::array::from_fn(|j| expected[j].len());
            let mut out = std::array::from_fn(|_| Vec::new());
            match m {
                0 => stripe_decode::<true, 0>(&a, &b, vals.len(), &mut out, raw),
                1 => stripe_decode::<true, 1>(&a, &b, vals.len(), &mut out, raw),
                2 => stripe_decode::<true, 2>(&a, &b, vals.len(), &mut out, raw),
                3 => stripe_decode::<true, 3>(&a, &b, vals.len(), &mut out, raw),
                4 => stripe_decode::<true, 4>(&a, &b, vals.len(), &mut out, raw),
                5 => stripe_decode::<true, 5>(&a, &b, vals.len(), &mut out, raw),
                6 => stripe_decode::<true, 6>(&a, &b, vals.len(), &mut out, raw),
                _ => stripe_decode::<true, 7>(&a, &b, vals.len(), &mut out, raw),
            }
            .unwrap();
            assert_eq!(out, expected)
        }
    }
}

#[cfg(test)]
mod new_context_tests {
    use super::*;
    #[test]
    fn exact_new_modes_and_bad() {
        let mut x = 12345u32;
        let mut vals = Vec::new();
        for i in 0..4096 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            vals.push([
                if i % 3 != 0 { 0 } else { x % 65536 },
                if i % 7 != 0 { 0 } else { x % 4096 },
                if i % 5 == 0 { 0 } else { x % 16777216 },
            ]);
        }
        let mut raw = [0usize; 3];
        for v in &vals {
            for j in 0..3 {
                raw[j] += super::super::varlen(v[j] as usize);
            }
        }
        for mode in [9, 11] {
            let mut z = b"JAR1".to_vec();
            z.extend_from_slice(&[mode, 4, 0, 0]);
            for s in 0..4 {
                let v = &vals[s * 1024..(s + 1) * 1024];
                let (a, b) = if mode == 9 {
                    stripe_encode::<true, 9>(v, 1 << 20)
                } else {
                    stripe_encode::<true, 11>(v, 1 << 20)
                }
                .unwrap();
                put32(&mut z, a.len());
                put32(&mut z, b.len());
                z.extend(a);
                z.extend(b);
            }
            assert_eq!(decode_tuples(&z, vals.len(), raw).unwrap(), vals);
            let bytes = decode(&z, vals.len(), raw).unwrap();
            for j in 0..3 {
                let mut expected = Vec::new();
                for v in &vals {
                    var(&mut expected, v[j] as usize)
                }
                assert_eq!(bytes[j], expected);
            }
            assert!(decode_tuples(&z[..z.len() - 1], vals.len(), raw).is_err());
        }
    }
}
