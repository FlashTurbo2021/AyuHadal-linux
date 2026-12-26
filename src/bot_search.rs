//! Explicit search of the current bot's seven-day cache. Local previews and
//! jumps never fetch messages from Telegram or bypass the cache's retention.
use super::*;
use crate::{find::ResultRow, resume::BotCache};
use unicode_segmentation::UnicodeSegmentation;

fn excerpt(text: &str, query: &str) -> Option<String> {
    if text.is_empty() || query.is_empty() || text == crate::preview_privacy::HIDDEN {
        return None;
    }
    let lower = text.to_lowercase();
    let at = lower.find(query)?;
    // Lowercasing may expand a codepoint. Only cut at original grapheme
    // boundaries and never use a transformed byte index in the source.
    let before = lower[..at].chars().count();
    let skip = before.saturating_sub(28);
    let mut skipped = 0;
    let mut clusters = text.graphemes(true).skip_while(|g| {
        skipped += g.chars().count();
        skipped <= skip
    });
    let mut detail = String::new();
    if skip > 0 {
        detail.push('…');
    }
    for g in clusters.by_ref().take(128) {
        if g.contains(['\r', '\n', '\t']) {
            detail.push(' ');
        } else {
            detail.push_str(g);
        }
    }
    if clusters.next().is_some() {
        detail.push('…');
    }
    Some(detail)
}

fn allowed(
    cache: &BotCache,
    chat: i64,
    v: &serde_json::Value,
    min: i64,
) -> Option<dialogs::Message> {
    if cache.is_protected(chat)
        || crate::secret_data::is_secret(chat)
        || live::number(&v["date"]) < min
        || v["can_be_saved"] != true
    {
        return None;
    }
    dialogs::message(v).filter(|m| {
        m.chat_id == chat
            && m.id > 0
            && !m.protected
            && !m.restricted
            && !m.local_deleted
            && !m.pending
            && !m.failed
    })
}

impl App {
    pub(crate) unsafe fn search_local_bot_messages(&self, global: bool) {
        let session = self.profile();
        let chat = self.model.borrow().current_id();
        if self.locked.get() || !self.resume.borrow().bot_loaded || (!global && chat.is_none()) {
            return;
        }
        let was = self.busy.replace(true);
        let scope = if global {
            "Во всех чатах бота"
        } else {
            "В текущем чате бота"
        };
        let answer = modal::prompt(
            self.hwnd,
            scope,
            "Поиск по тексту сохранённых сообщений за последние 7 дней на этом компьютере.",
            false,
            256,
        );
        self.busy.set(was || self.locked.get());
        let Some(query) = answer
            .map(|q| q.trim().to_lowercase())
            .filter(|q| !q.is_empty())
        else {
            return;
        };
        if self.locked.get()
            || self.profile() != session
            || self.model.borrow().current_id() != chat
        {
            return;
        }
        self.show_topics(false);
        SetWindowTextW(self.search, accounts::wide(&query).as_ptr());
        let r = self.resume.borrow();
        let mut m = self.model.borrow_mut();
        if !r.bot_loaded || !m.bot || !m.ready || m.stream {
            return;
        }
        let min = crate::resume::cutoff();
        let mut hits = Vec::new();
        // The entire cache is bounded by both bytes and rows. No index
        // survives a deletion, profile switch or the end of the search.
        let (lo, hi) = if global {
            (i64::MIN, i64::MAX)
        } else {
            (chat.unwrap_or_default(), chat.unwrap_or_default())
        };
        for (&(id, mid), raw) in r.bot.range((lo, i64::MIN)..=(hi, i64::MAX)) {
            if r.dev_archive.policy.denied(id) {
                continue;
            }
            let Some(c) = m
                .ids
                .get(&id)
                .and_then(|i| m.chats.get(*i))
                .filter(|c| !c.private)
            else {
                continue;
            };
            let Some(msg) = allowed(&r.bot, id, raw, min) else {
                continue;
            };
            let text = rich::preview_message(&msg);
            let Some(detail) = excerpt(&text, &query) else {
                continue;
            };
            hits.push((
                msg.date,
                m.author(&msg),
                ResultRow {
                    chat: id,
                    id: mid,
                    topic: 0,
                    contact: false,
                    title: c.name.clone(),
                    detail,
                },
            ));
        }
        hits.sort_unstable_by_key(|(date, _, row)| std::cmp::Reverse((*date, row.id, row.chat)));
        m.find.start("Локально · 7 дней");
        m.find.watch_bot(&r);
        for (date, author, row) in hits {
            let (id, mid) = (row.chat, row.id);
            m.find.push(row);
            m.find
                .add_context(id, mid, date, author, String::new(), &query);
        }
        drop(m);
        drop(r);
        self.left_redraw();
        SetFocus(self.search);
    }

    pub(crate) unsafe fn refresh_local_bot_search(&self) {
        let changed = self
            .model
            .borrow_mut()
            .find
            .validate_bot(&self.resume.borrow());
        if changed {
            self.left_redraw();
        }
    }

    pub(crate) unsafe fn local_bot_result(&self, row: &ResultRow) {
        let valid = {
            let m = self.model.borrow();
            let r = self.resume.borrow();
            let key = (row.chat, row.id);
            !self.locked.get()
                && m.ready
                && m.bot
                && !m.stream
                && r.bot_loaded
                && !r.dev_archive.policy.denied(row.chat)
                && m.ids
                    .get(&row.chat)
                    .and_then(|i| m.chats.get(*i))
                    .is_some_and(|c| !c.private)
                && r.bot
                    .range(key..=key)
                    .next()
                    .and_then(|(_, v)| allowed(&r.bot, row.chat, v, crate::resume::cutoff()))
                    .is_some()
        };
        if valid {
            self.jump(row.chat, row.id, true);
        } else {
            self.model.borrow_mut().find.reset();
            self.left_redraw();
            if !self.locked.get() {
                self.alert("Локальное сообщение больше недоступно.");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn active_search_drops_edits_revocations_and_expired_rows_without_changing_other_results() {
    use serde_json::json;
    let mut r = crate::resume::Resume::default();
    let mut search = crate::find::Search::default();
    r.bot_loaded = true;
    search.start("Локально");
    for id in 1..=4 {
        r.bot.event(
            &json!({"@type":"message","chat_id":id,"id":2,"date":id+100,
            "can_be_saved":true,"content":{"@type":"messageText","text":{"text":"макет"}}}),
            0,
        );
        search.push(ResultRow {
            chat: id,
            id: 2,
            title: "Чат".into(),
            detail: "макет".into(),
            topic: 0,
            contact: false,
        });
        search.add_context(id, 2, id + 100, "Имя".into(), String::new(), "макет");
    }
    search.watch_bot(&r);
    search.selected = 3;
    r.bot.event(
        &json!({"@type":"updateMessageContent","chat_id":2,"message_id":2,
        "new_content":{"@type":"messageText","text":{"text":"новый"}}}),
        0,
    );
    r.bot.event(
        &json!({"@type":"updateMessageIsPinned","chat_id":4,"message_id":2,"is_pinned":true}),
        0,
    );
    r.bot.prune(102);
    r.dev_archive.policy.event(
        &json!({"@type":"chat","id":3,"type":{"@type":"chatTypePrivate"},
        "has_protected_content":true}),
    );
    assert!(search.validate_bot(&r));
    assert_eq!(search.rows.len(), 1);
    assert_eq!(search.rows[search.selected].chat, 4);
    assert!(!search.validate_bot(&r));
    r.bot.event(
        &json!({"@type":"updateDeleteMessages","chat_id":4,"message_ids":[2]}),
        0,
    );
    assert!(search.validate_bot(&r));
    assert!(search.rows.is_empty() && !search.has_context());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_unexpired_bot_messages_are_searchable() {
        let mut c = BotCache::default();
        let raw = serde_json::json!({"@type":"message","chat_id":100,"id":2,"date":500,
            "can_be_saved":true,"content":{"@type":"messageText","text":{"text":"Встреча 👩‍💻 в четверг"}}});
        c.event(&raw, 100);
        assert!(allowed(&c, 100, &raw, 501).is_none());
        let msg = allowed(&c, 100, &raw, 500).unwrap();
        assert_eq!(
            excerpt(&rich::preview_message(&msg), "встреча").unwrap(),
            "Встреча 👩‍💻 в четверг"
        );
        assert!(excerpt(crate::preview_privacy::HIDDEN, "код").is_none());
        c.event(&serde_json::json!({"@type":"updateChatHasProtectedContent","chat_id":100,"has_protected_content":true}), 100);
        assert!(allowed(&c, 100, &raw, 100).is_none());
    }
}
