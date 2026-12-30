// PGO1: deterministic operand separation on normalized executable lanes.
// No execution and no disassembler dependency. A reversible byte scanner
// classifies only opcode prefixes; no operand-based decision is used.
use super::{le32, p32, CAP, NLANE, R};
// Operand literal predictor. Keep the existing mode-5 grammar and
// skeleton, but swap a predicted word with zero or a predicted near-word
// bucket with the low numeric bucket. Unlike a full delta transform,
// unrelated values stay byte-identical except the necessary collision
// interval; repeat targets become runs of zeros. The decoder maintains
// the same table using reconstructed values. No per-value tags are added.
#[inline]
fn predictive_mode(mode: u8) -> bool {
    matches!(mode, 17..=20)
}
// PGO1 lane permutation; fixed group mode, identical lane geometry.
// A trailing one-byte plane retains repeating 24-bit operand signatures
// while isolating high/sign bytes. No per-operand tags or value transforms.
#[inline]
fn plane_mode(m: u8) -> bool {
    matches!(m, 21..=24)
}
#[inline]
fn mode_class(mode: u8) -> u8 {
    if predictive_mode(mode) || plane_mode(mode) {
        5
    } else {
        mode
    }
}
#[inline]
fn interleave_width(mode: u8, c: usize) -> usize {
    match mode {
        21 => 3, // all channels, high byte isolated
        22 => {
            if matches!(c, 2 | 3) {
                3
            } else {
                4
            }
        } // only Jcc and RIP
        23 => 2, // contiguous low16, separate high-byte planes
        24 => 1, // all bytes independent
        1 | 2 | 4 => 1,
        _ => 4,
    }
}
#[cfg(test)]
#[inline]
fn lane_index(i: usize, k: usize, n: usize, w: usize) -> usize {
    if k < w {
        i * w + k
    } else {
        k * n + i
    }
}
#[inline]
fn predictor_enabled(mode: u8, c: usize) -> bool {
    predictive_mode(mode) && (mode != 18 || matches!(c, 0 | 3))
}
#[inline]
fn context_key(s: &[u8], mode: u8) -> usize {
    let n = s.len();
    let w = if mode == 19 && n >= 2 {
        u16::from_le_bytes(s[n - 2..].try_into().unwrap()) as u32
    } else if n >= 4 {
        u32::from_le_bytes(s[n - 4..].try_into().unwrap())
    } else {
        s.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x))
    };
    ((w.wrapping_mul(0x9e37_79b1)) >> 20) as usize
}
struct OperandPredictor {
    words: Vec<u32>,
    mode: u8,
}
impl OperandPredictor {
    fn new(mode: u8) -> Self {
        Self {
            words: vec![0; 4 * 4096],
            mode,
        }
    }
    #[inline]
    fn apply(&mut self, context: &[u8], c: usize, x: u32, inverse: bool) -> u32 {
        if !predictor_enabled(self.mode, c) {
            return x;
        }
        let idx = c * 4096 + context_key(context, self.mode);
        let p = self.words[idx];
        let y = match self.mode {
            17 | 18 => {
                if x == p {
                    0
                } else if x == 0 {
                    p
                } else {
                    x
                }
            }
            19 | 20 => {
                let mask = if self.mode == 19 { 0xfffu32 } else { 0xffu32 };
                let high = p & !mask;
                if x & !mask == high {
                    x ^ p
                } else if x <= mask {
                    x ^ p
                } else {
                    x
                }
            }
            _ => x,
        };
        self.words[idx] = if inverse { y } else { x };
        y
    }
}
pub(super) fn default_mode() -> u8 {
    if let Some(x) = std::env::var("ASYM_PE_OPERAND_PLANE")
        .ok()
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|x| (1..=4).contains(x))
    {
        return x + 20;
    }
    std::env::var("ASYM_PE_OPERAND_PREDICT")
        .ok()
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|v| (1..=4).contains(v))
        .map(|x| x + 16)
        .unwrap_or(5)
}
#[inline(always)]
fn class(s: &[u8], rem: usize, x64: bool, mode: u8) -> Option<(usize, usize)> {
    let mode = mode_class(mode);
    if rem >= 5 && matches!(*s.first()?, 0xe8 | 0xe9) {
        return Some((
            1,
            if matches!(mode, 7 | 8 | 13) {
                0
            } else {
                usize::from(s[0] == 0xe9)
            },
        ));
    }
    if !matches!(mode, 4 | 6)
        && rem >= 6
        && s.first() == Some(&0x0f)
        && s.get(1).is_some_and(|v| (0x80..=0x8f).contains(v))
    {
        return Some((2, if matches!(mode, 7 | 8 | 13) { 0 } else { 2 }));
    }
    if !x64 || !matches!(mode, 2 | 5 | 8 | 10) {
        return None;
    }
    let mut p = 0;
    for _ in 0..3 {
        if matches!(*s.get(p)?, 0x40..=0x4f | 0x66 | 0xf2 | 0xf3) {
            p += 1
        } else {
            break;
        }
    }
    if rem < p + 6 {
        return None;
    }
    let op = *s.get(p)?;
    let m = if op == 0x0f {
        if rem < p + 7
            || !matches!(
                *s.get(p + 1)?,
                0xb6 | 0xb7 | 0xbe | 0xbf | 0x10 | 0x11 | 0x28 | 0x29 | 0x6f | 0x7f
            )
        {
            return None;
        }
        p + 2
    } else {
        if !matches!(
            op,
            0x8b | 0x8d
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
        ) {
            return None;
        }
        p + 1
    };
    if *s.get(m)? & 0xc7 == 5 {
        Some((m + 1, if mode == 8 { 0 } else { 3 }))
    } else {
        None
    }
}
fn geometry(d: &[u8], n: usize) -> Option<(usize, [usize; NLANE])> {
    if d.len() < 8 || le32(d, 4)? as usize != n {
        return None;
    }
    let mut p = 8;
    let mut totals = [0usize; NLANE];
    for _ in 0..n {
        if d.len() - p < 6 {
            return None;
        }
        let kind = d[p];
        let len = le32(d, p + 1)? as usize;
        let count = d[p + 5] as usize;
        p += 6;
        if kind > 3 || len == 0 || count == 0 || count > 200 || d.len() - p < count * 5 {
            return None;
        }
        let mut sum = 0usize;
        for _ in 0..count {
            let lane = d[p] as usize;
            let z = le32(d, p + 1)? as usize;
            p += 5;
            if lane >= NLANE || z == 0 || z > CAP {
                return None;
            }
            totals[lane] = totals[lane].checked_add(z)?;
            sum = sum.checked_add(z)?
        }
        if sum != len {
            return None;
        }
    }
    Some((p, totals))
}
fn separate(d: &[u8], x64: bool, mode: u8) -> Option<Vec<u8>> {
    separate_impl(d, x64, mode, crate::pegroup::pyd_fast())
}
fn separate_impl(d: &[u8], x64: bool, mode: u8, fast: bool) -> Option<Vec<u8>> {
    if mode == 5 {
        separate_tuned::<5>(d, x64, mode, fast)
    } else {
        separate_tuned::<0>(d, x64, mode, fast)
    }
}
fn separate_tuned<const MODE: u8>(d: &[u8], x64: bool, mode: u8, fast: bool) -> Option<Vec<u8>> {
    let mode = if MODE == 0 { mode } else { MODE };
    let mut skeleton = Vec::with_capacity(d.len());
    let mut channels: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
    let mut pred = predictive_mode(mode).then(|| OperandPredictor::new(mode));
    let mut p = 0;
    let mut scanner = fast.then(|| {
        if MODE == 5 {
            crate::scanbyte::Scan::operand5(x64)
        } else {
            crate::scanbyte::Scan::new(x64 && matches!(mode_class(mode), 2 | 5 | 8 | 10))
        }
    });
    while p < d.len() {
        if let Some(scan) = scanner.as_mut() {
            let q = scan.next(d, p, d.len());
            if q > p {
                skeleton.extend_from_slice(&d[p..q]);
                p = q;
                continue;
            }
        }
        if let Some((k, c)) = class(&d[p..], d.len() - p, x64, mode) {
            skeleton.extend_from_slice(&d[p..p + k]);
            if let Some(m) = pred.as_mut() {
                let x = u32::from_le_bytes(d[p + k..p + k + 4].try_into().unwrap());
                channels[c].extend_from_slice(&m.apply(&skeleton, c, x, false).to_le_bytes())
            } else {
                channels[c].extend_from_slice(&d[p + k..p + k + 4]);
            }
            p += k + 4
        } else {
            skeleton.push(d[p]);
            p += 1
        }
    }
    let count: usize = channels.iter().map(|x| x.len() / 4).sum();
    if count < 32 {
        return None;
    }
    let mut out = Vec::with_capacity(d.len() + 17);
    out.push(mode);
    for c in &channels {
        p32(&mut out, c.len() / 4)
    }
    out.extend(skeleton);
    for (ci, mut c) in channels.into_iter().enumerate() {
        if matches!(mode, 9 | 10) {
            let mut prev = 0u32;
            for v in c.chunks_exact_mut(4) {
                let x = u32::from_le_bytes(v.try_into().unwrap());
                v.copy_from_slice(&x.wrapping_sub(prev).to_le_bytes());
                prev = x;
            }
        }
        let w = interleave_width(mode, ci);
        if w == 4 {
            out.extend_from_slice(&c)
        } else {
            for v in c.chunks_exact(4) {
                out.extend_from_slice(&v[..w])
            }
            for k in w..4 {
                out.extend(c.iter().skip(k).step_by(4).copied())
            }
        }
    }
    Some(out)
}
fn join(b: &[u8], n: usize, x64: bool) -> R<Vec<u8>> {
    join_impl(
        b,
        n,
        x64,
        std::env::var_os("ASYM_PE_SCAN_FAST").as_deref() != Some(std::ffi::OsStr::new("0")),
    )
}
fn join_impl(b: &[u8], n: usize, x64: bool, scan: bool) -> R<Vec<u8>> {
    if b.first() == Some(&5) {
        join_tuned::<5>(b, n, x64, scan)
    } else {
        join_tuned::<0>(b, n, x64, scan)
    }
}
fn join_tuned<const MODE: u8>(b: &[u8], n: usize, x64: bool, scan: bool) -> R<Vec<u8>> {
    if b.len() < 17 || b.len() != n.checked_add(17).ok_or("PGO length")? {
        return Err("PGO lane length".into());
    }
    let mode = if MODE == 0 {
        b[0]
    } else {
        if b[0] != MODE {
            return Err("PGO specialized mode".into());
        }
        MODE
    };
    if !(1..=10).contains(&mode) && !predictive_mode(mode) && !plane_mode(mode) {
        return Err("PGO lane mode".into());
    }
    let mut counts = [0usize; 4];
    for i in 0..4 {
        counts[i] = le32(b, 1 + i * 4).ok_or("PGO count")? as usize
    }
    let total = counts
        .iter()
        .try_fold(0usize, |a, &v| a.checked_add(v))
        .ok_or("PGO count overflow")?;
    if total > n / 4 {
        return Err("PGO operand count".into());
    }
    let sk = n - total * 4;
    let skeleton = &b[17..17 + sk];
    let mut at = 17 + sk;
    let mut channels: [&[u8]; 4] = [&[]; 4];
    for i in 0..4 {
        let z = counts[i] * 4;
        channels[i] = &b[at..at + z];
        at += z
    }
    let widths = std::array::from_fn::<_, 4, _>(|c| interleave_width(mode, c));
    let mut cs = [0usize; 4];
    let mut prev = [0u32; 4];
    let mut p = 0;
    let mut out = Vec::with_capacity(n);
    let mut pred = predictive_mode(mode).then(|| OperandPredictor::new(mode));
    let mut scanner = scan.then(|| {
        if MODE == 5 {
            crate::scanbyte::Scan::operand5(x64)
        } else {
            crate::scanbyte::Scan::new(x64 && matches!(mode_class(mode), 2 | 5 | 8 | 10))
        }
    });
    while out.len() < n {
        if p >= skeleton.len() {
            return Err("PGO truncated skeleton".into());
        }
        if let Some(scanner) = scanner.as_mut() {
            let q = scanner.next(skeleton, p, skeleton.len());
            if q > p {
                let run = q - p;
                if run > n - out.len() {
                    return Err("PGO skeleton overflow".into());
                }
                out.extend_from_slice(&skeleton[p..q]);
                p = q;
                continue;
            }
        }
        if let Some((k, c)) = class(&skeleton[p..], n - out.len(), x64, mode) {
            if k > skeleton.len() - p || cs[c] >= counts[c] {
                return Err("PGO operand geometry".into());
            }
            out.extend_from_slice(&skeleton[p..p + k]);
            p += k;
            let i = cs[c];
            let mut v = [0u8; 4];
            let w = widths[c];
            let lane = channels[c];
            match w {
                4 => v.copy_from_slice(&lane[i * 4..i * 4 + 4]),
                3 => {
                    v[..3].copy_from_slice(&lane[i * 3..i * 3 + 3]);
                    v[3] = lane[3 * counts[c] + i]
                }
                2 => {
                    v[..2].copy_from_slice(&lane[i * 2..i * 2 + 2]);
                    v[2] = lane[2 * counts[c] + i];
                    v[3] = lane[3 * counts[c] + i]
                }
                _ => {
                    for k in 0..4 {
                        v[k] = lane[k * counts[c] + i]
                    }
                }
            }
            if matches!(mode, 9 | 10) {
                let x = u32::from_le_bytes(v).wrapping_add(prev[c]);
                prev[c] = x;
                v = x.to_le_bytes()
            }
            if let Some(m) = pred.as_mut() {
                v = m
                    .apply(&skeleton[..p], c, u32::from_le_bytes(v), true)
                    .to_le_bytes()
            }
            out.extend_from_slice(&v);
            cs[c] += 1
        } else {
            out.push(skeleton[p]);
            p += 1
        }
    }
    if p != skeleton.len() || cs != counts || out.len() != n {
        return Err("PGO lane terminal".into());
    }
    Ok(out)
}
// PGO2: encode each normalized operand using its minimal byte width.
// Width codes form a separate two-bit lane; zeros/sign extension are exact.
fn width(x: u32, signed: bool) -> usize {
    if signed {
        let x = x as i32;
        if (-128..=127).contains(&x) {
            1
        } else if (-32768..=32767).contains(&x) {
            2
        } else if (-8388608..=8388607).contains(&x) {
            3
        } else {
            4
        }
    } else if x <= 0xff {
        1
    } else if x <= 0xffff {
        2
    } else if x <= 0xffffff {
        3
    } else {
        4
    }
}
fn separate_width(d: &[u8], x64: bool, mode: u8) -> Option<Vec<u8>> {
    let mut sk = Vec::with_capacity(d.len());
    let mut vals: [Vec<u32>; 4] = std::array::from_fn(|_| Vec::new());
    let mut p = 0;
    while p < d.len() {
        if let Some((k, c)) = class(&d[p..], d.len() - p, x64, mode) {
            sk.extend_from_slice(&d[p..p + k]);
            vals[c].push(u32::from_le_bytes(d[p + k..p + k + 4].try_into().ok()?));
            p += k + 4
        } else {
            sk.push(d[p]);
            p += 1
        }
    }
    let total: usize = vals.iter().map(Vec::len).sum();
    if total < 32 {
        return None;
    }
    let mut out = Vec::with_capacity(d.len());
    out.push(mode);
    p32(&mut out, sk.len());
    for c in &vals {
        p32(&mut out, c.len())
    }
    out.extend(sk);
    for mut c in vals {
        if mode == 14 {
            let mut prev = 0;
            for x in &mut c {
                let v = *x;
                *x = v.wrapping_sub(prev);
                prev = v
            }
        }
        let mut flags = vec![0u8; c.len().div_ceil(4)];
        let mut body = Vec::new();
        for (i, x) in c.into_iter().enumerate() {
            let n = width(x, matches!(mode, 12 | 14));
            flags[i / 4] |= ((n - 1) as u8) << (2 * (i % 4));
            body.extend_from_slice(&x.to_le_bytes()[..n])
        }
        out.extend(flags);
        out.extend(body)
    }
    (out.len() < d.len() + 17).then_some(out)
}
fn join_width(b: &[u8], n: usize, x64: bool) -> R<Vec<u8>> {
    join_width_impl(
        b,
        n,
        x64,
        std::env::var_os("ASYM_PE_SCAN_FAST").as_deref() != Some(std::ffi::OsStr::new("0")),
    )
}
fn join_width_impl(b: &[u8], n: usize, x64: bool, scan: bool) -> R<Vec<u8>> {
    if b.len() < 21 {
        return Err("PGO2 lane header".into());
    }
    let mode = b[0];
    if !(11..=14).contains(&mode) {
        return Err("PGO2 mode".into());
    }
    let sk = le32(b, 1).ok_or("PGO2 skeleton")? as usize;
    let mut cs = [0usize; 4];
    for i in 0..4 {
        cs[i] = le32(b, 5 + i * 4).ok_or("PGO2 count")? as usize
    }
    let count = cs
        .iter()
        .try_fold(0usize, |a, &x| a.checked_add(x))
        .ok_or("PGO2 count overflow")?;
    if count > n / 4 || sk != n - count * 4 || sk > b.len() - 21 {
        return Err("PGO2 geometry".into());
    }
    let skeleton = &b[21..21 + sk];
    let mut at = 21 + sk;
    let mut channels: [Vec<u32>; 4] = std::array::from_fn(|_| Vec::new());
    for i in 0..4 {
        let k = cs[i].div_ceil(4);
        let flags = b
            .get(at..at.checked_add(k).ok_or("PGO2 flag bounds")?)
            .ok_or("PGO2 flags")?;
        at += k;
        if cs[i] % 4 != 0 && flags.last().is_some_and(|&v| v >> (2 * (cs[i] % 4)) != 0) {
            return Err("PGO2 padding".into());
        }
        let mut prev = 0u32;
        for j in 0..cs[i] {
            let w = 1 + ((flags[j / 4] >> (2 * (j % 4))) & 3) as usize;
            let v = b
                .get(at..at.checked_add(w).ok_or("PGO2 val bounds")?)
                .ok_or("PGO2 val")?;
            at += w;
            let mut x = [if matches!(mode, 12 | 14) && v[w - 1] & 128 != 0 {
                255
            } else {
                0
            }; 4];
            x[..w].copy_from_slice(v);
            let mut x = u32::from_le_bytes(x);
            if width(x, matches!(mode, 12 | 14)) != w {
                return Err("PGO2 noncanonical width".into());
            }
            if mode == 14 {
                x = x.wrapping_add(prev);
                prev = x
            }
            channels[i].push(x)
        }
    }
    if at != b.len() {
        return Err("PGO2 trailing value".into());
    }
    let mut out = Vec::with_capacity(n);
    let mut p = 0;
    let mut seen = [0usize; 4];
    let mut scanner = scan.then(|| crate::scanbyte::Scan::new(false));
    while out.len() < n {
        if p >= skeleton.len() {
            return Err("PGO2 skeleton truncated".into());
        }
        if let Some(scanner) = scanner.as_mut() {
            let q = scanner.next(skeleton, p, skeleton.len());
            if q > p {
                let run = q - p;
                if run > n - out.len() {
                    return Err("PGO2 skeleton overflow".into());
                }
                out.extend_from_slice(&skeleton[p..q]);
                p = q;
                continue;
            }
        }
        if let Some((k, c)) = class(&skeleton[p..], n - out.len(), x64, mode) {
            if k > skeleton.len() - p || seen[c] >= cs[c] {
                return Err("PGO2 operand bounds".into());
            }
            out.extend_from_slice(&skeleton[p..p + k]);
            p += k;
            out.extend_from_slice(&channels[c][seen[c]].to_le_bytes());
            seen[c] += 1
        } else {
            out.push(skeleton[p]);
            p += 1
        }
    }
    if p != skeleton.len() || seen != cs || out.len() != n {
        return Err("PGO2 lane terminal".into());
    }
    Ok(out)
}
pub(super) fn encode_width(d: &[u8], members: usize, mode: u8) -> Option<Vec<u8>> {
    if d.get(..4)? != b"PGS1" {
        return None;
    }
    let (p, totals) = geometry(d, members)?;
    if totals.iter().try_fold(p, |a, &v| a.checked_add(v))? != d.len() {
        return None;
    }
    let mut out = d[..p].to_vec();
    out[..4].copy_from_slice(b"PGO2");
    let mut off = p;
    let mut used = 0;
    for (i, n) in totals.into_iter().enumerate() {
        let s = &d[off..off + n];
        off += n;
        if matches!(i, 1 | 2) {
            if let Some(v) = separate_width(s, i == 2, mode) {
                out.push(1);
                p32(&mut out, v.len());
                out.extend(v);
                used += 1
            } else {
                out.push(0);
                out.extend_from_slice(s)
            }
        } else {
            out.extend_from_slice(s)
        }
    }
    if used == 0 || out.len() > CAP {
        return None;
    }
    Some(out)
}
pub(super) fn decode_width(d: &[u8], members: usize) -> R<Vec<u8>> {
    if d.get(..4) != Some(b"PGO2") {
        return Err("PGO2 header".into());
    }
    let (p, totals) = geometry(d, members).ok_or("PGO2 desc")?;
    let total = totals
        .iter()
        .try_fold(p, |a, &v| a.checked_add(v))
        .ok_or("PGO2 output")?;
    if total > CAP {
        return Err("PGO2 cap".into());
    }
    let mut out = d[..p].to_vec();
    out[..4].copy_from_slice(b"PGS1");
    let mut off = p;
    for (i, n) in totals.into_iter().enumerate() {
        let mode = if matches!(i, 1 | 2) {
            let q = *d.get(off).ok_or("PGO2 lane flag")?;
            off += 1;
            q
        } else {
            0
        };
        if mode > 1 {
            return Err("PGO2 flag".into());
        }
        let z = if mode == 1 {
            let z = le32(d, off).ok_or("PGO2 lane length")? as usize;
            off += 4;
            if z > n + 17 {
                return Err("PGO2 lane cap".into());
            }
            z
        } else {
            n
        };
        let end = off.checked_add(z).ok_or("PGO2 end")?;
        let b = d.get(off..end).ok_or("PGO2 truncated lane")?;
        if mode == 1 {
            out.extend(join_width(b, n, i == 2)?)
        } else {
            out.extend_from_slice(b)
        }
        off = end
    }
    if off != d.len() || out.len() != total {
        return Err("PGO2 terminal".into());
    }
    Ok(out)
}
pub(super) fn encode(d: &[u8], members: usize, mode: u8) -> Option<Vec<u8>> {
    if d.get(..4)? != b"PGS1" {
        return None;
    }
    let (p, totals) = geometry(d, members)?;
    if totals.iter().try_fold(p, |a, &v| a.checked_add(v))? != d.len() {
        return None;
    }
    let mut out = d[..p].to_vec();
    out[..4].copy_from_slice(b"PGO1");
    let mut off = p;
    let mut used = 0;
    for (i, n) in totals.into_iter().enumerate() {
        let s = &d[off..off + n];
        off += n;
        if matches!(i, 1 | 2) {
            if let Some(v) = separate(s, i == 2, mode) {
                out.push(1);
                out.extend(v);
                used += 1
            } else {
                out.push(0);
                out.extend_from_slice(s)
            }
        } else {
            out.extend_from_slice(s)
        }
    }
    if used == 0 || out.len() > CAP {
        return None;
    }
    Some(out)
}
pub(super) fn decode(d: &[u8], members: usize) -> R<Vec<u8>> {
    if d.get(..4) != Some(b"PGO1") {
        return Err("PGO header".into());
    }
    let (p, totals) = geometry(d, members).ok_or("PGO desc")?;
    let total = totals
        .iter()
        .try_fold(p, |a, &v| a.checked_add(v))
        .ok_or("PGO output size")?;
    if total > CAP {
        return Err("PGO cap".into());
    }
    let mut out = d[..p].to_vec();
    out[..4].copy_from_slice(b"PGS1");
    let mut off = p;
    for (i, n) in totals.into_iter().enumerate() {
        let mode = if matches!(i, 1 | 2) {
            let q = *d.get(off).ok_or("PGO lane flag")?;
            off += 1;
            q
        } else {
            0
        };
        if mode > 1 {
            return Err("PGO lane flag".into());
        }
        let z = n
            .checked_add(if mode == 1 { 17 } else { 0 })
            .ok_or("PGO lane overflow")?;
        let end = off.checked_add(z).ok_or("PGO bounds")?;
        let b = d.get(off..end).ok_or("PGO truncated lane")?;
        if mode == 1 {
            out.extend(join(b, n, i == 2)?)
        } else {
            out.extend_from_slice(b)
        }
        off = end
    }
    if off != d.len() || out.len() != total {
        return Err("PGO trailing".into());
    }
    Ok(out)
}

pub(super) fn decode_lanes(
    d: &[u8],
    members: usize,
) -> R<(&[u8], [std::borrow::Cow<'_, [u8]>; NLANE])> {
    use std::borrow::Cow;
    let width = d.get(..4) == Some(b"PGO2");
    if !width && d.get(..4) != Some(b"PGO1") {
        return Err("PGO header".into());
    }
    let (p, totals) = geometry(d, members).ok_or("PGO descriptor")?;
    let total = totals
        .iter()
        .try_fold(p, |a, &v| a.checked_add(v))
        .ok_or("PGO lane size")?;
    if total > CAP {
        return Err("PGO output cap".into());
    }
    let mut lanes: [Cow<'_, [u8]>; NLANE] = std::array::from_fn(|_| Cow::Borrowed(&[][..]));
    let mut off = p;
    for (i, n) in totals.into_iter().enumerate() {
        let mode = if matches!(i, 1 | 2) {
            let q = *d.get(off).ok_or("PGO lane flag")?;
            off += 1;
            q
        } else {
            0
        };
        if mode > 1 {
            return Err("PGO lane mode".into());
        }
        let z = if mode == 1 && width {
            let z = le32(d, off).ok_or("PGO2 lane length")? as usize;
            off += 4;
            if z > n + 17 {
                return Err("PGO2 lane cap".into());
            }
            z
        } else {
            n.checked_add(if mode == 1 { 17 } else { 0 })
                .ok_or("PGO lane overflow")?
        };
        let end = off.checked_add(z).ok_or("PGO lane bounds")?;
        let b = d.get(off..end).ok_or("PGO truncated lane")?;
        lanes[i] = if mode == 1 {
            Cow::Owned(if width {
                join_width(b, n, i == 2)?
            } else {
                join(b, n, i == 2)?
            })
        } else {
            Cow::Borrowed(b)
        };
        if lanes[i].len() != n {
            return Err("PGO lane size mismatch".into());
        }
        off = end
    }
    if off != d.len() {
        return Err("PGO trailing".into());
    }
    Ok((&d[..p], lanes))
}
pub(super) fn descriptor_parts(
    d: &[u8],
    members: usize,
) -> R<(&[u8], [std::borrow::Cow<'_, [u8]>; NLANE])> {
    use std::borrow::Cow;
    if d.get(..4) != Some(b"PGS1") {
        return Err("PGS header".into());
    }
    let (p, totals) = geometry(d, members).ok_or("PGS descriptor")?;
    if totals.iter().try_fold(p, |a, &v| a.checked_add(v)) != Some(d.len()) || d.len() > CAP {
        return Err("PGS lane size".into());
    }
    let mut off = p;
    let lanes = std::array::from_fn(|i| {
        let start = off;
        off += totals[i];
        Cow::Borrowed(&d[start..off])
    });
    Ok((&d[..p], lanes))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact() {
        let mut d = Vec::new();
        for j in 0..1000u32 {
            d.extend_from_slice(&[0x48, 0x8b, 0x05]);
            d.extend_from_slice(&j.to_le_bytes());
            d.extend_from_slice(&[0x0f, 0x84]);
            d.extend_from_slice(&j.wrapping_mul(333).to_le_bytes());
            d.push(0xe8);
            d.extend_from_slice(&j.wrapping_mul(777).to_le_bytes());
            d.push(0xff)
        }
        for m in 1..=10 {
            let z = separate(&d, true, m).unwrap();
            assert_eq!(join(&z, d.len(), true).unwrap(), d);
            assert!(join(&z[..z.len() - 1], d.len(), true).is_err())
        }
    }
}

#[cfg(test)]
mod scan_tests {
    use super::*;
    #[test]
    fn scan_join_exact_and_lanes() {
        let mut raw = Vec::new();
        for i in 0..2000u32 {
            raw.extend_from_slice(&[0x90, 0x00, 0x48, 0x8b, 0x05]);
            raw.extend_from_slice(&i.to_le_bytes());
            raw.extend_from_slice(&[0x0f, 0x84]);
            raw.extend_from_slice(&(i * 17).to_le_bytes());
            raw.push(0xe8);
            raw.extend_from_slice(&(i * 9).to_le_bytes());
            raw.extend_from_slice(&[0x90; 23]);
        }
        for mode in 1..=10 {
            let z = separate(&raw, true, mode).unwrap();
            assert_eq!(join_impl(&z, raw.len(), true, false).unwrap(), raw);
            assert_eq!(join_impl(&z, raw.len(), true, true).unwrap(), raw);
            assert!(join_impl(&z[..z.len() - 1], raw.len(), true, true).is_err())
        }
        for mode in 11..=14 {
            let z = separate_width(&raw, true, mode).unwrap();
            assert_eq!(join_width_impl(&z, raw.len(), true, true).unwrap(), raw);
            assert!(join_width_impl(&z[..z.len() - 1], raw.len(), true, true).is_err())
        }
        let mut pgs = b"PGS1".to_vec();
        p32(&mut pgs, 2);
        for _ in 0..2 {
            pgs.push(0);
            p32(&mut pgs, raw.len());
            pgs.push(1);
            pgs.push(2);
            p32(&mut pgs, raw.len())
        }
        let desc = pgs.len();
        pgs.extend_from_slice(&raw);
        pgs.extend_from_slice(&raw);
        for z in [
            encode(&pgs, 2, 5).unwrap(),
            encode_width(&pgs, 2, 12).unwrap(),
        ] {
            let (h, lanes) = decode_lanes(&z, 2).unwrap();
            assert_eq!(h.len(), desc);
            assert_eq!(lanes[2].as_ref(), &pgs[desc..]);
            assert!(decode_lanes(&z[..z.len() - 1], 2).is_err())
        }
    }
}

#[cfg(test)]
mod operand_predict_tests {
    use super::*;
    #[test]
    fn predictor_exact() {
        let mut rnd = 0x123abf45u32;
        for mode in 17..=20 {
            let mut en = OperandPredictor::new(mode);
            let mut de = OperandPredictor::new(mode);
            let mut last = [0u32; 4];
            for i in 0..65536 {
                let c = i % 4;
                let k = (i / 16) as u32;
                let ctx = (k % 29).to_le_bytes();
                rnd ^= rnd << 13;
                rnd ^= rnd >> 17;
                rnd ^= rnd << 5;
                let x = match i % 13 {
                    0 => 0,
                    1 => 1,
                    2 => rnd,
                    3 => rnd & 0xffff,
                    _ => last[c],
                };
                let y = en.apply(&ctx, c, x, false);
                let z = de.apply(&ctx, c, y, true);
                assert_eq!(x, z);
                last[c] = x;
            }
        }
    }
    #[test]
    fn predicted_pgo_lanes_roundtrip() {
        let mut d = Vec::new();
        for j in 0..2000u32 {
            d.extend_from_slice(&[0x48, 0x8b, 0x05]);
            d.extend_from_slice(&(j % 13 * 100 + 0x700000).to_le_bytes());
            d.extend_from_slice(&[0x0f, 0x84]);
            d.extend_from_slice(&(j % 59 * 16 + 0x1000).to_le_bytes());
            d.push(0xe8);
            d.extend_from_slice(&(j % 31 * 36 + 0x10000).to_le_bytes());
            d.push(0xff);
        }
        for m in 17..=20 {
            let z = separate(&d, true, m).unwrap();
            assert_eq!(join_impl(&z, d.len(), true, false).unwrap(), d);
            assert_eq!(join_impl(&z, d.len(), true, true).unwrap(), d);
            assert!(join_impl(&z[..z.len() - 1], d.len(), true, true).is_err())
        }
    }
}

#[cfg(test)]
mod operand_plane_tests {
    use super::*;
    #[test]
    fn permutations_are_bijections() {
        for m in 21..=24 {
            for c in 0..4 {
                for n in 0..70 {
                    let w = interleave_width(m, c);
                    let mut seen = vec![false; n * 4];
                    for i in 0..n {
                        for k in 0..4 {
                            let q = lane_index(i, k, n, w);
                            assert!(!seen[q]);
                            seen[q] = true
                        }
                    }
                    assert!(seen.iter().all(|&x| x));
                }
            }
        }
    }
    #[test]
    fn separated_roundtrip() {
        let mut d = Vec::new();
        let mut rnd = 0x1234fab8u32;
        for j in 0..800u32 {
            rnd ^= rnd << 13;
            rnd ^= rnd >> 17;
            rnd ^= rnd << 5;
            d.extend_from_slice(&[0x48, 0x8b, 0x05]);
            d.extend_from_slice(&rnd.to_le_bytes());
            d.extend_from_slice(&[0x0f, 0x84]);
            d.extend_from_slice(&(j * 7).to_le_bytes());
            d.push(0xe8);
            d.extend_from_slice(&(j * 45).to_le_bytes());
            if j % 3 == 0 {
                d.push(0xe9);
                d.extend_from_slice(&(j * 90000).to_le_bytes());
            }
            d.extend_from_slice(&[0x90; 17]);
        }
        for x64 in [false, true] {
            for m in 21..=24 {
                let z = separate(&d, x64, m).unwrap();
                assert_eq!(z.len(), d.len() + 17);
                assert_eq!(join_impl(&z, d.len(), x64, false).unwrap(), d);
                assert_eq!(join_impl(&z, d.len(), x64, true).unwrap(), d);
                assert!(join_impl(&z[..z.len() - 1], d.len(), x64, true).is_err());
            }
        }
    }
}

#[cfg(test)]
mod pyd_scan_tests {
    use super::*;
    #[test]
    fn forward_scan_wire_exact() {
        let mut rnd = 0x82167cd3u32;
        let mut data = Vec::new();
        for i in 0..5000u32 {
            rnd ^= rnd << 13;
            rnd ^= rnd >> 17;
            rnd ^= rnd << 5;
            data.extend_from_slice(&rnd.to_le_bytes());
            data.extend_from_slice(&[0x48, 0x8b, 0x05]);
            data.extend_from_slice(&(i * 13).to_le_bytes());
            data.push(0xe8);
            data.extend_from_slice(&rnd.to_le_bytes());
            data.extend_from_slice(&[0x90; 13]);
        }
        for x64 in [false, true] {
            for mode in (1..=10).chain(17..=24) {
                let a = separate_impl(&data, x64, mode, false);
                let b = separate_impl(&data, x64, mode, true);
                assert_eq!(a, b);
            }
        }
    }
}

#[cfg(test)]
mod operand5_mask_tests {
    use super::*;
    #[test]
    fn never_skips_valid() {
        let mut rng = 715823u32;
        let mut d = vec![0u8; 128];
        for i in 0..65536u32 {
            for x in &mut d {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                *x = rng as u8;
            }
            d[31] = (i >> 8) as u8;
            d[32] = i as u8;
            let mut scan = crate::scanbyte::Scan::operand5(true);
            let mut p = 0;
            while p < d.len() {
                let q = scan.next(&d, p, d.len());
                for k in p..q {
                    assert!(class(&d[k..], d.len() - k, true, 5).is_none());
                }
                p = q + 1;
            }
        }
    }
}
