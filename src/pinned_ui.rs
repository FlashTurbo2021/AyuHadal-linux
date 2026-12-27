//! Native pinned strip, scoped to the current account and conversation.
//! The regular authorized jump is the only bridge into the history.
use super::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod discussion;
mod state;
mod strip;
#[cfg(test)]
mod tests;

pub use state::State;
use state::{Key, Phase};
use strip::{Action, Layout};

static NEXT: AtomicU64 = AtomicU64::new(1);
pub const HEIGHT: i32 = 48;
const MORE: usize = 1;
const FIRST: usize = 10_000;

impl App {
    fn pin_context<'a>(&self, m: &'a Model) -> Option<(i64, &'a Chat, bool)> {
        if self.locked.get() || self.banner.session_locked.get() || m.stream || m.demo || m.bot || !m.ready {
            return None;
        }
        let chat = m.current_id()?;
        let c = m.selected()?;
        if crate::secret_data::is_secret(chat) || c.real.as_ref()?.kind == "secret"
            || c.forum.scope.as_ref().is_some_and(|s| s.chat != chat || s.discussion())
            || (c.forum.active < 0) != c.forum.scope.is_some() { return None }
        let resume = self.resume.try_borrow().ok()?;
        let policy = &resume.dev_archive.policy;
        if policy.access_revoked(chat) { return None }
        Some((chat, c, c.private || policy.denied(chat)))
    }

    fn pin_current(&self, m: &Model, s: &State) -> Option<bool> {
        let (_, c, protected) = self.pin_context(m)?;
        s.scope.as_ref()?.matches(m, c).then_some(protected)
    }

    pub fn pinned_height(&self, m: &Model) -> i32 {
        self.pin_strip_height(m) + self.save_notice_rect(m).map_or(0, |rect| rect[3])
    }

    pub(crate) fn pin_strip_height(&self, m: &Model) -> i32 {
        if self.discussion_origin(m).is_some(){return HEIGHT}
        let s = &self.ui.borrow().pins;
        if s.visible() && self.pin_current(m, s).is_some() { HEIGHT } else { 0 }
    }

    // Navigation between pins should not discard a measured history plan.
    // On a height change discard old hit targets before the next paint.
    fn repaint_pins(&self, before: bool) {
        let after = self.pin_strip_height(&self.model.borrow()) > 0;
        if !before && !after { return }
        let g = self.geo.get();
        let height = if before == after { HEIGHT } else {
            self.nav_preserve_anchor();
            self.ui.borrow_mut().clear_hits();
            self.nav.scroll.borrow_mut().clear_partial();
            (g.h - HEAD).max(HEIGHT)
        };
        unsafe { InvalidateRect(self.hwnd, &g.rect(g.side, HEAD, g.w - g.side, height), 0); }
    }

    // The pinned timer serves three mutually exclusive states. No periodic
    // polling and no automatic retry after a failed or unanswered request.
    fn pins_changed(&self, before: bool) {
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let close_menu = std::mem::take(&mut s.menu_open);
        let delay = match s.phase {
            Phase::Probe => 350,
            Phase::Loading => 30_000,
            Phase::Refresh => 300,
            Phase::Retry | Phase::Ready => 0,
        };
        // Incoming edits must not postpone the original request's timeout.
        let arm = !s.loading() || s.deadline.is_none();
        if arm { s.deadline = (delay > 0).then(|| Instant::now() + Duration::from_millis(delay)); }
        drop(ui);
        unsafe {
            if arm {
                KillTimer(self.hwnd, timer_ids::PINNED);
                if delay > 0 { SetTimer(self.hwnd, timer_ids::PINNED, delay as u32, None); }
            }
            if close_menu {
                // popup::editor_focused runs a nested message loop. Close a
                // stale list immediately after an edit or a rights change.
                let menu = GetCapture();
                if !menu.is_null() && GetWindow(menu, GW_OWNER) == self.hwnd {
                    SendMessageW(menu, WM_CANCELMODE, 0, 0);
                }
            }
        }
        self.repaint_pins(before);
    }

    pub fn pins_start(&self) {
        let m = self.model.borrow();
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let before = s.visible();
        let Some((chat, c, _)) = self.pin_context(&m) else {
            if s.scope.is_none() { return }
            s.reset(None);
            drop(ui);
            drop(m);
            self.pins_changed(before);
            return;
        };
        // A successful empty result is a cached result too.
        if s.scope.as_ref().is_some_and(|k| k.matches(&m, c)) { return }
        let key = Key { profile: m.profile.clone(), account: m.me, chat,
            topic: c.forum.active, target: c.forum.target() };
        s.reset(Some(key));
        drop(ui);
        drop(m);
        self.pins_fetch(0, true, before);
    }

    fn pins_fetch(&self, from: i64, probe: bool, before: bool) {
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        if s.loading() || self.pin_current(&self.model.borrow(), s).is_none()
            || from != 0 && from != s.next { return }
        s.start(from, probe);
        let key = s.scope.as_ref().unwrap();
        let request = json!({
            "@type":"searchChatMessages", "chat_id":key.chat, "topic_id":key.target,
            "query":"", "sender_id":null, "from_message_id":from, "offset":0, "limit":50,
            "filter":{"@type":"searchMessagesFilterPinned"},
            "@extra":{"op":"pinned_strip","token":s.token,"chat":key.chat,
                      "topic":key.topic,"target":key.target,"from":from}
        });
        if !self.send(request) { s.failed(); }
        drop(ui);
        self.pins_changed(before);
    }

    pub unsafe fn pins_tick(&self) {
        KillTimer(self.hwnd, timer_ids::PINNED);
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let Some(deadline) = s.deadline else { return };
        // A queued WM_TIMER may belong to a superseded request.
        if let Some(wait) = deadline.checked_duration_since(Instant::now()).filter(|v| !v.is_zero()) {
            SetTimer(self.hwnd, timer_ids::PINNED, (wait.as_millis() as u32).max(1), None);
            return;
        }
        s.deadline = None;
        let before = s.visible();
        match s.phase {
            Phase::Probe => s.phase = Phase::Loading,
            Phase::Loading => s.failed(),
            Phase::Refresh => {
                drop(ui);
                self.pins_fetch(0, false, before);
                return;
            }
            _ => return,
        }
        drop(ui);
        self.pins_changed(before);
    }

    pub unsafe fn pinned_event(&self, v: &Value) -> bool {
        let reply = v["@extra"]["op"] == "pinned_strip";
        let ty = v["@type"].as_str().unwrap_or_default();
        if !reply && matches!(ty,"updateMessageInteractionInfo"|"updateMessageContent"|"updateMessageEdited"|"updateDeleteMessages"|"updateChatHasProtectedContent"|"updateMessageEphemeralContent"){
            let m=self.model.borrow();
            if m.selected().and_then(|c|c.forum.scope.as_ref()).is_some_and(|s|s.discussion()&&s.origin_chat==live::number(&v["chat_id"])) {
                let g=self.geo.get();
                InvalidateRect(self.hwnd,&g.rect(g.side,HEAD,g.w-g.side,HEIGHT),0);
            }
        }
        if !reply && !matches!(ty, "updateMessageIsPinned" | "updateMessageContent" | "updateMessageEdited"
            | "updateMessageEphemeralContent" | "updateDeleteMessages"
            | "updateChatHasProtectedContent" | "updateChatMessageAutoDeleteTime"
            | "updateSupergroup" | "updateBasicGroup" | "updateNewChat" | "chat") { return false }
        let m = self.model.borrow();
        if !reply {
            let Some(c) = m.selected() else { return false };
            if matches!(ty, "updateSupergroup" | "updateBasicGroup") {
                if c.supergroup != 0 && live::number(&v["supergroup"]["id"]) == c.supergroup
                    || c.basic_group != 0 && live::number(&v["basic_group"]["id"]) == c.basic_group {
                    drop(m);
                    self.pins_start();
                }
                return false;
            }
            let target = match ty {
                "updateNewChat" => &v["chat"]["id"],
                "chat" => &v["id"],
                _ => &v["chat_id"],
            };
            if m.current_id() != Some(live::number(target)) { return false }
        }
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let Some(protected) = self.pin_current(&m, s) else { return reply };
        let before = s.visible();
        if reply {
            if !s.accepts(&v["@extra"]) { return true }
            s.receive(v, protected);
        } else if matches!(ty, "chat" | "updateNewChat") {
            let chat = if ty == "chat" { v } else { &v["chat"] };
            if chat["has_protected_content"].as_bool().is_none_or(|value|
                m.selected().is_some_and(|c| c.private == value)) { return false }
            if !s.update(&json!({"@type":"updateChatHasProtectedContent"})) { return false }
        } else if !s.update(v) { return false }
        drop(ui);
        drop(m);
        self.pins_changed(before);
        reply
    }

    pub fn pinned_hit(&self, x: i32, y: i32) -> bool {
        let g = self.geo.get();
        x >= g.side && x < g.w && y >= HEAD && y < HEAD + self.pinned_height(&self.model.borrow())
    }

    pub unsafe fn pinned_click(&self, x: i32, y: i32) -> bool {
        if !self.pinned_hit(x, y) { return false }
        if self.locked.get() || self.busy.get() { return true }
        let notice = self.save_notice_rect(&self.model.borrow());
        if notice.is_some_and(|[_, top, _, _]| y >= top) { self.retry_local_save(); return true }
        let source=self.discussion_origin(&self.model.borrow()).map(|o|(o.chat,o.post));
        if let Some((chat,id))=source{
            self.jump(chat,id,true);
            return true
        }
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let Some(protected) = self.pin_current(&self.model.borrow(), s) else { return true };
        let Some(action) = Layout::new(self.geo.get(), s).hit(x, y) else { return true };
        match action {
            Action::Jump => {
                let key = s.scope.as_ref().unwrap();
                let (chat, topic, id) = (key.chat, key.topic, s.current().unwrap().id);
                drop(ui);
                self.jump_same_topic(chat, id, topic);
            }
            Action::List => {
                drop(ui);
                self.pins_menu(protected);
            }
            Action::Previous | Action::Next => {
                if action == Action::Previous { s.index -= 1; } else { s.index += 1; }
                drop(ui);
                self.repaint_pins(true);
            }
            Action::More | Action::Retry => {
                let from = if action == Action::Retry { s.from } else { s.next };
                drop(ui);
                self.pins_fetch(from, false, true);
            }
        }
        true
    }

    unsafe fn pins_menu(&self, protected: bool) {
        let g = self.geo.get();
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        let items = s.menu(protected);
        let (token, focus) = (s.token, FIRST + s.index);
        s.menu_open = true;
        drop(ui);
        self.busy.set(true);
        let n = popup::editor_focused(self, &items, Some(focus), g.s(g.w - 24), g.s(HEAD + HEIGHT));
        self.busy.set(self.locked.get());
        let mut ui = self.ui.borrow_mut();
        let s = &mut ui.pins;
        if !std::mem::take(&mut s.menu_open) || token != s.token || n == 0
            || self.pin_current(&self.model.borrow(), s) != Some(protected) { return }
        if n == MORE {
            let from = if s.phase == Phase::Retry { s.from } else { s.next };
            drop(ui);
            self.pins_fetch(from, false, true);
        } else if let Some(i) = n.checked_sub(FIRST).filter(|&i| i < s.rows.len()) {
            s.index = i;
            let key = s.scope.as_ref().unwrap();
            let (chat, topic, id) = (key.chat, key.topic, s.rows[i].id);
            drop(ui);
            self.jump_same_topic(chat, id, topic);
        }
    }
}
