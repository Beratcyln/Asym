//! Lossless delimited-table column/key transform. Std only; no codec.
#[path = "fontlane.rs"]
pub(crate) mod fontlane;
use std::collections::HashMap;
const CAP: usize = 16 << 20;
const ROW_CAP: usize = 500_000;
const CELL_CAP: usize = 3_000_000;
const COL_CAP: usize = 32;
const MIN_ROWS: usize = 64;
fn put(o: &mut Vec<u8>, x: usize) {
    o.extend_from_slice(&(x as u32).to_le_bytes());
}
fn var(o: &mut Vec<u8>, mut x: u64) {
    while x >= 128 {
        o.push((x as u8) | 128);
        x >>= 7;
    }
    o.push(x as u8);
}
fn blob(o: &mut Vec<u8>, x: &[u8]) {
    put(o, x.len());
    o.extend_from_slice(x);
}
struct R<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let e = self.p.checked_add(n)?;
        let x = self.b.get(self.p..e)?;
        self.p = e;
        Some(x)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }
    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()?;
        self.take(n)
    }
    fn var(&mut self) -> Option<u64> {
        let mut x = 0u64;
        for i in 0..10 {
            let q = self.byte()?;
            if i == 9 && q > 1 {
                return None;
            }
            x |= ((q & 127) as u64) << (7 * i);
            if q < 128 {
                return if i > 0 && q == 0 { None } else { Some(x) };
            }
        }
        None
    }
    fn end(&self) -> bool {
        self.p == self.b.len()
    }
}
fn number(s: &[u8]) -> Option<i64> {
    if s.is_empty() || s.len() > 18 {
        return None;
    }
    let neg = s[0] == b'-';
    let t = if neg { &s[1..] } else { s };
    if t.is_empty() || t[0] == b'0' && (t.len() > 1 || neg) || t.iter().any(|b| !b.is_ascii_digit())
    {
        return None;
    }
    let mut v = 0i64;
    for &b in t {
        v = v * 10 + (b - b'0') as i64;
    }
    Some(if neg { -v } else { v })
}
fn zz(v: i64) -> u64 {
    ((v as u64) << 1) ^ ((v >> 63) as u64)
}
fn unzz(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}
fn width(n: usize) -> usize {
    if n <= 256 {
        1
    } else if n <= 65536 {
        2
    } else {
        4
    }
}
fn ids_buf(ids: &[usize], n: usize) -> Vec<u8> {
    let w = width(n);
    let mut v = Vec::with_capacity(ids.len() * w);
    for &x in ids {
        v.extend_from_slice(&(x as u32).to_le_bytes()[..w]);
    }
    v
}
fn read_ids(r: &mut R, n: usize, rows: usize) -> Option<Vec<usize>> {
    if n == 0 || n > rows {
        return None;
    }
    let w = width(n);
    let bytes = r.take(rows.checked_mul(w)?)?;
    let mut ids = Vec::with_capacity(rows);
    for q in bytes.chunks_exact(w) {
        let mut b = [0u8; 4];
        b[..w].copy_from_slice(q);
        let x = u32::from_le_bytes(b) as usize;
        if x >= n {
            return None;
        }
        ids.push(x)
    }
    Some(ids)
}
fn cost(v: &[u8]) -> f64 {
    if v.is_empty() {
        return 0.;
    }
    let mut h = [0u32; 256];
    for &b in v {
        h[b as usize] += 1;
    }
    let n = v.len() as f64;
    let e = h
        .iter()
        .filter(|&&x| x != 0)
        .map(|&x| {
            let f = x as f64;
            f * (n / f).log2() / 8.
        })
        .sum::<f64>();
    e + 0.10 * n + 8.0
}
fn rawcol(c: &[&[u8]]) -> Vec<u8> {
    let mut o = Vec::new();
    for &x in c {
        o.extend_from_slice(x);
        o.push(b'\n');
    }
    o
}
fn dictcol(c: &[&[u8]]) -> Vec<u8> {
    let mut map: HashMap<&[u8], usize> = HashMap::new();
    let mut vals = Vec::new();
    let mut ids = Vec::with_capacity(c.len());
    for &x in c {
        let id = *map.entry(x).or_insert_with(|| {
            let n = vals.len();
            vals.push(x);
            n
        });
        ids.push(id);
    }
    let mut o = Vec::new();
    put(&mut o, vals.len());
    for x in &vals {
        o.extend_from_slice(x);
        o.push(b'\n');
    }
    o.extend_from_slice(&ids_buf(&ids, vals.len()));
    o
}
fn delta(c: &[&[u8]], ids: Option<(&[usize], usize)>) -> Option<Vec<u8>> {
    let mut last = vec![0i64; ids.map_or(1, |x| x.1)];
    let mut o = Vec::new();
    let mut numeric = 0;
    for (j, x) in c.iter().enumerate() {
        let id = ids.map_or(0, |s| s.0[j]);
        if let Some(v) = number(x) {
            let d = v.checked_sub(last[id])?;
            last[id] = v;
            var(&mut o, zz(d).checked_add(1)?);
            numeric += 1;
        } else {
            var(&mut o, 0);
            var(&mut o, x.len() as u64);
            o.extend_from_slice(x);
        }
    }
    if numeric * 2 < c.len() {
        None
    } else {
        Some(o)
    }
}
fn key(cols: &[Vec<&[u8]>], ks: &[usize], rows: usize, sep: u8) -> (Vec<u8>, Vec<usize>, usize) {
    let mut map: HashMap<Vec<&[u8]>, usize> = HashMap::new();
    let mut vals = Vec::new();
    let mut ids = Vec::with_capacity(rows);
    for j in 0..rows {
        let x: Vec<_> = ks.iter().map(|&k| cols[k][j]).collect();
        let id = if let Some(&i) = map.get(&x) {
            i
        } else {
            let i = vals.len();
            vals.push(x.clone());
            map.insert(x, i);
            i
        };
        ids.push(id);
    }
    let mut o = Vec::new();
    put(&mut o, vals.len());
    for x in &vals {
        for (i, c) in x.iter().enumerate() {
            if i != 0 {
                o.push(sep);
            }
            o.extend_from_slice(c);
        }
        o.push(b'\n');
    }
    o.extend_from_slice(&ids_buf(&ids, vals.len()));
    (o, ids, vals.len())
}
fn choices(c: &[&[u8]], ids: Option<(&[usize], usize)>) -> (u8, Vec<u8>, f64) {
    let raw = rawcol(c);
    let mut best = (0, cost(&raw), raw);
    let d = dictcol(c);
    let dc = cost(&d);
    if dc < best.1 {
        best = (1, dc, d)
    }
    if let Some(d) = delta(c, None) {
        let dc = cost(&d);
        if dc < best.1 {
            best = (2, dc, d)
        }
    }
    if ids.is_some() {
        if let Some(d) = delta(c, ids) {
            let dc = cost(&d);
            if dc < best.1 {
                best = (3, dc, d)
            }
        }
    }
    (best.0, best.2, best.1)
}
fn pick_key(cols: &[Vec<&[u8]>], sep: u8) -> Vec<usize> {
    let rows = cols[0].len().min(32768);
    let mut candidates = Vec::new();
    let samples: Vec<_> = cols.iter().map(|c| c[..rows].to_vec()).collect();
    let base: Vec<_> = samples.iter().map(|c| choices(c, None).2).collect();
    let sum: f64 = base.iter().sum();
    // A repeated key must have non-adjacent reuse and many distinct records.
    // Choose at most 8 columns by repeated-cardinality score, not schema.
    let mut eligible = Vec::new();
    for (k, _c) in samples.iter().enumerate() {
        let (_, ids, n) = key(&samples, &[k], rows, sep);
        let revisits = ids.windows(2).filter(|x| x[0] != x[1]).count();
        if n >= 4 && n * 5 < rows * 4 && revisits > n {
            eligible.push((k, n));
        }
    }
    eligible.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    eligible.truncate(8);
    for &(a, _) in &eligible {
        candidates.push(vec![a]);
    }
    for i in 0..eligible.len() {
        for j in i + 1..eligible.len() {
            let mut v = vec![eligible[i].0, eligible[j].0];
            v.sort_unstable();
            candidates.push(v);
        }
    }
    // Triples of the six most repeated high-cardinality identity candidates.
    for i in 0..eligible.len().min(6) {
        for j in i + 1..eligible.len().min(6) {
            for k in j + 1..eligible.len().min(6) {
                let mut v = vec![eligible[i].0, eligible[j].0, eligible[k].0];
                v.sort_unstable();
                candidates.push(v);
            }
        }
    }
    let mut best = (sum, Vec::new());
    for ks in candidates {
        let (buf, ids, n) = key(&samples, &ks, rows, sep);
        if n * 5 >= rows * 4 {
            continue;
        }
        let mut c = cost(&buf) + ks.len() as f64 * 4.;
        for k in 0..samples.len() {
            if !ks.contains(&k) {
                c += choices(&samples[k], Some((&ids, n))).2;
            }
        }
        if c < best.0 * 0.995 {
            best = (c, ks);
        }
    }
    best.1
}
fn parse(input: &[u8]) -> Option<(u8, Vec<Vec<&[u8]>>, Vec<u8>, &[u8], &[u8])> {
    if input.len() < 1024
        || input.len() > CAP
        || input
            .iter()
            .any(|&b| b == 0 || b == b'"' || (b < 32 && b != b'\n' && b != b'\r' && b != b'\t'))
    {
        return None;
    }
    let first = input.iter().position(|&b| b == b'\n')? + 1;
    let last = input.iter().rposition(|&b| b == b'\n')? + 1;
    if first == last {
        return None;
    }
    let rowslice = &input[first..last - 1];
    let mut best = (0, 0, 0u8);
    for sep in [b',', b'\t', b'|', b';'] {
        let mut hist = [0usize; COL_CAP + 1];
        for row in rowslice.split(|&b| b == b'\n').take(128) {
            let n = 1 + row.iter().filter(|&&b| b == sep).count();
            if n >= 2 && n <= COL_CAP {
                hist[n] += 1;
            }
        }
        for (n, &f) in hist.iter().enumerate().skip(2) {
            if f > best.0 {
                best = (f, n, sep)
            }
        }
    }
    let (_, n, sep) = best;
    if n < 2 {
        return None;
    }
    let mut cols: Vec<Vec<&[u8]>> = (0..n).map(|_| Vec::new()).collect();
    let mut cr = Vec::new();
    // Preserve first complete line and incomplete final line verbatim.
    for row in rowslice.split(|&b| b == b'\n') {
        let has_cr = row.ends_with(b"\r");
        let row = if has_cr { &row[..row.len() - 1] } else { row };
        if row.contains(&b'\r') {
            return None;
        }
        let mut k = 0;
        for x in row.split(|&b| b == sep) {
            if k >= n {
                return None;
            }
            cols[k].push(x);
            k += 1;
        }
        if k != n {
            return None;
        }
        cr.push(has_cr as u8);
        if cr.len() > ROW_CAP || cr.len() * n > CELL_CAP {
            return None;
        }
    }
    if cr.len() < MIN_ROWS {
        return None;
    }
    Some((sep, cols, cr, &input[..first], &input[last..]))
}
pub fn forward(input: &[u8]) -> Option<Vec<u8>> {
    if input.starts_with(b"\0\x01\0\0") || input.starts_with(b"OTTO") || input.starts_with(b"true")
    {
        if let Some(v) = fontlane::forward(input) {
            return Some(v);
        }
    }
    let (sep, cols, cr, prefix, tail) = parse(input)?;
    let n = cols.len();
    let rows = cr.len();
    let mut ks = pick_key(&cols, sep);
    if !ks.is_empty() && ks.len() < 3 {
        let (old, _, count) = key(&cols, &ks, rows, sep);
        let mut extra = None;
        let mut gain = 0.0;
        for k in 0..n {
            if ks.contains(&k) {
                continue;
            }
            let mut trial = ks.clone();
            trial.push(k);
            trial.sort_unstable();
            let (buf, _, nc) = key(&cols, &trial, rows, sep);
            if nc <= count + count / 20 && width(nc) == width(count) {
                let g = cost(&old) + cost(&dictcol(&cols[k])) - cost(&buf);
                if g > gain {
                    gain = g;
                    extra = Some(k);
                }
            }
        }
        if let Some(k) = extra {
            ks.push(k);
            ks.sort_unstable();
        }
    }
    let mut out = b"TBC1".to_vec();
    out.push(sep);
    out.push(n as u8);
    out.push(ks.len() as u8);
    let cm = if cr.iter().all(|&x| x == 0) {
        0
    } else if cr.iter().all(|&x| x == 1) {
        1
    } else {
        2
    };
    out.push(cm);
    put(&mut out, rows);
    blob(&mut out, prefix);
    blob(&mut out, tail);
    if cm == 2 {
        let mut b = vec![0u8; (rows + 7) / 8];
        for (i, &x) in cr.iter().enumerate() {
            b[i / 8] |= x << (i & 7);
        }
        out.extend_from_slice(&b);
    }
    for &k in &ks {
        out.push(k as u8);
    }
    let (keys, ids, kn) = if ks.is_empty() {
        (Vec::new(), Vec::new(), 0)
    } else {
        key(&cols, &ks, rows, sep)
    };
    if !ks.is_empty() {
        blob(&mut out, &keys);
    }
    for k in 0..n {
        if ks.contains(&k) {
            continue;
        }
        let sample = &cols[k][..rows.min(8192)];
        let ids_sample = if ks.is_empty() {
            None
        } else {
            Some((&ids[..sample.len()], kn))
        };
        // choose mode by whole actual stream if small; otherwise sample (full key IDs may
        // have new cardinality; no decoder dependence on prediction selection).
        let mode = choices(sample, ids_sample).0;
        let data = match mode {
            1 => dictcol(&cols[k]),
            2 => delta(&cols[k], None).unwrap_or_else(|| rawcol(&cols[k])),
            3 => delta(&cols[k], Some((&ids, kn))).unwrap_or_else(|| rawcol(&cols[k])),
            _ => rawcol(&cols[k]),
        };
        // delta may be nonnumeric outside sample; encode exact raw fallback.
        let (mode, data) = if mode >= 2 {
            if let Some(d) = delta(&cols[k], if mode == 3 { Some((&ids, kn)) } else { None }) {
                (mode, d)
            } else {
                (0, rawcol(&cols[k]))
            }
        } else {
            (mode, data)
        };
        out.push(mode);
        blob(&mut out, &data);
        if out.len() > CAP {
            return None;
        }
    }
    if out.len() > CAP {
        return None;
    }
    Some(out)
}
#[derive(Default)]
struct Col {
    data: Vec<u8>,
    off: Vec<(u32, u32)>,
}
impl Col {
    fn add(&mut self, x: &[u8], budget: &mut usize) -> Option<(u32, u32)> {
        *budget = budget.checked_sub(x.len())?;
        let a = self.data.len() as u32;
        self.data.extend_from_slice(x);
        Some((a, self.data.len() as u32))
    }
    fn row(&self, i: usize) -> Option<&[u8]> {
        let (a, b) = *self.off.get(i)?;
        self.data.get(a as usize..b as usize)
    }
}
fn line<'a>(r: &mut R<'a>) -> Option<&'a [u8]> {
    let n = r.b.get(r.p..)?.iter().position(|&x| x == b'\n')?;
    let x = r.take(n)?;
    r.take(1)?;
    Some(x)
}
pub fn inverse(input: &[u8], expected: usize) -> Option<Vec<u8>> {
    if input.starts_with(b"FNT1") {
        return fontlane::inverse(input, expected);
    }
    if input.len() > CAP || expected > CAP {
        return None;
    }
    let mut r = R { b: input, p: 0 };
    if r.take(4)? != b"TBC1" {
        return None;
    }
    let sep = r.byte()?;
    if ![b',', b'\t', b'|', b';'].contains(&sep) {
        return None;
    }
    let n = r.byte()? as usize;
    let nk = r.byte()? as usize;
    let cm = r.byte()?;
    let rows = r.u32()?;
    if n < 2
        || n > COL_CAP
        || nk > 3
        || nk > n
        || cm > 2
        || rows < MIN_ROWS
        || rows > ROW_CAP
        || rows.checked_mul(n)? > CELL_CAP
    {
        return None;
    }
    let prefix = r.blob()?;
    let tail = r.blob()?;
    let mut budget = expected
        .checked_sub(prefix.len())?
        .checked_sub(tail.len())?;
    let cr = if cm == 2 {
        r.take((rows + 7) / 8)?
    } else {
        &[]
    };
    if cm == 2 && rows % 8 != 0 && cr.last()? >> (rows % 8) != 0 {
        return None;
    }
    let mut ks = Vec::new();
    for _ in 0..nk {
        let k = r.byte()? as usize;
        if k >= n || ks.contains(&k) {
            return None;
        }
        ks.push(k);
    }
    let mut cols: Vec<Col> = (0..n).map(|_| Col::default()).collect();
    let mut ids = Vec::new();
    let mut kn = 0;
    if nk > 0 {
        let mut q = R { b: r.blob()?, p: 0 };
        kn = q.u32()?;
        if kn == 0 || kn > rows {
            return None;
        }
        let mut entries: Vec<Vec<(u32, u32)>> = (0..nk).map(|_| Vec::with_capacity(kn)).collect();
        for _ in 0..kn {
            let x = line(&mut q)?;
            let mut j = 0;
            for f in x.split(|&b| b == sep) {
                if j >= nk {
                    return None;
                }
                entries[j].push(cols[ks[j]].add(f, &mut budget)?);
                j += 1;
            }
            if j != nk {
                return None;
            }
        }
        ids = read_ids(&mut q, kn, rows)?;
        if !q.end() {
            return None;
        }
        for j in 0..nk {
            cols[ks[j]].off = ids.iter().map(|&i| entries[j][i]).collect();
        }
    }
    for k in 0..n {
        if ks.contains(&k) {
            continue;
        }
        let mode = r.byte()?;
        let mut q = R { b: r.blob()?, p: 0 };
        let c = &mut cols[k];
        match mode {
            0 => {
                for _ in 0..rows {
                    let x = line(&mut q)?;
                    let p = c.add(x, &mut budget)?;
                    c.off.push(p);
                }
            }
            1 => {
                let count = q.u32()?;
                if count == 0 || count > rows {
                    return None;
                }
                let mut vals = Vec::with_capacity(count);
                for _ in 0..count {
                    let x = line(&mut q)?;
                    vals.push(c.add(x, &mut budget)?);
                }
                let idx = read_ids(&mut q, count, rows)?;
                c.off = idx.iter().map(|&i| vals[i]).collect();
            }
            2 | 3 => {
                if mode == 3 && nk == 0 {
                    return None;
                }
                let mut last = vec![0i64; if mode == 3 { kn } else { 1 }];
                for j in 0..rows {
                    let z = q.var()?;
                    let id = if mode == 3 { ids[j] } else { 0 };
                    let p = if z == 0 {
                        let len = usize::try_from(q.var()?).ok()?;
                        let x = q.take(len)?;
                        c.add(x, &mut budget)?
                    } else {
                        let v = last[id].checked_add(unzz(z - 1))?;
                        let s = v.to_string();
                        if number(s.as_bytes()) != Some(v) {
                            return None;
                        }
                        last[id] = v;
                        c.add(s.as_bytes(), &mut budget)?
                    };
                    c.off.push(p);
                }
            }
            _ => return None,
        };
        if !q.end() {
            return None;
        }
    }
    if !r.end() {
        return None;
    }
    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(prefix);
    for j in 0..rows {
        for k in 0..n {
            let x = cols[k].row(j)?;
            if x.contains(&sep) || x.contains(&b'\r') || x.contains(&b'\n') {
                return None;
            }
            let extra = if k + 1 < n { 1 } else { 0 };
            if x.len().checked_add(extra)? > expected.checked_sub(out.len())? {
                return None;
            }
            out.extend_from_slice(x);
            if extra != 0 {
                out.push(sep);
            }
        }
        let has_cr = cm == 1 || cm == 2 && (cr[j / 8] >> (j & 7)) & 1 != 0;
        if expected.checked_sub(out.len())? < 1 + has_cr as usize {
            return None;
        }
        if has_cr {
            out.push(b'\r');
        }
        out.push(b'\n');
    }
    if tail.len() != expected.checked_sub(out.len())? {
        return None;
    }
    out.extend_from_slice(tail);
    Some(out)
}
