// PDF1: reversible PDF FlateDecode stream token normalization.
// Strict lexical dictionary and stream geometry, unique simple indirect
// lengths only; entire file and original stream bits are restored exactly.
use crate::{image, png, ultra};
use std::collections::{BTreeMap, BTreeSet};
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const SUM: usize = 64 << 20;
const N: usize = 9;
const HDR: usize = 16 + 9 * N;
fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn put(d: &mut [u8], p: usize, n: usize) {
    d[p..p + 4].copy_from_slice(&(n as u32).to_le_bytes())
}
fn var(d: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        d.push((n as u8) | 128);
        n >>= 7
    }
    d.push(n as u8)
}
fn take<'a>(d: &'a [u8], p: &mut usize, n: usize) -> Option<&'a [u8]> {
    let e = p.checked_add(n)?;
    let q = d.get(*p..e)?;
    *p = e;
    Some(q)
}
fn rv(d: &[u8], p: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    for i in 0..5 {
        let b = take(d, p, 1)?[0];
        if i == 4 && b > 15 {
            return None;
        }
        n |= ((b & 127) as usize) << (7 * i);
        if b < 128 {
            return Some(n);
        }
    }
    None
}
#[inline]
fn ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
#[inline]
fn delim(b: u8) -> bool {
    ws(b)
        || matches!(
            b,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}
fn integer(t: &[u8]) -> Option<usize> {
    if t.is_empty() || t.len() > 10 || !t.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut v = 0usize;
    for &b in t {
        v = v.checked_mul(10)?.checked_add((b - b'0') as usize)?
    }
    Some(v)
}
#[derive(Clone, Copy)]
struct Tok<'a> {
    s: &'a [u8],
    start: usize,
}
struct Scan<'a> {
    d: &'a [u8],
    p: usize,
    bad: bool,
}
impl<'a> Scan<'a> {
    fn new(d: &'a [u8], p: usize) -> Self {
        Self { d, p, bad: false }
    }
    fn next(&mut self) -> Option<Tok<'a>> {
        let d = self.d;
        loop {
            let b = *d.get(self.p)?;
            if ws(b) {
                self.p += 1;
                continue;
            }
            if b == b'%' {
                while self.p < d.len() && !matches!(d[self.p], b'\r' | b'\n') {
                    self.p += 1
                }
                continue;
            }
            break;
        }
        let start = self.p;
        let b = d[self.p];
        self.p += 1;
        self.bad = true;
        match b {
            b'(' => {
                let mut depth = 1usize;
                while depth > 0 {
                    let q = *d.get(self.p)?;
                    self.p += 1;
                    match q {
                        b'\\' => {
                            self.p = self.p.checked_add(1)?;
                            if self.p > d.len() {
                                return None;
                            }
                        }
                        b'(' => {
                            depth += 1;
                            if depth > 128 {
                                return None;
                            }
                        }
                        b')' => depth -= 1,
                        _ => {}
                    }
                }
            }
            b'<' => {
                if d.get(self.p) == Some(&b'<') {
                    self.p += 1
                } else {
                    loop {
                        let x = *d.get(self.p)?;
                        self.p += 1;
                        if x == b'>' {
                            break;
                        }
                        if !ws(x) && !x.is_ascii_hexdigit() {
                            return None;
                        }
                    }
                }
            }
            b'>' => {
                if d.get(self.p) == Some(&b'>') {
                    self.p += 1
                } else {
                    return None;
                }
            }
            b'/' => {
                while self.p < d.len() && !delim(d[self.p]) {
                    self.p += 1
                }
            }
            b'[' | b']' | b'{' | b'}' | b')' => {}
            _ => {
                while self.p < d.len() && !delim(d[self.p]) {
                    self.p += 1
                }
            }
        }
        self.bad = false;
        Some(Tok {
            s: &d[start..self.p],
            start,
        })
    }
}
fn name_is(x: &[u8], name: &[u8]) -> bool {
    if x == name {
        return true;
    }
    if !x.starts_with(b"/") || !x.contains(&b'#') {
        return false;
    }
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let (mut p, mut q) = (0usize, 0usize);
    while p < x.len() {
        let b = if x[p] == b'#' {
            let Some(a) = x.get(p + 1).and_then(|&b| hex(b)) else {
                return false;
            };
            let Some(b) = x.get(p + 2).and_then(|&b| hex(b)) else {
                return false;
            };
            p += 3;
            a * 16 + b
        } else {
            let b = x[p];
            p += 1;
            b
        };
        if name.get(q) != Some(&b) {
            return false;
        }
        q += 1;
    }
    q == name.len()
}
#[derive(Clone, Copy)]
enum Val<'a> {
    Int(usize),
    Ref(usize, usize),
    Name(&'a [u8]),
    OneName(&'a [u8]),
    Other,
}
fn value<'a>(s: &mut Scan<'a>, t: Tok<'a>, depth: usize) -> Option<Val<'a>> {
    if depth > 64 {
        return None;
    }
    match t.s {
        b"<<" => {
            loop {
                let k = s.next()?;
                if k.s == b">>" {
                    break;
                }
                if !k.s.starts_with(b"/") {
                    return None;
                }
                let t = s.next()?;
                value(s, t, depth + 1)?;
            }
            Some(Val::Other)
        }
        b"[" => {
            let mut n = 0;
            let mut one = None;
            loop {
                let t = s.next()?;
                if t.s == b"]" {
                    break;
                }
                let v = value(s, t, depth + 1)?;
                n += 1;
                if n == 1 {
                    if let Val::Name(x) = v {
                        one = Some(x)
                    }
                }
            }
            if n == 1 && one.is_some() {
                Some(Val::OneName(one?))
            } else {
                Some(Val::Other)
            }
        }
        x if x.starts_with(b"/") => Some(Val::Name(x)),
        x if integer(x).is_some() => {
            let a = integer(x)?;
            let save = s.p;
            if let Some(t2) = s.next() {
                if let Some(b) = integer(t2.s) {
                    if s.next().is_some_and(|t3| t3.s == b"R") {
                        return Some(Val::Ref(a, b));
                    }
                }
            }
            s.p = save;
            Some(Val::Int(a))
        }
        b">>" | b"]" | b"stream" | b"endstream" | b"endobj" => None,
        _ => Some(Val::Other),
    }
}
#[derive(Clone, Copy)]
struct Dict<'a> {
    length: Option<Val<'a>>,
    flate: bool,
}
fn dictionary<'a>(s: &mut Scan<'a>) -> Option<Dict<'a>> {
    let mut length = None;
    let mut filter = None;
    loop {
        let k = s.next()?;
        if k.s == b">>" {
            break;
        }
        if !k.s.starts_with(b"/") {
            return None;
        }
        let t = s.next()?;
        let v = value(s, t, 1)?;
        if name_is(k.s, b"/Length") {
            if length.is_some() {
                return None;
            }
            length = Some(v)
        }
        if name_is(k.s, b"/Filter") {
            if filter.is_some() {
                return None;
            }
            filter = Some(v)
        }
        if name_is(k.s, b"/Encrypt") {
            return None;
        }
    }
    let flate = match filter {
        Some(Val::Name(n) | Val::OneName(n)) => name_is(n, b"/FlateDecode"),
        _ => false,
    };
    Some(Dict { length, flate })
}
type Id = (usize, usize);
type LengthMap = BTreeMap<Id, Option<(usize, usize)>>;
// Candidate length objects must subsequently be seen in the full lexical pass
// outside stream payload; binary false positives and duplicate IDs reject.
fn length_index(d: &[u8]) -> LengthMap {
    let mut map = BTreeMap::new();
    let mut p = 0usize;
    while p < d.len() {
        let start = p;
        while p < d.len() && !matches!(d[p], b'\r' | b'\n') {
            p += 1
        }
        let mut at = start;
        while at < p && matches!(d[at], b' ' | b'\t') {
            at += 1
        }
        if at < p && d[at].is_ascii_digit() {
            let mut s = Scan::new(d, at);
            let parsed = (|| {
                let a = s.next()?;
                if a.start != at {
                    return None;
                }
                let id = integer(a.s)?;
                let g = integer(s.next()?.s)?;
                if s.next()?.s != b"obj" {
                    return None;
                }
                let n = integer(s.next()?.s)?;
                if s.next()?.s != b"endobj" || s.p - at > 128 {
                    return None;
                }
                Some(((id, g), (n, at)))
            })();
            if let Some((id, v)) = parsed {
                if map.insert(id, Some(v)).is_some() {
                    map.insert(id, None);
                }
            }
        }
        while p < d.len() && matches!(d[p], b'\r' | b'\n') {
            p += 1
        }
    }
    map
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}
#[allow(dead_code)]
fn plan(d: &[u8]) -> Option<Vec<Span>> {
    plan_lim(d, CAP, 8192)
}
fn plan_lim(d: &[u8], max_file: usize, max_spans: usize) -> Option<Vec<Span>> {
    if d.len() < 4096
        || d.len() > max_file
        || !d.starts_with(b"%PDF-")
        || !d
            .iter()
            .rev()
            .skip_while(|&&b| ws(b))
            .take(5)
            .copied()
            .eq(b"%%EOF".iter().rev().copied())
    {
        return None;
    }
    // Conservative encrypted-PDF rejection (also safe on rare binary collision).
    if d.windows(8).any(|w| w == b"/Encrypt") {
        return None;
    }
    let idx = length_index(d);
    let mut confirmed = BTreeMap::new();
    let mut used = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut spans = Vec::new();
    let mut s = Scan::new(d, 0);
    while let Some(t) = s.next() {
        if name_is(t.s, b"/Encrypt") || matches!(t.s, b"stream" | b"endstream" | b"endobj") {
            return None;
        }
        let Some(a) = integer(t.s) else { continue };
        let save = s.p;
        let Some(g) = s.next().and_then(|q| integer(q.s)) else {
            s.p = save;
            continue;
        };
        if !s.next().is_some_and(|q| q.s == b"obj") {
            s.p = save;
            continue;
        }
        if a == 0 || a > 0x7fffffff || g > 65535 || !ids.insert((a, g)) || ids.len() > 500000 {
            return None;
        }
        let first = s.next()?;
        let mut dict = None;
        let mut val = None;
        if first.s == b"<<" {
            dict = Some(dictionary(&mut s)?)
        } else {
            val = Some(value(&mut s, first, 0)?)
        }
        let next = s.next()?;
        if next.s == b"endobj" {
            if let Some(Val::Int(n)) = val {
                confirmed.insert((a, g), (n, t.start));
            }
            continue;
        }
        if next.s != b"stream" {
            return None;
        }
        let dct = dict?;
        let len = match dct.length? {
            Val::Int(n) => n,
            Val::Ref(a, g) => {
                let v = idx.get(&(a, g))?.as_ref()?;
                used.insert((a, g));
                v.0
            }
            _ => return None,
        };
        if len > max_file {
            return None;
        }
        let start = match d.get(s.p..s.p + 2) {
            Some(b"\r\n") => s.p + 2,
            _ if matches!(d.get(s.p), Some(b'\n' | b'\r')) => s.p + 1,
            _ => return None,
        };
        let end = start.checked_add(len)?;
        if end > d.len() {
            return None;
        }
        s.p = end;
        let stop = s.next()?;
        if stop.s != b"endstream"
            || !d[end..stop.start].iter().all(|&b| ws(b))
            || s.next()?.s != b"endobj"
        {
            return None;
        }
        if dct.flate && len >= 64 {
            spans.push(Span { start, end })
        }
    }
    for id in used {
        if confirmed.get(&id) != idx.get(&id)?.as_ref() {
            return None;
        }
    }
    // A malformed final lexical token must not be silently accepted. Scan::next
    // leaves its cursor before EOF on unterminated constructs in most cases.
    if s.bad || s.p < d.len() && d[s.p..].iter().any(|&b| !ws(b)) {
        return None;
    }
    if spans.len() > max_spans {
        return None;
    }
    Some(spans)
}
fn tokenize(d: &[u8]) -> Option<[Vec<u8>; N]> {
    tokenize_lim(d, CAP, CAP, SUM, 8192)
}
fn tokenize_lim(
    d: &[u8],
    max_file: usize,
    max_lane: usize,
    max_sum: usize,
    max_spans: usize,
) -> Option<[Vec<u8>; N]> {
    let spans = plan_lim(d, max_file, max_spans)?;
    let mut entries = Vec::new();
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    let mut last = 0usize;
    for span in spans {
        let z = d.get(span.start..span.end)?;
        if z.len() < 7 {
            continue;
        }
        let cmf = z[0];
        let flg = z[1];
        if cmf & 15 != 8
            || cmf >> 4 > 7
            || flg & 32 != 0
            || (cmf as u16 * 256 + flg as u16) % 31 != 0
        {
            continue;
        }
        let Some((t, _)) = png::raw_deflate_tokens(&z[2..z.len() - 4]) else {
            continue;
        };
        if span.start < last {
            return None;
        }
        var(&mut entries, span.start - last);
        var(&mut entries, z.len());
        entries.extend_from_slice(&z[..2]);
        entries.extend_from_slice(&z[z.len() - 4..]);
        entries.extend_from_slice(&t[1][6..8]);
        s[1].extend_from_slice(&d[last..span.start]);
        for i in 2..9 {
            var(&mut entries, t[i].len());
            s[i].extend_from_slice(&t[i]);
        }
        last = span.end;
        s[0].push(1);
        if s.iter().any(|x| x.len() > max_lane) || s.iter().map(Vec::len).sum::<usize>() > max_sum {
            return None;
        }
    }
    if s[0].is_empty() {
        return None;
    }
    let count = s[0].len();
    s[0].clear();
    var(&mut s[0], count);
    s[0].extend_from_slice(&entries);
    s[1].extend_from_slice(&d[last..]);
    if s.iter().any(|x| x.len() > max_lane) || s.iter().map(Vec::len).sum::<usize>() > max_sum {
        return None;
    }
    Some(s)
}
fn untoken(s: &[Vec<u8>; N], expected: usize) -> Option<Vec<u8>> {
    untoken_lim(s, expected, CAP, 8192)
}
fn untoken_lim(
    s: &[Vec<u8>; N],
    expected: usize,
    max_file: usize,
    max_spans: usize,
) -> Option<Vec<u8>> {
    let mut p = [0usize; N];
    let mut out = Vec::with_capacity(expected);
    let n = rv(&s[0], &mut p[0])?;
    if n == 0 || n > max_spans {
        return None;
    }
    let mut spans = Vec::with_capacity(n);
    for _ in 0..n {
        let gap = rv(&s[0], &mut p[0])?;
        let len = rv(&s[0], &mut p[0])?;
        if len < 64 || gap.checked_add(len)? > expected.checked_sub(out.len())? {
            return None;
        }
        out.extend_from_slice(take(&s[1], &mut p[1], gap)?);
        let start = out.len();
        let z = take(&s[0], &mut p[0], 8)?;
        let mut refs: [&[u8]; 9] = [&[]; 9];
        refs[1] = z;
        for i in 2..9 {
            let sz = rv(&s[0], &mut p[0])?;
            refs[i] = take(&s[i], &mut p[i], sz)?;
        }
        let (v, _) = png::raw_deflate_untoken(&refs, len - 6)?;
        if v.len() != len - 6 {
            return None;
        }
        out.extend_from_slice(&z[..2]);
        out.extend_from_slice(&v);
        out.extend_from_slice(&z[2..6]);
        spans.push(Span {
            start,
            end: out.len(),
        });
    }
    if p[0] != s[0].len() || (2..N).any(|i| p[i] != s[i].len()) {
        return None;
    }
    let tail = &s[1][p[1]..];
    if out.len().checked_add(tail.len())? != expected {
        return None;
    }
    out.extend_from_slice(tail);
    let actual = plan_lim(&out, max_file, max_spans)?;
    let mut at = 0usize;
    for span in spans {
        while actual.get(at).is_some_and(|v| v.start < span.start) {
            at += 1
        }
        if actual.get(at) != Some(&span) {
            return None;
        }
        at += 1
    }
    Some(out)
}
pub fn enabled(d: &[u8]) -> bool {
    d.starts_with(b"%PDF-") && std::env::var_os("ASYM_T_PDF").is_some_and(|v| v == "1")
}
pub fn encode(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() < 4096 || d.len() > CAP {
        return None;
    }
    let s = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"PDF1");
    put(&mut out, 4, d.len());
    put(&mut out, 8, image::crc(d) as usize);
    for (i, x) in s.iter().enumerate() {
        let mut best = ultra::encode_mode(x, 2).map(|q| (1u8, q));
        if i >= 3 && x.len() >= 64 {
            if let Some(q) = image::rans_encode(x, i < 7) {
                if best.as_ref().map_or(true, |(_, v)| q.len() < v.len()) {
                    best = Some((2, q))
                }
            }
        }
        let p = 16 + 9 * i;
        put(&mut out, p + 1, x.len());
        let b = if let Some((k, v)) = &best {
            out[p] = *k;
            v
        } else {
            x
        };
        put(&mut out, p + 5, b.len());
        out.extend_from_slice(b);
        if out.len() >= d.len() {
            return None;
        }
    }
    let crc = image::crc(&out[HDR..]);
    put(&mut out, 12, crc as usize);
    Some(out)
}
pub fn decode(d: &[u8], expected: usize) -> R<Vec<u8>> {
    if expected < 4096
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"PDF1")
        || u32le(d, 4) != Some(expected)
        || u32le(d, 12) != Some(image::crc(&d[HDR..]) as usize)
    {
        return Err("PDF1 header/checksum".into());
    }
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    let mut pos = HDR;
    let mut sum = 0usize;
    for i in 0..N {
        let p = 16 + 9 * i;
        let raw = u32le(d, p + 1).ok_or("PDF1 raw")?;
        let z = u32le(d, p + 5).ok_or("PDF1 stored")?;
        sum = sum.checked_add(raw).ok_or("PDF1 total")?;
        if raw > CAP || sum > SUM || z > raw || z > d.len() - pos {
            return Err("PDF1 bounds".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        s[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => image::rans_decode(b, raw)?,
            _ => return Err("PDF1 channel".into()),
        };
    }
    if pos != d.len() {
        return Err("PDF1 tail".into());
    }
    let out = untoken(&s, expected).ok_or("PDF1 reconstruction")?;
    if u32le(d, 8) != Some(image::crc(&out) as usize) {
        return Err("PDF1 content CRC".into());
    }
    Ok(out)
}

// PDG1: share exact token channels across distinct PDF files. Member
// boundaries and uncompressed lane lengths permit exact independent restore;
// unsupported PDF members stay raw in the common byte lane.
pub mod group {
    use super::*;
    use std::{fs::File, io::Read, path::PathBuf};
    type E = (PathBuf, String, u64);
    const MEMBERS: usize = 64;
    const CH: usize = 9;
    const HEAD: usize = 20 + CH * 9;
    fn family(name: &str) -> Option<String> {
        let name = name.rsplit('/').next()?.to_ascii_lowercase();
        let stem = name.strip_suffix(".pdf")?;
        let mut parts = stem.splitn(3, '-');
        let a = parts.next()?;
        let b = parts.next();
        let name = if a == "other"
            && b.is_some_and(|x| !x.is_empty() && x.bytes().all(|v| v.is_ascii_digit()))
        {
            parts.next().unwrap_or(stem)
        } else {
            stem
        };
        let token = name
            .split(|c: char| c == '-' || c == '_' || c.is_ascii_digit())
            .next()?;
        if token.len() >= 4 {
            Some(token.to_owned())
        } else {
            None
        }
    }
    pub fn arrange(entries: &mut Vec<E>, starts: &[usize], cap: usize) -> R<Vec<usize>> {
        if starts.len() != entries.len() {
            return Err("PDF grouping geometry".into());
        }
        let cap = cap.min(8 << 20);
        let mut plans = Vec::<Vec<usize>>::new();
        let mut bins: Vec<(Vec<usize>, usize, usize, Option<String>)> = Vec::new();
        let mut p = 0;
        let related = std::env::var("ASYM_T_PDF_GROUP").ok().as_deref() == Some("related");
        while p < entries.len() {
            let n = starts[p];
            if n == 0 || p + n > entries.len() {
                return Err("PDF group span".into());
            }
            let e = &entries[p];
            let mut magic = [0u8; 5];
            let is_pdf = n == 1
                && e.2 >= 4096
                && e.2 <= cap as u64
                && e.1.to_ascii_lowercase().ends_with(".pdf")
                && File::open(&e.0)
                    .and_then(|mut f| f.read_exact(&mut magic))
                    .is_ok()
                && magic == *b"%PDF-";
            let key = if related {
                family(&e.1)
            } else {
                Some(String::new())
            };
            if is_pdf && key.is_some() {
                let len = e.2 as usize;
                let idx = bins.iter().position(|(ids, bytes, first, k)| {
                    ids.len() < MEMBERS
                        && bytes + len <= cap
                        && *k == key
                        && (!related || len.max(*first) <= 4 * len.min(*first))
                });
                if let Some(i) = idx {
                    bins[i].0.push(p);
                    bins[i].1 += len;
                } else {
                    bins.push((vec![p], len, len, key));
                }
            } else {
                plans.push((p..p + n).collect())
            }
            p += n;
        }
        for (ids, _, _, _) in bins {
            plans.push(ids)
        }
        plans.sort_by_key(|x| x[0]);
        let mut out = Vec::with_capacity(entries.len());
        let mut st = vec![0usize; entries.len()];
        for ids in plans {
            st[out.len()] = ids.len();
            for x in ids {
                out.push(entries[x].clone())
            }
        }
        if out.len() != entries.len() {
            return Err("PDF lost member".into());
        }
        *entries = out;
        Ok(st)
    }
    fn geom(sizes: &[usize], n: usize) -> bool {
        sizes.len() >= 2
            && sizes.len() <= MEMBERS
            && n <= CAP
            && sizes.iter().all(|&n| n >= 4096 && n <= CAP)
            && sizes.iter().try_fold(0usize, |a, &b| a.checked_add(b)) == Some(n)
    }
    pub fn encode(data: &[u8], sizes: &[usize]) -> Option<Vec<u8>> {
        if !geom(sizes, data.len()) {
            return None;
        }
        let mut desc = Vec::with_capacity(sizes.len() * (1 + 4 * CH));
        let mut channels: [Vec<u8>; CH] = std::array::from_fn(|_| Vec::new());
        let mut p = 0usize;
        let mut valid = 0;
        for &n in sizes {
            let d = data.get(p..p + n)?;
            p += n;
            if !d.starts_with(b"%PDF-") {
                return None;
            }
            let tok = tokenize(d);
            let kind = u8::from(tok.is_some());
            desc.push(kind);
            let v = tok.unwrap_or_else(|| {
                std::array::from_fn(|i| if i == 1 { d.to_vec() } else { Vec::new() })
            });
            valid += kind as usize;
            for (i, c) in v.iter().enumerate() {
                desc.extend_from_slice(&(u32::try_from(c.len()).ok()?).to_le_bytes());
                channels[i].extend_from_slice(c);
                if channels[i].len() > CAP {
                    return None;
                }
            }
        }
        if valid == 0 || channels.iter().map(Vec::len).sum::<usize>() > SUM {
            return None;
        }
        let mut out = vec![0u8; HEAD];
        out[..4].copy_from_slice(b"PDG1");
        put(&mut out, 4, data.len());
        put(&mut out, 8, sizes.len());
        put(&mut out, 12, image::crc(data) as usize);
        out.extend_from_slice(&desc);
        for (i, c) in channels.iter().enumerate() {
            let mut best = ultra::encode_mode(c, 2).map(|v| (1u8, v));
            if i >= 3 && c.len() >= 64 {
                if let Some(q) = image::rans_encode(c, i < 7) {
                    if best.as_ref().is_none_or(|(_, v)| q.len() < v.len()) {
                        best = Some((2, q))
                    }
                }
            }
            let h = 20 + 9 * i;
            put(&mut out, h + 1, c.len());
            let b = if let Some((k, v)) = &best {
                out[h] = *k;
                v
            } else {
                c
            };
            put(&mut out, h + 5, b.len());
            out.extend_from_slice(b);
            if out.len() >= data.len() {
                return None;
            }
        }
        let crc = image::crc(&out[HEAD..]);
        put(&mut out, 16, crc as usize);
        Some(out)
    }
    pub fn decode(data: &[u8], sizes: &[usize], n: usize) -> R<Vec<u8>> {
        if !geom(sizes, n)
            || data.len() < HEAD
            || data.len() >= n
            || data.get(..4) != Some(b"PDG1")
            || u32le(data, 4) != Some(n)
            || u32le(data, 8) != Some(sizes.len())
            || u32le(data, 16) != Some(image::crc(&data[HEAD..]) as usize)
        {
            return Err("PDG header/checksum".into());
        }
        let desc_end = HEAD + sizes.len() * (1 + 4 * CH);
        if desc_end > data.len() {
            return Err("PDG description".into());
        }
        let mut lanes: [Vec<u8>; CH] = std::array::from_fn(|_| Vec::new());
        let mut pos = desc_end;
        let mut sum = 0;
        for i in 0..CH {
            let h = 20 + 9 * i;
            let raw = u32le(data, h + 1).ok_or("PDG raw")?;
            let z = u32le(data, h + 5).ok_or("PDG stored")?;
            sum += raw;
            if raw > CAP || sum > SUM || z > raw || z > data.len() - pos {
                return Err("PDG bounds".into());
            }
            let b = &data[pos..pos + z];
            pos += z;
            lanes[i] = match data[h] {
                0 if z == raw => b.to_vec(),
                1 if z < raw => ultra::decode(b, raw)?,
                2 if z < raw => image::rans_decode(b, raw)?,
                _ => return Err("PDG lane".into()),
            };
        }
        if pos != data.len() {
            return Err("PDG trailing".into());
        }
        let mut curs = [0usize; CH];
        let mut out = Vec::with_capacity(n);
        for (j, &len) in sizes.iter().enumerate() {
            let at = HEAD + j * (1 + 4 * CH);
            let kind = data[at];
            if kind > 1 {
                return Err("PDG kind".into());
            }
            let mut s: [Vec<u8>; CH] = std::array::from_fn(|_| Vec::new());
            for i in 0..CH {
                let amount = u32le(data, at + 1 + 4 * i).ok_or("PDG member length")?;
                let end = curs[i].checked_add(amount).ok_or("PDG member overflow")?;
                s[i] = lanes[i]
                    .get(curs[i]..end)
                    .ok_or("PDG member bounds")?
                    .to_vec();
                curs[i] = end;
            }
            let b = if kind == 0 {
                if s[1].len() != len || (0..CH).any(|i| i != 1 && !s[i].is_empty()) {
                    return Err("PDG raw member".into());
                }
                std::mem::take(&mut s[1])
            } else {
                untoken(&s, len).ok_or("PDG untoken")?
            };
            if !b.starts_with(b"%PDF-") || b.len() != len {
                return Err("PDG member geometry".into());
            }
            out.extend(b);
        }
        if out.len() != n
            || (0..CH).any(|i| curs[i] != lanes[i].len())
            || u32le(data, 12) != Some(image::crc(&out) as usize)
        {
            return Err("PDG terminal".into());
        }
        Ok(out)
    }
}

// PDF2: Large-PDF (up to 128 MiB) parallel FlateDecode stream recompressor for mode=17.
// Reuses the exact lossless PDF lexical parser & raw deflate tokenizer with multi-block native29 BWT compression.
pub const MAGIC2: &[u8; 4] = b"PDF2";
const PDF2_MAX_FILE: usize = 128 << 20;
const PDF2_MAX_LANE: usize = 128 << 20;
const PDF2_MAX_SUM: usize = 256 << 20;
const PDF2_MAX_SPANS: usize = 65536;

pub fn pack_pdf2(
    d: &[u8],
    workers: usize,
    lean: &crate::codec::Codec,
    full: &crate::codec::Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 65536 || d.len() > PDF2_MAX_FILE || !d.starts_with(b"%PDF-") {
        return None;
    }
    let s = tokenize_lim(
        d,
        PDF2_MAX_FILE,
        PDF2_MAX_LANE,
        PDF2_MAX_SUM,
        PDF2_MAX_SPANS,
    )?;
    let fast_bwt = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    // Split every lane into <=16 MiB chunks and compress all chunks in parallel!
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new(); // (lane_id, off, len)
    let mut lane_chunks: [usize; N] = [0; N];
    for l in 0..N {
        let len = s[l].len();
        if len == 0 {
            continue;
        }
        let nblk = len.div_ceil(16 << 20);
        lane_chunks[l] = nblk;
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = len - off;
            let left = nblk - bi;
            let chunk = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            jobs.push((l, off, chunk));
            off += chunk;
        }
    }
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| jobs[b].2.cmp(&jobs[a].2));
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(jobs.len().max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jref = &jobs;
            let oref = &order;
            let sref = &s;
            let nref = &next_i;
            let rref = &results;
            hs.push(sc.spawn(move || loop {
                let oi = nref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if oi >= oref.len() {
                    break;
                }
                let ji = oref[oi];
                let (lid, off, len) = jref[ji];
                let slice = &sref[lid][off..off + len];
                let mut best_mode = 0u8;
                let mut best = slice.to_vec();
                let nv_res = if fast_bwt && len >= (1 << 20) {
                    lean.pack_r12(slice)
                } else {
                    lean.pack(full, slice, strong, gate)
                };
                if let Ok(nv) = nv_res {
                    if nv.len() < best.len() {
                        best_mode = 2;
                        best = nv;
                    }
                }
                *rref[ji].lock().unwrap() = Some((best_mode, best));
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });
    let mut out = Vec::with_capacity(d.len() / 2);
    out.extend_from_slice(MAGIC2);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    for l in 0..N {
        out.extend_from_slice(&(s[l].len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&(jobs.len() as u32).to_le_bytes());
    for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
        let (mode, bytes) = results[ji].lock().unwrap().take()?;
        out.push(lid as u8);
        out.extend_from_slice(&(off as u32).to_le_bytes());
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(mode);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_pdf2(
    b: &[u8],
    expected: usize,
    workers: usize,
    lean: &crate::codec::Codec,
) -> R<Vec<u8>> {
    let hdr = 12 + N * 4 + 4;
    if b.len() < hdr || &b[..4] != MAGIC2 || expected < 65536 || expected > PDF2_MAX_FILE {
        return Err("PDF2 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("PDF2 expected len".into());
    }
    let want_crc = u32le(b, 8).ok_or("PDF2 crc")? as u32;
    let mut lane_lens = [0usize; N];
    let mut sum = 0usize;
    for l in 0..N {
        lane_lens[l] = u32le(b, 12 + l * 4).ok_or("PDF2 lane len")?;
        if lane_lens[l] > PDF2_MAX_LANE {
            return Err("PDF2 lane cap".into());
        }
        sum = sum.checked_add(lane_lens[l]).ok_or("PDF2 sum ovf")?;
    }
    if sum > PDF2_MAX_SUM {
        return Err("PDF2 sum cap".into());
    }
    let njobs = u32le(b, 12 + N * 4).ok_or("PDF2 njobs")?;
    if njobs == 0 || njobs > 2048 {
        return Err("PDF2 njobs bounds".into());
    }
    let mut p = hdr;
    let mut parsed: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(njobs);
    let mut cov: [Vec<(usize, usize)>; N] = std::array::from_fn(|_| Vec::new());
    for _ in 0..njobs {
        if p + 14 > b.len() {
            return Err("PDF2 chunk hdr".into());
        }
        let lid = b[p] as usize;
        let off = u32le(b, p + 1).unwrap();
        let rlen = u32le(b, p + 5).unwrap();
        let mode = b[p + 9];
        let clen = u32le(b, p + 10).unwrap();
        p += 14;
        if lid >= N
            || mode > 2
            || p + clen > b.len()
            || off.checked_add(rlen).map_or(true, |e| e > lane_lens[lid])
        {
            return Err("PDF2 chunk bounds".into());
        }
        cov[lid].push((off, off + rlen));
        parsed.push((lid, off, rlen, mode, &b[p..p + clen]));
        p += clen;
    }
    if p != b.len() {
        return Err("PDF2 trailing".into());
    }
    for l in 0..N {
        cov[l].sort_unstable_by_key(|x| x.0);
        let mut cur = 0usize;
        for &(a, e) in &cov[l] {
            if a != cur {
                return Err("PDF2 coverage".into());
            }
            cur = e;
        }
        if cur != lane_lens[l] {
            return Err("PDF2 incomplete".into());
        }
    }
    let mut order: Vec<usize> = (0..njobs).collect();
    order.sort_by(|&a, &b| parsed[b].2.cmp(&parsed[a].2));
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let decs: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..njobs).map(|_| std::sync::Mutex::new(None)).collect();
    let nthreads = workers.max(1).min(njobs.max(1));
    std::thread::scope(|sc| -> R<()> {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let pref = &parsed;
            let oref = &order;
            let nref = &next_i;
            let dref = &decs;
            hs.push(sc.spawn(move || -> R<()> {
                loop {
                    let oi = nref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if oi >= oref.len() {
                        break;
                    }
                    let ji = oref[oi];
                    let (_, _, rlen, mode, comp) = pref[ji];
                    let v = match mode {
                        0 => {
                            if comp.len() != rlen {
                                return Err("PDF2 raw len".into());
                            }
                            comp.to_vec()
                        }
                        2 => lean.decode(comp, rlen)?,
                        _ => return Err("PDF2 mode".into()),
                    };
                    *dref[ji].lock().unwrap() = Some(v);
                }
                Ok(())
            }));
        }
        for h in hs {
            h.join().map_err(|_| "PDF2 decode panic")??;
        }
        Ok(())
    })?;
    let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lane_lens[l]]);
    for (ji, &(lid, off, rlen, _, _)) in parsed.iter().enumerate() {
        let v = decs[ji].lock().unwrap().take().ok_or("PDF2 missing dec")?;
        s[lid][off..off + rlen].copy_from_slice(&v);
    }
    let out = untoken_lim(&s, expected, PDF2_MAX_FILE, PDF2_MAX_SPANS).ok_or("PDF2 untoken")?;
    if image::crc(&out) != want_crc {
        return Err("PDF2 CRC".into());
    }
    Ok(out)
}
