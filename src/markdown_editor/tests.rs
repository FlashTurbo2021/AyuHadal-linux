use super::*;

fn apply(text: &str, selection: Range<usize>, tool: Tool) -> (String, Range<usize>) {
    let change = format_change(text, selection, tool).unwrap();
    let mut result = text.to_owned();
    let a = byte_at(text, change.replace.start).unwrap();
    let b = byte_at(text, change.replace.end).unwrap();
    result.replace_range(a..b, &change.insert);
    assert!(byte_at(&result, change.select.start).is_some());
    assert!(byte_at(&result, change.select.end).is_some());
    (result, change.select)
}

#[test]
fn formatting_uses_native_utf16_offsets_and_keeps_the_surrounding_text() {
    let sample = "До 🌊 мир!";
    let start = units("До ");
    let end = units("До 🌊 мир");
    for (tool, mark) in [
        (Tool::Bold, "**"),
        (Tool::Italic, "*"),
        (Tool::Code, "`"),
        (Tool::Spoiler, "||"),
    ] {
        let (changed, range) = apply(sample, start..end, tool);
        assert_eq!(changed, format!("До {mark}🌊 мир{mark}!"));
        assert_eq!(apply(&changed, range, tool).0, sample);
    }
    assert!(format_change(sample, start + 1..end, Tool::Bold).is_none());
    assert!(format_change(&"a".repeat(SOURCE_LIMIT), 0..1, Tool::Bold).is_none());
    let (link, range) = apply("Пример", 0..6, Tool::Link);
    assert_eq!(link, "[Пример](https://)");
    assert_eq!(
        &link[byte_at(&link, range.start).unwrap()..byte_at(&link, range.end).unwrap()],
        "https://"
    );
    let url = "https://example.invalid/";
    assert_eq!(
        apply(url, 0..units(url), Tool::Link).0,
        format!("[текст]({url})")
    );
    let (typed, selection) = apply(url, 0..units(url), Tool::LinkButton);
    assert_eq!(
        &typed[byte_at(&typed, selection.start).unwrap()..byte_at(&typed, selection.end).unwrap()],
        "Открыть"
    );
    let page =
        crate::rich_message::parse(&typed, Default::default(), false, &serde_json::Value::Null)
            .unwrap();
    assert_eq!(page["blocks"][0]["text"]["button"]["type"]["url"], url);
    let (label, url) = apply("Тропа 🌊", 0..units("Тропа 🌊"), Tool::LinkButton);
    assert_eq!(
        &label[byte_at(&label, url.start).unwrap()..byte_at(&label, url.end).unwrap()],
        "https://"
    );
    assert_eq!(shortcut(0x5a), None, "Ctrl+Z stays native");
}

#[test]
fn block_tools_use_paragraphs_and_keep_the_next_paragraph_intact() {
    let source = "До\nСевер\nЮг\nПосле";
    let range = units("До\n")..units("До\nСевер\nЮг\n");
    for (tool, mark) in [
        (Tool::List, "- "),
        (Tool::Quote, "> "),
        (Tool::Heading, "# "),
    ] {
        let (changed, selected) = apply(source, range.clone(), tool);
        assert_eq!(changed, format!("До\n{mark}Север\n{mark}Юг\nПосле"));
        assert_eq!(apply(&changed, selected, tool).0, source);
    }
    assert_eq!(apply("Строка", 3..3, Tool::Heading).0, "# Строка");
    assert_eq!(
        apply(source, range.clone(), Tool::PullQuote).0,
        "До\n\n>! Север\n> Юг\n\nПосле"
    );
    assert_eq!(
        apply(source, range.clone(), Tool::Small).0,
        "До\n\n-# Север\nЮг\n\nПосле"
    );
    assert_eq!(apply("Текст", 2..2, Tool::BlockCode).0, "```\nТекст\n```");
    assert_eq!(apply("a\nb", 0..3, Tool::Formula).0, "$$a\nb$$");
    let (empty, pos) = apply("", 0..0, Tool::Quote);
    assert_eq!(empty, "> Цитата");
    assert_eq!(pos, 2..8);
    let table = apply("А|Б\tВ\nВторая", 0..units("А|Б\tВ\nВторая"), Tool::Table).0;
    assert!(table.contains("| --- | --- |\n| А\\|Б | В |\n| Вторая |  |"));
    let code = "a\n```\nb";
    assert_eq!(
        apply(code, 0..units(code), Tool::Code).0,
        format!("````\n{code}\n````")
    );
}

// Hidden and modeless. The fixtures have no App, session, network or
// clipboard dependency and never bring a window to the foreground.
unsafe fn open(editor: &Editor<'_>) -> HWND {
    let h = CreateDialogIndirectParamW(
        GetModuleHandleW(null()),
        TEMPLATE.as_ptr().cast(),
        null_mut(),
        Some(procedure),
        editor as *const _ as isize,
    );
    assert!(!h.is_null() && editor.ready.get());
    assert_eq!(IsWindowVisible(h), 0);
    h
}
unsafe fn click(h: HWND, id: i32) {
    let button = GetDlgItem(h, id);
    if id >= FIRST_TOOL && button.is_null() {
        SendMessageW(h, SHORTCUT, id as usize, 0);
    } else {
        SendMessageW(h, WM_COMMAND, id as usize, button as isize);
    }
}
unsafe fn destroy(h: HWND) {
    if IsWindow(h) != 0 {
        assert_eq!(IsWindowVisible(h), 0);
        DestroyWindow(h);
    }
}
unsafe fn check_layout(h: HWND) {
    let mut client = zeroed();
    GetClientRect(h, &mut client);
    let editor = &*(GetWindowLongPtrW(h, GWLP_USERDATA) as *const Editor);
    let body = editor.bounds.get();
    let mut row = None;
    assert!(body.left > 0 && body.right < client.right && body.bottom < client.bottom);
    let mut rects: Vec<RECT> = Vec::new();
    for id in TOOLS
        .iter()
        .map(|(tool, _, _)| tool.id())
        .chain(ACTIONS)
        .chain([FIELD, COUNT, TITLE, TARGET, STATUS, PREMIUM])
    {
        let control = GetDlgItem(h, id);
        assert!(!control.is_null());
        if matches!(id, STATUS | PREMIUM) {
            let shown = GetWindowLongPtrW(control, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            assert_eq!(
                shown,
                if id == STATUS {
                    editor.issue.get()
                } else {
                    editor.needs_premium
                }
            );
            if !shown {
                continue;
            }
        }
        let mut r: RECT = zeroed();
        GetWindowRect(control, &mut r);
        MapWindowPoints(null_mut(), h, (&mut r as *mut RECT).cast(), 2);
        if matches!(id, TITLE | COUNT | IDCANCEL | PREVIEW | DRAFT) {
            let dc = GetDC(control);
            let original = SelectObject(dc, SendMessageW(control, WM_GETFONT, 0, 0) as HFONT);
            let mut label = [0u16; 80];
            let len = GetWindowTextW(control, label.as_mut_ptr(), label.len() as i32);
            let mut measured: RECT = zeroed();
            DrawTextW(
                dc,
                label.as_ptr(),
                len,
                &mut measured,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, original);
            ReleaseDC(control, dc);
            assert!(
                r.right - r.left >= measured.right,
                "truncated label in control {id}"
            );
        }
        if id >= FIRST_TOOL {
            assert_eq!(*row.get_or_insert((r.top, r.bottom)), (r.top, r.bottom));
            assert!(r.bottom < body.top);
        } else if id == PREMIUM {
            assert!(r.right - r.left >= editor.premium_width.get() && r.top > body.bottom);
        } else if id == FIELD {
            assert!(
                r.left > body.left
                    && r.top > body.top
                    && r.right < body.right
                    && r.bottom < body.bottom
            );
        } else if ACTIONS.contains(&id) || id == STATUS {
            assert!(r.top > body.bottom && r.bottom < client.bottom);
        }
        assert!(
            r.left >= 0 && r.top >= 0 && r.right <= client.right && r.bottom <= client.bottom,
            "control {id} outside the Markdown editor"
        );
        assert!(r.right > r.left && r.bottom > r.top);
        assert!(
            rects.iter().all(|other| other.right <= r.left
                || other.left >= r.right
                || other.top >= r.bottom
                || other.bottom <= r.top),
            "overlap at control {id}"
        );
        rects.push(r);
    }
}

#[test]
fn native_editor_frame_selection_undo_and_preview() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let old_scale = visual::text_scale();
        let old_theme = if visual::high_contrast() {
            0
        } else if visual::wallpaper_allowed() {
            1
        } else {
            2
        };
        visual::set_text_scale(100);
        visual::refresh(1);
        let sample="# Маршрут вдоль берега\n\nНачнём у маяка 🌊 и пройдём вдоль воды.\n\n## Что взять\n- Воду\n- Удобную обувь\n\n> Возвращаемся к закату.";
        let count = Cell::new(0);
        let preview = |s: &str| {
            if s == sample {
                count.set(count.get() + 1);
            }
            Ok(())
        };
        let mut editor = Editor::new(
            sample,
            "Походы · Маршруты",
            false,
            true,
            &|| true,
            &preview,
            &|_| Ok(()),
        );
        editor.confirm = Some(&|_| true);
        let h = open(&editor);
        assert_eq!(
            SendMessageW(editor.tooltip.get(), TTM_GETTOOLCOUNT, 0, 0),
            (TOOLS.len() + ACTIONS.len()) as isize
        );
        let field = GetDlgItem(h, FIELD);
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let size = |w, hgt| {
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                gdi::scale(w, dpi),
                gdi::scale(hgt, dpi),
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            )
        };
        size(465, 625);
        check_layout(h);
        assert_eq!(read(field).as_deref(), Some(sample));
        assert_eq!(length(field), units(sample));
        let a = units("# Маршрут вдоль берега\n\nНачнём у маяка 🌊 и ");
        select(field, a..a + 7);
        crate::popup::choose_for_test(Tool::Bold.id() as usize);
        click(h, Tool::FormatMenu.id());
        assert!(read(field).unwrap().contains("**пройдём**"));
        assert_eq!(selection(field), a + 2..a + 9);
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor");
        click(h, Tool::Source.id());
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor-Source");
        click(h, Tool::Source.id());
        SendMessageW(field, EM_UNDO, 0, 0);
        assert_eq!(read(field).as_deref(), Some(sample));
        click(h, PREVIEW);
        assert_eq!(count.get(), 1);
        assert!(!editor.closing.get() && editor.result.take().is_none());
        visual::set_text_scale(130);
        size(465, 625);
        visual::refresh(2);
        SendMessageW(h, WM_THEMECHANGED, 0, 0);
        assert_eq!(editor.font_scale.get(), 130);
        check_layout(h);
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor-Light-130");
        size(350, 430);
        editor.hint(h, Some("Проверь ссылку в начале статьи."));
        check_layout(h);
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor-Narrow");
        editor.hint(h, None);
        check_layout(h);
        click(h, SUBMIT);
        let answer = editor.result.take().unwrap();
        assert!(answer.submit && answer.text == sample);
        destroy(h);
        visual::set_text_scale(old_scale);
        visual::refresh(old_theme);
    }
}

#[test]
fn invalid_source_can_be_drafted_and_cancel_requires_an_explicit_discard() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let editor = Editor::new(
            "До",
            "Заметки",
            true,
            false,
            &|| true,
            &|_| Ok(()),
            &|_| Err("Проверь ссылку.".into()),
        );
        let h = open(&editor);
        let field = GetDlgItem(h, FIELD);
        select(field, 0..2);
        click(h, Tool::Link.id());
        click(h, SUBMIT);
        assert!(!editor.closing.get() && editor.issue.get());
        check_layout(h);
        let prompted = Cell::new(false);
        editor.cancel_with(h, || {
            prompted.set(true);
            false
        });
        assert!(prompted.get() && !editor.closing.get());
        click(h, DRAFT);
        let answer = editor.result.take().unwrap();
        assert!(!answer.submit);
        assert_eq!(answer.text, "[До](https://)");
        destroy(h);
        let editor = Editor::new(
            "До",
            "Заметки",
            true,
            false,
            &|| true,
            &|_| Ok(()),
            &|_| Ok(()),
        );
        let h = open(&editor);
        click(h, Tool::Heading.id());
        editor.cancel_with(h, || true);
        assert!(editor.closing.get() && editor.result.take().is_none());
        destroy(h);
    }
}

#[test]
fn lock_or_context_change_during_modal_work_drops_the_result() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        for command in [SUBMIT, PREVIEW, DRAFT, IDCANCEL] {
            let active = Cell::new(true);
            let allowed = || active.get();
            let change = |_: &str| {
                active.set(false);
                Ok(())
            };
            let editor = Editor::new("Статья", "Чат", false, false, &allowed, &change, &change);
            let h = open(&editor);
            if command == IDCANCEL {
                SendMessageW(h, privacy::SESSION_CHANGE, privacy::SESSION_LOCK, 0);
            } else {
                if command == DRAFT {
                    active.set(false);
                }
                click(h, command);
            }
            assert!(editor.closing.get() && editor.result.take().is_none());
            if IsWindow(h) != 0 {
                assert_eq!(length(GetDlgItem(h, FIELD)), 0);
            }
            destroy(h);
        }
    }
}

#[test]
fn added_styles_toggle_on_utf16_boundaries_and_switch_block_kind() {
    let source = "🌊 Текст";
    for (tool, left, right) in [
        (Tool::Underline, "<u>", "</u>"),
        (Tool::Sup, "<sup>", "</sup>"),
        (Tool::Sub, "<sub>", "</sub>"),
        (Tool::Highlight, "==", "=="),
        (Tool::Strike, "~~", "~~"),
        (Tool::Formula, "$", "$"),
    ] {
        let (formatted, selected) = apply(source, 3..8, tool);
        assert_eq!(formatted, format!("🌊 {left}Текст{right}"));
        assert!(tools::checked(&formatted, &selected, tool, false));
        assert_eq!(apply(&formatted, selected, tool).0, source);
    }
    let (heading, sel) = apply(source, 3..8, Tool::Heading6);
    assert_eq!(heading, "###### 🌊 Текст");
    let (quote, sel) = apply(&heading, sel, Tool::PullQuote);
    assert_eq!(quote, ">! 🌊 Текст");
    let (small, sel) = apply(&quote, sel, Tool::Small);
    assert_eq!(small, "-# 🌊 Текст");
    assert_eq!(apply(&small, sel, Tool::Paragraph).0, source);
    let list = "🌊 Весна\n❄️ Зима";
    let (numbered, sel) = apply(list, 0..units(list), Tool::Ordered);
    assert_eq!(numbered, "1. 🌊 Весна\n2. ❄️ Зима");
    let (tasks, sel) = apply(&numbered, sel, Tool::CheckedTask);
    assert_eq!(tasks, "- [x] 🌊 Весна\n- [x] ❄️ Зима");
    assert_eq!(apply(&tasks, sel, Tool::CheckedTask).0, list);
}

#[test]
fn independent_blocks_keep_selection_and_separate_paragraphs() {
    let token = "![Фото](hadal-media:0123456789abcdef0123456789abcdef \"Подпись\")";
    let source = "До 🌊\n\nПосле";
    let change = tools::insertion(source, 0..5, token, true).unwrap();
    assert_eq!(change.replace, 5..5);
    assert_eq!(change.insert, format!("\n\n{token}"));
    let caret = units(&format!("До 🌊\n\n{token}\n\n"));
    assert_eq!(change.select, caret..caret);
    assert_eq!(
        apply(source, 0..5, Tool::Divider).0,
        "До 🌊\n\n---\n\nПосле"
    );
    assert!(tools::insertion(&"x".repeat(SOURCE_LIMIT), 0..1, token, true).is_none());
    assert!(tools::insertion(source, 0..4, token, true).is_none());
}

#[test]
fn native_literal_source_replacement_is_one_undo() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let literal = "{\\rtf1\\ansi example}";
        let source = format!("До **{literal}** после 🌊");
        let editor = Editor::new(
            &source,
            "Черновик",
            false,
            false,
            &|| true,
            &|_| Ok(()),
            &|_| Ok(()),
        );
        let h = open(&editor);
        let field = GetDlgItem(h, FIELD);
        let a = units("До **");
        select(field, a..a + units(literal));
        click(h, Tool::Bold.id());
        assert_eq!(read(field).unwrap(), format!("До {literal} после 🌊"));
        click(h, Tool::Undo.id());
        assert_eq!(read(field).as_deref(), Some(source.as_str()));
        assert_eq!(SendMessageW(field, EM_CANUNDO, 0, 0), 0);
        destroy(h);
    }
}

#[test]
fn native_visual_source_toggle_and_media_keep_undo_redo_and_literal_text() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let original = "{\\rtf1\\ansi literal}\n\n# Север 🌊\n\nТекст **статьи**";
        let token = "![Фото](hadal-media:0123456789abcdef0123456789abcdef \"Подпись\")";
        let pick = |_: HWND| Ok(Some(token.to_owned()));
        let mut editor = Editor::new(
            original,
            "Личный черновик",
            false,
            false,
            &|| true,
            &|_| Ok(()),
            &|_| Ok(()),
        );
        editor.pick = Some(&pick);
        let h = open(&editor);
        let field = GetDlgItem(h, FIELD);
        assert_eq!(read(field).as_deref(), Some(original));
        assert_eq!(SendMessageW(field, EM_CANUNDO, 0, 0), 0);
        let marker = units("{\\rtf1\\ansi literal}\n\n") as i32;
        {
            let doc = decorations::document(field).unwrap();
            let title = doc
                .Range(marker + 2, marker + 7)
                .unwrap()
                .GetFont()
                .unwrap();
            assert_eq!(title.GetBold().unwrap(), rich::tomTrue.0);
            let mark = doc.Range(marker, marker + 1).unwrap().GetFont().unwrap();
            assert_eq!(mark.GetHidden().unwrap(), rich::tomTrue.0);
        }
        let end = units(original);
        select(field, end..end);
        click(h, Tool::Picture.id());
        let attached = format!("{original}\n\n{token}\n\n");
        assert_eq!(read(field).as_deref(), Some(attached.as_str()));
        click(h, Tool::Undo.id());
        assert_eq!(read(field).as_deref(), Some(original));
        let before = selection(field);
        crate::popup::choose_for_test(Tool::Source.id() as usize);
        click(h, Tool::ParagraphMenu.id());
        assert!(editor.raw.get());
        assert_eq!(selection(field), before);
        SendMessageW(h, WM_THEMECHANGED, 0, 0);
        assert_ne!(SendMessageW(field, rich::EM_CANREDO, 0, 0), 0);
        click(h, Tool::Redo.id());
        assert_eq!(read(field).as_deref(), Some(attached.as_str()));
        click(h, Tool::Source.id());
        assert!(!editor.raw.get());
        click(h, Tool::Undo.id());
        assert_eq!(read(field).as_deref(), Some(original));
        select(field, end..end);
        crate::popup::choose_for_test(1);
        click(h, Tool::Emoji.id());
        assert_eq!(
            read(field).unwrap(),
            format!("{original}{}", tools::EMOJI[0])
        );
        click(h, Tool::Undo.id());
        click(h, DRAFT);
        let draft = editor.result.take().unwrap();
        assert_eq!(draft.text, original);
        assert!(!draft.submit);
        destroy(h);
    }
}

#[test]
fn send_confirmation_rechecks_context_and_cancellation_keeps_draft() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let active = Cell::new(true);
        let allowed = || active.get();
        let attempts = Cell::new(0);
        let confirm = |_: HWND| {
            attempts.set(attempts.get() + 1);
            if attempts.get() == 1 {
                return false;
            }
            active.set(false);
            true
        };
        let mut editor = Editor::new(
            "Статья",
            "Чат",
            false,
            false,
            &allowed,
            &|_| Ok(()),
            &|_| Ok(()),
        );
        editor.confirm = Some(&confirm);
        let h = open(&editor);
        click(h, SUBMIT);
        assert_eq!(attempts.get(), 1);
        assert!(!editor.closing.get() && editor.result.take().is_none());
        assert_eq!(read(GetDlgItem(h, FIELD)).as_deref(), Some("Статья"));
        click(h, SUBMIT);
        assert_eq!(attempts.get(), 2);
        assert!(editor.closing.get() && editor.result.take().is_none());
        destroy(h);
    }
}
