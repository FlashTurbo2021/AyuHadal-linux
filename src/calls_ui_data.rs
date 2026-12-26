//! Geometry in DIPs, shared by native positioning and painting.
pub type Bounds = [i32; 4];

pub fn button_rects(w: i32, h: i32, n: usize, text_scale: u16) -> (i32, Vec<Bounds>) {
    if n == 0 {
        return (h - 12, Vec::new());
    }
    let zoom = i32::from(text_scale);
    let minimum = (114 * zoom / 100).clamp(128, 148);
    let capacity = ((w - 24) / (minimum + 8)).max(1) as usize;
    let rows = n.div_ceil(capacity);
    // Balance the grid. A single hang-up button should never be stretched
    // across the full width of a second row.
    let cols = n.div_ceil(rows);
    let height = (44 * zoom / 100 + 4).clamp(48, 62);
    let top = h - 16 - rows as i32 * (height + 8) + 8;
    let mut out = Vec::with_capacity(n);
    for row in 0..rows {
        let count = (n - row * cols).min(cols) as i32;
        let width = ((w - 24) / count - 8).clamp(1, 232);
        let x = (w - count * (width + 8) + 8) / 2;
        for col in 0..count {
            out.push([
                x + col * (width + 8),
                top + row as i32 * (height + 8),
                width,
                height,
            ]);
        }
    }
    (top, out)
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub title: Bounds,
    pub status: Bounds,
    pub code: Bounds,
    pub note: Bounds,
    pub stage: Bounds,
    pub panel: Bounds,
    pub participants: Bounds,
    pub list: Bounds,
}
impl Layout {
    pub fn new(w: i32, footer: i32, scale: u16, code: bool, note: bool, room: bool) -> Self {
        let zoom = i32::from(scale);
        let compact = footer < 260;
        let gap = if compact { 8 } else { 12 };
        let heading = if compact {
            (27 * zoom / 100).max(28)
        } else {
            (32 * zoom / 100).clamp(30, 42)
        };
        let line = if compact {
            (20 * zoom / 100).max(21)
        } else {
            (22 * zoom / 100 + 2).clamp(22, 31)
        };
        let title = [16, gap, w - 32, heading];
        let status = [16, gap + heading, w - 32, line];
        let mut y = status[1] + line;
        let mut extra = |show: bool| {
            let bounds = [16, y, w - 32, line];
            if show {
                y += line;
            }
            bounds
        };
        let code = extra(code);
        let note = extra(note);
        y += gap;
        let width = if room { (w / 3).clamp(168, 280) } else { 0 };
        let height = (footer - 12 - y).max(1);
        let stage = [16, y, w - 32 - if room { width + 12 } else { 0 }, height];
        let x = w - 16 - width;
        let panel = [x, y, width, height];
        let participants = [x + 8, y + 4, width - 16, line + 4];
        let list = [x + 8, y + line + 12, width - 16, (height - line - 20).max(1)];
        Self {
            title,
            status,
            code,
            note,
            stage,
            panel,
            participants,
            list,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_footer_stays_inside_window_and_never_overlaps() {
        for w in [499, 515, 680, 710, 860, 1200] {
            for h in [430, 465, 470, 630, 900] {
                for scale in [90, 100, 110, 125, 130] {
                    for n in 1..=9 {
                        let (top, buttons) = button_rects(w, h, n, scale);
                        let layout = Layout::new(w, top, scale, true, true, true);
                        assert_eq!(buttons.len(), n);
                        assert!(layout.stage[3] >= 56, "{layout:?} at {w}×{h}, {scale}%, {n}");
                        assert!(layout.list[3] >= 28);
                        assert_eq!(layout.stage[0] + layout.stage[2] + 12, layout.panel[0]);
                        assert_eq!(layout.stage[1] + layout.stage[3] + 12, top);
                        for (i, &[x, y, bw, bh]) in buttons.iter().enumerate() {
                            assert!(
                                x >= 16
                                    && y >= top
                                    && bw >= 128
                                    && bh >= 48
                                    && x + bw <= w - 16
                                    && y + bh <= h - 16
                            );
                            for &[bx, by, _, _] in &buttons[i + 1..] {
                                assert!(x + bw + 8 <= bx || y + bh + 8 <= by);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn empty_end_state_keeps_footer() {
        assert_eq!(button_rects(515, 470, 0, 100), (458, vec![]));
    }
}
