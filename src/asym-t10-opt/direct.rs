/* DPR1: direct predictive residual coding; no native/BWT or external codec.
8 byte-position classes, stride or second differences, optional context
predictor, sparse zero runs, our own 4-lane static rANS. */
use super::{crc, getvar, put32, rans_decode, rans_encode, read32, var, MAX_DATA, R};
const STRIDES: [usize; 10] = [1, 2, 3, 4, 8, 12, 16, 24, 32, 64];
const CLASSIC_C: usize = 31;
const C: usize = 61;
const EXT: [usize; 10] = [6, 9, 10, 20, 28, 36, 48, 96, 128, 256];
const LANES: usize = 8;
const TABLE: usize = 1 << 16;
const HDR: usize = 26;
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    codes: [u8; LANES],
    ctx: u8,
    storage: u8,
    pub ratio: f64,
}
#[inline]
fn prior(d: &[u8], i: usize, lag: usize) -> u8 {
    if i >= lag {
        d[i - lag]
    } else {
        0
    }
}
#[inline]
fn predict(d: &[u8], i: usize, code: u8) -> (u8, bool) {
    if code == 0 {
        return (0, false);
    }
    let x = (code - 1) as usize;
    let (lag, op) = if x < 30 {
        (STRIDES[x % 10], x / 10)
    } else {
        let y = x - 30;
        (EXT[y % 10], y / 10)
    };
    let a = prior(d, i, lag);
    match op {
        0 => (a, false),
        1 => (a, true),
        _ => (a.wrapping_mul(2).wrapping_sub(prior(d, i, lag * 2)), false),
    }
}
#[inline]
fn delta(x: u8, p: u8, xor: bool) -> u8 {
    if xor {
        x ^ p
    } else {
        x.wrapping_sub(p)
    }
}
#[inline]
fn restore(x: u8, p: u8, xor: bool) -> u8 {
    if xor {
        x ^ p
    } else {
        x.wrapping_add(p)
    }
}
#[inline]
fn ctxt(d: &[u8], i: usize) -> u32 {
    ((d[i - 3] as u32) << 16) | ((d[i - 2] as u32) << 8) | d[i - 1] as u32
}
#[inline]
fn slot(k: u32) -> usize {
    (k.wrapping_mul(0x9e3779b1) ^ (k >> 7)) as usize & (TABLE - 1)
}
#[inline]
fn ref_byte(d: &[u8], i: usize, codes: &[u8; LANES], ctx: u8, t: &[u32]) -> (u8, bool) {
    let (p, x) = predict(d, i, codes[i & (LANES - 1)]);
    if ctx == 0 || i < 3 {
        return (p, x);
    }
    let k = ctxt(d, i);
    let v = t[slot(k)];
    if (v >> 8) == k + 1 {
        (v as u8, ctx == 2)
    } else {
        (p, x)
    }
}
#[inline]
fn update(d: &[u8], i: usize, t: &mut [u32]) {
    if i >= 3 {
        let k = ctxt(d, i);
        t[slot(k)] = ((k + 1) << 8) | d[i] as u32
    }
}
// 24-bit context + sentinel must not overflow; reserve 0xffffff as no tag.
fn transform(d: &[u8], codes: &[u8; LANES], ctx: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len());
    let mut t = if ctx == 0 { vec![] } else { vec![0u32; TABLE] };
    for i in 0..d.len() {
        let (p, x) = ref_byte(d, i, codes, ctx, &t);
        out.push(delta(d[i], p, x));
        if ctx != 0 {
            update(d, i, &mut t)
        }
    }
    out
}
fn invert(d: &[u8], codes: &[u8; LANES], ctx: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len());
    let mut t = if ctx == 0 { vec![] } else { vec![0u32; TABLE] };
    for (i, &b) in d.iter().enumerate() {
        let (p, x) = ref_byte(&out, i, codes, ctx, &t);
        out.push(restore(b, p, x));
        if ctx != 0 {
            update(&out, i, &mut t)
        }
    }
    out
}
fn entropy(h: &[u32; 256]) -> f64 {
    let n = h.iter().map(|&v| v as u64).sum::<u64>() as f64;
    h.iter()
        .filter(|&&v| v > 0)
        .map(|&v| v as f64 * (n / v as f64).log2())
        .sum()
}
fn hist(d: &[u8]) -> [u32; 256] {
    let mut h = [0; 256];
    for &b in d {
        h[b as usize] += 1
    }
    h
}
fn train(d: &[u8]) -> [u8; LANES] {
    train_ranges(d, CLASSIC_C)
}
fn train_ranges(d: &[u8], count: usize) -> [u8; LANES] {
    let mut hs = vec![[[0u32; 256]; C]; LANES];
    let step = (d.len() / 8192).max(1); // use all lanes on bounded windows
    let mut i = 0;
    while i < d.len() {
        for p in i..(i + 8).min(d.len()) {
            for k in 0..count {
                let (q, x) = predict(d, p, k as u8);
                hs[p & 7][k][delta(d[p], q, x) as usize] += 1
            }
        }
        i += 8 * step;
    }
    let mut codes = [0u8; LANES];
    for j in 0..LANES {
        let mut best = entropy(&hs[j][0]);
        for k in 1..count {
            let e = entropy(&hs[j][k]);
            if e + 4.0 < best {
                best = e;
                codes[j] = k as u8
            }
        }
    }
    codes
}
fn stream(d: &[u8], o1: bool) -> (u8, Vec<u8>) {
    if let Some(z) = rans_encode(d, o1) {
        (1, z)
    } else {
        (0, d.to_vec())
    }
}
fn decode_stream(d: &[u8], n: usize, mode: u8) -> R<Vec<u8>> {
    if n > MAX_DATA * 2 {
        return Err("DPR stream cap".into());
    }
    match mode {
        0 if d.len() == n => Ok(d.to_vec()),
        1 if n > 0 && d.len() < n => rans_decode(d, n),
        _ => Err("DPR stream".into()),
    }
}
fn sparse(d: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut gaps = Vec::new();
    let mut nz = Vec::new();
    let mut zeros = 0;
    for &b in d {
        if b == 0 {
            zeros += 1
        } else {
            var(&mut gaps, zeros);
            nz.push(b);
            zeros = 0
        }
    }
    (gaps, nz)
}
fn pack_res(d: &[u8], storage: u8) -> Option<Vec<u8>> {
    if storage == 0 || storage == 1 {
        let z = rans_encode(d, storage == 1)?;
        return Some(z);
    }
    let (g, n) = sparse(d);
    let (a, x) = stream(&g, false);
    let (b, y) = stream(&n, false);
    let mut v = Vec::with_capacity(17 + x.len() + y.len());
    v.push(a | (b << 1));
    put32(&mut v, g.len());
    put32(&mut v, x.len());
    put32(&mut v, n.len());
    put32(&mut v, y.len());
    v.extend(x);
    v.extend(y);
    Some(v)
}
fn unpack_res(d: &[u8], n: usize, storage: u8) -> R<Vec<u8>> {
    if storage <= 1 {
        return rans_decode(d, n);
    }
    if d.len() < 17 || d[0] > 3 {
        return Err("DPR sparse header".into());
    }
    let g = read32(d, 1)?;
    let x = read32(d, 5)?;
    let z = read32(d, 9)?;
    let y = read32(d, 13)?;
    if z > n || g > 5 * z || x > d.len() - 17 || y != d.len() - 17 - x {
        return Err("DPR sparse lengths".into());
    }
    let gs = decode_stream(&d[17..17 + x], g, d[0] & 1)?;
    let ns = decode_stream(&d[17 + x..], z, d[0] >> 1)?;
    let mut p = 0;
    let mut out = Vec::with_capacity(n);
    for b in ns {
        if b == 0 {
            return Err("DPR sparse zero".into());
        }
        let k = getvar(&gs, &mut p)?;
        if k >= n - out.len() {
            return Err("DPR sparse overflow".into());
        }
        out.resize(out.len() + k, 0);
        out.push(b)
    }
    if p != gs.len() {
        return Err("DPR sparse terminal".into());
    }
    out.resize(n, 0);
    Ok(out)
}
// Bounded deterministic sample. Train a position model, choose direct context
// source & residual wire by actual sample encoded lengths. No full BWT here.
pub fn plan(sample: &[u8]) -> Option<Plan> {
    if sample.len() < 4096 || sample.len() > 65536 {
        return None;
    }
    let codes = train(sample);
    let raw = hist(sample);
    let mut best_size = sample.len();
    let mut best = None;
    for ctx in 0..=2 {
        let data = transform(sample, &codes, ctx);
        let h = hist(&data);
        let e = entropy(&h);
        if e / 8.0 > sample.len() as f64 * 0.98 && entropy(&raw) / 8.0 > sample.len() as f64 * 0.98
        {
            continue;
        }
        // Sample order-1, order-0 and sparse modes; choose best stored length.
        for storage in 0..=2 {
            if storage == 2 && h[0] < sample.len() as u32 / 4 {
                continue;
            }
            if let Some(v) = pack_res(&data, storage) {
                let z = HDR + v.len();
                if z < best_size {
                    best_size = z;
                    best = Some(Plan {
                        codes,
                        ctx,
                        storage,
                        ratio: z as f64 / sample.len() as f64,
                    })
                }
            }
        }
    }
    best.filter(|p| p.ratio < 0.86)
}
pub fn encode(data: &[u8], p: &Plan) -> Option<Vec<u8>> {
    if data.len() < 4096 || data.len() > MAX_DATA {
        return None;
    }
    let t = transform(data, &p.codes, p.ctx);
    let v = pack_res(&t, p.storage)?;
    if v.len() + HDR >= data.len() {
        return None;
    }
    let mut out = Vec::with_capacity(HDR + v.len());
    out.extend_from_slice(b"DPR1");
    put32(&mut out, data.len());
    put32(&mut out, crc(data) as usize);
    put32(&mut out, crc(&v) as usize);
    out.push(p.ctx);
    out.push(p.storage);
    out.extend_from_slice(&p.codes);
    out.extend(v);
    Some(out)
}
pub fn decode(d: &[u8], n: usize) -> R<Vec<u8>> {
    if d.len() < HDR
        || d.len() >= n
        || n < 4096
        || n > MAX_DATA
        || &d[..4] != b"DPR1"
        || read32(d, 4)? != n
        || d[16] > 2
        || d[17] > 2
        || d[18..26].iter().any(|&x| x as usize >= C)
        || crc(&d[HDR..]) != read32(d, 12)? as u32
    {
        return Err("DPR header/bounds/checksum".into());
    }
    let codes: [u8; LANES] = d[18..26].try_into().unwrap();
    let t = unpack_res(&d[HDR..], n, d[17])?;
    let out = invert(&t, &codes, d[16]);
    if crc(&out) != read32(d, 8)? as u32 {
        return Err("DPR content checksum".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_roundtrip() {
        let mut data = Vec::new();
        for i in 0..65536u32 {
            data.extend((i * 13).to_le_bytes());
        }
        let p = plan(&data[..32768]).unwrap();
        let b = encode(&data, &p).unwrap();
        assert_eq!(decode(&b, data.len()).unwrap(), data);
        assert!(decode(&b[..b.len() - 1], data.len()).is_err());
        let mut b = b;
        b[18] = 99;
        assert!(decode(&b, data.len()).is_err());
    }
    #[test]
    fn exact_context() {
        let data = (0..100000)
            .map(|i| ((i * 19 + (i >> 10)) % 256) as u8)
            .collect::<Vec<_>>();
        for ctx in 0..=2 {
            let c = [2; 8];
            let r = transform(&data, &c, ctx);
            assert_eq!(invert(&r, &c, ctx), data)
        }
    }
    #[test]
    fn sparse_roundtrip() {
        let mut data = vec![0; 32768];
        for i in (3..data.len()).step_by(73) {
            data[i] = 123
        }
        let v = pack_res(&data, 2).unwrap();
        assert_eq!(unpack_res(&v, data.len(), 2).unwrap(), data)
    }
}
// Align dispersed sample windows to 8-byte predictor classes; 32 KiB bound.
pub fn sample(d: &[u8]) -> Vec<u8> {
    let w = 4096.min(d.len());
    let n = 8.min(d.len() / w.max(1));
    if n <= 1 {
        return d.to_vec();
    }
    let mut out = Vec::with_capacity(w * n);
    for k in 0..n {
        let p = (((d.len() - w) * k / (n - 1)) / 8) * 8;
        out.extend_from_slice(&d[p..p + w]);
    }
    out
}
/// Fast sampler: estimate each candidate entropy, only actually code the
/// two best context candidates. High-entropy residuals get an early exit.
pub fn plan_fast(sample: &[u8]) -> Option<Plan> {
    if sample.len() < 4096 || sample.len() > 65536 {
        return None;
    }
    let codes = train(sample);
    let mut candidates = Vec::with_capacity(3);
    for ctx in 0..=2 {
        let d = transform(sample, &codes, ctx);
        let h = hist(&d);
        let mut e = entropy(&h) / 8.0;
        // Coarse 16-class conditional model: compare remaining uncertainty without
        // full 256-way static rANS models. Lower bound is heuristic only.
        let mut hs = [[0u32; 256]; 16];
        for i in 1..d.len() {
            hs[(d[i - 1] >> 4) as usize][d[i] as usize] += 1
        }
        let cond = hs.iter().map(entropy).sum::<f64>() / 8.0 + 1024.0;
        e = e.min(cond);
        if h[0] > (sample.len() / 4) as u32 {
            let (g, n) = sparse(&d);
            e = e.min(entropy(&hist(&g)) / 8.0 + entropy(&hist(&n)) / 8.0 + 512.0)
        }
        candidates.push((e, ctx, d, h[0]));
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    if candidates[0].0 > sample.len() as f64 * 0.92 {
        return None;
    }
    let mut best_size = sample.len();
    let mut best = None;
    for (ix, (_, ctx, d, zero)) in candidates.into_iter().enumerate() {
        if ix >= 2 {
            break;
        }
        for storage in 0..=2 {
            if storage == 2 && zero < (sample.len() / 4) as u32 {
                continue;
            }
            if let Some(v) = pack_res(&d, storage) {
                let z = HDR + v.len();
                if z < best_size {
                    best_size = z;
                    best = Some(Plan {
                        codes,
                        ctx,
                        storage,
                        ratio: z as f64 / sample.len() as f64,
                    })
                }
            }
        }
    }
    best.filter(|p| p.ratio < 0.86)
}

// Generalize position predictors to longer, non-power-of-two record lengths.
// Cheap first check avoids training on random-like or already compressed input.
pub fn plan_extended(sample: &[u8]) -> Option<Plan> {
    if sample.len() < 4096 || sample.len() > 65536 {
        return None;
    }
    let mut raw = [0u32; 256];
    for i in (256..sample.len()).step_by(8) {
        raw[sample[i] as usize] += 1
    }
    let raw_e = entropy(&raw);
    let n = raw.iter().sum::<u32>() as f64;
    if raw_e > n * 7.7 {
        let mut informative = false;
        for lag in [1, 2, 4, 8, 12, 16, 24, 32, 48, 64, 96, 128, 256] {
            let mut h = [0u32; 256];
            for i in (256..sample.len()).step_by(8) {
                h[sample[i].wrapping_sub(sample[i - lag]) as usize] += 1
            }
            if entropy(&h) < n * 7.55 {
                informative = true;
                break;
            }
        }
        if !informative {
            return None;
        }
    }
    let codes = train_ranges(sample, C);
    let mut cand = Vec::new();
    for ctx in 0..=2 {
        let d = transform(sample, &codes, ctx);
        let h = hist(&d);
        let e = entropy(&h) / 8.0;
        cand.push((e, ctx, d, h[0]));
    }
    cand.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best_size = sample.len();
    let mut best = None;
    for (_, ctx, d, zero) in cand.into_iter().take(2) {
        for storage in 0..=2 {
            if storage == 2 && zero < (sample.len() / 4) as u32 {
                continue;
            }
            if let Some(v) = pack_res(&d, storage) {
                let z = HDR + v.len();
                if z < best_size {
                    best_size = z;
                    best = Some(Plan {
                        codes,
                        ctx,
                        storage,
                        ratio: z as f64 / sample.len() as f64,
                    })
                }
            }
        }
    }
    best.filter(|p| p.ratio < 0.86)
}
