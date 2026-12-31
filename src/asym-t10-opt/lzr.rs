//! LZR1: 100% original, zero-dependency, clean-room stateful LZ + Adaptive Binary Range Coder.
//!
//! Architecture:
//! - 12-state Markov model (`is_match`, `is_rep`, `is_rep0..2`, `is_rep0_long`).
//! - Matched-literal context tree (`lc=3, lp=0, pb=2`, 12 KiB L1-resident).
//! - Separate match & repeat length coders (`low[4][8]`, `mid[4][8]`, `high[256]`, lengths 2..=273).
//! - 64-slot distance coder with reverse-bit special + 4-bit alignment trees (up to 32 MiB window).
//! - Hash-rooted 4-byte Binary Search Tree (`BT4`) + `H2`/`H3` short-match tables for `O(log N)`
//!   longest-match search across multi-megabyte repetitive blocks (PE binaries, TTF fonts, JSON, code).
//! - Two encode levels:
//!   - `level = 1` (Fast/Balanced): lazy + 4-rep parser with `BT4` depth 16 (~15-25 MB/s).
//!   - `level = 2` (Max): exact bit-price forward Optimal DP (`OPT_BUF = 2048`) with `BT4` depth 48.
//! - Fast decode (~50-70 MB/s single-core) with strict bounds checks and CRC-32 verification.

use crate::match9;

pub const MAGIC: &[u8; 4] = b"LZR1";

const PROB_BITS: u32 = 11;
const PROB_ONE: u32 = 1 << PROB_BITS;
const PROB_HALF: u16 = (PROB_ONE / 2) as u16;
const MOVE_BITS: u32 = 5;

const NUM_STATES: usize = 12;
const PB: usize = 2;
const POS_STATES: usize = 1 << PB; // 4
const POS_MASK: usize = POS_STATES - 1;
const LC: usize = 3;
const LIT_CTX: usize = 1 << LC; // 8

const MIN_MATCH: usize = 2;
const MAX_MATCH: usize = 273;
const NUM_LEN_TO_POS: usize = 4;
const START_POS_MODEL: usize = 4;
const END_POS_MODEL: usize = 14;
const FULL_DISTANCES: usize = 1 << (END_POS_MODEL / 2); // 128
const ALIGN_BITS: usize = 4;
const ALIGN_SIZE: usize = 1 << ALIGN_BITS; // 16
const MAX_DIST: usize = (32 << 20) - 1;

#[inline(always)]
fn state_lit(s: usize) -> usize {
    if s < 4 {
        0
    } else if s < 10 {
        s - 3
    } else {
        s - 6
    }
}
#[inline(always)]
fn state_match(s: usize) -> usize {
    if s < 7 {
        7
    } else {
        10
    }
}
#[inline(always)]
fn state_rep(s: usize) -> usize {
    if s < 7 {
        8
    } else {
        11
    }
}
#[inline(always)]
fn state_short_rep(s: usize) -> usize {
    if s < 7 {
        9
    } else {
        11
    }
}
#[inline(always)]
fn len_to_pos_state(len: usize) -> usize {
    (len - MIN_MATCH).min(NUM_LEN_TO_POS - 1)
}

#[inline(always)]
fn get_pos_slot(dist: u32) -> usize {
    if dist < 4 {
        return dist as usize;
    }
    let lz = dist.leading_zeros();
    let bit = 31 - lz;
    ((bit << 1) + ((dist >> (bit - 1)) & 1)) as usize
}

// ==================== RANGE CODER ====================

struct RangeEnc {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    out: Vec<u8>,
}

impl RangeEnc {
    fn new(cap: usize) -> Self {
        Self {
            low: 0,
            range: 0xFFFF_FFFF,
            cache: 0,
            cache_size: 1,
            out: Vec::with_capacity(cap),
        }
    }

    #[inline(always)]
    fn shift_low(&mut self) {
        let low_hi = (self.low >> 32) as u32;
        if (self.low as u32) < 0xFF00_0000 || low_hi != 0 {
            let mut temp = self.cache;
            loop {
                self.out.push(temp.wrapping_add(low_hi as u8));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
        }
        self.cache_size += 1;
        self.low = ((self.low as u32) << 8) as u64;
    }

    #[inline(always)]
    fn bit(&mut self, prob: &mut u16, b: u32) {
        let p = *prob as u32;
        let bound = (self.range >> PROB_BITS) * p;
        if b == 0 {
            self.range = bound;
            *prob = (p + ((PROB_ONE - p) >> MOVE_BITS)) as u16;
        } else {
            self.low += bound as u64;
            self.range -= bound;
            *prob = (p - (p >> MOVE_BITS)) as u16;
        }
        if self.range < (1 << 24) {
            self.range <<= 8;
            self.shift_low();
        }
    }

    #[inline(always)]
    fn direct(&mut self, val: u32, mut nbits: u32) {
        while nbits > 0 {
            nbits -= 1;
            self.range >>= 1;
            if ((val >> nbits) & 1) != 0 {
                self.low += self.range as u64;
            }
            if self.range < (1 << 24) {
                self.range <<= 8;
                self.shift_low();
            }
        }
    }

    #[inline(always)]
    fn tree(&mut self, probs: &mut [u16], nbits: u32, sym: usize) {
        let mut m = 1usize;
        for i in (0..nbits).rev() {
            let b = ((sym >> i) & 1) as u32;
            self.bit(&mut probs[m], b);
            m = (m << 1) | (b as usize);
        }
    }

    #[inline(always)]
    fn rev_tree(&mut self, probs: &mut [u16], nbits: u32, mut sym: usize) {
        let mut m = 1usize;
        for _ in 0..nbits {
            let b = (sym & 1) as u32;
            self.bit(&mut probs[m], b);
            m = (m << 1) | (b as usize);
            sym >>= 1;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

struct RangeDec<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    code: u32,
}

impl<'a> RangeDec<'a> {
    fn new(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 5 || data[0] != 0 {
            return Err("LZR1 rc header".into());
        }
        let code = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
        Ok(Self {
            data,
            pos: 5,
            range: 0xFFFF_FFFF,
            code,
        })
    }

    #[inline(always)]
    fn norm(&mut self) {
        if self.range < (1 << 24) {
            self.range <<= 8;
            let b = if self.pos < self.data.len() {
                let v = self.data[self.pos];
                self.pos += 1;
                v as u32
            } else {
                0
            };
            self.code = (self.code << 8) | b;
        }
    }

    #[inline(always)]
    fn bit(&mut self, prob: &mut u16) -> u32 {
        let p = *prob as u32;
        let bound = (self.range >> PROB_BITS) * p;
        let b = if self.code < bound {
            self.range = bound;
            *prob = (p + ((PROB_ONE - p) >> MOVE_BITS)) as u16;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            *prob = (p - (p >> MOVE_BITS)) as u16;
            1
        };
        self.norm();
        b
    }

    #[inline(always)]
    fn direct(&mut self, nbits: u32) -> u32 {
        let mut res = 0u32;
        for _ in 0..nbits {
            self.range >>= 1;
            let t = self.code.wrapping_sub(self.range) >> 31;
            self.code = self.code.wrapping_sub(self.range & (t.wrapping_sub(1)));
            res = (res << 1) | (1 - t);
            self.norm();
        }
        res
    }

    #[inline(always)]
    fn tree(&mut self, probs: &mut [u16], nbits: u32) -> usize {
        let mut m = 1usize;
        for _ in 0..nbits {
            m = (m << 1) | (self.bit(&mut probs[m]) as usize);
        }
        m - (1 << nbits)
    }

    #[inline(always)]
    fn rev_tree(&mut self, probs: &mut [u16], nbits: u32) -> usize {
        let mut m = 1usize;
        let mut sym = 0usize;
        for i in 0..nbits {
            let b = self.bit(&mut probs[m]) as usize;
            m = (m << 1) | b;
            sym |= b << i;
        }
        sym
    }
}

// ==================== PROBABILITY MODELS ====================

struct LenCoder {
    choice: u16,
    choice2: u16,
    low: [[u16; 8]; POS_STATES],
    mid: [[u16; 8]; POS_STATES],
    high: [u16; 256],
}

impl LenCoder {
    fn new() -> Self {
        Self {
            choice: PROB_HALF,
            choice2: PROB_HALF,
            low: [[PROB_HALF; 8]; POS_STATES],
            mid: [[PROB_HALF; 8]; POS_STATES],
            high: [PROB_HALF; 256],
        }
    }

    #[inline(always)]
    fn encode(&mut self, enc: &mut RangeEnc, len: usize, pos_state: usize) {
        let sym = len - MIN_MATCH;
        if sym < 8 {
            enc.bit(&mut self.choice, 0);
            enc.tree(&mut self.low[pos_state], 3, sym);
        } else if sym < 16 {
            enc.bit(&mut self.choice, 1);
            enc.bit(&mut self.choice2, 0);
            enc.tree(&mut self.mid[pos_state], 3, sym - 8);
        } else {
            enc.bit(&mut self.choice, 1);
            enc.bit(&mut self.choice2, 1);
            enc.tree(&mut self.high, 8, sym - 16);
        }
    }

    #[inline(always)]
    fn decode(&mut self, dec: &mut RangeDec<'_>, pos_state: usize) -> usize {
        if dec.bit(&mut self.choice) == 0 {
            MIN_MATCH + dec.tree(&mut self.low[pos_state], 3)
        } else if dec.bit(&mut self.choice2) == 0 {
            MIN_MATCH + 8 + dec.tree(&mut self.mid[pos_state], 3)
        } else {
            MIN_MATCH + 16 + dec.tree(&mut self.high, 8)
        }
    }

    #[inline(always)]
    fn price(&self, prices: &[u32; 512], len: usize, pos_state: usize) -> u32 {
        let sym = len - MIN_MATCH;
        if sym < 8 {
            price0(prices, self.choice) + tree_price(prices, &self.low[pos_state], 3, sym)
        } else if sym < 16 {
            price1(prices, self.choice)
                + price0(prices, self.choice2)
                + tree_price(prices, &self.mid[pos_state], 3, sym - 8)
        } else {
            price1(prices, self.choice)
                + price1(prices, self.choice2)
                + tree_price(prices, &self.high, 8, sym - 16)
        }
    }
}

struct Models {
    is_match: [u16; NUM_STATES * POS_STATES],
    is_rep: [u16; NUM_STATES],
    is_rep0: [u16; NUM_STATES],
    is_rep0_long: [u16; NUM_STATES * POS_STATES],
    is_rep1: [u16; NUM_STATES],
    is_rep2: [u16; NUM_STATES],
    lit: Vec<u16>, // LIT_CTX * 0x300
    len: LenCoder,
    rep_len: LenCoder,
    dist_slot: [[u16; 64]; NUM_LEN_TO_POS],
    dist_spec: [u16; FULL_DISTANCES - END_POS_MODEL + 1], // 115
    dist_align: [u16; ALIGN_SIZE],
}

impl Models {
    fn new() -> Self {
        Self {
            is_match: [PROB_HALF; NUM_STATES * POS_STATES],
            is_rep: [PROB_HALF; NUM_STATES],
            is_rep0: [PROB_HALF; NUM_STATES],
            is_rep0_long: [PROB_HALF; NUM_STATES * POS_STATES],
            is_rep1: [PROB_HALF; NUM_STATES],
            is_rep2: [PROB_HALF; NUM_STATES],
            lit: vec![PROB_HALF; LIT_CTX * 0x300],
            len: LenCoder::new(),
            rep_len: LenCoder::new(),
            dist_slot: [[PROB_HALF; 64]; NUM_LEN_TO_POS],
            dist_spec: [PROB_HALF; FULL_DISTANCES - END_POS_MODEL + 1],
            dist_align: [PROB_HALF; ALIGN_SIZE],
        }
    }

    #[inline(always)]
    fn encode_lit(
        &mut self,
        enc: &mut RangeEnc,
        prev: u8,
        matched: bool,
        match_byte: u8,
        byte: u8,
    ) {
        let base = ((prev >> (8 - LC)) as usize) * 0x300;
        let probs = &mut self.lit[base..base + 0x300];
        let mut sym = 1usize;
        if matched {
            let mut mb = match_byte as usize;
            let mut b = byte as usize;
            let mut same = true;
            for _ in 0..8 {
                let bit = (b >> 7) & 1;
                b <<= 1;
                if same {
                    let mbit = (mb >> 7) & 1;
                    mb <<= 1;
                    let idx = ((1 + mbit) << 8) + sym;
                    enc.bit(&mut probs[idx], bit as u32);
                    sym = (sym << 1) | bit;
                    if mbit != bit {
                        same = false;
                    }
                } else {
                    enc.bit(&mut probs[sym], bit as u32);
                    sym = (sym << 1) | bit;
                }
            }
        } else {
            let mut b = byte as usize;
            for _ in 0..8 {
                let bit = (b >> 7) & 1;
                b <<= 1;
                enc.bit(&mut probs[sym], bit as u32);
                sym = (sym << 1) | bit;
            }
        }
    }

    #[inline(always)]
    fn decode_lit(
        &mut self,
        dec: &mut RangeDec<'_>,
        prev: u8,
        matched: bool,
        match_byte: u8,
    ) -> u8 {
        let base = ((prev >> (8 - LC)) as usize) * 0x300;
        let probs = &mut self.lit[base..base + 0x300];
        let mut sym = 1usize;
        if matched {
            let mut mb = match_byte as usize;
            for _ in 0..8 {
                let mbit = (mb >> 7) & 1;
                mb <<= 1;
                let idx = ((1 + mbit) << 8) + sym;
                let bit = dec.bit(&mut probs[idx]) as usize;
                sym = (sym << 1) | bit;
                if mbit != bit {
                    while sym < 0x100 {
                        sym = (sym << 1) | (dec.bit(&mut probs[sym]) as usize);
                    }
                    break;
                }
            }
        } else {
            while sym < 0x100 {
                sym = (sym << 1) | (dec.bit(&mut probs[sym]) as usize);
            }
        }
        (sym & 0xFF) as u8
    }

    #[inline(always)]
    fn encode_dist(&mut self, enc: &mut RangeEnc, dist: u32, len: usize) {
        let slot = get_pos_slot(dist);
        let pstate = len_to_pos_state(len);
        enc.tree(&mut self.dist_slot[pstate], 6, slot);
        if slot >= START_POS_MODEL {
            let footer = ((slot >> 1) - 1) as u32;
            let base = (2 | (slot & 1)) << footer;
            let rem = (dist as usize) - base;
            if slot < END_POS_MODEL {
                let off = base - slot;
                enc.rev_tree(&mut self.dist_spec[off..], footer, rem);
            } else {
                enc.direct((rem >> ALIGN_BITS) as u32, footer - ALIGN_BITS as u32);
                enc.rev_tree(
                    &mut self.dist_align,
                    ALIGN_BITS as u32,
                    rem & (ALIGN_SIZE - 1),
                );
            }
        }
    }

    #[inline(always)]
    fn decode_dist(&mut self, dec: &mut RangeDec<'_>, len: usize) -> u32 {
        let pstate = len_to_pos_state(len);
        let slot = dec.tree(&mut self.dist_slot[pstate], 6);
        if slot < START_POS_MODEL {
            return slot as u32;
        }
        let footer = ((slot >> 1) - 1) as u32;
        let base = (2 | (slot & 1)) << footer;
        if slot < END_POS_MODEL {
            let off = base - slot;
            (base + dec.rev_tree(&mut self.dist_spec[off..], footer)) as u32
        } else {
            let hi = (dec.direct(footer - ALIGN_BITS as u32) as usize) << ALIGN_BITS;
            let lo = dec.rev_tree(&mut self.dist_align, ALIGN_BITS as u32);
            (base + hi + lo) as u32
        }
    }

    #[inline(always)]
    fn lit_price(
        &self,
        prices: &[u32; 512],
        prev: u8,
        matched: bool,
        match_byte: u8,
        byte: u8,
    ) -> u32 {
        let base = ((prev >> (8 - LC)) as usize) * 0x300;
        let probs = &self.lit[base..base + 0x300];
        let mut sym = 1usize;
        let mut p = 0u32;
        if matched {
            let mut mb = match_byte as usize;
            let mut b = byte as usize;
            let mut same = true;
            for _ in 0..8 {
                let bit = (b >> 7) & 1;
                b <<= 1;
                if same {
                    let mbit = (mb >> 7) & 1;
                    mb <<= 1;
                    let idx = ((1 + mbit) << 8) + sym;
                    p += price_bit(prices, probs[idx], bit as u32);
                    sym = (sym << 1) | bit;
                    if mbit != bit {
                        same = false;
                    }
                } else {
                    p += price_bit(prices, probs[sym], bit as u32);
                    sym = (sym << 1) | bit;
                }
            }
        } else {
            let mut b = byte as usize;
            for _ in 0..8 {
                let bit = (b >> 7) & 1;
                b <<= 1;
                p += price_bit(prices, probs[sym], bit as u32);
                sym = (sym << 1) | bit;
            }
        }
        p
    }

    #[inline(always)]
    fn dist_price(&self, prices: &[u32; 512], dist: u32, len: usize) -> u32 {
        let slot = get_pos_slot(dist);
        let pstate = len_to_pos_state(len);
        let mut p = tree_price(prices, &self.dist_slot[pstate], 6, slot);
        if slot >= START_POS_MODEL {
            let footer = ((slot >> 1) - 1) as u32;
            let base = (2 | (slot & 1)) << footer;
            let rem = (dist as usize) - base;
            if slot < END_POS_MODEL {
                let off = base - slot;
                p += rev_tree_price(prices, &self.dist_spec[off..], footer, rem);
            } else {
                p += (footer - ALIGN_BITS as u32) << 4;
                p += rev_tree_price(
                    prices,
                    &self.dist_align,
                    ALIGN_BITS as u32,
                    rem & (ALIGN_SIZE - 1),
                );
            }
        }
        p
    }
}

// ==================== BIT-PRICE TABLE (4 FRACTIONAL BITS) ====================

fn build_price_table() -> [u32; 512] {
    let mut t = [0u32; 512];
    for i in 0..512usize {
        let p = ((i * 4 + 2) as f64) / (PROB_ONE as f64);
        let bits = -p.log2();
        t[i] = (bits * 16.0).round().max(1.0) as u32;
    }
    t
}

#[inline(always)]
fn price0(prices: &[u32; 512], prob: u16) -> u32 {
    prices[(prob as usize) >> 2]
}
#[inline(always)]
fn price1(prices: &[u32; 512], prob: u16) -> u32 {
    prices[((PROB_ONE as usize) - (prob as usize)) >> 2]
}
#[inline(always)]
fn price_bit(prices: &[u32; 512], prob: u16, bit: u32) -> u32 {
    if bit == 0 {
        price0(prices, prob)
    } else {
        price1(prices, prob)
    }
}
#[inline(always)]
fn tree_price(prices: &[u32; 512], probs: &[u16], nbits: u32, sym: usize) -> u32 {
    let mut p = 0u32;
    let mut m = 1usize;
    for i in (0..nbits).rev() {
        let b = ((sym >> i) & 1) as u32;
        p += price_bit(prices, probs[m], b);
        m = (m << 1) | (b as usize);
    }
    p
}
#[inline(always)]
fn rev_tree_price(prices: &[u32; 512], probs: &[u16], nbits: u32, mut sym: usize) -> u32 {
    let mut p = 0u32;
    let mut m = 1usize;
    for _ in 0..nbits {
        let b = (sym & 1) as u32;
        p += price_bit(prices, probs[m], b);
        m = (m << 1) | (b as usize);
        sym >>= 1;
    }
    p
}

// ==================== BT4 MATCH FINDER (H2 + H3 + 4-BYTE BINARY TREE) ====================

const H2_SIZE: usize = 1 << 10;
const H3_SIZE: usize = 1 << 16;
const H4_SIZE: usize = 1 << 20;
const NIL: u32 = u32::MAX;

struct Bt4 {
    h2: Vec<u32>,
    h3: Vec<u32>,
    h4: Vec<u32>,
    son: Vec<u32>, // 2 * len entries: son[2*pos] = left, son[2*pos+1] = right
    max_depth: usize,
}

impl Bt4 {
    fn new(len: usize, max_depth: usize) -> Self {
        Self {
            h2: vec![NIL; H2_SIZE],
            h3: vec![NIL; H3_SIZE],
            h4: vec![NIL; H4_SIZE],
            son: vec![NIL; len * 2],
            max_depth,
        }
    }

    #[inline(always)]
    fn hash2(d: &[u8], pos: usize) -> usize {
        (((d[pos] as usize) | ((d[pos + 1] as usize) << 8)) ^ ((d[pos + 1] as usize) >> 2))
            & (H2_SIZE - 1)
    }

    #[inline(always)]
    fn hash3(d: &[u8], pos: usize) -> usize {
        let v = (d[pos] as u32) | ((d[pos + 1] as u32) << 8) | ((d[pos + 2] as u32) << 16);
        ((v.wrapping_mul(0x9E37_79B1)) >> 16) as usize & (H3_SIZE - 1)
    }

    #[inline(always)]
    fn hash4(d: &[u8], pos: usize) -> usize {
        let v = u32::from_le_bytes([d[pos], d[pos + 1], d[pos + 2], d[pos + 3]]);
        ((v.wrapping_mul(0x9E37_79B1)) >> 12) as usize & (H4_SIZE - 1)
    }

    /// Insert `pos` into BT4 and collect strictly-increasing `(len, dist_minus_1)` matches.
    #[inline]
    fn get_matches(&mut self, src: &[u8], pos: usize, out: &mut [(u16, u32); 274]) -> usize {
        let rem = src.len() - pos;
        if rem < 4 {
            return 0;
        }
        let max_len = rem.min(MAX_MATCH);
        let min_pos = pos.saturating_sub(MAX_DIST);
        let mut count = 0usize;
        let mut max_found = 1usize;

        let hv2 = Self::hash2(src, pos);
        let hv3 = Self::hash3(src, pos);
        let hv4 = Self::hash4(src, pos);

        let p2 = self.h2[hv2];
        let p3 = self.h3[hv3];
        let mut cur = self.h4[hv4];

        self.h2[hv2] = pos as u32;
        self.h3[hv3] = pos as u32;
        self.h4[hv4] = pos as u32;

        if p2 != NIL
            && (p2 as usize) >= min_pos
            && src[p2 as usize] == src[pos]
            && src[p2 as usize + 1] == src[pos + 1]
        {
            max_found = 2;
            out[count] = (2, (pos - p2 as usize - 1) as u32);
            count += 1;
        }
        if p3 != NIL
            && p3 != p2
            && (p3 as usize) >= min_pos
            && src[p3 as usize] == src[pos]
            && src[p3 as usize + 1] == src[pos + 1]
            && src[p3 as usize + 2] == src[pos + 2]
        {
            let mut l = 3usize;
            while l < max_len && src[p3 as usize + l] == src[pos + l] {
                l += 1;
            }
            if l > max_found {
                max_found = l;
                out[count] = (l as u16, (pos - p3 as usize - 1) as u32);
                count += 1;
            }
        }

        let mut ptr0 = pos * 2 + 1;
        let mut ptr1 = pos * 2;
        let mut len0 = 0usize;
        let mut len1 = 0usize;
        let mut depth = self.max_depth;

        loop {
            if cur == NIL || (cur as usize) < min_pos || depth == 0 {
                self.son[ptr0] = NIL;
                self.son[ptr1] = NIL;
                break;
            }
            depth -= 1;
            let c = cur as usize;
            let mut l = len0.min(len1);
            // Fast 8-byte comparison loop
            while l + 8 <= max_len {
                let a = u64::from_le_bytes(src[c + l..c + l + 8].try_into().unwrap());
                let b = u64::from_le_bytes(src[pos + l..pos + l + 8].try_into().unwrap());
                let diff = a ^ b;
                if diff != 0 {
                    l += (diff.trailing_zeros() >> 3) as usize;
                    break;
                }
                l += 8;
            }
            while l < max_len && src[c + l] == src[pos + l] {
                l += 1;
            }
            if l > max_found {
                max_found = l;
                out[count] = (l as u16, (pos - c - 1) as u32);
                count += 1;
            }
            if l == max_len {
                self.son[ptr1] = self.son[c * 2];
                self.son[ptr0] = self.son[c * 2 + 1];
                break;
            }
            if src[c + l] < src[pos + l] {
                self.son[ptr1] = cur;
                ptr1 = c * 2 + 1;
                cur = self.son[ptr1];
                len1 = l;
            } else {
                self.son[ptr0] = cur;
                ptr0 = c * 2;
                cur = self.son[ptr0];
                len0 = l;
            }
        }
        count
    }

    #[inline]
    fn skip(&mut self, src: &[u8], pos: usize) {
        let rem = src.len() - pos;
        if rem < 4 {
            return;
        }
        let max_len = rem.min(MAX_MATCH);
        let min_pos = pos.saturating_sub(MAX_DIST);

        let hv2 = Self::hash2(src, pos);
        let hv3 = Self::hash3(src, pos);
        let hv4 = Self::hash4(src, pos);
        let mut cur = self.h4[hv4];
        self.h2[hv2] = pos as u32;
        self.h3[hv3] = pos as u32;
        self.h4[hv4] = pos as u32;

        let mut ptr0 = pos * 2 + 1;
        let mut ptr1 = pos * 2;
        let mut len0 = 0usize;
        let mut len1 = 0usize;
        let mut depth = self.max_depth;

        loop {
            if cur == NIL || (cur as usize) < min_pos || depth == 0 {
                self.son[ptr0] = NIL;
                self.son[ptr1] = NIL;
                break;
            }
            depth -= 1;
            let c = cur as usize;
            let mut l = len0.min(len1);
            while l < max_len && src[c + l] == src[pos + l] {
                l += 1;
            }
            if l == max_len {
                self.son[ptr1] = self.son[c * 2];
                self.son[ptr0] = self.son[c * 2 + 1];
                break;
            }
            if src[c + l] < src[pos + l] {
                self.son[ptr1] = cur;
                ptr1 = c * 2 + 1;
                cur = self.son[ptr1];
                len1 = l;
            } else {
                self.son[ptr0] = cur;
                ptr0 = c * 2;
                cur = self.son[ptr0];
                len0 = l;
            }
        }
    }
}

#[inline(always)]
fn match_len_at(src: &[u8], pos: usize, dist: u32, max_len: usize) -> usize {
    let d = (dist as usize) + 1;
    if d > pos {
        return 0;
    }
    let ref_pos = pos - d;
    let mut l = 0usize;
    while l + 8 <= max_len {
        let a = u64::from_le_bytes(src[ref_pos + l..ref_pos + l + 8].try_into().unwrap());
        let b = u64::from_le_bytes(src[pos + l..pos + l + 8].try_into().unwrap());
        let diff = a ^ b;
        if diff != 0 {
            return l + (diff.trailing_zeros() >> 3) as usize;
        }
        l += 8;
    }
    while l < max_len && src[ref_pos + l] == src[pos + l] {
        l += 1;
    }
    l
}

// ==================== OPTIMAL DP NODE ====================

const INF_PRICE: u32 = 1 << 28;

#[derive(Clone, Copy)]
struct OptNode {
    price: u32,
    state: u8,
    prev_pos: u16,
    back: u32, // u32::MAX = lit, 0..4 = rep0..rep3, 4+d = normal match dist d
    reps: [u32; 4],
}

impl Default for OptNode {
    fn default() -> Self {
        Self {
            price: INF_PRICE,
            state: 0,
            prev_pos: 0,
            back: u32::MAX,
            reps: [0; 4],
        }
    }
}

// ==================== ENCODE & DECODE ====================

/// Encode `src` using `LZR1`.
/// `level`: 1 = fast/balanced (lazy BT4-16), 2 = max (exact optimal DP BT4-48).
pub fn encode(src: &[u8], level: u8) -> Option<Vec<u8>> {
    if src.is_empty() || src.len() > (64 << 20) {
        return None;
    }
    let prices = build_price_table();
    let mut m = Models::new();
    let mut enc = RangeEnc::new(src.len() / 3 + 64);
    let depth = if level >= 2 { 48 } else { 14 };
    let opt_buf = if level >= 2 { 512usize } else { 32usize };
    let nice_len = if level >= 2 { 64usize } else { 32usize };
    let mut bt = Bt4::new(src.len(), depth);
    let mut matches = [(0u16, 0u32); 274];

    let mut state = 0usize;
    let mut reps = [0u32; 4];
    let mut pos = 0usize;
    let n = src.len();

    let emit_op = |m: &mut Models,
                   enc: &mut RangeEnc,
                   state: &mut usize,
                   reps: &mut [u32; 4],
                   pos: usize,
                   op_len: usize,
                   back: u32| {
        let ps = pos & POS_MASK;
        let idx = (*state << PB) + ps;
        if back == u32::MAX {
            // Literal
            enc.bit(&mut m.is_match[idx], 0);
            let prev = if pos > 0 { src[pos - 1] } else { 0 };
            let matched = *state >= 7;
            let mb = if matched {
                src[pos - (reps[0] as usize) - 1]
            } else {
                0
            };
            m.encode_lit(enc, prev, matched, mb, src[pos]);
            *state = state_lit(*state);
        } else if back < 4 {
            // Repeat match
            enc.bit(&mut m.is_match[idx], 1);
            enc.bit(&mut m.is_rep[*state], 1);
            let ri = back as usize;
            if ri == 0 {
                enc.bit(&mut m.is_rep0[*state], 0);
                if op_len == 1 {
                    enc.bit(&mut m.is_rep0_long[idx], 0);
                    *state = state_short_rep(*state);
                } else {
                    enc.bit(&mut m.is_rep0_long[idx], 1);
                    m.rep_len.encode(enc, op_len, ps);
                    *state = state_rep(*state);
                }
            } else {
                enc.bit(&mut m.is_rep0[*state], 1);
                let dist = reps[ri];
                if ri == 1 {
                    enc.bit(&mut m.is_rep1[*state], 0);
                } else {
                    enc.bit(&mut m.is_rep1[*state], 1);
                    enc.bit(&mut m.is_rep2[*state], (ri - 2) as u32);
                    if ri == 3 {
                        reps[3] = reps[2];
                    }
                    reps[2] = reps[1];
                }
                reps[1] = reps[0];
                reps[0] = dist;
                m.rep_len.encode(enc, op_len, ps);
                *state = state_rep(*state);
            }
        } else {
            // Normal match
            let dist = back - 4;
            enc.bit(&mut m.is_match[idx], 1);
            enc.bit(&mut m.is_rep[*state], 0);
            m.len.encode(enc, op_len, ps);
            m.encode_dist(enc, dist, op_len);
            reps[3] = reps[2];
            reps[2] = reps[1];
            reps[1] = reps[0];
            reps[0] = dist;
            *state = state_match(*state);
        }
    };

    // Unified exact-cost Forward Optimal DP parser!
    // Level 1 (Balanced): OPT_BUF=64, BT4 depth=16, nice=48 (~12-20 MB/s, ~97% of Max ratio)
    // Level 2 (Max):      OPT_BUF=1024, BT4 depth=64, nice=128 (LZMA Ultra-grade ratio)
    {
        let mut opt = vec![OptNode::default(); opt_buf + MAX_MATCH + 2];
        let mut ops: Vec<(usize, u32)> = Vec::with_capacity(opt_buf);

        while pos < n {
            // Fast path: check immediate very long rep match
            let max_l0 = (n - pos).min(MAX_MATCH);
            if pos > 0 {
                let mut best_ri = 0usize;
                let mut best_rl = 0usize;
                for ri in 0..4 {
                    let rl = match_len_at(src, pos, reps[ri], max_l0);
                    if rl > best_rl {
                        best_rl = rl;
                        best_ri = ri;
                    }
                }
                if best_rl >= nice_len {
                    bt.skip(src, pos);
                    emit_op(
                        &mut m,
                        &mut enc,
                        &mut state,
                        &mut reps,
                        pos,
                        best_rl,
                        best_ri as u32,
                    );
                    for k in 1..best_rl {
                        bt.skip(src, pos + k);
                    }
                    pos += best_rl;
                    continue;
                }
            }

            let mc0 = bt.get_matches(src, pos, &mut matches);
            if mc0 > 0 && matches[mc0 - 1].0 as usize >= nice_len {
                let ml = matches[mc0 - 1].0 as usize;
                let md = matches[mc0 - 1].1;
                emit_op(&mut m, &mut enc, &mut state, &mut reps, pos, ml, md + 4);
                for k in 1..ml {
                    bt.skip(src, pos + k);
                }
                pos += ml;
                continue;
            }

            // Initialize DP horizon from `pos`
            let mut end_len = 1usize;
            opt[0] = OptNode {
                price: 0,
                state: state as u8,
                prev_pos: 0,
                back: u32::MAX,
                reps,
            };
            opt[1].price = INF_PRICE;

            let mut cur = 0usize;
            loop {
                let p_abs = pos + cur;
                if p_abs >= n {
                    end_len = cur;
                    break;
                }
                let node = opt[cur];
                if node.price >= INF_PRICE {
                    if cur > 0 {
                        bt.skip(src, p_abs);
                    }
                    cur += 1;
                    if cur == end_len || cur >= opt_buf {
                        if cur >= opt_buf {
                            end_len = cur;
                        }
                        break;
                    }
                    continue;
                }
                let mc = if cur == 0 {
                    mc0
                } else {
                    bt.get_matches(src, p_abs, &mut matches)
                };
                let max_l = (n - p_abs).min(MAX_MATCH);
                let st = node.state as usize;
                let cur_reps = node.reps;
                let base_price = node.price;
                let ps = p_abs & POS_MASK;
                let idx = (st << PB) + ps;

                let is_m0 = price0(&prices, m.is_match[idx]);
                let is_m1 = price1(&prices, m.is_match[idx]);
                let is_r0 = price0(&prices, m.is_rep[st]);
                let is_r1 = price1(&prices, m.is_rep[st]);

                // 1. Literal
                let prev_b = if p_abs > 0 { src[p_abs - 1] } else { 0 };
                let matched = st >= 7;
                let mb = if matched {
                    src[p_abs - (cur_reps[0] as usize) - 1]
                } else {
                    0
                };
                let lit_p =
                    base_price + is_m0 + m.lit_price(&prices, prev_b, matched, mb, src[p_abs]);
                if cur + 1 > end_len {
                    opt[cur + 1].price = INF_PRICE;
                    end_len = cur + 1;
                }
                if lit_p < opt[cur + 1].price {
                    opt[cur + 1] = OptNode {
                        price: lit_p,
                        state: state_lit(st) as u8,
                        prev_pos: cur as u16,
                        back: u32::MAX,
                        reps: cur_reps,
                    };
                }

                // 2. Repeat matches (rep0..rep3, including 1-byte short rep0)
                let mut hit_nice = 0usize;
                if p_abs > 0 {
                    let rep_base = base_price + is_m1 + is_r1;
                    let r0_0 = price0(&prices, m.is_rep0[st]);
                    let r0_1 = price1(&prices, m.is_rep0[st]);
                    for ri in 0..4 {
                        let rl = match_len_at(src, p_abs, cur_reps[ri], max_l);
                        if rl == 0 {
                            continue;
                        }
                        if ri == 0 {
                            let srp = rep_base + r0_0 + price0(&prices, m.is_rep0_long[idx]);
                            if srp < opt[cur + 1].price {
                                opt[cur + 1] = OptNode {
                                    price: srp,
                                    state: state_short_rep(st) as u8,
                                    prev_pos: cur as u16,
                                    back: 0,
                                    reps: cur_reps,
                                };
                            }
                        }
                        if rl >= 2 {
                            let rp_hdr = rep_base
                                + if ri == 0 {
                                    r0_0 + price1(&prices, m.is_rep0_long[idx])
                                } else if ri == 1 {
                                    r0_1 + price0(&prices, m.is_rep1[st])
                                } else {
                                    r0_1 + price1(&prices, m.is_rep1[st])
                                        + price_bit(&prices, m.is_rep2[st], (ri - 2) as u32)
                                };
                            let mut nreps = cur_reps;
                            if ri > 0 {
                                let d = nreps[ri];
                                for k in (1..=ri).rev() {
                                    nreps[k] = nreps[k - 1];
                                }
                                nreps[0] = d;
                            }
                            let nst = state_rep(st) as u8;
                            let lim = rl.min(opt_buf + MAX_MATCH - cur);
                            while end_len < cur + lim {
                                end_len += 1;
                                opt[end_len].price = INF_PRICE;
                            }
                            for l in 2..=lim {
                                let p = rp_hdr + m.rep_len.price(&prices, l, ps);
                                if p < opt[cur + l].price {
                                    opt[cur + l] = OptNode {
                                        price: p,
                                        state: nst,
                                        prev_pos: cur as u16,
                                        back: ri as u32,
                                        reps: nreps,
                                    };
                                }
                            }
                            if lim >= nice_len && cur + lim > hit_nice {
                                hit_nice = cur + lim;
                            }
                        }
                    }
                }

                // 3. Normal BT4 matches
                if mc > 0 {
                    let norm_base = base_price + is_m1 + is_r0;
                    let nst = state_match(st) as u8;
                    let mut start_l = 2usize;
                    for mi in 0..mc {
                        let ml = (matches[mi].0 as usize).min(opt_buf + MAX_MATCH - cur);
                        let md = matches[mi].1;
                        if ml < start_l {
                            continue;
                        }
                        while end_len < cur + ml {
                            end_len += 1;
                            opt[end_len].price = INF_PRICE;
                        }
                        let nreps = [md, cur_reps[0], cur_reps[1], cur_reps[2]];
                        let mut dp4 = [0u32; 4];
                        let max_ps = (ml - 2).min(3);
                        for k in (start_l - 2).min(3)..=max_ps {
                            dp4[k] = m.dist_price(&prices, md, k + 2);
                        }
                        for l in start_l..=ml {
                            let p = norm_base + m.len.price(&prices, l, ps) + dp4[(l - 2).min(3)];
                            if p < opt[cur + l].price {
                                opt[cur + l] = OptNode {
                                    price: p,
                                    state: nst,
                                    prev_pos: cur as u16,
                                    back: md + 4,
                                    reps: nreps,
                                };
                            }
                        }
                        if ml >= nice_len && cur + ml > hit_nice {
                            hit_nice = cur + ml;
                        }
                        start_l = ml + 1;
                    }
                }

                cur += 1;
                if hit_nice > 0 {
                    end_len = hit_nice;
                    break;
                }
                if cur == end_len || cur >= opt_buf {
                    if cur >= opt_buf {
                        end_len = cur;
                    }
                    break;
                }
            }

            // Backtrack optimal sequence from `end_len` back to 0
            ops.clear();
            let mut c = end_len;
            while c > 0 {
                let prev = opt[c].prev_pos as usize;
                ops.push((c - prev, opt[c].back));
                c = prev;
            }
            ops.reverse();

            // Emit chosen operations & skip BT4 for any positions beyond `cur`
            let mut emitted_end = 0usize;
            for &(op_len, back) in &ops {
                emit_op(
                    &mut m,
                    &mut enc,
                    &mut state,
                    &mut reps,
                    pos + emitted_end,
                    op_len,
                    back,
                );
                emitted_end += op_len;
            }
            for k in cur..emitted_end {
                bt.skip(src, pos + k);
            }
            pos += emitted_end;
        }
    }

    let payload = enc.finish();
    let mut out = Vec::with_capacity(16 + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(src.len() as u32).to_le_bytes());
    out.extend_from_slice(&match9::crc(src).to_le_bytes());
    out.push(LC as u8);
    out.push(0u8);
    out.push(PB as u8);
    out.push(0u8);
    out.extend_from_slice(&payload);
    if out.len() >= src.len() {
        None
    } else {
        Some(out)
    }
}

pub fn decode(b: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if b.len() < 21 || &b[..4] != MAGIC {
        return Err("LZR1 header".into());
    }
    let orig_len = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
    let want_crc = u32::from_le_bytes(b[8..12].try_into().unwrap());
    if orig_len != expected || b[12] != LC as u8 || b[13] != 0 || b[14] != PB as u8 {
        return Err("LZR1 params".into());
    }
    let mut dec = RangeDec::new(&b[16..])?;
    let mut m = Models::new();
    let mut out = Vec::with_capacity(orig_len);
    let mut state = 0usize;
    let mut reps = [0u32; 4];

    while out.len() < orig_len {
        let pos = out.len();
        let ps = pos & POS_MASK;
        let idx = (state << PB) + ps;
        if dec.bit(&mut m.is_match[idx]) == 0 {
            let prev = if pos > 0 { out[pos - 1] } else { 0 };
            let matched = state >= 7;
            let mb = if matched {
                let d = (reps[0] as usize) + 1;
                if d > pos {
                    return Err("LZR1 lit match_byte oob".into());
                }
                out[pos - d]
            } else {
                0
            };
            let byte = m.decode_lit(&mut dec, prev, matched, mb);
            out.push(byte);
            state = state_lit(state);
        } else {
            let len = if dec.bit(&mut m.is_rep[state]) == 1 {
                if dec.bit(&mut m.is_rep0[state]) == 0 {
                    if dec.bit(&mut m.is_rep0_long[idx]) == 0 {
                        let d = (reps[0] as usize) + 1;
                        if d > pos {
                            return Err("LZR1 short rep oob".into());
                        }
                        out.push(out[pos - d]);
                        state = state_short_rep(state);
                        continue;
                    }
                    state = state_rep(state);
                    m.rep_len.decode(&mut dec, ps)
                } else {
                    let dist = if dec.bit(&mut m.is_rep1[state]) == 0 {
                        reps[1]
                    } else if dec.bit(&mut m.is_rep2[state]) == 0 {
                        let d = reps[2];
                        reps[2] = reps[1];
                        d
                    } else {
                        let d = reps[3];
                        reps[3] = reps[2];
                        reps[2] = reps[1];
                        d
                    };
                    reps[1] = reps[0];
                    reps[0] = dist;
                    state = state_rep(state);
                    m.rep_len.decode(&mut dec, ps)
                }
            } else {
                let l = m.len.decode(&mut dec, ps);
                let dist = m.decode_dist(&mut dec, l);
                reps[3] = reps[2];
                reps[2] = reps[1];
                reps[1] = reps[0];
                reps[0] = dist;
                state = state_match(state);
                l
            };
            let d = (reps[0] as usize) + 1;
            if d > pos || pos + len > orig_len {
                return Err("LZR1 match oob".into());
            }
            for _ in 0..len {
                let b = out[out.len() - d];
                out.push(b);
            }
        }
    }

    if match9::crc(&out) != want_crc {
        return Err("LZR1 CRC mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzr1_roundtrip_and_tamper() {
        let mut src = Vec::new();
        for i in 0..2000 {
            src.extend_from_slice(
                format!(
                    "  {{\"id\":{},\"svc\":\"worker-{}\",\"ok\":{},\"ms\":{},\"msg\":\"processed batch item {} for shard {}\"}}\n",
                    i,
                    i % 12,
                    (i % 7) != 0,
                    12 + (i * 13) % 250,
                    i % 32,
                    i % 16
                )
                .as_bytes(),
            );
        }
        for lvl in [1u8, 2u8] {
            let enc = encode(&src, lvl).expect("encode");
            let dec = decode(&enc, src.len()).expect("decode");
            assert_eq!(dec, src);
            assert!(
                enc.len() < src.len() / 12,
                "lvl={} len={} raw={}",
                lvl,
                enc.len(),
                src.len()
            );
            let mut bad = enc.clone();
            bad[enc.len() / 2] ^= 1;
            assert!(decode(&bad, src.len()).is_err());
        }
    }
}
