use super::*;

fn message_rows() -> Vec<MenuItem> {
    let keys = ["👍", "❤️", "🔥", "😄", "👏", "💯"].map(str::to_string);
    let mut items = reactions(&keys, str::to_string);
    items.extend(actions(
        &[
            (1, "Ответить · Ctrl+Alt+Shift+R".into()),
            (11, "Открыть фото".into()),
            (1601, "Ответить с цитатой…".into()),
            (0, String::new()),
            (7, "Сохранить как…".into()),
            (10, "Копировать изображение".into()),
            (3, "Копировать текст".into()),
            (15, "Выделить часть текста…".into()),
            (
                1610,
                "Копировать превью · без спойлеров и кодов входа".into(),
            ),
            (0, String::new()),
            (5, "Удалить".into()),
            (6, "Выделить".into()),
        ],
        true,
    ));
    items
}

fn editor_rows() -> Vec<MenuItem> {
    let mut items = [
        (101, "B", "Жирный · Ctrl+B"),
        (102, "I", "Курсив · Ctrl+I"),
        (103, "U", "Подчёркнутый · Ctrl+U"),
        (105, "S", "Зачёркнутый · Ctrl+Shift+S"),
        (104, "••", "Спойлер · Ctrl+S"),
    ]
    .map(|(id, glyph, label)| MenuItem {
        id,
        label: label.into(),
        kind: Kind::QuickStyle {
            glyph,
            checked: id == 101,
        },
    })
    .to_vec();
    items.extend(
        [
            (20, "Отменить · Ctrl+Z"),
            (0, ""),
            (21, "Вырезать · Ctrl+X"),
            (22, "Копировать · Ctrl+C"),
            (24, "Вставить · Ctrl+V"),
            (23, "Удалить"),
            (26, "Выделить всё · Ctrl+A"),
            (0, ""),
            (27, "Вставить как код…"),
            (28, "Сниппеты…"),
            (30, "Все стили…"),
        ]
        .map(|(id, label)| MenuItem {
            id,
            label: label.into(),
            kind: if id == 0 {
                Kind::Separator
            } else {
                Kind::EditorAction {
                    enabled: id != 20,
                    checked: false,
                }
            },
        }),
    );
    items
}

#[test]
fn columns_respect_shortcuts_notes_and_literal_middle_dots() {
    let items = message_rows();
    let old = crate::visual_system::text_scale();
    for percent in crate::visual_data::TEXT_SCALES {
        crate::visual_system::set_text_scale(percent);
        for dpi in [96, 120, 144, 168, 192] {
            for width in [128, 170, 340, 700] {
                let menu = unsafe { Menu::new(&items, None, dpi, width, 320) };
                let reply = &menu.slots[6];
                let t = &reply.text;
                assert_eq!(t.title, "Ответить");
                assert_eq!(t.extra, "Ctrl+Alt+Shift+R");
                assert_eq!(reply.label, "Ответить · Ctrl+Alt+Shift+R");
                assert!(t.shortcut);
                if width >= 340 {
                    assert!(!t.stacked);
                }
                if width == 128 {
                    assert!(t.stacked);
                }
                if t.stacked {
                    assert!(reply.h >= t.title_h + t.extra_h + 6);
                    assert!(menu.g.w - RIGHT_PAD - t.extra_w >= PAD);
                } else {
                    assert!(menu.text_left + t.title_w + 12 <= menu.g.w - RIGHT_PAD - t.extra_w);
                }
                let note = &menu.slots.iter().find(|s| s.id == 1610).unwrap().text;
                assert!(note.stacked && !note.shortcut);
                assert_eq!(note.extra, "без спойлеров и кодов входа");
                for s in &menu.slots[..menu.cells] {
                    assert!(s.w >= 28 && s.x >= PAD && s.x + s.w <= menu.g.w - PAD);
                }
            }
        }
    }
    crate::visual_system::set_text_scale(old);
    let plain = actions(
        &[
            (1, "Дизайн · Ctrl+K".into()),
            (2, "Показать  ·  F5".into()),
            (3, "Shift+Enter  ·  Новая строка".into()),
            (4, "✓ Все чаты".into()),
            (5, "Показать  ·  Не назначено".into()),
        ],
        false,
    );
    let menu = unsafe { Menu::new(&plain, None, 96, 460, 600) };
    assert_eq!(menu.slots[0].text.title, "Дизайн · Ctrl+K");
    assert_eq!(menu.slots[1].text.extra, "F5");
    assert_eq!(menu.slots[2].text.title, "Новая строка");
    assert_eq!(menu.slots[2].text.extra, "Shift+Enter");
    assert!(menu.slots[3].checked());
    assert_eq!(menu.slots[3].text.title, "Все чаты");
    assert_eq!(menu.slots[4].text.extra, "Не назначено");
}

#[test]
fn narrow_menu_pages_and_msaa_match_scroll_and_pointer() {
    let rows = message_rows();
    for dpi in [96, 120, 144, 168, 192] {
        let m = unsafe { Menu::new(&rows, None, dpi, 154, 158) };
        assert_eq!(m.columns, 3);
        m.focus(1);
        assert_eq!(m.next(VK_DOWN), 4);
        m.focus(4);
        assert_eq!(m.next(VK_DOWN), 6);
        assert_eq!(m.next(VK_UP), 1);
        assert_eq!(m.tab(true), 3);
        assert_eq!(m.next(VK_TAB), 5);
        for key in [VK_NEXT, VK_NEXT, VK_END, VK_PRIOR, VK_HOME] {
            let previous = m.hot.get();
            let index = m.next(key);
            if key == VK_NEXT {
                assert!(index > previous);
            }
            if key == VK_PRIOR {
                assert!(index < previous);
            }
            m.focus(index);
            let visible = m.visible_rect(&m.slots[index]);
            assert!(visible[3] > 0);
            let [x, y, w, h] = visible;
            let rect = m.g.rect(x, y, w, h);
            assert_eq!(m.hit(rect.left, rect.top), index);
            assert_eq!(m.hit(rect.right - 1, rect.bottom - 1), index);
        }
        let range = m.scrollbar();
        let (_, thumb) = range.thumb(MIN_THUMB);
        assert_eq!(m.overflow - range.drag(PAD, 0, MIN_THUMB), 0);
        assert_eq!(
            m.overflow - range.drag(m.g.h - PAD - thumb, 0, MIN_THUMB),
            m.overflow
        );
        m.offset.set(ROW + 5);
        assert_eq!(m.visible_rect(&m.slots[0])[3], 0);
        assert_eq!(
            m.visible_rect(&m.slots[3]),
            [m.slots[3].x, PAD, m.slots[3].w, ROW - 5]
        );
        assert_eq!(m.hit(m.g.s(m.slots[3].x), m.g.s(PAD) - 1), NONE);
        assert_eq!(m.hit(m.g.s(m.slots[3].x), m.g.s(PAD)), 3);
    }
}

// Exercise the real popup procedure, including WM_PRINTCLIENT, on an invisible
// ownerless HWND. No capture, account, live data or input loop is required.
#[test]
fn native_menu_frames() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let instance = GetModuleHandleW(null());
        let class = w!("Hadal.Test.Menu");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            ..zeroed()
        };
        assert!(RegisterClassW(&wc) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        let old = crate::visual_system::text_scale();
        for (name, theme, percent, width, height, editor) in [
            ("Hadal-Menu-Dark", 1, 100, 340, 580, false),
            ("Hadal-Menu-Light-130", 2, 130, 280, 410, false),
            ("Hadal-Menu-Editor", 1, 100, 330, 540, true),
        ] {
            crate::visual_system::refresh(theme);
            crate::visual_system::set_text_scale(percent);
            let rows = if editor {
                editor_rows()
            } else {
                message_rows()
            };
            let menu = Menu::new(&rows, None, 96, width, height);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                w!("Действия"),
                WS_POPUP,
                0,
                0,
                menu.g.w,
                menu.g.h,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            assert!(!hwnd.is_null());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &menu as *const _ as isize);
            assert_eq!(IsWindowVisible(hwnd), 0);
            let selected = if editor { 1 } else { menu.reactions };
            assert!(accessible_focus(hwnd, selected));
            assert_eq!(accessible_focus_key(hwnd), Some(format!("slot:{selected}")));
            assert_eq!(accessible_nodes(hwnd).unwrap().len(), menu.slots.len());
            assert!(!accessible_focus(hwnd, usize::MAX));
            assert!(!accessible_action(hwnd, selected)); // no capture
            if editor {
                assert!(!accessible_ready(hwnd, menu.reactions));
            }
            crate::settings::test_window_snapshot(hwnd, name);
            let last = menu.slots.len() - 1;
            assert!(accessible_focus(hwnd, last));
            assert_eq!(menu.offset.get(), menu.overflow);
            assert_ne!(DestroyWindow(hwnd), 0);
        }
        UnregisterClassW(class, instance);
        crate::visual_system::set_text_scale(old);
        crate::visual_system::refresh(1);
    }
}
