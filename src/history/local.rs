//! Deletion notices are part of the measured row. Only a visible local copy
//! needs a formatted date, and its original posting time stays in the footer.
use super::*;

const TITLE: &str = "Локальная копия";
const LINE: i32 = 20;

fn observed(message: &Message) -> i64 {
    crate::live::number(&message.format["archive_observed"])
}

fn detail(at: i64) -> String {
    if let Some((year, month, day)) = crate::live::day(at) {
        format!(
            "Удалено · {day:02}.{month:02}.{year} {}",
            crate::live::time(at)
        )
    } else {
        "Удалено из чата".to_owned()
    }
}

impl Cache {
    pub(crate) fn archive_name(&self, id: i64) -> String {
        let at = self
            .ghosts
            .lines
            .iter()
            .find(|line| line.data.id == id)
            .map_or(0, |line| observed(&line.data));
        if let Some((year, month, day)) = crate::live::day(at) {
            format!(
                "{TITLE} удалённого сообщения. Удаление замечено {day:02}.{month:02}.{year} в {}",
                crate::live::time(at)
            )
        } else {
            format!("{TITLE} удалённого сообщения")
        }
    }
}

/// One album keeps its mosaic and the original order of all of its tiles.
/// A separate marker and context menu identify each affected attachment.
pub(super) fn subject<'a>(message: &'a Message, album: &[&'a Message]) -> Option<&'a Message> {
    if album.is_empty() {
        return message.local_deleted.then_some(message);
    }
    album
        .iter()
        .copied()
        .filter(|m| m.local_deleted)
        .max_by_key(|m| observed(m))
}

/// Use fixed date placeholders on a cold layout so the observed time may
/// change without disturbing an existing scroll anchor or reflowing the text.
pub(super) unsafe fn geometry(p: &Pen, max_w: i32) -> (i32, i32) {
    let title = p.label_width(TITLE, SMALL, LINE);
    let date = p.label_width("30.08.2026 23:59", SMALL, LINE);
    let detail = p.label_width("Удалено · 30.08.2026 23:59", SMALL, LINE);
    let full = title + detail + p.label_width("  ·  ", SMALL, LINE) + 2 * PAD + 8;
    let room = max_w - 2 * PAD - 4;
    if full <= max_w {
        (full, LINE + 4)
    } else if room >= title.max(detail) {
        ((title.max(detail) + 2 * PAD + 8).min(max_w), 2 * LINE + 4)
    } else {
        (
            max_w,
            (3 + i32::from(room < title) + i32::from(room < date)) * LINE + 4,
        )
    }
}

impl Row {
    pub(super) fn notice_height(&self) -> i32 {
        self.header - self.names_height()
    }
    pub(super) fn names_height(&self) -> i32 {
        (i32::from(self.author.is_some()) + i32::from(self.forward_label.is_some())) * name_height()
    }
}

pub(super) unsafe fn notice(p: &Pen, t: &Theme, row: &Row, msg: &Message, x: i32, y: i32) {
    let height = row.notice_height();
    let left = x + PAD;
    let mut top = y + TOP + row.names_height();
    let width = row.w - 2 * PAD;
    if RectVisible(p.dc, &p.g.rect(left, top, width, height)) == 0 {
        return;
    }
    let at = observed(msg);
    let mut line = |label: &str, ink: u32| {
        p.text(left, top, width, LINE, label, SMALL, ink, DT_LEFT);
        top += LINE;
    };
    if height == LINE + 4 {
        line(&format!("{TITLE}  ·  {}", detail(at)), t.accent);
    } else if height == 2 * LINE + 4 {
        line(TITLE, t.accent);
        line(&detail(at), t.secondary);
    } else {
        if p.label_width(TITLE, SMALL, LINE) > width - 4 {
            line("Локальная", t.accent);
            line("копия", t.accent);
        } else {
            line(TITLE, t.accent);
        }
        if let Some((year, month, day)) = crate::live::day(at) {
            line("Удалено", t.secondary);
            let date = format!("{day:02}.{month:02}.{year}");
            let time = crate::live::time(at);
            if p.label_width("30.08.2026 23:59", SMALL, LINE) > width - 4 {
                line(&date, t.secondary);
                line(&time, t.secondary);
            } else {
                line(&format!("{date} {time}"), t.secondary);
            }
        } else {
            line("Удалено", t.secondary);
        }
    }
}

pub(super) unsafe fn tile_marker(p: &Pen, t: &Theme, [x, y, w, h]: BoxDip) {
    if h < 30 || w < 32 {
        return;
    }
    let (label, font, width) = if w >= 84 {
        ("Копия", SMALL, 72)
    } else {
        ("\u{e74d}", TINY_ICON, 24)
    };
    p.pill(x + 4, y + 4, width, 22, 10, t.field, t.base);
    p.text(x + 4, y + 4, width, 22, label, font, t.ink, DT_CENTER);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notice_never_uses_the_original_post_time_for_a_deletion() {
        let original = Message {
            id: 1,
            date: 1_700_000_000,
            ..Default::default()
        };
        let mut copy = Message {
            id: 2,
            local_deleted: true,
            ..original.clone()
        };
        assert!(subject(&original, &[]).is_none());
        assert_eq!(detail(observed(&copy)), "Удалено из чата");
        copy.format = serde_json::json!({"archive_observed":1_710_000_000});
        let album = [&original, &copy];
        let source = subject(&original, &album).unwrap();
        assert_eq!(source.id, 2);
        assert_eq!(observed(source), 1_710_000_000);
        assert!(detail(observed(source)).contains(&crate::live::time(1_710_000_000)));
        assert_eq!(source.date, original.date);
    }
}
