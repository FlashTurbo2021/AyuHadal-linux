//! One set of logical bounds drives painting, hit testing and MSAA.
use super::*;
use crate::composer_geometry::contains;

pub(super) const RADIUS: i32 = 14;
pub(super) const SEARCH_TOP: i32 = 43;
pub(super) const SEARCH_HEIGHT: i32 = 34;
pub(super) const TABS: [(Tab, &str); 3] = [(Tab::Emoji, "Эмодзи"), (Tab::Sticker, "Стикеры"), (Tab::Gif, "GIF")];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Panel {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub bar: i32,
}

impl Panel {
    pub fn new(g: Geo, expanded: bool) -> Self {
        let (left, right) = g.axis();
        let w = (right - left - 20).max(240).min(if expanded { 560 } else { 348 });
        let bottom = g.h - BOTTOM - g.extra - 7;
        let h = (bottom - HEAD - 4).max(layout::HEADER + layout::BAR + 32).min(if expanded { 800 } else { 478 });
        Self { x: (right - w - 12).max(g.side), y: (bottom - h).max(0), w, h, bar: layout::BAR }
    }
    pub fn message(g: Geo, anchor: Option<(i32, i32)>, compact: Option<usize>) -> Self {
        let left = (g.side + 8).min((g.w - 248).max(8));
        let right = (g.w - 8).max(left + 1);
        let w = (right - left).min(348);
        let bottom = (g.h - BOTTOM - g.extra - 7).max(layout::HEADER + layout::BAR + 36);
        let top = (HEAD + 6).min((bottom - layout::HEADER - layout::BAR - 36).max(0));
        let bar = if compact.is_some() { 10 } else { layout::BAR };
        let rows = compact.map(|count| count.div_ceil(((w - 24) / 36).max(1) as usize));
        let desired = match rows {
            Some(0) => 144,
            Some(rows) => rows as i32 * 36 + 6,
            None => 292,
        };
        let h = (layout::HEADER + bar + desired).min(bottom - top);
        let (ax, ay) = anchor.unwrap_or((right - w / 2, bottom + 8));
        let x = (ax - w / 2).clamp(left, right - w);
        let y = if ay - 8 - h >= top {
            ay - 8 - h
        } else if ay + 8 + h <= bottom {
            ay + 8
        } else {
            ay - h / 2
        };
        Self { x, y: y.clamp(top, bottom - h), w, h, bar }
    }
    pub fn footer(self) -> i32 {
        self.h - self.bar
    }
    pub fn view(self) -> i32 {
        self.footer() - layout::HEADER
    }
    pub fn hit(self, x: i32, y: i32) -> bool {
        contains([self.x, self.y, self.w, self.h], x, y)
    }
    pub fn width(self) -> i32 {
        self.w - 24
    }
    fn grid(self, size: i32, cell_h: i32) -> Grid {
        Grid { columns: (self.width() / size).max(1) as usize, width: self.width(), cell_h }
    }
    pub fn emoji_grid(self) -> Grid {
        self.grid(36, 36)
    }
    pub fn sticker_grid(self) -> Grid {
        self.grid(76, 80)
    }
    pub fn gif_grid(self) -> Grid {
        self.grid(100, 96)
    }
    pub fn content_rect(self) -> [i32; 4] {
        [self.x + 10, self.y + layout::HEADER, self.width(), self.view()]
    }
    pub fn item_rect(self, band: Band, index: usize, scroll: i32) -> [i32; 4] {
        let [x, y, w, h] = band.cell(index);
        [self.x + 10 + x, self.y + layout::HEADER + y - scroll, w, h]
    }
    pub fn target(self, sections: &[SectionInfo], scroll: i32, x: i32, y: i32) -> Option<(Section, usize, [i32; 4])> {
        let viewport = self.content_rect();
        if !contains(viewport, x, y) {
            return None;
        }
        let pos = y - viewport[1] + scroll;
        let n = sections.partition_point(|s| s.band.top <= pos).checked_sub(1)?;
        let s = &sections[n];
        let index = s.band.hit(x - viewport[0], pos)?;
        Some((s.kind, index, self.item_rect(s.band, index, scroll)))
    }
    pub fn hit_cell(self, s: &State, x: i32, y: i32) -> Option<(Section, usize)> {
        let (sections, total) = s.sections(self);
        let pos = s.scroll.clamp(0, layout::scroll_limit(total, self.view()));
        self.target(&sections, pos, x, y).map(|(kind, i, _)| (kind, i))
    }
    pub fn tab(self, n: usize) -> [i32; 4] {
        let width = self.w - 46;
        let start = n as i32 * width / 3;
        [self.x + 6 + start, self.y + 3, (n as i32 + 1) * width / 3 - start, 36]
    }
    pub fn expand(self) -> [i32; 4] {
        [self.x + self.w - 39, self.y + 4, 32, 32]
    }
    pub fn stars(self) -> [i32; 4] {
        [self.x + self.w - 128, self.y + 5, 84, 31]
    }
    pub fn search(self) -> [i32; 4] {
        [self.x + 10, self.y + SEARCH_TOP, self.w - 20, SEARCH_HEIGHT]
    }
    pub fn input(self, g: Geo) -> RECT {
        let [x, y, w, h] = self.search();
        // Native EDIT is top aligned. Its empty cue uses the same body font
        // as sidebar search, so both need the same centered line box.
        let line = ((21 * i32::from(crate::visual_system::text_scale()) + 50) / 100).min(h - 4);
        g.rect(x + 32, y + (h - line) / 2, w - 64, line)
    }
    pub fn clear(self) -> [i32; 4] {
        [self.x + self.w - 42, self.y + SEARCH_TOP, 32, SEARCH_HEIGHT]
    }
    pub fn packs(self) -> [i32; 4] {
        [self.x + self.w - 104, self.y + SEARCH_TOP + SEARCH_HEIGHT, 94, layout::HEADER - SEARCH_TOP - SEARCH_HEIGHT]
    }
    pub fn retry(self, tab: Tab) -> [i32; 4] {
        let x = if tab == Tab::Gif { self.x + self.w - 10 } else { self.packs()[0] };
        [x - 30, self.packs()[1], 30, self.packs()[3]]
    }
    pub fn empty_button(self) -> Option<[i32; 4]> {
        let [x, y, w, h] = self.content_rect();
        (h >= 86).then_some([x + (w - 152) / 2, y + h / 2 + 6, 152, 34])
    }

    /// Wheel paints include the active section and the footer selection.
    /// No update ever treats a rounded corner or its background as opaque.
    pub fn scroll_area(self) -> [i32; 4] {
        let top = SEARCH_TOP + SEARCH_HEIGHT;
        [self.x + 6, self.y + top, self.w - 12, self.h - top - 6]
    }
    pub fn covers(self, g: Geo, area: RECT) -> bool {
        if area.left >= area.right || area.top >= area.bottom {
            return false;
        }
        let inside = g.rect(self.x + 1, self.y + 1, self.w - 2, self.h - 2);
        if area.left < inside.left || area.right > inside.right || area.top < inside.top || area.bottom > inside.bottom
        {
            return false;
        }
        // Six logical pixels from both edges is strictly inside a 14px
        // radius. Use the same rounded coordinates as scroll_area().
        let safe = g.rect(self.x + 6, self.y + 6, self.w - 12, self.h - 12);
        let inset = g.s(RADIUS) + 1;
        (area.left >= inside.left + inset && area.right <= inside.right - inset)
            || (area.top >= inside.top + inset && area.bottom <= inside.bottom - inset)
            || (area.left >= safe.left
                && area.right <= safe.right
                && area.top >= safe.top
                && area.bottom <= safe.bottom)
    }
    pub fn thumb(self, total: i32, scroll: i32) -> Option<(i32, i32)> {
        let view = self.view();
        let limit = layout::scroll_limit(total, view);
        if limit == 0 {
            return None;
        }
        let h = (view * view / total).clamp(20.min(view - 1), view - 1);
        let top = self.y + layout::HEADER + ((view - h) as i64 * scroll.clamp(0, limit) as i64 / limit as i64) as i32;
        Some((top, h))
    }
}

impl State {
    pub(super) fn panel(&self, g: Geo) -> Panel {
        if let Some(r) = self.reaction.as_ref() {
            Panel::message(g, r.anchor, r.compact())
        } else {
            Panel::new(g, self.expanded)
        }
    }
    pub(super) fn strip(&self, panel: Panel) -> Vec<([i32; 4], Strip, &'static str)> {
        if panel.bar < layout::BAR {
            return Vec::new();
        }
        let mut buttons = Vec::with_capacity(16);
        let mut push = |choice: Strip, label: &'static str| buttons.push(([0; 4], choice, label));
        if let Some(r) = self.reaction.as_ref() {
            r.strip(self, &mut push);
        } else if self.tab == Tab::Emoji && self.source == Source::Recent {
            if !self.recent_list.is_empty() {
                push(Strip::Jump(Section::Recent), "\u{e823}");
            }
            for (i, &icon) in CATEGORY_ICONS.iter().enumerate() {
                if self.groups.get(i).is_some_and(|group| !group.is_empty()) {
                    push(Strip::Jump(Section::Category(i)), icon);
                }
            }
            if !self.packs.is_empty() {
                push(Strip::Jump(Section::PackPreview(0)), "\u{e8b7}");
            }
            // Trending and archived sets remain reachable from the header.
            // Keep the nine category targets comfortably spaced on narrow panes.
        } else if self.tab == Tab::Gif {
            push(Strip::Recent, "\u{e735}");
            push(Strip::GifQuery("реакция"), "Реакции");
            push(Strip::GifQuery("смех"), "Смех");
            push(Strip::GifQuery("кот"), "Коты");
        } else {
            if self.catalog_return.is_some() {
                push(Strip::BackCatalog, "\u{e72b}");
            }
            push(Strip::Recent, if self.tab == Tab::Emoji { "\u{e72b}" } else { "\u{e823}" });
            if self.tab == Tab::Sticker {
                push(Strip::Favorite, "\u{e735}");
            }
            push(Strip::Trending, "🔥");
            push(Strip::Archived, "\u{e7b8}");
            let cap = ((panel.w - 16) / 36).max(6) as usize;
            if !self.source.catalog() && self.catalog_return.is_none() {
                for pack in self.packs.iter().take(cap.saturating_sub(6)) {
                    push(Strip::Pack(pack.id), "\u{e8b7}");
                }
            }
            if matches!(self.source, Source::Pack(_)) && self.installed.is_some() {
                push(Strip::Manage, if self.installed == Some(true) { "\u{e712}" } else { "\u{e710}" });
            }
            push(Strip::Menu, "\u{e8b7}");
        }
        let n = buttons.len().max(1) as i32;
        let gif = self.tab == Tab::Gif;
        let available = (panel.w - 16).min(if gif { 356 } else { n * 42 });
        let start = panel.x + (panel.w - available) / 2;
        let edge = |i: i32| {
            if gif && i > 0 {
                44 + (i - 1) * (available - 44) / 3
            } else {
                i * available / n
            }
        };
        for (i, (rect, _, _)) in buttons.iter_mut().enumerate() {
            let left = edge(i as i32);
            *rect = [start + left, panel.y + panel.footer() + 3, edge(i as i32 + 1) - left, layout::BAR - 6];
        }
        buttons
    }

    pub(super) fn strip_name(&self, choice: Strip) -> &str {
        match choice {
            Strip::Jump(Section::ReactionOther) => "Другие эмодзи",
            Strip::Recent if self.reaction.is_some() => "Назад к списку",
            Strip::Jump(Section::Recent) => "Недавние",
            Strip::Jump(Section::Category(i)) => CATEGORY_NAMES[i],
            Strip::Jump(_) => "Мои наборы",
            Strip::Recent if self.tab == Tab::Gif => "Сохранённые GIF",
            Strip::Recent if self.tab == Tab::Emoji => "Все эмодзи",
            Strip::Recent => "Недавние",
            Strip::Favorite => "Избранные",
            Strip::Pack(id) => self.packs.iter().find(|p| p.id == id).map_or("Набор", |p| p.title.as_str()),
            Strip::Manage if self.installed == Some(true) => "Управление набором",
            Strip::Manage if self.archived => "Восстановить набор",
            Strip::Manage => "Установить набор",
            Strip::Menu => "Все наборы и поиск",
            Strip::GifQuery(q) => q,
            Strip::Trending => "Популярные наборы",
            Strip::Archived => "Архив наборов",
            Strip::BackCatalog => "Назад к каталогу",
        }
    }

    pub(super) fn reflow(&mut self, old: Panel, new: Panel) {
        if old.w == new.w && old.h == new.h {
            return;
        }
        let (before, _) = self.sections(old);
        let anchor = before.iter().find_map(|r| {
            let i = r.band.visible(self.scroll, old.view()).next()?;
            Some((r.kind, i, r.band.cell(i)[1] - self.scroll))
        });
        let (after, total) = self.sections(new);
        if let Some((kind, index, dy)) = anchor {
            if let Some(row) = after.iter().find(|r| r.kind == kind) {
                self.scroll = row.band.cell(index)[1] - dy;
            }
        }
        self.scroll = self.scroll.clamp(0, layout::scroll_limit(total, new.view()));
        if !self.waiting {
            self.restore_scroll = None;
        }
        self.wheel_remainder = 0;
        self.hover = None;
    }

    fn move_by(&mut self, panel: Panel, amount: i32) -> bool {
        let (_, total) = self.sections(panel);
        let next = self.scroll.saturating_add(amount).clamp(0, layout::scroll_limit(total, panel.view()));
        self.restore_scroll = None;
        if self.scroll == next {
            return false;
        }
        self.scroll = next;
        true
    }
    fn wheel_step(&mut self, delta: i32) -> i32 {
        // Preserve sub-pixel deltas from precision touchpads.
        let units = delta.saturating_mul(3).saturating_add(self.wheel_remainder);
        self.wheel_remainder = units % 4;
        -(units / 4)
    }
}

impl App {
    pub(crate) fn picker_covers(&self, area: RECT) -> bool {
        if !self.picker_open() || self.contact_is_open() || self.locked.get() || !self.picker_allowed() {
            return false;
        }
        let g = self.geo.get();
        self.stickers.borrow().panel(g).covers(g, area)
    }

    pub(crate) unsafe fn print_picker_input(&self, dc: HDC) {
        let input = self.picker_input();
        if input.is_null()
            || !self.picker_open()
            || !self.picker_allowed()
            || self.locked.get()
            || self.panel.open()
            || self.contact_overlay()
        {
            return;
        }
        let g = self.geo.get();
        let r = self.stickers.borrow().panel(g).input(g);
        let save = SaveDC(dc);
        if save != 0 {
            IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
            SetViewportOrgEx(dc, r.left, r.top, null_mut());
            SendMessageW(input, WM_PRINTCLIENT, dc as usize, (PRF_CLIENT | PRF_ERASEBKGND) as isize);
            RestoreDC(dc, save);
        }
    }

    pub(super) unsafe fn picker_dirty(&self, [x, y, w, h]: [i32; 4]) {
        InvalidateRect(self.hwnd, &self.geo.get().rect(x, y, w, h), 0);
    }
    pub(super) unsafe fn picker_redraw(&self, panel: Panel) {
        self.picker_dirty(panel.scroll_area());
    }
    pub(super) unsafe fn picker_refresh(&self) {
        let s = self.stickers.borrow();
        if !s.open {
            return;
        }
        let p = s.panel(self.geo.get());
        drop(s);
        self.picker_dirty([p.x + 6, p.y + 6, p.w - 12, p.h - 12]);
    }
    pub(super) unsafe fn picker_scrollbar(&self, panel: Panel, y: i32, press: bool) {
        let mut s = self.stickers.borrow_mut();
        let (_, total) = s.sections(panel);
        let Some((top, thumb)) = panel.thumb(total, s.scroll) else {
            return;
        };
        let on_thumb = (top..top + thumb).contains(&y);
        if press {
            s.drag_offset = Some(if on_thumb { y - top } else { thumb / 2 });
        }
        let Some(grab) = s.drag_offset else { return };
        let old = s.scroll;
        if !press || !on_thumb {
            let travel = panel.view() - thumb;
            let position = (y - panel.y - layout::HEADER - grab).clamp(0, travel);
            let limit = layout::scroll_limit(total, panel.view());
            s.scroll = ((position as i64 * limit as i64 + travel as i64 / 2) / travel as i64) as i32;
        }
        s.restore_scroll = None;
        s.wheel_remainder = 0;
        if let Some(r) = &mut s.reaction {
            r.focus = None;
        }
        let changed = s.scroll != old || s.hover.is_some();
        s.hover = None;
        drop(s);
        if press {
            SetCapture(self.hwnd);
        }
        if changed {
            self.picker_redraw(panel);
        }
    }

    pub unsafe fn picker_end_drag(&self) {
        let drag = self.stickers.borrow_mut().drag_offset.take();
        if drag.is_some() && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
    }

    pub(crate) fn bench_picker_offset(&self) -> i32 {
        self.stickers.borrow().scroll
    }

    pub unsafe fn picker_wheel(&self, x: i32, y: i32, delta: i32) -> bool {
        if !self.picker_open() {
            return false;
        }
        let mut s = self.stickers.borrow_mut();
        let panel = s.panel(self.geo.get());
        if !panel.hit(x, y) {
            return false;
        }
        let delta = s.wheel_step(delta);
        let changed = delta != 0 && s.move_by(panel, delta);
        if changed {
            s.hover = Some((x, y));
            if let Some(r) = &mut s.reaction {
                r.focus = None;
            }
        }
        drop(s);
        if changed {
            self.picker_redraw(panel);
        }
        true
    }

    pub(crate) unsafe fn picker_page_key(&self, key: u16) -> bool {
        if !self.picker_open() || !matches!(key, VK_PRIOR | VK_NEXT) {
            return false;
        }
        let mut s = self.stickers.borrow_mut();
        let panel = s.panel(self.geo.get());
        let row = match s.tab {
            Tab::Emoji if !s.source.catalog() => panel.emoji_grid().cell_h,
            Tab::Gif => panel.gif_grid().cell_h,
            _ => panel.sticker_grid().cell_h,
        };
        let page = (panel.view() / row).max(1) * row;
        let changed = s.move_by(panel, if key == VK_PRIOR { -page } else { page }) || s.hover.is_some();
        s.wheel_remainder = 0;
        s.hover = None;
        drop(s);
        if changed {
            self.picker_redraw(panel);
        }
        true
    }

    pub unsafe fn picker_pointer(&self, x: i32, y: i32) -> bool {
        if !self.picker_open() {
            return false;
        }
        let panel = self.stickers.borrow().panel(self.geo.get());
        if self.stickers.borrow().drag_offset.is_some() {
            self.picker_scrollbar(panel, y, false);
            return true;
        }
        let mut s = self.stickers.borrow_mut();
        let next = panel.hit(x, y).then_some((x, y));
        let old = s.hover;
        if old == next {
            return next.is_some();
        }
        s.hover = next;
        let points = [old, next];
        let at_grid = points.iter().flatten().any(|&(x, y)| contains(panel.content_rect(), x, y));
        let keyboard = at_grid && s.reaction.as_mut().is_some_and(|r| r.focus.take().is_some());
        let at_bar = points.iter().flatten().any(|&(_, y)| y >= panel.y + panel.footer());
        let grid = at_grid.then(|| s.sections(panel).0);
        let strip = at_bar.then(|| s.strip(panel));
        let hovered = |point: Option<(i32, i32)>| {
            let (x, y) = point?;
            if let Some((_, _, rect)) = grid.as_ref().and_then(|v| panel.target(v, s.scroll, x, y)) {
                let [l, t, w, h] = rect;
                let top = t.max(panel.y + layout::HEADER);
                return Some(([l, top, w, (t + h).min(panel.y + panel.footer()) - top], None));
            }
            strip.as_ref()?.iter().find(|(r, _, _)| contains(*r, x, y)).map(|(r, c, _)| (*r, Some(*c)))
        };
        let prev = hovered(old);
        let current = hovered(next);
        let header_hint = |point: Option<(i32, i32)>| {
            let (x, y) = point?;
            if s.reaction.is_some() && contains(panel.expand(), x, y) {
                Some("Закрыть")
            } else if contains(panel.expand(), x, y) {
                Some(if s.expanded { "Свернуть панель" } else { "Развернуть панель" })
            } else if contains(panel.clear(), x, y) && !s.query.is_empty() {
                Some("Очистить поиск")
            } else if contains(panel.retry(s.tab), x, y)
                && (s.waiting || !s.message.is_empty())
                && (panel.empty_button().is_none() || !s.sections(panel).0.is_empty())
            {
                Some(if s.waiting { "Обновляем список…" } else { s.message.as_str() })
            } else {
                None
            }
        };
        let hint = header_hint(next);
        if !keyboard && prev == current && header_hint(old) == hint {
            return next.is_some();
        }
        let tip = current.and_then(|(_, c)| c).map(|c| s.strip_name(c)).or(hint).map(str::to_owned).or_else(|| {
            s.reaction.as_ref()?;
            let (kind, i, _) = panel.target(grid.as_ref()?, s.scroll, x, y)?;
            s.reaction_name(kind, i)
        });
        drop(s);
        if keyboard {
            self.picker_redraw(panel);
        }
        if let Some(label) = tip {
            self.picker_tip_at(&label, x, y);
        } else {
            self.settings_tip_hide();
        }
        for (mut rect, choice) in [prev, current].into_iter().flatten() {
            if choice.is_some() {
                rect[1] += 3;
                rect[3] -= 6;
            }
            self.picker_dirty(rect);
        }
        next.is_some()
    }
}
