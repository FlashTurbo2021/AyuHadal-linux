use super::layout::center;
use super::*;
mod video;
#[test]
fn caption_area_consumes_both_text_and_chevron() {
    let l = Layout::new(
        Geo::from_pixels(710, 465, 96),
        false,
        false,
        true,
        false,
        true,
        true,
        false,
        false,
        130,
    );
    let (x, y) = center(l.caption);
    assert_eq!(l.at(x, y), Some(Caption));
}

use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn photo(id: i64, file: i64, path: &str) -> Value {
    json!({"@type":"message","id":id,"chat_id":402,"date":1700000000+86400*(id-10),
        "can_be_saved":true,"media_album_id":"123","sender_id":{"@type":"messageSenderUser","user_id":222},
        "content":{"@type":"messagePhoto","is_secret":false,
          "photo":{"sizes":[{"width":384,"height":256,"photo":{"@type":"file","id":file,"size":295326,
          "local":{"is_downloading_completed":!path.is_empty(),"path":path}}}]},
          "caption":{"text":"Городской парк после дождя\n\nСравниваем снимки. 👩‍💻\nСохраняем все абзацы."}}})
}
fn gif(path: &str) -> Value {
    json!({"@type":"message","id":12,"chat_id":402,"date":1700172800,"can_be_saved":true,
        "content":{"@type":"messageAnimation","animation":{"width":128,"height":128,
        "animation":{"id":120,"local":{"is_downloading_completed":true,"path":path}}}}})
}
fn line(raw: &Value) -> Line {
    Line {
        data: dialogs::message(raw).unwrap(),
        time: "17:30".into(),
        body: "Фото".into(),
    }
}
fn input_files() -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir();
    let png = dir.join(format!("hadal-gallery-{}.png", std::process::id()));
    let gif = dir.join(format!("hadal-gallery-{}.gif", std::process::id()));
    std::fs::write(&png, include_bytes!("../../fixtures/archive-original.png")).unwrap();
    let mut test = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff".to_vec();
    test.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00");
    for color in [0x44, 0x4c] {
        test.extend_from_slice(b"\x21\xf9\x04\x00\x64\x00\x00\x00");
        test.extend_from_slice(b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02");
        test.extend_from_slice(&[color, 0x01, 0x00]);
    }
    test.push(0x3b);
    std::fs::write(&gif, test).unwrap();
    (png, gif)
}

unsafe fn pump_until(a: &App, ready: impl Fn() -> bool) {
    let start = Instant::now();
    loop {
        let mut msg: MSG = zeroed();
        // MFPlay uses a separate message-only window on this STA. Dispatch the
        // whole thread queue just as the real message loop does.
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ready() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "media wait failed: {:?} {:?} {}",
            a.gallery.playback(),
            a.gallery.photo.borrow().error(),
            a.gallery.error.borrow()
        );
        std::thread::sleep(Duration::from_millis(8));
    }
}
unsafe fn pointer_at(a: &App, message: u32, x: i32, y: i32) {
    let h = a.gallery.win.get();
    let g = geometry(h);
    let point = (g.s(x) as u16 as usize) | ((g.s(y) as u16 as usize) << 16);
    SendMessageW(h, message, 0, point as isize);
}
unsafe fn click_at(a: &App, x: i32, y: i32) {
    pointer_at(a, WM_LBUTTONDOWN, x, y);
}
unsafe fn hover_at(a: &App, x: i32, y: i32) -> Option<Command> {
    pointer_at(a, WM_MOUSEMOVE, x, y);
    a.gallery.hover.get()
}
unsafe fn click_control(a: &App, c: Command) {
    let (x, y) = center(a.gallery.layout.get().r(c));
    click_at(a, x, y);
}
unsafe fn open(a: &App, id: i64) {
    let m = a.model.borrow().row(id).unwrap().data.clone();
    a.attachment_action(&m, Goal::View);
    assert_eq!(a.ui.borrow().zoom, Some(id));
}
// MFPlay draws in a child HWND, so a hidden parent DC cannot contain its
// pixels. Composite a still from the same synthetic clip through the actual
// child window region. This helper never captures the desktop or other apps.
unsafe fn fixture_video_frame(a: &App, dc: HDC) {
    use std::os::windows::ffi::OsStrExt;
    let child = a.gallery.video.get();
    if child.is_null() || a.gallery.player.borrow().is_none() {
        return;
    }
    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") else {
        return;
    };
    let round = a
        .inspect_gallery(|m| m.attachment.as_ref().unwrap().kind == "video_note")
        .unwrap();
    let source = if round {
        "gallery-native-note.bmp"
    } else {
        "gallery-native-fixture.bmp"
    };
    let path = PathBuf::from(dir).join(source);
    if !path.is_file() {
        return;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let bitmap = LoadImageW(
        null_mut(),
        path.as_ptr(),
        IMAGE_BITMAP,
        0,
        0,
        LR_LOADFROMFILE | LR_CREATEDIBSECTION,
    );
    assert!(!bitmap.is_null());
    let mut image: BITMAP = zeroed();
    assert_ne!(
        GetObjectW(
            bitmap,
            size_of::<BITMAP>() as i32,
            (&mut image as *mut BITMAP).cast()
        ),
        0
    );
    let src = CreateCompatibleDC(dc);
    assert!(!src.is_null());
    let old = SelectObject(src, bitmap);
    let mut offset = POINT { x: 0, y: 0 };
    MapWindowPoints(child, a.gallery.win.get(), &mut offset, 1);
    let rect = client(child);
    let saved = SaveDC(dc);
    assert!(saved > 0);
    if round {
        let r = CreateRectRgn(0, 0, 0, 0);
        assert!(GetWindowRgn(child, r) > 0);
        OffsetRgn(r, offset.x, offset.y);
        SelectClipRgn(dc, r);
        DeleteObject(r);
    }
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, null_mut());
    assert_ne!(
        StretchBlt(
            dc,
            offset.x,
            offset.y,
            rect.right,
            rect.bottom,
            src,
            0,
            0,
            image.bmWidth,
            image.bmHeight,
            SRCCOPY
        ),
        0
    );
    RestoreDC(dc, saved);
    SelectObject(src, old);
    DeleteDC(src);
    DeleteObject(bitmap);
}
pub(super) unsafe fn screenshot(a: &App, file: &str) {
    // Hidden windows have an empty system clip region, so render onto an
    // independent memory DC. File output is optional even for this test.
    let h = a.gallery.win.get();
    let g = geometry(h);
    let (w, h) = (g.s(g.w), g.s(g.h));
    let dc = CreateCompatibleDC(null_mut());
    assert!(!dc.is_null());
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = 40;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    assert!(!bmp.is_null() && !bits.is_null());
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);
    a.draw_gallery(&Pen {
        dc,
        g,
        fonts: &a.fonts.borrow(),
        underlay: None,
    });
    if file.starts_with("gallery-video-") {
        fixture_video_frame(a, dc);
    }
    GdiFlush();
    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES").filter(|_| !file.is_empty()) else {
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        return;
    };
    let size = (w * h * 4) as u32;
    let mut out = Vec::new();
    out.extend(*b"BM");
    out.extend((54 + size).to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend([0u8; 16]);
    out.extend(std::slice::from_raw_parts(bits.cast::<u8>(), size as usize));
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    std::fs::write(PathBuf::from(dir).join(format!("{file}.bmp")), out).unwrap();
}
unsafe fn initialize(a: &App, rows: Vec<Line>) {
    a.reset_model("Тест галереи", false, false);
    let mut m = a.model.borrow_mut();
    m.me = 111;
    m.connected = true;
    m.ready = true;
    m.handle(&json!({"@type":"updateNewChat","chat":{"id":402,"type":{"@type":"chatTypePrivate","user_id":402},"title":"Студия",
        "positions":[{"list":{"@type":"chatListMain"},"order":"95"}]}}));
    m.sort_live();
    m.active = m.ids[&402];
    m.users.insert(222, "Алина".into());
    let index = m.active;
    let c = &mut m.chats[index];
    c.basic_group = 402;
    c.recent = rows;
    c.has_more = true;
    c.newer = false;
}

#[test]
fn hidden_gallery_native_buttons_gif_and_msaa() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let (png, gif_path) = input_files();
        let source = png.to_str().unwrap();
        initialize(
            &a,
            vec![
                line(&photo(10, 100, source)),
                line(&photo(11, 110, source)),
                line(&gif(gif_path.to_str().unwrap())),
            ],
        );
        let old_scale = crate::visual_system::text_scale();
        crate::visual_system::set_text_scale(130);
        crate::visual_system::refresh(1);
        open(&a, 10);
        let h = a.gallery.win.get();
        let dpi = geometry(h).dpi;
        a.fonts.replace(Fonts::new(dpi));
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            scale(710, dpi),
            scale(465, dpi),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
        );
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        assert_eq!(a.gallery.photo.borrow().dimensions(), Some((384, 256)));
        screenshot(&a, "gallery-pixel-130");
        crate::visual_system::refresh(2);
        screenshot(&a, "gallery-light-130");
        crate::visual_system::refresh(1);
        let labels = a.gallery_labels(&a.gallery_message().unwrap());
        assert!(labels.1.contains("Алина"));
        assert!(labels.2.contains("2023"));
        accessibility::verify_gallery_provider(&a, h, false);
        for action in [Close, Next, Caption, Save, Source, Info] {
            let (x, y) = center(a.gallery.layout.get().r(action));
            assert_eq!(hover_at(&a, x, y), (action != Info).then_some(action));
        }
        let [left, top, width, height] = a.gallery.layout.get().r(Close);
        assert_eq!(hover_at(&a, left, top + height / 2), Some(Close));
        assert_eq!(hover_at(&a, left + width, top + height / 2), None);
        a.gallery_key(h, VK_TAB);
        assert_eq!(a.gallery.focus.get(), Some(Close));
        click_control(&a, Caption);
        assert!(a.gallery.expanded.get());
        screenshot(&a, "gallery-caption-130");
        click_control(&a, Caption);
        a.gallery_key(h, VK_ADD);
        assert!(a.gallery.zoom.get().factor > 1.);
        a.gallery_key(h, VK_RIGHT);
        assert_eq!(a.ui.borrow().zoom, Some(11));
        assert_eq!(a.gallery.zoom.get().factor, 0.);
        a.gallery_key(h, VK_RIGHT);
        assert_eq!(a.ui.borrow().zoom, Some(12));
        pump_until(&a, || a.gallery.gif.borrow().is_some());
        assert_eq!(a.gallery.gif.borrow().as_ref().unwrap().frames(), (0, 2));
        let before = a.gallery.playback().0;
        let (x, y) = center(a.gallery.bounds.get());
        assert_eq!(hover_at(&a, x, y), Some(Play));
        let (right, mid) = center(a.gallery.layout.get().r(Next));
        assert_eq!(hover_at(&a, right, mid), None);
        click_at(&a, x, y);
        assert_eq!(a.gallery.playback().0, !before);
        accessibility::verify_gallery_provider(&a, h, true);
        screenshot(&a, "gallery-gif-130");
        let (start, mid, width) = a.gallery.layout.get().rail(Position);
        pointer_at(&a, WM_LBUTTONDOWN, start, mid);
        pointer_at(&a, WM_MOUSEMOVE, start + width + 60, mid - 42);
        assert_eq!(a.gallery.transport.active(), Some(Position));
        assert_eq!(a.gallery.playback().1, 1.);
        pointer_at(&a, WM_LBUTTONUP, start + width + 60, mid - 42);
        assert_eq!(a.gallery.transport.active(), None);
        assert_eq!(a.gallery.playback(), (!before, 1., 1.));
        pointer_at(&a, WM_LBUTTONDOWN, start, mid);
        assert_eq!(a.gallery.playback().1, 0.);
        SendMessageW(h, WM_CANCELMODE, 0, 0);
        assert_eq!(a.gallery.transport.active(), None);
        assert_eq!(a.gallery.playback(), (!before, 1., 1.));
        assert!(!a.gallery_enabled(Volume));
        let [left, top, ..] = a.gallery.layout.get().panel;
        click_at(&a, left + 8, top + 40);
        assert_eq!(a.gallery.playback().0, !before);
        assert_eq!(a.ui.borrow().zoom, Some(12));
        for playing in [true, false] {
            if a.gallery.win.get().is_null() {
                open(&a, 12);
                pump_until(&a, || a.gallery.gif.borrow().is_some());
            }
            if a.gallery.playback().0 != playing {
                click_control(&a, Play);
            }
            assert_eq!(a.gallery.playback().0, playing);
            let h = a.gallery.win.get();
            click_control(&a, Close);
            assert_eq!(IsWindow(h), 0);
            assert!(a.ui.borrow().zoom.is_none());
        }
        open(&a, 12);
        pump_until(&a, || a.gallery.gif.borrow().is_some());
        SendMessageW(a.gallery.dim.get(), WM_LBUTTONDOWN, 0, 0);
        assert!(a.gallery.win.get().is_null());
        let x = a.geo.get().side + 24;
        a.ui.borrow_mut().hits = vec![
            crate::interaction::Hit {
                id: 10,
                rect: [x, 100, 120, 100],
                media: Some([x, 100, 120, 100]),
            },
            crate::interaction::Hit {
                id: 11,
                rect: [x, 205, 120, 100],
                media: Some([x, 205, 120, 100]),
            },
        ];
        open(&a, 10);
        let h = a.gallery.win.get();
        assert!(a.gallery_access(Next, true));
        assert_eq!(a.ui.borrow().zoom, Some(11));
        assert_eq!(a.gallery.focus.get(), Some(Next));
        a.gallery_key(h, VK_ESCAPE);
        assert_eq!(IsWindow(h), 0);
        assert_eq!(accessibility::focused_message(&a), Some(10));
        crate::visual_system::set_text_scale(old_scale);
        crate::visual_system::refresh(0);
        DestroyWindow(a.hwnd);
        let _ = std::fs::remove_file(png);
        let _ = std::fs::remove_file(gif_path);
    }
}
#[test]
fn hidden_paging_verifies_scope_and_preserves_chat_and_save() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let (session, commands, _events) = network::memory_session();
        initialize(
            &a,
            vec![line(&photo(10, 100, "")), line(&photo(11, 110, ""))],
        );
        a.session.replace(Some(session));
        a.scroll.set(225);
        open(&a, 10);
        let h = a.gallery.win.get();
        let requests = commands.try_iter().collect::<Vec<_>>();
        assert_eq!(
            requests
                .iter()
                .filter(|v| v["@type"] == "downloadFile")
                .count(),
            1
        );
        click_control(&a, Save);
        assert!(a.gallery_save_pending(402, 10, 100));
        assert!(a
            .gallery_status_text(&a.gallery_message().unwrap())
            .contains("после загрузки"));
        assert!(commands.try_iter().all(|v| v["@type"] != "downloadFile"));
        a.gallery_key(h, VK_LEFT);
        let page = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_page")
            .unwrap();
        assert_eq!(page["from_message_id"], 10);
        let mut restricted = photo(9, 90, "");
        restricted["content"]["has_spoiler"] = json!(true);
        let data = photo(8, 80, "");
        let mut other = photo(7, 70, "");
        other["chat_id"] = json!(900);
        let reply = json!({"@type":"messages","@extra":page["@extra"],"messages":[restricted,data,other,photo(6,60,"")]});
        assert!(a.gallery_event(&reply));
        let verify = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_verify")
            .unwrap();
        assert_eq!(verify["message_id"], 8);
        let mut response = data.clone();
        response["@extra"] = verify["@extra"].clone();
        assert!(a.gallery_event(&response));
        assert_eq!(a.ui.borrow().zoom, Some(8));
        a.reconcile_ui();
        assert_eq!(a.gallery_detached_message(), Some(8));
        assert_ne!(IsWindow(h), 0);
        assert_eq!(a.gallery_download_message(402, 8, 80).unwrap().id, 8);
        assert!(a.gallery_download_message(900, 8, 80).is_none());
        assert_eq!(a.scroll.get(), 225);
        assert_eq!(a.model.borrow().selected().unwrap().recent.len(), 2);
        a.gallery_key(h, VK_RIGHT);
        assert_eq!(a.ui.borrow().zoom, Some(10));
        assert!(a.gallery_save_pending(402, 10, 100));
        assert_eq!(a.scroll.get(), 225);
        a.gallery_event(&response);
        assert_eq!(a.ui.borrow().zoom, Some(10));
        click_control(&a, Source);
        let target = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_source")
            .unwrap();
        assert_eq!(target["message_id"], 10);
        let mut verified = photo(10, 100, "");
        verified["@extra"] = target["@extra"].clone();
        a.gallery_event(&verified);
        assert!(a.gallery.win.get().is_null());
        assert_eq!(a.model.borrow().selected().unwrap().highlight, 10);
        assert!(a.gallery_save_pending(402, 10, 100));
        assert!(a.gallery_event(&reply));
        assert!(a.ui.borrow().zoom.is_none());
        a.session.take();
        DestroyWindow(a.hwnd);
    }
}
#[test]
fn hidden_long_photo_wheel_zoom_and_caption_scroll() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let path =
            std::env::temp_dir().join(format!("hadal-gallery-tall-{}.bmp", std::process::id()));
        // A 24-bit BMP with alternating one-pixel lines is intentionally
        // unreadable at fit scale. Its detail crop must preserve every line.
        let (width, height) = (384u32, 2600u32);
        let bytes = 3 * width * height;
        let mut bmp = Vec::new();
        bmp.extend(*b"BM");
        for n in [
            54 + bytes,
            0,
            54,
            40,
            width,
            height,
            1 | (24 << 16),
            0,
            bytes,
            0,
            0,
            0,
            0,
        ] {
            bmp.extend(n.to_le_bytes());
        }
        for y in 0..height {
            bmp.resize(
                bmp.len() + (3 * width) as usize,
                if y % 2 == 0 { 0 } else { 255 },
            );
        }
        std::fs::write(&path, bmp).unwrap();
        let mut data = photo(10, 100, path.to_str().unwrap());
        data["content"]["caption"]["text"] =
            json!("Альбом  👩‍💻\n\nРаздел первый\nРаздел второй\n".repeat(12));
        initialize(&a, vec![line(&data), line(&photo(11, 110, ""))]);
        let (session, _commands, _events) = network::memory_session();
        a.session.replace(Some(session));
        open(&a, 10);
        let h = a.gallery.win.get();
        let dpi = geometry(h).dpi;
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            scale(710, dpi),
            scale(465, dpi),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
        );
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        assert_eq!(a.gallery.photo.borrow().dimensions(), Some((384, 2600)));
        assert!(a.gallery_access(Caption, true));
        assert!(a.gallery_enabled(Down));
        screenshot(&a, "gallery-caption-long");
        a.gallery_key(h, VK_END);
        assert!(a.gallery.scroll.get() > 0 && !a.gallery_enabled(Down));
        a.gallery_key(h, VK_HOME);
        assert_eq!(a.gallery.scroll.get(), 0);
        a.gallery_key(h, VK_RETURN);
        assert!(!a.gallery.expanded.get());
        let (x, y) = center(a.gallery.layout.get().stage);
        let g = geometry(h);
        let mut pt = POINT {
            x: g.s(x),
            y: g.s(y),
        };
        assert_ne!(ClientToScreen(h, &mut pt), 0);
        let at = (pt.x as u16 as usize) | ((pt.y as u16 as usize) << 16);
        SendMessageW(h, WM_MOUSEWHEEL, (120 << 16) | 8, at as isize);
        assert_eq!(a.ui.borrow().zoom, Some(10));
        assert!(a.gallery.zoom.get().factor > 0.);
        a.gallery_key(h, VK_1);
        assert_eq!(a.gallery.zoom.get().factor, 1.);
        a.gallery_key(h, VK_DOWN);
        assert!(a.gallery.zoom.get().pan[1] < 0.);
        a.test_gallery_paint();
        pump_until(&a, || a.gallery.photo.borrow().has_detail());
        screenshot(&a, "gallery-photo-detail");
        a.gallery_key(h, VK_0);
        assert_eq!(a.gallery.zoom.get().factor, 0.);
        SendMessageW(
            h,
            WM_MOUSEWHEEL,
            ((-120i16) as u16 as usize) << 16,
            at as isize,
        );
        assert_eq!(a.ui.borrow().zoom, Some(11));
        a.gallery_key(h, VK_ESCAPE);
        a.session.take();
        DestroyWindow(a.hwnd);
        std::fs::remove_file(path).unwrap();
    }
}
#[test]
fn hidden_gallery_rejects_foreign_topic_and_revoked_source() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let (session, commands, _events) = network::memory_session();
        let mut data = photo(10, 100, "");
        data["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":42});
        initialize(&a, vec![line(&data)]);
        {
            let mut m = a.model.borrow_mut();
            let i = m.active;
            m.chats[i].forum.active = 42;
        }
        a.session.replace(Some(session));
        open(&a, 10);
        let h = a.gallery.win.get();
        a.gallery_key(h, VK_LEFT);
        let first = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_page")
            .unwrap();
        let mut foreign = photo(8, 80, "");
        foreign["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":43});
        assert!(a.gallery_event(
            &json!({"@type":"messages","@extra":first["@extra"],"messages":[foreign]})
        ));
        assert!(a.gallery_enabled(Previous));
        assert_eq!(a.ui.borrow().zoom, Some(10));
        assert!(commands
            .try_iter()
            .all(|q| q["@extra"]["op"] != "gallery_verify"));
        a.gallery_key(h, VK_LEFT);
        let retry = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_page")
            .unwrap();
        assert_eq!(retry["from_message_id"], first["from_message_id"]);
        assert!(
            a.gallery_event(&json!({"@type":"messages","@extra":retry["@extra"],"messages":[]}))
        );
        assert!(!a.gallery_enabled(Previous));
        click_control(&a, Source);
        let source = commands
            .try_iter()
            .find(|q| q["@extra"]["op"] == "gallery_source")
            .unwrap();
        assert!(a.gallery_event(&json!({"@type":"error","code":403,"@extra":source["@extra"]})));
        assert_eq!(IsWindow(h), 0);
        assert!(a.ui.borrow().zoom.is_none());
        a.session.take();
        DestroyWindow(a.hwnd);
    }
}
#[test]
fn hidden_local_pending_photos_stay_local() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let (png, gif_path) = input_files();
        let mut pending = photo(10, 100, png.to_str().unwrap());
        pending["is_outgoing"] = json!(true);
        pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
        let mut failed = pending.clone();
        failed["id"] = json!(11);
        failed["sending_state"] = json!({"@type":"messageSendingStateFailed"});
        let mut absent = photo(12, 120, "");
        absent["is_outgoing"] = json!(true);
        absent["sending_state"] = failed["sending_state"].clone();
        initialize(&a, vec![line(&pending), line(&failed), line(&absent)]);
        let (session, commands, _events) = network::memory_session();
        a.session.replace(Some(session));
        open(&a, 10);
        let h = a.gallery.win.get();
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        assert!(!a.gallery_enabled(Save) && !a.gallery_enabled(Source));
        assert!(!a.gallery_enabled(Previous));
        a.gallery_key(h, VK_RIGHT);
        assert_eq!(a.ui.borrow().zoom, Some(11));
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        assert!(!a.gallery_enabled(Next));
        a.gallery_key(h, VK_ESCAPE);
        assert!(commands.try_iter().all(|q| !matches!(
            q["@type"].as_str(),
            Some("getMessage" | "getChatHistory" | "downloadFile")
        )));
        a.session.take();
        DestroyWindow(a.hwnd);
        let _ = std::fs::remove_file(png);
        let _ = std::fs::remove_file(gif_path);
    }
}
#[test]
fn hidden_draft_preview_is_read_only_scoped_and_offline() {
    unsafe {
        use std::sync::{atomic::AtomicBool, Arc};
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        initialize(&a, vec![]);
        let (session, commands, _events) = network::memory_session();
        a.session.replace(Some(session));
        let (png, gif_path) = input_files();
        let path = png.to_str().unwrap().to_owned();
        let lock = Arc::new(crate::file_tools::LockedFile::open(&path).unwrap());
        let digest = lock.hash(&AtomicBool::new(false)).unwrap();
        let first = crate::interaction::Upload {
            path,
            name: "Вложение 1.png".into(),
            photo: true,
            can_photo: true,
            kind: crate::media_input::Kind::Photo,
            info: Default::default(),
            temp: None,
            conversion: None,
            spoiler: false,
            strip_metadata: false,
            recent_lock: Some(lock),
            recent_digest: Some(digest),
            caption: Some(json!({"text":"До отправки","entities":[]})),
        };
        let mut unverified = first.clone();
        unverified.recent_lock = None;
        let mut spoiler = first.clone();
        spoiler.spoiler = true;
        assert!(!a.gallery_has_draft_photos(&[unverified.clone(), spoiler.clone()]));
        let mut second = first.clone();
        second.name = "Вложение 2.png".into();
        second.caption = None;
        a.ui.borrow_mut().uploads = vec![first, spoiler, unverified, second];
        a.gallery_preview_draft();
        let h = a.gallery.win.get();
        assert!(!h.is_null());
        let dpi = geometry(h).dpi;
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            scale(710, dpi),
            scale(465, dpi),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
        );
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        let item = a.gallery_message().unwrap();
        assert_eq!(a.gallery_labels(&item).0, "Фото  1 из 2");
        assert!(
            !a.gallery_enabled(Save) && !a.gallery_enabled(Source) && !a.gallery_enabled(Previous)
        );
        assert!(item.attachment.as_ref().unwrap().file.path.is_empty());
        assert!(a.gallery_download_message(402, 0, 0).is_none());
        assert!(a.gallery_enabled(Caption));
        screenshot(&a, "gallery-draft-preview");
        a.gallery_key(h, VK_RIGHT);
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        assert_eq!(
            a.gallery_labels(&a.gallery_message().unwrap()).1,
            "Вложение 2.png"
        );
        assert!(!a.gallery_enabled(Caption) && !a.gallery_enabled(Next));
        a.reconcile_ui();
        a.gallery_reconcile();
        assert_ne!(IsWindow(h), 0);
        a.gallery_key(h, VK_ESCAPE);
        assert_eq!(IsWindow(h), 0);
        assert_eq!(a.ui.borrow().uploads.len(), 4);
        a.gallery_preview_draft();
        pump_until(&a, || a.gallery.photo.borrow().loaded());
        a.ui.borrow_mut().uploads[0].spoiler = true;
        a.gallery_reconcile();
        assert!(a.gallery.win.get().is_null());
        assert!(commands.try_iter().all(|q| !matches!(
            q["@type"].as_str(),
            Some(
                "getMessage"
                    | "getChatHistory"
                    | "downloadFile"
                    | "sendMessage"
                    | "sendMessageAlbum"
            )
        )));
        a.session.take();
        a.ui.borrow_mut().uploads.clear();
        DestroyWindow(a.hwnd);
        let _ = std::fs::remove_file(png);
        let _ = std::fs::remove_file(gif_path);
    }
}
#[test]
fn hidden_gallery_error_respects_save_rights() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let path =
            std::env::temp_dir().join(format!("hadal-gallery-unknown-{}.png", std::process::id()));
        std::fs::write(&path, b"unknown photo format").unwrap();
        let mut protected = photo(11, 110, path.to_str().unwrap());
        protected["can_be_saved"] = json!(false);
        initialize(
            &a,
            vec![
                line(&photo(10, 100, path.to_str().unwrap())),
                line(&protected),
            ],
        );
        for id in [10, 11] {
            open(&a, id);
            let h = a.gallery.win.get();
            let dpi = geometry(h).dpi;
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                scale(710, dpi),
                scale(465, dpi),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
            );
            pump_until(&a, || a.gallery.photo.borrow().error().is_some());
            assert!(a.gallery_enabled(Retry));
            let l = a.gallery.layout.get();
            assert_eq!(l.visible(Save), id == 10);
            assert!(!l.visible(Minus) && !l.visible(Original));
            let (label, detail) = a
                .gallery_stage_label(&a.gallery_message().unwrap())
                .unwrap();
            assert!(label.contains("не поддерживается"));
            assert!(detail.contains("384 × 256"));
            screenshot(
                &a,
                if id == 10 {
                    "gallery-photo-error"
                } else {
                    "gallery-protected-error"
                },
            );
            a.gallery_key(h, VK_ESCAPE);
        }
        DestroyWindow(a.hwnd);
        std::fs::remove_file(path).unwrap();
    }
}
#[test]
#[ignore = "Requires synthetic gallery-native-fixture.mp4 in HADAL_TEST_FRAMES"]
fn hidden_native_video_sound_seek_and_keyboard() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let video = PathBuf::from(std::env::var_os("HADAL_TEST_FRAMES").unwrap())
            .join("gallery-native-fixture.mp4");
        assert!(video.is_file());
        let mut data = photo(10, 100, "");
        data["content"] = json!({"@type":"messageVideo","caption":{"text":"Последние минуты перед закатом"},"video":{"width":480,"height":270,"duration":7,"video":{
            "id":100,"local":{"is_downloading_completed":true,"path":video}}}});
        let mut rows = (1..=1000)
            .map(|id| {
                let mut item = line(&photo(11, 1000 + id, ""));
                item.data.id = id;
                item
            })
            .collect::<Vec<_>>();
        let mut video = line(&data);
        video.data.id = 1001;
        rows.push(video);
        initialize(&a, rows);
        open(&a, 1001);
        let h = a.gallery.win.get();
        let dpi = geometry(h).dpi;
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            scale(710, dpi),
            scale(465, dpi),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
        );
        let start = Instant::now();
        while !a
            .gallery
            .player
            .borrow()
            .as_ref()
            .is_some_and(|p| p.playing() && p.time().1 > 0.)
        {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{}",
                a.gallery.error.borrow()
            );
            std::thread::sleep(Duration::from_millis(12));
        }
        assert!(a.gallery_enabled(Sound));
        let mut visited = Vec::new();
        for _ in 0..ORDER.len() {
            a.gallery_key(h, VK_TAB);
            visited.push(a.gallery.focus.get().unwrap());
        }
        assert!(
            [Close, Previous, Play, Position, Sound, Volume, Source, Save]
                .iter()
                .all(|c| visited.contains(c))
        );
        assert!(!visited.contains(&Next));
        a.gallery_key(h, VK_M);
        assert!(a.gallery.muted.get());
        assert_eq!(
            a.gallery_access_value(Sound).as_deref(),
            Some("Звук выключен")
        );
        assert!(a.gallery_access(Sound, true));
        assert!(!a.gallery.muted.get());
        assert!(a.gallery_access(Volume, false));
        a.gallery_key(h, VK_END);
        a.gallery_key(h, VK_LEFT);
        assert_eq!(a.gallery_access_value(Volume).as_deref(), Some("95%"));
        assert_eq!(a.ui.borrow().zoom, Some(1001));
        a.gallery_key(h, VK_HOME);
        assert!(a.gallery.muted.get());
        a.gallery_key(h, VK_M);
        assert_eq!(a.gallery.level_label(), "95%");
        let (left, mid, width) = a.gallery.layout.get().rail(Volume);
        pointer_at(&a, WM_LBUTTONDOWN, left, mid);
        assert_eq!(a.gallery.level_label(), "0%");
        pointer_at(&a, WM_MOUSEMOVE, left + width + 20, mid - 25);
        assert_eq!(a.gallery.level_label(), "100%");
        pointer_at(&a, WM_LBUTTONUP, left + width / 2, mid);
        assert!((a.gallery.level() - 0.5).abs() < 0.02);
        assert!(a.gallery.transport.active().is_none());
        let actual = a.gallery.player.borrow().as_ref().unwrap().volume();
        assert!((a.gallery.level() - actual).abs() < 0.02);
        assert!(a.gallery_access(Position, false));
        a.gallery_key(h, VK_RIGHT);
        assert_eq!(a.ui.borrow().zoom, Some(1001));
        pump_until(&a, || {
            let (playing, at, _) = a.gallery.playback();
            playing && at >= 4.
        });
        eprintln!("Verified MFPlay seek: {:?}", a.gallery.playback());
        click_control(&a, Play);
        pump_until(&a, || !a.gallery.playback().0);
        eprintln!("Verified MFPlay pause: {:?}", a.gallery.playback());
        screenshot(&a, "gallery-video-controls");
        assert!((4.0..7.0).contains(&a.gallery.playback().1));
        let (left, mid, width) = a.gallery.layout.get().rail(Position);
        pointer_at(&a, WM_LBUTTONDOWN, left, mid);
        pointer_at(&a, WM_MOUSEMOVE, left + width / 3, mid - 48);
        assert_eq!(a.gallery.transport.active(), Some(Position));
        assert!((2.0..2.7).contains(&a.gallery.playback().1));
        screenshot(&a, "gallery-video-scrub");
        pointer_at(&a, WM_LBUTTONUP, left + width / 2, mid + 48);
        assert!(a.gallery.transport.active().is_none());
        pump_until(&a, || {
            let (playing, now, _) = a.gallery.playback();
            !playing && (3.0..4.0).contains(&now)
        });
        a.gallery_key(h, VK_SPACE);
        pump_until(&a, || a.gallery.playback().0);
        pointer_at(&a, WM_LBUTTONDOWN, left + width / 2, mid);
        pointer_at(&a, WM_LBUTTONUP, left + width / 4, mid);
        pump_until(&a, || {
            let (playing, now, _) = a.gallery.playback();
            playing && (1.3..3.0).contains(&now)
        });
        assert_eq!(a.gallery.pages.borrow().builds, 1);
        let child = a.gallery.video.get();
        a.gallery_key(h, VK_ESCAPE);
        assert_eq!(IsWindow(child), 0);
        assert_eq!(IsWindow(h), 0);
        assert!(a.gallery.player.borrow().is_none());
        assert!(!a.gallery.com.get());
        DestroyWindow(a.hwnd);
    }
}
#[test]
fn playback_reuses_index_and_rechecks_rights_on_every_frame() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let (png, gif_path) = input_files();
        let sample = line(&photo(1, 100, png.to_str().unwrap()));
        let mut rows = (1..=1000)
            .map(|id| {
                let mut item = sample.clone();
                item.data.id = id;
                item.data.attachment.as_mut().unwrap().file.id = 1000 + id;
                item
            })
            .collect::<Vec<_>>();
        let mut animation = line(&gif(gif_path.to_str().unwrap()));
        animation.data.id = 1001;
        rows.push(animation);
        initialize(&a, rows);
        open(&a, 1001);
        pump_until(&a, || a.gallery.gif.borrow().is_some());
        assert_eq!(a.gallery.pages.borrow().builds, 1);
        let start = Instant::now();
        let mut items = 0;
        for _ in 0..250 {
            let m = a.model.borrow();
            let ids = m
                .selected()
                .unwrap()
                .recent
                .iter()
                .filter(|r| {
                    r.data
                        .attachment
                        .as_deref()
                        .is_some_and(Attachment::viewable)
                        && a.media_visible(&r.data)
                })
                .map(|r| r.data.id)
                .collect::<Vec<_>>();
            items += std::hint::black_box(ids.iter().position(|&id| id == 1001).unwrap());
        }
        assert_eq!(items, 250000);
        let baseline = start.elapsed();
        let start = Instant::now();
        for _ in 0..250 {
            let id = a.inspect_gallery(|m| m.id).unwrap();
            assert!(a.gallery.pages.borrow().available(id, -1));
            assert!(!a.gallery.pages.borrow().available(id, 1));
        }
        let cached = start.elapsed();
        let window = a.gallery.win.get();
        let g = geometry(window);
        let bar = px(g, a.gallery.layout.get().panel);
        let screen = GetDC(window);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, bar.right - bar.left, bar.bottom - bar.top);
        ReleaseDC(window, screen);
        assert!(!dc.is_null() && !bitmap.is_null());
        let old = SelectObject(dc, bitmap);
        SetViewportOrgEx(dc, -bar.left, -bar.top, null_mut());
        IntersectClipRect(dc, bar.left, bar.top, bar.right, bar.bottom);
        SetBkMode(dc, TRANSPARENT as i32);
        assert_ne!(RectVisible(dc, &bar), 0);
        for _ in 0..12 {
            a.gallery_reconcile();
            a.draw_gallery(&Pen {
                dc,
                g,
                fonts: &a.fonts.borrow(),
                underlay: None,
            });
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        assert_eq!(a.gallery.pages.borrow().builds, 1);
        eprintln!("1001 media, 250 lookups, rebuild+scan {baseline:?}, index+access {cached:?}, 12 player paints with no rebuild");
        a.transfer_policy_event(
            &json!({"@type":"updateDeleteMessages","chat_id":402,"message_ids":[1001]}),
        );
        assert!(a.gallery_message().is_none());
        a.gallery_reconcile();
        assert_eq!(IsWindow(window), 0);
        DestroyWindow(a.hwnd);
        let _ = std::fs::remove_file(png);
        let _ = std::fs::remove_file(gif_path);
    }
}
