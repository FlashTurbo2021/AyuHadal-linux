//! Explicit Telegram translation, with a fresh message/property check before
//! the server operation and an authorization guard around the native preview.
//! No external text service, cache, database or WebView.
use super::*;
use serde_json::{json,Value};
use crate::dialogs::Message;
use std::time::{Duration,Instant};
use std::sync::atomic::{AtomicU64,Ordering};
static TOKEN:AtomicU64=AtomicU64::new(1);
pub const TIMER:usize=crate::timer_ids::TRANSLATION;
const LANGS:&[(&str,&str)]=&[("ru","Русский"),("en","Английский"),("uk","Украинский"),("de","Немецкий"),("fr","Французский"),("es","Испанский"),("it","Итальянский"),("pl","Польский"),("zh-Hans","Китайский (упрощённый)"),("ja","Японский"),("ko","Корейский"),("tr","Турецкий"),("ar","Арабский")];
const CODES:&str="af sq am ar hy az eu be bn bs bg ca ceb zh-CN zh zh-Hans zh-TW zh-Hant co hr cs da nl en eo et fi fr fy gl ka de el gu ht ha haw he iw hi hmn hu is ig id in ga it ja jv kn kk km rw ko ku ky lo la lv lt lb mk mg ml mt mi mr mn my ne no ny or ps fa pl pt pt-BR pa ro ru sm gd sr st sn sd si sk sl so es su sw sv tl tg ta tt te th tr tk uk ur ug uz vi cy xh yi ji yo zu";
fn supported(code:&str)->bool{CODES.split_whitespace().any(|c|c==code)}
#[derive(Clone)]pub struct Pending{token:u64,chat:i64,id:i64,topic:Value,profile:String,hash:u64,lang:String,phase:u8,at:Instant}
fn safe(msg:&Message)->bool{msg.id>0&&msg.chat_id!=0&&!msg.pending&&!msg.failed&&!msg.restricted&&!msg.protected&&!msg.local_deleted&&msg.archive_safe
    &&!crate::secret_data::is_secret(msg.chat_id)&&!crate::rich::preview_sensitive(msg)&&msg.format["text"].as_str().is_some_and(|s|!s.trim().is_empty())}
fn combined(original:&Value,translated:&Value,lang:&str)->Option<(String,Value)>{
    let a=original["text"].as_str()?;let b=translated["text"].as_str()?;
    if a.len()>65536||b.len()>65536||a.contains('\0')||b.contains('\0')||b.trim().is_empty(){return None}
    let first="Оригинал\n";let middle=format!("\n\nПеревод ({lang})\n");let whole=format!("{first}{a}{middle}{b}");let mut entities=vec![json!({"offset":0,"length":8,"type":{"@type":"textEntityTypeBold"}}),json!({"offset":(first.encode_utf16().count()+a.encode_utf16().count()+2),"length":format!("Перевод ({lang})").encode_utf16().count(),"type":{"@type":"textEntityTypeBold"}})];
    for (text,fmt,base) in [(a,original,first.encode_utf16().count()),(b,translated,first.encode_utf16().count()+a.encode_utf16().count()+middle.encode_utf16().count())]{
        let units=text.encode_utf16().count();
        for entity in fmt["entities"].as_array().into_iter().flatten().take(512){
            let start=entity["offset"].as_i64().and_then(|n|usize::try_from(n).ok());let len=entity["length"].as_i64().and_then(|n|usize::try_from(n).ok());
            if let (Some(start),Some(len))=(start,len){if len>0&&start.checked_add(len).is_some_and(|end|end<=units){let mut e=entity.clone();e["offset"]=json!(base+start);entities.push(e);}}
        }
    }
    Some((whole.clone(),json!({"text":whole,"entities":entities})))
}
impl App{
    pub fn translation_available(&self,msg:&Message)->bool{
        if self.locked.get()||!safe(msg){return false}
        let m=self.model.borrow();m.ready&&!m.demo&&!m.bot&&!m.stream&&m.current_id()==Some(msg.chat_id)&&m.selected().is_some_and(|c|!c.private)&&m.row(msg.id).is_some_and(|r|safe(&r.data))&&!self.resume.borrow().dev_archive.policy.denied(msg.chat_id)
    }
    fn translation_valid(&self,p:&Pending)->bool{
        if self.locked.get()||self.profile().is_none_or(|pr|pr.id!=p.profile){return false}
        let m=self.model.borrow();let valid=m.current_id()==Some(p.chat)&&m.selected().is_some_and(|c|c.forum.target()==p.topic&&!c.private)&&!m.stream&&m.row(p.id).is_some_and(|r|safe(&r.data)&&crate::rich_semantics::fingerprint(&r.data.format)==p.hash);
        valid&&!self.resume.borrow().dev_archive.policy.denied(p.chat)
    }
    pub unsafe fn translation_start(&self,msg:&Message,x:i32,y:i32){
        if !self.translation_available(msg)||self.ui.borrow().translation.is_some(){return}
        let g=self.geo.get();let options=LANGS.iter().enumerate().map(|(i,(_,name))|(1+i,(*name).into())).chain(std::iter::once((100,"Другой язык (ISO-код)…".into()))).collect::<Vec<_>>();
        let old=self.busy.replace(true);let n=popup::show(self.hwnd,&options,g.s(x),g.s(y));self.busy.set(old||self.locked.get());
        let lang=if n==100{let prior=self.busy.replace(true);let result=modal::prompt(self.hwnd,"Язык перевода","Код языка Telegram, например pt-BR или zh-Hant",false,12);self.busy.set(prior||self.locked.get());let Some(code)=result else{return};let code=code.trim().to_owned();if !supported(&code){self.alert("Этот код языка Telegram не поддерживается.");return}code}
            else{let Some((code,_))=n.checked_sub(1).and_then(|i|LANGS.get(i))else{return};(*code).to_owned()};
        if !self.translation_available(msg){return}
        if crate::rich_semantics::has_spoiler(&msg.format)&&!self.approve("Перевести сообщение со спойлером?","Перевод может раскрыть скрытый текст. Перевод выполняет сам Telegram.","Перевести"){return}
        let Some(profile)=self.profile()else{return};let target=self.current_topic_target();
        let p=Pending{token:TOKEN.fetch_add(1,Ordering::Relaxed),chat:msg.chat_id,id:msg.id,topic:target,profile:profile.id,hash:crate::rich_semantics::fingerprint(&msg.format),lang,phase:0,at:Instant::now()};
        self.translation_request(p,0,json!({"@type":"getMessage","chat_id":msg.chat_id,"message_id":msg.id}));
    }
    unsafe fn translation_request(&self,mut p:Pending,phase:u8,mut request:Value){
        if !self.translation_valid(&p){return}
        p.phase=phase;p.at=Instant::now();request["@extra"]=json!({"op":"translation","token":p.token,"phase":phase});
        if self.send(request){self.ui.borrow_mut().translation=Some(p);SetTimer(self.hwnd,TIMER,1000,None);}
        else{self.ui.borrow_mut().translation=None;self.alert("Telegram не принял запрос перевода.");}
    }
    pub unsafe fn translation_tick(&self){
        let pending=self.ui.borrow().translation.clone();if let Some(p)=pending{if self.translation_valid(&p)&&p.at.elapsed()<Duration::from_secs(30){return}self.ui.borrow_mut().translation=None;if self.translation_valid(&p){self.alert("Telegram не ответил вовремя. Повтори перевод.");}}
        KillTimer(self.hwnd,TIMER);
    }
    pub unsafe fn translation_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="translation"{return false}
        let pending=self.ui.borrow().translation.clone();let Some(p)=pending else{return true};
        if ex["token"].as_u64()!=Some(p.token)||ex["phase"].as_u64()!=Some(u64::from(p.phase)){return true}
        self.ui.borrow_mut().translation=None;KillTimer(self.hwnd,TIMER);
        if !self.translation_valid(&p){return true}
        if v["@type"]=="error"{let error=v["message"].as_str().unwrap_or("Перевод недоступен");self.alert(&format!("Telegram: {error}"));return true}
        match p.phase{
            0 if v["@type"]=="message"&&live::number(&v["id"])==p.id&&live::number(&v["chat_id"])==p.chat&&crate::archive_data::message_allowed(v)&&crate::text_data::in_topic(&p.topic,v)&&dialogs::message(v).is_some_and(|m|safe(&m)&&crate::rich_semantics::fingerprint(&m.format)==p.hash)=>{
                let (chat,id)=(p.chat,p.id);self.translation_request(p,1,json!({"@type":"getMessageProperties","chat_id":chat,"message_id":id}));
            }
            1 if v["@type"]=="messageProperties"&&v["can_be_saved"]==true&&v["has_protected_content_by_current_user"]!=true&&v["has_protected_content_by_other_user"]!=true=>{
                let request=json!({"@type":"translateMessageText","chat_id":p.chat,"message_id":p.id,"to_language_code":p.lang,"tone":""});self.translation_request(p,2,request);
            }
            2 if v["@type"]=="formattedText"=>{
                let original={let m=self.model.borrow();m.row(p.id).map(|r|r.data.format.clone())};
                if let Some((text,format))=original.and_then(|original|combined(&original,v,&p.lang)){
                    let guard=||self.translation_valid(&p);let old=self.busy.replace(true);
                    modal::rich_preview(self.hwnd,"Перевод Telegram",&text,&format,None,None,&guard);self.busy.set(old||self.locked.get());
                }else{self.alert("Telegram вернул неполный перевод.");}
            }
            _=>self.alert("Telegram не подтвердил доступ к этому сообщению."),
        }true
    }
}
#[cfg(test)]mod tests{
use super::*;
#[test]fn combined_offsets_are_utf16_and_invalid_entities_ignored(){let a=json!({"text":"😀abc","entities":[{"offset":2,"length":3,"type":{"@type":"textEntityTypeItalic"}}]});let b=json!({"text":"abc","entities":[{"offset":0,"length":3,"type":{"@type":"textEntityTypeBold"}},{"offset":4,"length":9,"type":{"@type":"textEntityTypeCode"}}]});let(s,f)=combined(&a,&b,"en").unwrap();assert_eq!(f["text"],s);assert_eq!(f["entities"].as_array().unwrap().len(),4);assert_eq!(f["entities"][2]["offset"],11);assert!(supported("pt-BR")&&!supported("invalid"));}
}
