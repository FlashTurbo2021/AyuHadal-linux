//! Recent outgoing message viewers, strictly gated by TDLib's actual permission.
use super::*;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet,VecDeque},sync::atomic::{AtomicU64,Ordering},time::{Duration,Instant}};
static NEXT:AtomicU64=AtomicU64::new(1);
#[derive(Default)]pub struct State{token:u64,chat:i64,id:i64,topic:i32,rows:Vec<(i64,i64)>,names:BTreeMap<i64,String>,queue:VecDeque<i64>,pending:BTreeSet<i64>,received:bool,deadline:Option<Instant>}
impl App{
    fn viewers_scope(&self,chat:i64,id:i64,topic:i32)->bool{let m=self.model.borrow();!self.locked.get()&&!m.stream&&!m.demo&&!m.bot&&m.ready&&m.current_id()==Some(chat)&&m.selected().is_some_and(|c|c.forum.active==topic&&c.real.as_ref().is_some_and(|d|d.kind=="group"))&&m.row(id).is_some_and(|r|r.data.out&&!r.data.pending&&!r.data.failed&&!r.data.restricted)}
    pub unsafe fn show_message_viewers(&self,id:i64){let Some(chat)=self.model.borrow().current_id()else{return};let topic=self.current_topic();if !self.viewers_scope(chat,id,topic){return}let token=NEXT.fetch_add(1,Ordering::Relaxed);self.ui.borrow_mut().viewers=State{token,chat,id,topic,deadline:Some(Instant::now()+Duration::from_secs(12)),..Default::default()};
        if !self.send(json!({"@type":"getMessageProperties","chat_id":chat,"message_id":id,"@extra":{"op":"msg_viewers","step":"rights","token":token,"chat":chat,"id":id,"topic":topic}})){self.ui.borrow_mut().viewers=State::default();self.alert("Не удалось проверить разрешение Telegram.");return}SetTimer(self.hwnd,timer_ids::VIEWERS,250,None);
    }
    fn viewer_extra(&self,step:&str)->Value{let ui=self.ui.borrow();let s=&ui.viewers;json!({"op":"msg_viewers","step":step,"token":s.token,"chat":s.chat,"id":s.id,"topic":s.topic})}
    pub unsafe fn message_viewers_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="msg_viewers"{return false}
        let (token,chat,id,topic)={let ui=self.ui.borrow();let s=&ui.viewers;(s.token,s.chat,s.id,s.topic)};
        if token==0||ex["token"].as_u64()!=Some(token)||!self.viewers_scope(chat,id,topic){return true}
        match ex["step"].as_str().unwrap_or_default(){
            "rights"=>{if v["@type"]!="messageProperties"||v["can_get_viewers"]!=true{self.ui.borrow_mut().viewers=State::default();KillTimer(self.hwnd,timer_ids::VIEWERS);self.alert("Telegram не предоставляет список прочитавших для этого сообщения.");return true}if !self.send(json!({"@type":"getMessageViewers","chat_id":chat,"message_id":id,"@extra":self.viewer_extra("rows")})){self.ui.borrow_mut().viewers=State::default();KillTimer(self.hwnd,timer_ids::VIEWERS);self.alert("Не удалось запросить список прочитавших.");}},
            "rows"=>{if v["@type"]!="messageViewers"{self.ui.borrow_mut().viewers=State::default();KillTimer(self.hwnd,timer_ids::VIEWERS);self.alert("Telegram не вернул список прочитавших. Срок доступа мог истечь.");return true}let mut rows=BTreeMap::new();for row in v["viewers"].as_array().into_iter().flatten(){let user=live::number(&row["user_id"]);if user>0{let date=live::number(&row["view_date"]);rows.entry(user).and_modify(|d:&mut i64|*d=(*d).max(date)).or_insert(date);}}
                let m=self.model.borrow();let mut ui=self.ui.borrow_mut();let s=&mut ui.viewers;s.rows=rows.into_iter().collect();s.rows.sort_by_key(|(_,date)|std::cmp::Reverse(*date));for (u,_) in &s.rows{if let Some(name)=m.users.get(u){s.names.insert(*u,name.clone());}else{s.queue.push_back(*u);}}s.received=true;s.deadline=Some(Instant::now()+Duration::from_secs(8));},
            "user"=>{let user=live::number(&ex["user"]);let mut ui=self.ui.borrow_mut();let s=&mut ui.viewers;if s.pending.remove(&user)&&v["@type"]=="user"&&live::number(&v["id"])==user{s.names.insert(user,dialogs::person(v));}},
            _=>{}
        }
        true
    }
    pub unsafe fn message_viewers_tick(&self){
        let (token,chat,id,topic)={let ui=self.ui.borrow();let s=&ui.viewers;(s.token,s.chat,s.id,s.topic)};
        if token==0||!self.viewers_scope(chat,id,topic){self.ui.borrow_mut().viewers=State::default();KillTimer(self.hwnd,timer_ids::VIEWERS);return}
        if self.busy.get(){return}
        let (received,expired,more)={let ui=self.ui.borrow();let s=&ui.viewers;(s.received,s.deadline.is_some_and(|t|Instant::now()>=t),!s.queue.is_empty()||!s.pending.is_empty())};
        if !received&&expired{self.ui.borrow_mut().viewers=State::default();KillTimer(self.hwnd,timer_ids::VIEWERS);self.alert("Telegram не ответил на запрос списка прочитавших.");return}
        if received&&(expired||!more){let s=std::mem::take(&mut self.ui.borrow_mut().viewers);KillTimer(self.hwnd,timer_ids::VIEWERS);
            let lines=s.rows.iter().map(|(user,date)|{let name=s.names.get(user).cloned().unwrap_or_else(||format!("Пользователь Telegram {user}"));let when=i32::try_from(*date).ok().filter(|v|*v>0).and_then(|unix_time|crate::date_ui::formatted(crate::date_data::DateEntity{unix_time,style:crate::date_data::Style::Absolute{date:crate::date_data::Precision::Short,time:crate::date_data::Precision::Short,weekday:false}})).unwrap_or_else(||"Дата недоступна".into());format!("{name} — {when}")}).collect::<Vec<_>>().join("\n");
            self.busy.set(true);modal::confirm(self.hwnd,&format!("Кто просмотрел ({})",s.rows.len()),if lines.is_empty(){"Telegram пока не сообщил о просмотрах."}else{&lines},"Закрыть");self.busy.set(self.locked.get());return}
        if received{let targets={let mut ui=self.ui.borrow_mut();let s=&mut ui.viewers;let mut q=Vec::new();while s.pending.len()<16{let Some(u)=s.queue.pop_front()else{break};s.pending.insert(u);q.push(u);}q};for user in targets{let mut ex=self.viewer_extra("user");ex["user"]=json!(user);if !self.send(json!({"@type":"getUser","user_id":user,"@extra":ex})){self.ui.borrow_mut().viewers.pending.remove(&user);}}}
    }
}
