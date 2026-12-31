//! PN2R stores predicted pixels and the decisions required to replay a zlib stream.
pub const MAGIC: &[u8; 4] = b"PN2R";
const PNG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_SCAN: usize = 128 << 20;
const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

pub fn is_png_header(d: &[u8]) -> bool {
    d.len() >= 64 && d.starts_with(PNG)
}

fn word(d: &[u8]) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(..4)?.try_into().ok()?) as usize)
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = (c >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(c & 1));
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}
fn crc(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    !data
        .iter()
        .fold(!0u32, |c, &b| (c >> 8) ^ TABLE[((c as u8) ^ b) as usize])
}

fn adler(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1, 0);
    for part in data.chunks(5552) {
        for &x in part {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[derive(Clone, Copy)]
struct Image {
    width: usize,
    height: usize,
    channels: usize,
}
impl Image {
    fn read(d: &[u8]) -> Option<Self> {
        if d.get(..16)? != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
            || *d.get(24)? != 8
            || d.get(26..29)? != [0, 0, 0]
        {
            return None;
        }
        let image = Self {
            width: word(&d[16..])?,
            height: word(&d[20..])?,
            channels: match d[25] {
                0 => 1,
                2 => 3,
                4 => 2,
                6 => 4,
                _ => return None,
            },
        };
        if image.width == 0
            || image.height == 0
            || image
                .width
                .checked_mul(image.channels)?
                .checked_add(1)?
                .checked_mul(image.height)?
                > MAX_SCAN
        {
            return None;
        }
        Some(image)
    }
    fn stride(self) -> usize {
        1 + self.width * self.channels
    }
    fn size(self) -> usize {
        self.height * self.stride()
    }
}

struct Png<'a> {
    before: &'a [u8],
    after: &'a [u8],
    lengths: Vec<usize>,
    zlib: Vec<u8>,
}
impl<'a> Png<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        let mut pos = 8;
        let mut first = None;
        let mut end = 0;
        let mut lengths = Vec::new();
        let mut zlib = Vec::new();
        loop {
            let tail = data.get(pos..)?;
            let len = word(tail)?;
            let chunk = tail.get(..len.checked_add(12)?)?;
            match &chunk[4..8] {
                b"IDAT" => {
                    // PNG requires IDAT chunks to be consecutive.
                    if first.is_some() && pos != end {
                        return None;
                    }
                    first.get_or_insert(pos);
                    end = pos + chunk.len();
                    lengths.push(len);
                    zlib.extend_from_slice(&chunk[8..8 + len]);
                }
                b"IEND" if len == 0 => {
                    return Some(Self {
                        before: &data[..first?],
                        after: &data[end..],
                        lengths,
                        zlib,
                    })
                }
                b"IEND" => return None,
                _ => {}
            }
            pos += chunk.len();
        }
    }
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    fn peek(&self, n: usize) -> usize {
        let at = self.pos / 8;
        let tail = &self.data[at..];
        let word = match tail {
            [a, b, c, ..] => u32::from_le_bytes([*a, *b, *c, 0]),
            [a, b] => u32::from_le_bytes([*a, *b, 0, 0]),
            [a] => *a as u32,
            [] => 0,
        };
        ((word >> (self.pos % 8)) as usize) & ((1 << n) - 1)
    }
    fn take(&mut self, n: usize) -> Option<usize> {
        if self.pos + n > self.data.len() * 8 {
            return None;
        }
        let v = self.peek(n);
        self.pos += n;
        Some(v)
    }
}

#[derive(Default)]
struct BitOut {
    data: Vec<u8>,
    pending: u32,
    count: usize,
    pos: usize,
}
impl BitOut {
    fn put(&mut self, v: usize, n: usize) {
        self.pending |= (v as u32) << self.count;
        self.count += n;
        self.pos += n;
        while self.count >= 8 {
            self.data.push(self.pending as u8);
            self.pending >>= 8;
            self.count -= 8;
        }
    }
    fn bytes(&mut self, data: &[u8]) {
        debug_assert_eq!(self.count, 0);
        self.data.extend_from_slice(data);
        self.pos += data.len() * 8;
    }
}

#[derive(Clone)]
struct Huffman {
    codes: Vec<(usize, usize)>,
    table: Vec<u16>,
    bits: usize,
}
impl Huffman {
    fn new(lengths: &[u8]) -> Option<Self> {
        let bits = *lengths.iter().max()? as usize;
        if bits > 15 {
            return None;
        }
        let mut counts = [0; 16];
        for &n in lengths {
            if n != 0 {
                counts[n as usize] += 1;
            }
        }
        let mut next = [0usize; 16];
        for n in 1..=bits {
            next[n] = (next[n - 1] + counts[n - 1]) * 2;
            if next[n] + counts[n] > 1 << n {
                return None;
            }
        }
        let mut table = vec![0; 1 << bits];
        let mut codes = Vec::with_capacity(lengths.len());
        for (symbol, &n) in lengths.iter().enumerate() {
            let n = n as usize;
            if n == 0 {
                codes.push((0, 0));
                continue;
            }
            let code = (next[n] as u16).reverse_bits() as usize >> (16 - n);
            next[n] += 1;
            codes.push((code, n));
            for j in (code..table.len()).step_by(1 << n) {
                table[j] = ((symbol << 4) | n) as u16;
            }
        }
        Some(Self { codes, table, bits })
    }
    fn get(&self, bits: &mut Bits<'_>) -> Option<usize> {
        let entry = self.table[bits.peek(self.bits)] as usize;
        if entry == 0 {
            return None;
        }
        bits.take(entry & 15)?;
        Some(entry >> 4)
    }
    fn put(&self, out: &mut BitOut, symbol: usize) -> Option<()> {
        let &(code, size) = self.codes.get(symbol)?;
        if size == 0 {
            return None;
        }
        out.put(code, size);
        Some(())
    }
}

fn trees(kind: usize, bits: &mut Bits<'_>) -> Option<(Huffman, Huffman)> {
    if kind == 1 {
        let mut lengths = [8; 288];
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        return Some((Huffman::new(&lengths)?, Huffman::new(&[5; 32])?));
    }
    if kind != 2 {
        return None;
    }
    let lit = bits.take(5)? + 257;
    let dist = bits.take(5)? + 1;
    let count = bits.take(4)? + 4;
    let mut lengths = [0u8; 19];
    for &i in &ORDER[..count] {
        lengths[i] = bits.take(3)? as u8;
    }
    let code = Huffman::new(&lengths)?;
    let mut lengths = Vec::with_capacity(lit + dist);
    while lengths.len() < lit + dist {
        let s = code.get(bits)?;
        let (value, count) = match s {
            0..=15 => (s as u8, 1),
            16 => (*lengths.last()?, 3 + bits.take(2)?),
            17 => (0, 3 + bits.take(3)?),
            18 => (0, 11 + bits.take(7)?),
            _ => return None,
        };
        if lengths.len() + count > lit + dist {
            return None;
        }
        lengths.resize(lengths.len() + count, value);
    }
    Some((
        Huffman::new(&lengths[..lit])?,
        Huffman::new(&lengths[lit..])?,
    ))
}

fn length_bits(i: usize) -> usize {
    if (8..28).contains(&i) {
        (i - 4) / 4
    } else {
        0
    }
}
fn dist_bits(i: usize) -> usize {
    (i / 2).saturating_sub(1)
}

#[derive(Clone, Copy)]
struct Token {
    length: u16,
    distance: u16,
    alt_258: bool,
}
struct Block {
    kind: usize,
    header: Vec<u8>,
    header_bits: usize,
    end: usize,
    tokens: Vec<Token>,
}

fn copy_bits(input: &mut Bits<'_>, out: &mut BitOut, mut count: usize) -> Option<()> {
    while count > 0 {
        let n = count.min(16);
        out.put(input.take(n)?, n);
        count -= n;
    }
    Some(())
}

fn inflate(deflate: &[u8], size: usize) -> Option<(Vec<u8>, Vec<Block>, usize)> {
    let mut bits = Bits {
        data: deflate,
        pos: 0,
    };
    let mut scan = Vec::with_capacity(size);
    let mut blocks = Vec::new();
    loop {
        let last = bits.take(1)? != 0;
        let kind = bits.take(2)?;
        let start = bits.pos;
        let mut block = Block {
            kind,
            header: Vec::new(),
            header_bits: 0,
            end: 0,
            tokens: Vec::new(),
        };
        if kind == 0 {
            let pad = bits.take((8 - bits.pos % 8) % 8)?;
            block.header.push(pad as u8);
            let len = bits.take(16)?;
            if bits.take(16)? != len ^ 65535 || len > size - scan.len() {
                return None;
            }
            let at = bits.pos / 8;
            scan.extend_from_slice(bits.data.get(at..at + len)?);
            bits.pos += len * 8;
        } else {
            let (lit, dist) = trees(kind, &mut bits)?;
            block.header_bits = bits.pos - start;
            let mut header = BitOut::default();
            copy_bits(
                &mut Bits {
                    data: deflate,
                    pos: start,
                },
                &mut header,
                block.header_bits,
            )?;
            header.put(0, (8 - header.count) % 8);
            block.header = header.data;
            loop {
                let symbol = lit.get(&mut bits)?;
                if symbol < 256 {
                    if scan.len() == size {
                        return None;
                    }
                    scan.push(symbol as u8);
                    block.tokens.push(Token {
                        length: 1,
                        distance: 0,
                        alt_258: false,
                    });
                } else if symbol == 256 {
                    break;
                } else {
                    let i = symbol - 257;
                    let len = *LENGTH_BASE.get(i)? + bits.take(length_bits(i))?;
                    let j = dist.get(&mut bits)?;
                    let distance = *DIST_BASE.get(j)? + bits.take(dist_bits(j))?;
                    if distance > scan.len() || len > size - scan.len() {
                        return None;
                    }
                    let start = scan.len() - distance;
                    if distance >= len {
                        scan.extend_from_within(start..start + len);
                    } else if distance == 1 {
                        scan.resize(scan.len() + len, scan[start]);
                    } else {
                        for k in 0..len {
                            scan.push(scan[start + k]);
                        }
                    }
                    block.tokens.push(Token {
                        length: len as u16,
                        distance: distance as u16,
                        alt_258: len == 258 && i == 27,
                    });
                }
            }
        }
        block.end = scan.len();
        blocks.push(block);
        if last {
            let padding = bits.take((8 - bits.pos % 8) % 8)?;
            return (scan.len() == size && bits.pos == deflate.len() * 8)
                .then_some((scan, blocks, padding));
        }
    }
}

// Byte-normalized arithmetic coder. A delayed carry keeps the encoder and
// decoder in lockstep even when the low endpoint crosses a byte boundary.
const TOP: u32 = 1 << 24;
const HALF: u16 = 1024;

struct Encoder {
    low: u64,
    range: u32,
    cache: u8,
    pending: usize,
    bytes: Vec<u8>,
}
impl Encoder {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            cache: 0,
            pending: 1,
            bytes: Vec::new(),
        }
    }
    fn shift(&mut self) {
        let low = self.low as u32;
        let carry = (self.low >> 32) as u8;
        if low < 0xff000000 || carry != 0 {
            self.bytes.push(self.cache.wrapping_add(carry));
            self.bytes.resize(
                self.bytes.len() + self.pending - 1,
                255u8.wrapping_add(carry),
            );
            self.cache = (low >> 24) as u8;
            self.pending = 0;
        }
        self.pending += 1;
        self.low = (low << 8) as u64;
    }
    #[inline]
    fn bit(&mut self, probability: &mut u16, one: bool) {
        let bound = (self.range >> 11) * *probability as u32;
        if one {
            self.low += bound as u64;
            self.range -= bound;
        } else {
            self.range = bound;
        }
        adapt(probability, one);
        if self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift();
        }
        self.bytes
    }
}
#[inline]
fn adapt(p: &mut u16, one: bool) {
    if one {
        *p -= *p >> 4;
    } else {
        *p += (2048 - *p) >> 4;
    }
}

struct Decoder<'a> {
    code: u32,
    range: u32,
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        if *bytes.first()? != 0 {
            return None;
        }
        Some(Self {
            code: word(&bytes[1..])? as u32,
            range: u32::MAX,
            bytes,
            pos: 5,
        })
    }
    #[inline]
    fn bit(&mut self, probability: &mut u16) -> Option<bool> {
        let bound = (self.range >> 11) * *probability as u32;
        let one = self.code >= bound;
        if one {
            self.code -= bound;
            self.range -= bound;
        } else {
            self.range = bound;
        }
        adapt(probability, one);
        if self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | *self.bytes.get(self.pos)? as u32;
            self.pos += 1;
        }
        Some(one)
    }
}

#[derive(Clone)]
struct Number {
    prefix: [u16; 28],
    suffix: [[u16; 16]; 28],
}
impl Number {
    fn new() -> Self {
        Self {
            prefix: [HALF; 28],
            suffix: [[HALF; 16]; 28],
        }
    }
    fn write(&mut self, out: &mut Encoder, value: usize) {
        let n = (value + 1).ilog2() as usize;
        for i in 0..n {
            out.bit(&mut self.prefix[i], true);
        }
        out.bit(&mut self.prefix[n], false);
        for i in (0..n).rev() {
            out.bit(&mut self.suffix[n][i.min(15)], ((value + 1) >> i) & 1 != 0);
        }
    }
    fn read(&mut self, input: &mut Decoder<'_>, max: usize) -> Option<usize> {
        let mut n = 0;
        let limit = (max + 1).ilog2() as usize;
        while input.bit(&mut self.prefix[n])? {
            n += 1;
            if n > limit {
                return None;
            }
        }
        let mut value = 1;
        for i in (0..n).rev() {
            value = (value << 1) | input.bit(&mut self.suffix[n][i.min(15)])? as usize;
        }
        (value - 1 <= max).then_some(value - 1)
    }
}

#[inline]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a, b, c) = (a as i32, b as i32, c as i32);
    let dl = (b - c).abs();
    let du = (a - c).abs();
    let dc = (a + b - 2 * c).abs();
    if dl <= du && dl <= dc {
        a as u8
    } else if du <= dc {
        b as u8
    } else {
        c as u8
    }
}

fn filter<F>(n: usize, row: &mut [u8], above: &[u8], inverse: bool, predict: F)
where
    F: Fn(u8, u8, u8) -> u8,
{
    // Filtering walks backwards to retain the original left sample.
    if inverse {
        for i in 0..n {
            row[i] = row[i].wrapping_add(predict(0, above[i], 0));
        }
        for i in n..row.len() {
            row[i] = row[i].wrapping_add(predict(row[i - n], above[i], above[i - n]));
        }
    } else {
        for i in (n..row.len()).rev() {
            row[i] = row[i].wrapping_sub(predict(row[i - n], above[i], above[i - n]));
        }
        for i in 0..n {
            row[i] = row[i].wrapping_sub(predict(0, above[i], 0));
        }
    }
}

fn apply_filter(kind: u8, n: usize, row: &mut [u8], above: &[u8], inverse: bool) -> Option<()> {
    match kind {
        0 => {}
        1 => filter(n, row, above, inverse, |a, _, _| a),
        2 => filter(n, row, above, inverse, |_, b, _| b),
        3 => filter(n, row, above, inverse, |a, b, _| {
            ((a as u16 + b as u16) / 2) as u8
        }),
        4 => filter(n, row, above, inverse, paeth),
        _ => return None,
    }
    Some(())
}

fn color(sample: &[u8]) -> u32 {
    match *sample {
        [r, g, b, a] => u32::from_le_bytes([g, r.wrapping_sub(g), b.wrapping_sub(g), a]),
        [r, g, b] => u32::from_le_bytes([g, r.wrapping_sub(g), b.wrapping_sub(g), 0]),
        [g, a] => u32::from_le_bytes([g, a, 0, 0]),
        [g] => g as u32,
        _ => unreachable!(),
    }
}

fn uncolor(pixel: u32, sample: &mut [u8]) {
    let [g, r, b, a] = pixel.to_le_bytes();
    if sample.len() >= 3 {
        sample[0] = r.wrapping_add(g);
        sample[1] = g;
        sample[2] = b.wrapping_add(g);
        if sample.len() == 4 {
            sample[3] = a;
        }
    } else {
        sample[0] = g;
        if sample.len() == 2 {
            sample[1] = r;
        }
    }
}

#[inline]
fn med(a: u8, b: u8, c: u8) -> u8 {
    let lo = a.min(b);
    let hi = a.max(b);
    if c >= hi {
        lo
    } else if c <= lo {
        hi
    } else {
        a.wrapping_add(b).wrapping_sub(c)
    }
}

fn predictor(left: u32, top: u32, corner: u32) -> u32 {
    if left == top || top == corner {
        return left;
    }
    if left == corner {
        return top;
    }
    let a = left.to_le_bytes();
    let b = top.to_le_bytes();
    let c = corner.to_le_bytes();
    u32::from_le_bytes(std::array::from_fn(|i| med(a[i], b[i], c[i])))
}

#[inline]
fn fold(byte: u8) -> usize {
    ((byte << 1) ^ ((byte as i8 >> 7) as u8)) as usize
}
#[inline]
fn bucket(x: u8) -> usize {
    (x as usize + 1).ilog2().min(4) as usize
}

fn residual_context(i: usize, left: u8, top: u8, delta: u8, l: u8, t: u8, prior: u8) -> usize {
    let activity = bucket(fold(left.wrapping_sub(top)) as u8).max(bucket(delta));
    (((i * 5 + activity) * 5 + bucket(l.max(t))) * 5) + bucket(prior)
}

#[derive(Clone)]
struct Residual {
    magnitude: [u16; 128],
    sign: [u16; 8],
}
impl Residual {
    fn new() -> Self {
        Self {
            magnitude: [HALF; 128],
            sign: [HALF; 8],
        }
    }
    fn write(&mut self, e: &mut Encoder, delta: u8) {
        e.bit(&mut self.magnitude[0], delta != 0);
        if delta == 0 {
            return;
        }
        let value = (delta as i8).unsigned_abs() as usize - 1;
        let mut node = 1;
        for bit in (0..7).rev() {
            let one = (value >> bit) & 1 != 0;
            e.bit(&mut self.magnitude[node], one);
            node = node * 2 + one as usize;
        }
        e.bit(
            &mut self.sign[(value + 1).ilog2().min(7) as usize],
            (delta as i8) < 0,
        );
    }
    fn read(&mut self, d: &mut Decoder<'_>) -> Option<u8> {
        if !d.bit(&mut self.magnitude[0])? {
            return Some(0);
        }
        let mut node = 1;
        while node < 128 {
            node = node * 2 + d.bit(&mut self.magnitude[node])? as usize;
        }
        let value = node - 127;
        let negative = d.bit(&mut self.sign[value.ilog2().min(7) as usize])?;
        Some(if negative {
            0u8.wrapping_sub(value as u8)
        } else {
            value as u8
        })
    }
}

struct PixelState {
    modes: [[u16; 3]; 16],
    runs: [Number; 8],
    run_flags: [[u16; 3]; 8],
    residual: Vec<Residual>,
    filters: [[u16; 8]; 5],
    copies: [[u16; 2]; 16],
    copy_length: Number,
    copy_distance: Number,
    copy_rows: Number,
    copy_cols: Number,
    recent_copy: [usize; 8],
    copy_rank: [u16; 8],
    color_memory: ColorMemory,
    shifts: [[u16; 3]; 16],
    shifted_length: [Number; 2],
    chroma: Vec<u32>,
    chroma_flags: [[u16; 3]; 16],
    copy_context: Vec<[usize; 2]>,
    context_flags: [[u16; 3]; 16],
    context_lengths: [Number; 3],
}
impl PixelState {
    fn new() -> Self {
        Self {
            modes: [[HALF; 3]; 16],
            runs: std::array::from_fn(|_| Number::new()),
            residual: vec![Residual::new(); 4 * 125],
            filters: [[HALF; 8]; 5],
            copies: [[HALF; 2]; 16],
            copy_length: Number::new(),
            copy_distance: Number::new(),
            run_flags: [[HALF; 3]; 8],
            copy_rows: Number::new(),
            copy_cols: Number::new(),
            recent_copy: [1, 2, 3, 4, 5, 6, 7, 8],
            copy_rank: [HALF; 8],
            color_memory: ColorMemory::new(),
            shifts: [[HALF; 3]; 16],
            shifted_length: std::array::from_fn(|_| Number::new()),
            chroma: vec![0; 1 << 15],
            chroma_flags: [[HALF; 3]; 16],
            copy_context: vec![[usize::MAX; 2]; 1 << 16],
            context_flags: [[HALF; 3]; 16],
            context_lengths: std::array::from_fn(|_| Number::new()),
        }
    }
    fn remember_copy(&mut self, d: usize) {
        let at = self.recent_copy.iter().position(|&x| x == d).unwrap_or(7);
        self.recent_copy.copy_within(..at, 1);
        self.recent_copy[0] = d;
    }
    fn write_distance(&mut self, out: &mut Encoder, distance: usize, width: usize) {
        for (i, &d) in self.recent_copy.iter().enumerate() {
            out.bit(&mut self.copy_rank[i], d == distance);
            if d == distance {
                self.remember_copy(d);
                return;
            }
        }
        let horizontal = distance % width;
        let near = horizontal.min(width - horizontal);
        let spatial = distance >= width / 2 && near < 128;
        out.bit(&mut self.copies[0][1], spatial);
        if spatial {
            self.copy_rows
                .write(out, (distance + width / 2) / width - 1);
            let delta = if horizontal > width / 2 {
                2 * near - 1
            } else {
                2 * near
            };
            self.copy_cols.write(out, delta);
        } else {
            self.copy_distance.write(out, distance - 1);
        }
        self.remember_copy(distance);
    }
    fn read_distance(&mut self, input: &mut Decoder<'_>, width: usize) -> Option<usize> {
        for (i, &d) in self.recent_copy.iter().enumerate() {
            if input.bit(&mut self.copy_rank[i])? {
                self.remember_copy(d);
                return Some(d);
            }
        }
        let d = if input.bit(&mut self.copies[0][1])? {
            let rows = self.copy_rows.read(input, PixelMatches::WINDOW / width)? + 1;
            let delta = self.copy_cols.read(input, 254)?;
            if delta & 1 != 0 {
                (rows * width).checked_sub((delta + 1) / 2)?
            } else {
                rows * width + delta / 2
            }
        } else {
            self.copy_distance.read(input, PixelMatches::WINDOW - 1)? + 1
        };
        if d == 0 || d > PixelMatches::WINDOW {
            return None;
        }
        self.remember_copy(d);
        Some(d)
    }
    fn write_run(
        &mut self,
        out: &mut Encoder,
        context: usize,
        run: usize,
        remaining: usize,
        prior: usize,
    ) {
        let flags = &mut self.run_flags[context];
        out.bit(&mut flags[0], run == remaining);
        if run == remaining {
            return;
        }
        if prior > 0 && prior < remaining {
            out.bit(&mut flags[1], run == prior);
            if run == prior {
                return;
            }
        }
        self.runs[context].write(out, run - 1);
    }
    fn read_run(
        &mut self,
        input: &mut Decoder<'_>,
        context: usize,
        remaining: usize,
        prior: usize,
    ) -> Option<usize> {
        let flags = &mut self.run_flags[context];
        if input.bit(&mut flags[0])? {
            return Some(remaining);
        }
        if prior > 0 && prior < remaining && input.bit(&mut flags[1])? {
            return Some(prior);
        }
        Some(self.runs[context].read(input, remaining - 1)? + 1)
    }
    fn chroma_key(green: u8, left: u32, top: u32) -> usize {
        let base = if green.abs_diff(left as u8) <= green.abs_diff(top as u8) {
            left
        } else {
            top
        };
        (((base & !255) | green as u32).wrapping_mul(0x9e3779b1) >> 17) as usize
    }
    fn chroma_candidates(
        &self,
        key: usize,
        predicted: u32,
        left: u32,
        top: u32,
        green: u8,
    ) -> [u32; 3] {
        let close = if green.abs_diff(left as u8) <= green.abs_diff(top as u8) {
            left
        } else {
            top
        };
        [predicted >> 8, self.chroma[key], close >> 8]
    }
    fn context_positions(&mut self, row: &[u32], top: &[u32], x: usize, at: usize) -> [usize; 3] {
        let [key, _, _] = ColorMemory::keys(row[x - 1], top[x], top[x - 1]);
        let right = top.get(x + 1).copied().unwrap_or(0);
        let prior = row[x.saturating_sub(2)];
        let full =
            (key ^ (right.rotate_left(13) ^ prior).wrapping_mul(0x9e3779b1) as usize >> 16) & 65535;
        let a = self.copy_context[key][0];
        let b = self.copy_context[full][1];
        self.copy_context[key][0] = at;
        self.copy_context[full][1] = at;
        [a, b, at.wrapping_sub(self.recent_copy[0])]
    }
}

struct ColorMemory {
    spatial: Vec<u32>,
    pairs: Vec<u32>,
    edges: Vec<u32>,
    flags: [[u16; 3]; 16],
}
impl ColorMemory {
    fn new() -> Self {
        Self {
            spatial: vec![0; 1 << 16],
            pairs: vec![0; 1 << 16],
            edges: vec![0; 1 << 14],
            flags: [[HALF; 3]; 16],
        }
    }
    fn keys(left: u32, top: u32, corner: u32) -> [usize; 3] {
        let pair = left.rotate_left(13) ^ top;
        [
            ((pair ^ corner.rotate_left(25)).wrapping_mul(0x9e3779b1) >> 16) as usize,
            (pair.wrapping_mul(0x85ebca77) >> 16) as usize,
            ((if top == corner { left } else { top }).wrapping_mul(0x9e3779b1) >> 18) as usize,
        ]
    }
    fn candidates(&self, k: [usize; 3]) -> [u32; 3] {
        [self.spatial[k[0]], self.pairs[k[1]], self.edges[k[2]]]
    }
    fn update(&mut self, k: [usize; 3], value: u32) {
        self.spatial[k[0]] = value;
        self.pairs[k[1]] = value;
        self.edges[k[2]] = value;
    }
    fn write(
        &mut self,
        out: &mut Encoder,
        ctx: usize,
        k: [usize; 3],
        value: u32,
        excluded: [u32; 3],
    ) -> bool {
        let candidates = self.candidates(k);
        self.update(k, value);
        for (i, &candidate) in candidates.iter().enumerate() {
            if excluded.contains(&candidate) || candidates[..i].contains(&candidate) {
                continue;
            }
            let hit = candidate == value;
            out.bit(&mut self.flags[ctx][i], hit);
            if hit {
                return true;
            }
        }
        false
    }
    fn read(
        &mut self,
        input: &mut Decoder<'_>,
        ctx: usize,
        k: [usize; 3],
        excluded: [u32; 3],
    ) -> Option<Option<u32>> {
        let candidates = self.candidates(k);
        for (i, &candidate) in candidates.iter().enumerate() {
            if excluded.contains(&candidate) || candidates[..i].contains(&candidate) {
                continue;
            }
            if input.bit(&mut self.flags[ctx][i])? {
                return Some(Some(candidate));
            }
        }
        Some(None)
    }
}

struct PixelMatches {
    heads: Vec<usize>,
    links: Vec<usize>,
    indexed: usize,
}
impl PixelMatches {
    const WINDOW: usize = 1 << 18;
    fn new() -> Self {
        Self {
            heads: vec![usize::MAX; 1 << 17],
            links: vec![usize::MAX; Self::WINDOW],
            indexed: 0,
        }
    }
    fn hash(p: &[u32]) -> usize {
        ((p[0].wrapping_mul(0x9e3779b1) ^ p[1].rotate_left(11) ^ p[2].rotate_left(23))
            .wrapping_mul(0x85ebca77)
            >> 15) as usize
    }
    fn predict(&mut self, history: &[u32], at: usize, end: usize, width: usize) -> (usize, usize) {
        for p in self.indexed..at {
            let v = history[p];
            if p > 0 && v == history[p - 1] || p >= width && v == history[p - width] {
                continue;
            }
            let h = Self::hash(&history[p..]);
            self.links[p & (Self::WINDOW - 1)] = self.heads[h];
            self.heads[h] = p;
        }
        self.indexed = at;
        let mut p = self.heads[Self::hash(&history[at..])];
        let mut length = 2;
        let mut distance = 0;
        let limit = end - at;
        for _ in 0..64 {
            if p >= at || at - p > Self::WINDOW || length == limit {
                break;
            }
            if history[p + length] == history[at + length]
                && history[p..p + 3] == history[at..at + 3]
            {
                let n = matching_pixels(&history[at..end], &history[p..p + limit]);
                if n > length {
                    length = n;
                    distance = at - p;
                }
            }
            p = self.links[p & (Self::WINDOW - 1)];
        }
        (length, distance)
    }
}

fn filter_write(out: &mut Encoder, model: &mut [u16; 8], value: u8) {
    let mut node = 1;
    for i in (0..3).rev() {
        let bit = ((value >> i) & 1) != 0;
        out.bit(&mut model[node], bit);
        node = node * 2 + bit as usize;
    }
}
fn filter_read(input: &mut Decoder<'_>, model: &mut [u16; 8]) -> Option<u8> {
    let mut node = 1;
    while node < 8 {
        node = node * 2 + input.bit(&mut model[node])? as usize;
    }
    (node < 13).then_some((node - 8) as u8)
}

fn encode_pixels(image: Image, scan: &[u8]) -> Option<Vec<u8>> {
    let mut out = Encoder::new();
    let mut state = PixelState::new();
    let mut previous_filter = 0;
    let mut above = vec![0; image.stride() - 1];
    let mut row = above.clone();
    let mut top = vec![0; image.width + 1];
    let mut pixels = top.clone();
    let mut top_error = top.clone();
    let mut error = top.clone();
    let mut previous_runs = vec![0; image.width + 1];
    let mut runs = previous_runs.clone();
    let mut history = Vec::with_capacity(image.width * image.height);
    let mut matches = PixelMatches::new();
    for source in scan.chunks_exact(image.stride()) {
        runs.fill(0);
        let kind = source[0];
        row.copy_from_slice(&source[1..]);
        apply_filter(kind, image.channels, &mut row, &above, true)?;
        filter_write(&mut out, &mut state.filters[previous_filter], kind);
        previous_filter = kind as usize;
        for (dst, sample) in pixels[1..].iter_mut().zip(row.chunks_exact(image.channels)) {
            *dst = color(sample);
        }
        let base = history.len();
        history.extend_from_slice(&pixels[1..]);
        let mut x = 1;
        let mut mode = 0;
        while x <= image.width {
            let left = pixels[x - 1];
            let up = top[x];
            let value = pixels[x];
            let ctx = mode * 4 + (left == up) as usize * 2 + (top[x - 1] == up) as usize;
            let flags = &mut state.modes[ctx];
            if value == up {
                out.bit(&mut flags[0], false);
                let run = matching_pixels(&pixels[x..], &top[x..]);
                state.write_run(&mut out, mode, run, image.width - x + 1, previous_runs[x]);
                runs[x] = run;
                error[x..x + run].fill(0);
                x += run;
                mode = 1;
            } else if value == left {
                out.bit(&mut flags[0], true);
                out.bit(&mut flags[1], false);
                let run = pixels[x..].iter().take_while(|&&v| v == left).count();
                state.write_run(
                    &mut out,
                    4 + mode,
                    run,
                    image.width - x + 1,
                    previous_runs[x],
                );
                runs[x] = run;
                error[x..x + run].fill(0);
                x += run;
                mode = 2;
            } else {
                out.bit(&mut flags[0], true);
                out.bit(&mut flags[1], true);
                let shift = &mut state.shifts[ctx];
                let low = if x > 1 && top[x - 1] == value {
                    matching_pixels(&pixels[x..], &top[x - 1..])
                } else {
                    0
                };
                let high = if x < image.width && top[x + 1] == value {
                    matching_pixels(&pixels[x..image.width], &top[x + 1..])
                } else {
                    0
                };
                let right = high > low;
                let len = high.max(low);
                out.bit(&mut shift[0], len >= 3);
                if len >= 3 {
                    out.bit(&mut shift[1], right);
                    state.shifted_length[right as usize].write(&mut out, len - 3);
                    error[x..x + len].fill(0);
                    x += len;
                    mode = 3;
                    continue;
                }
                let (len, distance) = if image.width - x >= 2 {
                    matches.predict(&history, base + x - 1, history.len(), image.width)
                } else {
                    (0, 0)
                };
                let at = base + x - 1;
                let sources = state.context_positions(&pixels, &top, x, at);
                let mut context_copy = None;
                for (i, &p) in sources.iter().enumerate() {
                    if p >= at || sources[..i].contains(&p) {
                        continue;
                    }
                    let n = matching_pixels(&history[at..], &history[p..p + history.len() - at]);
                    if n >= 2 && n + 2 >= len && context_copy.is_none_or(|(_, best)| n > best) {
                        context_copy = Some((i, n));
                    }
                }
                for (i, &p) in sources.iter().enumerate() {
                    if p >= at || sources[..i].contains(&p) {
                        continue;
                    }
                    let take = context_copy.is_some_and(|(j, _)| i == j);
                    out.bit(&mut state.context_flags[ctx][i], take);
                    if take {
                        break;
                    }
                }
                if let Some((i, n)) = context_copy {
                    state.context_lengths[i].write(&mut out, n - 2);
                    error[x..x + n].fill(0);
                    x += n;
                    mode = 3;
                    continue;
                }
                let copy = &mut state.copies[ctx];
                out.bit(&mut copy[0], distance != 0);
                if distance != 0 {
                    state.copy_length.write(&mut out, len - 3);
                    state.write_distance(&mut out, distance, image.width);
                    error[x..x + len].fill(0);
                    x += len;
                    mode = 3;
                    continue;
                }
                let pred = predictor(left, up, top[x - 1]);
                let same = value == pred;
                out.bit(&mut state.modes[ctx][2], !same);
                let keys = ColorMemory::keys(left, up, top[x - 1]);
                error[x] = if same
                    || state
                        .color_memory
                        .write(&mut out, ctx, keys, value, [left, up, pred])
                {
                    0
                } else {
                    let mut residual = [0; 4];
                    let p = pred.to_le_bytes();
                    let v = value.to_le_bytes();
                    let l = error[x - 1].to_le_bytes();
                    let t = top_error[x].to_le_bytes();
                    let le = left.to_le_bytes();
                    let to = up.to_le_bytes();
                    let co = top[x - 1].to_le_bytes();
                    let mut prior = 0;
                    for i in 0..image.channels {
                        let delta = v[i].wrapping_sub(p[i]);
                        let c = residual_context(
                            i,
                            le[i],
                            to[i],
                            fold(le[i].wrapping_sub(co[i])) as u8,
                            l[i],
                            t[i],
                            prior,
                        );
                        state.residual[c].write(&mut out, delta);
                        prior = fold(delta) as u8;
                        residual[i] = prior;
                        if i == 0 && image.channels > 1 {
                            let key = PixelState::chroma_key(v[0], left, up);
                            let candidates = state.chroma_candidates(key, pred, left, up, v[0]);
                            let chroma = value >> 8;
                            state.chroma[key] = chroma;
                            let mut hit = false;
                            for (j, &c) in candidates.iter().enumerate() {
                                if candidates[..j].contains(&c) {
                                    continue;
                                }
                                hit = c == chroma;
                                out.bit(&mut state.chroma_flags[ctx][j], hit);
                                if hit {
                                    break;
                                }
                            }
                            if hit {
                                break;
                            }
                        }
                    }
                    u32::from_le_bytes(residual)
                };
                x += 1;
                mode = 0;
            }
        }
        std::mem::swap(&mut above, &mut row);
        std::mem::swap(&mut top, &mut pixels);
        std::mem::swap(&mut top_error, &mut error);
        std::mem::swap(&mut previous_runs, &mut runs);
    }
    Some(out.finish())
}

fn matching_pixels(a: &[u32], b: &[u32]) -> usize {
    let mut at = 0;
    while at + 16 <= a.len() && a[at..at + 16] == b[at..at + 16] {
        at += 16;
    }
    at + a[at..]
        .iter()
        .zip(&b[at..])
        .take_while(|(x, y)| x == y)
        .count()
}

fn decode_pixels(image: Image, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut input = Decoder::new(bytes)?;
    let mut state = PixelState::new();
    let mut previous_filter = 0;
    let mut scan = vec![0; image.size()];
    let mut above = vec![0; image.stride() - 1];
    let mut row = above.clone();
    let mut top = vec![0u32; image.width + 1];
    let mut pixels = top.clone();
    let mut top_error = top.clone();
    let mut error = top.clone();
    let mut previous_runs = vec![0; image.width + 1];
    let mut runs = previous_runs.clone();
    let mut history = Vec::with_capacity(image.width * image.height);
    for target in scan.chunks_exact_mut(image.stride()) {
        runs.fill(0);
        let kind = filter_read(&mut input, &mut state.filters[previous_filter])?;
        target[0] = kind;
        previous_filter = kind as usize;
        let mut x = 1;
        let mut mode = 0;
        while x <= image.width {
            let left = pixels[x - 1];
            let up = top[x];
            let ctx = mode * 4 + (left == up) as usize * 2 + (top[x - 1] == up) as usize;
            let flags = &mut state.modes[ctx];
            if !input.bit(&mut flags[0])? {
                let run =
                    state.read_run(&mut input, mode, image.width - x + 1, previous_runs[x])?;
                runs[x] = run;
                pixels[x..x + run].copy_from_slice(&top[x..x + run]);
                error[x..x + run].fill(0);
                x += run;
                mode = 1;
            } else if !input.bit(&mut flags[1])? {
                let run =
                    state.read_run(&mut input, 4 + mode, image.width - x + 1, previous_runs[x])?;
                runs[x] = run;
                pixels[x..x + run].fill(left);
                error[x..x + run].fill(0);
                x += run;
                mode = 2;
            } else {
                let shift = &mut state.shifts[ctx];
                if input.bit(&mut shift[0])? {
                    let right = input.bit(&mut shift[1])?;
                    let source = if right { x + 1 } else { x.checked_sub(1)? };
                    let remaining = image.width - x + 1 - right as usize;
                    let len = state.shifted_length[right as usize]
                        .read(&mut input, remaining.checked_sub(3)?)?
                        + 3;
                    pixels[x..x + len].copy_from_slice(&top[source..source + len]);
                    error[x..x + len].fill(0);
                    x += len;
                    mode = 3;
                    continue;
                }
                let at = history.len() + x - 1;
                let sources = state.context_positions(&pixels, &top, x, at);
                let mut context_copy = None;
                for (i, &p) in sources.iter().enumerate() {
                    if p >= at || sources[..i].contains(&p) {
                        continue;
                    }
                    if input.bit(&mut state.context_flags[ctx][i])? {
                        let len = state.context_lengths[i]
                            .read(&mut input, (image.width - x + 1).checked_sub(2)?)?
                            + 2;
                        context_copy = Some((p, len));
                        break;
                    }
                }
                if let Some((p, len)) = context_copy {
                    restore_pixels(&mut pixels, &history, x, p, len);
                    error[x..x + len].fill(0);
                    x += len;
                    mode = 3;
                    continue;
                }
                let copy = &mut state.copies[ctx];
                if input.bit(&mut copy[0])? {
                    let remaining = image.width - x + 1;
                    let len = state
                        .copy_length
                        .read(&mut input, remaining.checked_sub(3)?)?
                        + 3;
                    let distance = state.read_distance(&mut input, image.width)?;
                    let at = history.len() + x - 1;
                    let from = at.checked_sub(distance)?;
                    restore_pixels(&mut pixels, &history, x, from, len);
                    error[x..x + len].fill(0);
                    x += len;
                    mode = 3;
                    continue;
                }
                let mut p = predictor(left, up, top[x - 1]).to_le_bytes();
                let mut residual = [0; 4];
                if input.bit(&mut state.modes[ctx][2])? {
                    let keys = ColorMemory::keys(left, up, top[x - 1]);
                    if let Some(value) = state.color_memory.read(
                        &mut input,
                        ctx,
                        keys,
                        [left, up, u32::from_le_bytes(p)],
                    )? {
                        p = value.to_le_bytes();
                    } else {
                        let l = error[x - 1].to_le_bytes();
                        let t = top_error[x].to_le_bytes();
                        let le = left.to_le_bytes();
                        let to = up.to_le_bytes();
                        let co = top[x - 1].to_le_bytes();
                        let mut prior = 0;
                        let mut chroma_key = 0;
                        for i in 0..image.channels {
                            let c = residual_context(
                                i,
                                le[i],
                                to[i],
                                fold(le[i].wrapping_sub(co[i])) as u8,
                                l[i],
                                t[i],
                                prior,
                            );
                            let delta = state.residual[c].read(&mut input)?;
                            p[i] = p[i].wrapping_add(delta);
                            prior = fold(delta) as u8;
                            residual[i] = prior;
                            if i == 0 && image.channels > 1 {
                                chroma_key = PixelState::chroma_key(p[0], left, up);
                                let candidates = state.chroma_candidates(
                                    chroma_key,
                                    u32::from_le_bytes(p),
                                    left,
                                    up,
                                    p[0],
                                );
                                let mut hit = false;
                                for (j, &c) in candidates.iter().enumerate() {
                                    if candidates[..j].contains(&c) {
                                        continue;
                                    }
                                    if input.bit(&mut state.chroma_flags[ctx][j])? {
                                        p[1..].copy_from_slice(&c.to_le_bytes()[..3]);
                                        hit = true;
                                        break;
                                    }
                                }
                                if hit {
                                    break;
                                }
                            }
                        }
                        if image.channels > 1 {
                            state.chroma[chroma_key] = u32::from_le_bytes(p) >> 8;
                        }
                    }
                    state.color_memory.update(keys, u32::from_le_bytes(p));
                }
                pixels[x] = u32::from_le_bytes(p);
                error[x] = u32::from_le_bytes(residual);
                x += 1;
                mode = 0;
            }
        }
        for (&pixel, sample) in pixels[1..].iter().zip(row.chunks_exact_mut(image.channels)) {
            uncolor(pixel, sample);
        }
        history.extend_from_slice(&pixels[1..]);
        target[1..].copy_from_slice(&row);
        apply_filter(kind, image.channels, &mut target[1..], &above, false)?;
        std::mem::swap(&mut above, &mut row);
        std::mem::swap(&mut top, &mut pixels);
        std::mem::swap(&mut top_error, &mut error);
        std::mem::swap(&mut previous_runs, &mut runs);
    }
    Some(scan)
}

fn restore_pixels(row: &mut [u32], history: &[u32], x: usize, from: usize, len: usize) {
    let split = history.len().saturating_sub(from).min(len);
    if split > 0 {
        row[x..x + split].copy_from_slice(&history[from..from + split]);
    }
    for n in split..len {
        row[x + n] = row[from + n - history.len() + 1];
    }
}

// Rolling chains are indexed by prior scanline bytes, so token prediction
// requires neither original literals nor an encoder-specific state dump.
struct Matches {
    heads: Vec<usize>,
    prev: Vec<usize>,
    indexed: usize,
    last_dist: usize,
    distances: [usize; 8],
    lazy: bool,
}
const WINDOW: usize = 32768;
impl Matches {
    fn new(lazy: bool) -> Self {
        Self {
            heads: vec![usize::MAX; 65536],
            prev: vec![usize::MAX; WINDOW],
            indexed: 0,
            last_dist: 1,
            distances: [1, 2, 3, 4, 5, 6, 7, 8],
            lazy,
        }
    }
    #[inline]
    fn hash(a: &[u8]) -> usize {
        let word = a[0] as u32 | (a[1] as u32) << 8 | (a[2] as u32) << 16;
        (word.wrapping_mul(0x9e3779b1) >> 16) as usize
    }
    fn index(&mut self, scan: &[u8], at: usize) {
        let limit = at.min(scan.len().saturating_sub(2));
        let mut p = self.indexed;
        while p < limit {
            let hash = Self::hash(&scan[p..]);
            self.prev[p & (WINDOW - 1)] = self.heads[hash];
            self.heads[hash] = p;
            p += 1;
        }
        self.indexed = p;
    }
    fn predict(&mut self, scan: &[u8], at: usize, end: usize) -> (usize, usize) {
        self.index(scan, at);
        let (best, distance) = self.search(scan, at, end, if self.lazy { 192 } else { 12 });
        if self.lazy && (3..64).contains(&best) && self.search(scan, at + 1, end, 96).0 > best {
            return (1, 0);
        }
        (best, distance)
    }
    fn search(&self, scan: &[u8], at: usize, end: usize, depth: usize) -> (usize, usize) {
        let limit = (end - at).min(258);
        if limit < 3 {
            return (1, 0);
        }
        let mut candidate = self.heads[Self::hash(&scan[at..])];
        let min = at.saturating_sub(WINDOW);
        let (mut best, mut distance) = (2, 0);
        for _ in 0..depth {
            if candidate >= at || candidate < min {
                break;
            }
            if scan[candidate + best] == scan[at + best] {
                let n = match_len(scan, at, candidate, limit);
                if n > best {
                    best = n;
                    distance = at - candidate;
                    if n == limit {
                        break;
                    }
                }
            }
            candidate = self.prev[candidate & (WINDOW - 1)];
        }
        if best < 3 || self.lazy && best == 3 && distance > 4096 {
            (1, 0)
        } else {
            (best, distance)
        }
    }
    fn alternatives(
        &self,
        scan: &[u8],
        at: usize,
        length: usize,
        predicted: usize,
    ) -> ([usize; 16], usize) {
        let mut list = [0; 16];
        let mut count = 0;
        for d in self.distances {
            if d != predicted && d <= at && match_len(scan, at, at - d, length) == length {
                list[count] = d;
                count += 1;
            }
        }
        let mut p = self.heads[Self::hash(&scan[at..])];
        for _ in 0..32 {
            if p >= at || at - p > WINDOW || count == list.len() {
                break;
            }
            let d = at - p;
            if d != predicted
                && !list[..count].contains(&d)
                && scan[p + length - 1] == scan[at + length - 1]
                && match_len(scan, at, p, length) == length
            {
                list[count] = d;
                count += 1;
            }
            p = self.prev[p & (WINDOW - 1)];
        }
        (list, count)
    }
    fn remember(&mut self, d: usize) {
        let at = self.distances.iter().position(|&x| x == d).unwrap_or(7);
        self.distances.copy_within(..at, 1);
        self.distances[0] = d;
        self.last_dist = d;
    }
}

#[inline]
fn match_len(scan: &[u8], a: usize, b: usize, max: usize) -> usize {
    let mut n = 0;
    while n + 8 <= max {
        let x = u64::from_le_bytes(scan[a + n..a + n + 8].try_into().unwrap());
        let y = u64::from_le_bytes(scan[b + n..b + n + 8].try_into().unwrap());
        if x != y {
            return n + ((x ^ y).trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < max && scan[a + n] == scan[b + n] {
        n += 1;
    }
    n
}

struct Choices {
    tokens: [[u16; 5]; 12],
    lengths: [Number; 3],
    distances: [Number; 4],
    alt: u16,
    rank: [[u16; 17]; 8],
    repeat_length: [[u16; 2]; 8],
    last_length: usize,
    literal: [[u16; 8]; 2],
    after_literal: bool,
}
fn choice_context(predicted: usize) -> usize {
    match predicted {
        1 => 0,
        3 => 1,
        4..=5 => 2,
        6..=9 => 3,
        10..=23 => 4,
        24..=127 => 5,
        128..=257 => 6,
        _ => 7,
    }
}
impl Choices {
    fn new() -> Self {
        Self {
            tokens: [[HALF; 5]; 12],
            lengths: std::array::from_fn(|_| Number::new()),
            distances: std::array::from_fn(|_| Number::new()),
            alt: HALF,
            rank: [[HALF; 17]; 8],
            repeat_length: [[HALF; 2]; 8],
            last_length: 258,
            literal: [[HALF; 8]; 2],
            after_literal: false,
        }
    }
    fn write(
        &mut self,
        out: &mut Encoder,
        token: Token,
        predicted: (usize, usize),
        matches: &Matches,
        scan: &[u8],
        at: usize,
    ) {
        let (pred_len, pred_dist) = predicted;
        let length = token.length as usize;
        let distance = token.distance as usize;
        let p = &mut self.tokens[choice_context(pred_len)];
        out.bit(
            &mut self.literal[self.after_literal as usize][choice_context(pred_len)],
            length != 1,
        );
        self.after_literal = length == 1;
        if length == 1 {
            return;
        }
        out.bit(&mut p[1], length != pred_len);
        if length != pred_len {
            let r = &mut self.repeat_length[choice_context(pred_len)];
            let repeated = self.last_length != pred_len && self.last_length == length;
            if self.last_length != pred_len {
                out.bit(&mut r[0], repeated);
            }
            if !repeated && pred_len == 1 {
                self.lengths[0].write(out, length - 3);
            } else if !repeated {
                out.bit(&mut p[2], length > pred_len);
                self.lengths[1 + (length > pred_len) as usize]
                    .write(out, length.abs_diff(pred_len) - 1);
            }
        }
        self.last_length = length;
        if length == 258 {
            out.bit(&mut self.alt, token.alt_258);
        }
        out.bit(&mut p[3], distance != pred_dist);
        if distance != pred_dist {
            out.bit(&mut p[4], distance != matches.last_dist);
            if distance != matches.last_dist {
                let (list, n) = matches.alternatives(scan, at, length, pred_dist);
                let probabilities = &mut self.rank[choice_context(pred_len)];
                for i in 0..n {
                    let hit = list[i] == distance;
                    out.bit(&mut probabilities[i], hit);
                    if hit {
                        return;
                    }
                }
                self.distances[(pred_len > 1) as usize * 2 + (length > 5) as usize]
                    .write(out, distance - 1);
            }
        }
    }
    fn read(
        &mut self,
        input: &mut Decoder<'_>,
        predicted: (usize, usize),
        matches: &Matches,
        scan: &[u8],
        at: usize,
    ) -> Option<Token> {
        let (pred_len, pred_dist) = predicted;
        let p = &mut self.tokens[choice_context(pred_len)];
        self.after_literal =
            !input.bit(&mut self.literal[self.after_literal as usize][choice_context(pred_len)])?;
        if self.after_literal {
            return Some(Token {
                length: 1,
                distance: 0,
                alt_258: false,
            });
        }
        let length = if !input.bit(&mut p[1])? {
            pred_len
        } else if self.last_length != pred_len
            && input.bit(&mut self.repeat_length[choice_context(pred_len)][0])?
        {
            self.last_length
        } else if pred_len == 1 {
            3 + self.lengths[0].read(input, 255)?
        } else if input.bit(&mut p[2])? {
            pred_len + self.lengths[2].read(input, 254)? + 1
        } else {
            pred_len.checked_sub(self.lengths[1].read(input, 254)? + 1)?
        };
        if !(3..=258).contains(&length) {
            return None;
        }
        self.last_length = length;
        let alt_258 = length == 258 && input.bit(&mut self.alt)?;
        let distance = if !input.bit(&mut p[3])? {
            pred_dist
        } else if !input.bit(&mut p[4])? {
            matches.last_dist
        } else {
            if length > scan.len() - at {
                return None;
            }
            let (list, n) = matches.alternatives(scan, at, length, pred_dist);
            let probabilities = &mut self.rank[choice_context(pred_len)];
            for i in 0..n {
                if input.bit(&mut probabilities[i])? {
                    return Some(Token {
                        length: length as u16,
                        distance: list[i] as u16,
                        alt_258,
                    });
                }
            }
            self.distances[(pred_len > 1) as usize * 2 + (length > 5) as usize]
                .read(input, WINDOW - 1)?
                + 1
        };
        if distance == 0 {
            return None;
        }
        Some(Token {
            length: length as u16,
            distance: distance as u16,
            alt_258,
        })
    }
}

fn put_var(out: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let bytes = self.0.get(..n)?;
        self.0 = &self.0[n..];
        Some(bytes)
    }
    fn var(&mut self) -> Option<usize> {
        let mut value = 0;
        for shift in (0..=28).step_by(7) {
            let byte = self.take(1)?[0];
            if shift == 28 && byte > 15 {
                return None;
            }
            value |= (byte as usize & 127) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }
}

fn encode_replay(scan: &[u8], blocks: &[Block], lazy: bool) -> (Vec<u8>, Vec<u8>) {
    let mut headers = Vec::new();
    let mut out = Encoder::new();
    let mut model = Choices::new();
    let mut matches = Matches::new(lazy);
    let mut at = 0;
    for block in blocks {
        headers.push(block.kind as u8);
        put_var(&mut headers, block.end - at);
        if block.kind == 0 {
            headers.push(block.header[0]);
        } else {
            if block.kind == 2 {
                put_var(&mut headers, block.header_bits);
                headers.extend_from_slice(&block.header);
            }
            for &token in &block.tokens {
                // Match search may look past a block boundary in the source encoder.
                let pred = matches.predict(scan, at, scan.len());
                model.write(&mut out, token, pred, &matches, scan, at);
                at += token.length as usize;
                if token.distance != 0 {
                    matches.remember(token.distance as usize);
                }
            }
        }
        at = block.end;
    }
    (headers, out.finish())
}

fn write_match(out: &mut BitOut, lit: &Huffman, dist: &Huffman, token: Token) -> Option<()> {
    let length = token.length as usize;
    let distance = token.distance as usize;
    let i = if token.alt_258 {
        27
    } else {
        LENGTH_BASE.partition_point(|&x| x <= length) - 1
    };
    let j = DIST_BASE.partition_point(|&x| x <= distance) - 1;
    lit.put(out, 257 + i)?;
    out.put(length - LENGTH_BASE[i], length_bits(i));
    dist.put(out, j)?;
    out.put(distance - DIST_BASE[j], dist_bits(j));
    Some(())
}

fn decode_replay(
    scan: &[u8],
    headers: &[u8],
    choices: &[u8],
    padding: usize,
    size: usize,
    lazy: bool,
) -> Option<Vec<u8>> {
    let mut headers = Reader(headers);
    let mut input = Decoder::new(choices)?;
    let mut out = BitOut::default();
    let mut matches = Matches::new(lazy);
    let mut model = Choices::new();
    let mut at = 0usize;
    while !headers.0.is_empty() {
        let kind = headers.take(1)?[0] as usize;
        let len = headers.var()?;
        let end = at.checked_add(len)?;
        if end > scan.len() {
            return None;
        }
        let stored_pad;
        let header_bits;
        let header;
        if kind == 0 {
            stored_pad = headers.take(1)?[0] as usize;
            header_bits = 0;
            header = &[][..];
        } else {
            stored_pad = 0;
            header_bits = if kind == 2 { headers.var()? } else { 0 };
            header = headers.take(header_bits.div_ceil(8))?;
        }
        out.put(headers.0.is_empty() as usize, 1);
        out.put(kind, 2);
        if kind == 0 {
            let pad_bits = (8 - out.count) % 8;
            if stored_pad >= 1 << pad_bits || len > 65535 {
                return None;
            }
            out.put(stored_pad, pad_bits);
            out.put(len, 16);
            out.put(len ^ 65535, 16);
            out.bytes(&scan[at..end]);
            at = end;
        } else {
            let mut bits = Bits {
                data: header,
                pos: 0,
            };
            let (lit, dist) = trees(kind, &mut bits)?;
            if bits.pos != header_bits {
                return None;
            }
            copy_bits(
                &mut Bits {
                    data: header,
                    pos: 0,
                },
                &mut out,
                header_bits,
            )?;
            while at < end {
                let pred = matches.predict(scan, at, scan.len());
                let token = model.read(&mut input, pred, &matches, scan, at)?;
                let n = token.length as usize;
                let d = token.distance as usize;
                if n > end - at || d > at {
                    return None;
                }
                if n == 1 {
                    lit.put(&mut out, scan[at] as usize)?;
                } else {
                    if match_len(scan, at, at - d, n) != n {
                        return None;
                    }
                    write_match(&mut out, &lit, &dist, token)?;
                    matches.remember(d);
                }
                at += n;
                if out.data.len() > size {
                    return None;
                }
            }
            lit.put(&mut out, 256)?;
        }
        if out.data.len() > size {
            return None;
        }
    }
    let n = (8 - out.count) % 8;
    if at != scan.len() || padding >= 1 << n {
        return None;
    }
    out.put(padding, n);
    (out.data.len() == size).then_some(out.data)
}

fn zlib_header(header: &[u8]) -> bool {
    header.len() >= 2
        && header[0] & 15 == 8
        && header[0] >> 4 <= 7
        && header[1] & 32 == 0
        && (header[0] as u16 * 256 + header[1] as u16) % 31 == 0
}

pub fn encode(src: &[u8]) -> Option<Vec<u8>> {
    if !is_png_header(src) || src.len() > u32::MAX as usize {
        return None;
    }
    let image = Image::read(src)?;
    let png = Png::parse(src)?;
    if png.zlib.len() < 6 || !zlib_header(&png.zlib) {
        return None;
    }
    let trailer = png.zlib.len() - 4;
    let (scan, blocks, padding) = inflate(&png.zlib[2..trailer], image.size())?;
    if adler(&scan) != word(&png.zlib[trailer..])? as u32 {
        return None;
    }
    let pixels = encode_pixels(image, &scan)?;
    let (headers, choices) = encode_replay(&scan, &blocks, png.zlib[1] >> 6 >= 2);
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&png.zlib[..2]);
    out.push(padding as u8);
    put_var(&mut out, png.before.len());
    put_var(&mut out, png.after.len());
    put_var(&mut out, png.lengths.len());
    for length in png.lengths {
        put_var(&mut out, length);
    }
    put_var(&mut out, headers.len());
    put_var(&mut out, pixels.len());
    out.extend_from_slice(png.before);
    out.extend_from_slice(png.after);
    out.extend_from_slice(&headers);
    out.extend_from_slice(&pixels);
    out.extend_from_slice(&choices);
    out.extend_from_slice(&crc(&out).to_be_bytes());
    if out.len() >= src.len() || decode(&out, src.len()).ok()?.as_slice() != src {
        return None;
    }
    Some(out)
}

// PN2R framing: magic, zlib header, padding, varint sizes, then the verbatim
// PNG prefix and suffix, block headers, pixel stream, replay stream and CRC.
fn decode_inner(d: &[u8], expected: usize) -> Option<Vec<u8>> {
    let end = d.len().checked_sub(4)?;
    if d.get(..4)? != MAGIC || word(d.get(end..)?)? as u32 != crc(&d[..end]) {
        return None;
    }
    let mut input = Reader(d.get(4..end)?);
    let zhead = input.take(2)?;
    if !zlib_header(zhead) {
        return None;
    }
    let padding = input.take(1)?[0] as usize;
    let before_len = input.var()?;
    let after_len = input.var()?;
    let count = input.var()?;
    if count == 0 || count > input.0.len() {
        return None;
    }
    let mut lengths = Vec::with_capacity(count);
    let mut zsize = 0usize;
    for _ in 0..count {
        let n = input.var()?;
        zsize = zsize.checked_add(n)?;
        lengths.push(n);
    }
    let size = before_len
        .checked_add(after_len)?
        .checked_add(count.checked_mul(12)?)?
        .checked_add(zsize)?;
    if size != expected || zsize < 6 {
        return None;
    }
    let headers_len = input.var()?;
    let pixels_len = input.var()?;
    let before = input.take(before_len)?;
    let after = input.take(after_len)?;
    let headers = input.take(headers_len)?;
    let pixels = input.take(pixels_len)?;
    let scan = decode_pixels(Image::read(before)?, pixels)?;
    let raw = decode_replay(
        &scan,
        headers,
        input.0,
        padding,
        zsize - 6,
        zhead[1] >> 6 >= 2,
    )?;
    let mut zlib = Vec::with_capacity(zsize);
    zlib.extend_from_slice(zhead);
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler(&scan).to_be_bytes());
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(before);
    let mut at = 0;
    for n in lengths {
        out.extend_from_slice(&(n as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(b"IDAT");
        out.extend_from_slice(&zlib[at..at + n]);
        out.extend_from_slice(&crc(&out[start..]).to_be_bytes());
        at += n;
    }
    out.extend_from_slice(after);
    Some(out)
}

pub fn decode(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    decode_inner(d, expected).ok_or_else(|| "invalid PN2R stream or unexpected PNG size".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc(&out[start..]).to_be_bytes());
    }

    #[test]
    fn stored_blocks_filters_and_split_idat() {
        for channels in 1..=4 {
            let image = Image {
                width: 53,
                height: 41,
                channels,
            };
            let mut scan = Vec::new();
            let mut above = vec![0; image.stride() - 1];
            for y in 0..image.height {
                let source: Vec<u8> = (0..image.stride() - 1)
                    .map(|x| ((x / 21 + y / 4) * 19) as u8)
                    .collect();
                let mut row = source.clone();
                let kind = (y % 5) as u8;
                apply_filter(kind, channels, &mut row, &above, false).unwrap();
                scan.push(kind);
                scan.extend(row);
                above = source;
            }
            let mut png = PNG.to_vec();
            let mut ihdr = Vec::new();
            ihdr.extend_from_slice(&(image.width as u32).to_be_bytes());
            ihdr.extend_from_slice(&(image.height as u32).to_be_bytes());
            ihdr.extend_from_slice(&[8, [0, 4, 2, 6][channels - 1], 0, 0, 0]);
            chunk(&mut png, b"IHDR", &ihdr);
            chunk(&mut png, b"tEXt", b"Test\0PN2R");
            let mut zlib = vec![0x78, 0x01, 0b10111001];
            zlib.extend_from_slice(&(scan.len() as u16).to_le_bytes());
            zlib.extend_from_slice(&(!(scan.len() as u16)).to_le_bytes());
            zlib.extend_from_slice(&scan);
            zlib.extend_from_slice(&adler(&scan).to_be_bytes());
            chunk(&mut png, b"IDAT", &zlib[..42]);
            chunk(&mut png, b"IDAT", &[]);
            chunk(&mut png, b"IDAT", &zlib[42..]);
            chunk(&mut png, b"IEND", &[]);
            png.extend_from_slice(b"trailing bytes");
            let mut packed = encode(&png).unwrap();
            assert_eq!(decode(&packed, png.len()).unwrap(), png);
            assert!(packed.len() < png.len() / 3);
            assert!(decode(&packed, png.len() + 1).is_err());
            let at = packed.len() / 2;
            packed[at] ^= 1;
            assert!(decode(&packed, png.len()).is_err());
        }
    }

    #[test]
    fn fixed_blocks_and_both_length_258_symbols() {
        let (lit, dist) = trees(1, &mut Bits { data: &[], pos: 0 }).unwrap();
        let mut deflate = BitOut::default();
        deflate.put(2, 3);
        lit.put(&mut deflate, 0).unwrap();
        write_match(
            &mut deflate,
            &lit,
            &dist,
            Token {
                length: 258,
                distance: 1,
                alt_258: true,
            },
        )
        .unwrap();
        lit.put(&mut deflate, 256).unwrap();
        deflate.put(3, 3);
        write_match(
            &mut deflate,
            &lit,
            &dist,
            Token {
                length: 258,
                distance: 1,
                alt_258: false,
            },
        )
        .unwrap();
        lit.put(&mut deflate, 256).unwrap();
        let pad_bits = (8 - deflate.count) % 8;
        let pad = (1 << pad_bits) - 1;
        deflate.put(pad, pad_bits);
        let (scan, blocks, padding) = inflate(&deflate.data, 517).unwrap();
        assert_eq!(scan, vec![0; 517]);
        assert_eq!(padding, pad);
        for lazy in [false, true] {
            let (headers, choices) = encode_replay(&scan, &blocks, lazy);
            assert_eq!(
                decode_replay(&scan, &headers, &choices, padding, deflate.data.len(), lazy)
                    .unwrap(),
                deflate.data
            );
        }
    }

    // Optional independent benchmark check. Node is only invoked by this test,
    // and file bytes travel through stdin so the test needs no decoded files.
    fn sha256(data: &[u8]) -> String {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let mut child = Command::new("node").args(["-e",
            "const h=require('node:crypto').createHash('sha256');process.stdin.on('data',b=>h.update(b));process.stdin.on('end',()=>console.log(h.digest('hex')));"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(data).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn screenshots() {
        let Ok(entries) = fs::read_dir("docs/screenshots") else {
            return;
        };
        let mut paths: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|p| p.extension().is_some_and(|e| e == "png"))
            .collect();
        paths.sort();
        if paths.is_empty() {
            return;
        }
        let mut raw = 0;
        let mut size = 0;
        let mut pack = 0.0;
        let mut unpack = 0.0;
        let verify_hash = std::env::var_os("PN2R_SHA256").is_some();
        for path in paths {
            let src = fs::read(&path).unwrap();
            let start = Instant::now();
            let encoded =
                encode(&src).unwrap_or_else(|| panic!("could not recompress {}", path.display()));
            let p = start.elapsed().as_secs_f64();
            let start = Instant::now();
            let decoded = decode(&encoded, src.len()).unwrap();
            let u = start.elapsed().as_secs_f64();
            assert_eq!(src, decoded, "{}", path.display());
            assert!(encoded.len() < src.len());
            if verify_hash {
                let digest = sha256(&src);
                assert_eq!(digest, sha256(&decoded));
                println!("{} SHA-256 {digest}", path.display());
            }
            println!(
                "{}: {} -> {} bytes ({:.6} MiB), pack {:.6}s, unpack {:.6}s, byte-exact",
                path.display(),
                src.len(),
                encoded.len(),
                encoded.len() as f64 / 1048576.0,
                p,
                u
            );
            raw += src.len();
            size += encoded.len();
            pack += p;
            unpack += u;
        }
        println!(
            "total: {raw} -> {size} bytes ({:.6} MiB), pack {pack:.6}s, unpack {unpack:.6}s",
            size as f64 / 1048576.0
        );
        if raw == 262_695 {
            assert!(size <= 120_586, "the screenshot corpus exceeds 0.115 MiB");
        }
    }
}
