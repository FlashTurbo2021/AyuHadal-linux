//! A single profile-owned recovery queue for failed, unconfirmed and parked
//! drafts. Only explicit user selection may remove an item from the queue.
use super::*;
use crate::{
    receipts::{FailedSend, FailedUpload},
    text_data::SendMode,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, TryRecvError},
};

type Scope = (String, i64, i64, i32, Value);
type FileResult = (usize, Value, Option<Upload>);
pub(super) struct RestoreJob {
    pub(super) scope: Scope,
    mode: RestoreMode,
    rx: mpsc::Receiver<Vec<FileResult>>,
}
enum RestoreMode {
    Missing,
    Recover(Value),
    Existing(usize, Upload),
}

static WORKERS: AtomicUsize = AtomicUsize::new(0);
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn applies(v: &Value, scope: &Scope) -> bool {
    let (chat, topic) = key(v);
    let route = &v["format"]["_hadal_send_route"];
    chat == scope.2
        && (if v["draft"] == true || !route.is_object() {
            topic == scope.3
        } else {
            route["target"] == scope.4
        })
        && (v["text"].is_string()
            || v["file"].is_object()
            || v["format"]["_hadal_remote"].is_object()
            || v["draft"] == true)
}

fn stamp(time: i32) -> String {
    use crate::date_data::{DateEntity, Precision, Style};
    crate::date_ui::formatted(DateEntity {
        unix_time: time,
        style: Style::Absolute {
            date: Precision::Short,
            time: Precision::Short,
            weekday: false,
        },
    })
    .unwrap_or_else(|| "Срок недоступен".into())
}

fn label(index: usize, v: &Value, scope: &Scope, hide: bool) -> String {
    let kind = if v["draft"] == true {
        "Черновик"
    } else if v["failed"] == true {
        "Ошибка"
    } else {
        "Статус неизвестен"
    };
    let mode = match SendMode::restore(&v["mode"]) {
        Some(SendMode::At(time)) => format!(" · {}", stamp(time)),
        Some(SendMode::Silent) => " · Без звука".into(),
        _ => String::new(),
    };
    let files = usize::from(v["file"].is_object()) + v["files"].as_array().map_or(0, Vec::len);
    let mut title = format!("{index}. {kind}{mode}");
    if files != 0 {
        title.push_str(&format!(" · Вложения ({files})"));
    }
    if v["reply"].is_number() {
        title.push_str(" · Ответ");
    }
    if !hide {
        let detail = Resume::draft_excerpt(
            scope.2,
            scope.1,
            v["text"].as_str().unwrap_or_default(),
            &v["format"],
            0,
        );
        if let Some(detail) = detail.strip_prefix("Черновик: ") {
            title.push_str(" · ");
            title.push_str(detail);
        }
    }
    title
}

impl Resume {
    pub(crate) fn store_failures(
        &mut self,
        texts: Vec<FailedSend>,
        files: Vec<(i64, FailedUpload)>,
    ) {
        self.recover.extend(texts.into_iter().map(|f| {
            json!({
                "chat": f.chat, "topic": f.topic, "mode": f.mode.packet(), "text": f.text,
                "reply": f.reply, "format": f.format, "failed": true
            })
        }));
        for (chat, failed) in files {
            // The chat may already be evicted. The receipt still owns the file.
            let file = match pack(&failed.file) {
                Ok(data) => {
                    if failed.file.temp.is_some() {
                        self.temp_holds
                            .insert(failed.file.path.clone(), failed.file);
                    }
                    data
                }
                // An unavailable snapshot is never treated as a trusted path.
                Err(_) => json!({"name": failed.file.name, "unavailable": true,
                    "spoiler":failed.file.spoiler, "strip_metadata":failed.file.strip_metadata}),
            };
            self.recover.push(json!({
                "chat":chat, "topic":failed.topic, "mode":failed.mode.packet(), "file":file,
                "text":failed.caption, "reply":failed.reply, "format":failed.format, "failed":true
            }));
        }
    }

    fn remove_missing(&mut self, pos: usize, value: &Value, discard: bool) -> Option<usize> {
        let index = self
            .missing
            .iter()
            .position(|(i, v)| *i == pos && v == value)?;
        self.missing.remove(index);
        let before = self.missing.iter().filter(|(i, _)| *i < pos).count();
        if discard {
            for (i, _) in &mut self.missing {
                if *i > pos {
                    *i -= 1;
                }
            }
        }
        Some(pos.saturating_sub(before))
    }

    pub(crate) fn attachment_removed(&mut self, visible: usize) {
        let mut absolute = visible;
        for (i, _) in &mut self.missing {
            if *i <= absolute {
                absolute += 1;
            } else {
                *i -= 1;
            }
        }
    }
}

impl App {
    fn restore_scope(&self) -> Option<Scope> {
        let p = self.profile()?;
        let m = self.model.borrow();
        let chat = m.current_id()?;
        let me = m.me;
        drop(m);
        Some((
            p.id,
            me,
            chat,
            self.current_topic(),
            self.current_topic_target(),
        ))
    }

    fn can_restore(&self, scope: &Scope) -> bool {
        !self.locked.get()
            && self.restore_scope().as_ref() == Some(scope)
            && !self.resume.borrow().load_failed
    }

    unsafe fn recovery_menu(&self, scope: &Scope, items: &[(usize, String)]) -> usize {
        if self.busy.get() || !self.can_restore(scope) {
            return 0;
        }
        let g = self.geo.get();
        self.busy.set(true);
        let choice = popup::show(self.hwnd, items, g.s(g.side + 12), g.s(g.h - 108));
        self.busy.set(self.locked.get());
        if self.can_restore(scope) {
            choice
        } else {
            0
        }
    }

    pub(crate) unsafe fn choose_recovered_mode(&self, original: SendMode) -> Option<SendMode> {
        let scope = self.restore_scope()?;
        let schedule = self.schedule_allowed();
        let mut items = Vec::new();
        let title = self.model.borrow().selected()?.name.clone();
        let now = date_ui::now();
        if original == SendMode::Silent {
            items.push((1, format!("Без звука · {title}")));
        }
        if let SendMode::At(t) = original {
            if schedule && original.valid_at(now) {
                items.push((1, format!("{} · {title}", stamp(t))));
            } else {
                self.alert(&format!(
                    "Прошлый срок недоступен — {}. Выбери способ отправки заново.",
                    stamp(t)
                ));
            }
        }
        if schedule {
            items.push((2, "Назначить новое время…".into()));
        }
        items.push((3, format!("Отправить сейчас со звуком · {title}")));
        let chosen = match self.recovery_menu(&scope, &items) {
            1 => original,
            2 => {
                self.busy.set(true);
                let time = date_ui::choose_schedule(self.hwnd);
                self.busy.set(self.locked.get());
                SendMode::At(time?)
            }
            3 => SendMode::Normal,
            _ => return None,
        };
        if !self.can_restore(&scope)
            || !chosen.valid_at(date_ui::now())
            || matches!(chosen, SendMode::At(_)) && !self.schedule_allowed()
        {
            return None;
        }
        Some(chosen)
    }

    pub unsafe fn restore_failed(&self) {
        if self.locked.get() || self.busy.get() {
            return;
        }
        let Some(scope) = self.restore_scope() else {
            self.alert("Сначала открой исходный чат.");
            return;
        };
        if self.resume.borrow().restoring_files() {
            self.alert("Вложения ещё восстанавливаются.");
            return;
        }
        loop {
            let hide = self.model.borrow().stream;
            let items = {
                let r = self.resume.borrow();
                r.recover
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| applies(v, &scope))
                    .enumerate()
                    .map(|(n, (i, v))| (i + 1, label(n + 1, v, &scope, hide)))
                    .collect::<Vec<_>>()
            };
            if items.is_empty() {
                self.alert("В этом чате или теме нет сообщений для восстановления.");
                return;
            }
            let Some(index) = self.recovery_menu(&scope, &items).checked_sub(1) else {
                return;
            };
            let Some(v) = self
                .resume
                .borrow()
                .recover
                .get(index)
                .filter(|v| applies(v, &scope))
                .cloned()
            else {
                return;
            };
            let mut actions = vec![(
                1,
                if v["format"]["_hadal_remote"].is_object() {
                    "Просмотреть условия повтора…".into()
                } else {
                    "Вернуть в редактор".into()
                },
            )];
            if v["file"].is_object() {
                actions.push((2, "Выбрать другой файл…".into()));
            }
            actions.extend([
                (3, "Пропустить и вернуться к списку".into()),
                (4, "Удалить из очереди…".into()),
            ]);
            let choice = self.recovery_menu(&scope, &actions);
            if choice == 3 {
                continue;
            }
            if choice == 4 {
                if self.approve_danger("Удалить запись?", "Будет удалена только локальная копия. Сообщения в Telegram останутся без изменений.", "Удалить")
                    && self.can_restore(&scope) && self.remove_recovery(&v) {
                    let _ = self.checkpoint_later();
                    return;
                }
                if !self.can_restore(&scope) {
                    return;
                }
                continue;
            }
            if !matches!(choice, 1 | 2) {
                return;
            }
            if v["draft"] != true && v["failed"] != true && !self.approve(
                "Статус неизвестен", "Сообщение могло дойти. Проверь переписку перед повтором. Продолжить восстановление?", "Продолжить") {
                if self.can_restore(&scope) { continue; }
                return;
            }
            if !self.can_restore(&scope) {
                return;
            }
            if v["file"].is_object() {
                let path = if choice == 2 {
                    let Some(path) = self.replacement_path(&scope) else {
                        return;
                    };
                    Some(path)
                } else {
                    None
                };
                self.start_restore(vec![(0, v["file"].clone())], RestoreMode::Recover(v), path);
            } else {
                self.commit_recovered(&scope, v, None);
            }
            return;
        }
    }

    fn remove_recovery(&self, v: &Value) -> bool {
        let mut r = self.resume.borrow_mut();
        if let Some(i) = r.recover.iter().position(|row| row == v) {
            let removed = r.recover.remove(i);
            if removed["draft"] != true && removed["failed"] != true {
                r.unknown_unseen = r.unknown_unseen.saturating_sub(1);
            }
            r.quick_unseen = r.recover.iter().any(|v| v["quick_unseen"] == true);
            true
        } else {
            false
        }
    }

    unsafe fn make_room(&self, scope: &Scope) -> bool {
        if !self.can_restore(scope) {
            return false;
        }
        let occupied = {
            let ui = self.ui.borrow();
            if !self.show_editor()
                || !ui.forward.is_empty()
                || ui.recording.is_some()
                || ui.edit.as_ref().is_some_and(|e| e.sending)
                || ui.zoom.is_some()
                || !ui.selected.is_empty()
            {
                drop(ui);
                self.alert("Заверши текущее действие и открой редактор. Очередь сохранена.");
                return false;
            }
            GetWindowTextLengthW(self.editor) != 0
                || !ui.uploads.is_empty()
                || ui.edit.is_some()
                || ui.reply.is_some()
                || !self.resume.borrow().missing.is_empty()
        };
        if !occupied {
            return true;
        }
        if !self.approve(
            "Редактор занят",
            "Сохранить текущий черновик, ответ и вложения отдельной записью в этой очереди?",
            "Сохранить",
        ) || !self.can_restore(scope)
        {
            return false;
        }
        if let Err(e) = self.stash_impl(false) {
            self.alert(&e);
            return false;
        }
        {
            let mut r = self.resume.borrow_mut();
            if let Some(mut draft) = r.drafts.remove(&(scope.2, scope.3)) {
                draft["draft"] = json!(true);
                r.recover.push(draft);
            }
            r.missing.clear();
        }
        {
            let mut ui = self.ui.borrow_mut();
            ui.reply = None;
            ui.recovery_reply = None;
            ui.edit = None;
            ui.uploads.clear();
            ui.split_files = false;
            ui.recovered_mode = None;
            ui.format = Value::Null;
            ui.editing = Value::Null;
        }
        self.update_input(&accounts::wide(""));
        self.refresh_ui();
        true
    }

    unsafe fn commit_recovered(&self, scope: &Scope, v: Value, upload: Option<Upload>) {
        if !self.resume.borrow().recover.contains(&v) || !self.make_room(scope) {
            return;
        }
        if v["format"]["_hadal_remote"].is_object() && v["draft"] != true {
            if self.restore_remote_send(&v) && self.can_restore(scope) {
                self.remove_recovery(&v);
            }
        } else if self.remove_recovery(&v) {
            if v["draft"] == true {
                self.resume
                    .borrow_mut()
                    .drafts
                    .insert((scope.2, scope.3), v);
                self.recall();
            } else {
                let mut ui = self.ui.borrow_mut();
                ui.recovered_mode = SendMode::restore(&v["mode"]);
                ui.format = v["format"].clone();
                ui.reply = v["reply"].as_i64();
                if let Some(f) = upload {
                    ui.uploads.push(f);
                }
                drop(ui);
                self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));
            }
            self.refresh_ui();
            SetFocus(self.editor);
        }
        if self.can_restore(scope) {
            let _ = self.checkpoint_later();
        }
    }

    unsafe fn replacement_path(&self, scope: &Scope) -> Option<String> {
        self.busy.set(true);
        let picked = file_ui::pick(self.hwnd);
        self.busy.set(self.locked.get());
        if !self.can_restore(scope) {
            return None;
        }
        match picked {
            Ok(Some(mut list)) if list.len() == 1 => list.pop(),
            Ok(Some(_)) => {
                self.alert("Выбери один файл для замены.");
                None
            }
            Err(e) => {
                self.alert(&e);
                None
            }
            _ => None,
        }
    }

    pub(crate) unsafe fn existing_draft_menu(&self, index: usize) {
        let Some(scope) = self.restore_scope() else {
            return;
        };
        let Some(file) = self.ui.borrow().uploads.get(index).cloned() else {
            return;
        };
        let choice = self.recovery_menu(
            &scope,
            &[
                (1, "Проверить этот файл".into()),
                (2, "Заменить файл…".into()),
            ],
        );
        if choice == 0 {
            return;
        }
        let path = if choice == 2 {
            let Some(path) = self.replacement_path(&scope) else {
                return;
            };
            Some(path)
        } else {
            None
        };
        let v = match pack(&file) {
            Ok(v) => v,
            Err(e) if path.is_none() => {
                self.alert(&e);
                return;
            }
            Err(_) => json!({"album_caption":file.caption, "spoiler":file.spoiler,
                "strip_metadata":file.strip_metadata}),
        };
        self.start_restore(vec![(index, v)], RestoreMode::Existing(index, file), path);
    }

    pub(crate) unsafe fn missing_draft_menu(&self) {
        let Some(scope) = self.restore_scope() else {
            return;
        };
        let before = self.resume.borrow().missing.clone();
        let hidden = self.model.borrow().stream;
        let mut items = before
            .iter()
            .enumerate()
            .map(|(i, (pos, v))| {
                let name = if hidden {
                    "Вложение"
                } else {
                    v["name"].as_str().unwrap_or("Вложение")
                };
                (
                    i + 3,
                    format!(
                        "{}. {}…",
                        pos + 1,
                        name.chars()
                            .filter(|c| !c.is_control())
                            .take(72)
                            .collect::<String>()
                    ),
                )
            })
            .collect::<Vec<_>>();
        items.push((1, "Повторить для всех".into()));
        items.push((2, "Удалить все недоступные…".into()));
        let action = self.recovery_menu(&scope, &items);
        if self.resume.borrow().missing != before {
            return;
        }
        match action {
            0 => return,
            1 => {
                self.retry_missing_draft_files();
                return;
            }
            2 => {
                if self.approve_danger(
                    "Недоступные вложения",
                    "Удалить все недоступные вложения этого черновика?",
                    "Удалить",
                ) && self.can_restore(&scope)
                    && self.resume.borrow().missing == before
                {
                    self.resume.borrow_mut().missing.clear();
                    self.refresh_ui();
                    let _ = self.checkpoint_later();
                }
                return;
            }
            _ => {}
        }
        let Some((pos, v)) = before.get(action - 3).cloned() else {
            return;
        };
        let choice = self.recovery_menu(
            &scope,
            &[
                (1, "Повторить восстановление".into()),
                (2, "Заменить файл…".into()),
                (3, "Убрать из черновика…".into()),
            ],
        );
        if self.resume.borrow().missing != before {
            return;
        }
        match choice {
            1 => self.start_restore(vec![(pos, v)], RestoreMode::Missing, None),
            2 => {
                if let Some(path) = self.replacement_path(&scope) {
                    self.start_restore(vec![(pos, v)], RestoreMode::Missing, Some(path));
                }
            }
            3 if self.approve_danger(
                "Убрать вложение?",
                "Подпись сообщения и остальные вложения останутся.",
                "Убрать",
            ) && self.can_restore(&scope) =>
            {
                self.resume.borrow_mut().remove_missing(pos, &v, true);
                self.refresh_ui();
                let _ = self.checkpoint_later();
            }
            _ => {}
        }
    }

    pub unsafe fn retry_missing_draft_files(&self) {
        let missing = self.resume.borrow().missing.clone();
        if !missing.is_empty() && !self.resume.borrow().restoring_files() {
            self.start_restore(missing, RestoreMode::Missing, None);
        }
    }

    unsafe fn start_restore(
        &self,
        records: Vec<(usize, Value)>,
        mode: RestoreMode,
        replacement: Option<String>,
    ) {
        if records.is_empty() || self.locked.get() {
            return;
        }
        let Some(scope) = self.restore_scope() else {
            return;
        };
        let Some(p) = self.profile() else { return };
        if self.resume.borrow().restoring_files()
            || WORKERS
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < 2).then_some(n + 1)
                })
                .is_err()
        {
            self.alert("Восстановление уже выполняется. Дождись завершения и повтори попытку.");
            return;
        }
        let lease = Lease;
        let me = scope.1;
        let caps = crate::composer::UploadCaps::from_model(&self.model.borrow());
        let holds = self.resume.borrow().temp_holds.clone();
        let verify_external = matches!(mode, RestoreMode::Existing(..));
        let (tx, rx) = mpsc::sync_channel(1);
        let result = std::thread::Builder::new()
            .name("Hadal draft restore".into())
            .spawn(move || {
                let _lease = lease;
                let rows = records
                    .into_iter()
                    .map(|(i, v)| {
                        let file = if let Some(ref path) = replacement {
                            replace_upload(path.clone(), &v, caps)
                        } else {
                            unpack(&v, Some((&p, me)), &holds).and_then(|mut file| {
                                if verify_external && file.recent_lock.is_none() {
                                    let expected = file.recent_digest?;
                                    let guard = crate::file_tools::LockedFile::open(&file.path)?;
                                    if guard
                                        .hash(&std::sync::atomic::AtomicBool::new(false))
                                        .ok()?
                                        != expected
                                    {
                                        return None;
                                    }
                                    file.recent_lock = Some(std::sync::Arc::new(guard));
                                }
                                Some(file)
                            })
                        };
                        (i, v, file)
                    })
                    .collect::<Vec<_>>();
                let _ = tx.send(rows);
            });
        if result.is_err() || SetTimer(self.hwnd, crate::timer_ids::RECOVER_FILES, 120, None) == 0 {
            self.alert("Не удалось запустить восстановление. Запись сохранена, попробуй ещё раз.");
            return;
        }
        self.resume.borrow_mut().restore_job = Some(RestoreJob { scope, mode, rx });
        self.redraw();
    }

    pub unsafe fn poll_draft_restore(&self) {
        if self.busy.get() && !self.locked.get() {
            return;
        }
        let (job, result) = {
            let mut r = self.resume.borrow_mut();
            let Some(job) = r.restore_job.as_ref() else {
                KillTimer(self.hwnd, crate::timer_ids::RECOVER_FILES);
                return;
            };
            let result = job.rx.try_recv();
            if matches!(result, Err(TryRecvError::Empty)) {
                return;
            }
            KillTimer(self.hwnd, crate::timer_ids::RECOVER_FILES);
            (r.restore_job.take().unwrap(), result)
        };
        self.redraw();
        if !self.can_restore(&job.scope) {
            if !self.locked.get() {
                self.retry_missing_draft_files();
            }
            return;
        }
        let Ok(rows) = result else {
            self.alert("Восстановление прервалось. Запись сохранена, повтори попытку.");
            return;
        };
        match job.mode {
            RestoreMode::Missing => {
                let mut failed = false;
                for (pos, v, file) in rows {
                    let Some(f) = file else {
                        failed = true;
                        continue;
                    };
                    let at = self.resume.borrow_mut().remove_missing(pos, &v, false);
                    if let Some(i) = at {
                        let mut ui = self.ui.borrow_mut();
                        let index = i.min(ui.uploads.len());
                        ui.uploads.insert(index, f);
                    }
                }
                if failed {
                    self.alert("Не удалось вернуть вложение. В меню скрепки можно повторить, заменить или убрать отдельный файл.");
                }
            }
            RestoreMode::Recover(v) => {
                if let Some((_, _, Some(f))) = rows.into_iter().next() {
                    self.commit_recovered(&job.scope, v, Some(f));
                } else {
                    self.alert("Файл недоступен. Выбери замену или другую запись из очереди.");
                }
                return;
            }
            RestoreMode::Existing(index, before) => {
                let Some((_, _, Some(f))) = rows.into_iter().next() else {
                    self.alert(
                        "Проверить файл не удалось. Выбери другой файл или повтори попытку.",
                    );
                    return;
                };
                if let Some(slot) = self
                    .ui
                    .borrow_mut()
                    .uploads
                    .get_mut(index)
                    .filter(|f| f.same_configuration(&before))
                {
                    *slot = f;
                }
            }
        }
        self.refresh_ui();
        let _ = self.checkpoint_later();
    }
}

fn replace_upload(path: String, old: &Value, caps: crate::composer::UploadCaps) -> Option<Upload> {
    let mut file = crate::composer::prepare_upload_worker(path, None, caps).ok()?;
    file.caption = crate::album_ui::restore_caption(&old["album_caption"])?;
    if old["photo"] == false {
        file.photo = false;
    }
    if old["spoiler"] == true {
        if !file.actual_kind().spoiler() {
            return None;
        }
        file.spoiler = true;
    }
    file.strip_metadata = old["strip_metadata"] == true;
    // Hash only the exact file selected in the picker. A changed path is never
    // silently substituted for the previous digest.
    file.recent_digest = Some(
        file.recent_lock
            .as_ref()?
            .hash(&std::sync::atomic::AtomicBool::new(false))
            .ok()?,
    );
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_33_survives_queue_and_restart_in_its_original_topic() {
        let mut pending = crate::receipts::Book::default();
        for n in 1..=33 {
            let file = Upload {
                temp: None,
                recent_lock: None,
                recent_digest: None,
                path: format!("image-{n}.png"),
                name: format!("image-{n}.png"),
                photo: true,
                can_photo: true,
                kind: crate::media_input::Kind::Photo,
                info: Default::default(),
                spoiler: false,
                strip_metadata: false,
                conversion: None,
                caption: None,
            };
            let seq = pending
                .allocate_upload(11, file, &format!("📎 {n}\nдальше"), Some(8))
                .unwrap();
            pending.set_topic(seq, 9);
            let e = json!({"op":"send","seq":seq,"chat":11});
            pending.record_mode(&e, SendMode::At(123));
            pending.update(&json!({"@type":"error","@extra":e}));
        }
        let mut r = Resume::default();
        r.store_failures(vec![], pending.take_failed_uploads());
        let bytes = serde_json::to_vec(&r.recover).unwrap();
        let rows: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        let scope = ("a".into(), 1, 11, 9, Value::Null);
        assert_eq!(rows.iter().filter(|row| applies(row, &scope)).count(), 33);
        assert_eq!(rows[0]["text"], "📎 1\nдальше");
        assert_eq!(rows[0]["reply"], 8);
        assert_eq!(rows[32]["file"]["path"], "image-33.png");
        assert_eq!(SendMode::restore(&rows[0]["mode"]), Some(SendMode::At(123)));
        assert!(!applies(&rows[0], &("a".into(), 1, 11, 8, Value::Null)));
    }
    #[test]
    fn silent_text_and_album_keep_modes_on_both_sides_of_acceptance() {
        let mut b = crate::receipts::Book::default();
        let i = b.allocate(7, None, "много\nстрок").unwrap();
        let j = b.allocate(7, None, "второй").unwrap();
        b.record_mode(&json!({"seqs":[i,j]}), SendMode::Silent);
        let packet = b.checkpoint().unwrap();
        assert_eq!(packet["rows"][0]["mode"], "silent");
        assert_eq!(packet["rows"][1]["mode"], "silent");
        b.update(&json!({"@type":"error","@extra":{"op":"send","seq":i,"chat":7}}));
        let mut r = Resume::default();
        r.store_failures(b.take_failures(), vec![]);
        assert_eq!(r.recover[0]["mode"], "silent");
        assert_eq!(r.recover[0]["text"], "много\nстрок");
    }
    #[test]
    fn replacing_and_removing_missing_slots_keeps_absolute_order() {
        let mut r = Resume::default();
        r.missing = vec![(0, json!("a")), (2, json!("c")), (4, json!("e"))];
        assert_eq!(r.remove_missing(0, &json!("a"), true), Some(0));
        assert_eq!(r.missing[1].0, 3);
        assert_eq!(r.remove_missing(3, &json!("e"), false), Some(2));
        r.attachment_removed(0);
        assert_eq!(r.missing, vec![(0, json!("c"))]);
        assert_eq!(r.remove_missing(0, &json!("mismatch"), true), None);
    }
}
