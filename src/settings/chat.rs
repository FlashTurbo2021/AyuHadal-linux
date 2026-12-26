//! Keep chat-specific actions in the chat's own menus. The settings page
//! exposes named links to the same handlers, including in settings search.
use super::*;

const RESTORE: usize = 810;
const FILTER: usize = 811;
const ATTACH: usize = 812;
const SCENE: usize = 813;
const ALTERNATE: usize = 814;
const SERVER: usize = 815;
const LOCAL: usize = 816;

fn command(id: usize) -> (&'static str, &'static str) {
    match id {
        RESTORE => ("\u{e72b}", "Восстановить неотправленное"),
        FILTER => ("\u{e71c}", "Фильтр ленты"),
        ATTACH => ("\u{e723}", "Прикрепить ещё раз"),
        SCENE => ("\u{e7f4}", "Отдельная стрим-сцена"),
        ALTERNATE => ("\u{e72b}", "Вернуть другую версию черновика"),
        SERVER => ("\u{e896}", "Взять черновик из Telegram"),
        LOCAL => ("\u{e898}", "Передать местный черновик в Telegram"),
        _ => unreachable!(),
    }
}

impl App {
    pub(crate) fn chat_settings_entries(&self) -> Vec<(usize, String)> {
        let mut ids = vec![RESTORE, FILTER];
        if !self.model.borrow().stream {
            ids.extend([ATTACH, SCENE, ALTERNATE]);
            if self.resume.borrow().draft_sync.conflicts() > 0 {
                ids.extend([SERVER, LOCAL]);
            }
        }
        ids.into_iter()
            .map(|id| (id, format!("{}…", command(id).1)))
            .collect()
    }
    pub(super) fn chat_settings_links(&self, m: &Model) -> Vec<Item> {
        let Some(chat) = m.selected() else {
            return vec![];
        };
        let destination = if m.stream {
            "Названия скрыты в режиме стрима".into()
        } else if let Some(topic) = chat.forum.title() {
            format!("{} · {topic}", chat.name)
        } else {
            chat.name.clone()
        };
        let mut ids = vec![RESTORE];
        if m.ready
            && !m.bot
            && !m.demo
            && m.current_id()
                .is_some_and(|id| !crate::secret_data::is_secret(id))
        {
            ids.push(FILTER);
            if !m.stream {
                ids.extend([SCENE, ALTERNATE]);
                if m.current_id()
                    .is_some_and(|id| self.resume.borrow().draft_sync.has_conflict(id))
                {
                    ids.extend([SERVER, LOCAL]);
                }
            }
        }
        if !m.stream {
            ids.push(ATTACH)
        }
        ids.into_iter()
            .map(|id| {
                let (icon, label) = command(id);
                row(id, icon, label, &destination)
            })
            .collect()
    }
    pub(crate) unsafe fn chat_settings_action(&self, id: usize) {
        if self.busy.get() || self.locked.get() {
            return;
        }
        let (profile, chat, target) = (
            self.profile(),
            self.model.borrow().current_id(),
            self.current_topic_target(),
        );
        if self.model.borrow().selected().is_none() {
            return;
        }
        if self.model.borrow().stream && !matches!(id, RESTORE | FILTER) {
            return;
        }
        if self.panel.open() {
            self.nav.suppress_read.set(true);
            self.close_settings();
        }
        if self.locked.get()
            || self.profile() != profile
            || self.model.borrow().current_id() != chat
            || self.current_topic_target() != target
        {
            return;
        }
        match id {
            RESTORE => self.restore_failed(),
            FILTER => self.reading_filter_menu(),
            ATTACH => self.recent_attachments(),
            SCENE => self.reading_safe_scene_toggle(),
            ALTERNATE => self.restore_alternate_draft(),
            SERVER | LOCAL => self.resolve_draft_sync(id == SERVER),
            _ => {}
        }
    }
}
