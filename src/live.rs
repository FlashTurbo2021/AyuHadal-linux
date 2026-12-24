//! The UI keeps only bounded slices of TDLib's local history.
use crate::{
    dialogs::{self, Message, SendRights},
    model::*,
};
use serde_json::Value;
use std::mem::zeroed;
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
    s.split_whitespace()
        .filter_map(|s| s.chars().next())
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
impl Model {
    pub fn sort_live(&mut self) {
        if self.demo {
            return;
        }
        if !self.ready {
            if !self.order.is_empty(){self.order.clear();self.invalidate_chat_filter();}
            return;
        }
        let mut next_order:Vec<usize> = (0..self.chats.len())
            .filter(|&i| {
                self.chats[i].real.as_ref().is_some_and(|d| {
                    d.kind != "secret"
                        && if self.bot {
                            self.chats[i].bot_dialog && d.id != self.me
                        } else {
                            self.chats[i].list_order(self.folders.active) > 0
                                || (self.folders.active == 0
                                    && d.kind == "saved"
                                    && !self.chats[i].archived())
                        }
                })
            })
            .collect();
        next_order.sort_by_key(|&i| {
            let d = self.chats[i].real.as_ref().unwrap();
            let key = if self.bot {
                (d.order, d.date)
            } else {
                (self.chats[i].list_order(self.folders.active), d.id)
            };
            std::cmp::Reverse(key)
        });
        if self.order!=next_order{self.order=next_order;self.invalidate_chat_filter();}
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
        if self.chats[idx].name!=d.title||self.chats[idx].unread!=d.unread||
            self.chats[idx].events.any()!=incoming_events.any()||self.chats[idx].marked!=(v["is_marked_as_unread"]==true){
            self.invalidate_chat_filter();
        }
        let c = &mut self.chats[idx];
        c.send_as=v["message_sender_id"].clone();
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
        c.supergroup = number(&v["type"]["supergroup_id"]);
        c.basic_group = number(&v["type"]["basic_group_id"]);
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
        c.tag = time(d.date);
        d.preview = crate::notice::preview(d.id, &d.preview);
        c.real = Some(d);
        if let Some(msg) = dialogs::message(&v["last_message"]) {
            self.ingest(msg, false);
        }
    }
    pub fn ingest(&mut self, msg: Message, bump: bool) {
        self.history_version=self.history_version.wrapping_add(1);
        let Some(&i) = self.ids.get(&msg.chat_id) else {
            return;
        };
        if bump&&self.bot&&!msg.out&&i!=self.active{self.invalidate_chat_filter();}
        let chat = &mut self.chats[i];
        let d = chat.real.as_mut().unwrap();
        let item = line(msg);
        let id = item.data.id;
        if item.data.date >= d.date {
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
            *prev = item;
        } else {
            if bump && self.bot && !item.data.out && i != self.active {
                chat.unread = chat.unread.saturating_add(1);
            }
            let pos = chat
                .recent
                .partition_point(|l| (l.data.date, l.data.id) < (item.data.date, item.data.id));
            chat.recent.insert(pos, item);
            if chat.recent.len() > max {
                chat.has_more = true;
                chat.recent.drain(..chat.recent.len() - max);
            }
        }
    }
    pub fn forget_message(&mut self, chat: i64, id: i64) {
        self.history_version=self.history_version.wrapping_add(1);
        if let Some(i) = self.ids.get(&chat) {
            let c=&mut self.chats[*i];
            c.recent.retain(|l| l.data.id != id);
            if c.reply_keyboard_id==id {c.reply_keyboard_id=0;c.reply_keyboard_sender=0;c.reply_keyboard=Value::Null;}
        }
    }
    pub fn handle(&mut self, v: &Value) {
        if matches!(v["@type"].as_str(),Some("updateChatTitle"|"updateChatReadInbox"|"updateChatIsMarkedAsUnread"|"updateMessageMentionRead"|"updateMessageUnreadReactions"|"updateChatUnreadMentionCount"|"updateChatUnreadReactionCount")){
            self.invalidate_chat_filter();
        }

        if !matches!(v["@type"].as_str(),Some("updateFile"|"updateUserStatus"|"updateChatAction")){self.history_version=self.history_version.wrapping_add(1);}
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
            "updateUser" => {
                let u = &v["user"];
                let id = number(&u["id"]);
                if id > 0 {
                    self.users.insert(id, dialogs::person(u));
                    if u["type"]["@type"]=="userTypeBot"{self.bot_users.insert(id);}else{self.bot_users.remove(&id);}
                    if u["is_premium"]==true{self.premium_users.insert(id);}else{self.premium_users.remove(&id);}

                    if let Some(photo) = crate::media::avatar(&u["profile_photo"]) {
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
            }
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
                let c = &mut self.chats[idx];
                let d = c.real.as_mut().unwrap();
                match ty {
                    "updateChatPhoto" => c.photo = crate::media::avatar(&v["photo"]),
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
                                row.data.attachment=None;row.data.card=None;row.data.article=None;
                                row.data.format=serde_json::Value::Null;
                                row.data.text="Скрытое одноразовое медиа".into();
                                row.body=row.data.text.clone();row.data.plain=false;
                                if last==Some(row.data.id){d.preview=row.body.clone();}
                                return;
                            }
                            row.data.attachment =
                                crate::media::Attachment::parse(&v["new_content"]);
                            row.data.article = crate::articles::Preview::parse(&v["new_content"]);
                            row.data.special = crate::service_messages::describe(&v["new_content"]);
                            row.data.card=crate::media_card::Card::parse(&v["new_content"]);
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
