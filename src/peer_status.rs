//! Emoji status metadata belongs to one signed-in model. Image data remains
//! in the existing custom emoji cache shared by the picker and messages.
use super::{Chat, Model, HEAD};
use crate::{date_ui::now, gdi::Pen, App};
use serde_json::Value;
use std::{cell::Cell, collections::{HashMap, HashSet}};
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, RectVisible};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct EmojiStatus {
    pub(crate) id: i64,
    pub(crate) until: i64,
}

impl EmojiStatus {
    fn parse(raw: &Value) -> Option<Self> {
        let id = crate::contacts::status_custom(raw);
        if id == 0 { return None }
        let until = match raw.get("expiration_date") {
            None => 0,
            Some(v) => v.as_i64().or_else(|| v.as_str()?.parse().ok())?,
        };
        (0..=i32::MAX as i64).contains(&until).then_some(Self { id, until })
    }

    fn active(self, timestamp: i64) -> bool {
        self.until == 0 || timestamp < self.until
    }

    fn active_now(self) -> bool {
        self.until == 0 || self.active(now())
    }

    pub(crate) fn current(raw: &Value) -> Option<Self> {
        Self::parse(raw).filter(|s| s.active_now())
    }
}

#[derive(Default)]
pub(crate) struct Statuses {
    // TDLib private chats represent the same status as the corresponding
    // user. A single slot lets either updateUser or updateChatEmojiStatus
    // remove it without revealing an older copy from the other source.
    users: HashMap<i64, EmojiStatus>,
    unavailable: HashSet<i64>,
    chats: HashMap<i64, EmojiStatus>,
    next_expiry: Cell<i64>,
}

impl Statuses {
    fn set(map: &mut HashMap<i64, EmojiStatus>, id: i64, raw: &Value) {
        if let Some(value) = EmojiStatus::current(raw) {
            map.insert(id, value);
        } else {
            map.remove(&id);
        }
    }

    pub(crate) fn update_user(&mut self, user: i64, raw: &Value, available: bool) {
        if available {
            self.unavailable.remove(&user);
            Self::set(&mut self.users, user, raw);
        } else {
            self.unavailable.insert(user);
            self.users.remove(&user);
        }
    }

    pub(crate) fn update_chat(&mut self, chat: i64, user: i64, raw: &Value) {
        if user > 0 {
            if !self.unavailable.contains(&user) {
                Self::set(&mut self.users, user, raw);
            }
        } else {
            Self::set(&mut self.chats, chat, raw);
        }
    }

    pub(crate) fn chat_snapshot(&mut self, chat: i64, user: i64, raw: &Value) {
        // A private chat snapshot can lack its user's emoji status. The
        // user object arrives separately. Explicit status updates still clear it.
        if user <= 0 || raw.get("emoji_status").is_some() {
            self.update_chat(chat, user, &raw["emoji_status"]);
        }
    }

    pub(crate) fn user(&self, user: i64) -> Option<EmojiStatus> {
        self.users.get(&user).copied()
    }

    pub(crate) fn chat(&self, c: &Chat) -> Option<EmojiStatus> {
        let d = c.real.as_ref()?;
        if c.blocked || matches!(d.kind.as_str(), "saved" | "secret") { return None }
        if c.peer_user > 0 {
            self.user(c.peer_user)
        } else {
            self.chats.get(&d.id).copied()
        }
    }

    // A single deadline covers all visible surfaces. Repainters arm the next
    // deadline on demand, so a timer tick never walks the chat list.
    fn track(&self, until: i64) {
        let first = self.next_expiry.get();
        if until > 0 && (first == 0 || until < first) {
            self.next_expiry.set(until);
        }
    }

    fn due(&self, timestamp: i64) -> bool {
        let first = self.next_expiry.get();
        if first == 0 || timestamp < first { return false }
        self.next_expiry.set(0);
        true
    }
}

impl Model {
    pub(crate) fn chat_status(&self, c: &Chat) -> Option<EmojiStatus> {
        if self.stream || self.demo || !self.ready { return None }
        self.peer_statuses.chat(c).filter(|s| s.active_now())
    }

    pub(crate) fn user_status(&self, user: i64) -> Option<EmojiStatus> {
        if self.stream || self.demo || !self.ready { return None }
        if self.author_chat(user).is_some_and(|c| c.blocked) { return None }
        self.peer_statuses.user(user).filter(|s| s.active_now())
    }
}

impl App {
    pub(crate) fn identity_visible(&self, m: &Model) -> bool {
        m.ready && !m.demo && !m.stream && !self.locked.get()
            && !self.banner.session_locked.get() && !self.account_ui.worker_failed.get()
    }

    pub(crate) fn emoji_status_for(&self, m: &Model, c: &Chat) -> Option<EmojiStatus> {
        let status = m.chat_status(c)?;
        (self.identity_visible(m) && self.preferences.get().effective_thumbnails()).then_some(status)
    }

    pub(crate) unsafe fn draw_emoji_status(
        &self, p: &Pen, m: &Model, status: EmojiStatus, rect: [i32; 4], bg: u32,
    ) {
        let [x, y, w, h] = rect;
        if !self.identity_visible(m) || !self.preferences.get().effective_thumbnails()
            || w < 1 || h < 1 || RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0
            || !status.active_now()
        {
            return;
        }
        m.peer_statuses.track(status.until);
        self.custom_emoji_preview(p, status.id, rect, bg);
    }

    pub(crate) unsafe fn emoji_status_tick(&self) {
        let Ok(m) = self.model.try_borrow() else { return };
        if m.peer_statuses.next_expiry.get() == 0 || !m.peer_statuses.due(now())
            || !self.identity_visible(&m) || self.hwnd.is_null()
        {
            return;
        }
        let g = self.geo.get();
        if self.contact_is_open() {
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        } else {
            InvalidateRect(self.hwnd, &g.rect(0, 0, g.side, g.h), 0);
            InvalidateRect(self.hwnd, &g.rect(g.side, 0, g.w - g.side, HEAD), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn custom(id: i64) -> Value {
        json!({"@type":"emojiStatus","type":{"@type":"emojiStatusTypeCustomEmoji",
            "custom_emoji_id":id.to_string()},"expiration_date":0})
    }

    #[test]
    fn status_schema_and_expiry_are_strict() {
        let legacy = json!({"@type":"emojiStatus","custom_emoji_id":"-4387","expiration_date":"234"});
        let s = EmojiStatus::parse(&legacy).unwrap();
        assert_eq!(s.id, -4387);
        assert!(s.active(233));
        assert!(!s.active(234));
        assert!(EmojiStatus::current(&legacy).is_none());
        assert!(EmojiStatus::parse(&custom(5)).unwrap().active(i64::MAX));
        let gift = json!({"@type":"emojiStatus","type":{"@type":"emojiStatusTypeUpgradedGift",
            "model_custom_emoji_id":"7575","symbol_custom_emoji_id":"5656"}});
        assert_eq!(EmojiStatus::current(&gift).unwrap().id, 7575);
        for invalid in [
            Value::Null,
            custom(0),
            json!({"custom_emoji_id":"5","expiration_date":"invalid"}),
            json!({"custom_emoji_id":"5","expiration_date":-1}),
            json!({"custom_emoji_id":"5","expiration_date":2147483648_i64}),
            json!({"custom_emoji_id":"5","type":{"@type":"unknown"}}),
            json!({"@type":"reactionTypeCustomEmoji","custom_emoji_id":"5"}),
            json!({"type":{"@type":"emojiStatusTypeUpgradedGift","symbol_custom_emoji_id":"5"}}),
        ] {
            assert!(EmojiStatus::parse(&invalid).is_none(), "{invalid}");
        }
        let statuses = Statuses::default();
        statuses.track(300);
        statuses.track(0);
        statuses.track(200);
        statuses.track(250);
        assert!(!statuses.due(199));
        assert!(statuses.due(200));
        assert!(!statuses.due(201));
    }

    #[test]
    fn user_and_channel_status_survive_event_order_without_stale_fallback() {
        let mut m = Model::login("fixture", false, 0);
        m.ready = true;
        m.me = 90;
        m.handle(&json!({"@type":"updateUser","user":{"id":12,"first_name":"Тест","emoji_status":custom(56)}}));
        m.handle(&json!({"@type":"chat","id":12,"title":"Тест",
            "type":{"@type":"chatTypePrivate","user_id":12}}));
        m.handle(&json!({"@type":"chat","id":-120,"title":"Канал","emoji_status":custom(57),
            "type":{"@type":"chatTypeSupergroup","supergroup_id":12,"is_channel":true}}));
        let id = |m: &Model, chat: i64| m.chat_status(&m.chats[m.ids[&chat]]).map(|s| s.id);
        assert_eq!(id(&m, 12), Some(56));
        assert_eq!(id(&m, -120), Some(57));
        m.active = m.ids[&-120];
        let update = json!({"@type":"updateChatEmojiStatus","chat_id":-120,"emoji_status":custom(58)});
        assert!(!m.history_affects_layout(&update));
        let version = m.history_version;
        m.handle(&update);
        assert_eq!(id(&m, -120), Some(58));
        assert_eq!(m.history_version, version);
        m.handle(&json!({"@type":"updateChatEmojiStatus","chat_id":12,"emoji_status":null}));
        assert_eq!(id(&m, 12), None);
        assert!(m.user_status(12).is_none());
        m.handle(&json!({"@type":"updateUser","user":{"id":12,"emoji_status":custom(59)}}));
        assert_eq!(id(&m, 12), Some(59));
        m.stream = true;
        assert_eq!(id(&m, 12), None);
        assert_eq!(id(&m, -120), None);
        assert!(m.user_status(12).is_none());
        m.stream = false;
        m.handle(&json!({"@type":"updateChatBlockList","chat_id":12,"block_list":{"@type":"blockListMain"}}));
        assert_eq!(id(&m, 12), None);
        assert!(m.user_status(12).is_none());
        m.handle(&json!({"@type":"updateChatBlockList","chat_id":12,"block_list":null}));
        m.handle(&json!({"@type":"updateUser","user":{"id":12,"type":{"@type":"userTypeDeleted"}}}));
        m.handle(&json!({"@type":"updateChatEmojiStatus","chat_id":12,"emoji_status":custom(60)}));
        assert_eq!(id(&m, 12), None, "a late chat snapshot cannot restore a revoked status");
        m.handle(&json!({"@type":"updateUser","user":{"id":12,"is_premium":true}}));
        assert_eq!(id(&m, 12), None, "Premium by itself supplies no status");
        m.handle(&json!({"@type":"updateChatEmojiStatus","chat_id":-120}));
        assert_eq!(id(&m, -120), None);
    }

    #[test]
    fn own_photo_uses_get_me_before_any_chat_and_follows_revocation() {
        let mut m = Model::login("fixture", false, 0);
        m.me = 7;
        m.ready = true;
        let mut me = json!({"@type":"user","id":7,"first_name":"Фикстура","emoji_status":custom(456),
            "profile_photo":{"small":{"id":101},"big":{"id":102}}});
        m.observe_user_identity(&me);
        assert!(m.chats.is_empty());
        assert_eq!(m.user_photos[&7].id, 101);
        assert_eq!(m.user_status(7).unwrap().id, 456);
        me["profile_photo"]["small"]["id"] = json!(103);
        m.handle(&json!({"@type":"updateUser","user":me}));
        assert_eq!(m.user_photos[&7].id, 103);
        me["profile_photo"] = Value::Null;
        m.handle(&json!({"@type":"updateUser","user":me}));
        assert!(!m.user_photos.contains_key(&7));
        me["profile_photo"] = json!({"small":{"id":104}});
        me["have_access"] = json!(false);
        m.handle(&json!({"@type":"updateUser","user":me}));
        assert!(!m.user_photos.contains_key(&7));
        assert!(m.user_status(7).is_none());
        let other = Model::login("other", false, 0);
        assert!(other.user_photos.is_empty());
        assert!(other.peer_statuses.user(7).is_none());
    }
}
