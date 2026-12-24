//! Sidebar navigation. Folder and topic identifiers are stable Telegram IDs.
use super::*;
use crate::{interaction::Upload, receipts::FailedUpload};
use serde_json::{json, Value};
use std::collections::VecDeque;
pub const TOPIC_ROW: i32 = 54;
#[derive(Default)]
pub struct Nav {
    pub open: Cell<bool>,
    pub first: Cell<usize>,
    pub query: RefCell<String>,
    previous: RefCell<String>,
}
#[derive(Default)]
pub struct Draft {
    pub text: String,
    pub reply: Option<i64>,
    pub files: Vec<Upload>,
    pub failed: VecDeque<String>,
    pub failed_uploads: VecDeque<FailedUpload>,
}
pub fn rows<'a>(c: &'a Chat, query: &str) -> Vec<&'a topics::Topic> {
    c.forum
        .topics
        .iter()
        .filter(|t| query.is_empty() || t.name.to_lowercase().contains(query))
        .collect()
}
impl App {
    pub fn forum_active(&self) -> bool {
        let m = self.model.borrow();
        !m.bot && m.ready && m.is_forum(m.active) && m.selected().is_some_and(|c|c.forum.scope.is_none())
    }
    pub fn current_topic(&self) -> i32 {
        self.model.borrow().selected().map_or(0, |c| c.forum.active)
    }
    pub fn current_topic_target(&self)->Value{
        self.model.borrow().selected().map_or(Value::Null,|c|c.forum.target())
    }
    pub fn bind_topic(&self, request: &mut Value) {
        let topic = self.current_topic();
        if topic != 0 {
            request["topic_id"] = self.current_topic_target();
            request["@extra"]["topic"] = json!(topic);
        }
    }
    pub fn load_topics(&self, more: bool) {
        if !self.forum_active() {
            return;
        }
        let mut m = self.model.borrow_mut();
        let Some(id) = m.current_id() else { return };
        let idx = m.active;
        let f = &mut m.chats[idx].forum;
        if f.loading || (more && f.next.is_none()) {
            return;
        }
        f.loading = self.send(topics::list(id, if more { f.next } else { None }));
    }
    pub unsafe fn show_topics(&self, show: bool) {
        if show && !self.forum_active() {
            return;
        }
        if self.nav.open.replace(show) == show {
            return;
        }
        self.nav.first.set(0);
        self.nav.query.borrow_mut().clear();
        if show {
            self.nav.previous.replace(get_text(self.search));
            SetWindowTextW(self.search, w!(""));
            self.load_topics(false);
        } else {
            let query = self.nav.previous.take();
            SetWindowTextW(self.search, accounts::wide(&query).as_ptr());
        }
        self.left_redraw();
    }
    pub fn topic_scroll(&self, delta: i32) {
        let g = self.geo.get();
        let (max, more) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let visible = ((g.h - TOP) / TOPIC_ROW).max(1) as usize;
            (
                rows(c, &self.nav.query.borrow())
                    .len()
                    .saturating_sub(visible),
                c.forum.next.is_some(),
            )
        };
        let next = self
            .nav
            .first
            .get()
            .saturating_add_signed(-delta.signum() as isize * 2)
            .min(max);
        self.nav.first.set(next);
        if delta < 0 && next == max && more {
            self.load_topics(true);
        }
        unsafe {
            self.left_redraw();
        }
    }
    pub unsafe fn choose_topic_row(&self, n: usize) {
        let (id, more) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let list = rows(c, &self.nav.query.borrow());
            let i = n + self.nav.first.get();
            (
                list.get(i).map(|t| t.id),
                i == list.len() && c.forum.next.is_some(),
            )
        };
        if let Some(id) = id {
            self.switch_topic(id);
        } else if more {
            self.load_topics(true);
        }
    }
    pub unsafe fn switch_topic(&self, id: i32) {
        if self.busy.get(){return}
        let (chat,scope) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let Some(chat)=m.current_id() else{return};
            let scope=if id<0{let Some(s)=m.group_state.scopes.get(&id).filter(|s|s.chat==chat)else{return};Some(s.clone())}else{None};
            if id>0 && (!m.is_forum(m.active)||!c.forum.topics.iter().any(|t| t.id == id)){return}
            if id==0 && !m.is_forum(m.active) && c.forum.scope.is_none(){return}
            (chat,scope)
        };
        if self.current_topic() == id {
            SetFocus(self.editor);
            return;
        }
        if let Err(e) = self.stash() {
            self.alert(&e);
            return;
        }
        let mut old = {
            let mut ui = self.ui.borrow_mut();
            if ui.edit.as_ref().is_some_and(|e| e.sending) {
                return;
            }
            Draft {
                text: ui
                    .edit
                    .as_ref()
                    .map(|e| e.draft.clone())
                    .unwrap_or_else(|| get_text(self.editor)),
                reply: ui.reply,
                files: std::mem::take(&mut ui.uploads),
                ..Default::default()
            }
        };
        self.reset_interaction();
        self.typing.set(None);
        let mut m = self.model.borrow_mut();
        let idx = m.active;
        let c = &mut m.chats[idx];
        old.failed = std::mem::take(&mut c.failed);
        old.failed_uploads = std::mem::take(&mut c.failed_uploads);
        if !old.text.is_empty()
            || old.reply.is_some()
            || !old.files.is_empty()
            || !old.failed.is_empty()
            || !old.failed_uploads.is_empty()
        {
            c.topic_drafts.insert(c.forum.active, old);
        } else {
            c.topic_drafts.remove(&c.forum.active);
        }
        let new = c.topic_drafts.remove(&id).unwrap_or_default();
        c.draft = new.text.clone();
        c.failed = new.failed;
        c.failed_uploads = new.failed_uploads;
        c.forum.active = id;
        c.forum.scope = scope;
        c.last_seen = 0;
        c.highlight = 0;
        c.read_error = false;
        c.divider = None;
        c.recent.clear();
        c.newer = false;
        c.anchor.set(None);
        c.visible.set(None);
        c.position = None;
        c.has_more = true;
        let request=c.forum.history(chat,0);
        self.request_page(c, request);
        drop(m);
        {
            let mut ui = self.ui.borrow_mut();
            ui.reply = new.reply;
            ui.uploads = new.files;
        }
        self.scroll.set(0);
        self.update_input(&accounts::wide(&new.text));
        self.recall();
        self.sync_draft_later();
        self.pins_start();
        self.refresh_ui();
        if self.show_editor() {
            SetFocus(self.editor);
            editor_end(self.editor);
        }
    }
    pub unsafe fn switch_folder(&self, id: i32) {
        self.show_topics(false);
        {
            let mut m = self.model.borrow_mut();
            if m.bot || !m.ready || !m.folders.choices().iter().any(|f| f.0 == id) {
                return;
            }
            let previous=m.folders.active; let offset=m.folders.restore_first.take().unwrap_or(m.first);
            m.folders.offsets.insert(previous,offset);
            m.folders.active = id;
            m.only_unread = false;
            m.first = m.folders.offsets.get(&id).copied().unwrap_or(0);
            m.query.clear();
            m.sort_live();
        }
        SetWindowTextW(self.search, w!(""));
        {let mut m=self.model.borrow_mut();let first=m.folders.offsets.get(&id).copied().unwrap_or(0);m.first=first;m.folders.restore_first=Some(first);}
        self.loading.set(false);
        self.done.set(false);
        self.load_chats(true);
        self.left_redraw();
    }
    pub unsafe fn folder_menu(&self) {
        let (choices, active, can_new) = {
            let m = self.model.borrow();
            if !m.ready || m.bot || self.busy.get() {
                return;
            }
            (
                m.folders.choices(),
                m.folders.active,
                m.current_id().is_some(),
            )
        };
        let mut items: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(i, (key, name))| ((if *key == active { 2000 } else { 1000 }) + i, name.clone()))
            .collect();
        if active > 0 || can_new {
            items.push((0, String::new()));
        }
        if can_new {
            items.push((8000, "Новая папка с этим чатом…".into()));
        }
        items.push((316,"Присоединиться по ссылке…".into()));
        if active > 0 {
            items.push((315,"Общие ссылки папки…".into()));
            items.push((303, "Переименовать папку…".into()));
            items.push((310, "Переместить выше".into()));
            items.push((311, "Переместить ниже".into()));
            items.push((312, "Удалить папку…".into()));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let choice = popup::show(self.hwnd, &items, g.s(14), g.s(49));
        self.busy.set(false);
        match choice {
            8000 => self.new_folder(),
            303 => self.rename_folder(active),
            315 => self.folder_share_menu(active),
            316 => self.folder_join_prompt(),
            310|311|312 => self.folder_manage(active,choice),
            1000..=2999 => {
                if let Some((id, _)) = choices.get(choice % 1000) {
                    self.switch_folder(*id);
                }
            }
            _ => {}
        }
    }
    pub unsafe fn chat_menu(&self, x: i32, y: i32) {
        if self.model.borrow().find.active || self.nav.open.get() || self.busy.get() || y < TOP {
            return;
        }
        self.discard_context();
        let (id, archived, forum) = {
            let m = self.model.borrow();
            if !m.ready || m.bot {
                return;
            }
            let Some(i) = m.filtered().nth(m.first + ((y - TOP) / ROW) as usize) else {
                return;
            };
            let c = &m.chats[i];
            let Some(d) = &c.real else { return };
            (d.id, c.archived(), m.is_forum(i))
        };
        let mut items = vec![
            (
                if archived { 301 } else { 300 },
                if archived {
                    "Вернуть из архива"
                } else {
                    "В архив"
                }
                .into(),
            ),
            (302, "Папки чата…".into()),
        ];
        let marked = self
            .model
            .borrow()
            .ids
            .get(&id)
            .is_some_and(|&i| self.model.borrow().chats[i].marked);
        items.push((
            306,
            if marked {
                "Снять отметку"
            } else {
                "Отметить непрочитанным"
            }
            .into(),
        ));
        items.push((309, "Уведомления Hadal…".into()));
        if !self.model.borrow().stream{items.push((310,"Информация и уведомления Telegram…".into()));}
        items.push((307, "К первому непрочитанному".into()));
        items.push((
            308,
            format!(
                "Невидимка · {}…",
                if self.invisible(id) {
                    "вкл"
                } else {
                    "выкл"
                }
            ),
        ));
        if forum {
            items.push((305, "Показать темы".into()));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let selected = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(false);
        let Some(i) = self.model.borrow().ids.get(&id).copied() else {
            return;
        };
        match selected {
            300 | 301 => {
                let list = folders::list(if selected == 300 { -1 } else { 0 });
                if !self.send(json!({"@type":"addChatToList","chat_id":id,"chat_list":list,"@extra":{"op":"move_archive","chat":id}})){
                    self.alert("Не удалось переместить чат.");
                }
            }
            302 => self.membership_menu(id, x, y),
            310 => self.open_chat_profile(id),
            309=>self.notice_menu(id,x,y),305 => self.select(i),
            306=>{if !self.send(json!({"@type":"toggleChatIsMarkedAsUnread","chat_id":id,"is_marked_as_unread":!marked,"@extra":{"op":"mark","chat":id,"value":!marked}})){self.alert("Не удалось изменить отметку.");}},
            307=>{if self.model.borrow().chats[i].unread>0{self.model.borrow_mut().chats[i].position=None;self.select(i);}else{self.alert("Новых сообщений нет.")}},
            308=>self.read_menu(id,x,y),
            _ => {}
        }
    }
    pub fn nav_hit(&self, x: i32, y: i32) -> bool {
        let g = self.geo.get();
        if x >= g.side {
            return y < HEAD && self.forum_active();
        }
        if self.nav.open.get() {
            return !(53..100).contains(&y);
        }
        let m = self.model.borrow();
        m.ready && !m.bot && ((y < 52 && x < g.side - 56) || (99..139).contains(&y))
    }
    pub unsafe fn nav_click(&self, x: i32, y: i32) -> bool {
        let g = self.geo.get();
        if x >= g.side {
            if y < HEAD && self.forum_active() {
                self.show_topics(!self.nav.open.get());
                return true;
            }
            return false;
        }
        if self.nav.open.get() {
            if y < 53 {
                if x < g.side - 103 {
                    self.show_topics(false);
                } else if x < g.side - 56 {
                    self.load_topics(false);
                } else {
                    return false;
                }
            } else if y < 99 {
                return false;
            } else if y < TOP {
                self.switch_topic(0);
            } else {
                self.choose_topic_row(((y - TOP) / TOPIC_ROW) as usize);
            }
            return true;
        }
        if !self.nav_hit(x, y) {
            return false;
        }
        if y < 52 {
            self.folder_menu();
        } else if x >= g.side - 72 {
            let archive = self.model.borrow().folders.active == -1;
            self.switch_folder(if archive { 0 } else { -1 });
        } else {
            let mut m = self.model.borrow_mut();
            m.only_unread = x >= 62;
            m.first = 0;
            drop(m);
            self.left_redraw();
        }
        true
    }
}
