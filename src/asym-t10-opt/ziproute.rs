// ZPD1: reversible, bounded solid token recompression of existing Deflate ZIPs.
// Preserves every original header, central directory, comment, extra field,
// Deflate codebook and token bit; encrypted/data-descriptor/ZIP64/spanned
// geometry is rejected. Unsupported individual streams remain byte-exact.
use crate::{image, png, ultra};
type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const SUM: usize = 64 << 20;
const N: usize = 10;
const HDR: usize = 16 + 9 * N;
const LOCAL: &[u8] = b"PK\x03\x04";
const CEN: &[u8] = b"PK\x01\x02";
const END: &[u8] = b"PK\x05\x06";
fn u16le(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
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
    let end = p.checked_add(n)?;
    let s = d.get(*p..end)?;
    *p = end;
    Some(s)
}
fn rv(d: &[u8], p: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    for i in 0..5 {
        let b = *take(d, p, 1)?.first()?;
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
#[derive(Clone, Copy)]
struct Member {
    offset: usize,
    body: usize,
    end: usize,
    raw: usize,
    method: usize,
}
fn flags_ok(flags: usize, method: usize) -> bool {
    match method {
        0 => flags & !0x800 == 0,
        8 => flags & !0x806 == 0,
        _ => false,
    }
}
fn zip64_extra(extra: &[u8]) -> Option<bool> {
    let mut p = 0;
    while p + 4 <= extra.len() {
        let id = u16le(extra, p)?;
        let n = u16le(extra, p + 2)?;
        let Some(e) = p.checked_add(4 + n) else {
            return Some(false);
        };
        if e > extra.len() {
            return Some(false);
        }
        if id == 1 {
            return Some(true);
        }
        p = e
    }
    Some(false)
}
#[allow(dead_code)]
fn plan(d: &[u8]) -> Option<(Vec<Member>, usize, usize)> {
    plan_lim(d, CAP, 8192, 128 << 20)
}
fn plan_lim(
    d: &[u8],
    cap: usize,
    max_n: usize,
    max_raw: usize,
) -> Option<(Vec<Member>, usize, usize)> {
    if !d.starts_with(LOCAL) || d.len() < 22 || d.len() > cap {
        return None;
    }
    let ep = (d.len().saturating_sub(65557)..=d.len() - 22)
        .rev()
        .find(|&p| {
            d.get(p..p + 4) == Some(END) && u16le(d, p + 20).is_some_and(|n| p + 22 + n == d.len())
        })?;
    let n = u16le(d, ep + 10)?;
    if n == 0
        || n > max_n
        || u16le(d, ep + 4)? != 0
        || u16le(d, ep + 6)? != 0
        || u16le(d, ep + 8)? != n
    {
        return None;
    }
    let co = u32le(d, ep + 16)?;
    let cs = u32le(d, ep + 12)?;
    if co.checked_add(cs)? != ep {
        return None;
    }
    let mut p = co;
    let mut members = Vec::with_capacity(n);
    let mut rawtotal = 0usize;
    for _ in 0..n {
        if p.checked_add(46)? > ep || d.get(p..p + 4) != Some(CEN) {
            return None;
        }
        let flags = u16le(d, p + 8)?;
        let method = u16le(d, p + 10)?;
        if !flags_ok(flags, method) || u16le(d, p + 34)? != 0 {
            return None;
        }
        let crc = u32le(d, p + 16)?;
        let comp = u32le(d, p + 20)?;
        let raw = u32le(d, p + 24)?;
        let name = u16le(d, p + 28)?;
        let extra = u16le(d, p + 30)?;
        let comment = u16le(d, p + 32)?;
        let o = u32le(d, p + 42)?;
        if raw == u32::MAX as usize
            || comp == u32::MAX as usize
            || o == u32::MAX as usize
            || method == 0 && comp != raw
        {
            return None;
        }
        rawtotal = rawtotal.checked_add(raw)?;
        if rawtotal > max_raw {
            return None;
        }
        let cent_name = d.get(p + 46..p + 46 + name)?;
        let cent_extra = d.get(p + 46 + name..p + 46 + name + extra)?;
        if zip64_extra(cent_extra)? {
            return None;
        }
        if o.checked_add(30)? > co
            || d.get(o..o + 4) != Some(LOCAL)
            || u16le(d, o + 6)? != flags
            || u16le(d, o + 8)? != method
            || u32le(d, o + 14)? != crc
            || u32le(d, o + 18)? != comp
            || u32le(d, o + 22)? != raw
        {
            return None;
        }
        let ln = u16le(d, o + 26)?;
        let lx = u16le(d, o + 28)?;
        let body = o.checked_add(30 + ln + lx)?;
        if ln != name
            || body > co
            || d.get(o + 30..o + 30 + ln)? != cent_name
            || zip64_extra(d.get(o + 30 + ln..body)?)?
        {
            return None;
        }
        let end = body.checked_add(comp)?;
        if end > co {
            return None;
        }
        members.push(Member {
            offset: o,
            body,
            end,
            raw,
            method,
        });
        p = p.checked_add(46 + name + extra + comment)?;
        if p > ep {
            return None;
        }
    }
    if p != ep {
        return None;
    }
    members.sort_unstable_by_key(|m| m.offset);
    let mut off = 0;
    for m in &members {
        if m.offset != off {
            return None;
        }
        off = m.end
    }
    if off > co {
        return None;
    }
    Some((members, off, co))
}
fn tokenize(d: &[u8]) -> Option<[Vec<u8>; N]> {
    tokenize_lim(d, CAP, SUM, 8192, 128 << 20)
}
fn tokenize_lim(
    d: &[u8],
    cap: usize,
    sum_cap: usize,
    max_n: usize,
    max_raw: usize,
) -> Option<[Vec<u8>; N]> {
    let (members, tail_off, _co) = plan_lim(d, cap, max_n, max_raw)?;
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    var(&mut s[0], members.len());
    for m in members {
        let len = m.end - m.body;
        var(&mut s[0], m.body - m.offset);
        var(&mut s[0], len);
        var(&mut s[0], m.raw);
        s[1].extend_from_slice(&d[m.offset..m.body]);
        let body = &d[m.body..m.end];
        let candidate = if m.method == 8 && len >= 64 {
            png::raw_deflate_tokens_lim(body, cap, max_raw, sum_cap)
                .filter(|(_, raw)| *raw == m.raw)
        } else {
            None
        };
        if let Some((t, _)) = candidate {
            s[0].push(1);
            s[0].extend_from_slice(&t[1][6..8]);
            for i in 2..9 {
                var(&mut s[0], t[i].len());
                s[i + 1].extend_from_slice(&t[i]);
            }
        } else {
            s[0].push(0);
            s[2].extend_from_slice(body);
        }
        if s.iter().any(|c| c.len() > cap) || s.iter().map(Vec::len).sum::<usize>() > sum_cap {
            return None;
        }
    }
    s[1].extend_from_slice(&d[tail_off..]);
    if s[1].len() > cap {
        return None;
    }
    Some(s)
}
fn untoken(s: &[Vec<u8>; N], expected: usize) -> Option<Vec<u8>> {
    untoken_lim(s, expected, CAP, 8192, 128 << 20)
}
fn untoken_lim(
    s: &[Vec<u8>; N],
    expected: usize,
    cap: usize,
    max_n: usize,
    max_raw: usize,
) -> Option<Vec<u8>> {
    let mut pos = [0usize; N];
    let mut out = Vec::with_capacity(expected);
    let n = rv(&s[0], &mut pos[0])?;
    if n == 0 || n > max_n {
        return None;
    }
    for _ in 0..n {
        let h = rv(&s[0], &mut pos[0])?;
        let len = rv(&s[0], &mut pos[0])?;
        let raw = rv(&s[0], &mut pos[0])?;
        if h < 30 || h.checked_add(len)? > expected.checked_sub(out.len())? {
            return None;
        }
        let header = take(&s[1], &mut pos[1], h)?;
        if !header.starts_with(LOCAL)
            || u32le(header, 18) != Some(len)
            || u32le(header, 22) != Some(raw)
            || 30 + u16le(header, 26)? + u16le(header, 28)? != h
        {
            return None;
        }
        out.extend_from_slice(header);
        let mode = take(&s[0], &mut pos[0], 1)?[0];
        match mode {
            0 => out.extend_from_slice(take(&s[2], &mut pos[2], len)?),
            1 => {
                if u16le(header, 8)? != 8 {
                    return None;
                }
                let mut z = [0u8; 8];
                z[6..].copy_from_slice(take(&s[0], &mut pos[0], 2)?);
                let mut refs: [&[u8]; 9] = [&[]; 9];
                refs[1] = &z;
                for i in 2..9 {
                    let sz = rv(&s[0], &mut pos[0])?;
                    refs[i] = take(&s[i + 1], &mut pos[i + 1], sz)?;
                }
                let (v, uncompressed) = png::raw_deflate_untoken_lim(&refs, len, max_raw)?;
                if v.len() != len || uncompressed != raw {
                    return None;
                }
                out.extend_from_slice(&v);
            }
            _ => return None,
        }
    }
    if pos[0] != s[0].len() || (2..N).any(|i| pos[i] != s[i].len()) {
        return None;
    }
    let t = &s[1][pos[1]..];
    if out.len().checked_add(t.len())? != expected {
        return None;
    }
    out.extend_from_slice(t);
    plan_lim(&out, cap, max_n, max_raw)?;
    Some(out)
}
pub fn enabled(d: &[u8]) -> bool {
    d.starts_with(LOCAL) && std::env::var_os("ASYM_R_ZIP").is_some_and(|v| v == "1")
}
pub fn encode(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() < 32768 || d.len() > CAP {
        return None;
    }
    let s = tokenize(d)?;
    let mut out = vec![0u8; HDR];
    out[..4].copy_from_slice(b"ZPD1");
    put(&mut out, 4, d.len());
    put(&mut out, 8, image::crc(d) as usize);
    for (i, x) in s.iter().enumerate() {
        let mut best = ultra::encode_mode(x, 2).map(|q| (1u8, q));
        if i >= 4 && x.len() >= 64 {
            if let Some(q) = image::rans_encode(x, i < 8) {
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
    if expected < 32768
        || expected > CAP
        || d.len() < HDR
        || d.len() >= expected
        || d.get(..4) != Some(b"ZPD1")
        || u32le(d, 4) != Some(expected)
        || u32le(d, 12) != Some(image::crc(&d[HDR..]) as usize)
    {
        return Err("ZPD1 header/checksum".into());
    }
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    let mut pos = HDR;
    let mut sum = 0usize;
    for i in 0..N {
        let p = 16 + 9 * i;
        let raw = u32le(d, p + 1).ok_or("ZPD1 raw size")?;
        let z = u32le(d, p + 5).ok_or("ZPD1 stored size")?;
        sum = sum.checked_add(raw).ok_or("ZPD1 total")?;
        if raw > CAP || sum > SUM || z > raw || z > d.len() - pos {
            return Err("ZPD1 bounds".into());
        }
        let b = &d[pos..pos + z];
        pos += z;
        s[i] = match d[p] {
            0 if z == raw => b.to_vec(),
            1 if z < raw => ultra::decode(b, raw)?,
            2 if z < raw => image::rans_decode(b, raw)?,
            _ => return Err("ZPD1 channel".into()),
        };
    }
    if pos != d.len() {
        return Err("ZPD1 tail".into());
    }
    let out = untoken(&s, expected).ok_or("ZPD1 reconstruction")?;
    if u32le(d, 8) != Some(image::crc(&out) as usize) {
        return Err("ZPD1 content CRC".into());
    }
    Ok(out)
}

// ZPD2 + ZPD3: Large ZIP/APK/DOCX/XLSX/EPUB/JAR (up to 128 MiB) parallel bit-exact lossless recompressor for mode=17.
// ZPD3 additionally recompresses uncompressed (STORE, method=0) embedded JPEG and PNG assets in parallel via own JPR1/PNG1 codecs,
// and in Balanced mode keeps already-Deflate members verbatim for 4-5x faster unpack while compressing STORE assets + headers!
pub const MAGIC2: &[u8; 4] = b"ZPD2";
pub const MAGIC3: &[u8; 4] = b"ZPD3";
const ZPD2_MAX_FILE: usize = 128 << 20;
const ZPD2_MAX_SUM: usize = 512 << 20;
const ZPD2_MAX_N: usize = 32768;
const ZPD2_MAX_RAW: usize = 512 << 20;

pub fn pack_zip3(
    d: &[u8],
    workers: usize,
    lean: &crate::codec::Codec,
    full: &crate::codec::Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 65536 || d.len() > ZPD2_MAX_FILE || !d.starts_with(LOCAL) {
        return None;
    }
    let (members, tail_off, _co) = plan_lim(d, ZPD2_MAX_FILE, ZPD2_MAX_N, ZPD2_MAX_RAW)?;
    let fast = std::env::var_os("ASYM_FAST_BWT").is_some()
        || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();

    // Classify each member:
    // mode 0: raw STORE/other data -> stream s[2] (compressed via BWT/LZM!)
    // mode 1: Deflate re-tokenized -> channels s[3..10] (only in Max mode or when tiny/beneficial)
    // mode 2: STORE embedded JPEG -> parallel JPR1/JPP1 media slot
    // mode 3: STORE embedded PNG -> parallel PNG1 media slot
    // mode 4: verbatim already-Deflate bytes -> kept raw (0 decode overhead!)
    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    var(&mut s[0], members.len());
    let mut media_jobs: Vec<(usize, usize, u8)> = Vec::new(); // (offset, len, kind: 2=JPG, 3=PNG)
    let mut verb_ranges: Vec<(usize, usize)> = Vec::new();

    for m in &members {
        let len = m.end - m.body;
        var(&mut s[0], m.body - m.offset);
        var(&mut s[0], len);
        var(&mut s[0], m.raw);
        s[1].extend_from_slice(&d[m.offset..m.body]);
        let body = &d[m.body..m.end];
        if m.method == 0 && len >= 4096 && len <= (16 << 20) && body.starts_with(b"\xff\xd8\xff") {
            s[0].push(2);
            media_jobs.push((m.body, len, 2));
        } else if m.method == 0
            && len >= 4096
            && len <= (16 << 20)
            && body.starts_with(b"\x89PNG\r\n\x1a\n")
        {
            s[0].push(3);
            media_jobs.push((m.body, len, 3));
        } else if m.method == 8 {
            if !fast && len >= 64 {
                if let Some((t, raw_out)) =
                    png::raw_deflate_tokens_lim(body, ZPD2_MAX_FILE, ZPD2_MAX_RAW, ZPD2_MAX_SUM)
                {
                    if raw_out == m.raw {
                        s[0].push(1);
                        s[0].extend_from_slice(&t[1][6..8]);
                        for i in 2..9 {
                            var(&mut s[0], t[i].len());
                            s[i + 1].extend_from_slice(&t[i]);
                        }
                        if s.iter().any(|c| c.len() > ZPD2_MAX_FILE)
                            || s.iter().map(Vec::len).sum::<usize>() > ZPD2_MAX_SUM
                        {
                            return None;
                        }
                        continue;
                    }
                }
            }
            // Already-Deflate bytes: store verbatim (zero wasted re-deflate on unpack!)
            s[0].push(4);
            verb_ranges.push((m.body, len));
        } else {
            s[0].push(0);
            s[2].extend_from_slice(body);
        }
        if s.iter().any(|c| c.len() > ZPD2_MAX_FILE)
            || s.iter().map(Vec::len).sum::<usize>() > ZPD2_MAX_SUM
        {
            return None;
        }
    }
    s[1].extend_from_slice(&d[tail_off..]);
    if s[1].len() > ZPD2_MAX_FILE {
        return None;
    }

    // Build channel chunk jobs + media jobs in ONE parallel pool!
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for l in 0..N {
        let len = s[l].len();
        if len == 0 {
            continue;
        }
        let nblk = len.div_ceil(16 << 20);
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = len - off;
            let left = nblk - bi;
            let ch = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            jobs.push((l, off, ch));
            off += ch;
        }
    }
    let nj = jobs.len();
    let nm = media_jobs.len();
    let total_work = nj + nm;
    let ch_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let med_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min(total_work.max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jref = &jobs;
            let mref = &media_jobs;
            let sref = &s;
            let cref = &ch_res;
            let oref = &med_res;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if wi >= total_work {
                    break;
                }
                if wi < nm {
                    let (off, len, kind) = mref[wi];
                    let sl = &d[off..off + len];
                    let mut best_m = 0u8;
                    let mut best = sl.to_vec();
                    if kind == 2 {
                        if let Some(z) =
                            image::encode_mode(sl, 2).or_else(|| image::encode_progressive(sl))
                        {
                            if z.len() < best.len() {
                                best_m = 1;
                                best = z;
                            }
                        }
                    } else if kind == 3 {
                        if let Some(z) = png::encode(sl) {
                            if z.len() < best.len() {
                                best_m = 2;
                                best = z;
                            }
                        }
                    }
                    *oref[wi].lock().unwrap() = Some((best_m, best));
                } else {
                    let ji = wi - nm;
                    let (lid, off, len) = jref[ji];
                    let sl = &sref[lid][off..off + len];
                    let mut best_m = 0u8;
                    let mut best = sl.to_vec();
                    let nv_res = if fast {
                        lean.pack_r12(sl)
                    } else if lid <= 6 {
                        lean.pack_bwt(sl)
                    } else {
                        lean.pack(full, sl, strong, gate)
                    };
                    if let Ok(nv) = nv_res {
                        if nv.len() < best.len() {
                            best_m = 2;
                            best = nv;
                        }
                    }
                    *cref[ji].lock().unwrap() = Some((best_m, best));
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(MAGIC3);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    for l in 0..N {
        out.extend_from_slice(&(s[l].len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&(nj as u32).to_le_bytes());
    for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
        let (m, bytes) = ch_res[ji].lock().unwrap().take()?;
        out.push(lid as u8);
        out.extend_from_slice(&(off as u32).to_le_bytes());
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&(nm as u32).to_le_bytes());
    for (mi, &(_, len, _)) in media_jobs.iter().enumerate() {
        let (m, bytes) = med_res[mi].lock().unwrap().take()?;
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&(verb_ranges.len() as u32).to_le_bytes());
    for &(vo, vl) in &verb_ranges {
        out.extend_from_slice(&(vl as u32).to_le_bytes());
        out.extend_from_slice(&d[vo..vo + vl]);
    }
    if out.len() >= d.len() {
        return None;
    }
    Some(out)
}

pub fn unpack_zip3(
    b: &[u8],
    expected: usize,
    workers: usize,
    lean: &crate::codec::Codec,
) -> R<Vec<u8>> {
    let hdr = 12 + N * 4 + 4;
    if b.len() < hdr || &b[..4] != MAGIC3 || expected < 65536 || expected > ZPD2_MAX_FILE {
        return Err("ZPD3 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("ZPD3 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("ZPD3 crc")? as u32;
    let mut pos = 12usize;
    let mut lens = [0usize; N];
    let mut sum = 0usize;
    for l in 0..N {
        lens[l] = u32le(b, pos).ok_or("ZPD3 llen")?;
        pos += 4;
        sum = sum.checked_add(lens[l]).ok_or("ZPD3 ovf")?;
        if lens[l] > ZPD2_MAX_FILE || sum > ZPD2_MAX_SUM {
            return Err("ZPD3 cap".into());
        }
    }
    let nj = u32le(b, pos).ok_or("ZPD3 nj")?;
    pos += 4;
    if nj > 4096 {
        return Err("ZPD3 nj cap".into());
    }
    let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
    for _ in 0..nj {
        if pos + 14 > b.len() {
            return Err("ZPD3 jhdr trunc".into());
        }
        let lid = b[pos] as usize;
        let off = u32le(b, pos + 1).ok_or("ZPD3 off")?;
        let rl = u32le(b, pos + 5).ok_or("ZPD3 rl")?;
        let m = b[pos + 9];
        let cl = u32le(b, pos + 10).ok_or("ZPD3 cl")?;
        pos += 14;
        if lid >= N
            || rl > (16 << 20)
            || off.checked_add(rl).map_or(true, |e| e > lens[lid])
            || pos + cl > b.len()
            || (m != 0 && m != 2)
        {
            return Err("ZPD3 jbounds".into());
        }
        specs.push((lid, off, rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos + 4 > b.len() {
        return Err("ZPD3 nm trunc".into());
    }
    let nm = u32le(b, pos).ok_or("ZPD3 nm")?;
    pos += 4;
    if nm > ZPD2_MAX_N {
        return Err("ZPD3 nm cap".into());
    }
    let mut mspecs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nm);
    for _ in 0..nm {
        if pos + 9 > b.len() {
            return Err("ZPD3 mhdr trunc".into());
        }
        let rl = u32le(b, pos).ok_or("ZPD3 mrl")?;
        let m = b[pos + 4];
        let cl = u32le(b, pos + 5).ok_or("ZPD3 mcl")?;
        pos += 9;
        if rl > (16 << 20) || pos + cl > b.len() || m > 2 {
            return Err("ZPD3 mbounds".into());
        }
        mspecs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos + 4 > b.len() {
        return Err("ZPD3 nv trunc".into());
    }
    let nv = u32le(b, pos).ok_or("ZPD3 nv")?;
    pos += 4;
    if nv > ZPD2_MAX_N {
        return Err("ZPD3 nv cap".into());
    }
    let mut vspecs: Vec<&[u8]> = Vec::with_capacity(nv);
    for _ in 0..nv {
        if pos + 4 > b.len() {
            return Err("ZPD3 vhdr trunc".into());
        }
        let vl = u32le(b, pos).ok_or("ZPD3 vl")?;
        pos += 4;
        if pos + vl > b.len() {
            return Err("ZPD3 vbounds".into());
        }
        vspecs.push(&b[pos..pos + vl]);
        pos += vl;
    }
    if pos != b.len() {
        return Err("ZPD3 trailing".into());
    }

    // Decode channel chunks and embedded JPEG/PNG media in parallel!
    let total_work = nj + nm;
    let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let mdec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min(total_work.max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let sref = &specs;
            let mref = &mspecs;
            let dref = &dec;
            let mdref = &mdec;
            let er = &err_slot;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                if er.lock().unwrap().is_some() {
                    break;
                }
                let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if wi >= total_work {
                    break;
                }
                if wi < nj {
                    let (_, _, rl, m, comp) = sref[wi];
                    let r = if m == 0 {
                        if comp.len() == rl {
                            Ok(comp.to_vec())
                        } else {
                            Err("ZPD3 raw len".into())
                        }
                    } else {
                        lean.decode(comp, rl)
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            *dref[wi].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("ZPD3 dec len".into());
                        }
                        Err(e) => {
                            *er.lock().unwrap() = Some(e);
                        }
                    }
                } else {
                    let mi = wi - nj;
                    let (rl, m, comp) = mref[mi];
                    let r = match m {
                        0 => {
                            if comp.len() == rl {
                                Ok(comp.to_vec())
                            } else {
                                Err("ZPD3 mraw len".into())
                            }
                        }
                        1 => image::decode(comp, rl),
                        2 => png::decode(comp, rl),
                        _ => Err("ZPD3 mmode".into()),
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            *mdref[mi].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("ZPD3 mdec len".into());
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

    let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lens[l]]);
    let mut cov = [0usize; N];
    for (idx, &(lid, off, rl, _, _)) in specs.iter().enumerate() {
        let v = dec[idx]
            .lock()
            .unwrap()
            .take()
            .ok_or("ZPD3 missing chunk")?;
        s[lid][off..off + rl].copy_from_slice(&v);
        cov[lid] += rl;
    }
    for l in 0..N {
        if cov[l] != lens[l] {
            return Err("ZPD3 coverage".into());
        }
    }

    // Reconstruct exact ZIP/APK bytes
    let mut cpos = [0usize; N];
    let mut out = Vec::with_capacity(expected);
    let n = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 n")?;
    if n == 0 || n > ZPD2_MAX_N {
        return Err("ZPD3 n cap".into());
    }
    let mut mi = 0usize;
    let mut vi = 0usize;
    for _ in 0..n {
        let h = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 h")?;
        let len = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 mlen")?;
        let raw = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 mraw")?;
        if h < 30
            || h.checked_add(len)
                .map_or(true, |x| x > expected.saturating_sub(out.len()))
        {
            return Err("ZPD3 bounds".into());
        }
        let header = take(&s[1], &mut cpos[1], h).ok_or("ZPD3 hdr")?;
        if !header.starts_with(LOCAL)
            || u32le(header, 18) != Some(len)
            || u32le(header, 22) != Some(raw)
        {
            return Err("ZPD3 lhdr".into());
        }
        out.extend_from_slice(header);
        let mode = take(&s[0], &mut cpos[0], 1).ok_or("ZPD3 mode")?[0];
        match mode {
            0 => out.extend_from_slice(take(&s[2], &mut cpos[2], len).ok_or("ZPD3 store")?),
            1 => {
                if u16le(header, 8) != Some(8) {
                    return Err("ZPD3 defl method".into());
                }
                let mut z = [0u8; 8];
                z[6..].copy_from_slice(take(&s[0], &mut cpos[0], 2).ok_or("ZPD3 pad")?);
                let mut refs: [&[u8]; 9] = [&[]; 9];
                refs[1] = &z;
                for i in 2..9 {
                    let sz = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 tsz")?;
                    refs[i] = take(&s[i + 1], &mut cpos[i + 1], sz).ok_or("ZPD3 tdata")?;
                }
                let (v, uncomp) =
                    png::raw_deflate_untoken_lim(&refs, len, ZPD2_MAX_RAW).ok_or("ZPD3 untoken")?;
                if v.len() != len || uncomp != raw {
                    return Err("ZPD3 defl len".into());
                }
                out.extend_from_slice(&v);
            }
            2 | 3 => {
                let mv = mdec
                    .get(mi)
                    .and_then(|x| x.lock().unwrap().take())
                    .ok_or("ZPD3 media missing")?;
                mi += 1;
                if mv.len() != len {
                    return Err("ZPD3 media len".into());
                }
                out.extend_from_slice(&mv);
            }
            4 => {
                let vb = *vspecs.get(vi).ok_or("ZPD3 verb missing")?;
                vi += 1;
                if vb.len() != len {
                    return Err("ZPD3 verb len".into());
                }
                out.extend_from_slice(vb);
            }
            _ => return Err("ZPD3 bad mode".into()),
        }
    }
    if cpos[0] != s[0].len() || (2..N).any(|i| cpos[i] != s[i].len()) || mi != nm || vi != nv {
        return Err("ZPD3 channel terminal".into());
    }
    let tail = &s[1][cpos[1]..];
    if out.len() + tail.len() != expected {
        return Err("ZPD3 tail len".into());
    }
    out.extend_from_slice(tail);
    if image::crc(&out) != want_crc {
        return Err("ZPD3 CRC mismatch".into());
    }
    Ok(out)
}

#[allow(dead_code)]
pub fn pack_zip2(
    d: &[u8],
    workers: usize,
    lean: &crate::codec::Codec,
    full: &crate::codec::Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < 65536 || d.len() > ZPD2_MAX_FILE || !d.starts_with(LOCAL) {
        return None;
    }
    let s = tokenize_lim(d, ZPD2_MAX_FILE, ZPD2_MAX_SUM, ZPD2_MAX_N, ZPD2_MAX_RAW)?;
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for l in 0..N {
        let len = s[l].len();
        if len == 0 {
            continue;
        }
        let nblk = len.div_ceil(16 << 20);
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = len - off;
            let left = nblk - bi;
            let ch = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            jobs.push((l, off, ch));
            off += ch;
        }
    }
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| jobs[b].2.cmp(&jobs[a].2));
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(jobs.len().max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jref = &jobs;
            let oref = &order;
            let sref = &s;
            let nxt = &next_i;
            let rref = &res;
            hs.push(sc.spawn(move || loop {
                let oi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if oi >= oref.len() {
                    break;
                }
                let ji = oref[oi];
                let (lid, off, len) = jref[ji];
                let sl = &sref[lid][off..off + len];
                let mut best_m = 0u8;
                let mut best = sl.to_vec();
                let nv_res = if lid <= 6 {
                    lean.pack_bwt(sl)
                } else {
                    lean.pack(full, sl, strong, gate)
                };
                if let Ok(nv) = nv_res {
                    if nv.len() < best.len() {
                        best_m = 2;
                        best = nv;
                    }
                }
                *rref[ji].lock().unwrap() = Some((best_m, best));
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });
    let mut out = Vec::with_capacity(d.len() * 3 / 4);
    out.extend_from_slice(MAGIC2);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    for l in 0..N {
        out.extend_from_slice(&(s[l].len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&(jobs.len() as u32).to_le_bytes());
    for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
        let (m, bytes) = res[ji].lock().unwrap().take()?;
        out.push(lid as u8);
        out.extend_from_slice(&(off as u32).to_le_bytes());
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_zip2(
    b: &[u8],
    expected: usize,
    workers: usize,
    lean: &crate::codec::Codec,
) -> R<Vec<u8>> {
    let hdr = 12 + N * 4 + 4;
    if b.len() < hdr || &b[..4] != MAGIC2 || expected < 65536 || expected > ZPD2_MAX_FILE {
        return Err("ZPD2 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("ZPD2 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("ZPD2 crc")? as u32;
    let mut pos = 12usize;
    let mut lens = [0usize; N];
    let mut sum = 0usize;
    for l in 0..N {
        lens[l] = u32le(b, pos).ok_or("ZPD2 llen")?;
        pos += 4;
        sum = sum.checked_add(lens[l]).ok_or("ZPD2 ovf")?;
        if lens[l] > ZPD2_MAX_FILE || sum > ZPD2_MAX_SUM {
            return Err("ZPD2 cap".into());
        }
    }
    let nj = u32le(b, pos).ok_or("ZPD2 nj")?;
    pos += 4;
    if nj > 4096 {
        return Err("ZPD2 nj cap".into());
    }
    let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
    for _ in 0..nj {
        if pos + 14 > b.len() {
            return Err("ZPD2 jhdr trunc".into());
        }
        let lid = b[pos] as usize;
        let off = u32le(b, pos + 1).ok_or("ZPD2 off")?;
        let rl = u32le(b, pos + 5).ok_or("ZPD2 rl")?;
        let m = b[pos + 9];
        let cl = u32le(b, pos + 10).ok_or("ZPD2 cl")?;
        pos += 14;
        if lid >= N
            || rl > (16 << 20)
            || off.checked_add(rl).map_or(true, |e| e > lens[lid])
            || pos + cl > b.len()
            || (m != 0 && m != 2)
        {
            return Err("ZPD2 jbounds".into());
        }
        specs.push((lid, off, rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos != b.len() {
        return Err("ZPD2 trailing".into());
    }
    let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min(nj.max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let sref = &specs;
            let dref = &dec;
            let er = &err_slot;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                if er.lock().unwrap().is_some() {
                    break;
                }
                let idx = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if idx >= nj {
                    break;
                }
                let (_, _, rl, m, comp) = sref[idx];
                let r = if m == 0 {
                    if comp.len() == rl {
                        Ok(comp.to_vec())
                    } else {
                        Err("ZPD2 raw len".into())
                    }
                } else {
                    lean.decode(comp, rl)
                };
                match r {
                    Ok(v) if v.len() == rl => {
                        *dref[idx].lock().unwrap() = Some(v);
                    }
                    Ok(_) => {
                        *er.lock().unwrap() = Some("ZPD2 dec len".into());
                    }
                    Err(e) => {
                        *er.lock().unwrap() = Some(e);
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
    let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lens[l]]);
    let mut cov = [0usize; N];
    for (idx, &(lid, off, rl, _, _)) in specs.iter().enumerate() {
        let v = dec[idx].lock().unwrap().take().ok_or("ZPD2 missing")?;
        s[lid][off..off + rl].copy_from_slice(&v);
        cov[lid] += rl;
    }
    for l in 0..N {
        if cov[l] != lens[l] {
            return Err("ZPD2 coverage".into());
        }
    }
    let out =
        untoken_lim(&s, expected, ZPD2_MAX_FILE, ZPD2_MAX_N, ZPD2_MAX_RAW).ok_or("ZPD2 untoken")?;
    if image::crc(&out) != want_crc {
        return Err("ZPD2 CRC mismatch".into());
    }
    Ok(out)
}

// ZPD4: Universal parallel ZIP/JMOD/APPX/MSIX/JAR/THMX/DOCX/APK recompressor (up to 128 MiB).
// Supports optional 4-byte Java JMOD prefix ("JM\x01\x00"), ZIP data descriptors (flags & 8),
// parallel Deflate re-tokenization across all CPU cores on BOTH pack and unpack,
// plus parallel JPR1/PNG1 media recompression on STORE JPEG/PNG members. 100% bit-exact CRC32 verified!
pub const MAGIC4: &[u8; 4] = b"ZPD4";
const JMOD_PFX: &[u8; 4] = b"JM\x01\x00";

pub fn is_zip4_header(d: &[u8]) -> bool {
    d.len() >= 64
        && (d.starts_with(LOCAL) || (d.len() >= 68 && &d[..4] == JMOD_PFX && &d[4..8] == LOCAL))
}

fn flags_ok_dd(flags: usize, method: usize) -> bool {
    match method {
        0 => flags & !0x808 == 0,
        8 => flags & !0x80e == 0,
        _ => false,
    }
}

fn u64le(d: &[u8], p: usize) -> Option<usize> {
    let v = u64::from_le_bytes(d.get(p..p.checked_add(8)?)?.try_into().ok()?);
    usize::try_from(v).ok()
}

fn parse_zip64_extra(
    extra: &[u8],
    raw: &mut usize,
    comp: &mut usize,
    off: &mut usize,
) -> Option<()> {
    let mut p = 0usize;
    while p < extra.len() {
        if p + 4 > extra.len() {
            return None;
        }
        let id = u16le(extra, p)?;
        let sz = u16le(extra, p + 2)?;
        p += 4;
        if p.checked_add(sz)? > extra.len() {
            return None;
        }
        if id == 1 {
            let mut zp = p;
            let zend = p + sz;
            if *raw == u32::MAX as usize {
                *raw = u64le(extra, zp)?;
                zp += 8;
            }
            if *comp == u32::MAX as usize {
                *comp = u64le(extra, zp)?;
                zp += 8;
            }
            if *off == u32::MAX as usize {
                *off = u64le(extra, zp)?;
                zp += 8;
            }
            if zp > zend {
                return None;
            }
        }
        p += sz;
    }
    Some(())
}

fn plan_zip4(d: &[u8]) -> Option<(usize, Vec<Member>, usize)> {
    if d.len() < 64 || d.len() > ZPD2_MAX_FILE {
        return None;
    }
    let pfx = if d.len() >= 68 && &d[..4] == JMOD_PFX && &d[4..8] == LOCAL {
        4usize
    } else if d.starts_with(LOCAL) {
        0usize
    } else {
        return None;
    };
    let z = &d[pfx..];
    if z.len() < 22 {
        return None;
    }
    let ep = (z.len().saturating_sub(65557)..=z.len() - 22)
        .rev()
        .find(|&p| {
            z.get(p..p + 4) == Some(END) && u16le(z, p + 20).is_some_and(|n| p + 22 + n == z.len())
        })?;
    let mut n = u16le(z, ep + 10)?;
    let mut co = u32le(z, ep + 16)?;
    let mut cs = u32le(z, ep + 12)?;
    let mut cd_end = ep;
    let is_z64_eocd = n == 0xffff || co == u32::MAX as usize || cs == u32::MAX as usize;
    if is_z64_eocd {
        if ep < 20 {
            return None;
        }
        let loc = ep - 20;
        if z.get(loc..loc + 4) != Some(b"PK\x06\x07") {
            return None;
        }
        if u32le(z, loc + 4)? != 0 || u32le(z, loc + 16)? > 1 {
            return None;
        }
        let z64_off = u64le(z, loc + 8)?;
        if z64_off.checked_add(56)? > loc || z.get(z64_off..z64_off + 4) != Some(b"PK\x06\x06") {
            return None;
        }
        if u32le(z, z64_off + 16)? != 0 || u32le(z, z64_off + 20)? != 0 {
            return None;
        }
        let n1 = u64le(z, z64_off + 24)?;
        let n2 = u64le(z, z64_off + 32)?;
        if n1 != n2 {
            return None;
        }
        n = n1;
        cs = u64le(z, z64_off + 40)?;
        co = u64le(z, z64_off + 48)?;
        cd_end = z64_off;
    } else {
        if u16le(z, ep + 4)? != 0 || u16le(z, ep + 6)? != 0 || u16le(z, ep + 8)? != n {
            return None;
        }
    }
    if n == 0 || n > 65535 || co.checked_add(cs)? != cd_end {
        return None;
    }
    let mut p = co;
    let mut members = Vec::with_capacity(n);
    let mut rawtotal = 0usize;
    for _ in 0..n {
        if p.checked_add(46)? > cd_end || z.get(p..p + 4) != Some(CEN) {
            return None;
        }
        let flags = u16le(z, p + 8)?;
        let method = u16le(z, p + 10)?;
        if !flags_ok_dd(flags, method) || u16le(z, p + 34)? != 0 {
            return None;
        }
        let crc = u32le(z, p + 16)?;
        let mut comp = u32le(z, p + 20)?;
        let mut raw = u32le(z, p + 24)?;
        let name = u16le(z, p + 28)?;
        let extra = u16le(z, p + 30)?;
        let comment = u16le(z, p + 32)?;
        let mut o = u32le(z, p + 42)?;
        let cent_name = z.get(p + 46..p + 46 + name)?;
        let cent_extra = z.get(p + 46 + name..p + 46 + name + extra)?;
        if raw == u32::MAX as usize || comp == u32::MAX as usize || o == u32::MAX as usize {
            parse_zip64_extra(cent_extra, &mut raw, &mut comp, &mut o)?;
        }
        if raw == u32::MAX as usize
            || comp == u32::MAX as usize
            || o == u32::MAX as usize
            || (method == 0 && comp != raw)
        {
            return None;
        }
        rawtotal = rawtotal.checked_add(raw)?;
        if rawtotal > ZPD2_MAX_RAW {
            return None;
        }
        if o.checked_add(30)? > co
            || z.get(o..o + 4) != Some(LOCAL)
            || u16le(z, o + 6)? != flags
            || u16le(z, o + 8)? != method
        {
            return None;
        }
        let lcrc = u32le(z, o + 14)?;
        let lcomp = u32le(z, o + 18)?;
        let lraw = u32le(z, o + 22)?;
        if flags & 8 == 0 {
            if lcrc != crc
                || (lcomp != comp && lcomp != u32::MAX as usize)
                || (lraw != raw && lraw != u32::MAX as usize)
            {
                return None;
            }
        } else {
            if (lcrc != 0 && lcrc != crc)
                || (lcomp != 0 && lcomp != comp && lcomp != u32::MAX as usize)
                || (lraw != 0 && lraw != raw && lraw != u32::MAX as usize)
            {
                return None;
            }
        }
        let ln = u16le(z, o + 26)?;
        let lx = u16le(z, o + 28)?;
        let body = o.checked_add(30 + ln + lx)?;
        if ln != name || body > co || z.get(o + 30..o + 30 + ln)? != cent_name {
            return None;
        }
        let end = body.checked_add(comp)?;
        if end > co {
            return None;
        }
        members.push(Member {
            offset: pfx + o,
            body: pfx + body,
            end: pfx + end,
            raw,
            method,
        });
        p = p.checked_add(46 + name + extra + comment)?;
        if p > cd_end {
            return None;
        }
    }
    if p != cd_end {
        return None;
    }
    members.sort_unstable_by_key(|m| m.offset);
    let mut cursor = pfx;
    for m in &members {
        if m.offset < cursor {
            return None;
        }
        // Allow data descriptor / alignment gap between previous member end and next local header (up to 64 KiB)
        if m.offset - cursor > 65536 {
            return None;
        }
        cursor = m.end;
    }
    if cursor > pfx + co {
        return None;
    }
    Some((pfx, members, pfx + co))
}

pub fn pack_zip4(
    d: &[u8],
    workers: usize,
    lean: &crate::codec::Codec,
    _full: &crate::codec::Codec,
    _strong: bool,
    _gate: Option<i32>,
) -> Option<Vec<u8>> {
    let (pfx, members, co_abs) = plan_zip4(d)?;
    let fast = std::env::var_os("ASYM_FAST_BWT").is_some()
        || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();

    // Parallel Deflate tokenization across all CPU cores!
    let def_ids: Vec<usize> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| m.method == 8 && (m.end - m.body) >= 64)
        .map(|(i, _)| i)
        .collect();
    let tok_res: Vec<std::sync::Mutex<Option<[Vec<u8>; 9]>>> = (0..members.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    if !def_ids.is_empty() {
        let next_d = std::sync::atomic::AtomicUsize::new(0);
        let nt = workers.max(1).min(def_ids.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let dids = &def_ids;
                let mref = &members;
                let tref = &tok_res;
                let nxt = &next_d;
                hs.push(sc.spawn(move || loop {
                    let qi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if qi >= dids.len() {
                        break;
                    }
                    let mi = dids[qi];
                    let m = mref[mi];
                    let body = &d[m.body..m.end];
                    if let Some((t, raw_out)) =
                        png::raw_deflate_tokens_lim(body, ZPD2_MAX_FILE, ZPD2_MAX_RAW, ZPD2_MAX_SUM)
                    {
                        if raw_out == m.raw {
                            *tref[mi].lock().unwrap() = Some(t);
                        }
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
    }

    let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
    var(&mut s[0], pfx);
    var(&mut s[0], members.len());
    s[1].extend_from_slice(&d[..pfx]);
    let mut media_jobs: Vec<(usize, usize, u8)> = Vec::new();
    let mut media_dedup: std::collections::HashMap<(u32, usize), Vec<usize>> =
        std::collections::HashMap::new();
    let mut verb_ranges: Vec<(usize, usize)> = Vec::new();
    let mut prev_end = pfx;

    for (mi, m) in members.iter().enumerate() {
        let pre_gap = m.offset - prev_end;
        let hdr_len = m.body - m.offset;
        let len = m.end - m.body;
        var(&mut s[0], pre_gap);
        var(&mut s[0], hdr_len);
        var(&mut s[0], len);
        var(&mut s[0], m.raw);
        s[1].extend_from_slice(&d[prev_end..m.body]);
        prev_end = m.end;
        let body = &d[m.body..m.end];

        if m.method == 0
            && len >= 4096
            && len <= (16 << 20)
            && (body.starts_with(b"\xff\xd8\xff") || body.starts_with(b"\x89PNG\r\n\x1a\n"))
        {
            let kind = if body.starts_with(b"\xff\xd8\xff") {
                2u8
            } else {
                3u8
            };
            let key = (image::crc(body), len);
            let mut dup_id = None;
            if let Some(cands) = media_dedup.get(&key) {
                for &cid in cands {
                    let (co, cl, _) = media_jobs[cid];
                    if cl == len && &d[co..co + cl] == body {
                        dup_id = Some(cid);
                        break;
                    }
                }
            }
            if let Some(cid) = dup_id {
                s[0].push(5);
                var(&mut s[0], cid);
            } else {
                let cid = media_jobs.len();
                s[0].push(kind);
                media_jobs.push((m.body, len, kind));
                media_dedup.entry(key).or_default().push(cid);
            }
        } else if m.method == 8 {
            if let Some(t) = tok_res[mi].lock().unwrap().take() {
                s[0].push(1);
                s[0].extend_from_slice(&t[1][6..8]);
                for i in 2..9 {
                    var(&mut s[0], t[i].len());
                    s[i + 1].extend_from_slice(&t[i]);
                }
            } else {
                s[0].push(4);
                verb_ranges.push((m.body, len));
            }
        } else {
            s[0].push(0);
            s[2].extend_from_slice(body);
        }
        if s.iter().any(|c| c.len() > ZPD2_MAX_FILE)
            || s.iter().map(Vec::len).sum::<usize>() > ZPD2_MAX_SUM
        {
            return None;
        }
    }
    // Tail: trailing data descriptor of last member + central directory + EOCD
    s[1].extend_from_slice(&d[prev_end..]);
    let _ = co_abs;
    if s[1].len() > ZPD2_MAX_FILE {
        return None;
    }

    // Compress all channel chunks + embedded media in ONE parallel pool!
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for l in 0..N {
        let len = s[l].len();
        if len == 0 {
            continue;
        }
        let nblk = len.div_ceil(16 << 20);
        let mut off = 0usize;
        for bi in 0..nblk {
            let rem = len - off;
            let left = nblk - bi;
            let ch = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            jobs.push((l, off, ch));
            off += ch;
        }
    }
    let nj = jobs.len();
    let nm = media_jobs.len();
    let total_work = nj + nm;
    let ch_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let med_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> =
        (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min(total_work.max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jref = &jobs;
            let mref = &media_jobs;
            let sref = &s;
            let cref = &ch_res;
            let oref = &med_res;
            let nxt = &next_i;
            hs.push(sc.spawn(move || {
                loop {
                    let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if wi >= total_work {
                        break;
                    }
                    if wi < nm {
                        let (off, len, kind) = mref[wi];
                        let sl = &d[off..off + len];
                        let mut best_m = 0u8;
                        let mut best = sl.to_vec();
                        if kind == 2 {
                            if let Some(z) =
                                image::encode_mode(sl, 2).or_else(|| image::encode_progressive(sl))
                            {
                                if z.len() < best.len() {
                                    best_m = 1;
                                    best = z;
                                }
                            }
                        } else if kind == 3 {
                            if let Some(z) = png::encode(sl) {
                                if z.len() < best.len() {
                                    best_m = 2;
                                    best = z;
                                }
                            }
                        }
                        *oref[wi].lock().unwrap() = Some((best_m, best));
                    } else {
                        let ji = wi - nm;
                        let (lid, off, len) = jref[ji];
                        let sl = &sref[lid][off..off + len];
                        let mut best_m = 0u8;
                        let mut best = sl.to_vec();
                        // Skip compressing high-entropy Deflate extra-bit channels (lid == 8 | 9) in fast mode for instant speed!
                        let nv_res = if fast {
                            if lid >= 8 {
                                Err("skip".into())
                            } else {
                                lean.pack_bwt(sl)
                            }
                        } else if lid <= 7 {
                            lean.pack_bwt(sl)
                        } else {
                            lean.pack_r12(sl)
                        };
                        if let Ok(nv) = nv_res {
                            if nv.len() < best.len() {
                                best_m = 2;
                                best = nv;
                            }
                        }
                        *cref[ji].lock().unwrap() = Some((best_m, best));
                    }
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(MAGIC4);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    for l in 0..N {
        out.extend_from_slice(&(s[l].len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&(nj as u32).to_le_bytes());
    for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
        let (m, bytes) = ch_res[ji].lock().unwrap().take()?;
        out.push(lid as u8);
        out.extend_from_slice(&(off as u32).to_le_bytes());
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&(nm as u32).to_le_bytes());
    for (mi, &(_, len, _)) in media_jobs.iter().enumerate() {
        let (m, bytes) = med_res[mi].lock().unwrap().take()?;
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.push(m);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&(verb_ranges.len() as u32).to_le_bytes());
    for &(vo, vl) in &verb_ranges {
        out.extend_from_slice(&(vl as u32).to_le_bytes());
        out.extend_from_slice(&d[vo..vo + vl]);
    }
    if out.len() >= d.len() {
        return None;
    }
    Some(out)
}

pub fn unpack_zip4(
    b: &[u8],
    expected: usize,
    workers: usize,
    lean: &crate::codec::Codec,
) -> R<Vec<u8>> {
    let hdr = 12 + N * 4 + 4;
    if b.len() < hdr || &b[..4] != MAGIC4 || expected < 64 || expected > ZPD2_MAX_FILE {
        return Err("ZPD4 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("ZPD4 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("ZPD4 crc")? as u32;
    let mut pos = 12usize;
    let mut lens = [0usize; N];
    let mut sum = 0usize;
    for l in 0..N {
        lens[l] = u32le(b, pos).ok_or("ZPD4 llen")?;
        pos += 4;
        sum = sum.checked_add(lens[l]).ok_or("ZPD4 ovf")?;
        if lens[l] > ZPD2_MAX_FILE || sum > ZPD2_MAX_SUM {
            return Err("ZPD4 cap".into());
        }
    }
    let nj = u32le(b, pos).ok_or("ZPD4 nj")?;
    pos += 4;
    if nj > 4096 {
        return Err("ZPD4 nj cap".into());
    }
    let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
    for _ in 0..nj {
        if pos + 14 > b.len() {
            return Err("ZPD4 jhdr trunc".into());
        }
        let lid = b[pos] as usize;
        let off = u32le(b, pos + 1).ok_or("ZPD4 off")?;
        let rl = u32le(b, pos + 5).ok_or("ZPD4 rl")?;
        let m = b[pos + 9];
        let cl = u32le(b, pos + 10).ok_or("ZPD4 cl")?;
        pos += 14;
        if lid >= N
            || rl > (16 << 20)
            || off.checked_add(rl).map_or(true, |e| e > lens[lid])
            || pos + cl > b.len()
            || (m != 0 && m != 2)
        {
            return Err("ZPD4 jbounds".into());
        }
        specs.push((lid, off, rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos + 4 > b.len() {
        return Err("ZPD4 nm trunc".into());
    }
    let nm = u32le(b, pos).ok_or("ZPD4 nm")?;
    pos += 4;
    if nm > 65535 {
        return Err("ZPD4 nm cap".into());
    }
    let mut mspecs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nm);
    for _ in 0..nm {
        if pos + 9 > b.len() {
            return Err("ZPD4 mhdr trunc".into());
        }
        let rl = u32le(b, pos).ok_or("ZPD4 mrl")?;
        let m = b[pos + 4];
        let cl = u32le(b, pos + 5).ok_or("ZPD4 mcl")?;
        pos += 9;
        if rl > (16 << 20) || pos + cl > b.len() || m > 2 {
            return Err("ZPD4 mbounds".into());
        }
        mspecs.push((rl, m, &b[pos..pos + cl]));
        pos += cl;
    }
    if pos + 4 > b.len() {
        return Err("ZPD4 nv trunc".into());
    }
    let nv = u32le(b, pos).ok_or("ZPD4 nv")?;
    pos += 4;
    if nv > 65535 {
        return Err("ZPD4 nv cap".into());
    }
    let mut vspecs: Vec<&[u8]> = Vec::with_capacity(nv);
    for _ in 0..nv {
        if pos + 4 > b.len() {
            return Err("ZPD4 vhdr trunc".into());
        }
        let vl = u32le(b, pos).ok_or("ZPD4 vl")?;
        pos += 4;
        if pos + vl > b.len() {
            return Err("ZPD4 vbounds".into());
        }
        vspecs.push(&b[pos..pos + vl]);
        pos += vl;
    }
    if pos != b.len() {
        return Err("ZPD4 trailing".into());
    }

    // Step 1: Decode channel chunks + embedded media in parallel!
    let total_work = nj + nm;
    let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
    let mdec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = std::sync::atomic::AtomicUsize::new(0);
    let nthreads = workers.max(1).min(total_work.max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let sref = &specs;
            let mref = &mspecs;
            let dref = &dec;
            let mdref = &mdec;
            let er = &err_slot;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                if er.lock().unwrap().is_some() {
                    break;
                }
                let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if wi >= total_work {
                    break;
                }
                if wi < nj {
                    let (_, _, rl, m, comp) = sref[wi];
                    let r = if m == 0 {
                        if comp.len() == rl {
                            Ok(comp.to_vec())
                        } else {
                            Err("ZPD4 raw len".into())
                        }
                    } else {
                        lean.decode(comp, rl)
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            *dref[wi].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("ZPD4 dec len".into());
                        }
                        Err(e) => {
                            *er.lock().unwrap() = Some(e);
                        }
                    }
                } else {
                    let mi = wi - nj;
                    let (rl, m, comp) = mref[mi];
                    let r = match m {
                        0 => {
                            if comp.len() == rl {
                                Ok(comp.to_vec())
                            } else {
                                Err("ZPD4 mraw len".into())
                            }
                        }
                        1 => image::decode(comp, rl),
                        2 => png::decode(comp, rl),
                        _ => Err("ZPD4 bad mmode".into()),
                    };
                    match r {
                        Ok(v) if v.len() == rl => {
                            *mdref[mi].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("ZPD4 mdec len".into());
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

    let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lens[l]]);
    let mut cov = [0usize; N];
    for (idx, &(lid, off, rl, _, _)) in specs.iter().enumerate() {
        let v = dec[idx].lock().unwrap().take().ok_or("ZPD4 missing")?;
        s[lid][off..off + rl].copy_from_slice(&v);
        cov[lid] += rl;
    }
    for l in 0..N {
        if cov[l] != lens[l] {
            return Err("ZPD4 coverage".into());
        }
    }
    let mut medias: Vec<Vec<u8>> = Vec::with_capacity(nm);
    for mi in 0..nm {
        medias.push(
            mdec[mi]
                .lock()
                .unwrap()
                .take()
                .ok_or("ZPD4 media missing")?,
        );
    }

    // Step 2: Parse member plan from s[0] and reconstruct Deflate streams IN PARALLEL across all cores!
    let mut spos = [0usize; N];
    let pfx = rv(&s[0], &mut spos[0]).ok_or("ZPD4 pfx")?;
    if pfx != 0 && pfx != 4 {
        return Err("ZPD4 pfx val".into());
    }
    let nmem = rv(&s[0], &mut spos[0]).ok_or("ZPD4 nmem")?;
    if nmem == 0 || nmem > 65535 {
        return Err("ZPD4 nmem cap".into());
    }
    let pfx_bytes = take(&s[1], &mut spos[1], pfx).ok_or("ZPD4 pfx bytes")?;

    enum BodyPlan<'a> {
        Raw(&'a [u8]),
        Deflate {
            len: usize,
            raw: usize,
            z2: [u8; 2],
            slices: [(usize, usize); 7],
        },
        Media(usize),
        Verb(usize),
    }
    struct MemPlan<'a> {
        pre_and_hdr: &'a [u8],
        body: BodyPlan<'a>,
    }
    let mut mplans: Vec<MemPlan> = Vec::with_capacity(nmem);
    let mut def_indices: Vec<usize> = Vec::new();
    let mut mi_cur = 0usize;
    let mut vi_cur = 0usize;

    for idx in 0..nmem {
        let pre_gap = rv(&s[0], &mut spos[0]).ok_or("ZPD4 pre_gap")?;
        let h = rv(&s[0], &mut spos[0]).ok_or("ZPD4 h")?;
        let len = rv(&s[0], &mut spos[0]).ok_or("ZPD4 mlen")?;
        let raw = rv(&s[0], &mut spos[0]).ok_or("ZPD4 mraw")?;
        if h < 30 {
            return Err("ZPD4 hdr<30".into());
        }
        let pre_and_hdr = take(
            &s[1],
            &mut spos[1],
            pre_gap.checked_add(h).ok_or("ZPD4 ph ovf")?,
        )
        .ok_or("ZPD4 ph")?;
        let mode = take(&s[0], &mut spos[0], 1).ok_or("ZPD4 mode")?[0];
        let body = match mode {
            0 => BodyPlan::Raw(take(&s[2], &mut spos[2], len).ok_or("ZPD4 raw body")?),
            1 => {
                let z2s = take(&s[0], &mut spos[0], 2).ok_or("ZPD4 z2")?;
                let mut slices = [(0usize, 0usize); 7];
                for i in 0..7 {
                    let sz = rv(&s[0], &mut spos[0]).ok_or("ZPD4 tsz")?;
                    let st = spos[i + 3];
                    let en = st.checked_add(sz).ok_or("ZPD4 ts ovf")?;
                    if en > s[i + 3].len() {
                        return Err("ZPD4 ts oob".into());
                    }
                    spos[i + 3] = en;
                    slices[i] = (st, en);
                }
                def_indices.push(idx);
                BodyPlan::Deflate {
                    len,
                    raw,
                    z2: [z2s[0], z2s[1]],
                    slices,
                }
            }
            2 | 3 => {
                let id = mi_cur;
                mi_cur += 1;
                if id >= medias.len() || medias[id].len() != len {
                    return Err("ZPD4 media id".into());
                }
                BodyPlan::Media(id)
            }
            4 => {
                let id = vi_cur;
                vi_cur += 1;
                if id >= vspecs.len() || vspecs[id].len() != len {
                    return Err("ZPD4 verb id".into());
                }
                BodyPlan::Verb(id)
            }
            5 => {
                let id = rv(&s[0], &mut spos[0]).ok_or("ZPD4 dup media id")?;
                if id >= mi_cur || id >= medias.len() || medias[id].len() != len {
                    return Err("ZPD4 dup media oob".into());
                }
                BodyPlan::Media(id)
            }
            _ => return Err("ZPD4 bad mode".into()),
        };
        mplans.push(MemPlan { pre_and_hdr, body });
    }
    if spos[0] != s[0].len()
        || (2..N).any(|i| spos[i] != s[i].len())
        || mi_cur != medias.len()
        || vi_cur != vspecs.len()
    {
        return Err("ZPD4 channel tail".into());
    }

    let def_out: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..def_indices.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let def_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    if !def_indices.is_empty() {
        let next_d = std::sync::atomic::AtomicUsize::new(0);
        let nt = workers.max(1).min(def_indices.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let dids = &def_indices;
                let mref = &mplans;
                let sref = &s;
                let dref = &def_out;
                let er = &def_err;
                let nxt = &next_d;
                hs.push(sc.spawn(move || loop {
                    if er.lock().unwrap().is_some() {
                        break;
                    }
                    let qi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if qi >= dids.len() {
                        break;
                    }
                    let mi = dids[qi];
                    if let BodyPlan::Deflate {
                        len,
                        raw,
                        z2,
                        slices,
                    } = mref[mi].body
                    {
                        let mut z = [0u8; 8];
                        z[6] = z2[0];
                        z[7] = z2[1];
                        let mut refs: [&[u8]; 9] = [&[]; 9];
                        refs[1] = &z;
                        for i in 0..7 {
                            refs[i + 2] = &sref[i + 3][slices[i].0..slices[i].1];
                        }
                        match png::raw_deflate_untoken_lim(&refs, len, ZPD2_MAX_RAW) {
                            Some((v, uncomp)) if v.len() == len && uncomp == raw => {
                                *dref[qi].lock().unwrap() = Some(v);
                            }
                            _ => {
                                *er.lock().unwrap() = Some("ZPD4 deflate untoken".into());
                            }
                        }
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
    }
    if let Some(e) = def_err.into_inner().unwrap() {
        return Err(e);
    }

    let mut out = Vec::with_capacity(expected);
    out.extend_from_slice(pfx_bytes);
    let mut di = 0usize;
    for mp in &mplans {
        out.extend_from_slice(mp.pre_and_hdr);
        match mp.body {
            BodyPlan::Raw(sl) => out.extend_from_slice(sl),
            BodyPlan::Deflate { .. } => {
                let v = def_out[di]
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or("ZPD4 def missing")?;
                di += 1;
                out.extend_from_slice(&v);
            }
            BodyPlan::Media(id) => out.extend_from_slice(&medias[id]),
            BodyPlan::Verb(id) => out.extend_from_slice(vspecs[id]),
        }
    }
    out.extend_from_slice(&s[1][spos[1]..]);
    if out.len() != expected {
        return Err("ZPD4 final len".into());
    }
    if image::crc(&out) != want_crc {
        return Err("ZPD4 CRC mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod zpd4_tests {
    use super::*;

    fn make_synthetic_jmod_dd() -> Vec<u8> {
        // Build a valid Java JMOD-prefixed ("JM\x01\x00") ZIP with 2 members:
        // Member 0: STORE with flags=0x0008 (data descriptor after body, zeroed local header sizes/crc)
        // Member 1: STORE with flags=0x0000
        let p0 = b"Hello JMOD data descriptor member! ".repeat(200);
        let p1 = b"Second member payload inside JMOD archive! ".repeat(200);
        let crc0 = image::crc(&p0);
        let crc1 = image::crc(&p1);
        let name0 = b"classes/TestA.class";
        let name1 = b"classes/TestB.class";
        let mut z = Vec::new();
        // Member 0 local header (flags = 8, crc/comp/raw = 0)
        let off0 = z.len();
        z.extend_from_slice(LOCAL);
        z.extend_from_slice(&20u16.to_le_bytes()); // ver
        z.extend_from_slice(&8u16.to_le_bytes()); // flags = data descriptor
        z.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        z.extend_from_slice(&0u32.to_le_bytes()); // time/date
        z.extend_from_slice(&0u32.to_le_bytes()); // crc = 0
        z.extend_from_slice(&0u32.to_le_bytes()); // comp = 0
        z.extend_from_slice(&0u32.to_le_bytes()); // raw = 0
        z.extend_from_slice(&(name0.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name0);
        z.extend_from_slice(&p0);
        // Data descriptor (16 bytes with PK\x07\x08 signature)
        z.extend_from_slice(b"PK\x07\x08");
        z.extend_from_slice(&crc0.to_le_bytes());
        z.extend_from_slice(&(p0.len() as u32).to_le_bytes());
        z.extend_from_slice(&(p0.len() as u32).to_le_bytes());
        // Member 1 local header (flags = 0)
        let off1 = z.len();
        z.extend_from_slice(LOCAL);
        z.extend_from_slice(&20u16.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(&crc1.to_le_bytes());
        z.extend_from_slice(&(p1.len() as u32).to_le_bytes());
        z.extend_from_slice(&(p1.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name1.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name1);
        z.extend_from_slice(&p1);
        // Central directory
        let cd_off = z.len();
        for (off, flags, crc, plen, nm) in [
            (off0, 8u16, crc0, p0.len(), name0.as_slice()),
            (off1, 0u16, crc1, p1.len(), name1.as_slice()),
        ] {
            z.extend_from_slice(CEN);
            z.extend_from_slice(&20u16.to_le_bytes());
            z.extend_from_slice(&20u16.to_le_bytes());
            z.extend_from_slice(&flags.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u32.to_le_bytes());
            z.extend_from_slice(&crc.to_le_bytes());
            z.extend_from_slice(&(plen as u32).to_le_bytes());
            z.extend_from_slice(&(plen as u32).to_le_bytes());
            z.extend_from_slice(&(nm.len() as u16).to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u32.to_le_bytes());
            z.extend_from_slice(&(off as u32).to_le_bytes());
            z.extend_from_slice(nm);
        }
        let cd_sz = z.len() - cd_off;
        // EOCD
        z.extend_from_slice(END);
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&2u16.to_le_bytes());
        z.extend_from_slice(&2u16.to_le_bytes());
        z.extend_from_slice(&(cd_sz as u32).to_le_bytes());
        z.extend_from_slice(&(cd_off as u32).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        let mut full = Vec::with_capacity(4 + z.len());
        full.extend_from_slice(JMOD_PFX);
        full.extend_from_slice(&z);
        full
    }

    #[test]
    fn zpd4_jmod_data_descriptor_roundtrip_and_tamper() {
        let raw = make_synthetic_jmod_dd();
        assert!(is_zip4_header(&raw));
        let (pfx, members, _) =
            plan_zip4(&raw).expect("plan_zip4 must accept JMOD + data descriptor");
        assert_eq!(pfx, 4);
        assert_eq!(members.len(), 2);
        let dll = crate::dll_default("asym7_fast.dll").expect("native codec");
        let lean = crate::codec::Codec::load(&dll).expect("lean codec");
        let packed =
            pack_zip4(&raw, 4, &lean, &lean, false, None).expect("pack_zip4 must compress");
        assert!(packed.starts_with(MAGIC4));
        assert!(packed.len() < raw.len());
        let unpacked = unpack_zip4(&packed, raw.len(), 4, &lean).expect("unpack_zip4 must succeed");
        assert_eq!(unpacked, raw);
        // 1-bit tamper in CRC must fail
        let mut bad = packed.clone();
        bad[8] ^= 1;
        assert!(unpack_zip4(&bad, raw.len(), 4, &lean).is_err());
    }
}
