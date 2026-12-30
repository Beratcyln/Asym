use crate::match9;
const CAP: usize = 16 << 20;
const HEADER: usize = 8;
// CAS1: transform length + LZM9 (local dictionary only). Type is outer record.
pub fn encode<F>(transformed: &[u8], limit: usize, stride: usize, residual: F) -> Option<Vec<u8>>
where
    F: FnMut(&[u8]) -> Option<Vec<u8>>,
{
    if transformed.len() < 65536 || transformed.len() > CAP || limit <= HEADER {
        return None;
    }
    let p = match9::encode_with_stride_limit(transformed, &[], stride, limit - HEADER, residual)?;
    let mut out = Vec::with_capacity(HEADER + p.len());
    out.extend_from_slice(b"CAS1");
    out.extend_from_slice(&(transformed.len() as u32).to_le_bytes());
    out.extend_from_slice(&p);
    if out.len() < limit {
        Some(out)
    } else {
        None
    }
}
pub fn decode<F>(encoded: &[u8], mut residual: F) -> Result<Vec<u8>, String>
where
    F: FnMut(&[u8], usize) -> Result<Vec<u8>, String>,
{
    if encoded.len() < HEADER + match9::HEADER || &encoded[..4] != b"CAS1" {
        return Err("cascade header".into());
    }
    let len = u32::from_le_bytes(encoded[4..8].try_into().unwrap()) as usize;
    if len < 65536 || len > CAP || encoded.len() - HEADER >= len {
        return Err("cascade length".into());
    }
    match9::decode_with(&encoded[HEADER..], len, &[], |x, n| residual(x, n))
}
