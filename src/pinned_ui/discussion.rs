//! Context for a linked discussion. Use only a row already in memory.
//! The strip never performs an unscoped group or channel history request.
use super::*;

pub(super) struct Origin<'a> {
    pub chat: i64,
    pub post: i64,
    name: &'a str,
    message: Option<&'a dialogs::Message>,
}

impl App {
    pub(super) fn discussion_origin<'a>(&self, m: &'a Model) -> Option<Origin<'a>> {
        let c = m.selected()?;
        let scope = c.forum.scope.as_ref().filter(|s| s.discussion())?;
        if self.locked.get()
            || self.banner.session_locked.get()
            || !m.ready
            || m.stream
            || m.demo
            || m.bot
            || m.current_id() != Some(scope.chat)
        {
            return None;
        }
        let channel = m.chats.get(*m.ids.get(&scope.origin_chat)?)?;
        let d = channel.real.as_ref()?;
        if d.id != scope.origin_chat || d.kind != "channel" {
            return None;
        }
        let resume = self.resume.try_borrow().ok()?;
        let policy = &resume.dev_archive.policy;
        if policy.view_denied(scope.origin_chat)
            || (policy.view_denied(scope.chat) && m.discussion_guest(scope.chat).is_none())
        {
            return None;
        }
        let message = if c.private
            || channel.private
            || channel.blocked
            || policy.denied(scope.origin_chat)
            || policy.denied(scope.chat)
        {
            None
        } else {
            // Inactive chats retain at most three rows. Never traverse the
            // discussion to reconstruct a post or retain a second copy of it.
            channel
                .recent
                .iter()
                .rev()
                .take(3)
                .map(|row| &row.data)
                .find(|p| {
                    p.id == scope.origin_message && p.chat_id == scope.origin_chat && p.channel_post
                })
                .filter(|p| {
                    !p.protected && !p.restricted && !p.local_deleted && !p.failed && !p.pending
                })
        };
        Some(Origin {
            chat: d.id,
            post: scope.origin_message,
            name: &channel.name,
            message,
        })
    }
}

impl Origin<'_> {
    pub(super) fn rect(&self, g: Geo) -> [i32; 4] {
        [g.side, HEAD, g.w - g.side, HEIGHT]
    }

    fn excerpt(&self) -> String {
        let Some(p) = self.message else {
            return "Перейти к публикации".into();
        };
        if p.attachment.as_ref().is_some_and(|f| f.spoiler) {
            return "Медиа под спойлером".into();
        }
        let s = crate::rich::preview_message(p);
        if s.trim().is_empty() {
            return "Перейти к публикации".into();
        }
        crate::notice_data::safe_text(&s, 148)
    }

    pub(super) fn accessible(&self, g: Geo) -> (String, String, [i32; 4], bool) {
        (
            format!("pin:origin:{}:{}", self.chat, self.post),
            format!("К публикации в канале {}. {}", self.name, self.excerpt()),
            self.rect(g),
            false,
        )
    }

    pub(super) unsafe fn paint(&self, p: &Pen, t: &view::Theme) {
        let [x, y, w, h] = self.rect(p.g);
        if w < 72 || RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
            return;
        }
        p.fill(x, y, w, h, t.base);
        p.fill(x, y + h - 1, w, 1, t.line);
        p.pill(x + 15, y + 7, 3, h - 14, 2, t.accent, t.base);
        let left = x + 27;
        let right = x + w - 48;
        let count = self
            .message
            .and_then(|m| m.comments.as_ref())
            .filter(|c| c.count > 0)
            .map(|c| history::comment_label(c.count));
        let reserve = count
            .as_ref()
            .map_or(0, |s| p.label_width(s, SMALL, 21) + 14);
        let available = right - left;
        let count = if available >= reserve + 120 {
            count
        } else {
            None
        };
        let name_w = if count.is_some() {
            available - reserve
        } else {
            available
        };
        p.text(left, y + 2, name_w, 22, self.name, BOLD, t.accent, DT_LEFT);
        if let Some(count) = count {
            let start = left + p.label_width(self.name, BOLD, 22).min(name_w) + 12;
            p.text(
                start,
                y + 2,
                right - start,
                22,
                &count,
                SMALL,
                t.secondary,
                DT_LEFT,
            );
        }
        p.text(
            left,
            y + 22,
            available,
            23,
            &self.excerpt(),
            SUB,
            t.ink,
            DT_LEFT,
        );
        p.pill(x + w - 42, y + 7, 34, 34, 17, t.picked, t.base);
        p.text(
            x + w - 42,
            y + 7,
            34,
            34,
            "\u{e8a7}",
            ICON,
            t.accent,
            DT_CENTER,
        );
    }
}
