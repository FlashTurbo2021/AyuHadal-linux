//! Measure once, in the same fonts and units used by paint, hit testing and MSAA.
use super::*;

const COLUMN_GAP: i32 = 18;

fn is_key(value: &str) -> bool {
    if value == "Не назначено" || value == "Enter" {
        return true;
    }
    let mut key = value;
    for prefix in ["Ctrl+", "Alt+", "Shift+"] {
        key = key.strip_prefix(prefix).unwrap_or(key);
    }
    if key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n))
    {
        return true;
    }
    key.len() < value.len()
        && ((key.len() == 1 && key.as_bytes()[0].is_ascii_graphic())
            || matches!(
                key,
                "Backspace" | "Tab" | "Enter" | "End" | "Home" | "Left" | "Right"
            ))
}

// A middle dot also occurs in chat names, file descriptions and setting values.
// Shortcut help and the shortcut editor put the same key on opposite sides.
fn parts(item: &MenuItem) -> (&str, &str, bool) {
    let mut label = item.label.as_str();
    if matches!(item.kind, Kind::Action) {
        label = label.strip_prefix("✓ ").unwrap_or(label).trim_start();
        if let Some((a, b)) = label.split_once("  ·  ") {
            if is_key(a) {
                return (b, a, true);
            }
            if is_key(b) {
                return (a, b, true);
            }
        }
    } else if let Some((a, b)) = label.rsplit_once(" · ") {
        if is_key(b)
            && matches!(
                item.kind,
                Kind::MessageAction { .. } | Kind::EditorAction { .. } | Kind::QuickStyle { .. }
            )
        {
            return (a, b, true);
        }
        if item.id == 1610 && matches!(item.kind, Kind::MessageAction { .. }) {
            return (a, b, false);
        }
    }
    (label, "", false)
}

#[derive(Default)]
pub(super) struct RowText<'a> {
    pub(super) title: &'a str,
    pub(super) extra: &'a str,
    pub(super) shortcut: bool,
    pub(super) stacked: bool,
    pub(super) title_w: i32,
    pub(super) title_h: i32,
    pub(super) extra_w: i32,
    pub(super) extra_h: i32,
    pub(super) split: usize,
}

impl RowText<'_> {
    fn width(&self) -> i32 {
        if self.shortcut {
            self.title_w + COLUMN_GAP + self.extra_w
        } else {
            self.title_w.max(self.extra_w)
        }
    }
}

// DrawText's CALCRECT may round a fraction of a DIP down at 125/175% DPI.
// Measure wrapped lines against the smallest possible rounded column, then
// round their height up. The full label always remains the accessible name.
struct Measure<'a> {
    dc: HDC,
    fonts: &'a Fonts,
    dpi: i32,
    buffer: Vec<u16>,
    original: HGDIOBJ,
}

impl Measure<'_> {
    unsafe fn row<'a>(&mut self, item: &'a MenuItem) -> RowText<'a> {
        let (title, extra, shortcut) = parts(item);
        let (title_w, title_h) = self.size(title, SUB, None);
        let (extra_w, extra_h) = self.size(extra, SMALL, None);
        RowText {
            title,
            extra,
            shortcut,
            title_w,
            title_h,
            extra_w,
            extra_h,
            ..Default::default()
        }
    }

    unsafe fn size(&mut self, value: &str, font: usize, wrap: Option<i32>) -> (i32, i32) {
        if value.is_empty() {
            return (0, 0);
        }
        if self.dc.is_null() {
            return (value.chars().count() as i32 * 9, 20);
        }
        let old = SelectObject(self.dc, self.fonts.0[font]);
        if self.original.is_null() {
            self.original = old;
        }
        self.buffer.clear();
        self.buffer.extend(value.encode_utf16());
        let mut r = RECT {
            left: 0,
            top: 0,
            right: wrap.map_or(0, |w| w * self.dpi / 96),
            bottom: 0,
        };
        let mode = if wrap.is_some() {
            DT_WORDBREAK | DT_EDITCONTROL
        } else {
            DT_SINGLELINE
        };
        DrawTextW(
            self.dc,
            self.buffer.as_ptr(),
            self.buffer.len() as i32,
            &mut r,
            DT_CALCRECT | DT_NOPREFIX | mode,
        );
        let dip =
            |n: i32| ((i64::from(n) * 96 + i64::from(self.dpi) - 1) / i64::from(self.dpi)) as i32;
        (dip(r.right - r.left) + 1, dip(r.bottom - r.top))
    }
}

impl Drop for Measure<'_> {
    fn drop(&mut self) {
        if !self.dc.is_null() {
            unsafe {
                if !self.original.is_null() {
                    SelectObject(self.dc, self.original);
                }
                DeleteDC(self.dc);
            }
        }
    }
}

impl<'a> Slot<'a> {
    fn new(item: &'a MenuItem) -> Self {
        let ready = !matches!(&item.kind, Kind::EditorAction { enabled: false, .. })
            && !matches!(&item.kind, Kind::Reaction(k) if crate::social::custom_id(k).is_some());
        Self {
            kind: &item.kind,
            id: item.id,
            label: &item.label,
            text: RowText::default(),
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            text_h: 0,
            ready: Cell::new(ready),
            line: false,
        }
    }

    pub(super) fn checked(&self) -> bool {
        matches!(
            self.kind,
            Kind::EditorAction { checked: true, .. }
                | Kind::QuickStyle { checked: true, .. }
                | Kind::Folder { checked: true, .. }
        ) || matches!(self.kind, Kind::Action) && self.label.starts_with("✓ ")
    }

    unsafe fn fit(&mut self, measure: &mut Measure<'_>, width: i32, left: i32, compact: bool) {
        let available = (width - left - RIGHT_PAD).max(1);
        let t = &mut self.text;
        t.stacked = !t.extra.is_empty() && (!t.shortcut || t.width() > available);
        if t.title_w > available || t.title.contains(['\n', '\r']) {
            t.title_h = measure.size(t.title, SUB, Some(available)).1;
        }
        t.title_w = if t.shortcut && !t.stacked {
            available - t.extra_w - COLUMN_GAP
        } else {
            available
        };
        if t.stacked {
            if !t.shortcut {
                if t.extra_w > available {
                    t.extra_h = measure.size(t.extra, SMALL, Some(available)).1;
                }
                t.extra_w = available;
            } else if t.extra_w > width - RIGHT_PAD - PAD - 4 {
                // On an extremely narrow screen, break only between modifiers.
                t.split = t
                    .extra
                    .match_indices('+')
                    .map(|(i, _)| i + 1)
                    .min_by_key(|i| i.abs_diff(t.extra.len() / 2))
                    .unwrap_or(0);
                if t.split > 0 {
                    t.extra_h *= 2;
                }
                t.extra_w = width - RIGHT_PAD - PAD - 4;
            }
        }
        self.text_h = if t.stacked {
            t.title_h + 1 + t.extra_h
        } else {
            t.title_h.max(t.extra_h)
        }
        .max(18);
        self.h = if compact {
            26.max(self.text_h + 6)
        } else {
            30.max(self.text_h + 8)
        };
        self.x = PAD;
        self.w = width - 2 * PAD;
    }
}

impl<'a> Menu<'a> {
    pub(super) unsafe fn new(
        items: &'a [MenuItem],
        app: Option<&'a crate::App>,
        dpi: i32,
        width: i32,
        height: i32,
    ) -> Self {
        let mut fonts = Fonts::new(dpi);
        let mut slots = Vec::with_capacity(items.len());
        let mut icons = false;
        let mut line = false;
        let mut natural = 0;
        let grid = items
            .first()
            .is_some_and(|i| matches!(i.kind, Kind::Folder { .. }));
        let mut measure = Measure {
            dc: CreateCompatibleDC(null_mut()),
            fonts: &fonts,
            dpi,
            buffer: Vec::new(),
            original: null_mut(),
        };
        for item in items.iter().filter(|i| {
            matches!(
                i.kind,
                Kind::Reaction(_) | Kind::QuickStyle { .. } | Kind::Folder { .. }
            )
        }) {
            let mut slot = Slot::new(item);
            if matches!(item.kind, Kind::QuickStyle { .. }) {
                slot.text = measure.row(item);
                // Formatting hints have no icon gutter.
                natural = natural.max(slot.text.width() - 24);
            }
            slots.push(slot);
        }
        let cells = slots.len();
        let reactions = if grid { 0 } else { cells };
        let styles = slots
            .first()
            .is_some_and(|s| matches!(s.kind, Kind::QuickStyle { .. }));
        if cells != 0 {
            line = true;
        }
        for item in items {
            match item.kind {
                Kind::Reaction(_) | Kind::QuickStyle { .. } | Kind::Folder { .. } => continue,
                Kind::Separator => {
                    line = !slots.is_empty();
                    continue;
                }
                _ => {}
            }
            let mut slot = Slot::new(item);
            icons |= slot.checked()
                || matches!(
                    item.kind,
                    Kind::MessageAction { .. } | Kind::EditorAction { .. }
                );
            slot.text = measure.row(item);
            natural = natural.max(slot.text.width());
            slot.line = line;
            line = false;
            slots.push(slot);
        }
        let compact = crate::visual_system::compact_density();
        let text_left = if icons { 40 } else { 16 };
        let min = if grid {
            FOLDER_COLUMNS as i32 * FOLDER_CELL + 2 * PAD
        } else if reactions != 0 {
            252
        } else if icons {
            216
        } else {
            192
        };
        let percent = i32::from(crate::visual_system::text_scale()).max(100);
        let cap = if icons { 364 } else { 492 };
        let w = (natural + text_left + RIGHT_PAD)
            .clamp(min, cap * percent / 100)
            .min(width);
        let inner = w - 2 * PAD;
        let mut y = PAD;
        let mut columns = 0;
        let mut hint_y = None;
        let mut hint_h = QUICK_HINT;
        if cells > 0 {
            let limit = if grid { FOLDER_COLUMNS } else { cells };
            let max_columns = limit.min((inner / if grid { 32 } else { 28 }).max(1) as usize);
            let rows = cells.div_ceil(max_columns);
            columns = cells.div_ceil(rows);
            let size = if grid { FOLDER_CELL } else { ROW };
            let step = (inner / columns as i32).min(FOLDER_CELL);
            for row in slots[..cells].chunks_mut(columns) {
                let origin = (w - row.len() as i32 * step) / 2;
                for (col, slot) in row.iter_mut().enumerate() {
                    if styles {
                        slot.fit(&mut measure, w, 16, compact);
                        hint_h = hint_h.max(slot.text_h + 4);
                    }
                    slot.x = origin + col as i32 * step;
                    slot.y = y;
                    slot.w = step;
                    slot.h = size;
                }
                y += size;
            }
            if grid || styles {
                hint_y = Some(y);
                y += hint_h;
            }
        }
        for slot in &mut slots[cells..] {
            if slot.line {
                y += SEPARATOR;
            }
            slot.fit(&mut measure, w, text_left, compact);
            slot.y = y;
            y += slot.h;
        }
        drop(measure);
        if reactions > 0 && !styles {
            let face = CreateFontW(
                -scale(20, dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                w!("Segoe UI Emoji"),
            );
            if !face.is_null() {
                DeleteObject(std::mem::replace(&mut fonts.0[TITLE], face));
            }
        }
        let full = y + PAD;
        let h = height.min(full);
        Self {
            app,
            scope: app.map(|a| {
                (
                    a.profile().map(|p| p.id),
                    a.model.borrow().current_id(),
                    a.current_topic_target(),
                )
            }),
            opened: std::time::Instant::now(),
            g: Geo {
                w,
                h,
                side: 0,
                dpi,
                extra: 0,
                counter: 0,
                channel_width: 0,
            },
            slots,
            reactions,
            cells,
            columns,
            hint_y,
            hint_h,
            text_left,
            overflow: full - h,
            fonts,
            offset: Cell::new(0),
            hot: Cell::new(NONE),
            keyboard: Cell::new(false),
            closed: Cell::new(false),
            access_choice: Cell::new(None),
        }
    }

    // The shared history scrollbar measures from the bottom. Menus open at
    // the top, so convert the offset once and use its exact inverse on drag.
    pub(super) fn scrollbar(&self) -> crate::nav_data::Range {
        crate::nav_data::Range::new(
            PAD,
            self.g.h - PAD,
            self.overflow,
            self.overflow - self.offset.get(),
            false,
            false,
        )
    }

    pub(super) fn visible_rect(&self, slot: &Slot) -> [i32; 4] {
        let y = slot.y - self.offset.get();
        let top = y.max(PAD);
        let bottom = (y + slot.h).min(self.g.h - PAD);
        if bottom <= top {
            return [slot.x, if y < PAD { 0 } else { self.g.h }, slot.w, 0];
        }
        [slot.x, top, slot.w, bottom - top]
    }

    pub(super) fn hit(&self, x: i32, y: i32) -> usize {
        if y < self.g.s(PAD) || y >= self.g.s(self.g.h - PAD) {
            return NONE;
        }
        let row = self.g.hit_unit(y) + self.offset.get();
        let first = self.slots.partition_point(|s| s.y + s.h <= row);
        self.slots[first..]
            .iter()
            .take_while(|s| s.y <= row)
            .position(|s| (self.g.s(s.x)..self.g.s(s.x + s.w)).contains(&x))
            .map_or(NONE, |i| first + i)
    }

    pub(super) fn tab(&self, back: bool) -> usize {
        let n = self.slots.len();
        let i = self.hot.get();
        if n == 0 {
            return NONE;
        }
        if back {
            if i == 0 || i == NONE {
                n - 1
            } else {
                i - 1
            }
        } else if i == NONE {
            0
        } else {
            (i + 1) % n
        }
    }

    pub(super) fn next(&self, key: u16) -> usize {
        let n = self.slots.len();
        let i = self.hot.get();
        if n == 0 {
            return NONE;
        }
        let grid = self.cells != 0 && self.reactions == 0;
        match key {
            VK_HOME => 0,
            VK_END => n - 1,
            VK_TAB => self.tab(false),
            VK_NEXT | VK_PRIOR => {
                let page = self.scrollbar().page();
                let down = key == VK_NEXT;
                let origin = self
                    .slots
                    .get(i)
                    .map_or(self.offset.get() + PAD + if down { 0 } else { page }, |s| {
                        s.y
                    });
                let target = origin + if down { page } else { -page };
                let index = self
                    .slots
                    .partition_point(|s| s.y + s.h <= target)
                    .min(n - 1);
                if i == NONE {
                    index
                } else if down {
                    index.max((i + 1).min(n - 1))
                } else {
                    index.min(i.saturating_sub(1))
                }
            }
            VK_LEFT | VK_RIGHT if grid => self.tab(key == VK_LEFT),
            VK_RIGHT if self.reactions > 0 => {
                if i < self.reactions {
                    (i + 1) % self.reactions
                } else {
                    0
                }
            }
            VK_LEFT if self.reactions > 0 => {
                if i < self.reactions {
                    (i + self.reactions - 1) % self.reactions
                } else {
                    self.reactions - 1
                }
            }
            VK_DOWN if i < self.cells => {
                if i + self.columns < self.cells {
                    i + self.columns
                } else if self.cells == n {
                    0
                } else {
                    self.cells
                }
            }
            VK_DOWN => self.tab(false),
            VK_UP if i < self.columns => n - 1,
            VK_UP if i < self.cells => i - self.columns,
            VK_UP if self.cells != 0 && i == self.cells => {
                (self.cells - 1) / self.columns * self.columns
            }
            VK_UP => self.tab(true),
            _ => i,
        }
    }

    pub(super) fn focus(&self, index: usize) {
        if let Some(slot) = self.slots.get(index) {
            let top = slot.y - PAD;
            let bottom = slot.y + slot.h + PAD - self.g.h;
            self.offset.set(
                self.offset
                    .get()
                    .max(bottom)
                    .min(top)
                    .clamp(0, self.overflow),
            );
            self.hot.set(index);
            self.keyboard.set(true);
        }
    }
}
