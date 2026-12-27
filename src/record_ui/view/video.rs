//! The preview lives in the available history area. It is never a child
//! window and does not own a bitmap, camera or player.
use super::*;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        CreateEllipticRgn, CreateRoundRectRgn, DeleteObject, ExtSelectClipRgn, LPtoDP, RectVisible,
        RestoreDC, SaveDC, RGN_AND,
    },
};

const BORDER: i32 = 3;

pub(super) fn bounds(g: Geo, top: i32, bottom: i32, circle: bool, size: (i32, i32)) -> Option<Rect> {
    let panel = Layout::new(g, false).panel;
    let top = top.max(crate::model::HEAD);
    let bottom = bottom.min(panel[1] - 4);
    let space = bottom - top;
    let max_w = (panel[2] - 16).min(416) - 2 * BORDER;
    let max_h = (space - 16).min(space * 4 / 5).min(264) - 2 * BORDER;
    if max_w < 64 || max_h < 64 {
        return None;
    }
    let (w, h) = if circle {
        let d = max_w.min(max_h).min(228);
        (d, d)
    } else {
        let (sw, sh) = size;
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let scaled = |a: i32, b: i32, d: i32| {
            ((i64::from(a) * i64::from(b) + i64::from(d / 2)) / i64::from(d)) as i32
        };
        if i64::from(max_w) * i64::from(sh) <= i64::from(max_h) * i64::from(sw) {
            (max_w, scaled(max_w, sh, sw))
        } else {
            (scaled(max_h, sw, sh), max_h)
        }
    };
    if w < 44 || h < 44 {
        return None;
    }
    let (w, h) = (w + 2 * BORDER, h + 2 * BORDER);
    Some([panel[0] + panel[2] - w - 8, bottom - h - 8, w, h])
}

fn radius(w: i32, h: i32, circle: bool) -> i32 {
    if circle {
        w.min(h) / 2
    } else {
        (w.min(h) * 6 / 100 + BORDER).clamp(4, 18)
    }
}

pub(super) fn contains(rect: Rect, circle: bool, x: i32, y: i32) -> bool {
    if !crate::composer_geometry::contains(rect, x, y) {
        return false;
    }
    let [left, top, w, h] = rect;
    let r = radius(w, h, circle);
    let dx = (2 * (x - left) + 1 - w).abs() - (w - 2 * r);
    let dy = (2 * (y - top) + 1 - h).abs() - (h - 2 * r);
    dx.max(0).pow(2) + dy.max(0).pow(2) <= (2 * r).pow(2)
}

/// Keep antialiased video alpha within a thin, opaque rim. Intersect the
/// original dirty region instead of replacing it. Skip the frame on failure.
unsafe fn clipped(p: &Pen, [x, y, w, h]: Rect, circle: bool, draw: impl FnOnce()) {
    let r = p.g.rect(x, y, w, h);
    if RectVisible(p.dc, &r) == 0 {
        return;
    }
    // The main back buffer shifts the viewport for a partial invalidation.
    // ExtSelectClipRgn expects device coordinates, unlike FillRect and text.
    let mut pts = [POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom }];
    if LPtoDP(p.dc, pts.as_mut_ptr(), 2) == 0 {
        return;
    }
    let [a, b] = pts;
    let region = if circle {
        CreateEllipticRgn(a.x, a.y, b.x, b.y)
    } else {
        let d = p.g.s(2 * radius(w, h, false));
        CreateRoundRectRgn(a.x, a.y, b.x + 1, b.y + 1, d, d)
    };
    if region.is_null() {
        return;
    }
    let saved = SaveDC(p.dc);
    if saved != 0 {
        if ExtSelectClipRgn(p.dc, region, RGN_AND) > 1 {
            draw()
        }
        RestoreDC(p.dc, saved);
    }
    DeleteObject(region);
}

pub(super) unsafe fn paint(s: &State, p: &Pen, t: &Theme, rect: Rect) {
    let circle = s.kind == Kind::VideoNote;
    let [x, y, w, h] = rect;
    clipped(p, rect, circle, || {
        p.fill(x, y, w, h, t.base);
        let frame = [x + BORDER, y + BORDER, w - 2 * BORDER, h - 2 * BORDER];
        let painted = s.frame.is_some_and(|f| f.paint(p, frame, circle));
        if !painted {
            let [x, y, w, h] = frame;
            clipped(p, frame, circle, || p.fill(x, y, w, h, t.field));
            let icon = if s.stage == Stage::Ready && !s.playing { "\u{e768}" } else { s.kind_icon() };
            let notice = s.stage == Stage::Recording && !s.status.is_empty() && w >= 150 && h >= 90;
            let offset = if notice { 14 } else { 0 };
            p.text(x, y - offset, w, h, icon, ICON, t.secondary, DT_CENTER);
            if notice {
                p.text(x + 4, y + h/2 + 5, w - 8, 24, s.status, SUB, t.secondary, DT_CENTER);
            }
        } else if s.stage == Stage::Ready && !s.playing && w.min(h) >= 88 {
            // Leave the central part of the frame unobstructed when paused.
            let (x, y) = (x + w / 2 - 18, y + h - 52);
            clipped(p, [x, y, 36, 36], true, || p.fill(x, y, 36, 36, t.base));
            p.text(x + 1, y, 36, 36, "\u{e768}", ICON, t.accent, DT_CENTER);
        }
    });
}
