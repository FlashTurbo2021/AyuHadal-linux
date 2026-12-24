//! Fresh TDLib validation for a reply restored from the encrypted send ledger.
//! No cached body is authority and an inaccessible reply is never silently removed.
use super::*;
use serde_json::{json,Value};
use std::{time::{Instant,Duration},sync::atomic::{AtomicU64,Ordering}};
static NEXT:AtomicU64=AtomicU64::new(1);
#[derive(Clone,PartialEq,Eq)]
struct Key{chat:i64,id:i64,topic:Value,quote:Value}
pub struct Check{key:Key,token:u64,stage:u8,at:Instant}
impl App{
    pub fn recovered_reply_valid(&self,chat:i64,id:i64,target:&Value,quote:&Value)->bool{
        let key=Key{chat,id,topic:target.clone(),quote:quote.clone()};
        self.ui.borrow().recovery_reply.as_ref().is_some_and(|c|c.key==key&&c.stage==2&&c.at.elapsed()<Duration::from_secs(45))
    }
    pub unsafe fn require_recovered_reply(&self,chat:i64,id:i64,target:&Value,quote:&Value)->bool{
        if self.recovered_reply_valid(chat,id,target,quote){return true}
        if self.locked.get()||id<=0||self.model.borrow().current_id()!=Some(chat){return false}
        let key=Key{chat,id,topic:target.clone(),quote:quote.clone()};
        if self.ui.borrow().recovery_reply.as_ref().is_some_and(|c|c.key==key&&c.stage<2&&c.at.elapsed()<Duration::from_secs(15)){self.alert("Проверяю исходное сообщение. Повтори отправку после проверки.");return false}
        let token=NEXT.fetch_add(1,Ordering::Relaxed);
        if self.send(json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"recovery_reply_message","token":token}})){
            self.ui.borrow_mut().recovery_reply=Some(Check{key,token,stage:0,at:Instant::now()});
            self.alert("Проверяю доступ к исходному сообщению. Повтори действие после ответа Telegram.");
        }else{self.alert("Telegram недоступен. Ответ не отправлен.");}
        false
    }
    pub unsafe fn recovery_reply_event(&self,v:&Value)->bool{
        let op=v["@extra"]["op"].as_str().unwrap_or_default();
        if !matches!(op,"recovery_reply_message"|"recovery_reply_properties"){
            let ty=v["@type"].as_str().unwrap_or_default();
            if matches!(ty,"updateDeleteMessages"|"updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateChatPermissions"|"updateSupergroup"|"updateBasicGroup"){
                self.ui.borrow_mut().recovery_reply=None;
            }
            return false
        }
        let mut ui=self.ui.borrow_mut();
        let Some(c)=ui.recovery_reply.as_mut().filter(|c|v["@extra"]["token"].as_u64()==Some(c.token))else{return true};
        let valid=!self.locked.get()&&self.model.borrow().current_id()==Some(c.key.chat)&&c.at.elapsed()<Duration::from_secs(15);
        if valid&&op=="recovery_reply_message"&&c.stage==0{
            let k=&c.key;
            let verified=v["@type"]=="message"&&text_data::num(&v["id"])==Some(k.id)&&text_data::num(&v["chat_id"])==Some(k.chat)&&v["sending_state"].is_null()&&text_data::in_topic(&k.topic,v)&&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null();
            let quote_ok=k.quote.is_null()||crate::dialogs::message(v).is_some_and(|m|crate::quote_ui::verified_quote_data(&m,&k.quote));
            if verified&&quote_ok&&self.send(json!({"@type":"getMessageProperties","chat_id":k.chat,"message_id":k.id,"@extra":{"op":"recovery_reply_properties","token":c.token}})){c.stage=1;return true}
        }else if valid&&op=="recovery_reply_properties"&&c.stage==1&&v["@type"]=="messageProperties"&&v["can_be_replied"]==true&&(c.key.quote.is_null()||v["can_be_saved"]==true){
            c.stage=2;c.at=Instant::now();return true
        }
        ui.recovery_reply=None;drop(ui);
        if !self.locked.get()&&!self.busy.get(){self.alert("Источник ответа изменился или Telegram не подтвердил право ответа. Черновик сохранён.");}true
    }
}
