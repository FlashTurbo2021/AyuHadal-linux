//! Navigation for server-authoritative unread mentions/replies and reactions.
//! Only one requested ID is viewed, and only after it becomes visible.
use super::*;
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Mention,Reaction}
impl Kind{
    fn filter(self)->&'static str{match self{Self::Mention=>"searchMessagesFilterUnreadMention",Self::Reaction=>"searchMessagesFilterUnreadReaction"}}
    fn glyph(self)->&'static str{match self{Self::Mention=>"@",Self::Reaction=>"♥"}}
}
pub use crate::history_logic::Counts;
pub struct Jump {
    token:u64,chat:i64,topic:i32,kind:Kind,from:i64,pages:u32,best:Option<i64>,
}
impl Jump {
    fn request(&self)->Value{
        json!({"@type":"searchChatMessages","chat_id":self.chat,"topic_id":topics::target(self.topic),
            "query":"","sender_id":null,"from_message_id":self.from,"offset":0,"limit":100,
            "filter":{"@type":self.kind.filter()},"@extra":{"op":"unread_jump","token":self.token,"chat":self.chat}})
    }
}
pub fn active_counts(chat:&Chat)->Counts{
    if chat.forum.active>0{
        chat.forum.topics.iter().find(|t|t.id==chat.forum.active).map_or(Counts::default(),|t|t.events)
    }else{chat.events}
}
pub unsafe fn draw(p:&Pen,m:&Model,a:&App,bottom:i32){
    let Some(c)=m.selected()else{return};
    if a.reading_filter_active_for(m)||m.stream||m.demo||m.bot||!m.ready||!a.ui.borrow().selected.is_empty()||!a.ui.borrow().forward.is_empty(){return}
    let counts=active_counts(c);
    let mut y=bottom-54-if a.history_jump_visible(){46}else{0};
    let x=p.g.w-68;
    if x<p.g.side+16{return}
    let theme=view::theme();
    let mut ui=a.ui.borrow_mut();
    for (kind,num) in [(Kind::Reaction,counts.reactions),(Kind::Mention,counts.mentions)]{
        if num==0||y<HEAD+4{continue}
        let r=[x,y,53,36];
        p.pill(x,y,53,36,14,theme.field,theme.wall);
        let label=if ui.unread_jump.as_ref().is_some_and(|j|j.kind==kind){"…".into()}
            else{format!("{} {}",kind.glyph(),if num>99{"99+".into()}else{num.to_string()})};
        p.text(x,y,53,36,&label,BOLD,theme.ink,DT_CENTER);
        ui.unread_hits.push((r,kind));y-=42;
    }
}
impl App{
    pub unsafe fn unread_click(&self,x:i32,y:i32)->bool{
        let hit=self.ui.borrow().unread_hits.iter().find(|(r,_)|(r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y)).map(|(_,k)|*k);
        let Some(kind)=hit else{return false};
        let m=self.model.borrow();
        if m.stream||m.demo||m.bot||!m.ready{return true}
        let Some(chat)=m.current_id()else{return true};
        drop(m);
        let topic=self.current_topic();
        let token=NEXT.fetch_add(1,Ordering::Relaxed);
        let jump=Jump{token,chat,topic,kind,from:0,pages:0,best:None};
        let query=jump.request();
        if self.send(query){
            self.ui.borrow_mut().unread_jump=Some(jump);self.redraw();
        }else{self.alert("Не удалось запросить непрочитанные события.");}
        true
    }
    pub unsafe fn unread_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];
        if ex["op"]=="unread_mark"{
            if v["@type"]=="error" && self.model.borrow().current_id()==Some(live::number(&ex["chat"])) && !self.busy.get(){
                self.alert("Telegram не подтвердил прочтение события.");
            }return true
        }
        if ex["op"]!="unread_jump"{return false}
        let token=ex["token"].as_u64().unwrap_or_default();
        let mut jump={
            let mut ui=self.ui.borrow_mut();
            if ui.unread_jump.as_ref().is_none_or(|j|j.token!=token){return true}
            ui.unread_jump.take().unwrap()
        };
        if self.model.borrow().stream || self.model.borrow().current_id()!=Some(jump.chat) || self.current_topic()!=jump.topic {return true;}
        let Some((best,next))=crate::history_logic::unread_page(v,jump.chat,jump.topic,jump.best)else{
            self.alert("Telegram не вернул непрочитанные события.");self.redraw();return true
        };
        jump.best=best;
        if next>0 && next==jump.from {
            self.alert("Telegram не подтвердил начало списка непрочитанных.");self.redraw();return true;
        }
        jump.pages+=1;
        if next>0 && next!=jump.from && jump.pages<100{
            jump.from=next;
            if self.send(jump.request()){self.ui.borrow_mut().unread_jump=Some(jump);return true;}
            self.alert("Не удалось найти начало списка непрочитанных.");self.redraw();return true;
        }
        if next>0 && jump.pages>=100{
            self.alert("Слишком много непрочитанных событий. Начало списка не подтверждено.");self.redraw();return true;
        }
        let Some(id)=jump.best else {self.alert("Новых упоминаний или реакций больше нет.");self.redraw();return true;};
        let chat=jump.chat;let topic=jump.topic;
        {
            let mut m=self.model.borrow_mut();
            let idx=m.active;let c=&mut m.chats[idx];
            c.position=Some((id,HEAD+64));c.highlight=id;
        }
        // Re-anchor even if loaded: ordinary bottom-of-chat read handling
        // must not mark newer messages during an explicit event jump.
        self.ui.borrow_mut().unread_mark=Some((chat,topic,id));
        self.open_chat(None,Some(chat));self.redraw();true
    }
    pub fn unread_visible(&self,chat:i64,topic:i32,id:i64,stream:bool){
        if self.reading_filter_active(){return}
        let matching=self.ui.borrow().unread_mark==Some((chat,topic,id));
        if !matching{return}
        self.ui.borrow_mut().unread_mark=None;
        if stream || self.reading_hidden(&self.model.borrow(),chat){return}
        self.send(json!({"@type":"viewMessages","chat_id":chat,"message_ids":[id],
            "source":{"@type":"messageSourceSearch"},"force_read":false,"@extra":{"op":"unread_mark","chat":chat,"id":id}}));
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn counts_follow_exact_updates(){
        let mut c=Counts::from(&json!({"unread_mention_count":3,"unread_reaction_count":2}));
        assert!(c.any());assert_eq!(c.caption(),"@♥");
        c.update(&json!({"@type":"updateMessageMentionRead","unread_mention_count":0}));
        assert_eq!(c.mentions,0);assert_eq!(c.reactions,2);
        c.update(&json!({"@type":"updateMessageUnreadReactions","unread_reaction_count":-5}));assert!(!c.any());
    }
    #[test]fn requests_are_topic_scoped_and_unread_only(){
        let j=Jump{token:1,chat:-8,topic:5,kind:Kind::Mention,from:10,pages:1,best:None};
        let q=j.request();assert_eq!(q["@type"],"searchChatMessages");assert_eq!(q["topic_id"]["forum_topic_id"],5);
        assert_eq!(q["filter"]["@type"],"searchMessagesFilterUnreadMention");assert_eq!(q["from_message_id"],10);
    }
}
