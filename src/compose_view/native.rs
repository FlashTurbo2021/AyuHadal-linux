//! Synthetic chats only. Never invoke a capture action or create a session.
use super::*;
use crate::{
    dialogs::SendRights,
    interaction::{Edit, Upload},
};
use serde_json::json;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{CreateCompatibleDC, DeleteDC, GetPixel},
    UI::{
        Controls::{EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_SETSEL},
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
        WindowsAndMessaging::*,
    },
};

fn conversation(channel: bool) -> Model {
    let mut m = Model::login("Тестовый профиль", false, 0);
    m.ready = true;
    m.connected = true;
    m.me = 22;
    let (id, name, ty) = if channel {
        (
            -710,
            "Прогулки у воды",
            json!({"@type":"chatTypeSupergroup","supergroup_id":710,"is_channel":true}),
        )
    } else {
        (710, "Аня Соколова", json!({"@type":"chatTypePrivate","user_id":710}))
    };
    m.handle(&json!({"@type":"chat","id":id,"title":name,"type":ty,
        "positions":[{"list":crate::folders::list(0),"order":"900"}]}));
    m.sort_live();
    m.choose(m.ids[&id], String::new());
    for (n, text) in
        ["Завтра обещают солнце", "Встретимся у моста?", "Да, в семь. Пришлёшь маршрут?"].iter().enumerate()
    {
        let out = !channel && n == 1;
        let sender = if channel {
            json!({"@type":"messageSenderChat","chat_id":id})
        } else {
            json!({"@type":"messageSenderUser","user_id":if out {m.me} else {id}})
        };
        m.handle(&json!({"@type":"message","id":40+n,"chat_id":id,"sender_id":sender,
            "date":1700000000+n*60,"can_be_saved":true,"is_outgoing":out,
            "content":{"@type":"messageText","text":{"text":text}}}));
    }
    m
}

#[test]
fn notifications_require_a_read_only_channel_and_an_available_profile() {
    let g = Geo::from_pixels(1440, 900, 96);
    let mut ui = State::default();
    let visible = |m: &Model, ui: &State| channel_notifications(g, m, ui).is_some();
    let mut m = conversation(true);
    assert!(visible(&m, &ui));
    assert!(!visible(&conversation(false), &ui));
    let i = m.active;
    m.chats[i].blocked = true;
    assert!(!visible(&m, &ui));
    m.chats[i].blocked = false;
    m.ready = false;
    assert!(!visible(&m, &ui));
    m.ready = true;
    m.stream = true;
    assert!(!visible(&m, &ui));
    m.stream = false;
    m.bot = true;
    assert!(!visible(&m, &ui));
    m.bot = false;
    ui.selected.insert(42);
    assert!(!visible(&m, &ui));
    ui.selected.clear();
    ui.forward.push(42);
    assert!(!visible(&m, &ui));
    ui.forward.clear();
    m.groups.insert((true, 710), SendRights { text: true, ..Default::default() });
    assert!(m.can_write());
    assert!(!visible(&m, &ui));
}

#[test]
fn native_action_labels_fit_their_smallest_slots() {
    unsafe {
        let original = crate::visual_system::text_scale();
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        assert!(!dc.is_null());
        for percent in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(percent);
            for dpi in [96, 120, 144, 168, 192] {
                let mut g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
                g.side = 350;
                let fonts = Fonts::new(dpi);
                let p = Pen { dc, g, fonts: &fonts, underlay: None };
                let button = composer_geometry::notification_rect(g.side, g.w, 413, percent);
                let article = composer_geometry::Composer::new(g.w, g.h, g.side, 120)
                    .at_scale(percent)
                    .article(percent)
                    .unwrap();
                for (s, font, room) in [
                    (NOTIFICATIONS_LABEL, BOLD, button[2] - 72),
                    ("Статья", actions::article_font(percent), article[2] - 4),
                    ("Качество", SUB, 96),
                    ("MD", BOLD, g.composer().preview[2]),
                    ("Отправить", SUB, 110),
                    ("Слушать", SUB, 110),
                ] {
                    let used = p.label_width(s, font, 32);
                    assert!(used <= room, "{s} at {dpi}/{percent} uses {used} of {room}");
                }
            }
        }
        crate::visual_system::set_text_scale(original);
        DeleteDC(dc);
    }
}

unsafe fn size(a: &App, width: i32, height: i32, side: u16, percent: u16, theme: u8) {
    let mut prefs = a.preferences.get();
    prefs.sidebar_width = side;
    prefs.text_scale = percent;
    prefs.theme = theme;
    prefs.motion = false;
    a.preferences.set(prefs);
    crate::visual_system::refresh(theme);
    a.update_fonts();
    let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
    let mut r = RECT { left: 0, top: 0, right: scale(width, dpi), bottom: scale(height, dpi) };
    AdjustWindowRectExForDpi(&mut r, crate::STYLE, 0, 0, dpi as u32);
    SetWindowPos(
        a.hwnd,
        std::ptr::null_mut(),
        0,
        0,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    a.relayout();
}

unsafe fn frame(a: &App, name: &str) {
    a.input_visible();
    SendMessageW(a.hwnd, crate::RESIZE_INPUT, 0, 0);
    for _ in 0..20 {
        crate::offscreen(a, |_, _, _| {});
        if !a.ui.borrow().history.pending() {
            crate::check::frame(a, name);
            return;
        }
    }
    panic!("composer fixture did not settle");
}

unsafe fn whole_lines(a: &App, at_end: bool) {
    let hwnd = a.editor;
    let count = SendMessageW(hwnd, EM_GETLINECOUNT, 0, 0) as usize;
    let rows = count.min(5);
    let first = if at_end { count - rows } else { 0 };
    assert!(rows >= 4);
    let rich = crate::rich::is_rich_editor(hwnd);
    let y = |line| viewport::line_top(hwnd, rich, line).unwrap();
    let height = crate::client(hwnd).bottom;
    let step = y(first + 1) - y(first);
    assert_eq!(SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0) as usize, first);
    assert!(y(first).abs() <= 1, "partial first line at {}", y(first));
    let bottom = y(first + rows - 1) + step;
    assert!((bottom - height).abs() <= 1, "{rows} full rows end at {bottom}, client height {height}");
}

#[test]
#[ignore = "hidden Win32 composer screenshots with synthetic data, no network or microphone"]
fn native_composer_states() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert!(a.session.borrow().is_none());
        a.reset_model("Тестовый профиль", false, false);
        a.model.replace(conversation(false));
        size(&a, 1100, 725, 0, 100, 1);
        let status = || Submit::current(&a, &a.model.borrow(), &a.ui.borrow());
        let action = |target| {
            tools(&a, &a.ui.borrow()).into_iter().flatten().find(|(t, _)| *t == target).map(|(_, r)| r)
        };
        let check_tool = |tool: Tool| {
            let rect = action(tool).unwrap();
            let [x, y, w, h] = rect;
            let (x, y) = (x + w / 2, y + h / 2);
            assert_eq!(tool_at(&a, x, y), Some(tool));
            assert!(pointer_hit(&a, x, y));
            assert!(a.ui.try_borrow_mut().is_ok());
            assert_eq!(
                crate::accessibility::composer_tool_for_test(&a, tool.key()),
                Some((tool.label().into(), rect))
            );
            (x, y)
        };
        let check_button = |color| {
            let g = a.geo.get();
            let [x, y, _, h] = g.composer().send;
            crate::offscreen(&a, |dc, _, _| {
                assert_eq!(GetPixel(dc, g.s(x + 8), g.s(y + h / 2)), rgb(color));
            });
        };
        frame(&a, "composer-voice");
        assert_eq!(status(), Submit::Voice);
        assert!(status().enabled() && status().label().contains("микрофона"));
        assert_eq!(crate::accessibility::submit_for_test(&a), Some((Submit::Voice.label().into(), false)));
        check_button(crate::view::theme().picked);
        let initial = a.geo.get().composer().send;
        a.local_send();
        assert!(a.ui.borrow().recording.is_none());
        a.ui.borrow_mut().recovered_mode = Some(crate::text_data::SendMode::Silent);
        assert_eq!(status(), Submit::Empty);
        a.ui.borrow_mut().recovered_mode = None;
        a.ui.borrow_mut().format = crate::rich_message::format("", &serde_json::Value::Null);
        assert_eq!(status(), Submit::Empty);
        a.ui.borrow_mut().format = serde_json::Value::Null;
        a.update_input(&crate::accounts::wide("   \n"));
        assert_eq!(status(), Submit::Empty);
        a.update_input(&crate::accounts::wide("Да, сейчас пришлю карту."));
        frame(&a, "composer-send");
        assert_eq!(status(), Submit::Send);
        assert_eq!(crate::accessibility::submit_for_test(&a), Some((Submit::Send.label().into(), false)));
        assert_eq!(a.geo.get().composer().send, initial);
        check_button(crate::view::theme().accent);
        a.model.borrow_mut().connected = false;
        assert_eq!(status(), Submit::Offline);
        frame(&a, "composer-queued");
        a.model.borrow_mut().connected = true;
        let three = "Прогулка у реки\nНачнём у моста.\nЗайдём за кофе.";
        a.update_input(&crate::accounts::wide(three));
        SendMessageW(a.hwnd, crate::RESIZE_INPUT, 0, 0);
        assert!(action(Tool::Article).is_none());
        let four = format!("{three}\nДальше по набережной до парка.");
        a.update_input(&crate::accounts::wide(&four));
        frame(&a, "composer-article-4");
        check_tool(Tool::Article);
        assert_eq!(a.geo.get().composer().send, initial);
        a.ui.borrow_mut().format = crate::rich_message::format(&four, &serde_json::Value::Null);
        assert!(action(Tool::Article).is_none());
        check_tool(Tool::Markdown);
        a.ui.borrow_mut().format = serde_json::Value::Null;
        a.model.borrow_mut().stream = true;
        assert!(action(Tool::Article).is_none());
        a.model.borrow_mut().stream = false;
        a.ui.borrow_mut().edit =
            Some(Edit { id: 41, draft: String::new(), caption: false, sending: false });
        assert!(action(Tool::Article).is_some());
        a.ui.borrow_mut().edit.as_mut().unwrap().caption = true;
        assert!(action(Tool::Article).is_none());
        a.ui.borrow_mut().edit = None;
        a.update_input(&[0]);
        a.ui.borrow_mut().reply = Some(42);
        assert_eq!(status(), Submit::Voice);
        frame(&a, "composer-reply");

        size(&a, 710, 465, 350, 130, 2);
        // One paragraph wraps into at least four visual lines at 130%.
        a.update_input(&crate::accounts::wide(
            "В семь у моста. По пути возьмём кофе и пройдём вдоль реки до парка. Карта t.me/route",
        ));
        frame(&a, "composer-article-link-130");
        whole_lines(&a, false);
        check_tool(Tool::Article);
        let (x, y) = check_tool(Tool::Link);
        assert!(a.history_click(x, y));
        assert_eq!(a.ui.borrow().format["preview"]["is_disabled"], true);
        assert!(action(Tool::Article).is_some());
        a.ui.borrow_mut().format = serde_json::Value::Null;
        // The hidden editor receives only synthetic focus messages. A draft
        // longer than the viewport must expose all five rows at either end.
        a.update_input(&crate::accounts::wide(
            "Наш маршрут\n1. Мост\n2. Кофейня\n3. Причал\n4. Башня\n5. Парк\nКарта t.me/route",
        ));
        SendMessageW(a.editor, EM_SETSEL, 0, 0);
        frame(&a, "composer-article-start-130");
        whole_lines(&a, false);
        let end = GetWindowTextLengthW(a.editor);
        SendMessageW(a.editor, EM_SETSEL, end as usize, end as isize);
        SendMessageW(a.editor, WM_SETFOCUS, 0, 0);
        frame(&a, "composer-article-end-130");
        whole_lines(&a, true);
        SendMessageW(a.editor, WM_KILLFOCUS, 0, 0);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/archive-original.png");
        let path = path.to_str().unwrap();
        let lock = crate::file_tools::LockedFile::capture(path, false).unwrap();
        let file = Upload {
            path: path.into(),
            name: "Маршрут.png".into(),
            photo: true,
            can_photo: true,
            kind: Kind::Photo,
            info: Default::default(),
            spoiler: true,
            strip_metadata: false,
            conversion: None,
            caption: None,
            temp: None,
            recent_lock: Some(lock.clone()),
            recent_digest: None,
        };
        a.ui.borrow_mut().uploads.push(file);
        assert!(action(Tool::Article).is_none());
        a.update_input(&[0]);
        assert_eq!(status(), Submit::Verifying);
        let mut missing = a.ui.borrow().uploads[0].clone();
        missing.recent_lock = None;
        missing.name = "Второй файл.png".into();
        a.ui.borrow_mut().uploads.push(missing);
        assert_eq!(status(), Submit::Missing);
        a.ui.borrow_mut().uploads.pop();
        lock.hash(&std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(status(), Submit::Send);
        frame(&a, "composer-reply-file-130");
        a.ui.borrow_mut().reply = None;
        frame(&a, "composer-file-130");
        a.ui.borrow_mut().uploads[0].recent_lock = None;
        assert_eq!(status(), Submit::Missing);
        frame(&a, "composer-recover-130");
        a.ui.borrow_mut().uploads.clear();
        a.ui.borrow_mut().edit =
            Some(Edit { id: 41, draft: String::new(), caption: false, sending: false });
        assert_eq!(status(), Submit::Empty);
        a.update_input(&crate::accounts::wide("Давай у моста.\nРядом с парком."));
        frame(&a, "composer-edit-130");
        assert_eq!(status(), Submit::Save);
        assert!(a.geo.get().extra > 0);
        a.ui.borrow_mut().edit.as_mut().unwrap().sending = true;
        assert_eq!(status(), Submit::Saving);
        a.ui.borrow_mut().edit = None;
        a.update_input(&[0]);
        a.ui.borrow_mut().selected.extend([40, 42]);
        assert_ne!(status(), Submit::Voice);
        frame(&a, "composer-selection-130");
        let g = a.geo.get();
        let (left, right) = g.axis();
        let top = g.h - BOTTOM - g.extra;
        assert!(!pointer_hit(&a, left + 10, top + 26));
        for [x, y, w, h] in composer_geometry::selection_cells(right, top) {
            assert!(pointer_hit(&a, x + w / 2, y + h / 2));
        }
        a.reset_model("Тестовый профиль", false, false);
        a.model.replace(conversation(true));
        frame(&a, "composer-channel-130");
        assert!(!a.show_editor());
        assert!(crate::accessibility::submit_for_test(&a).is_none());
        assert_eq!(status(), Submit::Denied);
        let [x, y, w, h] = channel_notifications(a.geo.get(), &a.model.borrow(), &a.ui.borrow()).unwrap();
        assert!(pointer_hit(&a, x + w / 2, y + h / 2));
        assert!(!pointer_hit(&a, x - 1, y + h / 2));
        a.model.borrow_mut().groups.insert((true, 710), SendRights { text: true, ..Default::default() });
        assert_eq!(status(), Submit::Empty);
        a.model.borrow_mut().groups.insert((true, 710), SendRights { voice: true, ..Default::default() });
        assert_eq!(status(), Submit::Voice);
        assert!(a.ui.borrow().recording.is_none());
        assert!(a.session.borrow().is_none());
        DestroyWindow(a.hwnd);
    }
}
