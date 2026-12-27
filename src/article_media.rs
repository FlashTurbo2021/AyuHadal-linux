//! Local article files are capabilities of an isolated draft. Markdown contains
//! opaque references only. A pasted path or a received block never grants access.
use crate::{
    composer::{prepare_upload_worker, UploadCaps},
    file_tools::LockedFile,
    file_ui,
    media_input::{Info, Kind},
    profiles, rich_message,
    tgs::codec,
    App,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows_sys::Win32::Foundation::HWND;

use crate::article_media_data::{attached, kind, name, selected, valid_key, CHANGED, LOCAL};
pub(crate) type Locks = BTreeMap<String, Arc<LockedFile>>;
const WRONG_TARGET: &str =
    "Изменился получатель или профиль. Вложения остались в исходном черновике.";

fn scope(app: &App) -> Option<Value> {
    let m = app.model.try_borrow().ok()?;
    if !m.ready
        || m.stream
        || m.demo
        || m.me <= 0
        || app.locked.get()
        || app.banner.session_locked.get()
        || app.account_ui.worker_failed.get()
        || app.session_ending.get()
    {
        return None;
    }
    let chat = m.current_id()?;
    if chat == 0 || crate::secret_data::is_secret(chat) {
        return None;
    }
    Some(json!([
        app.profile()?.id,
        m.me,
        chat,
        m.selected()?.forum.target()
    ]))
}

fn digest(file: &LockedFile) -> Option<String> {
    file.digest()
        .map(|bytes| crate::calls_data::b64_encode(&bytes))
}

fn verified(file: &LockedFile, entry: &Value) -> bool {
    !file.failed()
        && entry["size"].as_u64() == Some(file.len())
        && file.digest().is_some()
        && digest(file).as_deref() == entry["hash"].as_str()
        && entry["path"].as_str().is_some_and(|p| file.matches_path(p))
}

fn check_rights(app: &App, fmt: &Value) -> Result<(), String> {
    if !attached(fmt) {
        return Ok(());
    }
    let target = scope(app).ok_or(WRONG_TARGET)?;
    let m = app.model.borrow();
    for (key, entry) in selected(fmt) {
        if !valid_key(key) || entry["scope"] != target {
            return Err(WRONG_TARGET.into());
        }
        if !m.can_media(kind(entry)?) {
            return Err("Права на отправку вложений изменились.".into());
        }
    }
    Ok(())
}

fn verify_files(fmt: &Value, existing: &Locks, cancel: &AtomicBool) -> Result<Locks, String> {
    let mut files = Locks::new();
    for (key, entry) in selected(fmt) {
        if cancel.load(Ordering::Acquire) {
            return Err("Проверка отменена.".into());
        }
        let guard = if let Some(lock) = existing.get(key).filter(|f| verified(f, entry)) {
            lock.clone()
        } else {
            let path = entry["path"].as_str().ok_or(CHANGED)?;
            let lock = LockedFile::capture(path, false)?;
            if entry["size"].as_u64() != Some(lock.len()) {
                return Err(CHANGED.into());
            }
            lock.hash(cancel)?;
            if !verified(&lock, entry) {
                return Err(CHANGED.into());
            }
            lock
        };
        files.insert(key.to_owned(), guard);
    }
    Ok(files)
}

pub(crate) struct Session {
    base: RefCell<Value>,
    files: RefCell<Locks>,
    epoch: u64,
    target: Option<Value>,
}

impl Session {
    pub(crate) fn new(app: &App, base: &Value) -> Self {
        let mut base = if base.is_object() {
            base.clone()
        } else {
            json!({})
        };
        if !base[LOCAL].is_object() {
            if let Some(obj) = base.as_object_mut() {
                obj.remove(LOCAL);
            }
        }
        Self {
            base: RefCell::new(base),
            files: RefCell::default(),
            epoch: app.account_ui.session_epoch(),
            target: scope(app),
        }
    }

    fn current(&self, app: &App) -> bool {
        self.target.is_some()
            && self.epoch == app.account_ui.session_epoch()
            && scope(app) == self.target
    }

    pub(crate) fn format(&self, text: &str) -> Value {
        let mut fmt = rich_message::format(text, &self.base.borrow());
        if let Some(map) = fmt[LOCAL].as_object_mut() {
            map.retain(|key, _| valid_key(key) && text.contains(&format!("hadal-media:{key}")));
            if map.is_empty() {
                fmt.as_object_mut().unwrap().remove(LOCAL);
            }
        }
        fmt
    }

    pub(crate) fn locks(&self, fmt: &Value) -> Locks {
        self.files
            .borrow()
            .iter()
            .filter(|(k, _)| fmt[LOCAL][k.as_str()].is_object())
            .map(|(k, g)| (k.clone(), g.clone()))
            .collect()
    }

    pub(crate) unsafe fn preview(
        &self,
        app: &App,
        owner: HWND,
        fmt: &Value,
    ) -> Result<(BTreeMap<String, crate::reader_media_data::Item>, Locks), String> {
        use crate::reader_media_data::{Item, Kind as ReaderKind};
        let (mut items, mut photos) = (BTreeMap::new(), Locks::new());
        if !attached(fmt) {
            return Ok((items, photos));
        }
        if !self.current(app) {
            return Err(WRONG_TARGET.into());
        }
        check_rights(app, fmt)?;
        let current = self.locks(fmt);
        if current.len() != selected(fmt).count() {
            let work = fmt.clone();
            let files = codec::progress_owned(
                app,
                owner,
                "Предпросмотр",
                "Проверяю сохранённые вложения…",
                &|| self.current(app),
                move |cancel| verify_files(&work, &current, cancel),
            )?;
            self.files.borrow_mut().extend(files);
        }
        let files = self.files.borrow();
        for (key, entry) in selected(fmt) {
            let path = entry["path"].as_str().ok_or(CHANGED)?;
            let guard = files
                .get(key)
                .filter(|f| verified(f, entry))
                .ok_or(CHANGED)?;
            let info = Info::from_json(&entry["info"]);
            let ty = match kind(entry)? {
                Kind::Photo => ReaderKind::Photo,
                Kind::Animation => ReaderKind::Animation,
                Kind::Video => ReaderKind::Video,
                Kind::Audio => ReaderKind::Audio,
                _ => ReaderKind::Document,
            };
            let mut file = crate::media::File {
                size: guard.len() as i64,
                ..Default::default()
            };
            if matches!(ty, ReaderKind::Photo | ReaderKind::Animation) {
                photos.insert(path.to_owned(), guard.clone());
                file.path = path.to_owned();
            }
            items.insert(
                key.to_owned(),
                Item {
                    file,
                    kind: ty,
                    width: info.width,
                    height: info.height,
                    name: Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or(CHANGED)?
                        .to_owned(),
                    can_delete: false,
                    can_download: false,
                },
            );
        }
        Ok((items, photos))
    }

    pub(crate) unsafe fn pick(&self, app: &App, owner: HWND) -> Result<Option<String>, String> {
        if !self.current(app) {
            return Err(WRONG_TARGET.into());
        }
        let Some(paths) = file_ui::pick(owner)? else {
            return Ok(None);
        };
        self.import(app, owner, paths)
    }

    pub(crate) unsafe fn import(
        &self,
        app: &App,
        owner: HWND,
        paths: Vec<String>,
    ) -> Result<Option<String>, String> {
        if paths.is_empty() || !self.current(app) {
            return Ok(None);
        }
        let limit = app.model.borrow().text_limits.media;
        // Undo may restore an earlier file. Keep its descriptor until the
        // dialog closes, but count only actual blocks when checking a draft.
        if paths.len() > limit
            || selected(&self.base.borrow()).count() + paths.len() > limit.saturating_mul(4).max(16)
        {
            return Err(format!("Выбери не более {limit} файлов. Чтобы продолжить после большого числа замен, сохрани черновик."));
        }
        let target = self.target.clone().ok_or(WRONG_TARGET)?;
        let caps = UploadCaps::from_model(&app.model.borrow());
        let choices = codec::progress_owned(
            app,
            owner,
            "Вложения статьи",
            "Проверяю выбранные файлы…",
            &|| self.current(app),
            move |cancel| {
                let mut out = Vec::new();
                for path in paths {
                    if cancel.load(Ordering::Acquire) {
                        return Err("Выбор отменён.".into());
                    }
                    let upload = prepare_upload_worker(path, None, caps)?;
                    let kind = upload.actual_kind();
                    let guard = upload.recent_lock.ok_or(CHANGED)?;
                    let hash = crate::calls_data::b64_encode(&guard.hash(cancel)?);
                    let entry = json!({"kind":kind.key(),"info":upload.info.json(),"path":upload.path,
                        "hash":hash,"size":guard.len(),"scope":target});
                    let key = profiles::nonce().map_err(|_| "Не удалось подготовить вложение.")?;
                    out.push((key, entry, guard, kind));
                }
                Ok(out)
            },
        )?;
        if !self.current(app) {
            return Err(WRONG_TARGET.into());
        }
        if choices
            .iter()
            .any(|(_, _, _, kind)| !app.model.borrow().can_media(*kind))
        {
            return Err("Для этого типа вложений нет прав.".into());
        }
        let mut markers = Vec::new();
        let mut base = self.base.borrow_mut();
        let mut files = self.files.borrow_mut();
        for (key, entry, guard, kind) in choices {
            markers.push(format!("![{}](hadal-media:{key})", name(kind)));
            base[LOCAL][key.as_str()] = entry;
            files.insert(key, guard);
        }
        Ok(Some(markers.join("\n\n")))
    }
}

impl App {
    /// Called before submit reads its recipient, editor state, or reply. The
    /// modal worker may pump updates, so compare those bindings again on exit.
    pub(crate) unsafe fn prepare_article_files(&self, text: &str) -> Result<(), String> {
        let fmt = self.ui.borrow().composition_format().clone();
        if !attached(&fmt) {
            return Ok(());
        }
        check_rights(self, &fmt)?;
        let epoch = self.account_ui.session_epoch();
        let initial = scope(self).ok_or(WRONG_TARGET)?;
        let (reply, edit, locks) = {
            let ui = self.ui.borrow();
            (
                ui.reply,
                ui.edit.as_ref().map(|e| e.id),
                ui.article_locks.clone(),
            )
        };
        if selected(&fmt).all(|(k, v)| locks.get(k).is_some_and(|g| verified(g, v))) {
            return Ok(());
        }
        let current =
            || self.account_ui.session_epoch() == epoch && scope(self).as_ref() == Some(&initial);
        let work = fmt.clone();
        let locks = codec::progress_named(
            self,
            "Вложения статьи",
            "Сверяю файлы с сохранённым черновиком…",
            &current,
            move |cancel| verify_files(&work, &locks, cancel),
        )?;
        if !current() || !self.show_editor() || crate::get_text(self.editor) != text {
            return Err(WRONG_TARGET.into());
        }
        let mut ui = self.ui.borrow_mut();
        if ui.reply != reply
            || ui.edit.as_ref().map(|e| e.id) != edit
            || ui.composition_format() != &fmt
        {
            return Err(WRONG_TARGET.into());
        }
        ui.article_locks = locks;
        drop(ui);
        check_rights(self, &fmt)
    }

    pub(crate) fn article_locks(&self, fmt: &Value) -> Result<Locks, String> {
        check_rights(self, fmt)?;
        let ui = self.ui.borrow();
        selected(fmt)
            .map(|(key, entry)| {
                let guard = ui
                    .article_locks
                    .get(key)
                    .filter(|f| verified(f, entry))
                    .ok_or(CHANGED)?;
                Ok((key.to_owned(), guard.clone()))
            })
            .collect()
    }
}
