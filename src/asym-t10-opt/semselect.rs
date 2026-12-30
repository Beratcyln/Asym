//! Cheap, conservative exact-structure GLB candidate recommendation.
//! Own parser, no transform or codec call. No format changes.
const CAP: usize = 16 << 20;
const SPAN_CAP: usize = 65536;
fn u32at(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}

enum J<'a> {
    Obj(Vec<(&'a [u8], J<'a>)>),
    Arr(Vec<J<'a>>),
    Str(&'a [u8]),
    Num(usize),
    Other,
}
impl<'a> J<'a> {
    fn get(&self, k: &[u8]) -> Option<&J<'a>> {
        if let J::Obj(v) = self {
            let mut m = v.iter().filter(|x| x.0 == k);
            let a = m.next()?;
            if m.next().is_none() {
                Some(&a.1)
            } else {
                None
            }
        } else {
            None
        }
    }
    fn arr(&self) -> Option<&[J<'a>]> {
        if let J::Arr(v) = self {
            Some(v)
        } else {
            None
        }
    }
    fn num(&self) -> Option<usize> {
        if let J::Num(v) = self {
            Some(*v)
        } else {
            None
        }
    }
    fn st(&self) -> Option<&'a [u8]> {
        if let J::Str(s) = self {
            Some(*s)
        } else {
            None
        }
    }
    fn n(&self, k: &[u8]) -> Option<usize> {
        self.get(k)?.num()
    }
    fn def(&self, k: &[u8], v: usize) -> Option<usize> {
        if let J::Obj(xs) = self {
            if xs.iter().any(|x| x.0 == k) {
                self.n(k)
            } else {
                Some(v)
            }
        } else {
            None
        }
    }
    fn has(&self, k: &[u8]) -> bool {
        matches!(self,J::Obj(v) if v.iter().any(|x|x.0==k))
    }
}
struct P<'a> {
    d: &'a [u8],
    p: usize,
    nodes: usize,
}
impl<'a> P<'a> {
    fn ws(&mut self) {
        while matches!(self.d.get(self.p), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.p += 1;
        }
    }
    fn eat(&mut self, b: u8) -> Option<()> {
        self.ws();
        if self.d.get(self.p) == Some(&b) {
            self.p += 1;
            Some(())
        } else {
            None
        }
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        self.eat(b'"')?;
        let start = self.p;
        loop {
            let b = *self.d.get(self.p)?;
            self.p += 1;
            match b {
                b'"' => return self.d.get(start..self.p - 1),
                0..=31 => return None,
                b'\\' => {
                    let e = *self.d.get(self.p)?;
                    self.p += 1;
                    match e {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => (),
                        b'u' => {
                            for _ in 0..4 {
                                if !self.d.get(self.p)?.is_ascii_hexdigit() {
                                    return None;
                                }
                                self.p += 1
                            }
                        }
                        _ => return None,
                    }
                }
                _ => (),
            }
        }
    }
    fn val(&mut self, depth: usize) -> Option<J<'a>> {
        self.ws();
        self.nodes += 1;
        if depth > 64 || self.nodes > 500000 {
            return None;
        }
        match *self.d.get(self.p)? {
            b'{' => {
                self.p += 1;
                self.ws();
                let mut v = Vec::new();
                if self.d.get(self.p) == Some(&b'}') {
                    self.p += 1;
                    return Some(J::Obj(v));
                }
                loop {
                    let k = self.string()?;
                    self.eat(b':')?;
                    let x = self.val(depth + 1)?;
                    v.push((k, x));
                    self.ws();
                    if self.d.get(self.p) == Some(&b'}') {
                        self.p += 1;
                        break;
                    }
                    self.eat(b',')?;
                }
                Some(J::Obj(v))
            }
            b'[' => {
                self.p += 1;
                self.ws();
                let mut v = Vec::new();
                if self.d.get(self.p) == Some(&b']') {
                    self.p += 1;
                    return Some(J::Arr(v));
                }
                loop {
                    v.push(self.val(depth + 1)?);
                    self.ws();
                    if self.d.get(self.p) == Some(&b']') {
                        self.p += 1;
                        break;
                    }
                    self.eat(b',')?;
                }
                Some(J::Arr(v))
            }
            b'"' => Some(J::Str(self.string()?)),
            b't' | b'f' | b'n' => {
                let s = match self.d[self.p] {
                    b't' => &b"true"[..],
                    b'f' => &b"false"[..],
                    _ => &b"null"[..],
                };
                if self.d.get(self.p..self.p.checked_add(s.len())?)? != s {
                    return None;
                }
                self.p += s.len();
                Some(J::Other)
            }
            b'-' | b'0'..=b'9' => {
                let a = self.p;
                if self.d[self.p] == b'-' {
                    self.p += 1;
                }
                let first = *self.d.get(self.p)?;
                if first == b'0' {
                    self.p += 1;
                } else if (b'1'..=b'9').contains(&first) {
                    self.p += 1;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                } else {
                    return None;
                }
                if self.d.get(self.p) == Some(&b'.') {
                    self.p += 1;
                    let k = self.p;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                    if k == self.p {
                        return None;
                    }
                }
                if matches!(self.d.get(self.p), Some(b'e' | b'E')) {
                    self.p += 1;
                    if matches!(self.d.get(self.p), Some(b'+' | b'-')) {
                        self.p += 1;
                    }
                    let k = self.p;
                    while self.d.get(self.p).map_or(false, u8::is_ascii_digit) {
                        self.p += 1;
                    }
                    if k == self.p {
                        return None;
                    }
                }
                let x = std::str::from_utf8(self.d.get(a..self.p)?).ok()?;
                Some(x.parse::<usize>().ok().map_or(J::Other, J::Num))
            }
            _ => None,
        }
    }
}

fn be32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
fn image_ok(d: &[u8], kind: u8) -> bool {
    if kind == 1 {
        if !d.starts_with(&[255, 216, 255]) || d.len() < 4 {
            return false;
        }
        // EOI at end, optionally <=3 zero alignment bytes. No image re-encoding.
        let mut n = d.len();
        for _ in 0..3 {
            if n > 0 && d[n - 1] == 0 {
                n -= 1
            } else {
                break;
            }
        }
        return n >= 4 && d.get(n - 2..n) == Some(&[255, 217]);
    }
    if kind != 2 || !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let mut p = 8;
    let mut chunks = 0;
    while p < d.len() {
        let Some(n) = be32(d, p) else {
            return false;
        };
        let Some(t) = d.get(p + 4..p + 8) else {
            return false;
        };
        let Some(end) = p.checked_add(12).and_then(|x| x.checked_add(n)) else {
            return false;
        };
        if end > d.len() {
            return false;
        }
        if chunks == 0 && (t != b"IHDR" || n != 13) {
            return false;
        }
        chunks += 1;
        if chunks > 1_000_000 {
            return false;
        }
        if t == b"IEND" {
            return n == 0 && d.len() - end <= 3 && d[end..].iter().all(|&x| x == 0);
        }
        p = end;
    }
    false
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Whole,
    Semantic,
    Compare,
}
#[derive(Debug, Clone, Copy)]
pub struct Evidence {
    pub bytes: usize,
    pub texture_bytes: usize,
    pub texture_count: usize,
    pub geometry_bytes: usize,
}
/// Parse only metadata and validate image extents/signatures; no GLB
/// transform or sample compression. Conservative on unsupported metadata.
pub fn evidence(d: &[u8]) -> Option<Evidence> {
    if d.len() < 28
        || d.len() > CAP
        || d.get(..4)? != b"glTF"
        || u32at(d, 4)? != 2
        || u32at(d, 8)? != d.len()
    {
        return None;
    }
    let jn = u32at(d, 12)?;
    if d.get(16..20)? != b"JSON" || jn % 4 != 0 || jn > 4 << 20 {
        return None;
    }
    let json = d.get(20..20usize.checked_add(jn)?)?;
    std::str::from_utf8(json).ok()?;
    let mut p = P {
        d: json,
        p: 0,
        nodes: 0,
    };
    let tree = p.val(0)?;
    p.ws();
    if p.p != json.len() {
        return None;
    }
    let mut pos = 20 + jn;
    let mut bin = None;
    while pos < d.len() {
        let n = u32at(d, pos)?;
        let t = d.get(pos + 4..pos + 8)?;
        let start = pos.checked_add(8)?;
        let end = start.checked_add(n)?;
        if n % 4 != 0 || end > d.len() {
            return None;
        }
        if t == b"BIN\0" {
            if bin.is_some() {
                return None;
            }
            bin = Some((start, n));
        }
        pos = end;
    }
    let (base, binlen) = bin?;
    let buffers = tree.get(b"buffers")?.arr()?;
    let buf = buffers.first()?;
    if buf.has(b"uri") {
        return None;
    }
    let blen = buf.n(b"byteLength")?;
    if blen > binlen || binlen - blen > 3 {
        return None;
    }
    let views = tree.get(b"bufferViews").and_then(J::arr).unwrap_or(&[]);
    if views.len() > SPAN_CAP {
        return None;
    }
    let mut imgs: Vec<(usize, usize, u8)> = Vec::new();
    if tree.has(b"images") {
        let images = tree.get(b"images")?.arr()?;
        if images.len() > SPAN_CAP {
            return None;
        }
        for a in images {
            if !a.has(b"bufferView") {
                continue;
            }
            if a.has(b"uri") {
                return None;
            }
            let kind = match a.get(b"mimeType").and_then(J::st) {
                Some(b"image/jpeg") => 1,
                Some(b"image/png") => 2,
                _ => continue,
            };
            let v = views.get(a.n(b"bufferView")?)?;
            if v.n(b"buffer") != Some(0) || v.has(b"extensions") || v.has(b"byteStride") {
                continue;
            }
            let off = v.def(b"byteOffset", 0)?;
            let len = v.n(b"byteLength")?;
            if len == 0 || off.checked_add(len)? > blen {
                return None;
            }
            let a = base.checked_add(off)?;
            let b = a.checked_add(len)?;
            if image_ok(d.get(a..b)?, kind) {
                imgs.push((off, off + len, kind));
            }
        }
    }
    imgs.sort_unstable();
    imgs.dedup();
    if imgs.len() > 120 || imgs.windows(2).any(|w| w[0].1 > w[1].0) {
        return None;
    }
    let texture_bytes = imgs
        .iter()
        .try_fold(0usize, |a, x| a.checked_add(x.1 - x.0))?;
    // Cheap geometry evidence: contiguous supported accessor extents only.
    // Merged union avoids double-counting aliases. Sparse/strided skipped.
    let mut geo: Vec<(usize, usize)> = Vec::new();
    if tree.has(b"accessors") {
        let accessors = tree.get(b"accessors")?.arr()?;
        if accessors.len() > SPAN_CAP {
            return None;
        }
        for a in accessors {
            if !a.has(b"bufferView") || a.has(b"sparse") {
                continue;
            }
            let w = match a.n(b"componentType") {
                Some(5120 | 5121) => 1usize,
                Some(5122 | 5123) => 2,
                Some(5125 | 5126) => 4,
                _ => continue,
            };
            let c = match a.get(b"type").and_then(J::st) {
                Some(b"SCALAR") => 1usize,
                Some(b"VEC2") => 2,
                Some(b"VEC3") => 3,
                Some(b"VEC4") => 4,
                _ => continue,
            };
            let v = views.get(a.n(b"bufferView")?)?;
            if v.n(b"buffer") != Some(0) || v.has(b"extensions") {
                continue;
            }
            let stride = v.def(b"byteStride", w * c)?;
            if stride != w * c {
                continue;
            }
            let vo = v.def(b"byteOffset", 0)?;
            let vl = v.n(b"byteLength")?;
            let ao = a.def(b"byteOffset", 0)?;
            let n = a.n(b"count")?;
            let len = n.checked_mul(w)?.checked_mul(c)?;
            if len == 0 {
                continue;
            }
            if ao.checked_add(len)? > vl || vo.checked_add(vl)? > blen {
                return None;
            }
            let x = vo.checked_add(ao)?;
            geo.push((x, x.checked_add(len)?));
        }
    }
    geo.sort_unstable();
    let mut j = 0usize;
    for &(a, b) in &geo {
        while j < imgs.len() && imgs[j].1 <= a {
            j += 1
        }
        if j < imgs.len() && imgs[j].0 < b {
            return None;
        }
    }
    let mut geometry_bytes = 0usize;
    let mut end = 0;
    for (a, b) in geo {
        if b > end {
            geometry_bytes = geometry_bytes.checked_add(b - a.max(end))?;
            end = b;
        }
    }
    if texture_bytes.checked_add(geometry_bytes)? > d.len() {
        return None;
    }
    Some(Evidence {
        bytes: d.len(),
        texture_bytes,
        texture_count: imgs.len(),
        geometry_bytes,
    })
}
/// Policy2 conservative selection. Structure thresholds, not proof of
/// compressed-size dominance; ambiguous layouts retain existing comparison.
#[allow(dead_code)]
pub fn recommend(d: &[u8]) -> Choice {
    let Some(e) = evidence(d) else {
        return Choice::Compare;
    };
    recommend_evidence(&e)
}
pub fn recommend_evidence(e: &Evidence) -> Choice {
    if e.bytes < 65536 {
        return Choice::Compare;
    }
    let n = e.bytes as u64;
    let t = e.texture_bytes as u64;
    let g = e.geometry_bytes as u64;
    // Large bounded JPEG/PNG share: splitting opaque texture data away from
    // nontrivial geometry is advantageous in known examples.
    if 100 * t >= 55 * n && 100 * t <= 85 * n && 100 * g >= 10 * n && e.texture_count >= 2 {
        return Choice::Semantic;
    }
    // Geometry-dominated: preserve cross-attribute LZ structure and compare
    // raw vs fast whole-filter route. Unknown/unclassified data stays Compare.
    if 100 * t <= 15 * n && 100 * g >= 50 * n {
        return Choice::Whole;
    }
    Choice::Compare
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid() {
        for d in [vec![], b"glTF".to_vec(), vec![0; 1024]] {
            assert_eq!(recommend(&d), Choice::Compare)
        }
    }
    #[test]
    fn thresholds() {
        let e = Evidence {
            bytes: 1_000_000,
            texture_bytes: 650_000,
            texture_count: 3,
            geometry_bytes: 349_000,
        };
        assert_eq!(recommend_evidence(&e), Choice::Semantic);
        let e = Evidence {
            texture_bytes: 100_000,
            geometry_bytes: 850_000,
            ..e
        };
        assert_eq!(recommend_evidence(&e), Choice::Whole);
        let e = Evidence {
            texture_bytes: 300_000,
            geometry_bytes: 650_000,
            ..e
        };
        assert_eq!(recommend_evidence(&e), Choice::Compare);
    }
}
#[cfg(test)]
mod fixture {
    use super::*;
    fn make(overlap: bool, with_image: bool) -> Vec<u8> {
        let gn = 30000usize;
        let tn = 70000usize;
        let total = gn + if with_image { tn } else { 70000 };
        let go = if overlap { gn - 4 } else { gn }; // image overlaps final geometry word if malformed
        let images = if with_image {
            ",\"images\":[{\"bufferView\":1,\"mimeType\":\"image/jpeg\"},{\"bufferView\":1,\"mimeType\":\"image/jpeg\"}]"
        } else {
            ""
        };
        let views = if with_image {
            format!(",{{\"buffer\":0,\"byteOffset\":{go},\"byteLength\":{tn}}}")
        } else {
            String::new()
        };
        let count = if with_image { gn / 4 } else { total / 4 };
        let gl = if with_image { gn } else { total };
        let json=format!("{{\"buffers\":[{{\"byteLength\":{total}}}],\"bufferViews\":[{{\"buffer\":0,\"byteLength\":{gl}}}{views}],\"accessors\":[{{\"bufferView\":0,\"componentType\":5126,\"count\":{count},\"type\":\"SCALAR\"}}]{images}}}");
        let mut j = json.into_bytes();
        while j.len() % 4 != 0 {
            j.push(b' ')
        }
        let mut bin = vec![0u8; total];
        if with_image {
            bin[go..go + 3].copy_from_slice(&[255, 216, 255]);
            bin[go + tn - 2..go + tn].copy_from_slice(&[255, 217])
        }
        let n = 12 + 8 + j.len() + 8 + bin.len();
        let mut d = b"glTF".to_vec();
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(&(n as u32).to_le_bytes());
        d.extend_from_slice(&(j.len() as u32).to_le_bytes());
        d.extend_from_slice(b"JSON");
        d.extend(j);
        d.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        d.extend_from_slice(b"BIN\0");
        d.extend(bin);
        d
    }
    #[test]
    fn actual_metadata() {
        let d = make(false, true);
        let e = evidence(&d).unwrap();
        assert_eq!(e.texture_bytes, 70000);
        assert_eq!(e.texture_count, 1);
        assert_eq!(e.geometry_bytes, 30000);
        // One image intentionally remains conservative, even with texture majority.
        assert_eq!(recommend(&d), Choice::Compare);
        assert_eq!(recommend(&make(true, true)), Choice::Compare);
        assert!(evidence(&make(true, true)).is_none());
        let w = make(false, false);
        assert_eq!(recommend(&w), Choice::Whole);
        let mut bad = d.clone();
        bad[8] ^= 1;
        assert_eq!(recommend(&bad), Choice::Compare);
    }
}
