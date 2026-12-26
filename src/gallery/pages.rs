//! A gallery page contains IDs, never a cloned chat/page with paths and bodies.
//! Only the selected detached message survives its getMessage check.
use super::*;
use crate::live::number;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
static SEQUENCE: AtomicU64 = AtomicU64::new(1);
const CAP: usize = 336;
const LIMIT: usize = 96;
const SCANS: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    profile: String,
    user: i64,
    chat: i64,
    topic: i32,
    target: Value,
    private: bool,
    bot: bool,
    demo: bool,
    active: usize,
}
impl Scope {
    pub(super) fn new(model: &Model, chat: &Chat) -> Self {
        Self {
            profile: model.profile.clone(),
            user: model.me,
            chat: model.current_id().unwrap_or_default(),
            topic: chat.forum.active,
            target: chat.forum.target(),
            private: chat.private,
            bot: model.bot,
            demo: model.demo,
            active: model.active,
        }
    }
    pub fn valid(&self, m: &Model, c: &Chat) -> bool {
        m.profile == self.profile
            && self.user == m.me
            && self.chat == m.current_id().unwrap_or_default()
            && self.topic == c.forum.active
            && (self.topic == 0 && c.forum.scope.is_none() || self.target == c.forum.target())
            && self.private == c.private
            && self.bot == m.bot
            && self.demo == m.demo
            && (!self.demo || self.active == m.active)
            && !c.real.as_ref().is_some_and(|d| d.kind == "secret")
    }
    fn remote(&self) -> bool {
        !self.demo
            && !self.bot
            && self.chat != 0
            && self.user > 0
            && !crate::secret_data::is_secret(self.chat)
    }
}
#[derive(Clone, Copy, Debug, Default)]
struct Edge {
    from: i64,
    more: bool,
}
#[derive(Clone, Copy, Debug)]
enum Intent {
    Page { step: isize, from: i64, scans: u8 },
    Open { id: i64, revision: u64 },
    Source,
}
impl Intent {
    fn op(self) -> &'static str {
        match self {
            Self::Page { .. } => "gallery_page",
            Self::Open { .. } => "gallery_verify",
            Self::Source => "gallery_source",
        }
    }
}
struct Pending {
    intent: Intent,
    token: u64,
    start: Instant,
    at: i64,
}
#[derive(Default)]
pub(super) struct Pages {
    pub scope: Option<Scope>,
    pub origin: i64,
    pub current: Option<Message>,
    pub(super) draft: Option<Box<draft::Preview>>,
    ids: Vec<i64>,
    cached_row: Cell<Option<usize>>,
    index: Cell<Option<(i64, usize)>>,
    revision: (u64, u64, u64, usize, usize),
    local_range: (i64, i64),
    capacity: usize,
    #[cfg(test)]
    pub builds: usize,
    older: Edge,
    newer: Edge,
    pending: Option<Pending>,
}
impl Pages {
    pub(super) fn is_draft(&self) -> bool {
        self.draft.is_some()
    }
    pub(super) fn for_draft(scope: Scope, msg: Message, preview: draft::Preview) -> Self {
        Self {
            scope: Some(scope),
            current: Some(msg),
            draft: Some(Box::new(preview)),
            ..Default::default()
        }
    }
    pub fn row<'a>(&'a self, c: &'a Chat, id: i64) -> Option<&'a Message> {
        if let Some(i) = self.cached_row.get() {
            if let Some(row) = c.recent.get(i).filter(|r| r.data.id == id) {
                return Some(&row.data);
            }
        }
        if let Some(selected) = self.current.as_ref().filter(|r| r.id == id) {
            return Some(selected);
        }
        let i = c.recent.iter().position(|r| r.data.id == id)?;
        self.cached_row.set(Some(i));
        Some(&c.recent[i].data)
    }
    fn index(&self, id: i64) -> Option<usize> {
        if let Some((old, i)) = self.index.get() {
            if old == id && self.ids.get(i) == Some(&id) {
                return Some(i);
            }
        }
        let i = self.ids.binary_search(&id).ok()?;
        self.index.set(Some((id, i)));
        Some(i)
    }
    fn edge(&mut self, step: isize) -> &mut Edge {
        if step < 0 {
            &mut self.older
        } else {
            &mut self.newer
        }
    }
    fn adjacent(&self, at: i64, step: isize) -> Option<i64> {
        let index = self.index(at)?;
        self.ids.get(index.checked_add_signed(step)?).copied()
    }
    pub fn waiting(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.start.elapsed() < Duration::from_secs(20))
    }
    pub fn available(&self, at: i64, step: isize) -> bool {
        if let Some(preview) = self.draft.as_deref() {
            return preview.target(step).is_some();
        }
        self.adjacent(at, step).is_some()
            || if step < 0 {
                self.older.more
            } else {
                self.newer.more
            }
    }
    pub fn label(&self, kind: &str, id: i64) -> String {
        if let Some(preview) = self.draft.as_deref() {
            return preview.label();
        }
        let i = self.index(id).map_or(1, |i| i + 1);
        let count = self.ids.len().max(i);
        format!("{kind}  {i} из {count}")
    }
    pub fn partial(&self) -> bool {
        self.older.more || self.newer.more
    }
    pub fn clear_pending(&mut self) {
        self.pending = None
    }
    fn merge(&mut self, ids: impl IntoIterator<Item = i64>, step: isize) {
        self.ids.extend(ids);
        self.ids.sort_unstable();
        self.ids.dedup();
        let cap = self.capacity.max(CAP);
        if self.ids.len() > cap {
            if step < 0 {
                self.ids.truncate(cap);
                self.newer = Edge {
                    from: self.ids[cap - 1],
                    more: true,
                };
            } else {
                self.ids.drain(..self.ids.len() - cap);
                self.older = Edge {
                    from: self.ids[0],
                    more: true,
                };
            }
        }
    }
}

impl App {
    fn gallery_page_revision(&self, m: &Model, c: &Chat) -> (u64, u64, u64, usize, usize) {
        (
            m.history_version,
            c.page_token,
            self.resume.borrow().dev_archive.policy.revision(),
            c.recent.len(),
            self.ui.borrow().media_revealed.len(),
        )
    }
    pub(super) unsafe fn refresh_gallery_index(&self) {
        let m = self.model.borrow();
        let Some(c) = m.selected() else { return };
        let mut pages = self.gallery.pages.borrow_mut();
        if pages.is_draft() || !pages.scope.as_ref().is_some_and(|s| s.valid(&m, c)) {
            return;
        }
        let revision = self.gallery_page_revision(&m, c);
        if pages.revision == revision {
            return;
        }
        pages.revision = revision;
        let (lo, hi) = pages.local_range;
        let Some(first) = c.recent.first() else {
            return;
        };
        let Some(last) = c.recent.last() else { return };
        // A distant detached window may have trimmed away the original
        // page. Don't reinsert its IDs across a gap in the sequence.
        if pages.newer.from < first.data.id || pages.older.from > last.data.id {
            return;
        }
        let chat = m.current_id().unwrap_or_default();
        let mut lower = first.data.id;
        let mut upper = last.data.id;
        if pages.newer.from < hi {
            upper = upper.min(pages.newer.from);
        }
        if pages.older.from > lo {
            lower = lower.max(pages.older.from);
        }
        let remote = pages.scope.as_ref().is_some_and(Scope::remote);
        if pages.older.from == lo && lower < lo {
            pages.older = Edge {
                from: lower,
                more: remote && c.has_more,
            };
        }
        if pages.newer.from == hi && upper > hi {
            pages.newer = Edge {
                from: upper,
                more: remote && c.newer,
            };
        }
        pages.local_range = (lower, upper);
        pages.capacity = c.recent.len() + 2 * LIMIT;
        pages.ids.retain(|&id| id < lower || id > upper);
        let ids = c
            .recent
            .iter()
            .filter(|r| {
                r.data.chat_id == chat
                    && r.data.id >= lower
                    && r.data.id <= upper
                    && self.available_media(&r.data, c)
            })
            .map(|r| r.data.id);
        pages.merge(ids, -1);
        let current = pages.current.as_ref().map(|m| m.id);
        pages
            .cached_row
            .set(current.and_then(|id| c.recent.iter().position(|r| r.data.id == id)));
        #[cfg(test)]
        {
            pages.builds += 1;
        }
        drop(pages);
        drop(m);
        self.gallery.repaint();
    }
    pub(super) fn available_media(&self, m: &Message, chat: &Chat) -> bool {
        !m.local_deleted
            && !m.restricted
            && m.id > 0
            && chat.forum.accept(m)
            && self.media_visible(m)
            && m.attachment.as_deref().is_some_and(|a| {
                let files = self.files.borrow();
                // Outgoing photos may still have a temporary TDLib ID.
                // Only existing local bytes can be viewed in that state.
                a.viewable()
                    && !files.secret_excluded(a.file.id)
                    && ((!m.failed && !m.pending)
                        || m.out && !files.latest(&a.file).path.is_empty())
            })
    }
    pub(super) fn open_pages(&self, msg: &Message) -> bool {
        let m = self.model.borrow();
        let Some(c) = m.selected() else { return false };
        if m.current_id().unwrap_or_default() != msg.chat_id
            || c.real.as_ref().is_some_and(|d| d.kind == "secret")
            || self
                .resume
                .borrow()
                .dev_archive
                .policy
                .view_denied(msg.chat_id)
            || !self.available_media(msg, c)
        {
            return false;
        }
        let mut pages = self.gallery.pages.borrow_mut();
        if pages.is_draft() {
            return false;
        }
        let local = m.row(msg.id).is_some();
        if pages.scope.as_ref().is_none_or(|s| !s.valid(&m, c)) {
            if !local {
                return false;
            }
            let scope = Scope::new(&m, c);
            let remote = scope.remote() && m.ready;
            let ids = c
                .recent
                .iter()
                .filter(|r| r.data.chat_id == msg.chat_id && self.available_media(&r.data, c))
                .map(|r| r.data.id);
            let oldest = c
                .recent
                .iter()
                .filter(|r| r.data.id > 0 && !r.data.pending && !r.data.failed)
                .map(|r| r.data.id)
                .min()
                .unwrap_or_default();
            let newest = c
                .recent
                .iter()
                .filter(|r| r.data.id > 0 && !r.data.pending && !r.data.failed)
                .map(|r| r.data.id)
                .max()
                .unwrap_or_default();
            *pages = Pages {
                scope: Some(scope),
                origin: msg.id,
                older: Edge {
                    from: oldest,
                    more: remote && oldest > 0 && c.has_more,
                },
                revision: self.gallery_page_revision(&m, c),
                local_range: (oldest, newest),
                capacity: c.recent.len() + 2 * LIMIT,
                newer: Edge {
                    from: newest,
                    more: remote && newest > 0 && c.newer,
                },
                ..Default::default()
            };
            pages.merge(ids, -1);
            #[cfg(test)]
            {
                pages.builds += 1;
            }
        }
        if !local && (msg.pending || msg.failed || pages.ids.binary_search(&msg.id).is_err()) {
            return false;
        }
        if pages.ids.binary_search(&msg.id).is_err() {
            pages.merge([msg.id], 1);
        }
        pages.current = (!local).then(|| msg.clone());
        pages
            .cached_row
            .set(c.recent.iter().position(|r| r.data.id == msg.id));
        pages.clear_pending();
        true
    }
    pub(crate) fn gallery_detached_message(&self) -> Option<i64> {
        let id = self.gallery.pages.try_borrow().ok()?.current.as_ref()?.id;
        self.inspect_gallery(|msg| msg.id)
            .filter(|selected| *selected == id)
    }
    pub(crate) fn gallery_download_message(
        &self,
        chat: i64,
        id: i64,
        file: i64,
    ) -> Option<Message> {
        if file == 0
            || id == 0
            || self.gallery.file.get() != file
            || self.ui.borrow().zoom != Some(id)
        {
            return None;
        }
        self.gallery_message()
            .filter(|m| m.chat_id == chat && m.id == id)
    }
    pub(super) unsafe fn move_gallery(&self, step: isize) {
        if self.gallery.pages.borrow().is_draft() {
            self.move_draft_preview(step);
            return;
        }
        let Some(now) = self.gallery_message() else {
            self.gallery_reconcile();
            return;
        };
        if self.gallery.pages.borrow().waiting() {
            return;
        }
        self.refresh_gallery_index();
        let next = self.gallery.pages.borrow().adjacent(now.id, step);
        if let Some(id) = next {
            let local = {
                let m = self.model.borrow();
                m.selected().and_then(|c| {
                    m.row(id)
                        .filter(|r| {
                            self.available_media(&r.data, c) && r.data.chat_id == now.chat_id
                        })
                        .map(|r| r.data.clone())
                })
            };
            if let Some(local) = local {
                self.attachment_action(&local, Goal::View);
                return;
            }
            self.request_gallery(Intent::Open {
                id,
                revision: self.transfer_revision(now.chat_id, id),
            });
        } else {
            let edge = *self.gallery.pages.borrow_mut().edge(step);
            if edge.more && edge.from > 0 {
                self.request_gallery(Intent::Page {
                    step,
                    from: edge.from,
                    scans: SCANS,
                });
            }
        }
    }
    pub(super) unsafe fn gallery_source(&self) {
        if self.gallery.pages.borrow().is_draft() {
            return;
        }
        let Some(msg) = self.gallery_message() else {
            self.gallery_reconcile();
            return;
        };
        if self.gallery.pages.borrow().waiting() {
            return;
        }
        if self.model.borrow().demo || self.model.borrow().bot {
            if self.model.borrow().row(msg.id).is_some() {
                let topic = self.current_topic();
                let demo = self.model.borrow().demo;
                self.close_from_gallery(false);
                if !demo {
                    self.jump_same_topic(msg.chat_id, msg.id, topic);
                }
                crate::accessibility::restore_gallery_focus(self, msg.id);
            }
            return;
        }
        self.request_gallery(Intent::Source)
    }
    unsafe fn request_gallery(&self, intent: Intent) {
        let Some(msg) = self.gallery_message() else {
            return;
        };
        if self.busy.get()
            || !self
                .gallery
                .pages
                .borrow()
                .scope
                .as_ref()
                .is_some_and(Scope::remote)
            || !self.model.borrow().ready
        {
            self.gallery_status("Переход сейчас недоступен");
            return;
        }
        let chat = msg.chat_id;
        let token = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut req = match intent {
            Intent::Page { step, from, .. } => {
                let mut q = {
                    let m = self.model.borrow();
                    let Some(c) = m.selected() else { return };
                    c.forum.history(chat, from)
                };
                let origin = number(&q["chat_id"]);
                if origin != 0
                    && origin != chat
                    && self.resume.borrow().dev_archive.policy.view_denied(origin)
                {
                    self.gallery_status("Доступ к теме изменился");
                    return;
                }
                q["limit"] = json!(LIMIT);
                q["offset"] = json!(if step < 0 { 0 } else { 1 - LIMIT as i32 });
                q
            }
            _ => json!({"@type":"getMessage","chat_id":chat,
                "message_id":if let Intent::Open{id,..}=intent{id}else{msg.id}}),
        };
        req["@extra"] = json!({"op":intent.op(),"token":token,"chat":chat,"at":msg.id});
        if self.send(req) {
            self.gallery.pages.borrow_mut().pending = Some(Pending {
                intent,
                token,
                start: Instant::now(),
                at: msg.id,
            });
            // One foreground request deadline, on the backdrop HWND so it
            // cannot disturb the player's cadence on the viewer HWND.
            SetTimer(
                self.gallery.dim.get(),
                crate::timer_ids::GALLERY,
                20_100,
                None,
            );
            self.gallery_status(match intent {
                Intent::Page { .. } => "Ищу медиа…",
                _ => "Проверяю доступ…",
            });
        } else {
            self.gallery_status("Нет соединения. Повторите переход");
        }
    }
    pub(super) unsafe fn gallery_deadline(&self) {
        let mut pages = self.gallery.pages.borrow_mut();
        if pages.waiting() {
            return;
        }
        KillTimer(self.gallery.dim.get(), crate::timer_ids::GALLERY);
        let expired = pages.pending.take().is_some();
        drop(pages);
        if expired {
            self.gallery_status("Нет ответа. Повторите переход");
        }
    }
    pub(crate) unsafe fn gallery_event(&self, v: &Value) -> bool {
        let extra = &v["@extra"];
        let op = extra["op"].as_str().unwrap_or_default();
        if !matches!(op, "gallery_page" | "gallery_verify" | "gallery_source") {
            return false;
        }
        let pending = {
            let mut list = self.gallery.pages.borrow_mut();
            if !list.pending.as_ref().is_some_and(|p| {
                p.intent.op() == op
                    && Some(p.token) == extra["token"].as_u64()
                    && p.at == number(&extra["at"])
            }) {
                return true;
            }
            list.pending.take().unwrap()
        };
        KillTimer(self.gallery.dim.get(), crate::timer_ids::GALLERY);
        let Some(now) = self.gallery_message() else {
            self.gallery_reconcile();
            return true;
        };
        if number(&extra["chat"]) != now.chat_id
            || pending.at != now.id
            || !self.model.borrow().ready
            || self.busy.get()
            || pending.start.elapsed() >= Duration::from_secs(20)
        {
            self.gallery_status("Переход отменён. Попробуйте снова");
            return true;
        }
        if let Intent::Page { step, from, scans } = pending.intent {
            let Some(rows) = v["messages"]
                .as_array()
                .filter(|r| v["@type"] == "messages" && r.len() <= LIMIT)
            else {
                self.gallery_status("Не удалось получить медиа. Повторите переход");
                return true;
            };
            let mut ids = Vec::new();
            let mut cursor = from;
            let mut in_scope = rows.is_empty();
            {
                let m = self.model.borrow();
                let Some(c) = m.selected() else { return true };
                let target = c.forum.target();
                for raw in rows {
                    if raw["@type"] != "message"
                        || number(&raw["chat_id"]) != now.chat_id
                        || !crate::text_data::in_topic(&target, raw)
                    {
                        continue;
                    }
                    let id = number(&raw["id"]);
                    if id <= 0 {
                        continue;
                    }
                    in_scope = true;
                    if step < 0 && id >= from || step > 0 && id <= from {
                        continue;
                    }
                    cursor = if step < 0 {
                        cursor.min(id)
                    } else {
                        cursor.max(id)
                    };
                    if matches!(
                        raw["content"]["@type"].as_str(),
                        Some(
                            "messagePhoto"
                                | "messageChatChangePhoto"
                                | "messageVideo"
                                | "messageVideoNote"
                                | "messageAnimation"
                                | "messageSticker"
                        )
                    ) && dialogs::message(raw)
                        .is_some_and(|m| !m.pending && !m.failed && self.available_media(&m, c))
                    {
                        ids.push(id)
                    }
                }
            }
            if !in_scope {
                self.gallery_status("Не удалось проверить тему. Повторите переход");
                return true;
            }
            let next = {
                let mut pages = self.gallery.pages.borrow_mut();
                let edge = pages.edge(step);
                if edge.from != from {
                    return true;
                }
                if cursor == from {
                    edge.more = false;
                } else {
                    edge.from = cursor;
                }
                pages.merge(ids, step);
                pages.adjacent(now.id, step)
            };
            if let Some(id) = next {
                self.request_gallery(Intent::Open {
                    id,
                    revision: self.transfer_revision(now.chat_id, id),
                });
            } else if cursor == from {
                self.gallery_status(if step < 0 {
                    "Это первое медиа"
                } else {
                    "Это последнее медиа"
                });
            } else if scans > 1 {
                self.request_gallery(Intent::Page {
                    step,
                    from: cursor,
                    scans: scans - 1,
                });
            } else {
                self.gallery_status("Медиа нет. Стрелка продолжит поиск");
            }
            return true;
        }
        let (id, source) = match pending.intent {
            Intent::Source => (now.id, true),
            Intent::Open { id, revision } => {
                if revision != self.transfer_revision(now.chat_id, id) {
                    self.gallery_status("Сообщение изменилось. Повторите переход");
                    return true;
                }
                (id, false)
            }
            _ => return true,
        };
        let checked = dialogs::message(v).filter(|msg| {
            v["@type"] == "message"
                && !msg.pending
                && !msg.failed
                && msg.id == id
                && msg.chat_id == now.chat_id
                && self
                    .model
                    .borrow()
                    .selected()
                    .is_some_and(|c| self.available_media(msg, c))
        });
        if let Some(msg) = checked {
            if source {
                if msg
                    .attachment
                    .as_ref()
                    .is_some_and(|a| a.file.id == self.gallery.file.get())
                    && msg.protected == now.protected
                {
                    let topic = self.current_topic();
                    self.close_from_gallery(false);
                    self.jump_same_topic(now.chat_id, id, topic);
                } else {
                    self.revoke_gallery();
                }
            } else {
                self.attachment_action(&msg, Goal::View);
            }
        } else if !source {
            if v["@type"] == "message" || matches!(number(&v["code"]), 403 | 404) {
                self.gallery.pages.borrow_mut().ids.retain(|&x| x != id);
            }
            self.gallery_status("Медиа недоступно. Повторите переход");
        } else if matches!(number(&v["code"]), 403 | 404)
            || v["@type"] == "message"
                && number(&v["chat_id"]) == now.chat_id
                && number(&v["id"]) == id
        {
            // A fresh authoritative reply overrides even a cached local row.
            self.revoke_gallery();
        } else {
            self.gallery_status("Сообщение недоступно");
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_keep_album_order_and_bound_the_retained_window() {
        let mut pages = Pages::default();
        pages.merge([10, 11, 12], 1);
        pages.merge([10, 9, 8, 7, 6, 9], -1);
        assert_eq!(pages.adjacent(10, -1), Some(9));
        assert_eq!(pages.adjacent(9, 1), Some(10));
        assert!(!pages.available(6, -1));
        pages.merge(13..1000, 1);
        assert_eq!(pages.ids.len(), CAP);
        assert!(pages.older.more);
        assert_eq!(pages.older.from, pages.ids[0]);
        pages.merge((500..665).rev(), -1);
        assert!(pages.newer.more);
        assert_eq!(pages.newer.from, pages.ids[CAP - 1]);
    }
}
