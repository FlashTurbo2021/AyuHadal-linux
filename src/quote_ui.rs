//! Verified quote targets, stale cache invalidation and exact selected quotes.
use super::*;
use crate::{dialogs::Message,text_data};
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);

fn format_of(msg:&Message)->Value{
    let text=msg.attachment.as_ref().map(|a|a.caption.as_str()).filter(|s|!s.is_empty()).unwrap_or(&msg.text);
    crate::rich::adjust(&msg.format,text)
}
fn accessible(m:&Model,msg:&Message)->bool{
    !msg.restricted&&!msg.protected&&!m.ids.get(&msg.chat_id).is_some_and(|&i|m.chats[i].private)
}
fn target(msg:&Message)->Option<(i64,i64)>{
    let q=msg.reply.as_ref()?;
    (q.id!=0).then_some((q.chat,q.id))
}
pub unsafe fn source(a:&App,m:&Model,reply:&Message)->(Option<Message>,bool){
    let Some((chat,id))=target(reply)else{return(None,false)};
    if reply.restricted||reply.protected{return(None,false)}
    // Unknown reply chat cannot be resolved by guessing the current chat.
    let local=if chat==reply.chat_id&&(chat!=0||m.demo)&&!a.ui.borrow().quote_invalid.contains(&(chat,id))&&!a.ui.borrow().quote_revalidate.contains(&(chat,id)){
        m.row(id).map(|r|&r.data).filter(|msg|accessible(m,msg)).cloned()
    }else{None};
    if local.is_some(){return(local,false)}
    if m.demo||m.bot||reply.id<=0||id<=0{return(None,false)}
    if a.ui.borrow().quote_invalid.contains(&(chat,id)){return(None,false)}
    {
        let ui=a.ui.borrow();
        if let Some(slot)=ui.quotes.get(&reply.id){
            return(slot.as_ref().filter(|msg|accessible(m,msg)).cloned(),ui.quote_pending.contains_key(&reply.id))
        }
    }
    let token=NEXT.fetch_add(1,Ordering::Relaxed);
    let mut req=actions::replied(reply.chat_id,reply.id);
    req["@extra"]["token"]=json!(token);
    if a.send(req){
        let mut ui=a.ui.borrow_mut();
        ui.quotes.insert(reply.id,None);
        ui.quote_pending.insert(reply.id,token);
        ui.quote_targets.insert(reply.id,(chat,id));
        (None,true)
    }else{(None,false)}
}
/// A stored quote is displayed only when its current source still contains it.
/// If edited/deleted/protected, show a neutral label rather than stale content.
pub fn snippet(reply:&crate::actions::Reply,source:&Message)->String{
    if crate::rich::preview_sensitive(source){return crate::preview_privacy::HIDDEN.into()}
    let f=format_of(source);let text=text_data::source_text(&f);
    if !reply.quote.is_empty(){
        let masked=crate::rich_layout::masked(text,&f);
        if masked.contains(&reply.quote){return crate::rich::preview_excerpt(source,&reply.quote)}
        return "Цитата изменена".into()
    }
    if source.attachment.as_ref().is_some_and(|m|m.kind=="photo")&&text.is_empty(){"Фотография".into()}
    else{crate::rich::preview_message(source)}
}
pub fn verified_quote_data(msg:&Message,q:&Value)->bool{
    !msg.protected&&!msg.restricted&&text_data::num(&q["id"])==Some(msg.id)&&text_data::num(&q["chat"])==Some(msg.chat_id)
    &&q["fingerprint"].as_str()==Some(crate::rich_layout::fingerprint(&format_of(msg)).to_string().as_str())
}
pub fn valid_draft_quote(m:&Model,ui:&crate::interaction::State,id:i64)->bool{
    let q=&ui.format["reply_quote"];
    if q.is_null(){return true}
    m.row(id).map(|r|&r.data).is_some_and(|msg|text_data::num(&q["id"])==Some(id)
        &&text_data::num(&q["chat"])==Some(msg.chat_id)&&accessible(m,msg)
        &&q["fingerprint"].as_str()==Some(crate::rich_layout::fingerprint(&format_of(msg)).to_string().as_str())
        &&!ui.quote_invalid.contains(&(msg.chat_id,id))&&!ui.quote_revalidate.contains(&(msg.chat_id,id)))
}
impl App{
    pub unsafe fn quote_response(&self,v:&Value){
        let ex=&v["@extra"];
        let chat=text_data::num(&ex["chat"]).unwrap_or(0);let id=text_data::num(&ex["id"]).unwrap_or(0);
        let token=ex["token"].as_u64().unwrap_or(0);
        let m=self.model.borrow();
        if m.current_id()!=Some(chat){return}
        let Some(expected)=m.row(id).and_then(|r|target(&r.data))else{return};
        let mut ui=self.ui.borrow_mut();
        if ui.quote_pending.get(&id)!=Some(&token)||ui.quote_targets.get(&id)!=Some(&expected){return}
        ui.quote_pending.remove(&id);
        let msg=crate::dialogs::message(v).filter(|msg|msg.id==expected.1&&(expected.0==0||msg.chat_id==expected.0)
            &&accessible(&m,msg)&&!ui.quote_invalid.contains(&(msg.chat_id,msg.id)));
        if let Some(msg)=msg.as_ref(){ui.quote_targets.insert(id,(msg.chat_id,msg.id));ui.quote_revalidate.remove(&(msg.chat_id,msg.id));}
        ui.quotes.insert(id,msg);
    }
    pub unsafe fn quote_source_event(&self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or("");
        let chat=text_data::num(&v["chat_id"]).unwrap_or(0);
        if chat==0{return}
        let ids=match ty{
            "updateDeleteMessages"=>v["message_ids"].as_array().into_iter().flatten().filter_map(text_data::num).collect::<Vec<_>>(),
            "updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent"=>vec![text_data::num(&v["message_id"]).unwrap_or(0)],
            "updateChatHasProtectedContent"|"updateChatPermissions"|"updateChatBlockList"=>Vec::new(),
            _=>return,
        };
        let m=self.model.borrow();
        let mut ui=self.ui.borrow_mut();
        let mut affected=ui.quote_targets.iter().filter(|(_,r)|r.0==chat&&(ids.is_empty()||ids.contains(&r.1))).map(|(id,r)|(*id,*r)).collect::<Vec<_>>();
        if let Some(c)=m.selected(){
            for row in &c.recent{
                if let Some(r)=target(&row.data){
                    if (r.0==chat||(r.0==0&&row.data.chat_id==chat))&&(ids.is_empty()||ids.contains(&r.1)){
                        affected.push((row.data.id,(chat,r.1)));
                    }
                }
            }
        }
        let eviction=ty=="updateDeleteMessages"&&(v["from_cache"]==true||v["is_permanent"]!=true);
        let block=ty=="updateDeleteMessages"&&!eviction||ty=="updateMessageEphemeralContent"||(ty=="updateChatHasProtectedContent"&&v["has_protected_content"]==true);
        for (id,r) in affected{
            ui.quotes.remove(&id);ui.quote_pending.remove(&id);ui.quote_targets.remove(&id);
            if block{ui.quote_invalid.insert(r);}
            if eviction||matches!(ty,"updateChatPermissions"|"updateChatBlockList"){ui.quote_revalidate.insert(r);}
            if ty=="updateChatHasProtectedContent"&&v["has_protected_content"]==false{ui.quote_invalid.remove(&r);}
        }
    }
    pub unsafe fn select_quote(&self,msg:&Message){
        let m=self.model.borrow();
        if self.locked.get()||self.busy.get()||!accessible(&m,msg)||m.current_id()!=Some(msg.chat_id)||!m.can_write(){return}
        drop(m);
        let fmt=format_of(msg);
        let text=text_data::source_text(&fmt);
        if text.is_empty(){return}
        let masked=crate::rich_layout::masked(text,&fmt);
        if crate::rich::preview_sensitive(msg)&&!self.approve("Скрытый код входа","Превью скрыто. Открыть исходный текст для явного выбора цитаты?","Выбрать из оригинала"){return}
        let limit=self.text_limits().quote;
        self.busy.set(true);
        let selection=modal::select_text(self.hwnd,&format!("Выдели цитату (до {limit})"),&masked,"Ответить с цитатой");
        self.busy.set(self.locked.get());
        if self.locked.get(){return}
        let Some((a,b))=selection else{return};
        let Some(start)=text_data::edit_offset(&masked,a as usize)else{self.alert("Выбери целые символы.");return};
        let Some(end)=text_data::edit_offset(&masked,b as usize)else{self.alert("Выбери целые символы.");return};
        let quote=match text_data::quote(&fmt,start,end,limit){Ok(q)=>q,Err(e)=>{self.alert(&e);return}};
        let current={
            let m=self.model.borrow();
            if m.current_id()!=Some(msg.chat_id){return}
            m.row(msg.id).map(|r|&r.data).filter(|row|row.chat_id==msg.chat_id&&accessible(&m,row)&&format_of(row)==fmt).cloned()
        };
        let Some(current)=current else{self.alert("Исходное сообщение изменилось или недоступно.");return};
        self.compose_on(&current,false);
        let mut ui=self.ui.borrow_mut();
        if ui.reply!=Some(msg.id){return}
        if ui.format.is_null(){ui.format=json!({"text":get_text(self.editor),"entities":[]});}
        ui.format["reply_quote"]=json!({"chat":msg.chat_id,"id":msg.id,"fingerprint":crate::rich_layout::fingerprint(&fmt).to_string(),"quote":quote});
        drop(ui);self.refresh_ui();
    }
    pub fn reply_quote(&self,id:i64)->Option<Value>{
        let ui=self.ui.borrow();
        let q=&ui.format["reply_quote"];
        if text_data::num(&q["id"])!=Some(id){return None}
        Some(q["quote"].clone()).filter(Value::is_object)
    }
    pub unsafe fn validate_reply_quote(&self)->bool{
        let ui=self.ui.borrow();
        let Some(id)=ui.reply else{return true};
        let q=&ui.format["reply_quote"];
        if ui.format["_hadal_send_route"].is_object(){
            let target=ui.format["_hadal_send_route"]["target"].clone();let chat=text_data::num(&ui.format["_hadal_send_route"]["chat"]).unwrap_or(0);let quote=q.clone();drop(ui);
            return self.require_recovered_reply(chat,id,&target,&quote)
        }
        if q.is_null(){return true}
        let m=self.model.borrow();
        let ok=valid_draft_quote(&m,&ui,id);
        drop(m);drop(ui);
        if !ok{self.alert("Источник цитаты изменился или недоступен. Выбери цитату заново либо убери ответ.");}
        ok
    }
}
