use super::actions::Action;
use super::*;
use crate::{
    articles::reader_tint,
    gdi::{BOLD, TINY_ICON},
    links,
    view::Theme,
    App,
};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

struct Canvas<'a, 'p> {
    p: &'a Pen<'p>,
    a: &'a App,
    theme: &'a Theme,
    msg: &'a Message,
    clip: RECT,
    bg: u32,
    hits: Vec<Hit>,
}

impl Canvas<'_, '_> {
    fn bounds(&self, [x, y, w, h]: BoxDip) -> RECT {
        self.p.g.rect(x, y, w, h)
    }

    fn target(&mut self, r: RECT, action: Action) {
        let Some(r) = Reader::clipped(r, self.clip) else {
            return;
        };
        if self.hits.len() >= 160 {
            return;
        }
        let g = self.p.g;
        let (x, y) = (g.hit_unit(r.left), g.hit_unit(r.top));
        let w = g.hit_unit(r.right - 1) - x + 1;
        let h = g.hit_unit(r.bottom - 1) - y + 1;
        if let Some(hit) = Hit::new(self.msg, [x, y, w, h], action) {
            self.hits.push(hit);
        }
    }

    unsafe fn draw_run(
        &mut self,
        run: &Run,
        rect: BoxDip,
        ink: u32,
        bg: u32,
        icons: &[(i64, crate::media::File)],
        buttons: bool,
        button_rect: Option<RECT>,
    ) {
        let p = self.p;
        let r = self.bounds(rect);
        let Some(clip) = Reader::clipped(r, self.clip) else {
            return;
        };
        let (mut links, mut spoilers, mut covers, mut dates) = (vec![], vec![], vec![], vec![]);
        let custom = run.draw(
            p,
            r,
            clip,
            ink,
            bg,
            &mut links,
            &mut spoilers,
            &mut covers,
            &mut dates,
            self.msg.id as u64,
            0,
        );
        let single = buttons && spoilers.is_empty() && links.len() == 1;
        for link in links {
            // Inline buttons may only invoke a server-declared, typed link.
            if buttons
                && !matches!(
                    link.kind,
                    links::Kind::Url { hidden: true } | links::Kind::User(_)
                )
            {
                continue;
            }
            let action = match link.kind {
                links::Kind::User(id) if id > 0 => Action::Profile(id),
                links::Kind::Url { .. } if data::article_link(&link.url) => Action::Url(link.url),
                links::Kind::Hashtag => Action::Tag(link.url),
                _ => Action::Reader,
            };
            let area = if single {
                button_rect.unwrap_or(link.rect)
            } else {
                link.rect
            };
            self.target(area, action);
        }
        for (area, _) in spoilers {
            self.target(area, Action::Reader);
        }
        for date in dates {
            self.target(date.rect, Action::Reader);
        }
        if self.a.preferences.get().effective_thumbnails() {
            for (id, r) in custom {
                self.a.custom_emoji_preview(p, id, r, bg);
            }
            if !icons.is_empty() {
                for (id, slot, r) in run.article_icons(p, self.bounds(rect), clip) {
                    if let Some((_, file)) = icons.iter().find(|(k, _)| *k == id) {
                        p.fill(slot[0], slot[1], slot[2], slot[3], bg);
                        if !self.a.emoji_preview(p, file, r, bg) {
                            p.text(r[0], r[1], r[2], r[3], "…", SUB, ink, DT_CENTER);
                        }
                    }
                }
            }
        }
    }

    unsafe fn text(&mut self, t: &Text, rect @ [x, y, w, h]: BoxDip) {
        let p = self.p;
        let theme = self.theme;
        let action = t.kind == Kind::Actions || t.buttons;
        let quote = t.kind == Kind::Quote;
        let box_color = if action {
            reader_tint(self.bg, theme.accent, 16)
        } else if quote {
            reader_tint(self.bg, theme.accent, 10)
        } else if matches!(t.kind, Kind::Code | Kind::Formula) {
            reader_tint(self.bg, theme.ink, 6)
        } else {
            self.bg
        };
        let ink = if t.kind == Kind::Detail {
            theme.secondary
        } else {
            theme.ink
        };
        if box_color != self.bg {
            p.pill(x, y, w, h, if action { 14 } else { 8 }, box_color, self.bg);
        }
        if quote {
            p.pill(x, y, 3, h, 1, theme.accent, box_color);
        }
        if t.gutter > 0 {
            let at = if t.rtl { x + w - t.gutter } else { x };
            p.text(
                at,
                y + t.pad,
                t.gutter - 4,
                21,
                &t.marker,
                BOLD,
                theme.accent,
                DT_CENTER,
            );
        }
        let room = w - t.inset * 2 - t.gutter;
        let fit = logical(p.g, t.run.width).min(room);
        let align = if action {
            (room - fit) / 2
        } else if t.rtl {
            room - fit
        } else {
            0
        };
        let left = x + t.inset + if t.rtl { 0 } else { t.gutter } + align;
        self.draw_run(
            &t.run,
            [left, y + t.pad, room - align, h - 2 * t.pad],
            ink,
            box_color,
            &t.icons,
            t.buttons,
            t.whole_button.then(|| self.bounds(rect)),
        );
    }

    unsafe fn visual(&mut self, v: &data::Visual, rect @ [x, y, w, h]: BoxDip) {
        let (p, a, t) = (self.p, self.a, self.theme);
        let item = &v.item;
        let background = reader_tint(self.bg, t.ink, 5);
        p.pill(x, y, w, h, 10, background, self.bg);
        if v.spoiler {
            p.text(
                x + 8,
                y,
                w - 16,
                h,
                "Скрытое медиа  ·  Открыть статью",
                SUB,
                t.accent,
                DT_CENTER,
            );
            self.target(self.bounds(rect), Action::Reader);
            return;
        }
        self.target(self.bounds(rect), Action::Media(Box::new(item.clone())));
        let label = match item.kind {
            MediaKind::Photo => "Фото",
            MediaKind::Video => "Видео",
            MediaKind::Animation => "Анимация",
            MediaKind::Audio => "Аудиозапись",
            MediaKind::Voice => "Голосовое сообщение",
            MediaKind::Document => "Документ",
            MediaKind::Map => "Карта",
        };
        if !matches!(
            item.kind,
            MediaKind::Photo | MediaKind::Video | MediaKind::Animation
        ) {
            let icon = if item.kind == MediaKind::Document {
                "\u{e8a5}"
            } else {
                "\u{e768}"
            };
            p.pill(x + 8, y + 8, 36, 36, 18, t.picked, background);
            p.text(x + 8, y + 8, 36, 36, icon, TINY_ICON, t.accent, DT_CENTER);
            p.text(x + 54, y + 4, w - 64, 23, &item.name, BOLD, t.ink, 0);
            p.text(x + 54, y + 26, w - 64, 22, label, SUB, t.secondary, 0);
            return;
        }
        let mut painted = false;
        if a.preferences.get().effective_thumbnails() {
            if item.kind == MediaKind::Photo {
                painted = a.photo_file_preview(p, &item.file, rect, 10, false, false);
            }
            if !painted {
                if let Some(file) = v.thumb.as_ref().filter(|f| f.id != item.file.id) {
                    painted = a.preview(p, file, rect, 10);
                } else if item.kind == MediaKind::Photo {
                    painted = a.photo_file_preview(p, &item.file, rect, 10, true, false);
                }
            }
        }
        if !painted {
            p.text(x + 8, y, w - 16, h, label, BOLD, t.secondary, DT_CENTER);
        } else if item.kind != MediaKind::Photo && h >= 42 {
            let (cx, cy) = (x + w / 2 - 19, y + h / 2 - 19);
            p.pill(cx, cy, 38, 38, 19, t.base, t.base);
            p.text(cx + 1, cy, 38, 38, "\u{e768}", TINY_ICON, t.ink, DT_CENTER);
        }
    }

    unsafe fn table(&mut self, table: &data::Table, grid: &Grid, [x, y, w, h]: BoxDip) {
        let t = self.theme;
        let p = self.p;
        let edge = if table.border { 1 } else { 0 };
        if table.border {
            p.fill(x, y, w, h, reader_tint(self.bg, t.ink, 17));
        }
        for (cell, measured) in table.cells.iter().zip(&grid.cells) {
            let [l, top, cw, ch] = measured.rect;
            let (cx, cy) = (x + l, y + top);
            let area = p.g.rect(cx, cy, cw, ch);
            if Reader::clipped(area, self.clip).is_none() {
                continue;
            }
            let button = cell.rich.buttons;
            let bg = if button {
                reader_tint(self.bg, t.accent, 15)
            } else if cell.header {
                reader_tint(self.bg, t.accent, 10)
            } else if table.striped && cell.row % 2 == 1 {
                reader_tint(self.bg, t.ink, 5)
            } else {
                self.bg
            };
            if button {
                p.pill(cx + 2, cy + 2, cw - 4, ch - 4, 12, bg, self.bg);
            } else {
                p.fill(
                    cx + edge,
                    cy + edge,
                    cw - edge - i32::from(table.border && l + cw == w),
                    ch - edge - i32::from(table.border && top + ch == h),
                    bg,
                );
            }
            let tx = if button {
                ((cw - logical(p.g, measured.layout.width)) / 2).max(grid.pad)
            } else {
                measured.text_x
            };
            let ty = measured.text_y;
            self.draw_run(
                &measured.layout,
                [cx + tx, cy + ty, cw - tx - grid.pad + 2, ch - ty - edge],
                t.ink,
                bg,
                &cell.rich.icons,
                button,
                cell.rich.whole_button().then_some(area),
            );
        }
    }

    unsafe fn part(&mut self, body: &Body, rect @ [x, y, w, h]: BoxDip) {
        let p = self.p;
        let t = self.theme;
        match body {
            Body::Text(text) => self.text(text, rect),
            Body::Divider => p.fill(x, y + h / 2, w, 1, t.line),
            Body::Media(v) => self.visual(v, rect),
            Body::Table { table, grid } => self.table(table, grid, rect),
            Body::Date(label) => p.text(x, y, w, h, label, SUB, t.secondary, 0),
            Body::Expand(label) | Body::Link(label, _) => {
                let action = if let Body::Link(_, url) = body {
                    Action::Url(url.clone())
                } else {
                    Action::Reader
                };
                p.pill(x, y, w, h, 12, reader_tint(self.bg, t.accent, 10), self.bg);
                p.text(x + 12, y, w - 48, h, label, BOLD, t.accent, 0);
                p.text(
                    x + w - 30,
                    y,
                    24,
                    h,
                    "\u{e76c}",
                    TINY_ICON,
                    t.accent,
                    DT_CENTER,
                );
                self.target(self.bounds(rect), action);
            }
        }
    }
}

impl Layout {
    pub(crate) unsafe fn paint(
        &self,
        p: &Pen,
        a: &App,
        t: &Theme,
        msg: &Message,
        rect @ [x, y, w, h]: BoxDip,
        bg: u32,
    ) {
        let clip = {
            let m = a.model.borrow();
            if m.stream
                || a.locked.get()
                || m.selected().is_none_or(|c| c.private)
                || msg.restricted
                || msg.protected
                || msg.local_deleted
            {
                return;
            }
            let top = crate::model::HEAD
                + a.pinned_height(&m)
                + a.chat_tabs_height(&m)
                + a.reading_filter_height(&m);
            let bottom = a.composer_bands(&m).sender_top;
            let Some(r) = Reader::clipped(p.g.rect(x, y, w, h), p.g.rect(x, top, w, bottom - top))
            else {
                return;
            };
            r
        };
        let mut canvas = Canvas {
            p,
            a,
            theme: t,
            msg,
            clip,
            bg,
            hits: Vec::new(),
        };
        for part in &self.rows {
            let [left, top, pw, ph] = part.rect;
            let area = [x + left, y + top, pw.min(w - left), ph];
            if Reader::clipped(canvas.bounds(area), clip).is_some() {
                canvas.part(&part.body, area);
            }
        }
        Preview::read_button(p, t, self.read_rect(rect), bg, true);
        a.ui.borrow_mut().article_parts.extend(canvas.hits);
    }
}
