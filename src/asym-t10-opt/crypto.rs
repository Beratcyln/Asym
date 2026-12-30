// Authenticated streaming AES-256-GCM + PBKDF2-HMAC-SHA256 encryption wrapper (ASYE1)
// Uses Windows CNG hardware-accelerated bcrypt.dll (AES-NI) with zero external dependencies.

use std::ffi::c_void;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

pub const MAGIC: &[u8; 8] = b"ASYE1\0\0\0";
const VERSION: u16 = 1;
const DEFAULT_ITERS: u32 = 200_000;
const MIN_ITERS: u32 = 10_000;
const MAX_ITERS: u32 = 5_000_000;
const CHUNK_SIZE: usize = 4 * 1024 * 1024; // 4 MiB streaming chunks
const TAG_LEN: usize = 16;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = 8 + 2 + 2 + 4 + SALT_LEN + NONCE_LEN; // 44 bytes

type Handle = *mut c_void;
type R<T> = Result<T, String>;

#[cfg(windows)]
#[repr(C)]
struct BcryptAuthModeInfo {
    cb_size: u32,
    dw_info_version: u32,
    pb_nonce: *mut u8,
    cb_nonce: u32,
    pb_auth_data: *mut u8,
    cb_auth_data: u32,
    pb_tag: *mut u8,
    cb_tag: u32,
    pb_mac_context: *mut u8,
    cb_mac_context: u32,
    cb_aad: u32,
    cb_data: u64,
    dw_flags: u32,
}

#[cfg(windows)]
#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(
        out: *mut Handle,
        alg: *const u16,
        imp: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(alg: Handle, flags: u32) -> i32;
    fn BCryptSetProperty(
        obj: Handle,
        prop: *const u16,
        input: *const u8,
        input_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptGenerateSymmetricKey(
        alg: Handle,
        key: *mut Handle,
        key_obj: *mut u8,
        key_obj_len: u32,
        secret: *const u8,
        secret_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptDestroyKey(key: Handle) -> i32;
    fn BCryptEncrypt(
        key: Handle,
        input: *const u8,
        input_len: u32,
        padding_info: *mut c_void,
        iv: *mut u8,
        iv_len: u32,
        output: *mut u8,
        output_len: u32,
        result_len: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptDecrypt(
        key: Handle,
        input: *const u8,
        input_len: u32,
        padding_info: *mut c_void,
        iv: *mut u8,
        iv_len: u32,
        output: *mut u8,
        output_len: u32,
        result_len: *mut u32,
        flags: u32,
    ) -> i32;
    fn BCryptDeriveKeyPBKDF2(
        alg: Handle,
        password: *const u8,
        password_len: u32,
        salt: *const u8,
        salt_len: u32,
        iterations: u64,
        derived: *mut u8,
        derived_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptGenRandom(alg: Handle, buf: *mut u8, len: u32, flags: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn zeroize(b: &mut [u8]) {
    for x in b.iter_mut() {
        unsafe { std::ptr::write_volatile(x, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

struct AlgGuard(Handle);
impl Drop for AlgGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.0.is_null() {
                BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

struct KeyGuard(Handle);
impl Drop for KeyGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.0.is_null() {
                BCryptDestroyKey(self.0);
            }
        }
    }
}

pub fn is_encrypted(path: &Path) -> R<bool> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut m = [0u8; 8];
    match f.read_exact(&mut m) {
        Ok(()) => Ok(&m == MAGIC),
        Err(_) => Ok(false),
    }
}

#[cfg(windows)]
fn gen_random(out: &mut [u8]) -> R<()> {
    let rc = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            out.as_mut_ptr(),
            out.len() as u32,
            0x0000_0002,
        )
    };
    if rc < 0 {
        return Err(format!("CSPRNG failed: {rc:#x}"));
    }
    Ok(())
}

#[cfg(windows)]
fn derive_key(password: &[u8], salt: &[u8; SALT_LEN], iters: u32) -> R<[u8; 32]> {
    let mut alg = std::ptr::null_mut();
    let name = wide("SHA256");
    // BCRYPT_ALG_HANDLE_HMAC_FLAG = 0x8
    let rc = unsafe { BCryptOpenAlgorithmProvider(&mut alg, name.as_ptr(), std::ptr::null(), 0x8) };
    if rc < 0 {
        return Err(format!("PBKDF2 open failed: {rc:#x}"));
    }
    let _g = AlgGuard(alg);
    let mut key = [0u8; 32];
    let rc = unsafe {
        BCryptDeriveKeyPBKDF2(
            alg,
            password.as_ptr(),
            password.len() as u32,
            salt.as_ptr(),
            salt.len() as u32,
            iters as u64,
            key.as_mut_ptr(),
            key.len() as u32,
            0,
        )
    };
    if rc < 0 {
        zeroize(&mut key);
        return Err(format!("PBKDF2 derive failed: {rc:#x}"));
    }
    Ok(key)
}

#[cfg(windows)]
fn open_aes_gcm(key_bytes: &[u8; 32]) -> R<(AlgGuard, KeyGuard)> {
    let mut alg = std::ptr::null_mut();
    let aes = wide("AES");
    let rc = unsafe { BCryptOpenAlgorithmProvider(&mut alg, aes.as_ptr(), std::ptr::null(), 0) };
    if rc < 0 {
        return Err(format!("AES open failed: {rc:#x}"));
    }
    let ag = AlgGuard(alg);
    let prop = wide("ChainingMode");
    let mode = wide("ChainingModeGCM");
    let rc = unsafe {
        BCryptSetProperty(
            alg,
            prop.as_ptr(),
            mode.as_ptr() as *const u8,
            (mode.len() * 2) as u32,
            0,
        )
    };
    if rc < 0 {
        return Err(format!("AES GCM mode failed: {rc:#x}"));
    }
    let mut key = std::ptr::null_mut();
    let rc = unsafe {
        BCryptGenerateSymmetricKey(
            alg,
            &mut key,
            std::ptr::null_mut(),
            0,
            key_bytes.as_ptr(),
            key_bytes.len() as u32,
            0,
        )
    };
    if rc < 0 {
        return Err(format!("AES key failed: {rc:#x}"));
    }
    Ok((ag, KeyGuard(key)))
}

fn chunk_nonce(base: &[u8; NONCE_LEN], idx: u64) -> [u8; NONCE_LEN] {
    let mut n = *base;
    let ib = idx.to_le_bytes();
    for i in 0..8 {
        n[4 + i] ^= ib[i];
    }
    n
}

fn chunk_aad(version: u16, flags: u16, idx: u64, plain_len: u32, is_final: u8) -> [u8; 25] {
    let mut aad = [0u8; 25];
    aad[0..8].copy_from_slice(MAGIC);
    aad[8..10].copy_from_slice(&version.to_le_bytes());
    aad[10..12].copy_from_slice(&flags.to_le_bytes());
    aad[12..20].copy_from_slice(&idx.to_le_bytes());
    aad[20..24].copy_from_slice(&plain_len.to_le_bytes());
    aad[24] = is_final;
    aad
}

#[cfg(windows)]
pub fn encrypt_file(src: &Path, dst: &Path, password: &str) -> R<()> {
    if password.is_empty() {
        return Err("empty password".into());
    }
    let mut salt = [0u8; SALT_LEN];
    let mut base_nonce = [0u8; NONCE_LEN];
    gen_random(&mut salt)?;
    gen_random(&mut base_nonce)?;
    let mut key = derive_key(password.as_bytes(), &salt, DEFAULT_ITERS)?;
    let (_ag, kg) = open_aes_gcm(&key)?;
    zeroize(&mut key);

    let mut r = BufReader::new(File::open(src).map_err(|e| e.to_string())?);
    let mut w = BufWriter::new(File::create(dst).map_err(|e| e.to_string())?);
    let flags: u16 = 0;

    // Write 44-byte ASYE1 header
    let mut hdr = [0u8; HEADER_LEN];
    hdr[0..8].copy_from_slice(MAGIC);
    hdr[8..10].copy_from_slice(&VERSION.to_le_bytes());
    hdr[10..12].copy_from_slice(&flags.to_le_bytes());
    hdr[12..16].copy_from_slice(&DEFAULT_ITERS.to_le_bytes());
    hdr[16..32].copy_from_slice(&salt);
    hdr[32..44].copy_from_slice(&base_nonce);
    w.write_all(&hdr).map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut out = vec![0u8; CHUNK_SIZE];
    let mut idx = 0u64;
    let mut carry: Option<u8> = None;

    loop {
        let mut got = 0usize;
        if let Some(c0) = carry.take() {
            buf[0] = c0;
            got = 1;
        }
        while got < CHUNK_SIZE {
            let n = r.read(&mut buf[got..]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            got += n;
        }
        let mut peek = [0u8; 1];
        let has_more = if got == CHUNK_SIZE {
            r.read(&mut peek).map_err(|e| e.to_string())? == 1
        } else {
            false
        };
        if has_more {
            carry = Some(peek[0]);
        }
        let is_final = if has_more { 0u8 } else { 1u8 };

        let mut nonce = chunk_nonce(&base_nonce, idx);
        let mut aad = chunk_aad(VERSION, flags, idx, got as u32, is_final);
        let mut tag = [0u8; TAG_LEN];
        let mut auth = BcryptAuthModeInfo {
            cb_size: std::mem::size_of::<BcryptAuthModeInfo>() as u32,
            dw_info_version: 1,
            pb_nonce: nonce.as_mut_ptr(),
            cb_nonce: NONCE_LEN as u32,
            pb_auth_data: aad.as_mut_ptr(),
            cb_auth_data: aad.len() as u32,
            pb_tag: tag.as_mut_ptr(),
            cb_tag: TAG_LEN as u32,
            pb_mac_context: std::ptr::null_mut(),
            cb_mac_context: 0,
            cb_aad: 0,
            cb_data: 0,
            dw_flags: 0,
        };
        let mut written = 0u32;
        let rc = unsafe {
            BCryptEncrypt(
                kg.0,
                buf.as_ptr(),
                got as u32,
                (&mut auth as *mut BcryptAuthModeInfo).cast(),
                std::ptr::null_mut(),
                0,
                out.as_mut_ptr(),
                got as u32,
                &mut written,
                0,
            )
        };
        if rc < 0 || written as usize != got {
            return Err(format!("AES-GCM encrypt failed: {rc:#x}"));
        }
        w.write_all(&(got as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&[is_final]).map_err(|e| e.to_string())?;
        w.write_all(&out[..got]).map_err(|e| e.to_string())?;
        w.write_all(&tag).map_err(|e| e.to_string())?;
        idx += 1;

        if !has_more {
            break;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(windows)]
pub fn decrypt_file(src: &Path, dst: &Path, password: &str) -> R<()> {
    if password.is_empty() {
        return Err("ENCRYPTED_ARCHIVE: password required".into());
    }
    let mut r = BufReader::new(File::open(src).map_err(|e| e.to_string())?);
    let mut hdr = [0u8; HEADER_LEN];
    r.read_exact(&mut hdr)
        .map_err(|_| "truncated encrypted archive header")?;
    if &hdr[0..8] != MAGIC {
        return Err("not an ASYE1 encrypted archive".into());
    }
    let version = u16::from_le_bytes([hdr[8], hdr[9]]);
    let flags = u16::from_le_bytes([hdr[10], hdr[11]]);
    let iters = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
    if version != VERSION || flags != 0 || !(MIN_ITERS..=MAX_ITERS).contains(&iters) {
        return Err("unsupported encrypted archive parameters".into());
    }
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&hdr[16..32]);
    let mut base_nonce = [0u8; NONCE_LEN];
    base_nonce.copy_from_slice(&hdr[32..44]);

    let mut key = derive_key(password.as_bytes(), &salt, iters)?;
    let (_ag, kg) = open_aes_gcm(&key)?;
    zeroize(&mut key);

    let mut w = BufWriter::new(File::create(dst).map_err(|e| e.to_string())?);
    let mut cbuf = Vec::new();
    let mut pbuf = Vec::new();
    let mut idx = 0u64;

    loop {
        let mut chdr = [0u8; 5];
        r.read_exact(&mut chdr)
            .map_err(|_| "truncated encrypted chunk")?;
        let plen = u32::from_le_bytes([chdr[0], chdr[1], chdr[2], chdr[3]]) as usize;
        let is_final = chdr[4];
        if plen > CHUNK_SIZE || is_final > 1 {
            return Err("corrupted encrypted chunk header".into());
        }
        cbuf.resize(plen, 0);
        pbuf.resize(plen, 0);
        if plen > 0 {
            r.read_exact(&mut cbuf)
                .map_err(|_| "truncated encrypted payload")?;
        }
        let mut tag = [0u8; TAG_LEN];
        r.read_exact(&mut tag)
            .map_err(|_| "truncated encrypted auth tag")?;

        let mut nonce = chunk_nonce(&base_nonce, idx);
        let mut aad = chunk_aad(version, flags, idx, plen as u32, is_final);
        let mut auth = BcryptAuthModeInfo {
            cb_size: std::mem::size_of::<BcryptAuthModeInfo>() as u32,
            dw_info_version: 1,
            pb_nonce: nonce.as_mut_ptr(),
            cb_nonce: NONCE_LEN as u32,
            pb_auth_data: aad.as_mut_ptr(),
            cb_auth_data: aad.len() as u32,
            pb_tag: tag.as_mut_ptr(),
            cb_tag: TAG_LEN as u32,
            pb_mac_context: std::ptr::null_mut(),
            cb_mac_context: 0,
            cb_aad: 0,
            cb_data: 0,
            dw_flags: 0,
        };
        let mut written = 0u32;
        let rc = unsafe {
            BCryptDecrypt(
                kg.0,
                cbuf.as_ptr(),
                plen as u32,
                (&mut auth as *mut BcryptAuthModeInfo).cast(),
                std::ptr::null_mut(),
                0,
                pbuf.as_mut_ptr(),
                plen as u32,
                &mut written,
                0,
            )
        };
        if rc < 0 || written as usize != plen {
            return Err("WRONG_PASSWORD: wrong password or corrupted encrypted archive".into());
        }
        if plen > 0 {
            w.write_all(&pbuf).map_err(|e| e.to_string())?;
        }
        idx += 1;
        if is_final == 1 {
            let mut extra = [0u8; 1];
            if r.read(&mut extra).map_err(|e| e.to_string())? != 0 {
                return Err("trailing bytes after encrypted archive".into());
            }
            break;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

// ==================== PORTABLE PURE-RUST AES-256-GCM + PBKDF2-HMAC-SHA256 ====================
// Matches Windows CNG ASYE1 wire format bit-for-bit for 100% Windows <-> Linux/ARM64 interop.
#[cfg(any(not(windows), test))]
mod portable {
    use super::*;

    const SHA_K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    struct Sha256 {
        h: [u32; 8],
        buf: [u8; 64],
        len: usize,
        total: u64,
    }
    impl Sha256 {
        fn new() -> Self {
            Self {
                h: [
                    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                    0x1f83d9ab, 0x5be0cd19,
                ],
                buf: [0; 64],
                len: 0,
                total: 0,
            }
        }
        #[inline]
        fn compress(h: &mut [u32; 8], blk: &[u8; 64]) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    blk[i * 4],
                    blk[i * 4 + 1],
                    blk[i * 4 + 2],
                    blk[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let t1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(SHA_K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = b;
                b = a;
                a = t1.wrapping_add(t2);
            }
            for (dst, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
                *dst = dst.wrapping_add(v);
            }
        }
        fn update(&mut self, mut d: &[u8]) {
            self.total = self.total.wrapping_add(d.len() as u64);
            if self.len > 0 {
                let take = (64 - self.len).min(d.len());
                self.buf[self.len..self.len + take].copy_from_slice(&d[..take]);
                self.len += take;
                d = &d[take..];
                if self.len == 64 {
                    let b = self.buf;
                    Self::compress(&mut self.h, &b);
                    self.len = 0;
                }
            }
            while d.len() >= 64 {
                let b: [u8; 64] = d[..64].try_into().unwrap();
                Self::compress(&mut self.h, &b);
                d = &d[64..];
            }
            if !d.is_empty() {
                self.buf[..d.len()].copy_from_slice(d);
                self.len = d.len();
            }
        }
        fn finish(mut self) -> [u8; 32] {
            let bits = self.total.wrapping_mul(8);
            self.buf[self.len] = 0x80;
            self.len += 1;
            if self.len > 56 {
                self.buf[self.len..64].fill(0);
                let b = self.buf;
                Self::compress(&mut self.h, &b);
                self.len = 0;
            }
            self.buf[self.len..56].fill(0);
            self.buf[56..64].copy_from_slice(&bits.to_be_bytes());
            let b = self.buf;
            Self::compress(&mut self.h, &b);
            let mut out = [0u8; 32];
            for i in 0..8 {
                out[i * 4..i * 4 + 4].copy_from_slice(&self.h[i].to_be_bytes());
            }
            out
        }
        fn digest(d: &[u8]) -> [u8; 32] {
            let mut s = Self::new();
            s.update(d);
            s.finish()
        }
    }

    pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iters: u32) -> [u8; 32] {
        let mut kblk = [0u8; 64];
        if password.len() > 64 {
            kblk[..32].copy_from_slice(&Sha256::digest(password));
        } else {
            kblk[..password.len()].copy_from_slice(password);
        }
        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for i in 0..64 {
            ipad[i] ^= kblk[i];
            opad[i] ^= kblk[i];
        }
        let mut base_in = Sha256::new();
        base_in.update(&ipad);
        let mut base_out = Sha256::new();
        base_out.update(&opad);

        let hmac_fast = |msg: &[u8]| -> [u8; 32] {
            let mut inner = Sha256 {
                h: base_in.h,
                buf: base_in.buf,
                len: base_in.len,
                total: base_in.total,
            };
            inner.update(msg);
            let d = inner.finish();
            let mut outer = Sha256 {
                h: base_out.h,
                buf: base_out.buf,
                len: base_out.len,
                total: base_out.total,
            };
            outer.update(&d);
            outer.finish()
        };

        let mut init = Vec::with_capacity(salt.len() + 4);
        init.extend_from_slice(salt);
        init.extend_from_slice(&1u32.to_be_bytes());
        let mut u = hmac_fast(&init);
        let mut out = u;
        for _ in 1..iters {
            u = hmac_fast(&u);
            for j in 0..32 {
                out[j] ^= u[j];
            }
        }
        zeroize(&mut kblk);
        out
    }

    const SBOX: [u8; 256] = [
        0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab,
        0x76, 0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4,
        0x72, 0xc0, 0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71,
        0xd8, 0x31, 0x15, 0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2,
        0xeb, 0x27, 0xb2, 0x75, 0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6,
        0xb3, 0x29, 0xe3, 0x2f, 0x84, 0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb,
        0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf, 0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45,
        0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8, 0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5,
        0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2, 0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44,
        0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73, 0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a,
        0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb, 0xe0, 0x32, 0x3a, 0x0a, 0x49,
        0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79, 0xe7, 0xc8, 0x37, 0x6d,
        0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08, 0xba, 0x78, 0x25,
        0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a, 0x70, 0x3e,
        0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e, 0xe1,
        0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
        0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb,
        0x16,
    ];
    const RCON: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

    #[inline]
    fn xtime(a: u8) -> u8 {
        (a << 1) ^ (if (a & 0x80) != 0 { 0x1b } else { 0 })
    }

    pub struct Aes256 {
        rk: [[u8; 16]; 15],
    }
    impl Drop for Aes256 {
        fn drop(&mut self) {
            for r in &mut self.rk {
                zeroize(r);
            }
        }
    }
    impl Aes256 {
        pub fn new(key: &[u8; 32]) -> Self {
            let mut w = [[0u8; 4]; 60];
            for i in 0..8 {
                w[i].copy_from_slice(&key[i * 4..i * 4 + 4]);
            }
            for i in 8..60 {
                let mut t = w[i - 1];
                if i % 8 == 0 {
                    t = [
                        SBOX[t[1] as usize] ^ RCON[i / 8 - 1],
                        SBOX[t[2] as usize],
                        SBOX[t[3] as usize],
                        SBOX[t[0] as usize],
                    ];
                } else if i % 8 == 4 {
                    t = [
                        SBOX[t[0] as usize],
                        SBOX[t[1] as usize],
                        SBOX[t[2] as usize],
                        SBOX[t[3] as usize],
                    ];
                }
                for j in 0..4 {
                    w[i][j] = w[i - 8][j] ^ t[j];
                }
            }
            let mut rk = [[0u8; 16]; 15];
            for r in 0..15 {
                for c in 0..4 {
                    rk[r][c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
                }
            }
            Self { rk }
        }
        #[inline]
        pub fn encrypt_block(&self, blk: &[u8; 16]) -> [u8; 16] {
            let mut s = *blk;
            for i in 0..16 {
                s[i] ^= self.rk[0][i];
            }
            for r in 1..14 {
                for x in &mut s {
                    *x = SBOX[*x as usize];
                }
                let t = s;
                s[1] = t[5];
                s[5] = t[9];
                s[9] = t[13];
                s[13] = t[1];
                s[2] = t[10];
                s[6] = t[14];
                s[10] = t[2];
                s[14] = t[6];
                s[3] = t[15];
                s[7] = t[3];
                s[11] = t[7];
                s[15] = t[11];
                for c in 0..4 {
                    let i = c * 4;
                    let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
                    let xr = a0 ^ a1 ^ a2 ^ a3;
                    s[i] = a0 ^ xr ^ xtime(a0 ^ a1) ^ self.rk[r][i];
                    s[i + 1] = a1 ^ xr ^ xtime(a1 ^ a2) ^ self.rk[r][i + 1];
                    s[i + 2] = a2 ^ xr ^ xtime(a2 ^ a3) ^ self.rk[r][i + 2];
                    s[i + 3] = a3 ^ xr ^ xtime(a3 ^ a0) ^ self.rk[r][i + 3];
                }
            }
            for x in &mut s {
                *x = SBOX[*x as usize];
            }
            let t = s;
            s[1] = t[5];
            s[5] = t[9];
            s[9] = t[13];
            s[13] = t[1];
            s[2] = t[10];
            s[6] = t[14];
            s[10] = t[2];
            s[14] = t[6];
            s[3] = t[15];
            s[7] = t[3];
            s[11] = t[7];
            s[15] = t[11];
            for i in 0..16 {
                s[i] ^= self.rk[14][i];
            }
            s
        }
    }

    #[inline]
    fn ghash_mul(x: u128, h: u128) -> u128 {
        let mut z = 0u128;
        let mut v = h;
        for i in 0..128 {
            if (x >> (127 - i)) & 1 != 0 {
                z ^= v;
            }
            let lsb = v & 1;
            v >>= 1;
            if lsb != 0 {
                v ^= 0xe100_0000_0000_0000_0000_0000_0000_0000u128;
            }
        }
        z
    }

    fn ghash(h: u128, aad: &[u8], ct: &[u8]) -> [u8; 16] {
        let mut y = 0u128;
        let mut feed = |data: &[u8]| {
            let mut chunks = data.chunks_exact(16);
            for ch in &mut chunks {
                let mut b = [0u8; 16];
                b.copy_from_slice(ch);
                y = ghash_mul(y ^ u128::from_be_bytes(b), h);
            }
            let rem = chunks.remainder();
            if !rem.is_empty() {
                let mut b = [0u8; 16];
                b[..rem.len()].copy_from_slice(rem);
                y = ghash_mul(y ^ u128::from_be_bytes(b), h);
            }
        };
        feed(aad);
        feed(ct);
        let mut lb = [0u8; 16];
        lb[0..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
        lb[8..16].copy_from_slice(&((ct.len() as u64) * 8).to_be_bytes());
        y = ghash_mul(y ^ u128::from_be_bytes(lb), h);
        y.to_be_bytes()
    }

    pub fn aes_gcm_crypt(
        aes: &Aes256,
        nonce: &[u8; 12],
        aad: &[u8],
        inp: &[u8],
        out: &mut [u8],
        encrypt: bool,
    ) -> [u8; 16] {
        let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
        let mut j0 = [0u8; 16];
        j0[..12].copy_from_slice(nonce);
        j0[15] = 1;
        let s0 = aes.encrypt_block(&j0);
        let mut ctr = 2u32;
        let mut pos = 0usize;
        while pos < inp.len() {
            let mut cb = j0;
            cb[12..16].copy_from_slice(&ctr.to_be_bytes());
            ctr = ctr.wrapping_add(1);
            let ks = aes.encrypt_block(&cb);
            let take = (inp.len() - pos).min(16);
            for i in 0..take {
                out[pos + i] = inp[pos + i] ^ ks[i];
            }
            pos += take;
        }
        let ct_ref = if encrypt { &out[..inp.len()] } else { inp };
        let mut tag = ghash(h, aad, ct_ref);
        for i in 0..16 {
            tag[i] ^= s0[i];
        }
        tag
    }

    #[cfg(not(windows))]
    pub fn gen_random_unix(out: &mut [u8]) -> R<()> {
        let mut f = File::open("/dev/urandom").map_err(|e| format!("urandom failed: {e}"))?;
        f.read_exact(out)
            .map_err(|e| format!("urandom read failed: {e}"))
    }
}

#[cfg(not(windows))]
pub fn encrypt_file(src: &Path, dst: &Path, password: &str) -> R<()> {
    if password.is_empty() {
        return Err("empty password".into());
    }
    let mut salt = [0u8; SALT_LEN];
    let mut base_nonce = [0u8; NONCE_LEN];
    portable::gen_random_unix(&mut salt)?;
    portable::gen_random_unix(&mut base_nonce)?;
    let mut key = portable::pbkdf2_hmac_sha256(password.as_bytes(), &salt, DEFAULT_ITERS);
    let aes = portable::Aes256::new(&key);
    zeroize(&mut key);

    let mut r = BufReader::new(File::open(src).map_err(|e| e.to_string())?);
    let mut w = BufWriter::new(File::create(dst).map_err(|e| e.to_string())?);
    let flags: u16 = 0;

    let mut hdr = [0u8; HEADER_LEN];
    hdr[0..8].copy_from_slice(MAGIC);
    hdr[8..10].copy_from_slice(&VERSION.to_le_bytes());
    hdr[10..12].copy_from_slice(&flags.to_le_bytes());
    hdr[12..16].copy_from_slice(&DEFAULT_ITERS.to_le_bytes());
    hdr[16..32].copy_from_slice(&salt);
    hdr[32..44].copy_from_slice(&base_nonce);
    w.write_all(&hdr).map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut out = vec![0u8; CHUNK_SIZE];
    let mut idx = 0u64;
    let mut carry: Option<u8> = None;

    loop {
        let mut got = 0usize;
        if let Some(c0) = carry.take() {
            buf[0] = c0;
            got = 1;
        }
        while got < CHUNK_SIZE {
            let n = r.read(&mut buf[got..]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            got += n;
        }
        let mut peek = [0u8; 1];
        let has_more = if got == CHUNK_SIZE {
            r.read(&mut peek).map_err(|e| e.to_string())? == 1
        } else {
            false
        };
        if has_more {
            carry = Some(peek[0]);
        }
        let is_final = if has_more { 0u8 } else { 1u8 };

        let nonce = chunk_nonce(&base_nonce, idx);
        let aad = chunk_aad(VERSION, flags, idx, got as u32, is_final);
        let tag = portable::aes_gcm_crypt(&aes, &nonce, &aad, &buf[..got], &mut out[..got], true);
        w.write_all(&(got as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&[is_final]).map_err(|e| e.to_string())?;
        w.write_all(&out[..got]).map_err(|e| e.to_string())?;
        w.write_all(&tag).map_err(|e| e.to_string())?;
        idx += 1;
        if !has_more {
            break;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(not(windows))]
pub fn decrypt_file(src: &Path, dst: &Path, password: &str) -> R<()> {
    if password.is_empty() {
        return Err("ENCRYPTED_ARCHIVE: password required".into());
    }
    let mut r = BufReader::new(File::open(src).map_err(|e| e.to_string())?);
    let mut hdr = [0u8; HEADER_LEN];
    r.read_exact(&mut hdr)
        .map_err(|_| "truncated encrypted archive header")?;
    if &hdr[0..8] != MAGIC {
        return Err("not an ASYE1 encrypted archive".into());
    }
    let version = u16::from_le_bytes([hdr[8], hdr[9]]);
    let flags = u16::from_le_bytes([hdr[10], hdr[11]]);
    let iters = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
    if version != VERSION || flags != 0 || !(MIN_ITERS..=MAX_ITERS).contains(&iters) {
        return Err("unsupported encrypted archive parameters".into());
    }
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&hdr[16..32]);
    let mut base_nonce = [0u8; NONCE_LEN];
    base_nonce.copy_from_slice(&hdr[32..44]);

    let mut key = portable::pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
    let aes = portable::Aes256::new(&key);
    zeroize(&mut key);

    let mut w = BufWriter::new(File::create(dst).map_err(|e| e.to_string())?);
    let mut cbuf = Vec::new();
    let mut pbuf = Vec::new();
    let mut idx = 0u64;

    loop {
        let mut chdr = [0u8; 5];
        r.read_exact(&mut chdr)
            .map_err(|_| "truncated encrypted chunk")?;
        let plen = u32::from_le_bytes([chdr[0], chdr[1], chdr[2], chdr[3]]) as usize;
        let is_final = chdr[4];
        if plen > CHUNK_SIZE || is_final > 1 {
            return Err("corrupted encrypted chunk header".into());
        }
        cbuf.resize(plen, 0);
        pbuf.resize(plen, 0);
        if plen > 0 {
            r.read_exact(&mut cbuf)
                .map_err(|_| "truncated encrypted payload")?;
        }
        let mut tag = [0u8; TAG_LEN];
        r.read_exact(&mut tag)
            .map_err(|_| "truncated encrypted auth tag")?;

        let nonce = chunk_nonce(&base_nonce, idx);
        let aad = chunk_aad(version, flags, idx, plen as u32, is_final);
        let calc = portable::aes_gcm_crypt(&aes, &nonce, &aad, &cbuf, &mut pbuf, false);
        let mut diff = 0u8;
        for i in 0..TAG_LEN {
            diff |= calc[i] ^ tag[i];
        }
        if diff != 0 {
            return Err("WRONG_PASSWORD: wrong password or corrupted encrypted archive".into());
        }
        if plen > 0 {
            w.write_all(&pbuf).map_err(|e| e.to_string())?;
        }
        idx += 1;
        if is_final == 1 {
            let mut extra = [0u8; 1];
            if r.read(&mut extra).map_err(|e| e.to_string())? != 0 {
                return Err("trailing bytes after encrypted archive".into());
            }
            break;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(all(test, windows))]
mod interop_tests {
    use super::*;
    #[test]
    fn windows_cng_matches_portable_aes_gcm_and_pbkdf2() {
        let salt = [0x11u8; SALT_LEN];
        let k_win = derive_key(b"Asym-Interop-2026!", &salt, 10_000).unwrap();
        let k_port = portable::pbkdf2_hmac_sha256(b"Asym-Interop-2026!", &salt, 10_000);
        assert_eq!(k_win, k_port, "PBKDF2-HMAC-SHA256 mismatch!");

        let plain =
            b"Cross-platform Windows <-> Linux/ARM64 ASYE1 AES-256-GCM test payload 1234567890!";
        let nonce = [0x42u8; 12];
        let aad = chunk_aad(1, 0, 0, plain.len() as u32, 1);
        let aes = portable::Aes256::new(&k_port);
        let mut ct_port = vec![0u8; plain.len()];
        let tag_port = portable::aes_gcm_crypt(&aes, &nonce, &aad, plain, &mut ct_port, true);

        let (_ag, kg) = open_aes_gcm(&k_win).unwrap();
        let mut n2 = nonce;
        let mut a2 = aad;
        let mut t2 = tag_port;
        let mut dec_win = vec![0u8; plain.len()];
        let mut auth = BcryptAuthModeInfo {
            cb_size: std::mem::size_of::<BcryptAuthModeInfo>() as u32,
            dw_info_version: 1,
            pb_nonce: n2.as_mut_ptr(),
            cb_nonce: 12,
            pb_auth_data: a2.as_mut_ptr(),
            cb_auth_data: a2.len() as u32,
            pb_tag: t2.as_mut_ptr(),
            cb_tag: 16,
            pb_mac_context: std::ptr::null_mut(),
            cb_mac_context: 0,
            cb_aad: 0,
            cb_data: 0,
            dw_flags: 0,
        };
        let mut written = 0u32;
        let rc = unsafe {
            BCryptDecrypt(
                kg.0,
                ct_port.as_ptr(),
                ct_port.len() as u32,
                (&mut auth as *mut BcryptAuthModeInfo).cast(),
                std::ptr::null_mut(),
                0,
                dec_win.as_mut_ptr(),
                dec_win.len() as u32,
                &mut written,
                0,
            )
        };
        assert!(
            rc >= 0 && written as usize == plain.len(),
            "Windows CNG failed to decrypt portable AES-GCM!"
        );
        assert_eq!(&dec_win[..], &plain[..]);
    }
}
