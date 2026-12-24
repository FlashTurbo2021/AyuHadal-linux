//! Bounded conversion between pinned TDLib call data and the NTgCalls transport.
use serde_json::{json,Value};
const B64:&[u8;64]=b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64_decode(s:&str,limit:usize)->Option<Vec<u8>>{
    if s.len()>limit.saturating_mul(4).div_ceil(3)+4||s.len()%4!=0{return None}
    let mut out=Vec::with_capacity(s.len()/4*3);
    for (i,c) in s.as_bytes().chunks_exact(4).enumerate(){
        let digit=|b:u8|match b{b'A'..=b'Z'=>Some(u32::from(b-b'A')),b'a'..=b'z'=>Some(u32::from(b-b'a'+26)),b'0'..=b'9'=>Some(u32::from(b-b'0'+52)),b'+'=>Some(62),b'/'=>Some(63),_=>None};
        let a=digit(c[0])?;let b=digit(c[1])?;
        let padding=c[2..].iter().filter(|v|**v==b'=').count();if padding>0&&i+1!=s.len()/4{return None}
        let d=if c[2]==b'=' {if c[3]!=b'='||b&15!=0{return None}0}else{digit(c[2])?};
        let e=if c[3]==b'=' {if padding==1&&d&3!=0{return None}0}else{digit(c[3])?};
        let n=(a<<18)|(b<<12)|(d<<6)|e;out.push((n>>16)as u8);if padding<2{out.push((n>>8)as u8);}if padding==0{out.push(n as u8);}
    }(out.len()<=limit).then_some(out)
}
pub fn b64_encode(v:&[u8])->String{let mut b=String::with_capacity(v.len().div_ceil(3)*4);for c in v.chunks(3){let n=(u32::from(c[0])<<16)|(u32::from(*c.get(1).unwrap_or(&0))<<8)|u32::from(*c.get(2).unwrap_or(&0));for i in 0..4{b.push(if i>c.len(){'='}else{B64[((n>>(18-i*6))&63)as usize]as char});}}b}
pub fn id(v:&Value)->Option<i64>{v.as_i64().or_else(||v.as_str()?.parse().ok())}
pub fn call_id(v:&Value)->Option<i32>{i32::try_from(id(v)?).ok().filter(|i|*i>0)}
pub fn protocol(min_layer:i32,max_layer:i32,versions:Vec<String>,reflector:bool)->Option<Value>{
    if min_layer<=0||max_layer<min_layer||!reflector||versions.is_empty()||versions.len()>64||!versions.iter().all(|v|!v.is_empty()&&v.len()<=32&&v.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'.'||b==b'-')){return None}
    Some(json!({"@type":"callProtocol","min_layer":min_layer,"max_layer":max_layer,"udp_p2p":false,"udp_reflector":true,"library_versions":versions}))
}
fn field(v:&Value,cap:usize)->Option<String>{let s=v.as_str().unwrap_or_default();(s.len()<=cap&&!s.contains('\0')).then(||s.to_owned())}
pub struct Server{pub id:u64,pub ip4:String,pub ip6:String,pub port:u16,pub username:String,pub password:String,pub turn:bool,pub stun:bool,pub tcp:bool,pub tag:Vec<u8>}
pub struct Ready{pub key:Vec<u8>,pub servers:Vec<Server>,pub versions:Vec<String>,pub custom:String,pub emojis:Vec<String>}
fn wipe(v:&mut [u8]){for b in v{unsafe{std::ptr::write_volatile(b,0)}}}
impl Drop for Ready{fn drop(&mut self){wipe(&mut self.key);}}
impl Drop for Server{fn drop(&mut self){wipe(&mut self.tag);unsafe{wipe(self.username.as_bytes_mut());wipe(self.password.as_bytes_mut());}}}
impl Ready{
    pub fn parse(v:&Value)->Option<Self>{
        if v["@type"]!="callStateReady"{return None}
        let mut r=Self{key:b64_decode(v["encryption_key"].as_str()?,256)?,servers:vec![],versions:vec![],custom:field(&v["custom_parameters"],65536)?,emojis:vec![]};if r.key.len()!=256{return None}
        let arr=v["servers"].as_array()?;if arr.is_empty()||arr.len()>64{return None}
        for item in arr{
            let ip4=field(&item["ip_address"],64)?;let ip6=field(&item["ipv6_address"],128)?;
            if (!ip4.is_empty()&&ip4.parse::<std::net::Ipv4Addr>().is_err())||(!ip6.is_empty()&&ip6.parse::<std::net::Ipv6Addr>().is_err())||(ip4.is_empty()&&ip6.is_empty()){continue}
            let port=u16::try_from(id(&item["port"])?).ok().filter(|n|*n>0)?;
            let mut s=Server{id:id(&item["id"])? as u64,ip4,ip6,port,username:String::new(),password:String::new(),turn:false,stun:false,tcp:false,tag:vec![]};let t=&item["type"];
            match t["@type"].as_str(){
                Some("callServerTypeTelegramReflector")=>{s.tag=b64_decode(t["peer_tag"].as_str()?,16)?;if s.tag.len()!=16{return None};s.tcp=t["is_tcp"]==true;s.turn=true;},
                Some("callServerTypeWebrtc")=>{s.username=field(&t["username"],512)?;s.password=field(&t["password"],512)?;s.turn=t["supports_turn"]==true;s.stun=t["supports_stun"]==true;},_=>continue,
            }r.servers.push(s);
        }
        if !r.servers.iter().any(|s|s.turn&&!s.tcp){return None} // relay-only, never fall back to direct peer IP.
        let versions=v["protocol"]["library_versions"].as_array()?;if versions.is_empty()||versions.len()>64{return None}
        for ver in versions{let s=field(ver,32)?;if s.is_empty(){return None}r.versions.push(s);}
        r.emojis=v["emojis"].as_array().into_iter().flatten().take(4).filter_map(|v|field(v,32)).collect();
        if !r.custom.is_empty()&&serde_json::from_str::<Value>(&r.custom).is_err(){return None}
        Some(r)
    }
}
#[cfg(test)]mod tests{
use super::*;
#[test]fn base64(){for n in 0..300{let b=(0..n).map(|i|(i%251)as u8).collect::<Vec<_>>();assert_eq!(b64_decode(&b64_encode(&b),300).unwrap(),b);}for bad in ["abc","a===","AA=A","AB==","AA==AA==","😀😀"]{assert!(b64_decode(bad,300).is_none());}assert!(b64_decode("AAAA",2).is_none());}
#[test]fn td_ready_requires_a_real_relay(){let mut v=json!({"@type":"callStateReady","encryption_key":b64_encode(&[0xAA;256]),"servers":[{"id":"9223372036854775807","ip_address":"1.1.1.1","ipv6_address":"","port":443,"type":{"@type":"callServerTypeTelegramReflector","peer_tag":b64_encode(&[1;16]),"is_tcp":false}}],"protocol":{"library_versions":["11.0.0"]},"custom_parameters":"{}","emojis":["😀","😀","😀","😀"]});assert!(Ready::parse(&v).is_some());v["servers"][0]["type"]["is_tcp"]=json!(true);assert!(Ready::parse(&v).is_none());v["encryption_key"]=json!("AAA=");assert!(Ready::parse(&v).is_none());}
#[test]fn protocol_choice_validates_versions(){assert_eq!(protocol(65,92,vec!["11.0.0".into()],true).unwrap()["udp_p2p"],false);assert!(protocol(65,92,vec![],true).is_none());}
}

/// NTgCalls exports tightly packed I420. Apply the frame's orientation before
/// drawing a top-down DIB; reject inconsistent sizes rather than reading past a plane.
pub struct VideoFrame {pub width:u32,pub height:u32,pub pixels:Vec<u8>}
pub fn i420_to_bgra(width:u32,height:u32,rotation:i32,src:&[u8])->Option<VideoFrame>{
    if width==0||height==0||width>1920||height>1920||u64::from(width)*u64::from(height)>1920*1080||!matches!(rotation,0|1|2|3|90|180|270){return None}
    let rot=match rotation{90=>1,180=>2,270=>3,v=>v};let w=width as usize;let h=height as usize;let cw=w.div_ceil(2);let ch=h.div_ceil(2);let ylen=w*h;let uvlen=cw*ch;
    if src.len()!=ylen+uvlen*2{return None}let (ow,oh)=if rot%2==1{(h,w)}else{(w,h)};let mut out=vec![0u8;ow*oh*4];
    for y in 0..h{for x in 0..w{let l=(i32::from(src[y*w+x])-16).max(0);let u=i32::from(src[ylen+(y/2)*cw+x/2])-128;let v=i32::from(src[ylen+uvlen+(y/2)*cw+x/2])-128;let cap=|i:i32|((i+128)>>8).clamp(0,255)as u8;let (xx,yy)=match rot{1=>(h-1-y,x),2=>(w-1-x,h-1-y),3=>(y,w-1-x),_=>(x,y)};let p=(yy*ow+xx)*4;out[p]=cap(298*l+516*u);out[p+1]=cap(298*l-100*u-208*v);out[p+2]=cap(298*l+409*v);out[p+3]=255;}}
    Some(VideoFrame{width:ow as u32,height:oh as u32,pixels:out})
}
#[derive(Clone,Debug,Eq,PartialEq)]pub struct VideoSource{pub owner:i64,pub endpoint:String,pub groups:Vec<(String,Vec<u32>)>}
pub fn sender(v:&Value)->Option<i64>{match v["@type"].as_str()?{"messageSenderUser"=>id(&v["user_id"]).filter(|i|*i>0),"messageSenderChat"=>id(&v["chat_id"]).filter(|i|*i!=0),_=>None}}
pub fn group_join_payload(payload:&str,muted:bool,video:bool)->Option<Value>{
    if payload.len()>256*1024{return None}let raw:Value=serde_json::from_str(payload).ok()?;let ssrc=i32::try_from(id(&raw["ssrc"])?).ok()?;if ssrc==0||!raw.is_object(){return None}
    Some(json!({"@type":"groupCallJoinParameters","audio_source_id":ssrc,"payload":payload,"is_muted":muted,"is_my_video_enabled":video}))
}
pub fn group_video(owner:i64,v:&Value)->Option<VideoSource>{
    if v.is_null(){return None}let endpoint=field(&v["endpoint_id"],512)?;if endpoint.is_empty(){return None}let raw=v["source_groups"].as_array()?;if raw.is_empty()||raw.len()>8{return None}let mut groups=Vec::new();
    for row in raw{let semantics=field(&row["semantics"],3)?;if !matches!(semantics.as_str(),"SIM"|"FID"){return None}let ids=row["source_ids"].as_array()?;if ids.is_empty()||ids.len()>8{return None}let ids=ids.iter().map(|v|i32::try_from(id(v)?).ok().filter(|n|*n!=0).map(|n|n as u32)).collect::<Option<Vec<_>>>()?;groups.push((semantics,ids));}
    Some(VideoSource{owner,endpoint,groups})
}
#[derive(Clone,Copy,Debug)]pub struct Segment{pub segment:i64,pub part:i32,pub limit:i32,pub timestamp:i64,pub quality_update:bool,pub channel:i32,pub quality:i32}
impl Segment{pub fn request(self,group:i32)->Option<Value>{if group<=0||self.timestamp<0||self.channel<0||self.limit<=0||self.limit>16*1024*1024||!matches!(self.quality,0..=3){return None}let q=match self.quality{1=>"groupCallVideoQualityThumbnail",2=>"groupCallVideoQualityMedium",3=>"groupCallVideoQualityFull",_=>""};Some(json!({"@type":"getGroupCallStreamSegment","group_call_id":group,"time_offset":self.timestamp,"scale":0,"channel_id":self.channel,"video_quality":if q.is_empty(){Value::Null}else{json!({"@type":q})}}))}}
#[cfg(test)]mod additional_tests{use super::*;
#[test]fn i420_odd_size_rotation_and_bounds(){let src=[16,235,81,145,128,128,128,128];let f=i420_to_bgra(2,3,1,&[16,235,81,145,16,235,128,128,128,128]).unwrap();assert_eq!((f.width,f.height),(3,2));assert_eq!(f.pixels.len(),24);assert!(i420_to_bgra(2,3,0,&src).is_none());let b=i420_to_bgra(2,2,0,&[16,235,16,235,128,128]).unwrap();assert_eq!(&b.pixels[..8],&[0,0,0,255,255,255,255,255]);assert!(i420_to_bgra(0,2,0,&[]).is_none());}
#[test]fn group_payload_and_signed_ssrc(){let v=group_join_payload(r#"{"ssrc":-2000000000,"ufrag":"abc"}"#,true,false).unwrap();assert_eq!(v["audio_source_id"],-2000000000);assert_eq!(v["is_muted"],true);assert!(group_join_payload("{}",true,false).is_none());let v=group_video(42,&json!({"endpoint_id":"id","source_groups":[{"semantics":"FID","source_ids":[-1,2]}]})).unwrap();assert_eq!(v.groups[0].1[0],u32::MAX);}
#[test]fn request_segment_exact(){let s=Segment{segment:1,part:2,limit:1048576,timestamp:123000,quality_update:false,channel:3,quality:2};let q=s.request(5).unwrap();assert_eq!(q["scale"],0);assert_eq!(q["video_quality"]["@type"],"groupCallVideoQualityMedium");assert_eq!(q["time_offset"],123000);}
}
// Standalone Telegram group-call URLs are distinct from voice chat links.
pub fn conference_slug(link:&str)->Option<&str>{let slug=link.strip_prefix("tg:call?slug=").or_else(||link.strip_prefix("tg://call?slug=")).or_else(||link.strip_prefix("https://t.me/call/"))?;(!slug.is_empty()&&slug.len()<=512&&slug.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'))).then_some(slug)}
pub fn conference_members(v:&Value)->Option<std::collections::BTreeSet<i64>>{let a=v.as_array()?;if a.len()>4096{return None}a.iter().map(id).collect()}
pub fn conference_emojis(v:&Value)->Option<Vec<String>>{let a=v.as_array()?;if a.is_empty(){return Some(vec![])}if a.len()!=4{return None}a.iter().map(|x|{let s=x.as_str()?;(!s.is_empty()&&s.len()<=32&&!s.chars().any(|c|c.is_control()||c.is_whitespace())).then(||s.to_owned())}).collect()}
#[cfg(test)]mod conference_tests{use super::*;
#[test]fn standalone_conference_links_exact(){assert_eq!(conference_slug("tg:call?slug=ABC-_12"),Some("ABC-_12"));assert_eq!(conference_slug("https://t.me/call/abc"),Some("abc"));assert!(conference_slug("https://t.me.evil.org/call/abc").is_none());assert!(conference_slug("https://t.me/call/abc?other=x").is_none());assert!(conference_slug("tg:join?invite=abc").is_none());}
#[test]fn authenticated_roster_and_verification_formats(){let a=conference_members(&json!([1,"2",-1,1])).unwrap();assert_eq!(a.into_iter().collect::<Vec<_>>(),vec![-1,1,2]);assert!(conference_members(&json!(["oops"])).is_none());assert_eq!(conference_emojis(&json!(["😀","😀","😀","😀"])).unwrap().len(),4);assert_eq!(conference_emojis(&json!([])).unwrap().len(),0);assert!(conference_emojis(&json!(["😀"])).is_none());}
}
