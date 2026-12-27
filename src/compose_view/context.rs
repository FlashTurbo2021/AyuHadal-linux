//! The 48-unit context row shares its text and icon axes with the editor.
use super::*;
use crate::interaction::Upload;

const MASK: &str = "••••••";

fn excerpt(row: Option<&Line>) -> String {
    let Some(row) = row else {
        return "Сообщение недоступно".into();
    };
    let msg = &row.data;
    let body = msg
        .attachment
        .as_ref()
        .map(|f| f.caption.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&msg.text);
    let preview = if crate::rich_layout::has_spoiler(&msg.format) {
        crate::rich::preview_message(msg)
    } else {
        crate::rich::preview_excerpt(msg, body)
    };
    preview.trim_start().lines().next().unwrap_or("Сообщение").into()
}

fn reply_text(m: &Model, ui: &State, id: i64) -> (String, String) {
    if m.stream {
        return ("Ответ".into(), MASK.into());
    }
    let row = m.row(id);
    let quote = &ui.format["reply_quote"];
    let kind = if quote.is_object() { "Цитата · локально" } else { "Ответ" };
    let title = match row {
        Some(row) => format!("{kind} · {}", m.author(&row.data)),
        None => kind.to_owned(),
    };
    let detail = if !crate::quote_ui::valid_draft_quote(m, ui, id) {
        "Цитата недоступна".into()
    } else if let (Some(row), Some(text)) = (row, quote["quote"]["text"]["text"].as_str()) {
        crate::rich::preview_excerpt(&row.data, text)
    } else {
        excerpt(row)
    };
    (title, detail)
}

/// Never put a verification error behind a long file name or a list of files.
pub(super) fn attachment_status(uploads: &[Upload]) -> Option<(Submit, &'static str, &Upload)> {
    let mut pending = None;
    for file in uploads {
        let Some(lock) = &file.recent_lock else {
            return Some((Submit::Missing, "Проверить", file));
        };
        if lock.failed() {
            return Some((Submit::Missing, "Ошибка SHA-256", file));
        }
        if pending.is_none() && file.temp.is_none() && lock.digest().is_none() {
            pending = Some((Submit::Verifying, "Проверка SHA-256…", file));
        }
    }
    pending
}

fn file_detail(m: &Model, ui: &State, file: &Upload) -> (String, bool) {
    if m.stream {
        return (MASK.into(), false);
    }
    if let Some((status, label, problem)) = attachment_status(&ui.uploads) {
        return (format!("{label} · {}", problem.name), status == Submit::Missing);
    }
    if ui.reply.is_some() {
        return (file.name.clone(), false);
    }
    if ui.uploads.len() > 1 {
        let names =
            ui.uploads.iter().rev().take(6).map(|f| f.name.as_str()).collect::<Vec<_>>().join("  ·  ");
        return (names, false);
    }
    let size = crate::transfer_data::bytes(file.recent_lock.as_ref().map_or(0, |f| f.len()));
    let mut detail = format!("{} · {size}", file.name);
    if file.spoiler && file.actual_kind().spoiler() {
        detail.push_str(" · спойлер");
    }
    if file.strip_metadata {
        detail.push_str(" · без EXIF");
    }
    if let Some(q) = file.conversion {
        detail.push_str(&format!(" → MP4 {}p", q.key()));
    }
    (detail, false)
}

unsafe fn lines(p: &Pen, t: &Theme, [x, y, w, _]: [i32; 4], title: &str, detail: &str, error: bool) {
    p.text(x, y + 5, w, 22, title, BOLD, t.accent, DT_LEFT);
    p.text(x, y + 26, w, 22, detail, SUB, if error { t.danger } else { t.secondary }, DT_LEFT);
}

unsafe fn close(p: &Pen, t: &Theme, [x, y, w, _]: [i32; 4]) {
    p.pill(x + (w - 32) / 2, y + 10, 32, 32, 16, t.field, t.wall);
    p.text(x, y + 4, w, 44, CLOSE, TINY_ICON, t.secondary, DT_CENTER);
}

pub(super) unsafe fn draw(p: &Pen, m: &Model, t: &Theme, ui: &State, a: &App, y: i32) {
    let g = p.g;
    let (left, right) = g.axis();
    let controls = g.composer();
    let x = controls.editor[0];
    let [sx, _, sw, _] = controls.send;
    let mut end = sx - 14;
    let mut icon = ATTACH;
    let mut thumb = false;
    let mut error = false;
    let (title, detail) = if let Some(&id) = ui.forward.first() {
        icon = FORWARD;
        let detail = if m.stream { MASK.into() } else { excerpt(m.row(id)) };
        (format!("Переслать · {}", ui.forward.len()), detail)
    } else if let Some(edit) = &ui.edit {
        icon = "\u{e70f}";
        let heading = if edit.sending {
            "Сохраняю изменения…"
        } else if ui.markdown() {
            "Изменение статьи · Markdown"
        } else if edit.caption {
            "Изменение подписи"
        } else {
            "Изменение сообщения"
        };
        (heading.into(), if m.stream { MASK.into() } else { excerpt(m.row(edit.id)) })
    } else if let Some(file) = ui.uploads.last() {
        let (detail, failed) = file_detail(m, ui, file);
        error = failed;
        let count = ui.uploads.len();
        if let Some(id) = ui.reply {
            let [reply, cancel, files, remove] = composer_geometry::combined_bar(left, right, y);
            let (title, quote) = reply_text(m, ui, id);
            lines(p, t, reply, &title, &quote, false);
            p.text(cancel[0], y + 4, cancel[2], 44, CLOSE, TINY_ICON, t.secondary, DT_CENTER);
            p.fill(cancel[0] + cancel[2], y + 12, 1, 28, t.line);
            lines(p, t, files, &format!("Файлы · {count} ▾"), &detail, error);
            close(p, t, remove);
            return;
        }
        if ui.uploads.iter().any(|u| {
            u.recent_lock.is_some() && (u.can_photo || crate::media_input::video_demuxer(&u.path).is_some())
        }) {
            end = right - 166;
            p.pill(right - 158, y + 10, 96, 32, 16, t.picked, t.base);
            p.text(right - 158, y + 10, 96, 32, "Качество", SUB, t.accent, DT_CENTER);
        }
        if file.kind == Kind::Photo && !file.spoiler && !m.stream {
            let size = (controls.attach[2] - 8).min(32);
            thumb = file.recent_lock.as_ref().is_some_and(|guard| {
                a.files.borrow_mut().pictures.paint_locked(
                    a.hwnd,
                    p.dc,
                    &file.path,
                    g.rect(left + 12, y + 26 - size / 2, size, size),
                    crate::pictures::Shape::Image(g.s(8)),
                    guard,
                )
            });
        }
        let title = if count > 1 {
            let group = if ui.split_files { "Раздельно" } else { "Вложения" };
            format!("{group} · {count} ▾")
        } else {
            let kind = file.actual_kind();
            if kind == Kind::Photo {
                icon = "\u{e91b}";
            }
            let label = if kind == Kind::Photo && p.label_width(kind.label(), BOLD, 22) + 18 > end - x {
                "Фото · сжатие"
            } else {
                kind.label()
            };
            format!("{label} ▾")
        };
        (title, detail)
    } else if let Some(id) = ui.reply {
        icon = "\u{e97a}";
        reply_text(m, ui, id)
    } else {
        return;
    };
    if !thumb {
        let [ix, _, iw, _] = controls.attach;
        p.text(ix, y + 4, iw, 44, icon, ICON, t.accent, DT_CENTER);
    }
    lines(p, t, [x, y, end - x, 48], &title, &detail, error);
    close(p, t, [sx, y, sw, 48]);
}
