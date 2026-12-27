//! Shared contact geometry. Only visible directory rows are materialized.
//! Hover reads the last painted rectangles, without allocating rows on motion.
use super::*;
use crate::composer_geometry::contains;

pub(super) fn nav_rect([x, y, w, _]: [i32; 4], back: bool) -> [i32; 4] {
    [if back { x + 12 } else { x + w - 52 }, y + 8, 40, 40]
}
pub(super) unsafe fn nav_button(p: &Pen, s: &State, rect: [i32; 4], back: bool) {
    let t = view::theme();
    let [l, top, w, h] = rect;
    let hovered = s.button(rect);
    if hovered {
        p.pill(l, top, w, h, h / 2, t.hover, t.base);
    }
    p.text(
        l,
        top,
        w,
        h,
        if back { "\u{e72b}" } else { "\u{e711}" },
        ICON,
        if hovered { t.ink } else { t.secondary },
        DT_CENTER,
    );
}

impl State {
    pub(super) fn reset_buttons(&self) {
        self.buttons.borrow_mut().clear();
        self.hover.set(None);
    }
    pub(super) fn button(&self, rect: [i32; 4]) -> bool {
        self.buttons.borrow_mut().push(rect);
        self.hover.get() == Some(rect)
    }
    fn button_at(&self, x: i32, y: i32) -> Option<[i32; 4]> {
        self.buttons
            .borrow()
            .iter()
            .copied()
            .find(|r| contains(*r, x, y))
    }
    pub(super) fn members_failed(&mut self, reason: MemberFailure) {
        self.pending = false;
        self.member_failure = Some(reason);
        self.note = reason.label().into();
        if !reason.retry() {
            self.generation = self.generation.wrapping_add(1);
            self.results.clear();
            self.next = 0;
            self.scroll = 0;
        }
        self.reset_buttons();
    }

    pub(super) fn apply_member_access(&mut self, id: i64, info: &Value) {
        if number(&self.chat["type"]["supergroup_id"]) == id {
            self.group = info.clone();
            if info["can_get_star_revenue_statistics"] != true && is_channel_profile(self) {
                self.context["channel_stars"] = Value::Null;
            }
            if matches!(self.page, Some(Page::Members(_))) && info["can_get_members"] != true {
                self.members_failed(MemberFailure::Denied);
            }
        }
        for snapshot in &mut self.back {
            if number(&snapshot.chat["type"]["supergroup_id"]) != id {
                continue;
            }
            snapshot.group = info.clone();
            if info["can_get_star_revenue_statistics"] != true {
                snapshot.context["channel_stars"] = Value::Null;
            }
            if matches!(snapshot.page, Page::Members(_)) && info["can_get_members"] != true {
                snapshot.member_failure = Some(MemberFailure::Denied);
                snapshot.note = MemberFailure::Denied.label().into();
                snapshot.results.clear();
                snapshot.next = 0;
                snapshot.scroll = 0;
            }
        }
    }
}

pub(super) struct ContactWindow {
    pub rows: Vec<Row>,
    pub total: usize,
    pub first: usize,
    pub visible: usize,
    rect: [i32; 4],
}
impl ContactWindow {
    pub fn rect(&self, index: usize) -> [i32; 4] {
        let [x, y, w, _] = self.rect;
        [x, y + index as i32 * profile_row(), w, profile_row()]
    }
    pub fn action(self, x: i32, y: i32) -> Option<Action> {
        if !contains(self.rect, x, y) {
            return None;
        }
        let index = ((y - self.rect[1]) / profile_row()) as usize;
        self.rows.into_iter().nth(index).map(|r| r.action)
    }
}

pub(super) unsafe fn draw_contact_scroll(
    p: &Pen,
    x: i32,
    y: i32,
    row: i32,
    total: usize,
    visible: usize,
    scroll: usize,
) {
    if total <= visible {
        return;
    }
    let t = view::theme();
    let track = visible as i32 * row;
    let thumb = (track * visible as i32 / total as i32).max(16);
    let offset = ((track - thumb) as i64 * scroll.min(total - visible) as i64
        / (total - visible) as i64) as i32;
    p.pill(x, y + offset, 3, thumb, 2, t.secondary, t.base);
}

impl App {
    pub(super) fn contact_window(&self, m: &Model, s: &State, g: Geo) -> ContactWindow {
        let page = s.page.expect("open contact page");
        let (x, y, w, visible) = if page == Page::Contacts {
            let width = (g.w - g.side - 36).min(570);
            (
                g.side + (g.w - g.side - width) / 2,
                56,
                width,
                ((g.h - 68) / profile_row()).max(1) as usize,
            )
        } else {
            let [l, t, w, h] = profile_panel(g, s);
            if matches!(page, Page::Members(_) | Page::Admins(_)) {
                let top = member_list_top(s);
                (
                    l + 16,
                    t + top,
                    w - 32,
                    ((h - top - 12) / profile_row()).max(1) as usize,
                )
            } else {
                (
                    l + 16,
                    t + profile_list_top(page_is_profile(page)),
                    w - 32,
                    profile_visible(h, page_is_profile(page)),
                )
            }
        };
        let rect = [x, y, w, visible as i32 * profile_row()];
        let viewport = |total: usize| s.scroll.min(total.saturating_sub(visible));
        let (total, first, rows) = match page {
            Page::Contacts => {
                let query = s.context["query"].as_str().unwrap_or_default();
                let header = 1 + usize::from(!query.is_empty());
                let total = s.ids.len() + header;
                let first = viewport(total);
                let rows = (first..total.min(first + visible))
                    .map(|i| {
                        if i == 0 {
                            return row(
                                "Найти пользователя",
                                "Имя, @username или телефон",
                                Action::ContactSearch,
                            );
                        }
                        if i < header {
                            return row("Все контакты", "Сбросить поиск", Action::AllContacts);
                        }
                        let id = s.ids[i - header];
                        let status = if id != m.me && m.connected {
                            s.status.get(&id).and_then(|v| status_label(v, now()))
                        } else {
                            None
                        };
                        row(
                            user_label(m, id),
                            status.unwrap_or_default(),
                            Action::User(id),
                        )
                    })
                    .collect();
                (total, first, rows)
            }
            Page::Members(_) | Page::Admins(_) => {
                let mut tail = None;
                if s.pending {
                    tail = Some(row("Загрузка…", "", Action::None))
                } else if s.member_failure.is_some_and(MemberFailure::retry) {
                    tail = Some(row(
                        "Повторить",
                        "Обновить список участников",
                        Action::RetryMembers,
                    ))
                } else if s.next != 0 && s.member_failure.is_none() {
                    tail = Some(row("Показать ещё", "Следующие участники", Action::More))
                }
                let total = s.results.len() + usize::from(tail.is_some());
                let first = viewport(total);
                let rows = s
                    .results
                    .iter()
                    .skip(first)
                    .cloned()
                    .chain(tail)
                    .take(visible)
                    .collect();
                (total, first, rows)
            }
            _ => {
                let rows = self.contact_rows(m, s);
                let total = rows.len();
                let first = viewport(total);
                (total, first, rows.into_iter().skip(first).take(visible).collect())
            }
        };
        ContactWindow {
            rows,
            total,
            first,
            visible,
            rect,
        }
    }

    pub(crate) fn contact_hit(&self, x: i32, y: i32) -> bool {
        let s = self.contact_ui.borrow();
        s.page.is_some() && s.button_at(x, y).is_some()
    }

    pub(crate) unsafe fn contact_pointer(&self, x: i32, y: i32) -> bool {
        let s = self.contact_ui.borrow();
        if s.page.is_none() {
            return false;
        }
        let g = self.geo.get();
        let new = s.button_at(x, y);
        let old = s.hover.replace(new);
        if old != new {
            for [l, t, w, h] in [old, new].into_iter().flatten() {
                InvalidateRect(self.hwnd, &g.rect(l, t, w, h), 0);
            }
        }
        self.contact_overlay() || x >= g.side
    }

    /// Tab follows the painted reading order. Arrows in a two-line tile grid
    /// retain the column, and crossing a list edge scrolls to the next item.
    pub(crate) fn contact_focus_next(&self, key: &str, vk: u16, shift: bool) -> Option<String> {
        let mut s = self.contact_ui.borrow_mut();
        let prefix = format!("contact:{}:", s.generation);
        let local = key.strip_prefix(&prefix)?;
        let back = matches!(vk, VK_UP | VK_PRIOR) || vk == VK_TAB && shift;
        let page = matches!(vk, VK_PRIOR | VK_NEXT);
        let g = self.geo.get();
        if let Some(Page::Messages(_, filter)) = s.page {
            let layout = MediaLayout::new(g, media_grid(filter));
            if let Some(tab) = local.strip_prefix("media-tab:") {
                if !matches!(vk, VK_UP | VK_DOWN) || layout.top != 128 {
                    return None;
                }
                let i: usize = tab.parse().ok()?;
                let target = match (i, back) {
                    (0 | 1, false) => 3,
                    (2, false) => 4,
                    (3, true) => 0,
                    (4, true) => 2,
                    _ => return None,
                };
                return Some(format!("{prefix}media-tab:{target}"));
            }
            let i: usize = local.strip_prefix("media:")?.parse().ok()?;
            if s.pending || i >= s.results.len() {
                return None;
            }
            let delta = match vk {
                VK_TAB | VK_LEFT | VK_RIGHT => 1,
                VK_UP | VK_DOWN => layout.cols,
                VK_PRIOR | VK_NEXT => layout.cols * layout.visible,
                _ => return None,
            };
            let j = if back || vk == VK_LEFT {
                if page {
                    i.saturating_sub(delta)
                } else {
                    i.checked_sub(delta)?
                }
            } else {
                let next = i + delta;
                if !page && next >= s.results.len() {
                    return None;
                }
                next.min(s.results.len() - 1)
            };
            let row = j / layout.cols;
            let max = s
                .results
                .len()
                .div_ceil(layout.cols)
                .saturating_sub(layout.visible);
            s.scroll = s
                .scroll
                .min(max)
                .clamp((row + 1).saturating_sub(layout.visible), row);
            return Some(format!("{prefix}media:{j}"));
        }
        let section = if is_channel_profile(&s) { "channel:" } else { "card:" };
        if let Some(key) = local.strip_prefix(section) {
            let m = self.model.borrow();
            let fonts = self.fonts.borrow();
            let panel = self.contact_card(g, &m, &s, &fonts)?;
            let i = panel.items.iter().position(|v| v.key == key)?;
            let id = |name: &str| format!("{prefix}{section}{name}");
            if i < panel.tiles {
                if matches!(vk, VK_UP | VK_DOWN) {
                    let j = if back {
                        i.checked_sub(panel.columns)?
                    } else {
                        (i + panel.columns).min(panel.tiles)
                    };
                    return panel.items[j..]
                        .iter()
                        .find(|v| !matches!(v.row.action, Action::None))
                        .map(|v| id(v.key));
                }
                return None;
            }
            if matches!(vk, VK_LEFT | VK_RIGHT) {
                return None;
            }
            let actionable = |v: &ProfileItem| !matches!(v.row.action, Action::None);
            if !page {
                if back && panel.items[panel.tiles..i].iter().any(actionable) {
                    return None;
                }
                if !back && panel.items[i + 1..].iter().any(actionable) {
                    return None;
                }
            }
            let step = if page { panel.visible } else { 1 };
            let max = panel.total.saturating_sub(panel.visible);
            let mut first = panel.scroll;
            loop {
                let next = if back {
                    first.saturating_sub(step)
                } else {
                    (first + step).min(max)
                };
                if next == first {
                    break;
                }
                s.scroll = next;
                let layout = self.contact_card(g, &m, &s, &fonts)?;
                let list = &layout.items[layout.tiles..];
                let candidate = if back {
                    list.iter().find(|r| actionable(r))
                } else {
                    list.iter().rev().find(|r| actionable(r))
                };
                if let Some(v) = candidate.filter(|v| v.key != key) {
                    return Some(id(v.key));
                }
                first = next;
            }
            s.scroll = panel.scroll;
            return None;
        }
        let index: usize = local.strip_prefix("row:")?.parse().ok()?;
        if matches!(vk, VK_LEFT | VK_RIGHT) {
            return None;
        }
        let m = self.model.borrow();
        let layout = self.contact_window(&m, &s, g);
        let first = layout.first;
        let end = first + layout.rows.len();
        if !(first..end).contains(&index) {
            return None;
        }
        if !page {
            let i = index - first;
            let nearby = if back {
                &layout.rows[..i]
            } else {
                &layout.rows[i + 1..]
            };
            if nearby.iter().any(|r| !matches!(r.action, Action::None)) {
                return None;
            }
        }
        let step = if page { layout.visible } else { 1 };
        let max = layout.total.saturating_sub(layout.visible);
        let mut current = first;
        loop {
            let next = if back {
                current.saturating_sub(step)
            } else {
                (current + step).min(max)
            };
            if next == current {
                break;
            }
            s.scroll = next;
            let moved = self.contact_window(&m, &s, g);
            let valid = |r: &Row| !matches!(r.action, Action::None);
            let target = if back {
                moved.rows.iter().position(valid)
            } else {
                moved.rows.iter().rposition(valid)
            };
            if let Some(j) = target.map(|i| i + moved.first).filter(|j| *j != index) {
                return Some(format!("{prefix}row:{j}"));
            }
            current = next;
        }
        s.scroll = first;
        None
    }

    pub(super) unsafe fn draw_contact_list(&self, p: &Pen, m: &Model, s: &State) {
        let t = view::theme();
        let list = self.contact_window(m, s, p.g);
        let [left, top, width, _] = list.rect;
        let persons = matches!(
            s.page,
            Some(Page::Contacts | Page::Members(_) | Page::Admins(_))
        );
        let height = list.rows.len() as i32 * profile_row();
        if height > 0 {
            p.pill(left, top, width, height, 18, t.field, t.base);
        }
        for (i, r) in list.rows.iter().enumerate() {
            let rect = list.rect(i);
            let [x, y, w, h] = rect;
            let active = !matches!(r.action, Action::None) && !s.pending;
            let hot = active && s.button(rect);
            if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
                continue;
            }
            if hot {
                p.pill(x + 2, y + 2, w - 4, h - 4, 16, t.hover, t.field);
            }
            let destructive = matches!(
                r.action,
                Action::Remove(_) | Action::ExceptionMember(_, false) | Action::Report(_)
            ) || matches!(r.action, Action::Block | Action::BlockChat(_))
                && r.name.starts_with("Заблокировать");
            let primary = matches!(
                r.action,
                Action::ContactSearch
                    | Action::AllContacts
                    | Action::RetryMembers
                    | Action::Write(_)
                    | Action::More
            );
            let color = if destructive {
                t.danger
            } else if primary {
                t.accent
            } else {
                t.ink
            };
            let icon = if primary || destructive {
                color
            } else {
                t.secondary
            };
            let named = persons && matches!(r.action, Action::User(_) | Action::ChatIdentity(_));
            let start = if named {
                54
            } else if matches!(r.action, Action::None) {
                16
            } else {
                46
            };
            if named {
                let d = if h > 42 { 34 } else { 32 };
                let pic = [x + 10, y + (h - d) / 2, d, d];
                let photo = match r.action {
                    Action::User(id) => m.user_photos.get(&id),
                    Action::ChatIdentity(id) => m.ids.get(&id).and_then(|&i| m.chats.get(i)).and_then(|c| c.photo.as_ref()),
                    _ => None,
                };
                if !self.preferences.get().effective_avatars()
                    || !photo.is_some_and(|file| self.avatar_preview(p, file, pic))
                {
                    p.pill(pic[0], pic[1], d, d, d / 2, t.picked, if hot { t.hover } else { t.field });
                    let font = if visual_system::text_scale() > 110 { SMALL } else { BOLD };
                    p.text(pic[0], pic[1], d, d, &live::initials(&r.name), font, t.accent, DT_CENTER);
                }
            } else if !matches!(r.action, Action::None)
                && !self.extra_row_icon(p, s, r, [x + 10, y + (h - 32) / 2, 32, 32])
            {
                p.text(x + 8, y, 36, h, row_glyph(&r.action), ICON, icon, DT_CENTER);
            }
            let text_w = w - start - if active { 40 } else { 16 };
            if r.detail.is_empty() {
                p.text(x + start, y, text_w, h, &r.name, BOLD, color, 0);
            } else {
                p.text(x + start, y + 1, text_w, h / 2, &r.name, BOLD, color, 0);
                p.text(
                    x + start,
                    y + h / 2,
                    text_w,
                    h / 2 - 1,
                    &r.detail,
                    SMALL,
                    t.secondary,
                    0,
                );
            }
            if active {
                p.text(
                    x + w - 36,
                    y,
                    28,
                    h,
                    "\u{e76c}",
                    TINY_ICON,
                    t.secondary,
                    DT_CENTER,
                );
            }
        }
        draw_contact_scroll(
            p,
            left + width + 8,
            top,
            profile_row(),
            list.total,
            list.visible,
            list.first,
        );
    }
}
