//! Strict Telegram TGS envelope and vector-only Lottie input validation.
//! Geometry is still parsed/rendered by pinned rlottie in a separate worker.
use serde_json::Value;
use std::collections::{HashMap, HashSet};
pub const MAX_COMPRESSED:usize=256*1024;
pub const MAX_JSON:usize=2*1024*1024;
pub const MAX_SIDE:usize=192;
pub const MAX_FRAMES:usize=360;
pub const MAX_RATE:f64=60.0;
pub const MAX_TIME_MS:u32=6_000;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode{First,Loop,Result,Once}
impl Mode{
    pub fn from_code(v:u8)->Option<Self>{Some(match v{0=>Self::First,1=>Self::Loop,2=>Self::Result,3=>Self::Once,_=>return None})}
    pub fn code(self)->u8{match self{Self::First=>0,Self::Loop=>1,Self::Result=>2,Self::Once=>3}}
}
pub struct Gzip<'a>{pub deflate:&'a [u8],pub size:usize,pub crc:u32}
pub fn gzip(data:&[u8])->Option<Gzip<'_>>{
    if !(18..=MAX_COMPRESSED).contains(&data.len()) || data.get(..3)!=Some(&[31,139,8]) {return None}
    let flags=data[3];
    if flags&0xe0!=0 {return None}
    let end=data.len()-8;
    let mut at=10usize;
    // Optional gzip metadata is skipped within the compressed-size bound.
    if flags&4!=0{
        let n=u16::from_le_bytes(data.get(at..at+2)?.try_into().ok()?) as usize;
        at=at.checked_add(2+n)?;if at>=end{return None}
    }
    for mask in [8,16]{
        if flags&mask!=0{
            let n=data.get(at..end)?.iter().position(|&b|b==0)?;
            at=at.checked_add(n+1)?;
        }
    }
    if flags&2!=0{
        // Header CRC16 is lower 16 bits of CRC32 of the header.
        let expected=u16::from_le_bytes(data.get(at..at+2)?.try_into().ok()?);
        if crc32(data.get(..at)?)as u16!=expected{return None}
        at=at.checked_add(2)?;
    }
    if at>=end{return None}
    let crc=u32::from_le_bytes(data.get(end..end+4)?.try_into().ok()?);
    let size=u32::from_le_bytes(data.get(end+4..)?.try_into().ok()?) as usize;
    if size==0 || size>MAX_JSON{return None}
    Some(Gzip{deflate:data.get(at..end)?,size,crc})
}
fn crc32(bytes:&[u8])->u32{
    let mut crc=!0u32;
    for &byte in bytes{
        crc^=u32::from(byte);
        for _ in 0..8{crc=(crc>>1)^(0xedb88320 & (0u32.wrapping_sub(crc&1)));}
    }
    !crc
}
fn number(v:&Value)->Option<f64>{v.as_f64().filter(|n|n.is_finite()&&n.abs()<=1_000_000.)}
#[derive(Clone,Copy,Debug)]
pub struct Meta{pub rate:f64,pub frames:usize}
pub fn validated_json(data:&[u8])->Option<Meta>{
    if data.is_empty() || data.len()>MAX_JSON || data.contains(&0){return None}
    let v:Value=serde_json::from_slice(data).ok()?;
    let rate=number(&v["fr"])?;
    let first=number(&v["ip"])?;
    let last=number(&v["op"])?;
    let frames=(last-first).ceil()as usize;
    let w=number(&v["w"])?;let h=number(&v["h"])?;
    if !(1.0..=MAX_RATE).contains(&rate) || first<0. || last<=first ||
        frames==0||frames>MAX_FRAMES || frames as f64/rate>6.0 ||
        !(1.0..=1024.).contains(&w)||!(1.0..=1024.).contains(&h){return None}
    // TGS supports vector shapes and precomps, not embedded fonts/images/
    // expressions. Bound each structure before any native parser sees bytes.
    if v["fonts"].as_object().is_some_and(|x|!x.is_empty()) || v["chars"].as_array().is_some_and(|x|!x.is_empty()){return None}
    let mut nodes=0usize;
    fn walk(v:&Value,depth:usize,nodes:&mut usize)->Option<()>{
        *nodes=nodes.checked_add(1)?;
        if *nodes>120_000 || depth>40{return None}
        match v{
            Value::Number(_)=>{number(v)?;}
            Value::String(s)=>{
                if s.len()>4096 || s.contains("://") || s.starts_with("data:"){return None}
            }
            Value::Array(a)=>{
                if a.len()>4096{return None}
                for x in a{walk(x,depth+1,nodes)?;}
            }
            Value::Object(o)=>{
                if o.len()>96{return None}
                // Numeric ty appears on layers. Text/image/audio/video/3D
                // camera elements are not Telegram vector sticker content.
                if let Some(ty)=v["ty"].as_i64(){if !matches!(ty,0|1|3|4){return None}}
                // Expression strings are never evaluated or passed through.
                if v["x"].is_string() || v.get("expression").is_some() || v.get("exp").is_some(){return None}
                if v["ty"]=="rp" {
                    // Repeater copy counts must be static and bounded. Animated
                    // copy counts with arbitrary keyframes are rejected.
                    if number(&v["c"]["k"]).is_none_or(|n|n<0.0||n>32.){return None}
                }
                if let Some(vertices)=v["v"].as_array(){
                    if vertices.len()>1024{return None}
                }
                for (key,x) in o{
                    if key.len()>96{return None}
                    walk(x,depth+1,nodes)?;
                }
            }
            _=>{}
        }
        Some(())
    }
    walk(&v,0,&mut nodes)?;
    let layers=v["layers"].as_array()?;
    if layers.is_empty()||layers.len()>128{return None}
    let mut assets=HashMap::<&str,&[Value]>::new();
    if let Some(list)=v["assets"].as_array(){
        if list.len()>128{return None}
        for a in list{
            let id=a["id"].as_str()?;
            // Only vector precompositions, with no external/inline image path.
            if a.get("p").is_some()||a.get("u").is_some()||a.get("e").is_some(){return None}
            let children=a["layers"].as_array()?;
            if children.len()>128 || assets.insert(id,children.as_slice()).is_some(){return None}
        }
    }else if !v["assets"].is_null(){return None}
    // Reject cycles, dangling references and combinatorial precomp expansion.
    fn validate_layers<'a>(layers:&'a[Value],assets:&HashMap<&'a str,&'a[Value]>,stack:&mut HashSet<&'a str>,depth:usize,nodes:&mut usize)->Option<()>{
        if depth>8{return None}
        for layer in layers{
            *nodes=nodes.checked_add(1)?;
            if *nodes>1024{return None}
            if layer["ty"]==0{
                let id=layer["refId"].as_str()?;
                if !stack.insert(id){return None}
                validate_layers(assets.get(id)?,assets,stack,depth+1,nodes)?;
                stack.remove(id);
            }
        }
        Some(())
    }
    validate_layers(layers,&assets,&mut HashSet::new(),0,&mut 0)?;
    Some(Meta{rate,frames})
}
pub fn frame(frames:usize,rate:f64,mode:Mode,elapsed_ms:u32)->Option<usize>{
    if frames==0 || frames>MAX_FRAMES || !(1.0..=MAX_RATE).contains(&rate) || !rate.is_finite(){return None}
    let index=(f64::from(elapsed_ms)*rate/1000.).floor() as usize;
    Some(match mode{Mode::First=>0,Mode::Result=>frames-1,Mode::Loop=>index%frames,Mode::Once=>index.min(frames-1)})
}
#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn bounds_and_unsafe_resources(){
        let base=json!({"v":"5.7.4","fr":60,"ip":0,"op":120,"w":512,"h":512,"assets":[],"layers":[{"ty":4,"shapes":[]}]});
        assert!(validated_json(&serde_json::to_vec(&base).unwrap()).is_some());
        for v in [json!({"fr":10000}),json!({"assets":[{"id":"image","u":"https://evil","p":"x"}]}),
            json!({"layers":[{"ty":4,"ks":{"x":"execute()"}}]}),
            json!({"assets":[{"id":"loop","layers":[{"ty":0,"refId":"loop"}]}],"layers":[{"ty":0,"refId":"loop"}]}),
            json!({"layers":[{"ty":5}]}),json!({"op":100000})] {
            let mut x=base.clone();for(k,v)in v.as_object().unwrap(){x[k]=v.clone();}
            assert!(validated_json(&serde_json::to_vec(&x).unwrap()).is_none(),"{x:?}");
        }
    }
    #[test]fn generated_vector_fixture_validates(){
        let meta=validated_json(include_bytes!("../fixtures/tgs-moving-dot.json")).unwrap();
        assert_eq!(meta.frames,60);assert_eq!(meta.rate,60.);
        let zip=gzip(include_bytes!("../fixtures/tgs-moving-dot.tgs")).unwrap();
        assert_eq!(zip.size,include_bytes!("../fixtures/tgs-moving-dot.json").len());
    }
    #[test]fn frame_loop_once_and_result(){
        assert_eq!(frame(120,60.,Mode::First,99999),Some(0));
        assert_eq!(frame(120,60.,Mode::Loop,2500),Some(30));
        assert_eq!(frame(120,60.,Mode::Once,2500),Some(119));
        assert_eq!(frame(120,60.,Mode::Result,0),Some(119));
    }
    #[test]fn gzip_header_and_declared_bomb_size(){
        let mut b=vec![31,139,8,0,0,0,0,0,0,255,1,2,3,0,0,0,0,4,0,0,0];
        let g=gzip(&b).unwrap();assert_eq!(g.size,4);assert_eq!(g.deflate,&[1,2,3]);
        let n=b.len();b[n-4..].copy_from_slice(&((MAX_JSON+1)as u32).to_le_bytes());assert!(gzip(&b).is_none());
    }
}

pub fn intersects(a:[i32;4],b:[i32;4])->bool{a[0]<b[2]&&b[0]<a[2]&&a[1]<b[3]&&b[1]<a[3]}
#[test]fn visibility_regions_touch_without_intersection(){assert!(intersects([0,0,10,10],[9,9,11,11]));assert!(!intersects([0,0,10,10],[10,0,20,10]));}

/// Elapsed time advances only when visible playback is active. No frame
/// duration rounding error accumulates (e.g. 15 FPS is not exactly 67 ms).
#[derive(Default)]
pub struct FrameClock{base:u64,start:Option<std::time::Instant>}
impl FrameClock{
 pub fn elapsed(&self,now:std::time::Instant)->u64{self.base.saturating_add(self.start.map_or(0,|at|now.saturating_duration_since(at).as_millis().min(u64::MAX as u128)as u64))}
 pub fn set_running(&mut self,running:bool,now:std::time::Instant){
  match (running,self.start){(true,None)=>self.start=Some(now),(false,Some(_))=>{self.base=self.elapsed(now);self.start=None},_=>{}}
 }
}
pub fn frame_key(elapsed:u64,fps:u32)->u32{(elapsed.saturating_mul(u64::from(fps))/1000).min(u64::from(u32::MAX-1))as u32}
pub fn frame_time(key:u32,fps:u32)->u32{(u64::from(key)*1000).div_ceil(u64::from(fps.max(1))).min(u64::from(u32::MAX))as u32}
pub fn next_frame_ms(elapsed:u64,fps:u32)->u32{
 let fps=u64::from(fps.max(1));let phase=elapsed%1000;
 (((phase*fps/1000+1)*1000).div_ceil(fps)-phase).max(1)as u32
}
pub fn coalesce(mut rects:Vec<[i32;4]>)->Vec<[i32;4]>{
 let mut out:Vec<[i32;4]>=vec![];
 while let Some(mut r)=rects.pop(){let mut i=0;while i<out.len(){if intersects(r,out[i]){let b=out.swap_remove(i);r=[r[0].min(b[0]),r[1].min(b[1]),r[2].max(b[2]),r[3].max(b[3])];i=0;}else{i+=1}}out.push(r);}
 out
}
#[test]
fn resampled_frames_have_exact_rate_and_clock_pauses(){
 use std::time::{Instant,Duration};
 let now=Instant::now();let mut c=FrameClock::default();c.set_running(true,now);
 assert_eq!(frame_key(c.elapsed(now+Duration::from_millis(999)),15),14);
 c.set_running(false,now+Duration::from_millis(1000));assert_eq!(c.elapsed(now+Duration::from_secs(3)),1000);
 c.set_running(true,now+Duration::from_secs(3));assert_eq!(frame_key(c.elapsed(now+Duration::from_secs(4)),15),30);
 for n in 0..10_000{assert_eq!(frame_key(frame_time(n,15)as u64,15),n);}
 assert_eq!(next_frame_ms(66,15),1);assert_eq!(next_frame_ms(67,15),67);assert_eq!(next_frame_ms(134,15),66);
 assert_eq!(coalesce(vec![[0,0,10,10],[9,9,20,20],[50,50,60,60]]).len(),2);
}
