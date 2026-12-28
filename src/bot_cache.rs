//! Bounded, per-profile history of messages actually received by a bot.
//! No fetching or resurrecting deleted/protected/ephemeral messages.
use crate::live::number;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Key = (i64, i64);
type Age = (i64, Key);
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ROWS: usize = 2048;
const MAX_ROW: usize = 64 * 1024;
const TTL: i64 = 7 * 86400;

struct Entry {
    revision: u64,
    message: Value,
    bytes: usize,
    date: i64,
}
#[derive(Default)]
pub struct BotCache {
    // Replacing, pruning or evicting any row advances the search watermark.
    revision: u64,
    rows: BTreeMap<Key, Entry>,
    by_age: BTreeSet<Age>,
    // Only keep blocked chat IDs with actual updates; in unusual workloads the
    // caller also checks live chat metadata for every inserted message.
    protected: BTreeSet<i64>,
    auto_delete: BTreeSet<i64>,
    before_restore_removed: BTreeSet<Key>,
    before_restore_chats: BTreeSet<i64>,
    restored: bool,
    skip_disk: bool,
    disabled: bool,
    bytes: usize,
    pub dirty: bool,
}
pub fn cutoff() -> i64 {
    now() - TTL
}
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn key(v: &Value) -> Key {
    (number(&v["chat_id"]), number(&v["id"]))
}
fn eligible(v: &Value, min: i64) -> bool {
    v["@type"] == "message"
        && key(v).0 != 0
        && key(v).1 > 0
        && number(&v["date"]) >= min
        && v["sending_state"].is_null()
        && v["can_be_saved"] == true
        && v["self_destruct_type"].is_null()
        && v["ephemeral_content"].is_null()
        && v["content"]["is_secret"] != true
        && v["restriction_info"]["restriction_reason"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .is_empty()
        && v["auto_delete_in"].as_f64().unwrap_or_default() <= 0.0
        && v["self_destruct_in"].as_f64().unwrap_or_default() <= 0.0
        && v["content"].is_object()
}
impl BotCache {
    pub fn range(
        &self,
        bounds: std::ops::RangeInclusive<Key>,
    ) -> impl DoubleEndedIterator<Item = (&Key, &Value)> {
        self.rows
            .range(bounds)
            .map(|(key, entry)| (key, &entry.message))
    }
    pub fn chats(&self) -> impl Iterator<Item = i64> + '_ {
        self.rows.keys().map(|k| k.0)
    }
    pub(crate) fn revision(&self) -> u64 { self.revision }

    pub(crate) fn unchanged(&self, key: Key, watermark: u64) -> bool {
        !self.is_protected(key.0) && self.rows.get(&key).is_some_and(|e| e.revision <= watermark)
    }

    pub fn clear(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.rows.clear();
        self.by_age.clear();
        self.bytes = 0;
        self.disabled = true;
        self.before_restore_removed.clear();
        self.before_restore_chats.clear();
        self.dirty = true;
    }
    fn remove(&mut self, k: Key) -> bool {
        if let Some(entry) = self.rows.remove(&k) {
            self.revision = self.revision.wrapping_add(1);
            self.by_age.remove(&(entry.date, k));
            self.bytes -= entry.bytes;
            self.dirty = true;
            return true;
        }
        false
    }
    pub fn clear_chat(&mut self, chat: i64) -> bool {
        if !self.restored {
            self.before_restore_chats.insert(chat);
            if self.before_restore_chats.len() > MAX_ROWS {
                self.before_restore_chats.clear();
                self.skip_disk = true;
            }
        }
        let keys: Vec<_> = self
            .rows
            .range((chat, i64::MIN)..=(chat, i64::MAX))
            .map(|(k, _)| *k)
            .collect();
        let changed = !keys.is_empty();
        for k in keys {
            self.remove(k);
        }
        changed
    }
    pub fn prune(&mut self, min: i64) {
        while let Some(&(date, k)) = self.by_age.first() {
            if date >= min && self.rows.len() <= MAX_ROWS && self.bytes <= MAX_BYTES {
                break;
            }
            self.remove(k);
        }
    }
    // Returns true if an existing cache row has been revoked, meaning the
    // disk copy should be rewritten promptly rather than at the next timer.
    fn insert(&mut self, mut msg: Value, min: i64) -> bool {
        let k = key(&msg);
        let date = number(&msg["date"]);
        let prior = self.rows.get(&k).filter(|e| {
            e.message["content"] == msg["content"] && e.message["sender_id"] == msg["sender_id"]
                && e.date == date
        }).map(|e| e.revision);
        if self.is_protected(k.0) || !eligible(&msg, min) {
            return self.remove(k);
        }
        // Response routing data and quoted content from another chat need
        // not enter persistent history, since their protection is unknown.
        if let Some(obj) = msg.as_object_mut() {
            obj.remove("@extra");
        }
        if let Some(reply) = msg.get_mut("reply_to").and_then(Value::as_object_mut) {
            reply.remove("content");
            reply.remove("quote");
        }
        // History refreshes and repeated last-message updates often carry
        // exactly the same payload. Keep both the watermark and file stable.
        if self.rows.get(&k).is_some_and(|entry|entry.message==msg) {
            return false;
        }
        let existed = self.remove(k);
        let bytes = match serde_json::to_vec(&msg) {
            Ok(raw) if raw.len() <= MAX_ROW => raw.len() + 1,
            _ => return existed,
        };
        let revision = prior.unwrap_or(self.revision);
        self.rows.insert(k, Entry { revision, message: msg, bytes, date });
        self.by_age.insert((date, k));
        self.bytes += bytes;
        self.dirty = true;
        self.prune(min);
        false
    }
    fn chat_protection(&mut self, chat: i64, restricted: bool) -> bool {
        if chat == 0 {
            return false;
        }
        if restricted {
            self.protected.insert(chat);
            if self.protected.len() + self.auto_delete.len() > 8192 {
                self.clear();
                self.protected.clear();
                self.auto_delete.clear();
                return true;
            }
            self.clear_chat(chat)
        } else {
            self.protected.remove(&chat);
            false
        }
    }
    pub fn is_protected(&self, chat: i64) -> bool {
        self.disabled || self.protected.contains(&chat) || self.auto_delete.contains(&chat)
    }
    pub fn event(&mut self, v: &Value, min: i64) -> bool {
        if self.disabled { return false; }
        let chat = number(&v["chat_id"]);
        let typ = v["@type"].as_str().unwrap_or_default();
        let k = (chat, number(&v["message_id"]));
        match typ {
            "updateNewMessage" | "updateMessageSendSucceeded" | "message" => {
                let msg = if typ == "message" { v } else { &v["message"] };
                let removed = self.remove((key(msg).0, number(&v["old_message_id"])));
                self.insert(msg.clone(), min) || removed
            }
            "updateMessageSendFailed" => {
                let msg = &v["message"];
                self.remove((key(msg).0, number(&v["old_message_id"])))
            }
            "updateDeleteMessages" if v["from_cache"] != true => {
                let mut changed = false;
                for id in v["message_ids"].as_array().into_iter().flatten() {
                    let key = (chat, number(id));
                    if !self.restored {
                        self.before_restore_removed.insert(key);
                        if self.before_restore_removed.len() > MAX_ROWS {
                            self.skip_disk = true;
                            self.before_restore_removed.clear();
                        }
                    }
                    changed |= self.remove(key);
                }
                changed
            }
            "updateChatHasProtectedContent" => {
                self.chat_protection(chat, v["has_protected_content"] != false)
            }
            "updateChatMessageAutoDeleteTime" => {
                if number(&v["message_auto_delete_time"]) > 0 {
                    self.auto_delete.insert(chat);
                    if self.protected.len() + self.auto_delete.len() > 8192 {
                        self.clear();
                        self.protected.clear();
                        self.auto_delete.clear();
                        return true;
                    }
                    self.clear_chat(chat)
                } else {
                    self.auto_delete.remove(&chat);
                    false
                }
            }
            "chat" | "updateNewChat" => {
                let c = if typ == "chat" { v } else { &v["chat"] };
                let id = number(&c["id"]);
                let blocked = c["type"]["@type"] == "chatTypeSecret"
                    || c["has_protected_content"] != false;
                let purged = if number(&c["message_auto_delete_time"]) > 0 {
                    self.auto_delete.insert(id);
                    if self.protected.len() + self.auto_delete.len() > 8192 {
                        self.clear();
                        self.protected.clear();
                        self.auto_delete.clear();
                        return true;
                    }
                    self.clear_chat(id)
                } else {
                    self.auto_delete.remove(&id);
                    false
                };
                self.chat_protection(id, blocked) || purged
            }
            "updateChatLastMessage" => {
                if v["last_message"].is_null() {
                    // An empty last_message can mean TDLib has no local history
                    // for this bot; do not treat it as a deletion event.
                    false
                } else if self.rows.contains_key(&key(&v["last_message"])) {
                    self.insert(v["last_message"].clone(), min)
                } else {
                    false
                }
            }
            "updatePoll" => {
                let poll = &v["poll"];
                let pid=number(&poll["id"]);
                if pid==0{return false}
                let rows=self.rows.values().filter(|e|number(&e.message["content"]["poll"]["id"])==pid)
                    .map(|e|e.message.clone()).collect::<Vec<_>>();
                let mut revoked=false;
                for mut message in rows{
                    message["content"]["poll"]=poll.clone();
                    revoked|=self.insert(message,min);
                }
                revoked
            }
            "updateMessageContent" | "updateMessageEdited" | "updateMessageIsPinned"
            | "updateMessageInteractionInfo" => {
                let Some(mut message) = self.rows.get(&k).map(|e| e.message.clone()) else {
                    // A change arrived before the disk cache. Without the
                    // complete message we cannot safely reconstruct the row.
                    if !self.restored {
                        self.before_restore_removed.insert(k);
                        if self.before_restore_removed.len() > MAX_ROWS {
                            self.skip_disk = true;
                            self.before_restore_removed.clear();
                        }
                    }
                    return false;
                };
                match typ {
                    "updateMessageContent" => message["content"] = v["new_content"].clone(),
                    "updateMessageEdited" => {
                        message["edit_date"] = v["edit_date"].clone();
                        message["reply_markup"] = v["reply_markup"].clone();
                    }
                    "updateMessageIsPinned" => message["is_pinned"] = v["is_pinned"].clone(),
                    _ => message["interaction_info"] = v["interaction_info"].clone(),
                }
                self.insert(message, min)
            }
            _ => false,
        }
    }
    pub fn restore(&mut self, data: &Value, min: i64) {
        let rows = data.as_array().or_else(|| data["rows"].as_array());
        for msg in rows.into_iter().flatten() {
            let k = key(msg);
            // Live updates arriving before getMe take precedence over disk.
            if !self.disabled && !self.skip_disk && !self.before_restore_removed.contains(&k)
                && !self.before_restore_chats.contains(&k.0) && !self.rows.contains_key(&k) {
                self.insert(msg.clone(), min);
            }
        }
        self.restored = true;
        self.before_restore_chats.clear();
        self.before_restore_removed.clear();
        self.prune(min);
        self.dirty = data["version"] != 1 || rows.is_none_or(|rows| {
            rows.len()!=self.rows.len() || rows.iter().zip(self.rows.values()).any(|(a,b)|*a!=b.message)
        });
    }
    pub fn snapshot(&self) -> Value {
        json!({"version":1,"rows": self.rows.values().map(|e| &e.message).collect::<Vec<_>>()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn msg(chat: i64, id: i64, date: i64, text: &str) -> Value {
        json!({"@type":"message","chat_id":chat,"id":id,"date":date,"can_be_saved":true,
            "content":{"@type":"messageText","text":{"text":text}}})
    }
    #[test]
    fn unchanged_bot_history_does_not_schedule_a_rewrite(){
        let mut c = BotCache::default();
        let row=msg(1,1,100,"hi");
        c.restore(&json!({"version":1,"rows":[row]}),0);
        assert!(!c.dirty);
        let mut response=row;
        response["@extra"]=json!("reload");
        c.event(&response,0);
        assert!(!c.dirty);
        c.event(&msg(1,1,100,"new"),0);
        assert!(c.dirty);
    }
    #[test]
    fn count_bytes_and_ttl_are_bounded_on_insert_and_restore() {
        let mut c = BotCache::default();
        for id in 1..=2500 {
            c.insert(msg(1,id,100+id,"hello"),100);
        }
        assert_eq!(c.rows.len(), MAX_ROWS);
        assert!(c.rows.keys().all(|k| k.1 > 452));
        let big = "x".repeat(60 * 1024);
        for id in 2501..=2700 {
            c.insert(msg(1,id,100+id,&big),100);
        }
        assert!(c.bytes <= MAX_BYTES);
        assert!(c.rows.len() < 100);
        let restored = c.snapshot();
        assert!(serde_json::to_vec(&restored).unwrap().len() <= MAX_BYTES + 32);
        let mut d = BotCache::default();
        d.restore(&restored, 2791);
        assert!(d.rows.values().all(|e| e.date >= 2791));
        assert!(d.bytes <= MAX_BYTES);
        assert_eq!(d.by_age.len(),d.rows.len());
    }
    #[test]
    fn updates_revoke_protection_and_count_actual_replacement_bytes() {
        let mut c = BotCache::default();
        c.event(&msg(1,1,100,"hi"),0);
        let bytes = c.bytes;
        c.event(&json!({"@type":"updateMessageContent","chat_id":1,"message_id":1,"new_content":{"@type":"messageText","text":{"text":"longer"}}}),0);
        assert!(c.bytes > bytes);
        assert!(c.event(&json!({"@type":"updateMessageContent","chat_id":1,"message_id":1,"new_content":{"@type":"messagePhoto","is_secret":true}}),0));
        assert_eq!(c.bytes,0);
        c.event(&msg(1,1,100,"hi"),0);
        c.event(&msg(2,1,100,"other"),0);
        assert!(c.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":1,"has_protected_content":true}),0));
        c.event(&msg(1,2,100,"do not store"),0);
        assert_eq!(c.rows.len(),1);
        assert!(c.event(&json!({"@type":"updateDeleteMessages","chat_id":2,"message_ids":[1],"from_cache":false}),0));
        assert!(c.rows.is_empty());
        assert_eq!(c.bytes,0);
    }
    #[test]
    fn restore_does_not_overwrite_newer_live_content_or_import_restricted() {
        let mut c = BotCache::default();
        c.event(&msg(1,1,100,"new"),0);
        let mut protected = msg(1,2,100,"private");
        protected["can_be_saved"] = json!(false);
        let mut expiring = msg(1,3,100,"expires");
        expiring["auto_delete_in"] = json!(60.0);
        c.restore(&json!([msg(1,1,100,"old"),protected,expiring]),0);
        assert_eq!(c.rows.len(),1);
        assert_eq!(c.rows[&(1,1)].message["content"]["text"]["text"],"new");
    }
    #[test]
    fn prelogin_delete_and_protection_events_prevent_stale_restore() {
        let mut c = BotCache::default();
        c.event(&json!({"@type":"updateDeleteMessages","chat_id":1,"message_ids":[1],"from_cache":false}),0);
        c.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":2,"has_protected_content":true}),0);
        c.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":2,"has_protected_content":false}),0);
        c.restore(&json!([msg(1,1,100,"deleted"),msg(2,1,100,"was protected"),msg(3,1,100,"ok")]),0);
        assert_eq!(c.rows.len(),1);
        assert!(c.rows.contains_key(&(3,1)));
        assert_eq!(c.bytes,c.rows.values().map(|e|e.bytes).sum::<usize>());
    }

}
