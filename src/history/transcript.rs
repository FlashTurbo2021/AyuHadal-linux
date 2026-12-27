//! A transcript is plain message text. No automatic links, extra window,
//! persistent raster or playback hit area is associated with its contents.
use super::*;
use windows_sys::Win32::Foundation::RECT;

const GAP: i32 = 4;

pub(super) struct Text {
    layout: crate::rich_layout::Layout,
    width: i32,
    pub(super) h: i32,
    pub(super) last: i32,
}

impl Text {
    pub(super) unsafe fn new(p: &Pen, text: &str, width: i32) -> Box<Self> {
        let width = width.max(1);
        SelectObject(p.dc, p.fonts.0[BODY]);
        let layout = crate::rich_layout::Layout::new_sized(
            p.dc,
            text,
            &serde_json::Value::Null,
            p.g.s(width),
            p.g.dpi,
            &Default::default(),
            false,
            true,
            15.,
            false,
        );
        let dips =
            |n: i32| ((i64::from(n) * 96 + i64::from(p.g.dpi) - 1) / i64::from(p.g.dpi)) as i32;
        let h = GAP + dips(layout.height).max(FOOTER_H);
        let last = dips(layout.last_line_width());
        Box::new(Self {
            layout,
            width,
            h,
            last,
        })
    }

    pub(super) unsafe fn draw(&self, p: &Pen, x: i32, y: i32, viewport: RECT, ink: u32, bg: u32) {
        let r = p.g.rect(x, y + GAP, self.width, self.h - GAP + 2);
        if RectVisible(p.dc, &r) == 0 {
            return;
        }
        SelectObject(p.dc, p.fonts.0[BODY]);
        let _ = self.layout.draw(
            p,
            r,
            viewport,
            ink,
            bg,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            0,
            0,
        );
    }
}

impl Cache {
    pub(crate) fn speech_anchor(
        &mut self,
        id: i64,
        button_top: i32,
        latest: bool,
    ) -> Option<(i64, i32)> {
        let row = self.rows.get(&id)?;
        // The latest message normally sticks to the bottom. Keep the start
        // of a growing partial result visible instead. After the user scrolls
        // into the text ordinary history anchoring takes over.
        if (row.transcript.is_some() && !latest) || row.speech_h == 0 {
            return None;
        }
        let top = row.media_at(0, 0)[1] + row.mh - row.speech_h;
        self.speech_focus = Some(id);
        Some((id, button_top - top))
    }
}

pub(super) fn focus(y: i32, row: &Row, top: i32, bottom: i32) -> i32 {
    // Let a short answer fit without moving the player unnecessarily.
    // If even the video and the first lines cannot both fit, favour reading
    // from the beginning with the collapse button still visible.
    let start = row.media_at(0, 0)[1] + row.mh;
    let room = (bottom - top - row.speech_h).clamp(0, 84);
    let highest = (top + 4).min(bottom - room - start);
    y.min((bottom - row.h).max(highest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_moves_only_as_far_as_needed_and_keeps_the_first_line_visible() {
        let mut row = Row {
            mw: 224,
            mh: 252,
            speech_h: 28,
            h: 348,
            ..Default::default()
        };
        assert_eq!(focus(120, &row, 70, 670), 120);
        assert_eq!(focus(410, &row, 70, 670), 670 - row.h);
        row.h = 12000;
        assert_eq!(focus(410, &row, 70, 670), 74);
        let y = focus(100, &row, 70, 260);
        let start = y + row.media_at(0, 0)[1] + row.mh;
        assert!(start - row.speech_h >= 70 && start + 84 <= 260);
    }
}
