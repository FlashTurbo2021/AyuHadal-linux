//! Explicit overflow queue. Never starts another transfer for an occupied
//! file ID. Revalidate each entry against Telegram before taking a slot.
use super::*;

pub(super) const ACTIVE: usize = 16;
const LIMIT: usize = 48;
const TIMEOUT: Duration = Duration::from_secs(20);

impl Files {
    pub(super) fn occupied(&self, file: i64) -> Option<u64> {
        self.waiting_for(file)
            .map(|t| t.key)
            .or_else(|| self.copies.iter().find(|c| c.file == file).map(|c| c.key))
            .or_else(|| {
                self.clipboard
                    .as_ref()
                    .filter(|j| j.file == file)
                    .and_then(|j| j.meta.as_ref().map(|m| m.key))
            })
            .or_else(|| {
                self.cancel_pending
                    .get(&file)
                    .and_then(|(row, _, _)| row.as_ref().map(|r| r.key))
            })
    }

    pub(super) fn clear_backlog_probe(&mut self) {
        if self
            .backlog_probe
            .is_some_and(|(key, _, _)| self.backlog.front().is_none_or(|(_, t)| t.key != key))
        {
            self.backlog_probe = None;
        }
    }
}

impl App {
    pub(crate) fn transfer_queue_position(&self, key: u64) -> Option<usize> {
        self.files
            .borrow()
            .backlog
            .iter()
            .position(|(_, t)| t.key == key)
            .map(|n| n + 1)
    }

    pub(super) unsafe fn show_occupied(&self, key: u64) {
        if self.transfers_scope().is_some() && self.transfer_rows().iter().any(|r| r.key == key) {
            self.transfer_manager_at(Some(key));
        } else {
            self.alert("Файл уже загружается или проверяется.");
        }
    }

    pub(super) unsafe fn offer_queue(&self, file: i64, task: Waiting) -> bool {
        let Some(scope) = self.transfers_scope() else {
            if task.goal != Goal::Listen { self.alert("Дождись завершения текущих загрузок."); }
            return false;
        };
        let len = self.files.borrow().backlog.len();
        if len >= LIMIT || task.meta.is_none() || !self.file_tools_allowed(task.chat) {
            if task.goal == Goal::Listen { return false; }
            self.alert(if len >= LIMIT {
                "Очередь заполнена. Освободи место в «Передачах»."
            } else {
                "Для этого файла очередь недоступна. Дождись завершения одной из загрузок."
            });
            return false;
        }
        let revision = self.transfer_revision(task.chat, task.id);
        let label = crate::transfer_data::purpose(task.goal.key());
        if task.goal != Goal::Listen && !self.approve("Все 16 загрузок заняты",
            &format!("{label} · очередь №{}. Перед началом проверим доступ заново. Отменить можно в «Передачах».", len + 1),
            "В очередь")
            || self.transfers_scope().as_ref() != Some(&scope)
            || self.transfer_revision(task.chat, task.id) != revision
            || !self.file_tools_allowed(task.chat) { return false }
        let mut f = self.files.borrow_mut();
        if f.secret_excluded(file) || f.occupied(file).is_some() || f.backlog.len() >= LIMIT {
            return false;
        }
        f.backlog.push_back((file, task));
        drop(f);
        SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
        self.redraw();
        true
    }

    pub(super) unsafe fn pump_backlog(&self) {
        let mut f = self.files.borrow_mut();
        f.clear_backlog_probe();
        if f.backlog.is_empty() || self.locked.get() || self.busy.get() {
            return;
        }
        if let Some((_, _, sent)) = f.backlog_probe {
            if sent.elapsed() < TIMEOUT {
                SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 500, None);
                return;
            }
            f.backlog_probe = None;
            let lost = f.backlog.pop_front();
            drop(f);
            if let Some((_, task)) = lost {
                self.backlog_failed(task, Phase::Unknown);
            }
            return;
        }
        if f.manual.len() >= ACTIVE {
            return;
        }
        let Some((_, task)) = f.backlog.front() else {
            return;
        };
        let token = TRANSFER_SERIAL.fetch_add(1, Ordering::Relaxed);
        if self.send(
            json!({"@type":"getMessage", "chat_id":task.chat, "message_id":task.id,
            "@extra":{"op":"queued_transfer","token":token}}),
        ) {
            f.backlog_probe = Some((task.key, token, Instant::now()));
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 500, None);
        } else {
            let lost = f.backlog.pop_front();
            drop(f);
            if let Some((_, task)) = lost {
                self.backlog_failed(task, Phase::Unknown);
            }
        }
    }

    pub(super) unsafe fn wake_backlog(&self) {
        let f = self.files.borrow();
        if !f.backlog.is_empty() && f.manual.len() < ACTIVE {
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
        }
    }

    unsafe fn backlog_failed(&self, task: Waiting, phase: Phase) {
        self.audio_fail(task.chat, task.id);
        self.terminal_transfer(task.meta, phase, None);
        self.wake_backlog();
        self.redraw();
    }

    pub(super) unsafe fn backlog_checked(&self, v: &Value) {
        let mut f = self.files.borrow_mut();
        let Some((key, token, sent)) = f.backlog_probe else {
            return;
        };
        if v["@extra"]["token"].as_u64() != Some(token) {
            return;
        }
        f.backlog_probe = None;
        if f.manual.len() >= ACTIVE || f.backlog.front().is_none_or(|(_, t)| t.key != key) {
            drop(f);
            self.wake_backlog();
            return;
        }
        let Some((id, mut task)) = f.backlog.pop_front() else {
            return;
        };
        let denied = f.secret_excluded(id);
        drop(f);
        let msg = dialogs::message(v).filter(|m| {
            !denied
                && sent.elapsed() < TIMEOUT
                && (m.chat_id, m.id) == (task.chat, task.id)
                && archive_data::message_allowed(v)
                && self.media_visible(m)
                && self.export_allowed(task.chat)
                && self.file_tools_allowed(task.chat)
        });
        let Some(a) = msg
            .as_ref()
            .and_then(|m| m.attachment.as_ref())
            .filter(|a| a.file.id == id && !a.spoiler)
        else {
            self.backlog_failed(task, Phase::Error);
            return;
        };
        let mut f = self.files.borrow_mut();
        f.remember_checked(a.file.clone());
        let file = f.latest(&a.file).clone();
        if !file.path.is_empty() && file_tools::fingerprint(&file.path).is_some() {
            f.ready.push((task, id, file.path));
        } else {
            let joined = file.active && !f.autos.contains_key(&id);
            if !joined && !self.send(media::download(id, 28)) {
                drop(f);
                self.backlog_failed(task, Phase::Error);
                return;
            }
            task.initiated = !joined;
            task.since = Instant::now();
            if joined {
                f.manual_ack.insert(id);
            } else {
                f.manual_ack.remove(&id);
            }
            f.autos.remove(&id);
            f.visible.remove(&id);
            f.queued.remove(&id);
            f.retry.remove(&id);
            f.paused.remove(&id);
            f.manual.insert(id, task);
        }
        drop(f);
        self.finish_waiting();
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(id: i64) -> Waiting {
        Waiting {
            chat: 1,
            id,
            key: id as u64,
            goal: Goal::Fetch,
            neutral: true,
            initiated: false,
            clipboard_sequence: 0,
            created: 0,
            meta: None,
            since: Instant::now(),
        }
    }

    #[test]
    fn seventeenth_is_unique_and_cancelling_it_invalidates_the_probe() {
        let mut f = Files::default();
        for n in 1..=ACTIVE as i64 {
            f.manual.insert(n, task(n));
        }
        f.backlog.push_back((17, task(17)));
        f.backlog.push_back((18, task(18)));
        f.backlog_probe = Some((17, 100, Instant::now()));
        assert_eq!(f.occupied(17), Some(17));
        assert_eq!(f.occupied(18), Some(18));
        assert_eq!(f.occupied(19), None);
        f.backlog.pop_front();
        f.clear_backlog_probe();
        assert_eq!(f.occupied(17), None);
        assert!(f.backlog_probe.is_none());
        assert_eq!(f.manual.len(), 16);
    }
}
