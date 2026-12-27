//! Scope-aware invalidation for ordinary TDLib background traffic.
//! Unknown requests remain conservative. No event is suppressed/rerouted.
use super::*;
use std::collections::BTreeSet;
#[derive(Default,Debug)]
pub(super) struct Dirty{pub full:bool,pub right:bool,pub left:bool,pub rows:BTreeSet<i64>,pub unread:bool,pub header:bool,pub tabs:bool,pub history:bool,pub compose:bool,pub reconcile:bool,pub layout:bool,pub viewed:bool}
impl Dirty{
    fn sidebar(&mut self,chat:i64){if chat!=0{self.rows.insert(chat);}else{self.left=true;}}
    pub fn active_work(&self)->bool{self.full||self.reconcile||self.layout}
}
#[derive(Default)]
pub(super) struct OrderBatch{pub full:bool,pub changed:BTreeSet<usize>}
#[derive(Clone,Debug,PartialEq,Eq)]
struct SideFace{pinned:bool,verified:bool,emoji:Option<crate::model::peer_status::EmojiStatus>,last:i64,outbox:i64,title:String,tag:String,preview:String,unread:u32,marked:bool,mentions:u32,reactions:u32,photo:Option<crate::media::File>,private:bool}
impl SideFace{
 fn read(m:&Model,id:i64)->Option<Self>{let c=m.chats.get(*m.ids.get(&id)?)?;let d=c.real.as_ref()?;Some(Self{pinned:c.positions.pinned(m.folders.active),verified:c.verified,emoji:m.peer_statuses.chat(c),last:c.server_last_message,outbox:c.outbox,title:c.name.clone(),tag:c.tag.clone(),preview:d.preview.clone(),unread:c.unread,marked:c.marked,mentions:c.events.mentions,reactions:c.events.reactions,photo:c.photo.clone(),private:c.private})}
 fn unread(&self,stream:bool)->bool{self.unread>0||self.marked||!stream&&(self.mentions>0||self.reactions>0)}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum Kind{Full,OwnPaint,Header,Chat,User,Group,Topic,TopicPreview,Notice,Poll,ReadAck,DraftAck}
fn kind(v:&Value)->Kind{
 let ty=v["@type"].as_str().unwrap_or("");let op=v["@extra"]["op"].as_str().unwrap_or("");
 if op=="pinned_strip"{return Kind::OwnPaint}
 if ty=="updateFile"||matches!(op,"download"|"cancel_download"|"autoload"|"autoload_cancel"){return Kind::OwnPaint}
 if op=="sidebar_topics"{return Kind::TopicPreview}
 if op=="view"{return Kind::ReadAck}
 if op=="draft_sync_write"{return Kind::DraftAck}
 if op=="draft_sync_lookup"{return match ty{"chat"=>Kind::Chat,"forumTopic"=>Kind::Topic,"error"=>Kind::DraftAck,_=>Kind::Full}}
 if op=="chat_tab_metadata"{return match ty{"chat"=>Kind::Chat,"forumTopic"=>Kind::Topic,"error"=>Kind::OwnPaint,_=>Kind::Full}}
 if op=="dev_archive_verify"{return match ty{"chat"=>Kind::Chat,"supergroup"|"basicGroup"=>Kind::Group,"error"=>Kind::OwnPaint,_=>Kind::Full}}
 if !v["@extra"].is_null(){return Kind::Full}
 match ty{
  "updateChatAction"|"updateUserStatus"=>Kind::Header,
  "updateUser"=>Kind::User,
  "updateSupergroup"|"updateBasicGroup"=>Kind::Group,
  "updateForumTopic"|"updateForumTopicInfo"|"updateChatViewAsTopics"=>Kind::Topic,
  "updatePoll"=>Kind::Poll,
  "updateNotificationGroup"|"updateNotification"|"updateActiveNotifications"|"updateChatNotificationSettings"|"updateScopeNotificationSettings"|"updateUnreadMessageCount"|"updateUnreadChatCount"=>Kind::Notice,
  "updateNewChat"|"chat"|"updateChatTitle"|"updateChatPhoto"|"updateChatEmojiStatus"|"updateChatAccentColors"|"updateChatPosition"|"updateChatAddedToList"|"updateChatRemovedFromList"|"updateChatLastMessage"|"updateChatDraftMessage"|"updateChatReadInbox"|"updateChatReadOutbox"|"updateChatIsMarkedAsUnread"|"updateChatUnreadMentionCount"|"updateChatUnreadReactionCount"|"updateMessageUnreadReactions"|"updateMessageMentionRead"|"updateMessageInteractionInfo"|"updateMessageContent"|"updateMessageEdited"|"updateMessageIsPinned"|"updateDeleteMessages"|"updateMessageEphemeralContent"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateChatBlockList"|"updateChatPermissions"|"updateChatMessageSender"|"updateChatReplyMarkup"|"updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"=>Kind::Chat,
  _=>Kind::Full,
 }
}
fn target(v:&Value)->i64{if matches!(v["@extra"]["op"].as_str(),Some("view"|"draft_sync_write"|"sidebar_topics"))||v["@extra"]["op"]=="draft_sync_lookup"&&v["@type"]=="error"{return number(&v["@extra"]["chat"])}match v["@type"].as_str().unwrap_or(""){
 "updateNewChat"=>number(&v["chat"]["id"]),"chat"=>number(&v["id"]),
 "updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"=>number(&v["message"]["chat_id"]),
 "updateForumTopicInfo"|"forumTopic"=>number(&v["info"]["chat_id"]),
 "message"=>number(&v["chat_id"]),_=>number(&v["chat_id"]),
}}
fn order_targets(v:&Value,bot:bool)->Option<Vec<i64>>{
 if !crate::wake_data::order_may_change(v,bot){return Some(vec![])}
 if v["@extra"]=="me"||matches!(v["@type"].as_str(),Some("updateChatFolders"|"localError"|"closed"|"updateAuthorizationState")){return None}
 let mut ids=vec![];if v["@type"]=="messages"{ids.extend(v["messages"].as_array().into_iter().flatten().map(|m|number(&m["chat_id"])).filter(|n|*n!=0));}else{let id=target(v);if id!=0{ids.push(id);}}
 ids.sort_unstable();ids.dedup();if ids.is_empty(){None}else{Some(ids)}
}
fn rank(m:&Model,id:i64)->Option<crate::live::order_data::Rank>{m.ids.get(&id).and_then(|i|m.order_entry(*i))}
fn active_reply_source(a:&App,m:&Model,v:&Value)->bool{
 let ty=v["@type"].as_str().unwrap_or("");if !matches!(ty,"updateDeleteMessages"|"updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent"|"updateChatHasProtectedContent"|"updateChatPermissions"|"updateChatBlockList"){return false}
 let chat=target(v);if chat==0{return false}
 let matches_id=|id:i64|match ty{"updateDeleteMessages"=>v["message_ids"].as_array().is_some_and(|ids|ids.iter().any(|n|number(n)==id)),"updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent"=>number(&v["message_id"])==id,_=>true};
 if a.ui.borrow().quote_targets.values().any(|(c,id)|*c==chat&&matches_id(*id)){return true}
 m.selected().is_some_and(|c|c.recent.iter().any(|r|r.data.reply.as_ref().is_some_and(|q|(q.chat==chat||q.chat==0&&r.data.chat_id==chat)&&matches_id(q.id))))
}
fn author_related(m:&Model,id:i64,user:bool)->bool{
 if id==0{return false}
 m.selected().is_some_and(|c|c.recent.iter().any(|r|{let row=&r.data;
 let direct=if user{!Model::author_is_chat(row)&&row.sender==id}else{Model::author_is_chat(row)&&(row.sender==id||row.channel==id)};
 direct||row.comments.as_ref().is_some_and(|c|c.recent.contains(&id))||match &row.forwarded{crate::text_data::ForwardOrigin::User(n)=>user&&*n==id,crate::text_data::ForwardOrigin::Chat(n,_)|crate::text_data::ForwardOrigin::Channel(n,_,_)=>!user&&*n==id,_=>false}||user&&row.special.as_ref().is_some_and(|s|s.actors.contains(&id))
 }))
}
fn sender_related(m:&Model,id:i64,user:bool)->bool{m.selected().is_some_and(|c|if user{number(&c.send_as["user_id"])==id&&id!=0}else{number(&c.send_as["chat_id"])==id&&id!=0})}
fn active_message(m:&Model,v:&Value)->bool{let Some(c)=m.selected()else{return false};match v["@type"].as_str().unwrap_or(""){
 "updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"|"updateChatLastMessage"=>{
 let raw=if v["@type"]=="updateChatLastMessage"{&v["last_message"]}else{&v["message"]};let topic=&raw["topic_id"];let id=number(&raw["id"]);let old=number(&v["old_message_id"]);
 old!=0&&m.row(old).is_some()||id>0&&c.forum.scope.as_ref().map_or_else(||c.forum.active==0||topic["@type"]=="messageTopicForum"&&number(&topic["forum_topic_id"])==i64::from(c.forum.active),|s|s.matches(topic,id))
 },
 "updateDeleteMessages"=>v["message_ids"].as_array().is_some_and(|ids|c.recent.iter().any(|r|ids.iter().any(|n|number(n)==r.data.id))),
 "updateMessageInteractionInfo"|"updateMessageContent"|"updateMessageEdited"|"updateMessageIsPinned"|"updateMessageEphemeralContent"=>m.row(number(&v["message_id"])).is_some(),
 _=>true,
}}
pub(super) struct Probe{kind:Kind,user:i64,prior_status:Option<crate::model::peer_status::EmojiStatus>,verified_revision:u64,target:i64,face:Option<SideFace>,order:Option<Vec<(i64,Option<crate::live::order_data::Rank>)>>,version:u64,bands:Option<(i32,i32,i32,i32)>,archive:crate::dev_archive::Projection,policy_version:u64,target_allowed:bool,scope:Option<(i64,i32)>,peer:bool,active:bool,active_msg:bool,related:bool,sender:bool,reply:bool,tab:bool,overlay:bool,nav:bool,find:bool,sidebar_topics:Option<u64>,sidebar_members:u64}
impl Probe{
 pub fn before(a:&App,v:&Value)->Self{
    let m=a.model.borrow();let k=kind(v);let target=target(v);let selected=m.selected();let scope=m.current_id().map(|id|(id,selected.map_or(0,|c|c.forum.active)));
    let ty=v["@type"].as_str().unwrap_or("");
    let user=if ty=="updateUser"{number(&v["user"]["id"])}else{number(&v["user_id"])};
    let active=scope.is_some_and(|(id,_)|id==target)||k==Kind::Group&&selected.is_some_and(|c|if matches!(ty,"updateSupergroup"|"supergroup"){c.supergroup!=0&&c.supergroup==number(if ty=="supergroup"{&v["id"]}else{&v["supergroup"]["id"]})}else{c.basic_group!=0&&c.basic_group==number(if ty=="basicGroup"{&v["id"]}else{&v["basic_group"]["id"]})});
    let active_msg=active&&active_message(&m,v)||k==Kind::Poll&&selected.is_some_and(|c|c.recent.iter().any(|r|number(&r.data.format["poll"]["id"])==number(&v["poll"]["id"])));
    let peer=user!=0&&selected.is_some_and(|c|c.peer_user==user);
    let related=match k{Kind::User=>author_related(&m,user,true),Kind::Chat if matches!(ty,"updateChatTitle"|"updateChatPhoto"|"updateChatAccentColors"|"updateNewChat"|"chat")=>author_related(&m,target,false),_=>false};
    let sender=match k{Kind::User=>sender_related(&m,user,true),Kind::Chat if matches!(ty,"updateChatTitle"|"updateNewChat"|"chat")=>sender_related(&m,target,false),_=>false};
    let tab=target!=0&&a.resume.borrow().tabs.rows.iter().any(|t|t.chat==target);
    let order=order_targets(v,m.bot).map(|ids|ids.into_iter().map(|id|(id,rank(&m,id))).collect());
    let face=if k==Kind::Chat{SideFace::read(&m,target)}else{None};
    let sidebar_topics=matches!(k,Kind::Topic|Kind::TopicPreview).then(||m.sidebar_topic_stamp(target));
    let sidebar_members=m.sidebar_topic_visibility_revision();
    let bands=(active||sender||matches!(k,Kind::Full)).then(||(a.pinned_height(&m),a.chat_tabs_height(&m),a.reading_filter_height(&m),a.composer_bands(&m).sender_top));
    let r=a.resume.borrow();let archive=r.dev_archive.projection(m.current_id().unwrap_or(0));let policy_version=r.dev_archive.policy.revision();let target_allowed=r.dev_archive.policy.allowed(target);drop(r);Self{kind:k,user,prior_status:if k==Kind::User{m.peer_statuses.user(user)}else{None},verified_revision:m.verified_revision,target,face,order,version:m.history_version,bands,archive,policy_version,target_allowed,scope,peer,active,active_msg,related,sender,reply:active_reply_source(a,&m,v),tab,overlay:a.panel.open()||a.contact_is_open()||a.ui.borrow().zoom.is_some(),nav:a.nav.open.get(),find:m.find.active,sidebar_topics,sidebar_members}
 }
 pub fn after(self,a:&App,vtype:&str,dirty:&mut Dirty,order:&mut OrderBatch){
    let m=a.model.borrow();match self.order{None=>order.full=true,Some(rows)=>for (id,old) in rows{if rank(&m,id)!=old{if let Some(&i)=m.ids.get(&id){order.changed.insert(i);}else{order.full=true;}}}}
    let changed_scope=self.scope!=m.current_id().map(|id|(id,m.selected().map_or(0,|c|c.forum.active)));
    if changed_scope{dirty.full=true;return}
    if self.verified_revision != m.verified_revision && !m.stream {
        dirty.left = true;
        dirty.header |= self.active || self.peer;
    }
    if self.bands.is_some_and(|old|old!=(a.pinned_height(&m),a.chat_tabs_height(&m),a.reading_filter_height(&m),a.composer_bands(&m).sender_top)){
        // Old strip pixels and new viewport bounds both need refresh. Reuse
        // measured rows, but never acknowledge from the stale old hit region.
        dirty.right=true;dirty.history=true;dirty.header=true;dirty.compose=true;dirty.reconcile=true;
    }
    let (archive,policy_version,target_allowed)={let r=a.resume.borrow();(r.dev_archive.projection(m.current_id().unwrap_or(0)),r.dev_archive.policy.revision(),r.dev_archive.policy.allowed(self.target))};
    if m.history_version!=self.version||archive!=self.archive{dirty.history=true;dirty.layout=true;}
    // Membership/protection changes can revoke a draft preview or a nested
    // source in an otherwise unrelated visible chat. Preserve the old full
    // security repaint for actual group-policy transitions only.
    if self.kind==Kind::Group&&policy_version!=self.policy_version{dirty.full=true;return}
    if self.kind==Kind::Chat&&self.target_allowed!=target_allowed{dirty.sidebar(self.target);dirty.tabs|=self.tab;}
    if self.reply{dirty.history=true;dirty.reconcile=true;}
    if self.sidebar_members!=m.sidebar_topic_visibility_revision(){dirty.left=true;}
    if self.sidebar_topics.is_some_and(|old|old!=m.sidebar_topic_stamp(self.target))&&!self.overlay{dirty.sidebar(self.target);}
    // Settings/contact/zoom screens depend on separate event state. Do not
    // under-invalidate these specialized surfaces; conservative full paint.
    if self.overlay&&!matches!(self.kind,Kind::OwnPaint|Kind::TopicPreview){dirty.full=true;return}
    match self.kind{
      Kind::OwnPaint|Kind::TopicPreview=>{},
      Kind::Full=>dirty.full=true,
      Kind::Header=>{if self.active||self.peer{dirty.header=true;}},
      Kind::ReadAck=>{if self.active{dirty.header=true;dirty.viewed=true;}},
      Kind::DraftAck=>{dirty.sidebar(self.target);if self.active{dirty.compose=true;}},
      Kind::Notice=>match vtype {
          "updateChatNotificationSettings" => dirty.sidebar(self.target),
          "updateScopeNotificationSettings" | "scopeNotificationSettings" => dirty.left = true,
          _ => {}
      },
      Kind::User=>{
        dirty.header|=self.peer||self.sender;
        dirty.compose|=self.sender;
        dirty.history|=self.related;
        if self.find || !m.stream && self.user > 0 && self.user == m.me {
            // The account rail can be visible even when Saved Messages is absent.
            dirty.left=true;
        } else if !m.stream && self.prior_status != m.peer_statuses.user(self.user) {
            // The TDLib private chat id is its user id.
            dirty.sidebar(self.user);
        }
      },
      Kind::Group=>{if self.active{dirty.header=true;dirty.history=true;dirty.compose=true;dirty.reconcile=true;dirty.left|=self.nav;}},
      Kind::Topic=>{if self.active{dirty.header=true;dirty.history=true;dirty.compose=true;dirty.reconcile=true;dirty.left|=self.nav;}dirty.tabs|=self.tab;},
      Kind::Poll=>dirty.history|=self.active_msg,
      Kind::Chat=>{
        let next=SideFace::read(&m,self.target);let changed=self.face!=next;
        if changed{dirty.sidebar(self.target);dirty.unread|=self.face.as_ref().is_some_and(|x|x.unread(m.stream))!=next.as_ref().is_some_and(|x|x.unread(m.stream));}
        if matches!(vtype, "updateChatDraftMessage" | "chat" | "updateChatLastMessage"
            | "updateMessageContent" | "updateChatHasProtectedContent" | "updateDeleteMessages") {
            dirty.sidebar(self.target);
        }
        if self.find&&(changed||matches!(vtype,"updateChatTitle"|"chat"|"updateNewChat")){dirty.left=true;}
        dirty.tabs|=self.tab&&matches!(vtype,"updateChatTitle"|"updateChatHasProtectedContent"|"updateNewChat"|"chat");
        if self.related{dirty.history=true;}if self.sender{dirty.header=true;dirty.compose=true;}
        if self.active{
          if self.nav && matches!(vtype, "updateMessageEdited" | "updateMessageContent"
              | "updateDeleteMessages" | "updateMessageEphemeralContent" | "updateChatHasProtectedContent"
              | "updateChatMessageAutoDeleteTime" | "updateChatBlockList") {
              dirty.left = true;
          }
          match vtype{
            "updateMessageInteractionInfo"|"updateMessageIsPinned"=>{dirty.history|=self.active_msg;if vtype=="updateMessageIsPinned"{dirty.tabs=true;dirty.header=true;}},
            "updateMessageEdited"|"updateMessageContent"|"updateDeleteMessages"|"updateMessageEphemeralContent"=>{dirty.history|=self.active_msg;dirty.compose=true;dirty.reconcile=true;dirty.tabs=true;},
            "updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"|"updateChatLastMessage"=>{dirty.history|=self.active_msg;dirty.header=true;dirty.reconcile|=self.active_msg;dirty.compose|=matches!(vtype,"updateMessageSendFailed"|"updateMessageSendSucceeded");dirty.left|=self.nav;},
            "updateChatReadInbox"|"updateChatReadOutbox"|"updateMessageUnreadReactions"|"updateMessageMentionRead"|"updateChatUnreadMentionCount"|"updateChatUnreadReactionCount"=>{dirty.history=true;dirty.header=true;},
            "updateChatHasProtectedContent"|"updateChatBlockList"|"updateChatPermissions"|"updateChatMessageSender"|"updateChatReplyMarkup"|"updateNewChat"|"chat"=>{dirty.history=true;dirty.header=true;dirty.compose=true;dirty.reconcile=true;},
            "updateChatTitle"|"updateChatPhoto"|"updateChatEmojiStatus"|"updateChatAccentColors"=>dirty.header=true,
            _=>dirty.header=true,
          }
        }
      }
    }
 }
}
#[cfg(test)]mod tests{use super::*;#[test]fn ordinary_background_traffic_has_typed_masks(){for ty in ["updateMessageInteractionInfo","updateChatTitle","updateChatEmojiStatus","updateChatReadInbox","updateNewMessage","updateChatPosition"]{assert_eq!(kind(&json!({"@type":ty})),Kind::Chat);}assert_eq!(kind(&json!({"@type":"updateUserStatus"})),Kind::Header);assert_eq!(kind(&json!({"@type":"updateNotificationGroup"})),Kind::Notice);assert_eq!(kind(&json!({"@type":"error","@extra":{"op":"unknown"}})),Kind::Full);}}

#[cfg(test)]
mod replay_tests{
 use super::*;
 fn fixture(n:usize,history:usize)->Model{
    let mut m=Model::login("synthetic",false,0);m.ready=true;m.connected=true;m.me=900_001;
    for id in 1..=n as i64{
        m.handle(&json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate","user_id":id},"title":format!("Чат {id}"),"positions":[{"list":{"@type":"chatListMain"},"order":(id*97).to_string()}],"unread_count":0,"has_protected_content":false,"permissions":{"can_send_basic_messages":true}}));
    }
    m.active=m.ids[&1];m.chats[m.active].paging=true;
    for id in 1..=history as i64{m.ingest(crate::dialogs::message(&json!({"@type":"message","id":id,"chat_id":1,"date":1700000000+id,"sender_id":{"@type":"messageSenderUser","user_id":1},"is_outgoing":false,"content":{"@type":"messageText","text":format!("Активная история {id}")}})).unwrap(),false);}
    m.chats[m.active].paging=false;
    for chat in 2..=1001i64{m.ingest(crate::dialogs::message(&json!({"@type":"message","id":1,"chat_id":chat,"date":1700000000,"sender_id":{"@type":"messageSenderUser","user_id":chat},"is_outgoing":false,"content":{"@type":"messageText","text":"Фоновое сообщение"}})).unwrap(),false);}
    m.sort_live();m
 }
 fn events()->Vec<Value>{(0..1000i64).map(|i|{let chat=i+2;if i%10==0{json!({"@type":"updateChatPosition","chat_id":chat,"position":{"list":{"@type":"chatListMain"},"order":if i%20==0{(1_000_000+i).to_string()}else{(chat*97).to_string()}}})}else if i%10==1{json!({"@type":"updateChatTitle","chat_id":chat,"title":format!("Чат {chat}")})}else if i%10==2{json!({"@type":"updateChatReadInbox","chat_id":chat,"unread_count":1,"last_read_inbox_message_id":0})}else{json!({"@type":"updateMessageInteractionInfo","chat_id":chat,"message_id":1,"interaction_info":{"view_count":i+1,"reactions":{"reactions":[{"type":{"@type":"reactionTypeEmoji","emoji":"👍"},"total_count":i+1,"is_chosen":false}]}}})}}).collect()}
 #[test]
 #[ignore="10k real Model rows and 1000 synthetic TDLib events; separate benchmark"]
 fn model_replay_p95(){
    use std::time::Instant;let events=events();let mut baseline=fixture(10_000,1000);let mut next=fixture(10_000,1000);let initial=next.history_version;let mut before=vec![];let mut after=vec![];let mut reordered=0;
    for v in events{let at=Instant::now();baseline.handle(&v);baseline.sort_live();std::hint::black_box(baseline.filtered().count());before.push(at.elapsed().as_nanos());
      let at=Instant::now();let targets=order_targets(&v,next.bot).unwrap_or_default().into_iter().map(|id|(id,rank(&next,id))).collect::<Vec<_>>();next.handle(&v);let changed=targets.into_iter().filter_map(|(id,old)|(rank(&next,id)!=old).then(||next.ids[&id])).collect::<BTreeSet<_>>();if !changed.is_empty(){reordered+=1;next.merge_live_order(&changed);}std::hint::black_box(next.filtered().count());after.push(at.elapsed().as_nanos());}
    assert_eq!(next.history_version,initial);assert_eq!(next.order,baseline.order);assert_eq!(next.unread_count(),baseline.unread_count());assert_eq!(next.selected().unwrap().recent.len(),1000);
    for id in 2..=1001i64{let a=&next.chats[next.ids[&id]];let b=&baseline.chats[baseline.ids[&id]];assert_eq!(a.recent[0].data,b.recent[0].data);assert_eq!(a.unread,b.unread);}
    assert_eq!(reordered,50);before.sort_unstable();after.sort_unstable();eprintln!("Real Model 10k chats/1000 active rows/1000 events, legacy full sort vs exact change: p95/p99 {} / {} us -> {} / {} us; {} order changes, no active revisions",before[949]/1000,before[989]/1000,after[949]/1000,after[989]/1000,reordered);
 }
 fn hidden_replay(rows:usize,mixed:bool){unsafe{
    let _apartment=crate::accessibility::Apartment::new();
    let _graphics=crate::rich_layout::ThreadGraphics;
    let a=crate::create().expect("native main window");a.preferences.set(profiles::Settings{close_to_tray:false,minimize_to_tray:false,build_quiet:false,..a.preferences.get()});
    let (session,_commands,events_tx)=crate::network::memory_session();a.session.replace(Some(session));a.model.replace(fixture(10_000,rows));
    // Complete actual progressive native layout in memory; no visible window.
    for _ in 0..250{crate::offscreen(&a,|_,_,_|{});if !a.ui.borrow().history.pending(){break}}
    assert!(!a.ui.borrow().history.pending());assert_eq!(IsWindowVisible(a.hwnd),0);let revision=a.model.borrow().history_version;let builds=a.ui.borrow().history.test_plan_builds();assert!(builds>0);
    let mut timings=vec![];
    let events=events();
    for (i,batch) in events.chunks(4).enumerate(){
        let start=std::time::Instant::now();
        for v in batch{events_tx.send(v.clone()).unwrap();}
        if mixed{
            events_tx.send(json!({"@type":"updateFile","file":{"id":8765,"size":65536,
                "local":{"is_downloading_active":true,"downloaded_size":(i+1)*128}}})).unwrap();
            a.update_input(&crate::accounts::wide(&format!("Пишу сообщение 🪸 {i}")));
        }
        for _ in 0..batch.len(){a.drain();}
        crate::offscreen(&a,|_,_,_|{});
        timings.push(start.elapsed().as_nanos());
    }
    if mixed {
        assert_eq!(a.files.borrow().observed_bytes(8765),Some(250*128));
        assert_eq!(crate::get_text(a.editor),"Пишу сообщение 🪸 249");
    }
    assert_eq!(a.model.borrow().history_version,revision);assert_eq!(a.ui.borrow().history.test_plan_builds(),builds);assert!(!a.ui.borrow().history.pending());assert_eq!(a.model.borrow().selected().unwrap().recent.len(),rows);assert_eq!(IsWindowVisible(a.hwnd),0);
    {let m=a.model.borrow();for i in 0..1000i64{let chat=i+2;let c=&m.chats[m.ids[&chat]];if i%10==0{assert_eq!(c.real.as_ref().unwrap().order,if i%20==0{1_000_000+i}else{chat*97});}else if i%10==2{assert_eq!(c.unread,1);}else if i%10!=1{assert_eq!(c.recent[0].data.views,i+1);assert_eq!(c.recent[0].data.reactions,vec![("👍".into(),i+1,false)]);}}}
    timings.sort_unstable();eprintln!("Native hidden replay mixed={mixed} {rows} active rows, 250 batches/1000 events with paint: p95/p99 {} / {} us; active history plan rebuilds 0",timings[237]/1000,timings[247]/1000);
    assert_ne!(DestroyWindow(a.hwnd),0);
 }}
 #[test]
 #[ignore="hidden native HWND and synthetic memory session; separate process"]
 fn hidden_replay_preserves_history_plan(){hidden_replay(1000,false)}
 #[test]
 #[ignore="hidden native HWND and synthetic memory session; separate process"]
 fn hidden_replay_180(){hidden_replay(180,false)}
 #[test]
 #[ignore="mixed media, text and 1000 synthetic TDLib events; separate benchmark"]
 fn hidden_replay_mixed_input(){hidden_replay(1000,true)}
}
