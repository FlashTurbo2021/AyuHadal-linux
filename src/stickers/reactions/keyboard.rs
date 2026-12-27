use super::*;

// A section can end in a partial row. Keep the requested column where
// possible and never land on the empty part of that row or on a heading.
fn neighbour(
    sections: &[SectionInfo],
    focus: Option<(Section, usize)>,
    key: u16,
    back: bool,
    view: i32,
) -> Option<(Section, usize)> {
    let last = sections.len().checked_sub(1)?;
    let start = || (sections[0].kind, 0);
    let end = || (sections[last].kind, sections[last].band.count - 1);
    if key == VK_HOME {
        return Some(start());
    }
    if key == VK_END {
        return Some(end());
    }
    let at = focus.and_then(|(kind, index)| {
        let n = sections.iter().position(|row| row.kind == kind && index < row.band.count)?;
        Some((n, index))
    });
    let Some((mut section, mut i)) = at else {
        return Some(if key == VK_TAB && back || matches!(key, VK_UP | VK_LEFT) { end() } else { start() });
    };
    if key == VK_TAB {
        let n = if back { section + last } else { section + 1 };
        return Some((sections[n % sections.len()].kind, 0));
    }
    let grid = sections[section].band.grid;
    if key == VK_LEFT {
        if i > 0 {
            i -= 1;
        } else if section > 0 {
            section -= 1;
            i = sections[section].band.count - 1;
        }
    } else if key == VK_RIGHT {
        if i + 1 < sections[section].band.count {
            i += 1;
        } else if section < last {
            section += 1;
            i = 0;
        }
    } else {
        let rows = if matches!(key, VK_PRIOR | VK_NEXT) { (view / grid.cell_h).max(1) } else { 1 };
        let column = i % grid.columns;
        for _ in 0..rows {
            let band = sections[section].band;
            let col = band.grid.columns;
            let first = i / col * col;
            if matches!(key, VK_UP | VK_PRIOR) {
                if first >= col {
                    i = first - col + column.min(col - 1);
                } else if section > 0 {
                    section -= 1;
                    let prev = sections[section].band;
                    i = ((prev.count - 1) / prev.grid.columns * prev.grid.columns + column).min(prev.count - 1);
                } else {
                    break;
                }
            } else if first + col < band.count {
                i = (first + col + column).min(band.count - 1);
            } else if section < last {
                section += 1;
                i = column.min(sections[section].band.count - 1);
            } else {
                break;
            }
        }
    }
    Some((sections[section].kind, i))
}

impl App {
    pub(in crate::stickers) unsafe fn reaction_search_changed(&self, query: String) {
        KillTimer(self.hwnd, PICKER_SEARCH_TIMER);
        let mut s = self.stickers.borrow_mut();
        if s.query == query {
            return;
        }
        let Some(r) = s.reaction.as_ref() else { return };
        let (custom, pending, failed) = (r.custom, r.requested.is_some(), r.failed);
        s.begin();
        s.query = query;
        s.source = if s.query.is_empty() { Source::Recent } else { Source::Search };
        s.refresh_pending = false;
        s.restore_scroll = None;
        s.filter_reactions();
        s.waiting = pending || custom;
        if failed {
            s.message = "Не удалось получить список".into();
        }
        drop(s);
        if custom && !pending {
            SetTimer(self.hwnd, PICKER_SEARCH_TIMER, 350, None);
        }
        self.picker_refresh();
    }

    pub(in crate::stickers) unsafe fn reaction_source(&self, source: Source) {
        let custom = {
            let s = self.stickers.borrow();
            let Some(r) = s.reaction.as_ref() else { return };
            if !r.valid(self, s.premium)
                || !(source == Source::Recent
                    || r.custom && matches!(source,Source::Pack(id) if s.packs.iter().any(|p| p.id == id)))
            {
                return;
            }
            r.custom
        };
        self.picker_clear_field();
        let mut s = self.stickers.borrow_mut();
        s.begin();
        s.source = source;
        s.query.clear();
        s.filter_reactions();
        s.restore_scroll = None;
        s.waiting = s.reaction.as_ref().is_some_and(|r| r.requested.is_some());
        let load = custom && (source != Source::Recent || s.packs.is_empty());
        drop(s);
        if load {
            self.picker_load(source);
        }
        self.picker_refresh();
    }

    pub(in crate::stickers) unsafe fn reaction_jump(&self, kind: Section) {
        if self.stickers.borrow().source != Source::Recent {
            self.reaction_source(Source::Recent);
        }
        let mut s = self.stickers.borrow_mut();
        let p = s.panel(self.geo.get());
        let (sections, total) = s.sections(p);
        if let Some(row) = sections.iter().find(|row| row.kind == kind) {
            s.scroll = (row.band.top + layout::TITLE).clamp(0, layout::scroll_limit(total, p.view()));
            s.wheel_remainder = 0;
            s.hover = None;
            if let Some(r) = s.reaction.as_mut() {
                r.focus = None;
            }
        }
        drop(s);
        self.picker_redraw(p);
    }

    pub(crate) unsafe fn reaction_picker_key(&self, key: u16, ctrl: bool, shift: bool, alt: bool, focus: HWND) -> bool {
        if !self.reaction_picker_open() {
            return false;
        }
        if !self.picker_allowed() {
            self.picker_close();
            return true;
        }
        let input = self.picker_input();
        if key == VK_ESCAPE {
            if self.stickers.borrow().source != Source::Recent {
                self.reaction_source(Source::Recent);
            } else {
                self.picker_close();
            }
            return true;
        }
        if ctrl && !alt && key == VK_F && !input.is_null() {
            SetFocus(input);
            SendMessageW(input, EM_SETSEL, 0, -1);
            return true;
        }
        if ctrl || alt || (focus != input && focus != self.hwnd) {
            return false;
        }
        let mut s = self.stickers.borrow_mut();
        let selected = s.reaction.as_ref().and_then(|r| r.focus);
        // Keep native caret movement, selection and IME behavior in the EDIT.
        if (shift && key != VK_TAB)
            || (selected.is_none() && !s.query.is_empty() && matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END))
        {
            return false;
        }
        let activate = key == VK_RETURN || key == VK_SPACE && selected.is_some();
        if !activate
            && !matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_TAB)
        {
            return false;
        }
        let p = s.panel(self.geo.get());
        let (sections, total) = s.sections(p);
        let target = if activate {
            selected.or_else(|| sections.first().map(|section| (section.kind, 0)))
        } else {
            neighbour(&sections, selected, key, shift, p.view())
        };
        let Some((kind, i)) = target else {
            let retry = activate && s.empty_action() == Some(paint::EmptyAction::Retry);
            drop(s);
            if retry {
                self.picker_retry();
            }
            return true;
        };
        let Some(row) = sections.iter().find(|row| row.kind == kind && i < row.band.count) else { return true };
        let [_, y, _, h] = row.band.cell(i);
        if y < s.scroll || key == VK_TAB {
            s.scroll = y;
        }
        if y + h > s.scroll + p.view() {
            s.scroll = y + h - p.view();
        }
        s.scroll = s.scroll.clamp(0, layout::scroll_limit(total, p.view()));
        s.wheel_remainder = 0;
        s.hover = None;
        if let Some(r) = s.reaction.as_mut() {
            r.focus = target;
        }
        let [x, y, w, h] = p.item_rect(row.band, i, s.scroll);
        drop(s);
        self.settings_tip_hide();
        self.picker_redraw(p);
        if activate {
            self.picker_click(x + w / 2, y + h / 2);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrows_cross_partial_rows_and_tab_cycles_sections() {
        let grid = Grid { columns: 8, width: 300, cell_h: 36 };
        let sections = [
            SectionInfo { kind: Section::Recent, band: Band { top: -26, count: 10, grid } },
            SectionInfo { kind: Section::Category(2), band: Band { top: 78, count: 18, grid } },
        ];
        let step = |at, key, shift| neighbour(&sections, Some(at), key, shift, 108).unwrap();
        assert_eq!(step((Section::Recent, 7), VK_DOWN, false), (Section::Recent, 9));
        assert_eq!(step((Section::Recent, 9), VK_RIGHT, false), (Section::Category(2), 0));
        assert_eq!(step((Section::Category(2), 6), VK_UP, false), (Section::Recent, 9));
        assert_eq!(step((Section::Recent, 1), VK_TAB, true), (Section::Category(2), 0));
        assert_eq!(step((Section::Category(2), 2), VK_TAB, false), (Section::Recent, 0));
        assert_eq!(step((Section::Category(2), 0), VK_END, false), (Section::Category(2), 17));
    }
}
