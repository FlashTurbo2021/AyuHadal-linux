use super::*;

#[test]
fn settings_navigation_and_scroll_are_reversible() {
    let g = Geo::from_pixels(1100, 700, 96);
    let tabs = layout::header(g, false)
        .filter(|(id, _)| SECTION_ORDER.contains(id))
        .collect::<Vec<_>>();
    assert_eq!(tabs.len(), SECTION_ORDER.len());
    for (i, (id, r)) in tabs.iter().enumerate() {
        assert_eq!(*id, SECTION_ORDER[i]);
        assert_eq!(
            adjacent_section(*id, 1),
            SECTION_ORDER[(i + 1) % SECTION_ORDER.len()]
        );
        assert_eq!(adjacent_section(adjacent_section(*id, 1), -1), *id);
        assert!(r[1] + r[3] <= g.h);
    }
    for height in [340, 344, 380, 404, 465, 512] {
        let g = Geo::from_pixels(880, height, 96);
        let mut bottom = START;
        let mut count = 0;
        for (id, [_, y, _, h]) in layout::header(g, false) {
            if SECTION_ORDER.contains(&id) {
                assert!(h >= 28 && y >= bottom && y + h <= height);
                bottom = y + h;
                count += 1;
            }
        }
        assert_eq!(count, SECTION_ORDER.len());
    }
    let narrow = Geo::from_pixels(710, 465, 96);
    assert_eq!(area(narrow).0, 0);
    assert!(layout::header(narrow, false).any(|(id, _)| id == layout::PICK_SECTION));
    for g in [narrow, Geo::from_pixels(880, 404, 96), g] {
        let (_, search) = layout::header(g, true).find(|(id, _)| *id == 777).unwrap();
        assert!(search[0] + search[2] <= g.w - 152);
    }
    let max = 1300;
    let (top, h) = settings_thumb(g, max, 0);
    assert_eq!(top, START);
    assert_eq!(settings_drag_offset(g, max, top + h / 2, h / 2), 0);
    let (bottom, h) = settings_thumb(g, max, max);
    assert_eq!(bottom + h, g.h - 10);
    assert_eq!(settings_drag_offset(g, max, bottom + 1, 1), max);
}

pub(super) unsafe fn synthetic_settings() -> Box<App> {
    let a = create().unwrap();
    assert_eq!(IsWindowVisible(a.hwnd), 0);
    a.model.replace(Model::login("Тестовый профиль", false, 1));
    {
        let mut m = a.model.borrow_mut();
        m.ready = true;
        m.me = 11;
        m.handle(&serde_json::json!({"@type":"updateNewChat","chat":{"id":100,"type":{"@type":"chatTypePrivate","user_id":100},"title":"Закрытый тестовый диалог","positions":[{"list":{"@type":"chatListMain"},"order":"95"}]}}));
        m.sort_live();
        m.active = m.ids[&100];
        assert_eq!(m.current_id(), Some(100));
    }
    a.panel
        .autostart
        .replace(Some(Ok(crate::autostart::Mode::Off)));
    a
}

#[test]
fn depth_wallpaper_native_preview_and_chat() {
    // The native window starts with Model::new()'s bundled demo conversation.
    // Do not open an account or persist the temporary choice.
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert!(a.model.borrow().demo && a.model.borrow().selected().is_some());
        let old = a.preferences.get();
        let s = Settings {
            theme: 1,
            wallpaper: wall::DEPTH,
            wallpaper_animated: false,
            motion: true,
            ..old
        };
        a.preferences.set(s);
        crate::visual_system::refresh(s.theme);
        a.update_fonts();
        a.bench_motion.set(true);
        a.set_wall(s.wallpaper);
        assert!(a.clock.borrow().last.is_none());
        a.bench_motion.set(false);
        let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
        let resize = |w: i32, h: i32| {
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(w, dpi),
                bottom: scale(h, dpi),
            };
            AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
            SetWindowPos(
                a.hwnd,
                null_mut(),
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
            );
            a.relayout();
        };
        resize(1240, 785);
        crate::check::frame(&a, "depth-chat");
        a.panel.tab.set(LOOK);
        let draw = |name| {
            a.panel.offset.set(0);
            let rows = a.accessible_settings();
            let selected = rows.iter().find(|r| r.0 == appearance::GALLERY).unwrap();
            assert!(selected.1.contains("Глубина"));
            let [x, y, w, h] = selected.2;
            assert_eq!(a.settings_hit(x + w / 2, y + h / 2), appearance::GALLERY);
            let page = a.settings_layout(true);
            assert!(page
                .rows()
                .any(|(r, _)| r.id == 303 && r.checked == Some(true)));
            assert!(page
                .rows()
                .any(|(r, _)| r.id == appearance::MOVEMENT && r.checked == Some(false)));
            drop(page);
            crate::check::frame(&a, name);
        };
        draw("depth-settings");
        a.preferences.set(Settings {
            text_scale: 130,
            ..s
        });
        a.update_fonts();
        resize(710, 465);
        draw("depth-settings-compact");
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert_ne!(DestroyWindow(a.hwnd), 0);
        crate::visual_system::refresh(old.theme);
        crate::visual_system::set_text_scale(old.text_scale);
    }
}

#[test]
fn native_wallpaper_gallery_and_motion_preferences() {
    // Only the hidden demo window and its synthetic conversation are used.
    // Exercise the post-save renderer directly. Never write the user's file.
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert!(a.model.borrow().demo);
        let original = a.preferences.get();
        let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
        let resize = |w: i32, h: i32, s: Settings| {
            a.preferences.set(s);
            a.model.borrow_mut().wallpaper = s.wallpaper;
            visual_system::set_colors(s.palette, s.accent);
            visual_system::refresh(s.theme);
            a.update_fonts();
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(w, dpi),
                bottom: scale(h, dpi),
            };
            AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
            SetWindowPos(
                a.hwnd,
                null_mut(),
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
            );
            a.relayout();
            a.panel.tab.set(LOOK);
            a.panel.offset.set(0);
            a.panel.hot.set(0);
        };
        let dark = Settings {
            theme: 1,
            wallpaper: 4,
            wallpaper_intensity: 125,
            wallpaper_speed: 75,
            ..Default::default()
        };
        resize(1100, 725, dark);
        let show =
            |name: &str| {
                let rows = a.accessible_settings();
                let entry = rows.iter().find(|r| r.0 == appearance::GALLERY).unwrap();
                assert!(entry
                    .1
                    .contains(appearance::wallpaper_name(a.preferences.get().wallpaper)));
                let [x, y, w, h] = entry.2;
                assert_eq!(a.settings_hit(x + w / 2, y + h / 2), appearance::GALLERY);
                assert!(rows.iter().any(|r| r.0 == appearance::MOVEMENT
                    && r.3 == a.preferences.get().wallpaper_animated));
                crate::check::frame(&a, name);
            };
        show("wallpaper-settings-dark");
        assert!(a
            .settings_search_entries()
            .iter()
            .any(|(tab, id, label, _)| *tab == LOOK
                && *id == appearance::command(15)
                && label == wall::name(15)));
        let light = Settings {
            theme: 2,
            text_scale: 130,
            wallpaper: 15,
            wallpaper_animated: false,
            ..dark
        };
        resize(710, 465, light);
        show("wallpaper-settings-light-130");
        let down = a
            .settings_focus_next("setting:320", VK_DOWN, false)
            .unwrap();
        assert_eq!(
            a.settings_focus_next(&down, VK_UP, false).as_deref(),
            Some("setting:320")
        );
        let mut current = "setting:320".to_string();
        for _ in 0..32 {
            current = a.settings_focus_next(&current, VK_TAB, false).unwrap();
            if current == "setting:431" {
                break;
            }
        }
        assert_eq!(current, "setting:431");
        assert!(a.panel.offset.get() > 0);
        assert!(a.accessible_settings().iter().any(|r| r.0 == 431));
        a.panel.tab.set(0);
        a.bench_motion.set(true);
        a.sync_motion();
        assert!(a.clock.borrow().last.is_none());
        crate::check::frame(&a, "wallpaper-chat-light-130");
        let paused = Settings {
            wallpaper: 5,
            wallpaper_animated: false,
            ..light
        };
        a.apply_wallpaper(paused);
        assert!(a.clock.borrow().last.is_none());
        assert!(a.preferences.get().motion);
        crate::check::frame(&a, "wallpaper-chat-paused-130");
        a.apply_wallpaper(Settings {
            wallpaper_intensity: 0,
            ..dark
        });
        assert!(a.clock.borrow().last.is_none());
        a.bench_motion.set(false);
        a.sync_motion();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert_ne!(DestroyWindow(a.hwnd), 0);
        visual_system::refresh(original.theme);
        visual_system::set_text_scale(original.text_scale);
        visual_system::set_colors(original.palette, original.accent);
        appearance::release_stills();
    }
}

#[test]
fn settings_use_identical_paint_hit_and_accessibility_rects() {
    unsafe {
        let a = synthetic_settings();
        a.resume.borrow_mut().loaded = true;
        let original = a.fonts.replace(Fonts::new(96));
        for dpi in [96, 120, 144, 168, 192] {
            for percent in crate::visual_data::TEXT_SCALES {
                crate::visual_system::set_text_scale(percent);
                a.preferences.set(Settings {
                    text_scale: percent,
                    wallpaper: 1,
                    ..Default::default()
                });
                a.fonts.replace(Fonts::new(dpi));
                for (w, h) in [(355, 232), (710, 465), (880, 440), (1100, 725)] {
                    let g = Geo::from_pixels(scale(w, dpi), scale(h, dpi), dpi);
                    a.geo.set(g);
                    for tab in SECTION_ORDER {
                        a.panel.tab.set(tab);
                        let max = a.settings_scroll_max();
                        let all = a
                            .settings_layout(true)
                            .rows()
                            .filter_map(|(r, bounds)| (r.id != 0).then_some((r.id, bounds)))
                            .collect::<Vec<_>>();
                        for (id, [x, y, w, h]) in all {
                            let off = y.min(max);
                            a.panel.offset.set(off as usize);
                            let left = area(g).1 + x;
                            let top = START + y - off;
                            let visible = (top + h).min(g.h - 10) - top;
                            let rect = [left, top, w, visible];
                            let accessible = a
                                .accessible_settings()
                                .into_iter()
                                .find(|r| r.0 == id)
                                .unwrap();
                            assert_eq!(accessible.2, rect);
                            for (xx, yy) in [
                                (left, top),
                                (left + w - 1, top + visible - 1),
                                (left + w / 2, top + visible / 2),
                            ] {
                                assert_eq!(
                                    a.settings_hit(xx, yy),
                                    id,
                                    "tab {tab} / {percent}% / {dpi} dpi"
                                );
                            }
                            assert_ne!(a.settings_hit(left + w, top), id);
                            assert_ne!(a.settings_hit(left, top + visible), id);
                        }
                    }
                }
            }
        }
        crate::visual_system::set_text_scale(100);
        a.fonts.replace(original);
        assert_ne!(DestroyWindow(a.hwnd), 0);
    }
}

#[test]
fn settings_do_not_expose_masked_profiles_routes_or_chat_names() {
    unsafe {
        let a = synthetic_settings();
        a.panel.list.borrow_mut().push(Profile {
            id: "fixture".into(),
            name: "Тайное имя".into(),
            bot: false,
        });
        let mut store = crate::mcp_scope::Store::default();
        store.grants.push(crate::mcp_scope::Route {
            handle: "fixture".into(),
            alias: "Тайный псевдоним".into(),
            integration: "Тайная программа".into(),
            chat: 123456,
            kind: crate::mcp_scope::Kind::Super(12),
            topic: 654321,
            topic_name: "Тайная тема".into(),
            chat_name: "Тайный чат".into(),
            reply: false,
            until: crate::date_ui::now() + 2400,
            hash: String::new(),
        });
        let mut grant = store.grants[0].clone();
        let caption = a.mcp_route_caption(&grant);
        assert!(caption.contains("Тайная тема"));
        assert!(caption.contains("№654321"));
        assert!(caption.contains("в течение суток"));
        assert!(caption.contains(&crate::date_ui::local_date_time(grant.until)));
        grant.topic = 0;
        grant.topic_name.clear();
        grant.until = crate::date_ui::now() - 60;
        let caption = a.mcp_route_caption(&grant);
        assert!(caption.contains("Без темы"));
        assert!(caption.contains("Срок истёк"));
        assert!(!caption.contains("тема 0"));
        a.mcp_scope.borrow_mut().store = Some(store);
        for tab in [ACCOUNTS, ASTRA, MESSAGES] {
            a.panel.tab.set(tab);
            a.model.borrow_mut().stream = false;
            assert!(a
                .settings_layout(true)
                .rows()
                .any(|(r, _)| r.label.contains("Тайн") || r.detail.contains("Закрытый")));
            a.model.borrow_mut().stream = true;
            let visible = a.accessible_settings();
            if tab == ASTRA {
                assert!(visible.iter().any(|r| r.0 == 700));
                assert!(visible.iter().any(|r| r.0 == 603));
            }
            if tab == ACCOUNTS {
                assert!(visible.iter().any(|r| r.0 == 1000));
            }
            let list = format!("{visible:?} {:?}", a.settings_search_entries());
            for hidden in ["Тайн", "Закрытый", "123456", "654321"] {
                assert!(!list.contains(hidden));
                assert!(!a
                    .settings_layout(false)
                    .rows()
                    .any(|(r, _)| r.label.contains(hidden) || r.detail.contains(hidden)));
            }
        }
        a.model.borrow_mut().stream = false;
        let entries = a.settings_search_entries();
        for (id, term) in [
            (455, "клавиши"),
            (505, "клавиши"),
            (810, "восстановить"),
            (811, "фильтр"),
        ] {
            assert!(entries.iter().any(|(_, i, text, detail)| *i == id
                && crate::nav_data::score(text, detail, term).is_some()));
        }
        assert!(a.chat_settings_entries().iter().any(|(id, _)| *id == 810));
        assert!(a.chat_settings_entries().iter().any(|(id, _)| *id == 811));
        assert_ne!(DestroyWindow(a.hwnd), 0);
    }
}

#[test]
fn settings_search_reaches_visible_actions_and_respects_profile_state() {
    unsafe {
        let a = synthetic_settings();
        a.resume.borrow_mut().loaded = true;
        a.panel
            .autostart
            .replace(Some(Ok(crate::autostart::Mode::Tray)));
        let entries = a.settings_search_entries();
        for tab in SECTION_ORDER {
            assert!(!section(tab).1.is_empty());
            let mut ids = std::collections::BTreeSet::new();
            for item in a.settings_rows_for(tab) {
                if item.id == 0 {
                    continue;
                }
                assert!(ids.insert(item.id), "repeated action {} in {tab}", item.id);
                assert!(entries.iter().any(|e| e.0 == tab && e.1 == item.id));
            }
        }
        for (term, tab, id) in [
            ("микрофон кружки", MESSAGES, RECORD_DEVICES),
            ("камера ЗВОНКИ", ACCOUNTS, 116),
            ("контрол клавиша отправка", MESSAGES, 405),
            ("хоткеи", MESSAGES, 455),
            ("галочки", PRIVACY, 404),
            ("расчёт несуществующий", PRIVACY, 0),
            ("пин-код", PRIVACY, 408),
            ("бэкап пароль", STORAGE, 782),
            ("автозапуск свёрнутым", SYSTEM, 469),
            ("производительность", SYSTEM, 434),
            ("тихие часы", NOTICES, 419),
            ("цвета палитра", LOOK, palettes::PALETTE),
            ("анимация обои", LOOK, appearance::MOVEMENT),
            ("справка клавиши", ABOUT, 505),
        ] {
            let query = SettingQuery::new(term);
            let found = entries.iter().any(|e| {
                e.0 == tab && (id == 0 || e.1 == id) && query.score(e.1, &e.2, &e.3).is_some()
            });
            assert_eq!(found, id != 0, "{term} → {tab}/{id}");
        }
        assert!(!entries
            .iter()
            .any(|(_, _, label, detail)| label.contains("хоткеи") || detail.contains("хоткеи")));
        a.model.borrow_mut().stream = true;
        let masked = a.settings_search_entries();
        assert!(!masked
            .iter()
            .any(|e| matches!(e.1,109..=120|781|783|812..=816)));
        assert!(masked.iter().any(|e| e.1 == RECORD_DEVICES));
        a.model.borrow_mut().stream = false;
        a.model.borrow_mut().bot = true;
        let bot = a.settings_search_entries();
        assert!(!bot
            .iter()
            .any(|e| matches!(e.1, 111 | 114..=116 | 404 | 410 | 419)));
        assert!(bot.iter().any(|e| e.1 == 119));
        assert_ne!(DestroyWindow(a.hwnd), 0);
    }
}

#[test]
fn settings_keyboard_reveals_offscreen_actions_across_sections() {
    unsafe {
        let a = synthetic_settings();
        a.resume.borrow_mut().loaded = true;
        for (width, height) in [(710, 350), (880, 340)] {
            a.geo.set(Geo::from_pixels(width, height, 96));
            for tab in [MESSAGES, PRIVACY, STORAGE, SYSTEM, NOTICES, ABOUT] {
                a.panel.tab.set(tab);
                a.panel.offset.set(0);
                let actions = a
                    .settings_layout(true)
                    .rows()
                    .filter_map(|(r, _)| (r.id != 0).then_some(r.id))
                    .collect::<Vec<_>>();
                let mut key = format!("setting:{}", actions[0]);
                assert_eq!(
                    a.settings_focus_next("setting:777", VK_DOWN, false)
                        .as_deref(),
                    Some(key.as_str())
                );
                for &id in actions.iter().skip(1) {
                    key = a.settings_focus_next(&key, VK_TAB, false).unwrap();
                    assert_eq!(key, format!("setting:{id}"));
                    assert!(a.accessible_settings().iter().any(|r| r.0 == id));
                }
                assert!(a.panel.offset.get() > 0 || a.settings_scroll_max() == 0);
                for &id in actions.iter().rev().skip(1) {
                    key = a.settings_focus_next(&key, VK_TAB, true).unwrap();
                    assert_eq!(key, format!("setting:{id}"));
                }
                if tab == MESSAGES {
                    assert_eq!(
                        a.panel.offset.get(),
                        0,
                        "first group heading must be visible"
                    );
                }
                assert!(a.settings_key(VK_END, false, false, false));
                assert_eq!(a.panel.offset.get(), a.settings_scroll_max() as usize);
                assert!(a.settings_key(VK_HOME, false, false, false));
                assert_eq!(a.panel.offset.get(), 0);
            }
        }
        assert_eq!(
            a.settings_focus_next("setting:8", VK_DOWN, false)
                .as_deref(),
            Some("setting:10")
        );
        assert_eq!(
            a.settings_focus_next("setting:10", VK_UP, false).as_deref(),
            Some("setting:8")
        );
        a.busy.set(true);
        assert!(!a.settings_key(VK_F, true, false, false));
        assert!(a
            .settings_focus_next("setting:777", VK_DOWN, false)
            .is_none());
        a.busy.set(false);
        let mut settings = a.preferences.get();
        use crate::hotkey_data::{Action, CTRL};
        settings.hotkeys.0[Action::SearchMessages as usize] = 0;
        settings.hotkeys.0[Action::Lock as usize] = CTRL | VK_F;
        a.preferences.set(settings);
        assert!(!a.settings_find_available());
        assert!(a
            .accessible_settings()
            .iter()
            .any(|e| e.0 == 777 && !e.1.contains("Ctrl+F")));
        assert_ne!(DestroyWindow(a.hwnd), 0);
    }
}

#[test]
fn settings_native_selectors_cancel_and_render_offscreen() {
    unsafe {
        let a = synthetic_settings();
        let original = a.preferences.get();
        let dpi = GetDpiForWindow(a.hwnd).max(96) as i32;
        let resize = |w: i32, h: i32| {
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scale(w, dpi),
                bottom: scale(h, dpi),
            };
            AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
            SetWindowPos(
                a.hwnd,
                null_mut(),
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER,
            );
            a.relayout();
        };
        let draw = |tab: usize, name: &str| {
            a.panel.tab.set(tab);
            a.panel.offset.set(0);
            a.panel.hot.set(0);
            a.redraw();
            crate::check::frame(&a, name);
        };
        resize(710, 465);
        let s = Settings {
            theme: 1,
            text_scale: 130,
            sidebar_width: 329,
            wallpaper: 1,
            ..Default::default()
        };
        a.preferences.set(s);
        a.update_fonts();
        crate::visual_system::refresh(s.theme);
        draw(MESSAGES, "settings-data-130");
        draw(PRIVACY, "settings-privacy-130");
        draw(STORAGE, "settings-storage-130");
        a.panel
            .autostart
            .replace(Some(Ok(crate::autostart::Mode::Tray)));
        draw(SYSTEM, "settings-system-130");
        draw(NOTICES, "settings-loading-130");
        assert!(a
            .settings_rows_for(NOTICES)
            .iter()
            .any(|r| r.label.starts_with("Загружаем")));
        a.resume.borrow_mut().load_failed = true;
        assert!(a.settings_rows_for(NOTICES).iter().any(|r| r.id == 477));
        a.resume.borrow_mut().load_failed = false;
        a.resume.borrow_mut().loaded = true;
        draw(NOTICES, "settings-notifications-130");
        draw(LOOK, "settings-look-130");
        for id in appearance::SELECTORS {
            a.panel.tab.set(if id == appearance::RESOURCES {
                SYSTEM
            } else {
                LOOK
            });
            let rect = a.settings_layout(true).target(id).unwrap();
            a.panel
                .offset
                .set(rect[1].min(a.settings_scroll_max()) as usize);
            popup::choose_for_test(0);
            a.settings_click(id);
            assert_eq!(a.preferences.get(), s);
            assert!(!a.busy.get());
        }
        a.redraw();
        crate::check::frame(&a, "settings-width-130");
        popup::choose_for_test(5);
        a.settings_click(layout::PICK_SECTION);
        assert_eq!(a.panel.tab.get(), 5);
        resize(1100, 725);
        a.preferences.set(Settings {
            text_scale: 100,
            ..s
        });
        a.update_fonts();
        draw(LOOK, "settings-look-wide");
        draw(MESSAGES, "settings-data-wide");
        draw(PRIVACY, "settings-privacy-wide");
        draw(STORAGE, "settings-storage-wide");
        draw(SYSTEM, "settings-system-wide");
        draw(ACCOUNTS, "settings-accounts-wide");
        draw(NOTICES, "settings-notifications-wide");
        draw(5, "settings-about-wide");
        a.preferences.set(Settings {
            theme: 2,
            ..a.preferences.get()
        });
        crate::visual_system::refresh(2);
        draw(LOOK, "settings-look-light");
        draw(MESSAGES, "settings-data-light");
        draw(PRIVACY, "settings-privacy-light");
        draw(STORAGE, "settings-storage-light");
        draw(SYSTEM, "settings-system-light");
        crate::visual_system::refresh(original.theme);
        crate::visual_system::set_text_scale(original.text_scale);
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert_ne!(DestroyWindow(a.hwnd), 0);
    }
}
