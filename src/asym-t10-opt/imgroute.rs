/* Asym22 bounded compressed-image candidate gate. No codec invocation,
no wire changes. Heuristic decision, not a compressed-size proof. */
const CAP: usize = 16 << 20;
const HISTORY_CAP: usize = 64 << 20;
const MIN: usize = 32768;
const PNG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Fast,
    Compare,
}
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct Features {
    pub kind: Kind,
    pub n: usize,
    pub coded: usize,
    pub metadata: usize,
    pub scans: usize,
    pub entropy: f64,
    pub fast_ratio: f64,
}
#[inline]
fn be16(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
#[inline]
fn be32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
#[inline]
fn next_ff(d: &[u8], mut p: usize) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        let target = unsafe { _mm_set1_epi8(-1) };
        while p + 16 <= d.len() {
            let mask = unsafe {
                let v = _mm_loadu_si128(d.as_ptr().add(p) as *const __m128i);
                _mm_movemask_epi8(_mm_cmpeq_epi8(v, target)) as u32
            };
            if mask != 0 {
                return p + mask.trailing_zeros() as usize;
            }
            p += 16;
        }
    }
    while p < d.len() && d[p] != 255 {
        p += 1
    }
    p
}
fn jpeg(d: &[u8]) -> Option<(usize, usize, usize)> {
    if !d.starts_with(&[255, 216, 255]) {
        return None;
    }
    let (mut p, mut coded, mut metadata, mut scans, mut segments) =
        (2usize, 0usize, 0usize, 0usize, 0usize);
    let mut sof = false;
    while p < d.len() {
        let begin = p;
        if d[p] != 255 {
            return None;
        }
        while d.get(p) == Some(&255) {
            p += 1
        }
        let m = *d.get(p)?;
        p += 1;
        segments += 1;
        if segments > 4096 {
            return None;
        }
        if m == 217 {
            if scans == 0 || !sof || d.len() - p > 3 || d[p..].iter().any(|&x| x != 0) {
                return None;
            }
            return Some((coded, metadata, scans));
        }
        if m == 0 || m == 216 || m == 1 || (208..=215).contains(&m) {
            return None;
        }
        let len = be16(d, p)?;
        if len < 2 {
            return None;
        }
        let end = p.checked_add(len)?;
        if end > d.len() {
            return None;
        }
        if (224..=239).contains(&m) || m == 254 {
            metadata = metadata.checked_add(end - begin)?;
        }
        if matches!(
            m,
            192 | 193 | 194 | 195 | 197 | 198 | 199 | 201 | 202 | 203 | 205 | 206 | 207
        ) {
            sof = true
        }
        p = end;
        if m == 218 {
            scans += 1;
            if scans > 64 {
                return None;
            }
            let start = p;
            loop {
                let ff = next_ff(d, p);
                if ff >= d.len() {
                    return None;
                }
                let mut q = ff + 1;
                while d.get(q) == Some(&255) {
                    q += 1
                }
                let c = *d.get(q)?;
                if c == 0 || (208..=215).contains(&c) {
                    p = q + 1;
                    continue;
                }
                coded = coded.checked_add(ff - start)?;
                p = ff;
                break;
            }
        }
    }
    None
}
fn png(d: &[u8]) -> Option<(usize, usize, usize)> {
    if !d.starts_with(PNG) {
        return None;
    }
    let (mut p, mut coded, mut metadata, mut chunks, mut idat) =
        (8usize, 0usize, 0usize, 0usize, 0usize);
    while p < d.len() {
        let len = be32(d, p)?;
        let typ = d.get(p + 4..p + 8)?;
        let end = p.checked_add(12)?.checked_add(len)?;
        if end > d.len() {
            return None;
        }
        chunks += 1;
        if chunks > 1_000_000 {
            return None;
        }
        if chunks == 1 && (typ != b"IHDR" || len != 13) {
            return None;
        }
        if typ == b"IDAT" {
            coded = coded.checked_add(len)?;
            idat += 1
        } else if typ == b"IEND" {
            if len != 0 || idat == 0 || end != d.len() {
                return None;
            }
            return Some((coded, metadata, idat));
        } else if typ != b"IHDR" {
            metadata = metadata.checked_add(len)?
        }
        p = end;
    }
    None
}
/// Deterministic dispersed 16KiB sample; no random state.
pub fn sample(d: &[u8]) -> Vec<u8> {
    let w = 2048.min(d.len());
    let count = 8.min(d.len() / w.max(1));
    if count <= 1 {
        return d.to_vec();
    }
    let mut out = Vec::with_capacity(w * count);
    for i in 0..count {
        let p = (d.len() - w) * i / (count - 1);
        out.extend_from_slice(&d[p..p + w]);
    }
    out
}
fn entropy(s: &[u8]) -> f64 {
    if s.is_empty() {
        return 0.;
    }
    let mut h = [0u32; 256];
    for &b in s {
        h[b as usize] += 1
    }
    let n = s.len() as f64;
    h.iter()
        .filter(|&&v| v > 0)
        .map(|&v| {
            let p = v as f64 / n;
            -p * p.log2()
        })
        .sum()
}
pub fn features(d: &[u8], fast_len: usize) -> Option<Features> {
    if d.len() < MIN || d.len() > CAP || fast_len > d.len() {
        return None;
    }
    let (kind, (coded, metadata, scans)) = if d.starts_with(&[255, 216, 255]) {
        (Kind::Jpeg, jpeg(d)?)
    } else if d.starts_with(PNG) {
        (Kind::Png, png(d)?)
    } else {
        return None;
    };
    Some(Features {
        kind,
        n: d.len(),
        coded,
        metadata,
        scans,
        entropy: entropy(&sample(d)),
        fast_ratio: fast_len as f64 / d.len() as f64,
    })
}
/// One history pass for distinctive data anchors, even if their relative
/// offsets shifted. Exact equality of any 16-byte anchor is only a warning,
/// not a reference. Conservative true on excessive candidate density.
pub fn history_hint(d: &[u8], h: &[u8]) -> bool {
    if d.len() < MIN || h.len() < 16 {
        return false;
    }
    let h = &h[h.len().saturating_sub(HISTORY_CAP)..];
    let off = [d.len() / 4, d.len() / 2, d.len() * 3 / 4];
    let a: [&[u8]; 3] = std::array::from_fn(|i| &d[off[i]..off[i] + 16]);
    let mut checked = 0usize;
    let mut p = 0usize;
    let end = h.len() - 15;
    #[inline]
    fn check(h: &[u8], p: usize, a: &[&[u8]; 3], checked: &mut usize) -> bool {
        *checked += 1;
        if *checked > 1_000_000 {
            return true;
        }
        let v = &h[p..p + 16];
        a.iter().any(|x| v[0] == x[0] && v == *x)
    }
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        let x = unsafe { _mm_set1_epi8(a[0][0] as i8) };
        let y = unsafe { _mm_set1_epi8(a[1][0] as i8) };
        let z = unsafe { _mm_set1_epi8(a[2][0] as i8) };
        while p + 16 <= end {
            let mut mask = unsafe {
                let v = _mm_loadu_si128(h.as_ptr().add(p) as *const __m128i);
                _mm_movemask_epi8(_mm_or_si128(
                    _mm_or_si128(_mm_cmpeq_epi8(v, x), _mm_cmpeq_epi8(v, y)),
                    _mm_cmpeq_epi8(v, z),
                )) as u32
            };
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if check(h, p + bit, &a, &mut checked) {
                    return true;
                }
            }
            p += 16;
        }
    }
    while p < end {
        if (h[p] == a[0][0] || h[p] == a[1][0] || h[p] == a[2][0]) && check(h, p, &a, &mut checked)
        {
            return true;
        }
        p += 1
    }
    false
}
/// Fast decision before costly native/direct/match. Policy1 stricter,
/// policy2 faster. Unknown/malformed/low entropy/metadata and repeat
/// evidence default Compare. Caller owns full actual Ultra candidate.
pub fn precheck(f: &Features, policy: u8) -> bool {
    if !(1..=2).contains(&policy) || f.n > if policy == 1 { 256 << 10 } else { 512 << 10 } {
        return false;
    }
    let n = f.n as f64;
    let coded = f.coded as f64 / n;
    let m = f.metadata as f64 / n;
    if policy == 1 {
        coded >= 0.985 && m <= 0.01 && f.entropy >= 7.85 && f.fast_ratio >= 0.992
    } else {
        coded >= 0.96 && m <= 0.025 && f.entropy >= 7.70 && f.fast_ratio >= 0.975
    }
}
pub fn recommend(d: &[u8], h: &[u8], fast_len: usize, policy: u8) -> Choice {
    if !(1..=2).contains(&policy) || d.len() > if policy == 1 { 256 << 10 } else { 512 << 10 } {
        return Choice::Compare;
    }
    let Some(f) = features(d, fast_len) else {
        return Choice::Compare;
    };
    if precheck(&f, policy) && !history_hint(d, h) {
        Choice::Fast
    } else {
        Choice::Compare
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid() {
        for x in [
            vec![],
            vec![0; 65536],
            [vec![255, 216, 255], vec![0; 65536]].concat(),
        ] {
            assert_eq!(recommend(&x, &[], x.len(), 2), Choice::Compare)
        }
    }
    #[test]
    fn history_anchor() {
        let mut d = vec![0; 65536];
        let mut s = 91u64;
        for v in &mut d {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            *v = s as u8
        }
        let mut h = vec![1; 1000];
        h.extend(&d);
        assert!(history_hint(&d, &h));
        assert!(!history_hint(&d, &vec![1; 1 << 20]));
    }
}
#[cfg(test)]
mod format_tests {
    use super::*;
    fn random_body(n: usize) -> Vec<u8> {
        let mut x = 61u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % 255) as u8
            })
            .collect()
    }
    fn fake_jpeg(n: usize) -> Vec<u8> {
        let mut d = vec![255, 216, 255, 192, 0, 4, 0, 0, 255, 218, 0, 4, 0, 0];
        d.extend(random_body(n));
        d.extend_from_slice(&[255, 217]);
        d
    }
    fn chunk(d: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        d.extend_from_slice(&(data.len() as u32).to_be_bytes());
        d.extend_from_slice(name);
        d.extend_from_slice(data);
        d.extend_from_slice(&[0; 4]);
    }
    fn fake_png(n: usize) -> Vec<u8> {
        let mut d = PNG.to_vec();
        chunk(&mut d, b"IHDR", &[0; 13]);
        chunk(&mut d, b"IDAT", &random_body(n));
        chunk(&mut d, b"IEND", &[]);
        d
    }
    #[test]
    fn formats_and_caps() {
        for d in [fake_jpeg(64 << 10), fake_png(64 << 10)] {
            let f = features(&d, d.len()).unwrap();
            assert!(f.coded > 60 << 10);
            assert_eq!(recommend(&d, &[], d.len(), 1), Choice::Fast);
            assert_eq!(recommend(&d, &d, d.len(), 1), Choice::Compare);
            let mut bad = d.clone();
            bad.pop();
            assert_eq!(recommend(&bad, &[], bad.len(), 2), Choice::Compare);
        }
        let d = fake_jpeg(300 << 10);
        assert_eq!(recommend(&d, &[], d.len(), 1), Choice::Compare);
        assert_eq!(recommend(&d, &[], d.len(), 2), Choice::Fast);
        let d = fake_jpeg(600 << 10);
        assert_eq!(recommend(&d, &[], d.len(), 2), Choice::Compare);
    }
}
