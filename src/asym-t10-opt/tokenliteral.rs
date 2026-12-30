/* TLR1: independent token-derived literal entropy. Context class is a pure
function of explicit LZ controls and output position; no unknown current
byte, previous literal value, or hidden model state selects the table.
Optional residual reconstructs with known previous output, not a codec
dependency. Four interleaved independent ANS states, own arithmetic. */
use super::{
    cost, exact_div, getvar, model, model_bytes, model_wire_len, put32, read32, read_table,
    remember, var, Model, Streams, MAX_DATA, R, RANS_L, SCALE, TOT,
};
const MIN_LIT: usize = 4096;
const PARENTS: usize = 32;
const MODES: usize = 15;
const MAX_CHILDREN: usize = 96;

#[inline(always)]
fn gap_phase(gap: usize, at: usize) -> usize {
    if gap == 1 {
        0
    } else if gap <= 3 {
        1 + at
    } else if at == 0 {
        4
    } else if at + 1 == gap {
        5
    } else if at < 4 || gap - at <= 3 {
        6
    } else {
        7
    }
}
#[inline(always)]
fn len_class(n: usize) -> usize {
    if n == 0 {
        0
    } else if n <= 7 {
        1
    } else if n <= 31 {
        2
    } else {
        3
    }
}
#[inline(always)]
fn dist_class(n: usize) -> usize {
    if n == 0 {
        0
    } else if n & 3 == 0 {
        1
    } else if n & 1 == 0 {
        2
    } else {
        3
    }
}
#[inline(always)]
fn recent_class(d: usize) -> usize {
    if d == 0 {
        0
    } else if d <= 32 {
        1
    } else if d <= 4096 {
        2
    } else {
        3
    }
}
#[inline(always)]
fn key(
    mode: u8,
    p: usize,
    gap: usize,
    at: usize,
    recent: usize,
    next_len: usize,
    next_dist: usize,
) -> usize {
    let par = (p & 3) | (gap_phase(gap, at) << 2);
    if mode == 3 {
        return par | ((p >> 18).min(63) << 5);
    }
    let k = par | (len_class(next_len) << 5) | (dist_class(next_dist) << 7);
    if mode == 2 || mode >= 4 {
        k | (recent_class(recent) << 9)
    } else {
        k
    }
}
#[inline(always)]
fn keys(mode: u8) -> usize {
    if mode >= 2 {
        2048
    } else {
        512
    }
}
#[inline(always)]
fn source_dist(pred: u8, recent: &[usize; 4], next: usize) -> usize {
    match (pred - 1) % 7 {
        0 => recent[0],
        1 => recent[1],
        2 => next,
        3 => 1,
        4 => 2,
        5 => 4,
        6 => 8,
        _ => unreachable!(),
    }
}
#[inline(always)]
fn prior(h: &[u8], d: &[u8], p: usize, dist: usize) -> u8 {
    if dist == 0 {
        0
    } else if dist <= p {
        d[p - dist]
    } else if dist - p <= h.len() {
        h[h.len() - (dist - p)]
    } else {
        0
    }
}
#[inline(always)]
fn transform(h: &[u8], d: &[u8], p: usize, recent: &[usize; 4], next: usize, pred: u8) -> u8 {
    let x = d[p];
    if pred == 0 {
        return x;
    }
    let z = prior(h, d, p, source_dist(pred, recent, next));
    if pred <= 7 {
        x ^ z
    } else {
        x.wrapping_sub(z)
    }
}
#[inline(always)]
fn inverse(h: &[u8], d: &[u8], p: usize, recent: &[usize; 4], next: usize, pred: u8, x: u8) -> u8 {
    if pred == 0 {
        return x;
    }
    let z = prior(h, d, p, source_dist(pred, recent, next));
    if pred <= 7 {
        x ^ z
    } else {
        x.wrapping_add(z)
    }
}
// Traverse controls exactly once per pass. Upcoming match metadata is
// available to both encoder and decoder before emitting this gap.
fn walk<F: FnMut(usize, usize, usize, &[usize; 4], usize, usize)>(
    n: usize,
    hist: usize,
    s: &Streams,
    mut f: F,
) -> Option<()> {
    let mut cur = [0usize; 4];
    let mut pos = 0usize;
    let mut seen = 0usize;
    let mut recent = [0usize; 4];
    for _ in 0..s.count {
        let gap = getvar(&s.data[1], &mut cur[1]).ok()?;
        let len = getvar(&s.data[2], &mut cur[2])
            .ok()?
            .checked_add(s.min_match)?;
        let code = getvar(&s.data[3], &mut cur[3]).ok()?;
        let dist = if code < 4 { recent[code] } else { code - 3 };
        if gap > n - pos || len > n - pos - gap || dist == 0 || dist > hist + pos + gap {
            return None;
        }
        for i in 0..gap {
            f(pos + i, gap, i, &recent, len, dist)
        }
        seen += gap;
        pos += gap;
        remember(&mut recent, dist);
        pos += len;
    }
    let gap = n - pos;
    for i in 0..gap {
        f(pos + i, gap, i, &recent, 0, 0)
    }
    seen += gap;
    if (1..4).any(|i| cur[i] != s.data[i].len()) || seen != s.data[0].len() {
        return None;
    }
    Some(())
}
fn entropy(h: &[u32; 256]) -> f64 {
    let n = h.iter().map(|&x| x as u64).sum::<u64>() as f64;
    h.iter()
        .filter(|&&x| x > 0)
        .map(|&x| x as f64 * (n / x as f64).log2())
        .sum()
}
// TLR2 conditional rank transform: preceding *reconstructed* byte selects
// a static permutation. The entropy table itself stays independent of
// previous bytes (token-derived class only). Top-list order is transmitted;
// every unlisted symbol follows in ascending byte order, an exact bijection.
#[derive(Clone)]
struct RankMap {
    top: Vec<u8>,
    to: [u8; 256],
    from: [u8; 256],
}
impl RankMap {
    fn new(top: &[u8]) -> Option<Self> {
        if top.is_empty() || top.len() > 32 {
            return None;
        }
        let mut seen = [false; 256];
        let mut from = [0u8; 256];
        let mut to = [0u8; 256];
        let mut n = 0usize;
        for &s in top {
            if seen[s as usize] {
                return None;
            }
            seen[s as usize] = true;
            from[n] = s;
            n += 1
        }
        for i in 0..256 {
            if !seen[i] {
                from[n] = i as u8;
                n += 1
            }
        }
        if n != 256 {
            return None;
        }
        for (i, &s) in from.iter().enumerate() {
            to[s as usize] = i as u8
        }
        Some(Self {
            top: top.to_vec(),
            to,
            from,
        })
    }
    fn identity(&self) -> bool {
        self.top.iter().enumerate().all(|(i, &v)| i == v as usize)
    }
}
#[inline(always)]
fn rank_cap(mode: u8) -> usize {
    if mode == 4 {
        16
    } else {
        32
    }
}
#[inline(always)]
fn residual_mode(mode: u8) -> bool {
    matches!(mode, 1 | 2 | 3 | 6)
}
#[inline(always)]
fn rank_prev(h: &[u8], data: &[u8], p: usize) -> usize {
    prior(h, data, p, 1) as usize
}
fn rank_hist(raw: &[[u32; 256]], maps: &[Option<RankMap>]) -> [u32; 256] {
    // Smoothing means an identity candidate always has a finite estimate,
    // even if all other contexts mapped its symbol away from this rank.
    let mut all = [1u32; 256];
    for (i, h) in raw.iter().enumerate() {
        if let Some(m) = &maps[i] {
            for (s, &n) in h.iter().enumerate() {
                all[m.to[s] as usize] += n
            }
        } else {
            for (s, &n) in h.iter().enumerate() {
                all[s] += n
            }
        }
    }
    all
}
fn mapped_cost(h: &[u32; 256], m: &Model, rank: Option<&RankMap>) -> f64 {
    // Same normalized-model cost as other paths. Avoid rebuilding a dense
    // histogram for every prefix trial; summation is equivalent.
    static LOG: std::sync::OnceLock<[f64; TOT + 1]> = std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| {
        std::array::from_fn(|f| {
            if f == 0 {
                0.0
            } else {
                SCALE as f64 - (f as f64).log2()
            }
        })
    });
    match rank {
        None => cost(h, m),
        Some(r) => h
            .iter()
            .enumerate()
            .filter(|(_, n)| **n != 0)
            .map(|(s, &n)| n as f64 * log[m.f[r.to[s] as usize] as usize])
            .sum(),
    }
}
fn train_ranks(raw: &[[u32; 256]], cap: usize) -> Vec<Option<RankMap>> {
    let tops: Vec<Vec<u8>> = raw
        .iter()
        .map(|h| {
            if h.iter().sum::<u32>() < 96 {
                return Vec::new();
            }
            let mut active: Vec<usize> = (0..256).filter(|&s| h[s] != 0).collect();
            active.sort_unstable_by(|&a, &b| h[b].cmp(&h[a]).then(a.cmp(&b)));
            active.truncate(cap);
            active.into_iter().map(|s| s as u8).collect()
        })
        .collect();
    let mut maps: Vec<Option<RankMap>> = tops
        .iter()
        .map(|top| RankMap::new(top).filter(|m| !m.identity()))
        .collect();
    // Two bounded static re-estimation rounds. A map is selected only when
    // its modeled bit saving pays for its actual list + key + length bytes.
    // Archive-level actual byte comparison below remains the final gate.
    for _ in 0..2 {
        let global = model(&rank_hist(raw, &maps));
        for (i, top) in tops.iter().enumerate() {
            if top.is_empty() {
                maps[i] = None;
                continue;
            }
            let mut best = mapped_cost(&raw[i], &global, None);
            let mut chosen = None;
            let mut tested = 0usize;
            for k in [4usize, 8, 16, 32] {
                let n = top.len().min(k).min(cap);
                if n <= tested {
                    continue;
                }
                tested = n;
                let Some(m) = RankMap::new(&top[..n]).filter(|m| !m.identity()) else {
                    continue;
                };
                let score = mapped_cost(&raw[i], &global, Some(&m)) + 8. * (n + 2) as f64;
                if score + 16. < best {
                    best = score;
                    chosen = Some(m)
                }
            }
            maps[i] = chosen;
        }
    }
    maps
}
fn write_ranks(out: &mut Vec<u8>, maps: &[Option<RankMap>]) {
    var(out, maps.iter().filter(|m| m.is_some()).count());
    for (i, m) in maps.iter().enumerate() {
        if let Some(x) = m {
            out.push(i as u8);
            out.push(x.top.len() as u8);
            out.extend_from_slice(&x.top)
        }
    }
}
fn read_ranks(d: &[u8], p: &mut usize, cap: usize) -> R<Vec<Option<RankMap>>> {
    let count = getvar(d, p)?;
    if count == 0 || count > 256 {
        return Err("TLR rank map count".into());
    }
    let mut maps: Vec<Option<RankMap>> = (0..256).map(|_| None).collect();
    let mut last = None;
    for _ in 0..count {
        let k = *d.get(*p).ok_or("TLR rank key")? as usize;
        *p += 1;
        let n = *d.get(*p).ok_or("TLR rank length")? as usize;
        *p += 1;
        if last.is_some_and(|v| v >= k) || n == 0 || n > cap {
            return Err("TLR rank map geometry".into());
        }
        let top = d.get(*p..*p + n).ok_or("TLR rank symbols")?;
        *p += n;
        let m = RankMap::new(top)
            .filter(|x| !x.identity())
            .ok_or("TLR rank duplicate/identity map")?;
        maps[k] = Some(m);
        last = Some(k)
    }
    Ok(maps)
}
pub(super) fn encode(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || n > MAX_DATA || limit < 64 || mode > 6 || s.need_history > history.len() {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut pred = [0u8; PARENTS];
    if residual_mode(mode) {
        // At most 65K sampled literals, 15 reversible candidates. Fixed
        // per-parent choice avoids transmitting a selector per literal.
        let mut stats = vec![[[0u32; 256]; MODES]; PARENTS];
        let step = n.div_ceil(65536).max(1);
        let mut until = 0usize;
        walk(data.len(), h.len(), s, |p, gap, at, recent, nl, nd| {
            if until == 0 {
                until = step;
                let par = key(mode, p, gap, at, recent[0], nl, nd) & 31;
                let x = data[p];
                stats[par][0][x as usize] += 1;
                for j in 1..8 {
                    let z = prior(h, data, p, source_dist(j as u8, recent, nd));
                    stats[par][j][(x ^ z) as usize] += 1;
                    stats[par][j + 7][x.wrapping_sub(z) as usize] += 1
                }
            }
            until -= 1;
        })?;
        for par in 0..PARENTS {
            let mut e = entropy(&stats[par][0]);
            for j in 1..MODES {
                let q = entropy(&stats[par][j]);
                if q + 12. < e {
                    e = q;
                    pred[par] = j as u8
                }
            }
        }
    }
    let rank_maps = if mode >= 4 {
        let mut rh = vec![[0u32; 256]; 256];
        walk(data.len(), h.len(), s, |p, gap, at, r, nl, nd| {
            let par = key(mode, p, gap, at, r[0], nl, nd) & 31;
            let b = transform(h, data, p, r, nd, pred[par]);
            rh[rank_prev(h, data, p)][b as usize] += 1;
        })?;
        let maps = train_ranks(&rh, rank_cap(mode));
        if maps.iter().all(|x| x.is_none()) {
            return None;
        }
        Some(maps)
    } else {
        None
    };
    let mut global_hist = [0u32; 256];
    let mut ph = vec![[0u32; 256]; PARENTS];
    let mut ch = vec![[0u32; 256]; keys(mode)];
    let mut sym = Vec::with_capacity(n);
    let mut ids = Vec::with_capacity(n);
    walk(data.len(), h.len(), s, |p, gap, at, r, nl, nd| {
        let k = key(mode, p, gap, at, r[0], nl, nd);
        let par = k & 31;
        let mut b = transform(h, data, p, r, nd, pred[par]);
        if let Some(maps) = rank_maps.as_ref() {
            if let Some(m) = &maps[rank_prev(h, data, p)] {
                b = m.to[b as usize]
            }
        }
        let z = b as usize;
        global_hist[z] += 1;
        ph[par][z] += 1;
        ch[k][z] += 1;
        sym.push(b);
        ids.push(k as u16)
    })?;
    if sym.len() != n {
        return None;
    }
    let global = model(&global_hist);
    let mut parents: Vec<Option<Model>> = (0..PARENTS).map(|_| None).collect();
    for (i, hist) in ph.iter().enumerate() {
        if hist.iter().sum::<u32>() < 128 {
            continue;
        }
        let m = model(hist);
        let gain = cost(hist, &global) - cost(hist, &m) - 8. * (model_wire_len(&m) + 2) as f64;
        if gain > 48. {
            parents[i] = Some(m)
        }
    }
    let mut ranked = Vec::new();
    for (k, hist) in ch.iter().enumerate() {
        if hist.iter().sum::<u32>() < 128 {
            continue;
        }
        let base = parents[k & 31].as_ref().unwrap_or(&global);
        let m = model(hist);
        let gain = cost(hist, base) - cost(hist, &m) - 8. * (model_wire_len(&m) + 3) as f64;
        if gain > 64. {
            ranked.push((gain, k, m))
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.truncate(MAX_CHILDREN);
    let mut children: Vec<Option<Model>> = (0..keys(mode)).map(|_| None).collect();
    for (_, k, m) in ranked {
        children[k] = Some(m)
    }
    let mut out = if mode >= 4 {
        b"TLR2".to_vec()
    } else {
        b"TLR1".to_vec()
    };
    put32(&mut out, n);
    out.push(mode);
    if residual_mode(mode) {
        out.extend_from_slice(&pred)
    }
    if let Some(maps) = rank_maps.as_ref() {
        write_ranks(&mut out, maps)
    }
    out.extend_from_slice(&model_bytes(&global));
    var(&mut out, parents.iter().filter(|x| x.is_some()).count());
    for (k, m) in parents.iter().enumerate() {
        if let Some(x) = m {
            out.push(k as u8);
            out.extend_from_slice(&model_bytes(x))
        }
    }
    var(&mut out, children.iter().filter(|x| x.is_some()).count());
    for (k, m) in children.iter().enumerate() {
        if let Some(x) = m {
            out.extend_from_slice(&(k as u16).to_le_bytes());
            out.extend_from_slice(&model_bytes(x))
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
            .as_ref()
            .or(parents[k & 31].as_ref())
            .unwrap_or(&global);
        let z = sym[i] as usize;
        let f = m.f[z] as u32;
        let a = m.start[z] as u32;
        let state = &mut x[i & 3];
        let cap = ((RANS_L >> SCALE) << 8) * f;
        while *state >= cap {
            rev.push(*state as u8);
            *state >>= 8
        }
        let q = exact_div(*state, f);
        *state = (q << SCALE) + (*state - q * f) + a;
        if out.len() + 16 + rev.len() >= limit {
            return None;
        }
    }
    for state in x {
        out.extend_from_slice(&state.to_le_bytes())
    }
    out.extend(rev.into_iter().rev());
    (out.len() < limit && out.len() < n).then_some(out)
}
pub(super) struct Reader {
    mode: u8,
    pred: [u8; PARENTS],
    ranks: Option<Vec<Option<RankMap>>>,
    global: Box<[u32; TOT]>,
    parents: Vec<Option<Box<[u32; TOT]>>>,
    children: Vec<Option<Box<[u32; TOT]>>>,
    state: [u32; 4],
    body: Vec<u8>,
    at: usize,
    done: usize,
    n: usize,
}
impl Reader {
    pub(super) fn new(d: &[u8], n: usize) -> R<Self> {
        if d.len() < 26 || n < MIN_LIT || n > MAX_DATA || d.len() >= n || read32(d, 4)? != n {
            return Err("TLR geometry".into());
        }
        let mode = d[8];
        if !(d.starts_with(b"TLR1") && mode <= 3
            || d.starts_with(b"TLR2") && (4..=6).contains(&mode))
        {
            return Err("TLR geometry".into());
        }
        let mut p = 9;
        let mut pred = [0u8; PARENTS];
        if residual_mode(mode) {
            pred.copy_from_slice(d.get(p..p + PARENTS).ok_or("TLR predictor length")?);
            p += PARENTS;
            if pred.iter().any(|&x| x >= MODES as u8) {
                return Err("TLR predictor".into());
            }
        }
        let ranks = if mode >= 4 {
            Some(read_ranks(d, &mut p, rank_cap(mode))?)
        } else {
            None
        };
        let global = read_table(d, &mut p)?;
        let count = getvar(d, &mut p)?;
        if count > PARENTS {
            return Err("TLR parent cap".into());
        }
        let mut parents: Vec<Option<Box<[u32; TOT]>>> = (0..PARENTS).map(|_| None).collect();
        let mut last = None;
        for _ in 0..count {
            let k = *d.get(p).ok_or("TLR parent key")? as usize;
            p += 1;
            if k >= PARENTS || last.is_some_and(|v| v >= k) {
                return Err("TLR parent order".into());
            }
            parents[k] = Some(read_table(d, &mut p)?);
            last = Some(k)
        }
        let count = getvar(d, &mut p)?;
        if count > MAX_CHILDREN {
            return Err("TLR child cap".into());
        }
        let mut children: Vec<Option<Box<[u32; TOT]>>> = (0..keys(mode)).map(|_| None).collect();
        let mut last = None;
        for _ in 0..count {
            let k = u16::from_le_bytes(d.get(p..p + 2).ok_or("TLR child key")?.try_into().unwrap())
                as usize;
            p += 2;
            if k >= keys(mode) || last.is_some_and(|v| v >= k) {
                return Err("TLR child order".into());
            }
            children[k] = Some(read_table(d, &mut p)?);
            last = Some(k)
        }
        let mut state = [0u32; 4];
        for x in &mut state {
            *x = read32(d, p)? as u32;
            p += 4;
            if *x < RANS_L || *x >= (RANS_L << 8) {
                return Err("TLR state".into());
            }
        }
        Ok(Self {
            mode,
            pred,
            ranks,
            global,
            parents,
            children,
            state,
            body: d[p..].to_vec(),
            at: 0,
            done: 0,
            n,
        })
    }
    #[inline(always)]
    fn pop(&mut self, k: usize) -> R<u8> {
        if self.done >= self.n || k >= self.children.len() {
            return Err("TLR output bounds".into());
        }
        let table = self.children[k]
            .as_deref()
            .or(self.parents[k & 31].as_deref())
            .unwrap_or(&self.global);
        let s = &mut self.state[self.done & 3];
        let v = table[(*s & (TOT as u32 - 1)) as usize];
        *s = ((v >> 20) + 1) * (*s >> SCALE) + ((v >> 8) & (TOT as u32 - 1));
        while *s < RANS_L {
            *s = (*s << 8) | *self.body.get(self.at).ok_or("TLR truncated")? as u32;
            self.at += 1
        }
        self.done += 1;
        Ok(v as u8)
    }
    pub(super) fn append(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        recent: &[usize; 4],
        gap: usize,
        next_len: usize,
        next_dist: usize,
    ) -> R<()> {
        if gap > self.n - self.done {
            return Err("TLR gap cap".into());
        }
        for i in 0..gap {
            let p = out.len();
            let k = key(self.mode, p, gap, i, recent[0], next_len, next_dist);
            let mut b = self.pop(k)?;
            if let Some(maps) = self.ranks.as_ref() {
                if let Some(m) = &maps[rank_prev(h, out, p)] {
                    b = m.from[b as usize]
                }
            }
            out.push(inverse(h, out, p, recent, next_dist, self.pred[k & 31], b));
        }
        Ok(())
    }
    pub(super) fn finish(&self) -> R<()> {
        if self.done != self.n
            || self.at != self.body.len()
            || self.state.iter().any(|&x| x != RANS_L)
        {
            Err("TLR terminal".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod rank_tests {
    use super::*;
    #[test]
    fn bijection() {
        for top in [
            &[255u8, 8, 7, 0][..],
            &[1u8][..],
            &[42u8, 3, 255, 128, 127, 16][..],
        ] {
            let m = RankMap::new(top).unwrap();
            for x in 0..=255u8 {
                assert_eq!(m.from[m.to[x as usize] as usize], x)
            }
        }
        assert!(RankMap::new(&[4, 4]).is_none());
        assert!(RankMap::new(&[]).is_none())
    }
    #[test]
    fn rank_wire() {
        let mut maps: Vec<Option<RankMap>> = (0..256).map(|_| None).collect();
        maps[1] = RankMap::new(&[255, 7, 0]);
        maps[250] = RankMap::new(&[8, 4, 2, 1]);
        let mut out = vec![];
        write_ranks(&mut out, &maps);
        let mut p = 0;
        let m = read_ranks(&out, &mut p, 16).unwrap();
        assert_eq!(p, out.len());
        for i in [1, 250] {
            assert_eq!(m[i].as_ref().unwrap().from, maps[i].as_ref().unwrap().from)
        }
        let mut bad = out.clone();
        bad[4] = bad[3];
        assert!(read_ranks(&bad, &mut 0, 16).is_err());
        assert!(read_ranks(&out[..out.len() - 1], &mut 0, 16).is_err());
    }
}
#[cfg(test)]
mod rank_roundtrip {
    use super::*;
    use crate::match9::MIN_MATCH;
    #[test]
    fn rank_literal_roundtrip() {
        let mut s = Streams {
            data: [vec![], vec![], vec![], vec![]],
            count: 0,
            need_history: 0,
            min_match: MIN_MATCH,
            near3: false,
        };
        let mut data = Vec::new();
        let mut recent = [0usize; 4];
        let mut rng = 123456u32;
        let mut prev = 0u8;
        for _ in 0..4096 {
            for _ in 0..16 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = prev.wrapping_add(17).wrapping_add((rng >> 30) as u8);
                data.push(x);
                s.data[0].push(x);
                prev = x
            }
            var(&mut s.data[1], 16);
            var(&mut s.data[2], 0);
            let code = remember(&mut recent, 4);
            var(&mut s.data[3], code);
            s.count += 1;
            for _ in 0..4 {
                let b = data[data.len() - 4];
                data.push(b)
            }
            prev = *data.last().unwrap()
        }
        for mode in [4, 5, 6] {
            let n = s.data[0].len();
            let frame = encode(&data, &[], &s, n, mode).expect("rank frame");
            assert!(frame.starts_with(b"TLR2") && frame.len() < n);
            let mut reader = Reader::new(&frame, n).unwrap();
            let mut out = Vec::new();
            let mut recent = [0usize; 4];
            for _ in 0..s.count {
                reader.append(&[], &mut out, &recent, 16, 4, 4).unwrap();
                remember(&mut recent, 4);
                for _ in 0..4 {
                    let b = out[out.len() - 4];
                    out.push(b)
                }
            }
            reader.finish().unwrap();
            assert_eq!(out, data);
            let mut bad = frame.clone();
            bad[8] = 127;
            assert!(Reader::new(&bad, n).is_err());
        }
    }
}
