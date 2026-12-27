//! Shared media uses one viewport for paint, navigation, hit tests and UIA.
//! Results retain a safe preview and the message route, never the main file.
use super::*;

pub(super) const MEDIA_TABS: [(&str, &str); 5] = [
    ("Медиа", "searchMessagesFilterPhotoAndVideo"),
    ("Файлы", "searchMessagesFilterDocument"),
    ("Ссылки", "searchMessagesFilterUrl"),
    ("Голосовые", "searchMessagesFilterVoiceNote"),
    ("Закреплённые", "searchMessagesFilterPinned"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MediaBadge {
    Plain,
    Video(i32),
    Protected,
    Hidden,
}

pub(super) struct MediaLayout {
    pub x: i32,
    pub width: i32,
    pub cols: usize,
    pub cell_w: i32,
    pub cell_h: i32,
    pub top: i32,
    pub bottom: i32,
    pub visible: usize,
}

impl MediaLayout {
    pub fn new(g: Geo, grid: bool) -> Self {
        let width = (g.w - g.side - 36).clamp(1, 570);
        let x = g.side + (g.w - g.side - width) / 2;
        let cols = if grid { (width / 105).clamp(2, 5) as usize } else { 1 };
        let cell_w = (width / cols as i32).max(1);
        let top = if width * 100 < 428 * visual_system::text_scale() as i32 { 128 } else { 92 };
        let bottom = g.h - 48;
        let room = (bottom - top).max(1);
        let visible = if grid {
            let ideal = cell_w + 22;
            ((room + ideal / 2) / ideal).max(if room >= 212 { 2 } else { 1 })
        } else {
            (room / (profile_row() + 2)).max(1)
        };
        let cell_h = room / visible;
        Self { x, width, cols, cell_w, cell_h, top, bottom, visible: visible as usize }
    }

    pub fn tab_rect(&self, i: usize) -> [i32; 4] {
        let (offset, end, span, y) = if self.top == 128 {
            if i < 3 {
                (i as i32, i as i32 + 1, 3, 56)
            } else {
                (i as i32 - 3, i as i32 - 2, 2, 92)
            }
        } else {
            let bounds = [0, 66, 134, 208, 302, 428];
            (bounds[i], bounds[i + 1], 428, 56)
        };
        let left = self.x + self.width * offset / span;
        [left + 2, y, self.x + self.width * end / span - left - 4, 32]
    }

    pub fn tab(&self, x: i32, y: i32) -> Option<usize> {
        (0..MEDIA_TABS.len()).find(|&i| composer_geometry::contains(self.tab_rect(i), x, y))
    }

    pub fn item_rect(&self, i: usize) -> [i32; 4] {
        let pad = if self.cols == 1 { 0 } else { 2 };
        let x = self.x + (i % self.cols) as i32 * self.cell_w;
        let y = self.top + (i / self.cols) as i32 * self.cell_h;
        [x + pad, y + pad, self.cell_w - pad * 2, self.cell_h - pad * 2]
    }

    pub fn slot(&self, x: i32, y: i32, scroll: usize) -> Option<usize> {
        if x < self.x || x >= self.x + self.cell_w * self.cols as i32 || y < self.top || y >= self.bottom {
            return None;
        }
        let row = ((y - self.top) / self.cell_h) as usize;
        let i = row * self.cols + ((x - self.x) / self.cell_w) as usize;
        if row >= self.visible || !composer_geometry::contains(self.item_rect(i), x, y) {
            return None;
        }
        Some(scroll * self.cols + i)
    }

    pub fn more_rect(&self) -> [i32; 4] {
        [self.x + 2, self.bottom + 5, self.width - 4, 36]
    }
}

pub(super) fn media_protected(m: &Model, chat: i64) -> bool {
    m.stream
        || crate::secret_data::is_secret(chat)
        || m.ids.get(&chat).and_then(|&i| m.chats.get(i)).is_none_or(|c| c.private)
}

pub(super) fn media_concealed(raw: &Value) -> bool {
    let c = &raw["content"];
    c["is_secret"] == true
        || c["has_spoiler"] == true
        || !raw["self_destruct_type"].is_null()
        || !raw["ephemeral_content"].is_null()
        || raw["self_destruct_in"].as_f64().unwrap_or_default() > 0.0
        || raw["auto_delete_in"].as_f64().unwrap_or_default() > 0.0
        || raw["restriction_info"]["restriction_reason"].as_str().is_some_and(|s| !s.is_empty())
}

fn display_time(seconds: i32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn shared_row(chat: i64, raw: &Value, protected: bool, grid: bool) -> Option<Row> {
    if number(&raw["chat_id"]) != chat {
        return None;
    }
    let id = number(&raw["id"]);
    if id <= 0 {
        return None;
    }
    let detail = local_date(number(&raw["date"]));
    let mut r = row("", detail, Action::Jump(chat, id));
    if protected || raw["can_be_saved"] != true {
        r.name = "Защищённое сообщение".into();
        r.badge = MediaBadge::Protected;
        return Some(r);
    }
    if media_concealed(raw) {
        r.name = "Скрытое сообщение".into();
        r.badge = MediaBadge::Hidden;
        return Some(r);
    }
    let parsed = dialogs::message(raw)?;
    if rich::preview_sensitive(&parsed) {
        r.name = crate::preview_privacy::HIDDEN.into();
        r.badge = MediaBadge::Hidden;
        return Some(r);
    }
    r.name = notice::preview(chat, &rich::preview_message(&parsed));
    if grid {
        if !crate::rich_layout::has_spoiler(&parsed.format) {
            r.thumb = photo_thumbnail(raw);
            if raw["content"]["@type"] == "messageVideo" {
                let seconds = number(&raw["content"]["video"]["duration"]);
                r.badge = MediaBadge::Video(seconds.clamp(0, 86400) as i32);
            }
        } else {
            r.badge = MediaBadge::Hidden;
        }
    } else if let Some(file) = &parsed.attachment {
        let meta = match file.kind.as_str() {
            "voice" if file.duration > 0 => display_time(file.duration),
            "document" if file.file.size >= 1_048_576 => format!("{:.1} МБ", file.file.size as f64 / 1_048_576.0),
            "document" if file.file.size > 0 => format!("{} КБ", (file.file.size / 1024).max(1)),
            _ => String::new(),
        };
        if !meta.is_empty() {
            r.detail = format!("{meta} · {}", r.detail)
        }
    }
    Some(r)
}

impl State {
    pub(super) fn protect_media(&mut self, chat: i64) {
        let redact = |rows: &mut [Row]| {
            for item in rows {
                if matches!(item.action, Action::Jump(id, _) if id == chat) {
                    item.thumb = None;
                    item.badge = MediaBadge::Protected;
                    item.name = "Защищённое сообщение".into();
                    item.detail.clear();
                }
            }
        };
        redact(&mut self.results);
        for snapshot in &mut self.back {
            redact(&mut snapshot.results);
        }
    }

    fn empty_media_label(&self) -> &str {
        if self.pending {
            "Загрузка…"
        } else if !self.note.is_empty() {
            &self.note
        } else if self.next != 0 {
            "Доступна следующая страница"
        } else {
            "В этой категории пока пусто"
        }
    }

    pub(super) fn media_tab_label(&self, index: usize, label: &str, filter: &str) -> String {
        if filter != MEDIA_TABS[index].1 && !(media_grid(filter) && index == 0) {
            return label.into();
        }
        let mut text = format!("{label} · выбрано");
        if self.results.is_empty() {
            text.push_str(" · ");
            text.push_str(self.empty_media_label());
        }
        text
    }

    pub(super) fn append_media(&mut self, m: &Model, v: &Value) {
        let Some(Page::Messages(chat, filter)) = self.page else { return };
        let Some(items) = v["messages"].as_array() else {
            self.media_error(MemberFailure::Temporary);
            return;
        };
        self.pending = false;
        self.context["media_retry"] = json!(false);
        self.note.clear();
        // Keep the existing page if a continuation failed. Bound memory only
        // after Telegram supplied a replacement page.
        if self.results.len() >= 1000 && !items.is_empty() {
            self.results.clear();
            self.scroll = 0;
        }
        let mut known = self
            .results
            .iter()
            .filter_map(|r| match r.action {
                Action::Jump(_, id) => Some(id),
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>();
        let protected = media_protected(m, chat);
        for raw in items.iter().take(50) {
            if let Some(r) = shared_row(chat, raw, protected, media_grid(filter)) {
                if known.insert(number(&raw["id"])) {
                    self.results.push(r)
                }
            }
        }
        let next = number(&v["next_from_message_id"]);
        self.next = if next == self.next { 0 } else { next.max(0) };
    }

    pub(super) fn media_error(&mut self, reason: MemberFailure) {
        self.pending = false;
        self.context["media_retry"] = json!(reason.retry());
        self.note = match reason {
            MemberFailure::Offline => "Нет подключения к Telegram",
            MemberFailure::Denied => "Доступ к материалам закрыт",
            _ => "Не удалось загрузить материалы",
        }
        .into();
        if !reason.retry() {
            self.results.clear();
            self.scroll = 0;
            self.next = 0;
            self.generation = self.generation.wrapping_add(1);
        }
        self.reset_buttons();
    }

    pub(super) fn media_can_load(&self) -> bool {
        !self.pending && (self.next != 0 || self.context["media_retry"] == true)
    }

    pub(super) fn media_button_label(&self) -> &'static str {
        if self.context["media_retry"] == true {
            "Повторить"
        } else {
            "Загрузить ещё"
        }
    }
}

fn category_glyph(filter: &str) -> &'static str {
    match filter {
        "searchMessagesFilterDocument" => "\u{e8a5}",
        "searchMessagesFilterVoiceNote" => "\u{e720}",
        "searchMessagesFilterUrl" => "\u{e71b}",
        "searchMessagesFilterPinned" => "\u{e718}",
        "searchMessagesFilterPoll" => "\u{e9d9}",
        "searchMessagesFilterVideo" | "searchMessagesFilterAnimation" => "\u{e714}",
        _ => "\u{eb9f}",
    }
}

impl App {
    pub(super) unsafe fn draw_shared(&self, p: &Pen, m: &Model, s: &State, chat: i64, filter: &str) {
        let grid = media_grid(filter);
        let a = MediaLayout::new(p.g, grid);
        let t = view::theme();
        let protected = media_protected(m, chat);
        let title =
            m.ids.get(&chat).and_then(|&i| m.chats.get(i)).map_or("Общие материалы", |c| c.name.as_str());
        let sub = if !s.results.is_empty() && !s.note.is_empty() { &s.note } else { title };
        p.text(a.x + 48, 4, a.width - 56, 26, filter_name(filter), NAME, t.ink, 0);
        p.text(a.x + 48, 30, a.width - 56, 22, sub, SMALL, t.secondary, 0);
        for (i, (label, f)) in MEDIA_TABS.iter().enumerate() {
            let rect = a.tab_rect(i);
            let [l, y, w, h] = rect;
            let hot = s.button(rect);
            let active = filter == *f || (grid && i == 0);
            if active || hot {
                p.pill(l, y, w, h, h / 2, if active { t.picked } else { t.hover }, t.base);
            }
            if active && visual_system::high_contrast() {
                p.fill(l + 8, y + h - 2, w - 16, 2, t.ink);
            }
            p.text(l, y, w, h, label, SMALL, if active { t.accent } else { t.secondary }, DT_CENTER);
        }
        let scroll = s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));
        let start = scroll * a.cols;
        let end = (start + a.visible * a.cols).min(s.results.len());
        if s.results.is_empty() {
            let label = s.empty_media_label();
            let cx = a.x + a.width / 2;
            let cy = (a.top + a.bottom) / 2;
            p.pill(cx - 24, cy - 42, 48, 48, 24, t.field, t.base);
            p.text(
                cx - 24,
                cy - 42,
                48,
                48,
                if protected { "\u{e72e}" } else { category_glyph(filter) },
                ICON,
                t.accent,
                DT_CENTER,
            );
            p.text(a.x, cy + 14, a.width, 26, label, SUB, t.secondary, DT_CENTER);
        }
        for (i, r) in s.results[start..end].iter().enumerate() {
            let rect = a.item_rect(i);
            let [x, y, w, h] = rect;
            let hot = !s.pending && s.button(rect);
            if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
                continue;
            }
            let badge = if protected { MediaBadge::Protected } else { r.badge };
            let hidden = matches!(badge, MediaBadge::Protected | MediaBadge::Hidden);
            let glyph = if hidden { "\u{e72e}" } else { category_glyph(filter) };
            let name = if protected { "Защищённое сообщение" } else { r.name.as_str() };
            if grid {
                let image_h = h - 24;
                let image = [x + 2, y + 2, w - 4, image_h - 4];
                if hot {
                    p.pill(x, y, w, image_h, 11, t.accent, t.base);
                }
                let loaded = !hidden
                    && self.preferences.get().effective_thumbnails()
                    && r.thumb.as_ref().is_some_and(|f| self.media_tile_preview(p, f, image, 9));
                if !loaded {
                    p.pill(image[0], image[1], image[2], image[3], 9, t.field, if hot { t.accent } else { t.base });
                }
                if let MediaBadge::Video(seconds) = badge {
                    let time = if seconds > 0 { display_time(seconds) } else { String::new() };
                    let bw = (p.label_width(&time, SMALL, 22) + 26).min(w - 12);
                    let (l, top) = if loaded { (x + 6, y + 6) } else { (x + (w - bw) / 2, y + (image_h - 22) / 2) };
                    p.pill(l, top, bw, 22, 10, t.base, t.field);
                    p.text(l + 2, top, 20, 22, "\u{e768}", TINY_ICON, t.ink, DT_CENTER);
                    p.text(l + 20, top, bw - 24, 22, &time, SMALL, t.ink, 0);
                } else if !loaded {
                    let label = match badge {
                        MediaBadge::Protected => "Защищено",
                        MediaBadge::Hidden => "Скрыто",
                        _ => "Фото",
                    };
                    let mid = y + image_h / 2;
                    p.text(x, mid - 24, w, 24, glyph, ICON, t.secondary, DT_CENTER);
                    p.text(x + 2, mid + 2, w - 4, 22, label, SMALL, t.secondary, DT_CENTER);
                }
                let date = r.detail.split(" · ").next().unwrap_or_default();
                p.text(x, y + image_h, w, 22, date, SMALL, if hot { t.accent } else { t.secondary }, DT_CENTER);
            } else {
                if hot {
                    p.pill(x, y, w, h, 12, t.hover, t.base);
                }
                let bg = if hot { t.hover } else { t.base };
                p.pill(x + 6, y + (h - 34) / 2, 34, 34, 12, if hidden { t.field } else { t.picked }, bg);
                p.text(x + 6, y, 34, h, glyph, ICON, if hidden { t.soft } else { t.accent }, DT_CENTER);
                p.text(x + 50, y + 1, w - 82, h / 2, name, BOLD, t.ink, 0);
                let detail = if protected { "" } else { &r.detail };
                p.text(x + 50, y + h / 2, w - 82, h / 2 - 1, detail, SMALL, t.secondary, 0);
                p.text(x + w - 30, y, 28, h, "\u{e76c}", TINY_ICON, t.secondary, DT_CENTER);
            }
        }
        draw_contact_scroll(p, a.x + a.width + 8, a.top, a.cell_h, s.results.len().div_ceil(a.cols), a.visible, scroll);
        let [l, top, w, h] = a.more_rect();
        if s.media_can_load() {
            let hot = s.button(a.more_rect());
            p.pill(l, top, w, h, 16, if hot { t.hover } else { t.field }, t.base);
            p.text(l, top, w, h, s.media_button_label(), BOLD, t.accent, DT_CENTER);
        } else if !s.results.is_empty() {
            let status = if s.pending {
                "Загрузка…".to_owned()
            } else if end - start == s.results.len() {
                "Нажмите, чтобы перейти к сообщению".to_owned()
            } else {
                format!("{}–{} из {}", start + 1, end, s.results.len())
            };
            p.text(l, top, w, h, &status, SMALL, t.soft, DT_CENTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> Value {
        json!({"@type":"message","id":13,"chat_id":9,"can_be_saved":true,"date":1797931800,
        "sender_id":{"@type":"messageSenderUser","user_id":9},
        "content":{"@type":"messagePhoto","caption":{"text":"Горный маршрут"},"photo":{"sizes":[
            {"width":120,"height":120,"photo":{"id":31,"size":3200}},
            {"width":980,"height":720,"photo":{"id":32,"size":780000}}
        ]}}})
    }

    #[test]
    fn only_a_safe_thumbnail_from_the_requested_chat_is_retained() {
        let original = photo();
        assert!(shared_row(8, &original, false, true).is_none());
        let safe = shared_row(9, &original, false, true).unwrap();
        assert_eq!(safe.thumb.unwrap().id, 31);
        assert!(matches!(safe.action, Action::Jump(9, 13)));
        assert!(shared_row(9, &original, true, true).unwrap().thumb.is_none());
        for (path, value) in [
            ("/can_be_saved", json!(false)),
            ("/auto_delete_in", json!(60)),
            ("/self_destruct_type", json!({})),
            ("/ephemeral_content", json!({})),
            ("/content/has_spoiler", json!(true)),
            ("/content/is_secret", json!(true)),
            ("/content/caption/text", json!("Код для входа 123456")),
        ] {
            let mut raw = original.clone();
            if let Some((parent, field)) = path.rsplit_once('/') {
                raw.pointer_mut(parent).unwrap()[field] = value;
            }
            let result = shared_row(9, &raw, false, true).unwrap();
            assert!(result.thumb.is_none(), "{path}");
            assert!(!result.name.contains("123456"), "{path}");
            assert!(matches!(result.badge, MediaBadge::Protected | MediaBadge::Hidden), "{path}");
        }
    }

    #[test]
    fn media_pagination_retries_without_duplicates_and_forgets_revoked_data() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(&json!({"@type":"chat","id":9,"title":"Горы","has_protected_content":false,"type":{"@type":"chatTypePrivate","user_id":9}}));
        let mut s = State { page: Some(Page::Messages(9, MEDIA_TABS[0].1)), ..Default::default() };
        let page = json!({"messages":[photo(),photo()],"next_from_message_id":12});
        s.append_media(&m, &page);
        assert_eq!(s.results.len(), 1);
        assert!(s.results[0].thumb.is_some());
        s.media_error(MemberFailure::Offline);
        assert_eq!(s.next, 12);
        assert_eq!(s.media_button_label(), "Повторить");
        s.append_media(&m, &page);
        assert_eq!(s.results.len(), 1);
        assert!(!s.media_can_load());
        s.protect_media(9);
        assert!(s.results[0].thumb.is_none());
        assert_eq!(s.results[0].name, "Защищённое сообщение");
        s.media_error(MemberFailure::Denied);
        assert!(s.results.is_empty() && !s.media_can_load());
    }

    #[test]
    fn media_slots_and_gutters_match_across_density_and_dpi() {
        let initial = visual_system::text_scale();
        for percent in [90, 100, 110, 125, 130] {
            visual_system::set_text_scale(percent);
            for dpi in [96, 120, 144, 192] {
                for (width, height) in [(710, 400), (710, 465), (1100, 725), (1440, 900)] {
                    let mut g = Geo::from_pixels(scale(width, dpi), scale(height, dpi), dpi);
                    g.side = crate::visual_data::sidebar(g.w, 600);
                    for grid in [false, true] {
                        let a = MediaLayout::new(g, grid);
                        assert!(a.visible >= 2);
                        for i in 0..a.visible * a.cols {
                            let [x, y, w, h] = a.item_rect(i);
                            assert!(x >= g.side && y >= a.top && x + w <= g.w && y + h <= a.bottom);
                            assert_eq!(a.slot(x + w / 2, y + h / 2, 2), Some(i + 2 * a.cols));
                            if grid {
                                assert_eq!(a.slot(x - 1, y, 2), None);
                            }
                        }
                        let [x, y, w, h] = a.more_rect();
                        assert!(x >= g.side && y >= a.bottom && x + w <= g.w && y + h <= g.h);
                    }
                }
            }
        }
        visual_system::set_text_scale(initial);
    }
}
