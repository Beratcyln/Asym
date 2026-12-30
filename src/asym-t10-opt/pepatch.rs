//! LZP1: sparse, disjoint prior-span patches over existing LZM9 tokens.
//! Source always entirely precedes target; copy then XOR before later
//! literal contexts. No opaque external codec or approximate reconstruction.
use super::{R, *};
const PATCH_HEADER: usize = 24;
const MIN_SPAN: usize = 32;
const MAX_SPAN: usize = 65536;
const MAX_PATCH: usize = 64;
const DENSITY: usize = 8;
#[derive(Clone, Copy, Default)]
struct Change {
    at: u16,
    delta: u8,
}
#[derive(Clone)]
struct NearHit {
    hit: Hit,
    changes: [Change; MAX_PATCH],
    n: usize,
}
impl Default for NearHit {
    fn default() -> Self {
        Self {
            hit: Hit::default(),
            changes: [Change::default(); MAX_PATCH],
            n: 0,
        }
    }
}
#[inline]
fn eq8(d: &[u8], a: usize, b: usize) -> bool {
    u64::from_le_bytes(d[a..a + 8].try_into().unwrap())
        == u64::from_le_bytes(d[b..b + 8].try_into().unwrap())
}
fn exact_split_cost(
    model: &BitCost,
    qbits: usize,
    p: usize,
    gap: usize,
    dist_code: usize,
    span: usize,
    exact: usize,
    changes: &[Change],
) -> usize {
    let mut total =
        model.ctrl(0, gap) + model.ctrl(1, exact - MIN_MATCH) + model.ctrl(2, dist_code) + 32;
    let mut at = exact;
    let mut pending = 0usize;
    for (i, c) in changes.iter().enumerate() {
        let off = c.at as usize;
        if off > at {
            let r = off - at;
            let literal = model.lit(p + at, r, qbits);
            let control = if r >= MIN_MATCH {
                model.ctrl(0, pending) + model.ctrl(1, r - MIN_MATCH) + model.ctrl(2, 0) + 32
            } else {
                usize::MAX
            };
            if control < literal {
                total += control;
                pending = 0
            } else {
                total += literal;
                pending += r
            }
        }
        // Changed bytes consume one literal each in the conservative ordinary parse.
        total += model.lit(p + off, 1, qbits);
        pending += 1;
        at = off + 1;
        if i + 1 == changes.len() && at < span {
            let r = span - at;
            let lit = model.lit(p + at, r, qbits);
            let control = if r >= MIN_MATCH {
                model.ctrl(0, pending) + model.ctrl(1, r - MIN_MATCH) + model.ctrl(2, 0) + 32
            } else {
                usize::MAX
            };
            total += lit.min(control);
        }
    }
    total
}
#[inline]
fn sparse16(d: &[u8], a: usize, b: usize) -> bool {
    let x = u64::from_le_bytes(d[a..a + 8].try_into().unwrap())
        ^ u64::from_le_bytes(d[b..b + 8].try_into().unwrap());
    let y = u64::from_le_bytes(d[a + 8..a + 16].try_into().unwrap())
        ^ u64::from_le_bytes(d[b + 8..b + 16].try_into().unwrap());
    // count differing bytes; no allocation and only on failed exact-anchor bridge.
    x.to_le_bytes()
        .into_iter()
        .chain(y.to_le_bytes())
        .filter(|&v| v != 0)
        .count()
        <= 2
}
fn extend(
    d: &[u8],
    p: usize,
    dist: usize,
    exact: usize,
    gap: usize,
    recent: &[usize; 4],
    model: &BitCost,
    qbits: usize,
    base: Hit,
    min_prefix: usize,
    token_index: usize,
    last_patch: Option<usize>,
    refined: bool,
) -> Option<NearHit> {
    if dist == 0 || dist > p || exact < min_prefix {
        return None;
    }
    let q = p - dist;
    let cap = dist.min(d.len() - p).min(MAX_SPAN);
    if exact + 9 > cap {
        return None;
    }
    // A small mismatching region followed by a real 8-byte anchor is evidence
    // worth pursuing; otherwise avoid expensive speculative scanning.
    let mut n = 0;
    let mut changes = [Change::default(); MAX_PATCH];
    let mut end = exact;
    let mut best = NearHit::default();
    best.hit = base;
    let dc = recent.iter().position(|&x| x == dist).unwrap_or(dist + 3);
    let fixed = model.ctrl(0, gap) + model.ctrl(2, dc) + 32;
    let mut patch_bytes = varlen(last_patch.map_or(token_index + 1, |x| token_index - x)) + 1; // token delta, count
    let mut last_off = None;
    while n < MAX_PATCH && end + 9 <= cap {
        let max_bridge = (cap - end - 8).min(4);
        let mut bridge = 0;
        for k in 1..=max_bridge {
            if eq8(d, p + end + k, q + end + k) {
                bridge = k;
                break;
            }
        }
        if bridge == 0 && refined && end + 16 <= cap && sparse16(d, p + end, q + end) {
            bridge = 16
        }
        if bridge == 0 {
            break;
        }
        let old_n = n;
        for k in end..end + bridge {
            let xor = d[p + k] ^ d[q + k];
            if xor != 0 {
                if n == MAX_PATCH {
                    break;
                }
                changes[n] = Change {
                    at: k as u16,
                    delta: xor,
                };
                n += 1;
                patch_bytes += varlen(last_off.map_or(k + 1, |x| k - x)) + 1;
                last_off = Some(k);
            }
        }
        if n == old_n
            || n > MAX_PATCH
            || n - old_n
                < (0..bridge)
                    .filter(|&k| d[p + end + k] != d[q + end + k])
                    .count()
        {
            break;
        }
        let start = end + bridge;
        let matched = common(&d[p + start..p + cap], &d[q + start..q + cap]);
        if matched < 8 && !refined {
            break;
        }
        end = start + matched;
        // Bound patch density and stop if the candidate no longer looks sparse.
        if n * DENSITY > end {
            break;
        }
        if end >= MIN_SPAN && end >= base.len + 16 {
            let lit = model.lit(p, end, qbits);
            let ctrl = fixed + model.ctrl(1, end - MIN_MATCH);
            // Charge full raw offset/XOR bytes and token metadata even if eventual
            // rANS saves some. Require a meaningful margin over the exact incumbent.
            let patch_cost = if refined {
                // Approximate entropy-coded split streams: index/count overhead
                // plus 10 bits/changed byte. Require advantage over exact same-source
                // segmentation, not merely gain over the initial match. This is a
                // conservative parser heuristic; final actual packed bytes still decide.
                (12 + n * 10) * 32
            } else {
                patch_bytes * 256
            };
            let gain = lit as i64 - (ctrl + patch_cost) as i64;
            if gain > best.hit.gain + 192 {
                let worthwhile = if refined {
                    ctrl + patch_cost + 64
                        < exact_split_cost(model, qbits, p, gap, dc, end, exact, &changes[..n])
                } else {
                    true
                };
                if worthwhile {
                    best.hit = Hit {
                        len: end,
                        dist,
                        gain,
                    };
                    best.n = n;
                    best.changes = changes;
                }
            }
        }
    }
    (best.n != 0).then_some(best)
}
fn choose(
    d: &[u8],
    p: usize,
    gap: usize,
    recent: &[usize; 4],
    model: &BitCost,
    qbits: usize,
    hit: Hit,
    min_prefix: usize,
    token_index: usize,
    last_patch: Option<usize>,
    refined: bool,
) -> Option<NearHit> {
    if hit.len < min_prefix {
        return None;
    }
    let mut best = extend(
        d,
        p,
        hit.dist,
        hit.len,
        gap,
        recent,
        model,
        qbits,
        hit,
        min_prefix,
        token_index,
        last_patch,
        refined,
    );
    // At most one additional aligned recent-source candidate. It often
    // survives an isolated changed relocation even when a short exact match
    // to another location is stronger in the ordinary match finder.
    let dist = recent[0];
    if dist != 0
        && dist != hit.dist
        && dist <= p
        && dist >= MIN_SPAN
        && p + min_prefix <= d.len()
        && eq8(d, p, p - dist)
    {
        let cap = dist.min(d.len() - p).min(MAX_SPAN);
        let q = p - dist;
        let exact = common(&d[p..p + cap], &d[q..q + cap]);
        let incumbent = best.as_ref().map_or(hit, |x| x.hit);
        if let Some(v) = extend(
            d,
            p,
            dist,
            exact,
            gap,
            recent,
            model,
            qbits,
            incumbent,
            min_prefix,
            token_index,
            last_patch,
            refined,
        ) {
            best = Some(v)
        }
    }
    best
}
fn match_patch(
    data: &[u8],
    stride: usize,
    cost_mode: u8,
    min_prefix: usize,
    refined: bool,
) -> Option<(Streams, Vec<u8>, usize, usize)> {
    if data.len() < MIN_SPAN
        || data.len() > MAX_DATA
        || !matches!(cost_mode, 5 | 6)
        || !matches!(min_prefix, 8 | 12 | 16)
    {
        return None;
    }
    let mut f = Finder::new(&[], data, stride);
    f.enable_deep(stride, 0);
    let cost = if cost_mode == 5 { 2 } else { 3 };
    let mut model = BitCost::new(data, f.qbits, cost);
    let mut s = Streams {
        data: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        count: 0,
        need_history: 0,
        min_match: MIN_MATCH,
        near3: false,
    };
    let mut recent = [0usize; 4];
    let (mut p, mut pending) = (0usize, 0usize);
    let mut raw = Vec::new();
    let mut patch_records = 0usize;
    let mut patch_bytes = 0usize;
    let mut last_patch = None;
    while p + MIN_MATCH <= data.len() {
        let hit = f.find_cost(p, p - pending, &recent, Some(&model));
        if hit.len == 0 {
            f.insert(p);
            p += 1;
            continue;
        }
        let near = choose(
            data,
            p,
            p - pending,
            &recent,
            &model,
            f.qbits,
            hit,
            min_prefix,
            s.count,
            last_patch,
            refined,
        );
        // Preserve v27 lazy matching on ordinary tokens. A selected patched span
        // is already substantially longer than the exact candidate.
        if near.is_none() && hit.len < 64 && p + 1 + MIN_MATCH <= data.len() {
            f.insert(p);
            let next = f.find_cost(p + 1, p + 1 - pending, &recent, Some(&model));
            if next.gain > hit.gain + 64 {
                p += 1;
                continue;
            }
        }
        let chosen = if let Some(v) = near {
            let delta = last_patch.map_or(s.count + 1, |x| s.count - x);
            var(&mut raw, delta);
            var(&mut raw, v.n);
            let mut last = None;
            for c in &v.changes[..v.n] {
                let off = c.at as usize;
                var(&mut raw, last.map_or(off + 1, |x| off - x));
                raw.push(c.delta);
                last = Some(off);
            }
            last_patch = Some(s.count);
            patch_records += 1;
            patch_bytes += v.n;
            v.hit
        } else {
            hit
        };
        let gap = p - pending;
        s.data[0].extend_from_slice(&data[pending..p]);
        var(&mut s.data[1], gap);
        var(&mut s.data[2], chosen.len - MIN_MATCH);
        let dc = remember(&mut recent, chosen.dist);
        var(&mut s.data[3], dc);
        model.update([gap, chosen.len - MIN_MATCH, dc]);
        s.count += 1;
        f.skip(p, chosen.len);
        p += chosen.len;
        pending = p;
    }
    s.data[0].extend_from_slice(&data[pending..]);
    if s.count == 0 {
        return None;
    }
    Some((s, raw, patch_records, patch_bytes))
}
fn split_encode(raw: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0;
    let count = getvar(raw, &mut pos).ok()?;
    if count == 0 {
        return None;
    }
    let (mut token, mut counts, mut offs, mut xors) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..count {
        let a = pos;
        let _ = getvar(raw, &mut pos).ok()?;
        token.extend_from_slice(&raw[a..pos]);
        let n = getvar(raw, &mut pos).ok()?;
        if n == 0 || n > MAX_PATCH {
            return None;
        }
        counts.push(n as u8);
        for _ in 0..n {
            let a = pos;
            let _ = getvar(raw, &mut pos).ok()?;
            offs.extend_from_slice(&raw[a..pos]);
            xors.push(*raw.get(pos)?);
            pos += 1;
        }
    }
    if pos != raw.len() {
        return None;
    }
    let xs = [token, counts, offs, xors];
    let mut out = b"SPT1".to_vec();
    put32(&mut out, count);
    out.extend_from_slice(&[0; 4]);
    let mut flags = 0u8;
    let mut parts = Vec::new();
    for (i, x) in xs.iter().enumerate() {
        let best = if let Some(y) = rans_encode(x, true) {
            flags |= 1 << i;
            y
        } else {
            x.clone()
        };
        put32(&mut out, x.len());
        put32(&mut out, best.len());
        parts.push(best);
    }
    out[8] = flags;
    for q in parts {
        out.extend(q)
    }
    Some(out)
}
fn split_decode(stored: &[u8], raw_len: usize, total: usize) -> R<Vec<u8>> {
    const H: usize = 44;
    if stored.len() < H || &stored[..4] != b"SPT1" || stored[8] > 15 || stored[9..12] != [0; 3] {
        return Err("LZP split header".into());
    }
    let count = read32(stored, 4)?;
    if count == 0 || count > total || count > raw_len {
        return Err("LZP split record count".into());
    }
    let mut p = H;
    let mut vals: Vec<Vec<u8>> = Vec::new();
    let mut sum = varlen(count);
    for i in 0..4 {
        let raw = read32(stored, 12 + i * 8)?;
        let n = read32(stored, 16 + i * 8)?;
        sum = sum.checked_add(raw).ok_or("LZP split raw overflow")?;
        if raw == 0 || raw > raw_len || sum > raw_len || n == 0 || n > raw || n > stored.len() - p {
            return Err("LZP split bounds".into());
        }
        let v = &stored[p..p + n];
        let compressed = stored[8] & (1 << i) != 0;
        let a = if compressed && n < raw {
            rans_decode(v, raw)?
        } else if !compressed && n == raw {
            v.to_vec()
        } else {
            return Err("LZP split encoding".into());
        };
        if a.len() != raw {
            return Err("LZP split raw size".into());
        }
        vals.push(a);
        p += n;
    }
    if p != stored.len() || sum != raw_len || vals[1].len() != count {
        return Err("LZP split geometry".into());
    }
    let mut raw = Vec::with_capacity(raw_len);
    var(&mut raw, count);
    let (mut t, mut o, mut x) = (0, 0, 0);
    for i in 0..count {
        let d = getvar(&vals[0], &mut t)?;
        var(&mut raw, d);
        let n = vals[1][i] as usize;
        if n == 0 || n > MAX_PATCH {
            return Err("LZP split patch count".into());
        }
        var(&mut raw, n);
        for _ in 0..n {
            let d = getvar(&vals[2], &mut o)?;
            var(&mut raw, d);
            raw.push(*vals[3].get(x).ok_or("LZP split value")?);
            x += 1;
        }
        if raw.len() > raw_len {
            return Err("LZP split output cap".into());
        }
    }
    if t != vals[0].len() || o != vals[2].len() || x != vals[3].len() || raw.len() != raw_len {
        return Err("LZP split terminal".into());
    }
    Ok(raw)
}
pub(super) fn encode<F>(
    data: &[u8],
    limit: usize,
    cost_mode: u8,
    context: u8,
    min_prefix: usize,
    residual: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    let limit = limit.min(data.len());
    if limit <= HEADER + PATCH_HEADER {
        return None;
    }
    // min_prefix high bit selects refined segmentation-aware patch search.
    let refined = min_prefix >= 32;
    let min_prefix = min_prefix % 32;
    let (s, raw, records, changes) = match_patch(data, 4, cost_mode, min_prefix, refined)?;
    if records == 0 {
        return frame_limited_inner(data, s, limit, 3, residual, Some(&[]), context);
    }
    let mut payload = Vec::with_capacity(raw.len() + 5);
    var(&mut payload, records);
    payload.extend(raw);
    let raw_len = payload.len();
    if raw_len > data.len() {
        return None;
    }
    let split = if refined {
        split_encode(&payload)
    } else {
        None
    };
    let (mut kind, mut stored) = if let Some(v) = rans_encode(&payload, true) {
        (1u8, v)
    } else {
        (0u8, payload)
    };
    if let Some(v) = split {
        if v.len() < stored.len() {
            kind = 2;
            stored = v
        }
    }
    let stored_len = stored.len();
    let overhead = PATCH_HEADER.checked_add(stored.len())?;
    if overhead >= limit {
        return None;
    }
    let inner = frame_limited_inner(data, s, limit - overhead, 3, residual, Some(&[]), context)?;
    let mut out = b"LZP1".to_vec();
    put32(&mut out, inner.len());
    put32(&mut out, raw_len);
    put32(&mut out, stored.len());
    out.push(kind);
    out.extend_from_slice(&[0; 3]);
    put32(&mut out, 0);
    out.extend(inner);
    out.extend(stored);
    if out.len() >= limit {
        return None;
    }
    let check = crc(&out[PATCH_HEADER..]);
    out[20..24].copy_from_slice(&check.to_le_bytes());
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PEPATCH records={} bytes={} raw_patch={} stored_patch={} kind={} frame={}",
            records,
            changes,
            raw_len,
            stored_len,
            kind,
            out.len()
        );
    }
    Some(out)
}
pub(super) struct PatchReader {
    raw: Vec<u8>,
    pos: usize,
    left: usize,
    next: usize,
    total: usize,
}
impl PatchReader {
    fn new(raw: Vec<u8>, total: usize) -> R<Self> {
        let mut pos = 0;
        let left = getvar(&raw, &mut pos)?;
        if left == 0 || left > total {
            return Err("LZP patch count".into());
        }
        let delta = getvar(&raw, &mut pos)?;
        if delta == 0 || delta > total {
            return Err("LZP first token".into());
        }
        Ok(Self {
            raw,
            pos,
            left,
            next: delta - 1,
            total,
        })
    }
    pub(super) fn apply(&mut self, token: usize, len: usize, dist: usize, out: &mut [u8]) -> R<()> {
        if self.left == 0 || token < self.next {
            return Ok(());
        }
        if token != self.next || len < MIN_SPAN || len > MAX_SPAN || dist < len || len > out.len() {
            return Err("LZP disjoint span".into());
        }
        let n = getvar(&self.raw, &mut self.pos)?;
        if n == 0 || n > MAX_PATCH || n * DENSITY > len {
            return Err("LZP sparse count".into());
        }
        let start = out.len() - len;
        let mut last = None;
        for _ in 0..n {
            let delta = getvar(&self.raw, &mut self.pos)?;
            if delta == 0 {
                return Err("LZP offset delta".into());
            }
            let off = match last {
                None => delta - 1,
                Some(p) => usize::checked_add(p, delta).ok_or("LZP offset overflow")?,
            };
            if off >= len {
                return Err("LZP offset bounds".into());
            }
            let xor = *self.raw.get(self.pos).ok_or("LZP truncated value")?;
            self.pos += 1;
            if xor == 0 {
                return Err("LZP zero change".into());
            }
            out[start + off] ^= xor;
            last = Some(off);
        }
        self.left -= 1;
        if self.left != 0 {
            let delta = getvar(&self.raw, &mut self.pos)?;
            if delta == 0 {
                return Err("LZP token delta".into());
            }
            self.next = self.next.checked_add(delta).ok_or("LZP token overflow")?;
            if self.next >= self.total {
                return Err("LZP token bounds".into());
            }
        }
        Ok(())
    }
    pub(super) fn finish(&self) -> R<()> {
        if self.left != 0 || self.pos != self.raw.len() {
            Err("LZP terminal".into())
        } else {
            Ok(())
        }
    }
}
pub(super) fn open(encoded: &[u8], expected: usize) -> R<(&[u8], PatchReader)> {
    if expected > MAX_DATA
        || encoded.len() <= PATCH_HEADER + HEADER
        || encoded.len() >= expected
        || &encoded[..4] != b"LZP1"
        || encoded[16] > 2
        || encoded[17..20] != [0; 3]
    {
        return Err("LZP geometry".into());
    }
    let n = read32(encoded, 4)?;
    let raw = read32(encoded, 8)?;
    let stored = read32(encoded, 12)?;
    if n < HEADER
        || n > encoded.len() - PATCH_HEADER
        || stored != encoded.len() - PATCH_HEADER - n
        || raw == 0
        || raw > expected
        || stored == 0
        || stored > raw
        || crc(&encoded[PATCH_HEADER..]) != read32(encoded, 20)? as u32
    {
        return Err("LZP lengths/CRC".into());
    }
    let inner = &encoded[PATCH_HEADER..PATCH_HEADER + n];
    if &inner[..4] != b"LZM9" || read32(inner, 8)? != expected || read32(inner, 12)? != 0 {
        return Err("LZP inner geometry".into());
    }
    let total = read32(inner, 16)?;
    if total == 0 || total > expected / MIN_MATCH {
        return Err("LZP token count".into());
    }
    let stored_data = &encoded[PATCH_HEADER + n..];
    let data = match encoded[16] {
        0 if stored == raw => stored_data.to_vec(),
        1 if stored < raw => rans_decode(stored_data, raw)?,
        2 if stored < raw => split_decode(stored_data, raw, total)?,
        _ => return Err("LZP patch coding".into()),
    };
    if data.len() != raw {
        return Err("LZP patch size".into());
    }
    Ok((inner, PatchReader::new(data, total)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rnd(n: usize) -> Vec<u8> {
        let mut x = 0x28c0f1d5u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }
    #[test]
    fn sparse_copies_exact() {
        let a = rnd(16384);
        let mut b = a.clone();
        for p in (64..b.len()).step_by(177) {
            b[p] ^= 0x55;
            b[p + 1] ^= 0x21;
        }
        let mut d = a.clone();
        d.extend_from_slice(&b);
        d.extend_from_slice(&a);
        let z = encode(&d, d.len(), 5, 10, 8, |_| None).unwrap();
        assert!(z.starts_with(b"LZP1"));
        assert_eq!(super::super::decode(&z, d.len(), &[]).unwrap(), d);
        for cut in [0, 4, 16, PATCH_HEADER, z.len() - 1] {
            assert!(super::super::decode(&z[..cut], d.len(), &[]).is_err())
        }
        let mut v = z.clone();
        v[20] ^= 1;
        assert!(super::super::decode(&v, d.len(), &[]).is_err());
        let mut v = z.clone();
        v.push(0);
        assert!(super::super::decode(&v, d.len(), &[]).is_err());
    }
    #[test]
    fn patch_bounds() {
        // count=1, token=0, one diff at offset0.
        let a = vec![1, 1, 1, 1, 1];
        let mut r = PatchReader::new(a.clone(), 1).unwrap();
        let mut o = vec![0; 64];
        assert!(r.apply(0, 32, 31, &mut o).is_err());
        let mut r = PatchReader::new(a, 1).unwrap();
        r.apply(0, 32, 32, &mut o).unwrap();
        r.finish().unwrap();
        assert_eq!(o[32], 1);
        for a in [
            vec![1, 1, 1, 0, 1],
            vec![1, 1, 1, 33, 1],
            vec![1, 1, 1, 1, 0],
            vec![1, 1, 0],
        ] {
            let mut r = PatchReader::new(a, 1).unwrap();
            assert!(r.apply(0, 32, 32, &mut o).is_err());
        }
    }
}
#[cfg(test)]
mod combined_patch_tests {
    use super::*;
    #[test]
    fn split_roundtrip() {
        let mut raw = vec![];
        var(&mut raw, 1024);
        for i in 0..1024 {
            var(&mut raw, 1 + (i % 2));
            var(&mut raw, 4);
            for j in 0..4 {
                var(&mut raw, 1 + ((i + j) % 2));
                raw.push(1 + (j % 2) as u8)
            }
        }
        let z = split_encode(&raw).unwrap();
        assert_eq!(split_decode(&z, raw.len(), 2048).unwrap(), raw);
        assert!(split_decode(&z[..z.len() - 1], raw.len(), 2048).is_err());
        assert!(split_decode(&z, raw.len() - 1, 2048).is_err());
        let mut v = z.clone();
        v[8] = 255;
        assert!(split_decode(&v, raw.len(), 2048).is_err());
    }
    #[test]
    fn all_contexts_roundtrip() {
        let mut x = 17u32;
        let a: Vec<u8> = (0..32768)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                if i % 2 == 0 {
                    x as u8
                } else {
                    (x as u8) & 31
                }
            })
            .collect();
        let mut b = a.clone();
        for i in (57..b.len()).step_by(211) {
            b[i] ^= 0x55;
            b[i + 1] ^= 0x21;
        }
        let mut d = a.clone();
        d.extend_from_slice(&b);
        d.extend_from_slice(&a);
        for c in [10, 14, 50, 51, 52, 53, 60, 61, 62] {
            for mode in [40usize, 48] {
                let z = encode(&d, d.len(), 5, c, mode, |_| None).unwrap();
                assert_eq!(super::super::decode(&z, d.len(), &[]).unwrap(), d);
                assert!(super::super::decode(&z[..z.len() - 1], d.len(), &[]).is_err());
            }
        }
    }
}
