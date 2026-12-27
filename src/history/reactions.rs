//! A bounded layout for the chips above the discussion bar. Only the line
//! breaks are cached. Emoji, selection and labels stay live between frames.
use super::{
    post, scaled, views, visible_from, App, BoxDip, Message, Pen, CHIPS_H, FOOTER_GAP, PAD,
};
use crate::gdi::SUB;
use windows_sys::Win32::Graphics::Gdi::{RectVisible, DT_CENTER};

type Reaction = (String, i64, bool);
const MAX_LINES: usize = 3;
const GAP: i32 = 4;
const PITCH: i32 = CHIPS_H + GAP;
// Fewer than 18 chips per row at the 850 DIP maximum (44 DIP minimum
// width + spacing). Include a lookahead so a longer list always gets +N.
const TRACKED: usize = 18 * MAX_LINES + 1;

fn digits(count: i64) -> u8 {
    match count {
        ..=9 => 16,
        10..=99 => 22,
        100..=999 => 30,
        1_000..=9_999 => 39,
        _ => 47,
    }
}

pub(crate) fn reaction_key(values: &[Reaction]) -> [u8; TRACKED] {
    let mut key = [0; TRACKED];
    if values.len() == 1 {
        // The only chip can grow in place without reflowing a message.
        key[0] = digits(i64::MAX);
    } else {
        for (slot, (_, count, _)) in key.iter_mut().zip(values) {
            *slot = digits(*count);
        }
    }
    key
}

pub(super) fn reaction_chip(count: i64) -> i32 {
    28 + scaled(i32::from(digits(count)))
}

fn reserve(values: &[Reaction], index: usize) -> i32 {
    reaction_chip(if values.len() == 1 {
        i64::MAX
    } else {
        values[index].1
    })
}

pub(super) fn reaction_room(msg: &Message) -> i32 {
    // Let a short message grow to fit a few reactions. More reactions wrap,
    // instead of making a two-letter message as wide as the reading pane.
    let values = &msg.reactions;
    if values.is_empty() {
        return 0;
    }
    let n = values.len().min(4);
    (0..n).map(|i| reserve(values, i)).sum::<i32>() + (n as i32 - 1) * GAP + 2 * PAD
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Flow {
    ends: [u8; MAX_LINES],
    lines: u8,
    pub(super) shared: bool,
}

impl Flow {
    pub(super) fn new(msg: &Message, meta: i32, width: i32) -> Self {
        let values = &msg.reactions;
        let mut flow = Self::default();
        let room = (width - 2 * PAD).max(0);
        let shared_room = room - meta - FOOTER_GAP;
        if values.len() == 1 {
            return Self {
                ends: [1, 0, 0],
                lines: 1,
                shared: reserve(values, 0) <= shared_room,
            };
        }
        let more = scaled(40);
        let mut start = 0;
        while start < values.len() && usize::from(flow.lines) < MAX_LINES {
            let row = usize::from(flow.lines);
            let mut end = start;
            let mut used = 0;
            while end < values.len().min(TRACKED) {
                let next = used + if end == start { 0 } else { GAP } + reserve(values, end);
                if next > room {
                    break;
                }
                used = next;
                end += 1;
            }
            if end == values.len() {
                flow.shared = used <= shared_room;
                // If this row fills the lane, move the last chip to the time
                // row. Keep the three-line limit and preserve all visible chips.
                if !flow.shared
                    && row + 1 < MAX_LINES
                    && end - start > 1
                    && reserve(values, end - 1) <= shared_room
                {
                    end -= 1;
                }
            } else if row + 1 == MAX_LINES || start == end {
                // A tiny pane can fit just the summary. Never place it over
                // metadata or over a real reaction, even with 130% text.
                flow.shared = shared_room >= more
                    && (start == end || shared_room >= reserve(values, start) + GAP + more);
                let limit = if flow.shared { shared_room } else { room };
                while end > start && used + GAP + more > limit {
                    end -= 1;
                    used -= reserve(values, end) + if end == start { 0 } else { GAP };
                }
            }
            flow.ends[row] = end as u8;
            flow.lines += 1;
            if end == start {
                break;
            }
            start = end;
        }
        flow
    }

    pub(super) fn extra(self) -> i32 {
        i32::from(self.lines.saturating_sub(1)) * PITCH
    }

    // Layout and hit-testing iterate over the same cached breaks. A partial
    // repaint still needs the complete set of visible input targets.
    fn visit(
        self,
        values: &[Reaction],
        x: i32,
        last_y: i32,
        width: i32,
        mut visit: impl FnMut(BoxDip, Option<&Reaction>),
    ) {
        let mut start = 0;
        for (row, &end) in self.ends[..usize::from(self.lines)].iter().enumerate() {
            let y = last_y - self.extra() + row as i32 * PITCH;
            let mut left = x + PAD;
            let end = usize::from(end).min(values.len());
            for value in &values[start..end] {
                let chip = reaction_chip(value.1).min((width - 2 * PAD).max(0));
                visit([left, y, chip, CHIPS_H], Some(value));
                left += chip + GAP;
            }
            start = end;
            if row + 1 == usize::from(self.lines) && start < values.len() {
                let more = (x + width - PAD - left).clamp(0, scaled(40));
                if more > 0 {
                    visit([left, y, more, CHIPS_H], None);
                }
            }
        }
    }

    pub(super) unsafe fn paint(
        self,
        p: &Pen,
        app: &App,
        msg: &Message,
        [x, last_y, w, _]: BoxDip,
        bg: u32,
        viewport_top: i32,
        bottom: i32,
    ) {
        if self.lines == 0 || last_y - self.extra() >= bottom || last_y + CHIPS_H <= viewport_top {
            return;
        }
        let active = !msg.local_deleted
            && !msg.restricted
            && !msg.pending
            && !msg.failed
            && msg.id > 0
            && !app.locked.get()
            && {
                let m = app.model.borrow();
                m.ready && !m.demo && !m.bot && !m.stream
            };
        let clickable = active && app.ui.borrow().selected.is_empty();
        let t = crate::view::theme();
        let normal = post::tint(bg, t.accent, 33);
        self.visit(&msg.reactions, x, last_y, w, |rect, value| {
            let [left, y, chip, h] = rect;
            let Some(hit) = visible_from(rect, bottom, viewport_top) else {
                return;
            };
            if clickable {
                use crate::bot_social::{Action, Hit};
                let action = value.map_or(Action::ReactionsMore, |(emoji, _, _)| {
                    Action::Reaction(emoji.clone())
                });
                app.ui.borrow_mut().bot_social.hits.push(Hit {
                    rect: hit,
                    id: msg.id,
                    action,
                });
            }
            if RectVisible(p.dc, &p.g.rect(left, y, chip, h)) == 0 {
                return;
            }
            let Some((emoji, count, chosen)) = value else {
                let n = msg.reactions.len() - usize::from(self.ends[usize::from(self.lines) - 1]);
                let label = if n > 999 {
                    "…".into()
                } else {
                    format!("+{n}")
                };
                p.pill(left, y, chip, h, 14, normal, bg);
                p.text(left, y, chip, h, &label, SUB, t.accent, DT_CENTER);
                return;
            };
            let number = if *count >= 10_000 {
                views(*count)
            } else {
                count.to_string()
            };
            let emoji_label = app.reaction_label(emoji);
            let (fill, color) = if *chosen {
                (t.accent, t.on_accent)
            } else {
                (normal, t.ink)
            };
            p.pill(left, y, chip, h, 14, fill, bg);
            let icon = [left + 4, y + 4, 20, 20];
            if let Some(id) = crate::social::custom_id(emoji) {
                p.text(
                    icon[0],
                    icon[1],
                    icon[2],
                    icon[3],
                    &emoji_label,
                    SUB,
                    color,
                    DT_CENTER,
                );
                if active && !msg.protected {
                    app.custom_emoji_preview(p, id, icon, fill);
                }
            } else if !crate::rich_layout::draw_emoji(
                p.dc,
                p.g.rect(icon[0], icon[1], icon[2], icon[3]),
                &emoji_label,
                p.g.dpi,
                color,
                fill,
            ) {
                p.text(
                    icon[0],
                    icon[1],
                    icon[2],
                    icon[3],
                    &emoji_label,
                    SUB,
                    color,
                    DT_CENTER,
                );
            }
            p.text(left + 25, y, chip - 29, h, &number, SUB, color, DT_CENTER);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reactions(n: usize) -> Message {
        Message {
            reactions: (0..n).map(|i| (i.to_string(), 1, false)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn eight_chips_then_two_share_the_last_line_with_the_time() {
        let m = reactions(10);
        let flow = Flow::new(&m, 115, 430);
        assert_eq!(flow.ends, [8, 10, 0]);
        assert!(flow.shared);
        assert_eq!(flow.extra(), 32);
    }

    #[test]
    fn layout_key_tracks_only_count_widths_that_can_affect_wrapping() {
        let mut m = reactions(1);
        let one = reaction_key(&m.reactions);
        m.reactions[0] = ("👍".into(), 100_000, true);
        assert_eq!(reaction_key(&m.reactions), one);
        m.reactions.push(("🔥".into(), 9, false));
        let two = reaction_key(&m.reactions);
        assert_ne!(one, two);
        m.reactions[1] = ("❤".into(), 1, true);
        assert_eq!(reaction_key(&m.reactions), two);
        m.reactions[1].1 = 10;
        assert_ne!(reaction_key(&m.reactions), two);
        let mut m = reactions(80);
        let bounded = reaction_key(&m.reactions);
        m.reactions[70].1 = 4_000;
        assert_eq!(reaction_key(&m.reactions), bounded);
        m.reactions[0].1 = 4_000;
        assert_ne!(reaction_key(&m.reactions), bounded);
    }

    #[test]
    fn up_to_three_lines_keep_overflow_and_metadata_separate_at_all_scales() {
        let initial = crate::visual_system::text_scale();
        for scale in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(scale);
            for n in [0, 1, 2, 4, 10, 30, 80, 150] {
                let mut m = reactions(n);
                for (i, (_, count, _)) in m.reactions.iter_mut().enumerate() {
                    *count = [1, 23, 456, 7890, 987_654][i % 5];
                }
                for width in [112, 166, 224, 310, 430, 590, 850] {
                    for meta in [39, 115, 256] {
                        let f = Flow::new(&m, meta, width);
                        assert!(usize::from(f.lines) <= MAX_LINES);
                        let mut seen = 0;
                        let mut more = false;
                        let mut previous: Option<BoxDip> = None;
                        f.visit(&m.reactions, 30, 220, width, |r, value| {
                            assert!(!more, "summary must be the last control");
                            if let Some(value) = value {
                                assert_eq!(value, &m.reactions[seen]);
                                seen += 1;
                            } else {
                                more = true;
                            }
                            let [x, y, w, h] = r;
                            assert!(x >= 30 + PAD && w > 0 && x + w <= 30 + width - PAD);
                            assert!(y >= 220 - f.extra() && y <= 220 && h == CHIPS_H);
                            if f.shared && y == 220 {
                                assert!(x + w + FOOTER_GAP + meta <= 30 + width - PAD);
                            }
                            if let Some([px, py, pw, ph]) = previous {
                                assert!(py + ph <= y || (py == y && px + pw < x));
                            }
                            previous = Some(r);
                        });
                        assert_eq!(more, seen < n);
                        if n >= 80 {
                            assert!(more);
                        }
                    }
                }
            }
        }
        crate::visual_system::set_text_scale(initial);
    }
}
