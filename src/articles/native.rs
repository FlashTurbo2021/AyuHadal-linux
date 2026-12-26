use super::*;

// Draw through the dialog's real client handler with a nonzero device
// origin, an opaque background and a conspicuous fill. A leaked GDI state or
// an accidental second adjustment for the frame would affect these probes.
unsafe fn check_print_client(h: HWND) {
    let bounds = client(h);
    let dc = CreateCompatibleDC(null_mut());
    assert!(!dc.is_null());
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = bounds.right + 16;
    info.bmiHeader.biHeight = -(bounds.bottom + 16);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut pixels = null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
    assert!(!bitmap.is_null() && !pixels.is_null());
    let count = (info.bmiHeader.biWidth * -info.bmiHeader.biHeight) as usize;
    std::ptr::write_bytes(pixels.cast::<u32>(), 0, count);
    let old = SelectObject(dc, bitmap);
    SetViewportOrgEx(dc, 7, 9, null_mut());
    SetBkMode(dc, OPAQUE as i32);
    SetBkColor(dc, 0x00ff00ff);
    SendMessageW(h, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
    let mut origin: POINT = zeroed();
    GetViewportOrgEx(dc, &mut origin);
    assert_eq!((origin.x, origin.y), (7, 9));
    assert_eq!(GetBkMode(dc), OPAQUE as i32);
    assert_eq!(GetBkColor(dc), 0x00ff00ff);
    let theme = view::theme();
    assert_eq!(GetPixel(dc, 2, 2), rgb(theme.rail));
    assert_eq!(GetPixel(dc, bounds.right - 3, bounds.bottom - 3), rgb(theme.base));
    GdiFlush();
    let raster = std::slice::from_raw_parts(pixels.cast::<u32>(), count);
    assert!(!raster.iter().any(|&pixel| pixel & 0x00ff_ffff == 0x00ff_00ff));
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

#[test]
#[ignore = "native reader on a private desktop only"]
fn native_markdown_reader_uses_the_same_layout_and_gestures() {
    assert_eq!(std::env::var("HADAL_PRIVATE_DESKTOP").as_deref(), Ok("1"));
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let a = crate::create().unwrap();
        let text = r#"# Маршрут вдоль берега

От **маяка** до смотровой площадки пять километров. По пути заглянем в ||сосновую рощу||.

## Что взять с собой

- Воду и лёгкий перекус
- Удобную обувь и ветровку

> За пристанью сверните налево. Тропа через сосны выведет к смотровой.

| Остановка | Время | Пройдено |
| :--- | :---: | ---: |
| Маяк | 15:30 | 0 км |
| Пристань | 16:15 | 3 км |
| Смотровая | 17:00 | 5 км |

Точка старта на [карте маршрута](https://example.org/route)

```GeoJSON
{
  "type": "Point",
  "coordinates": [20.528, 54.961]
}
```"#;
        let page =
            crate::rich_message::parse(text, Default::default(), false, &Value::Null).unwrap();
        let reader = Reader::new(&a, Page::parse(&page), "", true, 0, 0);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_VSCROLL;
        let template = [style, 0, 0, 0, 0, 0];
        let h = CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            template.as_ptr().cast(),
            a.hwnd,
            Some(reader_proc),
            (&reader as *const Reader) as isize,
        );
        assert!(!h.is_null() && reader.valid());
        let resize = |width, height| {
            let dpi = GetDpiForWindow(h).max(96) as i32;
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                scale(width, dpi),
                scale(height, dpi),
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            );
            let dc = GetDC(h);
            assert!(!dc.is_null());
            reader.draw(h, dc);
            ReleaseDC(h, dc);
        };
        resize(736, 740);
        check_print_client(h);
        assert_eq!(reader.rows.borrow().len(), reader.blocks.len());
        assert!(reader
            .rows
            .borrow()
            .windows(2)
            .all(|pair| pair[0].top + pair[0].h <= pair[1].top));
        assert!(reader
            .targets
            .borrow()
            .iter()
            .all(|t| !matches!(t.action, Click::Link(_))));
        let spoiler = reader
            .targets
            .borrow()
            .iter()
            .position(|t| matches!(t.action, Click::Reveal(..)))
            .unwrap();
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Reader");
        reader.activate(h, Some(spoiler));
        assert_eq!(reader.disclosed.borrow().len(), 1);
        resize(430, 470);
        check_print_client(h);
        let g = Reader::geo(h);
        let rows = reader.rows.borrow();
        let (table_row, grid) = rows.iter().enumerate().find_map(|(i, row)| {
            if let Measured::Table(grid) = &row.measure { Some((i, grid)) } else { None }
        }).expect("route timetable");
        let available = Reader::text_room(g, reader.blocks[table_row].depth());
        assert_eq!(grid.width, available);
        assert_eq!(grid.height, rows[table_row].h);
        assert!(grid.columns.windows(2).all(|c| c[0] < c[1]));
        drop(rows);
        assert!(reader.total.get() > Reader::visible_height(Reader::geo(h)));
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Reader-Narrow");
        reader.scroll_to(h, i32::MAX);
        assert!(reader.offset.get() > 0);
        check_print_client(h);
        assert_eq!(reader.offset.get() + Reader::visible_height(g), reader.total.get());
        assert!(!reader.targets.borrow().iter().any(|t| matches!(t.action, Click::Pan(..))));
        crate::settings::test_window_snapshot(h, "Hadal-Markdown-Reader-End");
        assert!(reader.result.take().is_none());
        a.model.borrow_mut().stream = true;
        assert!(!reader.valid());
        DestroyWindow(h);
        DestroyWindow(a.hwnd);
    }
}
