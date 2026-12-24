//! Pure scoped reading helpers. Derived display only: no read receipt,
//! mutation, clipboard, file download, account persistence or second session.
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};
fn n(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Filter{Mention,Reply,Pinned,File,Link}
impl Filter{
    pub const ALL:[Self;5]=[Self::Mention,Self::Reply,Self::Pinned,Self::File,Self::Link];
    pub fn label(self)->&'static str{match self{Self::Mention=>"@ Упоминания меня",Self::Reply=>"Ответы на мои сообщения",Self::Pinned=>"Закреплённые",Self::File=>"Файлы (документы)",Self::Link=>"Ссылки"}}
}
fn slice16(text:&str,off:i64,len:i64)->Option<&str>{if off<0||len<=0{return None}let end=off.checked_add(len)?;let mut start_byte=None;let mut at=0i64;for (byte,c) in text.char_indices(){if at==off{start_byte=Some(byte);}if at==end{return text.get(start_byte?..byte)}at+=c.len_utf16()as i64;if at>end{return None}}if at==end{return text.get(start_byte?..text.len())}None}
pub fn usernames(raw:&Value,me:i64)->BTreeSet<String>{if raw["@type"]!="user"||me<=0||n(&raw["id"])!=me{return BTreeSet::new()}raw["usernames"]["active_usernames"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_')).map(str::to_ascii_lowercase).take(32).collect()}
/// Exact UTF-16 mention entity, not a substring match on somebody else's
/// displayed name. TDLib unread mention includes replies; do not conflate.
pub fn mentions_me(fmt:&Value,me:i64,names:&BTreeSet<String>)->bool{
    if me<=0{return false}let text=fmt["text"].as_str().unwrap_or_default();fmt["entities"].as_array().into_iter().flatten().take(512).any(|e|{
        let Some(visible)=slice16(text,n(&e["offset"]),n(&e["length"]))else{return false};let ty=&e["type"];match ty["@type"].as_str(){Some("textEntityTypeMentionName")=>n(&ty["user_id"])==me,Some("textEntityTypeMention")=>visible.strip_prefix('@').is_some_and(|u|names.contains(&u.to_ascii_lowercase())),_=>false}
    })
}
pub fn has_link(fmt:&Value,preview:bool)->bool{if preview{return true}let text=fmt["text"].as_str().unwrap_or_default();fmt["entities"].as_array().into_iter().flatten().take(512).any(|e|matches!(e["type"]["@type"].as_str(),Some("textEntityTypeUrl"|"textEntityTypeTextUrl"))&&slice16(text,n(&e["offset"]),n(&e["length"])).is_some())}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum ReplyOwner{Own,Other,Unknown}
/// Verify only exact same-chat source metadata. Unknown or deleted source
/// messages do not match the filter. Never fetch bodies from another chat.
pub fn reply_owner(raw:&Value,chat:i64,id:i64,me:i64)->ReplyOwner{
    if me<=0||chat==0||id<=0||raw["@type"]!="message"||n(&raw["chat_id"])!=chat||n(&raw["id"])!=id{return ReplyOwner::Unknown}
    if raw["is_outgoing"]==true||raw["sender_id"]["@type"]=="messageSenderUser"&&n(&raw["sender_id"]["user_id"])==me{ReplyOwner::Own}else if raw["is_outgoing"].as_bool().is_some()||raw["sender_id"].is_object(){ReplyOwner::Other}else{ReplyOwner::Unknown}
}
pub fn verify_replies(response:&Value,chat:i64,ids:&[i64],me:i64)->BTreeMap<i64,ReplyOwner>{let mut out=ids.iter().map(|id|(*id,ReplyOwner::Unknown)).collect::<BTreeMap<_,_>>();if response["@type"]=="messages"{let mut seen=BTreeSet::new();for raw in response["messages"].as_array().into_iter().flatten().take(ids.len().min(100)){let id=n(&raw["id"]);if !out.contains_key(&id){continue}if !seen.insert(id){out.insert(id,ReplyOwner::Unknown);continue}out.insert(id,reply_owner(raw,chat,id,me));}}out}
#[derive(Clone,Debug,PartialEq,Eq)]pub enum Lane{All,Forum(i32),Thread{thread:i64,origin_chat:i64,origin_message:i64},Saved(i64)}
impl Lane{
    pub fn target(&self)->Value{match *self{Self::All=>Value::Null,Self::Forum(id)=>json!({"@type":"messageTopicForum","forum_topic_id":id}),Self::Thread{thread,..}=>json!({"@type":"messageTopicThread","message_thread_id":thread}),Self::Saved(id)=>json!({"@type":"messageTopicSavedMessages","saved_messages_topic_id":id})}}
    pub fn request(&self,chat:i64,from:i64)->Option<Value>{if chat==0||crate::secret_data::is_secret(chat)||from<0{return None}let mut req=match *self{
        Self::All=>json!({"@type":"getChatHistory","chat_id":chat,"only_local":false}),
        Self::Forum(id)if id>0=>json!({"@type":"getForumTopicHistory","chat_id":chat,"forum_topic_id":id}),
        Self::Thread{thread,origin_chat,origin_message}if thread>0&&origin_chat!=0&&origin_message>0&&!crate::secret_data::is_secret(origin_chat)=>json!({"@type":"getMessageThreadHistory","chat_id":origin_chat,"message_id":origin_message}),
        Self::Saved(id)if id!=0=>json!({"@type":"getSavedMessagesTopicHistory","saved_messages_topic_id":id}),_=>return None
    };req["from_message_id"]=json!(from);req["offset"]=json!(0);req["limit"]=json!(48);Some(req)}
    pub fn origin(&self)->Option<i64>{match *self{Self::Thread{origin_chat,..}=>Some(origin_chat),_=>None}}
    pub fn accepts(&self,chat:i64,raw:&Value)->bool{n(&raw["chat_id"])==chat&&crate::text_data::in_topic(&self.target(),raw)}
}
pub fn exact_chat(chat:i64,raw:&Value)->bool{
    raw["@type"]=="chat"&&n(&raw["id"])==chat&&chat!=0&&!crate::secret_data::is_secret(chat)&&raw["has_protected_content"]==false&&raw["message_auto_delete_time"].as_i64()==Some(0)&&match raw["type"]["@type"].as_str(){Some("chatTypePrivate")=>true,Some("chatTypeBasicGroup")=>n(&raw["type"]["basic_group_id"])>0,Some("chatTypeSupergroup")=>n(&raw["type"]["supergroup_id"])>0,_=>false}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Mode{Pair,Scene}
#[derive(Debug,PartialEq,Eq)]pub struct Projected{pub id:i64,pub date:i64,pub out:bool,pub sender:i64,pub sender_chat:bool,pub text:String,pub preview:Option<Vec<u8>>}
impl Drop for Projected{fn drop(&mut self){unsafe{for b in self.text.as_bytes_mut(){std::ptr::write_volatile(b,0)}if let Some(bytes)=self.preview.as_mut(){for b in bytes{std::ptr::write_volatile(b,0)}}}}}
fn visible_text(fmt:&Value,mode:Mode)->String{
    let raw=fmt["text"].as_str().unwrap_or_default();let mut s=crate::rich_semantics::masked(raw,fmt);
    // In the capture window, even visible contact/URL text can disclose hidden
    // destinations or tokens. Keep it generic rather than making live links.
    if mode==Mode::Scene{
        let sensitive=fmt["entities"].as_array().into_iter().flatten().filter(|e|matches!(e["type"]["@type"].as_str(),Some("textEntityTypeUrl"|"textEntityTypeTextUrl"|"textEntityTypeEmailAddress"|"textEntityTypePhoneNumber"|"textEntityTypeMention"|"textEntityTypeMentionName"))).map(|e|(n(&e["offset"]),n(&e["length"]))).collect::<Vec<_>>();
        if !sensitive.is_empty(){let words=s.encode_utf16().enumerate().map(|(i,u)|if sensitive.iter().any(|(o,l)|*o>=0&&*l>0&&i as i64>=*o&&(i as i64)<o.saturating_add(*l)){0x2022}else{u}).collect::<Vec<_>>();unsafe{for b in s.as_bytes_mut(){std::ptr::write_volatile(b,0)}}s=String::from_utf16_lossy(&words);}
    }s
}
/// No media handle, filename for protected media, quote origin, markup or
/// external action survives the projection. Only already-authorized ordinary
/// raw message text/caption is rendered. Never use this for actual sends.
pub fn project(raw:&Value,chat:i64,lane:&Lane,mode:Mode)->Option<Projected>{
    if raw["@type"]!="message"||!lane.accepts(chat,raw)||!crate::archive_data::message_allowed(raw)||n(&raw["date"])<=0{return None}
    let c=&raw["content"];let ty=c["@type"].as_str()?;
    if matches!(ty,"messagePaidMedia"|"messageStory"|"messageUnsupported"|"messageInvoice"|"messagePassportDataSent"|"messagePassportDataReceived"){return None}
    let sender=n(&raw["sender_id"]["user_id"]).max(0);let sender_chat=raw["sender_id"]["@type"]=="messageSenderChat";let sender=if sender_chat{n(&raw["sender_id"]["chat_id"])}else{sender};
    let fmt=if ty=="messageText"{&c["text"]}else{&c["caption"]};let raw_text=fmt["text"].as_str().unwrap_or_default();
    let sensitive=crate::preview_privacy::sensitive(chat,sender,raw_text);let preview=if mode==Mode::Pair&&!sensitive&&ty=="messagePhoto"&&c["has_spoiler"]==false&&c["is_secret"]==false{let mini=&c["photo"]["minithumbnail"];if (1..=100).contains(&n(&mini["width"]))&&(1..=100).contains(&n(&mini["height"])){mini["data"].as_str().and_then(|s|crate::calls_data::b64_decode(s,16*1024)).filter(|b|crate::archive_data::image_bytes_valid(b))}else{None}}else{None};
    let caption=visible_text(fmt,mode);let label=match ty{"messageText"=>"","messagePhoto"=>if preview.is_some(){"Фото · миниатюра"}else{"Фото · без изображения"},"messageVideo"=>"Видео · без видео","messageDocument"=>"Файл · без загрузки","messageAudio"=>"Аудио · без воспроизведения","messageVoiceNote"=>"Голосовое · без воспроизведения","messageVideoNote"=>"Видеосообщение","messageAnimation"=>"Анимация","messageSticker"=>"Стикер","messagePoll"=>"Опрос","messageChecklist"=>"Список задач","messageLocation"|"messageVenue"|"messageLiveLocation"=>"Геопозиция · скрыта","messageContact"=>"Контакт · скрыт",_=>"Служебное сообщение"};

    let text=if sensitive{crate::preview_privacy::HIDDEN.into()}else if label.is_empty(){crate::preview_privacy::redact(chat,sender,raw_text,&caption)}else if caption.is_empty(){label.into()}else{format!("{label}\n{}",crate::preview_privacy::redact(chat,sender,raw_text,&caption))};
    // Bound the isolated display independently of the main history. Telegram
    // text/caption limits fit normally; malformed excessive rows are labelled.
    let clipped=text.chars().filter(|c|!c.is_control()||matches!(c,'\n'|'\t')).filter(|c|!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(8192).collect::<String>();let truncated=text.chars().count()>8192;let mut text=clipped;if truncated{text.push_str("\n… сокращено");}if text.is_empty(){text="Сообщение".into()}
    Some(Projected{id:n(&raw["id"]),date:n(&raw["date"]),out:raw["is_outgoing"]==true,sender,sender_chat,text,preview})
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn exact_mention_utf16_and_usernames(){let names=BTreeSet::from(["myname".into()]);let f=json!({"text":"😀 @MyName и @MyName2","entities":[{"offset":3,"length":7,"type":{"@type":"textEntityTypeMention"}}]});assert!(mentions_me(&f,5,&names));let mut wrong=f.clone();wrong["entities"][0]["offset"]=json!(1);assert!(!mentions_me(&wrong,5,&names));let named=json!({"text":"Сеня","entities":[{"offset":0,"length":4,"type":{"@type":"textEntityTypeMentionName","user_id":5}}]});assert!(mentions_me(&named,5,&BTreeSet::new()));assert!(!mentions_me(&named,6,&names));let u=json!({"@type":"user","id":5,"usernames":{"active_usernames":["MyName"]}});assert_eq!(usernames(&u,5),names);assert!(usernames(&u,6).is_empty());}
    #[test]fn link_only_semantic_ranges(){let f=json!({"text":"ссылка","entities":[{"offset":0,"length":6,"type":{"@type":"textEntityTypeTextUrl","url":"https://example.org"}}]});assert!(has_link(&f,false));assert!(!has_link(&json!({"text":"http://copied"}),false));assert!(has_link(&Value::Null,true));}
    #[test]fn replies_bound_to_original_chat_and_source(){let good=json!({"@type":"message","id":10,"chat_id":7,"is_outgoing":true});let wrong=json!({"@type":"message","id":11,"chat_id":8,"is_outgoing":true});let r=verify_replies(&json!({"@type":"messages","messages":[good,wrong,null]}),7,&[10,11,12],5);assert_eq!(r[&10],ReplyOwner::Own);assert_eq!(r[&11],ReplyOwner::Unknown);assert_eq!(r[&12],ReplyOwner::Unknown);}
    fn msg()->Value{json!({"@type":"message","id":10,"chat_id":7,"date":100,"can_be_saved":true,"sender_id":{"@type":"messageSenderUser","user_id":30},"content":{"@type":"messageText","text":{"text":"Ссылка https://example.org и пароль","entities":[{"offset":7,"length":19,"type":{"@type":"textEntityTypeUrl"}},{"offset":29,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]}}})}
    #[test]fn isolated_projection_blocks_protected_wrong_scope_and_otp(){let mut v=msg();let lane=Lane::All;let p=project(&v,7,&lane,Mode::Scene).unwrap();assert!(!p.text.contains("https://"));assert!(!p.text.contains("пароль"));assert!(project(&v,8,&lane,Mode::Pair).is_none());assert!(project(&v,7,&Lane::Forum(3),Mode::Pair).is_none());v["can_be_saved"]=json!(false);assert!(project(&v,7,&lane,Mode::Scene).is_none());v["can_be_saved"]=json!(true);v["self_destruct_in"]=json!(1.0);assert!(project(&v,7,&lane,Mode::Pair).is_none());v["self_destruct_in"]=json!(0.0);v["content"]=json!({"@type":"messageText","text":{"text":"login code: 000000"}});assert_eq!(project(&v,7,&lane,Mode::Scene).unwrap().text,crate::preview_privacy::HIDDEN);}
    #[test]fn native_page_routes_never_actions(){for lane in [Lane::All,Lane::Forum(5),Lane::Thread{thread:10,origin_chat:7,origin_message:6},Lane::Saved(5)]{let q=lane.request(7,0).unwrap();assert!(q["@type"].as_str().unwrap().starts_with("get"));assert!(q.get("force_read").is_none());assert_eq!(q["limit"],48);}assert!(Lane::All.request(crate::secret_data::chat_id(1).unwrap(),0).is_none());}
    #[test]fn only_pair_ordinary_photo_carries_embedded_thumbnail(){
        let bytes=include_bytes!("../fixtures/reading-mini.jpg");let lane=Lane::All;let mut v=msg();v["content"]=json!({"@type":"messagePhoto","has_spoiler":false,"is_secret":false,"photo":{"minithumbnail":{"width":80,"height":53,"data":crate::calls_data::b64_encode(bytes)}},"caption":{"text":"ordinary photo"}});
        assert_eq!(project(&v,7,&lane,Mode::Pair).unwrap().preview.as_deref(),Some(bytes.as_slice()));
        assert!(project(&v,7,&lane,Mode::Scene).unwrap().preview.is_none());
        v["content"]["has_spoiler"]=json!(true);assert!(project(&v,7,&lane,Mode::Pair).unwrap().preview.is_none());
        v["content"]["has_spoiler"]=json!(false);v["can_be_saved"]=json!(false);assert!(project(&v,7,&lane,Mode::Pair).is_none());
    }
    #[test]fn explicit_chat_protection_gate(){let mut c=json!({"@type":"chat","id":7,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0});assert!(exact_chat(7,&c));assert!(!exact_chat(8,&c));c["has_protected_content"]=json!(true);assert!(!exact_chat(7,&c));c["has_protected_content"]=json!(false);c["message_auto_delete_time"]=json!(12);assert!(!exact_chat(7,&c));}
}
