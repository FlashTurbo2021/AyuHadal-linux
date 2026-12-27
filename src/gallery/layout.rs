//! One set of half-open rectangles for painting, keyboard focus, MSAA and mouse.
use super::*;

pub(super) type Box4 = [i32; 4];
pub(super) fn contains(r: Box4, x: i32, y: i32) -> bool {
    crate::composer_geometry::contains(r, x, y)
}
pub(super) fn px(g: Geo, [x, y, w, h]: Box4) -> RECT {
    g.rect(x, y, w, h)
}
#[cfg(test)]
pub(super) fn center([x, y, w, h]: Box4) -> (i32, i32) {
    (x + w / 2, y + h / 2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Close,
    Previous,
    Next,
    Play,
    Position,
    Sound,
    Volume,
    Minus,
    Plus,
    Original,
    Fit,
    Caption,
    Up,
    Down,
    Source,
    Save,
    Retry,
    Info,
}
use Command::*;
pub(super) const ORDER: [Command; 18] = [
    Close, Previous, Next, Play, Position, Sound, Volume, Minus, Plus, Original, Fit, Caption, Up,
    Down, Source, Save, Retry, Info,
];
#[derive(Clone, Copy, Default)]
pub(super) struct Layout {
    pub stage: Box4,
    pub top: Box4,
    pub panel: Box4,
    pub caption: Box4,
    pub status: Box4,
    pub error: Box4,
    pub value: Box4,
    pub level: Box4,
    pub controls: [Box4; ORDER.len()],
    pub line_height: i32,
}
impl Layout {
    pub fn r(&self, c: Command) -> Box4 {
        self.controls[c as usize]
    }
    pub fn visible(&self, c: Command) -> bool {
        self.r(c)[2] > 0
    }
    pub fn at(&self, x: i32, y: i32) -> Option<Command> {
        ORDER.iter().copied().find(|&c| contains(self.r(c), x, y))
    }
    // The full hit area is generous. Only the inset rail maps to time/volume.
    pub fn rail(&self, c: Command) -> (i32, i32, i32) {
        let [x, y, w, h] = self.r(c);
        (x + 8, y + h / 2, (w - 16).max(1))
    }
    pub fn ratio(&self, c: Command, g: Geo, x: i32) -> f64 {
        let (left, _, width) = self.rail(c);
        let start = g.s(left);
        let end = g.s(left + width);
        (f64::from(x - start) / f64::from((end - start).max(1))).clamp(0., 1.)
    }
    pub fn new(
        g: Geo,
        video: bool,
        silent: bool,
        caption: bool,
        expanded: bool,
        save: bool,
        source: bool,
        error: bool,
        retry: bool,
        scale: u16,
    ) -> Self {
        let compact = g.w < 660;
        let edge = if compact { 8 } else { 16 };
        let w = (g.w - 2 * edge).clamp(1, 1040);
        let x = (g.w - w) / 2;
        let line_height = if scale >= 120 { 26 } else { 22 };
        let stacked = video && !silent && w < 536;
        let controls_h = if error {
            72
        } else if video {
            if stacked {
                144
            } else {
                92
            }
        } else if compact {
            108
        } else {
            72
        };
        let text_h = if !caption {
            0
        } else if !expanded {
            44
        } else {
            let available = (g.h - edge - controls_h - 84 - if error { 136 } else { 72 }).max(100);
            (((g.h / 3).clamp(104, 288) / line_height).max(4) * line_height + 12).min(available)
        };
        let bar = controls_h + text_h;
        let y = g.h - edge - bar;
        let mut l = Self {
            top: [edge, 12, g.w - edge * 2, 48],
            panel: [x, y, w, bar],
            stage: [68, 72, (g.w - 136).max(1), (y - 84).max(1)],
            line_height,
            ..Default::default()
        };
        let buttons = &mut l.controls;
        buttons[Close as usize] = [g.w - edge - 48, 12, 48, 48];
        let mut right = g.w - edge - 60;
        for (c, on, width) in [
            (Save, save, if scale > 110 { 190 } else { 158 }),
            (Source, source, if scale > 110 { 172 } else { 148 }),
        ] {
            if on {
                let b = if compact || (video && g.w < 760) {
                    44
                } else {
                    width
                };
                right -= b;
                buttons[c as usize] = [right, 14, b, 44];
                right -= 8;
            }
        }
        l.status = [edge + 4, 10, (right - edge - 4).max(0), 52];
        let cy = l.stage[1] + l.stage[3] / 2;
        buttons[Previous as usize] = [12, cy - 24, 48, 48];
        buttons[Next as usize] = [g.w - 60, cy - 24, 48, 48];
        let control_y = y + if compact { 56 } else { 14 };
        let end = x + w - 16;
        let zoom_width = if scale >= 120 { 344 } else { 332 };
        let start = if compact { x + 16 } else { end - zoom_width };
        let info_end = if compact || error {
            x + w - 12
        } else {
            start - 16
        };
        buttons[Info as usize] = [
            x + 20,
            y + if compact && !error { 3 } else { 9 },
            (info_end - x - 20).max(1),
            52,
        ];
        if video && !error {
            // A full-length timeline stays useful even on short portrait screens.
            // Playback, time, metadata and volume have their own row below it.
            let row = y + 38;
            buttons[Position as usize] = [x + 12, y + 2, w - 24, 32];
            buttons[Play as usize] = [x + 16, row, 44, 44];
            let mut right = end;
            if !silent {
                if w >= 640 {
                    let width = if scale > 110 { 60 } else { 48 };
                    right -= width;
                    l.level = [right, row, width, 44];
                }
                let width = (w / 6).clamp(60, 124);
                right -= width;
                buttons[Volume as usize] = [right, row, width, 44];
                right -= 44;
                buttons[Sound as usize] = [right, row, 44, 44];
            }
            let ideal = if scale > 110 { 170 } else { 144 };
            let time_w = (right - x - 68 - if stacked { 0 } else { 104 }).clamp(1, ideal);
            l.value = [x + 68, row, time_w, 44];
            let info = x + 68 + time_w + 12;
            buttons[Info as usize] = if stacked {
                [x + 20, row + 46, w - 40, 52]
            } else {
                [info, row - 4, (right - info - 8).max(1), 52]
            };
        } else if !error {
            let s = if compact {
                x + (w - zoom_width) / 2
            } else {
                start
            };
            buttons[Minus as usize] = [s, control_y, 44, 44];
            l.value = [s + 44, control_y, 76, 44];
            buttons[Plus as usize] = [s + 120, control_y, 44, 44];
            buttons[Original as usize] = [s + 174, control_y, 58, 44];
            buttons[Fit as usize] = [s + 240, control_y, zoom_width - 240, 44];
        }
        if caption {
            let top = y + controls_h;
            l.caption = [
                x + 16,
                top + 6,
                w - if expanded { 142 } else { 72 },
                text_h - 12,
            ];
            if expanded {
                buttons[Caption as usize] = [x + w - 56, top, 44, 44];
                buttons[Up as usize] = [x + w - 108, top, 44, 44];
                buttons[Down as usize] = [x + w - 108, top + text_h - 44, 44, 44];
            } else {
                buttons[Caption as usize] = [x + 8, top, w - 16, 40];
            }
        }
        if error {
            let ew = l.stage[2].min(530);
            let eh = if retry { 136 } else { 90 };
            l.error = [(g.w - ew) / 2, cy - eh / 2, ew, eh];
            if retry {
                buttons[Retry as usize] = [g.w / 2 - 80, l.error[1] + 80, 160, 44];
            }
        }
        l
    }
    pub fn fit_caption(&mut self, natural: i32) {
        if natural > self.caption[3] {
            return;
        }
        self.controls[Up as usize] = [0; 4];
        self.controls[Down as usize] = [0; 4];
        let shrink = (self.caption[3] - natural.max(40)).max(0);
        self.caption[3] -= shrink;
        self.caption[1] += shrink;
        self.stage[3] += shrink;
        self.panel[1] += shrink;
        self.panel[3] -= shrink;
        self.value[1] += shrink;
        self.level[1] += shrink;
        self.error[1] += shrink / 2;
        for c in ORDER {
            if !self.visible(c) {
                continue;
            }
            match c {
                Previous | Next | Retry => self.controls[c as usize][1] += shrink / 2,
                Close | Save | Source => {}
                _ => self.controls[c as usize][1] += shrink,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Zoom {
    /// Physical display pixels per source pixel. Zero follows window fit.
    pub factor: f64,
    pub pan: [f64; 2],
}
impl Zoom {
    pub fn fit(stage: RECT, (w, h): (i32, i32)) -> f64 {
        ((stage.right - stage.left).max(1) as f64 / w.max(1) as f64)
            .min((stage.bottom - stage.top).max(1) as f64 / h.max(1) as f64)
            .min(1.)
    }
    pub fn scale(self, stage: RECT, size: (i32, i32)) -> f64 {
        self.factor.max(Self::fit(stage, size)).min(8.)
    }
    pub fn rect(self, stage: RECT, size: (i32, i32)) -> RECT {
        let scale = self.scale(stage, size);
        let span = |a: i32, b: i32, n: i32, pan: f64| {
            let length = ((n.max(1) as f64 * scale).round() as i32).max(1);
            let lo = (a as f64 + ((b - a - length) as f64) / 2. + pan).round() as i32;
            let x = if length <= b - a {
                a + (b - a - length) / 2
            } else {
                lo.clamp(b - length, a)
            };
            (x, x + length)
        };
        let (left, right) = span(stage.left, stage.right, size.0, self.pan[0]);
        let (top, bottom) = span(stage.top, stage.bottom, size.1, self.pan[1]);
        RECT {
            left,
            right,
            top,
            bottom,
        }
    }
    pub fn adjust(self, stage: RECT, size: (i32, i32), target: f64, anchor: (i32, i32)) -> Self {
        let fit = Self::fit(stage, size);
        if target <= fit + 0.000001 {
            return Self::default();
        }
        let old = self.rect(stage, size);
        let factor = target.clamp(fit, 8.);
        let offset = |a: i32, lo: i32, hi: i32, start: i32, end: i32, n: i32| {
            let fraction = (a.clamp(lo, hi) - lo) as f64 / (hi - lo).max(1) as f64;
            let x = a.clamp(lo, hi) as f64 - fraction * n as f64 * factor;
            x - ((start + end) as f64 - n as f64 * factor) / 2.
        };
        let pan = [
            offset(
                anchor.0,
                old.left,
                old.right,
                stage.left,
                stage.right,
                size.0,
            ),
            offset(
                anchor.1,
                old.top,
                old.bottom,
                stage.top,
                stage.bottom,
                size.1,
            ),
        ];
        Self { factor, pan }.shift(stage, size, (0, 0))
    }
    pub fn shift(mut self, stage: RECT, size: (i32, i32), delta: (i32, i32)) -> Self {
        let r = self.rect(stage, size);
        let clamp = |d: f64, v: i32, image: i32, viewport: i32| {
            let bound = ((image - viewport).max(0) as f64) / 2.;
            (d + v as f64).clamp(-bound, bound)
        };
        self.pan = [
            clamp(
                self.pan[0],
                delta.0,
                r.right - r.left,
                stage.right - stage.left,
            ),
            clamp(
                self.pan[1],
                delta.1,
                r.bottom - r.top,
                stage.bottom - stage.top,
            ),
        ];
        self
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_rails_share_hit_and_paint_geometry_on_portrait_and_desktop() {
        let disjoint = |[x, y, w, h]: Box4, [a, b, u, v]: Box4| {
            x + w <= a || a + u <= x || y + h <= b || b + v <= y
        };
        for dpi in [96, 120, 144, 168, 192, 240] {
            for (w, h) in [(320, 568), (432, 640), (540, 400), (710, 465), (1200, 780)] {
                let g = Geo::from_pixels(w * dpi / 96, h * dpi / 96, dpi);
                for scale in [90, 100, 130] {
                    for expanded in [false, true] {
                        for gif in [false, true] {
                            let mut l = Layout::new(
                                g, true, gif, true, expanded, true, true, false, false, scale,
                            );
                            assert_eq!(l.visible(Volume), !gif);
                            assert_eq!(l.visible(Sound), !gif);
                            assert!(l.stage[1] + l.stage[3] < l.panel[1]);
                            assert!(l.r(Position)[2] >= l.panel[2] - 24);
                            if expanded {
                                l.fit_caption(42);
                            }
                            for c in ORDER.into_iter().filter(|&c| l.visible(c)) {
                                let r = l.r(c);
                                let (cx, cy) = center(r);
                                assert_eq!(l.at(cx, cy), Some(c));
                                for d in ORDER.into_iter().filter(|&d| d != c && l.visible(d)) {
                                    assert!(disjoint(r, l.r(d)), "{c:?} {d:?} {w} {scale}");
                                }
                                assert!(disjoint(l.value, r), "{c:?} {w} {scale}");
                                if l.level[2] > 0 {
                                    assert!(disjoint(l.level, r));
                                }
                                if !matches!(c, Position | Volume) {
                                    continue;
                                }
                                let (left, mid, width) = l.rail(c);
                                for x in [left, left + width / 2, left + width] {
                                    let px = g.s(x);
                                    assert_eq!(l.at(g.hit_unit(px), mid), Some(c));
                                    let fraction = l.ratio(c, g, px);
                                    let painted =
                                        left + (f64::from(width) * fraction).round() as i32;
                                    assert!((x - painted).abs() <= 1);
                                }
                                assert_eq!(l.ratio(c, g, g.s(left) - 100), 0.);
                                assert_eq!(l.ratio(c, g, g.s(left + width) + 100), 1.);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn layout_zones_do_not_overlap_at_all_dpis() {
        for dpi in [96, 120, 144, 192] {
            for (w, h) in [(710, 465), (1100, 720), (1920, 1080)] {
                let g = Geo::from_pixels(w * dpi / 96, h * dpi / 96, dpi);
                for (video, gif) in [(false, false), (true, false), (true, true)] {
                    for expanded in [false, true] {
                        for scale in [90, 100, 130] {
                            let l = Layout::new(
                                g, video, gif, true, expanded, true, true, false, false, scale,
                            );
                            for (i, c) in ORDER.iter().copied().enumerate() {
                                if !l.visible(c) {
                                    continue;
                                }
                                let [x, y, w, h] = l.r(c);
                                assert!(x >= 0 && y >= 0 && x + w <= g.w && y + h <= g.h, "{c:?}");
                                assert_eq!(l.at(x + w / 2, y + h / 2), Some(c));
                                for &d in &ORDER[i + 1..] {
                                    if !l.visible(d) {
                                        continue;
                                    }
                                    let [a, b, u, v] = l.r(d);
                                    assert!(
                                        x + w <= a || a + u <= x || y + h <= b || b + v <= y,
                                        "{c:?} {d:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn native_size_anchor_and_drag_are_physical() {
        let size = (1280, 7500);
        let stage = RECT {
            left: 100,
            top: 25,
            right: 910,
            bottom: 925,
        };
        let start = Zoom::default();
        let initial = start.rect(stage, size);
        let zoom = start.adjust(stage, size, 1., (500, 350));
        let full = zoom.rect(stage, size);
        assert_eq!((full.right - full.left, full.bottom - full.top), size);
        let relative = |r: RECT| (350 - r.top) as f64 / (r.bottom - r.top) as f64;
        assert!((relative(full) - relative(initial)).abs() < 0.001);
        assert_eq!(
            zoom.shift(stage, size, (0, 10000)).rect(stage, size).top,
            stage.top
        );
        assert_eq!(
            zoom.shift(stage, size, (0, -10000))
                .rect(stage, size)
                .bottom,
            stage.bottom
        );
        assert_eq!(zoom.adjust(stage, size, 0., (500, 350)).factor, 0.);
    }
}
