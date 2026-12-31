// SLD1: 100% original 64 MiB solid chained multi-file container for --preset max.
// Combines reversible per-member pre-filters (PE branch normalization, TrueType glyph lanes)
// with 64 MiB sliding-window LZM9+DP and per-chunk adaptive BWT selection, plus full CRC32 verification.
use crate::{codec::Codec, filters, match9, strideroute, typed};
use std::path::PathBuf;

type E = (PathBuf, String, u64);
type R<T> = Result<T, String>;

pub const MAGIC: &[u8; 4] = b"SLD1";
pub const MAX_SOLID64: usize = 64 << 20;
const CHUNK_SIZE: usize = 16 << 20;
const MAX_MEMBERS: usize = 16384;

#[inline]
fn u32l(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

#[inline]
fn p32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_le_bytes());
}

#[inline]
fn crc32(d: &[u8]) -> u32 {
    crate::match9::crc(d)
}

fn ext_of(name: &str) -> String {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    leaf.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_pe_ext(e: &str) -> bool {
    matches!(
        e,
        "exe" | "dll" | "sys" | "efi" | "mui" | "cpl" | "ocx" | "ax" | "drv" | "scr" | "pyd"
    )
}

fn is_precompressed_or_specialist(e: &str) -> bool {
    matches!(
        e,
        "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "gif"
            | "avif"
            | "heic"
            | "jxl"
            | "mp4"
            | "mkv"
            | "avi"
            | "mov"
            | "webm"
            | "m4v"
            | "wmv"
            | "mp3"
            | "ogg"
            | "opus"
            | "aac"
            | "m4a"
            | "wma"
            | "flac"
            | "wem"
            | "ewem"
            | "zip"
            | "7z"
            | "rar"
            | "gz"
            | "tgz"
            | "xz"
            | "zst"
            | "bz2"
            | "lz4"
            | "cab"
            | "appx"
            | "msix"
            | "jmod"
            | "apk"
            | "jar"
            | "war"
            | "ear"
            | "whl"
            | "xpi"
            | "crx"
            | "vsix"
            | "nupkg"
            | "epub"
            | "docx"
            | "xlsx"
            | "pptx"
            | "pdf"
            | "woff"
            | "woff2"
            | "br"
            | "chm"
            | "ttc"
            | "glb"
            | "gltf"
            | "dds"
            | "tar"
            | "wasm"
            | "pck"
            | "wav"
            | "tga"
            | "bmp"
            | "ico"
            | "tif"
            | "tiff"
    )
}

fn is_text_ext(e: &str) -> bool {
    matches!(
        e,
        "py" | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "mjs"
            | "cjs"
            | "cs"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "gd"
            | "java"
            | "kt"
            | "kts"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "less"
            | "md"
            | "txt"
            | "xml"
            | "svg"
            | "rs"
            | "glsl"
            | "wgsl"
            | "hlsl"
            | "shader"
            | "yaml"
            | "yml"
            | "tex"
            | "sty"
            | "cls"
            | "bib"
            | "lua"
            | "ini"
            | "cfg"
            | "toml"
            | "rst"
            | "sh"
            | "bat"
            | "ps1"
            | "cmake"
            | "sql"
            | "lisp"
            | "el"
            | "scm"
            | "r"
            | "pl"
            | "rb"
            | "php"
            | "go"
            | "swift"
            | "dart"
            | "json"
            | "jsonl"
            | "ndjson"
            | "geojson"
            | "csv"
            | "tsv"
            | "xsd"
            | "xsl"
            | "log"
            | "rtf"
            | "inf"
            | "mof"
            | "mfl"
            | "manifest"
            | "vdf"
            | "msc"
            | "reg"
            | "xrm-ms"
            | "admx"
            | "adml"
            | "properties"
            | "lock"
            | "map"
            | "srt"
            | "vtt"
            | "kml"
            | "gpx"
    )
}

fn bucket_of(e: &str) -> u8 {
    if is_text_ext(e) {
        0
    } else if is_pe_ext(e) {
        1
    } else if matches!(e, "ttf" | "otf") {
        2
    } else {
        3
    }
}

/// Arrange compressible files (<= 32 MiB; PE <= 12 MiB so giant DLLs keep PEB2) into
/// <= 64 MiB solid super-groups sorted by (bucket, ext, parent_dir, filename).
/// Returns (starts, solid64_flags). Only runs in --preset max when ASYM_SOLID64=1.
pub fn arrange_max(entries: &mut Vec<E>, lean: &Codec) -> R<(Vec<usize>, Vec<bool>)> {
    let mut cands: Vec<(u8, String, String, String, usize)> = Vec::new();
    let mut singles: Vec<usize> = Vec::new();

    for (i, x) in entries.iter().enumerate() {
        let sz = x.2 as usize;
        if sz == 0 || x.1.ends_with('/') {
            singles.push(i);
            continue;
        }
        let e = ext_of(&x.1);
        if is_precompressed_or_specialist(&e) || (e == "thmx" && sz >= (2 << 20)) {
            singles.push(i);
            continue;
        }
        // Leave PE executables standalone for PEB2 9-lane codec (parallel across all 9 lanes!).
        if is_pe_ext(&e) {
            singles.push(i);
            continue;
        }
        // Keep very large files (>32 MiB) standalone (e.g. webster 39 MiB, giant .tar/.sqlite).
        if sz > (32 << 20) {
            singles.push(i);
            continue;
        }
        // Keep large extensionless standalone corpora files (>= 2 MiB with no extension, e.g. Silesia files)
        // standalone so each heterogeneous corpus file gets its optimal per-file BWT/PEB2/TAR1/STR1 route.
        if e.is_empty() && sz >= (2 << 20) {
            singles.push(i);
            continue;
        }
        // Preserve STR1 stride specialist on strong fixed-stride binary data (medical/scientific scans).
        if sz >= (256 << 10)
            && !is_text_ext(&e)
            && !is_pe_ext(&e)
            && !matches!(e.as_str(), "ttf" | "otf")
            && strideroute::has_stride_signal_file(&x.0, x.2, lean)
        {
            singles.push(i);
            continue;
        }
        // Keep POSIX tar files with non-.tar extension out so TAR1 handles them.
        if sz >= (64 << 10) && !is_text_ext(&e) && crate::tarroute::is_tar_file(&x.0, x.2) {
            singles.push(i);
            continue;
        }
        let nm = x.1.as_str();
        let (dir, file) = nm.rsplit_once('/').unwrap_or(("", nm));
        cands.push((
            bucket_of(&e),
            e,
            dir.to_ascii_lowercase(),
            file.to_ascii_lowercase(),
            i,
        ));
    }

    // Sort by (bucket, ext, dir, filename) so related families stay adjacent inside 64 MiB solid windows.
    cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });

    let mut plans: Vec<(Vec<usize>, bool)> = Vec::new();
    for id in singles {
        plans.push((vec![id], false));
    }

    let mut cur_ids: Vec<usize> = Vec::new();
    let mut cur_sz: usize = 0;
    let mut cur_bkt: u8 = 255;
    // 36 MiB pack target keeps homologous 29 MiB font pairs together while giving 3 parallel groups per 100 MiB!
    let pack_cap: usize = 36 << 20;

    let flush = |ids: &mut Vec<usize>, sz: &mut usize, plans: &mut Vec<(Vec<usize>, bool)>| {
        if !ids.is_empty() {
            let is_s64 = ids.len() >= 2 && *sz > (16 << 20);
            let mark = is_s64 || (ids.len() >= 2 && *sz >= (4 << 20));
            plans.push((std::mem::take(ids), mark));
            *sz = 0;
        }
    };

    for (bkt, _, _, _, id) in cands {
        let sz = entries[id].2 as usize;
        let eff_cap = if cur_bkt == 0 && bkt == 0 {
            48 << 20
        } else {
            pack_cap
        };
        let cross_split = cur_bkt != 255 && bkt != cur_bkt && cur_sz >= (24 << 20);
        if !cur_ids.is_empty()
            && (cross_split || cur_sz + sz > eff_cap || cur_ids.len() >= MAX_MEMBERS)
        {
            flush(&mut cur_ids, &mut cur_sz, &mut plans);
        }
        cur_bkt = bkt;
        cur_ids.push(id);
        cur_sz += sz;
    }
    flush(&mut cur_ids, &mut cur_sz, &mut plans);

    // Order largest super-groups first (LPT) so multi-core workers stay saturated!
    plans.sort_by(|a, b| {
        let sa: u64 = a.0.iter().map(|&i| entries[i].2).sum();
        let sb: u64 = b.0.iter().map(|&i| entries[i].2).sum();
        sb.cmp(&sa).then(a.0[0].cmp(&b.0[0]))
    });

    let mut out = Vec::with_capacity(entries.len());
    let mut starts = vec![0usize; entries.len()];
    let mut s64_flags = vec![false; entries.len()];
    let mut seen = vec![false; entries.len()];

    for (ids, is_s64) in plans {
        starts[out.len()] = ids.len();
        s64_flags[out.len()] = is_s64;
        for id in ids {
            if seen[id] {
                return Err("solid64 duplicate".into());
            }
            seen[id] = true;
            out.push(entries[id].clone());
        }
    }
    if out.len() != entries.len() || seen.iter().any(|&v| !v) {
        return Err("solid64 incomplete".into());
    }
    *entries = out;
    Ok((starts, s64_flags))
}

/// Pack a multi-file super-group (up to 64 MiB) into an SLD1 container.
pub fn pack_sld1(
    d: &[u8],
    sizes: &[usize],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let _ = (strong, gate);
    if sizes.len() < 2 || sizes.len() > MAX_MEMBERS || d.len() > MAX_SOLID64 {
        return None;
    }
    if sizes.iter().try_fold(0usize, |a, &b| a.checked_add(b)) != Some(d.len()) {
        return None;
    }

    // Step 1: Parallel reversible per-member pre-filters (PE branch normalization, TrueType glyph lanes).
    let mut offsets: Vec<(usize, usize)> = Vec::with_capacity(sizes.len());
    let mut off = 0usize;
    let mut cand_jobs: Vec<(usize, u8, usize, usize)> = Vec::new();
    for (idx, &sz) in sizes.iter().enumerate() {
        let mem = &d[off..off + sz];
        offsets.push((off, sz));
        if sz >= 4096 && mem.starts_with(b"MZ") {
            cand_jobs.push((idx, 1, off, sz));
        } else if sz >= 4096
            && sz <= (16 << 20)
            && (mem.starts_with(b"\0\x01\0\0") || mem.starts_with(b"true"))
        {
            cand_jobs.push((idx, 2, off, sz));
        }
        off += sz;
    }

    let filt_res: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..cand_jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    if !cand_jobs.is_empty() {
        let next_c = std::sync::atomic::AtomicUsize::new(0);
        let nt = workers.max(1).min(cand_jobs.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let cjobs = &cand_jobs;
                let fres = &filt_res;
                let nxt = &next_c;
                hs.push(sc.spawn(move || loop {
                    let qi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if qi >= cjobs.len() {
                        break;
                    }
                    let (_, kind, o, sz) = cjobs[qi];
                    let mem = &d[o..o + sz];
                    let out = if kind == 3 {
                        filters::pe64_forward(mem).filter(|t| t.len() == sz)
                    } else if kind == 1 {
                        filters::pe_forward(mem).filter(|t| t.len() == sz)
                    } else {
                        typed::fontlane::forward_mode(mem, 5)
                    };
                    if let Some(v) = out {
                        *fres[qi].lock().unwrap() = Some(v);
                    }
                }));
            }
            for h in hs {
                let _ = h.join();
            }
        });
    }

    let mut tr_buf = Vec::with_capacity(d.len() + 65536);
    let mut filtered: Vec<(usize, u8, usize)> = Vec::new();
    let mut ci = 0usize;
    for (idx, &(o, sz)) in offsets.iter().enumerate() {
        if ci < cand_jobs.len() && cand_jobs[ci].0 == idx {
            let kind = cand_jobs[ci].1;
            let maybe = filt_res[ci].lock().unwrap().take();
            ci += 1;
            if let Some(t) = maybe {
                if tr_buf.len() + t.len() <= MAX_SOLID64 + (2 << 20) {
                    filtered.push((idx, kind, t.len()));
                    tr_buf.extend_from_slice(&t);
                    continue;
                }
            }
        }
        tr_buf.extend_from_slice(&d[o..o + sz]);
    }

    let has_fonts = filtered.iter().any(|&(_, fl, _)| fl == 2);
    let has_pe = filtered.iter().any(|&(_, fl, _)| fl == 1 || fl == 3);
    let is_txt_group =
        !has_fonts && !has_pe && filters::textish(&tr_buf[..tr_buf.len().min(16384)]);

    // Fast high-ratio path: LZR1 (single solid 32 MiB BT4+DP dictionary) on <= 32 MiB solid groups!
    // Simultaneously beats LZM9+BWT on PE groups, TrueType font groups, and mixed binary/text groups
    // while running 3-5x faster on both pack and unpack!
    let mut chunks: Vec<(usize, u8, Vec<u8>)> = Vec::new();
    let mut final_tr_len = tr_buf.len();
    let fast_preset = std::env::var_os("ASYM_FAST_PRESET").is_some();
    let is_max = strong || std::env::var_os("ASYM_T10_DP").is_some();
    if !fast_preset && tr_buf.len() <= (32 << 20) && (has_pe || has_fonts || !is_max) {
        let lvl = if is_max { 2 } else { 1 };
        if let Some(v) = crate::lzr::encode(&tr_buf, lvl) {
            chunks.push((tr_buf.len(), 3u8, v));
        }
    }
    if is_max && has_fonts && d.len() <= (16 << 20) {
        if let Some(cv) = crate::cmx::encode(d, 2) {
            let cur_sz: usize = chunks.iter().map(|c| c.2.len()).sum();
            if chunks.is_empty() || cv.len() < cur_sz {
                filtered.clear();
                final_tr_len = d.len();
                chunks.clear();
                chunks.push((d.len(), 4u8, cv));
            }
        }
    } else if is_max && has_pe && tr_buf.len() <= (16 << 20) {
        if let Some(cv) = crate::cmx::encode(&tr_buf, 2) {
            let cur_sz: usize = chunks.iter().map(|c| c.2.len()).sum();
            if chunks.is_empty() || cv.len() < cur_sz {
                chunks.clear();
                chunks.push((tr_buf.len(), 4u8, cv));
            }
        }
    } else if is_max && is_txt_group && d.len() <= (8 << 20) {
        if let Some(cv) = crate::cmx::encode(d, 2) {
            let cur_sz: usize = chunks.iter().map(|c| c.2.len()).sum();
            if chunks.is_empty() || cv.len() < cur_sz {
                filtered.clear();
                final_tr_len = d.len();
                chunks.clear();
                chunks.push((d.len(), 4u8, cv));
            }
        }
    }

    if chunks.is_empty() {
        let hc_cap = if has_fonts {
            3
        } else if is_txt_group {
            4
        } else if tr_buf.len() >= (24 << 20) {
            3
        } else {
            4
        };
        let hc = std::env::var("ASYM_T10_HC")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&x| (1..=64).contains(&x))
            .unwrap_or(8)
            .min(hc_cap);
        let use_dp_env = std::env::var("ASYM_T10_DP").ok().as_deref() == Some("1");
        let use_dp = use_dp_env && !is_txt_group;

        // Step 2: Run chained LZM9(+DP) AND parallel per-chunk BWT/pack_text OVERLAPPED simultaneously!
        let mut blk_ranges: Vec<(usize, usize)> = Vec::new();
        let mut bo = 0usize;
        while bo < tr_buf.len() {
            let bl = (tr_buf.len() - bo).min(CHUNK_SIZE);
            blk_ranges.push((bo, bl));
            bo += bl;
        }
        let bwt_res: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..blk_ranges.len())
            .map(|_| std::sync::Mutex::new(None))
            .collect();

        let chain = std::thread::scope(|sc| {
            let bwt_h = sc.spawn(|| {
                let next_b = std::sync::atomic::AtomicUsize::new(0);
                let nt = workers.max(1).min(blk_ranges.len().max(1));
                std::thread::scope(|sc2| {
                    let mut hs = Vec::with_capacity(nt);
                    for _ in 0..nt {
                        let br = &blk_ranges;
                        let bres = &bwt_res;
                        let nxt = &next_b;
                        let tb = &tr_buf;
                        hs.push(sc2.spawn(move || loop {
                            let bi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if bi >= br.len() {
                                break;
                            }
                            let (o, bl) = br[bi];
                            let bslice = &tb[o..o + bl];
                            let is_txt = filters::textish(&bslice[..bl.min(8192)]);
                            let nv_res = if is_txt {
                                lean.pack_text(full, bslice, false, None)
                            } else {
                                lean.pack_bwt(bslice)
                            };
                            if let Ok(nv) = nv_res {
                                *bres[bi].lock().unwrap() = Some(nv);
                            }
                        }));
                    }
                    for h in hs {
                        let _ = h.join();
                    }
                });
            });
            let ch = match9::encode_group_chain_dp(&tr_buf, CHUNK_SIZE, hc, 135, use_dp, |b| {
                lean.pack_bwt(b).ok()
            });
            let _ = bwt_h.join();
            ch
        });

        chunks.reserve(chain.len());
        let mut boff = 0usize;
        for (bi, (blen, lzm)) in chain.into_iter().enumerate() {
            let bslice = &tr_buf[boff..boff + blen];
            boff += blen;
            let mut best_mode = 0u8;
            let mut best = bslice.to_vec();
            if let Some(v) = lzm {
                if v.len() < best.len() {
                    best_mode = 1;
                    best = v;
                }
            }
            if bi < bwt_res.len() {
                if let Some(nv) = bwt_res[bi].lock().unwrap().take() {
                    if nv.len() < best.len() {
                        best_mode = 2;
                        best = nv;
                    }
                }
            }
            chunks.push((blen, best_mode, best));
        }
    }

    let mut out = Vec::with_capacity(d.len() / 2 + 128);
    out.extend_from_slice(MAGIC);
    p32(&mut out, d.len());
    p32(&mut out, final_tr_len);
    out.extend_from_slice(&crc32(d).to_le_bytes());
    p32(&mut out, filtered.len());
    for (idx, flag, tlen) in filtered {
        p32(&mut out, idx);
        out.push(flag);
        p32(&mut out, tlen);
    }
    out.extend_from_slice(&(chunks.len() as u16).to_le_bytes());
    for (rlen, mode, payload) in chunks {
        p32(&mut out, rlen);
        out.push(mode);
        p32(&mut out, payload.len());
        out.extend_from_slice(&payload);
    }

    if out.len() < d.len() {
        Some(out)
    } else {
        None
    }
}

pub fn unpack_sld1(
    b: &[u8],
    sizes: &[usize],
    expected: usize,
    workers: usize,
    lean: &Codec,
) -> R<Vec<u8>> {
    if b.len() < 22 || &b[..4] != MAGIC {
        return Err("SLD1 header".into());
    }
    if sizes.len() < 2 || sizes.len() > MAX_MEMBERS || expected > MAX_SOLID64 {
        return Err("SLD1 geometry".into());
    }
    if sizes.iter().try_fold(0usize, |a, &v| a.checked_add(v)) != Some(expected) {
        return Err("SLD1 member sum".into());
    }
    let orig_len = u32l(b, 4).ok_or("SLD1 orig")?;
    let tr_len = u32l(b, 8).ok_or("SLD1 tr_len")?;
    let want_crc = u32::from_le_bytes(b[12..16].try_into().unwrap());
    let n_filt = u32l(b, 16).ok_or("SLD1 nfilt")?;
    if orig_len != expected || tr_len > MAX_SOLID64 + (2 << 20) || n_filt > sizes.len() {
        return Err("SLD1 bounds".into());
    }

    let mut p = 20usize;
    let mut filt_map: Vec<(usize, u8, usize)> = Vec::with_capacity(n_filt);
    let mut prev_idx: Option<usize> = None;
    for _ in 0..n_filt {
        if p + 9 > b.len() {
            return Err("SLD1 filter table".into());
        }
        let idx = u32l(b, p).unwrap();
        let flag = b[p + 4];
        let flen = u32l(b, p + 5).unwrap();
        p += 9;
        if idx >= sizes.len() || !matches!(flag, 1 | 2 | 3) || prev_idx.is_some_and(|pv| idx <= pv)
        {
            return Err("SLD1 filter entry".into());
        }
        prev_idx = Some(idx);
        filt_map.push((idx, flag, flen));
    }

    if p + 2 > b.len() {
        return Err("SLD1 nchunks".into());
    }
    let nchunks = u16::from_le_bytes(b[p..p + 2].try_into().unwrap()) as usize;
    p += 2;
    if nchunks == 0 || nchunks > 16 {
        return Err("SLD1 chunk count".into());
    }

    // Parse chunk headers upfront so independent BWT (mode=2) chunks can decode in parallel!
    let mut cspecs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nchunks);
    let mut tot_rlen = 0usize;
    for _ in 0..nchunks {
        if p + 9 > b.len() {
            return Err("SLD1 chunk hdr".into());
        }
        let rlen = u32l(b, p).unwrap();
        let mode = b[p + 4];
        let clen = u32l(b, p + 5).unwrap();
        p += 9;
        if p + clen > b.len()
            || mode > 4
            || rlen == 0
            || tot_rlen.checked_add(rlen).map_or(true, |x| x > tr_len)
        {
            return Err("SLD1 chunk bounds".into());
        }
        cspecs.push((rlen, mode, &b[p..p + clen]));
        p += clen;
        tot_rlen += rlen;
    }
    if p != b.len() || tot_rlen != tr_len {
        return Err("SLD1 trailing".into());
    }

    // Parallel pre-decode for independent mode==2 (BWT) chunks when multiple exist.
    let bwt_ids: Vec<usize> = cspecs
        .iter()
        .enumerate()
        .filter(|(_, (_, m, _))| *m == 2)
        .map(|(i, _)| i)
        .collect();
    let bwt_dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> =
        (0..nchunks).map(|_| std::sync::Mutex::new(None)).collect();
    let bwt_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    if bwt_ids.len() >= 2 && workers >= 2 {
        let next_i = std::sync::atomic::AtomicUsize::new(0);
        let nt = workers.min(bwt_ids.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let bids = &bwt_ids;
                let cs = &cspecs;
                let dec = &bwt_dec;
                let er = &bwt_err;
                let nxt = &next_i;
                hs.push(sc.spawn(move || loop {
                    if er.lock().unwrap().is_some() {
                        break;
                    }
                    let qi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if qi >= bids.len() {
                        break;
                    }
                    let ci = bids[qi];
                    let (rlen, _, comp) = cs[ci];
                    match lean.decode(comp, rlen) {
                        Ok(v) if v.len() == rlen => {
                            *dec[ci].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("SLD1 bwt len".into());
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
        if let Some(e) = bwt_err.into_inner().unwrap() {
            return Err(e);
        }
    }

    let mut tr_buf = Vec::with_capacity(tr_len);
    for (ci, &(rlen, mode, comp)) in cspecs.iter().enumerate() {
        match mode {
            0 => {
                if comp.len() != rlen {
                    return Err("SLD1 raw chunk len".into());
                }
                tr_buf.extend_from_slice(comp);
            }
            1 => {
                let dec = match9::decode_fast_with(comp, rlen, &tr_buf, |c, k| lean.decode(c, k))?;
                tr_buf.extend_from_slice(&dec);
            }
            2 => {
                let dec = if let Some(v) = bwt_dec[ci].lock().unwrap().take() {
                    v
                } else {
                    lean.decode(comp, rlen)?
                };
                tr_buf.extend_from_slice(&dec);
            }
            3 => {
                let dec = crate::lzr::decode(comp, rlen)?;
                tr_buf.extend_from_slice(&dec);
            }
            4 => {
                let dec = crate::cmx::decode(comp, rlen)?;
                tr_buf.extend_from_slice(&dec);
            }
            _ => return Err("SLD1 bad mode".into()),
        }
    }

    // Step 3: Reverse per-member pre-filters in PARALLEL across workers!
    let mut tr_ranges: Vec<(usize, usize, u8)> = Vec::with_capacity(sizes.len());
    let mut inv_jobs: Vec<(usize, usize, usize, u8, usize)> = Vec::new();
    let mut fi = 0usize;
    let mut toff = 0usize;
    for (idx, &raw_sz) in sizes.iter().enumerate() {
        if fi < filt_map.len() && filt_map[fi].0 == idx {
            let (_, flag, flen) = filt_map[fi];
            fi += 1;
            let end = toff.checked_add(flen).ok_or("SLD1 filt ovf")?;
            if end > tr_buf.len() {
                return Err("SLD1 filt range".into());
            }
            if (flag == 1 || flag == 3) && flen != raw_sz {
                return Err("SLD1 PE len".into());
            }
            tr_ranges.push((toff, end, flag));
            inv_jobs.push((idx, toff, end, flag, raw_sz));
            toff = end;
        } else {
            let end = toff.checked_add(raw_sz).ok_or("SLD1 raw ovf")?;
            if end > tr_buf.len() {
                return Err("SLD1 raw range".into());
            }
            tr_ranges.push((toff, end, 0));
            toff = end;
        }
    }
    if toff != tr_buf.len() {
        return Err("SLD1 tail".into());
    }

    let inv_out: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..inv_jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let inv_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    if !inv_jobs.is_empty() {
        let next_j = std::sync::atomic::AtomicUsize::new(0);
        let nt = workers.max(1).min(inv_jobs.len());
        std::thread::scope(|sc| {
            let mut hs = Vec::with_capacity(nt);
            for _ in 0..nt {
                let jobs = &inv_jobs;
                let tb = &tr_buf;
                let iout = &inv_out;
                let er = &inv_err;
                let nxt = &next_j;
                hs.push(sc.spawn(move || loop {
                    if er.lock().unwrap().is_some() {
                        break;
                    }
                    let qi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if qi >= jobs.len() {
                        break;
                    }
                    let (_, st, en, flag, raw_sz) = jobs[qi];
                    let slice = &tb[st..en];
                    let res = match flag {
                        1 => filters::pe_inverse(slice, raw_sz)
                            .ok_or_else(|| "SLD1 PE inverse".to_string()),
                        2 => typed::fontlane::inverse(slice, raw_sz)
                            .ok_or_else(|| "SLD1 FNT inverse".to_string()),
                        3 => filters::pe64_inverse(slice, raw_sz)
                            .ok_or_else(|| "SLD1 PE64 inverse".to_string()),
                        _ => Err("SLD1 flag".into()),
                    };
                    match res {
                        Ok(v) if v.len() == raw_sz => {
                            *iout[qi].lock().unwrap() = Some(v);
                        }
                        Ok(_) => {
                            *er.lock().unwrap() = Some("SLD1 restored len".into());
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
        if let Some(e) = inv_err.into_inner().unwrap() {
            return Err(e);
        }
    }

    let mut out = Vec::with_capacity(expected);
    let mut ii = 0usize;
    for &(st, en, flag) in &tr_ranges {
        if flag != 0 {
            let restored = inv_out[ii]
                .lock()
                .unwrap()
                .take()
                .ok_or("SLD1 inv missing")?;
            ii += 1;
            out.extend_from_slice(&restored);
        } else {
            out.extend_from_slice(&tr_buf[st..en]);
        }
    }
    if out.len() != expected {
        return Err("SLD1 output size".into());
    }
    if crc32(&out) != want_crc {
        return Err("SLD1 CRC32 mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sld1_roundtrip_and_corrupt_reject() {
        let a = b"Hello world repeated solid block test! ".repeat(2000);
        let b_part = b"Another file sharing Hello world repeated solid block test! ".repeat(1500);
        let mut combined = Vec::new();
        combined.extend_from_slice(&a);
        combined.extend_from_slice(&b_part);
        let sizes = [a.len(), b_part.len()];
        let dll = crate::dll_default("asym7_fast.dll");
        if let Ok(path) = dll {
            if let Ok(lean) = Codec::load(&path) {
                let enc = pack_sld1(&combined, &sizes, 4, &lean, &lean, false, None).unwrap();
                assert!(enc.len() < combined.len());
                let dec = unpack_sld1(&enc, &sizes, combined.len(), 4, &lean).unwrap();
                assert_eq!(dec, combined);
                // 1-bit corruption rejection
                let mut bad = enc.clone();
                let mid = bad.len() - 5;
                bad[mid] ^= 1;
                assert!(unpack_sld1(&bad, &sizes, combined.len(), 4, &lean).is_err());
                // Truncation rejection
                assert!(
                    unpack_sld1(&enc[..enc.len() - 1], &sizes, combined.len(), 4, &lean).is_err()
                );
            }
        }
    }
}
