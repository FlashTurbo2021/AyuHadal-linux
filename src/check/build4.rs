//! Synthetic channel and discussion. No messages leave the in-memory pipe.
use super::*;

const CHANNEL: i64 = -1_000_000_000_407;
const GROUP: i64 = -1_000_000_000_511;
const ROOT: i64 = 4_543_212_123_456;

fn channel(id: i64) -> Value {
    json!({"@type":"chat","id":id,"title":if id==CHANNEL{"Вдоль берега"}else{"Клуб путешественников"},"type":{"@type":"chatTypeSupergroup","supergroup_id":-id-1_000_000_000_000i64,"is_channel":id==CHANNEL},
        "positions":[{"list":folders::list(0),"order":"900"}],
        "permissions":{"can_send_basic_messages":id==GROUP}})
}

fn next(rx: &Receiver<Value>, ty: &str) -> Value {
    for q in rx.try_iter() {
        assert_ne!(q["@type"], "sendMessage");
        assert_ne!(
            q["@type"], "openChat",
            "a hidden channel keeps its thread closed"
        );
        assert_ne!(
            q["@type"], "getChatHistory",
            "a discussion must not load the group feed"
        );
        if q["@type"] == ty {
            return q;
        }
    }
    panic!("missing request: {ty}");
}

unsafe fn reply(a: &App, req: &Value, mut body: Value) {
    body["@extra"] = req["@extra"].clone();
    assert!(a.group_event(&body));
}

#[test]
#[ignore = "private desktop with in-memory Telegram transport"]
fn native_discussion_uses_the_clicked_post_and_rejects_late_replies() {
    isolated();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let p = profiles::create("Synthetic posts", false).unwrap();
        let (rx, tx) = session(&a, &p, 700);
        a.resume.borrow_mut().loaded = true;
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.handle(&channel(CHANNEL));
            m.active = m.ids[&CHANNEL];
            for id in [107, 108] {
                let mut post = msg(id);
                post["chat_id"] = json!(CHANNEL);
                post["is_channel_post"] = json!(true);
                post["content"]["text"]["text"] = json!("К озеру на вечерней электричке");
                post["sender_id"] = json!({"@type":"messageSenderChat","chat_id":CHANNEL});
                post["interaction_info"] = json!({"reply_info":{"reply_count":0}});
                m.handle(&post);
                assert!(m.row(id).unwrap().data.has_comments());
            }
            m.handle(&json!({"@type":"updateMessageInteractionInfo","chat_id":CHANNEL,"message_id":108,
                "interaction_info":{"view_count":32,"reply_info":{"reply_count":5,"last_read_inbox_message_id":39,"last_message_id":46,
                    "recent_replier_ids":[{"@type":"messageSenderChat","chat_id":-9},{"@type":"messageSenderChat","chat_id":-9},{"@type":"messageSenderUser","user_id":9}]}}}));
            let info = m.row(108).unwrap().data.comments.as_ref().unwrap();
            assert_eq!(info.recent, vec![-9, 9]);
            assert_eq!(info.count, 5);
            assert!(info.unread);
        }
        let rights = json!({"@type":"messageProperties","can_get_message_thread":true});
        let thread = json!({"@type":"messageThreadInfo","chat_id":GROUP,"message_thread_id":ROOT,
            "unread_message_count":3,"reply_info":{"last_read_inbox_message_id":ROOT+2,"last_message_id":ROOT+5}});
        a.discussion(107);
        a.discussion(107);
        let old = next(&rx, "getMessageProperties");
        assert_eq!(old["message_id"], 107);
        assert!(rx.try_iter().all(|v| v["@type"] != "getMessageProperties"));
        a.discussion(108);
        let selected = next(&rx, "getMessageProperties");
        reply(&a, &old, rights.clone());
        assert!(a.discussion_pending(CHANNEL, 108));
        assert!(rx.try_iter().all(|v| v["@type"] != "getMessageThread"));
        reply(&a, &selected, rights.clone());
        let stale = next(&rx, "getMessageThread");
        assert_eq!(stale["message_id"], 108);
        {
            let mut m = a.model.borrow_mut();
            m.active = m.ids[&CHAT];
        }
        reply(&a, &stale, thread.clone());
        assert_eq!(a.model.borrow().current_id(), Some(CHAT));
        assert!(rx.try_iter().all(|v| v["@type"] != "getChat"));
        {
            let mut m = a.model.borrow_mut();
            m.active = m.ids[&CHANNEL];
        }
        a.resume.borrow_mut().overrides.insert(CHANNEL, true);
        a.resume.borrow_mut().overrides.insert(GROUP, false);
        a.discussion(108);
        reply(&a, &next(&rx, "getMessageProperties"), rights);
        let query = next(&rx, "getMessageThread");
        reply(&a, &query, thread);
        let get = next(&rx, "getChat");
        assert_eq!(get["chat_id"], GROUP);
        reply(&a, &get, channel(GROUP));
        let key = a.current_topic();
        {
            let m = a.model.borrow();
            assert_eq!(m.current_id(), Some(GROUP));
            assert!(a.reading_hidden(&m, GROUP));
            let scope = m.group_state.scopes.get(&key).unwrap();
            assert_eq!(
                (
                    scope.chat,
                    scope.id,
                    scope.origin_chat,
                    scope.origin_message
                ),
                (GROUP, ROOT, CHANNEL, 108)
            );
            assert_eq!(scope.target()["message_thread_id"], ROOT);
        }
        let history = next(&rx, "getMessageThreadHistory");
        assert_eq!(history["chat_id"], CHANNEL);
        assert_eq!(history["message_id"], 108);
        assert_eq!(history["from_message_id"], ROOT + 2);
        assert_eq!(history["offset"], -20);
        let mut comments = Vec::new();
        for (i, (who, text)) in [
            ("Анна Морозова", "Успеем вернуться до темноты?"),
            (
                "Лев Соколов",
                "Вчера шли от станции минут сорок. Обратно дольше, тропа идёт в гору.",
            ),
            ("Соня Лисина", "Могу поделиться треком."),
            ("Анна Морозова", "Соня, было бы здорово!"),
            (
                "Ян Лесной",
                "На берегу в это время очень тихо. Возьмите термос и что-нибудь тёплое.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let user = [71, 72, 73, 71, 74][i];
            let mut line = msg(100 + i as i64);
            line["sender_id"]["user_id"] = json!(user);
            line["chat_id"] = json!(GROUP);
            line["id"] = json!(ROOT + 1 + i as i64);
            line["topic_id"] = json!({"@type":"messageTopicThread","message_thread_id":ROOT});
            line["content"]["text"]["text"] = json!(text);
            line["date"] = json!(1_798_104_660 + i * 86);
            if i == 3 {
                line["reply_to"] =
                    json!({"@type":"messageReplyToMessage","chat_id":GROUP,"message_id":ROOT+3});
            }
            comments.push(line);
            a.model
                .borrow_mut()
                .handle(&json!({"@type":"updateUser","user":{"id":user,"first_name":who}}));
        }
        comments.reverse();
        tx.send(json!({"@type":"updateConnectionState","state":{"@type":"connectionStateReady"}}))
            .unwrap();
        tx.send(json!({"@type":"messages","@extra":history["@extra"],"messages":comments}))
            .unwrap();
        a.drain();
        a.drain();
        {
            let m = a.model.borrow();
            let c = m.selected().unwrap();
            assert_eq!(c.recent.len(), 5);
            assert_eq!(c.divider, Some(ROOT + 2));
            assert_eq!(
                crate::navigation::unread_boundary(&m),
                Some((ROOT + 2, 3))
            );
            assert!(!c.newer);
        }
        assert!(a
            .pinned_accessible(&a.model.borrow())
            .iter()
            .any(|(_, label, _, _)| label.contains("Вдоль берега")));
        let mut outbound = json!({"chat_id":GROUP,"@extra":{}});
        a.bind_topic(&mut outbound);
        assert_eq!(outbound["topic_id"]["message_thread_id"], ROOT);
        a.input_visible();
        a.model.borrow_mut().sort_live();
        a.relayout();
        settle(&a);
        for request in rx.try_iter() {
            assert_ne!(request["@type"], "getChatHistory");
            assert_ne!(request["@type"], "viewMessages");
            assert_ne!(request["@type"], "sendMessage");
            if request["@type"] == "getMessageThreadHistory" {
                assert_eq!(request["message_id"], 108);
                tx.send(json!({"@type":"messages","@extra":request["@extra"],"messages":[]}))
                    .unwrap();
            }
        }
        a.drain();
        settle(&a);
        frame(&a, "conversation-comments");
        let draft = "Комментарий\nк этой публикации";
        a.update_input(&accounts::wide(draft));
        let g = a.geo.get();
        assert!(a.pinned_click(g.side + 40, HEAD + 16));
        assert_eq!(a.model.borrow().current_id(), Some(CHANNEL));
        assert_eq!(a.current_topic(), 0);
        assert!(rx
            .try_iter()
            .all(|v| v["@type"] != "sendMessage" && v["@type"] != "viewMessages"));

        // A regular group selection must not restore a comment into the
        // main composer. A subsequent tab activation must skip group history.
        let group = a.model.borrow().ids[&GROUP];
        let channel = a.model.borrow().ids[&CHANNEL];
        a.resume.borrow_mut().overrides.insert(GROUP, true);
        a.select(group);
        assert_eq!(a.current_topic(), 0);
        assert!(get_text(a.editor).is_empty());
        assert!(!rx.try_iter().any(|q| q["@type"] == "getMessageThreadHistory"));
        let general = "Черновик для всей группы";
        a.update_input(&accounts::wide(general));
        a.select(channel);
        a.resume.borrow_mut().overrides.insert(GROUP, false);
        let _ = rx.try_iter().count();
        a.chat_tab_open(GROUP, key);
        assert_eq!(a.model.borrow().current_id(), Some(GROUP));
        assert_eq!(a.current_topic(), key);
        assert_eq!(get_text(a.editor), draft);
        assert!(a.reading_hidden(&a.model.borrow(), GROUP));
        for q in rx.try_iter() {
            assert!(!matches!(
                q["@type"].as_str(),
                Some("openChat" | "getChatHistory" | "viewMessages" | "sendMessage")
            ));
            if q["@type"] == "getMessageThreadHistory" {
                assert_eq!(q["chat_id"], CHANNEL);
                assert_eq!(q["message_id"], 108);
            }
        }
        a.select(group);
        assert_eq!(a.current_topic(), 0);
        assert_eq!(get_text(a.editor), general);
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "private desktop with in-memory Telegram transport"]
fn native_discussion_guest_keeps_membership_and_archive_separate() {
    isolated();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let p = profiles::create("Synthetic discussion guest", false).unwrap();
        let (rx, tx) = session(&a, &p, 700);
        a.resume.borrow_mut().loaded = true;
        a.model.borrow_mut().ready = true;
        a.resume.borrow_mut().overrides.insert(CHANNEL, true);
        a.resume.borrow_mut().overrides.insert(GROUP, false);
        let mut group = json!({"@type":"supergroup","id":511,"is_channel":false,"has_linked_chat":true,"join_to_send_messages":false,
          "status":{"@type":"chatMemberStatusLeft"}});
        let update = |g: &Value| json!({"@type":"updateSupergroup","supergroup":g});
        for chat in [channel(CHANNEL), channel(GROUP)] {
            tx.send(json!({"@type":"updateNewChat","chat":chat}))
                .unwrap();
        }
        tx.send(update(&group)).unwrap();
        for _ in 0..3 {
            a.drain();
        }
        {
            let mut m = a.model.borrow_mut();
            m.active = m.ids[&CHANNEL];
            let mut post = msg(201);
            post["chat_id"] = json!(CHANNEL);
            post["is_channel_post"] = json!(true);
            post["sender_id"] = json!({"@type":"messageSenderChat","chat_id":CHANNEL});
            post["interaction_info"] = json!({"reply_info":{"reply_count":2}});
            m.handle(&post);
            assert!(!m.chat_rights(m.ids[&GROUP]).text);
        }
        assert!(a.resume.borrow().dev_archive.policy.access_revoked(GROUP));
        let _ = rx.try_iter().count();
        let open = || {
            a.discussion(201);
            reply(
                &a,
                &next(&rx, "getMessageProperties"),
                json!({"@type":"messageProperties","can_get_message_thread":true}),
            );
            reply(
                &a,
                &next(&rx, "getMessageThread"),
                json!({"@type":"messageThreadInfo","chat_id":GROUP,"message_thread_id":ROOT}),
            );
            let info = next(&rx, "getSupergroup");
            assert_eq!(info["supergroup_id"], 511);
            info
        };
        let request = open();
        reply(&a, &request, group.clone());
        let history = next(&rx, "getMessageThreadHistory");
        assert_eq!(history["chat_id"], CHANNEL);
        assert_eq!(history["message_id"], 201);
        assert!(!a.model.borrow().can_write());
        let comment = |id: i64, thread: i64| {
            let mut line = msg(id);
            line["chat_id"] = json!(GROUP);
            line["topic_id"] = json!({"@type":"messageTopicThread","message_thread_id":thread});
            line
        };
        let items = json!([comment(ROOT + 2, ROOT + 99), comment(ROOT + 1, ROOT)]);
        tx.send(json!({"@type":"messages","@extra":history["@extra"],"messages":items}))
            .unwrap();
        a.drain();
        {
            let m = a.model.borrow();
            assert!(m.discussion_guest(GROUP).is_some());
            assert!(m.can_write());
            assert!(m.may_send(m.active) && !m.chat_rights(m.active).text);
            assert!(!m.can_attach(true));
            assert_eq!(m.selected().unwrap().recent.len(), 1);
            assert!(m.row(ROOT + 1).is_some());
            assert!(!a.resume.borrow().dev_archive.policy.allowed(GROUP));
            assert!(a
                .pinned_accessible(&m)
                .iter()
                .any(|(id, _, _, _)| id.starts_with("pin:origin:")));
        }
        group["join_to_send_messages"] = json!(true);
        tx.send(update(&group)).unwrap();
        tx.send(json!({"@type":"updateNewMessage","message":comment(ROOT+3,ROOT)}))
            .unwrap();
        tx.send(json!({"@type":"updateNewMessage","message":comment(ROOT+4,ROOT+99)}))
            .unwrap();
        for _ in 0..3 {
            a.drain();
        }
        assert_eq!(a.model.borrow().selected().unwrap().recent.len(), 2);
        assert!(!a.model.borrow().can_write());
        assert!(a.model.borrow().reason().contains("вступить"));
        group["join_to_send_messages"] = json!(false);
        tx.send(update(&group)).unwrap();
        a.drain();
        assert!(a.model.borrow().can_write());
        for v in rx.try_iter() {
            assert!(!matches!(
                v["@type"].as_str(),
                Some("sendMessage" | "openChat" | "getChatHistory" | "viewMessages" | "joinChat")
            ));
        }
        a.switch_topic(0);
        {
            let m = a.model.borrow();
            assert_eq!(m.current_id(), Some(CHANNEL));
            assert!(m.group_state.guest.is_none());
            assert!(m.chats[m.ids[&GROUP]].recent.is_empty());
        }
        // A fresh history grant is never restored from the navigation trail.
        let _ = rx.try_iter().count();
        if a.model.borrow().row(201).is_none() {
            let mut post = msg(201);
            post["chat_id"] = json!(CHANNEL);
            post["is_channel_post"] = json!(true);
            post["interaction_info"] = json!({"reply_info":{"reply_count":2}});
            a.model.borrow_mut().handle(&post);
        }
        let stale = open();
        let mut banned = group.clone();
        banned["status"] = json!({"@type":"chatMemberStatusBanned"});
        tx.send(update(&banned)).unwrap();
        a.drain();
        let mut late = group.clone();
        late["@extra"] = stale["@extra"].clone();
        tx.send(late).unwrap();
        a.drain();
        assert_eq!(a.model.borrow().current_id(), Some(CHANNEL));
        assert!(a.model.borrow().group_state.guest.is_none());
        assert!(!rx
            .try_iter()
            .any(|q| q["@type"] == "getMessageThreadHistory"));
        tx.send(update(&group)).unwrap();
        a.drain();
        let request = open();
        reply(&a, &request, group.clone());
        let history = next(&rx, "getMessageThreadHistory");
        group["status"] = json!({"@type":"chatMemberStatusBanned"});
        tx.send(update(&group)).unwrap();
        tx.send(json!({"@type":"messages","@extra":history["@extra"],"messages":items}))
            .unwrap();
        a.drain();
        assert!(a.model.borrow().group_state.guest.is_none());
        assert!(!a.model.borrow().can_write());
        assert!(a.model.borrow().selected().unwrap().recent.is_empty());
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "isolated file, native modal worker and memory session"]
fn native_article_selected_media_survives_draft_and_detects_replacement() {
    let dst = isolated().join("Фото.png");
    let bytes = include_bytes!("../../fixtures/archive-original.png");
    std::fs::write(&dst, bytes).unwrap();
    let path = dst.to_str().unwrap();
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        let p = profiles::create("Synthetic files", false).unwrap();
        let (rx, _tx) = session(&a, &p, 700);
        a.resume.borrow_mut().loaded = true;
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.premium_users.insert(700);
        }
        let syntax = "{\\rtf1 Пример}\n\n**Код** 🧭";
        a.update_input(&accounts::wide(syntax));
        assert_eq!(get_text(a.editor), syntax);
        let media = crate::article_media::Session::new(&a, &Value::Null);
        let source = media
            .import(&a, a.hwnd, vec![path.to_owned()])
            .unwrap()
            .unwrap();
        assert!(!source.contains(path) && source.starts_with("![Фото](hadal-media:"));
        let text = format!("# Тихий океан\n\n{source}\n\nСнимок бухты");
        let fmt = media.format(&text);
        assert!(crate::article_media_data::attached(&fmt));
        assert!(!crate::article_media_data::attached(
            &media.format("Убрано")
        ));
        {
            let (items, photos) = media.preview(&a, a.hwnd, &fmt).unwrap();
            assert!(photos.contains_key(path) && items.len() == 1);
        }
        a.ui.borrow_mut().format = fmt.clone();
        a.update_input(&accounts::wide(&text));
        a.stash().unwrap();
        assert!(!a.resume.borrow().sync_draft_supported((CHAT, 0)));
        a.reset_interaction();
        a.update_input(&accounts::wide(""));
        a.recall();
        assert!(a.article_mode() && get_text(a.editor) == text);
        assert!(crate::article_media_data::attached(
            a.ui.borrow().composition_format()
        ));
        drop(media);
        let mut edited = bytes.to_vec();
        edited[90] ^= 1;
        std::fs::write(&dst, &edited).unwrap();
        assert!(a.prepare_article_files(&text).is_err());
        assert!(a.ui.borrow().article_locks.is_empty());
        assert!(rx.try_iter().all(|v| v["@type"] != "sendMessage"));
        std::fs::write(&dst, bytes).unwrap();
        a.prepare_article_files(&text).unwrap();
        assert_eq!(a.article_locks(&fmt).unwrap().len(), 1);
        a.model.borrow_mut().me = 701;
        assert!(a.article_locks(&fmt).is_err());
        a.model.borrow_mut().me = 700;
        a.submit();
        let send = rx.try_iter().find(|q| q["@type"] == "sendMessage").unwrap();
        let source = &send["input_message_content"]["message"]["source"];
        assert_eq!(source["blocks"][1]["photo"]["photo"]["path"], path);
        assert!(
            !send.to_string().contains("_hadal_") && !send.to_string().contains("hadal-media:")
        );
        assert_eq!(a.book.borrow().pending(), 1);
        assert!(a.ui.borrow().article_locks.is_empty());
        assert!(std::fs::OpenOptions::new().write(true).open(&dst).is_err());
        a.book
            .borrow_mut()
            .update(&json!({"@type":"error","code":400,"@extra":send["@extra"]}));
        let failed = a.book.borrow_mut().take_failures();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].text, text);
        assert!(crate::article_media_data::attached(&failed[0].format));
        assert!(std::fs::OpenOptions::new().write(true).open(&dst).is_ok());
        assert!(a.disconnect());
        DestroyWindow(a.hwnd);
    }
}
