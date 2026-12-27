//! Discussion navigation is a single view-local request. Each step owns a
//! fresh ticket. Switching chats, replacing a post or starting another jump
//! invalidates replies before they can open a dialog or consume a draft.
use crate::{group_data::Scope, live::number, model::Model, App};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Rights,
    Thread,
    Chat { target: i64, root: i64 },
    Guest { target: i64, root: i64, group: i64 },
}

#[derive(Clone, Copy)]
pub(crate) struct Pending {
    chat: i64,
    topic: i32,
    post: i64,
    epoch: u64,
    ticket: u64,
    issued: Instant,
    stage: Stage,
    from_bar: bool,
    latest_join: Option<bool>,
    read: Option<ThreadRead>,
}

/// Read boundaries in a discussion are group message identifiers. The channel
/// post ID and the group's own read marker must never be used as substitutes.
#[derive(Clone, Copy)]
pub(crate) struct ThreadRead {
    chat: i64,
    root: i64,
    pub boundary: i64,
    pub count: u32,
    pub last: i64,
}

impl ThreadRead {
    fn from_thread(chat: i64, root: i64, v: &Value) -> Option<Self> {
        let replies = &v["reply_info"];
        let boundary = number(&replies["last_read_inbox_message_id"]);
        let last = number(&replies["last_message_id"]).max(0);
        let count = u32::try_from(number(&v["unread_message_count"])).ok()?;
        (boundary > 0 && (last == 0 || boundary <= last)).then_some(Self {
            chat,
            root,
            boundary,
            count: if boundary == last { 0 } else { count },
            last,
        })
    }
}

impl Pending {
    fn fresh(&self) -> bool {
        self.issued.elapsed() < Duration::from_secs(30)
    }

    fn current(&self, m: &Model) -> bool {
        m.ready
            && !m.demo
            && !m.bot
            && !m.stream
            && m.current_id() == Some(self.chat)
            && m.selected().is_some_and(|c| {
                c.forum.active == self.topic && c.real.as_ref().is_some_and(|d| d.kind == "channel")
            })
            && m.row(self.post).is_some_and(|line| {
                let p = &line.data;
                p.chat_id == self.chat
                    && p.id > 0
                    && !p.pending
                    && !p.failed
                    && !p.local_deleted
                    && !p.restricted
                    && (!self.from_bar || p.has_comments())
            })
    }

    fn request(&self) -> Value {
        match self.stage {
            Stage::Rights => {
                json!({"@type":"getMessageProperties","chat_id":self.chat,"message_id":self.post})
            }
            Stage::Thread => {
                json!({"@type":"getMessageThread","chat_id":self.chat,"message_id":self.post})
            }
            Stage::Chat { target, .. } => json!({"@type":"getChat","chat_id":target}),
            Stage::Guest { group, .. } => json!({"@type":"getSupergroup","supergroup_id":group}),
        }
    }

    fn root(&self, v: &Value) -> Option<(i64, i64)> {
        let target = number(&v["chat_id"]);
        let root = number(&v["message_thread_id"]);
        (v["@type"] == "messageThreadInfo"
            && target < 0
            && target != self.chat
            && !crate::secret_data::is_secret(target)
            && root > 0)
            .then_some((target, root))
    }

    fn take(slot: &mut Option<Self>, v: &Value) -> Option<Self> {
        if v["@extra"]["ticket"].as_u64() == Some(slot.as_ref()?.ticket) {
            slot.take()
        } else {
            None
        }
    }
}

// A discussion is readable even when its separate group is not joined.
// Only the live thread resolved by TDLib is admitted. Never turn this into
// general group membership, a persisted entitlement or archive permission.
pub(crate) struct Guest {
    scope: Scope,
    group: i64,
    pub join_required: bool,
    pub loaded: bool,
}

impl Guest {
    fn eligible(group: i64, v: &Value) -> bool {
        v["@type"] == "supergroup"
            && number(&v["id"]) == group
            && v["status"]["@type"] == "chatMemberStatusLeft"
            && v["has_linked_chat"] == true
            && v["is_channel"] != true
            && v["is_direct_messages_group"] != true
            && v["restriction_info"].is_null()
    }

    pub(crate) fn accepts(&self, raw: &Value) -> bool {
        number(&raw["chat_id"]) == self.scope.chat
            && self.scope.matches(&raw["topic_id"], number(&raw["id"]))
    }
}

impl Model {
    pub(crate) fn thread_read(&self) -> Option<ThreadRead> {
        let read = self.group_state.thread_read?;
        let scope = self.selected()?.forum.scope.as_ref()?;
        (scope.discussion()
            && self.current_id() == Some(read.chat)
            && scope.chat == read.chat
            && scope.id == read.root)
            .then_some(read)
    }

    pub(crate) fn discussion_guest(&self, chat: i64) -> Option<&Guest> {
        let guest = self.group_state.guest.as_ref()?;
        let c = self.selected()?;
        (self.ready
            && !self.demo
            && !self.bot
            && !self.stream
            && guest.scope.chat == chat
            && self.current_id() == Some(chat)
            && !c.blocked
            && c.supergroup == guest.group
            && c.forum.active < 0
            && c.forum.scope.as_ref() == Some(&guest.scope))
        .then_some(guest)
    }

    // Ordinary membership changes still follow the revocation path. A
    // repeated "left" update for a guest must not discard a valid page.
    pub(crate) fn refresh_guest(&mut self, group: &Value) -> bool {
        let Some(guest) = self.group_state.guest.as_mut() else {
            return false;
        };
        if number(&group["id"]) != guest.group {
            return false;
        }
        if Guest::eligible(guest.group, group) {
            guest.join_required = group["join_to_send_messages"] != false;
            return true;
        }
        self.group_state.guest = None;
        false
    }

    pub(crate) fn leave_discussion(&mut self) {
        if self.thread_read().is_some() {
            self.group_state.thread_read = None;
        }
        let Some(guest) = &self.group_state.guest else {
            return;
        };
        if self.current_id() != Some(guest.scope.chat) {
            return;
        }
        self.group_state.guest = None;
        let c = &mut self.chats[self.active];
        c.recent.clear();
        c.page_token = c.page_token.wrapping_add(1);
        c.retry = None;
        c.loading = false;
        c.position = None;
        c.has_more = false;
    }
}

impl App {
    // An unsolicited membership update wins over an older getSupergroup.
    pub(crate) fn discussion_membership(&self, v: &Value) {
        let mut ui = self.ui.borrow_mut();
        let Some(pending) = ui.discussion.as_mut() else {
            return;
        };
        let Stage::Guest { group, .. } = pending.stage else {
            return;
        };
        if number(&v["id"]) != group {
            return;
        }
        if Guest::eligible(group, v) {
            pending.latest_join = Some(v["join_to_send_messages"] != false);
        } else {
            ui.discussion = None;
        }
    }

    pub(crate) fn discussion_pending(&self, chat: i64, post: i64) -> bool {
        self.ui.try_borrow().is_ok_and(|ui| {
            ui.discussion
                .is_some_and(|p| p.chat == chat && p.post == post && p.fresh())
        })
    }

    pub(crate) unsafe fn discussion(&self, post: i64) {
        if self.group_account().is_none() || self.busy.get() {
            return;
        }
        let p = {
            let m = self.model.borrow();
            let Some(chat) = m.current_id() else { return };
            let Some(row) = m.row(post) else { return };
            let p = Pending {
                chat,
                topic: self.current_topic(),
                post,
                epoch: self.account_ui.session_epoch(),
                ticket: 0,
                stage: Stage::Rights,
                issued: Instant::now(),
                from_bar: row.data.has_comments(),
                latest_join: None,
                read: None,
            };
            if !p.current(&m) || self.discussion_pending(chat, post) {
                return;
            }
            p
        };
        self.discussion_request(p);
    }

    unsafe fn discussion_request(&self, mut p: Pending) {
        p.ticket = NEXT.fetch_add(1, Ordering::Relaxed);
        self.ui.borrow_mut().discussion = Some(p);
        if !self.group_request(p.request(), "discussion", json!({"ticket":p.ticket})) {
            self.ui.borrow_mut().discussion = None;
            self.alert("Не удалось загрузить комментарии. Проверь подключение и повтори.");
        }
        self.redraw();
    }

    pub(super) unsafe fn discussion_reply(&self, v: &Value) {
        let p = Pending::take(&mut self.ui.borrow_mut().discussion, v);
        let Some(mut p) = p else { return };
        self.redraw();
        if self.busy.get()
            || self.panel.open()
            || self.contact_is_open()
            || self.locked.get()
            || self.account_ui.session_epoch() != p.epoch
            || !p.current(&self.model.borrow())
            || self.account_ui.worker_failed.get()
        {
            return;
        }
        {
            let ui = self.ui.borrow();
            if !ui.forward.is_empty()
                || !ui.selected.is_empty()
                || ui.zoom.is_some()
                || ui.recording.is_some()
                || ui.edit.is_some()
            {
                return;
            }
        }
        if !p.fresh() {
            self.alert("Telegram долго не отвечал. Открой комментарии ещё раз.");
            return;
        }
        let unavailable = "Комментарии к этой публикации недоступны.";
        let (target, root) = match p.stage {
            Stage::Rights => {
                if v["@type"] != "messageProperties" || v["can_get_message_thread"] != true {
                    self.alert(unavailable);
                    return;
                }
                p.stage = Stage::Thread;
                self.discussion_request(p);
                return;
            }
            Stage::Thread => {
                let Some((target, root)) = p.root(v) else {
                    self.alert(unavailable);
                    return;
                };
                p.read = ThreadRead::from_thread(target, root, v);
                if !self.model.borrow().ids.contains_key(&target) {
                    p.stage = Stage::Chat { target, root };
                    self.discussion_request(p);
                    return;
                }
                (target, root)
            }
            Stage::Chat { target, root } => {
                if v["@type"] != "chat"
                    || number(&v["id"]) != target
                    || v["type"]["@type"] != "chatTypeSupergroup"
                    || v["type"]["is_channel"] == true
                {
                    self.alert(unavailable);
                    return;
                }
                self.model.borrow_mut().chat_update(v);
                (target, root)
            }
            Stage::Guest { target, root, .. } => (target, root),
        };
        let group = {
            let m = self.model.borrow();
            m.ids
                .get(&target)
                .and_then(|i| m.chats.get(*i))
                .filter(|c| {
                    !c.blocked
                        && c.supergroup > 0
                        && c.real
                            .as_ref()
                            .is_some_and(|d| d.kind == "group" && d.id == target)
                })
                .map(|c| c.supergroup)
        };
        let Some(group) = group else {
            self.alert(unavailable);
            return;
        };
        let scope = Scope {
            chat: target,
            id: root,
            saved: false,
            title: "Комментарии к публикации".into(),
            origin_chat: p.chat,
            origin_message: p.post,
        };
        if self
            .resume
            .borrow()
            .dev_archive
            .policy
            .access_revoked(target)
        {
            if let Stage::Guest {
                group: expected, ..
            } = p.stage
            {
                if expected != group || !Guest::eligible(group, v) {
                    self.alert(unavailable);
                    return;
                }
                self.model.borrow_mut().group_state.guest = Some(Guest {
                    scope: scope.clone(),
                    group,
                    join_required: p.latest_join.unwrap_or(v["join_to_send_messages"] != false),
                    loaded: false,
                });
            } else {
                p.stage = Stage::Guest {
                    target,
                    root,
                    group,
                };
                self.discussion_request(p);
                return;
            }
        }
        self.model.borrow_mut().group_state.thread_read = p.read;
        self.open_scope(scope);
        let mut m = self.model.borrow_mut();
        if m.thread_read().is_none() {
            m.group_state.thread_read = None;
        }
        if m.discussion_guest(target).is_none() {
            m.group_state.guest = None;
        }
    }
}
