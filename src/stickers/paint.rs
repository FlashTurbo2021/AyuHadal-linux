//! Native picker overlay. Its grid uses borrowed data for the duration of a
//! paint. Only explicit input handlers take an owned copy of a selected item.
use super::*;
use crate::composer_geometry::contains;
use panel::{RADIUS, TABS};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmptyAction {
    Retry,
    Explore,
    Search,
}

impl EmptyAction {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Retry => "Повторить",
            Self::Explore => "Найти набор",
            Self::Search => "Поиск GIF",
        }
    }
}

impl State {
    fn empty_label(&self) -> &str {
        if self.waiting {
            return "Загрузка…";
        }
        if !self.message.is_empty() {
            return &self.message;
        }
        if let Some(target) = self.reaction.as_ref() {
            return target.empty(self.source);
        }
        match (self.tab, self.source) {
            (_, Source::Search) => "Ничего не найдено",
            (_, Source::Archived) => "В архиве пока пусто",
            (_, Source::Trending) => "Пока нет популярных наборов",
            (_, Source::Pack(_)) => "В наборе пока пусто",
            (_, Source::Favorite) => "Нет избранных стикеров",
            (Tab::Gif, _) => "Нет сохранённых GIF",
            (Tab::Sticker, _) => "Нет недавних стикеров",
            _ => "Здесь пока пусто",
        }
    }
    pub(super) fn empty_action(&self) -> Option<EmptyAction> {
        if self.waiting {
            return None;
        }
        if !self.message.is_empty() {
            return Some(EmptyAction::Retry);
        }
        match (self.tab, self.source) {
            (Tab::Gif, Source::Recent) => Some(EmptyAction::Search),
            (Tab::Sticker, Source::Recent | Source::Favorite) => Some(EmptyAction::Explore),
            _ => None,
        }
    }
}

unsafe fn header(p: &Pen, panel: Panel, s: &State, active: Option<Section>) {
    let Panel { x, y, w, .. } = panel;
    let t = view::theme();
    if let Some(r) = &s.reaction {
        p.text(x + 14, y + 2, w - if r.paid { 146 } else { 58 }, 38, r.title(), NAME, t.ink, DT_LEFT);
        if r.paid {
            let [l, top, width, height] = panel.stars();
            p.pill(l, top, width, height, 15, t.picked, t.base);
            p.text(l + 4, top, 24, height, "\u{e735}", TINY_ICON, t.accent, DT_CENTER);
            p.text(l + 26, top, width - 32, height, "Stars", SMALL, t.accent, DT_CENTER);
        }
    } else {
        for (i, (tab, label)) in TABS.into_iter().enumerate() {
            let [l, top, width, height] = panel.tab(i);
            let selected = s.tab == tab;
            let color = if selected { t.accent } else { t.secondary };
            p.text(l, top, width, height, label, BOLD, color, DT_CENTER);
            if selected {
                let mark = p.label_width(label, BOLD, height).clamp(28, width - 10);
                p.pill(l + (width - mark) / 2, y + 36, mark, 3, 1, t.accent, t.base);
            }
        }
    }
    let [l, top, width, height] = panel.expand();
    let control = if s.reaction.is_some() {
        "\u{e711}"
    } else if s.expanded {
        "\u{e73f}"
    } else {
        "\u{e740}"
    };
    p.text(l, top, width, height, control, TINY_ICON, t.secondary, DT_CENTER);
    let [l, top, width, height] = panel.search();
    p.pill(l, top, width, height, height / 2, t.field, t.base);
    p.text(l + 2, top, 29, height, "\u{e721}", TINY_ICON, t.secondary, DT_CENTER);
    if !s.query.is_empty() {
        let [l, top, width, height] = panel.clear();
        p.text(l, top, width, height, "\u{e711}", TINY_ICON, t.secondary, DT_CENTER);
    }

    let [l, top, width, height] = panel.packs();
    let mut end = x + w - 12;
    if s.tab != Tab::Gif && s.reaction.as_ref().is_none_or(|r| r.has_packs(s)) {
        let back = s.reaction.is_some() && matches!(s.source, Source::Pack(_));
        p.text(l, top, width - 18, height, if back { "Назад" } else { "Наборы" }, SMALL, t.accent, DT_RIGHT);
        p.text(
            l + width - 17,
            top,
            17,
            height,
            if back { "\u{e72b}" } else { "\u{e70d}" },
            TINY_ICON,
            t.accent,
            DT_CENTER,
        );
        end = l;
    }
    // With usable local data, status never replaces the section heading.
    if (active.is_some() || panel.empty_button().is_none()) && (s.waiting || !s.message.is_empty()) {
        let [l, top, width, height] = panel.retry(s.tab);
        p.text(
            l,
            top,
            width,
            height,
            if s.waiting { "\u{e823}" } else { "\u{e72c}" },
            TINY_ICON,
            if s.waiting { t.soft } else { t.accent },
            DT_CENTER,
        );
        end = l;
    }
    p.text(x + 14, top, end - x - 16, height, s.section_title(active), BOLD, t.secondary, DT_LEFT);
}

unsafe fn empty(p: &Pen, panel: Panel, s: &State) {
    let t = view::theme();
    let [x, y, w, h] = panel.content_rect();
    let action = s.empty_action().zip(panel.empty_button());
    let offset = if action.is_some() { -18 } else { 0 };
    if h >= 154 {
        let icon = if s.waiting {
            "\u{e823}"
        } else if !s.message.is_empty() {
            "\u{e783}"
        } else if s.source == Source::Search {
            "\u{e721}"
        } else {
            "\u{e8b7}"
        };
        let left = x + (w - 40) / 2;
        let top = y + h / 2 + offset - 58;
        p.pill(left, top, 40, 40, 20, t.field, t.base);
        p.text(left, top, 40, 40, icon, ICON, t.secondary, DT_CENTER);
    }
    p.text(x + 4, y + h / 2 + offset - 15, w - 8, 30, s.empty_label(), SUB, t.secondary, DT_CENTER);
    if let Some((action, [l, top, width, height])) = action {
        p.pill(l, top, width, height, height / 2, t.picked, t.base);
        p.text(l, top, width, height, action.label(), BOLD, t.accent, DT_CENTER);
    }
}

impl App {
    unsafe fn picker_footer(&self, p: &Pen, panel: Panel, s: &State, active: Option<Section>) {
        if panel.bar < layout::BAR {
            return;
        }
        let t = view::theme();
        let top = panel.y + panel.footer();
        if RectVisible(p.dc, &p.g.rect(panel.x, top, panel.w, layout::BAR)) == 0 {
            return;
        }
        p.fill(panel.x + 10, top, panel.w - 20, 1, t.line);
        for (rect, choice, label) in s.strip(panel) {
            let [x, y, w, h] = rect;
            let dst = p.g.rect(x, y, w, h);
            if RectVisible(p.dc, &dst) == 0 {
                continue;
            }
            let selected = match choice {
                Strip::Jump(Section::PackPreview(_)) => {
                    matches!(active, Some(Section::PackPreview(_)))
                }
                Strip::Jump(section) => active == Some(section),
                Strip::Recent => s.source == Source::Recent,
                Strip::Favorite => s.source == Source::Favorite,
                Strip::Trending => s.source == Source::Trending,
                Strip::Archived => s.source == Source::Archived,
                Strip::Pack(id) => s.source == Source::Pack(id),
                Strip::GifQuery(q) => s.query == q,
                _ => false,
            };
            let hot = s.hover.is_some_and(|(x, y)| contains(rect, x, y));
            let bg = if selected {
                t.picked
            } else if hot {
                t.hover
            } else {
                t.base
            };
            if hot || selected {
                p.pill(x + 1, y + 3, w - 2, h - 6, 12, bg, t.base);
            }
            let ink = if selected { t.accent } else { t.secondary };
            match choice {
                Strip::Jump(Section::Category(_)) | Strip::Trending => {
                    let side = p.g.s(20).min(dst.right - dst.left);
                    if !crate::emoji_art::lookup(label)
                        .is_some_and(|a| crate::emoji_art::draw(p.dc, dst, a, side, None))
                    {
                        p.text(x, y, w, h, label, NAME, ink, DT_CENTER);
                    }
                }
                Strip::GifQuery(_) => p.text(x, y, w, h, label, SMALL, ink, DT_CENTER),
                Strip::Pack(id) => {
                    let art = s.packs.iter().find(|pack| pack.id == id).and_then(|pack| pack.samples.first());
                    if !art.is_some_and(|st| self.sticker_preview(p, st, [x + 5, y + 5, w - 10, h - 10])) {
                        p.text(x, y, w, h, label, ICON, ink, DT_CENTER);
                    }
                }
                _ => p.text(x, y, w, h, label, ICON, ink, DT_CENTER),
            }
        }
    }

    unsafe fn picker_pack_cell(&self, p: &Pen, [x, y, w, h]: [i32; 4], bg: u32, pack: &Pack, more: bool) {
        let t = view::theme();
        if more {
            p.text(x, y, w, h, "\u{e76c}", TINY_ICON, t.accent, DT_CENTER);
            return;
        }
        let art_h = h - 23;
        if !pack.samples.first().is_some_and(|st| self.sticker_preview(p, st, [x + 5, y + 3, w - 10, art_h - 5])) {
            p.text(x, y, w, art_h, "\u{e8b7}", ICON, t.secondary, DT_CENTER);
        }
        p.text(x + 2, y + h - 24, w - 4, 23, &pack.title, SMALL, t.ink, DT_CENTER);
        if pack.installed || pack.archived {
            p.pill(x + 3, y + 3, 20, 20, 10, t.picked, bg);
            p.text(
                x + 3,
                y + 3,
                20,
                20,
                if pack.installed { "\u{e73e}" } else { "\u{e7b8}" },
                TINY_ICON,
                t.accent,
                DT_CENTER,
            );
        }
    }

    unsafe fn picker_gif_cell(&self, p: &Pen, [x, y, w, h]: [i32; 4], bg: u32, gif: &Gif, explicit: bool) -> bool {
        let t = view::theme();
        p.pill(x + 2, y + 2, w - 4, h - 4, 8, t.field, bg);
        let shown = gif.thumb.as_ref().is_some_and(|f| {
            let area = [x + 2, y + 2, w - 4, h - 4];
            if explicit && (!self.preferences.get().effective_thumbnails() || !self.transfer_state(f).0) {
                self.explicit_image_preview(p, f, area, 8)
            } else {
                self.media_tile_preview(p, f, area, 8)
            }
        });
        if !shown {
            let (icon, label) = if gif.thumb.is_none() || explicit {
                ("\u{e783}", "Нет превью")
            } else if gif.thumb.as_ref().is_some_and(|f| self.sticker_problem(f)) {
                ("\u{e72c}", "Повторить")
            } else if !self.preferences.get().effective_thumbnails() {
                ("\u{e896}", "Загрузить")
            } else {
                ("\u{e823}", "Загрузка…")
            };
            p.text(x, y + 8, w, 28, icon, ICON, t.secondary, DT_CENTER);
            p.text(x + 3, y + 37, w - 6, 23, label, SMALL, t.secondary, DT_CENTER);
        }
        let stamp =
            if gif.duration > 0 { format!("{}:{:02}", gif.duration / 60, gif.duration % 60) } else { "GIF".into() };
        let width = (p.label_width(&stamp, SMALL, 21) + 12).clamp(34, w - 14);
        p.pill(x + 7, y + h - 28, width, 21, 8, t.base, t.field);
        p.text(x + 7, y + h - 28, width, 21, &stamp, SMALL, t.ink, DT_CENTER);
        shown
    }

    pub unsafe fn draw_picker(&self, pen: &Pen) {
        if !self.picker_open() || !self.picker_allowed() {
            return;
        }
        let p = &Pen { underlay: None, ..*pen };
        let g = p.g;
        let panel = self.stickers.borrow().panel(g);
        let Panel { x, y, w, h, .. } = panel;
        if RectVisible(p.dc, &g.rect(x, y, w, h)) == 0 {
            return;
        }
        let (sections, total, epoch, changed, mut atlas) = {
            let mut s = self.stickers.borrow_mut();
            let (sections, total) = s.sections(panel);
            let max = layout::scroll_limit(total, panel.view());
            if let Some(saved) = s.restore_scroll {
                if !s.waiting || saved <= max {
                    s.scroll = saved.min(max);
                    // A second response can still add installed packs. Wait
                    // for it before dropping a deeper saved position.
                    if saved <= max || !s.waiting && !s.search_more && !s.catalog_more {
                        s.restore_scroll = None;
                    }
                }
            }
            s.scroll = s.scroll.clamp(0, max);
            let key = (s.generation, s.scroll, w, h);
            let changed = s.preview_key != Some(key);
            if changed {
                s.preview_key = Some(key);
                s.preview_epoch = s.preview_epoch.wrapping_add(1).max(1);
            }
            (sections, total, s.preview_epoch, changed, std::mem::take(&mut s.atlas))
        };
        let painting = PickerPaint::begin(epoch);
        let s = self.stickers.borrow();
        let scroll = s.scroll;
        let generation = s.generation;
        let active = sections.iter().rev().find(|r| r.band.top + layout::TITLE <= scroll).map(|r| r.kind);
        let t = view::theme();
        // Keep the outside corners intact on top of the history wallpaper.
        if panel.covers(g, clip_bounds(p.dc)) {
            p.fill(x + 1, y + 1, w - 2, h - 2, t.base);
        } else {
            panel_background(p, panel);
        }
        if RectVisible(p.dc, &g.rect(x, y, w, layout::HEADER)) != 0 {
            header(p, panel, &s, active);
        }
        let [vx, vy, vw, vh] = panel.content_rect();
        let clip = g.rect(vx, vy, vw, vh);
        let mut ready = Vec::with_capacity(s.ready_stickers.len());
        let mut ready_gifs = Vec::with_capacity(s.ready_gifs.len());
        let mut painted = false;
        if RectVisible(p.dc, &clip) != 0 {
            let saved = SaveDC(p.dc);
            if saved != 0 {
                IntersectClipRect(p.dc, clip.left, clip.top, clip.right, clip.bottom);
                painted = true;
                let hovered = s.hover.and_then(|(x, y)| panel.target(&sections, scroll, x, y));
                for section in &sections {
                    let band = section.band;
                    let top = vy + band.top - scroll;
                    if top + band.height() <= vy || top >= vy + vh {
                        continue;
                    }
                    if top + layout::TITLE > vy {
                        p.text(
                            vx + 4,
                            top,
                            vw - 8,
                            layout::TITLE,
                            s.section_title(Some(section.kind)),
                            BOLD,
                            t.secondary,
                            DT_LEFT,
                        );
                    }
                    for i in band.visible(scroll, vh) {
                        let rect = panel.item_rect(band, i, scroll);
                        let [cx, cy, cw, ch] = rect;
                        let Some(item) = s.cell_ref(section.kind, i) else {
                            continue;
                        };
                        if RectVisible(p.dc, &g.rect(cx, cy, cw, ch)) == 0 {
                            if let CellRef::Gif(gif) = item {
                                let stamp = GifStamp::new(generation, gif, rect);
                                if s.ready_gifs.contains(&stamp) {
                                    ready_gifs.push(stamp);
                                }
                            }
                            if let CellRef::Sticker(st) = item {
                                if let Some(stamp) = s
                                    .ready_stickers
                                    .iter()
                                    .find(|r| r.rect == rect && r.matches(generation, st, cx, cy))
                                {
                                    ready.push(stamp.clone());
                                }
                            }
                            continue;
                        }
                        let focused = s.reaction.as_ref().and_then(|r| r.focus) == Some((section.kind, i));
                        let chosen = s.reaction_mine(section.kind, i);
                        let hot = hovered.is_some_and(|(kind, n, _)| kind == section.kind && n == i);
                        let bg = if focused {
                            crate::gdi::outlined(
                                p.dc,
                                g.rect(cx + 1, cy + 1, cw - 2, ch - 2),
                                g.s(9),
                                t.picked,
                                t.base,
                                t.accent,
                                g.s(2),
                            );
                            t.picked
                        } else if hot || chosen {
                            p.pill(cx + 1, cy + 1, cw - 2, ch - 2, 8, t.picked, t.base);
                            t.picked
                        } else {
                            t.base
                        };
                        match item {
                            CellRef::Emoji(text) => atlas.emoji(p, rect, text, bg, s.reaction.is_none() && s.expanded),
                            CellRef::Reaction(key) => {
                                if crate::social::custom_id(key).is_some() {
                                    self.draw_sticker_fallback(p, rect, "Загрузить", bg);
                                } else {
                                    p.text(cx, cy, cw, ch, key, NAME, t.ink, DT_CENTER);
                                }
                            }
                            CellRef::Sticker(st) => {
                                let pad = if s.tab == Tab::Emoji { 2 } else { 5 };
                                let explicit = s.requested_sticker == Some((generation, st.file.id, st.custom, st.set));
                                if self.sticker_preview_mode(
                                    p,
                                    st,
                                    [cx + pad, cy + pad, cw - 2 * pad, ch - 2 * pad],
                                    explicit,
                                ) {
                                    ready.push(StickerStamp::new(generation, st, rect));
                                } else {
                                    self.draw_sticker_fallback(p, rect, self.sticker_label(st), bg);
                                }
                            }
                            CellRef::Pack(pack) => self.picker_pack_cell(
                                p,
                                rect,
                                bg,
                                pack,
                                matches!(section.kind, Section::PackPreview(_)),
                            ),
                            CellRef::Gif(gif) => {
                                let stamp = GifStamp::new(generation, gif, rect);
                                if self.picker_gif_cell(p, rect, bg, gif, s.requested_gif == Some(stamp)) {
                                    ready_gifs.push(stamp);
                                }
                            }
                            CellRef::More => {
                                let label = if s.waiting {
                                    "…"
                                } else if cw < 70 {
                                    if s.message.is_empty() {
                                        "\u{e710}"
                                    } else {
                                        "\u{e72c}"
                                    }
                                } else if s.message.is_empty() {
                                    "Ещё"
                                } else {
                                    "Повторить"
                                };
                                p.text(
                                    cx + 2,
                                    cy,
                                    cw - 4,
                                    ch,
                                    label,
                                    if cw < 70 && !s.waiting { ICON } else { SMALL },
                                    t.accent,
                                    DT_CENTER,
                                );
                            }
                        }
                        if chosen {
                            p.pill(cx + cw - 16, cy + ch - 16, 15, 15, 7, t.accent, bg);
                            p.text(cx + cw - 16, cy + ch - 16, 15, 15, "\u{e73e}", TINY_ICON, t.on_accent, DT_CENTER);
                        }
                    }
                }
                if sections.is_empty() {
                    empty(p, panel, &s);
                }
                RestoreDC(p.dc, saved);
            }
        }
        if let Some((top, thumb)) = panel.thumb(total, scroll) {
            p.pill(x + w - 9, top, 3, thumb, 2, t.soft, t.base);
        }
        self.picker_footer(p, panel, &s, active);
        drop(s);
        drop(painting);
        let mut s = self.stickers.borrow_mut();
        if s.generation != generation {
            return;
        }
        if painted {
            s.ready_stickers = ready;
            s.ready_gifs = ready_gifs;
        }
        s.atlas = atlas;
        drop(s);
        if changed {
            self.cancel_picker_previews(Some(epoch));
        }
    }
}

unsafe fn panel_background(p: &Pen, panel: Panel) {
    let g = p.g;
    let t = view::theme();
    let r = g.rect(panel.x, panel.y, panel.w, panel.h);
    // Clip regions use device coordinates. The shared back buffer's
    // viewport origin moves when a small rectangle is being repainted.
    let save = SaveDC(p.dc);
    if save != 0 && !crate::visual_system::high_contrast() {
        let mut origin = POINT { x: r.left, y: r.top };
        if LPtoDP(p.dc, &mut origin, 1) != 0 {
            let diameter = g.s(RADIUS) * 2;
            let clip = CreateRoundRectRgn(
                origin.x,
                origin.y,
                origin.x + r.right - r.left + 1,
                origin.y + r.bottom - r.top + 1,
                diameter,
                diameter,
            );
            if !clip.is_null() {
                ExtSelectClipRgn(p.dc, clip, RGN_AND);
                DeleteObject(clip);
            }
        }
    }
    crate::gdi::outlined(p.dc, r, g.s(RADIUS), t.base, t.base, t.line, g.s(1));
    if save != 0 {
        RestoreDC(p.dc, save);
    }
}

unsafe fn clip_bounds(dc: HDC) -> RECT {
    let mut bounds = zeroed();
    GetClipBox(dc, &mut bounds);
    bounds
}
