// TTC2: 100% original lossless TrueType Collection (.ttc / ttcf) glyf+loca+table lane splitter
// + parallel LZM9/DP/native29 compression container for CJK/Unicode .ttc fonts of ANY size (up to 256 MiB).
use crate::codec::Codec;
use crate::match9;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

type R<T> = Result<T, String>;
pub const MAGIC: &[u8; 4] = b"TTC2";
const MAX_TTC: usize = 256 << 20;
const NUM_LANES: usize = 7; // 0=rest(non-glyf), 1=ghdr(planed), 2=inst, 3=flags, 4=xcoords, 5=ycoords, 6=tail

#[inline(always)]
fn u16b(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
#[inline(always)]
fn u32b(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
#[inline(always)]
fn u32l(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}

pub fn is_ttc_header(b: &[u8]) -> bool {
    b.len() >= 16 && &b[..4] == b"ttcf"
}

pub fn is_ttf_header(b: &[u8]) -> bool {
    b.len() >= 64 && (&b[..4] == b"\0\x01\0\0" || &b[..4] == b"true")
}

struct TtcMeta {
    go: usize,
    gl: usize,
    lo: usize,
    _ll: usize,
    loca_w: usize,
    nglyph: usize,
    loca: Vec<usize>,
    planes: Vec<(usize, usize)>,
}

fn parse_ttc(d: &[u8]) -> Option<TtcMeta> {
    if d.len() < 64 || d.len() > MAX_TTC || !(is_ttc_header(d) || is_ttf_header(d)) {
        return None;
    }
    let mut face_offsets = Vec::new();
    if is_ttc_header(d) {
        let nfonts = u32b(d, 8)?;
        if nfonts == 0 || nfonts > 64 || 12 + nfonts * 4 > d.len() {
            return None;
        }
        face_offsets.reserve(nfonts);
        for fi in 0..nfonts {
            face_offsets.push(u32b(d, 12 + fi * 4)?);
        }
    } else {
        face_offsets.push(0);
    }
    let mut glyf_set: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut loca_set: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut head_first: Option<(usize, usize)> = None;
    let mut maxp_first: Option<(usize, usize)> = None;
    let mut plane_set: BTreeSet<(usize, usize)> = BTreeSet::new();

    for fo in face_offsets {
        if fo + 12 > d.len() {
            return None;
        }
        let nt = u16b(d, fo + 4)?;
        if nt == 0 || nt > 128 || fo + 12 + nt * 16 > d.len() {
            return None;
        }
        for j in 0..nt {
            let p = fo + 12 + j * 16;
            let tag = &d[p..p + 4];
            let off = u32b(d, p + 8)?;
            let len = u32b(d, p + 12)?;
            let end = off.checked_add(len)?;
            if end > d.len() {
                return None;
            }
            match tag {
                b"glyf" if len > 0 => {
                    glyf_set.insert((off, len));
                }
                b"loca" if len > 0 => {
                    loca_set.insert((off, len));
                }
                b"head" if head_first.is_none() => head_first = Some((off, len)),
                b"maxp" if maxp_first.is_none() => maxp_first = Some((off, len)),
                b"GPOS" | b"GSUB" | b"hmtx" | b"vmtx" | b"kern" | b"cmap" if len >= 1024 => {
                    plane_set.insert((off, len));
                }
                _ => {}
            }
        }
    }
    // Require exactly one shared glyf + one shared loca table
    if glyf_set.len() != 1 || loca_set.len() != 1 {
        return None;
    }
    let (go, gl) = *glyf_set.iter().next()?;
    let (lo, ll) = *loca_set.iter().next()?;
    let (ho, hl) = head_first?;
    let (mo, ml) = maxp_first?;
    if hl < 54 || ml < 6 || gl < 4096 {
        return None;
    }
    // Ensure glyf does not overlap loca, head, maxp, or planes
    let ge = go + gl;
    let le = lo + ll;
    if !(ge <= lo || le <= go) || !(ge <= ho || ho + hl <= go) || !(ge <= mo || mo + ml <= go) {
        return None;
    }
    let form = u16b(d, ho + 50)?;
    let nglyph = u16b(d, mo + 4)?;
    let w = match form {
        0 => 2,
        1 => 4,
        _ => return None,
    };
    if nglyph == 0 || (nglyph + 1).checked_mul(w)? > ll {
        return None;
    }
    let mut loca = Vec::with_capacity(nglyph + 1);
    let mut last = 0usize;
    for j in 0..=nglyph {
        let q = lo + j * w;
        let z = if w == 2 { u16b(d, q)? * 2 } else { u32b(d, q)? };
        if z < last || z > gl || (j == 0 && z != 0) {
            return None;
        }
        loca.push(z);
        last = z;
    }
    // Keep only non-overlapping plane tables that don't intersect glyf or loca
    let mut planes = Vec::new();
    let mut prev_end = 0usize;
    for (po, pl) in plane_set {
        let pe = po + pl;
        if !(pe <= go || ge <= po) || !(pe <= lo || le <= po) {
            continue;
        }
        if po >= prev_end {
            planes.push((po, pl));
            prev_end = pe;
        }
    }
    Some(TtcMeta {
        go,
        gl,
        lo,
        _ll: ll,
        loca_w: w,
        nglyph,
        loca,
        planes,
    })
}

fn flags_len(d: &[u8], points: usize) -> Option<(usize, usize, usize)> {
    let (mut p, mut seen, mut xs, mut ys) = (0usize, 0usize, 0usize, 0usize);
    while seen < points {
        let a = *d.get(p)?;
        p += 1;
        let count = if a & 8 != 0 {
            let x = *d.get(p)? as usize;
            p += 1;
            x + 1
        } else {
            1
        };
        if count > points - seen {
            return None;
        }
        seen += count;
        xs += count
            * if a & 2 != 0 {
                1
            } else if a & 16 != 0 {
                0
            } else {
                2
            };
        ys += count
            * if a & 4 != 0 {
                1
            } else if a & 32 != 0 {
                0
            } else {
                2
            };
    }
    Some((p, xs, ys))
}

fn coord_runs(
    mut d: &[u8],
    mut points: usize,
    mut f: impl FnMut(u8, usize) -> Option<()>,
) -> Option<()> {
    while points > 0 {
        let a = *d.first()?;
        d = &d[1..];
        let n = if a & 8 != 0 {
            let n = *d.first()? as usize + 1;
            d = &d[1..];
            n
        } else {
            1
        };
        if n > points {
            return None;
        }
        f(a, n)?;
        points -= n;
    }
    Some(())
}

#[inline]
fn cw(a: u8, axis: usize) -> usize {
    let (short, same) = if axis == 0 { (2, 16) } else { (4, 32) };
    if a & short != 0 {
        1
    } else if a & same != 0 {
        0
    } else {
        2
    }
}

fn take<'a>(lane: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let a = lane.get(..n)?;
    *lane = &lane[n..];
    Some(a)
}

fn coord_split(
    flag: &[u8],
    points: usize,
    axis: usize,
    mut bytes: &[u8],
    out: &mut [Vec<u8>; 3],
) -> Option<()> {
    coord_runs(flag, points, |a, n| {
        match cw(a, axis) {
            1 => out[0].extend_from_slice(take(&mut bytes, n)?),
            2 => {
                let b = take(&mut bytes, n.checked_mul(2)?)?;
                for v in b.chunks_exact(2) {
                    out[1].push(v[0]);
                    out[2].push(v[1]);
                }
            }
            _ => {}
        }
        Some(())
    })?;
    if !bytes.is_empty() {
        return None;
    }
    Some(())
}

fn coord_restore(
    flag: &[u8],
    points: usize,
    axis: usize,
    lanes: &mut [&[u8]; 3],
    out: &mut [u8],
) -> Option<()> {
    let mut p = 0usize;
    coord_runs(flag, points, |a, n| {
        match cw(a, axis) {
            1 => {
                let end = p.checked_add(n)?;
                out.get_mut(p..end)?
                    .copy_from_slice(take(&mut lanes[0], n)?);
                p = end;
            }
            2 => {
                let end = p.checked_add(n.checked_mul(2)?)?;
                let hi = take(&mut lanes[1], n)?;
                let lo = take(&mut lanes[2], n)?;
                for (i, b) in out.get_mut(p..end)?.chunks_exact_mut(2).enumerate() {
                    b[0] = hi[i];
                    b[1] = lo[i];
                }
                p = end;
            }
            _ => {}
        }
        Some(())
    })?;
    if p != out.len() {
        return None;
    }
    Some(())
}

fn plane2(d: &mut [u8], inv: bool) {
    let n = d.len() / 2;
    let old = d[..n * 2].to_vec();
    if inv {
        for i in 0..n {
            d[2 * i] = old[i];
            d[2 * i + 1] = old[n + i];
        }
    } else {
        for i in 0..n {
            d[i] = old[2 * i];
            d[n + i] = old[2 * i + 1];
        }
    }
}

fn loca_delta(buf: &mut [u8], n: usize, w: usize, inv: bool) {
    let count = n * w;
    let mut tmp = vec![0u8; count];
    let mut prev = 0u32;
    for i in 0..n {
        if !inv {
            let mut val = 0u32;
            for j in 0..w {
                val = (val << 8) | buf[i * w + j] as u32;
            }
            let delta = val.wrapping_sub(prev);
            prev = val;
            for j in 0..w {
                tmp[j * n + i] = (delta >> ((w - 1 - j) * 8)) as u8;
            }
        } else {
            let mut delta = 0u32;
            for j in 0..w {
                delta = (delta << 8) | buf[j * n + i] as u32;
            }
            prev = prev.wrapping_add(delta);
            if w == 2 {
                prev &= 0xffff;
            }
            for j in 0..w {
                tmp[i * w + j] = (prev >> ((w - 1 - j) * 8)) as u8;
            }
        }
    }
    buf[..count].copy_from_slice(&tmp);
}

fn forward_lanes(d: &[u8]) -> Option<(usize, usize, [Vec<u8>; NUM_LANES])> {
    let m = parse_ttc(d)?;
    let mut glanes: [Vec<u8>; 6] = std::array::from_fn(|_| Vec::new());
    let mut coord: [[Vec<u8>; 3]; 2] = std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
    let g = &d[m.go..m.go + m.gl];
    for w in m.loca.windows(2) {
        let b = &g[w[0]..w[1]];
        if b.is_empty() {
            continue;
        }
        let head = b.get(..10)?;
        glanes[0].extend_from_slice(head);
        let nc = u16b(b, 0)? as u16 as i16;
        if nc < 0 {
            glanes[5].extend_from_slice(&b[10..]);
            continue;
        }
        let ne = 10 + nc as usize * 2;
        let il = u16b(b, ne)?;
        let start = ne + 2;
        let end = start.checked_add(il)?;
        let points = if nc == 0 { 0 } else { u16b(b, ne - 2)? + 1 };
        glanes[0].extend_from_slice(b.get(10..start)?);
        glanes[1].extend_from_slice(b.get(start..end)?);
        let (fl, xl, yl) = flags_len(b.get(end..)?, points)?;
        let a = end.checked_add(fl)?;
        let x = a.checked_add(xl)?;
        let y = x.checked_add(yl)?;
        glanes[2].extend_from_slice(b.get(end..a)?);
        coord_split(b.get(end..a)?, points, 0, b.get(a..x)?, &mut coord[0])?;
        coord_split(b.get(end..a)?, points, 1, b.get(x..y)?, &mut coord[1])?;
        glanes[5].extend_from_slice(b.get(y..)?);
    }
    glanes[5].extend_from_slice(g.get(*m.loca.last()?..)?);
    for axis in 0..2 {
        for c in &coord[axis] {
            glanes[3 + axis].extend_from_slice(c);
        }
    }
    plane2(&mut glanes[0], false);
    if glanes.iter().map(|v| v.len()).sum::<usize>() != m.gl {
        return None;
    }

    // Build non-glyf rest buffer (transform loca + 2B planes in a copy of d excluding glyf)
    let mut raw = d.to_vec();
    let loca_cnt = (m.nglyph + 1) * m.loca_w;
    loca_delta(
        &mut raw[m.lo..m.lo + loca_cnt],
        m.nglyph + 1,
        m.loca_w,
        false,
    );
    for &(po, pl) in &m.planes {
        plane2(&mut raw[po..po + pl], false);
    }
    let mut rest = Vec::with_capacity(d.len() - m.gl);
    rest.extend_from_slice(&raw[..m.go]);
    rest.extend_from_slice(&raw[m.go + m.gl..]);

    let [l0, l1, l2, l3, l4, l5] = glanes;
    Some((m.go, m.gl, [rest, l0, l1, l2, l3, l4, l5]))
}

fn inverse_lanes(
    expected: usize,
    go: usize,
    gl: usize,
    lanes: &[Vec<u8>; NUM_LANES],
) -> R<Vec<u8>> {
    let ge = go.checked_add(gl).ok_or("TTC2 glyf ovf")?;
    if ge > expected || lanes[0].len() != expected - gl {
        return Err("TTC2 rest len".into());
    }
    let mut out = vec![0u8; expected];
    out[..go].copy_from_slice(&lanes[0][..go]);
    out[ge..].copy_from_slice(&lanes[0][go..]);

    // First locate head/maxp/loca/planes via ttcf or single-TTF directory (untouched since directory precedes glyf/loca)
    // Note: loca is currently delta-encoded, so parse_ttc cannot read loca values until we reverse loca_delta!
    if expected < 64 || !(is_ttc_header(&out) || is_ttf_header(&out)) {
        return Err("TTC2 bad ttcf".into());
    }
    let mut face_offsets = Vec::new();
    if is_ttc_header(&out) {
        let nfonts = u32b(&out, 8).ok_or("TTC2 nfonts")?;
        if nfonts == 0 || nfonts > 64 || 12 + nfonts * 4 > expected {
            return Err("TTC2 nfonts bounds".into());
        }
        for fi in 0..nfonts {
            face_offsets.push(u32b(&out, 12 + fi * 4).ok_or("TTC2 fo")?);
        }
    } else {
        face_offsets.push(0);
    }
    let mut loca_span: Option<(usize, usize)> = None;
    let mut head_span: Option<(usize, usize)> = None;
    let mut maxp_span: Option<(usize, usize)> = None;
    let mut plane_set: BTreeSet<(usize, usize)> = BTreeSet::new();
    for fo in face_offsets {
        let nt = u16b(&out, fo + 4).ok_or("TTC2 nt")?;
        for j in 0..nt {
            let p = fo + 12 + j * 16;
            let tag = out.get(p..p + 4).ok_or("TTC2 tag")?;
            let off = u32b(&out, p + 8).ok_or("TTC2 toff")?;
            let len = u32b(&out, p + 12).ok_or("TTC2 tlen")?;
            if off.checked_add(len).map_or(true, |e| e > expected) {
                return Err("TTC2 table bounds".into());
            }
            match tag {
                b"loca" if len > 0 && loca_span.is_none() => loca_span = Some((off, len)),
                b"head" if head_span.is_none() => head_span = Some((off, len)),
                b"maxp" if maxp_span.is_none() => maxp_span = Some((off, len)),
                b"GPOS" | b"GSUB" | b"hmtx" | b"vmtx" | b"kern" | b"cmap" if len >= 1024 => {
                    plane_set.insert((off, len));
                }
                _ => {}
            }
        }
    }
    let (lo, ll) = loca_span.ok_or("TTC2 missing loca")?;
    let (ho, hl) = head_span.ok_or("TTC2 missing head")?;
    let (mo, ml) = maxp_span.ok_or("TTC2 missing maxp")?;
    if hl < 54 || ml < 6 {
        return Err("TTC2 head/maxp".into());
    }
    let form = u16b(&out, ho + 50).ok_or("TTC2 form")?;
    let nglyph = u16b(&out, mo + 4).ok_or("TTC2 nglyph")?;
    let w = match form {
        0 => 2,
        1 => 4,
        _ => return Err("TTC2 loca fmt".into()),
    };
    let loca_cnt = (nglyph + 1).checked_mul(w).ok_or("TTC2 loca ovf")?;
    if loca_cnt > ll {
        return Err("TTC2 loca len".into());
    }
    loca_delta(&mut out[lo..lo + loca_cnt], nglyph + 1, w, true);

    let m = parse_ttc(&out).ok_or("TTC2 reparse")?;
    if m.go != go || m.gl != gl {
        return Err("TTC2 glyf mismatch".into());
    }

    let mut hdr_raw = lanes[1].clone();
    if hdr_raw.len() % 2 != 0 {
        return Err("TTC2 hdr odd".into());
    }
    plane2(&mut hdr_raw, true);
    let mut gl: [&[u8]; 6] = [
        &hdr_raw, &lanes[2], &lanes[3], &lanes[4], &lanes[5], &lanes[6],
    ];

    // Compute coord counts for splitting x/y into [short, hi, lo]
    let mut counts = [[0usize; 3]; 2];
    {
        let mut h = gl[0];
        let mut fs = gl[2];
        for wv in m.loca.windows(2) {
            if wv[0] == wv[1] {
                continue;
            }
            let head = take(&mut h, 10).ok_or("TTC2 chdr")?;
            let nc = u16b(head, 0).ok_or("TTC2 nc")? as u16 as i16;
            if nc < 0 {
                continue;
            }
            let rest = take(&mut h, nc as usize * 2 + 2).ok_or("TTC2 crest")?;
            let points = if nc == 0 {
                0
            } else {
                u16b(rest, nc as usize * 2 - 2).ok_or("TTC2 pts")? + 1
            };
            let (fl, _, _) = flags_len(fs, points).ok_or("TTC2 cfl")?;
            let flg = take(&mut fs, fl).ok_or("TTC2 cflg")?;
            coord_runs(flg, points, |a, n| {
                for axis in 0..2 {
                    match cw(a, axis) {
                        1 => counts[axis][0] = counts[axis][0].checked_add(n)?,
                        2 => {
                            counts[axis][1] = counts[axis][1].checked_add(n)?;
                            counts[axis][2] = counts[axis][2].checked_add(n)?;
                        }
                        _ => {}
                    }
                }
                Some(())
            })
            .ok_or("TTC2 cruns")?;
        }
        if !h.is_empty() || !fs.is_empty() {
            return Err("TTC2 coord tail".into());
        }
    }
    let mut coord: [[&[u8]; 3]; 2] = [[&[]; 3]; 2];
    for axis in 0..2 {
        for j in 0..3 {
            coord[axis][j] = take(&mut gl[3 + axis], counts[axis][j]).ok_or("TTC2 coord slice")?;
        }
        if !gl[3 + axis].is_empty() {
            return Err("TTC2 coord extra".into());
        }
    }

    let g = &mut out[go..ge];
    let transfer = |lane: &mut &[u8], dst: &mut [u8], pos: &mut usize, n: usize| -> Option<()> {
        let end = pos.checked_add(n)?;
        dst.get_mut(*pos..end)?.copy_from_slice(take(lane, n)?);
        *pos = end;
        Some(())
    };
    for wv in m.loca.windows(2) {
        let b = &mut g[wv[0]..wv[1]];
        if b.is_empty() {
            continue;
        }
        let mut pos = 0usize;
        transfer(&mut gl[0], b, &mut pos, 10).ok_or("TTC2 ghdr")?;
        let nc = u16b(b, 0).ok_or("TTC2 gnc")? as u16 as i16;
        if nc < 0 {
            let n = b.len() - pos;
            transfer(&mut gl[5], b, &mut pos, n).ok_or("TTC2 gcomp")?;
            continue;
        }
        transfer(&mut gl[0], b, &mut pos, nc as usize * 2 + 2).ok_or("TTC2 gcont")?;
        let il = u16b(b, pos - 2).ok_or("TTC2 gil")?;
        let points = if nc == 0 {
            0
        } else {
            u16b(b, pos - 4).ok_or("TTC2 gpts")? + 1
        };
        transfer(&mut gl[1], b, &mut pos, il).ok_or("TTC2 ginst")?;
        let (fl, xl, yl) = flags_len(gl[2], points).ok_or("TTC2 gfl")?;
        let flg = gl[2].get(..fl).ok_or("TTC2 gflg")?;
        transfer(&mut gl[2], b, &mut pos, fl).ok_or("TTC2 gfl2")?;
        let x = pos.checked_add(xl).ok_or("TTC2 gx")?;
        let y = x.checked_add(yl).ok_or("TTC2 gy")?;
        coord_restore(
            flg,
            points,
            0,
            &mut coord[0],
            b.get_mut(pos..x).ok_or("TTC2 gxb")?,
        )
        .ok_or("TTC2 gxr")?;
        coord_restore(
            flg,
            points,
            1,
            &mut coord[1],
            b.get_mut(x..y).ok_or("TTC2 gyb")?,
        )
        .ok_or("TTC2 gyr")?;
        pos = y;
        let rem = b.len().checked_sub(pos).ok_or("TTC2 grem")?;
        transfer(&mut gl[5], b, &mut pos, rem).ok_or("TTC2 gtail")?;
    }
    let last = *m.loca.last().ok_or("TTC2 glast")?;
    let rem = m.gl - last;
    let mut pos = last;
    transfer(&mut gl[5], g, &mut pos, rem).ok_or("TTC2 gpad")?;
    if gl.iter().any(|x| !x.is_empty()) || coord.iter().flatten().any(|x| !x.is_empty()) {
        return Err("TTC2 trailing lanes".into());
    }
    for &(po, pl) in &m.planes {
        plane2(&mut out[po..po + pl], true);
    }
    Ok(out)
}

pub fn pack_ttc2(
    src: &[u8],
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
) -> Option<Vec<u8>> {
    let (go, gl, lanes) = forward_lanes(src)?;
    let use_dp = std::env::var_os("ASYM_T10_DP").as_deref() == Some(std::ffi::OsStr::new("1"));
    let hc = 8usize;
    let block_size = 16 << 20;

    // Compress all 7 lanes in parallel (largest first!)
    let mut order: Vec<usize> = (0..NUM_LANES).filter(|&i| !lanes[i].is_empty()).collect();
    order.sort_by(|&a, &b| lanes[b].len().cmp(&lanes[a].len()));
    let next_i = AtomicUsize::new(0);
    // Each lane stores Vec<(raw_len, mode, comp_bytes)> where mode: 0=Raw, 1=LZM9, 2=Native29
    let encoded: Vec<std::sync::Mutex<Vec<(usize, u8, Vec<u8>)>>> = (0..NUM_LANES)
        .map(|_| std::sync::Mutex::new(Vec::new()))
        .collect();
    let nthreads = workers.max(1).min(order.len().max(1));

    std::thread::scope(|sc| {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let ord = &order;
            let lref = &lanes;
            let nxt = &next_i;
            let eref = &encoded;
            hs.push(sc.spawn(move || {
                loop {
                    let oi = nxt.fetch_add(1, Ordering::Relaxed);
                    if oi >= ord.len() {
                        break;
                    }
                    let lid = ord[oi];
                    let data = &lref[lid];
                    let mut blks = Vec::new();
                    // Structured glyf lanes (1=headers, 3=flags, 4=x, 5=y) compress best & 5x faster with native29 BWT in Balanced;
                    // in Max mode (use_dp), also allow chained LZM9+DP on flags/x/y if smaller!
                    let bwt_only = matches!(lid, 1 | 3 | 4 | 5)
                        && data.len() <= (16 << 20)
                        && (!use_dp || lid == 1);
                    if bwt_only {
                        let mut best_mode = 0u8;
                        let mut best = data.to_vec();
                        let nv_res = lean.pack_bwt(data);
                        if let Ok(nv) = nv_res {
                            if nv.len() < best.len() {
                                best_mode = 2;
                                best = nv;
                            }
                        }
                        blks.push((data.len(), best_mode, best));
                    } else {
                        let chain =
                            match9::encode_group_chain_dp(data, block_size, hc, 135, use_dp, |b| {
                                lean.pack(full, b, strong, gate).ok()
                            });
                        let mut boff = 0usize;
                        for (blen, lzm) in chain {
                            let bslice = &data[boff..boff + blen];
                            boff += blen;
                            let mut best_mode = 0u8;
                            let mut best = bslice.to_vec();
                            if let Some(v) = lzm {
                                if v.len() < best.len() {
                                    best_mode = 1;
                                    best = v;
                                }
                            }
                            if blen <= (16 << 20) {
                                if let Ok(nv) = lean.pack(full, bslice, strong, gate) {
                                    if nv.len() < best.len() {
                                        best_mode = 2;
                                        best = nv;
                                    }
                                }
                            }
                            blks.push((blen, best_mode, best));
                        }
                    }
                    *eref[lid].lock().unwrap() = blks;
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
    });

    let mut out = Vec::with_capacity(src.len() / 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(src.len() as u32).to_le_bytes());
    out.extend_from_slice(&(go as u32).to_le_bytes());
    out.extend_from_slice(&(gl as u32).to_le_bytes());
    for l in 0..NUM_LANES {
        out.extend_from_slice(&(lanes[l].len() as u32).to_le_bytes());
    }
    for l in 0..NUM_LANES {
        let blks = encoded[l].lock().unwrap();
        out.extend_from_slice(&(blks.len() as u16).to_le_bytes());
        for (raw_len, mode, bytes) in blks.iter() {
            out.extend_from_slice(&(*raw_len as u32).to_le_bytes());
            out.push(*mode);
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
    }
    if out.len() < src.len() {
        Some(out)
    } else {
        None
    }
}

pub fn unpack_ttc2(b: &[u8], expected: usize, workers: usize, lean: &Codec) -> R<Vec<u8>> {
    let hdr_len = 4 + 12 + NUM_LANES * 4;
    if b.len() < hdr_len || &b[..4] != MAGIC {
        return Err("TTC2 header".into());
    }
    let orig = u32l(b, 4).ok_or("TTC2 orig")?;
    let go = u32l(b, 8).ok_or("TTC2 go")?;
    let gl = u32l(b, 12).ok_or("TTC2 gl")?;
    if orig != expected || orig > MAX_TTC {
        return Err("TTC2 orig mismatch".into());
    }
    let mut lane_lens = [0usize; NUM_LANES];
    for l in 0..NUM_LANES {
        lane_lens[l] = u32l(b, 16 + l * 4).ok_or("TTC2 lane len")?;
        if lane_lens[l] > orig {
            return Err("TTC2 lane bounds".into());
        }
    }
    let mut p = hdr_len;
    let mut parsed: Vec<Vec<(usize, u8, &[u8])>> = Vec::with_capacity(NUM_LANES);
    for l in 0..NUM_LANES {
        let nb = u16::from_le_bytes(b.get(p..p + 2).ok_or("TTC2 nb")?.try_into().unwrap()) as usize;
        p += 2;
        let mut blks = Vec::with_capacity(nb);
        let mut sum = 0usize;
        for _ in 0..nb {
            if p + 9 > b.len() {
                return Err("TTC2 blk hdr".into());
            }
            let rlen = u32l(b, p).unwrap();
            let mode = b[p + 4];
            let clen = u32l(b, p + 5).unwrap();
            p += 9;
            if p + clen > b.len() || mode > 2 {
                return Err("TTC2 blk bounds".into());
            }
            blks.push((rlen, mode, &b[p..p + clen]));
            p += clen;
            sum = sum.checked_add(rlen).ok_or("TTC2 sum")?;
        }
        if sum != lane_lens[l] {
            return Err("TTC2 lane sum".into());
        }
        parsed.push(blks);
    }
    if p != b.len() {
        return Err("TTC2 trailing".into());
    }

    let mut order: Vec<usize> = (0..NUM_LANES).filter(|&i| lane_lens[i] > 0).collect();
    order.sort_by(|&a, &b| lane_lens[b].cmp(&lane_lens[a]));
    let next_i = AtomicUsize::new(0);
    let decoded: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..NUM_LANES)
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(order.len().max(1));

    std::thread::scope(|sc| -> R<()> {
        let mut hs = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let ord = &order;
            let pref = &parsed;
            let lref = &lane_lens;
            let nxt = &next_i;
            let dref = &decoded;
            hs.push(sc.spawn(move || -> R<()> {
                loop {
                    let oi = nxt.fetch_add(1, Ordering::Relaxed);
                    if oi >= ord.len() {
                        break;
                    }
                    let lid = ord[oi];
                    let mut buf = Vec::with_capacity(lref[lid]);
                    for &(rlen, mode, comp) in &pref[lid] {
                        match mode {
                            0 => {
                                if comp.len() != rlen {
                                    return Err("TTC2 raw len".into());
                                }
                                buf.extend_from_slice(comp);
                            }
                            1 => {
                                let dec = match9::decode_fast_with(comp, rlen, &buf, |c, k| {
                                    lean.decode(c, k)
                                })?;
                                buf.extend_from_slice(&dec);
                            }
                            2 => {
                                let dec = lean.decode(comp, rlen)?;
                                buf.extend_from_slice(&dec);
                            }
                            _ => return Err("TTC2 bad mode".into()),
                        }
                    }
                    *dref[lid].lock().unwrap() = Some(buf);
                }
                Ok(())
            }));
        }
        for h in hs {
            h.join().map_err(|_| "TTC2 decode worker panic")??;
        }
        Ok(())
    })?;

    let lanes: [Vec<u8>; NUM_LANES] =
        std::array::from_fn(|i| decoded[i].lock().unwrap().take().unwrap_or_default());
    inverse_lanes(expected, go, gl, &lanes)
}
