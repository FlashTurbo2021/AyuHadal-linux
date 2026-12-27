//! The UI keeps only bounded slices of TDLib's local history.
use crate::{
    dialogs::{self, Message, SendRights},
    model::*,
};
use serde_json::Value;
use std::mem::zeroed;
#[path="order_data.rs"]pub(crate) mod order_data;
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

pub fn number(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default()
}
fn local_time(ts: i64) -> Option<SYSTEMTIME> {
    if !(1..=4_102_444_800).contains(&ts) {
        return None;
    }
    let file = (ts as u64 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: file as u32,
        dwHighDateTime: (file >> 32) as u32,
    };
    unsafe {
        let mut utc = zeroed();
        let mut local = zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
        Some(local)
    }
}
pub fn day(ts: i64) -> Option<(u16, u16, u16)> {
    let local = local_time(ts)?;
    Some((local.wYear, local.wMonth, local.wDay))
}
pub fn time(ts: i64) -> String {
    local_time(ts)
        .map(|local| format!("{:02}:{:02}", local.wHour, local.wMinute))
        .unwrap_or_default()
}
pub fn initials(s: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    s.split(|c: char| c.is_whitespace() || c == '·')
        .filter_map(|word| word.graphemes(true).find(|g| {
            g.chars().any(|c| c.is_alphanumeric() || matches!(c as u32,
                0x1f000..=0x1faff | 0x2600..=0x27bf | 0xfe0f | 0x20e3))
        }))
        .take(2)
        .collect::<String>()
        .to_uppercase()
}
fn line(msg: Message) -> Line {
    let time = if msg.failed {
        "Ошибка".into()
    } else if msg.pending {
        "Ожидание".into()
    } else {
        time(msg.date)
    };
    let body = msg.text.clone();
    Line {
        data: msg,
        time,
        body,
    }
}
fn layout_value_equal(a:&Value,b:&Value)->bool{
 if a==b{return true}let (Some(a),Some(b))=(a.as_object(),b.as_object())else{return false};
 a.iter().filter(|(k,_)|k.as_str()!="reactors").all(|(k,v)|b.get(k)==Some(v))&&b.keys().filter(|k|k.as_str()!="reactors").all(|k|a.contains_key(k))
}
/// Footer counts, selection and read receipts are rendered from the current
/// message on every paint; they do not change the measured row extent.
fn same_layout(a:&Message,b:&Message)->bool{
 a.id==b.id&&a.chat_id==b.chat_id&&a.out==b.out&&a.date==b.date&&a.sender==b.sender&&a.sender_is_chat==b.sender_is_chat&&a.sender_is_user==b.sender_is_user&&a.channel_post==b.channel_post&&a.channel==b.channel&&a.signature==b.signature&&a.sender_tag==b.sender_tag&&
 a.text==b.text&&a.forwarded==b.forwarded&&layout_value_equal(&a.format,&b.format)&&a.article==b.article&&a.special==b.special&&a.album_id==b.album_id&&a.card==b.card&&a.attachment==b.attachment&&a.reply==b.reply&&a.pending==b.pending&&a.failed==b.failed&&a.protected==b.protected&&a.plain==b.plain&&a.edited==b.edited&&a.pinned==b.pinned&&a.has_comments()==b.has_comments()&&crate::history::reaction_key(&a.reactions)==crate::history::reaction_key(&b.reactions)&&(a.views>0)==(b.views>0)&&a.topic==b.topic&&a.restricted==b.restricted&&a.archive_safe==b.archive_safe&&a.local_deleted==b.local_deleted&&a.local_article_preview.is_empty()==b.local_article_preview.is_empty()
}
fn scope_accepts_raw(c:&Chat,v:&Value)->bool{let topic=&v["topic_id"];let id=number(&v["id"]);c.forum.scope.as_ref().map_or_else(||c.forum.active==0||topic["@type"]=="messageTopicForum"&&number(&topic["forum_topic_id"])==i64::from(c.forum.active),|s|s.matches(topic,id))}
impl Model {
    pub(crate) fn order_entry(&self,i:usize)->Option<order_data::Rank>{
        if self.demo||!self.ready{return None}let c=self.chats.get(i)?;let d=c.real.as_ref()?;
        if d.kind=="secret"{return None}
        let order=c.list_order(self.folders.active);
        let included=if self.bot{c.bot_dialog&&d.id!=self.me}else{order>0||self.folders.active==0&&d.kind=="saved"&&!c.archived()};
        included.then_some((std::cmp::Reverse(if self.bot{(d.order,d.date)}else{(order,d.id)}),i))
    }
    pub fn sort_live(&mut self){
        if self.demo{return}
        let next=order_data::full(self.chats.len(),|i|self.order_entry(i));
        if self.order!=next{self.order=next;self.invalidate_chat_filter();}
    }
    pub(crate) fn merge_live_order(&mut self,changed:&std::collections::BTreeSet<usize>){
        if self.demo||changed.is_empty(){return}
        let next=order_data::merge(&self.order,changed,|i|self.order_entry(i));
        if self.order!=next{self.order=next;self.invalidate_chat_filter();}
    }
    fn update_verification(&mut self, group: bool, id: i64, data: &Value) {
        let status = &data["verification_status"];
        let verified = status["is_verified"] == true && status["is_fake"] != true
            && status["is_scam"] != true;
        let changed = if verified {
            self.verified_peers.insert((group, id))
        } else {
            self.verified_peers.remove(&(group, id))
        };
        if !changed { return }
        // TDLib can announce a peer before the first chat, or change it later.
        for c in &mut self.chats {
            if (if group { c.supergroup } else { c.peer_user }) == id {
                c.verified = verified;
                self.verified_revision = self.verified_revision.wrapping_add(1);
            }
        }
    }

    // Both getMe and updateUser are complete snapshots. getMe can arrive first
    // even when the account doesn't have a Saved Messages chat in the list.
    pub(crate) fn observe_user_identity(&mut self, u: &Value) {
        let id = number(&u["id"]);
        if id <= 0 { return }
        self.update_verification(false, id, u);
        self.users.insert(id, dialogs::person(u));
        if u["type"]["@type"]=="userTypeBot"{self.bot_users.insert(id);}else{self.bot_users.remove(&id);}
        if u["is_premium"]==true{self.premium_users.insert(id);}else{self.premium_users.remove(&id);}
        let available = u["have_access"] != false && u["type"]["@type"] != "userTypeDeleted";
        self.peer_statuses.update_user(id, &u["emoji_status"], available);
        if let Some(photo) = crate::media::avatar(&u["profile_photo"]).filter(|_| available) {
            self.user_photos.insert(id, photo);
        } else {
            self.user_photos.remove(&id);
        }
        if let Some(color) = u["accent_color_id"].as_u64() {
            self.user_accents.insert(id, color);
        } else {
            self.user_accents.remove(&id);
        }
    }

    pub fn chat_update(&mut self, v: &Value) {
        let Some(mut d) = dialogs::dialog(v, self.me) else {
            return;
        };
        if d.kind == "secret" {
            return;
        }
        let idx = if let Some(&idx) = self.ids.get(&d.id) {
            idx
        } else {
            let i = self.chats.len();
            self.ids.insert(d.id, i);
            self.chats.push(Chat::default());
            i
        };
        let incoming_events=crate::unread::Counts::from(v);
        let prior=&self.chats[idx];let unread_before=prior.unread>0||prior.marked||!self.stream&&prior.events.any();
        let unread_after=d.unread>0||v["is_marked_as_unread"]==true||!self.stream&&incoming_events.any();
        let archive_face_changed=prior.name!=d.title||prior.private!=(v["has_protected_content"]==true);
        if prior.name!=d.title&&!self.query.is_empty(){self.invalidate_chat_filter();}
        if unread_before!=unread_after{self.invalidate_unread_projection();}
        let c = &mut self.chats[idx];
        c.send_as=v["message_sender_id"].clone();
        c.server_last_message=number(&v["last_message"]["id"]);
        c.can_delete_self=v["can_be_deleted_only_for_self"]==true;
        c.accent = v["accent_color_id"].as_u64();
        c.positions.replace(&v["positions"]);
        c.positions.set_membership(&v["chat_lists"]);
        c.name = d.title.clone();
        c.photo = crate::media::avatar(&v["photo"]);
        c.letters = initials(&d.title);
        c.private = v["has_protected_content"] == true;
        if v["reply_markup_message_id"].is_number() || v["reply_markup_message_id"].is_string(){
            let markup_id=number(&v["reply_markup_message_id"]);
            if c.reply_keyboard_id!=markup_id{c.reply_keyboard_id=markup_id;c.reply_keyboard=Value::Null;c.reply_keyboard_sender=0;}
            if markup_id>0&&number(&v["last_message"]["id"])==markup_id{
                c.reply_keyboard=v["last_message"]["reply_markup"].clone();c.reply_keyboard_sender=number(&v["last_message"]["sender_id"]["user_id"]);
            }
        }
        c.blocked = !v["block_list"].is_null();
        c.peer_user = number(&v["type"]["user_id"]);
        self.peer_statuses.chat_snapshot(d.id, c.peer_user, v);
        c.supergroup = number(&v["type"]["supergroup_id"]);
        c.basic_group = number(&v["type"]["basic_group_id"]);
        c.verified = self.verified_peers.contains(&(true, c.supergroup))
            || self.verified_peers.contains(&(false, c.peer_user));
        c.permissions = SendRights::permissions(&v["permissions"]);
        // A bot may receive chat metadata for a forwarded source, unrelated
        // user, etc. Only an explicit lookup or a real conversation opts it in.
        c.bot_dialog |=
            self.bot && v["@extra"]["op"] == "bot_lookup" && number(&v["@extra"]["chat"]) == d.id;
        c.outbox = c.outbox.max(number(&v["last_read_outbox_message_id"]));
        c.unread = d.unread;
        c.events=incoming_events;
        c.marked = v["is_marked_as_unread"] == true;
        c.boundary = number(&v["last_read_inbox_message_id"]);
        if c.forum.active == 0 {
            c.last_seen = c.last_seen.max(c.boundary);
        }
        c.tag = time(d.date);
        d.preview = crate::notice::preview(d.id, &d.preview);
        c.real = Some(d);
        if !self.bot{self.folders.archive_chat(idx,&self.chats[idx],archive_face_changed,Some(v["title"].as_str().is_some_and(|s|!s.trim().is_empty())));}
        if let Some(msg) = dialogs::message(&v["last_message"]) {
            self.ingest(msg, false);
        }
    }
    pub fn ingest(&mut self, msg: Message, bump: bool) {
        let Some(&i) = self.ids.get(&msg.chat_id) else {
            return;
        };
        if bump&&self.bot&&!msg.out&&i!=self.active&&self.chats[i].unread==0&&!self.chats[i].marked&&(self.stream||!self.chats[i].events.any()){self.invalidate_unread_projection();}
        let guest = i == self.active && self.discussion_guest(msg.chat_id).is_some();
        let chat = &mut self.chats[i];
        let d = chat.real.as_mut().unwrap();
        let item = line(msg);
        let id = item.data.id;
        if !guest && item.data.date >= d.date {
            d.preview = crate::notice::preview(d.id, &crate::rich::preview_message(&item.data));
            d.date = item.data.date;
            chat.tag = item.time.clone();
        }
        if !chat.forum.accept(&item.data) {
            return;
        }
        let max = if i == self.active {
            if !chat.paging {
                180
            } else {
                usize::MAX
            }
        } else {
            3
        };
        if i == self.active
            && chat.newer
            && !chat.paging
            && chat.recent.last().is_some_and(|r| r.data.id < id)
        {
            return;
        }
        if let Some(prev) = chat.recent.iter_mut().find(|l| l.data.id == id) {
            if prev.data==item.data{return}
            let layout_changed=!same_layout(&prev.data,&item.data);
            *prev = item;
            if i==self.active&&layout_changed{self.history_version=self.history_version.wrapping_add(1);}
        } else {
            if i==self.active{self.history_version=self.history_version.wrapping_add(1);}
            if bump && self.bot && !item.data.out && i != self.active {
                chat.unread = chat.unread.saturating_add(1);
            }
            let pos = chat
                .recent
                .partition_point(|l| (l.data.date, l.data.id) < (item.data.date, item.data.id));
            if i!=self.active{chat.insert_inactive_preview(pos,item);}else{
                chat.recent.insert(pos, item);
                if chat.recent.len() > max {
                    chat.has_more = true;
                    chat.recent.drain(..chat.recent.len() - max);
                }
            }
        }
    }
    pub fn forget_message(&mut self, chat: i64, id: i64) {
        if let Some(i) = self.ids.get(&chat) {
            let c=&mut self.chats[*i];let before=c.recent.len();
            c.recent.retain(|l| l.data.id != id);if *i==self.active&&c.recent.len()!=before{self.history_version=self.history_version.wrapping_add(1);}
            if c.reply_keyboard_id==id {c.reply_keyboard_id=0;c.reply_keyboard_sender=0;c.reply_keyboard=Value::Null;}
        }
    }
    /// Only actual selected-scope geometry changes may restart progressive layout.
    /// Paint-only or unrelated TDLib traffic cannot strand a pending anchor.
    pub(crate) fn history_affects_layout(&self,v:&Value)->bool{
        let Some(c)=self.selected()else{return false};let Some(active)=self.current_id()else{return false};
        let ty=v["@type"].as_str().unwrap_or_default();let cid=number(&v["chat_id"]);
        let related=|id:i64,user:bool|id!=0&&c.recent.iter().any(|r|{
            let m=&r.data;let direct=if user{!Model::author_is_chat(m)&&m.sender==id}else{Model::author_is_chat(m)&&(m.sender==id||m.channel==id)};
            direct||match &m.forwarded{crate::text_data::ForwardOrigin::User(n)=>user&&*n==id,crate::text_data::ForwardOrigin::Chat(n,_)|crate::text_data::ForwardOrigin::Channel(n,_,_)=>!user&&*n==id,_=>false}||user&&m.special.as_ref().is_some_and(|s|s.actors.contains(&id))
        });
        match ty{
            "updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"=>number(&v["message"]["chat_id"])==active&&(scope_accepts_raw(c,&v["message"])||number(&v["old_message_id"])!=0&&self.row(number(&v["old_message_id"])).is_some()),
            "message"=>cid==active&&scope_accepts_raw(c,v),
            "updateDeleteMessages"=>cid==active&&v["from_cache"]!=true&&v["message_ids"].as_array().is_some_and(|ids|c.recent.iter().any(|r|ids.iter().any(|id|number(id)==r.data.id))),
            "updateMessageContent"=>cid==active&&c.recent.iter().any(|r|r.data.id==number(&v["message_id"])),
            "updateMessageEdited"=>cid==active&&c.recent.iter().any(|r|r.data.id==number(&v["message_id"])&&(r.data.edited!=(number(&v["edit_date"])>0)||r.data.format["markup"]!=v["reply_markup"])),
            "updateMessageIsPinned"=>cid==active&&c.recent.iter().any(|r|r.data.id==number(&v["message_id"])&&r.data.pinned!=(v["is_pinned"]==true)),
            "updateMessageInteractionInfo" => cid == active && c.recent.iter().any(|r| {
                let info = &v["interaction_info"];
                r.data.id == number(&v["message_id"]) && (
                    crate::history::reaction_key(&r.data.reactions) != crate::history::reaction_key(&crate::social::counts(info))
                    || (r.data.views > 0) != (number(&info["view_count"]) > 0)
                    || (r.data.channel_post && !r.data.restricted
                        && r.data.comments.is_some() != dialogs::Comments::available(info))
                )
            }),
            "updateUser"=>{let u=&v["user"];let id=number(&u["id"]);related(id,true)&&self.users.get(&id).is_none_or(|old|*old!=dialogs::person(u))},
            "updateChatTitle"=>{(cid==active||related(cid,false))&&self.ids.get(&cid).and_then(|i|self.chats.get(*i)).is_none_or(|c|Some(c.name.as_str())!=v["title"].as_str())},
            "chat"|"updateNewChat"=>{let raw=if ty=="chat"{v}else{&v["chat"]};let id=number(&raw["id"]);(id==active||related(id,false))&&self.ids.get(&id).and_then(|i|self.chats.get(*i)).is_none_or(|c|Some(c.name.as_str())!=raw["title"].as_str())},
            "updatePoll"=>{let id=number(&v["poll"]["id"]);id!=0&&crate::bot_social_data::poll_snapshot(&v["poll"]).is_some_and(|p|c.recent.iter().any(|r|number(&r.data.format["poll"]["id"])==id&&r.data.format["poll"]!=p))},
            "updateChatHasProtectedContent"=>cid==active&&c.private!=(v["has_protected_content"]==true),
            // Rights, receipts and topic counters are paint/compose state; the
            // plan key itself detects actual active topic/filter/privacy changes.
            "updateChatPermissions"|"updateSupergroup"|"updateBasicGroup"|"updateForumTopic"|"updateForumTopicInfo"=>false,
            _=>false,
        }
    }
    pub fn handle(&mut self, v: &Value) {
        if !self.bot{self.folders.count_event(v);}
        let ty=v["@type"].as_str().unwrap_or("");
        let archive_face_changed=match ty{
            "updateChatTitle"|"updateChatHasProtectedContent"=>self.ids.get(&number(&v["chat_id"])).and_then(|i|self.chats.get(*i)).is_some_and(|c|{
                if ty=="updateChatTitle"{c.name!=v["title"].as_str().unwrap_or("Чат")}else{c.private!=(v["has_protected_content"]==true)}
            }),
            _=>false,
        };
        self.handle_inner(v);
        // Only events that can change archive membership, order, name or
        // protection touch the archive projection; ordinary message/file
        // updates do not rebuild or scan the archive.
        if !self.bot&&matches!(ty,"updateChatPosition"|"updateChatAddedToList"|"updateChatRemovedFromList"|"updateChatLastMessage"|"updateChatDraftMessage"|"updateChatTitle"|"updateChatHasProtectedContent"){
            if let Some(&i)=self.ids.get(&number(&v["chat_id"])){self.folders.archive_chat(i,&self.chats[i],archive_face_changed,(ty=="updateChatTitle").then(||v["title"].as_str().is_some_and(|s|!s.trim().is_empty())));}
        }
    }
    fn handle_inner(&mut self, v: &Value) {
        if !matches!(v["@type"].as_str(),Some("message"|"updateNewMessage"|"updateMessageSendFailed"|"updateMessageSendSucceeded"|"updateDeleteMessages"))&&self.history_affects_layout(v){self.history_version=self.history_version.wrapping_add(1);}
        if self.topic_update(v) {
            return;
        }
        let ty = v["@type"].as_str().unwrap_or("");
        let cid = number(&v["chat_id"]);
        match ty {
            "updateChatMessageSender" => {if let Some(&i)=self.ids.get(&cid){self.chats[i].send_as=v["message_sender_id"].clone();}}
            "updateSavedMessagesTopic" => {
                let topic=&v["topic"];let id=number(&topic["id"]);
                if id!=0{if number(&topic["order"])>0{self.group_state.saved.insert(id,serde_json::json!({"id":id,"type":topic["type"],"order":topic["order"],"is_pinned":topic["is_pinned"]}));}else{self.group_state.saved.remove(&id);}}
            }
            "updateChatFolders" if !self.bot => {
                let old = self.folders.active;
                self.folders.update(v);
                if let Some((id,first))=self.folders.restore.take(){
                    if self.folders.choices().iter().any(|f|f.0==id){self.folders.active=id;self.first=first;self.folders.restore_first=Some(first);}
                }else if self.folders.active != old {self.first=0;self.folders.restore_first=None;}
            }
            "updatePoll" => {
                let p=&v["poll"];
                if let Some(p)=crate::bot_social_data::poll_snapshot(p){
                    let pid=number(&p["id"]);
                    for c in &mut self.chats{
                        for row in &mut c.recent{
                            if !row.data.restricted&&number(&row.data.format["poll"]["id"])==pid{row.data.format["poll"]=p.clone();}
                        }
                    }
                }
            }
            "updateConnectionState" => {
                self.connected = v["state"]["@type"] == "connectionStateReady";
            }
            "updateUser" => self.observe_user_identity(&v["user"]),
            "updateSupergroup" | "updateBasicGroup" => {
                let is_super = ty == "updateSupergroup";
                let g = &v[if is_super {
                    "supergroup"
                } else {
                    "basic_group"
                }];
                let key = (is_super, number(&g["id"]));
                if key.1 == 0 {
                    return;
                }
                if is_super { self.update_verification(true, key.1, g); }
                let status = &g["status"];
                if is_super {
                    if status["@type"] == "chatMemberStatusCreator"
                        || status["rights"]["can_manage_topics"] == true
                    {
                        self.managers.insert(key.1);
                    } else {
                        self.managers.remove(&key.1);
                    }
                }
                let rights = match status["@type"].as_str().unwrap_or("") {
                    _ if !is_super && g["is_active"] == false => SendRights::default(),
                    "chatMemberStatusCreator" => SendRights::all(true),
                    "chatMemberStatusAdministrator" => SendRights::all(
                        g["is_channel"] != true || status["rights"]["can_post_messages"] == true,
                    ),
                    "chatMemberStatusRestricted" if status["is_member"] == true => {
                        SendRights::permissions(&status["permissions"])
                    }
                    "chatMemberStatusBanned"
                    | "chatMemberStatusLeft"
                    | "chatMemberStatusRestricted" => SendRights::default(),
                    _ => {
                        self.groups.remove(&key);
                        return;
                    }
                };
                self.groups.insert(key, rights);
            }
            "updateNewChat" => self.chat_update(&v["chat"]),
            "chat" => self.chat_update(v),
            "message"
            | "updateNewMessage"
            | "updateMessageSendFailed"
            | "updateMessageSendSucceeded" => {
                let raw = if ty == "message" { v } else { &v["message"] };
                if raw["scheduling_state"].is_object(){return;}
                if let Some(mut msg) = dialogs::message(raw) {
                    if self.bot
                        && (matches!(ty, "updateNewMessage" | "updateMessageSendSucceeded")
                            || v["@extra"]["op"] == "send")
                    {
                        if let Some(&i) = self.ids.get(&msg.chat_id) {
                            self.chats[i].bot_dialog = true;
                        }
                    }
                    if ty == "updateMessageSendFailed" {
                        msg.failed = true;
                        msg.pending = false;
                    }
                    let old = number(&v["old_message_id"]);
                    if old != 0 {
                        self.forget_message(msg.chat_id, old);
                    }
                    self.ingest(msg, ty == "updateNewMessage");
                }
            }
            "messages" => {
                if let Some(items) = v["messages"].as_array() {
                    for item in items {
                        if let Some(msg) = dialogs::message(item) {
                            self.ingest(msg, false);
                        }
                    }
                }
            }
            "updateDeleteMessages" if v["from_cache"] != true => {
                if let Some(ids) = v["message_ids"].as_array() {
                    for id in ids {
                        self.forget_message(cid, number(id));
                    }
                }
            }
            _ => {
                let Some(&idx) = self.ids.get(&cid) else {
                    return;
                };
                let unread_before=self.chats[idx].unread>0||self.chats[idx].marked||!self.stream&&self.chats[idx].events.any();
                let title_changed=ty=="updateChatTitle"&&self.chats[idx].name!=v["title"].as_str().unwrap_or("Чат");
                let c = &mut self.chats[idx];
                let d = c.real.as_mut().unwrap();
                match ty {
                    "updateChatPhoto" => c.photo = crate::media::avatar(&v["photo"]),
                    "updateChatEmojiStatus" => self.peer_statuses.update_chat(cid, c.peer_user, &v["emoji_status"]),
                    "updateChatAccentColors" => c.accent = v["accent_color_id"].as_u64(),
                    "updateMessageEdited"
                    | "updateMessageIsPinned"
                    | "updateMessageInteractionInfo" => {
                        if ty=="updateMessageEdited"&&number(&v["message_id"])==c.reply_keyboard_id{
                            if v["reply_markup"]["@type"]=="replyMarkupShowKeyboard" {c.reply_keyboard=v["reply_markup"].clone();}
                            else {c.reply_keyboard_id=0;c.reply_keyboard=Value::Null;c.reply_keyboard_sender=0;}
                        }
                        if let Some(row) = c
                            .recent
                            .iter_mut()
                            .find(|r| r.data.id == number(&v["message_id"]))
                        {
                            match ty {
                                "updateMessageEdited" => {
                                    row.data.format["markup"] = v["reply_markup"].clone();
                                    row.data.edited = number(&v["edit_date"]) > 0
                                }
                                "updateMessageIsPinned" => row.data.pinned = v["is_pinned"] == true,
                                _ => {
                                    row.data.views =
                                        number(&v["interaction_info"]["view_count"]).max(0);
                                    if row.data.channel_post && !row.data.restricted {
                                        row.data.comments = dialogs::Comments::parse(&v["interaction_info"]);
                                    }
                                    row.data.reactions =
                                        crate::social::counts(&v["interaction_info"]);
                                    if !row.data.restricted{row.data.format["reactors"]=v["interaction_info"]["reactions"]["can_get_added_reactions"].clone();}
                                }
                            }
                        }
                    }
                    "updateMessageMentionRead"|"updateMessageUnreadReactions"|"updateChatUnreadMentionCount"|"updateChatUnreadReactionCount" => {c.events.update(v);},
                    "updateChatReplyMarkup" => {
                        let msg=&v["reply_markup_message"];
                        c.reply_keyboard_id=number(&msg["id"]);
                        c.reply_keyboard_sender=number(&msg["sender_id"]["user_id"]);
                        c.reply_keyboard=if msg["reply_markup"]["@type"]=="replyMarkupShowKeyboard"{msg["reply_markup"].clone()}else{Value::Null};
                        if c.reply_keyboard.is_null(){c.reply_keyboard_id=0;}
                    }
                    "updateChatTitle" => {
                        c.name = v["title"].as_str().unwrap_or("Чат").to_owned();
                        c.letters = initials(&c.name);
                        d.title = c.name.clone();
                    }
                    "updateChatHasProtectedContent" => {
                        c.private = v["has_protected_content"] == true
                    }
                    "updateChatBlockList" => c.blocked = !v["block_list"].is_null(),
                    "updateChatPermissions" => {
                        c.permissions = SendRights::permissions(&v["permissions"]);
                        d.can_send = dialogs::can_send(&v["permissions"], &d.kind)
                    }
                    "updateChatReadOutbox" => {
                        c.outbox = c.outbox.max(number(&v["last_read_outbox_message_id"]))
                    }
                    "updateChatReadInbox" => {
                        c.unread = number(&v["unread_count"]).max(0) as u32;
                        c.boundary = number(&v["last_read_inbox_message_id"]);
                        if c.forum.active == 0 {
                            c.last_seen = c.last_seen.max(c.boundary);
                        }
                    }
                    "updateChatIsMarkedAsUnread" => c.marked = v["is_marked_as_unread"] == true,
                    "updateChatPosition" if v["position"]["list"]["@type"] == "chatListMain" => {
                        c.positions.change(&v["position"]);
                        d.order = dialogs::order(&v["position"])
                    }
                    "updateChatPosition" => c.positions.change(&v["position"]),
                    "updateChatAddedToList" | "updateChatRemovedFromList" => {
                        c.positions
                            .update_list(&v["chat_list"], ty == "updateChatAddedToList");
                    }
                    "updateChatDraftMessage" => {
                        d.order = dialogs::order(&v["positions"]);
                        c.positions.replace(&v["positions"]);
                    }
                    "updateChatLastMessage" => {
                        c.server_last_message=number(&v["last_message"]["id"]);
                        d.order = dialogs::order(&v["positions"]);
                        c.positions.replace(&v["positions"]);
                        if let Some(last) = dialogs::message(&v["last_message"]) {
                            d.date = last.date;
                            self.ingest(last, false);
                        } else {
                            d.preview.clear();
                            c.tag.clear();
                        }
                    }
                    "updateMessageContent" => {
                        let last = c.recent.last().map(|r| r.data.id);
                        if let Some(row) = c
                            .recent
                            .iter_mut()
                            .find(|l| l.data.id == number(&v["message_id"]))
                        {
                            let (text, plain) = dialogs::content(&v["new_content"]);
                            if row.data.restricted {
                                return;
                            }
                            if last == Some(row.data.id) {
                                d.preview = crate::notice::preview(d.id, &crate::rich::preview_content_for(d.id,row.data.sender,&v["new_content"]));
                            }
                            if v["new_content"]["is_secret"]==true{
                                row.data.restricted=true;
                                row.data.attachment=None;row.data.card=None;row.data.article=None;row.data.comments=None;
                                row.data.format=serde_json::Value::Null;
                                row.data.text="Скрытое одноразовое медиа".into();
                                row.body=row.data.text.clone();row.data.plain=false;
                                if last==Some(row.data.id){d.preview=row.body.clone();}
                                return;
                            }
                            row.data.attachment =
                                crate::media::Attachment::parse(&v["new_content"]).map(Box::new);
                            row.data.article = crate::articles::Preview::parse(&v["new_content"]).map(Box::new);
                            row.data.special = crate::service_messages::describe(&v["new_content"]).map(Box::new);
                            row.data.card=crate::media_card::Card::parse(&v["new_content"]).map(Box::new);
                            let reactors=row.data.format["reactors"].clone();
                            row.data.format =
                                crate::rich::source(&v["new_content"], &row.data.format["markup"]);
                            row.data.format["reactors"]=reactors;
                            row.body = text.clone();
                            row.data.text = text;
                            row.data.plain = plain;
                        }
                    }
                    _ => {}
                }
                let unread_after=self.chats[idx].unread>0||self.chats[idx].marked||!self.stream&&self.chats[idx].events.any();
                if unread_before!=unread_after{self.invalidate_unread_projection();}
                if title_changed&&!self.query.is_empty(){self.invalidate_chat_filter();}
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn authors_are_separate_from_message_content() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(
            &json!({"@type":"chat","id":-5,"title":"Группа","type":{"@type":"chatTypeBasicGroup"}}),
        );
        m.handle(&json!({"@type":"message","id":2,"chat_id":-5,"sender_id":{"@type":"messageSenderUser","user_id":42},
        "sender_tag":"Модератор","content":{"@type":"messageText","text":{"text":"Привет"}}}));
        m.handle(
            &json!({"@type":"updateUser","user":{"id":42,"first_name":"Саша","accent_color_id":5,
        "profile_photo":{"small":{"id":567}}}}),
        );
        let row = &m.chats[0].recent[0];
        assert_eq!(row.body, "Привет");
        assert_eq!(row.data.sender_tag, "Модератор");
        assert_eq!(m.author(&row.data), "Саша");
        assert_eq!(m.author_photo(&row.data).unwrap().id, 567);
        assert_eq!(m.author_color(&row.data), 0x79baff);
        m.handle(
            &json!({"@type":"updateMessageContent","chat_id":-5,"message_id":2,
            "new_content":{"@type":"messageText","text":{"text":"Правка"}}}),
        );
        assert_eq!(m.chats[0].recent[0].body, "Правка");
        m.handle(&json!({"@type":"updateUser","user":{"id":42,"first_name":"Александр"}}));
        assert!(m.author_photo(&m.chats[0].recent[0].data).is_none());
    }

    #[test]
    fn chat_sender_is_not_real_user_and_explicit_signed_post_uses_visible_user(){
        let mut m=Model::login("Тест",false,0);
        m.handle(&json!({"@type":"chat","id":-5,"title":"Группа","type":{"@type":"chatTypeSupergroup"},"photo":{"small":{"id":4}}}));
        m.users.insert(-5,"Не тот автор".into());
        let msg=dialogs::message(&json!({"id":9,"chat_id":-5,"sender_id":{"@type":"messageSenderChat","chat_id":-5},"is_outgoing":true,"author_signature":"администратор","content":{"@type":"messageText","text":{"text":"Тест"}}})).unwrap();
        assert_eq!(m.author(&msg),"Группа");assert_eq!(m.author_photo(&msg).unwrap().id,4);assert!(Model::author_is_chat(&msg));assert!(!m.author_is_channel(&msg));
        m.users.insert(7,"Видимый автор".into());
        let post=dialogs::message(&json!({"id":10,"chat_id":-9,"sender_id":{"@type":"messageSenderUser","user_id":7},"is_channel_post":true,"content":{"@type":"messageText","text":{"text":"Пост"}}})).unwrap();
        assert_eq!(m.author(&post),"Видимый автор");assert!(!Model::author_is_chat(&post));assert!(m.author_is_channel(&post));
    }
    #[test]
    fn channel_in_discussion_uses_its_own_name_avatar_and_view_count() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(
            &json!({"@type":"chat","id":-5,"title":"Чат","type":{"@type":"chatTypeSupergroup"}}),
        );
        m.handle(
            &json!({"@type":"chat","id":-99,"title":"Новости","photo":{"small":{"id":7}},
        "type":{"@type":"chatTypeSupergroup","is_channel":true}}),
        );
        let mut msg = json!({"@type":"message","id":4,"chat_id":-5,
            "sender_id":{"@type":"messageSenderChat","chat_id":-99},
            "forward_info":{"origin":{"@type":"messageOriginChannel","chat_id":-99,"author_signature":"А."},"source":{"chat_id":-99}},
            "interaction_info":{"view_count":19}});
        m.handle(&msg);
        let post = &m.chats[0].recent[0].data;
        assert_eq!(post.signature, "А.");
        assert_eq!(post.channel, -99);
        assert_eq!(m.author(post), "Новости");
        assert_eq!(m.author_photo(post).unwrap().id, 7);
        assert_eq!(post.views, 19);
        m.handle(&json!({"@type":"updateMessageInteractionInfo","chat_id":-5,"message_id":4,"interaction_info":{"view_count":27}}));
        assert_eq!(m.chats[0].recent[0].data.views, 27);
        msg["sender_id"] = json!({"@type":"messageSenderUser","user_id":43});
        msg["forward_info"]["source"] = Value::Null;
        assert_eq!(dialogs::message(&msg).unwrap().channel, 0);
    }
    #[test]
    fn foreign_reactions_initial_updates_clear_in_private_group_channel(){
        let mut m=Model::login("fixture",false,0);
        let fixtures=[(71,json!({"@type":"chatTypePrivate","user_id":71})),(-72,json!({"@type":"chatTypeBasicGroup","basic_group_id":72})),(-73,json!({"@type":"chatTypeSupergroup","supergroup_id":73,"is_channel":true}))];
        let info=|n:i64|json!({"view_count":4,"reactions":{"reactions":[{"type":{"@type":"reactionTypeEmoji","emoji":"❤️"},"total_count":n,"is_chosen":false}],"can_get_added_reactions":true}});
        for (chat,kind) in fixtures {m.handle(&json!({"@type":"chat","id":chat,"type":kind,"title":"fixture"}));let id=1048576;let i=m.ids[&chat];m.handle(&json!({"@type":"message","id":id,"chat_id":chat,"date":1,"is_outgoing":false,"interaction_info":info(3),"content":{"@type":"messageText","text":{"text":"fixture"}}}));assert_eq!(m.chats[i].recent[0].data.reactions,vec![("❤️".into(),3,false)]);m.handle(&json!({"@type":"updateMessageInteractionInfo","chat_id":chat,"message_id":id,"interaction_info":info(17)}));assert_eq!(m.chats[i].recent[0].data.reactions,vec![("❤️".into(),17,false)]);m.handle(&json!({"@type":"updateMessageInteractionInfo","chat_id":chat,"message_id":id,"interaction_info":{"view_count":5,"reactions":null}}));assert!(m.chats[i].recent[0].data.reactions.is_empty());}
    }
    #[test]
    fn bot_lists_requested_chats_and_conversations_only() {
        let mut m = Model::login("Бот", true, 0);
        m.ready = true;
        m.me = 18;
        m.handle(
            &json!({"@type":"chat","id":13,"type":{"@type":"chatTypePrivate","user_id":13},
            "@extra":{"op":"bot_lookup","chat":13}}),
        );
        m.handle(
            &json!({"@type":"updateNewChat","chat":{"id":17,"title":"Контекст",
            "type":{"@type":"chatTypePrivate","user_id":17},
            "positions":[{"list":{"@type":"chatListMain"},"order":"9"}],
            "last_message":{"chat_id":17,"id":80,"date":1234,"content":{"@type":"messageText"}}}}),
        );
        m.sort_live();
        assert_eq!(m.order, vec![m.ids[&13]]);
        m.handle(
            &json!({"@type":"updateNewMessage","message":{"id":81,"chat_id":17,
            "date":1235,"content":{"@type":"messagePhoto"}}}),
        );
        m.sort_live();
        assert!(m.order.contains(&m.ids[&17]));
    }

    #[test]
    fn group_media_rights_follow_member_status_and_chat_permissions() {
        let mut m = Model::login("Тест", false, 0);
        m.ready = true;
        m.handle(
            &json!({"@type":"chat","id":-5,"type":{"@type":"chatTypeSupergroup","supergroup_id":5},
            "permissions":{"can_send_basic_messages":true,"can_send_photos":true}}),
        );
        m.choose(0, String::new());
        assert!(m.can_attach(true) && !m.can_attach(false));
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":5,
            "status":{"@type":"chatMemberStatusRestricted","is_member":true,
            "permissions":{"can_send_documents":true}}}}));
        assert!(m.can_write() && !m.may_send(0));
        assert!(!m.can_attach(true) && m.can_attach(false));
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":5,
            "status":{"@type":"chatMemberStatusMember"}}}));
        m.handle(&json!({"@type":"updateChatPermissions","chat_id":-5,
            "permissions":{"can_send_basic_messages":true}}));
        assert!(m.may_send(0) && !m.can_attach(false) && !m.can_attach(true));
        m.handle(&json!({"@type":"updateBasicGroup","basic_group":{"id":5,
            "status":{"@type":"chatMemberStatusCreator"}}}));
        assert!(!m.can_attach(true));
    }
    #[test]
    fn updates_reconcile_without_duplicates() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(&json!({"@type":"updateNewChat","chat":{"id":42,"title":"А","type":{"@type":"chatTypePrivate","user_id":42},"positions":[{"list":{"@type":"chatListMain"},"order":"99"}]}}));
        m.sort_live();
        assert!(m.order.is_empty());
        m.ready = true;
        m.sort_live();
        assert_eq!(m.order, vec![0]);
        m.choose(0, String::new());
        let mut msg = json!({"@type":"message","id":13,"chat_id":42,"content":{"@type":"messageText","text":{"text":"привет"}}});
        m.handle(&msg);
        m.handle(&msg);
        assert_eq!(m.messages(0).count(), 1);
        msg["id"] = json!(14);
        m.handle(&json!({"@type":"updateMessageSendSucceeded","old_message_id":13,"message":msg}));
        assert_eq!(m.chats[0].recent[0].data.id, 14);
        m.handle(&json!({"@type":"updateDeleteMessages","chat_id":42,"message_ids":[14]}));
        assert_eq!(m.messages(0).count(), 0);
    }
}

#[cfg(test)]mod dirty_layout_tests{use super::*;#[test]fn paint_only_counts_do_not_change_layout(){let mut a=Message{id:1,chat_id:5,views:1,reactions:vec![("👍".into(),2,false)],text:"A".into(),..Default::default()};let mut b=a.clone();b.views=30;b.reactions[0].1=100;b.reactions[0].2=true;assert!(same_layout(&a,&b));b.reactions.clear();assert!(!same_layout(&a,&b));a.reactions.clear();assert!(same_layout(&a,&b));b.text="B".into();assert!(!same_layout(&a,&b));}}
