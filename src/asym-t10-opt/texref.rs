/* TexIndex: bounded exact byte references to image-sized JPEG/PNG ranges
wholly inside the supplied raw history. No parsing/codec dependency.
Signature recognition narrows candidates, never establishes equality. */
pub const MIN_IMAGE: usize = 1024;
pub const MAX_IMAGE: usize = 16 << 20;
pub const MAX_SCAN: usize = 64 << 20;
const MAX_POSITIONS: usize = 16_384;
const MAX_PREFIX_CANDIDATES: usize = 128;
const MAX_EXACT_COMPARES: usize = 4;
const PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
#[inline]
pub fn has_image_signature(d: &[u8]) -> bool {
    d.len() >= MIN_IMAGE
        && d.len() <= MAX_IMAGE
        && (d.starts_with(&[0xff, 0xd8, 0xff]) || d.starts_with(&PNG))
}
#[inline]
fn signature_at(h: &[u8], p: usize) -> bool {
    // Caller only visits positions with >=MIN_IMAGE remaining.
    if h[p] == 0xff {
        h[p + 1] == 0xd8 && h[p + 2] == 0xff
    } else if h[p] == 0x89 {
        h[p..p + 8] == PNG
    } else {
        false
    }
}
#[inline]
fn fingerprint(d: &[u8]) -> u64 {
    // Fixed prefix anchors including past typical JPEG tables / PNG header.
    // d always contains at least MIN_IMAGE bytes. Exact equality is separate.
    let mut x = 0xcbf29ce484222325u64;
    for p in [0usize, 8, 32, 64, 128, 256, 512, 768] {
        let v = u64::from_le_bytes(d[p..p + 8].try_into().unwrap());
        x = (x ^ v).wrapping_mul(0x9e3779b185ebca87);
        x ^= x >> 29;
    }
    x
}
#[derive(Clone, Copy)]
struct Entry {
    key: u64,
    pos: usize,
}
/// Immutable borrowed raw history; index creation scans at most its newest
/// 64MiB. Each job builds at most one index, reusable for all embedded images.
pub struct TexIndex<'a> {
    h: &'a [u8],
    entries: Vec<Entry>,
}
impl<'a> TexIndex<'a> {
    pub fn new(h: &'a [u8]) -> Self {
        let mut entries = Vec::new();
        if h.len() < MIN_IMAGE {
            return Self { h, entries };
        }
        let start = h.len().saturating_sub(MAX_SCAN);
        let end = h.len() - MIN_IMAGE + 1;
        if start >= end {
            return Self { h, entries };
        }
        #[inline]
        fn put(h: &[u8], p: usize, entries: &mut Vec<Entry>) {
            if signature_at(h, p) {
                entries.push(Entry {
                    key: fingerprint(&h[p..]),
                    pos: p,
                })
            }
        }
        let mut p = end;
        // SSE2 is baseline on x86_64. Loads wholly in range; scan newest first
        // so the deterministic cap retains nearer image candidates.
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            let jpeg = unsafe { _mm_set1_epi8(-1) };
            let png = unsafe { _mm_set1_epi8(0x89u8 as i8) };
            while p - start >= 16 && entries.len() < MAX_POSITIONS {
                p -= 16;
                let mut mask = unsafe {
                    let v = _mm_loadu_si128(h.as_ptr().add(p) as *const __m128i);
                    _mm_movemask_epi8(_mm_or_si128(
                        _mm_cmpeq_epi8(v, jpeg),
                        _mm_cmpeq_epi8(v, png),
                    )) as u32
                };
                while mask != 0 && entries.len() < MAX_POSITIONS {
                    let b = 31 - mask.leading_zeros();
                    mask ^= 1 << b;
                    put(h, p + b as usize, &mut entries);
                }
            }
        }
        while p > start && entries.len() < MAX_POSITIONS {
            p -= 1;
            if h[p] == 0xff || h[p] == 0x89 {
                put(h, p, &mut entries)
            }
        }
        entries.sort_unstable_by(|a, b| a.key.cmp(&b.key).then(b.pos.cmp(&a.pos)));
        Self { h, entries }
    }
    /// Entire image must fit inside h. Return distance from history END to
    /// candidate START, newest match first; exact equality required. A missed
    /// candidate due to limits simply yields None (caller stores regular image).
    pub fn find(&self, d: &[u8]) -> Option<usize> {
        if !has_image_signature(d) || d.len() > self.h.len() {
            return None;
        }
        let key = fingerprint(d);
        let start = self.entries.partition_point(|e| e.key < key);
        let mut exact = 0usize;
        let mid = (d.len() / 2).min(d.len() - 16);
        for e in self.entries[start..].iter().take(MAX_PREFIX_CANDIDATES) {
            if e.key != key {
                break;
            }
            let end = e.pos.checked_add(d.len())?;
            let Some(v) = self.h.get(e.pos..end) else {
                continue;
            };
            // Cheap disqualifiers before costly comparison. All ranges validated.
            if v[..16] != d[..16]
                || v[mid..mid + 16] != d[mid..mid + 16]
                || v[d.len() - 16..] != d[d.len() - 16..]
            {
                continue;
            }
            exact += 1;
            if v == d {
                return Some(self.h.len() - e.pos);
            }
            if exact >= MAX_EXACT_COMPARES {
                break;
            }
        }
        None
    }
    /// Test/telemetry: number of bounded signature positions retained.
    #[allow(dead_code)]
    pub fn candidate_count(&self) -> usize {
        self.entries.len()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn image(n: usize, jpeg: bool, mut seed: u64) -> Vec<u8> {
        let mut d = (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect::<Vec<_>>();
        if jpeg {
            d[..3].copy_from_slice(&[0xff, 0xd8, 0xff])
        } else {
            d[..8].copy_from_slice(&PNG)
        }
        d
    }
    #[test]
    fn exact_jpeg_png_nearest() {
        let j = image(4096, true, 61);
        let p = image(6144, false, 71);
        let mut h = vec![23; 17];
        h.extend(&j);
        h.extend(&p);
        let pos = h.len();
        h.extend(&j);
        h.extend_from_slice(&[0; 19]);
        let ix = TexIndex::new(&h);
        assert_eq!(ix.find(&j), Some(h.len() - pos));
        assert_eq!(ix.find(&p), Some(h.len() - 17 - j.len()));
        let mut bad = p.clone();
        bad[1001] ^= 1;
        assert!(ix.find(&bad).is_none());
        assert!(ix.find(&p[..1000]).is_none());
    }
    #[test]
    fn incomplete_and_overlap() {
        let d = image(8192, true, 81);
        let mut h = vec![0; 100];
        h.extend_from_slice(&d[..d.len() - 1]);
        let ix = TexIndex::new(&h);
        assert!(ix.find(&d).is_none());
        let mut h2 = vec![0; 9];
        h2.extend(&d);
        assert_eq!(TexIndex::new(&h2).find(&d), Some(d.len()));
        assert!(TexIndex::new(&[0xff, 0xd8, 0xff]).find(&d).is_none());
        assert!(TexIndex::new(&h2).find(&[0; 2048]).is_none());
    }
    #[test]
    fn bounded_malformed() {
        // Header-looking garbage is only a candidate, not proof of an image.
        let mut h = vec![0; 2 << 20];
        for p in (0..h.len() - 3).step_by(4) {
            h[p..p + 3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        }
        let ix = TexIndex::new(&h);
        assert!(ix.candidate_count() <= MAX_POSITIONS);
        let d = image(4096, true, 91);
        assert!(ix.find(&d).is_none());
        for n in [0, 1, 2, 3, 7, 8, 1023, 1024] {
            let d = vec![0; n];
            assert!(TexIndex::new(&d).find(&d).is_none());
        }
    }
    #[test]
    fn different_middle_same_anchors() {
        let d = image(5000, false, 44);
        let mut bad = d.clone();
        bad[1500] ^= 1;
        let mut h = vec![0; 33];
        h.extend(&d);
        h.extend(&bad);
        assert_eq!(TexIndex::new(&h).find(&d), Some(d.len() + bad.len()));
    }
}
