const CAP: usize = 16 << 20;
const HIST: usize = 8 << 20;
const BLOCK: usize = 512;
const TAB: usize = 1 << 19;
const HEADER: usize = 48;
type R<T> = Result<T, String>;
fn put(mut n: usize, b: &mut Vec<u8>) {
    while n >= 128 {
        b.push((n as u8) | 128);
        n >>= 7
    }
    b.push(n as u8)
}
fn get(b: &[u8], p: &mut usize) -> R<usize> {
    let mut n = 0usize;
    for k in 0..5 {
        let x = *b.get(*p).ok_or("near varint EOF")?;
        *p += 1;
        n |= ((x & 127) as usize) << (7 * k);
        if x < 128 {
            if k > 0 && x == 0 {
                return Err("near noncanonical varint".into());
            }
            return Ok(n);
        }
    }
    Err("near varint overflow".into())
}
fn key(d: &[u8], p: usize) -> Option<(u64, usize)> {
    let x = u64::from_le_bytes(d.get(p..p + 8)?.try_into().ok()?);
    if x == 0 || x == u64::MAX || x.rotate_left(8) == x {
        return None;
    }
    let h = (x ^ (x >> 31)).wrapping_mul(0x9e3779b185ebca87);
    let h = h ^ (h >> 29);
    if h & 31 != 0 {
        return None;
    }
    Some((x, ((h >> 5) as usize) & (TAB - 1)))
}
fn update(d: &[u8], start: usize, end: usize, tab: &mut [[u32; 2]]) {
    for p in start..end.min(d.len().saturating_sub(7)) {
        if let Some((_, h)) = key(d, p) {
            let a = &mut tab[h];
            a[1] = a[0];
            a[0] = (p + 1) as u32
        }
    }
}
fn candidate(d: &[u8], p: usize, n: usize, tab: &[[u32; 2]]) -> Option<(usize, usize)> {
    if n < 128 {
        return None;
    }
    let mut best = (0, n / 8 + 1);
    let mut tried = [usize::MAX; 24];
    let mut tc = 0;
    for o in 0..=n - 8 {
        let Some((x, h)) = key(d, p + o) else {
            continue;
        };
        for &q in &tab[h] {
            if q == 0 {
                continue;
            }
            let q = q as usize - 1;
            if q < o || q + 8 > d.len() || u64::from_le_bytes(d[q..q + 8].try_into().unwrap()) != x
            {
                continue;
            }
            let s = q - o;
            if s + n > p || p - s > HIST || tried[..tc].contains(&s) {
                continue;
            }
            if tc == tried.len() {
                return (best.1 <= n / 8).then_some(best);
            }
            tried[tc] = s;
            tc += 1;
            let mut rough = 0usize;
            for a in (7..n).step_by(23) {
                rough += (d[s + a] != d[p + a]) as usize;
                if rough > 4 {
                    break;
                }
            }
            if rough > 4 {
                continue;
            }
            let mut diff = 0usize;
            for a in 0..n {
                diff += (d[s + a] != d[p + a]) as usize;
                if diff >= best.1 {
                    break;
                }
            }
            if diff < best.1 {
                best = (s, diff);
                if diff == 0 {
                    return Some(best);
                }
            }
        }
    }
    (best.1 <= n / 8).then_some(best)
}
pub fn encode_with<F>(
    data: &[u8],
    history: &[u8],
    best_len: usize,
    mut residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if data.len() < 65536 || data.len() > CAP || best_len <= HEADER {
        return None;
    }
    let h = &history[history.len().saturating_sub(HIST)..];
    let hn = h.len();
    let mut d = Vec::with_capacity(hn + data.len());
    d.extend_from_slice(h);
    d.extend_from_slice(data);
    let mut tab = vec![[0u32; 2]; TAB];
    update(&d, 0, hn, &mut tab);
    let mut streams: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
    let mut required = 0usize;
    let mut matched = 0usize;
    for local in (0..data.len()).step_by(BLOCK) {
        let p = hn + local;
        let n = BLOCK.min(data.len() - local);
        if let Some((s, diff)) = candidate(&d, p, n, &tab) {
            streams[0].push(1);
            put(p - s, &mut streams[0]);
            put(diff, &mut streams[0]);
            let mut prev = 0usize;
            for a in 0..n {
                let x = d[s + a] ^ d[p + a];
                if x != 0 {
                    put(a - prev, &mut streams[2]);
                    streams[3].push(x);
                    prev = a + 1
                }
            }
            required = required.max(hn.saturating_sub(s));
            matched += n;
        } else {
            streams[0].push(0);
            streams[1].extend_from_slice(&d[p..p + n])
        }
        update(&d, p, p + n, &mut tab);
    }
    if matched < data.len() / 10 || matched < 32768 {
        return None;
    }
    let mut out = Vec::with_capacity(HEADER);
    out.extend_from_slice(b"NRM1");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(required as u32).to_le_bytes());
    let mut payload = Vec::new();
    for s in &streams {
        let enc = if s.len() >= 4096 {
            residual(s).filter(|z| z.len() < s.len())
        } else {
            None
        };
        let (mode, b) = match &enc {
            Some(z) => (1u8, z.as_slice()),
            None => (0, s.as_slice()),
        };
        out.push(mode);
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        payload.extend_from_slice(b);
    }
    debug_assert_eq!(out.len(), HEADER);
    out.extend_from_slice(&payload);
    (out.len() < best_len.min(data.len())).then_some(out)
}
pub fn decode_with<F>(
    encoded: &[u8],
    expected: usize,
    history: &[u8],
    mut residual: F,
) -> R<Vec<u8>>
where
    F: FnMut(&[u8], usize) -> R<Vec<u8>>,
{
    if encoded.len() < HEADER
        || &encoded[..4] != b"NRM1"
        || expected < 65536
        || expected > CAP
        || encoded.len() >= expected
    {
        return Err("near header".into());
    }
    let u = |o| u32::from_le_bytes(encoded[o..o + 4].try_into().unwrap()) as usize;
    let need = u(8);
    if u(4) != expected || need > history.len() || need > HIST {
        return Err("near expected/history".into());
    }
    let h = &history[history.len() - need..];
    let blocks = expected.div_ceil(BLOCK);
    let bounds = [blocks * 11, expected, expected, expected];
    let mut p = HEADER;
    let mut s: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
    for i in 0..4 {
        let o = 12 + 9 * i;
        let mode = encoded[o];
        let n = u(o + 1);
        let z = u(o + 5);
        if n > bounds[i] || z > encoded.len() - p {
            return Err("near stream bounds".into());
        }
        let b = &encoded[p..p + z];
        p += z;
        s[i] = match mode {
            0 if z == n => b.to_vec(),
            1 if z < n && n >= 4096 => residual(b, n)?,
            _ => return Err("near stream mode".into()),
        };
        if s[i].len() != n {
            return Err("near stream length".into());
        }
    }
    if p != encoded.len() {
        return Err("near trailing bytes".into());
    }
    let mut out: Vec<u8> = Vec::with_capacity(expected);
    let (mut c, mut l, mut g, mut x) = (0, 0, 0, 0);
    for _ in 0..blocks {
        let n = BLOCK.min(expected - out.len());
        let tag = *s[0].get(c).ok_or("near control EOF")?;
        c += 1;
        match tag {
            0 => {
                if n > s[1].len().saturating_sub(l) {
                    return Err("near literal EOF".into());
                }
                out.extend_from_slice(&s[1][l..l + n]);
                l += n
            }
            1 => {
                let dist = get(&s[0], &mut c)?;
                let count = get(&s[0], &mut c)?;
                let pos = h.len() + out.len();
                if n < 128 || dist < n || dist > pos || dist > HIST || count > n / 8 {
                    return Err("near copy bounds".into());
                }
                let src = pos - dist;
                let start = out.len();
                for a in src..src + n {
                    let y = if a < h.len() { h[a] } else { out[a - h.len()] };
                    out.push(y)
                }
                let mut prev = 0usize;
                for _ in 0..count {
                    let q = prev
                        .checked_add(get(&s[2], &mut g)?)
                        .ok_or("near gap overflow")?;
                    let delta = *s[3].get(x).ok_or("near delta EOF")?;
                    x += 1;
                    if q >= n || delta == 0 {
                        return Err("near gap/delta".into());
                    }
                    out[start + q] ^= delta;
                    prev = q + 1
                }
            }
            _ => return Err("near control tag".into()),
        }
    }
    if [c, l, g, x] != std::array::from_fn(|i| s[i].len()) {
        return Err("near stream trailing".into());
    }
    Ok(out)
}
