//! Keep only a safe excerpt and one small file descriptor per pin. Neither
//! paging through pins nor opening the menu adds rows to the read history.
use super::*;
use crate::media::File;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Key {
    pub profile: String,
    pub account: i64,
    pub chat: i64,
    pub topic: i32,
    pub target: Value,
}

impl Key {
    pub fn matches(&self, m: &Model, c: &Chat) -> bool {
        m.me == self.account && m.profile == self.profile && m.current_id() == Some(self.chat)
            && c.forum.active == self.topic && match &c.forum.scope {
                Some(scope) => scope.chat == self.chat && if scope.saved {
                    self.target["saved_messages_topic_id"] == scope.id
                } else {
                    self.target["message_thread_id"] == scope.id
                },
                None => self.topic >= 0,
            }
    }
}

pub(super) struct Pin {
    pub id: i64,
    pub preview: String,
    pub thumb: Option<Box<File>>,
}

impl Pin {
    pub fn label(&self, protected: bool) -> &str {
        if protected { "Сообщение с ограничениями" } else { &self.preview }
    }

    pub fn restricted(id: i64) -> Self {
        Self { id, preview: "Сообщение с ограничениями".into(), thumb: None }
    }

    fn from_message(id: i64, raw: &Value, protected: bool) -> Self {
        // Check the whole message before shortening. A revealed spoiler in
        // history never authorizes a thumbnail, the menu or a spoken excerpt.
        if protected || !crate::archive_data::message_allowed(raw) {
            return Self::restricted(id);
        }
        if raw["content"]["has_spoiler"] == true {
            return Self { id, preview: "Медиа под спойлером".into(), thumb: None };
        }
        let Some(mut msg) = dialogs::message(raw) else { return Self::restricted(id) };
        let text = crate::rich::preview_message(&msg);
        let thumb = if text == crate::preview_privacy::HIDDEN || crate::rich_layout::has_spoiler(&msg.format)
        {
            None
        } else {
            msg.attachment.take().and_then(|mut media| {
                if media.spoiler { return None }
                // A single photo variant can be the original. Never ask TDLib
                // for it from this strip. Video/animation files are not images.
                let f = media.thumb.take()?;
                if f.id == media.file.id && (media.kind != "photo" || f.path.is_empty()) {
                    return None;
                }
                (f.size <= 2 * 1024 * 1024).then(|| Box::new(f))
            })
        };
        let mut preview = crate::notice_data::safe_text(&text, 180);
        if preview.trim().is_empty() { preview = "Сообщение".into(); }
        Self { id, preview, thumb }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Ready,
    // Wait a moment before reserving space on a chat's first probe.
    Probe,
    Loading,
    Retry,
    Refresh,
}

#[derive(Default)]
pub struct State {
    pub(super) scope: Option<Key>,
    pub(super) token: u64,
    pub(super) rows: Vec<Pin>,
    pub(super) index: usize,
    pub(super) next: i64,
    pub(super) total: usize,
    pub(super) phase: Phase,
    pub(super) from: i64,
    pub(super) menu_open: bool,
    pub(super) deadline: Option<Instant>,
    selection_at_request: Option<i64>,
    // Edits can overtake an in-flight search even for an as yet unseen ID.
    changed: BTreeSet<i64>,
    dirty: bool,
}

impl State {
    pub(super) fn reset(&mut self, scope: Option<Key>) {
        *self = Self { scope, menu_open: self.menu_open, ..Self::default() };
    }

    pub(super) fn loading(&self) -> bool {
        matches!(self.phase, Phase::Probe | Phase::Loading)
    }

    pub(super) fn visible(&self) -> bool {
        !self.rows.is_empty() || self.next != 0 || matches!(self.phase, Phase::Loading | Phase::Retry | Phase::Refresh)
    }

    pub(super) fn current(&self) -> Option<&Pin> {
        self.rows.get(self.index)
    }

    pub(super) fn start(&mut self, from: i64, probe: bool) {
        self.token = NEXT.fetch_add(1, Ordering::Relaxed);
        self.deadline = None;
        self.selection_at_request = self.current().map(|p| p.id);
        self.phase = if probe { Phase::Probe } else { Phase::Loading };
        self.from = from;
        self.dirty = false;
        self.changed.clear();
    }

    pub(super) fn accepts(&self, extra: &Value) -> bool {
        use crate::text_data::num;
        self.loading() && extra["token"].as_u64() == Some(self.token)
            && num(&extra["from"]) == Some(self.from) && self.scope.as_ref().is_some_and(|k|
                num(&extra["chat"]) == Some(k.chat) && num(&extra["topic"]) == Some(i64::from(k.topic))
                && extra["target"] == k.target)
    }

    pub(super) fn failed(&mut self) {
        self.phase = if self.dirty { Phase::Refresh } else { Phase::Retry };
        self.changed.clear();
    }

    pub(super) fn receive(&mut self, v: &Value, protected: bool) {
        use crate::group_data::MemberFailure;
        if v["@type"] == "error" && (live::number(&v["code"]) == 404 ||
            matches!(MemberFailure::from_response(v), MemberFailure::Denied | MemberFailure::Missing)) {
            // Access errors revoke even previously loaded pages. Do not copy
            // an error's raw text into any UI surface.
            self.rows.clear();
            self.index = 0;
            self.next = 0;
            self.total = 0;
            self.changed.clear();
            self.phase = Phase::Ready;
            return;
        }
        let Some(raw_rows) = v["messages"].as_array().filter(|_| v["@type"] == "foundChatMessages")
        else { self.failed(); return };
        let Some(key) = &self.scope else { return };
        if self.dirty || !self.changed.is_empty() && raw_rows.iter().any(|r| self.changed.contains(&live::number(&r["id"]))) {
            self.phase = Phase::Refresh;
            return;
        }
        self.changed.clear();
        let append = self.from != 0;
        let old = self.current().map(|p| p.id);
        if !append { self.rows.clear(); }
        let first = self.rows.len();
        // TDLib pages descend by message ID and may repeat the boundary.
        // Look up old IDs in the already sorted prefix, without copying it.
        for raw in raw_rows.iter().take(50) {
            let id = live::number(&raw["id"]);
            if id <= 0 || live::number(&raw["chat_id"]) != key.chat || raw["is_pinned"] != true
                || !raw["sending_state"].is_null() || !raw["scheduling_state"].is_null()
                || !crate::text_data::in_topic(&key.target, raw)
                || self.rows[..first].binary_search_by(|p| id.cmp(&p.id)).is_ok()
                || self.rows[first..].iter().any(|p| p.id == id) { continue }
            self.rows.push(Pin::from_message(id, raw, protected));
        }
        let added = self.rows[first..].iter().map(|p| p.id).max();
        self.rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.id));
        let selected = if append && old == self.selection_at_request { added.or(old) } else { old };
        self.index = selected.and_then(|id| self.rows.iter().position(|p| p.id == id)).unwrap_or(0);
        let next = live::number(&v["next_from_message_id"]);
        self.next = if next > 0 && (!append || next < self.from) { next } else { 0 };
        self.total = if self.next == 0 { self.rows.len() } else {
            self.rows.len().max(live::number(&v["total_count"]).max(0) as usize)
        };
        self.phase = Phase::Ready;
    }

    // Drop obsolete content immediately. Only one refresh is scheduled for a
    // burst. Unrelated edits during a search matter only if that ID arrives.
    pub(super) fn update(&mut self, v: &Value) -> bool {
        let id = live::number(&v["message_id"]);
        let previous = self.current().map(|p| p.id);
        let before = self.rows.len();
        let mut reload = false;
        match v["@type"].as_str() {
            Some("updateMessageIsPinned") if id > 0 && v["is_pinned"] == true => {
                reload = !self.rows.iter().any(|p| p.id == id);
            }
            Some("updateMessageIsPinned" | "updateMessageContent" | "updateMessageEdited" | "updateMessageEphemeralContent")
                if id > 0 => {
                self.remember_change(id);
                self.rows.retain(|p| p.id != id);
            }
            Some("updateDeleteMessages") if v["from_cache"] != true => {
                if before == 0 && !self.loading() { return false }
                let Some(ids) = v["message_ids"].as_array() else { return false };
                let deleted: BTreeSet<_> = ids.iter().map(live::number).collect();
                for &id in &deleted { self.remember_change(id); }
                self.rows.retain(|p| !deleted.contains(&p.id));
            }
            Some("updateChatHasProtectedContent" | "updateChatMessageAutoDeleteTime") => {
                for pin in &mut self.rows { *pin = Pin::restricted(pin.id); }
                reload = before != 0 || self.loading();
            }
            _ => return false,
        }
        if before == self.rows.len() && !reload { return false }
        self.total = self.total.saturating_sub(before - self.rows.len());
        self.index = previous.and_then(|id| self.rows.iter().position(|p| p.id == id))
            .unwrap_or_else(|| self.index.min(self.rows.len().saturating_sub(1)));
        // A complete, idle list can process removals without searching again.
        if self.phase == Phase::Ready && self.next == 0 && !reload
            && matches!(v["@type"].as_str(), Some("updateDeleteMessages" | "updateMessageIsPinned")) {
            return true;
        }
        self.dirty = true;
        if !self.loading() { self.phase = Phase::Refresh; }
        true
    }

    fn remember_change(&mut self, id: i64) {
        if self.loading() {
            if self.changed.len() >= 512 { self.dirty = true; }
            else { self.changed.insert(id); }
        }
    }
}
