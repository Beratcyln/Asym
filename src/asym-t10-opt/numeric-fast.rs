#![allow(dead_code)]
use std::{collections::HashMap, fs, io::Write, sync::OnceLock, time::Instant};
type R<T> = Result<T, &'static str>;
#[inline]
fn word<const W: usize>(d: &[u8], p: usize) -> u64 {
    match W {
        2 => u16::from_le_bytes(d[p..p + 2].try_into().unwrap()) as u64,
        4 => u32::from_le_bytes(d[p..p + 4].try_into().unwrap()) as u64,
        _ => u64::from_le_bytes(d[p..p + 8].try_into().unwrap()),
    }
}
fn apply<const W: usize, const KIND: u8, const INV: bool>(b: &[u8], out: &mut [u8]) {
    let n = b.len() / W;
    let mask = if W == 8 {
        u64::MAX
    } else {
        (1u64 << (W * 8)) - 1
    };
    let mut prev = 0u64;
    if INV {
        for i in 0..n {
            let mut v = 0u64;
            for j in 0..W {
                v |= (b[j * n + i] as u64) << (8 * j)
            }
            let x = match KIND {
                1 => prev ^ v,
                2 => prev.wrapping_add(v) & mask,
                _ => v,
            };
            prev = x;
            for j in 0..W {
                out[i * W + j] = (x >> (8 * j)) as u8
            }
        }
    } else {
        for i in 0..n {
            let v = word::<W>(b, i * W);
            let x = match KIND {
                1 => v ^ prev,
                2 => v.wrapping_sub(prev) & mask,
                _ => v,
            };
            prev = v;
            for j in 0..W {
                out[j * n + i] = (x >> (8 * j)) as u8
            }
        }
    }
    out[n * W..].copy_from_slice(&b[n * W..]);
}
fn trans<const INV: bool>(b: &[u8], out: &mut [u8], m: u8) {
    match m {
        0 => out.copy_from_slice(b),
        1 => apply::<2, 0, INV>(b, out),
        2 => apply::<2, 1, INV>(b, out),
        3 => apply::<2, 2, INV>(b, out),
        4 => apply::<4, 0, INV>(b, out),
        5 => apply::<4, 1, INV>(b, out),
        6 => apply::<4, 2, INV>(b, out),
        7 => apply::<8, 0, INV>(b, out),
        8 => apply::<8, 1, INV>(b, out),
        9 => apply::<8, 2, INV>(b, out),
        _ => unreachable!(),
    }
}
fn cost(b: &[u8]) -> f64 {
    static T: OnceLock<[f64; 257]> = OnceLock::new();
    let t = T.get_or_init(|| {
        std::array::from_fn(|i| {
            if i == 0 {
                0.0
            } else {
                (i as f64) * (i as f64).log2()
            }
        })
    });
    let mut v = (b.len() * 8) as f64;
    for c in b.chunks_exact(256) {
        let mut h = [0u16; 256];
        for &x in c {
            h[x as usize] += 1
        }
        for &n in &h {
            v -= t[n as usize]
        }
    }
    v
}
fn choose(b: &[u8], out: &mut [u8], scratch: &mut [u8; 4096]) -> u8 {
    if b.first().is_none_or(|&a| b.iter().all(|&x| x == a)) {
        out.copy_from_slice(b);
        return 0;
    }
    let mut best = cost(b);
    let mut mode = 0;
    let temp = &mut scratch[..b.len()];
    for m in 1..=9 {
        trans::<false>(b, temp, m);
        let c = cost(temp);
        if c < best - 96.0 {
            best = c;
            mode = m;
            out.copy_from_slice(temp)
        }
    }
    if mode == 0 {
        out.copy_from_slice(b)
    }
    mode
}
#[inline]
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
fn fingerprint(b: &[u8]) -> u64 {
    if b.len() < 32 {
        return b.iter().fold(b.len() as u64, |a, &x| mix(a ^ x as u64));
    }
    let n = b.len();
    let q = |p| u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
    mix(q(0)
        ^ q(n / 4).rotate_left(13)
        ^ q(n / 2).rotate_left(29)
        ^ q(n - 8).rotate_left(47)
        ^ n as u64)
}
fn threads() -> usize {
    std::env::var("ZP_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(4)
        .clamp(1, 12)
}
fn encode_chunk(d: &[u8], meta: &mut [u8], body: &mut [u8]) -> usize {
    let mut cache = HashMap::<u64, usize>::with_capacity(meta.len().min(65536));
    let mut scratch = [0u8; 4096];
    let mut hits = 0;
    for (i, b) in d.chunks(4096).enumerate() {
        let p = i * 4096;
        let z = b.len();
        let k = fingerprint(b);
        if let Some(&j) = cache.get(&k) {
            let a = j * 4096;
            if a + z <= p && z == (d.len() - a).min(4096) && d[a..a + z] == *b {
                meta[i] = meta[j];
                body.copy_within(a..a + z, p);
                hits += 1;
                continue;
            }
        }
        meta[i] = choose(b, &mut body[p..p + z], &mut scratch);
        if cache.len() < 65536 || cache.contains_key(&k) {
            cache.insert(k, i);
        }
    }
    hits
}
pub(crate) fn encode(d: &[u8]) -> R<Vec<u8>> {
    let count = d.len().div_ceil(4096);
    let mut out = Vec::with_capacity(12 + count + d.len());
    out.extend(b"NSC1");
    out.extend_from_slice(&(d.len() as u64).to_le_bytes());
    out.resize(12 + count + d.len(), 0);
    if count == 0 {
        return Ok(out);
    }
    let (meta, body) = out[12..].split_at_mut(count);
    let step = count.div_ceil(threads());
    let chunk = step * 4096;
    let hits = std::thread::scope(|sc| {
        let mut jobs = Vec::new();
        for ((d, m), o) in d
            .chunks(chunk)
            .zip(meta.chunks_mut(step))
            .zip(body.chunks_mut(chunk))
        {
            jobs.push(sc.spawn(move || encode_chunk(d, m, o)))
        }
        jobs.into_iter().map(|j| j.join().unwrap()).sum::<usize>()
    });
    eprintln!("numeric exact cache {hits}/{count} blocks");
    Ok(out)
}
pub(crate) fn decode(d: &[u8]) -> R<Vec<u8>> {
    if d.len() < 12 || d[..4] != *b"NSC1" {
        return Err("magic");
    }
    let n = u64::from_le_bytes(d[4..12].try_into().unwrap()) as usize;
    let count = n.div_ceil(4096);
    if n > 2usize << 30 || d.len() != 12 + count + n {
        return Err("size");
    }
    let m = &d[12..12 + count];
    if m.iter().any(|&x| x > 9) {
        return Err("mode");
    }
    let body = &d[12 + count..];
    let mut out = vec![0; n];
    if count == 0 {
        return Ok(out);
    }
    let step = count.div_ceil(threads());
    let chunk = step * 4096;
    std::thread::scope(|sc| {
        for ((ms, bs), o) in m
            .chunks(step)
            .zip(body.chunks(chunk))
            .zip(out.chunks_mut(chunk))
        {
            sc.spawn(move || {
                for ((&m, b), o) in ms.iter().zip(bs.chunks(4096)).zip(o.chunks_mut(4096)) {
                    trans::<true>(b, o, m)
                }
            });
        }
    });
    Ok(out)
}

// Decode one canonical NSC1 byte stream held in independent, ordered
// verified archive shards. No giant concatenation allocation or disk file.
pub(crate) fn decode_scattered(shards: &[Vec<u8>]) -> R<Vec<u8>> {
    if shards.is_empty() || shards.iter().any(Vec::is_empty) {
        return Err("empty numeric shard");
    }
    let mut offsets = Vec::with_capacity(shards.len() + 1);
    offsets.push(0usize);
    for s in shards {
        let n = offsets
            .last()
            .unwrap()
            .checked_add(s.len())
            .ok_or("numeric shard size")?;
        offsets.push(n);
    }
    let total = *offsets.last().unwrap();
    fn range_copy(shards: &[Vec<u8>], offsets: &[usize], mut p: usize, out: &mut [u8]) -> R<()> {
        if p > *offsets.last().unwrap() || out.len() > offsets.last().unwrap() - p {
            return Err("numeric shard bounds");
        }
        let mut k = offsets.partition_point(|&x| x <= p).saturating_sub(1);
        let mut at = 0;
        while at < out.len() {
            let off = p - offsets[k];
            let n = (out.len() - at).min(shards[k].len() - off);
            out[at..at + n].copy_from_slice(&shards[k][off..off + n]);
            p += n;
            at += n;
            k += 1;
        }
        Ok(())
    }
    let mut h = [0u8; 12];
    range_copy(shards, &offsets, 0, &mut h)?;
    if h[..4] != *b"NSC1" {
        return Err("magic");
    }
    let n = u64::from_le_bytes(h[4..12].try_into().unwrap()) as usize;
    let count = n.div_ceil(4096);
    if n > 2usize << 30 || 12 + count + n != total {
        return Err("numeric shard geometry");
    }
    let mut modes = vec![0u8; count];
    range_copy(shards, &offsets, 12, &mut modes)?;
    if modes.iter().any(|&m| m > 9) {
        return Err("mode");
    }
    let mut out = vec![0u8; n];
    if n == 0 {
        return Ok(out);
    }
    let step = count.div_ceil(threads());
    let chunk = step * 4096;
    let body = 12 + count;
    std::thread::scope(|sc| -> R<()> {
        let mut jobs = Vec::new();
        for (worker, (ms, output)) in modes.chunks(step).zip(out.chunks_mut(chunk)).enumerate() {
            let offsets = &offsets;
            let p0 = body + worker * chunk;
            jobs.push(sc.spawn(move || -> R<()> {
                let mut scratch = [0u8; 4096];
                let mut p = p0;
                let mut k = offsets.partition_point(|&x| x <= p).saturating_sub(1);
                for (&m, o) in ms.iter().zip(output.chunks_mut(4096)) {
                    let len = o.len();
                    while k + 1 < offsets.len() && p >= offsets[k + 1] {
                        k += 1
                    }
                    let off = p - offsets[k];
                    if off + len <= shards[k].len() {
                        trans::<true>(&shards[k][off..off + len], o, m)
                    } else {
                        range_copy(shards, offsets, p, &mut scratch[..len])?;
                        trans::<true>(&scratch[..len], o, m);
                    }
                    p += len;
                }
                Ok(())
            }));
        }
        for j in jobs {
            j.join().map_err(|_| "numeric shard worker")??
        }
        Ok(())
    })?;
    Ok(out)
}
fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 4 {
        return Err("encode|decode input output".into());
    }
    let t = Instant::now();
    let d = fs::read(&a[2]).map_err(|e| e.to_string())?;
    let v = match a[1].as_str() {
        "encode" => encode(&d),
        "decode" => decode(&d),
        _ => Err("mode"),
    }
    .map_err(|e| e.to_string())?;
    let mut o = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&a[3])
        .map_err(|e| e.to_string())?;
    o.write_all(&v).map_err(|e| e.to_string())?;
    eprintln!(
        "{} -> {} in {:.4}s",
        d.len(),
        v.len(),
        t.elapsed().as_secs_f64()
    );
    Ok(())
}
