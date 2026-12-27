//! Channel controls use the live post, even when a different album member
//! owns the caption. Only their presence affects the measured row height.
use super::*;
use crate::dialogs::Comments;

pub(super) fn discussion<'a>(msg: &'a Message, album: &[&'a Message]) -> Option<&'a Message> {
    if album.is_empty() {
        return msg.has_comments().then_some(msg);
    }
    album.iter().copied().find(|m| m.has_comments())
}

pub(super) fn bar_height() -> i32 {
    if crate::visual_system::text_scale() > 110 {
        42
    } else if crate::visual_system::compact_density() {
        34
    } else {
        38
    }
}

pub(crate) fn comment_label(count: i64) -> String {
    if count <= 0 {
        return "Прокомментировать".to_owned();
    }
    let word = match (count % 100, count % 10) {
        (11..=14, _) => "комментариев",
        (_, 1) => "комментарий",
        (_, 2..=4) => "комментария",
        _ => "комментариев",
    };
    format!("{count} {word}")
}

/// Blend resolved colors only. The high-contrast palette supplies its own
/// edges, so a custom tint must not override its foreground/background pair.
pub(super) fn tint(bg: u32, accent: u32, amount: u32) -> u32 {
    use crate::visual_system::{fixed_rgb, high_contrast, resolve};
    if high_contrast() {
        return crate::view::theme().field;
    }
    fixed_rgb(crate::spoiler_data::mix(
        resolve(bg),
        resolve(accent),
        amount,
    ))
}

pub(super) unsafe fn heading(
    p: &Pen,
    m: &Model,
    t: &Theme,
    msg: &Message,
    name: &str,
    name_width: i32,
    [x, y, w, _]: BoxDip,
    bg: u32,
    broadcast: bool,
    post: bool,
) {
    let h = name_height();
    let top = y + TOP - 1;
    if RectVisible(p.dc, &p.g.rect(x, top, w, h)) == 0 {
        return;
    }
    let room = w - 2 * PAD;
    // A verification mark belongs only to the actual chat identity. A signed
    // post sent as a user cannot inherit the surrounding channel's badge.
    let sender = if msg.sender_is_chat {
        msg.sender
    } else if msg.channel != 0 {
        msg.channel
    } else {
        msg.chat_id
    };
    let verified = !m.stream
        && Model::author_is_chat(msg)
        && !msg.local_deleted
        && !msg.sender_is_user
        && m.verified_chat(sender)
        && room >= 68;
    let badge = if m.stream {
        ""
    } else if broadcast {
        if msg.signature == name {
            ""
        } else {
            msg.signature.as_str()
        }
    } else if post {
        "канал"
    } else if Model::author_is_chat(msg) {
        "от имени чата"
    } else {
        msg.sender_tag.as_str()
    };
    let label = if badge.is_empty() || room < 104 {
        0
    } else {
        (room * 2 / 5).min(scaled(150))
    };
    let mark = if verified { 21 } else { 0 };
    let name_room = (room - mark - label - i32::from(label > 0) * 5).max(1);
    let color = if m.stream {
        t.accent
    } else {
        m.author_color(msg)
    };
    p.text(x + PAD, top, name_room, h, name, BOLD, color, DT_LEFT);
    if verified {
        let left = x + PAD + name_width.min(name_room) + 4;
        let ty = top + (h - 16) / 2;
        crate::chat_preview::verified_mark(p, [left, ty, 16, 16], bg);
    }
    if label > 0 {
        p.text(
            x + w - PAD - label,
            top,
            label,
            h,
            badge,
            SMALL,
            t.soft,
            DT_RIGHT,
        );
    }
}

struct Peer<'a> {
    name: &'a str,
    photo: Option<&'a crate::media::File>,
    accent: u64,
}

/// Do not request peer details to populate an avatar stack. Missing entries
/// are omitted. An unknown discussion gets the normal conversation glyph.
fn peer(m: &Model, id: i64) -> Option<Peer<'_>> {
    let chat = m.ids.get(&id).and_then(|&i| m.chats.get(i));
    let (name, photo, accent) = if id > 0 {
        let contact = chat.filter(|c| c.peer_user == id);
        (
            m.users.get(&id).or_else(|| contact.map(|c| &c.name)),
            m.user_photos.get(&id).or_else(|| contact?.photo.as_ref()),
            m.user_accents.get(&id).copied().or_else(|| contact?.accent),
        )
    } else {
        let c = chat.filter(|_| id < 0)?;
        (Some(&c.name), c.photo.as_ref(), c.accent)
    };
    let name = name.map_or("", String::as_str);
    if name.is_empty() && photo.is_none() {
        return None;
    }
    Some(Peer {
        name,
        photo,
        accent: accent.unwrap_or_else(|| id.unsigned_abs()),
    })
}

const FACE: i32 = 22;
const STEP: i32 = 16;

unsafe fn faces(
    p: &Pen,
    a: &App,
    m: &Model,
    t: &Theme,
    info: &Comments,
    x: i32,
    cy: i32,
    room: i32,
    bg: u32,
) -> i32 {
    if room < FACE || info.count == 0 || !a.preferences.get().effective_avatars() {
        return 0;
    }
    const FILLS: [u32; 7] = [
        0x5c4039, 0x4e5040, 0x4b4267, 0x344f45, 0x2f4f59, 0x304866, 0x594054,
    ];
    let y = cy - FACE / 2;
    let mut width = 0;
    for (i, &id) in info.recent.iter().take(3).enumerate() {
        if width + STEP > room || info.recent[..i].contains(&id) {
            continue;
        }
        let Some(peer) = peer(m, id) else { continue };
        let left = if width == 0 {
            x
        } else {
            x + width + STEP - FACE
        };
        let r = [left, y, FACE, FACE];
        let fill = FILLS[peer.accent as usize % FILLS.len()];
        // The rounded fill paints its corner background too. Clip the
        // overlapping portraits so they leave a circular one-DIP separator
        // instead of cutting a square out of the preceding face.
        let saved = if width != 0 {
            let bounds = p.g.rect(left - 1, y - 1, FACE + 2, FACE + 2);
            let clip = CreateEllipticRgn(bounds.left, bounds.top, bounds.right, bounds.bottom);
            let saved = if clip.is_null() { 0 } else { SaveDC(p.dc) };
            if saved != 0 {
                ExtSelectClipRgn(p.dc, clip, RGN_AND);
                p.fill(left - 1, y - 1, FACE + 2, FACE + 2, bg);
            }
            if !clip.is_null() {
                DeleteObject(clip);
            }
            saved
        } else {
            0
        };
        if !peer
            .photo
            .is_some_and(|photo| a.avatar_preview(p, photo, r))
        {
            p.pill(left, y, FACE, FACE, FACE / 2, fill, bg);
            let first = peer.name.chars().find(|c| c.is_alphanumeric());
            if let Some(first) = first {
                let mut buf = [0; 4];
                p.text(
                    left,
                    y + 1,
                    FACE,
                    FACE - 2,
                    first.encode_utf8(&mut buf),
                    SMALL,
                    t.ink,
                    DT_CENTER,
                );
            } else {
                p.text(left, y, FACE, FACE, "\u{e77b}", TINY_ICON, t.ink, DT_CENTER);
            }
        }
        if saved != 0 {
            RestoreDC(p.dc, saved);
        }
        width = left - x + FACE;
    }
    width
}

pub(super) unsafe fn comments(
    p: &Pen,
    a: &App,
    m: &Model,
    t: &Theme,
    msg: &Message,
    [x, y, w, h]: BoxDip,
    bg: u32,
    bottom: i32,
    viewport_top: i32,
) {
    let Some(info) = msg.comments.as_deref() else {
        return;
    };
    let Some(rect) = visible_from([x, y, w, h], bottom, viewport_top) else {
        return;
    };
    // Hit publication must not depend on the GDI invalidation rectangle.
    if a.ui.borrow().selected.is_empty() {
        a.ui.borrow_mut()
            .bot_social
            .hits
            .push(crate::bot_social::Hit {
                id: msg.id,
                rect,
                action: crate::bot_social::Action::Comments,
            });
    }
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    p.fill(x + PAD, y, w - 2 * PAD, 1, tint(bg, t.secondary, 42));
    let cy = y + h / 2;
    let mut left = x + PAD;
    let loading = a.discussion_pending(msg.chat_id, msg.id);
    let unread = info.unread && !loading;
    let right = x + w - PAD - 20 - if unread { 14 } else { 0 };
    let mut text = if loading {
        "Загрузка…".into()
    } else {
        comment_label(info.count)
    };
    let mut font = BOLD;
    let mut used = p.label_width(&text, font, h);
    if used > right - left - 28 {
        font = SMALL;
        if !loading && used > right - left - 8 {
            text = if info.count == 0 {
                "Обсудить".into()
            } else {
                format!("{} комм.", views(info.count))
            };
        }
        used = p.label_width(&text, font, h);
    }
    let room = right - left - used - 10;
    let width = if msg.protected || m.selected().is_some_and(|c| c.private) {
        0
    } else {
        faces(p, a, m, t, info, left, cy, room, bg)
    };
    if width > 0 {
        left += width + 9;
    } else if room >= 18 {
        p.text(left, y, 18, h, "\u{e8bd}", ICON, t.accent, DT_CENTER);
        left += 26;
    }
    p.text(left, y, right - left, h, &text, font, t.accent, DT_LEFT);
    if unread {
        p.pill((left + used).min(right) + 6, cy - 4, 8, 8, 4, t.accent, bg);
    }
    p.text(
        x + w - PAD - 14,
        y,
        16,
        h,
        "\u{e76c}",
        TINY_ICON,
        t.accent,
        DT_CENTER,
    );
}

pub(super) unsafe fn share(
    p: &Pen,
    a: &App,
    t: &Theme,
    id: i64,
    [x, y, w, h]: BoxDip,
    bottom: i32,
    viewport_top: i32,
) {
    let Some(button) = share_rect([x, y, w, h], p.g.w) else {
        return;
    };
    let [sx, sy, d, _] = button;
    if let Some(rect) = visible_from(button, bottom, viewport_top) {
        a.ui.borrow_mut().shares.push((id, rect));
        if RectVisible(p.dc, &p.g.rect(sx, sy, d, d)) == 0 {
            return;
        }
        p.pill(sx, sy, d, d, d / 2, t.field, t.wall);
        forward_arrow(p, t, sx + d / 2, sy + d / 2);
    }
}

// A small curved forward arrow. The Windows MailForward glyph also draws
// an envelope, so use the same bounded, DPI-aware raster as the reader icon.
unsafe fn forward_arrow(p: &Pen, t: &Theme, cx: i32, cy: i32) {
    use crate::visual_system::resolve;
    let r = p.g.rect(cx - 9, cy - 7, 18, 14);
    let w = (r.right - r.left).clamp(1, 64) as usize;
    let h = (r.bottom - r.top).clamp(1, 50) as usize;
    let (paper, ink) = (resolve(t.field), resolve(t.accent));
    let mut tile = [0u32; 64 * 50];
    for col in 0..w {
        let x = (col as f32 + 0.5) * 18. / w as f32;
        let (top, bottom) = if x < 9.5 {
            let u = (9.5 - x) / 9.5;
            let bend = 1. - (1. - u * u).sqrt();
            (3.6 + 10. * bend, 9.5 + 4.1 * bend)
        } else {
            let inset = (x - 9.5) * 6.7 / 8.5;
            (0.2 + inset, 13.6 - inset)
        };
        let y0 = top * h as f32 / 14.;
        let y1 = bottom * h as f32 / 14.;
        for row in 0..h {
            let y = row as f32;
            let cover = (y1.min(y + 1.) - y0.max(y)).max(0.);
            tile[row * w + col] = crate::spoiler_data::mix(paper, ink, (255. * cover + 0.5) as u32);
        }
    }
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w as i32;
    info.bmiHeader.biHeight = -(h as i32);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    StretchDIBits(
        p.dc,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        0,
        0,
        w as i32,
        h as i32,
        tile.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

fn share_rect([x, y, w, h]: BoxDip, viewport_width: i32) -> Option<BoxDip> {
    let spare = viewport_width - geom::GUTTER - (x + w);
    // At minimum width the lane leaves 32 DIP between post and scrollbar.
    // Keep a visible seam between the button and the interactive card.
    if spare < 32 {
        return None;
    }
    let d = if spare < 36 { 28 } else { 32 };
    Some([x + w + (spare - d).min(8), y + (h - d - 2).max(0), d, d])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_share_clears_post_and_scrollbar_at_the_minimum_width() {
        for (width, side) in [(710, 350), (710, 308), (1100, 310), (1440, 410)] {
            for requested in [590, 850] {
                let lane = Lane::new(width, side, requested, true);
                let [x, y, w, h] = share_rect([lane.left, 10, lane.width(), 60], width).unwrap();
                assert!(x > lane.right && x + w <= width - geom::GUTTER);
                assert!(w >= 28 && h == w && y >= 10 && y + h <= 70);
            }
        }
    }

    #[test]
    fn comments_inflect_and_zero_is_an_invitation() {
        assert_eq!(comment_label(0), "Прокомментировать");
        for n in [1, 21, 101] {
            assert_eq!(comment_label(n), format!("{n} комментарий"));
        }
        for n in [2, 4, 122] {
            assert_eq!(comment_label(n), format!("{n} комментария"));
        }
        for n in [5, 11, 12, 14, 111] {
            assert_eq!(comment_label(n), format!("{n} комментариев"));
        }
    }

    #[test]
    fn discussion_belongs_to_first_live_album_member_with_reply_info() {
        let mut first = Message {
            id: 8,
            channel_post: true,
            comments: Some(Box::new(Comments {
                count: 0,
                recent: Vec::new(),
                unread: false,
            })),
            ..Default::default()
        };
        let caption = Message {
            id: 9,
            comments: None,
            ..first.clone()
        };
        assert_eq!(discussion(&caption, &[&first, &caption]).unwrap().id, 8);
        assert!(discussion(&caption, &[]).is_none());
        first.local_deleted = true;
        assert!(discussion(&caption, &[&first, &caption]).is_none());
        first.local_deleted = false;
        first.restricted = true;
        assert!(discussion(&first, &[]).is_none());
        first.restricted = false;
        first.channel_post = false;
        assert!(discussion(&first, &[]).is_none());
    }
}
