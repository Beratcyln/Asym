// JPP1: reversible progressive JPEG entropy-token streams.
// No pixel/DCT decoding, external encoder, or lossy transformation. The
// coefficient significance mask only determines where original refinement
// bits occurred. The original Huffman tables, markers and pad bits survive.
use super::{
    be16, crc, getvar, rans_decode, rans_encode, read32, var, Bits, Huff, Writer, CAP, RAW_CAP,
};
use crate::ultra;
type R<T> = Result<T, String>;
const NSYM: usize = 24;
const NAMP: usize = 8;
const MAX_SCANS: usize = 64;
const MASK_CAP: usize = 4_000_000;
#[derive(Clone, Copy)]
struct Part {
    id: u8,
    h: usize,
    v: usize,
    bw: usize,
    bh: usize,
}
#[derive(Clone, Copy)]
struct ScanComp {
    part: usize,
    dc: usize,
    ac: usize,
}
#[allow(dead_code)]
struct Scan {
    comps: Vec<ScanComp>,
    ss: usize,
    se: usize,
    ah: usize,
    al: usize,
}
struct Img {
    width: usize,
    height: usize,
    mx: usize,
    my: usize,
    parts: Vec<Part>,
    mask: Vec<Vec<u64>>,
    huff: [Option<Huff>; 8],
}
impl Img {
    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            mx: 0,
            my: 0,
            parts: Vec::new(),
            mask: Vec::new(),
            huff: std::array::from_fn(|_| None),
        }
    }
    fn sof(&mut self, s: &[u8]) -> Option<()> {
        if !self.parts.is_empty() || s.len() < 6 || s[0] != 8 {
            return None;
        }
        self.height = be16(s, 1)?;
        self.width = be16(s, 3)?;
        let n = s[5] as usize;
        if self.width == 0 || self.height == 0 || !(1..=4).contains(&n) || s.len() != 6 + 3 * n {
            return None;
        }
        let mut mh = 0;
        let mut mv = 0;
        for i in 0..n {
            let id = s[6 + 3 * i];
            let h = (s[7 + 3 * i] >> 4) as usize;
            let v = (s[7 + 3 * i] & 15) as usize;
            if !(1..=4).contains(&h)
                || !(1..=4).contains(&v)
                || self.parts.iter().any(|p| p.id == id)
            {
                return None;
            }
            self.parts.push(Part {
                id,
                h,
                v,
                bw: 0,
                bh: 0,
            });
            mh = mh.max(h);
            mv = mv.max(v)
        }
        self.mx = self.width.div_ceil(8 * mh);
        self.my = self.height.div_ceil(8 * mv);
        let mut sum = 0usize;
        for p in &mut self.parts {
            p.bw = (self.width * p.h).div_ceil(8 * mh);
            p.bh = (self.height * p.v).div_ceil(8 * mv);
            let len = p.bw.checked_mul(p.bh)?;
            sum = sum.checked_add(len)?;
            if sum > MASK_CAP {
                return None;
            }
            self.mask.push(vec![0; len]);
        }
        Some(())
    }
    fn scan(&self, s: &[u8]) -> Option<Scan> {
        let n = *s.first()? as usize;
        if self.parts.is_empty() || n == 0 || n > self.parts.len() || s.len() != 1 + 2 * n + 3 {
            return None;
        }
        let ss = s[1 + 2 * n] as usize;
        let se = s[2 + 2 * n] as usize;
        let ah = (s[3 + 2 * n] >> 4) as usize;
        let al = (s[3 + 2 * n] & 15) as usize;
        if ss > se
            || se >= 64
            || ah > 13
            || al > 13
            || (ah > 0 && al + 1 != ah)
            || (ss == 0 && se != 0)
            || (ss > 0 && n != 1)
        {
            return None;
        }
        let mut comps = Vec::with_capacity(n);
        let mut seen = [false; 4];
        for i in 0..n {
            let id = s[1 + 2 * i];
            let j = self.parts.iter().position(|p| p.id == id)?;
            if seen[j] {
                return None;
            }
            seen[j] = true;
            let dc = (s[2 + 2 * i] >> 4) as usize;
            let ac = (s[2 + 2 * i] & 15) as usize + 4;
            if dc >= 4
                || ac >= 8
                || ss == 0 && ah == 0 && self.huff[dc].is_none()
                || ss > 0 && self.huff[ac].is_none()
            {
                return None;
            }
            comps.push(ScanComp { part: j, dc, ac });
        }
        Some(Scan {
            comps,
            ss,
            se,
            ah,
            al,
        })
    }
    // Consume complete marker segments up to one SOS, preserving their exact
    // bytes separately. EOI is intentionally handled by the caller.
    fn prefix(&mut self, d: &[u8], p: &mut usize, first: bool, read: bool) -> Option<Scan> {
        if first {
            if d.get(*p..p.checked_add(2)?)? != [255, 216] {
                return None;
            }
            *p += 2;
        }
        let mut segments = 0;
        loop {
            if d.get(*p) != Some(&255) {
                return None;
            }
            while d.get(*p) == Some(&255) {
                *p += 1
            }
            let m = *d.get(*p)?;
            *p += 1;
            segments += 1;
            if segments > 4096 || matches!(m, 0 | 216 | 217 | 1 | 208..=215) {
                return None;
            }
            let len = be16(d, *p)?;
            if len < 2 {
                return None;
            }
            let end = p.checked_add(len)?;
            let s = d.get(*p + 2..end)?;
            *p = end;
            match m {
                194 => self.sof(s)?,
                192..=193 | 195 | 197..=199 | 201..=203 | 205..=207 => return None,
                196 => {
                    let mut q = 0usize;
                    while q < s.len() {
                        let id = *s.get(q)?;
                        q += 1;
                        if id >> 4 > 1 || id & 15 > 3 {
                            return None;
                        }
                        let counts = s.get(q..q + 16)?;
                        q += 16;
                        let n: usize = counts.iter().map(|&x| x as usize).sum();
                        let syms = s.get(q..q + n)?;
                        q += n;
                        self.huff[(id >> 4) as usize * 4 + (id & 15) as usize] =
                            Some(Huff::new(counts, syms, read)?);
                    }
                }
                221 => {
                    if s.len() != 2 || be16(s, 0)? != 0 {
                        return None;
                    }
                }
                218 => return self.scan(s),
                _ => {}
            }
        }
    }
}
fn scan_raw(d: &[u8], p: usize) -> Option<(Vec<u8>, usize)> {
    let mut v = Vec::with_capacity((d.len() - p).min(1 << 20));
    let mut i = p;
    while i < d.len() {
        let x = d[i];
        if x != 255 {
            v.push(x);
            i += 1;
            continue;
        }
        if d.get(i + 1) == Some(&0) {
            v.push(255);
            i += 2;
            continue;
        }
        let mut q = i + 1;
        while d.get(q) == Some(&255) {
            q += 1
        }
        let m = *d.get(q)?;
        if m == 0 || (208..=215).contains(&m) {
            return None;
        }
        return Some((v, i));
    }
    None
}
// JPEG entropy channels: symbols, amplitude/sign bits, EOB run extension,
// refinement bits from low and high spectral bands. Their order within a
// channel is exactly original-in-scan order.
trait Ent {
    fn sym(&mut self, h: &Huff, c: usize) -> Option<u8>;
    fn bit(&mut self, n: usize, c: usize) -> Option<u32>;
}
struct In {
    raw: Bits,
    sym: [Vec<u8>; NSYM],
    amp: [Writer; NAMP],
}
impl Ent for In {
    fn sym(&mut self, h: &Huff, c: usize) -> Option<u8> {
        let v = h.read(&mut self.raw)?;
        let s = self.sym.get_mut(c)?;
        if s.len() >= CAP {
            return None;
        }
        s.push(v);
        Some(v)
    }
    fn bit(&mut self, n: usize, c: usize) -> Option<u32> {
        let v = self.raw.read(n)?;
        let w = self.amp.get_mut(c)?;
        if w.d.len() >= CAP {
            return None;
        }
        w.push(v, n);
        Some(v)
    }
}
struct Out {
    raw: Writer,
    sym: [Vec<u8>; NSYM],
    pos: [usize; NSYM],
    amp: [Bits; NAMP],
    expected: usize,
}
impl Ent for Out {
    fn sym(&mut self, h: &Huff, c: usize) -> Option<u8> {
        if self.raw.d.len() > self.expected {
            return None;
        }
        let v = *self.sym.get(c)?.get(self.pos[c])?;
        self.pos[c] += 1;
        h.write(&mut self.raw, v)?;
        Some(v)
    }
    fn bit(&mut self, n: usize, c: usize) -> Option<u32> {
        if self.raw.d.len() > self.expected {
            return None;
        }
        let v = self.amp.get_mut(c)?.read(n)?;
        self.raw.push(v, n);
        Some(v)
    }
}
#[inline]
fn corr(e: &mut impl Ent, k: usize) -> Option<()> {
    e.bit(
        1,
        if k <= 4 {
            4
        } else if k <= 20 {
            5
        } else {
            6
        },
    )?;
    Some(())
}
#[inline]
fn symctx(k: usize, ss: usize, m: u64) -> usize {
    let b = if k == ss {
        0
    } else if k <= 2 {
        1
    } else if k <= 4 {
        2
    } else if k <= 7 {
        3
    } else if k <= 12 {
        4
    } else if k <= 20 {
        5
    } else if k <= 40 {
        6
    } else {
        7
    };
    let n = m.count_ones();
    b + 8 * if n == 0 {
        0
    } else if n <= 2 {
        1
    } else {
        2
    }
}
#[inline]
fn ampctx(k: usize) -> usize {
    if k <= 4 {
        0
    } else if k <= 20 {
        1
    } else {
        2
    }
}
fn ac_first(
    e: &mut impl Ent,
    h: &Huff,
    m: &mut u64,
    ss: usize,
    se: usize,
    eob: &mut usize,
) -> Option<()> {
    if *eob > 0 {
        *eob -= 1;
        return Some(());
    }
    let mut k = ss;
    while k <= se {
        let v = e.sym(h, symctx(k, ss, *m))?;
        let r = (v >> 4) as usize;
        let n = (v & 15) as usize;
        if n == 0 {
            if r == 15 {
                k = k.checked_add(16)?;
                if k > se + 1 {
                    return None;
                }
                continue;
            }
            *eob = (1usize << r) + e.bit(r, 3)? as usize - 1;
            return Some(());
        }
        if n > 10 {
            return None;
        }
        k += r;
        if k > se || (*m >> k) & 1 != 0 {
            return None;
        }
        e.bit(n, ampctx(k))?;
        *m |= 1u64 << k;
        k += 1
    }
    Some(())
}
fn ac_refine(
    e: &mut impl Ent,
    h: &Huff,
    m: &mut u64,
    ss: usize,
    se: usize,
    eob: &mut usize,
) -> Option<()> {
    let mut k = ss;
    if *eob == 0 {
        while k <= se {
            let v = e.sym(h, symctx(k, ss, *m))?;
            let r = (v >> 4) as usize;
            let n = (v & 15) as usize;
            if n > 1 {
                return None;
            }
            if n == 0 && r != 15 {
                *eob = (1usize << r) + e.bit(r, 3)? as usize;
                break;
            }
            if n == 1 {
                e.bit(1, ampctx(k))?;
                let mut zeros = r;
                let mut inserted = false;
                while k <= se {
                    if (*m >> k) & 1 != 0 {
                        corr(e, k)?
                    } else if zeros == 0 {
                        *m |= 1u64 << k;
                        inserted = true;
                        k += 1;
                        break;
                    } else {
                        zeros -= 1
                    }
                    k += 1
                }
                if !inserted {
                    return None;
                }
            } else {
                let mut zeros = 16usize;
                while k <= se && zeros > 0 {
                    if (*m >> k) & 1 != 0 {
                        corr(e, k)?
                    } else {
                        zeros -= 1
                    }
                    k += 1
                }
                if zeros != 0 {
                    return None;
                }
            }
        }
    }
    if *eob > 0 {
        for j in k..=se {
            if (*m >> j) & 1 != 0 {
                corr(e, j)?
            }
        }
        *eob -= 1;
    }
    Some(())
}
fn process(img: &mut Img, sc: &Scan, e: &mut impl Ent) -> Option<()> {
    if sc.ss == 0 {
        let mcus = if sc.comps.len() == 1 {
            let p = img.parts[sc.comps[0].part];
            p.bw.checked_mul(p.bh)?
        } else {
            img.mx.checked_mul(img.my)?
        };
        let count: usize = sc
            .comps
            .iter()
            .map(|c| {
                if sc.comps.len() == 1 {
                    1
                } else {
                    let p = img.parts[c.part];
                    p.h * p.v
                }
            })
            .sum();
        if mcus.checked_mul(count)? > MASK_CAP {
            return None;
        }
        for _ in 0..mcus {
            for c in &sc.comps {
                let p = img.parts[c.part];
                let n = if sc.comps.len() == 1 { 1 } else { p.h * p.v };
                for _ in 0..n {
                    if sc.ah == 0 {
                        let s = e.sym(img.huff[c.dc].as_ref()?, c.part)?;
                        if s > 11 {
                            return None;
                        }
                        e.bit(s as usize, c.part.min(2))?;
                    } else {
                        e.bit(1, 4 + c.part.min(3))?;
                    }
                }
            }
        }
    } else {
        let c = sc.comps[0];
        let h = img.huff[c.ac].as_ref()?;
        let mut eob = 0usize;
        for m in &mut img.mask[c.part] {
            if sc.ah == 0 {
                ac_first(e, h, m, sc.ss, sc.se, &mut eob)?
            } else {
                ac_refine(e, h, m, sc.ss, sc.se, &mut eob)?
            }
        }
        if eob != 0 {
            return None;
        }
    }
    Some(())
}
// Wire: original length/checksum/payload checksum/count. Each scan has a
// pad length+value, and six framed channels (marker prefix + 5 entropy
// streams). A final framed EOI tail. Every channel has strict size caps.
const HEADER: usize = 17;
fn put_channel(out: &mut Vec<u8>, d: &[u8], is_meta: bool, is_sym: bool) -> Option<()> {
    if d.len() > CAP {
        return None;
    }
    if d.is_empty() {
        out.push(3);
        return Some(());
    }
    let mut z = if is_meta {
        ultra::encode_mode(d, 2)
    } else {
        rans_encode(d, is_sym)
    };
    let mut mode = if z.is_some() {
        if is_meta {
            1
        } else {
            2
        }
    } else {
        0
    };
    if !is_meta && !is_sym && d.len() >= 4096 {
        let mut prev = 0u8;
        let b: Vec<u8> = d
            .iter()
            .map(|&v| {
                let q = v ^ (v >> 1) ^ ((prev & 1) << 7);
                prev = v;
                q
            })
            .collect();
        if let Some(v) = rans_encode(&b, false) {
            if v.len() < z.as_ref().map_or(d.len(), Vec::len) {
                z = Some(v);
                mode = 4
            }
        }
        let mut prev = 0u8;
        let b: Vec<u8> = d
            .iter()
            .map(|&v| {
                let q = v ^ prev;
                prev = v;
                q
            })
            .collect();
        if let Some(v) = rans_encode(&b, false) {
            if v.len() < z.as_ref().map_or(d.len(), Vec::len) {
                z = Some(v);
                mode = 5
            }
        }
    }
    let b = z.as_deref().unwrap_or(d);
    out.push(mode);
    var(out, d.len());
    if mode != 0 {
        var(out, b.len())
    }
    out.extend_from_slice(b);
    Some(())
}
fn get_channel(d: &[u8], p: &mut usize, tot: &mut usize) -> R<Vec<u8>> {
    let op = *d.get(*p).ok_or("JPP1 mode")?;
    *p += 1;
    if op == 3 {
        return Ok(Vec::new());
    }
    let n = getvar(d, p)?;
    let z = if op == 0 { n } else { getvar(d, p)? };
    *tot = tot.checked_add(n).ok_or("JPP1 total")?;
    if n == 0 || n > CAP || *tot > RAW_CAP || z > n || z > d.len().saturating_sub(*p) {
        return Err("JPP1 cap".into());
    }
    let b = &d[*p..*p + z];
    *p += z;
    match op {
        0 if n == z => Ok(b.to_vec()),
        1 if z < n => ultra::decode(b, n),
        2 if z < n => rans_decode(b, n),
        4 | 5 if z < n => {
            let mut q = rans_decode(b, n)?;
            let mut prev = 0u8;
            for a in q.iter_mut() {
                let mut v = *a;
                if op == 4 {
                    v ^= (prev & 1) << 7;
                    v ^= v >> 1;
                    v ^= v >> 2;
                    v ^= v >> 4
                } else {
                    v ^= prev
                }
                *a = v;
                prev = v
            }
            Ok(q)
        }
        _ => Err("JPP1 encoding".into()),
    }
}
pub(super) fn identify(d: &[u8]) -> bool {
    if !d.starts_with(b"\xff\xd8\xff") {
        return false;
    }
    let mut p = 2usize;
    for _ in 0..4096 {
        while d.get(p) == Some(&255) {
            p += 1
        }
        let Some(&m) = d.get(p) else { return false };
        p += 1;
        if m == 194 {
            return true;
        }
        if matches!(m,0|216|217|218|192|193|195|197..=199|201..=203|205..=207) {
            return false;
        }
        let Some(n) = be16(d, p) else { return false };
        if n < 2 || n > d.len() - p {
            return false;
        }
        p += n;
    }
    false
}
pub(super) fn encode(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() < 4096 || d.len() > CAP || !identify(d) {
        return None;
    }
    let mut img = Img::new();
    let mut out = vec![0; HEADER];
    out[..4].copy_from_slice(b"JPP1");
    out[4..8].copy_from_slice(&(d.len() as u32).to_le_bytes());
    out[8..12].copy_from_slice(&crc(d).to_le_bytes());
    let mut p = 0usize;
    let mut count = 0usize;
    let mut total = 0usize;
    loop {
        if count == MAX_SCANS {
            return None;
        }
        let start = p;
        let sc = img.prefix(d, &mut p, count == 0, true)?;
        let (raw, next) = scan_raw(d, p)?;
        let mut e = In {
            raw: Bits::new(raw),
            sym: std::array::from_fn(|_| Vec::new()),
            amp: std::array::from_fn(|_| Writer::default()),
        };
        process(&mut img, &sc, &mut e)?;
        let pad = e.raw.remaining();
        if pad >= 8 {
            return None;
        }
        let pv = e.raw.read(pad)? as u8;
        out.extend_from_slice(&[pad as u8, pv]);
        put_channel(&mut out, &d[start..p], true, false)?;
        total = total.checked_add(p - start)?;
        for s in &e.sym {
            total = total.checked_add(s.len())?;
            put_channel(&mut out, s, false, true)?
        }
        for w in e.amp {
            let b = w.finish();
            total = total.checked_add(b.len())?;
            put_channel(&mut out, &b, false, false)?
        }
        if total > RAW_CAP || out.len() >= d.len() {
            return None;
        }
        count += 1;
        p = next;
        if super::tail_ok(&d[p..]) {
            put_channel(&mut out, &d[p..], true, false)?;
            break;
        }
    }
    if out.len() >= d.len() {
        return None;
    }
    out[16] = count as u8;
    let c = crc(&out[HEADER..]);
    out[12..16].copy_from_slice(&c.to_le_bytes());
    Some(out)
}
pub(super) fn decode(d: &[u8], expected: usize) -> R<Vec<u8>> {
    if d.len() < HEADER
        || d.len() >= expected
        || expected < 4096
        || expected > CAP
        || !d.starts_with(b"JPP1")
        || read32(d, 4)? != expected
        || read32(d, 12)? != crc(&d[HEADER..]) as usize
    {
        return Err("JPP1 header/checksum".into());
    }
    let count = d[16] as usize;
    if count == 0 || count > MAX_SCANS {
        return Err("JPP1 scans".into());
    }
    let mut img = Img::new();
    let mut out = Vec::with_capacity(expected);
    let mut p = HEADER;
    let mut total = 0usize;
    for k in 0..count {
        let pad = *d.get(p).ok_or("JPP1 pad")? as usize;
        let pv = *d.get(p + 1).ok_or("JPP1 pad value")? as u32;
        p += 2;
        if pad >= 8 || pv >= (1u32 << pad) {
            return Err("JPP1 pad bounds".into());
        }
        let pre = get_channel(d, &mut p, &mut total)?;
        let mut pos = 0;
        let sc = img
            .prefix(&pre, &mut pos, k == 0, false)
            .ok_or("JPP1 markers")?;
        if pos != pre.len() || pre.len() > expected - out.len() {
            return Err("JPP1 marker length".into());
        }
        out.extend_from_slice(&pre);
        let mut sym: [Vec<u8>; NSYM] = std::array::from_fn(|_| Vec::new());
        for v in &mut sym {
            *v = get_channel(d, &mut p, &mut total)?
        }
        let mut a: [Bits; NAMP] = std::array::from_fn(|_| Bits::new(Vec::new()));
        for v in &mut a {
            *v = Bits::new(get_channel(d, &mut p, &mut total)?)
        }
        let mut e = Out {
            raw: Writer::default(),
            sym,
            pos: [0; NSYM],
            amp: a,
            expected: expected - out.len(),
        };
        process(&mut img, &sc, &mut e).ok_or("JPP1 tokens")?;
        if (0..NSYM).any(|i| e.pos[i] != e.sym[i].len())
            || e.raw.d.len() > expected - out.len()
            || e.amp.iter_mut().any(|v| !v.zero_tail())
        {
            return Err("JPP1 stream end".into());
        }
        e.raw.push(pv, pad);
        if e.raw.n != 0 {
            return Err("JPP1 raw alignment".into());
        }
        for x in e.raw.finish() {
            if out.len() >= expected {
                return Err("JPP1 entropy cap".into());
            }
            out.push(x);
            if x == 255 {
                if out.len() >= expected {
                    return Err("JPP1 stuffed cap".into());
                }
                out.push(0)
            }
        }
    }
    let tail = get_channel(d, &mut p, &mut total)?;
    if p != d.len() || !super::tail_ok(&tail) || tail.len() != expected - out.len() {
        return Err("JPP1 tail".into());
    }
    out.extend_from_slice(&tail);
    if crc(&out) as usize != read32(d, 8)? {
        return Err("JPP1 content CRC".into());
    }
    Ok(out)
}
