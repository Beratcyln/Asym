// ICO1: 100% original lossless Windows .ico 32-bit BGRA DIB decorrelation + plane-split filter.
// Transforms uncompressed 32-bit BGRA DIB bitmaps inside .ico files into 4 byte planes
// (G, B-G, R-G, A) with horizontal per-row left-pixel Sub delta; leaves embedded PNGs & AND masks exact.
use crate::CAP;

const MAGIC: &[u8; 4] = b"ICO1";
const MAGIC2: &[u8; 4] = b"ICO2";

#[inline(always)]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let ai = a as i32;
    let bi = b as i32;
    let ci = c as i32;
    let p = ai + bi - ci;
    let pa = (p - ai).abs();
    let pb = (p - bi).abs();
    let pc = (p - ci).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[inline(always)]
fn u16le(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(p..p.checked_add(2)?)?.try_into().ok()?,
    ))
}
#[inline(always)]
fn u32le(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
#[inline(always)]
fn i32le(b: &[u8], p: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        b.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}

pub fn hint(src: &[u8]) -> bool {
    if src.len() < 64 || src.len() > CAP {
        return false;
    }
    if u16le(src, 0) != Some(0) || u16le(src, 2) != Some(1) {
        return false;
    }
    let Some(n) = u16le(src, 4) else { return false };
    n >= 1 && n <= 64 && 6 + (n as usize) * 16 <= src.len()
}

struct DibSpan {
    pix_off: usize,
    w: usize,
    h: usize,
}

fn find_dibs(src: &[u8]) -> Option<Vec<DibSpan>> {
    if !hint(src) {
        return None;
    }
    let n = u16le(src, 4)? as usize;
    let dir_end = 6 + n * 16;
    let mut spans = Vec::new();
    for i in 0..n {
        let q = 6 + i * 16;
        let sz = u32le(src, q + 8)? as usize;
        let off = u32le(src, q + 12)? as usize;
        let end = off.checked_add(sz)?;
        if off < dir_end || end > src.len() || sz < 40 {
            continue;
        }
        // Skip embedded PNGs
        if src.get(off..off + 8) == Some(b"\x89PNG\r\n\x1a\n") {
            continue;
        }
        // Check BITMAPINFOHEADER (biSize==40, biPlanes==1, biBitCount==32, biCompression==0)
        if u32le(src, off)? != 40 {
            continue;
        }
        let bw = i32le(src, off + 4)?;
        let bh = i32le(src, off + 8)?;
        let planes = u16le(src, off + 12)?;
        let bpp = u16le(src, off + 14)?;
        let comp = u32le(src, off + 16)?;
        if bw <= 0
            || bw > 1024
            || bh <= 0
            || bh % 2 != 0
            || bh > 2048
            || planes != 1
            || bpp != 32
            || comp != 0
        {
            continue;
        }
        let w = bw as usize;
        let h = (bh / 2) as usize;
        let pix_bytes = w.checked_mul(h)?.checked_mul(4)?;
        if 40usize.checked_add(pix_bytes)? > sz {
            continue;
        }
        spans.push(DibSpan {
            pix_off: off + 40,
            w,
            h,
        });
    }
    if spans.is_empty() {
        return None;
    }
    spans.sort_unstable_by_key(|s| s.pix_off);
    // Reject overlapping pixel spans cleanly
    for w in spans.windows(2) {
        let a_end = w[0].pix_off + w[0].w * w[0].h * 4;
        if a_end > w[1].pix_off {
            return None;
        }
    }
    Some(spans)
}

pub fn encode(src: &[u8]) -> Option<Vec<u8>> {
    let spans = find_dibs(src)?;
    if src.len().checked_add(4)? > CAP {
        return None;
    }
    let mut out = Vec::with_capacity(4 + src.len());
    out.extend_from_slice(MAGIC2);
    out.extend_from_slice(src);
    let body = &mut out[4..];
    for sp in spans {
        let npix = sp.w * sp.h;
        let pix = &src[sp.pix_off..sp.pix_off + npix * 4];
        let dst = &mut body[sp.pix_off..sp.pix_off + npix * 4];
        let (g_plane, rest) = dst.split_at_mut(npix);
        let (bg_plane, rest) = rest.split_at_mut(npix);
        let (rg_plane, a_plane) = rest.split_at_mut(npix);
        let mut prev_g = vec![0u8; sp.w];
        let mut prev_bg = vec![0u8; sp.w];
        let mut prev_rg = vec![0u8; sp.w];
        let mut prev_a = vec![0u8; sp.w];
        for y in 0..sp.h {
            let row_off = y * sp.w;
            let (mut lg, mut lbg, mut lrg, mut la) = (0u8, 0u8, 0u8, 0u8);
            let (mut ulg, mut ulbg, mut ulrg, mut ula) = (0u8, 0u8, 0u8, 0u8);
            for x in 0..sp.w {
                let idx = row_off + x;
                let p4 = idx * 4;
                let b = pix[p4];
                let g = pix[p4 + 1];
                let r = pix[p4 + 2];
                let a = pix[p4 + 3];
                let bg = b.wrapping_sub(g);
                let rg = r.wrapping_sub(g);
                let (ug, ubg, urg, ua) = (prev_g[x], prev_bg[x], prev_rg[x], prev_a[x]);
                g_plane[idx] = g.wrapping_sub(paeth(lg, ug, ulg));
                bg_plane[idx] = bg.wrapping_sub(paeth(lbg, ubg, ulbg));
                rg_plane[idx] = rg.wrapping_sub(paeth(lrg, urg, ulrg));
                a_plane[idx] = a.wrapping_sub(paeth(la, ua, ula));
                ulg = ug;
                ulbg = ubg;
                ulrg = urg;
                ula = ua;
                prev_g[x] = g;
                prev_bg[x] = bg;
                prev_rg[x] = rg;
                prev_a[x] = a;
                lg = g;
                lbg = bg;
                lrg = rg;
                la = a;
            }
        }
    }
    Some(out)
}

pub fn decode(t: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if t.len() != expected.checked_add(4).ok_or("ICO len ovf")? {
        return Err("ICO header len".into());
    }
    let is_v2 = if &t[..4] == MAGIC2 {
        true
    } else if &t[..4] == MAGIC {
        false
    } else {
        return Err("ICO header".into());
    };
    let body = &t[4..];
    let spans = find_dibs(body).ok_or("ICO structure")?;
    let mut out = body.to_vec();
    for sp in spans {
        let npix = sp.w * sp.h;
        let enc = &body[sp.pix_off..sp.pix_off + npix * 4];
        let g_plane = &enc[0..npix];
        let bg_plane = &enc[npix..npix * 2];
        let rg_plane = &enc[npix * 2..npix * 3];
        let a_plane = &enc[npix * 3..npix * 4];
        let dst = &mut out[sp.pix_off..sp.pix_off + npix * 4];
        if is_v2 {
            let mut prev_g = vec![0u8; sp.w];
            let mut prev_bg = vec![0u8; sp.w];
            let mut prev_rg = vec![0u8; sp.w];
            let mut prev_a = vec![0u8; sp.w];
            for y in 0..sp.h {
                let row_off = y * sp.w;
                let (mut lg, mut lbg, mut lrg, mut la) = (0u8, 0u8, 0u8, 0u8);
                let (mut ulg, mut ulbg, mut ulrg, mut ula) = (0u8, 0u8, 0u8, 0u8);
                for x in 0..sp.w {
                    let idx = row_off + x;
                    let (ug, ubg, urg, ua) = (prev_g[x], prev_bg[x], prev_rg[x], prev_a[x]);
                    let g = g_plane[idx].wrapping_add(paeth(lg, ug, ulg));
                    let bg = bg_plane[idx].wrapping_add(paeth(lbg, ubg, ulbg));
                    let rg = rg_plane[idx].wrapping_add(paeth(lrg, urg, ulrg));
                    let a = a_plane[idx].wrapping_add(paeth(la, ua, ula));
                    ulg = ug;
                    ulbg = ubg;
                    ulrg = urg;
                    ula = ua;
                    prev_g[x] = g;
                    prev_bg[x] = bg;
                    prev_rg[x] = rg;
                    prev_a[x] = a;
                    lg = g;
                    lbg = bg;
                    lrg = rg;
                    la = a;
                    let p4 = idx * 4;
                    dst[p4] = bg.wrapping_add(g);
                    dst[p4 + 1] = g;
                    dst[p4 + 2] = rg.wrapping_add(g);
                    dst[p4 + 3] = a;
                }
            }
        } else {
            for y in 0..sp.h {
                let row_off = y * sp.w;
                let (mut pg, mut pbg, mut prg, mut pa) = (0u8, 0u8, 0u8, 0u8);
                for x in 0..sp.w {
                    let idx = row_off + x;
                    let g = pg.wrapping_add(g_plane[idx]);
                    let bg = pbg.wrapping_add(bg_plane[idx]);
                    let rg = prg.wrapping_add(rg_plane[idx]);
                    let a = pa.wrapping_add(a_plane[idx]);
                    let p4 = idx * 4;
                    dst[p4] = bg.wrapping_add(g);
                    dst[p4 + 1] = g;
                    dst[p4 + 2] = rg.wrapping_add(g);
                    dst[p4 + 3] = a;
                    pg = g;
                    pbg = bg;
                    prg = rg;
                    pa = a;
                }
            }
        }
    }
    Ok(out)
}
