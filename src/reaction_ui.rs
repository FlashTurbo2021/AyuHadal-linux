//! Native reaction polling from the actual history paint, no I/O in paint.
use super::*;
use crate::reaction_sync::{self,Scope};

/// Frame-local only. Record the very same visible rows used for pointer
/// hits, including individual live album tiles. The polling window is 25.
#[derive(Default)]
pub(crate) struct Rendered {
    chat:Option<i64>,
    ids:[i64;25],
    len:usize,
}

impl Rendered {
    pub(crate) fn new(m:&Model,chat:&model::Chat)->Self {
        let chat=chat.real.as_ref().filter(|_|m.ready&&!m.demo&&!m.bot&&!m.stream).map(|d|d.id);
        Self {chat,..Default::default()}
    }

    pub(crate) fn record(&mut self,msg:&dialogs::Message) {
        // Avoid local/deleted/expiring/service messages and special media
        // (location/story view side effects). Ordinary protected posts may
        // have public aggregate reaction metadata, but never export it.
        if self.len==self.ids.len() || Some(msg.chat_id)!=self.chat || msg.id<=0 ||
            msg.local_deleted || msg.restricted || msg.pending || msg.failed || msg.special.is_some() ||
            matches!(msg.card.as_deref(),Some(crate::media_card::Card::Location{live:true,..})) ||
            msg.format["story"].is_object() || self.ids[..self.len].contains(&msg.id) { return }
        self.ids[self.len]=msg.id;
        self.len+=1;
    }

    pub(crate) fn publish(self,a:&App,m:&Model,chat:&model::Chat) {
        let Some(id)=self.chat else {return};
        let scope=Scope{profile:m.profile.clone(),account:m.me,chat:id,topic:chat.forum.target()};
        a.ui.borrow_mut().reaction_sync.capture(scope,self.ids[..self.len].iter().copied());
    }
}
impl App{
    // TDLib openChat is a reference-counted operation, not an idempotent
    // setter. Synchronise exactly one normal chat across refresh/navigation
    // and ghost-mode changes, with a correlated acknowledgement before retry.
    pub fn sync_open_chat(&self,chat:Option<i64>){
        if self.locked.get(){return}
        let (profile,account,desired)={let m=self.model.borrow();if m.demo||m.bot||!m.ready||m.me<=0{return}
            let desired=chat.filter(|id|!crate::secret_data::is_secret(*id)&&!self.reading_hidden(&m,*id));(m.profile.clone(),m.me,desired)};
        let now=std::time::Instant::now();let op=self.ui.borrow_mut().reaction_sync.open.plan(&profile,account,desired,now);
        if let Some(op)=op{if !self.send(reaction_sync::open_request(op)){self.ui.borrow_mut().reaction_sync.open.complete(op.token,false,false,now);}}
    }
    pub fn reaction_open_event(&self,v:&serde_json::Value){let token=v["@extra"]["token"].as_u64().unwrap_or_default();let ok=v["@type"]=="ok";let denied=matches!(v["code"].as_i64(),Some(403|404));self.ui.borrow_mut().reaction_sync.open.complete(token,ok,denied,std::time::Instant::now());let chat=self.model.borrow().current_id();self.sync_open_chat(chat);}
    pub unsafe fn reaction_refresh_tick(&self){
        let chat=self.model.borrow().current_id();self.sync_open_chat(chat);
        if self.locked.get()||!self.active.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0||self.ui.borrow().zoom.is_some(){self.ui.borrow_mut().reaction_sync.suspend();return}
        let scope={let m=self.model.borrow();if m.demo||m.bot||!m.ready||!m.connected||m.stream||m.me<=0{return}
            let Some(c)=m.selected()else{return};let Some(d)=c.real.as_ref()else{return};
            // Existing ghost mode intentionally keeps TDLib's chat closed.
            if crate::secret_data::is_secret(d.id)||self.reading_hidden(&m,d.id){return}
            Scope{profile:m.profile.clone(),account:m.me,chat:d.id,topic:c.forum.target()}};
        let now=std::time::Instant::now();let ids={let ui=self.ui.borrow();if !ui.reaction_sync.open.is_open(scope.chat){return}ui.reaction_sync.due(&scope,now)};
        if let Some(ids)=ids{if self.send(reaction_sync::request(scope.chat,&ids)){self.ui.borrow_mut().reaction_sync.sent(scope,ids,now);}}
    }
}

#[test]
fn rendered_frame_uses_only_distinct_eligible_visible_messages() {
    let mut frame=Rendered{chat:Some(9),..Default::default()};
    let msg=dialogs::Message{id:7,chat_id:9,..Default::default()};
    for skipped in [
        dialogs::Message{chat_id:8,..msg.clone()},
        dialogs::Message{restricted:true,..msg.clone()},
        dialogs::Message{pending:true,..msg.clone()},
        dialogs::Message{failed:true,..msg.clone()},
        dialogs::Message{local_deleted:true,..msg.clone()},
        dialogs::Message{format:serde_json::json!({"story":{}}),..msg.clone()},
    ] {frame.record(&skipped);}
    assert_eq!(frame.len,0);
    for id in 1..50 {
        let row=dialogs::Message{id,..msg.clone()};
        frame.record(&row);
        frame.record(&row); // the caption owner can also be the primary hit
    }
    assert_eq!(frame.len,25);
    assert_eq!(frame.ids,std::array::from_fn(|i|i as i64+1));
}
