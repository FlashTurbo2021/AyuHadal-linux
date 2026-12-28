//! Background saves, their acknowledgements, and the locked exit path.
//! A privacy-fence acknowledgement alone never means the draft is on disk.
use super::*;

pub(super) const HEIGHT: i32 = 34;

#[derive(Default)]
pub(super) struct DraftSave {
    pub(super) revision: u64,
    pub(super) failed: bool,
    pub(super) pending: Option<(u64, crate::resume_writer::Ticket)>,
}

impl App {
    unsafe fn show_save_failure(&self, failed: bool) {
        let mut r = self.resume.borrow_mut();
        if !r.loaded || r.draft_save.failed == failed {
            return;
        }
        r.draft_save.failed = failed;
        drop(r);
        self.redraw();
    }

    pub unsafe fn checkpoint(&self) -> Result<(), String> {
        if self.saving_ui.get() {
            return Err("Сохранение уже выполняется.".into());
        }
        let result = self.checkpoint_impl(true, None);
        self.resume.borrow_mut().draft_save.pending = None;
        self.show_save_failure(result.is_err());
        result
    }

    pub unsafe fn checkpoint_later(&self) -> Result<(), String> {
        if self.saving_ui.get() {
            return Ok(());
        }
        let result = self.checkpoint_impl(false, None);
        if result.is_err() {
            // An older successful write cannot clear a newer failure to enqueue.
            self.resume.borrow_mut().draft_save.pending = None;
            self.show_save_failure(true);
        }
        result
    }

    pub(super) unsafe fn poll_draft_save(&self) {
        let (revision, result, failed) = {
            let mut r = self.resume.borrow_mut();
            let state = &mut r.draft_save;
            let Some((revision, ticket)) = state.pending.as_mut() else {
                return;
            };
            let Some(result) = ticket.poll() else { return };
            let revision = *revision;
            state.pending = None;
            (revision, result, state.failed)
        };
        if result.is_err() {
            self.show_save_failure(true);
            return;
        }
        if failed {
            // The user may have continued typing while the disk was busy.
            if self.stash_impl(false).is_err() {
                return;
            }
            if self.resume.borrow().draft_save.revision != revision {
                let _ = self.checkpoint_later();
            } else {
                self.show_save_failure(false);
            }
        }
    }

    pub(crate) fn save_notice(&self) -> Option<(&'static str, &'static str)> {
        if self.locked.get() {
            return None;
        }
        let r = self.resume.try_borrow().ok()?;
        if r.load_failed {
            Some(("Данные не открыты", "Проверить снова"))
        } else if r.draft_save.failed {
            Some(("Не сохранено", "Повторить"))
        } else if r.quick_unseen {
            Some(("Ответ не отправлен", "Как вернуть"))
        } else if r.unknown_unseen > 0 {
            Some(("Отправка не подтверждена", "Подробнее"))
        } else {
            None
        }
    }

    pub(crate) fn save_notice_rect(&self, m: &Model) -> Option<[i32; 4]> {
        self.save_notice()?;
        let g = self.geo.get();
        Some([
            g.side,
            HEAD + self.pin_strip_height(m),
            g.w - g.side,
            HEIGHT,
        ])
    }

    pub(crate) unsafe fn draw_save_notice(&self, p: &Pen, m: &Model, t: &view::Theme) {
        let Some([x, y, w, h]) = self.save_notice_rect(m) else {
            return;
        };
        let Some((title, action)) = self.save_notice() else {
            return;
        };
        let button = (p.label_width(action, SUB, h) + 22).min(w / 2);
        p.fill(x, y, w, h, t.field);
        p.text(x + 10, y, w - button - 22, h, title, SUB, t.danger, DT_LEFT);
        p.pill(
            x + w - button - 6,
            y + 3,
            button,
            h - 6,
            (h - 6) / 2,
            t.picked,
            t.field,
        );
        p.text(
            x + w - button - 6,
            y + 3,
            button,
            h - 6,
            action,
            SUB,
            t.accent,
            DT_CENTER,
        );
    }

    pub(crate) unsafe fn retry_local_save(&self) {
        if self.locked.get() || self.busy.get() || self.saving_ui.get() {
            return;
        }
        if self.resume.borrow().load_failed {
            self.retry_profile_load();
        } else if self.resume.borrow().quick_unseen && !self.resume.borrow().draft_save.failed {
            {
                let mut r = self.resume.borrow_mut();
                r.quick_unseen = false;
                for v in &mut r.recover {
                    if v["quick_unseen"] == true {
                        v["quick_unseen"] = Value::Null;
                    }
                }
            }
            self.redraw();
            self.alert(&format!("Ответ не отправлен. Верни его в исходном чате или теме сочетанием {}. Автоповтора нет.",
                self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
            let _ = self.checkpoint_later();
        } else if self.resume.borrow().unknown_unseen > 0 && !self.resume.borrow().draft_save.failed
        {
            let count = std::mem::take(&mut self.resume.borrow_mut().unknown_unseen);
            self.redraw();
            self.alert(&format!("Без подтверждения осталось сообщений: {count}. Они могли дойти до адресата. Автоповтора нет. Проверь переписку и открой очередь восстановления в исходном чате или теме сочетанием {}.",
                self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
        } else {
            if let Some(writer) = &self.resume.borrow().writer {
                writer.retry_now();
            }
            if self.checkpoint_later().is_err() {
                self.alert("Данные пока только в памяти. Проверь место на диске и доступ к папке профиля, затем повтори сохранение.");
            }
        }
    }

    pub(crate) unsafe fn confirm_locked_close(&self) -> bool {
        if !self.locked.get() || IsWindowEnabled(self.hwnd) == 0 {
            return false;
        }
        let pending = self.book.borrow().pending() > 0
            || self.resume.borrow().scheduled.submitted()
            || self.ui.borrow().edit.as_ref().is_some_and(|e| e.sending)
            || self.transfer_pending_count() > 0;
        if pending && !modal::confirm(self.hwnd, "Есть незавершённые операции",
            "При выходе их статус может остаться неизвестным. Автоповтора нет. Чтобы подождать, выбери отмену.",
            "Выйти") { return false; }
        if !self.locked.get() {
            return false;
        }
        if self.resume.borrow().load_failed {
            return modal::confirm(
                self.hwnd,
                "Данные не открыты",
                "Сохранённая копия не изменена. Закрыть Hadal?",
                "Выйти",
            );
        }
        self.transfer_retire_snapshot();
        if self.checkpoint().is_ok() {
            return true;
        }
        modal::confirm_danger(self.hwnd, "Не удалось записать данные",
            "Hadal остаётся заблокированным. Освободи место и повтори выход. При выходе без сохранения последние изменения могут потеряться.",
            "Выйти без сохранения")
    }
}
