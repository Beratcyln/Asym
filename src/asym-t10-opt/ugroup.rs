//! Fast raw grouping for ULZ: preserve ordinary groups, cluster singletons
//! sharing binary header family, byte distribution and sampled content sketch.
//! No full compression attempts. All groups keep manifest order and size limits.
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};
type E = (PathBuf, String, u64);
type R<T> = Result<T, String>;
const K: usize = 16;
const SAMPLE: usize = 4096;
const MIN: usize = 32768;
#[derive(Clone)]
struct Sig {
    h: [f32; 64],
    sk: [u64; K],
}
struct Bin {
    ids: Vec<usize>,
    bytes: usize,
    sig: Sig,
}
#[inline]
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
fn u16at(d: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(p..p + 2)?.try_into().ok()?))
}
fn u32at(d: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?))
}
fn family(d: &[u8], ext: &str) -> Option<String> {
    if d.starts_with(b"MZ") && matches!(ext, "exe" | "dll") {
        let p = u32at(d, 0x3c)? as usize;
        if d.get(p..p + 4)? != b"PE\0\0" {
            return None;
        }
        let machine = u16at(d, p + 4)?;
        let opt = p + 24;
        let magic = u16at(d, opt)?;
        let dd = match magic {
            0x10b => 96,
            0x20b => 112,
            _ => return None,
        };
        let managed = u32at(d, opt + dd + 14 * 8).unwrap_or(0) != 0;
        return Some(format!("PE:{machine}:{managed}:{ext}"));
    }
    if matches!(
        ext,
        "res"
            | "tres"
            | "bin"
            | "dat"
            | "glb"
            | "gltf"
            | "json"
            | "xml"
            | "csv"
            | "tsv"
            | "gd"
            | "cs"
            | "js"
            | "ts"
            | "rs"
            | "h"
            | "cpp"
            | "py"
            | "txt"
    ) {
        return Some(ext.to_owned());
    }
    None
}
fn sample(x: &E, cap: usize) -> R<Option<(String, Sig)>> {
    let n = x.2 as usize;
    if n < MIN || n > cap.min(1536 << 10) / 2 {
        return Ok(None);
    }
    let leaf = x.1.rsplit('/').next().unwrap_or(&x.1);
    let ext = leaf
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(
        ext.as_str(),
        "exe"
            | "dll"
            | "res"
            | "tres"
            | "bin"
            | "dat"
            | "glb"
            | "gltf"
            | "json"
            | "xml"
            | "csv"
            | "tsv"
            | "gd"
            | "cs"
            | "js"
            | "ts"
            | "rs"
            | "h"
            | "cpp"
            | "py"
            | "txt"
    ) {
        return Ok(None);
    }
    let mut f = File::open(&x.0).map_err(|e| e.to_string())?;
    let mut first = [0u8; SAMPLE];
    f.read_exact(&mut first).map_err(|e| e.to_string())?;
    let Some(key) = family(&first, &ext) else {
        return Ok(None);
    };
    let mut h = [0f32; 64];
    let mut sk = [u64::MAX; K];
    let mut count = 0u32;
    // Avoid mostly identical PE headers and sample payload from three positions.
    for i in 0..3 {
        let at = if i == 0 {
            SAMPLE
        } else if i == 1 {
            n / 2
        } else {
            n - SAMPLE
        };
        let at = (at.min(n - SAMPLE) / 4) * 4;
        let mut b = [0u8; SAMPLE];
        f.seek(SeekFrom::Start(at as u64))
            .map_err(|e| e.to_string())?;
        f.read_exact(&mut b).map_err(|e| e.to_string())?;
        for &c in &b {
            h[(c >> 2) as usize] += 1.;
            count += 1
        }
        for p in (0..=b.len() - 8).step_by(4) {
            let w = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
            if w == 0 || w == u64::MAX || (w & 0xffffffff) == w >> 32 {
                continue;
            }
            let k = mix(w);
            let bucket = (k & 15) as usize;
            sk[bucket] = sk[bucket].min(k);
        }
    }
    for v in &mut h {
        *v /= count as f32;
    }
    Ok(Some((key, Sig { h, sk })))
}
fn distance(a: &Sig, b: &Sig) -> (f32, usize) {
    (
        a.h.iter().zip(b.h).map(|(x, y)| (x - y).abs()).sum::<f32>() * 0.5,
        a.sk.iter()
            .zip(b.sk)
            .filter(|(x, y)| **x == *y && **x != u64::MAX)
            .count(),
    )
}
fn emit(b: Bin, plans: &mut Vec<Vec<usize>>) {
    if b.ids.len() >= 2 && b.bytes >= 65536 {
        plans.push(b.ids)
    } else {
        for i in b.ids {
            plans.push(vec![i])
        }
    }
}
pub fn arrange(entries: &mut Vec<E>, cap: usize, policy: u8) -> R<Vec<usize>> {
    let starts = crate::grouping::arrange(entries, cap)?;
    if policy == 0 {
        return Ok(starts);
    }
    let mut plans = Vec::new();
    let mut families: BTreeMap<String, Vec<(usize, Sig)>> = BTreeMap::new();
    let mut i = 0;
    while i < entries.len() {
        let n = starts[i];
        if n == 0 || i + n > entries.len() {
            return Err("ultra group geometry".into());
        }
        if n > 1 {
            plans.push((i..i + n).collect());
            i += n;
            continue;
        }
        if let Some((k, s)) = sample(&entries[i], cap)? {
            families.entry(k).or_default().push((i, s))
        } else {
            plans.push(vec![i])
        }
        i += 1;
    }
    for (_, list) in families {
        let mut bins: Vec<Bin> = Vec::new();
        for (id, sig) in list {
            let size = entries[id].2 as usize;
            let mut best = None;
            let mut value = -1f32;
            for (j, b) in bins.iter().enumerate() {
                if b.bytes + size > cap || b.ids.len() >= 128 {
                    continue;
                }
                let (dist, shared) = distance(&sig, &b.sig);
                if if policy == 1 {
                    dist <= 0.24 && shared >= 1
                } else {
                    dist <= 0.16 || dist <= 0.30 && shared >= 1
                } {
                    let score = shared as f32 * 0.1 - dist;
                    if score > value {
                        value = score;
                        best = Some(j)
                    }
                }
            }
            if let Some(j) = best {
                let b = &mut bins[j];
                let total = b.bytes + size;
                for k in 0..64 {
                    b.sig.h[k] =
                        (b.sig.h[k] * b.bytes as f32 + sig.h[k] * size as f32) / total as f32
                }
                for k in 0..K {
                    b.sig.sk[k] = b.sig.sk[k].min(sig.sk[k]);
                }
                b.bytes = total;
                b.ids.push(id)
            } else {
                if bins.len() >= 8 {
                    let j = bins
                        .iter()
                        .enumerate()
                        .max_by_key(|(j, b)| (b.bytes, std::cmp::Reverse(*j)))
                        .unwrap()
                        .0;
                    emit(bins.remove(j), &mut plans)
                }
                bins.push(Bin {
                    ids: vec![id],
                    bytes: size,
                    sig,
                })
            }
        }
        for b in bins {
            emit(b, &mut plans)
        }
    }
    plans.sort_by_key(|p| *p.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut result = vec![0usize; entries.len()];
    let mut seen = vec![false; entries.len()];
    for ids in plans {
        result[out.len()] = ids.len();
        for id in ids {
            if id >= seen.len() || seen[id] {
                return Err("ultra group duplicate".into());
            }
            seen[id] = true;
            out.push(entries[id].clone());
        }
    }
    if out.len() != entries.len() || seen.iter().any(|&v| !v) {
        return Err("ultra grouping incomplete".into());
    }
    *entries = out;
    Ok(result)
}

// Wider same-family archive dictionary via bounded solid groups. Preserve
// prior routing for other types, never change file bytes or names.
fn wide_class(x: &E, policy: u8) -> R<Option<(String, [f32; 64], [u64; K])>> {
    let wide_on = std::env::var_os("ASYM_T10_WIDE_GROUP").is_some();
    let n = x.2 as usize;
    if (wide_on && n == 0) || (!wide_on && n < 256) || n > 12 << 20 {
        return Ok(None);
    }
    let leaf = x.1.rsplit('/').next().unwrap_or(&x.1);
    let ext = leaf
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let wide_bin = wide_on
        && (matches!(
            ext.as_str(),
            "rlib"
                | "o"
                | "obj"
                | "pdb"
                | "db"
                | "sqlite"
                | "sqlite3"
                | "pyc"
                | "pyo"
                | "pyi"
                | "qml"
                | "sip"
                | "qm"
                | "mat"
                | "vue"
                | "svelte"
                | "proto"
                | "graphql"
                | "zig"
                | "nim"
                | "pxd"
                | "pyx"
                | "uasset"
                | "uexp"
                | "ubulk"
                | "assets"
                | "ress"
                | "resource"
                | "bundle"
                | "fits"
                | "dcm"
                | "exr"
                | "psd"
                | "dng"
                | "parquet"
                | "spv"
        ) || (n <= 4 * 1024 * 1024
            && !matches!(
                ext.as_str(),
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
                    | "exe"
                    | "dll"
                    | "sys"
                    | "pyd"
                    | "efi"
                    | "mui"
                    | "cpl"
                    | "ocx"
                    | "ax"
                    | "drv"
                    | "scr"
                    | "ttf"
                    | "otf"
                    | "ttc"
                    | "ico"
                    | "bmp"
                    | "tif"
                    | "tiff"
                    | "wav"
                    | "glb"
                    | "gltf"
                    | "dds"
                    | "tar"
                    | "wasm"
                    | "pck"
            )));
    let program = matches!(ext.as_str(), "exe" | "dll");
    let text = matches!(
        ext.as_str(),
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
            | "css"
            | "scss"
            | "less"
            | "md"
            | "txt"
            | "xml"
            | "json"
            | "jsonl"
            | "ndjson"
            | "geojson"
            | "csv"
            | "tsv"
            | "xsd"
            | "log"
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
            | "kicad_sym"
            | "kicad_mod"
            | "kicad_pcb"
            | "kicad_sch"
            | "step"
            | "stp"
            | "unity"
            | "prefab"
            | "tscn"
            | "tres"
            | "meta"
            | "obj"
            | "mtl"
            | "ply"
            | "dae"
            | "srt"
            | "vtt"
            | "kml"
            | "gpx"
            | "lock"
            | "map"
            | "properties"
    );
    if !program && !text && !wide_bin {
        return Ok(None);
    }
    let mut f = File::open(&x.0).map_err(|e| e.to_string())?;
    let mut b = vec![0; n.min(8192)];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    let key = if program {
        let Some(k) = family(&b, &ext) else {
            return Ok(None);
        };
        if policy >= 4 {
            k.rsplit_once(':').map(|(a, _)| a.to_owned()).unwrap_or(k)
        } else {
            k
        }
    } else if wide_bin {
        if n <= 4 * 1024 * 1024
            && !matches!(
                ext.as_str(),
                "rlib" | "o" | "obj" | "pdb" | "db" | "sqlite" | "sqlite3" | "pyc" | "pyo" | "qm"
            )
        {
            if crate::filters::textish(&b) && !b.starts_with(b"MZ") {
                "small-text".to_owned()
            } else {
                "small-bin".to_owned()
            }
        } else {
            match ext.as_str() {
                "rlib" | "o" | "obj" => "bin-obj",
                "pdb" => "bin-pdb",
                "db" | "sqlite" | "sqlite3" => "bin-sqlite",
                "pyc" | "pyo" => "bin-pyc",
                "qm" => "bin-qm",
                "" => "noext",
                _ => ext.as_str(),
            }
            .to_owned()
        }
    } else {
        if !crate::filters::textish(&b) || b.starts_with(b"MZ") {
            return Ok(None);
        }
        if wide_on {
            "small-text".to_owned()
        } else if policy >= 4 {
            match ext.as_str() {
                "js" | "ts" | "jsx" | "tsx" => "webscript",
                "c" | "cpp" | "h" | "hpp" => "c-family",
                "java" | "kt" => "jvm",
                "html" | "svg" | "xml" | "xsd" => "markup",
                "css" | "glsl" | "shader" => "style",
                "md" | "txt" | "rst" => "prose",
                "tex" | "sty" | "cls" | "bib" => "tex",
                "kicad_mod" | "kicad_pcb" | "kicad_sch" | "kicad_sym" => "cad-sexpr",
                "step" | "stp" => "step",
                "py" | "pyi" | "pxd" | "pyx" => "py-family",
                _ => ext.as_str(),
            }
            .to_owned()
        } else {
            ext.clone()
        }
    };
    let mut h = [0f32; 64];
    let mut total = 0usize;
    let mut sk = [u64::MAX; K];
    fn add_sketch(b: &[u8], sk: &mut [u64; K]) {
        for p in 0..b.len().saturating_sub(7) {
            let w = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
            if w == 0 || w == u64::MAX || w.rotate_left(8) == w {
                continue;
            }
            let z = mix(w);
            if z & 7 != 0 {
                continue;
            }
            let i = ((z >> 3) & 15) as usize;
            sk[i] = sk[i].min(z)
        }
    }
    if policy >= 5 {
        add_sketch(&b, &mut sk)
    }
    for &ch in &b {
        h[(ch >> 2) as usize] += 1.;
        total += 1
    }
    if n > b.len() * 2 {
        let mut q = vec![0; b.len()];
        f.seek(SeekFrom::Start((n / 2 - q.len() / 2) as u64))
            .map_err(|e| e.to_string())?;
        f.read_exact(&mut q).map_err(|e| e.to_string())?;
        if policy >= 5 {
            add_sketch(&q, &mut sk)
        }
        for ch in q {
            h[(ch >> 2) as usize] += 1.;
            total += 1
        }
    }
    for v in &mut h {
        *v /= total as f32
    }
    Ok(Some((key, h, sk)))
}
struct WideBin {
    ids: Vec<usize>,
    size: usize,
    h: [f32; 64],
    sk: [u64; K],
}
pub fn arrange_wide(entries: &mut Vec<E>, cap: usize, policy: u8) -> R<Vec<usize>> {
    if cap < 65536 || cap > 16 << 20 || !(3..=6).contains(&policy) {
        return Err("wide group cap/policy".into());
    }
    let mut families: BTreeMap<String, Vec<(usize, [f32; 64], [u64; K])>> = BTreeMap::new();
    let mut other = Vec::new();
    let mut other_ids = BTreeMap::new();
    for (id, x) in entries.iter().enumerate() {
        if x.2 as usize <= cap && x.2 != 0 {
            if let Some((key, h, sk)) = wide_class(x, policy)? {
                families.entry(key).or_default().push((id, h, sk));
                continue;
            }
        }
        other_ids.insert(x.1.clone(), id);
        other.push(x.clone());
    }
    let mut plans = Vec::<Vec<usize>>::new();
    let old = arrange(&mut other, cap, 2)?;
    let mut i = 0;
    while i < other.len() {
        let cnt = old[i];
        if cnt == 0 || i + cnt > other.len() {
            return Err("wide legacy plan".into());
        }
        plans.push(other[i..i + cnt].iter().map(|x| other_ids[&x.1]).collect());
        i += cnt
    }
    for (key, mut cand) in families {
        let is_small_pool = key == "small-text" || key == "small-bin";
        if is_small_pool {
            // Sort by (extension, parent_dir, filename) so same-extension & sibling-folder files stay contiguous inside 16 MiB solid BWT pools!
            cand.sort_by(|a, b| {
                let na = entries[a.0].1.as_str();
                let nb = entries[b.0].1.as_str();
                let (da, fa) = na.rsplit_once('/').unwrap_or(("", na));
                let (db, fb) = nb.rsplit_once('/').unwrap_or(("", nb));
                let ea = fa
                    .rsplit_once('.')
                    .map(|(_, e)| e.to_ascii_lowercase())
                    .unwrap_or_default();
                let eb = fb
                    .rsplit_once('.')
                    .map(|(_, e)| e.to_ascii_lowercase())
                    .unwrap_or_default();
                ea.cmp(&eb).then(da.cmp(db)).then(fa.cmp(fb))
            });
            // Sequential solid packing in sorted (ext, dir, file) order to preserve locality without bin scrambling!
            let mut cur_ids: Vec<usize> = Vec::new();
            let mut cur_sz = 0usize;
            for (id, _, _) in cand {
                let n = entries[id].2 as usize;
                if !cur_ids.is_empty() && (cur_sz + n > cap || cur_ids.len() >= 16384) {
                    plans.push(std::mem::take(&mut cur_ids));
                    cur_sz = 0;
                }
                cur_ids.push(id);
                cur_sz += n;
            }
            if !cur_ids.is_empty() {
                plans.push(cur_ids);
            }
            continue;
        } else {
            // Sort largest first to fill bounded bins; stable tie order by archive name.
            cand.sort_by(|a, b| {
                entries[b.0]
                    .2
                    .cmp(&entries[a.0].2)
                    .then(entries[a.0].1.cmp(&entries[b.0].1))
            });
            // For policy6, keep a coarse content-local ordering in each size tier.
            // Size tier retains bin-packing behavior; sketch match also affects bin choice.
            if policy == 6 {
                cand.sort_by(|a, b| {
                    let tier = |i: usize| 63 - entries[i].2.leading_zeros();
                    tier(b.0)
                        .cmp(&tier(a.0))
                        .then(a.2.cmp(&b.2))
                        .then(entries[b.0].2.cmp(&entries[a.0].2))
                        .then(entries[a.0].1.cmp(&entries[b.0].1))
                });
            }
        }
        let max_files = if key.starts_with("PE:") {
            128
        } else if is_small_pool {
            16384
        } else if std::env::var_os("ASYM_T10_WIDE_GROUP").is_some() {
            16384
        } else {
            2048
        };
        let max_dist = if is_small_pool {
            1.05
        } else if policy == 3 {
            0.36
        } else {
            0.42
        };
        let mut bins: Vec<WideBin> = Vec::new();
        for (id, h, sk) in cand {
            let n = entries[id].2 as usize;
            let mut best = None;
            let mut score = f32::MAX;
            for (j, b) in bins.iter().enumerate() {
                if b.size + n > cap || b.ids.len() >= max_files {
                    continue;
                }
                let dist = b.h.iter().zip(h).map(|(a, b)| (a - b).abs()).sum::<f32>() * 0.5;
                if dist <= max_dist {
                    let shared = if policy >= 5 {
                        b.sk.iter()
                            .zip(sk)
                            .filter(|(a, b)| **a == *b && **a != u64::MAX)
                            .count() as f32
                    } else {
                        0.
                    };
                    let rank = dist - (b.size as f32 / cap as f32) * 0.12 - shared * 0.075;
                    if rank < score {
                        score = rank;
                        best = Some(j)
                    }
                }
            }
            if let Some(j) = best {
                let b = &mut bins[j];
                let total = b.size + n;
                for k in 0..64 {
                    b.h[k] = (b.h[k] * b.size as f32 + h[k] * n as f32) / total as f32
                }
                if policy >= 5 {
                    for k in 0..K {
                        b.sk[k] = b.sk[k].min(sk[k]);
                    }
                }
                b.size = total;
                b.ids.push(id)
            } else {
                if bins.len() >= 12 {
                    let j = bins
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, b)| b.size)
                        .unwrap()
                        .0;
                    plans.push(bins.remove(j).ids)
                }
                bins.push(WideBin {
                    ids: vec![id],
                    size: n,
                    h,
                    sk,
                })
            }
        }
        for b in bins {
            plans.push(b.ids)
        }
    }
    plans.sort_by_key(|p| *p.iter().min().unwrap());
    let mut out = Vec::with_capacity(entries.len());
    let mut result = vec![0usize; entries.len()];
    let mut seen = vec![false; entries.len()];
    for ids in plans {
        result[out.len()] = ids.len();
        for id in ids {
            if id >= seen.len() || seen[id] {
                return Err("wide group duplicate".into());
            }
            seen[id] = true;
            out.push(entries[id].clone())
        }
    }
    if out.len() != entries.len() || seen.iter().any(|&v| !v) {
        return Err("wide grouping incomplete".into());
    }
    *entries = out;
    Ok(result)
}
