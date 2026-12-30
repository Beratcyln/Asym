/* ULZ1: own lightweight direct LZ + optional static entropy channels.
 No external codec, BWT, native engine, or reused other compressor source.
 Existing project's CRC and own static rANS machinery reused.
*/
const MAX_DATA: usize = 16 << 20;
const SCALE: u32 = 12;
const TOT: usize = 1 << SCALE;
const RANS_L: u32 = 1 << 23;
type R<T> = Result<T, String>;
fn crc(d: &[u8]) -> u32 {
    crate::match9::crc(d)
}
fn put32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_le_bytes())
}
fn read32(d: &[u8], p: usize) -> R<usize> {
    let b = d.get(p..p + 4).ok_or("LZM9 truncated integer")?;
    Ok(u32::from_le_bytes(b.try_into().unwrap()) as usize)
}
#[inline]
fn var(out: &mut Vec<u8>, mut v: usize) {
    while v >= 128 {
        out.push((v as u8) | 128);
        v >>= 7
    }
    out.push(v as u8)
}
fn varlen(mut v: usize) -> usize {
    let mut n = 1;
    while v >= 128 {
        v >>= 7;
        n += 1
    }
    n
}
#[inline]
fn getvar(d: &[u8], p: &mut usize) -> R<usize> {
    let first = *d.get(*p).ok_or("ULZ truncated varint")?;
    *p += 1;
    if first < 128 {
        return Ok(first as usize);
    }
    let mut v = (first & 127) as u32;
    for i in 1..5 {
        let b = *d.get(*p).ok_or("ULZ truncated varint")?;
        *p += 1;
        if i == 4 && b > 15 {
            return Err("ULZ varint overflow".into());
        }
        v |= ((b & 127) as u32) << (7 * i);
        if b < 128 {
            if b == 0 {
                return Err("ULZ noncanonical varint".into());
            }
            return Ok(v as usize);
        }
    }
    Err("ULZ varint overflow".into())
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
    h.iter()
        .zip(m.f.iter())
        .filter(|(&n, _)| n != 0)
        .map(|(&n, &f)| n as f64 * (SCALE as f64 - (f as f64).log2()))
        .sum()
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
#[inline(always)]
fn dec_sym(d: &[u8], p: &mut usize, state: &mut u32, table: &[u32; TOT]) -> R<u8> {
    let v = table[(*state & (TOT as u32 - 1)) as usize];
    *state = ((v >> 20) + 1) * (*state >> SCALE) + ((v >> 8) & (TOT as u32 - 1));
    if *state < RANS_L {
        *state = (*state << 8) | (*d.get(*p).ok_or("ULZ rANS truncated")? as u32);
        *p += 1;
        if *state < RANS_L {
            *state = (*state << 8) | (*d.get(*p).ok_or("ULZ rANS truncated")? as u32);
            *p += 1;
        }
    }
    Ok(v as u8)
}
fn rans_decode(d: &[u8], n: usize) -> R<Vec<u8>> {
    if n == 0 || n > MAX_DATA * 2 || d.first() != Some(&0) {
        return Err("ULZ rANS size/mode".into());
    }
    let mut p = 1;
    let global = read_table(d, &mut p)?;
    let mut x = [0u32; 4];
    for state in &mut x {
        *state = read32(d, p)? as u32;
        p += 4;
        if *state < RANS_L || *state >= (RANS_L << 8) {
            return Err("ULZ rANS state".into());
        }
    }
    let [mut a, mut b, mut c, mut e] = x;
    let mut out = Vec::with_capacity(n);
    let groups = n / 4;
    for _ in 0..groups {
        let w = dec_sym(d, &mut p, &mut a, &global)?;
        let x = dec_sym(d, &mut p, &mut b, &global)?;
        let y = dec_sym(d, &mut p, &mut c, &global)?;
        let z = dec_sym(d, &mut p, &mut e, &global)?;
        out.extend_from_slice(&[w, x, y, z]);
    }
    let mut x = [a, b, c, e];
    for i in 0..(n & 3) {
        out.push(dec_sym(d, &mut p, &mut x[i], &global)?)
    }
    if p != d.len() || x.iter().any(|&s| s != RANS_L) {
        return Err("ULZ rANS terminal".into());
    }
    Ok(out)
}

const HDR: usize = 40;
// All parse callers check p+4<=n, and table positions were inserted only
// after that same check. Read unaligned avoids redundant slice bounds tests.
#[inline(always)]
fn read4(d: &[u8], p: usize) -> u32 {
    debug_assert!(p + 4 <= d.len());
    unsafe { u32::from_le(std::ptr::read_unaligned(d.as_ptr().add(p) as *const u32)) }
}
#[inline]
fn hash(x: u32, shift: u32) -> usize {
    (x.wrapping_mul(0x9e3779b1) >> shift) as usize
}
#[inline(always)]
fn length(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut k = 4;
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    // Each load stays within both validated slice bounds. Inputs are read-only.
    unsafe {
        while k + 8 <= n {
            let x = u64::from_le(std::ptr::read_unaligned(ap.add(k) as *const u64))
                ^ u64::from_le(std::ptr::read_unaligned(bp.add(k) as *const u64));
            if x != 0 {
                return k + x.trailing_zeros() as usize / 8;
            }
            k += 8
        }
        while k < n && *ap.add(k) == *bp.add(k) {
            k += 1
        }
    }
    k
}
struct Match {
    ctrl: Vec<u8>,
    extra: Vec<u8>,
    dist: Vec<u8>,
    lit: Vec<u8>,
    pred: Option<Vec<u8>>,
    plain: Option<Vec<u8>>,
    count: usize,
}
#[inline]
fn remember4(recent: &mut [usize; 4], dist: usize) -> usize {
    if let Some(i) = recent.iter().position(|&x| x == dist) {
        for j in (1..=i).rev() {
            recent[j] = recent[j - 1]
        }
        recent[0] = dist;
        i
    } else {
        recent.copy_within(0..3, 1);
        recent[0] = dist;
        dist + 3
    }
}
#[inline(always)]
fn hash8(d: &[u8], p: usize, bits: u32) -> usize {
    debug_assert!(p + 8 <= d.len());
    let x = unsafe { u64::from_le(std::ptr::read_unaligned(d.as_ptr().add(p) as *const u64)) };
    (x.wrapping_mul(0x9e3779b185ebca87) >> (64 - bits)) as usize
}
#[inline(always)]
fn insert<const STRONG: bool>(
    d: &[u8],
    p: usize,
    tab: &mut [u32],
    old: &mut [u32],
    shift: u32,
    mode: u8,
) -> u32 {
    let k = hash(read4(d, p), shift);
    let prev = tab[k];
    tab[k] = (p + 1) as u32;
    if STRONG {
        if mode == 9 || mode == 14 {
            if p + 8 <= d.len() {
                let k = hash8(d, p, 32 - shift);
                let q = old[k];
                old[k] = (p + 1) as u32;
                return q;
            }
        } else {
            let q = old[k];
            if prev != (p + 1) as u32 {
                old[k] = prev
            }
            return q;
        }
    }
    0
}
#[inline(always)]
fn score_candidate(
    d: &[u8],
    p: usize,
    key: u32,
    q: usize,
    recent: &[usize; 4],
    best: &mut (usize, usize, i32),
) {
    if q >= p || q == best.0 || read4(d, q) != key {
        return;
    }
    let len = length(&d[p..], &d[q..]);
    let dist = p - q;
    if len == 4 && dist >= 16384 {
        return;
    }
    let price = if recent.contains(&dist) {
        1
    } else {
        varlen(dist + 3)
    };
    let score = len as i32 - price as i32;
    if score > best.2 || (score == best.2 && len > best.1) {
        *best = (q, len, score)
    }
}
fn parse(d: &[u8], mode: u8) -> Match {
    if (11..=13).contains(&mode) {
        parse_fast(d, mode)
    } else if (7..=9).contains(&mode) || mode >= 14 {
        parse_impl::<true>(d, mode)
    } else {
        parse_impl::<false>(d, mode)
    }
}
fn parse_impl<const STRONG: bool>(d: &[u8], mode: u8) -> Match {
    parse_impl_inner::<STRONG>(d, mode, false)
}
fn parse_impl_inner<const STRONG: bool>(d: &[u8], mode: u8, wide: bool) -> Match {
    let n = d.len();
    let bits =
        if mode == 10 {
            ((n / 2).max(1 << 12).next_power_of_two().trailing_zeros()).min(20)
        } else {
            ((n / 4).max(1 << 12).next_power_of_two().trailing_zeros())
                .min(if wide && n > 2 << 20 { 20 } else { 18 })
        };
    let shift = 32 - bits;
    let mut tab = vec![0u32; 1usize << bits];
    let mut older = if STRONG {
        vec![0u32; 1usize << bits]
    } else {
        Vec::new()
    };
    let mut third = if mode == 15 {
        vec![0u32; 1usize << bits]
    } else {
        Vec::new()
    };
    let mut ctrl = Vec::with_capacity(n / 16);
    let mut lit = Vec::with_capacity(n / 2);
    let (mut extra, mut distances) = (Vec::new(), Vec::new());
    let mut recent = [0usize; 4];
    let mut pred: Option<Vec<u8>> = None;
    let mut plain: Option<Vec<u8>> = None;
    let (mut p, mut anchor, mut misses, mut last, mut count) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    while p + 4 <= n {
        let key = read4(d, p);
        let slot = hash(key, shift);
        let prev = tab[slot];
        let old = insert::<STRONG>(d, p, &mut tab, &mut older, shift, mode);
        let old_long = if mode == 15 && p + 8 <= n {
            let k = hash8(d, p, bits);
            let v = third[k];
            third[k] = (p + 1) as u32;
            v
        } else {
            0
        };
        let mut q = if prev != 0 { prev as usize - 1 } else { p };
        let mut len;
        if STRONG {
            let mut best = (p, 0usize, 0i32);
            score_candidate(d, p, key, q, &recent, &mut best);
            if best.1 < if mode >= 14 { 48 } else { 32 } && old != 0 {
                score_candidate(d, p, key, old as usize - 1, &recent, &mut best)
            }
            if old_long != 0 && best.1 < 48 {
                score_candidate(d, p, key, old_long as usize - 1, &recent, &mut best)
            }
            if best.1 <= 8 {
                if last != 0 && last <= p {
                    score_candidate(d, p, key, p - last, &recent, &mut best)
                }
                if misses < 32 {
                    for &r in &recent[1..] {
                        if r != 0 && r <= p {
                            score_candidate(d, p, key, p - r, &recent, &mut best)
                        }
                    }
                }
            }
            if best.1 == 0 {
                misses += 1;
                p += (1 + (misses >> 6)).min(16);
                continue;
            }
            q = best.0;
            len = best.1;
            if (mode == 8 || mode >= 14) && len <= 16 && p + 5 <= n {
                let k = read4(d, p + 1);
                let v = tab[hash(k, shift)];
                if v != 0 {
                    let mut next = (p + 1, 0usize, 0i32);
                    score_candidate(d, p + 1, k, v as usize - 1, &recent, &mut next);
                    if next.1 >= len + 3 && next.2 > best.2 + 1 {
                        p += 1;
                        continue;
                    }
                }
            }
        } else {
            if q >= p || read4(d, q) != key {
                if last != 0 && last <= p && read4(d, p - last) == key {
                    q = p - last
                } else {
                    misses += 1;
                    p += (1 + (misses >> 6)).min(if mode == 1 || mode == 3 { 32 } else { 16 });
                    continue;
                }
            }
            len = length(&d[p..], &d[q..]);
        }
        let dist = p - q;
        if (len == 4 && dist >= 16384) || (mode == 3 && len < 6 && dist != last && dist >= 128) {
            misses += 1;
            p += 1;
            continue;
        }
        // Back-extend across skipped literal bytes: captures unaligned matches
        // without an expensive extra hash-chain search.
        while p > anchor && q > 0 && d[p - 1] == d[q - 1] {
            p -= 1;
            q -= 1;
            len += 1
        }
        let gap = p - anchor;
        let m = len - 4;
        ctrl.push(((gap.min(15) as u8) << 4) | (m.min(15) as u8));
        if mode >= 4 {
            if gap >= 15 {
                var(&mut extra, gap - 15)
            }
            if m >= 15 {
                var(&mut extra, m - 15)
            }
            var(&mut distances, remember4(&mut recent, dist));
        } else {
            if gap >= 15 {
                var(&mut ctrl, gap - 15)
            }
            if m >= 15 {
                var(&mut ctrl, m - 15)
            }
            var(&mut ctrl, if dist == last { 0 } else { dist });
        }
        last = dist;
        if mode >= 5 && gap > 0 && gap <= 64 && gap <= dist && dist <= anchor {
            if plain.is_none() {
                let mut q = Vec::with_capacity(lit.capacity());
                q.extend_from_slice(&lit);
                plain = Some(q)
            }
            let z = pred.get_or_insert_with(|| Vec::with_capacity(lit.capacity() / 4));
            let a = &d[anchor..p];
            let b = &d[anchor - dist..p - dist];
            if mode == 5 {
                for (&x, &y) in a.iter().zip(b) {
                    z.push(x ^ y)
                }
            } else {
                for (&x, &y) in a.iter().zip(b) {
                    z.push(x.wrapping_sub(y))
                }
            }
        } else if let Some(ref mut z) = plain {
            z.extend_from_slice(&d[anchor..p]);
        }
        lit.extend_from_slice(&d[anchor..p]);
        count += 1;
        let end = p + len;
        // A few interior/end positions improve future matches at low cost.
        if p + 1 + 4 <= n {
            let t = p + 1;
            insert::<STRONG>(d, t, &mut tab, &mut older, shift, mode);
            if mode == 15 && t + 8 <= n {
                third[hash8(d, t, bits)] = (t + 1) as u32
            }
        }
        if len >= 16 && end >= 8 {
            let t = end - 8;
            if t + 4 <= n {
                insert::<STRONG>(d, t, &mut tab, &mut older, shift, mode);
                if mode == 15 && t + 8 <= n {
                    third[hash8(d, t, bits)] = (t + 1) as u32
                }
            }
        }
        if end >= 2 && end + 2 <= n {
            let t = end - 2;
            insert::<STRONG>(d, t, &mut tab, &mut older, shift, mode);
            if mode == 15 && t + 8 <= n {
                third[hash8(d, t, bits)] = (t + 1) as u32
            }
        }
        p = end;
        anchor = p;
        misses = 0;
    }
    if let Some(ref mut z) = plain {
        z.extend_from_slice(&d[anchor..]);
    }
    lit.extend_from_slice(&d[anchor..]);
    Match {
        ctrl,
        extra,
        dist: distances,
        lit,
        pred,
        plain,
        count,
    }
}
#[inline(always)]
fn fast_insert(
    d: &[u8],
    p: usize,
    k: usize,
    tab: &mut [u32],
    pair: &mut [u64],
    long: &mut [u32],
    bits: u32,
    mode: u8,
) -> (u32, u32) {
    if mode == 12 {
        let v = pair[k];
        let old = v as u32;
        let older = (v >> 32) as u32;
        if old != (p + 1) as u32 {
            pair[k] = ((old as u64) << 32) | (p + 1) as u64
        }
        (old, older)
    } else {
        let old = tab[k];
        tab[k] = (p + 1) as u32;
        if mode == 13 && p + 8 <= d.len() {
            let k = hash8(d, p, bits);
            let older = long[k];
            long[k] = (p + 1) as u32;
            (old, older)
        } else {
            (old, 0)
        }
    }
}
fn parse_fast(d: &[u8], mode: u8) -> Match {
    if sample_entropy(d) > 7.85 {
        return parse_impl::<false>(d, 6);
    }
    let n = d.len();
    let bits = ((n / 4).max(1 << 12).next_power_of_two().trailing_zeros()).min(18);
    let shift = 32 - bits;
    let mut tab = if mode == 12 {
        Vec::new()
    } else {
        vec![0u32; 1usize << bits]
    };
    let mut pair = if mode == 12 {
        vec![0u64; 1usize << bits]
    } else {
        Vec::new()
    };
    let mut long = if mode == 13 {
        vec![0u32; 1usize << bits]
    } else {
        Vec::new()
    };
    let mut ctrl = Vec::with_capacity(n / 16);
    let mut lit = Vec::with_capacity(n / 2);
    let (mut extra, mut distances) = (Vec::new(), Vec::new());
    let mut recent = [0usize; 4];
    let mut pred: Option<Vec<u8>> = None;
    let mut plain: Option<Vec<u8>> = None;
    let (mut p, mut anchor, mut misses, mut last, mut count) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    while p + 4 <= n {
        let key = read4(d, p);
        let slot = hash(key, shift);
        let (prev, second) = fast_insert(d, p, slot, &mut tab, &mut pair, &mut long, bits, mode);
        let mut q = if prev != 0 { prev as usize - 1 } else { p };
        let mut len = if q < p && read4(d, q) == key {
            length(&d[p..], &d[q..])
        } else {
            0
        };
        if second != 0 && len < 32 {
            let k = second as usize - 1;
            if k < p && k != q && read4(d, k) == key {
                let l = length(&d[p..], &d[k..]);
                if l > len + usize::from(len != 0 && p - k > p - q) {
                    q = k;
                    len = l;
                }
            }
        }
        if len == 0 {
            if last != 0 && last <= p && read4(d, p - last) == key {
                q = p - last;
                len = length(&d[p..], &d[q..]);
            } else {
                misses += 1;
                p += (1 + (misses >> 6)).min(16);
                continue;
            }
        }
        if len <= 16 && p + 5 <= n {
            let key2 = read4(d, p + 1);
            let k = hash(key2, shift);
            let prev = if mode == 12 { pair[k] as u32 } else { tab[k] };
            if prev != 0 {
                let k = prev as usize - 1;
                if k < p + 1 && read4(d, k) == key2 && length(&d[p + 1..], &d[k..]) >= len + 3 {
                    p += 1;
                    continue;
                }
            }
        }
        let dist = p - q;
        if (len == 4 && dist >= 16384) || (mode == 3 && len < 6 && dist != last && dist >= 128) {
            misses += 1;
            p += 1;
            continue;
        }
        // Back-extend across skipped literal bytes: captures unaligned matches
        // without an expensive extra hash-chain search.
        while p > anchor && q > 0 && d[p - 1] == d[q - 1] {
            p -= 1;
            q -= 1;
            len += 1
        }
        let gap = p - anchor;
        let m = len - 4;
        ctrl.push(((gap.min(15) as u8) << 4) | (m.min(15) as u8));
        if mode >= 4 {
            if gap >= 15 {
                var(&mut extra, gap - 15)
            }
            if m >= 15 {
                var(&mut extra, m - 15)
            }
            var(&mut distances, remember4(&mut recent, dist));
        } else {
            if gap >= 15 {
                var(&mut ctrl, gap - 15)
            }
            if m >= 15 {
                var(&mut ctrl, m - 15)
            }
            var(&mut ctrl, if dist == last { 0 } else { dist });
        }
        last = dist;
        if mode >= 5 && gap > 0 && gap <= 64 && gap <= dist && dist <= anchor {
            if plain.is_none() {
                let mut q = Vec::with_capacity(lit.capacity());
                q.extend_from_slice(&lit);
                plain = Some(q)
            }
            let z = pred.get_or_insert_with(|| Vec::with_capacity(lit.capacity() / 4));
            let a = &d[anchor..p];
            let b = &d[anchor - dist..p - dist];
            if mode == 5 {
                for (&x, &y) in a.iter().zip(b) {
                    z.push(x ^ y)
                }
            } else {
                for (&x, &y) in a.iter().zip(b) {
                    z.push(x.wrapping_sub(y))
                }
            }
        } else if let Some(ref mut z) = plain {
            z.extend_from_slice(&d[anchor..p]);
        }
        lit.extend_from_slice(&d[anchor..p]);
        count += 1;
        let end = p + len;
        // A few interior/end positions improve future matches at low cost.
        if p + 1 + 4 <= n {
            let t = p + 1;
            let k = hash(read4(d, t), shift);
            fast_insert(d, t, k, &mut tab, &mut pair, &mut long, bits, mode);
        }
        if len >= 16 && end >= 8 {
            let t = end - 8;
            if t + 4 <= n {
                let k = hash(read4(d, t), shift);
                fast_insert(d, t, k, &mut tab, &mut pair, &mut long, bits, mode);
            }
        }
        if end >= 2 && end + 2 <= n {
            let t = end - 2;
            let k = hash(read4(d, t), shift);
            fast_insert(d, t, k, &mut tab, &mut pair, &mut long, bits, mode);
        }
        p = end;
        anchor = p;
        misses = 0;
    }
    if let Some(ref mut z) = plain {
        z.extend_from_slice(&d[anchor..]);
    }
    lit.extend_from_slice(&d[anchor..]);
    Match {
        ctrl,
        extra,
        dist: distances,
        lit,
        pred,
        plain,
        count,
    }
}
fn sample_entropy(d: &[u8]) -> f64 {
    let mut h = [0u32; 256];
    let n = d.len();
    let step = (n / 8192).max(1);
    let mut k = 0u32;
    for &b in d.iter().step_by(step) {
        h[b as usize] += 1;
        k += 1
    }
    if k == 0 {
        return 0.0;
    }
    h.iter()
        .filter(|&&v| v != 0)
        .map(|&v| {
            let p = v as f64 / k as f64;
            -p * p.log2()
        })
        .sum()
}
#[derive(Clone, Copy, Default)]
struct Enc {
    f: u32,
    start: u32,
    lim: u32,
    inv: u64,
}
#[inline(always)]
fn enc_sym(state: &mut u32, p: &Enc, rev: &mut Vec<u8>) {
    while *state >= p.lim {
        rev.push(*state as u8);
        *state >>= 8
    }
    let q = (((*state as u64) * p.inv) >> 32) as u32;
    let q = q - u32::from(q * p.f > *state);
    *state = (q << SCALE) + (*state - q * p.f) + p.start;
}
fn entropy_channel(d: &[u8], is_lit: bool, mode: u8) -> Option<Vec<u8>> {
    if mode == 1 || d.len() < 128 || (mode == 3 && !is_lit) {
        return None;
    }
    // Cheap reject before full histogram; for small channels exact hist is cheap.
    if d.len() > 8192
        && sample_entropy(d)
            > if mode == 3 {
                7.40
            } else if is_lit {
                7.72
            } else {
                7.85
            }
    {
        return None;
    }
    let mut h = [0u32; 256];
    for &b in d {
        h[b as usize] += 1
    }
    let m = model(&h);
    let meta = model_bytes(&m);
    let predicted = cost(&h, &m) / 8.0 + meta.len() as f64 + 17.0;
    let threshold = if mode == 3 {
        0.90
    } else if is_lit {
        0.97
    } else {
        0.94
    };
    if predicted > threshold * d.len() as f64 {
        return None;
    }
    // Exact reciprocal division for rANS with one correction, no per-symbol div.
    let mut enc = [Enc::default(); 256];
    for i in 0..256 {
        let f = m.f[i] as u32;
        if f != 0 {
            enc[i] = Enc {
                f,
                start: m.start[i] as u32,
                lim: ((RANS_L >> SCALE) << 8) * f,
                inv: ((1u64 << 32) + f as u64 - 1) / f as u64,
            }
        }
    }
    let mut x = [RANS_L; 4];
    let mut rev = Vec::with_capacity(predicted as usize);
    let groups = d.len() / 4;
    for i in (groups * 4..d.len()).rev() {
        enc_sym(&mut x[i & 3], &enc[d[i] as usize], &mut rev)
    }
    let [mut a, mut b, mut c, mut e] = x;
    for group in d[..groups * 4].rchunks_exact(4) {
        enc_sym(&mut e, &enc[group[3] as usize], &mut rev);
        enc_sym(&mut c, &enc[group[2] as usize], &mut rev);
        enc_sym(&mut b, &enc[group[1] as usize], &mut rev);
        enc_sym(&mut a, &enc[group[0] as usize], &mut rev);
    }
    let x = [a, b, c, e];
    let mut out = Vec::with_capacity(1 + meta.len() + 16 + rev.len());
    out.push(0);
    out.extend(meta);
    for z in x {
        out.extend_from_slice(&z.to_le_bytes())
    }
    out.extend(rev.into_iter().rev());
    if out.len() < d.len() {
        Some(out)
    } else {
        None
    }
}
/* ULZ4 static context models: previous decoded literal, not original
position. Models selected by exact normalized probability cost plus
serialized table bytes. No per-symbol training, no second full encode. */
const CTX_MAX: usize = 40;
const fn classes(scheme: u8) -> [u8; 256] {
    let mut v = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let x = i as u8;
        v[i] = if scheme == 0 {
            match x {
                b'a'..=b'z' => 1,
                b'A'..=b'Z' => 2,
                b'0'..=b'9' => 3,
                b' ' | b'\t' => 4,
                b'\r' | b'\n' => 5,
                b'<' | b'>' | b'/' | b'=' | b'\'' | b'"' => 6,
                b'{' | b'}' | b'[' | b']' | b'(' | b')' => 7,
                b'.' | b',' | b';' | b':' => 8,
                0..=31 => 9,
                128..=255 => 10,
                _ => 11,
            }
        } else {
            match x {
                b'a'..=b'z' => 1 + x - b'a',
                b'A'..=b'Z' => 1 + x - b'A',
                b'0'..=b'9' => 27,
                b' ' | b'\t' => 28,
                b'\r' | b'\n' => 29,
                b'<' | b'>' | b'/' | b'=' => 30,
                b'\'' | b'"' => 31,
                b'{' | b'}' | b'[' | b']' | b'(' | b')' => 32,
                b'.' | b',' | b';' | b':' => 33,
                0..=31 => 34,
                128..=255 => 35,
                _ => 36,
            }
        };
        i += 1
    }
    v
}
static CLASS0: [u8; 256] = classes(0);
static CLASS1: [u8; 256] = classes(1);
fn class_table(scheme: u8) -> Option<&'static [u8; 256]> {
    match scheme {
        0 | 2 => Some(&CLASS0),
        1 | 3 => Some(&CLASS1),
        _ => None,
    }
}
fn enc_model(m: &Model) -> [Enc; 256] {
    let mut out = [Enc::default(); 256];
    for i in 0..256 {
        let f = m.f[i] as u32;
        if f != 0 {
            out[i] = Enc {
                f,
                start: m.start[i] as u32,
                lim: ((RANS_L >> SCALE) << 8) * f,
                inv: ((1u64 << 32) + f as u64 - 1) / f as u64,
            }
        }
    }
    out
}
fn context_channel(d: &[u8], scheme: u8) -> Option<Vec<u8>> {
    context_channel_ids(d, scheme, None)
}
fn context_channel_ids(d: &[u8], scheme: u8, ids: Option<&[u8]>) -> Option<Vec<u8>> {
    if d.len() < 4096 {
        return entropy_channel(d, true, 2);
    }
    // Cheap no-gain guard on already compressed literal streams. Text
    // normally remains below this threshold after LZ; keep fallback raw.
    if sample_entropy(d) > 7.85 {
        return entropy_channel(d, true, 2);
    }
    let ct = class_table(scheme)?;
    let nctx = if scheme & 1 == 0 { 12 } else { 37 };
    if (scheme >= 2) != ids.is_some()
        || ids.is_some_and(|x| x.len() != d.len() || x.iter().any(|&k| k as usize >= nctx))
    {
        return None;
    }
    let mut hs = vec![[0u32; 256]; nctx];
    let mut h = [0u32; 256];
    let mut prev = 0usize;
    for (i, &b) in d.iter().enumerate() {
        let k = if let Some(ids) = ids {
            ids[i] as usize
        } else if i == 0 {
            0
        } else {
            ct[prev] as usize
        };
        hs[k][b as usize] += 1;
        h[b as usize] += 1;
        prev = b as usize
    }
    let global = model(&h);
    let gm = model_bytes(&global);
    let gbits = cost(&h, &global);
    let mut models: Vec<Option<Model>> = (0..nctx).map(|_| None).collect();
    let mut savings = 0.;
    let mut count = 0;
    let mut meta_len = 0usize;
    for (k, h) in hs.iter().enumerate() {
        let n: u32 = h.iter().sum();
        if n < 160 {
            continue;
        }
        let m = model(h);
        let bytes = model_bytes(&m).len() + 1;
        let gain = cost(h, &global) - cost(h, &m) - 8. * bytes as f64;
        if gain > 32. {
            models[k] = Some(m);
            savings += gain;
            count += 1;
            meta_len += bytes
        }
    }
    let gp = gbits / 8. + gm.len() as f64 + 17.;
    let cp = gp - savings / 8. + 2. + varlen(count) as f64;
    let use_ctx = count > 0 && cp + 16. < gp && cp < 0.97 * d.len() as f64;
    if !use_ctx && (gp >= 0.97 * d.len() as f64 || sample_entropy(d) > 7.72) {
        return None;
    }
    let ge = enc_model(&global);
    let mut out = Vec::new();
    let mut enc: Vec<Option<[Enc; 256]>> = Vec::new();
    if use_ctx {
        out.extend_from_slice(&[1, scheme]);
        out.extend_from_slice(&gm);
        var(&mut out, count);
        for (k, m) in models.iter().enumerate() {
            if let Some(m) = m {
                out.push(k as u8);
                out.extend_from_slice(&model_bytes(m));
            }
        }
        enc = models.iter().map(|m| m.as_ref().map(enc_model)).collect();
        debug_assert_eq!(out.len(), 2 + gm.len() + varlen(count) + meta_len);
    } else {
        out.push(0);
        out.extend_from_slice(&gm)
    }
    let mut x = [RANS_L; 4];
    let mut rev = Vec::with_capacity(if use_ctx { cp as usize } else { gp as usize });
    if use_ctx {
        for i in (0..d.len()).rev() {
            let k = if let Some(ids) = ids {
                ids[i] as usize
            } else if i == 0 {
                0
            } else {
                ct[d[i - 1] as usize] as usize
            };
            let e = enc[k].as_ref().unwrap_or(&ge);
            enc_sym(&mut x[i & 3], &e[d[i] as usize], &mut rev)
        }
    } else {
        let groups = d.len() / 4;
        for i in (groups * 4..d.len()).rev() {
            enc_sym(&mut x[i & 3], &ge[d[i] as usize], &mut rev)
        }
        let [mut a, mut b, mut c, mut e] = x;
        for g in d[..groups * 4].rchunks_exact(4) {
            enc_sym(&mut e, &ge[g[3] as usize], &mut rev);
            enc_sym(&mut c, &ge[g[2] as usize], &mut rev);
            enc_sym(&mut b, &ge[g[1] as usize], &mut rev);
            enc_sym(&mut a, &ge[g[0] as usize], &mut rev)
        }
        x = [a, b, c, e];
    }
    for z in x {
        out.extend_from_slice(&z.to_le_bytes())
    }
    out.extend(rev.into_iter().rev());
    if out.len() < d.len() {
        Some(out)
    } else {
        None
    }
}
struct ContextReader<'a> {
    d: &'a [u8],
    p: usize,
    x: [u32; 4],
    global: Box<[u32; TOT]>,
    tables: Vec<Option<Box<[u32; TOT]>>>,
    ct: &'static [u8; 256],
    n: usize,
    i: usize,
    scheme: u8,
}
impl<'a> ContextReader<'a> {
    fn new(d: &'a [u8], n: usize) -> R<Self> {
        if n == 0 || n > MAX_DATA * 2 || d.len() < 2 || d[0] != 1 {
            return Err("ULZ4 context header".into());
        }
        let scheme = d[1];
        let ct = class_table(scheme).ok_or("ULZ4 context scheme")?;
        let nctx = if scheme & 1 == 0 { 12 } else { 37 };
        let mut p = 2;
        let global = read_table(d, &mut p)?;
        let count = getvar(d, &mut p)?;
        if count == 0 || count > nctx || count > CTX_MAX {
            return Err("ULZ4 context count".into());
        }
        let mut tables: Vec<Option<Box<[u32; TOT]>>> = (0..nctx).map(|_| None).collect();
        let mut last = None;
        for _ in 0..count {
            let id = *d.get(p).ok_or("ULZ4 context id")? as usize;
            p += 1;
            if id >= nctx || last.is_some_and(|x| x >= id) {
                return Err("ULZ4 context order".into());
            }
            tables[id] = Some(read_table(d, &mut p)?);
            last = Some(id)
        }
        let mut x = [0u32; 4];
        for state in &mut x {
            *state = read32(d, p)? as u32;
            p += 4;
            if *state < RANS_L || *state >= (RANS_L << 8) {
                return Err("ULZ4 context state".into());
            }
        }
        Ok(Self {
            d,
            p,
            x,
            global,
            tables,
            ct,
            n,
            i: 0,
            scheme,
        })
    }
    fn next(&mut self, prev: Option<u8>) -> R<u8> {
        if self.i >= self.n {
            return Err("ULZ4 context output bound".into());
        }
        let k = prev.map_or(0, |b| self.ct[b as usize] as usize);
        let t = self.tables[k].as_deref().unwrap_or(&self.global);
        let b = dec_sym(self.d, &mut self.p, &mut self.x[self.i & 3], t)?;
        self.i += 1;
        Ok(b)
    }
    fn finish(&self) -> R<()> {
        if self.i != self.n || self.p != self.d.len() || self.x.iter().any(|&s| s != RANS_L) {
            Err("ULZ4 context terminal".into())
        } else {
            Ok(())
        }
    }
}
fn context_decode(d: &[u8], n: usize) -> R<Vec<u8>> {
    let mut r = ContextReader::new(d, n)?;
    if r.scheme >= 2 {
        return Err("ULZ4 online context required".into());
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let b = r.next(out.last().copied())?;
        out.push(b)
    }
    r.finish()?;
    Ok(out)
}
// Recover actual original literal positions from the already parsed LZ streams.
// No second match parse. Predicted gaps are excluded from the plain split.
fn actual_ids(d: &[u8], m: &Match, split: bool, scheme: u8) -> Option<Vec<u8>> {
    let ct = class_table(scheme)?;
    let mut out = Vec::new();
    let mut pos = 0usize;
    let (mut ep, mut dp) = (0usize, 0usize);
    let mut recent = [0; 4];
    for &tok in &m.ctrl {
        let mut gap = (tok >> 4) as usize;
        let mut len = (tok & 15) as usize;
        if gap == 15 {
            gap = gap.checked_add(getvar(&m.extra, &mut ep).ok()?)?
        }
        if len == 15 {
            len = len.checked_add(getvar(&m.extra, &mut ep).ok()?)?
        }
        len = len.checked_add(4)?;
        let code = getvar(&m.dist, &mut dp).ok()?;
        let dist = if code < 4 { recent[code] } else { code - 3 };
        remember4(&mut recent, dist);
        if gap > d.len() - pos {
            return None;
        }
        if !split || !(gap > 0 && gap <= 64 && gap <= dist && dist <= pos) {
            for p in pos..pos + gap {
                out.push(if p == 0 { 0 } else { ct[d[p - 1] as usize] })
            }
        }
        pos += gap;
        if len > d.len() - pos {
            return None;
        }
        pos += len;
    }
    for p in pos..d.len() {
        out.push(if p == 0 { 0 } else { ct[d[p - 1] as usize] })
    }
    Some(out)
}
// ULZ2 control wrapper: token nibbles, extended lengths, distance MTF.
const CHDR: usize = 25;
fn split_control(m: &Match) -> Vec<u8> {
    let streams = [&m.ctrl[..], &m.extra[..], &m.dist[..]];
    let mut flags = 0u8;
    let enc: [Option<Vec<u8>>; 3] = std::array::from_fn(|i| entropy_channel(streams[i], false, 2));
    let stored: [&[u8]; 3] = std::array::from_fn(|i| enc[i].as_deref().unwrap_or(streams[i]));
    let mut out = Vec::with_capacity(CHDR + stored.iter().map(|v| v.len()).sum::<usize>());
    for i in 0..3 {
        if enc[i].is_some() {
            flags |= 1 << i
        }
    }
    out.push(flags);
    for i in 0..3 {
        put32(&mut out, streams[i].len());
        put32(&mut out, stored[i].len())
    }
    for v in stored {
        out.extend_from_slice(v)
    }
    out
}
fn unpack_split(d: &[u8], count: usize, raw: usize) -> R<[std::borrow::Cow<'_, [u8]>; 3]> {
    if d.len() < CHDR || d[0] > 7 {
        return Err("ULZ2 control header".into());
    }
    let mut rs = [0usize; 3];
    let mut ss = [0usize; 3];
    for i in 0..3 {
        rs[i] = read32(d, 1 + i * 8)?;
        ss[i] = read32(d, 5 + i * 8)?;
        if ss[i] > rs[i] {
            return Err("ULZ2 control sizes".into());
        }
    }
    if rs[0] != count
        || rs[1] > count * 10
        || rs[2] > count * 5
        || rs.iter().sum::<usize>() != raw
        || ss.iter().sum::<usize>() != d.len() - CHDR
    {
        return Err("ULZ2 control geometry".into());
    }
    let mut p = CHDR;
    let a = unpack_chan(&d[p..p + ss[0]], rs[0], d[0] & 1 != 0)?;
    p += ss[0];
    let b = unpack_chan(&d[p..p + ss[1]], rs[1], d[0] & 2 != 0)?;
    p += ss[1];
    let c = unpack_chan(&d[p..p + ss[2]], rs[2], d[0] & 4 != 0)?;
    Ok([a, b, c])
}
const LHDR: usize = 17;
fn split_literal(plain: &[u8], res: &[u8], scheme: Option<u8>, ids: Option<&[u8]>) -> Vec<u8> {
    let a = if let Some(k) = scheme {
        context_channel_ids(plain, k, ids)
    } else {
        entropy_channel(plain, true, 2)
    };
    let b = entropy_channel(res, true, 2);
    let aa = a.as_deref().unwrap_or(plain);
    let bb = b.as_deref().unwrap_or(res);
    let mut out = Vec::with_capacity(LHDR + aa.len() + bb.len());
    out.push(u8::from(a.is_some()) | (u8::from(b.is_some()) << 1));
    put32(&mut out, plain.len());
    put32(&mut out, aa.len());
    put32(&mut out, res.len());
    put32(&mut out, bb.len());
    out.extend_from_slice(aa);
    out.extend_from_slice(bb);
    out
}
fn unpack_lit(
    d: &[u8],
    raw: usize,
    context: bool,
) -> R<(LiteralSource<'_>, std::borrow::Cow<'_, [u8]>)> {
    if d.len() < LHDR || d[0] > 3 {
        return Err("ULZ3 literal header".into());
    }
    let pr = read32(d, 1)?;
    let ps = read32(d, 5)?;
    let rr = read32(d, 9)?;
    let rs = read32(d, 13)?;
    if rr == 0
        || pr > raw
        || rr != raw - pr
        || ps > pr
        || rs > rr
        || ps > d.len() - LHDR
        || rs != d.len() - LHDR - ps
    {
        return Err("ULZ3 literal geometry".into());
    }
    let a = unpack_literal_source(&d[LHDR..LHDR + ps], pr, d[0] & 1 != 0, context)?;
    let b = unpack_chan(&d[LHDR + ps..], rr, d[0] & 2 != 0)?;
    Ok((a, b))
}
/// Return None when raw storage is smaller. Mode1 token-only fastest;
/// mode2 optional own order-0 rANS on literal/control channels.
pub fn encode_mode(data: &[u8], mode: u8) -> Option<Vec<u8>> {
    if data.len() < 64 || data.len() > MAX_DATA || !(1..=22).contains(&mode) {
        return None;
    }
    let scheme = if (16..=19).contains(&mode) {
        Some((mode - 16) & 1)
    } else if mode >= 21 {
        Some(mode - 19)
    } else {
        None
    };
    let wide = (18..=20).contains(&mode);
    let mode = if mode >= 16 { 15 } else { mode };
    let m = if wide {
        parse_impl_inner::<true>(data, 15, true)
    } else {
        parse(data, mode)
    };
    let mut flags = 0u8;
    let a = if mode >= 4 {
        Some(split_control(&m))
    } else {
        entropy_channel(&m.ctrl, false, mode)
    };
    let mut predictor = 0u8;
    let literal = |d: &[u8]| {
        if let Some(k) = scheme {
            if k >= 2 {
                let ids = actual_ids(data, &m, false, k)?;
                context_channel_ids(d, k, Some(&ids))
            } else {
                context_channel(d, k)
            }
        } else {
            entropy_channel(d, true, mode)
        }
    };
    let b = if let (Some(ref z), Some(ref plain)) = (&m.pred, &m.plain) {
        let raw = sample_entropy(&m.lit) * m.lit.len() as f64 / 8.0;
        let split =
            (sample_entropy(plain) * plain.len() as f64 + sample_entropy(z) * z.len() as f64) / 8.0;
        if z.len() >= 256 && split + 192.0 < raw * 0.985 {
            let ids = scheme
                .filter(|&k| k >= 2)
                .and_then(|k| actual_ids(data, &m, true, k));
            let v = split_literal(plain, z, scheme, ids.as_deref());
            if v.len() < m.lit.len() {
                predictor = if mode == 5 { 1 } else { 2 };
                Some(v)
            } else {
                literal(&m.lit)
            }
        } else {
            literal(&m.lit)
        }
    } else {
        literal(&m.lit)
    };
    let ac = a.as_deref().unwrap_or(&m.ctrl);
    let bc = b.as_deref().unwrap_or(&m.lit);
    if a.is_some() {
        flags |= 1
    }
    if b.is_some() {
        flags |= 2
    }
    // Avoid converting effectively incompressible media to tiny-gain frames.
    if HDR + ac.len() + bc.len() + ((data.len() / 200).clamp(64, 2048)) >= data.len() {
        return None;
    }
    let mut out = Vec::with_capacity(HDR + ac.len() + bc.len());
    out.extend_from_slice(if scheme.is_some() {
        b"ULZ4"
    } else if predictor != 0 {
        b"ULZ3"
    } else if mode >= 4 {
        b"ULZ2"
    } else {
        b"ULZ1"
    });
    put32(&mut out, data.len());
    put32(&mut out, m.count);
    put32(&mut out, m.ctrl.len() + m.extra.len() + m.dist.len());
    put32(&mut out, ac.len());
    put32(&mut out, m.lit.len());
    put32(&mut out, bc.len());
    put32(&mut out, crc(data) as usize);
    put32(&mut out, 0);
    out.push(flags);
    out.extend_from_slice(&[predictor, 0, 0]);
    debug_assert_eq!(out.len(), HDR);
    out.extend_from_slice(ac);
    out.extend_from_slice(bc);
    let check = crc(&out[HDR..]);
    out[32..36].copy_from_slice(&check.to_le_bytes());
    Some(out)
}
#[allow(dead_code)]
pub fn encode(data: &[u8]) -> Option<Vec<u8>> {
    encode_mode(data, 2)
}
fn unpack_chan(d: &[u8], raw: usize, encoded: bool) -> R<std::borrow::Cow<'_, [u8]>> {
    if encoded {
        if raw == 0 || d.len() >= raw {
            return Err("ULZ entropy length".into());
        }
        if d.first() != Some(&0) {
            return Err("ULZ entropy mode".into());
        }
        rans_decode(d, raw).map(std::borrow::Cow::Owned)
    } else if d.len() == raw {
        Ok(std::borrow::Cow::Borrowed(d))
    } else {
        Err("ULZ raw channel".into())
    }
}
fn unpack_chan_context(
    d: &[u8],
    raw: usize,
    encoded: bool,
    context: bool,
) -> R<std::borrow::Cow<'_, [u8]>> {
    if context && encoded && d.first() == Some(&1) {
        if raw == 0 || d.len() >= raw {
            return Err("ULZ4 entropy length".into());
        }
        context_decode(d, raw).map(std::borrow::Cow::Owned)
    } else {
        unpack_chan(d, raw, encoded)
    }
}
enum LiteralSource<'a> {
    Bytes(std::borrow::Cow<'a, [u8]>, usize),
    Online(ContextReader<'a>),
}
impl LiteralSource<'_> {
    fn remaining(&self) -> usize {
        match self {
            Self::Bytes(b, p) => b.len() - *p,
            Self::Online(r) => r.n - r.i,
        }
    }
    fn append(&mut self, out: &mut Vec<u8>, n: usize) -> R<()> {
        if n > self.remaining() {
            return Err("ULZ literal bounds".into());
        }
        match self {
            Self::Bytes(b, p) => {
                out.extend_from_slice(&b[*p..*p + n]);
                *p += n
            }
            Self::Online(r) => {
                for _ in 0..n {
                    let b = r.next(out.last().copied())?;
                    out.push(b)
                }
            }
        }
        Ok(())
    }
    fn finish(&self) -> R<()> {
        match self {
            Self::Bytes(b, p) if *p == b.len() => Ok(()),
            Self::Online(r) => r.finish(),
            _ => Err("ULZ literal terminal".into()),
        }
    }
}
fn unpack_literal_source(
    d: &[u8],
    raw: usize,
    encoded: bool,
    context: bool,
) -> R<LiteralSource<'_>> {
    if context && encoded && d.first() == Some(&1) && d.get(1).is_some_and(|&x| x >= 2) {
        if raw == 0 || d.len() >= raw {
            return Err("ULZ4 online length".into());
        }
        Ok(LiteralSource::Online(ContextReader::new(d, raw)?))
    } else {
        Ok(LiteralSource::Bytes(
            unpack_chan_context(d, raw, encoded, context)?,
            0,
        ))
    }
}
/// Strict full output or error; never publishes partial output.
pub fn decode(d: &[u8], expected: usize) -> R<Vec<u8>> {
    if d.len() < HDR
        || d.len() >= expected
        || expected < 64
        || expected > MAX_DATA
        || (&d[..4] != b"ULZ1" && &d[..4] != b"ULZ2" && &d[..4] != b"ULZ3" && &d[..4] != b"ULZ4")
        || read32(d, 4)? != expected
        || d[36] > 3
        || d[38..40] != [0; 2]
        || if &d[..4] == b"ULZ3" {
            !(1..=2).contains(&d[37]) || d[36] & 2 == 0
        } else if &d[..4] == b"ULZ4" {
            d[37] > 2 || (d[37] != 0 && d[36] & 2 == 0)
        } else {
            d[37] != 0
        }
    {
        return Err("ULZ header".into());
    }
    let predictor = d[37];
    let modern = &d[..4] != b"ULZ1";
    let count = read32(d, 8)?;
    let cr = read32(d, 12)?;
    let cs = read32(d, 16)?;
    let lr = read32(d, 20)?;
    let ls = read32(d, 24)?;
    if count > expected / 4
        || cr > count * 16
        || cr > MAX_DATA * 2
        || lr > expected
        || cs > cr + if modern { CHDR } else { 0 }
        || ls > lr
        || cs > d.len() - HDR
        || ls != d.len() - HDR - cs
        || crc(&d[HDR..]) != read32(d, 32)? as u32
    {
        return Err("ULZ bounds/checksum".into());
    }
    let (c, extra, distances) = if modern {
        if d[36] & 1 == 0 {
            return Err("ULZ2 split flag".into());
        }
        let [a, b, c] = unpack_split(&d[HDR..HDR + cs], count, cr)?;
        (a, b, c)
    } else {
        (
            unpack_chan(&d[HDR..HDR + cs], cr, d[36] & 1 != 0)?,
            std::borrow::Cow::Borrowed(&[][..]),
            std::borrow::Cow::Borrowed(&[][..]),
        )
    };
    let (mut l, res) = if predictor != 0 {
        unpack_lit(&d[HDR + cs..], lr, &d[..4] == b"ULZ4")?
    } else {
        (
            unpack_literal_source(&d[HDR + cs..], lr, d[36] & 2 != 0, &d[..4] == b"ULZ4")?,
            std::borrow::Cow::Borrowed(&[][..]),
        )
    };
    let mut out = Vec::with_capacity(expected);
    let (mut cp, mut last, mut ep, mut dp, mut rp) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut recent = [0usize; 4];
    for _ in 0..count {
        let token = *c.get(cp).ok_or("ULZ token")?;
        cp += 1;
        let mut gap = (token >> 4) as usize;
        let mut len = (token & 15) as usize;
        if gap == 15 {
            gap = gap
                .checked_add(if modern {
                    getvar(&extra, &mut ep)?
                } else {
                    getvar(&c, &mut cp)?
                })
                .ok_or("ULZ gap overflow")?
        }
        if len == 15 {
            len = len
                .checked_add(if modern {
                    getvar(&extra, &mut ep)?
                } else {
                    getvar(&c, &mut cp)?
                })
                .ok_or("ULZ length overflow")?
        }
        len = len.checked_add(4).ok_or("ULZ length overflow")?;
        let dist = if modern {
            let code = getvar(&distances, &mut dp)?;
            let v = if code < 4 {
                recent[code]
            } else {
                let v = code - 3;
                if recent.contains(&v) {
                    return Err("ULZ2 noncanonical distance".into());
                }
                v
            };
            if v == 0 {
                return Err("ULZ2 zero distance".into());
            }
            remember4(&mut recent, v);
            v
        } else {
            let code = getvar(&c, &mut cp)?;
            let v = if code == 0 {
                last
            } else {
                if code == last {
                    return Err("ULZ noncanonical distance".into());
                }
                code
            };
            last = v;
            v
        };
        if gap > expected - out.len() {
            return Err("ULZ literal bounds".into());
        }
        if predictor != 0 && gap > 0 && gap <= 64 && gap <= dist && dist <= out.len() {
            if gap > res.len() - rp {
                return Err("ULZ3 residual bounds".into());
            }
            let src = out.len() - dist;
            for i in 0..gap {
                let x = res[rp + i];
                let y = out[src + i];
                out.push(if predictor == 1 {
                    x ^ y
                } else {
                    x.wrapping_add(y)
                });
            }
            rp += gap;
        } else {
            l.append(&mut out, gap)?;
        }
        if dist == 0 || dist > out.len() || len > expected - out.len() {
            return Err("ULZ match bounds".into());
        }
        // Nonoverlap bulk copy; overlap expands in geometric steps.
        let at = out.len();
        let src = at - dist;
        let first = dist.min(len);
        // Bounds checked immediately above: dist<=at, len<=expected-at.
        // Capacity is expected; each non-overlapping source range is initialized
        // before it is copied. Geometric continuation copies at most made bytes.
        unsafe {
            let base = out.as_mut_ptr();
            std::ptr::copy_nonoverlapping(base.add(src), base.add(at), first);
            let mut rem = len - first;
            let mut made = first;
            while rem > 0 {
                let k = rem.min(made);
                std::ptr::copy_nonoverlapping(base.add(at), base.add(at + made), k);
                rem -= k;
                made += k
            }
            out.set_len(at + len);
        }
    }
    if cp != c.len()
        || ep != extra.len()
        || dp != distances.len()
        || rp != res.len()
        || l.remaining() != expected - out.len()
    {
        return Err("ULZ terminal".into());
    }
    let tail = expected - out.len();
    l.append(&mut out, tail)?;
    l.finish()?;
    if crc(&out) != read32(d, 28)? as u32 {
        return Err("ULZ content CRC".into());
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
    fn exact() {
        for d in [
            vec![7; 100000],
            b"abcdefgh".repeat(20000),
            [rnd(10000, 154), rnd(10000, 154), rnd(10000, 154)].concat(),
            (0..150000)
                .map(|i| ((i * 13 + (i >> 8)) % 251) as u8)
                .collect(),
            (0..65536).map(|i| (i % 5) as u8).collect(),
        ] {
            for mode in 1..=2 {
                let v = encode_mode(&d, mode).unwrap();
                assert_eq!(decode(&v, d.len()).unwrap(), d)
            }
        }
    }
    #[test]
    fn malformed() {
        let d = b"012345678abcdef".repeat(10000);
        let v = encode(&d).unwrap();
        for i in 0..v.len() {
            let mut q = v.clone();
            q[i] ^= 255;
            assert!(decode(&q, d.len()).is_err(), "flip {i}");
        }
        for i in 0..v.len() {
            assert!(decode(&v[..i], d.len()).is_err())
        }
        let mut z = v.clone();
        z.push(0);
        assert!(decode(&z, d.len()).is_err());
    }
    #[test]
    fn fallback() {
        assert!(encode(&rnd(200000, 398)).is_none());
        assert!(encode(&[]).is_none());
    }
    #[test]
    fn entropy_exact() {
        let data = (0..200000)
            .map(|i| ((i * 13 + (i >> 5)) % 17) as u8)
            .collect::<Vec<_>>();
        let v = entropy_channel(&data, true, 2).unwrap();
        assert_eq!(rans_decode(&v, data.len()).unwrap(), data);
    }
}
#[cfg(test)]
mod context_tests {
    use super::*;
    fn markov(n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        let mut q = 123456789u32;
        let mut p = b'a';
        for i in 0..n {
            q ^= q << 13;
            q ^= q >> 17;
            q ^= q << 5;
            let x = if i % 3 == 0 {
                b'a' + (q % 26) as u8
            } else if p.is_ascii_alphabetic() {
                b'0' + (q % 10) as u8
            } else {
                b'a' + (q % 26) as u8
            };
            v.push(x);
            p = x
        }
        v
    }
    #[test]
    fn exact_context_modes() {
        let data = markov(180000);
        for scheme in 0..=3 {
            let ids: Vec<u8> = data
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    if i == 0 {
                        0
                    } else {
                        class_table(scheme).unwrap()[data[i - 1] as usize]
                    }
                })
                .collect();
            let z = context_channel_ids(&data, scheme, if scheme >= 2 { Some(&ids) } else { None })
                .unwrap();
            assert_eq!(z[0], 1);
            assert_eq!(z[1], scheme);
            let mut reader = ContextReader::new(&z, data.len()).unwrap();
            let mut out = Vec::new();
            for _ in 0..data.len() {
                let b = reader.next(out.last().copied()).unwrap();
                out.push(b)
            }
            reader.finish().unwrap();
            assert_eq!(out, data);
            for i in [0, 1, z.len() - 1] {
                let mut q = z.clone();
                q[i] ^= 255;
                assert!(context_decode(&q, data.len()).is_err() || scheme >= 2)
            }
            assert!(ContextReader::new(&z[..1], data.len()).is_err());
        }
    }
    #[test]
    fn whole_context_modes() {
        let data = markov(180000);
        for mode in 16..=22 {
            let z = encode_mode(&data, mode).unwrap();
            assert_eq!(decode(&z, data.len()).unwrap(), data);
            for n in [0, 39, z.len() - 1] {
                assert!(decode(&z[..n], data.len()).is_err())
            }
            if &z[..4] == b"ULZ4" {
                let cs = read32(&z, 16).unwrap();
                let lit = HDR + cs;
                for o in [lit, z.len() - 1] {
                    let mut q = z.clone();
                    q[o] ^= 255;
                    let c = crc(&q[HDR..]);
                    q[32..36].copy_from_slice(&c.to_le_bytes());
                    assert!(decode(&q, data.len()).is_err());
                }
                let mut q = z.clone();
                q[37] = 3;
                assert!(decode(&q, data.len()).is_err());
            }
        }
    }
}
