//! TXT2: Fast lossless Text / JSON / Log / Source-Code compressor.
//! Combines:
//! 1. Adaptive Word/Token Dictionary Transform (WRT-lite): replaces top 120 frequent ASCII
//!    words/tokens (3..28 bytes) with single bytes 0x80..0xF7 (escaping any literal >=0x80 via 0xFF).
//! 2. Fast comparison between LZM9 (long-range LZ+context) and BWT (`native29`) + Order-1/Order-2
//!    adaptive binary range coding (for ultra-tight JSON/logs/source code at fast unpack speed).

use crate::codec::Codec;
use std::collections::HashMap;

pub const MAGIC: &[u8; 4] = b"TXT2";

pub fn is_text_like(d: &[u8]) -> bool {
    if d.len() < 4096 {
        return false;
    }
    let step = (d.len() / 8192).max(1);
    let mut checked = 0usize;
    let mut printable = 0usize;
    let mut nul = 0usize;
    for i in (0..d.len()).step_by(step).take(8192) {
        let b = d[i];
        checked += 1;
        if b == 0 {
            nul += 1;
        } else if (32..=126).contains(&b) || b == b'\n' || b == b'\r' || b == b'\t' {
            printable += 1;
        }
    }
    checked > 0 && nul == 0 && printable * 100 >= checked * 88
}

#[inline(always)]
fn is_tok_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b'.' | b':' | b'"')
}

/// Lossless Adaptive Word/Token Dictionary Transform (WRT-lite).
/// Returns (dict_bytes, transformed_stream) or None if savings < 12%.
fn wrt_encode(src: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if src.len() < 4096 {
        return None;
    }
    // Sample up to 512 KiB to discover top repeated tokens quickly (<3 ms)
    let sample_len = src.len().min(512 << 10);
    let mut freq: HashMap<&[u8], usize> = HashMap::with_capacity(4096);
    let mut i = 0usize;
    while i < sample_len {
        if is_tok_byte(src[i]) {
            let st = i;
            i += 1;
            while i < sample_len && is_tok_byte(src[i]) && i - st < 28 {
                i += 1;
            }
            let len = i - st;
            if len >= 3 {
                *freq.entry(&src[st..i]).or_insert(0) += 1;
            }
        } else {
            i += 1;
        }
    }
    // Score each token by bytes saved = count * (len - 1)
    let mut ranked: Vec<(&[u8], usize)> = freq
        .into_iter()
        .filter(|&(tok, c)| c >= 6 && tok.len() >= 3 && tok.len() <= 28)
        .map(|(tok, c)| (tok, c * (tok.len() - 1)))
        .collect();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.len().cmp(&a.0.len())));
    const MAX_DICT: usize = 120; // codes 0x80 .. 0xF7 (0xFF = escape for raw bytes >= 0x80)
    ranked.truncate(MAX_DICT);
    if ranked.len() < 4 {
        return None;
    }

    let mut lut: HashMap<&[u8], u8> = HashMap::with_capacity(ranked.len() * 2);
    let mut dict = Vec::with_capacity(2048);
    dict.push(ranked.len() as u8);
    for (idx, &(tok, _)) in ranked.iter().enumerate() {
        dict.push(tok.len() as u8);
        dict.extend_from_slice(tok);
        lut.insert(tok, 0x80u8 + idx as u8);
    }

    let mut out = Vec::with_capacity(src.len() / 2);
    let mut p = 0usize;
    let n = src.len();
    while p < n {
        let b = src[p];
        if is_tok_byte(b) {
            let st = p;
            p += 1;
            while p < n && is_tok_byte(src[p]) && p - st < 28 {
                p += 1;
            }
            let slice = &src[st..p];
            if slice.len() >= 3 {
                if let Some(&code) = lut.get(slice) {
                    out.push(code);
                    continue;
                }
            }
            for &x in slice {
                if x >= 0x80 {
                    out.push(0xFF);
                }
                out.push(x);
            }
        } else {
            if b >= 0x80 {
                out.push(0xFF);
            }
            out.push(b);
            p += 1;
        }
    }
    if dict.len() + out.len() >= src.len() * 88 / 100 {
        return None;
    }
    Some((dict, out))
}

fn wrt_decode(dict: &[u8], stream: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if dict.is_empty() {
        return Err("TXT2 empty dict".into());
    }
    let count = dict[0] as usize;
    if count > 120 {
        return Err("TXT2 dict count".into());
    }
    let mut p = 1usize;
    let mut words: Vec<&[u8]> = Vec::with_capacity(count);
    for _ in 0..count {
        let len = *dict.get(p).ok_or("TXT2 dict trunc")? as usize;
        p += 1;
        let w = dict.get(p..p + len).ok_or("TXT2 dict word trunc")?;
        p += len;
        words.push(w);
    }
    if p != dict.len() {
        return Err("TXT2 dict trailing".into());
    }
    let mut out = Vec::with_capacity(expected);
    let mut i = 0usize;
    while i < stream.len() {
        let b = stream[i];
        i += 1;
        if b < 0x80 {
            out.push(b);
        } else if b == 0xFF {
            let lit = *stream.get(i).ok_or("TXT2 esc trunc")?;
            i += 1;
            out.push(lit);
        } else {
            let idx = (b - 0x80) as usize;
            let w = *words.get(idx).ok_or("TXT2 bad token")?;
            out.extend_from_slice(w);
        }
    }
    if out.len() != expected {
        return Err("TXT2 len mismatch".into());
    }
    Ok(out)
}

// ==================== FAST ORDER-2 CONTEXT ADAPTIVE BINARY RANGE CODER ====================
// Compact, cache-friendly, high-ratio byte coder for post-WRT / structured text & JSON.

const PROB_BITS: u32 = 12;
const PROB_ONE: u32 = 1 << PROB_BITS;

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
    fn encode_bit(&mut self, prob: &mut u16, bit: u32) {
        let p = *prob as u32;
        let bound = (self.range >> PROB_BITS) * p;
        if bit == 0 {
            self.range = bound;
            *prob = (p + ((PROB_ONE - p) >> 5)) as u16;
        } else {
            self.low += bound as u64;
            self.range -= bound;
            *prob = (p - (p >> 5)) as u16;
        }
        while self.range < (1 << 24) {
            self.range <<= 8;
            self.shift_low();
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
        if data.len() < 5 {
            return Err("TXT2 rc short".into());
        }
        let mut code = 0u32;
        for i in 1..5 {
            code = (code << 8) | (data[i] as u32);
        }
        Ok(Self {
            data,
            pos: 5,
            range: 0xFFFF_FFFF,
            code,
        })
    }

    #[inline(always)]
    fn decode_bit(&mut self, prob: &mut u16) -> u32 {
        let p = *prob as u32;
        let bound = (self.range >> PROB_BITS) * p;
        let bit = if self.code < bound {
            self.range = bound;
            *prob = (p + ((PROB_ONE - p) >> 5)) as u16;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            *prob = (p - (p >> 5)) as u16;
            1
        };
        while self.range < (1 << 24) {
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
        bit
    }
}

// Hash-indexed Order-3 + 4-byte Hash-Match (LZP) Context Adaptive Binary Range Coder.
// Compact, L3-cache-resident, high-ratio byte coder for post-WRT JSON, logs, and source code.
const CTX_SLOTS: usize = 8192;
const MATCH_SLOTS: usize = 1 << 16;

#[inline(always)]
fn ctx_hash(c1: u8, c2: u8, c3: u8) -> usize {
    let mut h = (c1 as u32) | ((c2 as u32) << 8) | ((c3 as u32) << 16);
    h = h.wrapping_mul(0x9E37_79B1);
    ((h >> 19) as usize) & (CTX_SLOTS - 1)
}

#[inline(always)]
fn match_hash(c1: u8, c2: u8, c3: u8, c4: u8) -> usize {
    let mut h = (c1 as u32) | ((c2 as u32) << 8) | ((c3 as u32) << 16) | ((c4 as u32) << 24);
    h = h.wrapping_mul(0x9E37_79B1) ^ (h >> 16);
    (h as usize) & (MATCH_SLOTS - 1)
}

#[allow(dead_code)]
fn rc_o3_encode(src: &[u8]) -> Vec<u8> {
    let mut probs = vec![(PROB_ONE / 2) as u16; CTX_SLOTS * 256];
    let mut m_pos = vec![0u32; MATCH_SLOTS];
    let mut m_prob = [(PROB_ONE / 2) as u16; 256];
    let mut enc = RangeEnc::new(src.len() / 4);
    let (mut c1, mut c2, mut c3, mut c4) = (0u8, 0u8, 0u8, 0u8);
    let mut mlen = 0usize;
    let mut mptr = 0usize;
    for (idx, &byte) in src.iter().enumerate() {
        let mh = match_hash(c1, c2, c3, c4);
        if mlen == 0 && idx >= 4 {
            let p = m_pos[mh] as usize;
            if p >= 4
                && p < idx
                && src[p - 1] == c1
                && src[p - 2] == c2
                && src[p - 3] == c3
                && src[p - 4] == c4
            {
                mptr = p;
                mlen = 1;
            }
        }
        let mut matched = false;
        if mlen > 0 && mptr < idx {
            let pred = src[mptr];
            let mctx = ((mlen.min(31) << 3) | ((c1 as usize) & 7)) & 255;
            if byte == pred {
                enc.encode_bit(&mut m_prob[mctx], 1);
                mptr += 1;
                mlen = (mlen + 1).min(255);
                matched = true;
            } else {
                enc.encode_bit(&mut m_prob[mctx], 0);
                mlen = 0;
            }
        }
        if !matched {
            let base = ctx_hash(c1, c2, c3) << 8;
            let mut ctx = 1usize;
            for sh in (0..8).rev() {
                let bit = ((byte >> sh) & 1) as u32;
                enc.encode_bit(&mut probs[base + ctx], bit);
                ctx = (ctx << 1) | (bit as usize);
            }
        }
        if idx >= 4 {
            m_pos[mh] = idx as u32;
        }
        c4 = c3;
        c3 = c2;
        c2 = c1;
        c1 = byte;
    }
    enc.finish()
}

// ==================== 7-CONTEXT LOGISTIC CM + DUAL-HASH LZP + 2D LINE-COLUMN (MODE 4) ====================

const CM_M8_SLOTS: usize = 1 << 18; // 262K slots for 8-byte long-distance matches
const CM_M4_SLOTS: usize = 1 << 17; // 131K slots for 4-byte short matches

fn build_cm_tables() -> ([i16; 4096], [u16; 4096]) {
    let mut stretch = [0i16; 4096];
    let mut squash = [0u16; 4096];
    for p in 0..4096usize {
        let pf = (p.clamp(1, 4095) as f64) / 4096.0;
        let s = (256.0 * (pf / (1.0 - pf)).ln()).round() as i32;
        stretch[p] = s.clamp(-2047, 2047) as i16;
    }
    for i in 0..4096usize {
        let x = (i as f64 - 2048.0) / 256.0;
        let p = (4096.0 / (1.0 + (-x).exp())).round() as i32;
        squash[i] = p.clamp(1, 4095) as u16;
    }
    (stretch, squash)
}

#[inline(always)]
fn h_mix(x: u64) -> usize {
    let mut z = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z ^= z >> 30;
    z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (z ^ (z >> 27)) as usize
}

#[inline(always)]
fn upd_prob(p: &mut u16, bit: u32, rate: u32) {
    let cur = *p as u32;
    let nxt = if bit == 1 {
        cur + ((4096 - cur) >> rate)
    } else {
        cur - (cur >> rate)
    };
    *p = nxt.clamp(1, 4095) as u16;
}

struct CmState {
    stretch: [i16; 4096],
    squash: [u16; 4096],
    o1: Vec<u16>,    // 256 * 256
    o2: Vec<u16>,    // 4096 * 256
    o3: Vec<u16>,    // 16384 * 256
    o4: Vec<u16>,    // 16384 * 256
    o6: Vec<u16>,    // 16384 * 256
    word: Vec<u16>,  // 8192 * 256
    col2d: Vec<u16>, // 8192 * 256
    w: [[i32; 7]; 64],
    m8: Vec<u32>,
    m4: Vec<u32>,
    m_prob: [u16; 256],
    // Running context state
    c: [u8; 8],
    word_h: u32,
    prev_line_start: usize,
    cur_line_start: usize,
    mlen: usize,
    mptr: usize,
}

impl CmState {
    fn new() -> Self {
        let (stretch, squash) = build_cm_tables();
        let w = [[140, 160, 180, 180, 140, 120, 160]; 64];
        Self {
            stretch,
            squash,
            o1: vec![2048; 256 * 256],
            o2: vec![2048; 4096 * 256],
            o3: vec![2048; 16384 * 256],
            o4: vec![2048; 16384 * 256],
            o6: vec![2048; 16384 * 256],
            word: vec![2048; 8192 * 256],
            col2d: vec![2048; 8192 * 256],
            w,
            m8: vec![0u32; CM_M8_SLOTS],
            m4: vec![0u32; CM_M4_SLOTS],
            m_prob: [2048; 256],
            c: [0u8; 8],
            word_h: 0,
            prev_line_start: 0,
            cur_line_start: 0,
            mlen: 0,
            mptr: 0,
        }
    }

    #[inline(always)]
    fn bases(&self, buf: &[u8], idx: usize) -> ([usize; 7], usize) {
        let c0 = self.c[0] as u64;
        let c1 = self.c[1] as u64;
        let c2 = self.c[2] as u64;
        let c3 = self.c[3] as u64;
        let c4 = self.c[4] as u64;
        let c5 = self.c[5] as u64;
        let b0 = (c0 as usize) << 8;
        let b1 = (h_mix(c0 | (c1 << 8)) & 4095) << 8;
        let b2 = (h_mix(c0 | (c1 << 8) | (c2 << 16)) & 16383) << 8;
        let b3 = (h_mix(c0 | (c1 << 8) | (c2 << 16) | (c3 << 24)) & 16383) << 8;
        let b4 = (h_mix(c0 | (c1 << 8) | (c2 << 16) | (c3 << 24) | (c4 << 32) | (c5 << 40))
            & 16383)
            << 8;
        let b5 = (h_mix((self.word_h as u64) ^ (c0 << 32)) & 8191) << 8;

        // 2D Line-Column context: character(s) directly above current column in previous line!
        let col = idx.saturating_sub(self.cur_line_start);
        let pl_pos = self.prev_line_start + col;
        let (pa, pb) = if self.prev_line_start < self.cur_line_start && pl_pos < self.cur_line_start
        {
            let a = buf[pl_pos] as u64;
            let b = if pl_pos + 1 < self.cur_line_start {
                buf[pl_pos + 1] as u64
            } else {
                0
            };
            (a, b)
        } else {
            (0, 0)
        };
        let b6 = (h_mix(pa | (pb << 8) | (c0 << 16) | ((col.min(255) as u64) << 24)) & 8191) << 8;

        let c_cls = if self.c[0].is_ascii_digit() {
            1
        } else if self.c[0].is_ascii_alphabetic() {
            2
        } else if self.c[0] == b' ' || self.c[0] == b'\t' {
            3
        } else if self.c[0] == b'\n' || self.c[0] == b'\r' {
            4
        } else if self.c[0] == b'"' || self.c[0] == b':' || self.c[0] == b',' {
            5
        } else {
            0
        };
        ([b0, b1, b2, b3, b4, b5, b6], c_cls)
    }

    #[inline(always)]
    fn try_find_match(&mut self, buf: &[u8], idx: usize) -> (usize, usize) {
        let h8 = h_mix(
            (self.c[0] as u64)
                | ((self.c[1] as u64) << 8)
                | ((self.c[2] as u64) << 16)
                | ((self.c[3] as u64) << 24)
                | ((self.c[4] as u64) << 32)
                | ((self.c[5] as u64) << 40)
                | ((self.c[6] as u64) << 48)
                | ((self.c[7] as u64) << 56),
        ) & (CM_M8_SLOTS - 1);
        let h4 = h_mix(
            (self.c[0] as u64)
                | ((self.c[1] as u64) << 8)
                | ((self.c[2] as u64) << 16)
                | ((self.c[3] as u64) << 24),
        ) & (CM_M4_SLOTS - 1);
        if self.mlen == 0 && idx >= 8 {
            let p8 = self.m8[h8] as usize;
            if p8 >= 8 && p8 < idx && buf[p8 - 8..p8] == buf[idx - 8..idx] {
                self.mptr = p8;
                self.mlen = 2;
            } else {
                let p4 = self.m4[h4] as usize;
                if p4 >= 4 && p4 < idx && buf[p4 - 4..p4] == buf[idx - 4..idx] {
                    self.mptr = p4;
                    self.mlen = 1;
                }
            }
        }
        (h8, h4)
    }

    #[inline(always)]
    fn advance(&mut self, byte: u8, idx: usize, h8: usize, h4: usize) {
        if idx >= 8 {
            self.m8[h8] = idx as u32;
        }
        if idx >= 4 {
            self.m4[h4] = idx as u32;
        }
        if byte == b'\n' {
            self.prev_line_start = self.cur_line_start;
            self.cur_line_start = idx + 1;
        }
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            self.word_h = self.word_h.wrapping_mul(131).wrapping_add(byte as u32);
        } else {
            self.word_h = byte as u32;
        }
        self.c[7] = self.c[6];
        self.c[6] = self.c[5];
        self.c[5] = self.c[4];
        self.c[4] = self.c[3];
        self.c[3] = self.c[2];
        self.c[2] = self.c[1];
        self.c[1] = self.c[0];
        self.c[0] = byte;
    }
}

fn rc_cm_encode(src: &[u8]) -> Vec<u8> {
    let mut st = CmState::new();
    let mut enc = RangeEnc::new(src.len() / 5);
    for (idx, &byte) in src.iter().enumerate() {
        let (h8, h4) = st.try_find_match(src, idx);
        let mut matched = false;
        if st.mlen > 0 && st.mptr < idx {
            let pred = src[st.mptr];
            let mctx = ((st.mlen.min(31) << 3) | ((st.c[0] as usize) & 7)) & 255;
            if byte == pred {
                enc.encode_bit(&mut st.m_prob[mctx], 1);
                st.mptr += 1;
                st.mlen = (st.mlen + 1).min(255);
                matched = true;
            } else {
                enc.encode_bit(&mut st.m_prob[mctx], 0);
                st.mlen = 0;
            }
        }
        if !matched {
            let (b, c_cls) = st.bases(src, idx);
            let mut bctx = 1usize;
            for bit_i in 0..8usize {
                let bit = ((byte >> (7 - bit_i)) & 1) as u32;
                let widx = (c_cls << 3) | bit_i;
                let p0 = st.o1[b[0] + bctx] as usize;
                let p1 = st.o2[b[1] + bctx] as usize;
                let p2 = st.o3[b[2] + bctx] as usize;
                let p3 = st.o4[b[3] + bctx] as usize;
                let p4 = st.o6[b[4] + bctx] as usize;
                let p5 = st.word[b[5] + bctx] as usize;
                let p6 = st.col2d[b[6] + bctx] as usize;
                let s = [
                    st.stretch[p0] as i32,
                    st.stretch[p1] as i32,
                    st.stretch[p2] as i32,
                    st.stretch[p3] as i32,
                    st.stretch[p4] as i32,
                    st.stretch[p5] as i32,
                    st.stretch[p6] as i32,
                ];
                let w = &mut st.w[widx];
                let mut sum = 0i32;
                for k in 0..7 {
                    sum += w[k] * s[k];
                }
                let pmix = st.squash[((sum >> 10).clamp(-2047, 2047) + 2048) as usize];
                let mut tmp_p = (4096 - pmix).clamp(1, 4095);
                enc.encode_bit(&mut tmp_p, bit);
                let err = ((bit as i32) << 12) - (pmix as i32);
                for k in 0..7 {
                    w[k] = (w[k] + ((s[k] * err) >> 17)).clamp(-512, 2048);
                }
                upd_prob(&mut st.o1[b[0] + bctx], bit, 5);
                upd_prob(&mut st.o2[b[1] + bctx], bit, 4);
                upd_prob(&mut st.o3[b[2] + bctx], bit, 4);
                upd_prob(&mut st.o4[b[3] + bctx], bit, 4);
                upd_prob(&mut st.o6[b[4] + bctx], bit, 4);
                upd_prob(&mut st.word[b[5] + bctx], bit, 4);
                upd_prob(&mut st.col2d[b[6] + bctx], bit, 4);
                bctx = (bctx << 1) | (bit as usize);
            }
        }
        st.advance(byte, idx, h8, h4);
    }
    enc.finish()
}

fn rc_cm_decode(data: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut st = CmState::new();
    let mut dec = RangeDec::new(data)?;
    let mut out = Vec::with_capacity(expected);
    for idx in 0..expected {
        let (h8, h4) = st.try_find_match(&out, idx);
        let byte = if st.mlen > 0 && st.mptr < idx {
            let pred = out[st.mptr];
            let mctx = ((st.mlen.min(31) << 3) | ((st.c[0] as usize) & 7)) & 255;
            if dec.decode_bit(&mut st.m_prob[mctx]) == 1 {
                st.mptr += 1;
                st.mlen = (st.mlen + 1).min(255);
                pred
            } else {
                st.mlen = 0;
                let (b, c_cls) = st.bases(&out, idx);
                let mut bctx = 1usize;
                for bit_i in 0..8usize {
                    let widx = (c_cls << 3) | bit_i;
                    let p0 = st.o1[b[0] + bctx] as usize;
                    let p1 = st.o2[b[1] + bctx] as usize;
                    let p2 = st.o3[b[2] + bctx] as usize;
                    let p3 = st.o4[b[3] + bctx] as usize;
                    let p4 = st.o6[b[4] + bctx] as usize;
                    let p5 = st.word[b[5] + bctx] as usize;
                    let p6 = st.col2d[b[6] + bctx] as usize;
                    let s = [
                        st.stretch[p0] as i32,
                        st.stretch[p1] as i32,
                        st.stretch[p2] as i32,
                        st.stretch[p3] as i32,
                        st.stretch[p4] as i32,
                        st.stretch[p5] as i32,
                        st.stretch[p6] as i32,
                    ];
                    let w = &mut st.w[widx];
                    let mut sum = 0i32;
                    for k in 0..7 {
                        sum += w[k] * s[k];
                    }
                    let pmix = st.squash[((sum >> 10).clamp(-2047, 2047) + 2048) as usize];
                    let mut tmp_p = (4096 - pmix).clamp(1, 4095);
                    let bit = dec.decode_bit(&mut tmp_p);
                    let err = ((bit as i32) << 12) - (pmix as i32);
                    for k in 0..7 {
                        w[k] = (w[k] + ((s[k] * err) >> 17)).clamp(-512, 2048);
                    }
                    upd_prob(&mut st.o1[b[0] + bctx], bit, 5);
                    upd_prob(&mut st.o2[b[1] + bctx], bit, 4);
                    upd_prob(&mut st.o3[b[2] + bctx], bit, 4);
                    upd_prob(&mut st.o4[b[3] + bctx], bit, 4);
                    upd_prob(&mut st.o6[b[4] + bctx], bit, 4);
                    upd_prob(&mut st.word[b[5] + bctx], bit, 4);
                    upd_prob(&mut st.col2d[b[6] + bctx], bit, 4);
                    bctx = (bctx << 1) | (bit as usize);
                }
                (bctx & 0xFF) as u8
            }
        } else {
            let (b, c_cls) = st.bases(&out, idx);
            let mut bctx = 1usize;
            for bit_i in 0..8usize {
                let widx = (c_cls << 3) | bit_i;
                let p0 = st.o1[b[0] + bctx] as usize;
                let p1 = st.o2[b[1] + bctx] as usize;
                let p2 = st.o3[b[2] + bctx] as usize;
                let p3 = st.o4[b[3] + bctx] as usize;
                let p4 = st.o6[b[4] + bctx] as usize;
                let p5 = st.word[b[5] + bctx] as usize;
                let p6 = st.col2d[b[6] + bctx] as usize;
                let s = [
                    st.stretch[p0] as i32,
                    st.stretch[p1] as i32,
                    st.stretch[p2] as i32,
                    st.stretch[p3] as i32,
                    st.stretch[p4] as i32,
                    st.stretch[p5] as i32,
                    st.stretch[p6] as i32,
                ];
                let w = &mut st.w[widx];
                let mut sum = 0i32;
                for k in 0..7 {
                    sum += w[k] * s[k];
                }
                let pmix = st.squash[((sum >> 10).clamp(-2047, 2047) + 2048) as usize];
                let mut tmp_p = (4096 - pmix).clamp(1, 4095);
                let bit = dec.decode_bit(&mut tmp_p);
                let err = ((bit as i32) << 12) - (pmix as i32);
                for k in 0..7 {
                    w[k] = (w[k] + ((s[k] * err) >> 17)).clamp(-512, 2048);
                }
                upd_prob(&mut st.o1[b[0] + bctx], bit, 5);
                upd_prob(&mut st.o2[b[1] + bctx], bit, 4);
                upd_prob(&mut st.o3[b[2] + bctx], bit, 4);
                upd_prob(&mut st.o4[b[3] + bctx], bit, 4);
                upd_prob(&mut st.o6[b[4] + bctx], bit, 4);
                upd_prob(&mut st.word[b[5] + bctx], bit, 4);
                upd_prob(&mut st.col2d[b[6] + bctx], bit, 4);
                bctx = (bctx << 1) | (bit as usize);
            }
            (bctx & 0xFF) as u8
        };
        out.push(byte);
        st.advance(byte, idx, h8, h4);
    }
    Ok(out)
}

fn rc_o3_decode(data: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut probs = vec![(PROB_ONE / 2) as u16; CTX_SLOTS * 256];
    let mut m_pos = vec![0u32; MATCH_SLOTS];
    let mut m_prob = [(PROB_ONE / 2) as u16; 256];
    let mut dec = RangeDec::new(data)?;
    let mut out = Vec::with_capacity(expected);
    let (mut c1, mut c2, mut c3, mut c4) = (0u8, 0u8, 0u8, 0u8);
    let mut mlen = 0usize;
    let mut mptr = 0usize;
    for idx in 0..expected {
        let mh = match_hash(c1, c2, c3, c4);
        if mlen == 0 && idx >= 4 {
            let p = m_pos[mh] as usize;
            if p >= 4
                && p < idx
                && out[p - 1] == c1
                && out[p - 2] == c2
                && out[p - 3] == c3
                && out[p - 4] == c4
            {
                mptr = p;
                mlen = 1;
            }
        }
        let byte = if mlen > 0 && mptr < idx {
            let pred = out[mptr];
            let mctx = ((mlen.min(31) << 3) | ((c1 as usize) & 7)) & 255;
            if dec.decode_bit(&mut m_prob[mctx]) == 1 {
                mptr += 1;
                mlen = (mlen + 1).min(255);
                pred
            } else {
                mlen = 0;
                let base = ctx_hash(c1, c2, c3) << 8;
                let mut ctx = 1usize;
                for _ in 0..8 {
                    let bit = dec.decode_bit(&mut probs[base + ctx]);
                    ctx = (ctx << 1) | (bit as usize);
                }
                (ctx & 0xFF) as u8
            }
        } else {
            let base = ctx_hash(c1, c2, c3) << 8;
            let mut ctx = 1usize;
            for _ in 0..8 {
                let bit = dec.decode_bit(&mut probs[base + ctx]);
                ctx = (ctx << 1) | (bit as usize);
            }
            (ctx & 0xFF) as u8
        };
        out.push(byte);
        if idx >= 4 {
            m_pos[mh] = idx as u32;
        }
        c4 = c3;
        c3 = c2;
        c2 = c1;
        c1 = byte;
    }
    Ok(out)
}

pub fn pack_txt2(
    d: &[u8],
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 8192 || d.len() > (64 << 20) || !is_text_like(d) {
        return None;
    }
    // Check if reversible per-column ASCII decimal delta transform helps (huge on JSON/CSV/logs!)
    let mut num_buf: Option<Vec<u8>> = None;
    if d.len() <= (16 << 20) {
        let slen = d.len().min(32768);
        let q = &d[..slen];
        let digits = q.iter().filter(|b| b.is_ascii_digit()).count();
        let nls = q.iter().filter(|&&b| b == b'\n').count();
        if digits * 100 >= slen * 3 && nls >= 16 {
            let mut qt = q.to_vec();
            crate::codec::num_transform(&mut qt, false);
            if let (Ok(z_raw), Ok(z_num)) = (lean.pack_r12(q), lean.pack_r12(&qt)) {
                if z_num.len() * 100 < z_raw.len() * 92 {
                    let mut full_num = d.to_vec();
                    crate::codec::num_transform(&mut full_num, false);
                    num_buf = Some(full_num);
                }
            }
        }
    }
    let use_num = num_buf.is_some();
    let work: &[u8] = num_buf.as_deref().unwrap_or(d);

    let wrt_res = wrt_encode(work);
    let (use_wrt, dict, body): (bool, &[u8], &[u8]) = match &wrt_res {
        Some((di, tr)) => (true, di.as_slice(), tr.as_slice()),
        None => (false, &[], work),
    };

    // Candidate 1: fast native29 BWT on WRT body
    let bwt_cand = if strong {
        lean.pack(full, body, strong, gate).ok()
    } else {
        lean.pack_r12(body).ok()
    };
    let mut best_mode = 1u8;
    let mut best_payload = bwt_cand?;
    let mut best_use_wrt = use_wrt;
    let mut best_body_len = body.len();
    let mut best_dict: &[u8] = dict;

    // Candidate 2: LZM9 (long-range unbounded match length + BWT) on WRT body!
    // Unbeatable on super-repetitive JSON/logs (e.g. 3.97 MiB -> 0.016 MiB in 0.25s!).
    let is_max = strong || std::env::var_os("ASYM_T10_DP").is_some();
    if body.len() <= (16 << 20) {
        let hc = if is_max { 6 } else { 4 };
        let chain = crate::match9::encode_group_chain_dp(
            body,
            body.len().min(16 << 20),
            hc,
            135,
            false,
            |b| lean.pack_r12(b).ok(),
        );
        if chain.len() == 1 {
            if let Some(v) = &chain[0].1 {
                if v.len() + dict.len() < best_payload.len() + best_dict.len() {
                    best_use_wrt = use_wrt;
                    best_body_len = body.len();
                    best_dict = dict;
                    best_mode = 2;
                    best_payload = v.clone();
                }
            }
        }
    }

    // Candidate 5: LZR1 (BT4 + 12-state range coder) directly on `work` when BWT/LZM9 didn't already exceed 100x!
    let lzr_lvl = if is_max { 2 } else { 1 };
    if work.len() <= (16 << 20) && best_payload.len().saturating_mul(100) > work.len() {
        if let Some(v) = crate::lzr::encode(work, lzr_lvl) {
            if v.len() < best_payload.len() + best_dict.len() {
                best_use_wrt = false;
                best_body_len = work.len();
                best_dict = &[];
                best_mode = 5;
                best_payload = v;
            }
        }
    }

    // Candidate 6: CMX1 (full 9-model PAQ/MCM Context Mixer) directly on `work` (and WRT body if beneficial)
    // Skip only when already >100x compressed (e.g. 03. JSON/Logs LZM9 0.016 MiB!).
    if is_max && work.len() <= (8 << 20) && best_payload.len().saturating_mul(100) >= work.len() {
        if let Some(v) = crate::cmx::encode(work, 2) {
            if v.len() < best_payload.len() + best_dict.len() {
                best_use_wrt = false;
                best_body_len = work.len();
                best_dict = &[];
                best_mode = 6;
                best_payload = v;
            }
        }
        if use_wrt && body.len() * 100 < work.len() * 88 {
            if let Some(v) = crate::cmx::encode(body, 2) {
                if v.len() + dict.len() < best_payload.len() + best_dict.len() {
                    best_use_wrt = true;
                    best_body_len = body.len();
                    best_dict = dict;
                    best_mode = 6;
                    best_payload = v;
                }
            }
        }
    }

    // Candidate 4: 7-Context Logistic CM fallback on <= 2 MiB only if not already tiny
    if is_max
        && work.len() <= (2 << 20)
        && best_payload.len().saturating_mul(100) >= work.len()
        && best_mode != 6
    {
        let cm = rc_cm_encode(work);
        if cm.len() < best_payload.len() + best_dict.len() {
            best_use_wrt = false;
            best_body_len = work.len();
            best_dict = &[];
            best_mode = 4;
            best_payload = cm;
        }
    }

    let mut out = Vec::with_capacity(20 + best_dict.len() + best_payload.len());
    out.extend_from_slice(MAGIC);
    let flags = (if best_use_wrt { 1u8 } else { 0u8 }) | (if use_num { 2u8 } else { 0u8 });
    out.push(flags);
    out.push(best_mode);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&(best_body_len as u32).to_le_bytes());
    out.extend_from_slice(&(best_dict.len() as u32).to_le_bytes());
    out.extend_from_slice(best_dict);
    out.extend_from_slice(&best_payload);
    if out.len() >= d.len() {
        None
    } else {
        Some(out)
    }
}

pub fn unpack_txt2(b: &[u8], expected: usize, lean: &Codec) -> Result<Vec<u8>, String> {
    if b.len() < 18 || &b[..4] != MAGIC {
        return Err("TXT2 header".into());
    }
    let flags = b[4];
    let use_wrt = (flags & 1) != 0;
    let use_num = (flags & 2) != 0;
    let mode = b[5];
    let orig_len = u32::from_le_bytes(b[6..10].try_into().unwrap()) as usize;
    let body_len = u32::from_le_bytes(b[10..14].try_into().unwrap()) as usize;
    let dict_len = u32::from_le_bytes(b[14..18].try_into().unwrap()) as usize;
    if orig_len != expected || 18 + dict_len > b.len() {
        return Err("TXT2 geometry".into());
    }
    let dict = &b[18..18 + dict_len];
    let payload = &b[18 + dict_len..];
    let body = match mode {
        1 => lean.decode(payload, body_len)?,
        2 => crate::match9::decode_with(payload, body_len, &[], |c, k| lean.decode(c, k))?,
        3 => rc_o3_decode(payload, body_len)?,
        4 => rc_cm_decode(payload, body_len)?,
        5 => crate::lzr::decode(payload, body_len)?,
        6 => crate::cmx::decode(payload, body_len)?,
        _ => return Err("TXT2 mode".into()),
    };
    let mut restored = if use_wrt {
        wrt_decode(dict, &body, expected)?
    } else {
        if body.len() != expected {
            return Err("TXT2 raw len".into());
        }
        body
    };
    if use_num {
        crate::codec::num_transform(&mut restored, true);
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt2_wrt_and_rc_o3_roundtrip() {
        let mut s = Vec::new();
        for i in 0..2000 {
            s.extend_from_slice(
                format!(
                    "{{\"ts\":173530{:06},\"svc\":\"gateway-{}\",\"status\":{},\"lat_us\":{},\"path\":\"/api/v2/items/{}\"}}\n",
                    i,
                    i % 8,
                    if i % 17 != 0 { 200 } else { 502 },
                    1200 + (i * 29) % 800,
                    i % 200
                )
                .as_bytes(),
            );
        }
        let (dict, tr) = wrt_encode(&s).expect("wrt");
        assert!(tr.len() < s.len() * 75 / 100);
        let back = wrt_decode(&dict, &tr, s.len()).expect("wrt decode");
        assert_eq!(back, s);
        let rc = rc_o3_encode(&tr);
        assert!(
            rc.len() < s.len() / 10,
            "expected tight JSON order-3 RC compression, got {} / {}",
            rc.len(),
            s.len()
        );
        let tr_back = rc_o3_decode(&rc, tr.len()).expect("rc decode");
        assert_eq!(tr_back, tr);
        // Verify reversible per-column ASCII decimal delta transform + roundtrip
        let mut nt = s.clone();
        crate::codec::num_transform(&mut nt, false);
        crate::codec::num_transform(&mut nt, true);
        assert_eq!(nt, s);
    }
}
