//! Search in bounded runs, retaining the exact TDLib cursor between runs.
use super::*;
const BUDGET: u16 = 250;

#[derive(Clone)]
pub(super) struct UnreadSeek {
    pub(super) key: Key,
    token: u64,
    profile: String,
    boundary: i64,
    from: i64,
    best: Option<i64>,
    pages: u16,
    paused: bool,
}

impl UnreadSeek {
    fn page(&mut self, rows: &[Value]) -> bool {
        let mut next = None;
        for row in rows {
            if live::number(&row["chat_id"]) != self.key.chat || row["@type"] != "message" {
                continue;
            }
            if self.key.topic > 0
                && !row["topic_id"].is_null()
                && (row["topic_id"]["@type"] != "messageTopicForum"
                    || live::number(&row["topic_id"]["forum_topic_id"])
                        != i64::from(self.key.topic))
            {
                continue;
            }
            let id = live::number(&row["id"]);
            if id <= 0 {
                continue;
            }
            if id > self.boundary && row["is_outgoing"] == false && row["sending_state"].is_null() {
                self.best = Some(self.best.map_or(id, |n| n.min(id)));
            }
            if self.boundary > 0 && id > self.from {
                next = Some(next.map_or(id, |n: i64| n.max(id)));
            } else if self.boundary == 0 && (self.from == 0 || id < self.from) {
                next = Some(next.map_or(id, |n| n.min(id)));
            }
        }
        if self.boundary > 0 && self.best.is_some() {
            return false;
        }
        let Some(next) = next else { return false };
        self.from = next;
        self.pages += 1;
        self.paused = self.pages >= BUDGET;
        true
    }

    fn same_context(&self, a: &App) -> bool {
        let m = a.model.borrow();
        !a.locked.get()
            && a.nav_profile() == self.profile
            && m.current_id() == Some(self.key.chat)
            && m.selected().is_some_and(|c| {
                c.forum.active == self.key.topic
                    && unread_boundary(&m)
                        .is_some_and(|(boundary, count)| count > 0 && boundary == self.boundary)
            })
    }
}

impl App {
    pub unsafe fn history_jump_menu(&self) {
        let (first, leave, latest) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            (
                unread_boundary(&m).is_some_and(|(_, n)| n > 0),
                self.history_leave_position(&m).is_some(),
                self.scroll.get() > 0 || c.newer,
            )
        };
        let mut items = Vec::new();
        if let Some(seek) = self.nav.unread_seek.borrow().as_ref() {
            if seek.paused {
                items.push((7, "Продолжить поиск непрочитанных".into()));
                if seek.best.is_some() {
                    items.push((8, "К ближайшему найденному".into()));
                }
            }
            items.push((6, "Отменить поиск".into()));
        } else if first {
            items.push((1, "К первому непрочитанному".into()));
        }
        if latest || !first {
            items.push((2, "К последнему сообщению".into()));
        }
        if leave {
            items.push((3, "К месту ухода".into()));
        }
        if self.nav_can_back() {
            items.push((4, "← Назад по переходам".into()));
        }
        if self.nav_can_forward() {
            items.push((5, "Вперёд по переходам →".into()));
        }
        let g = self.geo.get();
        let scope = (
            self.nav_profile(),
            self.model.borrow().current_id(),
            self.current_topic(),
        );
        self.busy.set(true);
        let pick = popup::show(self.hwnd, &items, g.s(g.w - 193), g.s(54));
        self.busy.set(self.locked.get());
        if self.locked.get()
            || scope
                != (
                    self.nav_profile(),
                    self.model.borrow().current_id(),
                    self.current_topic(),
                )
        {
            return;
        }
        match pick {
            1 => self.history_first_unread(),
            2 => self.history_latest(true),
            3 => self.history_leave(),
            4 => self.nav_step(false),
            5 => self.nav_step(true),
            6 => {
                self.nav_cancel_seek();
                self.redraw();
            }
            7 | 8 => self.resume_unread(pick == 8),
            _ => {}
        }
    }

    pub unsafe fn history_first_unread(&self) {
        if self
            .nav
            .unread_seek
            .borrow()
            .as_ref()
            .is_some_and(|s| s.paused && s.same_context(self))
        {
            self.resume_unread(false);
            return;
        }
        let m = self.model.borrow();
        let Some(c) = m.selected() else { return };
        let Some(chat) = m.current_id() else { return };
        let Some((boundary, count)) = unread_boundary(&m) else {
            return;
        };
        if count == 0 {
            return;
        }
        let key = Key {
            chat,
            topic: c.forum.active,
        };
        let loaded = c
            .recent
            .iter()
            .find(|r| {
                r.data.id > boundary
                    && !r.data.out
                    && !r.data.pending
                    && !r.data.failed
                    && !r.data.local_deleted
            })
            .map(|r| r.data.id);
        let oldest = c
            .recent
            .iter()
            .find(|r| !r.data.local_deleted && r.data.id > 0)
            .map_or(0, |r| r.data.id);
        let proven = !c.has_more || boundary > 0 && oldest > 0 && oldest <= boundary;
        let bot = m.bot;
        drop(m);
        self.nav_leave_current(true);
        self.nav.suppress_read.set(true);
        if let Some(row) = loaded.filter(|_| proven || bot) {
            self.nav_apply_view(View {
                key,
                row,
                y: HEAD + 55,
                offset: 0,
                latest: false,
            });
            return;
        }
        if bot {
            return;
        }
        self.request_unread(UnreadSeek {
            token: 0,
            profile: self.nav_profile(),
            key,
            boundary,
            from: if boundary > 0 {
                boundary
            } else {
                oldest.max(0)
            },
            best: if boundary == 0 { loaded } else { None },
            pages: 0,
            paused: false,
        });
    }

    unsafe fn request_unread(&self, mut seek: UnreadSeek) {
        if !seek.same_context(self) {
            self.nav_cancel_seek();
            return;
        }
        let token = self.nav.seek_token.get().wrapping_add(1).max(1);
        self.nav.seek_token.set(token);
        seek.token = token;
        let mut req = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            c.forum.history(seek.key.chat, seek.from)
        };
        if seek.boundary > 0 {
            req["offset"] = json!(-39);
        }
        req["limit"] = json!(40);
        req["@extra"] = json!({"op":"nav_first_unread","token":token,"chat":seek.key.chat,"topic":seek.key.topic});
        let first = seek.pages == 0;
        if !self.send(req) {
            seek.paused = true;
            self.nav.unread_seek.replace(Some(seek));
            self.alert("Не удалось запросить историю. Продолжи поиск из меню переходов.");
            self.redraw();
            return;
        }
        self.nav.unread_seek.replace(Some(seek));
        if first {
            self.redraw();
        }
    }

    unsafe fn resume_unread(&self, nearest: bool) {
        let Some(mut seek) = self.nav.unread_seek.take() else {
            return;
        };
        if !seek.same_context(self) {
            self.redraw();
            return;
        }
        if nearest {
            if let Some(row) = seek.best {
                self.nav_apply_view(View {
                    key: seek.key,
                    row,
                    y: HEAD + 55,
                    offset: 0,
                    latest: false,
                });
                self.redraw();
                return;
            }
        }
        seek.paused = false;
        seek.pages = 0;
        self.request_unread(seek);
    }

    pub unsafe fn nav_unread_event(&self, v: &Value) -> bool {
        if v["@extra"]["op"] != "nav_first_unread" {
            return false;
        }
        let Some(mut seek) = self.nav.unread_seek.take() else {
            return true;
        };
        if seek.paused || v["@extra"]["token"].as_u64() != Some(seek.token) {
            self.nav.unread_seek.replace(Some(seek));
            return true;
        }
        if !seek.same_context(self) {
            self.redraw();
            return true;
        }
        let Some(rows) = v["messages"]
            .as_array()
            .filter(|_| v["@type"] == "messages")
        else {
            seek.paused = true;
            self.nav.unread_seek.replace(Some(seek));
            self.alert("Telegram не вернул страницу. Курсор сохранён в меню переходов.");
            self.redraw();
            return true;
        };
        if seek.page(rows) {
            if seek.paused {
                self.nav.unread_seek.replace(Some(seek));
                self.redraw();
                if !self.busy.get() && !self.panel.open() {
                    self.history_jump_menu();
                }
            } else {
                self.request_unread(seek);
            }
        } else {
            if let Some(row) = seek.best {
                self.nav_apply_view(View {
                    key: seek.key,
                    row,
                    y: HEAD + 55,
                    offset: 0,
                    latest: false,
                });
            } else {
                self.alert("Нет подтверждённого непрочитанного сообщения.");
            }
            self.redraw();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_and_best_survive_two_hundred_fifty_pages() {
        let mut s = UnreadSeek {
            key: Key { chat: 8, topic: 7 },
            token: 1,
            profile: "a".into(),
            boundary: 0,
            from: 900,
            best: None,
            pages: 0,
            paused: false,
        };
        let row = |id: i64, topic: i32| {
            json!({"@type":"message","chat_id":8,"id":id,"is_outgoing":false,
            "topic_id":{"@type":"messageTopicForum","forum_topic_id":topic}})
        };
        for n in 1..=250 {
            assert!(s.page(&[row(900 - n, 7), row(3, 9)]));
            assert_eq!(s.paused, n == 250);
        }
        assert_eq!((s.from, s.best), (650, Some(650)));
        s.pages = 0;
        s.paused = false;
        assert!(s.page(&[row(649, 7), row(640, 7)]));
        assert_eq!((s.from, s.best), (640, Some(640)));
        assert!(!s.page(&[row(640, 7)]));
    }
}
