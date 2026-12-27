//! Hidden native UI. All responses come from the in-process fixture queue.
//! The thumbnail paths are created from the built-in artwork and never
//! address a Telegram session, user image or network resource.
use super::*;
use std::path::Path;
use std::sync::mpsc::Receiver;

#[test]
fn panel_coverage_and_hit_targets_at_fractional_dpi() {
    let mut s = State::default();
    s.search_unicode("demo");
    for dpi in [96, 120, 144, 168, 192] {
        for text in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(text);
            for (w, h, extra) in [(710, 465, 0), (710, 465, 164), (1100, 725, 56), (1920, 1080, 0)] {
                let mut g = Geo::from_pixels(scale(w, dpi), scale(h, dpi), dpi);
                g.side = crate::visual_data::sidebar(w, 600);
                g.extra = extra;
                for expanded in [false, true] {
                    let p = Panel::new(g, expanded);
                    let [x, y, w, h] = p.scroll_area();
                    assert!(p.covers(g, g.rect(x, y, w, h)));
                    assert!(!p.covers(g, g.rect(p.x, p.y, p.w, p.h)));
                    for dx in [0, p.w - 2] {
                        for dy in [0, p.h - 2] {
                            assert!(!p.covers(g, g.rect(p.x + dx, p.y + dy, 2, 2)));
                        }
                    }
                    assert!(!p.covers(g, g.rect(p.x - 1, p.y + 42, 5, 12)));
                    assert!(!p.covers(g, g.rect(p.x + 36, p.y + p.h, 2, 4)));
                    assert!(p.x >= g.side && p.x + p.w <= g.w);
                    assert!(p.y >= 0 && p.y + p.h < g.h - BOTTOM - extra);
                    assert!(p.view() >= 32);
                    let field = p.input(g);
                    let [sx, sy, sw, sh] = p.search();
                    let outer = g.rect(sx, sy, sw, sh);
                    assert!(field.left > outer.left && field.right < outer.right);
                    assert!(field.top >= outer.top && field.bottom <= outer.bottom);
                    assert!(field.right <= g.s(p.clear()[0]));
                    let (rows, _) = s.sections(p);
                    let first = rows[0].band;
                    for col in 0..first.grid.columns {
                        let [x, y, w, _] = p.item_rect(first, col, 0);
                        for px in [g.s(x), g.s(x + w) - 1] {
                            let (kind, i) = p.hit_cell(&s, g.hit_unit(px), y).unwrap();
                            assert_eq!((kind, i), (Section::Category(0), col));
                        }
                    }
                    let strip = s.strip(p);
                    assert_eq!(strip.len(), 9);
                    for pair in strip.windows(2) {
                        let left = pair[0].0;
                        assert_eq!(left[0] + left[2], pair[1].0[0]);
                        assert!(left[2] >= 32);
                    }
                }
            }
        }
    }
    crate::visual_system::set_text_scale(100);
}

#[test]
fn expand_keeps_first_visible_emoji_and_clamps_to_last_page() {
    let mut s = State::default();
    s.search_unicode("demo");
    let g = Geo::from_pixels(1440, 900, 96);
    let small = Panel::new(g, false);
    let large = Panel::new(g, true);
    s.scroll = 36 * 8 + 9;
    let (a, _) = s.sections(small);
    let anchor = a[0].band.visible(s.scroll, small.view()).next().unwrap();
    s.reflow(small, large);
    let (b, total) = s.sections(large);
    assert_eq!(b[0].band.cell(anchor)[1] - s.scroll, -9);
    assert!(b[0].band.visible(s.scroll, large.view()).contains(&anchor));
    s.scroll = layout::scroll_limit(total, large.view());
    s.reflow(large, small);
    let (_, total) = s.sections(small);
    assert!((0..=layout::scroll_limit(total, small.view())).contains(&s.scroll));
    s.query = "no-match-719203".into();
    s.source = Source::Search;
    s.search_unicode("demo");
    assert_eq!(s.sections(small).1, 0);
    assert!(small.thumb(0, 0).is_none());
    s.source = Source::Archived;
    s.waiting = true;
    s.catalog_more = true;
    assert!(s.sections(small).0.is_empty());
    assert!(s.empty_action().is_none());
    s.waiting = false;
    s.message = "Недоступно".into();
    assert!(s.empty_action() == Some(paint::EmptyAction::Retry));
}

fn local_tile(dir: &Path, id: u32, text: &str, gif: bool) -> Value {
    use crate::emoji_art_data::MAX_SIDE;
    let mut src = [0u32; MAX_SIDE * MAX_SIDE];
    let side = crate::emoji_art::lookup(text).unwrap().decode(&mut src, MAX_SIDE).unwrap();
    let w = if gif { 144usize } else { 96 };
    let h = 96usize;
    let bytes = (w * h * 3) as u32;
    let mut data = vec![0u8; 54 + bytes as usize];
    data[..2].copy_from_slice(b"BM");
    data[2..6].copy_from_slice(&(bytes + 54).to_le_bytes());
    data[10..14].copy_from_slice(&54u32.to_le_bytes());
    data[14..18].copy_from_slice(&40u32.to_le_bytes());
    data[18..22].copy_from_slice(&(w as u32).to_le_bytes());
    data[22..26].copy_from_slice(&(h as u32).to_le_bytes());
    data[26..28].copy_from_slice(&1u16.to_le_bytes());
    data[28..30].copy_from_slice(&24u16.to_le_bytes());
    data[34..38].copy_from_slice(&bytes.to_le_bytes());
    let colors = [0x304866u32, 0x344f45, 0x4b4267, 0x5c4039, 0x594054, 0x2f4f59];
    let matte =
        crate::visual_system::resolve(if gif { colors[id as usize % colors.len()] } else { view::theme().base });
    let size = if gif { 68usize } else { 86 };
    let l = (w - size) / 2;
    let t = (h - size) / 2;
    for y in 0..h {
        for x in 0..w {
            let rgba = if (l..l + size).contains(&x) && (t..t + size).contains(&y) {
                src[(y - t) * side / size * MAX_SIDE + (x - l) * side / size]
            } else {
                0
            };
            let i = 54 + ((h - y - 1) * w + x) * 3;
            for k in 0..3 {
                let fg = (rgba >> (k * 8)) & 255;
                let bg = (matte >> (k * 8)) & 255;
                let shade = if gif { ((x + y) as u32 * 40 / (w + h) as u32).min(255 - bg) } else { 0 };
                data[i + k] = (fg + (bg + shade) * (255 - (rgba >> 24)) / 255).min(255) as u8;
            }
        }
    }
    let path = dir.join(format!("{id}.bmp"));
    std::fs::write(&path, &data).unwrap();
    json!({"@type":"file","id":id,"size":data.len(),"local":{"path":path.to_str().unwrap(),
        "is_downloading_completed":true,"downloaded_size":data.len()}})
}

unsafe fn respond(a: &App, queue: &Receiver<Value>, method: &str, mut value: Value) {
    let req = queue
        .try_iter()
        .inspect(|v| {
            assert!(!matches!(
                v["@type"].as_str(),
                Some("sendMessage" | "sendInlineQueryResultMessage" | "downloadFile")
            ));
        })
        .find(|v| v["@extra"]["op"].as_str().is_some_and(|op| op.starts_with("picker_")))
        .expect("expected synthetic picker request");
    assert_eq!(req["@type"], method);
    value["@extra"] = req["@extra"].clone();
    assert!(a.picker_event(&value));
}

unsafe fn click(a: &App, r: [i32; 4]) {
    assert!(a.picker_click(r[0] + r[2] / 2, r[1] + r[3] / 2));
}

unsafe fn thumbnails(a: &App) {
    offscreen(a, |_, _, _| {});
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let mut files = a.files.borrow_mut();
        let _ = files.pictures.drain();
        if files.pictures.bench_counts()[0] == 0 {
            break;
        }
        drop(files);
        assert!(Instant::now() < until, "local thumbnail worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn native_picker_tabs_scroll_and_empty_states() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        let temp = std::env::temp_dir().join(format!(
            "hadal-picker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&temp).unwrap();
        let mut prefs = a.preferences.get();
        prefs.motion = false;
        prefs.text_scale = 110;
        prefs.theme = 1;
        a.preferences.set(prefs);
        crate::visual_system::refresh(prefs.theme);
        a.reset_model("Рабочий профиль", false, false);
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.connected = true;
            m.me = 22;
            m.status = "В сети".into();
            for (id, name) in [(101, "Марина Волкова"), (102, "Саша"), (103, "Алексей Петров"), (104, "Ирина")]
            {
                m.handle(&json!({"@type":"chat","id":id,"title":name,
                    "type":{"@type":"chatTypePrivate","user_id":id},
                    "permissions":{"can_send_basic_messages":true,"can_send_other_messages":true},
                    "positions":[{"list":folders::list(0),"order":(200-id).to_string()}]}));
            }
            m.sort_live();
            let index = m.ids[&101];
            m.choose(index, String::new());
            for (i, text) in [
                "Завтра встречаемся у метро?",
                "Да, в половине десятого.",
                "Беру термос с чаем ☕",
                "Тогда за мной круассаны!",
                "Отлично, до завтра 😊",
            ]
            .iter()
            .enumerate()
            {
                let out = i % 2 == 1;
                m.handle(&json!({"@type":"message","id":i+1,"chat_id":101,"date":1797931800+i*65,
                    "sender_id":{"@type":"messageSenderUser","user_id":if out {22} else {101}},
                    "is_outgoing":out,"can_be_saved":true,
                    "content":{"@type":"messageText","text":{"text":text}}}));
            }
        }
        let (session, rx, _tx) = network::memory_session();
        a.session.replace(Some(session));
        a.update_fonts();
        a.relayout();
        a.input_visible();
        assert!(a.show_editor());
        let profile = a.picker_profile();
        a.stickers
            .borrow_mut()
            .restore_recents(profile, &json!(["😊", "❤️", "😂", "✨", "☕", "👍", "🔥", "😄", "🌿"]));
        a.picker_toggle();
        assert!(a.picker_open());
        respond(&a, &rx, "getInstalledStickerSets", json!({"@type":"stickerSets","sets":[]}));
        let g = a.geo.get();
        let p = Panel::new(g, false);
        let [x, y, _, _] = p.content_rect();
        let [l, t, w, h] = p.scroll_area();
        assert!(a.picker_covers(g.rect(l, t, w, h)));
        assert!(!a.picker_covers(g.rect(p.x, p.y, p.w, p.h)));
        assert!(a.picker_pointer(x + 18, y + 18));
        check::frame(&a, "build4-picker-emoji");
        offscreen(&a, |dc, _, _| {
            // A partial paint must be pixel-identical inside the visible
            // glyph and leave the backdrop outside the rounded panel intact.
            let center = (g.s(x + 18), g.s(y + 18));
            let expected = GetPixel(dc, center.0, center.1);
            let marker = rgb(0x71dca6);
            SetPixelV(dc, center.0, center.1, marker);
            let corner = (g.s(p.x), g.s(p.y));
            SetPixelV(dc, corner.0, corner.1, marker);
            a.render(dc, g.rect(x, y, 36, 36));
            assert_eq!(GetPixel(dc, center.0, center.1), expected);
            assert_eq!(GetPixel(dc, corner.0, corner.1), marker);
            if !crate::visual_system::high_contrast() {
                let saved = SaveDC(dc);
                let pen = Pen { dc, g, fonts: &a.fonts.borrow(), underlay: None };
                a.draw_picker(&pen);
                RestoreDC(dc, saved);
                assert_eq!(GetPixel(dc, corner.0, corner.1), marker);
            }
        });
        let initial = a.bench_picker_offset();
        assert!(a.picker_page_key(VK_NEXT));
        assert!(a.bench_picker_offset() > initial);
        assert!(a.picker_page_key(VK_PRIOR));
        assert_eq!(a.bench_picker_offset(), initial);
        assert!(!a.picker_page_key(VK_LEFT));
        for _ in 0..4 {
            assert!(a.picker_wheel(x + 1, y + 1, -1));
        }
        assert_eq!(a.bench_picker_offset(), 3);
        assert!(!a.picker_wheel(p.x - 1, p.y + 1, -120));
        let animals = a
            .stickers
            .borrow()
            .strip(p)
            .into_iter()
            .find(|(_, choice, _)| *choice == Strip::Jump(Section::Category(2)))
            .unwrap()
            .0;
        click(&a, animals);
        let offset = a.bench_picker_offset();
        assert_eq!(p.hit_cell(&a.stickers.borrow(), x + 1, y + 1), Some((Section::Category(2), 0)));
        click(&a, p.expand());
        let wide = Panel::new(g, true);
        let [xw, yw, _, _] = wide.content_rect();
        assert_eq!(wide.hit_cell(&a.stickers.borrow(), xw + 1, yw + 1), Some((Section::Category(2), 0)));
        click(&a, wide.expand());
        assert_eq!(a.bench_picker_offset(), offset);
        click(&a, p.tab(1));
        assert!(a.stickers.borrow().waiting);
        let art = ["🐻", "🐼", "🦊", "🐱", "🐶", "🐵", "🦁", "🐯", "🐰", "🐸", "🐙", "🐳", "🐧", "🐨", "🐷", "🐥"];
        let stickers = art
            .iter()
            .enumerate()
            .map(|(i, e)| {
                json!({
                    "sticker":local_tile(&temp,1001+i as u32,e,false),"emoji":e,
                    "set_id":"901","width":96,"height":96,"format":{"@type":"stickerFormatWebp"}
                })
            })
            .collect::<Vec<_>>();
        respond(&a, &rx, "getRecentStickers", json!({"@type":"stickers","stickers":stickers}));
        respond(
            &a,
            &rx,
            "getInstalledStickerSets",
            json!({"@type":"stickerSets",
            "sets":[{"id":"901","title":"Лесные друзья","covers":[stickers[0]],"is_installed":true}]}),
        );
        thumbnails(&a);
        check::frame(&a, "build4-picker-stickers");
        assert!(!a.stickers.borrow().ready_stickers.is_empty());
        click(&a, p.tab(2));
        respond(&a, &rx, "getSavedAnimations", json!({"@type":"animations","animations":[]}));
        assert!(a.stickers.borrow().empty_action() == Some(paint::EmptyAction::Search));
        prefs.theme = 2;
        prefs.text_scale = 130;
        a.preferences.set(prefs);
        crate::visual_system::refresh(prefs.theme);
        a.update_fonts();
        a.relayout();
        check::frame(&a, "build4-picker-empty");
        let gif_button =
            a.stickers.borrow().strip(p).into_iter().find(|(_, c, _)| *c == Strip::GifQuery("реакция")).unwrap().0;
        click(&a, gif_button);
        assert_eq!(get_text(a.picker_input()), "реакция");
        respond(&a, &rx, "searchPublicChat", json!({"@type":"chat","type":{"@type":"chatTypePrivate","user_id":87}}));
        respond(
            &a,
            &rx,
            "getInlineQueryResults",
            json!({"@type":"error","code":503,"message":"Не удалось загрузить GIF"}),
        );
        assert!(a.stickers.borrow().empty_action() == Some(paint::EmptyAction::Retry));
        check::frame(&a, "build4-picker-error");
        click(&a, p.empty_button().unwrap());
        assert!(a.stickers.borrow().waiting);
        let results = ["😂", "😎", "😍", "🤔", "🙃", "🤗", "😮", "😅", "🥳", "🤩", "🤓", "😴"]
            .iter()
            .enumerate()
            .map(|(i, e)| {
                json!({"@type":"inlineQueryResultAnimation","id":format!("gif-{i}"),
                "animation":{"animation":{"id":3101+i},"thumbnail":{"file":local_tile(&temp,2001+i as u32,e,true)},
                    "duration":2+i,"width":144,"height":96}})
            })
            .collect::<Vec<_>>();
        respond(
            &a,
            &rx,
            "getInlineQueryResults",
            json!({"@type":"inlineQueryResults",
            "inline_query_id":"514","results":results,"next_offset":""}),
        );
        assert_eq!(a.stickers.borrow().gifs.len(), results.len());
        // A click before WIC has returned a bitmap is strictly a local
        // preview request. A later paint authorizes the displayed item only.
        assert!(a.stickers.borrow().ready_gifs.is_empty());
        assert!(a.picker_click(x + 20, y + 20));
        assert!(a.stickers.borrow().requested_gif.is_some());
        assert!(rx.try_iter().all(|v| !matches!(
            v["@type"].as_str(),
            Some("sendMessage" | "sendInlineQueryResultMessage" | "downloadFile")
        )));
        thumbnails(&a);
        check::frame(&a, "build4-picker-gifs");
        assert!(!a.stickers.borrow().ready_gifs.is_empty());
        click(&a, p.tab(0));
        offscreen(&a, |_, _, _| {});
        assert_eq!(a.bench_picker_offset(), offset);
        assert!(rx.try_iter().all(|v| !matches!(
            v["@type"].as_str(),
            Some("sendMessage" | "sendInlineQueryResultMessage" | "downloadFile")
        )));
        a.picker_close();
        assert!(!a.picker_covers(g.rect(l, t, w, h)));
        assert!(a.picker_input().is_null());
        a.files.borrow_mut().pictures.clear();
        a.session.borrow_mut().take();
        DestroyWindow(a.hwnd);
        for id in (1001..=1016).chain(2001..=2012) {
            std::fs::remove_file(temp.join(format!("{id}.bmp"))).unwrap();
        }
        std::fs::remove_dir(temp).unwrap();
        crate::visual_system::set_text_scale(100);
        crate::visual_system::refresh(1);
    }
}
