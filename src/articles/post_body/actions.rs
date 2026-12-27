//! Only the exact live copy that was drawn may launch an action.
use super::{data, BoxDip};
use crate::{
    composer_geometry::contains, dialogs::Message, model::Model, reader_media_data::Item, App,
};
use std::sync::{Arc, Weak};

#[derive(Clone)]
pub(super) enum Action {
    Url(String),
    Tag(String),
    Profile(i64),
    Media(Box<Item>),
    Reader,
}

#[derive(Clone)]
pub(crate) struct Hit {
    pub(crate) rect: BoxDip,
    pub(crate) id: i64,
    chat: i64,
    source: Weak<[u8]>,
    action: Action,
}

impl Hit {
    pub(super) fn new(msg: &Message, rect: BoxDip, action: Action) -> Option<Self> {
        let bytes = msg.article.as_ref()?.rich.as_ref()?;
        Some(Self {
            rect,
            chat: msg.chat_id,
            id: msg.id,
            action,
            source: Arc::downgrade(bytes),
        })
    }

    pub(crate) fn label(&self) -> &'static str {
        match self.action {
            Action::Url(_) => "Открыть ссылку статьи",
            Action::Tag(_) => "Найти по хештегу статьи",
            Action::Profile(_) => "Открыть профиль из статьи",
            Action::Media(_) => "Открыть вложение статьи",
            Action::Reader => "Открыть блок в статье",
        }
    }

    pub(crate) fn matches(&self, m: &Model) -> bool {
        if m.stream
            || m.demo
            || !m.ready
            || m.current_id() != Some(self.chat)
            || m.selected().is_none_or(|c| c.private)
        {
            return false;
        }
        let Some(row) = m.row(self.id) else {
            return false;
        };
        let msg = &row.data;
        !msg.local_deleted
            && !msg.restricted
            && !msg.protected
            && msg.chat_id == self.chat
            && msg
                .article
                .as_ref()
                .and_then(|v| v.rich.as_ref())
                .is_some_and(|body| {
                    self.source
                        .upgrade()
                        .is_some_and(|old| Arc::ptr_eq(&old, body))
                })
    }
}

impl App {
    pub(crate) unsafe fn article_part_click(&self, x: i32, y: i32) -> bool {
        let hit = self
            .ui
            .borrow()
            .article_parts
            .iter()
            .find(|h| contains(h.rect, x, y))
            .cloned();
        let Some(hit) = hit else { return false };
        if self.busy.get() || self.locked.get() || !hit.matches(&self.model.borrow()) {
            return true;
        }
        let Some(profile) = self.profile() else {
            return true;
        };
        let rev = self.transfer_revision(hit.chat, hit.id);
        let valid = || {
            self.article_access(hit.chat, hit.id, rev, &profile.id)
                && self.model.try_borrow().is_ok_and(|m| hit.matches(&m))
        };
        if !valid() {
            return true;
        }
        match &hit.action {
            Action::Url(url) if data::article_link(url) => {
                self.article_external(url, hit.chat, hit.id, rev, &profile.id);
            }
            Action::Tag(tag) => self.search_hashtag(tag),
            Action::Profile(id) => self.open_user_profile(*id),
            Action::Media(item) => {
                self.busy.set(true);
                self.reader_media_view(
                    self.hwnd,
                    (**item).clone(),
                    &item.name,
                    "",
                    false,
                    false,
                    false,
                    &valid,
                    &|| {},
                );
                self.busy.set(self.locked.get());
                self.redraw();
            }
            Action::Reader | Action::Url(_) => self.open_rich_message(hit.id, false),
        }
        true
    }
}
