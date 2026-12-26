//! A gallery and an export may share the same TDLib download. Closing the
//! gallery releases only the preview, never a user's explicit Save request.
use super::*;

impl Files {
    pub(super) fn waiting_for(&self, file: i64) -> Option<&Waiting> {
        self.manual
            .get(&file)
            .or_else(|| {
                self.backlog
                    .iter()
                    .find(|(id, _)| *id == file)
                    .map(|(_, t)| t)
            })
            .or_else(|| {
                self.ready
                    .iter()
                    .chain(self.verifying.values())
                    .find(|(_, id, _)| *id == file)
                    .map(|(t, _, _)| t)
            })
    }

    fn join_save(
        &mut self,
        msg: &Message,
        file: i64,
        meta: Option<TransferRow>,
    ) -> Result<bool, &'static str> {
        if self.cancel_pending.contains_key(&file) {
            return Err("Дождись подтверждения отмены загрузки.");
        }
        let task = self
            .manual
            .get_mut(&file)
            .or_else(|| {
                self.backlog
                    .iter_mut()
                    .find(|(id, _)| *id == file)
                    .map(|(_, t)| t)
            })
            .or_else(|| {
                self.ready
                    .iter_mut()
                    .chain(self.verifying.values_mut())
                    .find(|(_, id, _)| *id == file)
                    .map(|(t, _, _)| t)
            });
        let Some(t) = task else { return Ok(false) };
        if (t.chat, t.id) != (msg.chat_id, msg.id)
            || !matches!(t.goal, Goal::View | Goal::Fetch | Goal::Save)
        {
            return Err("Файл занят другой операцией. Проверь «Передачи».");
        }
        t.goal = Goal::Save;
        t.meta = meta.map(|mut row| {
            row.key = t.key;
            row
        });
        Ok(true)
    }
}

impl App {
    pub(crate) fn gallery_save_pending(&self, chat: i64, message: i64, file: i64) -> bool {
        let f = self.files.borrow();
        f.waiting_for(file)
            .is_some_and(|t| t.goal == Goal::Save && t.chat == chat && t.id == message)
            || f.copies
                .iter()
                .any(|c| (c.chat, c.message, c.file) == (chat, message, file))
    }

    pub(crate) unsafe fn request_gallery_save(&self, msg: &Message) -> Result<(), &'static str> {
        let a = msg.attachment.as_ref().ok_or("Вложение недоступно.")?;
        let file = a.file.id;
        if msg.protected
            || msg.local_deleted
            || !self.export_allowed(msg.chat_id)
            || !self.media_visible(msg)
            || self.files.borrow().secret_excluded(file)
            || self.ui.borrow().zoom != Some(msg.id)
            || self.gallery.file.get() != file
            || self.model.borrow().current_id() != Some(msg.chat_id)
        {
            return Err("Сохранение недоступно для этого сообщения.");
        }
        if self.gallery_save_pending(msg.chat_id, msg.id, file) {
            return Ok(());
        }
        let meta = self.transfer_meta(msg, Goal::Save, &a.file);
        let joined = self.files.borrow_mut().join_save(msg, file, meta)?;
        if !joined {
            self.attachment_action(msg, Goal::Save);
            if !self.gallery_save_pending(msg.chat_id, msg.id, file) {
                return Err("Сохранение не начато.");
            }
        }
        self.gallery.repaint();
        Ok(())
    }
}
