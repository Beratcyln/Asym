// Lossless primitive array filters. NPY v1/v2/v3 strict literal grammar;
// MAT v5 uncompressed numeric matrices. No floating-point operations on
// actual data, no value conversion or rounding; all arithmetic modular.
const CAP: usize = 16 << 20;
#[derive(Clone, Copy, Debug)]
struct Span {
    at: usize,
    n: usize,
    w: usize,
    be: bool,
    float: bool,
    row: usize,
}
fn u16at(d: &[u8], p: usize, be: bool) -> Option<usize> {
    let x: [u8; 2] = d.get(p..p.checked_add(2)?)?.try_into().ok()?;
    Some(if be {
        u16::from_be_bytes(x)
    } else {
        u16::from_le_bytes(x)
    } as usize)
}
fn u32at(d: &[u8], p: usize, be: bool) -> Option<usize> {
    let x: [u8; 4] = d.get(p..p.checked_add(4)?)?.try_into().ok()?;
    Some(if be {
        u32::from_be_bytes(x)
    } else {
        u32::from_le_bytes(x)
    } as usize)
}
struct Lex<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Lex<'a> {
    fn ws(&mut self) {
        while self.d.get(self.p).is_some_and(|x| x.is_ascii_whitespace()) {
            self.p += 1;
        }
    }
    fn ch(&mut self, c: u8) -> Option<()> {
        self.ws();
        if self.d.get(self.p) == Some(&c) {
            self.p += 1;
            Some(())
        } else {
            None
        }
    }
    fn str(&mut self) -> Option<&'a [u8]> {
        self.ws();
        let q = *self.d.get(self.p)?;
        if q != b'\'' && q != b'"' {
            return None;
        }
        self.p += 1;
        let a = self.p;
        while let Some(&b) = self.d.get(self.p) {
            if b == q {
                let x = &self.d[a..self.p];
                self.p += 1;
                return Some(x);
            }
            if b == b'\\' || !b.is_ascii() || b < 32 {
                return None;
            }
            self.p += 1;
            if self.p - a > 64 {
                return None;
            }
        }
        None
    }
    fn literal(&mut self, s: &[u8]) -> Option<()> {
        self.ws();
        if self.d.get(self.p..self.p.checked_add(s.len())?)? != s {
            return None;
        }
        self.p += s.len();
        Some(())
    }
    fn number(&mut self) -> Option<usize> {
        self.ws();
        let a = self.p;
        let mut x = 0usize;
        while let Some(&b) = self.d.get(self.p) {
            if !b.is_ascii_digit() {
                break;
            }
            x = x.checked_mul(10)?.checked_add((b - b'0') as usize)?;
            self.p += 1;
        }
        if self.p == a || self.p - a > 18 {
            return None;
        }
        Some(x)
    }
}
fn npy(d: &[u8]) -> Option<Vec<Span>> {
    if d.len() < 16 || d.len() > CAP || d.get(..6)? != b"\x93NUMPY" || d[7] != 0 {
        return None;
    }
    let (p, len) = match d[6] {
        1 => (10usize, u16at(d, 8, false)?),
        2 | 3 => (12usize, u32at(d, 8, false)?),
        _ => return None,
    };
    let at = p.checked_add(len)?;
    if len > 65536 || at > d.len() || at % 16 != 0 || *d.get(at - 1)? != b'\n' {
        return None;
    }
    let mut l = Lex {
        d: d.get(p..at)?,
        p: 0,
    };
    l.ch(b'{')?;
    let (mut desc, mut fortran, mut shape) = (None, None, None);
    for _ in 0..3 {
        let k = l.str()?;
        l.ch(b':')?;
        match k {
            b"descr" if desc.is_none() => desc = Some(l.str()?),
            b"fortran_order" if fortran.is_none() => {
                l.ws();
                fortran = Some(if l.d.get(l.p) == Some(&b'T') {
                    l.literal(b"True")?;
                    true
                } else {
                    l.literal(b"False")?;
                    false
                });
            }
            b"shape" if shape.is_none() => {
                l.ch(b'(')?;
                let mut dims = Vec::new();
                loop {
                    l.ws();
                    if l.d.get(l.p) == Some(&b')') {
                        l.p += 1;
                        break;
                    }
                    dims.push(l.number()?);
                    if dims.len() > 32 {
                        return None;
                    }
                    l.ws();
                    if l.d.get(l.p) == Some(&b',') {
                        l.p += 1;
                    } else if l.d.get(l.p) == Some(&b')') && dims.len() >= 2 {
                        l.p += 1;
                        break;
                    } else {
                        return None;
                    }
                }
                shape = Some(dims);
            }
            _ => return None,
        }
        l.ws();
        if l.d.get(l.p) == Some(&b',') {
            l.p += 1;
        } else if l.d.get(l.p) != Some(&b'}') {
            return None;
        }
    }
    l.ch(b'}')?;
    l.ws();
    if l.p != l.d.len() {
        return None;
    }
    let dt = desc?;
    if dt.len() != 3 {
        return None;
    }
    let w = (dt[2].checked_sub(b'0')?) as usize;
    let be = match (dt[0], w) {
        (b'<', 2 | 4 | 8) => false,
        (b'>', 2 | 4 | 8) => true,
        (b'|', 1) => false,
        (b'<', 1) | (b'>', 1) => false,
        _ => return None,
    };
    let float = match dt[1] {
        b'f' if matches!(w, 2 | 4 | 8) => true,
        b'i' | b'u' if matches!(w, 1 | 2 | 4 | 8) => false,
        b'b' if w == 1 => false,
        _ => return None,
    };
    let dims = shape?;
    let n = dims.iter().try_fold(1usize, |a, &v| a.checked_mul(v))?;
    if n < 128 || n.checked_mul(w)? != d.len().checked_sub(at)? {
        return None;
    }
    let row = if fortran? {
        dims.first().copied().unwrap_or(1)
    } else {
        dims.last().copied().unwrap_or(1)
    };
    Some(vec![Span {
        at,
        n,
        w,
        be,
        float,
        row,
    }])
}
// MAT element tags: both small data and standard 8-byte tags. All offsets
// and matrix geometry checked. Padding and name bytes remain untouched.
fn elem(d: &[u8], p: usize, end: usize, be: bool) -> Option<(usize, usize, usize, usize)> {
    if p.checked_add(8)? > end {
        return None;
    }
    let a = u32at(d, p, be)?;
    let sm = u16at(d, p + 2, be)?;
    let smt = u16at(d, p, be)?;
    // MAT small format: first uint16 type, second uint16 length, for
    // either endian. For standard big-endian, first uint16 is zero.
    if smt != 0 && sm != 0 {
        if sm > 4 || smt > 18 {
            return None;
        }
        return Some((smt, p + 4, sm, p + 8));
    }
    if !be && a >> 16 != 0 {
        return None;
    }
    let n = u32at(d, p + 4, be)?;
    let at = p + 8;
    let next = at.checked_add(n.checked_add(7)? & !7)?;
    if next > end {
        return None;
    }
    Some((a, at, n, next))
}
fn mat(d: &[u8]) -> Option<Vec<Span>> {
    if d.len() < 136 || d.len() > CAP || !d.starts_with(b"MATLAB 5.0 MAT-file") {
        return None;
    }
    let be = match d.get(126..128)? {
        b"IM" => false,
        b"MI" => true,
        _ => return None,
    };
    if u16at(d, 124, be)? != 0x100 {
        return None;
    }
    if d.get(116..124)?.iter().any(|x| *x != 0) {
        return None;
    } // no subsystem directory
    let mut out = Vec::new();
    let mut p = 128usize;
    while p < d.len() {
        let (t, at, n, next) = elem(d, p, d.len(), be)?;
        if t != 14 || n < 32 {
            return None;
        }
        let end = at.checked_add(n)?;
        let (ft, fa, fnn, q) = elem(d, at, end, be)?;
        if ft != 6 || fnn != 8 {
            return None;
        }
        let flags = u32at(d, fa, be)?;
        if flags & !255 != 0 {
            return None;
        } // excludes complex/logical/object classes
        let class = flags & 255;
        let (w, t_real, float) = match class {
            6 => (8usize, 9, true),
            7 => (4, 7, true),
            8 => (1, 1, false),
            9 => (1, 2, false),
            10 => (2, 3, false),
            11 => (2, 4, false),
            12 => (4, 5, false),
            13 => (4, 6, false),
            14 => (8, 12, false),
            15 => (8, 13, false),
            _ => return None,
        };
        let (dt, da, dn, q) = elem(d, q, end, be)?;
        if dt != 5 || dn < 8 || dn % 4 != 0 || dn > 128 {
            return None;
        }
        let mut count = 1usize;
        let mut row = 0usize;
        for i in (0..dn).step_by(4) {
            let x = u32at(d, da + i, be)?;
            if x > i32::MAX as usize {
                return None;
            }
            if i == 0 {
                row = x;
            }
            count = count.checked_mul(x)?;
        }
        let (nt, _na, nn, q) = elem(d, q, end, be)?;
        if nt != 1 || nn > 65536 {
            return None;
        }
        let (ty, ra, rn, q) = elem(d, q, end, be)?;
        if ty != t_real || count.checked_mul(w)? != rn || q != end {
            return None;
        }
        if count >= 128 {
            out.push(Span {
                at: ra,
                n: count,
                w,
                be,
                float,
                row,
            });
            if out.len() > 128 {
                return None;
            }
        }
        p = next;
    }
    if p != d.len() || out.is_empty() {
        return None;
    }
    Some(out)
}
#[inline]
fn mask(w: usize) -> u64 {
    if w == 8 {
        u64::MAX
    } else {
        (1u64 << (8 * w)) - 1
    }
}
#[inline]
fn load(b: &[u8], i: usize, w: usize, be: bool) -> u64 {
    let p = i * w;
    let s = &b[p..p + w];
    match (w, be) {
        (1, _) => s[0] as u64,
        (2, false) => u16::from_le_bytes(s.try_into().unwrap()) as u64,
        (2, true) => u16::from_be_bytes(s.try_into().unwrap()) as u64,
        (4, false) => u32::from_le_bytes(s.try_into().unwrap()) as u64,
        (4, true) => u32::from_be_bytes(s.try_into().unwrap()) as u64,
        (8, false) => u64::from_le_bytes(s.try_into().unwrap()),
        (8, true) => u64::from_be_bytes(s.try_into().unwrap()),
        _ => unreachable!(),
    }
}
#[inline]
fn store(b: &mut [u8], i: usize, w: usize, be: bool, v: u64) {
    let p = i * w;
    if be {
        b[p..p + w].copy_from_slice(&v.to_be_bytes()[8 - w..]);
    } else {
        b[p..p + w].copy_from_slice(&v.to_le_bytes()[..w]);
    }
}
#[inline]
fn ord(v: u64, sign: u64, m: u64) -> u64 {
    if v & sign != 0 {
        (!v) & m
    } else {
        v ^ sign
    }
}
#[inline]
fn unord(v: u64, sign: u64, m: u64) -> u64 {
    if v & sign != 0 {
        v ^ sign
    } else {
        (!v) & m
    }
}
#[inline]
fn zz(v: u64, sign: u64, m: u64) -> u64 {
    ((v << 1) ^ if v & sign != 0 { m } else { 0 }) & m
}
#[inline]
fn unzz(v: u64, m: u64) -> u64 {
    ((v >> 1) ^ if v & 1 != 0 { m } else { 0 }) & m
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mode {
    kind: u8,
    lag: usize,
}
#[inline]
fn val(b: &[u8], i: usize, s: Span, ordered: bool, sign: u64, m: u64) -> u64 {
    let x = load(b, i, s.w, s.be);
    if ordered {
        ord(x, sign, m)
    } else {
        x
    }
}
#[inline]
fn predict(b: &[u8], i: usize, s: Span, mode: Mode, ordered: bool, sign: u64, m: u64) -> u64 {
    let lag = mode.lag;
    if mode.kind >= 5 {
        let left = i > 0 && i % lag != 0;
        let up = i >= lag;
        match (left, up) {
            (true, true) => {
                val(b, i - 1, s, ordered, sign, m)
                    .wrapping_add(val(b, i - lag, s, ordered, sign, m))
                    .wrapping_sub(val(b, i - lag - 1, s, ordered, sign, m))
                    & m
            }
            (true, false) => val(b, i - 1, s, ordered, sign, m),
            (false, true) => val(b, i - lag, s, ordered, sign, m),
            _ => 0,
        }
    } else if i >= lag {
        val(b, i - lag, s, ordered, sign, m)
    } else {
        0
    }
}
#[inline]
fn residual(b: &[u8], i: usize, s: Span, mode: Mode) -> u64 {
    let m = mask(s.w);
    let sign = 1u64 << (s.w * 8 - 1);
    let ordered = matches!(mode.kind, 4 | 6);
    let x = val(b, i, s, ordered, sign, m);
    if mode.kind <= 1 {
        return x;
    }
    let p = predict(b, i, s, mode, ordered, sign, m);
    if mode.kind == 2 {
        x ^ p
    } else {
        zz(x.wrapping_sub(p) & m, sign, m)
    }
}
fn estimate(b: &[u8], s: Span, mode: Mode) -> f64 {
    let mut hist = [[0u32; 256]; 8];
    let mut prev = [0u8; 8];
    let mut changes = [0usize; 8];
    let mut same = 0usize;
    let mut count = 0usize;
    let window = 2048usize.min(s.n);
    let starts = if s.n > window * 3 {
        [0, (s.n - window) / 2, s.n - window]
    } else {
        [0, 0, 0]
    };
    let mut laststart = usize::MAX;
    for start in starts {
        if start == laststart {
            continue;
        }
        laststart = start;
        for i in start..start + window {
            let v = residual(b, i, s, mode).to_le_bytes();
            if i > start && v[..s.w] == prev[..s.w] {
                same += 1;
            }
            for j in 0..s.w {
                hist[j][v[j] as usize] += 1;
                if i > start && v[j] != prev[j] {
                    changes[j] += 1;
                }
            }
            prev = v;
            count += 1;
        }
    }
    let n = count as f64;
    let mut score = 0.;
    // Penalize changing lane distributions less when long runs exist. This
    // is a cheap proxy for the existing backend's combined context/LZ coder.
    for j in 0..s.w {
        let entropy = hist[j]
            .iter()
            .filter(|&&v| v > 0)
            .map(|&v| {
                let p = v as f64 / n;
                -p * p.log2()
            })
            .sum::<f64>();
        let change = (changes[j] as f64 / n).min(1.);
        score += entropy * (0.70 + 0.30 * change);
    }
    score - (same as f64 / n) * 0.1
}
fn choose(b: &[u8], s: Span) -> Option<Mode> {
    let mut modes = vec![
        Mode { kind: 1, lag: 1 },
        Mode { kind: 2, lag: 1 },
        Mode { kind: 3, lag: 1 },
    ];
    if s.float {
        modes.push(Mode { kind: 4, lag: 1 })
    }
    if s.row > 1 && s.row < s.n && s.row <= 65536 {
        modes.push(Mode {
            kind: 2,
            lag: s.row,
        });
        modes.push(Mode {
            kind: 3,
            lag: s.row,
        });
        modes.push(Mode {
            kind: 5,
            lag: s.row,
        });
        if s.float {
            modes.push(Mode {
                kind: 4,
                lag: s.row,
            });
            modes.push(Mode {
                kind: 6,
                lag: s.row,
            });
        }
    }
    let mut best = (modes[0], f64::INFINITY);
    for mode in modes {
        let x = estimate(b, s, mode);
        if x < best.1 {
            best = (mode, x);
        }
    }
    // Random byte arrays usually cannot improve. Float shuffling may
    // exploit high-byte lanes even at high estimated entropy.
    if s.w == 1 && best.1 >= 7.95 || best.1 >= 8. * s.w as f64 - 0.03 {
        return None;
    }
    Some(best.0)
}
fn valid(s: Span, m: Mode) -> bool {
    if m.kind == 0 {
        return m.lag == 1;
    }
    if m.lag == 0 || m.lag > s.n || m.kind > 6 || matches!(m.kind, 4 | 6) && !s.float {
        return false;
    }
    if m.kind == 1 && m.lag != 1 {
        return false;
    }
    if m.kind >= 5 && (m.lag != s.row || m.lag <= 1 || m.lag >= s.n) {
        return false;
    }
    true
}
fn forward(b: &[u8], out: &mut [u8], s: Span, mode: Mode) {
    for i in 0..s.n {
        let v = residual(b, i, s, mode).to_le_bytes();
        for j in 0..s.w {
            out[j * s.n + i] = v[j];
        }
    }
}
fn inverse(b: &[u8], out: &mut [u8], s: Span, mode: Mode) {
    let m = mask(s.w);
    let sign = 1u64 << (s.w * 8 - 1);
    let ordered = matches!(mode.kind, 4 | 6);
    for i in 0..s.n {
        let mut v = [0u8; 8];
        for j in 0..s.w {
            v[j] = b[j * s.n + i];
        }
        let x = u64::from_le_bytes(v);
        let p = if mode.kind <= 1 {
            0
        } else {
            predict(out, i, s, mode, ordered, sign, m)
        };
        let x = match mode.kind {
            1 => x,
            2 => x ^ p,
            _ => unzz(x, m).wrapping_add(p) & m,
        };
        store(
            out,
            i,
            s.w,
            s.be,
            if ordered { unord(x, sign, m) } else { x },
        );
    }
}
fn parse(d: &[u8], id: u8) -> Option<Vec<Span>> {
    if id == 1 {
        npy(d)
    } else if id == 2 {
        mat(d)
    } else {
        None
    }
}
pub fn encode(src: &[u8], extension: &str) -> Option<Vec<u8>> {
    let id = if extension.eq_ignore_ascii_case("npy") {
        1
    } else if extension.eq_ignore_ascii_case("mat") {
        2
    } else {
        return None;
    };
    let spans = parse(src, id)?;
    let hdr = 6usize.checked_add(spans.len().checked_mul(5)?)?;
    if src.len().checked_add(hdr)? > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(src.len() + hdr);
    out.extend_from_slice(b"NUM9");
    out.push(id);
    out.push(spans.len() as u8);
    let mut modes = Vec::with_capacity(spans.len());
    let mut any = false;
    for &s in &spans {
        let b = src.get(s.at..s.at.checked_add(s.n.checked_mul(s.w)?)?)?;
        let mode = choose(b, s).unwrap_or(Mode { kind: 0, lag: 1 });
        if mode.kind != 0 {
            any = true;
        }
        out.push(mode.kind);
        out.extend_from_slice(&(mode.lag as u32).to_le_bytes());
        modes.push(mode);
    }
    if !any {
        return None;
    }
    out.extend_from_slice(src);
    for (&s, &mode) in spans.iter().zip(&modes) {
        if mode.kind == 0 {
            continue;
        }
        let end = s.at + s.n * s.w;
        forward(&src[s.at..end], &mut out[hdr + s.at..hdr + end], s, mode);
    }
    Some(out)
}
pub fn decode(d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    fn f(d: &[u8], expected: usize) -> Option<Vec<u8>> {
        if d.len() > CAP || expected > CAP || d.get(..4)? != b"NUM9" {
            return None;
        }
        let id = *d.get(4)?;
        let n = *d.get(5)? as usize;
        if n == 0 || n > 128 {
            return None;
        }
        let hdr = 6 + n * 5;
        let body = d.get(hdr..)?;
        if body.len() != expected {
            return None;
        }
        let spans = parse(body, id)?;
        if spans.len() != n {
            return None;
        }
        let mut out = body.to_vec();
        for (i, &s) in spans.iter().enumerate() {
            let mode = Mode {
                kind: *d.get(6 + 5 * i)?,
                lag: u32at(d, 7 + 5 * i, false)?,
            };
            if !valid(s, mode) {
                return None;
            }
            if mode.kind == 0 {
                continue;
            }
            let end = s.at + s.n * s.w;
            inverse(&body[s.at..end], &mut out[s.at..end], s, mode);
        }
        Some(out)
    }
    f(d, expected).ok_or_else(|| "NUM9 malformed/unsupported array".into())
}
