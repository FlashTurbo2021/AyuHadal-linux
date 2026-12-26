//! Run under the isolated desktop fixture. No worker, media or live account.
use super::*;

#[test]
fn native_multiline_labels_fit_at_fractional_and_double_dpi() {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let old_scale = visual_system::text_scale();
        for dpi in [96, 120, 144, 168, 192] {
            for percent in [90, 100, 110, 125, 130] {
                visual_system::set_text_scale(percent);
                let fonts = Fonts::new(dpi);
                let previous = SelectObject(dc, fonts.0[BOLD]);
                let mut narrowest = (i32::MAX, 0);
                for width in [499, 515, 584, 648, 694, 710, 844, 1200] {
                    for n in 1..=7 {
                        for [x, y, w, h] in button_rects(width, 430, n, percent).1 {
                            let width = scale(x + w, dpi) - scale(x, dpi) - 2 * scale(6, dpi);
                            let height = scale(y + h, dpi) - scale(y, dpi);
                            narrowest = narrowest.min((width, height));
                        }
                    }
                }
                for text in [
                    "Включить микрофон",
                    "Выключить микрофон",
                    "Камера\nПереключение",
                    "Микрофон\nНедоступен",
                    "Обновить участников",
                    "Выбрать устройство",
                    "Завершить звонок",
                    "Остановить показ",
                    "Новая конференция",
                    "Проверка устройств…",
                ] {
                    let mut r = RECT {
                        left: 0,
                        top: 0,
                        right: narrowest.0,
                        bottom: narrowest.1,
                    };
                    DrawTextW(
                        dc,
                        accounts::wide(text).as_ptr(),
                        -1,
                        &mut r,
                        DT_CALCRECT | DT_WORDBREAK,
                    );
                    assert!(
                        r.right <= narrowest.0 && r.bottom <= narrowest.1,
                        "{text}, {dpi} DPI, {percent}%: {}×{} vs {narrowest:?}",
                        r.right,
                        r.bottom
                    );
                }
                SelectObject(dc, previous);
            }
        }
        visual_system::set_text_scale(old_scale);
        DeleteDC(dc);
    }
}

unsafe fn accessible(hwnd: HWND, expected: &str, disabled: bool) {
    use windows::core::{Interface, BSTR, GUID, VARIANT};
    use windows::Win32::System::Com::{IDispatch, DISPATCH_PROPERTYGET, DISPPARAMS};
    use windows_sys::Win32::UI::Accessibility::{
        AccessibleObjectFromWindow, DISPID_ACC_NAME, DISPID_ACC_STATE,
    };
    let mut raw = null_mut();
    let iid = IDispatch::IID;
    assert_eq!(
        AccessibleObjectFromWindow(
            hwnd,
            OBJID_CLIENT as u32,
            (&iid as *const GUID).cast(),
            &mut raw
        ),
        0
    );
    assert!(!raw.is_null());
    let control = IDispatch::from_raw(raw);
    let read = |id| {
        let mut result = VARIANT::default();
        let mut child = VARIANT::from(0i32);
        let args = DISPPARAMS {
            rgvarg: &mut child,
            cArgs: 1,
            ..Default::default()
        };
        control
            .Invoke(
                id,
                &GUID::zeroed(),
                0,
                DISPATCH_PROPERTYGET,
                &args,
                Some(&mut result),
                None,
                None,
            )
            .unwrap();
        result
    };
    let name = BSTR::try_from(&read(DISPID_ACC_NAME)).unwrap().to_string();
    assert_eq!(
        name.split_whitespace().collect::<Vec<_>>(),
        expected.split_whitespace().collect::<Vec<_>>()
    );
    let state = i32::try_from(&read(DISPID_ACC_STATE)).unwrap();
    assert_eq!(
        state & 1 != 0,
        disabled,
        "STATE_SYSTEM_UNAVAILABLE for {name}"
    );
}

unsafe fn frame(
    hwnd: HWND,
    app: &App,
    name: &str,
    width: i32,
    height: i32,
    percent: u16,
    theme: u8,
) {
    visual_system::set_text_scale(percent);
    visual_system::refresh(theme);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        scale(width, dpi),
        scale(height, dpi),
        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
    );
    app.sync_call_controls(hwnd);
    let active_font = SendMessageW(GetDlgItem(hwnd, 4), WM_GETFONT, 0, 0);
    app.sync_call_controls(hwnd);
    assert_eq!(
        SendMessageW(GetDlgItem(hwnd, 4), WM_GETFONT, 0, 0),
        active_font
    );
    assert_eq!(IsWindowVisible(hwnd), 0);
    let bounds = client(hwnd);
    let w = bounds.right;
    let h = bounds.bottom;
    let dc = GetDC(hwnd);
    let mem = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, w, h);
    let old = SelectObject(mem, bitmap);
    app.render_call(hwnd, mem);
    assert_eq!(GetPixel(mem, 1, 1), rgb(view::theme().base));
    let mut child = GetWindow(hwnd, GW_CHILD);
    while !child.is_null() {
        if GetWindowLongPtrW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
            let mut r: RECT = zeroed();
            GetWindowRect(child, &mut r);
            let mut point = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(hwnd, &mut point);
            let cw = r.right - r.left;
            let ch = r.bottom - r.top;
            assert!(point.x >= 0 && point.y >= 0 && point.x + cw <= w && point.y + ch <= h);
            let saved = SaveDC(mem);
            SetViewportOrgEx(mem, point.x, point.y, null_mut());
            IntersectClipRect(mem, 0, 0, cw, ch);
            SendMessageW(child, WM_PRINTCLIENT, mem as usize, PRF_CLIENT as isize);
            if (1..=10).contains(&GetDlgCtrlID(child)) {
                let mut buf = [0u16; 128];
                let len = GetWindowTextW(child, buf.as_mut_ptr(), buf.len() as i32);
                let mut measured = client(child);
                InflateRect(&mut measured, -scale(6, dpi), 0);
                SelectObject(mem, SendMessageW(child, WM_GETFONT, 0, 0) as HFONT);
                DrawTextW(
                    mem,
                    buf.as_ptr(),
                    len,
                    &mut measured,
                    DT_CALCRECT | DT_WORDBREAK,
                );
                assert!(
                    measured.bottom <= ch && measured.right <= cw,
                    "{name} · {} exceeds {cw}×{ch}",
                    String::from_utf16_lossy(&buf[..len as usize])
                );
            }
            RestoreDC(mem, saved);
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    SelectObject(mem, old);
    if let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") {
        let mut info: BITMAPINFO = zeroed();
        let size = (w * h * 4) as u32;
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: w,
            biHeight: h,
            biPlanes: 1,
            biBitCount: 32,
            ..zeroed()
        };
        let mut out = vec![0u8; 54 + size as usize];
        out[..2].copy_from_slice(b"BM");
        out[2..6].copy_from_slice(&(size + 54).to_le_bytes());
        out[10] = 54;
        out[14] = 40;
        out[26] = 1;
        out[28] = 32;
        out[18..22].copy_from_slice(&w.to_le_bytes());
        out[22..26].copy_from_slice(&h.to_le_bytes());
        assert_eq!(
            GetDIBits(
                mem,
                bitmap,
                0,
                h as u32,
                out[54..].as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS
            ),
            h
        );
        std::fs::write(
            std::path::PathBuf::from(dir).join(format!("calls-{name}.bmp")),
            out,
        )
        .unwrap();
    }
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(hwnd, dc);
}

pub(super) unsafe fn verify(app: &App, hwnd: HWND) {
    let _apartment = accessibility::Apartment::new();
    let button = |id| GetDlgItem(hwnd, id);
    accessible(button(2), "Микрофон Нет прав", true);
    accessible(button(7), "Проверка устройств…", true);
    accessible(button(9), "Остановить показ", false);
    {
        let mut m = app.model.borrow_mut();
        m.users.insert(-42, "Команда проекта".into());
        m.users.insert(202, "Анна Белова".into());
        m.users.insert(203, "Максим Лавров".into());
        m.users.insert(204, "Мария Соколова".into());
        let mut state = app.calls.borrow_mut();
        let a = state.call.as_mut().unwrap();
        a.connected = Some(Instant::now() - Duration::from_secs(123));
        assert!(a.apply_indicators(&Event::ShareActive(4)));
        a.device_ui.pending = None;
        a.device_ui.observe(&Catalog::default(), &a.devices);
        a.note = "Камера не найдена. Обнови список устройств.".into();
        let Target::Room(r) = &mut a.target else {
            panic!()
        };
        r.info["participant_count"] = json!(3);
        r.participants
            .insert(203, json!({"order":"2","is_muted_for_all_users":true}));
        r.participants.insert(204, json!({"order":"3"}));
    }
    frame(hwnd, app, "room-large-text", 710, 465, 130, 1);
    accessible(button(3), "Камера Не найдена", true);
    accessible(button(7), "Выбрать устройство", false);
    if let Target::Room(room) = &mut app.calls.borrow_mut().call.as_mut().unwrap().target {
        room.focus_owner = None;
    }
    frame(hwnd, app, "room-light", 860, 635, 100, 2);
    {
        let mut state = app.calls.borrow_mut();
        let a = state.call.as_mut().unwrap();
        let Target::Room(r) = &mut a.target else {
            panic!()
        };
        let mut conference = Conference::new(None, 202);
        conference.members.extend([202, 203, 204]);
        conference.verified_info = true;
        r.conference = Some(conference);
        r.mute_pending = Some(false);
        r.camera_pending = Some(false);
    }
    frame(hwnd, app, "conference-narrow", 515, 470, 130, 1);
    accessible(button(3), "Камера Переключение", true);
    accessible(button(2), "Микрофон Переключение", true);
    {
        let mut state = app.calls.borrow_mut();
        let a = state.call.as_mut().unwrap();
        a.target = Target::Peer(Peer {
            user: 202,
            id: Some(2),
            outgoing: false,
            video: false,
            signaling: VecDeque::new(),
            emojis: vec![],
        });
        a.share = None;
        a.note.clear();
        a.muted = false;
        a.device_ui = Default::default();
    }
    frame(hwnd, app, "peer-narrow", 515, 470, 130, 1);
    let list = button(CALL_PARTICIPANTS as i32);
    assert_eq!(GetWindowLongPtrW(list, GWL_STYLE) as u32 & WS_VISIBLE, 0);
    assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 0);
    accessible(button(2), "Выключить микрофон", false);
    accessible(button(3), "Камера Не выбрана", true);
    {
        let mut state = app.calls.borrow_mut();
        let a = state.call.as_mut().unwrap();
        a.phase(Phase::Incoming);
        a.connected = None;
    }
    frame(hwnd, app, "incoming", 860, 635, 100, 1);
    accessible(button(1), "Принять", false);
    assert_eq!(IsWindowVisible(hwnd), 0);
}
