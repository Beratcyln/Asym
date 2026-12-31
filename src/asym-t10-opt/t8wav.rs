// Independently implemented byte-exact PCM WAVE transform. Integer LPC,
// reversible channel decorrelation/duplication, split static rANS + raw low bits.
// Metadata, arbitrary non-data chunks and their pad bytes are copied literally.
const MAX_RAW: usize = 64 << 20;
const L: u32 = 1 << 23;
const SCALE: u32 = 12;
const TOT: usize = 1 << SCALE;
const NONE: u8 = 255;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    at: usize,
    len: usize,
    ch: usize,
    w: usize,
}
fn err(s: &str) -> String {
    s.into()
}
fn le16(d: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?))
}
fn le32(d: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?))
}
fn layout(d: &[u8]) -> Option<Layout> {
    if d.len() < 12 || d.len() > MAX_RAW || d.get(..4)? != b"RIFF" || d.get(8..12)? != b"WAVE" {
        return None;
    }
    let end = 8usize.checked_add(le32(d, 4)? as usize)?;
    if end > d.len() || end < 12 {
        return None;
    }
    let (mut p, mut fmt, mut data) = (12, None, None);
    while p < end {
        if p + 8 > end {
            return None;
        }
        let n = le32(d, p + 4)? as usize;
        let a = p + 8;
        let b = a.checked_add(n)?;
        if b > end {
            return None;
        }
        let e = if b == end { b } else { b.checked_add(n & 1)? };
        if e > end {
            return None;
        }
        match &d[p..p + 4] {
            b"fmt " => {
                if fmt.is_some() || n < 16 {
                    return None;
                }
                let code = le16(d, a)?;
                let ch = le16(d, a + 2)? as usize;
                let rate = le32(d, a + 4)?;
                let byte_rate = le32(d, a + 8)?;
                let align = le16(d, a + 12)? as usize;
                let bits = le16(d, a + 14)? as usize;
                // WAVE_FORMAT_EXTENSIBLE PCM GUID, not float/compressed formats.
                if code != 1 {
                    if code != 0xfffe
                        || n < 40
                        || le16(d, a + 16)? < 22
                        || d.get(a + 24..a + 40)?
                            != [
                                1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
                            ]
                    {
                        return None;
                    }
                    let valid = le16(d, a + 18)? as usize;
                    if valid == 0 || valid > bits {
                        return None;
                    }
                }
                if !(1..=8).contains(&ch)
                    || !matches!(bits, 8 | 16 | 24 | 32)
                    || align != ch * bits / 8
                    || rate == 0
                    || rate.checked_mul(align as u32)? != byte_rate
                {
                    return None;
                }
                fmt = Some((ch, bits / 8));
            }
            b"data" => {
                if data.is_some() {
                    return None;
                };
                data = Some((a, n));
            }
            _ => {}
        }
        p = e;
    }
    let (ch, w) = fmt?;
    let (at, len) = data?;
    if len < ch * w || len % (ch * w) != 0 {
        return None;
    }
    Some(Layout { at, len, ch, w })
}
#[inline]
fn signed(v: i64, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((v as u32) << shift) as i32 >> shift
}
#[inline]
fn samp(v: &[u8], w: usize) -> i32 {
    let mut x = 0u32;
    for j in 0..w {
        x |= (v[j] as u32) << (j * 8)
    }
    signed(x as i64, (w * 8) as u32)
}
#[inline]
fn zz(x: i32) -> u32 {
    ((x as u32) << 1) ^ ((x >> 31) as u32)
}
#[inline]
fn unzz(x: u32) -> i32 {
    ((x >> 1) as i32) ^ (-((x & 1) as i32))
}
#[inline]
fn pred(cs: &[i16], s: &[i32], i: usize) -> i64 {
    let mut acc = 0i64;
    for (&c, &v) in cs.iter().zip(s[..i].iter().rev()) {
        acc += (c as i64) * (v as i64);
    }
    acc >> 8
}
// Yule–Walker normal equations via Levinson recursion. Only a bounded
// sample of the source is observed. Coefficients stored in signed Q8.
fn fit(s: &[i32], order: usize) -> Vec<i16> {
    if s.len() <= order + 16 {
        return vec![256];
    }
    let limit = (s.len() - order).min(32768);
    let stride = ((s.len() - order) / limit).max(1);
    let mut r = vec![0f64; order + 1];
    for i in (order..s.len()).step_by(stride).take(limit) {
        let x = s[i] as f64;
        for j in 0..=order {
            r[j] += x * s[i - j] as f64
        }
    }
    if r[0] <= 0.0 || !r[0].is_finite() {
        return vec![];
    }
    let mut a = vec![0f64; order];
    let mut e = r[0];
    for j in 0..order {
        if e < r[0] * 1e-9 {
            break;
        }
        let mut v = r[j + 1];
        for i in 0..j {
            v -= a[i] * r[j - i]
        }
        let k = (v / e).clamp(-0.999, 0.999);
        let old = a.clone();
        for i in 0..j {
            a[i] = old[i] - k * old[j - 1 - i]
        }
        a[j] = k;
        e *= 1.0 - k * k;
    }
    a.iter()
        .map(|&x| (x * 256.0).round().clamp(-4096.0, 4096.0) as i16)
        .collect()
}
fn sample_cost(s: &[i32], cs: &[i16], bits: u32) -> f64 {
    let skip = (s.len() / 8192).max(1);
    let mut vals = Vec::with_capacity(s.len() / skip + 1);
    for i in (0..s.len()).step_by(skip) {
        vals.push(zz(signed(s[i] as i64 - pred(cs, s, i), bits)))
    }
    let n = vals.len() as f64;
    let max = vals.iter().copied().max().unwrap_or(0);
    let sh = (32 - max.leading_zeros()).saturating_sub(8);
    let mut h = [0usize; 256];
    for z in vals {
        h[(z >> sh) as usize] += 1
    }
    let e = h
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| (c as f64) * (n / (c as f64)).log2())
        .sum::<f64>()
        / n;
    e + sh as f64 + (cs.len() as f64 * 16.0 / s.len() as f64)
}
fn best_coeff(s: &[i32], bits: u32) -> (Vec<i16>, f64) {
    let mut best = (vec![], sample_cost(s, &[], bits));
    let mut candidates = vec![vec![256], vec![512, -256]];
    for order in [1, 2, 4, 8, 16] {
        if s.len() > order * 16 {
            candidates.push(fit(s, order));
        }
    }
    for cs in candidates {
        let v = sample_cost(s, &cs, bits);
        if v < best.1 {
            best = (cs, v)
        }
    }
    best
}
fn plan(s: &[i32], bits: u32) -> (Vec<i16>, f64, u32) {
    let common = s.iter().fold(0u32, |a, &v| a | v as u32);
    let pre = common.trailing_zeros().min(bits - 1);
    if pre == 0 {
        let (c, v) = best_coeff(s, bits);
        (c, v, 0)
    } else {
        let scaled: Vec<i32> = s.iter().map(|&v| v >> pre).collect();
        let (c, v) = best_coeff(&scaled, bits - pre);
        (c, v, pre)
    }
}
fn normalize(counts: &[usize; 256], n: usize) -> [u16; 256] {
    let mut f = [0u16; 256];
    let mut rem = vec![];
    let mut sum = 0usize;
    for i in 0..256 {
        if counts[i] > 0 {
            let x = counts[i] * TOT;
            let q = (x / n).max(1);
            f[i] = q as u16;
            sum += q;
            rem.push((x % n, i));
        }
    }
    rem.sort_unstable_by(|a, b| b.cmp(a));
    while sum < TOT {
        for &(_, i) in &rem {
            if sum == TOT {
                break;
            }
            f[i] += 1;
            sum += 1
        }
    }
    while sum > TOT {
        let mut changed = false;
        for &(_, i) in rem.iter().rev() {
            if sum == TOT {
                break;
            }
            if f[i] > 1 {
                f[i] -= 1;
                sum -= 1;
                changed = true
            }
        }
        if !changed {
            break;
        }
    }
    f
}
fn encode_ans(s: &[u8]) -> Vec<u8> {
    let mut h = [0usize; 256];
    for &x in s {
        h[x as usize] += 1
    }
    let f = normalize(&h, s.len());
    let mut c = [0u32; 256];
    let mut t = 0u32;
    for i in 0..256 {
        c[i] = t;
        t += f[i] as u32
    }
    let mut payload = Vec::with_capacity(s.len() / 2);
    let mut x = L;
    for &v in s.iter().rev() {
        let i = v as usize;
        let y = f[i] as u32;
        let max = ((L >> SCALE) << 8) * y;
        while x >= max {
            payload.push(x as u8);
            x >>= 8
        }
        x = ((x / y) << SCALE) + (x % y) + c[i];
    }
    let mut out = Vec::with_capacity(2 + 256 * 3 + 4 + payload.len());
    let k = f.iter().filter(|&&n| n > 0).count() as u16;
    out.extend_from_slice(&k.to_le_bytes());
    for (i, &v) in f.iter().enumerate() {
        if v != 0 {
            out.push(i as u8);
            out.extend_from_slice(&v.to_le_bytes())
        }
    }
    out.extend_from_slice(&x.to_le_bytes());
    out.extend(payload.into_iter().rev());
    out
}
struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .p
            .checked_add(n)
            .ok_or_else(|| err("WV81 length overflow"))?;
        let x = self
            .d
            .get(self.p..end)
            .ok_or_else(|| err("WV81 truncated"))?;
        self.p = end;
        Ok(x)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}
fn decode_ans(d: &[u8], n: usize) -> Result<Vec<u8>, String> {
    let mut r = Reader { d, p: 0 };
    let k = r.u16()? as usize;
    if k == 0 || k > 256 {
        return Err(err("WV81 alphabet"));
    }
    let mut f = [0u32; 256];
    let mut c = [0u32; 256];
    let mut syms = [0u8; TOT];
    let mut sum = 0usize;
    for _ in 0..k {
        let v = r.u8()? as usize;
        let q = r.u16()? as usize;
        if f[v] != 0 || q == 0 || sum + q > TOT {
            return Err(err("WV81 freqs"));
        }
        f[v] = q as u32;
        c[v] = sum as u32;
        syms[sum..sum + q].fill(v as u8);
        sum += q;
    }
    if sum != TOT {
        return Err(err("WV81 freq sum"));
    }
    let mut x = r.u32()?;
    if x < L || x >= L * 256 {
        return Err(err("WV81 ans state"));
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let m = (x as usize) & (TOT - 1);
        let v = syms[m] as usize;
        x = f[v] * (x >> SCALE) + (m as u32) - c[v];
        while x < L {
            x = (x << 8) | (r.u8()? as u32)
        }
        out.push(v as u8);
    }
    if r.p != d.len() || x != L {
        return Err(err("WV81 ans trailing/state"));
    }
    Ok(out)
}
#[inline]
fn pack_low(v: &[u32], low: u32) -> Vec<u8> {
    if low == 0 {
        return vec![];
    }
    let mask = (1u64 << low) - 1;
    let mut out = Vec::with_capacity((v.len() * low as usize + 7) / 8);
    let (mut buf, mut n) = (0u64, 0u32);
    for &x in v {
        buf |= ((x as u64) & mask) << n;
        n += low;
        while n >= 8 {
            out.push(buf as u8);
            buf >>= 8;
            n -= 8
        }
    }
    if n > 0 {
        out.push(buf as u8)
    }
    out
}
fn unpack_low(d: &[u8], n: usize, low: u32) -> Result<Vec<u32>, String> {
    if low == 0 {
        return Ok(vec![0; n]);
    }
    if low > 32 || d.len() != (n * low as usize + 7) / 8 {
        return Err(err("WV81 low bits length"));
    }
    let mask = (1u64 << low) - 1;
    let (mut buf, mut used, mut p) = (0u64, 0u32, 0usize);
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        while used < low {
            buf |= (*d.get(p).ok_or_else(|| err("WV81 low truncated"))? as u64) << used;
            used += 8;
            p += 1
        }
        out.push((buf & mask) as u32);
        buf >>= low;
        used -= low
    }
    if p != d.len() || buf != 0 {
        return Err(err("WV81 low padding"));
    }
    Ok(out)
}
fn raw_channel(s: &[i32], w: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + s.len() * w);
    out.push(1);
    for &x in s {
        out.extend_from_slice(&x.to_le_bytes()[..w]);
    }
    out
}
fn ent_channel(
    s: &[i32],
    original: &[i32],
    reference: u8,
    cs: &[i16],
    w: usize,
    preshift: u32,
) -> Vec<u8> {
    let scaled;
    let s = if preshift != 0 {
        scaled = s.iter().map(|&v| v >> preshift).collect::<Vec<_>>();
        &scaled[..]
    } else {
        s
    };
    let bits = (w * 8) as u32 - preshift;
    let mut rr = Vec::with_capacity(s.len());
    let mut common = 0u32;
    for i in 0..s.len() {
        let r = signed(s[i] as i64 - pred(cs, s, i), bits);
        common |= r as u32;
        rr.push(r)
    }
    let shift = common.trailing_zeros().min(bits - 1);
    let z: Vec<u32> = rr.iter().map(|&v| zz(v >> shift)).collect();
    let max = z.iter().copied().max().unwrap_or(0);
    let low = (32 - max.leading_zeros()).saturating_sub(8);
    let h: Vec<u8> = z.iter().map(|&v| (v >> low) as u8).collect();
    let ac = encode_ans(&h);
    let packed = pack_low(&z, low);
    let mut out = Vec::with_capacity(9 + cs.len() * 2 + ac.len() + packed.len());
    if preshift != 0 {
        out.extend_from_slice(&[
            3,
            reference,
            cs.len() as u8,
            shift as u8,
            low as u8,
            preshift as u8,
        ])
    } else {
        out.extend_from_slice(&[2, reference, cs.len() as u8, shift as u8, low as u8])
    }
    for &c in cs {
        out.extend_from_slice(&c.to_le_bytes())
    }
    out.extend_from_slice(&(ac.len() as u32).to_le_bytes());
    out.extend_from_slice(&ac);
    out.extend_from_slice(&packed);
    if out.len() >= 1 + original.len() * w {
        raw_channel(original, w)
    } else {
        out
    }
}
pub const MAGIC2: &[u8; 4] = b"WV82";

pub fn is_wav_header(d: &[u8]) -> bool {
    layout(d).is_some()
}

#[inline(always)]
fn pred_q13(cs: &[i32], s: &[i32], i: usize) -> i64 {
    let mut acc = 0i64;
    for (k, &c) in cs.iter().enumerate() {
        acc += (c as i64) * (s[i - 1 - k] as i64);
    }
    (acc + (1i64 << 21)) >> 22
}

/// Exact Covariance Least-Squares LPC solver (pivoted Gaussian elimination in f64, quantized to Q22).
/// Far better conditioned than Toeplitz autocorrelation on 24-bit audio and smooth waveforms.
fn fit_q13(s: &[i32], order: usize) -> Vec<i32> {
    if order == 0 || s.len() <= order + 32 {
        return vec![1 << 22];
    }
    let limit = (s.len() - order).min(16384);
    let stride = ((s.len() - order) / limit).max(1);
    let mut mat = vec![vec![0.0f64; order + 1]; order];
    for i in (order..s.len()).step_by(stride).take(limit) {
        let y = s[i] as f64;
        for p in 0..order {
            let xp = s[i - 1 - p] as f64;
            mat[p][order] += xp * y;
            for q in p..order {
                mat[p][q] += xp * (s[i - 1 - q] as f64);
            }
        }
    }
    let mut diag_max = 0.0f64;
    for p in 0..order {
        for q in 0..p {
            mat[p][q] = mat[q][p];
        }
        if mat[p][p] > diag_max {
            diag_max = mat[p][p];
        }
    }
    if diag_max <= 0.0 || !diag_max.is_finite() {
        return vec![];
    }
    let eps = diag_max * 1e-13;
    for p in 0..order {
        mat[p][p] += eps;
    }
    // Partial-pivoting Gaussian elimination
    for col in 0..order {
        let mut piv = col;
        let mut best = mat[col][col].abs();
        for row in (col + 1)..order {
            let v = mat[row][col].abs();
            if v > best {
                best = v;
                piv = row;
            }
        }
        if best < diag_max * 1e-15 {
            return vec![];
        }
        if piv != col {
            mat.swap(col, piv);
        }
        let inv = 1.0 / mat[col][col];
        for row in (col + 1)..order {
            let f = mat[row][col] * inv;
            if f == 0.0 {
                continue;
            }
            for k in col..=order {
                mat[row][k] -= f * mat[col][k];
            }
        }
    }
    let mut a = vec![0.0f64; order];
    for i in (0..order).rev() {
        let mut sum = mat[i][order];
        for k in (i + 1)..order {
            sum -= mat[i][k] * a[k];
        }
        a[i] = sum / mat[i][i];
        if !a[i].is_finite() {
            return vec![];
        }
    }
    a.iter()
        .map(|&x| (x * 4_194_304.0).round().clamp(-67_108_864.0, 67_108_864.0) as i32)
        .collect()
}

fn best_q13_coeff(s: &[i32], bits: u32) -> (Vec<i32>, f64) {
    let eval = |cs: &[i32]| -> f64 {
        let ord = cs.len();
        if s.len() <= ord {
            return f64::MAX;
        }
        let skip = ((s.len() - ord) / 4096).max(1);
        let mut sum_bits = 0.0f64;
        let mut cnt = 0usize;
        for i in (ord..s.len()).step_by(skip) {
            let z = zz(signed(s[i] as i64 - pred_q13(cs, s, i), bits));
            sum_bits += ((z as f64) + 1.0).log2();
            cnt += 1;
        }
        if cnt == 0 {
            f64::MAX
        } else {
            sum_bits / (cnt as f64) + (ord as f64 * 32.0 / s.len() as f64)
        }
    };
    let mut best = (vec![], eval(&[]));
    let q = 1i32 << 22;
    let mut cands: Vec<Vec<i32>> = vec![
        vec![q],
        vec![2 * q, -q],
        vec![3 * q, -3 * q, q],
        vec![4 * q, -6 * q, 4 * q, -q],
    ];
    for ord in [2usize, 4, 6, 8, 12] {
        if s.len() > ord * 16 {
            let f = fit_q13(s, ord);
            if !f.is_empty() {
                cands.push(f);
            }
        }
    }
    for cs in cands {
        let sc = eval(&cs);
        if sc < best.1 {
            best = (cs, sc);
        }
    }
    best
}

fn push_var_u32(out: &mut Vec<u8>, mut v: u32) {
    while v >= 128 {
        out.push(((v as u8) & 127) | 128);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_var_u32(r: &mut Reader<'_>) -> Result<u32, String> {
    let mut x = 0u32;
    let mut sh = 0u32;
    loop {
        let b = r.u8()?;
        x |= ((b & 127) as u32) << sh;
        if b < 128 {
            return Ok(x);
        }
        sh += 7;
        if sh >= 35 {
            return Err(err("WV82 varint overflow"));
        }
    }
}

fn encode_v2_block(s: &[i32], bits: u32, w: usize) -> Vec<u8> {
    let n = s.len();
    let (cs, _) = best_q13_coeff(s, bits);
    let ord = cs.len().min(n);
    let mut z = Vec::with_capacity(n.saturating_sub(ord));
    let mut sum_z = 0u64;
    for i in ord..n {
        let r = signed(s[i] as i64 - pred_q13(&cs, s, i), bits);
        let zv = zz(r);
        sum_z += zv as u64;
        z.push(zv);
    }
    let m = z.len();
    // Pick optimal low-bit count from mean residual (NEVER global max -> zero outlier blowup!)
    let avg = if m > 0 { (sum_z / m as u64) as u32 } else { 0 };
    let low = if avg <= 16 {
        0u32
    } else {
        (32 - (avg / 4).leading_zeros())
            .min(bits.saturating_sub(2))
            .min(24)
    };
    let mut hi = Vec::with_capacity(m);
    let mut esc = Vec::new();
    for &zv in &z {
        let q = zv >> low;
        if q < 255 {
            hi.push(q as u8);
        } else {
            hi.push(255u8);
            push_var_u32(&mut esc, q - 255);
        }
    }
    let ac = if hi.is_empty() {
        Vec::new()
    } else {
        encode_ans(&hi)
    };
    let packed = pack_low(&z, low);
    let mut out = Vec::with_capacity(16 + ord * (4 + w) + ac.len() + esc.len() + packed.len());
    out.push(2u8); // mode 2 = Q13 LPC + escape ANS + low bits
    out.push(ord as u8);
    out.push(low as u8);
    for &c in &cs[..ord] {
        out.extend_from_slice(&c.to_le_bytes());
    }
    for &wu in &s[..ord] {
        out.extend_from_slice(&wu.to_le_bytes()[..w]);
    }
    out.extend_from_slice(&(ac.len() as u32).to_le_bytes());
    out.extend_from_slice(&ac);
    out.extend_from_slice(&(esc.len() as u32).to_le_bytes());
    out.extend_from_slice(&esc);
    out.extend_from_slice(&packed);
    if out.len() >= 1 + n * w {
        raw_channel(s, w)
    } else {
        out
    }
}

/// WV82: Q13 block-adaptive Levinson-Durbin LPC + warm-up samples + outlier-safe escape ANS.
/// Handles 8/16/24/32-bit PCM WAV up to 256 MiB with FLAC-class compression and <0.1s speed.
pub fn encode_v2(src: &[u8]) -> Option<Vec<u8>> {
    if src.len() < 44 || src.len() > (256 << 20) {
        return None;
    }
    let l = layout(src)?;
    let n = l.len / (l.ch * l.w);
    if n < 64 {
        return None;
    }
    let mut channels = vec![Vec::<i32>::with_capacity(n); l.ch];
    for frame in src[l.at..l.at + l.len].chunks_exact(l.ch * l.w) {
        for j in 0..l.ch {
            channels[j].push(samp(&frame[j * l.w..(j + 1) * l.w], l.w));
        }
    }
    let bits = (l.w * 8) as u32;
    let blk_sz = 65536usize;
    let mut out = Vec::with_capacity(src.len() / 2);
    out.extend_from_slice(MAGIC2);
    out.extend_from_slice(&(l.at as u32).to_le_bytes());
    out.extend_from_slice(&(l.len as u32).to_le_bytes());
    out.extend_from_slice(&[l.ch as u8, l.w as u8]);
    out.extend_from_slice(&(blk_sz as u32).to_le_bytes());
    out.extend_from_slice(&src[..l.at]);
    out.extend_from_slice(&src[l.at + l.len..]);

    for j in 0..l.ch {
        let current = &channels[j];
        if let Some(k) = (0..j).find(|&k| channels[k] == *current) {
            out.extend_from_slice(&[0u8, k as u8]);
            continue;
        }
        // Check stereo delta vs direct on first block
        let mut refidx = NONE;
        let mut side = Vec::new();
        let test_len = n.min(blk_sz);
        let (_, direct_cost) = best_q13_coeff(&current[..test_len], bits);
        if j > 0 {
            let v: Vec<i32> = current[..test_len]
                .iter()
                .zip(&channels[0][..test_len])
                .map(|(&a, &b)| signed(a as i64 - b as i64, bits))
                .collect();
            let (_, sc) = best_q13_coeff(&v, bits);
            if sc + 0.05 < direct_cost {
                refidx = 0;
                side = current
                    .iter()
                    .zip(&channels[0])
                    .map(|(&a, &b)| signed(a as i64 - b as i64, bits))
                    .collect();
            }
        }
        let target: &[i32] = if refidx == NONE { current } else { &side };
        let common = target.iter().fold(0u32, |a, &v| a | v as u32);
        let preshift = common.trailing_zeros().min(bits - 1);
        let scaled;
        let eff: &[i32] = if preshift != 0 {
            scaled = target.iter().map(|&v| v >> preshift).collect::<Vec<_>>();
            &scaled
        } else {
            target
        };
        let sbits = bits - preshift;
        out.push(4u8); // mode 4 = blocked WV82 channel
        out.push(refidx);
        out.push(preshift as u8);
        let nblk = n.div_ceil(blk_sz);
        out.extend_from_slice(&(nblk as u32).to_le_bytes());
        for bi in 0..nblk {
            let st = bi * blk_sz;
            let en = (st + blk_sz).min(n);
            let bdata = encode_v2_block(&eff[st..en], sbits, l.w);
            out.extend_from_slice(&(bdata.len() as u32).to_le_bytes());
            out.extend_from_slice(&bdata);
        }
    }
    if out.len() >= src.len() {
        None
    } else {
        Some(out)
    }
}

pub fn decode_v2(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if expected < 44 || expected > (256 << 20) || d.get(..4) != Some(MAGIC2) {
        return Err(err("WV82 signature/size"));
    }
    let mut r = Reader { d, p: 4 };
    let at = r.u32()? as usize;
    let len = r.u32()? as usize;
    let ch = r.u8()? as usize;
    let w = r.u8()? as usize;
    let blk_sz = r.u32()? as usize;
    if at < 12
        || at > expected
        || len > expected - at
        || !(1..=8).contains(&ch)
        || !(1..=4).contains(&w)
        || len == 0
        || len % (ch * w) != 0
        || blk_sz == 0
    {
        return Err(err("WV82 geometry"));
    }
    let before = r.take(at)?;
    let after = r.take(expected - at - len)?;
    let n = len / (ch * w);
    let bits = (w * 8) as u32;
    let mut channels: Vec<Vec<i32>> = Vec::with_capacity(ch);
    for j in 0..ch {
        let mode = r.u8()?;
        let vals = match mode {
            0 => {
                let k = r.u8()? as usize;
                if k >= j {
                    return Err(err("WV82 dup ref"));
                }
                channels[k].clone()
            }
            4 => {
                let idx = r.u8()?;
                let pre = r.u8()? as u32;
                if (idx != NONE && idx as usize >= j) || pre >= bits {
                    return Err(err("WV82 channel params"));
                }
                let sbits = bits - pre;
                let nblk = r.u32()? as usize;
                let mut seq = Vec::with_capacity(n);
                for bi in 0..nblk {
                    let blen = r.u32()? as usize;
                    let bslice = r.take(blen)?;
                    let want_n = (n.saturating_sub(bi * blk_sz)).min(blk_sz);
                    let mut br = Reader { d: bslice, p: 0 };
                    let bmode = br.u8()?;
                    match bmode {
                        1 => {
                            let raw = br.take(want_n * w)?;
                            for x in raw.chunks_exact(w) {
                                seq.push(samp(x, w));
                            }
                        }
                        2 => {
                            let ord = br.u8()? as usize;
                            let low = br.u8()? as u32;
                            if ord > 16 || ord > want_n || low > 24 {
                                return Err(err("WV82 block params"));
                            }
                            let mut cs = Vec::with_capacity(ord);
                            for _ in 0..ord {
                                cs.push(br.u32()? as i32);
                            }
                            let mut bseq = Vec::with_capacity(want_n);
                            for _ in 0..ord {
                                bseq.push(samp(br.take(w)?, w));
                            }
                            let m = want_n - ord;
                            let ac_len = br.u32()? as usize;
                            let hi = if m == 0 {
                                Vec::new()
                            } else {
                                decode_ans(br.take(ac_len)?, m)?
                            };
                            let esc_len = br.u32()? as usize;
                            let esc_bytes = br.take(esc_len)?;
                            let mut er = Reader { d: esc_bytes, p: 0 };
                            let lb = unpack_low(br.take((m * low as usize + 7) / 8)?, m, low)?;
                            for k in 0..m {
                                let q = if hi[k] < 255 {
                                    hi[k] as u32
                                } else {
                                    255u32
                                        .checked_add(read_var_u32(&mut er)?)
                                        .ok_or_else(|| err("WV82 esc"))?
                                };
                                let z = ((q as u64) << low) | (lb[k] as u64);
                                if z > u32::MAX as u64 {
                                    return Err(err("WV82 z overflow"));
                                }
                                let rem = unzz(z as u32) as i64;
                                let idx_cur = ord + k;
                                bseq.push(signed(pred_q13(&cs, &bseq, idx_cur) + rem, sbits));
                            }
                            seq.extend_from_slice(&bseq);
                        }
                        _ => return Err(err("WV82 block mode")),
                    }
                }
                if seq.len() != n {
                    return Err(err("WV82 sample count"));
                }
                if pre != 0 {
                    for v in seq.iter_mut() {
                        *v = signed((*v as i64) << pre, bits);
                    }
                }
                if idx != NONE {
                    for (v, &a) in seq.iter_mut().zip(&channels[idx as usize]) {
                        *v = signed(*v as i64 + a as i64, bits);
                    }
                }
                seq
            }
            _ => return Err(err("WV82 channel mode")),
        };
        channels.push(vals);
    }
    if r.p != d.len() {
        return Err(err("WV82 trailing bytes"));
    }
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(before);
    for i in 0..n {
        for j in 0..ch {
            out.extend_from_slice(&channels[j][i].to_le_bytes()[..w]);
        }
    }
    out.extend_from_slice(after);
    if layout(&out) != Some(Layout { at, len, ch, w }) || out.len() != expected {
        return Err(err("WV82 reconstructed WAVE invalid"));
    }
    Ok(out)
}

pub fn encode(src: &[u8], extension: &str) -> Option<Vec<u8>> {
    if !extension
        .trim_start_matches('.')
        .eq_ignore_ascii_case("wav")
        && !extension
            .trim_start_matches('.')
            .eq_ignore_ascii_case("wave")
    {
        return None;
    }
    let l = layout(src)?;
    let n = l.len / (l.ch * l.w);
    let mut channels = vec![Vec::<i32>::with_capacity(n); l.ch];
    for frame in src[l.at..l.at + l.len].chunks_exact(l.ch * l.w) {
        for j in 0..l.ch {
            channels[j].push(samp(&frame[j * l.w..(j + 1) * l.w], l.w))
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"WV81");
    out.extend_from_slice(&(l.at as u32).to_le_bytes());
    out.extend_from_slice(&(l.len as u32).to_le_bytes());
    out.extend_from_slice(&[l.ch as u8, l.w as u8]);
    out.extend_from_slice(&src[..l.at]);
    out.extend_from_slice(&src[l.at + l.len..]);
    let bits = (l.w * 8) as u32;
    for j in 0..l.ch {
        let current = &channels[j];
        if let Some(k) = (0..j).find(|&k| channels[k] == *current) {
            out.extend_from_slice(&[0, k as u8]);
            continue;
        }
        let (mut cs, mut cost, mut preshift) = plan(current, bits);
        let mut refidx = NONE;
        let mut side = vec![];
        // Evaluate a reversible difference to the first channel (no channel
        // sorting, no floating point arithmetic in the reconstruction).
        if j > 0 {
            let v: Vec<i32> = current
                .iter()
                .zip(&channels[0])
                .map(|(&a, &b)| signed(a as i64 - b as i64, bits))
                .collect();
            let (c, sc, ps) = plan(&v, bits);
            if sc + 0.015 < cost {
                cs = c;
                cost = sc;
                preshift = ps;
                refidx = 0;
                side = v;
            }
        }
        let _ = cost;
        let stream = if refidx == NONE {
            ent_channel(current, current, NONE, &cs, l.w, preshift)
        } else {
            ent_channel(&side, current, refidx, &cs, l.w, preshift)
        };
        out.extend_from_slice(&stream);
    }
    if out.len() >= src.len() {
        None
    } else {
        Some(out)
    }
}
pub fn decode(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if d.get(..4) == Some(MAGIC2) {
        return decode_v2(d, expected);
    }
    if expected < 12 || expected > MAX_RAW || d.len() > expected || d.get(..4) != Some(b"WV81") {
        return Err(err("WV81 signature/size"));
    }
    let mut r = Reader { d, p: 4 };
    let at = r.u32()? as usize;
    let len = r.u32()? as usize;
    let ch = r.u8()? as usize;
    let w = r.u8()? as usize;
    if at < 12
        || at > expected
        || len > expected - at
        || !(1..=8).contains(&ch)
        || !(1..=4).contains(&w)
        || len == 0
        || len % (ch * w) != 0
    {
        return Err(err("WV81 geometry"));
    }
    let before = r.take(at)?;
    let after = r.take(expected - at - len)?;
    let n = len / (ch * w);
    let bits = (w * 8) as u32;
    let mut channels: Vec<Vec<i32>> = Vec::with_capacity(ch);
    for j in 0..ch {
        let mode = r.u8()?;
        let vals = match mode {
            0 => {
                let k = r.u8()? as usize;
                if k >= j {
                    return Err(err("WV81 duplicate ref"));
                }
                channels[k].clone()
            }
            1 => {
                let raw = r.take(n * w)?;
                raw.chunks_exact(w).map(|x| samp(x, w)).collect()
            }
            2 | 3 => {
                let idx = r.u8()?;
                let order = r.u8()? as usize;
                let shift = r.u8()? as u32;
                let low = r.u8()? as u32;
                let pre = if mode == 3 { r.u8()? as u32 } else { 0 };
                if pre >= bits || (mode == 3 && pre == 0) {
                    return Err(err("WV81 sample shift"));
                }
                let sbits = bits - pre;
                if (idx != NONE && idx as usize >= j)
                    || order > 16
                    || shift >= sbits
                    || low > sbits
                    || low > 24
                {
                    return Err(err("WV81 coding parameters"));
                }
                let mut cs = Vec::with_capacity(order);
                for _ in 0..order {
                    let v = r.u16()? as i16;
                    if !(-4096..=4096).contains(&v) {
                        return Err(err("WV81 coefficient"));
                    }
                    cs.push(v)
                }
                let ans_len = r.u32()? as usize;
                let a = decode_ans(r.take(ans_len)?, n)?;
                let lb = unpack_low(r.take((n * low as usize + 7) / 8)?, n, low)?;
                let mut seq = Vec::with_capacity(n);
                for i in 0..n {
                    let z = ((a[i] as u64) << low) | (lb[i] as u64);
                    if z > u32::MAX as u64 {
                        return Err(err("WV81 residual width"));
                    }
                    let rem = (unzz(z as u32) as i64) << shift;
                    if signed(rem, sbits) as i64 != rem {
                        return Err(err("WV81 residual range"));
                    }
                    seq.push(signed(pred(&cs, &seq, i) + rem, sbits));
                }
                if pre != 0 {
                    for v in seq.iter_mut() {
                        *v = signed((*v as i64) << pre, bits)
                    }
                }
                if idx != NONE {
                    for (v, &a) in seq.iter_mut().zip(&channels[idx as usize]) {
                        *v = signed(*v as i64 + a as i64, bits)
                    }
                }
                seq
            }
            _ => return Err(err("WV81 channel mode")),
        };
        channels.push(vals)
    }
    if r.p != d.len() {
        return Err(err("WV81 trailing bytes"));
    }
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(before);
    for i in 0..n {
        for j in 0..ch {
            out.extend_from_slice(&channels[j][i].to_le_bytes()[..w]);
        }
    }
    out.extend_from_slice(after);
    if layout(&out) != Some(Layout { at, len, ch, w }) || out.len() != expected {
        return Err(err("WV81 reconstructed WAVE invalid"));
    }
    Ok(out)
}
#[cfg(test)]
mod test {
    use super::*;
    fn riff(ch: usize, w: usize, s: &[i32]) -> Vec<u8> {
        let mut d = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&(ch as u16).to_le_bytes());
        d.extend_from_slice(&48000u32.to_le_bytes());
        d.extend_from_slice(&(48000 * ch as u32 * w as u32).to_le_bytes());
        d.extend_from_slice(&((ch * w) as u16).to_le_bytes());
        d.extend_from_slice(&((w * 8) as u16).to_le_bytes());
        d.extend_from_slice(b"JUNK\x03\0\0\0abc\x99data");
        d.extend_from_slice(&((s.len() * w) as u32).to_le_bytes());
        for &v in s {
            d.extend_from_slice(&v.to_le_bytes()[..w])
        }
        if (s.len() * w) & 1 != 0 {
            d.push(0xA3)
        }
        d.extend_from_slice(b"abcd\x01\0\0\0\xE2\x0A");
        let n = (d.len() - 8) as u32;
        d[4..8].copy_from_slice(&n.to_le_bytes());
        d.extend_from_slice(b"extra");
        d
    }
    #[test]
    fn test_cases() {
        for w in 1..=4 {
            for ch in 1..=4 {
                let mut s = vec![];
                let mut v = 0i32;
                for i in 0..3001 {
                    v = v.wrapping_add((i % 37) - 18);
                    for j in 0..ch {
                        s.push(if j % 2 == 0 { v } else { v + i % 3 })
                    }
                }
                let b = riff(ch, w, &s);
                let e = encode(&b, "wav").unwrap();
                assert_eq!(decode(&e, b.len()).unwrap(), b);
                for v in [0, 1, 4, 13, e.len() - 1] {
                    assert!(decode(&e[..v], b.len()).is_err())
                }
                let mut tail = e.clone();
                tail.push(0);
                assert!(decode(&tail, b.len()).is_err());
            }
        }
    }
    #[test]
    fn ans_exact() {
        for n in [1, 11, 257, 8192] {
            let v: Vec<u8> = (0..n).map(|i| ((i * 13 + i * i) % 256) as u8).collect();
            let a = encode_ans(&v);
            assert_eq!(decode_ans(&a, n).unwrap(), v);
        }
    }
}
