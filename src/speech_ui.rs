//! Explicit per-message TDLib speech recognition, never an external upload.
use super::*;
use crate::{dialogs::Message,media::{Speech,Attachment}};
use serde_json::{json,Value};
use std::{collections::HashMap,time::{Instant,Duration},sync::atomic::{AtomicU64,Ordering}};
static TOKEN:AtomicU64=AtomicU64::new(1);
pub const TIMER:usize=crate::timer_ids::SPEECH;
const MAX:usize=128;
type Key=(i64,i64);
#[derive(Clone)]
enum Work {Checking(u64,Instant),Recognizing(u64,Instant),Refresh(u64,Instant),Error(String)}
#[derive(Debug,Default,Clone)]
struct Trial{known:bool,max_duration:i64,weekly:i64,left:i64,reset:i64}
#[derive(Default)]
pub struct State {trial:Trial,work:HashMap<Key,Work>}
fn num(v:&Value)->i64{live::number(v)}
impl Trial{
    fn text(&self)->String{
        if !self.known{return "Квота Telegram пока неизвестна; право проверяется по сообщению.".into()}
        let reset=if self.reset>0{format!(" · сброс {}",date_data::relative(self.reset.clamp(1,i32::MAX as i64) as i32,date_ui::now()))}else{String::new()};
        format!("Пробная квота: {} из {} · до {} с{}",self.left,self.weekly,self.max_duration,reset)
    }
}
fn safe(msg:&Message)->bool{msg.id>0&&msg.chat_id!=0&&!msg.protected&&!msg.restricted&&!msg.failed&&!msg.pending&&msg.attachment.as_deref().is_some_and(Attachment::can_have_speech)}
pub fn visible(msg:&Message,chat:&model::Chat,stream:bool,demo:bool,bot:bool)->bool{
    !stream&&!demo&&!bot&&!chat.private&&chat.real.as_ref().is_some_and(|d|d.kind!="secret")&&safe(msg)
}
impl App{
    fn speech_current(&self,chat:i64,id:i64)->Option<Message>{
        if self.locked.get(){return None}
        let m=self.model.borrow();
        if !m.ready||m.current_id()!=Some(chat){return None}
        let row=m.row(id)?;
        visible(&row.data,m.selected()?,m.stream,m.demo,m.bot).then(||row.data.clone())
    }
    pub(crate) fn speech_status(&self,msg:&Message)->(String,Option<String>){
        let f=self.files.borrow();
        let st=&f.speech;let key=(msg.chat_id,msg.id);
        let work=st.work.get(&key);
        let actual=msg.attachment.as_ref().map(|a|&a.speech).unwrap_or(&Speech::None);
        match actual{
            Speech::Text(t)=>("Текст речи".into(),Some(t.clone())),
            Speech::Pending(t)=>("Распознавание…".into(),Some(t.clone())),
            Speech::Error(e)=>("Распознавание не удалось".into(),Some(e.clone())),
            Speech::None=>match work{
                Some(Work::Checking(..))=>("Проверяю доступ…".into(),None),
                Some(Work::Recognizing(..)|Work::Refresh(..))=>("Распознавание…".into(),None),
                Some(Work::Error(e))=>("Повторить распознавание".into(),Some(e.clone())),
                None=>("Расшифровать речь".into(),None),
            }
        }
    }
    pub fn speech_menu_label(&self,msg:&Message)->Option<String>{
        self.speech_current(msg.chat_id,msg.id).map(|m|self.speech_status(&m).0)
    }
    pub unsafe fn speech_draw(&self,p:&Pen,msg:&Message,[x,y,w,h]:[i32;4],bg:u32){
        let (label,text)=self.speech_status(msg);
        let t=view::theme();p.pill(x,y+2,w,h-4,8,t.field,bg);
        let tip=if let Some(text)=text.filter(|s|!s.trim().is_empty()){
            format!("{label} · {}",text.split_whitespace().take(12).collect::<Vec<_>>().join(" "))
        }else{label};
        p.text(x+7,y+2,w-14,h-4,&tip,SUB,t.accent,DT_LEFT);
    }
    pub unsafe fn speech_action(&self,msg:&Message){
        let Some(msg)=self.speech_current(msg.chat_id,msg.id)else{return};
        let key=(msg.chat_id,msg.id);let Some(a)=msg.attachment.as_ref()else{return};
        let (label,text)=self.speech_status(&msg);
        let quota=self.files.borrow().speech.trial.text();
        if matches!(a.speech,Speech::Text(_)|Speech::Pending(_)){
            let stale=matches!(a.speech,Speech::Pending(_))&&self.files.borrow().speech.work.get(&key).is_none_or(|v|matches!(v,Work::Error(_)));
            let profile = self.profile();
            let guard = || self.profile() == profile && self.speech_current(key.0, key.1)
                .and_then(|m| m.attachment.map(|v| v.speech.clone()))
                .is_some_and(|s| s == a.speech);
            let title = if matches!(a.speech, Speech::Pending(_)) { "Частичная расшифровка" } else { "Расшифровка готова" };
            let desc = format!("{}\n\n{}", text.unwrap_or_default(), quota);
            let was = self.busy.replace(true);
            let refresh = modal::guarded_text(self.hwnd, title, &desc,
                if stale { "Обновить результат" } else { "Закрыть" }, &guard);
            self.busy.set(was || self.locked.get());
            if refresh && stale && guard() {
                let token=TOKEN.fetch_add(1,Ordering::Relaxed);
                self.files.borrow_mut().speech.work.insert(key,Work::Refresh(token,Instant::now()));
                if self.send(json!({"@type":"getMessage","chat_id":key.0,"message_id":key.1,"@extra":{"op":"speech_refresh","chat":key.0,"id":key.1,"token":token}})){SetTimer(self.hwnd,TIMER,1000,None);}
                else{self.files.borrow_mut().speech.work.insert(key,Work::Error("Telegram недоступен.".into()));}
                self.redraw();
            }
            return
        }
        if matches!(self.files.borrow().speech.work.get(&key),Some(Work::Checking(..)|Work::Recognizing(..)|Work::Refresh(..))){
            self.alert(&format!("{label}\n{quota}"));return
        }
        let detail=format!("Telegram распознает речь из этого голосового сообщения своим сервисом. Сторонним сервисам Hadal ничего не передаст.\n{quota}{}",text.map(|e|format!("\nПредыдущая попытка: {e}")).unwrap_or_default());
        if !self.approve("Распознать речь?",&detail,"Распознать")||self.speech_current(key.0,key.1).is_none(){return}
        let token=TOKEN.fetch_add(1,Ordering::Relaxed);
        {
            let mut f=self.files.borrow_mut();let s=&mut f.speech;
            if s.work.len()>=MAX&&!s.work.contains_key(&key){
                if let Some(old)=s.work.iter().find(|(_,v)|matches!(v,Work::Error(_))).map(|(k,_)|*k){s.work.remove(&old);}else{drop(f);self.alert("Слишком много незавершённых запросов.");return}
            }
            s.work.insert(key,Work::Checking(token,Instant::now()));
        }
        if !self.send(json!({"@type":"getMessageProperties","chat_id":key.0,"message_id":key.1,"@extra":{"op":"speech_props","chat":key.0,"id":key.1,"token":token}})){
            self.files.borrow_mut().speech.work.insert(key,Work::Error("Telegram недоступен.".into()));
        }
        SetTimer(self.hwnd,TIMER,1000,None);self.redraw();
    }
    pub unsafe fn speech_event(&self,v:&Value)->bool{
        let typ=v["@type"].as_str().unwrap_or("");
        if typ=="updateSpeechRecognitionTrial"{
            self.files.borrow_mut().speech.trial=Trial{known:true,max_duration:num(&v["max_media_duration"]).max(0),weekly:num(&v["weekly_count"]).max(0),left:num(&v["left_count"]).max(0),reset:num(&v["next_reset_date"])};
            return true
        }
        if typ=="updateMessageContent"{
            let key=(num(&v["chat_id"]),num(&v["message_id"]));
            if Attachment::parse(&v["new_content"]).is_some_and(|a|a.can_have_speech()&&!matches!(a.speech,Speech::None)){
                // Keep a pending request alive until an actual final result.
                let done=Attachment::parse(&v["new_content"]).is_some_and(|a|matches!(a.speech,Speech::Text(_)|Speech::Error(_)));
                if done{self.files.borrow_mut().speech.work.remove(&key);}
            }
            return false
        }
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if !matches!(op,"speech_props"|"speech_request"|"speech_refresh"){return false}
        let key=(num(&ex["chat"]),num(&ex["id"]));let token=ex["token"].as_u64().unwrap_or_default();
        let expected={let f=self.files.borrow();match f.speech.work.get(&key){
            Some(Work::Checking(t,_)) if op=="speech_props"=>*t==token,
            Some(Work::Recognizing(t,_)) if op=="speech_request"=>*t==token,
            Some(Work::Refresh(t,_)) if op=="speech_refresh"=>*t==token,_=>false,
        }};
        if !expected{return true}
        if op=="speech_props"{
            let allowed=self.speech_current(key.0,key.1).is_some()&&typ=="messageProperties"&&v["can_recognize_speech"]==true&&v["can_be_saved"]==true&&v["has_protected_content_by_current_user"]!=true&&v["has_protected_content_by_other_user"]!=true;
            if !allowed{
                self.files.borrow_mut().speech.work.insert(key,Work::Error(if typ=="error"{crate::media::speech_error(v)}else{"Telegram не разрешил распознавание или квота исчерпана.".into()}));
            }else{
                self.files.borrow_mut().speech.work.insert(key,Work::Recognizing(token,Instant::now()));
                if !self.send(json!({"@type":"recognizeSpeech","chat_id":key.0,"message_id":key.1,"@extra":{"op":"speech_request","chat":key.0,"id":key.1,"token":token}})){
                    self.files.borrow_mut().speech.work.insert(key,Work::Error("Telegram недоступен.".into()));
                }
            }
        }else if op=="speech_request"{
            if typ=="error"{self.files.borrow_mut().speech.work.insert(key,Work::Error(crate::media::speech_error(v)));}
            // Ok is acceptance, not actual text; wait for updateMessageContent.
        }else{
            if typ=="message"{
                if let Some(m)=dialogs::message(v).filter(|m|m.chat_id==key.0&&m.id==key.1&&safe(m)){
                    let result=m.attachment.as_ref().map(|a|a.speech.clone()).unwrap_or_default();
                    if !matches!(result,Speech::None){
                        let pending=matches!(result,Speech::Pending(_));
                        let mut model=self.model.borrow_mut();
                        if let Some(index)=model.ids.get(&key.0).copied(){
                            if let Some(row)=model.chats[index].recent.iter_mut().find(|l|l.data.id==key.1){
                                if !row.data.protected&&!row.data.restricted{if let Some(a)=row.data.attachment.as_mut(){a.speech=result;}}
                            }
                        }
                        drop(model);
                        if pending{self.files.borrow_mut().speech.work.insert(key,Work::Error("Telegram ещё обрабатывает речь. Результат появится с обновлением сообщения.".into()));}
                        else{self.files.borrow_mut().speech.work.remove(&key);}
                        self.redraw();return true
                    }
                }
            }
            self.files.borrow_mut().speech.work.insert(key,Work::Error(if typ=="error"{crate::media::speech_error(v)}else{"Telegram пока не вернул результат.".into()}));
        }
        self.redraw();true
    }
    pub unsafe fn speech_tick(&self){
        let now=Instant::now();
        let keys={let f=self.files.borrow();f.speech.work.iter().filter_map(|(key,v)|match v{
            Work::Checking(_,at)|Work::Refresh(_,at) if now.duration_since(*at)>=Duration::from_secs(20)=>Some((*key,false)),
            Work::Recognizing(_,at) if now.duration_since(*at)>=Duration::from_secs(120)=>Some((*key,true)),_=>None,
        }).collect::<Vec<_>>()};
        for (key,refresh) in keys{
            if refresh&&self.speech_current(key.0,key.1).is_some(){
                let token=TOKEN.fetch_add(1,Ordering::Relaxed);
                self.files.borrow_mut().speech.work.insert(key,Work::Refresh(token,now));
                if self.send(json!({"@type":"getMessage","chat_id":key.0,"message_id":key.1,"@extra":{"op":"speech_refresh","chat":key.0,"id":key.1,"token":token}})){continue}
            }
            self.files.borrow_mut().speech.work.insert(key,Work::Error("Ответ Telegram не получен. Открой сообщение снова или повтори позже.".into()));
        }
        if !self.files.borrow().speech.work.values().any(|v|!matches!(v,Work::Error(_))){KillTimer(self.hwnd,TIMER);}
        self.redraw();
    }
}
