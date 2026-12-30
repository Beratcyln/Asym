//! Mixed-file planning; no new wire format. Groups/ordering are recorded in the
//! existing manifest. History shortening retains suffix distances and exact bytes.
use std::{collections::BTreeMap, path::PathBuf};
type E = (PathBuf, String, u64);
type R<T> = Result<T, String>;
fn ext(x: &E) -> String {
    x.1.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}
fn text(x: &E) -> bool {
    let e = ext(x);
    if matches!(
        e.as_str(),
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
            | "jsonl"
            | "ndjson"
            | "geojson"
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
    ) {
        return true;
    }
    if std::env::var_os("ASYM_T10_WIDE_GROUP").is_some() {
        if matches!(
            e.as_str(),
            "json"
                | "xsd"
                | "csv"
                | "tsv"
                | "log"
                | "rlib"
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
        ) {
            return true;
        }
        // Universal small/medium-file solid grouping (<=4 MiB non-precompressed files) so mixed/unknown trees compress in 16 MiB solid pools!
        if x.2 > 0
            && x.2 <= 4 * 1024 * 1024
            && !matches!(
                e.as_str(),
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
            )
        {
            return true;
        }
    }
    false
}
pub fn image(d: &[u8]) -> bool {
    d.starts_with(b"\xff\xd8\xff") || d.starts_with(b"\x89PNG\r\n\x1a\n")
}
fn key(x: &E) -> (u8, String) {
    let e = ext(x);
    let k = if text(x) {
        0
    } else if (matches!(
        e.as_str(),
        "exe" | "dll" | "sys" | "efi" | "mui" | "cpl" | "ocx" | "ax" | "drv" | "scr"
    ) || e == "pyd" && crate::pegroup::pyd_enabled())
    {
        1
    } else if matches!(
        e.as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "dds" | "tga" | "ico"
    ) {
        3
    } else if matches!(e.as_str(), "glb" | "gltf") {
        2
    } else {
        4
    };
    (k, if e == "jpeg" { "jpg".into() } else { e })
}
fn plans(starts: &[usize]) -> R<Vec<Vec<usize>>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < starts.len() {
        let n = starts[i];
        if n == 0 || i + n > starts.len() || starts[i + 1..i + n].iter().any(|v| *v != 0) {
            return Err("mixed group geometry".into());
        }
        out.push((i..i + n).collect());
        i += n
    }
    Ok(out)
}
fn output(entries: &mut Vec<E>, p: Vec<Vec<usize>>) -> R<Vec<usize>> {
    let mut out = Vec::with_capacity(entries.len());
    let mut starts = vec![0; entries.len()];
    let mut seen = vec![false; entries.len()];
    for ids in p {
        if ids.is_empty() || out.len() >= starts.len() {
            return Err("mixed empty group".into());
        }
        starts[out.len()] = ids.len();
        for i in ids {
            if i >= seen.len() || seen[i] {
                return Err("mixed duplicate".into());
            }
            seen[i] = true;
            out.push(entries[i].clone())
        }
    }
    if out.len() != entries.len() {
        return Err("mixed plan incomplete".into());
    }
    *entries = out;
    Ok(starts)
}
pub fn order(entries: &mut Vec<E>, starts: &[usize]) -> R<Vec<usize>> {
    let mut p = plans(starts)?;
    p.sort_by_key(|v| {
        let bytes: u64 = v.iter().map(|&i| entries[i].2).sum();
        (key(&entries[v[0]]), std::cmp::Reverse(bytes))
    });
    output(entries, p)
}
#[allow(dead_code)]
pub fn group_text(entries: &mut Vec<E>, cap: usize) -> R<Vec<usize>> {
    group_text_limit(entries, cap, cap)
}
#[allow(dead_code)]
pub fn group_text_limit(entries: &mut Vec<E>, cap: usize, text_cap: usize) -> R<Vec<usize>> {
    group_text_policy(entries, cap, text_cap, 4)
}
pub fn group_text_policy(
    entries: &mut Vec<E>,
    cap: usize,
    text_cap: usize,
    policy: u8,
) -> R<Vec<usize>> {
    let mut texts = Vec::new();
    let mut other = Vec::new();
    let ids = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.1.clone(), i))
        .collect::<BTreeMap<_, _>>();
    // Exclude structured CSV/JSON so their native typed transforms stay available.
    for x in entries.iter() {
        if text(x) {
            texts.push(x.clone())
        } else {
            other.push(x.clone())
        }
    }
    let a = crate::ugroup::arrange_wide(&mut texts, text_cap, policy)?;
    let b = crate::grouping::arrange(&mut other, cap)?;
    let mut p = Vec::new();
    for (list, st) in [(&texts, a), (&other, b)] {
        for group in plans(&st)? {
            p.push(group.iter().map(|i| ids[&list[*i].1]).collect::<Vec<_>>())
        }
    }
    p.sort_by_key(|v| *v.iter().min().unwrap());
    output(entries, p)
}
