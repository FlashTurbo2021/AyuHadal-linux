use crate::demo::CHATS;
#[path = "peer_status.rs"]
pub(crate) mod peer_status;
use crate::dialogs::{Dialog, Message, SendRights};
use std::collections::HashMap;

pub const MAX_LOCAL: usize = 100;
pub const TOP: i32 = 120;
pub fn chat_row_height()->i32{crate::visual_system::chat_row_height()}
pub const HEAD: i32 = 56;
pub const BOTTOM: i32 = crate::composer_geometry::HEIGHT;

pub const NONE: usize = usize::MAX;
#[derive(Clone)]
pub struct Line {
    pub data: Message,
    pub time: String,
    pub body: String,
}
#[derive(Default)]
pub struct Chat {
    pub send_as: serde_json::Value,
    pub can_delete_self:bool,
    pub reply_keyboard_id:i64,
    pub reply_keyboard_sender:i64,
    pub reply_keyboard:serde_json::Value,
    pub newer: bool,
    pub paging: bool,
    pub position: Option<(i64, i32)>,
    pub visible: std::cell::Cell<Option<(i64, i32)>>,
    pub anchor: std::cell::Cell<Option<(i64, i32)>>,
    pub positions: crate::folders::Positions,
    pub forum: crate::topics::Forum,
    pub topic_drafts: HashMap<i32, crate::navigation::Draft>,
    pub name: String,
    pub letters: String,
    pub real: Option<Dialog>,
    pub recent: Vec<Line>,
    pub private: bool,
    pub peer_user: i64,
    pub verified: bool,
    pub supergroup: i64,
    pub basic_group: i64,
    pub permissions: SendRights,
    pub bot_dialog: bool,
    pub blocked: bool,
    pub last_seen: i64,
    pub server_last_message:i64,
    pub sponsored: Option<(i64, String)>,
    pub loading: bool,
    pub has_more: bool,
    pub tag: String,
    pub draft: String,
    pub photo: Option<crate::media::File>,
    pub accent: Option<u64>,
    pub outbox: i64,
    pub retry: Option<serde_json::Value>,
    pub page_token: u64,
    pub marked: bool,
    pub read_pending: Option<(i64, i32)>,
    pub read_error: bool,
    pub read_retry_at: Option<std::time::Instant>,
    pub read_failures: u8,
    pub boundary: i64,
    pub divider: Option<i64>,
    pub highlight: i64,
    pub unread: u32,
    pub events: crate::unread::Counts,
}


impl Chat {
    /// A closed conversation carries only the same three recent preview rows
    /// as before. Return the large page allocation to the allocator instead
    /// of retaining every historical capacity for the lifetime of the account.
    pub(crate) fn retain_recent_preview(&mut self){
        let count=self.recent.len().saturating_sub(3);
        self.recent.drain(..count);
        if self.recent.capacity()>6{self.recent.shrink_to_fit();}
    }
    pub(crate) fn insert_inactive_preview(&mut self,mut pos:usize,item:Line){
        if self.recent.len()>=3{
            self.has_more=true;
            // Same result as inserting and discarding the oldest prefix.
            let drop=self.recent.len()+1-3;
            if pos<drop{self.recent.drain(..drop-1);if self.recent.capacity()>6{self.recent.shrink_to_fit();}return}
            self.recent.drain(..drop);pos-=drop;
        }
        if self.recent.len()==self.recent.capacity(){self.recent.reserve_exact(1);}
        self.recent.insert(pos,item);
        if self.recent.capacity()>6{self.recent.shrink_to_fit();}
    }
}

#[derive(Default)]
struct ChatFilterCache {
    names: HashMap<usize, (String,String)>,
    result: Option<(String, bool, bool, std::sync::Arc<Vec<usize>>)>,
    unread_count:Option<(bool,usize)>,revision:u64,
    #[cfg(test)] builds: usize,
    #[cfg(test)] folds: usize,
}
// An owned snapshot permits recursive rendering/accessibility queries without
// a RefCell borrow. Count, nth and skip are constant-time, not full scans.
pub struct FilteredChats { indices:std::sync::Arc<Vec<usize>>, at:usize }
impl Iterator for FilteredChats{
    type Item=usize;
    fn next(&mut self)->Option<usize>{self.nth(0)}
    fn nth(&mut self,n:usize)->Option<usize>{
        self.at=self.at.saturating_add(n).min(self.indices.len());
        let next=self.indices.get(self.at).copied();
        if next.is_some(){self.at+=1}
        next
    }
    fn count(self)->usize{self.indices.len()-self.at}
    fn size_hint(&self)->(usize,Option<usize>){let n=self.indices.len()-self.at;(n,Some(n))}
}
impl ExactSizeIterator for FilteredChats{}
pub struct Model {
    filter_cache:std::cell::RefCell<ChatFilterCache>,
    pub history_version:u64,
    pub attachment_bots:Vec<serde_json::Value>,
    pub group_state: crate::group_ui::GroupState,
    pub text_limits:crate::text_data::Limits,
    pub stream: bool,
    pub find: crate::find::Search,
    pub folders: crate::folders::Folders,
    pub forums: std::collections::HashSet<i64>,
    pub(crate) sidebar_topics:crate::topics::SidebarTopics,
    pub demo: bool,
    pub profile: String,
    pub status: String,
    pub ready: bool,
    pub connected: bool,
    pub bot: bool,
    pub me: i64,
    pub ids: HashMap<i64, usize>,
    pub users: HashMap<i64, String>,
    pub bot_users: std::collections::HashSet<i64>,
    pub premium_users: std::collections::HashSet<i64>,
    // Peer metadata often arrives before updateNewChat. TDLib identifies
    // users and supergroups in separate namespaces.
    pub(crate) verified_peers: std::collections::HashSet<(bool, i64)>,
    pub(crate) verified_revision: u64,
    pub(crate) peer_statuses: peer_status::Statuses,
    pub user_photos: HashMap<i64, crate::media::File>,
    pub user_accents: HashMap<i64, u64>,
    // Keep basic group and supergroup identifiers in separate namespaces.
    pub managers: std::collections::HashSet<i64>,
    pub groups: HashMap<(bool, i64), SendRights>,
    pub chats: Vec<Chat>,
    pub order: Vec<usize>,
    pub active: usize,
    pub only_unread: bool,
    pub query: String,
    pub first: usize,
    pub wallpaper: u8,
}

impl Model {
    pub fn new() -> Self {
        Self {
            filter_cache:Default::default(),
            history_version:0,
            attachment_bots:Vec::new(),
            group_state: Default::default(),
            text_limits:Default::default(),
            folders: Default::default(),
            forums: Default::default(),
            sidebar_topics:Default::default(),
            demo: true,
            profile: "Деморежим".into(),
            status: String::new(),
            ready: false,
            connected: false,
            bot: false,
            me: 0,
            ids: HashMap::new(),
            users: HashMap::new(),
            bot_users: Default::default(),
            premium_users: Default::default(),
            verified_peers: Default::default(),
            verified_revision: 0,
            peer_statuses: peer_status::Statuses::default(),
            user_photos: HashMap::new(),
            user_accents: HashMap::new(),
            managers: Default::default(),
            groups: HashMap::new(),
            chats: CHATS
                .iter()
                .map(|sample| Chat {
                    unread: sample.unread,
                    recent: sample
                        .lines
                        .iter()
                        .enumerate()
                        .map(|(i, &(time, out, text))| Line {
                            data: Message {
                                id: i as i64 + 1,
                                out,
                                plain: true,
                                text: text.into(),
                                ..Default::default()
                            },
                            time: time.into(),
                            body: text.into(),
                        })
                        .collect(),
                    name: sample.name.into(),
                    letters: sample.initials.into(),
                    ..Default::default()
                })
                .collect(),
            order: (0..CHATS.len()).collect(),
            active: 0,
            only_unread: false,
            first: 0,
            wallpaper: 1,
            query: String::new(),
            stream: false,
            find: Default::default(),
        }
    }

    pub fn login(profile: &str, bot: bool, wallpaper: u8) -> Self {
        let mut m = Self::new();
        m.demo = false;
        m.profile = profile.into();
        m.bot = bot;
        m.wallpaper = wallpaper;
        m.status = "Соединяюсь с Telegram…".into();
        m.active = NONE;
        m.order.clear();
        m.chats.clear();
        m
    }
    pub fn selected(&self) -> Option<&Chat> {
        self.chats.get(self.active)
    }
    pub(crate) fn verified_chat(&self, id: i64) -> bool {
        !self.stream && self.author_chat(id).is_some_and(|c| c.verified)
    }

    fn author_id(msg: &Message) -> i64 {
        if msg.sender_is_chat||msg.sender_is_user {msg.sender}
        else if msg.channel != 0 {msg.channel}
        else {msg.sender}
    }
    fn author_chat(&self, id: i64) -> Option<&Chat> {
        self.chats.get(*self.ids.get(&id)?)
    }
    pub fn author_is_chat(msg:&Message)->bool{msg.sender_is_chat||!msg.sender_is_user&&(msg.channel!=0||msg.channel_post)}
    pub fn author_is_channel(&self,msg:&Message)->bool {
        msg.channel_post || Self::author_is_chat(msg)&&self.author_chat(Self::author_id(msg)).is_some_and(|c|c.real.as_ref().is_some_and(|d|d.kind=="channel"))
    }
    pub fn author(&self, msg: &Message) -> String {
        let id = Self::author_id(msg);
        if Self::author_is_chat(msg){
            // Chat identity is distinct from user, including outgoing messages
            // sent as the group itself or another chat. Never guess its owner.
            if let Some(chat)=self.author_chat(id){return chat.name.clone()}
            return if self.author_is_channel(msg){"Канал".into()}else{"От имени чата".into()}
        }
        if msg.out{return "Вы".into();}
        if let Some(name)=self.users.get(&id){return name.clone()}
        if let Some(chat)=self.author_chat(id).filter(|c|c.peer_user==id&&id>0){return chat.name.clone()}
        if id==0&&!msg.signature.is_empty(){return msg.signature.clone();}
        if let Some(chat)=self.author_chat(msg.chat_id).filter(|c|c.real.as_ref().is_some_and(|d|d.kind!="group"&&d.kind!="channel")){return chat.name.clone()}
        if self.demo{if let Some(c)=self.selected(){return c.name.clone()}}
        "Участник".into()
    }
    pub fn author_photo(&self, msg: &Message) -> Option<&crate::media::File> {
        let id = Self::author_id(msg);
        if Self::author_is_chat(msg){return self.author_chat(id)?.photo.as_ref()}
        self.user_photos.get(&id).or_else(||self.author_chat(id).filter(|c|c.peer_user==id&&id>0)?.photo.as_ref())
    }
    pub fn author_color(&self, msg: &Message) -> u32 {
        const PALETTE: [u32; 7] = [0xff8989,0xffaf65,0xc0a1ff,0x71dca6,0x64dbe0,0x79baff,0xff86bf];
        let id=Self::author_id(msg);
        let accent=if Self::author_is_chat(msg){self.author_chat(id).and_then(|c|c.accent)}else{self.user_accents.get(&id).copied().or_else(||self.author_chat(id).filter(|c|c.peer_user==id&&id>0)?.accent)}.unwrap_or_else(||id.unsigned_abs());
        PALETTE[accent as usize%PALETTE.len()]
    }
    pub fn current_id(&self) -> Option<i64> {
        self.selected()?.real.as_ref().map(|d| d.id)
    }
    pub fn can_write(&self) -> bool {
        let rights = self.rights(self.active);
        self.demo || rights.text || rights.photos || rights.documents || rights.stickers || rights.videos || rights.audio || rights.voice || rights.video_note || rights.polls
    }
    pub fn may_send(&self, i: usize) -> bool {
        self.rights(i).text
    }
    pub fn can_poll(&self)->bool { self.demo || self.rights(self.active).polls }
    pub fn can_sticker(&self) -> bool {
        self.demo || self.rights(self.active).stickers
    }
    pub fn can_attach(&self, photo: bool) -> bool {
        let r = self.rights(self.active);
        self.demo || if photo { r.photos } else { r.documents }
    }
    pub fn can_media(&self,kind:crate::media_input::Kind)->bool{
        use crate::media_input::Kind;
        let r=self.rights(self.active);
        self.demo||match kind {Kind::Photo=>r.photos,Kind::Document=>r.documents,Kind::Video=>r.videos,Kind::Animation=>r.stickers,Kind::Audio=>r.audio,Kind::Voice=>r.voice,Kind::VideoNote=>r.video_note}
    }
    pub fn closed(&self, c: &Chat) -> bool {
        c.forum.active != 0
            && !self.managers.contains(&c.supergroup)
            && c.forum
                .topics
                .iter()
                .any(|t| t.id == c.forum.active && t.closed)
    }
    pub fn reason(&self) -> &'static str {
        match self.selected() {
            Some(c) if c.blocked => "Чат заблокирован",
            Some(c) if self.closed(c) => "Тема закрыта",
            Some(_) if self.current_id().and_then(|id|self.discussion_guest(id)).is_some_and(|g|g.join_required) => "Для ответа нужно вступить в группу",
            _ if !self.ready => "Нет активного сеанса",
            _ => "Нет права отправлять сообщения",
        }
    }
    fn rights(&self, i: usize) -> SendRights {
        if self.chats.get(i).is_some_and(|c| self.closed(c)) {
            return SendRights::default();
        }
        if i==self.active && self.group_state.guest.is_some() {
            if let Some(guest)=self.current_id().and_then(|id|self.discussion_guest(id)) {
                return if guest.loaded&&!guest.join_required {self.chats[i].permissions} else {SendRights::default()};
            }
        }
        self.chat_rights(i)
    }
    pub fn chat_rights(&self, i: usize) -> SendRights {
        let Some(c) = self.chats.get(i).filter(|c| self.ready && !c.blocked) else {
            return SendRights::default();
        };
        let Some(d) = c.real.as_ref() else {
            return SendRights::default();
        };
        match d.kind.as_str() {
            "saved" | "private" => SendRights::all(true),
            "group" | "channel" => {
                let key = if c.supergroup != 0 {
                    (true, c.supergroup)
                } else {
                    (false, c.basic_group)
                };
                self.groups.get(&key).copied().unwrap_or_else(|| {
                    if d.kind == "channel" {
                        SendRights::default()
                    } else {
                        SendRights {
                            text: d.can_send,
                            ..c.permissions
                        }
                    }
                })
            }
            _ => SendRights::default(),
        }
    }
    pub(crate) fn invalidate_chat_filter(&self){let mut c=self.filter_cache.borrow_mut();c.result=None;c.unread_count=None;c.revision=c.revision.wrapping_add(1);}
    pub(crate) fn invalidate_unread_projection(&self){let mut c=self.filter_cache.borrow_mut();c.unread_count=None;if self.only_unread{c.result=None;c.revision=c.revision.wrapping_add(1);}}
    pub(crate) fn filter_revision(&self)->u64{self.filter_cache.borrow().revision}
    pub fn unread_count(&self)->usize{
        let mut c=self.filter_cache.borrow_mut();if let Some((stream,n))=c.unread_count{if stream==self.stream{return n}}
        let n=self.order.iter().filter(|&&i|self.chats.get(i).is_some_and(|c|c.unread>0||c.marked||!self.stream&&c.events.any())).count();c.unread_count=Some((self.stream,n));n
    }
    pub fn filtered(&self) -> FilteredChats {
        let mut cache=self.filter_cache.borrow_mut();
        if let Some((q,unread,stream,result))=&cache.result{
            if q==&self.query && *unread==self.only_unread && *stream==self.stream{
                return FilteredChats{indices:result.clone(),at:0}
            }
        }
        let mut indices=Vec::with_capacity(self.order.len());
        // Keep only per-chat normalized names for this Model/profile. Check
        // the original name on a miss, so query edits never re-fold titles.
        cache.names.retain(|i,_|*i<self.chats.len());
        for &i in &self.order{
            let c=&self.chats[i];
            if self.only_unread && !(c.marked||c.unread>0||!self.stream&&c.events.any()){continue}
            if !self.query.is_empty(){
                let needs_fold=cache.names.get(&i).is_none_or(|(name,_)|name!=&c.name);
                if needs_fold{
                    cache.names.insert(i,(c.name.clone(),c.name.to_lowercase()));
                    #[cfg(test)]{cache.folds+=1;}
                }
                if !cache.names[&i].1.contains(&self.query){continue}
            }
            indices.push(i);
        }
        let result=std::sync::Arc::new(indices);
        cache.result=Some((self.query.clone(),self.only_unread,self.stream,result.clone()));
        #[cfg(test)]{cache.builds+=1;}
        FilteredChats{indices:result,at:0}
    }

    /// Only personal accounts have an archive tile. Keep all list consumers
    /// on the same origin when the tile disappears for a bot or the demo.
    pub fn chat_list_top(&self) -> i32 {
        if self.ready && !self.demo && !self.bot {
            TOP
        } else {
            crate::sidebar_layout::FILTER_Y + crate::sidebar_layout::FILTER_H + 6
        }
    }

    pub fn more_y(&self, height: i32) -> i32 {
        let visible = ((height - self.chat_list_top() - crate::sidebar_layout::footer_height(self)) / chat_row_height()).max(1) as usize;
        if self.folders.load_state().failed() || self.filtered().count() <= self.first + visible {
            height - crate::sidebar_layout::footer_height(self)
        } else {
            height
        }
    }
    pub fn clamp_scroll(&mut self, height: i32) {
        let visible = ((height
            - self.chat_list_top()
            - if self.ready && !self.bot && (self.only_unread || !self.query.is_empty() || self.folders.load_state().failed()) {
                crate::sidebar_layout::footer_height(self)
            } else {
                0
            })
            / chat_row_height())
            .max(1) as usize;
        let end = self.filtered().count().saturating_sub(visible);
        self.first = self.first.min(end);
    }

    pub fn choose(&mut self, i: usize, old_draft: String) {
        if let Some(c) = self.chats.get_mut(self.active) {
            c.draft = old_draft;
        }
        self.active = i;
        if self.demo || self.bot {
            if self.chats[i].unread!=0{self.chats[i].unread=0;self.invalidate_chat_filter();}
        }
    }

    pub fn push(&mut self, time: String, body: &str) -> bool {
        let body = body.trim();
        if !self.demo || body.is_empty() {
            return false;
        }
        self.history_version=self.history_version.wrapping_add(1);
        let chat = &mut self.chats[self.active];
        if chat.recent.len() >= MAX_LOCAL {
            chat.recent.remove(0);
        }
        let id = chat.recent.last().map_or(1, |l| l.data.id + 1);
        chat.recent.push(Line {
            data: Message {
                id,
                out: true,
                plain: true,
                text: body.to_owned(),
                ..Default::default()
            },
            time,
            body: body.to_owned(),
        });
        chat.draft.clear();
        self.order.retain(|i| *i != self.active);
        self.order.insert(0, self.active);
        self.invalidate_chat_filter();
        self.first = 0;
        true
    }

    pub fn messages(&self, id: usize) -> impl Iterator<Item = (&str, bool, &str)> {
        self.chats[id]
            .recent
            .iter()
            .rev()
            .map(|l| (l.time.as_str(), l.data.out, l.body.as_str()))
    }
    pub fn row(&self, id: i64) -> Option<&Line> {
        self.selected()?.recent.iter().find(|r| r.data.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unread_and_search() {
        let mut m = Model::new();
        m.query = "стуДия".to_lowercase();
        m.only_unread = true;
        assert_eq!(m.filtered().next(), Some(1));
        m.choose(1, "черновик".to_owned());
        assert_eq!(m.filtered().next(), None);
        m.choose(0, String::new());
        assert_eq!(m.chats[m.active].draft, "черновик");
    }
    #[test]
    fn bounded_history() {
        let mut m = Model::new();
        m.choose(3, String::new());
        assert!(!m.push(String::new(), "  "));
        for i in 0..=MAX_LOCAL {
            m.push("12:53".into(), &i.to_string());
        }
        assert_eq!(m.order[0], 3);
        assert_eq!(m.chats[3].recent.len(), MAX_LOCAL);
        assert_eq!(m.messages(3).next().unwrap().2, MAX_LOCAL.to_string());
        assert_eq!(m.chats[3].recent[0].body, "1");
        assert_eq!(m.messages(0).count(), CHATS[0].lines.len());
    }
}

#[cfg(test)]
#[test]
fn filter_snapshot_reuses_names_and_indices() {
    let mut m=Model::new();
    m.chats=(0..10000).map(|i| Chat{name:format!("Chat {i}"),unread:(i%2) as u32,..Default::default()}).collect();
    m.order=(0..10000).collect();
    m.query="chat".into();
    assert_eq!(m.filtered().count(),10000);
    for _ in 0..100{assert_eq!(m.filtered().skip(5000).nth(11),Some(5011));}
    assert_eq!(m.filter_cache.borrow().builds,1);
    assert_eq!(m.filter_cache.borrow().folds,10000);
    for i in 0..20 {m.query=format!("chat {}",i%10); assert!(m.filtered().count()>0);}
    assert_eq!(m.filter_cache.borrow().folds,10000);
    m.query="chat".into();
    m.only_unread=true;
    assert_eq!(m.filtered().count(),5000);
    m.chats[1].marked=false;m.chats[1].unread=0;m.invalidate_chat_filter();
    assert_eq!(m.filtered().count(),4999);
    m.chats[3].name="Other".into();m.invalidate_chat_filter();
    assert_eq!(m.filtered().count(),4998);
    assert_eq!(m.filter_cache.borrow().folds,10001);
}

#[cfg(test)]
pub(crate) fn memory_test_snapshot()->(usize,usize,usize){
    #[repr(C)]struct Counters{cb:u32,faults:u32,peak_ws:usize,ws:usize,peak_paged:usize,paged:usize,peak_nonpaged:usize,nonpaged:usize,pagefile:usize,peak_pagefile:usize,private:usize}
    #[link(name="kernel32")]extern "system"{fn K32GetProcessMemoryInfo(process:windows_sys::Win32::Foundation::HANDLE,counters:*mut Counters,size:u32)->i32;}
    unsafe{let mut c:Counters=std::mem::zeroed();c.cb=std::mem::size_of::<Counters>()as u32;assert_ne!(K32GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(),&mut c,std::mem::size_of::<Counters>()as u32),0);(c.ws,c.private,c.peak_pagefile)}
}
#[cfg(test)]mod memory_history_tests{
    use super::*;
    fn row(id:i64)->Line{let text=format!("Synthetic history row {id}: {}","plain message ".repeat(12));Line{data:Message{id,date:id,plain:true,text:text.clone(),..Default::default()},time:"12:34".into(),body:text}}
    #[test]fn inactive_preview_exact_old_insertion_for_all_positions(){
      for len in [0,1,2,3,4,7,135,180]{for at in 0..=len{let mut c=Chat{recent:(0..len).map(|id|row(id as i64*2)).collect(),..Default::default()};let item=row(at as i64*2-1);let mut expected=c.recent.clone();expected.insert(at,item.clone());let excess=expected.len().saturating_sub(3);expected.drain(..excess);c.insert_inactive_preview(at,item);assert_eq!(c.recent.iter().map(|l|l.data.id).collect::<Vec<_>>(),expected.iter().map(|l|l.data.id).collect::<Vec<_>>());assert_eq!(c.has_more,excess>0);assert!(c.recent.capacity()<=6);}}
    }
    fn stress(compact:bool){
      let base=memory_test_snapshot();let mut chats=Vec::with_capacity(500);let t=std::time::Instant::now();
      for _ in 0..500{let mut c=Chat::default();for id in 1..=135{c.recent.push(row(id));}
          if compact{c.retain_recent_preview();}else{let count=c.recent.len().saturating_sub(3);c.recent.drain(..count);}
          assert_eq!(c.recent.iter().map(|l|l.data.id).collect::<Vec<_>>(),vec![133,134,135]);chats.push(c);
      }
      let bytes=chats.iter().map(|c|c.recent.capacity()*std::mem::size_of::<Line>()).sum::<usize>();let end=memory_test_snapshot();
      eprintln!("500 visited chats, 135 rows each, 3 retained each; compact={compact}; Line={}B; retained row buffer={}B; WS {}→{}B private {}→{}B peak commit {}B; {}ms",std::mem::size_of::<Line>(),bytes,base.0,end.0,base.1,end.1,end.2,t.elapsed().as_millis());
      if compact{assert!(bytes<=500*6*std::mem::size_of::<Line>());}else{assert!(bytes>=500*135*std::mem::size_of::<Line>());}
      std::hint::black_box(&chats);std::thread::sleep(std::time::Duration::from_millis(150));
    }
    #[test]#[ignore="isolated memory benchmark"]fn visited_chats_baseline(){stress(false);}
    #[test]#[ignore="isolated memory benchmark"]fn visited_chats_compacted(){stress(true);}
}
