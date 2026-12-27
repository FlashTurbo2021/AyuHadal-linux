//! Hidden-window fixture using only in-memory TDLib values and temporary test art.
use super::*;

struct Tiles(Vec<std::path::PathBuf>);

impl Drop for Tiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Tiles {
    // The WIC worker sees actual local thumbs, in both portrait and landscape
    // orientation. Varying colours make a reused/stale tile easy to spot.
    fn create() -> Self {
        use std::io::Write;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let mut files = Self(Vec::new());
        for (i, (sky, sun, far, near)) in [
            (0xeeb89d, 0xfff0bc, 0xc07785, 0x3e4268),
            (0x8dbdce, 0xf3edc5, 0x438494, 0x204465),
            (0xcbc8eb, 0xffe6d6, 0x8b77ac, 0x3d385d),
            (0x94cbbd, 0xfff0cb, 0x408887, 0x215359),
            (0xf9d29b, 0xfff7cc, 0xd6836f, 0x74435b),
            (0x515e92, 0xffcd95, 0x3b416f, 0x192947),
        ]
        .into_iter()
        .enumerate()
        {
            let (w, h) = if i % 2 == 0 { (232u32, 168u32) } else { (168, 232) };
            let mut data = b"BM".to_vec();
            for n in [54 + w * h * 3, 0, 54, 40, w, h] {
                data.extend(n.to_le_bytes());
            }
            data.extend(1u16.to_le_bytes());
            data.extend(24u16.to_le_bytes());
            data.extend(0u32.to_le_bytes());
            data.extend((w * h * 3).to_le_bytes());
            data.extend([0; 16]);
            for y in (0..h).rev() {
                for x in 0..w {
                    let u = (x as f32 - w as f32 / 2.) / 168.;
                    let v = (y as f32 - h as f32 / 2.) / 168.;
                    let offset = i as f32 * 0.6;
                    let light = (u - 0.22 * offset.cos()).hypot(v + 0.17);
                    let pixel: u32 = if v > 0.23 + (u * 6. + offset).sin() * 0.11 {
                        near
                    } else if v > 0.01 + (u * 9. - offset).sin() * 0.1 + (u * 23.).cos() * 0.024 {
                        far
                    } else if light < 0.11 {
                        sun
                    } else {
                        sky
                    };
                    data.extend_from_slice(&pixel.to_le_bytes()[..3]);
                }
            }
            let path = std::env::temp_dir().join(format!("hadal-profile-{}-{stamp}-{i}.bmp", std::process::id()));
            let mut output = std::fs::File::create_new(&path).unwrap();
            files.0.push(path);
            output.write_all(&data).unwrap();
        }
        files
    }

    fn file(&self, index: usize) -> Value {
        let path = &self.0[index % self.0.len()];
        json!({"@type":"file","id":4200+index,"size":54+232*168*3,
            "local":{"is_downloading_completed":true,"path":path.to_str().unwrap()}})
    }

    fn message(&self, i: usize) -> Value {
        let full = json!({"@type":"file","id":6200+i,"size":5100000});
        let (w, h) = if i % 2 == 0 { (232, 168) } else { (168, 232) };
        let mut content = if i % 4 == 1 {
            json!({"@type":"messageVideo","video":{"duration":32+i*3,"video":full,
                "thumbnail":{"width":w,"height":h,"file":self.file(i)}}})
        } else {
            json!({"@type":"messagePhoto","photo":{"sizes":[
                {"type":"m","width":w,"height":h,"photo":self.file(i)},
                {"type":"x","width":1600,"height":1200,"photo":full}
            ]}})
        };
        content["has_spoiler"] = json!(i == 4);
        json!({"@type":"message","id":2000-i,"chat_id":-712,"can_be_saved":i!=8,
            "sender_id":{"@type":"messageSenderUser","user_id":81},
            "date":1797931800-i*86400,"content":content})
    }
}

unsafe fn frame(a: &App, width: i32, height: i32, scale_percent: u16, mode: u8, name: &str) {
    let mut prefs = a.preferences.get();
    prefs.theme = mode;
    prefs.motion = false;
    prefs.text_scale = scale_percent;
    prefs.resource_profile = 0;
    prefs.build_quiet = false;
    prefs.avatars = true;
    prefs.thumbnails = true;
    prefs.sidebar_width = 0;
    a.preferences.set(prefs);
    visual_system::refresh(mode);
    a.update_fonts();
    let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
    let mut r = RECT { left: 0, top: 0, right: scale(width, dpi), bottom: scale(height, dpi) };
    AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
    SetWindowPos(
        a.hwnd,
        null_mut(),
        0,
        0,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    a.relayout();
    a.input_visible();
    offscreen(a, |_, _, _| {});
    let start = Instant::now();
    loop {
        let mut files = a.files.borrow_mut();
        files.pictures.drain();
        if files.pictures.bench_counts()[0] == 0 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "WIC timeout in {name}");
        drop(files);
        std::thread::sleep(Duration::from_millis(8));
    }
    check::frame(a, name);
    let g = a.geo.get();
    let items = a.accessible_contacts();
    assert!(!items.is_empty());
    for (i, (key, _, rect)) in items.iter().enumerate() {
        let [x, y, w, h] = *rect;
        assert!(x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= g.w && y + h <= g.h, "{name} {key}");
        assert!(a.contact_hit(x + w / 2, y + h / 2), "{name} {key}");
        for (other, _, r) in items.iter().skip(i + 1) {
            assert_ne!(other, key, "{name}");
            assert!(x + w <= r[0] || r[0] + r[2] <= x || y + h <= r[1] || r[1] + r[3] <= y, "{name} {key} {other}");
        }
    }
}

#[test]
fn native_profile_and_shared_media_cards() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let tiles = Tiles::create();
        let a = create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert!(a.session.borrow().is_none());
        a.reset_model("Тестовый профиль", false, false);
        let user = json!({"@type":"user","id":81,"first_name":"Дарья","last_name":"Соколова",
            "type":{"@type":"userTypeRegular"},"usernames":{"active_usernames":["dasha_fixture"]},
            "verification_status":{"is_verified":true,"is_fake":false,"is_scam":false},
            "status":{"@type":"userStatusOnline","expires":now()+3600},"have_access":true,
            "profile_photo":{"small":tiles.file(2)}});
        let full =
            json!({"bio":{"text":"Рисую города и планирую походы"},"can_be_called":true,"supports_video_calls":true});
        let private = json!({"@type":"chat","id":81,"title":"Дарья Соколова","has_protected_content":false,
            "type":{"@type":"chatTypePrivate","user_id":81},"photo":{"small":tiles.file(2)},
            "notification_settings":{"use_default_mute_for":false,"mute_for":0},
            "positions":[{"list":folders::list(0),"order":"900"}]});
        let group = json!({"@type":"chat","id":-712,"title":"Фотоэкспедиция","has_protected_content":false,
            "type":{"@type":"chatTypeSupergroup","supergroup_id":712,"is_channel":false},
            "notification_settings":{"use_default_mute_for":false,"mute_for":3600},
            "photo":{"small":tiles.file(1)},"positions":[{"list":folders::list(0),"order":"990"}]});
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.handle(&private);
            m.handle(&group);
            m.handle(&json!({"@type":"updateUser","user":user}));
            m.sort_live();
            let ix = m.ids[&81];
            m.choose(ix, String::new());
        }
        a.contact_ui.replace(State {
            page: Some(Page::User(81)),
            user: user.clone(),
            full: full.clone(),
            ..Default::default()
        });
        frame(&a, 710, 465, 130, 1, "profile-user-130");
        let labels = a.accessible_contacts();
        for key in ["write", "voice", "video", "searchMessagesFilterPhotoAndVideo"] {
            assert!(labels.iter().any(|(k, _, _)| k.ends_with(key)), "{key}");
        }
        a.contact_ui.replace(State {
            page: Some(Page::Chat(81)),
            user,
            full,
            chat: private,
            context: json!({"shared_counts":[42,7,18,3,2]}),
            ..Default::default()
        });
        frame(&a, 1100, 725, 100, 1, "profile-chat-dark");
        assert!(a.accessible_contacts().iter().any(|(_, label, _)| label == "Файлы 7"));
        {
            let mut m = a.model.borrow_mut();
            let ix = m.ids[&-712];
            m.choose(ix, String::new());
        }
        a.contact_ui.replace(State {page:Some(Page::Chat(-712)),chat:group,
            group:json!({"description":"Планы маршрутов, карты и снимки","member_count":34,"can_get_members":true}),
            group_meta:json!({"status":{"@type":"chatMemberStatusMember"},"usernames":{"active_usernames":["photo_fixture"]}}),
            context:json!({"shared_counts":[42,7,18,3,2]}),..Default::default()});
        frame(&a, 710, 465, 130, 2, "profile-group-light-130");
        assert!(a.accessible_contacts().iter().any(|(_, label, _)| label == "Участники 34"));
        a.contact_event(&json!({"@type":"updateSupergroup","supergroup":{"id":712,"member_count":34}}));
        {
            let m = a.model.borrow();
            let chat = m.selected().unwrap();
            assert_eq!(a.contact_status(&m, chat, "Группа"), "34 участника");
            assert_eq!(a.contact_status(&m, chat, ""), "");
        }
        a.contact_ui.borrow_mut().apply_member_access(712, &json!({"can_get_members":false,"member_count":34}));
        assert!(!a.accessible_contacts().iter().any(|(key, _, _)| key.ends_with(":members")));
        let prior = a.contact_ui.borrow_mut().snapshot().unwrap();
        let mut media =
            State { page: Some(Page::Messages(-712, MEDIA_TABS[0].1)), back: vec![prior], ..Default::default() };
        media.append_media(
            &a.model.borrow(),
            &json!({"messages":(0..24).map(|i|tiles.message(i)).collect::<Vec<_>>(),"next_from_message_id":1976}),
        );
        assert_eq!(media.results.len(), 24);
        assert!(media.results[0].thumb.is_some());
        assert!(media.results[4].thumb.is_none() && media.results[8].thumb.is_none());
        a.contact_ui.replace(media);
        frame(&a, 1100, 725, 100, 1, "profile-media-dark");
        assert!(a.files.borrow().pictures.bench_counts()[3] >= 5);
        frame(&a, 710, 465, 130, 2, "profile-media-light-130");
        let layout = MediaLayout::new(a.geo.get(), true);
        let last = layout.cols * layout.visible - 1;
        assert_eq!(
            a.contact_focus_next(&format!("contact:0:media:{last}"), VK_RIGHT, false),
            Some(format!("contact:0:media:{}", last + 1))
        );
        assert_eq!(a.contact_ui.borrow().scroll, 1);
        a.contact_ui.replace(State { page: Some(Page::Messages(-712, MEDIA_TABS[2].1)), ..Default::default() });
        frame(&a, 710, 465, 130, 1, "profile-media-empty-130");
        a.contact_ui.borrow_mut().media_error(MemberFailure::Denied);
        frame(&a, 710, 465, 130, 2, "profile-media-denied-130");
        assert!(!a.accessible_contacts().iter().any(|(key, _, _)| key.ends_with(":more")));
        a.model.borrow_mut().stream = true;
        assert!(a.accessible_contacts().is_empty());
        assert!(a.session.borrow().is_none());
        a.files.borrow_mut().pictures.clear();
        DestroyWindow(a.hwnd);
        visual_system::refresh(1);
        visual_system::set_text_scale(100);
    }
}
