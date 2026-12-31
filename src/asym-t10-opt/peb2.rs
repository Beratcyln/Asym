// Native in-memory PEB2-Win (mode 18) lossless x86/x64 PE transform + parallel APEB2 container.
// 100% original, zero external dependencies, deterministic bit-exact decode with full SHA-256 verification.
use crate::codec::Codec;
use crate::match9;
use crate::sha::Sha;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

type R<T> = Result<T, String>;

pub const MAGIC: &[u8; 8] = b"APEB2\0\0\0";
const MAX_GROUP_BYTES: usize = 64 << 20;

// 9 logical PEB2-Win lanes:
// 0: 01_main (.text), 1: 01b_data (non-exec), 2: 02_flags, 3: 03_call,
// 4: 04_jmp, 5: 04b_jcc, 6: 05_rip, 7: 07_pdata, 8: 08_reltab
const NUM_LANES: usize = 9;

// Fast 256-entry LUT of first bytes that can start a PEB2-Win instruction (CALL/JMP/Jcc/RIP-rel32).
const INTERESTING: [u8; 256] = {
    let mut t = [0u8; 256];
    t[0x0f] = 1;
    t[0xe8] = 1;
    t[0xe9] = 1;
    t[0x66] = 1;
    t[0xf2] = 1;
    t[0xf3] = 1;
    t[0x89] = 1;
    t[0x8b] = 1;
    t[0x8d] = 1;
    t[0xff] = 1;
    let mut b = 0x40usize;
    while b <= 0x4f {
        t[b] = 1;
        b += 1;
    }
    t
};

const REX_RIP_OP1: [u8; 256] = {
    let mut t = [0u8; 256];
    let ops = [
        0x8bu8, 0x8d, 0x89, 0x8a, 0x88, 0x3b, 0x39, 0x85, 0x31, 0x33, 0x29, 0x2b, 0x01, 0x03, 0x21,
        0x23, 0x09, 0x0b, 0xff,
    ];
    let mut i = 0;
    while i < ops.len() {
        t[ops[i] as usize] = 1;
        i += 1;
    }
    t
};

const REX_0F_RIP_OP2: [u8; 256] = {
    let mut t = [0u8; 256];
    let ops = [0xb6u8, 0xb7, 0xbe, 0xbf, 0x10, 0x11, 0x28, 0x29, 0x6f, 0x7f];
    let mut i = 0;
    while i < ops.len() {
        t[ops[i] as usize] = 1;
        i += 1;
    }
    t
};

const SSE_0F_RIP_OP2: [u8; 256] = {
    let mut t = [0u8; 256];
    let ops = [
        0x10u8, 0x11, 0x28, 0x29, 0x2e, 0x2f, 0x58, 0x59, 0x5c, 0x5e, 0x6f, 0x7f,
    ];
    let mut i = 0;
    while i < ops.len() {
        t[ops[i] as usize] = 1;
        i += 1;
    }
    t
};

#[inline(always)]
fn push_var(out: &mut Vec<u8>, mut x: u32) {
    while x >= 128 {
        out.push((x as u8 & 127) | 128);
        x >>= 7;
    }
    out.push(x as u8);
}

#[inline(always)]
fn read_var(b: &[u8], p: &mut usize) -> R<u32> {
    let mut x = 0u32;
    let mut sh = 0u32;
    loop {
        let v = *b.get(*p).ok_or("PEB2 varint short")?;
        *p += 1;
        x |= ((v & 127) as u32) << sh;
        if v < 128 {
            return Ok(x);
        }
        sh += 7;
        if sh >= 35 {
            return Err("PEB2 varint overflow".into());
        }
    }
}

#[inline(always)]
fn get16(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(p..p.checked_add(2)?)?.try_into().ok()?,
    ))
}
#[inline(always)]
fn get32(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
#[inline(always)]
fn get64(b: &[u8], p: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(p..p.checked_add(8)?)?.try_into().ok()?,
    ))
}

#[derive(Clone, Copy)]
struct Sec {
    off: usize,
    end: usize,
    rva: u32,
    flags: u32,
}

struct Pe {
    machine: u16,
    base: u64,
    image: u32,
    secs: Vec<Sec>,
    exc_dir: (u32, u32),
    reloc_dir: (u32, u32),
}

impl Pe {
    fn parse_elf64(b: &[u8]) -> Option<Self> {
        if b.len() < 64 || &b[..4] != b"\x7fELF" || b[4] != 2 || b[5] != 1 {
            return None;
        }
        let e_machine = get16(b, 18)?;
        if e_machine != 62 && e_machine != 183 {
            return None; // EM_X86_64 (62) or EM_AARCH64 (183)
        }
        let shoff = get64(b, 40)? as usize;
        let shentsize = get16(b, 58)? as usize;
        let shnum = get16(b, 60)? as usize;
        if shentsize < 64 || shnum == 0 || shnum > 512 {
            return None;
        }
        let tab_end = shoff.checked_add(shnum.checked_mul(shentsize)?)?;
        if tab_end > b.len() {
            return None;
        }
        let mut raw_secs: Vec<(usize, usize, u64, u32)> = Vec::new();
        let mut min_vaddr = u64::MAX;
        let mut max_vaddr = 0u64;
        let mut exec_bytes = 0usize;
        for i in 0..shnum {
            let q = shoff + i * shentsize;
            let sh_type = get32(b, q + 4)?;
            let sh_flags = get64(b, q + 8)?;
            let sh_addr = get64(b, q + 16)?;
            let sh_offset = get64(b, q + 24)? as usize;
            let sh_size = get64(b, q + 32)? as usize;
            if sh_type == 0 || sh_type == 8 || sh_size == 0 {
                continue;
            }
            let end = sh_offset.checked_add(sh_size)?;
            if end > b.len() {
                return None;
            }
            let is_exec = (sh_flags & 4) != 0;
            if is_exec {
                exec_bytes = exec_bytes.saturating_add(sh_size);
                if sh_addr == 0 {
                    return None;
                }
            }
            if sh_addr > 0 {
                min_vaddr = min_vaddr.min(sh_addr);
                max_vaddr = max_vaddr.max(sh_addr.checked_add(sh_size as u64)?);
            }
            let sflag = if is_exec {
                0x2000_0000u32
            } else if sh_type == 3 && sh_size >= 4096 {
                1u32 // ELF SHT_STRTAB (.strtab/.dynstr) -> lane 7 BWT
            } else if (sh_type == 2 || sh_type == 11) && sh_size >= 240 && sh_size % 24 == 0 {
                2u32 // ELF SHT_SYMTAB/SHT_DYNSYM (24-byte Elf64_Sym) -> lane 8 stride-24 delta + BWT
            } else {
                0u32
            };
            raw_secs.push((sh_offset, end, sh_addr, sflag));
        }
        if exec_bytes < 4096 || min_vaddr >= max_vaddr || max_vaddr - min_vaddr > 0x7fff_ffff {
            return None;
        }
        raw_secs.sort_by_key(|x| x.0);
        if raw_secs.windows(2).any(|w| w[0].1 > w[1].0) {
            return None;
        }
        let secs: Vec<Sec> = raw_secs
            .into_iter()
            .map(|(off, end, va, flags)| Sec {
                off,
                end,
                rva: if va >= min_vaddr {
                    (va - min_vaddr) as u32
                } else {
                    0
                },
                flags,
            })
            .collect();
        let image = (max_vaddr - min_vaddr) as u32;
        let mach = if e_machine == 183 {
            0x00b7u16
        } else {
            0x8664u16
        };
        Some(Self {
            machine: mach,
            base: 0,
            image,
            secs,
            exc_dir: (0, 0),
            reloc_dir: (0, 0),
        })
    }

    fn parse(b: &[u8]) -> Option<Self> {
        if b.len() >= 64 && &b[..4] == b"\x7fELF" {
            return Self::parse_elf64(b);
        }
        if b.len() < 128 || &b[..2] != b"MZ" {
            return None;
        }
        let p = get32(b, 0x3c)? as usize;
        if p < 64 || b.get(p..p.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let machine = get16(b, p + 4)?;
        let count = get16(b, p + 6)? as usize;
        let opt = get16(b, p + 20)? as usize;
        if !matches!(machine, 0x14c | 0x8664) || count == 0 || count > 96 {
            return None;
        }
        let o = p.checked_add(24)?;
        let magic = get16(b, o)?;
        let (base, ndir, dd) = if machine == 0x8664 && magic == 0x20b {
            (get64(b, o + 24)?, 108, 112)
        } else if machine == 0x14c && magic == 0x10b {
            (u64::from(get32(b, o + 28)?), 92, 96)
        } else {
            return None;
        };
        if opt < dd {
            return None;
        }
        let image = get32(b, o + 56)?;
        if image == 0 {
            return None;
        }
        let n = (get32(b, o + ndir)? as usize).min(16);
        if dd + n * 8 > opt {
            return None;
        }
        let exc_dir = if n > 3 {
            (get32(b, o + dd + 24)?, get32(b, o + dd + 28)?)
        } else {
            (0, 0)
        };
        let reloc_dir = if n > 5 {
            (get32(b, o + dd + 40)?, get32(b, o + dd + 44)?)
        } else {
            (0, 0)
        };
        let tab = o.checked_add(opt)?;
        let end = tab.checked_add(count.checked_mul(40)?)?;
        if end > b.len() {
            return None;
        }
        let mut secs = Vec::new();
        for i in 0..count {
            let q = tab + i * 40;
            let rva = get32(b, q + 12)?;
            let sz = get32(b, q + 16)? as usize;
            let off = get32(b, q + 20)? as usize;
            let flags = get32(b, q + 36)?;
            if sz == 0 {
                continue;
            }
            let e = off.checked_add(sz)?;
            if off < end || e > b.len() {
                return None;
            }
            secs.push(Sec {
                off,
                end: e,
                rva,
                flags,
            });
        }
        secs.sort_by_key(|x| x.off);
        if secs.windows(2).any(|x| x[0].end > x[1].off) {
            return None;
        }
        Some(Self {
            machine,
            base,
            image,
            secs,
            exc_dir,
            reloc_dir,
        })
    }

    fn map(&self, rva: u32, len: usize) -> Option<usize> {
        for s in &self.secs {
            if rva >= s.rva {
                let d = (rva - s.rva) as usize;
                if d <= s.end - s.off && len <= s.end - s.off - d {
                    return Some(s.off + d);
                }
            }
        }
        None
    }
}

struct BitWriter {
    buf: Vec<u8>,
    acc: u8,
    bits: u8,
}
impl BitWriter {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(65536),
            acc: 0,
            bits: 0,
        }
    }
    #[inline(always)]
    fn push(&mut self, bit: bool) {
        if bit {
            self.acc |= 1 << self.bits;
        }
        self.bits += 1;
        if self.bits == 8 {
            self.buf.push(self.acc);
            self.acc = 0;
            self.bits = 0;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.buf.push(self.acc);
        }
        self.buf
    }
}

struct BitReader<'a> {
    buf: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
}
impl<'a> BitReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            byte_pos: 0,
            bit_pos: 0,
        }
    }
    #[inline(always)]
    fn next(&mut self) -> R<bool> {
        if self.byte_pos >= self.buf.len() {
            return Err("PEB2 flag bits truncated".into());
        }
        let b = (self.buf[self.byte_pos] >> self.bit_pos) & 1 != 0;
        self.bit_pos += 1;
        if self.bit_pos == 8 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
        Ok(b)
    }
}

#[inline(always)]
fn match_rip_hdr_sse(b: &[u8], i: usize, end: usize) -> Option<usize> {
    if i + 7 > end {
        return None;
    }
    let b0 = b[i];
    if matches!(b0, 0xf2 | 0xf3 | 0x66) {
        let mut p = i + 1;
        if p < end && (0x40..=0x4f).contains(&b[p]) {
            p += 1;
        }
        if p + 7 <= end
            && b[p] == 0x0f
            && matches!(
                b[p + 1],
                0x10 | 0x11 | 0x28 | 0x29 | 0x2e | 0x2f | 0x58 | 0x59 | 0x5c | 0x5e | 0x6f | 0x7f
            )
            && b[p + 2] & 0xc7 == 0x05
        {
            return Some(p + 3 - i);
        }
        return None;
    }
    if (0x40..=0x4f).contains(&b0) {
        let op = b[i + 1];
        if matches!(
            op,
            0x8b | 0x8d
                | 0x89
                | 0x8a
                | 0x88
                | 0x3b
                | 0x39
                | 0x85
                | 0x31
                | 0x33
                | 0x29
                | 0x2b
                | 0x01
                | 0x03
                | 0x21
                | 0x23
                | 0x09
                | 0x0b
                | 0xff
        ) {
            if b[i + 2] & 0xc7 == 0x05 {
                return Some(3);
            }
        }
        if op == 0x0f && i + 8 <= end {
            let op2 = b[i + 2];
            if matches!(
                op2,
                0xb6 | 0xb7 | 0xbe | 0xbf | 0x10 | 0x11 | 0x28 | 0x29 | 0x6f | 0x7f
            ) && b[i + 3] & 0xc7 == 0x05
            {
                return Some(4);
            }
        }
        return None;
    }
    if matches!(b0, 0x8b | 0x8d | 0x89 | 0xff) && i + 6 <= end && b[i + 1] & 0xc7 == 0x05 {
        return Some(2);
    }
    None
}

fn map_rva(secs: &[Sec], rva: u32, len: usize) -> Option<usize> {
    for s in secs {
        if rva >= s.rva {
            let d = (rva - s.rva) as usize;
            if d <= s.end - s.off && len <= s.end - s.off - d {
                return Some(s.off + d);
            }
        }
    }
    None
}

fn collect_nonexec_relocs_slice(
    reltab: &[u8],
    reloc_off: usize,
    reloc_end: usize,
    secs: &[Sec],
    exec_ranges: &[(usize, usize)],
    machine: u16,
) -> Vec<usize> {
    let (want_typ, width) = match machine {
        0x8664 => (10u16, 8usize),
        0x14c => (3u16, 4usize),
        _ => return Vec::new(),
    };
    if reltab.len() < 8 {
        return Vec::new();
    }
    let mut offs = Vec::new();
    let mut sorted = true;
    let mut prev = 0usize;
    let mut p = 0usize;
    while p + 8 <= reltab.len() {
        let page = get32(reltab, p).unwrap();
        let z = get32(reltab, p + 4).unwrap() as usize;
        if z < 8 || z % 2 != 0 || z > reltab.len() - p {
            break;
        }
        for j in (p + 8..p + z).step_by(2) {
            let q = get16(reltab, j).unwrap();
            if (q >> 12) == want_typ {
                if let Some(r) = page.checked_add((q & 4095) as u32) {
                    if let Some(x) = map_rva(secs, r, width) {
                        let in_exec = exec_ranges.iter().any(|&(a, e)| x >= a && x + width <= e);
                        let in_reloc = x < reloc_end && x + width > reloc_off;
                        if !in_exec && !in_reloc {
                            if x < prev {
                                sorted = false;
                            }
                            prev = x;
                            offs.push(x);
                        }
                    }
                }
            }
        }
        p += z;
    }
    if !sorted {
        offs.sort_unstable();
    }
    let mut clean = Vec::with_capacity(offs.len());
    let mut last_end = 0usize;
    for x in offs {
        if x >= last_end {
            clean.push(x);
            last_end = x + width;
        }
    }
    clean
}

fn collect_exec_relocs_x86(
    reltab: &[u8],
    reloc_off: usize,
    reloc_end: usize,
    secs: &[Sec],
    exec_ranges: &[(usize, usize)],
) -> Vec<usize> {
    if reltab.len() < 8 || exec_ranges.is_empty() {
        return Vec::new();
    }
    let mut offs = Vec::new();
    let mut sorted = true;
    let mut prev = 0usize;
    let mut p = 0usize;
    while p + 8 <= reltab.len() {
        let page = get32(reltab, p).unwrap();
        let z = get32(reltab, p + 4).unwrap() as usize;
        if z < 8 || z % 2 != 0 || z > reltab.len() - p {
            break;
        }
        for j in (p + 8..p + z).step_by(2) {
            let q = get16(reltab, j).unwrap();
            if (q >> 12) == 3 {
                if let Some(r) = page.checked_add((q & 4095) as u32) {
                    if let Some(x) = map_rva(secs, r, 4) {
                        let in_exec = exec_ranges.iter().any(|&(a, e)| x >= a && x + 4 <= e);
                        let in_reloc = x < reloc_end && x + 4 > reloc_off;
                        if in_exec && !in_reloc {
                            if x < prev {
                                sorted = false;
                            }
                            prev = x;
                            offs.push(x);
                        }
                    }
                }
            }
        }
        p += z;
    }
    if !sorted {
        offs.sort_unstable();
    }
    let mut clean = Vec::with_capacity(offs.len());
    let mut last_end = 0usize;
    for x in offs {
        if x >= last_end {
            clean.push(x);
            last_end = x + 4;
        }
    }
    clean
}

fn collect_nonexec_relocs(b: &[u8], pe: &Pe) -> Vec<usize> {
    let (rva, size) = pe.reloc_dir;
    if rva == 0 || size < 8 || !matches!(pe.machine, 0x8664 | 0x14c) {
        return Vec::new();
    }
    let Some(reloc_off) = pe.map(rva, size as usize) else {
        return Vec::new();
    };
    let reloc_end = reloc_off + size as usize;
    let exec_ranges: Vec<(usize, usize)> = pe
        .secs
        .iter()
        .filter(|s| (s.flags & 0x2000_0000) != 0)
        .map(|s| (s.off, s.end))
        .collect();
    collect_nonexec_relocs_slice(
        &b[reloc_off..reloc_end],
        reloc_off,
        reloc_end,
        &pe.secs,
        &exec_ranges,
        pe.machine,
    )
}

fn encode_reloc_table(slice: &[u8], default_typ: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(slice.len());
    out.extend_from_slice(&(slice.len() as u32).to_le_bytes());
    let mut p = 0usize;
    let mut prev_page = 0u32;
    let mut nblocks = 0u32;
    let nblocks_pos = out.len();
    out.extend_from_slice(&0u32.to_le_bytes());
    while p + 8 <= slice.len() {
        let page = get32(slice, p).unwrap();
        let z = get32(slice, p + 4).unwrap() as usize;
        if z < 8 || z % 2 != 0 || z > slice.len() - p {
            break;
        }
        let nent = (z - 8) / 2;
        push_var(&mut out, page.wrapping_sub(prev_page));
        prev_page = page;
        push_var(&mut out, nent as u32);
        let mut prev_off = 0u16;
        for j in (p + 8..p + z).step_by(2) {
            let q = get16(slice, j).unwrap();
            let typ = q >> 12;
            let off = q & 4095;
            let d = off.wrapping_sub(prev_off) & 4095;
            prev_off = off;
            let code = if typ == default_typ {
                (d as u32) << 1
            } else {
                ((((typ as u32) << 12) | (d as u32)) << 1) | 1
            };
            push_var(&mut out, code);
        }
        p += z;
        nblocks += 1;
    }
    out[nblocks_pos..nblocks_pos + 4].copy_from_slice(&nblocks.to_le_bytes());
    out.extend_from_slice(&slice[p..]);
    out
}

fn decode_reloc_table(enc: &[u8], default_typ: u16) -> R<Vec<u8>> {
    if enc.len() < 8 {
        return Err("PEB2 reltab hdr".into());
    }
    let raw_len = u32::from_le_bytes(enc[0..4].try_into().unwrap()) as usize;
    let nblocks = u32::from_le_bytes(enc[4..8].try_into().unwrap());
    let mut p = 8usize;
    let mut out = Vec::with_capacity(raw_len);
    let mut prev_page = 0u32;
    for _ in 0..nblocks {
        let pd = read_var(enc, &mut p)?;
        let page = prev_page.wrapping_add(pd);
        prev_page = page;
        let nent = read_var(enc, &mut p)? as usize;
        let z = (8 + nent * 2) as u32;
        out.extend_from_slice(&page.to_le_bytes());
        out.extend_from_slice(&z.to_le_bytes());
        let mut prev_off = 0u16;
        for _ in 0..nent {
            let code = read_var(enc, &mut p)?;
            let (typ, d) = if code & 1 == 0 {
                (default_typ, (code >> 1) as u16)
            } else {
                let v = code >> 1;
                (((v >> 12) & 15) as u16, (v & 4095) as u16)
            };
            let off = prev_off.wrapping_add(d) & 4095;
            prev_off = off;
            let q = (typ << 12) | off;
            out.extend_from_slice(&q.to_le_bytes());
        }
    }
    out.extend_from_slice(&enc[p..]);
    if out.len() != raw_len {
        return Err("PEB2 reltab len".into());
    }
    Ok(out)
}

fn encode_pdata(slice: &[u8]) -> Vec<u8> {
    let n = slice.len() / 12;
    let tail = &slice[n * 12..];
    let mut b_deltas = Vec::with_capacity(n * 2);
    let mut flens = Vec::with_capacity(n * 2);
    let mut u_deltas = Vec::with_capacity(n * 2);
    let mut prev_b = 0u32;
    let mut prev_u = 0u32;
    let push_zz = |out: &mut Vec<u8>, d: i32| {
        let zz = ((d << 1) ^ (d >> 31)) as u32;
        push_var(out, zz);
    };
    for i in 0..n {
        let q = i * 12;
        let b = u32::from_le_bytes(slice[q..q + 4].try_into().unwrap());
        let e = u32::from_le_bytes(slice[q + 4..q + 8].try_into().unwrap());
        let u = u32::from_le_bytes(slice[q + 8..q + 12].try_into().unwrap());
        push_zz(&mut b_deltas, b.wrapping_sub(prev_b) as i32);
        push_zz(&mut flens, e.wrapping_sub(b) as i32);
        push_zz(&mut u_deltas, u.wrapping_sub(prev_u) as i32);
        prev_b = b;
        prev_u = u;
    }
    let mut out =
        Vec::with_capacity(16 + b_deltas.len() + flens.len() + u_deltas.len() + tail.len());
    out.extend_from_slice(&(slice.len() as u32).to_le_bytes());
    out.extend_from_slice(&(b_deltas.len() as u32).to_le_bytes());
    out.extend_from_slice(&(flens.len() as u32).to_le_bytes());
    out.extend_from_slice(&(u_deltas.len() as u32).to_le_bytes());
    out.extend_from_slice(&b_deltas);
    out.extend_from_slice(&flens);
    out.extend_from_slice(&u_deltas);
    out.extend_from_slice(tail);
    out
}

fn decode_pdata(enc: &[u8]) -> R<Vec<u8>> {
    if enc.len() < 16 {
        return Err("PEB2 pdata hdr".into());
    }
    let raw_len = u32::from_le_bytes(enc[0..4].try_into().unwrap()) as usize;
    let bl = u32::from_le_bytes(enc[4..8].try_into().unwrap()) as usize;
    let fl = u32::from_le_bytes(enc[8..12].try_into().unwrap()) as usize;
    let ul = u32::from_le_bytes(enc[12..16].try_into().unwrap()) as usize;
    let n = raw_len / 12;
    let tail_len = raw_len - n * 12;
    if 16usize
        .saturating_add(bl)
        .saturating_add(fl)
        .saturating_add(ul)
        .saturating_add(tail_len)
        != enc.len()
    {
        return Err("PEB2 pdata bounds".into());
    }
    let bs = &enc[16..16 + bl];
    let fs = &enc[16 + bl..16 + bl + fl];
    let us = &enc[16 + bl + fl..16 + bl + fl + ul];
    let tail = &enc[16 + bl + fl + ul..];
    let (mut bp, mut fp, mut up) = (0usize, 0usize, 0usize);
    let read_zz = |s: &[u8], p: &mut usize| -> R<i32> {
        let zz = read_var(s, p)?;
        Ok(((zz >> 1) as i32) ^ -((zz & 1) as i32))
    };
    let mut out = Vec::with_capacity(raw_len);
    let mut prev_b = 0u32;
    let mut prev_u = 0u32;
    for _ in 0..n {
        let bd = read_zz(bs, &mut bp)?;
        let fd = read_zz(fs, &mut fp)?;
        let ud = read_zz(us, &mut up)?;
        let b = prev_b.wrapping_add(bd as u32);
        let e = b.wrapping_add(fd as u32);
        let u = prev_u.wrapping_add(ud as u32);
        out.extend_from_slice(&b.to_le_bytes());
        out.extend_from_slice(&e.to_le_bytes());
        out.extend_from_slice(&u.to_le_bytes());
        prev_b = b;
        prev_u = u;
    }
    if bp != bl || fp != fl || up != ul {
        return Err("PEB2 pdata terminal".into());
    }
    out.extend_from_slice(tail);
    Ok(out)
}

fn encode_elf_syms24(slice: &[u8]) -> Vec<u8> {
    let n = slice.len();
    let mut out = vec![0u8; n];
    let mut pos = 0usize;
    for c in 0..24usize {
        let mut prev = 0u8;
        let mut i = c;
        while i < n {
            let x = slice[i];
            out[pos] = x.wrapping_sub(prev);
            prev = x;
            pos += 1;
            i += 24;
        }
    }
    out
}

fn decode_elf_syms24(enc: &[u8]) -> Vec<u8> {
    let n = enc.len();
    let mut out = vec![0u8; n];
    let mut pos = 0usize;
    for c in 0..24usize {
        let mut prev = 0u8;
        let mut i = c;
        while i < n {
            let x = prev.wrapping_add(enc[pos]);
            out[i] = x;
            prev = x;
            pos += 1;
            i += 24;
        }
    }
    out
}

struct Peb2Encoded {
    head: Vec<u8>,
    lanes: [Vec<u8>; NUM_LANES],
}

fn encode_mem(mut b: Vec<u8>) -> R<Peb2Encoded> {
    let pe = Pe::parse(&b).ok_or("Not a valid PE32/PE64")?;

    // In-place reloc64 (x64) / reloc32 (x86) base subtraction on non-exec sections
    let roffs = collect_nonexec_relocs(&b, &pe);
    if pe.machine == 0x8664 {
        for &x in &roffs {
            let v = get64(&b, x).unwrap();
            let d = v.wrapping_sub(pe.base);
            b[x..x + 8].copy_from_slice(&d.to_le_bytes());
        }
    } else if pe.machine == 0x14c {
        let base32 = pe.base as u32;
        for &x in &roffs {
            let v = get32(&b, x).unwrap();
            let d = v.wrapping_sub(base32);
            b[x..x + 4].copy_from_slice(&d.to_le_bytes());
        }
    }

    let is_elf_split = pe.base == 0
        && pe.exc_dir == (0, 0)
        && pe.reloc_dir == (0, 0)
        && pe.secs.iter().any(|s| s.flags == 1 || s.flags == 2);

    let pdata_range: Option<(usize, usize)> =
        if !is_elf_split && pe.machine == 0x8664 && pe.exc_dir.0 != 0 && pe.exc_dir.1 >= 24 {
            pe.map(pe.exc_dir.0, pe.exc_dir.1 as usize)
                .map(|off| (off, off + pe.exc_dir.1 as usize))
        } else {
            None
        };
    let reltab_range: Option<(usize, usize)> =
        if !is_elf_split && pe.reloc_dir.0 != 0 && pe.reloc_dir.1 >= 8 {
            pe.map(pe.reloc_dir.0, pe.reloc_dir.1 as usize)
                .map(|off| (off, off + pe.reloc_dir.1 as usize))
        } else {
            None
        };

    let (pdata_bytes, reltab_bytes, mut skips): (Vec<u8>, Vec<u8>, Vec<(usize, usize)>) =
        if is_elf_split {
            let mut str_buf = Vec::new();
            let mut sym_raw = Vec::new();
            let mut sk = Vec::new();
            for s in &pe.secs {
                if s.flags == 1 {
                    str_buf.extend_from_slice(&b[s.off..s.end]);
                    sk.push((s.off, s.end));
                } else if s.flags == 2 {
                    sym_raw.extend_from_slice(&b[s.off..s.end]);
                    sk.push((s.off, s.end));
                }
            }
            sk.sort_unstable_by_key(|r| r.0);
            let sym_enc = if !sym_raw.is_empty() {
                encode_elf_syms24(&sym_raw)
            } else {
                Vec::new()
            };
            (str_buf, sym_enc, sk)
        } else {
            let pd = pdata_range.map_or_else(Vec::new, |(a, z)| encode_pdata(&b[a..z]));
            let default_rel_typ = if pe.machine == 0x8664 { 10u16 } else { 3u16 };
            let rt = reltab_range.map_or_else(Vec::new, |(a, z)| {
                encode_reloc_table(&b[a..z], default_rel_typ)
            });
            let mut sk: Vec<(usize, usize)> = Vec::with_capacity(2);
            if let Some(r) = pdata_range {
                sk.push(r);
            }
            if let Some(r) = reltab_range {
                sk.push(r);
            }
            sk.sort_unstable_by_key(|r| r.0);
            (pd, rt, sk)
        };
    let _ = &mut skips;

    let copy_nonexec = |from: usize, to: usize, dst: &mut Vec<u8>| {
        let mut p = from;
        for &(sa, sb) in &skips {
            if sb <= p {
                continue;
            }
            if sa >= to {
                break;
            }
            if sa > p {
                dst.extend_from_slice(&b[p..sa]);
            }
            p = sb.min(to);
        }
        if p < to {
            dst.extend_from_slice(&b[p..to]);
        }
    };

    let mut main_buf = Vec::with_capacity(b.len() * 3 / 4);
    let mut nonexec_buf = Vec::with_capacity(b.len() / 4);
    let mut call_bytes: Vec<u8> = Vec::with_capacity(2 << 20);
    let mut jmp_bytes: Vec<u8> = Vec::with_capacity(512 << 10);
    let mut jcc_bytes: Vec<u8> = Vec::with_capacity(512 << 10);
    let mut rip_bytes: Vec<u8> = Vec::with_capacity(2 << 20);
    let mut f_call = BitWriter::new();
    let mut f_jmp = BitWriter::new();
    let mut f_jcc = BitWriter::new();
    let mut f_rip = BitWriter::new();

    let exec_secs: Vec<Sec> = pe
        .secs
        .iter()
        .copied()
        .filter(|s| (s.flags & 0x2000_0000) != 0)
        .collect();
    let exec_ranges: Vec<(usize, usize)> = exec_secs.iter().map(|s| (s.off, s.end)).collect();
    let exec_relocs_x86: Vec<usize> = if pe.machine == 0x14c {
        if let Some((ra, rz)) = reltab_range {
            collect_exec_relocs_x86(&b[ra..rz], ra, rz, &pe.secs, &exec_ranges)
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut er_idx = 0usize;
    let base32 = pe.base as u32;
    let mut pos = 0usize;
    let is_x64 = pe.machine == 0x8664;
    let is_arm64 = pe.machine == 0x00b7;

    for s in &exec_secs {
        if pos < s.off {
            copy_nonexec(pos, s.off, &mut nonexec_buf);
        }
        if is_arm64 {
            let mut i = s.off;
            while i + 4 <= s.end {
                let w = get32(&b, i).unwrap();
                let rva = s.rva.wrapping_add((i - s.off) as u32);
                let out_w = if (w & 0x7c00_0000) == 0x1400_0000 {
                    let abs26 = (rva >> 2).wrapping_add(w) & 0x03ff_ffff;
                    (w & 0xfc00_0000) | abs26
                } else if (w & 0x9f00_0000) == 0x9000_0000 {
                    let imm21 = ((w >> 29) & 3) | (((w >> 5) & 0x7ffff) << 2);
                    let abs21 = (rva >> 12).wrapping_add(imm21) & 0x1f_ffff;
                    (w & 0x9f00_001f) | ((abs21 & 3) << 29) | (((abs21 >> 2) & 0x7ffff) << 5)
                } else {
                    w
                };
                main_buf.extend_from_slice(&out_w.to_le_bytes());
                i += 4;
            }
            if i < s.end {
                main_buf.extend_from_slice(&b[i..s.end]);
            }
            pos = s.end;
            continue;
        }
        let sec_rva_lo = s.rva;
        let sec_rva_hi = s.rva.wrapping_add((s.end - s.off) as u32);
        let mut i = s.off;
        while i < s.end {
            while er_idx < exec_relocs_x86.len() && exec_relocs_x86[er_idx] < i {
                er_idx += 1;
            }
            let next_er = if er_idx < exec_relocs_x86.len() {
                exec_relocs_x86[er_idx]
            } else {
                usize::MAX
            };
            if i == next_er && i + 4 <= s.end {
                let v = get32(&b, i).unwrap();
                rip_bytes.extend_from_slice(&v.wrapping_sub(base32).to_be_bytes());
                i += 4;
                er_idx += 1;
                continue;
            }
            let stop = s.end.min(next_er);
            let op = b[i];
            if INTERESTING[op as usize] == 0 {
                let start = i;
                i += 1;
                while i < stop && INTERESTING[b[i] as usize] == 0 {
                    i += 1;
                }
                main_buf.extend_from_slice(&b[start..i]);
                continue;
            }
            if (op == 0xe8 || op == 0xe9) && i + 5 <= stop {
                main_buf.push(op);
                let disp = get32(&b, i + 1).unwrap();
                let next_rva = s.rva.wrapping_add((i + 5 - s.off) as u32);
                let target = disp.wrapping_add(next_rva);
                if target >= sec_rva_lo && target < sec_rva_hi {
                    if op == 0xe8 {
                        f_call.push(true);
                        call_bytes.extend_from_slice(&target.to_be_bytes());
                    } else {
                        f_jmp.push(true);
                        let sdisp = disp as i32;
                        if sdisp != 0 && sdisp > -4096 && sdisp < 4096 {
                            let zz = ((sdisp << 1) ^ (sdisp >> 31)) as u32;
                            push_var(&mut jcc_bytes, zz);
                        } else {
                            push_var(&mut jcc_bytes, 0);
                            jmp_bytes.extend_from_slice(&target.to_be_bytes());
                        }
                    }
                    i += 5;
                } else {
                    if op == 0xe8 {
                        f_call.push(false);
                    } else {
                        f_jmp.push(false);
                    }
                    i += 1;
                }
                continue;
            }
            if op == 0x0f && i + 6 <= stop && (0x80..=0x8f).contains(&b[i + 1]) {
                let disp = get32(&b, i + 2).unwrap();
                let next_rva = s.rva.wrapping_add((i + 6 - s.off) as u32);
                let target = disp.wrapping_add(next_rva);
                main_buf.push(0x0f);
                main_buf.push(b[i + 1]);
                if target >= sec_rva_lo && target < sec_rva_hi {
                    f_jcc.push(true);
                    let sdisp = disp as i32;
                    if sdisp != 0 && sdisp > -8192 && sdisp < 8192 {
                        let zz = ((sdisp << 1) ^ (sdisp >> 31)) as u32;
                        push_var(&mut jcc_bytes, zz);
                    } else {
                        push_var(&mut jcc_bytes, 0);
                        jmp_bytes.extend_from_slice(&target.to_be_bytes());
                    }
                    i += 6;
                } else {
                    f_jcc.push(false);
                    i += 2;
                }
                continue;
            }
            if is_x64 {
                if let Some(hl) = match_rip_hdr_sse(&b, i, s.end) {
                    let disp = get32(&b, i + hl).unwrap();
                    let next_rva = s.rva.wrapping_add((i + hl + 4 - s.off) as u32);
                    let target = disp.wrapping_add(next_rva);
                    main_buf.extend_from_slice(&b[i..i + hl]);
                    if target < pe.image {
                        f_rip.push(true);
                        rip_bytes.extend_from_slice(&target.to_be_bytes());
                        i += hl + 4;
                    } else {
                        f_rip.push(false);
                        i += hl;
                    }
                    continue;
                }
            }
            main_buf.push(op);
            i += 1;
        }
        pos = s.end;
    }
    if pos < b.len() {
        copy_nonexec(pos, b.len(), &mut nonexec_buf);
    }

    let fc = f_call.finish();
    let fj = f_jmp.finish();
    let fk = f_jcc.finish();
    let fr = f_rip.finish();
    let mut flag_bytes = Vec::with_capacity(16 + fc.len() + fj.len() + fk.len() + fr.len());
    flag_bytes.extend_from_slice(&(fc.len() as u32).to_le_bytes());
    flag_bytes.extend_from_slice(&(fj.len() as u32).to_le_bytes());
    flag_bytes.extend_from_slice(&(fk.len() as u32).to_le_bytes());
    flag_bytes.extend_from_slice(&(fr.len() as u32).to_le_bytes());
    flag_bytes.extend_from_slice(&fc);
    flag_bytes.extend_from_slice(&fj);
    flag_bytes.extend_from_slice(&fk);
    flag_bytes.extend_from_slice(&fr);

    let mut head = Vec::with_capacity(128 + pe.secs.len() * 24);
    head.extend_from_slice(b"PEB2");
    head.push(if is_elf_split { 19u8 } else { 18u8 }); // 18=peb2-win, 19=elf64-split (lane7=strtab, lane8=sym24)
    head.extend_from_slice(&(b.len() as u64).to_le_bytes());
    head.extend_from_slice(&pe.base.to_le_bytes());
    head.extend_from_slice(&pe.machine.to_le_bytes());
    head.extend_from_slice(&pe.image.to_le_bytes());
    head.extend_from_slice(&(pe.secs.len() as u32).to_le_bytes());
    for s in &pe.secs {
        head.extend_from_slice(&(s.off as u64).to_le_bytes());
        head.extend_from_slice(&(s.end as u64).to_le_bytes());
        head.extend_from_slice(&s.rva.to_le_bytes());
        head.extend_from_slice(&s.flags.to_le_bytes());
    }
    let (pd_off, pd_len) = pdata_range.map_or((0u64, 0u32), |(a, z)| (a as u64, (z - a) as u32));
    head.extend_from_slice(&pd_off.to_le_bytes());
    head.extend_from_slice(&pd_len.to_le_bytes());
    let (rt_off, rt_len) = reltab_range.map_or((0u64, 0u32), |(a, z)| (a as u64, (z - a) as u32));
    head.extend_from_slice(&rt_off.to_le_bytes());
    head.extend_from_slice(&rt_len.to_le_bytes());

    Ok(Peb2Encoded {
        head,
        lanes: [
            main_buf,
            nonexec_buf,
            flag_bytes,
            call_bytes,
            jmp_bytes,
            jcc_bytes,
            rip_bytes,
            pdata_bytes,
            reltab_bytes,
        ],
    })
}

fn decode_mem(head: &[u8], lanes: &[Vec<u8>; NUM_LANES]) -> R<Vec<u8>> {
    if head.len() < 31 || &head[..4] != b"PEB2" || (head[4] != 18 && head[4] != 19) {
        return Err("PEB2 bad header".into());
    }
    let is_elf_split = head[4] == 19;
    let orig_len = u64::from_le_bytes(head[5..13].try_into().unwrap()) as usize;
    let base = u64::from_le_bytes(head[13..21].try_into().unwrap());
    let machine = u16::from_le_bytes(head[21..23].try_into().unwrap());
    let _image = u32::from_le_bytes(head[23..27].try_into().unwrap());
    let nsec = u32::from_le_bytes(head[27..31].try_into().unwrap()) as usize;
    let need_head = 31usize
        .checked_add(nsec.checked_mul(24).ok_or("PEB2 nsec ovf")?)
        .ok_or("PEB2 head ovf")?
        .checked_add(24)
        .ok_or("PEB2 tail ovf")?;
    if head.len() != need_head {
        return Err("PEB2 header length mismatch".into());
    }
    let mut hp = 31usize;
    let mut secs = Vec::with_capacity(nsec);
    for _ in 0..nsec {
        let off = u64::from_le_bytes(head[hp..hp + 8].try_into().unwrap()) as usize;
        let end = u64::from_le_bytes(head[hp + 8..hp + 16].try_into().unwrap()) as usize;
        let rva = u32::from_le_bytes(head[hp + 16..hp + 20].try_into().unwrap());
        let flags = u32::from_le_bytes(head[hp + 20..hp + 24].try_into().unwrap());
        hp += 24;
        if off > end || end > orig_len {
            return Err("PEB2 sec bounds".into());
        }
        secs.push(Sec {
            off,
            end,
            rva,
            flags,
        });
    }
    let pd_off = u64::from_le_bytes(head[hp..hp + 8].try_into().unwrap()) as usize;
    let pd_len = u32::from_le_bytes(head[hp + 8..hp + 12].try_into().unwrap()) as usize;
    let rt_off = u64::from_le_bytes(head[hp + 12..hp + 20].try_into().unwrap()) as usize;
    let rt_len = u32::from_le_bytes(head[hp + 20..hp + 24].try_into().unwrap()) as usize;

    let main_buf = &lanes[0];
    let nonexec_buf = &lanes[1];
    let flag_bytes = &lanes[2];
    let call_bytes = &lanes[3];
    let jmp_bytes = &lanes[4];
    let jcc_bytes = &lanes[5];
    let rip_bytes = &lanes[6];
    let pdata_enc = &lanes[7];
    let reltab_enc = &lanes[8];

    if call_bytes.len() % 4 != 0 || jmp_bytes.len() % 4 != 0 || rip_bytes.len() % 4 != 0 {
        return Err("PEB2 u32 lane alignment".into());
    }
    let pdata_raw = if !is_elf_split && pd_len > 0 {
        decode_pdata(pdata_enc)?
    } else {
        Vec::new()
    };
    if !is_elf_split && pd_len > 0 && pdata_raw.len() != pd_len {
        return Err("PEB2 pdata len".into());
    }
    let default_rel_typ = if machine == 0x8664 { 10u16 } else { 3u16 };
    let reltab_raw = if !is_elf_split && rt_len > 0 {
        decode_reloc_table(reltab_enc, default_rel_typ)?
    } else {
        Vec::new()
    };
    if !is_elf_split && rt_len > 0 && reltab_raw.len() != rt_len {
        return Err("PEB2 reltab len".into());
    }
    let elf_sym_raw = if is_elf_split && !reltab_enc.is_empty() {
        if reltab_enc.len() % 24 != 0 {
            return Err("PEB2 elf sym24 align".into());
        }
        decode_elf_syms24(reltab_enc)
    } else {
        Vec::new()
    };
    let mut elf_skips: Vec<(usize, usize, u8)> = Vec::new();
    if is_elf_split {
        for s in &secs {
            if s.flags == 1 {
                elf_skips.push((s.off, s.end, 1));
            } else if s.flags == 2 {
                elf_skips.push((s.off, s.end, 2));
            }
        }
        elf_skips.sort_unstable_by_key(|x| x.0);
    }
    let mut elf_skip_idx = 0usize;
    let mut elf_str_pos = 0usize;
    let mut elf_sym_pos = 0usize;

    if flag_bytes.len() < 16 {
        return Err("PEB2 sep_flags hdr".into());
    }
    let l0 = u32::from_le_bytes(flag_bytes[0..4].try_into().unwrap()) as usize;
    let l1 = u32::from_le_bytes(flag_bytes[4..8].try_into().unwrap()) as usize;
    let l2 = u32::from_le_bytes(flag_bytes[8..12].try_into().unwrap()) as usize;
    let l3 = u32::from_le_bytes(flag_bytes[12..16].try_into().unwrap()) as usize;
    if 16usize
        .saturating_add(l0)
        .saturating_add(l1)
        .saturating_add(l2)
        .saturating_add(l3)
        != flag_bytes.len()
    {
        return Err("PEB2 sep_flags bounds".into());
    }
    let o1 = 16 + l0;
    let o2 = o1 + l1;
    let o3 = o2 + l2;
    let mut fr_call = BitReader::new(&flag_bytes[16..o1]);
    let mut fr_jmp = BitReader::new(&flag_bytes[o1..o2]);
    let mut fr_jcc = BitReader::new(&flag_bytes[o2..o3]);
    let mut fr_rip = BitReader::new(&flag_bytes[o3..]);

    let exec_secs: Vec<Sec> = secs
        .iter()
        .copied()
        .filter(|s| (s.flags & 0x2000_0000) != 0)
        .collect();

    let mut out = Vec::with_capacity(orig_len);
    let mut mp = 0usize;
    let mut np = 0usize;
    let mut cp = 0usize;
    let mut jp = 0usize;
    let mut rp = 0usize;
    let mut jcc_pos = 0usize;
    let mut pdata_done = pd_len == 0;
    let mut reltab_done = rt_len == 0;
    let is_x64 = machine == 0x8664;

    let mut emit_nonexec = |target_end: usize,
                            out: &mut Vec<u8>,
                            sp: &mut usize,
                            pdata_done: &mut bool,
                            reltab_done: &mut bool|
     -> R<()> {
        if is_elf_split {
            while out.len() < target_end {
                if elf_skip_idx < elf_skips.len() && elf_skips[elf_skip_idx].0 < target_end {
                    let (sa, sb, kind) = elf_skips[elf_skip_idx];
                    if sa < out.len() || sb > target_end {
                        return Err("PEB2 elf nonexec overlap".into());
                    }
                    let gap = sa - out.len();
                    if gap > 0 {
                        let slice = nonexec_buf
                            .get(*sp..*sp + gap)
                            .ok_or("PEB2 nonexec short")?;
                        out.extend_from_slice(slice);
                        *sp += gap;
                    }
                    let slen = sb - sa;
                    if kind == 1 {
                        let slice = pdata_enc
                            .get(elf_str_pos..elf_str_pos + slen)
                            .ok_or("PEB2 elf str short")?;
                        out.extend_from_slice(slice);
                        elf_str_pos += slen;
                    } else {
                        let slice = elf_sym_raw
                            .get(elf_sym_pos..elf_sym_pos + slen)
                            .ok_or("PEB2 elf sym short")?;
                        out.extend_from_slice(slice);
                        elf_sym_pos += slen;
                    }
                    elf_skip_idx += 1;
                } else {
                    let gap = target_end - out.len();
                    if gap > 0 {
                        let slice = nonexec_buf
                            .get(*sp..*sp + gap)
                            .ok_or("PEB2 nonexec short")?;
                        out.extend_from_slice(slice);
                        *sp += gap;
                    }
                }
            }
            return Ok(());
        }
        while out.len() < target_end {
            let mut best_off = target_end;
            let mut kind = 0u8;
            if !*pdata_done && pd_off < best_off {
                best_off = pd_off;
                kind = 2;
            }
            if !*reltab_done && rt_off < best_off {
                best_off = rt_off;
                kind = 3;
            }
            if best_off < out.len() {
                return Err("PEB2 nonexec overlap".into());
            }
            let gap = best_off - out.len();
            if gap > 0 {
                let slice = nonexec_buf
                    .get(*sp..*sp + gap)
                    .ok_or("PEB2 nonexec short")?;
                out.extend_from_slice(slice);
                *sp += gap;
            }
            match kind {
                2 => {
                    out.extend_from_slice(&pdata_raw);
                    *pdata_done = true;
                }
                3 => {
                    out.extend_from_slice(&reltab_raw);
                    *reltab_done = true;
                }
                _ => {}
            }
        }
        Ok(())
    };

    #[inline(always)]
    fn read_be32(buf: &[u8], p: &mut usize) -> R<u32> {
        let s = buf.get(*p..*p + 4).ok_or("PEB2 u32 lane short")?;
        *p += 4;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    let mlen = main_buf.len();
    let mptr = main_buf.as_ptr();
    let exec_ranges: Vec<(usize, usize)> = exec_secs.iter().map(|s| (s.off, s.end)).collect();
    let exec_relocs_x86: Vec<usize> = if machine == 0x14c && rt_len >= 8 {
        collect_exec_relocs_x86(&reltab_raw, rt_off, rt_off + rt_len, &secs, &exec_ranges)
    } else {
        Vec::new()
    };
    let mut er_idx = 0usize;
    let base32 = base as u32;
    for s in &exec_secs {
        if out.len() < s.off {
            emit_nonexec(s.off, &mut out, &mut np, &mut pdata_done, &mut reltab_done)?;
        }
        let sec_end = s.end;
        let sec_off = s.off;
        let sec_rva = s.rva;
        if machine == 0x00b7 {
            let mut cur = out.len();
            while cur + 4 <= sec_end {
                if mp + 4 > mlen {
                    return Err("PEB2 arm64 main short".into());
                }
                let w = u32::from_le_bytes(main_buf[mp..mp + 4].try_into().unwrap());
                mp += 4;
                let rva = sec_rva.wrapping_add((cur - sec_off) as u32);
                let orig_w = if (w & 0x7c00_0000) == 0x1400_0000 {
                    let rel26 = w.wrapping_sub(rva >> 2) & 0x03ff_ffff;
                    (w & 0xfc00_0000) | rel26
                } else if (w & 0x9f00_0000) == 0x9000_0000 {
                    let abs21 = ((w >> 29) & 3) | (((w >> 5) & 0x7ffff) << 2);
                    let imm21 = abs21.wrapping_sub(rva >> 12) & 0x1f_ffff;
                    (w & 0x9f00_001f) | ((imm21 & 3) << 29) | (((imm21 >> 2) & 0x7ffff) << 5)
                } else {
                    w
                };
                out.extend_from_slice(&orig_w.to_le_bytes());
                cur += 4;
            }
            while cur < sec_end {
                if mp >= mlen {
                    return Err("PEB2 arm64 tail short".into());
                }
                out.push(main_buf[mp]);
                mp += 1;
                cur += 1;
            }
            continue;
        }
        let dst = out.as_mut_ptr();
        let mut cur = out.len();
        if exec_relocs_x86.is_empty() {
            while cur < sec_end {
                if mp >= mlen {
                    return Err("PEB2 exec main short".into());
                }
                let op = unsafe { *mptr.add(mp) };
                if INTERESTING[op as usize] == 0 {
                    unsafe {
                        *dst.add(cur) = op;
                    }
                    cur += 1;
                    mp += 1;
                    continue;
                }
                if (op & 0xf0) == 0x40 {
                    if is_x64 && sec_end - cur >= 7 && mp + 3 <= mlen {
                        let b2 = unsafe { *mptr.add(mp + 2) };
                        if (b2 & 0xc7) == 0x05 {
                            let op1 = unsafe { *mptr.add(mp + 1) };
                            if REX_RIP_OP1[op1 as usize] != 0 {
                                unsafe {
                                    std::ptr::copy_nonoverlapping(mptr.add(mp), dst.add(cur), 3);
                                }
                                mp += 3;
                                cur += 3;
                                if fr_rip.next()? {
                                    let target = read_be32(rip_bytes, &mut rp)?;
                                    let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                    let disp = target.wrapping_sub(next_rva).to_le_bytes();
                                    unsafe {
                                        std::ptr::copy_nonoverlapping(
                                            disp.as_ptr(),
                                            dst.add(cur),
                                            4,
                                        );
                                    }
                                    cur += 4;
                                }
                                continue;
                            }
                        } else if unsafe { *mptr.add(mp + 1) } == 0x0f
                            && sec_end - cur >= 8
                            && mp + 4 <= mlen
                            && (unsafe { *mptr.add(mp + 3) } & 0xc7) == 0x05
                            && REX_0F_RIP_OP2[b2 as usize] != 0
                        {
                            unsafe {
                                std::ptr::copy_nonoverlapping(mptr.add(mp), dst.add(cur), 4);
                            }
                            mp += 4;
                            cur += 4;
                            if fr_rip.next()? {
                                let target = read_be32(rip_bytes, &mut rp)?;
                                let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                let disp = target.wrapping_sub(next_rva).to_le_bytes();
                                unsafe {
                                    std::ptr::copy_nonoverlapping(disp.as_ptr(), dst.add(cur), 4);
                                }
                                cur += 4;
                            }
                            continue;
                        }
                    }
                    unsafe {
                        *dst.add(cur) = op;
                    }
                    cur += 1;
                    mp += 1;
                    continue;
                }
                if (op == 0xe8 || op == 0xe9) && cur + 5 <= sec_end {
                    unsafe {
                        *dst.add(cur) = op;
                    }
                    cur += 1;
                    mp += 1;
                    let bit = if op == 0xe8 {
                        fr_call.next()?
                    } else {
                        fr_jmp.next()?
                    };
                    if bit {
                        let disp_le = if op == 0xe8 {
                            let target = read_be32(call_bytes, &mut cp)?;
                            let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                            target.wrapping_sub(next_rva).to_le_bytes()
                        } else {
                            let zz = read_var(jcc_bytes, &mut jcc_pos)?;
                            if zz == 0 {
                                let target = read_be32(jmp_bytes, &mut jp)?;
                                let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                target.wrapping_sub(next_rva).to_le_bytes()
                            } else {
                                let sdisp = ((zz >> 1) as i32) ^ -((zz & 1) as i32);
                                (sdisp as u32).to_le_bytes()
                            }
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(disp_le.as_ptr(), dst.add(cur), 4);
                        }
                        cur += 4;
                    }
                    continue;
                }
                if op == 0x0f
                    && cur + 6 <= sec_end
                    && mp + 1 < mlen
                    && (unsafe { *mptr.add(mp + 1) } & 0xf0) == 0x80
                {
                    unsafe {
                        *dst.add(cur) = 0x0f;
                        *dst.add(cur + 1) = *mptr.add(mp + 1);
                    }
                    cur += 2;
                    mp += 2;
                    if fr_jcc.next()? {
                        let zz = read_var(jcc_bytes, &mut jcc_pos)?;
                        let disp_le = if zz == 0 {
                            let target = read_be32(jmp_bytes, &mut jp)?;
                            let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                            target.wrapping_sub(next_rva).to_le_bytes()
                        } else {
                            let sdisp = ((zz >> 1) as i32) ^ -((zz & 1) as i32);
                            (sdisp as u32).to_le_bytes()
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(disp_le.as_ptr(), dst.add(cur), 4);
                        }
                        cur += 4;
                    }
                    continue;
                }
                if is_x64 {
                    let rem_orig = sec_end - cur;
                    if rem_orig >= 7 {
                        if matches!(op, 0x8b | 0x8d | 0x89 | 0xff) {
                            if mp + 2 <= mlen && (unsafe { *mptr.add(mp + 1) } & 0xc7) == 0x05 {
                                unsafe {
                                    std::ptr::copy_nonoverlapping(mptr.add(mp), dst.add(cur), 2);
                                }
                                cur += 2;
                                mp += 2;
                                if fr_rip.next()? {
                                    let target = read_be32(rip_bytes, &mut rp)?;
                                    let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                    let disp = target.wrapping_sub(next_rva).to_le_bytes();
                                    unsafe {
                                        std::ptr::copy_nonoverlapping(
                                            disp.as_ptr(),
                                            dst.add(cur),
                                            4,
                                        );
                                    }
                                    cur += 4;
                                }
                                continue;
                            }
                        } else if matches!(op, 0xf2 | 0xf3 | 0x66) {
                            let mut p = mp + 1;
                            if p < mlen && (unsafe { *mptr.add(p) } & 0xf0) == 0x40 {
                                p += 1;
                            }
                            let hdr = p - mp;
                            if rem_orig >= hdr + 7
                                && p + 3 <= mlen
                                && unsafe { *mptr.add(p) } == 0x0f
                                && (unsafe { *mptr.add(p + 2) } & 0xc7) == 0x05
                                && SSE_0F_RIP_OP2[unsafe { *mptr.add(p + 1) } as usize] != 0
                            {
                                let hl = hdr + 3;
                                unsafe {
                                    std::ptr::copy_nonoverlapping(mptr.add(mp), dst.add(cur), hl);
                                }
                                cur += hl;
                                mp += hl;
                                if fr_rip.next()? {
                                    let target = read_be32(rip_bytes, &mut rp)?;
                                    let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                    let disp = target.wrapping_sub(next_rva).to_le_bytes();
                                    unsafe {
                                        std::ptr::copy_nonoverlapping(
                                            disp.as_ptr(),
                                            dst.add(cur),
                                            4,
                                        );
                                    }
                                    cur += 4;
                                }
                                continue;
                            }
                        }
                    }
                }
                unsafe {
                    *dst.add(cur) = op;
                }
                cur += 1;
                mp += 1;
            }
        } else {
            while cur < sec_end {
                while er_idx < exec_relocs_x86.len() && exec_relocs_x86[er_idx] < cur {
                    er_idx += 1;
                }
                let next_er = if er_idx < exec_relocs_x86.len() {
                    exec_relocs_x86[er_idx]
                } else {
                    usize::MAX
                };
                if cur == next_er && cur + 4 <= sec_end {
                    let rva = read_be32(rip_bytes, &mut rp)?;
                    let v = rva.wrapping_add(base32).to_le_bytes();
                    unsafe {
                        std::ptr::copy_nonoverlapping(v.as_ptr(), dst.add(cur), 4);
                    }
                    cur += 4;
                    er_idx += 1;
                    continue;
                }
                let stop = sec_end.min(next_er);
                if mp >= mlen {
                    return Err("PEB2 exec main short".into());
                }
                let op = unsafe { *mptr.add(mp) };
                if INTERESTING[op as usize] == 0 {
                    unsafe {
                        *dst.add(cur) = op;
                    }
                    cur += 1;
                    mp += 1;
                    continue;
                }
                if (op == 0xe8 || op == 0xe9) && cur + 5 <= stop {
                    unsafe {
                        *dst.add(cur) = op;
                    }
                    cur += 1;
                    mp += 1;
                    let bit = if op == 0xe8 {
                        fr_call.next()?
                    } else {
                        fr_jmp.next()?
                    };
                    if bit {
                        let disp_le = if op == 0xe8 {
                            let target = read_be32(call_bytes, &mut cp)?;
                            let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                            target.wrapping_sub(next_rva).to_le_bytes()
                        } else {
                            let zz = read_var(jcc_bytes, &mut jcc_pos)?;
                            if zz == 0 {
                                let target = read_be32(jmp_bytes, &mut jp)?;
                                let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                                target.wrapping_sub(next_rva).to_le_bytes()
                            } else {
                                let sdisp = ((zz >> 1) as i32) ^ -((zz & 1) as i32);
                                (sdisp as u32).to_le_bytes()
                            }
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(disp_le.as_ptr(), dst.add(cur), 4);
                        }
                        cur += 4;
                    }
                    continue;
                }
                if op == 0x0f
                    && cur + 6 <= stop
                    && mp + 1 < mlen
                    && (unsafe { *mptr.add(mp + 1) } & 0xf0) == 0x80
                {
                    unsafe {
                        *dst.add(cur) = 0x0f;
                        *dst.add(cur + 1) = *mptr.add(mp + 1);
                    }
                    cur += 2;
                    mp += 2;
                    if fr_jcc.next()? {
                        let zz = read_var(jcc_bytes, &mut jcc_pos)?;
                        let disp_le = if zz == 0 {
                            let target = read_be32(jmp_bytes, &mut jp)?;
                            let next_rva = sec_rva.wrapping_add((cur + 4 - sec_off) as u32);
                            target.wrapping_sub(next_rva).to_le_bytes()
                        } else {
                            let sdisp = ((zz >> 1) as i32) ^ -((zz & 1) as i32);
                            (sdisp as u32).to_le_bytes()
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(disp_le.as_ptr(), dst.add(cur), 4);
                        }
                        cur += 4;
                    }
                    continue;
                }
                unsafe {
                    *dst.add(cur) = op;
                }
                cur += 1;
                mp += 1;
            }
        }
        unsafe {
            out.set_len(cur);
        }
    }
    if out.len() < orig_len {
        emit_nonexec(
            orig_len,
            &mut out,
            &mut np,
            &mut pdata_done,
            &mut reltab_done,
        )?;
    }

    // Restore in-place reloc64 (x64) / reloc32 (x86) base directly from reltab_raw + secs!
    if rt_len >= 8 {
        let roffs = collect_nonexec_relocs_slice(
            &reltab_raw,
            rt_off,
            rt_off + rt_len,
            &secs,
            &exec_ranges,
            machine,
        );
        if machine == 0x8664 {
            for &x in &roffs {
                let d = get64(&out, x).unwrap();
                let v = d.wrapping_add(base);
                out[x..x + 8].copy_from_slice(&v.to_le_bytes());
            }
        } else if machine == 0x14c {
            let base32 = base as u32;
            for &x in &roffs {
                let d = get32(&out, x).unwrap();
                let v = d.wrapping_add(base32);
                out[x..x + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }

    if out.len() != orig_len
        || mp != mlen
        || np != nonexec_buf.len()
        || cp != call_bytes.len()
        || jp != jmp_bytes.len()
        || rp != rip_bytes.len()
        || jcc_pos != jcc_bytes.len()
        || !pdata_done
        || !reltab_done
        || (is_elf_split
            && (elf_skip_idx != elf_skips.len()
                || elf_str_pos != pdata_enc.len()
                || elf_sym_pos != elf_sym_raw.len()))
    {
        return Err(format!(
            "PEB2 terminal mismatch out={}/{} mp={}/{} np={}/{} cp={}/{} jp={}/{} rp={}/{} jcc={}/{}",
            out.len(),
            orig_len,
            mp,
            mlen,
            np,
            nonexec_buf.len(),
            cp,
            call_bytes.len(),
            jp,
            jmp_bytes.len(),
            rp,
            rip_bytes.len(),
            jcc_pos,
            jcc_bytes.len()
        ));
    }
    Ok(out)
}

pub fn is_apeb2(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut m = [0u8; 8];
    f.read_exact(&mut m).is_ok() && &m == MAGIC
}

pub fn is_pe_header(b: &[u8]) -> bool {
    Pe::parse(b).is_some()
}

pub fn is_pe_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 4096];
    let Ok(n) = f.read(&mut head) else {
        return false;
    };
    if n >= 64
        && &head[..4] == b"\x7fELF"
        && head[4] == 2
        && head[5] == 1
        && matches!(get16(&head[..n], 18), Some(62 | 183))
    {
        return true;
    }
    if n < 128 || &head[..2] != b"MZ" {
        return false;
    }
    let Some(p) = get32(&head[..n], 0x3c).map(|v| v as usize) else {
        return false;
    };
    if p < 64 || p + 26 > n || &head[p..p + 4] != b"PE\0\0" {
        return false;
    }
    matches!(get16(&head[..n], p + 4), Some(0x14c | 0x8664))
}

struct GroupJob {
    lane_id: u8,
    lane_off: usize,
    raw_len: usize,
    block_size: usize,
    hc_depth: usize,
    use_dp: bool,
    prefer_bwt: bool,
    try_both: bool,
}

fn is_lz_preferred_main(slice: &[u8]) -> bool {
    if slice.len() <= (4 << 20) || std::env::var_os("ASYM_PEB2_MAIN_LZ").is_some() {
        return true;
    }
    let nwin = 8usize;
    let wsz = 65536usize;
    let mut sample = Vec::with_capacity(nwin * wsz);
    if slice.len() <= nwin * wsz {
        sample.extend_from_slice(slice);
    } else {
        for k in 0..nwin {
            let off = (slice.len() - wsz) * k / (nwin - 1);
            sample.extend_from_slice(&slice[off..off + wsz]);
        }
    }
    let tot = sample.len();
    let mut cc00 = 0usize;
    for &b in &sample {
        if b == 0xCC || b == 0x00 {
            cc00 += 1;
        }
    }
    // Unrolled/SIMD kernels (e.g. libxess.dll 35.2%) have >=30% 0xCC/0x00 density.
    if cc00 * 100 >= tot * 30 {
        return true;
    }
    // Check 16+ byte exact LZ match coverage.
    // Default (Balanced/Fast): >24 MiB .text with >=44% cov16 (e.g. large Godot C++ game binary).
    // Max preset (ASYM_PEB2_MAX): >=8 MiB .text with >=28% cov16 (catches large C++/UE game binaries without slowing Office DLLs).
    let max_mode = std::env::var_os("ASYM_PEB2_MAX").is_some();
    let min_len = if max_mode { 8 << 20 } else { 24 << 20 };
    if slice.len() < min_len {
        return false;
    }
    let mut tab = vec![0u32; 1 << 15];
    let mut cov16 = 0usize;
    let mut i = 0usize;
    let end = tot.saturating_sub(16);
    while i < end {
        let k4 = u32::from_le_bytes(sample[i..i + 4].try_into().unwrap());
        let h = ((k4.wrapping_mul(0x9e37_79b1)) >> 17) as usize;
        let prev = tab[h] as usize;
        tab[h] = (i + 1) as u32;
        if prev != 0 {
            let q = prev - 1;
            if i - q <= 65536 && sample[q..q + 4] == sample[i..i + 4] {
                let mut l = 4usize;
                let lim = 64.min(tot - i);
                while l < lim && sample[q + l] == sample[i + l] {
                    l += 1;
                }
                if l >= 16 {
                    cov16 += l;
                    i += l;
                    continue;
                }
            }
        }
        i += 1;
    }
    let thresh = if max_mode { 28 } else { 44 };
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "PEB2_MAIN_PROBE len={} cc00={:.1}% cov16={:.1}% thresh={}%",
            slice.len(),
            100.0 * cc00 as f64 / tot as f64,
            100.0 * cov16 as f64 / tot as f64,
            thresh
        );
    }
    cov16 * 100 >= tot * thresh
}

/// Detect string/symbol/JS-heavy non-exec data lanes (e.g. ELF64 .rodata + .strtab + .dynstr)
/// where parallel native29 BWT beats single-chain LZ both in size (-2+ MB) and pack speed (3-4x).
fn is_bwt_preferred_data(slice: &[u8]) -> bool {
    if slice.len() < (16 << 20) {
        return false;
    }
    let wins = 16usize;
    let wlen = 4096usize;
    let step = (slice.len() - wlen) / wins.max(1);
    let mut pr = 0usize;
    let mut an = 0usize;
    let mut tot = 0usize;
    for wi in 0..wins {
        let off = wi * step;
        for &b in &slice[off..off + wlen] {
            if (32..=126).contains(&b) {
                pr += 1;
                an += 1;
            } else if b == 0 || b == 9 || b == 10 || b == 13 {
                an += 1;
            }
            tot += 1;
        }
    }
    pr * 100 >= tot * 42 && an * 100 >= tot * 68
}

struct EncodedBlock {
    raw_len: usize,
    mode: u8, // 0=Raw, 1=LZM9, 2=Native29
    bytes: Vec<u8>,
}

struct EncodedGroup {
    lane_id: u8,
    lane_off: usize,
    raw_len: usize,
    blocks: Vec<EncodedBlock>,
}

pub fn pack_bytes_to_apeb2(
    raw: &[u8],
    orig_name: &str,
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
    main_groups: usize,
    data_groups: usize,
    block_kib: usize,
    hc_main: usize,
    hc_side: usize,
) -> R<Vec<u8>> {
    let orig_len = raw.len();
    let (orig_sha, encoded) = std::thread::scope(|sc| -> R<([u8; 64], Peb2Encoded)> {
        let sha_h = sc.spawn(|| -> R<[u8; 64]> {
            let mut h = Sha::new()?;
            h.update(raw)?;
            let hex = h.finish()?;
            hex.as_bytes()
                .try_into()
                .map_err(|_| "sha hex len".to_string())
        });
        let enc = encode_mem(raw.to_vec())?;
        let sha = sha_h.join().map_err(|_| "sha thread panic")??;
        Ok((sha, enc))
    })?;
    let block_size = (block_kib * 1024).clamp(65536, match9::MAX_DATA);
    let force_both = std::env::var_os("ASYM_PEB2_BOTH").is_some();
    let use_dp = std::env::var_os("ASYM_PEB2_NODP").is_none();
    let mut jobs: Vec<GroupJob> = Vec::new();
    let is_elf = raw.starts_with(b"\x7fELF");
    let fast_bwt_env = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
    for lane_id in 0..NUM_LANES {
        let len = encoded.lanes[lane_id].len();
        if len == 0 {
            continue;
        }
        let elf_bwt_lane = is_elf && (lane_id == 7 || lane_id == 8);
        let fast_preset_here = std::env::var_os("ASYM_FAST_PRESET").is_some();
        let main_is_bwt =
            (fast_preset_here && lane_id == 0 && !is_lz_preferred_main(&encoded.lanes[0]))
                || elf_bwt_lane;
        let requested_g = if main_is_bwt {
            let bwt_cap = if fast_preset_here {
                2 << 20
            } else if fast_bwt_env {
                block_size.min(6 << 20)
            } else {
                block_size.min(16 << 20)
            };
            len.div_ceil(bwt_cap).max(1)
        } else {
            match lane_id {
                0 => {
                    let div = if is_elf {
                        if fast_bwt_env {
                            14 << 20
                        } else {
                            18 << 20
                        }
                    } else {
                        10 << 20
                    };
                    main_groups.max(1).min((len / div).max(1))
                }
                1 => {
                    let smart_dg = if is_elf {
                        data_groups.max(2)
                    } else if (len >= (32 << 20) && len <= encoded.lanes[0].len().saturating_mul(2))
                        || is_bwt_preferred_data(&encoded.lanes[1])
                    {
                        data_groups.max(2)
                    } else {
                        data_groups.max(1)
                    };
                    smart_dg.min((len / (16 << 20)).max(1))
                }
                _ => 1,
            }
        };
        let min_g = (len + MAX_GROUP_BYTES - 1) / MAX_GROUP_BYTES;
        let g = requested_g.max(min_g).min(len.div_ceil(256 * 1024).max(1));
        let fast_preset = std::env::var_os("ASYM_FAST_PRESET").is_some();
        let hc = match lane_id {
            0 => {
                if fast_preset {
                    hc_main.min(2)
                } else if fast_bwt_env {
                    hc_main.min(6)
                } else if use_dp {
                    hc_main.min(12)
                } else {
                    hc_main
                }
            }
            1 => {
                if fast_preset {
                    hc_main.min(2)
                } else if fast_bwt_env {
                    hc_main.min(6)
                } else if len >= (24 << 20) {
                    hc_main.min(10)
                } else {
                    hc_main.min(12)
                }
            }
            _ => {
                if fast_preset {
                    hc_side.min(2)
                } else if fast_bwt_env {
                    hc_side.min(4)
                } else {
                    hc_side.min(12)
                }
            }
        };
        let lane_dp = use_dp && !(fast_bwt_env && len >= (12 << 20));
        let mut off = 0usize;
        for gi in 0..g {
            let rem = len - off;
            let left = g - gi;
            let chunk = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            let chunk_bwt =
                if lane_id == 0 && !main_is_bwt && !force_both && chunk <= (16 << 20) && g >= 2 {
                    !is_lz_preferred_main(&encoded.lanes[0][off..off + chunk])
                } else {
                    main_is_bwt && !force_both
                };
            jobs.push(GroupJob {
                lane_id: lane_id as u8,
                lane_off: off,
                raw_len: chunk,
                block_size,
                hc_depth: hc,
                use_dp: lane_dp,
                prefer_bwt: chunk_bwt,
                try_both: force_both,
            });
            off += chunk;
        }
    }
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| jobs[b].raw_len.cmp(&jobs[a].raw_len));
    let next_idx = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<EncodedGroup>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(jobs.len().max(1));
    std::thread::scope(|sc| -> R<()> {
        let mut handles = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jobs_ref = &jobs;
            let order_ref = &order;
            let enc_ref = &encoded;
            let next_ref = &next_idx;
            let res_ref = &results;
            handles.push(sc.spawn(move || -> R<()> {
                loop {
                    let oi = next_ref.fetch_add(1, Ordering::Relaxed);
                    if oi >= order_ref.len() {
                        break;
                    }
                    let ji = order_ref[oi];
                    let job = &jobs_ref[ji];
                    let slice = &enc_ref.lanes[job.lane_id as usize]
                        [job.lane_off..job.lane_off + job.raw_len];
                    let mut blocks = Vec::new();
                    if job.prefer_bwt && slice.len() <= (16 << 20) {
                        let mut best_mode = 0u8;
                        let mut best_bytes = slice.to_vec();
                        let fast_bwt = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
                        let nv_res = if fast_bwt {
                            lean.pack_r12(slice)
                        } else {
                            lean.pack(full, slice, strong, gate)
                        };
                        if let Ok(nv) = nv_res {
                            if nv.len() < best_bytes.len() {
                                best_mode = 2;
                                best_bytes = nv;
                            }
                        }
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: best_mode,
                            bytes: best_bytes,
                        });
                    } else if job.lane_id == 1
                        && slice.len() >= (1 << 20)
                        && crate::faststore::is_incompressible_payload(slice, lean)
                    {
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: 0,
                            bytes: slice.to_vec(),
                        });
                    } else if std::env::var_os("ASYM_FAST_PRESET").is_none()
                        && slice.len() <= (16 << 20)
                    {
                        let is_max = strong || std::env::var_os("ASYM_T10_DP").is_some();
                        let lvl = if is_max { 2 } else { 1 };
                        let mut best_mode = 0u8;
                        let mut best_bytes = slice.to_vec();
                        if let Some(v) = crate::lzr::encode(slice, lvl) {
                            if v.len() < best_bytes.len() {
                                best_mode = 3;
                                best_bytes = v;
                            }
                        }
                        if is_max && slice.len() <= (8 << 20) {
                            if let Some(v) = crate::cmx::encode(slice, 2) {
                                if v.len() < best_bytes.len() {
                                    best_mode = 4;
                                    best_bytes = v;
                                }
                            }
                        }
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: best_mode,
                            bytes: best_bytes,
                        });
                    } else {
                        let chain = match9::encode_group_chain_dp(
                            slice,
                            job.block_size,
                            job.hc_depth,
                            135,
                            job.use_dp,
                            |b| lean.pack(full, b, strong, gate).ok(),
                        );
                        blocks.reserve(chain.len());
                        let mut boff = 0usize;
                        for (blen, lzm) in chain {
                            let bslice = &slice[boff..boff + blen];
                            boff += blen;
                            let mut best_mode = 0u8;
                            let mut best_bytes = bslice.to_vec();
                            if let Some(v) = lzm {
                                if v.len() < best_bytes.len() {
                                    best_mode = 1;
                                    best_bytes = v;
                                }
                            }
                            if (job.try_both && blen <= (16 << 20))
                                || (blen <= (16 << 20)
                                    && job.lane_id != 0
                                    && job.raw_len <= (24 << 20))
                            {
                                if let Ok(nv) = lean.pack(full, bslice, strong, gate) {
                                    if nv.len() < best_bytes.len() {
                                        best_mode = 2;
                                        best_bytes = nv;
                                    }
                                }
                            }
                            blocks.push(EncodedBlock {
                                raw_len: blen,
                                mode: best_mode,
                                bytes: best_bytes,
                            });
                        }
                    }
                    *res_ref[ji].lock().unwrap() = Some(EncodedGroup {
                        lane_id: job.lane_id,
                        lane_off: job.lane_off,
                        raw_len: job.raw_len,
                        blocks,
                    });
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| "APEB2 pack worker panic")??;
        }
        Ok(())
    })?;
    let mut w: Vec<u8> = Vec::with_capacity(orig_len / 3);
    w.extend_from_slice(MAGIC);
    w.push(1u8);
    w.extend_from_slice(&(orig_len as u64).to_le_bytes());
    w.extend_from_slice(&orig_sha);
    let safe_name = orig_name.rsplit(['/', '\\']).next().unwrap_or("pe.bin");
    let nb = if safe_name.is_empty() || safe_name.len() > 250 {
        b"pe.bin".as_slice()
    } else {
        safe_name.as_bytes()
    };
    w.extend_from_slice(&(nb.len() as u16).to_le_bytes());
    w.extend_from_slice(nb);
    w.extend_from_slice(&(encoded.head.len() as u32).to_le_bytes());
    w.extend_from_slice(&encoded.head);
    for l in 0..NUM_LANES {
        w.extend_from_slice(&(encoded.lanes[l].len() as u64).to_le_bytes());
    }
    w.extend_from_slice(&(results.len() as u32).to_le_bytes());
    for r in results {
        let g = r.into_inner().unwrap().ok_or("missing group result")?;
        w.push(g.lane_id);
        w.extend_from_slice(&(g.lane_off as u64).to_le_bytes());
        w.extend_from_slice(&(g.raw_len as u32).to_le_bytes());
        w.extend_from_slice(&(g.blocks.len() as u16).to_le_bytes());
        for b in g.blocks {
            w.extend_from_slice(&(b.raw_len as u32).to_le_bytes());
            w.push(b.mode);
            w.extend_from_slice(&(b.bytes.len() as u32).to_le_bytes());
            w.extend_from_slice(&b.bytes);
        }
    }
    Ok(w)
}

enum ReadyBlk {
    Raw,
    Bytes(Vec<u8>),
    Prepared(match9::PreparedMatch),
}

fn decode_groups_parallel(
    groups: &[ParsedGroup<'_>],
    workers: usize,
    lean: &Codec,
) -> R<Vec<Vec<u8>>> {
    let mut flat: Vec<(usize, usize, usize)> = Vec::new();
    let mut group_offsets: Vec<usize> = Vec::with_capacity(groups.len());
    for (gi, g) in groups.iter().enumerate() {
        group_offsets.push(flat.len());
        for (bi, blk) in g.blocks.iter().enumerate() {
            flat.push((gi, bi, blk.raw_len));
        }
    }
    let total_blks = flat.len();
    let mut order: Vec<usize> = (0..total_blks).collect();
    order.sort_by(|&a, &b| flat[b].2.cmp(&flat[a].2));
    let next_idx = AtomicUsize::new(0);
    let ready: Vec<std::sync::Mutex<Option<ReadyBlk>>> = (0..total_blks)
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(total_blks.max(1));

    std::thread::scope(|sc| -> R<()> {
        let mut handles = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let groups_ref = groups;
            let flat_ref = &flat;
            let order_ref = &order;
            let next_ref = &next_idx;
            let ready_ref = &ready;
            handles.push(sc.spawn(move || -> R<()> {
                loop {
                    let oi = next_ref.fetch_add(1, Ordering::Relaxed);
                    if oi >= order_ref.len() {
                        break;
                    }
                    let fi = order_ref[oi];
                    let (gi, bi, _) = flat_ref[fi];
                    let g = &groups_ref[gi];
                    let blk = &g.blocks[bi];
                    let item = match blk.mode {
                        0 => {
                            if blk.comp.len() != blk.raw_len {
                                return Err("APEB2 raw block len".into());
                            }
                            ReadyBlk::Raw
                        }
                        1 => {
                            if g.blocks.len() == 1 {
                                let dec = match9::decode_fast_with(
                                    blk.comp,
                                    blk.raw_len,
                                    &[],
                                    |c, k| lean.decode(c, k),
                                )?;
                                ReadyBlk::Bytes(dec)
                            } else {
                                let pm = match9::prepare_with(blk.comp, blk.raw_len, |c, k| {
                                    lean.decode(c, k)
                                })?;
                                ReadyBlk::Prepared(pm)
                            }
                        }
                        2 => {
                            let dec = lean.decode(blk.comp, blk.raw_len)?;
                            ReadyBlk::Bytes(dec)
                        }
                        3 => {
                            let dec = crate::lzr::decode(blk.comp, blk.raw_len)?;
                            ReadyBlk::Bytes(dec)
                        }
                        4 => {
                            let dec = crate::cmx::decode(blk.comp, blk.raw_len)?;
                            ReadyBlk::Bytes(dec)
                        }
                        _ => return Err("APEB2 invalid mode".into()),
                    };
                    *ready_ref[fi].lock().unwrap() = Some(item);
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| "APEB2 decode worker panic")??;
        }
        Ok(())
    })?;

    let mut out_groups: Vec<Vec<u8>> = Vec::with_capacity(groups.len());
    let multi_ids: Vec<usize> = (0..groups.len())
        .filter(|&gi| groups[gi].blocks.len() > 1)
        .collect();
    let mut ready_taken: Vec<Option<ReadyBlk>> =
        ready.into_iter().map(|m| m.into_inner().unwrap()).collect();

    if multi_ids.len() >= 2 && workers > 1 {
        let results: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..groups.len())
            .map(|_| std::sync::Mutex::new(None))
            .collect();
        let mut group_items: Vec<Vec<ReadyBlk>> = Vec::with_capacity(groups.len());
        for (gi, g) in groups.iter().enumerate() {
            let base = group_offsets[gi];
            let mut v = Vec::with_capacity(g.blocks.len());
            for bi in 0..g.blocks.len() {
                v.push(ready_taken[base + bi].take().ok_or("APEB2 missing block")?);
            }
            group_items.push(v);
        }
        let next_g = AtomicUsize::new(0);
        let gt = workers.max(1).min(groups.len().max(1));
        let gitems_mut: Vec<std::sync::Mutex<Vec<ReadyBlk>>> =
            group_items.into_iter().map(std::sync::Mutex::new).collect();
        std::thread::scope(|sc| -> R<()> {
            let mut hs = Vec::with_capacity(gt);
            let gm_ref = &gitems_mut;
            let ng_ref = &next_g;
            let res_ref = &results;
            for _ in 0..gt {
                hs.push(sc.spawn(move || -> R<()> {
                    loop {
                        let gi = ng_ref.fetch_add(1, Ordering::Relaxed);
                        if gi >= groups.len() {
                            break;
                        }
                        let g = &groups[gi];
                        let items = std::mem::take(&mut *gm_ref[gi].lock().unwrap());
                        let gbuf = assemble_group(g, items)?;
                        *res_ref[gi].lock().unwrap() = Some(gbuf);
                    }
                    Ok(())
                }));
            }
            for h in hs {
                h.join().map_err(|_| "APEB2 replay panic")??;
            }
            Ok(())
        })?;
        for r in results {
            out_groups.push(r.into_inner().unwrap().ok_or("APEB2 missing group")?);
        }
    } else {
        for (gi, g) in groups.iter().enumerate() {
            let base = group_offsets[gi];
            let mut v = Vec::with_capacity(g.blocks.len());
            for bi in 0..g.blocks.len() {
                v.push(ready_taken[base + bi].take().ok_or("APEB2 missing block")?);
            }
            out_groups.push(assemble_group(g, v)?);
        }
    }
    Ok(out_groups)
}

fn assemble_group(g: &ParsedGroup<'_>, mut items: Vec<ReadyBlk>) -> R<Vec<u8>> {
    if g.blocks.len() == 1 {
        let gbuf = match items.pop().ok_or("APEB2 missing blk")? {
            ReadyBlk::Raw => g.blocks[0].comp.to_vec(),
            ReadyBlk::Bytes(b) => b,
            ReadyBlk::Prepared(pm) => match9::finish_prepared(pm, &[])?,
        };
        if gbuf.len() != g.raw_len {
            return Err("APEB2 decoded group len".into());
        }
        return Ok(gbuf);
    }
    let mut gbuf = Vec::with_capacity(g.raw_len);
    for (bi, item) in items.into_iter().enumerate() {
        match item {
            ReadyBlk::Raw => gbuf.extend_from_slice(g.blocks[bi].comp),
            ReadyBlk::Bytes(b) => gbuf.extend_from_slice(&b),
            ReadyBlk::Prepared(pm) => {
                let dec = match9::finish_prepared(pm, &gbuf)?;
                gbuf.extend_from_slice(&dec);
            }
        }
    }
    if gbuf.len() != g.raw_len {
        return Err("APEB2 decoded group len".into());
    }
    Ok(gbuf)
}

pub fn unpack_apeb2_to_bytes(
    arc: &[u8],
    expected_len: usize,
    workers: usize,
    lean: &Codec,
    verify_sha: bool,
) -> R<Vec<u8>> {
    if arc.len() < 8 + 1 + 8 + 64 + 2 || &arc[..8] != MAGIC {
        return Err("APEB2 bad magic".into());
    }
    if arc[8] != 1 {
        return Err("APEB2 unsupported version".into());
    }
    let mut p = 9usize;
    fn take<'a>(arc: &'a [u8], p: &mut usize, n: usize) -> R<&'a [u8]> {
        let end = p.checked_add(n).ok_or("APEB2 offset overflow")?;
        let s = arc.get(*p..end).ok_or("APEB2 truncated")?;
        *p = end;
        Ok(s)
    }
    let orig_len = u64::from_le_bytes(take(arc, &mut p, 8)?.try_into().unwrap()) as usize;
    if orig_len != expected_len {
        return Err("APEB2 expected len mismatch".into());
    }
    let mut orig_sha = [0u8; 64];
    orig_sha.copy_from_slice(take(arc, &mut p, 64)?);
    let name_len = u16::from_le_bytes(take(arc, &mut p, 2)?.try_into().unwrap()) as usize;
    if name_len == 0 || name_len > 260 {
        return Err("APEB2 invalid filename length".into());
    }
    let _name = std::str::from_utf8(take(arc, &mut p, name_len)?)
        .map_err(|_| "APEB2 invalid UTF-8 filename")?;
    let head_len = u32::from_le_bytes(take(arc, &mut p, 4)?.try_into().unwrap()) as usize;
    if head_len < 31 || head_len > 1 << 20 {
        return Err("APEB2 bad head len".into());
    }
    let head = take(arc, &mut p, head_len)?;
    let mut lane_lens = [0usize; NUM_LANES];
    for l in 0..NUM_LANES {
        lane_lens[l] = u64::from_le_bytes(take(arc, &mut p, 8)?.try_into().unwrap()) as usize;
        if lane_lens[l] > orig_len.saturating_add(16 << 20) {
            return Err("APEB2 lane length out of bounds".into());
        }
    }
    let ngroups = u32::from_le_bytes(take(arc, &mut p, 4)?.try_into().unwrap()) as usize;
    if ngroups == 0 || ngroups > 4096 {
        return Err("APEB2 bad group count".into());
    }
    let mut groups: Vec<ParsedGroup<'_>> = Vec::with_capacity(ngroups);
    let mut lane_cov: [Vec<(usize, usize)>; NUM_LANES] = std::array::from_fn(|_| Vec::new());
    for _ in 0..ngroups {
        let lane_id = take(arc, &mut p, 1)?[0] as usize;
        if lane_id >= NUM_LANES {
            return Err("APEB2 bad lane_id".into());
        }
        let lane_off = u64::from_le_bytes(take(arc, &mut p, 8)?.try_into().unwrap()) as usize;
        let raw_len = u32::from_le_bytes(take(arc, &mut p, 4)?.try_into().unwrap()) as usize;
        let nblocks = u16::from_le_bytes(take(arc, &mut p, 2)?.try_into().unwrap()) as usize;
        if nblocks == 0
            || lane_off
                .checked_add(raw_len)
                .map_or(true, |e| e > lane_lens[lane_id])
        {
            return Err("APEB2 group bounds".into());
        }
        let mut blocks = Vec::with_capacity(nblocks);
        let mut sum_b = 0usize;
        for _ in 0..nblocks {
            let blen = u32::from_le_bytes(take(arc, &mut p, 4)?.try_into().unwrap()) as usize;
            let mode = take(arc, &mut p, 1)?[0];
            let clen = u32::from_le_bytes(take(arc, &mut p, 4)?.try_into().unwrap()) as usize;
            if blen == 0 || mode > 4 {
                return Err("APEB2 block header".into());
            }
            let comp = take(arc, &mut p, clen)?;
            sum_b = sum_b.checked_add(blen).ok_or("APEB2 block sum ovf")?;
            blocks.push(ParsedBlock {
                raw_len: blen,
                mode,
                comp,
            });
        }
        if sum_b != raw_len {
            return Err("APEB2 group raw_len mismatch".into());
        }
        lane_cov[lane_id].push((lane_off, lane_off + raw_len));
        groups.push(ParsedGroup {
            lane_id,
            lane_off,
            raw_len,
            blocks,
        });
    }
    if p != arc.len() {
        return Err("APEB2 trailing bytes".into());
    }
    for l in 0..NUM_LANES {
        lane_cov[l].sort_unstable_by_key(|x| x.0);
        let mut cur = 0usize;
        for &(a, b) in &lane_cov[l] {
            if a != cur {
                return Err("APEB2 lane coverage gap/overlap".into());
            }
            cur = b;
        }
        if cur != lane_lens[l] {
            return Err("APEB2 lane coverage incomplete".into());
        }
    }
    let mut decoded_groups = decode_groups_parallel(&groups, workers, lean)?;
    let mut lanes: [Vec<u8>; NUM_LANES] = std::array::from_fn(|_| Vec::new());
    let mut group_counts = [0usize; NUM_LANES];
    for g in &groups {
        group_counts[g.lane_id] += 1;
    }
    for l in 0..NUM_LANES {
        if group_counts[l] > 1 {
            lanes[l] = vec![0u8; lane_lens[l]];
        }
    }
    for (gi, g) in groups.iter().enumerate() {
        let buf = std::mem::take(&mut decoded_groups[gi]);
        if group_counts[g.lane_id] == 1 {
            lanes[g.lane_id] = buf;
        } else {
            lanes[g.lane_id][g.lane_off..g.lane_off + g.raw_len].copy_from_slice(&buf);
        }
    }
    let out = decode_mem(head, &lanes)?;
    if out.len() != orig_len {
        return Err("APEB2 decoded length mismatch".into());
    }
    if verify_sha {
        let mut h = Sha::new()?;
        h.update(&out)?;
        if h.finish()?.as_bytes() != orig_sha {
            return Err("APEB2 SHA-256 mismatch".into());
        }
    }
    Ok(out)
}

pub fn pack_file(
    archive: &Path,
    src: &Path,
    workers: usize,
    lean: &Codec,
    full: &Codec,
    strong: bool,
    gate: Option<i32>,
    main_groups: usize,
    data_groups: usize,
    block_kib: usize,
    hc_main: usize,
    hc_side: usize,
) -> R<()> {
    let t0 = Instant::now();
    if archive.exists() {
        return Err("archive exists".into());
    }
    let raw = fs::read(src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let orig_len = raw.len();
    let orig_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("invalid source filename")?
        .to_string();

    // Compute SHA-256 of original input in parallel with PEB2 encode!
    let (orig_sha, encoded) = std::thread::scope(|sc| -> R<([u8; 64], Peb2Encoded)> {
        let sha_h = sc.spawn(|| -> R<[u8; 64]> {
            let mut h = Sha::new()?;
            h.update(&raw)?;
            let hex = h.finish()?;
            hex.as_bytes()
                .try_into()
                .map_err(|_| "sha hex len".to_string())
        });
        let enc = encode_mem(raw.clone())?;
        let sha = sha_h.join().map_err(|_| "sha thread panic")??;
        Ok((sha, enc))
    })?;
    drop(raw);
    let t_pre = t0.elapsed().as_secs_f64();

    let block_size = (block_kib * 1024).clamp(65536, match9::MAX_DATA);
    let force_both = std::env::var_os("ASYM_PEB2_BOTH").is_some();
    let use_dp = std::env::var_os("ASYM_PEB2_NODP").is_none();
    let mut jobs: Vec<GroupJob> = Vec::new();

    for lane_id in 0..NUM_LANES {
        let len = encoded.lanes[lane_id].len();
        if len == 0 {
            continue;
        }
        let main_is_bwt = lane_id == 0 && !is_lz_preferred_main(&encoded.lanes[0]);
        let requested_g = if main_is_bwt {
            // Equal <=16 MiB chunks so all BWT blocks run in parallel across cores with zero tail imbalance!
            let bwt_cap = block_size.min(16 << 20);
            len.div_ceil(bwt_cap).max(1)
        } else {
            match lane_id {
                0 => {
                    let div = if std::env::var_os("ASYM_PEB2_FAST_BWT").is_some() {
                        9 << 20
                    } else {
                        10 << 20
                    };
                    main_groups.max(1).min((len / div).max(1))
                }
                1 => {
                    let smart_dg = if (len >= (32 << 20)
                        && len <= encoded.lanes[0].len().saturating_mul(2))
                        || is_bwt_preferred_data(&encoded.lanes[1])
                    {
                        data_groups.max(2)
                    } else {
                        data_groups.max(1)
                    };
                    smart_dg.min((len / (16 << 20)).max(1))
                }
                _ => 1,
            }
        };
        let min_g = (len + MAX_GROUP_BYTES - 1) / MAX_GROUP_BYTES;
        let g = requested_g.max(min_g).min(len.div_ceil(256 * 1024).max(1));
        let fast_preset = std::env::var_os("ASYM_FAST_PRESET").is_some();
        let hc = match lane_id {
            0 => {
                if fast_preset {
                    hc_main.min(2)
                } else if use_dp {
                    hc_main.min(12)
                } else {
                    hc_main
                }
            }
            1 => {
                if fast_preset {
                    hc_main.min(2)
                } else if len >= (24 << 20) {
                    if std::env::var_os("ASYM_PEB2_FAST_BWT").is_some() {
                        hc_main.min(8)
                    } else {
                        hc_main.min(10)
                    }
                } else {
                    hc_main.min(12)
                }
            }
            _ => {
                if fast_preset {
                    hc_side.min(2)
                } else {
                    hc_side.min(12)
                }
            }
        };
        let lane_dp =
            use_dp && !(std::env::var_os("ASYM_PEB2_FAST_BWT").is_some() && len >= (12 << 20));
        let mut off = 0usize;
        for gi in 0..g {
            let rem = len - off;
            let left = g - gi;
            let chunk = if left == 1 {
                rem
            } else {
                (rem + left - 1) / left
            };
            let chunk_bwt =
                if lane_id == 0 && !main_is_bwt && !force_both && chunk <= (16 << 20) && g >= 2 {
                    !is_lz_preferred_main(&encoded.lanes[0][off..off + chunk])
                } else {
                    main_is_bwt && !force_both
                };
            jobs.push(GroupJob {
                lane_id: lane_id as u8,
                lane_off: off,
                raw_len: chunk,
                block_size,
                hc_depth: hc,
                use_dp: lane_dp,
                prefer_bwt: chunk_bwt,
                try_both: force_both,
            });
            off += chunk;
        }
    }

    // Schedule largest groups first for optimal multi-core load balance
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| jobs[b].raw_len.cmp(&jobs[a].raw_len));

    let next_idx = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<EncodedGroup>>> = (0..jobs.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let nthreads = workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|sc| -> R<()> {
        let mut handles = Vec::with_capacity(nthreads);
        for _ in 0..nthreads {
            let jobs_ref = &jobs;
            let order_ref = &order;
            let enc_ref = &encoded;
            let next_ref = &next_idx;
            let res_ref = &results;
            handles.push(sc.spawn(move || -> R<()> {
                loop {
                    let oi = next_ref.fetch_add(1, Ordering::Relaxed);
                    if oi >= order_ref.len() {
                        break;
                    }
                    let ji = order_ref[oi];
                    let job = &jobs_ref[ji];
                    let slice = &enc_ref.lanes[job.lane_id as usize]
                        [job.lane_off..job.lane_off + job.raw_len];
                    let mut blocks = Vec::new();
                    if job.prefer_bwt && slice.len() <= (16 << 20) {
                        let mut best_mode = 0u8;
                        let mut best_bytes = slice.to_vec();
                        let fast_bwt = std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();
                        let nv_res = if fast_bwt {
                            lean.pack_r12(slice)
                        } else {
                            lean.pack(full, slice, strong, gate)
                        };
                        if let Ok(nv) = nv_res {
                            if nv.len() < best_bytes.len() {
                                best_mode = 2;
                                best_bytes = nv;
                            }
                        }
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: best_mode,
                            bytes: best_bytes,
                        });
                    } else if job.lane_id == 1
                        && slice.len() >= (1 << 20)
                        && crate::faststore::is_incompressible_payload(slice, lean)
                    {
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: 0,
                            bytes: slice.to_vec(),
                        });
                    } else if std::env::var_os("ASYM_FAST_PRESET").is_none()
                        && slice.len() <= (16 << 20)
                    {
                        let is_max = strong || std::env::var_os("ASYM_T10_DP").is_some();
                        let lvl = if is_max { 2 } else { 1 };
                        let mut best_mode = 0u8;
                        let mut best_bytes = slice.to_vec();
                        if let Some(v) = crate::lzr::encode(slice, lvl) {
                            if v.len() < best_bytes.len() {
                                best_mode = 3;
                                best_bytes = v;
                            }
                        }
                        if is_max && slice.len() <= (8 << 20) {
                            if let Some(v) = crate::cmx::encode(slice, 2) {
                                if v.len() < best_bytes.len() {
                                    best_mode = 4;
                                    best_bytes = v;
                                }
                            }
                        }
                        blocks.push(EncodedBlock {
                            raw_len: slice.len(),
                            mode: best_mode,
                            bytes: best_bytes,
                        });
                    } else {
                        let chain = match9::encode_group_chain_dp(
                            slice,
                            job.block_size,
                            job.hc_depth,
                            135,
                            job.use_dp,
                            |b| lean.pack(full, b, strong, gate).ok(),
                        );
                        blocks.reserve(chain.len());
                        let mut boff = 0usize;
                        for (blen, lzm) in chain {
                            let bslice = &slice[boff..boff + blen];
                            boff += blen;
                            let mut best_mode = 0u8;
                            let mut best_bytes = bslice.to_vec();
                            if let Some(v) = lzm {
                                if v.len() < best_bytes.len() {
                                    best_mode = 1;
                                    best_bytes = v;
                                }
                            }
                            // Let native29 (ASB1 BWT) compete directly on side/small blocks (<=4 MiB) or when try_both
                            if (job.try_both && blen <= (16 << 20))
                                || (blen <= (16 << 20)
                                    && job.lane_id != 0
                                    && job.raw_len <= (24 << 20))
                            {
                                if let Ok(nv) = lean.pack(full, bslice, strong, gate) {
                                    if nv.len() < best_bytes.len() {
                                        best_mode = 2;
                                        best_bytes = nv;
                                    }
                                }
                            }
                            blocks.push(EncodedBlock {
                                raw_len: blen,
                                mode: best_mode,
                                bytes: best_bytes,
                            });
                        }
                    }
                    *res_ref[ji].lock().unwrap() = Some(EncodedGroup {
                        lane_id: job.lane_id,
                        lane_off: job.lane_off,
                        raw_len: job.raw_len,
                        blocks,
                    });
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| "APEB2 pack worker panic")??;
        }
        Ok(())
    })?;

    if let Some(parent) = archive.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(archive)
        .map_err(|e| e.to_string())?;
    let mut w = BufWriter::with_capacity(1 << 20, f);
    let write_res: R<()> = (|| {
        w.write_all(MAGIC).map_err(|e| e.to_string())?;
        w.write_all(&[1u8]).map_err(|e| e.to_string())?; // version 1
        w.write_all(&(orig_len as u64).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&orig_sha).map_err(|e| e.to_string())?;
        let nb = orig_name.as_bytes();
        if nb.len() > 65535 {
            return Err("filename too long".into());
        }
        w.write_all(&(nb.len() as u16).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(nb).map_err(|e| e.to_string())?;
        w.write_all(&(encoded.head.len() as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&encoded.head).map_err(|e| e.to_string())?;
        for l in 0..NUM_LANES {
            w.write_all(&(encoded.lanes[l].len() as u64).to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
        w.write_all(&(results.len() as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        for r in results {
            let g = r.into_inner().unwrap().ok_or("missing group result")?;
            w.write_all(&[g.lane_id]).map_err(|e| e.to_string())?;
            w.write_all(&(g.lane_off as u64).to_le_bytes())
                .map_err(|e| e.to_string())?;
            w.write_all(&(g.raw_len as u32).to_le_bytes())
                .map_err(|e| e.to_string())?;
            w.write_all(&(g.blocks.len() as u16).to_le_bytes())
                .map_err(|e| e.to_string())?;
            for b in g.blocks {
                w.write_all(&(b.raw_len as u32).to_le_bytes())
                    .map_err(|e| e.to_string())?;
                w.write_all(&[b.mode]).map_err(|e| e.to_string())?;
                w.write_all(&(b.bytes.len() as u32).to_le_bytes())
                    .map_err(|e| e.to_string())?;
                w.write_all(&b.bytes).map_err(|e| e.to_string())?;
            }
        }
        w.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    drop(w);
    if let Err(e) = write_res {
        let _ = fs::remove_file(archive);
        return Err(e);
    }
    let out_sz = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "APEB2 pack {} ({} B -> {} B) pre={:.3}s total={:.3}s groups={}/{} b={}K hc={}/{}",
            orig_name,
            orig_len,
            out_sz,
            t_pre,
            t0.elapsed().as_secs_f64(),
            main_groups,
            data_groups,
            block_kib,
            hc_main,
            hc_side
        );
    }
    Ok(())
}

struct ParsedBlock<'a> {
    raw_len: usize,
    mode: u8,
    comp: &'a [u8],
}

struct ParsedGroup<'a> {
    lane_id: usize,
    lane_off: usize,
    raw_len: usize,
    blocks: Vec<ParsedBlock<'a>>,
}

pub fn unpack_file(archive: &Path, dest: &Path, workers: usize, lean: &Codec) -> R<()> {
    let t0 = Instant::now();
    let arc = fs::read(archive).map_err(|e| format!("read {}: {e}", archive.display()))?;
    if arc.len() < 8 + 1 + 8 + 64 + 2 || &arc[..8] != MAGIC {
        return Err("APEB2 bad magic".into());
    }
    if arc[8] != 1 {
        return Err("APEB2 unsupported version".into());
    }
    let mut p = 9usize;
    fn take<'a>(arc: &'a [u8], p: &mut usize, n: usize) -> R<&'a [u8]> {
        let end = p.checked_add(n).ok_or("APEB2 offset overflow")?;
        let s = arc.get(*p..end).ok_or("APEB2 truncated")?;
        *p = end;
        Ok(s)
    }
    let orig_len = u64::from_le_bytes(take(&arc, &mut p, 8)?.try_into().unwrap()) as usize;
    let mut orig_sha = [0u8; 64];
    orig_sha.copy_from_slice(take(&arc, &mut p, 64)?);
    let name_len = u16::from_le_bytes(take(&arc, &mut p, 2)?.try_into().unwrap()) as usize;
    if name_len == 0 || name_len > 260 {
        return Err("APEB2 invalid filename length".into());
    }
    let name = std::str::from_utf8(take(&arc, &mut p, name_len)?)
        .map_err(|_| "APEB2 invalid UTF-8 filename")?;
    if name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
        || name.contains('\0')
    {
        return Err("APEB2 unsafe filename".into());
    }
    let head_len = u32::from_le_bytes(take(&arc, &mut p, 4)?.try_into().unwrap()) as usize;
    if head_len < 31 || head_len > 1 << 20 {
        return Err("APEB2 bad head len".into());
    }
    let head = take(&arc, &mut p, head_len)?;
    let mut lane_lens = [0usize; NUM_LANES];
    for l in 0..NUM_LANES {
        lane_lens[l] = u64::from_le_bytes(take(&arc, &mut p, 8)?.try_into().unwrap()) as usize;
        if lane_lens[l] > orig_len.saturating_add(16 << 20) {
            return Err("APEB2 lane length out of bounds".into());
        }
    }
    let ngroups = u32::from_le_bytes(take(&arc, &mut p, 4)?.try_into().unwrap()) as usize;
    if ngroups == 0 || ngroups > 4096 {
        return Err("APEB2 bad group count".into());
    }

    let mut groups: Vec<ParsedGroup<'_>> = Vec::with_capacity(ngroups);
    let mut lane_cov: [Vec<(usize, usize)>; NUM_LANES] = std::array::from_fn(|_| Vec::new());
    for _ in 0..ngroups {
        let lane_id = take(&arc, &mut p, 1)?[0] as usize;
        if lane_id >= NUM_LANES {
            return Err("APEB2 bad lane_id".into());
        }
        let lane_off = u64::from_le_bytes(take(&arc, &mut p, 8)?.try_into().unwrap()) as usize;
        let raw_len = u32::from_le_bytes(take(&arc, &mut p, 4)?.try_into().unwrap()) as usize;
        let nblocks = u16::from_le_bytes(take(&arc, &mut p, 2)?.try_into().unwrap()) as usize;
        if nblocks == 0
            || lane_off
                .checked_add(raw_len)
                .map_or(true, |e| e > lane_lens[lane_id])
        {
            return Err("APEB2 group bounds".into());
        }
        let mut blocks = Vec::with_capacity(nblocks);
        let mut sum_b = 0usize;
        for _ in 0..nblocks {
            let blen = u32::from_le_bytes(take(&arc, &mut p, 4)?.try_into().unwrap()) as usize;
            let mode = take(&arc, &mut p, 1)?[0];
            let clen = u32::from_le_bytes(take(&arc, &mut p, 4)?.try_into().unwrap()) as usize;
            if blen == 0 || mode > 4 {
                return Err("APEB2 block header".into());
            }
            let comp = take(&arc, &mut p, clen)?;
            sum_b = sum_b.checked_add(blen).ok_or("APEB2 block sum ovf")?;
            blocks.push(ParsedBlock {
                raw_len: blen,
                mode,
                comp,
            });
        }
        if sum_b != raw_len {
            return Err("APEB2 group raw_len mismatch".into());
        }
        lane_cov[lane_id].push((lane_off, lane_off + raw_len));
        groups.push(ParsedGroup {
            lane_id,
            lane_off,
            raw_len,
            blocks,
        });
    }
    if p != arc.len() {
        return Err("APEB2 trailing bytes".into());
    }
    // Verify exact contiguous coverage of every non-empty lane
    for l in 0..NUM_LANES {
        lane_cov[l].sort_unstable_by_key(|x| x.0);
        let mut cur = 0usize;
        for &(a, b) in &lane_cov[l] {
            if a != cur {
                return Err("APEB2 lane coverage gap/overlap".into());
            }
            cur = b;
        }
        if cur != lane_lens[l] {
            return Err("APEB2 lane coverage incomplete".into());
        }
    }

    // Decode all blocks in parallel across all groups (largest first!)
    let mut decoded_groups = decode_groups_parallel(&groups, workers, lean)?;
    let t_dec_lanes = t0.elapsed().as_secs_f64();

    // Assemble contiguous lane buffers (zero-copy move if lane has 1 group!)
    let mut lanes: [Vec<u8>; NUM_LANES] = std::array::from_fn(|_| Vec::new());
    let mut group_counts = [0usize; NUM_LANES];
    for g in &groups {
        group_counts[g.lane_id] += 1;
    }
    for l in 0..NUM_LANES {
        if group_counts[l] > 1 {
            lanes[l] = vec![0u8; lane_lens[l]];
        }
    }
    for (gi, g) in groups.iter().enumerate() {
        let buf = std::mem::take(&mut decoded_groups[gi]);
        if group_counts[g.lane_id] == 1 {
            lanes[g.lane_id] = buf;
        } else {
            lanes[g.lane_id][g.lane_off..g.lane_off + g.raw_len].copy_from_slice(&buf);
        }
    }

    let t_peb_s = Instant::now();
    let out = decode_mem(head, &lanes)?;
    drop(lanes);
    let t_peb = t_peb_s.elapsed().as_secs_f64();

    if out.len() != orig_len {
        return Err("APEB2 decoded length mismatch".into());
    }

    // Overlap BCrypt SHA-256 verification with final file write!
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let out_path = dest.join(name);
    let t_io_s = Instant::now();
    std::thread::scope(|sc| -> R<()> {
        let sha_h = sc.spawn(|| {
            let mut h = Sha::new()?;
            h.update(&out)?;
            h.finish()
        });
        let wres = fs::write(&out_path, &out).map_err(|e| e.to_string());
        let got_sha = sha_h.join().map_err(|_| "APEB2 sha panic")??;
        if let Err(e) = wres {
            let _ = fs::remove_file(&out_path);
            return Err(e);
        }
        if got_sha.as_bytes() != orig_sha {
            let _ = fs::remove_file(&out_path);
            return Err("APEB2 SHA-256 mismatch".into());
        }
        Ok(())
    })?;
    let t_io = t_io_s.elapsed().as_secs_f64();
    if std::env::var_os("ASYM_DETAIL_PROFILE").is_some() {
        eprintln!(
            "APEB2 unpack {} ({} B) lanes={:.3}s peb2={:.3}s io+sha={:.3}s total={:.3}s",
            name,
            orig_len,
            t_dec_lanes,
            t_peb,
            t_io,
            t0.elapsed().as_secs_f64()
        );
    }
    Ok(())
}
