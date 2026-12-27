use super::*;

fn reaction(value: &str, premium: bool) -> Value {
    let kind = if let Some(id) = social::custom_id(value) {
        json!({"@type":"reactionTypeCustomEmoji","custom_emoji_id":id.to_string()})
    } else {
        json!({"@type":"reactionTypeEmoji","emoji":value})
    };
    json!({"type":kind,"needs_premium":premium})
}

fn available() -> Value {
    let items = "👍 👎 ❤ 🔥 🥰 👏 😁 🤔 🤯 😱 🤬 😢 🎉 🤩 🤮 💩 🙏 👌 🕊 🤡 🥱 🥴 😍 🐳 ❤‍🔥 🌚 🌭 💯 🤣 ⚡ 🍌 🏆 💔 🤨 😐 🍓 🍾 💋 🖕 😈 😴 😭 🤓 👻 👨‍💻 👀 🎃 🙈 😇 😨 🤝 ✍ 🤗 🫡 🎅 🎄 ☃ 💅 🤪 🗿 🆒 💘 🙉 🦄 😘 💊 🙊 😎 👾 🤷‍♂️ 🤷 🤷‍♀️ 😡";
    let items = items.split_whitespace().map(|e| reaction(e, false)).collect::<Vec<_>>();
    json!({"@type":"availableReactions","top_reactions":&items[..6],"recent_reactions":&items[6..9],
        "popular_reactions":items,"allow_custom_emoji":false,"unavailability_reason":null})
}

#[test]
fn message_panel_stays_in_history_and_uses_same_hit_bounds_at_fractional_dpi() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for (w, h) in [(710, 465), (1100, 725), (1920, 1080)] {
            let g = Geo::from_pixels(scale(w, dpi), scale(h, dpi), dpi);
            for anchor in [(g.side, HEAD), (g.w - 1, g.h - 1), (g.w / 2, g.h / 2)] {
                for compact in [None, Some(0), Some(1), Some(16)] {
                    let p = Panel::message(g, Some(anchor), compact);
                    assert!(p.x >= g.side && p.x + p.w <= g.w);
                    assert!(p.y >= HEAD && p.y + p.h < g.h - BOTTOM);
                    assert!(p.view() >= 36);
                    let [x, y, w, h] = p.scroll_area();
                    assert!(p.covers(g, g.rect(x, y, w, h)));
                    assert!(!p.covers(g, g.rect(p.x, p.y, 3, 3)));
                    let grid = p.emoji_grid();
                    let band = Band { top: -layout::TITLE, count: grid.columns, grid };
                    let r = p.item_rect(band, grid.columns - 1, 0);
                    let row = SectionInfo { kind: Section::Recent, band };
                    let x = g.hit_unit(g.s(r[0] + r[2]) - 1);
                    assert_eq!(p.target(&[row], 0, x, r[1]).unwrap().1, grid.columns - 1);
                }
            }
        }
    }
}

unsafe fn scene(a: &App, saved: bool) {
    a.reset_model("Тест реакций", false, false);
    {
        let mut m = a.model.borrow_mut();
        m.ready = true;
        m.connected = true;
        m.me = if saved { 101 } else { 22 };
        m.status = "В сети".into();
        m.handle(&json!({"@type":"chat","id":101,"title":if saved {"Избранное"} else {"Марина Волкова"},
            "type":{"@type":"chatTypePrivate","user_id":101},
            "permissions":{"can_send_basic_messages":true,"can_send_other_messages":true},
            "positions":[{"list":folders::list(0),"order":"42"}]}));
        m.sort_live();
        let index = m.ids[&101];
        m.choose(index, String::new());
        let me = m.me;
        for (i, text) in [
            "Успеем пройти весь маршрут?",
            "Да, выходим в девять.",
            "На обратном пути заглянем в кофейню?",
            "Отличный план!",
            "Тогда до завтра ☀️",
        ]
        .iter()
        .enumerate()
        {
            let out = saved || i % 2 == 1;
            m.handle(&json!({"@type":"message","id":i+1,"chat_id":101,"date":1797931800+i*65,
                "sender_id":{"@type":"messageSenderUser","user_id":if out {me} else {101}},
                "is_outgoing":out,"can_be_saved":true,
                "content":{"@type":"messageText","text":{"text":text}}}));
        }
        m.chats[index].recent.iter_mut().find(|row| row.data.id == 4).unwrap().data.reactions =
            vec![("🔥".into(), 1, true)];
    }
    a.update_fonts();
    a.relayout();
    a.input_visible();
}

#[test]
fn native_reaction_picker_filters_server_list_and_never_touches_draft() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        scene(&a, false);
        let (session, rx, _tx) = network::memory_session();
        a.session.replace(Some(session));
        SetWindowTextW(a.editor, w!("Черновик"));
        let g = a.geo.get();
        let anchor = Some(((g.side + g.w) / 2, g.h - BOTTOM - 75));
        let before = a.stickers.borrow().picker_view_packet();
        let mut list = available();
        list["popular_reactions"].as_array_mut().unwrap().push(reaction("🐙", true));
        list["allow_custom_emoji"] = json!(true);
        a.open_message_reactions(101, 4, anchor, Some(list));
        assert!(a.reaction_picker_open());
        let p = a.stickers.borrow().panel(g);
        let edit = a.picker_input();
        let key = |k| a.reaction_picker_key(k, false, false, false, edit);
        assert!(a.accessible_picker().iter().any(|(_, name, _)| name.contains("Снять реакцию")));
        assert!(key(VK_DOWN));
        check::frame(&a, "reactions-message");
        assert!(key(VK_TAB));
        assert!(key(VK_END));
        assert!(a.bench_picker_offset() > 0);
        assert!(a.picker_wheel(p.x + 30, p.y + 128, 120));
        assert!(a.stickers.borrow().reaction.as_ref().unwrap().focus.is_none());
        SetWindowTextW(edit, w!("осьминог"));
        assert!(a.stickers.borrow().sections(p).0.is_empty());
        assert!(!a.stickers.borrow().reaction.as_ref().unwrap().custom);
        a.reaction_choose("custom:727");
        a.reaction_choose("🐙");
        a.reaction_choose(social::PAID_KEY);
        assert!(a.reaction_picker_open());
        assert!(rx.try_iter().all(|v| !matches!(
            v["@type"].as_str(),
            Some("addMessageReaction" | "searchStickers" | "getInstalledStickerSets")
        )));
        SetWindowTextW(edit, w!("❤️"));
        assert!(key(VK_RETURN));
        let sent = rx.try_iter().find(|v| v["@type"] == "addMessageReaction").unwrap();
        assert_eq!(sent["reaction_type"]["emoji"], "❤");
        assert_eq!(sent["update_recent_reactions"], true);
        assert_eq!(get_text(a.editor), "Черновик");
        assert_eq!(a.stickers.borrow().picker_view_packet(), before);
        assert!(!a.picker_open());
        a.open_message_reactions(
            101,
            4,
            anchor,
            Some(json!({
                "@type":"availableReactions","allow_custom_emoji":true,"unavailability_reason":{"@type":"blocked"}
            })),
        );
        assert!(a.reaction_picker_key(VK_RETURN, false, false, false, a.picker_input()));
        let removed = rx.try_iter().find(|v| v["@type"] == "removeMessageReaction").unwrap();
        assert_eq!(removed["reaction_type"]["emoji"], "🔥");
        assert!(removed["update_recent_reactions"].is_null());
        a.session.take();
        DestroyWindow(a.hwnd);
    }
}

#[test]
fn native_saved_tag_names_search_stale_response_and_account_guard() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        scene(&a, true);
        let (session, rx, _tx) = network::memory_session();
        a.session.replace(Some(session));
        a.picker_premium(&json!({"is_premium":true}));
        a.open_message_reactions(101, 4, None, None);
        let stale = rx.try_iter().find(|v| v["@type"] == "getMessageAvailableReactions").unwrap();
        a.picker_close();
        let mut list = available();
        list["allow_custom_emoji"] = json!(true);
        a.open_message_reactions(101, 4, None, Some(list));
        let requests = rx.try_iter().collect::<Vec<_>>();
        let tags = requests.iter().find(|v| v["@type"] == "getSavedMessagesTags").unwrap();
        assert!(requests.iter().any(|v| v["@type"] == "getInstalledStickerSets"));
        assert!(a.picker_event(&json!({"@type":"availableReactions","@extra":stale["@extra"]})));
        assert!(a.stickers.borrow().reaction.as_ref().unwrap().custom);
        assert!(a.picker_event(&json!({"@type":"savedMessagesTags","@extra":tags["@extra"],
            "tags":[{"tag":{"@type":"reactionTypeEmoji","emoji":"🔥"},"label":"Маршрут","count":3}]})));
        SetWindowTextW(a.picker_input(), w!("маршрут"));
        assert!(a
            .accessible_picker()
            .iter()
            .any(|(_, name, _)| name.contains("Снять метку") && name.contains("Маршрут")));
        check::frame(&a, "reactions-saved-search");
        a.model.borrow_mut().me = 99;
        a.reaction_choose("🔥");
        assert!(!a.picker_open());
        assert!(rx.try_iter().all(|v| !matches!(
            v["@type"].as_str(),
            Some("addMessageReaction" | "removeMessageReaction" | "sendMessage")
        )));
        a.session.take();
        DestroyWindow(a.hwnd);
    }
}
