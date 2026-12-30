//! Lossless GLB semantic channel layout. Uses existing exact GLT1 geometry.
//! Standard library only; no compressor in this module.
const CAP: usize = 16 << 20;
const SPAN_CAP: usize = 65536;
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

// Layout-only wrapper. No compression engine here.
const HDR: usize = 20;
const IMAGE_CAP: usize = 120;
const BIN_COUNT: usize = 7;
#[derive(Debug)]
pub struct Prepared {
    pub layout: Vec<u8>,
    pub channels: Vec<(u8, Vec<u8>)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Image {
    off: usize,
    len: usize,
    kind: u8,
}
#[derive(Clone, Copy, Debug)]
struct G {
    off: usize,
    count: usize,
    w: usize,
    c: usize,
}
impl G {
    fn len(self) -> Option<usize> {
        self.count.checked_mul(self.w)?.checked_mul(self.c)
    }
    fn end(self) -> Option<usize> {
        self.off.checked_add(self.len()?)
    }
}
#[derive(Clone, Copy)]
enum Seg {
    Geometry(usize),
    Texture(usize),
}
fn idx(w: usize, b: usize) -> usize {
    match w {
        1 => b,
        2 => 1 + b,
        4 => 3 + b,
        _ => unreachable!(),
    }
}
fn crc(d: &[u8]) -> u32 {
    crate::match9::crc(d)
}
fn be32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn image_ok(d: &[u8], kind: u8) -> bool {
    if kind == 1 {
        if !d.starts_with(&[255, 216, 255]) || d.len() < 4 {
            return false;
        }
        // EOI at end, optionally <=3 zero alignment bytes. No image re-encoding.
        let mut n = d.len();
        for _ in 0..3 {
            if n > 0 && d[n - 1] == 0 {
                n -= 1
            } else {
                break;
            }
        }
        return n >= 4 && d.get(n - 2..n) == Some(&[255, 217]);
    }
    if kind != 2 || !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let mut p = 8;
    let mut chunks = 0;
    while p < d.len() {
        let Some(n) = be32(d, p) else {
            return false;
        };
        let Some(t) = d.get(p + 4..p + 8) else {
            return false;
        };
        let Some(end) = p.checked_add(12).and_then(|x| x.checked_add(n)) else {
            return false;
        };
        if end > d.len() {
            return false;
        }
        if chunks == 0 && (t != b"IHDR" || n != 13) {
            return false;
        }
        chunks += 1;
        if chunks > 1_000_000 {
            return false;
        }
        if t == b"IEND" {
            return n == 0 && d.len() - end <= 3 && d[end..].iter().all(|&x| x == 0);
        }
        p = end;
    }
    false
}
fn parse_images(d: &[u8]) -> Option<Vec<Image>> {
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
    let buf = buffers.first()?;
    if buf.has(b"uri") {
        return None;
    }
    let blen = buf.n(b"byteLength")?;
    if blen > binlen || binlen - blen > 3 {
        return None;
    }
    if !tree.has(b"images") {
        return Some(Vec::new());
    }
    let images = tree.get(b"images")?.arr()?;
    if images.len() > SPAN_CAP {
        return None;
    }
    if images.is_empty() {
        return Some(Vec::new());
    }
    let Some(views) = tree.get(b"bufferViews").and_then(J::arr) else {
        return if images.iter().all(|x| !x.has(b"bufferView")) {
            Some(Vec::new())
        } else {
            None
        };
    };
    if views.len() > SPAN_CAP {
        return None;
    }
    let mut out = Vec::new();
    for a in images {
        if !a.has(b"bufferView") {
            continue;
        }
        if a.has(b"uri") {
            return None;
        }
        let kind = match a.get(b"mimeType").and_then(J::st) {
            Some(b"image/jpeg") => 1,
            Some(b"image/png") => 2,
            _ => continue,
        };
        let v = views.get(a.n(b"bufferView")?)?;
        if v.n(b"buffer") != Some(0) || v.has(b"extensions") || v.has(b"byteStride") {
            continue;
        }
        let off = v.def(b"byteOffset", 0)?;
        let len = v.n(b"byteLength")?;
        if len == 0 || off.checked_add(len)? > blen {
            return None;
        }
        let off = base.checked_add(off)?;
        let end = off.checked_add(len)?;
        if !image_ok(d.get(off..end)?, kind) {
            continue;
        }
        out.push(Image { off, len, kind });
    }
    out.sort_unstable_by_key(|x| (x.off, x.len, x.kind));
    out.dedup(); // exact duplicate image aliases share a single stored region.
    if out.len() > IMAGE_CAP || out.windows(2).any(|w| w[0].off + w[0].len > w[1].off) {
        return None;
    }
    Some(out)
}
fn parse_meta(m: &[u8], expected: usize) -> Option<Vec<G>> {
    if m.is_empty() {
        return Some(Vec::new());
    }
    if m.get(..4)? != b"GLT1" || u32at(m, 4)? != expected {
        return None;
    }
    let n = u32at(m, 8)?;
    if n == 0 || n > SPAN_CAP || 12usize.checked_add(n.checked_mul(12)?)? != m.len() {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut end = 0;
    for i in 0..n {
        let p = 12 + i * 12;
        let off = u32at(m, p)?;
        let count = u32at(m, p + 4)?;
        let w = m[p + 8] as usize;
        let c = m[p + 9] as usize;
        let mode = m[p + 10];
        if off < end
            || count == 0
            || ![1, 2, 4].contains(&w)
            || !(1..=4).contains(&c)
            || !(1..=7).contains(&mode)
            || m[p + 11] != 0
        {
            return None;
        }
        let g = G { off, count, w, c };
        end = g.end()?;
        if end > expected {
            return None;
        }
        out.push(g);
    }
    Some(out)
}
fn segments(g: &[G], im: &[Image], expected: usize) -> Option<Vec<(usize, usize, Seg)>> {
    let mut v = Vec::with_capacity(g.len() + im.len());
    for (i, x) in g.iter().enumerate() {
        v.push((x.off, x.end()?, Seg::Geometry(i)));
    }
    for (i, x) in im.iter().enumerate() {
        v.push((x.off, x.off.checked_add(x.len)?, Seg::Texture(i)));
    }
    v.sort_unstable_by_key(|x| x.0);
    let mut end = 0;
    for &(a, b, _) in &v {
        if a < end || b <= a || b > expected {
            return None;
        }
        end = b;
    }
    Some(v)
}
fn geometry_lens(g: &[G]) -> Option<[usize; BIN_COUNT]> {
    let mut lens = [0usize; BIN_COUNT];
    for x in g {
        for b in 0..x.w {
            let i = idx(x.w, b);
            lens[i] = lens[i].checked_add(x.count.checked_mul(x.c)?)?;
        }
    }
    Some(lens)
}
pub fn prepare(d: &[u8]) -> Option<Prepared> {
    if d.len() > CAP {
        return None;
    }
    let im = parse_images(d)?;
    let transformed = crate::glb9::encode(d);
    let (m, body) = if let Some(ref t) = transformed {
        let n = u32at(t, 8)?;
        let h = 12usize.checked_add(n.checked_mul(12)?)?;
        (t.get(..h)?, t.get(h..)?)
    } else {
        (&[][..], d)
    };
    if body.len() != d.len() {
        return None;
    }
    let g = parse_meta(m, d.len())?;
    if g.is_empty() && im.is_empty() {
        return None;
    }
    let seg = segments(&g, &im, d.len())?;
    let gl = geometry_lens(&g)?;
    let gsum = gl.iter().try_fold(0usize, |n, &x| n.checked_add(x))?;
    let isum = im.iter().try_fold(0usize, |n, x| n.checked_add(x.len))?;
    let residual_len = d.len().checked_sub(gsum)?.checked_sub(isum)?;
    let mut residual = Vec::with_capacity(residual_len);
    let mut bins: [Vec<u8>; BIN_COUNT] = std::array::from_fn(|i| Vec::with_capacity(gl[i]));
    let mut end = 0;
    for &(a, b, s) in &seg {
        residual.extend_from_slice(body.get(end..a)?);
        if let Seg::Geometry(i) = s {
            let x = g[i];
            for c in 0..x.c {
                for j in 0..x.w {
                    let p = a + (c * x.w + j) * x.count;
                    bins[idx(x.w, j)].extend_from_slice(body.get(p..p + x.count)?);
                }
            }
        }
        end = b;
    }
    residual.extend_from_slice(body.get(end..)?);
    if residual.len() != residual_len {
        return None;
    }
    let mut layout = b"SGL1".to_vec();
    le(&mut layout, d.len());
    le(&mut layout, m.len());
    le(&mut layout, im.len());
    le(&mut layout, crc(d) as usize);
    layout.extend_from_slice(m);
    for x in &im {
        le(&mut layout, x.off);
        le(&mut layout, x.len);
        layout.extend_from_slice(&[x.kind, 0, 0, 0]);
    }
    let mut channels = vec![(0, residual)];
    for b in bins {
        if !b.is_empty() {
            channels.push((1, b));
        }
    }
    for x in &im {
        let a = body.get(x.off..x.off + x.len)?;
        if !image_ok(a, x.kind) {
            return None;
        }
        channels.push((2, a.to_vec()));
    }
    if channels.len() > 128
        || channels.iter().any(|(_, x)| x.is_empty())
        || channels.iter().map(|x| x.1.len()).sum::<usize>() != d.len()
    {
        return None;
    }
    Some(Prepared { layout, channels })
}
fn restore_inner(layout: &[u8], channels: &[Vec<u8>], expected: usize) -> Option<Vec<u8>> {
    if expected > CAP
        || layout.len() > CAP
        || layout.get(..4)? != b"SGL1"
        || u32at(layout, 4)? != expected
    {
        return None;
    }
    let ml = u32at(layout, 8)?;
    let ni = u32at(layout, 12)?;
    let check = u32at(layout, 16)? as u32;
    if ni > IMAGE_CAP || HDR.checked_add(ml)?.checked_add(ni.checked_mul(12)?)? != layout.len() {
        return None;
    }
    let m = layout.get(HDR..HDR + ml)?;
    let g = parse_meta(m, expected)?;
    let mut im = Vec::with_capacity(ni);
    let mut last = 0;
    for i in 0..ni {
        let p = HDR + ml + i * 12;
        let off = u32at(layout, p)?;
        let len = u32at(layout, p + 4)?;
        let kind = layout[p + 8];
        if off < last || len == 0 || !matches!(kind, 1 | 2) || layout[p + 9..p + 12] != [0; 3] {
            return None;
        }
        last = off.checked_add(len)?;
        if last > expected {
            return None;
        }
        im.push(Image { off, len, kind });
    }
    if g.is_empty() && im.is_empty() {
        return None;
    }
    let seg = segments(&g, &im, expected)?;
    let gl = geometry_lens(&g)?;
    let gsum = gl.iter().try_fold(0usize, |n, &x| n.checked_add(x))?;
    let isum = im.iter().try_fold(0usize, |n, x| n.checked_add(x.len))?;
    let residual_len = expected.checked_sub(gsum)?.checked_sub(isum)?;
    let mut bybin = [None; BIN_COUNT];
    let mut ci = 1;
    for (i, &len) in gl.iter().enumerate() {
        if len > 0 {
            if channels.get(ci)?.len() != len {
                return None;
            }
            bybin[i] = Some(ci);
            ci += 1;
        }
    }
    if channels.len() != ci + ni || channels.len() > 128 || channels.first()?.len() != residual_len
    {
        return None;
    }
    for (i, x) in im.iter().enumerate() {
        let d = channels.get(ci + i)?;
        if d.len() != x.len || !image_ok(d, x.kind) {
            return None;
        }
    }
    let mut body = vec![0u8; expected];
    let mut end = 0;
    let mut rp = 0usize;
    let mut bp = [0usize; BIN_COUNT];
    for &(a, b, s) in &seg {
        let gap = a - end;
        body.get_mut(end..a)?
            .copy_from_slice(channels[0].get(rp..rp.checked_add(gap)?)?);
        rp += gap;
        match s {
            Seg::Geometry(i) => {
                let x = g[i];
                for c in 0..x.c {
                    for j in 0..x.w {
                        let k = idx(x.w, j);
                        let channel = channels.get(bybin[k]?)?;
                        let q = a + (c * x.w + j) * x.count;
                        let p = bp[k];
                        body.get_mut(q..q + x.count)?
                            .copy_from_slice(channel.get(p..p.checked_add(x.count)?)?);
                        bp[k] += x.count;
                    }
                }
            }
            Seg::Texture(i) => body.get_mut(a..b)?.copy_from_slice(channels.get(ci + i)?),
        }
        end = b;
    }
    body.get_mut(end..)?.copy_from_slice(channels[0].get(rp..)?);
    if bp != gl {
        return None;
    }
    let out = if m.is_empty() {
        body
    } else {
        let mut t = Vec::with_capacity(ml.checked_add(expected)?);
        if ml + expected > CAP {
            return None;
        }
        t.extend_from_slice(m);
        t.extend_from_slice(&body);
        crate::glb9::decode(&t, expected).ok()?
    };
    if out.len() != expected || crc(&out) != check || parse_images(&out)? != im {
        return None;
    }
    Some(out)
}
pub fn restore(layout: &[u8], channels: &[Vec<u8>], expected: usize) -> Result<Vec<u8>, String> {
    let q = if layout.get(..4) == Some(b"SGL2") {
        restore2(layout, channels, expected)
    } else {
        restore_inner(layout, channels, expected)
    };
    q.ok_or_else(|| "semantic GLB layout/channel geometry or checksum".into())
}

// SGL2: explicit per-component attribute-aware reversible prediction.
// SGL1 stays default and is always accepted by restore().
const NHEAD: usize = 24;
const NENTRY: usize = 16;
const GROUPS: usize = 6;
const NBINS: usize = GROUPS * BIN_COUNT;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct G2 {
    off: usize,
    count: usize,
    w: usize,
    c: usize,
    role: u8,
    float: bool,
}
impl G2 {
    fn len(self) -> Option<usize> {
        self.count.checked_mul(self.w)?.checked_mul(self.c)
    }
    fn end(self) -> Option<usize> {
        self.off.checked_add(self.len()?)
    }
}
#[derive(Clone, Copy, Debug)]
struct NPlan {
    g: G2,
    m: [u8; 4],
}
fn role_map(tree: &J, n: usize) -> Vec<u8> {
    let mut roles = vec![255; n];
    let mut put = |i: usize, v: u8| {
        if let Some(r) = roles.get_mut(i) {
            if *r == 255 {
                *r = v;
            } else if *r != v {
                *r = 0;
            }
        }
    };
    if let Some(mesh) = tree.get(b"meshes").and_then(J::arr) {
        for m in mesh {
            if let Some(ps) = m.get(b"primitives").and_then(J::arr) {
                for p in ps {
                    if let Some(i) = p.n(b"indices") {
                        put(i, 4);
                    }
                    if let Some(J::Obj(attrs)) = p.get(b"attributes") {
                        for (a, x) in attrs {
                            if let Some(i) = x.num() {
                                let r = if *a == b"POSITION" {
                                    1
                                } else if *a == b"NORMAL" || *a == b"TANGENT" {
                                    2
                                } else if a.starts_with(b"TEXCOORD_") {
                                    3
                                } else {
                                    5
                                };
                                put(i, r);
                            }
                        }
                    }
                }
            }
        }
    }
    for r in &mut roles {
        if *r == 255 {
            *r = 0;
        }
    }
    roles
}
fn geometry2(d: &[u8]) -> Option<Vec<G2>> {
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
    let Some(acc) = tree.get(b"accessors").and_then(J::arr) else {
        return if tree.has(b"accessors") {
            None
        } else {
            Some(Vec::new())
        };
    };
    if acc.is_empty() {
        return Some(Vec::new());
    }
    let views = tree.get(b"bufferViews")?.arr()?;
    if views.len() > SPAN_CAP || acc.len() > SPAN_CAP {
        return None;
    }
    let roles = role_map(&tree, acc.len());
    let mut out = Vec::new();
    for (i, a) in acc.iter().enumerate() {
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
        let Some(count) = a.n(b"count") else {
            continue;
        };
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
        if count < 16 || len < 128 {
            continue;
        }
        let mut role = roles[i];
        if role == 4 && (c != 1 || !matches!(ct, 5121 | 5123 | 5125)) {
            role = 0;
        }
        out.push(G2 {
            off: base.checked_add(vo)?.checked_add(ao)?,
            count,
            w,
            c,
            role,
            float: ct == 5126,
        });
    }
    out.sort_unstable_by_key(|g| (g.off, g.len().unwrap_or(0), g.w, g.c, g.float, g.role));
    // Merge exact aliases; if the semantic role conflicts, use generic role.
    let mut merged: Vec<G2> = Vec::new();
    for x in out {
        if let Some(last) = merged.last_mut() {
            if last.off == x.off
                && last.count == x.count
                && last.w == x.w
                && last.c == x.c
                && last.float == x.float
            {
                if last.role != x.role {
                    last.role = 0;
                }
                continue;
            }
        }
        merged.push(x);
    }
    let mut safe = Vec::new();
    let mut i = 0;
    while i < merged.len() {
        let mut end = merged[i].end()?;
        let mut j = i + 1;
        while j < merged.len() && merged[j].off < end {
            end = end.max(merged[j].end()?);
            j += 1;
        }
        if j == i + 1 {
            safe.push(merged[i]);
        }
        i = j;
    }
    Some(safe)
}
#[inline]
fn mask2(w: usize) -> u32 {
    if w == 4 {
        u32::MAX
    } else {
        (1u32 << (8 * w)) - 1
    }
}
#[inline]
fn zz2(v: u32, w: usize) -> u32 {
    let m = mask2(w);
    let v = v & m;
    ((v << 1) ^ 0u32.wrapping_sub(v >> (8 * w - 1))) & m
}
#[inline]
fn unzz2(v: u32, w: usize) -> u32 {
    ((v >> 1) ^ 0u32.wrapping_sub(v & 1)) & mask2(w)
}
#[inline]
fn order2(x: u32) -> u32 {
    if x >> 31 != 0 {
        !x
    } else {
        x ^ 0x80000000
    }
}
#[inline]
fn unorder2(x: u32) -> u32 {
    if x >> 31 != 0 {
        x ^ 0x80000000
    } else {
        !x
    }
}
#[inline]
fn word2(d: &[u8], g: G2, r: usize, c: usize) -> u32 {
    let p = (r * g.c + c) * g.w;
    match g.w {
        1 => d[p] as u32,
        2 => u16::from_le_bytes(d[p..p + 2].try_into().unwrap()) as u32,
        4 => u32::from_le_bytes(d[p..p + 4].try_into().unwrap()),
        _ => unreachable!(),
    }
}
#[inline]
fn write2(d: &mut [u8], g: G2, r: usize, c: usize, v: u32) {
    let p = (r * g.c + c) * g.w;
    d[p..p + g.w].copy_from_slice(&v.to_le_bytes()[..g.w]);
}
#[inline]
fn key2(d: &[u8], g: G2, r: usize, c: usize) -> u64 {
    let a = word2(d, g, r, 0) as u64;
    if c < 2 {
        a
    } else {
        a | ((word2(d, g, r, c - 1) as u64) << 32)
    }
}
const KEY_N: usize = 1024;
struct Predictor {
    p1: u32,
    p2: u32,
    p3: u32,
    tri: u32,
    quad: u32,
    max: u32,
    keys: Vec<(u64, u32, bool)>,
}
impl Predictor {
    fn new(m: u8) -> Self {
        Self {
            p1: 0,
            p2: 0,
            p3: 0,
            tri: 0,
            quad: 0,
            max: 0,
            keys: if m == 11 || m == 12 {
                vec![(0, 0, false); KEY_N]
            } else {
                Vec::new()
            },
        }
    }
    #[inline]
    fn slot(key: u64) -> usize {
        let x = key ^ (key >> 32);
        ((x.wrapping_mul(0x9e3779b97f4a7c15) >> 54) as usize) & (KEY_N - 1)
    }
    #[inline]
    fn pred(&self, m: u8, r: usize, key: u64) -> u32 {
        match m {
            1 => 0,
            4 => self.p2,
            5 => {
                if r >= 2 {
                    self.p1.wrapping_mul(2).wrapping_sub(self.p2)
                } else {
                    self.p1
                }
            }
            6 => self.p3,
            7 => self.tri,
            10 => match r % 6 {
                3 => self.p1,
                5 => self.quad,
                _ => self.p1.wrapping_add(1),
            },
            13 => match r % 6 {
                3 => self.quad,
                4 => self.p2,
                _ => self.p1.wrapping_add(1),
            },
            14 => self.max.wrapping_add(1),
            11 | 12 => {
                let (k, v, ok) = self.keys[Self::slot(key)];
                if ok && k == key {
                    v
                } else {
                    self.p1
                }
            }
            _ => self.p1,
        }
    }
    #[inline]
    fn update(&mut self, m: u8, r: usize, key: u64, v: u32) {
        self.p3 = self.p2;
        self.p2 = self.p1;
        self.p1 = v;
        if r % 3 == 0 {
            self.tri = v;
        }
        if r % 6 == 0 {
            self.quad = v;
        }
        self.max = self.max.max(v);
        if m == 11 || m == 12 {
            self.keys[Self::slot(key)] = (key, v, true);
        }
    }
}
fn valid_mode(g: G2, c: usize, m: u8) -> bool {
    match m {
        1..=5 => true,
        6 | 7 | 10 | 13 | 14 => g.role == 4,
        8 | 9 => g.float && g.w == 4,
        11 | 12 => c > 0 && matches!(g.role, 1 | 2 | 3),
        _ => false,
    }
}
#[inline]
fn forward_word(v: u32, p: u32, w: usize, m: u8) -> u32 {
    if m == 1 {
        v
    } else if matches!(m, 2 | 4 | 9 | 12) {
        v ^ p
    } else {
        zz2(v.wrapping_sub(p), w)
    }
}
#[inline]
fn inverse_word(v: u32, p: u32, w: usize, m: u8) -> u32 {
    (if m == 1 {
        v
    } else if matches!(m, 2 | 4 | 9 | 12) {
        v ^ p
    } else {
        unzz2(v, w).wrapping_add(p)
    }) & mask2(w)
}
fn cost_lane(d: &[u8], g: G2, c: usize, m: u8) -> f64 {
    let windows = 3.min((g.count + 127) / 128);
    let each = 128.min(g.count);
    let n = (windows * each) as f64;
    let mut h = [[0u16; 256]; 4];
    let mut changes = 0u32;
    let mut repeats = 0u32;
    let mut planes = [[0u8; 384]; 4];
    let mut i = 0;
    for z in 0..windows {
        let a = if windows == 1 {
            0
        } else {
            (g.count - each) * z / (windows - 1)
        };
        let mut p = Predictor::new(m);
        let mut last = [0u8; 4];
        for r in a..a + each {
            let x = word2(d, g, r, c);
            let x = if m == 8 || m == 9 { order2(x) } else { x };
            let key = if m == 11 || m == 12 {
                key2(d, g, r, c)
            } else {
                0
            };
            let v = forward_word(x, p.pred(m, r, key), g.w, m);
            p.update(m, r, key, x);
            for b in 0..g.w {
                let v = (v >> (b * 8)) as u8;
                h[b][v as usize] += 1;
                planes[b][i] = v;
                if r != a && v != last[b] {
                    changes += 1;
                }
                last[b] = v;
            }
            i += 1;
        }
    }
    let mut bits = 0.;
    for b in 0..g.w {
        bits += h[b]
            .iter()
            .filter(|&&x| x > 0)
            .map(|&x| {
                let f = x as f64;
                f * (n / f).log2()
            })
            .sum::<f64>();
        let mut tab = [0u32; 128];
        let mut used = [false; 128];
        for r in (0..i.saturating_sub(3)).step_by(2) {
            let x = u32::from_le_bytes(planes[b][r..r + 4].try_into().unwrap());
            let k = (x.wrapping_mul(0x9e3779b1) >> 25) as usize;
            if used[k] && tab[k] == x {
                repeats += 1;
            }
            tab[k] = x;
            used[k] = true;
        }
    }
    // Cost includes marginal entropy, transitions and exact small repeated
    // substrings (a cheap LZ signal, not a predicted compressed length).
    (bits + 0.75 * changes as f64 - 1.5 * repeats as f64) / n
}
fn choose2(d: &[u8], g: G2, c: usize) -> u8 {
    let mut best = (cost_lane(d, g, c, 1), 1u8);
    for m in 2..=14 {
        if !valid_mode(g, c, m) {
            continue;
        }
        let q = cost_lane(d, g, c, m);
        if q + 0.025 < best.0 {
            best = (q, m);
        }
    }
    best.1
}
fn lane_encode(d: &[u8], g: G2, c: usize, m: u8) -> Vec<u8> {
    let mut out = vec![0u8; g.count * g.w];
    let mut p = Predictor::new(m);
    for r in 0..g.count {
        let x = word2(d, g, r, c);
        let x = if m == 8 || m == 9 { order2(x) } else { x };
        let k = if m == 11 || m == 12 {
            key2(d, g, r, c)
        } else {
            0
        };
        let v = forward_word(x, p.pred(m, r, k), g.w, m);
        p.update(m, r, k, x);
        for b in 0..g.w {
            out[b * g.count + r] = (v >> (8 * b)) as u8;
        }
    }
    out
}
fn lane_decode(d: &mut [u8], g: G2, c: usize, m: u8, plane: &[&[u8]]) -> Option<()> {
    if plane.len() != g.w || plane.iter().any(|x| x.len() != g.count) {
        return None;
    }
    let mut p = Predictor::new(m);
    for r in 0..g.count {
        let mut v = 0u32;
        for b in 0..g.w {
            v |= (plane[b][r] as u32) << (8 * b);
        }
        let k = if m == 11 || m == 12 {
            key2(d, g, r, c)
        } else {
            0
        };
        let x = inverse_word(v, p.pred(m, r, k), g.w, m);
        p.update(m, r, k, x);
        write2(d, g, r, c, if m == 8 || m == 9 { unorder2(x) } else { x });
    }
    Some(())
}
fn group2(g: &[G2], variant: u8) -> [usize; GROUPS] {
    let mut sizes = [0usize; GROUPS];
    for x in g {
        sizes[x.role as usize] += x.len().unwrap_or(0);
    }
    let mut map = [0usize; GROUPS];
    if variant == 2 {
        for i in 1..GROUPS {
            if sizes[i] >= 16384 {
                map[i] = i;
            }
        }
    }
    map
}
fn bins2(g: &[G2], map: &[usize; GROUPS]) -> Option<[usize; NBINS]> {
    let mut out = [0usize; NBINS];
    for x in g {
        let group = map[x.role as usize];
        for b in 0..x.w {
            let k = group * BIN_COUNT + idx(x.w, b);
            out[k] = out[k].checked_add(x.count.checked_mul(x.c)?)?;
        }
    }
    Some(out)
}
fn segments2(g: &[G2], im: &[Image], expected: usize) -> Option<Vec<(usize, usize, Seg)>> {
    let mut v = Vec::with_capacity(g.len() + im.len());
    for (i, x) in g.iter().enumerate() {
        v.push((x.off, x.end()?, Seg::Geometry(i)));
    }
    for (i, x) in im.iter().enumerate() {
        v.push((x.off, x.off.checked_add(x.len)?, Seg::Texture(i)));
    }
    v.sort_unstable_by_key(|x| x.0);
    let mut end = 0;
    for &(a, b, _) in &v {
        if a < end || b <= a || b > expected {
            return None;
        }
        end = b;
    }
    Some(v)
}
pub fn prepare_variant(d: &[u8], variant: u8) -> Option<Prepared> {
    if variant == 0 {
        return prepare(d);
    }
    if !matches!(variant, 1 | 2) || d.len() > CAP {
        return None;
    }
    let im = parse_images(d)?;
    let g = geometry2(d)?;
    if g.is_empty() {
        return prepare(d);
    }
    let seg = segments2(&g, &im, d.len())?;
    let map = group2(&g, variant);
    let gl = bins2(&g, &map)?;
    let gsum = gl.iter().try_fold(0usize, |n, &x| n.checked_add(x))?;
    let isum = im.iter().try_fold(0usize, |n, x| n.checked_add(x.len))?;
    let residual_len = d.len().checked_sub(gsum)?.checked_sub(isum)?;
    if 1 + gl.iter().filter(|&&x| x > 0).count() + im.len() > 128 {
        return None;
    }
    let mut residual = Vec::with_capacity(residual_len);
    let mut bins: Vec<Vec<u8>> = gl.iter().map(|&n| Vec::with_capacity(n)).collect();
    let mut plans = Vec::with_capacity(g.len());
    let mut end = 0;
    for &(a, b, s) in &seg {
        residual.extend_from_slice(d.get(end..a)?);
        if let Seg::Geometry(i) = s {
            let x = g[i];
            let raw = d.get(a..b)?;
            let mut mm = [0u8; 4];
            let group = map[x.role as usize];
            for c in 0..x.c {
                let m = choose2(raw, x, c);
                mm[c] = m;
                let v = lane_encode(raw, x, c, m);
                for j in 0..x.w {
                    bins[group * BIN_COUNT + idx(x.w, j)]
                        .extend_from_slice(v.get(j * x.count..(j + 1) * x.count)?);
                }
            }
            plans.push(NPlan { g: x, m: mm });
        }
        end = b;
    }
    residual.extend_from_slice(d.get(end..)?);
    if residual.len() != residual_len {
        return None;
    }
    let mut layout = b"SGL2".to_vec();
    le(&mut layout, d.len());
    le(&mut layout, plans.len());
    le(&mut layout, im.len());
    le(&mut layout, crc(d) as usize);
    layout.extend_from_slice(&[variant, 0, 0, 0]);
    for p in &plans {
        let x = p.g;
        le(&mut layout, x.off);
        le(&mut layout, x.count);
        layout.extend_from_slice(&[x.w as u8, x.c as u8, x.role, x.float as u8]);
        layout.extend_from_slice(&p.m);
    }
    for x in &im {
        le(&mut layout, x.off);
        le(&mut layout, x.len);
        layout.extend_from_slice(&[x.kind, 0, 0, 0]);
    }
    let mut channels = vec![(0, residual)];
    for b in bins {
        if !b.is_empty() {
            channels.push((1, b));
        }
    }
    for x in &im {
        channels.push((2, d.get(x.off..x.off + x.len)?.to_vec()));
    }
    if channels.iter().any(|(_, x)| x.is_empty())
        || channels.iter().map(|x| x.1.len()).sum::<usize>() != d.len()
    {
        return None;
    }
    Some(Prepared { layout, channels })
}
fn restore2(layout: &[u8], channels: &[Vec<u8>], expected: usize) -> Option<Vec<u8>> {
    if expected > CAP
        || layout.len() > CAP
        || layout.get(..4)? != b"SGL2"
        || u32at(layout, 4)? != expected
    {
        return None;
    }
    let ns = u32at(layout, 8)?;
    let ni = u32at(layout, 12)?;
    let check = u32at(layout, 16)? as u32;
    let variant = *layout.get(20)?;
    if ns == 0
        || ns > SPAN_CAP
        || ni > IMAGE_CAP
        || !matches!(variant, 1 | 2)
        || layout.get(21..24)? != [0; 3]
        || NHEAD
            .checked_add(ns.checked_mul(NENTRY)?)?
            .checked_add(ni.checked_mul(12)?)?
            != layout.len()
    {
        return None;
    }
    let mut plans = Vec::with_capacity(ns);
    let mut end = 0;
    for i in 0..ns {
        let p = NHEAD + i * NENTRY;
        let off = u32at(layout, p)?;
        let count = u32at(layout, p + 4)?;
        let w = layout[p + 8] as usize;
        let c = layout[p + 9] as usize;
        let role = layout[p + 10];
        let f = layout[p + 11];
        if off < end
            || count == 0
            || ![1, 2, 4].contains(&w)
            || !(1..=4).contains(&c)
            || role as usize >= GROUPS
            || f > 1
            || (f == 1 && w != 4)
        {
            return None;
        }
        let g = G2 {
            off,
            count,
            w,
            c,
            role,
            float: f == 1,
        };
        end = g.end()?;
        if end > expected {
            return None;
        }
        let m: [u8; 4] = layout[p + 12..p + 16].try_into().ok()?;
        if !m[..c].iter().enumerate().all(|(i, &m)| valid_mode(g, i, m))
            || m[c..].iter().any(|&x| x != 0)
        {
            return None;
        }
        plans.push(NPlan { g, m });
    }
    let mut im = Vec::with_capacity(ni);
    let mut last = 0;
    for i in 0..ni {
        let p = NHEAD + ns * NENTRY + i * 12;
        let off = u32at(layout, p)?;
        let len = u32at(layout, p + 4)?;
        let kind = layout[p + 8];
        if off < last || len == 0 || !matches!(kind, 1 | 2) || layout[p + 9..p + 12] != [0; 3] {
            return None;
        }
        last = off.checked_add(len)?;
        if last > expected {
            return None;
        }
        im.push(Image { off, len, kind });
    }
    let g: Vec<_> = plans.iter().map(|p| p.g).collect();
    let seg = segments2(&g, &im, expected)?;
    let map = group2(&g, variant);
    let gl = bins2(&g, &map)?;
    let gsum = gl.iter().try_fold(0usize, |n, &x| n.checked_add(x))?;
    let isum = im.iter().try_fold(0usize, |n, x| n.checked_add(x.len))?;
    let residual_len = expected.checked_sub(gsum)?.checked_sub(isum)?;
    let mut bybin = [None; NBINS];
    let mut ci = 1;
    for (i, &len) in gl.iter().enumerate() {
        if len > 0 {
            if channels.get(ci)?.len() != len {
                return None;
            }
            bybin[i] = Some(ci);
            ci += 1;
        }
    }
    if channels.len() != ci + ni || channels.len() > 128 || channels.first()?.len() != residual_len
    {
        return None;
    }
    for (i, x) in im.iter().enumerate() {
        let d = channels.get(ci + i)?;
        if d.len() != x.len || !image_ok(d, x.kind) {
            return None;
        }
    }
    let mut body = vec![0u8; expected];
    let (mut end, mut rp) = (0usize, 0usize);
    let mut bp = [0usize; NBINS];
    for &(a, b, s) in &seg {
        let gap = a - end;
        body.get_mut(end..a)?
            .copy_from_slice(channels[0].get(rp..rp.checked_add(gap)?)?);
        rp += gap;
        match s {
            Seg::Geometry(i) => {
                let x = g[i];
                let group = map[x.role as usize];
                let raw = body.get_mut(a..b)?;
                for c in 0..x.c {
                    let mut ps = Vec::with_capacity(x.w);
                    for j in 0..x.w {
                        let k = group * BIN_COUNT + idx(x.w, j);
                        let p = bp[k];
                        ps.push(channels.get(bybin[k]?)?.get(p..p.checked_add(x.count)?)?);
                        bp[k] += x.count;
                    }
                    lane_decode(raw, x, c, plans[i].m[c], &ps)?;
                }
            }
            Seg::Texture(i) => body.get_mut(a..b)?.copy_from_slice(channels.get(ci + i)?),
        }
        end = b;
    }
    body.get_mut(end..)?.copy_from_slice(channels[0].get(rp..)?);
    if bp != gl || crc(&body) != check || parse_images(&body)? != im || geometry2(&body)? != g {
        return None;
    }
    Some(body)
}

#[cfg(test)]
mod tests21 {
    use super::*;
    fn random_bytes(n: usize, mut x: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }
    #[test]
    fn all_predictors_exact() {
        for &(w, c, role, float) in &[
            (1, 4, 5, false),
            (2, 1, 4, false),
            (4, 1, 4, false),
            (4, 3, 1, true),
            (4, 3, 2, true),
            (4, 2, 3, true),
        ] {
            for n in [17, 64, 129, 513] {
                let g = G2 {
                    off: 0,
                    count: n,
                    w,
                    c,
                    role,
                    float,
                };
                let mut d = random_bytes(n * w * c, (n * w * c + 1) as u64);
                if float {
                    for r in 0..n {
                        write2(
                            &mut d,
                            g,
                            r,
                            0,
                            if r % 3 == 0 {
                                0x80000000
                            } else if r % 3 == 1 {
                                0x7fc00000 + (r % 31) as u32
                            } else {
                                0
                            },
                        );
                    }
                }
                for i in 0..c {
                    for m in 1..=14 {
                        if valid_mode(g, i, m) {
                            let v = lane_encode(&d, g, i, m);
                            let p: Vec<_> = v.chunks_exact(n).collect();
                            let mut out = d.clone();
                            for r in 0..n {
                                write2(&mut out, g, r, i, 0);
                            }
                            lane_decode(&mut out, g, i, m, &p).unwrap();
                            assert_eq!(out, d, "width {w} component {i} role {role} mode {m}");
                        }
                    }
                }
            }
        }
    }
    fn fixture() -> Vec<u8> {
        let n = 128;
        let mut bin = Vec::new();
        let mut views = Vec::new();
        let mut acc = Vec::new();
        for (i, c) in [3usize, 3, 2, 1].into_iter().enumerate() {
            let off = bin.len();
            let w = if i == 3 { 2 } else { 4 };
            for r in 0..n {
                for j in 0..c {
                    if i == 3 {
                        bin.extend_from_slice(&((r % 27) as u16).to_le_bytes());
                    } else {
                        let v = if j == 0 {
                            (r % 7) as u32
                        } else if r % 5 == 0 {
                            0x80000000
                        } else {
                            0x7fc00000 | ((r % 31) as u32)
                        };
                        bin.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            views.push(format!(
                "{{\"buffer\":0,\"byteOffset\":{off},\"byteLength\":{}}}",
                bin.len() - off
            ));
            let ct = if w == 2 { 5123 } else { 5126 };
            let ty = match c {
                1 => "SCALAR",
                2 => "VEC2",
                _ => "VEC3",
            };
            acc.push(format!(
                "{{\"bufferView\":{i},\"componentType\":{ct},\"count\":{n},\"type\":\"{ty}\"}}"
            ));
        }
        let j=format!("{{\"asset\":{{\"version\":\"2.0\"}},\"buffers\":[{{\"byteLength\":{}}}],\"bufferViews\":[{}],\"accessors\":[{}],\"meshes\":[{{\"primitives\":[{{\"attributes\":{{\"POSITION\":0,\"NORMAL\":1,\"TEXCOORD_0\":2}},\"indices\":3}}]}}]}}",bin.len(),views.join(","),acc.join(","));
        let mut j = j.into_bytes();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let mut d = b"glTF".to_vec();
        le(&mut d, 2);
        le(&mut d, 28 + j.len() + bin.len());
        le(&mut d, j.len());
        d.extend_from_slice(b"JSON");
        d.extend(j);
        le(&mut d, bin.len());
        d.extend_from_slice(b"BIN\0");
        d.extend(bin);
        d
    }
    #[test]
    fn named_roles_and_layout_mutations() {
        let d = fixture();
        let gs = geometry2(&d).unwrap();
        assert_eq!(
            gs.iter().map(|x| x.role).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        for mode in 0..=2 {
            let p = prepare_variant(&d, mode).unwrap();
            let cs = p.channels.into_iter().map(|x| x.1).collect::<Vec<_>>();
            assert_eq!(restore(&p.layout, &cs, d.len()).unwrap(), d);
            for i in 0..p.layout.len() {
                let mut bad = p.layout.clone();
                bad[i] ^= 255;
                let r = std::panic::catch_unwind(|| restore(&bad, &cs, d.len()));
                assert!(r.is_ok());
                assert!(r.unwrap().is_err(), "layout mutation accepted {mode} {i}");
            }
            let mut bad = cs.clone();
            bad[1][0] ^= 1;
            assert!(restore(&p.layout, &bad, d.len()).is_err());
            assert!(restore(&p.layout, &cs[..cs.len() - 1], d.len()).is_err());
        }
    }
}
