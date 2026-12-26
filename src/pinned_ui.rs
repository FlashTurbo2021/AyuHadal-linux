//! Native pinned strip, scoped to the current chat/topic. Rows from Telegram
//! are never copied to history; a click uses the regular authorized jump.
use super::*;
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);
pub const HEIGHT:i32=48;
#[derive(Clone,PartialEq,Eq)]struct Key{chat:i64,topic:i32,target:Value}
#[derive(Clone)]struct Pin{id:i64,preview:String}
#[derive(Default)]pub struct State{scope:Option<Key>,token:u64,rows:Vec<Pin>,index:usize,next:i64,total:usize,loading:bool,dirty:bool}
impl App{
    fn pin_scope(&self,m:&Model)->Option<Key>{if self.locked.get()||m.stream||m.demo||m.bot||!m.ready{return None}let c=m.selected()?;let chat=m.current_id()?;Some(Key{chat,topic:c.forum.active,target:c.forum.target()})}
    pub fn pinned_height(&self, m: &Model) -> i32 {
        self.pin_strip_height(m) + self.save_notice_rect(m).map_or(0, |rect| rect[3])
    }
    pub(crate) fn pin_strip_height(&self,m:&Model)->i32{let s=&self.ui.borrow().pins;if s.scope.as_ref()==self.pin_scope(m).as_ref()&&!s.rows.is_empty(){HEIGHT}else{0}}
    pub fn pins_start(&self){let Some(key)=self.pin_scope(&self.model.borrow())else{return};let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;if s.scope.as_ref()==Some(&key)&&(!s.rows.is_empty()||s.token!=0){return}drop(ui);self.pins_fetch(false);}
    fn pins_fetch(&self,more:bool){let Some(key)=self.pin_scope(&self.model.borrow())else{return};let (token,from)={let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;if more&&(s.scope.as_ref()!=Some(&key)||s.loading||s.next==0){return}if !more&&s.scope.as_ref()!=Some(&key){*s=State::default();}let from=if more{s.next}else{0};let token=NEXT.fetch_add(1,Ordering::Relaxed);s.scope=Some(key.clone());s.token=token;s.loading=true;s.dirty=false;(token,from)};
        let req=json!({"@type":"searchChatMessages","chat_id":key.chat,"topic_id":key.target,"query":"","sender_id":null,"from_message_id":from,"offset":0,"limit":50,"filter":{"@type":"searchMessagesFilterPinned"},"@extra":{"op":"pinned_strip","token":token,"chat":key.chat,"topic":key.topic,"target":key.target,"from":from}});
        if !self.send(req){let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;if s.token==token{s.loading=false;if !more{s.rows.clear();s.next=0;}}}
    }
    pub unsafe fn pins_tick(&self){KillTimer(self.hwnd,timer_ids::PINNED);self.pins_fetch(false);self.redraw();}
    pub unsafe fn pinned_event(&self,v:&Value)->bool{
        let typ=v["@type"].as_str().unwrap_or_default();let ex=&v["@extra"];
        if ex["op"]=="pinned_strip"{
            let Some(key)=self.pin_scope(&self.model.borrow())else{return true};let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;
            if s.scope.as_ref()!=Some(&key)||ex["token"].as_u64()!=Some(s.token)||live::number(&ex["chat"])!=key.chat||live::number(&ex["topic"])!=i64::from(key.topic)||ex["target"]!=key.target{return true}
            let append=live::number(&ex["from"])!=0;s.loading=false;let follow=s.dirty;
            if v["@type"]!="foundChatMessages"{if !append{s.rows.clear();s.next=0;s.index=0;}else{s.next=0;}drop(ui);self.redraw();if follow{SetTimer(self.hwnd,timer_ids::PINNED,300,None);}return true}
            let remembered=if !append{s.rows.get(s.index).map(|p|p.id)}else{None};if !append{s.rows.clear();s.index=0;}
            let old_len=s.rows.len();let mut seen=s.rows.iter().map(|r|r.id).collect::<std::collections::BTreeSet<_>>();
            for raw in v["messages"].as_array().into_iter().flatten(){let Some(msg)=dialogs::message(raw)else{continue};if msg.chat_id!=key.chat||!msg.pinned||!crate::text_data::in_topic(&key.target,raw)||!seen.insert(msg.id){continue}
                let preview=if msg.protected||msg.restricted{"Сообщение с ограничениями".into()}else{crate::rich::preview_message(&msg).chars().filter(|c|!c.is_control()||*c=='\n').take(240).collect::<String>().replace('\n'," ")};s.rows.push(Pin{id:msg.id,preview});}
            s.rows.sort_by_key(|r|std::cmp::Reverse(r.id));if let Some(id)=remembered{s.index=s.rows.iter().position(|p|p.id==id).unwrap_or(0);}else if append&&s.rows.len()>old_len{s.index=old_len;}
            s.index=s.index.min(s.rows.len().saturating_sub(1));s.total=(live::number(&v["total_count"]).max(0)as usize).max(s.rows.len());let next=live::number(&v["next_from_message_id"]);s.next=if next!=live::number(&ex["from"])&&next>0{next}else{0};drop(ui);self.redraw();if follow{SetTimer(self.hwnd,timer_ids::PINNED,300,None);}return true
        }
        if matches!(typ,"updateMessageIsPinned"|"updateMessageContent"|"updateDeleteMessages"){
            let Some(key)=self.pin_scope(&self.model.borrow())else{return false};if key.chat!=live::number(&v["chat_id"]){return false}
            let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;if s.scope.as_ref()!=Some(&key){return false}
            let id=live::number(&v["message_id"]);let needs=match typ{"updateMessageIsPinned"=>{if v["is_pinned"]==false{s.rows.retain(|p|p.id!=id);}true},"updateMessageContent"=>s.rows.iter().any(|p|p.id==id),"updateDeleteMessages" if v["from_cache"]!=true=>{let before=s.rows.len();s.rows.retain(|p|!v["message_ids"].as_array().into_iter().flatten().any(|id|live::number(id)==p.id));before!=s.rows.len()},_=>false};s.index=s.index.min(s.rows.len().saturating_sub(1));if needs{s.dirty=true;if !s.loading{SetTimer(self.hwnd,timer_ids::PINNED,300,None);}}}
        false
    }
    pub unsafe fn draw_pinned(&self,p:&Pen,m:&Model,t:&view::Theme){
        let g=p.g;
        self.draw_save_notice(p,m,t);
        if self.pin_strip_height(m)==0{return}
        let ui=self.ui.borrow();
        let s=&ui.pins;
        let Some(pin)=s.rows.get(s.index)else{return};
        p.fill(g.side,HEAD,g.w-g.side+2,HEIGHT,t.base);
        p.pill(g.side+16,HEAD+8,4,HEIGHT-16,2,t.accent,t.base);
        p.fill(g.side,HEAD+HEIGHT-1,g.w-g.side+2,1,t.line);
        let left=g.side+28;
        let width=(g.w-left-120).max(1);
        let heading=if s.total<=1{"Закреплено".to_owned()}else{format!("Закреплено · {} из {}",s.index+1,s.total)};
        p.text(left,HEAD+2,width,22,&heading,BOLD,t.accent,DT_LEFT);
        p.text(left,HEAD+24,width,22,if pin.preview.is_empty(){"Сообщение"}else{&pin.preview},SUB,t.ink,DT_LEFT);
        let back=s.index>0;
        let next=s.index+1<s.rows.len()||s.next!=0;
        p.text(g.w-111,HEAD,34,HEIGHT,"\u{e76b}",TINY_ICON,if back{t.ink}else{t.soft},DT_CENTER);
        p.text(g.w-77,HEAD,34,HEIGHT,"\u{e76c}",TINY_ICON,if next{t.ink}else{t.soft},DT_CENTER);
        p.text(g.w-43,HEAD,36,HEIGHT,"\u{e8fd}",ICON,t.ink,DT_CENTER);
    }
    pub fn pinned_hit(&self,x:i32,y:i32)->bool{let g=self.geo.get();x>=g.side&&x<g.w&&(HEAD..HEAD+self.pinned_height(&self.model.borrow())).contains(&y)}
    pub unsafe fn pinned_click(&self,x:i32,y:i32)->bool{if !self.pinned_hit(x,y){return false}
        let notice = self.save_notice_rect(&self.model.borrow());
        if notice.is_some_and(|[_, top, _, _]| y >= top) { self.retry_local_save(); return true; }
        let Some(key)=self.pin_scope(&self.model.borrow())else{return true};let g=self.geo.get();if x>=g.w-111&&x<g.w-77{let mut ui=self.ui.borrow_mut();ui.pins.index=ui.pins.index.saturating_sub(1);drop(ui);self.redraw();return true}if x>=g.w-77&&x<g.w-43{let more={let mut ui=self.ui.borrow_mut();let s=&mut ui.pins;if s.index+1<s.rows.len(){s.index+=1;false}else{s.next!=0}};if more{self.pins_fetch(true)}self.redraw();return true}
        if x>=g.w-43{let (rows,more,token)={let ui=self.ui.borrow();let s=&ui.pins;(s.rows.clone(),s.next!=0,s.token)};let mut items=rows.iter().enumerate().map(|(i,r)|(10000+i,format!("{} · {}",i+1,if r.preview.is_empty(){"Сообщение"}else{&r.preview}))).collect::<Vec<_>>();if more{items.push((1,"Загрузить ещё…".into()));}self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(g.w-260),g.s(HEAD+HEIGHT));self.busy.set(self.locked.get());if self.pin_scope(&self.model.borrow()).as_ref()!=Some(&key)||self.ui.borrow().pins.token!=token{return true}if n==1{self.pins_fetch(true);}else if let Some(pin)=n.checked_sub(10000).and_then(|i|rows.get(i)){if self.ui.borrow().pins.rows.iter().any(|p|p.id==pin.id){self.jump_same_topic(key.chat,pin.id,key.topic);}}return true}
        let id={let ui=self.ui.borrow();ui.pins.rows.get(ui.pins.index).map(|p|p.id)};if let Some(id)=id{self.jump_same_topic(key.chat,id,key.topic);}true
    }
}
