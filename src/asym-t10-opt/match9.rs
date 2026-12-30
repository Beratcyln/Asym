/* LZM9: independent reversible LZ match streams with original byte rANS.
No third-party compressor. Optional caller-supplied own residual codec.
Established LZ/ANS math, implementation and framing are our own. */
#[path = "direct.rs"]
pub mod direct;
#[path = "jointadaptive.rs"]
mod jointadaptive;
#[cfg(test)]
#[path = "jointadaptive_ref.rs"]
mod jointadaptive_ref;
#[path = "pepatch.rs"]
mod pepatch;
#[path = "predict.rs"]
mod predict;
#[path = "tokenliteral.rs"]
mod tokenliteral;
pub const MAX_DATA: usize = 16 << 20;
pub const MAX_HISTORY: usize = 64 << 20;
pub const HEADER: usize = 60;
pub const HISTORY_STRIDE: usize = 8;
const MIN_MATCH: usize = 4;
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

type R<T> = Result<T, String>;

const fn crc_tables() -> [[u32; 256]; 8] {
    let mut t = [[0; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut v = i as u32;
        let mut j = 0;
        while j < 8 {
            v = (v >> 1) ^ if v & 1 != 0 { 0xedb88320 } else { 0 };
            j += 1
        }
        t[0][i] = v;
        i += 1
    }
    let mut k = 1;
    while k < 8 {
        i = 0;
        while i < 256 {
            let v = t[k - 1][i];
            t[k][i] = (v >> 8) ^ t[0][(v & 255) as usize];
            i += 1
        }
        k += 1
    }
    t
}
static CRC: [[u32; 256]; 8] = crc_tables();
fn crc_reference(d: &[u8]) -> u32 {
    let mut c = !0u32;
    let mut i = 0;
    while i + 8 <= d.len() {
        let a = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) ^ c;
        let b = u32::from_le_bytes(d[i + 4..i + 8].try_into().unwrap());
        c = CRC[7][(a & 255) as usize]
            ^ CRC[6][((a >> 8) & 255) as usize]
            ^ CRC[5][((a >> 16) & 255) as usize]
            ^ CRC[4][(a >> 24) as usize]
            ^ CRC[3][(b & 255) as usize]
            ^ CRC[2][((b >> 8) & 255) as usize]
            ^ CRC[1][((b >> 16) & 255) as usize]
            ^ CRC[0][(b >> 24) as usize];
        i += 8
    }
    while i < d.len() {
        c = (c >> 8) ^ CRC[0][((c ^ d[i] as u32) & 255) as usize];
        i += 1
    }
    !c
}
const fn crc16_tables() -> [[u32; 256]; 16] {
    let mut t = [[0; 256]; 16];
    let a = crc_tables();
    let mut i = 0;
    while i < 8 {
        t[i] = a[i];
        i += 1
    }
    while i < 16 {
        let mut j = 0;
        while j < 256 {
            let v = t[i - 1][j];
            t[i][j] = (v >> 8) ^ t[0][(v & 255) as usize];
            j += 1
        }
        i += 1
    }
    t
}
static CRC16: [[u32; 256]; 16] = crc16_tables();
pub(crate) fn crc(d: &[u8]) -> u32 {
    if d.len() < 256 {
        return crc_reference(d);
    }
    let mut c = !0u32;
    let mut chunks = d.chunks_exact(16);
    for q in &mut chunks {
        let a = u32::from_le_bytes(q[..4].try_into().unwrap()) ^ c;
        c = CRC16[15][(a & 255) as usize]
            ^ CRC16[14][((a >> 8) & 255) as usize]
            ^ CRC16[13][((a >> 16) & 255) as usize]
            ^ CRC16[12][(a >> 24) as usize]
            ^ CRC16[11][q[4] as usize]
            ^ CRC16[10][q[5] as usize]
            ^ CRC16[9][q[6] as usize]
            ^ CRC16[8][q[7] as usize]
            ^ CRC16[7][q[8] as usize]
            ^ CRC16[6][q[9] as usize]
            ^ CRC16[5][q[10] as usize]
            ^ CRC16[4][q[11] as usize]
            ^ CRC16[3][q[12] as usize]
            ^ CRC16[2][q[13] as usize]
            ^ CRC16[1][q[14] as usize]
            ^ CRC16[0][q[15] as usize];
    }
    for &b in chunks.remainder() {
        c = (c >> 8) ^ CRC16[0][((c ^ b as u32) & 255) as usize]
    }
    !c
}
#[cfg(test)]
mod crc16_tests {
    use super::*;
    #[test]
    fn exact() {
        let mut x = 19u32;
        let data: Vec<u8> = (0..1048576)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        for n in (0..1025).chain([65535, 65536, 65537, 1048575, 1048576]) {
            assert_eq!(crc(&data[..n]), crc_reference(&data[..n]));
        }
        assert_eq!(crc(b"123456789"), 0xcbf43926);
    }
}
fn put32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_le_bytes())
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
fn rans_encode(d: &[u8], order1: bool) -> Option<Vec<u8>> {
    if d.len() < 64 {
        return None;
    }
    let mut h = [0u32; 256];
    for &b in d {
        h[b as usize] += 1
    }
    let global = model(&h);
    let mut best = rans_frame(d, &global, &[]);
    // Selected static order-1 contexts with exact serialized metadata cost.
    if order1 && d.len() >= 4096 {
        let mut hs = vec![[0u32; 256]; 256];
        for i in 1..d.len() {
            hs[d[i - 1] as usize][d[i] as usize] += 1
        }
        let mut contexts: Vec<Option<Model>> = (0..256).map(|_| None).collect();
        let mut chosen = 0;
        for (c, h) in hs.iter().enumerate() {
            let n: u32 = h.iter().sum();
            if n < 96 {
                continue;
            }
            let m = model(h);
            if cost(h, &global) - cost(h, &m) > 8.0 * (model_wire_len(&m) + 2) as f64 + 16.0 {
                contexts[c] = Some(m);
                chosen += 1
            }
        }
        if chosen > 0 {
            let v = rans_frame(d, &global, &contexts);
            if v.len() < best.len() {
                best = v
            }
        }
    }
    if best.len() < d.len() {
        Some(best)
    } else {
        None
    }
}
fn rans_decode(d: &[u8], n: usize) -> R<Vec<u8>> {
    if n == 0 || n > MAX_DATA * 2 {
        return Err("LZM9 rANS size".into());
    }
    let mode = *d.first().ok_or("LZM9 rANS header")?;
    if mode > 1 {
        return Err("LZM9 rANS mode".into());
    }
    let mut p = 1;
    let global = read_table(d, &mut p)?;
    let mut contexts: Vec<Option<Box<[u32; TOT]>>> = Vec::new();
    if mode == 1 {
        contexts = (0..256).map(|_| None).collect();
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
    let mask = (TOT as u32) - 1;
    let mut out = vec![0u8; n];
    if mode == 0 {
        let g: &[u32; TOT] = &global;
        let (mut s0, mut s1, mut s2, mut s3) = (x[0], x[1], x[2], x[3]);
        let mut i = 0usize;
        let dlen = d.len();
        while i + 4 <= n {
            let v0 = g[(s0 & mask) as usize];
            let v1 = g[(s1 & mask) as usize];
            let v2 = g[(s2 & mask) as usize];
            let v3 = g[(s3 & mask) as usize];
            s0 = ((v0 >> 20) + 1) * (s0 >> SCALE) + ((v0 >> 8) & mask);
            s1 = ((v1 >> 20) + 1) * (s1 >> SCALE) + ((v1 >> 8) & mask);
            s2 = ((v2 >> 20) + 1) * (s2 >> SCALE) + ((v2 >> 8) & mask);
            s3 = ((v3 >> 20) + 1) * (s3 >> SCALE) + ((v3 >> 8) & mask);
            if p + 8 <= dlen {
                while s0 < RANS_L {
                    s0 = (s0 << 8) | (d[p] as u32);
                    p += 1
                }
                while s1 < RANS_L {
                    s1 = (s1 << 8) | (d[p] as u32);
                    p += 1
                }
                while s2 < RANS_L {
                    s2 = (s2 << 8) | (d[p] as u32);
                    p += 1
                }
                while s3 < RANS_L {
                    s3 = (s3 << 8) | (d[p] as u32);
                    p += 1
                }
            } else {
                while s0 < RANS_L {
                    s0 = (s0 << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                    p += 1
                }
                while s1 < RANS_L {
                    s1 = (s1 << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                    p += 1
                }
                while s2 < RANS_L {
                    s2 = (s2 << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                    p += 1
                }
                while s3 < RANS_L {
                    s3 = (s3 << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                    p += 1
                }
            }
            out[i] = v0 as u8;
            out[i + 1] = v1 as u8;
            out[i + 2] = v2 as u8;
            out[i + 3] = v3 as u8;
            i += 4;
        }
        x = [s0, s1, s2, s3];
        while i < n {
            let s = &mut x[i & 3];
            let v = g[(*s & mask) as usize];
            *s = ((v >> 20) + 1) * (*s >> SCALE) + ((v >> 8) & mask);
            while *s < RANS_L {
                *s = (*s << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                p += 1
            }
            out[i] = v as u8;
            i += 1;
        }
    } else {
        let tables: [&[u32; TOT]; 256] =
            std::array::from_fn(|c| contexts[c].as_deref().unwrap_or(&global));
        let mut t: &[u32; TOT] = &global;
        let dlen = d.len();
        for i in 0..n {
            let s = &mut x[i & 3];
            let v = t[(*s & mask) as usize];
            *s = ((v >> 20) + 1) * (*s >> SCALE) + ((v >> 8) & mask);
            if p + 2 <= dlen {
                while *s < RANS_L {
                    *s = (*s << 8) | (d[p] as u32);
                    p += 1
                }
            } else {
                while *s < RANS_L {
                    *s = (*s << 8) | (*d.get(p).ok_or("LZM9 rANS truncated")? as u32);
                    p += 1
                }
            }
            let b = v as u8;
            out[i] = b;
            t = tables[b as usize];
        }
    }
    if p != d.len() || x.iter().any(|&s| s != RANS_L) {
        return Err("LZM9 rANS terminal".into());
    }
    Ok(out)
}

#[inline]
fn hash32(x: u32) -> u32 {
    let mut v = x;
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846ca68b);
    v ^ (v >> 16)
}
#[inline]
fn hash64(x: u64) -> u64 {
    let mut v = x;
    v ^= v >> 30;
    v = v.wrapping_mul(0xbf58476d1ce4e5b9);
    v ^= v >> 27;
    v = v.wrapping_mul(0x94d049bb133111eb);
    v ^ (v >> 31)
}
struct View<'a> {
    h: &'a [u8],
    d: &'a [u8],
}
impl<'a> View<'a> {
    #[inline]
    fn n(&self) -> usize {
        self.h.len() + self.d.len()
    }
    #[inline]
    fn at(&self, p: usize) -> u8 {
        if p < self.h.len() {
            self.h[p]
        } else {
            self.d[p - self.h.len()]
        }
    }
    #[inline]
    fn word4(&self, p: usize) -> u32 {
        if p + 4 <= self.h.len() {
            u32::from_le_bytes(self.h[p..p + 4].try_into().unwrap())
        } else if p >= self.h.len() {
            let q = p - self.h.len();
            u32::from_le_bytes(self.d[q..q + 4].try_into().unwrap())
        } else {
            u32::from_le_bytes([self.at(p), self.at(p + 1), self.at(p + 2), self.at(p + 3)])
        }
    }
    #[inline]
    fn word8(&self, p: usize) -> u64 {
        if p + 8 <= self.h.len() {
            u64::from_le_bytes(self.h[p..p + 8].try_into().unwrap())
        } else if p >= self.h.len() {
            let q = p - self.h.len();
            u64::from_le_bytes(self.d[q..q + 8].try_into().unwrap())
        } else {
            let mut x = 0u64;
            for j in 0..8 {
                x |= (self.at(p + j) as u64) << (8 * j)
            }
            x
        }
    }
    #[inline]
    fn lcp(&self, p: usize, q: usize) -> usize {
        let target = &self.d[p - self.h.len()..];
        if q >= self.h.len() {
            return common(target, &self.d[q - self.h.len()..]);
        }
        let part = &self.h[q..];
        let k = common(target, part);
        if k == part.len() && k < target.len() {
            k + common(&target[k..], self.d)
        } else {
            k
        }
    }
}
// Long equal prefixes benefit from wide vector loads. The 8-byte
// scalar rejection stays first; non-AVX2 systems use the previous SSE2 path.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn common_avx2(a: &[u8], b: &[u8], mut k: usize, n: usize) -> usize {
    use std::arch::x86_64::*;
    while k + 32 <= n {
        let x = _mm256_loadu_si256(a.as_ptr().add(k) as *const __m256i);
        let y = _mm256_loadu_si256(b.as_ptr().add(k) as *const __m256i);
        let m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(x, y)) as u32;
        if m != u32::MAX {
            return k + (!m).trailing_zeros() as usize;
        }
        k += 32
    }
    while k + 8 <= n {
        let x = u64::from_le_bytes(a[k..k + 8].try_into().unwrap())
            ^ u64::from_le_bytes(b[k..k + 8].try_into().unwrap());
        if x != 0 {
            return k + x.trailing_zeros() as usize / 8;
        }
        k += 8
    }
    while k < n && a[k] == b[k] {
        k += 1
    }
    k
}
#[inline]
fn common(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut k = 0;
    // Most mismatches end within 8 bytes. Compare that word first, then
    // use SSE2 only for long equal prefixes; all loads bounded by n.
    #[cfg(target_arch = "x86_64")]
    if n >= 8 {
        let x = u64::from_le_bytes(a[..8].try_into().unwrap())
            ^ u64::from_le_bytes(b[..8].try_into().unwrap());
        if x != 0 {
            return x.trailing_zeros() as usize / 8;
        }
        k = 8;
        if n >= 128 && std::is_x86_feature_detected!("avx2") {
            return unsafe { common_avx2(a, b, k, n) };
        }
        use std::arch::x86_64::*;
        while k + 16 <= n {
            let mask = unsafe {
                let x = _mm_loadu_si128(a.as_ptr().add(k) as *const __m128i);
                let y = _mm_loadu_si128(b.as_ptr().add(k) as *const __m128i);
                _mm_movemask_epi8(_mm_cmpeq_epi8(x, y))
            } as u32;
            if mask != 0xffff {
                return k + (!mask).trailing_zeros() as usize;
            }
            k += 16
        }
    }
    while k + 8 <= n {
        let x = u64::from_le_bytes(a[k..k + 8].try_into().unwrap())
            ^ u64::from_le_bytes(b[k..k + 8].try_into().unwrap());
        if x != 0 {
            return k + x.trailing_zeros() as usize / 8;
        }
        k += 8
    }
    while k < n && a[k] == b[k] {
        k += 1
    }
    k
}
fn slot_count(n: usize, div: usize, lo: usize, hi: usize) -> usize {
    (n / div).max(lo).next_power_of_two().min(hi)
}
use std::sync::Arc;
const DICT_SHORT: usize = 1 << 18;
const DICT_LONG: usize = 1 << 21;
type DictTable = Vec<[u64; 2]>;
/// Per-record packed chronological updates. 21/18 low bits = bucket,
/// remaining bits = offset from absolute base. Absolute u64 safety retained.
struct DictLog {
    base: u64,
    long: Vec<u64>,
    short: Vec<u64>,
}
const EPOCH_DEFAULT: usize = 4 << 20;
const EPOCH_LOGS: usize = 64;
/// Producer-only epoch index. Base immutable for a sequence of appends;
/// pending logs shared by snapshot without copying the full hash tables.
pub struct HistoryIndex {
    short: Arc<DictTable>,
    long: Arc<DictTable>,
    end: u64,
    tail: Vec<u8>,
    pending: Vec<Arc<DictLog>>,
    pending_bytes: usize,
    epoch: usize,
    projected: bool,
}
#[derive(Clone)]
pub struct HistorySnapshot {
    short: Arc<DictTable>,
    long: Arc<DictTable>,
    end: u64,
    pending: Vec<Arc<DictLog>>,
    projected: bool,
}
impl HistoryIndex {
    pub fn new() -> Self {
        Self::new_with_epoch(EPOCH_DEFAULT)
    }
    /// 1?16MiB threshold. A single larger record may form its own epoch.
    pub fn new_with_epoch(epoch_bytes: usize) -> Self {
        Self {
            short: Arc::new(vec![[0; 2]; DICT_SHORT]),
            long: Arc::new(vec![[0; 2]; DICT_LONG]),
            end: 0,
            tail: Vec::new(),
            pending: Vec::new(),
            pending_bytes: 0,
            epoch: epoch_bytes.clamp(1 << 20, 16 << 20),
            projected: false,
        }
    }
    pub fn new_projected() -> Self {
        let mut x = Self::new_with_epoch(EPOCH_DEFAULT);
        x.projected = true;
        x
    }
    pub fn snapshot(&self) -> HistorySnapshot {
        HistorySnapshot {
            short: self.short.clone(),
            long: self.long.clone(),
            end: self.end,
            pending: self.pending.clone(),
            projected: self.projected,
        }
    }
    #[allow(dead_code)]
    pub fn position(&self) -> u64 {
        self.end
    }
    /// Base consolidation only at epoch boundaries. Existing snapshots keep
    /// the old base and logs, immutable; no mutable data shared with workers.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let short = Arc::make_mut(&mut self.short);
        let long = Arc::make_mut(&mut self.long);
        #[inline]
        fn put(t: &mut [u64; 2], p: u64) {
            let q = p + 1;
            if t[0] != q {
                t[1] = t[0];
                t[0] = q
            }
        }
        for log in &self.pending {
            for &v in &log.short {
                let p = log.base + (v >> 18);
                put(&mut short[v as usize & (DICT_SHORT - 1)], p)
            }
            for &v in &log.long {
                let p = log.base + (v >> 21);
                put(&mut long[v as usize & (DICT_LONG - 1)], p)
            }
        }
        self.pending.clear();
        self.pending_bytes = 0;
    }
    pub fn append(&mut self, d: &[u8]) {
        if d.is_empty() {
            return;
        }
        let old = self.end;
        let end = old
            .checked_add(d.len() as u64)
            .expect("history offset overflow");
        // Avoid oversized epoch; preserve the same chronological keys as COW.
        if self.pending_bytes.saturating_add(d.len()) > self.epoch
            || self.pending.len() >= EPOCH_LOGS
        {
            self.flush()
        }
        let mut boundary = self.tail.clone();
        boundary.extend_from_slice(&d[..d.len().min(7)]);
        let base = old - self.tail.len() as u64;
        let mut short = Vec::with_capacity(d.len().min(1 << 20) + 7);
        let mut long = Vec::with_capacity(d.len().min(MAX_HISTORY) / HISTORY_STRIDE + 2);
        for p in 0..self.tail.len() {
            let pos = base + p as u64;
            if p + 4 <= boundary.len() && pos + 4 > old && end - pos <= 1 << 20 {
                let k = hash32(u32::from_le_bytes(boundary[p..p + 4].try_into().unwrap())) as usize
                    & (DICT_SHORT - 1);
                short.push(((pos - base) << 18) | k as u64);
            }
            if p + 8 <= boundary.len()
                && pos + 8 > old
                && end - pos <= MAX_HISTORY as u64
                && pos % HISTORY_STRIDE as u64 == 0
            {
                let k = ((hash64(u64::from_le_bytes(boundary[p..p + 8].try_into().unwrap())) >> 8)
                    as usize)
                    & (DICT_LONG - 1);
                long.push(((pos - base) << 21) | k as u64);
            }
        }
        if d.len() >= 4 {
            for p in d.len().saturating_sub(1 << 20)..=d.len() - 4 {
                let k = hash32(u32::from_le_bytes(d[p..p + 4].try_into().unwrap())) as usize
                    & (DICT_SHORT - 1);
                short.push(((old + p as u64 - base) << 18) | k as u64);
            }
        }
        if d.len() >= 8 {
            let skip = d.len().saturating_sub(MAX_HISTORY);
            let start =
                skip + ((HISTORY_STRIDE - (old as usize + skip) % HISTORY_STRIDE) % HISTORY_STRIDE);
            if start <= d.len() - 8 {
                for p in (start..=d.len() - 8).step_by(HISTORY_STRIDE) {
                    let k = ((hash64(u64::from_le_bytes(d[p..p + 8].try_into().unwrap())) >> 8)
                        as usize)
                        & (DICT_LONG - 1);
                    long.push(((old + p as u64 - base) << 21) | k as u64);
                }
            }
        }
        if d.len() >= 7 {
            self.tail = d[d.len() - 7..].to_vec()
        } else {
            self.tail.extend_from_slice(d);
            if self.tail.len() > 7 {
                self.tail.drain(..self.tail.len() - 7);
            }
        }
        self.end = end;
        self.pending_bytes = self.pending_bytes.saturating_add(d.len());
        if !short.is_empty() || !long.is_empty() {
            self.pending.push(Arc::new(DictLog { base, long, short }));
        }
        if self.pending_bytes >= self.epoch || self.pending.len() >= EPOCH_LOGS {
            self.flush()
        }
    }
}
impl HistorySnapshot {
    #[allow(dead_code)]
    pub fn position(&self) -> u64 {
        self.end
    }
    /// Pre-seed worker local tables from pending logs, then normal current
    /// inserts overwrite these newest contributions. Base fill supplies older
    /// candidates only when a local bucket has fewer than two valid entries.
    fn seed(&self, short: &mut [[u32; 2]], long: &mut [[u32; 2]], h: usize, d: &[u8]) {
        let lower = self.end - h as u64;
        let near = self.end - (1 << 20).min(h) as u64;
        // Only buckets reachable by a subsequent current-file query can affect a
        // candidate. Preserve chronological newest-two inserts on those buckets.
        // Apply only when the pending logs are much larger than current input.
        let projected = self.projected
            && d.len() >= 4096
            && self
                .pending
                .iter()
                .map(|x| x.long.len() + x.short.len())
                .sum::<usize>()
                > d.len() * 2;
        let (sm, lm) = if projected {
            let mut sm = vec![0u64; DICT_SHORT / 64];
            let mut lm = vec![0u64; DICT_LONG / 64];
            for b in d.windows(4) {
                let k =
                    (hash32(u32::from_le_bytes(b.try_into().unwrap())) as usize) & (DICT_SHORT - 1);
                sm[k >> 6] |= 1u64 << (k & 63)
            }
            for b in d.windows(8) {
                let k = ((hash64(u64::from_le_bytes(b.try_into().unwrap())) >> 8) as usize)
                    & (DICT_LONG - 1);
                lm[k >> 6] |= 1u64 << (k & 63)
            }
            (Some(sm), Some(lm))
        } else {
            (None, None)
        };
        #[inline]
        fn marked(mask: &Option<Vec<u64>>, k: usize) -> bool {
            mask.as_ref()
                .is_none_or(|m| ((m[k >> 6] >> (k & 63)) & 1) != 0)
        }
        #[inline]
        fn put(t: &mut [u32; 2], p: usize) {
            let q = (p + 1) as u32;
            if t[0] != q {
                t[1] = t[0];
                t[0] = q
            }
        }
        for log in &self.pending {
            let start = log.short.partition_point(|&v| log.base + (v >> 18) < near);
            for &v in &log.short[start..] {
                let p = log.base + (v >> 18);
                if p < self.end {
                    let k = v as usize & (DICT_SHORT - 1);
                    if marked(&sm, k) {
                        put(&mut short[k], (p - lower) as usize)
                    }
                }
            }
            let start = log.long.partition_point(|&v| log.base + (v >> 21) < lower);
            for &v in &log.long[start..] {
                let p = log.base + (v >> 21);
                if p < self.end {
                    let k = v as usize & (DICT_LONG - 1);
                    if marked(&lm, k) {
                        put(&mut long[k], (p - lower) as usize)
                    }
                }
            }
        }
    }
    #[inline]
    fn fill(&self, c: &mut [u32], bucket: &[u64; 2], h: usize, short: bool) {
        if c[1] != 0 {
            return;
        }
        let lower = self.end - h as u64;
        let cap = if short { (1 << 20).min(h) } else { h };
        let mut n = usize::from(c[0] != 0);
        for &q in bucket {
            if q == 0 {
                continue;
            }
            let p = q - 1;
            if p < lower || p >= self.end || self.end - p > cap as u64 {
                continue;
            }
            c[n] = (p - lower + 1) as u32;
            n += 1;
            if n == 2 {
                break;
            }
        }
    }
}

/// Q5 fixed-point bit costs for independent gap/length/distance byte streams.
/// Adaptive histograms represent emitted controls, not raw input. Smoothing
/// and floor avoid overcommitting to tiny/early observed distributions.
#[allow(dead_code)]
struct BitCost {
    prefix: Vec<u32>,
    counts: [[u32; 256]; 3],
    tot: [u32; 3],
    price: [[u16; 256]; 3],
    literal: [u16; 256],
    events: usize,
    mode: u8,
    refresh_rate: usize,
}
impl BitCost {
    fn new(d: &[u8], qbits: usize, mode: u8) -> Self {
        Self::new_priced(d, qbits, mode, None)
    }
    fn new_priced(d: &[u8], qbits: usize, mode: u8, override_bonus: Option<usize>) -> Self {
        let mut raw = [1u32; 256];
        for &b in d {
            raw[b as usize] += 1
        }
        let sum = (d.len() + 256) as f64;
        let mut literal = [0u16; 256];
        for i in 0..256 {
            let signal = (32.0 * (sum / raw[i] as f64).log2()).round() as usize;
            literal[i] = ((signal + qbits) / 2).clamp(48, 288) as u16;
        }
        let mut counts = [[1u32; 256]; 3];
        for i in 0..3 {
            for j in 0..16 {
                counts[i][j] += 16 / (j as u32 + 1);
            }
        }
        for j in 0..4 {
            counts[2][j] += 24 / (j as u32 + 1)
        }
        let tot = std::array::from_fn(|i| counts[i].iter().sum());
        let mut prefix = Vec::with_capacity(d.len() + 1);
        prefix.push(0u32);
        let mut acc = 0u32;
        if mode >= 7 {
            // Condition literal price on the previous actual byte. Global prior
            // prevents rare contexts from becoming unrealistically cheap.
            let mut hist = vec![0u32; 65536];
            let mut rows = [0u32; 256];
            let mut prev = 0usize;
            for &b in d {
                hist[(prev << 8) | b as usize] += 1;
                rows[prev] += 1;
                prev = b as usize;
            }
            let mut table = vec![0u16; 65536];
            let bonus = match mode {
                8 | 10 => 12,
                9 => override_bonus.unwrap_or_else(|| {
                    std::env::var(if d.starts_with(b"PGO1") {
                        "ASYM_T_PE_COST_BONUS"
                    } else if d.starts_with(b"ELT1") {
                        "ASYM_T_ELF_COST_BONUS"
                    } else if d.starts_with(b"FTS1") || d.starts_with(b"FTG1") {
                        "ASYM_T_FONT_COST_BONUS"
                    } else {
                        "ASYM_T_COST_BONUS"
                    })
                    .ok()
                    .or_else(|| std::env::var("ASYM_T_COST_BONUS").ok())
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|v| matches!(v, 0 | 4 | 8 | 12 | 16 | 20 | 24 | 28 | 32 | 40))
                    .unwrap_or(24)
                }),
                _ => 0,
            };
            for prev in 0..256 {
                let denom = rows[prev] as f64 + 32.;
                for b in 0..256 {
                    let count = hist[(prev << 8) | b];
                    if count == 0 {
                        continue;
                    }
                    let freq = count as f64 + 32. * raw[b] as f64 / sum;
                    let signal = (32. * (denom / freq).log2()).round() as usize;
                    table[(prev << 8) | b] = ((signal + qbits) / 2 + bonus).clamp(48, 255) as u16;
                }
            }
            let mut prev = 0usize;
            for &b in d {
                acc = acc.wrapping_add(table[(prev << 8) | b as usize] as u32);
                prefix.push(acc);
                prev = b as usize;
            }
        } else {
            for &b in d {
                acc = acc.wrapping_add(literal[b as usize] as u32);
                prefix.push(acc)
            }
        }
        let mut m = Self {
            prefix,
            counts,
            tot,
            price: [[0; 256]; 3],
            literal,
            events: 0,
            mode,
            refresh_rate: if mode == 9 {
                std::env::var("ASYM_T_REFRESH")
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|v| matches!(v, 128 | 256 | 512 | 1024 | 2048))
                    .unwrap_or(256)
            } else if mode == 3 {
                512
            } else {
                256
            },
        };
        m.refresh();
        m
    }
    fn refresh(&mut self) {
        for i in 0..3 {
            let total = self.tot[i] as f64;
            let mut cache = [0u16; 257];
            for j in 0..256 {
                let count = self.counts[i][j] as usize;
                let p = if count < cache.len() && cache[count] != 0 {
                    cache[count]
                } else {
                    let bits = (32.0 * (total / count as f64).log2()).round() as u16;
                    let p = if self.mode == 3 {
                        ((bits as u32 + 256) / 2).clamp(96, 320) as u16
                    } else {
                        bits.clamp(48, 320)
                    };
                    if count < cache.len() {
                        cache[count] = p
                    }
                    p
                };
                self.price[i][j] = p;
            }
        }
    }
    #[inline]
    fn ctrl(&self, stream: usize, mut v: usize) -> usize {
        let prices = &self.price[stream];
        if v < 128 {
            return prices[v] as usize;
        }
        let mut cost = prices[((v as u8) | 128) as usize] as usize;
        v >>= 7;
        if v < 128 {
            return cost + prices[v] as usize;
        }
        cost += prices[((v as u8) | 128) as usize] as usize;
        v >>= 7;
        while v >= 128 {
            cost += prices[((v as u8) | 128) as usize] as usize;
            v >>= 7
        }
        cost + prices[v] as usize
    }
    #[inline]
    fn lit(&self, pos: usize, len: usize, qbits: usize) -> usize {
        // For short matches where cost differences matter, use symbol-specific
        // static prices. For long runs approximate from first 16 + remaining mean.
        let k = if self.mode >= 7 { len } else { len.min(16) };
        let local = self.prefix[pos + k].wrapping_sub(self.prefix[pos]) as usize;
        local + (len - k) * qbits
    }
    fn update(&mut self, values: [usize; 3]) {
        for (i, mut v) in values.into_iter().enumerate() {
            while v >= 128 {
                self.counts[i][((v as u8) | 128) as usize] += 1;
                self.tot[i] += 1;
                v >>= 7
            }
            self.counts[i][v] += 1;
            self.tot[i] += 1;
        }
        self.events += 1;
        if self.events == 64 || self.events == 128 || self.events & (self.refresh_rate - 1) == 0 {
            self.refresh()
        }
    }
}

#[inline(always)]
fn anchor16(kind: u8, h: u64) -> bool {
    match kind {
        3 => h & 1 == 0,
        4 => h & 3 == 0,
        _ => true,
    }
}
#[derive(Clone, Copy, Default)]
struct HashMemo {
    pos: usize,
    word4: u32,
    short: u32,
    long: u64,
    deep: u64,
}
struct Finder<'a> {
    memo: [std::cell::Cell<HashMemo>; 16],
    prefetch: bool,
    table_prefetch: bool,
    index: Option<&'a HistorySnapshot>,
    v: View<'a>,
    short: Vec<[u32; 2]>,
    long: Vec<[u32; 2]>,
    sm: usize,
    lm: usize,
    qbits: usize,
    deep: Option<Vec<[u32; 4]>>,
    deep16: Option<Vec<[u32; 2]>>,
    deep_kind: u8,
    prune: u8,
    short_min: usize,
    short_floor: i64,
    short_credit: i64,
    near3: Option<Vec<u32>>,
    near3_limit: usize,
    near3_sparse: u8,
    oldrep: u8,
    old_reps: [usize; 4],
    near3_small: Option<Vec<u16>>,
    near3_sample: u8,
    hc_head: Vec<u32>,
    hc_prev: Vec<u32>,
    hc_mask: usize,
    hc_depth: usize,
    hc_base: usize,
}
#[derive(Clone, Copy, Default)]
struct Hit {
    len: usize,
    dist: usize,
    gain: i64,
}
impl<'a> Finder<'a> {
    fn new(h: &'a [u8], d: &'a [u8], history_stride: usize) -> Self {
        let sc = slot_count(d.len() + h.len().min(1 << 20), 4, 1 << 14, 1 << 18);
        let lc = slot_count(d.len() + h.len(), 4, 1 << 15, 1 << 21);
        let mut hist = [0u32; 256];
        for &x in d {
            hist[x as usize] += 1
        }
        let ent: f64 = hist
            .iter()
            .filter(|&&x| x != 0)
            .map(|&x| {
                let p = x as f64 / d.len() as f64;
                -p * p.log2()
            })
            .sum();
        let qbits = ((ent / 8.0 * 256.0) as usize).clamp(64, 256);
        let mut f = Self {
            memo: std::array::from_fn(|_| std::cell::Cell::new(HashMemo::default())),
            prefetch: std::env::var_os("ASYM_T5_PREFETCH").is_some(),
            table_prefetch: h.is_empty()
                && d.len() >= 256 * 1024
                && std::env::var_os("ASYM_T9_PREFETCH_TABLES").is_some(),
            index: None,
            v: View { h, d },
            short: vec![[0; 2]; sc],
            long: vec![[0; 2]; lc],
            sm: sc - 1,
            lm: lc - 1,
            qbits,
            deep: None,
            deep16: None,
            deep_kind: 0,
            prune: 0,
            short_min: MIN_MATCH,
            short_floor: 32,
            short_credit: 0,
            near3: None,
            near3_limit: 0,
            near3_sparse: 0,
            oldrep: 0,
            old_reps: [0; 4],
            near3_small: None,
            near3_sample: 0,
            hc_head: Vec::new(),
            hc_prev: Vec::new(),
            hc_mask: 0,
            hc_depth: 0,
            hc_base: 0,
        };
        // Recent history is fully indexed for short matches; longer history
        // uses content-selected unaligned 8-byte anchors (same substring => same anchor).
        let start = h.len().saturating_sub(1 << 20);
        if h.len() > 1 << 20 {
            // Stride covers long matches irrespective of offset: querying all
            // source offsets finds an indexed matching anchor within stride-1 bytes.
            let stride = history_stride;
            // A local match query/insert can only touch a long hash bucket that
            // appears among its own 8-byte windows. Other initial history buckets
            // are unreachable for this job; omit their writes, including collisions.
            // Same order and newest two candidates on every reachable bucket.
            // Only build this exact projection when history dominates job length.
            let relevant = if h.len() >= 8 << 20 && h.len() / 8 >= d.len() && d.len() >= 65536 {
                let mut mark = vec![0u64; (f.lm + 1).div_ceil(64)];
                for q in 0..=d.len() - 8 {
                    let k = ((hash64(u64::from_le_bytes(d[q..q + 8].try_into().unwrap())) >> 8)
                        as usize)
                        & f.lm;
                    mark[k >> 6] |= 1u64 << (k & 63)
                }
                Some(mark)
            } else {
                None
            };
            if h.len() >= 8 {
                if let Some(ref mark) = relevant {
                    for p in (0..=h.len() - 8).step_by(stride) {
                        let key = hash64(u64::from_le_bytes(h[p..p + 8].try_into().unwrap()));
                        let i = ((key >> 8) as usize) & f.lm;
                        if (mark[i >> 6] >> (i & 63)) & 1 != 0 {
                            Self::put(&mut f.long[i], p);
                        }
                    }
                } else {
                    for p in (0..=h.len() - 8).step_by(stride) {
                        let key = hash64(u64::from_le_bytes(h[p..p + 8].try_into().unwrap()));
                        let i = ((key >> 8) as usize) & f.lm;
                        Self::put(&mut f.long[i], p);
                    }
                }
            }
        } else if h.len() >= 8 {
            for p in 0..=h.len() - 8 {
                let key = hash64(u64::from_le_bytes(h[p..p + 8].try_into().unwrap()));
                let i = ((key >> 8) as usize) & f.lm;
                Self::put(&mut f.long[i], p);
            }
        }
        if h.len() >= 4 {
            for p in start..=h.len() - 4 {
                let i = hash32(u32::from_le_bytes(h[p..p + 4].try_into().unwrap())) as usize & f.sm;
                Self::put(&mut f.short[i], p);
            }
        }
        f
    }
    fn indexed(h: &'a [u8], d: &'a [u8], index: &'a HistorySnapshot) -> Self {
        if h.len() <= 1 << 20 || index.end < h.len() as u64 {
            return Self::new(h, d, HISTORY_STRIDE);
        }
        let mut hist = [0u32; 256];
        for &x in d {
            hist[x as usize] += 1
        }
        let ent: f64 = hist
            .iter()
            .filter(|&&x| x != 0)
            .map(|&x| {
                let p = x as f64 / d.len() as f64;
                -p * p.log2()
            })
            .sum();
        let qbits = ((ent / 8.0 * 256.0) as usize).clamp(64, 256);
        let mut f = Self {
            memo: std::array::from_fn(|_| std::cell::Cell::new(HashMemo::default())),
            prefetch: std::env::var_os("ASYM_T5_PREFETCH").is_some(),
            table_prefetch: h.is_empty()
                && d.len() >= 256 * 1024
                && std::env::var_os("ASYM_T9_PREFETCH_TABLES").is_some(),
            index: Some(index),
            v: View { h, d },
            short: vec![[0; 2]; DICT_SHORT],
            long: vec![[0; 2]; DICT_LONG],
            sm: DICT_SHORT - 1,
            lm: DICT_LONG - 1,
            qbits,
            deep: None,
            deep16: None,
            deep_kind: 0,
            prune: 0,
            short_min: MIN_MATCH,
            short_floor: 32,
            short_credit: 0,
            near3: None,
            near3_limit: 0,
            near3_sparse: 0,
            oldrep: 0,
            old_reps: [0; 4],
            near3_small: None,
            near3_sample: 0,
            hc_head: Vec::new(),
            hc_prev: Vec::new(),
            hc_mask: 0,
            hc_depth: 0,
            hc_base: 0,
        };
        index.seed(&mut f.short, &mut f.long, h.len(), d);
        f
    }
    #[inline]
    fn put(s: &mut [u32; 2], p: usize) {
        let q = (p + 1) as u32;
        if s[0] != q {
            s[1] = s[0];
            s[0] = q;
        }
    }
    fn enable_deep(&mut self, stride: usize, kind: u8) {
        self.deep_kind = kind;
        let cells = (self.v.n() / 8).next_power_of_two().clamp(1 << 16, 1 << 20);
        let mut a = vec![[0u32; 4]; cells];
        let mut b = if kind == 2 {
            Some(vec![[0u32; 2]; cells])
        } else {
            None
        };
        let h = self.v.h;
        if h.len() >= 8 {
            for p in (0..=h.len() - 8).step_by(stride) {
                let x = u64::from_le_bytes(h[p..p + 8].try_into().unwrap());
                if !matches!(kind, 1 | 3 | 4) || p + 16 <= h.len() && anchor16(kind, hash64(x)) {
                    let k = (if matches!(kind, 1 | 3 | 4) {
                        hash64(
                            x ^ u64::from_le_bytes(h[p + 8..p + 16].try_into().unwrap())
                                .rotate_left(23),
                        )
                    } else {
                        hash64(x)
                    } as usize)
                        & (cells - 1);
                    if kind == 2 {
                        let q = (p + 1) as u32;
                        if a[k][0] != q {
                            a[k][1] = a[k][0];
                            a[k][0] = q
                        }
                    } else {
                        Self::put_deep(&mut a[k], p);
                    }
                }
                if let Some(ref mut z) = b {
                    if p + 16 <= h.len() {
                        let k = hash64(
                            x ^ u64::from_le_bytes(h[p + 8..p + 16].try_into().unwrap())
                                .rotate_left(23),
                        ) as usize
                            & (cells - 1);
                        Self::put(&mut z[k], p);
                    }
                }
            }
        }
        self.deep = Some(a);
        self.deep16 = b;
    }
    #[inline]
    fn put_deep(a: &mut [u32; 4], p: usize) {
        let q = (p + 1) as u32;
        if a[0] != q {
            a.copy_within(0..3, 1);
            a[0] = q;
        }
    }
    fn enable_hc(&mut self, depth: usize) {
        let hcap = if std::env::var_os("ASYM_FAST_BWT").is_some() {
            self.v.d.len().min(2 << 20)
        } else {
            self.v.d.len().min(8 << 20)
        };
        let hwin = self.v.h.len().min(hcap);
        let base = self.v.h.len() - hwin;
        let span = self.v.n() - base;
        let bits = if span >= 4 << 20 {
            20
        } else if span >= 1 << 20 {
            19
        } else {
            17
        };
        let hsize = 1usize << bits;
        self.hc_head = vec![0u32; hsize];
        self.hc_prev = vec![0u32; span];
        self.hc_mask = hsize - 1;
        self.hc_depth = depth;
        self.hc_base = base;
        // Seed history tail into hash chain
        let hend = self.v.h.len();
        if hend >= base + 4 {
            for p in base..=hend - 4 {
                let k = hash32(self.v.word4(p)) as usize & self.hc_mask;
                let idx = p - base;
                self.hc_prev[idx] = self.hc_head[k];
                self.hc_head[k] = (idx + 1) as u32;
            }
        }
    }
    #[inline(always)]
    fn insert_hc(&mut self, p: usize) {
        if self.hc_depth == 0 || p < self.hc_base || p + 4 > self.v.n() {
            return;
        }
        let idx = p - self.hc_base;
        if idx >= self.hc_prev.len() {
            return;
        }
        let m = self.memo(p);
        if (m.word4 ^ (m.word4 >> 8)) & 0x00ff_ffff == 0
            && p > self.hc_base
            && self.v.at(p - 1) == (m.word4 as u8)
            && (p & 15) != 0
        {
            return;
        }
        let k = m.short as usize & self.hc_mask;
        let head = self.hc_head[k];
        let cur = (idx + 1) as u32;
        if head != cur {
            self.hc_prev[idx] = head;
            self.hc_head[k] = cur;
        }
    }
    #[inline(always)]
    fn word3(&self, p: usize) -> u32 {
        if p + 4 <= self.v.n() {
            self.v.word4(p) & 0xff_ffff
        } else {
            self.v.at(p) as u32
                | ((self.v.at(p + 1) as u32) << 8)
                | ((self.v.at(p + 2) as u32) << 16)
        }
    }
    #[inline(always)]
    fn key3(&self, x: u32) -> usize {
        if self.near3_sparse >= 4 {
            x as usize & 65535
        } else if self.near3_sparse >= 2 {
            ((x ^ (x >> 11)).wrapping_mul(0x9e3779b1) >> 16) as usize
        } else {
            hash32(x) as usize & 65535
        }
    }
    #[inline(always)]
    fn near_sample(&self, x: u32) -> bool {
        self.near3_sample == 0 || ((x ^ (x >> 8) ^ (x >> 16)) & 1) == 0
    }
    #[inline]
    fn enable_near3(&mut self, limit: usize) {
        self.near3_sparse = std::env::var("ASYM_NEAR3_SPARSE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|x| matches!(x, 1 | 2 | 3 | 4 | 5))
            .unwrap_or(0);
        self.near3_sample = usize::from(std::env::var_os("ASYM_NEAR3_SAMPLE").is_some()) as u8;
        self.near3_limit = limit;
        if std::env::var_os("ASYM_NEAR3_COMPACT").is_some() {
            self.near3_small = Some(vec![0u16; 1 << 16]);
        } else {
            self.near3 = Some(vec![0u32; 1 << 16]);
        }
        let end = self.v.h.len();
        for p in end.saturating_sub(limit)..end.saturating_sub(2) {
            self.insert_near3(p);
        }
    }
    #[inline(always)]
    fn insert_near3(&mut self, p: usize) {
        if self.near3_limit != 0 && p + 3 <= self.v.n() {
            let w = self.word3(p);
            if !self.near_sample(w) {
                return;
            }
            let k = self.key3(w);
            if let Some(t) = self.near3_small.as_mut() {
                t[k] = p as u16;
            } else if let Some(t) = self.near3.as_mut() {
                t[k] = (p + 1) as u32;
            }
        }
    }
    #[inline(always)]
    fn near_lookup(&self, p: usize, key: u32) -> Option<usize> {
        if self.near3_limit == 0 || !self.near_sample(key) {
            return None;
        }
        let k = self.key3(key);
        if let Some(t) = self.near3_small.as_ref() {
            let dist = (p as u16).wrapping_sub(t[k]) as usize;
            if dist != 0 && dist <= self.near3_limit {
                return p.checked_sub(dist);
            }
            return None;
        }
        let x = self.near3.as_ref()?[k];
        if x != 0 {
            Some(x as usize - 1)
        } else {
            None
        }
    }
    #[inline(always)]
    fn memo(&self, p: usize) -> HashMemo {
        let c = &self.memo[p & if self.table_prefetch { 15 } else { 3 }];
        let v = c.get();
        if v.pos == p + 1 {
            return v;
        }
        let word4 = self.v.word4(p);
        let short = hash32(word4);
        let (long, deep) = if p + 8 <= self.v.n() {
            let word = self.v.word8(p);
            let l = hash64(word);
            let deep = if p + 16 <= self.v.n()
                && (self.deep_kind == 2
                    || matches!(self.deep_kind, 1 | 3 | 4) && anchor16(self.deep_kind, l))
            {
                hash64(word ^ self.v.word8(p + 8).rotate_left(23))
            } else {
                l
            };
            (l, deep)
        } else {
            (0, 0)
        };
        let v = HashMemo {
            pos: p + 1,
            word4,
            short,
            long,
            deep,
        };
        c.set(v);
        v
    }
    #[inline(always)]
    fn prefetch_tables(&self, p: usize) {
        if !self.table_prefetch || p + 4 > self.v.n() {
            return;
        }
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            let m = self.memo(p);
            unsafe {
                _mm_prefetch(
                    self.short.as_ptr().add(m.short as usize & self.sm) as *const i8,
                    _MM_HINT_T0,
                );
                if p + 8 <= self.v.n() {
                    _mm_prefetch(
                        self.long.as_ptr().add((m.long >> 8) as usize & self.lm) as *const i8,
                        _MM_HINT_T0,
                    );
                    if let Some(a) = self.deep.as_ref() {
                        if !matches!(self.deep_kind, 1 | 3 | 4)
                            || p + 16 <= self.v.n() && anchor16(self.deep_kind, m.long)
                        {
                            let k = (if matches!(self.deep_kind, 1 | 3 | 4) {
                                m.deep
                            } else {
                                m.long
                            } as usize)
                                & (a.len() - 1);
                            _mm_prefetch(a.as_ptr().add(k) as *const i8, _MM_HINT_T0)
                        }
                    }
                    if let Some(a) = self.deep16.as_ref() {
                        if p + 16 <= self.v.n() {
                            _mm_prefetch(
                                a.as_ptr().add(m.deep as usize & (a.len() - 1)) as *const i8,
                                _MM_HINT_T0,
                            )
                        }
                    }
                }
            }
        }
    }
    #[inline]
    fn insert_run(&mut self, start: usize, end: usize) {
        if self.table_prefetch {
            for p in start..(start + 3).min(end) {
                self.prefetch_tables(p);
            }
            for p in start..end {
                if p + 3 < end {
                    self.prefetch_tables(p + 3)
                }
                self.insert(p)
            }
        } else {
            for p in start..end {
                self.insert(p)
            }
        }
    }
    #[inline]
    fn insert(&mut self, p: usize) {
        if self.near3_sparse == 0 || self.near3_sparse == 5 {
            self.insert_near3(p);
        }
        if self.hc_depth != 0 {
            self.insert_hc(p);
        }

        let memo = if p + 4 <= self.v.n() {
            let m = self.memo(p);
            let k = m.short as usize & self.sm;
            Self::put(&mut self.short[k], p);
            m
        } else {
            return;
        };
        if p + 8 <= self.v.n() {
            let hash = memo.long;
            let k = ((hash >> 8) as usize) & self.lm;
            Self::put(&mut self.long[k], p);
            if let Some(a) = self.deep.as_mut() {
                if !matches!(self.deep_kind, 1 | 3 | 4)
                    || p + 16 <= self.v.n() && anchor16(self.deep_kind, hash)
                {
                    let k = (if matches!(self.deep_kind, 1 | 3 | 4) {
                        memo.deep
                    } else {
                        hash
                    } as usize)
                        & (a.len() - 1);
                    if self.deep_kind == 2 {
                        let q = (p + 1) as u32;
                        if a[k][0] != q {
                            a[k][1] = a[k][0];
                            a[k][0] = q
                        }
                    } else {
                        Self::put_deep(&mut a[k], p);
                    }
                }
            }
            if let Some(z) = self.deep16.as_mut() {
                if p + 16 <= self.v.n() {
                    let k = memo.deep as usize & (z.len() - 1);
                    Self::put(&mut z[k], p);
                }
            }
        }
    }
    fn skip(&mut self, p: usize, n: usize) {
        if matches!(self.near3_sparse, 1 | 2 | 4) {
            for q in (p + n.saturating_sub(4))..p + n {
                self.insert_near3(q)
            }
        }
        // Keep short offsets around boundaries, and sparse interior anchors.
        if n <= 96 {
            self.insert_run(p, p + n)
        } else {
            self.insert_run(p, p + 32);
            let mut q = p + 32;
            while q < p + n - 32 {
                if self.table_prefetch && q + 8 < p + n - 32 {
                    self.prefetch_tables(q + 8)
                }
                self.insert(q);
                q += 8
            }
            self.insert_run(p + n - 32, p + n)
        }
    }
    fn find(&self, p: usize, gap: usize, recent: &[usize; 4]) -> Hit {
        self.find_cost_cap(p, gap, recent, None, self.hc_depth)
    }
    fn find_cost(&self, p: usize, gap: usize, recent: &[usize; 4], model: Option<&BitCost>) -> Hit {
        self.find_cost_cap(p, gap, recent, model, self.hc_depth)
    }
    fn find_cost_cap(
        &self,
        p: usize,
        gap: usize,
        recent: &[usize; 4],
        model: Option<&BitCost>,
        hc_cap: usize,
    ) -> Hit {
        if p + 4 > self.v.n() {
            return self.find_rep(p, gap, recent, model);
        }
        let memo = self.memo(p);
        if self.table_prefetch {
            self.prefetch_tables(p + 1)
        }
        let key4 = memo.word4;
        let mut c = [0u32; 12];
        let s = memo.short as usize & self.sm;
        c[..2].copy_from_slice(&self.short[s]);
        if let Some(ix) = self.index {
            ix.fill(&mut c[..2], &ix.short[s], self.v.h.len(), true);
        }
        let long_hash = memo.long;
        if p + 8 <= self.v.n() {
            let l = ((long_hash >> 8) as usize) & self.lm;
            c[2..4].copy_from_slice(&self.long[l]);
            if let Some(ix) = self.index {
                ix.fill(&mut c[2..4], &ix.long[l], self.v.h.len(), false);
            }
        }
        for (i, &r) in recent.iter().enumerate() {
            if r != 0 && r <= p {
                c[4 + i] = (p - r + 1) as u32
            }
        }
        if let Some(a) = self.deep.as_ref() {
            if p + 8 <= self.v.n()
                && (!matches!(self.deep_kind, 1 | 3 | 4)
                    || p + 16 <= self.v.n() && anchor16(self.deep_kind, long_hash))
            {
                let k = (if matches!(self.deep_kind, 1 | 3 | 4) {
                    memo.deep
                } else {
                    long_hash
                } as usize)
                    & (a.len() - 1);
                if self.deep_kind == 2 {
                    c[8..10].copy_from_slice(&a[k][..2]);
                } else {
                    c[8..].copy_from_slice(&a[k]);
                }
            }
        }
        if let Some(z) = self.deep16.as_ref() {
            if p + 16 <= self.v.n() {
                let k = memo.deep as usize & (z.len() - 1);
                c[10..12].copy_from_slice(&z[k]);
            }
        }
        #[cfg(target_arch = "x86_64")]
        if self.prefetch {
            use std::arch::x86_64::*;
            for &x in &c {
                if x == 0 {
                    continue;
                }
                let q = x as usize - 1;
                if q >= p {
                    continue;
                }
                unsafe {
                    let ptr = if q < self.v.h.len() {
                        self.v.h.as_ptr().add(q)
                    } else {
                        self.v.d.as_ptr().add(q - self.v.h.len())
                    };
                    _mm_prefetch(ptr as *const i8, _MM_HINT_T0)
                }
            }
        }
        let gap_bits = model.map_or(0, |m| m.ctrl(0, gap));
        let gap_len = varlen(gap);
        let mut best = Hit::default();
        let mut seen = 0u64;
        for i in 0..c.len() {
            if c[i] == 0 {
                continue;
            }
            let q = c[i] as usize - 1;
            if q >= p || self.v.word4(q) != key4 {
                continue;
            }
            if self.prune != 0 {
                let bit = 1u64 << (c[i] & 63);
                if seen & bit != 0 && c[..i].contains(&c[i]) {
                    continue;
                }
                seen |= bit;
            } else if c[..i].contains(&c[i]) {
                continue;
            }
            let dist = p - q;
            let dc = recent.iter().position(|&d| d == dist).unwrap_or(dist + 3);
            if self.prune == 2 && best.len >= 32 {
                if let Some(m) = model {
                    let k = best.len - 8;
                    // If the candidate mismatches here, it cannot extend past k.
                    // The literal price is nondecreasing; each length code costs >=48.
                    // Strict inequality preserves equal-gain longest-match tie behavior.
                    if self.v.at(p + k - 1) != self.v.at(q + k - 1) {
                        let upper = m.lit(p - self.v.h.len(), k, self.qbits) as i64
                            - (gap_bits + m.ctrl(2, dc) + 48 + 32) as i64;
                        if upper < best.gain {
                            continue;
                        }
                    }
                }
            }
            let len = self.v.lcp(p, q);
            if len < MIN_MATCH {
                continue;
            }
            let cost = if model.is_none() {
                gap_len + varlen(len - self.short_min) + varlen(dc)
            } else {
                0
            };
            let gain = if let Some(m) = model {
                let lit = m.lit(p - self.v.h.len(), len, self.qbits);
                let bits = gap_bits + m.ctrl(1, len - self.short_min) + m.ctrl(2, dc) + 32;
                lit as i64 - bits as i64
            } else {
                (len * self.qbits) as i64 - (cost * 256) as i64
            };
            if gain > best.gain || (gain == best.gain && len > best.len) {
                best = Hit { len, dist, gain }
            }
            if model.is_none() && len == self.v.n() - p && cost <= 3 {
                break;
            }
        }
        if hc_cap != 0 && self.hc_depth != 0 && p >= self.hc_base && best.len < 128 {
            let k = memo.short as usize & self.hc_mask;
            let mut cur = self.hc_head[k];
            // Avoid pathological long hash chains on 4x repeated bytes (e.g. 0x00000000 padding in .rdata!)
            let uniform4 = (key4 ^ (key4 >> 8)) & 0x00ff_ffff == 0;
            let mut steps = if uniform4 && best.len >= 16 {
                hc_cap.min(4)
            } else {
                hc_cap
            };
            let nlim = self.v.n();
            let mut best_tail = if best.len >= MIN_MATCH && p + best.len < nlim {
                self.v.at(p + best.len - 1)
            } else {
                0
            };
            while cur != 0 && steps > 0 {
                steps -= 1;
                let idx = cur as usize - 1;
                let q = self.hc_base + idx;
                cur = self.hc_prev[idx];
                if q >= p {
                    continue;
                }
                if best.len >= MIN_MATCH && p + best.len < nlim {
                    let dist = p - q;
                    if dist > 4096 && self.v.at(q + best.len - 1) != best_tail {
                        continue;
                    }
                }
                if self.v.word4(q) != key4 {
                    continue;
                }
                let len = self.v.lcp(p, q);
                if len < MIN_MATCH {
                    continue;
                }
                let dist = p - q;
                let dc = recent.iter().position(|&d| d == dist).unwrap_or(dist + 3);
                let gain = if let Some(m) = model {
                    let lit = m.lit(p - self.v.h.len(), len, self.qbits);
                    let bits = gap_bits + m.ctrl(1, len - self.short_min) + m.ctrl(2, dc) + 32;
                    lit as i64 - bits as i64
                } else {
                    let cost = gap_len + varlen(len - self.short_min) + varlen(dc);
                    (len * self.qbits) as i64 - (cost * 256) as i64
                };
                if gain > best.gain || (gain == best.gain && len > best.len) {
                    best = Hit { len, dist, gain };
                    if best.len >= MIN_MATCH && p + best.len < nlim {
                        best_tail = self.v.at(p + best.len - 1);
                    }
                }
                if len >= 128 {
                    break;
                }
            }
        }
        if self.hc_depth != 0 && self.short_min < MIN_MATCH && best.len <= 5 {
            let rep = self.find_rep(p, gap, recent, model);
            if rep.len != 0 && rep.gain > best.gain {
                return rep;
            }
        }
        if best.gain >= if model.is_some() { 96 } else { 128 } {
            best
        } else {
            self.find_rep(p, gap, recent, model)
        }
    }
    // Collect Pareto-optimal (len, dist) candidates at position `p` for forward DP optimal parsing.
    // Guarantees strictly increasing `len` with smallest `dist` for each length, plus all recent-offset matches.
    #[inline]
    fn collect_dp_matches(
        &self,
        p: usize,
        recent: &[usize; 4],
        out: &mut Vec<(usize, usize)>,
        hc_cap: usize,
    ) {
        out.clear();
        let nlim = self.v.n();
        if p + self.short_min > nlim {
            return;
        }
        // 1. Recent-offset matches (can be short_min..=max, very cheap distance code 0..3!)
        let mut best_rep_len = 0usize;
        for &dist in recent {
            if dist == 0 || dist > p {
                continue;
            }
            let q = p - dist;
            let len = self.v.lcp(p, q);
            if len >= self.short_min {
                out.push((len, dist));
                if len > best_rep_len {
                    best_rep_len = len;
                }
            }
        }
        if best_rep_len >= 256 {
            return;
        }
        // 2. Near 3-byte match (if near3 enabled and distance <= near3_limit)
        if self.short_min == 3 && self.near3_limit != 0 && p + 3 <= nlim {
            let key3 = self.word3(p);
            if let Some(q) = self.near_lookup(p, key3) {
                if q < p
                    && p - q <= self.near3_limit
                    && self.word3(q) == key3
                    && !recent.contains(&(p - q))
                {
                    out.push((3, p - q));
                }
            }
        }
        if p + 4 > nlim {
            return;
        }
        // 3. Walk deep hash chain FIRST (newest-first = strictly increasing distance => true Pareto frontier!)
        let memo = self.memo(p);
        let key4 = memo.word4;
        let mut best_len = MIN_MATCH - 1;
        let mut best_dist_for_len = usize::MAX;
        let mut check_cand = |q: usize, out: &mut Vec<(usize, usize)>| -> usize {
            if q >= p {
                return best_len;
            }
            let dist = p - q;
            if best_len >= MIN_MATCH
                && p + best_len < nlim
                && dist > best_dist_for_len
                && self.v.at(p + best_len) != self.v.at(q + best_len)
            {
                return best_len;
            }
            if self.v.word4(q) != key4 {
                return best_len;
            }
            let len = self.v.lcp(p, q);
            if len >= MIN_MATCH && (len > best_len || (len == best_len && dist < best_dist_for_len))
            {
                if len > best_len {
                    out.push((len, dist));
                    best_len = len;
                    best_dist_for_len = dist;
                } else {
                    if let Some(last) = out.last_mut() {
                        if last.0 == len {
                            last.1 = dist;
                            best_dist_for_len = dist;
                        }
                    }
                }
            }
            best_len
        };
        let mut cur_best = MIN_MATCH - 1;
        if hc_cap != 0 && self.hc_depth != 0 && p >= self.hc_base {
            let k = memo.short as usize & self.hc_mask;
            let mut cur = self.hc_head[k];
            let uniform4 = (key4 ^ (key4 >> 8)) & 0x00ff_ffff == 0;
            let mut steps = if uniform4 { hc_cap.min(8) } else { hc_cap };
            while cur != 0 && steps > 0 {
                steps -= 1;
                let idx = cur as usize - 1;
                let q = self.hc_base + idx;
                cur = self.hc_prev[idx];
                cur_best = check_cand(q, out);
                if cur_best >= 128 {
                    break;
                }
                if cur_best >= 32 {
                    steps = steps.min(4);
                }
            }
        }
        if cur_best < 128 {
            let s = memo.short as usize & self.sm;
            for &x in &self.short[s] {
                if x != 0 {
                    let _ = check_cand(x as usize - 1, out);
                }
            }
            if p + 8 <= nlim {
                let l = ((memo.long >> 8) as usize) & self.lm;
                for &x in &self.long[l] {
                    if x != 0 {
                        let _ = check_cand(x as usize - 1, out);
                    }
                }
                if let Some(a) = self.deep.as_ref() {
                    if !matches!(self.deep_kind, 1 | 3 | 4)
                        || p + 16 <= nlim && anchor16(self.deep_kind, memo.long)
                    {
                        let k = (if matches!(self.deep_kind, 1 | 3 | 4) {
                            memo.deep
                        } else {
                            memo.long
                        } as usize)
                            & (a.len() - 1);
                        for &x in &a[k] {
                            if x != 0 {
                                let _ = check_cand(x as usize - 1, out);
                            }
                        }
                    }
                }
            }
        }
    }
    // Only probe existing recent offsets after the normal hash finder misses.
    #[inline]
    fn find_rep(&self, p: usize, gap: usize, recent: &[usize; 4], model: Option<&BitCost>) -> Hit {
        let mut best = Hit::default();
        if self.short_min >= MIN_MATCH || p + self.short_min > self.v.n() {
            return best;
        }
        let Some(m) = model else { return best };
        let gap_bits = m.ctrl(0, gap);
        let key3 = if self.short_min == 3 {
            Some(self.word3(p))
        } else {
            None
        };
        for (code, &dist) in recent.iter().enumerate() {
            if dist == 0 || dist > p {
                continue;
            }
            let q = p - dist;
            let len = if let Some(key) = key3 {
                if self.word3(q) != key {
                    continue;
                }
                3
            } else {
                if self.v.at(p) != self.v.at(q) || self.v.at(p + 1) != self.v.at(q + 1) {
                    continue;
                }
                if p + 3 <= self.v.n() && self.v.at(p + 2) == self.v.at(q + 2) {
                    3
                } else {
                    2
                }
            };
            if len < self.short_min {
                continue;
            }
            let gain = m.lit(p - self.v.h.len(), len, self.qbits) as i64
                - (gap_bits + m.ctrl(1, len - self.short_min) + m.ctrl(2, code) + 32) as i64
                + if gap != 0 {
                    self.short_credit.min(gap_bits as i64)
                } else {
                    0
                };
            if gain >= self.short_floor
                && (gain > best.gain || (gain == best.gain && len > best.len))
            {
                best = Hit { len, dist, gain };
            }
        }
        if self.near3_limit != 0 && p + 3 <= self.v.n() {
            let key = key3.unwrap_or_else(|| self.word3(p));
            if let Some(q) = self.near_lookup(p, key) {
                if q < p
                    && p - q <= self.near3_limit
                    && self.word3(q) == key
                    && !recent.contains(&(p - q))
                {
                    let dist = p - q;
                    let gain = m.lit(p - self.v.h.len(), 3, self.qbits) as i64
                        - (gap_bits + m.ctrl(1, 3 - self.short_min) + m.ctrl(2, dist + 3) + 32)
                            as i64
                        + if gap != 0 {
                            self.short_credit.min(gap_bits as i64)
                        } else {
                            0
                        };
                    if gain >= self.short_floor && gain > best.gain {
                        best = Hit { len: 3, dist, gain };
                    }
                }
            }
        }
        if self.oldrep != 0 && p + 3 <= self.v.n() {
            let key = self.word3(p);
            for &dist in &self.old_reps[..if self.oldrep == 1 { 2 } else { 4 }] {
                if dist == 0 || dist > p || dist > 4096 || recent.contains(&dist) {
                    continue;
                }
                let q = p - dist;
                if self.word3(q) != key {
                    continue;
                }
                let gain = m.lit(p - self.v.h.len(), 3, self.qbits) as i64
                    - (gap_bits + m.ctrl(1, 3 - self.short_min) + m.ctrl(2, dist + 3) + 32) as i64
                    + if gap != 0 {
                        self.short_credit.min(gap_bits as i64)
                    } else {
                        0
                    };
                if gain >= self.short_floor && gain > best.gain {
                    best = Hit { len: 3, dist, gain };
                }
            }
        }
        best
    }
}
// Small receding-horizon token planner. Searches only ambiguous overlapping
// short matches, not every input byte. Cost uses the original LZ model.
fn plan_short(
    f: &Finder<'_>,
    p: usize,
    pending: usize,
    recent: &[usize; 4],
    m: &BitCost,
    hit: Hit,
    next: Hit,
    w: usize,
) -> Option<(usize, Hit)> {
    let n = f.v.n();
    let w = w.min(n - p);
    if w < 4 || hit.len < 4 {
        return None;
    }
    let mut c = [Hit::default(); 17];
    c[0] = hit;
    c[1] = next;
    for k in 2..w {
        if p + k + MIN_MATCH <= n {
            c[k] = f.find_cost_cap(p + k, 0, recent, Some(m), f.hc_depth.min(6));
        }
    }
    let gain = |k: usize, len: usize, dist: usize, gap: usize| -> i64 {
        let dc = recent.iter().position(|&d| d == dist).unwrap_or(dist + 3);
        m.lit(p + k - f.v.h.len(), len, f.qbits) as i64
            - (m.ctrl(0, gap) + m.ctrl(1, len - f.short_min) + m.ctrl(2, dc) + 32) as i64
    };
    let mut dp = [0i64; 18];
    for k in (0..w).rev() {
        dp[k] = dp[k + 1];
        let z = c[k];
        if z.len < MIN_MATCH {
            continue;
        }
        let score = gain(k, z.len, z.dist, 0) + dp[(k + z.len).min(w)];
        dp[k] = dp[k].max(score);
        // A verified longer match may legally stop early at a better following match.
        for l in MIN_MATCH..z.len.min(w - k) {
            if c[k + l].len >= MIN_MATCH {
                dp[k] = dp[k].max(gain(k, l, z.dist, 0) + dp[k + l]);
            }
        }
    }
    let base = hit.gain + dp[hit.len.min(w)];
    let mut score = base + 64;
    let mut chosen = None;
    for k in 0..w {
        let z = c[k];
        if z.len < MIN_MATCH {
            continue;
        }
        let g = gain(k, z.len, z.dist, p + k - pending);
        let q = g + dp[(k + z.len).min(w)];
        if q > score {
            score = q;
            chosen = Some((
                k,
                Hit {
                    len: z.len,
                    dist: z.dist,
                    gain: g,
                },
            ));
        }
        for l in MIN_MATCH..z.len.min(w - k) {
            if c[k + l].len < MIN_MATCH {
                continue;
            }
            let g = gain(k, l, z.dist, p + k - pending);
            let q = g + dp[k + l];
            if q > score {
                score = q;
                chosen = Some((
                    k,
                    Hit {
                        len: l,
                        dist: z.dist,
                        gain: g,
                    },
                ));
            }
        }
    }
    chosen
}
fn remember(recent: &mut [usize; 4], d: usize) -> usize {
    if let Some(i) = recent.iter().position(|&x| x == d) {
        for j in (1..=i).rev() {
            recent[j] = recent[j - 1]
        }
        recent[0] = d;
        i
    } else {
        recent.copy_within(0..3, 1);
        recent[0] = d;
        d + 3
    }
}
#[derive(Clone)]
struct Streams {
    data: [Vec<u8>; 4],
    count: usize,
    need_history: usize,
    min_match: usize,
    near3: bool,
}
fn match_streams(data: &[u8], history: &[u8], stride: usize) -> Option<Streams> {
    match_streams_index(data, history, stride, None)
}
fn match_streams_index(
    data: &[u8],
    history: &[u8],
    stride: usize,
    index: Option<&HistorySnapshot>,
) -> Option<Streams> {
    match_streams_index_plan(data, history, stride, index, false)
}
fn match_streams_index_plan(
    data: &[u8],
    history: &[u8],
    stride: usize,
    index: Option<&HistorySnapshot>,
    plan: bool,
) -> Option<Streams> {
    match_streams_cost(data, history, stride, index, plan, 0)
}
fn match_streams_cost(
    data: &[u8],
    history: &[u8],
    stride: usize,
    index: Option<&HistorySnapshot>,
    plan: bool,
    cost_mode: u8,
) -> Option<Streams> {
    match_streams_priced(data, history, stride, index, plan, cost_mode, None)
}
fn match_streams_priced(
    data: &[u8],
    history: &[u8],
    stride: usize,
    index: Option<&HistorySnapshot>,
    plan: bool,
    cost_mode: u8,
    bonus: Option<usize>,
) -> Option<Streams> {
    if data.len() < MIN_MATCH || data.len() > MAX_DATA {
        return None;
    }
    let cost_mode = if std::env::var("ASYM_T10_COST").ok().as_deref() == Some("9") {
        9
    } else {
        cost_mode
    };
    let h = &history[history.len().saturating_sub(MAX_HISTORY)..];
    let start = h.len();
    let mut f = if let Some(ix) = index {
        Finder::indexed(h, data, ix)
    } else {
        Finder::new(h, data, stride)
    };
    if let Some(d) = std::env::var("ASYM_T10_HC")
        .ok()
        .and_then(|x| x.parse::<usize>().ok())
        .filter(|&x| x > 0 && x <= 128)
    {
        let fast = std::env::var_os("ASYM_FAST_BWT").is_some();
        let eff = if fast && f.qbits >= 246 {
            0
        } else if fast && (data.starts_with(b"FTG1") || data.starts_with(b"FTS1")) {
            0
        } else {
            d
        };
        if eff > 0 {
            f.enable_hc(eff);
        }
    }
    let mut s = Streams {
        data: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        count: 0,
        need_history: 0,
        min_match: MIN_MATCH,
        near3: false,
    };
    let min_match = if cost_mode == 9 {
        match std::env::var("ASYM_SHORT_REP").ok().as_deref() {
            Some("2") => 2,
            Some("3") => 3,
            _ => MIN_MATCH,
        }
    } else {
        MIN_MATCH
    };
    f.short_min = min_match;
    s.min_match = min_match;
    if min_match == 3 {
        if let Some(limit) = std::env::var("ASYM_NEAR3")
            .ok()
            .and_then(|x| x.parse::<usize>().ok())
            .filter(|x| matches!(x, 128 | 512 | 2048 | 4096))
        {
            f.enable_near3(limit);
            s.near3 = true;
        }
        f.oldrep = std::env::var("ASYM_OLDREP")
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 1 | 2))
            .unwrap_or(0);
        if f.oldrep != 0 {
            s.near3 = true;
        }
    }
    if min_match < MIN_MATCH {
        f.short_floor = std::env::var("ASYM_SHORT_FLOOR")
            .ok()
            .and_then(|x| x.parse::<i64>().ok())
            .filter(|x| matches!(x, 0 | 16 | 32 | 64 | 96))
            .unwrap_or(32);
        f.short_credit = std::env::var("ASYM_SHORT_CREDIT")
            .ok()
            .and_then(|x| x.parse::<i64>().ok())
            .filter(|x| matches!(x, 32 | 64 | 96))
            .unwrap_or(0);
    }
    let mut recent = [0usize; 4];
    let mut p = start;
    let mut pending = start;
    let mut misses = 0usize;
    if cost_mode >= 5 {
        let k = if cost_mode == 9 {
            std::env::var("ASYM_XL_FINDER")
                .ok()
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|&x| x <= 4)
                .unwrap_or(0)
        } else {
            0
        };
        f.enable_deep(stride, k);
        if cost_mode == 9 {
            f.prune = std::env::var("ASYM_XL_PRUNE")
                .ok()
                .and_then(|x| x.parse::<u8>().ok())
                .filter(|&x| x <= 2)
                .unwrap_or(0);
        }
    }
    let cost_mode = if cost_mode == 5 {
        2
    } else if cost_mode == 6 {
        3
    } else {
        cost_mode
    };
    let mut model = if cost_mode == 0 || cost_mode == 4 {
        None
    } else {
        Some(BitCost::new_priced(data, f.qbits, cost_mode, bonus))
    };
    let window = if cost_mode == 9 {
        std::env::var("ASYM_PARSE_WINDOW")
            .ok()
            .and_then(|x| x.parse::<usize>().ok())
            .filter(|&x| matches!(x, 8 | 12 | 16))
            .unwrap_or(0)
    } else {
        0
    };
    let short_lazy = if min_match < MIN_MATCH {
        std::env::var("ASYM_SHORT_LAZY")
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 1 | 2))
            .unwrap_or(0)
    } else {
        0
    };
    let mut planned = 0usize;
    let (mut short2, mut short3) = (0usize, 0usize);
    let backextend = cost_mode == 9 && std::env::var_os("ASYM_BACKEXTEND").is_some();
    let mut extended = 0usize;
    let mut cached_next = None::<Hit>;
    // Opt-in Forward DP Optimal Parser (ASYM_T10_DP=1): 100% standard LZM9 wire format!
    // Uses calibrated JAR1 log2 distance/length/gap bit costs + hc-first Pareto frontier + full short-length truncation!
    if std::env::var("ASYM_T10_DP").ok().as_deref() == Some("1") && model.is_some() {
        let m = model.as_mut().unwrap();
        let lit_scale: u64 = std::env::var("ASYM_DP_LIT_SCALE")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&x| (50..=130).contains(&x))
            .unwrap_or(90);
        const DPW: usize = 4096;
        #[derive(Clone, Copy)]
        struct Node {
            price: u64,
            prev: u16,
            len: u16,
            dist: u32,
            lit_run: u16,
            recent: [usize; 4],
        }
        let mut dp = vec![
            Node {
                price: u64::MAX / 2,
                prev: 0,
                len: 0,
                dist: 0,
                lit_run: 0,
                recent: [0; 4]
            };
            DPW + 2
        ];
        let mut cands: Vec<(usize, usize)> = Vec::with_capacity(64);
        let mut ops: Vec<(usize, usize, usize)> = Vec::with_capacity(1024);
        let mut pos = start;
        let n_end = f.v.n();
        let mut dp_misses = 0usize;
        let high_ent = f.qbits >= 252;
        #[inline(always)]
        fn jar_bits(x: usize, base: u64) -> u64 {
            if x == 0 {
                base
            } else if x < 16 {
                base + 32 + ((usize::BITS - x.leading_zeros()) as u64) * 16
            } else {
                base + 64 + ((usize::BITS - 1 - x.leading_zeros()) as u64) * 32
            }
        }
        #[inline(always)]
        fn dist_jar_bits(dc: usize) -> u64 {
            match dc {
                0 => 56,
                1 => 96,
                2 => 112,
                3 => 128,
                _ => {
                    let d = dc - 3;
                    144 + ((usize::BITS - 1 - d.leading_zeros()) as u64) * 32
                }
            }
        }
        while pos < n_end {
            let chunk_end = (pos + DPW).min(n_end);
            let w = chunk_end - pos;
            for x in &mut dp[..=w] {
                x.price = u64::MAX / 2;
            }
            dp[0] = Node {
                price: 0,
                prev: 0,
                len: 0,
                dist: 0,
                lit_run: (pos - pending).min(65535) as u16,
                recent,
            };
            let mut best_reach = 0usize;
            let mut i = 0usize;
            while i < w {
                let cur = dp[i];
                if cur.price >= u64::MAX / 2 {
                    f.insert(pos + i);
                    if matches!(f.near3_sparse, 1..=4) {
                        f.insert_near3(pos + i);
                    }
                    i += 1;
                    continue;
                }
                let gp = pos + i;
                let lcost = (m.lit(gp - start, 1, f.qbits) as u64 * lit_scale) / 100;
                let lit_price = cur.price + lcost;
                if lit_price < dp[i + 1].price {
                    dp[i + 1] = Node {
                        price: lit_price,
                        prev: i as u16,
                        len: 0,
                        dist: 0,
                        lit_run: cur.lit_run.saturating_add(1),
                        recent: cur.recent,
                    };
                    if i + 1 > best_reach {
                        best_reach = i + 1;
                    }
                }
                let hcap = if high_ent || dp_misses >= 24 {
                    0
                } else {
                    f.hc_depth
                };
                f.collect_dp_matches(gp, &cur.recent, &mut cands, hcap);
                f.insert(gp);
                if matches!(f.near3_sparse, 1..=4) {
                    f.insert_near3(gp);
                }
                if cands.is_empty() {
                    dp_misses += 1;
                    i += 1;
                    continue;
                }
                dp_misses = 0;
                let gap = cur.lit_run as usize;
                let gap_bits = jar_bits(gap, 44);
                let mut big_match = 0usize;
                let can_jump = i == best_reach || best_reach == i + 1;
                for &(mlen, dist) in &cands {
                    let cap_len = mlen.min(w - i);
                    if cap_len < min_match {
                        continue;
                    }
                    let dc = cur
                        .recent
                        .iter()
                        .position(|&d| d == dist)
                        .unwrap_or(dist + 3);
                    if cap_len < MIN_MATCH && dc >= 4 && (!s.near3 || cap_len != 3 || dist > 4096) {
                        continue;
                    }
                    let dbits = dist_jar_bits(dc);
                    let mut next_rec = cur.recent;
                    remember(&mut next_rec, dist);
                    if cap_len >= 64 && can_jump && cap_len > big_match {
                        big_match = cap_len;
                    }
                    let min_l = if dc < 4 || (s.near3 && dist <= 4096) {
                        min_match
                    } else {
                        MIN_MATCH
                    };
                    let short_hi = cap_len.min(16);
                    for l in min_l..=short_hi {
                        let price = cur.price + gap_bits + jar_bits(l - min_match, 52) + dbits;
                        if price < dp[i + l].price {
                            dp[i + l] = Node {
                                price,
                                prev: i as u16,
                                len: l as u16,
                                dist: dist as u32,
                                lit_run: 0,
                                recent: next_rec,
                            };
                            if i + l > best_reach {
                                best_reach = i + l;
                            }
                        }
                    }
                    if cap_len > 16 {
                        for l in [cap_len, cap_len - 1, cap_len - 2, cap_len - 3] {
                            if l <= 16 {
                                continue;
                            }
                            let price = cur.price + gap_bits + jar_bits(l - min_match, 52) + dbits;
                            if price < dp[i + l].price {
                                dp[i + l] = Node {
                                    price,
                                    prev: i as u16,
                                    len: l as u16,
                                    dist: dist as u32,
                                    lit_run: 0,
                                    recent: next_rec,
                                };
                                if i + l > best_reach {
                                    best_reach = i + l;
                                }
                            }
                        }
                    }
                }
                if big_match >= 64 && best_reach == i + big_match {
                    f.skip(gp + 1, big_match - 1);
                    i += big_match;
                    continue;
                }
                i += 1;
            }
            ops.clear();
            let mut k = w;
            while k > 0 {
                let nd = dp[k];
                if nd.len > 0 {
                    ops.push((pos + nd.prev as usize, nd.len as usize, nd.dist as usize));
                }
                k = nd.prev as usize;
            }
            ops.reverse();
            for &(mp, mlen, dist) in &ops {
                if s.count >= MAX_DATA / MIN_MATCH {
                    return None;
                }
                let gap = mp - pending;
                let code = remember(&mut recent, dist);
                s.data[0].extend_from_slice(&data[pending - start..mp - start]);
                var(&mut s.data[1], gap);
                var(&mut s.data[2], mlen - min_match);
                var(&mut s.data[3], code);
                m.update([gap, mlen - min_match, code]);
                if dist > mp - start {
                    s.need_history = s.need_history.max(dist - (mp - start))
                }
                s.count += 1;
                pending = mp + mlen;
            }
            pos = chunk_end;
        }
        if s.count == 0 {
            return None;
        }
        s.data[0].extend_from_slice(&data[pending - start..]);
        return Some(s);
    }
    while p + min_match <= f.v.n() {
        let mut hit = cached_next
            .take()
            .unwrap_or_else(|| f.find_cost(p, p - pending, &recent, model.as_ref()));
        if matches!(f.near3_sparse, 1..=4) {
            f.insert_near3(p);
        }
        if hit.len == 0 {
            misses += 1;
            let step = if cost_mode == 4 && misses >= 12 {
                if misses >= 48 {
                    3
                } else {
                    2
                }
            } else {
                1
            };
            let k = step.min(f.v.n() - p);
            for q in p..p + k {
                f.insert(q);
            }
            p += k;
            continue;
        }
        misses = 0;
        if !plan || cost_mode != 0 {
            // One literal lookahead for short matches only. Existing position is
            // already indexed either way; skip() handles the duplicate insertion.
            if hit.len < 64 && p + 1 + MIN_MATCH <= f.v.n() {
                f.insert(p);
                let next = f.find_cost(p + 1, p + 1 - pending, &recent, model.as_ref());
                let margin = if cost_mode == 2 || cost_mode == 3 || cost_mode >= 7 {
                    64
                } else {
                    f.qbits as i64 + 128
                };
                // Only resolve near ties; sample a short local horizon. No candidate
                // can refer to unindexed future data, and all truncations are exact.
                let choice = if window != 0
                    && hit.len <= 24
                    && next.len >= MIN_MATCH
                    && (next.gain - hit.gain).abs() <= 128
                {
                    model
                        .as_ref()
                        .and_then(|m| plan_short(&f, p, pending, &recent, m, hit, next, window))
                } else {
                    None
                };
                if let Some((k, z)) = choice {
                    planned += 1;
                    if k != 0 {
                        for q in p..p + k {
                            f.insert(q)
                        }
                        p += k;
                        continue;
                    } else {
                        hit = z
                    }
                } else if next.gain > hit.gain + margin {
                    cached_next = Some(next);
                    p += 1;
                    continue;
                }
                // A 3-byte repeat can hide an ordinary match beginning two bytes
                // later. Probe only these repetitions, retaining the same hash tables.
                // Mode 2 also looks one byte ahead for an ordinary match with a
                // smaller margin when short token's measured gain is low.
                if short_lazy != 0 && hit.len < MIN_MATCH && p + 2 + MIN_MATCH <= f.v.n() {
                    let q = f.find_cost(p + 2, p + 2 - pending, &recent, model.as_ref());
                    let extra = if short_lazy == 1 { 64 } else { 16 };
                    if q.len >= MIN_MATCH && q.gain > hit.gain + extra {
                        f.insert(p + 1);
                        p += 2;
                        continue;
                    }
                    if short_lazy == 2 && next.len >= MIN_MATCH && next.gain > hit.gain + extra {
                        cached_next = Some(next);
                        p += 1;
                        continue;
                    }
                }
                if cost_mode == 10 && hit.len < 32 {
                    let kmax = (hit.len - 1)
                        .min(3)
                        .min(f.v.n().saturating_sub(p + MIN_MATCH));
                    let mut best = hit.gain;
                    let mut defer = 0;
                    for k in 2..=kmax {
                        let q = f.find_cost(p + k, p + k - pending, &recent, model.as_ref());
                        if q.len != 0 && q.gain > best + margin {
                            best = q.gain;
                            defer = k
                        }
                    }
                    if defer > 0 {
                        for q in p..p + defer {
                            f.insert(q)
                        }
                        p += defer;
                        continue;
                    }
                }
            }
        } else if hit.len <= 96 {
            // Four overlapping starts; only current position indexed before probing.
            f.insert(p);
            let kmax = (hit.len - 1)
                .min(4)
                .min(f.v.n().saturating_sub(p + MIN_MATCH));
            let mut best = hit.gain;
            let mut defer = 0;
            for k in 1..=kmax {
                let next = f.find(p + k, p + k - pending, &recent);
                if next.len > 0 && next.gain > best + 64 {
                    best = next.gain;
                    defer = k;
                }
            }
            if defer > 0 {
                for q in p..p + defer {
                    f.insert(q);
                }
                p += defer;
                continue;
            }
        }
        // Recover preceding literals when the selected distance also predicts them.
        // The dictionary was already advanced to p; never reinsert older positions.
        let mut begin = p;
        let mut length = hit.len;
        if backextend && p > pending && p > hit.dist {
            let cap = (p - pending).min(p - hit.dist).min(64);
            let mut k = 0;
            while k < cap && f.v.at(p - k - 1) == f.v.at(p - hit.dist - k - 1) {
                k += 1;
            }
            if k > 0 {
                if let Some(m) = model.as_ref() {
                    let old = m.ctrl(0, p - pending) + m.ctrl(1, hit.len - min_match);
                    let new = m.ctrl(0, p - pending - k) + m.ctrl(1, hit.len + k - min_match);
                    if m.lit(p - k - start, k, f.qbits) + old > new {
                        begin -= k;
                        length += k;
                        extended += k;
                    }
                }
            }
        }
        let gap = begin - pending;
        s.data[0].extend_from_slice(&data[pending - start..begin - start]);
        var(&mut s.data[1], gap);
        var(&mut s.data[2], length - min_match);
        let evicted = recent[3];
        let dc = remember(&mut recent, hit.dist);
        if f.oldrep != 0 && dc >= 4 && evicted != 0 && evicted <= 4096 {
            f.old_reps.copy_within(0..3, 1);
            f.old_reps[0] = evicted;
        }
        var(&mut s.data[3], dc);
        if let Some(m) = model.as_mut() {
            m.update([gap, length - min_match, dc]);
        }
        s.need_history = s.need_history.max(hit.dist.saturating_sub(begin - start));
        s.count += 1;
        if length == 2 {
            short2 += 1
        } else if length == 3 {
            short3 += 1
        }
        if s.count > MAX_DATA / MIN_MATCH {
            return None;
        }
        f.skip(p, hit.len);
        p += hit.len;
        pending = p;
    }
    s.data[0].extend_from_slice(&data[pending - start..]);
    if min_match < 4 && std::env::var_os("ASYM_PARSE_TRACE").is_some() {
        eprintln!(
            "LOCALPLAN short2={} short3={} events={}",
            short2, short3, s.count
        );
    }
    if backextend && std::env::var_os("ASYM_PARSE_TRACE").is_some() {
        eprintln!("LOCALPLAN backextend={extended} raw={}", data.len());
    }
    if window != 0 && std::env::var_os("ASYM_PARSE_TRACE").is_some() {
        eprintln!("LOCALPLAN raw={} events={}", data.len(), planned);
    }
    if s.count == 0 {
        None
    } else {
        Some(s)
    }
}

/// Self-contained own LZ + byte rANS encoder, no external codec required.
/// Returns None if no useful matches or complete frame is not smaller.
#[allow(dead_code)]
pub fn encode(data: &[u8], history: &[u8]) -> Option<Vec<u8>> {
    encode_with(data, history, |_| None)
}
/// Optional caller-owned residual compression. Callback output is stored only
/// if actually smaller than both raw and internal rANS. No stock codec used here.
#[allow(dead_code)]
pub fn encode_with<F>(data: &[u8], history: &[u8], residual: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    encode_with_stride(data, history, HISTORY_STRIDE, residual)
}
/// Optional explicit long-history stride for measured ratio/speed ablations.
/// Short history <=1MiB and recent short-key table retain dense indexing.
#[allow(dead_code)]
pub fn encode_with_stride<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(stride, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let s = match_streams(data, history, stride)?;
    frame(data, s, residual)
}
/// Full-native residual using immutable producer snapshot. History must be exact raw tail.
#[allow(dead_code)]
pub fn encode_with_index<F>(
    data: &[u8],
    history: &[u8],
    index: &HistorySnapshot,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let s = match_streams_index(data, history, HISTORY_STRIDE, Some(index))?;
    frame(data, s, residual)
}
#[allow(dead_code)]
fn frame<F>(data: &[u8], s: Streams, mut residual: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let mut out = vec![0u8; HEADER];
    out[..4].copy_from_slice(b"LZM9");
    out[4] = 1;
    out[6] = if s.near3 {
        3
    } else {
        (MIN_MATCH - s.min_match) as u8
    };
    let mut flags = 0u8;
    for (i, raw) in s.data.iter().enumerate() {
        let mut kind = 0u8;
        let mut best = raw.clone();
        if let Some(v) = rans_encode(raw, i == 0) {
            if v.len() < best.len() {
                best = v;
                kind = 1
            }
        }
        if raw.len() >= 64 && raw.len() <= MAX_DATA {
            if let Some(v) = residual(raw) {
                if !v.is_empty() && v.len() < best.len() {
                    best = v;
                    kind = 2
                }
            }
        }
        flags |= kind << (2 * i);
        let p = 28 + i * 8;
        out[p..p + 4].copy_from_slice(&(raw.len() as u32).to_le_bytes());
        out[p + 4..p + 8].copy_from_slice(&(best.len() as u32).to_le_bytes());
        out.extend_from_slice(&best);
    }
    out[5] = flags;
    out[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(s.need_history as u32).to_le_bytes());
    out[16..20].copy_from_slice(&(s.count as u32).to_le_bytes());
    out[20..24].copy_from_slice(&crc(data).to_le_bytes());
    let c = crc(&out[HEADER..]);
    out[24..28].copy_from_slice(&c.to_le_bytes());
    if out.len() < data.len() {
        Some(out)
    } else {
        None
    }
}
struct StoredStream {
    kind: u8,
    bytes: Vec<u8>,
}
fn own_stream(raw: &[u8], literal: bool) -> StoredStream {
    if let Some(v) = rans_encode(raw, literal) {
        StoredStream { kind: 1, bytes: v }
    } else {
        StoredStream {
            kind: 0,
            bytes: raw.to_vec(),
        }
    }
}
fn total_stored(streams: &[StoredStream; 4]) -> usize {
    HEADER + streams.iter().map(|x| x.bytes.len()).sum::<usize>()
}
fn native_trial<F>(raw: &[u8], slot: &mut StoredStream, residual: &mut F)
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if raw.len() < 4096 || raw.len() > MAX_DATA {
        return;
    }
    if let Some(v) = residual(raw) {
        if !v.is_empty() && v.len() < slot.bytes.len() {
            slot.kind = 2;
            slot.bytes = v
        }
    }
}
// Dispersed raw stream sample. Compare native output with actual own
// rANS on the same sample; model/reset bias gets a conservative allowance.
fn residual_estimate<F>(raw: &[u8], own_size: usize, literal: bool, residual: &mut F) -> usize
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    const SAMPLE: usize = 16 * 1024;
    if raw.len() <= SAMPLE {
        return 0;
    }
    let width = SAMPLE / 4;
    let mut sample = Vec::with_capacity(SAMPLE);
    for j in 0..4 {
        let p = raw.len() * j / 4;
        let e = raw.len() * (j + 1) / 4;
        let start = p + (e - p - width) / 2;
        sample.extend_from_slice(&raw[start..start + width]);
    }
    let a = own_stream(&sample, literal).bytes.len();
    let b = residual(&sample)
        .filter(|v| !v.is_empty())
        .map_or(sample.len(), |v| v.len());
    own_size.saturating_mul(a.saturating_sub(b)) / a.max(1)
}
fn frame_from_streams(
    data: &[u8],
    s: &Streams,
    stored: [StoredStream; 4],
    limit: usize,
) -> Option<Vec<u8>> {
    let total = total_stored(&stored);
    if total >= limit || total >= data.len() {
        return None;
    }
    let mut out = vec![0u8; HEADER];
    out[..4].copy_from_slice(b"LZM9");
    out[4] = if stored[0].kind == 3 { 2 } else { 1 };
    out[6] = if s.near3 {
        3
    } else {
        (MIN_MATCH - s.min_match) as u8
    };
    let mut flags = 0u8;
    for (i, v) in stored.into_iter().enumerate() {
        flags |= v.kind << (2 * i);
        let p = 28 + i * 8;
        out[p..p + 4].copy_from_slice(&(s.data[i].len() as u32).to_le_bytes());
        out[p + 4..p + 8].copy_from_slice(&(v.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&v.bytes);
    }
    out[5] = flags;
    out[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(s.need_history as u32).to_le_bytes());
    out[16..20].copy_from_slice(&(s.count as u32).to_le_bytes());
    out[20..24].copy_from_slice(&crc(data).to_le_bytes());
    let c = crc(&out[HEADER..]);
    out[24..28].copy_from_slice(&c.to_le_bytes());
    Some(out)
}
/// Selective native residual, default measured policy. Strictly returns
/// only frames smaller than the existing actual block representation.
pub fn encode_with_stride_limit<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    encode_with_stride_limit_policy(data, history, stride, best_len, 3, residual)
}
/// Policy 1: literal only; policy 2: sample-budgeted controls as well.
/// For ablations; no mode/format difference.
pub fn encode_with_stride_limit_policy<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    policy: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(stride, 1 | 2 | 4 | 8 | 16) || !matches!(policy, 1 | 2 | 3) {
        return None;
    }
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams(data, history, stride)?;
    frame_limited(data, s, limit, policy, residual)
}
/// Same policy3 residual selection, using immutable history snapshot.
#[allow(dead_code)]
pub fn encode_with_index_limit<F>(
    data: &[u8],
    history: &[u8],
    index: &HistorySnapshot,
    best_len: usize,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_index(data, history, HISTORY_STRIDE, Some(index))?;
    frame_limited(data, s, limit, 3, residual)
}

/// Same strict policy3 limit; selectable bounded lazy planner, no wire change.
pub fn encode_with_stride_limit_plan<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    plan: bool,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(stride, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_index_plan(data, history, stride, None, plan)?;
    frame_limited(data, s, limit, 3, residual)
}
/// Immutable snapshot + same selectable bounded planner.
pub fn encode_with_index_limit_plan<F>(
    data: &[u8],
    history: &[u8],
    index: &HistorySnapshot,
    best_len: usize,
    plan: bool,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_index_plan(data, history, HISTORY_STRIDE, Some(index), plan)?;
    frame_limited(data, s, limit, 3, residual)
}
/// Experimental entropy-aware match score; mode 0 is unchanged parser.
/// 1 adaptive cost + old lazy margin; 2 adaptive cost + gain-aware margin.
pub fn encode_with_stride_limit_cost<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    cost_mode: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(stride, 1 | 2 | 4 | 8 | 16) || cost_mode > 6 {
        return None;
    }
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_cost(data, history, stride, None, false, cost_mode)?;
    frame_limited(data, s, limit, 3, residual)
}
pub fn encode_with_index_limit_cost<F>(
    data: &[u8],
    history: &[u8],
    index: &HistorySnapshot,
    best_len: usize,
    cost_mode: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if cost_mode > 4 {
        return None;
    }
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_cost(data, history, HISTORY_STRIDE, Some(index), false, cost_mode)?;
    frame_limited(data, s, limit, 3, residual)
}
fn arm_context(data: &[u8]) -> u8 {
    if let Some(v) = std::env::var("ASYM_T10_CTX")
        .ok()
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|&x| matches!(x, 94 | 112 | 116 | 126..=139))
    {
        return v;
    }
    if !data.starts_with(b"MZ") {
        return 0;
    }
    let Some(p) = data
        .get(60..64)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize)
    else {
        return 0;
    };
    if !data
        .get(p..p.saturating_add(6))
        .is_some_and(|q| q[..4] == *b"PE\0\0" && q[4..6] == [0x64, 0xaa])
    {
        return 0;
    }
    std::env::var("ASYM_T5_ARM_CONTEXT")
        .ok()
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|&x| matches!(x,94|112|135..=139|50..=53|60..=62))
        .unwrap_or(0)
}
pub fn encode_with_stride_limit_predict<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    plan: bool,
    cost_mode: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if !matches!(stride, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_cost(data, history, stride, None, plan, cost_mode)?;
    frame_limited_inner(
        data,
        s,
        limit,
        3,
        residual,
        Some(history),
        arm_context(data),
    )
}
pub fn encode_with_index_limit_predict<F>(
    data: &[u8],
    history: &[u8],
    index: &HistorySnapshot,
    best_len: usize,
    plan: bool,
    cost_mode: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_cost(data, history, HISTORY_STRIDE, Some(index), plan, cost_mode)?;
    frame_limited_inner(
        data,
        s,
        limit,
        3,
        residual,
        Some(history),
        arm_context(data),
    )
}
fn frame_limited<F>(
    data: &[u8],
    s: Streams,
    limit: usize,
    policy: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    frame_limited_inner(data, s, limit, policy, residual, None, 0)
}

// IVP1 packs integer token classes separately from low-order residual bits.
// Short repeat distances are literal classes; longer integers use an
// exponent+two-high-bits class and a little-endian bit residual. Reconstruct
// canonical varints before token replay, preserving all existing LZ semantics.
fn integer_pack(raw: &[u8], count: usize) -> Option<Vec<u8>> {
    if count < 2048 || raw.len() < 4096 {
        return None;
    }
    let (mut p, mut bits, mut acc) = (0usize, 0usize, 0u64);
    let mut pref = Vec::with_capacity(count);
    let mut low = Vec::with_capacity(raw.len() / 2);
    for _ in 0..count {
        let x = getvar(raw, &mut p).ok()?;
        if x < 16 {
            pref.push(x as u8);
            continue;
        }
        if x >= 1 << 30 {
            return None;
        }
        let w = (usize::BITS - 1 - x.leading_zeros()) as usize;
        let k = w - 2;
        let hi = (x >> k) & 3;
        pref.push((16 + 4 * (w - 4) + hi) as u8);
        let v = x & ((1usize << k) - 1);
        acc |= (v as u64) << bits;
        bits += k;
        while bits >= 8 {
            low.push(acc as u8);
            acc >>= 8;
            bits -= 8
        }
    }
    if p != raw.len() {
        return None;
    }
    if bits != 0 {
        low.push(acc as u8)
    }
    let mut flags = 0u8;
    let a = if let Some(v) = rans_encode(&pref, true) {
        if v.len() < pref.len() {
            flags |= 1;
            v
        } else {
            pref
        }
    } else {
        pref
    };
    let low_len = low.len();
    let b = if low.len() >= 4096 {
        if let Some(v) = rans_encode(&low, false) {
            if v.len() + 16 < low.len() {
                flags |= 2;
                v
            } else {
                low
            }
        } else {
            low
        }
    } else {
        low
    };
    let mut out = b"IVP1".to_vec();
    out.push(flags);
    out.extend_from_slice(&[0; 3]);
    put32(&mut out, a.len());
    put32(&mut out, low_len);
    out.extend_from_slice(&a);
    out.extend_from_slice(&b);
    Some(out)
}
fn integer_unpack(b: &[u8], raw: usize, count: usize) -> R<Vec<u8>> {
    if count < 1
        || b.len() < 16
        || b.get(..4) != Some(b"IVP1")
        || b[4] & !3 != 0
        || b[5..8] != [0; 3]
    {
        return Err("IVP1 header".into());
    }
    let al = read32(b, 8)?;
    let low_len = read32(b, 12)?;
    if al == 0 || al > b.len() - 16 || low_len > count * 4 {
        return Err("IVP1 bounds".into());
    }
    let a = &b[16..16 + al];
    let pref = if b[4] & 1 != 0 {
        rans_decode(a, count)?
    } else {
        if a.len() != count {
            return Err("IVP1 classes".into());
        }
        a.to_vec()
    };
    let l = &b[16 + al..];
    let low = if b[4] & 2 != 0 {
        rans_decode(l, low_len)?
    } else {
        if l.len() != low_len {
            return Err("IVP1 residual".into());
        }
        l.to_vec()
    };
    let (mut pos, mut bits, mut acc) = (0usize, 0usize, 0u64);
    let mut out = Vec::with_capacity(raw);
    for z in pref {
        let x = if z < 16 {
            z as usize
        } else {
            let w = 4 + (z as usize - 16) / 4;
            let hi = (z as usize - 16) % 4;
            if w >= 30 {
                return Err("IVP1 width".into());
            }
            let k = w - 2;
            while bits < k {
                let a = *low.get(pos).ok_or("IVP1 bit underflow")?;
                pos += 1;
                acc |= (a as u64) << bits;
                bits += 8;
            }
            let v = acc & ((1u64 << k) - 1);
            acc >>= k;
            bits -= k;
            (1usize << w) | (hi << k) | v as usize
        };
        var(&mut out, x);
        if out.len() > raw {
            return Err("IVP1 expanded bound".into());
        }
    }
    if pos != low.len() || acc != 0 || out.len() != raw {
        return Err("IVP1 terminal".into());
    }
    Ok(out)
}

fn frame_limited_inner<F>(
    data: &[u8],
    s: Streams,
    limit: usize,
    policy: u8,
    residual: F,
    predict_history: Option<&[u8]>,
    context: u8,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    frame_limited_inner_hint(
        data,
        s,
        limit,
        policy,
        residual,
        predict_history,
        context,
        false,
    )
}
fn frame_limited_inner_hint<F>(
    data: &[u8],
    s: Streams,
    limit: usize,
    policy: u8,
    mut residual: F,
    predict_history: Option<&[u8]>,
    context: u8,
    split_hint: bool,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let joint_fast = matches!(context,90|91|94..=97|102..=139);
    let joint_mode = match context {
        78 | 79 | 91 | 95 | 97 | 103 | 105 | 107 | 109 | 111 | 113 | 115 | 117 | 119 | 121
        | 123 | 125 => Some(0),
        80
        | 81
        | 90
        | 94
        | 96
        | 102
        | 104
        | 106
        | 108
        | 110
        | 112
        | 114
        | 116
        | 118
        | 120
        | 122
        | 124
        | 126..=139 => Some(1),
        _ => None,
    };
    let int_mode = match context {
        70 | 71 => 1,
        72 | 73 | 78..=81 | 90 | 91 | 94..=97 | 102..=139 => 2,
        _ => 0,
    };
    let control_context = context >= 10;
    let context = match context {
        70 | 72 | 78 | 80 | 90 | 10 => 7,
        71 | 73 | 79 | 81 | 91 => 12,
        94 => 94,
        95 => 95,
        96 => 96,
        97 => 97,
        102..=139 => context,
        11 => 9,
        12 => 10,
        13 => 11,
        14 => 12,
        15 => 13,
        _ => context,
    };
    let mut stored: [StoredStream; 4] =
        std::array::from_fn(|i| own_stream(&s.data[i], i == 0 || control_context));
    let standalone = total_stored(&stored);
    let lit = stored[0].bytes.len();
    let ctrl: usize = stored[1..].iter().map(|x| x.bytes.len()).sum();
    // Native controls usually gain little over their own byte-rANS tables.
    // Credit them a generous 10%+constant only in the selective policy.
    let ctrl_credit = if policy >= 2 { ctrl / 10 + 192 } else { 0 };
    if standalone >= limit && standalone.saturating_sub(lit).saturating_sub(ctrl_credit) >= limit {
        return None;
    }
    if policy == 3 {
        return std::thread::scope(|scope| {
            // Control coding depends only on the final match plan, not on the
            // literal predictor. Overlap them instead of waiting for RLC to finish.
            let split_parallel = split_hint
                && s.count >= 131072
                && std::env::var_os("ASYM_T9_SPLIT_OVERLAP").is_some();
            let job = if joint_fast
                && (split_parallel
                    || s.count >= 262144
                        && std::env::var_os("ASYM_T3_PACK_OVERLAP").is_some()
                        && (data.starts_with(b"PGO1") || data.starts_with(b"ELT1")))
            {
                let sc = &s;
                let mode = joint_mode.unwrap();
                let cap = ctrl.saturating_sub(32);
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        if split_parallel {
                            jointadaptive::encode(&sc.data, sc.count, mode, cap)
                        } else {
                            jointadaptive::encode_single(&sc.data, sc.count, mode, cap)
                        }
                    })
                    .ok()
            } else {
                None
            };

            // On losing candidates, a material sample gain is required before the
            // expensive full native literal pass. Preserve conservative allowance
            // for larger-block model training once there is a real sample signal.
            // Route literal bytes once through trained byte rANS. If it wins the
            // standalone residual, avoid a redundant full-block native residual trial.
            // Exact actual size comparison against standalone; native fallback remains.
            let fast_lit = std::env::var_os("ASYM_FAST_BWT").is_some();
            let skip_rlc = fast_lit
                && s.data[0].len() >= 256 * 1024
                && stored[0].bytes.len() * 100 >= s.data[0].len() * 96;
            let rlc_cap = if fast_lit && s.data[0].len() >= 2 << 20 {
                stored[0].bytes.len() * 995 / 1000
            } else {
                stored[0].bytes.len()
            };
            if context >= 2 && !skip_rlc {
                if let Some(h) = predict_history {
                    if let Some(v) = match context {
                        6 => predict::encode_nib(data, h, &s, rlc_cap, 0),
                        7 => predict::encode_context(data, h, &s, rlc_cap),
                        8 => predict::encode_nib(data, h, &s, rlc_cap, 1),
                        9 => predict::encode_nib(data, h, &s, rlc_cap, 2),
                        10 => predict::encode_nib(data, h, &s, rlc_cap, 3),
                        11 => predict::encode_nib(data, h, &s, rlc_cap, 4),
                        12 => predict::encode_nib(data, h, &s, rlc_cap, 5),
                        13 => predict::encode_nib(data, h, &s, rlc_cap, 6),
                        94 => predict::encode_next_context(data, h, &s, rlc_cap, 1),
                        95 => predict::encode_nib_next(data, h, &s, rlc_cap, 5, 1),
                        96 => predict::encode_next_context(data, h, &s, rlc_cap, 2),
                        97 => predict::encode_nib_next(data, h, &s, rlc_cap, 5, 2),
                        102 | 103 => predict::encode_rlc(data, h, &s, rlc_cap, 0),
                        104 | 105 => predict::encode_rlc(data, h, &s, rlc_cap, 1),
                        106 | 107 => predict::encode_rlc(data, h, &s, rlc_cap, 2),
                        108 | 109 => predict::encode_rlc(data, h, &s, rlc_cap, 3),
                        110 | 111 => predict::encode_rlc(data, h, &s, rlc_cap, 4),
                        112 | 113 => predict::encode_rlc(data, h, &s, rlc_cap, 5),
                        114 | 115 => predict::encode_rlc(data, h, &s, rlc_cap, 6),
                        116 | 117 => predict::encode_rlc(data, h, &s, rlc_cap, 7),
                        118 | 119 => predict::encode_rlh(data, h, &s, rlc_cap, 0),
                        120 | 121 => predict::encode_rlh(data, h, &s, rlc_cap, 1),
                        122 | 123 => predict::encode_rlh(data, h, &s, rlc_cap, 2),
                        124 | 125 => predict::encode_rlh(data, h, &s, rlc_cap, 3),
                        126..=137 => predict::encode_rlc(data, h, &s, rlc_cap, context - 118),
                        138 | 139 => predict::encode_routed(data, h, &s, rlc_cap, context - 134),
                        50..=53 => tokenliteral::encode(data, h, &s, rlc_cap, context - 50),
                        60..=62 => tokenliteral::encode(data, h, &s, rlc_cap, context - 56),
                        _ => predict::encode_routed(data, h, &s, rlc_cap, context - 2),
                    } {
                        stored[0] = StoredStream { kind: 3, bytes: v }
                    }
                }
            }
            if s.data[0].len() >= 4096 && !(context >= 2 && stored[0].kind == 3) {
                let worthwhile = if standalone < limit || s.data[0].len() < 64 * 1024 {
                    true
                } else {
                    let est = residual_estimate(&s.data[0], lit, true, &mut residual);
                    est >= 512
                        && est >= lit / 50
                        && standalone.saturating_sub(est + lit * 8 / 100 + 512 + ctrl_credit)
                            < limit
                };
                if worthwhile {
                    native_trial(&s.data[0], &mut stored[0], &mut residual)
                }
            }
            if let Some(h) = predict_history {
                if context == 1 {
                    if let Some(v) = predict::encode_context(data, h, &s, stored[0].bytes.len()) {
                        stored[0] = StoredStream { kind: 3, bytes: v }
                    }
                } else if context == 0 {
                    if let Some(v) = predict::encode(data, h, &s, stored[0].bytes.len()) {
                        stored[0] = StoredStream { kind: 3, bytes: v }
                    }
                }
            }
            let current = total_stored(&stored);
            if current >= limit {
                return None;
            }
            // JAR1-first short-circuit: old rANS is already measured, and the
            // gate accepts joint-control wins of at least 32 bytes. Otherwise take
            // identical v33 path. Same wire, no decoder change.
            let early_joint = if joint_fast {
                let cap = stored[1..].iter().map(|x| x.bytes.len()).sum::<usize>();
                job.and_then(|h| h.join().ok().flatten()).or_else(|| {
                    jointadaptive::encode(
                        &s.data,
                        s.count,
                        joint_mode.unwrap(),
                        cap.saturating_sub(32),
                    )
                })
            } else {
                None
            };
            if joint_fast {
                let cap = stored[1..].iter().map(|x| x.bytes.len()).sum::<usize>();
                if let Some(v) = early_joint
                    .as_ref()
                    .filter(|v| v.len() < cap.saturating_sub(32))
                {
                    let mut pos = 0;
                    let mut sizes = [0usize; 3];
                    for j in 0..3 {
                        let remaining = v.len() - pos;
                        let min = if j == 0 { 8 } else { 1 };
                        let later = 2 - j;
                        if remaining <= later {
                            break;
                        }
                        sizes[j] = (remaining - later).min(s.data[j + 1].len().saturating_sub(1));
                        if sizes[j] < min {
                            break;
                        }
                        pos += sizes[j]
                    }
                    if pos == v.len() && sizes[0] >= 8 && sizes[1] > 0 && sizes[2] > 0 {
                        let mut pos = 0;
                        for j in 0..3 {
                            stored[j + 1] = StoredStream {
                                kind: 3,
                                bytes: v[pos..pos + sizes[j]].to_vec(),
                            };
                            pos += sizes[j]
                        }
                        return frame_from_streams(data, &s, stored, limit);
                    }
                }
            }
            let lit_gain = lit.saturating_sub(stored[0].bytes.len());
            // Strong literal win is evidence of structure that may also help the
            // control streams (e.g. binary geometry). Retain full native controls
            // for these winning candidates; skip costly control near-miss trials.
            if lit_gain >= 512 && lit_gain >= lit / 25 {
                for i in 1..4 {
                    native_trial(&s.data[i], &mut stored[i], &mut residual)
                }
            } else if ctrl > lit {
                for i in 1..4 {
                    let raw = &s.data[i];
                    let z = stored[i].bytes.len();
                    if raw.len() >= 64 * 1024 {
                        let est = residual_estimate(raw, z, false, &mut residual);
                        if est >= 512 && est >= z * 3 / 100 {
                            native_trial(raw, &mut stored[i], &mut residual)
                        }
                    }
                }
            }
            if int_mode != 0 {
                for i in if int_mode == 1 { 3..4 } else { 1..4 } {
                    if let Some(v) = integer_pack(&s.data[i], s.count) {
                        if v.len() < stored[i].bytes.len() {
                            stored[i] = StoredStream { kind: 3, bytes: v }
                        }
                    }
                }
            }
            if let Some(mode) = joint_mode {
                let cap = stored[1..].iter().map(|x| x.bytes.len()).sum::<usize>();
                if let Some(v) = if joint_fast {
                    early_joint.filter(|v| v.len() < cap.saturating_sub(32))
                } else {
                    jointadaptive::encode(&s.data, s.count, mode, cap.saturating_sub(32))
                } {
                    let mut pos = 0;
                    let mut sizes = [0usize; 3];
                    for j in 0..3 {
                        let remaining = v.len() - pos;
                        let min = if j == 0 { 8 } else { 1 };
                        let later = 2 - j;
                        sizes[j] = (remaining - later).min(s.data[j + 1].len().saturating_sub(1));
                        if sizes[j] < min {
                            break;
                        }
                        pos += sizes[j];
                    }
                    if pos == v.len() && sizes[0] >= 8 && sizes[1] > 0 && sizes[2] > 0 {
                        let mut pos = 0;
                        for j in 0..3 {
                            stored[j + 1] = StoredStream {
                                kind: 3,
                                bytes: v[pos..pos + sizes[j]].to_vec(),
                            };
                            pos += sizes[j]
                        }
                    }
                }
            }
            return frame_from_streams(data, &s, stored, limit);
        });
    }

    // Already-winning standalone gets full literal refinement. Losing
    // candidates use a bounded sample only if the literal stream is large.
    if s.data[0].len() >= 4096 {
        let worthwhile = if standalone < limit || s.data[0].len() < 64 * 1024 {
            true
        } else {
            let est = residual_estimate(&s.data[0], lit, true, &mut residual);
            // A short sample can underestimate full-block native gain. Allow
            // 8% of the literal's already encoded bytes + 512B uncertainty.
            let allowance = lit * 8 / 100 + 512 + ctrl_credit;
            standalone.saturating_sub(est + allowance) < limit
        };
        if worthwhile {
            native_trial(&s.data[0], &mut stored[0], &mut residual)
        }
    }
    if policy == 2 {
        let current = total_stored(&stored);
        // When behind by more than the plausible remaining control improvement,
        // never spend three additional full native encodes.
        if current >= limit && current.saturating_sub(ctrl_credit) >= limit {
            return None;
        }
        // A control stream below 64KiB generally saves only hundreds of bytes
        // and costs a full extra compressor invocation. Try it only when it
        // could turn a near miss into a win; otherwise reserve sample-guided
        // refinement for larger streams.
        for i in 1..4 {
            let raw = &s.data[i];
            if raw.len() < 16 * 1024 {
                continue;
            }
            let now = total_stored(&stored);
            let z = stored[i].bytes.len();
            let near = now >= limit && now - limit < z / 10 + 128;
            let promising = if near {
                true
            } else if raw.len() >= 64 * 1024 {
                let est = residual_estimate(raw, z, false, &mut residual);
                est >= 512 && est >= z * 2 / 100
            } else {
                false
            };
            if promising {
                native_trial(raw, &mut stored[i], &mut residual)
            }
        }
    }
    frame_from_streams(data, &s, stored, limit)
}

pub struct PreparedMatch {
    n: usize,
    hist: usize,
    count: usize,
    min_match: usize,
    enc6: u8,
    content_crc: u32,
    lit_raw: usize,
    predicted: Option<predict::Reader>,
    lit_bytes: Vec<u8>,
    ctrl_streams: [Vec<u8>; 3],
    tuples: Option<Vec<[u32; 3]>>,
    patches: Option<pepatch::PatchReader>,
}
impl PreparedMatch {
    #[inline]
    pub fn required_history(&self) -> usize {
        self.hist
    }
}
/// Worker-side history-independent stage of LZM9/LZP1 decode:
/// validates header + payload CRC, decodes literal stream (or initializes predictive reader)
/// and decodes all control streams (including JAR1 tuples) completely in parallel across workers!
pub fn prepare_with<F>(encoded: &[u8], expected: usize, residual: F) -> R<PreparedMatch>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.starts_with(b"LZP1") {
        let (inner, patches) = pepatch::open(encoded, expected)?;
        return prepare_inner(inner, expected, residual, Some(patches));
    }
    prepare_inner(encoded, expected, residual, None)
}
fn prepare_inner<F>(
    encoded: &[u8],
    expected: usize,
    mut residual: F,
    patches: Option<pepatch::PatchReader>,
) -> R<PreparedMatch>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.len() < HEADER
        || &encoded[..4] != b"LZM9"
        || !matches!(encoded[4], 1 | 2)
        || encoded[6] > 3
        || encoded[7] != 0
        || (encoded[6] != 0 && patches.is_some())
    {
        return Err("LZM9 header".into());
    }
    let min_match = if encoded[6] == 3 {
        3
    } else {
        MIN_MATCH - encoded[6] as usize
    };
    let n = read32(encoded, 8)?;
    let hist = read32(encoded, 12)?;
    let count = read32(encoded, 16)?;
    let content_crc = read32(encoded, 20)? as u32;
    if n != expected
        || n > MAX_DATA
        || count == 0
        || count > n / min_match
        || count > MAX_DATA / MIN_MATCH
        || hist > MAX_HISTORY
        || encoded.len() >= n
        || crc(&encoded[HEADER..]) != read32(encoded, 24)? as u32
    {
        return Err("LZM9 bounds/checksum".into());
    }
    let mut pos = HEADER;
    let mut predicted = None;
    let mut lit_raw = 0usize;
    let mut joint: Option<usize> = None;
    let mut joint_raw = [0usize; 3];
    let mut lit_bytes = Vec::new();
    let mut ctrl_streams: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for i in 0..4 {
        let raw = read32(encoded, 28 + i * 8)?;
        let stored = read32(encoded, 32 + i * 8)?;
        let kind = (encoded[5] >> (i * 2)) & 3;
        if (i == 0 && raw > n)
            || (i != 0 && (raw < count || raw > count * 5))
            || stored > raw
            || (kind == 3 && i == 0 && encoded[4] != 2)
            || (i == 0 && encoded[4] == 2 && kind != 3)
            || stored > encoded.len() - pos
            || (kind == 0 && stored != raw)
            || (kind != 0 && (stored == 0 || stored >= raw))
        {
            return Err("LZM9 stream bounds".into());
        }
        let v = &encoded[pos..pos + stored];
        pos += stored;
        if i == 0 {
            lit_raw = raw;
            if kind == 3 {
                predicted = Some(predict::Reader::new(v, raw)?);
                continue;
            }
        }
        if i == 1 && kind == 3 && v.starts_with(b"JAR1") {
            joint = Some(pos - stored)
        }
        if i != 0 && joint.is_some() {
            if kind != 3 {
                return Err("JAR1 mixed streams".into());
            }
            joint_raw[i - 1] = raw;
            continue;
        }
        let dec = match kind {
            0 => v.to_vec(),
            1 => rans_decode(v, raw)?,
            2 => residual(v, raw)?,
            3 => integer_unpack(v, raw, count)?,
            _ => unreachable!(),
        };
        if dec.len() != raw {
            return Err("LZM9 stream length".into());
        }
        if i == 0 {
            lit_bytes = dec;
        } else {
            ctrl_streams[i - 1] = dec;
        }
    }
    if pos != encoded.len() {
        return Err("LZM9 trailing bytes".into());
    }
    let mut tuples = None;
    if let Some(j) = joint {
        if std::env::var_os("ASYM_JAR_TUPLE").as_deref() != Some(std::ffi::OsStr::new("0")) {
            tuples = Some(jointadaptive::decode_tuples(
                &encoded[j..],
                count,
                joint_raw,
            )?);
        } else {
            let [a, b, c] = jointadaptive::decode(&encoded[j..], count, joint_raw)?;
            ctrl_streams = [a, b, c];
        }
    }
    Ok(PreparedMatch {
        n,
        hist,
        count,
        min_match,
        enc6: encoded[6],
        content_crc,
        lit_raw,
        predicted,
        lit_bytes,
        ctrl_streams,
        tuples,
        patches,
    })
}
/// Consumer-side history-dependent replay + output CRC check.
pub fn finish_prepared(mut prep: PreparedMatch, history: &[u8]) -> R<Vec<u8>> {
    if prep.hist > history.len() {
        return Err("LZM9 bounds/checksum".into());
    }
    let h = &history[history.len() - prep.hist..];
    let n = prep.n;
    let count = prep.count;
    let min_match = prep.min_match;
    let lit_raw = prep.lit_raw;
    let copy_fast =
        std::env::var_os("ASYM_MATCH_COPY_FAST").as_deref() != Some(std::ffi::OsStr::new("0"));
    let mut cursors = [0usize; 4];
    let mut out = Vec::with_capacity(n);
    let mut recent = [0usize; 4];
    for token_index in 0..count {
        let (gap, l, code) = if let Some(v) = prep.tuples.as_ref() {
            let [a, b, c] = unsafe { *v.get_unchecked(token_index) };
            (a as usize, b as usize, c as usize)
        } else {
            (
                getvar(&prep.ctrl_streams[0], &mut cursors[1])?,
                getvar(&prep.ctrl_streams[1], &mut cursors[2])?,
                getvar(&prep.ctrl_streams[2], &mut cursors[3])?,
            )
        };
        let len = l.checked_add(min_match).ok_or("LZM9 length overflow")?;
        if len < MIN_MATCH && code >= 4 && (prep.enc6 != 3 || len != 3 || code - 3 > 4096) {
            return Err("LZM9 short nonrecent".into());
        }
        if gap > n - out.len() || gap > lit_raw - cursors[0] {
            return Err("LZM9 literal cap".into());
        }
        let dist = if code < 4 {
            recent[code]
        } else {
            let d = code - 3;
            if recent.contains(&d) {
                return Err("LZM9 noncanonical distance".into());
            }
            d
        };
        if dist == 0 || dist > prep.hist + out.len() + gap || len > n - out.len() - gap {
            return Err("LZM9 match bounds".into());
        }
        if let Some(ref mut q) = prep.predicted {
            q.append_tokens(h, &mut out, &recent, gap, len, dist)?
        } else {
            out.extend_from_slice(&prep.lit_bytes[cursors[0]..cursors[0] + gap]);
        }
        cursors[0] += gap;
        remember(&mut recent, dist);
        let mut rem = len;
        if dist > out.len() {
            let back = dist - out.len();
            let k = back.min(rem);
            let off = h.len() - back;
            out.extend_from_slice(&h[off..off + k]);
            rem -= k
        }
        if rem > 0 && copy_fast {
            copy_validated(&mut out, dist, rem)?;
        } else if rem > 0 {
            let start = out.len() - dist;
            let first = dist.min(rem);
            out.extend_from_within(start..start + first);
            let base = out.len() - first;
            rem -= first;
            let mut made = first;
            while rem > 0 {
                let k = made.min(rem);
                out.extend_from_within(base..base + k);
                made += k;
                rem -= k
            }
        }
        if let Some(ref mut r) = prep.patches {
            r.apply(token_index, len, dist, &mut out)?;
        }
    }
    if let Some(ref r) = prep.patches {
        r.finish()?;
    }
    if prep.tuples.is_none() {
        for i in 0..3 {
            if cursors[i + 1] != prep.ctrl_streams[i].len() {
                return Err("LZM9 control trailing".into());
            }
        }
    }
    let tail = lit_raw - cursors[0];
    if tail != n - out.len() {
        return Err("LZM9 literal terminal".into());
    }
    if let Some(ref mut q) = prep.predicted {
        q.append_tokens(h, &mut out, &recent, tail, 0, 0)?;
        q.finish()?
    } else {
        out.extend_from_slice(&prep.lit_bytes[cursors[0]..]);
    }
    if crc(&out) != prep.content_crc {
        return Err("LZM9 content CRC".into());
    }
    Ok(out)
}
/// Self-contained decode (raw/internal-rANS kinds).
#[allow(dead_code)]
pub fn decode(encoded: &[u8], expected: usize, history: &[u8]) -> R<Vec<u8>> {
    decode_with(encoded, expected, history, |_, _| {
        Err("LZM9 native residual unavailable".into())
    })
}
/// Decode an optional native residual stream through the supplied callback.
/// Returns exact expected bytes or error; no partial output is published.
pub fn decode_with<F>(encoded: &[u8], expected: usize, history: &[u8], residual: F) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.starts_with(b"LZP1") {
        let (inner, patches) = pepatch::open(encoded, expected)?;
        return decode_inner(inner, expected, history, residual, Some(patches), false);
    }
    decode_inner(encoded, expected, history, residual, None, false)
}
pub fn decode_fast_with<F>(
    encoded: &[u8],
    expected: usize,
    history: &[u8],
    residual: F,
) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.starts_with(b"LZP1") {
        let (inner, patches) = pepatch::open(encoded, expected)?;
        return decode_inner(inner, expected, history, residual, Some(patches), true);
    }
    decode_inner(encoded, expected, history, residual, None, true)
}
// Match bounds are validated before entering. Recheck the local buffer
// capacity and initialized source range here, so malformed data never
// reaches an invalid raw pointer. Subsequent doubling reads only bytes
// initialized by previous copies; source/destination ranges disjoint.
#[inline]
fn copy_validated(out: &mut Vec<u8>, dist: usize, n: usize) -> R<()> {
    let len = out.len();
    if dist == 0 || dist > len || n > out.capacity().saturating_sub(len) {
        return Err("LZM9 copy bounds".into());
    }
    if n == 0 {
        return Ok(());
    }
    unsafe {
        let base = out.as_mut_ptr();
        let src = base.add(len - dist);
        let dst = base.add(len);
        if dist == 1 {
            std::ptr::write_bytes(dst, *src, n)
        } else {
            let first = dist.min(n);
            std::ptr::copy_nonoverlapping(src, dst, first);
            let mut made = first;
            while made < n {
                let k = made.min(n - made);
                std::ptr::copy_nonoverlapping(dst, dst.add(made), k);
                made += k
            }
        }
        out.set_len(len + n)
    }
    Ok(())
}
#[cfg(test)]
mod copy_fast_tests {
    use super::*;
    #[test]
    fn exact_copy_ranges() {
        for dist in 1..=97 {
            for n in [1, 2, 3, 4, 7, 8, 16, 33, 128, 999] {
                let mut a = Vec::with_capacity(4096);
                a.extend((0..100).map(|i| (i * 7) as u8));
                let mut b = a.clone();
                for _ in 0..n {
                    b.push(b[b.len() - dist])
                }
                copy_validated(&mut a, dist, n).unwrap();
                assert_eq!(a, b)
            }
        }
        let mut a = vec![1, 2, 3];
        assert!(copy_validated(&mut a, 0, 1).is_err());
        assert!(copy_validated(&mut a, 8, 1).is_err());
        let cap = a.capacity();
        assert!(copy_validated(&mut a, 1, cap + 1).is_err());
    }
}
fn decode_inner<F>(
    encoded: &[u8],
    expected: usize,
    history: &[u8],
    mut residual: F,
    mut patches: Option<pepatch::PatchReader>,
    force_fast: bool,
) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.len() < HEADER
        || &encoded[..4] != b"LZM9"
        || !matches!(encoded[4], 1 | 2)
        || encoded[6] > 3
        || encoded[7] != 0
        || (encoded[6] != 0 && patches.is_some())
    {
        return Err("LZM9 header".into());
    }
    let min_match = if encoded[6] == 3 {
        3
    } else {
        MIN_MATCH - encoded[6] as usize
    };
    let prof = std::env::var_os("ASYM_DETAIL_PROFILE").is_some();
    let all_start = std::time::Instant::now();
    let n = read32(encoded, 8)?;
    let hist = read32(encoded, 12)?;
    let count = read32(encoded, 16)?;
    if n != expected
        || n > MAX_DATA
        || count == 0
        || count > n / min_match
        || count > MAX_DATA / MIN_MATCH
        || hist > MAX_HISTORY
        || hist > history.len()
        || encoded.len() >= n
        || crc(&encoded[HEADER..]) != read32(encoded, 24)? as u32
    {
        return Err("LZM9 bounds/checksum".into());
    }
    let header_ns = all_start.elapsed().as_nanos();
    let controls_start = std::time::Instant::now();
    let h = &history[history.len() - hist..];
    let mut pos = HEADER;
    let mut predicted = None;
    let mut lit_raw = 0usize;
    let mut joint: Option<usize> = None;
    let mut joint_raw = [0usize; 3];
    let mut streams: [Vec<u8>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for i in 0..4 {
        let raw = read32(encoded, 28 + i * 8)?;
        let stored = read32(encoded, 32 + i * 8)?;
        let kind = (encoded[5] >> (i * 2)) & 3;
        if (i == 0 && raw > n)
            || (i != 0 && (raw < count || raw > count * 5))
            || stored > raw
            || (kind == 3 && i == 0 && encoded[4] != 2)
            || (i == 0 && encoded[4] == 2 && kind != 3)
            || stored > encoded.len() - pos
            || (kind == 0 && stored != raw)
            || (kind != 0 && (stored == 0 || stored >= raw))
        {
            return Err("LZM9 stream bounds".into());
        }
        let v = &encoded[pos..pos + stored];
        pos += stored;
        if i == 0 {
            lit_raw = raw;
        }
        if kind == 3 && i == 0 {
            predicted = Some(predict::Reader::new(v, raw)?);
            continue;
        }
        if i == 1 && kind == 3 && v.starts_with(b"JAR1") {
            joint = Some(pos - stored)
        }
        if i != 0 {
            if joint.is_some() {
                if kind != 3 {
                    return Err("JAR1 mixed streams".into());
                }
                joint_raw[i - 1] = raw;
                continue;
            }
        }
        streams[i] = match kind {
            0 => v.to_vec(),
            1 => rans_decode(v, raw)?,
            2 => residual(v, raw)?,
            3 => integer_unpack(v, raw, count)?,
            _ => unreachable!(),
        };
        if streams[i].len() != raw {
            return Err("LZM9 stream length".into());
        }
    }
    if pos != encoded.len() {
        return Err("LZM9 trailing bytes".into());
    }
    let mut tuples = None;
    let mut tuple_pipe = None;
    if let Some(j) = joint {
        if force_fast
            || std::env::var_os("ASYM_JAR_TUPLE").as_deref() != Some(std::ffi::OsStr::new("0"))
        {
            if !force_fast && count >= 262144 && std::env::var_os("ASYM_T_JAR_PIPE").is_some() {
                match jointadaptive::TuplePipe::new(&encoded[j..], count, joint_raw) {
                    Ok(p) => tuple_pipe = Some(p),
                    Err(_) => {
                        tuples = Some(jointadaptive::decode_tuples(
                            &encoded[j..],
                            count,
                            joint_raw,
                        )?)
                    }
                }
            } else {
                tuples = Some(jointadaptive::decode_tuples(
                    &encoded[j..],
                    count,
                    joint_raw,
                )?)
            }
        } else {
            let [a, b, c] = jointadaptive::decode(&encoded[j..], count, joint_raw)?;
            streams[1] = a;
            streams[2] = b;
            streams[3] = c;
        }
    }
    let controls_ns = controls_start.elapsed().as_nanos();
    let replay_start = std::time::Instant::now();
    let mut sample_literal = 0u128;
    let mut sample_copy = 0u128;
    let mut sample_control = 0u128;
    let mut samples = 0usize;
    let mut sample_lits = 0usize;
    let copy_fast = force_fast
        || std::env::var_os("ASYM_MATCH_COPY_FAST").as_deref() != Some(std::ffi::OsStr::new("0"));
    let mut cursors = [0usize; 4];
    let mut out = Vec::with_capacity(n);
    let mut recent = [0usize; 4];
    for token_index in 0..count {
        let stamp = if prof && token_index & 63 == 0 {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let (gap, l, code) = if let Some(p) = tuple_pipe.as_mut() {
            let [a, b, c] = p.next()?;
            (a as usize, b as usize, c as usize)
        } else if let Some(v) = tuples.as_ref() {
            let [a, b, c] = v[token_index];
            (a as usize, b as usize, c as usize)
        } else {
            (
                getvar(&streams[1], &mut cursors[1])?,
                getvar(&streams[2], &mut cursors[2])?,
                getvar(&streams[3], &mut cursors[3])?,
            )
        };
        let len = l.checked_add(min_match).ok_or("LZM9 length overflow")?;
        if len < MIN_MATCH && code >= 4 && (encoded[6] != 3 || len != 3 || code - 3 > 4096) {
            return Err("LZM9 short nonrecent".into());
        };
        if gap > n - out.len() || gap > lit_raw - cursors[0] {
            return Err("LZM9 literal cap".into());
        }
        let dist = if code < 4 {
            recent[code]
        } else {
            let d = code - 3;
            if recent.contains(&d) {
                return Err("LZM9 noncanonical distance".into());
            }
            d
        };
        if dist == 0 || dist > hist + out.len() + gap || len > n - out.len() - gap {
            return Err("LZM9 match bounds".into());
        }
        let stamp = stamp.map(|t| {
            sample_control += t.elapsed().as_nanos();
            samples += 1;
            sample_lits += gap;
            std::time::Instant::now()
        });
        if let Some(ref mut q) = predicted {
            q.append_tokens(h, &mut out, &recent, gap, len, dist)?
        } else {
            out.extend_from_slice(&streams[0][cursors[0]..cursors[0] + gap]);
        }
        cursors[0] += gap;
        let stamp = stamp.map(|t| {
            sample_literal += t.elapsed().as_nanos();
            std::time::Instant::now()
        });
        remember(&mut recent, dist);
        let mut rem = len;
        if dist > out.len() {
            let back = dist - out.len();
            let k = back.min(rem);
            let off = h.len() - back;
            out.extend_from_slice(&h[off..off + k]);
            rem -= k
        }
        if rem > 0 && copy_fast {
            copy_validated(&mut out, dist, rem)?;
        } else if rem > 0 {
            let start = out.len() - dist;
            let first = dist.min(rem);
            out.extend_from_within(start..start + first);
            let base = out.len() - first;
            rem -= first;
            let mut made = first;
            while rem > 0 {
                let k = made.min(rem);
                out.extend_from_within(base..base + k);
                made += k;
                rem -= k
            }
        }
        if let Some(ref mut r) = patches {
            r.apply(token_index, len, dist, &mut out)?;
        }
        if let Some(t) = stamp {
            sample_copy += t.elapsed().as_nanos();
        }
    }
    if let Some(ref r) = patches {
        r.finish()?;
    }
    if let Some(p) = tuple_pipe.as_mut() {
        p.finish()?;
    } else if tuples.is_none() {
        for i in 1..4 {
            if cursors[i] != streams[i].len() {
                return Err("LZM9 control trailing".into());
            }
        }
    }
    let tail = lit_raw - cursors[0];
    if tail != n - out.len() {
        return Err("LZM9 literal terminal".into());
    }
    if let Some(ref mut q) = predicted {
        q.append_tokens(h, &mut out, &recent, tail, 0, 0)?;
        q.finish()?
    } else {
        out.extend_from_slice(&streams[0][cursors[0]..]);
    }
    let replay_ns = replay_start.elapsed().as_nanos();
    let cstart = std::time::Instant::now();
    if crc(&out) != read32(encoded, 20)? as u32 {
        return Err("LZM9 content CRC".into());
    }
    if prof {
        eprintln!("LZM_PROFILE raw={} literals={} tokens={} header_ns={} ctrl_ns={} replay_ns={} crc_ns={} sample_n={} sample_lits={} sample_literal_ns={} sample_copy_ns={} sample_ctrl_ns={}",n,lit_raw,count,header_ns,controls_ns,replay_ns,cstart.elapsed().as_nanos(),samples,sample_lits,sample_literal,sample_copy,sample_control)
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rnd(n: usize, mut x: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }
    #[test]
    fn entropy_exact() {
        for d in [
            vec![3; 4096],
            (0..4096).map(|i| ((i / 10) % 7) as u8).collect(),
            rnd(8192, 1384),
        ] {
            let mut h = [0u32; 256];
            for &c in &d {
                h[c as usize] += 1
            }
            let m = model(&h);
            let x = rans_frame(&d, &m, &[]);
            assert_eq!(rans_decode(&x, d.len()).unwrap(), d);
            if let Some(y) = rans_encode(&d, true) {
                assert_eq!(rans_decode(&y, d.len()).unwrap(), d);
                assert!(rans_decode(&y[..y.len() - 1], d.len()).is_err())
            }
        }
    }
    #[test]
    fn repetitive() {
        let d = b"abcde".repeat(50000);
        let v = encode(&d, &[]).unwrap();
        assert!(v.len() < 1000);
        assert_eq!(decode(&v, d.len(), &[]).unwrap(), d);
        let d = [
            rnd(2048, 123),
            rnd(2048, 456),
            rnd(2048, 123),
            rnd(2048, 456),
        ]
        .concat();
        let v = encode(&d, &[]).unwrap();
        assert_eq!(decode(&v, d.len(), &[]).unwrap(), d);
    }
    #[test]
    fn history() {
        let h = rnd(128 * 1024, 88761);
        let mut d = h[12345..45678].to_vec();
        d.extend_from_slice(b"HEADER");
        d.extend_from_slice(&h[87123..100000]);
        d.extend_from_slice(&h[12345..45678]);
        let v = encode(&d, &h).unwrap();
        assert_eq!(decode(&v, d.len(), &h).unwrap(), d);
        assert!(decode(&v, d.len(), &[]).is_err());
        let h2 = rnd(h.len(), 982);
        assert!(decode(&v, d.len(), &h2).is_err());
        let h = b"0123456789".repeat(64);
        let d = b"0123456789".repeat(2000);
        let v = encode(&d, &h).unwrap();
        assert_eq!(decode(&v, d.len(), &h).unwrap(), d);
    }
    #[test]
    fn malformed() {
        let d = b"123456789abcdef".repeat(800);
        let v = encode(&d, &[]).unwrap();
        for cut in [0, 1, 10, HEADER - 1, HEADER, v.len() - 1] {
            assert!(decode(&v[..cut], d.len(), &[]).is_err())
        }
        for p in [0, 4, 6, 8, 12, 16, 20, 24, 28, 32, v.len() - 1] {
            let mut b = v.clone();
            b[p] ^= 0xff;
            assert!(decode(&b, d.len(), &[]).is_err(), "{p}")
        }
        let mut b = v.clone();
        b.extend_from_slice(b"X");
        assert!(decode(&b, d.len(), &[]).is_err());
        let mut b = v.clone();
        let p =
            HEADER + read32(&b, 32).unwrap() + read32(&b, 40).unwrap() + read32(&b, 48).unwrap();
        b[p] = 0;
        let c = crc(&b[HEADER..]);
        b[24..28].copy_from_slice(&c.to_le_bytes());
        assert!(decode(&b, d.len(), &[]).is_err());
    }
    #[test]
    fn raw_fallback_and_fuzz() {
        assert!(encode(&rnd(65536, 713), &[]).is_none());
        assert!(encode(b"", b"").is_none());
        for i in 1..100 {
            let mut d = rnd(128 + i * 31, i as u64 + 1);
            let end = d.len() / 3;
            let t = d[..end].to_vec();
            d.extend_from_slice(&t);
            d.extend_from_slice(&t);
            if let Some(v) = encode(&d, &[]) {
                assert_eq!(decode(&v, d.len(), &[]).unwrap(), d)
            }
        }
    }
}

#[cfg(test)]
mod reciprocal_tests {
    use super::*;
    #[test]
    fn exact_all_frequencies() {
        let mut x = 17u32;
        for f in 1..=TOT as u32 {
            for y in [0, 1, f - 1, f, f + 1, u32::MAX, u32::MAX - 1, 1 << 31] {
                assert_eq!(exact_div(y, f), y / f)
            }
            for _ in 0..1024 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                assert_eq!(exact_div(x, f), x / f)
            }
        }
    }
}

#[cfg(test)]
mod avx_tests {
    use super::*;
    #[test]
    fn lcp_all_offsets() {
        for n in [0, 1, 7, 8, 15, 16, 31, 32, 63, 64, 127, 128, 129, 257, 1025] {
            let a = vec![173u8; n];
            for k in 0..=n {
                let mut b = a.clone();
                if k < n {
                    b[k] = 13
                }
                assert_eq!(common(&a, &b), k)
            }
        }
    }
}

pub fn encode_pe_context<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    cost_mode: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let limit = best_len.min(data.len());
    if limit <= HEADER {
        return None;
    }
    let s = match_streams_cost(data, history, stride, None, false, cost_mode)?;
    frame_limited_inner(data, s, limit, 3, residual, Some(history), 1)
}

pub fn encode_pe_routed<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    cost_mode: u8,
    context: u8,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    encode_pe_routed_priced(
        data, history, stride, best_len, cost_mode, context, None, residual,
    )
}
pub(crate) fn encode_pe_routed_priced<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    cost_mode: u8,
    context: u8,
    bonus: Option<usize>,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    encode_pe_routed_priced_hint(
        data, history, stride, best_len, cost_mode, context, bonus, residual, false,
    )
}
pub(crate) fn encode_pe_routed_priced_hint<F>(
    data: &[u8],
    history: &[u8],
    stride: usize,
    best_len: usize,
    cost_mode: u8,
    context: u8,
    bonus: Option<usize>,
    residual: F,
    split_hint: bool,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let context = if data.starts_with(b"PGO1") && matches!(context, 94 | 118) {
        std::env::var("ASYM_S_PE_CTX")
            .ok()
            .and_then(|x| x.parse::<u8>().ok())
            .filter(|x| matches!(x, 94 | 118 | 120 | 122 | 124 | 126..=139))
            .unwrap_or(context)
    } else {
        context
    };
    let limit = best_len.min(data.len());
    if limit <= HEADER
        || !((2..=15).contains(&context)
            || (50..=53).contains(&context)
            || (60..=62).contains(&context)
            || (70..=73).contains(&context)
            || ((78..=81).contains(&context)
                || ((90..=91).contains(&context)
                    || ((94..=97).contains(&context) || (102..=139).contains(&context)))))
    {
        return None;
    }
    let stamp = std::time::Instant::now();
    let s = match_streams_priced(data, history, stride, None, false, cost_mode, bonus)?;
    let parse_ns = stamp.elapsed().as_nanos();
    let lit = s.data[0].len();
    let tokens = s.count;
    let raw = data.len();
    let stamp = std::time::Instant::now();
    let alt = if data.starts_with(b"ELT1") && context == 94 {
        std::env::var("ASYM_S_ELF_DUAL")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|v| matches!(v, 112 | 116 | 118 | 126..=137))
    } else {
        None
    };
    if let Some(alt) = alt {
        let mut residual = residual;
        let original =
            frame_limited_inner(data, s.clone(), limit, 3, &mut residual, Some(history), 94);
        let base = original.as_ref().map_or(limit, Vec::len);
        let allowance = std::env::var("ASYM_S_ELF_BUDGET")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4096)
            .min(8192);
        let cap = limit.min(base.saturating_add(allowance).saturating_add(1));
        let other = frame_limited_inner(data, s, cap, 3, &mut residual, Some(history), alt);
        if std::env::var_os("ASYM_R_ELF_TRACE").is_some() {
            eprintln!(
                "ELF_DUAL original={} candidate={} cap={} mode={}",
                base,
                other.as_ref().map_or(0, Vec::len),
                cap,
                alt
            )
        }
        return other.or(original);
    }
    let z = frame_limited_inner_hint(
        data,
        s,
        limit,
        3,
        residual,
        Some(history),
        context,
        split_hint,
    );
    if std::env::var_os("ASYM_T5_PROFILE").is_some() {
        eprintln!(
            "T5_STAGE raw={} lit={} tokens={} parse_ns={} code_ns={} bytes={}",
            raw,
            lit,
            tokens,
            parse_ns,
            stamp.elapsed().as_nanos(),
            z.as_ref().map_or(0, Vec::len)
        )
    }
    z
}

pub fn encode_pe_patch<F>(
    data: &[u8],
    limit: usize,
    cost_mode: u8,
    context: u8,
    min_prefix: usize,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    pepatch::encode(data, limit, cost_mode, context, min_prefix, residual)
}

/// Persistent-finder chained encoder for an independent PEB2 group (<= 64 MiB).
/// Reuses short/long/deep/near3/hash-chain tables across chained blocks inside the group
/// with ZERO cross-block re-hashing, while keeping 100% standard LZM9+RLC1+JAR1 wire format!
#[allow(dead_code)]
pub fn encode_group_chain<F>(
    group: &[u8],
    block_size: usize,
    hc_depth: usize,
    ctx: u8,
    residual: F,
) -> Vec<(usize, Option<Vec<u8>>)>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    encode_group_chain_dp(group, block_size, hc_depth, ctx, false, residual)
}
pub fn encode_group_chain_dp<F>(
    group: &[u8],
    block_size: usize,
    hc_depth: usize,
    ctx: u8,
    use_dp: bool,
    residual: F,
) -> Vec<(usize, Option<Vec<u8>>)>
where
    F: Fn(&[u8]) -> Option<Vec<u8>> + Sync,
{
    let bs = block_size.clamp(65536, MAX_DATA);
    if group.is_empty() {
        return Vec::new();
    }
    let total = group.len();
    let mut out = Vec::new();
    // Allocate persistent Finder tables once for the entire group (only when total <= MAX_HISTORY + MAX_DATA).
    let low_mem = std::env::var_os("ASYM_LOW_MEM").is_some();
    let sc = slot_count(
        total.min(1 << 20) + bs.min(1 << 20),
        4,
        1 << 14,
        if low_mem { 1 << 16 } else { 1 << 18 },
    );
    let lc = slot_count(total, 4, 1 << 15, if low_mem { 1 << 18 } else { 1 << 21 });
    let deep_cells = (total / 8)
        .next_power_of_two()
        .clamp(1 << 15, if low_mem { 1 << 17 } else { 1 << 20 });
    let eff_hc = if low_mem { hc_depth.min(4) } else { hc_depth };
    let hc_bits = if low_mem {
        17
    } else if total >= 4 << 20 {
        20
    } else if total >= 1 << 20 {
        19
    } else {
        17
    };
    let hc_size = if eff_hc > 0 { 1usize << hc_bits } else { 0 };
    let mut f = Finder {
        memo: std::array::from_fn(|_| std::cell::Cell::new(HashMemo::default())),
        prefetch: true,
        table_prefetch: total >= 256 * 1024,
        index: None,
        v: View { h: &[], d: group },
        short: vec![[0; 2]; sc],
        long: vec![[0; 2]; lc],
        sm: sc - 1,
        lm: lc - 1,
        qbits: 192,
        deep: Some(vec![[0u32; 4]; deep_cells]),
        deep16: None,
        deep_kind: 3,
        prune: 2,
        short_min: 3,
        short_floor: 32,
        short_credit: 0,
        near3: Some(vec![0u32; 1 << 16]),
        near3_limit: 4096,
        near3_sparse: 0,
        oldrep: 2,
        old_reps: [0; 4],
        near3_small: None,
        near3_sample: 0,
        hc_head: if eff_hc > 0 {
            vec![0u32; hc_size]
        } else {
            Vec::new()
        },
        hc_prev: if eff_hc > 0 {
            vec![0u32; total]
        } else {
            Vec::new()
        },
        hc_mask: if eff_hc > 0 { hc_size - 1 } else { 0 },
        hc_depth: eff_hc,
        hc_base: 0,
    };
    let lit_scale: u64 = std::env::var("ASYM_DP_LIT_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&x| (50..=130).contains(&x))
        .unwrap_or(95);
    #[derive(Clone, Copy)]
    struct DpNode {
        price: u64,
        prev: u16,
        len: u16,
        dist: u32,
        lit_run: u16,
        recent: [usize; 4],
    }
    const DPW: usize = 4096;
    let mut dp = if use_dp {
        vec![
            DpNode {
                price: u64::MAX / 2,
                prev: 0,
                len: 0,
                dist: 0,
                lit_run: 0,
                recent: [0; 4]
            };
            DPW + 2
        ]
    } else {
        Vec::new()
    };
    let mut cands: Vec<(usize, usize)> = if use_dp {
        Vec::with_capacity(64)
    } else {
        Vec::new()
    };
    let mut ops: Vec<(usize, usize, usize)> = if use_dp {
        Vec::with_capacity(1024)
    } else {
        Vec::new()
    };
    #[inline(always)]
    fn jar_bits_g(x: usize, base: u64) -> u64 {
        if x == 0 {
            base
        } else if x < 16 {
            base + 32 + ((usize::BITS - x.leading_zeros()) as u64) * 16
        } else {
            base + 64 + ((usize::BITS - 1 - x.leading_zeros()) as u64) * 32
        }
    }
    #[inline(always)]
    fn dist_jar_bits_g(dc: usize) -> u64 {
        match dc {
            0 => 56,
            1 => 96,
            2 => 112,
            3 => 128,
            _ => {
                let d = dc - 3;
                144 + ((usize::BITS - 1 - d.leading_zeros()) as u64) * 32
            }
        }
    }
    let mut off = 0usize;
    let multi = total > bs;
    std::thread::scope(|sc| {
        let mut pending_jobs: Vec<(
            usize,
            Option<std::thread::ScopedJoinHandle<'_, Option<Vec<u8>>>>,
        )> = Vec::new();
        while off < total {
            let end = (off + bs).min(total);
            let d = &group[off..end];
            let h = &group[..off];
            if d.len() < MIN_MATCH || h.len() > MAX_HISTORY {
                if multi {
                    pending_jobs.push((d.len(), None));
                } else {
                    out.push((d.len(), None));
                }
                off = end;
                continue;
            }
            let mut hist = [0u32; 256];
            for &x in d {
                hist[x as usize] += 1;
            }
            let ent: f64 = hist
                .iter()
                .filter(|&&x| x != 0)
                .map(|&x| {
                    let p = x as f64 / d.len() as f64;
                    -p * p.log2()
                })
                .sum();
            f.qbits = ((ent / 8.0 * 256.0) as usize).clamp(64, 256);
            f.v = View { h, d };
            f.memo = std::array::from_fn(|_| std::cell::Cell::new(HashMemo::default()));
            f.old_reps = [0; 4];
            let start = h.len();
            let mut s = Streams {
                data: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
                count: 0,
                need_history: 0,
                min_match: 3,
                near3: true,
            };
            let mut recent = [0usize; 4];
            let mut pending = start;
            let mut model = BitCost::new_priced(d, f.qbits, 9, None);
            if use_dp {
                let n_end = f.v.n();
                let mut pos = start;
                let mut dp_misses = 0usize;
                let eff_lit_scale = if f.qbits >= 210 {
                    lit_scale.max(115)
                } else {
                    lit_scale
                };
                let hc_lim = if f.qbits >= 220 {
                    f.hc_depth.min(6)
                } else {
                    f.hc_depth
                };
                while pos < n_end {
                    let chunk_end = (pos + DPW).min(n_end);
                    let w = chunk_end - pos;
                    for x in &mut dp[..=w] {
                        x.price = u64::MAX / 2;
                    }
                    dp[0] = DpNode {
                        price: 0,
                        prev: 0,
                        len: 0,
                        dist: 0,
                        lit_run: (pos - pending).min(65535) as u16,
                        recent,
                    };
                    let mut best_reach = 0usize;
                    let mut i = 0usize;
                    while i < w {
                        let cur = dp[i];
                        if cur.price >= u64::MAX / 2 {
                            f.insert(pos + i);
                            i += 1;
                            continue;
                        }
                        let gp = pos + i;
                        let lcost =
                            (model.lit(gp - start, 1, f.qbits) as u64 * eff_lit_scale) / 100;
                        let lit_price = cur.price + lcost;
                        if lit_price < dp[i + 1].price {
                            dp[i + 1] = DpNode {
                                price: lit_price,
                                prev: i as u16,
                                len: 0,
                                dist: 0,
                                lit_run: cur.lit_run.saturating_add(1),
                                recent: cur.recent,
                            };
                            if i + 1 > best_reach {
                                best_reach = i + 1;
                            }
                        }
                        let hcap = if f.qbits >= 252 || dp_misses >= 10 {
                            0
                        } else {
                            hc_lim
                        };
                        f.collect_dp_matches(gp, &cur.recent, &mut cands, hcap);
                        f.insert(gp);
                        if cands.is_empty() {
                            dp_misses += 1;
                            i += 1;
                            continue;
                        }
                        dp_misses = 0;
                        let gap = cur.lit_run as usize;
                        let gap_bits = jar_bits_g(gap, 44);
                        let mut big_match = 0usize;
                        let can_jump = i == best_reach || best_reach == i + 1;
                        for &(mlen, dist) in &cands {
                            let cap_len = mlen.min(w - i);
                            if cap_len < 3 {
                                continue;
                            }
                            let dc = cur
                                .recent
                                .iter()
                                .position(|&d| d == dist)
                                .unwrap_or(dist + 3);
                            if cap_len < MIN_MATCH && dc >= 4 && dist > 4096 {
                                continue;
                            }
                            let dbits = dist_jar_bits_g(dc);
                            let mut next_rec = cur.recent;
                            remember(&mut next_rec, dist);
                            if cap_len >= 24 && can_jump && cap_len > big_match {
                                big_match = cap_len;
                            }
                            let min_l = if dc < 4 || dist <= 4096 { 3 } else { MIN_MATCH };
                            let base_p = cur.price + gap_bits + dbits;
                            if cap_len <= 8 {
                                for l in min_l..=cap_len {
                                    let price = base_p + jar_bits_g(l - 3, 52);
                                    if price < dp[i + l].price {
                                        dp[i + l] = DpNode {
                                            price,
                                            prev: i as u16,
                                            len: l as u16,
                                            dist: dist as u32,
                                            lit_run: 0,
                                            recent: next_rec,
                                        };
                                        if i + l > best_reach {
                                            best_reach = i + l;
                                        }
                                    }
                                }
                            } else {
                                for l in [min_l, min_l + 1, cap_len - 2, cap_len - 1, cap_len] {
                                    if l < min_l || l > cap_len {
                                        continue;
                                    }
                                    let price = base_p + jar_bits_g(l - 3, 52);
                                    if price < dp[i + l].price {
                                        dp[i + l] = DpNode {
                                            price,
                                            prev: i as u16,
                                            len: l as u16,
                                            dist: dist as u32,
                                            lit_run: 0,
                                            recent: next_rec,
                                        };
                                        if i + l > best_reach {
                                            best_reach = i + l;
                                        }
                                    }
                                }
                            }
                        }
                        if big_match >= 24 && best_reach == i + big_match {
                            f.skip(gp + 1, big_match - 1);
                            i += big_match;
                            continue;
                        }
                        i += 1;
                    }
                    ops.clear();
                    let mut k = w;
                    while k > 0 {
                        let nd = dp[k];
                        if nd.len > 0 {
                            ops.push((pos + nd.prev as usize, nd.len as usize, nd.dist as usize));
                        }
                        k = nd.prev as usize;
                    }
                    ops.reverse();
                    for &(mp, mlen, dist) in &ops {
                        if s.count >= MAX_DATA / MIN_MATCH {
                            s.count = 0;
                            break;
                        }
                        let gap = mp - pending;
                        let code = remember(&mut recent, dist);
                        s.data[0].extend_from_slice(&d[pending - start..mp - start]);
                        var(&mut s.data[1], gap);
                        var(&mut s.data[2], mlen - 3);
                        var(&mut s.data[3], code);
                        model.update([gap, mlen - 3, code]);
                        if dist > mp - start {
                            s.need_history = s.need_history.max(dist - (mp - start));
                        }
                        s.count += 1;
                        pending = mp + mlen;
                    }
                    pos = chunk_end;
                }
            } else {
                let mut p = start;
                let mut cached_next = None::<Hit>;
                while p + 3 <= f.v.n() {
                    let mut hit = cached_next
                        .take()
                        .unwrap_or_else(|| f.find_cost(p, p - pending, &recent, Some(&model)));
                    if hit.len == 0 {
                        f.insert(p);
                        p += 1;
                        continue;
                    }
                    if hit.len < 64 && p + 1 + MIN_MATCH <= f.v.n() {
                        f.insert(p);
                        let next = f.find_cost(p + 1, p + 1 - pending, &recent, Some(&model));
                        let choice = if hit.len <= 24
                            && next.len >= MIN_MATCH
                            && (next.gain - hit.gain).abs() <= 128
                        {
                            plan_short(&f, p, pending, &recent, &model, hit, next, 16)
                        } else {
                            None
                        };
                        if let Some((k, z)) = choice {
                            if k != 0 {
                                for q in p..p + k {
                                    f.insert(q);
                                }
                                p += k;
                                continue;
                            } else {
                                hit = z;
                            }
                        } else if next.gain > hit.gain + 64 {
                            cached_next = Some(next);
                            p += 1;
                            continue;
                        }
                        if hit.len < MIN_MATCH && p + 2 + MIN_MATCH <= f.v.n() {
                            let q = f.find_cost_cap(
                                p + 2,
                                p + 2 - pending,
                                &recent,
                                Some(&model),
                                f.hc_depth.min(6),
                            );
                            if q.len >= MIN_MATCH && q.gain > hit.gain + 16 {
                                f.insert(p + 1);
                                p += 2;
                                continue;
                            }
                            if next.len >= MIN_MATCH && next.gain > hit.gain + 16 {
                                cached_next = Some(next);
                                p += 1;
                                continue;
                            }
                        }
                    }
                    let gap = p - pending;
                    s.data[0].extend_from_slice(&d[pending - start..p - start]);
                    var(&mut s.data[1], gap);
                    var(&mut s.data[2], hit.len - 3);
                    let evicted = recent[3];
                    let dc = remember(&mut recent, hit.dist);
                    if dc >= 4 && evicted != 0 && evicted <= 4096 {
                        f.old_reps.copy_within(0..3, 1);
                        f.old_reps[0] = evicted;
                    }
                    var(&mut s.data[3], dc);
                    model.update([gap, hit.len - 3, dc]);
                    s.need_history = s.need_history.max(hit.dist.saturating_sub(p - start));
                    s.count += 1;
                    if s.count > MAX_DATA / MIN_MATCH {
                        s.count = 0;
                        break;
                    }
                    f.skip(p, hit.len);
                    p += hit.len;
                    pending = p;
                }
            }
            if s.count > 0 {
                s.data[0].extend_from_slice(&d[pending - start..]);
                if multi {
                    let res_ref = &residual;
                    let handle = sc.spawn(move || {
                        frame_limited_inner_hint(
                            d,
                            s,
                            d.len(),
                            3,
                            &mut |b: &[u8]| res_ref(b),
                            Some(h),
                            ctx,
                            true,
                        )
                    });
                    pending_jobs.push((d.len(), Some(handle)));
                } else {
                    let enc = frame_limited_inner_hint(
                        d,
                        s,
                        d.len(),
                        3,
                        &mut |b: &[u8]| residual(b),
                        Some(h),
                        ctx,
                        true,
                    );
                    out.push((d.len(), enc));
                }
            } else if multi {
                pending_jobs.push((d.len(), None));
            } else {
                out.push((d.len(), None));
            }
            off = end;
        }
        for (blen, jh) in pending_jobs {
            let enc = jh.and_then(|h| h.join().ok().flatten());
            out.push((blen, enc));
        }
    });
    out
}

#[cfg(test)]
mod short_rep_tests {
    use super::*;
    #[test]
    fn wire_short_and_reject() {
        let h = b"abcde".repeat(20);
        for min in [2usize, 3, 4] {
            let d = [b"abcde".repeat(200), b"abcde"[..min].to_vec()].concat();
            let make = |code| {
                let mut s = Streams {
                    data: [vec![], vec![], vec![], vec![]],
                    count: 2,
                    need_history: 5,
                    min_match: min,
                    near3: false,
                };
                for (gap, len, dc) in [(0, 1000, 8), (0, min, code)] {
                    var(&mut s.data[1], gap);
                    var(&mut s.data[2], len - min);
                    var(&mut s.data[3], dc);
                }
                frame(&d, s, |_| None).unwrap()
            };
            let v = make(0);
            assert_eq!(v[6], (4 - min) as u8);
            assert_eq!(decode(&v, d.len(), &h).unwrap(), d);
            assert!(decode(&v, d.len(), &[]).is_err());
            let mut bad = v.clone();
            bad[6] = 4;
            assert!(decode(&bad, d.len(), &h).is_err());
            assert!(decode(&v[..v.len() - 1], d.len(), &h).is_err());
            if min < 4 {
                let mut bad = v.clone();
                bad[6] = 0;
                assert!(decode(&bad, d.len(), &h).is_err());
                let bad = make(13);
                assert!(decode(&bad, d.len(), &h)
                    .unwrap_err()
                    .contains("short nonrecent"));
            }
        }
    }
    #[test]
    fn recent_only_selector() {
        let d = [b"abcX".as_slice(), b"abcY".as_slice()].concat();
        let mut f = Finder::new(&[], &d, 4);
        f.short_min = 3;
        let mut m = BitCost::new(&d, 256, 9);
        for _ in 0..8192 {
            m.update([0, 0, 0]);
        }
        let hit = f.find_rep(4, 0, &[4, 0, 0, 0], Some(&m));
        assert_eq!((hit.len, hit.dist), (3, 4));
        assert_eq!(f.find_rep(4, 0, &[0; 4], Some(&m)).len, 0);
        f.short_min = 4;
        assert_eq!(f.find_rep(4, 0, &[4, 0, 0, 0], Some(&m)).len, 0);
    }
}

#[cfg(test)]
mod near3_tests {
    use super::*;
    #[test]
    fn near3_wire() {
        let h = b"abcde".repeat(20);
        let d = [b"abcde".repeat(200), b"abc".to_vec()].concat();
        let make = |dc| {
            let mut s = Streams {
                data: [vec![], vec![], vec![], vec![]],
                count: 2,
                need_history: 5,
                min_match: 3,
                near3: true,
            };
            for (g, l, c) in [(0, 1000, 8), (0, 3, dc)] {
                var(&mut s.data[1], g);
                var(&mut s.data[2], l - 3);
                var(&mut s.data[3], c);
            }
            frame(&d, s, |_| None).unwrap()
        };
        let v = make(13);
        assert_eq!(v[6], 3);
        assert_eq!(decode(&v, d.len(), &h).unwrap(), d);
        let mut bad = v.clone();
        bad[6] = 1;
        assert!(decode(&bad, d.len(), &h).is_err());
        assert!(decode(&make(4100), d.len(), &h).is_err());
    }
}
