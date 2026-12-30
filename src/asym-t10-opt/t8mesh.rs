//! Reversible semantic byte layout for binary PLY and canonical OBJ line runs.
//! No quantization, no external compressor; unsupported syntax remains raw.
const CAP: usize = 16 << 20;
const MAX_COL: usize = 48;
type R<T> = Result<T, String>;
fn bad<T>() -> R<T> {
    Err("invalid MSH1 transform".into())
}
fn put(o: &mut Vec<u8>, n: usize) {
    o.extend_from_slice(&(n as u32).to_le_bytes());
}
struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let e = self.p.checked_add(n).ok_or("mesh span")?;
        let b = self.d.get(self.p..e).ok_or("mesh span")?;
        self.p = e;
        Ok(b)
    }
    fn b(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn n(&mut self) -> R<usize> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }
}
fn mask(w: usize) -> u32 {
    if w == 4 {
        u32::MAX
    } else {
        (1u32 << (8 * w)) - 1
    }
}
fn zz(x: u32, w: usize) -> u32 {
    let m = mask(w);
    (((x & m) << 1) ^ 0u32.wrapping_sub((x & m) >> (8 * w - 1))) & m
}
fn unzz(x: u32, w: usize) -> u32 {
    ((x >> 1) ^ 0u32.wrapping_sub(x & 1)) & mask(w)
}
fn word(x: &[u8], w: usize, be: bool) -> u32 {
    if be {
        x.iter().take(w).fold(0, |a, &b| (a << 8) | u32::from(b))
    } else {
        x.iter()
            .take(w)
            .rev()
            .fold(0, |a, &b| (a << 8) | u32::from(b))
    }
}
fn append_word(o: &mut Vec<u8>, x: u32, w: usize, be: bool) {
    if be {
        o.extend_from_slice(&x.to_be_bytes()[4 - w..]);
    } else {
        o.extend_from_slice(&x.to_le_bytes()[..w]);
    }
}
#[derive(Clone, Copy, Debug)]
struct Mode {
    m: u8,
    lag: usize,
}
fn prior(d: &[u32], i: usize, back: usize) -> u32 {
    if i >= back {
        d[i - back]
    } else {
        0
    }
}
fn pred(d: &[u32], i: usize, m: Mode) -> u32 {
    let a = prior(d, i, 1);
    let b = prior(d, i, 2);
    let c = prior(d, i, 3);
    let e = prior(d, i, 4);
    match m.m {
        0 => 0,
        1 | 2 => a,
        3 => {
            if i < 2 {
                a
            } else {
                a.wrapping_mul(2).wrapping_sub(b)
            }
        }
        4 => {
            if i < 3 {
                a
            } else {
                a.wrapping_mul(3)
                    .wrapping_sub(b.wrapping_mul(3))
                    .wrapping_add(c)
            }
        }
        5 => {
            if i < 4 {
                a
            } else {
                a.wrapping_mul(4)
                    .wrapping_sub(b.wrapping_mul(6))
                    .wrapping_add(c.wrapping_mul(4))
                    .wrapping_sub(e)
            }
        }
        6 => prior(d, i, m.lag),
        7 => {
            if i < 2 {
                a
            } else {
                let a = f32::from_bits(a);
                let b = f32::from_bits(b);
                (a + a - b).to_bits()
            }
        }
        8 => {
            if i < 3 {
                a
            } else {
                let a = f32::from_bits(a);
                let b = f32::from_bits(b);
                let c = f32::from_bits(c);
                (a * 3.0 - b * 3.0 + c).to_bits()
            }
        }
        9 => {
            if i < 3 {
                a
            } else {
                let a = f32::from_bits(a);
                let b = f32::from_bits(b);
                let c = f32::from_bits(c);
                (a + (a - b) + (a - b) - (b - c)).to_bits()
            }
        }
        10 => {
            if i <= m.lag {
                a
            } else {
                a.wrapping_add(prior(d, i, m.lag))
                    .wrapping_sub(prior(d, i, m.lag + 1))
            }
        }
        11 => {
            if i <= m.lag {
                a
            } else {
                (f32::from_bits(a) + f32::from_bits(prior(d, i, m.lag))
                    - f32::from_bits(prior(d, i, m.lag + 1)))
                .to_bits()
            }
        }
        12 => {
            if i <= m.lag + 1 {
                a
            } else {
                let a = f32::from_bits(a);
                let b = f32::from_bits(b);
                let q = f32::from_bits(prior(d, i, m.lag));
                let r = f32::from_bits(prior(d, i, m.lag + 1));
                let s = f32::from_bits(prior(d, i, m.lag + 2));
                (a * 2.0 - b + q - r * 2.0 + s).to_bits()
            }
        }
        _ => 0,
    }
}
fn residual(d: &[u32], i: usize, w: usize, m: Mode) -> u32 {
    let p = pred(d, i, m);
    let x = d[i];
    match m.m {
        0 => x,
        1 => x ^ p,
        _ => zz(x.wrapping_sub(p), w),
    }
}
// Log-histogram cost (per byte plane) + local transitions.  The sampler
// spans the whole column with contiguous chunks rather than assuming a grid.
fn score(d: &[u32], w: usize, m: Mode) -> f64 {
    let n = d.len();
    if n == 0 {
        return 0.0;
    }
    let mut hist = [[0u32; 256]; 4];
    let mut prev = [0u8; 4];
    let mut changes = 0usize;
    let mut count = 0usize;
    let hop = (n.div_ceil(8192)).max(1);
    let chunk = 128;
    let mut i = 0;
    while i < n {
        for j in i..(i + chunk).min(n) {
            let q = residual(d, j, w, m).to_le_bytes();
            for k in 0..w {
                hist[k][q[k] as usize] += 1;
                if q[k] != prev[k] {
                    changes += 1
                }
                prev[k] = q[k]
            }
            count += 1;
        }
        i = i.saturating_add(chunk * hop);
    }
    let c = count as f64;
    let mut s = 0f64;
    for h in hist.iter().take(w) {
        for &x in h {
            if x != 0 {
                let f = x as f64;
                s += f * (c / f).log2();
            }
        }
    }
    s + changes as f64 * 0.5 + if m.lag != 0 { 16.0 } else { 0.0 }
}
fn grid_lag(columns: &[Vec<u32>]) -> usize {
    let mut best = (0usize, 0.0f64);
    for d in columns.iter().take(3) {
        let n = d.len();
        if n < 32 {
            continue;
        }
        let step = (n / 2048).max(1);
        let same = (0..n).step_by(step).filter(|&i| d[i] == d[0]).count();
        if same as f64 / (n.div_ceil(step)) as f64 > 0.85 {
            continue;
        }
        let mut tested = 0;
        for lag in 2..=2048.min(n / 4) {
            if d[lag] != d[0] {
                continue;
            }
            tested += 1;
            if tested > 12 {
                break;
            }
            let mut c = 0usize;
            let mut k = 0usize;
            for i in (lag..n).step_by(step) {
                k += 1;
                if d[i] == d[i - lag] {
                    c += 1
                }
            }
            let s = c as f64 / k.max(1) as f64;
            if s > 0.6
                && (s > best.1 + 0.001
                    || (s - best.1).abs() < 0.001 && (best.0 == 0 || lag < best.0))
            {
                best = (lag, s);
            }
        }
    }
    best.0
}
fn choose(d: &[u32], w: usize, isfloat: bool, grid: usize) -> Mode {
    let mut modes = vec![Mode { m: 0, lag: 0 }];
    if d.len() >= 8 {
        for m in 1..=5 {
            modes.push(Mode { m, lag: 0 })
        }
        for lag in [2, 3, 4] {
            modes.push(Mode { m: 6, lag })
        }
        if grid > 0 {
            modes.push(Mode { m: 6, lag: grid });
            modes.push(Mode { m: 10, lag: grid })
        }
        if w == 4
            && isfloat
            && d.iter().all(|&x| {
                let f = f32::from_bits(x);
                f.is_finite() && f.abs() <= 1e20
            })
        {
            for m in 7..=9 {
                modes.push(Mode { m, lag: 0 })
            }
            if grid > 0 {
                modes.push(Mode { m: 11, lag: grid });
                modes.push(Mode { m: 12, lag: grid })
            }
        }
    }
    let mut best = (modes[0], f64::INFINITY);
    for m in modes {
        let s = score(d, w, m);
        if s < best.1 {
            best = (m, s)
        }
    }
    best.0
}
fn emit_column(o: &mut Vec<u8>, d: &[u32], w: usize, isfloat: bool, grid: usize) {
    let m = choose(d, w, isfloat, grid);
    o.push(m.m);
    o.extend_from_slice(&(m.lag as u16).to_le_bytes());
    let n = d.len();
    let p = o.len();
    o.resize(p + n * w, 0);
    for i in 0..n {
        let v = residual(d, i, w, m).to_le_bytes();
        for j in 0..w {
            o[p + j * n + i] = v[j]
        }
    }
}
fn load_column(r: &mut Reader<'_>, n: usize, w: usize, isfloat: bool) -> R<Vec<u32>> {
    if ![1, 2, 4].contains(&w) || n > CAP / w {
        return bad();
    }
    let m = r.b()?;
    let lag = u16::from_le_bytes(r.take(2)?.try_into().unwrap()) as usize;
    if m > 12
        || matches!(m, 7 | 8 | 9 | 11 | 12) && (!isfloat || w != 4)
        || matches!(m, 6 | 10 | 11 | 12) && (lag == 0 || lag > 2048 || lag > n)
        || !matches!(m, 6 | 10 | 11 | 12) && lag != 0
    {
        return bad();
    }
    let d = r.take(n.checked_mul(w).ok_or("mesh col overflow")?)?;
    let mut o = Vec::with_capacity(n);
    for i in 0..n {
        let mut x = 0u32;
        for j in 0..w {
            x |= (d[j * n + i] as u32) << (8 * j)
        }
        let p = pred(&o, i, Mode { m, lag });
        let v = match m {
            0 => x,
            1 => x ^ p,
            _ => unzz(x, w).wrapping_add(p) & mask(w),
        };
        if matches!(m, 7 | 8 | 9 | 11 | 12) {
            let f = f32::from_bits(v);
            if !f.is_finite() || f.abs() > 1e20 {
                return bad();
            }
        }
        o.push(v)
    }
    Ok(o)
}
#[derive(Clone, Copy)]
struct Field {
    w: usize,
    float: bool,
}
fn field(s: &str) -> Option<Field> {
    let (w, float) = match s {
        "char" | "uchar" | "int8" | "uint8" => (1, false),
        "short" | "ushort" | "int16" | "uint16" => (2, false),
        "int" | "uint" | "int32" | "uint32" => (4, false),
        "float" | "float32" => (4, true),
        _ => return None,
    };
    Some(Field { w, float })
}
struct Ply {
    be: bool,
    nv: usize,
    nf: usize,
    fields: Vec<Field>,
    index_w: usize,
    end: usize,
    record: usize,
}
fn ply_header(d: &[u8]) -> Option<Ply> {
    let mut p = 0usize;
    let mut fmt = None;
    let mut v = None;
    let mut f = None;
    let mut fields = Vec::new();
    let mut iw = None;
    let mut state = 0;
    while p < d.len() && p < 65536 {
        let n = d[p..].iter().position(|&b| b == b'\n')?;
        let q = p + n + 1;
        if q > 65536 {
            return None;
        }
        let row = std::str::from_utf8(&d[p..q])
            .ok()?
            .trim_end_matches(&['\r', '\n'][..]);
        let t = row.split_ascii_whitespace().collect::<Vec<_>>();
        if p == 0 {
            if t != ["ply"] {
                return None;
            }
        } else {
            match t.as_slice() {
                ["format", "binary_little_endian", "1.0"] if fmt.is_none() => fmt = Some(false),
                ["format", "binary_big_endian", "1.0"] if fmt.is_none() => fmt = Some(true),
                ["element", "vertex", n] if state == 0 => {
                    v = Some(n.parse::<usize>().ok()?);
                    state = 1
                }
                ["element", "face", n] if state == 1 => {
                    f = Some(n.parse::<usize>().ok()?);
                    state = 2
                }
                ["property", ty, _] if state == 1 => {
                    fields.push(field(ty)?);
                    if fields.len() > MAX_COL {
                        return None;
                    }
                }
                ["property", "list", "uchar" | "uint8", ty, "vertex_indices" | "vertex_index"]
                    if state == 2 && iw.is_none() =>
                {
                    let a = field(ty)?;
                    if a.float {
                        return None;
                    }
                    iw = Some(a.w)
                }
                ["end_header"] => {
                    let nv = v?;
                    let nf = f.unwrap_or(0);
                    let record = fields.iter().map(|x| x.w).sum::<usize>();
                    if nv == 0
                        || record == 0
                        || nv.checked_mul(record)? > CAP
                        || nf > CAP / 2
                        || state == 2 && iw.is_none()
                    {
                        return None;
                    }
                    return Some(Ply {
                        be: fmt?,
                        nv,
                        nf,
                        fields,
                        index_w: iw.unwrap_or(4),
                        end: q,
                        record,
                    });
                }
                ["comment", ..] | ["obj_info", ..] => (),
                _ => return None,
            }
        }
        p = q;
    }
    None
}
fn ply_enc(d: &[u8]) -> Option<Vec<u8>> {
    let h = ply_header(d)?;
    let ve = h.end.checked_add(h.nv.checked_mul(h.record)?)?;
    let vd = d.get(h.end..ve)?;
    let mut columns = Vec::new();
    let mut off = 0;
    for f in &h.fields {
        let mut a = Vec::with_capacity(h.nv);
        for j in 0..h.nv {
            let p = j * h.record + off;
            a.push(word(&vd[p..p + f.w], f.w, h.be));
        }
        columns.push(a);
        off += f.w
    }
    let lag = grid_lag(&columns);
    let mut counts = Vec::with_capacity(h.nf);
    let mut indices: Vec<Vec<u32>> = vec![Vec::new(); 16];
    let mut p = ve;
    for _ in 0..h.nf {
        let count = *d.get(p)? as usize;
        p += 1;
        if count == 0 || count > 16 {
            return None;
        }
        counts.push(count as u8);
        let mut root = 0u32;
        for j in 0..count {
            let q = p.checked_add(h.index_w)?;
            let v = word(d.get(p..q)?, h.index_w, h.be);
            p = q;
            if j == 0 {
                root = v
            }
            indices[j].push(
                v.wrapping_sub(root)
                    .wrapping_add(if j == 0 { root } else { 0 })
                    & mask(h.index_w),
            );
        }
    }
    if p != d.len() {
        return None;
    }
    let mut o = b"MSH1\x01".to_vec();
    put(&mut o, h.end);
    o.extend_from_slice(&d[..h.end]);
    for (a, f) in columns.iter().zip(&h.fields) {
        emit_column(&mut o, a, f.w, f.float, lag)
    }
    o.extend_from_slice(&counts);
    let max = counts.iter().copied().max().unwrap_or(0) as usize;
    for a in indices.iter().take(max) {
        emit_column(&mut o, a, h.index_w, false, 0)
    }
    Some(o)
}
fn ply_dec(r: &mut Reader<'_>, expected: usize) -> R<Vec<u8>> {
    let he = r.n()?;
    if he > 65536 || he > expected {
        return bad();
    }
    let hd = r.take(he)?;
    let h = ply_header(hd).ok_or("mesh ply header")?;
    if h.end != he {
        return bad();
    }
    let data_len = h.nv.checked_mul(h.record).ok_or("mesh vertex size")?;
    let vertex_end = he.checked_add(data_len).ok_or("mesh vertex size")?;
    if vertex_end > expected {
        return bad();
    }
    let mut cols = Vec::new();
    for f in &h.fields {
        cols.push(load_column(r, h.nv, f.w, f.float)?)
    }
    let counts = r.take(h.nf)?;
    let mut ns = [0usize; 16];
    let mut face_len = h.nf;
    for &n in counts {
        if n == 0 || n > 16 {
            return bad();
        }
        face_len = face_len
            .checked_add(n as usize * h.index_w)
            .ok_or("mesh index size")?;
        for j in 0..n as usize {
            ns[j] += 1
        }
    }
    if vertex_end.checked_add(face_len) != Some(expected) {
        return bad();
    }
    let mut idx = vec![Vec::new(); 16];
    for j in 0..16 {
        if ns[j] > 0 {
            idx[j] = load_column(r, ns[j], h.index_w, false)?
        }
    }
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(hd);
    for i in 0..h.nv {
        for (a, f) in cols.iter().zip(&h.fields) {
            append_word(&mut out, a[i], f.w, h.be)
        }
    }
    let mut ix = [0usize; 16];
    for &n in counts {
        out.push(n);
        let root = idx[0][ix[0]];
        for j in 0..n as usize {
            let mut x = idx[j][ix[j]];
            ix[j] += 1;
            if j != 0 {
                x = x.wrapping_add(root) & mask(h.index_w)
            }
            append_word(&mut out, x, h.index_w, h.be)
        }
    }
    Ok(out)
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spec {
    kind: u8,
    nl: u8,
    prec: Vec<u8>,
    sep: Vec<u8>,
}
fn prefix(k: u8) -> Option<&'static [u8]> {
    match k {
        1 => Some(b"v"),
        2 => Some(b"f"),
        3 => Some(b"vn"),
        4 => Some(b"vt"),
        _ => None,
    }
}
fn parse_num(b: &[u8]) -> Option<(u32, u8)> {
    let mut p = 0;
    let neg = b.first() == Some(&b'-');
    if neg {
        p = 1
    }
    if p == b.len() {
        return None;
    }
    let first = b[p];
    if !first.is_ascii_digit() {
        return None;
    }
    let mut a = 0i64;
    let mut nn = 0usize;
    while p < b.len() && b[p].is_ascii_digit() {
        a = a.checked_mul(10)?.checked_add((b[p] - b'0') as i64)?;
        p += 1;
        nn += 1;
    }
    if nn > 1 && first == b'0' {
        return None;
    }
    let mut prec = 0u8;
    if p < b.len() && b[p] == b'.' {
        p += 1;
        while p < b.len() && b[p].is_ascii_digit() {
            a = a.checked_mul(10)?.checked_add((b[p] - b'0') as i64)?;
            p += 1;
            prec += 1;
            if prec > 9 {
                return None;
            }
        }
        if prec == 0 {
            return None;
        }
    }
    if p != b.len() || neg && a == 0 {
        return None;
    }
    if neg {
        a = -a
    }
    Some((i32::try_from(a).ok()? as u32, prec))
}
fn obj_line(b: &[u8]) -> Option<(Spec, Vec<u32>)> {
    let (b, nl) = if b.ends_with(b"\r\n") {
        (&b[..b.len() - 2], 2)
    } else if b.ends_with(b"\n") {
        (&b[..b.len() - 1], 1)
    } else {
        (b, 0)
    };
    let i = b.iter().position(|&x| x == b' ')?;
    let kind = match &b[..i] {
        b"v" => 1,
        b"f" => 2,
        b"vn" => 3,
        b"vt" => 4,
        _ => return None,
    };
    let mut p = i;
    let mut out = Vec::new();
    let mut prec = Vec::new();
    let mut sep = Vec::new();
    while p < b.len() {
        let s = b[p];
        let k = if s == b' ' {
            p += 1;
            0
        } else if s == b'/' && kind == 2 {
            p += 1;
            if b.get(p) == Some(&b'/') {
                p += 1;
                2
            } else {
                1
            }
        } else {
            return None;
        };
        let start = p;
        while p < b.len() && b[p] != b' ' && b[p] != b'/' {
            p += 1
        }
        let (x, pr) = parse_num(&b[start..p])?;
        if kind == 2 && pr != 0 {
            return None;
        }
        out.push(x);
        prec.push(pr);
        sep.push(k);
        if out.len() > MAX_COL {
            return None;
        }
    }
    if out.len() < 2 || sep.first() != Some(&0) || kind != 2 && sep.iter().any(|&x| x != 0) {
        return None;
    }
    Some((
        Spec {
            kind,
            nl,
            prec,
            sep,
        },
        out,
    ))
}
fn line_end(d: &[u8], p: usize) -> usize {
    d[p..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(d.len(), |n| p + n + 1)
}
fn obj_enc(d: &[u8]) -> Option<Vec<u8>> {
    let mut o = b"MSH1\x02".to_vec();
    let mut p = 0usize;
    let mut raw = 0usize;
    let mut converted = 0usize;
    while p < d.len() {
        let next = line_end(d, p);
        let Some((spec, vals)) = obj_line(&d[p..next]) else {
            p = next;
            continue;
        };
        let mut columns: Vec<Vec<u32>> = vals.into_iter().map(|v| vec![v]).collect();
        let mut q = next;
        while q < d.len() {
            let e = line_end(d, q);
            let Some((sp, a)) = obj_line(&d[q..e]) else {
                break;
            };
            if sp != spec {
                break;
            }
            for (v, x) in columns.iter_mut().zip(a) {
                v.push(x)
            }
            q = e;
        }
        let n = columns[0].len();
        if n < 16 {
            p = q;
            continue;
        }
        if raw < p {
            o.push(0);
            put(&mut o, p - raw);
            o.extend_from_slice(&d[raw..p])
        }
        o.push(1);
        o.push(spec.kind);
        o.push(spec.nl);
        o.push(spec.prec.len() as u8);
        put(&mut o, n);
        o.extend_from_slice(&spec.prec);
        o.extend_from_slice(&spec.sep);
        let rel = spec.kind == 2 && spec.sep.iter().all(|&s| s == 0);
        if rel {
            let (first, rest) = columns.split_at_mut(1);
            for v in rest {
                for (x, &r) in v.iter_mut().zip(&first[0]) {
                    *x = x.wrapping_sub(r)
                }
            }
        }
        let lag = if spec.kind == 2 {
            0
        } else {
            grid_lag(&columns)
        };
        for a in &columns {
            emit_column(&mut o, a, 4, false, lag)
        }
        converted += q - p;
        raw = q;
        p = q;
    }
    if raw < d.len() {
        o.push(0);
        put(&mut o, d.len() - raw);
        o.extend_from_slice(&d[raw..])
    }
    if converted < 256 || o.len() > d.len() + 4096 {
        return None;
    }
    Some(o)
}
fn append_decimal(o: &mut Vec<u8>, v: u32, prec: u8) {
    let x = v as i32 as i64;
    let a = x.unsigned_abs();
    if x < 0 {
        o.push(b'-')
    }
    if prec == 0 {
        o.extend_from_slice(a.to_string().as_bytes());
        return;
    }
    let scale = 10u64.pow(prec as u32);
    o.extend_from_slice((a / scale).to_string().as_bytes());
    o.push(b'.');
    // Fixed decimal digits; no lossy float conversion.
    let mut buf = [b'0'; 9];
    let mut rem = a % scale;
    for i in (0..prec as usize).rev() {
        buf[i] = b'0' + (rem % 10) as u8;
        rem /= 10
    }
    o.extend_from_slice(&buf[..prec as usize]);
}
fn obj_dec(r: &mut Reader<'_>, expected: usize) -> R<Vec<u8>> {
    let mut o = Vec::with_capacity(expected);
    while r.p < r.d.len() {
        match r.b()? {
            0 => {
                let n = r.n()?;
                if n == 0 || n > expected.saturating_sub(o.len()) {
                    return bad();
                }
                o.extend_from_slice(r.take(n)?)
            }
            1 => {
                let kind = r.b()?;
                let pre = prefix(kind).ok_or("mesh obj prefix")?;
                let nl = r.b()?;
                if nl > 2 {
                    return bad();
                }
                let c = r.b()? as usize;
                let n = r.n()?;
                if c < 2
                    || c > MAX_COL
                    || n < 16
                    || n.checked_mul(c).ok_or("mesh obj size")? > expected
                    || n.checked_mul(c * 2 + pre.len() + nl as usize)
                        .ok_or("mesh obj size")?
                        > expected.saturating_sub(o.len())
                {
                    return bad();
                }
                let prec = r.take(c)?;
                let sep = r.take(c)?;
                if prec.iter().any(|&x| x > 9)
                    || sep[0] != 0
                    || sep.iter().any(|&x| x > 2)
                    || kind == 2 && prec.iter().any(|&x| x != 0)
                    || kind != 2 && sep.iter().any(|&x| x != 0)
                {
                    return bad();
                }
                let mut cols = Vec::with_capacity(c);
                for _ in 0..c {
                    cols.push(load_column(r, n, 4, false)?)
                }
                let rel = kind == 2 && sep.iter().all(|&s| s == 0);
                for i in 0..n {
                    o.extend_from_slice(pre);
                    for j in 0..c {
                        match sep[j] {
                            0 => o.push(b' '),
                            1 => o.push(b'/'),
                            2 => o.extend_from_slice(b"//"),
                            _ => return bad(),
                        };
                        let mut v = cols[j][i];
                        if rel && j > 0 {
                            v = v.wrapping_add(cols[0][i])
                        }
                        append_decimal(&mut o, v, prec[j]);
                    }
                    if nl == 1 {
                        o.push(b'\n')
                    } else if nl == 2 {
                        o.extend_from_slice(b"\r\n")
                    }
                    if o.len() > expected {
                        return bad();
                    }
                }
            }
            _ => return bad(),
        }
    }
    Ok(o)
}
pub fn encode(src: &[u8], extension: &str) -> Option<Vec<u8>> {
    if src.len() < 256 || src.len() > CAP {
        return None;
    }
    let ext = extension.trim_start_matches('.');
    let p = if ext.eq_ignore_ascii_case("ply") {
        ply_enc(src)?
    } else if ext.eq_ignore_ascii_case("obj") {
        obj_enc(src)?
    } else {
        return None;
    };
    if p.len() > CAP + 65536 {
        return None;
    }
    Some(p)
}
pub fn decode(transformed: &[u8], expected: usize) -> R<Vec<u8>> {
    if expected > CAP
        || expected < 256
        || transformed.len() > CAP + 65536
        || !transformed.starts_with(b"MSH1")
    {
        return bad();
    }
    let mut r = Reader {
        d: transformed,
        p: 4,
    };
    let v = match r.b()? {
        1 => ply_dec(&mut r, expected)?,
        2 => obj_dec(&mut r, expected)?,
        _ => return bad(),
    };
    if r.p != transformed.len() || v.len() != expected {
        return bad();
    }
    Ok(v)
}
