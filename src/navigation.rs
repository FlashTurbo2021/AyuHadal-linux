//! Sidebar navigation. Folder and topic identifiers are stable Telegram IDs.
use super::*;
use crate::{interaction::Upload, receipts::FailedUpload};
use serde_json::{json, Value};
use std::{collections::VecDeque,time::{Duration,Instant}};
use crate::nav_data::{Key,View,Trail};
pub const TOPIC_ROW: i32 = 54;
#[derive(Default)]
pub struct Nav {
    pub open: Cell<bool>,
    pub first: Cell<usize>,
    pub query: RefCell<String>,
    previous: RefCell<String>,
    pub(crate) scroll:RefCell<crate::history_scroll::State>,
    trail:RefCell<Trail>,
    cache:RefCell<VecDeque<CachedView>>,
    profile:RefCell<String>,
    replay:Cell<bool>,
    pub(crate) suppress_read:Cell<bool>,
    unread_seek:RefCell<Option<UnreadSeek>>,
    restore_pending:RefCell<Option<(u64,String,View)>>,
    seek_token:Cell<u64>,
}
struct CachedView{profile:String,view:View,rows:Vec<model::Line>,older:bool,newer:bool,stored:Instant}
#[derive(Clone)]struct UnreadSeek{token:u64,profile:String,key:Key,boundary:i64,from:i64,best:Option<i64>,pages:u16}
pub(crate) struct Replay<'a>{cell:&'a Cell<bool>,old:bool}
impl Drop for Replay<'_>{fn drop(&mut self){self.cell.set(self.old)}}
#[derive(Default)]
pub struct Draft {
    pub text: String,
    pub reply: Option<i64>,
    pub files: Vec<Upload>,
    pub failed: VecDeque<String>,
    pub failed_uploads: VecDeque<FailedUpload>,
}
/// The common unfiltered forum view can borrow its exact ordered rows.
/// Only an actual search builds the filtered pointer list; rendering, hit
/// testing and accessibility keep identical indices and ordering.
pub struct TopicRows<'a>{all:&'a [topics::Topic],filtered:Vec<&'a topics::Topic>}
impl<'a> TopicRows<'a>{
    pub fn len(&self)->usize{self.all.len()+self.filtered.len()}
    pub fn is_empty(&self)->bool{self.len()==0}
    pub fn get(&self,i:usize)->Option<&'a topics::Topic>{if self.all.is_empty(){self.filtered.get(i).copied()}else{self.all.get(i)}}
    pub fn iter(&self)->impl Iterator<Item=&'a topics::Topic>+'_ {self.all.iter().chain(self.filtered.iter().copied())}
}
pub fn rows<'a>(c: &'a Chat, query: &str) -> TopicRows<'a> {
    if query.is_empty(){TopicRows{all:&c.forum.topics,filtered:Vec::new()}}
    else{TopicRows{all:&[],filtered:c.forum.topics.iter().filter(|t|t.matches_folded(query)).collect()}}
}
pub(crate) fn unread_boundary(c:&Chat)->Option<(i64,u32)>{if c.forum.scope.is_some(){None}else if c.forum.active>0{c.forum.topics.iter().find(|t|t.id==c.forum.active).map(|t|(t.read,t.unread))}else{Some((c.boundary,c.unread))}}
impl App {
    fn nav_profile(&self)->String{self.profile().map(|p|p.id).unwrap_or_default()}
    pub(crate) fn nav_scope_keys(&self,out:&mut std::collections::BTreeSet<i32>){
        self.nav.trail.borrow().scope_keys(out);out.extend(self.nav.cache.borrow().iter().map(|v|v.view.key.topic).filter(|n|*n<0));
        if let Some(v)=self.nav.unread_seek.borrow().as_ref(){if v.key.topic<0{out.insert(v.key.topic);}}
        if let Some((_,_,v))=self.nav.restore_pending.borrow().as_ref(){if v.key.topic<0{out.insert(v.key.topic);}}
    }
    pub fn nav_reset(&self){self.nav.profile.borrow_mut().clear();self.nav.trail.replace(Default::default());self.nav.cache.borrow_mut().clear();self.nav.scroll.borrow_mut().clear();self.nav.unread_seek.replace(None);self.nav.restore_pending.replace(None);self.nav.suppress_read.set(false);self.nav.replay.set(false);}
    fn nav_ensure_profile(&self)->String{let profile=self.nav_profile();if self.nav.profile.borrow().as_str()!=profile{self.nav.trail.replace(Default::default());self.nav.cache.borrow_mut().clear();self.nav.unread_seek.replace(None);self.nav.restore_pending.replace(None);self.nav.profile.replace(profile.clone());}profile}
    pub fn nav_clear_read_cache(&self){self.nav.cache.borrow_mut().clear();self.nav.unread_seek.replace(None);self.nav.restore_pending.replace(None);}
    pub(crate) fn nav_replay(&self)->Replay<'_>{let old=self.nav.replay.replace(true);Replay{cell:&self.nav.replay,old}}
    pub fn nav_views_packet(&self)->Value{if self.nav_profile().is_empty(){return Value::Null}let mut trail=self.nav.trail.borrow().clone();if let Some(v)=self.nav_current_view(){trail.visit(v);}trail.packet()}
    pub fn restore_nav_views(&self,v:&Value){let profile=self.nav_profile();self.nav.profile.replace(profile);self.nav.trail.replace(Trail::load(v));self.nav.cache.borrow_mut().clear();}
    pub fn nav_current_view(&self)->Option<View>{
        let m=self.model.try_borrow().ok()?;let c=m.selected()?;let d=c.real.as_ref()?;if c.private||m.stream||crate::secret_data::is_secret(d.id)||self.nav_profile().is_empty(){return None}let key=Key{chat:d.id,topic:c.forum.active};let latest=self.scroll.get()==0&&!c.newer&&c.anchor.get().is_none();if latest{return Some(View::latest(key))}
        let (row,y)=self.nav_scroll_anchor().or_else(||c.anchor.get()).or_else(||c.visible.get()).or(c.position).unwrap_or((0,0));Some(View{key,row,y,offset:self.scroll.get(),latest:false})
    }
    pub fn nav_saved_view(&self,key:Key)->Option<View>{if self.nav_ensure_profile().is_empty(){return None}self.nav.trail.borrow().saved(key)}
    pub fn nav_can_back(&self)->bool{!self.nav.trail.borrow().back.is_empty()}
    pub fn nav_can_forward(&self)->bool{!self.nav.trail.borrow().forward.is_empty()}
    pub fn nav_recent_views(&self)->Vec<View>{self.nav.trail.borrow().recent.iter().copied().collect()}
    /// Record before the old chat/topic is mutated. Only ordinary accessible
    /// live rows can be cached in RAM, never protected/secret/ephemeral rows.
    pub fn nav_leave_current(&self,remember:bool){
        if !self.nav.replay.get(){self.nav.restore_pending.replace(None);}
        let profile=self.nav_ensure_profile();let Some(view)=self.nav_current_view()else{return};let mut trail=self.nav.trail.borrow_mut();if remember&&!self.nav.replay.get(){trail.remember(view);}else{trail.visit(view);}drop(trail);
        let m=self.model.borrow();let Some(c)=m.selected()else{return};if !self.resume.borrow().dev_archive.policy.allowed(view.key.chat)||profile.is_empty()||c.loading||c.retry.is_some()||c.private||m.stream||c.recent.is_empty()||c.recent.len()>180||c.recent.iter().any(|l|{let d=&l.data;d.protected||d.restricted||!d.archive_safe||d.local_deleted||d.pending||d.failed}){return}
        // At most six bounded, unchanged page slices; invalidated by server
        // message/privacy updates, account changes, and local PIN lock.
        let bytes=c.recent.iter().map(|l|l.body.len()+l.data.text.len()+l.data.format.to_string().len()).sum::<usize>();if bytes>2*1024*1024{return}
        let mut cache=self.nav.cache.borrow_mut();cache.retain(|x|x.profile==profile&&x.view.key!=view.key&&x.stored.elapsed()<Duration::from_secs(600));cache.push_front(CachedView{profile,view,rows:c.recent.clone(),older:c.has_more,newer:c.newer,stored:Instant::now()});cache.truncate(6);
    }
    pub fn nav_apply_cached(&self,c:&mut Chat,requested:View)->bool{
        let profile=self.nav_profile();if profile.is_empty()||c.private||!self.resume.borrow().dev_archive.policy.allowed(requested.key.chat){return false}let mut cache=self.nav.cache.borrow_mut();let Some(i)=cache.iter().position(|v|v.profile==profile&&v.view.key==requested.key&&v.stored.elapsed()<Duration::from_secs(600)&&(!requested.latest||!v.newer)&&requested.anchor().is_none_or(|(id,_)|v.rows.iter().any(|l|l.data.id==id)))else{return false};let Some(v)=cache.remove(i)else{return false};c.recent=v.rows;c.has_more=v.older;c.newer=v.newer;c.loading=false;c.retry=None;c.page_token=c.page_token.wrapping_add(1);c.position=None;c.visible.set(None);c.anchor.set(requested.anchor());self.scroll.set(if requested.latest{0}else{requested.offset.max(0)});self.nav.suppress_read.set(!requested.latest);true
    }
    pub fn nav_invalidate_event(&self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or_default();let chat=match ty{"updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"=>crate::live::number(&v["message"]["chat_id"]),"updateMessageContent"|"updateMessageEdited"|"updateDeleteMessages"|"updateMessageInteractionInfo"|"updateMessageIsPinned"|"updateMessageUnreadReactions"|"updateChatLastMessage"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateChatReadInbox"=>crate::live::number(&v["chat_id"]),_=>0};
        if chat!=0{self.nav.cache.borrow_mut().retain(|x|x.view.key.chat!=chat);if ty=="updateChatHasProtectedContent"&&v["has_protected_content"]==true||ty=="updateChatMessageAutoDeleteTime"&&crate::live::number(&v["message_auto_delete_time"])>0{self.nav.trail.borrow_mut().remove_chat(chat);}}
        if matches!(ty,"updateSupergroup"|"updateBasicGroup"){let group=&v[if ty=="updateSupergroup"{"supergroup"}else{"basic_group"}];let status=&group["status"];let revoked=matches!(status["@type"].as_str().unwrap_or_default(),"chatMemberStatusLeft"|"chatMemberStatusBanned")||matches!(status["@type"].as_str().unwrap_or_default(),"chatMemberStatusCreator"|"chatMemberStatusRestricted")&&status["is_member"]!=true;if revoked{let id=crate::live::number(&group["id"]);if let Ok(m)=self.model.try_borrow(){let chats=m.chats.iter().filter(|c|if ty=="updateSupergroup"{c.supergroup==id}else{c.basic_group==id}).filter_map(|c|c.real.as_ref().map(|d|d.id)).collect::<Vec<_>>();drop(m);for chat in chats{self.nav.cache.borrow_mut().retain(|v|v.view.key.chat!=chat);self.nav.trail.borrow_mut().remove_chat(chat);let mut m=self.model.borrow_mut();if let Some(&i)=m.ids.get(&chat){let c=&mut m.chats[i];c.recent.clear();c.anchor.set(None);c.visible.set(None);c.position=None;c.loading=false;c.retry=None;c.page_token=c.page_token.wrapping_add(1);c.has_more=false;c.newer=false;}}self.nav_cancel_seek();}}}
    }
    /// A position requested by a user action or history replay. If the
    /// message is already in the loaded slice, only the layout anchor changes.
    pub unsafe fn nav_apply_view(&self,v:View)->bool{self.nav.scroll.borrow_mut().cancel_deferred();
        let m=self.model.borrow();if self.resume.borrow().dev_archive.policy.access_revoked(v.key.chat)||m.current_id()!=Some(v.key.chat)||m.selected().is_none_or(|c|c.forum.active!=v.key.topic){return false}let idx=m.active;drop(m);
        let mut m=self.model.borrow_mut();let bot=m.bot;let c=&mut m.chats[idx];c.highlight=if v.latest{0}else{v.row};c.position=None;
        if v.latest&&!c.newer&&!c.loading&&c.retry.is_none()&&!c.recent.is_empty(){c.anchor.set(None);self.scroll.set(0);self.nav.suppress_read.set(false);drop(m);self.redraw();self.viewed();return true}
        if !v.latest&&v.anchor().is_some_and(|(id,_)|c.recent.iter().any(|r|r.data.id==id))&&!c.loading&&c.retry.is_none(){c.anchor.set(v.anchor());self.scroll.set(v.offset.max(0));self.nav.suppress_read.set(true);drop(m);self.redraw();return true}
        // New request token cancels stale prefetch/old-anchor replies. Keep the
        // current image until the response; never mark it read during a jump.
        c.position=v.anchor();c.anchor.set(None);c.retry=None;c.loading=false;self.nav.suppress_read.set(true);if v.latest{c.divider=None;c.newer=true;}
        if bot{drop(m);self.nav_bot_view(v);return true}
        let from=v.anchor().map_or(0,|a|a.0);let mut req=c.forum.history(v.key.chat,from);req["@extra"]["reset"]=json!(true);req["@extra"]["target"]=json!(from);req["@extra"]["nav_exact"]=json!(true);if v.latest{req["@extra"]["latest"]=json!(true);}if from>0{req["offset"]=json!(-20);}self.request_page(c,req);drop(m);self.redraw();true
    }
    pub unsafe fn nav_restore_view(&self,v:View)->bool{
        let m=self.model.borrow();let Some(&idx)=m.ids.get(&v.key.chat)else{return false};let c=&m.chats[idx];if c.private||m.stream||self.resume.borrow().dev_archive.policy.access_revoked(v.key.chat){return false}if v.key.topic>0&&!c.forum.topics.iter().any(|t|t.id==v.key.topic){if !m.is_forum(idx){return false}drop(m);let token=self.nav.seek_token.get().wrapping_add(1).max(1);self.nav.seek_token.set(token);self.nav.restore_pending.replace(Some((token,self.nav_profile(),v)));if !self.send(json!({"@type":"getForumTopic","chat_id":v.key.chat,"forum_topic_id":v.key.topic,"@extra":{"op":"nav_restore_topic","token":token}})){self.nav.restore_pending.replace(None);return false}return true}if v.key.topic<0&&!m.group_state.scopes.get(&v.key.topic).is_some_and(|s|s.chat==v.key.chat){return false}drop(m);
        let _guard=self.nav_replay();self.nav.unread_seek.replace(None);self.show_topics(false);if self.model.borrow().current_id()!=Some(v.key.chat){self.select(idx);}if self.model.borrow().current_id()!=Some(v.key.chat){return false}self.show_topics(false);if self.current_topic()!=v.key.topic{self.switch_topic(v.key.topic);}if self.current_topic()!=v.key.topic{return false}self.nav_apply_view(v)
    }
    pub unsafe fn nav_restore_event(&self,v:&Value)->bool{if v["@extra"]["op"]!="nav_restore_topic"{return false}let Some((token,profile,view))=self.nav.restore_pending.borrow().clone()else{return true};if v["@extra"]["token"].as_u64()!=Some(token){return true}self.nav.restore_pending.replace(None);if self.locked.get()||self.nav_profile()!=profile{return true}if v["@type"]=="forumTopic"&&crate::live::number(&v["info"]["chat_id"])==view.key.chat&&crate::live::number(&v["info"]["forum_topic_id"])==i64::from(view.key.topic)&&v["info"]["is_hidden"]!=true{self.model.borrow_mut().topic_update(v);if !self.nav_restore_view(view){self.alert("Не удалось восстановить тему.");}}else{self.alert("Тема недоступна.");}true}
    pub unsafe fn nav_step(&self,forward:bool){let Some(current)=self.nav_current_view()else{return};for _ in 0..64{let target=self.nav.trail.borrow_mut().step(current,forward);let Some(v)=target else{return};if self.nav_restore_view(v){return}self.nav.trail.borrow_mut().failed_step(current,forward);}}
    pub fn history_leave_position(&self,m:&Model)->Option<View>{let c=m.selected()?;let d=c.real.as_ref()?;if c.private||m.stream{return None}let v=self.nav.trail.borrow().saved(Key{chat:d.id,topic:c.forum.active})?;let current=if self.scroll.get()==0&&!c.newer{View::latest(v.key)}else{let(row,y)=c.visible.get().or(c.anchor.get()).unwrap_or((0,0));View{key:v.key,row,y,offset:self.scroll.get(),latest:false}};(!v.equivalent(current)).then_some(v)}
    pub unsafe fn history_latest(&self,remember:bool){self.nav.scroll.borrow_mut().cancel_deferred();let m=self.model.borrow();let Some(c)=m.selected()else{return};if m.demo{c.anchor.set(None);drop(m);self.ui.borrow_mut().history.cancel_pending_anchor();self.scroll.set(0);self.redraw();return}let Some(chat)=m.current_id()else{return};let key=Key{chat,topic:c.forum.active};drop(m);self.nav.unread_seek.replace(None);if remember{self.nav_leave_current(true);}self.resume.borrow().dev_archive.reset_ghost_cursor(key.chat,key.topic);self.ui.borrow_mut().history.invalidate();self.nav_apply_view(View::latest(key));}
    pub unsafe fn history_leave(&self){let v={let m=self.model.borrow();self.history_leave_position(&m)};if let Some(v)=v{self.nav_leave_current(true);self.nav_restore_view(v);}}
    pub unsafe fn history_jump_menu(&self){let (first,leave,latest)={let m=self.model.borrow();let Some(c)=m.selected()else{return};(unread_boundary(c).is_some_and(|(_,n)|n>0),self.history_leave_position(&m).is_some(),self.scroll.get()>0||c.newer)};let mut items=vec![];if self.nav_seek_active(){items.push((6,"Отменить поиск…".into()));}if first{items.push((1,"К первому непрочитанному".into()));}if latest||!first{items.push((2,"К последнему сообщению".into()));}if leave{items.push((3,"К месту ухода".into()));}if self.nav_can_back(){items.push((4,"← Назад по переходам".into()));}if self.nav_can_forward(){items.push((5,"Вперёд по переходам →".into()));}let g=self.geo.get();self.busy.set(true);let pick=popup::show(self.hwnd,&items,g.s(g.w-193),g.s(54));self.busy.set(false);if self.locked.get(){return}match pick{1=>self.history_first_unread(),2=>self.history_latest(true),3=>self.history_leave(),4=>self.nav_step(false),5=>self.nav_step(true),6=>{self.nav_cancel_seek();self.redraw();},_=>{}}}
    pub unsafe fn history_first_unread(&self){
        let m=self.model.borrow();let Some(c)=m.selected()else{return};let Some(chat)=m.current_id()else{return};let Some((boundary,count))=unread_boundary(c)else{return};if count==0{return}let key=Key{chat,topic:c.forum.active};let loaded=c.recent.iter().find(|r|r.data.id>boundary&&!r.data.out&&!r.data.pending).map(|r|r.data.id);let oldest=c.recent.first().map_or(0,|r|r.data.id);let proven=(!c.has_more||boundary>0&&oldest>0&&oldest<=boundary&&c.recent.last().is_some_and(|r|r.data.id>boundary))&&loaded.is_some();let bot=m.bot;drop(m);self.nav_leave_current(true);self.nav.suppress_read.set(true);
        if proven{self.nav_apply_view(View{key,row:loaded.unwrap(),y:HEAD+55,offset:0,latest:false});return}
        if bot{return}
        let token=self.nav.seek_token.get().wrapping_add(1).max(1);self.nav.seek_token.set(token);
        let seek=UnreadSeek{token,profile:self.nav_profile(),key,boundary,from:if boundary>0{boundary}else{oldest.max(0)},best:if boundary==0{loaded}else{None},pages:0};self.nav.unread_seek.replace(Some(seek.clone()));if !self.send_unread_seek(&seek){self.nav.unread_seek.replace(None);self.alert("Не удалось запросить непрочитанную историю.");}self.redraw();
    }
    fn send_unread_seek(&self,s:&UnreadSeek)->bool{let m=self.model.borrow();let Some(c)=m.selected()else{return false};if m.current_id()!=Some(s.key.chat)||c.forum.active!=s.key.topic{return false}let mut req=c.forum.history(s.key.chat,s.from);if s.boundary>0{req["offset"]=json!(-39);}req["limit"]=json!(40);req["@extra"]=json!({"op":"nav_first_unread","token":s.token,"chat":s.key.chat,"topic":s.key.topic});drop(m);self.send(req)}
    pub unsafe fn nav_unread_event(&self,v:&Value)->bool{if v["@extra"]["op"]!="nav_first_unread"{return false}let Some(mut seek)=self.nav.unread_seek.borrow().clone()else{return true};if v["@extra"]["token"].as_u64()!=Some(seek.token){return true}if self.nav_profile()!=seek.profile||self.model.borrow().current_id()!=Some(seek.key.chat)||self.current_topic()!=seek.key.topic||self.locked.get(){self.nav.unread_seek.replace(None);return true}let Some(rows)=v["messages"].as_array().filter(|_|v["@type"]=="messages")else{self.nav.unread_seek.replace(None);self.alert("Telegram не подтвердил начало непрочитанной истории.");self.redraw();return true};
        let mut low=None;let mut high=None;for row in rows.iter(){if crate::live::number(&row["chat_id"])!=seek.key.chat||row["@type"]!="message"{continue}if seek.key.topic>0&&!row["topic_id"].is_null()&&(row["topic_id"]["@type"]!="messageTopicForum"||crate::live::number(&row["topic_id"]["forum_topic_id"])!=i64::from(seek.key.topic)){continue}let id=crate::live::number(&row["id"]);if id<=0{continue}low=Some(low.map_or(id,|x:i64|x.min(id)));high=Some(high.map_or(id,|x:i64|x.max(id)));if id>seek.boundary&&row["is_outgoing"]!=true&&row["sending_state"].is_null(){seek.best=Some(seek.best.map_or(id,|x|x.min(id)));}}
        let next=if seek.boundary>0{if seek.best.is_some(){None}else{high.filter(|id|*id>seek.from)}}else{low.filter(|id|seek.from==0||*id<seek.from)};seek.pages=seek.pages.saturating_add(1);
        if let Some(next)=next{if seek.pages>=250{self.nav.unread_seek.replace(None);self.alert("Слишком длинная непрочитанная история. Telegram не подтвердил её начало; можно продолжить вручную.");self.redraw();return true}seek.from=next;self.nav.unread_seek.replace(Some(seek.clone()));if self.send_unread_seek(&seek){return true}}
        self.nav.unread_seek.replace(None);if next.is_some(){self.alert("Не удалось дочитать начало непрочитанной истории.");}else if let Some(id)=seek.best{self.nav_apply_view(View{key:seek.key,row:id,y:HEAD+55,offset:0,latest:false});}else{self.alert("Нет подтверждённого непрочитанного сообщения.");}self.redraw();true
    }
    pub fn nav_cancel_seek(&self)->bool{let a=self.nav.unread_seek.replace(None).is_some();let b=self.nav.restore_pending.replace(None).is_some();a||b}
    pub fn nav_seek_active(&self)->bool{self.nav.unread_seek.borrow().is_some()}
    pub fn forum_active(&self) -> bool {
        let m = self.model.borrow();
        !m.bot && m.ready && m.is_forum(m.active) && m.selected().is_some_and(|c|c.forum.scope.is_none())
    }
    pub fn current_topic(&self) -> i32 {
        self.model.borrow().selected().map_or(0, |c| c.forum.active)
    }
    pub fn current_topic_target(&self)->Value{
        self.model.borrow().selected().map_or(Value::Null,|c|c.forum.target())
    }
    pub fn bind_topic(&self, request: &mut Value) {
        let topic = self.current_topic();
        if topic != 0 {
            request["topic_id"] = self.current_topic_target();
            request["@extra"]["topic"] = json!(topic);
        }
    }
    pub(crate) unsafe fn sidebar_topic_tick(&self,require_visible:bool){
        if self.locked.get()||self.busy.get()||self.session_loading()||self.panel.open()||self.contact_is_open()||self.nav.open.get()||require_visible&&(IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0){return}
        let request={let mut m=self.model.borrow_mut();if m.find.active{return}m.plan_sidebar_topic_preview(Instant::now())};
        if let Some(q)=request{
            let chat=crate::live::number(&q["@extra"]["chat"]);let token=q["@extra"]["token"].as_u64().unwrap_or(0);
            // Existing local membership/protection policy is the final gate.
            if self.resume.borrow().dev_archive.policy.access_revoked(chat)||!self.send(q){self.model.borrow_mut().reject_sidebar_topic_preview(chat,token,Instant::now());}
        }
    }
    pub(crate) fn refresh_topic_order(&self){
        unsafe{self.sidebar_topic_tick(true);}
        if !self.nav.open.get()||!self.forum_active()||self.locked.get()||self.busy.get(){return}
        let mut m=self.model.borrow_mut();let Some(chat)=m.current_id()else{return};let idx=m.active;let f=&mut m.chats[idx].forum;if f.loading{return}
        let continuation=(f.refresh_remaining>0).then_some(f.next).flatten();
        let due=f.refresh_due||f.refresh_last.is_none_or(|t|t.elapsed()>=Duration::from_secs(15));
        if continuation.is_none()&&(!due||f.refresh_last.is_some_and(|t|t.elapsed()<Duration::from_secs(2))){return}
        let mut q=topics::list(chat,continuation);q["@extra"]["refresh"]=json!(true);
        if self.send(q){f.loading=true;f.refresh_last=Some(Instant::now());if continuation.is_none(){f.refresh_due=false;}}
    }
    pub(crate) fn topic_anchor(&self)->Option<i32>{if !self.nav.open.get()||self.nav.first.get()==0{return None}let m=self.model.borrow();rows(m.selected()?,&self.nav.query.borrow()).get(self.nav.first.get()).map(|t|t.id)}
    pub(crate) fn restore_topic_anchor(&self,anchor:Option<i32>){let Some(id)=anchor else{return};let m=self.model.borrow();let Some(c)=m.selected()else{return};let list=rows(c,&self.nav.query.borrow());self.nav.first.set(list.iter().position(|t|t.id==id).unwrap_or_else(||self.nav.first.get().min(list.len().saturating_sub(1))));}
    pub fn load_topics(&self, more: bool) {
        if !self.forum_active() {
            return;
        }
        let mut m = self.model.borrow_mut();
        let Some(id) = m.current_id() else { return };
        let idx = m.active;
        let f = &mut m.chats[idx].forum;
        if f.loading || (more && f.next.is_none()) {
            return;
        }
        f.loading = self.send(topics::list(id, if more { f.next } else { None }));if f.loading&&!more{f.refresh_last=Some(Instant::now());f.refresh_due=false;}
    }
    pub unsafe fn show_topics(&self, show: bool) {
        if show && !self.forum_active() {
            return;
        }
        if self.nav.open.replace(show) == show {
            return;
        }
        self.nav.first.set(0);
        self.nav.query.borrow_mut().clear();
        if show {
            self.nav.previous.replace(get_text(self.search));
            SetWindowTextW(self.search, w!(""));
            self.load_topics(false);
        } else {
            let query = self.nav.previous.take();
            SetWindowTextW(self.search, accounts::wide(&query).as_ptr());
        }
        self.left_redraw();
    }
    pub fn topic_scroll(&self, delta: i32) {
        let g = self.geo.get();
        let (max, more) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let visible = ((g.h - TOP) / TOPIC_ROW).max(1) as usize;
            (
                rows(c, &self.nav.query.borrow())
                    .len()
                    .saturating_sub(visible),
                c.forum.next.is_some(),
            )
        };
        let next = self
            .nav
            .first
            .get()
            .saturating_add_signed(-delta.signum() as isize * 2)
            .min(max);
        self.nav.first.set(next);
        if delta < 0 && next == max && more {
            self.load_topics(true);
        }
        unsafe {
            self.left_redraw();
        }
    }
    pub unsafe fn choose_topic_row(&self, n: usize) {
        let (id, more) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let list = rows(c, &self.nav.query.borrow());
            let i = n + self.nav.first.get();
            (
                list.get(i).map(|t| t.id),
                i == list.len() && c.forum.next.is_some(),
            )
        };
        if let Some(id) = id {
            self.switch_topic(id);
        } else if more {
            self.load_topics(true);
        }
    }
    pub unsafe fn switch_topic(&self, id: i32) {
        if !self.attachment_wait(){return}
        self.resume.borrow_mut().tab_pending=None;
        if self.busy.get(){return}
        let (chat,scope) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let Some(chat)=m.current_id() else{return};
            let scope=if id<0{let Some(s)=m.group_state.scopes.get(&id).filter(|s|s.chat==chat)else{return};Some(s.clone())}else{None};
            if id>0 && (!m.is_forum(m.active)||!c.forum.topics.iter().any(|t| t.id == id)){return}
            if id==0 && !m.is_forum(m.active) && c.forum.scope.is_none(){return}
            (chat,scope)
        };
        if self.current_topic()!=id&&!self.record_confirm_leave(){return;}
        if self.current_topic() == id {
            SetFocus(self.editor);
            return;
        }
        if let Err(e) = self.stash() {
            self.alert(&e);
            return;
        }
        let mut old = {
            let mut ui = self.ui.borrow_mut();
            if ui.edit.as_ref().is_some_and(|e| e.sending) {
                return;
            }
            Draft {
                text: ui
                    .edit
                    .as_ref()
                    .map(|e| e.draft.clone())
                    .unwrap_or_else(|| get_text(self.editor)),
                reply: ui.reply,
                files: std::mem::take(&mut ui.uploads),
                ..Default::default()
            }
        };
        self.history_scroll_release();self.nav_leave_current(true);self.nav_cancel_seek();
        self.reset_interaction();
        self.typing.set(None);
        let mut m = self.model.borrow_mut();
        let idx = m.active;
        if id<0{m.group_state.scopes.touch(id);}
        let c = &mut m.chats[idx];
        old.failed = std::mem::take(&mut c.failed);
        old.failed_uploads = std::mem::take(&mut c.failed_uploads);
        if !old.text.is_empty()
            || old.reply.is_some()
            || !old.files.is_empty()
            || !old.failed.is_empty()
            || !old.failed_uploads.is_empty()
        {
            c.topic_drafts.insert(c.forum.active, old);
        } else {
            c.topic_drafts.remove(&c.forum.active);
        }
        let new = c.topic_drafts.remove(&id).unwrap_or_default();
        c.draft = new.text.clone();
        c.failed = new.failed;
        c.failed_uploads = new.failed_uploads;
        c.forum.active = id;
        c.forum.scope = scope;
        c.last_seen = 0;
        c.highlight = 0;
        c.read_error = false;c.read_retry_at=None;c.read_failures=0;
        c.divider = None;
        c.recent.clear();
        c.newer = false;
        c.anchor.set(None);
        c.visible.set(None);
        c.position = None;
        c.has_more = true;
        let key=Key{chat,topic:id};let view=self.nav_saved_view(key).unwrap_or(View::latest(key));
        if !self.nav_apply_cached(c,view){c.position=view.anchor();c.anchor.set(None);c.newer=!view.latest;self.nav.suppress_read.set(!view.latest);self.scroll.set(if view.latest{0}else{view.offset.max(0)});let from=view.anchor().map_or(0,|v|v.0);let mut request=c.forum.history(chat,from);request["@extra"]["reset"]=json!(true);request["@extra"]["target"]=json!(from);if from>0{request["offset"]=json!(-20);}self.request_page(c,request);}
        drop(m);
        {
            let mut ui = self.ui.borrow_mut();
            ui.reply = new.reply;
            ui.uploads = new.files;
        }
        self.update_input(&accounts::wide(&new.text));
        self.recall();
        self.sync_draft_later();
        self.pins_start();
        self.refresh_ui();
        if self.show_editor() {
            SetFocus(self.editor);
            editor_end(self.editor);
        }
    }
    pub unsafe fn switch_folder(&self, id: i32) {
        self.show_topics(false);
        {
            let mut m = self.model.borrow_mut();
            if m.bot || !m.ready || !m.folders.choices().iter().any(|f| f.0 == id) {
                return;
            }
            let previous=m.folders.active; let offset=m.folders.restore_first.take().unwrap_or(m.first);
            m.folders.offsets.insert(previous,offset);
            m.folders.record_switch(previous,id);m.folders.active = id;
            m.only_unread = false;
            m.first = m.folders.offsets.get(&id).copied().unwrap_or(0);
            m.query.clear();
            m.sort_live();
        }
        SetWindowTextW(self.search, w!(""));
        let needs_load={let mut m=self.model.borrow_mut();let first=m.folders.offsets.get(&id).copied().unwrap_or(0);m.first=first;m.clamp_scroll(self.geo.get().h);let state=m.folders.load_state();let available=m.first==first;
            m.folders.restore_first=(!available&&!state.done()).then_some(first);state.should_load_on_switch(!m.order.is_empty(),available)};
        self.folder_load_flags();
        if needs_load{self.load_chats(false);}
        self.left_redraw();
    }
    pub unsafe fn folder_menu(&self) {
        let (choices, active, can_new,stream) = {
            let m = self.model.borrow();
            if !m.ready || m.bot || self.busy.get() {
                return;
            }
            (
                m.folders.choices(),
                m.folders.active,
                m.current_id().is_some()&&!m.stream,m.stream,
            )
        };
        let mut items: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(i, (key, name))| ((if *key == active { 2000 } else { 1000 }) + i, if stream&&*key>0{format!("Папка {}",i+1)}else{name.clone()}))
            .collect();
        if active > 0 || can_new {
            items.push((0, String::new()));
        }
        if can_new {
            items.push((8000, "Новая папка с этим чатом…".into()));
        }
        if !stream{items.push((316,"Присоединиться по ссылке…".into()));}
        if active > 0 && !stream {
            items.push((315,"Общие ссылки папки…".into()));
            items.push((303, "Переименовать папку…".into()));
            items.push((310, "Переместить выше".into()));
            items.push((311, "Переместить ниже".into()));
            items.push((312, "Удалить папку…".into()));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let anchor={let m=self.model.borrow();crate::sidebar_layout::items(g,&m,self.update_button_visible()).into_iter().find(|r|r.action==crate::sidebar_layout::RailAction::More).map(|r|r.rect[1]).unwrap_or(49)};let choice=popup::show_danger(self.hwnd,&items,&[312],g.s(crate::sidebar_layout::RAIL),g.s(anchor));
        self.busy.set(false);
        match choice {
            8000 => self.new_folder(),
            303 => self.rename_folder(active),
            315 => self.folder_share_menu(active),
            316 => self.folder_join_prompt(),
            310|311|312 => self.folder_manage(active,choice),
            1000..=2999 => {
                if let Some((id, _)) = choices.get(choice % 1000) {
                    self.switch_folder(*id);
                }
            }
            _ => {}
        }
    }
    pub unsafe fn chat_menu(&self, x: i32, y: i32) {
        if x<crate::sidebar_layout::RAIL||self.model.borrow().find.active || self.nav.open.get() || self.busy.get() || y < TOP {
            return;
        }
        self.discard_context();
        let (id, archived, forum) = {
            let m = self.model.borrow();
            if !m.ready || m.bot {
                return;
            }
            let Some(i) = m.filtered().nth(m.first + ((y - TOP) / crate::model::chat_row_height()) as usize) else {
                return;
            };
            let c = &m.chats[i];
            let Some(d) = &c.real else { return };
            (d.id, c.archived(), m.is_forum(i))
        };
        let mut items = vec![
            (
                if archived { 301 } else { 300 },
                if archived {
                    "Вернуть из архива"
                } else {
                    "В архив"
                }
                .into(),
            ),
            (302, "Папки чата…".into()),
        ];
        let marked = self
            .model
            .borrow()
            .ids
            .get(&id)
            .is_some_and(|&i| self.model.borrow().chats[i].marked);
        items.push((
            306,
            if marked {
                "Снять отметку"
            } else {
                "Отметить непрочитанным"
            }
            .into(),
        ));
        if !self.model.borrow().stream{items.push((311,"Открыть во вкладке".into()));}
        items.push((309, "Уведомления Hadal…".into()));
        if !self.model.borrow().stream{items.push((310,"Информация и уведомления Telegram…".into()));}
        items.push((307, "К первому непрочитанному".into()));
        items.push((
            308,
            format!(
                "Невидимка · {}…",
                if self.invisible(id) {
                    "вкл"
                } else {
                    "выкл"
                }
            ),
        ));
        if forum {
            items.push((305, "Показать темы".into()));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let selected = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(false);
        let Some(i) = self.model.borrow().ids.get(&id).copied() else {
            return;
        };
        match selected {
            300 | 301 => {
                let list = folders::list(if selected == 300 { -1 } else { 0 });
                if !self.send(json!({"@type":"addChatToList","chat_id":id,"chat_list":list,"@extra":{"op":"move_archive","chat":id}})){
                    self.alert("Не удалось переместить чат.");
                }
            }
            302 => self.membership_menu(id, x, y),
            310 => self.open_chat_profile(id),
            311=>{let topic=self.model.borrow().chats[i].forum.active;self.chat_tab_open(id,topic);},
            309=>self.notice_menu(id,x,y),305 => self.select(i),
            306=>{if !self.send(json!({"@type":"toggleChatIsMarkedAsUnread","chat_id":id,"is_marked_as_unread":!marked,"@extra":{"op":"mark","chat":id,"value":!marked}})){self.alert("Не удалось изменить отметку.");}},
            307=>{if self.model.borrow().chats[i].unread>0{self.model.borrow_mut().chats[i].position=None;self.select(i);}else{self.alert("Новых сообщений нет.")}},
            308=>self.read_menu(id,x,y),
            _ => {}
        }
    }
    pub fn nav_hit(&self,x:i32,y:i32)->bool{
        use crate::sidebar_layout as sl;
        let g=self.geo.get();if x>=g.side{return y<HEAD&&self.forum_active();}
        if x<sl::RAIL{return sl::hit(g,&self.model.borrow(),self.update_button_visible(),x,y).is_some();}
        if self.nav.open.get(){return y>=sl::FILTER_Y;}
        let m=self.model.borrow();
        crate::composer_geometry::contains(sl::filter_all(),x,y)||crate::composer_geometry::contains(sl::filter_unread(g),x,y)
        ||m.ready&&!m.bot&&!m.demo&&crate::composer_geometry::contains(sl::archive(g),x,y)
    }
    pub unsafe fn nav_click(&self,x:i32,y:i32)->bool{
        use crate::sidebar_layout as sl;
        let g=self.geo.get();
        if x>=g.side{if y<HEAD&&self.forum_active(){self.show_topics(!self.nav.open.get());return true;}return false;}
        if x<sl::RAIL{return false;}
        if self.nav.open.get(){
            if y<sl::FILTER_Y{return false;}
            if y<99{
                if crate::composer_geometry::contains(sl::topic_refresh(g),x,y){self.load_topics(false);}
                else{self.show_topics(false);}
            }else if y<TOP{self.switch_topic(0);}
            else{self.choose_topic_row(((y-TOP)/TOPIC_ROW)as usize);}
            return true;
        }
        let archive={let m=self.model.borrow();m.ready&&!m.bot&&!m.demo&&crate::composer_geometry::contains(sl::archive(g),x,y)};
        if archive{let next={let m=self.model.borrow();if m.folders.active==-1{m.folders.archive_back()}else{-1}};self.switch_folder(next);return true;}
        if crate::composer_geometry::contains(sl::filter_all(),x,y)||crate::composer_geometry::contains(sl::filter_unread(g),x,y){
            let mut m=self.model.borrow_mut();m.only_unread=crate::composer_geometry::contains(sl::filter_unread(g),x,y);m.first=0;drop(m);self.left_redraw();return true;
        }
        false
    }
}

#[cfg(test)]mod topic_row_projection_tests{use super::*;
 #[test]fn unfiltered_topics_borrow_live_order_and_preserve_indices(){let mut c=Chat::default();for id in 1..=20000{let mut t=topics::Topic::default();t.id=id;c.forum.topics.push(t);}let a=rows(&c,"");assert_eq!(a.len(),20000);assert_eq!(a.filtered.capacity(),0);assert_eq!(a.all.as_ptr(),c.forum.topics.as_ptr());assert_eq!(a.get(19999).unwrap().id,20000);assert_eq!(a.iter().skip(15000).take(4).map(|t|t.id).collect::<Vec<_>>(),vec![15001,15002,15003,15004]);let b=rows(&c,"no match");assert_eq!(b.len(),0);assert!(b.get(0).is_none());}
}
