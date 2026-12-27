use super::*;

fn pin(id: i64, text: &str) -> Value {
    json!({"@type":"message","id":id,"chat_id":710,"date":1700000000+id*60,
        "sender_id":{"@type":"messageSenderUser","user_id":710},
        "can_be_saved":true,"is_pinned":true,
        "content":{"@type":"messageText","text":{"text":text}}})
}

fn photo(id: i64, path: &str) -> Value {
    let mut v = pin(id, "");
    v["content"] = json!({"@type":"messagePhoto","caption":{"text":"Рассвет на перевале"},
        "photo":{"sizes":[
            {"width":1200,"height":1200,"photo":{"id":301,"size":4000000}},
            {"width":64,"height":64,"photo":{"id":302,"size":3200,
                "local":{"is_downloading_completed":!path.is_empty(),"path":path}}}
        ]}});
    v
}

fn result(messages: Vec<Value>, total: usize, next: i64) -> Value {
    json!({"@type":"foundChatMessages","messages":messages,
        "total_count":total,"next_from_message_id":next})
}

fn request() -> State {
    let mut s = State::default();
    s.reset(Some(Key { profile: "Тест".into(), account: 22, chat: 710, topic: 0, target: Value::Null }));
    s.start(0, true);
    s
}

#[test]
fn preview_never_retains_hidden_media_or_codes() {
    let mut hidden = photo(8, "placeholder");
    hidden["content"]["has_spoiler"] = json!(true);
    let mut code = photo(7, "placeholder");
    code["content"]["caption"]["text"] = json!("Код подтверждения 123456");
    let mut marked = photo(6, "placeholder");
    marked["content"]["caption"] = json!({"text":"тайна","entities":[
        {"type":{"@type":"textEntityTypeSpoiler"},"offset":0,"length":5}]});
    let mut protected = photo(5, "placeholder");
    protected["can_be_saved"] = json!(false);
    let mut expiring = photo(4, "placeholder");
    expiring["auto_delete_in"] = json!(60);
    let mut once = photo(3, "placeholder");
    once["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeImmediately"});
    let mut original = photo(2, "");
    original["content"]["photo"]["sizes"].as_array_mut().unwrap().remove(0);
    let mut s = request();
    s.receive(&result(vec![hidden, code, marked, protected, expiring, once, original, photo(1, "")], 8, 0), false);
    assert_eq!(s.rows.len(), 8);
    assert!(s.rows[..7].iter().all(|p| p.thumb.is_none()));
    assert_eq!(s.rows[7].thumb.as_ref().unwrap().id, 302);
    assert_eq!(s.rows[1].preview, crate::preview_privacy::HIDDEN);
    for r in &s.menu(false)[..6] {
        assert!(!r.label.contains("123456") && !r.label.contains("тайна") && !r.label.contains("Рассвет"));
    }
    assert!(s.menu(true).iter().all(|r| r.label.contains("ограничениями")));
}

#[test]
fn pages_validate_scope_and_preserve_the_retry_cursor() {
    let mut s = request();
    let topic = crate::topics::target(4);
    s.scope.as_mut().unwrap().target = topic.clone();
    s.scope.as_mut().unwrap().topic = 4;
    let extra = json!({"token":s.token,"chat":710,"topic":4,"target":topic,"from":0});
    assert!(s.accepts(&extra));
    for field in ["token", "chat", "topic", "target", "from"] {
        let mut bad = extra.clone();
        bad[field] = Value::Null;
        assert!(!s.accepts(&bad));
    }
    let scoped = |id| {
        let mut v = pin(id, "Тема");
        v["topic_id"] = topic.clone();
        v
    };
    let mut other = scoped(12);
    other["chat_id"] = json!(711);
    let mut removed = scoped(13);
    removed["is_pinned"] = json!(false);
    s.receive(&result(vec![other, removed, pin(14, "Чужая тема"), scoped(10), scoped(10), scoped(11)], 3, 9), false);
    assert!(!s.accepts(&extra));
    assert_eq!(s.rows.len(), 2);
    assert_eq!(s.current().unwrap().id, 11);
    s.index = 1;
    s.start(s.next, false);
    s.receive(&json!({"@type":"error","code":503}), false);
    assert_eq!(s.phase, Phase::Retry);
    assert_eq!((s.from, s.next, s.current().unwrap().id), (9, 9, 10));
    assert!(s.menu(false)[1].checked);
    s.start(s.from, false);
    s.receive(&result(vec![scoped(10), scoped(9)], 3, 9), false);
    assert_eq!((s.current().unwrap().id, s.total, s.next), (9, 3, 0));
    assert!(s.update(&json!({"@type":"updateMessageIsPinned","message_id":11,"is_pinned":false})));
    assert_eq!((s.phase, s.current().unwrap().id, s.total), (Phase::Ready, 9, 2));
    s.start(0, false);
    s.receive(&result(vec![scoped(10), scoped(9)], 3, 8), false);
    s.start(s.next, false);
    s.index = 0;
    s.receive(&result(vec![scoped(8)], 3, 0), false);
    assert_eq!(s.current().unwrap().id, 10, "keep a manual selection made during paging");
    s.start(0, false);
    s.receive(&json!({"@type":"error","code":403}), false);
    assert!(!s.visible());
}

#[test]
fn changes_overtaking_a_page_cannot_revive_old_previews() {
    let mut s = request();
    let edit = json!({"@type":"updateMessageContent","message_id":21});
    assert!(!s.update(&edit));
    s.receive(&result(vec![photo(21, "old")], 1, 0), false);
    assert_eq!(s.phase, Phase::Refresh);
    assert!(s.rows.is_empty());
    s.start(0, false);
    assert!(!s.update(&json!({"@type":"updateMessageContent","message_id":90})));
    s.receive(&result(vec![photo(21, "new"), pin(20, "Второе")], 2, 0), false);
    assert_eq!(s.phase, Phase::Ready);
    s.index = 1;
    assert!(!s.update(&json!({"@type":"updateDeleteMessages","from_cache":true,"message_ids":[21]})));
    assert!(s.update(&edit));
    assert_eq!((s.index, s.total, s.current().unwrap().id), (0, 1, 20));
    assert!(s.update(&json!({"@type":"updateChatHasProtectedContent","has_protected_content":true})));
    assert!(!s.current().unwrap().preview.contains("Второе"));
    assert!(s.update(&json!({"@type":"updateMessageIsPinned","is_pinned":false,"message_id":20})));
    assert!(s.rows.is_empty());
}

#[test]
fn single_and_multiple_pin_targets_are_disjoint_at_fractional_dpi() {
    let mut s = request();
    let one = result(vec![pin(3, "Текст")], 1, 0);
    let many = result(vec![pin(3, "Текст"), pin(2, "Текст")], 3, 1);
    for dpi in [96, 120, 144, 168, 192] {
        let mut g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
        g.side = 350;
        s.receive(&one, false);
        let layout = Layout::new(g, &s);
        assert_eq!(layout.hit(g.w - 60, HEAD + 24), Some(Action::Jump));
        assert_eq!(layout.hit(g.w - 24, HEAD + 24), Some(Action::List));
        s.receive(&many, false);
        s.index = 1;
        let layout = Layout::new(g, &s);
        for (start, end, action) in [
            (g.side, g.w - 116, Action::Jump), (g.w - 116, g.w - 82, Action::Previous),
            (g.w - 82, g.w - 48, Action::More), (g.w - 48, g.w, Action::List),
        ] {
            for px in g.s(start)..g.s(end) {
                assert_eq!(layout.hit(g.hit_unit(px), HEAD), Some(action));
                assert_eq!(layout.hit(g.hit_unit(px), HEAD + HEIGHT), None);
            }
        }
        let mut narrow = g;
        narrow.w = narrow.side + 260;
        assert_eq!(Layout::new(narrow, &s).hit(narrow.w - 24, HEAD), Some(Action::List));
    }
}

// Small, deterministic local landscape through the application's normal
// PNG writer. The native decoder has a real file and no external dependency.
fn landscape() -> crate::paste::Temporary {
    let mut dib = vec![0u8; 40];
    dib[0] = 40;
    dib[4] = 64;
    dib[8] = 64;
    dib[12] = 1;
    dib[14] = 32;
    for y in (0i32..64).rev() {
        for x in 0i32..64 {
            let rgb: u32 = if y > 32 + (x - 11).abs() / 2 { 0x243b59 }
                else if y > 24 + (x - 49).abs() / 2 { 0x536491 }
                else if y > 21 + (x - 23).abs() / 2 { 0xa68092 }
                else if (x - 40).pow(2) + (y - 16).pow(2) < 70 { 0xfff1ba }
                else { 0xf79a88 + y as u32 * 0x101 };
            dib.extend_from_slice(&rgb.to_le_bytes());
        }
    }
    let dir = std::env::temp_dir().join(format!("hadal-pin-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap();
    let file = crate::paste::Temporary(dir.join("sunrise.png"));
    crate::clip_png::save_dib(&dib, &file.0).unwrap();
    file
}

unsafe fn size(a: &App, narrow: bool) {
    let (width, height) = if narrow { (710, 465) } else { (1100, 725) };
    let mut prefs = crate::profiles::Settings::default();
    prefs.motion = false;
    prefs.sidebar_width = if narrow { 350 } else { 0 };
    prefs.text_scale = if narrow { 130 } else { 100 };
    prefs.theme = if narrow { 2 } else { 1 };
    a.preferences.set(prefs);
    crate::visual_system::refresh(prefs.theme);
    a.update_fonts();
    let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
    let mut r = RECT { left: 0, top: 0, right: scale(width, dpi), bottom: scale(height, dpi) };
    AdjustWindowRectExForDpi(&mut r, crate::STYLE, 0, 0, dpi as u32);
    SetWindowPos(a.hwnd, null_mut(), 0, 0, r.right - r.left, r.bottom - r.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    a.relayout();
    SendMessageW(a.hwnd, crate::RESIZE_INPUT, 0, 0);
    crate::offscreen(a, |_, _, _| {});
}

// WM_SIZE calls sync_motion, which intentionally releases all decoded pixels
// for a hidden HWND. Wait for the one visible tile after each such resize.
// Repaints and pin changes below must reuse it without waiting again.
fn settle_thumbnail(a: &App) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let counts = a.files.borrow().pictures.bench_counts();
        assert_eq!(counts[0] + counts[2], 1, "one pending or cached thumbnail");
        if counts[0] == 0 {
            assert_eq!(counts[..4], [0, 0, 1, 1]);
            assert!(counts[4] > 0);
            return;
        }
        assert!(Instant::now() < deadline, "pinned thumbnail did not decode");
        std::thread::sleep(Duration::from_millis(5));
        let _ = a.files.borrow_mut().pictures.drain();
    }
}

unsafe fn check_thumbnail_pixels(a: &App) {
    let g = a.geo.get();
    crate::offscreen(a, |dc, _, _| {
        // The illustration has a peach sky and a dark blue foreground.
        // Neither the fallback glyph nor either theme's field can pass both.
        let x = g.s(g.side + 35);
        let sky = GetPixel(dc, x, g.s(HEAD + 13));
        let ridge = GetPixel(dc, x, g.s(HEAD + 35));
        assert!(sky & 255 > 200 && (sky >> 16) & 255 < 190, "sky: {sky:#x}");
        assert!(ridge & 255 < 70 && (ridge >> 16) & 255 > 75, "ridge: {ridge:#x}");
    });
}

#[test]
#[ignore = "hidden Win32 pins fixture with isolated profile storage"]
fn native_pinned_strip_and_retry() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.reset_model("Тестовый профиль", false, false);
        let (session, commands, events) = crate::network::memory_session();
        a.session.replace(Some(session));
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.handle(&json!({"@type":"chat","id":710,"title":"Аня Соколова",
                "type":{"@type":"chatTypePrivate","user_id":710},"has_protected_content":false,
                "permissions":{"can_send_basic_messages":true},
                "positions":[{"list":crate::folders::list(0),"order":"100"}]}));
            m.sort_live();
            let index = m.ids[&710];
            m.choose(index, String::new());
            for (id, body) in [
                (101, "Посмотрим рассвет с перевала?"),
                (102, "Давай! Там хороший вид на долину."),
                (103, "Закрепила маршрут и точку встречи"),
                (104, "Сколько идти от станции?"),
                (105, "Минут сорок. Успеем, если выйдем в шесть."),
                (106, "Тогда я захвачу кофе"),
            ] {
                let mut v = pin(id, body);
                v["is_pinned"] = json!(false);
                v["is_outgoing"] = json!(id % 2 == 0);
                if id % 2 == 0 { v["sender_id"]["user_id"] = json!(22); }
                m.handle(&json!({"@type":"updateNewMessage","message":v}));
            }
        }
        a.input_visible();
        size(&a, false);
        let search = || {
            let rows = commands.try_iter().filter(|v| v["@extra"]["op"] == "pinned_strip").collect::<Vec<_>>();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["filter"]["@type"], "searchMessagesFilterPinned");
            rows[0]["@extra"].clone()
        };
        a.pins_start();
        a.pins_start();
        let first = search();
        assert_eq!(a.pin_strip_height(&a.model.borrow()), 0);
        a.ui.borrow_mut().pins.deadline = Some(Instant::now());
        a.pins_tick();
        assert_eq!(a.pin_strip_height(&a.model.borrow()), HEIGHT);
        assert!(a.pinned_click(a.geo.get().side + 48, HEAD + 12));
        assert!(commands.try_iter().all(|q| q["@extra"]["op"] != "pinned_strip"));
        crate::check::frame(&a, "Hadal-Pinned-Loading");
        events.send(json!({"@type":"error","code":503,"message":"temporary","@extra":first})).unwrap();
        a.drain();
        let controls = a.pinned_accessible(&a.model.borrow());
        assert_eq!(controls.len(), 1);
        assert!(controls[0].1.contains("Повторить"));
        crate::check::frame(&a, "Hadal-Pinned-Retry");
        assert!(a.pinned_click(a.geo.get().w - 50, HEAD + 24));
        let second = search();
        assert_ne!(first["token"], second["token"]);
        let file = landscape();
        let mut page = result(vec![photo(91, &file.0.to_string_lossy()), pin(90, "Встречаемся у станции"),
            pin(89, "Тропа на северный перевал")], 4, 88);
        page["@extra"] = first;
        assert!(a.pinned_event(&page));
        assert!(a.ui.borrow().pins.rows.is_empty());
        page["@extra"] = second;
        events.send(page).unwrap();
        a.drain();
        assert_eq!(a.ui.borrow().pins.rows.len(), 3);
        assert!(a.model.borrow().row(91).is_none());
        crate::offscreen(&a, |_, _, _| {});
        settle_thumbnail(&a);
        let counts = a.files.borrow().pictures.bench_counts();
        assert_eq!(counts[3], 1);
        for (narrow, name) in [(false, "Hadal-Pinned"), (true, "Hadal-Pinned-Narrow")] {
            size(&a, narrow);
            settle_thumbnail(&a);
            check_thumbnail_pixels(&a);
            crate::check::frame(&a, name);
            assert_eq!(a.files.borrow().pictures.bench_counts(), counts);
            let controls = a.pinned_accessible(&a.model.borrow());
            assert_eq!(controls.len(), 3);
            assert!(controls[0].1.contains("1 из 4") && controls[0].1.contains("Рассвет"));
            let g = a.geo.get();
            let builds = a.ui.borrow().history.test_plan_builds();
            assert!(a.pinned_click(g.w - 65, HEAD + 24));
            assert_eq!(a.ui.borrow().pins.current().unwrap().id, 90);
            crate::offscreen(&a, |_, _, _| {});
            assert_eq!(builds, a.ui.borrow().history.test_plan_builds());
            assert_eq!(a.pinned_accessible(&a.model.borrow()).len(), 4);
            assert!(a.pinned_click(g.w - 99, HEAD + 24));
            check_thumbnail_pixels(&a);
            assert_eq!(a.files.borrow().pictures.bench_counts(), counts);
        }
        a.pins_start();
        assert!(commands.try_iter().all(|v| !matches!(v["@type"].as_str(),
            Some("searchChatMessages" | "downloadFile" | "viewMessages"))));
        a.banner.session_locked.set(true);
        assert_eq!(a.pin_strip_height(&a.model.borrow()), 0);
        assert!(a.pinned_accessible(&a.model.borrow()).is_empty());
        a.banner.session_locked.set(false);
        a.model.borrow_mut().me = 33;
        assert_eq!(a.pin_strip_height(&a.model.borrow()), 0);
        a.model.borrow_mut().me = 22;
        let index = a.model.borrow().active;
        a.model.borrow_mut().chats[index].private = true;
        assert!(a.pinned_accessible(&a.model.borrow())[0].1.contains("ограничениями"));
        a.model.borrow_mut().chats[index].private = false;
        let g = a.geo.get();
        crate::popup::choose_for_test(MORE);
        assert!(a.pinned_click(g.w - 24, HEAD + 24));
        let next = search();
        assert_eq!(next["from"], 88);
        a.pinned_event(&json!({"@type":"error","code":500,"@extra":next}));
        assert!(a.pinned_click(g.w - 96, HEAD + 24));
        let retry = search();
        assert_eq!(retry["from"], 88);
        let mut last = result(vec![pin(88, "Резервная точка")], 4, 0);
        last["@extra"] = retry;
        a.pinned_event(&last);
        assert_eq!(a.ui.borrow().pins.current().unwrap().id, 88);
        crate::popup::choose_for_test(FIRST + 1);
        assert!(a.pinned_click(g.w - 24, HEAD + 24));
        assert_eq!(a.model.borrow().selected().unwrap().highlight, 90);
        assert!(commands.try_iter().any(|q| q["@type"] == "getChatHistory" && q["from_message_id"] == 90));
        a.model.borrow_mut().stream = true;
        assert!(a.pinned_accessible(&a.model.borrow()).is_empty());
        a.pins_start();
        assert!(a.ui.borrow().pins.rows.is_empty());
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.files.borrow_mut().pictures.clear();
        DestroyWindow(a.hwnd);
    }
}
