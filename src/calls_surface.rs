//! Native children keep their window text, tab stops, roles and accessibility
//! state. The video surface paints only the changing image region.
use super::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};

pub(super) fn palette_key() -> (u32, u32) {
    let t = view::theme();
    (rgb(t.base), rgb(t.ink))
}

pub(super) unsafe fn set_text(hwnd: HWND, text: &str) -> bool {
    let mut old = [0u16; 1024];
    let len = GetWindowTextW(hwnd, old.as_mut_ptr(), old.len() as i32);
    if len >= 0 && old[..len as usize].iter().copied().eq(text.encode_utf16()) {
        return false;
    }
    SetWindowTextW(hwnd, accounts::wide(text).as_ptr());
    InvalidateRect(hwnd, null(), 0);
    true
}

impl Active {
    pub(super) fn status_line(&self) -> String {
        if self.phase != Phase::Connected {
            return self.label().into();
        }
        let mut line = if self.share.is_some() {
            String::new()
        } else {
            self.label().to_string()
        };
        if let Some(at) = self.connected {
            let n = at.elapsed().as_secs();
            if !line.is_empty() {
                line.push_str(" · ")
            }
            line.push_str(&format!("{:02}:{:02}", n / 60, n % 60));
        }
        let mut detail = |s: &str| {
            if !line.is_empty() {
                line.push_str(" · ")
            }
            line.push_str(s);
        };
        if self.muted && !self.receive_only() {
            detail("Микрофон выключен");
        }
        if let Some(x) = &self.share {
            detail(if x.stopping {
                "Остановка показа"
            } else if x.active {
                "Экран передаётся"
            } else {
                "Подготовка показа"
            });
        }
        line
    }

    pub(super) fn preview_allowed(&self, key: &calls_worker::FrameKey) -> bool {
        if !key.local {
            return true;
        }
        if key.screen {
            self.share
                .as_ref()
                .is_some_and(|x| x.active && !x.stopping && !x.stop.load(Ordering::Acquire))
        } else {
            self.camera
        }
    }
}

unsafe fn label(hwnd: HWND, dc: HDC) {
    let saved = SaveDC(dc);
    if saved == 0 {
        return;
    }
    let id = GetDlgCtrlID(hwnd) as usize;
    let t = view::theme();
    let mut r = client(hwnd);
    let list = id == CALL_PARTICIPANTS_LABEL;
    let color = match id {
        CALL_STATUS => t.accent,
        CALL_DETAIL => t.secondary,
        _ => t.ink,
    };
    let mut buf = [0u16; 1024];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    let bg = if list { t.field } else { t.base };
    SetDCBrushColor(dc, rgb(bg));
    FillRect(dc, &r, GetStockObject(DC_BRUSH));
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
    SetTextColor(dc, rgb(color));
    DrawTextW(
        dc,
        buf.as_ptr(),
        len,
        &mut r,
        DT_NOPREFIX | DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    RestoreDC(dc, saved);
}

pub(super) unsafe extern "system" fn label_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    match msg {
        WM_PAINT => {
            let mut p: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut p);
            label(hwnd, dc);
            EndPaint(hwnd, &p);
            0
        }
        WM_PRINTCLIENT => {
            label(hwnd, wp as HDC);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(label_proc), id);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Voice {
    Idle,
    Speaking,
    Muted,
}
impl Voice {
    fn suffix(self) -> &'static str {
        match self {
            Voice::Idle => "",
            Voice::Speaking => " · говорит",
            Voice::Muted => " · микрофон выключен",
        }
    }
}
#[derive(PartialEq, Eq)]
pub(super) struct Participant {
    pub id: i64,
    pub name: String,
    pub voice: Voice,
}
impl Participant {
    pub(super) fn label(&self) -> String {
        format!("{}{}", self.name, self.voice.suffix())
    }
}

pub(super) unsafe fn draw_participant(app: &App, lp: LPARAM) -> LRESULT {
    let Some(item) = (lp as *const DRAWITEMSTRUCT).as_ref() else {
        return 0;
    };
    if item.CtlID != CALL_PARTICIPANTS as u32 {
        return 0;
    }
    let hwnd = item.hwndItem;
    let dc = item.hDC;
    let saved = SaveDC(dc);
    if saved == 0 {
        return 0;
    }
    let t = view::theme();
    let selected = item.itemState & ODS_SELECTED != 0;
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let mut r = item.rcItem;
    SetDCBrushColor(dc, rgb(t.field));
    FillRect(dc, &r, GetStockObject(DC_BRUSH));
    if selected {
        InflateRect(&mut r, 0, -scale(2, dpi));
        gdi::rounded(dc, r, scale(12, dpi), t.picked, t.field);
    }
    let row = item.itemID as usize;
    let mut buf = [0u16; 512];
    let len = SendMessageW(hwnd, LB_GETTEXTLEN, row, 0);
    if len > 0 && len < buf.len() as isize {
        let n = SendMessageW(hwnd, LB_GETTEXT, row, buf.as_mut_ptr() as isize);
        if n > 0 {
            let mut bounds = r;
            InflateRect(&mut bounds, -scale(10, dpi), 0);
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
            SetTextColor(dc, rgb(if selected { t.accent } else { t.ink }));
            // The native string always contains the entire state. If the
            // combined label is too wide, reserve space for its indicator.
            let voice = match item.itemData {
                v if v == Voice::Speaking as usize => Voice::Speaking,
                v if v == Voice::Muted as usize => Voice::Muted,
                _ => Voice::Idle,
            };
            let mut size: SIZE = zeroed();
            let mut len = n as i32;
            let clipped = GetTextExtentPoint32W(dc, buf.as_ptr(), len, &mut size) != 0
                && size.cx > bounds.right - bounds.left;
            if row == 0 && clipped {
                // The native label remains “Все участники”.
                len = 3;
            } else if voice != Voice::Idle && clipped {
                len = (len - voice.suffix().encode_utf16().count() as i32).max(0);
                let center = (r.top + r.bottom) / 2;
                let start = bounds.right - scale(16, dpi);
                bounds.right = start - scale(6, dpi);
                if voice == Voice::Speaking {
                    for (i, h) in [6, 14, 9].into_iter().enumerate() {
                        let left = start + scale(5 * i as i32, dpi);
                        let h = scale(h, dpi);
                        let bar = RECT {
                            left,
                            top: center - h / 2,
                            right: left + scale(3, dpi),
                            bottom: center + (h + 1) / 2,
                        };
                        SetDCBrushColor(dc, rgb(t.accent));
                        FillRect(dc, &bar, GetStockObject(DC_BRUSH));
                    }
                } else {
                    let mut icon = RECT {
                        left: start,
                        right: start + scale(16, dpi),
                        ..r
                    };
                    let state = SaveDC(dc);
                    SetTextColor(dc, rgb(t.soft));
                    if let Some(font) = app
                        .calls
                        .try_borrow()
                        .ok()
                        .and_then(|s| s.ui.fonts.as_ref().map(|f| f.0[TINY_ICON]))
                    {
                        SelectObject(dc, font);
                        DrawTextW(
                            dc,
                            w!("\u{e720}"),
                            -1,
                            &mut icon,
                            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                        );
                        SelectObject(dc, GetStockObject(DC_PEN));
                        SetDCPenColor(dc, rgb(t.soft));
                        MoveToEx(
                            dc,
                            start + scale(1, dpi),
                            center - scale(7, dpi),
                            null_mut(),
                        );
                        LineTo(dc, start + scale(15, dpi), center + scale(7, dpi));
                    } else {
                        DrawTextW(
                            dc,
                            w!("×"),
                            -1,
                            &mut icon,
                            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                        );
                    }
                    RestoreDC(dc, state);
                }
            }
            DrawTextW(
                dc,
                buf.as_ptr(),
                len,
                &mut bounds,
                DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS,
            );
        }
    }
    if item.itemState & ODS_FOCUS != 0 {
        InflateRect(&mut r, -scale(3, dpi), -scale(3, dpi));
        DrawFocusRect(dc, &r);
    }
    RestoreDC(dc, saved);
    1
}

impl CallUi {
    // Weak references identify snapshots without retaining video pixels.
    fn frames_changed(
        &mut self,
        frames: &[(calls_worker::FrameKey, Arc<data::VideoFrame>)],
    ) -> bool {
        if frames.len() == self.thumbnails.len()
            && frames
                .iter()
                .zip(&self.thumbnails)
                .all(|((key, image), (old, ref_image))| {
                    key == old && Arc::as_ptr(image) == ref_image.as_ptr()
                })
        {
            return false;
        }
        self.thumbnails.clear();
        self.thumbnails.extend(
            frames
                .iter()
                .map(|(key, image)| (*key, Arc::downgrade(image))),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redraw_depends_on_new_images_and_retains_no_pixels() {
        let mut ui = CallUi::default();
        let key = calls_worker::FrameKey {
            local: false,
            screen: false,
            ssrc: 10,
        };
        let make = || {
            [(
                key,
                Arc::new(data::VideoFrame {
                    width: 1,
                    height: 1,
                    pixels: vec![0; 4],
                }),
            )]
        };
        let first = make();
        assert!(!ui.frames_changed(&[]));
        assert!(ui.frames_changed(&first));
        assert!(!ui.frames_changed(&first));
        assert_eq!(Arc::strong_count(&first[0].1), 1);
        drop(first);
        assert!(ui.thumbnails[0].1.upgrade().is_none());
        assert!(ui.frames_changed(&make()));
        assert!(ui.frames_changed(&[]));
        assert!(!ui.frames_changed(&[]));
    }
}

impl App {
    // The result window may outlive the call timer.
    pub(crate) unsafe fn refresh_call_style(&self) {
        let hwnd = self.calls.borrow().window;
        if !hwnd.is_null() && IsWindow(hwnd) != 0 {
            self.sync_call_controls(hwnd);
            RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }

    pub(super) unsafe fn update_call_window(&self, hwnd: HWND, changed: bool) {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return;
        }
        let (due, style_changed) = {
            let s = self.calls.borrow();
            (
                s.ui.last_sync
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1)),
                s.ui.scale != visual_system::text_scale() || s.ui.palette != Some(palette_key()),
            )
        };
        if changed || style_changed {
            self.sync_call_controls(hwnd);
            InvalidateRect(hwnd, null(), 0);
        } else if due && self.call_allowed() {
            // The one-second clock should not rebuild the room roster.
            let status = {
                let mut s = self.calls.borrow_mut();
                s.ui.last_sync = Some(Instant::now());
                s.call.as_ref().map(Active::status_line)
            };
            if let Some(status) = status {
                set_text(GetDlgItem(hwnd, CALL_STATUS as i32), &status);
            }
        }
        let mut s = self.calls.borrow_mut();
        let frames = s
            .call
            .as_ref()
            .and_then(|a| a.worker.as_ref())
            .map(|w| w.frames.snapshot())
            .unwrap_or_default();
        if s.ui.frames_changed(&frames) && !changed {
            let [x, y, w, h] = s.ui.layout.stage;
            let dpi = s.ui.dpi.max(96);
            let area = RECT {
                left: scale(x, dpi),
                top: scale(y, dpi),
                right: scale(x + w, dpi),
                bottom: scale(y + h, dpi),
            };
            InvalidateRect(hwnd, &area, 0);
        }
    }

    pub(super) unsafe fn render_call(&self, hwnd: HWND, dc: HDC) {
        let bounds = client(hwnd);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let g = Geo::from_pixels(bounds.right, bounds.bottom, dpi);
        let t = view::theme();
        SetDCBrushColor(dc, rgb(t.base));
        FillRect(dc, &bounds, GetStockObject(DC_BRUSH));
        if !self.call_allowed() {
            return;
        }
        let Ok(s) = self.calls.try_borrow() else {
            return;
        };
        let Some(fonts) = s.ui.fonts.as_ref() else {
            return;
        };
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        SetBkMode(dc, TRANSPARENT as i32);
        let p = Pen {
            dc,
            g,
            fonts,
            underlay: None,
        };
        let layout = s.ui.layout;
        let [x, y, w, h] = layout.panel;
        if w > 0 && h > 0 {
            p.pill(x, y, w, h, 20, t.field, t.base);
        }
        let [x, y, w, h] = layout.stage;
        if w > 0 && h > 0 && RectVisible(dc, &g.rect(x, y, w, h)) != 0 {
            if let Some(a) = s.call.as_ref() {
                self.draw_media(&p, layout.stage, a, &s.ui);
            } else {
                p.pill(x, y, w, h, 20, t.rail, t.base);
                let d = 80.min(h).min(w);
                let left = x + (w - d) / 2;
                let top = y + (h - d) / 2;
                p.pill(left, top, d, d, d / 2, t.field, t.rail);
                p.text(left, top, d, d, "\u{e717}", ICON, t.secondary, DT_CENTER);
            }
        }
        RestoreDC(dc, saved);
    }

    unsafe fn draw_media(&self, p: &Pen, [x, y, w, h]: ui_data::Bounds, a: &Active, ui: &CallUi) {
        let t = view::theme();
        let frames = a
            .worker
            .as_ref()
            .map(|v| v.frames.snapshot())
            .unwrap_or_default();
        let mut remote = frames
            .iter()
            .filter(|(k, _)| !k.local)
            .take(8)
            .collect::<Vec<_>>();
        let owner = |key: &calls_worker::FrameKey| match &a.target {
            Target::Room(r) => r
                .video_sources
                .iter()
                .find(|(_, _, s)| i64::from(*s) == key.ssrc)
                .map(|(owner, _, _)| *owner),
            _ => None,
        };
        if let Target::Room(r) = &a.target {
            if let Some(c) = &r.conference {
                remote.retain(|(k, _)| owner(k).is_some_and(|id| c.members.contains(&id)));
            }
            if let Some(focus) = r.focus_owner {
                if remote.iter().any(|(k, _)| owner(k) == Some(focus)) {
                    remote.retain(|(k, _)| owner(k) == Some(focus));
                }
            }
        }
        let local = frames
            .iter()
            .filter(|(k, _)| k.local && a.preview_allowed(k))
            .max_by_key(|(k, _)| k.screen);
        let cap = (22 * i32::from(visual_system::text_scale()) / 100 + 4).max(24);
        if remote.is_empty() {
            p.pill(x, y, w, h, 20, t.rail, t.base);
            let focused = ui
                .selected
                .filter(|id| *id != 0)
                .and_then(|id| ui.participants.iter().find(|p| p.id == id));
            let text = match a.phase {
                Phase::Incoming => "Микрофон и камера выключены",
                Phase::Connected if a.receive_only() => "Ожидаем видео",
                Phase::Connected if focused.is_some() => {
                    focused.map(|p| p.name.as_str()).unwrap_or_default()
                }
                Phase::Connected if a.group() => "Участники без видео",
                Phase::Connected if a.camera => "Собеседник без видео",
                Phase::Connected => "Без видео",
                Phase::Ending => "Завершение звонка",
                _ => "Подключение…",
            };
            let initials = match &a.target {
                Target::Peer(v) => live::initials(&self.call_name(v.user)),
                _ => focused.map(|p| live::initials(&p.name)).unwrap_or_default(),
            };
            let d = (h - cap - 40).clamp(0, 96).min((w - 32).max(0) / 3);
            let grouped = d >= 44;
            let top = y + (h - cap - if grouped { d + 12 } else { 0 }) / 2;
            let badges = ui.badges.iter().take_while(|s| !s.is_empty()).count();
            if grouped && a.group() && focused.is_none() && badges > 0 {
                let step = d + 8;
                let origin = x + (w - d - step * (badges as i32 - 1)) / 2;
                for (i, letters) in ui.badges.iter().take(badges).enumerate() {
                    let left = origin + step * i as i32;
                    let surface = [t.picked, t.hover, t.own][i];
                    p.pill(left, top, d, d, d / 2, surface, t.rail);
                    p.text(
                        left,
                        top,
                        d,
                        d,
                        letters,
                        if d < 64 { NAME } else { TITLE },
                        t.accent,
                        DT_CENTER,
                    );
                }
            } else if grouped {
                let left = x + (w - d) / 2;
                p.pill(left, top, d, d, d / 2, t.picked, t.rail);
                if initials.is_empty() {
                    p.text(
                        left,
                        top,
                        d,
                        d,
                        if a.group() { "\u{e716}" } else { "\u{e717}" },
                        ICON,
                        t.accent,
                        DT_CENTER,
                    );
                } else {
                    p.text(left, top, d, d, &initials, TITLE, t.accent, DT_CENTER);
                }
            }
            p.text(
                x + 8,
                top + if grouped { d + 12 } else { 0 },
                w - 16,
                cap,
                text,
                SUB,
                t.secondary,
                DT_CENTER,
            );
        } else {
            let cols = if remote.len() == 1 {
                1
            } else if remote.len() <= 4 {
                2
            } else {
                3
            };
            let rows = remote.len().div_ceil(cols);
            let cw = w / cols as i32;
            let ch = h / rows as i32;
            for (i, (k, f)) in remote.iter().enumerate() {
                let left = x + (i % cols) as i32 * cw;
                let top = y + (i / cols) as i32 * ch;
                p.fill(left + 2, top + 2, cw - 4, ch - 4, t.rail);
                draw_frame(p.dc, f, p.g.rect(left + 2, top + 2, cw - 4, ch - 4));
                if let Some(id) = owner(k).filter(|_| cw >= 64 && ch > cap + 8) {
                    let label = self.call_name(id);
                    let width = (p.label_width(&label, SUB, cap) + 20).min(cw - 16);
                    p.fill(left + 8, top + 8, width, cap, t.rail);
                    p.text(
                        left + 16,
                        top + 8,
                        width - 16,
                        cap,
                        &label,
                        SUB,
                        t.ink,
                        DT_LEFT,
                    );
                }
            }
        }
        if let Some((key, f)) = local {
            let rw = (w / 4).clamp(80, 200).min((w - 16).max(1));
            let rh = (rw * 3 / 4).min((h - 16).max(1));
            let left = x + w - rw - 8;
            let top = y + h - rh - 8;
            p.fill(left, top, rw, rh, t.field);
            draw_frame(p.dc, f, p.g.rect(left, top, rw, rh));
            if rh > cap + 16 {
                p.fill(left, top, rw, cap, t.rail);
                p.text(
                    left,
                    top,
                    rw,
                    cap,
                    if key.screen {
                        "Мой экран"
                    } else {
                        "Моя камера"
                    },
                    SUB,
                    t.ink,
                    DT_CENTER,
                );
            }
        }
    }
}
