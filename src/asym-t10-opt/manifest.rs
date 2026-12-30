#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub block: usize,
    pub mtime: u64,
}
pub fn quote(s: &str) -> String {
    let mut q = String::from("\"");
    for ch in s.encode_utf16() {
        match ch {
            34 => q.push_str("\\\""),
            92 => q.push_str("\\\\"),
            32..=126 => q.push(char::from_u32(ch as u32).unwrap()),
            _ => q.push_str(&format!("\\u{ch:04x}")),
        }
    }
    q.push('"');
    q
}
pub fn serialize(rows: &[Row]) -> String {
    let items: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "{{\"name\":{},\"size\":{},\"sha256\":{},\"block\":{}}}",
                quote(&r.name),
                r.size,
                quote(&r.sha256),
                r.block
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}
struct J<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> J<'a> {
    fn ws(&mut self) {
        while self.p < self.d.len() && matches!(self.d[self.p], b' ' | b'\t' | b'\r' | b'\n') {
            self.p += 1
        }
    }
    fn eat(&mut self, x: u8) -> bool {
        self.ws();
        if self.d.get(self.p) == Some(&x) {
            self.p += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, x: u8) -> Result<(), String> {
        if self.eat(x) {
            Ok(())
        } else {
            Err(format!("manifest syntax at {}", self.p))
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.need(b'"')?;
        let mut out = String::new();
        loop {
            let b = *self.d.get(self.p).ok_or("truncated JSON string")?;
            self.p += 1;
            match b {
                b'"' => return Ok(out),
                0..=31 => return Err("control in JSON string".into()),
                b'\\' => {
                    let c = *self.d.get(self.p).ok_or("truncated JSON escape")?;
                    self.p += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'r' => out.push('\r'),
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let a = self.hex()?;
                            let cp = if (0xd800..=0xdbff).contains(&a) {
                                if self.d.get(self.p..self.p + 2) != Some(b"\\u") {
                                    return Err("missing low surrogate".into());
                                }
                                self.p += 2;
                                let b = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&b) {
                                    return Err("invalid surrogate".into());
                                }
                                0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00)
                            } else {
                                a
                            };
                            out.push(char::from_u32(cp).ok_or("invalid Unicode scalar")?)
                        }
                        _ => return Err("unknown JSON escape".into()),
                    }
                }
                32..=127 => out.push(b as char),
                _ => {
                    let n = if b & 0xe0 == 0xc0 {
                        2
                    } else if b & 0xf0 == 0xe0 {
                        3
                    } else if b & 0xf8 == 0xf0 {
                        4
                    } else {
                        return Err("bad UTF-8".into());
                    };
                    let last = self.p + n - 1;
                    let v = self.d.get(self.p - 1..last).ok_or("truncated UTF-8")?;
                    out.push_str(std::str::from_utf8(v).map_err(|_| "bad UTF-8")?);
                    self.p = last;
                }
            }
        }
    }
    fn hex(&mut self) -> Result<u32, String> {
        let b = self
            .d
            .get(self.p..self.p + 4)
            .ok_or("truncated Unicode escape")?;
        self.p += 4;
        let s = std::str::from_utf8(b).map_err(|_| "invalid Unicode escape")?;
        u32::from_str_radix(s, 16).map_err(|_| "invalid Unicode escape".into())
    }
    fn num(&mut self) -> Result<u64, String> {
        self.ws();
        let p = self.p;
        while self.d.get(self.p).is_some_and(u8::is_ascii_digit) {
            self.p += 1
        }
        let b = &self.d[p..self.p];
        if b.is_empty() || (b.len() > 1 && b[0] == b'0') {
            return Err("bad integer".into());
        }
        std::str::from_utf8(b)
            .unwrap()
            .parse()
            .map_err(|_| "integer overflow".into())
    }
    fn row(&mut self) -> Result<Row, String> {
        self.need(b'{')?;
        let (mut name, mut size, mut sha, mut block) = (None, None, None, None);
        loop {
            let k = self.string()?;
            self.need(b':')?;
            match k.as_str() {
                "name" if name.is_none() => name = Some(self.string()?),
                "size" if size.is_none() => size = Some(self.num()?),
                "sha256" if sha.is_none() => sha = Some(self.string()?),
                "block" if block.is_none() => block = Some(self.num()?),
                _ => return Err("duplicate or unknown manifest key".into()),
            }
            if self.eat(b'}') {
                break;
            }
            self.need(b',')?;
        }
        Ok(Row {
            name: name.ok_or("missing name")?,
            size: size.ok_or("missing size")?,
            sha256: sha.ok_or("missing SHA")?,
            block: usize::try_from(block.ok_or("missing block")?).map_err(|_| "block overflow")?,
            mtime: 0,
        })
    }
}
pub fn parse(d: &[u8]) -> Result<Vec<Row>, String> {
    let mut j = J { d, p: 0 };
    j.need(b'[')?;
    let mut rows = Vec::new();
    loop {
        if rows.len() >= 500000 {
            return Err("manifest row cap".into());
        }
        rows.push(j.row()?);
        if j.eat(b']') {
            break;
        }
        j.need(b',')?;
    }
    j.ws();
    if j.p != d.len() {
        return Err("trailing manifest bytes".into());
    }
    Ok(rows)
}

// Asym26 compact manifest: explicit bounded unsigned LEB128 and 32-byte SHA256.
// Prefix lengths refer to prior UTF-8 bytes; assembled names must still be valid UTF-8.
fn put_var(mut v: u64, b: &mut Vec<u8>) {
    while v >= 128 {
        b.push((v as u8) | 128);
        v >>= 7
    }
    b.push(v as u8)
}
fn get_var(b: &[u8], p: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for i in 0..10 {
        let x = *b.get(*p).ok_or("truncated manifest integer")?;
        *p += 1;
        if i == 9 && x > 1 {
            return Err("manifest integer overflow".into());
        }
        v |= ((x & 127) as u64) << (i * 7);
        if x < 128 {
            if i > 0 && x == 0 {
                return Err("noncanonical manifest integer".into());
            }
            return Ok(v);
        }
    }
    Err("manifest integer overflow".into())
}
fn put_svar(v: i64, b: &mut Vec<u8>) {
    let zz = ((v << 1) ^ (v >> 63)) as u64;
    put_var(zz, b);
}
fn get_svar(b: &[u8], p: &mut usize) -> Result<i64, String> {
    let zz = get_var(b, p)?;
    Ok(((zz >> 1) as i64) ^ (-((zz & 1) as i64)))
}
pub fn compact(rows: &[Row]) -> Result<Vec<u8>, String> {
    let mut out = b"AMF1".to_vec();
    put_var(rows.len() as u64, &mut out);
    let mut prev: &[u8] = &[];
    for r in rows {
        let name = r.name.as_bytes();
        let pre = prev.iter().zip(name).take_while(|(a, b)| a == b).count();
        put_var(pre as u64, &mut out);
        put_var((name.len() - pre) as u64, &mut out);
        out.extend_from_slice(&name[pre..]);
        put_var(r.size, &mut out);
        if !r.block.is_power_of_two() || r.sha256.len() != 64 {
            return Err("compact manifest row".into());
        }
        out.push(r.block.trailing_zeros() as u8);
        for i in 0..32 {
            out.push(
                u8::from_str_radix(&r.sha256[i * 2..i * 2 + 2], 16).map_err(|_| "manifest SHA")?,
            )
        }
        prev = name;
    }
    Ok(out)
}
pub fn parse_compact(b: &[u8]) -> Result<Vec<Row>, String> {
    if b.starts_with(b"AMF4") {
        return parse_compact_smart(b, None);
    }
    if !b.starts_with(b"AMF1") {
        return Err("compact manifest magic".into());
    }
    let mut p = 4;
    let n = get_var(b, &mut p)?;
    if n == 0 || n > 500000 {
        return Err("manifest row cap".into());
    }
    let mut rows = Vec::with_capacity(n as usize);
    let mut prev = Vec::<u8>::new();
    for _ in 0..n {
        let pre = get_var(b, &mut p)?;
        let suffix = get_var(b, &mut p)?;
        if pre > prev.len() as u64 || suffix > 65535 || pre + suffix > 65535 {
            return Err("compact name geometry".into());
        }
        let end = p
            .checked_add(suffix as usize)
            .ok_or("compact name overflow")?;
        let tail = b.get(p..end).ok_or("compact name truncated")?;
        p = end;
        prev.truncate(pre as usize);
        prev.extend_from_slice(tail);
        let name = String::from_utf8(prev.clone()).map_err(|_| "compact name UTF8")?;
        let size = get_var(b, &mut p)?;
        let bits = *b.get(p).ok_or("compact block truncated")?;
        p += 1;
        if !(18..=24).contains(&bits) {
            return Err("compact block size".into());
        }
        let q = b.get(p..p + 32).ok_or("compact SHA truncated")?;
        p += 32;
        let mut sha256 = String::with_capacity(64);
        const HEX: &[u8] = b"0123456789abcdef";
        for &x in q {
            sha256.push(HEX[(x >> 4) as usize] as char);
            sha256.push(HEX[(x & 15) as usize] as char)
        }
        rows.push(Row {
            name,
            size,
            sha256,
            block: 1usize << bits,
            mtime: 0,
        });
    }
    if p != b.len() {
        return Err("trailing compact manifest".into());
    }
    Ok(rows)
}

// AMF2: Compressed + hash-deduped manifest for archives with many files (e.g. 10,000+ tiny files).
pub fn compact_smart(rows: &[Row], lean: &crate::codec::Codec) -> Result<Vec<u8>, String> {
    let amf1 = compact(rows)?;
    if rows.len() < 64 {
        return Ok(amf1);
    }
    let mut uniq: Vec<[u8; 32]> = Vec::new();
    let mut hmap: std::collections::HashMap<[u8; 32], u32> = std::collections::HashMap::new();
    let mut raw = Vec::with_capacity(rows.len() * 20);
    put_var(rows.len() as u64, &mut raw);
    let mut prev: &[u8] = &[];
    for r in rows {
        let name = r.name.as_bytes();
        let pre = prev.iter().zip(name).take_while(|(a, b)| a == b).count();
        put_var(pre as u64, &mut raw);
        put_var((name.len() - pre) as u64, &mut raw);
        raw.extend_from_slice(&name[pre..]);
        put_var(r.size, &mut raw);
        if !r.block.is_power_of_two() || r.sha256.len() != 64 {
            return Err("compact manifest row".into());
        }
        raw.push(r.block.trailing_zeros() as u8);
        let mut h = [0u8; 32];
        for i in 0..32 {
            h[i] =
                u8::from_str_radix(&r.sha256[i * 2..i * 2 + 2], 16).map_err(|_| "manifest SHA")?;
        }
        let hid = match hmap.get(&h) {
            Some(&id) => id,
            None => {
                let id = uniq.len() as u32;
                uniq.push(h);
                hmap.insert(h, id);
                id
            }
        };
        put_var(hid as u64, &mut raw);
        prev = name;
    }
    let Ok(packed) = lean.pack_r12(&raw) else {
        return Ok(amf1);
    };
    let total_amf2 = 16 + packed.len() + uniq.len() * 32;
    if total_amf2 >= amf1.len() {
        return Ok(amf1);
    }
    let mut out = Vec::with_capacity(total_amf2);
    out.extend_from_slice(b"AMF2");
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(uniq.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    for h in &uniq {
        out.extend_from_slice(h);
    }
    Ok(out)
}

pub fn parse_compact_smart(
    b: &[u8],
    lean: Option<&crate::codec::Codec>,
) -> Result<Vec<Row>, String> {
    if b.starts_with(b"AMF1") {
        return parse_compact(b);
    }
    if b.starts_with(b"AMF4") {
        if b.len() < 5 {
            return Err("truncated AMF4 header".into());
        }
        let flags = b[4];
        const HEX: &[u8] = b"0123456789abcdef";
        if flags == 0 {
            let mut p = 5usize;
            let n = get_var(b, &mut p)?;
            if n == 0 || n > 500000 {
                return Err("manifest row cap".into());
            }
            let mut rows = Vec::with_capacity(n as usize);
            let mut prev = Vec::<u8>::new();
            for _ in 0..n {
                let pre = get_var(b, &mut p)?;
                let suffix = get_var(b, &mut p)?;
                if pre > prev.len() as u64 || suffix > 65535 || pre + suffix > 65535 {
                    return Err("AMF4 name geometry".into());
                }
                let end = p.checked_add(suffix as usize).ok_or("AMF4 name overflow")?;
                let tail = b.get(p..end).ok_or("AMF4 name truncated")?;
                p = end;
                prev.truncate(pre as usize);
                prev.extend_from_slice(tail);
                let name = String::from_utf8(prev.clone()).map_err(|_| "AMF4 name UTF8")?;
                let size = get_var(b, &mut p)?;
                let bits = *b.get(p).ok_or("AMF4 block truncated")?;
                p += 1;
                if !(18..=24).contains(&bits) {
                    return Err("AMF4 block size".into());
                }
                let q = b.get(p..p + 32).ok_or("AMF4 SHA truncated")?;
                p += 32;
                let mut sha256 = String::with_capacity(64);
                for &x in q {
                    sha256.push(HEX[(x >> 4) as usize] as char);
                    sha256.push(HEX[(x & 15) as usize] as char);
                }
                rows.push(Row {
                    name,
                    size,
                    sha256,
                    block: 1usize << bits,
                    mtime: 0,
                });
            }
            let mut prev_mt = 0i64;
            for r in &mut rows {
                let delta = get_svar(b, &mut p)?;
                prev_mt = prev_mt.checked_add(delta).ok_or("AMF4 mtime overflow")?;
                r.mtime = if prev_mt > 0 { prev_mt as u64 } else { 0 };
            }
            if p != b.len() {
                return Err("trailing AMF4 bytes".into());
            }
            return Ok(rows);
        }
        if flags != 1 {
            return Err("AMF4 unsupported flags".into());
        }
        if b.len() < 17 {
            return Err("truncated AMF4 compressed header".into());
        }
        let raw_len = u32::from_le_bytes(b[5..9].try_into().unwrap()) as usize;
        let packed_len = u32::from_le_bytes(b[9..13].try_into().unwrap()) as usize;
        let uniq_cnt = u32::from_le_bytes(b[13..17].try_into().unwrap()) as usize;
        let hash_bytes = uniq_cnt.checked_mul(32).ok_or("AMF4 hash overflow")?;
        if 17usize
            .checked_add(packed_len)
            .and_then(|x| x.checked_add(hash_bytes))
            != Some(b.len())
        {
            return Err("AMF4 length mismatch".into());
        }
        if raw_len == 0 || raw_len > (64 << 20) {
            return Err("AMF4 raw_len bounds".into());
        }
        let codec = lean.ok_or("AMF4 requires native29 codec")?;
        let raw = codec.decode(&b[17..17 + packed_len], raw_len)?;
        let hashes = &b[17 + packed_len..];
        let mut p = 0usize;
        let n = get_var(&raw, &mut p)?;
        if n == 0 || n > 500000 {
            return Err("manifest row cap".into());
        }
        let mut rows = Vec::with_capacity(n as usize);
        let mut prev = Vec::<u8>::new();
        for _ in 0..n {
            let pre = get_var(&raw, &mut p)?;
            let suffix = get_var(&raw, &mut p)?;
            if pre > prev.len() as u64 || suffix > 65535 || pre + suffix > 65535 {
                return Err("AMF4 name geometry".into());
            }
            let end = p.checked_add(suffix as usize).ok_or("AMF4 name overflow")?;
            let tail = raw.get(p..end).ok_or("AMF4 name truncated")?;
            p = end;
            prev.truncate(pre as usize);
            prev.extend_from_slice(tail);
            let name = String::from_utf8(prev.clone()).map_err(|_| "AMF4 name UTF8")?;
            let size = get_var(&raw, &mut p)?;
            let raw_bits = *raw.get(p).ok_or("AMF4 block truncated")?;
            p += 1;
            let mode = raw_bits >> 5;
            let bits = raw_bits & 31;
            if !(18..=24).contains(&bits) || mode > 2 {
                return Err("AMF4 block size".into());
            }
            let sha256 = if mode == 2 {
                "GRP_MEMBER".to_string()
            } else {
                let hid = get_var(&raw, &mut p)? as usize;
                if hid >= uniq_cnt {
                    return Err("AMF4 hash index out of range".into());
                }
                let q = &hashes[hid * 32..hid * 32 + 32];
                let mut s = String::with_capacity(if mode == 1 { 68 } else { 64 });
                if mode == 1 {
                    s.push_str("GRP:");
                }
                for &x in q {
                    s.push(HEX[(x >> 4) as usize] as char);
                    s.push(HEX[(x & 15) as usize] as char);
                }
                s
            };
            rows.push(Row {
                name,
                size,
                sha256,
                block: 1usize << bits,
                mtime: 0,
            });
        }
        let mut prev_mt = 0i64;
        for r in &mut rows {
            let delta = get_svar(&raw, &mut p)?;
            prev_mt = prev_mt.checked_add(delta).ok_or("AMF4 mtime overflow")?;
            r.mtime = if prev_mt > 0 { prev_mt as u64 } else { 0 };
        }
        if p != raw.len() {
            return Err("trailing AMF4 raw bytes".into());
        }
        return Ok(rows);
    }
    let is_amf3 = b.starts_with(b"AMF3");
    if !b.starts_with(b"AMF2") && !is_amf3 {
        return Err("compact manifest magic".into());
    }
    if b.len() < 16 {
        return Err("truncated AMF2 header".into());
    }
    let raw_len = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
    let packed_len = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
    let uniq_cnt = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    let hash_bytes = uniq_cnt.checked_mul(32).ok_or("AMF2 hash overflow")?;
    if 16usize
        .checked_add(packed_len)
        .and_then(|x| x.checked_add(hash_bytes))
        != Some(b.len())
    {
        return Err("AMF2 length mismatch".into());
    }
    if raw_len == 0 || raw_len > (64 << 20) {
        return Err("AMF2 raw_len bounds".into());
    }
    let codec = lean.ok_or("AMF2 requires native29 codec")?;
    let raw = codec.decode(&b[16..16 + packed_len], raw_len)?;
    let hashes = &b[16 + packed_len..];
    let mut p = 0usize;
    let n = get_var(&raw, &mut p)?;
    if n == 0 || n > 500000 {
        return Err("manifest row cap".into());
    }
    let mut rows = Vec::with_capacity(n as usize);
    let mut prev = Vec::<u8>::new();
    const HEX: &[u8] = b"0123456789abcdef";
    for _ in 0..n {
        let pre = get_var(&raw, &mut p)?;
        let suffix = get_var(&raw, &mut p)?;
        if pre > prev.len() as u64 || suffix > 65535 || pre + suffix > 65535 {
            return Err("AMF2 name geometry".into());
        }
        let end = p.checked_add(suffix as usize).ok_or("AMF2 name overflow")?;
        let tail = raw.get(p..end).ok_or("AMF2 name truncated")?;
        p = end;
        prev.truncate(pre as usize);
        prev.extend_from_slice(tail);
        let name = String::from_utf8(prev.clone()).map_err(|_| "AMF2 name UTF8")?;
        let size = get_var(&raw, &mut p)?;
        let raw_bits = *raw.get(p).ok_or("AMF2 block truncated")?;
        p += 1;
        let mode = if is_amf3 { raw_bits >> 5 } else { 0 };
        let bits = if is_amf3 { raw_bits & 31 } else { raw_bits };
        if !(18..=24).contains(&bits) || mode > 2 {
            return Err("AMF2 block size".into());
        }
        let sha256 = if mode == 2 {
            "GRP_MEMBER".to_string()
        } else {
            let hid = get_var(&raw, &mut p)? as usize;
            if hid >= uniq_cnt {
                return Err("AMF2 hash index out of range".into());
            }
            let q = &hashes[hid * 32..hid * 32 + 32];
            let mut s = String::with_capacity(if mode == 1 { 68 } else { 64 });
            if mode == 1 {
                s.push_str("GRP:");
            }
            for &x in q {
                s.push(HEX[(x >> 4) as usize] as char);
                s.push(HEX[(x & 15) as usize] as char);
            }
            s
        };
        rows.push(Row {
            name,
            size,
            sha256,
            block: 1usize << bits,
            mtime: 0,
        });
    }
    if p != raw.len() {
        return Err("trailing AMF2 bytes".into());
    }
    Ok(rows)
}

// AMF3: Ultra-compact manifest with group-level 256-bit SHA-256 for solid tiny-file groups!
// Eliminates N * 32-byte incompressible per-file hashes for grouped tiny files while maintaining
// full 256-bit cryptographic SHA-256 verification over every group's exact concatenated bytes.
#[allow(dead_code)]
pub fn compact_amf3(
    rows: &[Row],
    starts: &[usize],
    group_shas: &[Option<[u8; 32]>],
    lean: &crate::codec::Codec,
) -> Result<Vec<u8>, String> {
    let base = compact_smart(rows, lean)?;
    if rows.len() < 64 || starts.len() != rows.len() || group_shas.len() != rows.len() {
        return Ok(base);
    }
    // Check if any solid group has group SHA available
    let mut covered = vec![0u8; rows.len()]; // 0=normal, 1=group head, 2=group member
    let mut any_grp = false;
    let mut i = 0usize;
    while i < rows.len() {
        let gc = starts[i].max(1);
        if gc >= 8 && i + gc <= rows.len() && group_shas[i].is_some() {
            covered[i] = 1;
            for k in (i + 1)..(i + gc) {
                covered[k] = 2;
            }
            any_grp = true;
            i += gc;
        } else {
            i += 1;
        }
    }
    if !any_grp {
        return Ok(base);
    }
    let mut uniq: Vec<[u8; 32]> = Vec::new();
    let mut hmap: std::collections::HashMap<[u8; 32], u32> = std::collections::HashMap::new();
    let mut raw = Vec::with_capacity(rows.len() * 16);
    put_var(rows.len() as u64, &mut raw);
    let mut prev: &[u8] = &[];
    for (idx, r) in rows.iter().enumerate() {
        let name = r.name.as_bytes();
        let pre = prev.iter().zip(name).take_while(|(a, b)| a == b).count();
        put_var(pre as u64, &mut raw);
        put_var((name.len() - pre) as u64, &mut raw);
        raw.extend_from_slice(&name[pre..]);
        put_var(r.size, &mut raw);
        if !r.block.is_power_of_two() {
            return Err("AMF3 block".into());
        }
        let mode = covered[idx];
        // Pack block bits (low 5 bits: 18..=24) + hash mode (bits 5..6: 0=file, 1=grp_head, 2=grp_member)
        raw.push((r.block.trailing_zeros() as u8) | (mode << 5));
        if mode == 0 || mode == 1 {
            let h = if mode == 1 {
                group_shas[idx].unwrap()
            } else {
                if r.sha256.len() != 64 {
                    return Err("AMF3 sha len".into());
                }
                let mut b = [0u8; 32];
                for q in 0..32 {
                    b[q] = u8::from_str_radix(&r.sha256[q * 2..q * 2 + 2], 16)
                        .map_err(|_| "AMF3 sha hex")?;
                }
                b
            };
            let hid = match hmap.get(&h) {
                Some(&id) => id,
                None => {
                    let id = uniq.len() as u32;
                    uniq.push(h);
                    hmap.insert(h, id);
                    id
                }
            };
            put_var(hid as u64, &mut raw);
        }
        prev = name;
    }
    let Ok(packed) = lean.pack_r12(&raw) else {
        return Ok(base);
    };
    let total = 16 + packed.len() + uniq.len() * 32;
    if total >= base.len() {
        return Ok(base);
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"AMF3");
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(uniq.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    for h in &uniq {
        out.extend_from_slice(h);
    }
    Ok(out)
}

// AMF4: Compact manifest preserving per-file modification timestamps (mtime, Unix seconds)
// with zigzag-delta encoding. Uses raw flags=0 for small archives (<64 files, instant <0.5ms GUI read)
// and r12-compressed flags=1 with hash dedup + optional group SHAs for larger file lists.
pub fn compact_amf4(
    rows: &[Row],
    starts: &[usize],
    group_shas: &[Option<[u8; 32]>],
    lean: &crate::codec::Codec,
) -> Result<Vec<u8>, String> {
    let mut raw_out = Vec::with_capacity(rows.len() * 48);
    raw_out.extend_from_slice(b"AMF4");
    raw_out.push(0u8);
    put_var(rows.len() as u64, &mut raw_out);
    let mut prev: &[u8] = &[];
    for r in rows {
        let name = r.name.as_bytes();
        let pre = prev.iter().zip(name).take_while(|(a, b)| a == b).count();
        put_var(pre as u64, &mut raw_out);
        put_var((name.len() - pre) as u64, &mut raw_out);
        raw_out.extend_from_slice(&name[pre..]);
        put_var(r.size, &mut raw_out);
        if !r.block.is_power_of_two() || r.sha256.len() != 64 {
            return Err("AMF4 row".into());
        }
        raw_out.push(r.block.trailing_zeros() as u8);
        for i in 0..32 {
            raw_out
                .push(u8::from_str_radix(&r.sha256[i * 2..i * 2 + 2], 16).map_err(|_| "AMF4 SHA")?);
        }
        prev = name;
    }
    let mut prev_mt = 0i64;
    for r in rows {
        let mt = (r.mtime.min(i64::MAX as u64)) as i64;
        put_svar(mt - prev_mt, &mut raw_out);
        prev_mt = mt;
    }
    if rows.len() < 64 {
        return Ok(raw_out);
    }

    let mut covered = vec![0u8; rows.len()];
    if starts.len() == rows.len() && group_shas.len() == rows.len() {
        let mut i = 0usize;
        while i < rows.len() {
            let gc = starts[i].max(1);
            if gc >= 8 && i + gc <= rows.len() && group_shas[i].is_some() {
                covered[i] = 1;
                for k in (i + 1)..(i + gc) {
                    covered[k] = 2;
                }
                i += gc;
            } else {
                i += 1;
            }
        }
    }
    let mut uniq: Vec<[u8; 32]> = Vec::new();
    let mut hmap: std::collections::HashMap<[u8; 32], u32> = std::collections::HashMap::new();
    let mut raw = Vec::with_capacity(rows.len() * 18);
    put_var(rows.len() as u64, &mut raw);
    let mut prev2: &[u8] = &[];
    for (idx, r) in rows.iter().enumerate() {
        let name = r.name.as_bytes();
        let pre = prev2.iter().zip(name).take_while(|(a, b)| a == b).count();
        put_var(pre as u64, &mut raw);
        put_var((name.len() - pre) as u64, &mut raw);
        raw.extend_from_slice(&name[pre..]);
        put_var(r.size, &mut raw);
        if !r.block.is_power_of_two() {
            return Err("AMF4 block".into());
        }
        let mode = covered[idx];
        raw.push((r.block.trailing_zeros() as u8) | (mode << 5));
        if mode == 0 || mode == 1 {
            let h = if mode == 1 {
                group_shas[idx].unwrap()
            } else {
                if r.sha256.len() != 64 {
                    return Err("AMF4 sha len".into());
                }
                let mut b = [0u8; 32];
                for q in 0..32 {
                    b[q] = u8::from_str_radix(&r.sha256[q * 2..q * 2 + 2], 16)
                        .map_err(|_| "AMF4 sha hex")?;
                }
                b
            };
            let hid = match hmap.get(&h) {
                Some(&id) => id,
                None => {
                    let id = uniq.len() as u32;
                    uniq.push(h);
                    hmap.insert(h, id);
                    id
                }
            };
            put_var(hid as u64, &mut raw);
        }
        prev2 = name;
    }
    let mut prev_mt2 = 0i64;
    for r in rows {
        let mt = (r.mtime.min(i64::MAX as u64)) as i64;
        put_svar(mt - prev_mt2, &mut raw);
        prev_mt2 = mt;
    }
    let Ok(packed) = lean.pack_r12(&raw) else {
        return Ok(raw_out);
    };
    let total = 17 + packed.len() + uniq.len() * 32;
    if total >= raw_out.len() {
        return Ok(raw_out);
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"AMF4");
    out.push(1u8);
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(uniq.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    for h in &uniq {
        out.extend_from_slice(h);
    }
    Ok(out)
}

#[cfg(test)]
mod compact_tests {
    use super::*;
    #[test]
    fn compact_roundtrip() {
        let rows = vec![
            Row {
                name: "a/ışık".into(),
                size: 1234567,
                sha256: "01".repeat(32),
                block: 1 << 20,
                mtime: 1735400000,
            },
            Row {
                name: "a/ışıl".into(),
                size: 0,
                sha256: "ab".repeat(32),
                block: 16 << 20,
                mtime: 1735400123,
            },
        ];
        let encoded = compact(&rows).unwrap();
        let result = parse_compact(&encoded).unwrap();
        assert_eq!(serialize(&rows), serialize(&result));
        for i in 0..encoded.len() {
            assert!(parse_compact(&encoded[..i]).is_err())
        }
        let mut bad = encoded;
        bad.push(0);
        assert!(parse_compact(&bad).is_err());
    }
    #[test]
    fn amf4_raw_mtime_roundtrip() {
        let rows = vec![
            Row {
                name: "dir/alpha.txt".into(),
                size: 42,
                sha256: "11".repeat(32),
                block: 1 << 20,
                mtime: 1735412345,
            },
            Row {
                name: "dir/beta.wav".into(),
                size: 99999,
                sha256: "22".repeat(32),
                block: 8 << 20,
                mtime: 1735412000,
            },
            Row {
                name: "dir/empty/".into(),
                size: 0,
                sha256: "e3".repeat(32),
                block: 1 << 20,
                mtime: 0,
            },
        ];
        let mut raw_out = b"AMF4\0".to_vec();
        put_var(rows.len() as u64, &mut raw_out);
        let mut prev: &[u8] = &[];
        for r in &rows {
            let nm = r.name.as_bytes();
            let pre = prev.iter().zip(nm).take_while(|(a, b)| a == b).count();
            put_var(pre as u64, &mut raw_out);
            put_var((nm.len() - pre) as u64, &mut raw_out);
            raw_out.extend_from_slice(&nm[pre..]);
            put_var(r.size, &mut raw_out);
            raw_out.push(r.block.trailing_zeros() as u8);
            for i in 0..32 {
                raw_out.push(u8::from_str_radix(&r.sha256[i * 2..i * 2 + 2], 16).unwrap());
            }
            prev = nm;
        }
        let mut pm = 0i64;
        for r in &rows {
            let m = r.mtime as i64;
            put_svar(m - pm, &mut raw_out);
            pm = m;
        }
        let dec = parse_compact_smart(&raw_out, None).unwrap();
        assert_eq!(dec.len(), 3);
        assert_eq!(dec[0].mtime, 1735412345);
        assert_eq!(dec[1].mtime, 1735412000);
        assert_eq!(dec[2].mtime, 0);
        for i in 0..raw_out.len() {
            assert!(parse_compact_smart(&raw_out[..i], None).is_err());
        }
    }
}
