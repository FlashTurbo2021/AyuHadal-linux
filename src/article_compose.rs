//! Native Telegram articles. No source text is placed into @extra. Full
//! message fetches are bound to the exact message and account selection.
use super::{accounts, get_text, markdown_editor, rich_message as rich, App};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Pending {
    token: u64,
    profile: String,
    me: i64,
    topic: Value,
    chat: i64,
    id: i64,
    revision: u64,
    original: Arc<[u8]>,
    edit: bool,
}

impl crate::interaction::State {
    pub(crate) fn composition_format(&self) -> &Value {
        if self.edit.is_some() {
            &self.editing
        } else {
            &self.format
        }
    }
    pub(crate) fn markdown(&self) -> bool {
        rich::active(self.composition_format())
    }
}

impl App {
    pub(crate) fn article_mode(&self) -> bool {
        self.ui.borrow().markdown()
    }

    pub(crate) unsafe fn open_rich_message(&self, id: i64, edit: bool) {
        if self.locked.get() || self.busy.get() || self.panel.open() {
            return;
        }
        let Some(profile) = self.profile() else {
            return;
        };
        let pending = {
            let m = self.model.borrow();
            if !m.ready || m.stream {
                return;
            }
            let Some(chat) = m.current_id() else { return };
            let Some(row) = m.row(id) else { return };
            let msg = &row.data;
            if msg.chat_id != chat
                || msg.restricted
                || msg.local_deleted
                || self.resume.borrow().dev_archive.policy.view_denied(chat)
            {
                return;
            }
            let Some(original) = msg.article.as_ref().and_then(|p| p.rich.clone()) else {
                return;
            };
            Pending {
                token: NEXT.fetch_add(1, Ordering::Relaxed),
                profile: profile.id,
                me: m.me,
                topic: self.current_topic_target(),
                chat,
                id,
                revision: self.transfer_revision(chat, id),
                original,
                edit,
            }
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.article_pending = None;
            ui.rich_pending = None;
        }
        let full = serde_json::from_slice::<Value>(&pending.original)
            .ok()
            .filter(|page| page["is_full"] == true);
        if let Some(page) = full {
            self.accept_rich_message(pending, &page);
        } else if self.send(json!({"@type":"getFullRichMessage","chat_id":pending.chat,
                    "message_id":id,"@extra":{"op":"rich_article","token":pending.token}}))
        {
            self.ui.borrow_mut().rich_pending = Some(pending);
        } else {
            self.alert("Не удалось запросить полную статью. Открой её ещё раз после подключения.");
        }
    }

    pub(crate) unsafe fn rich_article_event(&self, v: &Value) {
        let Some(token) = v["@extra"]["token"].as_u64() else {
            return;
        };
        let pending = {
            let mut ui = self.ui.borrow_mut();
            if ui.rich_pending.as_ref().is_none_or(|p| p.token != token) {
                return;
            }
            ui.rich_pending.take()
        };
        if let Some(p) = pending {
            self.accept_rich_message(p, v)
        }
    }

    unsafe fn accept_rich_message(&self, p: Pending, v: &Value) {
        if self.locked.get()
            || self.busy.get()
            || self.panel.open()
            || self.profile().is_none_or(|a| a.id != p.profile)
            || self.current_topic_target() != p.topic
            || self.transfer_revision(p.chat, p.id) != p.revision
        {
            return;
        }
        let (msg, protected) = {
            let m = self.model.borrow();
            if !m.ready || m.stream || m.me != p.me || m.current_id() != Some(p.chat) {
                return;
            }
            let Some(row) = m.row(p.id) else { return };
            let msg = &row.data;
            let resume = self.resume.borrow();
            let policy = &resume.dev_archive.policy;
            if msg.chat_id != p.chat
                || msg.local_deleted
                || msg.restricted
                || policy.view_denied(p.chat)
                || msg
                    .article
                    .as_ref()
                    .and_then(|a| a.rich.as_ref())
                    .is_none_or(|a| !Arc::ptr_eq(a, &p.original))
            {
                return;
            }
            let protected =
                msg.protected || m.selected().is_some_and(|c| c.private) || policy.denied(p.chat);
            (msg.clone(), protected)
        };
        if v["@type"] != "richMessage" || v["is_full"] != true || !v["blocks"].is_array() {
            self.alert(
                "Telegram не вернул полную статью. Проверь подключение и доступ к сообщению.",
            );
            return;
        }
        if !p.edit {
            self.display_rich_message(v, p.chat, p.id, protected, p.revision, &p.profile);
            return;
        }
        if msg.failed || msg.pending || !self.show_editor() || self.ui.borrow().edit.is_some() {
            return;
        }
        let (text, mut format) = match rich::to_markdown(v) {
            Ok(result) => result,
            Err(error) => {
                self.alert(&error);
                return;
            }
        };
        format["markup"] = msg.format["markup"].clone();
        let mut editing = msg;
        editing.format = format;
        editing.text = text;
        editing.article = None;
        editing.plain = true;
        self.compose_on(&editing, true);
        if self.ui.borrow().edit.as_ref().is_none_or(|e| e.id != p.id) {
            return;
        }
        if !self.edit_markdown()
            && !self.locked.get()
            && self.model.borrow().current_id() == Some(p.chat)
            && self
                .ui
                .borrow()
                .edit
                .as_ref()
                .is_some_and(|e| e.id == p.id && !e.sending)
        {
            self.dismiss();
        }
    }

    pub(crate) unsafe fn preview_markdown_with(
        &self,
        text: &str,
        session: &crate::article_media::Session,
    ) -> Result<(), String> {
        let fmt = session.format(text);
        let page = {
            let m = self.model.borrow();
            if self.locked.get() || m.stream || !m.ready {
                return Err("Просмотр статьи сейчас недоступен.".into());
            }
            rich::parse(text, m.text_limits, m.bot, &fmt)?
        };
        self.show_markdown_page(&page, session, &fmt)
    }

    pub(crate) fn check_markdown_with(
        &self,
        text: &str,
        session: &crate::article_media::Session,
    ) -> Result<(), String> {
        self.article_input(text, &session.format(text)).map(drop)
    }

    #[cfg(test)]
    pub(crate) fn check_markdown(&self, text: &str) -> Result<(), String> {
        self.article_input(text, self.ui.borrow().composition_format())
            .map(drop)
    }

    pub(crate) fn article_input(&self, text: &str, fmt: &Value) -> Result<Value, String> {
        let m = self.model.borrow();
        if !m.ready
            || m.stream
            || self.locked.get()
            || !m.can_write()
            || m.current_id().is_none_or(crate::secret_data::is_secret)
        {
            return Err("Отправка статьи сейчас недоступна.".into());
        }
        let page = rich::parse(text, m.text_limits, m.bot, fmt)?;
        rich::input(text, page, m.bot, fmt)
    }

    pub(crate) fn markdown_available(&self) -> bool {
        let m = self.model.borrow();
        let ui = self.ui.borrow();
        m.ready
            && !m.stream
            && m.current_id()
                .is_some_and(|id| !crate::secret_data::is_secret(id))
            && (ui.edit.is_some() || m.may_send(m.active))
            && !self.attachment_pending()
            && ui.edit.as_ref().map_or_else(
                || ui.uploads.is_empty() && self.resume.borrow().missing_count() == 0,
                |e| !e.caption && !e.sending,
            )
    }
    pub(crate) unsafe fn open_markdown_editor(&self) {
        self.edit_markdown();
    }
    unsafe fn edit_markdown(&self) -> bool {
        if self.busy.get() || !self.show_editor() || self.attachment_pending() {
            return false;
        }
        let (chat, me, topic, destination) = {
            let m = self.model.borrow();
            if !m.ready || m.stream {
                return false;
            }
            let Some(chat) = m.current_id() else {
                return false;
            };
            let Some(c) = m.selected() else { return false };
            if crate::secret_data::is_secret(chat) {
                return false;
            }
            let mut name = c.name.clone();
            if let Some(topic) = c.forum.title() {
                name.push_str(" · ");
                name.push_str(topic);
            }
            if self.ui.borrow().reply.is_some() && self.ui.borrow().edit.is_none() {
                name.push_str(" · Ответ");
            }
            (chat, m.me, c.forum.target(), name)
        };
        let (edit, previous, reply) = {
            let ui = self.ui.borrow();
            if ui.edit.as_ref().is_some_and(|e| e.caption || e.sending) {
                return false;
            }
            if ui.edit.is_none()
                && (!ui.uploads.is_empty() || self.resume.borrow().missing_count() > 0)
            {
                drop(ui);
                self.alert("Сначала отправь или убери вложения из поля сообщения.");
                return false;
            }
            (
                ui.edit.as_ref().map(|e| e.id),
                ui.composition_format().clone(),
                ui.reply,
            )
        };
        let initial = get_text(self.editor);
        let same_target = || {
            if !self.show_editor() || self.current_topic_target() != topic {
                return false;
            }
            let m = self.model.borrow();
            let ui = self.ui.borrow();
            m.ready
                && !m.stream
                && m.me == me
                && m.current_id() == Some(chat)
                && ui.reply == reply
                && ui.edit.as_ref().map(|e| e.id) == edit
                && !ui.edit.as_ref().is_some_and(|e| e.sending)
                && (edit.is_some() || ui.uploads.is_empty())
                && ui.composition_format() == &previous
                && get_text(self.editor) == initial
        };
        if !rich::active(&previous)
            && previous["entities"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        {
            if !self.approve("Открыть текст как Markdown?","Стили из поля сообщения заменятся разметкой Markdown при сохранении статьи. Отмена оставит исходный черновик.","Открыть")||!same_target(){return false}
        }
        let media = crate::article_media::Session::new(self, &previous);
        self.busy.set(true);
        let choice = markdown_editor::run(self, &initial, edit.is_some(), &destination, &media);
        self.busy.set(self.locked.get());
        let Some(result) = choice else { return false };
        if !same_target() {
            return false;
        }
        let format = media.format(&result.text);
        {
            let mut ui = self.ui.borrow_mut();
            ui.article_locks = if result.submit {
                media.locks(&format)
            } else {
                Default::default()
            };
            if edit.is_some() {
                ui.editing = format;
            } else {
                ui.format = format;
            }
        }
        self.update_input(&accounts::wide(&result.text));
        if get_text(self.editor) != result.text {
            self.update_input(&accounts::wide(&initial));
            {
                let mut ui = self.ui.borrow_mut();
                ui.article_locks.clear();
                if edit.is_some() {
                    ui.editing = previous;
                } else {
                    ui.format = previous;
                }
            }
            self.alert("Не удалось перенести полный текст статьи. Исходный черновик восстановлен.");
            return false;
        }
        self.refresh_ui();
        self.sync_draft_later();
        if result.submit {
            self.submit();
        }
        let _ = self.checkpoint_later();
        true
    }

    pub(crate) unsafe fn plain_draft(&self) {
        {
            let mut ui = self.ui.borrow_mut();
            if ui.edit.is_some()
                || !ui.markdown()
                || ui.format[rich::KEEP].is_array()
                || crate::article_media_data::attached(&ui.format)
            {
                return;
            }
            if let Some(obj) = ui.format.as_object_mut() {
                obj.remove(rich::MARK);
                obj.remove("_hadal_article_rtl");
            }
        }
        self.refresh_ui();
        self.sync_draft_later();
        let _ = self.checkpoint_later();
    }
}
