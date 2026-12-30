//! SGF1 independent per-semantic-channel frame. Own codec only.
//! Layout and all channels round-trip to the original exact GLB.
use crate::{semglb, texref, ultra};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Condvar, Mutex,
};
/// Global cooperative budget. Each outer file worker must hold a FilePermit
/// for all expensive pack work. Child workers borrow spare slots without
/// waiting: no nested deadlock even when all file workers are active.
pub struct ParallelBudget {
    max: usize,
    available: Mutex<usize>,
    wake: Condvar,
    peak: AtomicUsize,
    child_jobs: AtomicUsize,
}
pub struct FilePermit<'a> {
    budget: &'a ParallelBudget,
    _exclusive: std::marker::PhantomData<std::cell::Cell<()>>,
}
impl ParallelBudget {
    pub fn new(max_slots: usize) -> Self {
        let max = max_slots.clamp(1, 12);
        Self {
            max,
            available: Mutex::new(max),
            wake: Condvar::new(),
            peak: AtomicUsize::new(0),
            child_jobs: AtomicUsize::new(0),
        }
    }
    fn take<'a>(&'a self, available: &mut usize) -> FilePermit<'a> {
        *available -= 1;
        self.peak
            .fetch_max(self.max - *available, Ordering::Relaxed);
        FilePermit {
            budget: self,
            _exclusive: std::marker::PhantomData,
        }
    }
    pub fn enter(&self) -> FilePermit<'_> {
        let mut a = self.available.lock().unwrap_or_else(|e| e.into_inner());
        while *a == 0 {
            a = self.wake.wait(a).unwrap_or_else(|e| e.into_inner());
        }
        self.take(&mut a)
    }
    fn try_enter(&self) -> Option<FilePermit<'_>> {
        if self.max > 4 {
            return None;
        }
        let mut a = self.available.lock().unwrap_or_else(|e| e.into_inner());
        if *a == 0 {
            None
        } else {
            Some(self.take(&mut a))
        }
    }
    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }
    pub fn child_jobs(&self) -> usize {
        self.child_jobs.load(Ordering::Relaxed)
    }
}
impl Drop for FilePermit<'_> {
    fn drop(&mut self) {
        let mut a = self
            .budget
            .available
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *a += 1;
        self.budget.wake.notify_one();
    }
}

type R<T> = Result<T, String>;
const CAP: usize = 16 << 20;
const LAYOUT_CAP: usize = 4 << 20;
const HISTORY_CAP: usize = 64 << 20;
const MAX_CHANNELS: usize = 128;
const HEAD: usize = 36;
const DESC: usize = 12;
const CHUNK: usize = 1 << 20;
fn crc(d: &[u8]) -> u32 {
    crate::match9::crc(d)
}
fn u32at(b: &[u8], p: usize) -> R<usize> {
    Ok(u32::from_le_bytes(
        b.get(p..p.checked_add(4).ok_or("SGF1 integer overflow")?)
            .ok_or("SGF1 truncated integer")?
            .try_into()
            .unwrap(),
    ) as usize)
}
fn put32(b: &mut Vec<u8>, x: usize) {
    b.extend_from_slice(&(x as u32).to_le_bytes())
}
fn write32(b: &mut [u8], p: usize, x: usize) {
    b[p..p + 4].copy_from_slice(&(x as u32).to_le_bytes())
}
fn sample(d: &[u8]) -> Vec<u8> {
    let w = 4096.min(d.len());
    let windows = 8.min(d.len() / w.max(1));
    if windows <= 1 {
        return d.to_vec();
    }
    let mut out = Vec::with_capacity(w * windows);
    for i in 0..windows {
        let p = (d.len() - w) * i / (windows - 1);
        out.extend_from_slice(&d[p..p + w])
    }
    out
}
struct Stored {
    mode: u8,
    data: Vec<u8>,
}
fn plain<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    kind: u8,
    base: u8,
    native: &mut F,
) -> Stored {
    let mode = if kind == 1 { 15 } else { 6 };
    let prepared = ultra::encode_mode(d, mode);
    finish_plain(d, kind, base, native, prepared)
}
fn finish_plain<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    kind: u8,
    base: u8,
    native: &mut F,
    prepared: Option<Vec<u8>>,
) -> Stored {
    let mut best = if let Some(v) = prepared {
        Stored { mode: 1, data: v }
    } else {
        Stored {
            mode: 0,
            data: d.to_vec(),
        }
    };
    if kind == 1 && base >= 2 && d.len() >= 4096 {
        let worthwhile = if base == 3 {
            true
        } else if d.len() < 65536 {
            false
        } else {
            let s = sample(d);
            let u = ultra::encode_mode(&s, 15).map_or(s.len(), |x| x.len());
            native(&s).is_some_and(|v| {
                !v.is_empty()
                    && v.len() * 100 <= u * 90
                    && v.len() as f64 / s.len() as f64
                        <= best.data.len() as f64 / d.len() as f64 - 0.015
            })
        };
        if worthwhile {
            if let Some(v) = native(d) {
                if !v.is_empty() && v.len() < best.data.len() {
                    best = Stored { mode: 2, data: v }
                }
            }
        }
    }
    best
}
fn chunked_prepared<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    base: u8,
    native: &mut F,
    prepared: Option<Vec<Option<Vec<u8>>>>,
) -> Stored {
    let count = d.len().div_ceil(CHUNK);
    let mut out = Vec::new();
    put32(&mut out, count);
    let mut prepared = prepared.map(|v| v.into_iter());
    for c in d.chunks(CHUNK) {
        let s = if let Some(ref mut p) = prepared {
            finish_plain(c, 1, base, native, p.next().expect("parallel chunk count"))
        } else {
            plain(c, 1, base, native)
        };
        out.push(s.mode);
        put32(&mut out, c.len());
        put32(&mut out, s.data.len());
        out.extend_from_slice(&s.data)
    }
    if out.len() < d.len() {
        Stored { mode: 5, data: out }
    } else {
        Stored {
            mode: 0,
            data: d.to_vec(),
        }
    }
}
fn open_plain<F: FnMut(&[u8], usize) -> R<Vec<u8>>>(
    b: &[u8],
    raw: usize,
    mode: u8,
    native: &mut F,
) -> R<Vec<u8>> {
    if raw > CAP {
        return Err("SGF1 raw cap".into());
    }
    let q = match mode {
        0 if b.len() == raw => b.to_vec(),
        1 if !b.is_empty() && b.len() < raw => ultra::decode(b, raw)?,
        2 if !b.is_empty() && b.len() < raw => native(b, raw)?,
        _ => return Err("SGF1 stream mode".into()),
    };
    if q.len() != raw {
        return Err("SGF1 stream size".into());
    }
    Ok(q)
}
fn open_chunk<F: FnMut(&[u8], usize) -> R<Vec<u8>>>(
    b: &[u8],
    raw: usize,
    native: &mut F,
) -> R<Vec<u8>> {
    if raw <= CHUNK || raw > CAP || b.len() < 4 || b.len() >= raw {
        return Err("SGF1 chunk bounds".into());
    }
    let n = u32at(b, 0)?;
    if n != raw.div_ceil(CHUNK) {
        return Err("SGF1 chunk count".into());
    }
    let mut p = 4;
    let mut out = Vec::with_capacity(raw);
    for _ in 0..n {
        if b.len() - p < 9 {
            return Err("SGF1 chunk header".into());
        }
        let m = b[p];
        let r = u32at(b, p + 1)?;
        let z = u32at(b, p + 5)?;
        p += 9;
        if r != CHUNK.min(raw - out.len()) || z > b.len() - p {
            return Err("SGF1 chunk extent".into());
        }
        let x = open_plain(&b[p..p + z], r, m, native)?;
        out.extend_from_slice(&x);
        p += z
    }
    if p != b.len() || out.len() != raw {
        return Err("SGF1 chunk tail".into());
    }
    Ok(out)
}
// Parallel precompute only independent Ultra work, with a small coarse
// task queue; native callbacks stay ordered on the file's original worker.
// Texture refs/duplicates remain sequential (avoid wasted codec work).
fn precompute(
    p: &semglb::Prepared,
    chunks: bool,
    slot: &FilePermit<'_>,
) -> Option<Vec<Option<Vec<Option<Vec<u8>>>>>> {
    const MIN_JOB: usize = 128 << 10;
    const MIN_TOTAL: usize = 512 << 10;
    let mut jobs = Vec::<(usize, &[u8], u8)>::new();
    let mut total = 0usize;
    for (i, (kind, data)) in p.channels.iter().enumerate() {
        if *kind == 2 || data.len() < MIN_JOB {
            continue;
        }
        let mode = if *kind == 1 { 15 } else { 6 };
        if *kind == 1 && chunks && data.len() > CHUNK {
            for c in data.chunks(CHUNK) {
                jobs.push((i, c, mode));
                total += c.len()
            }
        } else {
            jobs.push((i, data.as_slice(), mode));
            total += data.len()
        }
    }
    if jobs.len() < 2 || total < MIN_TOTAL {
        return None;
    }
    let mut permits = Vec::new();
    for _ in 0..3.min(jobs.len() - 1) {
        if let Some(p) = slot.budget.try_enter() {
            permits.push(p)
        } else {
            break;
        }
    }
    if permits.is_empty() {
        return None;
    }
    let budget = slot.budget;
    let next = AtomicUsize::new(0);
    let results = Mutex::new(
        (0..jobs.len())
            .map(|_| None)
            .collect::<Vec<Option<Vec<u8>>>>(),
    );
    let run = |child: bool| loop {
        let k = next.fetch_add(1, Ordering::Relaxed);
        if k >= jobs.len() {
            break;
        }
        let (_, d, m) = jobs[k];
        let z = ultra::encode_mode(d, m);
        results.lock().unwrap_or_else(|e| e.into_inner())[k] = z;
        if child {
            budget.child_jobs.fetch_add(1, Ordering::Relaxed);
        }
    };
    std::thread::scope(|scope| {
        for p in permits {
            let run = &run;
            scope.spawn(move || {
                let _permit = p;
                run(true);
            });
        }
        run(false)
    });
    let raw = results.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<Option<Vec<Option<Vec<u8>>>>> = (0..p.channels.len()).map(|_| None).collect();
    for ((i, _, _), z) in jobs.into_iter().zip(raw) {
        out[i].get_or_insert_with(Vec::new).push(z)
    }
    Some(out)
}
// Policies 1/2/3 fast/selective/native size; +3 enables raw-history refs;
// +6 enables independent 1MiB geometry chunks. Duplicates always allowed.
pub fn encode<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    h: &[u8],
    policy: u8,
    native: F,
) -> Option<Vec<u8>> {
    if !(1..=12).contains(&policy) || d.len() < 64 || d.len() > CAP {
        return None;
    }
    let prepared = semglb::prepare(d)?;
    encode_impl(d, h, policy, prepared, None, native)
}
#[allow(dead_code)]
pub fn encode_parallel<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    h: &[u8],
    policy: u8,
    slot: &FilePermit<'_>,
    native: F,
) -> Option<Vec<u8>> {
    if !(1..=12).contains(&policy) || d.len() < 64 || d.len() > CAP {
        return None;
    }
    let prepared = semglb::prepare(d)?;
    encode_impl(d, h, policy, prepared, Some(slot), native)
}
pub fn encode_prepared<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    h: &[u8],
    policy: u8,
    prepared: semglb::Prepared,
    native: F,
) -> Option<Vec<u8>> {
    encode_impl(d, h, policy, prepared, None, native)
}
pub fn encode_parallel_prepared<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    h: &[u8],
    policy: u8,
    prepared: semglb::Prepared,
    slot: &FilePermit<'_>,
    native: F,
) -> Option<Vec<u8>> {
    encode_impl(d, h, policy, prepared, Some(slot), native)
}
fn encode_impl<F: FnMut(&[u8]) -> Option<Vec<u8>>>(
    d: &[u8],
    h: &[u8],
    policy: u8,
    prepared: semglb::Prepared,
    slot: Option<&FilePermit<'_>>,
    mut native: F,
) -> Option<Vec<u8>> {
    if !(1..=12).contains(&policy) || d.len() < 64 || d.len() > CAP {
        return None;
    }
    let base = (policy - 1) % 3 + 1;
    let use_ref = ((policy - 1) / 3) & 1 != 0;
    let chunks = policy >= 7;
    let h = &h[h.len().saturating_sub(HISTORY_CAP)..];
    if prepared.layout.is_empty()
        || prepared.layout.len() > LAYOUT_CAP
        || prepared.channels.is_empty()
        || prepared.channels.len() > MAX_CHANNELS
    {
        return None;
    }
    if prepared.channels[0].0 != 0
        || prepared.channels.iter().skip(1).any(|(k, _)| *k == 0)
        || prepared.channels.windows(2).any(|x| x[0].0 > x[1].0)
        || prepared
            .channels
            .iter()
            .any(|(k, x)| *k > 2 || x.len() > CAP)
        || prepared
            .channels
            .iter()
            .try_fold(0usize, |a, (_, x)| a.checked_add(x.len()))
            != Some(d.len())
    {
        return None;
    }
    let ls = plain(&prepared.layout, 0, 1, &mut native);
    let mut parallel = slot.and_then(|s| precompute(&prepared, chunks, s));
    let n = prepared.channels.len();
    let mut out = vec![0u8; HEAD + n * DESC];
    out[..4].copy_from_slice(b"SGF1");
    write32(&mut out, 4, d.len());
    write32(&mut out, 12, n);
    write32(&mut out, 16, prepared.layout.len());
    write32(&mut out, 20, ls.data.len());
    out[24] = ls.mode;
    write32(&mut out, 28, crc(d) as usize);
    out.extend_from_slice(&ls.data);
    let mut refs: BTreeMap<(usize, u32), Vec<usize>> = BTreeMap::new();
    let mut index = None;
    let mut need_history = 0usize;
    for (i, (kind, data)) in prepared.channels.iter().enumerate() {
        let mut chosen = None;
        if *kind == 2 && data.len() > 4 {
            let key = (data.len(), crc(data));
            if let Some(ids) = refs.get(&key) {
                for &prior in ids {
                    if prepared.channels[prior].1 == *data {
                        chosen = Some(Stored {
                            mode: 3,
                            data: (prior as u32).to_le_bytes().to_vec(),
                        });
                        break;
                    }
                }
            }
            if chosen.is_none() && use_ref && !h.is_empty() && data.len() >= 16384 {
                let ix = index.get_or_insert_with(|| texref::TexIndex::new(h));
                if let Some(dist) = ix.find(data) {
                    if dist >= data.len() && dist <= h.len() {
                        need_history = need_history.max(dist);
                        chosen = Some(Stored {
                            mode: 4,
                            data: (dist as u32).to_le_bytes().to_vec(),
                        })
                    }
                }
            }
            refs.entry(key).or_default().push(i);
        }
        let chosen = chosen.unwrap_or_else(|| {
            let z = parallel.as_mut().and_then(|v| v[i].take());
            if *kind == 1 && chunks && data.len() > CHUNK {
                chunked_prepared(data, base, &mut native, z)
            } else if let Some(mut q) = z {
                debug_assert_eq!(q.len(), 1);
                finish_plain(data, *kind, base, &mut native, q.pop().unwrap())
            } else {
                plain(data, *kind, base, &mut native)
            }
        });
        let p = HEAD + i * DESC;
        out[p] = *kind;
        out[p + 1] = chosen.mode;
        write32(&mut out, p + 4, data.len());
        write32(&mut out, p + 8, chosen.data.len());
        out.extend_from_slice(&chosen.data);
        if out.len() >= d.len() {
            return None;
        }
    }
    write32(&mut out, 8, need_history);
    out[25] = u8::from(need_history != 0);
    let sum = crc(&out[HEAD..]);
    write32(&mut out, 32, sum as usize);
    (out.len() < d.len()).then_some(out)
}
pub fn needs_history(frame: &[u8]) -> bool {
    frame.len() >= HEAD && &frame[..4] == b"SGF1" && frame[25] == 1
}
pub fn required_history(frame: &[u8]) -> Option<usize> {
    if frame.len() < HEAD
        || &frame[..4] != b"SGF1"
        || frame[25] > 1
        || frame[26..28] != [0; 2]
        || frame[24] > 1
    {
        return None;
    }
    let expected = u32at(frame, 4).ok()?;
    let n = u32at(frame, 8).ok()?;
    let count = u32at(frame, 12).ok()?;
    let raw = u32at(frame, 16).ok()?;
    let stored = u32at(frame, 20).ok()?;
    if !(64..=CAP).contains(&expected)
        || frame.len() >= expected
        || count == 0
        || count > MAX_CHANNELS
        || raw == 0
        || raw > LAYOUT_CAP
        || stored == 0
        || stored > raw
        || HEAD + count * DESC + stored > frame.len()
        || n > HISTORY_CAP
        || (frame[25] == 1) != (n != 0)
    {
        None
    } else {
        Some(n)
    }
}
pub fn decode<F: FnMut(&[u8], usize) -> R<Vec<u8>>>(
    frame: &[u8],
    expected: usize,
    h: &[u8],
    mut native: F,
) -> R<Vec<u8>> {
    if expected < 64
        || expected > CAP
        || frame.len() < HEAD
        || frame.len() >= expected
        || &frame[..4] != b"SGF1"
        || u32at(frame, 4)? != expected
        || frame[25] > 1
        || frame[26..28] != [0; 2]
        || crc(&frame[HEAD..]) != u32at(frame, 32)? as u32
    {
        return Err("SGF1 header/checksum".into());
    }
    let need = u32at(frame, 8)?;
    let count = u32at(frame, 12)?;
    let lr = u32at(frame, 16)?;
    let lz = u32at(frame, 20)?;
    if (frame[25] == 1) != (need != 0)
        || need > h.len()
        || need > HISTORY_CAP
        || count == 0
        || count > MAX_CHANNELS
        || lr == 0
        || lr > LAYOUT_CAP
        || lz == 0
        || lz > lr
        || frame[24] > 1
    {
        return Err("SGF1 layout geometry".into());
    }
    let h = &h[h.len() - need..];
    let mut p = HEAD + count * DESC;
    if p > frame.len() || lz > frame.len() - p {
        return Err("SGF1 layout extent".into());
    }
    let layout = open_plain(&frame[p..p + lz], lr, frame[24], &mut native)?;
    p += lz;
    let mut channels = Vec::<Vec<u8>>::with_capacity(count);
    let mut total = 0usize;
    let mut max_dist = 0usize;
    for i in 0..count {
        let off = HEAD + i * DESC;
        let kind = frame[off];
        let mode = frame[off + 1];
        let raw = u32at(frame, off + 4)?;
        let z = u32at(frame, off + 8)?;
        if kind > 2
            || (i == 0 && kind != 0)
            || (i != 0 && (kind == 0 || kind < frame[off - DESC]))
            || frame[off + 2..off + 4] != [0; 2]
            || raw > expected - total
            || z > frame.len() - p
            || z > raw
        {
            return Err("SGF1 channel geometry".into());
        }
        total += raw;
        let b = &frame[p..p + z];
        p += z;
        let q = match mode {
            0 | 1 => open_plain(b, raw, mode, &mut native)?,
            2 if kind == 1 => open_plain(b, raw, mode, &mut native)?,
            3 if kind == 2 && z == 4 && raw > 4 => {
                let id = u32at(b, 0)?;
                if id >= i || frame[HEAD + id * DESC] != 2 || channels[id].len() != raw {
                    return Err("SGF1 duplicate geometry".into());
                }
                channels[id].clone()
            }
            4 if kind == 2 && z == 4 && raw > 4 => {
                let dist = u32at(b, 0)?;
                if dist < raw || dist > h.len() {
                    return Err("SGF1 history reference bounds".into());
                }
                max_dist = max_dist.max(dist);
                h[h.len() - dist..h.len() - dist + raw].to_vec()
            }
            5 if kind == 1 => open_chunk(b, raw, &mut native)?,
            _ => return Err("SGF1 channel mode".into()),
        };
        if q.len() != raw {
            return Err("SGF1 output channel size".into());
        }
        channels.push(q)
    }
    if p != frame.len() || total != expected || max_dist != need {
        return Err("SGF1 frame tail/history".into());
    }
    let d = semglb::restore(&layout, &channels, expected)?;
    if d.len() != expected || crc(&d) != u32at(frame, 28)? as u32 {
        return Err("SGF1 content checksum".into());
    }
    Ok(d)
}
