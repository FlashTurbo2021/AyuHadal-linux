//! Header commands are derived from the same rectangles for drawing, hit
//! testing, keyboard access and tooltips. Optional actions yield to the title.
use crate::{
    composer_geometry::contains,
    gdi::{Geo, Pen, ICON},
    hotkey_data::Action,
    model::{Model, HEAD},
    sidebar_layout::HeaderButtons,
    view::Theme,
    App,
};
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, DT_CENTER};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Search,
    Profile,
    Menu,
}

impl Command {
    fn glyph(self) -> &'static str {
        match self {
            Self::Search => "\u{e721}",
            Self::Profile => "\u{e946}",
            Self::Menu => "\u{e712}",
        }
    }

    pub(crate) fn label(self, a: &App) -> String {
        match self {
            Self::Search => {
                let key = a.shortcut_label(Action::SearchMessages);
                if key.is_empty() {
                    "Поиск в переписке".into()
                } else {
                    format!("Поиск в переписке · {key}")
                }
            }
            Self::Profile => "Информация о чате".into(),
            Self::Menu => "Действия чата".into(),
        }
    }
}

impl HeaderButtons {
    pub(crate) fn with_commands(mut self, g: Geo, search: bool, info: bool) -> Self {
        // Keep the search target stationary when the first transfer begins.
        let remaining = self.content_end(true) - g.side;
        if search && remaining >= 200 {
            if info && remaining >= 320 {
                self.info = Some(self.transfer);
                self.transfer[0] -= 40;
            }
            self.search = Some(self.transfer);
            self.transfer[0] -= 40;
        }
        self
    }

    pub(crate) fn commands(self) -> impl Iterator<Item = (Command, [i32; 4])> {
        [
            (Command::Search, self.search),
            (Command::Profile, self.info),
            (Command::Menu, self.menu),
        ]
        .into_iter()
        .filter_map(|(cmd, r)| r.map(|rect| (cmd, rect)))
    }

    pub(crate) fn at(self, x: i32, y: i32) -> Option<(Command, [i32; 4])> {
        self.commands().find(|(_, r)| contains(*r, x, y))
    }

    pub(crate) unsafe fn paint(self, p: &Pen, a: &App, t: &Theme) {
        for (command, r @ [x, y, w, h]) in self.commands() {
            let hot = a.header_hot.get() == Some(r);
            if hot {
                p.pill(x, y + 1, w, h - 2, w / 2, t.hover, t.base);
            }
            p.text(
                x,
                y,
                w,
                h,
                command.glyph(),
                ICON,
                if hot { t.accent } else { t.secondary },
                DT_CENTER,
            );
        }
    }
}

impl App {
    pub(crate) fn header_command(&self, x: i32, y: i32) -> Option<(Command, [i32; 4])> {
        if !(10..46).contains(&y)
            || x < self.geo.get().side
            || self.panel.open()
            || self.contact_is_open()
            || self.locked.get()
            || self.busy.get()
        {
            return None;
        }
        let m = self.model.try_borrow().ok()?;
        self.header_buttons(&m).at(x, y)
    }

    pub(crate) unsafe fn header_invoke(&self, x: i32, y: i32) -> bool {
        let Some((command, _)) = self.header_command(x, y) else {
            return false;
        };
        self.header_pointer(-1, -1);
        match command {
            Command::Search => self.search_messages(false),
            Command::Profile => {
                let id = self.model.borrow().current_id();
                if let Some(id) = id {
                    self.open_chat_profile(id);
                }
            }
            Command::Menu => self.group_menu(),
        }
        true
    }

    pub(crate) fn header_hand(&self, m: &Model, x: i32, y: i32) -> bool {
        let g = self.geo.get();
        if !(g.side..g.w).contains(&x) || !(0..HEAD).contains(&y) {
            return false;
        }
        let buttons = self.header_buttons(m);
        let transfers = self.transfer_counts(m).is_some();
        buttons.at(x, y).is_some()
            || transfers && contains(buttons.transfer, x, y)
            || self.accessible_chat_profile()
                && m.current_id().is_some()
                && x < buttons.content_end(transfers)
    }

    pub(crate) unsafe fn header_pointer(&self, x: i32, y: i32) {
        let next = self.header_command(x, y).map(|(_, r)| r);
        let old = self.header_hot.replace(next);
        if next == old {
            return;
        }
        let g = self.geo.get();
        for [x, y, w, h] in [old, next].into_iter().flatten() {
            InvalidateRect(self.hwnd, &g.rect(x, y, w, h), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_commands_follow_the_visible_right_edge() {
        for width in [710, 820, 1100, 1440] {
            for side in [290, 350] {
                let mut g = Geo::from_pixels(width, 490, 96);
                g.side = side;
                for flags in 0..32 {
                    let [call, topic, menu, history, filter] =
                        [1, 2, 4, 8, 16].map(|b| flags & b != 0);
                    let b = HeaderButtons::new(g, call, topic, menu, history, filter)
                        .with_commands(g, !call, menu);
                    let available = b.content_end(true) - side;
                    if b.search.is_some() {
                        assert!(available >= 160);
                    }
                    if b.info.is_some() {
                        assert!(b.search.is_some() && available >= 240);
                    }
                    if width >= 1100 && !call {
                        assert!(b.search.is_some());
                    }
                    for (cmd, rect @ [x, y, w, h]) in b.commands() {
                        assert!(b.at(x + w / 2, y + h / 2) == Some((cmd, rect)));
                        assert!(b.at(x + w, y).is_none());
                        assert!(b.at(x, y + h).is_none());
                        assert!(
                            x >= b.content_end(false) + 8 && y > 0 && x + w <= g.w && y + h < HEAD
                        );
                    }
                }
            }
        }
    }
}
