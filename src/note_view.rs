//! Native controls for voice messages and round videos. Hit testing uses
//! the full, unclipped playback surface, including during a captured drag.
use crate::{
    composer_geometry::contains,
    gdi::{Pen, ICON, SMALL, TINY_ICON},
    media::Attachment,
    visual_system::{fixed_rgb, high_contrast, resolve, text_scale},
    App,
};
use windows_sys::Win32::Graphics::Gdi::{RectVisible, DT_CENTER, DT_LEFT};

#[path = "history/note_surface.rs"]
mod surface;

type Rect = [i32; 4];
pub(crate) struct State<'a> {
    pub active: bool,
    pub playing: bool,
    pub loading: bool,
    pub converting: bool,
    pub error: &'a str,
    pub position: f64,
    pub duration: f64,
    pub rate: Option<&'static str>,
    pub frame: Option<&'a crate::clip_frame::Frame>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    Toggle,
    Rate,
    Seek(f64),
    Expand,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Controls {
    pub toggle: Rect,
    pub seek: Rect,
    pub rate: Option<Rect>,
    pub expand: Option<Rect>,
}

pub(crate) fn voice_size(room: i32, duration: i32) -> (i32, i32) {
    // Let longer recordings use more horizontal space without stretching
    // a short voice note over the whole conversation.
    let large = text_scale() > 110;
    let width = if large { 256 } else { 218 } + 2 * duration.clamp(0, 55);
    (width.min(room).max(1), if large { 54 } else { 48 })
}

pub(crate) fn video_side(room: i32) -> i32 {
    room.clamp(1, 224)
}

pub(crate) fn controls([x, y, w, h]: Rect, video: bool, rate: bool) -> Controls {
    if video {
        let d = w.min(h).max(1);
        let (cx, cy) = (x + w / 2, y + h / 2);
        let play = 48.min(d / 2);
        let button = 34.min(d / 4);
        let speed = if text_scale() > 110 { 52 } else { 44 }.min(d / 3);
        let target = 32.min(d / 3);
        return Controls {
            toggle: [cx - play / 2, cy - play / 2, play, play],
            // A keyboard or accessibility click here lands on the top of
            // the ring. Pointer input can use the entire circumference.
            seek: [cx - target / 2, cy - d / 2, target, 12.min(d / 4)],
            rate: rate.then_some([x + w - speed, y, speed, 28.min(button)]),
            expand: Some([x + w - button, y + h - button, button, button]),
        };
    }
    let large = text_scale() > 110;
    let button = if large { 44 } else { 40 }.min(h).min(w / 3).max(1);
    let left = x + button + 10;
    let speed = if large { 54 } else { 46 }.min((w - button - 30).max(0));
    let rate = (rate && speed >= 32).then_some([x + w - speed, y + (h - 30) / 2, speed, 30]);
    let right = rate.map_or(x + w, |r| r[0] - 7);
    Controls {
        toggle: [x, y + (h - button) / 2, button, button],
        seek: [left, y, (right - left).max(1), (h - 20).max(1)],
        rate,
        expand: None,
    }
}

fn polar([x, y, w, h]: Rect, px: i32, py: i32) -> (f64, f64) {
    let dx = f64::from(px) - f64::from(x + w / 2);
    let dy = f64::from(py) - f64::from(y + h / 2);
    (dx, dy)
}

fn angle(dx: f64, dy: f64) -> f64 {
    if dx == 0. && dy == 0. {
        return 0.;
    }
    (dx.atan2(-dy) / std::f64::consts::TAU).rem_euclid(1.)
}

pub(crate) fn seek_ratio(rect: Rect, x: i32, y: i32, video: bool, rate: bool) -> f64 {
    if video {
        let (dx, dy) = polar(rect, x, y);
        angle(dx, dy)
    } else {
        let [left, _, width, _] = controls(rect, false, rate).seek;
        ((f64::from(x) - f64::from(left)) / f64::from((width - 1).max(1))).clamp(0., 1.)
    }
}

pub(crate) fn hit(rect: Rect, x: i32, y: i32, video: bool, rate: bool) -> Action {
    if !contains(rect, x, y) {
        return Action::None;
    }
    let c = controls(rect, video, rate);
    let button = |r: Rect| {
        if !contains(r, x, y) {
            return false;
        }
        if !video {
            return true;
        }
        let (dx, dy) = polar(r, x, y);
        let half = f64::from((r[2] - r[3]).max(0)) / 2.;
        (dx.abs() - half).max(0.).hypot(dy) <= f64::from(r[2].min(r[3])) / 2. + 2.
    };
    if c.rate.is_some_and(button) {
        return Action::Rate;
    }
    if c.expand.is_some_and(button) {
        return Action::Expand;
    }
    if video {
        let (dx, dy) = polar(rect, x, y);
        let distance = dx.hypot(dy);
        let radius = f64::from(rect[2].min(rect[3])) / 2.;
        if distance > radius + 2. {
            return Action::None;
        }
        if distance >= radius - 14_f64.min(radius / 3.) {
            return Action::Seek(angle(dx, dy));
        }
    } else if contains(c.seek, x, y) {
        return Action::Seek(seek_ratio(rect, x, y, false, rate));
    }
    Action::Toggle
}

fn seconds(t: f64) -> f64 {
    if t.is_finite() {
        t.clamp(0., f64::from(i32::MAX))
    } else {
        0.
    }
}

fn clock(t: f64) -> String {
    let s = seconds(t) as i32;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// Older Windows releases lack the filled MDL2 icons. Inspect the selected
// native face once so those systems retain the original outline controls.
unsafe fn transport_icon(p: &Pen, playing: bool) -> &'static str {
    use windows_sys::Win32::Graphics::Gdi::{
        GetGlyphIndicesW, SelectObject, GGI_MARK_NONEXISTING_GLYPHS,
    };
    static SOLID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let solid = *SOLID.get_or_init(|| {
        let old = SelectObject(p.dc, p.fonts.0[ICON]);
        if old.is_null() {
            return false;
        }
        let mut glyphs = [0u16; 2];
        let count = GetGlyphIndicesW(
            p.dc,
            [0xf5b0u16, 0xedb4].as_ptr(),
            2,
            glyphs.as_mut_ptr(),
            GGI_MARK_NONEXISTING_GLYPHS,
        );
        SelectObject(p.dc, old);
        count == 2 && glyphs.iter().all(|&id| id != 0 && id != u16::MAX)
    });
    match (playing, solid) {
        (false, true) => "\u{f5b0}",
        (true, true) => "\u{edb4}",
        (false, false) => "\u{e768}",
        (true, false) => "\u{e769}",
    }
}

impl State<'_> {
    fn with_duration(mut self, item: &Attachment) -> Self {
        if seconds(self.duration) == 0. && item.duration > 0 {
            self.duration = f64::from(item.duration);
        }
        self
    }

    fn elapsed(&self) -> f64 {
        if !self.active {
            return 0.;
        }
        let duration = seconds(self.duration);
        let position = seconds(self.position);
        if duration > 0. {
            position.min(duration)
        } else {
            position
        }
    }
    fn progress(&self) -> f64 {
        let length = seconds(self.duration);
        if length > 0. {
            self.elapsed() / length
        } else {
            0.
        }
    }
    unsafe fn glyph(&self, p: &Pen) -> &'static str {
        if !self.error.is_empty() {
            "\u{e72c}"
        } else if self.converting || self.loading {
            "\u{e711}"
        } else {
            transport_icon(p, self.playing)
        }
    }
    fn status(&self, room: i32) -> String {
        let compact = room < if text_scale() > 110 { 117 } else { 94 };
        if !self.error.is_empty() {
            return if room >= if text_scale() > 110 { 176 } else { 142 } {
                "Ошибка · Повторить"
            } else {
                "Повторить"
            }
            .into();
        }
        if self.converting {
            return "Подготовка…".into();
        }
        if self.loading {
            return "Загрузка…".into();
        }
        let duration = seconds(self.duration);
        if self.active && (self.playing || self.elapsed() > 0.) {
            let elapsed = clock(self.elapsed());
            if compact || duration <= 0. {
                return elapsed;
            }
            let end = clock(duration);
            let need =
                (elapsed.len() + end.len()) as i32 * if text_scale() > 110 { 10 } else { 8 } + 18;
            if need > room {
                return elapsed;
            }
            return format!("{elapsed} / {end}");
        }
        if duration > 0. {
            clock(duration)
        } else {
            "–:––".into()
        }
    }
}

fn mixed(bg: u32, fg: u32, weight: u32) -> u32 {
    if high_contrast() {
        return crate::view::theme().field;
    }
    fixed_rgb(crate::spoiler_data::mix(resolve(bg), resolve(fg), weight))
}

pub(crate) unsafe fn paint_voice(
    p: &Pen,
    item: &Attachment,
    rect: Rect,
    bg: u32,
    state: State<'_>,
) {
    let [x, y, w, h] = rect;
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    let state = state.with_duration(item);
    let t = crate::view::theme();
    let controls = controls(rect, false, state.rate.is_some());
    let [left, top, d, _] = controls.toggle;
    let (button, icon) = if !state.error.is_empty() {
        (t.danger, crate::visual_system::on_accent(t.danger))
    } else {
        (t.accent, t.on_accent)
    };
    p.pill(left, top, d, d, d / 2, button, bg);
    let glyph = state.glyph(p);
    p.text(
        left + i32::from(matches!(glyph, "\u{e768}" | "\u{f5b0}")),
        top,
        d,
        d,
        glyph,
        ICON,
        icon,
        DT_CENTER,
    );
    let [sx, sy, sw, sh] = controls.seek;
    let played = (state.progress() * f64::from(sw)).round() as i32;
    let track = if high_contrast() {
        t.secondary
    } else {
        mixed(bg, t.accent, 104)
    };
    if item.waveform.is_empty() {
        let line_y = sy + sh / 2 - 2;
        p.pill(sx, line_y, sw, 4, 2, track, bg);
        if played > 0 {
            p.pill(sx, line_y, played, 4, 2, t.accent, track);
            if high_contrast() {
                p.fill(sx + (played - 2).max(0), line_y - 4, 2, 12, t.ink);
            }
        }
    } else {
        // Keep speech transients when downsampling Telegram's 5-bit data.
        // One batched raster copy draws the entire waveform at native DPI.
        surface::wave(
            p,
            controls.seek,
            &item.waveform,
            state.progress(),
            bg,
            t.accent,
            track,
        );
    }
    let label = state.status(sw);
    let ink = if !state.error.is_empty() {
        t.danger
    } else if state.active {
        t.accent
    } else {
        t.secondary
    };
    p.text(sx, sy + sh - 1, sw, 21, &label, SMALL, ink, DT_LEFT);
    if let (Some([rx, ry, rw, rh]), Some(speed)) = (controls.rate, state.rate) {
        let fill = mixed(bg, t.accent, if speed == "1×" { 28 } else { 49 });
        p.pill(rx, ry + 2, rw, rh - 4, (rh - 4) / 2, fill, bg);
        p.text(rx, ry, rw, rh, speed, SMALL, t.accent, DT_CENTER);
    }
}

/// Animated wallpapers exclude foreground content on their fast path.
/// A single large rectangle would leave a frozen square around the disk.
pub(crate) fn remember_circle(p: &Pen, [x, y, w, h]: Rect) {
    let Some(frame) = p.underlay else { return };
    let wall = crate::view::theme().wall;
    let mut previous = 0;
    // Conservative bounds of a circle at each band's widest chord.
    for (depth, inset) in [(6, 24), (16, 12), (29, 4)] {
        let pad = (w * inset / 100 - 1).max(0);
        let end = h * depth / 100;
        for top in [y + previous, y + h - end] {
            frame.remember(p.g.rect(x + pad, top, w - 2 * pad, end - previous), 0, wall);
        }
        previous = end;
    }
    frame.remember(p.g.rect(x, y + previous, w, h - 2 * previous), 0, wall);
}

pub(crate) fn remember_video(p: &Pen, rect: Rect, rate: bool) {
    let Some(frame) = p.underlay else { return };
    let wall = crate::view::theme().wall;
    remember_circle(p, rect);
    let c = controls(rect, true, rate);
    for [x, y, w, h] in [c.expand, c.rate].into_iter().flatten() {
        frame.remember(p.g.rect(x, y, w, h), 0, wall);
    }
}

pub(crate) unsafe fn archive_video(p: &Pen, rect @ [x, y, w, h]: Rect) {
    let t = crate::view::theme();
    surface::fallback(p, rect, t.base);
    p.text(
        x + 8,
        y,
        w - 16,
        h,
        "Видеосообщение",
        SMALL,
        t.secondary,
        DT_CENTER,
    );
}

pub(crate) unsafe fn paint_video(
    p: &Pen,
    a: &App,
    item: &Attachment,
    rect: Rect,
    bg: u32,
    state: State<'_>,
) {
    let [x, y, w, h] = rect;
    if w < 1 || h < 1 || RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    let state = state.with_duration(item);
    let t = crate::view::theme();
    let d = w.min(h);
    let (cx, cy) = (x + w / 2, y + h / 2);
    let size = (d - 12).max(1);
    let photo = [cx - size / 2, cy - size / 2, size, size];
    let frame = state.active
        && state
            .frame
            .is_some_and(|f| f.width() > 0 && f.height() > 0 && f.paint(p, photo, true));
    let thumb = !frame
        && a.preferences.get().effective_thumbnails()
        && item.thumb.as_ref().is_some_and(|f| {
            f.id != item.file.id && a.media_tile_preview(p, f, photo, (size + 1) / 2)
        });
    if !frame && !thumb {
        surface::fallback(p, photo, mixed(bg, t.accent, 34));
    }
    if d < 84 {
        return;
    }
    let contrast = high_contrast();
    let label_ink = if contrast { t.ink } else { fixed_rgb(0xffffff) };
    let ring = if state.error.is_empty() {
        t.accent
    } else {
        t.danger
    };
    let track = if contrast {
        t.line
    } else {
        mixed(bg, t.accent, if state.active { 72 } else { 49 })
    };
    let c = controls(rect, true, state.rate.is_some());
    let playing = state.playing && !state.loading && !state.converting && state.error.is_empty();
    let painted = surface::video(p, rect, state.progress(), ring, track, |surface| {
        // Keep the subject clear during playback. The pause glyph moves into
        // the time badge while the entire inner disk remains the toggle.
        if !playing {
            let [bx, by, bw, bh] = c.toggle;
            surface.plate(p, c.toggle);
            let glyph = state.glyph(p);
            p.text(
                bx + i32::from(matches!(glyph, "\u{e768}" | "\u{f5b0}")),
                by,
                bw,
                bh,
                glyph,
                ICON,
                label_ink,
                DT_CENTER,
            );
        }
        if let Some(full) = c.expand {
            let [fx, fy, fw, fh] = full;
            surface.plate(p, full);
            p.text(fx, fy, fw, fh, "\u{e740}", TINY_ICON, label_ink, DT_CENTER);
        }
        if let (Some(speed), Some(rate)) = (state.rate, c.rate) {
            let [rx, ry, rw, rh] = rate;
            surface.plate(p, rate);
            p.text(rx, ry, rw, rh, speed, SMALL, label_ink, DT_CENTER);
        }
        if d >= 128 {
            let badge_h = if text_scale() > 110 { 24 } else { 22 };
            let icon_w = if playing { 17 } else { 0 };
            let room = (d * 3 / 5 - 14 - icon_w).max(1);
            let label = state.status(room);
            let text_w = if label.is_ascii() {
                let digit = if text_scale() > 110 { 10 } else { 8 };
                label
                    .bytes()
                    .map(|b| {
                        if b.is_ascii_digit() {
                            digit
                        } else {
                            digit / 2 + 1
                        }
                    })
                    .sum::<i32>()
            } else {
                p.label_width(&label, SMALL, badge_h) + 2
            };
            let badge_w = (text_w.min(room) + 14 + icon_w).max(44);
            let left = cx - badge_w / 2;
            let top = cy + d / 4 - badge_h / 2;
            surface.plate(p, [left, top, badge_w, badge_h]);
            if playing {
                p.text(
                    left + 6,
                    top,
                    icon_w,
                    badge_h,
                    transport_icon(p, true),
                    TINY_ICON,
                    label_ink,
                    DT_CENTER,
                );
            }
            p.text(
                left + icon_w,
                top,
                badge_w - icon_w,
                badge_h,
                &label,
                SMALL,
                label_ink,
                DT_CENTER,
            );
        }
    });
    if !painted {
        // Preserve the main control if GDI cannot allocate the alpha bitmap.
        let [bx, by, bw, bh] = c.toggle;
        surface::fallback(p, c.toggle, t.accent);
        p.text(bx, by, bw, bh, state.glyph(p), ICON, t.on_accent, DT_CENTER);
        if let Some([ex, ey, ew, eh]) = c.expand {
            p.pill(ex, ey, ew, eh, ew / 2, t.field, bg);
            p.text(ex, ey, ew, eh, "\u{e740}", TINY_ICON, t.accent, DT_CENTER);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SpeechButton {
    kind: crate::speech_ui::Button,
    label: &'static str,
    icon: &'static str,
    icon_w: i32,
    width: i32,
}

impl SpeechButton {
    // Measured once with the row, not on audio ticks or scroll paints.
    pub(crate) unsafe fn new(p: &Pen, kind: crate::speech_ui::Button, room: i32, h: i32) -> Self {
        use crate::speech_ui::Button::*;
        let (icon, normal, short) = match kind {
            Start => ("\u{e8a5}", "Расшифровать", "В текст"),
            Show => ("\u{e70d}", "Показать текст", "Текст"),
            Collapse => ("\u{e70e}", "Свернуть", "Скрыть"),
            Checking => ("\u{e823}", "Проверка…", "Ждём…"),
            Running => ("\u{e823}", "Распознавание…", "Обработка…"),
            Partial => ("\u{e70d}", "Часть текста", "Текст"),
            HidePartial => ("\u{e70e}", "Распознавание…", "Обработка…"),
            Refreshing => ("\u{e895}", "Обновление…", "Ждём…"),
            Refresh => ("\u{e72c}", "Обновить", "Обновить"),
            Retry => ("\u{e72c}", "Повторить", "Повторить"),
        };
        let room = room.max(1);
        let icon_w = p.label_width(icon, TINY_ICON, h) + 5;
        let mut width = p.label_width(normal, SMALL, h);
        let mut label = normal;
        if width + icon_w + 20 > room && normal != short {
            label = short;
            width = p.label_width(short, SMALL, h);
        }
        let icon_w = if width + icon_w + 14 <= room {
            icon_w
        } else if width + 8 <= room {
            0
        } else {
            label = "";
            width = 0;
            icon_w
        };
        Self {
            kind,
            label,
            icon,
            icon_w,
            width: (20 + icon_w + width).min(room),
        }
    }

    pub(crate) fn rect(self, x: i32, y: i32, h: i32) -> Rect {
        [x, y, self.width, h]
    }

    pub(crate) unsafe fn paint(self, p: &Pen, [x, y, w, h]: Rect, bg: u32, bare: bool) {
        if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
            return;
        }
        let t = crate::view::theme();
        let ink = if self.kind == crate::speech_ui::Button::Retry {
            t.danger
        } else {
            t.accent
        };
        let fill = if bare { t.field } else { mixed(bg, ink, 23) };
        let inset = if bare { 1 } else { 3 };
        p.pill(x, y + inset, w, h - 2 * inset, h / 2 - inset, fill, bg);
        if self.label.is_empty() {
            p.text(x, y, w, h, self.icon, TINY_ICON, ink, DT_CENTER);
            return;
        }
        if self.icon_w > 0 {
            p.text(
                x + 7,
                y,
                self.icon_w,
                h,
                self.icon,
                TINY_ICON,
                ink,
                DT_CENTER,
            );
        }
        p.text(
            x + 4 + self.icon_w,
            y,
            w - 8 - self.icon_w,
            h,
            self.label,
            SMALL,
            ink,
            DT_CENTER,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn center([x, y, w, h]: Rect) -> (i32, i32) {
        (x + w / 2, y + h / 2)
    }

    #[test]
    fn speech_controls_fit_the_reserved_strip_at_native_scales() {
        use crate::{
            gdi::{scale, Fonts, Geo},
            speech_ui::Button::*,
        };
        use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};
        unsafe {
            let original = text_scale();
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            assert!(!dc.is_null());
            for percent in crate::visual_data::TEXT_SCALES {
                crate::visual_system::set_text_scale(percent);
                for dpi in [96, 120, 144, 192] {
                    let fonts = Fonts::new(dpi);
                    let g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
                    let p = Pen {
                        dc,
                        g,
                        fonts: &fonts,
                        underlay: None,
                    };
                    let h = if percent > 110 { 32 } else { 28 };
                    for kind in [
                        Start,
                        Show,
                        Collapse,
                        Checking,
                        Running,
                        Partial,
                        HidePartial,
                        Refreshing,
                        Refresh,
                        Retry,
                    ] {
                        for room in [72, 86, 115, 145, 224] {
                            let b = SpeechButton::new(&p, kind, room, h);
                            assert!(b.width <= room);
                            if b.label.is_empty() {
                                assert!(b.icon_w <= b.width);
                            } else {
                                assert!(b.icon_w + 8 + p.label_width(b.label, SMALL, h) <= b.width);
                            }
                            if room == 224 {
                                assert!(!b.label.is_empty())
                            }
                        }
                    }
                }
            }
            crate::visual_system::set_text_scale(original);
            DeleteDC(dc);
        }
    }

    #[test]
    fn voice_drag_clamps_to_the_whole_waveform_and_never_uses_the_speed_slot() {
        let original = text_scale();
        for scale in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(scale);
            for room in [172, 214, 258, 340, 512] {
                for duration in [0, 5, 19, 600, i32::MAX] {
                    let (w, h) = voice_size(room, duration);
                    assert!(w <= room && h <= 54);
                    for rate in [false, true] {
                        let r = [321, -15, w, h];
                        let c = controls(r, false, rate);
                        let (x, y) = center(c.toggle);
                        assert_eq!(hit(r, x, y, false, rate), Action::Toggle);
                        assert_eq!(c.rate.is_some(), rate);
                        let [x, y, w, h] = c.seek;
                        assert!(x > c.toggle[0] + c.toggle[2] && w > 0);
                        assert_eq!(hit(r, x, y, false, rate), Action::Seek(0.));
                        assert_eq!(hit(r, x + w - 1, y + h - 1, false, rate), Action::Seek(1.));
                        assert_eq!(hit(r, x + w / 2, y + h + 2, false, rate), Action::Toggle);
                        assert_eq!(seek_ratio(r, i32::MIN, 100, false, rate), 0.);
                        assert_eq!(seek_ratio(r, i32::MAX, -100, false, rate), 1.);
                        if let Some(speed) = c.rate {
                            assert!(x + w < speed[0]);
                            let (sx, sy) = center(speed);
                            assert_eq!(hit(r, sx, sy, false, true), Action::Rate);
                            assert_ne!(hit(r, sx, sy, false, false), Action::Rate);
                        }
                    }
                }
            }
        }
        crate::visual_system::set_text_scale(original);
    }

    #[test]
    fn round_video_uses_clockwise_seek_and_ignores_the_clear_corners() {
        for side in [152, 183, 224] {
            let r = [12, -44, side, side];
            let d = side / 2 - 3;
            let (x, y) = center(r);
            assert_eq!(hit(r, x, y, true, false), Action::Toggle);
            for (dx, dy, ratio) in [(0, -d, 0.), (d, 0, 0.25), (0, d, 0.5), (-d, 0, 0.75)] {
                assert_eq!(hit(r, x + dx, y + dy, true, false), Action::Seek(ratio));
                assert_eq!(seek_ratio(r, x + 2 * dx, y + 2 * dy, true, false), ratio);
            }
            for ox in [0, side - 1] {
                for oy in [0, side - 1] {
                    assert_eq!(hit(r, r[0] + ox, r[1] + oy, true, false), Action::None);
                }
            }
            let c = controls(r, true, false);
            let (x, y) = center(c.expand.unwrap());
            assert_eq!(hit(r, x, y, true, false), Action::Expand);
            let (x, y) = center(c.seek);
            assert_eq!(hit(r, x, y, true, false), Action::Seek(0.));
            assert!(c.rate.is_none());
            let speed = controls(r, true, true).rate.unwrap();
            let (rx, ry) = center(speed);
            assert_eq!(hit(r, rx, ry, true, true), Action::Rate);
            assert_ne!(hit(r, rx, ry, true, false), Action::Rate);
            assert_eq!(hit(r, speed[0] + 1, ry, true, true), Action::Rate);
            assert!(seek_ratio(r, x - 1, y, true, false) > 0.99);
        }
    }

    #[test]
    fn note_progress_is_bounded_and_each_status_has_one_clock() {
        let mut s = State {
            active: false,
            playing: false,
            loading: false,
            converting: false,
            error: "",
            position: 8.2,
            duration: 19.,
            rate: None,
            frame: None,
        };
        assert_eq!(s.progress(), 0.);
        assert_eq!(s.status(200), "0:19");
        s.active = true;
        s.playing = true;
        assert_eq!(s.progress(), 8.2 / 19.);
        assert_eq!(s.status(200), "0:08 / 0:19");
        assert_eq!(s.status(60), "0:08");
        s.position = 23.;
        assert_eq!(s.progress(), 1.);
        s.position = f64::NAN;
        assert_eq!(s.progress(), 0.);
        s.duration = f64::INFINITY;
        assert_eq!(s.progress(), 0.);
        s.loading = true;
        assert_eq!(s.status(200), "Загрузка…");
        s.converting = true;
        assert_eq!(s.status(200), "Подготовка…");
        s.error = "Ошибка чтения";
        assert_eq!(s.status(200), "Ошибка · Повторить");
        assert_eq!(clock(3665.), "1:01:05");
    }
}
