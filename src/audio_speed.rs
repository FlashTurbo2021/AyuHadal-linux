//! Bounded streaming WSOLA time-scale modification for local PCM16 voice
//! notes. Overlap waveform segments, never resample the pitch. Only fixed
//! 0.5x, 1x, 1.5x, 2x rates; original frames map to the adjusted timeline.
//! Scratch size is independent of the recording length.
use std::io::{self,Read,Write,Seek,SeekFrom};
const MAX_BYTES:u64=1024*1024*1024;
fn invalid()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Unsupported or incomplete PCM WAV")}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Rate{Half,Normal,OneHalf,Double}
impl Default for Rate{fn default()->Self{Self::Normal}}
impl Rate{
 pub const ALL:[Self;4]=[Self::Half,Self::Normal,Self::OneHalf,Self::Double];
 pub fn next(self)->Self{Self::ALL[self.units() as usize % Self::ALL.len()]}
 pub fn units(self)->u64{match self{Self::Half=>1,Self::Normal=>2,Self::OneHalf=>3,Self::Double=>4}}
 pub fn factor(self)->f64{self.units() as f64/2.}
 pub fn label(self)->&'static str{match self{Self::Half=>"0,5×",Self::Normal=>"1×",Self::OneHalf=>"1,5×",Self::Double=>"2×"}}
}
#[derive(Clone,Copy)]struct Wav{channels:usize,rate:usize,start:u64,frames:u64}
fn u16le(b:&[u8])->u16{u16::from_le_bytes([b[0],b[1]])}
fn u32le(b:&[u8])->u32{u32::from_le_bytes([b[0],b[1],b[2],b[3]])}
fn header<R:Read+Seek>(r:&mut R)->io::Result<Wav>{
 let len=r.seek(SeekFrom::End(0))?;if !(44..=MAX_BYTES+65536).contains(&len){return Err(invalid())}
 r.seek(SeekFrom::Start(0))?;let mut b=[0u8;12];r.read_exact(&mut b)?;
 if &b[..4]!=b"RIFF"||&b[8..]!=b"WAVE"||u64::from(u32le(&b[4..8]))+8!=len{return Err(invalid())}
 let mut format=None;let mut data=None;let mut chunks=0;
 while r.stream_position()?+8<=len&&chunks<128{
   chunks+=1;let mut b=[0u8;8];r.read_exact(&mut b)?;let n=u64::from(u32le(&b[4..]));let start=r.stream_position()?;
   let end=start.checked_add(n).and_then(|v|v.checked_add(n&1)).filter(|n|*n<=len).ok_or_else(invalid)?;
   match &b[..4]{
      b"fmt " if n>=16&&format.is_none()=>{let mut f=[0u8;16];r.read_exact(&mut f)?;let channels=u16le(&f[2..]) as usize;let rate=u32le(&f[4..]) as usize;
        if u16le(&f)!=1||!(1..=2).contains(&channels)||!(8000..=48000).contains(&rate)||u16le(&f[14..])!=16||u16le(&f[12..])as usize!=channels*2||u32le(&f[8..])as usize!=rate*channels*2{return Err(invalid())}format=Some((channels,rate));},
      b"data" if data.is_none()=>data=Some((start,n)),
      b"fmt "|b"data"=>return Err(invalid()),_=>{}
   }r.seek(SeekFrom::Start(end))?;
 }
 let (channels,rate)=format.ok_or_else(invalid)?;let(start,size)=data.ok_or_else(invalid)?;
 let block=(channels*2) as u64;if size==0||size%block!=0{return Err(invalid())}
 Ok(Wav{channels,rate,start,frames:size/block})
}
fn write_header<W:Write>(out:&mut W,w:Wav,frames:u64)->io::Result<()>{
 let bytes=frames.checked_mul(w.channels as u64*2).filter(|n|*n<=MAX_BYTES).ok_or_else(invalid)? as u32;
 out.write_all(b"RIFF")?;out.write_all(&(36+bytes).to_le_bytes())?;out.write_all(b"WAVEfmt ")?;out.write_all(&16u32.to_le_bytes())?;
 out.write_all(&1u16.to_le_bytes())?;out.write_all(&(w.channels as u16).to_le_bytes())?;out.write_all(&(w.rate as u32).to_le_bytes())?;
 out.write_all(&((w.rate*w.channels*2) as u32).to_le_bytes())?;out.write_all(&((w.channels*2) as u16).to_le_bytes())?;out.write_all(&16u16.to_le_bytes())?;
 out.write_all(b"data")?;out.write_all(&bytes.to_le_bytes())
}
fn read_frames<R:Read+Seek>(r:&mut R,w:Wav,start:u64,count:usize,raw:&mut Vec<u8>,samples:&mut Vec<i16>)->io::Result<()>{
 let actual=count.min(w.frames.saturating_sub(start) as usize);let bytes=actual*w.channels*2;
 raw.resize(bytes,0);r.seek(SeekFrom::Start(w.start+start*w.channels as u64*2))?;r.read_exact(raw)?;
 samples.clear();samples.extend(raw.chunks_exact(2).map(|p|i16::from_le_bytes([p[0],p[1]])));samples.resize(count*w.channels,0);Ok(())
}
fn emit<W:Write>(out:&mut W,data:&[i16],bytes:&mut Vec<u8>)->io::Result<()>{bytes.clear();for v in data{bytes.extend(v.to_le_bytes())}out.write_all(bytes)}
fn best_offset(tail:&[i16],region:&[i16],channels:usize,hop:usize,range:usize,center:usize)->usize{
 let step=(hop/240).max(1);let scan=(hop/240).max(1);let mut best=center.min(range);let mut best_score=f64::NEG_INFINITY;
 let a2=(0..hop).step_by(step).map(|f|{(0..channels).map(|c|{let v=tail[f*channels+c]as f64;v*v}).sum::<f64>()}).sum::<f64>();
 if a2<1.{return best}
 for offset in (0..=range).step_by(scan).chain(std::iter::once(center.min(range))){
   let mut cross=0.;let mut b2=0.;
   for f in (0..hop).step_by(step){for c in 0..channels{let a=tail[f*channels+c]as f64;let b=region[(offset+f)*channels+c]as f64;cross+=a*b;b2+=b*b;}}
   let score=if b2>1.{cross/(a2*b2).sqrt()}else{-1.}-(offset.abs_diff(center)as f64/(range.max(1)as f64))*0.012;
   if score>best_score{best_score=score;best=offset;}
 }best
}
pub fn stretch<R:Read+Seek,W:Write>(input:&mut R,output:&mut W,rate:Rate,mut cancelled:impl FnMut()->bool)->io::Result<u64>{
 let w=header(input)?;let frames=w.frames.checked_mul(2).ok_or_else(invalid)?.div_ceil(rate.units());write_header(output,w,frames)?;
 let mut raw=Vec::new();let mut segment=Vec::new();let mut bytes=Vec::new();
 if rate==Rate::Normal{input.seek(SeekFrom::Start(w.start))?;let mut left=w.frames*w.channels as u64*2;let mut buf=[0u8;32768];while left>0{if cancelled(){return Err(io::ErrorKind::Interrupted.into())}let n=left.min(buf.len()as u64)as usize;input.read_exact(&mut buf[..n])?;output.write_all(&buf[..n])?;left-=n as u64;}return Ok(frames)}
 let hop=(w.rate/50).max(1).min(w.frames as usize);let search=(w.rate/125).max(1);let mut tail=vec![0i16;hop*w.channels];
 read_frames(input,w,0,hop*2,&mut raw,&mut segment)?;
 let first=frames.min(hop as u64)as usize;emit(output,&segment[..first*w.channels],&mut bytes)?;tail.copy_from_slice(&segment[hop*w.channels..hop*2*w.channels]);
 let mut written=first as u64;let mut mixed=vec![0i16;hop*w.channels];
 while written<frames{
   if cancelled(){return Err(io::ErrorKind::Interrupted.into())}
   let ideal=(written.saturating_mul(rate.units())/2).min(w.frames.saturating_sub(hop as u64));
   let low=ideal.saturating_sub(search as u64);let high=(ideal+search as u64).min(w.frames.saturating_sub(hop as u64));let range=(high-low)as usize;
   read_frames(input,w,low,range+hop*2,&mut raw,&mut segment)?;
   let offset=best_offset(&tail,&segment,w.channels,hop,range,(ideal-low)as usize);
   let count=(frames-written).min(hop as u64)as usize;
   for f in 0..count{let mix=f as i64;for c in 0..w.channels{let a=i64::from(tail[f*w.channels+c]);let b=i64::from(segment[(offset+f)*w.channels+c]);mixed[f*w.channels+c]=((a*(hop as i64-mix)+b*mix)/hop as i64)as i16;}}
   emit(output,&mixed[..count*w.channels],&mut bytes)?;
   tail.copy_from_slice(&segment[(offset+hop)*w.channels..(offset+hop*2)*w.channels]);written+=count as u64;
 }
 Ok(frames)
}
#[cfg(test)]mod tests{
 use super::*;use std::io::Cursor;
 #[test]fn rates_change_duration_not_tone_frequency(){let w=Wav{channels:1,rate:16000,start:44,frames:24000};let mut src=vec![];write_header(&mut src,w,w.frames).unwrap();for i in 0..w.frames{let x=(i as f64*440.*std::f64::consts::TAU/w.rate as f64).sin();src.extend(((x*12000.)as i16).to_le_bytes());}
 for rate in Rate::ALL{let mut dst=vec![];let n=stretch(&mut Cursor::new(&src),&mut dst,rate,||false).unwrap();assert_eq!(n,w.frames*2/rate.units());let actual=header(&mut Cursor::new(&dst)).unwrap();let samples:Vec<_>=dst[actual.start as usize..].chunks_exact(2).map(|x|i16::from_le_bytes([x[0],x[1]])).collect();let cut=actual.rate/5;let middle=&samples[cut..samples.len()-cut];let cycles=middle.windows(2).filter(|x|x[0]<=0&&x[1]>0).count();let hz=cycles as f64/(middle.len()as f64/actual.rate as f64);assert!((hz-440.).abs()<22.,"{rate:?}: {hz}Hz");}}
 #[test] fn inline_button_cycles_all_rates() {
    let mut rate=Rate::Normal;
    for want in [Rate::OneHalf,Rate::Double,Rate::Half,Rate::Normal]{rate=rate.next();assert_eq!(rate,want)}
 }
 #[test]fn malformed_and_cancelled_never_succeed(){assert!(stretch(&mut Cursor::new(b"bad"),&mut vec![],Rate::Double,||false).is_err());let w=Wav{channels:1,rate:16000,start:44,frames:3200};let mut src=vec![];write_header(&mut src,w,w.frames).unwrap();src.resize(44+6400,0);assert_eq!(stretch(&mut Cursor::new(src),&mut vec![],Rate::Half,||true).unwrap_err().kind(),io::ErrorKind::Interrupted);}
}
