// Own RFC 8878-compatible literal-bitstream lifting/reconstruction.
// No zstd library, no external codec. Keeps original tree/header/sequences.
// Strict bounded format; unsupported compressed frames stored unchanged.
// Optimized byte-exact decoder: O(1) FSE reverse transition, stack-only tree codes,
// reusable per-worker scratch with generation-stamped hash table, single thread::scope
// with dynamic work-stealing directly into output slices, inline streaming SHA-256.
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
    time::Instant,
};
#[path = "numeric-fast.rs"]
mod numeric_scene;
type R<T> = Result<T, &'static str>;
#[inline(always)]
fn need(x: bool, e: &'static str) -> R<()> {
    if x {
        Ok(())
    } else {
        Err(e)
    }
}
#[inline(always)]
fn le(d: &[u8], p: usize, n: usize) -> R<usize> {
    need(n <= 8 && p <= d.len() && n <= d.len() - p, "integer bounds")?;
    Ok(d[p..p + n]
        .iter()
        .enumerate()
        .fold(0, |a, (i, &b)| a | ((b as usize) << (i * 8))))
}
#[inline(always)]
fn bits(d: &[u8], p: usize, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let i = p >> 3;
    let shift = p & 7;
    let mut x = d[i] as usize;
    if shift + n > 8 {
        x |= (d[i + 1] as usize) << 8
    }
    if shift + n > 16 {
        x |= (d[i + 2] as usize) << 16
    }
    (x >> shift) & ((1 << n) - 1)
}
struct Fwd<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Fwd<'a> {
    #[inline(always)]
    fn peek(&self, n: usize) -> R<usize> {
        need(n <= 16 && self.p + n <= self.d.len() * 8, "fwd bits")?;
        Ok(bits(self.d, self.p, n))
    }
    #[inline(always)]
    fn take(&mut self, n: usize) -> R<usize> {
        let x = self.peek(n)?;
        self.p += n;
        Ok(x)
    }
}
struct Rev<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Rev<'a> {
    #[inline(always)]
    fn new(d: &'a [u8]) -> R<Self> {
        let last = *d.last().ok_or("empty stream")?;
        need(last != 0, "marker")?;
        Ok(Self {
            d,
            p: (d.len() - 1) * 8 + (7 - last.leading_zeros()) as usize,
        })
    }
    #[inline(always)]
    fn take(&mut self, n: usize) -> R<usize> {
        need(n <= self.p && n <= 16, "reverse bits")?;
        self.p -= n;
        Ok(bits(self.d, self.p, n))
    }
}
#[derive(Clone, Copy)]
struct State {
    sym: u8,
    n: u8,
    base: u16,
}

fn fse_weights_stack(d: &[u8]) -> R<([State; 64], usize, usize)> {
    let mut b = Fwd { d, p: 0 };
    let lg = b.take(4)? + 5;
    need(lg <= 6, "accuracy")?;
    let size = 1usize << lg;
    let mut rem = size;
    let mut probs = [0i16; 16];
    let mut plen = 0usize;
    while rem > 0 {
        need(plen <= 11, "alphabet")?;
        let max = rem + 1;
        let n = usize::BITS as usize - max.leading_zeros() as usize;
        let th = 1 << (n - 1);
        let short = (1 << n) - 1 - max;
        let low = b.peek(n - 1)?;
        let v = if low < short {
            b.take(n - 1)?
        } else {
            let v = b.take(n)?;
            if v >= th {
                v - short
            } else {
                v
            }
        };
        let c = v as i16 - 1;
        need(c.unsigned_abs() as usize <= rem, "probability")?;
        probs[plen] = c;
        plen += 1;
        rem -= c.unsigned_abs() as usize;
        if c == 0 {
            loop {
                let k = b.take(2)?;
                need(plen + k <= 12, "zeros")?;
                for _ in 0..k {
                    probs[plen] = 0;
                    plen += 1
                }
                if k != 3 {
                    break;
                }
            }
        }
    }
    let mut nz = 0usize;
    for i in 0..plen {
        if probs[i] != 0 {
            nz += 1
        }
    }
    need(nz >= 2, "degenerate FSE")?;
    let mut slots = [255u8; 64];
    let mut hi = size - 1;
    for i in 0..plen {
        if probs[i] == -1 {
            slots[hi] = i as u8;
            hi = hi.checked_sub(1).ok_or("spread")?
        }
    }
    let step = (size >> 1) + (size >> 3) + 3;
    let mut p = 0;
    for i in 0..plen {
        let c = probs[i];
        for _ in 0..c.max(0) {
            need(slots[p] == 255, "spread collision")?;
            slots[p] = i as u8;
            p = (p + step) & (size - 1);
            while p > hi {
                p = (p + step) & (size - 1)
            }
        }
    }
    need(p == 0 && !slots[..size].contains(&255), "spread coverage")?;
    let mut next = [0usize; 16];
    for i in 0..plen {
        next[i] = probs[i].unsigned_abs() as usize
    }
    let mut out = [State {
        sym: 0,
        n: 0,
        base: 0,
    }; 64];
    for idx in 0..size {
        let sym = slots[idx];
        let k = next[sym as usize];
        next[sym as usize] = k + 1;
        let nb = lg - (usize::BITS as usize - 1 - k.leading_zeros() as usize);
        out[idx] = State {
            sym,
            n: nb as u8,
            base: ((k << nb) - size) as u16,
        };
    }
    Ok((out, lg, b.p.div_ceil(8)))
}

fn tree_codes(t: &[u8]) -> R<([(u16, u8); 256], usize)> {
    let h = *t.first().ok_or("tree")? as usize;
    let mut w = [0u8; 256];
    let mut wlen = 0usize;
    if h >= 128 {
        let n = h - 127;
        need(t.len() == 1 + n.div_ceil(2), "direct tree")?;
        for i in 0..n {
            w[i] = (t[1 + (i >> 1)] >> (if i & 1 == 0 { 4 } else { 0 })) & 15
        }
        wlen = n;
    } else {
        need(h > 0 && t.len() == h + 1, "weight size")?;
        let (tab, lg, k) = fse_weights_stack(&t[1..])?;
        let mut r = Rev::new(&t[1 + k..])?;
        let mut s = [r.take(lg)?, r.take(lg)?];
        let mut turn = 0usize;
        loop {
            need(wlen < 255, "weight limit")?;
            let x = tab[s[turn]];
            w[wlen] = x.sym;
            wlen += 1;
            if x.n as usize > r.p {
                w[wlen] = tab[s[turn ^ 1]].sym;
                wlen += 1;
                break;
            }
            s[turn] = x.base as usize + r.take(x.n as usize)?;
            turn ^= 1;
        }
    }
    need(wlen > 0 && wlen <= 255, "weights")?;
    let mut sum = 0usize;
    let mut cnt = [0usize; 12];
    for i in 0..wlen {
        let v = w[i] as usize;
        need(v <= 11, "weights")?;
        if v > 0 {
            sum += 1usize << (v - 1);
            cnt[v] += 1;
        }
    }
    need(sum > 0, "zero tree")?;
    let dep = usize::BITS as usize - sum.leading_zeros() as usize;
    need(dep <= 11, "depth")?;
    let left = (1usize << dep) - sum;
    need(left.is_power_of_two(), "tree sum")?;
    let last_w = (usize::BITS - left.leading_zeros()) as u8;
    w[wlen] = last_w;
    wlen += 1;
    cnt[last_w as usize] += 1;
    need(cnt[1] >= 2, "terminals")?;
    let mut next_at = [0usize; 12];
    let mut at = 0usize;
    for weight in 1..=dep {
        let c = cnt[weight];
        if c > 0 {
            let run = 1usize << (weight - 1);
            need(
                (at & (run - 1)) == 0 && at + (c << (weight - 1)) <= (1usize << dep),
                "prefix",
            )?;
            next_at[weight] = at;
            at += c << (weight - 1);
        }
    }
    need(at == 1usize << dep, "prefix coverage")?;
    let mut codes = [(0u16, 0u8); 256];
    for sym in 0..wlen {
        let wt = w[sym] as usize;
        if wt > 0 {
            let pos = next_at[wt];
            codes[sym] = ((pos >> (wt - 1)) as u16, (dep + 1 - wt) as u8);
            next_at[wt] = pos + (1usize << (wt - 1));
        }
    }
    Ok((codes, dep))
}

#[inline]
fn encode_stream_into(d: &[u8], codes: &[(u16, u8); 256], out: &mut Vec<u8>) -> R<()> {
    let (mut v, mut n) = (0u64, 0u32);
    for &x in d.iter().rev() {
        let (c, k) = codes[x as usize];
        need(k != 0, "unknown literal")?;
        v |= (c as u64) << n;
        n += k as u32;
        if n >= 32 {
            out.extend_from_slice(&(v as u32).to_le_bytes());
            v >>= 32;
            n -= 32;
        }
    }
    while n >= 8 {
        out.push(v as u8);
        v >>= 8;
        n -= 8;
    }
    out.push((v | (1u64 << n)) as u8);
    Ok(())
}

#[inline]
fn lower_into(treeb: &[u8], raw: &[u8], streams: usize, out: &mut Vec<u8>) -> R<()> {
    let (codes, _) = tree_codes(treeb)?;
    if streams == 1 {
        return encode_stream_into(raw, &codes, out);
    }
    let q = raw.len().div_ceil(4);
    need(q * 3 <= raw.len(), "stream counts")?;
    let hdr_pos = out.len();
    out.extend_from_slice(&[0u8; 6]);
    let mut lens = [0usize; 3];
    for i in 0..4 {
        let start = out.len();
        let slice = &raw[i * q..if i == 3 { raw.len() } else { (i + 1) * q }];
        encode_stream_into(slice, &codes, out)?;
        if i < 3 {
            let sl = out.len() - start;
            need(sl < 65536, "jump size")?;
            lens[i] = sl;
        }
    }
    for i in 0..3 {
        out[hdr_pos + i * 2..hdr_pos + i * 2 + 2].copy_from_slice(&(lens[i] as u16).to_le_bytes());
    }
    Ok(())
}

#[inline(always)]
fn prefix_tree(p: &[u8]) -> R<(&[u8], usize, usize)> {
    need(
        p.len() >= 10 && p[..4] == [0x28, 0xb5, 0x2f, 0xfd],
        "prefix magic",
    )?;
    let f = p[4];
    let single = f & 32 != 0;
    let a = 5 + (!single) as usize + [if single { 1 } else { 0 }, 2, 4, 8][(f >> 6) as usize] + 3;
    let b = le(p, a, 1)?;
    need(b & 3 == 2, "prefix kind")?;
    let fmt = (b >> 2) & 3;
    let h = [3, 3, 4, 5][fmt];
    let nb = [10, 10, 14, 18][fmt];
    let n = (le(p, a, h)? >> 4) & ((1 << nb) - 1);
    need(a + h < p.len(), "prefix tree size")?;
    Ok((&p[a + h..], n, if fmt == 0 { 1 } else { 4 }))
}

#[inline(always)]
fn take<'a>(d: &'a [u8], p: &mut usize, n: usize) -> R<&'a [u8]> {
    need(*p <= d.len() && n <= d.len() - *p, "lane bounds")?;
    let b = &d[*p..*p + n];
    *p += n;
    Ok(b)
}

const LLB: [usize; 36] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24, 28, 32, 40, 48, 64,
    128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536,
];
const LLN: [usize; 36] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11,
    12, 13, 14, 15, 16,
];
const MLB: [usize; 53] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 37, 39, 41, 43, 47, 51, 59, 67, 83, 99, 131, 259, 515, 1027,
    2051, 4099, 8195, 16387, 32771, 65539,
];
const MLN: [usize; 53] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];
const LL: [i16; 36] = [
    4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1,
    -1, -1, -1, -1,
];
const ML: [i16; 53] = {
    let mut a = [1; 53];
    let t = [1, 4, 3, 2, 2, 2, 2, 2, 2];
    let mut i = 0;
    while i < 9 {
        a[i] = t[i];
        i += 1
    }
    i = 46;
    while i < 53 {
        a[i] = -1;
        i += 1
    }
    a
};
const OF: [i16; 29] = {
    let mut a = [1; 29];
    a[6] = 2;
    a[7] = 2;
    a[8] = 2;
    let mut i = 24;
    while i < 29 {
        a[i] = -1;
        i += 1
    }
    a
};
type Token = (usize, usize, usize);

#[derive(Clone, Copy)]
struct RevSym {
    c: u16,
    offset: u16,
    split: u16,
    nb_hi: u8,
    nb_lo: u8,
}
impl RevSym {
    const EMPTY: Self = Self {
        c: 0,
        offset: 0,
        split: 0,
        nb_hi: 0,
        nb_lo: 0,
    };
}

struct RevFse {
    lg: usize,
    size: usize,
    state_sym: [u8; 512],
    states: [u16; 512],
    syms: [RevSym; 64],
}
impl RevFse {
    const fn empty() -> Self {
        Self {
            lg: 0,
            size: 0,
            state_sym: [0; 512],
            states: [0; 512],
            syms: [RevSym::EMPTY; 64],
        }
    }
    fn build_from_probs(probs: &[i16], lg: usize) -> R<Self> {
        let size = 1usize << lg;
        need(size <= 512 && probs.len() <= 64, "fse bounds")?;
        need(
            probs
                .iter()
                .map(|x| x.unsigned_abs() as usize)
                .sum::<usize>()
                == size,
            "distribution",
        )?;
        let mut slots = [255u8; 512];
        let mut hi = size - 1;
        for (i, &c) in probs.iter().enumerate() {
            if c == -1 {
                slots[hi] = i as u8;
                hi = hi.checked_sub(1).ok_or("spread")?
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut p = 0usize;
        for (i, &c) in probs.iter().enumerate() {
            for _ in 0..c.max(0) {
                need(slots[p] == 255, "spread collision")?;
                slots[p] = i as u8;
                p = (p + step) & (size - 1);
                while p > hi {
                    p = (p + step) & (size - 1)
                }
            }
        }
        need(p == 0 && !slots[..size].contains(&255), "spread coverage")?;
        let mut rev = Self::empty();
        rev.lg = lg;
        rev.size = size;
        let mut off = 0usize;
        let mut cursor = [0usize; 64];
        for (sym, &pr) in probs.iter().enumerate() {
            let c = pr.unsigned_abs() as usize;
            if c > 0 {
                let b = (usize::BITS - 1 - c.leading_zeros()) as usize;
                let nb_hi = lg - b;
                let nb_lo = nb_hi.saturating_sub(1);
                let split = (c << nb_hi) - size;
                rev.syms[sym] = RevSym {
                    c: c as u16,
                    offset: off as u16,
                    split: split as u16,
                    nb_hi: nb_hi as u8,
                    nb_lo: nb_lo as u8,
                };
                cursor[sym] = off;
                off += c;
            }
        }
        for st in 0..size {
            let sym = slots[st] as usize;
            rev.state_sym[st] = sym as u8;
            rev.states[cursor[sym]] = st as u16;
            cursor[sym] += 1;
        }
        Ok(rev)
    }
    fn init_rle(&mut self, sym: usize) {
        self.lg = 0;
        self.size = 1;
        self.state_sym[0] = sym as u8;
        self.states[0] = 0;
        self.syms = [RevSym::EMPTY; 64];
        self.syms[sym] = RevSym {
            c: 1,
            offset: 0,
            split: 0,
            nb_hi: 0,
            nb_lo: 0,
        };
    }
    fn parse_fse_into(&mut self, d: &[u8], max_log: usize, max_sym: usize) -> R<usize> {
        let mut b = Fwd { d, p: 0 };
        let lg = b.take(4)? + 5;
        need(lg <= max_log, "accuracy")?;
        let size = 1usize << lg;
        let mut rem = size;
        let mut probs = [0i16; 64];
        let mut plen = 0usize;
        while rem > 0 {
            need(plen <= max_sym, "alphabet")?;
            let max = rem + 1;
            let n = usize::BITS as usize - max.leading_zeros() as usize;
            let th = 1 << (n - 1);
            let short = (1 << n) - 1 - max;
            let low = b.peek(n - 1)?;
            let v = if low < short {
                b.take(n - 1)?
            } else {
                let v = b.take(n)?;
                if v >= th {
                    v - short
                } else {
                    v
                }
            };
            let c = v as i16 - 1;
            need(c.unsigned_abs() as usize <= rem, "probability")?;
            probs[plen] = c;
            plen += 1;
            rem -= c.unsigned_abs() as usize;
            if c == 0 {
                loop {
                    let k = b.take(2)?;
                    need(plen + k <= max_sym + 1, "zeros")?;
                    for _ in 0..k {
                        probs[plen] = 0;
                        plen += 1
                    }
                    if k != 3 {
                        break;
                    }
                }
            }
        }
        let mut nz = 0usize;
        for i in 0..plen {
            if probs[i] != 0 {
                nz += 1
            }
        }
        need(nz >= 2, "degenerate FSE")?;
        *self = Self::build_from_probs(&probs[..plen], lg)?;
        Ok(b.p.div_ceil(8))
    }
    #[inline(always)]
    fn step(&self, sym: usize, q: usize) -> R<(usize, usize, usize)> {
        let info = self.syms[sym];
        if info.c == 0 {
            return Err("missing predecessor");
        }
        let nb = if q >= info.split as usize {
            info.nb_hi as usize
        } else {
            info.nb_lo as usize
        };
        let k = (q + self.size) >> nb;
        let prev = self.states[info.offset as usize + (k - info.c as usize)] as usize;
        let bits_val = q & ((1usize << nb) - 1);
        Ok((prev, bits_val, nb))
    }
}

fn default_rev_tables() -> &'static [RevFse; 3] {
    static T: OnceLock<[RevFse; 3]> = OnceLock::new();
    T.get_or_init(|| {
        [
            RevFse::build_from_probs(&LL, 6).expect("LL"),
            RevFse::build_from_probs(&OF, 5).expect("OF"),
            RevFse::build_from_probs(&ML, 6).expect("ML"),
        ]
    })
}

#[inline(always)]
fn seq_count(d: &[u8]) -> R<usize> {
    let x = le(d, 0, 1)?;
    if x < 128 {
        Ok(x)
    } else if x < 255 {
        Ok(((x - 128) << 8) + le(d, 1, 1)?)
    } else {
        Ok(0x7f00 + le(d, 1, 2)?)
    }
}

#[inline(always)]
fn len_code(v: usize, base: &[usize], nb: &[usize]) -> R<(usize, usize, usize)> {
    let z = base[0];
    let direct = if z == 0 { 16 } else { 32 };
    if v >= z && v - z < direct {
        return Ok((v - z, 0, 0));
    }
    let i = base
        .partition_point(|&x| x <= v)
        .checked_sub(1)
        .ok_or("length code")?;
    let d = v - base[i];
    need(d < 1 << nb[i], "length range")?;
    Ok((i, d, nb[i]))
}

#[inline(always)]
fn seq_encode_into(
    h: &[u8],
    tokens: &[Token],
    mut s: [usize; 3],
    custom: &mut [RevFse; 3],
    out: &mut Vec<u8>,
) -> R<()> {
    let x = le(h, 0, 1)?;
    let (mut p, n) = if x < 128 {
        (1, x)
    } else if x < 255 {
        (2, ((x - 128) << 8) + le(h, 1, 1)?)
    } else {
        (3, 0x7f00 + le(h, 1, 2)?)
    };
    need(n == tokens.len(), "sequence header")?;
    if n == 0 {
        need(p == h.len(), "sequence header")?;
        out.extend_from_slice(h);
        return Ok(());
    }
    need(n <= 43690, "sequence count")?;
    let mode = le(h, p, 1)?;
    p += 1;
    need(mode & 3 == 0, "sequence reserved")?;
    let defs = default_rev_tables();
    let mut use_def = [false; 3];
    for (i, shift) in [6, 4, 2].into_iter().enumerate() {
        let max = [35, 31, 52][i];
        let m = (mode >> shift) & 3;
        match m {
            0 => {
                use_def[i] = true;
            }
            1 => {
                let sym = le(h, p, 1)?;
                need(sym <= max, "rle symbol")?;
                p += 1;
                custom[i].init_rle(sym);
            }
            2 => {
                let k = custom[i].parse_fse_into(
                    h.get(p..).ok_or("table bounds")?,
                    if i == 1 { 8 } else { 9 },
                    max,
                )?;
                p += k;
            }
            _ => return Err("repeat table"),
        }
    }
    need(p == h.len(), "sequence header")?;
    let t0: &RevFse = if use_def[0] { &defs[0] } else { &custom[0] };
    let t1: &RevFse = if use_def[1] { &defs[1] } else { &custom[1] };
    let t2: &RevFse = if use_def[2] { &defs[2] } else { &custom[2] };
    let tabs = [t0, t1, t2];

    out.extend_from_slice(h);
    let (mut bv, mut bn) = (0u64, 0u32);
    #[inline(always)]
    fn add_bits(bv: &mut u64, bn: &mut u32, out: &mut Vec<u8>, v: usize, nb: usize) -> R<()> {
        need(nb <= 16 && v < (1usize << nb), "bit range")?;
        *bv |= (v as u64) << *bn;
        *bn += nb as u32;
        if *bn >= 32 {
            out.extend_from_slice(&(*bv as u32).to_le_bytes());
            *bv >>= 32;
            *bn -= 32;
        }
        Ok(())
    }
    for (i, &(l, m, o)) in tokens.iter().rev().enumerate() {
        need(o > 0, "offset code")?;
        let (lc, lv, ln) = len_code(l, &LLB, &LLN)?;
        let (mc, mv, mn) = len_code(m, &MLB, &MLN)?;
        let oc = usize::BITS as usize - 1 - o.leading_zeros() as usize;
        need(oc <= 16, "offset code")?;
        let sy = [lc, oc, mc];
        if i == 0 {
            for j in 0..3 {
                need(
                    s[j] < tabs[j].size && tabs[j].state_sym[s[j]] as usize == sy[j],
                    "final state",
                )?;
            }
        } else {
            for j in [1usize, 2, 0] {
                let (prev, bits_val, nb) = tabs[j].step(sy[j], s[j])?;
                add_bits(&mut bv, &mut bn, out, bits_val, nb)?;
                s[j] = prev;
            }
        }
        add_bits(&mut bv, &mut bn, out, lv, ln)?;
        add_bits(&mut bv, &mut bn, out, mv, mn)?;
        add_bits(&mut bv, &mut bn, out, o - (1usize << oc), oc)?;
    }
    for i in [2usize, 1, 0] {
        add_bits(&mut bv, &mut bn, out, s[i], tabs[i].lg)?;
    }
    while bn >= 8 {
        out.push(bv as u8);
        bv >>= 8;
        bn -= 8;
    }
    out.push((bv | (1u64 << bn)) as u8);
    Ok(())
}

#[inline(always)]
fn distance(o: usize, l: usize, r: &[usize; 3]) -> R<usize> {
    need(o > 0, "offset zero")?;
    if o > 3 {
        return Ok(o - 3);
    }
    if o == 3 && l == 0 {
        return r[0].checked_sub(1).ok_or("offset zero");
    }
    Ok(r[o - 1 + (l == 0) as usize])
}
#[inline(always)]
fn recent(o: usize, l: usize, r: &mut [usize; 3]) -> R<usize> {
    let d = distance(o, l, r)?;
    need(d > 0, "distance")?;
    if o > 3 || (o == 3 && l == 0) {
        *r = [d, r[0], r[1]]
    } else {
        let i = o - 1 + (l == 0) as usize;
        for j in (1..=i).rev() {
            r[j] = r[j - 1]
        }
        r[0] = d;
    }
    Ok(d)
}

#[inline(always)]
fn longest(d: &[u8], p: usize, q: usize) -> usize {
    if q >= p || p >= d.len() {
        return 0;
    }
    let max = d.len() - p;
    let mut k = 0usize;
    while k + 8 <= max {
        let x = u64::from_le_bytes(d[p + k..p + k + 8].try_into().unwrap())
            ^ u64::from_le_bytes(d[q + k..q + k + 8].try_into().unwrap());
        if x != 0 {
            return k + (x.trailing_zeros() >> 3) as usize;
        }
        k += 8;
    }
    while k < max && d[p + k] == d[q + k] {
        k += 1
    }
    k
}

const NIL: u16 = u16::MAX;
#[inline(always)]
fn key3(d: &[u8], p: usize) -> u32 {
    if p + 4 <= d.len() {
        u32::from_le_bytes(d[p..p + 4].try_into().unwrap()) & 0x00ff_ffff
    } else {
        (d[p] as u32) | ((d[p + 1] as u32) << 8) | ((d[p + 2] as u32) << 16)
    }
}
#[allow(dead_code)]
#[inline(always)]
fn word4(d: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(d[p..p + 4].try_into().unwrap())
}

struct Cand {
    a: [(usize, usize); 11],
    n: usize,
}
impl Cand {
    #[inline(always)]
    fn new() -> Self {
        Self {
            a: [(0, 0); 11],
            n: 0,
        }
    }
    #[inline(always)]
    fn ranked(&mut self, i: usize) -> Option<(usize, usize)> {
        if i >= self.n {
            return None;
        }
        if i == 0 {
            return self.a[..self.n]
                .iter()
                .copied()
                .min_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        let (_, x, _) =
            self.a[..self.n].select_nth_unstable_by(i, |a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Some(*x)
    }
    #[inline(always)]
    fn push(&mut self, x: (usize, usize)) {
        self.a[self.n] = x;
        self.n += 1
    }
}

struct ZpScratch {
    table: [u32; 8192],
    last: [u16; 8192],
    cur_gen: u8,
    prev: [u16; 4096],
    tokens: Vec<Token>,
    lit: Vec<u8>,
    frame_out: Vec<u8>,
    custom_fse: [RevFse; 3],
}
impl ZpScratch {
    fn new() -> Box<Self> {
        Box::new(Self {
            table: [0; 8192],
            last: [NIL; 8192],
            cur_gen: 0,
            prev: [NIL; 4096],
            tokens: Vec::with_capacity(512),
            lit: Vec::with_capacity(4096),
            frame_out: Vec::with_capacity(4200),
            custom_fse: [RevFse::empty(), RevFse::empty(), RevFse::empty()],
        })
    }
    #[inline]
    fn build_pred(&mut self, d: &[u8]) {
        assert!(d.len() <= 4096);
        self.cur_gen = self.cur_gen.wrapping_add(1);
        if self.cur_gen == 0 {
            self.table.fill(0);
            self.cur_gen = 1;
        }
        let gtag = (self.cur_gen as u32) << 24;
        let n = d.len();
        let fast_lim = n.saturating_sub(3);
        for p in 0..fast_lim {
            let k = u32::from_le_bytes(d[p..p + 4].try_into().unwrap()) & 0x00ff_ffff;
            let want = gtag | k;
            let mut h = ((k.wrapping_mul(0x9e3779b1)) >> 19) as usize;
            loop {
                let entry = self.table[h];
                if entry == want {
                    self.prev[p] = self.last[h];
                    self.last[h] = p as u16;
                    break;
                }
                if (entry & 0xff00_0000) != gtag {
                    self.prev[p] = NIL;
                    self.table[h] = want;
                    self.last[h] = p as u16;
                    break;
                }
                h = (h + 1) & 8191;
            }
        }
        if n >= 3 {
            let p = n - 3;
            let k = (d[p] as u32) | ((d[p + 1] as u32) << 8) | ((d[p + 2] as u32) << 16);
            let want = gtag | k;
            let mut h = ((k.wrapping_mul(0x9e3779b1)) >> 19) as usize;
            loop {
                let entry = self.table[h];
                if entry == want {
                    self.prev[p] = self.last[h];
                    self.last[h] = p as u16;
                    break;
                }
                if (entry & 0xff00_0000) != gtag {
                    self.prev[p] = NIL;
                    self.table[h] = want;
                    self.last[h] = p as u16;
                    break;
                }
                h = (h + 1) & 8191;
            }
        }
    }
    #[inline]
    fn ll(&self, d: &[u8], pos: usize, r: &[usize; 3]) -> usize {
        let n = d.len();
        let fast_lim = n.saturating_sub(3);
        let (r0, r1, r2) = (r[0], r[1], r[2]);
        for p in pos..fast_lim {
            let w4 = u32::from_le_bytes(d[p..p + 4].try_into().unwrap());
            let w3 = w4 & 0x00ff_ffff;
            if r0 > 0
                && r0 <= p
                && (u32::from_le_bytes(d[p - r0..p - r0 + 4].try_into().unwrap()) & 0x00ff_ffff)
                    == w3
            {
                return p - pos;
            }
            if r1 > 0
                && r1 <= p
                && (u32::from_le_bytes(d[p - r1..p - r1 + 4].try_into().unwrap()) & 0x00ff_ffff)
                    == w3
            {
                return p - pos;
            }
            if r2 > 0
                && r2 <= p
                && (u32::from_le_bytes(d[p - r2..p - r2 + 4].try_into().unwrap()) & 0x00ff_ffff)
                    == w3
            {
                return p - pos;
            }
            let mut q = self.prev[p];
            if q != NIL {
                for _ in 0..4 {
                    let j = q as usize;
                    if u32::from_le_bytes(d[j..j + 4].try_into().unwrap()) == w4 {
                        return p - pos;
                    }
                    q = self.prev[j];
                    if q == NIL {
                        break;
                    }
                }
            }
        }
        if n >= 3 && pos <= n - 3 {
            let p = n - 3;
            let w3 = key3(d, p);
            for &di in r {
                if di > 0 && di <= p && key3(d, p - di) == w3 {
                    return p - pos;
                }
            }
        }
        n.saturating_sub(pos)
    }
    #[inline]
    fn candidates(&self, d: &[u8], p: usize, l: usize, r: &[usize; 3]) -> Cand {
        let mut v = Cand::new();
        let mut add = |o| {
            if let Ok(dist) = distance(o, l, r) {
                if dist > 0 && dist <= p {
                    let n = longest(d, p, p - dist);
                    if n >= 3 {
                        v.push((o, n))
                    }
                }
            }
        };
        for o in 1..=3 {
            add(o)
        }
        if p + 3 <= d.len() {
            let mut q = self.prev[p];
            for _ in 0..8 {
                if q == NIL {
                    break;
                }
                let i = q as usize;
                add(p - i + 3);
                q = self.prev[i]
            }
        }
        v
    }
    #[inline]
    fn winner(&self, d: &[u8], p: usize, l: usize, r: &[usize; 3]) -> Option<(usize, usize)> {
        if p >= d.len() {
            return None;
        }
        let mut best: (usize, usize) = (usize::MAX, 0);
        let max = d.len() - p;
        let mut visit = |o: usize| {
            let Ok(dist) = distance(o, l, r) else { return };
            if dist == 0 || dist > p {
                return;
            }
            let q = p - dist;
            let min = best.1.max(3);
            if min > max {
                return;
            }
            if d[p + min - 1] != d[q + min - 1] || d[p..p + min] != d[q..q + min] {
                return;
            }
            let mut k = min;
            if o >= best.0 && k == best.1 && (k == max || d[p + k] != d[q + k]) {
                return;
            }
            while k + 8 <= max {
                let x = u64::from_le_bytes(d[p + k..p + k + 8].try_into().unwrap())
                    ^ u64::from_le_bytes(d[q + k..q + k + 8].try_into().unwrap());
                if x != 0 {
                    k += (x.trailing_zeros() >> 3) as usize;
                    if k > best.1 || (k == best.1 && o < best.0) {
                        best = (o, k)
                    }
                    return;
                }
                k += 8;
            }
            while k < max && d[p + k] == d[q + k] {
                k += 1
            }
            if k > best.1 || (k == best.1 && o < best.0) {
                best = (o, k)
            }
        };
        for o in 1..=3 {
            visit(o)
        }
        if p + 3 <= d.len() {
            let mut q = self.prev[p];
            for _ in 0..8 {
                if q == NIL {
                    break;
                }
                let i = q as usize;
                visit(p - i + 3);
                q = self.prev[i];
            }
        }
        if best.1 >= 3 {
            Some(best)
        } else {
            None
        }
    }
    #[inline]
    fn unpred_into(&mut self, raw: &[u8], n: usize, lanes: [&[u8]; 3]) -> R<()> {
        self.tokens.clear();
        if n == 0 {
            need(
                lanes[0].is_empty() && lanes[1].is_empty() && lanes[2].is_empty(),
                "token leftovers",
            )?;
            return Ok(());
        }
        self.build_pred(raw);
        let mut r = [1usize, 4, 8];
        let (mut pos, mut curs) = (0usize, [0usize; 3]);
        for _ in 0..n {
            let x = uv(lanes[0], &mut curs[0])?;
            let q = self.ll(raw, pos, &r) as isize;
            let l = q + if x & 1 == 0 {
                (x / 2) as isize
            } else {
                -((x / 2) as isize) - 1
            };
            need(
                l >= 0 && l as usize <= raw.len() - pos,
                "literal prediction",
            )?;
            let l = l as usize;
            let p = pos + l;
            let y = uv(lanes[1], &mut curs[1])?;
            let slack = uv(lanes[2], &mut curs[2])?;
            let (o, mx) = if y & 1 != 0 {
                let o = y >> 1;
                let d = distance(o, l, &r)?;
                need(d > 0 && d <= p, "distance")?;
                (o, longest(raw, p, p - d))
            } else if y == 0 {
                self.winner(raw, p, l, &r).ok_or("offset rank zero")?
            } else {
                self.candidates(raw, p, l, &r)
                    .ranked(y >> 1)
                    .ok_or("offset rank")?
            };
            need(slack + 3 <= mx, "match length")?;
            let m = mx - slack;
            self.tokens.push((l, m, o));
            recent(o, l, &mut r)?;
            pos = p + m;
            need(pos <= raw.len(), "position")?;
        }
        need(curs == lanes.map(|x| x.len()), "token leftovers")?;
        Ok(())
    }
    #[inline]
    fn restore_into(&mut self, j: Job<'_>, dst: &mut [u8]) -> R<()> {
        if j.tag == 0 {
            need(j.fallback.len() == j.orig, "frame size")?;
            dst.copy_from_slice(j.fallback);
            return Ok(());
        }
        self.frame_out.clear();
        self.frame_out.extend_from_slice(j.p);
        if j.tag == 3 {
            self.frame_out.extend_from_slice(j.raw);
        } else {
            let num = seq_count(j.sh)?;
            need(num <= j.raw.len() / 3, "sequence count")?;
            self.unpred_into(j.raw, num, [j.ll, j.oo, j.mm])?;
            self.lit.clear();
            let mut q = 0usize;
            for &(l, m, _) in &self.tokens {
                need(q + l + m <= j.raw.len(), "token bounds")?;
                self.lit.extend_from_slice(&j.raw[q..q + l]);
                q += l + m;
            }
            self.lit.extend_from_slice(&j.raw[q..]);
            if j.tag == 1 {
                let (t, n, s) = prefix_tree(j.p)?;
                need(n == self.lit.len(), "literal count")?;
                lower_into(t, &self.lit, s, &mut self.frame_out)?;
            } else if j.tag == 2 {
                self.frame_out.extend_from_slice(&self.lit);
            } else {
                return Err("tag");
            }
            seq_encode_into(
                j.sh,
                &self.tokens,
                j.st,
                &mut self.custom_fse,
                &mut self.frame_out,
            )?;
        }
        need(self.frame_out.len() == j.orig, "frame size")?;
        dst.copy_from_slice(&self.frame_out);
        Ok(())
    }
}

#[inline(always)]
fn uv(d: &[u8], p: &mut usize) -> R<usize> {
    let mut x = 0usize;
    for i in 0..5 {
        let z = *d.get(*p).ok_or("var bound")?;
        *p += 1;
        x |= ((z & 127) as usize) << (i * 7);
        if z < 128 {
            return Ok(x);
        }
    }
    Err("var length")
}

#[derive(Clone, Copy)]
struct Job<'a> {
    orig: usize,
    tag: u8,
    p: &'a [u8],
    sh: &'a [u8],
    raw: &'a [u8],
    ll: &'a [u8],
    oo: &'a [u8],
    mm: &'a [u8],
    st: [usize; 3],
    fallback: &'a [u8],
}

fn zp2_decode_lanes_workers(
    lanes: [&[u8]; 8],
    lens: [usize; 8],
    workers_hint: Option<usize>,
) -> R<Vec<u8>> {
    let mut c = [0usize; 8];
    let count = le(take(lanes[0], &mut c[0], 4)?, 0, 4)?;
    need(count <= 100000, "entries")?;
    let workers = workers_hint
        .or_else(|| {
            std::env::var("ZP_THREADS")
                .ok()
                .and_then(|x| x.parse::<usize>().ok())
        })
        .unwrap_or(4)
        .clamp(1, 16);

    enum Segment<'a> {
        Copy(&'a [u8]),
        Frames {
            start: usize,
            end: usize,
            bytes: usize,
        },
    }
    let mut jobs = Vec::with_capacity(65536);
    let mut segments: Vec<Segment<'_>> = Vec::with_capacity(count * 4);
    let mut total_out = 0usize;
    const CHUNK: usize = 128;

    for _ in 0..count {
        let hn = le(take(lanes[0], &mut c[0], 4)?, 0, 4)?;
        let h = take(lanes[0], &mut c[0], hn)?;
        need(
            h.get(..4) == Some(b"RSCC") && le(h, 4, 4)? == 2,
            "RSCC header",
        )?;
        let bs = le(h, 8, 4)?;
        let n = le(h, 12, 4)?;
        need(
            bs >= 256 && bs <= 1 << 20 && bs.is_power_of_two() && hn == 16 + 4 * (n / bs + 1),
            "RSCC geometry",
        )?;
        segments.push(Segment::Copy(h));
        total_out = total_out.checked_add(hn).ok_or("output cap")?;
        let nframes = n / bs + 1;
        let mut chunk_start = jobs.len();
        let mut chunk_bytes = 0usize;
        for i in 0..nframes {
            let orig = le(h, 16 + 4 * i, 4)?;
            need(orig > 0 && orig <= 65535, "frame size")?;
            let m = take(lanes[0], &mut c[0], 19)?;
            let tag = m[0];
            let mut v = [0usize; 9];
            for j in 0..9 {
                v[j] = le(m, 1 + 2 * j, 2)?
            }
            let mut j = Job {
                orig,
                tag,
                p: &[],
                sh: &[],
                raw: &[],
                ll: &[],
                oo: &[],
                mm: &[],
                st: [v[6], v[7], v[8]],
                fallback: &[],
            };
            if tag == 0 {
                need(v.iter().all(|&x| x == 0), "fallback fields")?;
                j.fallback = take(lanes[7], &mut c[7], orig)?;
            } else {
                need(matches!(tag, 1..=3) && v[2] <= 4096, "descriptor")?;
                j.p = take(lanes[1], &mut c[1], v[0])?;
                j.sh = take(lanes[2], &mut c[2], v[1])?;
                j.raw = take(lanes[3], &mut c[3], v[2])?;
                j.ll = take(lanes[4], &mut c[4], v[3])?;
                j.oo = take(lanes[5], &mut c[5], v[4])?;
                j.mm = take(lanes[6], &mut c[6], v[5])?;
                if tag == 3 {
                    need(
                        v[1] == 0 && v[3..].iter().all(|&x| x == 0),
                        "raw descriptor",
                    )?
                }
            }
            jobs.push(j);
            chunk_bytes += orig;
            total_out = total_out.checked_add(orig).ok_or("output cap")?;
            if jobs.len() - chunk_start == CHUNK {
                segments.push(Segment::Frames {
                    start: chunk_start,
                    end: jobs.len(),
                    bytes: chunk_bytes,
                });
                chunk_start = jobs.len();
                chunk_bytes = 0;
            }
        }
        if jobs.len() > chunk_start {
            segments.push(Segment::Frames {
                start: chunk_start,
                end: jobs.len(),
                bytes: chunk_bytes,
            });
        }
        segments.push(Segment::Copy(b"RSCC"));
        total_out = total_out.checked_add(4).ok_or("output cap")?;
        need(total_out <= 2usize << 30, "output cap")?;
    }
    need(c == lens, "unused lanes")?;

    let mut out = vec![0u8; total_out];
    let mut work: Vec<(usize, usize, &mut [u8])> = Vec::with_capacity(jobs.len().div_ceil(CHUNK));
    {
        let mut rest = out.as_mut_slice();
        for seg in segments {
            match seg {
                Segment::Copy(src) => {
                    let (dst, r) = rest.split_at_mut(src.len());
                    dst.copy_from_slice(src);
                    rest = r;
                }
                Segment::Frames { start, end, bytes } => {
                    let (dst, r) = rest.split_at_mut(bytes);
                    work.push((start, end, dst));
                    rest = r;
                }
            }
        }
    }

    if workers == 1 || work.len() <= 1 {
        let mut sc = ZpScratch::new();
        for (start, end, dst) in work {
            let mut off = 0usize;
            for &j in &jobs[start..end] {
                sc.restore_into(j, &mut dst[off..off + j.orig])?;
                off += j.orig;
            }
        }
    } else {
        let queue = Mutex::new(work.into_iter());
        let jobs_ref = &jobs;
        std::thread::scope(|scope| -> R<()> {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let q = &queue;
                handles.push(scope.spawn(move || -> R<()> {
                    let mut sc = ZpScratch::new();
                    loop {
                        let next = q.lock().unwrap().next();
                        let Some((start, end, dst)) = next else { break };
                        let mut off = 0usize;
                        for &j in &jobs_ref[start..end] {
                            sc.restore_into(j, &mut dst[off..off + j.orig])?;
                            off += j.orig;
                        }
                    }
                    Ok(())
                }));
            }
            for h in handles {
                h.join().map_err(|_| "worker")??;
            }
            Ok(())
        })?;
    }
    Ok(out)
}

fn pksc_merge_from_checked(
    mut f: impl std::io::Read + std::io::Seek,
    size: u64,
    scene: &[u8],
    out: &Path,
    expected_sha: Option<&str>,
) -> Result<(), String> {
    use std::collections::HashMap;
    use std::io::{BufWriter, Read, SeekFrom};
    fn u32r(r: &mut impl Read) -> Result<u32, String> {
        let mut b = [0; 4];
        r.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(u32::from_le_bytes(b))
    }
    fn u64r(r: &mut impl Read) -> Result<u64, String> {
        let mut b = [0; 8];
        r.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(u64::from_le_bytes(b))
    }
    fn write_and_hash(
        w: &mut impl Write,
        h: &mut Option<crate::sha::Sha>,
        b: &[u8],
    ) -> Result<(), String> {
        if let Some(sha) = h.as_mut() {
            sha.update(b)?;
        }
        w.write_all(b).map_err(|e| e.to_string())
    }
    fn copy(
        r: &mut impl Read,
        w: &mut impl Write,
        h: &mut Option<crate::sha::Sha>,
        mut n: u64,
        b: &mut [u8],
    ) -> Result<(), String> {
        while n != 0 {
            let k = n.min(b.len() as u64) as usize;
            r.read_exact(&mut b[..k]).map_err(|e| e.to_string())?;
            write_and_hash(w, h, &b[..k])?;
            n -= k as u64;
        }
        Ok(())
    }
    #[derive(Clone, Copy)]
    struct Event {
        p: u64,
        n: u64,
        q: Option<u64>,
        removed: u64,
        so: usize,
    }
    enum Ref {
        Base(Vec<u8>),
        Scene(usize),
    }
    let mut magic = [0; 8];
    f.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != b"PKSC1\0\0\0" {
        return Err("PKSC magic".into());
    }
    let total = u64r(&mut f)?;
    let nr = u32r(&mut f)? as usize;
    let ns = u32r(&mut f)? as usize;
    if total > 2u64 << 30 || nr > 1_000_000 || ns > 1_000_000 {
        return Err("PKSC bound".into());
    }
    let header = 24 + 24 * nr as u64 + 16 * ns as u64;
    if header > size {
        return Err("PKSC header size".into());
    }
    let mut events = Vec::with_capacity(nr + ns);
    for _ in 0..nr {
        let p = u64r(&mut f)?;
        let q = u64r(&mut f)?;
        let n = u64r(&mut f)?;
        events.push(Event {
            p,
            n,
            q: Some(q),
            removed: 0,
            so: 0,
        });
    }
    for _ in 0..ns {
        let p = u64r(&mut f)?;
        let n = u64r(&mut f)?;
        events.push(Event {
            p,
            n,
            q: None,
            removed: 0,
            so: 0,
        });
    }
    events.sort_unstable_by_key(|e| e.p);
    let (mut removed, mut prev, mut so) = (0u64, 0u64, 0usize);
    for e in &mut events {
        if e.n == 0 || e.p < prev || e.p > total || e.n > total - e.p {
            return Err("PKSC event bounds".into());
        }
        if let Some(q) = e.q {
            if e.n < 128 || q > e.p || e.n > e.p - q {
                return Err("PKSC ref bounds".into());
            }
        }
        e.removed = removed;
        e.so = so;
        removed += e.n;
        if e.q.is_none() {
            so = so.checked_add(e.n as usize).ok_or("PKSC scene size")?;
        }
        prev = e.p + e.n;
    }
    if size != header + total - removed || scene.len() != so {
        return Err("PKSC lane length".into());
    }
    let mut refs = HashMap::<(u64, u64), Ref>::with_capacity(nr);
    let mut used = 0usize;
    for e in &events {
        let Some(q) = e.q else { continue };
        let key = (q, e.n);
        if refs.contains_key(&key) {
            continue;
        }
        let len = e.n as usize;
        used = used.checked_add(len).ok_or("PKSC cache overflow")?;
        if used > 128 << 20 {
            return Err("PKSC cache cap".into());
        }
        let i = events.partition_point(|x| x.p <= q);
        let src = if i > 0 && q < events[i - 1].p + events[i - 1].n {
            let a = events[i - 1];
            if a.q.is_some() || e.n > a.p + a.n - q {
                return Err("PKSC ref chain".into());
            }
            let off = a.so + (q - a.p) as usize;
            if off.checked_add(len).is_none_or(|p| p > scene.len()) {
                return Err("PKSC scene ref bounds".into());
            }
            Ref::Scene(off)
        } else {
            let rem = if i == 0 {
                0
            } else {
                events[i - 1].removed + events[i - 1].n
            };
            let next = events.get(i).map_or(total, |a| a.p);
            if q > next || e.n > next - q || q < rem {
                return Err("PKSC ref overlaps".into());
            }
            f.seek(SeekFrom::Start(header + q - rem))
                .map_err(|e| e.to_string())?;
            let mut b = vec![0; len];
            f.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ref::Base(b)
        };
        refs.insert(key, src);
    }
    f.seek(SeekFrom::Start(header)).map_err(|e| e.to_string())?;
    struct Guard<'a> {
        p: &'a Path,
        keep: bool,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            if !self.keep {
                let _ = fs::remove_file(self.p);
            }
        }
    }
    let output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .map_err(|e| e.to_string())?;
    let mut guard = Guard {
        p: out,
        keep: false,
    };
    let mut w = BufWriter::with_capacity(4 << 20, output);
    let mut buf = vec![0; 1 << 20];
    let mut p = 0u64;
    if let Some(exp) = expected_sha {
        // Overlap BCrypt SHA-256 hashing on a dedicated thread with sequential disk writes.
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
        let mut hbuf = Vec::with_capacity(4 << 20);
        let flush_hash =
            |hb: &mut Vec<u8>, tx: &std::sync::mpsc::SyncSender<Vec<u8>>| -> Result<(), String> {
                if !hb.is_empty() {
                    let chunk = std::mem::replace(hb, Vec::with_capacity(4 << 20));
                    tx.send(chunk)
                        .map_err(|_| "sha worker closed".to_string())?;
                }
                Ok(())
            };
        let hash_handle = std::thread::spawn(move || -> Result<String, String> {
            let mut sha = crate::sha::Sha::new()?;
            for chunk in rx {
                sha.update(&chunk)?;
            }
            sha.finish()
        });
        let write_res = (|| -> Result<(), String> {
            let mut push_chunk = |bytes: &[u8]| -> Result<(), String> {
                if hbuf.len() + bytes.len() > 4 << 20 {
                    flush_hash(&mut hbuf, &tx)?;
                }
                if bytes.len() >= 4 << 20 {
                    tx.send(bytes.to_vec())
                        .map_err(|_| "sha worker closed".to_string())?;
                } else {
                    hbuf.extend_from_slice(bytes);
                }
                w.write_all(bytes).map_err(|e| e.to_string())
            };
            for e in events {
                let mut rem = e.p - p;
                while rem != 0 {
                    let k = rem.min(buf.len() as u64) as usize;
                    f.read_exact(&mut buf[..k]).map_err(|e| e.to_string())?;
                    push_chunk(&buf[..k])?;
                    rem -= k as u64;
                }
                let n = e.n as usize;
                let bytes = if let Some(q) = e.q {
                    match refs.get(&(q, e.n)).ok_or("PKSC cache missing")? {
                        Ref::Base(b) => b.as_slice(),
                        Ref::Scene(a) => &scene[*a..*a + n],
                    }
                } else {
                    &scene[e.so..e.so + n]
                };
                push_chunk(bytes)?;
                p = e.p + e.n;
            }
            let mut rem = total - p;
            while rem != 0 {
                let k = rem.min(buf.len() as u64) as usize;
                f.read_exact(&mut buf[..k]).map_err(|e| e.to_string())?;
                push_chunk(&buf[..k])?;
                rem -= k as u64;
            }
            let mut extra = [0u8; 1];
            if f.read(&mut extra).map_err(|e| e.to_string())? != 0 {
                return Err("PKSC trailing".into());
            }
            flush_hash(&mut hbuf, &tx)?;
            w.flush().map_err(|e| e.to_string())?;
            drop(w);
            Ok(())
        })();
        drop(tx);
        let actual = hash_handle
            .join()
            .map_err(|_| "sha worker panic".to_string())??;
        write_res?;
        if actual != exp {
            return Err("bundle original PCK SHA mismatch".into());
        }
    } else {
        let mut none_sha = None;
        for e in events {
            copy(&mut f, &mut w, &mut none_sha, e.p - p, &mut buf)?;
            let n = e.n as usize;
            let bytes = if let Some(q) = e.q {
                match refs.get(&(q, e.n)).ok_or("PKSC cache missing")? {
                    Ref::Base(b) => b.as_slice(),
                    Ref::Scene(a) => &scene[*a..*a + n],
                }
            } else {
                &scene[e.so..e.so + n]
            };
            write_and_hash(&mut w, &mut none_sha, bytes)?;
            p = e.p + e.n;
        }
        copy(&mut f, &mut w, &mut none_sha, total - p, &mut buf)?;
        let mut extra = [0u8; 1];
        if f.read(&mut extra).map_err(|e| e.to_string())? != 0 {
            return Err("PKSC trailing".into());
        }
        w.flush().map_err(|e| e.to_string())?;
        drop(w);
    }
    guard.keep = true;
    Ok(())
}

pub(crate) fn decode_pck_captured(data: [Vec<u8>; 10], out: &Path) -> Result<(), String> {
    let [base, head, l0, l1, l2, l3, l4, l5, l6, l7] = data;
    if head.len() != 68 || head[..4] != *b"ZP2\0" {
        return Err("captured head".into());
    }
    let mut lanes = [l0, l1, l2, l3, l4, l5, l6, l7];
    let mut lens = [0usize; 8];
    for i in 0..8 {
        lens[i] = le(&head, 4 + 8 * i, 8).map_err(str::to_string)?;
    }
    let numeric = std::mem::take(&mut lanes[3]);
    lanes[3] = numeric_scene::decode(&numeric).map_err(str::to_string)?;
    drop(numeric);
    if (0..8).any(|i| lanes[i].len() != lens[i]) {
        return Err("captured lane size".into());
    }
    let scene = zp2_decode_lanes_workers(std::array::from_fn(|i| lanes[i].as_slice()), lens, None)
        .map_err(str::to_string)?;
    drop(lanes);
    pksc_merge_from_checked(
        std::io::Cursor::new(base.as_slice()),
        base.len() as u64,
        &scene,
        out,
        None,
    )
}

#[allow(dead_code)]
pub(crate) fn decode_pck_captured_shards(
    data: [Vec<u8>; 10],
    numeric_shards: Vec<Vec<u8>>,
    out: &Path,
) -> Result<(), String> {
    decode_pck_captured_shards_checked(data, numeric_shards, out, None, None)
}

pub(crate) fn decode_pck_captured_shards_checked(
    data: [Vec<u8>; 10],
    numeric_shards: Vec<Vec<u8>>,
    out: &Path,
    workers: Option<usize>,
    expected_sha: Option<&str>,
) -> Result<(), String> {
    let [base, head, l0, l1, l2, l3, l4, l5, l6, l7] = data;
    need(l3.is_empty(), "shard lane must be empty").map_err(str::to_string)?;
    if head.len() != 68 || head[..4] != *b"ZP2\0" {
        return Err("captured head".into());
    }
    let mut lanes = [l0, l1, l2, l3, l4, l5, l6, l7];
    let mut lens = [0usize; 8];
    for i in 0..8 {
        lens[i] = le(&head, 4 + 8 * i, 8).map_err(str::to_string)?;
    }
    let t = Instant::now();
    lanes[3] = numeric_scene::decode_scattered(&numeric_shards).map_err(str::to_string)?;
    drop(numeric_shards);
    let num = t.elapsed().as_secs_f64();
    if (0..8).any(|i| lanes[i].len() != lens[i]) {
        return Err("captured lane size".into());
    }
    let t = Instant::now();
    let scene =
        zp2_decode_lanes_workers(std::array::from_fn(|i| lanes[i].as_slice()), lens, workers)
            .map_err(str::to_string)?;
    drop(lanes);
    let sc = t.elapsed().as_secs_f64();
    let t = Instant::now();
    pksc_merge_from_checked(
        std::io::Cursor::new(base.as_slice()),
        base.len() as u64,
        &scene,
        out,
        expected_sha,
    )?;
    eprintln!(
        "T10 component stages numeric={num:.6}s scene={sc:.6}s merge_sha={:.6}s",
        t.elapsed().as_secs_f64()
    );
    Ok(())
}
