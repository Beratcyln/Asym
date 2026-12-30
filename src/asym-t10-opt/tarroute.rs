// TAR1: Original 100% bit-exact lossless smart POSIX/GNU TAR container filter (mode=17).
// Separates 512-byte tar headers/padding into `meta`, recompresses embedded ZIP/JAR/PDF/JPEG/PNG/PE/ELF
// members with dedicated lossless codecs, groups remaining members by content type/extension,
// and compresses/decompresses all buckets and special members in parallel with full CRC32 verification.
use crate::{codec::Codec, filters, image, match9, pdfroute, peb2, png, ziproute, R};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const MAGIC: &[u8; 4] = b"TAR1";
const MIN_TAR: usize = 64 << 10;
const MAX_TAR: usize = 256 << 20;
const MAX_MEMBERS: usize = 65536;
const NUM_BUCKETS: usize = 8; // 0=meta, 1=table, 2=code, 3=web/xml, 4=text, 5=libs/bins, 6=packed/img, 7=other

#[inline]
fn u32le(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

#[inline]
fn u16le(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn parse_tar_num(field: &[u8]) -> Option<usize> {
    if field.is_empty() {
        return None;
    }
    // GNU base-256 binary extension
    if field[0] & 0x80 != 0 {
        let mut v = (field[0] & 0x7f) as u64;
        for &b in &field[1..] {
            v = v.checked_shl(8)?.checked_add(b as u64)?;
        }
        return usize::try_from(v).ok();
    }
    let mut v = 0u64;
    let mut started = false;
    for &b in field {
        if b == 0 || b == b' ' {
            if started {
                break;
            }
            continue;
        }
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        started = true;
        v = v.checked_mul(8)?.checked_add((b - b'0') as u64)?;
    }
    usize::try_from(v).ok()
}

fn verify_tar_header(blk: &[u8]) -> bool {
    if blk.len() < 512 {
        return false;
    }
    let Some(want) = parse_tar_num(&blk[148..156]) else {
        return false;
    };
    let mut unsigned_sum = 0usize;
    let mut signed_sum = 0isize;
    for (i, &b) in blk[..512].iter().enumerate() {
        let v = if (148..156).contains(&i) { b' ' } else { b };
        unsigned_sum += v as usize;
        signed_sum += (v as i8) as isize;
    }
    unsigned_sum == want || (signed_sum >= 0 && signed_sum as usize == want)
}

pub fn is_tar_header(d: &[u8]) -> bool {
    d.len() >= 1024
        && d.len() % 512 == 0
        && (&d[257..262] == b"ustar" || d[257..263] == [0; 6])
        && verify_tar_header(&d[..512])
}

pub fn is_tar_file(p: &Path, size: u64) -> bool {
    let sz = size as usize;
    if sz < MIN_TAR || sz > MAX_TAR || sz % 512 != 0 {
        return false;
    }
    let Ok(mut f) = File::open(p) else {
        return false;
    };
    let mut head = [0u8; 512];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    (&head[257..262] == b"ustar" || head[257..263] == [0; 6]) && verify_tar_header(&head)
}

struct TarMember {
    off: usize,
    len: usize,
    name: String,
    ext: String,
    bucket: u8,
}

fn classify_member(name: &str, data: &[u8]) -> (String, u8) {
    let base = name.rsplit('/').next().unwrap_or(name);
    let ext = match base.rsplit_once('.') {
        Some((_, e)) if e.len() <= 10 => e.to_ascii_lowercase(),
        _ => String::new(),
    };
    let bucket = match ext.as_str() {
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "rs" | "go" | "java" | "cs" | "py"
        | "pyi" | "pxd" | "pyx" | "pl" | "sh" | "s" | "asm" | "m" | "html" | "htm" | "sgml"
        | "xml" | "xul" | "dtd" | "rdf" | "css" | "js" | "ts" | "json" | "svg" | "xsl" | "xslt"
        | "txt" | "md" | "rst" | "yml" | "yaml" | "toml" | "bat" | "ps1" | "cmake"
        | "properties" | "ini" | "cfg" | "conf" | "man" | "1" | "2" | "3" | "4" | "5" | "6"
        | "7" | "8" | "tex" | "log" | "csv" | "tsv" | "po" | "in" | "am" | "ac" | "m4" => 2,
        "so" | "dll" | "exe" | "o" | "a" | "lib" | "dylib" | "xpt" | "bin" | "elf" | "wasm"
        | "class" => 5,
        "gif" | "png" | "jpg" | "jpeg" | "ico" | "bmp" | "zip" | "jar" | "gz" | "xz" | "bz2"
        | "pdf" | "ttf" | "otf" | "woff" => 6,
        _ => {
            if data.starts_with(b"\x7fELF")
                || data.starts_with(b"MZ")
                || data.starts_with(b"\x83\x01")
            {
                5
            } else if data.starts_with(b"PK\x03\x04")
                || data.starts_with(b"\x89PNG\r\n\x1a\n")
                || data.starts_with(b"\xff\xd8\xff")
                || data.starts_with(b"GIF8")
                || data.starts_with(b"%PDF-")
            {
                6
            } else if filters::textish(&data[..data.len().min(4096)]) {
                2
            } else {
                7
            }
        }
    };
    (ext, bucket)
}

fn parse_tar(d: &[u8]) -> Option<Vec<TarMember>> {
    if d.len() < MIN_TAR || d.len() > MAX_TAR || d.len() % 512 != 0 || !is_tar_header(d) {
        return None;
    }
    let mut members: Vec<TarMember> = Vec::new();
    let mut pos = 0usize;
    let mut total_payload = 0usize;
    let mut zero_run = 0usize;
    let mut pending_longname: Option<String> = None;
    while pos + 512 <= d.len() {
        let blk = &d[pos..pos + 512];
        if blk.iter().all(|&b| b == 0) {
            zero_run += 1;
            pos += 512;
            continue;
        }
        // Reject garbage after end-of-archive padding unless valid tar header continues
        if zero_run >= 2 && !verify_tar_header(blk) {
            return None;
        }
        zero_run = 0;
        if !verify_tar_header(blk) {
            return None;
        }
        let size = parse_tar_num(&blk[124..136])?;
        let typeflag = blk[156];
        let payload_off = pos + 512;
        let padded = size.checked_add(511)? & !511;
        let next_pos = payload_off.checked_add(padded)?;
        if next_pos > d.len() {
            return None;
        }
        if typeflag == b'L' && size > 0 && size <= 65536 {
            let raw_ln = &d[payload_off..payload_off + size];
            let lend = raw_ln.iter().position(|&b| b == 0).unwrap_or(raw_ln.len());
            pending_longname = Some(String::from_utf8_lossy(&raw_ln[..lend]).into_owned());
            pos = next_pos;
            continue;
        }
        if (typeflag == 0 || typeflag == b'0') && size > 0 {
            if members.len() >= MAX_MEMBERS {
                return None;
            }
            let name = if let Some(ln) = pending_longname.take() {
                ln
            } else {
                let nend = blk[..100].iter().position(|&b| b == 0).unwrap_or(100);
                let base_n = String::from_utf8_lossy(&blk[..nend]);
                let pend = blk[345..500].iter().position(|&b| b == 0).unwrap_or(155);
                if pend > 0 && &blk[257..262] == b"ustar" {
                    format!(
                        "{}/{}",
                        String::from_utf8_lossy(&blk[345..345 + pend]),
                        base_n
                    )
                } else {
                    base_n.into_owned()
                }
            };
            let (ext, bucket) = classify_member(&name, &d[payload_off..payload_off + size]);
            total_payload += size;
            members.push(TarMember {
                off: payload_off,
                len: size,
                name,
                ext,
                bucket,
            });
        }
        pos = next_pos;
    }
    // Require meaningful regular-file tar payload (>= 4 files and >= 50% of archive)
    if members.len() < 4 || total_payload.saturating_mul(2) < d.len() {
        return None;
    }
    Some(members)
}

struct EncJob {
    kind: u8,     // 0 = bucket chunk, 1 = special member
    sub_id: u8,   // bucket id (0..7) or special codec id (1..7)
    enc_mode: u8, // 0=raw, 1=LZM9_start, 2=native29, 3=LZM9_cont
    raw_len: usize,
    bytes: Vec<u8>,
}

fn try_special_member(
    slice: &[u8],
    name: &str,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<(u8, Vec<u8>)> {
    let n = slice.len();
    if n < 4096 || n > (64 << 20) {
        return None;
    }
    let res: Option<(u8, Vec<u8>)> = if slice.starts_with(b"PK\x03\x04") {
        if n >= 65536 {
            ziproute::pack_zip3(slice, 1, lean, full, strong, gate).map(|v| (1u8, v))
        } else {
            ziproute::encode(slice).map(|v| (2u8, v))
        }
    } else if slice.starts_with(b"%PDF-") {
        if n >= 65536 {
            pdfroute::pack_pdf2(slice, 1, lean, full, strong, gate).map(|v| (3u8, v))
        } else {
            pdfroute::encode(slice).map(|v| (4u8, v))
        }
    } else if slice.starts_with(b"\xff\xd8\xff") {
        image::encode(slice).map(|v| (5u8, v))
    } else if slice.starts_with(b"\x89PNG\r\n\x1a\n") {
        png::encode(slice).map(|v| (6u8, v))
    } else if n >= (1 << 20) && (slice.starts_with(b"MZ") || slice.starts_with(b"\x7fELF")) {
        peb2::pack_bytes_to_apeb2(
            slice, name, 1, lean, full, strong, gate, 2, 1, 16384, 10, 10,
        )
        .ok()
        .map(|v| (7u8, v))
    } else {
        None
    };
    if let Some((cid, v)) = res {
        if v.len().saturating_mul(100) < n.saturating_mul(98) {
            return Some((cid, v));
        }
    }
    None
}

pub fn pack_tar1(
    d: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let members = parse_tar(d)?;
    let n_members = members.len();
    let fast = !strong && std::env::var_os("ASYM_FAST_BWT").is_some();

    // 1. Identify candidate special embedded members (ZIP/JAR/PDF/JPG/PNG/PE/ELF) & encode in parallel
    let spec_cands: Vec<usize> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let sl = &d[m.off..m.off + m.len];
            m.len >= 4096
                && (sl.starts_with(b"PK\x03\x04")
                    || sl.starts_with(b"%PDF-")
                    || sl.starts_with(b"\xff\xd8\xff")
                    || sl.starts_with(b"\x89PNG\r\n\x1a\n")
                    || (m.len >= (1 << 20)
                        && (sl.starts_with(b"MZ") || sl.starts_with(b"\x7fELF"))))
        })
        .map(|(i, _)| i)
        .collect();

    let spec_out: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..spec_cands.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    if !spec_cands.is_empty() {
        let next_s = AtomicUsize::new(0);
        let nt = workers.max(1).min(spec_cands.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let cref = &spec_cands;
                let mref = &members;
                let oref = &spec_out;
                let nxt = &next_s;
                hs.push(sc.spawn(move || loop {
                    let si = nxt.fetch_add(1, Ordering::Relaxed);
                    if si >= cref.len() {
                        break;
                    }
                    let mi = cref[si];
                    let m = &mref[mi];
                    let sl = &d[m.off..m.off + m.len];
                    if let Some(res) = try_special_member(sl, &m.name, lean, full, strong, gate) {
                        *oref[si].lock().unwrap() = Some(res);
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
    }

    let mut is_special: Vec<Option<(u8, Vec<u8>)>> = (0..n_members).map(|_| None).collect();
    for (si, &mi) in spec_cands.iter().enumerate() {
        is_special[mi] = spec_out[si].lock().unwrap().take();
    }

    // 2. Build `meta` (untouched headers/padding) and sort non-special members inside buckets 2..8
    let mut meta = Vec::with_capacity(n_members * 512 + 4096);
    let mut gaps = Vec::with_capacity(n_members);
    let mut cursor = 0usize;
    let mut bucket_members: [Vec<usize>; NUM_BUCKETS] = std::array::from_fn(|_| Vec::new());
    for (mi, m) in members.iter().enumerate() {
        gaps.push(m.off - cursor);
        meta.extend_from_slice(&d[cursor..m.off]);
        cursor = m.off + m.len;
        if is_special[mi].is_none() {
            bucket_members[m.bucket as usize].push(mi);
        }
    }
    meta.extend_from_slice(&d[cursor..]);

    // Sort members inside each bucket by (ext, basename) for maximum locality!
    let mut placement = vec![255u8; n_members];
    let mut bucket_off = vec![0u32; n_members];
    let mut buckets: [Vec<u8>; NUM_BUCKETS] = std::array::from_fn(|_| Vec::new());
    buckets[0] = meta;
    for b in 2..NUM_BUCKETS {
        bucket_members[b].sort_by(|&a, &c| {
            let ma = &members[a];
            let mc = &members[c];
            let (da, ba) = ma.name.rsplit_once('/').unwrap_or(("", &ma.name));
            let (dc, bc) = mc.name.rsplit_once('/').unwrap_or(("", &mc.name));
            ma.ext
                .cmp(&mc.ext)
                .then(da.cmp(dc))
                .then(ba.cmp(bc))
                .then(a.cmp(&c))
        });
        let total_b: usize = bucket_members[b].iter().map(|&i| members[i].len).sum();
        let mut buf = Vec::with_capacity(total_b);
        for &mi in &bucket_members[b] {
            let m = &members[mi];
            placement[mi] = b as u8;
            bucket_off[mi] = buf.len() as u32;
            buf.extend_from_slice(&d[m.off..m.off + m.len]);
        }
        buckets[b] = buf;
    }

    // Serialize member reconstruction table into bucket 1 (13 bytes per member)
    let mut table = Vec::with_capacity(n_members * 13);
    let mut special_jobs: Vec<EncJob> = Vec::new();
    for (mi, m) in members.iter().enumerate() {
        table.extend_from_slice(&(gaps[mi] as u32).to_le_bytes());
        table.extend_from_slice(&(m.len as u32).to_le_bytes());
        if let Some((cid, bytes)) = is_special[mi].take() {
            table.push(255u8);
            table.extend_from_slice(&(special_jobs.len() as u32).to_le_bytes());
            special_jobs.push(EncJob {
                kind: 1,
                sub_id: cid,
                enc_mode: 0,
                raw_len: m.len,
                bytes,
            });
        } else {
            table.push(placement[mi]);
            table.extend_from_slice(&bucket_off[mi].to_le_bytes());
        }
    }
    buckets[1] = table;

    // 3. Plan parallel compression tasks across buckets 0..8
    // Large binary bucket (bucket 5, > 8 MiB) uses chained persistent-finder LZM9+DP (with BWT comparison),
    // split into 2 parallel groups in Balanced mode or 1 continuous group (<= 64 MiB) in Max mode!
    enum PlanTask {
        BwtChunk {
            bucket: u8,
            off: usize,
            len: usize,
        },
        LzGroup {
            bucket: u8,
            off: usize,
            len: usize,
            hc: usize,
            use_dp: bool,
        },
    }
    let mut tasks: Vec<PlanTask> = Vec::new();
    for b in 0..NUM_BUCKETS {
        let len = buckets[b].len();
        if len == 0 {
            continue;
        }
        if b == 5 && len > (8 << 20) {
            let max_g = if fast { 12 << 20 } else { 32 << 20 };
            let ng = if fast {
                len.div_ceil(max_g).max(2).min(workers.max(2).min(8))
            } else {
                len.div_ceil(max_g).max(1).min(workers.max(1).min(4))
            };
            let hc = if fast { 12 } else { 12 };
            let use_dp = !fast;
            let mut off = 0usize;
            for gi in 0..ng {
                let rem = len - off;
                let left = ng - gi;
                let ch = if left == 1 {
                    rem
                } else {
                    (rem + left - 1) / left
                };
                tasks.push(PlanTask::LzGroup {
                    bucket: b as u8,
                    off,
                    len: ch,
                    hc,
                    use_dp,
                });
                off += ch;
            }
        } else {
            let bwt_blk = if !fast || (b == 2 && len >= (32 << 20)) {
                16 << 20
            } else {
                8 << 20
            };
            let mut off = 0usize;
            while off < len {
                let ch = (len - off).min(bwt_blk);
                tasks.push(PlanTask::BwtChunk {
                    bucket: b as u8,
                    off,
                    len: ch,
                });
                off += ch;
            }
        }
    }

    // Run largest tasks first in parallel across workers
    let mut order: Vec<usize> = (0..tasks.len()).collect();
    order.sort_by(|&a, &b| {
        let la = match tasks[a] {
            PlanTask::BwtChunk { len, .. } | PlanTask::LzGroup { len, .. } => len,
        };
        let lb = match tasks[b] {
            PlanTask::BwtChunk { len, .. } | PlanTask::LzGroup { len, .. } => len,
        };
        lb.cmp(&la)
    });

    let task_res: Vec<std::sync::Mutex<Option<Vec<EncJob>>>> = (0..tasks.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let next_t = AtomicUsize::new(0);
    let nt = workers.max(1).min(tasks.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let tref = &tasks;
            let oref = &order;
            let bref = &buckets;
            let rref = &task_res;
            let nxt = &next_t;
            hs.push(sc.spawn(move || loop {
                let oi = nxt.fetch_add(1, Ordering::Relaxed);
                if oi >= oref.len() {
                    break;
                }
                let ti = oref[oi];
                let produced: Vec<EncJob> = match tref[ti] {
                    PlanTask::BwtChunk { bucket, off, len } => {
                        let sl = &bref[bucket as usize][off..off + len];
                        let mut enc_mode = 0u8;
                        let mut best = sl.to_vec();
                        if sl.len() >= 64 {
                            let nv = if fast {
                                lean.pack_r12(sl)
                            } else {
                                lean.pack(full, sl, strong, gate)
                            };
                            if let Ok(v) = nv {
                                if v.len() < best.len() {
                                    enc_mode = 2;
                                    best = v;
                                }
                            }
                        }
                        vec![EncJob {
                            kind: 0,
                            sub_id: bucket,
                            enc_mode,
                            raw_len: len,
                            bytes: best,
                        }]
                    }
                    PlanTask::LzGroup {
                        bucket,
                        off,
                        len,
                        hc,
                        use_dp,
                    } => {
                        let sl = &bref[bucket as usize][off..off + len];
                        let chain =
                            match9::encode_group_chain_dp(sl, 16 << 20, hc, 135, use_dp, |b| {
                                if fast {
                                    lean.pack_r12(b).ok()
                                } else {
                                    lean.pack(full, b, strong, gate).ok()
                                }
                            });
                        let mut out_jobs = Vec::with_capacity(chain.len());
                        let mut boff = 0usize;
                        for (bi, (blen, lzm)) in chain.into_iter().enumerate() {
                            let bsl = &sl[boff..boff + blen];
                            boff += blen;
                            let mut em = 0u8;
                            let mut best = bsl.to_vec();
                            if let Some(v) = lzm {
                                if v.len() < best.len() {
                                    em = if bi == 0 { 1 } else { 3 };
                                    best = v;
                                }
                            }
                            if best.len().saturating_mul(100)
                                > blen.saturating_mul(if fast { 42 } else { 36 })
                                && blen <= (16 << 20)
                            {
                                let nv = if fast {
                                    lean.pack_r12(bsl)
                                } else {
                                    lean.pack(full, bsl, strong, gate)
                                };
                                if let Ok(v) = nv {
                                    if v.len() < best.len() {
                                        em = 2;
                                        best = v;
                                    }
                                }
                            }
                            out_jobs.push(EncJob {
                                kind: 0,
                                sub_id: bucket,
                                enc_mode: em,
                                raw_len: blen,
                                bytes: best,
                            });
                        }
                        out_jobs
                    }
                };
                *rref[ti].lock().unwrap() = Some(produced);
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    // Collect bucket jobs in exact task order, followed by special jobs
    let mut all_jobs: Vec<EncJob> = Vec::new();
    for ti in 0..tasks.len() {
        let v = task_res[ti].lock().unwrap().take()?;
        all_jobs.extend(v);
    }
    let n_special = special_jobs.len();
    all_jobs.extend(special_jobs);
    if all_jobs.len() > u16::MAX as usize {
        return None;
    }

    let mut out = Vec::with_capacity(d.len() / 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&image::crc(d).to_le_bytes());
    out.extend_from_slice(&(n_members as u32).to_le_bytes());
    out.extend_from_slice(&(n_special as u32).to_le_bytes());
    out.extend_from_slice(&(NUM_BUCKETS as u16).to_le_bytes());
    out.extend_from_slice(&(all_jobs.len() as u16).to_le_bytes());
    for job in all_jobs {
        out.push(job.kind);
        out.push(job.sub_id);
        out.push(job.enc_mode);
        out.extend_from_slice(&(job.raw_len as u32).to_le_bytes());
        out.extend_from_slice(&(job.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&job.bytes);
        if out.len() >= d.len() {
            return None;
        }
    }
    Some(out)
}

enum ReadyT {
    Bytes(Vec<u8>),
    Prepared(match9::PreparedMatch),
}

pub fn unpack_tar1(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    if b.len() < 24 || &b[..4] != MAGIC || expected < MIN_TAR || expected > MAX_TAR {
        return Err("TAR1 header".into());
    }
    if u32le(b, 4) != Some(expected) {
        return Err("TAR1 len".into());
    }
    let want_crc = u32le(b, 8).ok_or("TAR1 crc")? as u32;
    let n_members = u32le(b, 12).ok_or("TAR1 nmembers")?;
    let n_special = u32le(b, 16).ok_or("TAR1 nspec")?;
    let n_buckets = u16le(b, 20).ok_or("TAR1 nbuckets")?;
    let n_jobs = u16le(b, 22).ok_or("TAR1 njobs")?;
    if n_members == 0 || n_members > MAX_MEMBERS || n_buckets != NUM_BUCKETS || n_jobs == 0 {
        return Err("TAR1 counts".into());
    }

    struct DecJob<'a> {
        kind: u8,
        sub_id: u8,
        enc_mode: u8,
        raw_len: usize,
        comp: &'a [u8],
    }
    let mut p = 24usize;
    let mut jobs: Vec<DecJob<'_>> = Vec::with_capacity(n_jobs);
    for _ in 0..n_jobs {
        if p + 11 > b.len() {
            return Err("TAR1 job hdr trunc".into());
        }
        let kind = b[p];
        let sub_id = b[p + 1];
        let enc_mode = b[p + 2];
        let raw_len = u32le(b, p + 3).ok_or("TAR1 rlen")?;
        let comp_len = u32le(b, p + 7).ok_or("TAR1 clen")?;
        p += 11;
        if kind > 1
            || raw_len == 0
            || raw_len > MAX_TAR
            || p.checked_add(comp_len).map_or(true, |e| e > b.len())
        {
            return Err("TAR1 job bounds".into());
        }
        if kind == 0 && (sub_id as usize >= NUM_BUCKETS || enc_mode > 3) {
            return Err("TAR1 bucket mode".into());
        }
        if kind == 1 && (sub_id == 0 || sub_id > 7) {
            return Err("TAR1 special codec".into());
        }
        jobs.push(DecJob {
            kind,
            sub_id,
            enc_mode,
            raw_len,
            comp: &b[p..p + comp_len],
        });
        p += comp_len;
    }
    if p != b.len() {
        return Err("TAR1 trailing bytes".into());
    }

    // 1. Decode/prepare all independent jobs in parallel across workers!
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &c| jobs[c].raw_len.cmp(&jobs[a].raw_len));
    let ready: Vec<std::sync::Mutex<Option<ReadyT>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let next_i = AtomicUsize::new(0);
    let nt = workers.max(1).min(jobs.len());

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nt);
        for _ in 0..nt {
            let jref = &jobs;
            let oref = &order;
            let rref = &ready;
            let er = &err_slot;
            let nxt = &next_i;
            hs.push(sc.spawn(move || loop {
                if er.lock().unwrap().is_some() {
                    break;
                }
                let oi = nxt.fetch_add(1, Ordering::Relaxed);
                if oi >= oref.len() {
                    break;
                }
                let ji = oref[oi];
                let job = &jref[ji];
                let res: R<ReadyT> = if job.kind == 0 {
                    match job.enc_mode {
                        0 => {
                            if job.comp.len() == job.raw_len {
                                Ok(ReadyT::Bytes(job.comp.to_vec()))
                            } else {
                                Err("TAR1 raw mismatch".into())
                            }
                        }
                        1 => match9::decode_fast_with(job.comp, job.raw_len, &[], |c, k| {
                            lean.decode(c, k)
                        })
                        .map(ReadyT::Bytes),
                        2 => lean.decode(job.comp, job.raw_len).map(ReadyT::Bytes),
                        3 => match9::prepare_with(job.comp, job.raw_len, |c, k| lean.decode(c, k))
                            .map(ReadyT::Prepared),
                        _ => Err("TAR1 bad enc_mode".into()),
                    }
                } else {
                    match job.sub_id {
                        1 => {
                            ziproute::unpack_zip3(job.comp, job.raw_len, 1, lean).map(ReadyT::Bytes)
                        }
                        2 => ziproute::decode(job.comp, job.raw_len).map(ReadyT::Bytes),
                        3 => {
                            pdfroute::unpack_pdf2(job.comp, job.raw_len, 1, lean).map(ReadyT::Bytes)
                        }
                        4 => pdfroute::decode(job.comp, job.raw_len).map(ReadyT::Bytes),
                        5 => image::decode(job.comp, job.raw_len).map(ReadyT::Bytes),
                        6 => png::decode(job.comp, job.raw_len).map(ReadyT::Bytes),
                        7 => peb2::unpack_apeb2_to_bytes(job.comp, job.raw_len, 1, lean, false)
                            .map(ReadyT::Bytes),
                        _ => Err("TAR1 bad special codec".into()),
                    }
                };
                match res {
                    Ok(item) => *rref[ji].lock().unwrap() = Some(item),
                    Err(e) => *er.lock().unwrap() = Some(e),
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

    // 2. Assemble buckets (replaying any chained LZM9 groups) & collect special members
    let mut buckets: [Vec<u8>; NUM_BUCKETS] = std::array::from_fn(|_| Vec::new());
    let mut group_starts = [0usize; NUM_BUCKETS];
    let mut specials: Vec<Vec<u8>> = Vec::with_capacity(n_special);

    for (ji, job) in jobs.iter().enumerate() {
        let item = ready[ji].lock().unwrap().take().ok_or("TAR1 missing job")?;
        if job.kind == 0 {
            let bi = job.sub_id as usize;
            if job.enc_mode == 1 {
                group_starts[bi] = buckets[bi].len();
            }
            match item {
                ReadyT::Bytes(v) => {
                    if v.len() != job.raw_len {
                        return Err("TAR1 dec len".into());
                    }
                    buckets[bi].extend_from_slice(&v);
                }
                ReadyT::Prepared(pm) => {
                    let dec = match9::finish_prepared(pm, &buckets[bi][group_starts[bi]..])?;
                    if dec.len() != job.raw_len {
                        return Err("TAR1 chain dec len".into());
                    }
                    buckets[bi].extend_from_slice(&dec);
                }
            }
        } else {
            match item {
                ReadyT::Bytes(v) => {
                    if v.len() != job.raw_len {
                        return Err("TAR1 spec len".into());
                    }
                    specials.push(v);
                }
                ReadyT::Prepared(_) => return Err("TAR1 unexpected prepared special".into()),
            }
        }
    }
    if specials.len() != n_special {
        return Err("TAR1 special count".into());
    }

    // 3. Splice `meta` + members back in exact original byte order and verify CRC32!
    let meta = &buckets[0];
    let table = &buckets[1];
    if table.len() != n_members * 13 {
        return Err("TAR1 table len".into());
    }
    let mut out = Vec::with_capacity(expected);
    let mut mp = 0usize;
    for mi in 0..n_members {
        let toff = mi * 13;
        let gap = u32le(table, toff).ok_or("TAR1 gap")?;
        let mlen = u32le(table, toff + 4).ok_or("TAR1 mlen")?;
        let place = table[toff + 8];
        let boff = u32le(table, toff + 9).ok_or("TAR1 boff")?;

        let mend = mp.checked_add(gap).ok_or("TAR1 meta ovf")?;
        let msl = meta.get(mp..mend).ok_or("TAR1 meta trunc")?;
        out.extend_from_slice(msl);
        mp = mend;

        if place == 255 {
            let sp = specials.get(boff).ok_or("TAR1 spec idx")?;
            if sp.len() != mlen {
                return Err("TAR1 spec member len".into());
            }
            out.extend_from_slice(sp);
        } else {
            let bi = place as usize;
            if bi < 2 || bi >= NUM_BUCKETS {
                return Err("TAR1 bad bucket idx".into());
            }
            let bend = boff.checked_add(mlen).ok_or("TAR1 boff ovf")?;
            let bsl = buckets[bi].get(boff..bend).ok_or("TAR1 bucket trunc")?;
            out.extend_from_slice(bsl);
        }
    }
    out.extend_from_slice(&meta[mp..]);
    if out.len() != expected || image::crc(&out) != want_crc {
        return Err("TAR1 CRC mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tar_header(name: &str, size: usize) -> [u8; 512] {
        let mut h = [0u8; 512];
        let nb = name.as_bytes();
        h[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        let sz_s = format!("{:011o}\0", size);
        h[124..136].copy_from_slice(sz_s.as_bytes());
        h[136..148].copy_from_slice(b"14000000000\0");
        h[148..156].copy_from_slice(b"        ");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: usize = h.iter().map(|&b| b as usize).sum();
        let chk = format!("{:06o}\0 ", sum);
        h[148..156].copy_from_slice(chk.as_bytes());
        h
    }

    #[test]
    fn parse_synthetic_tar_exact() {
        let mut tar = Vec::new();
        for i in 0..6 {
            let body = format!("int func_{i}(int x) {{ return x + {i}; }}\n").repeat(400);
            tar.extend_from_slice(&make_tar_header(&format!("src/file_{i}.c"), body.len()));
            tar.extend_from_slice(body.as_bytes());
            let pad = (512 - (body.len() % 512)) % 512;
            tar.extend(std::iter::repeat(0u8).take(pad));
        }
        tar.extend(std::iter::repeat(0u8).take(1024));
        assert!(is_tar_header(&tar));
        let ms = parse_tar(&tar).expect("valid tar");
        assert_eq!(ms.len(), 6);
        assert!(ms.iter().all(|m| m.bucket == 2));
    }
}
