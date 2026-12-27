use super::*;

impl Menu<'_> {
    pub(super) unsafe fn redraw_focus(&self, hwnd: HWND, old: usize, offset: i32) {
        if self.offset.get() != offset {
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        let g = self.g;
        for i in [old, self.hot.get()] {
            if let Some(s) = self.slots.get(i) {
                if let Some(y) = self.hint_y.filter(|_| i < self.cells) {
                    InvalidateRect(
                        hwnd,
                        &g.rect(PAD, y - offset, g.w - 2 * PAD, self.hint_h),
                        0,
                    );
                }
                InvalidateRect(hwnd, &g.rect(s.x, s.y - offset, s.w, s.h), 0);
            }
        }
    }

    unsafe fn draw_cell(
        &self,
        p: &Pen,
        slot: &Slot,
        y: i32,
        active: bool,
        focused: bool,
        previews: bool,
    ) {
        let g = p.g;
        let dc = p.dc;
        let checked = slot.checked();
        let bg = if checked {
            tone::ACCENT
        } else if focused {
            tone::PICKED
        } else if active {
            tone::HOVER
        } else {
            BASE
        };
        let ink = if checked {
            tone::ON_ACCENT
        } else if active {
            tone::ACCENT
        } else {
            INK
        };
        let folder = matches!(slot.kind, Kind::Folder { .. });
        let side = (slot.w.min(slot.h) - 2).min(if folder { 38 } else { 32 });
        let center = slot.x + slot.w / 2;
        let middle = y + slot.h / 2;
        if active || checked {
            let b = g.rect(center - side / 2, middle - side / 2, side, side);
            let edge = if checked { INK } else { tone::ACCENT };
            let radius = if folder { 11 } else { side / 2 };
            outlined(
                dc,
                b,
                g.s(radius),
                bg,
                BASE,
                edge,
                if focused { g.s(1) } else { 0 },
            );
        }
        match slot.kind {
            Kind::Folder { icon, .. } => {
                crate::folder_icons::draw(p, icon, [slot.x, y, slot.w, slot.h], ink, bg, checked)
            }
            Kind::QuickStyle { glyph, .. } => {
                let (mark, font) = match *glyph {
                    "B" => ("\u{e8dd}", TINY_ICON),
                    "I" => ("\u{e8db}", TINY_ICON),
                    "U" => ("\u{e8dc}", TINY_ICON),
                    v => (v, BOLD),
                };
                p.text(slot.x, y, slot.w, slot.h, mark, font, ink, DT_CENTER);
                if *glyph == "S" {
                    p.fill(center - 6, middle, 12, 1, ink);
                }
            }
            Kind::Reaction(key) => {
                let size = 22.min(side - 4);
                let rect = [center - size / 2, middle - size / 2, size, size];
                if previews
                    && self
                        .app
                        .is_some_and(|app| app.popup_reaction_preview(p, key, rect, bg))
                {
                    slot.ready.set(true);
                    return;
                }
                if crate::social::custom_id(key).is_some() {
                    slot.ready.set(false);
                    let mark = if self.opened.elapsed().as_secs() < 30 {
                        "…"
                    } else {
                        "!"
                    };
                    p.text(
                        slot.x,
                        y,
                        slot.w,
                        slot.h,
                        mark,
                        BOLD,
                        tone::SECONDARY,
                        DT_CENTER,
                    );
                } else if !crate::rich_layout::draw_emoji_sized(
                    dc,
                    g.rect(slot.x, y, slot.w, slot.h),
                    slot.label,
                    g.dpi,
                    INK,
                    bg,
                    size,
                ) {
                    p.text(slot.x, y, slot.w, slot.h, slot.label, TITLE, INK, DT_CENTER);
                }
            }
            _ => {}
        }
    }

    unsafe fn draw_hint(&self, p: &Pen, y: i32, buffer: &mut Vec<u16>) {
        let g = p.g;
        let current = self.slots[..self.cells].get(self.hot.get());
        let styles = self.reactions != 0;
        let fallback = if styles {
            "Быстрое форматирование"
        } else {
            "Значок папки"
        };
        let label = current.map_or(fallback, |s| s.label);
        if let Some(slot) = current.filter(|_| styles) {
            self.draw_text(p, slot, y, tone::SECONDARY, false, buffer);
            return;
        }
        p.text(
            PAD + 3,
            y,
            g.w - 2 * PAD - 6,
            self.hint_h,
            label,
            SMALL,
            tone::SECONDARY,
            DT_CENTER,
        );
    }

    unsafe fn draw_row(
        &self,
        p: &Pen,
        s: &Slot,
        y: i32,
        active: bool,
        focused: bool,
        buffer: &mut Vec<u16>,
    ) {
        let (glyph, danger) = match s.kind {
            Kind::MessageAction { icon, danger } => (*icon, *danger),
            _ if s.checked() => ("\u{e73e}", false),
            // Settings and selection dialogs share the editor row type.
            Kind::EditorAction { .. } => match (s.id, s.text.title) {
                (20, "Отменить") => ("\u{e7a7}", false),
                (21, "Вырезать") => ("\u{e8c6}", false),
                (22, "Копировать") => ("\u{e8c8}", false),
                (23, "Удалить") => ("\u{e74d}", false),
                (24, "Вставить") => ("\u{e77f}", false),
                (26, "Выделить всё") => ("\u{e8f2}", false),
                _ => ("", false),
            },
            _ => ("", false),
        };
        let enabled = s.ready.get();
        let accent = if danger { tone::DANGER } else { tone::ACCENT };
        if active && (enabled || focused) {
            let bg = if !enabled {
                tone::FIELD
            } else if danger {
                tone::DANGER_CONTAINER
            } else if focused {
                tone::PICKED
            } else {
                tone::HOVER
            };
            p.pill(s.x, y, s.w, s.h, 8, bg, BASE);
            if focused {
                p.pill(
                    s.x + 2,
                    y + s.h / 2 - 7,
                    3,
                    14,
                    1,
                    if enabled { accent } else { tone::SOFT },
                    bg,
                );
            }
        }
        let ink = if !enabled {
            tone::SOFT
        } else if danger {
            tone::DANGER
        } else {
            INK
        };
        let icon = if danger || !enabled {
            ink
        } else if active || s.checked() {
            tone::ACCENT
        } else {
            tone::SECONDARY
        };
        let t = &s.text;
        let top = y + (s.h - s.text_h) / 2;
        let (row_y, row_h) = if t.stacked {
            (top, t.title_h)
        } else {
            (y, s.h)
        };
        p.text(11, row_y, 24, row_h, glyph, TINY_ICON, icon, DT_CENTER);
        self.draw_text(p, s, y, ink, active, buffer);
    }

    unsafe fn draw_text(
        &self,
        p: &Pen,
        s: &Slot,
        y: i32,
        ink: u32,
        active: bool,
        buffer: &mut Vec<u16>,
    ) {
        let g = p.g;
        let t = &s.text;
        let enabled = s.ready.get();
        let (left, h) = if matches!(s.kind, Kind::QuickStyle { .. }) {
            (16, self.hint_h)
        } else {
            (self.text_left, s.h)
        };
        let top = y + (h - s.text_h) / 2;

        // These are also the fonts used for measurement. Do not truncate a
        // wrapped label at Pen::text's bounded single-line buffer.
        let mut draw = |text: &str, font: usize, color: u32, mut rect: RECT, flags: u32| {
            if text.is_empty() || RectVisible(p.dc, &rect) == 0 {
                return;
            }
            buffer.clear();
            buffer.extend(text.encode_utf16());
            SelectObject(p.dc, self.fonts.0[font]);
            SetTextColor(
                p.dc,
                if !enabled && crate::visual_system::high_contrast() {
                    GetSysColor(COLOR_GRAYTEXT)
                } else {
                    rgb(color)
                },
            );
            DrawTextW(
                p.dc,
                buffer.as_ptr(),
                buffer.len() as i32,
                &mut rect,
                DT_NOPREFIX | DT_END_ELLIPSIS | flags,
            );
        };
        let wrap = DT_WORDBREAK | DT_EDITCONTROL;
        draw(
            t.title,
            SUB,
            ink,
            g.rect(left, top, t.title_w, t.title_h),
            wrap,
        );
        if t.extra.is_empty() {
            return;
        }
        let extra_y = if t.stacked {
            top + t.title_h + 1
        } else {
            y + (h - t.extra_h) / 2
        };
        let right = g.w - RIGHT_PAD;
        if t.shortcut {
            let flags = DT_SINGLELINE | DT_VCENTER | DT_RIGHT;
            let color = if active && enabled {
                tone::SECONDARY
            } else {
                tone::SOFT
            };
            let h = if t.split == 0 {
                t.extra_h
            } else {
                t.extra_h / 2
            };
            let (first, last) = t.extra.split_at(t.split);
            if !first.is_empty() {
                draw(
                    first,
                    SMALL,
                    color,
                    g.rect(right - t.extra_w, extra_y, t.extra_w, h),
                    flags,
                );
            }
            draw(
                last,
                SMALL,
                color,
                g.rect(right - t.extra_w, extra_y + t.extra_h - h, t.extra_w, h),
                flags,
            );
        } else {
            draw(
                t.extra,
                SMALL,
                tone::SOFT,
                g.rect(left, extra_y, t.extra_w, t.extra_h),
                wrap,
            );
        }
    }

    pub(super) unsafe fn draw(&self, dc: HDC, area: RECT) {
        let g = self.g;
        let offset = self.offset.get();
        paint_buffered(dc, area, |dc| {
            let p = Pen {
                dc,
                g,
                fonts: &self.fonts,
                underlay: None,
            };
            p.fill(0, 0, g.w, g.h, EDGE);
            p.pill(1, 1, g.w - 2, g.h - 2, RADIUS - 1, BASE, EDGE);
            let saved = SaveDC(dc);
            IntersectClipRect(dc, 0, g.s(PAD), g.s(g.w), g.s(g.h - PAD));
            let mut buffer = Vec::new();
            let previews = self.reactions != 0 && self.scope_valid();
            let first = self.slots.partition_point(|s| s.y + s.h <= offset + PAD);
            for (i, s) in self.slots.iter().enumerate().skip(first) {
                let y = s.y - offset;
                if y - SEPARATOR >= g.h - PAD {
                    break;
                }
                if s.line && g.s(y) > area.top && g.s(y - SEPARATOR) < area.bottom {
                    p.fill(14, y - 4, g.w - 28, 1, tone::LINE);
                }
                if !dirty_intersects(dc, area, g.rect(s.x, y, s.w, s.h)) {
                    continue;
                }
                let active = self.hot.get() == i;
                let focused = active && self.keyboard.get();
                if i < self.cells {
                    self.draw_cell(&p, s, y, active, focused, previews);
                } else {
                    self.draw_row(&p, s, y, active, focused, &mut buffer);
                }
            }
            if let Some(y) = self.hint_y {
                self.draw_hint(&p, y - offset, &mut buffer);
            }
            if self.overflow > 0 {
                let (y, h) = self.scrollbar().thumb(MIN_THUMB);
                p.pill(g.w - 5, y, 3, h, 1, tone::SOFT, BASE);
            }
            RestoreDC(dc, saved);
        });
    }
}
