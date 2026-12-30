//! GLB structural byte-preserving accessor transforms, standard library only.
const CAP: usize = 16 << 20;
const SPAN_CAP: usize = 65536;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    off: usize,
    count: usize,
    w: usize,
    c: usize,
    index: bool,
}
impl Span {
    fn len(self) -> Option<usize> {
        self.count.checked_mul(self.w)?.checked_mul(self.c)
    }
    fn end(self) -> Option<usize> {
        self.off.checked_add(self.len()?)
    }
}
fn u32at(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn le(o: &mut Vec<u8>, x: usize) {
    o.extend_from_slice(&(x as u32).to_le_bytes())
}
enum J<'a> {
    Obj(Vec<(&'a [u8], J<'a>)>),
    Arr(Vec<J<'a>>),
    Str(&'a [u8]),
    Num(usize),
    Other,
}
impl<'a> J<'a> {
    fn get(&self, k: &[u8]) -> Option<&J<'a>> {
        if let J::Obj(v) = self {
            let mut m = v.iter().filter(|x| x.0 == k);
            let a = m.next()?;
            if m.next().is_none() {
                Some(&a.1)
            } else {
                None
            }
        } else {
            None
        }
    }
    fn arr(&self) -> Option<&[J<'a>]> {
        if let J::Arr(v) = self {
            Some(v)
        } else {
            None
        }
    }
    fn num(&self) -> Option<usize> {
        if let J::Num(v) = self {
            Some(*v)
        } else {
            None
        }
    }
    fn st(&self) -> Option<&'a [u8]> {
        if let J::Str(s) = self {
            Some(*s)
        } else {
            None
        }
    }
    fn n(&self, k: &[u8]) -> Option<usize> {
        self.get(k)?.num()
    }
    fn def(&self, k: &[u8], v: usize) -> Option<usize> {
        if let J::Obj(xs) = self {
            if xs.iter().any(|x| x.0 == k) {
                self.n(k)
            } else {
                Some(v)
            }
        } else {
            None
        }
    }
    fn has(&self, k: &[u8]) -> bool {
        matches!(self,J::Obj(v) if v.iter().any(|x|x.0==k))
    }
}
struct P<'a> {
    d: &'a [u8],
    p: usize,
    nodes: usize,
}
impl<'a> P<'a> {
    fn ws(&mut self) {
        while matches!(self.d.get(self.p), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.p += 1;
        }
    }
    fn eat(&mut self, b: u8) -> Option<()> {
        self.ws();
        if self.d.get(self.p) == Some(&b) {
            self.p += 1;
            Some(())
        } else {
            None
        }
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        self.eat(b'"')?;
        let start = self.p;
        loop {
            let b = *self.d.get(self.p)?;
            self.p += 1;
            match b {
                b'"' => return self.d.get(start..self.p - 1),
                0..=31 => return None,
                b'\\' => {
                    let e = *self.d.get(self.p)?;
                    self.p += 1;
                    match e {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => (),
                        b'u' => {
                            for _ in 0..4 {
                                if !self.d.get(self.p)?.is_ascii_hexdigit() {
                                    return None;
                                }
                                self.p += 1
                            }
                        }
                        _ => return None,
                    }
                }
                _ => (),
            }
        }
    }
    fn val(&mut self, depth: usize) -> Option<J<'a>> {
        self.ws();
        self.nodes += 1;
        if depth > 64 || self.nodes > 500000 {
            return None;
        }
        match *self.d.get(self.p)? {
            b'{' => {
                self.p += 1;
                self.ws();
                let mut v = Vec::new();
                if self.d.get(self.p) == Some(&b'}') {
                    self.p += 1;
                    return Some(J::Obj(v));
                }
                loop {
                    let k = self.string()?;
                    self.eat(b':')?;
                    let x = self.val(depth + 1)?;
                    v.push((k, x));
                    self.ws();
                    if self.d.get(self.p) == Some(&b'}') {
                        self.p += 1;
                        break;
                    }
                    self.eat(b',')?;
                }
                Some(J::Obj(v))
            }
            b'[' => {
                self.p += 1;
                self.ws();
                let mut v = Vec::new();
                if self.d.get(self.p) == Some(&b']') {
                    self.p += 1;
                    return Some(J::Arr(v));
                }
                loop {
                    v.push(self.val(depth + 1)?);
                    self.ws();
                    if self.d.get(self.p) == Some(&b']') {
                        self.p += 1;
                        break;
                    }
                    self.eat(b',')?;
                }
                Some(J::Arr(v))
            }
            b'"' => Some(J::Str(self.string()?)),
            b't' | b'f' | b'n' => {
                let s = match self.d[self.p] {
                    b't' => &b"true"[..],
                    b'f' => &b"false"[..],
                    _ => &b"null"[..],
                };
                if self.d.get(self.p..self.p.checked_add(s.len())?)? != s {
                    return None;
                }
                self.p += s.len();
                Some(J::Other)
            }
            b'-' | b'0'..=b'9' => {
                let a = self.p;
                if self.d[self.p] == b'-' {
                    self.p += 1;
                }
                let first = *self.d.get(self.p)?;
                if first == b'0' {
                    self.p += 1;
                } else if (b'1'..=b'9').contains(&first) {
                    self.p += 1;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                } else {
                    return None;
                }
                if self.d.get(self.p) == Some(&b'.') {
                    self.p += 1;
                    let k = self.p;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                    if k == self.p {
                        return None;
                    }
                }
                if matches!(self.d.get(self.p), Some(b'e' | b'E')) {
                    self.p += 1;
                    if matches!(self.d.get(self.p), Some(b'+' | b'-')) {
                        self.p += 1;
                    }
                    let k = self.p;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                    if k == self.p {
                        return None;
                    }
                }
                let x = std::str::from_utf8(self.d.get(a..self.p)?).ok()?;
                Some(x.parse::<usize>().ok().map_or(J::Other, J::Num))
            }
            _ => None,
        }
    }
}
fn spans(d: &[u8], static_only: bool) -> Option<Vec<Span>> {
    spans_lim(d, static_only, CAP)
}
fn spans_lim(d: &[u8], static_only: bool, cap: usize) -> Option<Vec<Span>> {
    if d.len() < 28
        || d.len() > cap
        || d.get(..4)? != b"glTF"
        || u32at(d, 4)? != 2
        || u32at(d, 8)? != d.len()
    {
        return None;
    }
    let jn = u32at(d, 12)?;
    if d.get(16..20)? != b"JSON" || jn % 4 != 0 {
        return None;
    }
    let json = d.get(20..20usize.checked_add(jn)?)?;
    std::str::from_utf8(json).ok()?;
    let mut p = P {
        d: json,
        p: 0,
        nodes: 0,
    };
    let tree = p.val(0)?;
    p.ws();
    if p.p != json.len() {
        return None;
    }
    if static_only
        && (tree
            .get(b"skins")
            .and_then(J::arr)
            .is_some_and(|x| !x.is_empty())
            || tree
                .get(b"animations")
                .and_then(J::arr)
                .is_some_and(|x| !x.is_empty()))
    {
        return None;
    }
    let mut pos = 20 + jn;
    let mut bin = None;
    while pos < d.len() {
        let n = u32at(d, pos)?;
        let t = d.get(pos + 4..pos + 8)?;
        let start = pos.checked_add(8)?;
        let end = start.checked_add(n)?;
        if n % 4 != 0 || end > d.len() {
            return None;
        }
        if t == b"BIN\0" {
            if bin.is_some() {
                return None;
            }
            bin = Some((start, n));
        }
        pos = end;
    }
    let (base, binlen) = bin?;
    let buffers = tree.get(b"buffers")?.arr()?;
    let buffer = buffers.first()?;
    if buffer.has(b"uri") {
        return None;
    }
    let blen = buffer.n(b"byteLength")?;
    if blen > binlen || binlen - blen > 3 {
        return None;
    }
    let views = tree.get(b"bufferViews")?.arr()?;
    let acc = tree.get(b"accessors")?.arr()?;
    if views.len() > SPAN_CAP || acc.len() > SPAN_CAP {
        return None;
    }
    let mut out = Vec::new();
    for a in acc {
        if a.has(b"sparse") {
            continue;
        }
        let Some(v) = a.n(b"bufferView").and_then(|i| views.get(i)) else {
            continue;
        };
        if v.n(b"buffer") != Some(0) || v.has(b"extensions") {
            continue;
        }
        let Some(vo) = v.def(b"byteOffset", 0) else {
            continue;
        };
        let Some(vl) = v.n(b"byteLength") else {
            continue;
        };
        if vo.checked_add(vl)? > blen {
            return None;
        }
        let Some(ao) = a.def(b"byteOffset", 0) else {
            continue;
        };
        let Some(count) = a.n(b"count") else { continue };
        let Some(ct) = a.n(b"componentType") else {
            continue;
        };
        let w = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => continue,
        };
        let c = match a.get(b"type").and_then(J::st) {
            Some(b"SCALAR") => 1,
            Some(b"VEC2") => 2,
            Some(b"VEC3") => 3,
            Some(b"VEC4") => 4,
            _ => continue,
        };
        let isidx =
            c == 1 && (ct == 5121 || ct == 5123 || ct == 5125) && v.n(b"target") == Some(34963);
        let elem = w * c;
        let Some(stride) = v.def(b"byteStride", elem) else {
            continue;
        };
        if stride != elem {
            continue;
        }
        let len = count.checked_mul(elem)?;
        if ao.checked_add(len)? > vl {
            return None;
        }
        if count < 16 || len < 64 {
            continue;
        }
        out.push(Span {
            off: base.checked_add(vo)?.checked_add(ao)?,
            count,
            w,
            c,
            index: isidx,
        });
    }
    // Exact duplicate accessor aliases may share one transform, overlapping regions
    // cannot. Keep no ambiguous overlapping spans (including nested ranges).
    out.sort_unstable_by_key(|s| (s.off, s.len().unwrap_or(0), s.w, s.c, s.index));
    out.dedup_by(|a, b| a.off == b.off && a.count == b.count && a.w == b.w && a.c == b.c);
    let mut safe = Vec::new();
    let mut i = 0;
    while i < out.len() {
        let mut end = out[i].end()?;
        let mut j = i + 1;
        while j < out.len() && out[j].off < end {
            end = end.max(out[j].end()?);
            j += 1;
        }
        if j == i + 1 {
            safe.push(out[i]);
        }
        i = j;
    }
    Some(safe)
}
fn word(d: &[u8], s: Span, r: usize, c: usize) -> u32 {
    let off = (r * s.c + c) * s.w;
    let mut b = [0u8; 4];
    b[..s.w].copy_from_slice(&d[off..off + s.w]);
    u32::from_le_bytes(b)
}
fn mask(w: usize) -> u32 {
    if w == 4 {
        u32::MAX
    } else {
        (1u32 << (8 * w)) - 1
    }
}
fn zz(v: u32, w: usize) -> u32 {
    let m = mask(w);
    let v = v & m;
    ((v << 1) ^ 0u32.wrapping_sub(v >> (8 * w - 1))) & m
}
fn unzz(v: u32, w: usize) -> u32 {
    ((v >> 1) ^ 0u32.wrapping_sub(v & 1)) & mask(w)
}
fn pred(d: &[u8], s: Span, r: usize, c: usize, m: u8) -> u32 {
    match m {
        5 => {
            if r >= 2 {
                word(d, s, r - 1, c)
                    .wrapping_mul(2)
                    .wrapping_sub(word(d, s, r - 2, c))
            } else if r > 0 {
                word(d, s, r - 1, c)
            } else {
                0
            }
        }
        6 => {
            if r >= 3 {
                word(d, s, r - 3, c)
            } else {
                0
            }
        }
        7 => {
            if r % 3 != 0 {
                word(d, s, r - r % 3, c)
            } else if r >= 3 {
                word(d, s, r - 3, c)
            } else {
                0
            }
        }
        4 => {
            if r >= 2 {
                word(d, s, r - 2, c)
            } else {
                0
            }
        }
        _ => {
            if r > 0 {
                word(d, s, r - 1, c)
            } else {
                0
            }
        }
    }
}
fn residual(d: &[u8], s: Span, r: usize, c: usize, m: u8) -> u32 {
    let v = word(d, s, r, c);
    match m {
        1 => v,
        2 | 4 => v ^ pred(d, s, r, c, m),
        3 | 5 | 6 | 7 => zz(v.wrapping_sub(pred(d, s, r, c, m)), s.w),
        _ => v,
    }
}

#[inline(always)]
unsafe fn word_fast<const W: usize>(p: *const u8, off: usize) -> u32 {
    if W == 4 {
        u32::from_le(std::ptr::read_unaligned(p.add(off) as *const u32))
    } else if W == 2 {
        u16::from_le(std::ptr::read_unaligned(p.add(off) as *const u16)) as u32
    } else {
        *p.add(off) as u32
    }
}
#[inline(always)]
unsafe fn write_fast<const W: usize>(p: *mut u8, off: usize, x: u32) {
    if W == 4 {
        std::ptr::write_unaligned(p.add(off) as *mut u32, x.to_le());
    } else if W == 2 {
        std::ptr::write_unaligned(p.add(off) as *mut u16, (x as u16).to_le());
    } else {
        *p.add(off) = x as u8;
    }
}
#[inline(always)]
fn predictor<const M: u8>(r: usize, p1: u32, p2: u32, p3: u32, tri: u32) -> u32 {
    match M {
        1 => 0,
        4 => p2,
        5 => {
            if r >= 2 {
                p1.wrapping_mul(2).wrapping_sub(p2)
            } else {
                p1
            }
        }
        6 => p3,
        7 => tri,
        _ => p1,
    }
}
fn plane<const W: usize, const M: u8>(d: &[u8], out: &mut [u8], s: Span, inv: bool) {
    let n = s.count;
    let stride = s.c * W;
    assert_eq!(s.w, W);
    assert_eq!(d.len(), n * stride);
    assert_eq!(out.len(), d.len());
    let ap = d.as_ptr();
    let bp = out.as_mut_ptr();
    let mask = mask(W);
    for c in 0..s.c {
        let (mut p1, mut p2, mut p3, mut tri) = (0u32, 0u32, 0u32, 0u32);
        // Geometry validated and disjoint input/output slices. Constant W limits all
        // loads and stores to the checked n*stride accessor range.
        for r in 0..n {
            let p = r * stride + c * W;
            let q = c * W * n + r;
            let pred = predictor::<M>(r, p1, p2, p3, tri);
            let x = unsafe {
                if !inv {
                    let x = word_fast::<W>(ap, p);
                    let v = if M == 1 {
                        x
                    } else if M == 2 || M == 4 {
                        x ^ pred
                    } else {
                        zz(x.wrapping_sub(pred), W)
                    };
                    *bp.add(q) = v as u8;
                    if W >= 2 {
                        *bp.add(q + n) = (v >> 8) as u8;
                    }
                    if W == 4 {
                        *bp.add(q + 2 * n) = (v >> 16) as u8;
                        *bp.add(q + 3 * n) = (v >> 24) as u8;
                    }
                    x
                } else {
                    let mut v = *ap.add(q) as u32;
                    if W >= 2 {
                        v |= (*ap.add(q + n) as u32) << 8;
                    }
                    if W == 4 {
                        v |= (*ap.add(q + 2 * n) as u32) << 16 | (*ap.add(q + 3 * n) as u32) << 24;
                    }
                    let x = (if M == 1 {
                        v
                    } else if M == 2 || M == 4 {
                        v ^ pred
                    } else {
                        unzz(v, W).wrapping_add(pred)
                    }) & mask;
                    write_fast::<W>(bp, p, x);
                    x
                }
            };
            p3 = p2;
            p2 = p1;
            p1 = x;
            if M == 7 && r % 3 == 0 {
                tri = x;
            }
        }
    }
}
fn plane_dispatch<const W: usize>(d: &[u8], out: &mut [u8], s: Span, m: u8, inv: bool) {
    match m {
        1 => plane::<W, 1>(d, out, s, inv),
        2 => plane::<W, 2>(d, out, s, inv),
        3 => plane::<W, 3>(d, out, s, inv),
        4 => plane::<W, 4>(d, out, s, inv),
        5 => plane::<W, 5>(d, out, s, inv),
        6 => plane::<W, 6>(d, out, s, inv),
        7 => plane::<W, 7>(d, out, s, inv),
        _ => unreachable!(),
    }
}
fn apply(d: &[u8], out: &mut [u8], s: Span, m: u8, inv: bool) {
    if m <= 7 {
        match s.w {
            1 => return plane_dispatch::<1>(d, out, s, m, inv),
            2 => return plane_dispatch::<2>(d, out, s, m, inv),
            4 => return plane_dispatch::<4>(d, out, s, m, inv),
            _ => (),
        }
    }
    let layout = m;
    let m = match m {
        8 | 10 => 3,
        9 | 12 => 2,
        11 => 1,
        _ => m,
    };
    let at_byte = |r: usize, c: usize, b: usize| -> usize {
        if layout == 8 || layout == 9 {
            (r * s.c + c) * s.w + b
        } else if layout >= 10 {
            let a = (r / 256) * 256;
            let n = 256.min(s.count - a);
            a * s.c * s.w + (c * s.w + b) * n + (r - a)
        } else {
            (c * s.w + b) * s.count + r
        }
    };
    let mask = mask(s.w);
    for r in 0..s.count {
        for c in 0..s.c {
            if !inv {
                let v = residual(d, s, r, c, m);
                for b in 0..s.w {
                    out[at_byte(r, c, b)] = (v >> (8 * b)) as u8;
                }
            } else {
                let mut v = 0u32;
                for b in 0..s.w {
                    v |= (d[at_byte(r, c, b)] as u32) << (8 * b);
                }
                let x = match m {
                    1 => v,
                    2 | 4 => v ^ pred(out, s, r, c, m),
                    3 | 5 | 6 | 7 => unzz(v, s.w).wrapping_add(pred(out, s, r, c, m)),
                    _ => v,
                } & mask;
                let at = (r * s.c + c) * s.w;
                out[at..at + s.w].copy_from_slice(&x.to_le_bytes()[..s.w]);
            }
        }
    }
}

fn score_fast<const W: usize, const M: u8>(
    d: &[u8],
    s: Span,
    windows: usize,
    each: usize,
    cache: &mut [f64],
) -> f64 {
    let planes = W * s.c;
    let n = (windows * each) as u32;
    let mut hist = vec![[0u32; 256]; planes];
    let mut ch = vec![0u32; planes];
    let mut prev = vec![0u8; planes];
    let stride = W * s.c;
    let p = d.as_ptr();
    assert_eq!(d.len(), s.count * stride);
    for w in 0..windows {
        let start = if windows == 1 {
            0
        } else {
            (s.count - each) * w / (windows - 1)
        };
        for r in start..start + each {
            for c in 0..s.c {
                let off = r * stride + c * W;
                let v = unsafe {
                    let x = word_fast::<W>(p, off);
                    let pr = if M == 1 {
                        0
                    } else if M == 4 {
                        if r >= 2 {
                            word_fast::<W>(p, off - 2 * stride)
                        } else {
                            0
                        }
                    } else if M == 5 {
                        if r >= 2 {
                            word_fast::<W>(p, off - stride)
                                .wrapping_mul(2)
                                .wrapping_sub(word_fast::<W>(p, off - 2 * stride))
                        } else if r > 0 {
                            word_fast::<W>(p, off - stride)
                        } else {
                            0
                        }
                    } else if M == 6 {
                        if r >= 3 {
                            word_fast::<W>(p, off - 3 * stride)
                        } else {
                            0
                        }
                    } else if M == 7 {
                        if r % 3 != 0 {
                            word_fast::<W>(p, off - (r % 3) * stride)
                        } else if r >= 3 {
                            word_fast::<W>(p, off - 3 * stride)
                        } else {
                            0
                        }
                    } else if r > 0 {
                        word_fast::<W>(p, off - stride)
                    } else {
                        0
                    };
                    if M == 1 {
                        x
                    } else if M == 2 || M == 4 {
                        x ^ pr
                    } else {
                        zz(x.wrapping_sub(pr), W)
                    }
                };
                for b in 0..W {
                    let k = c * W + b;
                    let x = (v >> (8 * b)) as u8;
                    hist[k][x as usize] += 1;
                    if r != start && prev[k] != x {
                        ch[k] += 1;
                    }
                    prev[k] = x;
                }
            }
        }
    }
    let mut sum = 0.;
    for k in 0..planes {
        let e = hist[k]
            .iter()
            .filter(|&&x| x > 0)
            .map(|&x| {
                let i = x as usize;
                if cache[i].is_nan() {
                    let f = x as f64;
                    cache[i] = f * (n as f64 / f).log2();
                }
                cache[i]
            })
            .sum::<f64>();
        sum += e + 0.75 * ch[k] as f64;
    }
    sum / n as f64
}
fn score_dispatch<const W: usize>(
    d: &[u8],
    s: Span,
    m: u8,
    w: usize,
    e: usize,
    c: &mut [f64],
) -> f64 {
    match m {
        1 => score_fast::<W, 1>(d, s, w, e, c),
        2 => score_fast::<W, 2>(d, s, w, e, c),
        3 => score_fast::<W, 3>(d, s, w, e, c),
        4 => score_fast::<W, 4>(d, s, w, e, c),
        5 => score_fast::<W, 5>(d, s, w, e, c),
        6 => score_fast::<W, 6>(d, s, w, e, c),
        7 => score_fast::<W, 7>(d, s, w, e, c),
        _ => unreachable!(),
    }
}
fn choose_with(d: &[u8], s: Span, light: bool) -> u8 {
    let windows = if light {
        3.min((s.count + 255) / 256)
    } else {
        8.min((s.count + 511) / 512)
    };
    let each = if light {
        256.min(s.count)
    } else {
        512.min(s.count)
    };
    let mut cache = vec![f64::NAN; windows * each + 1];
    let mut score = |m| match s.w {
        1 => score_dispatch::<1>(d, s, m, windows, each, &mut cache),
        2 => score_dispatch::<2>(d, s, m, windows, each, &mut cache),
        _ => score_dispatch::<4>(d, s, m, windows, each, &mut cache),
    };
    let mut best = (score(1), 1u8);
    for m in 2..=7 {
        if m >= 6 && !(s.index || s.c == 1 && s.w >= 2) {
            continue;
        }
        let v = score(m);
        if v + 0.015 < best.0 {
            best = (v, m);
        }
    }
    best.1
}
#[allow(dead_code)]
fn choose(d: &[u8], s: Span) -> u8 {
    choose_with(d, s, false)
}

fn make_kind(data: &[u8], force: u8, light: bool, static_only: bool) -> Option<Vec<u8>> {
    let spans = spans(data, static_only)?;
    let spans: Vec<_> = spans
        .into_iter()
        .filter(|s| !(s.w == 1 && s.c == 1))
        .collect();
    if spans.is_empty() {
        return None;
    }
    let head = 12usize.checked_add(spans.len().checked_mul(12)?)?;
    if head.checked_add(data.len())? > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(head + data.len());
    out.extend_from_slice(b"GLT1");
    le(&mut out, data.len());
    le(&mut out, spans.len());
    for s in &spans {
        let end = s.end()?;
        let d = data.get(s.off..end)?;
        let m = if force == 0 {
            choose_with(d, *s, light)
        } else if (force == 6 || force == 7) && s.c != 1 {
            choose_with(d, *s, light)
        } else {
            force
        };
        if m < 1 || m > 12 {
            return None;
        }
        le(&mut out, s.off);
        le(&mut out, s.count);
        out.extend_from_slice(&[s.w as u8, s.c as u8, m, 0]);
    }
    out.extend_from_slice(data);
    for (i, s) in spans.into_iter().enumerate() {
        let end = s.end()?;
        let m = out[12 + 12 * i + 10];
        apply(
            data.get(s.off..end)?,
            out.get_mut(head + s.off..head + end)?,
            s,
            m,
            false,
        );
    }
    Some(out)
}
/// Exact same mode selection/GLT1 bytes as original adaptive implementation.
pub fn encode(data: &[u8]) -> Option<Vec<u8>> {
    make_kind(data, 0, false, false)
}
#[allow(dead_code)]
pub fn encode_variant(data: &[u8], mode: u8) -> Option<Vec<u8>> {
    make_kind(data, mode, false, false)
}
/// Experimental bounded smaller sample for static meshes; fallback full
/// adaptive on animations/skins/unsupported structures.
#[allow(dead_code)]
pub fn encode_light(data: &[u8]) -> Option<Vec<u8>> {
    make_kind(data, 0, true, true).or_else(|| encode(data))
}
#[allow(dead_code)]
pub fn encode_static(data: &[u8]) -> Option<Vec<u8>> {
    make_kind(data, 3, false, true).or_else(|| encode(data))
}
fn decode_impl(encoded: &[u8], expected: usize) -> Option<Vec<u8>> {
    if expected > CAP
        || encoded.len() > CAP
        || encoded.get(..4)? != b"GLT1"
        || u32at(encoded, 4)? != expected
    {
        return None;
    }
    let n = u32at(encoded, 8)?;
    if n == 0 || n > SPAN_CAP {
        return None;
    }
    let start = 12usize.checked_add(n.checked_mul(12)?)?;
    let body = encoded.get(start..)?;
    if body.len() != expected {
        return None;
    }
    let spans = spans(body, false)?;
    let mut out = body.to_vec();
    let mut prev = 0usize;
    let mut si = 0usize;
    for i in 0..n {
        let at = 12 + i * 12;
        let off = u32at(encoded, at)?;
        let count = u32at(encoded, at + 4)?;
        let w = *encoded.get(at + 8)? as usize;
        let c = *encoded.get(at + 9)? as usize;
        let m = *encoded.get(at + 10)?;
        if ![1, 2, 4].contains(&w)
            || !(1..=4).contains(&c)
            || !(1..=12).contains(&m)
            || *encoded.get(at + 11)? != 0
            || off < prev
        {
            return None;
        }
        while si < spans.len() && spans[si].off < off {
            si += 1;
        }
        let s = *spans.get(si)?;
        if s.off != off || s.count != count || s.w != w || s.c != c {
            return None;
        }
        let end = s.end()?;
        if end > expected {
            return None;
        }
        apply(body.get(off..end)?, out.get_mut(off..end)?, s, m, true);
        prev = end;
        si += 1;
    }
    Some(out)
}
pub fn decode(encoded: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    decode_impl(encoded, expected).ok_or_else(|| "invalid GLT1 structural transform".to_string())
}

// GLB2: Large/textured glTF 2.0 (.glb up to 256 MiB) lossless container for mode=17.
// Losslessly recompresses embedded JPEG textures in parallel (JPR1/JPP1), applies reversible
// glb9 accessor transforms on 3D geometry, and compresses the remaining buffer in parallel <=16 MiB BWT chunks.
pub const MAGIC2: &[u8; 4] = b"GLB2";
const GLB2_CAP: usize = 256 << 20;

fn parse_glb_jpegs(d: &[u8]) -> Option<Vec<(usize, usize)>> {
    if d.len() < 28
        || d.len() > GLB2_CAP
        || d.get(..4)? != b"glTF"
        || u32at(d, 4)? != 2
        || u32at(d, 8)? != d.len()
    {
        return None;
    }
    let jn = u32at(d, 12)?;
    if d.get(16..20)? != b"JSON" || jn % 4 != 0 {
        return None;
    }
    let json = d.get(20..20usize.checked_add(jn)?)?;
    std::str::from_utf8(json).ok()?;
    let mut p = P {
        d: json,
        p: 0,
        nodes: 0,
    };
    let tree = p.val(0)?;
    p.ws();
    if p.p != json.len() {
        return None;
    }
    let mut pos = 20 + jn;
    let mut bin = None;
    while pos < d.len() {
        let n = u32at(d, pos)?;
        let t = d.get(pos + 4..pos + 8)?;
        let start = pos.checked_add(8)?;
        let end = start.checked_add(n)?;
        if n % 4 != 0 || end > d.len() {
            return None;
        }
        if t == b"BIN\0" {
            if bin.is_some() {
                return None;
            }
            bin = Some((start, n));
        }
        pos = end;
    }
    let (base, binlen) = bin?;
    let views = tree.get(b"bufferViews").and_then(J::arr)?;
    let mut raw: Vec<(usize, usize)> = Vec::new();
    if let Some(imgs) = tree.get(b"images").and_then(J::arr) {
        for im in imgs {
            let Some(mime) = im.get(b"mimeType").and_then(J::st) else {
                continue;
            };
            if mime != b"image/jpeg" && mime != b"image/jpg" {
                continue;
            }
            let Some(v) = im.n(b"bufferView").and_then(|i| views.get(i)) else {
                continue;
            };
            if v.n(b"buffer") != Some(0) {
                continue;
            }
            let Some(vo) = v.def(b"byteOffset", 0) else {
                continue;
            };
            let Some(vl) = v.n(b"byteLength") else {
                continue;
            };
            if vl < 4096 || vl > (16 << 20) || vo.checked_add(vl)? > binlen {
                continue;
            }
            let off = base.checked_add(vo)?;
            if d.get(off..off + 3) == Some(&[0xff, 0xd8, 0xff]) {
                raw.push((off, vl));
            }
        }
    }
    raw.sort_unstable();
    raw.dedup();
    let mut safe = Vec::new();
    let mut last_end = 0usize;
    for (off, len) in raw {
        if off >= last_end {
            safe.push((off, len));
            last_end = off + len;
        }
    }
    Some(safe)
}

pub fn pack_glb2(
    d: &[u8],
    workers: usize,
    lean: &crate::codec::Codec,
    full: &crate::codec::Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 65536 || d.len() > GLB2_CAP || !d.starts_with(b"glTF") {
        return None;
    }
    let jpegs = parse_glb_jpegs(d)?;
    if d.len() <= CAP && jpegs.is_empty() {
        return None;
    }
    let all_spans = spans_lim(d, false, GLB2_CAP).unwrap_or_default();
    let geo_spans: Vec<Span> = all_spans
        .into_iter()
        .filter(|s| {
            if s.w == 1 && s.c == 1 {
                return false;
            }
            let Some(se) = s.end() else { return false };
            !jpegs.iter().any(|&(jo, jl)| s.off < jo + jl && jo < se)
        })
        .collect();
    if geo_spans.is_empty() && jpegs.is_empty() {
        return None;
    }

    // 1) Build transformed copy (only non-JPEG geometry transformed) + excise JPEG bytes into `rest`
    let mut work = d.to_vec();
    let mut span_modes: Vec<u8> = Vec::with_capacity(geo_spans.len());
    for s in &geo_spans {
        let end = s.end()?;
        let m = choose_with(&d[s.off..end], *s, true);
        apply(&d[s.off..end], &mut work[s.off..end], *s, m, false);
        span_modes.push(m);
    }
    let jpeg_total: usize = jpegs.iter().map(|x| x.1).sum();
    let mut rest = Vec::with_capacity(d.len() - jpeg_total);
    let mut cur = 0usize;
    for &(jo, jl) in &jpegs {
        rest.extend_from_slice(&work[cur..jo]);
        cur = jo + jl;
    }
    rest.extend_from_slice(&work[cur..]);
    drop(work);

    // 2) Build parallel jobs: JPEG spans + rest continuous chain (mode=3) or parallel BWT/LZM chunks (mode=0/1/2)
    let fast_bwt = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    let use_dp = std::env::var_os("ASYM_PEB2_NODP").is_none();
    let hc = if fast_bwt { 4usize } else { 14usize };
    // In Balanced mode, parallel 16 MiB chunks run across all cores (3-4x faster pack on 50-100 MB GLBs!)
    // while Max mode keeps continuous match9 DP chain when 16..64 MiB for maximum ratio.
    let chain_rest =
        !fast_bwt && !rest.is_empty() && rest.len() > (16 << 20) && rest.len() <= (64 << 20);
    let rest_ranges: Vec<(usize, usize)> = if !rest.is_empty() && !chain_rest {
        let nblk = rest.len().div_ceil(16 << 20);
        let mut v = Vec::with_capacity(nblk);
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = rest.len() - off;
            let left = nblk - bi;
            let len = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            v.push((off, len));
            off += len;
        }
        v
    } else {
        Vec::new()
    };
    let nj = jpegs.len();
    let nr = rest_ranges.len();
    let jpeg_out: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let rest_chunk_out: Vec<std::sync::Mutex<Option<(usize, u8, Vec<u8>)>>> =
        (0..nr).map(|_| std::sync::Mutex::new(None)).collect();
    let rest_blocks: std::sync::Mutex<Vec<(usize, u8, Vec<u8>)>> =
        std::sync::Mutex::new(Vec::new());
    let next_j = std::sync::atomic::AtomicUsize::new(0);
    let next_r = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min((nj + nr.max(1)).max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        let rref = &rest;
        let rr_ref = &rest_ranges;
        let rc_out = &rest_chunk_out;
        let rb_out = &rest_blocks;
        let jref = &jpegs;
        let jout = &jpeg_out;
        let nxt_j = &next_j;
        let nxt_r = &next_r;
        for tid in 0..nthreads {
            hs.push(sc.spawn(move || {
                if chain_rest && tid == 0 && !rref.is_empty() {
                    let mut blks: Vec<(usize, u8, Vec<u8>)> = Vec::new();
                    let chain = crate::match9::encode_group_chain_dp(
                        rref,
                        16 << 20,
                        hc,
                        135,
                        use_dp,
                        |b: &[u8]| lean.pack(full, b, strong, gate).ok(),
                    );
                    let mut boff = 0usize;
                    for (blen, lzm) in chain {
                        let sl = &rref[boff..boff + blen];
                        boff += blen;
                        let (m, bytes) = match lzm {
                            Some(v) if v.len() < blen => (3u8, v),
                            _ => (0u8, sl.to_vec()),
                        };
                        blks.push((blen, m, bytes));
                    }
                    *rb_out.lock().unwrap() = blks;
                }
                // Compress non-chained rest chunks in parallel across all workers!
                loop {
                    let ri = nxt_r.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if ri >= rr_ref.len() {
                        break;
                    }
                    let (off, len) = rr_ref[ri];
                    let sl = &rref[off..off + len];
                    let mut best_m = 0u8;
                    let mut best = sl.to_vec();
                    if fast_bwt {
                        if let Ok(nv) = lean.pack_r12(sl) {
                            if nv.len() < best.len() {
                                best_m = 2;
                                best = nv;
                            }
                        }
                    } else {
                        let chain = crate::match9::encode_group_chain_dp(
                            sl,
                            len.max(65536),
                            hc,
                            135,
                            use_dp,
                            |b: &[u8]| lean.pack(full, b, strong, gate).ok(),
                        );
                        if chain.len() == 1 {
                            if let Some(ref v) = chain[0].1 {
                                if v.len() < best.len() {
                                    best_m = 1;
                                    best = v.clone();
                                }
                            }
                        }
                        if let Ok(nv) = lean.pack(full, sl, strong, gate) {
                            if nv.len() < best.len() {
                                best_m = 2;
                                best = nv;
                            }
                        }
                    }
                    *rc_out[ri].lock().unwrap() = Some((len, best_m, best));
                }
                // Compress JPEGs in parallel across all workers
                loop {
                    let ji = nxt_j.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if ji >= nj {
                        break;
                    }
                    let (jo, jl) = jref[ji];
                    let sl = &d[jo..jo + jl];
                    let mut best_m = 0u8;
                    let mut best = sl.to_vec();
                    if let Some(z) = crate::image::encode_mode(sl, 2)
                        .or_else(|| crate::image::encode_progressive(sl))
                    {
                        if z.len() < best.len() {
                            best_m = 1;
                            best = z;
                        }
                    }
                    *jout[ji].lock().unwrap() = Some((best_m, best));
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });
    let rblks = if chain_rest {
        rest_blocks.into_inner().unwrap()
    } else {
        let mut v = Vec::with_capacity(nr);
        for ri in 0..nr {
            v.push(rest_chunk_out[ri].lock().unwrap().take()?);
        }
        v
    };
    let nc = rblks.len();

    let mut out = Vec::with_capacity(d.len() / 2);
    out.extend_from_slice(MAGIC2);
    le(&mut out, d.len());
    out.extend_from_slice(&crate::image::crc(d).to_le_bytes());
    le(&mut out, geo_spans.len());
    for (s, &m) in geo_spans.iter().zip(span_modes.iter()) {
        le(&mut out, s.off);
        le(&mut out, s.count);
        out.extend_from_slice(&[s.w as u8, s.c as u8, m, 0]);
    }
    le(&mut out, nj);
    for ji in 0..nj {
        let (jo, jl) = jpegs[ji];
        let (m, bytes) = jpeg_out[ji].lock().unwrap().take()?;
        le(&mut out, jo);
        le(&mut out, jl);
        out.push(m);
        le(&mut out, bytes.len());
        out.extend_from_slice(&bytes);
    }
    le(&mut out, rest.len());
    le(&mut out, nc);
    for (cl, m, bytes) in rblks {
        le(&mut out, cl);
        out.push(m);
        le(&mut out, bytes.len());
        out.extend_from_slice(&bytes);
    }
    if out.len() >= d.len() {
        return None;
    }
    Some(out)
}

pub fn unpack_glb2(
    b: &[u8],
    expected: usize,
    workers: usize,
    lean: &crate::codec::Codec,
) -> Result<Vec<u8>, String> {
    if b.len() < 16 || &b[..4] != MAGIC2 || expected < 65536 || expected > GLB2_CAP {
        return Err("GLB2 header".into());
    }
    if u32at(b, 4) != Some(expected) {
        return Err("GLB2 expected len".into());
    }
    let want_crc = u32at(b, 8).ok_or("GLB2 crc")? as u32;
    let ngeo = u32at(b, 12).ok_or("GLB2 ngeo")?;
    if ngeo > SPAN_CAP {
        return Err("GLB2 ngeo cap".into());
    }
    let mut pos = 16usize;
    let mut geo = Vec::with_capacity(ngeo);
    for _ in 0..ngeo {
        if pos + 12 > b.len() {
            return Err("GLB2 geo trunc".into());
        }
        let off = u32at(b, pos).ok_or("GLB2 goff")?;
        let count = u32at(b, pos + 4).ok_or("GLB2 gcnt")?;
        let w = b[pos + 8] as usize;
        let c = b[pos + 9] as usize;
        let m = b[pos + 10];
        if ![1, 2, 4].contains(&w)
            || !(1..=4).contains(&c)
            || !(1..=12).contains(&m)
            || b[pos + 11] != 0
        {
            return Err("GLB2 geo params".into());
        }
        let s = Span {
            off,
            count,
            w,
            c,
            index: false,
        };
        let end = s.end().ok_or("GLB2 geo ovf")?;
        if end > expected {
            return Err("GLB2 geo bounds".into());
        }
        geo.push((s, m));
        pos += 12;
    }
    let nj = u32at(b, pos).ok_or("GLB2 nj")?;
    pos += 4;
    if nj > 4096 {
        return Err("GLB2 nj cap".into());
    }
    let mut jspecs: Vec<(usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
    let mut jsum = 0usize;
    let mut last_end = 0usize;
    for _ in 0..nj {
        if pos + 13 > b.len() {
            return Err("GLB2 jhdr trunc".into());
        }
        let jo = u32at(b, pos).ok_or("GLB2 jo")?;
        let jl = u32at(b, pos + 4).ok_or("GLB2 jl")?;
        let m = b[pos + 8];
        let cl = u32at(b, pos + 9).ok_or("GLB2 jcl")?;
        pos += 13;
        let end = jo.checked_add(jl).ok_or("GLB2 jovf")?;
        if jo < last_end || end > expected || pos + cl > b.len() || m > 1 {
            return Err("GLB2 jbounds".into());
        }
        jspecs.push((jo, jl, m, &b[pos..pos + cl]));
        pos += cl;
        jsum += jl;
        last_end = end;
    }
    let rest_len = u32at(b, pos).ok_or("GLB2 rest_len")?;
    let nc = u32at(b, pos + 4).ok_or("GLB2 nc")?;
    pos += 8;
    if rest_len + jsum != expected || nc > 1024 {
        return Err("GLB2 rest geom".into());
    }
    let mut cspecs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nc);
    let mut csum = 0usize;
    for _ in 0..nc {
        if pos + 9 > b.len() {
            return Err("GLB2 chdr trunc".into());
        }
        let rl = u32at(b, pos).ok_or("GLB2 crl")?;
        let m = b[pos + 4];
        let cl = u32at(b, pos + 5).ok_or("GLB2 ccl")?;
        pos += 9;
        if rl > (16 << 20) || pos + cl > b.len() || m > 3 {
            return Err("GLB2 cbounds".into());
        }
        cspecs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
        csum += rl;
    }
    if pos != b.len() || csum != rest_len {
        return Err("GLB2 trailing".into());
    }

    // Decode rest chunks and JPEGs in parallel
    enum ReadyG {
        Bytes(Vec<u8>),
        Prepared(crate::match9::PreparedMatch),
    }
    let tot = nc + nj;
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let cdec: Vec<std::sync::Mutex<Option<ReadyG>>> =
        (0..nc).map(|_| std::sync::Mutex::new(None)).collect();
    let jdec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let nthreads = workers.max(1).min(tot.max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let nxt = &next_i;
            let cs = &cspecs;
            let js = &jspecs;
            let cd = &cdec;
            let jd = &jdec;
            let er = &err_slot;
            hs.push(sc.spawn(move || loop {
                if er.lock().unwrap().is_some() {
                    break;
                }
                let idx = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if idx >= tot {
                    break;
                }
                if idx < nc {
                    let (rl, m, comp) = cs[idx];
                    let res: Result<ReadyG, String> = if m == 0 {
                        if comp.len() == rl {
                            Ok(ReadyG::Bytes(comp.to_vec()))
                        } else {
                            Err("GLB2 raw chunk len".into())
                        }
                    } else if m == 1 {
                        crate::match9::decode_with(comp, rl, &[], |c, k| lean.decode(c, k))
                            .map(ReadyG::Bytes)
                    } else if m == 3 {
                        crate::match9::prepare_with(comp, rl, |c, k| lean.decode(c, k))
                            .map(ReadyG::Prepared)
                    } else {
                        lean.decode(comp, rl).map(ReadyG::Bytes)
                    };
                    match res {
                        Ok(v) => {
                            *cd[idx].lock().unwrap() = Some(v);
                        }
                        Err(e) => {
                            *er.lock().unwrap() = Some(e);
                        }
                    }
                } else {
                    let ji = idx - nc;
                    let (_, jl, m, comp) = js[ji];
                    let res = if m == 0 {
                        if comp.len() == jl {
                            Ok(comp.to_vec())
                        } else {
                            Err("GLB2 raw jpeg len".into())
                        }
                    } else {
                        crate::image::decode(comp, jl)
                    };
                    match res {
                        Ok(v) if v.len() == jl => {
                            *jd[ji].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("GLB2 jpeg len".into());
                        }
                        Err(e) => {
                            *er.lock().unwrap() = Some(e);
                        }
                    }
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });
    if let Some(e) = err_slot.into_inner().unwrap() {
        return Err(e);
    }

    let mut rest = Vec::with_capacity(rest_len);
    for ci in 0..nc {
        let item = cdec[ci]
            .lock()
            .unwrap()
            .take()
            .ok_or("GLB2 missing chunk")?;
        match item {
            ReadyG::Bytes(v) => rest.extend_from_slice(&v),
            ReadyG::Prepared(pm) => {
                let dec = crate::match9::finish_prepared(pm, &rest)?;
                rest.extend_from_slice(&dec);
            }
        }
    }
    if rest.len() != rest_len {
        return Err("GLB2 rest decoded len".into());
    }
    let mut body = Vec::with_capacity(expected);
    let mut rcur = 0usize;
    let mut bcur = 0usize;
    for ji in 0..nj {
        let (jo, jl, _, _) = jspecs[ji];
        let seg = jo - bcur;
        if rcur + seg > rest.len() {
            return Err("GLB2 splice bounds".into());
        }
        body.extend_from_slice(&rest[rcur..rcur + seg]);
        rcur += seg;
        let jbytes = jdec[ji].lock().unwrap().take().ok_or("GLB2 missing jpeg")?;
        body.extend_from_slice(&jbytes);
        bcur = jo + jl;
    }
    if rcur > rest.len() {
        return Err("GLB2 tail splice".into());
    }
    body.extend_from_slice(&rest[rcur..]);
    if body.len() != expected {
        return Err("GLB2 body len".into());
    }

    // Invert geometry spans
    let mut out = body.clone();
    for (s, m) in geo {
        let end = s.end().ok_or("GLB2 inv ovf")?;
        apply(&body[s.off..end], &mut out[s.off..end], s, m, true);
    }
    if crate::image::crc(&out) != want_crc {
        return Err("GLB2 CRC mismatch".into());
    }
    Ok(out)
}
