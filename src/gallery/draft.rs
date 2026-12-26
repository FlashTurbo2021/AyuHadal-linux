//! Pre-send inspection uses only the editor's verified local file handle.
//! A draft uses no Telegram message or file ID. Its positions never enter
//! the remote page cursors, download queue, copy or export commands.
use super::*;
use crate::{interaction::Upload, media_input::Kind};

pub(super) struct Preview {
    indices: Vec<usize>,
    position: usize,
    count: usize,
    selected: Upload,
}

fn available(model: &Model, upload: &Upload) -> bool {
    !model.stream
        && (model.ready || model.demo)
        && upload.kind == Kind::Photo
        && !upload.spoiler
        && upload.conversion.is_none()
        && model.can_media(upload.actual_kind())
        && upload.recent_lock.as_ref().is_some_and(|guard| {
            !guard.failed()
                && (upload.temp.is_some() || guard.digest().is_some())
                && upload
                    .recent_digest
                    .is_none_or(|digest| guard.digest() == Some(digest))
        })
}
impl Preview {
    pub(super) fn target(&self, step: isize) -> Option<usize> {
        self.position
            .checked_add_signed(step)
            .filter(|&i| i < self.indices.len())
    }
    pub(super) fn label(&self) -> String {
        format!("Фото  {} из {}", self.position + 1, self.indices.len())
    }
    pub(super) fn valid(&self, m: &Model, uploads: &[Upload]) -> bool {
        uploads.len() == self.count
            && uploads
                .get(self.indices[self.position])
                .is_some_and(|file| available(m, file) && file.same_configuration(&self.selected))
    }
}

impl App {
    pub(crate) fn gallery_has_draft_photos(&self, files: &[Upload]) -> bool {
        let m = self.model.borrow();
        !self.locked.get()
            && !self.busy.get()
            && self.gallery.win.get().is_null()
            && m.selected()
                .is_some_and(|c| !c.real.as_ref().is_some_and(|d| d.kind == "secret"))
            && !self
                .resume
                .borrow()
                .dev_archive
                .policy
                .view_denied(m.current_id().unwrap_or_default())
            && files.iter().any(|file| available(&m, file))
    }
    pub(crate) unsafe fn gallery_preview_draft(&self) {
        if !self.gallery_has_draft_photos(&self.ui.borrow().uploads) {
            return;
        }
        self.open_draft_photo(0)
    }
    pub(super) unsafe fn move_draft_preview(&self, step: isize) {
        if self.inspect_gallery(|_| ()).is_none() {
            self.gallery_reconcile();
            return;
        }
        let target = self
            .gallery
            .pages
            .borrow()
            .draft
            .as_ref()
            .and_then(|d| d.target(step));
        if let Some(position) = target {
            self.open_draft_photo(position)
        }
    }
    unsafe fn open_draft_photo(&self, position: usize) {
        let (preview, scope, chat) = {
            let m = self.model.borrow();
            let Some(c) = m.selected() else { return };
            let ui = self.ui.borrow();
            let chat = m.current_id().unwrap_or_default();
            if self.busy.get()
                || self.locked.get()
                || m.stream
                || c.real.as_ref().is_some_and(|d| d.kind == "secret")
                || self.resume.borrow().dev_archive.policy.view_denied(chat)
                || ui.edit.is_some()
                || !ui.forward.is_empty()
                || ui.recording.is_some()
                || ui.batch.is_some()
                || ui.zoom.is_some() && !self.gallery.pages.borrow().is_draft()
            {
                return;
            }
            let indices = if let Some(previous) = self.gallery.pages.borrow().draft.as_ref() {
                if !previous.valid(&m, &ui.uploads) {
                    return;
                }
                previous.indices.clone()
            } else {
                ui.uploads
                    .iter()
                    .enumerate()
                    .filter_map(|(i, f)| available(&m, f).then_some(i))
                    .collect()
            };
            let Some(&index) = indices.get(position) else {
                return;
            };
            let Some(selected) = ui.uploads.get(index).filter(|f| available(&m, f)).cloned() else {
                return;
            };
            (
                Preview {
                    indices,
                    position,
                    count: ui.uploads.len(),
                    selected,
                },
                pages::Scope::new(&m, c),
                chat,
            )
        };
        let selected = &preview.selected;
        if let Err(message) = selected.verify_bytes() {
            self.alert(&message);
            return;
        }
        let Some(lease) = selected.recent_lock.clone() else {
            return;
        };
        let format = selected.caption.clone().unwrap_or_default();
        let media = Attachment {
            kind: "photo".into(),
            name: selected.name.clone(),
            width: selected.info.width,
            height: selected.info.height,
            caption: format["text"].as_str().unwrap_or_default().into(),
            file: crate::media::File {
                size: lease.len().min(i64::MAX as u64) as i64,
                ..Default::default()
            },
            ..Default::default()
        };
        // The shared layout consumes a display-only record. It contains no
        // local path, and both IDs deliberately stay at their empty value.
        let msg = Message {
            chat_id: chat,
            protected: true,
            out: true,
            format,
            attachment: Some(Box::new(media)),
            ..Default::default()
        };
        self.gallery
            .pages
            .replace(Pages::for_draft(scope, msg.clone(), preview));
        if self.present_gallery(&msg, msg.attachment.as_deref().unwrap()) {
            let h = self.gallery.win.get();
            let viewport = px(geometry(h), self.gallery.layout.get().stage);
            self.gallery
                .photo
                .borrow_mut()
                .open_verified(h, lease, viewport);
            if self.gallery.photo.borrow().error().is_some() {
                self.layout_gallery(&msg);
            }
        }
    }
}
