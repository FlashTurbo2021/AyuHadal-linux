//! Native integration fixtures. All network traffic ends at memory_session.
//! Storage or visibility cases are opt-in and run in separate processes.
use super::*;
#[path="build4.rs"]
mod build4;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::{Duration, Instant};

const CHAT: i64 = 31;
type Pipe = (Receiver<Value>, SyncSender<Value>);

fn isolated() -> PathBuf {
    HEADLESS_TEST.with(|v| v.set(true));
    let root = PathBuf::from(std::env::var_os("HADAL_TEST_DIR").expect("empty test root"));
    assert!(root.is_absolute() && !root.exists());
    std::fs::create_dir(&root).unwrap();
    std::env::set_var("LOCALAPPDATA", &root);
    root
}

fn chat() -> Value {
    json!({"@type":"chat","id":CHAT,"title":"Тестовый чат","type":{"@type":"chatTypePrivate","user_id":CHAT},
        "has_protected_content":false,"message_auto_delete_time":0,"permissions":{"can_send_basic_messages":true,
        "can_send_photos":true,"can_send_documents":true,"can_send_voice_notes":true},"positions":[{"list":folders::list(0),"order":"900"}]})
}
fn msg(id: i64) -> Value {
    json!({"@type":"message","id":id,"chat_id":CHAT,"sender_id":{"@type":"messageSenderUser","user_id":CHAT},
        "date":1700000000+id,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":format!("Сообщение {id}")}}})
}
unsafe fn session(a: &App, p: &profiles::Profile, me: i64) -> Pipe {
    let (mut session, rx, tx) = network::memory_session();
    session.profile = p.clone();
    a.session.replace(Some(session));
    a.reset_model(&p.name, p.bot, false);
    let chat = chat();
    a.dev_archive_event(&chat);
    let mut m = a.model.borrow_mut();
    m.me = me;
    m.connected = true;
    m.handle(&chat);
    m.sort_live();
    m.active = m.ids[&CHAT];
    (rx, tx)
}
unsafe fn wait_ready(a: &App, rx: &Receiver<Value>) {
    let at = Instant::now();
    while a.session_loading() {
        assert!(!a.model.borrow().ready && !a.show_editor());
        assert!(at.elapsed() < Duration::from_secs(60));
        for cmd in rx.try_iter() {
            assert_ne!(cmd["@type"], "sendMessage");
        }
        a.restore_session_tick();
        if a.session_loading() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(a.resume.borrow().loaded && a.model.borrow().ready);
    assert!(!a.resume.borrow().load_failed);
}

#[test]
#[ignore = "fresh HADAL_TEST_DIR and isolated desktop"]
fn profile_switch_pending_receipts_2fa_and_revocation() {
    let root = isolated();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let profiles = [
            profiles::create("Synthetic A", false).unwrap(),
            profiles::create("Synthetic B", false).unwrap(),
            profiles::create("Synthetic bot", true).unwrap(),
        ];
        let mut old = None::<SyncSender<Value>>;
        for (index, p) in profiles.iter().enumerate() {
            let me = 501 + index as i64;
            let (rx, tx) = session(&a, p, me);
            assert!(a.book.borrow().pending() == 0 && get_text(a.editor).is_empty());
            if let Some(late) = old.take() {
                let _=late.try_send(json!({"@type":"updateMessageSendSucceeded","old_message_id":410,"message":{"chat_id":CHAT,"id":888}}));
                a.drain();
                assert!(a.model.borrow().row(888).is_none());
            }
            if index == 1 {
                a.state("authorizationStateWaitPassword");
                assert_eq!(a.login.get(), "password");
                assert!(!a.show_editor());
                a.state("authorizationStateReady");
                assert!(rx.try_iter().any(|v| v["@type"] == "getMe"));
            }
            a.resume.borrow_mut().loaded = true;
            a.model.borrow_mut().ready = true;
            a.update_input(&accounts::wide(&format!("Профиль {index}\n🦀")));
            a.ui.borrow_mut().reply = Some(55 + index as i64);
            for n in 0..3 {
                let name = format!("doc-{index}-{n}.txt");
                let path = root.join(&name);
                std::fs::write(&path, name.as_bytes()).unwrap();
                a.ui.borrow_mut().uploads.push(interaction::Upload {
                    recent_lock: None,
                    recent_digest: None,
                    temp: None,
                    path: path.to_str().unwrap().into(),
                    name,
                    photo: false,
                    can_photo: false,
                    kind: media_input::Kind::Document,
                    info: Default::default(),
                    spoiler: false,
                    strip_metadata: false,
                    conversion: None,
                    caption: None,
                });
            }
            {
                let mut b = a.book.borrow_mut();
                let seq = b.allocate(CHAT, None, "Строка 1\nСтрока 2").unwrap();
                b.reply(seq, 53);
                b.format(seq,json!({"text":"Строка 1\nСтрока 2","entities":[{"offset":0,"length":6,"type":{"@type":"textEntityTypeBold"}}]}));
                b.destination(seq, CHAT, 0, &Value::Null);
                b.update(&json!({"@type":"message","id":410,"chat_id":CHAT,"@extra":{"op":"send","seq":seq,"chat":CHAT},"sending_state":{"@type":"messageSendingStatePending"}}));
                b.allocate(CHAT, Some("independent-key"), "").unwrap();
            }
            if index == 1 {
                tx.send(json!({"@type":"updateAuthorizationState","authorization_state":{"@type":"authorizationStateLoggingOut"}})).unwrap();
                tx.send(json!({"@type":"closed","logged_out":true}))
                    .unwrap();
                for _ in 0..4 {
                    a.drain();
                }
                assert!(a.profile().is_none());
            } else {
                assert!(a.disconnect());
            }
            assert!(rx.try_iter().all(|c| c["@type"] != "sendMessage"));
            old = Some(tx);
            if let Some(t) = a.retiring.take() {
                t.join().unwrap();
            }
        }
        for (index, p) in profiles.iter().enumerate() {
            let me = 501 + index as i64;
            let saved = profiles::resume(p, me, None).unwrap();
            assert_eq!(saved["keys"]["independent-key"], "unknown");
            let row = &saved["recover"][0];
            assert_eq!(row["text"], "Строка 1\nСтрока 2");
            assert_eq!(row["reply"], 53);
            assert_eq!(row["format"]["entities"][0]["length"], 6);
            assert_eq!(row["format"]["_hadal_send_route"]["chat"], CHAT);
            assert_eq!(row["temp"], 410);
            let (rx, _tx) = session(&a, p, me);
            a.restore_session(p, me, false);
            wait_ready(&a, &rx);
            assert_eq!(a.resume.borrow().unknown_unseen, 2);
            assert!(a.save_notice().is_some());
            a.recall();
            assert_eq!(get_text(a.editor), format!("Профиль {index}\n🦀"));
            assert_eq!(a.ui.borrow().reply, Some(55 + index as i64));
            let names =
                a.ui.borrow()
                    .uploads
                    .iter()
                    .map(|u| u.name.clone())
                    .collect::<Vec<_>>();
            assert_eq!(
                names,
                (0..3)
                    .map(|n| format!("doc-{index}-{n}.txt"))
                    .collect::<Vec<_>>()
            );
            assert!(a
                .book
                .borrow_mut()
                .allocate(CHAT, Some("independent-key"), "")
                .is_err());
            assert_eq!(a.book.borrow().pending(), 0);
            assert!(rx.try_iter().all(|c| !matches!(
                c["@type"].as_str(),
                Some("sendMessage" | "sendMessageAlbum")
            )));
            assert!(a.disconnect());
            if let Some(t) = a.retiring.take() {
                t.join().unwrap();
            }
        }
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "isolated memory transport and private desktop"]
fn native_markdown_article_draft_queue_and_late_reply() {
    isolated();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let p = profiles::create("Synthetic editor", false).unwrap();
        let (rx, _tx) = session(&a, &p, 700);
        a.resume.borrow_mut().loaded = true;
        let mut reply = msg(87);
        let topic = json!({"@type":"messageTopicForum","forum_topic_id":17});
        reply["topic_id"] = topic.clone();
        let mut article = msg(88);
        article["content"] = json!({"@type":"messageRichMessage","message":{"@type":"richMessage",
            "is_full":false,"blocks":[{"@type":"pageBlockParagraph","text":{"@type":"richTextPlain","text":"Кратко"}}]}});
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.premium_users.insert(700);
            m.ingest(dialogs::message(&reply).unwrap(), false);
            m.ingest(dialogs::message(&article).unwrap(), false);
            let excerpt=m.row(88).unwrap().data.article.as_ref().unwrap().rich.as_ref().unwrap();
            assert_eq!(serde_json::from_slice::<Value>(excerpt).unwrap()["is_full"],false);
        }
        let text = format!(
            "# Публикация\n\n**Пример** 🦀\n\n{}",
            "длинный текст ".repeat(600)
        );
        a.ui.borrow_mut().reply = Some(87);
        a.ui.borrow_mut().format = crate::rich_message::format(&text, &Value::Null);
        a.update_input(&accounts::wide(&text));
        a.stash().unwrap();
        assert!(!a.resume.borrow().sync_draft_supported((CHAT, 0)));
        a.reset_interaction();
        a.update_input(&accounts::wide(""));
        a.recall();
        assert!(a.article_mode());
        assert_eq!(get_text(a.editor), text);
        assert!(a.check_markdown(&text).is_ok());
        a.submit();
        let sends: Vec<_> = rx
            .try_iter()
            .filter(|v| v["@type"] == "sendMessage")
            .collect();
        assert_eq!(sends.len(), 1);
        let q = &sends[0];
        assert_eq!(q["topic_id"], topic);
        assert_eq!(q["reply_to"]["message_id"], 87);
        assert_eq!(
            q["input_message_content"]["@type"],
            "inputMessageRichMessage"
        );
        assert_eq!(
            q["input_message_content"]["message"]["source"]["@type"],
            "richMessageSourceBlocks"
        );
        assert!(!q.to_string().contains("_hadal_"));
        assert!(!a.article_mode() && get_text(a.editor).is_empty());
        assert_eq!(a.book.borrow().pending(), 1);
        a.book
            .borrow_mut()
            .update(&json!({"@type":"error","code":400,"@extra":q["@extra"]}));
        let failed = a.book.borrow_mut().take_failures();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].text, text);
        assert_eq!(failed[0].reply, Some(87));
        assert!(crate::rich_message::active(&failed[0].format));
        assert_eq!(failed[0].format["_hadal_send_route"]["target"], topic);
        a.open_rich_message(88, false);
        a.open_rich_message(88, false);
        let gets: Vec<_> = rx
            .try_iter()
            .filter(|v| v["@type"] == "getFullRichMessage")
            .collect();
        assert_eq!(gets.len(), 2);
        let mut reply =
            crate::rich_message::parse(&text, a.text_limits(), false, &Value::Null).unwrap();
        reply["@extra"] = gets[0]["@extra"].clone();
        assert!(a.article_event(&reply));
        assert!(a.ui.borrow().rich_pending.is_some());
        a.model.borrow_mut().stream = true;
        reply["@extra"] = gets[1]["@extra"].clone();
        assert!(a.article_event(&reply));
        assert!(a.ui.borrow().rich_pending.is_none());
        assert!(rx.try_iter().all(|v| v["@type"] != "sendMessage"));
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}

fn mixed(id: i64) -> Value {
    let mut row = msg(id);
    if matches!(id % 19, 1..=3) {
        row["media_album_id"] = json!(1000 + id / 19);
        row["content"] = json!({"@type":"messagePhoto","photo":{"sizes":[{"width":540,"height":360,"photo":{"id":2000+id,"size":15000}}]},"caption":{"text":""}});
    } else if id % 5 == 0 {
        row["reply_to"] = json!({"@type":"messageReplyToMessage","message_id":id-1,"chat_id":CHAT,"quote":{"text":{"text":"Короткая цитата"}}});
    } else if id % 7 == 0 {
        row["edit_date"] = json!(1700010000 + id);
        row["content"]["text"]["text"] = json!("Изменённый текст с переносами 🪸 ".repeat(5));
    }
    row
}

fn percentile(samples: &mut [u128], p: usize) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() * p).div_ceil(100).saturating_sub(1)]
}

#[test]
#[ignore = "native history timing on a private desktop"]
fn paged_history_630_bidirectional() {
    isolated();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let p = profiles::create("History", false).unwrap();
        let a = create().unwrap();
        let (rx, tx) = session(&a, &p, 700);
        let gone = |id: i64| id % 37 == 0;
        // A deleted slot inside an album must remain an archive tile, never
        // a clickable live message. Other copies are freestanding rows.
        let deleted=(1..=630).filter(|n|gone(*n)).map(|id|{
            let mut item=json!({"kind":"delete","chat":CHAT,"id":id,"date":1700000000+id,"previous":"Архивная строка"});
            if matches!(id%19,1..=3){
                item["album"]=json!(1000+id/19);
                item["media"]=json!({"kind":"photo","width":540,"height":360});
            }
            item
        }).collect::<Vec<_>>();
        let mut archive = dev_archive::State::load_owned(
            json!({"scope":"all_ordinary","deleted":true,"rows":deleted}),
        );
        archive.policy.event(&chat());
        a.resume.borrow_mut().dev_archive = archive;
        let set_page = |first, last| {
            (first..=last)
                .rev()
                .filter(|n| !gone(*n))
                .map(mixed)
                .collect::<Vec<_>>()
        };
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            let i = m.active;
            let c = &mut m.chats[i];
            c.has_more = true;
            c.server_last_message = 630;
            c.paging = true;
            for v in set_page(586, 630) {
                m.ingest(dialogs::message(&v).unwrap(), false);
            }
            m.chats[i].paging = false;
        }
        let window = |width, height| {
            let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(width, dpi),
                bottom: scale(height, dpi),
            };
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
        };
        window(1024, 710);
        settle(&a);
        let mut warm: [Vec<u128>; 3] = Default::default();
        let mut cold = Vec::new();
        let mut first_frame = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut page_count = 0;
        let mut retested = false;
        let mut ghost = false;
        for forward in [false, true] {
            loop {
                let (low, high) = {
                    let m = a.model.borrow();
                    let c = m.selected().unwrap();
                    assert!(c.recent.len() <= 135 && !c.loading && c.retry.is_none());
                    seen.extend(c.recent.iter().map(|l| l.data.id));
                    (
                        c.recent.first().unwrap().data.id,
                        c.recent.last().unwrap().data.id,
                    )
                };
                if !forward && low == 1 || forward && high == 630 {
                    break;
                }
                assert!(page_count < 36, "cursor failed to advance");
                page_count += 1;
                // Aim at the actual page edge and measure complete paints, not
                // just binary search in the prefix-sum vector.
                a.scroll.set(if forward { 0 } else { 2_000_000 });
                offscreen(&a, |_, _, _| {});
                let edge = a.scroll.get();
                let builds = a.ui.borrow().history.test_plan_builds();
                for step in (0..=8).rev() {
                    a.scroll.set(if forward {
                        edge + step * 91
                    } else {
                        (edge - step * 91).max(0)
                    });
                    let now = Instant::now();
                    offscreen(&a, |_, _, _| {});
                    warm[((low - 1) / 210) as usize].push(now.elapsed().as_micros());
                    let ui = a.ui.borrow();
                    ghost |= !ui.archive_hits.is_empty();
                    for h in &ui.hits {
                        assert!(!gone(h.id));
                        let [x, y, w, hgt] = h.rect;
                        // The album's outer bubble also surrounds all of its
                        // individual tiles. Test the more specific tile hit.
                        if w > 1 && hgt > 1 && (h.media.is_some() || !matches!(h.id % 19, 1..=3)) {
                            assert_eq!(ui.hit(x + w / 2, y + hgt / 2).unwrap().id, h.id);
                        }
                    }
                }
                assert_eq!(a.ui.borrow().history.test_plan_builds(), builds);
                let before = a.nav_scroll_anchor();
                rx.try_iter().for_each(drop);
                a.load_history_edge(forward);
                let request = rx
                    .try_iter()
                    .find(|q| q["@type"] == "getChatHistory")
                    .expect("history cursor");
                assert_eq!(request["from_message_id"], if forward { high } else { low });
                let items = if forward {
                    set_page(high + 1, (high + 44).min(630))
                } else {
                    set_page((low - 45).max(1), low - 1)
                };
                tx.send(json!({"@type":"messages","@extra":request["@extra"],"messages":items}))
                    .unwrap();
                a.drain();
                let t = Instant::now();
                offscreen(&a, |_, _, _| {});
                first_frame.push(t.elapsed().as_micros());
                if a.ui.borrow().history.pending() {
                    settle(&a);
                }
                cold.push(t.elapsed().as_micros());
                if let Some((id, y)) = before {
                    if let Some(top) = a.ui.borrow().history.test_anchor_top(id) {
                        let origin = a.composer_bands(&a.model.borrow()).sender_top
                            - history_geometry::BOTTOM_SPACE;
                        assert_eq!(origin + a.scroll.get() - top, y, "lost anchor {id}");
                    }
                }
                if !retested && low < 320 {
                    retested = true;
                    let id = (low + 11..=low + 25)
                        .find(|n| !gone(*n) && !matches!(n % 19, 1..=3))
                        .unwrap();
                    a.model
                        .borrow()
                        .selected()
                        .unwrap()
                        .anchor
                        .set(Some((id, HEAD + 2)));
                    settle(&a);
                    let (id, old_y) = a.nav_scroll_anchor().unwrap();
                    let now = Instant::now();
                    window(884, 654);
                    let slices = settle(&a);
                    let width_us = now.elapsed().as_micros();
                    let verify = || {
                        let ui = a.ui.borrow();
                        let [x, y, w, h] = ui
                            .hits
                            .iter()
                            .find(|h| h.id == id)
                            .expect("anchor visible")
                            .rect;
                        assert_eq!(ui.hit(x + w / 2, y + h / 2).unwrap().id, id);
                        let base = a.composer_bands(&a.model.borrow()).sender_top
                            - history_geometry::BOTTOM_SPACE;
                        assert_eq!(
                            base + a.scroll.get() - ui.history.test_anchor_top(id).unwrap(),
                            old_y
                        );
                    };
                    verify();
                    let now = Instant::now();
                    a.nav_preserve_anchor();
                    let old = a.geo.get();
                    let rect = client(a.hwnd);
                    let dpi = if old.dpi == 120 { 96 } else { 120 };
                    let mut g = Geo::from_pixels(rect.right, rect.bottom, dpi);
                    g.side = visual_data::sidebar(g.w, a.preferences.get().sidebar_width);
                    a.geo.set(g);
                    a.fonts.replace(Fonts::new(dpi));
                    settle(&a);
                    verify();
                    eprintln!(
                        "resize width_us={width_us} slices={slices} dpi_us={}",
                        now.elapsed().as_micros()
                    );
                    a.nav_preserve_anchor();
                    a.geo.set(old);
                    a.fonts.replace(Fonts::new(old.dpi));
                    settle(&a);
                }
            }
        }
        assert!(retested && ghost && seen.len() > 600);
        assert!(seen.iter().copied().eq((1..=630).filter(|n| !gone(*n))));
        let p95 = warm.each_mut().map(|d| percentile(d, 95));
        eprintln!("pages={page_count} seen={} warm_us_p95 [oldest,mid,latest]={p95:?} cold_first_us_p95={} cold_all_slices_us_p95={}",seen.len(),percentile(&mut first_frame,95),percentile(&mut cold,95));
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}

#[test]
fn outbox_state_uses_only_the_matching_server_boundary() {
    let mut m = Model::login("Тест", false, 0);
    m.me = 123;
    m.ready = true;
    m.connected = true;
    m.handle(&chat());
    let mut sent = dialogs::message(&msg(71)).unwrap();
    sent.out = true;
    let status = |m: &Model, chat: i64, msg: &dialogs::Message| {
        history::delivery_status(m, &m.chats[m.ids[&chat]], msg)
            .unwrap()
            .1
    };
    sent.pending = true;
    assert_eq!(status(&m, CHAT, &sent), None);
    sent.pending = false;
    assert_eq!(status(&m, CHAT, &sent), Some(false));
    m.handle(
        &json!({"@type":"updateConnectionState","state":{"@type":"connectionStateConnecting"}}),
    );
    assert_eq!(status(&m, CHAT, &sent), Some(false));
    m.handle(
        &json!({"@type":"updateChatReadOutbox","chat_id":CHAT,"last_read_outbox_message_id":71}),
    );
    m.handle(
        &json!({"@type":"updateChatReadOutbox","chat_id":CHAT,"last_read_outbox_message_id":66}),
    );
    assert_eq!(status(&m, CHAT, &sent), Some(true));
    m.handle(&json!({"@type":"chat","id":-3,"type":{"@type":"chatTypeSupergroup","supergroup_id":7,"is_channel":true},"last_read_outbox_message_id":97}));
    sent.chat_id = -3;
    assert_eq!(status(&m, -3, &sent), None);
    m.handle(&json!({"@type":"updateSupergroup","supergroup":{"id":8,"is_forum":true}}));
    m.handle(&json!({"@type":"chat","id":-5,"type":{"@type":"chatTypeSupergroup","supergroup_id":8},"last_read_outbox_message_id":97}));
    m.handle(&json!({"@type":"forumTopics","@extra":topics::list(-5,None)["@extra"],"topics":[{"info":{"chat_id":-5,"forum_topic_id":2,"name":"A"},"order":"4"},{"info":{"chat_id":-5,"forum_topic_id":3,"name":"B"},"order":"6"}]}));
    sent.chat_id = -5;
    sent.topic = topics::target(2);
    for id in [3, 2] {
        m.handle(&json!({"@type":"updateForumTopic","chat_id":-5,"forum_topic_id":id,"last_read_outbox_message_id":71}));
        assert_eq!(status(&m, -5, &sent), Some(id == 2));
    }
}

#[test]
#[ignore = "a visible Win32 fixture on a private desktop only"]
fn visibility_exception_and_ack() {
    isolated();
    assert_eq!(std::env::var("HADAL_PRIVATE_DESKTOP").as_deref(), Ok("1"));
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let p = profiles::create("Read markers", false).unwrap();
        let a = create().unwrap();
        let (rx, _tx) = session(&a, &p, 700);
        a.resume.borrow_mut().loaded = true;
        a.resume.borrow_mut().ghost = true;
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.ingest(dialogs::message(&msg(87)).unwrap(), false);
        }
        ShowWindow(a.hwnd, SW_SHOWNA);
        a.active.set(true);
        a.input_visible();
        a.relayout();
        settle(&a);
        assert!(a.ui.borrow().hits.iter().any(|h| h.id == 87));
        let button = || accessibility::submit_for_test(&a).expect("MSAA submit");
        assert_eq!(button(), (crate::compose_view::Submit::Voice.label().to_owned(), false));
        a.update_input(&accounts::wide("   \n"));
        assert!(button().1);
        a.update_input(&accounts::wide("Строка 🪸"));
        assert_eq!(button(), ("Отправить сообщение".to_owned(), false));
        a.model.borrow_mut().connected = false;
        assert!(button().0.contains("сеть"));
        a.model.borrow_mut().connected = true;
        a.update_input(&[0]);
        a.viewed();
        assert!(rx.try_iter().all(|q| q["@type"] != "viewMessages"));
        a.resume.borrow_mut().overrides.insert(CHAT, false);
        a.viewed();
        let cmd = rx
            .try_iter()
            .find(|q| q["@type"] == "viewMessages")
            .expect("per-chat exception");
        let extra = &cmd["@extra"];
        assert_eq!(extra["id"], 87);
        assert_eq!(a.model.borrow().selected().unwrap().last_seen, 0);
        a.read_event(&json!({"@type":"error","code":503,"@extra":extra}));
        assert!(a.model.borrow().selected().unwrap().read_error);
        assert_eq!(a.model.borrow().selected().unwrap().last_seen, 0);
        {
            let mut m = a.model.borrow_mut();
            let i = m.active;
            m.chats[i].read_retry_at = Some(Instant::now());
        }
        a.resume.borrow_mut().overrides.insert(CHAT, true);
        a.resume.borrow_mut().ghost = false;
        a.viewed();
        assert!(rx.try_iter().all(|q| q["@type"] != "viewMessages"));
        a.resume.borrow_mut().overrides.clear();
        a.viewed();
        let cmd = rx
            .try_iter()
            .find(|q| q["@type"] == "viewMessages")
            .unwrap();
        a.read_event(&json!({"@type":"ok","@extra":{"op":"view","chat":CHAT,"id":87,"topic":9}}));
        assert_eq!(a.model.borrow().selected().unwrap().last_seen, 0);
        a.read_event(&json!({"@type":"ok","@extra":cmd["@extra"]}));
        assert_eq!(a.model.borrow().selected().unwrap().last_seen, 87);
        a.viewed();
        assert!(rx.try_iter().all(|q| q["@type"] != "viewMessages"));
        ShowWindow(a.hwnd, SW_HIDE);
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}

unsafe fn settle(a: &App) -> usize {
    for i in 1..=140 {
        offscreen(a, |_, _, _| {});
        if !a.ui.borrow().history.pending() {
            return i;
        }
    }
    panic!("layout did not settle");
}

// Make fixtures before spawning the measured process. Neither the fixture DOM
// nor the peak allocation of its encoder is counted as a startup cost.
#[test]
#[ignore = "fresh HADAL_TEST_DIR and private desktop, release measurements"]
fn profile_startup() {
    let root = isolated();
    assert_eq!(std::env::var("HADAL_PRIVATE_DESKTOP").as_deref(), Ok("1"));
    for rows in [0, 112] {
        let p = profiles::create(&format!("Startup {rows}"), false).unwrap();
        let image =
            crate::calls_data::b64_encode(include_bytes!("../../fixtures/archive-original.png"));
        let records=(0..rows).map(|id|json!({"kind":"delete","chat":7,"id":id+1,"date":1700000000+id,"previous":format!("Message {id}"),"media":{"kind":"photo","preview":image,"preview_rank":2,"width":384,"height":256}})).collect::<Vec<_>>();
        let aux = json!({"dev_archive":{"scope":"all_ordinary","deleted":true,"edited":false,"rows":records,"candidates":[]},"file_tools":{}});
        let bytes = serde_json::to_vec(&aux).unwrap().len();
        profiles::resume_aux(&p, 601, Some(&aux)).unwrap();
        drop(aux);
        profiles::resume_fence(&p, 601, Some(&json!({"pending":false}))).unwrap();
        profiles::resume(&p,601,Some(&json!({"aux_separated":true,"drafts":[{"chat":CHAT,"topic":0,"files":[],"text":"First local draft"}]}))).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "check::build3::measured_startup_child",
                "--nocapture",
            ])
            .env("HADAL_PROFILE_FIXTURE", p.name)
            .env("LOCALAPPDATA", &root)
            .output()
            .unwrap();
        eprintln!(
            "profile_bytes={bytes} {}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
    }
}

#[test]
fn measured_startup_child() {
    let Ok(name) = std::env::var("HADAL_PROFILE_FIXTURE") else {
        return;
    };
    assert!(matches!(name.as_str(), "Startup 0" | "Startup 112"));
    assert_eq!(std::env::var("HADAL_PRIVATE_DESKTOP").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var_os("HADAL_TEST_DIR").unwrap(),
        std::env::var_os("LOCALAPPDATA").unwrap()
    );
    HEADLESS_TEST.with(|v| v.set(true));
    let before = model::memory_test_snapshot();
    let t0 = Instant::now();
    startup_timing::begin(t0);
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let p = profiles::list()
            .unwrap()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap();
        let a = create().unwrap();
        startup_timing::created();
        ShowWindow(a.hwnd, SW_SHOWNA);
        startup_timing::shown();
        startup_timing::connect();
        let (rx, _tx) = session(&a, &p, 601);
        startup_timing::identified();
        a.restore_session(&p, 601, false);
        wait_ready(&a, &rx);
        a.recall();
        a.input_visible();
        a.relayout();
        assert_eq!(get_text(a.editor), "First local draft");
        assert_ne!(IsWindowVisible(a.editor), 0);
        RedrawWindow(
            a.hwnd,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
        let sample = startup_timing::snapshot();
        let after = model::memory_test_snapshot();
        eprintln!(
            "startup {} private_start={} private_after={} peak_commit={} {}",
            name, before.1, after.1, after.2, sample
        );
        assert!(sample["profile_connect_to_first_visible_chat_list_ms"].is_number());
        assert!(sample["profile_connect_to_first_visible_writable_editor_ms"].is_number());
        assert_eq!(sample["aux_fail_closed"], false);
        ShowWindow(a.hwnd, SW_HIDE);
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}
