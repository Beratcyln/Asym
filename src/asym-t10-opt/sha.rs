#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptOpenAlgorithmProvider(
            out: *mut Handle,
            alg: *const u16,
            implementation: *const u16,
            flags: u32,
        ) -> i32;
        fn BCryptCloseAlgorithmProvider(alg: Handle, flags: u32) -> i32;
        fn BCryptCreateHash(
            alg: Handle,
            out: *mut Handle,
            object: *mut u8,
            object_len: u32,
            secret: *const u8,
            secret_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptHashData(hash: Handle, input: *const u8, len: u32, flags: u32) -> i32;
        fn BCryptFinishHash(hash: Handle, out: *mut u8, len: u32, flags: u32) -> i32;
        fn BCryptDestroyHash(hash: Handle) -> i32;
    }
    struct Provider(Handle);
    impl Drop for Provider {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
    }
    thread_local! {
        static PROVIDER: Result<Provider, String> = {
            let name: [u16; 7] = [83, 72, 65, 50, 53, 54, 0];
            let mut alg = std::ptr::null_mut();
            let ret = unsafe { BCryptOpenAlgorithmProvider(&mut alg, name.as_ptr(), std::ptr::null(), 0) };
            if ret < 0 { Err(format!("SHA-256 BCrypt status {ret:#x}")) } else { Ok(Provider(alg)) }
        };
    }
    pub struct Sha {
        hash: Handle,
    }
    impl Drop for Sha {
        fn drop(&mut self) {
            unsafe {
                if !self.hash.is_null() {
                    BCryptDestroyHash(self.hash);
                }
            }
        }
    }
    fn status(code: i32) -> Result<(), String> {
        if code < 0 {
            Err(format!("SHA-256 BCrypt status {code:#x}"))
        } else {
            Ok(())
        }
    }
    impl Sha {
        pub fn new() -> Result<Self, String> {
            PROVIDER.with(|p| {
                let alg = p.as_ref().map_err(|e| e.clone())?.0;
                let mut s = Self {
                    hash: std::ptr::null_mut(),
                };
                status(unsafe {
                    BCryptCreateHash(
                        alg,
                        &mut s.hash,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null(),
                        0,
                        0,
                    )
                })?;
                Ok(s)
            })
        }
        pub fn update(&mut self, d: &[u8]) -> Result<(), String> {
            for b in d.chunks(u32::MAX as usize) {
                status(unsafe { BCryptHashData(self.hash, b.as_ptr(), b.len() as u32, 0) })?;
            }
            Ok(())
        }
        pub fn finish(self) -> Result<String, String> {
            let mut out = [0u8; 32];
            status(unsafe { BCryptFinishHash(self.hash, out.as_mut_ptr(), 32, 0) })?;
            Ok(super::hex256(&out))
        }
    }
    thread_local! { static REUSABLE: std::cell::RefCell<Option<Sha>> = const { std::cell::RefCell::new(None) }; }
    pub fn digest(d: &[u8]) -> Result<String, String> {
        PROVIDER.with(|p| {
            let alg = p.as_ref().map_err(|e| e.clone())?.0;
            REUSABLE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.is_none() {
                    let mut s = Sha {
                        hash: std::ptr::null_mut(),
                    };
                    let rc = unsafe {
                        BCryptCreateHash(
                            alg,
                            &mut s.hash,
                            std::ptr::null_mut(),
                            0,
                            std::ptr::null(),
                            0,
                            0x20,
                        )
                    };
                    if rc < 0 {
                        let mut fallback = Sha::new()?;
                        fallback.update(d)?;
                        return fallback.finish();
                    }
                    *cache = Some(s);
                }
                let mut s = cache.take().unwrap();
                s.update(d)?;
                let mut out = [0u8; 32];
                status(unsafe { BCryptFinishHash(s.hash, out.as_mut_ptr(), 32, 0) })?;
                *cache = Some(s);
                Ok(super::hex256(&out))
            })
        })
    }
}

#[cfg(not(windows))]
mod imp {
    // Pure-Rust FIPS 180-4 SHA-256 for Linux/macOS portability (zero external dependencies)
    const K: [u32; 64] = [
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
    pub struct Sha {
        h: [u32; 8],
        buf: [u8; 64],
        len: usize,
        total: u64,
    }
    impl Sha {
        pub fn new() -> Result<Self, String> {
            Ok(Self {
                h: [
                    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                    0x1f83d9ab, 0x5be0cd19,
                ],
                buf: [0; 64],
                len: 0,
                total: 0,
            })
        }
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
                    .wrapping_add(K[i])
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
        pub fn update(&mut self, mut d: &[u8]) -> Result<(), String> {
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
            Ok(())
        }
        pub fn finish(mut self) -> Result<String, String> {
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
            Ok(super::hex256(&out))
        }
    }
    pub fn digest(d: &[u8]) -> Result<String, String> {
        let mut s = Sha::new()?;
        s.update(d)?;
        s.finish()
    }
}

pub use imp::{digest, Sha};
fn hex256(out: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(64);
    for &x in out {
        s.push(HEX[(x >> 4) as usize] as char);
        s.push(HEX[(x & 15) as usize] as char);
    }
    s
}
#[cfg(test)]
mod sha_tests {
    use super::*;
    #[test]
    fn reusable_exact() {
        let tests = [
            (
                b"".as_slice(),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc".as_slice(),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
        ];
        for _ in 0..100 {
            for (data, expected) in tests {
                assert_eq!(digest(data).unwrap(), expected);
                let mut q = Sha::new().unwrap();
                q.update(data).unwrap();
                assert_eq!(q.finish().unwrap(), expected);
            }
        }
    }
}
