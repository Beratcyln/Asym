/* JAR1: independent adaptive joint integer event coder.  Contiguous stripes
restart integer probability trees; low residual bits bypass the arithmetic
state. Context derives only from earlier controls in decoding order. */
use super::{getvar, put32, read32, var};
type R<T> = Result<T, String>;
const TOTAL: u32 = 4096;
const TOP: u32 = 1 << 24;
const NCTX: usize = 32;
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
            let mut c = self.cache;
            for _ in 0..self.pending {
                self.out.push(c.wrapping_add(carry));
                c = 255
            }
            self.cache = (u >> 24) as u8;
            self.pending = 0
        }
        self.pending += 1;
        self.low = (u << 8) as u64;
    }
    #[inline]
    fn bit(&mut self, p: &mut u16, b: u32) {
        let bound = (self.range >> 12) * (*p as u32);
        if b == 0 {
            self.range = bound
        } else {
            self.low += bound as u64;
            self.range -= bound
        }
        update(p, b);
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
    #[inline]
    fn bit(&mut self, p: &mut u16) -> R<u32> {
        let bound = (self.range >> 12) * (*p as u32);
        let b = if self.code < bound {
            self.range = bound;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            1
        };
        update(p, b);
        if self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | (*self.d.get(self.p).ok_or("JAR1 range short")? as u32);
            self.p += 1
        }
        Ok(b)
    }
    fn finish(&self) -> R<()> {
        if self.p != self.d.len() || self.code != 0 {
            return Err("JAR1 range terminal".into());
        }
        Ok(())
    }
}
#[inline]
fn update(p: &mut u16, b: u32) {
    let a = *p as u32;
    *p = if b == 0 {
        (a + ((TOTAL - a) >> 5)).min(TOTAL - 1) as u16
    } else {
        (a - (a >> 5)).max(1) as u16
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
#[inline]
fn cx(field: usize, prev: &[u32; 3], cur: &[u32; 3]) -> usize {
    match field {
        0 => bucket(prev[0]) * 4 + usize::from(prev[1] >= 8) * 2 + usize::from(prev[2] < 4),
        1 => bucket(cur[0]) * 4 + bucket(prev[1]).min(3),
        _ => bucket(cur[1]) * 4 + usize::from(cur[0] != 0) * 2 + usize::from(prev[2] < 4),
    }
}
struct Models {
    tree: Vec<u16>,
    res: Vec<u16>,
}
impl Models {
    fn new() -> Self {
        Self {
            tree: vec![2048; 3 * NCTX * 128],
            res: vec![2048; 3 * 32 * 16 * 4],
        }
    }
}
#[inline]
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
#[inline]
fn join(c: u32, low: u32) -> R<u32> {
    if c < 16 {
        return Ok(c);
    }
    let w = 4 + (c as usize - 16) / 4;
    if w >= 30 {
        return Err("JAR1 class width".into());
    }
    let k = w - 2;
    Ok((1 << w) | (((c - 16) & 3) << k) | low)
}
fn stripe_encode(vals: &[[u32; 3]], mode: u8, cap: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut a = Enc::new();
    let mut b = Bits::new();
    let mut m = Models::new();
    let mut prev = [0u32; 3];
    for cur in vals {
        for field in 0..3 {
            let (c, k, low) = split(cur[field]);
            if c >= 128 {
                return None;
            }
            let base = (field * NCTX + cx(field, &prev, cur)) * 128;
            let mut node = 1usize;
            for j in (0..7).rev() {
                let bit = (c >> j) & 1;
                a.bit(&mut m.tree[base + node], bit);
                node = node * 2 + bit as usize
            }
            let top = if mode == 1 { k.min(4) } else { 0 };
            let mut rp = 1usize;
            for j in (0..top).rev() {
                let bit = (low >> (k - top + j)) & 1;
                let ri = (((field * 32 + k) * 4 + ((c as usize) & 3)) * 16) + rp;
                a.bit(&mut m.res[ri], bit);
                rp = rp * 2 + bit as usize
            }
            let rest = k - top;
            b.push(low & ((1 << rest) - 1), rest);
        }
        prev = *cur;
        if a.out.len() + a.pending + b.out.len() >= cap {
            return None;
        }
    }
    Some((a.finish(), b.finish()))
}
fn stripe_decode(
    a: &[u8],
    b: &[u8],
    count: usize,
    mode: u8,
    out: &mut [Vec<u8>; 3],
    raw: [usize; 3],
) -> R<()> {
    let (mut a, mut b, mut m) = (Dec::new(a)?, ReadBits::new(b), Models::new());
    let mut prev = [0u32; 3];
    for _ in 0..count {
        let mut cur = [0u32; 3];
        for field in 0..3 {
            let base = (field * NCTX + cx(field, &prev, &cur)) * 128;
            let mut node = 1usize;
            for _ in 0..7 {
                node = node * 2 + a.bit(&mut m.tree[base + node])? as usize
            }
            let c = (node - 128) as u32;
            let k = if c < 16 {
                0
            } else {
                let w = 4 + (c as usize - 16) / 4;
                if w >= 30 {
                    return Err("JAR1 class width".into());
                }
                w - 2
            };
            let top = if mode == 1 { k.min(4) } else { 0 };
            let (mut rp, mut hi) = (1usize, 0u32);
            for _ in 0..top {
                let ri = (((field * 32 + k) * 4 + ((c as usize) & 3)) * 16) + rp;
                let bit = a.bit(&mut m.res[ri])?;
                hi = hi * 2 + bit;
                rp = rp * 2 + bit as usize
            }
            let rest = k - top;
            cur[field] = join(c, (hi << rest) | b.pop(rest)?)?;
            var(&mut out[field], cur[field] as usize);
            if out[field].len() > raw[field] {
                return Err("JAR1 raw overflow".into());
            }
        }
        prev = cur;
    }
    a.finish()?;
    b.finish()
}
pub(super) fn encode(
    streams: &[Vec<u8>; 4],
    count: usize,
    mode: u8,
    cap: usize,
) -> Option<Vec<u8>> {
    if count < 2048 || mode > 1 || cap < 64 {
        return None;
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
        let (a, b) = stripe_encode(&vals[x..y], mode, cap.checked_sub(z.len() + 8)?)?;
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
pub(super) fn decode(z: &[u8], count: usize, raw: [usize; 3]) -> R<[Vec<u8>; 3]> {
    if z.len() < 8
        || z.get(..4) != Some(b"JAR1")
        || z[4] > 1
        || z[5..8] != [4, 0, 0]
        || count < 2048
        || count > super::MAX_DATA / 4
        || raw.iter().any(|&n| n < count || n > count * 5)
    {
        return Err("JAR1 header".into());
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
        stripe_decode(
            &z[p..p + al],
            &z[p + al..end],
            count * (s + 1) / 4 - count * s / 4,
            z[4],
            &mut out,
            raw,
        )?;
        p = end
    }
    if p != z.len() || (0..3).any(|j| out[j].len() != raw[j]) {
        return Err("JAR1 terminal".into());
    }
    Ok(out)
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
            bad[4] = 2;
            assert!(decode(&bad, count, raw).is_err());
            let mut bad = v.clone();
            bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(decode(&bad, count, raw).is_err());
            assert!(decode(&v, count + 1, raw).is_err())
        }
    }
}
