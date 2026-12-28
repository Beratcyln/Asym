// ZPD1: reversible, bounded solid token recompression of existing Deflate ZIPs.
// Preserves every original header, central directory, comment, extra field,
// Deflate codebook and token bit; encrypted/data-descriptor/ZIP64/spanned
// geometry is rejected. Unsupported individual streams remain byte-exact.
use crate::{image,png,ultra};
type R<T>=Result<T,String>;
const CAP:usize=16<<20;
const SUM:usize=64<<20;
const N:usize=10;
const HDR:usize=16+9*N;
const LOCAL:&[u8]=b"PK\x03\x04";
const CEN:&[u8]=b"PK\x01\x02";
const END:&[u8]=b"PK\x05\x06";
fn u16le(d:&[u8],p:usize)->Option<usize>{Some(u16::from_le_bytes(d.get(p..p.checked_add(2)?)?.try_into().ok()?)as usize)}
fn u32le(d:&[u8],p:usize)->Option<usize>{Some(u32::from_le_bytes(d.get(p..p.checked_add(4)?)?.try_into().ok()?)as usize)}
fn put(d:&mut[u8],p:usize,n:usize){d[p..p+4].copy_from_slice(&(n as u32).to_le_bytes())}
fn var(d:&mut Vec<u8>,mut n:usize){while n>=128{d.push((n as u8)|128);n>>=7}d.push(n as u8)}
fn take<'a>(d:&'a[u8],p:&mut usize,n:usize)->Option<&'a[u8]>{let end=p.checked_add(n)?;let s=d.get(*p..end)?;*p=end;Some(s)}
fn rv(d:&[u8],p:&mut usize)->Option<usize>{let mut n=0usize;for i in 0..5{let b=*take(d,p,1)?.first()?;if i==4&&b>15{return None}n|=((b&127)as usize)<<(7*i);if b<128{return Some(n)}}None}
#[derive(Clone,Copy)]
struct Member{offset:usize,body:usize,end:usize,raw:usize,method:usize}
fn flags_ok(flags:usize,method:usize)->bool{match method{0=>flags&!0x800==0,8=>flags&!0x806==0,_=>false}}
fn zip64_extra(extra:&[u8])->Option<bool>{let mut p=0;while p+4<=extra.len(){let id=u16le(extra,p)?;let n=u16le(extra,p+2)?;let Some(e)=p.checked_add(4+n)else{return Some(false)};if e>extra.len(){return Some(false)}if id==1{return Some(true)}p=e}Some(false)}
#[allow(dead_code)]
fn plan(d:&[u8])->Option<(Vec<Member>,usize,usize)>{plan_lim(d,CAP,8192,128<<20)}
fn plan_lim(d:&[u8],cap:usize,max_n:usize,max_raw:usize)->Option<(Vec<Member>,usize,usize)>{
 if !d.starts_with(LOCAL)||d.len()<22||d.len()>cap{return None}
 let ep=(d.len().saturating_sub(65557)..=d.len()-22).rev().find(|&p|d.get(p..p+4)==Some(END)&&u16le(d,p+20).is_some_and(|n|p+22+n==d.len()))?;
 let n=u16le(d,ep+10)?;if n==0||n>max_n||u16le(d,ep+4)?!=0||u16le(d,ep+6)?!=0||u16le(d,ep+8)?!=n{return None}
 let co=u32le(d,ep+16)?;let cs=u32le(d,ep+12)?;if co.checked_add(cs)?!=ep{return None}
 let mut p=co;let mut members=Vec::with_capacity(n);let mut rawtotal=0usize;
 for _ in 0..n{
  if p.checked_add(46)?>ep||d.get(p..p+4)!=Some(CEN){return None}
  let flags=u16le(d,p+8)?;let method=u16le(d,p+10)?;if !flags_ok(flags,method)||u16le(d,p+34)?!=0{return None}
  let crc=u32le(d,p+16)?;let comp=u32le(d,p+20)?;let raw=u32le(d,p+24)?;let name=u16le(d,p+28)?;let extra=u16le(d,p+30)?;let comment=u16le(d,p+32)?;let o=u32le(d,p+42)?;
  if raw==u32::MAX as usize||comp==u32::MAX as usize||o==u32::MAX as usize||method==0&&comp!=raw{return None}
  rawtotal=rawtotal.checked_add(raw)?;if rawtotal>max_raw{return None}
  let cent_name=d.get(p+46..p+46+name)?;let cent_extra=d.get(p+46+name..p+46+name+extra)?;if zip64_extra(cent_extra)?{return None}
  if o.checked_add(30)?>co||d.get(o..o+4)!=Some(LOCAL)||u16le(d,o+6)?!=flags||u16le(d,o+8)?!=method||u32le(d,o+14)?!=crc||u32le(d,o+18)?!=comp||u32le(d,o+22)?!=raw{return None}
  let ln=u16le(d,o+26)?;let lx=u16le(d,o+28)?;let body=o.checked_add(30+ln+lx)?;if ln!=name||body>co||d.get(o+30..o+30+ln)?!=cent_name||zip64_extra(d.get(o+30+ln..body)?)?{return None}
  let end=body.checked_add(comp)?;if end>co{return None}members.push(Member{offset:o,body,end,raw,method});
  p=p.checked_add(46+name+extra+comment)?;if p>ep{return None}
 }
 if p!=ep{return None}members.sort_unstable_by_key(|m|m.offset);let mut off=0;for m in &members{if m.offset!=off{return None}off=m.end}if off>co{return None}
 Some((members,off,co))
}
fn tokenize(d:&[u8])->Option<[Vec<u8>;N]>{tokenize_lim(d,CAP,SUM,8192,128<<20)}
fn tokenize_lim(d:&[u8],cap:usize,sum_cap:usize,max_n:usize,max_raw:usize)->Option<[Vec<u8>;N]>{
 let (members,tail_off,_co)=plan_lim(d,cap,max_n,max_raw)?;let mut s:[Vec<u8>;N]=std::array::from_fn(|_|Vec::new());var(&mut s[0],members.len());
 for m in members{
  let len=m.end-m.body;var(&mut s[0],m.body-m.offset);var(&mut s[0],len);var(&mut s[0],m.raw);s[1].extend_from_slice(&d[m.offset..m.body]);
  let body=&d[m.body..m.end];
  let candidate=if m.method==8&&len>=64{png::raw_deflate_tokens_lim(body,cap,max_raw,sum_cap).filter(|(_,raw)|*raw==m.raw)}else{None};
  if let Some((t,_))=candidate{ s[0].push(1);s[0].extend_from_slice(&t[1][6..8]);for i in 2..9{var(&mut s[0],t[i].len());s[i+1].extend_from_slice(&t[i]);}}
  else{s[0].push(0);s[2].extend_from_slice(body);}
  if s.iter().any(|c|c.len()>cap)||s.iter().map(Vec::len).sum::<usize>()>sum_cap{return None}
 }
 s[1].extend_from_slice(&d[tail_off..]);if s[1].len()>cap{return None}Some(s)
}
fn untoken(s:&[Vec<u8>;N],expected:usize)->Option<Vec<u8>>{untoken_lim(s,expected,CAP,8192,128<<20)}
fn untoken_lim(s:&[Vec<u8>;N],expected:usize,cap:usize,max_n:usize,max_raw:usize)->Option<Vec<u8>>{
 let mut pos=[0usize;N];let mut out=Vec::with_capacity(expected);let n=rv(&s[0],&mut pos[0])?;if n==0||n>max_n{return None}
 for _ in 0..n{
  let h=rv(&s[0],&mut pos[0])?;let len=rv(&s[0],&mut pos[0])?;let raw=rv(&s[0],&mut pos[0])?;
  if h<30||h.checked_add(len)?>expected.checked_sub(out.len())?{return None}let header=take(&s[1],&mut pos[1],h)?;if !header.starts_with(LOCAL)||u32le(header,18)!=Some(len)||u32le(header,22)!=Some(raw)||30+u16le(header,26)?+u16le(header,28)?!=h{return None}
  out.extend_from_slice(header);let mode=take(&s[0],&mut pos[0],1)?[0];
  match mode{0=>out.extend_from_slice(take(&s[2],&mut pos[2],len)?),1=>{
   if u16le(header,8)?!=8{return None}let mut z=[0u8;8];z[6..].copy_from_slice(take(&s[0],&mut pos[0],2)?);
   let mut refs:[&[u8];9]=[&[];9];refs[1]=&z;
   for i in 2..9{let sz=rv(&s[0],&mut pos[0])?;refs[i]=take(&s[i+1],&mut pos[i+1],sz)?;}
   let (v,uncompressed)=png::raw_deflate_untoken_lim(&refs,len,max_raw)?;if v.len()!=len||uncompressed!=raw{return None}out.extend_from_slice(&v);
  },_=>return None}
 }
 if pos[0]!=s[0].len()||(2..N).any(|i|pos[i]!=s[i].len()){return None}
 let t=&s[1][pos[1]..];if out.len().checked_add(t.len())?!=expected{return None}out.extend_from_slice(t);plan_lim(&out,cap,max_n,max_raw)?;Some(out)
}
pub fn enabled(d:&[u8])->bool{d.starts_with(LOCAL)&&std::env::var_os("ASYM_R_ZIP").is_some_and(|v|v=="1")}
pub fn encode(d:&[u8])->Option<Vec<u8>>{
 if d.len()<32768||d.len()>CAP{return None}
 let s=tokenize(d)?;let mut out=vec![0u8;HDR];out[..4].copy_from_slice(b"ZPD1");put(&mut out,4,d.len());put(&mut out,8,image::crc(d)as usize);
 for (i,x) in s.iter().enumerate(){
  let mut best=ultra::encode_mode(x,2).map(|q|(1u8,q));
  if i>=4&&x.len()>=64{
   if let Some(q)=image::rans_encode(x,i<8){if best.as_ref().map_or(true,|(_,v)|q.len()<v.len()){best=Some((2,q))}}
  }
  let p=16+9*i;put(&mut out,p+1,x.len());let b=if let Some((k,v))=&best{out[p]=*k;v}else{x};put(&mut out,p+5,b.len());out.extend_from_slice(b);
  if out.len()>=d.len(){return None}
 }
 let crc=image::crc(&out[HDR..]);put(&mut out,12,crc as usize);Some(out)
}
pub fn decode(d:&[u8],expected:usize)->R<Vec<u8>>{
 if expected<32768||expected>CAP||d.len()<HDR||d.len()>=expected||d.get(..4)!=Some(b"ZPD1")||u32le(d,4)!=Some(expected)||u32le(d,12)!=Some(image::crc(&d[HDR..])as usize){return Err("ZPD1 header/checksum".into())}
 let mut s:[Vec<u8>;N]=std::array::from_fn(|_|Vec::new());let mut pos=HDR;let mut sum=0usize;
 for i in 0..N{let p=16+9*i;let raw=u32le(d,p+1).ok_or("ZPD1 raw size")?;let z=u32le(d,p+5).ok_or("ZPD1 stored size")?;sum=sum.checked_add(raw).ok_or("ZPD1 total")?;if raw>CAP||sum>SUM||z>raw||z>d.len()-pos{return Err("ZPD1 bounds".into())}
 let b=&d[pos..pos+z];pos+=z;s[i]=match d[p]{0 if z==raw=>b.to_vec(),1 if z<raw=>ultra::decode(b,raw)?,2 if z<raw=>image::rans_decode(b,raw)?,_=>return Err("ZPD1 channel".into())};}
 if pos!=d.len(){return Err("ZPD1 tail".into())}let out=untoken(&s,expected).ok_or("ZPD1 reconstruction")?;if u32le(d,8)!=Some(image::crc(&out)as usize){return Err("ZPD1 content CRC".into())}Ok(out)
}

// ZPD2 + ZPD3: Large ZIP/APK/DOCX/XLSX/EPUB/JAR (up to 128 MiB) parallel bit-exact lossless recompressor for mode=17.
// ZPD3 additionally recompresses uncompressed (STORE, method=0) embedded JPEG and PNG assets in parallel via own JPR1/PNG1 codecs,
// and in Balanced mode keeps already-Deflate members verbatim for 4-5x faster unpack while compressing STORE assets + headers!
pub const MAGIC2: &[u8; 4] = b"ZPD2";
pub const MAGIC3: &[u8; 4] = b"ZPD3";
const ZPD2_MAX_FILE: usize = 128 << 20;
const ZPD2_MAX_SUM: usize = 512 << 20;
const ZPD2_MAX_N: usize = 32768;
const ZPD2_MAX_RAW: usize = 512 << 20;

pub fn pack_zip3(
 d: &[u8],
 workers: usize,
 lean: &crate::codec::Codec,
 full: &crate::codec::Codec,
 strong: bool,
 gate: Option<i32>,
) -> Option<Vec<u8>> {
 if d.len() < 65536 || d.len() > ZPD2_MAX_FILE || !d.starts_with(LOCAL) { return None; }
 let (members, tail_off, _co) = plan_lim(d, ZPD2_MAX_FILE, ZPD2_MAX_N, ZPD2_MAX_RAW)?;
 let fast = std::env::var_os("ASYM_FAST_BWT").is_some() || std::env::var_os("ASYM_PEB2_FAST_BWT").is_some();

 // Classify each member:
 // mode 0: raw STORE/other data -> stream s[2] (compressed via BWT/LZM!)
 // mode 1: Deflate re-tokenized -> channels s[3..10] (only in Max mode or when tiny/beneficial)
 // mode 2: STORE embedded JPEG -> parallel JPR1/JPP1 media slot
 // mode 3: STORE embedded PNG -> parallel PNG1 media slot
 // mode 4: verbatim already-Deflate bytes -> kept raw (0 decode overhead!)
 let mut s: [Vec<u8>; N] = std::array::from_fn(|_| Vec::new());
 var(&mut s[0], members.len());
 let mut media_jobs: Vec<(usize, usize, u8)> = Vec::new(); // (offset, len, kind: 2=JPG, 3=PNG)
 let mut verb_ranges: Vec<(usize, usize)> = Vec::new();

 for m in &members {
  let len = m.end - m.body;
  var(&mut s[0], m.body - m.offset);
  var(&mut s[0], len);
  var(&mut s[0], m.raw);
  s[1].extend_from_slice(&d[m.offset..m.body]);
  let body = &d[m.body..m.end];
  if m.method == 0 && len >= 4096 && len <= (16 << 20) && body.starts_with(b"\xff\xd8\xff") {
   s[0].push(2);
   media_jobs.push((m.body, len, 2));
  } else if m.method == 0 && len >= 4096 && len <= (16 << 20) && body.starts_with(b"\x89PNG\r\n\x1a\n") {
   s[0].push(3);
   media_jobs.push((m.body, len, 3));
  } else if m.method == 8 {
   if !fast && len >= 64 {
    if let Some((t, raw_out)) = png::raw_deflate_tokens_lim(body, ZPD2_MAX_FILE, ZPD2_MAX_RAW, ZPD2_MAX_SUM) {
     if raw_out == m.raw {
      s[0].push(1);
      s[0].extend_from_slice(&t[1][6..8]);
      for i in 2..9 {
       var(&mut s[0], t[i].len());
       s[i + 1].extend_from_slice(&t[i]);
      }
      if s.iter().any(|c| c.len() > ZPD2_MAX_FILE) || s.iter().map(Vec::len).sum::<usize>() > ZPD2_MAX_SUM { return None; }
      continue;
     }
    }
   }
   // Already-Deflate bytes: store verbatim (zero wasted re-deflate on unpack!)
   s[0].push(4);
   verb_ranges.push((m.body, len));
  } else {
   s[0].push(0);
   s[2].extend_from_slice(body);
  }
  if s.iter().any(|c| c.len() > ZPD2_MAX_FILE) || s.iter().map(Vec::len).sum::<usize>() > ZPD2_MAX_SUM { return None; }
 }
 s[1].extend_from_slice(&d[tail_off..]);
 if s[1].len() > ZPD2_MAX_FILE { return None; }

 // Build channel chunk jobs + media jobs in ONE parallel pool!
 let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
 for l in 0..N {
  let len = s[l].len();
  if len == 0 { continue; }
  let nblk = len.div_ceil(16 << 20);
  let mut off = 0usize;
  for bi in 0..nblk {
   let rem = len - off;
   let left = nblk - bi;
   let ch = if left == 1 { rem } else { (rem + left - 1) / left };
   jobs.push((l, off, ch));
   off += ch;
  }
 }
 let nj = jobs.len();
 let nm = media_jobs.len();
 let total_work = nj + nm;
 let ch_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
 let med_res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
 let next_i = std::sync::atomic::AtomicUsize::new(0);
 let nthreads = workers.max(1).min(total_work.max(1));

 std::thread::scope(|sc| {
  let mut hs = Vec::with_capacity(nthreads);
  for _ in 0..nthreads {
   let jref = &jobs; let mref = &media_jobs; let sref = &s;
   let cref = &ch_res; let oref = &med_res; let nxt = &next_i;
   hs.push(sc.spawn(move || {
    loop {
     let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
     if wi >= total_work { break; }
     if wi < nm {
      let (off, len, kind) = mref[wi];
      let sl = &d[off..off + len];
      let mut best_m = 0u8;
      let mut best = sl.to_vec();
      if kind == 2 {
       if let Some(z) = image::encode_mode(sl, 2).or_else(|| image::encode_progressive(sl)) {
        if z.len() < best.len() { best_m = 1; best = z; }
       }
      } else if kind == 3 {
       if let Some(z) = png::encode(sl) {
        if z.len() < best.len() { best_m = 2; best = z; }
       }
      }
      *oref[wi].lock().unwrap() = Some((best_m, best));
     } else {
      let ji = wi - nm;
      let (lid, off, len) = jref[ji];
      let sl = &sref[lid][off..off + len];
      let mut best_m = 0u8;
      let mut best = sl.to_vec();
      let nv_res = if fast {
       lean.pack_r12(sl)
      } else if lid <= 6 {
       lean.pack_bwt(sl)
      } else {
       lean.pack(full, sl, strong, gate)
      };
      if let Ok(nv) = nv_res {
       if nv.len() < best.len() { best_m = 2; best = nv; }
      }
      *cref[ji].lock().unwrap() = Some((best_m, best));
     }
    }
   }));
  }
  for h in hs { let _ = h.join(); }
 });

 let mut out = Vec::with_capacity(d.len());
 out.extend_from_slice(MAGIC3);
 out.extend_from_slice(&(d.len() as u32).to_le_bytes());
 out.extend_from_slice(&image::crc(d).to_le_bytes());
 for l in 0..N { out.extend_from_slice(&(s[l].len() as u32).to_le_bytes()); }
 out.extend_from_slice(&(nj as u32).to_le_bytes());
 for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
  let (m, bytes) = ch_res[ji].lock().unwrap().take()?;
  out.push(lid as u8);
  out.extend_from_slice(&(off as u32).to_le_bytes());
  out.extend_from_slice(&(len as u32).to_le_bytes());
  out.push(m);
  out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
  out.extend_from_slice(&bytes);
 }
 out.extend_from_slice(&(nm as u32).to_le_bytes());
 for (mi, &(_, len, _)) in media_jobs.iter().enumerate() {
  let (m, bytes) = med_res[mi].lock().unwrap().take()?;
  out.extend_from_slice(&(len as u32).to_le_bytes());
  out.push(m);
  out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
  out.extend_from_slice(&bytes);
 }
 out.extend_from_slice(&(verb_ranges.len() as u32).to_le_bytes());
 for &(vo, vl) in &verb_ranges {
  out.extend_from_slice(&(vl as u32).to_le_bytes());
  out.extend_from_slice(&d[vo..vo + vl]);
 }
 if out.len() >= d.len() { return None; }
 Some(out)
}

pub fn unpack_zip3(b: &[u8], expected: usize, workers: usize, lean: &crate::codec::Codec) -> R<Vec<u8>> {
 let hdr = 12 + N * 4 + 4;
 if b.len() < hdr || &b[..4] != MAGIC3 || expected < 65536 || expected > ZPD2_MAX_FILE { return Err("ZPD3 header".into()); }
 if u32le(b, 4) != Some(expected) { return Err("ZPD3 len".into()); }
 let want_crc = u32le(b, 8).ok_or("ZPD3 crc")? as u32;
 let mut pos = 12usize;
 let mut lens = [0usize; N];
 let mut sum = 0usize;
 for l in 0..N {
  lens[l] = u32le(b, pos).ok_or("ZPD3 llen")?;
  pos += 4;
  sum = sum.checked_add(lens[l]).ok_or("ZPD3 ovf")?;
  if lens[l] > ZPD2_MAX_FILE || sum > ZPD2_MAX_SUM { return Err("ZPD3 cap".into()); }
 }
 let nj = u32le(b, pos).ok_or("ZPD3 nj")?;
 pos += 4;
 if nj > 4096 { return Err("ZPD3 nj cap".into()); }
 let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
 for _ in 0..nj {
  if pos + 14 > b.len() { return Err("ZPD3 jhdr trunc".into()); }
  let lid = b[pos] as usize;
  let off = u32le(b, pos + 1).ok_or("ZPD3 off")?;
  let rl = u32le(b, pos + 5).ok_or("ZPD3 rl")?;
  let m = b[pos + 9];
  let cl = u32le(b, pos + 10).ok_or("ZPD3 cl")?;
  pos += 14;
  if lid >= N || rl > (16 << 20) || off.checked_add(rl).map_or(true, |e| e > lens[lid]) || pos + cl > b.len() || (m != 0 && m != 2) {
   return Err("ZPD3 jbounds".into());
  }
  specs.push((lid, off, rl, m, &b[pos..pos + cl]));
  pos += cl;
 }
 if pos + 4 > b.len() { return Err("ZPD3 nm trunc".into()); }
 let nm = u32le(b, pos).ok_or("ZPD3 nm")?;
 pos += 4;
 if nm > ZPD2_MAX_N { return Err("ZPD3 nm cap".into()); }
 let mut mspecs: Vec<(usize, u8, &[u8])> = Vec::with_capacity(nm);
 for _ in 0..nm {
  if pos + 9 > b.len() { return Err("ZPD3 mhdr trunc".into()); }
  let rl = u32le(b, pos).ok_or("ZPD3 mrl")?;
  let m = b[pos + 4];
  let cl = u32le(b, pos + 5).ok_or("ZPD3 mcl")?;
  pos += 9;
  if rl > (16 << 20) || pos + cl > b.len() || m > 2 { return Err("ZPD3 mbounds".into()); }
  mspecs.push((rl, m, &b[pos..pos + cl]));
  pos += cl;
 }
 if pos + 4 > b.len() { return Err("ZPD3 nv trunc".into()); }
 let nv = u32le(b, pos).ok_or("ZPD3 nv")?;
 pos += 4;
 if nv > ZPD2_MAX_N { return Err("ZPD3 nv cap".into()); }
 let mut vspecs: Vec<&[u8]> = Vec::with_capacity(nv);
 for _ in 0..nv {
  if pos + 4 > b.len() { return Err("ZPD3 vhdr trunc".into()); }
  let vl = u32le(b, pos).ok_or("ZPD3 vl")?;
  pos += 4;
  if pos + vl > b.len() { return Err("ZPD3 vbounds".into()); }
  vspecs.push(&b[pos..pos + vl]);
  pos += vl;
 }
 if pos != b.len() { return Err("ZPD3 trailing".into()); }

 // Decode channel chunks and embedded JPEG/PNG media in parallel!
 let total_work = nj + nm;
 let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
 let mdec: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..nm).map(|_| std::sync::Mutex::new(None)).collect();
 let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
 let next_i = std::sync::atomic::AtomicUsize::new(0);
 let nthreads = workers.max(1).min(total_work.max(1));
 std::thread::scope(|sc| {
  let mut hs = Vec::with_capacity(nthreads);
  for _ in 0..nthreads {
   let sref = &specs; let mref = &mspecs; let dref = &dec; let mdref = &mdec; let er = &err_slot; let nxt = &next_i;
   hs.push(sc.spawn(move || {
    loop {
     if er.lock().unwrap().is_some() { break; }
     let wi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
     if wi >= total_work { break; }
     if wi < nj {
      let (_, _, rl, m, comp) = sref[wi];
      let r = if m == 0 {
       if comp.len() == rl { Ok(comp.to_vec()) } else { Err("ZPD3 raw len".into()) }
      } else {
       lean.decode(comp, rl)
      };
      match r {
       Ok(v) if v.len() == rl => { *dref[wi].lock().unwrap() = Some(v); }
       Ok(_) => { *er.lock().unwrap() = Some("ZPD3 dec len".into()); }
       Err(e) => { *er.lock().unwrap() = Some(e); }
      }
     } else {
      let mi = wi - nj;
      let (rl, m, comp) = mref[mi];
      let r = match m {
       0 => if comp.len() == rl { Ok(comp.to_vec()) } else { Err("ZPD3 mraw len".into()) },
       1 => image::decode(comp, rl),
       2 => png::decode(comp, rl),
       _ => Err("ZPD3 mmode".into()),
      };
      match r {
       Ok(v) if v.len() == rl => { *mdref[mi].lock().unwrap() = Some(v); }
       Ok(_) => { *er.lock().unwrap() = Some("ZPD3 mdec len".into()); }
       Err(e) => { *er.lock().unwrap() = Some(e); }
      }
     }
    }
   }));
  }
  for h in hs { let _ = h.join(); }
 });
 if let Some(e) = err_slot.into_inner().unwrap() { return Err(e); }

 let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lens[l]]);
 let mut cov = [0usize; N];
 for (idx, &(lid, off, rl, _, _)) in specs.iter().enumerate() {
  let v = dec[idx].lock().unwrap().take().ok_or("ZPD3 missing chunk")?;
  s[lid][off..off + rl].copy_from_slice(&v);
  cov[lid] += rl;
 }
 for l in 0..N { if cov[l] != lens[l] { return Err("ZPD3 coverage".into()); } }

 // Reconstruct exact ZIP/APK bytes
 let mut cpos = [0usize; N];
 let mut out = Vec::with_capacity(expected);
 let n = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 n")?;
 if n == 0 || n > ZPD2_MAX_N { return Err("ZPD3 n cap".into()); }
 let mut mi = 0usize;
 let mut vi = 0usize;
 for _ in 0..n {
  let h = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 h")?;
  let len = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 mlen")?;
  let raw = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 mraw")?;
  if h < 30 || h.checked_add(len).map_or(true, |x| x > expected.saturating_sub(out.len())) { return Err("ZPD3 bounds".into()); }
  let header = take(&s[1], &mut cpos[1], h).ok_or("ZPD3 hdr")?;
  if !header.starts_with(LOCAL) || u32le(header, 18) != Some(len) || u32le(header, 22) != Some(raw) { return Err("ZPD3 lhdr".into()); }
  out.extend_from_slice(header);
  let mode = take(&s[0], &mut cpos[0], 1).ok_or("ZPD3 mode")?[0];
  match mode {
   0 => out.extend_from_slice(take(&s[2], &mut cpos[2], len).ok_or("ZPD3 store")?),
   1 => {
    if u16le(header, 8) != Some(8) { return Err("ZPD3 defl method".into()); }
    let mut z = [0u8; 8];
    z[6..].copy_from_slice(take(&s[0], &mut cpos[0], 2).ok_or("ZPD3 pad")?);
    let mut refs: [&[u8]; 9] = [&[]; 9];
    refs[1] = &z;
    for i in 2..9 {
     let sz = rv(&s[0], &mut cpos[0]).ok_or("ZPD3 tsz")?;
     refs[i] = take(&s[i + 1], &mut cpos[i + 1], sz).ok_or("ZPD3 tdata")?;
    }
    let (v, uncomp) = png::raw_deflate_untoken_lim(&refs, len, ZPD2_MAX_RAW).ok_or("ZPD3 untoken")?;
    if v.len() != len || uncomp != raw { return Err("ZPD3 defl len".into()); }
    out.extend_from_slice(&v);
   }
   2 | 3 => {
    let mv = mdec.get(mi).and_then(|x| x.lock().unwrap().take()).ok_or("ZPD3 media missing")?;
    mi += 1;
    if mv.len() != len { return Err("ZPD3 media len".into()); }
    out.extend_from_slice(&mv);
   }
   4 => {
    let vb = *vspecs.get(vi).ok_or("ZPD3 verb missing")?;
    vi += 1;
    if vb.len() != len { return Err("ZPD3 verb len".into()); }
    out.extend_from_slice(vb);
   }
   _ => return Err("ZPD3 bad mode".into()),
  }
 }
 if cpos[0] != s[0].len() || (2..N).any(|i| cpos[i] != s[i].len()) || mi != nm || vi != nv {
  return Err("ZPD3 channel terminal".into());
 }
 let tail = &s[1][cpos[1]..];
 if out.len() + tail.len() != expected { return Err("ZPD3 tail len".into()); }
 out.extend_from_slice(tail);
 if image::crc(&out) != want_crc { return Err("ZPD3 CRC mismatch".into()); }
 Ok(out)
}

#[allow(dead_code)]
pub fn pack_zip2(
 d: &[u8],
 workers: usize,
 lean: &crate::codec::Codec,
 full: &crate::codec::Codec,
 strong: bool,
 gate: Option<i32>,
) -> Option<Vec<u8>> {
 if d.len() < 65536 || d.len() > ZPD2_MAX_FILE || !d.starts_with(LOCAL) { return None; }
 let s = tokenize_lim(d, ZPD2_MAX_FILE, ZPD2_MAX_SUM, ZPD2_MAX_N, ZPD2_MAX_RAW)?;
 let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
 for l in 0..N {
  let len = s[l].len();
  if len == 0 { continue; }
  let nblk = len.div_ceil(16 << 20);
  let mut off = 0usize;
  for bi in 0..nblk {
   let rem = len - off;
   let left = nblk - bi;
   let ch = if left == 1 { rem } else { (rem + left - 1) / left };
   jobs.push((l, off, ch));
   off += ch;
  }
 }
 let mut order: Vec<usize> = (0..jobs.len()).collect();
 order.sort_by(|&a, &b| jobs[b].2.cmp(&jobs[a].2));
 let next_i = std::sync::atomic::AtomicUsize::new(0);
 let res: Vec<std::sync::Mutex<Option<(u8, Vec<u8>)>>> = (0..jobs.len()).map(|_| std::sync::Mutex::new(None)).collect();
 let nthreads = workers.max(1).min(jobs.len().max(1));
 std::thread::scope(|sc| {
  let mut hs = Vec::with_capacity(nthreads);
  for _ in 0..nthreads {
   let jref = &jobs; let oref = &order; let sref = &s; let nxt = &next_i; let rref = &res;
   hs.push(sc.spawn(move || {
    loop {
     let oi = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
     if oi >= oref.len() { break; }
     let ji = oref[oi];
     let (lid, off, len) = jref[ji];
     let sl = &sref[lid][off..off + len];
     let mut best_m = 0u8;
     let mut best = sl.to_vec();
     let nv_res = if lid <= 6 { lean.pack_bwt(sl) } else { lean.pack(full, sl, strong, gate) };
     if let Ok(nv) = nv_res {
      if nv.len() < best.len() { best_m = 2; best = nv; }
     }
     *rref[ji].lock().unwrap() = Some((best_m, best));
    }
   }));
  }
  for h in hs { let _ = h.join(); }
 });
 let mut out = Vec::with_capacity(d.len() * 3 / 4);
 out.extend_from_slice(MAGIC2);
 out.extend_from_slice(&(d.len() as u32).to_le_bytes());
 out.extend_from_slice(&image::crc(d).to_le_bytes());
 for l in 0..N { out.extend_from_slice(&(s[l].len() as u32).to_le_bytes()); }
 out.extend_from_slice(&(jobs.len() as u32).to_le_bytes());
 for (ji, &(lid, off, len)) in jobs.iter().enumerate() {
  let (m, bytes) = res[ji].lock().unwrap().take()?;
  out.push(lid as u8);
  out.extend_from_slice(&(off as u32).to_le_bytes());
  out.extend_from_slice(&(len as u32).to_le_bytes());
  out.push(m);
  out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
  out.extend_from_slice(&bytes);
  if out.len() >= d.len() { return None; }
 }
 Some(out)
}

pub fn unpack_zip2(b: &[u8], expected: usize, workers: usize, lean: &crate::codec::Codec) -> R<Vec<u8>> {
 let hdr = 12 + N * 4 + 4;
 if b.len() < hdr || &b[..4] != MAGIC2 || expected < 65536 || expected > ZPD2_MAX_FILE { return Err("ZPD2 header".into()); }
 if u32le(b, 4) != Some(expected) { return Err("ZPD2 len".into()); }
 let want_crc = u32le(b, 8).ok_or("ZPD2 crc")? as u32;
 let mut pos = 12usize;
 let mut lens = [0usize; N];
 let mut sum = 0usize;
 for l in 0..N {
  lens[l] = u32le(b, pos).ok_or("ZPD2 llen")?;
  pos += 4;
  sum = sum.checked_add(lens[l]).ok_or("ZPD2 ovf")?;
  if lens[l] > ZPD2_MAX_FILE || sum > ZPD2_MAX_SUM { return Err("ZPD2 cap".into()); }
 }
 let nj = u32le(b, pos).ok_or("ZPD2 nj")?;
 pos += 4;
 if nj > 4096 { return Err("ZPD2 nj cap".into()); }
 let mut specs: Vec<(usize, usize, usize, u8, &[u8])> = Vec::with_capacity(nj);
 for _ in 0..nj {
  if pos + 14 > b.len() { return Err("ZPD2 jhdr trunc".into()); }
  let lid = b[pos] as usize;
  let off = u32le(b, pos + 1).ok_or("ZPD2 off")?;
  let rl = u32le(b, pos + 5).ok_or("ZPD2 rl")?;
  let m = b[pos + 9];
  let cl = u32le(b, pos + 10).ok_or("ZPD2 cl")?;
  pos += 14;
  if lid >= N || rl > (16 << 20) || off.checked_add(rl).map_or(true, |e| e > lens[lid]) || pos + cl > b.len() || (m != 0 && m != 2) {
   return Err("ZPD2 jbounds".into());
  }
  specs.push((lid, off, rl, m, &b[pos..pos + cl]));
  pos += cl;
 }
 if pos != b.len() { return Err("ZPD2 trailing".into()); }
 let dec: Vec<std::sync::Mutex<Option<Vec<u8>>>> = (0..nj).map(|_| std::sync::Mutex::new(None)).collect();
 let err_slot: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
 let next_i = std::sync::atomic::AtomicUsize::new(0);
 let nthreads = workers.max(1).min(nj.max(1));
 std::thread::scope(|sc| {
  let mut hs = Vec::with_capacity(nthreads);
  for _ in 0..nthreads {
   let sref = &specs; let dref = &dec; let er = &err_slot; let nxt = &next_i;
   hs.push(sc.spawn(move || {
    loop {
     if er.lock().unwrap().is_some() { break; }
     let idx = nxt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
     if idx >= nj { break; }
     let (_, _, rl, m, comp) = sref[idx];
     let r = if m == 0 {
      if comp.len() == rl { Ok(comp.to_vec()) } else { Err("ZPD2 raw len".into()) }
     } else {
      lean.decode(comp, rl)
     };
     match r {
      Ok(v) if v.len() == rl => { *dref[idx].lock().unwrap() = Some(v); }
      Ok(_) => { *er.lock().unwrap() = Some("ZPD2 dec len".into()); }
      Err(e) => { *er.lock().unwrap() = Some(e); }
     }
    }
   }));
  }
  for h in hs { let _ = h.join(); }
 });
 if let Some(e) = err_slot.into_inner().unwrap() { return Err(e); }
 let mut s: [Vec<u8>; N] = std::array::from_fn(|l| vec![0u8; lens[l]]);
 let mut cov = [0usize; N];
 for (idx, &(lid, off, rl, _, _)) in specs.iter().enumerate() {
  let v = dec[idx].lock().unwrap().take().ok_or("ZPD2 missing")?;
  s[lid][off..off + rl].copy_from_slice(&v);
  cov[lid] += rl;
 }
 for l in 0..N { if cov[l] != lens[l] { return Err("ZPD2 coverage".into()); } }
 let out = untoken_lim(&s, expected, ZPD2_MAX_FILE, ZPD2_MAX_N, ZPD2_MAX_RAW).ok_or("ZPD2 untoken")?;
 if image::crc(&out) != want_crc { return Err("ZPD2 CRC mismatch".into()); }
 Ok(out)
}
