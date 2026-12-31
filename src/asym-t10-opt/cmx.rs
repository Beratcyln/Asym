//! CMX1, a bitwise context mixer with a rolling match predictor.
//!
//! A frame holds magic, mode, original length (LE32), original CRC-32,
//! a range-coded payload, and CRC-32 over the preceding stored bytes.
//! Filtered word streams carry their preprocessed length before the payload.
//! Parallel streams carry four stored block lengths before the block data.

use std::sync::OnceLock;

pub const MAGIC: &[u8; 4] = b"CMX1";

const PREFIX: usize = 13;
const SCALE: i32 = 4096;
const NORMAL: u32 = 1 << 24;
const FILTER: u8 = 4;
const GLYPHS: u8 = 8;
const PARALLEL: u8 = 16;
const WORDS: u8 = 32;
const FILTER_LIMIT: usize = 12 << 20;
const WORD_LIMIT: usize = 6 << 20;
const BLOCKS: usize = 4;
const MODELS: usize = 9;
const FAST_MODELS: usize = 5;

struct RangeWriter {
    low: u64,
    range: u32,
    pending: usize,
    cache: u8,
    bytes: Vec<u8>,
}

impl RangeWriter {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            pending: 1,
            cache: 0,
            bytes,
        }
    }

    fn shift(&mut self) {
        let low = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if low < 0xff00_0000 || carry != 0 {
            self.bytes.push(self.cache.wrapping_add(carry));
            self.bytes.extend(std::iter::repeat_n(
                255u8.wrapping_add(carry),
                self.pending - 1,
            ));
            self.pending = 0;
            self.cache = (low >> 24) as u8;
        }
        self.pending += 1;
        self.low = (low << 8) as u64;
    }

    #[inline]
    fn bit(&mut self, p: i32, bit: usize) -> usize {
        let split = (self.range >> 12) * p as u32;
        if bit == 1 {
            self.range = split;
        } else {
            self.low += split as u64;
            self.range -= split;
        }
        while self.range < NORMAL {
            self.range <<= 8;
            self.shift();
        }
        bit
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift();
        }
        self.bytes
    }
}

struct RangeReader<'a> {
    range: u32,
    code: u32,
    rest: &'a [u8],
    truncated: bool,
}

impl<'a> RangeReader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < 5 || bytes[0] != 0 {
            return Err("invalid CMX1 range stream".into());
        }
        Ok(Self {
            range: u32::MAX,
            code: u32::from_be_bytes(bytes[1..5].try_into().unwrap()),
            rest: &bytes[5..],
            truncated: false,
        })
    }

    #[inline]
    fn bit(&mut self, p: i32) -> usize {
        let split = (self.range >> 12) * p as u32;
        let bit = usize::from(self.code < split);
        if bit == 1 {
            self.range = split;
        } else {
            self.range -= split;
            self.code -= split;
        }
        while self.range < NORMAL {
            self.range <<= 8;
            self.code <<= 8;
            if let Some((&byte, rest)) = self.rest.split_first() {
                self.code |= byte as u32;
                self.rest = rest;
            } else {
                self.truncated = true;
            }
        }
        bit
    }
}

struct StateTable {
    next: [[u8; 2]; 256],
    prior: [i32; 256],
    rate: [i32; 256],
    evidence: [u8; 256],
    stretch: [i16; 4096],
    squash: [u16; 4096],
}

fn tables() -> &'static StateTable {
    static TABLES: OnceLock<StateTable> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut table = StateTable {
            next: [[0; 2]; 256],
            prior: [0; 256],
            rate: [0; 256],
            evidence: [0; 256],
            stretch: [0; 4096],
            squash: [0; 4096],
        };
        const RUN: usize = 48;
        let mut histories = [[0i32; 2]; 256];
        let mut index = 1;
        for count in 1..=RUN {
            let excess = count.saturating_sub(24);
            let count = (count + excess * excess / 3) as i32;
            histories[index] = [count, 0];
            histories[index + RUN] = [0, count];
            index += 1;
        }
        index += RUN;
        'counts: for sum in 2.. {
            for zero in 1..sum {
                histories[index] = [zero, sum - zero];
                index += 1;
                if index == histories.len() {
                    break 'counts;
                }
            }
        }
        for (state, &[zero, one]) in histories.iter().enumerate() {
            let prior = if zero.min(one) == 0 && state != 0 {
                1
            } else {
                2
            };
            table.prior[state] =
                ((4 * one + prior) * (SCALE << 8)) / (4 * (zero + one) + 2 * prior);
            table.rate[state] = (256 / (zero + one + 2)).max(1);
            table.evidence[state] = (zero + one) as u8;
            for bit in 0..2 {
                let counts = histories[state];
                table.next[state][bit] = if state == 0 {
                    (1 + bit * RUN) as u8
                } else if counts[1 - bit] == 0 {
                    (state + 1).min((bit + 1) * RUN) as u8
                } else {
                    let mut desired = counts;
                    desired[bit] += 1;
                    if desired[1 - bit] > RUN as i32 / 2 {
                        desired[1 - bit] = desired[1 - bit].isqrt();
                    } else if desired.iter().sum::<i32>() > 18 {
                        desired[0] = (desired[0] * 3 / 4).max(1);
                        desired[1] = (desired[1] * 3 / 4).max(1);
                    }
                    let mut best = (i32::MAX, 0);
                    for (i, candidate) in histories.iter().enumerate().skip(1 + 2 * RUN) {
                        let error =
                            (candidate[0] - desired[0]).pow(2) + (candidate[1] - desired[1]).pow(2);
                        if error < best.0 {
                            best = (error, i);
                        }
                    }
                    best.1 as u8
                };
            }
        }
        // Integer recurrence for e^(x/256), using Q20 throughout. The inverse
        // picks the nearest representable probability and is odd-symmetric.
        let mut odds = 1u64 << 20;
        for x in 0..=2048 {
            let p = ((odds * 4096 + ((odds + (1 << 20)) >> 1)) / (odds + (1 << 20))).clamp(1, 4095)
                as u16;
            if x < 2048 {
                table.squash[2048 + x] = p;
            }
            table.squash[2048 - x] = 4096 - p;
            odds = (odds * 1_052_680 + (1 << 19)) >> 20;
        }
        let mut x = 2048;
        for p in 2049..4096 {
            while x < 4095
                && (table.squash[x + 1] as i32 - p as i32).abs()
                    <= (table.squash[x] as i32 - p as i32).abs()
            {
                x += 1;
            }
            table.stretch[p] = (x - 2048) as i16;
            table.stretch[4096 - p] = -table.stretch[p];
        }
        table
    })
}

#[inline]
fn hash(n: u32) -> u32 {
    let n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    n ^ (n >> 15)
}

#[derive(Clone, Copy)]
struct Bucket {
    tag: u16,
    states: [u8; 15],
}

struct Contexts {
    entries: Vec<Bucket>,
    mask: usize,
}

impl Contexts {
    fn new(size: usize) -> Self {
        Self {
            entries: vec![
                Bucket {
                    tag: 0,
                    states: [0; 15]
                };
                size
            ],
            mask: size - 1,
        }
    }

    #[inline]
    fn bucket(&mut self, key: u32, nibble: u32, evidence: &[u8; 256]) -> usize {
        let key = hash(key ^ nibble.wrapping_mul(0x9e37_79b9));
        let primary = key as usize & self.mask;
        let secondary = primary ^ 1;
        let tag = (key >> 16) as u16 ^ (key as u16).rotate_left(7);
        let index = if self.entries[primary].tag == tag {
            primary
        } else if self.entries[secondary].tag == tag
            || evidence[self.entries[secondary].states[0] as usize]
                < evidence[self.entries[primary].states[0] as usize]
        {
            secondary
        } else {
            primary
        };
        let bucket = &mut self.entries[index];
        if bucket.tag != tag {
            bucket.tag = tag;
            bucket.states = [0; 15];
        }
        index
    }
}

#[derive(Clone, Copy)]
struct Mixer {
    weights: [i32; MODELS + 1],
    bias: i32,
}

impl Mixer {
    const NEW: Self = Self {
        // Q10 weights. Higher orders start conservatively so a fresh hash
        // entry cannot cancel evidence from previously observed histories.
        weights: [90, 240, 270, 165, 160, 145, 120, 140, 140, 850],
        bias: 0,
    };
}

struct Match {
    short: Vec<u32>,
    middle: Vec<u32>,
    long: Vec<u32>,
    mask: usize,
    origin: usize,
    length: usize,
}

impl Match {
    fn new(size: usize) -> Self {
        Self {
            short: vec![0; size],
            middle: vec![0; size],
            long: vec![0; size],
            mask: size - 1,
            origin: 0,
            length: 0,
        }
    }

    #[inline]
    fn start(&mut self, history: u64, bytes: &[u8]) {
        let pos = bytes.len();
        let short = hash(history as u32) as usize & self.mask;
        let high = (history >> 32) as u32;
        let middle =
            hash(history as u32 ^ (high & 0xffff).wrapping_mul(0x7a14_8947)) as usize & self.mask;
        let long = hash(history as u32 ^ high.wrapping_mul(0xa24b_aed5)) as usize & self.mask;
        let candidates = [self.long[long], self.middle[middle], self.short[short]];
        self.short[short] = pos as u32;
        self.middle[middle] = pos as u32;
        self.long[long] = pos as u32;
        if self.length != 0 || pos < 4 {
            return;
        }
        for (min, candidate) in [8, 6, 4].into_iter().zip(candidates) {
            let start = candidate as usize;
            if start >= min && start < pos && bytes[start - min..start] == bytes[pos - min..] {
                self.origin = start;
                self.length = min;
                return;
            }
        }
    }

    #[inline]
    fn advance(&mut self, predicted: u8, actual: u8) {
        if predicted == actual && self.length != 0 {
            self.length = (self.length + 1).min(255);
            self.origin += 1;
        } else {
            self.length = 0;
        }
    }
}

struct Model {
    table: &'static StateTable,
    order0: [u8; 256],
    order1: Vec<u8>,
    contexts: [Contexts; MODELS - 2],
    state_map: [[i32; 256]; MODELS],
    mixers: [Mixer; 8 * 4 * 8],
    local_mixers: Vec<Mixer>,
    apm: [[[i32; 33]; 8]; 4],
    matcher: Match,
    history: u64,
    word: u32,
    last_word: u32,
    line: Option<Lines>,
    run: [i32; 18],
}

struct Lines {
    previous: [u8; 64],
    current: [u8; 64],
    column: usize,
}

impl Lines {
    fn observe(&mut self, byte: u8) {
        if byte == b'\n' {
            std::mem::swap(&mut self.previous, &mut self.current);
            self.current.fill(0);
            self.column = 0;
        } else if self.column < 64 {
            self.current[self.column] = byte;
            self.column += 1;
        }
    }

    fn key(&self) -> u32 {
        let column = self.column.min(63);
        (column as u32) << 8 | self.previous[column] as u32
    }
}

#[inline]
fn class(byte: u8) -> usize {
    match byte {
        0 => 0,
        1..=31 | 127..=255 => 1,
        b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'_' => 2,
        _ => 3,
    }
}

impl Model {
    fn new(len: usize, full: bool, mode: u8) -> Self {
        let max = if mode & PARALLEL != 0 {
            1 << 16
        } else {
            1 << 18
        };
        let size = (len / 6).clamp(1024, max).next_power_of_two();
        let table = tables();
        Self {
            table,
            order0: [0; 256],
            order1: vec![0; 1 << 16],
            contexts: std::array::from_fn(|i| {
                let capacity = if i <= 3 { size } else { size / 2 };
                Contexts::new(if full || [0, 1, 3].contains(&i) {
                    capacity
                } else {
                    2
                })
            }),
            state_map: [table.prior; MODELS],
            mixers: [Mixer::NEW; 8 * 4 * 8],
            local_mixers: if full {
                vec![Mixer::NEW; 16 * 4 * 8]
            } else {
                Vec::new()
            },
            apm: std::array::from_fn(|_| {
                std::array::from_fn(|_| {
                    std::array::from_fn(|i| (table.squash[(i * 128).min(4095)] as i32) << 8)
                })
            }),
            matcher: Match::new(2 * size),
            history: 0,
            word: 0,
            last_word: 0,
            line: (mode & WORDS != 0).then_some(Lines {
                previous: [0; 64],
                current: [0; 64],
                column: 0,
            }),
            run: [2048 << 8; 18],
        }
    }

    #[inline]
    fn observe(&mut self, actual: u8, predicted: u8) {
        self.matcher.advance(predicted, actual);
        self.history = (self.history << 8) | actual as u64;
        if let Some(line) = &mut self.line {
            line.observe(actual);
        }
        if class(actual) == 2 {
            self.word = self.word.wrapping_mul(257) ^ actual as u32;
        } else if self.word != 0 {
            self.last_word = self.word;
            self.word = 0;
        }
    }

    #[inline]
    fn keys(&self, pos: usize) -> [u32; MODELS - 2] {
        let h = self.history as u32;
        [
            h & 0xffff,
            h & 0xff_ffff,
            h,
            h ^ ((self.history >> 32) as u32 & 0xffff).wrapping_mul(0xa24b_aed5),
            ((h >> 8) & 255) | ((h >> 16) & 0xff00) | (((pos & 3) as u32) << 16),
            self.line.as_ref().map_or(
                (h >> 24) | ((h & 255) << 8) | (((pos & 3) as u32) << 16),
                Lines::key,
            ),
            if self.word != 0 {
                self.word
            } else {
                self.last_word.rotate_left(13) ^ (h & 0xffff).wrapping_mul(0x85eb_ca77)
            },
        ]
    }

    #[inline]
    fn symbol<const FULL: bool>(
        &mut self,
        pos: usize,
        actual: u8,
        predicted: u8,
        mut code: impl FnMut(i32, usize) -> usize,
    ) -> u8 {
        let keys = self.keys(pos);
        let count = if FULL { MODELS } else { FAST_MODELS };
        let last = self.history as u8;
        let category = class(last);
        let match_len = self.matcher.length;
        let mut matching = match_len != 0;
        let mut prefix = 1usize;
        let mut buckets = [0; MODELS - 2];
        for bit_pos in 0..8 {
            if bit_pos & 3 == 0 {
                for i in 0..count - 2 {
                    let key = if !FULL && i == 2 { keys[3] } else { keys[i] };
                    buckets[i] = self.contexts[if !FULL && i == 2 { 3 } else { i }].bucket(
                        key,
                        prefix as u32,
                        &self.table.evidence,
                    );
                }
            }
            let node = prefix & ((1 << (bit_pos & 3)) - 1) | (1 << (bit_pos & 3));
            let mut states = [0usize; MODELS];
            let mut logits = [0; MODELS + 1];
            states[0] = self.order0[prefix] as usize;
            let order1 = last as usize * 256 + prefix;
            states[1] = self.order1[order1] as usize;
            for i in 0..count - 2 {
                states[i + 2] = self.contexts[if !FULL && i == 2 { 3 } else { i }].entries
                    [buckets[i]]
                    .states[node - 1] as usize;
            }
            for i in 0..count {
                let p = (self.state_map[i][states[i]] >> 8).clamp(1, 4095);
                logits[i] = self.table.stretch[p as usize] as i32;
            }
            let guess = ((predicted >> (7 - bit_pos)) & 1) as usize;
            let strength = match match_len {
                0..=4 => 610,
                5..=8 => 850,
                9..=16 => 1170,
                17..=40 => 1470,
                _ => 1750,
            };
            if matching {
                logits[MODELS] = (guess as i32 * 2 - 1) * strength;
            }
            let mix_group = if matching {
                (match_len.min(32) >> 3) + 1
            } else {
                0
            };
            let mixer = &mut self.mixers[(mix_group * 4 + category) * 8 + bit_pos];
            let mut sum = mixer.bias * 16 + mixer.weights[MODELS] * logits[MODELS];
            for (weight, logit) in mixer.weights[..count].iter().zip(&logits) {
                sum += weight * logit;
            }
            let group = ((last as usize >> 4) * 4 + class((self.history >> 8) as u8)) * 8;
            if FULL {
                let local = &self.local_mixers[group + bit_pos];
                let local_sum = local.bias * 16
                    + local.weights[MODELS] * logits[MODELS]
                    + local.weights[..count]
                        .iter()
                        .zip(&logits)
                        .map(|(w, l)| w * l)
                        .sum::<i32>();
                sum = (sum + local_sum) >> 1;
            }
            let index = ((sum >> 10) + 2048).clamp(0, 4095) as usize;
            let raw = self.table.squash[index] as i32;
            let apm = &mut self.apm[category][bit_pos];
            let bin = index >> 7;
            let fraction = (index & 127) as i32;
            let refined = (apm[bin] * (128 - fraction) + apm[bin + 1] * fraction) >> 15;
            let p = if FULL {
                ((raw * 3 + refined) >> 2).clamp(1, 4095)
            } else {
                raw
            };
            let bit = code(p, ((actual >> (7 - bit_pos)) & 1) as usize);
            let target = bit as i32 * SCALE;
            let error = target - raw;
            mixer.bias = (mixer.bias + ((error + 128) >> 8)).clamp(-32768, 32767);
            for i in (0..count).chain(std::iter::once(MODELS)) {
                let delta = (logits[i] * error + (1 << 15)) >> 16;
                mixer.weights[i] = (mixer.weights[i] + delta).clamp(-1792, 4096);
            }
            if FULL {
                let local = &mut self.local_mixers[group + bit_pos];
                local.bias = (local.bias + ((error + 128) >> 8)).clamp(-32768, 32767);
                for i in 0..=MODELS {
                    let delta = (logits[i] * error + (1 << 14)) >> 15;
                    local.weights[i] = (local.weights[i] + delta).clamp(-1792, 4096);
                }
                let target = target << 8;
                apm[bin] += ((target - apm[bin]) * (128 - fraction)) >> 13;
                apm[bin + 1] += ((target - apm[bin + 1]) * fraction) >> 13;
            }
            self.order0[prefix] = self.table.next[states[0]][bit];
            self.order1[order1] = self.table.next[states[1]][bit];
            for i in 0..count - 2 {
                self.contexts[if !FULL && i == 2 { 3 } else { i }].entries[buckets[i]].states
                    [node - 1] = self.table.next[states[i + 2]][bit];
            }
            for i in 0..count {
                let state = states[i];
                // The untouched state has no context evidence.
                if state != 0 {
                    let cell = &mut self.state_map[i][state];
                    *cell += ((target - (*cell >> 8)) * self.table.rate[state]) >> 2;
                }
            }
            prefix = prefix * 2 + bit;
            matching &= bit == guess;
        }
        prefix as u8
    }

    fn run_length(
        &mut self,
        remaining: usize,
        known: usize,
        mut code: impl FnMut(i32, usize) -> usize,
    ) -> usize {
        // Code a length relative to successive power-of-two intervals. The
        // endpoints are implicit at the end of the uncompressed frame.
        let group = usize::from(self.matcher.length >= 32) * 9;
        let mut base = 0usize;
        let mut width = 1usize;
        let mut bin = 0;
        while remaining - base >= width {
            let cell = &mut self.run[group + bin];
            let p = (*cell >> 8).clamp(1, 4095);
            let bit = code(p, usize::from(known >= base + width));
            *cell += (((bit as i32 * SCALE) << 8) - *cell) >> 5;
            if bit == 0 {
                break;
            }
            base += width;
            width *= 2;
            bin = (bin + 1).min(8);
        }
        let mut high = base + (width - 1).min(remaining - base);
        while base < high {
            let mid = base + (high - base) / 2;
            if code(2048, usize::from(known > mid)) == 0 {
                high = mid;
            } else {
                base = mid + 1;
            }
        }
        base
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut result = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut r = index as u32;
            let mut bit = 0;
            while bit < 8 {
                r = (r >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(r & 1));
                bit += 1;
            }
            result[index] = r;
            index += 1;
        }
        result
    }
    const TABLE: [u32; 256] = table();
    !bytes.iter().fold(u32::MAX, |crc, &byte| {
        (crc >> 8) ^ TABLE[((crc as u8) ^ byte) as usize]
    })
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn pe_sections(bytes: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    if !bytes.starts_with(b"MZ") || bytes.len() < 16384 {
        return None;
    }
    let pe = le32(bytes, 60)? as usize;
    if bytes.get(pe..)?.get(..4)? != b"PE\0\0" {
        return None;
    }
    let machine = le16(bytes, pe + 4)?;
    if !matches!(machine, 0x014c | 0x8664) {
        return None;
    }
    let optional = le16(bytes, pe + 20)? as usize;
    let directories = if machine == 0x8664 { 112 } else { 96 };
    let clr = directories + 14 * 8;
    if optional >= clr + 8 && le32(bytes, pe + 24 + clr)? != 0 {
        return None;
    }
    let start = pe + 24 + optional;
    let mut sections = Vec::new();
    for i in 0..le16(bytes, pe + 6)? as usize {
        let at = start + i * 40;
        if le32(bytes, at + 36)? & 0x2000_0000 == 0 {
            continue;
        }
        let begin = le32(bytes, at + 20)? as usize;
        let len = le32(bytes, at + 16)? as usize;
        let end = begin.checked_add(len)?;
        if end > bytes.len() || begin < start + le16(bytes, pe + 6)? as usize * 40 {
            return None;
        }
        if len >= 5 {
            sections.push(begin..end);
        }
    }
    sections.sort_unstable_by_key(|s| s.start);
    if sections.is_empty() || sections.windows(2).any(|w| w[0].end > w[1].start) {
        return None;
    }
    Some(sections)
}

fn filter(bytes: &mut [u8], sections: Vec<std::ops::Range<usize>>, inverse: bool) {
    let x64 = le32(bytes, 60).and_then(|pe| le16(bytes, pe as usize + 4)) == Some(0x8664);
    let unwind = unwind_table(bytes).filter(|table| {
        sections
            .iter()
            .all(|code| code.end <= table.start || table.end <= code.start)
    });
    if let Some(table) = unwind {
        filter_unwind(&mut bytes[table], inverse);
    }
    for section in sections {
        let mut i = section.start;
        while i + 4 < section.end {
            if matches!(bytes[i], 0xe8 | 0xe9) {
                move_displacement(bytes, i + 1, i + 5, 7, inverse);
                i += 5;
            } else if x64
                && i + 6 < section.end
                && matches!(bytes[i], 0x40..=0x4f)
                && matches!(
                    bytes[i + 1],
                    0x8b | 0x8d | 0x89 | 0x3b | 0x39 | 0x03 | 0x2b | 0xff | 0x83 | 0xc7
                )
                && bytes[i + 2] & 0xc7 == 5
            {
                let immediate = match bytes[i + 1] {
                    0x83 => 1,
                    0xc7 => 4,
                    _ => 0,
                };
                let next = (i + 7 + immediate).min(section.end);
                move_displacement(bytes, i + 3, next, 9, inverse);
                i = next;
            } else {
                i += 1;
            }
        }
    }
}

fn move_displacement(bytes: &mut [u8], operand: usize, next: usize, shift: u32, inverse: bool) {
    let value = le32(bytes, operand).unwrap();
    let sign_extend = |value: u32| ((value << shift) as i32 >> shift) as u32;
    if sign_extend(value) == value {
        // Addition modulo the signed displacement ring leaves this eligibility
        // test unchanged. The scanner skips operands even when ineligible.
        let delta = next as u32;
        let rotated = if inverse {
            value.wrapping_sub(delta)
        } else {
            value.wrapping_add(delta)
        };
        bytes[operand..operand + 4].copy_from_slice(&sign_extend(rotated).to_le_bytes());
    }
}

fn unwind_table(bytes: &[u8]) -> Option<std::ops::Range<usize>> {
    let pe = le32(bytes, 60)? as usize;
    if le16(bytes, pe + 4)? != 0x8664 {
        return None;
    }
    let start = pe + 24;
    let optional = le16(bytes, pe + 20)? as usize;
    const EXCEPTION: usize = 112 + 3 * 8;
    if optional < EXCEPTION + 8 || le32(bytes, start + 108)? < 4 {
        return None;
    }
    let rva = le32(bytes, start + EXCEPTION)?;
    let size = le32(bytes, start + EXCEPTION + 4)? as usize;
    if rva == 0 || size < 12 || size % 12 != 0 {
        return None;
    }
    let count = le16(bytes, pe + 6)? as usize;
    let header_end = start + optional + count * 40;
    for i in 0..count {
        let section = start + optional + i * 40;
        let address = le32(bytes, section + 12)?;
        let length = le32(bytes, section + 16)? as usize;
        let offset = le32(bytes, section + 20)? as usize;
        if let Some(delta) = rva.checked_sub(address) {
            let delta = delta as usize;
            if delta.checked_add(size)? <= length && offset >= header_end {
                let begin = offset.checked_add(delta)?;
                let end = begin.checked_add(size)?;
                return (end <= bytes.len()).then_some(begin..end);
            }
        }
    }
    None
}

fn filter_unwind(table: &mut [u8], inverse: bool) {
    if inverse {
        planes(table, 12, true);
    }
    let mut previous = (0u32, 0u32);
    for entry in table.chunks_exact_mut(12) {
        let mut begin = le32(entry, 0).unwrap();
        let mut end = le32(entry, 4).unwrap();
        let mut info = le32(entry, 8).unwrap();
        if inverse {
            begin = begin.wrapping_add(previous.0);
            end = end.wrapping_add(begin);
            info = info.wrapping_add(previous.1);
            entry[..4].copy_from_slice(&begin.to_le_bytes());
            entry[4..8].copy_from_slice(&end.to_le_bytes());
            entry[8..].copy_from_slice(&info.to_le_bytes());
        } else {
            entry[..4].copy_from_slice(&begin.wrapping_sub(previous.0).to_le_bytes());
            entry[4..8].copy_from_slice(&end.wrapping_sub(begin).to_le_bytes());
            entry[8..].copy_from_slice(&info.wrapping_sub(previous.1).to_le_bytes());
        }
        previous = (begin, info);
    }
    if !inverse {
        planes(table, 12, false);
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

struct Font {
    glyf: std::ops::Range<usize>,
    loca: usize,
    count: usize,
    wide: bool,
    hmtx: std::ops::Range<usize>,
    metrics: usize,
    kern: std::ops::Range<usize>,
    hdmx: std::ops::Range<usize>,
}

fn font_at(bytes: &[u8], base: usize) -> Option<(usize, Font)> {
    if be32(bytes, base)? != 0x0001_0000 {
        return None;
    }
    let tables = be16(bytes, base + 4)? as usize;
    if !(1..=256).contains(&tables) {
        return None;
    }
    let directory_end = base + 12 + 16 * tables;
    let mut end = directory_end - base;
    let mut locations: [_; 7] = std::array::from_fn(|_| 0..0);
    let mut ranges = Vec::with_capacity(tables);
    for i in 0..tables {
        let at = base + 12 + i * 16;
        let start = be32(bytes, at + 8)? as usize;
        let len = be32(bytes, at + 12)? as usize;
        let stop = start.checked_add(len)?;
        if start < directory_end - base || stop > bytes.len() - base {
            return None;
        }
        end = end.max(stop);
        if len != 0 {
            ranges.push(start..stop);
        }
        for (j, tag) in [
            b"glyf", b"loca", b"head", b"hmtx", b"hhea", b"kern", b"hdmx",
        ]
        .into_iter()
        .enumerate()
        {
            if bytes.get(at..at + 4)? == tag {
                locations[j] = base + start..base + stop;
            }
        }
    }
    ranges.sort_unstable_by_key(|table| table.start);
    let [glyf, loca, head, hmtx, hhea, kern, hdmx] = locations;
    if glyf.is_empty() || head.len() < 54 || ranges.windows(2).any(|w| w[0].end > w[1].start) {
        return None;
    }
    let (wide, stride) = match be16(bytes, head.start + 50)? {
        0 => (false, 2),
        1 => (true, 4),
        _ => return None,
    };
    if loca.len() < 2 * stride || loca.len() % stride != 0 || loca.len() / stride > 65536 {
        return None;
    }
    let font = Font {
        glyf,
        loca: loca.start,
        count: loca.len() / stride - 1,
        wide,
        metrics: if hhea.len() >= 36 {
            be16(bytes, hhea.start + 34)? as usize
        } else {
            0
        },
        hmtx,
        kern,
        hdmx,
    };
    Some((base + end.next_multiple_of(4), font))
}

impl Font {
    fn offset(&self, bytes: &[u8], glyph: usize) -> usize {
        if self.wide {
            be32(bytes, self.loca + 4 * glyph).unwrap() as usize
        } else {
            2 * be16(bytes, self.loca + 2 * glyph).unwrap() as usize
        }
    }

    fn metrics_filter(&self, bytes: &mut [u8], inverse: bool) {
        let stride = if self.wide { 4 } else { 2 };
        let loca = &mut bytes[self.loca..self.loca + (self.count + 1) * stride];
        if inverse {
            planes(loca, stride, true);
        }
        let mut previous = 0u32;
        for field in loca.chunks_exact_mut(stride) {
            let word = if self.wide {
                be32(field, 0).unwrap()
            } else {
                be16(field, 0).unwrap() as u32
            };
            let adjusted = if inverse {
                word.wrapping_add(previous)
            } else {
                word.wrapping_sub(previous)
            };
            previous = if inverse { adjusted } else { word };
            let value = adjusted.to_be_bytes();
            field.copy_from_slice(&value[4 - stride..]);
        }
        if !inverse {
            planes(loca, stride, false);
        }
        if self.metrics != 0 && self.metrics <= self.count && self.metrics * 4 <= self.hmtx.len() {
            let hmtx = &mut bytes[self.hmtx.clone()];
            let (long, short) = hmtx.split_at_mut(self.metrics * 4);
            planes(long, 4, inverse);
            if short.len() % 2 == 0 {
                planes(short, 2, inverse);
            }
        }
        let kern = &mut bytes[self.kern.clone()];
        if be16(kern, 0) == Some(0) {
            let mut at = 4;
            for _ in 0..be16(kern, 2).unwrap_or(0) {
                let Some(size) = be16(kern, at + 2) else {
                    break;
                };
                let end = at + size as usize;
                let Some(table) = kern.get_mut(at..end) else {
                    break;
                };
                if table.len() < 6 {
                    break;
                }
                if table[4] == 0 && table.len() >= 14 {
                    let count = be16(table, 6).unwrap() as usize;
                    if let Some(pairs) = table.get_mut(14..14 + count * 6) {
                        kern_pairs(pairs, inverse);
                    }
                }
                at = end;
            }
        }
        let hdmx = &mut bytes[self.hdmx.clone()];
        if be16(hdmx, 0) == Some(0) {
            let records = be16(hdmx, 2).unwrap_or(0) as usize;
            let width = be32(hdmx, 4).unwrap_or(0) as usize;
            let data = width
                .checked_mul(records)
                .and_then(|size| 8usize.checked_add(size))
                .and_then(|end| hdmx.get_mut(8..end));
            if let Some(data) = data.filter(|_| width >= 2 + self.count) {
                let mut previous = vec![0; self.count];
                let mut previous_size = 0;
                for record in data.chunks_exact_mut(width) {
                    let size = u32::from(record[0]);
                    for (width, prev) in record[2..2 + self.count].iter_mut().zip(&mut previous) {
                        let prediction = if previous_size != 0 {
                            ((u32::from(*prev) * size + previous_size / 2) / previous_size) as u8
                        } else {
                            0
                        };
                        if inverse {
                            *width = width.wrapping_add(prediction);
                            *prev = *width;
                        } else {
                            *prev = *width;
                            *width = width.wrapping_sub(prediction);
                        }
                    }
                    previous_size = size;
                }
            }
        }
    }
}

fn planes(data: &mut [u8], stride: usize, inverse: bool) {
    let source = data.to_vec();
    let rows = data.len() / stride;
    for row in 0..rows {
        for col in 0..stride {
            let planar = col * rows + row;
            let interleaved = row * stride + col;
            if inverse {
                data[interleaved] = source[planar];
            } else {
                data[planar] = source[interleaved];
            }
        }
    }
}

fn kern_pairs(pairs: &mut [u8], inverse: bool) {
    if inverse {
        planes(pairs, 6, true);
    }
    let mut previous = (0u16, 0u16);
    for pair in pairs.chunks_exact_mut(6) {
        let mut left = be16(pair, 0).unwrap();
        let mut right = be16(pair, 2).unwrap();
        if inverse {
            left = left.wrapping_add(previous.0);
            if left == previous.0 {
                right = right.wrapping_add(previous.1);
            }
            pair[..2].copy_from_slice(&left.to_be_bytes());
            pair[2..4].copy_from_slice(&right.to_be_bytes());
        } else {
            pair[..2].copy_from_slice(&left.wrapping_sub(previous.0).to_be_bytes());
            if left == previous.0 {
                pair[2..4].copy_from_slice(&right.wrapping_sub(previous.1).to_be_bytes());
            }
        }
        previous = (left, right);
    }
    if !inverse {
        planes(pairs, 6, false);
    }
}

// Keep the point flags in the first lane. They identify the width of every
// coordinate, so no per-glyph lengths or separate side information are needed.
struct Glyph {
    header: usize,
    flags_end: usize,
    points: usize,
    lanes: [usize; 6],
}

fn each_flag(
    bytes: &[u8],
    start: usize,
    points: usize,
    mut use_flag: impl FnMut(u8, usize),
) -> Option<usize> {
    let mut at = start;
    let mut left = points;
    while left != 0 {
        let flag = *bytes.get(at)?;
        at += 1;
        let repeat = if flag & 8 == 0 {
            1
        } else {
            let extra = *bytes.get(at)? as usize;
            at += 1;
            extra + 1
        };
        left = left.checked_sub(repeat)?;
        use_flag(flag, repeat);
    }
    Some(at)
}

fn coordinate_width(flag: u8, axis: usize) -> usize {
    if flag & (2 << axis) != 0 {
        1
    } else if flag & (16 << axis) == 0 {
        2
    } else {
        0
    }
}

impl Glyph {
    fn read(bytes: &[u8], len: usize, contours: i16) -> Option<Self> {
        if contours <= 0 {
            return Some(Self {
                header: 0,
                flags_end: 0,
                points: 0,
                lanes: [0; 6],
            });
        }
        let lengths = 2 * contours as usize;
        let points = be16(bytes, lengths - 2)? as usize + 1;
        let header = lengths + 2 + be16(bytes, lengths)? as usize;
        if header > len {
            return None;
        }
        let mut lanes = [0; 6];
        let flags_end = each_flag(bytes, header, points, |flag, repeat| {
            for axis in 0..2 {
                match coordinate_width(flag, axis) {
                    1 => lanes[axis * 3] += repeat,
                    2 => {
                        lanes[axis * 3 + 1] += repeat;
                        lanes[axis * 3 + 2] += repeat;
                    }
                    _ => {}
                }
            }
        })?;
        if flags_end + lanes.iter().sum::<usize>() > len {
            return None;
        }
        Some(Self {
            header,
            flags_end,
            points,
            lanes,
        })
    }
}

fn font_plan(
    bytes: &[u8],
    font: &Font,
    inverse: bool,
    header_bytes: usize,
) -> Option<(Vec<Glyph>, [usize; 6])> {
    let mut total = [0; 6];
    let mut plans = Vec::with_capacity(font.count);
    let data = &bytes[font.glyf.clone()];
    let mut offset = font.offset(bytes, 0);
    let mut header = offset;
    let mut prefix = offset + header_bytes;
    for i in 1..=font.count {
        let next = font.offset(bytes, i);
        let len = next.checked_sub(offset)?;
        let has_header = usize::from(len >= 10) * 10;
        let contours = if has_header != 0 {
            let at = if inverse { header } else { offset };
            be16(data, at)? as i16
        } else {
            0
        };
        let start = if inverse { prefix } else { offset + has_header };
        let len = len - has_header;
        let plan = Glyph::read(data.get(start..start.checked_add(len)?)?, len, contours)?;
        for (all, glyph) in total.iter_mut().zip(plan.lanes) {
            *all += glyph;
        }
        prefix += len - plan.lanes.iter().sum::<usize>();
        header += has_header;
        plans.push(plan);
        offset = next;
    }
    Some((plans, total))
}

fn font_filter(bytes: &mut [u8], inverse: bool) -> Option<bool> {
    let mut base = 0;
    let mut changed = false;
    while let Some((next, font)) = font_at(bytes, base) {
        if inverse {
            font.metrics_filter(bytes, true);
        }
        let end = font.offset(bytes, font.count);
        let begin = font.offset(bytes, 0);
        if end > font.glyf.len() || begin > end {
            return None;
        }
        let mut header_bytes = 0;
        let mut previous = begin;
        for i in 1..=font.count {
            let next = font.offset(bytes, i);
            header_bytes += usize::from(next.checked_sub(previous)? >= 10) * 10;
            previous = next;
        }
        let header_area = font.glyf.start + begin..font.glyf.start + begin + header_bytes;
        if inverse {
            planes(&mut bytes[header_area.clone()], 10, true);
        }
        let (plans, total) = font_plan(bytes, &font, inverse, header_bytes)?;
        let mut header = begin;
        let mut prefix = begin + header_bytes;
        let mut lanes = [0; 6];
        let mut next_lane = end - total.iter().sum::<usize>();
        for (start, len) in lanes.iter_mut().zip(total) {
            *start = next_lane;
            next_lane += len;
        }
        let input = &bytes[font.glyf.clone()];
        let mut output = input.to_vec();
        for (i, plan) in plans.into_iter().enumerate() {
            let mut start = font.offset(bytes, i);
            let end = font.offset(bytes, i + 1);
            if end - start >= 10 {
                let (from, to) = if inverse {
                    (header, start)
                } else {
                    (start, header)
                };
                output[to..to + 10].copy_from_slice(&input[from..from + 10]);
                start += 10;
                header += 10;
            }
            let size = end - start;
            let data = plan.lanes.iter().sum::<usize>();
            let (from, to) = if inverse {
                (prefix, start)
            } else {
                (start, prefix)
            };
            output[to..to + plan.flags_end].copy_from_slice(&input[from..from + plan.flags_end]);
            let pad = size - plan.flags_end - data;
            let pos = if inverse {
                to + plan.flags_end + data
            } else {
                to + plan.flags_end
            };
            let src = if inverse {
                from + plan.flags_end
            } else {
                from + plan.flags_end + data
            };
            output[pos..pos + pad].copy_from_slice(&input[src..src + pad]);
            let mut original = start + plan.flags_end;
            for axis in 0..2 {
                each_flag(input, from + plan.header, plan.points, |flag, repeat| {
                    let width = coordinate_width(flag, axis);
                    for _ in 0..repeat {
                        for i in 0..width {
                            let lane = &mut lanes[axis * 3 + if width == 1 { 0 } else { i + 1 }];
                            if inverse {
                                output[original] = input[*lane];
                            } else {
                                output[*lane] = input[original];
                            }
                            original += 1;
                            *lane += 1;
                        }
                    }
                })?;
            }
            prefix += size - data;
        }
        bytes[font.glyf.clone()].copy_from_slice(&output);
        if !inverse {
            planes(&mut bytes[header_area], 10, false);
            font.metrics_filter(bytes, false);
        }
        changed |= total.iter().any(|&len| len != 0);
        base = next;
    }
    Some(changed)
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn word_runs(src: &[u8]) -> impl Iterator<Item = (bool, &[u8])> {
    src.chunk_by(|&a, &b| word_byte(a) == word_byte(b))
        .map(|word| (word_byte(word[0]), word))
}

fn word_filter(src: &[u8]) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    if !(4096..=WORD_LIMIT).contains(&src.len())
        || !src
            .iter()
            .take(4096)
            .all(|&b| b >= 32 || matches!(b, b'\t' | b'\r' | b'\n'))
        || std::str::from_utf8(src).is_err()
    {
        return None;
    }
    let mut counts = HashMap::new();
    for (is_word, word) in word_runs(src) {
        if is_word && (3..=48).contains(&word.len()) {
            // A fixed entry cap bounds memory even for large generated sources.
            if counts.len() < 16_384 {
                *counts.entry(word).or_insert(0usize) += 1;
            } else if let Some(count) = counts.get_mut(word) {
                *count += 1;
            }
        }
    }
    let mut ranks = counts
        .into_iter()
        .filter(|&(word, n)| n >= 4 && (word.len() - 2) * n > word.len() + 1)
        .collect::<Vec<_>>();
    ranks.sort_unstable_by(|&(a, an), &(b, bn)| {
        ((b.len() - 1) * bn)
            .cmp(&((a.len() - 1) * an))
            .then_with(|| a.cmp(b))
    });
    ranks.truncate(382);
    let mut filtered = Vec::new();
    filtered.extend_from_slice(&(ranks.len() as u16).to_le_bytes());
    let mut ids = HashMap::with_capacity(ranks.len());
    for (index, (word, _)) in ranks.into_iter().enumerate() {
        filtered.push(word.len() as u8);
        filtered.extend_from_slice(word);
        ids.insert(word, index);
    }
    for (is_word, word) in word_runs(src) {
        if let Some(&i) = is_word.then(|| ids.get(word)).flatten() {
            if i < 126 {
                filtered.push(128 + i as u8);
            } else {
                filtered.extend_from_slice(&[254, (i - 126) as u8]);
            }
        } else {
            for &byte in word {
                if byte >= 128 {
                    filtered.push(255);
                }
                filtered.push(byte);
            }
        }
    }
    (filtered.len() < src.len() - src.len() / 8).then_some(filtered)
}

fn restore_words(data: &[u8], expected: usize) -> Option<Vec<u8>> {
    let count = le16(data, 0)? as usize;
    if !(1..=382).contains(&count) {
        return None;
    }
    let mut words = Vec::with_capacity(count);
    let mut rest = data.get(2..)?;
    for _ in 0..count {
        let (&len, after) = rest.split_first()?;
        if !(3..=48).contains(&len) {
            return None;
        }
        let (word, after) = after.split_at_checked(len as usize)?;
        words.push(word);
        rest = after;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(expected).ok()?;
    while let Some((&byte, after)) = rest.split_first() {
        let mut value = byte;
        rest = after;
        let item = match byte {
            0..=127 => std::slice::from_ref(&value),
            128..=253 => words.get(byte as usize - 128)?,
            254 => {
                let (&id, after) = rest.split_first()?;
                rest = after;
                words.get(126 + id as usize)?
            }
            255 => {
                let (&literal, after) = rest.split_first()?;
                value = literal;
                rest = after;
                std::slice::from_ref(&value)
            }
        };
        if item.len() > expected - out.len() {
            return None;
        }
        out.extend_from_slice(item);
    }
    (out.len() == expected).then_some(out)
}

fn pack<const FULL: bool>(src: &[u8], writer: &mut RangeWriter, mode: u8) -> bool {
    let mut model = Model::new(src.len(), FULL, mode);
    let mut pos = 0;
    while pos < src.len() {
        model.matcher.start(model.history, &src[..pos]);
        if model.matcher.length >= 12 {
            let origin = model.matcher.origin;
            let length = src[origin..]
                .iter()
                .zip(&src[pos..])
                .take_while(|(a, b)| a == b)
                .count();
            model.run_length(src.len() - pos, length, |p, bit| writer.bit(p, bit));
            for _ in 0..length {
                let actual = src[pos];
                model.observe(actual, actual);
                pos += 1;
                model.matcher.start(model.history, &src[..pos]);
            }
            if pos == src.len() {
                break;
            }
        }
        let predicted = src[model.matcher.origin];
        let actual = src[pos];
        model.symbol::<FULL>(pos, actual, predicted, |p, bit| writer.bit(p, bit));
        model.observe(actual, predicted);
        pos += 1;
        if writer.bytes.len() >= src.len() {
            return false;
        }
    }
    true
}

fn unpack<const FULL: bool>(
    len: usize,
    reader: &mut RangeReader<'_>,
    mode: u8,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| "CMX1 output allocation failed")?;
    let mut model = Model::new(len, FULL, mode);
    while out.len() < len {
        model.matcher.start(model.history, &out);
        if model.matcher.length >= 12 {
            let length = model.run_length(len - out.len(), 0, |p, _| reader.bit(p));
            for _ in 0..length {
                let actual = out[model.matcher.origin];
                model.observe(actual, actual);
                out.push(actual);
                model.matcher.start(model.history, &out);
            }
            if out.len() == len {
                break;
            }
        }
        let predicted = out.get(model.matcher.origin).copied().unwrap_or(0);
        let actual = model.symbol::<FULL>(out.len(), 0, predicted, |p, _| reader.bit(p));
        model.observe(actual, predicted);
        out.push(actual);
        if reader.truncated {
            return Err("truncated CMX1 range stream".into());
        }
    }
    if reader.truncated || !reader.rest.is_empty() {
        return Err("invalid CMX1 range stream length".into());
    }
    Ok(out)
}

fn compress<const FULL: bool>(input: &[u8], output: Vec<u8>, mode: u8) -> Option<Vec<u8>> {
    let mut writer = RangeWriter::new(output);
    pack::<FULL>(input, &mut writer, mode).then(|| writer.finish())
}

fn compress_parallel(input: &[u8], full: bool, mut frame: Vec<u8>) -> Option<Vec<u8>> {
    std::thread::scope(|scope| {
        let width = input.len().div_ceil(BLOCKS);
        let handles = input
            .chunks(width)
            .map(|chunk| {
                (
                    chunk,
                    scope.spawn(move || {
                        if full {
                            compress::<true>(chunk, Vec::new(), PARALLEL)
                        } else {
                            compress::<false>(chunk, Vec::new(), PARALLEL)
                        }
                    }),
                )
            })
            .collect::<Vec<_>>();
        let directory = frame.len();
        frame.resize(directory + BLOCKS * 4, 0);
        for (i, (chunk, worker)) in handles.into_iter().enumerate() {
            let compressed = worker.join().ok()?.filter(|b| b.len() < chunk.len());
            let data = compressed.as_deref().unwrap_or(chunk);
            let size = data.len() as u32 | if compressed.is_none() { 1 << 31 } else { 0 };
            frame[directory + i * 4..directory + i * 4 + 4].copy_from_slice(&size.to_le_bytes());
            frame.extend_from_slice(data);
        }
        Some(frame)
    })
}

fn decompress_parallel(payload: &[u8], len: usize, full: bool) -> Result<Vec<u8>, String> {
    let width = len.div_ceil(BLOCKS);
    let mut blocks = Vec::with_capacity(BLOCKS);
    let mut cursor = BLOCKS * 4;
    for i in 0..BLOCKS {
        let chunk_len = (len - i * width).min(width);
        let value = le32(payload, i * 4).ok_or("truncated CMX1 block directory")?;
        let raw = value >> 31 != 0;
        let stored = (value & 0x7fff_ffff) as usize;
        if (raw && stored != chunk_len) || (!raw && !(5..chunk_len).contains(&stored)) {
            return Err("invalid CMX1 block length".into());
        }
        let end = cursor
            .checked_add(stored)
            .ok_or("invalid CMX1 block offset")?;
        let block = payload.get(cursor..end).ok_or("truncated CMX1 block")?;
        blocks.push((block, chunk_len, raw));
        cursor = end;
    }
    if cursor != payload.len() {
        return Err("invalid CMX1 block directory length".into());
    }
    std::thread::scope(|scope| {
        let handles = blocks
            .into_iter()
            .map(|(block, size, raw)| {
                (
                    block,
                    (!raw).then(|| {
                        scope.spawn(move || {
                            let mut reader = RangeReader::new(block)?;
                            if full {
                                unpack::<true>(size, &mut reader, PARALLEL)
                            } else {
                                unpack::<false>(size, &mut reader, PARALLEL)
                            }
                        })
                    }),
                )
            })
            .collect::<Vec<_>>();
        let mut result = Vec::new();
        result
            .try_reserve_exact(len)
            .map_err(|_| "CMX1 output allocation failed")?;
        for (raw, handle) in handles {
            if let Some(handle) = handle {
                result.extend(handle.join().map_err(|_| "CMX1 decoder worker failed")??);
            } else {
                result.extend_from_slice(raw);
            }
        }
        Ok(result)
    })
}

/// Compress using the fast (1) or full (2) context set.
pub fn encode(src: &[u8], level: u8) -> Option<Vec<u8>> {
    let len = u32::try_from(src.len()).ok()?;
    if src.len() <= PREFIX + 9 {
        return None;
    }
    let mut mode = if level >= 2 { 2 } else { 1 };
    let filtered;
    let pe = (src.len() <= FILTER_LIMIT)
        .then(|| pe_sections(src))
        .flatten();
    let input = if let Some(sections) = pe {
        let mut bytes = src.to_vec();
        filter(&mut bytes, sections, false);
        filtered = bytes;
        mode |= FILTER;
        &filtered
    } else if src.len() <= FILTER_LIMIT && src.starts_with(&[0, 1, 0, 0]) {
        let mut bytes = src.to_vec();
        if font_filter(&mut bytes, false) == Some(true) {
            filtered = bytes;
            mode |= GLYPHS;
            &filtered
        } else {
            src
        }
    } else if let Some(data) = (mode == 2).then(|| word_filter(src)).flatten() {
        mode |= WORDS;
        filtered = data;
        &filtered
    } else {
        src
    };
    if src.starts_with(b"MZ") && (2 << 20..=FILTER_LIMIT).contains(&src.len()) {
        mode |= PARALLEL;
    }
    let mut header = Vec::with_capacity(PREFIX);
    header.extend_from_slice(MAGIC);
    header.push(mode);
    header.extend_from_slice(&len.to_le_bytes());
    header.extend_from_slice(&crc32(src).to_le_bytes());
    if mode & WORDS != 0 {
        header.extend_from_slice(&(input.len() as u32).to_le_bytes());
    }
    let full = mode & 3 == 2;
    let mut frame = if mode & PARALLEL != 0 {
        compress_parallel(input, full, header)?
    } else if full {
        compress::<true>(input, header, mode)?
    } else {
        compress::<false>(input, header, mode)?
    };
    if frame.len() + 4 >= src.len() {
        return None;
    }
    frame.extend_from_slice(&crc32(&frame).to_le_bytes());
    Some(frame)
}

/// Decode one complete frame and verify the stored stream and original bytes.
pub fn decode(b: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if b.len() < PREFIX + 9 || !b.starts_with(MAGIC) {
        return Err("invalid CMX1 header".into());
    }
    let mode = b[4];
    if mode & !(3 | FILTER | GLYPHS | PARALLEL | WORDS) != 0
        || !matches!(mode & 3, 1 | 2)
        || mode & (FILTER | GLYPHS) == FILTER | GLYPHS
    {
        return Err("invalid CMX1 mode".into());
    }
    let len = le32(b, 5).unwrap() as usize;
    if len != expected || len <= b.len() || (mode & (FILTER | GLYPHS) != 0 && len > FILTER_LIMIT) {
        return Err("invalid CMX1 original length".into());
    }
    if mode & PARALLEL != 0 && !(2 << 20..=FILTER_LIMIT).contains(&len) {
        return Err("invalid CMX1 parallel frame length".into());
    }
    let end = b.len() - 4;
    if crc32(&b[..end]) != le32(b, end).unwrap() {
        return Err("CMX1 stored CRC-32 mismatch".into());
    }
    let full = mode & 3 == 2;
    let (start, coded_len) = if mode & WORDS != 0 {
        if mode != (2 | WORDS) || len > WORD_LIMIT {
            return Err("invalid CMX1 word filter mode".into());
        }
        let coded_len = le32(b, PREFIX).ok_or("truncated CMX1 word filter length")? as usize;
        if coded_len >= len || PREFIX + 4 + 5 > end {
            return Err("invalid CMX1 word filter length".into());
        }
        (PREFIX + 4, coded_len)
    } else {
        (PREFIX, len)
    };
    let mut data = if mode & PARALLEL != 0 {
        decompress_parallel(&b[PREFIX..end], len, full)?
    } else {
        let mut reader = RangeReader::new(&b[start..end])?;
        if full {
            unpack::<true>(coded_len, &mut reader, mode)?
        } else {
            unpack::<false>(coded_len, &mut reader, mode)?
        }
    };
    if mode & FILTER != 0 {
        let sections = pe_sections(&data).ok_or("invalid CMX1 PE filter metadata")?;
        filter(&mut data, sections, true);
    } else if mode & GLYPHS != 0 && font_filter(&mut data, true) != Some(true) {
        return Err("invalid CMX1 TrueType filter metadata".into());
    } else if mode & WORDS != 0 {
        data = restore_words(&data, len).ok_or("invalid CMX1 word filter data")?;
    }
    if crc32(&data) != le32(b, 9).unwrap() {
        return Err("CMX1 original CRC-32 mismatch".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, time::Instant};

    #[test]
    fn roundtrip_and_tamper() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert!(encode(&[], 2).is_none());
        let mut src = Vec::new();
        let mut rng = 7u32;
        for i in 0..215 {
            src.extend_from_slice(b"partial context, rotating rounds / ");
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            src.extend_from_slice(&rng.to_le_bytes());
            src.extend(std::iter::repeat_n(i as u8, i % 23));
        }
        src.extend_from_within(5..4200);
        for level in [1, 2] {
            let mut frame = encode(&src, level).unwrap();
            assert_eq!(decode(&frame, src.len()).unwrap(), src);
            assert!(decode(&frame, src.len() + 1).is_err());
            assert!(decode(&frame[..frame.len() - 1], src.len()).is_err());
            let mut extra = frame.clone();
            extra.push(0);
            assert!(decode(&extra, src.len()).is_err());
            for i in 0..frame.len() {
                for bit in 0..8 {
                    frame[i] ^= 1 << bit;
                    assert!(decode(&frame, src.len()).is_err(), "byte {i}, bit {bit}");
                    frame[i] ^= 1 << bit;
                }
            }
        }
    }

    #[test]
    fn pe_filter_boundaries() {
        let original: [u8; 16] = [
            0xe8, 0xff, 0xff, 0xff, 0, 0xe9, 1, 0, 0, 255, 0xe8, 0, 0, 0, 1, 0xe8,
        ];
        let mut data = original;
        let sections = std::iter::once(0..original.len()).collect::<Vec<_>>();
        filter(&mut data, sections.clone(), false);
        assert_ne!(data, original);
        filter(&mut data, sections, true);
        assert_eq!(data, original);

        let mut executable = [0; 192];
        executable[60] = 64;
        executable[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
        executable[128..145].copy_from_slice(&[
            0x48, 0x8b, 0x05, 0xff, 0xff, 0x3f, 0, 0x4c, 0x83, 0x05, 0xff, 0xff, 0x80, 0, 0xe8,
            0xe9, 0x00,
        ]);
        let original = executable;
        let sections = std::iter::once(128..192).collect::<Vec<_>>();
        filter(&mut executable, sections.clone(), false);
        assert_ne!(&executable[131..135], &original[131..135]);
        assert_eq!(&executable[138..143], &original[138..143]);
        filter(&mut executable, sections, true);
        assert_eq!(executable, original);
    }

    #[test]
    fn parallel_blocks_and_directory() {
        let mut src = b"MZ".to_vec();
        src.extend((0..(2 << 20)).map(|i| (i % 173) as u8));
        let frame = encode(&src, 1).unwrap();
        assert_ne!(frame[4] & PARALLEL, 0);
        assert_eq!(decode(&frame, src.len()).unwrap(), src);
        let mut broken = frame;
        broken[PREFIX..PREFIX + 4].fill(0);
        let end = broken.len() - 4;
        let crc = crc32(&broken[..end]);
        broken[end..].copy_from_slice(&crc.to_le_bytes());
        assert!(decode(&broken, src.len()).is_err());
    }

    #[test]
    fn word_filter_and_unicode() {
        let text = "iteration { sequence: constant, unique_identifier: 123 }; çığı\n";
        let input = text.repeat(110);
        let filtered = word_filter(input.as_bytes()).unwrap();
        assert_eq!(
            restore_words(&filtered, input.len()).unwrap(),
            input.as_bytes()
        );
        assert!(restore_words(&filtered, input.len() - 1).is_none());
        let frame = encode(input.as_bytes(), 2).unwrap();
        assert_ne!(frame[4] & WORDS, 0);
        assert_eq!(decode(&frame, input.len()).unwrap(), input.as_bytes());
    }

    fn measure(name: &str, src: &[u8]) {
        let start = Instant::now();
        let result = encode(src, 2);
        let pack = start.elapsed().as_secs_f64();
        let Some(mut frame) = result else {
            println!("{name}: {} B, no shrink, pack {pack:.6} s", src.len());
            return;
        };
        let start = Instant::now();
        let decoded = decode(&frame, src.len()).unwrap();
        let unpack = start.elapsed().as_secs_f64();
        assert_eq!(decoded, src);
        for i in [0, frame.len() / 2, frame.len() - 1] {
            frame[i] ^= 1;
            assert!(decode(&frame, src.len()).is_err(), "{name}, byte {i}");
            frame[i] ^= 1;
        }
        println!(
            "{name}: {} -> {} B ({:.6} MiB, {:.3}%), pack {pack:.6} s, unpack {unpack:.6} s, exact",
            src.len(),
            frame.len(),
            frame.len() as f64 / 1048576.0,
            100.0 * frame.len() as f64 / src.len() as f64,
        );
    }

    fn read_group(paths: &[std::path::PathBuf]) -> Option<Vec<u8>> {
        let mut joined = Vec::new();
        for path in paths {
            match fs::read(path) {
                Ok(bytes) => joined.extend_from_slice(&bytes),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    println!("skip missing {}", path.display());
                    return None;
                }
                Err(err) => panic!("{}: {err}", path.display()),
            }
        }
        (!joined.is_empty()).then_some(joined)
    }

    #[test]
    fn real_file_benchmarks() {
        let dist = Path::new("dist/Asym-v1.0.2-Win64");
        for name in ["Asym.exe", "AsymShell.dll", "native29.dll", "asym-cli.exe"] {
            if let Some(src) = read_group(&[dist.join(name)]) {
                measure(name, &src);
            }
        }
        let mut sources = Vec::new();
        for (dir, ext) in [("src/asym-t10-opt", "rs"), ("app", "cs")] {
            let Ok(entries) = fs::read_dir(dir) else {
                println!("skip missing {dir}");
                continue;
            };
            let mut paths: Vec<_> = entries
                .map(|entry| entry.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == ext))
                .collect();
            paths.sort();
            sources.extend(paths);
        }
        if let Some(src) = read_group(&sources) {
            measure("Rust + C# source", &src);
        }
        let root = std::env::var_os("WINDIR").map(std::path::PathBuf::from);
        if let Some(root) = root {
            let paths = [
                "arial.ttf",
                "times.ttf",
                "calibri.ttf",
                "consola.ttf",
                "segoeui.ttf",
            ]
            .map(|name| root.join("Fonts").join(name));
            for path in &paths {
                if let Some(src) = read_group(std::slice::from_ref(path)) {
                    measure(path.file_name().unwrap().to_str().unwrap(), &src);
                }
            }
            if let Some(src) = read_group(&paths) {
                measure("five Windows TrueType fonts", &src);
            }
        }
        if let Some(dir) = std::env::var_os("CMX_JSON_DIR") {
            let mut paths: Vec<_> = fs::read_dir(dir)
                .expect("open CMX_JSON_DIR")
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                .collect();
            paths.sort();
            assert_eq!(paths.len(), 500, "expected 500 JSON fixtures");
            measure("500 supplied JSON files", &read_group(&paths).unwrap());
            return;
        }
        let json = (0..500)
            .flat_map(|i| {
                let mut document = format!("{{\"file\":{i},\"records\":[");
                for j in 0..30 {
                    if j != 0 {
                        document.push(',');
                    }
                    document.push_str(&format!(
                        "{{\"slot\":{j:02},\"kind\":\"config\",\"active\":true,\"name\":\"desktop-default-profile\",\"mode\":\"balanced\",\"retry\":3}}"
                    ));
                }
                document.push_str("]}\n");
                document.into_bytes()
            })
            .collect::<Vec<_>>();
        measure("500 generated JSON files", &json);
    }
}
