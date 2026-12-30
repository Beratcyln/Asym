/* Asym11 match gate: independent deterministic bounded sample; no wire change. */
const HMAX: usize = 64 << 20;
const SLOTS: usize = 1 << 18;
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Features {
    pub byte_entropy: f64,
    pub residual_entropy: f64,
    pub coverage: f64,
    pub far: f64,
    pub longest: usize,
    pub control: f64,
    pub base: f64,
    pub prediction: f64,
}
#[inline]
fn hash(mut x: u64) -> usize {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    ((x ^ (x >> 31)) as usize) & (SLOTS - 1)
}
#[inline]
fn word(d: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(d[p..p + 8].try_into().unwrap())
}
fn entropy(h: &[u32; 256], n: usize) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let nf = n as f64;
    h.iter()
        .filter(|&&x| x != 0)
        .map(|&x| {
            let p = x as f64 / nf;
            -p * p.log2()
        })
        .sum()
}
fn lcp(a: &[u8], b: &[u8], limit: usize) -> usize {
    let n = a.len().min(b.len()).min(limit);
    let mut k = 0;
    while k + 8 <= n {
        let v = word(a, k) ^ word(b, k);
        if v != 0 {
            return k + v.trailing_zeros() as usize / 8;
        }
        k += 8
    }
    while k < n && a[k] == b[k] {
        k += 1
    }
    k
}
/// An approximate measure, never a lower bound on achievable compressed size.
use std::sync::Arc;
/// Immutable producer snapshot of sparse historical anchors; data never shared
/// mutably across workers. The stride alignment is global, not local-window;
/// therefore the approximate gate may differ, but actual encoding stays exact.
pub struct HistorySketch {
    table: Arc<Vec<u64>>,
    end: u64,
    tail: Vec<u8>,
}
#[derive(Clone)]
pub struct SketchSnapshot {
    table: Arc<Vec<u64>>,
    end: u64,
}
impl HistorySketch {
    pub fn new() -> Self {
        Self {
            table: Arc::new(vec![0; SLOTS]),
            end: 0,
            tail: Vec::new(),
        }
    }
    pub fn snapshot(&self) -> SketchSnapshot {
        SketchSnapshot {
            table: self.table.clone(),
            end: self.end,
        }
    }
    pub fn append(&mut self, d: &[u8]) {
        if d.is_empty() {
            return;
        }
        let old = self.end;
        let end = old + d.len() as u64;
        let base = old - self.tail.len() as u64;
        let mut boundary = self.tail.clone();
        boundary.extend_from_slice(&d[..d.len().min(7)]);
        let mut pos = base + (128 - base % 128) % 128;
        let tab = Arc::make_mut(&mut self.table);
        while pos < old && pos + 8 <= end {
            let p = (pos - base) as usize;
            if p + 8 <= boundary.len() {
                tab[hash(word(&boundary, p))] = pos + 1;
            }
            pos += 128
        }
        let start = ((128 - old % 128) % 128) as usize;
        if d.len() >= 8 && start <= d.len() - 8 {
            for p in (start..=d.len() - 8).step_by(128) {
                tab[hash(word(d, p))] = old + p as u64 + 1
            }
        }
        self.end = end;
        if d.len() >= 7 {
            self.tail = d[d.len() - 7..].to_vec()
        } else {
            self.tail.extend_from_slice(d);
            if self.tail.len() > 7 {
                self.tail.drain(..self.tail.len() - 7);
            }
        }
    }
}
impl SketchSnapshot {
    #[inline]
    fn rel(&self, k: usize, h: usize) -> u32 {
        let q = self.table[k];
        let low = self.end.saturating_sub(h as u64);
        if q == 0 || q - 1 < low || q - 1 + 8 > self.end {
            0
        } else {
            (q - low) as u32
        }
    }
}
pub fn features(data: &[u8], history: &[u8], best_len: usize) -> Features {
    features_shared(data, history, best_len, None)
}
pub fn features_shared(
    data: &[u8],
    history: &[u8],
    best_len: usize,
    sketch: Option<&SketchSnapshot>,
) -> Features {
    let n = data.len();
    if n < 65536 {
        return Features {
            base: best_len as f64 / n.max(1) as f64,
            ..Default::default()
        };
    }
    let h = &history[history.len().saturating_sub(HMAX)..];
    let hn = h.len();
    // Sparse long source anchors. Current positions sampled more densely than
    // older history; queries walk each byte to handle offset mismatch.
    let mut hist = if sketch.is_none() {
        vec![0u32; SLOTS]
    } else {
        Vec::new()
    };
    let mut local = vec![0u32; SLOTS];
    if sketch.is_none() && hn >= 8 {
        for p in (0..=hn - 8).step_by(128) {
            let k = hash(word(h, p));
            hist[k] = (p + 1) as u32;
        }
    }
    if n >= 8 {
        for p in (0..=n - 8).step_by(8) {
            let k = hash(word(data, p));
            if local[k] == 0 {
                local[k] = (p + 1) as u32;
            }
        }
    }
    let windows = 16usize;
    let width = 512usize;
    let mut hist_all = [0u32; 256];
    let mut hist_lit = [0u32; 256];
    let (mut sampled, mut lit, mut matched, mut far, mut controls, mut longest) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    // Dense short-key table local to each sample window and preceding 2KiB.
    let mut sh = vec![[0u32; 2]; 1 << 12];
    for w in 0..windows {
        let start = (n - width) * w / (windows - 1);
        let end = start + width;
        sampled += width;
        for &b in &data[start..end] {
            hist_all[b as usize] += 1
        }
        sh.fill([0; 2]);
        let short_start = start.saturating_sub(2048);
        for q in short_start..start {
            if q + 4 <= n {
                let k = hash(u32::from_le_bytes(data[q..q + 4].try_into().unwrap()) as u64) & 4095;
                sh[k][1] = sh[k][0];
                sh[k][0] = (q + 1) as u32
            }
        }
        let mut p = start;
        while p < end {
            let mut len = 0;
            let mut distance = 0;
            if p + 8 <= n {
                let k = hash(word(data, p));
                let q = local[k];
                if q != 0 && (q as usize - 1) < p {
                    let q = q as usize - 1;
                    let l = lcp(&data[p..], &data[q..], end - p);
                    if l >= 8 && l > len {
                        len = l;
                        distance = p - q;
                    }
                }
                let q = if let Some(sk) = sketch {
                    sk.rel(k, hn)
                } else {
                    hist[k]
                };
                if q != 0 {
                    let q = q as usize - 1;
                    let l = lcp(&data[p..], &h[q..], end - p);
                    if l >= 8 && l > len {
                        len = l;
                        distance = p + hn - q;
                    }
                }
            }
            if p + 4 <= n {
                let k = hash(u32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as u64) & 4095;
                for &q in &sh[k] {
                    if q != 0 {
                        let q = q as usize - 1;
                        if q < p {
                            let l = lcp(&data[p..], &data[q..], end - p);
                            if l >= 4 && l > len {
                                len = l;
                                distance = p - q
                            }
                        }
                    }
                }
            }
            let step = if len >= 4 && len * 2 > 3 + if distance >= 16384 { 3 } else { 1 } {
                matched += len;
                if distance >= 1 << 16 {
                    far += len
                }
                longest = longest.max(len);
                controls += 3
                    + usize::from(distance >= 128)
                    + usize::from(distance >= 16384)
                    + usize::from(len >= 128);
                len
            } else {
                hist_lit[data[p] as usize] += 1;
                lit += 1;
                1
            };
            for q in p..p + step {
                if q + 4 <= n {
                    let k =
                        hash(u32::from_le_bytes(data[q..q + 4].try_into().unwrap()) as u64) & 4095;
                    sh[k][1] = sh[k][0];
                    sh[k][0] = (q + 1) as u32
                }
            }
            p += step;
        }
    }
    let e = entropy(&hist_all, sampled);
    let r = entropy(&hist_lit, lit);
    let prediction = (r / 8.0 * lit as f64 + controls as f64 * 0.65) / sampled as f64;
    Features {
        byte_entropy: e,
        residual_entropy: r,
        coverage: matched as f64 / sampled as f64,
        far: far as f64 / sampled as f64,
        longest,
        control: controls as f64 / sampled as f64,
        base: best_len as f64 / n as f64,
        prediction,
    }
}
/// Policy 0 = unchanged; 1 = conservative; 2 = fast (default proposal).
/// Sampling is a heuristic, never a hard ratio guarantee.
pub fn decision(f: &Features, policy: u8) -> bool {
    match policy {
        1 => {
            !((f.byte_entropy >= 7.8 && f.base >= 0.75 && f.coverage <= 0.10 && f.far <= 0.08)
                || (f.prediction > f.base + 0.125 && f.far <= 0.10))
        }
        2 => {
            !((f.byte_entropy >= 7.7 && f.base >= 0.75 && f.coverage <= 0.20 && f.far <= 0.08)
                || (f.prediction > f.base + 0.10 && f.far <= 0.10))
        }
        _ => true,
    }
}
pub fn should_try_with_policy(data: &[u8], history: &[u8], best_len: usize, policy: u8) -> bool {
    if policy == 0 {
        return true;
    }
    if data.len() < 65536 {
        return false;
    }
    decision(&features(data, history, best_len), policy)
}
#[allow(dead_code)]
pub fn should_try(data: &[u8], history: &[u8], best_len: usize) -> bool {
    should_try_with_policy(data, history, best_len, 2)
}
