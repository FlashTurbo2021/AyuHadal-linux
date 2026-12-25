//! Native reaction polling from the actual history paint, no I/O in paint.
use super::*;
use crate::reaction_sync::{self,Scope};
impl App{
    // TDLib openChat is a reference-counted operation, not an idempotent
    // setter. Synchronise exactly one normal chat across refresh/navigation
    // and ghost-mode changes, with a correlated acknowledgement before retry.
    pub fn sync_open_chat(&self,chat:Option<i64>){
        if self.locked.get(){return}
        let (profile,account,desired)={let m=self.model.borrow();if m.demo||m.bot||!m.ready||m.me<=0{return}
            let desired=chat.filter(|id|!crate::secret_data::is_secret(*id)&&!self.invisible(*id));(m.profile.clone(),m.me,desired)};
        let now=std::time::Instant::now();let op=self.ui.borrow_mut().reaction_sync.open.plan(&profile,account,desired,now);
        if let Some(op)=op{if !self.send(reaction_sync::open_request(op)){self.ui.borrow_mut().reaction_sync.open.complete(op.token,false,false,now);}}
    }
    pub fn reaction_open_event(&self,v:&serde_json::Value){let token=v["@extra"]["token"].as_u64().unwrap_or_default();let ok=v["@type"]=="ok";let denied=matches!(v["code"].as_i64(),Some(403|404));self.ui.borrow_mut().reaction_sync.open.complete(token,ok,denied,std::time::Instant::now());let chat=self.model.borrow().current_id();self.sync_open_chat(chat);}
    pub fn reaction_rendered(&self,m:&Model,chat:&model::Chat){
        let Some(dialog)=chat.real.as_ref()else{return};
        if m.demo||m.bot||!m.ready||m.stream{return}
        let mut ui=self.ui.borrow_mut();
        let ids=ui.hits.iter().filter_map(|h|{
            let msg=chat.recent.iter().find(|r|r.data.id==h.id).map(|r|&r.data)?;
            // Avoid local/deleted/expiring/service messages and special media
            // (location/story view side effects). Ordinary protected posts may
            // have public aggregate reaction metadata, but never export it.
            (msg.chat_id==dialog.id&&!msg.local_deleted&&!msg.restricted&&!msg.pending&&!msg.failed&&msg.special.is_none()&&!matches!(msg.card.as_deref(),Some(crate::media_card::Card::Location{live:true,..}))&&!msg.format["story"].is_object()).then_some(msg.id)
        }).collect::<Vec<_>>();
        let scope=Scope{profile:m.profile.clone(),account:m.me,chat:dialog.id,topic:chat.forum.target()};
        ui.reaction_sync.capture(scope,ids);
    }
    pub unsafe fn reaction_refresh_tick(&self){
        let chat=self.model.borrow().current_id();self.sync_open_chat(chat);
        if self.locked.get()||!self.active.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0||self.ui.borrow().zoom.is_some(){self.ui.borrow_mut().reaction_sync.suspend();return}
        let scope={let m=self.model.borrow();if m.demo||m.bot||!m.ready||!m.connected||m.stream||m.me<=0{return}
            let Some(c)=m.selected()else{return};let Some(d)=c.real.as_ref()else{return};
            // Existing ghost mode intentionally keeps TDLib's chat closed.
            if crate::secret_data::is_secret(d.id)||self.invisible(d.id){return}
            Scope{profile:m.profile.clone(),account:m.me,chat:d.id,topic:c.forum.target()}};
        let now=std::time::Instant::now();let ids={let ui=self.ui.borrow();if !ui.reaction_sync.open.is_open(scope.chat){return}ui.reaction_sync.due(&scope,now)};
        if let Some(ids)=ids{if self.send(reaction_sync::request(scope.chat,&ids)){self.ui.borrow_mut().reaction_sync.sent(scope,ids,now);}}
    }
}
