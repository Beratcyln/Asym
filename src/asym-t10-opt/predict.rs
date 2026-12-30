/* Multi-source exact literal prediction. Child module of match9. */
use super::{getvar, put32, rans_decode, rans_encode, read32, remember, Streams, MAX_DATA, R};
const ESC: u8 = 8;
const MIN_LIT: usize = 4096;
const HEADER: usize = 22;
const CHOICES: usize = 9;
fn back(h: &[u8], d: &[u8], p: usize, dist: usize) -> u8 {
    if dist == 0 || dist > h.len() + p {
        return 0;
    }
    if dist <= p {
        d[p - dist]
    } else {
        h[h.len() - (dist - p)]
    }
}
#[inline]
fn vals(h: &[u8], d: &[u8], p: usize, r: &[usize; 4]) -> [u8; CHOICES] {
    [
        back(h, d, p, r[0]),
        back(h, d, p, r[1]),
        back(h, d, p, 1),
        back(h, d, p, 2),
        back(h, d, p, 4),
        back(h, d, p, 8),
        back(h, d, p, 16),
        0,
        0,
    ]
}
fn literals<F: FnMut(usize, &[usize; 4])>(dlen: usize, s: &Streams, mut f: F) -> Option<()> {
    let mut cp = [0; 4];
    let mut pos = 0usize;
    let mut recent = [0; 4];
    let mut seen = 0;
    for _ in 0..s.count {
        let gap = getvar(&s.data[1], &mut cp[1]).ok()?;
        let len = getvar(&s.data[2], &mut cp[2])
            .ok()?
            .checked_add(s.min_match)?;
        let code = getvar(&s.data[3], &mut cp[3]).ok()?;
        let dist = if code < 4 { recent[code] } else { code - 3 };
        if gap > dlen - pos {
            return None;
        }
        for p in pos..pos + gap {
            f(p, &recent)
        }
        seen += gap;
        pos += gap;
        if len > dlen - pos || dist == 0 {
            return None;
        }
        remember(&mut recent, dist);
        pos += len;
    }
    for p in pos..dlen {
        f(p, &recent)
    }
    seen += dlen - pos;
    (seen == s.data[0].len()).then_some(())
}
// Walk upcoming match metadata. The next source can be known before
// emitting a literal gap, provided its referenced byte precedes the output.
fn literals_next<F: FnMut(usize, &[usize; 4], usize)>(
    dlen: usize,
    s: &Streams,
    mut f: F,
) -> Option<()> {
    let mut cp = [0; 4];
    let mut pos = 0;
    let mut recent = [0; 4];
    let mut seen = 0;
    for _ in 0..s.count {
        let gap = getvar(&s.data[1], &mut cp[1]).ok()?;
        let len = getvar(&s.data[2], &mut cp[2])
            .ok()?
            .checked_add(s.min_match)?;
        let code = getvar(&s.data[3], &mut cp[3]).ok()?;
        let dist = if code < 4 { recent[code] } else { code - 3 };
        if gap > dlen - pos || dist == 0 {
            return None;
        }
        for j in 0..gap {
            f(pos + j, &recent, dist)
        }
        seen += gap;
        pos += gap;
        if len > dlen - pos {
            return None;
        }
        remember(&mut recent, dist);
        pos += len;
    }
    for j in pos..dlen {
        f(j, &recent, 0)
    }
    seen += dlen - pos;
    (seen == s.data[0].len() && (1..4).all(|i| cp[i] == s.data[i].len())).then_some(())
}
#[inline(always)]
fn next_context(
    h: &[u8],
    d: &[u8],
    p: usize,
    r: &[usize; 4],
    nd: usize,
    policy: u8,
) -> (u16, Option<u8>) {
    let (c, last) = pl_context(h, d, p, r);
    if nd == 0 || nd > h.len() + p {
        return (c, last);
    }
    if policy == 1 || r[0] == 0 || last.is_none() {
        return (c, Some(back(h, d, p, nd)));
    }
    // Local, causal agreement. Score previous bytes only; choose among
    // aligned sources without a per-literal selector. Break ties to recent.
    let mut best = 0i32;
    let mut pred = last;
    for dist in [r[0], nd, r[1]] {
        if dist == 0 || dist > h.len() + p {
            continue;
        }
        let mut score = 0;
        for k in 1..=3 {
            if p + h.len() >= k + dist {
                let x = back(h, d, p, k);
                let y = back(h, d, p, k + dist);
                if x == y {
                    score += 4 - k as i32
                } else {
                    score -= 1
                }
            }
        }
        if score > best {
            best = score;
            pred = Some(back(h, d, p, dist));
        }
    }
    (c, pred)
}
fn literal_contexts<F: FnMut(usize, u16, Option<u8>)>(
    h: &[u8],
    d: &[u8],
    s: &Streams,
    policy: u8,
    mut f: F,
) -> Option<()> {
    if policy == 0 {
        literals(d.len(), s, |p, r| {
            let (c, b) = pl_context(h, d, p, r);
            f(p, c, b)
        })
    } else {
        literals_next(d.len(), s, |p, r, nd| {
            let (c, b) = next_context(h, d, p, r, nd, policy);
            f(p, c, b)
        })
    }
}
fn stream(d: &[u8], order1: bool) -> (u8, Vec<u8>) {
    if let Some(z) = rans_encode(d, order1) {
        (1, z)
    } else {
        (0, d.to_vec())
    }
}
fn unstream(mode: u8, d: &[u8], raw: usize) -> R<Vec<u8>> {
    if raw > MAX_DATA {
        return Err("prediction stream raw cap".into());
    }
    match mode {
        0 if d.len() == raw => Ok(d.to_vec()),
        1 if !d.is_empty() && d.len() < raw => rans_decode(d, raw),
        _ => Err("prediction stream encoding".into()),
    }
}
fn frame(mode: u8, first: &[u8], second: &[u8], meta: &[u8]) -> Vec<u8> {
    let (a, x) = stream(first, true);
    let (b, y) = stream(second, true);
    let mut out = Vec::with_capacity(HEADER + meta.len() + x.len() + y.len());
    out.extend_from_slice(b"MPD1");
    out.push(mode);
    out.push(a | (b << 1));
    put32(&mut out, first.len());
    put32(&mut out, x.len());
    put32(&mut out, second.len());
    put32(&mut out, y.len());
    out.extend_from_slice(meta);
    out.extend_from_slice(&x);
    out.extend_from_slice(&y);
    out
}
const CLASSES: usize = 8;
#[inline]
fn class(p: usize, r: &[usize; 4]) -> usize {
    (p & 3) + if r[0] != 0 { 4 } else { 0 }
}
fn entropy(h: &[u32; 256]) -> f64 {
    let n = h.iter().map(|&x| x as u64).sum::<u64>() as f64;
    h.iter()
        .filter(|&&x| x > 0)
        .map(|&x| x as f64 * (n / x as f64).log2())
        .sum()
}
pub(super) fn encode(data: &[u8], history: &[u8], s: &Streams, limit: usize) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || limit < HEADER || s.need_history > history.len() {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    // Sample model selection first: only build full candidates when a bounded
    // sample indicates meaningful gain, or near enough to account for order-1.
    let mut hist = vec![[[0u32; 256]; CHOICES]; CLASSES];
    let mut sh = [0u32; 256];
    let mut eh = [0u32; 256];
    let stride = n.div_ceil(65536).max(1);
    let mut i = 0usize;
    let mut sampled = 0usize;
    literals(data.len(), s, |p, r| {
        if i % stride == 0 {
            let v = vals(h, data, p, r);
            let x = data[p];
            let c = class(p, r);
            let k = v[..ESC as usize]
                .iter()
                .position(|&y| x == y)
                .map_or(ESC, |z| z as u8);
            sh[k as usize] += 1;
            if k == ESC {
                eh[x as usize] += 1
            }
            for j in 0..CHOICES {
                hist[c][j][x.wrapping_sub(v[j]) as usize] += 1
            }
            sampled += 1;
        }
        i += 1;
    })?;
    let estimate = |bits: f64| bits * (n as f64 / sampled.max(1) as f64) / 8.0;
    let mut best = None;
    if (sh[ESC as usize] as usize) * 100 <= sampled * 94
        && estimate(entropy(&sh) + entropy(&eh)) <= limit as f64 * 1.35
    {
        let mut sel = Vec::with_capacity(n);
        let mut esc = Vec::new();
        literals(data.len(), s, |p, r| {
            let v = vals(h, data, p, r);
            let x = data[p];
            let k = v[..ESC as usize]
                .iter()
                .position(|&y| x == y)
                .map_or(ESC, |z| z as u8);
            sel.push(k);
            if k == ESC {
                esc.push(x)
            }
        })?;
        let a = frame(0, &sel, &esc, &[]);
        if a.len() < limit {
            best = Some(a)
        }
    }
    // Per-class fixed source chosen from actual sample entropy, no per-byte selector.
    let mut choice = [8u8; CLASSES];
    let mut combined = [0u32; 256];
    for c in 0..CLASSES {
        let mut base = entropy(&hist[c][8]);
        for j in 0..8 {
            let e = entropy(&hist[c][j]);
            if e + 16.0 < base {
                choice[c] = j as u8;
                base = e
            }
        }
        for j in 0..256 {
            combined[j] += hist[c][choice[c] as usize][j]
        }
    }
    let cap = best.as_ref().map_or(limit, |x: &Vec<u8>| x.len());
    if choice.iter().any(|&x| x != 8) && estimate(entropy(&combined)) <= cap as f64 * 1.35 {
        let mut delta = Vec::with_capacity(n);
        literals(data.len(), s, |p, r| {
            let v = vals(h, data, p, r);
            delta.push(data[p].wrapping_sub(v[choice[class(p, r)] as usize]));
        })?;
        let a = frame(1, &delta, &[], &choice);
        if a.len() < cap {
            best = Some(a)
        }
    }
    best
}
#[path = "routedliteral.rs"]
mod routedliteral;
pub(super) fn encode_rlc(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    routedliteral::encode(data, history, s, limit, mode)
}
pub(super) fn encode_rlh(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    routedliteral::encode_hybrid(data, history, s, limit, mode)
        .or_else(|| encode_next_context(data, history, s, limit, 1))
}
pub(super) struct Reader {
    rlh: Option<routedliteral::HybridReader>,
    rlc: Option<routedliteral::Reader>,
    token: Option<super::tokenliteral::Reader>,
    nib: Option<NibReader>,
    routed: Option<ContextRansReader>,
    context: Option<crate::maxmodel::LiteralDecoder>,
    mode: u8,
    choice: [u8; CLASSES],
    first: Vec<u8>,
    second: Vec<u8>,
    a: usize,
    b: usize,
}
impl Reader {
    pub(super) fn new(d: &[u8], n: usize) -> R<Self> {
        if d.starts_with(b"RLH1") {
            return Ok(Self {
                rlh: Some(routedliteral::HybridReader::new(d, n)?),
                rlc: None,
                token: None,
                nib: None,
                routed: None,
                context: None,
                mode: 0,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.starts_with(b"RLC1") {
            return Ok(Self {
                rlh: None,
                rlc: Some(routedliteral::Reader::new(d, n)?),
                token: None,
                nib: None,
                routed: None,
                context: None,
                mode: 0,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.starts_with(b"TLR1") || d.starts_with(b"TLR2") {
            return Ok(Self {
                rlh: None,
                rlc: None,
                token: Some(super::tokenliteral::Reader::new(d, n)?),
                nib: None,
                routed: None,
                context: None,
                mode: 0,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.starts_with(b"NIB2")
            || d.starts_with(b"NIB3")
            || d.starts_with(b"NIB4")
            || d.starts_with(b"NPN1")
            || d.starts_with(b"NPN2")
        {
            let mode = if d.starts_with(b"NPN1") {
                2
            } else if d.starts_with(b"NPN2") {
                3
            } else {
                0
            };
            return Ok(Self {
                rlh: None,
                rlc: None,
                token: None,
                nib: Some(NibReader::new(d, n)?),
                routed: None,
                context: None,
                mode,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.starts_with(b"CRN2") || d.starts_with(b"CRN3") {
            return Ok(Self {
                rlh: None,
                rlc: None,
                token: None,
                nib: None,
                routed: Some(ContextRansReader::new(d, n)?),
                context: None,
                mode: 0,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.starts_with(b"LPC1") || d.starts_with(b"LPN1") || d.starts_with(b"LPN2") {
            let mode = if d.starts_with(b"LPN1") {
                2
            } else if d.starts_with(b"LPN2") {
                3
            } else {
                0
            };
            return Ok(Self {
                rlh: None,
                rlc: None,
                token: None,
                nib: None,
                routed: None,
                context: Some(crate::maxmodel::LiteralDecoder::new(d, n)?),
                mode,
                choice: [0; CLASSES],
                first: vec![],
                second: vec![],
                a: 0,
                b: 0,
            });
        }
        if d.len() < HEADER
            || &d[..4] != b"MPD1"
            || n < MIN_LIT
            || n > MAX_DATA
            || d[4] > 1
            || d[5] > 3
        {
            return Err("prediction header".into());
        }
        let mode = d[4];
        let a = read32(d, 6)?;
        let x = read32(d, 10)?;
        let b = read32(d, 14)?;
        let y = read32(d, 18)?;
        let mut choice = [8u8; CLASSES];
        let start = HEADER + if mode == 1 { CLASSES } else { 0 };
        if a != n
            || b > n
            || (mode == 1 && b != 0)
            || start > d.len()
            || x > d.len() - start
            || y != d.len() - start - x
        {
            return Err("prediction lengths".into());
        }
        if mode == 1 {
            choice.copy_from_slice(&d[HEADER..start]);
            if choice.iter().any(|&x| x >= CHOICES as u8) {
                return Err("prediction source".into());
            }
        }
        let first = unstream(d[5] & 1, &d[start..start + x], a)?;
        let second = unstream(d[5] >> 1, &d[start + x..], b)?;
        if mode == 0
            && (first.iter().any(|&x| x > ESC) || first.iter().filter(|&&x| x == ESC).count() != b)
        {
            return Err("prediction selector".into());
        }
        Ok(Self {
            rlh: None,
            rlc: None,
            token: None,
            nib: None,
            routed: None,
            context: None,
            mode,
            choice,
            first,
            second,
            a: 0,
            b: 0,
        })
    }
    pub(super) fn append_tokens(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        recent: &[usize; 4],
        count: usize,
        next_len: usize,
        next_dist: usize,
    ) -> R<()> {
        if count == 0 {
            return Ok(());
        }
        if let Some(q) = self.rlh.as_mut() {
            return q.append(h, out, recent, count, next_dist);
        }
        if let Some(q) = self.rlc.as_mut() {
            return q.append(h, out, recent, count, next_dist);
        }
        if let Some(q) = self.token.as_mut() {
            return q.append(h, out, recent, count, next_len, next_dist);
        }
        if self.mode >= 2 {
            let policy = self.mode - 1;
            if let Some(q) = self.context.as_mut() {
                // LPN1: for a locally available source, both current context and
                // source position advance by one. Avoid re-deriving per-literal geometry.
                let p = out.len();
                let dist = if next_dist == 0 { recent[0] } else { next_dist };
                if policy == 1 && p >= 2 && dist != 0 && dist <= p {
                    let mut c = ((out[p - 2] as u16) << 8) | out[p - 1] as u16;
                    let mut src = p - dist;
                    for _ in 0..count {
                        let b = q.pop(c, Some(out[src]))?;
                        out.push(b);
                        c = (c << 8) | b as u16;
                        src += 1;
                    }
                    return Ok(());
                }
                for _ in 0..count {
                    let (c, b) = next_context(h, out, out.len(), recent, next_dist, policy);
                    out.push(q.pop(c, b)?)
                }
                return Ok(());
            }
            if let Some(q) = self.nib.as_mut() {
                for _ in 0..count {
                    let (c, b) = next_context(h, out, out.len(), recent, next_dist, policy);
                    out.push(q.pop(c, b)?)
                }
                return Ok(());
            }
        }
        self.append(h, out, recent, count)
    }
    pub(super) fn append(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        recent: &[usize; 4],
        count: usize,
    ) -> R<()> {
        if self.token.is_some() || self.rlc.is_some() || self.rlh.is_some() {
            return Err("token metadata required".into());
        }
        if let Some(q) = self.nib.as_mut() {
            for _ in 0..count {
                let (c, b) = pl_context(h, out, out.len(), recent);
                out.push(q.pop(c, b)?);
            }
            return Ok(());
        }
        if let Some(q) = self.routed.as_mut() {
            for _ in 0..count {
                let (c, b) = routed_context(h, out, out.len(), recent, q.mode);
                out.push(q.pop(c, b)?);
            }
            return Ok(());
        }
        if let Some(q) = self.context.as_mut() {
            for _ in 0..count {
                let (c, b) = pl_context(h, out, out.len(), recent);
                out.push(q.pop(c, b)?);
            }
            return Ok(());
        }
        if count > self.first.len() - self.a {
            return Err("prediction literal bounds".into());
        }
        for _ in 0..count {
            let p = out.len();
            let v = vals(h, out, p, recent);
            let z = self.first[self.a];
            self.a += 1;
            let x = if self.mode == 1 {
                z.wrapping_add(v[self.choice[class(p, recent)] as usize])
            } else if z == ESC {
                let x = *self.second.get(self.b).ok_or("prediction escape EOF")?;
                self.b += 1;
                x
            } else {
                v[z as usize]
            };
            out.push(x);
        }
        Ok(())
    }
    pub(super) fn finish(&self) -> R<()> {
        if let Some(q) = self.rlh.as_ref() {
            return q.finish();
        }
        if let Some(q) = self.rlc.as_ref() {
            return q.finish();
        }
        if let Some(q) = self.token.as_ref() {
            return q.finish();
        }
        if let Some(q) = self.nib.as_ref() {
            return q.finish();
        }
        if let Some(q) = self.routed.as_ref() {
            return q.finish();
        }
        if let Some(q) = self.context.as_ref() {
            return q.finish();
        }
        if self.a != self.first.len() || self.b != self.second.len() {
            Err("prediction terminal".into())
        } else {
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selector_exact() {
        let mut first = vec![2u8; 4096];
        first[0] = ESC;
        let z = frame(0, &first, b"X", &[]);
        let mut r = Reader::new(&z, 4096).unwrap();
        let mut out = Vec::new();
        r.append(&[], &mut out, &[0; 4], 4096).unwrap();
        r.finish().unwrap();
        assert_eq!(out, vec![b'X'; 4096]);
        first[1] = 9;
        let z = frame(0, &first, b"X", &[]);
        assert!(Reader::new(&z, 4096).is_err());
    }
}

#[inline(always)]
fn pl_context(h: &[u8], d: &[u8], p: usize, r: &[usize; 4]) -> (u16, Option<u8>) {
    let c = if p >= 2 {
        ((d[p - 2] as u16) << 8) | d[p - 1] as u16
    } else {
        ((back(h, d, p, 2) as u16) << 8) | back(h, d, p, 1) as u16
    };
    let q = r[0];
    let source = if q == 0 {
        None
    } else if q <= p {
        Some(d[p - q])
    } else if q - p <= h.len() {
        Some(h[h.len() - (q - p)])
    } else {
        None
    };
    (c, source)
}
pub(super) fn encode_context(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || s.need_history > history.len() || limit < 13 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut e = crate::maxmodel::LiteralEncoder::new();
    literals(data.len(), s, |p, r| {
        let (c, b) = pl_context(h, data, p, r);
        e.push(data[p], c, b);
    })?;
    e.finish(limit)
}

pub(super) fn encode_next_context(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    policy: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || s.need_history > history.len() || limit < 13 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut e = crate::maxmodel::LiteralEncoder::new();
    literal_contexts(h, data, s, policy, |p, c, b| e.push(data[p], c, b))?;
    let mut v = e.finish(limit)?;
    v[..4].copy_from_slice(if policy == 1 { b"LPN1" } else { b"LPN2" });
    Some(v)
}
// CRN2: a two-level static byte-context model. Unlike the adaptive binary
// LPC1, contexts are estimated once, and each literal needs one rANS lookup.
// Previous real bytes and aligned source are derived after exact-copy tokens.
// Neither literal contexts nor source positions are stored per byte.
use super::{
    cost, exact_div, model, model_bytes, model_wire_len, read_table, var, Model, RANS_L, SCALE, TOT,
};
#[inline]
fn ctx_key(c: u16, src: u8, mode: u8) -> usize {
    if mode >= 3 {
        return c as usize;
    }
    let par = (c & 255) as usize;
    let child = if mode == 1 {
        (c >> 14) as usize
    } else if mode == 2 {
        (src >> 6) as usize
    } else {
        0
    };
    par | (child << 8)
}
#[inline]
fn ctx_symbol(b: u8, src: u8, m: u8) -> u8 {
    match m {
        1 => b ^ src,
        2 => b.wrapping_sub(src),
        _ => b,
    }
}
#[inline]
fn ctx_inverse(b: u8, src: u8, m: u8) -> u8 {
    match m {
        1 => b ^ src,
        2 => b.wrapping_add(src),
        _ => b,
    }
}
// A phase-aware static table: the four positions of an instruction select
// context, with a reconstructed preceding byte or same phase previous word.
// The match plan and immutable shared dictionary remain untouched.
#[inline(always)]
fn routed_context(h: &[u8], d: &[u8], p: usize, r: &[usize; 4], mode: u8) -> (u16, Option<u8>) {
    if mode < 4 {
        return pl_context(h, d, p, r);
    }
    let prev = back(h, d, p, if mode == 4 { 1 } else { 4 });
    let src = if mode == 4 {
        Some(back(h, d, p, 4))
    } else {
        Some(back(h, d, p, r[0]))
    };
    ((((p & 3) as u16) << 8) | prev as u16, src)
}

pub(super) fn encode_routed(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || s.need_history > history.len() || limit < 300 || mode > 5 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut ctx = Vec::with_capacity(n);
    let mut sources = Vec::with_capacity(n);
    let mut stats = vec![[[0u32; 256]; 3]; 256];
    literals(data.len(), s, |p, r| {
        let (c, b) = routed_context(h, data, p, r, mode);
        let z = b.unwrap_or(0);
        ctx.push(c);
        sources.push(z);
        let par = (c & 255) as usize;
        let x = data[p];
        for m in 0..3 {
            stats[par][m][ctx_symbol(x, z, m as u8) as usize] += 1;
        }
    })?;
    if ctx.len() != n {
        return None;
    }
    let mut pred = [0u8; 256];
    for k in 0..256 {
        let mut v = entropy(&stats[k][0]);
        for m in 1..3 {
            let e = entropy(&stats[k][m]);
            if e + 32. < v {
                v = e;
                pred[k] = m as u8
            }
        }
    }
    let keys = if mode == 0 {
        256
    } else if mode == 3 {
        65536
    } else {
        1024
    };
    let mut h0 = [0u32; 256];
    let mut hs = vec![[0u32; 256]; 256];
    let mut active = Vec::new();
    let mut map = vec![usize::MAX; keys];
    if mode == 3 {
        let mut freq = vec![0u32; keys];
        for &c in &ctx {
            freq[c as usize] += 1
        }
        active = (0..keys).filter(|&k| freq[k] >= 128).collect();
        active.sort_unstable_by_key(|&k| (std::cmp::Reverse(freq[k]), k));
        active.truncate(2048);
        active.sort_unstable();
    } else if mode != 0 {
        active = (0..keys).collect();
    }
    for (i, &k) in active.iter().enumerate() {
        map[k] = i;
    }
    let mut hc = vec![[0u32; 256]; active.len()];
    let mut symbols = Vec::with_capacity(n);
    let mut ids = Vec::with_capacity(n);
    for i in 0..n {
        let par = (ctx[i] & 255) as usize;
        let k = ctx_key(ctx[i], sources[i], mode);
        let x = ctx_symbol(s.data[0][i], sources[i], pred[par]);
        symbols.push(x);
        ids.push(k as u16);
        h0[x as usize] += 1;
        hs[par][x as usize] += 1;
        if map[k] != usize::MAX {
            hc[map[k]][x as usize] += 1;
        }
    }
    let global = model(&h0);
    let mut parents: Vec<Option<Model>> = (0..256).map(|_| None).collect();
    let mut children: Vec<Option<Box<Model>>> = (0..keys).map(|_| None).collect();
    for (k, h) in hs.iter().enumerate() {
        let size = h.iter().sum::<u32>();
        if size < 96 {
            continue;
        }
        let m = model(h);
        if cost(h, &global) - cost(h, &m) > 8. * (model_wire_len(&m) + 2) as f64 + 32. {
            parents[k] = Some(m)
        }
    }
    if mode != 0 {
        for (i, h) in hc.iter().enumerate() {
            let k = active[i];
            if h.iter().sum::<u32>() < 128 {
                continue;
            }
            let m = model(h);
            let base = parents[k & 255].as_ref().unwrap_or(&global);
            if cost(h, base) - cost(h, &m) > 8. * (model_wire_len(&m) + 3) as f64 + 48. {
                children[k] = Some(Box::new(m))
            }
        }
    }
    let mut out = if mode >= 4 {
        b"CRN3".to_vec()
    } else {
        b"CRN2".to_vec()
    };
    put32(&mut out, n);
    out.push(mode);
    out.extend_from_slice(&pred);
    out.extend_from_slice(&model_bytes(&global));
    var(&mut out, parents.iter().filter(|v| v.is_some()).count());
    for (k, m) in parents.iter().enumerate() {
        if let Some(m) = m {
            out.push(k as u8);
            out.extend_from_slice(&model_bytes(m));
        }
    }
    var(&mut out, children.iter().filter(|v| v.is_some()).count());
    for (k, m) in children.iter().enumerate() {
        if let Some(m) = m {
            out.extend_from_slice(&(k as u16).to_le_bytes());
            out.extend_from_slice(&model_bytes(m));
        }
    }
    if out.len() + 16 >= limit {
        return None;
    }
    let mut x = [RANS_L; 4];
    let mut rev = Vec::with_capacity(n / 2);
    for i in (0..n).rev() {
        let k = ids[i] as usize;
        let m = children[k]
            .as_deref()
            .or(parents[k & 255].as_ref())
            .unwrap_or(&global);
        let b = symbols[i] as usize;
        let f = m.f[b] as u32;
        let c = m.start[b] as u32;
        let state = &mut x[i & 3];
        let lim = ((RANS_L >> SCALE) << 8) * f;
        while *state >= lim {
            rev.push(*state as u8);
            *state >>= 8
        }
        let q = exact_div(*state, f);
        *state = (q << SCALE) + (*state - q * f) + c;
    }
    if out.len() + 16 + rev.len() >= limit {
        return None;
    }
    for state in x {
        out.extend_from_slice(&state.to_le_bytes())
    }
    out.extend(rev.into_iter().rev());
    Some(out)
}
struct ContextRansReader {
    mode: u8,
    pred: [u8; 256],
    global: Box<[u32; TOT]>,
    parents: Vec<Option<Box<[u32; TOT]>>>,
    children: Vec<Option<Box<[u32; TOT]>>>,
    x: [u32; 4],
    body: Vec<u8>,
    pos: usize,
    done: usize,
    expected: usize,
}
impl ContextRansReader {
    fn new(d: &[u8], n: usize) -> R<Self> {
        if d.len() < 282
            || !(d.starts_with(b"CRN2") && d[8] <= 3
                || d.starts_with(b"CRN3") && (4..=5).contains(&d[8]))
            || n < MIN_LIT
            || n > MAX_DATA
            || d.len() >= n
            || read32(d, 4)? != n
        {
            return Err("CRN geometry".into());
        }
        let mode = d[8];
        let mut pred = [0u8; 256];
        pred.copy_from_slice(&d[9..265]);
        if pred.iter().any(|&x| x > 2) {
            return Err("CRN predictor".into());
        }
        let mut p = 265;
        let global = read_table(d, &mut p)?;
        let mut parents: Vec<Option<Box<[u32; TOT]>>> = (0..256).map(|_| None).collect();
        let keys = if mode == 0 {
            256
        } else if mode == 3 {
            65536
        } else {
            1024
        };
        let mut children: Vec<Option<Box<[u32; TOT]>>> = (0..keys).map(|_| None).collect();
        let count = getvar(d, &mut p)?;
        if count > 256 {
            return Err("CRN parent count".into());
        }
        let mut last = None;
        for _ in 0..count {
            let k = *d.get(p).ok_or("CRN parent key")? as usize;
            p += 1;
            if last.is_some_and(|v| v >= k) {
                return Err("CRN parent order".into());
            }
            last = Some(k);
            parents[k] = Some(read_table(d, &mut p)?);
        }
        let count = getvar(d, &mut p)?;
        if count > keys.min(2048) || mode == 0 && count != 0 {
            return Err("CRN child count".into());
        }
        let mut last = None;
        for _ in 0..count {
            let k = u16::from_le_bytes(d.get(p..p + 2).ok_or("CRN child key")?.try_into().unwrap())
                as usize;
            p += 2;
            if k >= keys || last.is_some_and(|v| v >= k) {
                return Err("CRN child order".into());
            }
            last = Some(k);
            children[k] = Some(read_table(d, &mut p)?);
        }
        let mut x = [0; 4];
        for state in &mut x {
            *state = read32(d, p)? as u32;
            p += 4;
            if *state < RANS_L || *state >= (RANS_L << 8) {
                return Err("CRN state".into());
            }
        }
        Ok(Self {
            mode,
            pred,
            global,
            parents,
            children,
            x,
            body: d[p..].to_vec(),
            pos: 0,
            done: 0,
            expected: n,
        })
    }
    #[inline(always)]
    fn pop(&mut self, c: u16, src: Option<u8>) -> R<u8> {
        if self.done >= self.expected {
            return Err("CRN literal count".into());
        }
        let z = src.unwrap_or(0);
        let k = ctx_key(c, z, self.mode);
        let t = self.children[k]
            .as_deref()
            .or(self.parents[k & 255].as_deref())
            .unwrap_or(&self.global);
        let state = &mut self.x[self.done & 3];
        let v = t[(*state & (TOT as u32 - 1)) as usize];
        *state = ((v >> 20) + 1) * (*state >> SCALE) + ((v >> 8) & (TOT as u32 - 1));
        while *state < RANS_L {
            *state = (*state << 8) | *self.body.get(self.pos).ok_or("CRN truncated")? as u32;
            self.pos += 1;
        }
        self.done += 1;
        Ok(ctx_inverse(v as u8, z, self.pred[k & 255]))
    }
    fn finish(&self) -> R<()> {
        if self.done != self.expected
            || self.pos != self.body.len()
            || self.x.iter().any(|&v| v != RANS_L)
        {
            Err("CRN terminal".into())
        } else {
            Ok(())
        }
    }
}

// NIB2: two adaptive 16-symbol CDF steps per literal rather than eight
// binary decisions. Layout and coding differ from LPC1. Tables are adapted
// with bounded integer cumulative updates, using SSE2 on x86-64.
const NIB_INIT: [u16; 16] = [
    256, 512, 768, 1024, 1280, 1536, 1792, 2048, 2304, 2560, 2816, 3072, 3328, 3584, 3840, 4096,
];
#[derive(Clone, Copy)]
struct NCell {
    tag: u32,
    n: u16,
    cdf: [u16; 16],
}
impl NCell {
    const INIT: Self = Self {
        tag: 0,
        n: 0,
        cdf: NIB_INIT,
    };
    #[inline(always)]
    fn learn(&mut self, s: u8, slow: bool) {
        let rate = if self.n < 8 {
            2
        } else if self.n < 32 {
            4
        } else if slow && self.n >= 96 {
            6
        } else {
            5
        };
        cdf_update(&mut self.cdf, s, rate);
        self.n = self.n.saturating_add(1);
    }
}
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn cdf_update(cdf: &mut [u16; 16], s: u8, rate: i32) {
    use std::arch::x86_64::*;
    // SSE2 is mandatory on x86-64. Arrays have 16 initialized u16 values;
    // both unaligned loads/stores are in-bounds.
    unsafe {
        let sym = _mm_set1_epi16(s as i16);
        let add = _mm_set1_epi16(4080);
        let shift = _mm_cvtsi32_si128(rate);
        for k in 0..2 {
            let ix = if k == 0 {
                _mm_setr_epi16(1, 2, 3, 4, 5, 6, 7, 8)
            } else {
                _mm_setr_epi16(9, 10, 11, 12, 13, 14, 15, 16)
            };
            let cur = _mm_loadu_si128(cdf.as_ptr().add(k * 8) as *const __m128i);
            let target = _mm_add_epi16(ix, _mm_and_si128(_mm_cmpgt_epi16(ix, sym), add));
            let v = _mm_add_epi16(cur, _mm_sra_epi16(_mm_sub_epi16(target, cur), shift));
            _mm_storeu_si128(cdf.as_mut_ptr().add(k * 8) as *mut __m128i, v);
        }
    }
}
#[cfg(not(target_arch = "x86_64"))]
fn cdf_update(cdf: &mut [u16; 16], s: u8, rate: i32) {
    for i in 0..16 {
        let target = if i >= s as usize { 4081 + i } else { i + 1 } as i32;
        let old = cdf[i] as i32;
        cdf[i] = (old + ((target - old) >> rate)) as u16
    }
}
#[inline(always)]
fn cdf_avg(a: [u16; 16], b: [u16; 16]) -> [u16; 16] {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        let mut out = [0u16; 16];
        unsafe {
            for k in 0..2 {
                let p = _mm_loadu_si128(a.as_ptr().add(k * 8) as *const __m128i);
                let q = _mm_loadu_si128(b.as_ptr().add(k * 8) as *const __m128i);
                _mm_storeu_si128(
                    out.as_mut_ptr().add(k * 8) as *mut __m128i,
                    _mm_avg_epu16(p, q),
                );
            }
        }
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        std::array::from_fn(|i| ((a[i] as u32 + b[i] as u32 + 1) >> 1) as u16)
    }
}
#[inline(always)]
fn cdf_find(c: &[u16; 16], q: u32) -> Option<usize> {
    if q >= 4096 {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        unsafe {
            let v = _mm_set1_epi16(q as i16);
            let a = _mm_movemask_epi8(_mm_cmpgt_epi16(
                _mm_loadu_si128(c.as_ptr() as *const __m128i),
                v,
            )) as u32;
            if a != 0 {
                return Some((a.trailing_zeros() / 2) as usize);
            }
            let b = _mm_movemask_epi8(_mm_cmpgt_epi16(
                _mm_loadu_si128(c.as_ptr().add(8) as *const __m128i),
                v,
            )) as u32;
            if b != 0 {
                return Some(8 + (b.trailing_zeros() / 2) as usize);
            }
        }
        None
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        c.iter().position(|&x| x as u32 > q)
    }
}

// NIB4: exact previous-two-byte context for high nibble, pooled context
// for low nibble. All context identifiers are bounded direct indices;
// no hash tags or collisions. The reduced mode uses coarser low contexts
// and a source-class mid model to trim cache footprint.
#[derive(Clone, Copy)]
struct DCell {
    cdf: [u16; 16],
    n: u16,
}
impl DCell {
    const INIT: Self = Self {
        cdf: NIB_INIT,
        n: 0,
    };
    #[inline(always)]
    fn learn(&mut self, s: u8) {
        let rate = if self.n < 8 {
            2
        } else if self.n < 32 {
            4
        } else if self.n >= 96 {
            6
        } else {
            5
        };
        cdf_update(&mut self.cdf, s, rate);
        self.n = self.n.saturating_add(1);
    }
    #[inline(always)]
    fn learn_sampled(&mut self, s: u8, scale: i32) {
        let rate = if self.n < 8 {
            2
        } else if self.n < 32 {
            4
        } else if self.n >= 96 {
            6
        } else {
            5
        };
        cdf_update(&mut self.cdf, s, (rate - scale).max(2));
        self.n = self.n.saturating_add(1);
    }
}
struct DirectNibModel {
    root: [DCell; 17],
    parent: Vec<DCell>,
    child: Vec<DCell>,
    mid: Vec<DCell>,
    small: bool,
    sampled: bool,
    tick: usize,
}
impl DirectNibModel {
    fn new(small: bool, sampled: bool) -> Self {
        Self {
            root: [DCell::INIT; 17],
            parent: vec![DCell::INIT; 17 * 256],
            child: vec![DCell::INIT; 65536 + if small { 16384 } else { 65536 }],
            mid: vec![DCell::INIT; 4096 + 16384],
            small,
            sampled,
            tick: 0,
        }
    }
    #[inline(always)]
    fn indices(&self, ctx: u16, lane: usize, source: u8) -> (usize, usize, usize) {
        let p = ctx as usize & 255;
        let h = ctx as usize >> 8;
        let parent = p * 17 + lane;
        if lane == 0 {
            (parent, ctx as usize, (h >> 4) * 256 + p)
        } else {
            let lo = lane - 1;
            let hi_group = if self.small { h >> 6 } else { h >> 4 };
            let mid_group = if self.small {
                source as usize >> 6
            } else {
                h >> 6
            };
            (
                parent,
                65536 + hi_group * 4096 + p * 16 + lo,
                4096 + mid_group * 4096 + p * 16 + lo,
            )
        }
    }
    #[inline(always)]
    fn probe(&self, ctx: u16, lane: usize, source: u8) -> ([u16; 16], usize, usize, usize) {
        let (p, i, mi) = self.indices(ctx, lane, source);
        let a = &self.parent[p];
        let b = &self.child[i];
        let q = &self.mid[mi];
        let mut c = if a.n == 0 {
            self.root[lane].cdf
        } else if a.n < 8 {
            cdf_avg(a.cdf, self.root[lane].cdf)
        } else {
            a.cdf
        };
        // A pooled coarse context can learn sooner than a collision-prone
        // exact model. Keep confidence thresholds conservative.
        if q.n >= 8 {
            c = cdf_avg(c, q.cdf);
            if q.n >= 96 {
                c = cdf_avg(c, q.cdf)
            }
        }
        if b.n >= 4 {
            c = cdf_avg(c, b.cdf);
            if b.n >= 48 {
                c = cdf_avg(c, b.cdf)
            }
        }
        (c, p, i, mi)
    }
    #[inline(always)]
    fn learn(&mut self, lane: usize, p: usize, i: usize, mi: usize, s: u8) {
        if self.sampled {
            // Low-order priors only get dominant weight while specific contexts
            // are sparse. Subsample their mature updates deterministically by
            // byte (both nibble lanes), compensating for the lower update rate.
            let byte = self.tick >> 1;
            self.tick = self.tick.wrapping_add(1);
            if self.parent[p].n < 8 {
                self.root[lane].learn(s)
            } else if byte & 3 == 0 {
                self.root[lane].learn_sampled(s, 2)
            }
            if self.child[i].n < 96 || self.mid[mi].n < 96 {
                self.parent[p].learn(s)
            } else if byte & 1 == 0 {
                self.parent[p].learn_sampled(s, 1)
            }
            self.child[i].learn(s);
            self.mid[mi].learn(s);
        } else {
            self.root[lane].learn(s);
            self.parent[p].learn(s);
            self.child[i].learn(s);
            self.mid[mi].learn(s);
        }
    }
}
struct NibModel {
    root: [NCell; 17],
    parent: Vec<NCell>,
    child: Vec<NCell>,
    mid: Option<Vec<NCell>>,
    direct: Option<DirectNibModel>,
    mode: u8,
}
impl NibModel {
    fn new(mode: u8) -> Self {
        Self {
            root: [NCell::INIT; 17],
            parent: if mode >= 4 {
                Vec::new()
            } else {
                vec![NCell::INIT; 17 * 256]
            },
            child: if mode >= 4 {
                Vec::new()
            } else {
                vec![NCell::INIT; 1 << 17]
            },
            mid: if (2..=3).contains(&mode) {
                Some(vec![NCell::INIT; 1 << 16])
            } else {
                None
            },
            direct: if mode >= 4 {
                Some(DirectNibModel::new(mode == 5, mode == 6))
            } else {
                None
            },
            mode,
        }
    }
    #[inline(always)]
    fn probe(&mut self, ctx: u16, lane: usize, source: u8) -> ([u16; 16], usize, usize, usize) {
        if let Some(d) = self.direct.as_ref() {
            return d.probe(ctx, lane, source);
        }
        let p = (ctx as usize & 255) * 17 + lane;
        // NIB2 included a coarse reference class in the exact context. NIB3
        // pools these observations, optionally with an intermediate 12-bit context.
        let key = ((ctx as u32) << 7)
            | ((lane as u32) << 2)
            | if self.mode == 0 {
                (source >> 6) as u32
            } else {
                0
            };
        let tag = super::hash32(key) | 1;
        let i = tag as usize & ((1 << 17) - 1);
        if self.child[i].tag != tag {
            self.child[i] = NCell { tag, ..NCell::INIT };
        }
        let a = &self.parent[p];
        let b = &self.child[i];
        let mut c = if a.n == 0 {
            self.root[lane].cdf
        } else if a.n < 8 {
            cdf_avg(a.cdf, self.root[lane].cdf)
        } else {
            a.cdf
        };
        let mut mi = 0;
        if let Some(m) = self.mid.as_mut() {
            let t = super::hash32((((ctx as u32) & 0xf0ff) << 5) | lane as u32) | 1;
            mi = t as usize & ((1 << 16) - 1);
            if m[mi].tag != t {
                m[mi] = NCell {
                    tag: t,
                    ..NCell::INIT
                };
            }
            let q = &m[mi];
            if q.n >= 8 {
                c = cdf_avg(c, q.cdf);
                if q.n >= if self.mode == 3 { 96 } else { 48 } {
                    c = cdf_avg(c, q.cdf)
                }
            }
        }
        if b.n >= 4 {
            c = cdf_avg(c, b.cdf);
            if b.n >= if self.mode == 3 { 48 } else { 24 } {
                c = cdf_avg(c, b.cdf)
            }
        }
        (c, p, i, mi)
    }
    #[inline(always)]
    fn learn(&mut self, lane: usize, p: usize, i: usize, mi: usize, s: u8) {
        if let Some(d) = self.direct.as_mut() {
            d.learn(lane, p, i, mi, s);
            return;
        }
        let slow = self.mode == 3;
        self.root[lane].learn(s, slow);
        self.parent[p].learn(s, slow);
        self.child[i].learn(s, slow);
        if let Some(m) = self.mid.as_mut() {
            m[mi].learn(s, slow)
        }
    }
}
const NIB_TOP: u32 = 1 << 24;
struct NibRange {
    low: u64,
    r: u32,
    cache: u8,
    pending: usize,
    out: Vec<u8>,
}
impl NibRange {
    fn new() -> Self {
        Self {
            low: 0,
            r: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }
    #[inline(always)]
    fn shift(&mut self) {
        let lo = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if lo < 0xff000000 || carry != 0 {
            self.out.push(self.cache.wrapping_add(carry));
            for _ in 1..self.pending {
                self.out.push(0xffu8.wrapping_add(carry))
            }
            self.cache = (lo >> 24) as u8;
            self.pending = 0
        }
        self.pending += 1;
        self.low = (lo << 8) as u64;
    }
    #[inline(always)]
    fn put(&mut self, c: &[u16; 16], s: u8) {
        let k = s as usize;
        let a = if k == 0 { 0 } else { c[k - 1] as u32 };
        let f = c[k] as u32 - a;
        let unit = self.r >> 12;
        self.low += unit as u64 * a as u64;
        self.r = unit * f;
        while self.r < NIB_TOP {
            self.r <<= 8;
            self.shift();
        }
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift()
        }
        self.out
    }
}
pub(super) fn encode_nib(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    encode_nib_next(data, history, s, limit, mode, 0)
}
pub(super) fn encode_nib_next(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
    policy: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || s.need_history > history.len() || limit <= 270 || mode > 6 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut ctx = Vec::with_capacity(n);
    let mut src = Vec::with_capacity(n);
    let mut stats = vec![[[0u32; 256]; 3]; 256];
    literal_contexts(h, data, s, policy, |p, c, b| {
        let z = b.unwrap_or(0);
        ctx.push(c);
        src.push(z);
        let par = (c & 255) as usize;
        let x = data[p];
        for m in 0..3 {
            stats[par][m][ctx_symbol(x, z, m as u8) as usize] += 1;
        }
    })?;
    if ctx.len() != n {
        return None;
    }
    let mut pred = [0u8; 256];
    for k in 0..256 {
        let mut v = entropy(&stats[k][0]);
        for m in 1..3 {
            let e = entropy(&stats[k][m]);
            if e + 32. < v {
                v = e;
                pred[k] = m as u8
            }
        }
    }
    let mut model = NibModel::new(mode);
    let mut e = NibRange::new();
    for i in 0..n {
        let c = ctx[i];
        let z = src[i];
        let b = ctx_symbol(s.data[0][i], z, pred[(c & 255) as usize]);
        let hi = b >> 4;
        let lo = b & 15;
        for (lane, sym) in [(0, hi), (1 + hi as usize, lo)] {
            let (cdf, p, k, mi) = model.probe(c, lane, z);
            e.put(&cdf, sym);
            model.learn(lane, p, k, mi, sym);
        }
        if e.out.len() + 264 >= limit {
            return None;
        }
    }
    let body = e.finish();
    if body.len() + 264 >= limit {
        return None;
    }
    let mut v = if policy == 1 {
        b"NPN1".to_vec()
    } else if policy == 2 {
        b"NPN2".to_vec()
    } else if mode == 0 {
        b"NIB2".to_vec()
    } else if mode <= 3 {
        b"NIB3".to_vec()
    } else {
        b"NIB4".to_vec()
    };
    put32(&mut v, n);
    if mode != 0 {
        v.push(mode)
    }
    v.extend_from_slice(&pred);
    v.extend(body);
    if v.len() >= limit {
        return None;
    }
    Some(v)
}
struct NibReader {
    model: NibModel,
    pred: [u8; 256],
    code: u32,
    r: u32,
    body: Vec<u8>,
    pos: usize,
    left: usize,
}
impl NibReader {
    fn new(d: &[u8], n: usize) -> R<Self> {
        let mode = if d.starts_with(b"NIB2") {
            0
        } else if d.starts_with(b"NIB3") {
            let m = *d.get(8).ok_or("NIB3 mode")?;
            if !(1..=3).contains(&m) {
                return Err("NIB3 mode".into());
            }
            m
        } else if d.starts_with(b"NIB4") || d.starts_with(b"NPN1") || d.starts_with(b"NPN2") {
            let m = *d.get(8).ok_or("NIB4 mode")?;
            if !(4..=6).contains(&m) {
                return Err("NIB4 mode".into());
            }
            m
        } else {
            return Err("NIB magic".into());
        };
        let p = 8 + usize::from(mode != 0);
        let end = p + 256;
        if d.len() < end + 5
            || n < MIN_LIT
            || n > MAX_DATA
            || d.len() >= n
            || read32(d, 4)? != n
            || d[end] != 0
        {
            return Err("NIB geometry".into());
        }
        let mut pred = [0u8; 256];
        pred.copy_from_slice(&d[p..end]);
        if pred.iter().any(|&x| x > 2) {
            return Err("NIB predictor".into());
        }
        Ok(Self {
            model: NibModel::new(mode),
            pred,
            code: u32::from_be_bytes(d[end + 1..end + 5].try_into().unwrap()),
            r: u32::MAX,
            body: d[end..].to_vec(),
            pos: 5,
            left: n,
        })
    }
    #[inline(always)]
    fn get(&mut self, c: &[u16; 16]) -> R<u8> {
        let unit = self.r >> 12;
        let q = self.code / unit;
        let k = cdf_find(c, q).ok_or("NIB code bounds")?;
        let a = if k == 0 { 0 } else { c[k - 1] as u32 };
        let f = c[k] as u32 - a;
        self.code -= unit * a;
        self.r = unit * f;
        while self.r < NIB_TOP {
            self.r <<= 8;
            self.code = (self.code << 8) | *self.body.get(self.pos).ok_or("NIB truncated")? as u32;
            self.pos += 1;
        }
        Ok(k as u8)
    }
    #[inline(always)]
    fn pop(&mut self, c: u16, src: Option<u8>) -> R<u8> {
        if self.left == 0 {
            return Err("NIB literal count".into());
        }
        let z = src.unwrap_or(0);
        let (cdf, p, k, mi) = self.model.probe(c, 0, z);
        let hi = self.get(&cdf)?;
        self.model.learn(0, p, k, mi, hi);
        let lane = 1 + hi as usize;
        let (cdf, p, k, mi) = self.model.probe(c, lane, z);
        let lo = self.get(&cdf)?;
        self.model.learn(lane, p, k, mi, lo);
        self.left -= 1;
        Ok(ctx_inverse(
            (hi << 4) | lo,
            z,
            self.pred[(c & 255) as usize],
        ))
    }
    fn finish(&self) -> R<()> {
        if self.left != 0 || self.pos != self.body.len() {
            Err("NIB terminal".into())
        } else {
            Ok(())
        }
    }
}
#[cfg(test)]
mod nib_tests {
    use super::*;
    #[test]
    fn cdf_valid() {
        let mut c = NIB_INIT;
        for i in 0..100000 {
            cdf_update(
                &mut c,
                ((i * 7 + i / 13) % 16) as u8,
                if i < 8 { 2 } else { 5 },
            );
            assert!(c[0] > 0 && c[15] == 4096 && c.windows(2).all(|w| w[0] < w[1]));
        }
    }
}

#[cfg(test)]
mod direct_nib_tests {
    use super::*;
    #[test]
    fn direct_indices() {
        for small in [false, true] {
            let m = DirectNibModel::new(small, false);
            for c in 0..=65535u16 {
                for lane in 0..17 {
                    for source in [0u8, 64, 128, 192] {
                        let (p, i, mi) = m.indices(c, lane, source);
                        assert!(p < m.parent.len() && i < m.child.len() && mi < m.mid.len())
                    }
                }
            }
        }
    }
    #[test]
    fn direct_cdf_valid() {
        for mode in [4, 5, 6] {
            let mut m = NibModel::new(mode);
            let mut v = 12345u32;
            for i in 0..100000 {
                v = v.wrapping_mul(1664525).wrapping_add(1013904223);
                let c = (v >> 12) as u16;
                let lane = i % 17;
                let z = (v >> 16) as u8;
                let sym = (v >> 28) as u8;
                let (t, p, k, mi) = m.probe(c, lane, z);
                assert!(t[0] > 0 && t[15] == 4096 && t.windows(2).all(|w| w[0] < w[1]));
                m.learn(lane, p, k, mi, sym);
            }
        }
    }
}
