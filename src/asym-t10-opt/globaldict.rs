//! Independent bounded archive-level PE chunk dictionary training.
//! Every selected anchor is byte-verified across distinct transformed groups.
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
#[derive(Default)]
struct MixedKey(u64);
impl Hasher for MixedKey {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
    fn write(&mut self, b: &[u8]) {
        let mut k = 0x9e3779b97f4a7c15;
        for &v in b {
            k = mix(k ^ v as u64)
        }
        self.0 = k;
    }
}
type MixedMap<V> = HashMap<u64, V, BuildHasherDefault<MixedKey>>;

const SAMPLE_MASK: u64 = 255;
const MAX_CANDIDATES: usize = 350_000;
const ANCHOR: usize = 64;
const LEFT: usize = 128;
const RIGHT: usize = 384;
pub const MAX_DICT: usize = 8 << 20;
#[inline]
fn word(d: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(d[i..i + 8].try_into().unwrap())
}
#[inline]
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
#[inline]
fn key(d: &[u8], p: usize) -> u64 {
    let mut x = 0x9e3779b97f4a7c15u64;
    for i in 0..8 {
        x = mix(x ^ word(d, p + i * 8));
    }
    x
}
#[derive(Clone, Copy, Debug)]
struct Chunk {
    g: usize,
    p: usize,
    left: usize,
    right: usize,
    seen: u64,
}
impl Chunk {
    fn length(&self) -> usize {
        self.left + self.right
    }
    fn offset(&self) -> usize {
        self.p - self.left
    }
    fn score(&self) -> usize {
        self.length() * (self.seen.count_ones() as usize - 1)
    }
}
pub fn train(groups: &[&[u8]], cap: usize) -> (Vec<u8>, Vec<usize>) {
    let mut coverage = vec![0; groups.len()];
    if groups.len() < 2
        || groups.len() > 64
        || cap < 16384
        || cap > MAX_DICT
        || groups
            .iter()
            .try_fold(0usize, |a, b| a.checked_add(b.len()))
            .is_none_or(|n| n > 256 << 20)
    {
        return (Vec::new(), coverage);
    }
    let mut map = HashMap::<u64, Chunk>::with_capacity(65536);
    for (g, &d) in groups.iter().enumerate() {
        if d.len() < ANCHOR {
            continue;
        }
        let bit = 1u64 << g;
        for p in 0..=d.len() - ANCHOR {
            let a = word(d, p);
            if a == 0 || a == u64::MAX || mix(a) & SAMPLE_MASK != 0 {
                continue;
            }
            // Avoid dominating zero/constant-word padding, already locally cheap.
            if a == word(d, p + 8) && a == word(d, p + 16) && a == word(d, p + 24) {
                continue;
            }
            let k = key(d, p);
            if let Some(c) = map.get_mut(&k) {
                if c.seen & bit != 0 {
                    continue;
                }
                let old = groups[c.g];
                if old[c.p..c.p + ANCHOR] != d[p..p + ANCHOR] {
                    continue;
                }
                let maxleft = c.left.min(p).min(c.p);
                let mut l = 0;
                while l < maxleft && old[c.p - l - 1] == d[p - l - 1] {
                    l += 1
                }
                let maxright = c.right.min(d.len() - p).min(old.len() - c.p);
                let mut r = ANCHOR;
                while r < maxright && old[c.p + r] == d[p + r] {
                    r += 1
                }
                c.left = l;
                c.right = r;
                c.seen |= bit;
            } else if map.len() < MAX_CANDIDATES {
                map.insert(
                    k,
                    Chunk {
                        g,
                        p,
                        left: LEFT.min(p),
                        right: RIGHT.min(d.len() - p),
                        seen: bit,
                    },
                );
            }
        }
    }
    let mut choices: Vec<_> = map
        .into_values()
        .filter(|c| c.seen.count_ones() >= 2 && c.length() >= 96)
        .collect();
    // Hashmap iteration order must not affect selected bytes or archive SHA.
    choices.sort_unstable_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then(b.length().cmp(&a.length()))
            .then(a.g.cmp(&b.g))
            .then(a.p.cmp(&b.p))
    });
    let mut ranges: Vec<BTreeMap<usize, usize>> =
        (0..groups.len()).map(|_| BTreeMap::new()).collect();
    let mut selected = Vec::new();
    let mut used = 0;
    for c in choices {
        let start = c.offset();
        let end = start + c.length();
        if c.length() > cap - used {
            continue;
        }
        let ranges = &mut ranges[c.g];
        if ranges
            .range(..=start)
            .next_back()
            .is_some_and(|(_, e)| *e > start)
            || ranges.range(start..end).next().is_some()
        {
            continue;
        }
        ranges.insert(start, end);
        used += c.length();
        for (g, n) in coverage.iter_mut().enumerate() {
            if c.seen & (1u64 << g) != 0 {
                *n += c.length()
            }
        }
        selected.push(c);
        if cap - used < 96 {
            break;
        }
    }
    if used < 16384 {
        return (Vec::new(), vec![0; groups.len()]);
    }
    selected.sort_unstable_by_key(|c| (c.g, c.offset()));
    let mut out = Vec::with_capacity(used);
    for c in selected {
        out.extend_from_slice(&groups[c.g][c.offset()..c.offset() + c.length()])
    }
    (out, coverage)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deterministic_and_bounded() {
        let mut x = 55u32;
        let seed: Vec<_> = (0..350000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let mut a = vec![1; 123];
        a.extend(&seed);
        let mut b = vec![5; 57];
        b.extend(&seed);
        let mut c = vec![13; 221];
        c.extend(&seed);
        let groups = [a.as_slice(), b.as_slice(), c.as_slice()];
        let (d, c) = train(&groups, 65536);
        assert!(d.len() >= 60000 && d.len() <= 65536);
        assert!(c.iter().all(|&n| n == d.len()));
        assert_eq!(train(&groups, 65536), (d, c));
        assert!(train(&groups[..1], 65536).0.is_empty());
        assert!(train(&groups, MAX_DICT + 1).0.is_empty());
    }
    #[test]
    fn independent_noise() {
        let a = vec![0; 1000000];
        let b = vec![0; 1000000];
        assert!(train(&[&a, &b], 65536).0.is_empty());
    }
}
// Dense training only retains anchors likely repeated across *different*
// groups. Two 2MiB Bloom filters avoid filling the 350k exact map with
// one-off anchors from the first group. Second pass verifies 64B + exact
// extension, so Bloom false positives and hash collisions cannot alter data.
const BLOOM_BITS: usize = 1 << 24;
const BLOOM_MASK: usize = BLOOM_BITS - 1;
struct Bloom(Vec<u64>);
impl Bloom {
    fn new() -> Self {
        Self(vec![0; BLOOM_BITS / 64])
    }
    #[inline]
    fn pos(k: u64) -> [usize; 3] {
        [
            k as usize & BLOOM_MASK,
            (k >> 24) as usize & BLOOM_MASK,
            mix(k) as usize & BLOOM_MASK,
        ]
    }
    #[inline]
    fn has(&self, k: u64) -> bool {
        Self::pos(k)
            .iter()
            .all(|&i| self.0[i >> 6] & (1u64 << (i & 63)) != 0)
    }
    #[inline]
    fn put(&mut self, k: u64) {
        for i in Self::pos(k) {
            self.0[i >> 6] |= 1u64 << (i & 63)
        }
    }
    fn merge(&mut self, other: &mut Self) {
        for (a, b) in self.0.iter_mut().zip(&mut other.0) {
            *a |= *b;
            *b = 0
        }
    }
}
#[inline]
fn sampled(d: &[u8], p: usize, mask: u64) -> bool {
    let a = word(d, p);
    a != 0
        && a != u64::MAX
        && mix(a) & mask == 0
        && !(a == word(d, p + 8) && a == word(d, p + 16) && a == word(d, p + 24))
}
#[inline]
fn forward(a: &[u8], b: &[u8], max: usize) -> usize {
    let mut i = 0;
    while i + 8 <= max && word(a, i) == word(b, i) {
        i += 8
    }
    while i < max && a[i] == b[i] {
        i += 1
    }
    i
}
#[inline]
fn backward(a: &[u8], ap: usize, b: &[u8], bp: usize, max: usize) -> usize {
    let mut i = 0;
    while i + 8 <= max && word(a, ap - i - 8) == word(b, bp - i - 8) {
        i += 8
    }
    while i < max && a[ap - i - 1] == b[bp - i - 1] {
        i += 1
    }
    i
}
#[derive(Clone, Copy)]
struct Dense {
    chunk: Chunk,
    checked: u64,
}
#[derive(Clone, Copy)]
struct Span {
    g: usize,
    start: usize,
    len: usize,
    seen: u64,
}
impl Span {
    fn end(&self) -> usize {
        self.start + self.len
    }
}
pub fn train_dense(
    groups: &[&[u8]],
    cap: usize,
    density: usize,
    max_span: usize,
) -> (Vec<u8>, Vec<usize>) {
    let mut coverage = vec![0; groups.len()];
    if groups.len() < 2
        || groups.len() > 64
        || cap < 16384
        || cap > MAX_DICT
        || !matches!(density, 32 | 64)
        || !matches!(max_span, 512 | 1024 | 2048)
        || groups
            .iter()
            .try_fold(0usize, |a, b| a.checked_add(b.len()))
            .is_none_or(|n| n > 256 << 20)
    {
        return (Vec::new(), coverage);
    }
    let mask = density as u64 - 1;
    let left = max_span / 4;
    let right = max_span - left;
    let mut past = Bloom::new();
    let mut curr = Bloom::new();
    let mut map = HashMap::<u64, Dense>::with_capacity(65536);
    for (g, &d) in groups.iter().enumerate() {
        if d.len() < ANCHOR {
            continue;
        }
        let bit = 1u64 << g;
        for p in 0..=d.len() - ANCHOR {
            if !sampled(d, p, mask) {
                continue;
            }
            let k = key(d, p);
            if map.len() < MAX_CANDIDATES && past.has(k) {
                map.entry(k).or_insert(Dense {
                    chunk: Chunk {
                        g,
                        p,
                        left: left.min(p),
                        right: right.min(d.len() - p),
                        seen: bit,
                    },
                    checked: bit,
                });
            }
            curr.put(k);
        }
        past.merge(&mut curr);
    }
    drop(past);
    drop(curr);
    let candidate_count = map.len();
    for (g, &d) in groups.iter().enumerate() {
        if d.len() < ANCHOR {
            continue;
        }
        let bit = 1u64 << g;
        for p in 0..=d.len() - ANCHOR {
            if !sampled(d, p, mask) {
                continue;
            }
            let k = key(d, p);
            let Some(c) = map.get_mut(&k) else { continue };
            if c.checked & bit != 0 {
                continue;
            }
            let old = groups[c.chunk.g];
            if old[c.chunk.p..c.chunk.p + ANCHOR] != d[p..p + ANCHOR] {
                continue;
            }
            let ch = &mut c.chunk;
            let l = backward(old, ch.p, d, p, ch.left.min(p).min(ch.p));
            let maxr = ch.right.min(d.len() - p).min(old.len() - ch.p);
            let r = ANCHOR + forward(&old[ch.p + ANCHOR..], &d[p + ANCHOR..], maxr - ANCHOR);
            c.checked |= bit;
            // Preserve a valuable long shared span rather than shortening it for
            // a third group when the added coverage does not pay the lost length.
            if l + r >= 96 && (l + r) * ch.seen.count_ones() as usize >= ch.score() {
                ch.left = l;
                ch.right = r;
                ch.seen |= bit;
                if g < ch.g {
                    ch.g = g;
                    ch.p = p
                }
            }
        }
    }
    let mut choices: Vec<_> = map
        .into_values()
        .map(|x| x.chunk)
        .filter(|c| c.seen.count_ones() >= 2 && c.length() >= 96)
        .collect();
    if std::env::var("ASYM_XG_TRACE").ok().as_deref() == Some("1") {
        eprintln!(
            "ASXG_DICT dense density={} span={} candidates={} verified={}",
            density,
            max_span,
            candidate_count,
            choices.len()
        )
    }
    choices.sort_unstable_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then(b.length().cmp(&a.length()))
            .then(a.g.cmp(&b.g))
            .then(a.p.cmp(&b.p))
    });
    let mut ranges: Vec<BTreeMap<usize, usize>> =
        (0..groups.len()).map(|_| BTreeMap::new()).collect();
    let mut selected: Vec<Span> = Vec::new();
    let mut used = 0;
    for ch in choices {
        let a = ch.offset();
        let b = a + ch.length();
        let m = &mut ranges[ch.g];
        let mut pos = a;
        let mut best = (a, 0usize);
        if let Some((_, &end)) = m.range(..=a).next_back() {
            pos = pos.max(end).min(b)
        }
        for (&start, &end) in m.range(a..b) {
            if start > pos && start - pos > best.1 {
                best = (pos, start - pos)
            }
            pos = pos.max(end).min(b)
        }
        if b - pos > best.1 {
            best = (pos, b - pos)
        }
        let n = best.1.min(cap - used);
        if n < 96 {
            continue;
        };
        let z = Span {
            g: ch.g,
            start: best.0,
            len: n,
            seen: ch.seen,
        };
        m.insert(z.start, z.end());
        used += n;
        for (g, c) in coverage.iter_mut().enumerate() {
            if z.seen & (1u64 << g) != 0 {
                *c += n
            }
        }
        selected.push(z);
        if cap - used < 96 {
            break;
        }
    }
    if used < 16384 {
        return (Vec::new(), vec![0; groups.len()]);
    }
    selected.sort_unstable_by_key(|x| (x.g, x.start));
    let mut out = Vec::with_capacity(used);
    for z in selected {
        out.extend_from_slice(&groups[z.g][z.start..z.end()])
    }
    (out, coverage)
}
#[cfg(test)]
mod dense_tests {
    use super::*;
    #[test]
    fn dense_exact_deterministic() {
        let mut x = 839u32;
        let seed: Vec<_> = (0..350000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let a = [vec![1; 77], seed.clone()].concat();
        let b = [vec![2; 19], seed.clone()].concat();
        let c = [vec![3; 125], seed].concat();
        let groups = [a.as_slice(), b.as_slice(), c.as_slice()];
        for den in [32, 64] {
            for span in [512, 1024, 2048] {
                let (d, c) = train_dense(&groups, 65536, den, span);
                assert!(d.len() >= 65000 && d.len() <= 65536);
                assert!(c.iter().all(|&n| n == d.len()));
                assert_eq!(train_dense(&groups, 65536, den, span), (d, c));
            }
        }
    }
    #[test]
    fn dense_ignores_padding() {
        let a = vec![0; 500000];
        let b = vec![0; 500000];
        assert!(train_dense(&[&a, &b], 65536, 32, 2048).0.is_empty());
    }
}

// One-pass content sampling: retain the first verified candidate, extend
// as soon as another group contains it, no Bloom pass or second full scan.
#[allow(dead_code)]
pub fn train_onepass(
    groups: &[&[u8]],
    cap: usize,
    density: usize,
    max_span: usize,
) -> (Vec<u8>, Vec<usize>) {
    train_onepass_fast(groups, cap, density, max_span, 1)
}
pub fn train_onepass_fast(
    groups: &[&[u8]],
    cap: usize,
    density: usize,
    max_span: usize,
    workers: usize,
) -> (Vec<u8>, Vec<usize>) {
    if std::env::var_os("ASYM_T5_SORTED").is_some() {
        return train_sorted(groups, cap, density, max_span, workers);
    }
    let anchor = std::env::var("ASYM_XG_ANCHOR")
        .ok()
        .and_then(|x| x.parse::<usize>().ok())
        .filter(|&x| matches!(x, 16 | 32 | 48))
        .unwrap_or(ANCHOR);
    let min_len = if anchor == 64 { 96 } else { anchor + 16 };
    let key_local = |d: &[u8], p: usize| {
        let mut x = 0x9e3779b97f4a7c15u64;
        for i in 0..anchor / 8 {
            x = mix(x ^ word(d, p + i * 8));
        }
        x
    };
    let mut coverage = vec![0; groups.len()];
    if groups.len() < 2
        || groups.len() > 64
        || cap < 16384
        || cap > MAX_DICT
        || !matches!(density, 32 | 64 | 128)
        || !matches!(max_span, 512 | 1024 | 2048)
        || groups
            .iter()
            .try_fold(0usize, |a, b| a.checked_add(b.len()))
            .is_none_or(|n| n > 256 << 20)
    {
        return (Vec::new(), coverage);
    }
    let mask = density as u64 - 1;
    let left = max_span / 4;
    let right = max_span - left;
    let estimated =
        (groups.iter().map(|g| g.len()).sum::<usize>() / density).clamp(65536, 1_100_000);
    let mut map =
        MixedMap::<Chunk>::with_capacity_and_hasher(estimated, BuildHasherDefault::default());
    const LIMIT: usize = 1_100_000;
    for (g, &d) in groups.iter().enumerate() {
        if d.len() < anchor.max(32) {
            continue;
        }
        let bit = 1u64 << g;
        let mut visit = |p: usize, k: u64| {
            if let Some(ch) = map.get_mut(&k) {
                if ch.seen & bit != 0 {
                    return;
                }
                let old = groups[ch.g];
                if old[ch.p..ch.p + anchor] != d[p..p + anchor] {
                    return;
                }
                let l = backward(old, ch.p, d, p, ch.left.min(p).min(ch.p));
                let rmax = ch.right.min(d.len() - p).min(old.len() - ch.p);
                let r = anchor + forward(&old[ch.p + anchor..], &d[p + anchor..], rmax - anchor);
                if l + r >= min_len && (l + r) * ch.seen.count_ones() as usize >= ch.score() {
                    ch.left = l;
                    ch.right = r;
                    ch.seen |= bit;
                }
            } else if map.len() < LIMIT {
                map.insert(
                    k,
                    Chunk {
                        g,
                        p,
                        left: left.min(p),
                        right: right.min(d.len() - p),
                        seen: bit,
                    },
                );
            }
        };
        // Keep insertion and candidate-limit order byte-exact, parallelize only independent sampling.
        let end = d.len().saturating_sub(anchor.max(32)) + 1;
        let nworker = workers.clamp(1, 4);
        if nworker == 1 || end < 1 << 20 {
            for p in 0..end {
                if sampled(d, p, mask) {
                    visit(p, key_local(d, p));
                }
            }
        } else {
            const CHUNK: usize = 1 << 20;
            for base in (0..end).step_by(CHUNK * nworker) {
                std::thread::scope(|scope| {
                    let mut tasks = Vec::new();
                    for w in 0..nworker {
                        let lo = base + w * CHUNK;
                        let hi = (lo + CHUNK).min(end);
                        if lo >= hi {
                            break;
                        }
                        tasks.push(scope.spawn(move || {
                            let mut out = Vec::with_capacity((hi - lo) / density + 1);
                            for p in lo..hi {
                                if sampled(d, p, mask) {
                                    out.push((p, key_local(d, p)));
                                }
                            }
                            out
                        }));
                    }
                    for task in tasks {
                        for (p, k) in task.join().expect("dictionary worker") {
                            visit(p, k);
                        }
                    }
                });
            }
        }
    }
    let mut choices: Vec<_> = map
        .into_values()
        .filter(|c| c.seen.count_ones() >= 2 && c.length() >= min_len)
        .collect();
    choices.sort_unstable_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then(b.length().cmp(&a.length()))
            .then(a.g.cmp(&b.g))
            .then(a.p.cmp(&b.p))
    });
    let mut ranges: Vec<BTreeMap<usize, usize>> =
        (0..groups.len()).map(|_| BTreeMap::new()).collect();
    let mut selected: Vec<Span> = Vec::new();
    let mut used = 0;
    for ch in choices {
        let a = ch.offset();
        let b = a + ch.length();
        let m = &mut ranges[ch.g];
        let mut pos = a;
        let mut best = (a, 0usize);
        if let Some((_, &end)) = m.range(..=a).next_back() {
            pos = pos.max(end).min(b)
        }
        for (&start, &end) in m.range(a..b) {
            if start > pos && start - pos > best.1 {
                best = (pos, start - pos)
            }
            pos = pos.max(end).min(b)
        }
        if b - pos > best.1 {
            best = (pos, b - pos)
        }
        let n = best.1.min(cap - used);
        if n < min_len {
            continue;
        }
        let z = Span {
            g: ch.g,
            start: best.0,
            len: n,
            seen: ch.seen,
        };
        m.insert(z.start, z.end());
        used += n;
        for (g, c) in coverage.iter_mut().enumerate() {
            if z.seen & (1u64 << g) != 0 {
                *c += n
            }
        }
        selected.push(z);
        if cap - used < min_len {
            break;
        }
    }
    if used < 16384 {
        return (Vec::new(), vec![0; groups.len()]);
    }
    selected.sort_unstable_by_key(|x| (x.g, x.start));
    let mut out = Vec::with_capacity(used);
    for z in selected {
        out.extend_from_slice(&groups[z.g][z.start..z.end()])
    }
    (out, coverage)
}

// A bounded global fingerprint census before exact extension. Unlike
// the one-pass map, no early-group capacity bias drops late-group matches.
pub fn train_sorted(
    groups: &[&[u8]],
    cap: usize,
    density: usize,
    max_span: usize,
    workers: usize,
) -> (Vec<u8>, Vec<usize>) {
    let mut coverage = vec![0; groups.len()];
    if groups.len() < 2
        || groups.len() > 64
        || cap < 16384
        || cap > MAX_DICT
        || !matches!(density, 32 | 64 | 128)
        || !matches!(max_span, 512 | 1024 | 2048)
        || groups
            .iter()
            .try_fold(0usize, |a, b| a.checked_add(b.len()))
            .is_none_or(|n| n > 256 << 20)
    {
        return (Vec::new(), coverage);
    }
    let anchor = std::env::var("ASYM_XG_ANCHOR")
        .ok()
        .and_then(|x| x.parse::<usize>().ok())
        .filter(|&x| matches!(x, 16 | 32 | 48))
        .unwrap_or(64);
    let min_len = anchor + 16;
    let mask = density as u64 - 1;
    let jobs = workers.clamp(1, 4);
    let limit = 3_000_000usize;
    // At most 3M retained anchors, independent of adversarial input.
    let anchors = std::thread::scope(|sc| {
        let mut tasks = Vec::new();
        for w in 0..jobs {
            tasks.push(sc.spawn(move || {
                let mut a = Vec::<(u64, u8, u32)>::new();
                for (g, d) in groups.iter().enumerate() {
                    let end = d.len().saturating_sub(anchor.max(32)) + 1;
                    if d.len() < anchor.max(32) {
                        continue;
                    }
                    let lo = end * w / jobs;
                    let hi = end * (w + 1) / jobs;
                    for p in lo..hi {
                        if sampled(d, p, mask) {
                            if a.len() >= limit / jobs {
                                return None;
                            }
                            let mut x = 0x9e3779b97f4a7c15u64;
                            for k in 0..anchor / 8 {
                                x = mix(x ^ word(d, p + k * 8));
                            }
                            a.push((x, g as u8, p as u32));
                        }
                    }
                }
                Some(a)
            }));
        }
        let mut all = Vec::new();
        for t in tasks {
            all.extend(t.join().ok()??)
        }
        Some(all)
    });
    let Some(mut a) = anchors else {
        return (Vec::new(), coverage);
    };
    a.sort_unstable();
    let mut i = 0usize;
    let mut choices = Vec::<Chunk>::new();
    while i < a.len() {
        let j = i + 1 + a[i + 1..].partition_point(|z| z.0 == a[i].0);
        if a[i].1 == a[j - 1].1 {
            i = j;
            continue;
        }
        let g = a[i].1 as usize;
        let x = groups[g];
        let source_count = a[i..j].partition_point(|z| z.1 == a[i].1).min(2);
        let mut winner: Option<Chunk> = None;
        for src in &a[i..i + source_count] {
            let p = src.2 as usize;
            let mut ch = Chunk {
                g,
                p,
                left: (max_span / 4).min(p),
                right: (max_span * 3 / 4).min(x.len() - p),
                seen: 1u64 << g,
            };
            let mut k = i + a[i..j].partition_point(|z| z.1 == a[i].1);
            while k < j {
                let k1 = k + a[k..j].partition_point(|z| z.1 == a[k].1);
                let gg = a[k].1 as usize;
                let y = groups[gg];
                let mut best = (0usize, 0usize);
                for z in &a[k..k1.min(k + 2)] {
                    let q = z.2 as usize;
                    if x[p..p + anchor] != y[q..q + anchor] {
                        continue;
                    }
                    let l = backward(x, p, y, q, ch.left.min(q).min(p));
                    let rmax = ch.right.min(y.len() - q).min(x.len() - p);
                    let rr = anchor + forward(&x[p + anchor..], &y[q + anchor..], rmax - anchor);
                    if l + rr > best.0 + best.1 {
                        best = (l, rr)
                    }
                }
                if best.0 + best.1 >= min_len
                    && (best.0 + best.1) * ch.seen.count_ones() as usize >= ch.score()
                {
                    ch.left = best.0;
                    ch.right = best.1;
                    ch.seen |= 1u64 << gg
                }
                k = k1;
            }
            if ch.seen.count_ones() >= 2 && winner.as_ref().is_none_or(|w| ch.score() > w.score()) {
                winner = Some(ch)
            }
        }
        if let Some(ch) = winner {
            choices.push(ch)
        }
        i = j;
    }
    choices.sort_unstable_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then(b.length().cmp(&a.length()))
            .then(a.g.cmp(&b.g))
            .then(a.p.cmp(&b.p))
    });
    let mut ranges: Vec<BTreeMap<usize, usize>> =
        (0..groups.len()).map(|_| BTreeMap::new()).collect();
    let mut selected: Vec<Span> = Vec::new();
    let mut used = 0;
    for ch in choices {
        let a = ch.offset();
        let b = a + ch.length();
        let m = &mut ranges[ch.g];
        let mut pos = a;
        let mut best = (a, 0usize);
        if let Some((_, &end)) = m.range(..=a).next_back() {
            pos = pos.max(end).min(b)
        }
        for (&start, &end) in m.range(a..b) {
            if start > pos && start - pos > best.1 {
                best = (pos, start - pos)
            }
            pos = pos.max(end).min(b)
        }
        if b - pos > best.1 {
            best = (pos, b - pos)
        }
        let n = best.1.min(cap - used);
        if n < min_len {
            continue;
        }
        let z = Span {
            g: ch.g,
            start: best.0,
            len: n,
            seen: ch.seen,
        };
        m.insert(z.start, z.end());
        used += n;
        for (g, c) in coverage.iter_mut().enumerate() {
            if z.seen & (1u64 << g) != 0 {
                *c += n
            }
        }
        selected.push(z);
        if cap - used < min_len {
            break;
        }
    }
    if used < 16384 {
        return (Vec::new(), vec![0; groups.len()]);
    }
    selected.sort_unstable_by_key(|x| (x.g, x.start));
    let mut out = Vec::with_capacity(used);
    for z in selected {
        out.extend_from_slice(&groups[z.g][z.start..z.end()])
    }
    (out, coverage)
}
