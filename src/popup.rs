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

const PAD: i32 = 6;
const ROW: i32 = 36;
const BASE: u32 = 0x232323;
const EDGE: u32 = 0x464646;
const INK: u32 = 0xf2f2f2;
const NONE: usize = usize::MAX;

fn glyph(id: usize, label: &str) -> &'static str {
    match id {
        1 => "\u{e97a}",
        2 => "\u{e70f}",
        3 => "\u{e8c8}",
        4 => "\u{e71b}",
        5 | 15 => "\u{e74d}",
        6 if label.starts_with("Снять") => "\u{e739}",
        6 => "\u{e73a}",
        7 => "\u{e792}",
        8 => "\u{e896}",
        9 => "\u{e711}",
        10 => "\u{e91b}",
        11 => "\u{e8a7}",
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
        8000 | 8100..=8199 => "\u{e710}",
        8200..=8299 => "\u{e738}",
        1000..=1999 => "\u{e8b7}",
        2000..=2999 => "\u{e73e}",
        _ => "",
    }
}

struct Slot<'a> {
    id: usize,
    label: &'a str,
    x: i32,
    y: i32,
    w: i32,
    line: bool,
}

struct Menu<'a> {
    g: Geo,
    slots: Vec<Slot<'a>>,
    reactions: usize,
    overflow: i32,
    offset: Cell<i32>,
    hot: Cell<usize>,
    closed: Cell<bool>,
    access_choice:Cell<Option<usize>>,
    fonts: Fonts,
}

impl<'a> Menu<'a> {
    unsafe fn new(items: &'a [(usize, String)], dpi: i32, width: i32, height: i32) -> Self {
        let w = width.min(264);
        let inner = w - PAD * 2;
        let mut slots = Vec::new();
        let mut y = PAD;
        let emoji = |id: usize| (100..110).contains(&id);
        for (id, label) in items.iter().filter(|(id, _)| emoji(*id)).take(6) {
            slots.push(Slot {
                id: *id,
                label,
                x: 0,
                y,
                w: 0,
                line: false,
            });
        }
        let reactions = slots.len();
        let mut fonts = Fonts::new(dpi);
        if reactions > 0 {
            let face = CreateFontW(
                -scale(21, dpi),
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
                w!("Segoe UI Emoji"),
            );
            if !face.is_null() {
                DeleteObject(std::mem::replace(&mut fonts.0[TITLE], face));
            }
            let step = (inner / reactions as i32).min(42);
            let start = (w - reactions as i32 * step) / 2;
            for (i, slot) in slots.iter_mut().enumerate() {
                slot.x = start + i as i32 * step;
                slot.w = step;
            }
            y += ROW;
        }
        let mut line = reactions != 0;
        for (id, label) in items {
            if emoji(*id) {
                continue;
            }
            if *id == 0 {
                line = !slots.is_empty();
                continue;
            }
            if line {
                y += 9;
            }
            slots.push(Slot {
                id: *id,
                label,
                x: PAD,
                y,
                w: inner,
                line,
            });
            y += ROW;
            line = false;
        }
        let full = y + PAD;
        let h = height.min(full);
        Self {
            g: Geo {
                w,
                h,
                side: 0,
                dpi,
                extra: 0,
                channel_width:0,
            },
            slots,
            reactions,
            overflow: full - h,
            fonts,
            offset: Cell::new(0),
            hot: Cell::new(NONE),
            closed: Cell::new(false),
            access_choice:Cell::new(None),
        }
    }

    fn hit(&self, x: i32, y: i32) -> usize {
        if y < self.g.s(PAD) || y >= self.g.s(self.g.h - PAD) {
            return NONE;
        }
        self.slots
            .iter()
            .position(|s| {
                let r = self.g.rect(s.x, s.y - self.offset.get(), s.w, ROW);
                (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
            })
            .unwrap_or(NONE)
    }

    // Reactions behave as a single row for Up/Down. Left/Right moves across it.
    fn next(&self, key: u16) -> usize {
        let n = self.slots.len();
        let r = self.reactions;
        let i = self.hot.get();
        if n == 0 {
            return NONE;
        }
        match key {
            VK_HOME => 0,
            VK_END => n - 1,
            VK_RIGHT if r > 0 => {
                if i < r {
                    (i + 1) % r
                } else {
                    0
                }
            }
            VK_LEFT if r > 0 => {
                if i < r {
                    (i + r - 1) % r
                } else {
                    r - 1
                }
            }
            VK_DOWN if i < r => r % n,
            VK_DOWN | VK_TAB => {
                if i == NONE {
                    0
                } else {
                    (i + 1) % n
                }
            }
            VK_UP if i <= r || i == NONE => {
                if i == r && r > 0 {
                    0
                } else {
                    n - 1
                }
            }
            VK_UP => i - 1,
            _ => i,
        }
    }

    fn focus(&self, index: usize) {
        if let Some(slot) = self.slots.get(index) {
            let top = slot.y - PAD;
            let bottom = slot.y + ROW + PAD - self.g.h;
            self.offset.set(self.offset.get().max(bottom).min(top));
            self.hot.set(index);
        }
    }

    unsafe fn draw(&self, dc: HDC, area: RECT) {
        let g = self.g;
        paint_buffered(dc, area, |dc| {
            let p = Pen {
                dc,
                g,
                fonts: &self.fonts,
                underlay: None,
            };
            p.fill(0, 0, g.w, g.h, EDGE);
            p.pill(1, 1, g.w - 2, g.h - 2, 11, BASE, EDGE);
            let saved = SaveDC(dc);
            IntersectClipRect(dc, 0, g.s(PAD), g.s(g.w), g.s(g.h - PAD));
            for (i, item) in self.slots.iter().enumerate() {
                let y = item.y - self.offset.get();
                if y + ROW <= PAD || y - 9 >= g.h - PAD {
                    continue;
                }
                if item.line {
                    p.fill(15, y - 5, g.w - 30, 1, 0x3c3c3c);
                }
                let active = self.hot.get() == i;
                if i < self.reactions {
                    if active {
                        let d = item.w.min(ROW);
                        p.pill(
                            item.x + (item.w - d) / 2,
                            y + (ROW - d) / 2,
                            d,
                            d,
                            d / 2,
                            0x434343,
                            BASE,
                        );
                    }
                    if !crate::rich_layout::draw_emoji(dc,g.rect(item.x,y-1,item.w,ROW),item.label,g.dpi,INK,if active {0x434343} else {BASE}){
                        p.text(
                            item.x,
                            y - 1,
                            item.w,
                            ROW,
                            item.label,
                            TITLE,
                            INK,
                            DT_CENTER,
                        );
                    }
                    continue;
                }
                let danger = matches!(item.id, 5 | 15 | 202);
                if active {
                    p.pill(
                        item.x,
                        y,
                        item.w,
                        ROW,
                        8,
                        if danger { 0x482d2d } else { 0x393939 },
                        BASE,
                    );
                }
                let ink = if danger { 0xff9292 } else { INK };
                let icon = if danger || active { ink } else { 0xcacaca };
                p.text(
                    10,
                    y,
                    34,
                    ROW,
                    glyph(item.id, item.label),
                    TINY_ICON,
                    icon,
                    DT_CENTER,
                );
                p.text(49, y - 1, g.w - 65, ROW, item.label, SUB, ink, DT_LEFT);
            }
            if self.overflow > 0 {
                let track = g.h - PAD * 2;
                let thumb = (track * track / (track + self.overflow)).max(12);
                let pos = self.offset.get() * (track - thumb) / self.overflow;
                p.fill(g.w - 5, PAD + pos, 2, thumb, 0x777777);
            }
            RestoreDC(dc, saved);
        });
    }

    unsafe fn track(&self, hwnd: HWND) -> usize {
        let mut msg: MSG = zeroed();
        let mut pressed = NONE;
        while !self.closed.get() && GetCapture() == hwnd {
            if let Some(choice)=self.access_choice.take(){return choice}
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => break,
                0 => {
                    PostQuitMessage(msg.wParam as i32);
                    break;
                }
                _ => {}
            }
            if let Some(choice)=self.access_choice.take(){return choice}
            if self.closed.get() || GetCapture() != hwnd {
                DispatchMessageW(&msg);
                break;
            }
            match msg.message {
                WM_KEYDOWN => match msg.wParam as u16 {
                    VK_ESCAPE | VK_APPS => break,
                    VK_RETURN | VK_SPACE => {
                        if let Some(s) = self.slots.get(self.hot.get()) {
                            return s.id;
                        }
                    }
                    key => {
                        let next = self.next(if key==VK_TAB&&GetKeyState(VK_SHIFT as i32)<0{VK_UP}else{key});
                        if next != self.hot.get() {
                            self.focus(next);
                            crate::accessibility::popup_event(hwnd,0x8005,(next+1)as i32);
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                },
                WM_KEYUP | WM_CHAR | WM_CONTEXTMENU | WM_RBUTTONUP => {}
                WM_SYSKEYDOWN | WM_SYSCHAR | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => break,
                WM_MOUSEWHEEL => {
                    let delta = (msg.wParam >> 16) as i16 as i32;
                    let offset = (self.offset.get() - delta.signum() * ROW).clamp(0, self.overflow);
                    if self.offset.replace(offset) != offset {
                        self.hot.set(NONE);
                        pressed = NONE;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    let x = msg.lParam as i16 as i32;
                    let y = (msg.lParam >> 16) as i16 as i32;
                    let hit = if msg.hwnd == hwnd {
                        self.hit(x, y)
                    } else {
                        NONE
                    };
                    if self.hot.replace(hit) != hit {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    if msg.message == WM_LBUTTONDOWN {
                        if hit == NONE {
                            break;
                        }
                        pressed = hit;
                    } else if msg.message == WM_LBUTTONUP && pressed != NONE {
                        return if hit == pressed {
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
        WM_GETOBJECT=>crate::accessibility::popup_object(hwnd,wp,lp).unwrap_or_else(||DefWindowProcW(hwnd,msg,wp,lp)),
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            menu.draw(dc, ps.rcPaint);
            EndPaint(hwnd, &ps);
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
    #[cfg(test)]
    if let Some(choice) = TEST_CHOICE.take() {
        assert!(choice == 0 || items.iter().any(|(id, _)| *id == choice));
        TEST_MENU.with(|m| *m.borrow_mut() = items.to_vec());
        return choice;
    }
    let mut point = POINT { x, y };
    if !items.iter().any(|(id, _)| *id != 0)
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
    // Get the DPI of the monitor under the pointer even if the owner spans two displays.
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        class,
        w!("Действия с сообщением"),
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
    let menu = Menu::new(items, dpi, max_w, max_h);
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
    let d = g.s(24);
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
        crate::accessibility::popup_event(hwnd,0x0006,0);
        let choice=menu.track(hwnd);
        crate::accessibility::popup_event(hwnd,0x0007,0);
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
    static TEST_MENU:std::cell::RefCell<Vec<(usize,String)>>=const{std::cell::RefCell::new(Vec::new())};
}
#[cfg(test)]
pub fn choose_for_test(id: usize) {
    TEST_CHOICE.set(Some(id));
}
#[cfg(test)]
pub unsafe fn draw_for_test(dc: HDC, dpi: i32, x: i32, y: i32) {
    TEST_MENU.with(|list| {
        let items = list.borrow();
        let menu = Menu::new(&items, dpi, 340, 520);
        assert!(menu.slots.iter().any(|s| s.id == 7));
        menu.focus(menu.reactions);
        let g = menu.g;
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, g.s(x), g.s(y), null_mut());
        let clip = CreateRoundRectRgn(
            g.s(x),
            g.s(y),
            g.s(x + g.w) + 1,
            g.s(y + g.h) + 1,
            g.s(24),
            g.s(24),
        );
        ExtSelectClipRgn(dc, clip, RGN_AND);
        DeleteObject(clip);
        menu.draw(dc, g.rect(0, 0, g.w, g.h));
        RestoreDC(dc, saved);
        GdiFlush();
    });
}

pub(crate) unsafe fn accessible_geo(hwnd:HWND)->Option<Geo>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get(){None}else{Some(menu.g)}
}
pub(crate) unsafe fn accessible_nodes(hwnd:HWND)->Option<Vec<crate::accessibility::Node>>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get(){return None}
    Some(menu.slots.iter().enumerate().map(|(i,s)|crate::accessibility::Node::new(format!("slot:{i}"),s.label,
        [s.x,s.y-menu.offset.get(),s.w,ROW],0x0c,false,crate::accessibility::Action::Popup(i))).collect())
}
pub(crate) unsafe fn accessible_focus_key(hwnd:HWND)->Option<String>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get()||menu.hot.get()==NONE{None}else{Some(format!("slot:{}",menu.hot.get()))}
}
pub(crate) unsafe fn accessible_focus(hwnd:HWND,i:usize)->bool{
    let Some(menu)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()else{return false};
    if menu.closed.get()||i>=menu.slots.len(){return false}
    menu.focus(i);crate::accessibility::popup_event(hwnd,0x8005,(i+1)as i32);InvalidateRect(hwnd,null(),0);true
}
pub(crate) unsafe fn accessible_action(hwnd:HWND,i:usize)->bool{
    let Some(menu)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()else{return false};
    if menu.closed.get()||GetCapture()!=hwnd{return false}
    let Some(slot)=menu.slots.get(i)else{return false};
    menu.access_choice.set(Some(slot.id));PostMessageW(hwnd,WM_NULL,0,0)!=0
}
