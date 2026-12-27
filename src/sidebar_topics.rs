//! Small, session-local preview of actual forum topics. TDLib's chat type
//! contains no recent-topics field. Use the first getForumTopics page only
//! when the chat is in the visible sidebar, or reuse its opened forum list.
//! No message bodies or draft contents from these pages enter this cache.
use super::Topic;
use crate::{live::number,model::Model};
use serde_json::{json,Value};
use std::{cell::RefCell,collections::{HashMap,VecDeque},time::{Duration,Instant}};
pub const LIMIT:usize=4;
const FETCH_LIMIT:i32=6; // permit omitted/hidden entries without paging every chat
const MAX_VISIBLE:usize=64;const MAX_CACHE:usize=80;const MAX_PENDING:usize=2;
const SPACING:Duration=Duration::from_secs(2);
const DIRTY_INTERVAL:Duration=Duration::from_secs(8);
const FRESHNESS:Duration=Duration::from_secs(90);
const TIMEOUT:Duration=Duration::from_secs(20);
const RETRY:Duration=Duration::from_secs(30);

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Icon{pub color:Option<u32>,pub custom_emoji_id:i64,pub general:bool}
impl Icon{pub(super) fn parse(info:&Value)->Self{
    let color=info["icon"]["color"].as_u64().filter(|n|*n<=0xffffff).map(|n|n as u32);
    Self{color,custom_emoji_id:number(&info["icon"]["custom_emoji_id"]).max(0),general:info["is_general"]==true}
}}
pub(super) fn real_name(info:&Value)->Option<String>{
    let raw=info["name"].as_str()?;
    let text=crate::notice_data::safe_text(raw,128);
    let name=text.trim();(!name.is_empty()).then(||name.to_owned())
}
/// Borrowed display data; stack array in the renderer, no heap allocation on paint.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct SidebarTopic<'a>{
    pub id:i32,pub name:&'a str,pub color:Option<u32>,pub custom_emoji_id:i64,pub general:bool,pub closed:bool,pub pinned:bool,
    last_message: (i64, i64),
}
fn topic_last_message(chat: i64, topic: i64, last: &Value) -> i64 {
    let target = &last["topic_id"];
    if !last["sending_state"].is_null() || !last["scheduling_state"].is_null()
        || !last["chat_id"].is_null() && number(&last["chat_id"]) != chat
        || !target.is_null() && (target["@type"] != "messageTopicForum" || number(&target["forum_topic_id"]) != topic)
    {
        return 0;
    }
    number(&last["id"]).max(0)
}
#[derive(Clone,Debug,PartialEq,Eq)]struct Row{id:i32,name:String,icon:Icon,closed:bool,pinned:bool,order:i64,date:i64,last_message:i64}
impl Row{
    fn parse(chat:i64,row:&Value)->Option<Self>{
        let info=&row["info"];let id=i32::try_from(number(&info["forum_topic_id"])).ok()?;
        let order=number(&row["order"]);if id<=0||number(&info["chat_id"])!=chat||info["is_hidden"]!=false||order<=0{return None}
        let last = &row["last_message"];
        let last_message = topic_last_message(chat, i64::from(id), last);
        Some(Self{id,name:real_name(info)?,icon:Icon::parse(info),closed:info["is_closed"]==true,pinned:row["is_pinned"]==true,order,date:number(&last["date"]).max(0),last_message})
    }
    fn rank(&self)->(bool,i64,i64,std::cmp::Reverse<i32>){rank(self.date,self.order,self.id)}
    fn face(&self)->SidebarTopic<'_>{SidebarTopic{id:self.id,name:&self.name,color:self.icon.color,custom_emoji_id:self.icon.custom_emoji_id,general:self.icon.general,closed:self.closed,pinned:self.pinned,last_message:(self.last_message,self.date)}}
}
// Desktop-style recent topics use real last-message dates. TDLib's order
// (which includes pinning) is only the stable fallback for unknown dates/ties.
pub(super) fn rank(date:i64,order:i64,id:i32)->(bool,i64,i64,std::cmp::Reverse<i32>){(date>0,date.max(0),order,std::cmp::Reverse(id))}
fn sort_rows(rows:&mut [Row]){rows.sort_unstable_by_key(|r|std::cmp::Reverse(r.rank()));}
impl Topic{fn face(&self)->Option<SidebarTopic<'_>>{
    if self.id<=0||self.order<=0||self.sidebar_hidden||!self.sidebar_named||self.name.is_empty(){return None}
    Some(self.visual())
}
pub(crate) fn visual(&self)->SidebarTopic<'_>{
    SidebarTopic{id:self.id,name:&self.name,color:self.sidebar_icon.color,custom_emoji_id:self.sidebar_icon.custom_emoji_id,general:self.sidebar_icon.general,closed:self.closed,pinned:self.pinned,last_message:(self.last,self.sidebar_date)}
}}
#[derive(Default)]struct Entry{
    group:i64,rows:Vec<Row>,received:Option<Instant>,attempt:Option<Instant>,retry_after:Option<Instant>,
    meta:u64,activity:u64,dirty:bool,blocked:bool,
}
#[derive(Clone,Copy)]struct Pending{chat:i64,group:i64,token:u64,at:Instant,meta:u64,activity:u64}
#[derive(Default)]pub(crate) struct SidebarTopics{
    interests:RefCell<Vec<i64>>,members:HashMap<i64,Instant>,visibility_revision:u64,
    cache:HashMap<i64,Entry>,lru:VecDeque<i64>,pending:Vec<Pending>,serial:u64,last_send:Option<Instant>,
}
impl SidebarTopics{
    fn touch(&mut self,chat:i64){self.lru.retain(|id|*id!=chat);self.lru.push_front(chat);}
    fn allocate(&mut self,chat:i64,group:i64,visible:&[i64])->bool{
        if self.cache.get(&chat).is_some_and(|e|e.group!=group){self.remove(chat);}
        if self.cache.contains_key(&chat){self.touch(chat);return true}
        if self.cache.len()>=MAX_CACHE{
            let victim=self.lru.iter().rev().find(|id|!visible.contains(id)&&!self.pending.iter().any(|p|p.chat==**id)).copied();
            let Some(victim)=victim else{return false};self.remove(victim);
        }
        self.cache.insert(chat,Entry{group,..Entry::default()});self.touch(chat);true
    }
    fn remove(&mut self,chat:i64){self.cache.remove(&chat);self.lru.retain(|id|*id!=chat);self.pending.retain(|p|p.chat!=chat);}
    pub(super) fn full_received(&mut self,chat:i64){self.remove(chat);}
    fn membership(&mut self,group:i64,member:bool,now:Instant){
        if group==0{return}
        if member{
            if let std::collections::hash_map::Entry::Vacant(e)=self.members.entry(group){e.insert(now);self.visibility_revision=self.visibility_revision.wrapping_add(1);}
        }else if self.members.remove(&group).is_some(){
            let remove=self.cache.iter().filter_map(|(id,e)|(e.group==group).then_some(*id)).collect::<Vec<_>>();
            for id in remove{self.remove(id);}
            self.visibility_revision=self.visibility_revision.wrapping_add(1);
        }
    }
    fn expire(&mut self,now:Instant){
        let mut expired=Vec::new();self.pending.retain(|p|{if now.saturating_duration_since(p.at)>=TIMEOUT{expired.push(p.chat);false}else{true}});
        for chat in expired{if let Some(e)=self.cache.get_mut(&chat){e.retry_after=now.checked_add(RETRY);e.dirty=true;}}
    }
    pub(super) fn event(&mut self,v:&Value,now:Instant){
        match v["@type"].as_str().unwrap_or_default(){
            "updateSupergroup"|"supergroup"=>{
                let g=if v["@type"]=="supergroup"{v}else{&v["supergroup"]};
                // Unknown/left/banned groups never expose previews. Rejoining
                // invalidates stale topic faces from the former entitlement.
                let status=&g["status"];
                let member=match status["@type"].as_str(){Some("chatMemberStatusMember"|"chatMemberStatusAdministrator")=>true,Some("chatMemberStatusCreator"|"chatMemberStatusRestricted")=>status["is_member"]==true,_=>false};
                self.membership(number(&g["id"]),g["is_forum"]==true&&member,now);
            }
            "updateChatHasProtectedContent"=>if v["has_protected_content"]==true{self.remove(number(&v["chat_id"]));},
            "chat"|"updateNewChat"=>{let c=if v["@type"]=="chat"{v}else{&v["chat"]};let id=number(&c["id"]);if c["has_protected_content"]==true{self.remove(id)}else if let Some(e)=self.cache.get_mut(&id){if e.blocked{e.blocked=false;e.dirty=true;e.retry_after=None;}}},
            "updateForumTopicInfo"|"forumTopic"=>{
                let info=&v["info"];let chat=number(&info["chat_id"]);let id=number(&info["forum_topic_id"]);
                if let Some(e)=self.cache.get_mut(&chat){
                    e.dirty=true;e.activity=e.activity.wrapping_add(1);e.blocked=false;e.retry_after=None;
                    let name=real_name(info);
                    if info["is_hidden"]!=false||name.is_none(){
                        e.rows.retain(|r|i64::from(r.id)!=id);e.meta=e.meta.wrapping_add(1);
                    }else if let Some(r)=e.rows.iter_mut().find(|r|i64::from(r.id)==id){
                        let new_name=name.unwrap();let icon=Icon::parse(info);let closed=info["is_closed"]==true;
                        if v["@type"] == "forumTopic" && number(&v["last_message"]["date"]) >= r.date {
                            let next = topic_last_message(chat, id, &v["last_message"]);
                            if next != r.last_message {
                                r.last_message = next;
                                e.meta = e.meta.wrapping_add(1);
                            }
                        }
                        let (pinned,order,date)=if v["@type"]=="forumTopic"{(v["is_pinned"]==true,number(&v["order"]),number(&v["last_message"]["date"]).max(r.date))}else{(r.pinned,r.order,r.date)};
                        if (r.name.as_str(),r.icon,r.closed,r.pinned,r.order,r.date)!=(new_name.as_str(),icon,closed,pinned,order,date){r.name=new_name;r.icon=icon;r.closed=closed;r.pinned=pinned;r.order=order;r.date=date;e.meta=e.meta.wrapping_add(1);}
                    }else{e.meta=e.meta.wrapping_add(1);}
                    sort_rows(&mut e.rows);
                }
            }
            "updateForumTopic"=>if let Some(e)=self.cache.get_mut(&number(&v["chat_id"])){
                e.activity=e.activity.wrapping_add(1);e.dirty=true;
                if let Some(row)=e.rows.iter_mut().find(|r|i64::from(r.id)==number(&v["forum_topic_id"])){
                    if v["is_pinned"].is_boolean()&&row.pinned!=(v["is_pinned"]==true){row.pinned=v["is_pinned"]==true;e.meta=e.meta.wrapping_add(1);}
                }
            },
            "updateNewMessage"|"updateMessageSendSucceeded"|"updateChatLastMessage"=>{
                let msg=if v["@type"]=="updateChatLastMessage"{&v["last_message"]}else{&v["message"]};
                let chat=if v["@type"]=="updateChatLastMessage"{number(&v["chat_id"])}else{number(&msg["chat_id"])};
                if let Some(e)=self.cache.get_mut(&chat){e.activity=e.activity.wrapping_add(1);e.dirty=true;
                    if msg["topic_id"]["@type"]=="messageTopicForum" && number(&msg["id"])>0
                        && msg["sending_state"].is_null() && msg["scheduling_state"].is_null() {
                        let id=number(&msg["topic_id"]["forum_topic_id"]);let date=number(&msg["date"]);
                        if let Some(row)=e.rows.iter_mut().find(|r|i64::from(r.id)==id){
                            let message = number(&msg["id"]);
                            if (date,message) > (row.date,row.last_message) && number(&msg["chat_id"]) == chat {
                                row.date=date;row.last_message=message;sort_rows(&mut e.rows);
                            }
                        }
                    }
                }
            }
            "updateDeleteMessages"=>if v["from_cache"]!=true{if let Some(e)=self.cache.get_mut(&number(&v["chat_id"])){e.activity=e.activity.wrapping_add(1);e.dirty=true;}},
            _=>{}
        }
    }
}
impl Model{
    pub(super) fn sidebar_eligible(&self,index:usize)->Option<(i64,i64,Instant)>{
        if !self.ready||self.demo||self.bot||self.stream||!self.is_forum(index){return None}
        let c=self.chats.get(index)?;let d=c.real.as_ref()?;
        if c.private||c.blocked||d.id==0||d.kind!="group"{return None}
        Some((d.id,c.supergroup,*self.sidebar_topics.members.get(&c.supergroup)?))
    }
    pub(crate) fn sidebar_topic_interest(&self,visible_indices:impl IntoIterator<Item=usize>){
        let mut rows=self.sidebar_topics.interests.borrow_mut();rows.clear();
        if self.stream||self.bot||self.demo||!self.ready{return}
        // A supergroup's forum flag may arrive after the row is first drawn.
        // Private chats, channels and basic groups never need a topic page.
        for i in visible_indices.into_iter().take(MAX_VISIBLE) {
            let Some(c) = self.chats.get(i).filter(|c| c.supergroup != 0) else { continue };
            if let Some(d) = c.real.as_ref().filter(|d| d.kind == "group" && d.id != 0) {
                if !rows.contains(&d.id) {
                    rows.push(d.id);
                }
            }
        }
    }
    pub(crate) fn sidebar_topic_previews(&self,index:usize)->[Option<SidebarTopic<'_>>;LIMIT]{
        let mut out=[None;LIMIT];
        let Some((chat,group,since))=self.sidebar_eligible(index)else{return out};
        let f=&self.chats[index].forum;
        let full=f.sidebar_full_at.filter(|at|*at>=since);
        let entry=self.sidebar_topics.cache.get(&chat).filter(|e|e.group==group);
        if entry.is_some_and(|e|e.blocked){return out}
        if entry.is_some_and(|e|e.received.is_some_and(|at|at>=since&&full.is_none_or(|full|at>=full))){
            for (dst,row) in out.iter_mut().zip(&entry.unwrap().rows){*dst=Some(row.face());}
        }else if full.is_some(){
            for (dst,row) in out.iter_mut().zip(f.sidebar_recent.iter().flatten().filter_map(|i|f.topics.get(*i)).filter_map(Topic::face)){*dst=Some(row);}
        }
        out
    }
    /// Only show a topic next to text that actually came from that topic.
    /// When a different thread is open, its history may have replaced the
    /// last line in memory. An exact TDLib message ID still joins the two.
    pub(crate) fn sidebar_message_topic(
        &self, index: usize, latest: Option<&crate::dialogs::Message>,
    ) -> Option<SidebarTopic<'_>> {
        let c = self.chats.get(index)?;
        let last = c.server_last_message;
        if last <= 0 || c.supergroup == 0 {
            return None;
        }
        let d = c.real.as_ref()?;
        let candidates = self.sidebar_topic_previews(index);
        let mut visible = candidates.into_iter().flatten();
        if let Some(msg) = latest {
            if msg.id != last || msg.chat_id != d.id || msg.date != d.date {
                return None;
            }
            if !msg.topic.is_null() {
                if msg.topic["@type"] != "messageTopicForum" {
                    return None;
                }
                let id = number(&msg.topic["forum_topic_id"]);
                return visible.find(|t| i64::from(t.id) == id);
            }
        }
        // An older cached topic row must not inherit a later dialog's body.
        visible.find(|t| d.date > 0 && t.last_message == (last, d.date))
    }

    pub(crate) fn sidebar_topic_stamp(&self,chat:i64)->u64{
        use std::hash::{Hash,Hasher};
        let mut h=std::collections::hash_map::DefaultHasher::new();
        if let Some(i)=self.ids.get(&chat){
            for row in self.sidebar_topic_previews(*i).into_iter().flatten(){row.id.hash(&mut h);row.last_message.hash(&mut h);row.name.hash(&mut h);row.color.hash(&mut h);row.custom_emoji_id.hash(&mut h);row.general.hash(&mut h);row.closed.hash(&mut h);row.pinned.hash(&mut h);}
        }
        h.finish()
    }
    pub(crate) fn sidebar_topic_visibility_revision(&self)->u64{self.sidebar_topics.visibility_revision}
    pub(crate) fn plan_sidebar_topic_preview(&mut self,now:Instant)->Option<Value>{
        self.sidebar_topics.expire(now);
        if !self.connected||self.sidebar_topics.pending.len()>=MAX_PENDING||self.sidebar_topics.last_send.is_some_and(|at|now.saturating_duration_since(at)<SPACING){return None}
        let interests=self.sidebar_topics.interests.borrow();
        let mut refresh=None;
        let mut cold=None;
        // Never enumerate the account's complete chat list. At most the
        // bounded visible sidebar candidates, with missing faces preferred.
        for chat in interests.iter(){
            let Some(&i)=self.ids.get(chat)else{continue};
            let Some((_,group,since))=self.sidebar_eligible(i)else{continue};
            let f=&self.chats[i].forum;if f.loading||self.sidebar_topics.pending.iter().any(|p|p.chat==*chat){continue}
            let full=f.sidebar_full_at.filter(|at|*at>=since);
            let e=self.sidebar_topics.cache.get(chat).filter(|e|e.group==group);
            if e.is_some_and(|e|e.blocked||e.retry_after.is_some_and(|until|now<until)){continue}
            let cached=e.and_then(|e|e.received).filter(|at|*at>=since);
            let freshest=match(full,cached){(Some(a),Some(b))=>Some(a.max(b)),(a,b)=>a.or(b)};
            let attempted=e.and_then(|e|e.attempt).or(freshest);
            let dirty=e.map_or(f.refresh_due,|e|e.dirty);
            if freshest.is_none(){cold=Some((*chat,group));break}
            let stale=freshest.is_some_and(|at|now.saturating_duration_since(at)>=FRESHNESS);
            let dirty_due=dirty&&attempted.is_none_or(|at|now.saturating_duration_since(at)>=DIRTY_INTERVAL);
            if (stale||dirty_due)&&refresh.is_none(){refresh=Some((*chat,group));}
        }
        let (chat,group)=cold.or(refresh)?;
        // The list is needed only for LRU eviction. The common fresh/idle
        // polling path above performs no heap allocation.
        let visible = if self.sidebar_topics.cache.len() >= MAX_CACHE {
            interests.to_vec()
        } else {
            Vec::new()
        };
        drop(interests);
        if !self.sidebar_topics.allocate(chat,group,&visible){return None}
        let s=&mut self.sidebar_topics;
        let e=s.cache.get_mut(&chat)?;e.attempt=Some(now);
        s.serial=s.serial.wrapping_add(1).max(1);let token=s.serial;
        s.pending.push(Pending{chat,group,token,at:now,meta:e.meta,activity:e.activity});
        s.last_send=Some(now);
        let mut request=super::list(chat,None);request["limit"]=json!(FETCH_LIMIT);
        request["@extra"]=json!({"op":"sidebar_topics","chat":chat,"token":token});Some(request)
    }
    pub(crate) fn reject_sidebar_topic_preview(&mut self,chat:i64,token:u64,now:Instant){
        self.sidebar_topics.pending.retain(|p|p.chat!=chat||p.token!=token);
        if let Some(e)=self.sidebar_topics.cache.get_mut(&chat){e.retry_after=now.checked_add(RETRY);e.dirty=true;}
    }
    pub(crate) fn apply_sidebar_topic_preview(&mut self,v:&Value,now:Instant){
        let chat=number(&v["@extra"]["chat"]);let Some(token)=v["@extra"]["token"].as_u64()else{return};
        let Some(index)=self.sidebar_topics.pending.iter().position(|p|p.chat==chat&&p.token==token)else{return};
        let p=self.sidebar_topics.pending.swap_remove(index);
        let Some(&i)=self.ids.get(&chat)else{return};
        let Some((_,group,_))=self.sidebar_eligible(i)else{self.sidebar_topics.remove(chat);return};
        if group!=p.group{return}
        let full_newer=self.chats[i].forum.sidebar_full_at.is_some_and(|at|at>p.at);
        let Some(e)=self.sidebar_topics.cache.get_mut(&chat)else{return};
        if e.group!=group||e.meta!=p.meta||full_newer{return}
        if v["@type"]=="error"{
            e.retry_after=now.checked_add(RETRY);e.dirty=true;
            if matches!(number(&v["code"]),403|404){e.rows.clear();e.received=None;e.blocked=true;}
            return
        }
        if v["@type"]!="forumTopics"{e.retry_after=now.checked_add(RETRY);return}
        let Some(raw)=v["topics"].as_array()else{e.retry_after=now.checked_add(RETRY);return};
        // Reject cross-chat/malformed pages, not just the offending row.
        if raw.len()>FETCH_LIMIT as usize||raw.iter().any(|r|number(&r["info"]["chat_id"])!=chat){e.retry_after=now.checked_add(RETRY);return}
        let mut rows=raw.iter().filter_map(|r|Row::parse(chat,r)).collect::<Vec<_>>();
        sort_rows(&mut rows);
        let mut seen=std::collections::BTreeSet::new();rows.retain(|r|seen.insert(r.id));rows.truncate(LIMIT);
        e.rows=rows;e.received=Some(now);e.retry_after=None;e.blocked=false;e.dirty=e.activity!=p.activity;
        self.sidebar_topics.touch(chat);
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn group(m:&mut Model,id:i64,position:i64){
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":id,"is_forum":true,"status":{"@type":"chatMemberStatusMember"}}}));
        m.handle(&json!({"@type":"chat","id":-id,"title":format!("Форум {id}"),"type":{"@type":"chatTypeSupergroup","supergroup_id":id,"is_channel":false},"has_protected_content":false,"view_as_topics":true,"positions":[{"list":{"@type":"chatListMain"},"order":position.to_string()}]}));
    }
    fn fixture(n:usize)->Model{
        let mut m=Model::login("synthetic",false,0);m.ready=true;m.connected=true;m.me=9001;
        for id in 1..=n as i64{group(&mut m,id,10_000-id);}
        m.sort_live();m
    }
    fn row(chat:i64,id:i32,name:&str,order:i64,hidden:bool)->Value{
        json!({"info":{"chat_id":chat,"forum_topic_id":id,"name":name,"icon":{"color":0xabcdef,"custom_emoji_id":(12345+i64::from(id)).to_string()},"is_general":id==1,"is_closed":false,"is_hidden":hidden},"order":order.to_string(),"is_pinned":id==2,"last_message":{"content":{"text":{"text":"must not retain message body"}}},"draft_message":{"input_message_text":{"text":{"text":"must not retain draft body"}}}})
    }
    fn response(q:&Value,rows:Vec<Value>)->Value{json!({"@type":"forumTopics","@extra":q["@extra"],"topics":rows})}
    fn names(m:&Model,id:i64)->Vec<String>{let i=m.ids[&id];m.sidebar_topic_previews(i).into_iter().flatten().map(|r|r.name.to_owned()).collect()}
    #[test]fn actual_visible_only_order_metadata_and_privacy(){
        let mut m=fixture(30);let now=Instant::now();
        // Only actual visible group indices, not all 30 forums.
        m.sidebar_topic_interest([m.ids[&-3],m.ids[&-7]]);
        let first=m.plan_sidebar_topic_preview(now).unwrap();assert_eq!(first["@type"],"getForumTopics");assert_eq!(first["chat_id"],-3);assert_eq!(first["limit"],FETCH_LIMIT);
        assert!(m.plan_sidebar_topic_preview(now+Duration::from_secs(1)).is_none());
        let second=m.plan_sidebar_topic_preview(now+SPACING).unwrap();assert_eq!(second["chat_id"],-7);
        assert!(m.plan_sidebar_topic_preview(now+SPACING*2).is_none(),"at most two metadata reads in flight");
        let rows=vec![row(-3,3,"Новости",10,false),row(-3,1,"Скрытый общий",100,true),row(-3,2,"Вопросы",90,false),row(-3,4,"",70,false),row(-3,5,"личная\nтема",8,false),row(-3,6,"Мемы",6,false)];
        m.apply_sidebar_topic_preview(&response(&first,rows),now+SPACING+Duration::from_millis(1));
        assert_eq!(names(&m,-3),vec!["Вопросы","Новости","личная тема","Мемы"]);
        let f=m.sidebar_topic_previews(m.ids[&-3])[0].unwrap();assert_eq!(f.id,2);assert!(f.pinned);assert_eq!(f.color,Some(0xabcdef));assert_eq!(f.custom_emoji_id,12347);
        let retained=format!("{:?}",m.sidebar_topics.cache[&-3].rows);assert!(!retained.contains("must not retain"));
        assert!(names(&m,-9).is_empty());
        m.stream=true;assert!(names(&m,-3).is_empty());assert!(m.plan_sidebar_topic_preview(now+FRESHNESS).is_none());m.stream=false;
        m.handle(&json!({"@type":"updateChatHasProtectedContent","chat_id":-3,"has_protected_content":true}));assert!(names(&m,-3).is_empty());
        // No unrelated cache row gets restored by a delayed page after access revoked.
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":7,"is_forum":true,"status":{"@type":"chatMemberStatusLeft"}}}));
        m.apply_sidebar_topic_preview(&response(&second,vec![row(-7,1,"Не показывать",9,false)]),now+SPACING*2);
        assert!(names(&m,-7).is_empty());assert!(!m.sidebar_topics.cache.contains_key(&-7));
    }
    #[test]fn genuine_message_date_outweighs_old_pinned_order(){
        let mut m=fixture(2);let now=Instant::now();m.sidebar_topic_interest([m.ids[&-1]]);
        let q=m.plan_sidebar_topic_preview(now).unwrap();
        let mut old=row(-1,2,"Старый закреп",500,false);old["last_message"]["date"]=json!(100);
        let mut recent=row(-1,3,"Новое обсуждение",40,false);recent["last_message"]["date"]=json!(300);
        let mut mid=row(-1,4,"Середина",80,false);mid["last_message"]["date"]=json!(200);
        let unknown=row(-1,5,"Без даты",900,false);
        m.apply_sidebar_topic_preview(&response(&q,vec![unknown,old,recent,mid]),now);
        assert_eq!(names(&m,-1),vec!["Новое обсуждение","Середина","Старый закреп","Без даты"]);
        m.handle(&json!({"@type":"updateNewMessage","message":{"id":30,"chat_id":-1,"topic_id":{"@type":"messageTopicForum","forum_topic_id":2},"date":400,"content":{"@type":"messageText","text":{"text":"ignored"}}}}));
        assert_eq!(names(&m,-1)[0],"Старый закреп");
        let q=super::super::list(-2,None);let mut old=row(-2,2,"Pinned",900,false);old["last_message"]["date"]=json!(100);let mut fresh=row(-2,3,"Recent",2,false);fresh["last_message"]["date"]=json!(999);
        m.handle(&response(&q,vec![old,fresh]));assert_eq!(names(&m,-2),vec!["Recent","Pinned"]);
    }
    #[test]
    fn preview_topic_matches_the_dialog_not_the_first_cached_topic() {
        let mut m = fixture(1);
        let i = m.ids[&-1];
        m.handle(&json!({"@type":"updateChatLastMessage","chat_id":-1,
            "positions":[{"list":{"@type":"chatListMain"},"order":"9999"}],
            "last_message":{"@type":"message","id":772,"chat_id":-1,"date":4100,
            "topic_id":super::super::target(4),
            "content":{"@type":"messageText","text":{"text":"Готово"}}}}));
        m.handle(&json!({"@type":"chat","id":88,"title":"Коллега",
            "type":{"@type":"chatTypePrivate","user_id":88}}));
        m.sidebar_topic_interest([m.ids[&88], i, i]);
        assert_eq!(m.sidebar_topics.interests.borrow().as_slice(), &[-1]);
        let now = Instant::now();
        let q = m.plan_sidebar_topic_preview(now).unwrap();
        let mut unrelated = row(-1, 2, "Закреплённая", 100, false);
        unrelated["last_message"] = json!({"chat_id":-1,"id":888,"date":4200});
        let mut related = row(-1, 4, "Макеты", 80, false);
        related["last_message"] = json!({"chat_id":-1,"id":772,"date":4100});
        m.apply_sidebar_topic_preview(&response(&q, vec![unrelated, related]), now);
        assert_eq!(names(&m, -1)[0], "Закреплённая");
        let msg = &m.chats[i].recent.last().unwrap().data;
        assert_eq!(m.sidebar_message_topic(i, Some(msg)).unwrap().id, 4);
        assert_eq!(m.sidebar_message_topic(i, None).unwrap().id, 4);
        m.chats[i].real.as_mut().unwrap().date += 1;
        assert!(m.sidebar_message_topic(i, None).is_none());
        m.chats[i].real.as_mut().unwrap().date -= 1;
        m.handle(&json!({"@type":"updateForumTopicInfo","info":{"chat_id":-1,
            "forum_topic_id":4,"name":"Скрытая тема","is_hidden":true}}));
        assert!(m.sidebar_message_topic(i, None).is_none());
        assert_eq!(topic_last_message(-1, 4, &json!({"chat_id":-2,"id":772})), 0);
        assert_eq!(topic_last_message(-1, 4, &json!({"chat_id":-1,"id":772,"topic_id":super::super::target(2)})), 0);
    }
    #[test]fn stale_metadata_cross_chat_and_membership_guard(){
        let mut m=fixture(2);let now=Instant::now();m.sidebar_topic_interest([m.ids[&-1]]);
        let q=m.plan_sidebar_topic_preview(now).unwrap();
        m.handle(&json!({"@type":"updateForumTopicInfo","info":{"chat_id":-1,"forum_topic_id":1,"name":"Скрытая","is_hidden":true,"is_general":true}}));
        m.apply_sidebar_topic_preview(&response(&q,vec![row(-1,1,"Старое название",5,false)]),now+Duration::from_millis(1));
        assert!(names(&m,-1).is_empty(),"a response preceding hide/rename cannot resurrect old visible metadata");
        let q=m.plan_sidebar_topic_preview(now+SPACING).unwrap();
        m.apply_sidebar_topic_preview(&response(&q,vec![row(-2,1,"Чужая тема",5,false)]),now+SPACING);
        assert!(names(&m,-1).is_empty());
        // Current exact results update instantly on legitimate TDLib info events.
        let q=m.plan_sidebar_topic_preview(now+SPACING+RETRY).unwrap();
        m.apply_sidebar_topic_preview(&response(&q,vec![row(-1,2,"Вопросы",6,false)]),now+SPACING+RETRY);
        let stamp=m.sidebar_topic_stamp(-1);
        m.handle(&json!({"@type":"updateForumTopicInfo","info":{"chat_id":-1,"forum_topic_id":2,"name":"Обновлено","is_hidden":false,"icon":{"color":0x123456,"custom_emoji_id":"456"}}}));
        assert_eq!(names(&m,-1),vec!["Обновлено"]);assert_ne!(m.sidebar_topic_stamp(-1),stamp);
        let q=m.plan_sidebar_topic_preview(now+SPACING+RETRY+DIRTY_INTERVAL).unwrap();
        m.apply_sidebar_topic_preview(&json!({"@type":"error","code":403,"@extra":q["@extra"]}),now+SPACING+RETRY+DIRTY_INTERVAL);
        assert!(names(&m,-1).is_empty());assert!(m.plan_sidebar_topic_preview(now+FRESHNESS*2).is_none(),"do not hammer denied chat");
    }
    #[test]fn reuse_opened_topics_and_bound_preview_cache(){
        let mut m=fixture(MAX_CACHE+8);let now=Instant::now();
        // Reuse the authoritative opened topic page, without a second request.
        let q=super::super::list(-1,None);m.handle(&response(&q,vec![row(-1,2,"Уже открыто",8,false)]));
        m.sidebar_topic_interest([m.ids[&-1]]);
        assert_eq!(names(&m,-1),vec!["Уже открыто"]);assert!(m.plan_sidebar_topic_preview(now).is_none());
        for id in 2..=(MAX_CACHE+8)as i64{
            let at=now+SPACING*(id as u32+1);
            m.sidebar_topic_interest([m.ids[&-id]]);
            let q=m.plan_sidebar_topic_preview(at).unwrap();
            assert_eq!(q["chat_id"],-id);
            m.apply_sidebar_topic_preview(&response(&q,vec![row(-id,2,"Форумная тема",8,false)]),at);
            assert!(m.sidebar_topics.cache.len()<=MAX_CACHE);
        }
        assert!(names(&m,-2).is_empty(),"least-recent nonvisible lightweight faces are evicted");
        assert_eq!(names(&m,-1),vec!["Уже открыто"],"real navigation topics are not evicted by the lightweight cache");
        assert_eq!(names(&m,-((MAX_CACHE+8)as i64)),vec!["Форумная тема"]);
    }
    #[test]
    #[ignore="native hidden HWND and memory TDLib session; no personal account or foreground"]
    fn native_sidebar_preview_route(){
        use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow,IsWindowVisible};
        unsafe{
            let a=crate::create().expect("native hidden main window");assert_eq!(IsWindowVisible(a.hwnd),0);
            a.preferences.set(crate::profiles::Settings{close_to_tray:false,minimize_to_tray:false,build_quiet:false,..a.preferences.get()});
            let (session,commands,events)=crate::network::memory_session();a.session.replace(Some(session));
            let mut m=fixture(100);m.active=m.ids[&-1];a.model.replace(m);
            // Production sidebar paint publishes its actual visible interests.
            crate::offscreen(&a,|_,_,_|{});
            a.sidebar_topic_tick(false);
            let q=commands.try_iter().find(|q|q["@extra"]["op"]=="sidebar_topics").expect("visible forum metadata request");
            let chat=number(&q["chat_id"]);assert_eq!(chat,-1);
            let v=response(&q,vec![row(chat,2,"Реальная тема",10,false),row(chat,1,"Скрытая",90,true)]);
            events.send(v).unwrap();a.drain();
            assert_eq!(names(&a.model.borrow(),chat),vec!["Реальная тема"]);
            assert!(names(&a.model.borrow(),-100).is_empty());
            crate::offscreen(&a,|_,_,_|{});
            events.send(json!({"@type":"updateForumTopicInfo","info":{"chat_id":chat,"forum_topic_id":2,"name":"Новое имя","is_hidden":false,"icon":{"color":0x123456,"custom_emoji_id":"0"}}})).unwrap();
            a.drain();assert_eq!(names(&a.model.borrow(),chat),vec!["Новое имя"]);
            assert_eq!(IsWindowVisible(a.hwnd),0);assert_ne!(DestroyWindow(a.hwnd),0);
        }
    }
}
