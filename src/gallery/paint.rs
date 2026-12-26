use super::*;
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct CaptionText {
    pub full: String,
    compact: String,
    rich: Option<(i32, i32, u16, crate::rich_layout::Layout)>,
}
impl CaptionText {
    pub fn new(text: &str, fmt: &Value) -> Self {
        let full = crate::rich_semantics::masked(text, fmt);
        let mut compact = String::new();
        let mut len = 0;
        for g in full.graphemes(true) {
            let n = g.encode_utf16().count();
            if len + n > 500 {
                compact.push('…');
                break;
            }
            len += n;
            if g.contains(['\n', '\r']) {
                compact.push(' ')
            } else {
                compact.push_str(g)
            }
        }
        Self {
            full,
            compact,
            rich: None,
        }
    }
    pub unsafe fn prepare(&mut self, hwnd: HWND, fonts: &Fonts, g: Geo, l: &mut Layout) -> i32 {
        let area = px(g, l.caption);
        let width = (area.right - area.left - 4).max(1);
        let scale = crate::visual_system::text_scale();
        if self
            .rich
            .as_ref()
            .is_none_or(|(w, d, s, _)| (*w, *d, *s) != (width, g.dpi, scale))
        {
            let dc = GetDC(hwnd);
            if dc.is_null() {
                return 0;
            }
            let old = SelectObject(dc, fonts.0[SUB]);
            let mut rich = crate::rich_layout::Layout::new_sized(
                dc,
                &self.full,
                &Value::Null,
                width,
                g.dpi,
                &Default::default(),
                true,
                true,
                14.,
                false,
            );
            rich.disable_raster_cache();
            SelectObject(dc, old);
            ReleaseDC(hwnd, dc);
            self.rich = Some((width, g.dpi, scale, rich));
        }
        if let Some((_, _, _, rich)) = &self.rich {
            l.fit_caption(g.unit(rich.height + 3) + 2);
            let area = px(g, l.caption);
            return (rich.height - (area.bottom - area.top) + 2).max(0);
        }
        0
    }
    unsafe fn draw(&mut self, a: &App, p: &Pen, l: Layout) {
        let t = view::theme();
        let v = &a.gallery;
        let [x, y, w, h] = l.caption;
        let area = px(p.g, l.caption);
        if w <= 0 || h <= 0 || RectVisible(p.dc, &area) == 0 {
            return;
        }
        if !v.expanded.get() {
            compact_caption(p, l.caption, &self.compact, t.secondary);
            return;
        }
        let Some((_, _, _, rich)) = &self.rich else {
            return;
        };
        let height = area.bottom - area.top;
        let maximum = v.maximum.get();
        let pos = v.scroll.get();
        let rect = RECT {
            top: area.top - pos,
            bottom: area.top - pos + rich.height + 2,
            ..area
        };
        let saved = SaveDC(p.dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(p.dc, area.left, area.top, area.right, area.bottom);
        SelectObject(p.dc, p.fonts.0[SUB]);
        rich.draw(
            p,
            rect,
            area,
            t.ink,
            t.base,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            0,
            0,
        );
        RestoreDC(p.dc, saved);
        if maximum > 0 {
            let thumb = (h * height / rich.height.max(1)).clamp(12, h);
            p.pill(x + w + 5, y, 3, h, 1, t.field, t.base);
            p.pill(
                x + w + 5,
                y + (h - thumb) * pos / maximum,
                3,
                thumb,
                1,
                t.accent,
                t.base,
            );
        }
    }
}

/// DrawText's automatic truncation can split an emoji. Measure the final
/// grapheme-safe prefix with the actual GDI face, including its ellipsis.
unsafe fn compact_caption(p: &Pen, r: [i32; 4], text: &str, color: u32) {
    let area = px(p.g, r);
    let mut words = [0u16; 502];
    let mut len = 0;
    let mut ends = [0usize; 502];
    let mut count = 0;
    for cluster in text.graphemes(true) {
        for c in cluster.encode_utf16() {
            words[len] = c;
            len += 1
        }
        count += 1;
        ends[count] = len;
    }
    if len == 0 {
        return;
    }
    let old = SelectObject(p.dc, p.fonts.0[SUB]);
    let fits = |s: &[u16]| {
        let mut size: SIZE = zeroed();
        GetTextExtentPoint32W(p.dc, s.as_ptr(), s.len() as i32, &mut size) != 0
            && size.cx <= area.right - area.left
    };
    if !fits(&words[..len]) {
        let (mut lo, mut hi) = (0, count);
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            let i = ends[mid];
            let tmp = words[i];
            words[i] = '…' as u16;
            if fits(&words[..i + 1]) {
                lo = mid
            } else {
                hi = mid
            }
            words[i] = tmp;
        }
        len = ends[lo];
        words[len] = '…' as u16;
        len += 1;
    }
    SetTextColor(p.dc, rgb(color));
    let mut r = area;
    DrawTextW(
        p.dc,
        words.as_ptr(),
        len as i32,
        &mut r,
        DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(p.dc, old);
}

fn date(ts: i64, fallback: &str) -> String {
    if ts <= 0 {
        return if fallback.is_empty() {
            "Дата неизвестна".into()
        } else {
            fallback.to_owned()
        };
    }
    let local = crate::date_ui::local_date_time(ts);
    let Some((day, time)) = local.split_once(' ') else {
        return local;
    };
    if day.len() == 10 && time.len() == 8 {
        format!("{day}  ·  {}", &time[..5])
    } else {
        local
    }
}
unsafe fn focus_ring(p: &Pen, r: [i32; 4], radius: i32) {
    let b = px(p.g, r);
    let diameter = p.g.s(2 * radius);
    let region = CreateRoundRectRgn(b.left, b.top, b.right + 1, b.bottom + 1, diameter, diameter);
    if region.is_null() {
        return;
    }
    SetDCBrushColor(p.dc, rgb(view::theme().accent));
    FrameRgn(p.dc, region, GetStockObject(DC_BRUSH), p.g.s(2), p.g.s(2));
    DeleteObject(region);
}
unsafe fn button(a: &App, p: &Pen, c: Command, text: &str, icon: bool, filled: bool, bg: u32) {
    let v = &a.gallery;
    let r = v.layout.get().r(c);
    let [x, y, w, h] = r;
    if w < 1 || h < 1 || RectVisible(p.dc, &px(p.g, r)) == 0 {
        return;
    }
    let t = view::theme();
    let enabled = a.gallery_enabled(c);
    let active = v.hover.get() == Some(c) && enabled;
    let focused = v.focus.get() == Some(c);
    let primary = filled && enabled;
    let selected = v.photo.borrow().loaded()
        && match c {
            Fit => v.zoom.get().factor == 0.,
            Original => (v.zoom.get().factor - 1.).abs() < 0.00001,
            _ => false,
        };
    let surface = if primary {
        t.accent
    } else if selected {
        t.picked
    } else if active {
        t.hover
    } else if matches!(c, Next | Previous) && !enabled {
        bg
    } else if matches!(
        c,
        Close | Next | Previous | Save | Source | Fit | Original | Retry | Play
    ) {
        t.field
    } else {
        bg
    };
    let fg = if !enabled {
        t.soft
    } else if primary {
        t.on_accent
    } else if matches!(c, Fit | Source | Original | Up | Down | Caption) {
        t.accent
    } else {
        t.ink
    };
    let inset = if focused { 3 } else { 0 };
    if surface != bg || focused {
        p.pill(
            x + inset,
            y + inset,
            w - inset * 2,
            h - inset * 2,
            h / 2 - inset,
            surface,
            bg,
        );
    }
    if focused {
        focus_ring(p, r, h / 2);
    }
    p.text(
        x,
        y,
        w,
        h,
        text,
        if icon { ICON } else { BOLD },
        if selected { t.accent } else { fg },
        DT_CENTER,
    );
}
impl App {
    pub(super) fn gallery_labels(&self, msg: &Message) -> (String, String, String) {
        let m = self.model.borrow();
        let kind = msg
            .attachment
            .as_ref()
            .map_or("Медиа", |a| match a.kind.as_str() {
                "animation" => "GIF",
                "photo" => "Фото",
                "video_note" => "Видеосообщение",
                _ => "Видео",
            });
        let title = self.gallery.pages.borrow().label(kind, msg.id);
        if self.gallery.pages.borrow().is_draft() {
            return (
                title,
                msg.attachment
                    .as_ref()
                    .map(|a| a.name.clone())
                    .unwrap_or_default(),
                "Предпросмотр оригинала".into(),
            );
        }
        let name = m.selected().map_or(String::new(), |c| {
            if c.basic_group != 0
                || c.supergroup != 0
                || c.real
                    .as_ref()
                    .is_some_and(|d| matches!(d.kind.as_str(), "group" | "channel"))
            {
                let author = m.author(msg);
                if author != c.name {
                    return format!("{author}  ·  {}", c.name);
                }
            }
            c.name.clone()
        });
        let stamp = date(
            msg.date,
            if msg.date > 0 {
                ""
            } else {
                m.row(msg.id).map_or("", |r| r.time.as_str())
            },
        );
        (title, name, stamp)
    }
    pub(super) fn gallery_stage_label(&self, msg: &Message) -> Option<(String, String)> {
        let v = &self.gallery;
        let a = msg.attachment.as_ref()?;
        if !v.pages.borrow().is_draft() && !self.transfer_state(&a.file).0 {
            let status = self.file_status(&a.file);
            return Some((
                if status.is_empty() {
                    "Загружаю файл…".into()
                } else {
                    status
                },
                String::new(),
            ));
        }
        if let Some(e) = v.photo.borrow().error() {
            let actual = v.photo.borrow().bytes();
            let bytes = if actual > 0 {
                actual
            } else {
                self.files.borrow().latest(&a.file).size
            };
            return Some((e.label().into(), e.detail(bytes, (a.width, a.height))));
        }
        if a.is_video() {
            if v.gif.borrow().is_some() || v.player.borrow().is_some() {
                return None;
            }
            let error = v.error.borrow();
            return Some((
                if error.is_empty() {
                    "Открываю видео…".into()
                } else {
                    error.clone()
                },
                String::new(),
            ));
        }
        (!v.photo.borrow().loaded()).then(|| ("Открываю фото…".into(), String::new()))
    }
    unsafe fn draw_gallery_stage(&self, p: &Pen, msg: &Message) {
        let v = &self.gallery;
        let Some(media) = msg.attachment.as_ref() else {
            return;
        };
        let t = view::theme();
        let l = v.layout.get();
        let stage = px(p.g, l.stage);
        if RectVisible(p.dc, &stage) == 0 || v.player.borrow().is_some() {
            return;
        }
        let [x, y, w, h] = l.stage;
        let ready = v.pages.borrow().is_draft() || self.transfer_state(&media.file).0;
        let mut label = self.gallery_stage_label(msg);
        if !ready {
            if let Some(preview) = media
                .thumb
                .as_ref()
                .filter(|_| self.preferences.get().effective_thumbnails())
            {
                v.thumbnail_pending
                    .set(!self.preview(p, preview, v.bounds.get(), 0));
            }
        } else if let Some(gif) = v.gif.borrow().as_ref() {
            if !gif.draw(p.dc, px(p.g, v.bounds.get())) {
                label = Some(("Не удалось показать GIF".into(), String::new()));
            }
        } else if !media.is_video() {
            let mut photo = v.photo.borrow_mut();
            if let Some(size) = photo.dimensions() {
                let image = v.zoom.get().rect(stage, size);
                let refine = v.drag.get().is_none()
                    && (v.zoom.get().factor != 0. || Zoom::fit(stage, size) >= 1.);
                if !photo.draw(v.win.get(), p.dc, image, stage, refine) {
                    label = Some(("Не удалось показать фото".into(), String::new()));
                }
            }
        }
        if let Some((message, detail)) = label {
            if l.visible(Retry) {
                let [ex, ey, ew, eh] = l.error;
                p.pill(ex, ey, ew, eh, 20, t.base, t.wall);
                p.text(
                    ex + 12,
                    ey + 12,
                    ew - 24,
                    28,
                    &message,
                    BOLD,
                    t.ink,
                    DT_CENTER,
                );
                p.text(
                    ex + 12,
                    ey + 44,
                    ew - 24,
                    24,
                    &detail,
                    SUB,
                    t.secondary,
                    DT_CENTER,
                );
                button(self, p, Retry, "Повторить", false, true, t.base);
            } else {
                let bw = (p.label_width(&message, SUB, 44) + 40)
                    .clamp(160, 530)
                    .min(w);
                let left = x + (w - bw) / 2;
                p.pill(left, y + h / 2 - 22, bw, 44, 22, t.field, t.wall);
                p.text(
                    left + 12,
                    y + h / 2 - 22,
                    bw - 24,
                    44,
                    &message,
                    SUB,
                    t.ink,
                    DT_CENTER,
                );
            }
        }
    }
    unsafe fn draw_transport(&self, p: &Pen, l: Layout) {
        if !l.visible(Play) && !l.visible(Minus) {
            return;
        }
        let v = &self.gallery;
        let t = view::theme();
        let [x, y, w, h] = l.value;
        if l.visible(Play) {
            let (playing, pos, total) = v.playback();
            button(
                self,
                p,
                Play,
                if playing { "\u{e769}" } else { "\u{e768}" },
                true,
                true,
                t.base,
            );
            button(
                self,
                p,
                Sound,
                if v.muted.get() {
                    "\u{e74f}"
                } else {
                    "\u{e767}"
                },
                true,
                false,
                t.base,
            );
            let [a, b, width, hh] = l.r(Position);
            let cy = b + hh / 2;
            if v.focus.get() == Some(Position) {
                focus_ring(p, l.r(Position), 14);
            }
            let start = a + 6;
            let len = (width - 12).max(1);
            let done = (len as f64 * (pos / total.max(0.001)).clamp(0., 1.)).round() as i32;
            p.pill(start, cy - 3, len, 6, 3, t.line, t.base);
            if done > 0 {
                p.pill(start, cy - 3, done, 6, 3, t.accent, t.base);
            }
            if total > 0. {
                p.pill(start + done - 3, cy - 9, 6, 18, 3, t.accent, t.base);
            }
            let label = v.play_label();
            p.text(x, y, w, h, &label, SUB, t.secondary, DT_CENTER);
        } else {
            button(self, p, Minus, "\u{e738}", true, false, t.base);
            button(self, p, Plus, "\u{e710}", true, false, t.base);
            button(self, p, Original, "1:1", false, false, t.base);
            button(self, p, Fit, "Вписать", false, false, t.base);
            p.text(x, y, w, h, &v.scale_label(p.g), BOLD, t.ink, DT_CENTER);
        }
    }
    pub(super) unsafe fn draw_gallery(&self, p: &Pen) {
        p.fill(0, 0, p.g.w + 2, p.g.h + 2, view::theme().wall);
        self.inspect_gallery(|msg| self.draw_gallery_content(p, msg));
    }
    unsafe fn draw_gallery_content(&self, p: &Pen, msg: &Message) {
        let g = p.g;
        let v = &self.gallery;
        let t = view::theme();
        let l = v.layout.get();
        self.draw_gallery_stage(p, msg);
        let [x, y, w, h] = l.panel;
        let top = RectVisible(p.dc, &px(g, l.top)) != 0;
        let info = RectVisible(p.dc, &px(g, l.r(Info))) != 0;
        let labels = (top || info).then(|| self.gallery_labels(msg));
        if top {
            let [x, y, w, h] = l.status;
            let status = self.gallery_status_text(msg);
            if v.screen_status.borrow().as_str() != status {
                v.screen_status.replace(status.clone());
                v.announce_status.set(true);
            }
            let title = &labels.as_ref().unwrap().0;
            if status.is_empty() {
                p.text(x, y, w, h, title, NAME, t.ink, DT_LEFT);
            } else {
                p.text(x, y, w, 26, title, BOLD, t.ink, DT_LEFT);
                p.text(x, y + 26, w, 26, &status, SUB, t.accent, DT_LEFT);
            }
            button(self, p, Close, "\u{e711}", true, false, t.wall);
            for (c, label, icon) in [
                (Source, "К сообщению", "\u{e8bd}"),
                (Save, "Сохранить как…", "\u{e896}"),
            ] {
                let small = l.r(c)[2] < 100;
                button(
                    self,
                    p,
                    c,
                    if small { icon } else { label },
                    small,
                    false,
                    t.wall,
                );
            }
        }
        button(self, p, Previous, "\u{e76b}", true, false, t.wall);
        button(self, p, Next, "\u{e76c}", true, false, t.wall);
        if RectVisible(p.dc, &px(g, l.panel)) == 0 {
            return;
        }
        p.pill(x, y, w, h, 20, t.base, t.wall);
        if info {
            let [x, y, w, _] = l.r(Info);
            let (_, author, date) = labels.as_ref().unwrap();
            p.text(x, y, w, 26, author, NAME, t.ink, DT_LEFT);
            p.text(x, y + 26, w, 26, date, SUB, t.secondary, DT_LEFT);
        }
        self.draw_transport(p, l);
        if !l.visible(Caption) {
            return;
        }
        let [a, b, width, height] = l.r(Caption);
        if v.expanded.get() {
            p.fill(x + 16, b - 1, w - 32, 1, t.line);
            v.caption.borrow_mut().draw(self, p, l);
            button(self, p, Caption, "\u{e70d}", true, false, t.base);
            button(self, p, Up, "\u{e74a}", true, false, t.base);
            button(self, p, Down, "\u{e74b}", true, false, t.base);
        } else {
            if v.focus.get() == Some(Caption) {
                focus_ring(p, l.r(Caption), 16);
            } else if v.hover.get() == Some(Caption) {
                p.pill(a, b, width, height, 16, t.field, t.base);
            }
            v.caption.borrow_mut().draw(self, p, l);
            p.text(
                a + width - 44,
                b,
                44,
                height,
                "\u{e70e}",
                ICON,
                t.accent,
                DT_CENTER,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_is_masked_multiline_and_grapheme_safe() {
        let text = format!(
            "{}\u{1f469}\u{200d}\u{1f4bb}\n\nсекрет\nФиниш",
            "а".repeat(499)
        );
        let offset = text.split("секрет").next().unwrap().encode_utf16().count();
        let fmt = serde_json::json!({"text":text,"entities":[{"offset":offset,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]});
        let cap = CaptionText::new(&text, &fmt);
        assert!(cap.compact.ends_with('…'));
        assert!(!cap.compact.contains('👩'));
        assert!(cap.full.contains("👩‍💻\n\n••••••\nФиниш"));
        assert!(!cap.full.contains("секрет"));
        assert_ne!(date(1700000000, ""), date(1700086400, ""));
    }
}
