//! A transient owner-drawn menu. It never takes keyboard focus from the editor.
use crate::gdi::*;
use std::{
    cell::Cell,
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

use crate::visual_system::tone::{self, INK, MENU as BASE, OUTLINE as EDGE};
mod layout;
mod paint;
#[cfg(test)]
mod tests;
use layout::RowText;
const PAD: i32 = 6;
const ROW: i32 = 34; // reaction and formatting cells
const RADIUS: i32 = 12;
const RIGHT_PAD: i32 = 16;
const SEPARATOR: i32 = 7;
const MIN_THUMB: i32 = 18;
const NONE: usize = usize::MAX;
const QUICK_HINT: i32 = 24;
const FOLDER_COLUMNS: usize = 6;
const FOLDER_CELL: i32 = 40;

fn glyph(id: usize, label: &str) -> &'static str {
    match id {
        1 => "\u{e97a}",
        2 => "\u{e70f}",
        3 => "\u{e8c8}",
        4 => "\u{e71b}",
        5 => "\u{e74d}",
        15 => "\u{e8f2}",
        16 | 4380 => "\u{e899}",
        17 => "\u{e8bd}",
        18 | 4350 | 4351 => "\u{e8a7}",
        6 if label.starts_with("Снять") => "\u{e739}",
        6 => "\u{e73a}",
        7 => "\u{e792}",
        8 => "\u{e896}",
        9 => "\u{e711}",
        10 => "\u{e8c8}",
        11 if label.contains("видео") => "\u{e714}",
        11 => "\u{eb9f}",
        12 if label.starts_with("Откреп") => "\u{e77a}",
        12 => "\u{e718}",
        13 => "\u{e72a}",
        14 => "\u{e739}",
        201 => "\u{e73e}",
        202 => "\u{e74d}",
        203 => "\u{e8f2}",
        300 => "\u{e7b8}",
        301 => "\u{e7a7}",
        302 => "\u{e8b7}",
        303 => "\u{e70f}",
        304 => "\u{e8bd}",
        305 => "\u{e8a1}",
        1601 => "\u{e8bd}", // reply with quote
        1610 => "\u{e72e}", // safe preview (no hidden content)
        4352 => "\u{e717}",
        4370 | 4460 => "\u{e8a7}",
        4371 => "\u{e720}",
        4381 | 4405 => "\u{e716}",
        4382 => "\u{e711}",
        4383 => "\u{e734}",
        4410 => "\u{e81c}",
        4413 => "\u{e783}",
        4472 => "\u{e8c1}",
        4480 => "\u{e8fd}",
        4481 => "\u{e721}",
        4482 => "\u{e8c8}", // copy code
        4491 => "\u{e71b}",
        4671 => "\u{e896}", // export
        8000 | 8100..=8199 => "\u{e710}",
        8200..=8299 => "\u{e738}",
        1000..=1999 => "\u{e8b7}",
        2000..=2999 => "\u{e73e}",
        _ => "",
    }
}

#[derive(Clone)]
enum Kind {
    Action,
    Folder { icon: &'static str, checked: bool },
    EditorAction { enabled: bool, checked: bool },
    QuickStyle { glyph: &'static str, checked: bool },
    MessageAction { icon: &'static str, danger: bool },
    Reaction(String),
    Separator,
}
#[derive(Clone)]
struct MenuItem {
    id: usize,
    label: String,
    kind: Kind,
}
fn actions(items: &[(usize, String)], message: bool) -> Vec<MenuItem> {
    items
        .iter()
        .map(|(id, label)| MenuItem {
            id: *id,
            label: label.clone(),
            kind: if *id == 0 {
                Kind::Separator
            } else if message {
                Kind::MessageAction {
                    icon: glyph(*id, label),
                    danger: matches!(*id, 5 | 4382),
                }
            } else {
                Kind::Action
            },
        })
        .collect()
}
fn reactions(keys: &[String], label: impl Fn(&str) -> String) -> Vec<MenuItem> {
    keys.iter()
        .take(6)
        .enumerate()
        .map(|(i, k)| MenuItem {
            id: 100 + i,
            label: label(k),
            kind: Kind::Reaction(k.clone()),
        })
        .collect()
}
struct Slot<'a> {
    kind: &'a Kind,
    ready: Cell<bool>,
    id: usize,
    label: &'a str,
    text: RowText<'a>,
    x: i32,
    y: i32,
    w: i32,
    line: bool,
    h: i32,
    text_h: i32,
}

struct Menu<'a> {
    app: Option<&'a crate::App>,
    scope: Option<(Option<String>, Option<i64>, serde_json::Value)>,
    opened: std::time::Instant,
    g: Geo,
    slots: Vec<Slot<'a>>,
    reactions: usize,
    cells: usize,
    columns: usize,
    hint_y: Option<i32>,
    hint_h: i32,
    text_left: i32,
    overflow: i32,
    offset: Cell<i32>,
    hot: Cell<usize>,
    keyboard: Cell<bool>,
    closed: Cell<bool>,
    access_choice: Cell<Option<usize>>,
    fonts: Fonts,
}

impl Menu<'_> {
    fn scope_valid(&self) -> bool {
        self.app.is_none_or(|a| {
            !a.locked.get()
                && self.scope.as_ref().is_some_and(|s| {
                    *s == (
                        a.profile().map(|p| p.id),
                        a.model.borrow().current_id(),
                        a.current_topic_target(),
                    )
                })
        })
    }

    unsafe fn scroll(&self, hwnd: HWND, value: i32) {
        let next = value.clamp(0, self.overflow);
        if self.offset.replace(next) != next {
            self.hot.set(NONE);
            self.keyboard.set(false);
            InvalidateRect(hwnd, null(), 0);
            crate::accessibility::popup_event(hwnd, 0x800b, 0);
        }
    }

    unsafe fn track(&self, hwnd: HWND) -> usize {
        let mut msg: MSG = zeroed();
        let mut pressed = NONE;
        let mut drag = None;
        let mut wheel = 0;
        let mut pointer: POINT = zeroed();
        GetCursorPos(&mut pointer);
        while !self.closed.get() && GetCapture() == hwnd && self.scope_valid() {
            if let Some(choice) = self.access_choice.take() {
                if self.scope_valid() {
                    return choice;
                } else {
                    break;
                }
            }
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => break,
                0 => {
                    PostQuitMessage(msg.wParam as i32);
                    break;
                }
                _ => {}
            }
            if let Some(choice) = self.access_choice.take() {
                if self.scope_valid() {
                    return choice;
                } else {
                    break;
                }
            }
            if self.closed.get() || GetCapture() != hwnd {
                DispatchMessageW(&msg);
                break;
            }
            match msg.message {
                WM_KEYDOWN => match msg.wParam as u16 {
                    VK_ESCAPE | VK_APPS => break,
                    VK_RETURN | VK_SPACE => {
                        if let Some(s) = self
                            .slots
                            .get(self.hot.get())
                            .filter(|slot| slot.ready.get() && self.scope_valid())
                        {
                            return s.id;
                        }
                    }
                    key @ (VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END
                    | VK_NEXT | VK_PRIOR) => {
                        pressed = NONE;
                        drag = None;
                        let next = if key == VK_TAB {
                            self.tab(GetKeyState(VK_SHIFT as i32) < 0)
                        } else {
                            self.next(key)
                        };
                        if next != NONE && (next != self.hot.get() || !self.keyboard.get()) {
                            let old = self.hot.get();
                            let offset = self.offset.get();
                            self.focus(next);
                            crate::accessibility::popup_event(hwnd, 0x8005, (next + 1) as i32);
                            self.redraw_focus(hwnd, old, offset);
                        }
                    }
                    _ => {}
                },
                WM_KEYUP | WM_CHAR | WM_CONTEXTMENU | WM_RBUTTONUP => {}
                WM_SYSKEYDOWN | WM_SYSCHAR | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => break,
                WM_MOUSEWHEEL => {
                    let delta = (msg.wParam >> 16) as i16 as i32;
                    wheel += delta * ROW * 2;
                    let offset = (self.offset.get() - wheel / 120).clamp(0, self.overflow);
                    wheel %= 120;
                    if offset != self.offset.get() {
                        pressed = NONE;
                        drag = None;
                        self.scroll(hwnd, offset);
                        let mut pt = msg.pt;
                        if ScreenToClient(hwnd, &mut pt) != 0 {
                            self.hot.set(self.hit(pt.x, pt.y));
                        }
                    }
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    if msg.message == WM_MOUSEMOVE
                        && self.keyboard.get()
                        && pointer.x == msg.pt.x
                        && pointer.y == msg.pt.y
                    {
                        continue;
                    }
                    pointer = msg.pt;
                    let x = msg.lParam as i16 as i32;
                    let y = (msg.lParam >> 16) as i16 as i32;
                    if let Some(grab) = drag {
                        let offset = self.scrollbar().drag(self.g.hit_unit(y), grab, MIN_THUMB);
                        self.scroll(hwnd, self.overflow - offset);
                        if msg.message == WM_LBUTTONUP {
                            drag = None;
                        }
                        continue;
                    }
                    if msg.message == WM_LBUTTONDOWN
                        && msg.hwnd == hwnd
                        && self.overflow > 0
                        && (self.g.s(self.g.w - PAD)..self.g.s(self.g.w)).contains(&x)
                        && (self.g.s(PAD)..self.g.s(self.g.h - PAD)).contains(&y)
                    {
                        let range = self.scrollbar();
                        let (top, h) = range.thumb(MIN_THUMB);
                        let row = self.g.hit_unit(y);
                        pressed = NONE;
                        if (top..top + h).contains(&row) {
                            drag = Some(row - top);
                        } else {
                            self.scroll(hwnd, self.overflow - range.track(row, MIN_THUMB));
                        }
                        continue;
                    }
                    let hit = if msg.hwnd == hwnd {
                        self.hit(x, y)
                    } else {
                        NONE
                    };
                    let old = self.hot.replace(hit);
                    if self.keyboard.replace(false) || old != hit {
                        self.redraw_focus(hwnd, old, self.offset.get());
                    }
                    if msg.message == WM_LBUTTONDOWN {
                        if hit == NONE {
                            if msg.hwnd != hwnd
                                || x < 0
                                || y < 0
                                || x >= self.g.s(self.g.w)
                                || y >= self.g.s(self.g.h)
                            {
                                break;
                            }
                            pressed = NONE;
                            continue;
                        }
                        pressed = if self.slots[hit].ready.get() {
                            hit
                        } else {
                            NONE
                        };
                    } else if msg.message == WM_LBUTTONUP && pressed != NONE {
                        return if hit == pressed
                            && self.slots[hit].ready.get()
                            && self.scope_valid()
                        {
                            self.slots[hit].id
                        } else {
                            0
                        };
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        0
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu;
    let Some(menu) = raw.as_ref() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_GETOBJECT => crate::accessibility::popup_object(hwnd, wp, lp)
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp)),
        WM_TIMER if wp == 1 => {
            if !menu.scope_valid() {
                menu.closed.set(true);
                PostMessageW(hwnd, WM_NULL, 0, 0);
            } else {
                for slot in &menu.slots[..menu.reactions] {
                    if matches!(slot.kind, Kind::Reaction(k) if crate::social::custom_id(k).is_some())
                    {
                        let [x, y, w, h] = menu.visible_rect(slot);
                        if h > 0 {
                            InvalidateRect(hwnd, &menu.g.rect(x, y, w, h), 0);
                        }
                    }
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PRINTCLIENT => {
            let g = menu.g;
            menu.draw(wp as HDC, g.rect(0, 0, g.w, g.h));
            0
        }
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let ready = || {
                menu.slots[..menu.reactions]
                    .iter()
                    .take(6)
                    .fold(0u8, |bits, s| bits << 1 | u8::from(s.ready.get()))
            };
            let before = ready();
            menu.draw(dc, ps.rcPaint);
            EndPaint(hwnd, &ps);
            let mut changed = before ^ ready();
            for i in (0..menu.reactions.min(6)).rev() {
                if changed == 0 {
                    break;
                }
                if changed & 1 != 0 {
                    crate::accessibility::popup_event(hwnd, 0x800a, (i + 1) as i32);
                }
                changed >>= 1;
            }
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ACTIVATEAPP if wp != 0 => DefWindowProcW(hwnd, msg, wp, lp),
        WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE | WM_DPICHANGED | WM_ACTIVATEAPP
        | WM_DESTROY => {
            // A sent (rather than queued) message may arrive inside GetMessage.
            if !menu.closed.replace(true) {
                PostMessageW(null_mut(), WM_NULL, 0, 0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn anchor(at: i32, size: i32, lo: i32, hi: i32, gap: i32) -> i32 {
    let after = at + gap;
    let before = at - gap - size;
    let origin = if after + size <= hi || (before < lo && hi - at >= at - lo) {
        after
    } else {
        before
    };
    origin.max(lo).min(hi - size)
}

/// Coordinates are client pixels of the owner. Release all RefCell borrows first:
/// while tracking the menu the owner continues to receive paint and worker messages.
pub unsafe fn show(owner: HWND, items: &[(usize, String)], x: i32, y: i32) -> usize {
    show_impl(owner, &actions(items, false), None, None, x, y)
}
/// Native menu rows reserve aligned checkmarks, have actual disabled state,
/// and use the exact same keyboard/hit geometry and MSAA provider as message menus.
pub(crate) struct EditorRow {
    pub id: usize,
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
}
pub(crate) unsafe fn editor(
    app: &crate::App,
    rows: &[EditorRow],
    quick: &[(usize, &'static str, String, bool)],
    x: i32,
    y: i32,
) -> usize {
    editor_impl(app, rows, quick, None, x, y)
}
/// Restore the same action by its ID after rebuilding a multi-select menu.
pub(crate) unsafe fn editor_focused(
    app: &crate::App,
    rows: &[EditorRow],
    focus: Option<usize>,
    x: i32,
    y: i32,
) -> usize {
    editor_impl(app, rows, &[], focus, x, y)
}
unsafe fn editor_impl(
    app: &crate::App,
    rows: &[EditorRow],
    quick: &[(usize, &'static str, String, bool)],
    focus: Option<usize>,
    x: i32,
    y: i32,
) -> usize {
    let mut items = quick
        .iter()
        .map(|(id, glyph, label, checked)| MenuItem {
            id: *id,
            label: label.clone(),
            kind: Kind::QuickStyle {
                glyph,
                checked: *checked,
            },
        })
        .collect::<Vec<_>>();
    items.extend(rows.iter().map(|r| MenuItem {
        id: r.id,
        label: r.label.clone(),
        kind: if r.id == 0 {
            Kind::Separator
        } else {
            Kind::EditorAction {
                enabled: r.enabled,
                checked: r.checked,
            }
        },
    }));
    show_impl(app.hwnd, &items, Some(app), focus, x, y)
}
fn folder_items(current: Option<&str>) -> Vec<MenuItem> {
    use crate::folder_icons::{LABELS, NAMES};
    let mut items = NAMES
        .iter()
        .enumerate()
        .map(|(i, &icon)| MenuItem {
            id: i + 2,
            label: LABELS[i].into(),
            kind: Kind::Folder {
                icon,
                checked: current == Some(icon),
            },
        })
        .collect::<Vec<_>>();
    items.push(MenuItem {
        id: 1,
        label: "Автоматически".into(),
        kind: Kind::EditorAction {
            enabled: true,
            checked: current.is_none(),
        },
    });
    items
}
pub(crate) unsafe fn folder_icon(
    app: &crate::App,
    current: Option<&str>,
    x: i32,
    y: i32,
) -> Option<Option<&'static str>> {
    let items = folder_items(current);
    use crate::folder_icons::NAMES;
    let focus = NAMES
        .iter()
        .position(|&s| Some(s) == current)
        .map(|i| i + 2)
        .unwrap_or(1);
    match show_impl(app.hwnd, &items, Some(app), Some(focus), x, y) {
        0 => None,
        1 => Some(None),
        id => NAMES.get(id - 2).map(|&name| Some(name)),
    }
}

/// A caller explicitly identifies destructive actions in its own namespace.
pub unsafe fn show_danger(
    owner: HWND,
    items: &[(usize, String)],
    danger: &[usize],
    x: i32,
    y: i32,
) -> usize {
    let mut rows = actions(items, false);
    for item in &mut rows {
        if !matches!(item.kind, Kind::Separator) && danger.contains(&item.id) {
            item.kind = Kind::MessageAction {
                icon: "\u{e74d}",
                danger: true,
            };
        }
    }
    show_impl(owner, &rows, None, None, x, y)
}

/// A local character picker uses the reaction grid's navigation and MSAA
/// geometry without a session, a worker, or any message action identifiers.
pub(crate) unsafe fn emoji_grid(owner: HWND, keys: &[&str], x: i32, y: i32) -> Option<usize> {
    let rows = keys
        .iter()
        .enumerate()
        .map(|(index, &key)| MenuItem {
            id: index + 1,
            label: key.into(),
            kind: Kind::Reaction(key.into()),
        })
        .collect::<Vec<_>>();
    show_impl(owner, &rows, None, None, x, y).checked_sub(1)
}

pub unsafe fn message(
    app: &crate::App,
    items: &[(usize, String)],
    keys: &[String],
    x: i32,
    y: i32,
) -> usize {
    let mut rows = reactions(keys, |key| app.reaction_label(key));
    rows.extend(actions(items, true));
    show_impl(app.hwnd, &rows, Some(app), None, x, y)
}
unsafe fn show_impl(
    owner: HWND,
    items: &[MenuItem],
    app: Option<&crate::App>,
    focus: Option<usize>,
    x: i32,
    y: i32,
) -> usize {
    #[cfg(test)]
    if let Some(choice) = TEST_CHOICE.take() {
        assert!(
            choice == 0
                || items.iter().any(|i| i.id == choice
                    && !matches!(i.kind, Kind::EditorAction { enabled: false, .. }))
        );
        TEST_MENU.with(|m| *m.borrow_mut() = items.to_vec());
        return choice;
    }
    #[cfg(test)]
    if crate::check::headless_popup_guard() {
        panic!(
            "Unexpected unconfigured native popup in hidden scenario; choice IDs {:?}",
            items.iter().map(|i| i.id).collect::<Vec<_>>()
        );
    }
    let mut point = POINT { x, y };
    if !items.iter().any(|i| !matches!(i.kind, Kind::Separator))
        || IsWindow(owner) == 0
        || ClientToScreen(owner, &mut point) == 0
    {
        return 0;
    }
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) == 0
    {
        return 0;
    }
    let work = monitor.rcWork;
    let class = w!("Hadal.MessagePopup");
    let instance = GetModuleHandleW(null());
    let arrow = LoadCursorW(null_mut(), IDC_ARROW);
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        hCursor: arrow,
        lpszClassName: class,
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return 0;
    }
    let title = if app.is_none() && items.iter().all(|i| matches!(i.kind, Kind::Reaction(_))) {
        w!("Вставить эмодзи")
    } else if items
        .iter()
        .any(|i| matches!(i.kind, Kind::MessageAction { .. }))
    {
        w!("Действия с сообщением")
    } else {
        w!("Действия")
    };
    // Get the DPI of the monitor under the pointer even if the owner spans two displays.
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        class,
        title,
        WS_POPUP,
        point.x,
        point.y,
        1,
        1,
        owner,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return 0;
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let margin = scale(5, dpi);
    let max_w = (work.right - work.left - margin * 2) * 96 / dpi;
    let max_h = (work.bottom - work.top - margin * 2) * 96 / dpi;
    if max_w < 128 || max_h < ROW + 2 * PAD {
        DestroyWindow(hwnd);
        return 0;
    }
    let menu = Menu::new(items, app, dpi, max_w, max_h);
    if let Some(i) = focus.and_then(|id| menu.slots.iter().position(|s| s.id == id)) {
        menu.focus(i);
    }
    let g = menu.g;
    let (width, height) = (g.s(g.w), g.s(g.h));
    let x = anchor(
        point.x,
        width,
        work.left + margin,
        work.right - margin,
        g.s(3),
    );
    let y = anchor(
        point.y,
        height,
        work.top + margin,
        work.bottom - margin,
        g.s(3),
    );
    let d = g.s(RADIUS * 2);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, d, d);
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&menu as *const Menu) as isize);
    let result = if SetWindowPos(
        hwnd,
        HWND_TOP,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
    ) != 0
        && !menu.closed.get()
    {
        UpdateWindow(hwnd);
        SetCapture(hwnd);
        SetCursor(arrow);
        crate::accessibility::popup_event(hwnd, 0x0006, 0);
        if menu.hot.get() != NONE {
            crate::accessibility::popup_event(hwnd, 0x8005, (menu.hot.get() + 1) as i32);
        }
        if app.is_some() {
            SetTimer(hwnd, 1, 120, None);
        }
        let choice = menu.track(hwnd);
        KillTimer(hwnd, 1);
        crate::accessibility::popup_event(hwnd, 0x0007, 0);
        choice
    } else {
        0
    };
    menu.closed.set(true);
    if GetCapture() == hwnd {
        ReleaseCapture();
    }
    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == (&menu as *const Menu) as isize {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        DestroyWindow(hwnd);
    }
    if IsWindow(owner) != 0 {
        result
    } else {
        0
    }
}

#[cfg(test)]
thread_local! {
    static TEST_CHOICE:Cell<Option<usize>>=const{Cell::new(None)};
    static TEST_MENU:std::cell::RefCell<Vec<MenuItem>>=const{std::cell::RefCell::new(Vec::new())};
}
#[cfg(test)]
pub fn choose_for_test(id: usize) {
    TEST_CHOICE.set(Some(id));
}
#[cfg(test)]
pub unsafe fn draw_for_test(dc: HDC, dpi: i32, x: i32, y: i32) {
    TEST_MENU.with(|list| {
        let items = list.borrow();
        let menu = Menu::new(&items, None, dpi, 340, 520);
        assert!(menu.slots.iter().any(|s| s.id == 7));
        menu.focus(menu.reactions);
        let g = menu.g;
        let saved = SaveDC(dc);
        let mut bounds: RECT = zeroed();
        GetClipBox(dc, &mut bounds);
        let left = g.s(x).min(bounds.right - g.s(g.w + 8)).max(bounds.left);
        let top = g.s(y).min(bounds.bottom - g.s(g.h + 8)).max(bounds.top);
        SetViewportOrgEx(dc, left, top, null_mut());
        let clip = CreateRoundRectRgn(
            left,
            top,
            left + g.s(g.w) + 1,
            top + g.s(g.h) + 1,
            g.s(RADIUS * 2),
            g.s(RADIUS * 2),
        );
        ExtSelectClipRgn(dc, clip, RGN_AND);
        DeleteObject(clip);
        menu.draw(dc, g.rect(0, 0, g.w, g.h));
        RestoreDC(dc, saved);
        GdiFlush();
    });
}

pub(crate) unsafe fn accessible_geo(hwnd: HWND) -> Option<Geo> {
    let menu = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu).as_ref()?;
    if menu.closed.get() {
        None
    } else {
        Some(menu.g)
    }
}
pub(crate) unsafe fn accessible_nodes(hwnd: HWND) -> Option<Vec<crate::accessibility::Node>> {
    let menu = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu).as_ref()?;
    if menu.closed.get() {
        return None;
    }
    Some(
        menu.slots
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = match s.kind {
                    Kind::Reaction(key) if crate::social::custom_id(key).is_some() => format!(
                        "Пользовательская реакция {}{}{}",
                        i + 1,
                        if s.label == "…" {
                            String::new()
                        } else {
                            format!(" · {}", s.label)
                        },
                        if s.ready.get() {
                            ""
                        } else {
                            " · предпросмотр недоступен"
                        }
                    ),
                    Kind::Reaction(_)
                        if menu.app.is_none() && menu.reactions == menu.slots.len() =>
                    {
                        format!("Эмодзи {}", s.label)
                    }
                    Kind::Reaction(_) => format!("Реакция {}", s.label),
                    Kind::EditorAction { enabled: false, .. } => {
                        format!("{} · недоступно", s.label)
                    }
                    Kind::Action if s.checked() => s.label.trim_start_matches("✓ ").to_owned(),
                    _ => s.label.to_owned(),
                };
                crate::accessibility::Node::new(
                    format!("slot:{i}"),
                    name,
                    menu.visible_rect(s),
                    0x0c,
                    s.checked(),
                    crate::accessibility::Action::Popup(i),
                )
            })
            .collect(),
    )
}
pub(crate) unsafe fn accessible_focus_key(hwnd: HWND) -> Option<String> {
    let menu = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu).as_ref()?;
    if menu.closed.get() || menu.hot.get() == NONE {
        None
    } else {
        Some(format!("slot:{}", menu.hot.get()))
    }
}
pub(crate) unsafe fn accessible_focus(hwnd: HWND, i: usize) -> bool {
    let Some(menu) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu).as_ref() else {
        return false;
    };
    if menu.closed.get() || i >= menu.slots.len() {
        return false;
    }
    menu.focus(i);
    crate::accessibility::popup_event(hwnd, 0x8005, (i + 1) as i32);
    InvalidateRect(hwnd, null(), 0);
    true
}
pub(crate) unsafe fn accessible_ready(hwnd: HWND, i: usize) -> bool {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu)
        .as_ref()
        .is_some_and(|menu| !menu.closed.get() && menu.slots.get(i).is_some_and(|s| s.ready.get()))
}
pub(crate) unsafe fn accessible_action(hwnd: HWND, i: usize) -> bool {
    let Some(menu) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu).as_ref() else {
        return false;
    };
    if menu.closed.get() || GetCapture() != hwnd {
        return false;
    }
    let Some(slot) = menu
        .slots
        .get(i)
        .filter(|s| s.ready.get() && menu.scope_valid())
    else {
        return false;
    };
    menu.access_choice.set(Some(slot.id));
    PostMessageW(hwnd, WM_NULL, 0, 0) != 0
}
#[test]
fn ordinary_menu_ids_never_become_reactions() {
    unsafe {
        let items = (100..112)
            .map(|i| (i, format!("item {i}")))
            .collect::<Vec<_>>();
        let items = actions(&items, false);
        let menu = Menu::new(&items, None, 96, 264, 600);
        assert_eq!(menu.reactions, 0);
        assert_eq!(menu.slots.len(), 12);
        assert_eq!(
            menu.slots.iter().map(|s| s.id).collect::<Vec<_>>(),
            (100..112).collect::<Vec<_>>()
        );
        assert!(menu.slots.iter().all(|s| matches!(s.kind, Kind::Action)));
    }
}

#[test]
fn menu_density_keeps_twelve_single_line_actions_on_a_short_page() {
    let rows = (1..=12)
        .map(|i| (i, format!("Действие {i}")))
        .collect::<Vec<_>>();
    let items = actions(&rows, false);
    let previous = crate::visual_system::text_scale();
    let compact = crate::visual_system::compact_density();
    for dpi in [96, 120, 144, 192] {
        for percent in [90, 100, 130] {
            crate::visual_system::set_text_scale(percent);
            let mut height = i32::MAX;
            for tight in [false, true] {
                crate::visual_system::set_compact_density(tight);
                let m = unsafe { Menu::new(&items, None, dpi, 340, 465) };
                assert_eq!(m.overflow, 0);
                assert!(m.g.h < height && m.slots.iter().all(|s| s.h >= s.text_h + 6));
                height = m.g.h;
            }
        }
    }
    crate::visual_system::set_text_scale(previous);
    crate::visual_system::set_compact_density(compact);
}

#[test]
fn keyboard_scroll_and_pointer_share_row_boundaries() {
    let rows = (1..=240)
        .map(|id| (id, format!("Участник {id}")))
        .collect::<Vec<_>>();
    let mut items = reactions(&["👍".to_owned(), "🔥".to_owned()], str::to_owned);
    items.extend(actions(&rows, false));
    for dpi in [96, 120, 144, 192] {
        let m = unsafe { Menu::new(&items, None, dpi, 276, 220) };
        for i in [0, 1, 2, 220, 241, 26, 0] {
            m.focus(i);
            assert!(m.keyboard.get());
            assert_eq!(m.hot.get(), i);
            let s = &m.slots[i];
            let r = m.g.rect(s.x, s.y - m.offset.get(), s.w, s.h);
            assert_eq!(m.hit(r.left, r.top), i);
            assert_eq!(m.hit(r.right - 1, r.bottom - 1), i);
            assert_ne!(m.hit(r.right, r.bottom - 1), i);
        }
    }
}

#[test]
fn explicit_reactions_have_separate_semantics() {
    unsafe {
        let keys = ["👍", "🔥", "❤️", "🤔", "😄", "👎"].map(str::to_owned);
        let mut items = reactions(&keys, str::to_owned);
        items.extend(actions(
            &[(15, "Выделить фрагмент".into()), (5, "Удалить".into())],
            true,
        ));
        let m = Menu::new(&items, None, 96, 264, 600);
        assert_eq!(m.reactions, 6);
        assert_eq!(m.slots.len(), 8);
        assert!(matches!(
            m.slots[6].kind,
            Kind::MessageAction { danger: false, .. }
        ));
        assert!(matches!(
            m.slots[7].kind,
            Kind::MessageAction { danger: true, .. }
        ));
    }
}

#[test]
fn long_action_labels_fit_shared_hit_geometry() {
    unsafe {
        let label = "Копировать безопасное представление сообщения без скрытых данных";
        let items = actions(&[(3, label.into()), (5, "Удалить".into())], true);
        for dpi in [96, 120, 144] {
            let wide = Menu::new(&items, None, dpi, 1000, 600);
            assert!(wide.g.w > 264);
            let narrow = Menu::new(&items, None, dpi, 170, 600);
            assert_eq!(narrow.g.w, 170);
            let first = &narrow.slots[0];
            let second = &narrow.slots[1];
            assert!(first.h > ROW);
            assert_eq!(second.y, first.y + first.h);
            assert_eq!(
                narrow.hit(narrow.g.s(20), narrow.g.s(first.y + first.h - 2)),
                0
            );
            assert_eq!(narrow.hit(narrow.g.s(20), narrow.g.s(second.y + 2)), 1);
            assert_eq!(first.label, label);
        }
    }
}

#[test]
fn quick_styles_are_compact_and_disabled_actions_cannot_invoke() {
    unsafe {
        let mut rows = vec![
            MenuItem {
                id: 1,
                label: "Жирный · Ctrl+B".into(),
                kind: Kind::QuickStyle {
                    glyph: "B",
                    checked: true,
                },
            },
            MenuItem {
                id: 2,
                label: "Курсив · Ctrl+I".into(),
                kind: Kind::QuickStyle {
                    glyph: "I",
                    checked: false,
                },
            },
            MenuItem {
                id: 20,
                label: "Отменить".into(),
                kind: Kind::EditorAction {
                    enabled: false,
                    checked: false,
                },
            },
            MenuItem {
                id: 21,
                label: "Копировать".into(),
                kind: Kind::EditorAction {
                    enabled: true,
                    checked: false,
                },
            },
        ];
        for dpi in [96, 120, 144] {
            let m = Menu::new(&rows, None, dpi, 340, 500);
            assert_eq!(m.reactions, 2);
            assert_eq!(m.slots[0].y, m.slots[1].y);
            assert_ne!(m.slots[0].x, m.slots[1].x);
            assert!(m.slots[2].y >= m.slots[0].y + ROW + QUICK_HINT);
            assert!(!m.slots[2].ready.get());
            assert!(m.slots[3].ready.get());
            m.focus(0);
            assert_eq!(m.next(VK_RIGHT), 1);
            assert_eq!(m.next(VK_DOWN), 2);
        }
        rows.clear();
    }
}

#[test]
fn folder_mask_grid_and_keyboard_share_hit_targets() {
    let items = folder_items(Some("Work"));
    for dpi in [96, 120, 144, 168, 192] {
        let menu = unsafe { Menu::new(&items, None, dpi, 340, 245) };
        assert_eq!(menu.slots.len(), 31);
        assert_eq!(menu.reactions, 0);
        for (i, s) in menu.slots.iter().enumerate() {
            menu.focus(i);
            let x = menu.g.s(s.x + s.w / 2);
            let y = menu.g.s(s.y - menu.offset.get() + s.h / 2);
            assert_eq!(menu.hit(x, y), i);
            assert_eq!(menu.next(VK_RIGHT), (i + 1) % 31);
            assert_eq!(menu.next(VK_LEFT), (i + 30) % 31);
            if i < 30 {
                assert_eq!(menu.next(VK_DOWN), (i + FOLDER_COLUMNS).min(30));
            }
        }
    }
}

#[cfg(test)]
pub(crate) unsafe fn draw_folders_for_test(dc: HDC, dpi: i32) {
    let items = folder_items(Some("Work"));
    let menu = Menu::new(&items, None, dpi, 340, 450);
    menu.focus(9);
    let g = menu.g;
    let saved = SaveDC(dc);
    SetViewportOrgEx(dc, g.s(62), g.s(110), null_mut());
    menu.draw(dc, g.rect(0, 0, g.w, g.h));
    RestoreDC(dc, saved);
}
