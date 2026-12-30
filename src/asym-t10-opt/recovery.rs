// Asym Archiver — Pure-Rust GF(256) Reed-Solomon Recovery Record (ASYR1)
// & Archive Metadata Trailer (ASYM1: Comment + Lock Flag)
// Zero external dependencies; works transparently on plain & ASYE1 encrypted .ayz archives.

use crate::sha::Sha;
use crate::{io, need, R};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

// ==================== TRAILER MAGICS ====================
// Layering order at EOF (inner -> outer):
//   [raw .ayz / ASYE1 archive bytes]
//   [optional ASYM1 metadata block: comment + lock flag]
//   [optional ASYR1 Reed-Solomon recovery record covering everything before ASYR1]
// Because ASYR1 sits outermost, it even protects the archive comment & lock flag!

pub const META_MAGIC: &[u8; 8] = b"ASYM1MET";
pub const META_END: &[u8; 8] = b"ASYM1END";

pub const REC_MAGIC: &[u8; 8] = b"ASYR1HDR";
pub const REC_END: &[u8; 8] = b"ASYR1END";

#[derive(Clone, Debug, Default)]
pub struct ArchiveMeta {
    pub comment: String,
    pub locked: bool,
    pub has_recovery: bool,
    pub recovery_pct: u8,
}

#[derive(Clone, Debug)]
pub struct RepairStats {
    pub total_sectors: usize,
    pub damaged_sectors: usize,
    pub repaired_sectors: usize,
    pub sector_size: usize,
    pub sha256_verified: bool,
}

// ==================== FAST CRC32 (IEEE 802.3) ====================
fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            let mask = (c & 1).wrapping_neg();
            c = (c >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !c
}

fn sha256_raw(data: &[u8]) -> R<[u8; 32]> {
    let mut h = Sha::new()?;
    h.update(data)?;
    let hex = h.finish()?;
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| "sha hex")?;
    }
    Ok(out)
}

fn sector_tag8(sector: &[u8]) -> u64 {
    // 64-bit FNV1a + mixed CRC32 (fast, deterministic, low collision for sector detection)
    // Combined with full 256-bit SHA-256 verification on the entire repaired archive.
    let c = crc32(sector) as u64;
    let mut h = 0xcbf29ce484222325u64;
    for &b in sector {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3u64);
    }
    let lo = (h ^ (h >> 32)) as u32 as u64;
    (c << 32) | lo
}

// ==================== GF(256) ARITHMETIC (poly 0x11D) ====================
struct Gf256 {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Gf256 {
    fn new() -> Self {
        let mut exp = [0u8; 512];
        let mut log = [0u8; 256];
        let mut x = 1u16;
        for i in 0..255usize {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x11D;
            }
        }
        for i in 255..512 {
            exp[i] = exp[i - 255];
        }
        Self { exp, log }
    }

    #[inline]
    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize]
        }
    }

    #[inline]
    fn inv(&self, a: u8) -> u8 {
        debug_assert!(a != 0);
        self.exp[255 - self.log[a as usize] as usize]
    }

    #[inline]
    fn mul_slice_xor(&self, dst: &mut [u8], src: &[u8], coef: u8) {
        if coef == 0 {
            return;
        }
        if coef == 1 {
            for (d, &s) in dst.iter_mut().zip(src.iter()) {
                *d ^= s;
            }
            return;
        }
        let log_c = self.log[coef as usize] as usize;
        // Build 256-entry lookup table for this coefficient -> ~4x faster tight loop!
        let mut lut = [0u8; 256];
        for v in 1..256usize {
            lut[v] = self.exp[self.log[v] as usize + log_c];
        }
        for (d, &s) in dst.iter_mut().zip(src.iter()) {
            *d ^= lut[s as usize];
        }
    }

    // Cauchy matrix entry for parity row r (0..m), data col c (0..k): 1 / ((k + r) ^ c)
    // Guaranteed invertible for ANY k x k submatrix when k + m <= 255!
    #[inline]
    fn cauchy(&self, k: usize, r: usize, c: usize) -> u8 {
        let x = ((k + r) as u8) ^ (c as u8);
        self.inv(x)
    }

    // Invert a k x k matrix over GF(256) in-place using Gauss-Jordan elimination
    fn invert_matrix(&self, mat: &mut [Vec<u8>]) -> R<Vec<Vec<u8>>> {
        let k = mat.len();
        let mut inv = vec![vec![0u8; k]; k];
        for i in 0..k {
            inv[i][i] = 1;
        }
        for col in 0..k {
            let mut pivot = col;
            while pivot < k && mat[pivot][col] == 0 {
                pivot += 1;
            }
            need(pivot < k, "Reed-Solomon matrix singular")?;
            if pivot != col {
                mat.swap(col, pivot);
                inv.swap(col, pivot);
            }
            let pval = mat[col][col];
            if pval != 1 {
                let pinv = self.inv(pval);
                for j in 0..k {
                    mat[col][j] = self.mul(mat[col][j], pinv);
                    inv[col][j] = self.mul(inv[col][j], pinv);
                }
            }
            for row in 0..k {
                if row == col {
                    continue;
                }
                let factor = mat[row][col];
                if factor != 0 {
                    for j in 0..k {
                        let v = self.mul(factor, mat[col][j]);
                        mat[row][j] ^= v;
                        let iv = self.mul(factor, inv[col][j]);
                        inv[row][j] ^= iv;
                    }
                }
            }
        }
        Ok(inv)
    }
}

// ==================== ASYM1 METADATA (COMMENT + LOCK) ====================
// Format appended directly after raw archive payload (before any ASYR1 recovery block):
//   META_MAGIC (8 B)
//   flags (u8: bit0 = locked)
//   comment_len (u32 LE, <= 65536)
//   comment_utf8 (comment_len B)
//   payload_len_before_meta (u64 LE)
//   block_crc32 (u32 LE over magic..payload_len)
//   block_total_len (u32 LE)
//   META_END (8 B)

pub fn read_meta_end(data: &[u8]) -> Option<(usize, String, bool)> {
    // Returns (core_len_before_meta, comment, locked) if valid ASYM1 trailer is at end of `data`
    if data.len() < 8 + 4 + 4 + 8 + 4 + 1 + 8 {
        return None;
    }
    if &data[data.len() - 8..] != META_END {
        return None;
    }
    let total_len =
        u32::from_le_bytes(data[data.len() - 12..data.len() - 8].try_into().ok()?) as usize;
    if total_len < 37 || total_len > data.len() {
        return None;
    }
    let start = data.len() - total_len;
    let blk = &data[start..];
    if &blk[0..8] != META_MAGIC {
        return None;
    }
    let stored_crc = u32::from_le_bytes(blk[blk.len() - 16..blk.len() - 12].try_into().ok()?);
    let calc_crc = crc32(&blk[..blk.len() - 16]);
    if stored_crc != calc_crc {
        return None;
    }
    let locked = (blk[8] & 1) != 0;
    let clen = u32::from_le_bytes(blk[9..13].try_into().ok()?) as usize;
    if clen > 65536 || 13 + clen + 8 + 16 != blk.len() {
        return None;
    }
    let comment = String::from_utf8(blk[13..13 + clen].to_vec()).ok()?;
    let core_len = u64::from_le_bytes(blk[13 + clen..13 + clen + 8].try_into().ok()?) as usize;
    if core_len != start {
        return None;
    }
    Some((core_len, comment, locked))
}

fn build_meta_block(core_len: u64, comment: &str, locked: bool) -> R<Vec<u8>> {
    let cb = comment.as_bytes();
    need(cb.len() <= 65536, "archive comment max 64 KiB")?;
    let total_len = 8 + 1 + 4 + cb.len() + 8 + 4 + 4 + 8;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(META_MAGIC);
    out.push(if locked { 1 } else { 0 });
    out.extend_from_slice(&(cb.len() as u32).to_le_bytes());
    out.extend_from_slice(cb);
    out.extend_from_slice(&core_len.to_le_bytes());
    let c = crc32(&out);
    out.extend_from_slice(&c.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(META_END);
    Ok(out)
}

// ==================== ASYR1 REED-SOLOMON RECOVERY RECORD ====================
// Header (fixed + sector hashes, duplicated once at end before footer for resilience):
//   REC_MAGIC (8 B)
//   version (u8 = 1)
//   recovery_pct (u8)
//   sector_size (u32 LE)
//   data_len (u64 LE)        // exact byte length protected (raw archive + optional ASYM1 meta)
//   num_sectors (u32 LE)
//   k_data (u16 LE)          // data sectors per stripe (<= 128)
//   m_parity (u16 LE)        // parity sectors per stripe (1..=32)
//   num_stripes (u32 LE)
//   data_sha256 (32 B)
//   sector_tags (num_sectors * 8 B)
//   hdr_crc32 (u32 LE over REC_MAGIC..end of sector_tags)
//
// Followed by:
//   parity_bytes (num_stripes * m_parity * sector_size B)
//   header_copy (exact duplicate of header above, in case primary header was damaged!)
//   Footer (32 B):
//     rec_start_offset (u64 LE)
//     header_len (u32 LE)
//     data_len (u64 LE)
//     footer_crc32 (u32 LE over previous 20 B)
//     REC_END (8 B)

struct RecHeader {
    recovery_pct: u8,
    sector_size: usize,
    data_len: u64,
    num_sectors: usize,
    k_data: usize,
    m_parity: usize,
    num_stripes: usize,
    data_sha256: [u8; 32],
    sector_tags: Vec<u64>,
    parity_tags: Vec<u64>,
}

impl RecHeader {
    fn encode(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(68 + (self.sector_tags.len() + self.parity_tags.len()) * 8);
        out.extend_from_slice(REC_MAGIC);
        out.push(2u8); // v2 includes parity_tags so damaged parity sectors are skipped automatically
        out.push(self.recovery_pct);
        out.extend_from_slice(&(self.sector_size as u32).to_le_bytes());
        out.extend_from_slice(&self.data_len.to_le_bytes());
        out.extend_from_slice(&(self.num_sectors as u32).to_le_bytes());
        out.extend_from_slice(&(self.k_data as u16).to_le_bytes());
        out.extend_from_slice(&(self.m_parity as u16).to_le_bytes());
        out.extend_from_slice(&(self.num_stripes as u32).to_le_bytes());
        out.extend_from_slice(&self.data_sha256);
        for &t in &self.sector_tags {
            out.extend_from_slice(&t.to_le_bytes());
        }
        for &t in &self.parity_tags {
            out.extend_from_slice(&t.to_le_bytes());
        }
        let c = crc32(&out);
        out.extend_from_slice(&c.to_le_bytes());
        out
    }

    fn decode(buf: &[u8]) -> Option<(Self, usize)> {
        if buf.len() < 66 || &buf[0..8] != REC_MAGIC {
            return None;
        }
        let ver = buf[8];
        if ver != 1 && ver != 2 {
            return None;
        }
        let recovery_pct = buf[9];
        let sector_size = u32::from_le_bytes(buf[10..14].try_into().ok()?) as usize;
        let data_len = u64::from_le_bytes(buf[14..22].try_into().ok()?);
        let num_sectors = u32::from_le_bytes(buf[22..26].try_into().ok()?) as usize;
        let k_data = u16::from_le_bytes(buf[26..28].try_into().ok()?) as usize;
        let m_parity = u16::from_le_bytes(buf[28..30].try_into().ok()?) as usize;
        let num_stripes = u32::from_le_bytes(buf[30..34].try_into().ok()?) as usize;
        if sector_size < 512
            || sector_size > 1048576
            || k_data == 0
            || m_parity == 0
            || k_data + m_parity > 255
        {
            return None;
        }
        let pcount = if ver >= 2 {
            num_stripes.checked_mul(m_parity)?
        } else {
            0
        };
        let hdr_len = 66 + num_sectors.checked_add(pcount)?.checked_mul(8)? + 4;
        if buf.len() < hdr_len {
            return None;
        }
        let stored_crc = u32::from_le_bytes(buf[hdr_len - 4..hdr_len].try_into().ok()?);
        if crc32(&buf[..hdr_len - 4]) != stored_crc {
            return None;
        }
        let mut data_sha256 = [0u8; 32];
        data_sha256.copy_from_slice(&buf[34..66]);
        let mut sector_tags = Vec::with_capacity(num_sectors);
        for i in 0..num_sectors {
            let off = 66 + i * 8;
            sector_tags.push(u64::from_le_bytes(buf[off..off + 8].try_into().ok()?));
        }
        let mut parity_tags = Vec::with_capacity(pcount);
        let pbase = 66 + num_sectors * 8;
        for i in 0..pcount {
            let off = pbase + i * 8;
            parity_tags.push(u64::from_le_bytes(buf[off..off + 8].try_into().ok()?));
        }
        Some((
            Self {
                recovery_pct,
                sector_size,
                data_len,
                num_sectors,
                k_data,
                m_parity,
                num_stripes,
                data_sha256,
                sector_tags,
                parity_tags,
            },
            hdr_len,
        ))
    }
}

fn choose_rs_params(data_len: usize, pct: u8) -> (usize, usize, usize) {
    // Choose sector_size, k_data, m_parity so k + m <= 128 and overhead matches pct closely
    let p = pct.clamp(1, 20) as usize;
    let sector_size = if data_len <= 256 * 1024 {
        1024
    } else if data_len <= 16 * 1024 * 1024 {
        4096
    } else if data_len <= 128 * 1024 * 1024 {
        16384
    } else {
        65536
    };
    let num_sectors = (data_len + sector_size - 1) / sector_size;
    let k_target = if p <= 2 {
        64
    } else if p <= 5 {
        60
    } else if p <= 10 {
        50
    } else {
        40
    };
    let k = num_sectors.max(1).min(k_target);
    let m = ((k * p + 99) / 100).max(1).min(24);
    (sector_size, k, m)
}

#[inline]
fn get_sector<'a>(
    data: &'a [u8],
    idx: usize,
    sector_size: usize,
    scratch: &'a mut [u8],
) -> &'a [u8] {
    let off = idx * sector_size;
    if off + sector_size <= data.len() {
        &data[off..off + sector_size]
    } else {
        scratch.fill(0);
        if off < data.len() {
            let avail = data.len() - off;
            scratch[..avail].copy_from_slice(&data[off..]);
        }
        scratch
    }
}

pub fn append_recovery_record(archive_path: &Path, pct: u8) -> R<()> {
    let p = pct.clamp(1, 20);
    let data = io(fs::read(archive_path))?;
    need(
        !data.is_empty(),
        "cannot add recovery record to empty archive",
    )?;
    // Ensure we don't double-append recovery
    let base_len = find_recovery_offset(&data).unwrap_or(data.len());
    let payload = &data[..base_len];

    let (sector_size, k, m) = choose_rs_params(payload.len(), p);
    let num_sectors = (payload.len() + sector_size - 1) / sector_size;
    // Interleaved stripes: stripe s owns sectors { s, s + num_stripes, s + 2*num_stripes, ... }
    // So any contiguous burst of up to (num_stripes * m) sectors only hits <= m sectors per stripe!
    let num_stripes = (num_sectors + k - 1) / k;

    let data_sha256 = sha256_raw(payload)?;
    let mut sector_tags = Vec::with_capacity(num_sectors);
    let mut pad = vec![0u8; sector_size];
    for i in 0..num_sectors {
        let sec = get_sector(payload, i, sector_size, &mut pad);
        sector_tags.push(sector_tag8(sec));
    }

    let gf = Gf256::new();
    let mut parity_all = vec![0u8; num_stripes * m * sector_size];
    for s in 0..num_stripes {
        for c in 0..k {
            let sec_idx = s + c * num_stripes;
            if sec_idx >= num_sectors {
                continue; // zero-padded virtual sector contributes 0
            }
            let sec = get_sector(payload, sec_idx, sector_size, &mut pad);
            for r in 0..m {
                let coef = gf.cauchy(k, r, c);
                let poff = (s * m + r) * sector_size;
                gf.mul_slice_xor(&mut parity_all[poff..poff + sector_size], sec, coef);
            }
        }
    }
    let mut parity_tags = Vec::with_capacity(num_stripes * m);
    for pi in 0..(num_stripes * m) {
        parity_tags.push(sector_tag8(
            &parity_all[pi * sector_size..(pi + 1) * sector_size],
        ));
    }

    let hdr = RecHeader {
        recovery_pct: p,
        sector_size,
        data_len: payload.len() as u64,
        num_sectors,
        k_data: k,
        m_parity: m,
        num_stripes,
        data_sha256,
        sector_tags,
        parity_tags,
    };
    let hdr_bytes = hdr.encode();

    let rec_start = payload.len() as u64;
    let mut footer = Vec::with_capacity(32);
    footer.extend_from_slice(&rec_start.to_le_bytes());
    footer.extend_from_slice(&(hdr_bytes.len() as u32).to_le_bytes());
    footer.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    let fcrc = crc32(&footer);
    footer.extend_from_slice(&fcrc.to_le_bytes());
    footer.extend_from_slice(REC_END);

    // Rewrite cleanly (handles case where old recovery record was replaced)
    let mut f = io(OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(archive_path))?;
    io(f.write_all(payload))?;
    io(f.write_all(&hdr_bytes))?;
    io(f.write_all(&parity_all))?;
    io(f.write_all(&hdr_bytes))?; // backup copy of header
    io(f.write_all(&footer))?;
    io(f.flush())?;
    Ok(())
}

// Fast O(1) footer inspection without reading whole archive into memory!
pub fn find_recovery_offset_file(path: &Path) -> Option<(u64, u8)> {
    let mut f = File::open(path).ok()?;
    let flen = f.metadata().ok()?.len();
    if flen < 32 {
        return None;
    }
    f.seek(SeekFrom::End(-32)).ok()?;
    let mut foot = [0u8; 32];
    f.read_exact(&mut foot).ok()?;
    if &foot[24..32] != REC_END {
        return None;
    }
    let stored_crc = u32::from_le_bytes(foot[20..24].try_into().ok()?);
    if crc32(&foot[0..20]) != stored_crc {
        return None;
    }
    let rec_start = u64::from_le_bytes(foot[0..8].try_into().ok()?);
    let data_len = u64::from_le_bytes(foot[12..20].try_into().ok()?);
    if rec_start != data_len || rec_start >= flen {
        return None;
    }
    // Peek recovery_pct from header
    f.seek(SeekFrom::Start(rec_start)).ok()?;
    let mut h10 = [0u8; 10];
    f.read_exact(&mut h10).ok()?;
    if &h10[0..8] != REC_MAGIC {
        return None;
    }
    Some((rec_start, h10[9]))
}

pub fn find_recovery_offset(data: &[u8]) -> Option<usize> {
    if data.len() < 32 || &data[data.len() - 8..] != REC_END {
        return None;
    }
    let foot = &data[data.len() - 32..];
    let stored_crc = u32::from_le_bytes(foot[20..24].try_into().ok()?);
    if crc32(&foot[0..20]) != stored_crc {
        return None;
    }
    let rec_start = u64::from_le_bytes(foot[0..8].try_into().ok()?) as usize;
    let data_len = u64::from_le_bytes(foot[12..20].try_into().ok()?) as usize;
    if rec_start != data_len || rec_start >= data.len() {
        return None;
    }
    Some(rec_start)
}

// Inspect both ASYR1 and ASYM1 trailers on a file quickly without decompressing
pub fn inspect_archive_trailers(path: &Path) -> ArchiveMeta {
    let mut meta = ArchiveMeta::default();
    let mut f = match File::open(path) {
        Ok(x) => x,
        Err(_) => return meta,
    };
    let flen = match f.metadata() {
        Ok(m) => m.len(),
        Err(_) => return meta,
    };
    let mut end_pos = flen;
    if let Some((rec_off, pct)) = find_recovery_offset_file(path) {
        meta.has_recovery = true;
        meta.recovery_pct = pct;
        end_pos = rec_off;
    }
    if end_pos >= 37 {
        if f.seek(SeekFrom::Start(end_pos - 12)).is_ok() {
            let mut tail12 = [0u8; 12];
            if f.read_exact(&mut tail12).is_ok() && &tail12[4..12] == META_END {
                let tlen = u32::from_le_bytes(tail12[0..4].try_into().unwrap()) as u64;
                if tlen >= 37 && tlen <= 70000 && tlen <= end_pos {
                    if f.seek(SeekFrom::Start(end_pos - tlen)).is_ok() {
                        let mut blk = vec![0u8; tlen as usize];
                        if f.read_exact(&mut blk).is_ok() {
                            if blk.len() >= 37 && &blk[0..8] == META_MAGIC {
                                let stored_crc = u32::from_le_bytes(
                                    blk[blk.len() - 16..blk.len() - 12].try_into().unwrap(),
                                );
                                if crc32(&blk[..blk.len() - 16]) == stored_crc {
                                    meta.locked = (blk[8] & 1) != 0;
                                    let clen =
                                        u32::from_le_bytes(blk[9..13].try_into().unwrap()) as usize;
                                    if clen <= 65536 && 13 + clen + 24 == blk.len() {
                                        if let Ok(c) =
                                            String::from_utf8(blk[13..13 + clen].to_vec())
                                        {
                                            meta.comment = c;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    meta
}

// Compute exact raw archive payload length (stripping outer ASYR1 and ASYM1 trailers)
pub fn raw_archive_len(path: &Path) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let flen = f.metadata().ok()?.len();
    let mut end_pos = flen;
    if let Some((rec_off, _)) = find_recovery_offset_file(path) {
        end_pos = rec_off;
    }
    if end_pos >= 37 && f.seek(SeekFrom::Start(end_pos - 12)).is_ok() {
        let mut tail12 = [0u8; 12];
        if f.read_exact(&mut tail12).is_ok() && &tail12[4..12] == META_END {
            let tlen = u32::from_le_bytes(tail12[0..4].try_into().unwrap()) as u64;
            if tlen >= 37 && tlen <= 70000 && tlen <= end_pos {
                if f.seek(SeekFrom::Start(end_pos - tlen)).is_ok() {
                    let mut blk = vec![0u8; tlen as usize];
                    if f.read_exact(&mut blk).is_ok() && &blk[0..8] == META_MAGIC {
                        let stored_crc = u32::from_le_bytes(
                            blk[blk.len() - 16..blk.len() - 12].try_into().unwrap(),
                        );
                        if crc32(&blk[..blk.len() - 16]) == stored_crc {
                            let core_len = u64::from_le_bytes(
                                blk[blk.len() - 24..blk.len() - 16].try_into().unwrap(),
                            );
                            if core_len == end_pos - tlen {
                                end_pos = core_len;
                            }
                        }
                    }
                }
            }
        }
    }
    if end_pos < flen {
        Some(end_pos)
    } else {
        None
    }
}

// Set or update comment / lock flag on an existing .ayz archive (re-sealing recovery record if present!)
pub fn set_archive_meta(
    archive_path: &Path,
    new_comment: Option<&str>,
    set_locked: Option<bool>,
) -> R<()> {
    let old = inspect_archive_trailers(archive_path);
    if old.locked {
        return Err("Archive is locked (read-only) and cannot be modified.".into());
    }
    let data = io(fs::read(archive_path))?;
    let end_pos = find_recovery_offset(&data).unwrap_or(data.len());
    let (core_len, cur_comment, cur_locked) = match read_meta_end(&data[..end_pos]) {
        Some(v) => v,
        None => (end_pos, String::new(), false),
    };
    let final_comment = new_comment.unwrap_or(&cur_comment).to_string();
    let final_locked = set_locked.unwrap_or(cur_locked);

    let mut out = Vec::with_capacity(core_len + final_comment.len() + 64);
    out.extend_from_slice(&data[..core_len]);
    if !final_comment.is_empty() || final_locked {
        let mb = build_meta_block(core_len as u64, &final_comment, final_locked)?;
        out.extend_from_slice(&mb);
    }
    io(fs::write(archive_path, &out))?;
    if old.has_recovery {
        append_recovery_record(archive_path, old.recovery_pct.max(3))?;
    }
    Ok(())
}

// ==================== REPAIR DAMAGED ARCHIVE ====================
fn locate_valid_header(raw: &[u8]) -> Option<(RecHeader, usize, usize)> {
    // Returns (header, rec_start_offset, parity_offset)
    // 1. Fast path: valid footer
    if raw.len() >= 32 && &raw[raw.len() - 8..] == REC_END {
        let foot = &raw[raw.len() - 32..];
        let stored_crc = u32::from_le_bytes(foot[20..24].try_into().ok()?);
        if crc32(&foot[0..20]) == stored_crc {
            let rec_start = u64::from_le_bytes(foot[0..8].try_into().ok()?) as usize;
            let hdr_len = u32::from_le_bytes(foot[8..12].try_into().ok()?) as usize;
            if rec_start < raw.len() {
                if let Some((hdr, hl)) = RecHeader::decode(&raw[rec_start..]) {
                    return Some((hdr, rec_start, rec_start + hl));
                }
                // Primary header damaged -> try backup header right before footer!
                let b_start = raw.len().saturating_sub(32 + hdr_len);
                if b_start > rec_start && b_start < raw.len() - 32 {
                    if let Some((hdr, hl)) = RecHeader::decode(&raw[b_start..raw.len() - 32]) {
                        return Some((hdr, rec_start, rec_start + hl));
                    }
                }
            }
        }
    }
    // 2. Resilient fallback: footer itself was damaged -> scan backward for ANY valid ASYR1HDR!
    if raw.len() < 70 {
        return None;
    }
    let mut pos = raw.len() - 70;
    loop {
        if &raw[pos..pos + 8] == REC_MAGIC {
            if let Some((hdr, hl)) = RecHeader::decode(&raw[pos..]) {
                let rec_start = hdr.data_len as usize;
                let parity_off = rec_start + hl;
                if parity_off + hdr.num_stripes * hdr.m_parity * hdr.sector_size <= raw.len() {
                    return Some((hdr, rec_start, parity_off));
                }
            }
        }
        if pos == 0 {
            break;
        }
        pos -= 1;
    }
    None
}

pub fn repair_archive(damaged_path: &Path, output_path: &Path) -> R<RepairStats> {
    let raw = io(fs::read(damaged_path))?;
    let (hdr, _rec_start, parity_off) =
        locate_valid_header(&raw).ok_or("No valid ASYR1 recovery record found in archive.")?;

    let data_len = hdr.data_len as usize;
    let ssz = hdr.sector_size;
    let k = hdr.k_data;
    let m = hdr.m_parity;
    let nsec = hdr.num_sectors;
    let nstr = hdr.num_stripes;
    let parity_len = nstr * m * ssz;
    need(
        parity_off + parity_len <= raw.len(),
        "Recovery parity data truncated",
    )?;

    // Copy available damaged data into mutable buffer padded to data_len
    let mut repaired = vec![0u8; data_len];
    let avail = raw.len().min(data_len);
    repaired[..avail].copy_from_slice(&raw[..avail]);

    let gf = Gf256::new();
    let mut pad = vec![0u8; ssz];
    let mut total_damaged = 0usize;
    let mut total_repaired = 0usize;

    for s in 0..nstr {
        // Identify healthy vs damaged data sectors in this stripe
        let mut good_cols = Vec::with_capacity(k);
        let mut bad_cols = Vec::new();
        for c in 0..k {
            let idx = s + c * nstr;
            if idx >= nsec {
                // Virtual zero sector is always known (=0)
                good_cols.push(c);
                continue;
            }
            let sec = get_sector(&repaired, idx, ssz, &mut pad);
            let tag = sector_tag8(sec);
            let truncated = (idx * ssz) >= raw.len();
            if !truncated && tag == hdr.sector_tags[idx] {
                good_cols.push(c);
            } else {
                bad_cols.push(c);
            }
        }

        if bad_cols.is_empty() {
            continue;
        }
        total_damaged += bad_cols.len();
        if bad_cols.len() > m {
            return Err(format!(
                "Too many damaged sectors in stripe {} ({} damaged, max {} recoverable with {}% record).",
                s, bad_cols.len(), m, hdr.recovery_pct
            ));
        }

        // Build k x k decoding system using all good data rows (identity rows) + first bad_cols.len() parity rows!
        let mut mat = vec![vec![0u8; k]; k];
        let mut rhs: Vec<Vec<u8>> = Vec::with_capacity(k);

        let mut row_i = 0usize;
        for &c in &good_cols {
            mat[row_i][c] = 1;
            let idx = s + c * nstr;
            let mut v = vec![0u8; ssz];
            if idx < nsec {
                v.copy_from_slice(get_sector(&repaired, idx, ssz, &mut pad));
            }
            rhs.push(v);
            row_i += 1;
        }
        // Select healthy parity rows (skip any parity sector whose tag doesn't match!)
        let mut good_parity = Vec::new();
        for p_idx in 0..m {
            let poff = parity_off + (s * m + p_idx) * ssz;
            let pslice = &raw[poff..poff + ssz];
            if hdr.parity_tags.is_empty() || sector_tag8(pslice) == hdr.parity_tags[s * m + p_idx] {
                good_parity.push(p_idx);
            }
        }
        if bad_cols.len() > good_parity.len() {
            return Err(format!(
                "Too many damaged sectors in stripe {} ({} damaged, {} healthy parity sectors available).",
                s, bad_cols.len(), good_parity.len()
            ));
        }
        for &p_idx in good_parity.iter().take(bad_cols.len()) {
            for c in 0..k {
                mat[row_i][c] = gf.cauchy(k, p_idx, c);
            }
            let poff = parity_off + (s * m + p_idx) * ssz;
            rhs.push(raw[poff..poff + ssz].to_vec());
            row_i += 1;
        }

        let inv = gf.invert_matrix(&mut mat)?;
        for &bc in &bad_cols {
            let idx = s + bc * nstr;
            if idx >= nsec {
                continue;
            }
            let mut recovered = vec![0u8; ssz];
            for j in 0..k {
                let coef = inv[bc][j];
                if coef != 0 {
                    gf.mul_slice_xor(&mut recovered, &rhs[j], coef);
                }
            }
            if sector_tag8(&recovered) != hdr.sector_tags[idx] {
                return Err(format!(
                    "Parity sector itself was corrupted in stripe {}; cannot verify sector {}.",
                    s, idx
                ));
            }
            let off = idx * ssz;
            let copy_len = ssz.min(data_len - off);
            repaired[off..off + copy_len].copy_from_slice(&recovered[..copy_len]);
            total_repaired += 1;
        }
    }

    // Full cryptographic SHA-256 verification of the entire repaired archive!
    let got_sha = sha256_raw(&repaired)?;
    need(
        got_sha == hdr.data_sha256,
        "Repaired archive failed full SHA-256 verification (damage exceeded recovery capacity).",
    )?;

    if let Some(par) = output_path.parent() {
        if !par.as_os_str().is_empty() {
            io(fs::create_dir_all(par))?;
        }
    }
    io(fs::write(output_path, &repaired))?;
    // Re-attach fresh recovery record to the repaired archive!
    append_recovery_record(output_path, hdr.recovery_pct)?;

    Ok(RepairStats {
        total_sectors: nsec,
        damaged_sectors: total_damaged,
        repaired_sectors: total_repaired,
        sector_size: ssz,
        sha256_verified: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_repairs_contiguous_burst_and_scattered_damage_bit_exact() {
        let dir = std::env::temp_dir().join("asym_rs_unit_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let orig_path = dir.join("orig.ayz");
        let dmg_path = dir.join("damaged.ayz");
        let fix_path = dir.join("repaired.ayz");

        // Create 400 KiB deterministic archive payload
        let mut payload = vec![0u8; 400 * 1024 + 333];
        for (i, b) in payload.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(2654435761) >> 24) ^ (i & 0xFF)) as u8;
        }
        fs::write(&orig_path, &payload).unwrap();
        // Add comment + lock=false + 5% recovery record
        set_archive_meta(&orig_path, Some("Test archive comment!"), Some(false)).unwrap();
        append_recovery_record(&orig_path, 5).unwrap();

        let meta = inspect_archive_trailers(&orig_path);
        assert!(meta.has_recovery && meta.recovery_pct == 5);
        assert_eq!(meta.comment, "Test archive comment!");
        assert!(!meta.locked);

        // Corrupt a 12 KiB contiguous burst + scattered flips in the archive!
        let mut dmg = fs::read(&orig_path).unwrap();
        for b in &mut dmg[50_000..62_000] {
            *b ^= 0xA5;
        }
        dmg[1234] ^= 0xFF;
        dmg[250_000] = 0;
        fs::write(&dmg_path, &dmg).unwrap();

        let st = repair_archive(&dmg_path, &fix_path).unwrap();
        assert!(st.sha256_verified);
        assert!(st.repaired_sectors >= 4);

        let fixed_raw = fs::read(&fix_path).unwrap();
        let rec_off = find_recovery_offset(&fixed_raw).unwrap();
        let (core_len, comment, locked) = read_meta_end(&fixed_raw[..rec_off]).unwrap();
        assert_eq!(&fixed_raw[..core_len], &payload[..]);
        assert_eq!(comment, "Test archive comment!");
        assert!(!locked);
        let _ = fs::remove_dir_all(&dir);
    }
}
