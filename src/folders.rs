//! A TDLib chat has independent positions in the main list, archive and folders.
use crate::{live::number, model::Chat};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

const MAIN: i32 = 0;
const ARCHIVE: i32 = -1;
const ARCHIVE_PREVIEW_LIMIT: usize = 3;
const MAX_COUNT_LISTS: usize = 128;

#[derive(Default,Clone,Copy,PartialEq,Eq)]
struct ServerCounts {
    total: Option<u32>,
    unread_chats: Option<u32>,
    unread_messages: Option<u32>,
}

/// All counts come from TDLib. Total is approximate by the pinned TDLib
/// contract; known_chats is only a lower bound from loaded ordinary chats.
/// An absent count means that Telegram has not supplied it, never zero.
#[derive(Default,Debug,PartialEq,Eq)]
pub struct ArchiveSummary<'a> {
    pub total: Option<u32>,
    pub unread_chats: Option<u32>,
    pub unread_messages: Option<u32>,
    pub known_chats: usize,
    pub preview: Vec<&'a str>,
    pub loading: bool,
    pub failed: bool,
    pub exhausted: bool,
}

fn chat_noun(n: usize) -> &'static str {
    match (n % 100, n % 10) {
        (11..=14, _) => "чатов",
        (_, 1) => "чат",
        (_, 2..=4) => "чата",
        _ => "чатов",
    }
}

impl ArchiveSummary<'_> {
    /// Only a completed traversal gives an exact local count. The server
    /// estimate can lag behind a more recent, already loaded lower bound.
    pub(crate) fn count_label(&self, short: bool) -> Option<String> {
        let n = self.known_chats;
        if self.exhausted {
            if short { return Some(n.to_string()) }
            return Some(format!("{n} {}", chat_noun(n)));
        }
        if let Some(total) = self.total.map(|v| v as usize).filter(|v| *v >= n) {
            if short { return Some(format!("≈ {total}")) }
            return Some(format!("≈ {total} {}", chat_noun(total)));
        }
        if n == 0 { return None }
        if short { return Some(format!("≥ {n}")) }
        let noun = if chat_noun(n) == "чат" { "чата" } else { "чатов" };
        Some(format!("Не менее {n} {noun}"))
    }
}

fn count(v: &Value) -> Option<u32> {
    // The fields are int32, not int64 strings. Reject malformed/negative
    // reports instead of interpreting them as an authoritative zero.
    v.as_u64().and_then(|n| i32::try_from(n).ok()).map(|n| n as u32)
}


pub fn list(id: i32) -> Value {
    match id {
        ARCHIVE => json!({"@type":"chatListArchive"}),
        1.. => json!({"@type":"chatListFolder","chat_folder_id":id}),
        _ => json!({"@type":"chatListMain"}),
    }
}

fn folder_id(v: &Value) -> Option<i32> {
    i32::try_from(number(v)).ok().filter(|id| *id > 0)
}

fn list_id(v: &Value) -> Option<i32> {
    match v["@type"].as_str()? {
        "chatListMain" => Some(MAIN),
        "chatListArchive" => Some(ARCHIVE),
        "chatListFolder" => folder_id(&v["chat_folder_id"]),
        _ => None,
    }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum LoadState { #[default] New, Pending{token:u64, started:std::time::Instant}, Ready, Exhausted, Failed }
impl LoadState{
    pub fn pending(self)->bool{matches!(self,Self::Pending{..})}
    pub fn done(self)->bool{self==Self::Exhausted}
    pub fn failed(self)->bool{self==Self::Failed}
    pub fn should_load_on_switch(self,has_rows:bool,offset_available:bool)->bool{matches!(self,Self::New|Self::Failed)||self==Self::Ready&&(!has_rows||!offset_available)}
    pub fn empty_label(self,folder:i32)->&'static str{match self{
        Self::New|Self::Pending{..}|Self::Ready=>"Загружаю список…",
        Self::Failed=>"Сбой загрузки · повторить ниже",
        Self::Exhausted if folder==-1=>"Архив пуст",
        Self::Exhausted if folder>0=>"В папке нет чатов",
        Self::Exhausted=>"Пока нет диалогов",
    }}
}
#[derive(Default)]
pub struct Folders {
    pub active: i32,
    pub editing: bool,
    pub invites: Option<crate::folder_edit::InviteFlow>,
    pub shared_checks: std::collections::HashMap<i32,std::time::Instant>,
    custom: Vec<(i32, String)>,
    icons: HashMap<i32,String>,
    main_at: usize,
    // The viewport belongs to one profile. It never mutates folder order.
    rail: std::cell::Cell<RailViewport>,
    archive_back: i32,
    pub restore: Option<(i32, usize)>,
    pub restore_first: Option<usize>,
    pub offsets: std::collections::HashMap<i32,usize>,
    loads: std::collections::HashMap<i32,LoadState>,
    load_serial:u64,
    counts: HashMap<i32,ServerCounts>,
    archive: BTreeSet<(i64,i64,usize)>,
    archive_keys: HashMap<i64,(i64,i64,usize)>,
    // Ordinary Chat uses a generic display fallback if metadata lacks a title.
    // That fallback must never look like a real name in the archive preview.
    unknown_titles: BTreeSet<i64>,
    archive_revision:u64,
    archive_preview_attempted: bool,
    archive_preview_token: Option<u64>,

}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct RailViewport {
    start: usize,
    capacity: usize,
    selected: Option<usize>,
}

impl Folders {
    pub(crate) fn rail_len(&self) -> usize { self.custom.len() + 1 }
    pub(crate) fn archive_back_title(&self) -> &str {
        let id = self.archive_back();
        self.custom.iter().find(|row| row.0 == id).map_or("Все чаты", |row| row.1.as_str())
    }
    pub(crate) fn rail_item(&self, index: usize) -> Option<(i32, &str)> {
        if index == self.main_at { return Some((MAIN, "Все чаты")) }
        self.custom.get(index - usize::from(index > self.main_at))
            .map(|(id, name)| (*id, name.as_str()))
    }
    pub(crate) fn rail_start(&self, capacity: usize) -> usize {
        let mut view = self.rail.get();
        let selected = match self.active {
            MAIN => Some(self.main_at),
            ARCHIVE => None,
            id => self.custom.iter().position(|row| row.0 == id)
                .map(|i| i + usize::from(i >= self.main_at)),
        };
        if view.selected != selected || view.capacity != capacity {
            view.selected = selected;
            view.capacity = capacity;
            if let Some(i) = selected {
                view.start = view.start.min(i).max((i + 1).saturating_sub(capacity));
            }
        }
        view.start = view.start.min(self.rail_len().saturating_sub(capacity));
        if view != self.rail.get() { self.rail.set(view); }
        view.start
    }
    pub(crate) fn scroll_rail(&self, capacity: usize, delta: i32) -> bool {
        let old = self.rail_start(capacity);
        let start = old.saturating_add_signed(-delta.signum() as isize)
            .min(self.rail_len().saturating_sub(capacity));
        if old == start { return false }
        self.rail.set(RailViewport { start, ..self.rail.get() });
        true
    }
    fn load_state_for(&self,id:i32)->LoadState{self.loads.get(&id).copied().unwrap_or_default()}
    pub fn load_state(&self)->LoadState{self.load_state_for(self.active)}
    pub fn archive_revision(&self)->u64{self.archive_revision}
    fn changed_archive(&mut self){self.archive_revision=self.archive_revision.wrapping_add(1);}
    /// Server unread counts include chats marked as unread already; do not
    /// add marked_as_unread_count a second time or substitute partial rows.
    pub fn unread_chats(&self,id:i32)->Option<u32>{self.counts.get(&id)?.unread_chats}
    pub fn count_event(&mut self,v:&Value)->bool{
        let Some(id)=list_id(&v["chat_list"])else{return false};
        let previous=self.counts.get(&id).copied().unwrap_or_default();
        let mut next=previous;
        match v["@type"].as_str(){
            Some("updateUnreadChatCount")=>{
                let (Some(total),Some(unread))=(count(&v["total_count"]),count(&v["unread_count"]))else{return false};
                next.total=Some(total);next.unread_chats=Some(unread);
            }
            Some("updateUnreadMessageCount") if id==ARCHIVE=>{
                let Some(messages)=count(&v["unread_count"])else{return false};next.unread_messages=Some(messages);
            }
            _=>return false,
        }
        if next==previous{return false}
        if !self.counts.contains_key(&id)&&self.counts.len()>=MAX_COUNT_LISTS&&id>0{return false}
        self.counts.insert(id,next);
        if id==ARCHIVE||previous.unread_chats!=next.unread_chats{self.changed_archive();}
        true
    }
    /// Incremental ordered projection of ordinary archive metadata. The title
    /// is borrowed from the current model only at paint; no copied history or
    /// duplicate name cache can survive a change of account/protection.
    pub fn archive_chat(&mut self,i:usize,c:&Chat,title_changed:bool,title_known:Option<bool>){
        let Some(d)=c.real.as_ref()else{return};
        let known_changed=match title_known{Some(true)=>self.unknown_titles.remove(&d.id),Some(false)=>self.unknown_titles.insert(d.id),None=>false};
        let next=(d.kind!="secret"&&!crate::secret_data::is_secret(d.id)&&c.archived()&&c.list_order(ARCHIVE)>0)
            .then(||(c.list_order(ARCHIVE),d.id,i));
        let old=self.archive_keys.get(&d.id).copied();
        if old==next {if (title_changed||known_changed)&&next.is_some(){self.changed_archive();}return}
        if let Some(old)=old{self.archive.remove(&old);self.archive_keys.remove(&d.id);}
        if let Some(key)=next{self.archive.insert(key);self.archive_keys.insert(d.id,key);}
        self.changed_archive();
    }
    pub fn archive_summary<'a>(&self,chats:&'a [Chat],stream:bool,allow:impl Fn(i64)->bool)->ArchiveSummary<'a>{
        if stream{return ArchiveSummary::default()}
        let counts=self.counts.get(&ARCHIVE).copied().unwrap_or_default();
        let state=self.load_state_for(ARCHIVE);
        // Bound work even when multiple leading rows are revoked/protected.
        // Never request missing names, messages or history during paint.
        let preview=self.archive.iter().rev().take(32).filter_map(|&(_,id,i)|{
            let c=chats.get(i)?;
            (c.real.as_ref().is_some_and(|d|d.id==id)&&c.archived()&&!c.private&&!self.unknown_titles.contains(&id)&&allow(id)&&!c.name.trim().is_empty()).then_some(c.name.as_str())
        }).take(ARCHIVE_PREVIEW_LIMIT).collect();
        ArchiveSummary{total:counts.total,unread_chats:counts.unread_chats,unread_messages:counts.unread_messages,known_chats:self.archive.len(),preview,loading:state.pending(),failed:state.failed(),exhausted:state.done()}
    }
    /// One bounded metadata preload per session (or explicit refresh after
    /// failure), using the regular archive load state to avoid overlap.
    pub fn begin_archive_preview(&mut self,force:bool,now:std::time::Instant)->Option<u64>{
        let state=self.load_state_for(ARCHIVE);
        if self.active==ARCHIVE||self.archive.len()>=ARCHIVE_PREVIEW_LIMIT||state.pending()||state.done()
            ||self.archive_preview_attempted&&!(force&&state.failed()){return None}
        let (_,token)=self.begin_load_for(ARCHIVE,force,now)?;
        self.archive_preview_attempted=true;self.archive_preview_token=Some(token);Some(token)
    }
    pub fn is_archive_preview(&self,id:i32,token:u64)->bool{id==ARCHIVE&&self.archive_preview_token==Some(token)}

    pub fn begin_load(&mut self,force:bool,now:std::time::Instant)->Option<(i32,u64)>{
        self.begin_load_for(self.active,force,now)
    }
    fn begin_load_for(&mut self,id:i32,force:bool,now:std::time::Instant)->Option<(i32,u64)>{
        let state=self.load_state_for(id);if state.pending()||state.done()&&!force{return None}
        self.load_serial=self.load_serial.wrapping_add(1).max(1);let token=self.load_serial;
        self.loads.insert(id,LoadState::Pending{token,started:now});if id==ARCHIVE{self.changed_archive();}Some((id,token))
    }
    pub fn finish_load(&mut self,id:i32,token:u64,state:LoadState)->bool{
        if !matches!(self.loads.get(&id),Some(LoadState::Pending{token:t,..}) if *t==token){return false}
        let preview=self.is_archive_preview(id,token);
        if preview{self.archive_preview_token=None;}
        // A three-row preload is not a normal 60-row archive page. Leave the
        // regular load eligible when the user opens the folder.
        self.loads.insert(id,if preview&&state==LoadState::Ready{LoadState::New}else{state});
        if id==ARCHIVE{self.changed_archive();}
        id==self.active
    }
    pub fn expire_loads(&mut self,now:std::time::Instant)->bool{
        let mut active=false;let mut archive=false;for (&id,state) in &mut self.loads{if matches!(state,LoadState::Pending{started,..} if now.saturating_duration_since(*started)>=std::time::Duration::from_secs(30)){*state=LoadState::Failed;active|=id==self.active;archive|=id==ARCHIVE;}}
        if archive{self.archive_preview_token=None;self.changed_archive();}
        active
    }
    pub fn order_request(&self, delta: isize) -> Option<Value> {
        let mut rows=self.choices(); rows.retain(|(id,_)|*id>=0);
        let old=rows.iter().position(|(id,_)|*id==self.active)?;
        let next=old.checked_add_signed(delta)?; if next>=rows.len(){return None}
        rows.swap(old,next); let main=rows.iter().position(|(id,_)|*id==0)?;
        Some(json!({"@type":"reorderChatFolders","chat_folder_ids":rows.iter().filter_map(|(id,_)|(*id>0).then_some(*id)).collect::<Vec<_>>(),"main_chat_list_position":main}))
    }
    pub fn choices(&self) -> Vec<(i32, String)> {
        let mut rows = self.custom.clone();
        rows.insert(self.main_at, (MAIN, "Все чаты".into()));
        rows.push((ARCHIVE, "Архив".into()));
        rows
    }

    pub fn icon_name(&self,id:i32)->Option<&str>{self.icons.get(&id).map(String::as_str)}
    fn valid_non_archive(&self,id:i32)->bool{id==MAIN||id>0&&self.custom.iter().any(|f|f.0==id)}
    pub fn archive_back(&self)->i32{if self.valid_non_archive(self.archive_back){self.archive_back}else{MAIN}}
    /// This preserves the previous folder ID only. The ordinary switch code
    /// keeps its exact scroll/filter offsets as it already does for any folder.
    pub fn record_switch(&mut self,previous:i32,next:i32){
        self.rail.set(RailViewport { capacity: 0, ..self.rail.get() });
        if next==ARCHIVE&&previous!=ARCHIVE&&self.valid_non_archive(previous){self.archive_back=previous;}
    }

    pub fn title(&self) -> &str {
        match self.active {
            ARCHIVE => "Архив",
            id => self
                .custom
                .iter()
                .find(|f| f.0 == id)
                .map_or("Все чаты", |f| f.1.as_str()),
        }
    }

    pub fn update(&mut self, v: &Value) {
        let Some(items) = v["chat_folders"].as_array() else {
            return;
        };
        self.custom.clear();
        self.icons.clear();
        for item in items {
            let Some(id) = folder_id(&item["id"]) else {
                continue;
            };
            let title = item["name"]["text"]["text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Папка");
            self.custom.push((id, title.to_owned()));
            // Pinned chatFolderInfo.icon carries the chosen or default name.
            // Preserve it exactly; unknown/absent icons use the UI fallback.
            if let Some(icon)=item["icon"]["name"].as_str().filter(|s|!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric())){
                self.icons.insert(id,icon.to_owned());
            }
        }
        self.main_at =
            (number(&v["main_chat_list_position"]).max(0) as usize).min(self.custom.len());
        self.shared_checks.retain(|id,_|self.custom.iter().any(|(folder,_)|folder==id));
        self.loads.retain(|id,_|*id<=0||self.custom.iter().any(|(folder,_)|folder==id));
        self.counts.retain(|id,_|*id<=0||self.custom.iter().any(|(folder,_)|folder==id));
        self.offsets.retain(|id,_|*id<=0||self.custom.iter().any(|(folder,_)|folder==id));
        if !self.valid_non_archive(self.archive_back){self.archive_back=MAIN;}
        if self.active > 0 && !self.custom.iter().any(|f| f.0 == self.active) {
            self.active = MAIN;
        }
    }
}

// Main order is already held in Dialog. Only allocate additional space for
// chats that actually belong to an archive or custom folder.
#[derive(Default)]
pub struct Positions {
    main_pinned: bool,
    // The flag fits the alignment gap in the existing rank entry.
    other: Vec<(i32, bool, i64)>,
    // TDLib can display a chat in a list that it doesn't belong to (and
    // vice versa). Use membership for editing and positions for sorting.
    membership: Option<Vec<i32>>,
}

impl Positions {
    fn order(&self, id: i32) -> i64 {
        self.other.iter().find(|p| p.0 == id).map_or(0, |p| p.2)
    }

    pub fn pinned(&self, id: i32) -> bool {
        if id == MAIN { self.main_pinned }
        else { self.other.iter().any(|p| p.0 == id && p.1) }
    }

    pub fn set_membership(&mut self, lists: &Value) {
        self.membership = lists
            .as_array()
            .map(|items| items.iter().filter_map(list_id).collect());
    }

    pub fn update_list(&mut self, list: &Value, added: bool) {
        let Some(id) = list_id(list) else { return };
        let lists = self.membership.get_or_insert_with(Vec::new);
        if added {
            if !lists.contains(&id) {
                lists.push(id);
            }
        } else {
            lists.retain(|v| *v != id);
        }
    }

    pub fn replace(&mut self, v: &Value) {
        self.other.clear();
        self.main_pinned = false;
        if let Some(items) = v.as_array() {
            for position in items {
                self.change(position);
            }
        }
    }

    pub fn change(&mut self, p: &Value) {
        let Some(id) = list_id(&p["list"]) else { return };
        let order = number(&p["order"]);
        let pinned = order > 0 && p["is_pinned"] == true;
        if id == MAIN {
            self.main_pinned = pinned;
        } else if order <= 0 {
            self.other.retain(|p| p.0 != id);
        } else if let Some(old) = self.other.iter_mut().find(|p| p.0 == id) {
            *old = (id, pinned, order);
        } else {
            self.other.push((id, pinned, order));
        }
    }
}

impl Chat {
    pub fn belongs(&self, id: i32) -> bool {
        if let Some(lists) = &self.positions.membership {
            return lists.contains(&id);
        }
        if id == MAIN {
            self.real.as_ref().is_some_and(|d| d.order > 0)
        } else {
            self.positions.order(id) > 0
        }
    }

    pub fn archived(&self) -> bool {
        self.belongs(ARCHIVE)
    }

    pub fn list_order(&self, id: i32) -> i64 {
        if id == MAIN {
            if self.archived() {
                return 0;
            }
            self.real.as_ref().map_or(0, |d| d.order)
        } else {
            self.positions.order(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    fn position(id: i32, order: i64) -> Value {
        json!({"@type":"chatPosition","list":list(id),"order":order.to_string()})
    }

    #[test]fn folder_load_isolation_revisit_timeout_and_empty(){
        let mut f=Folders::default();let now=std::time::Instant::now();
        f.active=2;let (_,a)=f.begin_load(false,now).unwrap();assert!(f.load_state().pending());
        f.active=3;let (_,b)=f.begin_load(false,now).unwrap();assert!(!f.finish_load(2,a,LoadState::Exhausted));assert!(f.load_state().pending());
        f.active=2;assert!(f.load_state().done());assert!(f.begin_load(false,now).is_none());assert!(!LoadState::Ready.should_load_on_switch(true,true));assert!(LoadState::Ready.should_load_on_switch(false,true));assert!(LoadState::Ready.should_load_on_switch(true,false));assert!(!LoadState::Exhausted.should_load_on_switch(false,false));
        let (_,c)=f.begin_load(true,now).unwrap();assert!(!f.finish_load(2,a,LoadState::Ready));assert!(f.expire_loads(now+std::time::Duration::from_secs(31)));
        assert!(f.load_state().failed());assert!(!f.finish_load(2,c,LoadState::Ready));let (_,d)=f.begin_load(false,now).unwrap();assert_ne!(d,b);
        assert!(f.finish_load(2,d,LoadState::Exhausted));assert_eq!(f.load_state().empty_label(2),"В папке нет чатов");
        f.active=3;assert!(f.load_state().failed());
    }
    #[test]
    fn membership_does_not_invent_or_clear_positions() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(
            &json!({"@type":"chat","id":9,"type":{"@type":"chatTypePrivate","user_id":9},
            "positions":[position(2,5)],"chat_lists":[list(3)]}),
        );
        assert!(m.chats[0].belongs(3));
        assert!(!m.chats[0].belongs(2));
        m.handle(&json!({"@type":"updateChatAddedToList","chat_id":9,"chat_list":list(2)}));
        m.handle(&json!({"@type":"updateChatRemovedFromList","chat_id":9,"chat_list":list(3)}));
        assert!(!m.chats[0].belongs(3));
        assert!(m.chats[0].belongs(2));
        assert_eq!(m.chats[0].list_order(2), 5);
        assert_eq!(m.chats[0].list_order(3), 0);
    }

    #[test]
    fn folder_names_order_and_removed_selection() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(&json!({"@type":"updateChatFolders","main_chat_list_position":1,
            "chat_folders":[{"id":2,"name":{"text":{"text":"Работа"}},"icon":{"@type":"chatFolderIcon","name":"Work"}},{"id":3,"name":{"text":{"text":"Игры"}}}]}));
        assert_eq!(m.folders.icon_name(2),Some("Work"));assert_eq!(m.folders.icon_name(3),None);
        m.folders.record_switch(2,-1);assert_eq!(m.folders.archive_back(),2);
        m.folders.record_switch(-1,-1);assert_eq!(m.folders.archive_back(),2);
        assert_eq!(
            m.folders.choices(),
            vec![
                (2, "Работа".to_owned()),
                (0, "Все чаты".into()),
                (3, "Игры".into()),
                (-1, "Архив".into())
            ]
        );
        m.folders.active = 3;
        m.first = 8;
        assert_eq!(m.folders.title(), "Игры");
        m.handle(&json!({"@type":"updateChatFolders","chat_folders":[]}));
        assert_eq!((m.folders.active, m.first), (0, 0));assert_eq!(m.folders.icon_name(2),None);assert_eq!(m.folders.archive_back(),0);
        m.folders.record_switch(99,-1);assert_eq!(m.folders.archive_back(),0);
    }

    #[test]
    fn independent_positions_preserve_archive_and_folder_order() {
        let mut m = Model::login("Тест", false, 0);
        m.ready = true;
        for (chat, positions) in [
            (10, vec![position(0, 200), position(2, i64::MAX - 1)]),
            (11, vec![position(-1, 500), position(2, i64::MAX)]),
            (12, vec![position(0, 200)]),
        ] {
            m.handle(&json!({"@type":"chat","id":chat,"type":{"@type":"chatTypePrivate","user_id":chat},"positions":positions}));
        }
        m.active = 1;
        m.sort_live();
        assert_eq!(m.order, [2, 0]);
        m.folders.active = 2;
        m.sort_live();
        assert_eq!(m.order, [1, 0]);
        m.handle(&json!({"@type":"updateChatPosition","chat_id":11,"position":position(2,0)}));
        m.sort_live();
        assert_eq!(m.order, [0]);
        m.folders.active = -1;
        m.sort_live();
        assert_eq!(m.order, [1]);
        m.handle(
            &json!({"@type":"updateChatDraftMessage","chat_id":10,"positions":[position(-1,800)]}),
        );
        m.sort_live();
        assert_eq!(m.order, [0, 1]);
        m.handle(
            &json!({"@type":"updateChatLastMessage","chat_id":11,"positions":[position(0,1)]}),
        );
        m.sort_live();
        assert_eq!(m.order, [0]);
        m.folders.active = 0;
        m.sort_live();
        assert_eq!(m.order, [2, 1]);
        m.folders.active = 2;
        m.sort_live();
        assert!(m.order.is_empty());
    }
    #[test]
    fn archive_server_counts_are_separate_and_unknown_is_not_zero(){
        let mut m=Model::login("Тест",false,0);
        assert_eq!(m.folders.archive_summary(&m.chats,false,|_|true),ArchiveSummary::default());
        m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":list(0),"total_count":200,"unread_count":8}));
        m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":list(-1),"total_count":90,"unread_count":6,"marked_as_unread_count":3}));
        m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":list(7),"total_count":12,"unread_count":4}));
        m.handle(&json!({"@type":"updateUnreadMessageCount","chat_list":list(-1),"unread_count":400}));
        let summary=m.folders.archive_summary(&m.chats,false,|_|true);
        assert_eq!((summary.total,summary.unread_chats,summary.unread_messages,summary.known_chats),(Some(90),Some(6),Some(400),0));
        assert_eq!(m.folders.unread_chats(0),Some(8));assert_eq!(m.folders.unread_chats(7),Some(4));assert_eq!(m.folders.unread_chats(8),None);
        assert_eq!(m.folders.archive_summary(&m.chats,true,|_|true),ArchiveSummary::default());
        let rev=m.folders.archive_revision();
        m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":list(-1),"total_count":null,"unread_count":1000}));
        m.handle(&json!({"@type":"updateUnreadMessageCount","chat_list":list(-1),"unread_count":-1}));
        assert_eq!(m.folders.archive_revision(),rev);
        assert_eq!(m.folders.archive_summary(&m.chats,false,|_|true).unread_messages,Some(400));
        m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":list(-1),"total_count":0,"unread_count":0}));
        assert_eq!(m.folders.unread_chats(-1),Some(0));
        m.handle(&json!({"@type":"updateChatFolders","chat_folders":[]}));
        assert_eq!(m.folders.unread_chats(7),None);
    }
    #[test]
    fn archive_preview_real_order_updates_removal_protection_and_account_reset(){
        let mut m=Model::login("Тест",false,0);m.ready=true;
        for (id,order,title) in [(1,10,"Первый"),(2,100,"Второй"),(3,100,"Третий"),(4,20,"Четвёртый"),(5,0,"Не в архиве")]{
            m.handle(&json!({"@type":"updateNewChat","chat":{"id":id,"title":title,"type":{"@type":"chatTypePrivate","user_id":id},"positions":[position(-1,order)]}}));
        }
        m.handle(&json!({"@type":"updateNewChat","chat":{"id":6,"type":{"@type":"chatTypePrivate","user_id":6},"positions":[position(-1,1000)]}}));
        let get=|m:&Model|m.folders.archive_summary(&m.chats,false,|_|true).preview.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(get(&m),["Третий","Второй","Четвёртый"]);
        assert_eq!(m.folders.archive_summary(&m.chats,false,|id|id!=3).preview,["Второй","Четвёртый","Первый"]);
        assert_eq!(m.folders.archive_summary(&m.chats,false,|_|true).known_chats,5);
        m.handle(&json!({"@type":"updateChatTitle","chat_id":2,"title":"Обновлён"}));assert_eq!(get(&m),["Третий","Обновлён","Четвёртый"]);
        m.handle(&json!({"@type":"updateChatHasProtectedContent","chat_id":3,"has_protected_content":true}));assert_eq!(get(&m),["Обновлён","Четвёртый","Первый"]);
        m.handle(&json!({"@type":"updateChatPosition","chat_id":1,"position":position(-1,200)}));assert_eq!(get(&m),["Первый","Обновлён","Четвёртый"]);
        m.handle(&json!({"@type":"updateChatRemovedFromList","chat_id":2,"chat_list":list(-1)}));assert_eq!(get(&m),["Первый","Четвёртый"]);
        m.handle(&json!({"@type":"updateChatTitle","chat_id":6,"title":"Имя получено"}));assert_eq!(get(&m),["Имя получено","Первый","Четвёртый"]);
        let rev=m.folders.archive_revision();m.handle(&json!({"@type":"updateChatReadInbox","chat_id":1,"unread_count":6,"last_read_inbox_message_id":4}));assert_eq!(m.folders.archive_revision(),rev);
        let fresh=Model::login("Другой",false,0);assert_eq!(fresh.folders.archive_summary(&fresh.chats,false,|_|true),ArchiveSummary::default());
    }
    #[test]
    fn archive_preload_bounded_regular_load_isolated_retry_and_timeout(){
        let mut f=Folders::default();let now=std::time::Instant::now();
        let first=f.begin_archive_preview(false,now).unwrap();assert!(f.archive_summary(&[],false,|_|true).loading);
        assert!(f.begin_archive_preview(false,now).is_none());
        let (_,main)=f.begin_load(false,now).unwrap();assert_ne!(main,first);
        f.active=-1;assert!(f.begin_load(false,now).is_none());assert!(f.is_archive_preview(-1,first));
        assert!(f.finish_load(-1,first,LoadState::Ready));assert_eq!(f.load_state(),LoadState::New);
        let (_,regular)=f.begin_load(false,now).unwrap();assert_ne!(first,regular);
        assert!(!f.finish_load(-1,first,LoadState::Failed));assert!(f.finish_load(-1,regular,LoadState::Exhausted));
        assert!(f.archive_summary(&[],false,|_|true).exhausted);
        f.active=0;assert!(f.finish_load(0,main,LoadState::Ready));assert!(f.begin_archive_preview(true,now).is_none());
        let mut f=Folders::default();let old=f.begin_archive_preview(false,now).unwrap();
        assert!(!f.expire_loads(now+std::time::Duration::from_secs(31)));assert!(f.archive_summary(&[],false,|_|true).failed);
        assert!(f.begin_archive_preview(false,now).is_none());let retry=f.begin_archive_preview(true,now).unwrap();assert_ne!(old,retry);
        assert!(!f.finish_load(-1,old,LoadState::Ready));assert!(f.archive_summary(&[],false,|_|true).loading);
    }

}
