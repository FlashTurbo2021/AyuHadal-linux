//! Native accessible list controls keep keyboard search and selection.
//! Only one page of labels and GDI rows exists at a time.
use super::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};

pub(super) const SWITCH: usize = 1;
pub(super) const LOAD: usize = 2;
pub(super) const OPEN: usize = 3;
pub(super) const SYNC: u32 = WM_APP + 108;
const LIST: i32 = 111;
const SEARCH: i32 = 112;
const FILTER: i32 = 113;
const SOURCE: i32 = 114;
const STATUS: i32 = 115;
const PREV: i32 = 116;
const NEXT: i32 = 117;
const SEARCH_LABEL: i32 = 118;

enum Source<'a> {
    Authors {
        rows: RefCell<Vec<data::Author>>,
        archive: bool,
        done: bool,
    },
    Choices(&'a [(usize, String)]),
}
struct Row {
    id: usize,
    title: String,
    detail: String,
    unread: bool,
}
pub(super) struct Picker<'a> {
    app: &'a App,
    source: Source<'a>,
    cursor: RefCell<data::Cursor>,
    after: Cell<Option<u64>>,
    filtered: RefCell<Vec<usize>>,
    visible: RefCell<Vec<Row>>,
    result: Cell<usize>,
    ready: Cell<bool>,
    fonts: RefCell<Option<(i32, Fonts)>>,
}

impl<'a> Picker<'a> {
    fn new(app: &'a App, source: Source<'a>, cursor: data::Cursor, after: Option<u64>) -> Self {
        Self {
            app,
            source,
            cursor: RefCell::new(cursor),
            after: Cell::new(after),
            filtered: Default::default(),
            visible: Default::default(),
            result: Cell::new(0),
            ready: Cell::new(false),
            fonts: Default::default(),
        }
    }
    pub(super) unsafe fn run(app: &'a App, items: &'a [(usize, String)]) -> usize {
        Self::new(app, Source::Choices(items), data::Cursor::default(), None).show()
    }
    pub(super) unsafe fn index(
        app: &'a App,
        rows: Vec<data::Author>,
        cursor: data::Cursor,
        archive: bool,
        done: bool,
        after: Option<u64>,
    ) -> (usize, data::Cursor) {
        let picker = Self::new(
            app,
            Source::Authors {
                rows: RefCell::new(rows),
                archive,
                done,
            },
            cursor,
            after,
        );
        let picked = picker.show();
        (picked, picker.cursor.into_inner())
    }
    unsafe fn show(&self) -> usize {
        let tpl = [
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            0,
        ];
        DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            tpl.as_ptr().cast(),
            self.app.hwnd,
            Some(picker_proc),
            self as *const _ as isize,
        );
        self.result.get()
    }
    unsafe fn init(&self, h: HWND) {
        {
            let mut s = self.app.story_state.borrow_mut();
            s.picker = Some(h);
            s.refresh = false;
        }
        let title = match self.source {
            Source::Authors { archive: true, .. } => "Истории · Архив",
            Source::Authors { .. } => "Истории · Основные",
            Source::Choices(_) => "Истории",
        };
        SetWindowTextW(h, accounts::wide(title).as_ptr());
        let child = |class, id: i32, style: u32, text: &str| {
            CreateWindowExW(
                0,
                class,
                accounts::wide(text).as_ptr(),
                WS_VISIBLE | WS_CHILD | style,
                0,
                0,
                1,
                1,
                h,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        let button = |id, label: &str| {
            child(
                w!("BUTTON"),
                id,
                WS_TABSTOP
                    | if id == IDOK {
                        BS_DEFPUSHBUTTON
                    } else {
                        BS_PUSHBUTTON
                    } as u32,
                label,
            )
        };
        // Persistent native label remains legible in dark mode and gives
        // the adjacent edit an accessible name even with a nonempty query.
        const SS_CENTERIMAGE: u32 = 0x200;
        child(w!("STATIC"), SEARCH_LABEL, SS_CENTERIMAGE, "&Поиск");
        let search = child(w!("EDIT"), SEARCH, WS_TABSTOP | ES_AUTOHSCROLL as u32, "");
        SendMessageW(search, EM_SETLIMITTEXT, 128, 0);
        SetWindowTextW(search, accounts::wide(&self.cursor.borrow().query).as_ptr());
        if let Source::Authors { archive, .. } = self.source {
            button(FILTER, "Только новые");
            button(
                SOURCE,
                if archive {
                    "Основные"
                } else {
                    "Архив"
                },
            );
        }
        const SS_NOPREFIX: u32 = 0x80;
        child(w!("STATIC"), STATUS, SS_NOPREFIX, "");
        child(
            w!("LISTBOX"),
            LIST,
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED | LBS_NOINTEGRALHEIGHT) as u32,
            "",
        );
        button(PREV, "Назад");
        button(NEXT, "Далее");
        button(IDOK, "Открыть");
        button(IDCANCEL, "Закрыть");
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let count = match &self.source {
            Source::Authors { rows, done, .. } => {
                rows.borrow().len().max(if *done { 0 } else { 6 })
            }
            Source::Choices(items) => items.len(),
        };
        let row = if visual_system::text_scale() > 110 {
            36
        } else {
            32
        };
        let height = (176 + row * count.min(12) as i32).clamp(280, 452);
        let size = crate::gdi::owner_popup(self.app.hwnd, scale(584, dpi), scale(height, dpi));
        SetWindowPos(
            h,
            null_mut(),
            size.left,
            size.top,
            size.right - size.left,
            size.bottom - size.top,
            SWP_NOZORDER,
        );
        visual_system::dialog_theme(h);
        self.layout(h);
        self.ready.set(true);
        self.filter(h, false);
        SetFocus(if self.cursor.borrow().selected.is_some() {
            GetDlgItem(h, LIST)
        } else {
            search
        });
    }
    unsafe fn layout(&self, h: HWND) {
        let r = client(h);
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let g = Geo::from_pixels(r.right, r.bottom, dpi);
        if self
            .fonts
            .borrow()
            .as_ref()
            .is_none_or(|(old, _)| *old != dpi)
        {
            self.fonts.replace(Some((dpi, Fonts::new(dpi))));
        }
        let place = |id: i32, x: i32, y: i32, w: i32, hg: i32| {
            let c = GetDlgItem(h, id);
            if !c.is_null() {
                MoveWindow(c, g.s(x), g.s(y), g.s(w.max(1)), g.s(hg.max(1)), 1);
            }
        };
        let narrow = g.w < 530;
        let filters = matches!(self.source, Source::Authors { .. });
        let right = if filters { g.w - 276 } else { g.w - 12 };
        let label = if visual_system::text_scale() > 110 {
            66
        } else {
            54
        };
        place(SEARCH_LABEL, 16, 10, label, 34);
        place(SEARCH, 16 + label, 14, right - 24 - label, 28);
        if filters {
            place(FILTER, right, 10, 148, 34);
            place(SOURCE, right + 156, 10, 108, 34);
        }
        place(STATUS, 16, 50, g.w - 32, 24);
        place(LIST, 12, 76, g.w - 24, g.h - 132);
        SendMessageW(
            GetDlgItem(h, LIST),
            LB_SETITEMHEIGHT,
            0,
            g.s(if visual_system::text_scale() > 110 {
                36
            } else {
                32
            }) as isize,
        );
        let y = g.h - 46;
        let end = if narrow { 96 } else { 108 };
        place(PREV, 12, y, 84, 34);
        place(NEXT, 104, y, 148, 34);
        place(IDOK, g.w - end * 2 - 20, y, end, 34);
        place(IDCANCEL, g.w - end - 12, y, end, 34);
    }
    unsafe fn filter(&self, h: HWND, toggle: bool) {
        if !self.ready.get() {
            return;
        }
        let query = get_text(GetDlgItem(h, SEARCH));
        let mut cursor = self.cursor.borrow_mut();
        let unread = cursor.unread ^ toggle;
        if query != cursor.query || toggle {
            self.after.set(None);
        }
        cursor.change_filter(query, unread);
        let mut relative = 0;
        let filtered = match &self.source {
            Source::Authors { rows, .. } => {
                let rows = rows.borrow();
                let matches = cursor.matches(&rows, |chat| self.app.story_title(chat));
                relative = cursor.jump_to(&rows, &matches, self.after.get());
                if let Some(revision) = self.after.get() {
                    if matches
                        .get(cursor.first + relative)
                        .is_some_and(|&index| rows[index].added > revision)
                    {
                        self.after.set(None);
                    }
                }
                matches
            }
            Source::Choices(items) => {
                let q = cursor.query.trim().to_lowercase();
                items
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, name))| q.is_empty() || name.to_lowercase().contains(&q))
                    .map(|(i, _)| i)
                    .collect()
            }
        };
        drop(cursor);
        self.filtered.replace(filtered);
        self.refresh(h, relative);
    }

    fn row(&self, i: usize) -> Row {
        match &self.source {
            Source::Authors { rows, .. } => {
                let a = rows.borrow()[i];
                let detail = if a.unread > 0 {
                    let noun = if (11..=14).contains(&(a.unread % 100)) {
                        "новых"
                    } else {
                        match a.unread % 10 {
                            1 => "новая",
                            2..=4 => "новые",
                            _ => "новых",
                        }
                    };
                    if a.unread == a.total {
                        format!("{} {noun}", a.unread)
                    } else {
                        format!("{} {noun} из {}", a.unread, a.total)
                    }
                } else {
                    format!("Просмотрено · {}", a.total)
                };
                Row {
                    id: i + 100,
                    title: self.app.story_title(a.chat),
                    detail,
                    unread: a.unread > 0,
                }
            }
            Source::Choices(items) => Row {
                id: items[i].0,
                title: items[i].1.clone(),
                detail: String::new(),
                unread: false,
            },
        }
    }

    unsafe fn refresh(&self, h: HWND, selected: usize) {
        let list = GetDlgItem(h, LIST);
        let n = self.filtered.borrow().len();
        let range = self.cursor.borrow_mut().range(n);
        let unread = self.cursor.borrow().unread;
        let has_next = range.end < n;
        let load = !has_next && matches!(self.source, Source::Authors { done: false, .. });
        let caption = if n == 0 {
            if !self.cursor.borrow().query.trim().is_empty() {
                "Совпадений нет".into()
            } else if unread {
                "Новых историй нет".into()
            } else {
                "Нет доступных историй".into()
            }
        } else {
            format!(
                "{} · {}–{} из {n}",
                match self.source {
                    Source::Authors { .. } if unread => "Только новые",
                    Source::Authors { .. } => "Авторы",
                    _ => "Истории",
                },
                range.start + 1,
                range.end
            )
        };
        SetWindowTextW(GetDlgItem(h, STATUS), accounts::wide(&caption).as_ptr());
        if matches!(self.source, Source::Authors { .. }) {
            SetWindowTextW(
                GetDlgItem(h, FILTER),
                if unread {
                    w!("Все истории")
                } else {
                    w!("Только новые")
                },
            );
        }
        SetWindowTextW(
            GetDlgItem(h, NEXT),
            if load {
                w!("Загрузить ещё")
            } else {
                w!("Далее")
            },
        );
        EnableWindow(GetDlgItem(h, PREV), i32::from(range.start > 0));
        EnableWindow(GetDlgItem(h, NEXT), i32::from(has_next || load));
        EnableWindow(GetDlgItem(h, IDOK), i32::from(n > 0));
        let rows = self.filtered.borrow()[range]
            .iter()
            .map(|&i| self.row(i))
            .collect();
        self.visible.replace(rows);
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for r in self.visible.borrow().iter() {
            let label = if r.detail.is_empty() {
                r.title.clone()
            } else {
                format!("{} · {}", r.title, r.detail)
            };
            SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                accounts::wide(&label).as_ptr() as isize,
            );
        }
        if n > 0 {
            SendMessageW(list, LB_SETCURSEL, selected, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
    }
    unsafe fn page(&self, h: HWND, next: bool) {
        self.after.set(None);
        let n = self.filtered.borrow().len();
        let mut cursor = self.cursor.borrow_mut();
        let range = cursor.range(n);
        if next && range.end >= n {
            drop(cursor);
            if matches!(self.source, Source::Authors { done: false, .. }) {
                self.finish(h, LOAD);
            }
            return;
        }
        cursor.first = if next {
            range.end
        } else {
            range.start.saturating_sub(data::PAGE)
        };
        cursor.selected = None;
        drop(cursor);
        self.refresh(h, 0);
        SetFocus(GetDlgItem(h, LIST));
    }
    unsafe fn selected(&self, h: HWND) -> Option<usize> {
        let slot = SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0);
        let id = self.visible.borrow().get(usize::try_from(slot).ok()?)?.id;
        if let Source::Authors { rows, .. } = &self.source {
            let chat = rows.borrow().get(id.checked_sub(100)?)?.chat;
            self.cursor.borrow_mut().selected = Some(chat);
            return Some(OPEN);
        }
        Some(id)
    }
    unsafe fn finish(&self, h: HWND, action: usize) {
        let selected = self.selected(h);
        let choice = if action == OPEN {
            let Some(id) = selected else { return };
            id
        } else {
            action
        };
        self.result.set(choice);
        EndDialog(h, 1);
    }
    // TDLib can deliver a burst of author updates after the load request
    // completes. Rebuild once per batch and anchor selection by chat identity.
    unsafe fn sync(&self, h: HWND) {
        let next = {
            let mut s = self.app.story_state.borrow_mut();
            if s.picker != Some(h) {
                return;
            }
            s.refresh = false;
            let Source::Authors { archive, .. } = &self.source else {
                return;
            };
            s.catalog.list(*archive)
        };
        let Source::Authors { rows, .. } = &self.source else {
            return;
        };
        if *rows.borrow() == next {
            return;
        }
        self.selected(h);
        rows.replace(next);
        self.filter(h, false);
    }
    unsafe fn draw(&self, item: &DRAWITEMSTRUCT) {
        let slot = item.itemID as usize;
        let rows = self.visible.borrow();
        let Some(row) = rows.get(slot) else { return };
        let fonts = self.fonts.borrow();
        let Some((dpi, fonts)) = fonts.as_ref() else {
            return;
        };
        let area = item.rcItem;
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let g = Geo::from_pixels(width, height, *dpi);
        let dc = item.hDC;
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        // WM_PRINT can pass a DC already offset to the client origin.
        OffsetViewportOrgEx(dc, area.left, area.top, null_mut());
        let p = Pen {
            dc,
            g,
            fonts,
            underlay: None,
        };
        let t = view::theme();
        let selected = item.itemState & ODS_SELECTED != 0;
        p.fill(0, 0, g.w, g.h, t.field);
        if selected {
            p.pill(3, 1, g.w - 6, g.h - 2, 12, t.picked, t.field);
        }
        let detail = if row.detail.is_empty() {
            0
        } else {
            p.label_width(&row.detail, SMALL, g.h) + 16
        };
        p.text(
            12,
            0,
            g.w - 24 - detail,
            g.h,
            &row.title,
            if selected || row.unread { BOLD } else { SUB },
            t.ink,
            0,
        );
        if detail > 0 {
            p.text(
                g.w - 12 - detail,
                0,
                detail,
                g.h,
                &row.detail,
                SMALL,
                if row.unread { t.accent } else { t.secondary },
                DT_RIGHT,
            );
        }
        if item.itemState & ODS_FOCUS != 0 {
            let rect = g.rect(4, 2, g.w - 8, g.h - 4);
            DrawFocusRect(dc, &rect);
        }
        RestoreDC(dc, saved);
    }
}

unsafe extern "system" fn picker_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        (&*(lp as *const Picker)).init(h);
        return 0;
    }
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Picker;
    if p.is_null() {
        return 0;
    }
    let p = &*p;
    match msg {
        SYNC => p.sync(h),
        WM_SIZE => p.layout(h),
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                h,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            p.layout(h);
        }
        WM_DRAWITEM if wp == LIST as usize => p.draw(&*(lp as *const DRAWITEMSTRUCT)),
        WM_COMMAND => match (wp & 0xffff) as i32 {
            SEARCH if wp >> 16 == EN_CHANGE as usize => p.filter(h, false),
            LIST if wp >> 16 == LBN_SELCHANGE as usize => p.after.set(None),
            LIST if wp >> 16 == LBN_DBLCLK as usize => p.finish(h, OPEN),
            FILTER => p.filter(h, true),
            SOURCE => p.finish(h, SWITCH),
            PREV => p.page(h, false),
            NEXT => p.page(h, true),
            IDOK => p.finish(h, OPEN),
            IDCANCEL => p.finish(h, 0),
            _ => {}
        },
        WM_CLOSE => p.finish(h, 0),
        WM_NCDESTROY => {
            let mut s = p.app.story_state.borrow_mut();
            if s.picker == Some(h) {
                s.picker = None;
                s.refresh = false;
            }
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return 0;
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(h).max(96) as i32;
            m.ptMinTrackSize.x = scale(512, dpi);
            m.ptMinTrackSize.y = scale(300, dpi);
        }
        _ => return 0,
    }
    1
}

#[test]
fn hidden_story_picker_search_and_pages() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let app = create().unwrap();
        visual_system::set_text_scale(130);
        visual_system::refresh(1);
        let mut catalog = data::Catalog::default();
        for id in 1..=2048 {
            catalog.update(&Active {
                chat: id,
                order: 10000 - id,
                archive: false,
                max_read: if id % 2 == 0 { 0 } else { 1 },
                stories: vec![data::Info {
                    id: 1,
                    date: 1,
                    close_friends: false,
                    live: false,
                }],
            });
        }
        let rows = catalog.list(false);
        app.story_state.borrow_mut().catalog = catalog;
        let picker = Picker::new(
            &app,
            Source::Authors {
                rows: RefCell::new(rows),
                archive: false,
                done: false,
            },
            data::Cursor::default(),
            Some(2048),
        );
        let tpl = [
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            0,
        ];
        let h = CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            tpl.as_ptr().cast(),
            app.hwnd,
            Some(picker_proc),
            &picker as *const _ as isize,
        );
        assert!(!h.is_null());
        assert_eq!(IsWindowVisible(h), 0);
        let list = GetDlgItem(h, LIST);
        let count = || SendMessageW(list, LB_GETCOUNT, 0, 0);
        assert_eq!(count(), 64);
        assert_eq!(picker.after.get(), Some(2048));
        for id in 2049..=2050 {
            app.story_event(&json!({"@type":"updateChatActiveStories","active_stories":{
                "@type":"chatActiveStories","chat_id":id,"list":{"@type":"storyListMain"},"order":10000-id,
                "max_read_story_id":if id%2==0{0}else{1},"stories":[{"story_id":1}]
            }}));
        }
        let mut msg: MSG = std::mem::zeroed();
        assert_ne!(PeekMessageW(&mut msg, h, SYNC, SYNC, PM_REMOVE), 0);
        DispatchMessageW(&msg);
        assert_eq!(PeekMessageW(&mut msg, h, SYNC, SYNC, PM_REMOVE), 0);
        assert_eq!(picker.after.get(), None);
        assert_eq!(count(), 2);
        assert_eq!(picker.visible.borrow()[0].id, 2148);
        assert_eq!(picker.visible.borrow()[1].id, 2149);
        picker.page(h, false);
        assert_eq!(count(), 64);
        settings::test_window_snapshot(h, "groups-stories-130");
        visual_system::refresh(2);
        SendMessageW(h, WM_THEMECHANGED, 0, 0);
        settings::test_window_snapshot(h, "groups-stories-light-130");
        picker.page(h, true);
        assert_eq!(count(), 2);
        SetWindowTextW(GetDlgItem(h, SEARCH), w!("2049"));
        assert_eq!(count(), 1);
        assert_eq!(picker.visible.borrow()[0].id, 2148);
        picker.filter(h, true);
        assert_eq!(count(), 0);
        SetWindowTextW(GetDlgItem(h, SEARCH), w!("2050"));
        assert_eq!(count(), 1);
        assert_eq!(picker.visible.borrow()[0].id, 2149);
        DestroyWindow(h);
        DestroyWindow(app.hwnd);
        visual_system::set_text_scale(100);
        visual_system::refresh(1);
    }
}
