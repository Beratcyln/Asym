// RLC1: delayed specialization context routing. Exactly one adaptive
// probability cell per bit, no model blending or hashed collision.
// A child context inherits a parent's tree on its 32nd byte; afterwards
// it learns independently. Next-match residual is optional and reversible.
use super::{back, literals_next, pl_context, put32, read32, Streams, MAX_DATA, MIN_LIT, R};
const TOP: u32 = 1 << 24;
const N: usize = 256;
const PARENT: usize = 128;
const CHILD: usize = 4096;
struct Enc {
    low: u64,
    r: u32,
    cache: u8,
    pending: usize,
    out: Vec<u8>,
}
impl Enc {
    fn new() -> Self {
        Self {
            low: 0,
            r: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }
    #[inline]
    fn shift(&mut self) {
        let u = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if u < 0xff000000 || carry != 0 {
            self.out.push(self.cache.wrapping_add(carry));
            if self.pending > 1 {
                self.out
                    .resize(self.out.len() + self.pending - 1, 255u8.wrapping_add(carry))
            }
            self.cache = (u >> 24) as u8;
            self.pending = 0
        }
        self.pending += 1;
        self.low = (u << 8) as u64
    }
    #[inline(always)]
    fn bit(&mut self, p: &mut u16, b: u32) {
        let z = (self.r >> 12) * (*p as u32);
        if b == 0 {
            self.r = z
        } else {
            self.low += z as u64;
            self.r -= z
        }
        learn(p, b);
        if self.r < TOP {
            self.r <<= 8;
            self.shift()
        }
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift()
        }
        self.out
    }
}
struct Dec<'a> {
    code: u32,
    r: u32,
    p: usize,
    d: &'a [u8],
}
impl<'a> Dec<'a> {
    fn new(d: &'a [u8]) -> R<Self> {
        if d.len() < 5 || d[0] != 0 {
            return Err("RLC range header".into());
        }
        Ok(Self {
            code: u32::from_be_bytes(d[1..5].try_into().unwrap()),
            r: u32::MAX,
            p: 5,
            d,
        })
    }
    #[inline(always)]
    fn bit<const BL: bool>(&mut self, p: &mut u16) -> R<u32> {
        let z = (self.r >> 12) * (*p as u32);
        let b;
        if BL {
            b = (self.code >= z) as u32;
            let mask = 0u32.wrapping_sub(b);
            self.code -= z & mask;
            self.r = z ^ ((z ^ (self.r - z)) & mask);
            let x = *p as u32;
            let zero = b ^ 1;
            *p = (x - ((x + zero * 31) >> 5) + (zero << 7)) as u16;
        } else {
            b = if self.code < z {
                self.r = z;
                0
            } else {
                self.code -= z;
                self.r -= z;
                1
            };
            learn(p, b);
        }
        if self.r < TOP {
            self.r <<= 8;
            self.code = (self.code << 8) | (*self.d.get(self.p).ok_or("RLC truncated")? as u32);
            self.p += 1
        }
        Ok(b)
    }
    #[inline(always)]
    unsafe fn bit_unchecked<const BL: bool>(&mut self, p: &mut u16) -> u32 {
        let z = (self.r >> 12) * (*p as u32);
        let b;
        if BL {
            b = (self.code >= z) as u32;
            let mask = 0u32.wrapping_sub(b);
            self.code -= z & mask;
            self.r = z ^ ((z ^ (self.r - z)) & mask);
            let x = *p as u32;
            let zero = b ^ 1;
            *p = (x - ((x + zero * 31) >> 5) + (zero << 7)) as u16;
        } else {
            b = if self.code < z {
                self.r = z;
                0
            } else {
                self.code -= z;
                self.r -= z;
                1
            };
            learn(p, b);
        }
        if self.r < TOP {
            self.r <<= 8;
            self.code = (self.code << 8) | (*self.d.get_unchecked(self.p) as u32);
            self.p += 1
        }
        b
    }
    fn finish(&self) -> R<()> {
        if self.p != self.d.len() || self.code != 0 {
            return Err("RLC terminal".into());
        }
        Ok(())
    }
}
#[inline(always)]
fn learn(p: &mut u16, b: u32) {
    let x = *p as u32;
    *p = if b == 0 {
        (x + ((4096 - x) >> 5)) as u16
    } else {
        (x - (x >> 5)) as u16
    }
}
struct Model {
    mode: u8,
    par: Vec<[u16; N]>,
    child: Vec<[u16; N]>,
    n: Vec<u8>,
    slots: Vec<u16>,
    last: usize,
}
impl Model {
    fn new(mode: u8) -> Self {
        if mode <= 2 {
            Self {
                mode,
                par: vec![[2048; N]; PARENT],
                child: vec![[2048; N]; CHILD],
                n: vec![0; CHILD],
                slots: Vec::new(),
                last: usize::MAX,
            }
        } else {
            let size = if mode == 18 {
                262144
            } else if mode == 19 {
                524288
            } else if mode == 4 {
                131072
            } else if mode == 6 {
                16384
            } else {
                65536
            };
            Self {
                mode,
                par: vec![[2048; N]; 512],
                child: Vec::with_capacity(8192),
                n: vec![0; size],
                slots: vec![0; size],
                last: usize::MAX,
            }
        }
    }
    #[inline(always)]
    fn route(&mut self, c: u16, pos: usize, valid: bool) -> &mut [u16; N] {
        self.route3(c, pos, valid, 0)
    }
    #[inline(always)]
    fn route3(&mut self, c: u16, pos: usize, valid: bool, third: u8) -> &mut [u16; N] {
        let phase = usize::from(self.last.wrapping_add(1) != pos);
        self.last = pos;
        let prev = (c & 255) as usize;
        let prev2 = (c >> 8) as usize;
        if self.mode >= 3 {
            let p = if self.mode == 7 {
                ((prev >> 4) * 4 + (pos & 3)) * 2 + phase
            } else {
                prev * 2 + phase
            };
            let k = if self.mode == 18 {
                ((c as usize) << 2) | (third as usize >> 6)
            } else if self.mode == 19 {
                ((c as usize) << 3) | (third as usize >> 5)
            } else if self.mode == 4 {
                (c as usize) * 2 + usize::from(valid)
            } else if self.mode == 6 {
                (prev * 32 + (prev2 >> 3)) * 2 + usize::from(valid)
            } else {
                c as usize
            };
            let slot = self.slots[k] as usize;
            if slot != 0 {
                return &mut self.child[slot - 1];
            }
            let th = match self.mode {
                3 => 24,
                4 => 32,
                5 => 64,
                6 => 16,
                18 => 32,
                19 => 24,
                _ => 32,
            };
            let n = self.n[k];
            if n < th {
                self.n[k] = n + 1;
                if n + 1 == th && self.child.len() < 8192 {
                    self.child.push(self.par[p]);
                    let i = self.child.len();
                    self.slots[k] = i as u16;
                    return &mut self.child[i - 1];
                }
            }
            return &mut self.par[p];
        }
        let p = ((prev >> 4) * 4 + (pos & 3)) * 2 + phase;
        let k = (prev * 8 + (prev2 >> 5)) * 2 + usize::from(valid);
        let n = self.n[k];
        if n >= 32 {
            return &mut self.child[k];
        }
        self.n[k] = n + 1;
        if n == 31 {
            self.child[k] = self.par[p];
            return &mut self.child[k];
        }
        &mut self.par[p]
    }
}
// RLC source-prefix modes 8..11. When the predicted byte remains equal to
// the already emitted prefix, encode a source-relative bit. After the first
// disagreement, return to the existing raw byte tree. No mixed probabilities
// and no per-byte selector are stored. 8/9 always allow a valid source; 10/11
// gate it using an exponentially decayed, causal top-nibble agreement score.
// A row is specialized by previous high nibble and whether the literal run
// is discontinuous. The predicted bit is a separate leaf-context bit.
// Exact four-byte lookback; fallback handles history/output boundary.
#[inline(always)]
fn prev4(h: &[u8], d: &[u8], p: usize, dist: usize) -> Option<u32> {
    if let Some(end) = p.checked_sub(dist) {
        if end >= 4 {
            return Some(u32::from_le_bytes(d[end - 4..end].try_into().ok()?));
        }
    }
    if dist >= p {
        let end = h.len().checked_sub(dist - p)?;
        if end >= 4 {
            return Some(u32::from_le_bytes(h[end - 4..end].try_into().ok()?));
        }
    }
    None
}
#[inline(always)]
fn score_byte(x: u8, v: i32) -> i32 {
    if x == 0 {
        v
    } else if x < 16 {
        1
    } else {
        -1
    }
}
#[inline(always)]
fn run_score(h: &[u8], d: &[u8], p: usize, dist: usize, fast: bool) -> i32 {
    if fast {
        if let (Some(a), Some(b)) = (prev4(h, d, p, 0), prev4(h, d, p, dist)) {
            let x = a ^ b;
            return score_byte(x as u8, 1)
                + score_byte((x >> 8) as u8, 2)
                + score_byte((x >> 16) as u8, 3)
                + score_byte((x >> 24) as u8, 4);
        }
    }
    let mut score = 0;
    for k in 1..=4.min((h.len() + p).saturating_sub(dist)) {
        score += score_byte(back(h, d, p, k) ^ back(h, d, p, dist + k), 5 - k as i32)
    }
    score
}
struct PrefixModel {
    mode: u8,
    rows: Vec<[u16; 512]>,
    quality: [u8; 128],
    last: usize,
    chosen: usize,
    fast: bool,
}
impl PrefixModel {
    fn new(mode: u8) -> Option<Self> {
        (8..=17).contains(&mode).then(|| Self {
            mode,
            rows: vec![[2048; 512]; if mode == 17 { 128 } else { 32 }],
            quality: [64; 128],
            last: usize::MAX,
            chosen: 0,
            fast: std::env::var("ASYM_LITERAL_FAST_RUN").ok().as_deref() != Some("0"),
        })
    }
    #[inline(always)]
    fn route(&mut self, c: u16, p: usize, valid: bool) -> (usize, bool) {
        let base = ((c as usize & 255) >> 4) * 2 + usize::from(self.last.wrapping_add(1) != p);
        let cx = if self.mode == 17 {
            base * 4 + (p & 3)
        } else {
            base
        };
        self.last = p;
        (
            cx,
            valid && (self.mode < 10 || self.quality[cx] >= if self.mode == 14 { 72 } else { 40 }),
        )
    }
    // RLC15 changes source on each 16-byte position boundary; 16/17 use
    // 32-byte boundaries and retain the incumbent on near-ties. Mode17 also
    // separates prefix-model statistics by byte offset mod 4. All decisions
    // use only the reconstructed prefix and existing match-token distances.
    #[inline(always)]
    fn period(&self) -> usize {
        match self.mode {
            15 => 16,
            16 | 17 => 32,
            _ => 0,
        }
    }
    #[inline]
    fn choose_distance(
        &mut self,
        h: &[u8],
        d: &[u8],
        p: usize,
        r: &[usize; 4],
        nd: usize,
    ) -> usize {
        let new_run = self.last.wrapping_add(1) != p;
        let period = self.period();
        if new_run || (period != 0 && p & (period - 1) == 0) {
            let incumbent = if !new_run && self.mode >= 16 {
                self.chosen
            } else {
                0
            };
            let total = h.len() + p;
            let a = if nd <= total { nd } else { 0 };
            let b = if r[0] <= total && r[0] != a { r[0] } else { 0 };
            let c = if r[1] <= total && r[1] != a && r[1] != b {
                r[1]
            } else {
                0
            };
            let count = (a != 0) as usize + (b != 0) as usize + (c != 0) as usize;
            if count <= 1 {
                self.chosen = a | b | c;
            } else {
                let previous = if self.fast { prev4(h, d, p, 0) } else { None };
                let mut best = i32::MIN;
                self.chosen = 0;
                for dist in [a, b, c] {
                    if dist == 0 {
                        continue;
                    }
                    let score = if let (Some(x), Some(y)) = (
                        previous,
                        if previous.is_some() {
                            prev4(h, d, p, dist)
                        } else {
                            None
                        },
                    ) {
                        let z = x ^ y;
                        score_byte(z as u8, 1)
                            + score_byte((z >> 8) as u8, 2)
                            + score_byte((z >> 16) as u8, 3)
                            + score_byte((z >> 24) as u8, 4)
                    } else {
                        run_score(h, d, p, dist, false)
                    };
                    let score = score + if incumbent == dist { 2 } else { 0 };
                    if score > best {
                        best = score;
                        self.chosen = dist;
                    }
                    if best >= if incumbent == 0 { 10 } else { 12 } {
                        break;
                    }
                }
            }
        }
        self.chosen
    }
    #[inline]
    fn run_source(
        &mut self,
        h: &[u8],
        d: &[u8],
        p: usize,
        r: &[usize; 4],
        nd: usize,
    ) -> (u8, bool) {
        let dist = self.choose_distance(h, d, p, r, nd);
        let ok = dist != 0 && dist <= h.len() + p;
        (if ok { back(h, d, p, dist) } else { 0 }, ok)
    }
    #[inline(always)]
    fn train(&mut self, cx: usize, b: u8, src: u8, valid: bool) {
        if self.mode >= 10 && valid {
            let q = self.quality[cx] as u32;
            let t = if (b ^ src) < 16 { 255 } else { 0 };
            self.quality[cx] = ((15 * q + t + 8) >> 4) as u8
        }
    }
}
#[inline(always)]
fn raw_mode(mode: u8) -> u8 {
    match mode {
        8 | 10 | 12 => 5,
        9 | 11 | 13..=17 => 7,
        _ => mode,
    }
}
#[inline(always)]
fn encode_symbol(
    m: &mut Model,
    pm: &mut Option<PrefixModel>,
    e: &mut Enc,
    mode: u8,
    c: u16,
    p: usize,
    valid: bool,
    src: u8,
    value: u8,
    third: u8,
) {
    let row = m.route3(c, p, valid, third);
    let b = residual(value, src, mode);
    let mut node = 1usize;
    if let Some(pm) = pm.as_mut() {
        let (cx, mut active) = pm.route(c, p, valid);
        let pr = &mut pm.rows[cx];
        if pm.fast {
            let mut j = 8;
            while active && j > 0 {
                j -= 1;
                let x = (b >> j) & 1;
                let q = (src >> j) & 1;
                let z = x ^ q;
                e.bit(
                    unsafe { pr.get_unchecked_mut(2 * node + q as usize) },
                    z as u32,
                );
                active = z == 0;
                node = node * 2 + x as usize
            }
            while j > 0 {
                j -= 1;
                let x = (b >> j) & 1;
                e.bit(unsafe { row.get_unchecked_mut(node) }, x as u32);
                node = node * 2 + x as usize
            }
        } else {
            for j in (0..8).rev() {
                let x = (b >> j) & 1;
                if active {
                    let q = (src >> j) & 1;
                    let z = x ^ q;
                    e.bit(
                        unsafe { pr.get_unchecked_mut(2 * node + q as usize) },
                        z as u32,
                    );
                    active = z == 0;
                } else {
                    e.bit(unsafe { row.get_unchecked_mut(node) }, x as u32)
                }
                node = node * 2 + x as usize
            }
        }
        pm.train(cx, b, src, valid)
    } else {
        for j in (0..8).rev() {
            let x = (b >> j) & 1;
            e.bit(unsafe { row.get_unchecked_mut(node) }, x as u32);
            node = node * 2 + x as usize
        }
    }
}
#[inline(always)]
fn decode_symbol<const BL: bool>(
    m: &mut Model,
    pm: &mut PrefixModel,
    d: &mut Dec<'_>,
    c: u16,
    p: usize,
    valid: bool,
    src: u8,
) -> R<u8> {
    let row = m.route(c, p, valid);
    let (cx, mut active) = pm.route(c, p, valid);
    let pr = &mut pm.rows[cx];
    let mut node = 1usize;
    if d.p + 8 <= d.d.len() {
        unsafe {
            if pm.fast {
                let mut j = 8;
                while active && j > 0 {
                    j -= 1;
                    let q = (src >> j) & 1;
                    let z =
                        d.bit_unchecked::<BL>(pr.get_unchecked_mut(2 * node + q as usize)) as u8;
                    active = z == 0;
                    let x = z ^ q;
                    node = node * 2 + x as usize
                }
                while j > 0 {
                    j -= 1;
                    let x = d.bit_unchecked::<BL>(row.get_unchecked_mut(node)) as u8;
                    node = node * 2 + x as usize
                }
            } else {
                for j in (0..8).rev() {
                    let x = if active {
                        let q = (src >> j) & 1;
                        let z = d.bit_unchecked::<BL>(pr.get_unchecked_mut(2 * node + q as usize))
                            as u8;
                        active = z == 0;
                        z ^ q
                    } else {
                        d.bit_unchecked::<BL>(row.get_unchecked_mut(node)) as u8
                    };
                    node = node * 2 + x as usize
                }
            }
        }
    } else if pm.fast {
        let mut j = 8;
        while active && j > 0 {
            j -= 1;
            let q = (src >> j) & 1;
            let z = d.bit::<BL>(unsafe { pr.get_unchecked_mut(2 * node + q as usize) })? as u8;
            active = z == 0;
            let x = z ^ q;
            node = node * 2 + x as usize
        }
        while j > 0 {
            j -= 1;
            let x = d.bit::<BL>(unsafe { row.get_unchecked_mut(node) })? as u8;
            node = node * 2 + x as usize
        }
    } else {
        for j in (0..8).rev() {
            let x = if active {
                let q = (src >> j) & 1;
                let z = d.bit::<BL>(unsafe { pr.get_unchecked_mut(2 * node + q as usize) })? as u8;
                active = z == 0;
                z ^ q
            } else {
                d.bit::<BL>(unsafe { row.get_unchecked_mut(node) })? as u8
            };
            node = node * 2 + x as usize
        }
    }
    let b = (node - 256) as u8;
    pm.train(cx, b, src, valid);
    Ok(b)
}
#[inline(always)]
fn source(h: &[u8], d: &[u8], p: usize, r: &[usize; 4], nd: usize) -> (u16, u8, bool) {
    let (c, b) = pl_context(h, d, p, r);
    if nd != 0 && nd <= h.len() + p {
        (c, back(h, d, p, nd), true)
    } else {
        (c, b.unwrap_or(0), b.is_some())
    }
}
#[inline]
fn residual(x: u8, s: u8, m: u8) -> u8 {
    match m {
        1 => x ^ s,
        2 => x.wrapping_sub(s),
        _ => x,
    }
}
#[inline]
fn inverse(x: u8, s: u8, m: u8) -> u8 {
    match m {
        1 => x ^ s,
        2 => x.wrapping_add(s),
        _ => x,
    }
}
pub(super) fn encode(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < MIN_LIT || n > MAX_DATA || s.need_history > history.len() || mode > 19 || limit < 16 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let mut m = Model::new(raw_mode(mode));
    let mut pm = PrefixModel::new(mode);
    let mut e = Enc::new();
    let mut giveup = false;
    literals_next(data.len(), s, |p, r, nd| {
        if giveup {
            return;
        }
        let (c, mut src, mut valid) = source(h, data, p, r, nd);
        if (12..=17).contains(&mode) {
            (src, valid) = pm.as_mut().unwrap().run_source(h, data, p, r, nd);
        }
        encode_symbol(
            &mut m,
            &mut pm,
            &mut e,
            mode,
            c,
            p,
            valid,
            src,
            data[p],
            if mode >= 18 { back(h, data, p, 3) } else { 0 },
        );
        if e.out.len() + e.pending + 9 >= limit {
            giveup = true
        }
    })?;
    if giveup {
        return None;
    }
    let body = e.finish();
    if body.len() + 9 >= limit {
        return None;
    }
    let mut out = b"RLC1".to_vec();
    put32(&mut out, n);
    out.push(mode);
    out.extend(body);
    Some(out)
}
pub(super) struct Reader {
    mode: u8,
    model: Model,
    prefix: Option<PrefixModel>,
    code: u32,
    r: u32,
    d: Vec<u8>,
    p: usize,
    left: usize,
    branchless: bool,
    run_fast: bool,
}
impl Reader {
    pub(super) fn new(d: &[u8], n: usize) -> R<Self> {
        if d.len() < 14
            || d.get(..4) != Some(b"RLC1")
            || n < MIN_LIT
            || n > MAX_DATA
            || d.len() >= n
            || read32(d, 4)? != n
            || d[8] > 19
        {
            return Err("RLC header".into());
        }
        let a = Dec::new(&d[9..])?;
        Ok(Self {
            mode: d[8],
            model: Model::new(raw_mode(d[8])),
            prefix: PrefixModel::new(d[8]),
            code: a.code,
            r: a.r,
            d: d[9..].to_vec(),
            p: a.p,
            left: n,
            branchless: std::env::var("ASYM_XL_OPENFAST").ok().as_deref() != Some("0"),
            run_fast: std::env::var("ASYM_RLC_RUN_FAST").ok().as_deref() != Some("0"),
        })
    }
    pub(super) fn append(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        r: &[usize; 4],
        count: usize,
        nd: usize,
    ) -> R<()> {
        if self.branchless {
            self.append_impl::<true>(h, out, r, count, nd)
        } else {
            self.append_impl::<false>(h, out, r, count, nd)
        }
    }
    fn append_impl<const BL: bool>(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        r: &[usize; 4],
        count: usize,
        nd: usize,
    ) -> R<()> {
        if count > self.left {
            return Err("RLC count".into());
        }
        let mut d = Dec {
            code: self.code,
            r: self.r,
            p: self.p,
            d: &self.d,
        };
        // Raw routing modes never need the actual source byte. Reuse rolling
        // two-byte context throughout a literal run, and derive validity only
        // for models whose index uses it. This leaves every probability intact.
        if self.run_fast && (12..=17).contains(&self.mode) && count > 0 {
            let pm = self.prefix.as_mut().ok_or("RLC missing prefix")?;
            let start = out.len();
            let mut c = if start >= 2 {
                ((out[start - 2] as u16) << 8) | out[start - 1] as u16
            } else {
                ((back(h, out, start, 2) as u16) << 8) | back(h, out, start, 1) as u16
            };
            // The selected distance is constant until the next causal anchor.
            // Existing modes use one chunk; 15..17 use at most 16/32 bytes.
            let mut done = 0;
            let period = pm.period();
            while done < count {
                let start = start + done;
                let count = if period == 0 {
                    count - done
                } else {
                    (count - done).min(period - (start & (period - 1)))
                };
                let dist = pm.choose_distance(h, out, start, r, nd);
                let valid = dist != 0 && dist <= h.len() + start;
                if valid {
                    let hist_len = dist.saturating_sub(start).min(count);
                    if hist_len > 0 {
                        let from = h
                            .len()
                            .checked_sub(dist - start)
                            .ok_or("RLC history source")?;
                        for (i, &src) in h[from..from + hist_len].iter().enumerate() {
                            let b = decode_symbol::<BL>(
                                &mut self.model,
                                pm,
                                &mut d,
                                c,
                                start + i,
                                true,
                                src,
                            )?;
                            out.push(b);
                            c = (c << 8) | b as u16;
                        }
                    }
                    for i in hist_len..count {
                        let p = start + i;
                        let src = out[p - dist];
                        let b = decode_symbol::<BL>(&mut self.model, pm, &mut d, c, p, true, src)?;
                        out.push(b);
                        c = (c << 8) | b as u16;
                    }
                } else {
                    for i in 0..count {
                        let b = decode_symbol::<BL>(
                            &mut self.model,
                            pm,
                            &mut d,
                            c,
                            start + i,
                            false,
                            0,
                        )?;
                        out.push(b);
                        c = (c << 8) | b as u16;
                    }
                }
                done += count;
            }
        } else if let Some(pm) = self.prefix.as_mut() {
            let start = out.len();
            let mut c = if start >= 2 {
                ((out[start - 2] as u16) << 8) | out[start - 1] as u16
            } else {
                ((back(h, out, start, 2) as u16) << 8) | back(h, out, start, 1) as u16
            };
            for i in 0..count {
                let p = start + i;
                let dist = if nd != 0 && nd <= h.len() + p {
                    nd
                } else {
                    r[0]
                };
                let valid = dist != 0 && dist <= h.len() + p;
                let src = if valid { back(h, out, p, dist) } else { 0 };
                let (src, valid) = if self.mode >= 12 {
                    pm.run_source(h, out, p, r, nd)
                } else {
                    (src, valid)
                };
                let b = decode_symbol::<BL>(&mut self.model, pm, &mut d, c, p, valid, src)?;
                out.push(b);
                c = (c << 8) | b as u16;
            }
        } else if self.mode == 0 || self.mode >= 3 {
            let start = out.len();
            let mut c = if start >= 2 {
                ((out[start - 2] as u16) << 8) | out[start - 1] as u16
            } else {
                ((back(h, out, start, 2) as u16) << 8) | back(h, out, start, 1) as u16
            };
            let use_valid = matches!(self.mode, 0 | 4 | 6);
            let recent = r[0];
            for i in 0..count {
                let p = start + i;
                let valid = use_valid
                    && ((nd != 0 && nd <= h.len() + p) || (recent != 0 && recent <= h.len() + p));
                let third = if self.mode >= 18 {
                    if p >= 3 {
                        out[p - 3]
                    } else {
                        back(h, out, p, 3)
                    }
                } else {
                    0
                };
                let row = self.model.route3(c, p, valid, third);
                let mut node = 1;
                if d.p + 8 <= d.d.len() {
                    unsafe {
                        for _ in 0..8 {
                            node = node * 2
                                + d.bit_unchecked::<BL>(row.get_unchecked_mut(node)) as usize
                        }
                    }
                } else {
                    for _ in 0..8 {
                        node =
                            node * 2 + d.bit::<BL>(unsafe { row.get_unchecked_mut(node) })? as usize
                    }
                }
                let b = (node - 256) as u8;
                out.push(b);
                c = (c << 8) | b as u16;
            }
        } else {
            for _ in 0..count {
                let p = out.len();
                let (c, src, valid) = source(h, out, p, r, nd);
                let row = self.model.route(c, p, valid);
                let mut node = 1;
                for _ in 0..8 {
                    node = node * 2 + d.bit::<BL>(unsafe { row.get_unchecked_mut(node) })? as usize
                }
                out.push(inverse((node - 256) as u8, src, self.mode));
            }
        }
        self.code = d.code;
        self.r = d.r;
        self.p = d.p;
        self.left -= count;
        Ok(())
    }
    pub(super) fn finish(&self) -> R<()> {
        if self.left != 0 {
            return Err("RLC remaining".into());
        }
        Dec {
            code: self.code,
            r: self.r,
            p: self.p,
            d: &self.d,
        }
        .finish()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact() {
        let data = b"ababacddd123456".repeat(2000);
        for mode in 0..8 {
            let mut enc = Enc::new();
            let mut m = Model::new(mode);
            for (i, &b) in data.iter().enumerate() {
                let (c, src, valid) = source(&[], &data, i, &[0; 4], 0);
                let x = residual(b, src, mode);
                let row = m.route(c, i, valid);
                let mut node = 1;
                for j in (0..8).rev() {
                    let b = x >> j & 1;
                    enc.bit(unsafe { row.get_unchecked_mut(node) }, b as u32);
                    node = node * 2 + b as usize
                }
            }
            let mut z = b"RLC1".to_vec();
            put32(&mut z, data.len());
            z.push(mode);
            z.extend(enc.finish());
            let mut r = Reader::new(&z, data.len()).unwrap();
            let mut out = Vec::new();
            r.append(&[], &mut out, &[0; 4], data.len(), 0).unwrap();
            r.finish().unwrap();
            assert_eq!(out, data)
        }
    }
}
// RLH1: route literal positions in PGO1 semantic lanes to either a sparse
// fast range model or the strong LPC model. Neither coder sees future data.
fn region_ranges(data: &[u8], mode: u8) -> Option<Vec<(usize, usize)>> {
    if data.starts_with(b"FTG1") || data.starts_with(b"FTS1") {
        const LANES: usize = 38;
        const HEAD: usize = 12 + 4 * LANES;
        let n = read32(data, 4).ok()?;
        if n < 2 || n > 128 {
            return None;
        }
        let desc = read32(data, 8).ok()?;
        let mut p = HEAD.checked_add(desc)?;
        if p > data.len() {
            return None;
        }
        let mask = std::env::var("ASYM_T_FONT_LANES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or((1u64 << 32) - 1);
        let mut rs: Vec<(usize, usize)> = Vec::new();
        for lane in 0..LANES {
            let len = read32(data, 12 + lane * 4).ok()?;
            let end = p.checked_add(len)?;
            if end > data.len() {
                return None;
            }
            if len > 0 && (mask >> lane) & 1 != 0 {
                if let Some(last) = rs.last_mut() {
                    if last.1 == p {
                        last.1 = end
                    } else {
                        rs.push((p, end));
                    }
                } else {
                    rs.push((p, end));
                }
            }
            p = end;
        }
        if p == data.len() && !rs.is_empty() {
            return Some(rs);
        }
        return None;
    }

    if data.starts_with(b"ELT1") {
        let n = read32(data, 4).ok()?;
        if n == 0 || n > 128 {
            return None;
        }
        let mut p = 8usize;
        let mut totals = [0usize; 11];
        for _ in 0..n {
            let c = u16::from_le_bytes(data.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize;
            p += 2;
            if c == 0 || c > 513 {
                return None;
            }
            for _ in 0..c {
                let lane = *data.get(p)? as usize;
                let z = read32(data, p + 2).ok()?;
                p += 6;
                if lane >= 11 || z == 0 {
                    return None;
                }
                totals[lane] = totals[lane].checked_add(z)?;
            }
        }
        let mask = std::env::var("ASYM_S_ELF_MASK")
            .ok()
            .and_then(|x| x.parse::<u16>().ok())
            .unwrap_or(0b11111111101);
        let mut rs: Vec<(usize, usize)> = Vec::new();
        for (lane, len) in totals.into_iter().enumerate() {
            let end = p.checked_add(len)?;
            if end > data.len() {
                return None;
            }
            if len != 0 && (mask >> lane) & 1 != 0 {
                if let Some(last) = rs.last_mut() {
                    if last.1 == p {
                        last.1 = end
                    } else {
                        rs.push((p, end));
                    }
                } else {
                    rs.push((p, end));
                }
            }
            p = end;
        }
        if p == data.len() && !rs.is_empty() {
            return Some(rs);
        }
        return None;
    }

    if data.get(..4)? != b"PGO1" {
        return None;
    }
    let n = read32(data, 4).ok()?;
    let mut p = 8;
    let mut totals = [0usize; 10];
    for _ in 0..n {
        let c = *data.get(p + 5)? as usize;
        p += 6;
        if c == 0 || c > 200 || data.len().checked_sub(p)? < 5 * c {
            return None;
        }
        for _ in 0..c {
            let lane = *data.get(p)? as usize;
            let z = read32(data, p + 1).ok()?;
            p += 5;
            if lane >= 10 || z == 0 {
                return None;
            }
            totals[lane] = totals[lane].checked_add(z)?
        }
    }
    let mut rs = Vec::new();
    for (i, len) in totals.into_iter().enumerate() {
        if !matches!(i, 1 | 2) {
            p = p.checked_add(len)?;
            continue;
        }
        let f = *data.get(p)?;
        p += 1;
        if f == 0 {
            if len != 0 && mode == 2 {
                rs.push((p, p.checked_add(len)?));
            }
            p = p.checked_add(len)?;
            continue;
        }
        if f != 1 || data.len().checked_sub(p)? < 17 {
            return None;
        }
        let z = (0..4)
            .try_fold(0usize, |a, j| {
                a.checked_add(read32(data, p + 1 + 4 * j).ok()?)
            })?
            .checked_mul(4)?;
        if z > len {
            return None;
        }
        let start = p + 17;
        let end = start.checked_add(len)?;
        let sk = end.checked_sub(z)?;
        if end > data.len() {
            return None;
        }
        let r = match mode {
            0 | 1 => (start, sk),
            2 => (start, end),
            3 => (sk, end),
            _ => return None,
        };
        if r.0 < r.1 {
            rs.push(r)
        }
        p = end;
    }
    if p != data.len() || rs.is_empty() {
        return None;
    }
    if mode == 1 {
        let mut inv = Vec::new();
        let mut pos = 0;
        for (a, b) in rs {
            if a > pos {
                inv.push((pos, a))
            }
            pos = b
        }
        if pos < data.len() {
            inv.push((pos, data.len()))
        }
        rs = inv
    }
    Some(rs)
}
// Two independently adapted sparse models, one for each semantic region.
// Use the same fast range machinery for both rather than paying LPC cost.
fn rlc_payload(e: Enc, n: usize, mode: u8) -> Option<Vec<u8>> {
    let body = e.finish();
    let mut v = b"RLC1".to_vec();
    put32(&mut v, n);
    v.push(mode);
    v.extend(body);
    (v.len() < n).then_some(v)
}
pub(super) fn encode_hybrid(
    data: &[u8],
    history: &[u8],
    s: &Streams,
    limit: usize,
    mode: u8,
) -> Option<Vec<u8>> {
    let n = s.data[0].len();
    if n < 2 * MIN_LIT || s.need_history > history.len() || limit < 64 {
        return None;
    }
    let rs = region_ranges(data, mode)?;
    if rs.len() > 8 {
        return None;
    }
    let h = &history[history.len() - s.need_history..];
    let source_mode = if data.starts_with(b"ELT1") {
        std::env::var("ASYM_S_ELF_LITERAL_SOURCE")
            .ok()
            .or_else(|| std::env::var("ASYM_LITERAL_SOURCE").ok())
    } else {
        std::env::var("ASYM_LITERAL_SOURCE").ok()
    };
    let (mode1, mode2) = match source_mode.as_deref() {
        Some("1") => (8, 9),
        Some("2") => (10, 11),
        Some("3") => (10, 7),
        Some("4") => (5, 11),
        Some("5") => (5, 13),
        Some("6") => (5, 14),
        Some("7") => (5, 15),
        Some("8") => (5, 16),
        Some("9") => (5, 17),
        Some("10") => (18, 13),
        Some("11") => (19, 13),
        Some("12") => (18, 15),
        _ => (5, 7),
    };
    let mut m = Model::new(raw_mode(mode1));
    let mut sm = Model::new(raw_mode(mode2));
    let mut pm = PrefixModel::new(mode1);
    let mut spm = PrefixModel::new(mode2);
    let mut fast = Enc::new();
    let mut slow = Enc::new();
    let mut fc = 0;
    let mut region = 0usize;
    let mut fail = false;
    literals_next(data.len(), s, |p, r, nd| {
        if fail {
            return;
        }
        let (c, src, valid) = source(h, data, p, r, nd);
        let b = data[p];
        while region < rs.len() && p >= rs[region].1 {
            region += 1
        }
        if region < rs.len() && p >= rs[region].0 {
            fc += 1;
            let (src, valid) = if (12..=17).contains(&mode1) {
                pm.as_mut().unwrap().run_source(h, data, p, r, nd)
            } else {
                (src, valid)
            };
            encode_symbol(
                &mut m,
                &mut pm,
                &mut fast,
                mode1,
                c,
                p,
                valid,
                src,
                b,
                if mode1 >= 18 { back(h, data, p, 3) } else { 0 },
            )
        } else {
            let (src, valid) = if (12..=17).contains(&mode2) {
                spm.as_mut().unwrap().run_source(h, data, p, r, nd)
            } else {
                (src, valid)
            };
            encode_symbol(
                &mut sm,
                &mut spm,
                &mut slow,
                mode2,
                c,
                p,
                valid,
                src,
                b,
                if mode2 >= 18 { back(h, data, p, 3) } else { 0 },
            )
        }
        if fast.out.len() + fast.pending + slow.out.len() + slow.pending + 64 >= limit {
            fail = true
        }
    })?;
    if fail || fc < MIN_LIT || n - fc < MIN_LIT {
        return None;
    }
    let f = rlc_payload(fast, fc, mode1)?;
    let s = rlc_payload(slow, n - fc, mode2)?;
    let size = 24 + 8 * rs.len() + f.len() + s.len();
    if size >= limit {
        return None;
    }
    let mut out = b"RLH1".to_vec();
    put32(&mut out, n);
    put32(&mut out, fc);
    put32(&mut out, f.len());
    put32(&mut out, s.len());
    out.push(rs.len() as u8);
    out.extend_from_slice(&[0; 3]);
    for (a, b) in rs {
        put32(&mut out, a);
        put32(&mut out, b)
    }
    out.extend_from_slice(&f);
    out.extend_from_slice(&s);
    Some(out)
}
pub(super) struct HybridReader {
    fast: Reader,
    slow: Reader,
    rs: Vec<(usize, usize)>,
    left: usize,
    region: usize,
}
impl HybridReader {
    pub(super) fn new(d: &[u8], n: usize) -> R<Self> {
        if n < 2 * MIN_LIT
            || n > MAX_DATA
            || d.len() < 24
            || d.get(..4) != Some(b"RLH1")
            || read32(d, 4)? != n
            || d.len() >= n
            || d[21..24] != [0; 3]
        {
            return Err("RLH header".into());
        }
        let fc = read32(d, 8)?;
        let fl = read32(d, 12)?;
        let sl = read32(d, 16)?;
        let c = d[20] as usize;
        if c == 0
            || c > 8
            || fc < MIN_LIT
            || fc > n - MIN_LIT
            || d.len() < 24 + 8 * c
            || fl.checked_add(sl) != Some(d.len() - 24 - 8 * c)
        {
            return Err("RLH bounds".into());
        }
        let mut p = 24;
        let mut last = 0;
        let mut rs = Vec::new();
        for _ in 0..c {
            let a = read32(d, p)?;
            let b = read32(d, p + 4)?;
            p += 8;
            if a < last || a >= b || b > MAX_DATA {
                return Err("RLH range order".into());
            }
            last = b;
            rs.push((a, b))
        }
        Ok(Self {
            fast: Reader::new(&d[p..p + fl], fc)?,
            slow: Reader::new(&d[p + fl..], n - fc)?,
            rs,
            left: n,
            region: 0,
        })
    }
    pub(super) fn append(
        &mut self,
        h: &[u8],
        out: &mut Vec<u8>,
        r: &[usize; 4],
        count: usize,
        nd: usize,
    ) -> R<()> {
        if count > self.left {
            return Err("RLH literal count".into());
        }
        let mut rem = count;
        while rem > 0 {
            let p = out.len();
            let mut end = p + rem;
            while self.region < self.rs.len() && p >= self.rs[self.region].1 {
                self.region += 1
            }
            let fast = if let Some(&(a, b)) = self.rs.get(self.region) {
                if p < a {
                    end = end.min(a);
                    false
                } else {
                    end = end.min(b);
                    true
                }
            } else {
                false
            };
            let k = end - p;
            if fast {
                self.fast.append(h, out, r, k, nd)?
            } else {
                self.slow.append(h, out, r, k, nd)?
            }
            rem -= k;
        }
        self.left -= count;
        Ok(())
    }
    pub(super) fn finish(&self) -> R<()> {
        if self.left != 0 {
            return Err("RLH remaining".into());
        }
        self.fast.finish()?;
        self.slow.finish()
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::*;
    #[test]
    fn prefix_exact() {
        let mut rnd = 7u32;
        let mut history = vec![0u8; 257];
        for b in &mut history {
            rnd ^= rnd << 13;
            rnd ^= rnd >> 17;
            rnd ^= rnd << 5;
            *b = rnd as u8;
        }
        let mut data = Vec::new();
        let mut schedule = Vec::new();
        for k in 0..192 {
            let len = 64 + (k % 37);
            let nd = match k % 5 {
                0 => 17,
                1 => 0,
                2 => 257,
                3 => 1000000,
                _ => 19,
            };
            let recent = if k % 3 == 0 { [0; 4] } else { [5, 9, 3, 1] };
            for i in 0..len {
                let p = data.len();
                let (_, src, valid) = source(&history, &data, p, &recent, nd);
                rnd ^= rnd << 13;
                rnd ^= rnd >> 17;
                rnd ^= rnd << 5;
                let b = if valid && i % 6 != 0 {
                    src ^ (rnd as u8 & 7)
                } else {
                    (i % 5) as u8
                };
                data.push(b);
            }
            schedule.push((len, nd, recent));
        }
        for mode in 8..=19 {
            let mut enc = Enc::new();
            let mut m = Model::new(raw_mode(mode));
            let mut pm = PrefixModel::new(mode);
            let mut pos = 0;
            for &(len, nd, recent) in &schedule {
                for p in pos..pos + len {
                    let (c, mut src, mut valid) = source(&history, &data, p, &recent, nd);
                    if (12..=17).contains(&mode) {
                        (src, valid) = pm
                            .as_mut()
                            .unwrap()
                            .run_source(&history, &data, p, &recent, nd);
                    }
                    encode_symbol(
                        &mut m,
                        &mut pm,
                        &mut enc,
                        mode,
                        c,
                        p,
                        valid,
                        src,
                        data[p],
                        if mode >= 18 {
                            back(&history, &data, p, 3)
                        } else {
                            0
                        },
                    );
                }
                pos += len;
            }
            let z = rlc_payload(enc, data.len(), mode).unwrap();
            for (bl, run) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut r = Reader::new(&z, data.len()).unwrap();
                r.branchless = bl;
                r.run_fast = run;
                let mut out = Vec::new();
                for &(len, nd, recent) in &schedule {
                    let split = len / 3;
                    r.append(&history, &mut out, &recent, split, nd).unwrap();
                    r.append(&history, &mut out, &recent, len - split, nd)
                        .unwrap();
                }
                r.finish().unwrap();
                assert_eq!(out, data);
                assert!(r.append(&history, &mut out, &[0; 4], 1, 0).is_err());
            }
        }
    }
}

#[cfg(test)]
mod score_tests {
    use super::*;
    #[test]
    fn fast_exact() {
        let mut x = 7u32;
        let d: Vec<_> = (0..30000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let (h, d) = d.split_at(10000);
        for p in [0, 1, 2, 3, 4, 5, 6, 20, 100, 1000, 19999] {
            for dist in [
                1, 2, 3, 4, 5, 7, 16, 20, 100, 999, 9999, 10000, 10001, 19999, 30000,
            ] {
                if dist <= h.len() + p {
                    assert_eq!(
                        run_score(h, d, p, dist, false),
                        run_score(h, d, p, dist, true)
                    )
                }
            }
        }
    }
}

#[cfg(test)]
mod reanchor_tests {
    use super::*;
    #[test]
    fn anchors_are_causal_and_switch() {
        let mut h = vec![0u8; 128];
        h[92..96].fill(255);
        h[108..112].fill(85);
        let mut data = vec![0u8; 48];
        data[12..16].fill(85);
        for mode in [15, 16, 17] {
            let mut pm = PrefixModel::new(mode).unwrap();
            let r = [32, 0, 0, 0];
            pm.run_source(&h, &data, 0, &r, 64);
            assert_eq!(pm.chosen, 64);
            let anchor = pm.period();
            for p in 1..=anchor {
                pm.last = p - 1;
                let mut suffix = data.clone();
                suffix[p..].fill(137);
                let mut other = PrefixModel::new(mode).unwrap();
                other.last = pm.last;
                other.chosen = pm.chosen;
                let a = pm.run_source(&h, &data, p, &r, 64);
                let b = other.run_source(&h, &suffix, p, &r, 64);
                assert_eq!((a, pm.chosen), (b, other.chosen));
                if p < anchor {
                    assert_eq!(pm.chosen, 64)
                } else {
                    assert_eq!(pm.chosen, 32)
                }
            }
        }
    }
}
