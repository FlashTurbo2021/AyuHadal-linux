use super::*;

impl Editor<'_> {
    pub(super) unsafe fn schedule(&self, h: HWND) {
        if self.ready.get() && !self.styling.get() && !self.composing.get() {
            SetTimer(h, STYLE_TIMER, 100, None);
        }
    }

    pub(super) unsafe fn decorate(&self, h: HWND) {
        KillTimer(h, STYLE_TIMER);
        if !self.ready.get() || self.composing.get() || self.styling.replace(true) {
            return;
        }
        let field = GetDlgItem(h, FIELD);
        if let Some(mut text) = read(field) {
            let caret = selection(field).start;
            let active = decorations::apply(field, &text, caret, self.raw.get());
            self.active.set((active.start, active.end));
            crate::config::wipe(&mut text);
        }
        self.styling.set(false);
        for (t, msg) in [(Tool::Undo, EM_CANUNDO), (Tool::Redo, rich::EM_CANREDO)] {
            let button = GetDlgItem(h, t.id());
            let can = SendMessageW(field, msg, 0, 0) != 0;
            if can != (IsWindowEnabled(button) != 0) {
                EnableWindow(button, i32::from(can));
            }
        }
    }

    pub(super) unsafe fn unchanged(&self, field: HWND, expected: &str) -> bool {
        read(field).is_some_and(|mut now| {
            let same = now == expected;
            crate::config::wipe(&mut now);
            same
        })
    }

    unsafe fn tool(&self, h: HWND, field: HWND, text: &str, mut tool: Tool) {
        let selected = selection(field);
        let mut content = None;
        if tool.menu().is_some() || matches!(tool, Tool::Emoji | Tool::Picture) {
            let mut r = zeroed();
            GetWindowRect(GetDlgItem(h, tool.id()), &mut r);
            MapWindowPoints(null_mut(), h, (&mut r as *mut RECT).cast(), 2);
            self.nested.set(true);
            let mut failure = None;
            let mut picked = None;
            if let Some(menu) = tool.menu() {
                let mut rows = Vec::with_capacity(menu.len() + 2);
                for &(action, label) in menu {
                    if matches!(action, Tool::Quote | Tool::Source | Tool::Sup) {
                        rows.push((0, String::new()))
                    }
                    let check = tools::checked(text, &selected, action, self.raw.get());
                    let label = if check {
                        format!("✓ {label}")
                    } else {
                        label.to_owned()
                    };
                    rows.push((action.id() as usize, label));
                }
                let choice = crate::popup::show(h, &rows, r.left, r.bottom) as i32;
                picked = menu.iter().find(|(t, _)| t.id() == choice).map(|p| p.0);
            } else if tool == Tool::Emoji {
                content = crate::popup::emoji_grid(h, tools::EMOJI, r.left, r.bottom)
                    .and_then(|i| tools::EMOJI.get(i))
                    .map(|&s| s.to_owned());
            } else if let Some(pick) = self.pick {
                match pick(h) {
                    Ok(value) => content = value,
                    Err(message) => failure = Some(message),
                }
            }
            self.nested.set(false);
            if !self.valid(h) || !self.unchanged(field, text) {
                return;
            }
            if let Some(message) = failure {
                self.hint(h, Some(&message));
                if IsWindowVisible(h) != 0 {
                    self.nested.set(true);
                    modal::guarded_text(
                        h,
                        "Не удалось добавить медиа",
                        &message,
                        "Закрыть",
                        self.current,
                    );
                    self.nested.set(false);
                }
                return;
            }
            if let Some(action) = picked {
                tool = action
            } else if content.is_none() {
                return;
            }
        }
        if tool == Tool::Source {
            self.raw.set(!self.raw.get());
            self.title(h);
            InvalidateRect(GetDlgItem(h, Tool::ParagraphMenu.id()), null(), 0);
            self.decorate(h);
            SendMessageW(field, EM_SCROLLCARET, 0, 0);
            return;
        }
        let change = if let Some(value) = content {
            tools::insertion(text, selected, &value, tool == Tool::Picture)
        } else {
            format_change(text, selected, tool)
        };
        if let Some(change) = change {
            if text.get(
                byte_at(text, change.replace.start).unwrap_or(text.len())
                    ..byte_at(text, change.replace.end).unwrap_or(text.len()),
            ) != Some(change.insert.as_str())
            {
                if !replace(field, change) {
                    self.hint(
                        h,
                        Some(
                            "Не удалось вставить весь текст. Проверь изменения перед сохранением.",
                        ),
                    );
                    return;
                }
                self.decorate(h);
                SendMessageW(field, EM_SCROLLCARET, 0, 0);
            }
        } else {
            self.hint(h, Some(OVERFLOW));
        }
    }

    pub(super) fn count_band(count: usize) -> usize {
        match count {
            0..=999 => 0,
            1000..=9999 => 1,
            _ => 2,
        }
    }

    pub(super) unsafe fn changed(&self, h: HWND) {
        if self.styling.get() {
            return;
        }
        self.schedule(h);
        let count = length(GetDlgItem(h, FIELD));
        let previous = self.count.replace(count);
        if previous != count {
            let label = format!("{count} / {SOURCE_LIMIT}");
            SetWindowTextW(GetDlgItem(h, COUNT), wide(&label).as_ptr());
            if previous != usize::MAX && Self::count_band(previous) != Self::count_band(count) {
                self.layout(h);
            }
            for id in [PREVIEW, SUBMIT] {
                let b = GetDlgItem(h, id);
                let enabled = count > 0 && count <= SOURCE_LIMIT;
                if (IsWindowEnabled(b) != 0) != enabled {
                    EnableWindow(b, i32::from(enabled));
                }
            }
        }
        if self.issue.get() {
            self.hint(h, None);
        }
    }

    pub(super) unsafe fn finish(&self, h: HWND, result: Option<ResultDraft>) {
        if self.closing.replace(true) {
            return;
        }
        self.ready.set(false);
        KillTimer(h, STYLE_TIMER);
        let field = GetDlgItem(h, FIELD);
        if !field.is_null() {
            SetWindowTextW(field, w!(""));
            SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
        }
        let code = if result.is_some() { IDOK } else { IDCANCEL };
        self.result.set(result);
        EndDialog(h, code as isize);
    }

    pub(super) unsafe fn valid(&self, h: HWND) -> bool {
        if self.closing.get() {
            return false;
        }
        if (self.current)() {
            return true;
        }
        self.finish(h, None);
        false
    }

    pub(super) unsafe fn cancel(&self, h: HWND) {
        self.cancel_with(h, || {
            modal::guarded_confirm_danger(
                h,
                "Закрыть без сохранения?",
                "Изменения в статье будут потеряны. Чтобы оставить их, вернись в редактор и выбери «Черновик».",
                "Не сохранять",
                self.current,
            )
        });
    }

    pub(super) unsafe fn cancel_with(&self, h: HWND, confirm: impl FnOnce() -> bool) {
        if !self.valid(h) || self.nested.get() {
            return;
        }
        let field = GetDlgItem(h, FIELD);
        if !self.unchanged(field, self.initial) {
            self.nested.set(true);
            let discard = confirm();
            self.nested.set(false);
            if !self.valid(h) || !discard {
                return;
            }
        }
        self.finish(h, None);
    }

    pub(super) unsafe fn command(&self, h: HWND, id: i32) {
        if !self.ready.get() || !self.valid(h) || self.nested.get() {
            return;
        }
        if id == IDCANCEL {
            self.cancel(h);
            return;
        }
        if self.composing.get() {
            return;
        }
        let field = GetDlgItem(h, FIELD);
        if matches!(Tool::from_id(id), Some(Tool::Undo | Tool::Redo)) {
            let message = if id == Tool::Undo.id() {
                EM_UNDO
            } else {
                rich::EM_REDO
            };
            SendMessageW(field, message, 0, 0);
            self.decorate(h);
            if IsWindowVisible(h) != 0 {
                SetFocus(field);
            }
            return;
        }
        let Some(mut text) = read(field) else {
            self.hint(
                h,
                Some("Не удалось прочитать весь текст. Проверь длину статьи."),
            );
            return;
        };
        if let Some(tool) = Tool::from_id(id) {
            self.tool(h, field, &text, tool);
        } else if id == DRAFT {
            self.finish(
                h,
                Some(ResultDraft {
                    text,
                    submit: false,
                }),
            );
            return;
        } else if matches!(id, PREVIEW | SUBMIT) {
            if text.trim().is_empty() {
                crate::config::wipe(&mut text);
                self.hint(h, Some("Введи текст статьи."));
                return;
            }
            self.nested.set(true);
            let result = if id == PREVIEW {
                (self.preview)(&text)
            } else {
                (self.check)(&text)
            };
            self.nested.set(false);
            if !self.valid(h) {
                crate::config::wipe(&mut text);
                return;
            }
            match result {
                Ok(()) if id == SUBMIT => {
                    self.nested.set(true);
                    let confirmed = self.confirm.is_some_and(|confirm| confirm(h));
                    self.nested.set(false);
                    if self.valid(h) && confirmed && self.unchanged(field, &text) {
                        self.finish(h, Some(ResultDraft { text, submit: true }));
                        return;
                    }
                }
                Ok(()) => self.hint(h, None),
                Err(error) => {
                    self.hint(h, Some(&error));
                    if IsWindowVisible(h) != 0 {
                        self.nested.set(true);
                        modal::guarded_text(h, "Проверь статью", &error, "Закрыть", self.current);
                        self.nested.set(false);
                    }
                }
            }
        }
        crate::config::wipe(&mut text);
        if self.valid(h) && IsWindowVisible(h) != 0 {
            SetFocus(field);
        }
    }
}
