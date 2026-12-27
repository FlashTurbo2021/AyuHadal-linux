//! The appearance page reflects the applied choice. The modal picker keeps
//! all preview edits local until Apply.
use super::*;
use crate::{
    appearance::{GALLERY, INTENSITY, MOVEMENT, SPEED},
    view::theme,
};
mod picker;

pub(super) fn is_control(id: usize) -> bool {
    matches!(id, INTENSITY | SPEED | MOVEMENT)
}

pub(super) fn rows(out: &mut Vec<Item>, s: Settings) {
    let status = appearance::wallpaper_status(s);
    let detail = if s.wallpaper == 0 {
        status.to_owned()
    } else {
        format!("{} · {status}", appearance::wallpaper_name(s.wallpaper))
    };
    out.push(row(GALLERY, "", "Обои для чатов", &detail));
    for (id, icon, label) in [(INTENSITY, "\u{e706}", "Интенсивность"), (SPEED, "\u{e916}", "Скорость")]
    {
        out.push(row(id, icon, label, &appearance::label(id, appearance::value(s, id))));
    }
    let mut movement = row(
        MOVEMENT,
        "\u{e768}",
        "Движение",
        if s.wallpaper == 0 {
            "Выберите рисунок"
        } else {
            "Переключить между статичными и живыми обоями"
        },
    );
    // On a plain background this opens the gallery. Never present an
    // apparently disabled switch that would take the user to another page.
    movement.checked = (s.wallpaper != 0).then_some(s.wallpaper_animated);
    out.push(movement);
}

impl App {
    /// The user changed only local wallpaper settings. The editor, downloads,
    /// text shaping, taskbar and other native windows need no refresh.
    pub(super) unsafe fn apply_wallpaper(&self, s: Settings) {
        let old = self.preferences.replace(s);
        self.model.borrow_mut().wallpaper = s.wallpaper;
        self.sync_motion();
        if self.panel.tab.get() != LOOK {
            self.redraw();
            return;
        }
        let g = self.geo.get();
        let (_, left, w) = area(g);
        let height = self.panel.layout.borrow().height;
        let page = self.settings_layout(true);
        let offset = page.offset(self);
        if height != page.height || offset as usize != self.panel.offset.get() {
            self.panel.offset.set(offset as usize);
            InvalidateRect(self.hwnd, &g.rect(left, START, w + 16, g.h - START), 0);
            return;
        }
        for (r, [x, y, w, h]) in page.visible(g, offset) {
            let dirty = match r.id {
                INTENSITY => old.wallpaper_intensity != s.wallpaper_intensity,
                SPEED => old.wallpaper_speed != s.wallpaper_speed,
                MOVEMENT => {
                    old.wallpaper_animated != s.wallpaper_animated || (old.wallpaper == 0) != (s.wallpaper == 0)
                }
                GALLERY => {
                    old.wallpaper != s.wallpaper
                        || old.wallpaper_intensity != s.wallpaper_intensity
                        || old.wallpaper_animated != s.wallpaper_animated
                        || old.wallpaper_light != s.wallpaper_light
                }
                _ => false,
            };
            if dirty {
                InvalidateRect(self.hwnd, &g.rect(x, y, w, h), 0);
            }
        }
    }

    /// Move vertically in the actual measured grid. Bring an off-screen row
    /// into view before the accessibility provider rebuilds its visible nodes.
    pub(crate) unsafe fn settings_focus_next(&self, key: &str, vk: u16, shift: bool) -> Option<String> {
        if self.panel.tab.get() != LOOK {
            return None;
        }
        let current = key.strip_prefix("setting:")?.parse::<usize>().ok()?;
        let page = self.settings_layout(false);
        let rect = page.target(current)?;
        let backward = matches!(vk, VK_UP | VK_LEFT) || vk == VK_TAB && shift;
        let target = if matches!(vk, VK_UP | VK_DOWN) {
            page.rows()
                .filter(|(r, b)| r.id != 0 && if backward { b[1] < rect[1] } else { b[1] > rect[1] })
                .min_by_key(|(_, b)| ((b[1] - rect[1]).abs(), (2 * b[0] + b[2] - 2 * rect[0] - rect[2]).abs()))
        } else {
            let mut rows = page.rows().filter(|(r, _)| r.id != 0);
            let mut previous = None;
            loop {
                let next = rows.next()?;
                if next.0.id == current {
                    break if backward { previous } else { rows.next() };
                }
                previous = Some(next);
            }
        }?;
        let id = target.0.id;
        let [_, top, _, h] = target.1;
        let g = self.geo.get();
        let height = (g.h - START - 10).max(1);
        let offset = page.offset(self).min(top).max(top + h.min(height) - height);
        drop(page);
        self.settings_scroll_to(offset.max(0) as usize);
        Some(format!("setting:{id}"))
    }
}

pub(super) unsafe fn draw_summary(p: &Pen, [x, y, w, h]: [i32; 4], r: &Item, s: Settings, hot: bool) {
    let t = theme();
    // Keep the thumbnail's backing colour stable. Only the action changes
    // on hover, so moving across this row reuses the cached scene.
    let bg = t.base;
    p.pill(x, y, w, h, 18, bg, t.wall);
    let image_w = if w < 466 { 72 } else { (w / 5).clamp(112, 162) };
    let thumbnail = if appearance::wall_visible(s.wallpaper, s) { s.wallpaper } else { 0 };
    appearance::preview(p, [x + 9, y + 9, image_w, h - 18], thumbnail, bg, s.wallpaper_intensity);
    let tx = x + image_w + 24;
    let button = if w < 588 { 32 } else { 128 };
    let text_w = (x + w - button - 14 - tx).max(0);
    p.text(tx, y + h / 2 - 26, text_w, 26, &r.label, NAME, t.ink, DT_LEFT);
    p.text(tx, y + h / 2 + 1, text_w, 25, &r.detail, SUB, t.secondary, DT_LEFT);
    if button > 32 {
        let bx = x + w - button - 8;
        let ink = if hot { t.on_accent } else { t.accent };
        p.pill(bx, y + h / 2 - 17, button, 34, 17, if hot { t.accent } else { t.picked }, bg);
        p.text(bx + 8, y + h / 2 - 17, 24, 34, "\u{eb9f}", TINY_ICON, ink, DT_CENTER);
        p.text(bx + 33, y + h / 2 - 17, button - 42, 34, "Выбрать", BOLD, ink, DT_CENTER);
    } else {
        p.text(x + w - 36, y, 28, h, "\u{e76c}", TINY_ICON, if hot { t.accent } else { t.secondary }, DT_CENTER);
    }
}

pub(super) fn controls(w: i32) -> Option<[[i32; 4]; 3]> {
    if w < 628 {
        return None;
    }
    let first = (w - 16) * 40 / 100;
    let second = (w - 16) * 31 / 100;
    Some([[0, 0, first, 44], [first + 8, 0, second, 44], [first + second + 16, 0, w - first - second - 16, 44]])
}

pub(super) unsafe fn draw_control(p: &Pen, [x, y, w, h]: [i32; 4], r: &Item, hot: bool) {
    let t = theme();
    let bg = if hot { t.hover } else { t.base };
    p.pill(x, y, w, h, 16, bg, t.wall);
    if let Some(on) = r.checked {
        p.text(x + 12, y, w - 74, h, &r.label, SUB, t.ink, DT_LEFT);
        layout::switch(p, x + w - 55, y + (h - 24) / 2, on, bg);
    } else if r.id == MOVEMENT {
        p.text(x + 12, y, w - 48, h, &r.label, SUB, t.ink, DT_LEFT);
        p.text(x + w - 32, y, 22, h, "\u{e76c}", TINY_ICON, t.secondary, DT_CENTER);
    } else {
        let detail = p.label_width(&r.detail, BOLD, h) + 4;
        p.text(x + 12, y, w - detail - 44, h, &r.label, SUB, t.ink, DT_LEFT);
        p.text(x + w - detail - 28, y, detail, h, &r.detail, BOLD, t.accent, DT_RIGHT);
        p.text(x + w - 24, y, 16, h, "\u{e70d}", TINY_ICON, t.secondary, DT_CENTER);
    }
}
