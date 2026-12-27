//! The paint pass, pointer and accessibility provider share one measured page.
//! A warm pointer move never reads account state from disk or measures text.
use super::*;
use crate::{composer_geometry::contains, view::theme};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) const START: i32 = 56;
const EDGE: i32 = 16;
const LABEL: i32 = 48;
const SWITCH_W: i32 = 44;
const HEADER_H: i32 = 36;
const HEADER_Y: i32 = 10;
pub(super) const PICK_SECTION: usize = 778;
type Rect = [i32; 4];

/// A compact window keeps the current section and its menu in the top bar.
/// Width is independent of the draggable chat list behind settings.
pub(super) fn area(g: Geo) -> (i32, i32, i32) {
    let side = if g.w < 880 || g.h < 340 {
        0
    } else if crate::visual_system::text_scale() > 110 {
        252
    } else {
        220
    };
    let padding = if side != 0 { 24 } else { 16 };
    let width = (g.w - side - 2 * padding).clamp(1, 960);
    (side, side + (g.w - side - width) / 2, width)
}

fn header_width(g: Geo, call: bool) -> (i32, i32) {
    let (_, x, w) = area(g);
    let available = if call { w.min(g.w - 152 - x) } else { w };
    (
        available,
        match available {
            ..480 => 44,
            480..610 => 120,
            _ => 192,
        },
    )
}

fn section_step(g: Geo) -> i32 {
    ((g.h - START - 8) / SECTION_ORDER.len() as i32).clamp(30, 44)
}

pub(super) fn header(g: Geo, call: bool) -> impl Iterator<Item = (usize, Rect)> {
    let (side, x, _) = area(g);
    let compact = side == 0;
    let step = section_step(g);
    let (w, sw) = header_width(g, call);
    let back = if compact {
        [x, HEADER_Y, 44, HEADER_H]
    } else {
        [12, HEADER_Y, side - 24, HEADER_H]
    };
    let search = [x + w - sw, HEADER_Y, sw, HEADER_H];
    let section = [x + 52, HEADER_Y, (w - sw - 60).max(0), HEADER_H];
    [(9, back)]
        .into_iter()
        .chain(compact.then_some((PICK_SECTION, section)))
        .chain([(777, search)])
        .chain(
            SECTION_ORDER
                .into_iter()
                .enumerate()
                .take(if compact { 0 } else { SECTION_ORDER.len() })
                .map(move |(i, id)| {
                    (
                        id,
                        [12, START + step * i as i32, side - 24, (step - 4).max(28)],
                    )
                }),
        )
}

unsafe fn draw_header(p: &Pen, tab: usize, hot: usize, call: bool, find_key: bool) {
    let g = p.g;
    let t = theme();
    let (side, left, _) = area(g);
    let (w, sw) = header_width(g, call);
    if side != 0 {
        p.fill(0, 0, side, g.h + 2, t.base);
        if g.h >= START + section_step(g) * SECTION_ORDER.len() as i32 + 56 {
            p.text(
                28,
                g.h - 52,
                side - 44,
                32,
                concat!("Hadal  ", env!("HADAL_BUILD")),
                SUB,
                t.soft,
                DT_LEFT,
            );
        }
        p.text(
            left + 4,
            HEADER_Y,
            w - sw - 16,
            HEADER_H,
            section(tab).1,
            TITLE,
            t.ink,
            DT_LEFT,
        );
    }
    for (id, [x, y, w, h]) in header(g, call) {
        if RectVisible(p.dc, &g.rect(x, y, w, h)) == 0 {
            continue;
        }
        let hover = hot == id;
        match id {
            9 => {
                if hover {
                    p.pill(
                        x,
                        y,
                        w,
                        h,
                        22,
                        t.hover,
                        if side == 0 { t.wall } else { t.base },
                    );
                }
                p.text(x, y, 44, h, "\u{e72b}", ICON, t.ink, DT_CENTER);
                if side != 0 {
                    p.text(x + 52, y, w - 64, h, "Настройки", TITLE, t.ink, DT_LEFT);
                }
            }
            777 => {
                p.pill(
                    x,
                    y,
                    w,
                    h,
                    22,
                    if hover { t.hover } else { t.field },
                    t.wall,
                );
                if w > 44 {
                    p.text(x + 12, y, 28, h, "\u{e721}", ICON, t.secondary, DT_CENTER);
                    if w >= 184 && find_key {
                        p.text(x + 44, y, w - 122, h, "Поиск", BOLD, t.ink, DT_LEFT);
                        p.text(x + w - 78, y, 62, h, "Ctrl+F", SUB, t.secondary, DT_RIGHT);
                    } else {
                        p.text(x + 44, y, w - 56, h, "Поиск", BOLD, t.ink, DT_CENTER);
                    }
                } else {
                    p.text(x, y, w, h, "\u{e721}", ICON, t.ink, DT_CENTER);
                }
            }
            PICK_SECTION => {
                if w < 144 {
                    if hover {
                        p.pill(x, y, w, h, 22, t.hover, t.wall);
                    }
                    p.text(x, y, 36, h, section(tab).0, ICON, t.ink, DT_CENTER);
                    p.text(x + 36, y, 28, h, "\u{e70d}", TINY_ICON, t.accent, DT_CENTER);
                    continue;
                }
                let title = section(tab).1;
                let font = if w >= 340 {
                    TITLE
                } else if w >= 242 {
                    NAME
                } else {
                    BOLD
                };
                let tx = p.label_width(title, font, h).min((w - 45).max(0));
                if hover {
                    p.pill(x, y, (tx + 44).min(w), h, 22, t.hover, t.wall);
                }
                p.text(x + 8, y, tx + 3, h, title, font, t.ink, DT_LEFT);
                p.text(
                    x + tx + 12,
                    y,
                    28,
                    h,
                    "\u{e70d}",
                    TINY_ICON,
                    t.accent,
                    DT_CENTER,
                );
            }
            _ => {
                let (icon, label) = section(id);
                let active = tab == id;
                if active || hover {
                    p.pill(
                        x,
                        y,
                        w,
                        h,
                        24,
                        if active { t.picked } else { t.hover },
                        t.base,
                    );
                }
                let ink = if active { t.accent } else { t.secondary };
                p.text(x + 8, y, 36, h, icon, ICON, ink, DT_CENTER);
                p.text(
                    x + 52,
                    y,
                    w - 64,
                    h,
                    label,
                    if active { BOLD } else { SUB },
                    if active { t.ink } else { ink },
                    DT_LEFT,
                );
            }
        }
    }
}

/// Keep UTF-16 ranges for visible text, including unbroken aliases and emoji.
/// Measure only on a page, text, DPI, font scale or width change. The 96-unit
/// single-line label helper is unsuitable for account names and longer hints.
#[derive(Default)]
struct Lines {
    units: Vec<u16>,
    ranges: Vec<Range<usize>>,
    line: i32,
    width: i32,
}
impl Lines {
    fn height(&self) -> i32 {
        self.line * self.ranges.len() as i32
    }
    unsafe fn fit(p: &Pen, text: &str, font: usize, width: i32) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let mut units: Vec<u16> = text.encode_utf16().collect();
        for c in &mut units {
            if matches!(*c, 0 | 9 | 10 | 13) {
                *c = 32;
            }
        }
        let mut ranges = Vec::with_capacity(1);
        let mut at = 0;
        let mut max_w = 0;
        let dip = |px: i32| (px * 96 + p.g.dpi - 1) / p.g.dpi;
        let mut line = 0;
        let prev = SelectObject(p.dc, p.fonts.0[font]);
        let px = (p.g.s(width) - 2).max(1);
        while at < units.len() {
            let count = units.len() - at;
            let mut size: SIZE = zeroed();
            let mut fit = 0;
            let ok = GetTextExtentExPointW(
                p.dc,
                units.as_ptr().add(at),
                count as i32,
                px,
                &mut fit,
                null_mut(),
                &mut size,
            );
            if ok == 0 {
                ranges.push(at..units.len());
                line = line.max(28);
                max_w = width;
                break;
            }
            line = line.max(dip(size.cy) + 1);
            let mut end = at + fit.max(0) as usize;
            if end < units.len() {
                max_w = width;
                if units[end] != 32 {
                    if let Some(space) = units[at..end].iter().rposition(|c| *c == 32) {
                        end = at + space;
                    } else {
                        // An application alias or a chat name may be one very
                        // long word. Split only between whole graphemes.
                        let mut pos = at;
                        for cluster in String::from_utf16_lossy(&units[at..]).graphemes(true) {
                            let next = pos + cluster.encode_utf16().count();
                            if pos > at && next > end {
                                break;
                            }
                            pos = next;
                        }
                        end = pos;
                    }
                }
            } else {
                max_w = max_w.max(dip(size.cx) + 2);
            }
            if end > at {
                ranges.push(at..end);
            }
            at = end.max(at + 1);
            while at < units.len() && units[at] == 32 {
                at += 1
            }
        }
        SelectObject(p.dc, prev);
        Self {
            units,
            ranges,
            line,
            width: max_w,
        }
    }
    unsafe fn draw(&self, p: &Pen, [x, y, w, h]: Rect, font: usize, ink: u32, align: u32) {
        if self.ranges.is_empty() || w <= 0 {
            return;
        }
        let top = y + (h - self.height()) / 2;
        SelectObject(p.dc, p.fonts.0[font]);
        SetTextColor(p.dc, rgb(ink));
        for (i, range) in self.ranges.iter().enumerate() {
            let mut rect = p.g.rect(x, top + i as i32 * self.line, w, self.line);
            let line = &self.units[range.clone()];
            DrawTextW(
                p.dc,
                line.as_ptr(),
                line.len() as i32,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align,
            );
        }
    }
}

#[derive(Default)]
struct Placed {
    rect: Rect,
    label: Lines,
    detail: Lines,
    text_w: i32,
    inline: bool,
    first: bool,
    last: bool,
}
fn custom(id: usize, w: i32) -> bool {
    id == appearance::GALLERY || wallpapers::is_control(id) && wallpapers::controls(w).is_some()
}
fn selector(id: usize) -> bool {
    appearance::SELECTORS.contains(&id) || matches!(id, palettes::PALETTE | palettes::ACCENT)
}
impl Placed {
    unsafe fn measure(p: &Pen, item: &Item, y: i32, w: i32, first: bool, last: bool) -> Self {
        let section = item.section;
        let trailing = if item.checked.is_some() {
            EDGE + SWITCH_W + 16
        } else if item.id == 0 {
            EDGE
        } else {
            52
        };
        let text_w = if section {
            w - 2 * EDGE
        } else {
            w - LABEL - trailing
        };
        let label = Lines::fit(p, &item.label, if section { BOLD } else { NAME }, text_w);
        // The group heading already names the active conversation. Keep each
        // command's complete destination available to MSAA and search.
        let detail = if matches!(item.id, 810..=817) {
            Lines::default()
        } else {
            Lines::fit(p, &item.detail, SUB, text_w)
        };
        let inline = label.ranges.len() == 1
            && detail.ranges.len() == 1
            && (selector(item.id) || matches!(item.id, 110 | 409 | 419 | 422 | 466 | 476 | 507))
            && label.width + detail.width + 24 <= text_w;
        let height = if section {
            label.height() + if y == 0 { 8 } else { 12 }
        } else if inline {
            (label.height().max(detail.height()) + 12).max(40)
        } else {
            let content = label.height()
                + if detail.height() == 0 {
                    0
                } else {
                    2 + detail.height()
                };
            (content + 10).max(40)
        };
        let h = (height + 3) / 4 * 4;
        Self {
            rect: [0, y, w, h],
            label,
            detail,
            text_w,
            inline,
            first,
            last,
        }
    }
    unsafe fn draw(&self, p: &Pen, item: &Item, hot: usize, x: i32, y: i32, s: Settings) {
        let t = theme();
        let [_, _, w, h] = self.rect;
        if item.section {
            let label_h = self.label.height();
            self.label.draw(
                p,
                [x + EDGE, y + h - label_h - 4, w - EDGE * 2, label_h],
                BOLD,
                t.accent,
                DT_LEFT,
            );
            return;
        }
        let danger = matches!(item.id, 108 | 603);
        let fg = if danger { t.danger } else { t.ink };
        let hover = item.id != 0 && item.id == hot;
        let bg = if hover { t.hover } else { t.base };
        // Only the outside corners of a group are rounded. Middle rows
        // require one fill and one inset divider, with no corner raster.
        if self.first || self.last {
            p.pill(x, y, w, h, 18, bg, t.wall);
            if !self.first {
                p.fill(x, y, w, 20, bg);
            }
            if !self.last {
                p.fill(x, y + h - 20, w, 20, bg);
            }
        } else {
            p.fill(x, y, w, h, bg);
        }
        if !self.last {
            p.fill(x + LABEL, y + h - 1, (w - LABEL - EDGE).max(1), 1, t.line);
        }
        let icon = if danger {
            fg
        } else if item.id >= 1000 || hover {
            t.accent
        } else {
            t.secondary
        };
        if matches!(item.id, palettes::PALETTE | palettes::ACCENT) {
            palettes::swatch(p, [x + 8, y + (h - 32) / 2, 32, 32], item.id, s, bg);
        } else {
            p.text(x + 8, y, 32, h, item.icon, ICON, icon, DT_CENTER);
        }
        let tx = x + LABEL;
        let th = self.label.height();
        let dh = self.detail.height();
        if self.inline {
            self.label
                .draw(p, [tx, y, self.label.width, h], NAME, fg, DT_LEFT);
            self.detail
                .draw(p, [tx, y, self.text_w, h], SUB, t.accent, DT_RIGHT);
        } else {
            let gap = if dh == 0 { 0 } else { 2 };
            let top = y + (h - th - dh - gap) / 2;
            self.label
                .draw(p, [tx, top, self.text_w, th], NAME, fg, DT_LEFT);
            let ink = if selector(item.id) {
                t.accent
            } else {
                t.secondary
            };
            self.detail
                .draw(p, [tx, top + th + gap, self.text_w, dh], SUB, ink, DT_LEFT);
        }
        if let Some(on) = item.checked {
            switch(p, x + w - EDGE - SWITCH_W, y + (h - 24) / 2, on, bg);
        } else if item.id != 0 {
            let icon = if selector(item.id) {
                "\u{e70d}"
            } else {
                "\u{e76c}"
            };
            p.text(x + w - 40, y, 28, h, icon, TINY_ICON, t.soft, DT_CENTER);
        }
    }
}

pub(super) unsafe fn switch(p: &Pen, x: i32, y: i32, on: bool, bg: u32) {
    let t = theme();
    if on {
        p.pill(x, y, SWITCH_W, 24, 12, t.accent, bg);
        p.pill(x + 24, y + 4, 16, 16, 8, t.on_accent, t.accent);
        p.text(
            x + 24,
            y + 4,
            16,
            16,
            "\u{e73e}",
            TINY_ICON,
            t.accent,
            DT_CENTER,
        );
    } else {
        outlined(
            p.dc,
            p.g.rect(x, y, SWITCH_W, 24),
            p.g.s(12),
            t.field,
            bg,
            t.soft,
            p.g.s(2),
        );
        p.pill(x + 5, y + 5, 14, 14, 7, t.soft, t.field);
    }
}

#[derive(Default)]
pub(super) struct Layout {
    key: (usize, i32, i32, u16, bool),
    // The appearance page has no account-dependent rows. Reuse its measured
    // strings and controls between pointer events and accessibility queries.
    appearance: Cell<Option<(Settings, &'static str, &'static str)>>,
    items: Vec<Item>,
    placed: Vec<Placed>,
    pub(super) height: i32,
}
impl Layout {
    unsafe fn measure(p: &Pen, key: (usize, i32, i32, u16, bool), items: Vec<Item>) -> Self {
        let mut y = 0;
        let mut placed = Vec::with_capacity(items.len());
        let w = key.1;
        for (i, r) in items.iter().enumerate() {
            if r.id == appearance::GALLERY {
                let height = if key.3 > 110 { 90 } else { 82 };
                placed.push(Placed {
                    rect: [0, y, w, height],
                    ..Default::default()
                });
                y += height + 8;
                continue;
            }
            if wallpapers::is_control(r.id) {
                if let Some(controls) = wallpapers::controls(w) {
                    let mut rect = controls[r.id - appearance::INTENSITY];
                    rect[1] += y;
                    placed.push(Placed {
                        rect,
                        ..Default::default()
                    });
                    if r.id == appearance::MOVEMENT {
                        y += rect[3] + 8;
                    }
                    continue;
                }
            }
            let first = i == 0 || items[i - 1].section || custom(items[i - 1].id, w);
            let last = items.get(i + 1).is_none_or(|n| n.section);
            let pos = Placed::measure(p, r, y, w, first, last);
            y += pos.rect[3];
            placed.push(pos);
        }
        if key.0 == LOOK {
            y += appearance::COMPARISON + 8;
        }
        Self {
            key,
            appearance: Cell::default(),
            items,
            placed,
            height: y,
        }
    }
    pub(super) fn rows(&self) -> impl Iterator<Item = (&Item, Rect)> {
        self.items
            .iter()
            .zip(&self.placed)
            .map(|(r, p)| (r, p.rect))
    }
    pub(super) fn target(&self, id: usize) -> Option<Rect> {
        self.rows().find(|(r, _)| r.id == id).map(|(_, rect)| rect)
    }
    pub(super) fn hit(&self, x: i32, y: i32) -> usize {
        self.rows()
            .find(|(r, rect)| r.id != 0 && contains(*rect, x, y))
            .map_or(0, |(r, _)| r.id)
    }
    pub(super) fn offset(&self, a: &App) -> i32 {
        (a.panel.offset.get() as i32).clamp(0, settings_max(a.geo.get(), self.height))
    }
    pub(super) fn visible(&self, g: Geo, offset: i32) -> impl Iterator<Item = (&Item, Rect)> {
        let (_, left, _) = area(g);
        self.rows().filter_map(move |(r, [x, y, w, h])| {
            let y = START + y - offset;
            let top = y.max(START);
            let bottom = (y + h).min(g.h - 10);
            (bottom > top && r.id != 0).then_some((r, [left + x, top, w, bottom - top]))
        })
    }
}

impl App {
    pub(super) fn settings_layout(&self, refresh: bool) -> std::cell::Ref<'_, Layout> {
        let g = self.geo.get();
        let (_, _, w) = area(g);
        let key = (
            self.panel.tab.get(),
            w,
            g.dpi,
            crate::visual_system::text_scale(),
            self.model.borrow().stream,
        );
        let existing = self.panel.layout.borrow();
        if key == existing.key && !refresh {
            return existing;
        }
        let appearance = (key.0 == LOOK).then(|| {
            let s = self.preferences.get();
            (
                s,
                appearance::wallpaper_status(s),
                appearance::motion_detail(s),
            )
        });
        if key == existing.key && appearance.is_some() && existing.appearance.get() == appearance {
            return existing;
        }
        let rows = self.settings_rows_for(key.0);
        if key == existing.key && existing.items == rows {
            existing.appearance.set(appearance);
            return existing;
        }
        drop(existing);
        unsafe {
            let dc = GetDC(self.hwnd);
            if dc.is_null() {
                self.panel.layout.take();
            } else {
                let fonts = self.fonts.borrow();
                let p = Pen {
                    dc,
                    g,
                    fonts: &fonts,
                    underlay: None,
                };
                let measured = Layout::measure(&p, key, rows);
                measured.appearance.set(appearance);
                ReleaseDC(self.hwnd, dc);
                self.panel.layout.replace(measured);
            }
        }
        self.panel.layout.borrow()
    }
}

pub(super) unsafe fn draw(p: &Pen, a: &App) {
    let p = &Pen {
        underlay: None,
        ..*p
    };
    let g = p.g;
    let (_, x, w) = area(g);
    let tab = a.panel.tab.get();
    let hot = a.panel.hot();
    let t = theme();
    p.fill(0, 0, g.w + 2, g.h + 2, t.wall);
    if RectVisible(p.dc, &g.rect(0, 0, g.w, START)) != 0
        || RectVisible(p.dc, &g.rect(0, 0, area(g).0, g.h)) != 0
    {
        draw_header(
            p,
            tab,
            hot,
            a.call_control_visible(),
            a.settings_find_available(),
        );
    }
    let page = a.settings_layout(true);
    let offset = page.offset(a);
    a.panel.offset.set(offset as usize);
    let saved = SaveDC(p.dc);
    if saved == 0 {
        return;
    }
    let rect = g.rect(x, START, w, g.h - START - 10);
    IntersectClipRect(p.dc, rect.left, rect.top, rect.right, rect.bottom);
    let origin = START - offset;
    let s = a.preferences.get();
    for (r, pos) in page.items.iter().zip(&page.placed) {
        let [dx, top, width, h] = pos.rect;
        let y = origin + top;
        if y >= g.h - 10 {
            break;
        }
        if y + h <= START || RectVisible(p.dc, &g.rect(x + dx, y, width, h)) == 0 {
            continue;
        }
        let rect = [x + dx, y, width, h];
        if r.id == appearance::GALLERY {
            wallpapers::draw_summary(p, rect, r, s, hot == r.id);
        } else if wallpapers::is_control(r.id) && wallpapers::controls(w).is_some() {
            wallpapers::draw_control(p, rect, r, hot == r.id);
        } else {
            pos.draw(p, r, hot, x, y, s);
        }
    }
    if tab == LOOK {
        let y = origin + page.height - appearance::COMPARISON;
        if y < g.h - 10 {
            appearance::comparison(p, x, y, w, a.preferences.get());
        }
    }
    RestoreDC(p.dc, saved);
    let max = settings_max(g, page.height);
    if max > 0 {
        let (top, h) = settings_thumb(g, max, offset);
        p.pill(x + w + 8, top, 6, h, 3, t.soft, t.wall);
    }
}

#[test]
fn wrapping_uses_real_native_metrics_and_never_splits_graphemes() {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let original = crate::visual_system::text_scale();
        let test_strings=[
            ("Отправлять по Ctrl+Enter".to_owned(),NAME),
            ("Синхронизация черновиков".to_owned(),NAME),
            ("Передавать текст и форматирование в Telegram. Файлы и незавершённые правки останутся на этом устройстве".to_owned(),SUB),
            ("Имя👩‍💻".repeat(32),NAME),
        ];
        for dpi in [96, 120, 144, 168, 192] {
            for percent in crate::visual_data::TEXT_SCALES {
                crate::visual_system::set_text_scale(percent);
                let fonts = Fonts::new(dpi);
                let g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
                let p = Pen {
                    dc,
                    g,
                    fonts: &fonts,
                    underlay: None,
                };
                for (s, font) in &test_strings {
                    for width in [148, area(g).2 - LABEL - EDGE - SWITCH_W - 16] {
                        let lines = Lines::fit(&p, s, *font, width);
                        let old = SelectObject(dc, fonts.0[*font]);
                        let mut full = String::new();
                        for range in &lines.ranges {
                            let text = &lines.units[range.clone()];
                            let line = String::from_utf16(text).unwrap();
                            assert!(!line.ends_with(['👩', '\u{200d}']));
                            let mut size: SIZE = zeroed();
                            assert_ne!(
                                GetTextExtentPoint32W(
                                    dc,
                                    text.as_ptr(),
                                    text.len() as i32,
                                    &mut size
                                ),
                                0
                            );
                            assert!(
                                size.cx <= g.s(width),
                                "exceeds width at {dpi} dpi / {percent}%: {line}"
                            );
                            assert!(size.cy <= g.s(lines.line));
                            full.push_str(&line);
                        }
                        SelectObject(dc, old);
                        assert_eq!(full.replace(' ', ""), s.replace(' ', ""));
                    }
                }
                let value = row(430, "", "Тема приложения", "По настройкам Windows");
                let wide = Placed::measure(&p, &value, 0, 780, true, true);
                let narrow = Placed::measure(&p, &value, 0, 270, true, true);
                assert!(wide.inline);
                assert!(!narrow.inline);
                assert!(narrow.rect[3] > wide.rect[3]);
            }
        }
        crate::visual_system::set_text_scale(original);
        DeleteDC(dc);
    }
}
