//! Secret chat routing and fingerprint/expiry helpers. The dialog ID range is
//! the exact range from TDLib ba53e6aef DialogId.cpp/ChannelId.h; all matching
//! messages are treated as sensitive even before updateNewChat has arrived.
use serde_json::Value;
pub const ZERO:i64=-2_000_000_000_000;
pub fn num(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn secret_id(chat:i64)->Option<i32>{let id=i32::try_from(chat.checked_sub(ZERO)?).ok()?;(id!=0).then_some(id)}
pub fn chat_id(id:i32)->Option<i64>{(id!=0).then_some(ZERO+i64::from(id))}
pub fn is_secret(chat:i64)->bool{secret_id(chat).is_some()}
pub fn fingerprint(data:&[u8])->Option<(usize,Vec<u8>)>{let side=match data.len(){16=>8,36=>12,_=>return None};Some((side,(0..side*side).map(|i|(data[i/4]>>(2*(i%4)))&3).collect()))}
pub fn lifespan(v:&Value)->Option<f64>{["auto_delete_in","self_destruct_in"].into_iter().filter_map(|k|v[k].as_f64().filter(|n|n.is_finite()&&*n>0.0)).reduce(f64::min)}
pub fn text_visible(v:&Value)->bool{
    v["content"]["@type"]=="messageText"&&v["ephemeral_content"].is_null()&&v["content"]["is_secret"]!=true&&v["restriction_info"]["restriction_reason"].as_str().unwrap_or_default().is_empty()
}
pub fn destruct_seconds(v:&Value)->Option<u64>{if v["self_destruct_type"]["@type"]=="messageSelfDestructTypeTimer"{u64::try_from(num(&v["self_destruct_type"]["self_destruct_time"])).ok().filter(|n|*n>0)}else{None}}
#[cfg(test)]mod tests{
use super::*;use serde_json::json;
#[test]fn id_range_excludes_regular_and_monoforum(){for n in [i32::MIN,-1,1,i32::MAX]{assert_eq!(secret_id(chat_id(n).unwrap()),Some(n));}for n in [0,42,-42,ZERO,ZERO+i64::from(i32::MAX)+1,ZERO+i64::from(i32::MIN)-1]{assert!(!is_secret(n));}}
#[test]fn fingerprint_geometry(){assert_eq!(fingerprint(&[0xe4;16]).unwrap().1[..4],[0,1,2,3]);assert_eq!(fingerprint(&[0;36]).unwrap().1.len(),144);assert!(fingerprint(&[0;32]).is_none());}
#[test]fn restricted_content_and_expiry(){let mut v=json!({"content":{"@type":"messageText","text":{"text":"hi"}},"auto_delete_in":3.0,"self_destruct_in":2.0});assert!(text_visible(&v));assert_eq!(lifespan(&v),Some(2.0));v["ephemeral_content"]=json!({"content":{}});assert!(!text_visible(&v));assert_eq!(destruct_seconds(&json!({"self_destruct_type":{"@type":"messageSelfDestructTypeTimer","self_destruct_time":7}})),Some(7));}
}

/// Capabilities of native protected viewing. Unknown / unsupported content is
/// intentionally not routed to ShellExecute, gallery, or any general cache.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MediaKind { Photo,Video,Animation,Audio,Voice,VideoNote,StickerPhoto,StickerVideo,StickerTgs,Document }
impl MediaKind {
    pub fn label(self)->&'static str{match self{Self::Photo=>"Фото",Self::Video=>"Видео",Self::Animation=>"Анимация",Self::Audio=>"Аудио",Self::Voice=>"Голосовое",Self::VideoNote=>"Видеосообщение",Self::StickerPhoto|Self::StickerVideo|Self::StickerTgs=>"Стикер",Self::Document=>"Файл"}}
    pub fn video(self)->bool{matches!(self,Self::Video|Self::VideoNote|Self::Animation|Self::StickerVideo)}
    pub fn audio(self)->bool{matches!(self,Self::Audio|Self::Voice)}
    pub fn image(self)->bool{matches!(self,Self::Photo|Self::StickerPhoto)}
    pub fn max(self)->u64{match self{Self::Photo=>10*1024*1024,Self::StickerPhoto=>512*1024,Self::StickerVideo|Self::StickerTgs=>512*1024,Self::Voice=>64*1024*1024,_=>256*1024*1024}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Media { pub file:i64,pub kind:MediaKind,pub hold:bool,pub export:bool,pub outgoing:bool }
impl Media { pub fn max(self)->u64{self.kind.max()} }
/// Pinned TDLib 1.8.72 exposes timer/tap-to-view for SecretChat but not a
/// per-message immediate/view-once TTL. Its MessagesManager::ttl_on_open
/// immediate branch calls on_message_ttl_expired with a hard non-secret-chat
/// assertion. Do not send an immediate TTL or call open on such malformed
/// input; use the actual chat TTL and hold semantics the protocol supports.
pub fn immediate(v:&Value)->bool{v["self_destruct_type"]["@type"]=="messageSelfDestructTypeImmediately"}
pub fn media(v:&Value)->Option<Media>{
    let c=&v["content"];
    if v["is_outgoing"].as_bool().is_none()||!v["ephemeral_content"].is_null()||immediate(v)||!v["restriction_info"].is_null()||!v["sending_state"].is_null(){return None}
    let outgoing=v["is_outgoing"]==true;
    let hold=c["is_secret"]==true||(destruct_seconds(v).is_some_and(|s|s<=60||v["can_be_saved"]!=true)&&matches!(c["@type"].as_str()?,"messageAnimation"|"messageAudio"|"messageVoiceNote"));
    let kind=match c["@type"].as_str()?{
        "messagePhoto"=>MediaKind::Photo,"messageVideo"=>MediaKind::Video,
        "messageAnimation"=>MediaKind::Animation,"messageAudio"=>MediaKind::Audio,
        "messageVoiceNote"=>MediaKind::Voice,"messageVideoNote"=>MediaKind::VideoNote,
        "messageDocument"=>MediaKind::Document,
        "messageSticker"=>match c["sticker"]["format"]["@type"].as_str()?{"stickerFormatWebp"=>MediaKind::StickerPhoto,"stickerFormatWebm"=>MediaKind::StickerVideo,"stickerFormatTgs"=>MediaKind::StickerTgs,_=>return None},
        _=>return None
    };
    // These content types have an explicit is_secret bit: fail closed on
    // incomplete/old response instead of guessing that a hidden image is safe.
    if matches!(kind,MediaKind::Photo|MediaKind::Video|MediaKind::VideoNote)&&c["is_secret"].as_bool().is_none(){return None}
    let size=|f:&Value|num(&f["size"]).max(num(&f["expected_size"]));
    let good=|f:&Value|num(&f["id"])>0&&size(f)>0&&size(f)<=kind.max() as i64&&(f["local"]["can_be_downloaded"]==true||f["local"]["is_downloading_completed"]==true);
    let f=match kind{
        MediaKind::Photo=>c["photo"]["sizes"].as_array()?.iter().map(|s|&s["photo"]).filter(|f|good(f)).max_by_key(|f|size(f))?,
        MediaKind::Video=>&c["video"]["video"],MediaKind::Animation=>&c["animation"]["animation"],MediaKind::Audio=>&c["audio"]["audio"],
        MediaKind::Voice=>&c["voice_note"]["voice"],MediaKind::VideoNote=>&c["video_note"]["video"],MediaKind::Document=>&c["document"]["document"],
        MediaKind::StickerPhoto|MediaKind::StickerVideo|MediaKind::StickerTgs=>&c["sticker"]["sticker"]
    };
    // Export only an ordinary document where the current Telegram message
    // explicitly permits it; self-destructing content has no export route.
    let export=kind==MediaKind::Document&&!hold&&v["can_be_saved"]==true&&v["self_destruct_type"].is_null()&&lifespan(v).is_none();
    good(f).then_some(Media{file:num(&f["id"]),kind,hold,export,outgoing})
}
pub fn files(v:&Value,out:&mut std::collections::BTreeSet<i64>){
    match v{Value::Object(o)=>{if v["@type"]=="file"{let id=num(&v["id"]);if id>0{out.insert(id);}}for x in o.values(){files(x,out)}},Value::Array(a)=>for x in a{files(x,out)},_=>{}}
}
/// Local lifecycle decision; no pixel or sound output until both the real
/// Telegram response and continuous hold policy permit it.
pub fn may_reveal(hold:bool,pressed:bool,focused:bool,ack:bool,valid:bool)->bool{valid&&ack&&focused&&(!hold||pressed)}
#[cfg(test)]mod media_tests{
    use super::*;use serde_json::json;
    fn photo()->Value{json!({"is_outgoing":false,"content":{"@type":"messagePhoto","is_secret":false,"photo":{"sizes":[{"photo":{"@type":"file","id":9,"size":12800,"local":{"can_be_downloaded":true}}}]}}})}
    #[test]fn ordinary_and_tap_only_media(){let mut v=photo();assert_eq!(media(&v),Some(Media{file:9,kind:MediaKind::Photo,hold:false,export:false,outgoing:false}));v["content"]["is_secret"]=json!(true);assert!(media(&v).unwrap().hold);v["self_destruct_type"]=json!({"@type":"messageSelfDestructTypeImmediately"});assert!(media(&v).is_none());v["self_destruct_type"]=Value::Null;v["is_outgoing"]=json!(true);assert!(media(&v).unwrap().outgoing);let mut ids=std::collections::BTreeSet::new();files(&v,&mut ids);assert_eq!(ids,std::collections::BTreeSet::from([9]));}
    #[test]fn voice_ttl_and_ephemeral_restrictions(){let mut v=json!({"is_outgoing":false,"self_destruct_type":{"@type":"messageSelfDestructTypeTimer","self_destruct_time":7},"content":{"@type":"messageVoiceNote","voice_note":{"voice":{"id":4,"size":123,"local":{"can_be_downloaded":true}}}}});let d=media(&v).unwrap();assert_eq!(d.kind,MediaKind::Voice);assert!(d.hold);v["self_destruct_type"]["self_destruct_time"]=json!(95);v["can_be_saved"]=json!(false);assert!(media(&v).unwrap().hold);v["ephemeral_content"]=json!({});assert!(media(&v).is_none());}
    #[test]fn export_respects_authoritative_permissions(){let mut v=json!({"is_outgoing":false,"can_be_saved":true,"content":{"@type":"messageDocument","document":{"document":{"id":4,"size":123,"local":{"can_be_downloaded":true}}}}});assert!(media(&v).unwrap().export);v["self_destruct_type"]=json!({"@type":"messageSelfDestructTypeTimer","self_destruct_time":7});assert!(!media(&v).unwrap().export);v["self_destruct_type"]=Value::Null;v["can_be_saved"]=json!(false);assert!(!media(&v).unwrap().export);}
    #[test]fn reveal_requires_ack_focus_and_hold(){assert!(!may_reveal(true,false,true,true,true));assert!(!may_reveal(true,true,true,false,true));assert!(!may_reveal(true,true,false,true,true));assert!(!may_reveal(true,true,true,true,false));assert!(may_reveal(true,true,true,true,true));assert!(may_reveal(false,false,true,true,true));}
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum SendKind{Photo,Video,Animation,Audio,Voice,VideoNote,Document,Sticker}
impl SendKind{
    pub const ALL:[Self;8]=[Self::Photo,Self::Video,Self::Animation,Self::Audio,Self::Voice,Self::VideoNote,Self::Document,Self::Sticker];
    pub fn permission(self)->&'static str{match self{Self::Photo=>"can_send_photos",Self::Video=>"can_send_videos",Self::Animation|Self::Sticker=>"can_send_other_messages",Self::Audio=>"can_send_audios",Self::Voice=>"can_send_voice_notes",Self::VideoNote=>"can_send_video_notes",Self::Document=>"can_send_documents"}}
    pub fn label(self)->&'static str{match self{Self::Photo=>"Фото",Self::Video=>"Видео MP4/H.264",Self::Animation=>"GIF или MP4-анимация",Self::Audio=>"Аудио",Self::Voice=>"Голосовое OGG/Opus",Self::VideoNote=>"Круглое видеосообщение MP4",Self::Document=>"Файл без преобразования",Self::Sticker=>"Стикер WebP"}}
    pub fn flag(self)->u16{1<<(self as u16)}
}
pub fn media_permissions(v:&Value)->u16{SendKind::ALL.into_iter().filter(|k|v[k.permission()]==true).fold(0,|mask,k|mask|k.flag())}
/// Use the actual secret chat TTL; Telegram ignores/rejects private-chat
/// per-message view-once semantics for a SecretChat. Do not populate them.
pub fn media_request(chat:i64,path:&str,caption:&str,kind:SendKind,info:crate::media_input::Info)->Option<Value>{
    use crate::media_input::Kind;
    if !is_secret(chat)||path.is_empty()||path.contains('\0'){return None}
    let normal=match kind{SendKind::Photo=>Kind::Photo,SendKind::Video=>Kind::Video,SendKind::Animation=>Kind::Animation,SendKind::Audio=>Kind::Audio,SendKind::Voice=>Kind::Voice,SendKind::VideoNote=>Kind::VideoNote,SendKind::Document=>Kind::Document,SendKind::Sticker=>{
        return Some(serde_json::json!({"@type":"sendMessage","chat_id":chat,"input_message_content":{"@type":"inputMessageSticker","sticker":{"@type":"inputSticker","sticker":{"@type":"inputFileLocal","path":path},"thumbnail":null,"width":info.width,"height":info.height},"emoji":""},"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0}}));
    }};
    let mut r=crate::media_input::request(chat,path,caption,normal,info,false,0,0);
    // Never route private source/caption through normal composer recovery.
    if let Some(obj)=r.as_object_mut(){obj.remove("@extra");}
    if kind==SendKind::Animation{r["input_message_content"]["show_caption_above_media"]=Value::Bool(false);}
    Some(r)
}
/// Bounded, sequential Ogg parser for the exact mono Opus voice-note format.
/// Granule positions count 48 kHz samples irrespective of input sample rate.
pub fn opus_duration<R:std::io::Read+std::io::Seek>(r:&mut R,len:u64)->Option<i32>{
    use std::io::SeekFrom;
    if len==0||len>256*1024*1024{return None}
    let mut at=0u64;let mut serial=None;let mut preskip=0u64;let mut max=0u64;let mut eos=false;
    for _ in 0..131072{
        if at==len{break}if len.checked_sub(at)?<27{return None}
        r.seek(SeekFrom::Start(at)).ok()?;let mut h=[0u8;27];r.read_exact(&mut h).ok()?;
        if &h[..5]!=b"OggS\0"{return None}
        let sn=u32::from_le_bytes(h[14..18].try_into().ok()?);
        if serial.is_none(){serial=Some(sn);}if serial!=Some(sn){return None}
        let granule=u64::from_le_bytes(h[6..14].try_into().ok()?);if granule!=u64::MAX{max=max.max(granule);}
        let n=h[26]as usize;let mut sizes=[0u8;255];r.read_exact(&mut sizes[..n]).ok()?;let bytes=sizes[..n].iter().map(|x|*x as u64).sum::<u64>();
        let next=at.checked_add(27+n as u64)?.checked_add(bytes)?;if next>len{return None}
        if at==0{if bytes<19||h[5]&2==0{return None}let mut b=[0u8;19];r.read_exact(&mut b).ok()?;if &b[..8]!=b"OpusHead"||b[8]!=1||b[9]!=1{return None}preskip=u16::from_le_bytes(b[10..12].try_into().ok()?)as u64;}
        eos=h[5]&4!=0;at=next;if eos&&at!=len{return None}
    }
    let samples=max.checked_sub(preskip)?;if at!=len||!eos||samples==0{return None}i32::try_from(samples.div_ceil(48000).min(86400)).ok()
}
#[cfg(test)]mod send_tests{
    use super::*;use serde_json::json;
    #[test]fn exact_permitted_secret_input_media(){let p=json!({"can_send_photos":true,"can_send_other_messages":true});assert_eq!(media_permissions(&p),SendKind::Photo.flag()|SendKind::Animation.flag()|SendKind::Sticker.flag());let chat=chat_id(5).unwrap();for (k,ty) in [(SendKind::Photo,"inputMessagePhoto"),(SendKind::Video,"inputMessageVideo"),(SendKind::Animation,"inputMessageAnimation"),(SendKind::Audio,"inputMessageAudio"),(SendKind::Voice,"inputMessageVoiceNote"),(SendKind::VideoNote,"inputMessageVideoNote"),(SendKind::Document,"inputMessageDocument"),(SendKind::Sticker,"inputMessageSticker")]{let r=media_request(chat,"C:\\original.jpg","caption",k,crate::media_input::Info::default()).unwrap();assert_eq!(r["input_message_content"]["@type"],ty);assert!(r["@extra"].is_null());assert!(r["input_message_content"]["self_destruct_type"].is_null());}assert!(media_request(7,"C:\\x","",SendKind::Photo,Default::default()).is_none());}
    #[test]fn opus_requires_mono_and_eos(){let mut b=vec![];let mut head=[0u8;27];head[..5].copy_from_slice(b"OggS\0");head[5]=2;head[26]=1;b.extend_from_slice(&head);b.push(19);b.extend_from_slice(b"OpusHead\x01\x01\0\0\x80\xbb\0\0\0\0\0");head[5]=4;head[6..14].copy_from_slice(&48000u64.to_le_bytes());b.extend_from_slice(&head);b.push(1);b.push(0);let n=b.len()as u64;assert_eq!(opus_duration(&mut std::io::Cursor::new(b.clone()),n),Some(1));b[37]=2;assert!(opus_duration(&mut std::io::Cursor::new(b),n).is_none());}
}

pub fn confirmed_deadline(at:std::time::Instant,ttl:Option<u64>,hold:bool,confirmed:bool)->Option<std::time::Instant>{if hold||!confirmed{return None}ttl.map(|n|at+std::time::Duration::from_secs(n.min(366*86400)))}
pub fn content_open_update(tag:&str)->bool{tag=="updateMessageContentOpened"}
#[cfg(test)]mod confirmation_tests{use super::*;#[test]fn rejected_view_never_expires(){let at=std::time::Instant::now();assert_eq!(confirmed_deadline(at,Some(10),false,false),None);assert_eq!(confirmed_deadline(at,Some(10),false,true),Some(at+std::time::Duration::from_secs(10)));assert_eq!(confirmed_deadline(at,Some(10),true,true),None);assert!(content_open_update("updateMessageContentOpened"));}}

/// Match the echoed request to the exact secret media viewer attempt, not
/// merely its chat window generation. Never allow ACK from a previously
/// closed viewer (even the same message/file) to authorize another viewer.
pub fn media_reply_matches(ex:&Value,chat:i64,generation:u64,token:u64,mid:i64,file:i64)->bool{
    token!=0&&ex["op"]=="secret_chat"&&num(&ex["chat"])==chat&&ex["generation"].as_u64()==Some(generation)&&ex["view_token"].as_u64()==Some(token)
    &&match ex["action"].as_str(){
        Some("media_check"|"media_open")=>mid!=0&&num(&ex["message"])==mid,
        Some("media_download")=>file>0&&num(&ex["file"])==file,
        _=>false,
    }
}
#[cfg(test)]mod media_attempt_tests{
    use super::*;
    use serde_json::json;
    #[test]fn a_late_open_ack_cannot_authorize_another_secret_view(){
        let mut ex=json!({"op":"secret_chat","chat":-2000000000001i64,"generation":2,"view_token":11,"action":"media_open","message":4,"file":0});
        assert!(media_reply_matches(&ex,-2000000000001,2,11,4,9));
        assert!(!media_reply_matches(&ex,-2000000000001,2,12,4,9));
        assert!(!media_reply_matches(&ex,-2000000000001,2,11,8,9));
        assert!(!media_reply_matches(&ex,-2000000000001,3,11,4,9));
        assert!(!media_reply_matches(&ex,-2000000000002,2,11,4,9));
        ex["action"]=json!("media_download");ex["file"]=json!(9);
        assert!(media_reply_matches(&ex,-2000000000001,2,11,4,9));
        assert!(!media_reply_matches(&ex,-2000000000001,2,11,4,10));
        ex["action"]=json!("media_delete");assert!(!media_reply_matches(&ex,-2000000000001,2,11,4,9));
    }
}
