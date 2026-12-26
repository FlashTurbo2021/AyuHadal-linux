//! A plain-text RichEdit owns the source, selection, IME and undo stack.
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

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum Tool {
    Heading,
    Bold,
    Italic,
    Link,
    Code,
    List,
    Quote,
    Table,
    Spoiler,
}

const TOOLS: [(Tool, &str, &str); 9] = [
    (Tool::Heading, "# Заголовок", "Заголовок первого уровня"),
    (Tool::Bold, "Жирный", "Жирный текст, Ctrl+B"),
    (Tool::Italic, "Курсив", "Курсив, Ctrl+I"),
    (Tool::Link, "Ссылка", "Вставить ссылку, Ctrl+K"),
    (Tool::Code, "Код", "Код или блок кода"),
    (Tool::List, "Список", "Маркированный список"),
    (Tool::Quote, "Цитата", "Цитата"),
    (Tool::Table, "Таблица", "Таблица с двумя столбцами"),
    (Tool::Spoiler, "Спойлер", "Скрыть текст под спойлером"),
];

impl Tool {
    fn id(self) -> i32 {
        FIRST_TOOL + self as i32
    }
}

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

// Each operation is one EM_REPLACESEL, including all lines of a quotation.
// The selection is left inside the delimiters, ready to type or toggle.
fn format_change(source: &str, selection: Range<usize>, tool: Tool) -> Option<Change> {
    use Tool::*;
    if selection.start > selection.end {
        return None;
    }
    let mut a = byte_at(source, selection.start)?;
    let mut b = a + byte_at(&source[a..], selection.end - selection.start)?;
    let selected = &source[a..b];
    let (insert, inside) = match tool {
        Heading | List | Quote => {
            let (prefix, placeholder) = match tool {
                Heading => ("# ", "Заголовок"),
                List => ("- ", "Пункт"),
                _ => ("> ", "Цитата"),
            };
            // Use logical paragraphs, independent of wrapping and DPI.
            a = source[..a].rfind('\n').map_or(0, |i| i + 1);
            if selected.ends_with('\n') {
                b -= 1;
            } else {
                b += source[b..].find('\n').unwrap_or(source.len() - b);
            }
            let lines = &source[a..b];
            if lines.is_empty() {
                (
                    format!("{prefix}{placeholder}"),
                    prefix.len()..prefix.len() + placeholder.len(),
                )
            } else {
                let remove = lines.split('\n').all(|line| line.starts_with(prefix));
                let mut out = String::with_capacity(lines.len() + prefix.len());
                for (i, line) in lines.split('\n').enumerate() {
                    if i != 0 {
                        out.push('\n');
                    }
                    if remove {
                        out.push_str(&line[prefix.len()..]);
                    } else {
                        out.push_str(prefix);
                        out.push_str(line);
                    }
                }
                let end = out.len();
                let start = if !remove && !lines.contains('\n') {
                    prefix.len()
                } else {
                    0
                };
                (out, start..end)
            }
        }
        Link => {
            let is_url = (selected.starts_with("https://") || selected.starts_with("http://"))
                && !selected.contains(['(', ')'])
                && !selected.chars().any(char::is_whitespace);
            let label = if is_url || selected.is_empty() {
                "текст"
            } else {
                selected
            };
            let url = if is_url { selected } else { "https://" };
            let target = label.len() + 3;
            let range = if is_url {
                1..1 + label.len()
            } else {
                target..target + url.len()
            };
            (format!("[{label}]({url})"), range)
        }
        Table => {
            let mut out = String::new();
            if a > 0 && !source[..a].ends_with('\n') {
                out.push('\n');
            }
            let name = "Столбец 1";
            let pos = out.len() + 2;
            out.push_str("| Столбец 1 | Столбец 2 |\n| --- | --- |");
            let rows = if selected.is_empty() {
                "Значение\tЗначение"
            } else {
                selected
            };
            for row in rows.lines() {
                let (left, right) = row.split_once('\t').unwrap_or((row, ""));
                out.push_str("\n| ");
                out.push_str(&left.replace('|', "\\|"));
                out.push_str(" | ");
                out.push_str(&right.replace('|', "\\|"));
                out.push_str(" |");
            }
            if selected.ends_with('\n') || (b < source.len() && !source[b..].starts_with('\n')) {
                out.push('\n');
            }
            (out, pos..pos + name.len())
        }
        Code if selected.contains(['\n', '`']) => {
            let ticks = selected
                .split(|ch| ch != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "`".repeat((ticks + 1).max(3));
            let head = if a > 0 && !source[..a].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let tail = if b < source.len() && !source[b..].starts_with('\n') {
                "\n"
            } else {
                ""
            };
            let pos = head.len() + fence.len() + 1;
            let separator = if selected.ends_with('\n') { "" } else { "\n" };
            (
                format!("{head}{fence}\n{selected}{separator}{fence}{tail}"),
                pos..pos + selected.len(),
            )
        }
        Bold | Italic | Spoiler | Code => {
            let (marker, placeholder) = match tool {
                Bold => ("**", "текст"),
                Italic => ("*", "текст"),
                Spoiler => ("||", "скрытый текст"),
                _ => ("`", "код"),
            };
            let wrapped = source[..a].ends_with(marker) && source[b..].starts_with(marker);
            let bold_only = tool == Italic
                && source[..a].ends_with("**")
                && !source[..a].ends_with("***")
                && source[b..].starts_with("**")
                && !source[b..].starts_with("***");
            if wrapped && !bold_only && !selected.is_empty() {
                a -= marker.len();
                b += marker.len();
                (selected.to_owned(), 0..selected.len())
            } else {
                let text = if selected.is_empty() {
                    placeholder
                } else {
                    selected
                };
                (
                    format!("{marker}{text}{marker}"),
                    marker.len()..marker.len() + text.len(),
                )
            }
        }
    };
    let start = units(&source[..a]);
    let end = start + units(&source[a..b]);
    if start + units(&insert) + units(&source[b..]) > SOURCE_LIMIT {
        return None;
    }
    let from = start + units(&insert[..inside.start]);
    let to = from + units(&insert[inside]);
    Some(Change {
        replace: start..end,
        insert,
        select: from..to,
    })
}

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
unsafe fn replace(field: HWND, change: Change) {
    SendMessageW(field, rich::EM_STOPGROUPTYPING, 0, 0);
    set_range(field, change.replace);
    let insert = wide(&change.insert.replace('\n', "\r"));
    SendMessageW(field, EM_REPLACESEL, 1, insert.as_ptr() as isize);
    SendMessageW(field, rich::EM_STOPGROUPTYPING, 0, 0);
    select(field, change.select);
}

pub(crate) unsafe fn run(
    app: &crate::App,
    initial: &str,
    editing: bool,
    destination: &str,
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
    let preview = |text: &str| app.preview_markdown(text);
    let check = |text: &str| app.check_markdown(text);
    let dialog = Editor::new(
        &source,
        destination,
        editing,
        needs_premium,
        &current,
        &preview,
        &check,
    );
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

fn icon_size(dpi: i32) -> i32 {
    gdi::scale(if visual::text_scale() > 110 { 24 } else { 22 }, dpi).clamp(16, 128)
}

// Rounded strokes in a 24-unit grid avoid OS-dependent symbol fonts. Cache
// coverage at display resolution, so hover/theme changes only recolor it.
fn icon_alpha(tool: Tool, side: i32) -> Vec<u8> {
    let scale = side as f32 / 24.;
    let mut mask = vec![0u8; (side * side) as usize];
    let mut stroke = |weight: f32, points: &[(i8, i8)]| {
        let edge = weight * scale * 0.5 + 0.5;
        for pair in points.windows(2) {
            let at = |(x, y): (i8, i8)| (x as f32 * scale - 0.5, y as f32 * scale - 0.5);
            let (x0, y0) = at(pair[0]);
            let (x1, y1) = at(pair[1]);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length_sq = (dx * dx + dy * dy).max(f32::EPSILON);
            let range = |a: f32, b: f32| {
                ((a.min(b) - edge).ceil() as i32).max(0)
                    ..=((a.max(b) + edge).floor() as i32).min(side - 1)
            };
            for y in range(y0, y1) {
                for x in range(x0, x1) {
                    let (u, v) = (x as f32 - x0, y as f32 - y0);
                    let t = ((u * dx + v * dy) / length_sq).clamp(0., 1.);
                    let (a, b) = (u - t * dx, v - t * dy);
                    let alpha = ((edge - (a * a + b * b).sqrt()) * 255. + 0.5) as u8;
                    let pixel = &mut mask[(y * side + x) as usize];
                    *pixel = (*pixel).max(alpha);
                }
            }
        }
    };
    match tool {
        Tool::Heading => {
            stroke(2.2, &[(6, 5), (6, 19)]);
            stroke(2.2, &[(18, 5), (18, 19)]);
            stroke(2.2, &[(6, 12), (18, 12)]);
        }
        Tool::Bold => {
            stroke(
                3.2,
                &[
                    (7, 19),
                    (7, 5),
                    (13, 5),
                    (15, 6),
                    (16, 8),
                    (16, 9),
                    (15, 11),
                    (13, 12),
                    (7, 12),
                ],
            );
            stroke(
                3.2,
                &[(13, 12), (15, 12), (17, 14), (17, 17), (15, 19), (7, 19)],
            );
        }
        Tool::Italic => {
            stroke(2., &[(11, 5), (19, 5)]);
            stroke(2.4, &[(15, 5), (9, 19)]);
            stroke(2., &[(5, 19), (13, 19)]);
        }
        Tool::Link => {
            stroke(
                2.,
                &[
                    (10, 7),
                    (7, 7),
                    (5, 7),
                    (3, 9),
                    (2, 11),
                    (2, 13),
                    (3, 15),
                    (5, 17),
                    (10, 17),
                ],
            );
            stroke(
                2.,
                &[
                    (14, 7),
                    (19, 7),
                    (21, 9),
                    (22, 11),
                    (22, 13),
                    (21, 15),
                    (19, 17),
                    (14, 17),
                ],
            );
            stroke(2., &[(8, 12), (16, 12)]);
        }
        Tool::Code => {
            stroke(1.9, &[(6, 7), (1, 12), (6, 17)]);
            stroke(1.9, &[(18, 7), (23, 12), (18, 17)]);
            stroke(1.9, &[(14, 4), (10, 20)]);
        }
        Tool::List => {
            for y in [6, 12, 18] {
                stroke(3.25, &[(4, y), (4, y)]);
                stroke(2., &[(9, y), (21, y)]);
            }
        }
        Tool::Quote => {
            for x in [4, 14] {
                stroke(2.3, &[(x, 7), (x + 5, 7), (x + 5, 12), (x, 12), (x, 7)]);
                stroke(3.8, &[(x + 2, 9), (x + 3, 10)]);
                stroke(2.3, &[(x + 5, 12), (x + 3, 17), (x + 1, 17)]);
            }
        }
        Tool::Table => {
            stroke(
                1.8,
                &[
                    (4, 4),
                    (20, 4),
                    (21, 5),
                    (21, 19),
                    (20, 20),
                    (4, 20),
                    (3, 19),
                    (3, 5),
                    (4, 4),
                ],
            );
            stroke(1.8, &[(3, 9), (21, 9)]);
            stroke(1.8, &[(3, 14), (21, 14)]);
            stroke(1.8, &[(12, 9), (12, 20)]);
        }
        Tool::Spoiler => {
            stroke(
                1.85,
                &[
                    (2, 12),
                    (4, 9),
                    (7, 7),
                    (10, 6),
                    (14, 6),
                    (17, 7),
                    (20, 9),
                    (22, 12),
                    (20, 15),
                    (17, 17),
                    (14, 18),
                    (10, 18),
                    (7, 17),
                    (4, 15),
                    (2, 12),
                ],
            );
            stroke(6.6, &[(12, 12), (12, 12)]);
        }
    }
    mask
}

unsafe fn draw_icon(dc: HDC, r: RECT, side: i32, coverage: &[u8], ink: u32, background: u32) {
    if coverage.len() != (side * side) as usize {
        return;
    }
    let fg = visual::resolve(ink);
    let bg = visual::resolve(background);
    let pixels: Vec<u32> = coverage
        .iter()
        .map(|&a| crate::spoiler_data::mix(bg, fg, a as u32))
        .collect();
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: side,
        biHeight: -side,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..zeroed()
    };
    StretchDIBits(
        dc,
        (r.left + r.right - side) / 2,
        (r.top + r.bottom - side) / 2,
        side,
        side,
        0,
        0,
        side,
        side,
        pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

type ArticleAction<'a> = &'a dyn Fn(&str) -> Result<(), String>;
struct Editor<'a> {
    initial: &'a str,
    destination: &'a str,
    editing: bool,
    needs_premium: bool,
    current: &'a dyn Fn() -> bool,
    preview: ArticleAction<'a>,
    check: ArticleAction<'a>,
    result: Cell<Option<ResultDraft>>,
    ready: Cell<bool>,
    closing: Cell<bool>,
    nested: Cell<bool>,
    composing: Cell<bool>,
    registered: Cell<bool>,
    issue: Cell<bool>,
    hot: Cell<i32>,
    tooltip: Cell<HWND>,
    tips: [Vec<u16>; TOOLS.len()],
    icons: RefCell<[Vec<u8>; TOOLS.len()]>,
    count: Cell<usize>,
    bounds: Cell<RECT>,
    fonts: Cell<[HFONT; 5]>,
    heading_width: Cell<i32>,
    counter_width: Cell<i32>,
    premium_width: Cell<i32>,
    separators: Cell<[RECT; 3]>,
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
            result: Cell::new(None),
            ready: Cell::new(false),
            closing: Cell::new(false),
            nested: Cell::new(false),
            composing: Cell::new(false),
            registered: Cell::new(false),
            issue: Cell::new(false),
            hot: Cell::new(0),
            tooltip: Cell::new(null_mut()),
            tips: TOOLS.map(|(_, _, name)| wide(name)),
            icons: RefCell::new(Default::default()),
            count: Cell::new(usize::MAX),
            bounds: Cell::new(RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }),
            fonts: Cell::new([null_mut(); 5]),
            heading_width: Cell::new(0),
            counter_width: Cell::new(0),
            premium_width: Cell::new(0),
            separators: Cell::new(
                [RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                }; 3],
            ),
            actions: Cell::new([0; 4]),
        }
    }
    fn labels(&self) -> [&'static str; 4] {
        [
            "Отмена",
            "Предпросмотр",
            "В черновик",
            if self.editing {
                "Сохранить"
            } else {
                "Отправить"
            },
        ]
    }
    unsafe fn init(&self, h: HWND) -> bool {
        static RICH: OnceLock<bool> = OnceLock::new();
        if !*RICH.get_or_init(|| {
            !LoadLibraryExW(w!("Msftedit.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null()
        }) {
            return false;
        }
        let title = if self.editing {
            "Изменить статью · Telegram Markdown"
        } else {
            "Новая статья · Telegram Markdown"
        };
        SetWindowTextW(h, wide(title).as_ptr());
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
        let destination = crate::notice_data::safe_text(self.destination, 256);
        if label(TITLE, "Статья", 0).is_null()
            || label(TARGET, &destination, 0).is_null()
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
        // Rich text or OLE objects from the clipboard must not become hidden
        // parts of a Markdown article. Set the text mode before loading content.
        if SendMessageW(
            field,
            rich::EM_SETTEXTMODE,
            (rich::TM_PLAINTEXT.0 | rich::TM_MULTILEVELUNDO.0) as usize,
            0,
        ) != 0
        {
            return false;
        }
        SendMessageW(field, rich::EM_EXLIMITTEXT, 0, SOURCE_LIMIT as isize);
        SendMessageW(field, rich::EM_SETUNDOLIMIT, 100, 0);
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
        for (tool, _, name) in TOOLS {
            crate::accessibility::name_native(GetDlgItem(h, tool.id()), wide(name).as_ptr());
        }
        for (id, name) in [
            (FIELD, "Текст статьи в Telegram Markdown"),
            (PREVIEW, "Предпросмотр, Ctrl+P"),
            (DRAFT, "В черновик, Ctrl+S"),
        ] {
            crate::accessibility::name_native(GetDlgItem(h, id), wide(name).as_ptr());
        }
        let owner = GetWindow(h, GW_OWNER);
        let anchor = if owner.is_null() { h } else { owner };
        let dpi = GetDpiForWindow(anchor).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);
        let bounds = gdi::owner_popup(anchor, s(900), s(668));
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
        if SetWindowTextW(field, wide(&self.initial.replace('\n', "\r")).as_ptr()) == 0
            || length(field) != units(self.initial)
        {
            return false;
        }
        self.colors(h);
        SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
        SendMessageW(field, EM_SETMODIFY, 0, 0);
        SendMessageW(field, rich::EM_SETEVENTMASK, 0, rich::ENM_CHANGE as isize);
        SendMessageW(h, DM_SETDEFID, SUBMIT as usize, 0);
        if SetTimer(h, SCOPE_TIMER, 250, None) == 0 {
            return false;
        }
        self.registered
            .set(WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION) != 0);
        self.ready.set(true);
        self.layout(h);
        self.changed(h);
        select(field, 0..0);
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
            gdi::rgb(tone::BUBBLE) as isize,
        );
        let mut format = rich::CHARFORMAT2W::default();
        format.Base.cbSize = size_of::<rich::CHARFORMAT2W>() as u32;
        format.Base.dwMask = rich::CFM_COLOR;
        format.Base.crTextColor = windows::Win32::Foundation::COLORREF(gdi::rgb(tone::INK));
        for scope in [rich::SCF_DEFAULT, rich::SCF_ALL] {
            SendMessageW(
                field,
                rich::EM_SETCHARFORMAT,
                scope as usize,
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
        for ((tool, _, _), text) in TOOLS.iter().zip(&self.tips) {
            let mut info: TTTOOLINFOW = zeroed();
            info.cbSize = size_of::<TTTOOLINFOW>() as u32;
            info.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
            info.hwnd = h;
            info.uId = GetDlgItem(h, tool.id()) as usize;
            info.lpszText = text.as_ptr() as *mut u16;
            SendMessageW(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize);
        }
    }

    unsafe fn fonts(&self, h: HWND, dpi: i32) {
        let s = |n| gdi::scale(n, dpi);
        let factor = i32::from(visual::text_scale());
        let side = icon_size(dpi);
        *self.icons.borrow_mut() = TOOLS.map(|(tool, _, _)| icon_alpha(tool, side));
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
            make(20, 600),
            make(14, 400),
            make(12, 400),
            make(16, 400),
            make(14, 600),
        ];
        for (id, index) in [
            (TITLE, 0),
            (TARGET, 1),
            (COUNT, 2),
            (FIELD, 3),
            (STATUS, 1),
            (PREMIUM, 2),
        ]
        .into_iter()
        .chain(ACTIONS.map(|id| (id, 4)))
        {
            SendMessageW(GetDlgItem(h, id), WM_SETFONT, fonts[index] as usize, 0);
        }
        let tip = self.tooltip.get();
        if !tip.is_null() {
            SendMessageW(tip, WM_SETFONT, fonts[1] as usize, 0);
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, s(420) as isize);
        }
        for font in self.fonts.replace(fonts) {
            if !font.is_null() {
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
        self.heading_width.set(width(fonts[0], "Статья") + s(3));
        self.counter_width
            .set(width(fonts[2], &format!("{SOURCE_LIMIT} / {SOURCE_LIMIT}")) + s(12));
        self.premium_width.set(width(fonts[2], PREMIUM_HINT) + s(6));
        let labels = self.labels();
        self.actions.set(std::array::from_fn(|i| {
            width(fonts[4], labels[i]) + s(if i == 3 { 44 } else { 24 })
        }));
        ReleaseDC(h, dc);
    }

    unsafe fn layout(&self, h: HWND) {
        let mut r: RECT = zeroed();
        GetClientRect(h, &mut r);
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);
        let compact = r.right < s(660) || r.bottom < s(500);
        let large = visual::text_scale() > 110;
        let pad = s(if compact { 18 } else { 24 });
        let inner = (r.right - pad * 2).max(1);
        let put = |id, x, y, w: i32, height: i32| {
            MoveWindow(GetDlgItem(h, id), x, y, w.max(1), height.max(1), 0);
        };

        // Reserve the largest count, so typing cannot shift the destination.
        let head_y = s(if compact { 12 } else { 17 });
        let head_h = s(if large { 36 } else { 30 });
        let title = self.heading_width.get();
        let count = self.counter_width.get();
        let target = pad + title + s(22);
        let counter = r.right - pad - count;
        put(TITLE, pad, head_y, title, head_h);
        put(
            TARGET,
            target,
            head_y + s(2),
            counter - target - s(12),
            head_h,
        );
        put(COUNT, counter, head_y + s(2), count, head_h);

        // Independent, generous native hit areas. Only the three group breaks
        // consume extra space, irrespective of label length or the UI language.
        let mut y = head_y + head_h + s(if compact { 5 } else { 10 });
        let tool_h = s(if large { 42 } else { 40 });
        let gap = s(16);
        let step = s(if large { 46 } else { 44 }).min((inner - 3 * gap) / 9);
        // A chat name is untrusted and may be truncated. Keep the publication
        // requirement independent, visible in full even on the smallest view.
        if self.needs_premium {
            let hint = self.premium_width.get();
            if 9 * step + 3 * gap + s(20) + hint <= inner {
                put(PREMIUM, r.right - pad - hint, y, hint, tool_h);
            } else {
                let height = s(if large { 24 } else { 22 });
                put(PREMIUM, pad, y, inner, height);
                y += height + s(4);
            }
        }
        let mut x = pad;
        let mut separators: [RECT; 3] = zeroed();
        let mut group = 0;
        for (i, (tool, _, _)) in TOOLS.iter().enumerate() {
            if matches!(i, 3 | 5 | 8) {
                let left = x + gap / 2;
                let top = y + (tool_h - s(18)) / 2;
                separators[group] = RECT {
                    left,
                    top,
                    right: left + s(1).max(1),
                    bottom: top + s(18),
                };
                group += 1;
                x += gap;
            }
            put(tool.id(), x, y, step, tool_h);
            x += step;
        }
        self.separators.set(separators);

        let widths = self.actions.get();
        let button_h = s(if large { 46 } else { 42 });
        let gap = s(10);
        let mut bottom = r.bottom - s(if compact { 14 } else { 20 }) - button_h;
        if widths.iter().sum::<i32>() + 3 * gap > inner {
            for i in [2, 0] {
                let left = widths[i].min((inner - gap) / 2);
                let right = widths[i + 1].min(inner - gap - left);
                put(ACTIONS[i], pad, bottom, left, button_h);
                put(ACTIONS[i + 1], pad + inner - right, bottom, right, button_h);
                if i == 2 {
                    bottom -= button_h + s(6);
                }
            }
        } else {
            let mut right = r.right - pad;
            for i in (0..4).rev() {
                let x = if i == 0 { pad } else { right - widths[i] };
                put(ACTIONS[i], x, bottom, widths[i], button_h);
                right = x - gap;
            }
        }

        let margin = s(if compact { 12 } else { 18 });
        let mut editor_bottom = bottom - margin;
        if self.issue.get() {
            let note_h = s(if large { 30 } else { 26 });
            let note_y = bottom - note_h - s(6);
            put(STATUS, pad + s(4), note_y, inner - s(8), note_h);
            editor_bottom = note_y - s(5);
        }
        let b = RECT {
            left: pad,
            top: y + tool_h + s(if compact { 7 } else { 10 }),
            right: r.right - pad,
            bottom: editor_bottom,
        };
        self.bounds.set(b);
        let start = s(if compact { 18 } else { 24 });
        let end = s(if compact { 12 } else { 16 });
        let inset = s(if compact { 14 } else { 20 });
        put(
            FIELD,
            b.left + start,
            b.top + inset,
            b.right - b.left - start - end,
            b.bottom - b.top - 2 * inset,
        );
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
        let b = self.bounds.get();
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, gdi::rgb(tone::BASE));
        FillRect(dc, &r, brush);
        SetDCBrushColor(dc, gdi::rgb(tone::OUTLINE));
        for separator in self.separators.get() {
            FillRect(dc, &separator, brush);
        }
        if !self.destination.trim().is_empty() {
            let left = b.left + self.heading_width.get() + s(10);
            let mut rect = zeroed();
            GetWindowRect(GetDlgItem(h, TARGET), &mut rect);
            MapWindowPoints(null_mut(), h, (&mut rect as *mut RECT).cast(), 2);
            let top = (rect.top + rect.bottom - s(4)) / 2;
            gdi::rounded(
                dc,
                RECT {
                    left,
                    top,
                    right: left + s(4),
                    bottom: top + s(4),
                },
                s(2),
                tone::SOFT,
                tone::BASE,
            );
        }
        if b.bottom <= b.top || RectVisible(dc, &b) == 0 {
            return;
        }
        let focus = GetFocus() == GetDlgItem(h, FIELD);
        let edge = if self.issue.get() {
            tone::DANGER
        } else if focus {
            tone::ACCENT
        } else {
            tone::LINE
        };
        gdi::outlined(
            dc,
            b,
            s(18),
            tone::BUBBLE,
            tone::BASE,
            edge,
            s(if focus { 2 } else { 1 }),
        );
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
            if id == SUBMIT {
                // A dialog manager changes BS_DEFPUSHBUTTON as the user tabs
                // through the controls. Publication stays the primary action.
                visual::ButtonStyle {
                    primary: true,
                    disabled,
                    focused,
                    hot,
                    pressed,
                    ..Default::default()
                }
                .paint(dc, r, dpi);
            } else {
                let fill = if pressed {
                    tone::PICKED
                } else if hot {
                    tone::HOVER
                } else {
                    tone::BASE
                };
                let ink = if disabled {
                    tone::SOFT
                } else if pressed || hot || focused || matches!(id, DRAFT | PREVIEW) {
                    tone::ACCENT
                } else {
                    tone::SECONDARY
                };
                let mut shape = r;
                if tool.is_some() {
                    let size = (r.bottom - s(3)).min(r.right - s(2));
                    let x = (r.right - size) / 2;
                    let y = (r.bottom - size) / 2;
                    shape = RECT {
                        left: x,
                        top: y,
                        right: x + size,
                        bottom: y + size,
                    };
                }
                let radius = (shape.bottom - shape.top) / 2;
                if focused || (hot && visual::high_contrast()) {
                    gdi::outlined(dc, shape, radius, fill, tone::BASE, tone::ACCENT, s(2));
                    if visual::high_contrast() {
                        InflateRect(&mut shape, -s(3), -s(3));
                        DrawFocusRect(dc, &shape);
                    }
                } else if hot || pressed {
                    gdi::rounded(dc, shape, radius, fill, tone::BASE);
                }
                if let Some(i) = tool {
                    draw_icon(dc, r, icon_size(dpi), &self.icons.borrow()[i], ink, fill);
                    RestoreDC(dc, saved);
                    return;
                }
                let fg = if disabled && visual::high_contrast() {
                    GetSysColor(COLOR_GRAYTEXT)
                } else {
                    gdi::rgb(ink)
                };
                SetTextColor(dc, fg);
            }
        } else {
            let c = match id {
                TITLE => tone::INK,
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

    unsafe fn changed(&self, h: HWND) {
        let count = length(GetDlgItem(h, FIELD));
        if self.count.replace(count) != count {
            let label = format!("{count} / {SOURCE_LIMIT}");
            SetWindowTextW(GetDlgItem(h, COUNT), wide(&label).as_ptr());
            for id in [PREVIEW, SUBMIT] {
                let b = GetDlgItem(h, id);
                let enabled = count > 0 && count <= SOURCE_LIMIT;
                if (IsWindowEnabled(b) != 0) != enabled {
                    EnableWindow(b, i32::from(enabled));
                }
            }
        }
        if self.issue.get() {
            self.hint(h, None);
        }
    }

    unsafe fn finish(&self, h: HWND, result: Option<ResultDraft>) {
        if self.closing.replace(true) {
            return;
        }
        self.ready.set(false);
        let field = GetDlgItem(h, FIELD);
        if !field.is_null() {
            SetWindowTextW(field, w!(""));
            SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
        }
        let code = if result.is_some() { IDOK } else { IDCANCEL };
        self.result.set(result);
        EndDialog(h, code as isize);
    }

    unsafe fn valid(&self, h: HWND) -> bool {
        if self.closing.get() {
            return false;
        }
        if (self.current)() {
            return true;
        }
        self.finish(h, None);
        false
    }

    unsafe fn cancel(&self, h: HWND) {
        self.cancel_with(h, || {
            modal::guarded_confirm_danger(
                h,
                "Закрыть без сохранения?",
                "Изменения в статье будут потеряны. Чтобы оставить их, вернись в редактор и выбери «В черновик».",
                "Не сохранять",
                self.current,
            )
        });
    }

    unsafe fn cancel_with(&self, h: HWND, confirm: impl FnOnce() -> bool) {
        if !self.valid(h) || self.nested.get() {
            return;
        }
        let field = GetDlgItem(h, FIELD);
        if read(field).as_deref() != Some(self.initial) {
            self.nested.set(true);
            let discard = confirm();
            self.nested.set(false);
            if !self.valid(h) || !discard {
                return;
            }
        }
        self.finish(h, None);
    }

    unsafe fn command(&self, h: HWND, id: i32) {
        if !self.ready.get() || !self.valid(h) || self.nested.get() {
            return;
        }
        if id == IDCANCEL {
            self.cancel(h);
            return;
        }
        if self.composing.get() {
            return;
        }
        let field = GetDlgItem(h, FIELD);
        let Some(mut text) = read(field) else {
            self.hint(
                h,
                Some("Не удалось прочитать весь текст. Проверь длину статьи."),
            );
            return;
        };
        if let Some((tool, _, _)) = TOOLS.iter().find(|(t, _, _)| t.id() == id) {
            if let Some(change) = format_change(&text, selection(field), *tool) {
                replace(field, change);
            } else {
                self.hint(h, Some(OVERFLOW));
            }
        } else if id == DRAFT {
            self.finish(
                h,
                Some(ResultDraft {
                    text,
                    submit: false,
                }),
            );
            return;
        } else if matches!(id, PREVIEW | SUBMIT) {
            if text.trim().is_empty() {
                self.hint(h, Some("Введи текст статьи."));
                return;
            }
            self.nested.set(true);
            let result = if id == PREVIEW {
                (self.preview)(&text)
            } else {
                (self.check)(&text)
            };
            self.nested.set(false);
            if !self.valid(h) {
                crate::config::wipe(&mut text);
                return;
            }
            match result {
                Ok(()) if id == SUBMIT => {
                    self.finish(h, Some(ResultDraft { text, submit: true }));
                    return;
                }
                Ok(()) => self.hint(h, None),
                Err(error) => {
                    self.hint(h, Some(&error));
                    if IsWindowVisible(h) != 0 {
                        self.nested.set(true);
                        modal::guarded_text(h, "Проверь статью", &error, "Закрыть", self.current);
                        self.nested.set(false);
                    }
                }
            }
        }
        crate::config::wipe(&mut text);
        if self.valid(h) && IsWindowVisible(h) != 0 {
            SetFocus(field);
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
        0x4b => Some(Tool::Link.id()),
        0x50 => Some(PREVIEW),
        0x53 => Some(DRAFT),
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
    if matches!(msg, WM_SETTEXT | WM_SETFONT | WM_THEMECHANGED) {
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
    let ctrl = || {
        GetKeyState(VK_CONTROL as i32) < 0
            && GetKeyState(VK_MENU as i32) >= 0
            && GetKeyState(VK_SHIFT as i32) >= 0
    };
    match msg {
        WM_IME_STARTCOMPOSITION => d.composing.set(true),
        WM_IME_ENDCOMPOSITION => d.composing.set(false),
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
            if let Some(command) = shortcut(wp as u16) {
                if lp & (1 << 30) == 0 {
                    PostMessageW(GetParent(field), SHORTCUT, command as usize, 0);
                }
                return 0;
            }
        }
        WM_CHAR if !d.composing.get() && ctrl() && matches!(wp, 2 | 9 | 11 | 16 | 19) => return 0,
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
            right: gdi::scale(510, dpi),
            bottom: gdi::scale(390, dpi),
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
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE if d.ready.get() => {
            visual::native_theme(GetDlgItem(h, FIELD));
            visual::native_theme(d.tooltip.get());
            d.colors(h);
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
                .chain([FIELD, PREVIEW, DRAFT])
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
mod tests {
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
        SendMessageW(h, WM_COMMAND, id as usize, GetDlgItem(h, id) as isize);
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
            if id >= FIRST_TOOL {
                assert_eq!(*row.get_or_insert((r.top, r.bottom)), (r.top, r.bottom));
                assert!(r.bottom < body.top);
            } else if id == PREMIUM {
                assert!(r.right - r.left >= editor.premium_width.get() && r.bottom < body.top);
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
            let editor = Editor::new(
                sample,
                "Походы · Маршруты",
                false,
                true,
                &|| true,
                &preview,
                &|_| Ok(()),
            );
            let h = open(&editor);
            assert_eq!(
                SendMessageW(editor.tooltip.get(), TTM_GETTOOLCOUNT, 0, 0),
                TOOLS.len() as isize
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
            size(900, 668);
            check_layout(h);
            assert_eq!(read(field).as_deref(), Some(sample));
            assert_eq!(length(field), units(sample));
            let a = units("# Маршрут вдоль берега\n\nНачнём у маяка 🌊 и ");
            select(field, a..a + 7);
            click(h, Tool::Bold.id());
            assert!(read(field).unwrap().contains("**пройдём**"));
            assert_eq!(selection(field), a + 2..a + 9);
            crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor");
            SendMessageW(field, EM_UNDO, 0, 0);
            assert_eq!(read(field).as_deref(), Some(sample));
            click(h, PREVIEW);
            assert_eq!(count.get(), 1);
            assert!(!editor.closing.get() && editor.result.take().is_none());
            visual::set_text_scale(130);
            editor.fonts(h, dpi);
            size(710, 465);
            visual::refresh(2);
            SendMessageW(h, WM_THEMECHANGED, 0, 0);
            check_layout(h);
            crate::settings::test_window_snapshot(h, "Hadal-Markdown-Editor-Light-130");
            size(530, 434);
            editor.hint(h, Some("Проверь ссылку в начале статьи."));
            check_layout(h);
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
}
