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

fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(c & 1)));
        }
    }
    !c
}

fn ext_of(name: &str) -> String {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    leaf.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn is_pe_ext(e: &str) -> bool {
    matches!(e, "exe" | "dll" | "sys" | "efi" | "mui" | "cpl" | "ocx" | "ax" | "drv" | "scr" | "pyd")
}

fn is_precompressed_or_specialist(e: &str) -> bool {
    matches!(
        e,
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "heic" | "jxl"
        | "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "wmv"
        | "mp3" | "ogg" | "opus" | "aac" | "m4a" | "wma" | "flac"
        | "zip" | "7z" | "rar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "lz4" | "cab"
        | "appx" | "msix" | "jmod" | "apk" | "jar" | "war" | "ear" | "whl" | "xpi" | "crx" | "vsix" | "nupkg"
        | "epub" | "docx" | "xlsx" | "pptx" | "thmx" | "pdf" | "woff" | "woff2" | "br" | "chm"
        | "ttc" | "glb" | "gltf" | "dds" | "tar" | "wasm" | "pck"
        | "wav" | "tga" | "bmp" | "ico" | "tif" | "tiff"
    )
}

fn is_text_ext(e: &str) -> bool {
    matches!(
        e,
        "py" | "js" | "ts" | "tsx" | "jsx" | "mjs" | "cjs" | "cs" | "c" | "cpp" | "h" | "hpp"
        | "gd" | "java" | "kt" | "kts" | "html" | "htm" | "css" | "scss" | "less" | "md" | "txt"
        | "xml" | "svg" | "rs" | "glsl" | "wgsl" | "hlsl" | "shader" | "yaml" | "yml" | "tex"
        | "sty" | "cls" | "bib" | "lua" | "ini" | "cfg" | "toml" | "rst" | "sh" | "bat" | "ps1"
        | "cmake" | "sql" | "lisp" | "el" | "scm" | "r" | "pl" | "rb" | "php" | "go" | "swift"
        | "dart" | "json" | "jsonl" | "ndjson" | "geojson" | "csv" | "tsv" | "xsd" | "xsl"
        | "log" | "rtf" | "inf" | "mof" | "mfl" | "manifest" | "vdf" | "msc" | "reg" | "xrm-ms"
        | "admx" | "adml" | "properties" | "lock" | "map" | "srt" | "vtt" | "kml" | "gpx"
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
        if is_precompressed_or_specialist(&e) {
            singles.push(i);
            continue;
        }
        // Leave PE executables standalone for pegroup (PGS1/PGO1 + 4 MiB globaldict) and PEB2 7-lane codec!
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
        if sz >= (256 << 10) && !is_text_ext(&e) && !is_pe_ext(&e) && !matches!(e.as_str(), "ttf" | "otf")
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
        cands.push((bucket_of(&e), e, dir.to_ascii_lowercase(), file.to_ascii_lowercase(), i));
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

    let flush = |ids: &mut Vec<usize>, sz: &mut usize, plans: &mut Vec<(Vec<usize>, bool)>| {
        if !ids.is_empty() {
            let is_s64 = ids.len() >= 2 && *sz > (16 << 20);
            // Even <= 16 MiB groups with >=2 members benefit from SLD1 if they have PE/TTF/binary mix or large size;
            // keep SLD1 for >=2 members with total > 4 MiB, and standard group for tiny <= 4 MiB groups.
            let mark = is_s64 || (ids.len() >= 2 && *sz >= (4 << 20));
            plans.push((std::mem::take(ids), mark));
            *sz = 0;
        }
    };

    for (bkt, _, _, _, id) in cands {
        let sz = entries[id].2 as usize;
        // Start a new super-group if adding exceeds 64 MiB or member cap; allow cross-bucket packing
        // when current group is small (<32 MiB) so chaos mixes share one 64 MiB window!
        let cross_split = cur_bkt != 255 && bkt != cur_bkt && cur_sz >= (32 << 20);
        if !cur_ids.is_empty() && (cross_split || cur_sz + sz > MAX_SOLID64 || cur_ids.len() >= MAX_MEMBERS) {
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
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    if sizes.len() < 2 || sizes.len() > MAX_MEMBERS || d.len() > MAX_SOLID64 {
        return None;
    }
    if sizes.iter().try_fold(0usize, |a, &b| a.checked_add(b)) != Some(d.len()) {
        return None;
    }

    // Step 1: Reversible per-member pre-filters (PE branch normalization, TrueType glyph lanes).
    let mut tr_buf = Vec::with_capacity(d.len() + 65536);
    let mut filtered: Vec<(usize, u8, usize)> = Vec::new();
    let mut off = 0usize;
    for (idx, &sz) in sizes.iter().enumerate() {
        let mem = &d[off..off + sz];
        off += sz;
        if sz >= 4096 && mem.starts_with(b"MZ") {
            if let Some(t) = filters::pe_forward(mem) {
                if t.len() == sz {
                    filtered.push((idx, 1, t.len()));
                    tr_buf.extend_from_slice(&t);
                    continue;
                }
            }
        } else if sz >= 4096 && sz <= (16 << 20) && (mem.starts_with(b"\0\x01\0\0") || mem.starts_with(b"true")) {
            if let Some(t) = typed::fontlane::forward_mode(mem, 5) {
                if tr_buf.len() + t.len() <= MAX_SOLID64 + (2 << 20) {
                    filtered.push((idx, 2, t.len()));
                    tr_buf.extend_from_slice(&t);
                    continue;
                }
            }
        }
        tr_buf.extend_from_slice(mem);
    }

    let hc = std::env::var("ASYM_T10_HC")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&x| (1..=64).contains(&x))
        .unwrap_or(8)
        .min(6);
    let use_dp = std::env::var("ASYM_T10_DP").ok().as_deref() == Some("1");

    // Step 2: 64 MiB sliding-window chained LZM9+DP across <=16 MiB chunks.
    let chain = match9::encode_group_chain_dp(&tr_buf, CHUNK_SIZE, hc, 135, use_dp, |b| {
        lean.pack(full, b, strong, gate).ok()
    });

    let mut chunks: Vec<(usize, u8, Vec<u8>)> = Vec::with_capacity(chain.len());
    let mut boff = 0usize;
    for (blen, lzm) in chain {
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
        // Try native29 BWT on textish chunks or when LZ didn't already strongly dominate.
        let is_txt = filters::textish(&bslice[..blen.min(8192)]);
        if blen <= CHUNK_SIZE && (is_txt || (best.len() * 100 > blen * 25 && best.len() * 100 < blen * 85)) {
            let nv_res = if is_txt {
                lean.pack_bwt(bslice)
            } else {
                lean.pack(full, bslice, strong, gate)
            };
            if let Ok(nv) = nv_res {
                if nv.len() < best.len() {
                    best_mode = 2;
                    best = nv;
                }
            }
        }
        chunks.push((blen, best_mode, best));
    }

    let mut out = Vec::with_capacity(d.len() / 2 + 128);
    out.extend_from_slice(MAGIC);
    p32(&mut out, d.len());
    p32(&mut out, tr_buf.len());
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

pub fn unpack_sld1(b: &[u8], sizes: &[usize], expected: usize, lean: &Codec) -> R<Vec<u8>> {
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
        if idx >= sizes.len() || !matches!(flag, 1 | 2) || prev_idx.is_some_and(|pv| idx <= pv) {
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

    let mut tr_buf = Vec::with_capacity(tr_len);
    for _ in 0..nchunks {
        if p + 9 > b.len() {
            return Err("SLD1 chunk hdr".into());
        }
        let rlen = u32l(b, p).unwrap();
        let mode = b[p + 4];
        let clen = u32l(b, p + 5).unwrap();
        p += 9;
        if p + clen > b.len() || mode > 2 || rlen == 0 || tr_buf.len() + rlen > tr_len {
            return Err("SLD1 chunk bounds".into());
        }
        let comp = &b[p..p + clen];
        p += clen;
        match mode {
            0 => {
                if clen != rlen {
                    return Err("SLD1 raw chunk len".into());
                }
                tr_buf.extend_from_slice(comp);
            }
            1 => {
                let dec = match9::decode_fast_with(comp, rlen, &tr_buf, |c, k| lean.decode(c, k))?;
                tr_buf.extend_from_slice(&dec);
            }
            2 => {
                let dec = lean.decode(comp, rlen)?;
                tr_buf.extend_from_slice(&dec);
            }
            _ => return Err("SLD1 bad mode".into()),
        }
    }
    if p != b.len() || tr_buf.len() != tr_len {
        return Err("SLD1 trailing".into());
    }

    // Step 3: Reverse per-member pre-filters back to exact original bytes.
    let mut out = Vec::with_capacity(expected);
    let mut fi = 0usize;
    let mut toff = 0usize;
    for (idx, &raw_sz) in sizes.iter().enumerate() {
        if fi < filt_map.len() && filt_map[fi].0 == idx {
            let (_, flag, flen) = filt_map[fi];
            fi += 1;
            let end = toff.checked_add(flen).ok_or("SLD1 filt ovf")?;
            let slice = tr_buf.get(toff..end).ok_or("SLD1 filt range")?;
            toff = end;
            let restored = match flag {
                1 => {
                    if flen != raw_sz {
                        return Err("SLD1 PE len".into());
                    }
                    filters::pe_inverse(slice, raw_sz).ok_or("SLD1 PE inverse")?
                }
                2 => typed::fontlane::inverse(slice, raw_sz).ok_or("SLD1 FNT inverse")?,
                _ => return Err("SLD1 flag".into()),
            };
            if restored.len() != raw_sz {
                return Err("SLD1 restored len".into());
            }
            out.extend_from_slice(&restored);
        } else {
            let end = toff.checked_add(raw_sz).ok_or("SLD1 raw ovf")?;
            let slice = tr_buf.get(toff..end).ok_or("SLD1 raw range")?;
            toff = end;
            out.extend_from_slice(slice);
        }
    }
    if toff != tr_buf.len() || out.len() != expected {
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
                let enc = pack_sld1(&combined, &sizes, &lean, &lean, false, None).unwrap();
                assert!(enc.len() < combined.len());
                let dec = unpack_sld1(&enc, &sizes, combined.len(), &lean).unwrap();
                assert_eq!(dec, combined);
                // 1-bit corruption rejection
                let mut bad = enc.clone();
                let mid = bad.len() - 5;
                bad[mid] ^= 1;
                assert!(unpack_sld1(&bad, &sizes, combined.len(), &lean).is_err());
                // Truncation rejection
                assert!(unpack_sld1(&enc[..enc.len() - 1], &sizes, combined.len(), &lean).is_err());
            }
        }
    }
}
