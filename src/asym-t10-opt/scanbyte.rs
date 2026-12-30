// Conservative first-byte filter shared by independent PE inverse scanners.
// Never classifies an operand itself: only skips bytes that cannot start one.
#[inline(always)]
pub(crate) fn possible(x: u8, full: bool) -> bool {
    matches!(x, 0xe8 | 0xe9 | 0x0f)
        || (full
            && matches!(
                x,
                0x40..=0x4f
                    | 0x66
                    | 0xf2
                    | 0xf3
                    | 0x8b
                    | 0x8d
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
            ))
}
const fn masks(high: bool) -> [u8; 16] {
    let mut out = [0; 16];
    let mut x = 0usize;
    while x < 256 {
        let b = x as u8;
        let yes = matches!(
            b,
            0xe8 | 0xe9 | 0x0f | 0x40
                ..=0x4f
                    | 0x66
                    | 0xf2
                    | 0xf3
                    | 0x8b
                    | 0x8d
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
        );
        if yes && ((x & 15) >= 8) == high {
            out[x >> 4] |= 1 << (x & 7)
        }
        x += 1
    }
    out
}
const LO: [u8; 16] = masks(false);
const HI: [u8; 16] = masks(true);
const BITS: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mask_avx2(b: &[u8], full: bool) -> u32 {
    use std::arch::x86_64::*;
    let v = _mm256_loadu_si256(b.as_ptr() as *const __m256i);
    if !full {
        let a = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(0xe8u8 as i8));
        let c = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(0xe9u8 as i8));
        let d = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(0x0f));
        return _mm256_movemask_epi8(_mm256_or_si256(a, _mm256_or_si256(c, d))) as u32;
    }
    let low = _mm256_and_si256(v, _mm256_set1_epi8(15));
    let high = _mm256_and_si256(_mm256_srli_epi16(v, 4), _mm256_set1_epi8(15));
    let l = _mm256_shuffle_epi8(
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LO.as_ptr() as *const __m128i)),
        high,
    );
    let h = _mm256_shuffle_epi8(
        _mm256_broadcastsi128_si256(_mm_loadu_si128(HI.as_ptr() as *const __m128i)),
        high,
    );
    let select = _mm256_cmpgt_epi8(low, _mm256_set1_epi8(7));
    let m = _mm256_blendv_epi8(l, h, select);
    let bit = _mm256_shuffle_epi8(
        _mm256_broadcastsi128_si256(_mm_loadu_si128(BITS.as_ptr() as *const __m128i)),
        low,
    );
    !(_mm256_movemask_epi8(_mm256_cmpeq_epi8(
        _mm256_and_si256(m, bit),
        _mm256_setzero_si256(),
    )) as u32)
}
// PGO mode 5 has a stronger conservative necessary condition than
// the generic byte scanner. A nonprefix RIP opcode needs ModRM & 0xc7 == 5;
// a prefix needs a following potential opener. E8/E9/0F are retained.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mask_operand5(b: &[u8]) -> u32 {
    use std::arch::x86_64::*;
    debug_assert!(b.len() >= 33);
    let v = _mm256_loadu_si256(b.as_ptr() as *const __m256i);
    let next = _mm256_loadu_si256(b.as_ptr().add(1) as *const __m256i);
    let eq = |x: u8| _mm256_cmpeq_epi8(v, _mm256_set1_epi8(x as i8));
    let control = _mm256_or_si256(eq(0xe8), _mm256_or_si256(eq(0xe9), eq(0x0f)));
    let rex = _mm256_cmpeq_epi8(
        _mm256_and_si256(v, _mm256_set1_epi8(0xf0u8 as i8)),
        _mm256_set1_epi8(0x40),
    );
    let prefix = _mm256_or_si256(
        rex,
        _mm256_or_si256(eq(0x66), _mm256_or_si256(eq(0xf2), eq(0xf3))),
    );
    let direct = _mm256_cmpeq_epi8(
        _mm256_and_si256(next, _mm256_set1_epi8(0xc7u8 as i8)),
        _mm256_set1_epi8(5),
    );
    let ctl = _mm256_movemask_epi8(control) as u32;
    let pre = _mm256_movemask_epi8(prefix) as u32;
    let dir = _mm256_movemask_epi8(direct) as u32;
    let all = mask_avx2(b, true);
    let next_possible = mask_avx2(&b[1..], true);
    all & (ctl | (pre & next_possible) | (!pre & dir))
}
pub(crate) struct Scan {
    base: usize,
    end: usize,
    mask: u32,
    full: bool,
    avx: bool,
    operand5: bool,
}
impl Scan {
    pub(crate) fn new(full: bool) -> Self {
        #[cfg(target_arch = "x86_64")]
        let avx = std::is_x86_feature_detected!("avx2");
        #[cfg(not(target_arch = "x86_64"))]
        let avx = false;
        Self {
            base: 0,
            end: 0,
            mask: 0,
            full,
            avx,
            operand5: false,
        }
    }
    pub(crate) fn operand5(full: bool) -> Self {
        let mut s = Self::new(full);
        s.operand5 = full;
        s
    }
    #[inline]
    pub(crate) fn next(&mut self, b: &[u8], mut p: usize, end: usize) -> usize {
        debug_assert!(end <= b.len() && p <= end);
        while p < end {
            if p >= self.end || p < self.base {
                self.base = p;
                self.end = (p + 32).min(end);
                let a = &b[p..self.end];
                #[cfg(target_arch = "x86_64")]
                if self.avx && a.len() == 32 {
                    self.mask = unsafe {
                        if self.operand5 && self.end < end {
                            mask_operand5(&b[p..self.end + 1])
                        } else {
                            mask_avx2(a, self.full)
                        }
                    }
                } else {
                    self.mask = 0;
                    for (i, &x) in a.iter().enumerate() {
                        self.mask |= (possible(x, self.full) as u32) << i
                    }
                }
                #[cfg(not(target_arch = "x86_64"))]
                {
                    self.mask = 0;
                    for (i, &x) in a.iter().enumerate() {
                        self.mask |= (possible(x, self.full) as u32) << i
                    }
                }
            }
            let m = self.mask & (!0u32 << (p - self.base));
            if m != 0 {
                return self.base + m.trailing_zeros() as usize;
            }
            p = self.end;
        }
        end
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_memberships_and_offsets() {
        let d: Vec<u8> = (0..4096)
            .map(|i| ((i * 73 + i / 257) % 256) as u8)
            .collect();
        for full in [false, true] {
            let mut s = Scan::new(full);
            for i in 0..d.len() {
                let end = d.len();
                assert_eq!(
                    s.next(&d, i, end),
                    d[i..]
                        .iter()
                        .position(|&x| possible(x, full))
                        .map_or(end, |j| j + i)
                );
            }
            #[cfg(target_arch = "x86_64")]
            if std::is_x86_feature_detected!("avx2") {
                for a in (0..256).step_by(32) {
                    let q: Vec<u8> = (a..a + 32).map(|x| x as u8).collect();
                    let m = unsafe { mask_avx2(&q, full) };
                    for (i, &x) in q.iter().enumerate() {
                        assert_eq!(m >> i & 1, possible(x, full) as u32)
                    }
                }
            }
        }
    }
}
