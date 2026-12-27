use super::*;

fn note(path: &str) -> Line {
    let mut raw = photo(14, 140, "");
    raw["can_be_saved"] = json!(false);
    raw["content"] = json!({
        "@type":"messageVideoNote", "video_note": {
            "duration":7, "length":480,
            "video":{"id":140, "local":{"is_downloading_completed":!path.is_empty(), "path":path}}
        }
    });
    let mut row = line(&raw);
    row.body = "Видеосообщение".into();
    row
}

unsafe fn resize(h: HWND, width: i32, height: i32) {
    let dpi = geometry(h).dpi;
    assert_ne!(
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            scale(width, dpi),
            scale(height, dpi),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE
        ),
        0
    );
}

unsafe fn assert_round_child(h: HWND) {
    let rect = client(h);
    let d = rect.right;
    assert_eq!(rect.bottom, d);
    assert!(d > 40);
    let shape = CreateRectRgn(0, 0, 0, 0);
    assert!(GetWindowRgn(h, shape) > 0);
    for (x, y) in [(0, 0), (0, d - 1), (d - 1, 0), (d - 1, d - 1)] {
        assert_eq!(PtInRegion(shape, x, y), 0);
    }
    for (x, y) in [(d / 2, 2), (d / 2, d - 3), (2, d / 2), (d - 3, d / 2)] {
        assert_ne!(PtInRegion(shape, x, y), 0);
    }
    DeleteObject(shape);
}

#[test]
fn note_ignores_missing_or_inconsistent_dimensions_and_clips_at_fractional_dpi() {
    unsafe {
        let mut row = note("");
        let media = row.data.attachment.as_mut().unwrap();
        for (w, h) in [(0, 0), (480, 320), (480, 480)] {
            media.width = w;
            media.height = h;
            for stage in [[68, 72, 641, 289], [68, 72, 301, 501]] {
                let b = video_bounds(stage, media);
                assert_eq!(b[2], b[3]);
                assert_eq!(b[2], stage[2].min(stage[3]));
                for dpi in [96, 120, 144, 168, 192, 240] {
                    let g = Geo::from_pixels(1600, 1100, dpi);
                    let rect = video_rect(g, b, true);
                    assert_eq!(rect.right - rect.left, rect.bottom - rect.top);
                    assert!(rect.left >= g.s(stage[0]) && rect.top >= g.s(stage[1]));
                    assert!(rect.right <= g.s(stage[0] + stage[2]));
                    assert!(rect.bottom <= g.s(stage[1] + stage[3]));
                }
            }
        }
        let h = CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            221,
            221,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!h.is_null());
        assert!(clip_video_note(h, client(h)));
        assert_round_child(h);
        DestroyWindow(h);
    }
}

#[test]
fn hidden_protected_note_loading_has_no_save_or_active_transport() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let row = note("");
        let msg = row.data.clone();
        initialize(&a, vec![row]);
        let mut stale = msg.clone();
        stale.attachment.as_mut().unwrap().file.id += 1;
        assert!(!a.open_video_note_gallery(&stale, 3.));
        assert!(a.gallery.win.get().is_null());
        // Open only the UI while the synthetic file has no bytes. No transfer.
        assert!(a.show_gallery(&msg, msg.attachment.as_ref().unwrap()));
        let h = a.gallery.win.get();
        resize(h, 430, 620);
        assert!(a.gallery.layout.get().visible(Volume));
        assert_eq!(a.gallery.play_label(), "0:00 / 0:07");
        assert_eq!(a.gallery_status_text(&msg), "Только просмотр");
        assert!(!a.gallery_export(&msg) && !a.ordinary_gallery(&msg));
        assert!(!a.gallery.layout.get().visible(Save));
        for c in [Save, Play, Position, Sound, Volume] {
            assert!(!a.gallery_enabled(c));
            assert!(!a.gallery_access(c, true));
        }
        screenshot(&a, "gallery-video-note-loading");
        let index = a.model.borrow().active;
        a.model.borrow_mut().chats[index].recent[0].data.restricted = true;
        a.gallery_reconcile();
        assert_eq!(IsWindow(h), 0);
        assert!(a.ui.borrow().zoom.is_none());
        DestroyWindow(a.hwnd);
    }
}

#[test]
fn chat_protection_revokes_save_and_conversion_while_view_remains_valid() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let mut row = note("");
        row.data.protected = false;
        row.data.archive_safe = true;
        let msg = row.data.clone();
        initialize(&a, vec![row]);
        a.resume.borrow_mut().dev_archive.policy.event(&json!({
            "@type":"chat", "id":402, "type":{"@type":"chatTypePrivate"},
            "has_protected_content":false, "message_auto_delete_time":0
        }));
        assert!(a.show_gallery(&msg, msg.attachment.as_ref().unwrap()));
        assert!(a.gallery_enabled(Save) && a.ordinary_gallery(&msg));
        a.resume.borrow_mut().dev_archive.policy.event(&json!({
            "@type":"updateChatHasProtectedContent", "chat_id":402, "has_protected_content":true
        }));
        assert!(!a.gallery_enabled(Save) && !a.ordinary_gallery(&msg));
        a.gallery_reconcile();
        assert!(!a.gallery.layout.get().visible(Save));
        assert_eq!(a.gallery_status_text(&msg), "Только просмотр");
        assert_eq!(a.ui.borrow().zoom, Some(msg.id));
        a.gallery_key(a.gallery.win.get(), VK_ESCAPE);
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "Requires a silent 7-second gallery-native-note.mp4 in HADAL_TEST_FRAMES"]
fn hidden_native_video_note_resume_round_and_protected() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let video = PathBuf::from(std::env::var_os("HADAL_TEST_FRAMES").unwrap())
            .join("gallery-native-note.mp4");
        assert!(video.is_file());
        let row = note(video.to_str().unwrap());
        let msg = row.data.clone();
        initialize(&a, vec![row]);
        assert!(a.open_video_note_gallery(&msg, 2.));
        let v = &a.gallery;
        let h = v.win.get();
        resize(h, 960, 680);
        pump_until(&a, || {
            let (playing, now, total) = v.playback();
            playing && total > 6. && now >= 1.8
        });
        assert!(v.transport.resume.get().is_none());
        assert!(!a.gallery_access(Save, true) && !a.ordinary_gallery(&msg));
        assert!(v.converted.borrow().is_none() && v.fallback.borrow().is_none());
        let child = v.video.get();
        assert_round_child(child);
        a.gallery_key(h, VK_SPACE);
        pump_until(&a, || !v.playback().0);
        let rect = client(child);
        let mut point = POINT {
            x: rect.right / 2,
            y: rect.bottom / 2,
        };
        assert_ne!(ClientToScreen(child, &mut point), 0);
        let wp = ((-120i16) as u16 as usize) << 16;
        let lp = point.x as u16 as usize | ((point.y as u16 as usize) << 16);
        let before = v.level();
        SendMessageW(h, WM_MOUSEWHEEL, wp, lp as isize);
        assert!((before - v.level() - 0.05).abs() < 0.01);
        assert_eq!(a.ui.borrow().zoom, Some(msg.id));
        screenshot(&a, "gallery-video-note");
        resize(h, 436, 650);
        assert_round_child(child);
        crate::visual_system::refresh(2);
        screenshot(&a, "gallery-video-note-light");
        crate::visual_system::refresh(0);
        let (x, y, width) = v.layout.get().rail(Position);
        pointer_at(&a, WM_LBUTTONDOWN, x + width / 2, y);
        assert_eq!(v.transport.active(), Some(Position));
        SendMessageW(h, WM_CLOSE, 0, 0);
        assert!(v.transport.active().is_none());
        assert!(v.player.borrow().is_none() && !v.com.get());
        assert!(v.transport.resume.get().is_none());
        assert!(v.original.borrow().is_none() && v.converted.borrow().is_none());
        assert_eq!(IsWindow(child), 0);
        assert_eq!(IsWindow(h), 0);
        assert_ne!(GetCapture(), h);
        DestroyWindow(a.hwnd);
    }
}
