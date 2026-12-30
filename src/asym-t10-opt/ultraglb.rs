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
    if d.len() < 28
        || d.len() > CAP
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

fn delta_plane<const W: usize>(d: &[u8], out: &mut [u8], s: Span, inv: bool) {
    let n = s.count;
    let stride = s.c * W;
    assert_eq!(d.len(), n * stride);
    assert_eq!(out.len(), d.len());
    let ap = d.as_ptr();
    let bp = out.as_mut_ptr();
    let mask = mask(W);
    // All accesses are within the checked contiguous accessor span. W=2 or4.
    for c in 0..s.c {
        let mut prev = 0u32;
        unsafe {
            for r in 0..n {
                let p = r * stride + c * W;
                let q = c * W * n + r;
                if !inv {
                    let x = if W == 4 {
                        u32::from_le(std::ptr::read_unaligned(ap.add(p) as *const u32))
                    } else {
                        u16::from_le(std::ptr::read_unaligned(ap.add(p) as *const u16)) as u32
                    };
                    let v = zz(x.wrapping_sub(prev), W);
                    prev = x;
                    *bp.add(q) = v as u8;
                    *bp.add(q + n) = (v >> 8) as u8;
                    if W == 4 {
                        *bp.add(q + 2 * n) = (v >> 16) as u8;
                        *bp.add(q + 3 * n) = (v >> 24) as u8;
                    }
                } else {
                    let mut v = *ap.add(q) as u32 | ((*ap.add(q + n) as u32) << 8);
                    if W == 4 {
                        v |= (*ap.add(q + 2 * n) as u32) << 16 | (*ap.add(q + 3 * n) as u32) << 24;
                    }
                    let x = unzz(v, W).wrapping_add(prev) & mask;
                    prev = x;
                    if W == 4 {
                        std::ptr::write_unaligned(bp.add(p) as *mut u32, x.to_le())
                    } else {
                        std::ptr::write_unaligned(bp.add(p) as *mut u16, (x as u16).to_le())
                    }
                }
            }
        }
    }
}
fn apply(d: &[u8], out: &mut [u8], s: Span, m: u8, inv: bool) {
    if m == 3 && s.w == 4 {
        return delta_plane::<4>(d, out, s, inv);
    }
    if m == 3 && s.w == 2 {
        return delta_plane::<2>(d, out, s, inv);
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
#[allow(dead_code)]
fn entropy(h: &[u32; 256], n: u32) -> f64 {
    if n == 0 {
        return 0.;
    }
    let n = n as f64;
    h.iter()
        .filter(|&&x| x > 0)
        .map(|&x| {
            let f = x as f64;
            f * (n / f).log2()
        })
        .sum()
}
#[allow(dead_code)]
fn score(d: &[u8], s: Span, m: u8) -> f64 {
    let planes = s.w * s.c;
    let mut hist = vec![[0u32; 256]; planes];
    let mut ch = vec![0u32; planes];
    let mut prev = vec![0u8; planes];
    let mut n = 0u32;
    let windows = 8.min((s.count + 511) / 512);
    let each = 512.min(s.count);
    for w in 0..windows {
        let start = if windows == 1 {
            0
        } else {
            (s.count - each) * w / (windows - 1)
        };
        for r in start..start + each {
            for c in 0..s.c {
                let v = residual(d, s, r, c, m);
                for b in 0..s.w {
                    let k = c * s.w + b;
                    let x = (v >> (8 * b)) as u8;
                    hist[k][x as usize] += 1;
                    if r != start && prev[k] != x {
                        ch[k] += 1;
                    }
                    prev[k] = x;
                }
            }
            n += 1;
        }
    }
    // Entropy per plane plus lightweight adjacent transition penalty. Estimate,
    // not actual compressed-size proof; wrapper compares native packed length.
    let mut sum = 0.;
    for k in 0..planes {
        sum += entropy(&hist[k], n) + 0.75 * ch[k] as f64;
    }
    sum / n as f64
}
#[allow(dead_code)]
fn choose(d: &[u8], s: Span) -> u8 {
    let mut best = (score(d, s, 1), 1u8);
    for m in 2..=7 {
        if m >= 6 && !(s.index || s.c == 1 && s.w >= 2) {
            continue;
        }
        let v = score(d, s, m);
        if v + 0.015 < best.0 {
            best = (v, m);
        }
    }
    best.1
}
#[allow(dead_code)]
fn make(data: &[u8], force: u8) -> Option<Vec<u8>> {
    let spans = spans(data, false)?;
    if spans.is_empty() {
        return None;
    }
    let mut meta = Vec::new();
    let mut result = data.to_vec();
    let mut count = 0;
    for s in spans {
        if s.w == 1 && s.c == 1 {
            continue;
        }
        let end = s.end()?;
        let d = data.get(s.off..end)?;
        let m = if force == 0 {
            choose(d, s)
        } else {
            if (force == 6 || force == 7) && s.c != 1 {
                choose(d, s)
            } else {
                force
            }
        };
        if m < 1 || m > 12 {
            return None;
        }
        let dst = result.get_mut(s.off..end)?;
        apply(d, dst, s, m, false);
        le(&mut meta, s.off);
        le(&mut meta, s.count);
        meta.extend_from_slice(&[s.w as u8, s.c as u8, m, 0]);
        count += 1;
    }
    if count == 0 || data.len().checked_add(12)?.checked_add(meta.len())? > CAP {
        return None;
    }
    let mut out = b"GLT1".to_vec();
    le(&mut out, data.len());
    le(&mut out, count);
    out.extend_from_slice(&meta);
    out.extend_from_slice(&result);
    Some(out)
}
#[allow(dead_code)]
pub fn encode(data: &[u8]) -> Option<Vec<u8>> {
    make(data, 0)
}
#[allow(dead_code)]
pub fn encode_variant(data: &[u8], mode: u8) -> Option<Vec<u8>> {
    make(data, mode)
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

/// Fast static mesh candidate, exact GLT1 mode3. Skip skeletal/animated assets
/// because their cross-attribute repetitions can favor raw LZ.
pub fn encode_fast(data: &[u8]) -> Option<Vec<u8>> {
    let ss = spans(data, true)?;
    let ss: Vec<_> = ss
        .into_iter()
        .filter(|s| s.w >= 2 && s.len().unwrap_or(0) >= 256)
        .collect();
    let total: usize = ss.iter().map(|s| s.len().unwrap_or(0)).sum();
    if ss.is_empty() || total < 65536 || total < data.len() / 10 {
        return None;
    }
    let head = 12usize.checked_add(ss.len().checked_mul(12)?)?;
    if head.checked_add(data.len())? > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(head + data.len());
    out.extend_from_slice(b"GLT1");
    le(&mut out, data.len());
    le(&mut out, ss.len());
    for s in &ss {
        le(&mut out, s.off);
        le(&mut out, s.count);
        out.extend_from_slice(&[s.w as u8, s.c as u8, 3, 0]);
    }
    out.extend_from_slice(data);
    for s in ss {
        let end = s.end()?;
        apply(
            data.get(s.off..end)?,
            out.get_mut(head + s.off..head + end)?,
            s,
            3,
            false,
        );
    }
    Some(out)
}
