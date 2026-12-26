//! Compact native search form. The ordinary query and typed filters feed the
//! original Search pipeline, so pagination/activation never have two sources.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE},
    UI::Controls::{
        InitCommonControlsEx, DTM_GETSYSTEMTIME, DTM_SETFORMATW, DTM_SETSYSTEMTIME, DTS_SHORTDATEFORMAT,
        DTS_SHOWNONE, GDT_NONE, GDT_VALID, ICC_DATE_CLASSES, INITCOMMONCONTROLSEX,
    },
};
const QUERY: i32 = 201;
const AUTHOR: i32 = 202;
const DATE: i32 = 203;
const MEDIA: i32 = 204;
const LITERAL: i32 = 205;
const QUERY_LABEL: i32 = 210;
const AUTHOR_LABEL: i32 = 211;
const DATE_LABEL: i32 = 212;
const MEDIA_LABEL: i32 = 213;
const STATUS: i32 = 215;
const TYPES: [(&str, &str); 9] = [
    ("Любые сообщения", ""),
    ("Фотографии", "фото"),
    ("Видео", "видео"),
    ("Файлы", "файл"),
    ("Ссылки", "ссылка"),
    ("Аудио", "аудио"),
    ("Голосовые", "голос"),
    ("Опросы", "опрос"),
    ("Закреплённые", "закреп"),
];
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Author {
    Any,
    Identity(i64),
    Remote(String),
}
pub(super) struct Filters {
    pub text: String,
    pub author: Author,
    pub day: Option<(u16, u16, u16)>,
    pub media: &'static str,
    pub literal: bool,
}
struct Form<'a> {
    app: &'a App,
    profile: String,
    chat: i64,
    topic: Value,
    global: bool,
    authors: Vec<(String, i64)>,
    result: RefCell<Option<Filters>>,
    font: Cell<HFONT>,
    brush: HBRUSH,
    field: HBRUSH,
}
fn wide(s: &str) -> Vec<u16> {
    accounts::wide(s)
}
impl Form<'_> {
    fn valid(&self) -> bool {
        !self.app.locked.get()
            && self.app.profile().is_some_and(|p| p.id == self.profile)
            && self
                .app
                .model
                .try_borrow()
                .is_ok_and(|m| m.ready && !m.bot && !m.stream && (self.global || m.current_id() == Some(self.chat)))
            && (self.global || self.app.current_topic_target() == self.topic)
    }
    unsafe fn control(&self, h: HWND, id: i32) -> HWND {
        GetDlgItem(h, id)
    }
    unsafe fn layout(&self, h: HWND, anchor: HWND) {
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let s = |v| scale(v, dpi);
        let face = (15 * i32::from(crate::visual_system::text_scale()) + 50) / 100;
        let font = CreateFontW(
            -s(face),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            gdi::text_face(),
        );
        let old = self.font.replace(font);
        let move_ = |id, x, y, w, hgt| {
            let c = self.control(h, id);
            if !c.is_null() {
                SendMessageW(c, WM_SETFONT, font as usize, 1);
                MoveWindow(c, s(x), s(y), s(w), s(hgt), 1);
            }
        };
        move_(QUERY_LABEL, 16, 10, 448, 24);
        move_(QUERY, 16, 36, 448, 30);
        move_(LITERAL, 16, 70, 448, 24);
        let shift = if self.global { 0 } else { 60 };
        if !self.global {
            move_(AUTHOR_LABEL, 16, 98, 448, 24);
            move_(AUTHOR, 16, 124, 448, 180);
        }
        move_(DATE_LABEL, 16, 98 + shift, 216, 24);
        move_(MEDIA_LABEL, 248, 98 + shift, 216, 24);
        move_(DATE, 16, 124 + shift, 216, 30);
        move_(MEDIA, 248, 124 + shift, 216, 210);
        move_(STATUS, 16, 164 + shift, 448, 52);
        move_(IDCANCEL, 242, 222 + shift, 106, 34);
        move_(IDOK, 358, 222 + shift, 106, 34);
        if !old.is_null() {
            DeleteObject(old);
        }
        let mut r = RECT { left: 0, top: 0, right: s(480), bottom: s(270 + shift) };
        AdjustWindowRectExForDpi(
            &mut r,
            GetWindowLongPtrW(h, GWL_STYLE) as u32,
            0,
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            dpi as u32,
        );
        let mut owner = zeroed();
        GetWindowRect(anchor, &mut owner);
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST), &mut monitor);
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        let work = monitor.rcWork;
        SetWindowPos(
            h,
            null_mut(),
            ((owner.left + owner.right - width) / 2).min(work.right - width).max(work.left),
            ((owner.top + owner.bottom - height) / 2).min(work.bottom - height).max(work.top),
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    unsafe fn init(&self, h: HWND) -> bool {
        SetWindowTextW(
            h,
            if self.global {
                w!("Поиск во всех чатах")
            } else {
                w!("Поиск в переписке")
            },
        );
        let dark = u32::from(crate::visual_system::wallpaper_allowed());
        DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&dark as *const u32).cast(), 4);
        let child = |class, id, text: &str, style: u32, ex| {
            let h = CreateWindowExW(
                ex,
                class,
                wide(text).as_ptr(),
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
            if !h.is_null() {
                crate::visual_system::native_theme(h);
            }
            h
        };
        let hint = if self.global {
            "Ищи по дате или типу даже без текста. Операторы — дата: и тип:."
        } else {
            "Для точного поиска укажи @имя или ID. Операторы — от:, дата: и тип:."
        };
        for (id, text) in
            [(QUERY_LABEL, "Текст сообщения"), (DATE_LABEL, "Дата"), (MEDIA_LABEL, "Тип сообщения"), (STATUS, hint)]
        {
            if child(w!("STATIC"), id, text, 0, 0).is_null() {
                return false;
            }
        }
        let q = child(w!("EDIT"), QUERY, "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE);
        if q.is_null() {
            return false;
        }
        SendMessageW(q, EM_SETLIMITTEXT, 512, 0);
        if child(w!("BUTTON"), LITERAL, "Искать буквально, без операторов", WS_TABSTOP | BS_AUTOCHECKBOX as u32, 0)
            .is_null()
        {
            return false;
        }
        if !self.global {
            if child(w!("STATIC"), AUTHOR_LABEL, "Автор · имя, @имя или ID", 0, 0).is_null() {
                return false;
            }
            let c = child(w!("COMBOBOX"), AUTHOR, "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWN as u32, 0);
            if c.is_null() {
                return false;
            }
            SendMessageW(c, CB_ADDSTRING, 0, w!("Все авторы") as isize);
            for (label, _) in &self.authors {
                SendMessageW(c, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
            }
            SendMessageW(c, CB_SETCURSEL, 0, 0);
            SendMessageW(c, CB_LIMITTEXT, 100, 0);
        }
        let date = child(w!("SysDateTimePick32"), DATE, "", WS_TABSTOP | DTS_SHORTDATEFORMAT | DTS_SHOWNONE, 0);
        if date.is_null() {
            return false;
        }
        SendMessageW(date, DTM_SETFORMATW, 0, w!("dd.MM.yyyy") as isize);
        SendMessageW(date, DTM_SETSYSTEMTIME, GDT_NONE as usize, 0);
        let media = child(w!("COMBOBOX"), MEDIA, "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0);
        if media.is_null() {
            return false;
        }
        for (title, _) in TYPES {
            SendMessageW(media, CB_ADDSTRING, 0, wide(title).as_ptr() as isize);
        }
        SendMessageW(media, CB_SETCURSEL, 0, 0);
        for (id, text, style) in [(IDOK, "Найти", BS_DEFPUSHBUTTON), (IDCANCEL, "Отмена", BS_PUSHBUTTON)]
        {
            if child(w!("BUTTON"), id, text, WS_TABSTOP | style as u32, 0).is_null() {
                return false;
            }
        }
        self.layout(h, self.app.hwnd);
        crate::visual_system::dialog_theme(h);
        SetFocus(q);
        SetTimer(h, 1, 100, None) != 0
    }
    unsafe fn accept(&self, h: HWND) {
        if !self.valid() {
            EndDialog(h, IDCANCEL as isize);
            return;
        }
        let text = get_text(self.control(h, QUERY));
        let mut day = zeroed::<SYSTEMTIME>();
        let day =
            if SendMessageW(self.control(h, DATE), DTM_GETSYSTEMTIME, 0, (&mut day as *mut SYSTEMTIME) as isize)
                == GDT_VALID as isize
            {
                let parts = (day.wYear, day.wMonth, day.wDay);
                if date(&format!("{:04}-{:02}-{:02}", parts.0, parts.1, parts.2)).is_none() {
                    SetWindowTextW(self.control(h, STATUS), w!("Эта дата вне диапазона поиска Telegram."));
                    return;
                }
                Some(parts)
            } else {
                None
            };
        let media =
            TYPES.get(SendMessageW(self.control(h, MEDIA), CB_GETCURSEL, 0, 0).max(0) as usize).map_or("", |x| x.1);
        let author = if self.global {
            Author::Any
        } else {
            let c = self.control(h, AUTHOR);
            let typed = get_text(c);
            let trimmed = typed.trim();
            if trimmed.is_empty() || trimmed == "Все авторы" {
                Author::Any
            } else if let Some((_, id)) = self.authors.iter().find(|(x, _)| x == trimmed) {
                Author::Identity(*id)
            } else {
                Author::Remote(trimmed.to_owned())
            }
        };
        if text.trim().is_empty() && day.is_none() && media.is_empty() && author == Author::Any {
            SetWindowTextW(self.control(h, STATUS), w!("Введи текст или выбери хотя бы один фильтр."));
            return;
        }
        let literal = SendMessageW(self.control(h, LITERAL), BM_GETCHECK, 0, 0) == 1;
        self.result.replace(Some(Filters { text, author, day, media, literal }));
        EndDialog(h, IDOK as isize);
    }
}
unsafe extern "system" fn procedure(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        if !(*(lp as *const Form)).init(h) {
            EndDialog(h, IDCANCEL as isize);
        }
        return 0;
    }
    let Some(f) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form).as_ref() else { return 0 };
    match msg {
        WM_TIMER if wp == 1 => {
            if !f.valid() {
                EndDialog(h, IDCANCEL as isize);
            }
            1
        }
        WM_COMMAND if (wp & 0xffff) as i32 == QUERY && wp >> 16 == EN_MAXTEXT as usize => {
            SetWindowTextW(f.control(h, STATUS), w!("Поисковый текст ограничен 512 знаками."));
            1
        }
        WM_COMMAND => {
            match (wp & 0xffff) as i32 {
                IDOK => f.accept(h),
                IDCANCEL => {
                    EndDialog(h, IDCANCEL as isize);
                }
                _ => return 0,
            }
            1
        }
        WM_CLOSE => {
            EndDialog(h, IDCANCEL as isize);
            1
        }
        WM_DPICHANGED => {
            f.layout(h, f.app.hwnd);
            1
        }
        WM_CTLCOLORDLG => f.brush as isize,
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let t = crate::view::theme();
            let field = matches!(msg, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX);
            let text = if GetDlgCtrlID(lp as HWND) == STATUS { t.secondary } else { t.ink };
            SetTextColor(wp as HDC, gdi::rgb(text));
            SetBkColor(wp as HDC, gdi::rgb(if field { t.field } else { t.base }));
            if field {
                f.field as isize
            } else {
                f.brush as isize
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            0
        }
        _ => 0,
    }
}
pub(super) unsafe fn choose(app: &App, global: bool) -> Option<Filters> {
    let profile = app.profile()?.id;
    let topic = app.current_topic_target();
    let (chat, authors) = {
        let m = app.model.borrow();
        let chat = m.current_id().unwrap_or(0);
        let mut authors = std::collections::BTreeMap::new();
        if !global {
            authors.insert(m.me, "Я".to_owned());
            if let Some(c) = m.selected() {
                if c.peer_user > 0 && c.peer_user != m.me {
                    authors.insert(c.peer_user, c.name.clone());
                }
                for row in c.recent.iter().rev() {
                    let msg = &row.data;
                    if msg.sender == 0 || msg.sender == m.me || authors.len() >= 200 {
                        continue;
                    }
                    let id = if Model::author_is_chat(msg) { -msg.sender.abs() } else { msg.sender.abs() };
                    authors.entry(id).or_insert_with(|| m.author(msg));
                }
            }
        }
        let mut rows = authors
            .into_iter()
            .filter(|(id, _)| *id != 0)
            .map(|(id, title)| (format!("{} · {}", title, id), id))
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| (r.1 != m.me, r.0.to_lowercase()));
        (chat, rows)
    };
    let init = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_DATE_CLASSES };
    if InitCommonControlsEx(&init) == 0 {
        return None;
    }
    let t = crate::view::theme();
    let f = Form {
        app,
        profile,
        chat,
        topic,
        global,
        authors,
        result: RefCell::default(),
        font: Cell::default(),
        brush: CreateSolidBrush(gdi::rgb(t.base)),
        field: CreateSolidBrush(gdi::rgb(t.field)),
    };
    let template = [WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME as u32, 0, 0, 0, 0, 0];
    DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        template.as_ptr().cast(),
        app.hwnd,
        Some(procedure),
        (&f as *const Form) as isize,
    );
    let valid = f.valid();
    if !f.font.get().is_null() {
        DeleteObject(f.font.get());
    }
    DeleteObject(f.brush);
    DeleteObject(f.field);
    if valid {
        f.result.take()
    } else {
        None
    }
}
