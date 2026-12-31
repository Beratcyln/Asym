//! Lossless recoding of 8-bit baseline and progressive DCT JPEGs.
//!
//! Baseline JPG2 stores prefix and suffix lengths, the JPEG prefix through
//! SOS and suffix after the scan, range-coded blocks and restart/padding
//! information, and a CRC-32. Spatial baseline streams begin with a zero
//! legacy prefix length and version 3, and can flag a compressed prefix.
//! Progressive streams reserve a zero prefix length, followed by a version,
//! marker stream size and marker bytes, range-coded coefficient planes and
//! scan corrections, and a CRC-32. The high two marker length bits select
//! raw, LZ, LZ with range coding or, from version 2, separated hexadecimal
//! identifiers. Lengths and checksum are little-endian.

pub const MAGIC: &[u8; 4] = b"JPG2";

pub fn is_jpeg_header(d: &[u8]) -> bool {
    d.len() >= 1024 && d.starts_with(b"\xff\xd8\xff")
}

type Block = [i16; 64];
const MIXED_LIMIT: usize = 36;
const BASELINE_VERSION: u8 = 3;
const PACKED_PREFIX: u32 = 1 << 31;
const BASELINE_PREFIX_SIZE: u32 = PACKED_PREFIX - 1;

#[derive(Clone, Copy)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    q: usize,
    dc: usize,
    ac: usize,
    edge_weights: [i32; 7],
    mixed_weights: [[i32; 4]; MIXED_LIMIT],
    quant: [u8; 64],
}

impl Default for Component {
    fn default() -> Self {
        Self {
            id: 0,
            h: 0,
            v: 0,
            q: 0,
            dc: 0,
            ac: 0,
            edge_weights: [0; 7],
            mixed_weights: [[0; 4]; MIXED_LIMIT],
            quant: [0; 64],
        }
    }
}

struct Huffman {
    fast: [u16; 1024],
    codes: [(u16, u8); 256],
    ends: [u32; 17],
    starts: [u32; 17],
    offsets: [usize; 17],
    symbols: [u8; 256],
}

impl Huffman {
    fn new(counts: &[u8], values: &[u8], ac: bool, progressive: bool) -> Option<Self> {
        let mut table = Self {
            fast: [0; 1024],
            codes: [(0, 0); 256],
            ends: [0; 17],
            starts: [0; 17],
            offsets: [0; 17],
            symbols: [0; 256],
        };
        let mut code = 0;
        let mut offset = 0;
        for (i, &count) in counts.iter().enumerate() {
            let len = i + 1;
            let end = code + u32::from(count);
            // JPEG reserves the all-ones code for padding.
            if end >= 1 << len {
                return None;
            }
            table.starts[len] = code;
            table.ends[len] = end;
            table.offsets[len] = offset;
            for current in code..end {
                let sym = *values.get(offset)?;
                let size = sym & 15;
                if table.codes[sym as usize].1 != 0
                    || if ac {
                        !progressive && (size > 10 || (size == 0 && sym != 0 && sym != 0xf0))
                    } else {
                        sym > if progressive { 15 } else { 11 }
                    }
                {
                    return None;
                }
                table.codes[sym as usize] = (current as u16, len as u8);
                table.symbols[offset] = sym;
                if len <= 10 {
                    let start = (current as usize) << (10 - len);
                    table.fast[start..start + (1 << (10 - len))]
                        .fill((u16::from(sym) << 8) | len as u16);
                }
                offset += 1;
            }
            code = end << 1;
        }
        (offset != 0).then_some(table)
    }

    #[inline]
    fn read(&self, bits: &mut ScanReader<'_>) -> Option<u8> {
        if bits.fill(10) {
            let pair = self.fast[bits.peek(10) as usize];
            if pair != 0 {
                bits.count -= (pair & 255) as u8;
                return Some((pair >> 8) as u8);
            }
        }
        let (mut code, start) = if bits.count >= 10 {
            (bits.take(10)?, 11)
        } else {
            (0, 1)
        };
        for len in start..=16 {
            code = (code << 1) | bits.take(1)?;
            if code >= self.starts[len] && code < self.ends[len] {
                return Some(self.symbols[self.offsets[len] + (code - self.starts[len]) as usize]);
            }
        }
        None
    }

    #[inline]
    fn write(&self, bits: &mut ScanWriter, symbol: u8) -> Option<()> {
        let (code, len) = self.codes[symbol as usize];
        if len == 0 {
            return None;
        }
        bits.put(u32::from(code), len);
        Some(())
    }

    // Combine a symbol and its amplitude so most AC values require one write.
    #[inline]
    fn write_value(&self, bits: &mut ScanWriter, prefix: u8, value: i16) -> Option<()> {
        let size = category(value);
        let (code, len) = self.codes[(prefix | size) as usize];
        if len == 0 {
            return None;
        }
        let mask = (1u32 << size) - 1;
        let amplitude = (i32::from(value) - i32::from(value < 0)) as u32 & mask;
        if len + size <= 25 {
            bits.put((u32::from(code) << size) | amplitude, len + size);
        } else {
            bits.put(u32::from(code), len);
            bits.put(amplitude, size);
        }
        Some(())
    }
}

struct Layout {
    comps: [Component; 3],
    order: [usize; 3],
    count: usize,
    cols: usize,
    rows: usize,
    restart: usize,
    tables: [Option<Huffman>; 8],
}

fn be16(d: &[u8]) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        d.get(..2)?.try_into().ok()?,
    )))
}

fn marker(d: &[u8], at: &mut usize) -> Option<u8> {
    if *d.get(*at)? != 0xff {
        return None;
    }
    while d.get(*at) == Some(&0xff) {
        *at += 1;
    }
    let tag = *d.get(*at)?;
    *at += 1;
    Some(tag)
}

fn parse_prefix(d: &[u8]) -> Option<(Layout, usize)> {
    if !d.starts_with(b"\xff\xd8") {
        return None;
    }
    let mut layout = Layout {
        comps: [Component::default(); 3],
        order: [0; 3],
        count: 0,
        cols: 0,
        rows: 0,
        restart: 0,
        tables: std::array::from_fn(|_| None),
    };
    let (mut width, mut height) = (0, 0);
    let mut quant: [Option<[u8; 64]>; 4] = [None; 4];
    let mut at = 2;
    loop {
        let tag = marker(d, &mut at)?;
        let len = be16(d.get(at..)?)?;
        if len < 2 {
            return None;
        }
        let mut body = d.get(at + 2..at + len)?;
        at += len;
        match tag {
            0xe0..=0xef | 0xfe => {}
            0xdb => {
                while let Some((&id, rest)) = body.split_first() {
                    let values: [u8; 64] = rest.get(..64)?.try_into().ok()?;
                    if id > 3 || values.contains(&0) {
                        return None;
                    }
                    quant[usize::from(id)] = Some(values);
                    body = &rest[64..];
                }
            }
            0xc4 => read_huffman_tables(body, &mut layout.tables, false)?,
            0xdd if body.len() == 2 => layout.restart = be16(body)?,
            0xc0 if layout.count == 0 => {
                if body.first() != Some(&8) {
                    return None;
                }
                height = be16(body.get(1..)?)?;
                width = be16(body.get(3..)?)?;
                let count = usize::from(*body.get(5)?);
                if width == 0
                    || height == 0
                    || !matches!(count, 1 | 3)
                    || body.len() != 6 + count * 3
                {
                    return None;
                }
                for (i, entry) in body[6..].chunks_exact(3).enumerate() {
                    let (id, sampling, q) = (entry[0], entry[1], usize::from(entry[2]));
                    let (h, v) = (usize::from(sampling >> 4), usize::from(sampling & 15));
                    if !(1..=4).contains(&h)
                        || !(1..=4).contains(&v)
                        || q > 3
                        || layout.comps[..i].iter().any(|c| c.id == id)
                    {
                        return None;
                    }
                    layout.comps[i] = Component {
                        id,
                        h,
                        v,
                        q,
                        ..Component::default()
                    };
                }
                layout.count = count;
            }
            0xda if layout.count != 0 => {
                let count = layout.count;
                if body.len() != 4 + 2 * count
                    || usize::from(body[0]) != count
                    || body[1 + 2 * count..] != [0, 63, 0]
                {
                    return None;
                }
                for (i, entry) in body[1..1 + 2 * count].chunks_exact(2).enumerate() {
                    let index = layout.comps[..count]
                        .iter()
                        .position(|c| c.id == entry[0])?;
                    if layout.order[..i].contains(&index) || entry[1] & 0xcc != 0 {
                        return None;
                    }
                    layout.order[i] = index;
                    let comp = &mut layout.comps[index];
                    quant_weights(comp, quant[comp.q].as_ref()?);
                    comp.dc = usize::from(entry[1] >> 4);
                    comp.ac = 4 + usize::from(entry[1] & 15);
                    if layout.tables[comp.dc].is_none() || layout.tables[comp.ac].is_none() {
                        return None;
                    }
                }
                if count == 1 {
                    // A noninterleaved MCU is always a single block.
                    layout.comps[0].h = 1;
                    layout.comps[0].v = 1;
                }
                let comps = &layout.comps[..count];
                if comps.iter().map(|c| c.h * c.v).sum::<usize>() > 10 {
                    return None;
                }
                layout.cols = width.div_ceil(8 * comps.iter().map(|c| c.h).max()?);
                layout.rows = height.div_ceil(8 * comps.iter().map(|c| c.v).max()?);
                return Some((layout, at));
            }
            _ => return None,
        }
    }
}

fn read_huffman_tables(
    mut body: &[u8],
    tables: &mut [Option<Huffman>; 8],
    progressive: bool,
) -> Option<()> {
    while let Some((&id, rest)) = body.split_first() {
        if id & 0xec != 0 {
            return None;
        }
        let counts = rest.get(..16)?;
        let total: usize = counts.iter().map(|&n| usize::from(n)).sum();
        if total > 256 {
            return None;
        }
        let index = usize::from(id & 3) + if id >= 16 { 4 } else { 0 };
        tables[index] = Some(Huffman::new(
            counts,
            rest.get(16..16 + total)?,
            id >= 16,
            progressive,
        )?);
        body = &rest[16 + total..];
    }
    Some(())
}

fn quant_weights(comp: &mut Component, quant: &[u8; 64]) {
    comp.quant = *quant;
    comp.edge_weights = [
        355 * i32::from(quant[1]),
        355 * i32::from(quant[2]),
        334 * i32::from(quant[5]),
        334 * i32::from(quant[3]),
        301 * i32::from(quant[6]),
        301 * i32::from(quant[9]),
        256 * i32::from(quant[0]),
    ];
    for (k, &(indices, _)) in MIXED.iter().enumerate() {
        for (i, basis) in [256, 355, 334, 301].into_iter().enumerate() {
            comp.mixed_weights[k][i] = basis * i32::from(quant[indices[i]]);
        }
    }
}
fn valid_suffix(d: &[u8]) -> Option<()> {
    let mut at = 0;
    loop {
        match marker(d, &mut at)? {
            0xd9 => return Some(()),
            0xe0..=0xef | 0xfe | 0xdb | 0xc4 | 0xdd => {
                let len = be16(d.get(at..)?)?;
                if len < 2 {
                    return None;
                }
                d.get(at..at + len)?;
                at += len;
            }
            _ => return None,
        }
    }
}

struct ScanReader<'a> {
    src: &'a [u8],
    at: usize,
    word: u32,
    count: u8,
}

impl<'a> ScanReader<'a> {
    #[inline]
    fn fill(&mut self, n: u8) -> bool {
        while self.count < n {
            let Some(&byte) = self.src.get(self.at) else {
                return false;
            };
            if byte == 0xff {
                if self.src.get(self.at + 1) != Some(&0) {
                    return false;
                }
                self.at += 1;
            }
            self.at += 1;
            self.word = (self.word << 8) | u32::from(byte);
            self.count += 8;
        }
        true
    }

    #[inline]
    fn peek(&self, n: u8) -> u32 {
        (self.word >> (self.count - n)) & ((1 << n) - 1)
    }

    #[inline]
    fn take(&mut self, n: u8) -> Option<u32> {
        if !self.fill(n) {
            return None;
        }
        let value = self.peek(n);
        self.count -= n;
        Some(value)
    }

    #[inline]
    fn amplitude(&mut self, n: u8) -> Option<i16> {
        if n == 0 {
            return Some(0);
        }
        let value = self.take(n)? as i32;
        Some(if value < 1 << (n - 1) {
            (value + 1 - (1 << n)) as i16
        } else {
            value as i16
        })
    }

    fn block(&mut self, dc: &Huffman, ac: &Huffman, predictor: i16) -> Option<(Block, usize)> {
        let mut block = [0; 64];
        let symbol = dc.read(self)?;
        block[0] = predictor.checked_add(self.amplitude(symbol)?)?;
        let mut k = 1;
        let mut end = 0;
        while k < 64 {
            let symbol = ac.read(self)?;
            match symbol {
                0 => break,
                0xf0 => {
                    k += 16;
                    if k > 64 {
                        return None;
                    }
                }
                _ => {
                    k += usize::from(symbol >> 4);
                    *block.get_mut(k)? = self.amplitude(symbol & 15)?;
                    end = k;
                    k += 1;
                }
            }
        }
        Some((block, end))
    }

    fn padding(&mut self) -> Option<(u8, u32)> {
        let count = self.count;
        if count > 7 || self.src.get(self.at) != Some(&0xff) {
            return None;
        }
        Some((count, self.take(count)?))
    }
}

struct ScanWriter {
    dst: Vec<u8>,
    word: u32,
    count: u8,
    limit: usize,
}

impl ScanWriter {
    #[inline]
    fn put(&mut self, value: u32, n: u8) {
        self.word = (self.word << n) | value;
        self.count += n;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.word >> self.count) as u8;
            self.dst.push(byte);
            if byte == 0xff {
                self.dst.push(0);
            }
        }
    }

    fn block(
        &mut self,
        block: &Block,
        dc: &Huffman,
        ac: &Huffman,
        predictor: &mut i16,
        eob: usize,
    ) -> Option<()> {
        let delta = block[0].checked_sub(*predictor)?;
        if category(delta) > 11 {
            return None;
        }
        dc.write_value(self, 0, delta)?;
        *predictor = block[0];
        let mut run = 0;
        for &value in &block[1..=eob] {
            if value == 0 {
                run += 1;
                continue;
            }
            while run >= 16 {
                ac.write(self, 0xf0)?;
                run -= 16;
            }
            ac.write_value(self, run << 4, value)?;
            run = 0;
        }
        if eob != 63 {
            ac.write(self, 0)?;
        }
        (self.dst.len() <= self.limit).then_some(())
    }
}

#[inline]
fn category(value: i16) -> u8 {
    (16 - value.unsigned_abs().leading_zeros()) as u8
}

const TOP: u32 = 1 << 24;

trait Binary {
    const ENCODE: bool;

    fn split(&mut self, p: u32, value: bool) -> bool;

    fn healthy(&self) -> bool {
        true
    }

    #[inline]
    fn adapt(&mut self, p: &mut u16, value: bool, rate: u32) -> bool {
        let old = u32::from(*p);
        let bit = self.split(old, value);
        *p = if bit {
            old - (old >> rate)
        } else {
            old + ((4096 - old) >> rate)
        } as u16;
        bit
    }

    #[inline]
    fn mix(&mut self, first: &mut u16, second: &mut u16, value: bool, rate: u32) -> bool {
        self.mix_weighted(first, second, value, rate, 16).0
    }

    #[inline]
    fn mix_weighted(
        &mut self,
        first: &mut u16,
        second: &mut u16,
        value: bool,
        rate: u32,
        weight: i32,
    ) -> (bool, i32) {
        let a = u32::from(*first);
        let b = u32::from(*second);
        let difference = a as i32 - b as i32;
        let prediction = b as i32 + ((difference * weight) >> 5);
        let bit = self.split(prediction as u32, value);
        let target = if bit { 0i32 } else { 4096 };
        let rounded_target = target + (1 << (rate - 1));
        *first = (a as i32 + ((rounded_target - a as i32) >> rate)) as u16;
        *second = (b as i32 + ((rounded_target - b as i32) >> rate)) as u16;
        (bit, (target - prediction) * difference)
    }

    #[inline]
    fn uniform(&mut self, n: u8, value: u32) -> u32 {
        let mut decoded = 0;
        for shift in (0..n).rev() {
            decoded = (decoded << 1) | u32::from(self.split(2048, value >> shift & 1 != 0));
        }
        decoded
    }
}

struct RangeWriter {
    low: u64,
    range: u32,
    cache: u8,
    pending: usize,
    dst: Vec<u8>,
}

impl RangeWriter {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            cache: 0,
            pending: 1,
            dst: Vec::new(),
        }
    }

    #[inline]
    fn shift(&mut self) {
        let low = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if low < 0xff00_0000 || carry != 0 {
            self.dst.push(self.cache.wrapping_add(carry));
            if self.pending > 1 {
                self.dst
                    .resize(self.dst.len() + self.pending - 1, 255u8.wrapping_add(carry));
            }
            self.cache = (low >> 24) as u8;
            self.pending = 0;
        }
        self.pending += 1;
        self.low = u64::from(low << 8);
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift();
        }
        self.dst
    }
}

impl Binary for RangeWriter {
    const ENCODE: bool = true;

    #[inline]
    fn split(&mut self, p: u32, value: bool) -> bool {
        let bound = (self.range >> 12) * p;
        if value {
            self.low += u64::from(bound);
            self.range -= bound;
        } else {
            self.range = bound;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
        value
    }
}

struct RangeReader<'a> {
    src: &'a [u8],
    at: usize,
    code: u32,
    range: u32,
}

impl<'a> RangeReader<'a> {
    fn new(src: &'a [u8]) -> Option<Self> {
        if src.first() != Some(&0) {
            return None;
        }
        let code = u32::from_be_bytes(src.get(1..5)?.try_into().ok()?);
        (code < u32::MAX).then_some(Self {
            src,
            at: 5,
            code,
            range: u32::MAX,
        })
    }
}

impl Binary for RangeReader<'_> {
    const ENCODE: bool = false;

    fn healthy(&self) -> bool {
        self.at <= self.src.len() && self.code < self.range
    }

    #[inline]
    fn split(&mut self, p: u32, _: bool) -> bool {
        let bound = (self.range >> 12) * p;
        let bit = self.code >= bound;
        self.code -= if bit { bound } else { 0 };
        self.range = if bit { self.range - bound } else { bound };
        while self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.src.get(self.at).copied().unwrap_or(0));
            self.at += 1;
        }
        bit
    }
}

#[derive(Clone, Copy)]
struct Neighbor {
    block: Block,
    eob: u8,
    delta: i16,
    nonzeros: u8,
}

const EMPTY: Neighbor = Neighbor {
    block: [0; 64],
    eob: 0,
    delta: 0,
    nonzeros: 0,
};

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const fn parents() -> [usize; 64] {
    let mut parent = [0; 64];
    let mut k = 3;
    while k < 64 {
        let x = ZIGZAG[k] % 8;
        let y = ZIGZAG[k] / 8;
        let target = (y * 2).div_ceil(3) * 8 + (x * 2).div_ceil(3);
        let mut i = 1;
        while i < k {
            if ZIGZAG[i] == target {
                parent[k] = i;
                break;
            }
            i += 1;
        }
        k += 1;
    }
    parent
}

const PARENTS: [usize; 64] = parents();

const SEEN_SCALE: [usize; 64] = {
    let mut scale = [0; 64];
    let mut k = 1;
    while k < 64 {
        scale[k] = 16_384usize.div_ceil(k);
        k += 1;
    }
    scale
};

// AC coefficients off the two axes can use the same boundary prediction
// in the one-dimensional spectrum along a shared edge.
const fn mixed_plan() -> [([usize; 4], bool); MIXED_LIMIT] {
    let mut plan = [([0; 4], false); MIXED_LIMIT];
    let mut k = 1;
    while k < plan.len() {
        let x = ZIGZAG[k] % 8;
        let y = ZIGZAG[k] / 8;
        if x != 0 && y != 0 {
            let vertical = y < x;
            let mut n = 0;
            while n < 4 {
                let coordinate = if vertical { n * 8 + x } else { y * 8 + n };
                let mut i = 0;
                while ZIGZAG[i] != coordinate {
                    i += 1;
                }
                plan[k].0[n] = i;
                n += 1;
            }
            plan[k].1 = vertical;
        }
        k += 1;
    }
    plan
}

const MIXED: [([usize; 4], bool); MIXED_LIMIT] = mixed_plan();

const EDGE_LINES: [([usize; 8], bool, usize); 64] = {
    let mut plan = [([0; 8], false, 0); 64];
    let mut inverse = [0; 64];
    let mut k = 0;
    while k < 64 {
        inverse[ZIGZAG[k]] = k;
        k += 1;
    }
    k = 1;
    while k < 64 {
        let x = ZIGZAG[k] % 8;
        let y = ZIGZAG[k] / 8;
        let vertical = x == 0 || (y != 0 && y < x);
        let mut n = 0;
        while n < 8 {
            plan[k].0[n] = inverse[if vertical { n * 8 + x } else { y * 8 + n }];
            n += 1;
        }
        plan[k].1 = vertical;
        plan[k].2 = if vertical { y } else { x };
        k += 1;
    }
    plan
};

// Cache each facing spectrum once and accumulate the current spectrum as
// coefficients become known in zigzag order.
#[derive(Default)]
struct EdgeProjection {
    near: [[i64; 8]; 2],
    far: [[i64; 8]; 2],
    ready: [u8; 2],
}

impl EdgeProjection {
    const BASIS: [i64; 8] = [256, 355, 334, 301, 256, 201, 139, 71];

    #[inline]
    fn add(&mut self, k: usize, value: i16, comp: &Component) {
        let x = ZIGZAG[k] % 8;
        let y = ZIGZAG[k] / 8;
        let physical = i64::from(value) * i64::from(comp.quant[k]);
        self.near[0][y] += physical * Self::BASIS[x];
        self.near[1][x] += physical * Self::BASIS[y];
    }

    #[inline]
    fn predict(
        &mut self,
        k: usize,
        left: &Neighbor,
        top: &Neighbor,
        comp: &Component,
    ) -> (i64, u64, i16) {
        let (line, vertical, normal) = EDGE_LINES[k];
        let axis = usize::from(vertical);
        let offset = if vertical {
            ZIGZAG[k] % 8
        } else {
            ZIGZAG[k] / 8
        };
        let edge = if vertical { top } else { left };
        if self.ready[axis] & (1 << offset) == 0 {
            let mut far = 0;
            for (n, index) in line.into_iter().enumerate() {
                let weight = Self::BASIS[n] * i64::from(comp.quant[index]);
                let value = i64::from(edge.block[index]) * weight;
                far += if n & 1 == 0 { value } else { -value };
            }
            self.far[axis][offset] = far;
            self.ready[axis] |= 1 << offset;
        }
        let estimate = self.far[axis][offset] - self.near[axis][offset];
        let scale = Self::BASIS[normal] as u64 * u64::from(comp.quant[k]);
        (estimate, scale, edge.block[k])
    }
}

fn axial_prediction(
    k: usize,
    block: &Block,
    left: &Neighbor,
    top: &Neighbor,
    w: &[i32; 7],
) -> Option<(i64, u64, usize, i16)> {
    let (axis, term, second, third, edge) = match k {
        1 => (0, 0, 5, 6, left),
        2 => (1, 0, 3, 9, top),
        3 => (1, 1, 3, 9, top),
        5 => (0, 1, 5, 6, left),
        6 => (0, 2, 5, 6, left),
        9 => (1, 2, 3, 9, top),
        _ => return None,
    };
    let first = axis + 1;
    let mut pred = (i64::from(edge.block[0]) - i64::from(block[0])) * i64::from(w[6])
        - i64::from(w[axis]) * i64::from(edge.block[first])
        + i64::from(w[axis + 2]) * i64::from(edge.block[second])
        - i64::from(w[axis + 4]) * i64::from(edge.block[third]);
    if term >= 1 {
        pred -= i64::from(w[axis]) * i64::from(block[first]);
    }
    if term == 2 {
        pred -= i64::from(w[axis + 2]) * i64::from(block[second]);
    }
    let index = axis + 2 * term;
    Some((pred, w[index] as u64, index, edge.block[k]))
}

#[inline]
fn mixed_prediction(
    k: usize,
    block: &Block,
    left: &Neighbor,
    top: &Neighbor,
    comp: &Component,
) -> Option<(i64, u64, i16)> {
    let (indices, vertical) = *MIXED.get(k)?;
    if indices[0] == 0 {
        return None;
    }
    let edge = if vertical { top } else { left };
    let w = comp.mixed_weights[k];
    let mut pred = i64::from(w[0])
        * (i64::from(edge.block[indices[0]]) - i64::from(block[indices[0]]))
        - i64::from(w[1]) * i64::from(edge.block[indices[1]])
        + i64::from(w[2]) * i64::from(edge.block[indices[2]])
        - i64::from(w[3]) * i64::from(edge.block[indices[3]]);
    let second = indices[1] < k;
    if second {
        pred -= i64::from(w[1]) * i64::from(block[indices[1]]);
    }
    let third = indices[2] < k;
    if third {
        pred -= i64::from(w[2]) * i64::from(block[indices[2]]);
    }
    let scale = w[1 + usize::from(second) + usize::from(third)] as u64;
    Some((pred, scale, edge.block[k]))
}

struct History {
    width: usize,
    height: usize,
    cells: Vec<Neighbor>,
}

impl History {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![EMPTY; width * height],
        }
    }

    fn neighbors(&self, x: usize, y: usize) -> (&Neighbor, &Neighbor, &Neighbor) {
        let left = if x == 0 {
            &EMPTY
        } else {
            &self.cells[y % self.height * self.width + x - 1]
        };
        let top = if y == 0 {
            &EMPTY
        } else {
            &self.cells[(y - 1) % self.height * self.width + x]
        };
        let diagonal = if x == 0 || y == 0 {
            &EMPTY
        } else {
            &self.cells[(y - 1) % self.height * self.width + x - 1]
        };
        (left, top, diagonal)
    }

    fn save(&mut self, x: usize, y: usize, neighbor: Neighbor) {
        self.cells[y % self.height * self.width + x] = neighbor;
    }
}

struct Model<const MODERN: bool> {
    eob: Vec<[u16; 64]>,
    dc: [[u16; 18]; 36],
    dc_sign: [[u16; 3]; 3],
    nz: Vec<[u16; 256]>,
    mag: Vec<[[u16; 11]; 16]>,
    sign: Vec<[u16; 9]>,
    edge_sign: [[u16; 18]; 6],
    mixed_sign: [[u16; 18]; MIXED_LIMIT],
    wide_ac: Option<[[u16; 6]; 64]>,
    spatial_nz: Vec<[u16; 1024]>,
    nz_weight: [[i16; 8]; 64],
    spatial_mag: Vec<[[u16; 11]; 32]>,
    spatial_eob: Vec<[u16; 64]>,
    spatial_sign: Vec<[u16; 18]>,
    guided_sign: Vec<[u16; 24]>,
    guide_weight: Vec<[i16; 6]>,
    guided_mag: Vec<[u16; 64]>,
    guided_exponent: Vec<[[u16; 4]; 64]>,
    residual: Vec<[u16; 64]>,
}

impl<const MODERN: bool> Model<MODERN> {
    fn new() -> Self {
        let nz: Vec<[u16; 256]> = (0..64)
            .map(|k| {
                std::array::from_fn(|context| {
                    let neighbor_pattern = context & 3;
                    let recent_zeros = (context >> 2) & 7;
                    let baseline = if k < 3 {
                        1450
                    } else if k < 10 {
                        1800
                    } else {
                        2200
                    };
                    baseline + 130 * recent_zeros as u16
                        - 200 * neighbor_pattern.count_ones() as u16
                })
            })
            .collect();
        let mag: Vec<[[u16; 11]; 16]> = (0..64)
            .map(|k| {
                std::array::from_fn(|context| {
                    let mut prob = [2048; 11];
                    let activity = (context & 7) as u16;
                    let offset = if k < 4 { 500 } else { 0 };
                    prob[0] = 3450 - activity * 325 - offset;
                    prob[1] = 3050 - activity * 210 - offset;
                    prob[2] = 2950 - activity * 175 - offset;
                    prob
                })
            })
            .collect();
        Self {
            eob: vec![[2048; 64]; 64],
            dc: [[2048; 18]; 36],
            dc_sign: [[2048; 3]; 3],
            spatial_nz: if MODERN {
                vec![[2048; 1024]; 64]
            } else {
                Vec::new()
            },
            nz_weight: [[16 << 8; 8]; 64],
            nz,
            spatial_mag: if MODERN {
                mag.iter()
                    .map(|probs| std::array::from_fn(|j| probs[j / 4]))
                    .collect()
            } else {
                Vec::new()
            },
            mag,
            sign: vec![[2048; 9]; 64],
            edge_sign: [[2048; 18]; 6],
            mixed_sign: [[2048; 18]; MIXED_LIMIT],
            wide_ac: None,
            spatial_eob: if MODERN {
                vec![[2048; 64]; 128]
            } else {
                Vec::new()
            },
            spatial_sign: if MODERN {
                vec![[2048; 18]; 64]
            } else {
                Vec::new()
            },
            guided_sign: if MODERN {
                vec![[2048; 24]; 64]
            } else {
                Vec::new()
            },
            guide_weight: if MODERN {
                vec![[16 << 8; 6]; 64]
            } else {
                Vec::new()
            },
            guided_mag: if MODERN {
                vec![[2048; 64]; 64]
            } else {
                Vec::new()
            },
            guided_exponent: if MODERN {
                vec![[[2048; 4]; 64]; 64]
            } else {
                Vec::new()
            },
            residual: if MODERN {
                vec![[2048; 64]; 64]
            } else {
                Vec::new()
            },
        }
    }

    #[inline]
    fn dc<R: Binary>(&mut self, r: &mut R, value: i16, left: i16, top: i16, gradient: u8) -> i16 {
        let ctx = if MODERN {
            usize::from(gradient.min(5) * 6 + category(left.abs_diff(top) as i16).min(5))
        } else {
            usize::from(category(left).min(5) * 6 + category(top).min(5))
        };
        let prob = &mut self.dc[ctx];
        if !r.adapt(&mut prob[0], value != 0, 5) {
            return 0;
        }
        let sign = r.adapt(
            &mut self.dc_sign[sign_class(left)][sign_class(top)],
            value < 0,
            5,
        );
        let size = category(value);
        let mut cat = 1;
        while cat < 16 && r.adapt(&mut prob[cat], usize::from(size) > cat, 5) {
            cat += 1;
        }
        let mut magnitude = 1 << (cat - 1);
        if cat >= 2 {
            magnitude |= u32::from(r.adapt(
                &mut prob[16 + (cat > 3) as usize],
                u32::from(value.unsigned_abs()) >> (cat - 2) & 1 != 0,
                5,
            )) << (cat - 2);
            magnitude |= r.uniform((cat - 2) as u8, u32::from(value.unsigned_abs()));
        }
        signed(magnitude, sign)
    }

    fn sign_prediction(&self, value: i64) -> i64 {
        if self.wide_ac.is_some() {
            value
        } else {
            // Retain the signed 32-bit prediction of existing JPG2 streams.
            i64::from(value as i32)
        }
    }

    fn block<R: Binary>(
        &mut self,
        r: &mut R,
        mut block: Block,
        end: usize,
        predictor: i16,
        neighbors: [&Neighbor; 3],
        comp: &Component,
        gradient: u8,
        guide: Option<&Block>,
    ) -> Option<Neighbor> {
        let [left, top, diagonal] = neighbors;
        let weights = &comp.edge_weights;
        let delta = if R::ENCODE {
            block[0].wrapping_sub(predictor)
        } else {
            0
        };
        let delta = self.dc(r, delta, left.delta, top.delta, gradient);
        block[0] = predictor.wrapping_add(delta);
        let mut projection = MODERN.then(EdgeProjection::default);
        if let Some(edge) = &mut projection {
            edge.add(0, block[0], comp);
        }
        let probs = &mut self.eob[usize::from(left.eob / 8) * 8 + usize::from(top.eob / 8)];
        let mut node = 1;
        let eob_activity = if let Some(guide) = guide.filter(|_| MODERN) {
            guide.iter().rposition(|&v| v != 0).unwrap_or(0) / 8
        } else {
            usize::from(category(left.block[1]).max(category(top.block[2])).min(7))
        };
        let neighbors = (usize::from(left.nonzeros) + usize::from(top.nonzeros)) / 8;
        let eob_context = neighbors * 8 + eob_activity;
        for shift in (0..6).rev() {
            let value = end >> shift & 1 != 0;
            let bit = if MODERN {
                r.mix(
                    &mut probs[node],
                    &mut self.spatial_eob[eob_context][node],
                    value,
                    5,
                )
            } else {
                r.adapt(&mut probs[node], value, 6)
            };
            node = node * 2 + usize::from(bit);
        }
        let eob = node - 64;
        let mut nonzeros = 0;
        let mut zeros: usize = 0;
        let mut prev_magnitude = 0;
        for k in 1..=eob {
            let value = block[k];
            let l = left.block[k];
            let t = top.block[k];
            let neighbor_pattern = usize::from(l != 0) + 2 * usize::from(t != 0);
            let history = if zeros == 0 {
                usize::from(prev_magnitude > 1)
            } else {
                (zeros + 1).min(7)
            };
            let future = ((eob - k) >> 3).min(3);
            let parent = PARENTS[k];
            let related = if parent == 0 {
                0
            } else {
                block[parent].unsigned_abs()
            };
            let context =
                future * 32 + history * 4 + neighbor_pattern + 128 * usize::from(related != 0);
            let early_edge = if k <= 16 {
                projection
                    .as_mut()
                    .map(|edge| edge.predict(k, left, top, comp))
            } else {
                None
            };
            let nonzero = if MODERN {
                let energy = u32::from(l.unsigned_abs())
                    + u32::from(t.unsigned_abs())
                    + u32::from(diagonal.block[k].unsigned_abs()) / 2;
                let energy = (32 - energy.leading_zeros()).min(7) as usize;
                let active = usize::from(related > 1 || prev_magnitude > 3);
                let density = if let Some(luma) = guide {
                    usize::from(category(luma[k]).min(3))
                } else {
                    ((usize::from(left.nonzeros) + usize::from(top.nonzeros)) >> 3).min(3)
                };
                let seen = (usize::from(nonzeros) * SEEN_SCALE[k] >> 11).min(7);
                let discontinuity =
                    early_edge.is_some_and(|(pred, scale, _)| pred.unsigned_abs() > 2 * scale);
                let spatial = energy * 64
                    + seen * 8
                    + density * 2
                    + active
                    + 512 * usize::from(discontinuity);
                if k == eob {
                    true
                } else {
                    let weight = &mut self.nz_weight[k][energy];
                    let (bit, correction) = r.mix_weighted(
                        &mut self.spatial_nz[k][spatial],
                        &mut self.nz[k][context],
                        value != 0,
                        4,
                        i32::from(*weight) >> 8,
                    );
                    *weight = update_weight(*weight, correction);
                    bit
                }
            } else {
                k == eob || r.adapt(&mut self.nz[k][context], value != 0, 4)
            };
            if !nonzero {
                zeros += 1;
                continue;
            }
            if MODERN {
                nonzeros += 1;
            }
            zeros = 0;
            let activity = (u32::from(l.unsigned_abs())
                + u32::from(t.unsigned_abs())
                + (prev_magnitude + u32::from(related)) / 2)
                .min(127);
            let ctx = (32 - activity.leading_zeros()) as usize;
            let full = early_edge.or_else(|| {
                projection
                    .as_mut()
                    .map(|edge| edge.predict(k, left, top, comp))
            });
            let (axial, mixed) = if !MODERN {
                (
                    axial_prediction(k, &block, left, top, weights),
                    mixed_prediction(k, &block, left, top, comp),
                )
            } else {
                (None, None)
            };
            let mag = if MODERN {
                let (pred, scale, _) = full?;
                let amplitude = pred.unsigned_abs();
                let own = u32::from(amplitude > scale)
                    + u32::from(amplitude > scale * 4)
                    + u32::from(amplitude > scale * 12);
                &mut self.spatial_mag[k][ctx * 4 + own as usize]
            } else {
                &mut self.mag[k][ctx + 8 * usize::from(eob >= 24)]
            };
            let abs = u32::from(value.unsigned_abs());
            let rate = if MODERN { 5 } else { 6 };
            let color = if MODERN { guide.map_or(0, |b| b[k]) } else { 0 };
            let guide_context = ctx * 8 + usize::from(category(color).min(7));
            let large = if MODERN && guide.is_some() {
                r.mix(
                    &mut self.guided_mag[k][guide_context],
                    &mut mag[0],
                    abs > 1,
                    5,
                )
            } else {
                r.adapt(&mut mag[0], abs > 1, rate)
            };
            let magnitude = if !large {
                1
            } else if !r.adapt(&mut mag[1], abs > 2, rate) {
                2
            } else if !r.adapt(&mut mag[2], abs > 3, rate) {
                3
            } else {
                let size = category(value);
                let mut cat = 3;
                while cat < 10 {
                    let more = usize::from(size) > cat;
                    let bit = if MODERN && color != 0 && cat < 7 {
                        r.mix(
                            &mut self.guided_exponent[k][guide_context][cat - 3],
                            &mut mag[cat],
                            more,
                            5,
                        )
                    } else {
                        r.adapt(&mut mag[cat], more, rate)
                    };
                    if !bit {
                        break;
                    }
                    cat += 1;
                }
                if let Some(wide) = self.wide_ac.as_mut().filter(|_| cat == 10) {
                    while cat < 16 && r.adapt(&mut wide[k][cat - 10], usize::from(size) > cat, 6) {
                        cat += 1;
                    }
                }
                let n = cat - 2;
                let first = usize::from(r.adapt(&mut mag[10], abs >> n & 1 != 0, 6));
                let rest = if MODERN && n >= 2 {
                    let next = n - 1;
                    let context = (cat.min(7) - 4) * 16 + ctx * 2 + first;
                    let bit = r.adapt(&mut self.residual[k][context], abs >> next & 1 != 0, 6);
                    (u32::from(bit) << next) | r.uniform(next as u8, abs)
                } else {
                    r.uniform(n as u8, abs)
                };
                (1 << (cat - 1)) | ((first as u32) << n) | rest
            };
            let (sign_prob, sign_rate) = if let Some((pred, scale, edge)) = full {
                let strength = usize::from(pred.unsigned_abs() > scale)
                    + usize::from(pred.unsigned_abs() > scale * 3);
                let ctx = strength * 6 + 3 * usize::from(pred < 0) + sign_class(edge);
                (&mut self.spatial_sign[k][ctx], 5)
            } else if let Some((pred, scale, index, edge)) = axial {
                let pred = self.sign_prediction(pred);
                let strength = if pred.unsigned_abs() > scale * 3 {
                    2
                } else if pred.unsigned_abs() > scale {
                    1
                } else {
                    0
                };
                let ctx = strength * 6 + 3 * usize::from(pred < 0) + sign_class(edge);
                (&mut self.edge_sign[index][ctx], 5)
            } else if let Some((pred, scale, edge)) = mixed {
                let pred = self.sign_prediction(pred);
                let strength = usize::from(pred.unsigned_abs() > scale)
                    + usize::from(pred.unsigned_abs() > scale * 3);
                let ctx = strength * 6 + 3 * usize::from(pred < 0) + sign_class(edge);
                (&mut self.mixed_sign[k][ctx], 5)
            } else if k <= 15 {
                (&mut self.sign[k][sign_class(l) * 3 + sign_class(t)], 6)
            } else {
                block[k] = signed(magnitude, r.split(2048, value < 0));
                prev_magnitude = magnitude;
                continue;
            };
            let sign = if color != 0 {
                let ctx = usize::from(color < 0)
                    + 2 * usize::from(category(color).min(4) - 1)
                    + 8 * usize::from(magnitude.min(3) as u8 - 1);
                let weight = &mut self.guide_weight[k][ctx / 4];
                let (sign, correction) = r.mix_weighted(
                    &mut self.guided_sign[k][ctx],
                    sign_prob,
                    value < 0,
                    sign_rate,
                    i32::from(*weight) >> 8,
                );
                *weight = update_weight(*weight, correction);
                sign
            } else {
                r.adapt(sign_prob, value < 0, sign_rate)
            };
            block[k] = signed(magnitude, sign);
            if let Some(edge) = &mut projection {
                edge.add(k, block[k], comp);
            }
            prev_magnitude = magnitude;
        }
        Some(Neighbor {
            block,
            delta,
            eob: eob as u8,
            nonzeros,
        })
    }
}

#[inline]
fn update_weight(weight: i16, correction: i32) -> i16 {
    // The weight is a 5-bit blend with eight fractional bits for learning.
    (i32::from(weight) + ((correction + (1 << 13)) >> 14)).clamp(512, 7680) as i16
}

#[inline]
fn spatial_dc(
    comp: &Component,
    left: &Neighbor,
    top: &Neighbor,
    diagonal: &Neighbor,
    x: usize,
    y: usize,
    med: i16,
) -> (i16, u8) {
    let w = &comp.edge_weights;
    let edge = |block: &Block, axis: usize, second: usize, third: usize| {
        i64::from(block[0])
            + (-i64::from(w[axis]) * i64::from(block[axis + 1])
                + i64::from(w[axis + 2]) * i64::from(block[second])
                - i64::from(w[axis + 4]) * i64::from(block[third]))
                / i64::from(w[6])
    };
    let horizontal = u32::from(top.block[0].abs_diff(diagonal.block[0]));
    let vertical = u32::from(left.block[0].abs_diff(diagonal.block[0]));
    let estimate = match (x != 0, y != 0) {
        (true, true) => {
            let a = edge(&left.block, 0, 5, 6);
            let b = edge(&top.block, 1, 3, 9);
            let med = i64::from(med);
            (a + b + 2 * med) / 4
        }
        (true, false) => edge(&left.block, 0, 5, 6),
        (false, true) => edge(&top.block, 1, 3, 9),
        (false, false) => 0,
    };
    let gradient = horizontal + vertical;
    (
        estimate.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16,
        (32 - gradient.leading_zeros()) as u8,
    )
}

#[inline]
fn sign_class(value: i16) -> usize {
    usize::from(value > 0) + 2 * usize::from(value < 0)
}

#[inline]
fn signed(abs: u32, neg: bool) -> i16 {
    if neg {
        (abs as i16).wrapping_neg()
    } else {
        abs as i16
    }
}

fn coding_padding<R: Binary>(
    r: &mut R,
    prob: &mut u16,
    input: Option<&mut ScanReader<'_>>,
    writer: &mut ScanWriter,
) -> Option<()> {
    let n = (8 - writer.count) & 7;
    let normal = (1 << n) - 1;
    let mut value = normal;
    if let Some(input) = input {
        let (count, bits) = input.padding()?;
        if count != n {
            return None;
        }
        value = bits;
    }
    if n != 0 && r.adapt(prob, value != normal, 6) {
        value = r.uniform(n, value);
    }
    writer.put(value, n);
    Some(())
}

fn recode<R: Binary, const MODERN: bool>(
    layout: &Layout,
    r: &mut R,
    mut input: Option<&mut ScanReader<'_>>,
    writer: &mut ScanWriter,
) -> Option<()> {
    let blocks_per_mcu: usize = layout.comps[..layout.count].iter().map(|c| c.h * c.v).sum();
    let total = layout.cols * layout.rows;
    let scan_limit = writer.limit.checked_sub(writer.dst.len())?;
    if total.checked_mul(blocks_per_mcu)? > scan_limit.saturating_mul(4) {
        return None;
    }
    let mut models: [Model<MODERN>; 3] = std::array::from_fn(|_| Model::new());
    let mut history: [History; 3] = std::array::from_fn(|i| {
        let c = layout.comps[i];
        History::new(layout.cols * c.h, c.v + 1)
    });
    let mut previous = [0; 3];
    let mut padding_prob = 4095;
    let mut fill_prob = 4095;
    let mut restart = 0u8;
    let mut remaining = layout.restart;
    for my in 0..layout.rows {
        for mx in 0..layout.cols {
            let mut has_guide = false;
            for &c in &layout.order[..layout.count] {
                let comp = &layout.comps[c];
                let dc = layout.tables[comp.dc].as_ref()?;
                let ac = layout.tables[comp.ac].as_ref()?;
                for v in 0..comp.v {
                    for h in 0..comp.h {
                        let x = mx * comp.h + h;
                        let y = my * comp.v + v;
                        let (left, top, diagonal) = history[c].neighbors(x, y);
                        let a = i32::from(left.block[0]);
                        let b = i32::from(top.block[0]);
                        let predictor = match (x != 0, y != 0) {
                            (true, true) => {
                                let corner = i32::from(diagonal.block[0]);
                                (a + b - corner).clamp(a.min(b), a.max(b)) as i16
                            }
                            (true, false) => a as i16,
                            (false, true) => b as i16,
                            (false, false) => 0,
                        };
                        let (block, end) = if let Some(reader) = input.as_deref_mut() {
                            reader.block(dc, ac, previous[c])?
                        } else {
                            ([0; 64], 0)
                        };
                        let (predictor, gradient) = if MODERN {
                            spatial_dc(comp, left, top, diagonal, x, y, predictor)
                        } else {
                            (predictor, 0)
                        };
                        let guide = if MODERN && c != 0 && has_guide {
                            let guide_comp = layout.comps[0];
                            let lx = mx * guide_comp.h + h * guide_comp.h / comp.h;
                            let ly = my * guide_comp.v + v * guide_comp.v / comp.v;
                            let source = &history[0];
                            Some(&source.cells[ly % source.height * source.width + lx].block)
                        } else {
                            None
                        };
                        let block = models[c].block(
                            r,
                            block,
                            end,
                            predictor,
                            [left, top, diagonal],
                            comp,
                            gradient,
                            guide,
                        )?;
                        writer.block(
                            &block.block,
                            dc,
                            ac,
                            &mut previous[c],
                            usize::from(block.eob),
                        )?;
                        history[c].save(x, y, block);
                    }
                }
                has_guide |= c == 0;
            }
            if layout.restart != 0 {
                remaining -= 1;
                if remaining == 0 && my * layout.cols + mx + 1 != total {
                    coding_padding(r, &mut padding_prob, input.as_deref_mut(), writer)?;
                    let tag = 0xd0 + restart;
                    let mut extra = 0;
                    if let Some(reader) = input.as_deref_mut() {
                        let start = reader.at;
                        if marker(reader.src, &mut reader.at)? != tag {
                            return None;
                        }
                        extra = reader.at - start - 2;
                    }
                    while r.adapt(&mut fill_prob, extra != 0, 6) {
                        if writer.dst.len() >= writer.limit || !r.healthy() {
                            return None;
                        }
                        writer.dst.push(0xff);
                        extra = extra.saturating_sub(1);
                    }
                    writer.dst.extend_from_slice(&[0xff, tag]);
                    previous = [0; 3];
                    remaining = layout.restart;
                    restart = (restart + 1) & 7;
                }
            }
        }
        if !r.healthy() {
            return None;
        }
    }
    coding_padding(r, &mut padding_prob, input, writer)
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

fn crc32(d: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    let mut crc = !0;
    for &byte in d {
        crc = (crc >> 8) ^ TABLE[((crc as u8) ^ byte) as usize];
    }
    !crc
}

// ICC curve tags store smooth big-endian sample sequences. Second differences
// expose long repeating runs while preserving the profile bytes exactly.
fn filter_icc_curves(prefix: &mut [u8], inverse: bool) -> Option<()> {
    let mut at = 2;
    while let Some(tag) = marker(prefix, &mut at) {
        let len = be16(prefix.get(at..)?)?;
        if tag == 0xda {
            return Some(());
        }
        let end = at.checked_add(len)?;
        let segment = prefix.get_mut(at + 2..end)?;
        if tag == 0xe2 && segment.starts_with(b"ICC_PROFILE\0\x01\x01") {
            filter_icc_profile(&mut segment[14..], inverse);
        }
        at = end;
    }
    None
}

fn filter_icc_profile(icc: &mut [u8], inverse: bool) {
    let read_u32 = |data: &[u8], at: usize| -> Option<usize> {
        Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    let Some(count) = read_u32(icc, 128) else {
        return;
    };
    if count > (icc.len() - 132) / 12 {
        return;
    }
    let tags_end = 132 + count * 12;
    let mut ranges = Vec::new();
    for index in 0..count {
        let tag = 132 + index * 12;
        let offset = read_u32(icc, tag + 4).unwrap();
        let len = read_u32(icc, tag + 8).unwrap();
        let Some(end) = offset.checked_add(len) else {
            return;
        };
        if offset < tags_end || len < 12 || end > icc.len() {
            continue;
        }
        if icc.get(offset..offset + 4) != Some(b"curv") {
            continue;
        }
        let samples = read_u32(icc, offset + 8).unwrap();
        if (3..=(len - 12) / 2).contains(&samples) {
            ranges.push((offset, end, samples));
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    if ranges.windows(2).any(|r| r[0].1 > r[1].0) {
        return;
    }
    // A malformed curve must not overlap another tag's header or payload.
    for index in 0..count {
        let tag = 132 + index * 12;
        let offset = read_u32(icc, tag + 4).unwrap();
        let len = read_u32(icc, tag + 8).unwrap();
        let Some(end) = offset.checked_add(len) else {
            return;
        };
        if ranges
            .iter()
            .any(|&(start, stop, _)| offset < stop && end > start && (offset, end) != (start, stop))
        {
            return;
        }
    }
    for (offset, _, samples) in ranges {
        let mut previous = 0u16;
        let mut previous_delta = 0u16;
        let curve = &mut icc[offset + 12..offset + 12 + samples * 2];
        let storage = curve.to_vec();
        for i in 0..samples {
            let input = if inverse {
                u16::from_be_bytes([storage[i], storage[samples + i]])
            } else {
                u16::from_be_bytes([storage[2 * i], storage[2 * i + 1]])
            };
            let (sample, delta, output) = if inverse {
                let delta = previous_delta.wrapping_add(input);
                let sample = previous.wrapping_add(delta);
                (sample, delta, sample)
            } else {
                let delta = input.wrapping_sub(previous);
                (input, delta, delta.wrapping_sub(previous_delta))
            };
            let [hi, lo] = output.to_be_bytes();
            if inverse {
                curve[2 * i] = hi;
                curve[2 * i + 1] = lo;
            } else {
                curve[i] = hi;
                curve[samples + i] = lo;
            }
            previous = sample;
            previous_delta = delta;
        }
    }
}

pub fn encode(src: &[u8]) -> Option<Vec<u8>> {
    if !is_jpeg_header(src) {
        return None;
    }
    let Some((layout, prefix)) = parse_prefix(src) else {
        return progressive::encode(src);
    };
    let mut reader = ScanReader {
        src: &src[prefix..],
        at: 0,
        word: 0,
        count: 0,
    };
    let mut writer = ScanWriter {
        dst: Vec::new(),
        word: 0,
        count: 0,
        limit: reader.src.len(),
    };
    let mut range = RangeWriter::new();
    recode::<_, true>(&layout, &mut range, Some(&mut reader), &mut writer)?;
    // The exact comparison also rejects alternate sequences of Huffman
    // symbols for the same coefficients, such as redundant trailing ZRLs.
    if writer.dst != reader.src[..reader.at] {
        return None;
    }
    let suffix = &reader.src[reader.at..];
    valid_suffix(suffix)?;
    let packed = range.finish();
    let metadata = if prefix >= 1024 {
        let mut filtered = src[..prefix].to_vec();
        filter_icc_curves(&mut filtered, false)?;
        progressive::pack_prefix(&filtered)
    } else {
        None
    };
    let prefix_data = metadata.as_deref().unwrap_or(&src[..prefix]);
    let size = 21 + prefix_data.len() + suffix.len() + packed.len();
    if size >= src.len() {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(MAGIC);
    let prefix_len = u32::try_from(prefix_data.len()).ok()?;
    if prefix_len > BASELINE_PREFIX_SIZE {
        return None;
    }
    let flags = if metadata.is_some() { PACKED_PREFIX } else { 0 };
    out.extend_from_slice(&[0; 4]);
    out.push(BASELINE_VERSION);
    out.extend_from_slice(&(prefix_len | flags).to_le_bytes());
    out.extend_from_slice(&u32::try_from(suffix.len()).ok()?.to_le_bytes());
    out.extend_from_slice(prefix_data);
    out.extend_from_slice(suffix);
    out.extend_from_slice(&packed);
    out.extend_from_slice(&crc32(&out).to_le_bytes());
    Some(out)
}

fn decode_inner(d: &[u8], expected: usize) -> Option<Vec<u8>> {
    if d.len() < 21 || !d.starts_with(MAGIC) || d.len() >= expected || expected < 1024 {
        return None;
    }
    let data_end = d.len() - 4;
    let number = |at| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
    if crc32(&d[..data_end]) != number(data_end)? {
        return None;
    }
    let versioned = number(4)? == 0;
    let modern = versioned && d.get(8) == Some(&BASELINE_VERSION);
    if versioned && !modern {
        return progressive::decode(d.get(8..data_end)?, expected);
    }
    let header = if modern { 9 } else { 4 };
    let prefix_field = number(header)?;
    let prefix_len = if modern {
        prefix_field & BASELINE_PREFIX_SIZE
    } else {
        prefix_field
    };
    let prefix_start = header + 8;
    let prefix_end = prefix_start.checked_add(prefix_len as usize)?;
    let suffix_end = prefix_end.checked_add(number(header + 4)? as usize)?;
    let prefix = d.get(prefix_start..prefix_end)?;
    let mut metadata;
    let prefix = if modern && prefix_field & PACKED_PREFIX != 0 {
        metadata = progressive::unpack_prefix(prefix, expected)?;
        filter_icc_curves(&mut metadata, true)?;
        &metadata
    } else {
        prefix
    };
    let suffix = d.get(prefix_end..suffix_end)?;
    let (layout, scan_start) = parse_prefix(prefix)?;
    if scan_start != prefix.len() {
        return None;
    }
    valid_suffix(suffix)?;
    let mut reader = RangeReader::new(d.get(suffix_end..data_end)?)?;
    let limit = expected.checked_sub(suffix.len())?;
    if limit < prefix.len() {
        return None;
    }
    let mut writer = ScanWriter {
        dst: Vec::new(),
        word: 0,
        count: 0,
        limit,
    };
    writer.dst.extend_from_slice(prefix);
    if modern {
        recode::<_, true>(&layout, &mut reader, None, &mut writer)?;
    } else {
        recode::<_, false>(&layout, &mut reader, None, &mut writer)?;
    }
    if reader.at != reader.src.len() || reader.code != 0 || writer.dst.len() != limit {
        return None;
    }
    writer.dst.extend_from_slice(suffix);
    Some(writer.dst)
}

pub fn decode(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    decode_inner(d, expected).ok_or_else(|| "Invalid JPG2 data or JPEG length".to_owned())
}

mod progressive {
    use super::*;

    #[cfg(test)]
    pub(super) fn is_progressive(src: &[u8]) -> bool {
        src.starts_with(b"\xff\xd8") && matches!(Headers::new().next(src, &mut 2), Some(Some(_)))
    }
    const VERSION: u8 = 2;

    #[derive(Default)]
    struct Frame {
        width: usize,
        height: usize,
        max_h: usize,
        max_v: usize,
        cols: usize,
        rows: usize,
        comps: Vec<Component>,
    }

    impl Frame {
        fn parse(body: &[u8]) -> Option<Self> {
            let height = be16(body.get(1..)?)?;
            let width = be16(body.get(3..)?)?;
            let count = usize::from(*body.get(5)?);
            if !matches!(body[0], 8 | 12)
                || width == 0
                || height == 0
                || count == 0
                || body.len() != 6 + 3 * count
            {
                return None;
            }
            let mut comps: Vec<Component> = Vec::with_capacity(count);
            for entry in body[6..].chunks_exact(3) {
                let h = usize::from(entry[1] >> 4);
                let v = usize::from(entry[1] & 15);
                if !(1..=4).contains(&h)
                    || !(1..=4).contains(&v)
                    || entry[2] >= 4
                    || comps.iter().any(|c| c.id == entry[0])
                {
                    return None;
                }
                comps.push(Component {
                    id: entry[0],
                    h,
                    v,
                    q: usize::from(entry[2]),
                    ..Component::default()
                });
            }
            if count == 1 {
                comps[0].h = 1;
                comps[0].v = 1;
            }
            let max_h = comps.iter().map(|c| c.h).max()?;
            let max_v = comps.iter().map(|c| c.v).max()?;
            Some(Self {
                width,
                height,
                max_h,
                max_v,
                comps,
                cols: width.div_ceil(8 * max_h),
                rows: height.div_ceil(8 * max_v),
            })
        }

        fn grid(&self, limit: usize) -> Option<Vec<Vec<Block>>> {
            let mut remaining = limit.saturating_mul(16).min(4_194_304);
            self.comps
                .iter()
                .map(|c| {
                    let len = self.cols * self.rows * c.h * c.v;
                    remaining = remaining.checked_sub(len)?;
                    let mut plane = Vec::new();
                    plane.try_reserve_exact(len).ok()?;
                    plane.resize(len, [0; 64]);
                    Some(plane)
                })
                .collect()
        }
    }

    struct Scan {
        selectors: Vec<(usize, usize, usize)>,
        ss: usize,
        se: usize,
        ah: u8,
        al: u8,
        cols: usize,
        rows: usize,
    }

    impl Scan {
        fn blocks<'a>(
            &'a self,
            frame: &'a Frame,
            mcu: usize,
        ) -> impl Iterator<Item = (usize, usize, usize, usize)> + 'a {
            let x = mcu % self.cols;
            let y = mcu / self.cols;
            let interleaved = self.selectors.len() > 1;
            self.selectors.iter().flat_map(move |&(i, dc, ac)| {
                let c = frame.comps[i];
                let (h, v) = if interleaved { (c.h, c.v) } else { (1, 1) };
                let start = (y * v * frame.cols * c.h) + x * h;
                (0..v).flat_map(move |dy| {
                    (0..h).map(move |dx| (i, start + dy * frame.cols * c.h + dx, dc, ac))
                })
            })
        }
    }

    struct Headers {
        frame: Frame,
        tables: [Option<Huffman>; 8],
        quant: [Option<[u8; 64]>; 4],
        approximation: Vec<[u8; 64]>,
        restart: usize,
    }

    impl Headers {
        fn new() -> Self {
            Self {
                frame: Frame::default(),
                tables: std::array::from_fn(|_| None),
                quant: [None; 4],
                approximation: Vec::new(),
                restart: 0,
            }
        }

        fn next(&mut self, src: &[u8], at: &mut usize) -> Option<Option<Scan>> {
            loop {
                let tag = marker(src, at)?;
                if tag == 0xd9 {
                    return self
                        .frame
                        .comps
                        .iter()
                        .enumerate()
                        .all(|(i, _)| self.approximation[i][0] != u8::MAX)
                        .then_some(None);
                }
                let len = be16(src.get(*at..)?)?;
                let body = src.get(*at + 2..*at + len)?;
                *at += len;
                match tag {
                    0xe0..=0xef | 0xfe => {}
                    0xc2 if self.frame.comps.is_empty() => {
                        self.frame = Frame::parse(body)?;
                        self.approximation
                            .resize(self.frame.comps.len(), [u8::MAX; 64]);
                    }
                    0xc4 => read_huffman_tables(body, &mut self.tables, true)?,
                    0xdd if body.len() == 2 => self.restart = be16(body)?,
                    0xdb => self.quantization(body)?,
                    0xda => return Some(Some(self.scan(body)?)),
                    _ => return None,
                }
            }
        }

        fn quantization(&mut self, mut body: &[u8]) -> Option<()> {
            while let Some((&id, rest)) = body.split_first() {
                if id & 0xec != 0 {
                    return None;
                }
                let precision = if id & 16 == 0 { 1 } else { 2 };
                let (data, tail) = rest.split_at_checked(64 * precision)?;
                let mut weights = [0; 64];
                for (weight, entry) in weights.iter_mut().zip(data.chunks_exact(precision)) {
                    let value = if precision == 1 {
                        usize::from(entry[0])
                    } else {
                        be16(entry)?
                    };
                    if value == 0 {
                        return None;
                    }
                    // These weights only guide the arithmetic model. The
                    // original quantization values stay in the marker bytes.
                    *weight = value.min(255) as u8;
                }
                self.quant[usize::from(id & 3)] = Some(weights);
                body = tail;
            }
            Some(())
        }

        fn scan(&mut self, body: &[u8]) -> Option<Scan> {
            let n = usize::from(*body.first()?);
            if !(1..=4).contains(&n) || n > self.frame.comps.len() || body.len() != 4 + 2 * n {
                return None;
            }
            let end = 1 + 2 * n;
            let (ss, se) = (usize::from(body[end]), usize::from(body[end + 1]));
            let (ah, al) = (body[end + 2] >> 4, body[end + 2] & 15);
            if ss > se
                || se >= 64
                || (ss == 0 && se != 0)
                || (ss != 0 && n != 1)
                || al > 13
                || (ah != 0 && ah != al + 1)
            {
                return None;
            }
            let mut selectors = Vec::with_capacity(n);
            let mut mcu_blocks = 0;
            for entry in body[1..end].chunks_exact(2) {
                let i = self.frame.comps.iter().position(|c| c.id == entry[0])?;
                let c = &mut self.frame.comps[i];
                if selectors.iter().any(|&(previous, _, _)| previous == i) || entry[1] & 0xcc != 0 {
                    return None;
                }
                let (dc, ac) = (usize::from(entry[1] >> 4), 4 + usize::from(entry[1] & 15));
                if (ss == 0 && ah == 0 && self.tables[dc].is_none())
                    || (ss != 0
                        && (self.tables[ac].is_none() || self.approximation[i][0] == u8::MAX))
                {
                    return None;
                }
                if self.approximation[i][0] == u8::MAX {
                    quant_weights(c, self.quant[c.q].as_ref()?);
                }
                let previous = if ah == 0 { u8::MAX } else { ah };
                for value in &mut self.approximation[i][ss..=se] {
                    if *value != previous {
                        return None;
                    }
                    *value = al;
                }
                mcu_blocks += c.h * c.v;
                selectors.push((i, dc, ac));
            }
            if n > 1 && mcu_blocks > 10 {
                return None;
            }
            let (cols, rows) = if n > 1 {
                (self.frame.cols, self.frame.rows)
            } else {
                let c = self.frame.comps[selectors[0].0];
                (
                    (self.frame.width * c.h).div_ceil(8 * self.frame.max_h),
                    (self.frame.height * c.v).div_ceil(8 * self.frame.max_v),
                )
            };
            Some(Scan {
                selectors,
                ss,
                se,
                ah,
                al,
                cols,
                rows,
            })
        }
    }

    #[derive(Clone, Copy, Default)]
    struct Tail {
        run: u16,
        zrl: u8,
    }

    #[derive(Default)]
    struct ScanTrace {
        tails: Vec<Tail>,
        boundaries: Vec<(u8, u32, usize)>,
    }

    fn scaled(value: i16, al: u8) -> Option<i16> {
        i16::try_from(i32::from(value) << al).ok()
    }

    fn correct(input: &mut ScanReader<'_>, coeff: &mut i16, step: i16) -> Option<()> {
        if input.take(1)? != 0 {
            *coeff = if *coeff < 0 {
                coeff.checked_sub(step)?
            } else {
                coeff.checked_add(step)?
            };
        }
        Some(())
    }

    fn read_ac(
        scan: &Scan,
        input: &mut ScanReader<'_>,
        table: &Huffman,
        block: &mut Block,
        remaining: &mut usize,
    ) -> Option<Tail> {
        let mut k = scan.ss;
        let mut tail = Tail::default();
        let step = 1i16 << scan.al;
        if *remaining == 0 {
            while k <= scan.se {
                let symbol = table.read(input)?;
                let (zeros, size) = (usize::from(symbol >> 4), symbol & 15);
                if size == 0 && zeros != 15 {
                    *remaining = (1 << zeros) + input.take(zeros as u8)? as usize;
                    tail.run = *remaining as u16;
                    break;
                }
                if scan.ah != 0 && size > 1 {
                    return None;
                }
                let value = scaled(input.amplitude(size)?, scan.al)?;
                let mut zeros = zeros + usize::from(size == 0);
                loop {
                    if k > scan.se {
                        return None;
                    }
                    if block[k] != 0 {
                        correct(input, &mut block[k], step)?;
                    } else if zeros != 0 {
                        zeros -= 1;
                        if size == 0 && zeros == 0 {
                            k += 1;
                            tail.zrl += 1;
                            break;
                        }
                    } else {
                        block[k] = value;
                        tail.zrl = 0;
                        k += 1;
                        break;
                    }
                    k += 1;
                }
            }
        }
        if *remaining != 0 {
            for coeff in &mut block[k..=scan.se] {
                if *coeff != 0 {
                    correct(input, coeff, step)?;
                }
            }
            *remaining -= 1;
        }
        Some(tail)
    }

    fn read_scan(
        headers: &Headers,
        scan: &Scan,
        input: &mut ScanReader<'_>,
        planes: &mut [Vec<Block>],
    ) -> Option<ScanTrace> {
        let mut trace = ScanTrace::default();
        let mut previous = vec![0i16; headers.frame.comps.len()];
        let mut run = 0;
        let total = scan.cols * scan.rows;
        let interval = if headers.restart == 0 {
            total
        } else {
            headers.restart
        };
        let mut rst = 0;
        for mcu in 0..total {
            for (i, block, dc, ac) in scan.blocks(&headers.frame, mcu) {
                let block = &mut planes[i][block];
                if scan.ss != 0 {
                    trace.tails.push(read_ac(
                        scan,
                        input,
                        headers.tables[ac].as_ref()?,
                        block,
                        &mut run,
                    )?);
                } else if scan.ah == 0 {
                    let size = headers.tables[dc].as_ref()?.read(input)?;
                    previous[i] = previous[i].checked_add(input.amplitude(size)?)?;
                    block[0] = scaled(previous[i], scan.al)?;
                } else {
                    block[0] |= (input.take(1)? as i16) << scan.al;
                }
            }
            let end = mcu + 1 == total;
            if end || (mcu + 1) % interval == 0 {
                if run != 0 {
                    return None;
                }
                let (count, bits) = input.padding()?;
                let mut fill = 0;
                if !end {
                    let start = input.at;
                    if marker(input.src, &mut input.at)? != 0xd0 + rst {
                        return None;
                    }
                    fill = input.at - start - 2;
                    rst = (rst + 1) & 7;
                }
                trace.boundaries.push((count, bits, fill));
                previous.fill(0);
            }
        }
        Some(trace)
    }

    fn previous_ac(scan: &Scan, v: i16) -> bool {
        scan.ah != 0 && v.unsigned_abs() >> scan.ah != 0
    }

    fn new_ac(scan: &Scan, v: i16) -> bool {
        v.unsigned_abs() >> scan.al != 0 && !previous_ac(scan, v)
    }

    fn corrections(scan: &Scan, out: &mut ScanWriter, values: &[i16]) {
        for &value in values {
            if previous_ac(scan, value) {
                out.put(u32::from(value.unsigned_abs() >> scan.al & 1), 1);
            }
        }
    }

    fn zrl(scan: &Scan, out: &mut ScanWriter, table: &Huffman, values: &[i16]) -> Option<usize> {
        let end = values
            .iter()
            .enumerate()
            .filter(|&(_, &v)| !previous_ac(scan, v))
            .nth(15)?
            .0
            + 1;
        if values[..end].iter().any(|&v| new_ac(scan, v)) {
            return None;
        }
        table.write(out, 0xf0)?;
        corrections(scan, out, &values[..end]);
        Some(end)
    }

    fn eob_code(table: &Huffman, limit: usize) -> Option<usize> {
        let limit = limit.min(32767);
        (0..=limit.ilog2())
            .rev()
            .find(|&n| table.codes[(n << 4) as usize].1 != 0)
            .map(|n| limit.min((2 << n) - 1))
    }

    // Per block, count how many subsequent blocks can join this EOB run.
    fn eob_limits(scan: &Scan, frame: &Frame, planes: &[Vec<Block>]) -> Option<Vec<u16>> {
        let total = scan.cols * scan.rows;
        let mut limits = Vec::new();
        limits.try_reserve_exact(total).ok()?;
        let mut empty = 0u16;
        let i = scan.selectors[0].0;
        let width = frame.cols * frame.comps[i].h;
        for mcu in (0..total).rev() {
            let block = &planes[i][mcu / scan.cols * width + mcu % scan.cols];
            limits.push(empty + 1);
            empty = if block[scan.ss..=scan.se].iter().any(|&v| new_ac(scan, v)) {
                0
            } else {
                (empty + 1).min(32766)
            };
        }
        limits.reverse();
        Some(limits)
    }

    struct Replay<'a, R> {
        range: &'a mut R,
        out: &'a mut ScanWriter,
        run: usize,
        split_prob: u16,
        zrl_prob: u16,
    }

    impl<R: Binary> Replay<'_, R> {
        fn ac(
            &mut self,
            scan: &Scan,
            table: &Huffman,
            block: &Block,
            limit: usize,
            tail: Tail,
        ) -> Option<()> {
            let values = &block[scan.ss..=scan.se];
            if self.run != 0 {
                corrections(scan, self.out, values);
                self.run -= 1;
                return (!R::ENCODE || (tail.run == 0 && tail.zrl == 0)).then_some(());
            }
            let mut rest = values;
            while let Some(next) = rest.iter().position(|&v| new_ac(scan, v)) {
                let zeros = rest[..next]
                    .iter()
                    .filter(|&&v| !previous_ac(scan, v))
                    .count();
                if zeros >= 16 {
                    rest = &rest[zrl(scan, self.out, table, rest)?..];
                    continue;
                }
                let value = rest[next];
                let magnitude = i32::from(value.unsigned_abs() >> scan.al);
                let amplitude =
                    i16::try_from(if value < 0 { -magnitude } else { magnitude }).ok()?;
                if category(amplitude) > 15 {
                    return None;
                }
                table.write_value(self.out, (zeros as u8) << 4, amplitude)?;
                corrections(scan, self.out, &rest[..next]);
                rest = &rest[next + 1..];
            }
            let max_zrl = rest.iter().filter(|&&v| !previous_ac(scan, v)).count() / 16;
            let mut extra = usize::from(tail.zrl);
            if table.codes[0xf0].1 != 0 && max_zrl != 0 {
                extra = if self.range.adapt(&mut self.zrl_prob, extra != 0, 6) {
                    1 + self.range.uniform(2, extra.saturating_sub(1) as u32) as usize
                } else {
                    0
                };
            } else if extra != 0 {
                return None;
            }
            if extra > max_zrl {
                return None;
            }
            for _ in 0..extra {
                rest = &rest[zrl(scan, self.out, table, rest)?..];
            }
            if rest.is_empty() {
                return (!R::ENCODE || tail.run == 0).then_some(());
            }
            let default = eob_code(table, limit)?;
            let original = usize::from(tail.run);
            let run = if self
                .range
                .adapt(&mut self.split_prob, original != default, 6)
            {
                let n = self.range.uniform(4, original.max(1).ilog2());
                if n > 14 {
                    return None;
                }
                (1 << n) | self.range.uniform(n as u8, original as u32) as usize
            } else {
                default
            };
            if run > limit || (R::ENCODE && run != original) {
                return None;
            }
            let n = run.ilog2();
            table.write(self.out, (n as u8) << 4)?;
            self.out.put(run as u32 - (1 << n), n as u8);
            corrections(scan, self.out, rest);
            self.run = run - 1;
            Some(())
        }
    }

    fn write_scan<R: Binary>(
        headers: &Headers,
        scan: &Scan,
        range: &mut R,
        out: &mut ScanWriter,
        planes: &[Vec<Block>],
        trace: Option<&ScanTrace>,
    ) -> Option<()> {
        let mut replay = Replay {
            range,
            out,
            run: 0,
            split_prob: 4095,
            zrl_prob: 4095,
        };
        let mut previous = vec![0i16; headers.frame.comps.len()];
        let total = scan.cols * scan.rows;
        let interval = if headers.restart == 0 {
            total
        } else {
            headers.restart
        };
        let (mut pad_prob, mut fill_prob) = (4095, 4095);
        let mut rst = 0;
        let limits = if scan.ss != 0 {
            eob_limits(scan, &headers.frame, planes)?
        } else {
            Vec::new()
        };
        for mcu in 0..total {
            for (i, block, dc, ac) in scan.blocks(&headers.frame, mcu) {
                let block = &planes[i][block];
                if scan.ss != 0 {
                    let tail = trace.map_or(Tail::default(), |trace| trace.tails[mcu]);
                    let limit = usize::from(limits[mcu]).min(interval - mcu % interval);
                    replay.ac(scan, headers.tables[ac].as_ref()?, block, limit, tail)?;
                } else if scan.ah == 0 {
                    let value = block[0] >> scan.al;
                    let diff = value.checked_sub(previous[i])?;
                    if category(diff) > 15 {
                        return None;
                    }
                    headers.tables[dc]
                        .as_ref()?
                        .write_value(replay.out, 0, diff)?;
                    previous[i] = value;
                } else {
                    replay
                        .out
                        .put(u32::from((block[0] >> scan.al & 1) as u16), 1);
                }
            }
            let end = mcu + 1 == total;
            if end || (mcu + 1) % interval == 0 {
                if replay.run != 0 {
                    return None;
                }
                let n = (8 - replay.out.count) & 7;
                let normal = (1 << n) - 1;
                let (count, mut bits, mut fill) =
                    trace.map_or((n, normal, 0), |trace| trace.boundaries[mcu / interval]);
                if count != n {
                    return None;
                }
                if n != 0 && replay.range.adapt(&mut pad_prob, bits != normal, 6) {
                    bits = replay.range.uniform(n, bits);
                }
                replay.out.put(bits, n);
                if !end {
                    while replay.range.adapt(&mut fill_prob, fill != 0, 6) {
                        if !replay.range.healthy() || replay.out.dst.len() >= replay.out.limit {
                            return None;
                        }
                        replay.out.dst.push(0xff);
                        fill = fill.saturating_sub(1);
                    }
                    replay.out.dst.extend_from_slice(&[0xff, 0xd0 + rst]);
                    rst = (rst + 1) & 7;
                    previous.fill(0);
                }
            }
            if !replay.range.healthy() || replay.out.dst.len() > replay.out.limit {
                return None;
            }
        }
        Some(())
    }

    fn restore<R: Binary>(
        headers: &mut Headers,
        first_scan: Scan,
        metadata: &[u8],
        start: usize,
        range: &mut R,
        planes: &[Vec<Block>],
        traces: Option<&[ScanTrace]>,
        expected: usize,
    ) -> Option<Vec<u8>> {
        let mut out = ScanWriter {
            dst: metadata.get(..start)?.to_vec(),
            word: 0,
            count: 0,
            limit: expected,
        };
        let mut scan = first_scan;
        let mut at = start;
        let mut index = 0;
        loop {
            let trace = match traces {
                Some(all) => Some(all.get(index)?),
                None => None,
            };
            write_scan(headers, &scan, range, &mut out, planes, trace)?;
            let before = at;
            if let Some(next) = headers.next(metadata, &mut at)? {
                out.dst.extend_from_slice(metadata.get(before..at)?);
                scan = next;
                index += 1;
            } else {
                out.dst.extend_from_slice(metadata.get(before..)?);
                return (out.dst.len() == expected).then_some(out.dst);
            }
            if out.dst.len() > expected {
                return None;
            }
        }
    }

    const RANGE_METADATA: u32 = 1 << 30;
    const METADATA_SIZE: u32 = RANGE_METADATA - 1;

    fn code_metadata<R: Binary, const ORDER_ONE: bool>(
        range: &mut R,
        mut input: impl Iterator<Item = u8>,
        len: usize,
        output: &mut Vec<u8>,
    ) -> Option<()> {
        let mut probs = vec![[2048; 256]; if ORDER_ONE { 256 } else { 1 }];
        let mut prev = 0;
        for _ in 0..len {
            let byte = if R::ENCODE { input.next()? } else { 0 };
            let mut node = 1;
            for shift in (0..8).rev() {
                let context = if ORDER_ONE { prev } else { 0 };
                let bit = range.adapt(&mut probs[context][node], byte >> shift & 1 != 0, 5);
                node = 2 * node + usize::from(bit);
            }
            prev = node - 256;
            if !R::ENCODE {
                if !range.healthy() {
                    return None;
                }
                output.push(prev as u8);
            }
        }
        Some(())
    }

    fn range_pack_metadata<const ORDER_ONE: bool>(src: &[u8]) -> Option<Vec<u8>> {
        let mut range = RangeWriter::new();
        code_metadata::<_, ORDER_ONE>(&mut range, src.iter().copied(), src.len(), &mut Vec::new())?;
        let compressed = range.finish();
        if compressed.len() + 4 >= src.len() {
            return None;
        }
        let mut out = (src.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(&compressed);
        Some(out)
    }

    fn range_unpack_metadata<const ORDER_ONE: bool>(
        input: &[u8],
        expected: usize,
    ) -> Option<Vec<u8>> {
        let len = u32::from_le_bytes(input.get(..4)?.try_into().ok()?) as usize;
        if len > expected || len <= input.len() {
            return None;
        }
        let mut range = RangeReader::new(input.get(4..)?)?;
        let mut out = Vec::new();
        out.try_reserve_exact(len).ok()?;
        code_metadata::<_, ORDER_ONE>(&mut range, std::iter::empty(), len, &mut out)?;
        (range.at == range.src.len() && range.code == 0).then_some(out)
    }
    const PACKED_METADATA: u32 = 1 << 31;

    pub(super) fn pack_prefix(src: &[u8]) -> Option<Vec<u8>> {
        let packed = pack_metadata(src)?;
        let mut range = RangeWriter::new();
        code_metadata::<_, false>(
            &mut range,
            packed.iter().copied(),
            packed.len(),
            &mut Vec::new(),
        )?;
        let coded = range.finish();
        if coded.len() + 4 >= packed.len() {
            return Some(packed);
        }
        let mut out = (PACKED_METADATA | u32::try_from(packed.len()).ok()?)
            .to_le_bytes()
            .to_vec();
        out.extend_from_slice(&coded);
        Some(out)
    }

    pub(super) fn unpack_prefix(input: &[u8], expected: usize) -> Option<Vec<u8>> {
        let size = u32::from_le_bytes(input.get(..4)?.try_into().ok()?);
        if size & PACKED_METADATA == 0 {
            return unpack_metadata(input, expected);
        }
        let len = (size & !PACKED_METADATA) as usize;
        if len > expected || len <= input.len() {
            return None;
        }
        let mut range = RangeReader::new(input.get(4..)?)?;
        let mut packed = Vec::new();
        packed.try_reserve_exact(len).ok()?;
        code_metadata::<_, false>(&mut range, std::iter::empty(), len, &mut packed)?;
        if range.at != range.src.len() || range.code != 0 {
            return None;
        }
        unpack_metadata(&packed, expected)
    }

    fn put_number(out: &mut Vec<u8>, mut value: usize) {
        while value >= 128 {
            out.push(value as u8 | 128);
            value >>= 7;
        }
        out.push(value as u8);
    }

    fn get_number(input: &mut &[u8]) -> Option<usize> {
        let mut value = 0usize;
        for shift in (0..32).step_by(7) {
            let (&byte, rest) = input.split_first()?;
            *input = rest;
            if shift == 28 && byte > 15 {
                return None;
            }
            value |= usize::from(byte & 127) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }

    fn put_literals(out: &mut Vec<u8>, literals: &[u8]) {
        if !literals.is_empty() {
            put_number(out, (literals.len() - 1) << 1);
            out.extend_from_slice(literals);
        }
    }

    fn metadata_hash(src: &[u8], at: usize) -> Option<usize> {
        let word = u32::from_le_bytes(src.get(at..at + 4)?.try_into().ok()?);
        Some((word.wrapping_mul(0x9e37_79b1) >> 16) as usize)
    }

    // The marker stream is typically small. Large application segments can
    // contain XMP/XML or repeated profiles, for which byte matches are useful.
    fn pack_metadata(src: &[u8]) -> Option<Vec<u8>> {
        if src.len() < 1024 || src.len() > METADATA_SIZE as usize {
            return None;
        }
        const WINDOW: usize = 1 << 20;
        let mut head = vec![usize::MAX; 1 << 16];
        let mut chain = vec![usize::MAX; src.len().min(WINDOW)];
        let mut out = (src.len() as u32).to_le_bytes().to_vec();
        let mut at = 0;
        let mut literal = 0;
        while let Some(hash) = metadata_hash(src, at) {
            let mut candidate = head[hash];
            let mut best = 3;
            let mut distance = 0;
            for _ in 0..24 {
                if candidate == usize::MAX || at - candidate > WINDOW {
                    break;
                }
                if src.get(candidate + best) == src.get(at + best)
                    && src[candidate..candidate + 4] == src[at..at + 4]
                {
                    let mut len = 4;
                    while at + len < src.len() && src[candidate + len] == src[at + len] {
                        len += 1;
                    }
                    if len > best {
                        best = len;
                        distance = at - candidate;
                        if at + len == src.len() {
                            break;
                        }
                    }
                }
                candidate = chain[candidate % WINDOW];
            }
            let length = if best >= 4 && !(best == 4 && distance >= 16_384) {
                put_literals(&mut out, &src[literal..at]);
                put_number(&mut out, ((best - 4) << 1) | 1);
                put_number(&mut out, distance - 1);
                literal = at + best;
                best
            } else {
                1
            };
            for pos in at..at + length {
                if let Some(hash) = metadata_hash(src, pos) {
                    chain[pos % WINDOW] = head[hash];
                    head[hash] = pos;
                }
            }
            at += length;
        }
        put_literals(&mut out, &src[literal..]);
        (out.len() < src.len()).then_some(out)
    }

    fn unpack_metadata(mut input: &[u8], expected: usize) -> Option<Vec<u8>> {
        let length = u32::from_le_bytes(input.get(..4)?.try_into().ok()?) as usize;
        if length > expected || length <= input.len() {
            return None;
        }
        input = input.get(4..)?;
        let mut out = Vec::new();
        while !input.is_empty() {
            let token = get_number(&mut input)?;
            let len = (token >> 1) + if token & 1 == 0 { 1 } else { 4 };
            if len > length.checked_sub(out.len())? {
                return None;
            }
            out.try_reserve(len).ok()?;
            if token & 1 == 0 {
                let (bytes, rest) = input.split_at_checked(len)?;
                out.extend_from_slice(bytes);
                input = rest;
            } else {
                let distance = get_number(&mut input)?.checked_add(1)?;
                let start = out.len().checked_sub(distance)?;
                let mut remaining = len;
                while remaining != 0 {
                    let count = remaining.min(out.len() - start);
                    out.extend_from_within(start..start + count);
                    remaining -= count;
                }
            }
        }
        (out.len() == length).then_some(out)
    }

    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    fn hex_value(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }

    // Separate the repeated XML markup from high-entropy identifiers. The
    // leading word often advances by a small amount in sorted XMP lists.
    fn pack_hex_metadata(src: &[u8]) -> Option<Vec<u8>> {
        const ID_LEN: usize = 32;
        let mut template = Vec::new();
        let mut prefixes = Vec::new();
        let mut tails = Vec::new();
        let mut previous = 0u16;
        let mut at = 0;
        while at < src.len() {
            let byte = src[at];
            if hex_value(byte).is_some() {
                let start = at;
                while at < src.len() && hex_value(src[at]).is_some() {
                    at += 1;
                }
                let run = &src[start..at];
                if run.len() == ID_LEN {
                    let mut value = [0; ID_LEN / 2];
                    for (pair, out) in run.chunks_exact(2).zip(&mut value) {
                        *out = hex_value(pair[0])? << 4 | hex_value(pair[1])?;
                    }
                    let word = u16::from_be_bytes([value[0], value[1]]);
                    put_number(&mut prefixes, usize::from(word.wrapping_sub(previous)));
                    previous = word;
                    tails.extend_from_slice(&value[2..]);
                    template.extend_from_slice(&[0xff, 1]);
                } else {
                    template.extend_from_slice(run);
                }
            } else {
                template.push(byte);
                if byte == 0xff {
                    template.push(0);
                }
                at += 1;
            }
        }
        if tails.is_empty() {
            return None;
        }
        let template = pack_prefix(&template)?;
        let coded_prefixes = range_pack_metadata::<false>(&prefixes);
        let prefix_data = coded_prefixes.as_deref().unwrap_or(&prefixes);
        let prefix_len = u32::try_from(prefix_data.len()).ok()?;
        if prefix_len >= PACKED_METADATA {
            return None;
        }
        let prefix_field = prefix_len
            | if coded_prefixes.is_some() {
                PACKED_METADATA
            } else {
                0
            };
        let mut out = u32::try_from(src.len()).ok()?.to_le_bytes().to_vec();
        out.extend_from_slice(&u32::try_from(template.len()).ok()?.to_le_bytes());
        out.extend_from_slice(&prefix_field.to_le_bytes());
        out.extend_from_slice(&template);
        out.extend_from_slice(prefix_data);
        out.extend_from_slice(&tails);
        (out.len() < src.len()).then_some(out)
    }

    fn unpack_hex_metadata(input: &[u8], expected: usize) -> Option<Vec<u8>> {
        let size = u32::from_le_bytes(input.get(..4)?.try_into().ok()?) as usize;
        let template_size = u32::from_le_bytes(input.get(4..8)?.try_into().ok()?) as usize;
        let prefix_field = u32::from_le_bytes(input.get(8..12)?.try_into().ok()?);
        if size > expected {
            return None;
        }
        let template_end = 12usize.checked_add(template_size)?;
        let prefix_end = template_end.checked_add((prefix_field & !PACKED_METADATA) as usize)?;
        let template = unpack_prefix(input.get(12..template_end)?, size.checked_mul(2)?)?;
        let mut prefixes = input.get(template_end..prefix_end)?;
        let unpacked;
        if prefix_field & PACKED_METADATA != 0 {
            unpacked = range_unpack_metadata::<false>(prefixes, size)?;
            prefixes = &unpacked;
        }
        let mut tails = input.get(prefix_end..)?;
        let mut out = Vec::new();
        out.try_reserve_exact(size).ok()?;
        let mut previous = 0u16;
        let mut iter = template.into_iter();
        while let Some(byte) = iter.next() {
            let token = if byte == 0xff { iter.next()? } else { 0 };
            if token == 0 {
                if out.len() >= size {
                    return None;
                }
                out.push(byte);
                continue;
            }
            if token != 1 || size.checked_sub(out.len())? < 32 {
                return None;
            }
            previous = previous.wrapping_add(u16::try_from(get_number(&mut prefixes)?).ok()?);
            let (tail, rest) = tails.split_at_checked(14)?;
            tails = rest;
            for byte in previous
                .to_be_bytes()
                .into_iter()
                .chain(tail.iter().copied())
            {
                out.push(HEX[usize::from(byte >> 4)]);
                out.push(HEX[usize::from(byte & 15)]);
            }
        }
        (out.len() == size && prefixes.is_empty() && tails.is_empty()).then_some(out)
    }

    pub(super) fn encode(src: &[u8]) -> Option<Vec<u8>> {
        let mut headers = Headers::new();
        let mut at = 2;
        let mut scan = headers.next(src, &mut at)??;
        let mut planes = headers.frame.grid(src.len())?;
        let mut metadata = src[..at].to_vec();
        let mut traces = Vec::new();
        loop {
            let mut input = ScanReader {
                src,
                at,
                word: 0,
                count: 0,
            };
            traces.push(read_scan(&headers, &scan, &mut input, &mut planes)?);
            at = input.at;
            if let Some(next) = headers.next(src, &mut at)? {
                metadata.extend_from_slice(src.get(input.at..at)?);
                scan = next;
            } else {
                metadata.extend_from_slice(src.get(input.at..)?);
                break;
            }
        }
        let mut headers = Headers::new();
        let mut at = 2;
        let scan = headers.next(&metadata, &mut at)??;
        let mut range = RangeWriter::new();
        code_planes::<_, true>(&headers.frame, &mut range, &mut planes)?;
        if restore(
            &mut headers,
            scan,
            &metadata,
            at,
            &mut range,
            &planes,
            Some(&traces),
            src.len(),
        )? != src
        {
            return None;
        }
        let packed = range.finish();
        let hex_metadata = (metadata.len() >= 16_384)
            .then(|| pack_hex_metadata(&metadata))
            .flatten();
        if let Some(coded) = &hex_metadata {
            if unpack_hex_metadata(coded, src.len())? != metadata {
                return None;
            }
        }
        let (metadata, mut mode) = if let Some(coded) = pack_metadata(&metadata) {
            if unpack_metadata(&coded, src.len())? != metadata {
                return None;
            }
            (coded, PACKED_METADATA)
        } else {
            (metadata, 0)
        };
        let metadata = if mode == PACKED_METADATA && metadata.len() >= 1024 {
            if let Some(coded) = range_pack_metadata::<true>(&metadata) {
                if range_unpack_metadata::<true>(&coded, src.len())? != metadata {
                    return None;
                }
                mode |= RANGE_METADATA;
                coded
            } else {
                metadata
            }
        } else {
            metadata
        };
        let metadata = match hex_metadata {
            Some(coded) if coded.len() < metadata.len() => {
                mode = RANGE_METADATA;
                coded
            }
            _ => metadata,
        };
        let metadata_len = u32::try_from(metadata.len()).ok()?;
        if metadata_len > METADATA_SIZE {
            return None;
        }
        let len = 17 + metadata.len() + packed.len();
        if len >= src.len() {
            return None;
        }
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(MAGIC);
        // A zero baseline prefix length is invalid and introduces a version byte.
        out.extend_from_slice(&[0; 4]);
        out.push(VERSION);
        out.extend_from_slice(&(metadata_len | mode).to_le_bytes());
        out.extend_from_slice(&metadata);
        out.extend_from_slice(&packed);
        out.extend_from_slice(&crc32(&out).to_le_bytes());
        Some(out)
    }

    pub(super) fn decode(data: &[u8], expected: usize) -> Option<Vec<u8>> {
        let version = *data.first()?;
        if !matches!(version, 1 | VERSION) {
            return None;
        }
        let size = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?);
        let len = (size & METADATA_SIZE) as usize;
        let end = 5usize.checked_add(len)?;
        let metadata = data.get(5..end)?;
        let range_unpacked;
        let metadata = if size & RANGE_METADATA != 0 {
            range_unpacked = if size & PACKED_METADATA != 0 {
                range_unpack_metadata::<true>(metadata, expected)?
            } else if version == VERSION {
                unpack_hex_metadata(metadata, expected)?
            } else {
                return None;
            };
            &range_unpacked
        } else {
            metadata
        };
        let unpacked;
        let metadata = if size & PACKED_METADATA != 0 {
            unpacked = unpack_metadata(metadata, expected)?;
            &unpacked
        } else {
            metadata
        };
        if !metadata.starts_with(b"\xff\xd8") {
            return None;
        }
        let mut headers = Headers::new();
        let mut at = 2;
        let scan = headers.next(metadata, &mut at)??;
        let mut planes = headers.frame.grid(expected)?;
        let mut range = RangeReader::new(data.get(end..)?)?;
        if version == VERSION {
            code_planes::<_, true>(&headers.frame, &mut range, &mut planes)?;
        } else {
            code_planes::<_, false>(&headers.frame, &mut range, &mut planes)?;
        }
        let restored = restore(
            &mut headers,
            scan,
            metadata,
            at,
            &mut range,
            &planes,
            None,
            expected,
        )?;
        (range.at == range.src.len() && range.code == 0).then_some(restored)
    }
    fn code_planes<R: Binary, const MODERN: bool>(
        frame: &Frame,
        r: &mut R,
        planes: &mut [Vec<Block>],
    ) -> Option<()> {
        for (index, c) in frame.comps.iter().take(planes.len()).enumerate() {
            let (previous, current) = planes.split_at_mut(index);
            let plane = &mut current[0];
            let width = frame.cols * c.h;
            let mut history = History::new(width, 2);
            let mut model = Model::<MODERN>::new();
            model.wide_ac = Some([[2048; 6]; 64]);
            for (y, row) in plane.chunks_exact_mut(width).enumerate() {
                for (x, block) in row.iter_mut().enumerate() {
                    let (left, top, diagonal) = history.neighbors(x, y);
                    let a = i32::from(left.block[0]);
                    let b = i32::from(top.block[0]);
                    let predictor =
                        (a + b - i32::from(diagonal.block[0])).clamp(a.min(b), a.max(b)) as i16;
                    let predictor = if x == 0 {
                        b as i16
                    } else if y == 0 {
                        a as i16
                    } else {
                        predictor
                    };
                    let end = if R::ENCODE {
                        block.iter().rposition(|&v| v != 0).unwrap_or(0)
                    } else {
                        0
                    };
                    let (predictor, gradient) = if MODERN {
                        spatial_dc(c, left, top, diagonal, x, y, predictor)
                    } else {
                        (predictor, 0)
                    };
                    let guide = if MODERN && index != 0 {
                        let guide_index = index - 1;
                        let guide_comp = frame.comps[guide_index];
                        let lx = x * guide_comp.h / c.h;
                        let ly = y * guide_comp.v / c.v;
                        previous[guide_index].get(ly * frame.cols * guide_comp.h + lx)
                    } else {
                        None
                    };
                    let coded = model.block(
                        r,
                        *block,
                        end,
                        predictor,
                        [left, top, diagonal],
                        c,
                        gradient,
                        guide,
                    )?;
                    if R::ENCODE && coded.block != *block {
                        return None;
                    }
                    *block = coded.block;
                    history.save(x, y, coded);
                }
                if !r.healthy() {
                    return None;
                }
            }
        }
        Some(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, time::Instant};

    fn segment(jpeg: &mut Vec<u8>, tag: u8, body: &[u8]) {
        jpeg.extend_from_slice(&[0xff, tag]);
        jpeg.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(body);
    }

    fn zero_jpeg(sampling: &[u8], restart: usize) -> Vec<u8> {
        let mut jpeg = vec![0xff, 0xd8];
        let mut quant = [1; 65];
        quant[0] = 0;
        segment(&mut jpeg, 0xdb, &quant);
        for id in [0, 0x10] {
            let mut huff = [0; 18];
            huff[0] = id;
            huff[1] = 1;
            segment(&mut jpeg, 0xc4, &huff);
        }
        let mut sof = vec![8, 1, 0, 1, 0, sampling.len() as u8];
        let mut sos = vec![sampling.len() as u8];
        for (i, &factor) in sampling.iter().enumerate() {
            sof.extend_from_slice(&[i as u8, factor, 0]);
            sos.extend_from_slice(&[i as u8, 0]);
        }
        sos.extend_from_slice(&[0, 63, 0]);
        segment(&mut jpeg, 0xc0, &sof);
        if restart != 0 {
            segment(&mut jpeg, 0xdd, &(restart as u16).to_be_bytes());
        }
        segment(&mut jpeg, 0xda, &sos);
        let width = usize::from(sampling[0] >> 4);
        let height = usize::from(sampling[0] & 15);
        let mcus = (32 / width) * (32 / height);
        let blocks: usize = sampling
            .iter()
            .map(|&s| usize::from(s >> 4) * usize::from(s & 15))
            .sum();
        let interval = if restart == 0 { mcus } else { restart };
        for (i, first) in (0..mcus).step_by(interval).enumerate() {
            if i != 0 {
                // Legal marker fill and nonstandard zero pad bits.
                jpeg.extend_from_slice(&[0xff, 0xff, 0xd0 + ((i - 1) & 7) as u8]);
            }
            let bits = 2 * blocks * (mcus - first).min(interval);
            jpeg.resize(jpeg.len() + bits.div_ceil(8), 0);
            if bits % 8 != 0 {
                *jpeg.last_mut().unwrap() = ((1 << (8 - bits % 8)) - 1) & (0xff - (i & 1) as u8);
            }
        }
        segment(&mut jpeg, 0xfe, b"suffix comment");
        jpeg.extend_from_slice(b"\xff\xff\xd9trailing\xff\x00bytes");
        jpeg
    }

    fn sha256(path: &Path, restored: &[u8]) -> String {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let mut sha = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", concat!(
                "$original = (Get-FileHash -LiteralPath $env:JPG2_FIXTURE -Algorithm SHA256).Hash\n",
                "$digest = [Security.Cryptography.SHA256]::Create()\n",
                "$restored = [BitConverter]::ToString($digest.ComputeHash([Console]::OpenStandardInput())).Replace('-', '')\n",
                "if ($original -cne $restored) { exit 1 }; $original"
            )])
            .env("JPG2_FIXTURE", path)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        sha.stdin.take().unwrap().write_all(restored).unwrap();
        let digest = sha.wait_with_output().unwrap();
        assert!(digest.status.success(), "SHA-256 {}", path.display());
        let hex = String::from_utf8(digest.stdout).unwrap().trim().to_owned();
        assert_eq!(hex.len(), 64);
        hex
    }

    #[test]
    fn windows_progressive_wallpaper() {
        fn find(root: &Path) -> Option<std::path::PathBuf> {
            for entry in fs::read_dir(root).ok()?.flatten() {
                let path = entry.path();
                if entry.file_type().ok()?.is_dir() {
                    if let Some(candidate) = find(&path) {
                        return Some(candidate);
                    }
                } else if path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg")
                }) && fs::read(&path).is_ok_and(|src| progressive::is_progressive(&src))
                {
                    return Some(path);
                }
            }
            None
        }
        let Some(file) = find(Path::new(r"C:\Windows\Web")) else {
            eprintln!("Skipping progressive Windows wallpaper benchmark: fixture absent");
            return;
        };
        let original = fs::read(&file).unwrap();
        let start = Instant::now();
        let packed = encode(&original).expect("encode progressive wallpaper");
        let pack = start.elapsed();
        let start = Instant::now();
        let restored = decode(&packed, original.len()).expect("decode progressive wallpaper");
        let unpack = start.elapsed();
        assert!(restored == original);
        let digest = sha256(&file, &restored);
        eprintln!(
            "{}: {} -> {} bytes ({:.6} MiB), {:.6} s pack, {:.6} s unpack, SHA-256 {}",
            file.display(),
            original.len(),
            packed.len(),
            packed.len() as f64 / 1_048_576.0,
            pack.as_secs_f64(),
            unpack.as_secs_f64(),
            digest,
        );
    }

    fn progressive_fixture(precision: u8, ac: i16) -> Vec<u8> {
        let mut jpeg = vec![0xff, 0xd8];
        let mut quant = [1; 65];
        quant[0] = 0;
        segment(&mut jpeg, 0xdb, &quant);
        segment(&mut jpeg, 0xc2, &[precision, 1, 0, 1, 0, 1, 1, 0x11, 0]);
        segment(
            &mut jpeg,
            0xe1,
            &b"repeated application marker data".repeat(128),
        );
        for (scan, params) in [[0, 0, 1], [1, 20, 1], [0, 0, 0x10], [1, 20, 0x10]]
            .into_iter()
            .enumerate()
        {
            segment(&mut jpeg, 0xdd, &[0, if scan == 2 { 0 } else { 16 }]);
            let mut counts = [0; 16];
            let first_ac = [0x10 | category(ac), 0xf0, 0x30, 0x40, 0x20];
            let symbols: &[u8] = match scan {
                0 => {
                    counts[0] = 1;
                    counts[1] = 1;
                    &[1, 0]
                }
                1 => {
                    counts[2] = 5;
                    &first_ac
                }
                _ => {
                    counts[2] = 3;
                    &[1, 0x30, 0x40]
                }
            };
            let mut dht = vec![if scan == 1 || scan == 3 { 0x10 } else { 0 }];
            // The DC refinement scan has no Huffman symbols.
            if scan != 2 {
                dht.extend_from_slice(&counts);
                dht.extend_from_slice(symbols);
                segment(&mut jpeg, 0xc4, &dht);
            }
            segment(&mut jpeg, 0xfe, &[scan as u8]);
            let mut sos = vec![1, 1, 0];
            sos.extend_from_slice(&params);
            segment(&mut jpeg, 0xda, &sos);
            let table = Huffman::new(&counts, symbols, scan != 0, true).unwrap();
            let mut out = ScanWriter {
                dst: jpeg,
                word: 0,
                count: 0,
                limit: usize::MAX,
            };
            for group in 0..64 {
                if group != 0 && scan != 2 {
                    out.dst
                        .extend_from_slice(&[0xff, 0xff, 0xd0 + ((group - 1) & 7) as u8]);
                }
                match scan {
                    0 => {
                        table.write_value(&mut out, 0, -1).unwrap();
                        for _ in 1..16 {
                            table.write_value(&mut out, 0, 0).unwrap();
                        }
                    }
                    1 => {
                        table.write_value(&mut out, 0x10, ac).unwrap();
                        table.write(&mut out, 0xf0).unwrap();
                        table.write(&mut out, 0x30).unwrap();
                        out.put(0, 3);
                        table.write(&mut out, 0x20).unwrap();
                        out.put(0, 2);
                        table.write_value(&mut out, 0x10, ac).unwrap();
                        table.write(&mut out, 0x20).unwrap();
                        out.put(0, 2);
                    }
                    2 => out.put(0x5555, 16),
                    _ => {
                        table.write_value(&mut out, 0, 1).unwrap();
                        table.write(&mut out, 0x30).unwrap();
                        out.put(0, 3);
                        out.put(1, 1); // Refine the old negative coefficient.
                        table.write(&mut out, 0x30).unwrap();
                        out.put(0, 3);
                        out.put(1, 1); // Refine block 12 within the covered run.
                    }
                }
                out.put(0, (8 - out.count) & 7);
            }
            jpeg = out.dst;
        }
        jpeg.extend_from_slice(b"\xff\xff\xd9trailer");
        jpeg
    }

    #[test]
    fn progressive_scans_and_tamper() {
        for (precision, ac) in [(8, -1), (12, -2048)] {
            let jpeg = progressive_fixture(precision, ac);
            let packed = encode(&jpeg).unwrap();
            assert_eq!(&packed[..9], b"JPG2\0\0\0\0\x02");
            assert_eq!(decode(&packed, jpeg.len()).unwrap(), jpeg);
            assert!(decode(&packed, jpeg.len() + 1).is_err());
            for at in [0, 4, 8, packed.len() / 2, packed.len() - 1] {
                let mut damaged = packed.clone();
                damaged[at] ^= 1;
                assert!(decode(&damaged, jpeg.len()).is_err());
            }
        }
    }

    #[test]
    fn exact_sampling_restart_and_tamper() {
        for sampling in [
            &[0x11][..],
            &[0x11; 3],
            &[0x21, 0x11, 0x11],
            &[0x22, 0x11, 0x11],
        ] {
            for restart in [0, 5] {
                let mut original = zero_jpeg(sampling, restart);
                original.resize(original.len() + 1024, 0x42);
                let packed = encode(&original).unwrap();
                assert_eq!(decode(&packed, original.len()).unwrap(), original);
                assert!(decode(&packed, original.len() + 1).is_err());
                for at in [
                    0,
                    5,
                    12,
                    packed.len() / 2,
                    packed.len() - 5,
                    packed.len() - 1,
                ] {
                    let mut damaged = packed.clone();
                    damaged[at] ^= 1;
                    assert!(decode(&damaged, original.len()).is_err());
                }
                let sof = original.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
                original[sof + 1] = 0xc2;
                assert!(encode(&original).is_none());
                original[sof + 1] = 0xc9;
                assert!(encode(&original).is_none());
                original[sof + 1] = 0xc0;
                let eoi = original.windows(2).position(|w| w == [0xff, 0xd9]).unwrap();
                assert!(encode(&original[..eoi]).is_none());
                original[eoi + 1] = 0xda;
                assert!(encode(&original).is_none());
            }
        }
    }

    #[test]
    fn windows_wallpapers() {
        use std::thread;

        fn collect_jpgs(root: &Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(rd) = fs::read_dir(root) else { return };
            let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    collect_jpgs(&p, out);
                } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")) {
                    out.push(p);
                }
                if out.len() >= 6 {
                    break;
                }
            }
        }
        let root = Path::new(r"C:\Windows\Web\Wallpaper");
        let mut files = Vec::new();
        collect_jpgs(root, &mut files);
        if files.is_empty() {
            eprintln!("Skipping Windows wallpaper benchmark: fixture set absent");
            return;
        }
        let paths: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let originals: Vec<_> = files.iter().map(|path| fs::read(path).unwrap()).collect();

        let start = Instant::now();
        let packed: Vec<_> = thread::scope(|scope| {
            originals
                .iter()
                .map(|original| {
                    scope.spawn(move || {
                        let started = Instant::now();
                        let bytes = encode(original).expect("encode reference wallpaper");
                        (bytes, started.elapsed())
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|job| job.join().unwrap())
                .collect()
        });
        let pack = start.elapsed();
        let start = Instant::now();
        let restored: Vec<_> = thread::scope(|scope| {
            originals
                .iter()
                .zip(&packed)
                .map(|(original, (packed, _))| {
                    scope.spawn(move || {
                        let started = Instant::now();
                        let bytes =
                            decode(packed, original.len()).expect("decode reference wallpaper");
                        (bytes, started.elapsed())
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|job| job.join().unwrap())
                .collect()
        });
        let unpack = start.elapsed();

        let (mut raw, mut compressed) = (0, 0);
        for (i, ((original, (packed, encoded)), (restored, decoded))) in
            originals.iter().zip(packed).zip(restored).enumerate()
        {
            assert!(&restored == original, "roundtrip {}", paths[i]);
            let mut damaged = packed.clone();
            damaged[packed.len() / 2] ^= 1;
            assert!(decode(&damaged, original.len()).is_err());

            let hex = sha256(&files[i], &restored);
            eprintln!(
                "{} {} {} {:.6} {:.6} SHA-256 {hex}",
                paths[i],
                original.len(),
                packed.len(),
                encoded.as_secs_f64(),
                decoded.as_secs_f64()
            );
            raw += original.len();
            compressed += packed.len();
        }
        assert!(compressed * 5 < raw * 4, "expected at least 20% savings");
        eprintln!("6 wallpapers: {raw} -> {compressed} bytes ({:.6} MiB), {:.6} s pack, {:.6} s unpack (parallel wall time)",
            compressed as f64 / 1_048_576.0, pack.as_secs_f64(), unpack.as_secs_f64());
    }
}
