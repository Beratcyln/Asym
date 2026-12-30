// ZLB1: Original 100% bit-exact lossless embedded Zlib stream recompressor.
// Targets Unreal Engine (.upk/.umap/.pak), Unity bundles, Git packfiles (.pack),
// Minecraft regions (.mca), and any binary container carrying embedded Zlib streams.
// Retains exact headers, gaps, Zlib CMF/FLG, and Adler-32 trailers in `meta` while
// re-tokenizing and jointly compressing all embedded Deflate streams in parallel.
use crate::{codec::Codec, image, png, R};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const MAGIC: &[u8; 4] = b"ZLB1";
pub const MAGIC2: &[u8; 4] = b"ZLB2";
const DUP_FLAG: usize = 0x8000_0000;
const MIN_ZLB: usize = 64 << 10;
const MAX_ZLB: usize = 128 << 20;
const MAX_STREAMS: usize = 16384;
const STREAM_CAP: usize = 8 << 20;
const STREAM_PIX_CAP: usize = 16 << 20;

#[inline]
fn u32le(d: &[u8], off: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(off..off.checked_add(4)?)?.try_into().ok()?) as usize)
}

#[inline]
fn is_zlib_pair(b0: u8, b1: u8) -> bool {
    b0 == 0x78
        && matches!(b1, 0x01 | 0x5e | 0x9c | 0xda)
        && ((b0 as u16) * 256 + (b1 as u16)) % 31 == 0
}

pub fn is_zlb_candidate_ext(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("");
    ext.eq_ignore_ascii_case("upk")
        || ext.eq_ignore_ascii_case("umap")
        || ext.eq_ignore_ascii_case("udk")
        || ext.eq_ignore_ascii_case("pak")
        || ext.eq_ignore_ascii_case("pack")
        || ext.eq_ignore_ascii_case("mca")
        || ext.eq_ignore_ascii_case("unity3d")
        || ext.eq_ignore_ascii_case("bundle")
        || ext.eq_ignore_ascii_case("swf")
        || ext.eq_ignore_ascii_case("mat")
}

/// Fast file-level check: reads up to first 256 KiB to verify at least one genuine Zlib Deflate stream exists.
pub fn has_zlib_file(p: &std::path::Path, size: u64) -> bool {
    if std::env::var_os("ASYM_FAST_PRESET").is_some() {
        return false;
    }
    if size < MIN_ZLB as u64 || size > MAX_ZLB as u64 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let take = (size as usize).min(256 << 10);
    let mut buf = vec![0u8; take];
    use std::io::Read;
    if f.read_exact(&mut buf).is_err() {
        return false;
    }
    if buf.starts_with(b"PK\x03\x04")
        || buf.starts_with(b"%PDF-")
        || buf.starts_with(b"\x89PNG\r\n\x1a\n")
        || buf.starts_with(b"\x1f\x8b")
        || buf.starts_with(b"MZ")
        || buf.starts_with(b"\x7fELF")
        || buf.starts_with(b"DDS ")
        || buf.starts_with(b"SQLite format 3\0")
    {
        return false;
    }
    quick_has_zlib(&buf)
}

/// Fast check: scans up to first 256 KiB to verify at least one genuine Zlib Deflate stream exists.
fn quick_has_zlib(d: &[u8]) -> bool {
    let scan_end = d.len().min(256 << 10);
    let mut i = 0usize;
    let mut tries = 0usize;
    while i + 20 < scan_end && tries < 64 {
        if is_zlib_pair(d[i], d[i + 1]) {
            tries += 1;
            let body_max = (d.len() - (i + 2)).min(512 << 10);
            if let Some((_, raw_out, consumed)) = png::raw_deflate_tokens_prefix(
                &d[i + 2..i + 2 + body_max],
                2 << 20,
                4 << 20,
                4 << 20,
            ) {
                if consumed >= 64 && raw_out >= 256 && i + 2 + consumed + 4 <= d.len() {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn zlb_quick_incompressible(s: &[u8], lean: &Codec) -> bool {
    if s.len() < 32768 {
        return false;
    }
    let w = 4096usize;
    let mut samp = Vec::with_capacity(w * 4);
    for i in 0..4 {
        let off = (s.len() - w) * i / 3;
        samp.extend_from_slice(&s[off..off + w]);
    }
    let mut hist = [0u32; 256];
    for &b in &samp {
        hist[b as usize] += 1;
    }
    let n = samp.len() as f64;
    let mut ent = 0.0f64;
    for &c in &hist {
        if c > 0 {
            let p = c as f64 / n;
            ent -= p * p.log2();
        }
    }
    if ent < 7.80 {
        return false;
    }
    match lean.pack_r12(&samp) {
        Ok(z) => z.len().saturating_mul(1000) >= samp.len().saturating_mul(985),
        Err(_) => true,
    }
}

struct FoundStream {
    body_off: usize,
    comp_len: usize,
    dup_of: Option<usize>,
    tokens: Option<[Vec<u8>; 9]>,
}

pub fn pack_zlb1(
    d: &[u8],
    name: &str,
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if d.len() < MIN_ZLB || d.len() > MAX_ZLB {
        return None;
    }
    // Skip formats already handled by dedicated filters (ZIP/PDF/PNG/GZIP/PE/ELF/DDS/SQLite)
    if d.starts_with(b"PK\x03\x04")
        || d.starts_with(b"%PDF-")
        || d.starts_with(b"\x89PNG\r\n\x1a\n")
        || d.starts_with(b"\x1f\x8b")
        || d.starts_with(b"MZ")
        || d.starts_with(b"\x7fELF")
        || d.starts_with(b"DDS ")
        || d.starts_with(b"SQLite format 3\0")
    {
        return None;
    }
    // Only scan known Zlib-bearing containers (Unreal 0x9E2A83C1, Git PACK, or known extensions)
    let known_magic = d.starts_with(b"\xc1\x83\x2a\x9e") || d.starts_with(b"PACK");
    if !known_magic && !is_zlb_candidate_ext(name) {
        return None;
    }
    if std::env::var_os("ASYM_FAST_PRESET").is_some() || !quick_has_zlib(d) {
        return None;
    }

    // Sequential scan finding non-overlapping valid embedded Zlib Deflate streams with exact-duplicate dedup!
    let mut found: Vec<FoundStream> = Vec::new();
    let mut dedup: std::collections::HashMap<(u32, usize), Vec<usize>> =
        std::collections::HashMap::new();
    let mut dup_count = 0usize;
    let mut covered = 0usize;
    let mut i = 0usize;
    while i + 20 < d.len() && found.len() < MAX_STREAMS {
        if is_zlib_pair(d[i], d[i + 1]) {
            let body_off = i + 2;
            let body_max = (d.len() - body_off).min(STREAM_CAP);
            if let Some((tokens, raw_out, consumed)) = png::raw_deflate_tokens_prefix(
                &d[body_off..body_off + body_max],
                STREAM_CAP,
                STREAM_PIX_CAP,
                STREAM_PIX_CAP,
            ) {
                if consumed >= 64 && raw_out >= 256 && body_off + consumed + 4 <= d.len() {
                    let body = &d[body_off..body_off + consumed];
                    let key = (image::crc(body), consumed);
                    let mut dup_of = None;
                    if let Some(cands) = dedup.get(&key) {
                        for &cid in cands {
                            let prev = &found[cid];
                            if prev.comp_len == consumed
                                && &d[prev.body_off..prev.body_off + consumed] == body
                            {
                                dup_of = Some(cid);
                                break;
                            }
                        }
                    }
                    covered += consumed;
                    let idx = found.len();
                    if let Some(orig) = dup_of {
                        dup_count += 1;
                        found.push(FoundStream {
                            body_off,
                            comp_len: consumed,
                            dup_of: Some(orig),
                            tokens: None,
                        });
                    } else {
                        dedup.entry(key).or_default().push(idx);
                        found.push(FoundStream {
                            body_off,
                            comp_len: consumed,
                            dup_of: None,
                            tokens: Some(tokens),
                        });
                    }
                    i = body_off + consumed + 4; // skip past Adler-32 trailer
                    continue;
                }
            }
        }
        i += 1;
    }

    // Require meaningful Zlib coverage (>= 25% of file)
    if found.is_empty() || covered.saturating_mul(4) < d.len() {
        return None;
    }

    // Build `meta` (all untouched bytes outside the raw Deflate bodies) + per-stream table + 8 concatenated token channels (s[1..9])
    let mut meta = Vec::with_capacity(d.len() - covered);
    let mut cursor = 0usize;
    let mut table = Vec::with_capacity(found.len() * 36);
    let mut channels: [Vec<u8>; 8] = std::array::from_fn(|_| Vec::new());
    for fs in &found {
        let gap = fs.body_off - cursor;
        meta.extend_from_slice(&d[cursor..fs.body_off]);
        cursor = fs.body_off + fs.comp_len;
        table.extend_from_slice(&(gap as u32).to_le_bytes());
        if let Some(orig) = fs.dup_of {
            table.extend_from_slice(&((fs.comp_len | DUP_FLAG) as u32).to_le_bytes());
            table.extend_from_slice(&(orig as u32).to_le_bytes());
            for _ in 0..6 {
                table.extend_from_slice(&0u32.to_le_bytes());
            }
            channels[0].push(0);
            channels[0].push(0);
        } else {
            let toks = fs.tokens.as_ref()?;
            table.extend_from_slice(&(fs.comp_len as u32).to_le_bytes());
            // s[1] is always 8 bytes, store pad_n/pad (last 2 bytes) in channel 0; s[2..9] in channels 1..8
            channels[0].push(toks[1][6]);
            channels[0].push(toks[1][7]);
            for c in 2..9 {
                let sl = &toks[c];
                table.extend_from_slice(&(sl.len() as u32).to_le_bytes());
                channels[c - 1].extend_from_slice(sl);
            }
        }
    }
    meta.extend_from_slice(&d[cursor..]);

    // Streams to compress in parallel: [meta, table, ch0..ch7] (10 streams total), chunked <= 8 MiB
    let mut all_streams: Vec<Vec<u8>> = Vec::with_capacity(10);
    all_streams.push(meta);
    all_streams.push(table);
    for ch in channels {
        all_streams.push(ch);
    }

    let fast = !strong || std::env::var_os("ASYM_FAST_BWT").is_some();
    let max_chunk = 8 << 20;
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for (si, st) in all_streams.iter().enumerate() {
        if st.is_empty() {
            continue;
        }
        let mut off = 0usize;
        while off < st.len() {
            let len = (st.len() - off).min(max_chunk);
            jobs.push((si, off, len));
            off += len;
        }
    }

    let next_j = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nt = workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let jref = &jobs;
            let sref = &all_streams;
            let rref = &results;
            let nxt = &next_j;
            hs.push(sc.spawn(move || loop {
                let ji = nxt.fetch_add(1, Ordering::Relaxed);
                if ji >= jref.len() {
                    break;
                }
                let (si, off, len) = jref[ji];
                let slice = &sref[si][off..off + len];
                let mut mode = 0u8;
                let mut best = slice.to_vec();
                // Extra-bit channels (si >= 8: lex/dex) are frequently pure noise; skip slow BWT when incompressible!
                let skip_bwt = si >= 8 && zlb_quick_incompressible(slice, lean);
                if slice.len() >= 64 && !skip_bwt {
                    let enc = if si <= 7 {
                        lean.pack_bwt(slice)
                    } else if fast {
                        lean.pack_r12(slice)
                    } else {
                        lean.pack(full, slice, strong, gate)
                    };
                    if let Ok(z) = enc {
                        // In fast/balanced mode require >= 1.5% savings so we never burn BWT unpack time for 0.2%
                        let req_pct = if fast { 985 } else { 995 };
                        if z.len().saturating_mul(1000) < best.len().saturating_mul(req_pct) {
                            mode = 1;
                            best = z;
                        }
                    }
                }
                *rref[ji].lock().unwrap() = Some((mode, best));
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(d.len());
    out.extend_from_slice(if dup_count > 0 { MAGIC2 } else { MAGIC });
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.extend_from_slice(&(found.len() as u32).to_le_bytes());
    out.extend_from_slice(&(jobs.len() as u16).to_le_bytes());
    for (ji, &(si, _, len)) in jobs.iter().enumerate() {
        let (mode, bytes) = results[ji].lock().unwrap().take()?;
        out.push(si as u8);
        out.push(mode);
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

pub fn unpack_zlb1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 18
        || (&b[..4] != MAGIC && &b[..4] != MAGIC2)
        || expected < MIN_ZLB
        || expected > MAX_ZLB
    {
        return Err("ZLB1 header".into());
    }
    let is_v2 = &b[..4] == MAGIC2;
    if u32le(b, 4) != Some(expected) {
        return Err("ZLB1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("ZLB1 crc")? as u32;
    let n_streams = u32le(b, 12).ok_or("ZLB1 nstreams")?;
    let n_jobs = u16::from_le_bytes([b[16], b[17]]) as usize;
    if n_streams == 0 || n_streams > MAX_STREAMS || n_jobs == 0 || n_jobs > 1024 {
        return Err("ZLB1 counts".into());
    }

    struct DecJob<'a> {
        si: usize,
        mode: u8,
        raw_len: usize,
        comp: &'a [u8],
    }
    let mut p = 18usize;
    let mut jobs: Vec<DecJob<'_>> = Vec::with_capacity(n_jobs);
    for _ in 0..n_jobs {
        if p + 10 > b.len() {
            return Err("ZLB1 job hdr trunc".into());
        }
        let si = b[p] as usize;
        let mode = b[p + 1];
        let raw_len = u32le(b, p + 2).ok_or("ZLB1 rlen")?;
        let comp_len = u32le(b, p + 6).ok_or("ZLB1 clen")?;
        p += 10;
        if si >= 10 || mode > 1 || raw_len == 0 || raw_len > (16 << 20) {
            return Err("ZLB1 job bounds".into());
        }
        let end = p.checked_add(comp_len).ok_or("ZLB1 comp ovf")?;
        let comp = b.get(p..end).ok_or("ZLB1 comp trunc")?;
        p = end;
        jobs.push(DecJob {
            si,
            mode,
            raw_len,
            comp,
        });
    }
    if p != b.len() {
        return Err("ZLB1 trailing bytes".into());
    }

    // 1. Decompress all stream chunks in parallel
    let next_j = AtomicUsize::new(0);
    let decs: Vec<std::sync::Mutex<Option<R<Vec<u8>>>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nt = workers.max(1).min(jobs.len().max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let jref = &jobs;
            let dref = &decs;
            let nxt = &next_j;
            hs.push(sc.spawn(move || loop {
                let ji = nxt.fetch_add(1, Ordering::Relaxed);
                if ji >= jref.len() {
                    break;
                }
                let job = &jref[ji];
                let res = match job.mode {
                    0 => {
                        if job.comp.len() == job.raw_len {
                            Ok(job.comp.to_vec())
                        } else {
                            Err("ZLB1 raw mismatch".into())
                        }
                    }
                    1 => lean.decode(job.comp, job.raw_len),
                    _ => Err("ZLB1 bad mode".into()),
                };
                *dref[ji].lock().unwrap() = Some(res);
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut all_streams: Vec<Vec<u8>> = vec![Vec::new(); 10];
    for (ji, job) in jobs.iter().enumerate() {
        let chunk = decs[ji]
            .lock()
            .unwrap()
            .take()
            .ok_or("ZLB1 missing chunk")??;
        all_streams[job.si].extend_from_slice(&chunk);
    }

    let meta = &all_streams[0];
    let table = &all_streams[1];
    let ch0 = &all_streams[2];
    if table.len() != n_streams * 36 || ch0.len() != n_streams * 2 {
        return Err("ZLB1 table/pad geometry".into());
    }

    // Pre-slice every stream's token channel bounds so untokenization runs 100% in parallel!
    struct UntokJob {
        gap: usize,
        comp_len: usize,
        dup_of: Option<usize>,
        pad_n: u8,
        pad_v: u8,
        ranges: [(usize, usize); 7],
    }
    let mut ut_jobs: Vec<UntokJob> = Vec::with_capacity(n_streams);
    let mut uniq_ids: Vec<usize> = Vec::with_capacity(n_streams);
    let mut cursors = [0usize; 7];
    for idx in 0..n_streams {
        let toff = idx * 36;
        let gap = u32le(table, toff).ok_or("ZLB1 gap")?;
        let raw_cl = u32le(table, toff + 4).ok_or("ZLB1 cl")?;
        if is_v2 && (raw_cl & DUP_FLAG) != 0 {
            let comp_len = raw_cl & !DUP_FLAG;
            let orig = u32le(table, toff + 8).ok_or("ZLB2 dup orig")?;
            if orig >= idx || ut_jobs[orig].dup_of.is_some() || ut_jobs[orig].comp_len != comp_len {
                return Err("ZLB2 dup bounds".into());
            }
            ut_jobs.push(UntokJob {
                gap,
                comp_len,
                dup_of: Some(orig),
                pad_n: 0,
                pad_v: 0,
                ranges: [(0, 0); 7],
            });
            continue;
        }
        let comp_len = raw_cl;
        let mut ranges = [(0usize, 0usize); 7];
        for c in 0..7 {
            let l = u32le(table, toff + 8 + c * 4).ok_or("ZLB1 chl")?;
            let start = cursors[c];
            let end = start.checked_add(l).ok_or("ZLB1 ch ovf")?;
            if end > all_streams[3 + c].len() {
                return Err("ZLB1 ch trunc".into());
            }
            ranges[c] = (start, end);
            cursors[c] = end;
        }
        uniq_ids.push(idx);
        ut_jobs.push(UntokJob {
            gap,
            comp_len,
            dup_of: None,
            pad_n: ch0[idx * 2],
            pad_v: ch0[idx * 2 + 1],
            ranges,
        });
    }
    for c in 0..7 {
        if cursors[c] != all_streams[3 + c].len() {
            return Err("ZLB1 ch trailing".into());
        }
    }

    // 2. Untokenize all unique Deflate streams in parallel!
    let next_u = AtomicUsize::new(0);
    let bodies: Vec<std::sync::Mutex<Option<R<Vec<u8>>>>> = (0..n_streams)
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nt2 = workers.max(1).min(uniq_ids.len().max(1));
    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt2);
        for _ in 0..nt2 {
            let uids = &uniq_ids;
            let uref = &ut_jobs;
            let sref = &all_streams;
            let bref = &bodies;
            let nxt = &next_u;
            hs.push(sc.spawn(move || loop {
                let qi = nxt.fetch_add(1, Ordering::Relaxed);
                if qi >= uids.len() {
                    break;
                }
                let idx = uids[qi];
                let j = &uref[idx];
                let s1 = [0u8, 0, 0, 0, 0, 0, j.pad_n, j.pad_v];
                let refs: [&[u8]; 9] = [
                    &[],
                    &s1,
                    &sref[3][j.ranges[0].0..j.ranges[0].1],
                    &sref[4][j.ranges[1].0..j.ranges[1].1],
                    &sref[5][j.ranges[2].0..j.ranges[2].1],
                    &sref[6][j.ranges[3].0..j.ranges[3].1],
                    &sref[7][j.ranges[4].0..j.ranges[4].1],
                    &sref[8][j.ranges[5].0..j.ranges[5].1],
                    &sref[9][j.ranges[6].0..j.ranges[6].1],
                ];
                let res = match png::raw_deflate_untoken_lim(&refs, j.comp_len, STREAM_PIX_CAP) {
                    Some((v, _)) if v.len() == j.comp_len => Ok(v),
                    _ => Err("ZLB1 untoken mismatch".into()),
                };
                *bref[idx].lock().unwrap() = Some(res);
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    // 3. Splice meta + exact reconstructed/deduped Deflate streams back into output
    let mut resolved: Vec<Option<Vec<u8>>> = (0..n_streams).map(|_| None).collect();
    for &idx in &uniq_ids {
        resolved[idx] = Some(
            bodies[idx]
                .lock()
                .unwrap()
                .take()
                .ok_or("ZLB1 missing body")??,
        );
    }
    let mut out = Vec::with_capacity(expected);
    let mut mp = 0usize;
    for (idx, j) in ut_jobs.iter().enumerate() {
        let end = mp.checked_add(j.gap).ok_or("ZLB1 meta ovf")?;
        let slice = meta.get(mp..end).ok_or("ZLB1 meta trunc")?;
        out.extend_from_slice(slice);
        mp = end;
        let src_idx = j.dup_of.unwrap_or(idx);
        let body = resolved[src_idx].as_deref().ok_or("ZLB2 missing body")?;
        out.extend_from_slice(body);
    }
    out.extend_from_slice(&meta[mp..]);
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("ZLB1 CRC mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod zlb2_tests {
    use super::*;

    #[test]
    fn zlb2_dedup_roundtrip_and_tamper() {
        // Build a synthetic UPK-prefixed buffer containing repeated embedded Zlib streams (stored Deflate blocks)
        let make_zlib = |payload: &[u8]| -> Vec<u8> {
            let mut z = vec![0x78u8, 0x01u8];
            let mut off = 0usize;
            while off < payload.len() {
                let take = (payload.len() - off).min(65535);
                let last = if off + take == payload.len() {
                    1u8
                } else {
                    0u8
                };
                z.push(last); // BFINAL + BTYPE=00
                z.extend_from_slice(&(take as u16).to_le_bytes());
                z.extend_from_slice(&(!(take as u16)).to_le_bytes());
                z.extend_from_slice(&payload[off..off + take]);
                off += take;
            }
            // Adler-32
            let (mut s1, mut s2) = (1u32, 0u32);
            for &b in payload {
                s1 = (s1 + b as u32) % 65521;
                s2 = (s2 + s1) % 65521;
            }
            z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
            z
        };
        let p1 = b"Repeated unreal game mesh vertex block 1234567890! ".repeat(600);
        let p2 = b"Unique shader constant buffer payload ABCDEFGHIJK! ".repeat(600);
        let z1 = make_zlib(&p1);
        let z2 = make_zlib(&p2);
        let mut raw = Vec::new();
        raw.extend_from_slice(b"\xc1\x83\x2a\x9e\x00\x00\x00\x00");
        raw.extend_from_slice(&z1);
        raw.extend_from_slice(b"GAP1");
        raw.extend_from_slice(&z2);
        raw.extend_from_slice(b"GAP2");
        raw.extend_from_slice(&z1); // exact duplicate of stream 0!
        raw.extend_from_slice(b"TAIL");

        let dll = crate::dll_default("asym7_fast.dll").expect("native codec");
        let lean = Codec::load(&dll).expect("lean");
        let packed = pack_zlb1(&raw, "test.upk", 4, &lean, &lean, false, None)
            .expect("pack_zlb1 must emit ZLB2");
        assert!(
            packed.starts_with(MAGIC2),
            "expected ZLB2 magic when duplicate streams exist"
        );
        assert!(packed.len() < raw.len());
        let unpacked = unpack_zlb1(&packed, raw.len(), 4, &lean).expect("unpack ZLB2");
        assert_eq!(unpacked, raw);
        let mut bad = packed.clone();
        bad[8] ^= 1;
        assert!(unpack_zlb1(&bad, raw.len(), 4, &lean).is_err());
    }
}
