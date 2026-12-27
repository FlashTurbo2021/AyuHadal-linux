use super::*;
use crate::composer_geometry::contains;
use RecordAction::*;

fn state<'a>(stage: Stage) -> State<'a> {
    State {
        kind: Kind::Voice,
        stage,
        status: "",
        elapsed: 3.0,
        limit: 300.0,
        peaks: &[],
        frame: None,
        playing: false,
        position: 0.0,
        duration: 12.0,
        held: false,
        cancel_drag: false,
        lock_drag: false,
        can_pause: true,
    }
}

fn overlaps([x, y, w, h]: Rect, [l, t, a, b]: Rect) -> bool {
    x < l + a && l < x + w && y < t + b && t < y + h
}

fn geo() -> Geo {
    Geo { w: 710, h: 465, side: 350, dpi: 96, extra: 0, counter: 0, channel_width: 0 }
}

#[test]
fn send_has_no_live_or_processing_target_even_during_release() {
    for (width, side) in [(710, 350), (710, 248), (998, 350), (1920, 360)] {
        for channel_width in [0, 590, 850] {
            for dpi in [96, 120, 144, 168, 192] {
                for extra in [0, 116] {
                    let g = Geo { w: width, side, dpi, extra, channel_width, ..geo() };
                    let send = state(Stage::Ready).buttons(g).find(|b| b.action == Send).unwrap().rect;
                    let (left, right) = g.axis();
                    for stage in [
                        Stage::Waiting,
                        Stage::Recording,
                        Stage::Paused,
                        Stage::Finishing,
                        Stage::Ready,
                        Stage::Error,
                    ] {
                        for held in [false, true] {
                            let mut s = state(stage);
                            s.held = held;
                            let buttons: Vec<_> = s.buttons(g).collect();
                            assert!(buttons.iter().any(|b| matches!(b.action, Cancel | Close)));
                            for (i, b) in buttons.iter().enumerate() {
                                let [x, y, w, h] = b.rect;
                                assert!(w >= 40 && h >= 40);
                                assert!(x >= left && x + w <= right);
                                assert!(y >= g.h - BOTTOM - extra - 48 && y + h <= g.h);
                                assert!(buttons[i + 1..].iter().all(|other| !overlaps(b.rect, other.rect)));
                                assert_eq!(overlaps(b.rect, send), b.action == Send);
                                assert!(!b.label.is_empty());
                                let px = g.s(x + w) - 1;
                                let py = g.s(y + h) - 1;
                                assert!(contains(b.rect, g.hit_unit(px), g.hit_unit(py)));
                            }
                            let has = |a| buttons.iter().any(|b| b.action == a);
                            assert_eq!(has(Send), stage == Stage::Ready);
                            assert_eq!(has(Preview), stage == Stage::Ready);
                            assert_eq!(has(Seek), stage == Stage::Ready);
                            assert_eq!(
                                has(Stop),
                                stage == Stage::Paused || stage == Stage::Recording && !held
                            );
                            assert_eq!(has(Pause), stage == Stage::Recording && !held);
                            assert_eq!(has(Resume), stage == Stage::Paused);
                            assert_eq!(has(Lock), stage == Stage::Recording && held);
                            assert_eq!(has(Retry), stage == Stage::Error);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn unavailable_pause_or_unknown_duration_never_leaves_a_dead_target() {
    let g = geo();
    let mut s = state(Stage::Recording);
    s.can_pause = false;
    assert!(!s.buttons(g).any(|b| b.action == Pause));
    assert!(s.buttons(g).any(|b| b.action == Stop));
    s.stage = Stage::Ready;
    for duration in [0., -1., f64::NAN, f64::INFINITY] {
        s.duration = duration;
        assert!(!s.buttons(g).any(|b| b.action == Seek));
    }
    s.duration = 1.;
    assert_eq!(s.buttons(g).find(|b| b.action == Seek).unwrap().rect, Layout::new(g, false).track);
}

#[test]
fn preview_stays_inside_history_and_preserves_the_video_aperture() {
    for g in [
        geo(),
        Geo { w: 1920, h: 1080, channel_width: 590, ..geo() },
        Geo { w: 1024, h: 590, extra: 116, ..geo() },
    ] {
        let (left, right) = g.axis();
        let bottom = g.h - BOTTOM - 48 - g.extra - 26;
        for top in [56, 104, 188] {
            for (sw, sh) in [(16, 9), (9, 16), (640, 480), (720, 720)] {
                let [x, y, w, h] = video::bounds(g, top, bottom, false, (sw, sh)).unwrap();
                assert!(x >= left + 8 && x + w <= right - 8);
                assert!(y >= top + 8 && y + h <= bottom - 8);
                assert!(((w - 6) * sh - (h - 6) * sw).abs() * 2 <= sw.max(sh));
                let circle = video::bounds(g, top, bottom, true, (sw, sh)).unwrap();
                assert_eq!(circle[2], circle[3]);
            }
        }
        assert!(video::bounds(g, bottom - 34, bottom, true, (1, 1)).is_none());
        assert!(video::bounds(g, bottom + 1, bottom, false, (16, 9)).is_none());
        assert!(video::bounds(g, 56, bottom, false, (0, 9)).is_none());
    }
}

#[test]
fn transparent_corners_and_live_frames_never_toggle_playback() {
    let mut s = state(Stage::Ready);
    let g = geo();
    let (top, bottom) = (56, 365);
    assert!(s.preview_rect(g, top, bottom).is_none());
    for kind in [Kind::Video, Kind::VideoNote] {
        s.kind = kind;
        s.stage = Stage::Ready;
        let [x, y, w, h] = s.preview_rect(g, top, bottom).unwrap();
        for (u, v) in [(x, y), (x + w - 1, y), (x, y + h - 1), (x + w - 1, y + h - 1), (x + w, y + h / 2)] {
            assert!(!s.preview_hit(g, top, bottom, u, v));
        }
        assert!(s.preview_hit(g, top, bottom, x + w / 2, y + h / 2));
        for stage in [Stage::Recording, Stage::Paused, Stage::Finishing, Stage::Waiting, Stage::Error] {
            s.stage = stage;
            assert!(!s.preview_hit(g, top, bottom, x + w / 2, y + h / 2));
            assert_eq!(
                s.preview_rect(g, top, bottom).is_none(),
                matches!(stage, Stage::Waiting | Stage::Error)
            );
        }
    }
}

#[test]
fn video_mask_obeys_shifted_back_buffer_and_partial_invalidation() {
    use crate::{clip_frame::Frame, gdi::Fonts};
    use std::{mem::zeroed, ptr::null_mut};
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let g = geo();
        let fonts = Fonts::new(g.dpi);
        let t = crate::view::theme();
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 400,
            biHeight: -300,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut pixels = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        assert!(!bmp.is_null() && !pixels.is_null());
        let original = SelectObject(dc, bmp);
        let p = Pen { dc, g, fonts: &fonts, underlay: None };
        for kind in [Kind::Video, Kind::VideoNote] {
            let frame = Frame::bgra(160, 90, [27, 127, 241, 255].repeat(160 * 90)).unwrap();
            let mut s = state(Stage::Recording);
            s.frame = Some(&frame);
            s.kind = kind;
            let [x, y, w, h] = s.preview_rect(g, 56, 365).unwrap();
            SetViewportOrgEx(dc, -x, -y, null_mut());
            p.fill(x, y, w, h, t.wall);
            let sentinel = GetPixel(dc, x, y);
            let saved = SaveDC(dc);
            assert_ne!(saved, 0);
            IntersectClipRect(dc, x, y, x + w / 2 + 1, y + h);
            s.paint_preview(&p, &t, 56, 365);
            RestoreDC(dc, saved);
            assert_eq!(GetPixel(dc, x + w / 2, y + h / 2), 0x001b7ff1);
            assert_eq!(GetPixel(dc, x, y), sentinel);
            assert_eq!(GetPixel(dc, x + 3 * w / 4, y + h / 2), sentinel);
        }
        SelectObject(dc, original);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}
