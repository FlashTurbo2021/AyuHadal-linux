use crate::{gdi::*, model::*, App};
use crate::model::peer_status::EmojiStatus;
use windows_sys::Win32::Graphics::Gdi::*;

pub struct Theme {
    pub base: u32,
    pub rail: u32,
    pub field: u32,
    pub hover: u32,
    pub ink: u32,
    pub secondary: u32,
    pub soft: u32,
    pub wall: u32,
    pub picked: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub danger: u32,
    pub line: u32,
    pub bubble: u32,
    pub own: u32,
}
pub const fn theme() -> Theme {
    use crate::visual_system::tone;
    Theme {
        base: tone::BASE,
        rail: tone::RAIL,
        field: tone::FIELD,
        hover: tone::HOVER,
        ink: tone::INK,
        secondary: tone::SECONDARY,
        soft: tone::SOFT,
        wall: tone::WALL,
        picked: tone::PICKED,
        accent: tone::ACCENT,
        on_accent: tone::ON_ACCENT,
        danger: tone::DANGER,
        line: tone::LINE,
        bubble: tone::BUBBLE,
        own: tone::OWN,
    }
}
const COLORS: [u32; 8] = [0x304866, 0x344f45, 0x4b4267, 0x5c4039, 0x594054, 0x2f4f59, 0x4e5040, 0x404969];

unsafe fn avatar(p: &Pen, a: &App, m: &Model, i: usize, [x, y, d]: [i32; 3], bg: u32) {
    let t = theme();
    if m.stream {
        p.pill(x, y, d, d, d / 2, t.field, bg);
        p.text(x, y, d, d, "\u{e77b}", ICON, t.soft, DT_CENTER);
        return;
    }
    let c = &m.chats[i];
    if c.real.as_ref().is_some_and(|d| d.kind == "saved") {
        p.pill(x, y, d, d, d / 2, t.accent, bg);
        p.text(x, y, d, d, "\u{e8a4}", ICON, t.on_accent, DT_CENTER);
        return;
    }
    if let Some(photo) = c.photo.as_ref().filter(|_| a.preferences.get().effective_avatars()) {
        if a.avatar_preview(p, photo, [x, y, d, d]) {
            return;
        }
    }
    let index = c.accent.map_or_else(|| c.real.as_ref().map_or(i, |d| d.id.unsigned_abs() as usize), |n| n as usize);
    p.pill(x, y, d, d, d / 2, COLORS[index % COLORS.len()], bg);
    let mut font = if d <= 36 && crate::visual_system::text_scale() > 110 { SMALL } else { BOLD };
    let mut letters = c.letters.as_str();
    if letters.is_empty() {
        p.text(x, y, d, d, "\u{e77b}", ICON, t.ink, DT_CENTER);
        return;
    }
    if (letters.len() > 4 || crate::visual_system::text_scale() >= 125)
        && p.label_width(letters, font, d) > d - 2
    {
        use unicode_segmentation::UnicodeSegmentation;
        if p.label_width(letters, SMALL, d) <= d - 2 {
            font = SMALL;
        } else {
            letters = letters.graphemes(true).next().unwrap_or_default();
        }
    }
    p.text(x, y, d, d, letters, font, t.ink, DT_CENTER);
}

/// The count is capped only in paint. Accessible names use the real value.
struct Count([u8; 3]);
impl Count {
    fn new(n: u32) -> Self {
        Self(match n {
            0..=9 => [b'0' + n as u8, 0, 0],
            10..=99 => [b'0' + (n / 10) as u8, b'0' + (n % 10) as u8, 0],
            _ => *b"99+",
        })
    }
    fn text(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap().trim_end_matches('\0')
    }
    unsafe fn width(&self, p: &Pen, h: i32) -> i32 {
        (p.label_width(self.text(), SMALL, h) + 8).max(h)
    }
    unsafe fn draw(&self, p: &Pen, [right, cy, h]: [i32; 3], t: &Theme, bg: u32, accent: bool) -> i32 {
        let w = self.width(p, h);
        let x = right - w;
        let y = cy - h / 2;
        self.draw_in(p, [x, y, w, h], t, bg, accent);
        x
    }
    unsafe fn draw_in(&self, p: &Pen, [x, y, w, h]: [i32; 4], t: &Theme, bg: u32, accent: bool) {
        let (fill, ink) = if accent { (t.accent, t.on_accent) } else { (t.hover, t.ink) };
        p.pill(x, y, w, h, h / 2, fill, bg);
        p.text(x, y, w, h, self.text(), SMALL, ink, DT_CENTER);
    }
}

// A folder icon and its counter form one centred unit. Even 99+ at 130%
// stays clear of both the icon and the scrollbar outside the row.
fn folder_marks([x, y, w, _]: [i32; 4], badge_width: i32) -> ([i32; 4], [i32; 4]) {
    let trailing = if badge_width == 0 { 0 } else { badge_width + 3 };
    let d = (w - trailing - 4).clamp(16, 24);
    let left = x + (w - d - trailing) / 2;
    ([left, y + (28 - d) / 2, d, d], [left + d + 3, y + 5, badge_width, 18])
}

fn connection_chip(status: &str) -> (&'static str, u32) {
    match status {
        "В сети" => ("В сети", 0x71cf9a),
        "Нет сети" => ("Нет сети", 0xffb4ab),
        "Переподключить" => ("Сбой", 0xffb4ab),
        "Прокси…" => ("Прокси", 0xf5c479),
        "Синхр. …" => ("Обмен", 0xf5c479),
        _ => ("Поиск", 0xf5c479),
    }
}

unsafe fn draw_folder_rail(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout::{self as sl, RailAction};
    let g = p.g;
    if RectVisible(p.dc, &g.rect(0, 0, sl::RAIL, g.h)) == 0 {
        return;
    }
    p.fill(0, 0, sl::RAIL, g.h + 2, t.rail);
    let update = app.update_button_visible();
    for item in sl::items(g, m, update) {
        let [x, y, w, h] = item.rect;
        if RectVisible(p.dc, &g.rect(x, y, w, h)) == 0 {
            continue;
        }
        match item.action {
            RailAction::Settings => p.text(x, y, w, h, "\u{e713}", ICON, t.secondary, DT_CENTER),
            RailAction::More => {
                crate::folder_icons::draw(
                    p,
                    "Setup",
                    [x + (w - 24) / 2, y + 2, 24, 24],
                    t.secondary,
                    t.rail,
                    false,
                );
                p.text(x, y + 28, w, 20, item.title, SMALL, t.secondary, DT_CENTER);
            }
            RailAction::Update => {}
            RailAction::Account => {
                let (network, color) = connection_chip(app.account_ui.connection());
                let cx = x + (w - 34) / 2;
                p.pill(x, y, w, h, 16, t.field, t.rail);
                if !app.account_avatar(p, m, [cx, y + 2, 34, 34]) {
                    p.pill(cx, y + 2, 34, 34, 17, t.picked, t.field);
                    if !app.identity_visible(m) {
                        p.text(cx, y + 2, 34, 34, "\u{e72e}", TINY_ICON, t.accent, DT_CENTER);
                    } else {
                        let name = m.users.get(&m.me).map(String::as_str).unwrap_or(item.title);
                        p.text(cx, y + 2, 34, 34, &crate::live::initials(name), SMALL, t.ink, DT_CENTER);
                    }
                }
                p.pill(cx + 24, y + 24, 12, 12, 6, t.field, t.field);
                p.pill(cx + 26, y + 26, 8, 8, 4, color, t.field);
                let kind = if m.stream {
                    "Стрим"
                } else if m.bot {
                    "Бот"
                } else {
                    "Личный"
                };
                p.text(x + 1, y + 36, w - 2, 19, kind, SMALL, t.ink, DT_CENTER);
                let status = if network == "Нет сети" && p.label_width(network, SMALL, 18) > w - 2 {
                    "Офлайн"
                } else {
                    network
                };
                p.text(x + 1, y + 54, w - 2, 18, status, SMALL, t.soft, DT_CENTER);
            }
            RailAction::Folder(id) => {
                let bg = if item.selected { t.picked } else { t.rail };
                if item.selected {
                    p.pill(x, y, w, 28, 14, bg, t.rail);
                }
                let icon_name = if id == 0 {
                    "All"
                } else if m.stream {
                    "Custom"
                } else {
                    m.folders.icon_name(id).unwrap_or("Custom")
                };
                let ink = if item.selected { t.accent } else { t.secondary };
                let count = m.folders.unread_chats(id).filter(|n| !m.stream && *n > 0).map(Count::new);
                let (icon, badge) = folder_marks(item.rect, count.as_ref().map_or(0, |n| n.width(p, 18)));
                crate::folder_icons::draw(p, icon_name, icon, ink, bg, item.selected);
                if let Some(n) = count {
                    n.draw_in(p, badge, t, bg, item.selected);
                }
                let label = if id == 0 && p.label_width(item.title, SMALL, 20) > w { "Все" } else { item.title };
                p.text(x, y + 28, w, 20, label, SMALL, ink, DT_CENTER);
            }
        }
    }
    if let Some([x, y, w, h]) = sl::rail_thumb(g, m, update) {
        p.fill(x, y, w, h, t.soft);
    }
    app.draw_update_button(p, t);
}

unsafe fn search(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    let w = g.side - sl::RAIL;
    if RectVisible(p.dc, &g.rect(sl::RAIL, sl::SEARCH_Y, w, sl::SEARCH_H)) == 0 {
        return;
    }
    p.pill(sl::RAIL + 8, sl::SEARCH_Y, w - 16, sl::SEARCH_H, 20, t.field, t.base);
    p.text(sl::RAIL + 12, sl::SEARCH_Y, 28, sl::SEARCH_H, "\u{e721}", TINY_ICON, t.secondary, DT_CENTER);
    let [x, y, w, h] = sl::search_clear(g);
    if !sl::search_empty(app, m) {
        p.text(x + w - 36, y, 36, h, "\u{e711}", TINY_ICON, t.ink, DT_CENTER);
    } else if sl::search_command(app, m) {
        if w > 40 {
            let hint = app.shortcut_label(crate::hotkey_data::Action::Palette);
            let key_w = p.label_width(&hint, SMALL, 20) + 12;
            if !hint.is_empty() && key_w <= w - 8 {
                let key_x = x + w - key_w - 8;
                let key_y = y + (h - 20) / 2;
                p.pill(key_x, key_y, key_w, 20, 7, t.hover, t.field);
                p.text(key_x, key_y, key_w, 20, &hint, SMALL, t.secondary, DT_CENTER);
                return;
            }
        }
        p.text(x + w - 36, y, 36, h, "\u{e765}", TINY_ICON, t.secondary, DT_CENTER);
    }
}

unsafe fn filters(p: &Pen, m: &Model, t: &Theme) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    if RectVisible(p.dc, &g.rect(sl::RAIL, sl::FILTER_Y, g.side - sl::RAIL, sl::FILTER_H)) == 0 {
        return;
    }
    let unread = if m.stream { 0 } else { m.unread_count() };
    for (rect, all) in [(sl::filter_all(), true), (sl::filter_unread(g), false)] {
        let [x, y, w, h] = rect;
        let active = all != m.only_unread;
        let bg = if active { t.picked } else { t.base };
        if active {
            p.pill(x, y, w, h, h / 2, bg, t.base);
        }
        let badge = (!all && unread > 0).then(|| Count::new(unread.min(100) as u32));
        let bw = badge.as_ref().map_or(0, |n| n.width(p, 20) + 4);
        let room = w - bw - 6;
        let name = if all {
            "Все"
        } else if p.label_width("Непрочитанные", SUB, h) <= room {
            "Непрочитанные"
        } else {
            "Новые"
        };
        let measured = p.label_width(name, SUB, h);
        let (font, tw) = if measured <= room { (SUB, measured) } else { (SMALL, p.label_width(name, SMALL, 20).min(room)) };
        let left = x + (w - tw - bw) / 2;
        let th = if font == SMALL { 20 } else { h };
        p.text(
            left,
            y + (h - th) / 2,
            tw + 2,
            th,
            name,
            font,
            if active { t.accent } else { t.secondary },
            DT_CENTER,
        );
        if let Some(n) = badge {
            n.draw_in(p, [left + tw + 4, y + (h - 20) / 2, bw - 4, 20], t, bg, active);
        }
    }
}

unsafe fn archive(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout as sl;
    let [x, y, w, h] = sl::archive(p.g);
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    let active = m.folders.active == -1;
    let bg = if active { t.picked } else { t.base };
    if active {
        p.pill(x, y, w, h, 16, bg, t.base);
    }
    let layout = sl::chat_layout(p.g, y, h, false);
    let [ax, ay, d] = layout.avatar;
    let [tx, ty, tw, th] = layout.title;
    let [_, py, _, ph] = layout.preview;
    p.pill(ax, ay, d, d, d / 2, if active { t.base } else { t.field }, bg);
    p.text(ax, ay, d, d, if active { "\u{e72b}" } else { "\u{e7b8}" }, ICON, t.accent, DT_CENTER);
    let mut end = layout.right;
    let summary = if active {
        crate::folders::ArchiveSummary::default()
    } else {
        let resume = app.resume.borrow();
        m.folders.archive_summary(&m.chats, m.stream, |id| !resume.dev_archive.policy.access_revoked(id))
    };
    let title = if !active {
        "Архив"
    } else if p.label_width("Назад из архива", NAME, th) <= end - tx {
        "Назад из архива"
    } else {
        "Назад"
    };
    let detail = if m.stream {
        String::new()
    } else if active {
        m.folders.archive_back_title().to_owned()
    } else {
        let mut count = summary.count_label(false).unwrap_or_default();
        let used = p.label_width(&count, SUB, ph);
        if used > tw || !summary.preview.is_empty() && tw - used < 64 {
            count = summary.count_label(true).unwrap_or_default();
        }
        for (i, name) in summary.preview.iter().enumerate() {
            if !count.is_empty() {
                count.push_str(if i == 0 { " · " } else { ", " });
            }
            count.push_str(&crate::notice_data::safe_text(name, 40));
            if count.len() > 128 {
                break;
            }
        }
        if count.is_empty() {
            if summary.loading {
                "Загрузка…".into()
            } else if summary.failed {
                "Открыть архив".into()
            } else {
                String::new()
            }
        } else {
            count
        }
    };
    let title_y = if detail.is_empty() { y + (h - th) / 2 } else { ty };
    if let Some(n) = summary.unread_chats.filter(|n| *n > 0) {
        end = Count::new(n).draw(p, [end, title_y + th / 2, 20], t, bg, false) - 6;
    }
    p.text(tx, title_y, end - tx, th, title, NAME, t.ink, 0);
    p.text(tx, py, tw, ph, &detail, SUB, t.soft, 0);
}

unsafe fn topic_icon(
    p: &Pen,
    app: &App,
    t: &Theme,
    topic: crate::topics::SidebarTopic<'_>,
    [x, y, d]: [i32; 3],
    bg: u32,
    opened: bool,
) {
    let color = topic.color.map(crate::visual_system::fixed_rgb).unwrap_or(t.picked);
    p.pill(x, y, d, d, (d * 3 / 8).max(4), color, bg);
    if topic.custom_emoji_id > 0 && !crate::visual_system::high_contrast() {
        // Opening the forum uses the ordinary bounded sticker pipeline. Merely
        // scrolling past a chat must not issue additional emoji requests.
        let id = topic.custom_emoji_id;
        let cached = opened || app.reaction_label(&format!("custom:{id}")) != "…";
        let inset = if d > 20 { 4 } else { 1 };
        if cached && app.custom_emoji_preview(p, id, [x + inset, y + inset, d - 2 * inset, d - 2 * inset], color) {
            return;
        }
    }
    use unicode_segmentation::UnicodeSegmentation;
    let first = topic.name.trim().graphemes(true).next().unwrap_or("#");
    let mut glyph = if topic.general { "#" } else { first };
    let mut font = if d > 20 { NAME } else { SMALL };
    if p.label_width(glyph, font, d) > d - 2 {
        glyph = "\u{e8bd}";
        font = if d > 20 { ICON } else { TINY_ICON };
    }
    let ink = if topic.color.is_some() { crate::visual_system::on_accent(color) } else { t.accent };
    p.text(x, y, d, d, glyph, font, ink, DT_CENTER);
}

/// A focused topic or a historical page can have a different last row.
/// Never attach that row's sender, receipt or media to the dialog preview.
fn last_message(c: &Chat) -> Option<&crate::dialogs::Message> {
    let d = c.real.as_ref()?;
    let msg = &c.recent.last()?.data;
    (msg.chat_id == d.id && msg.id != 0 && msg.id == c.server_last_message
        && msg.date == d.date && !msg.local_deleted).then_some(msg)
}

fn source_mark(m: &Model, c: &Chat) -> Option<&'static str> {
    if m.stream {
        return None;
    }
    match c.real.as_ref()?.kind.as_str() {
        "group" => Some("Groups"),
        "channel" => Some("Channels"),
        "private" if m.bot_users.contains(&c.peer_user) => Some("Bots"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Delivery {
    Sent,
    Read,
    Pending,
    Failed,
}

fn delivery(m: &Model, c: &Chat) -> Option<Delivery> {
    if m.stream {
        return None;
    }
    let msg = last_message(c)?;
    let (_, receipt) = crate::history::delivery_status(m, c, msg)?;
    match receipt {
        Some(true) => Some(Delivery::Read),
        Some(false) => Some(Delivery::Sent),
        None if msg.pending => Some(Delivery::Pending),
        None if msg.failed => Some(Delivery::Failed),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
struct TitleMarks {
    source: Option<&'static str>,
    verified: bool,
    emoji: Option<EmojiStatus>,
    muted: bool,
    delivery: Option<Delivery>,
}

pub(crate) struct ChatTitle {
    pub bounds: [i32; 4],
    pub name_width: i32,
    pub time_hidden: bool,
    marks: TitleMarks,
    time: Option<[i32; 4]>,
    badge: Option<(Count, i32)>,
    muted: bool,
    single: bool,
    pin: bool,
    draft: Option<String>,
    conflict: bool,
}

impl TitleMarks {
    fn before(self) -> i32 {
        if self.source.is_some() { 20 } else { 0 }
    }
    fn after(self) -> i32 {
        let marks = 18 * (i32::from(self.verified) + i32::from(self.muted))
            + 20 * i32::from(self.emoji.is_some());
        if marks > 0 { marks + 2 } else { 0 }
    }
    fn receipt_width(self) -> i32 {
        match self.delivery {
            Some(Delivery::Read) => 22,
            Some(_) => 16,
            None => 0,
        }
    }

    /// Keep a recognisable part of the title at the smallest sidebar width.
    /// Drop the timestamp first. The exact same text budget drives the tooltip.
    fn arrange(
        &mut self,
        layout: crate::sidebar_layout::ChatLayout,
        single: bool,
        end: i32,
    ) -> ([i32; 4], i32, Option<[i32; 4]>) {
        let [x, mut y, _, h] = layout.title;
        if single {
            y += layout.preview[3] / 2;
        }
        let receipt = self.receipt_width();
        let trailing = if receipt > 0 { receipt + 4 } else { 0 };
        let min_name = (68 * i32::from(crate::visual_system::text_scale()) + 99) / 100;
        let time = layout.time.filter(|[tx, ..]| {
            !matches!(self.delivery, Some(Delivery::Pending | Delivery::Failed))
                && tx - 8 - x - self.before() - self.after() - trailing >= min_name
        });
        let right = time.map_or(end, |r| r[0] - 8);
        let width = right - x - trailing;
        if width - self.before() - self.after() < 52 {
            self.source = None;
        }
        if width - self.after() < 48 {
            self.muted = false;
        }
        if width - self.after() < 48 {
            self.emoji = None;
        }
        let name_width = width - self.before() - self.after();
        ([x, y, width, h], name_width, time)
    }
}

pub(crate) unsafe fn chat_title(
    p: &Pen,
    app: &App,
    m: &Model,
    i: usize,
    layout: crate::sidebar_layout::ChatLayout,
) -> ChatTitle {
    use crate::sidebar_layout as sl;
    let c = &m.chats[i];
    let real = c.real.as_ref().filter(|_| !m.stream);
    let conflict = real.is_some_and(|d| app.resume.borrow().draft_sync.has_conflict(d.id));
    let draft = if conflict || m.stream { None } else { app.contact_draft(m, i) };
    let show_last = draft.is_none() && !conflict;
    let single = show_last && sl::no_preview(m, i);
    let mut marks = TitleMarks {
        source: source_mark(m, c),
        verified: real.is_some_and(|d| m.verified_chat(d.id)),
        emoji: app.emoji_status_for(m, c),
        muted: real.is_some_and(|d| app.chat_muted(d.id)),
        delivery: if show_last { delivery(m, c) } else { None },
    };
    let badge = (c.unread > 0 && !m.stream).then(|| {
        let count = Count::new(c.unread);
        let width = count.width(p, 20);
        (count, width)
    });
    let pin = !m.stream && badge.is_none() && !c.marked && c.positions.pinned(m.folders.active);
    let mut end = layout.right;
    if single {
        if let Some((_, width)) = &badge {
            end -= width + 6;
        } else if c.marked || pin {
            end -= 22;
        }
    }
    // Narrow, title-only rows may hide the mute icon. Their unread counter
    // still uses the quieter colour.
    let muted = marks.muted;
    let (bounds, name_width, time) = marks.arrange(layout, single, end);
    ChatTitle {
        bounds,
        name_width,
        time_hidden: time.is_none() && !sl::chat_time(m, i).is_empty(),
        marks, time, badge, muted, single, pin, draft, conflict,
    }
}

unsafe fn draw_identity(
    p: &Pen, app: &App, m: &Model, t: &Theme, marks: TitleMarks,
    [x, y, w, h]: [i32; 4], name: &str, bg: u32,
) {
    let icon_y = y + (h - 16) / 2;
    if let Some(icon) = marks.source {
        crate::folder_icons::draw(p, icon, [x, icon_y, 16, 16], t.secondary, bg, false);
    }
    let left = x + marks.before();
    let name_width = w - marks.before() - marks.after();
    p.text(left, y, name_width, h, name, NAME, t.ink, 0);
    if marks.verified || marks.muted || marks.emoji.is_some() {
        let mut next = left + p.label_width(name, NAME, h).min(name_width) + 4;
        if marks.verified {
            crate::chat_preview::verified_mark(p, [next, icon_y, 16, 16], bg);
            next += 18;
        }
        if let Some(emoji) = marks.emoji {
            app.draw_emoji_status(p, m, emoji, [next, y + (h - 18) / 2, 18, 18], bg);
            // Image completion repaints only this square. Keep the adjacent
            // mute indicator stationary while the emoji is decoding.
            next += 20;
        }
        if marks.muted {
            p.text(next, y, 16, h, "\u{e74f}", TINY_ICON, t.soft, DT_CENTER);
        }
    }
}

unsafe fn draw_title(p: &Pen, app: &App, m: &Model, t: &Theme, row: &ChatTitle, name: &str, time: &str, bg: u32) {
    let [x, y, w, h] = row.bounds;
    let marks = row.marks;
    draw_identity(p, app, m, t, marks, row.bounds, name, bg);
    if let Some(state) = marks.delivery {
        let left = x + w + 4;
        let (glyph, ink) = match state {
            Delivery::Failed => ("\u{e783}", t.danger),
            Delivery::Pending => ("\u{e823}", t.soft),
            Delivery::Read | Delivery::Sent => ("\u{e73e}", t.accent),
        };
        p.text(left, y, 16, h, glyph, TINY_ICON, ink, DT_CENTER);
        if state == Delivery::Read {
            p.text(left + 6, y, 16, h, glyph, TINY_ICON, ink, DT_CENTER);
        }
    }
    if let Some([x, y, w, h]) = row.time {
        let ink = if row.badge.is_some() && !row.muted { t.accent } else { t.soft };
        p.text(x, y, w, h, time, SMALL, ink, DT_RIGHT);
    }
}

fn preview_author<'a>(m: &'a Model, c: &'a Chat, latest: Option<&'a crate::dialogs::Message>) -> Option<&'a str> {
    if m.stream || c.private {
        return None;
    }
    if m.demo {
        return c.recent.last().filter(|row| row.data.out).map(|_| "Вы");
    }
    let d = c.real.as_ref()?;
    let msg = latest?;
    if d.kind != "group" || d.preview == crate::preview_privacy::HIDDEN || msg.restricted {
        return None;
    }
    // A user sending as a channel must be identified by the public channel.
    if Model::author_is_chat(msg) {
        let id = if msg.sender_is_chat { msg.sender } else { msg.channel };
        if id == d.id {
            return None;
        }
        let chat = m.chats.get(*m.ids.get(&id)?)?;
        return (!chat.name.trim().is_empty()).then_some(chat.name.as_str());
    }
    if msg.out {
        return Some("Вы");
    }
    let name = m.users.get(&msg.sender).or_else(|| {
        let peer = m.chats.get(*m.ids.get(&msg.sender)?)?;
        (peer.peer_user == msg.sender && msg.sender > 0).then_some(&peer.name)
    })?;
    name.split_whitespace().next()
}

unsafe fn chat_preview_line(
    p: &Pen, m: &Model, app: &App, t: &Theme, i: usize, [mut x, y, w, h]: [i32; 4], bg: u32,
) {
    let c = &m.chats[i];
    let end = x + w;
    let text = c.real.as_ref().map_or_else(
        || m.messages(i).next().map_or("", |row| row.2),
        |d| d.preview.as_str(),
    );
    let latest = last_message(c);
    let attachment = latest.is_some_and(|msg| msg.attachment.is_some());
    let media = attachment || latest.is_some_and(|msg| msg.article.is_some());
    let rich = !c.private && !c.blocked && !text.is_empty() && text != crate::preview_privacy::HIDDEN
        && c.real.as_ref().is_some_and(|d| {
            (media || d.kind == "group") && !app.resume.borrow().dev_archive.policy.denied(d.id)
        });
    let reserve = (if crate::visual_system::text_scale() >= 125 { 64 } else { 52 })
        + if attachment { 22 } else { 0 };
    let topic = if rich && c.supergroup != 0 && w >= reserve + 20 {
        m.sidebar_message_topic(i, latest)
    } else {
        None
    };
    if let Some(topic) = topic {
        topic_icon(p, app, t, topic, [x, y + (h - 16) / 2, 16], bg, false);
        x += 20;
    }
    // Keep the sender and some of the message before adding an optional
    // topic label. A long label should never displace a short first name.
    let sender = if (rich || m.demo) && end - x >= reserve + 24 {
        preview_author(m, c, latest).and_then(|name| {
            let colon = p.label_width(":", SUB, h);
            let width = p.label_width(name, SUB, h);
            let available = (end - x - reserve - colon - 4).min(w * 2 / 5);
            (width <= available || available >= 56).then_some((name, width.min(available), colon))
        })
    } else {
        None
    };
    if let Some(topic) = topic {
        let author_w = sender.map_or(0, |(_, width, colon)| width + colon + 4);
        let available = (end - x - reserve - author_w - 12).min(w * 2 / 5);
        if available > 0 {
            let name_w = p.label_width(topic.name, SMALL, h);
            if name_w <= available {
                p.text(x, y, name_w, h, topic.name, SMALL, t.accent, 0);
                p.text(x + name_w, y, 12, h, "›", SUB, t.soft, DT_CENTER);
                x += name_w + 12;
            }
        }
    }
    if let Some((name, name_w, colon)) = sender {
        p.text(x, y, name_w, h, name, SUB, t.accent, 0);
        p.text(x + name_w, y, colon, h, ":", SUB, t.accent, 0);
        x += name_w + colon + 4;
    }
    let used = if rich && media {
        crate::chat_preview::draw(p, app, m, c, [x, y, end - x, h])
    } else {
        0
    };
    x += used;
    let article = rich && latest.is_some_and(|msg| msg.article.as_ref().is_some_and(|a| a.rich.is_some()));
    let text = if used > 0 {
        ["Фото · ", "Видео · ", "Анимация · "].into_iter()
            .find_map(|prefix| text.strip_prefix(prefix)).unwrap_or(text)
    } else if article && end - x >= 54 {
        let top = y + (h - 14) / 2;
        outlined(p.dc, p.g.rect(x, top, 16, 14), p.g.s(3), bg, bg, t.accent, p.g.s(1));
        p.fill(x + 1, top + 4, 14, 1, t.accent);
        p.fill(x + 1, top + 9, 14, 1, t.accent);
        p.fill(x + 6, top + 5, 1, 8, t.accent);
        x += 20;
        text.strip_prefix("Статья · ").unwrap_or(text)
    } else { text };
    let ink = if rich && attachment && used == 0 && !text.contains(" · ") {
        t.accent
    } else if bg == t.picked {
        t.secondary
    } else {
        t.soft
    };
    p.text(x, y, end - x, h, text, SUB, ink, 0);
}

unsafe fn chat_row(p: &Pen, m: &Model, t: &Theme, app: &App, i: usize, y: i32) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    let h = chat_row_height();
    let w = g.side - sl::RAIL;
    if RectVisible(p.dc, &g.rect(sl::RAIL, y, w, h)) == 0 {
        return;
    }
    let c = &m.chats[i];
    let active = m.active == i;
    let bg = if active { t.picked } else { t.base };
    if active {
        p.pill(sl::RAIL + 5, y + 1, w - 10, h - 2, 14, bg, t.base);
    }
    let time = sl::chat_time(m, i);
    let layout = sl::chat_layout(g, y, h, !time.is_empty());
    let row = chat_title(p, app, m, i, layout);
    avatar(p, app, m, i, layout.avatar, bg);
    draw_title(p, app, m, t, &row, if m.stream { "Чат" } else { &c.name }, time, bg);
    let [x, py, pw, ph] = layout.preview;
    if m.stream {
        p.text(x, py, pw, ph, "••••••", SUB, t.soft, 0);
        return;
    }
    let cy = if row.single { y + h / 2 } else { py + ph / 2 };
    let mut end = layout.right;
    if let Some((count, width)) = &row.badge {
        count.draw_in(p, [end - width, cy - 10, *width, 20], t, bg, !row.muted);
        end -= width + 6;
    } else if c.marked {
        p.pill(end - 14, cy - 6, 12, 12, 6, if row.muted { t.soft } else { t.accent }, bg);
        end -= 22;
    } else if row.pin {
        p.text(end - 16, cy - 10, 16, 20, "\u{e718}", TINY_ICON, t.soft, DT_CENTER);
        end -= 22;
    }
    if row.single {
        return;
    }
    if c.events.any() {
        let events = c.events.caption();
        let ew = (p.label_width(&events, BOLD, ph) + 2).min(end - x);
        p.text(end - ew, py, ew, ph, &events, BOLD, t.accent, DT_CENTER);
        end -= ew + 4;
    }
    if row.conflict {
        p.text(x, py, end - x, ph, "Два черновика", SUB, 0xf5c479, 0);
    } else if let Some(draft) = row.draft.as_deref() {
        let prefix = "Черновик:";
        let prefix_w = p.label_width(prefix, SUB, ph);
        if let Some(body) = draft.strip_prefix("Черновик: ").filter(|_| prefix_w + 26 < end - x) {
            p.text(x, py, prefix_w, ph, prefix, SUB, t.danger, 0);
            p.text(x + prefix_w + 4, py, end - x - prefix_w - 4, ph, body, SUB, t.secondary, 0);
        } else {
            p.text(x, py, end - x, ph, draft, SUB, t.danger, 0);
        }
    } else {
        chat_preview_line(p, m, app, t, i, [x, py, end - x, ph], bg);
    }
}

unsafe fn find_excerpt(
    p: &Pen,
    rect: [i32; 4],
    text: &str,
    highlight: Option<&std::ops::Range<usize>>,
    t: &Theme,
    bg: u32,
) {
    use unicode_segmentation::UnicodeSegmentation;
    let [mut x, y, w, h] = rect;
    let Some(span) = highlight.filter(|s| !s.is_empty() && text.get(s.start..s.end).is_some()) else {
        p.text(x, y, w, h, text, SUB, t.secondary, 0);
        return;
    };
    let end = x + w;
    let hit = &text[span.clone()];
    let width = (p.label_width(hit, SUB, h) + 6).min(w);
    let prefix = &text[..span.start];
    let room = w - width - 3;
    if !prefix.is_empty() && room > 16 {
        let n = p.label_width(prefix, SUB, h);
        if n <= room {
            p.text(x, y, n + 2, h, prefix, SUB, t.secondary, 0);
            x += n + 2;
        } else {
            let ellipsis = p.label_width("…", SUB, h) + 1;
            p.text(x, y, ellipsis, h, "…", SUB, t.soft, 0);
            x += ellipsis;
            // Keep at most eight adjacent graphemes. The excerpt is already
            // redacted; a highlight cannot recover hidden text.
            let mut start = prefix.len();
            for (i, _) in prefix.grapheme_indices(true).rev().take(8) {
                if p.label_width(&prefix[i..], SUB, h) + ellipsis > room {
                    break;
                }
                start = i;
            }
            if start < prefix.len() {
                let tail = &prefix[start..];
                let width = p.label_width(tail, SUB, h) + 2;
                p.text(x, y, width, h, tail, SUB, t.secondary, 0);
                x += width;
            }
        }
    }
    let width = width.min(end - x);
    p.pill(x, y, width, h, 5, t.accent, bg);
    p.text(x + 3, y, width - 6, h, hit, SUB, t.on_accent, 0);
    x += width + 2;
    p.text(x, y, end - x, h, &text[span.end..], SUB, t.secondary, 0);
}

unsafe fn find_results(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout::{self as sl, RAIL};
    let g = p.g;
    let w = g.side - RAIL;
    let f = &m.find;
    let buttons = sl::find_actions(g, f);
    let action = buttons.iter().any(Option::is_some);
    let top = sl::find_top(f);
    if RectVisible(p.dc, &g.rect(RAIL, sl::FILTER_Y, w, top - sl::FILTER_Y)) != 0 {
        let full = if m.stream { "Результаты" } else { &f.label };
        let title = if p.label_width(full, NAME, 24) <= w - 24 {
            full
        } else {
            match full {
                "Открыть во вкладке" => "Во вкладке",
                "Сообщения · текущий чат" => "В этом чате",
                "Сообщения · все чаты" => "Все чаты",
                "Чаты и контакты · Telegram" | "Вкладка · Telegram" => "Telegram",
                _ => full,
            }
        };
        let status = f.status();
        let status = if p.label_width(status, SMALL, 20) > w - 24 { f.compact_status() } else { status };
        let ty = if action {
            if status.is_empty() {
                52
            } else {
                42
            }
        } else {
            47
        };
        p.text(RAIL + 12, ty, w - 24, 24, title, NAME, t.ink, 0);
        if !status.is_empty() && status != title {
            p.text(
                RAIL + 12,
                ty + 24,
                w - 24,
                20,
                status,
                SMALL,
                if f.failed() { t.danger } else { t.secondary },
                0,
            )
        }
        if status == "Лимит выдачи" && !action {
            p.text(RAIL + 12, ty + 44, w - 24, 20, "Уточни запрос", SMALL, t.secondary, 0);
        }
        for item in buttons.into_iter().flatten() {
            let [x, y, bw, bh] = item.rect;
            let name = if p.label_width(item.label, BOLD, bh) <= bw - 16 { item.label } else { item.short };
            let bg = if item.hit == sl::FindHit::More { t.field } else { t.picked };
            p.pill(x, y, bw, bh, 16, bg, t.base);
            p.text(x + 4, y, bw - 8, bh, name, BOLD, t.accent, DT_CENTER);
        }
    }
    let h = sl::find_row_height(g, f);
    let lines = sl::find_lines(g);
    let line = lines.line;
    for (n, r) in f.rows.iter().skip(f.first).enumerate() {
        let y = top + n as i32 * h;
        if y >= g.h {
            break;
        }
        if RectVisible(p.dc, &g.rect(RAIL, y, w, h)) == 0 {
            continue;
        }
        let active = f.first + n == f.selected;
        let bg = if active { t.picked } else { t.base };
        if active {
            p.pill(RAIL + 5, y + 1, w - 10, h - 2, 14, bg, t.base)
        }
        let x = RAIL + 14;
        let width = w - 28;
        let title = if m.stream { "Результат" } else { r.display_title(m) };
        let body = if m.stream { "••••••" } else { &r.detail };
        if let Some(ctx) = r.context(m) {
            let date_below = lines.separate_date && !ctx.stamp.is_empty();
            let context = !ctx.topic.is_empty() || !ctx.author.is_empty();
            let count = 1 + i32::from(date_below) + i32::from(context);
            let ty = y + (h - lines.title - line * count) / 2;
            let date_w = if date_below || ctx.stamp.is_empty() { 0 } else { p.label_width(&ctx.stamp, SMALL, line) + 8 };
            p.text(x, ty, width - date_w, lines.title, title, NAME, t.ink, 0);
            let mut cy = ty + lines.title;
            if date_below {
                p.text(x, cy, width, line, &ctx.stamp, SMALL, t.soft, 0);
                cy += line;
            } else if date_w > 0 {
                p.text(x + width - date_w, ty + (lines.title - line) / 2, date_w, line, &ctx.stamp, SMALL, t.soft, DT_RIGHT);
            }
            let mut ax = x;
            if !ctx.topic.is_empty() {
                let topic_w = if ctx.author.is_empty() {
                    width
                } else {
                    (p.label_width(&ctx.topic, SMALL, line) + 2).min(width * 3 / 5)
                };
                p.text(x, cy, topic_w, line, &ctx.topic, SMALL, t.accent, 0);
                ax += topic_w;
                if !ctx.author.is_empty() {
                    p.text(ax, cy, 12, line, "·", SMALL, t.soft, DT_CENTER);
                    ax += 12;
                }
            }
            p.text(ax, cy, x + width - ax, line, &ctx.author, SMALL, t.secondary, 0);
            find_excerpt(
                p,
                [x, cy + i32::from(context) * line, width, line],
                body,
                ctx.highlight.as_ref(),
                t,
                bg,
            );
        } else {
            let layout = sl::chat_layout(g, y, h, false);
            let [_, ty, _, th] = layout.title;
            let [_, py, _, ph] = layout.preview;
            let known = m.ids.get(&r.chat).copied().filter(|_| !m.stream && r.id == 0 && r.topic == 0);
            let (left, right, marks) = if let Some(i) = known {
                avatar(p, app, m, i, layout.avatar, bg);
                let marks = TitleMarks {
                    source: source_mark(m, &m.chats[i]),
                    verified: m.verified_chat(r.chat),
                    emoji: app.emoji_status_for(m, &m.chats[i]),
                    ..Default::default()
                };
                (layout.title[0], layout.right, marks)
            } else {
                (x, x + width, TitleMarks::default())
            };
            let title_y = if body.is_empty() { y + (h - th) / 2 } else { ty };
            draw_identity(p, app, m, t, marks, [left, title_y, right - left, th], title, bg);
            p.text(left, py, right - left, ph, body, SUB, t.secondary, 0);
        }
    }
}

unsafe fn footer(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    let [x, y, w, h] = sl::footer_primary(g, m);
    if y >= g.h || RectVisible(p.dc, &g.rect(x, y, w, g.h - y)) == 0 {
        return;
    }
    p.fill(x, y, w, g.h - y, t.base);
    p.fill(x + 8, y, w - 16, 1, t.line);
    let failed = m.folders.load_state().failed();
    let label = sl::footer_label(m);
    if failed {
        let reason = if !m.connected { "Нет сети" } else { "Сбой загрузки" };
        p.text(x + 4, y + 2, w - 8, 24, reason, SUB, t.secondary, DT_CENTER);
        p.pill(x + 8, y + 28, w - 16, h - 32, 16, t.picked, t.base);
        if p.label_width(label, BOLD, h - 32) <= w - 24 {
            p.text(x + 12, y + 28, w - 24, h - 32, label, BOLD, t.accent, DT_CENTER);
        } else {
            p.text(x + 12, y + 29, w - 24, 22, "Повторить", BOLD, t.accent, DT_CENTER);
            p.text(x + 12, y + 50, w - 24, 23, "загрузку чатов", BOLD, t.accent, DT_CENTER);
        }
    } else {
        let label = if app.loading.get() {
            "Загрузка…"
        } else if app.done.get() {
            "Конец списка"
        } else if p.label_width(label, SUB, h) > w - 16 {
            "Загрузить ещё"
        } else {
            label
        };
        p.text(x + 8, y, w - 16, h, label, SUB, t.secondary, DT_CENTER);
    }
    if let Some([x, y, w, h]) = sl::global_search(g, m).filter(|r| r[1] >= y) {
        p.text(x + 6, y, w - 12, h, "Поиск в Telegram", SUB, t.accent, DT_CENTER);
    }
}

pub unsafe fn sidebar(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    let l = sl::RAIL;
    let w = g.side - l;
    draw_folder_rail(p, m, t, app);
    if RectVisible(p.dc, &g.rect(l, 0, w, g.h)) == 0 {
        return;
    }
    p.fill(l, 0, w, g.h + 2, t.base);
    p.fill(g.side - 1, 0, 1, g.h + 2, t.line);
    if !m.ready && !m.demo {
        return;
    }
    search(p, m, t, app);
    if app.nav.open.get() {
        let [x, y, w, h] = sl::topic_back();
        p.text(x, y, w, h, "\u{e72b}", ICON, t.ink, DT_CENTER);
        p.text(l + 54, y, (g.side - l - 108).max(1), h, "Темы", NAME, t.ink, 0);
        let [x, y, w, h] = sl::topic_refresh(g);
        p.text(x, y, w, h, "\u{e72c}", ICON, t.secondary, DT_CENTER);
        topic_sidebar(p, m, t, app);
        return;
    }
    if m.find.active {
        find_results(p, m, t, app);
        return;
    }
    filters(p, m, t);
    let top = m.chat_list_top();
    if top == TOP {
        archive(p, m, t, app);
    }
    p.fill(l + 12, top - 1, w - 24, 1, t.line);
    if RectVisible(p.dc, &g.rect(l, top, w, g.h - top)) == 0 {
        return;
    }
    let has_footer = m.ready && !m.bot && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed());
    let bottom = if has_footer { m.more_y(g.h) } else { g.h };
    let h = chat_row_height();
    let cap = ((bottom - top + h - 1) / h).max(1) as usize;
    m.sidebar_topic_interest(m.filtered().skip(m.first).take(cap));
    let visible = m.filtered().skip(m.first).take(cap);
    if sl::empty_query(m) {
        let label = if m.only_unread { "Нет новых" } else { "Нет совпадений" };
        p.text(l + 12, top + 5, w - 24, 24, label, BOLD, t.ink, 0);
        let location = format!("Папка · {}", m.folders.title());
        p.text(l + 12, top + 30, w - 24, 22, &location, SMALL, t.secondary, 0);
        if let Some([x, y, w, h]) = sl::global_search(g, m) {
            p.pill(x, y, w, h, h / 2, t.picked, t.base);
            let font = if p.label_width("Поиск в Telegram", BOLD, h) <= w - 12 { BOLD } else { SMALL };
            p.text(x + 6, y, w - 12, h, "Поиск в Telegram", font, t.accent, DT_CENTER);
        }
    } else if visible.len() == 0 {
        let message = if m.ready && !m.bot && m.query.starts_with('@') {
            "Enter — найти по @имени"
        } else if m.order.is_empty() && m.ready && !m.bot && !m.demo {
            if m.folders.load_state().failed() {
                ""
            } else {
                m.folders.load_state().empty_label(m.folders.active)
            }
        } else if m.order.is_empty() {
            "Пока нет диалогов"
        } else if app.loading.get() {
            "Загрузка списка…"
        } else if m.only_unread && m.query.is_empty() {
            if app.done.get() {
                "Все чаты прочитаны"
            } else {
                "Нет непрочитанных"
            }
        } else {
            "Ничего не найдено"
        };
        p.text(l + 8, top + 22, w - 16, 28, message, SUB, t.soft, DT_CENTER);
    }
    for (n, i) in visible.enumerate() {
        chat_row(p, m, t, app, i, top + h * n as i32);
    }
    if has_footer {
        footer(p, m, t, app);
    }
}

/// Stream masking is shared by the rendered heading, hover text and MSAA.
/// The open conversation itself keeps the user's existing visibility policy.
fn scope_name(m: &Model) -> Option<&str> {
    let c = m.selected()?;
    if let Some(scope) = &c.forum.scope {
        return Some(if m.stream {
            if scope.saved {
                "Источник"
            } else {
                "Обсуждение"
            }
        } else {
            &scope.title
        });
    }
    if !m.bot && m.ready && m.is_forum(m.active) {
        return Some(if c.forum.active == 0 {
            "Все сообщения"
        } else if m.stream {
            "Тема"
        } else {
            c.forum.title().unwrap_or("Тема")
        });
    }
    None
}
fn sender_name(m: &Model) -> Option<&str> {
    let (channel, id) = crate::group_data::sender(&m.selected()?.send_as)?;
    if m.stream {
        return Some(if channel { "Канал" } else { "Профиль" });
    }
    if m.current_id().is_some() && m.group_state.sender_pending == m.current_id() {
        return Some("Смена отправителя…");
    }
    Some(if channel {
        m.ids
            .get(&id)
            .and_then(|i| m.chats.get(*i))
            .map(|c| c.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Канал")
    } else {
        m.users.get(&id).map(String::as_str).filter(|s| !s.is_empty()).unwrap_or("Личный профиль")
    })
}
fn reading_mode(app: &App, m: &Model, scoped: bool) -> Option<&'static str> {
    if m.bot || m.demo || !m.ready {
        return None;
    }
    let id = m.current_id()?;
    if app.reading_hidden(m,id) {
        Some("Невидимка")
    } else if scoped || app.resume.borrow().overrides.contains_key(&id) {
        Some("С отметкой")
    } else {
        None
    }
}
fn outside_folder(m: &Model, chat: &Chat) -> bool {
    m.ready
        && !m.bot
        && !m.demo
        && !m.stream
        && m.folders.active != 0
        && !chat.belongs(m.folders.active)
        && chat.list_order(m.folders.active) == 0
        && !m.folders.load_state().pending()
}
pub(crate) fn header_label(app: &App, m: &Model) -> String {
    let Some(c) = m.selected() else { return "Профиль чата".into() };
    let mut label = if m.stream { "Чат".into() } else { format!("Профиль чата · {}", c.name) };
    if c.verified && !m.stream { label.push_str(" · Подтверждён Telegram"); }
    if app.emoji_status_for(m, c).is_some() { label.push_str(" · Эмодзи-статус"); }
    let scope = scope_name(m);
    if let Some(name) = scope {
        label.push_str("\n");
        label.push_str(name);
    }
    if let Some(name) = sender_name(m) {
        label.push_str("\nОт имени · ");
        label.push_str(name);
    }
    if let Some(mode) = reading_mode(app, m, scope.is_some()) {
        label.push_str(if mode == "Невидимка" {
            "\nНевидимка · не отмечать прочтение"
        } else {
            "\nОбычное чтение · с отметкой о прочтении"
        });
    }
    if outside_folder(m, c) {
        label.push_str("\nВне выбранной папки");
    }
    if m.stream {
        label.push_str("\nСтрим-маска включена");
    }
    label
}

unsafe fn header(p: &Pen, m: &Model, t: &Theme, app: &App) {
    let g = p.g;
    let s = g.side;
    p.fill(s, 0, g.w - s + 2, HEAD, t.base);
    p.fill(s, HEAD - 1, g.w - s + 2, 1, t.line);
    let Some(chat) = m.selected() else { return };
    let scope = scope_name(m);
    let read = reading_mode(app, m, scope.is_some());
    let sender = sender_name(m);
    let buttons = app.header_buttons(m);
    let transfers = app.transfer_counts(m);
    let end = buttons.content_end(transfers.is_some()).max(s);
    let room = end - s;
    let mode_w = read.map_or(0, |mode| p.label_width(mode, SMALL, 22) + 14);
    let show_avatar = room >= (if sender.is_some() { 215 + mode_w } else { 200 });
    let left = if show_avatar {
        let d = if room >= 328 { 40 } else { 36 };
        avatar(p, app, m, m.active, [s + 12, (HEAD - d) / 2, d], t.base);
        s + 12 + d + 10
    } else {
        s + 12
    };
    let width = (end - left).max(0);
    let title = if m.stream { "Чат" } else { &chat.name };
    let verified = chat.verified && !m.stream && width >= 100;
    let status = app.emoji_status_for(m, chat);
    let badge = 21 * i32::from(verified) + 24 * i32::from(status.is_some());
    let natural = if mode_w > 0 || badge > 0 { p.label_width(title, NAME, 25) } else { 0 };
    let mode_below = mode_w > 0 && scope.is_none() && sender.is_none()
        && natural + mode_w + badge + 10 > width;
    let reserved = if mode_w > 0 && !mode_below { mode_w + 8 } else { 0 };
    let verified = verified && width >= reserved + 21 + 40;
    let status = status.filter(|_| width >= reserved + 21 * i32::from(verified) + 24 + 40);
    let badge = 21 * i32::from(verified) + 24 * i32::from(status.is_some());
    let title_w = (width - reserved - badge).max(0);
    p.text(left, 3, title_w, 25, title, NAME, t.ink, 0);
    let mark_x = left + natural.min(title_w) + 4;
    if verified {
        crate::chat_preview::verified_mark(p, [mark_x, 8, 16, 16], t.base);
    }
    if let Some(emoji) = status {
        app.draw_emoji_status(p, m, emoji, [mark_x + 21 * i32::from(verified), 6, 20, 20], t.base);
    }
    if let Some(mode) = read.filter(|_| !mode_below) {
        let mx = (left + natural + badge + 10).min(end - mode_w).max(left);
        let mw = mode_w.min(width);
        p.pill(mx, 5, mw, 22, 11, t.picked, t.base);
        p.text(mx, 5, mw, 22, mode, SMALL, t.accent, DT_CENTER);
    }
    let kind = if let Some(d) = &chat.real {
        match d.kind.as_str() {
            "channel" => "Канал",
            "group" => "Группа",
            "saved" => "Личные заметки",
            _ => "Личная переписка",
        }
    } else if matches!(m.active, 1 | 3 | 5 | 7 | 9) {
        "Групповой чат"
    } else {
        "Личная переписка"
    };
    let outside = outside_folder(m, chat);
    let status;
    let context = if let Some(name) = scope {
        name
    } else if outside && sender.is_none() {
        "Вне выбранной папки"
    } else if m.stream {
        "Стрим-маска"
    } else if m.demo {
        kind
    } else {
        status = app.contact_status(m, chat, kind);
        status.as_str()
    };
    let name_w = p.label_width(context, SUB, 23) + 2;
    let activity =
        (scope.is_some() && sender.is_none() && !m.stream && !outside).then(|| app.contact_status(m, chat, ""));
    let extra = sender.or_else(|| {
        (scope.is_some() && !m.stream).then(|| {
            if outside {
                "Вне папки"
            } else {
                activity.as_deref().filter(|s| !s.is_empty()).unwrap_or_else(|| app.account_ui.connection())
            }
        })
    });
    let extra_w = extra.map_or(0, |s| p.label_width(s, SMALL, 23) + 2);
    let with_sender = sender.is_some();
    let prefix = scope.is_some() && chat.forum.scope.is_none() && width >= name_w + extra_w + 52;
    let mut x = left;
    if prefix {
        p.text(x, 28, 16, 23, "#", BOLD, t.accent, 0);
        x += 18;
    }
    let room = end - x;
    let mut context_w = room;
    if let Some(other) = extra.filter(|_| with_sender || room >= name_w + extra_w + 20) {
        let separator = if with_sender { 24 } else { 18 };
        let reserved = if with_sender { extra_w.min((room - separator) / 2) } else { extra_w };
        context_w = name_w.min(room - reserved - separator);
        let ox = x + context_w;
        if with_sender {
            p.text(ox, 28, separator, 23, "\u{e77b}", TINY_ICON, t.accent, DT_CENTER);
        } else {
            p.text(ox, 28, separator, 23, "·", SUB, t.soft, DT_CENTER);
        }
        p.text(
            ox + separator,
            28,
            end - ox - separator,
            23,
            other,
            SMALL,
            if with_sender { t.accent } else { t.soft },
            0,
        );
    }
    let mut context = context;
    if let Some(mode) = read.filter(|_| mode_below) {
        context_w = (width - mode_w - 8).max(0);
        if name_w > context_w {
            context = match context {
                "Личная переписка" => "Личный чат",
                "Вне выбранной папки" => "Вне папки",
                "Личные заметки" => "Заметки",
                other => other,
            }
        }
        let mx = (x + p.label_width(context, SUB, 23) + 8).min(end - mode_w).max(left);
        let mw = mode_w.min(width);
        p.pill(mx, 29, mw, 22, 11, t.picked, t.base);
        p.text(mx, 29, mw, 22, mode, SMALL, t.accent, DT_CENTER);
    }
    p.text(x, 28, context_w, 23, context, SUB, t.secondary, 0);
    if let Some((active, errors)) = transfers {
        let [x, y, w, h] = buttons.transfer;
        let count = Count::new(active.min(100) as u32);
        let badge = if errors > 0 { "!" } else { count.text() };
        p.pill(x, y, w, h, 16, t.field, t.base);
        p.text(x, y, w, h, badge, if badge.len() > 2 { SMALL } else { BOLD }, t.accent, DT_CENTER);
    }
    buttons.paint(p, app, t);
    if let Some(rect) = buttons.history {
        app.history_header_draw(p, t, rect);
    }
    if let Some(rect) = buttons.filter {
        app.reading_filter_button_draw(p, m, t, rect);
    }
    if let Some([x, y, w, h]) = buttons.topic {
        p.pill(x, y, w, h, h / 2, t.picked, t.base);
        if let Some(s) = &chat.forum.scope {
            let name = if s.saved && p.label_width("Источники", BOLD, h) <= w - 8 {
                "Источники"
            } else {
                "Назад"
            };
            p.text(x + 4, y, w - 8, h, name, BOLD, t.accent, DT_CENTER);
        } else if w < 90 {
            p.text(x, y, w, h, "Темы", BOLD, t.accent, DT_CENTER);
        } else {
            p.text(x + 7, y, 26, h, "\u{e8bd}", TINY_ICON, t.accent, DT_CENTER);
            p.text(x + 33, y, w - 40, h, "Темы", BOLD, t.accent, DT_CENTER);
        }
    }
}

pub unsafe fn draw(p: &Pen, m: &Model, offset: i32, wall: Option<&crate::motion::Frame>, app: &App) -> i32 {
    let g = p.g;
    let t = theme();
    if !m.ready && !m.demo {
        crate::welcome::draw_login(p, m, app);
        return 0;
    }
    if RectVisible(p.dc, &g.rect(0, 0, g.side, g.h)) != 0 {
        sidebar(p, m, &t, app);
    }
    if RectVisible(p.dc, &g.rect(g.side, 0, g.w - g.side, HEAD)) != 0 {
        header(p, m, &t, app);
    }
    if m.selected().is_none() {
        let qr = app.account_ui.qr.borrow();
        crate::welcome::draw(
            p,
            &m.status,
            &m.profile,
            m.ready,
            m.bot,
            m.stream,
            app.account_ui.qr_active(),
            qr.as_ref(),
        );
        app.draw_save_notice(p,m,&t);
        return 0;
    }
    let mut pos = offset;
    let tabs_top = HEAD + app.pinned_height(m);
    let tabs_h = app.chat_tabs_height(m);
    let filter_top = tabs_top + tabs_h;
    let filter_h = app.reading_filter_height(m);
    if RectVisible(p.dc, &g.rect(g.side, HEAD, g.w - g.side, app.pinned_height(m))) != 0 {
        app.draw_pinned(p, m, &t);
    }
    if tabs_h > 0 && RectVisible(p.dc, &g.rect(g.side, tabs_top, g.w - g.side, tabs_h)) != 0 {
        app.chat_tabs_draw(p, m, &t);
    }
    if filter_h > 0 && RectVisible(p.dc, &g.rect(g.side, filter_top, g.w - g.side, filter_h)) != 0 {
        app.reading_filter_draw(p, m, &t);
    }
    if RectVisible(p.dc, &app.history_region(m)) != 0 {
        let history = Pen { underlay: wall, ..*p };
        pos = crate::history::draw(&history, m, &t, offset, app);
        app.remember_record_preview(&history);
    }
    if app.ui.borrow().recording.is_some() || RectVisible(
        p.dc,
        &g.rect(g.side, app.composer_bands(m).sender_top, g.w - g.side, g.h - app.composer_bands(m).sender_top),
    ) != 0
    {
        crate::compose_view::draw(p, m, &t, app);
    }
    pos
}

unsafe fn topic_sidebar(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::{
        navigation::{rows, topic_row_height},
        sidebar_layout::RAIL,
    };
    let Some(c) = m.selected() else { return };
    let g = p.g;
    let w = g.side - RAIL;
    let compact = crate::visual_system::compact_density();
    let row_h = topic_row_height();
    let preview = !compact && !m.stream
        && m.current_id()
            .is_some_and(|id| m.topic_previews_allowed(id) && !app.resume.borrow().dev_archive.policy.denied(id));
    let diameter = if w < 212 || compact { 28 } else { 36 };
    let pad = if w < 212 { 12 } else { 14 };
    let ax = RAIL + pad;
    let start = ax + diameter + if w < 212 { 8 } else { 10 };
    let right = g.side - pad;
    let active = c.forum.active == 0;
    let [bx, by, bw, bh] = crate::sidebar_layout::topic_all(g);
    if active {
        p.pill(bx, by, bw, bh, bh / 2, t.picked, t.base);
    }
    let all = "Все сообщения";
    let icon = p.label_width(all, BOLD, bh) <= right - start;
    if icon {
        p.text(ax, by, diameter, bh, "\u{e8bd}", ICON, if active { t.accent } else { t.secondary }, DT_CENTER);
    }
    let left = if icon { start } else { ax };
    p.text(
        left,
        by,
        right - left,
        bh,
        all,
        BOLD,
        if active { t.accent } else { t.ink },
        if icon { 0 } else { DT_CENTER },
    );
    p.fill(ax, TOP - 1, right - ax, 1, t.line);
    let list = rows(c, &app.nav.query.borrow());
    let first = app.nav.first.get().min(list.len().saturating_sub(1));
    app.nav.first.set(first);
    let mut y = TOP;
    for topic in list.iter().skip(first) {
        if y >= g.h {
            break;
        }
        if RectVisible(p.dc, &g.rect(RAIL, y, w, row_h)) == 0 {
            y += row_h;
            continue;
        }
        let active = topic.id == c.forum.active;
        let bg = if active { t.picked } else { t.base };
        if active {
            p.pill(RAIL + 5, y + 1, w - 10, row_h - 2, 14, bg, t.base);
        }
        let d = diameter;
        let ay = y + (row_h - d) / 2;
        let face = topic.visual();
        if m.stream {
            p.pill(ax, ay, d, d, 12, t.field, bg);
            p.text(ax, ay, d, d, "#", BOLD, t.soft, DT_CENTER);
        } else {
            topic_icon(p, app, t, face, [ax, ay, d], bg, true);
        }
        let activity = if preview { topic.activity() } else { None };
        let layout = crate::sidebar_layout::chat_layout(g, y, row_h, false);
        let [_, ty, _, th] = layout.title;
        let [_, py, _, ph] = layout.preview;
        let title_y = if activity.is_some() { ty } else { y + (row_h - th) / 2 };
        let mut end = right;
        let mut detail_end = right;
        if topic.unread > 0 && !m.stream {
            let cy = if activity.is_some() { py + ph / 2 } else { y + row_h / 2 };
            detail_end = Count::new(topic.unread).draw(p, [end, cy, 20], t, bg, true) - 6;
            if activity.is_none() {
                end = detail_end;
            }
        }
        let closed = !m.stream && face.closed;
        let pin = !m.stream && face.pinned && (!closed || end - start >= 110);
        let flags = i32::from(closed) + i32::from(pin);
        // The text was already redacted on ingest. Move the time onto the
        // title line only when it will leave enough space for a useful name.
        let detail = activity.map(|text| {
            let Some((stamp, body)) = text.split_once(" · ") else { return text };
            if stamp.len() != 5 || stamp.as_bytes()[2] != b':' {
                return text;
            }
            let width = p.label_width(stamp, SMALL, th);
            if end - start - flags * 18 - width - 8 >= 86 * i32::from(crate::visual_system::text_scale()) / 100 {
                p.text(end - width, title_y, width, th, stamp, SMALL, t.soft, DT_RIGHT);
                end -= width + 8;
            }
            body
        });
        for (enabled, glyph) in [(closed, "\u{e72e}"), (pin, "\u{e718}")] {
            if enabled {
                end -= 18;
                p.text(end + 2, title_y, 16, th, glyph, TINY_ICON, if active { t.accent } else { t.soft }, DT_CENTER);
            }
        }
        p.text(
            start,
            title_y,
            end - start,
            th,
            if m.stream { "Тема" } else { &topic.name },
            if compact || w < 212 { BOLD } else if active || topic.unread > 0 && !m.stream { NAME } else { BODY },
            t.ink,
            0,
        );
        if let Some(text) = detail {
            p.text(start, py, detail_end - start, ph, text, SMALL, if active { t.secondary } else { t.soft }, 0);
        }
        y += row_h;
    }
    let hint = if c.forum.loading {
        "Загрузка тем…"
    } else if c.forum.next.is_some() {
        "Загрузить ещё темы"
    } else if list.is_empty() {
        "Темы не найдены"
    } else {
        ""
    };
    p.text(RAIL + 8, y, w - 16, 42, hint, SUB, t.soft, DT_CENTER);
}

#[cfg(test)]
mod sidebar_visual_tests {
    use super::*;
    use crate::{folders, sidebar_layout as sl};
    use serde_json::json;

    #[test]
    fn badge_caps_only_the_visible_label() {
        for (n, label) in [(1, "1"), (25, "25"), (99, "99"), (100, "99+"), (157, "99+"), (u32::MAX, "99+")] {
            assert_eq!(Count::new(n).text(), label);
        }
    }

    #[test]
    fn narrow_badges_and_actions_fit_native_fonts() {
        unsafe {
            let old = crate::visual_system::text_scale();
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            assert!(!dc.is_null());
            let mut violations = Vec::new();
            for dpi in [96, 120, 144, 192] {
                let mut g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
                g.side = 248;
                for percent in crate::visual_data::TEXT_SCALES {
                    crate::visual_system::set_text_scale(percent);
                    let fonts = Fonts::new(dpi);
                    let p = Pen { dc, g, fonts: &fonts, underlay: None };
                    let filter = sl::filter_unread(g)[2];
                    let archive = sl::chat_layout(g, sl::ARCHIVE_Y, sl::ARCHIVE_H, false).title[2];
                    for n in [1, 25, 99, 157] {
                        let badge = Count::new(n);
                        let width = badge.width(&p, 20);
                        let native = p.label_width(badge.text(), SMALL, 20);
                        assert!(native > 0 && width >= native + 8);
                        for (text, font, h, room) in [
                            ("Новые", SMALL, 20, filter - width - 10),
                            ("Архив", NAME, 24, archive - width - 6),
                            ("Поиск", BODY, 24, sl::search_field(g)[2]),
                            ("Личный", SMALL, 19, sl::account(g)[2] - 2),
                            ("Папки", SMALL, 20, sl::account(g)[2]),
                            ("загрузку чатов", BOLD, 23, g.side - sl::RAIL - 24),
                            ("Невидимка", SMALL, 17, 104),
                            ("С отметкой", SMALL, 17, 104),
                        ] {
                            let used = p.label_width(text, font, h);
                            if used > room {
                                violations.push((dpi, percent, n, text, used, room));
                            }
                        }
                    }
                }
            }
            DeleteDC(dc);
            crate::visual_system::set_text_scale(old);
            assert!(violations.is_empty(), "{violations:?}");
        }
    }

    fn forum_fixture() -> Model {
        let mut m = Model::login("Тестовый профиль команды", false, 0);
        m.ready = true;
        m.connected = true;
        m.me = 22;
        let names = ["Работа","Личные","Группы","Семья","Учёба","Коты","Проекты","Игры","Поездки","Новости","Афиша","Каналы"];
        m.handle(&json!({"@type":"updateChatFolders","chat_folders":(1..=names.len()).map(|id|json!({
            "id":id,"name":{"text":{"text":names[id-1]}},
            "icon":{"name":match id{1=>"Work",2=>"Private",3=>"Groups",4=>"Home",5=>"Study",6=>"Cat",7=>"Custom",8=>"Game",9=>"Travel",_=>"Channels"}}
        })).collect::<Vec<_>>()}));
        for (id, n) in [(0, 157), (1, 25), (2, 99), (3, 1), (-1, 157)] {
            m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":folders::list(id),"total_count":257,"unread_count":n}));
        }
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":702,"is_forum":true,"status":{"@type":"chatMemberStatusMember"}}}));
        m.handle(&json!({"@type":"chat","id":-702,"title":"Студия · Чат разработки и поддержки клиентов",
            "type":{"@type":"chatTypeSupergroup","supergroup_id":702,"is_channel":false},"has_protected_content":false,
            "positions":[{"list":folders::list(0),"order":"1000"}],"unread_count":157,
            "last_message":{"id":200,"chat_id":-702,"date":1797931800,"topic_id":crate::topics::target(1),
                "sender_id":{"@type":"messageSenderUser","user_id":81},"can_be_saved":true,
                "content":{"@type":"messageText","text":{"text":"Готово, смотрим новый интерфейс."}}}}));
        let topics = [
            (1, "Разработка", 157, "Готово, смотрим новый интерфейс.", 0x74c898),
            (2, "Дизайн сайта", 25, "Собрали прототип", 0xf4bc70),
            (3, "Вопросы по API", 99, "Документация готова", 0x77b3f7),
            (4, "Фотографии 📷", 0, "Буду у моста в семь", 0xa999ec),
            (5, "Релизы и обратная связь", 2, "Новая версия доступна", 0xea8b82),
            (6, "Беседка", 0, "Встретимся завтра!", 0x73cdd6),
        ];
        m.handle(&json!({"@type":"forumTopics","@extra":{"op":"topics","chat":-702,"offset":[0,0,0]},
            "topics":topics.into_iter().map(|(id,name,n,text,color)|json!({
                "info":{"chat_id":-702,"forum_topic_id":id,"name":name,"is_general":id==1,"is_hidden":false,
                    "is_closed":id==1,"icon":{"color":color}},
                "is_pinned":id==1,"order":(100-id).to_string(),"unread_count":n,
                "last_message":{"@type":"message","id":201-id,"date":1797931800-(id-1)*240,"chat_id":-702,
                    "topic_id":crate::topics::target(id),"can_be_saved":true,"content":{"@type":"messageText","text":{"text":text}}}
            })).collect::<Vec<_>>()}));
        m.users.insert(81, "Катя Лукина".into());
        m.bot_users.insert(804);
        for (index, (id, title, text, n)) in [
            (-703_i64, "Городской гид", "Утро на набережной", 25),
            (800, "Аня Соколова", "Встретимся у моста в семь?", 0),
            (801, "Лёша Ким", "Вид из окна студии", 1),
            (-704, "Редакция журнала", "Печатаем обложку в пятницу", 99),
            (802, "Женя Зуева 👩🏽‍💻", "Отправляю финальные правки", 0),
            (-705, "Научный журнал", "Запись лекции уже доступна", 158),
            (22, "Избранное", "Адрес мастерской на субботу", 0),
            (803, "Паша Орлов", "Возьму плёнку с собой", 0),
            (804, "Погода", "Облачно, к вечеру небольшой снег", 0),
            (805, "Илья Ветров", "Спасибо за помощь!", 0),
            (-706, "Велоклуб 🚲", "Собираемся у фонтана", 0),
            (806, "Лера Ким", "", 0),
            (807, "Кира Володина", "Доехала, всё хорошо", 1),
        ].into_iter().enumerate() {
            let kind = if id < 0 {
                json!({"@type":"chatTypeSupergroup","supergroup_id":-id,"is_channel":matches!(id,-703|-705)})
            } else {
                json!({"@type":"chatTypePrivate","user_id":id})
            };
            let out = matches!(id, 800 | 802 | 803 | 22 | -706);
            let mut last = json!({"@type":"message","id":220,"chat_id":id,"is_outgoing":out,
                "date":1797931800-index as i64*540-60,"can_be_saved":true,
                "sender_id":{"@type":"messageSenderUser","user_id":if out {22} else if id<0 {81} else {id}},
                "content":{"@type":"messageText","text":{"text":text}}});
            if id == 803 {
                last["sending_state"] = json!({"@type":"messageSendingStatePending"});
            } else if id == -705 {
                last["content"] = json!({"@type":"messageRichMessage","message":{"is_full":true,"blocks":[
                    {"@type":"pageBlockSectionHeading","text":{"@type":"richTextPlain","text":"Афиша открытых лекций"}},
                    {"@type":"pageBlockTable","caption":{"@type":"richTextPlain","text":"Залы и время"}}
                ]}});
            } else if text.is_empty() {
                last = serde_json::Value::Null;
            }
            m.handle(&json!({"@type":"chat","id":id,"title":title,"type":kind,
                "has_protected_content":false,"positions":[{"list":folders::list(0),"order":(900-index).to_string(),"is_pinned":id==800}],
                "last_read_outbox_message_id":if id==800 {220} else {0},
                "unread_count":n,"unread_mention_count":i32::from(id==-704),"unread_reaction_count":i32::from(id==805),
                "is_marked_as_unread":id==806,"last_message":last}));
            let chat = &mut m.chats[m.ids[&id]];
            chat.verified = matches!(id, -703 | 804);
        }
        for (id, title) in [(910, "Мастерская"), (911, "Киноклуб")] {
            m.handle(&json!({"@type":"chat","id":id,"title":title,"type":{"@type":"chatTypePrivate","user_id":id},
                "has_protected_content":false,"positions":[{"list":folders::list(-1),"order":(960-id).to_string()}]}));
        }
        m.sort_live();
        let i = m.ids[&-702];
        m.choose(i, String::new());
        m.users.insert(22, "Мария Белова".into());
        m.chats[i].send_as = json!({"@type":"messageSenderUser","user_id":22});
        m.chats[i].forum.active = 1;
        m
    }

    #[test]
    fn two_line_baselines_and_title_marks_fit_native_metrics() {
        unsafe {
            let old_scale = crate::visual_system::text_scale();
            let old_density = crate::visual_system::compact_density();
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            assert!(!dc.is_null());
            for dpi in [96, 120, 144, 192] {
                for percent in crate::visual_data::TEXT_SCALES {
                    crate::visual_system::set_text_scale(percent);
                    let fonts = Fonts::new(dpi);
                    let mut g = Geo::from_pixels(scale(1100, dpi), scale(725, dpi), dpi);
                    let p = Pen { dc, g, fonts: &fonts, underlay: None };
                    let badge = Count::new(u32::MAX);
                    let (icon, counter) = folder_marks([4, 46, 64, 48], badge.width(&p, 18));
                    assert!(icon[0] >= 4 && icon[0] + icon[2] + 3 <= counter[0]);
                    assert!(counter[0] + counter[2] <= 68);
                    let badge_w = badge.width(&p, 20);
                    for compact in [false, true] {
                        crate::visual_system::set_compact_density(compact);
                        let h = chat_row_height();
                        for side in [248, 284, 308, 350, 410, 600] {
                            g.side = side;
                            let normal = sl::chat_layout(g, TOP, h, true);
                            let [px, py, pw, ph] = normal.preview;
                            let [x, y, _, th] = normal.title;
                            assert_eq!((x, y + th), (px, py));
                            assert!(y > TOP && py + ph < TOP + h && ph >= 20);
                            assert!(pw - badge_w - 6 >= 60);
                            let archive = sl::chat_layout(g, sl::ARCHIVE_Y, sl::ARCHIVE_H, false);
                            assert_eq!(archive.title[0], x, "archive and conversations must align");
                            for flags in 0..16 {
                                for state in [None, Some(Delivery::Sent), Some(Delivery::Read), Some(Delivery::Failed)] {
                                    let mut marks = TitleMarks {
                                        source: (flags & 1 != 0).then_some("Channels"),
                                        verified: flags & 2 != 0,
                                        muted: flags & 4 != 0,
                                        emoji: (flags & 8 != 0).then_some(EmojiStatus { id: 8, until: 0 }),
                                        delivery: state,
                                    };
                                    let (bounds, title_w, time) = marks.arrange(normal, false, normal.right);
                                    assert!(title_w >= 48);
                                    assert_eq!(marks.before() + title_w + marks.after(), bounds[2]);
                                    let next = x + bounds[2] + marks.receipt_width();
                                    if let Some([tx, ty, tw, _]) = time {
                                        assert!(next + 8 <= tx);
                                        assert_eq!((ty, tx + tw), (y, normal.right));
                                        assert!(p.label_width("23:58", SMALL, th) <= tw,
                                            "time at {dpi} DPI, {percent}%");
                                    } else {
                                        assert!(next <= normal.right);
                                    }
                                }
                            }
                            let blank = sl::chat_layout(g, TOP, h, false);
                            let mut marks = TitleMarks {
                                source: Some("Groups"), verified: true, muted: true, delivery: None,
                                emoji: Some(EmojiStatus { id: 8, until: 0 }),
                            };
                            let (bounds, name_w, _) = marks.arrange(blank, true, blank.right - badge_w - 6);
                            assert!(name_w >= 40 && bounds[0] + bounds[2] + badge_w + 6 <= blank.right);
                            assert_eq!(bounds[1] + bounds[3] / 2, TOP + h / 2);
                        }
                    }
                }
            }
            DeleteDC(dc);
            crate::visual_system::set_text_scale(old_scale);
            crate::visual_system::set_compact_density(old_density);
        }
    }

    #[test]
    fn sidebar_metadata_is_bound_to_the_actual_last_message() {
        let mut m = forum_fixture();
        let c = &m.chats[m.active];
        assert_eq!(source_mark(&m, c), Some("Groups"));
        assert_eq!(preview_author(&m, c, last_message(c)), Some("Катя"));
        assert_eq!(m.sidebar_message_topic(m.active, last_message(c)).map(|t| t.id), Some(1));
        let channel = m.ids[&-703];
        assert!(sl::chat_label(&m, channel).contains("подтверждено"));
        assert_eq!(source_mark(&m, &m.chats[channel]), Some("Channels"));
        assert_eq!(source_mark(&m, &m.chats[m.ids[&804]]), Some("Bots"));
        let read = m.ids[&800];
        assert_eq!(delivery(&m, &m.chats[read]), Some(Delivery::Read));
        assert!(sl::chat_label(&m, read).contains("закреплён"));
        assert_eq!(delivery(&m, &m.chats[m.ids[&802]]), Some(Delivery::Sent));
        assert_eq!(delivery(&m, &m.chats[m.ids[&803]]), Some(Delivery::Pending));
        m.chats[read].server_last_message += 1;
        assert!(delivery(&m, &m.chats[read]).is_none());
        m.stream = true;
        assert_eq!(sl::chat_label(&m, channel), "Чат");
        assert!(source_mark(&m, &m.chats[channel]).is_none());
        assert!(delivery(&m, &m.chats[m.ids[&802]]).is_none());
        let c = &m.chats[m.active];
        assert!(preview_author(&m, c, last_message(c)).is_none());
        assert!(m.sidebar_message_topic(m.active, last_message(c)).is_none());
    }

    #[test]
    fn scope_sender_and_chat_labels_obey_stream_mask() {
        let mut m = forum_fixture();
        let i = m.active;
        assert_eq!(scope_name(&m), Some("Разработка"));
        assert_eq!(sender_name(&m), Some("Мария Белова"));
        let spoken = sl::chat_label(&m, i);
        assert!(spoken.contains("закрыта, закреплена"));
        assert!(spoken.contains("157"));
        m.stream = true;
        assert_eq!(sl::chat_label(&m, i), "Чат");
        assert_eq!(scope_name(&m), Some("Тема"));
        assert_eq!(sender_name(&m), Some("Профиль"));
        assert!(sl::chat_time(&m, i).is_empty());
        m.chats[i].forum.scope = Some(crate::group_data::Scope {
            chat: -702,
            id: 12,
            saved: false,
            title: "Скрытая ветка".into(),
            origin_chat: 0,
            origin_message: 0,
        });
        assert_eq!(scope_name(&m), Some("Обсуждение"));
        m.stream = false;
        assert_eq!(scope_name(&m), Some("Скрытая ветка"));
    }

    // Encode bundled art only in the synthetic TDLib fixture. The production
    // renderer receives the same sticker file metadata as for a real document.
    fn status_image(key: &str) -> std::sync::Arc<crate::paste::Temporary> {
        use crate::emoji_art_data::{lookup, MAX_SIDE};
        let mut pixels = [0u32; MAX_SIDE * MAX_SIDE];
        let d = lookup(key).unwrap().decode(&mut pixels, MAX_SIDE).unwrap();
        let mut dib = vec![0u8; 56];
        dib[0] = 56;
        dib[4] = d as u8;
        dib[8] = d as u8;
        dib[12] = 1;
        dib[14] = 32;
        dib[16] = 3;
        for i in [42, 45, 48, 55] { dib[i] = 255; }
        for row in pixels.chunks_exact(MAX_SIDE).take(d).rev() {
            for px in &row[..d] {
                let mut rgba = px.to_le_bytes();
                let a = u32::from(rgba[3]);
                if a > 0 {
                    for channel in &mut rgba[..3] {
                        *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
                    }
                }
                dib.extend_from_slice(&rgba);
            }
        }
        crate::paste::snapshot(&dib, false).unwrap()
    }

    #[test]
    #[ignore = "isolated native window with a synthetic in-memory TDLib session"]
    fn native_account_and_visible_status_requests() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, IsWindowVisible};
        unsafe {
            let _apartment = crate::accessibility::Apartment::new();
            let _graphics = crate::rich_layout::ThreadGraphics;
            let a = crate::create().unwrap();
            assert_eq!(IsWindowVisible(a.hwnd), 0);
            a.reset_model("Тест", false, false);
            let (session, commands, _events) = crate::network::memory_session();
            a.session.replace(Some(session));
            a.resume.borrow_mut().loaded = true;
            let mut opts = a.preferences.get();
            opts.avatars = false;
            opts.build_quiet = true;
            opts.resource_profile = 3;
            opts.thumbnails = false;
            a.preferences.set(opts);
            let mut m = Model::login("Тест", false, 0);
            m.ready = true;
            m.me = 91;
            m.stream = true;
            m.observe_user_identity(&json!({"id":91,"first_name":"Тест",
                "profile_photo":{"small":{"id":8700,"size":4096}}}));
            a.model.replace(m);
            a.relayout();
            let paint = || crate::offscreen(&a, |_, _, _| {});
            let requests = || commands.try_iter().filter(|v| {
                matches!(v["@type"].as_str(), Some("downloadFile" | "getCustomEmojiStickers"))
            }).collect::<Vec<_>>();
            paint();
            assert!(requests().is_empty(), "stream mode hides the owner");
            a.model.borrow_mut().stream = false;
            paint();
            paint();
            let sent = requests();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["file_id"], 8700);
            assert!(sent[0]["limit"].as_i64().is_some_and(|n| n > 0 && n <= 2 * 1024 * 1024));
            {
                let mut m = a.model.borrow_mut();
                for id in 1..=80 {
                    let mut raw = json!({"@type":"chat","id":id,"title":"Контакт",
                        "type":{"@type":"chatTypePrivate","user_id":id},
                        "positions":[{"list":folders::list(0),"order":(1000-id).to_string()}]});
                    if matches!(id, 1 | 2 | 70) {
                        raw["emoji_status"] = json!({"@type":"emojiStatus",
                            "custom_emoji_id":if id==70 {"7777"} else {"5555"}});
                    }
                    m.handle(&raw);
                }
                m.sort_live();
                m.active = m.ids[&1];
            }
            paint();
            assert!(requests().is_empty(), "disabled thumbnail policy");
            opts.build_quiet = false;
            opts.resource_profile = 0;
            opts.thumbnails = true;
            a.preferences.set(opts);
            a.model.borrow_mut().stream = true;
            paint();
            assert!(requests().is_empty());
            a.model.borrow_mut().stream = false;
            paint();
            paint();
            let sent = requests();
            assert_eq!(sent.len(), 1, "two visible peers and header share the same request");
            assert_eq!(sent[0]["custom_emoji_ids"], json!(["5555"]));
            a.model.borrow_mut().first = 68;
            paint();
            let sent = requests();
            assert_eq!(sent.len(), 1, "offscreen statuses are not prefetched");
            assert_eq!(sent[0]["custom_emoji_ids"], json!(["7777"]));
            a.session.take();
            DestroyWindow(a.hwnd);
        }
    }

    #[test]
    #[ignore = "explicit hidden native sidebar fixture with isolated profile storage"]
    fn native_sidebar_layout_and_privacy() {
        use windows_sys::Win32::{
            Foundation::RECT,
            UI::{
                HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
                WindowsAndMessaging::*,
            },
        };
        unsafe {
            let _apartment = crate::accessibility::Apartment::new();
            let _graphics = crate::rich_layout::ThreadGraphics;
            let a = crate::create().unwrap();
            assert_eq!(IsWindowVisible(a.hwnd), 0);
            let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
            a.reset_model("Тестовый профиль", false, false);
            let mut inbox = forum_fixture();
            for id in [-703, 801] {
                let i = inbox.ids[&id];
                crate::chat_preview::sample(&mut inbox.chats[i], id == -703);
            }
            let owner = inbox.chats[inbox.ids[&-703]].recent.last().unwrap().data.attachment
                .as_ref().unwrap().file.clone();
            inbox.user_photos.insert(inbox.me, owner.clone());
            let images = [status_image("📷"), status_image("🌷")];
            for (chat, id, art) in [(-703, 67101, &images[0]), (800, 67102, &images[1])] {
                inbox.handle(&json!({"@type":"updateChatEmojiStatus","chat_id":chat,
                    "emoji_status":{"@type":"emojiStatus","expiration_date":0,
                        "type":{"@type":"emojiStatusTypeCustomEmoji","custom_emoji_id":id.to_string()}}}));
                assert!(a.picker_event(&json!({"@type":"stickers","@extra":{"op":"custom_emoji","id":id.to_string()},
                    "stickers":[{"format":{"@type":"stickerFormatWebp"},
                        "full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":id.to_string()},
                        "sticker":{"id":id,"local":{"is_downloading_completed":true,"path":art.0}}}]})));
            }
            for id in 1001..=1100 {
                inbox.handle(&json!({"@type":"chat","id":id,"title":"Остальные чаты","type":{"@type":"chatTypePrivate","user_id":id},
                    "has_protected_content":false,"positions":[{"list":folders::list(0),"order":(1200-id).to_string()}],
                    "unread_count":1}));
            }
            inbox.sort_live();
            assert!(inbox.unread_count() > 99);
            a.model.replace(inbox);
            {
                let mut r = a.resume.borrow_mut();
                r.loaded = true;
                r.ghost = true;
                assert!(r.notices.set_mode(-705, 2));
            }
            a.account_event(&json!({"@type":"updateConnectionState","state":{"@type":"connectionStateReady"}}));
            let size = |width, height, side, percent, theme, compact| {
                let mut opts = a.preferences.get();
                opts.sidebar_width = side;
                opts.text_scale = percent;
                opts.compact_density = compact;
                opts.theme = theme;
                opts.resource_profile = 0;
                opts.build_quiet = false;
                opts.thumbnails = true;
                if side == 248 {
                    use crate::hotkey_data::{Action, ALT, CTRL, SHIFT};
                    opts.hotkeys.0[Action::Palette as usize] = CTRL | ALT | SHIFT | u16::from(b'K');
                } else {
                    opts.hotkeys = Default::default();
                }
                a.preferences.set(opts);
                crate::visual_system::refresh(theme);
                a.update_fonts();
                let mut r = RECT { left: 0, top: 0, right: scale(width, dpi), bottom: scale(height, dpi) };
                AdjustWindowRectExForDpi(&mut r, crate::STYLE, 0, 0, dpi as u32);
                SetWindowPos(
                    a.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                a.relayout();
            };
            for (width, height, side, percent, theme, compact, tag) in [
                (710, 465, 248, 100, 1, false, "narrow"),
                (710, 465, 248, 130, 2, false, "narrow-light"),
                (710, 465, 308, 130, 1, true, "compact"),
                (710, 465, 350, 130, 1, false, "wide-sidebar"),
                (1100, 725, 0, 100, 1, false, "desktop"),
                (1100, 725, 0, 100, 2, true, "desktop-compact-light"),
                (1440, 900, 0, 130, 2, false, "desktop-light"),
            ] {
                size(width, height, side, percent, theme, compact);
                a.nav.open.set(false);
                // Render once to enqueue the local fixture tiles. Wait only
                // in the native test, so every capture shows decoded images.
                crate::offscreen(&a, |_, _, _| {});
                let start = std::time::Instant::now();
                loop {
                    let mut files = a.files.borrow_mut();
                    files.pictures.drain();
                    let [pending, _, _, loaded, _] = files.pictures.bench_counts();
                    if pending == 0 {
                        assert!(loaded >= if tag == "desktop" { 3 } else { 2 }, "sidebar tiles: {tag}");
                        break;
                    }
                    assert!(start.elapsed().as_secs() < 5, "local sidebar previews did not settle");
                    drop(files);
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                if tag == "desktop" {
                    // The decoded album must actually be visible next to the
                    // preview. Its two synthetic skies have distinct colours.
                    crate::offscreen(&a, |dc, _, _| {
                        let g = a.geo.get();
                        let m = a.model.borrow();
                        let n = m.filtered().skip(m.first).position(|i| i == m.ids[&-703]).unwrap();
                        let h = chat_row_height();
                        let y = m.chat_list_top() + n as i32 * h;
                        let [x, py, ..] = sl::chat_layout(g, y, h, true).preview;
                        let sky = |dx| GetPixel(dc, g.s(x + dx), g.s(py + 4));
                        assert_ne!(sky(9), rgb(super::theme().base));
                        assert_ne!(sky(30), rgb(super::theme().base));
                        assert_ne!(sky(9), sky(30));
                        let [x, y, w, _] = sl::account(g);
                        let owner_sky = GetPixel(dc, g.s(x + w / 2), g.s(y + 8));
                        assert_ne!(owner_sky, 0xffffffff);
                        assert!(owner_sky >> 16 > 210 && owner_sky & 255 > 130, "own photo absent");
                        let fonts = a.fonts.borrow();
                        let p = Pen { dc, g, fonts: &fonts, underlay: None };
                        for id in [-703, 800] {
                            let i = m.ids[&id];
                            let n = m.filtered().skip(m.first).position(|k| k == i).unwrap();
                            let y = m.chat_list_top() + n as i32 * h;
                            let row = chat_title(&p, &a, &m, i, sl::chat_layout(g, y, h, true));
                            assert!(row.marks.emoji.is_some());
                            let [x, y, _, h] = row.bounds;
                            let left = x + row.marks.before() + p.label_width(&m.chats[i].name, NAME, h)
                                .min(row.name_width) + 4 + 18 * i32::from(row.marks.verified);
                            assert_ne!(GetPixel(dc, g.s(left + 9), g.s(y + h / 2)), rgb(super::theme().base),
                                "status image absent for {id}");
                        }
                    });
                }
                crate::check::frame(&a, &format!("sidebar-design-{tag}"));
                let g = a.geo.get();
                if side == 248 {
                    assert_eq!(sl::search_clear(g)[2], 36);
                    assert!(sl::short_search(g, false));
                }
                let row = sl::chat_layout(g, TOP, chat_row_height(), true);
                let [x, y, _, _] = row.title;
                let tip = sl::detail(&a, x + 4, y + 12, None).expect("long chat name");
                assert!(tip.1.contains("Студия · Чат разработки"));
                assert!(tip.1.contains(':'));
                assert!(sl::detail(&a, x, y + 12, Some("chat:fixture")).is_some());
                let profile = sl::account_label(&a, &a.model.borrow());
                assert!(profile.contains("Тестовый профиль команды") && profile.contains("Личный профиль"));
                assert_eq!(reading_mode(&a, &a.model.borrow(), true), Some("Невидимка"));
                a.nav.open.set(true);
                crate::check::frame(&a, &format!("sidebar-topics-{tag}"));
                a.nav.open.set(false);
                if matches!(tag, "narrow-light" | "desktop") {
                    crate::find::design_fixture(&a, tag);
                }
            }
            size(710, 465, 248, 130, 1, false);
            a.resume.borrow_mut().overrides.insert(-702, false);
            assert_eq!(reading_mode(&a, &a.model.borrow(), true), Some("С отметкой"));
            a.model.borrow_mut().stream = true;
            a.nav.open.set(true);
            crate::check::frame(&a, "sidebar-design-stream");
            let label = header_label(&a, &a.model.borrow());
            for private in ["Студия", "Разработка", "Мария", "Белова"] {
                assert!(!label.contains(private));
            }
            assert!(!sl::account_label(&a, &a.model.borrow()).contains("Тестовый профиль"));
            a.nav.open.set(false);
            crate::check::frame(&a, "sidebar-design-stream-list");
            assert!(sl::detail(&a, sl::RAIL + 70, TOP + 12, Some("chat:fixture")).is_none());
            {
                let mut m = a.model.borrow_mut();
                m.stream = false;
                m.connected = false;
                m.folders.active = -1;
                m.handle(&json!({"@type":"chat","id":901,"title":"Архив проектов","type":{"@type":"chatTypePrivate","user_id":901},
                    "has_protected_content":false,"positions":[{"list":folders::list(-1),"order":"100"}]}));
                m.sort_live();
                let (folder, token) = m.folders.begin_load(false, std::time::Instant::now()).unwrap();
                m.folders.finish_load(folder, token, folders::LoadState::Failed);
            }
            crate::check::frame(&a, "sidebar-design-retry");
            let mut contact = forum_fixture();
            contact.user_photos.insert(contact.me, owner);
            contact.handle(&json!({"@type":"updateUser","user":{"id":800,"first_name":"Аня","last_name":"Соколова",
                "emoji_status":{"@type":"emojiStatus","custom_emoji_id":"67102"}}}));
            let i = contact.ids[&800];
            contact.choose(i, String::new());
            contact.chats[i].name = "Аня Соколова".into();
            contact.chats[i].letters = "АС".into();
            a.model.replace(contact);
            size(710, 465, 350, 130, 2, false);
            assert_eq!(reading_mode(&a, &a.model.borrow(), false), Some("Невидимка"));
            crate::check::frame(&a, "sidebar-design-contact-light");
            assert_eq!(IsWindowVisible(a.hwnd), 0);
            a.files.borrow_mut().pictures.clear();
            DestroyWindow(a.hwnd);
        }
    }
}
