//! One list of optional editor controls for paint, mouse and MSAA. The long
//! text shortcut occupies the first line. Link and bot actions keep the last.
use super::*;
use crate::composer_geometry::contains;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Article,
    Markdown,
    Link,
    Inline,
    Keyboard,
    VideoNote,
    Video,
}

impl Tool {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Article => "compose-article",
            Self::Markdown => "compose-markdown",
            Self::Link => "preview",
            Self::Inline => "inline",
            Self::Keyboard => "reply-keyboard",
            Self::VideoNote => "record-round",
            Self::Video => "record-video",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Article => "Статья. Открыть текст в редакторе Markdown",
            Self::Markdown => "Открыть редактор статьи Markdown",
            Self::Link => "Переключить предпросмотр ссылки",
            Self::Inline => "Поиск inline-бота",
            Self::Keyboard => "Клавиатура бота",
            Self::VideoNote => "Записать кружок. Правая кнопка мыши открывает выбор камеры и микрофона",
            Self::Video => "Записать видео. Правая кнопка мыши открывает выбор камеры и микрофона",
        }
    }

    pub(crate) unsafe fn invoke(self, a: &App) {
        match self {
            Self::Article | Self::Markdown => a.open_markdown_editor(),
            Self::Link => a.toggle_link_preview(),
            Self::Inline => a.inline_search(),
            Self::Keyboard => a.reply_keyboard(),
            Self::VideoNote => a.record_start(Kind::VideoNote),
            Self::Video => a.record_start(Kind::Video),
        }
    }

    pub(super) unsafe fn draw(self, p: &Pen, t: &Theme, ui: &State, [x, y, w, h]: [i32; 4]) {
        match self {
            Self::Article => {
                let font = article_font(crate::visual_system::text_scale());
                p.pill(x, y, w, h, h / 2, t.picked, t.base);
                p.text(x, y, w, h, "Статья", font, t.accent, DT_CENTER);
            }
            Self::Markdown => p.text(x, y, w, h, "MD", BOLD, t.accent, DT_CENTER),
            Self::Inline => p.text(x, y, w, h, "@", BOLD, t.accent, DT_CENTER),
            Self::Keyboard => p.text(x, y, w, h, "\u{e765}", ICON, t.secondary, DT_CENTER),
            Self::VideoNote | Self::Video => p.text(x, y, w, h, "\u{e714}", ICON, t.secondary, DT_CENTER),
            Self::Link => {
                let enabled = ui.composition_format()["preview"]["is_disabled"] != true;
                let ink = if enabled { t.accent } else { t.soft };
                p.text(x, y, w, h, "\u{e71b}", TINY_ICON, ink, DT_CENTER);
                if !enabled {
                    p.fill(x + (w - 16) / 2, y + 31, 16, 1, ink);
                }
            }
        }
    }
}

pub(super) fn article_font(percent: u16) -> usize {
    if percent >= 125 {
        SMALL
    } else {
        BOLD
    }
}

pub(crate) unsafe fn tools(a: &App, ui: &State) -> [Option<(Tool, [i32; 4])>; 2] {
    if !a.show_editor() {
        return [None; 2];
    }
    let c = a.geo.get().composer();
    if ui.markdown() {
        return [None, Some((Tool::Markdown, c.preview))];
    }
    let input = crate::editor_snapshot::read(a.editor);
    let article = c.article(crate::visual_system::text_scale()).filter(|_| {
        !input.blank && !caption_input(ui) && a.markdown_available() && !a.resume.borrow().restoring_files()
    });
    let preview = if link_control_visible(ui, input.link) {
        Some(Tool::Link)
    } else if input.text.trim_start().starts_with('@') && a.inline_input_ready() {
        Some(Tool::Inline)
    } else if a.reply_keyboard_available() {
        Some(Tool::Keyboard)
    } else if input.units == 0 && !caption_input(ui) && ui.recovered_mode.is_none()
        && !crate::editor_art::is_composing() && ui.send_mode == crate::text_data::SendMode::Normal
        && a.recorder_available() {
        let m=a.model.borrow();
        if m.can_media(Kind::VideoNote) { Some(Tool::VideoNote) }
        else if m.can_media(Kind::Video) { Some(Tool::Video) }
        else { None }
    } else {
        None
    };
    [article.map(|rect| (Tool::Article, rect)), preview.map(|tool| (tool, c.preview))]
}

/// Return an owned action. A dialog or preview toggle can mutate the draft
/// synchronously and must never run with State borrowed by hit testing.
pub(crate) unsafe fn tool_at(a: &App, x: i32, y: i32) -> Option<Tool> {
    let c = a.geo.get().composer();
    if !contains(c.preview, x, y)
        && !c.article(crate::visual_system::text_scale()).is_some_and(|r| contains(r, x, y))
    {
        return None;
    }
    let ui = a.ui.try_borrow().ok()?;
    tools(a, &ui).into_iter().flatten().find(|(_, r)| contains(*r, x, y)).map(|(tool, _)| tool)
}

pub(crate) unsafe fn pointer_hit(a: &App, x: i32, y: i32) -> bool {
    let g = a.geo.get();
    let top = g.h - BOTTOM - g.extra;
    if y < top - 48 - 26 {
        return false;
    }
    let (left, right) = g.axis();
    if !(left..right).contains(&x) {
        return false;
    }
    let (Ok(m), Ok(ui)) = (a.model.try_borrow(), a.ui.try_borrow()) else { return false };
    if m.selected().is_none() || ui.zoom.is_some() {
        return false;
    }
    if y < top {
        let context = top - if ui.bar() { 48 } else { 0 };
        if y < context {
            return y >= context - 26 && a.sender_label(&m).is_some();
        }
        if ui.reply.is_some() && !ui.uploads.is_empty() && ui.edit.is_none() && ui.forward.is_empty() {
            return composer_geometry::combined_bar(left, right, context)
                .into_iter()
                .any(|r| contains(r, x, y));
        }
        return x >= right - 58
            || ui.edit.is_none()
                && ui.forward.is_empty()
                && (ui.reply.is_some() || !ui.uploads.is_empty());
    }
    if !ui.selected.is_empty() {
        return composer_geometry::selection_cells(right, top).into_iter().any(|r| contains(r, x, y));
    }
    if !a.show_editor() {
        return channel_notifications(g, &m, &ui).is_some_and(|r| contains(r, x, y));
    }
    let c = g.composer();
    [c.attach, c.emoji, c.send].into_iter().any(|r| contains(r, x, y)) || tool_at(a, x, y).is_some()
}
