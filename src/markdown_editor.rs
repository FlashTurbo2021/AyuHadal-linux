//! RichEdit owns the Markdown source, selection, IME and native undo stack.
//! Only a deliberate action returns a draft. Sending belongs to the caller.
use crate::{
    accounts::wide,
    gdi, modal, privacy,
    rich_message::SOURCE_LIMIT,
    visual_system::{self as visual, tone},
};
use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    ops::Range,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows::Win32::UI::Controls::RichEdit as rich;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            LibraryLoader::{GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            RemoteDesktop::{
                WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
                NOTIFY_FOR_THIS_SESSION,
            },
        },
        UI::{
            Controls::*,
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
            Input::KeyboardAndMouse::{
                EnableWindow, GetFocus, GetKeyState, IsWindowEnabled, SetFocus, TrackMouseEvent,
                TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT,
                VK_TAB,
            },
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

pub(crate) struct ResultDraft {
    pub text: String,
    pub submit: bool,
}

const STYLE: u32 =
    WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CLIPCHILDREN;
const TEMPLATE: [u32; 6] = [STYLE, 0, 0, 0, 0, 0];
const FIELD: i32 = 201;
const TARGET: i32 = 202;
const COUNT: i32 = 203;
const STATUS: i32 = 204;
const PREVIEW: i32 = 205;
const DRAFT: i32 = 206;
const SUBMIT: i32 = 207;
const TITLE: i32 = 208;
const PREMIUM: i32 = 209;
const PREMIUM_HINT: &str = "Для публикации нужен Premium";
const FIRST_TOOL: i32 = 210;
const ACTIONS: [i32; 4] = [IDCANCEL, PREVIEW, DRAFT, SUBMIT];
const SCOPE_TIMER: usize = 0x4d44;
const SHORTCUT: u32 = WM_APP + 37;
const LIMIT_NOTICE: u32 = WM_APP + 38;
const OVERFLOW: &str = "Не хватает места. Сократи статью или выдели меньше текста.";

const STYLE_TIMER: usize = 0x4d45;
mod commands;
mod decorations;
mod tools;
use tools::{format_change, Tool, TOOLS};

/// All text and selection positions use RichEdit's single code unit per
/// paragraph. We expose LF to the parser and use CR when inserting text.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}
fn byte_at(text: &str, mut offset: usize) -> Option<usize> {
    for (i, c) in text.char_indices() {
        if offset == 0 {
            return Some(i);
        }
        offset = offset.checked_sub(c.len_utf16())?;
    }
    (offset == 0).then_some(text.len())
}

struct Change {
    replace: Range<usize>,
    insert: String,
    select: Range<usize>,
}

type PickMedia<'a> = dyn Fn(HWND) -> Result<Option<String>, String> + 'a;

unsafe fn length(field: HWND) -> usize {
    let query = rich::GETTEXTLENGTHEX {
        flags: rich::GTL_PRECISE | rich::GTL_NUMCHARS,
        codepage: 1200,
    };
    SendMessageW(
        field,
        rich::EM_GETTEXTLENGTHEX,
        (&query as *const _) as usize,
        0,
    )
    .max(0) as usize
}

unsafe fn read(field: HWND) -> Option<String> {
    let len = length(field);
    if len > SOURCE_LIMIT {
        return None;
    }
    let mut buf = vec![0u16; len + 1];
    let query = rich::GETTEXTEX {
        cb: (buf.len() * 2) as u32,
        flags: rich::GT_DEFAULT,
        codepage: 1200,
        ..Default::default()
    };
    let got = SendMessageW(
        field,
        rich::EM_GETTEXTEX,
        (&query as *const _) as usize,
        buf.as_mut_ptr() as isize,
    );
    if got != len as isize {
        return None;
    }
    for u in &mut buf[..len] {
        if *u == 13 {
            *u = 10;
        }
    }
    String::from_utf16(&buf[..len]).ok()
}

unsafe fn selection(field: HWND) -> Range<usize> {
    // At the maximum source length a caret can be beyond a 16-bit offset.
    let mut r = rich::CHARRANGE::default();
    SendMessageW(field, rich::EM_EXGETSEL, 0, (&mut r as *mut _) as isize);
    r.cpMin.max(0) as usize..r.cpMax.max(0) as usize
}
unsafe fn set_range(field: HWND, selection: Range<usize>) {
    let r = rich::CHARRANGE {
        cpMin: selection.start as i32,
        cpMax: selection.end as i32,
    };
    SendMessageW(field, rich::EM_EXSETSEL, 0, (&r as *const _) as isize);
}
unsafe fn select(field: HWND, r: Range<usize>) {
    set_range(field, r);
    SendMessageW(field, EM_SCROLLCARET, 0, 0);
}

use crate::editor_plain::stream_plain;

unsafe fn replace(field: HWND, change: Change) -> bool {
    SendMessageW(field, rich::EM_STOPGROUPTYPING, 0, 0);
    set_range(field, change.replace);
    let ok = if change.insert.starts_with('{') {
        stream_plain(field, &change.insert, true)
    } else {
        let insert = wide(&change.insert.replace('\n', "\r"));
        SendMessageW(field, EM_REPLACESEL, 1, insert.as_ptr() as isize);
        true
    };
    SendMessageW(field, rich::EM_STOPGROUPTYPING, 0, 0);
    if ok {
        select(field, change.select);
    }
    ok
}

pub(crate) unsafe fn run(
    app: &crate::App,
    initial: &str,
    editing: bool,
    destination: &str,
    media: &crate::article_media::Session,
) -> Option<ResultDraft> {
    if app.locked.get() {
        return None;
    }
    let profile = app.profile()?;
    let epoch = app.account_ui.session_epoch();
    let (chat, needs_premium) = {
        let m = app.model.try_borrow().ok()?;
        (m.current_id()?, !m.bot && !m.premium_users.contains(&m.me))
    };
    let topic = app.current_topic();
    let current = || {
        !app.locked.get()
            && !app.banner.session_locked.get()
            && !app.session_ending.get()
            && !app.account_ui.worker_failed.get()
            && app.account_ui.session_epoch() == epoch
            && app
                .session
                .try_borrow()
                .is_ok_and(|s| s.as_ref().is_some_and(|s| s.profile == profile))
            && app.model.try_borrow().is_ok_and(|m| {
                m.ready
                    && !m.stream
                    && m.current_id() == Some(chat)
                    && m.selected().is_some_and(|c| c.forum.active == topic)
            })
    };
    if !current() {
        return None;
    }
    #[cfg(test)]
    if crate::check::headless_popup_guard() {
        panic!("Unexpected Markdown editor");
    }
    let mut source = crate::fix_data::normalize_editor(initial);
    if source.contains('\0') || units(&source) > SOURCE_LIMIT {
        crate::config::wipe(&mut source);
        modal::notice(app.hwnd,"Не удалось открыть статью",
            "В исходном тексте есть недопустимый символ или превышен лимит длины. Исходный текст сохранён без изменений.");
        return None;
    }
    let preview = |text: &str| app.preview_markdown_with(text, media);
    let check = |text: &str| app.check_markdown_with(text, media);
    let pick = |owner: HWND| media.pick(app, owner);
    let mut target = crate::notice_data::safe_text(destination, 512);
    if target.trim().is_empty() {
        target = format!("Чат {chat}");
    }
    let confirm = |owner: HWND| {
        modal::guarded_confirm(
            owner,
            if editing {
                "Сохранить изменения?"
            } else {
                "Отправить статью?"
            },
            &format!("Получатель\n{target}"),
            if editing {
                "Сохранить"
            } else {
                "Отправить"
            },
            &current,
        )
    };
    let mut dialog = Editor::new(
        &source,
        &target,
        editing,
        needs_premium,
        &current,
        &preview,
        &check,
    );
    dialog.pick = Some(&pick);
    dialog.confirm = Some(&confirm);
    let enabled = IsWindowEnabled(app.hwnd) != 0;
    let code = DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        TEMPLATE.as_ptr().cast(),
        app.hwnd,
        Some(procedure),
        &dialog as *const _ as isize,
    );
    if enabled && IsWindow(app.hwnd) != 0 && IsWindowEnabled(app.hwnd) == 0 {
        EnableWindow(app.hwnd, 1);
    }
    let mut answer = dialog.result.take();
    drop(dialog);
    crate::config::wipe(&mut source);
    if code == IDOK as isize && current() {
        return answer;
    }
    if let Some(result) = answer.as_mut() {
        crate::config::wipe(&mut result.text);
    }
    if code == -1 && current() {
        modal::notice(
            app.hwnd,
            "Не удалось открыть редактор",
            "Проверь доступность системного редактора RichEdit. Исходный текст сохранён без изменений.",
        );
    }
    None
}

mod icons;
use icons::{draw_icon, icon_alpha, icon_size, Symbol};

type ArticleAction<'a> = &'a dyn Fn(&str) -> Result<(), String>;
struct Editor<'a> {
    initial: &'a str,
    destination: &'a str,
    editing: bool,
    needs_premium: bool,
    current: &'a dyn Fn() -> bool,
    preview: ArticleAction<'a>,
    check: ArticleAction<'a>,
    pick: Option<&'a PickMedia<'a>>,
    confirm: Option<&'a dyn Fn(HWND) -> bool>,
    raw: Cell<bool>,
    styling: Cell<bool>,
    active: Cell<(usize, usize)>,
    result: Cell<Option<ResultDraft>>,
    ready: Cell<bool>,
    closing: Cell<bool>,
    nested: Cell<bool>,
    composing: Cell<bool>,
    registered: Cell<bool>,
    issue: Cell<bool>,
    hot: Cell<i32>,
    tooltip: Cell<HWND>,
    tips: Vec<(i32, Vec<u16>)>,
    icons: RefCell<[Vec<u8>; TOOLS.len()]>,
    tool_side: Cell<i32>,
    font_scale: Cell<u16>,
    count: Cell<usize>,
    bounds: Cell<RECT>,
    fonts: Cell<[HFONT; 5]>,
    heading_width: Cell<i32>,
    counter_width: Cell<[i32; 3]>,
    premium_width: Cell<i32>,
    submit_icon: RefCell<Vec<u8>>,
    actions: Cell<[i32; 4]>,
}

impl<'a> Editor<'a> {
    fn new(
        initial: &'a str,
        destination: &'a str,
        editing: bool,
        needs_premium: bool,
        current: &'a dyn Fn() -> bool,
        preview: ArticleAction<'a>,
        check: ArticleAction<'a>,
    ) -> Self {
        Self {
            initial,
            destination,
            editing,
            needs_premium,
            current,
            preview,
            check,
            pick: None,
            confirm: None,
            raw: Cell::new(false),
            styling: Cell::new(false),
            active: Cell::new((0, 0)),
            result: Cell::new(None),
            ready: Cell::new(false),
            closing: Cell::new(false),
            nested: Cell::new(false),
            composing: Cell::new(false),
            registered: Cell::new(false),
            issue: Cell::new(false),
            hot: Cell::new(0),
            tooltip: Cell::new(null_mut()),
            tips: TOOLS
                .iter()
                .map(|(tool, _, name)| (tool.id(), wide(name)))
                .chain([
                    (IDCANCEL, wide("Отмена, Esc")),
                    (PREVIEW, wide("Предпросмотр, Ctrl+P")),
                    (DRAFT, wide("Черновик, Ctrl+S")),
                    (
                        SUBMIT,
                        wide(&format!(
                            "{} · {}",
                            if editing {
                                "Сохранить"
                            } else {
                                "Отправить"
                            },
                            destination
                        )),
                    ),
                ])
                .collect(),
            icons: RefCell::new(Default::default()),
            tool_side: Cell::new(0),
            font_scale: Cell::new(0),
            count: Cell::new(usize::MAX),
            bounds: Cell::new(RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }),
            fonts: Cell::new([null_mut(); 5]),
            heading_width: Cell::new(0),
            counter_width: Cell::new([0; 3]),
            premium_width: Cell::new(0),
            submit_icon: RefCell::new(Vec::new()),
            actions: Cell::new([0; 4]),
        }
    }
    fn labels(&self) -> [&'static str; 4] {
        [
            "Отмена",
            "Предпросмотр",
            "Черновик",
            if self.editing {
                "Сохранить"
            } else {
                "Отправить"
            },
        ]
    }
    unsafe fn title(&self, h: HWND) {
        let value = match (self.editing, self.raw.get()) {
            (true, true) => w!("Изменить статью · Markdown"),
            (false, true) => w!("Новая статья · Markdown"),
            (true, false) => w!("Изменить статью"),
            (false, false) => w!("Новая статья"),
        };
        SetWindowTextW(h, value);
    }

    unsafe fn init(&self, h: HWND) -> bool {
        static RICH: OnceLock<bool> = OnceLock::new();
        if !*RICH.get_or_init(|| {
            !LoadLibraryExW(w!("Msftedit.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null()
        }) {
            return false;
        }
        self.title(h);
        let child = |class, id: i32, text: &str, style: u32| {
            CreateWindowExW(
                0,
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
            )
        };
        // SS_NOPREFIX | SS_CENTERIMAGE | SS_ENDELLIPSIS. Chat names are text,
        // never mnemonics or markup, even when they contain an ampersand.
        let label = |id, text: &str, align: u32| {
            child(w!("STATIC"), id, text, 0x80 | 0x200 | 0x4000 | align)
        };
        if label(TITLE, "Кому", 0).is_null()
            || label(TARGET, self.destination, 0).is_null()
            || label(COUNT, "", 2).is_null()
            || label(PREMIUM, PREMIUM_HINT, 0).is_null()
        {
            return false;
        }
        if !self.needs_premium {
            ShowWindow(GetDlgItem(h, PREMIUM), SW_HIDE);
        }
        for (tool, text, _) in TOOLS {
            if child(
                w!("BUTTON"),
                tool.id(),
                text,
                WS_TABSTOP | BS_PUSHBUTTON as u32,
            )
            .is_null()
            {
                return false;
            }
        }
        let field = child(
            w!("RICHEDIT50W"),
            FIELD,
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | rich::ES_NOOLEDRAGDROP
                | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32,
        );
        if field.is_null() || label(STATUS, "", 0).is_null() {
            return false;
        }
        ShowWindow(GetDlgItem(h, STATUS), SW_HIDE);
        for (id, text) in ACTIONS.into_iter().zip(self.labels()) {
            let style = if id == SUBMIT {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            };
            if child(w!("BUTTON"), id, text, WS_TABSTOP | style as u32).is_null() {
                return false;
            }
        }
        // Rich formatting belongs only to the live projection. Paste and
        // initial content are explicitly inserted as Unicode plain text.
        if SendMessageW(
            field,
            rich::EM_SETTEXTMODE,
            (rich::TM_RICHTEXT.0 | rich::TM_MULTILEVELUNDO.0) as usize,
            0,
        ) != 0
        {
            return false;
        }
        SendMessageW(field, rich::EM_EXLIMITTEXT, 0, SOURCE_LIMIT as isize);
        SendMessageW(field, rich::EM_SETUNDOLIMIT, 100, 0);
        SendMessageW(field, rich::EM_AUTOURLDETECT, 0, 0);
        if SetWindowSubclass(
            field,
            Some(input_proc),
            FIELD as usize,
            self as *const _ as usize,
        ) == 0
        {
            return false;
        }
        visual::dialog_theme(h);
        visual::native_theme(field);
        // Keep real Win32 roles, tab order, mnemonics and button semantics.
        // Only the surfaces change, including their transparent corners.
        for id in TOOLS
            .iter()
            .map(|(tool, _, _)| tool.id())
            .chain(ACTIONS)
            .chain([TITLE, TARGET, COUNT, STATUS, PREMIUM])
        {
            if SetWindowSubclass(
                GetDlgItem(h, id),
                Some(surface_proc),
                id as usize,
                self as *const _ as usize,
            ) == 0
            {
                return false;
            }
        }
        self.add_tooltips(h);
        for (id, name) in &self.tips {
            crate::accessibility::name_native(GetDlgItem(h, *id), name.as_ptr());
        }
        crate::accessibility::name_native(
            GetDlgItem(h, FIELD),
            w!("Текст статьи. Показать Markdown, Ctrl+Shift+M"),
        );
        let owner = GetWindow(h, GW_OWNER);
        let anchor = if owner.is_null() { h } else { owner };
        let dpi = GetDpiForWindow(anchor).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);
        let bounds = gdi::owner_popup(anchor, s(465), s(625));
        SetWindowPos(
            h,
            null_mut(),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        self.fonts(h, dpi);
        self.colors(h);
        if !stream_plain(field, self.initial, false) || !self.unchanged(field, self.initial) {
            return false;
        }
        SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
        SendMessageW(field, EM_SETMODIFY, 0, 0);
        SendMessageW(
            field,
            rich::EM_SETEVENTMASK,
            0,
            (rich::ENM_CHANGE | rich::ENM_SELCHANGE) as isize,
        );
        SendMessageW(h, DM_SETDEFID, SUBMIT as usize, 0);
        if SetTimer(h, SCOPE_TIMER, 250, None) == 0 {
            return false;
        }
        self.registered
            .set(WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION) != 0);
        self.ready.set(true);
        self.changed(h);
        self.layout(h);
        select(field, 0..0);
        self.decorate(h);
        if !owner.is_null() {
            SetFocus(field);
        }
        true
    }

    unsafe fn colors(&self, h: HWND) {
        let field = GetDlgItem(h, FIELD);
        SendMessageW(
            field,
            rich::EM_SETBKGNDCOLOR,
            0,
            gdi::rgb(tone::BASE) as isize,
        );
        let mut format = rich::CHARFORMAT2W::default();
        format.Base.cbSize = size_of::<rich::CHARFORMAT2W>() as u32;
        format.Base.dwMask = rich::CFM_COLOR;
        format.Base.crTextColor = windows::Win32::Foundation::COLORREF(gdi::rgb(tone::INK));
        if !self.ready.get() {
            SendMessageW(
                field,
                rich::EM_SETCHARFORMAT,
                rich::SCF_DEFAULT as usize,
                (&format as *const _) as isize,
            );
        }
    }

    unsafe fn add_tooltips(&self, h: HWND) {
        // The labels outlive the tooltip window, including delayed hover and
        // changes of DPI. TTF_SUBCLASS relays pointer messages for each HWND.
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });
        let tip = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("tooltips_class32"),
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            h,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if tip.is_null() {
            return;
        }
        self.tooltip.set(tip);
        visual::native_theme(tip);
        SendMessageW(tip, TTM_SETDELAYTIME, TTDT_INITIAL as usize, 430);
        for (id, text) in &self.tips {
            let mut info: TTTOOLINFOW = zeroed();
            info.cbSize = size_of::<TTTOOLINFOW>() as u32;
            info.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
            info.hwnd = h;
            info.uId = GetDlgItem(h, *id) as usize;
            info.lpszText = text.as_ptr() as *mut u16;
            SendMessageW(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize);
        }
    }

    unsafe fn fonts(&self, h: HWND, dpi: i32) {
        let s = |n| gdi::scale(n, dpi);
        self.font_scale.set(visual::text_scale());
        let factor = i32::from(self.font_scale.get());
        let side = icon_size(dpi);
        *self.submit_icon.borrow_mut() = icon_alpha(Symbol::Submit(self.editing), side);
        let make = |px: i32, weight| {
            CreateFontW(
                -s((px * factor + 50) / 100),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                gdi::text_face(),
            )
        };
        let fonts = [
            make(18, 600),
            make(13, 400),
            make(12, 400),
            // This HWND keeps its initial HFONT. Later sizes are applied to
            // text ranges, so its original handle lives with the dialog.
            if self.ready.get() {
                self.fonts.get()[3]
            } else {
                make(16, 400)
            },
            make(14, 600),
        ];
        for (id, index) in [
            (TITLE, 1),
            (TARGET, 1),
            (COUNT, 2),
            (FIELD, 3),
            (STATUS, 1),
            (PREMIUM, 2),
        ]
        .into_iter()
        .chain(ACTIONS.map(|id| (id, 4)))
        {
            // WM_SETFONT on a populated RichEdit can overwrite per-span
            // formats or invalidate undo. TOM handles later scale changes.
            if id != FIELD || !self.ready.get() {
                SendMessageW(GetDlgItem(h, id), WM_SETFONT, fonts[index] as usize, 0);
            }
        }
        let tip = self.tooltip.get();
        if !tip.is_null() {
            SendMessageW(tip, WM_SETFONT, fonts[1] as usize, 0);
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, s(420) as isize);
        }
        for font in self.fonts.replace(fonts) {
            if !font.is_null() && font != fonts[3] {
                DeleteObject(font);
            }
        }
        let dc = GetDC(h);
        let width = |font, text: &str| {
            let old = SelectObject(dc, font);
            let mut size: SIZE = zeroed();
            let text = wide(text);
            GetTextExtentPoint32W(dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
            SelectObject(dc, old);
            size.cx
        };
        self.heading_width.set(width(fonts[1], "Кому") + s(3));
        // Reserve digits in groups, leaving space for the actual recipient
        // even at 130% without remeasuring on every typed character.
        let digit = (0..=9)
            .map(|d| width(fonts[2], &d.to_string()))
            .max()
            .unwrap_or(0);
        let suffix = width(fonts[2], &format!(" / {SOURCE_LIMIT}")) + s(3);
        self.counter_width
            .set([3, 4, 5].map(|n| digit * n + suffix));
        self.premium_width.set(width(fonts[2], PREMIUM_HINT) + s(6));
        let labels = self.labels();
        self.actions.set(std::array::from_fn(|i| {
            width(fonts[4], labels[i]) + s(if i == 0 { 10 } else { 22 })
        }));
        ReleaseDC(h, dc);
    }

    unsafe fn layout(&self, h: HWND) {
        let mut r: RECT = zeroed();
        GetClientRect(h, &mut r);
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);

        let large = visual::text_scale() > 110;
        let pad = s(if r.right < s(390) { 12 } else { 20 });
        let inner = (r.right - 2 * pad).max(1);
        let put = |id, x, y, w: i32, height: i32| {
            MoveWindow(GetDlgItem(h, id), x, y, w.max(1), height.max(1), 0);
        };

        // Ten 40-DIP hit targets at the reference width. The group ends
        // live inside the targets, so there are no dead gaps between tools.
        let n = TOOLS.len() as i32;
        let step = s(40).min(inner / n);
        // Keep the entire premixed icon square inside its rounded end cap.
        // At narrow widths the icons shrink while the hit areas stay intact.
        let side = icon_size(dpi).min((step - s(12)).max(s(16)));
        if self.tool_side.replace(side) != side {
            *self.icons.borrow_mut() =
                TOOLS.map(|(tool, _, _)| icon_alpha(Symbol::Tool(tool), side));
        }
        let mut x = pad + ((inner - n * step) / 2).min(s(8));
        let tool_y = s(10);
        let tool_h = s(if large { 38 } else { 36 });
        for (t, _, _) in TOOLS {
            put(t.id(), x, tool_y, step, tool_h);
            x += step;
        }

        let button_h = s(if large { 42 } else { 38 });
        let gap = s(6);
        let mut y = r.bottom - button_h - s(12);
        let widths = self.actions.get();
        let right = r.right - pad;
        let submit = right - button_h;
        if widths[0] + widths[1] + widths[2] + 3 * gap <= inner - button_h {
            put(IDCANCEL, pad, y, widths[0], button_h);
            put(
                PREVIEW,
                submit - 2 * gap - widths[1] - widths[2],
                y,
                widths[1],
                button_h,
            );
            put(DRAFT, submit - gap - widths[2], y, widths[2], button_h);
            put(SUBMIT, submit, y, button_h, button_h);
        } else {
            // Accessibility scaling should not truncate either action.
            put(
                IDCANCEL,
                pad,
                y,
                widths[0].min(inner - gap - button_h),
                button_h,
            );
            put(SUBMIT, submit, y, button_h, button_h);
            y -= button_h + gap;
            let spare = inner - gap - widths[1] - widths[2];
            let preview = (widths[1] + spare / 2).clamp(1, (inner - gap - 1).max(1));
            put(PREVIEW, pad, y, preview, button_h);
            put(
                DRAFT,
                pad + preview + gap,
                y,
                inner - preview - gap,
                button_h,
            );
        }

        let line = s(if large { 25 } else { 21 });
        y -= s(6);
        if self.needs_premium {
            y -= line;
            put(PREMIUM, pad, y, inner, line);
        }
        y -= line;
        let title = self.heading_width.get();
        let count = self.counter_width.get()[Self::count_band(self.count.get())];
        put(TITLE, pad, y, title, line);
        put(
            TARGET,
            pad + title + gap,
            y,
            inner - title - count - 2 * gap,
            line,
        );
        put(COUNT, right - count, y, count, line);
        if self.issue.get() {
            y -= line + s(3);
            put(STATUS, pad, y, inner, line);
        }

        let b = RECT {
            left: pad - 1,
            top: tool_y + tool_h + s(14) - 1,
            right: right + 1,
            bottom: y - s(14) + 1,
        };
        self.bounds.set(b);
        put(FIELD, pad, b.top + 1, inner, b.bottom - b.top - 2);
        RedrawWindow(
            h,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }

    unsafe fn paint(&self, h: HWND, dc: HDC) {
        let mut r = zeroed();
        GetClientRect(h, &mut r);
        let s = |n| gdi::scale(n, GetDpiForWindow(h).max(96) as i32);
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, gdi::rgb(tone::BASE));
        FillRect(dc, &r, brush);
        let b = self.bounds.get();
        if b.bottom > b.top {
            SetDCBrushColor(
                dc,
                gdi::rgb(if self.issue.get() {
                    tone::DANGER
                } else {
                    tone::LINE
                }),
            );
            let top = b.bottom + s(5);
            FillRect(
                dc,
                &RECT {
                    left: b.left + 1,
                    right: b.right - 1,
                    top,
                    bottom: top + s(1).max(1),
                },
                brush,
            );
        }
    }

    unsafe fn paint_control(&self, hwnd: HWND, id: i32, dc: HDC) {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        let mut r: RECT = zeroed();
        GetClientRect(hwnd, &mut r);
        // WS_CLIPCHILDREN excludes the whole hit box from the parent paint.
        // Paint it here as well, even for an idle icon or a pill's corners.
        SetDCBrushColor(dc, gdi::rgb(tone::BASE));
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT as i32);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);
        let tool = TOOLS.iter().position(|(t, _, _)| t.id() == id);
        let button = tool.is_some() || ACTIONS.contains(&id);
        let align = if button {
            DT_CENTER
        } else if id == COUNT {
            DT_RIGHT
        } else {
            DT_LEFT
        };
        if button {
            let state = SendMessageW(hwnd, BM_GETSTATE, 0, 0) as u32;
            let disabled = IsWindowEnabled(hwnd) == 0;
            let focused = GetFocus() == hwnd;
            let pressed = !disabled && state & BST_PUSHED != 0;
            let hot = !disabled && (self.hot.get() == id || state & BST_HOT != 0);

            if let Some(i) = tool {
                IntersectClipRect(dc, 0, 0, r.right, r.bottom);
                let radius = r.bottom / 2;
                let group = RECT {
                    left: if matches!(i, 0 | 2 | 5) {
                        s(2)
                    } else {
                        -radius
                    },
                    right: if matches!(i, 1 | 4 | 9) {
                        r.right - s(2)
                    } else {
                        r.right + radius
                    },
                    ..r
                };
                gdi::rounded(dc, group, radius, tone::FIELD, tone::BASE);
                let selected = TOOLS[i].0 == Tool::ParagraphMenu && self.raw.get();
                let fill = if pressed || selected {
                    tone::PICKED
                } else if hot || focused {
                    tone::HOVER
                } else {
                    tone::FIELD
                };
                let ink = if disabled {
                    tone::SOFT
                } else if selected || focused || hot || pressed {
                    tone::ACCENT
                } else {
                    tone::INK
                };
                let size = (r.bottom - s(3)).min(r.right - s(3));
                let left = (r.right - size) / 2;
                let top = (r.bottom - size) / 2;
                let shape = RECT {
                    left,
                    top,
                    right: left + size,
                    bottom: top + size,
                };
                if focused || (hot && visual::high_contrast()) {
                    gdi::outlined(dc, shape, size / 2, fill, tone::FIELD, tone::ACCENT, s(1));
                    if visual::high_contrast() {
                        let mut ring = shape;
                        InflateRect(&mut ring, -s(3), -s(3));
                        DrawFocusRect(dc, &ring);
                    }
                } else if fill != tone::FIELD {
                    gdi::rounded(dc, shape, size / 2, fill, tone::FIELD);
                }
                let text = match TOOLS[i].0 {
                    Tool::ParagraphMenu => Some("Aa"),
                    Tool::FormatMenu => Some("B"),
                    Tool::Formula => Some("Σ"),
                    _ => None,
                };
                if let Some(text) = text {
                    let font = if r.right < s(36) { 4 } else { 0 };
                    SelectObject(dc, self.fonts.get()[font]);
                    SetTextColor(dc, gdi::rgb(ink));
                    DrawTextW(
                        dc,
                        wide(text).as_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                } else {
                    draw_icon(
                        dc,
                        r,
                        self.tool_side.get(),
                        &self.icons.borrow()[i],
                        ink,
                        fill,
                    );
                }
                RestoreDC(dc, saved);
                return;
            }
            if id == SUBMIT {
                let (fill, ink) = if disabled {
                    (tone::FIELD, tone::SOFT)
                } else if pressed {
                    (tone::PICKED, tone::ACCENT)
                } else if hot {
                    (tone::INK, tone::ON_ACCENT)
                } else {
                    (tone::ACCENT, tone::ON_ACCENT)
                };
                visual::ButtonStyle {
                    primary: true,
                    disabled,
                    focused,
                    hot,
                    pressed,
                    ..Default::default()
                }
                .paint(dc, r, dpi);
                draw_icon(dc, r, icon_size(dpi), &self.submit_icon.borrow(), ink, fill);
                RestoreDC(dc, saved);
                return;
            }
            if id == IDCANCEL && !focused && !hot && !pressed {
                SetTextColor(dc, gdi::rgb(tone::SOFT));
            } else {
                visual::ButtonStyle {
                    disabled,
                    focused,
                    hot,
                    pressed,
                    ..Default::default()
                }
                .paint(dc, r, dpi);
            }
        } else {
            let c = match id {
                TITLE | PREMIUM => tone::SOFT,
                TARGET => tone::INK,
                COUNT if self.count.get() >= SOURCE_LIMIT => tone::DANGER,
                COUNT => tone::SOFT,
                STATUS => tone::DANGER,
                _ => tone::SECONDARY,
            };
            SetTextColor(dc, gdi::rgb(c));
        }
        let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
        if !font.is_null() {
            SelectObject(dc, font);
        }
        let mut text = [0u16; 520];
        let n = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
        DrawTextW(
            dc,
            text.as_ptr(),
            n,
            &mut r,
            align | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        RestoreDC(dc, saved);
    }

    unsafe fn hint(&self, h: HWND, issue: Option<&str>) {
        let status = GetDlgItem(h, STATUS);
        let error = issue.is_some();
        if !error {
            ShowWindow(status, SW_HIDE);
        }
        SetWindowTextW(status, wide(issue.unwrap_or_default()).as_ptr());
        if self.issue.replace(error) != error {
            self.layout(h);
            if error {
                ShowWindow(status, SW_SHOWNA);
            }
        }
    }
}

impl Drop for Editor<'_> {
    fn drop(&mut self) {
        for font in self.fonts.get() {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
    }
}

fn shortcut(key: u16) -> Option<i32> {
    match key {
        0x42 => Some(Tool::Bold.id()),
        0x49 => Some(Tool::Italic.id()),
        0x55 => Some(Tool::Underline.id()),
        0x4b => Some(Tool::Link.id()),
        0x50 => Some(PREVIEW),
        0x53 => Some(DRAFT),
        _ => None,
    }
}

// RichEdit keeps its own Ctrl+Z and Ctrl+Y. When a toolbar button has
// focus, forward these keys to exactly the same document.
fn accelerator(key: u16, shift: bool, button: bool) -> Option<i32> {
    match (shift, key) {
        (true, 0x4d) => Some(Tool::Source.id()),
        (true, 0x5a) => Some(Tool::Redo.id()),
        (false, 0x5a) if button => Some(Tool::Undo.id()),
        (false, 0x59) if button => Some(Tool::Redo.id()),
        (false, key) => shortcut(key),
        _ => None,
    }
}

unsafe extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    subclass: usize,
    data: usize,
) -> isize {
    let d = &*(data as *const Editor);
    let id = subclass as i32;
    match msg {
        WM_KEYDOWN if GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0 => {
            if let Some(command) = accelerator(wp as u16, GetKeyState(VK_SHIFT as i32) < 0, true) {
                if lp & (1 << 30) == 0 {
                    PostMessageW(GetParent(hwnd), SHORTCUT, command as usize, 0);
                }
                return 0;
            }
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            d.paint_control(hwnd, id, dc);
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_PRINTCLIENT | WM_PRINT => {
            d.paint_control(hwnd, id, wp as HDC);
            return 0;
        }
        WM_MOUSEMOVE if d.hot.get() != id && (id >= FIRST_TOOL || ACTIONS.contains(&id)) => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if TrackMouseEvent(&mut track) != 0 {
                let old = d.hot.replace(id);
                if old != 0 {
                    let previous = GetDlgItem(GetParent(hwnd), old);
                    if !previous.is_null() {
                        InvalidateRect(previous, null(), 0);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE if d.hot.get() == id => {
            d.hot.set(0);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(surface_proc), subclass);
        }
        _ => {}
    }
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if matches!(
        msg,
        WM_SETTEXT
            | WM_SETFONT
            | WM_THEMECHANGED
            | WM_ENABLE
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | BM_SETSTATE
            | BM_SETSTYLE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_KEYDOWN
            | WM_KEYUP
    ) {
        InvalidateRect(hwnd, null(), 0);
    }
    result
}

unsafe extern "system" fn input_proc(
    field: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    data: usize,
) -> isize {
    let d = &*(data as *const Editor);
    let ctrl = || GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0;
    let shift = || GetKeyState(VK_SHIFT as i32) < 0;
    match msg {
        WM_IME_STARTCOMPOSITION => d.composing.set(true),
        WM_IME_ENDCOMPOSITION => {
            d.composing.set(false);
            d.schedule(GetParent(field));
        }
        // RichEdit's built-in paste would accept RTF, tables and OLE data.
        // Route all paste paths through the same plain Unicode format.
        WM_PASTE | rich::EM_PASTESPECIAL => {
            return DefSubclassProc(field, rich::EM_PASTESPECIAL, 13, 0)
        }
        WM_KEYDOWN if !d.composing.get() && ((ctrl() && wp == 0x56) || (shift() && wp == 0x2d)) => {
            return DefSubclassProc(field, rich::EM_PASTESPECIAL, 13, 0);
        }
        WM_GETDLGCODE => {
            let flags = DefSubclassProc(field, msg, wp, lp);
            // Return always edits a paragraph. Never let an IME commit invoke
            // the default dialog button or let Escape abandon composition.
            if d.composing.get() || wp as u16 == VK_RETURN {
                return flags | DLGC_WANTALLKEYS as isize;
            }
            if matches!(wp as u16, VK_TAB | VK_ESCAPE) {
                return flags & !((DLGC_WANTTAB | DLGC_WANTALLKEYS) as isize);
            }
            return flags;
        }
        WM_KEYDOWN if !d.composing.get() && ctrl() => {
            let command = accelerator(wp as u16, shift(), false);
            if let Some(command) = command {
                if lp & (1 << 30) == 0 {
                    PostMessageW(GetParent(field), SHORTCUT, command as usize, 0);
                }
                return 0;
            }
        }
        WM_CHAR
            if !d.composing.get()
                && ctrl()
                && (matches!(wp, 2 | 9 | 11 | 16 | 19 | 21 | 22)
                    || (shift() && matches!(wp, 13 | 26))) =>
        {
            return 0
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(field, Some(input_proc), id);
        }
        _ => {}
    }
    DefSubclassProc(field, msg, wp, lp)
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        let d = &*(lp as *const Editor);
        if !(d.current)() {
            d.finish(h, None);
        } else if !d.init(h) {
            d.closing.set(true);
            EndDialog(h, -1);
        }
        return 0;
    }
    if msg == WM_GETMINMAXINFO {
        let limits = &mut *(lp as *mut MINMAXINFO);
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: gdi::scale(320, dpi),
            bottom: gdi::scale(360, dpi),
        };
        AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
        limits.ptMinTrackSize = POINT {
            x: r.right - r.left,
            y: r.bottom - r.top,
        };
        return 1;
    }
    let Some(d) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Editor).as_ref() else {
        return 0;
    };
    match msg {
        WM_NOTIFY if d.ready.get() && !d.styling.get() && !d.raw.get() && lp != 0 => {
            let header = &*(lp as *const NMHDR);
            if header.idFrom == FIELD as usize && header.code == rich::EN_SELCHANGE {
                let (start, end) = d.active.get();
                let caret = selection(header.hwndFrom).start;
                if caret < start || caret > end {
                    d.schedule(h)
                }
            }
            return 0;
        }
        WM_COMMAND if d.ready.get() => {
            let id = (wp & 0xffff) as i32;
            let event = (wp >> 16) as u32;
            if id == FIELD {
                match event {
                    EN_CHANGE => d.changed(h),
                    EN_MAXTEXT => {
                        PostMessageW(h, LIMIT_NOTICE, 0, 0);
                    }
                    EN_SETFOCUS | EN_KILLFOCUS => {
                        InvalidateRect(h, &d.bounds.get(), 0);
                    }
                    _ => return 0,
                }
            } else if id == IDCANCEL && event == BN_CLICKED {
                d.cancel(h);
            } else if event == BN_CLICKED as u32
                && lp != 0
                && GetDlgItem(h, id) == lp as HWND
                && (ACTIONS.contains(&id) || TOOLS.iter().any(|(t, _, _)| t.id() == id))
            {
                d.command(h, id);
            } else {
                return 0;
            }
        }
        SHORTCUT if d.ready.get() => d.command(h, wp as i32),
        LIMIT_NOTICE if d.ready.get() => d.hint(
            h,
            Some("Достигнут лимит статьи. Проверь конец вставки. Ctrl+Z отменяет ввод."),
        ),
        WM_CLOSE => d.cancel(h),
        WM_TIMER if wp == STYLE_TIMER => d.decorate(h),
        WM_TIMER if wp == SCOPE_TIMER => {
            d.valid(h);
        }
        privacy::SESSION_CHANGE if wp == privacy::SESSION_LOCK => d.finish(h, None),
        WM_SIZE if d.ready.get() && wp != SIZE_MINIMIZED as usize => d.layout(h),
        WM_DPICHANGED if d.ready.get() => {
            let r = *(lp as *const RECT);
            d.fonts(h, ((wp & 0xffff) as i32).max(96));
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
            d.decorate(h);
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE if d.ready.get() => {
            visual::native_theme(GetDlgItem(h, FIELD));
            visual::native_theme(d.tooltip.get());
            if d.font_scale.get() != visual::text_scale() {
                d.fonts(h, GetDpiForWindow(h).max(96) as i32);
            }
            d.colors(h);
            // A text-scale change can keep exactly the same outer bounds.
            // Recompute measured button and recipient widths without WM_SIZE.
            d.layout(h);
            d.decorate(h);
        }
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(h, &mut ps);
            d.paint(h, dc);
            EndPaint(h, &ps);
        }
        WM_PRINTCLIENT => d.paint(h, wp as HDC),
        WM_ERASEBKGND => return 1,
        WM_DESTROY => {
            d.ready.set(false);
            d.closing.set(true);
            KillTimer(h, SCOPE_TIMER);
            KillTimer(h, STYLE_TIMER);
            let tip = d.tooltip.replace(null_mut());
            if !tip.is_null() && GetWindow(tip, GW_OWNER) == h {
                DestroyWindow(tip);
            }
            if d.registered.replace(false) {
                WTSUnRegisterSessionNotification(h);
            }
            let field = GetDlgItem(h, FIELD);
            if !field.is_null() {
                SetWindowTextW(field, w!(""));
                SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
            }
            for id in TOOLS
                .iter()
                .map(|(t, _, _)| t.id())
                .chain([FIELD])
                .chain(ACTIONS)
            {
                let control = GetDlgItem(h, id);
                if !control.is_null() {
                    crate::accessibility::clear_native(control);
                }
            }
            return 0;
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return 0;
        }
        _ => return 0,
    }
    1
}

#[cfg(test)]
mod tests;
