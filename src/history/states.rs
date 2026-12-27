//! Short status surfaces. Measure the same face and DPI used to draw them.
use super::*;

/// Keep the unread boundary visually distinct from tappable calendar dates.
/// The two rules stop at the current reading column, even on a wide monitor.
pub(super) unsafe fn unread(p: &Pen, t: &Theme, lane: Lane, cy: i32) {
    let label = "Непрочитанные";
    let w = (p.label_width(label, BOLD, 26) + 24).min(lane.width());
    let x = lane.center(w);
    let line = (x - lane.left - 20).max(0);
    if line > 0 {
        let ink = super::post::tint(t.wall, t.accent, 92);
        for left in [x - line - 8, x + w + 8] {
            p.fill(left, cy, line, 1, ink);
            if let Some(frame) = p.underlay {
                frame.remember(p.g.rect(left, cy, line, 1), 0, ink);
            }
        }
    }
    p.pill(x, cy - 13, w, 26, 13, t.picked, t.wall);
    p.text(x + 6, cy - 13, w - 12, 26, label, BOLD, t.accent, DT_CENTER);
}

/// This request is also the source of truth for retry_page. The chronological
/// edge can change while a request is pending, so do not infer it from scroll.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Older,
    Newer,
    Target,
    Latest,
}

impl Page {
    fn for_chat(chat: &Chat) -> Self {
        let Some(request) = &chat.retry else {
            return Self::Latest;
        };
        let ex = &request["@extra"];
        if ex["reset"] == true {
            if crate::live::number(&ex["target"]) > 0 || crate::live::number(&ex["from"]) > 0 {
                Self::Target
            } else {
                Self::Latest
            }
        } else if ex["forward"] == true {
            Self::Newer
        } else {
            Self::Older
        }
    }

    fn loading(self) -> &'static str {
        match self {
            Self::Older => "Загружаю более ранние сообщения…",
            Self::Newer => "Загружаю новые сообщения…",
            Self::Target => "Перехожу к сообщению…",
            Self::Latest => "Загружаю историю…",
        }
    }

    fn error(self) -> (&'static str, &'static str) {
        match self {
            Self::Older => ("Ранние сообщения", "Не загружены"),
            Self::Newer => ("Новые сообщения", "Не загружены"),
            Self::Target => ("Переход к сообщению", "Не удался"),
            Self::Latest => ("Последние сообщения", "Не загружены"),
        }
    }
}

pub(crate) fn retry_name(chat: &Chat) -> String {
    let (page, error) = Page::for_chat(chat).error();
    format!("{page}. {error}. Повторить")
}

/// Short enough to fit on one line in normal layouts. The fallback wraps by
/// actual GDI metrics if a narrow viewport or a larger font requires it.
pub(super) unsafe fn chip(p: &Pen, t: &Theme, label: &str, center_y: i32, font: usize) -> BoxDip {
    let g = p.g;
    let room = (g.w - g.side - 40).max(1);
    let width = (p.label_width(label, font, 28) + 32).min(room);
    let x = g.side + (g.w - g.side - width) / 2;
    if width < room {
        let y = center_y - 14;
        p.pill(x, y, width, 28, 14, t.field, t.wall);
        p.text(x + 8, y, width - 16, 28, label, font, t.ink, DT_CENTER);
        return [x, y, width, 28];
    }

    let words: Vec<u16> = label.encode_utf16().collect();
    let flags = DT_NOPREFIX | DT_WORDBREAK | DT_CENTER;
    let mut area = g.rect(x + 12, 0, (width - 24).max(1), 0);
    let old = SelectObject(p.dc, p.fonts.0[font]);
    DrawTextW(
        p.dc,
        words.as_ptr(),
        words.len() as i32,
        &mut area,
        flags | DT_CALCRECT,
    );
    let h = ((area.bottom - area.top) * 96 + g.dpi - 1) / g.dpi + 12;
    let y = center_y - h / 2;
    p.pill(x, y, width, h, 16, t.field, t.wall);
    SetTextColor(p.dc, rgb(t.ink));
    let mut area = g.rect(x + 12, y + 6, (width - 24).max(1), h - 10);
    DrawTextW(p.dc, words.as_ptr(), words.len() as i32, &mut area, flags);
    SelectObject(p.dc, old);
    [x, y, width, h]
}

pub(super) unsafe fn page_notice(p: &Pen, t: &Theme, a: &App, chat: &Chat, top: i32) {
    let g = p.g;
    let state = Page::for_chat(chat);
    let [x, y, w, h] = crate::composer_geometry::retry_rect(g.w, g.side, top);
    if chat.loading {
        chip(p, t, state.loading(), y + h / 2, SMALL);
        return;
    }
    let (title, detail) = state.error();
    let action = format!(
        "Повторить ({})",
        a.shortcut_label(crate::hotkey_data::Action::Refresh)
    );
    let full = p.label_width(&action, BOLD, 32) + 24;
    let (label, key_width) = if full + p.label_width(title, SMALL, 20) + 36 <= w {
        (action.as_str(), full)
    } else {
        ("Повторить", p.label_width("Повторить", BOLD, 32) + 20)
    };
    let key_width = key_width.min(w / 2);
    let left = x + w - key_width - 8;
    p.pill(x, y, w, h, 16, t.field, t.wall);
    p.text(
        x + 12,
        y + 2,
        w - key_width - 28,
        20,
        title,
        SMALL,
        t.ink,
        DT_LEFT,
    );
    p.text(
        x + 12,
        y + 22,
        w - key_width - 28,
        20,
        detail,
        SMALL,
        t.danger,
        DT_LEFT,
    );
    let inner = Pen {
        underlay: None,
        ..*p
    };
    inner.pill(left, y + 6, key_width, 32, 16, t.picked, t.field);
    inner.text(left, y + 6, key_width, 32, label, BOLD, t.accent, DT_CENTER);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_describes_original_request_even_if_the_user_scrolled_away() {
        use serde_json::json;
        for (request, page) in [
            (json!({"from":20}), Page::Older),
            (json!({"from":90,"forward":true}), Page::Newer),
            (json!({"from":78,"reset":true,"target":78}), Page::Target),
            (json!({"from":0,"reset":true,"target":0}), Page::Latest),
        ] {
            let mut chat = Chat {
                retry: Some(json!({"@extra":request})),
                ..Default::default()
            };
            let original = chat.retry.clone();
            for loading in [true, false, true, false] {
                chat.loading = loading;
                chat.visible.set(Some((999, 50)));
                assert_eq!(Page::for_chat(&chat), page);
                assert!(retry_name(&chat).ends_with("Повторить"));
                assert_eq!(chat.retry, original);
            }
        }
    }
}
