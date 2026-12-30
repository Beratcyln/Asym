//! Bounded, deterministic grouping of similar small text files.
//! No data-dependent compression trials; geometry is a routing heuristic.
use crate::filters;
use std::{collections::BTreeMap, fs::File, io::Read, path::PathBuf};
type Entry = (PathBuf, String, u64);
const MAX_MEMBER: usize = 512 << 10;
const MIN_MEMBER: usize = 256;
const MIN_GROUP: usize = 64 << 10;
const MAX_GROUP_FILES: usize = 2048;
const SAMPLE: usize = 8192;
const MAX_DIVERGENCE: f64 = 0.29;
struct Candidate {
    id: usize,
    size: usize,
    h: [f64; 256],
}
struct Bin {
    ids: Vec<usize>,
    size: usize,
    h: [f64; 256],
}
fn classify(x: &Entry, cap: usize) -> Result<Option<Candidate>, String> {
    let size = x.2 as usize;
    if size < MIN_MEMBER || size > MAX_MEMBER.min(cap / 2) {
        return Ok(None);
    }
    let ext = x.1.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    // Structured tables and JSON records retain per-file typed/ordinary routes.
    if matches!(
        ext.as_str(),
        "csv" | "tsv" | "json" | "geojson" | "xml" | "log"
    ) {
        return Ok(None);
    }
    if filters::family(&x.1).is_none()
        && !matches!(
            ext.as_str(),
            "rst" | "toml" | "ini" | "cfg" | "yaml" | "yml" | "sh" | "bat" | "cmake" | "txt"
        )
    {
        return Ok(None);
    }
    let mut f = File::open(&x.0).map_err(|e| e.to_string())?;
    let mut b = vec![0; size.min(SAMPLE)];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    if !filters::textish(&b) || b.starts_with(b"MZ") || b.starts_with(b"SQLite format 3\0") {
        return Ok(None);
    }
    let mut h = [0f64; 256];
    for x in b.iter() {
        h[*x as usize] += 1.;
    }
    let mut ent = 0.;
    for p in &mut h {
        *p /= b.len() as f64;
        if *p > 0. {
            ent -= *p * p.log2();
        }
    }
    if ent > 7.2 {
        return Ok(None);
    }
    Ok(Some(Candidate { id: 0, size, h }))
}
fn family(name: &str) -> String {
    filters::family(name)
        .unwrap_or_else(|| name.rsplit('.').next().unwrap_or("").to_ascii_lowercase())
}
fn dist(a: &[f64; 256], b: &[f64; 256]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f64>() * 0.5
}
fn emit(bin: Bin, plans: &mut Vec<Vec<usize>>) {
    if bin.ids.len() >= 3 && bin.size >= MIN_GROUP {
        plans.push(bin.ids)
    } else {
        for id in bin.ids {
            plans.push(vec![id]);
        }
    }
}
pub fn arrange(entries: &mut Vec<Entry>, cap: usize) -> Result<Vec<usize>, String> {
    if cap < MIN_GROUP || cap > 16 << 20 {
        return Err("group cap".into());
    }
    let mut families = BTreeMap::<String, Vec<Candidate>>::new();
    let mut plans = Vec::<Vec<usize>>::new();
    for (i, x) in entries.iter().enumerate() {
        if let Some(mut c) = classify(x, cap)? {
            c.id = i;
            families.entry(family(&x.1)).or_default().push(c)
        } else {
            plans.push(vec![i]);
        }
    }
    for mut candidates in families.into_values() {
        candidates.sort_by(|a, b| entries[a.id].1.cmp(&entries[b.id].1));
        let mut bins = Vec::<Bin>::new();
        for c in candidates {
            // Four bounded clusters per family, no all-pairs search.
            let mut best = None;
            let mut distance = MAX_DIVERGENCE;
            for (i, b) in bins.iter().enumerate() {
                if b.size + c.size > cap || b.ids.len() >= MAX_GROUP_FILES {
                    continue;
                }
                let d = dist(&b.h, &c.h);
                if d <= distance {
                    distance = d;
                    best = Some(i)
                }
            }
            if let Some(i) = best {
                let b = &mut bins[i];
                let total = b.size + c.size;
                let a = b.size as f64 / total as f64;
                let z = c.size as f64 / total as f64;
                for j in 0..256 {
                    b.h[j] = b.h[j] * a + c.h[j] * z;
                }
                b.size = total;
                b.ids.push(c.id);
            } else {
                if bins.len() == 4 {
                    // Finish largest pending cluster (often full); ties preserve first index.
                    let i = bins
                        .iter()
                        .enumerate()
                        .max_by_key(|(i, b)| (b.size, std::cmp::Reverse(*i)))
                        .unwrap()
                        .0;
                    emit(bins.remove(i), &mut plans);
                }
                bins.push(Bin {
                    ids: vec![c.id],
                    size: c.size,
                    h: c.h,
                });
            }
        }
        for b in bins {
            emit(b, &mut plans)
        }
    }
    plans.sort_by_key(|p| *p.iter().min().unwrap());
    let mut reordered = Vec::with_capacity(entries.len());
    let mut starts = vec![0usize; entries.len()];
    let mut seen = vec![false; entries.len()];
    for ids in plans {
        starts[reordered.len()] = ids.len();
        for id in ids {
            if seen[id] {
                return Err("duplicate group plan".into());
            }
            seen[id] = true;
            reordered.push(entries[id].clone());
        }
    }
    if reordered.len() != entries.len() || seen.iter().any(|x| !*x) {
        return Err("group plan incomplete".into());
    }
    *entries = reordered;
    Ok(starts)
}
