use std::ffi::{c_char, c_void};
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

type En = unsafe extern "C" fn(*const u8, usize, *mut u8, usize, i32, i32) -> i64;
type NativePack = unsafe extern "C" fn(*const u8, usize, *mut u8, usize, i32) -> i64;
type De = unsafe extern "C" fn(*const u8, usize, *mut u8, usize) -> i64;
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}
#[cfg(unix)]
extern "C" {
    fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}
pub struct Codec {
    handle: *mut c_void,
    en: [En; 3],
    de: [De; 3],
    native_pack: Option<NativePack>,
    native_unpack: Option<De>,
    r12: Option<En>,
}
unsafe impl Send for Codec {}
unsafe impl Sync for Codec {}
impl Drop for Codec {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            FreeLibrary(self.handle);
        }
        #[cfg(unix)]
        unsafe {
            dlclose(self.handle);
        }
    }
}
impl Codec {
    pub fn load(path: &Path) -> Result<Self, String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("codec {}: {e}", path.display()))?;
        #[cfg(windows)]
        let (h, get_sym): (*mut c_void, Box<dyn Fn(&[u8]) -> *mut c_void>) = {
            let name: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h = unsafe { LoadLibraryW(name.as_ptr()) };
            if h.is_null() {
                return Err(format!(
                    "LoadLibrary {}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
            (
                h,
                Box::new(move |n: &[u8]| unsafe { GetProcAddress(h, n.as_ptr().cast()) }),
            )
        };
        #[cfg(unix)]
        let (h, get_sym): (*mut c_void, Box<dyn Fn(&[u8]) -> *mut c_void>) = {
            use std::os::unix::ffi::OsStrExt;
            let mut cpath = path.as_os_str().as_bytes().to_vec();
            cpath.push(0);
            let h = unsafe { dlopen(cpath.as_ptr().cast(), 2) }; // RTLD_NOW=2
            if h.is_null() {
                return Err(format!("dlopen {}", path.display()));
            }
            (
                h,
                Box::new(move |n: &[u8]| unsafe { dlsym(h, n.as_ptr().cast()) }),
            )
        };
        unsafe {
            let en = [
                get_sym(b"asc_encode\0"),
                get_sym(b"asp_encode\0"),
                get_sym(b"asb_encode\0"),
            ];
            let de = [
                get_sym(b"asc_decode\0"),
                get_sym(b"asp_decode\0"),
                get_sym(b"asb_decode\0"),
            ];
            if en.iter().chain(de.iter()).any(|p| p.is_null()) {
                #[cfg(windows)]
                FreeLibrary(h);
                #[cfg(unix)]
                dlclose(h);
                return Err("missing codec ABI export".into());
            }
            let np = get_sym(b"as3_pack\0");
            let nd = get_sym(b"as3_unpack\0");
            let r12p = get_sym(b"r12_probe\0");
            let native_pack = if np.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*mut c_void, NativePack>(np))
            };
            let native_unpack = if nd.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*mut c_void, De>(nd))
            };
            let r12 = if r12p.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*mut c_void, En>(r12p))
            };
            Ok(Self {
                handle: h,
                native_pack,
                native_unpack,
                r12,
                en: en.map(|p| std::mem::transmute::<*mut c_void, En>(p)),
                de: de.map(|p| std::mem::transmute::<*mut c_void, De>(p)),
            })
        }
    }
    fn encode(&self, d: &[u8], method: usize, mode: i32) -> Result<Vec<u8>, String> {
        let mut out = vec![0; d.len() + 24];
        let n =
            unsafe { (self.en[method])(d.as_ptr(), d.len(), out.as_mut_ptr(), out.len(), 0, mode) };
        if n < 24 || n as usize > out.len() {
            return Err("native encode failed".into());
        }
        out.truncate(n as usize);
        Ok(out)
    }
    // FFV1 candidate: direct own native BWT route, no external codec.
    pub fn pack_bwt(&self, d: &[u8]) -> Result<Vec<u8>, String> {
        self.encode(d, 2, 0)
    }
    pub fn pack_r12(&self, d: &[u8]) -> Result<Vec<u8>, String> {
        if let Some(f) = self.r12 {
            let mut out = vec![0; d.len() + 24];
            let n = unsafe { f(d.as_ptr(), d.len(), out.as_mut_ptr(), out.len(), 5, 0) };
            if n >= 24 && n as usize <= out.len() {
                out.truncate(n as usize);
                return Ok(out);
            }
        }
        self.encode(d, 2, 0)
    }
    pub fn pack(
        &self,
        full: &Self,
        d: &[u8],
        strong: bool,
        gate: Option<i32>,
    ) -> Result<Vec<u8>, String> {
        let c = if strong { full } else { self };
        if let Some(g) = gate {
            if let Some(f) = c.native_pack {
                let mut out = vec![0; d.len() + 24];
                let n = unsafe { f(d.as_ptr(), d.len(), out.as_mut_ptr(), out.len(), g) };
                if n < 24 || n as usize > out.len() {
                    return Err("native selector failed".into());
                }
                out.truncate(n as usize);
                if crate::MAX_MODEL.load(std::sync::atomic::Ordering::Relaxed) == 2
                    && d.len() >= 256 * 1024
                {
                    if let Some(z) = crate::maxmodel::encode_best(d, out.len().min(d.len())) {
                        return Ok(z);
                    }
                }
                return Ok(out);
            }
        }
        if !strong && d.len() >= 16384 && std::env::var_os("ASYM_FAST_BWT").is_some() {
            if let Ok(r12) = self.pack_r12(d) {
                return Ok(r12);
            }
        }
        let mut b = c.encode(d, 2, 0)?;
        if d.len() >= 4096 {
            let n = d.len().min(65536);
            let start = (d.len() - n) / 2;
            let s = &d[start..start + n];
            let sb = self.encode(s, 2, 0)?;
            let sc = self.encode(s, 0, 2)?;
            if sc.len() < sb.len() {
                let v = c.encode(d, 0, 2)?;
                if v.len() < b.len() {
                    b = v
                }
            }
        }
        Ok(b)
    }
    pub fn pack_text(
        &self,
        full: &Self,
        d: &[u8],
        strong: bool,
        gate: Option<i32>,
    ) -> Result<Vec<u8>, String> {
        if d.len() >= 256 * 1024 && std::env::var_os("ASYM_TEXT_NUM").is_some() {
            let n = 32768;
            let a = (d.len() - n) / 2;
            let q = &d[a..a + n];
            if crate::filters::textish(q)
                && q.iter().filter(|b| b.is_ascii_digit()).count() * 100 >= n * 28
            {
                let mut t = q.to_vec();
                num_transform(&mut t, false);
                let z = self.pack(full, &t, strong, gate)?;
                let r = self.pack(full, q, strong, gate)?;
                if (z.len() + 4) * 100 < r.len() * 95 {
                    let mut t = d.to_vec();
                    num_transform(&mut t, false);
                    let (raw, z) = if std::env::var_os("ASYM_TEXT_NUM_PAR").is_some() {
                        std::thread::scope(|s| -> Result<_, String> {
                            let raw = s.spawn(|| self.pack(full, d, strong, gate));
                            let z = self.pack(full, &t, strong, gate);
                            let raw = raw.join().map_err(|_| "text pack thread")??;
                            Ok((raw, z?))
                        })?
                    } else {
                        (
                            self.pack(full, d, strong, gate)?,
                            self.pack(full, &t, strong, gate)?,
                        )
                    };
                    if z.len() + 4 < raw.len() {
                        let mut out = b"TXR1".to_vec();
                        out.extend(z);
                        return Ok(out);
                    }
                    return Ok(raw);
                }
            }
        }
        self.pack(full, d, strong, gate)
    }
    pub fn decode(&self, d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
        if d.starts_with(b"TXR1") {
            let mut v = self.decode_base(&d[4..], expected)?;
            num_transform(&mut v, true);
            Ok(v)
        } else {
            self.decode_base(d, expected)
        }
    }
    fn decode_base(&self, d: &[u8], expected: usize) -> Result<Vec<u8>, String> {
        if d.starts_with(b"AMC1") || d.starts_with(b"AMC2") {
            if !crate::M_READ.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("M native in old archive".into());
            }
            return crate::maxmodel::decode_any(d, expected);
        }
        if d.len() < 24
            || expected > 16 * 1024 * 1024
            || u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize != expected
        {
            return Err("codec header/size".into());
        }
        let m = match &d[..4] {
            b"ASC1" => 0,
            b"ASP1" => 1,
            b"ASB1" => 2,
            b"ALP1" | b"ALQ1" | b"ALM1" | b"ALD1" if self.native_unpack.is_some() => 2,
            _ => return Err("codec magic".into()),
        };
        let mut out = vec![0; expected.max(1)];
        let n = unsafe {
            (self.native_unpack.unwrap_or(self.de[m]))(
                d.as_ptr(),
                d.len(),
                out.as_mut_ptr(),
                expected,
            )
        };
        if n != expected as i64 {
            return Err("native decode failed".into());
        }
        out.truncate(expected);
        Ok(out)
    }
}

pub fn num_transform(d: &mut [u8], inverse: bool) {
    if inverse {
        num_impl::<true>(d)
    } else {
        num_impl::<false>(d)
    }
}
fn num_impl<const INV: bool>(d: &mut [u8]) {
    let mut lens = [0u8; 32];
    let mut prev = [[0u8; 18]; 32];
    let (mut p, mut col) = (0usize, 0usize);
    while p < d.len() {
        if !d[p].is_ascii_digit() {
            if d[p] == b'\n' {
                col = 0;
            }
            p += 1;
            continue;
        }
        let start = p;
        while p < d.len() && d[p].is_ascii_digit() {
            p += 1
        }
        let len = p - start;
        if col < 32 {
            if len <= 18 {
                let row = &mut prev[col][..len];
                let dst = &mut d[start..p];
                if lens[col] as usize == len {
                    let mut carry = 0i16;
                    for (x, old) in dst.iter_mut().zip(row.iter_mut()).rev() {
                        let orig = (*x - b'0') as i16;
                        let v = *old as i16;
                        if INV {
                            let y = orig + v + carry;
                            carry = (y >= 10) as i16;
                            let z = (y - 10 * carry) as u8;
                            *x = b'0' + z;
                            *old = z;
                        } else {
                            let y = orig - v - carry;
                            carry = (y < 0) as i16;
                            *x = b'0' + (y + 10 * carry) as u8;
                            *old = orig as u8;
                        }
                    }
                } else {
                    for (x, old) in dst.iter().zip(row.iter_mut()) {
                        *old = *x - b'0';
                    }
                    lens[col] = len as u8;
                }
            } else {
                lens[col] = 0;
            }
        }
        col = col.saturating_add(1);
    }
}
#[cfg(test)]
mod num_tests {
    use super::*;
    #[test]
    fn num_exact() {
        let data=b"x[(099,1234,01),(100,9800,12)]\n x[(100,1235,01),(099,9700,02)]\n\n 000000000000000000000 999999999999999999999\n12\n123\n00\n0\n10\n12\xff";
        let mut b = data.to_vec();
        num_transform(&mut b, false);
        assert_ne!(b, data);
        for (a, c) in b.iter().zip(data) {
            assert_eq!(a.is_ascii_digit(), c.is_ascii_digit())
        }
        num_transform(&mut b, true);
        assert_eq!(b, data);
    }
}
