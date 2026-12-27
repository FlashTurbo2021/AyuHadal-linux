//! Keyboard navigation uses the same measured rows as hit testing. Scroll
//! a destination into view before the accessibility tree is queried again.
use super::*;
use crate::hotkey_data::{self, Context, CTRL, SHIFT};

impl App {
    // Keep an explicit user binding (e.g. Lock) ahead of the local keys.
    fn settings_chord_available(&self, chord: u16) -> bool {
        let s = self.preferences.get();
        s.hotkeys
            .action(chord, Context::Canvas, s.ctrl_enter)
            .is_none_or(|action| hotkey_data::default_chord(action, s.ctrl_enter) == chord)
    }

    pub(super) fn settings_find_available(&self) -> bool {
        self.settings_chord_available(CTRL | VK_F)
    }

    pub(crate) unsafe fn settings_key(&self, key: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        if !self.panel.open() || self.busy.get() || self.locked.get() || alt {
            return false;
        }
        match key {
            VK_F if ctrl && !shift && self.settings_find_available() => self.settings_palette(),
            VK_TAB if ctrl && self.settings_chord_available(CTRL | VK_TAB | if shift { SHIFT } else { 0 }) => {
                self.panel_next(if shift { -1 } else { 1 });
                self.focus_visible_setting(false);
            }
            VK_HOME | VK_END if !shift && !ctrl => self.settings_endpoint(key == VK_END),
            _ => return false,
        }
        true
    }

    pub(super) unsafe fn settings_endpoint(&self, end: bool) {
        self.settings_scroll_to(if end { self.settings_scroll_max() as usize } else { 0 });
        self.focus_visible_setting(end);
    }

    fn visible_setting(&self, last: bool) -> Option<usize> {
        let page = self.settings_layout(false);
        let g = self.geo.get();
        let top = page.offset(self);
        let bottom = top + g.h - START - 10;
        let mut contained =
            page.rows().filter(|(r, b)| r.id != 0 && b[1] >= top && b[1] + b[3] <= bottom).map(|(r, _)| r.id);
        let id = if last { contained.last() } else { contained.next() };
        // A very tall row can occupy the entire viewport.
        id.or_else(|| page.visible(g, top).max_by_key(|(_, b)| b[3]).map(|(r, _)| r.id))
    }

    pub(super) unsafe fn focus_visible_setting(&self, last: bool) {
        let id = self.visible_setting(last).unwrap_or(777);
        accessibility::focus_setting(self, id);
    }

    pub(crate) unsafe fn settings_focus_next(&self, key: &str, vk: u16, shift: bool) -> Option<String> {
        if !self.panel.open() || self.busy.get() || self.locked.get() {
            return None;
        }
        let current = key.strip_prefix("setting:")?.parse::<usize>().ok()?;
        let g = self.geo.get();
        let tab = self.panel.tab.get();
        let compact = area(g).0 == 0;
        let section = if compact { layout::PICK_SECTION } else { tab };
        let key_for = |id: usize| format!("setting:{id}");

        if SECTION_ORDER.contains(&current) {
            let next = match vk {
                VK_UP => adjacent_section(current, -1),
                VK_DOWN => adjacent_section(current, 1),
                VK_TAB if shift => 777,
                VK_RIGHT | VK_TAB => {
                    if vk == VK_RIGHT && current != tab {
                        self.show_settings(current);
                    }
                    self.visible_setting(false).unwrap_or(777)
                }
                VK_LEFT => 9,
                _ => return None,
            };
            return Some(key_for(next));
        }
        if current == 777 {
            return match vk {
                VK_TAB if !shift && !compact => Some(key_for(tab)),
                VK_TAB if !shift => self.visible_setting(false).map(key_for),
                VK_DOWN => self.visible_setting(false).map(key_for),
                VK_LEFT => Some(key_for(if compact { layout::PICK_SECTION } else { 9 })),
                _ => None,
            };
        }
        if current == layout::PICK_SECTION && vk == VK_DOWN {
            return self.visible_setting(false).map(key_for);
        }
        let page = self.settings_layout(false);
        let rect = page.target(current)?;
        let backward = matches!(vk, VK_UP | VK_LEFT) || vk == VK_TAB && shift;
        let target = match vk {
            VK_UP | VK_DOWN => page
                .rows()
                .filter(|(r, b)| r.id != 0 && if backward { b[1] < rect[1] } else { b[1] > rect[1] })
                .min_by_key(|(_, b)| ((b[1] - rect[1]).abs(), (2 * b[0] + b[2] - 2 * rect[0] - rect[2]).abs())),
            VK_LEFT | VK_RIGHT => page
                .rows()
                .filter(|(r, b)| r.id != 0 && b[1] == rect[1] && if backward { b[0] < rect[0] } else { b[0] > rect[0] })
                .min_by_key(|(_, b)| (b[0] - rect[0]).abs()),
            VK_TAB => {
                let mut rows = page.rows().filter(|(r, _)| r.id != 0);
                let mut previous = None;
                loop {
                    let next = rows.next()?;
                    if next.0.id == current {
                        break if backward { previous } else { rows.next() };
                    }
                    previous = Some(next);
                }
            }
            _ => return None,
        };
        let Some((item, [_, top, _, h])) = target else {
            // Let Tab at the end wrap through the application controls.
            return match vk {
                VK_TAB if !shift => None,
                VK_TAB if compact => Some(key_for(777)),
                VK_UP if compact => Some(key_for(777)),
                VK_RIGHT | VK_DOWN => Some(key_for(current)),
                _ => Some(key_for(section)),
            };
        };
        let id = item.id;
        let height = (g.h - START - 10).max(1);
        let mut offset = page.offset(self).min(top).max(top + h.min(height) - height);
        if backward && offset > 0 {
            // Going up to the first action in a group should also reveal its
            // heading, including the destination of a chat-specific action.
            if let Some((_, [_, title, _, _])) = page
                .rows()
                .take_while(|(_, b)| b[1] < top)
                .last()
                .filter(|(r, b)| r.section && top + h - b[1] <= height)
            {
                offset = offset.min(title);
            }
        }
        drop(page);
        self.settings_scroll_to(offset.max(0) as usize);
        Some(key_for(id))
    }
}
