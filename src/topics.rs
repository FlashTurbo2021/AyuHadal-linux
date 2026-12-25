//! TDLib forum topics. Message IDs and forum topic IDs are different namespaces.
use crate::{dialogs::Message, live::number, model::Model};
use serde_json::{json, Value};
#[path="sidebar_topics.rs"]mod sidebar;
pub use sidebar::SidebarTopic;
pub(crate) use sidebar::SidebarTopics;
pub(crate) const SIDEBAR_TOPIC_LIMIT:usize=sidebar::LIMIT;

#[derive(Default)]
pub struct Topic {
    pub id: i32,
    pub name: String,
    folded_name:String,
    pub unread: u32,
    pub events:crate::unread::Counts,
    pub closed: bool,
    pub pinned: bool,
    order: i64,
    epoch:u64,
    pub(crate) last: i64,
    pub(crate) read: i64,
    pub outbox: i64,
    sidebar_icon:sidebar::Icon,
    sidebar_named:bool,
    sidebar_hidden:bool,
    sidebar_date:i64,
}

#[derive(Default)]
pub struct Forum {
    pub active: i32,
    pub scope: Option<crate::group_data::Scope>,
    pub topics: Vec<Topic>,
    pub next: Option<(i64, i64, i32)>,
    pub loading: bool,
    pub refresh_due:bool,
    pub refresh_last:Option<std::time::Instant>,
    pub refresh_remaining:usize,
    epoch:u64,
    sidebar_full_at:Option<std::time::Instant>,
    sidebar_meta_at:Option<std::time::Instant>,
    sidebar_recent:[Option<usize>;sidebar::LIMIT],
}

fn id(v: &Value) -> i32 {
    number(&v["forum_topic_id"]).try_into().unwrap_or_default()
}

pub fn target(id: i32) -> Value {
    if id <= 0 {
        return Value::Null;
    }
    json!({"@type":"messageTopicForum","forum_topic_id":id})
}

pub fn list(chat: i64, offset: Option<(i64, i64, i32)>) -> Value {
    let (date, msg, topic) = offset.unwrap_or_default();
    json!({"@type":"getForumTopics","chat_id":chat,"query":"","icon_custom_emoji_id":"0",
           "exclude_open":false,"exclude_closed":false,"offset_date":date,
           "offset_message_id":msg,"offset_forum_topic_id":topic,"limit":50,
           "@extra":{"op":"topics","chat":chat,"offset":[date,msg,topic]}})
}

pub fn history(chat: i64, topic: i32, from: i64) -> Value {
    if topic == 0 {
        return crate::network::history(chat, from);
    }
    json!({"@type":"getForumTopicHistory","chat_id":chat,"forum_topic_id":topic,
           "from_message_id":from,"offset":0,"limit":45,
           "@extra":{"op":"history","chat":chat,"topic":topic,"from":from}})
}

impl Topic{pub(crate) fn matches_folded(&self,query:&str)->bool{query.is_empty()||self.folded_name.contains(query)}}

impl Forum {
    fn sidebar_rank(&self,i:usize)->Option<(bool,i64,i64,std::cmp::Reverse<i32>)>{let t=self.topics.get(i)?;(!t.sidebar_hidden&&t.sidebar_named&&t.order>0).then(||sidebar::rank(t.sidebar_date,t.order,t.id))}
    fn offer_sidebar_index(&mut self,index:usize){
        let Some(rank)=self.sidebar_rank(index)else{return};
        if let Some(i)=self.sidebar_recent.iter().position(|v|*v==Some(index)){for k in i..sidebar::LIMIT-1{self.sidebar_recent[k]=self.sidebar_recent[k+1];}self.sidebar_recent[sidebar::LIMIT-1]=None;}
        let place=self.sidebar_recent.iter().position(|old|old.and_then(|i|self.sidebar_rank(i)).is_none_or(|old|rank>old));
        if let Some(i)=place{for k in (i+1..sidebar::LIMIT).rev(){self.sidebar_recent[k]=self.sidebar_recent[k-1];}self.sidebar_recent[i]=Some(index);}
    }
    fn rebuild_sidebar_order(&mut self){self.sidebar_recent=[None;sidebar::LIMIT];for i in 0..self.topics.len(){self.offer_sidebar_index(i);}}
    fn sidebar_message_date(&mut self,msg:&Value){
        if msg["topic_id"]["@type"]!="messageTopicForum"||number(&msg["id"])<=0||!msg["sending_state"].is_null(){return}
        let date=number(&msg["date"]);if date<=0{return}
        if let Some(i)=self.topics.iter().position(|t|t.id==id(&msg["topic_id"])){if date>self.topics[i].sidebar_date{self.topics[i].sidebar_date=date;self.offer_sidebar_index(i);}}
    }
    pub fn accept(&self, msg: &Message) -> bool {
        if let Some(scope)=&self.scope {return scope.matches(&msg.topic,msg.id);}
        self.active == 0
            || (msg.topic["@type"] == "messageTopicForum" && id(&msg.topic) == self.active)
    }
    pub fn history(&self,chat:i64,from:i64)->Value {
        self.scope.as_ref().map_or_else(||history(chat,self.active,from),|scope|scope.history(self.active,from))
    }
    pub fn target(&self)->Value {self.scope.as_ref().map_or_else(||target(self.active),|scope|scope.target())}
    pub fn title(&self) -> Option<&str> {
        if let Some(scope)=&self.scope{return Some(&scope.title)}
        self.topics
            .iter()
            .find(|t| t.id == self.active)
            .map(|t| t.name.as_str())
    }
    fn merge(&mut self, chat: i64, info: &Value, full: Option<&Value>) {
        let topic_id = id(info);
        if topic_id <= 0 || number(&info["chat_id"]) != chat {
            return;
        }
        let idx = self.topics.iter().position(|t| t.id == topic_id);
        if info["is_hidden"] == true && self.active != topic_id {
            if let Some(i) = idx {
                self.topics.remove(i);
            }
            return;
        }
        let topic = if let Some(i) = idx {
            &mut self.topics[i]
        } else {
            self.topics.push(Topic {
                id: topic_id,
                ..Default::default()
            });
            self.topics.last_mut().unwrap()
        };
        let name=sidebar::real_name(info);topic.sidebar_named=name.is_some();topic.sidebar_hidden=info["is_hidden"]!=false;topic.sidebar_icon=sidebar::Icon::parse(info);
        let name=name.unwrap_or_else(||if info["is_general"]==true{"Общий".into()}else{format!("Тема {topic_id}")});
        if topic.name!=name{topic.folded_name=name.to_lowercase();topic.name=name;}
        topic.closed = info["is_closed"] == true;
        if let Some(row) = full {
            topic.events=crate::unread::Counts::from(row);
            topic.pinned = row["is_pinned"] == true;
            topic.order = number(&row["order"]);topic.epoch=self.epoch;
            topic.last = number(&row["last_message"]["id"]);topic.sidebar_date=number(&row["last_message"]["date"]).max(0);
            topic.outbox = topic
                .outbox
                .max(number(&row["last_read_outbox_message_id"]));
            topic.read = number(&row["last_read_inbox_message_id"]);
            topic.unread = number(&row["unread_count"]).clamp(0, u32::MAX as i64) as u32;
        }
    }
    fn page(&mut self, chat: i64, v: &Value) {
        self.loading = false;
        if v["@type"] != "forumTopics" || !v["topics"].is_array() {
            return;
        }
        let offset = &v["@extra"]["offset"];
        let previous = (
            number(&offset[0]),
            number(&offset[1]),
            number(&offset[2]) as i32,
        );
        if previous == (0, 0, 0) {
            self.sidebar_full_at=self.sidebar_meta_at.is_none_or(|at|self.refresh_last.is_none_or(|sent|sent>=at)).then(std::time::Instant::now);
            self.epoch=self.epoch.wrapping_add(1);
            if v["@extra"]["refresh"]==true {self.refresh_remaining=self.topics.len();}else{self.refresh_remaining=0;self.topics.retain(|t| t.id == self.active);}
        } else if self.next != Some(previous) {
            return;
        }
        let items = v["topics"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for row in items {
            self.merge(chat, &row["info"], Some(row));
        }
        self.topics.sort_by_key(|t| std::cmp::Reverse(t.order));
        let next = (
            number(&v["next_offset_date"]),
            number(&v["next_offset_message_id"]),
            number(&v["next_offset_forum_topic_id"]) as i32,
        );
        self.next = (!items.is_empty() && next != (0, 0, 0) && next != previous).then_some(next);
        if self.refresh_remaining>0{self.refresh_remaining=self.refresh_remaining.saturating_sub(items.len());if self.refresh_remaining==0||self.next.is_none(){self.refresh_remaining=0;self.topics.retain(|t|t.id==self.active||t.epoch==self.epoch);}}
        self.rebuild_sidebar_order();
    }
}

impl Model {
    pub fn is_forum(&self, index: usize) -> bool {
        self.chats.get(index).is_some_and(|c| {
            c.supergroup != 0
                && (self.forums.contains(&c.supergroup)
                    || !c.forum.topics.is_empty()
                    || c.forum.active > 0)
        })
    }
    fn forum_mut(&mut self, chat: i64) -> Option<&mut Forum> {
        let idx = *self.ids.get(&chat)?;
        Some(&mut self.chats.get_mut(idx)?.forum)
    }
    pub fn topic_update(&mut self, v: &Value) -> bool {
        let ex = &v["@extra"];
        let chat = number(&ex["chat"]);
        if ex["op"]=="sidebar_topics"{self.apply_sidebar_topic_preview(v,std::time::Instant::now());return true}
        self.sidebar_topics.event(v,std::time::Instant::now());
        if ex["op"] == "topics" {
            let first=v["@type"]=="forumTopics"&&v["topics"].is_array()&&number(&ex["offset"][0])==0&&number(&ex["offset"][1])==0&&number(&ex["offset"][2])==0;
            let valid_full=if let Some(f)=self.forum_mut(chat){f.page(chat,v);first&&f.sidebar_full_at.is_some()}else{false};
            if valid_full{self.sidebar_topics.full_received(chat);}
            return true;
        }
        if ex["op"] == "history" {
            let topic = number(&ex["topic"]);
            if self
                .forum_mut(chat)
                .is_none_or(|f| i64::from(f.active) != topic)
            {
                return true;
            }
            if topic != 0 && v["@type"] == "messages" {
                let scoped_target=self.forum_mut(chat).map(|f|f.target()).unwrap_or_default();
                // A history result is scoped to the requested topic. Some service
                // messages have no topic_id. Explicit other topics stay excluded.
                if let Some(rows) = v["messages"].as_array() {
                    for row in rows {
                        if let Some(mut item) =
                            crate::dialogs::message(row).filter(|m| m.chat_id == chat)
                        {
                            if item.topic.is_null() {
                                item.topic = scoped_target.clone();
                            }
                            self.ingest(item, false);
                        }
                    }
                }
                return true;
            }
        }
        match v["@type"].as_str().unwrap_or_default() {
            "updateSupergroup" => {
                let g = &v["supergroup"];
                let group = number(&g["id"]);
                if group != 0 && g["is_forum"] == true {
                    self.forums.insert(group);
                } else if group != 0 && g["is_forum"] == false && self.forums.remove(&group) {
                    for c in self.chats.iter_mut().filter(|c| c.supergroup == group) {
                        if c.forum.scope.is_none(){c.forum = Forum::default();}else{c.forum.topics.clear();}
                    }
                }
                false // live.rs also updates permissions
            }
            "updateNewChat" | "chat" => {
                let c = if v["@type"] == "chat" { v } else { &v["chat"] };
                let group = number(&c["type"]["supergroup_id"]);
                if group != 0 && c["view_as_topics"] == true {
                    self.forums.insert(group);
                }
                false
            }
            "updateChatViewAsTopics" => {
                if v["view_as_topics"] == true {
                    if let Some(&i) = self.ids.get(&number(&v["chat_id"])) {
                        let group = self.chats[i].supergroup;
                        if group != 0 {
                            self.forums.insert(group);
                        }
                    }
                }
                true
            }
            "updateForumTopicInfo" | "forumTopic" => {
                let info = &v["info"];
                let chat = number(&info["chat_id"]);
                if let Some(f) = self.forum_mut(chat) {
                    f.refresh_due=true;if v["@type"]=="updateForumTopicInfo"{f.sidebar_meta_at=Some(std::time::Instant::now());}
                    f.merge(chat, info, (v["@type"] == "forumTopic").then_some(v));f.rebuild_sidebar_order();
                }
                true
            }
            "updateForumTopic" => {
                let chat = number(&v["chat_id"]);
                if let Some(t) = self
                    .forum_mut(chat)
                    .and_then(|f| {f.refresh_due=true;f.topics.iter_mut().find(|t| t.id == id(v))})
                {
                    t.events=crate::unread::Counts::from(v);
                    t.pinned = v["is_pinned"] == true;
                    t.outbox = t.outbox.max(number(&v["last_read_outbox_message_id"]));
                    t.read = t.read.max(number(&v["last_read_inbox_message_id"]));
                    if t.last > 0 && t.read >= t.last {
                        t.unread = 0;
                    }
                }
                true
            }
            "updateNewMessage" => {
                let msg = &v["message"];
                let topic = &msg["topic_id"];
                if topic["@type"] == "messageTopicForum" {
                    if let Some(f) = self.forum_mut(number(&msg["chat_id"])) {
                        f.refresh_due=true;f.sidebar_message_date(msg);
                        if let Some(t) = f.topics.iter_mut().find(|t| t.id == id(topic)) {
                            let message = number(&msg["id"]);
                            if message > t.last && msg["sending_state"].is_null() {
                                t.last = message;
                                if msg["is_outgoing"] != true && message > t.read {
                                    t.unread = t.unread.saturating_add(1);
                                }
                            }
                        }
                    }
                }
                false
            }
            "updateChatLastMessage"|"updateMessageSendSucceeded"=>{
                let msg=if v["@type"]=="updateChatLastMessage"{&v["last_message"]}else{&v["message"]};
                if let Some(f)=self.forum_mut(number(&msg["chat_id"])){f.sidebar_message_date(msg);f.refresh_due=true;}
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn forum() -> Model {
        let mut m = Model::login("Тест", false, 0);
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":8,"is_forum":true}}));
        m.handle(&json!({"@type":"chat","id":-5,"type":{"@type":"chatTypeSupergroup","supergroup_id":8}}));
        assert!(m.is_forum(0));
        m
    }
    #[test]
    fn topic_pages_sort_merge_and_update() {
        let mut m = forum();
        let topic = |id, name: &str, order: &str| json!({"info":{"chat_id":-5,"forum_topic_id":id,"name":name},"order":order,"unread_count":4,"last_message":{"id":99}});
        m.handle(&json!({"@type":"forumTopics","@extra":list(-5,None)["@extra"],"topics":[topic(1,"А","4"),topic(2,"Б","15")],"next_offset_date":123,"next_offset_message_id":456,"next_offset_forum_topic_id":1}));
        let next = m.chats[0].forum.next;
        assert_eq!(next, Some((123, 456, 1)));
        assert_eq!(m.chats[0].forum.topics[0].id, 2);
        m.handle(&json!({"@type":"forumTopics","@extra":list(-5,next)["@extra"],"topics":[topic(1,"А","4"),topic(3,"В","1")]}));
        assert_eq!(m.chats[0].forum.topics.len(), 3);
        assert!(m.chats[0].forum.next.is_none());
        m.chats[0].forum.active = 2;
        m.handle(&json!({"@type":"updateForumTopicInfo","info":{"chat_id":-5,"forum_topic_id":2,"name":"Обновлено","is_closed":true}}));
        assert_eq!(m.chats[0].forum.title(), Some("Обновлено"));
        assert!(m.chats[0].forum.topics[0].closed);
        m.handle(&json!({"@type":"updateForumTopic","chat_id":-5,"forum_topic_id":2,"last_read_inbox_message_id":100}));
        assert_eq!(m.chats[0].forum.topics[0].unread, 0);
    }
    #[test]
    fn scoped_history_discards_stale_results_and_other_topics() {
        let mut m = forum();
        m.chats[0].forum.active = 7;
        let msg = |id, topic| json!({"id":id,"chat_id":-5,"topic_id":target(topic),"content":{"@type":"messageText","text":{"text":"Привет"}}});
        for t in [0, 5] {
            m.handle(&json!({"@type":"messages","@extra":history(-5,t,0)["@extra"],"messages":[msg(1,7)]}));
        }
        assert!(m.chats[0].recent.is_empty());
        m.handle(&json!({"@type":"messages","@extra":history(-5,7,0)["@extra"],"messages":[msg(2,7),msg(3,8),msg(4,0)]}));
        m.handle(&json!({"@type":"updateNewMessage","message":msg(5,8)}));
        assert_eq!(
            m.chats[0]
                .recent
                .iter()
                .map(|l| l.data.id)
                .collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(history(-5, 7, 16)["from_message_id"], 16);
        assert_eq!(history(-5, 0, 0)["@type"], "getChatHistory");
    }
}
