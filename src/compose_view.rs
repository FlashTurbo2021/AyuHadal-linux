//! Composer, contextual actions and selection strip, in logical window units.
use crate::{composer_geometry, gdi::*, interaction::State, media_input::Kind, model::*, view::Theme, App};
use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_RIGHT};

mod actions;
mod context;
#[cfg(test)]
mod native;
mod viewport;
pub(crate) use actions::{pointer_hit, tool_at, tools, Tool};
pub(crate) use viewport::editor_rect;

const CLOSE: &str = "\u{e711}";
const ATTACH: &str = "\u{e723}";
const FORWARD: &str = "\u{e72a}";
pub(crate) const NOTIFICATIONS_LABEL: &str = "Уведомления канала";

/// Keep disabled reasons for blocks, closed topics and inactive sessions.
/// A channel action is useful only where its profile can actually be opened.
pub(crate) fn channel_notifications(g: Geo, m: &Model, ui: &State) -> Option<[i32; 4]> {
    let c = m.selected()?;
    if !m.ready
        || m.demo
        || m.bot
        || m.stream
        || c.blocked
        || m.closed(c)
        || c.real.as_ref().is_none_or(|d| d.id == 0 || d.kind != "channel")
        || m.can_write()
        || !ui.selected.is_empty()
        || ui.bar()
        || ui.zoom.is_some()
    {
        return None;
    }
    let (left, right) = g.axis();
    Some(composer_geometry::notification_rect(
        left,
        right,
        g.h - BOTTOM - g.extra,
        crate::visual_system::text_scale(),
    ))
}

fn caption_input(ui: &State) -> bool {
    !ui.uploads.is_empty() || ui.edit.as_ref().is_some_and(|e| e.caption)
}

/// This runs on the existing coalesced editor resize, never in history layout.
/// The editor snapshot is shared with the link toggle and input processing.
pub(crate) unsafe fn counter_height(a: &App) -> i32 {
    if !a.show_editor() {
        return 0;
    }
    let caption = caption_input(&a.ui.borrow());
    let Some((count, over)) = a.input_counter(caption) else {
        return 0;
    };
    let g = a.geo.get();
    g.composer().counter_height(
        g.side,
        crate::visual_system::text_scale(),
        caption,
        over,
        count.trim_start_matches('-').len(),
    )
}

fn limit_label(caption: bool, count: &str, over: bool) -> String {
    let input = if caption { "Подпись" } else { "Текст" };
    let action = if over { "Сократить на" } else { "Осталось" };
    format!("{input} · {action} {}", count.trim_start_matches('-'))
}

/// The same label and rectangle are used for paint and accessibility.
pub(crate) unsafe fn counter(a: &App, ui: &State) -> Option<(String, bool, [i32; 4])> {
    let g = a.geo.get();
    if g.counter == 0 || !a.show_editor() {
        return None;
    }
    let caption = caption_input(ui);
    let (count, over) = a.input_counter(caption)?;
    let rect =
        g.composer().counter_rect(g.side, g.counter, crate::visual_system::text_scale(), caption, over);
    Some((limit_label(caption, &count, over), over, rect))
}

unsafe fn draw_counter(p: &Pen, t: &Theme, label: &str, over: bool, [x, y, w, h]: [i32; 4]) {
    let ink = if over { t.danger } else { t.soft };
    if let Some((kind, amount)) = label.split_once(" · ").filter(|_| h > 24) {
        p.text(x, y, w, 24, kind, SMALL, t.secondary, DT_RIGHT);
        p.text(x, y + 24, w, 24, amount, SMALL, ink, DT_RIGHT);
    } else {
        p.text(x, y, w, h, label, SMALL, ink, DT_RIGHT);
    }
}

/// Keep the link control out of the empty composer. The shortcut is always
/// available; a visible link or an explicitly disabled preview reveals it.
fn link_control_visible(ui: &State, has_link: bool) -> bool {
    if caption_input(ui) {
        return false;
    }
    if has_link {
        return true;
    }
    let fmt = ui.composition_format();
    if fmt["preview"]["is_disabled"] == true {
        return true;
    }
    fmt["entities"].as_array().is_some_and(|entities| {
        entities.iter().any(|e| {
            e["type"]["@type"] == "textEntityTypeTextUrl" || e["type"]["@type"] == "textEntityTypeUrl"
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Submit {
    Preparing,
    Verifying,
    Missing,
    Saving,
    Save,
    Send,
    Offline,
    Empty,
    Voice,
    Denied,
    TooLong,
    Expired,
}
impl Submit {
    pub(crate) fn enabled(self) -> bool {
        matches!(self, Self::Send | Self::Offline | Self::Save | Self::Voice)
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Подготовка вложения. Отправка недоступна",
            Self::Verifying => "Проверка вложения. Отправка недоступна",
            Self::Missing => "Ошибка вложения. Проверь или восстанови файл",
            Self::Saving => "Сохранение изменений. Ожидается ответ Telegram",
            Self::Save => "Сохранить изменения",
            Self::Send => "Отправить сообщение",
            Self::Offline => "Отправить сообщение. Ожидается сеть",
            Self::Empty => "Отправить сообщение. Введи текст или добавь вложение",
            Self::Voice => "Записать голосовое сообщение. Сначала подтверди включение микрофона",
            Self::Denied => "Действие недоступно в этом чате",
            Self::TooLong => "Сократи текст перед сохранением правки",
            Self::Expired => "Время отправки прошло. Выбери другое время",
        }
    }

    pub(crate) unsafe fn current(a: &App, m: &Model, ui: &State) -> Self {
        if ui.edit.as_ref().is_some_and(|e| e.sending) {
            return Self::Saving;
        }
        let Ok(resume) = a.resume.try_borrow() else {
            return Self::Preparing;
        };
        if a.attachment_pending() || resume.restoring_files() {
            return Self::Preparing;
        }
        if resume.missing_count() > 0 {
            return Self::Missing;
        }
        if let Some((status, _, _)) = context::attachment_status(&ui.uploads) {
            return status;
        }
        if !m.can_write() || ui.uploads.iter().any(|u| !m.can_media(u.actual_kind())) {
            return Self::Denied;
        }
        if !a.send_mode_valid() {
            return Self::Expired;
        }
        let input = crate::editor_snapshot::read(a.editor);
        if !caption_input(ui) && input.blank {
            // Typed whitespace, IME pre-edit and an empty edit are still drafts.
            // Only a deliberate click can open the recorder's consent dialog.
            return if input.units == 0
                && ui.edit.is_none()
                && !ui.markdown()
                && ui.recovered_mode.is_none()
                && ui.send_mode == crate::text_data::SendMode::Normal
                && !crate::editor_art::is_composing()
                && m.ready
                && !m.demo
                && m.current_id().is_some_and(|id| id != 0)
                && !m.stream && m.can_media(Kind::Voice)
                && a.show_editor()
            {
                Self::Voice
            } else {
                Self::Empty
            };
        }
        if let Some(edit) = &ui.edit {
            let max = if ui.markdown() {
                crate::rich_message::SOURCE_LIMIT
            } else if edit.caption {
                a.text_limits().caption
            } else {
                a.text_limits().text
            };
            return if input.units > max { Self::TooLong } else { Self::Save };
        }
        if !m.demo && ui.uploads.is_empty() && !m.may_send(m.active) {
            return Self::Denied;
        }
        if !m.connected && !m.demo {
            Self::Offline
        } else {
            Self::Send
        }
    }
}

unsafe fn readonly(p: &Pen, t: &Theme, m: &Model, ui: &State, top: i32) {
    if let Some([x, y, w, h]) = channel_notifications(p.g, m, ui) {
        p.pill(x, y, w, h, h / 2, t.picked, t.wall);
        p.text(x + 6, y, 34, h, "\u{ea8f}", ICON, t.accent, DT_CENTER);
        p.text(x + 36, y, w - 72, h, NOTIFICATIONS_LABEL, BOLD, t.accent, DT_CENTER);
        p.text(x + w - 36, y, 28, h, "\u{e76c}", TINY_ICON, t.accent, DT_CENTER);
    } else {
        let (left, right) = p.g.axis();
        let width = p.label_width(m.reason(), SUB, BOTTOM).min((right - left - 56).max(1));
        let x = left + (right - left - width - 24) / 2;
        p.text(x, top, 16, BOTTOM, "\u{e72e}", TINY_ICON, t.soft, DT_CENTER);
        p.text(x + 24, top, width, BOTTOM, m.reason(), SUB, t.soft, DT_LEFT);
    }
}

unsafe fn selection(p: &Pen, t: &Theme, count: usize, top: i32) {
    let (left, right) = p.g.axis();
    let cells = composer_geometry::selection_cells(right, top);
    let room = cells[0][0] - left - 24;
    let label = format!("Выбрано {count}");
    let font = if p.label_width(&label, NAME, BOTTOM) <= room { NAME } else { BOLD };
    p.text(left + 24, top, room, BOTTOM, &label, font, t.ink, DT_LEFT);
    for (i, glyph) in ["\u{e8c8}", FORWARD, "\u{e74d}", CLOSE].iter().enumerate() {
        let [x, y, w, h] = cells[i];
        let ink = match i {
            1 => t.accent,
            2 => t.danger,
            3 => {
                p.pill(x + 4, y + 6, 40, 40, 20, t.field, t.wall);
                t.secondary
            }
            _ => t.ink,
        };
        p.text(x, y, w, h, glyph, ICON, ink, DT_CENTER);
    }
}

unsafe fn submit_button(p: &Pen, t: &Theme, status: Submit, [x, y, w, h]: [i32; 4]) {
    use Submit::*;
    let (glyph, bg, ink) = match status {
        Voice => ("\u{e720}", t.picked, t.accent),
        Send | Offline => ("\u{e724}", t.accent, t.on_accent),
        Save => ("\u{e73e}", t.accent, t.on_accent),
        Preparing | Saving | Verifying => ("\u{e823}", t.field, t.secondary),
        Missing | TooLong | Denied | Expired => {
            ("\u{e783}", crate::visual_system::tone::DANGER_CONTAINER, t.danger)
        }
        Empty => ("\u{e724}", t.field, t.soft),
    };
    p.pill(x + 2, y + 2, w - 4, h - 4, 20, bg, t.wall);
    p.text(x, y, w, h, glyph, ICON, ink, DT_CENTER);
    if status == Offline {
        // Queueing remains available. A clock marks the wait for connectivity.
        p.pill(x + 26, y + 26, 18, 18, 9, t.field, t.wall);
        p.text(x + 26, y + 26, 18, 18, "\u{e823}", TINY_ICON, t.secondary, DT_CENTER);
    }
}

pub unsafe fn draw(p: &Pen, m: &Model, t: &Theme, a: &App) {
    let p = &Pen { underlay: None, ..*p };
    let g = p.g;
    let bands = a.composer_bands(m);
    let ui = a.ui.borrow();
    let controls = g.composer();
    let [x, y, w, h] = controls.field(bands.sender_top);
    p.fill(g.side, bands.sender_top, g.w - g.side + 2, g.h - bands.sender_top + 2, t.wall);
    let can_write = m.can_write();
    if !can_write && ui.selected.is_empty() && !ui.bar() {
        readonly(p, t, m, &ui, bands.body_top);
        return;
    }
    // RichEdit has an opaque BASE background. Preserve a single unbroken
    // surface under the native window, including wrapped lines and the counter.
    if ui.recording.is_none() {
        p.pill(x, y, w, h, 22, t.base, t.wall);
    }
    if let Some(label) = a.sender_label(m) {
        let sy = bands.sender_top + 4;
        let tx = controls.editor[0];
        p.text(x, sy, controls.attach[2], 22, "\u{e77b}", TINY_ICON, t.soft, DT_CENTER);
        p.text(tx, sy, x + w - tx - 12, 22, &label, SUB, t.secondary, DT_LEFT);
    }
    if let Some(recorder) = &ui.recording {
        let top=HEAD+a.pinned_height(m)+a.chat_tabs_height(m)+a.reading_filter_height(m);
        recorder.paint(p, t, bands.context_top,top,bands.sender_top);
        return;
    }
    if ui.bar() {
        context::draw(p, m, t, &ui, a, bands.context_top);
        p.fill(x + 14, bands.body_top + 2, w - 28, 1, t.line);
    }
    if !ui.selected.is_empty() {
        selection(p, t, ui.selected.len(), bands.body_top);
        return;
    }
    if !ui.forward.is_empty() {
        let hint = if ui.forward_send.is_some() {
            "Пересылаю сообщения…"
        } else {
            "Выбери чат слева"
        };
        p.text(x, bands.body_top, w, BOTTOM, hint, BOLD, t.accent, DT_CENTER);
        return;
    }
    if !can_write {
        readonly(p, t, m, &ui, bands.body_top);
        return;
    }
    if let Some((label, over, rect)) = counter(a, &ui) {
        draw_counter(p, t, &label, over, rect);
    }
    let [x, y, w, h] = controls.attach;
    p.text(x, y, w, h, ATTACH, ICON, t.secondary, DT_CENTER);
    for (tool, rect) in tools(a, &ui).into_iter().flatten() {
        tool.draw(p, t, &ui, rect);
    }
    let [x, y, w, h] = controls.emoji;
    let picker = a.picker_open();
    if picker {
        p.pill(x + (w - 32) / 2, y + 6, 32, 32, 16, t.picked, t.base);
    }
    p.text(x, y, w, h, "\u{e899}", ICON, if picker { t.accent } else { t.secondary }, DT_CENTER);
    submit_button(p, t, Submit::current(a, m, &ui), controls.send);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_recognizes_raw_and_embedded_urls_and_remains_reversible() {
        let mut ui = State::default();
        assert!(!link_control_visible(&ui, false));
        assert!(link_control_visible(&ui, true));
        ui.format = serde_json::json!({"entities":[{"type":{"@type":"textEntityTypeTextUrl"}}]});
        assert!(link_control_visible(&ui, false));
        ui.format = serde_json::json!({"preview":{"is_disabled":true}});
        assert!(link_control_visible(&ui, false));
        ui.edit =
            Some(crate::interaction::Edit { id: 1, draft: String::new(), caption: true, sending: false });
        assert!(!link_control_visible(&ui, true));
    }

    #[test]
    fn limit_hint_names_the_input_and_explains_the_sign() {
        assert_eq!(limit_label(false, "8", false), "Текст · Осталось 8");
        assert_eq!(limit_label(true, "0", false), "Подпись · Осталось 0");
        assert_eq!(limit_label(false, "-8", true), "Текст · Сократить на 8");
        assert_eq!(limit_label(true, "-65535", true), "Подпись · Сократить на 65535");
    }
}
