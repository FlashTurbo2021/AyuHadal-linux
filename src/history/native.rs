//! Native font and hidden-window checks for conversation rendering.
use super::*;
use serde_json::{json, Value};
use windows_sys::Win32::{
    Foundation::RECT,
    UI::{
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
        WindowsAndMessaging::*,
    },
};

#[test]
fn labels_fit_native_fonts_at_every_text_scale_and_dpi() {
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        assert!(!dc.is_null());
        let initial = crate::visual_system::text_scale();
        for percent in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(percent);
            for dpi in [96, 120, 144, 168, 192] {
                let mut g = Geo::from_pixels(scale(710, dpi), scale(465, dpi), dpi);
                g.side = 350;
                let fonts = Fonts::new(dpi);
                let saved = SaveDC(dc);
                for requested in [0, 590, 850] {
                    g.channel_width = requested;
                    let p = Pen {
                        dc,
                        g,
                        fonts: &fonts,
                        underlay: None,
                    };
                    let t = crate::view::theme();
                    for label in [
                        "Нет сообщений",
                        "Нет совпадений",
                        "Непрочитанные",
                        "30 сентября 2026",
                    ] {
                        let [x, _, w, _] = states::chip(&p, &t, label, 120, SMALL);
                        assert!(x >= g.side + 16 && x + w <= g.w - 16);
                        assert!(
                            p.label_width(label, SMALL, 28) + 16 <= w,
                            "{percent}/{dpi}: {label}"
                        );
                    }
                    let c = g.composer();
                    for (label, caption, over) in [
                        ("Подпись · Сократить на 65535", true, true),
                        ("Подпись · Сократить на 8", true, true),
                        ("Текст · Сократить на 65535", false, true),
                        ("Текст · Осталось 128", false, false),
                        ("Подпись · Осталось 128", true, false),
                    ] {
                        let digits = label.split_whitespace().last().unwrap().len();
                        let h = c.counter_height(g.side, percent, caption, over, digits);
                        if digits == 1 {
                            assert_eq!(h, 24);
                        }
                        let [_, _, width, _] = c.counter_rect(g.side, h, percent, caption, over);
                        let line = if h > 24 {
                            label.split_once(" · ").unwrap().1
                        } else {
                            label
                        };
                        let used = p.label_width(line, SMALL, 24);
                        assert!(
                            used <= width,
                            "{percent}/{dpi}/{requested} {line}: {used}>{width}"
                        );
                    }
                    let retry_width = crate::composer_geometry::retry_rect(g.w, g.side, 80)[2];
                    let button = p.label_width("Повторить", BOLD, 32) + 20;
                    for text in [
                        "Ранние сообщения",
                        "Новые сообщения",
                        "Переход к сообщению",
                        "Последние сообщения",
                    ] {
                        assert!(
                            p.label_width(text, SMALL, 20) <= retry_width - button - 28,
                            "{percent}/{dpi}: {text}"
                        );
                    }
                    let [_, time, edited, _, _] = footer_slots(
                        &Message {
                            edited: true,
                            ..Default::default()
                        },
                        None,
                    );
                    for label in ["23:59", "00:00", "08:08", "20:20"] {
                        assert!(p.label_width(label, SMALL, 20) < time);
                    }
                    assert!(p.label_width("изменено", SMALL, 20) <= edited - 3);
                    let failed = footer_slots(
                        &Message {
                            pending: true,
                            ..Default::default()
                        },
                        None,
                    )[1];
                    assert!(p.label_width("Ожидание", SMALL, 20) <= failed);
                }
                RestoreDC(dc, saved);
            }
        }
        crate::visual_system::set_text_scale(initial);
        DeleteDC(dc);
    }
}

unsafe fn settle(a: &App) {
    for _ in 0..140 {
        crate::offscreen(a, |_, _, _| {});
        if !a.ui.borrow().history.pending() {
            return;
        }
    }
    panic!("history did not reach a stable layout");
}

#[test]
fn footer_respects_final_visual_cluster_on_wrapped_text() {
    unsafe {
        let _graphics = crate::rich_layout::ThreadGraphics;
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        assert!(!dc.is_null());
        let original = crate::visual_system::text_scale();
        for percent in [90, 100, 130] {
            crate::visual_system::set_text_scale(percent);
            for dpi in [96, 120, 168, 192] {
                let fonts = Fonts::new(dpi);
                let old = SelectObject(dc, fonts.0[BODY]);
                let layout = |text: &str| {
                    crate::rich_layout::Layout::new(
                        dc,
                        text,
                        &Value::Null,
                        scale(350, dpi),
                        dpi,
                        &Default::default(),
                        false,
                        false,
                    )
                };
                for tail in [
                    "В пути",
                    "في الطريق",
                    "שלום עולם",
                    "RU שלום 12",
                    "نعم  2026 г.",
                    "Скоро   ",
                    "да\u{200b}",
                    "test \u{200e}...",
                ] {
                    let single = layout(tail.trim_end());
                    let wrapped = layout(&format!(
                        "Увидимся сегодня вечером у старого моста.\r\n{tail}"
                    ));
                    let end = wrapped.last_line_width();
                    assert!(
                        end + 1 >= single.width && end <= wrapped.width,
                        "{percent}/{dpi} {tail:?} {end} < {}",
                        single.width
                    );
                    if tail == "В пути" {
                        assert!(end < wrapped.width);
                    }
                }
                SelectObject(dc, old);
            }
        }
        crate::visual_system::set_text_scale(original);
        DeleteDC(dc);
    }
}

unsafe fn size(a: &App, width: i32, height: i32, side: u16, percent: u16, theme: u8, center: bool) {
    let mut prefs = a.preferences.get();
    prefs.sidebar_width = side;
    prefs.text_scale = percent;
    prefs.theme = theme;
    prefs.center_chats = center;
    a.preferences.set(prefs);
    crate::visual_system::refresh(theme);
    a.update_fonts();
    let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: scale(width, dpi),
        bottom: scale(height, dpi),
    };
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
    SendMessageW(a.hwnd, crate::RESIZE_INPUT, 0, 0);
    settle(a);
}

fn message(id: i64) -> Value {
    let text = match id % 5 {
        0 => "Я уже заряжаю камеру",
        1 => "Свет после дождя будет отличный",
        2 => "Тогда встречаемся у моста?",
        3 => "Да, а потом пройдёмся до набережной",
        _ => "Возьму штатив и термос с чаем",
    };
    json!({"@type":"message","chat_id":710,"id":id,"date":1700000000+id*60,
        "sender_id":{"@type":"messageSenderUser","user_id":if id%2==0{710}else{22}},
        "can_be_saved":true,"is_outgoing":id%2!=0,
        "content":{"@type":"messageText","text":{"text":text}}})
}

#[test]
#[ignore = "explicit hidden Telegram article fixture with isolated profile storage"]
fn native_rich_article_card() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.reset_model("Тестовый профиль", false, false);
        let title = "Москва у воды";
        let summary = "Пешком от Нескучного сада до Крымского моста за час.";
        let hidden = "Тайный маршрут";
        let mut article = message(42);
        article["content"] = json!({
            "@type":"messageRichMessage",
            "message":{"@type":"richMessage","is_full":true,"blocks":[
                {"@type":"pageBlockSectionHeading","text":{"@type":"richTextPlain","text":title}},
                {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[
                    {"@type":"richTextPlain","text":"Место встречи — "},
                    {"@type":"richTextSpoiler","text":{"@type":"richTextPlain","text":hidden}}
                ]}}
            ]}
        });
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.handle(&json!({"@type":"chat","id":710,"title":"Аня Соколова",
                "type":{"@type":"chatTypePrivate","user_id":710},
                "positions":[{"list":crate::folders::list(0),"order":"100"}]}));
            m.sort_live();
            let i = m.ids[&710];
            m.choose(i, String::new());
            let mut intro = message(41);
            intro["content"]["text"]["text"] = json!("Куда пойдём в субботу?");
            let mut revised = article["content"].clone();
            for value in [intro, article] {
                m.handle(&json!({"@type":"updateNewMessage","message":value}));
            }
            let msg = &m.row(42).unwrap().data;
            let preview = msg.article.as_deref().unwrap();
            assert!(preview.rich.is_some() && preview.url.is_empty());
            assert_eq!(preview.title, title);
            assert!(msg.text.contains(title) && !msg.text.contains(hidden));
            assert!(preview.description.contains("•••") && !preview.description.contains(hidden));
            revised["message"]["blocks"][1]["text"] = json!({"@type":"richTextPlain","text":summary});
            m.handle(&json!({"@type":"updateMessageContent","chat_id":710,"message_id":42,
                "new_content":revised}));
            assert_eq!(m.row(42).unwrap().data.article.as_ref().unwrap().description, summary);
        }
        a.input_visible();
        for (w, h, side, scale, theme, name) in [
            (1100, 725, 0, 100, 1, "conversation-rich-article"),
            (710, 465, 350, 130, 2, "conversation-rich-article-narrow"),
        ] {
            size(&a, w, h, side, scale, theme, false);
            let palette = crate::view::theme();
            for bg in [palette.bubble, palette.own, palette.picked] {
                use crate::visual_system::resolve;
                let (fill, ink) = crate::articles::Preview::read_colors(&palette, bg);
                assert!(crate::visual_data::contrast(resolve(fill), resolve(ink)) >= 4.5);
            }
            let (card, builds) = {
                let ui = a.ui.borrow();
                let row = &ui.history.rows[&42];
                assert!(row.layout.is_none() && row.th == 0 && !row.large_visual);
                assert!(row.article_title_h > 0 && row.article_inline);
                assert_eq!(row.h, 2 * TOP + i32::from(row.article_h));
                assert_eq!(ui.article_hits.len(), 1);
                let (card, id) = ui.article_hits[0];
                assert_eq!(id, 42);
                assert_eq!(card[3], i32::from(row.article_h));
                assert_eq!(card[2], row.w - 2 * PAD);
                let button_center = (card[0] + crate::articles::Preview::read_width() / 2, card[1] + card[3] - 15);
                assert!(crate::composer_geometry::contains(card, button_center.0, button_center.1));
                assert_eq!(ui.hit(button_center.0, button_center.1).unwrap().id, id);
                assert!(ui.links.is_empty() && ui.spoiler_hits.is_empty());
                (card, ui.history.test_plan_builds())
            };
            crate::accessibility::verify_rich_article(&a, title, Some(card));
            settle(&a);
            // A missing font glyph can still have a valid accessibility name.
            // Check the visible book spine and the two open pages as well.
            crate::offscreen(&a, |dc, _, _| {
                let g = a.geo.get();
                let icon = if scale > 110 { 19 } else { 17 };
                let left = g.s(card[0] + 12);
                let side = (g.s(card[0] + 12 + icon) - left) | 1;
                let x = left + side / 2;
                let y = g.s(card[1] + card[3] - 15);
                let spine = GetPixel(dc, x, y);
                let page = GetPixel(dc, x - side / 4, y);
                let (_, ink) = crate::articles::Preview::read_colors(&palette, palette.bubble);
                assert_eq!(spine, rgb(ink));
                assert_ne!(page, spine);
                assert_eq!(GetPixel(dc, x + side / 4, y), page);
            });
            assert_eq!(a.ui.borrow().history.test_plan_builds(), builds);
            crate::check::frame(&a, name);
        }
        a.model.borrow_mut().stream = true;
        settle(&a);
        {
            let ui = a.ui.borrow();
            assert!(ui.article_hits.is_empty() && ui.links.is_empty());
            assert_eq!(ui.history.rows[&42].article_h, 0);
        }
        crate::accessibility::verify_rich_article(&a, title, None);
        crate::check::frame(&a, "conversation-rich-article-stream");
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "explicit hidden density comparison with isolated profile storage"]
fn native_conversation_density() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.reset_model("Тестовый профиль", false, false);
        let chat = json!({"@type":"chat","id":710,"title":"Аня Соколова","type":{"@type":"chatTypePrivate","user_id":710},
            "positions":[{"list":crate::folders::list(0),"order":"100"}]});
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.handle(&chat);
            m.sort_live();
            let i = m.ids[&710];
            m.choose(i, String::new());
        }
        a.input_visible();
        for (start, group_len, label) in [(0, 1, "alternating"), (60, 3, "grouped")] {
            {
                let mut m = a.model.borrow_mut();
                for id in start + 1..=start + 60 {
                    let mut msg = message(id);
                    msg["date"] = json!(1_700_049_600 + id);
                    let out = ((id - 1) / group_len) % 2 != 0;
                    msg["is_outgoing"] = json!(out);
                    msg["sender_id"]["user_id"] = json!(if out { 22 } else { 710 });
                    msg["content"]["text"]["text"] = json!(match id % 6 {
                        0 => "До встречи!",
                        1 => "Что по планам?",
                        2 => "Уже у моста",
                        3 => "Прямо у входа",
                        4 => "Понял, спасибо",
                        _ => "Скоро буду",
                    });
                    m.handle(&json!({"@type":"updateNewMessage","message":msg}));
                }
            }
            a.scroll.set(0);
            for (w, h) in [(710, 465), (1100, 725), (1440, 900)] {
                size(&a, w, h, 0, 100, 1, false);
                let g = a.geo.get();
                assert_eq!((g.w, g.h, g.extra), (w, h, 0));
                assert_eq!(crate::visual_system::text_scale(), 100);
                assert!(!crate::visual_system::compact_density());
                let ui = a.ui.borrow();
                let history = &ui.history;
                let latest = history.rows.get(&(start + 60)).unwrap();
                assert!(latest.th <= 24);
                let mut full = 0;
                let mut baseline = 0;
                // Pre-redesign constants at 100%, using the same actual
                // DirectWrite line height for each short one-line message.
                let mut used = 74 + 52 + 12;
                for n in 0..45 {
                    let id = start + 60 - n;
                    let row = &history.rows[&id];
                    assert_eq!(row.th, latest.th);
                    let legacy_width = ((w - g.side - 40) * 4 / 5).min(640);
                    assert!(row.tw + 24 + 67 + 8 <= legacy_width);
                    used += row.th
                        + 22
                        + if n == 0 {
                            0
                        } else if n % group_len == 0 {
                            12
                        } else {
                            4
                        };
                    if used <= h {
                        baseline += 1;
                    }
                    if ui
                        .hits
                        .iter()
                        .any(|hit| hit.id == id && hit.rect[3] == row.h)
                    {
                        full += 1;
                    }
                }
                println!(
                    "density {w}x{h} dpi={} {label} original={baseline} current={full} height={} line={}",
                    g.dpi, latest.h, latest.th
                );
                assert!(full > baseline);
                let built = history.test_plan_builds();
                drop(ui);
                settle(&a);
                assert_eq!(built, a.ui.borrow().history.test_plan_builds());
                crate::check::frame(&a, &format!("conversation-{label}-{w}"));
            }
        }
        {
            let mut m = a.model.borrow_mut();
            m.users.insert(710, "Аня Соколова".into());
            m.users.insert(711, "Илья Попов".into());
            m.handle(&json!({"@type":"chat","id":-107,"title":"Фотопрогулка",
                "type":{"@type":"chatTypeBasicGroup","basic_group_id":107},
                "permissions":{"can_send_basic_messages":true},
                "positions":[{"list":crate::folders::list(0),"order":"200"}]}));
            m.sort_live();
            let i = m.ids[&-107];
            m.choose(i, String::new());
            for (id,sender,text) in [
                (201,710,"Запланируем прогулку на субботу?"),
                (202,710,"Утром обещали небольшой дождь, потом выглянет солнце. Я захвачу штатив и запасной аккумулятор."),
                (203,710,"Встречаемся у старого моста"),
                (204,22,"Отлично, я с вами"),
                (205,22,"Успею к одиннадцати"),
                (206,711,"Можем начать чуть позже? В половине двенадцатого я буду рядом с фонтаном, там есть удобная скамейка."),
                (207,711,"И кофе по соседству"),
                (208,710,"Пусть будет в 11:30, встретимся у фонтана"),
                (209,710,"До субботы!"),
            ] {
                let mut v=message(id);
                v["chat_id"]=json!(-107);
                v["sender_id"]["user_id"]=json!(sender);
                v["is_outgoing"]=json!(sender==22);
                v["content"]["text"]["text"]=json!(text);
                m.handle(&json!({"@type":"updateNewMessage","message":v}));
            }
            let row = m.chats[i]
                .recent
                .iter_mut()
                .find(|r| r.data.id == 208)
                .unwrap();
            row.data.reactions = vec![("👍".into(), 2, true), ("❤".into(), 3, false)];
        }
        a.scroll.set(0);
        for (w, h, scale, theme) in [(710, 465, 130, 2), (1100, 725, 100, 1), (1440, 900, 100, 1)] {
            size(&a, w, h, 0, scale, theme, false);
            {
                let ui = a.ui.borrow();
                let history = &ui.history;
                let named: Vec<_> = (201..=209)
                    .filter(|id| history.rows[id].author.is_some())
                    .collect();
                assert_eq!(named, [201, 206, 208]);
                assert!(history.rows[&209].author.is_none());
                assert!(
                    history.rows[&208].w >= reaction_room(&a.model.borrow().row(208).unwrap().data)
                );
                assert!(ui
                    .hits
                    .windows(2)
                    .all(|p| p[1].rect[1] + p[1].rect[3] <= p[0].rect[1]));
            }
            crate::check::frame(&a, &format!("conversation-group-{w}"));
        }
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "explicit hidden native conversation fixture with isolated profile storage"]
fn native_conversation_and_history_retry() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.reset_model("Тестовый профиль", false, false);
        let chat = json!({"@type":"chat","id":710,"title":"Аня Соколова","type":{"@type":"chatTypePrivate","user_id":710},
            "has_protected_content":false,"message_auto_delete_time":0,"positions":[{"list":crate::folders::list(0),"order":"100"}]});
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.handle(&chat);
            m.sort_live();
            let i = m.ids[&710];
            m.choose(i, String::new());
        }
        a.input_visible();
        size(&a, 710, 465, 350, 130, 2, false);
        crate::check::frame(&a, "conversation-empty-130");
        {
            let mut r = a.resume.borrow_mut();
            r.loaded = true;
            r.dev_archive.deleted = true;
        }
        a.dev_archive_event(&chat);
        for id in 31..=35 {
            let v = json!({"@type":"updateNewMessage","message":message(id)});
            a.dev_archive_event(&v);
            a.model.borrow_mut().handle(&v);
        }
        let event = json!({"@type":"updateDeleteMessages","chat_id":710,"message_ids":[31,33,35],"is_permanent":true,"from_cache":false});
        a.dev_archive_event(&event);
        a.model.borrow_mut().handle(&event);
        size(&a, 1100, 725, 0, 100, 1, false);
        crate::check::frame(&a, "conversation-archive");
        {
            let ui = a.ui.borrow();
            let mut order = ui
                .hits
                .iter()
                .map(|h| (h.rect[1], h.id))
                .chain(ui.archive_hits.iter().map(|(r, id)| (r[1], *id)))
                .collect::<Vec<_>>();
            order.sort_unstable();
            assert_eq!(
                order.iter().map(|r| r.1).collect::<Vec<_>>(),
                [31, 32, 33, 34, 35]
            );
            assert_eq!(ui.archive_hits.len(), 3);
            for (_, id) in &ui.archive_hits {
                assert!(ui.history.archive_name(*id).contains("Удаление замечено"));
            }
        }
        size(&a, 710, 465, 350, 130, 2, true);
        crate::check::frame(&a, "conversation-archive-narrow-130");
        a.resume.replace(Default::default());
        a.ui.borrow_mut().history.invalidate();
        {
            let mut m = a.model.borrow_mut();
            m.text_limits.text = 32;
            m.text_limits.caption = 8;
            for id in 36..=60 {
                m.handle(&json!({"@type":"updateNewMessage","message":message(id)}));
            }
            let idx = m.active;
            let c = &mut m.chats[idx];
            c.newer = true;
            c.has_more = true;
        }
        let draft = "До встречи!";
        a.update_input(&crate::accounts::wide(draft));
        for (width, side, percent, theme, center, tag) in [
            (710, 350, 130, 2, true, "narrow-130"),
            (710, 308, 100, 1, false, "narrow"),
            (1100, 0, 130, 1, false, "desktop-130"),
        ] {
            for caption in [false, true] {
                a.ui.borrow_mut().edit = caption.then(|| crate::interaction::Edit {
                    id: 59,
                    draft: String::new(),
                    caption,
                    sending: false,
                });
                size(
                    &a,
                    width,
                    if width == 710 { 465 } else { 725 },
                    side,
                    percent,
                    theme,
                    center,
                );
                let (label, over, rect) = crate::compose_view::counter(&a, &a.ui.borrow()).unwrap();
                assert_eq!(over, caption);
                assert_eq!(
                    label,
                    if caption {
                        "Подпись · Сократить на 3"
                    } else {
                        "Текст · Осталось 21"
                    }
                );
                let controls = a.geo.get().composer();
                assert_eq!(rect[0] + rect[2], controls.editor[0] + controls.editor[2]);
                assert!(rect[1] + rect[3] <= controls.editor[1]);
                assert!(rect[0] + rect[2] < controls.emoji[0]);
                let mode = if caption { "caption" } else { "text" };
                crate::check::frame(&a, &format!("conversation-{mode}-{tag}"));
            }
        }
        a.ui.borrow_mut().edit = None;
        a.model.borrow_mut().text_limits = Default::default();
        size(&a, 710, 465, 350, 130, 1, false);
        a.scroll.set(350);
        settle(&a);
        let builds = a.ui.borrow().history.test_plan_builds();
        settle(&a);
        assert_eq!(builds, a.ui.borrow().history.test_plan_builds());
        let (session, commands, events) = crate::network::memory_session();
        assert!(a.session.replace(Some(session)).is_none());
        let next = || {
            commands
                .try_iter()
                .find(|r| r["@extra"]["op"] == "history")
                .expect("history request")
        };
        for (forward, from, range, label) in [
            (false, 32, 20..=32, "Ранние сообщения"),
            (true, 60, 60..=72, "Новые сообщения"),
        ] {
            let anchor = a.nav_scroll_anchor().unwrap();
            let offset = a.scroll.get();
            a.load_history_edge(forward);
            let request = next();
            assert_eq!(request["from_message_id"], from);
            events
                .send(json!({"@type":"error","code":503,"@extra":request["@extra"]}))
                .unwrap();
            a.drain();
            settle(&a);
            assert_eq!(a.scroll.get(), offset);
            assert!(retry_name(a.model.borrow().selected().unwrap()).contains(label));
            let jump = a.history_jump_rect().expect("scrolled conversation");
            assert!(a
                .ui
                .borrow()
                .hits
                .iter()
                .all(|hit| hit.rect[0] + hit.rect[2] <= jump[0]));
            let (x, y, w, h) = {
                let [x, y, w, h] = a.history_retry_rect(&a.model.borrow()).unwrap();
                (x, y, w, h)
            };
            crate::check::frame(
                &a,
                if forward {
                    "conversation-retry-newer"
                } else {
                    "conversation-retry-older"
                },
            );
            a.click(x + w / 2, y + h / 2);
            let retry = next();
            assert_eq!(retry["from_message_id"], from);
            assert_eq!(retry["offset"], request["offset"]);
            assert_ne!(
                retry["@extra"]["page_token"],
                request["@extra"]["page_token"]
            );
            let rows = range.rev().map(message).collect::<Vec<_>>();
            events
                .send(json!({"@type":"messages","@extra":retry["@extra"],"messages":rows}))
                .unwrap();
            a.drain();
            settle(&a);
            assert_eq!(crate::get_text(a.editor), draft);
            assert_eq!(a.nav_scroll_anchor(), Some(anchor));
            let m = a.model.borrow();
            let c = m.selected().unwrap();
            assert!(c.retry.is_none() && !c.loading);
            assert!(c
                .recent
                .windows(2)
                .all(|pair| pair[0].data.id < pair[1].data.id));
            assert_eq!(c.recent.first().unwrap().data.id, 20);
            if forward {
                assert_eq!(c.recent.last().unwrap().data.id, 72);
            }
        }
        // A failed jump keeps the current page. Only the successful retry
        // may move the viewport to the explicitly requested message.
        let target = crate::nav_data::View {
            key: crate::nav_data::Key {
                chat: 710,
                topic: 0,
            },
            row: 12,
            y: HEAD + 68,
            offset: 0,
            latest: false,
        };
        let anchor = a.nav_scroll_anchor();
        let offset = a.scroll.get();
        assert!(a.nav_apply_view(target));
        let request = next();
        assert_eq!(request["@extra"]["target"], target.row);
        events
            .send(json!({"@type":"error","code":503,"@extra":request["@extra"]}))
            .unwrap();
        a.drain();
        settle(&a);
        assert_eq!(a.nav_scroll_anchor(), anchor);
        assert_eq!(a.scroll.get(), offset);
        assert_eq!(crate::get_text(a.editor), draft);
        assert!(retry_name(a.model.borrow().selected().unwrap()).contains("Переход к сообщению"));
        crate::check::frame(&a, "conversation-retry-target");
        let [x, y, w, h] = a.history_retry_rect(&a.model.borrow()).unwrap();
        a.click(x + w / 2, y + h / 2);
        let retry = next();
        assert_eq!(retry["@extra"]["target"], target.row);
        assert_eq!(retry["offset"], request["offset"]);
        let rows = (1..=31).rev().map(message).collect::<Vec<_>>();
        events
            .send(json!({"@type":"messages","@extra":retry["@extra"],"messages":rows}))
            .unwrap();
        a.drain();
        settle(&a);
        assert_eq!(crate::get_text(a.editor), draft);
        assert!(a.model.borrow().selected().unwrap().retry.is_none());
        assert!(a
            .ui
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.id == target.row && hit.rect[1] == target.y));
        a.session.borrow_mut().take();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        DestroyWindow(a.hwnd);
    }
}
