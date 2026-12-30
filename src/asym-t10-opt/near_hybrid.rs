use crate::{match9, near};
const HISTORY: usize = 8 << 20;
const OVERHEAD: usize = 8;
// NHR1: all history needed by residual matching, then NRM1. Residual
// streams are prefixed 0=native, 1=LZM9. LZM9 residual receives same tail.
pub fn encode_with<F>(
    data: &[u8],
    history: &[u8],
    best_len: usize,
    mut native: F,
) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if history.is_empty() || best_len <= OVERHEAD {
        return None;
    }
    let h = &history[history.len().saturating_sub(HISTORY)..];
    let z = near::encode_with(data, h, best_len - OVERHEAD, |b| {
        let p = native(b);
        let lim = p.as_ref().map_or(b.len(), |v| v.len());
        let v = if b.len() >= 65536 {
            match9::encode_with_stride_limit(b, h, 8, lim, |q| native(q))
        } else {
            None
        };
        let (mut out, payload) = match v {
            Some(v) => (vec![1], v),
            None => (vec![0], p?),
        };
        out.extend_from_slice(&payload);
        Some(out)
    })?;
    let mut out = Vec::with_capacity(z.len() + OVERHEAD);
    out.extend_from_slice(b"NHR1");
    out.extend_from_slice(&(h.len() as u32).to_le_bytes());
    out.extend_from_slice(&z);
    Some(out)
}
pub fn decode_with<F>(
    encoded: &[u8],
    expected: usize,
    history: &[u8],
    mut native: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&[u8], usize) -> Result<Vec<u8>, String>,
{
    if encoded.len() < 56 || encoded.len() >= expected || &encoded[..4] != b"NHR1" {
        return Err("near hybrid header".into());
    }
    let hn = u32::from_le_bytes(encoded[4..8].try_into().unwrap()) as usize;
    if hn == 0 || hn > HISTORY || hn > history.len() {
        return Err("near hybrid history".into());
    }
    let h = &history[history.len() - hn..];
    near::decode_with(&encoded[8..], expected, h, |b, n| match b.first() {
        Some(0) => native(&b[1..], n),
        Some(1) => match9::decode_with(&b[1..], n, h, |q, k| native(q, k)),
        _ => Err("near hybrid residual tag".into()),
    })
}
