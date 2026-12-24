//! Date navigation: bounded direct TDLib seek, topic-safe follow-up.
use super::*;
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);

impl App{
    pub unsafe fn history_date(&self,day:(u16,u16,u16),x:i32,y:i32){
        let m=self.model.borrow();
        let Some(chat)=m.current_id()else{return};
        if m.bot||!m.ready||self.locked.get()||self.busy.get(){return}
        let topic=self.current_topic();
        let mut days=m.selected().into_iter().flat_map(|c|c.recent.iter()).filter_map(|r|live::day(r.data.date)).collect::<Vec<_>>();
        drop(m);
        days.sort_unstable_by(|a,b|b.cmp(a));days.dedup();
        let mut list=vec![(1,"Календарь…".into()),(0,String::new())];
        list.extend(days.iter().enumerate().map(|(i,d)|(100+i,format!("{:02}.{:02}.{} · загружено",d.2,d.1,d.0))));
        let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&list,g.s(x),g.s(y));self.busy.set(self.locked.get());
        if self.locked.get()||n==0||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return}
        if n>=100 {
            if let Some(target)=days.get(n-100).copied(){
                let id={let m=self.model.borrow();m.selected().and_then(|c|c.recent.iter().rev().find(|r|live::day(r.data.date)==Some(target)).map(|r|r.data.id))};
                if let Some(id)=id{self.jump_same_topic(chat,id,topic);return}
            }
        }
        self.history_calendar(day);
    }
    pub unsafe fn history_calendar(&self,day:(u16,u16,u16)){
        let m=self.model.borrow();
        let Some(chat)=m.current_id()else{return};
        if m.bot||!m.ready||self.locked.get()||self.busy.get(){return}
        let topic=self.current_topic();
        drop(m);
        self.busy.set(true);let when=crate::date_ui::choose_history(self.hwnd,day);self.busy.set(self.locked.get());
        let Some(when)=when else{return};
        if self.locked.get()||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return}
        let Some(day)=live::day(i64::from(when))else{return};
        let token=NEXT.fetch_add(1,Ordering::Relaxed);
        self.ui.borrow_mut().day_token=token;
        if !self.send(json!({"@type":"getChatMessageByDate","chat_id":chat,"date":when,
            "@extra":{"op":"calendar_anchor","chat":chat,"topic":topic,"token":token,"day":[day.0,day.1,day.2],"when":when,"target":self.current_topic_target()}})){
            self.alert("Не удалось запросить историю по дате.");
        }
    }
    pub unsafe fn history_date_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if op!="calendar_anchor"&&op!="calendar_topic"{return false}
        let chat=live::number(&ex["chat"]);let topic=live::number(&ex["topic"])as i32;
        let token=ex["token"].as_u64().unwrap_or(0);
        if self.locked.get()||self.busy.get()||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic||self.ui.borrow().day_token!=token||self.current_topic_target()!=ex["target"]{return true}
        if v["@type"]=="error"{if !self.busy.get(){self.alert("В этот день и ранее нет доступных сообщений или история недоступна.");}return true}
        let day=(live::number(&ex["day"][0])as u16,live::number(&ex["day"][1])as u16,live::number(&ex["day"][2])as u16);
        let target=&ex["target"];let when=live::number(&ex["when"]);
        if op=="calendar_anchor"&&!target.is_null()&&!crate::text_data::in_topic(target,v){
            let id=live::number(&v["id"]);
            if id<=0||live::number(&v["chat_id"])!=chat{return true}
            self.send(json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":target,
              "query":"","sender_id":null,"from_message_id":id,"offset":0,"limit":10,"filter":null,
              "@extra":{"op":"calendar_topic","chat":chat,"topic":topic,"token":token,"day":ex["day"],"when":when,"target":target}}));
            return true
        }
        let raw=if op=="calendar_topic"{v["messages"].as_array().and_then(|list|crate::text_data::dated_candidate(list,chat,target,when))}else{Some(v)};
        let Some(raw)=raw else{self.alert("Нет сообщений в выбранной теме на эту дату или ранее.");return true};
        let id=live::number(&raw["id"]);
        if id<=0||live::number(&raw["chat_id"])!=chat||live::number(&raw["date"])>when||!crate::text_data::in_topic(target,raw){return true}
        let found=live::day(live::number(&raw["date"]));
        if found!=Some(day){
            let Some(found)=found else{return true};
            if found>day{return true}
            if !self.approve("В этот день сообщений нет",&format!("Ближайшее предыдущее сообщение от {:02}.{:02}.{}. Перейти к нему?",found.2,found.1,found.0),"Перейти"){return true}
        }
        if !self.locked.get()&&!self.busy.get()&&self.model.borrow().current_id()==Some(chat)&&self.current_topic()==topic&&self.ui.borrow().day_token==token&&self.current_topic_target()==*target{
            self.jump_same_topic(chat,id,topic);
        }
        true
    }
}
