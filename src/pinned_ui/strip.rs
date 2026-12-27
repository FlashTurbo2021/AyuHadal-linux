//! One set of logical rectangles for paint, mouse, keyboard and MSAA.
use super::*;
use crate::{composer_geometry::contains, popup::EditorRow};

type Rect = [i32; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action { Jump, Previous, Next, List, More, Retry }

pub(super) struct Layout {
    body: Rect,
    list: Option<Rect>,
    previous: Option<Rect>,
    next: Option<Rect>,
    status: Option<Rect>,
    buttons: [Option<(Action, Rect)>; 4],
}

impl Layout {
    pub(super) fn new(g: Geo, s: &State) -> Self {
        let w = (g.w - g.side).max(0);
        let mut right = g.w;
        let mut take = |width: i32| {
            let width = width.min((right - g.side).max(0));
            right -= width;
            [right, HEAD, width, HEIGHT]
        };
        let row = s.current().is_some();
        let list = (row && w >= 96).then(|| take(48));
        let waiting = s.loading() || s.phase == Phase::Refresh;
        let retry = s.phase == Phase::Retry;
        let more = !row && !waiting && !retry && s.next != 0;
        let status = (retry || more || row && waiting).then(|| take(if w >= 316 { 116 } else { 48 }));
        let arrows = row && w >= 332 && status.is_none() && (s.rows.len() > 1 || s.next != 0);
        let next = arrows.then(|| take(34));
        let previous = arrows.then(|| take(34));
        let body = [g.side, HEAD, right - g.side, HEIGHT];
        let buttons = [
            if row { Some((Action::Jump, body)) }
                else if retry || more { Some((if retry { Action::Retry } else { Action::More }, [g.side, HEAD, w, HEIGHT])) }
                else { None },
            previous.filter(|_| s.index > 0).map(|r| (Action::Previous, r)),
            if row && retry { status.map(|r| (Action::Retry, r)) } else {
                next.and_then(|r| if s.index + 1 < s.rows.len() { Some((Action::Next, r)) }
                    else if s.next != 0 { Some((Action::More, r)) } else { None })
            },
            list.map(|r| (Action::List, r)),
        ];
        Self { body, list, previous, next, status, buttons }
    }

    pub(super) fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.buttons.into_iter().flatten().find(|&(_, r)| contains(r, x, y)).map(|(a, _)| a)
    }
}

impl State {
    fn position_label(&self) -> String {
        if self.total <= 1 && self.next == 0 { return String::new() }
        let plus = if self.next != 0 && self.total <= self.rows.len() { "+" } else { "" };
        format!("{} из {}{plus}", self.index + 1, self.total)
    }

    pub(super) fn menu(&self, protected: bool) -> Vec<EditorRow> {
        let mut items = self.rows.iter().enumerate().map(|(i, pin)| {
            let text = pin.label(protected);
            let mut short: String = text.chars().take(56).collect();
            if short.len() < text.len() { short.push('…'); }
            EditorRow { id: FIRST + i, label: format!("{} · {short}", i + 1),
                enabled: true, checked: i == self.index }
        }).collect::<Vec<_>>();
        let extra = match self.phase {
            Phase::Retry => Some("Повторить загрузку закреплённых"),
            Phase::Loading | Phase::Refresh => Some("Загрузка закреплённых…"),
            _ if self.next != 0 => Some("Загрузить ещё закреплённые"),
            _ => None,
        };
        if let Some(label) = extra {
            items.push(EditorRow { id: 0, label: String::new(), enabled: false, checked: false });
            items.push(EditorRow { id: MORE, label: label.into(),
                enabled: matches!(self.phase, Phase::Ready | Phase::Retry), checked: false });
        }
        items
    }
}

impl App {
    pub(crate) fn pinned_accessible(&self, m: &Model) -> Vec<(String, String, Rect, bool)> {
        let ui = self.ui.borrow();
        let s = &ui.pins;
        if ui.zoom.is_some(){return Vec::new()}
        if let Some(post)=self.discussion_origin(m){
            return vec![post.accessible(self.geo.get())]
        }
        if !s.visible(){return Vec::new()}
        let Some(protected) = self.pin_current(m, s) else { return Vec::new() };
        let layout = Layout::new(self.geo.get(), s);
        layout.buttons.into_iter().flatten().map(|(action, rect)| {
            let name = match action {
                Action::Jump => {
                    let pin = s.current().unwrap();
                    let position = s.position_label();
                    let status = match s.phase {
                        Phase::Loading | Phase::Refresh => " Идёт обновление.",
                        Phase::Retry => " Не удалось обновить.",
                        _ => "",
                    };
                    let space = if position.is_empty() { "" } else { " " };
                    format!("Перейти к закреплённому сообщению{space}{position}. {}{status}", pin.label(protected))
                }
                Action::Previous => "Предыдущее закреплённое сообщение".into(),
                Action::Next => "Следующее закреплённое сообщение".into(),
                Action::List => "Список закреплённых сообщений".into(),
                Action::More => "Загрузить ещё закреплённые сообщения".into(),
                Action::Retry => "Не удалось загрузить закреплённые сообщения. Повторить".into(),
            };
            let id = if action == Action::Jump { s.current().unwrap().id } else { 0 };
            (format!("pin:{}:{action:?}:{id}", s.token), name, rect, false)
        }).collect()
    }

    pub unsafe fn draw_pinned(&self, p: &Pen, m: &Model, t: &view::Theme) {
        self.draw_save_notice(p, m, t);
        if let Some(post)=self.discussion_origin(m){
            post.paint(p,t);
            return
        }
        let ui = self.ui.borrow();
        let s = &ui.pins;
        if !s.visible() { return }
        let Some(protected) = self.pin_current(m, s) else { return };
        let g = p.g;
        let w = g.w - g.side;
        if w < 1 || RectVisible(p.dc, &g.rect(g.side, HEAD, w, HEIGHT)) == 0 { return }
        let layout = Layout::new(g, s);
        p.fill(g.side, HEAD, w, HEIGHT, t.base);
        p.fill(g.side, HEAD + HEIGHT - 1, w, 1, t.line);
        let mut left = g.side + 28;
        let right = g.side + layout.body[2] - 8;
        let retry = s.phase == Phase::Retry;
        let waiting = s.loading() || s.phase == Phase::Refresh;
        if w > 26 { rail(p, t, s); }
        if let Some(pin) = s.current() {
            if let Some(file) = pin.thumb.as_ref().filter(|_| !protected
                && self.preferences.get().effective_thumbnails() && right - left >= 174)
            {
                let rect = [left, HEAD + 7, 34, 34];
                p.pill(left, HEAD + 7, 34, 34, 7, t.field, t.base);
                // Only the selected, visible tile participates in the existing
                // thumbnail policy, decoder queue and exact file invalidation.
                let painted = if file.path.is_empty() {
                    self.media_tile_preview(p, file, rect, 7)
                } else {
                    self.photo_file_preview(p, file, rect, 7, false, true)
                };
                if !painted { p.text(left, HEAD + 7, 34, 34, "\u{e91b}", TINY_ICON, t.soft, DT_CENTER); }
                left += 44;
            }
            heading(p, t, left, right, "Закреплённое сообщение", &s.position_label());
            p.text(left, HEAD + 22, right - left, 23, pin.label(protected), SUB, t.ink, DT_LEFT);
        } else {
            let detail = if retry { "Не удалось загрузить" }
                else if waiting { "Загрузка…" } else { "Есть ещё сообщения" };
            heading(p, t, left, right, "Закреплённые сообщения", "");
            p.text(left, HEAD + 22, right - left, 23, detail, SUB, if retry { t.danger } else { t.secondary }, DT_LEFT);
        }
        if let Some([x, y, w, h]) = layout.status {
            let (label, glyph) = if retry { ("Повторить", "\u{e72c}") }
                else if waiting { ("Загрузка…", "\u{e712}") } else { ("Ещё", "\u{e70d}") };
            if !waiting { p.pill(x + 4, y + 8, w - 8, h - 16, 16, t.picked, t.base); }
            let color = if waiting { t.secondary } else { t.accent };
            if p.label_width(label, BOLD, h) <= w - 16 {
                p.text(x, y, w, h, label, BOLD, color, DT_CENTER);
            } else {
                p.text(x, y, w, h, glyph, ICON, color, DT_CENTER);
            }
        }
        for (rect, glyph) in [(layout.previous, "\u{e76b}"), (layout.next, "\u{e76c}")] {
            if let Some([x, y, w, h]) = rect {
                let enabled = layout.hit(x + w / 2, y + h / 2).is_some();
                p.text(x, y, w, h, glyph, TINY_ICON, if enabled { t.ink } else { t.line }, DT_CENTER);
            }
        }
        if let Some([x, y, _, _]) = layout.list {
            p.pill(x + 4, y + 7, 34, 34, 17, t.picked, t.base);
            for offset in [18, 23, 28] {
                p.pill(x + 13, y + offset, 2, 2, 1, t.accent, t.picked);
                p.pill(x + 17, y + offset, 12, 2, 1, t.accent, t.picked);
            }
        }
    }
}

// The rail shows a bounded window. The counter gives the exact position.
unsafe fn rail(p: &Pen, t: &view::Theme, s: &State) {
    let count = s.total.clamp(1, 4);
    let first = s.index.saturating_sub(1).min(s.total.saturating_sub(count));
    for n in 0..count {
        let top = (n * 36 / count) as i32;
        let bottom = ((n + 1) * 36 / count) as i32 - 2;
        let color = if n + first == s.index { t.accent } else { t.line };
        p.pill(p.g.side + 15, HEAD + 7 + top, 4, bottom - top, 2, color, t.base);
    }
}

unsafe fn heading(p: &Pen, t: &view::Theme, x: i32, right: i32, full: &str, counter: &str) {
    let available = right - x;
    let h = if crate::visual_system::text_scale() > 110 { 22 } else { 18 };
    let short;
    let counter = if available < 184 && !counter.is_empty() {
        short = counter.replace(" из ", "/");
        &short
    } else { counter };
    let badge = if counter.is_empty() { 0 } else { p.label_width(counter, SMALL, h) + 12 };
    let room = available - if badge > 0 { badge + 8 } else { 0 };
    let measured = p.label_width(full, BOLD, 22);
    let (title, width) = if measured <= room { (full, measured) }
        else { ("Закреплено", p.label_width("Закреплено", BOLD, 22).min(room)) };
    if width > 28 || badge == 0 {
        p.text(x, HEAD + 2, width, 22, title, BOLD, t.accent, DT_LEFT);
    }
    if badge > 0 && available > 0 {
        let left = if width > 28 { x + width + 8 } else { x };
        let w = badge.min(right - left);
        let top = HEAD + 13 - h / 2;
        p.pill(left, top, w, h, h / 2, t.picked, t.base);
        p.text(left, top, w, h, counter, SMALL, t.accent, DT_CENTER);
    }
}
