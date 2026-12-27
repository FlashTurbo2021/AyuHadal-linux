//! Manual restarts bind to a freshly resolved message. Playback waits for
//! navigation to the original row, with the same profile and attachment.
use super::*;

pub(super) struct Playback {
    scope: (String, i64),
    chat: i64,
    message: i64,
    file: i64,
    revision: u64,
    goal: Goal,
    started: Instant,
}

pub(super) struct LocalCheck {
    scope: (String, i64),
    row: TransferRow,
    revision: u64,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<crate::file_tools::LockedFile, String>>,
}

impl Drop for LocalCheck {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Goal {
    fn from_key(key: &str) -> Option<Self> {
        [
            Self::Fetch,
            Self::View,
            Self::Listen,
            Self::Save,
            Self::Copy,
            Self::Preview,
        ]
        .into_iter()
        .find(|g| g.key() == key)
    }
}

impl App {
    pub(super) unsafe fn retry_transfer(
        &self,
        row: &TransferRow,
        msg: &Message,
        scope: (String, i64),
    ) {
        let Some(goal) = Goal::from_key(&row.goal) else {
            self.alert("Действие передачи неизвестно.");
            return;
        };
        let revision = self.transfer_revision(row.chat, row.message);
        let label = crate::transfer_data::purpose(goal.key());
        let target = format!(
            "{} · {}\n{}\n\n{}",
            row.name,
            row.title,
            label,
            match goal {
                Goal::View | Goal::Listen => "Откроется исходное сообщение.",
                Goal::Save =>
                    "Повторно выбери папку и имя файла. Существующий файл потребует подтверждения.",
                Goal::Copy => "Текущее содержимое буфера будет заменено.",
                _ => "Перед началом будет проверен локальный файл.",
            }
        );
        if !self.approve("Повторить действие?", &target, "Продолжить")
            || self.transfers_scope() != Some(scope.clone())
            || self.transfer_revision(row.chat, row.message) != revision
            || !self.file_tools_allowed(row.chat)
            || self.files.borrow().secret_excluded(row.file)
        {
            return;
        }
        if matches!(goal, Goal::View | Goal::Listen) {
            if self.files.borrow().playback.is_some() {
                self.alert("Дождись перехода к предыдущему сообщению.");
                return;
            }
            if self.model.borrow().current_id() != Some(row.chat)
                || self.model.borrow().row(row.message).is_none()
            {
                self.jump(row.chat, row.message, true);
            }
            if self.transfers_scope().as_ref() != Some(&scope) {
                return;
            }
            self.files.borrow_mut().playback = Some(Playback {
                scope,
                chat: row.chat,
                message: row.message,
                file: row.file,
                goal,
                revision,
                started: Instant::now(),
            });
            self.playback_tick();
        } else {
            self.attachment_action(msg, goal);
        }
    }

    pub(super) unsafe fn playback_tick(&self) {
        let pending = self.files.borrow_mut().playback.take();
        let Some(p) = pending else { return };
        if self.transfers_scope().as_ref() != Some(&p.scope)
            || self.transfer_revision(p.chat, p.message) != p.revision
            || !self.file_tools_allowed(p.chat)
            || self.files.borrow().secret_excluded(p.file)
        {
            return;
        }
        let msg = {
            let m = self.model.borrow();
            if m.current_id() != Some(p.chat) {
                drop(m);
                self.alert("Переход к исходному чату отменён. Файл не открывался.");
                return;
            }
            m.row(p.message).map(|r| r.data.clone())
        };
        if let Some(msg) = msg {
            let valid = msg.chat_id == p.chat
                && !msg.protected
                && !msg.local_deleted
                && msg.archive_safe
                && self.media_visible(&msg)
                && msg.attachment.as_ref().is_some_and(|a| {
                    a.file.id == p.file
                        && !a.spoiler
                        && if p.goal == Goal::Listen {
                            a.inline_playable()
                        } else {
                            a.viewable()
                        }
                });
            if !valid {
                self.alert("Исходное сообщение или вложение изменилось.");
                return;
            }
            if p.goal == Goal::Listen {
                self.begin_audio_request(&msg);
            } else {
                self.attachment_action(&msg, Goal::View);
            }
        } else if p.started.elapsed() > Duration::from_secs(20) {
            self.alert("Не удалось открыть исходное сообщение. Повтори переход из «Передач».");
        } else {
            self.files.borrow_mut().playback = Some(p);
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 200, None);
        }
    }

    pub(super) unsafe fn check_interrupted(
        &self,
        row: TransferRow,
        msg: &Message,
        scope: (String, i64),
    ) {
        if !row.can_check_local() || self.files.borrow().local_check.is_some() {
            self.alert("Проверка сейчас недоступна.");
            return;
        }
        let Some(a) = msg.attachment.as_ref() else {
            return;
        };
        let source = self.files.borrow().latest(&a.file).path.clone();
        if source.is_empty() || file_tools::fingerprint(&source).is_none() {
            self.alert(
                "Оригинала нет в кэше. Проверь файл вручную или повтори сохранение в другую папку.",
            );
            return;
        }
        let path = row.path.clone();
        let revision = self.transfer_revision(row.chat, row.message);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let handle = self.hwnd as isize;
        if std::thread::Builder::new()
            .name("hadal-local-check".into())
            .spawn(move || {
                let result = (|| {
                    let local = file_tools::LockedFile::open(&path)
                        .ok_or("Файл назначения не найден или недоступен.")?;
                    let original = file_tools::LockedFile::open(&source)
                        .ok_or("Не удалось открыть оригинал из кэша.")?;
                    if local.len() != original.len()
                        || local.hash(&stop)? != original.hash(&stop)?
                    {
                        return Err(
                            "Содержимое отличается от оригинала. Файл оставлен без изменений."
                                .to_owned(),
                        );
                    }
                    Ok(local)
                })();
                if tx.send(result).is_ok() {
                    PostMessageW(handle as HWND, SAVED, 0, 0);
                }
            })
            .is_err()
        {
            self.alert("Не удалось начать проверку.");
            return;
        }
        self.files.borrow_mut().local_check = Some(LocalCheck {
            scope,
            row,
            revision,
            cancel,
            result: rx,
        });
        SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 500, None);
    }

    pub(super) unsafe fn local_check_tick(&self) {
        let check = self.files.borrow_mut().local_check.take();
        let Some(check) = check else { return };
        let row = &check.row;
        if self.transfers_scope().as_ref() != Some(&check.scope)
            || self.transfer_revision(row.chat, row.message) != check.revision
            || !self.file_tools_allowed(row.chat)
            || self.files.borrow().secret_excluded(row.file)
            || !self
                .resume
                .borrow()
                .file_tools
                .data
                .transfer_history
                .iter()
                .any(|r| r == row)
        {
            return;
        }
        let result = if self.busy.get() {
            Err(std::sync::mpsc::TryRecvError::Empty)
        } else {
            check.result.try_recv()
        };
        match result {
            Ok(Ok(_held)) => {
                self.terminal_transfer(Some(row.clone()), Phase::Done, Some(&row.path));
                self.alert("Файл уже сохранён и совпадает с оригиналом.");
            }
            Ok(Err(e)) => self.alert(&e),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.alert("Проверка файла прервана.")
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.files.borrow_mut().local_check = Some(check);
                SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 500, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_do_not_fall_back_to_download() {
        for goal in [
            Goal::Save,
            Goal::Copy,
            Goal::Preview,
            Goal::View,
            Goal::Listen,
            Goal::Fetch,
        ] {
            assert_eq!(Goal::from_key(goal.key()), Some(goal));
        }
        assert_eq!(Goal::from_key("unknown"), None);
    }
}
