//! Clipboard output is a two-phase operation. Preparing the DIB may outlive
//! the active chat. Only the original session and a fresh Telegram response
//! authorize the final write, and a newer clipboard always needs consent.
use super::*;
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

pub(super) struct ClipboardJob {
    pub(super) message: Message,
    pub(super) file: i64,
    pub(super) path: String,
    pub(super) meta: Option<TransferRow>,
    phase: ClipboardPhase,
    revision: u64,
    profile: String,
    cancel: Arc<AtomicBool>,
    sequence: u32,
    _locked: Arc<crate::file_tools::LockedFile>,
}

enum ClipboardPhase {
    Preparing(Receiver<Result<Vec<u8>, String>>),
    Ready(Vec<u8>),
    Checking {
        data: Vec<u8>,
        token: u64,
        sent: Instant,
    },
}
impl Drop for ClipboardJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl ClipboardJob {
    fn matches(&self, msg: &Message) -> bool {
        msg.id == self.message.id
            && msg.chat_id == self.message.chat_id
            && !msg.protected
            && !msg.restricted
            && !msg.local_deleted
            && msg
                .attachment
                .as_ref()
                .is_some_and(|a| a.file.id == self.file && a.file.path == self.path)
    }
}

pub(super) unsafe fn sequence(goal: Goal) -> u32 {
    if goal == Goal::Copy {
        GetClipboardSequenceNumber()
    } else {
        0
    }
}

impl App {
    pub(super) unsafe fn copy_to_clipboard_async(
        &self,
        msg: &Message,
        media: &Attachment,
        path: &str,
        meta: Option<TransferRow>,
        sequence: u32,
    ) -> Result<(), String> {
        if self.files.borrow().clipboard.is_some() {
            return Err("Уже готовится другое изображение для буфера обмена.".into());
        }
        let locked = Arc::new(
            crate::file_tools::LockedFile::open(path)
                .ok_or("Файл изображения недоступен или изменяется.")?,
        );
        if locked.len() > 8 * 1024 * 1024 {
            return Err("Изображение превышает лимит копирования 8 МиБ.".into());
        }
        let source = path.to_owned();
        let held = locked.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let hwnd = self.hwnd as isize;
        std::thread::Builder::new()
            .name("hadal-clipboard-image".into())
            .spawn(move || {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let result = pictures::prepare_clipboard_image(&source);
                if !cancel.load(Ordering::Acquire) && tx.send(result).is_ok() {
                    PostMessageW(hwnd as HWND, SAVED, 0, 0);
                }
                drop(held);
            })
            .map_err(|_| "Не удалось начать подготовку изображения.")?;
        let revision = self.transfer_revision(msg.chat_id, msg.id);
        self.files.borrow_mut().clipboard = Some(ClipboardJob {
            phase: ClipboardPhase::Preparing(rx),
            message: msg.clone(),
            file: media.file.id,
            path: path.into(),
            revision,
            profile: self.profile().map(|p| p.id).unwrap_or_default(),
            sequence,
            meta,
            cancel: stop,
            _locked: locked,
        });
        SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
        Ok(())
    }

    fn clipboard_valid(&self, job: &ClipboardJob) -> bool {
        let msg = &job.message;
        !self.locked.get()
            && !job.cancel.load(Ordering::Acquire)
            && self.profile().map(|p| p.id).unwrap_or_default() == job.profile
            && self.transfer_revision(msg.chat_id, msg.id) == job.revision
            && !self.files.borrow().secret_excluded(job.file)
            && self.export_allowed(msg.chat_id)
            && self.media_visible(msg)
    }

    pub(super) unsafe fn clipboard_saved(&self) {
        let job = self.files.borrow_mut().clipboard.take();
        let Some(mut job) = job else { return };
        if !self.clipboard_valid(&job) {
            self.terminal_transfer(job.meta.take(), Phase::Cancelled, None);
            return;
        }
        let mut failure = None;
        match &job.phase {
            ClipboardPhase::Preparing(rx) => match rx.try_recv() {
                Ok(Ok(bytes)) => job.phase = ClipboardPhase::Ready(bytes),
                Ok(Err(e)) => failure = Some(e),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    failure = Some("Подготовка изображения прервана.".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            },
            ClipboardPhase::Checking { sent, .. } if sent.elapsed() >= Duration::from_secs(20) => {
                failure = Some(
                    "Telegram не подтвердил доступ. Повтори копирование в «Передачах».".into(),
                );
            }
            _ => (),
        }
        if !self.busy.get() && failure.is_none() {
            if let ClipboardPhase::Ready(ref mut data) = job.phase {
                let data = std::mem::take(data);
                if self.model.borrow().demo {
                    self.publish_image(job, data);
                    return;
                }
                let token = TRANSFER_SERIAL.fetch_add(1, Ordering::Relaxed);
                if self.send(json!({"@type":"getMessage","chat_id":job.message.chat_id,
                    "message_id":job.message.id,"@extra":{"op":"clipboard_check","token":token}}))
                {
                    job.phase = ClipboardPhase::Checking {
                        data,
                        token,
                        sent: Instant::now(),
                    };
                } else {
                    failure = Some("Не удалось проверить доступ к исходному изображению.".into());
                }
            }
        }
        if let Some(e) = failure {
            self.terminal_transfer(job.meta.take(), Phase::Error, None);
            if !self.busy.get() {
                self.alert(&e);
            }
            return;
        }
        self.files.borrow_mut().clipboard = Some(job);
        SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
    }

    pub(super) unsafe fn clipboard_checked(&self, v: &Value) {
        let token = v["@extra"]["token"].as_u64();
        let mut job = {
            let mut f = self.files.borrow_mut();
            if !matches!(f.clipboard.as_ref().map(|j| &j.phase),
                Some(ClipboardPhase::Checking {token: t, ..}) if Some(*t) == token)
            {
                return;
            }
            f.clipboard
                .take()
                .expect("checked while exclusively borrowed")
        };
        let ClipboardPhase::Checking { data, sent, .. } = &mut job.phase else {
            return;
        };
        let timely = sent.elapsed() < Duration::from_secs(20);
        let data = std::mem::take(data);
        let allowed = timely
            && self.clipboard_valid(&job)
            && dialogs::message(v).is_some_and(|msg| job.matches(&msg) && self.media_visible(&msg));
        if !allowed {
            self.terminal_transfer(job.meta.take(), Phase::Cancelled, None);
            if !self.busy.get() && !self.locked.get() {
                self.alert("Доступ к исходному изображению не подтверждён. Копирование отменено.");
            }
        } else if self.busy.get() {
            job.phase = ClipboardPhase::Ready(data);
            self.files.borrow_mut().clipboard = Some(job);
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
        } else {
            self.publish_image(job, data);
        }
    }

    unsafe fn publish_image(&self, mut job: ClipboardJob, data: Vec<u8>) {
        let current = GetClipboardSequenceNumber();
        if (job.sequence == 0 || current != job.sequence)
            && !self.approve(
                "Буфер обмена изменился",
                "Скопировать подготовленное изображение вместо нового содержимого?",
                "Скопировать",
            )
        {
            self.terminal_transfer(job.meta.take(), Phase::Cancelled, None);
            return;
        }
        let result = pictures::publish_clipboard_image(self.hwnd, &data, current, &|| {
            self.clipboard_valid(&job)
        });
        if let Err(e) = result {
            self.terminal_transfer(job.meta.take(), Phase::Error, None);
            if self.clipboard_valid(&job) {
                self.alert(&e);
            }
        } else {
            self.count_export(job.message.chat_id);
            self.terminal_transfer(job.meta.take(), Phase::Done, Some(&job.path));
        }
    }
}
