use crate::{gdi::*, model::*, App};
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
    if let Some(photo) = c.photo.as_ref().filter(|_| a.preferences.get().effective_avatars()) {
        if a.avatar_preview(p, photo, [x, y, d, d]) {
            return;
        }
    }
    let index = c.real.as_ref().map_or(i, |d| d.id.unsigned_abs() as usize);
    p.pill(x, y, d, d, d / 2, COLORS[index % COLORS.len()], bg);
    let font = if d <= 36 && crate::visual_system::text_scale() > 110 { SMALL } else { BOLD };
    p.text(x, y, d, d, &c.letters, font, t.ink, DT_CENTER);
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
        let (fill, ink) = if accent { (t.accent, t.on_accent) } else { (t.hover, t.ink) };
        p.pill(x, y, w, h, h / 2, fill, bg);
        p.text(x, y, w, h, self.text(), SMALL, ink, DT_CENTER);
        x
    }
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
                    "Custom",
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
                let cx = x + (w - 30) / 2;
                p.pill(x, y, w, h, 16, t.field, t.rail);
                p.pill(cx, y + 5, 30, 30, 15, t.picked, t.field);
                if m.stream {
                    p.text(cx, y + 5, 30, 30, "\u{e72e}", TINY_ICON, t.accent, DT_CENTER);
                } else {
                    p.text(cx, y + 5, 30, 30, &crate::live::initials(item.title), SMALL, t.ink, DT_CENTER);
                }
                p.pill(cx + 22, y + 26, 12, 12, 6, t.field, t.field);
                p.pill(cx + 24, y + 28, 8, 8, 4, color, t.field);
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
                let mut end = x + w;
                if !m.stream {
                    if let Some(n) = m.folders.unread_chats(id).filter(|n| *n > 0) {
                        end = Count::new(n).draw(p, [x + w - 2, y + 14, 20], t, bg, item.selected);
                    }
                }
                // Keep one optical size. Move the icon from the centre only
                // as far as the actual unread label requires.
                let d = 24;
                let left = (x + (w - d) / 2).min(end - d - 2).max(x + 2);
                crate::folder_icons::draw(
                    p,
                    icon_name,
                    [left, y + (28 - d) / 2, d, d],
                    ink,
                    bg,
                    item.selected,
                );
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
    p.text(sl::RAIL + 10, sl::SEARCH_Y, 28, sl::SEARCH_H, "\u{e721}", TINY_ICON, t.secondary, DT_CENTER);
    let [x, y, w, h] = sl::search_clear(g);
    if !sl::search_empty(app, m) {
        p.text(x, y, w, h, "\u{e711}", TINY_ICON, t.ink, DT_CENTER);
    } else if sl::search_command(app, m) {
        if w > 40 {
            let hint = app.shortcut_label(crate::hotkey_data::Action::Palette);
            if !hint.is_empty() && p.label_width(&hint, SMALL, h) <= w - 12 {
                p.text(x, y, w - 6, h, &hint, SMALL, t.soft, DT_CENTER);
                return;
            }
        }
        p.text(x, y, w, h, "\u{e765}", TINY_ICON, t.secondary, DT_CENTER);
    }
}

unsafe fn filters(p: &Pen, m: &Model, t: &Theme) {
    use crate::sidebar_layout as sl;
    let g = p.g;
    if RectVisible(p.dc, &g.rect(sl::RAIL, sl::FILTER_Y, g.side - sl::RAIL, sl::FILTER_H)) == 0 {
        return;
    }
    let unread = m.unread_count();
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
        let (font, tw) = if measured <= room { (SUB, measured) } else { (SMALL, p.label_width(name, SMALL, 20)) };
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
            n.draw(p, [left + tw + bw, y + h / 2, 20], t, bg, active);
        }
    }
}

unsafe fn archive(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::sidebar_layout as sl;
    let [x, y, w, h] = sl::archive(p.g);
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    if !m.ready || m.bot || m.demo {
        p.text(x + 8, y, w - 16, h, if m.demo { "Чаты" } else { "Диалоги" }, NAME, t.ink, 0);
        return;
    }
    let active = m.folders.active == -1;
    let bg = if active { t.picked } else { t.base };
    if active {
        p.pill(x, y, w, h, 16, bg, t.base);
    }
    let layout = sl::chat_layout(p.g, y, h, false, false);
    let [ax, ay, d] = layout.avatar;
    let [tx, ty, tw, th] = layout.title;
    p.pill(ax, ay, d, d, d / 2, if active { t.base } else { t.field }, bg);
    p.text(ax, ay, d, d, if active { "\u{e72b}" } else { "\u{e7b8}" }, ICON, t.accent, DT_CENTER);
    let mut end = layout.right;
    let summary = {
        let resume = app.resume.borrow();
        m.folders.archive_summary(&m.chats, m.stream, |id| !resume.dev_archive.policy.access_revoked(id))
    };
    if let Some(n) = summary.unread_chats.filter(|n| *n > 0 && !active) {
        end = Count::new(n).draw(p, [end, ty + th / 2, 20], t, bg, false) - 6;
    }
    let title = if !active {
        "Архив"
    } else if p.label_width("Назад из архива", NAME, th) <= end - tx {
        "Назад из архива"
    } else {
        "Назад"
    };
    p.text(tx, ty, end - tx, th, title, NAME, t.ink, 0);
    let detail = if m.stream {
        if active {
            "Из архива".into()
        } else {
            "Скрыто".into()
        }
    } else if active {
        m.folders.archive_back_title().into()
    } else {
        let mut count = summary.count_label(false).unwrap_or_default();
        let used = p.label_width(&count, SUB, 22);
        if used > tw {
            count = summary.count_label(true).unwrap_or_default();
        }
        if tw - used >= 64 && !summary.preview.is_empty() {
            for name in &summary.preview {
                if !count.is_empty() {
                    count.push_str(if count.contains('·') { ", " } else { " · " });
                }
                count.push_str(&crate::notice_data::safe_text(name, 40));
                if count.len() > 128 {
                    break;
                }
            }
        }
        if count.is_empty() {
            if summary.loading {
                "Загрузка…".into()
            } else if summary.failed {
                "Открыть архив".into()
            } else {
                "Чаты в архиве".into()
            }
        } else {
            count
        }
    };
    p.text(tx, ty + 24, tw, 22, &detail, SUB, t.secondary, 0);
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
    let (glyph, font) = if topic.general {
        ("#", if d > 20 { NAME } else { SMALL })
    } else {
        ("\u{e8bd}", if d > 20 { ICON } else { TINY_ICON })
    };
    let ink = if topic.color.is_some() { crate::visual_system::on_accent(color) } else { t.accent };
    p.text(x, y, d, d, glyph, font, ink, DT_CENTER);
}
unsafe fn topic_flags(
    p: &Pen,
    topic: crate::topics::SidebarTopic<'_>,
    mut end: i32,
    y: i32,
    h: i32,
    color: u32,
) -> i32 {
    for (enabled, glyph) in [(topic.closed, "\u{e72e}"), (topic.pinned, "\u{e718}")] {
        if enabled {
            end -= 16;
            p.text(end, y, 16, h, glyph, TINY_ICON, color, DT_CENTER);
        }
    }
    end
}

unsafe fn chat_topics(
    p: &Pen,
    app: &App,
    t: &Theme,
    topics: &[Option<crate::topics::SidebarTopic<'_>>; crate::topics::SIDEBAR_TOPIC_LIMIT],
    mut x: i32,
    end: i32,
    y: i32,
    bg: u32,
) {
    for topic in topics.iter().flatten().copied() {
        let flags = (i32::from(topic.closed) + i32::from(topic.pinned)) * 16;
        let available = end - x;
        if available < 34 + flags {
            break;
        }
        let gap = if flags > 0 { 5 } else { 0 };
        let width = (22 + p.label_width(topic.name, SMALL, 18) + gap + flags).min(168).min(available);
        topic_icon(p, app, t, topic, [x, y + 1, 16], bg, false);
        let text_end = topic_flags(p, topic, x + width, y, 18, t.secondary);
        p.text(x + 20, y, text_end - x - 20 - gap, 18, topic.name, SMALL, t.secondary, 0);
        x += width + 8;
    }
}

pub(crate) unsafe fn empty_chat_title(p: &Pen, c: &Chat, [x, _, w, h]: [i32; 4], y: i32, row_h: i32) -> [i32; 4] {
    let reserve = if c.unread > 0 {
        Count::new(c.unread).width(p, 20) + 6
    } else if c.marked {
        18
    } else {
        0
    };
    [x, y + (row_h - h) / 2, (w - reserve).max(1), h]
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
        p.pill(sl::RAIL + 6, y + 1, w - 12, h - 2, 14, bg, t.base);
    }
    let previews = m.sidebar_topic_previews(i);
    let forum = previews.iter().any(Option::is_some);
    let time = sl::chat_time(m, i);
    let layout = sl::chat_layout(g, y, h, forum, !time.is_empty());
    let draft = if m.stream { None } else { app.contact_draft(m, i) };
    let conflict = !m.stream && c.real.as_ref().is_some_and(|d| app.resume.borrow().draft_sync.has_conflict(d.id));
    let single = sl::no_preview(m, i, forum) && draft.is_none() && !conflict;
    let [x, ty, tw, th] = if single { empty_chat_title(p, c, layout.title, y, h) } else { layout.title };
    avatar(p, app, m, i, layout.avatar, bg);
    if !m.stream {
        let kind = c.real.as_ref().map(|d| d.kind.as_str());
        let mark = match kind {
            Some("channel") => Some("\u{e789}"),
            Some("group") => Some("\u{e716}"),
            _ => None,
        };
        if let Some(glyph) = mark {
            let [ax, ay, d] = layout.avatar;
            p.pill(ax + d - 14, ay + d - 14, 18, 18, 9, bg, bg);
            p.text(ax + d - 14, ay + d - 14, 18, 18, glyph, TINY_ICON, t.secondary, DT_CENTER);
        }
    }
    let stacked = forum && h >= 56;
    p.text(x, ty, tw, th, if m.stream { "Чат" } else { &c.name }, NAME, t.ink, 0);
    if let Some([x, y, w, h]) = layout.time {
        p.text(x, y, w, h, time, SMALL, if active { t.ink } else { t.soft }, DT_RIGHT);
    }
    if stacked {
        chat_topics(p, app, t, &previews, x, layout.right, ty + if h < 60 { 18 } else { 21 }, bg);
    }
    let ph = if stacked && h < 60 { 20 } else { 22 };
    let py = if single {
        y + (h - ph) / 2
    } else if stacked {
        y + h - ph - 1
    } else {
        ty + 24
    };
    let mut end = layout.right;
    if c.unread > 0 {
        end = Count::new(c.unread).draw(p, [end, py + ph / 2, 20], t, bg, true) - 6;
    } else if c.marked {
        p.pill(end - 12, py + 5, 12, 12, 6, t.accent, bg);
        end -= 18;
    }
    if single {
        return;
    }
    if m.stream {
        p.text(x, py, end - x, ph, "••••••", SUB, t.soft, 0);
        return;
    }
    if c.events.any() {
        let events = c.events.caption();
        let ew = (p.label_width(&events, BOLD, ph) + 4).min(end - x);
        p.text(end - ew, py, ew, ph, &events, BOLD, t.accent, DT_CENTER);
        end -= ew + 4;
    }
    if forum && !stacked && draft.is_none() && !conflict && end - x >= 66 {
        chat_topics(p, app, t, &previews, x, end, py + (ph - 18) / 2, bg);
        return;
    }
    let (mine, text) = if let Some(d) = &c.real {
        (false, d.preview.as_str())
    } else {
        let (_, mine, text) = m.messages(i).next().unwrap_or_default();
        (mine, text)
    };
    let mut start = x;
    if mine && draft.is_none() && !conflict && end - x >= 64 {
        p.text(x, py, 16, 22, "\u{e72a}", TINY_ICON, t.accent, 0);
        start += 20;
    }
    let (text, color) = if conflict {
        ("Два черновика", 0xf5c479)
    } else if let Some(msg) = draft.as_deref() {
        (msg, t.accent)
    } else {
        (text, t.secondary)
    };
    p.text(start, py, end - start, ph, text, SUB, color, 0);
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
    let Some(span) = highlight.filter(|s| !s.is_empty() && s.end <= text.len()) else {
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

unsafe fn find_results(p: &Pen, m: &Model, t: &Theme) {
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
    let large = crate::visual_system::text_scale() >= 125;
    let narrow = w < if large { 286 } else { 242 };
    let line = if large { 22 } else { 19 };
    for (n, r) in f.rows.iter().skip(f.first).enumerate() {
        let y = top + n as i32 * h;
        if y >= g.h {
            break;
        }
        if RectVisible(p.dc, &g.rect(RAIL, y, w, h)) == 0 {
            continue;
        }
        let active = f.first + n == f.selected;
        if active {
            p.pill(RAIL + 6, y + 1, w - 12, h - 2, 14, t.picked, t.base)
        }
        let x = RAIL + 14;
        let width = w - 28;
        let title = if m.stream { "Результат" } else { r.display_title(m) };
        let body = if m.stream { "••••••" } else { &r.detail };
        if let Some(ctx) = r.context(m) {
            let ty = y + (h - line * if narrow { 4 } else { 3 }) / 2;
            let tw = if narrow { width } else { width - p.label_width(&ctx.stamp, SMALL, line) - 10 };
            p.text(x, ty, tw, line + 2, title, NAME, t.ink, 0);
            let dy = if narrow { ty + line + 1 } else { ty + 1 };
            p.text(x, dy, width, line, &ctx.stamp, SMALL, t.soft, if narrow { 0 } else { DT_RIGHT });
            let cy = dy + line;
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
                [x, cy + line, width, line],
                body,
                ctx.highlight.as_ref(),
                t,
                if active { t.picked } else { t.base },
            );
        } else {
            let ty = y + (h - 46) / 2;
            p.text(x, ty, width, 24, title, NAME, t.ink, 0);
            p.text(x, ty + 24, width, 22, body, SUB, t.secondary, 0);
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
        find_results(p, m, t);
        return;
    }
    filters(p, m, t);
    archive(p, m, t, app);
    p.fill(l + 12, TOP - 1, w - 24, 1, t.line);
    if RectVisible(p.dc, &g.rect(l, TOP, w, g.h - TOP)) == 0 {
        return;
    }
    let has_footer = m.ready && !m.bot && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed());
    let bottom = if has_footer { m.more_y(g.h) } else { g.h };
    let h = chat_row_height();
    let cap = ((bottom - TOP + h - 1) / h).max(1) as usize;
    m.sidebar_topic_interest(m.filtered().skip(m.first).take(cap));
    let visible = m.filtered().skip(m.first).take(cap);
    if sl::empty_query(m) {
        let label = if m.only_unread { "Нет новых" } else { "Нет совпадений" };
        p.text(l + 12, TOP + 5, w - 24, 24, label, BOLD, t.ink, 0);
        let location = format!("Папка · {}", m.folders.title());
        p.text(l + 12, TOP + 30, w - 24, 22, &location, SMALL, t.secondary, 0);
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
        p.text(l + 8, TOP + 22, w - 16, 28, message, SUB, t.soft, DT_CENTER);
    }
    for (n, i) in visible.enumerate() {
        chat_row(p, m, t, app, i, TOP + h * n as i32);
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
    if app.invisible(id) {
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
    let natural = if mode_w > 0 { p.label_width(title, NAME, 25) } else { 0 };
    let mode_below = mode_w > 0 && scope.is_none() && sender.is_none() && natural + mode_w + 10 > width;
    let title_w = if mode_w > 0 && !mode_below { width - mode_w - 6 } else { width };
    p.text(left, 3, title_w, 25, title, NAME, t.ink, 0);
    if let Some(mode) = read.filter(|_| !mode_below) {
        let mx = (left + natural + 10).min(end - mode_w).max(left);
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
    if let Some([x, y, w, h]) = buttons.menu {
        p.text(x, y, w, h, "\u{e712}", ICON, t.ink, DT_CENTER);
    }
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
        pos = crate::history::draw(&Pen { underlay: wall, ..*p }, m, &t, offset, app);
    }
    if RectVisible(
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
    let preview = !compact
        && m.current_id()
            .is_some_and(|id| m.topic_previews_allowed(id) && !app.resume.borrow().dev_archive.policy.denied(id));
    let active = c.forum.active == 0;
    let [bx, by, bw, bh] = crate::sidebar_layout::topic_all(g);
    if active {
        p.pill(bx, by, bw, bh, bh / 2, t.picked, t.base);
    }
    let all = "Все сообщения";
    let icon = p.label_width(all, BOLD, 38) + 64 <= w;
    if icon {
        p.text(RAIL + 14, by, 36, bh, "\u{e8bd}", ICON, t.secondary, DT_CENTER);
    }
    let left = if icon { RAIL + 56 } else { RAIL + 12 };
    p.text(
        left,
        by,
        g.side - left - 12,
        bh,
        all,
        BOLD,
        if active { t.accent } else { t.ink },
        if icon { 0 } else { DT_CENTER },
    );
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
            p.pill(RAIL + 6, y + 1, w - 12, row_h - 2, 14, bg, t.base);
        }
        let d = if w < 212 || compact { 28 } else { 36 };
        let ax = RAIL + if w < 212 { 12 } else { 16 };
        let ay = y + (row_h - d) / 2;
        let start = ax + d + if w < 212 { 8 } else { 12 };
        let face = topic.visual();
        if m.stream {
            p.pill(ax, ay, d, d, 12, t.field, bg);
            p.text(ax, ay, d, d, "#", BOLD, t.soft, DT_CENTER);
        } else {
            topic_icon(p, app, t, face, [ax, ay, d], bg, true);
        }
        let activity = if preview { topic.activity() } else { None };
        let title_y = y + if activity.is_some() { 1 } else { (row_h - 24) / 2 };
        let mut end = g.side - 12;
        let mut detail_end = end;
        if topic.unread > 0 && !m.stream {
            let cy = if activity.is_some() { y + row_h - 12 } else { y + row_h / 2 };
            detail_end = Count::new(topic.unread).draw(p, [end, cy, 20], t, bg, true) - 6;
            if activity.is_none() {
                end = detail_end;
            }
        }
        if !m.stream {
            end = topic_flags(p, face, end, title_y, 24, if active { t.accent } else { t.secondary });
        }
        p.text(
            start,
            title_y,
            end - start,
            24,
            if m.stream { "Тема" } else { &topic.name },
            if active { NAME } else { BODY },
            t.ink,
            0,
        );
        if let Some(text) = activity {
            p.text(start, y + 25, detail_end - start, 21, text, SMALL, t.secondary, 0);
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
                    let archive = sl::chat_layout(g, sl::ARCHIVE_Y, sl::ARCHIVE_H, false, false).title[2];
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
        m.handle(&json!({"@type":"updateChatFolders","chat_folders":(1..=12).map(|id|json!({
            "id":id,"name":{"text":{"text":match id{1=>"Работа".to_owned(),2=>"Личные".to_owned(),3=>"Группы".to_owned(),_=>format!("Чаты {id}")}}},
            "icon":{"name":match id{1=>"Work",2=>"Private",3=>"Groups",4=>"Home",5=>"Study",6=>"Cat",7=>"Custom",8=>"Game",9=>"Travel",_=>"Channels"}}
        })).collect::<Vec<_>>()}));
        for (id, n) in [(0, 157), (1, 25), (2, 99), (3, 1), (-1, 157)] {
            m.handle(&json!({"@type":"updateUnreadChatCount","chat_list":folders::list(id),"total_count":257,"unread_count":n}));
        }
        m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":702,"is_forum":true,"status":{"@type":"chatMemberStatusMember"}}}));
        m.handle(&json!({"@type":"chat","id":-702,"title":"Студия · Чат разработки и поддержки клиентов",
            "type":{"@type":"chatTypeSupergroup","supergroup_id":702,"is_channel":false},"has_protected_content":false,
            "positions":[{"list":folders::list(0),"order":"1000"}],"unread_count":157,
            "last_message":{"id":200,"chat_id":-702,"date":1797931800,"content":{"@type":"messageText","text":{"text":"Готово, смотрим новый интерфейс."}}}}));
        let topics = [
            (1, "Разработка", 157, "Подготовили макеты", 0x74c898),
            (2, "Разработка сайта", 25, "Сайт собран", 0xf4bc70),
            (3, "Разработка API", 99, "Документация готова", 0x77b3f7),
        ];
        m.handle(&json!({"@type":"forumTopics","@extra":{"op":"topics","chat":-702,"offset":[0,0,0]},
            "topics":topics.into_iter().map(|(id,name,n,text,color)|json!({
                "info":{"chat_id":-702,"forum_topic_id":id,"name":name,"is_general":id==1,"is_hidden":false,
                    "is_closed":id==1,"icon":{"color":color}},
                "is_pinned":id==1,"order":(100-id).to_string(),"unread_count":n,
                "last_message":{"@type":"message","id":200-id,"date":1797931800-id*240,"chat_id":-702,
                    "topic_id":crate::topics::target(id),"can_be_saved":true,"content":{"@type":"messageText","text":{"text":text}}}
            })).collect::<Vec<_>>()}));
        for (index, title) in
            ["Бухгалтерия Москвы", "Бухгалтерия филиала", "Бухгалтерия отдела", "Ресурсы"].iter().enumerate()
        {
            let id = 800 + index as i64;
            m.handle(&json!({"@type":"chat","id":id,"title":title,"type":{"@type":"chatTypePrivate","user_id":id},
                "has_protected_content":false,"positions":[{"list":folders::list(0),"order":(900-index).to_string()}],
                "unread_count":([1,25,99,157][index]),"last_message":{"id":220,"chat_id":id,"date":1797931800,
                    "content":{"@type":"messageText","text":{"text":"Открыто до 19:00"}}}}));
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
            }
            a.account_event(&json!({"@type":"updateConnectionState","state":{"@type":"connectionStateReady"}}));
            let size = |width, height, side, percent, theme, compact| {
                let mut opts = a.preferences.get();
                opts.sidebar_width = side;
                opts.text_scale = percent;
                opts.compact_density = compact;
                opts.theme = theme;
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
                (1440, 900, 0, 130, 2, false, "desktop-light"),
            ] {
                size(width, height, side, percent, theme, compact);
                a.nav.open.set(false);
                crate::check::frame(&a, &format!("sidebar-design-{tag}"));
                let g = a.geo.get();
                if side == 248 {
                    assert_eq!(sl::search_clear(g)[2], 36);
                    assert!(sl::short_search(g, false));
                }
                let row = sl::chat_layout(g, TOP, chat_row_height(), true, true);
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
            let i = contact.ids[&800];
            contact.choose(i, String::new());
            contact.chats[i].name = "Аня Соколова".into();
            contact.chats[i].letters = "АС".into();
            a.model.replace(contact);
            size(710, 465, 350, 130, 2, false);
            assert_eq!(reading_mode(&a, &a.model.borrow(), false), Some("Невидимка"));
            crate::check::frame(&a, "sidebar-design-contact-light");
            assert_eq!(IsWindowVisible(a.hwnd), 0);
            DestroyWindow(a.hwnd);
        }
    }
}
