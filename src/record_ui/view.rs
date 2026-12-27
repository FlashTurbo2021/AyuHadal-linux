//! Inline recorder. Borrow the current samples and video frame just for this
//! paint. No recording paths, retained images or native popup windows here.
use super::{RecordAction, RecordButton};
use crate::{
    gdi::{Geo, Pen, BOLD, ICON, SMALL, SUB, TINY_ICON},
    media_input::Kind,
    model::BOTTOM,
    view::Theme,
    visual_system::tone,
};
use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_LEFT};

#[path = "view/layout.rs"]
mod layout;
#[cfg(test)]
#[path = "view/tests.rs"]
mod tests;
#[path = "view/timeline.rs"]
mod timeline;
#[path = "view/video.rs"]
mod video;
use layout::{Layout, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Stage {
    Waiting,
    Recording,
    Paused,
    Finishing,
    Ready,
    Error,
}

pub(super) struct State<'a> {
    pub(super) kind: Kind,
    pub(super) stage: Stage,
    pub(super) status: &'a str,
    pub(super) elapsed: f64,
    pub(super) limit: f64,
    pub(super) peaks: &'a [u8],
    pub(super) frame: Option<&'a crate::clip_frame::Frame>,
    pub(super) playing: bool,
    pub(super) position: f64,
    pub(super) duration: f64,
    pub(super) held: bool,
    pub(super) cancel_drag: bool,
    pub(super) lock_drag: bool,
    pub(super) can_pause: bool,
}

impl State<'_> {
    fn holding(&self) -> bool {
        self.stage == Stage::Recording && self.held
    }

    fn kind_icon(&self) -> &'static str {
        match self.kind {
            Kind::Voice => "\u{e720}",
            _ => "\u{e714}",
        }
    }

    pub(super) fn buttons(&self, g: Geo) -> impl Iterator<Item = RecordButton> {
        Layout::new(g, self.holding()).buttons(self).into_iter().flatten()
    }

    pub(super) fn panel_rect(&self, g: Geo) -> [i32; 4] {
        Layout::new(g, self.holding()).panel
    }

    pub(super) fn preview_rect(&self, g: Geo, top: i32, bottom: i32) -> Option<[i32; 4]> {
        if !matches!(self.kind, Kind::Video | Kind::VideoNote)
            || matches!(self.stage, Stage::Waiting | Stage::Error)
        {
            return None;
        }
        let size = self.frame.map_or((16, 9), |frame| (frame.width(), frame.height()));
        video::bounds(g, top, bottom, self.kind == Kind::VideoNote, size)
    }

    pub(super) fn preview_hit(&self, g: Geo, top: i32, bottom: i32, x: i32, y: i32) -> bool {
        self.stage == Stage::Ready
            && self
                .preview_rect(g, top, bottom)
                .is_some_and(|rect| video::contains(rect, self.kind == Kind::VideoNote, x, y))
    }

    pub(super) unsafe fn paint_preview(&self, p: &Pen, t: &Theme, top: i32, bottom: i32) {
        if let Some(rect) = self.preview_rect(p.g, top, bottom) {
            video::paint(self, p, t, rect);
        }
    }

    pub(super) unsafe fn paint(&self, p: &Pen, t: &Theme, y: i32) {
        let l = Layout::new(p.g, self.holding());
        let [x, _, w, _] = l.panel;
        if w < 1 {
            return;
        }
        p.pill(x, y + 4, w, p.g.h - y - 8, 24, t.base, t.wall);
        if w < 328 {
            p.text(x + 14, y + 4, (w - 70).max(0), 44, self.kind.label(), BOLD, t.ink, DT_LEFT);
            p.text(x + 14, l.cancel[1], (w - 28).max(0), 44, self.status, SUB, t.secondary, DT_LEFT);
            for button in l.buttons(self).into_iter().flatten() {
                self.paint_button(p, t, button);
            }
            return;
        }
        match self.stage {
            Stage::Waiting | Stage::Finishing | Stage::Error => {
                let error = self.stage == Stage::Error;
                let icon = if error { "\u{e783}" } else { self.kind_icon() };
                let right = if error { l.retry[0] } else { l.close[0] };
                let title = if !error {
                    self.kind.label()
                } else if p.label_width("Ошибка записи", BOLD, 44) <= right - x - 50 {
                    "Ошибка записи"
                } else {
                    "Ошибка"
                };
                p.text(
                    x + 6,
                    y + 4,
                    40,
                    44,
                    icon,
                    ICON,
                    if error { t.danger } else { t.accent },
                    DT_CENTER,
                );
                p.text(x + 48, y + 4, right - x - 50, 44, title, BOLD, t.ink, DT_LEFT);
                p.text(x + 18, l.cancel[1], w - 36, 44, self.status, SUB, t.secondary, DT_LEFT);
            }
            _ => {
                timeline::paint(self, p, t, &l);
                if self.holding() {
                    let (hint, short, ink) = if self.cancel_drag {
                        ("Отпусти для отмены", "Отпусти для отмены", t.danger)
                    } else if self.lock_drag {
                        ("Отпусти, чтобы закрепить", "Отпусти для фиксации", t.accent)
                    } else {
                        ("Отпусти, чтобы закончить", "Отпусти для просмотра", t.secondary)
                    };
                    let left = l.cancel[0] + l.cancel[2] + 8;
                    let room = x + w - left - 12;
                    let text = if p.label_width(hint, SUB, 44) <= room { hint } else { short };
                    let font = if p.label_width(text, SUB, 44) <= room { SUB } else { SMALL };
                    p.text(left, l.cancel[1], room, 44, text, font, ink, DT_CENTER);
                } else if self.stage != Stage::Ready {
                    let [x, y, w, h] = l.send;
                    let paused = self.stage == Stage::Paused;
                    let ink = if paused { t.secondary } else { t.danger };
                    let label = if paused { "Пауза" } else { "Запись" };
                    let width = p.label_width(label, BOLD, h);
                    let x = x + (w - width - 16) / 2;
                    p.pill(x, y + h / 2 - 4, 8, 8, 4, ink, t.base);
                    p.text(x + 16, y, width, h, label, BOLD, ink, DT_LEFT);
                }
            }
        }
        for button in l.buttons(self).into_iter().flatten() {
            self.paint_button(p, t, button);
        }
    }

    unsafe fn paint_button(&self, p: &Pen, t: &Theme, b: RecordButton) {
        use RecordAction::*;
        let (icon, label, bg, ink) = match b.action {
            Seek => return,
            Close => ("\u{e711}", "", t.field, t.secondary),
            Retry => ("\u{e72c}", "Повторить", t.picked, t.accent),
            Lock => (
                "\u{e74a}",
                "Закрепить",
                if self.lock_drag { t.accent } else { t.picked },
                if self.lock_drag { t.on_accent } else { t.accent },
            ),
            Cancel if self.holding() => (
                "\u{e72b}",
                "Отмена",
                if self.cancel_drag { tone::DANGER_CONTAINER } else { t.field },
                t.danger,
            ),
            Cancel => (
                "\u{e74d}",
                if self.stage == Stage::Ready { "Удалить" } else { "Отмена" },
                t.field,
                t.danger,
            ),
            Stop => ("", "Стоп", tone::DANGER_CONTAINER, t.danger),
            Pause => ("\u{e769}", "", t.picked, t.accent),
            Resume => ("\u{e768}", "", t.picked, t.accent),
            Preview if self.playing => ("\u{e769}", "Пауза", t.picked, t.accent),
            Preview => (
                "\u{e768}",
                if self.kind == Kind::Voice { "Слушать" } else { "Смотреть" },
                t.picked,
                t.accent,
            ),
            Send => ("\u{e724}", "Отправить", t.accent, t.on_accent),
        };
        let [x, y, w, h] = b.rect;
        let d = if b.action == Close { 32 } else { 38 };
        let width = if w <= 44 { d } else { w };
        p.pill(x + (w - width) / 2, y + (h - d) / 2, width, d, d / 2, bg, t.base);
        let text = if w > 44 { label } else { "" };
        let (font, text_w) = if text.is_empty() {
            (BOLD, 0)
        } else {
            let width = p.label_width(text, BOLD, h);
            if width + 32 <= w {
                (BOLD, width)
            } else {
                (SMALL, p.label_width(text, SMALL, h))
            }
        };
        let icon_w = if b.action == Stop { 12 } else { 18 };
        let span = if text.is_empty() { icon_w } else { icon_w + 6 + text_w };
        let start = x + (w - span) / 2;
        if b.action == Stop {
            p.pill(start, y + (h - 12) / 2, 12, 12, 3, ink, bg);
        } else {
            let face = if text.is_empty() && b.action != Close { ICON } else { TINY_ICON };
            p.text(start - 2, y, icon_w + 4, h, icon, face, ink, DT_CENTER);
        }
        if !text.is_empty() {
            p.text(start + icon_w + 6, y, text_w + 2, h, text, font, ink, DT_LEFT);
        }
    }
}
