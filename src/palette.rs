//! Local-only native command palette. Entries carry typed actions, never shell
//! commands or message text. Selection is checked against the current account.
use super::*;
use crate::nav_data::{Key, View};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
const EDIT: i32 = 201;
const LIST: i32 = 202;
#[derive(Clone)]
enum Action {
    Local(crate::hotkey_data::Action),
    Shortcuts,
    Chat(i64),
    View(View),
    Route(String, View),
    Folder(i32),
    Settings(usize),
    Setting(usize, usize),
    Own,
    Download,
    Attach,
    Latest,
    Unread,
    Leave,
    Back,
    Forward,
    LabelEdit(i64),
    LabelFilter(crate::local_extras_data::Label),
    ReturnPoint(crate::resume_data::WorkPoint),
    SavePoint,
    ClearPoints,
    Transfers,
    WorkspaceSets,
    OfflineQueue,
}
struct Entry {
    title: String,
    detail: String,
    action: Action,
    label: Option<crate::local_extras_data::Label>,
}
use crate::visual_system::tone;
use windows_sys::Win32::UI::{
    Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE},
    Shell::RemoveWindowSubclass,
};

const STATUS: i32 = 203;
const EMPTY: i32 = 204;
const LIMIT: usize = 150;
const TEMPLATE: [u32; 6] = [
    WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN | DS_MODALFRAME as u32,
    0,
    0,
    0,
    0,
    0,
];

impl Entry {
    fn icon(&self) -> &'static str {
        use crate::hotkey_data::Action as K;
        match &self.action {
            Action::Local(K::SearchChats | K::SearchMessages | K::SearchGlobal) => "\u{e721}",
            Action::Local(K::Folders) | Action::Folder(_) | Action::WorkspaceSets => "\u{e8b7}",
            Action::Local(K::Contacts) => "\u{e716}",
            Action::Local(K::Emoji) => "\u{e899}",
            Action::Local(K::Refresh) => "\u{e72c}",
            Action::Local(K::Attach) | Action::Attach => "\u{e723}",
            Action::Local(K::TabNext) | Action::Forward => "\u{e72a}",
            Action::Local(K::TabPrev) | Action::Back => "\u{e72b}",
            Action::Local(K::ReadingFilter) | Action::LabelFilter(_) => "\u{e71c}",
            Action::Local(K::Topics) | Action::Chat(_) | Action::View(_) | Action::Route(..) => {
                "\u{e8bd}"
            }
            Action::Local(K::Article) | Action::LabelEdit(_) => "\u{e70f}",
            Action::Local(_) | Action::Shortcuts => "\u{e765}",
            Action::Own => "\u{e77b}",
            Action::Download | Action::Transfers => "\u{e896}",
            Action::Latest | Action::Unread => "\u{e74b}",
            Action::ReturnPoint(_) | Action::Leave => "\u{e81c}",
            Action::SavePoint => "\u{e74e}",
            Action::ClearPoints => "\u{e74d}",
            Action::OfflineQueue => "\u{e823}",
            Action::Setting(..) | Action::Settings(_) => "\u{e713}",
        }
    }

    fn columns(&self, settings_only: bool) -> (&str, &str) {
        if matches!(self.action, Action::Local(_)) {
            if let Some((category, key)) = self.detail.rsplit_once(" · ") {
                return (category, key);
            }
        }
        let detail = if settings_only {
            self.detail
                .strip_prefix("Настройки · ")
                .unwrap_or(&self.detail)
        } else {
            &self.detail
        };
        (detail, "")
    }

    fn name(&self) -> String {
        if self.detail.is_empty() {
            self.title.clone()
        } else {
            format!("{}  ·  {}", self.title, self.detail)
        }
    }
}

// Honor all query terms and stable entry order without sorting every loaded
// contact when only the first page can be shown. '#' searches local labels.
fn results(items: &[Entry], query: &str) -> (Vec<usize>, bool) {
    let label_query = query.trim_start().strip_prefix('#');
    let setting_query = std::cell::OnceCell::new();
    let raw = query;
    let query = crate::nav_data::PreparedQuery::new(label_query.unwrap_or(query));
    // Every labelled dialog shares one of the same three localized names.
    let labels = label_query.map(|term| {
        crate::local_extras_data::Label::ALL
            .map(|label| (label, crate::nav_data::score(label.title(), "", term)))
    });
    let mut scores = Vec::with_capacity((LIMIT * 2).min(items.len()));
    let mut more = false;
    for (i, e) in items.iter().enumerate() {
        let score = if let Some(labels) = &labels {
            let Some(label) = e.label else { continue };
            labels
                .iter()
                .find(|(kind, _)| *kind == label)
                .and_then(|(_, score)| *score)
        } else if query.empty() {
            Some(0)
        } else if let Action::Setting(_, id) = &e.action {
            setting_query
                .get_or_init(|| settings::SettingQuery::new(raw))
                .score(*id, &e.title, &e.detail)
        } else {
            query.score_folded(&e.title.to_lowercase(), &e.detail.to_lowercase())
        };
        let Some(score) = score else { continue };
        scores.push((std::cmp::Reverse(score), i));
        if query.empty() && scores.len() > LIMIT {
            break;
        }
        // A broad query should not allocate another vector the size of the
        // account. Once a row missed this top 150, it cannot re-enter later.
        if scores.len() == LIMIT * 2 {
            scores.select_nth_unstable(LIMIT);
            scores.truncate(LIMIT);
            more = true;
        }
    }
    if scores.len() > LIMIT {
        scores.select_nth_unstable(LIMIT);
        scores.truncate(LIMIT);
        more = true;
    }
    if !query.empty() {
        scores.sort_unstable();
    }
    (scores.into_iter().map(|(_, i)| i).collect(), more)
}

struct Layout {
    g: Geo,
    field_h: i32,
    row_h: i32,
    list_y: i32,
    list_h: i32,
    footer: i32,
    button_w: i32,
    button_h: i32,
}
impl Layout {
    fn new(g: Geo) -> Self {
        let percent = i32::from(visual_system::text_scale());
        let extra = ((percent - 100).max(0) * 10 + 15) / 30;
        let field_h = 36 + extra;
        let row_h = if visual_system::compact_density() {
            40
        } else {
            44
        } + extra;
        let button_h = 32 + extra / 2;
        let button_w = (94 + extra).min((g.w - 32) / 2).max(1);
        let list_y = 12 + field_h + 10;
        let footer = g.h - 12 - button_h;
        let list_h = (footer - list_y - 10).max(1);
        Self {
            g,
            field_h,
            row_h,
            list_y,
            list_h,
            footer,
            button_w,
            button_h,
        }
    }

    fn status_width(&self) -> i32 {
        (self.g.w - 2 * self.button_w - 46).max(0)
    }

    unsafe fn place(&self, h: HWND, id: i32, x: i32, y: i32, w: i32, height: i32) {
        let r = self.g.rect(x, y, w.max(1), height.max(1));
        MoveWindow(
            GetDlgItem(h, id),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            1,
        );
    }
}

struct Dialog<'a> {
    app: &'a App,
    profile: &'a str,
    settings_only: bool,
    items: &'a [Entry],
    guarded: Vec<&'a Action>,
    query: &'a str,
    visible: RefCell<Vec<usize>>,
    selected: Cell<Option<usize>>,
    hot: Cell<Option<usize>>,
    fonts: RefCell<Option<(i32, Fonts)>>,
}

impl<'a> Dialog<'a> {
    fn new(
        app: &'a App,
        profile: &'a str,
        items: &'a [Entry],
        query: &'a str,
        settings_only: bool,
    ) -> Self {
        Self {
            app,
            profile,
            settings_only,
            items,
            guarded: items
                .iter()
                .filter(|e| e.label.is_some() || matches!(e.action, Action::ReturnPoint(_)))
                .map(|e| &e.action)
                .collect(),
            query,
            visible: RefCell::default(),
            selected: Cell::default(),
            hot: Cell::default(),
            fonts: RefCell::default(),
        }
    }

    fn valid(&self) -> bool {
        let app = self.app;
        if app.locked.get() {
            return false;
        }
        if self.settings_only {
            return app.panel.open();
        }
        if !app
            .session
            .try_borrow()
            .is_ok_and(|s| s.as_ref().is_some_and(|p| p.profile.id == self.profile))
        {
            return false;
        }
        let Ok(m) = app.model.try_borrow() else {
            return false;
        };
        !m.stream
            && m.ready
            && self.guarded.iter().all(|&action| match action {
                Action::Chat(chat) => app.local_extras_allowed(&m, *chat),
                Action::ReturnPoint(p) => app
                    .resume
                    .try_borrow()
                    .is_ok_and(|r| r.dev_archive.policy.allowed(p.view.key.chat)),
                _ => true,
            })
    }

    unsafe fn filter(&self, h: HWND) {
        let list = GetDlgItem(h, LIST);
        if list.is_null() {
            return;
        }
        let (rows, more) = results(self.items, &get_text(GetDlgItem(h, EDIT)));
        self.hot.set(None);
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        let mut visible = Vec::with_capacity(rows.len());
        for i in rows {
            // LBS_HASSTRINGS keeps full labels available to native MSAA even
            // when the two visible lines need an ellipsis.
            let name = wide(&self.items[i].name());
            if SendMessageW(list, LB_ADDSTRING, 0, name.as_ptr() as isize) < 0 {
                break;
            }
            visible.push(i);
        }
        let count = visible.len();
        self.visible.replace(visible);
        if count > 0 {
            SendMessageW(list, LB_SETCURSEL, 0, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        ShowWindow(list, if count > 0 { SW_SHOWNA } else { SW_HIDE });
        ShowWindow(
            GetDlgItem(h, EMPTY),
            if count == 0 { SW_SHOWNA } else { SW_HIDE },
        );
        let status = if count == 0 {
            String::new()
        } else if more {
            format!("Первые {count}")
        } else {
            format!("Найдено {count}")
        };
        SetDlgItemTextW(h, STATUS, wide(&status).as_ptr());
        EnableWindow(GetDlgItem(h, IDOK), i32::from(count > 0));
        InvalidateRect(list, null(), 1);
        InvalidateRect(h, null(), 0);
    }

    unsafe fn accept(&self, h: HWND) {
        let index = SendDlgItemMessageW(h, LIST, LB_GETCURSEL, 0, 0);
        if index >= 0 && self.valid() {
            let entry = self.visible.borrow().get(index as usize).copied();
            if let Some(entry) = entry {
                self.selected.set(Some(entry));
                EndDialog(h, IDOK as isize);
            }
        }
    }

    unsafe fn hover(&self, list: HWND, next: Option<usize>) {
        let old = self.hot.replace(next);
        if old == next {
            return;
        }
        for index in [old, next].into_iter().flatten() {
            let mut r: RECT = zeroed();
            if SendMessageW(list, LB_GETITEMRECT, index, &mut r as *mut _ as isize) >= 0 {
                InvalidateRect(list, &r, 0);
            }
        }
    }

    unsafe fn bounds(&self, h: HWND) -> Layout {
        let r = client(h);
        Layout::new(Geo::from_pixels(
            r.right,
            r.bottom,
            GetDpiForWindow(h).max(96) as i32,
        ))
    }

    unsafe fn layout(&self, h: HWND) {
        if GetDlgItem(h, LIST).is_null() {
            return;
        }
        let a = self.bounds(h);
        let g = a.g;
        if self
            .fonts
            .borrow()
            .as_ref()
            .is_none_or(|(dpi, _)| *dpi != g.dpi)
        {
            self.fonts.replace(Some((g.dpi, Fonts::new(g.dpi))));
        }
        let edit_h = (a.field_h + 4) / 2;
        a.place(h, EDIT, 46, 12 + (a.field_h - edit_h) / 2, g.w - 74, edit_h);
        a.place(h, LIST, 16, a.list_y + 4, g.w - 32, a.list_h - 8);
        SendDlgItemMessageW(h, LIST, LB_SETITEMHEIGHT, 0, g.s(a.row_h) as isize);
        a.place(h, EMPTY, 14, a.list_y, g.w - 28, a.list_h);
        a.place(
            h,
            IDCANCEL,
            g.w - 20 - 2 * a.button_w,
            a.footer,
            a.button_w,
            a.button_h,
        );
        a.place(
            h,
            IDOK,
            g.w - 12 - a.button_w,
            a.footer,
            a.button_w,
            a.button_h,
        );
        let status = a.status_width();
        a.place(h, STATUS, 16, a.footer, status, a.button_h);
        ShowWindow(
            GetDlgItem(h, STATUS),
            if status >= 120 { SW_SHOWNA } else { SW_HIDE },
        );
        InvalidateRect(h, null(), 0);
    }

    unsafe fn init(&self, h: HWND) -> Option<HWND> {
        SetWindowTextW(
            h,
            if self.settings_only {
                w!("Поиск настройки")
            } else {
                w!("Палитра действий")
            },
        );
        let child = |class, id: i32, style: u32, text: *const u16| {
            let control = CreateWindowExW(
                0,
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                1,
                1,
                h,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            (!control.is_null()).then_some(control)
        };
        let edit = child(
            w!("EDIT"),
            EDIT,
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            wide(self.query).as_ptr(),
        )?;
        let list = child(
            w!("LISTBOX"),
            LIST,
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32,
            null(),
        )?;
        const SS_CENTERIMAGE: u32 = 0x200;
        const SS_NOPREFIX: u32 = 0x80;
        const SS_CENTER: u32 = 1;
        child(
            w!("STATIC"),
            EMPTY,
            SS_CENTERIMAGE | SS_CENTER | SS_NOPREFIX,
            w!("Совпадений нет"),
        )?;
        child(w!("STATIC"), STATUS, SS_CENTERIMAGE | SS_NOPREFIX, null())?;
        child(w!("BUTTON"), IDCANCEL, WS_TABSTOP, w!("Отмена"))?;
        child(
            w!("BUTTON"),
            IDOK,
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            w!("Открыть"),
        )?;
        let cue = if self.settings_only {
            w!("Раздел или настройка")
        } else {
            w!("Чат, действие или папка")
        };
        SendMessageW(edit, EM_SETCUEBANNER, 1, cue as isize);
        SendMessageW(edit, EM_SETLIMITTEXT, 200, 0);
        SendMessageW(edit, EM_SETMARGINS, 3, 0);
        if SetWindowSubclass(edit, Some(edit_proc), 1, cue as usize) == 0
            || SetWindowSubclass(list, Some(list_proc), 1, 0) == 0
        {
            return None;
        }
        accessibility::name_native(
            edit,
            if self.settings_only {
                w!("Поиск настройки")
            } else {
                w!("Поиск чатов и действий")
            },
        );
        accessibility::name_native(list, w!("Результаты поиска"));
        let dpi = GetDpiForWindow(h).max(96);
        let s = |v| scale(v, dpi as i32);
        let large = visual_system::text_scale() > 110;
        let a = Layout::new(Geo::from_pixels(0, 0, dpi as i32));
        let height = a.list_y + 8 + a.row_h * 6 + 10 + a.button_h + 12;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: s(if large { 568 } else { 504 }),
            bottom: s(height),
        };
        AdjustWindowRectExForDpi(
            &mut r,
            GetWindowLongPtrW(h, GWL_STYLE) as u32,
            0,
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            dpi,
        );
        let rect = owner_popup(self.app.hwnd, r.right - r.left, r.bottom - r.top);
        SetWindowPos(
            h,
            null_mut(),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        visual_system::dialog_theme(h);
        self.layout(h);
        self.filter(h);
        Some(edit)
    }

    unsafe fn paint(&self, h: HWND, dc: HDC, area: RECT) {
        let a = self.bounds(h);
        let g = a.g;
        let fonts = self.fonts.borrow();
        let Some((_, fonts)) = fonts.as_ref() else {
            return;
        };
        paint_buffered(dc, area, |dc| {
            let p = Pen {
                dc,
                g,
                fonts,
                underlay: None,
            };
            p.fill(0, 0, g.w, g.h, tone::BASE);
            let focused = GetFocus() == GetDlgItem(h, EDIT);
            let edge = if focused { tone::ACCENT } else { tone::FIELD };
            outlined_field(
                dc,
                g.rect(12, 12, g.w - 24, a.field_h),
                g.s(a.field_h / 2),
                edge,
                if focused { g.s(1) } else { 0 },
            );
            p.text(
                21,
                12,
                22,
                a.field_h,
                "\u{e721}",
                TINY_ICON,
                if focused { tone::ACCENT } else { tone::SOFT },
                DT_CENTER,
            );
            if !self.visible.borrow().is_empty() {
                p.pill(
                    12,
                    a.list_y,
                    g.w - 24,
                    a.list_h,
                    12,
                    tone::FIELD,
                    tone::BASE,
                );
            }
        });
    }

    unsafe fn draw(&self, item: &DRAWITEMSTRUCT) {
        let slot = item.itemID as usize;
        let Some(index) = self.visible.borrow().get(slot).copied() else {
            return;
        };
        let Some(entry) = self.items.get(index) else {
            return;
        };
        let fonts = self.fonts.borrow();
        let Some((dpi, fonts)) = fonts.as_ref() else {
            return;
        };
        let r = item.rcItem;
        let dc = item.hDC;
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        let g = Geo::from_pixels(r.right - r.left, r.bottom - r.top, *dpi);
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        SetDCBrushColor(dc, rgb(tone::FIELD));
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        OffsetViewportOrgEx(dc, r.left, r.top, null_mut());
        SetBkMode(dc, TRANSPARENT as i32);
        let p = Pen {
            dc,
            g,
            fonts,
            underlay: None,
        };
        let selected = item.itemState & ODS_SELECTED != 0;
        let focused = item.itemState & ODS_FOCUS != 0;
        let hovered = self.hot.get() == Some(slot);
        if selected || hovered || focused {
            let bg = if selected { tone::PICKED } else { tone::HOVER };
            p.pill(0, 1, g.w - 2, g.h - 2, 9, bg, tone::FIELD);
            if selected || focused {
                p.pill(2, g.h / 2 - 8, 3, 16, 1, tone::ACCENT, bg);
            }
        }
        let left = if g.w >= 238 { 36 } else { 10 };
        if left > 10 {
            p.text(
                8,
                0,
                22,
                g.h,
                entry.icon(),
                TINY_ICON,
                if selected { tone::ACCENT } else { tone::SOFT },
                DT_CENTER,
            );
        }
        let right = g.w - 13;
        let (detail, hint) = entry.columns(self.settings_only);
        let hint_w = if hint.is_empty() {
            0
        } else {
            p.label_width(hint, SMALL, g.h) + 2
        };
        let narrow = hint_w > 0 && right - left - hint_w < 148;
        let second_h = (g.h - 4) / 2;
        let first_h = g.h - 4 - second_h;
        let title_right = if narrow || hint_w == 0 {
            right
        } else {
            right - hint_w - 12
        };
        let detail_right = if hint_w == 0 {
            right
        } else {
            right - hint_w - 12
        };
        p.text(
            left,
            2,
            title_right - left,
            first_h,
            &entry.title,
            BOLD,
            tone::INK,
            DT_LEFT,
        );
        let accent = if selected {
            tone::ACCENT
        } else {
            tone::SECONDARY
        };
        let detail_y = 2 + first_h;
        if detail_right - left >= 60 || !narrow {
            p.text(
                left,
                detail_y,
                detail_right - left,
                second_h,
                detail,
                SMALL,
                tone::SOFT,
                DT_LEFT,
            );
        }
        if hint_w > 0 {
            let w = hint_w.min(right - left);
            let (y, h) = if narrow {
                (detail_y, second_h)
            } else {
                (0, g.h)
            };
            p.text(right - w, y, w, h, hint, SMALL, accent, DT_RIGHT);
        }
        RestoreDC(dc, saved);
    }
}

unsafe extern "system" fn edit_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    cue: usize,
) -> LRESULT {
    let parent = GetParent(h);
    let list = GetDlgItem(parent, LIST);
    let key = wp as u16;
    let jump = matches!(key, VK_HOME | VK_END) && GetKeyState(VK_CONTROL as i32) < 0;
    let navigation = matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) || jump;
    if msg == WM_GETDLGCODE && (navigation || matches!(key, VK_RETURN | VK_ESCAPE)) {
        return DLGC_WANTALLKEYS as isize;
    }
    if msg == WM_KEYDOWN {
        if navigation {
            let count = SendMessageW(list, LB_GETCOUNT, 0, 0);
            if count > 0 {
                let current = SendMessageW(list, LB_GETCURSEL, 0, 0);
                let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0).max(1);
                let page = (client(list).bottom as isize / height).max(1);
                let next = match key {
                    VK_UP => current - 1,
                    VK_DOWN => current + 1,
                    VK_PRIOR => current - page,
                    VK_NEXT => current + page,
                    VK_HOME => 0,
                    _ => count - 1,
                }
                .clamp(0, count - 1);
                SendMessageW(list, LB_SETCURSEL, next as usize, 0);
            }
            return 0;
        }
        if matches!(key, VK_RETURN | VK_ESCAPE) {
            let command = if key == VK_RETURN { IDOK } else { IDCANCEL };
            PostMessageW(parent, WM_COMMAND, command as usize, 0);
            return 0;
        }
    }
    if msg == WM_MOUSEWHEEL {
        return SendMessageW(list, msg, wp, lp);
    }
    if msg == WM_CHAR && matches!(key, VK_RETURN | VK_ESCAPE) {
        return 0;
    }
    if msg == WM_NCDESTROY {
        accessibility::clear_native(h);
        RemoveWindowSubclass(h, Some(edit_proc), id);
    }
    let result = DefSubclassProc(h, msg, wp, lp);
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
        InvalidateRect(parent, null(), 0);
    }
    // The EDIT control still owns typing, selection, caret and composition.
    // Replace the pale system cue with the theme's secondary text color.
    if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && GetWindowTextLengthW(h) == 0 {
        let own = msg == WM_PAINT && wp == 0;
        let dc = if own { GetDC(h) } else { wp as HDC };
        if !dc.is_null() {
            if own {
                HideCaret(h);
            }
            let saved = SaveDC(dc);
            let mut r = client(h);
            SetDCBrushColor(dc, rgb(tone::FIELD));
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
            SetTextColor(dc, rgb(tone::SOFT));
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, SendMessageW(h, WM_GETFONT, 0, 0) as HFONT);
            DrawTextW(
                dc,
                cue as *const u16,
                -1,
                &mut r,
                DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            RestoreDC(dc, saved);
            if own {
                ShowCaret(h);
                ReleaseDC(h, dc);
            }
        }
    }
    result
}

unsafe extern "system" fn list_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let parent = GetParent(h);
    if let Some(dialog) = (GetWindowLongPtrW(parent, GWLP_USERDATA) as *const Dialog).as_ref() {
        match msg {
            WM_MOUSEMOVE => {
                let hit = SendMessageW(h, LB_ITEMFROMPOINT, 0, lp);
                let index = (hit & 0xffff) as usize;
                let mut bounds: RECT = zeroed();
                let y = (lp >> 16) as i16 as i32;
                let visible = hit >> 16 == 0
                    && index < dialog.visible.borrow().len()
                    && SendMessageW(h, LB_GETITEMRECT, index, &mut bounds as *mut _ as isize) >= 0
                    && (bounds.top..bounds.bottom).contains(&y);
                if visible && dialog.hot.get().is_none() {
                    let mut event = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut event);
                }
                dialog.hover(h, visible.then_some(index));
            }
            WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | LB_SETCURSEL => {
                dialog.hover(h, None)
            }
            _ => {}
        }
    }
    if msg == WM_NCDESTROY {
        accessibility::clear_native(h);
        RemoveWindowSubclass(h, Some(list_proc), id);
    }
    DefSubclassProc(h, msg, wp, lp)
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        let d = &*(lp as *const Dialog);
        let Some(edit) = d.init(h) else {
            EndDialog(h, -1);
            return 1;
        };
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        if SetTimer(h, 1, 100, None) == 0 {
            EndDialog(h, -1);
            return 1;
        }
        SetFocus(edit);
        SendMessageW(edit, EM_SETSEL, 0, -1);
        return 0;
    }
    let Some(d) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return 0;
    };
    match msg {
        WM_TIMER if wp == 1 => {
            if !d.valid() {
                EndDialog(h, IDCANCEL as isize);
            }
        }
        WM_ERASEBKGND => {}
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            d.paint(h, dc, ps.rcPaint);
            EndPaint(h, &ps);
        }
        WM_PRINTCLIENT => d.paint(h, wp as HDC, client(h)),
        WM_DRAWITEM if wp == LIST as usize && lp != 0 => d.draw(&*(lp as *const DRAWITEMSTRUCT)),
        WM_SIZE if wp != SIZE_MINIMIZED as usize => d.layout(h),
        WM_GETMINMAXINFO => {
            let limits = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(h).max(96) as i32;
            limits.ptMinTrackSize.x = scale(280, dpi);
            limits.ptMinTrackSize.y = scale(248, dpi);
        }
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
            d.layout(h);
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let code = (wp >> 16) as u32;
            match id {
                EDIT if code == EN_CHANGE => d.filter(h),
                LIST if code == LBN_DBLCLK as u32 => d.accept(h),
                IDOK => d.accept(h),
                IDCANCEL => {
                    EndDialog(h, IDCANCEL as isize);
                }
                _ => return 0,
            }
        }
        WM_CLOSE => {
            EndDialog(h, IDCANCEL as isize);
        }
        WM_NCDESTROY => {
            KillTimer(h, 1);
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return 0;
        }
        _ => return 0,
    }
    1
}

unsafe fn choose(
    app: &App,
    profile: &str,
    items: &[Entry],
    query: &str,
    settings_only: bool,
) -> Option<usize> {
    let d = Dialog::new(app, profile, items, query, settings_only);
    DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        TEMPLATE.as_ptr().cast(),
        app.hwnd,
        Some(procedure),
        &d as *const _ as isize,
    );
    d.selected.get()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hotkey_data::Action as K, local_extras_data::Label};

    fn entries() -> Vec<Entry> {
        [
            (
                "Поиск чатов",
                "Действие · Ctrl+K",
                Action::Local(K::SearchChats),
            ),
            (
                "Поиск в переписке",
                "Действие · Ctrl+F",
                Action::Local(K::SearchMessages),
            ),
            (
                "Глобальный поиск сообщений",
                "Действие · Ctrl+Shift+F",
                Action::Local(K::SearchGlobal),
            ),
            ("Проект «Маяк»", "Диалог · метка: Проект", Action::Chat(1)),
            ("Работа", "Папка", Action::Folder(2)),
            (
                "Профиль Telegram",
                "Настройки · Аккаунты · Имя, фото, описание и приватность",
                Action::Setting(1, 109),
            ),
            ("К первому непрочитанному", "История", Action::Unread),
            (
                "Загрузки и сохранения",
                "Менеджер передач",
                Action::Transfers,
            ),
            (
                "Шаблоны текста",
                "Действие · Ctrl+Alt+Shift+S",
                Action::Local(K::Snippets),
            ),
        ]
        .into_iter()
        .map(|(title, detail, action)| Entry {
            title: title.into(),
            detail: detail.into(),
            label: matches!(action, Action::Chat(_)).then_some(Label::Project),
            action,
        })
        .collect()
    }

    #[test]
    fn query_keeps_labels_shortcuts_and_top_ranked_results() {
        let mut rows = entries();
        assert_eq!(results(&rows, " #про").0, vec![3]);
        assert_eq!(results(&rows, "поиск CTRL+Shift+F").0, vec![2]);
        assert_eq!(results(&rows, "Фото проф").0, vec![5]);
        assert_eq!(rows[2].columns(false), ("Действие", "Ctrl+Shift+F"));
        assert_eq!(
            rows[5].columns(true),
            ("Аккаунты · Имя, фото, описание и приватность", "")
        );
        for i in 0..600 {
            rows.push(Entry {
                title: format!("Тема {i}"),
                detail: "поиск".into(),
                action: Action::Chat(100 + i),
                label: None,
            });
        }
        rows.push(Entry {
            title: "Поиск".into(),
            detail: "Внутри диалога".into(),
            action: Action::Chat(500),
            label: None,
        });
        let (top, more) = results(&rows, "поиск");
        assert!(more && top.len() == LIMIT);
        assert_eq!(&top[..4], &[rows.len() - 1, 0, 1, 2]);
        assert_eq!(results(&rows, "").0, (0..LIMIT).collect::<Vec<_>>());
    }

    #[test]
    fn native_palette_frames() {
        unsafe {
            let _apartment = accessibility::Apartment::new();
            let _graphics = rich_layout::ThreadGraphics;
            let app = create().unwrap();
            let old = visual_system::text_scale();
            let rows = entries();
            for (name, theme, percent) in [
                ("Hadal-Palette-Dark", 1, 100),
                ("Hadal-Palette-Light-130", 2, 130),
            ] {
                visual_system::set_text_scale(percent);
                visual_system::refresh(theme);
                let d = Dialog::new(&app, "", &rows, "", false);
                let h = CreateDialogIndirectParamW(
                    GetModuleHandleW(null()),
                    TEMPLATE.as_ptr().cast(),
                    app.hwnd,
                    Some(procedure),
                    &d as *const _ as isize,
                );
                assert!(!h.is_null());
                assert_eq!(IsWindowVisible(h), 0);
                let list = GetDlgItem(h, LIST);
                let edit = GetDlgItem(h, EDIT);
                let selection = || SendMessageW(list, LB_GETCURSEL, 0, 0);
                let key = |key: u16| SendMessageW(edit, WM_KEYDOWN, key as usize, 0);
                assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), rows.len() as isize);
                let length = SendMessageW(list, LB_GETTEXTLEN, 2, 0);
                assert!(length > 0);
                let mut native = vec![0u16; length as usize + 1];
                let n = SendMessageW(list, LB_GETTEXT, 2, native.as_mut_ptr() as isize);
                assert_eq!(n as usize, native.len() - 1);
                assert_eq!(
                    String::from_utf16_lossy(&native[..n as usize]),
                    rows[2].name()
                );
                key(VK_DOWN);
                assert_eq!(selection(), 1);
                key(VK_NEXT);
                assert!(selection() > 1);
                key(VK_PRIOR);
                assert!(selection() <= 1);
                if percent == 130 {
                    let dpi = GetDpiForWindow(h).max(96) as i32;
                    SetWindowPos(
                        h,
                        null_mut(),
                        0,
                        0,
                        scale(348, dpi),
                        scale(440, dpi),
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
                    );
                }
                d.hover(list, Some(3));
                settings::test_window_snapshot(h, name);
                SetWindowTextW(edit, w!("Ничего похожего"));
                assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 0);
                assert_eq!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                assert_eq!(d.hot.get(), None);
                SetWindowTextW(edit, w!("#Проект"));
                assert_eq!(d.visible.borrow().as_slice(), &[3]);
                assert_eq!(selection(), 0);
                assert_ne!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                assert_ne!(DestroyWindow(h), 0);
            }
            DestroyWindow(app.hwnd);
            visual_system::set_text_scale(old);
            visual_system::refresh(1);
        }
    }
}
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |v| v.as_secs().min(i64::MAX as u64) as i64)
}
impl App {
    pub(crate) unsafe fn settings_palette(&self) {
        if self.busy.get() || self.locked.get() || !self.panel.open() {
            return;
        }
        let sections = settings::SECTION_ORDER.into_iter().map(|tab| Entry {
            title: settings::section(tab).1.into(),
            detail: "Раздел настроек".into(),
            action: Action::Setting(tab, tab),
            label: None,
        });
        let items = sections
            .chain(self.settings_search_entries().into_iter().map(|(tab, id, title, detail)| Entry {
                title,
                detail,
                action: Action::Setting(tab, id),
                label: None,
            }))
            .collect::<Vec<_>>();
        let profile = self.profile().map(|p| p.id).unwrap_or_default();
        self.busy.set(true);
        let picked = choose(self, &profile, &items, "", true);
        self.busy.set(self.locked.get());
        if self.locked.get()
            || !self.panel.open()
            || self.profile().map(|p| p.id).unwrap_or_default() != profile
        {
            return;
        }
        if let Some(Action::Setting(tab, id)) =
            picked.and_then(|i| items.get(i)).map(|e| e.action.clone())
        {
            self.settings_jump(tab, id);
        }
    }
    fn palette_route_valid(&self, handle: &str, v: View) -> bool {
        let Some(profile) = self.profile() else {
            return false;
        };
        let m = self.model.borrow();
        let Some(&idx) = m.ids.get(&v.key.chat) else {
            return false;
        };
        if m.stream || m.chats[idx].private || !m.ready {
            return false;
        }
        let state = self.mcp_scope.borrow();
        let t = now();
        state.profile == profile.id
            && state.store.as_ref().is_some_and(|s| {
                t >= s.clock
                    && s.grants.iter().any(|r| {
                        r.handle == handle
                            && r.chat == v.key.chat
                            && r.topic == v.key.topic
                            && t < r.until
                    })
            })
    }
    pub unsafe fn command_palette(&self, query: &str) {
        if self.busy.get() || self.locked.get() || self.picker_open() {
            return;
        }
        self.local_extras_load();
        let Some(profile) = self.profile() else {
            return;
        };
        let m = self.model.borrow();
        if !m.ready || m.stream || m.selected().is_some_and(|c| c.private) {
            return;
        }
        let labels = m
            .chats
            .iter()
            .filter_map(|c| {
                let chat = c.real.as_ref()?.id;
                Some((chat, self.local_extra_row(&m, chat)?.label?))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut items = vec![];
        let mut add = |title: &str, detail: &str, action: Action| {
            let label = if let Action::Chat(id) = &action {
                labels.get(id).copied()
            } else {
                None
            };
            items.push(Entry {
                title: title.into(),
                detail: detail.into(),
                action,
                label,
            });
        };
        for tab in settings::SECTION_ORDER {
            add(settings::section(tab).1, "Настройки", Action::Settings(tab));
        }
        add("Мой профиль", "Telegram", Action::Own);
        for (tab, id, title, detail) in self.settings_search_entries() {
            add(&title, &detail, Action::Setting(tab, id));
        }
        use crate::hotkey_data::Action as K;
        if self.markdown_available() {
            add(
                crate::hotkey_data::spec(K::Article).label,
                &format!(
                    "Расширенное сообщение · {}",
                    self.shortcut_label(K::Article)
                ),
                Action::Local(K::Article),
            );
        }
        for spec in crate::hotkey_data::SPECS.iter().filter(|spec| {
            matches!(
                spec.action,
                K::SearchChats
                    | K::SearchMessages
                    | K::SearchGlobal
                    | K::Folders
                    | K::Topics
                    | K::Contacts
                    | K::ReadingFilter
                    | K::ReadingAux
                    | K::TabNext
                    | K::TabPrev
                    | K::Refresh
                    | K::PasteCode
                    | K::Snippets
                    | K::RestoreFailed
                    | K::Emoji
                    | K::Attach
            )
        }) {
            add(
                spec.label,
                &format!("Действие · {}", self.shortcut_label(spec.action)),
                Action::Local(spec.action),
            );
        }
        add(
            "Настроить сочетания",
            "Горячие клавиши · открыть редактор",
            Action::Shortcuts,
        );
        if !m.bot {
            add(
                "Рабочие наборы вкладок",
                "Сохранить или переключить рабочий контекст",
                Action::WorkspaceSets,
            );
            add(
                "Очередь офлайн-отправок",
                "Проверить и отправить явно",
                Action::OfflineQueue,
            );
        }

        if let Some(chat) = m
            .current_id()
            .filter(|&chat| self.local_extra_row(&m, chat).is_some())
        {
            add(
                "Изменить локальную метку",
                "Жду ответа / Проект / На потом",
                Action::LabelEdit(chat),
            );
        }
        for label in crate::local_extras_data::Label::ALL {
            add(
                &format!("Показать чаты: {}", label.title()),
                "Локальный фильтр",
                Action::LabelFilter(label),
            );
        }
        if m.selected().is_some() {
            add("К последнему сообщению", "История", Action::Latest);
            if crate::navigation::unread_boundary(&m).is_some_and(|(_, n)| n > 0) {
                add("К первому непрочитанному", "История", Action::Unread);
            }
            if self.history_leave_position(&m).is_some() {
                add("К месту ухода", "История", Action::Leave);
            }
        }
        if self.nav_can_back() {
            add("Назад", "Переходы", Action::Back);
        }
        if self.nav_can_forward() {
            add("Вперёд", "Переходы", Action::Forward);
        }
        for v in self.nav_recent_views() {
            if let Some(c) = m
                .ids
                .get(&v.key.chat)
                .and_then(|&i| m.chats.get(i))
                .filter(|c| !c.private)
            {
                let topic = if v.key.topic > 0 {
                    c.forum
                        .topics
                        .iter()
                        .find(|t| t.id == v.key.topic)
                        .map_or("Тема", |t| t.name.as_str())
                } else {
                    "Диалог"
                };
                add(
                    &c.name,
                    &format!("Недавний переход · {topic}"),
                    Action::View(v),
                );
            }
        }
        for c in m.chats.iter().filter(|c| !c.private) {
            if let Some(d) = &c.real {
                if !crate::secret_data::is_secret(d.id) {
                    let detail = labels.get(&d.id).copied().map_or_else(
                        || "Диалог".into(),
                        |label| format!("Диалог · метка: {}", label.title()),
                    );
                    add(&c.name, &detail, Action::Chat(d.id));
                }
            }
        }
        if !m.bot {
            for (id, title) in m.folders.choices() {
                add(&title, "Папка", Action::Folder(id));
            }
        }
        let routes = {
            let state = self.mcp_scope.borrow();
            let t = now();
            if state.profile == profile.id {
                state
                    .store
                    .as_ref()
                    .filter(|s| t >= s.clock)
                    .map(|s| {
                        s.grants
                            .iter()
                            .filter(|r| t < r.until)
                            .map(|r| {
                                (
                                    r.handle.clone(),
                                    r.alias.clone(),
                                    View::latest(Key {
                                        chat: r.chat,
                                        topic: r.topic,
                                    }),
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            } else {
                vec![]
            }
        };
        drop(m);
        if self
            .model
            .borrow()
            .current_id()
            .is_some_and(|id| self.work_point_allowed(id))
        {
            add(
                "Точки работы · сохранить текущую",
                "Локальная задача, место и черновик",
                Action::SavePoint,
            );
        }
        let points = self.resume.borrow().work_points.clone();
        if !points.is_empty() {
            add(
                "Точки работы · очистить",
                "Удалить точки, не черновики",
                Action::ClearPoints,
            );
        }
        for point in points {
            if self.work_point_allowed(point.view.key.chat) {
                let chat = {
                    let m = self.model.borrow();
                    m.ids
                        .get(&point.view.key.chat)
                        .and_then(|i| m.chats.get(*i))
                        .map(|c| c.name.clone())
                        .unwrap_or_default()
                };
                add(
                    &format!("Точки работы · {}", point.task),
                    &format!(
                        "{chat} · {} · {}",
                        date_ui::local_date_time(point.at),
                        if point.draft {
                            "черновик был сохранён"
                        } else {
                            "без черновика"
                        }
                    ),
                    Action::ReturnPoint(point),
                );
            }
        }
        for (handle, name, v) in routes {
            if self.palette_route_valid(&handle, v) {
                add(
                    &name,
                    "Разрешённый маршрут MCP · открыть чат",
                    Action::Route(handle, v),
                );
            }
        }
        if self.has_palette_last_download() {
            add(
                "Последний скачанный файл",
                "Файлы и сообщение",
                Action::Download,
            );
        }
        if self.recent_attachments_available() {
            add("Недавние вложения", "Добавить в черновик", Action::Attach);
        }
        add(
            "Загрузки и сохранения",
            "Менеджер передач",
            Action::Transfers,
        );
        self.busy.set(true);
        let picked = choose(self, &profile.id, &items, query, false);
        self.busy.set(self.locked.get());
        if self.locked.get()
            || self.profile().as_ref().map(|p| p.id.as_str()) != Some(profile.id.as_str())
            || self.model.borrow().stream
        {
            return;
        }
        let Some(action) = picked.and_then(|i| items.get(i)).map(|e| e.action.clone()) else {
            return;
        };
        if self.panel.open() {
            self.close_settings();
        }
        if self.contact_is_open() {
            self.contact_close();
        }
        match action {
            Action::Shortcuts => self.shortcut_settings(),
            Action::Local(action) => match action {
                K::Article => {
                    if self.markdown_available() {
                        self.open_markdown_editor()
                    }
                }
                K::SearchChats => {
                    SetFocus(self.search);
                    SendMessageW(self.search, EM_SETSEL, 0, -1);
                }
                K::SearchMessages => self.search_messages(false),
                K::SearchGlobal => self.search_messages(true),
                K::Folders => self.folder_menu(),
                K::Topics => {
                    if self.forum_active() {
                        self.show_topics(!self.nav.open.get());
                    }
                }
                K::Contacts => self.open_contacts(),
                K::ReadingFilter => self.reading_filter_menu(),
                K::ReadingAux => self.chat_tabs_menu(),
                K::TabNext => self.chat_tabs_cycle(false),
                K::TabPrev => self.chat_tabs_cycle(true),
                K::Refresh => {
                    let retry = self
                        .model
                        .borrow()
                        .selected()
                        .is_some_and(|c| c.retry.is_some());
                    if retry {
                        self.retry_page();
                        self.redraw()
                    } else {
                        self.refresh()
                    }
                }
                K::PasteCode => self.paste_as_code(),
                K::Snippets => self.snippet_menu(false),
                K::RestoreFailed => self.restore_failed(),
                K::Emoji => {
                    if self.show_editor() {
                        self.picker_toggle();
                    }
                }
                K::Attach => {
                    if self.show_editor() {
                        self.pick_file();
                    }
                }
                _ => {}
            },
            Action::Chat(chat) => {
                let valid = self
                    .model
                    .borrow()
                    .ids
                    .get(&chat)
                    .is_some_and(|&i| !self.model.borrow().chats[i].private);
                if valid {
                    self.jump(chat, 0, true);
                }
            }
            Action::View(v) => {
                self.nav_leave_current(true);
                self.nav_restore_view(v);
            }
            Action::Route(handle, v) => {
                if self.palette_route_valid(&handle, v) {
                    self.nav_leave_current(true);
                    self.nav_restore_view(v);
                }
            }
            Action::Folder(id) => self.switch_folder(id),
            Action::Settings(tab) => self.show_settings(tab),
            Action::Setting(tab, id) => self.settings_jump(tab, id),
            Action::Own => self.open_own_profile(),
            Action::Download => self.palette_last_download(),
            Action::Attach => self.recent_attachments(),
            Action::Latest => self.history_latest(true),
            Action::Unread => self.history_first_unread(),
            Action::Leave => self.history_leave(),
            Action::Back => self.nav_step(false),
            Action::Forward => self.nav_step(true),
            Action::LabelEdit(chat) => self.local_label_edit(chat),
            Action::LabelFilter(label) => self.command_palette(&format!("#{}", label.title())),
            Action::ReturnPoint(p) => self.open_work_point(p),
            Action::SavePoint => self.save_work_point(),
            Action::ClearPoints => self.remove_work_points(),
            Action::Transfers => self.transfer_manager(),
            Action::WorkspaceSets => self.workspace_sets_menu(),
            Action::OfflineQueue => self.offline_queue_menu(),
        }
    }
}
