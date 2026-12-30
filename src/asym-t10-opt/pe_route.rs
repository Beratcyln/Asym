//! Validated structural CLR resource routing; no new wire.
fn le16(d: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn le32(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?) as usize)
}
/// A validated CLR resource directory covers at least half the actual file.
/// This is a semantic routing hint, not a size theorem. No name heuristic.
pub fn resource_heavy(d: &[u8]) -> bool {
    fn check(d: &[u8]) -> Option<bool> {
        if d.get(..2)? != b"MZ" {
            return None;
        }
        let p = le32(d, 60)?;
        if p < 64 || d.get(p..p.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let machine = le16(d, p + 4)?;
        let count = le16(d, p + 6)?;
        let opt = le16(d, p + 20)?;
        let o = p.checked_add(24)?;
        if count == 0 || count > 96 {
            return None;
        }
        let (dd, nd) = match (machine, le16(d, o)?) {
            (0x14c, 0x10b) => (96, 92),
            (0x8664, 0x20b) => (112, 108),
            _ => return None,
        };
        if opt < dd + 15 * 8 || le32(d, o + nd)? < 15 {
            return None;
        }
        let clr = le32(d, o + dd + 14 * 8)?;
        let cs = le32(d, o + dd + 14 * 8 + 4)?;
        if clr == 0 || cs < 72 {
            return None;
        }
        let tab = o.checked_add(opt)?;
        let end = tab.checked_add(count * 40)?;
        if end > d.len() {
            return None;
        }
        let map = |r: usize, n: usize| -> Option<usize> {
            for i in 0..count {
                let q = tab + i * 40;
                let va = le32(d, q + 12)?;
                let rs = le32(d, q + 16)?;
                let off = le32(d, q + 20)?;
                if off < end || off > d.len() || rs > d.len() - off {
                    continue;
                }
                if r >= va && r - va <= rs && n <= rs - (r - va) {
                    return Some(off + r - va);
                }
            }
            None
        };
        let c = map(clr, 72)?;
        let r = le32(d, c + 24)?;
        let n = le32(d, c + 28)?;
        if n < d.len() / 2 || r == 0 {
            return Some(false);
        }
        map(r, n)?;
        Some(true)
    }
    check(d) == Some(true)
}
