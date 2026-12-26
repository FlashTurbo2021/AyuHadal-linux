//! Small native, owner-modal forms shared by the two notification editors.
//! Keep all edits in the form until the user applies them in the same profile.
use super::*;
use windows_sys::Win32::UI::Controls::BST_CHECKED;

const GUARD: usize = 1;
#[cfg(test)]
thread_local! {static SCRIPT: Cell<Option<(unsafe fn(HWND), i32)>>=const{Cell::new(None)};}
#[cfg(test)]
pub(super) fn exercise(editor: unsafe fn(HWND), action: i32) {
    SCRIPT.with(|s| s.set(Some((editor, action))));
}
const FORM_STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME as u32;

pub(super) fn allowed(app: &App, profile: &str, names: bool) -> bool {
    !app.locked.get()
        && !app.banner.session_locked.get()
        && !app.session_ending.get()
        && !app.account_ui.worker_failed.get()
        && app
            .model
            .try_borrow()
            .is_ok_and(|m| m.ready && !m.bot && !m.demo && (!names || !m.stream))
        && app
            .resume
            .try_borrow()
            .is_ok_and(|r| r.loaded && (!names || !r.notices.stream))
        && app
            .session
            .try_borrow()
            .is_ok_and(|s| s.as_ref().is_some_and(|s| s.profile.id == profile))
}

pub(super) unsafe fn control(
    h: HWND,
    id: i32,
    class: *const u16,
    text: &str,
    style: u32,
    ex: u32,
) -> Option<HWND> {
    let c = CreateWindowExW(
        ex,
        class,
        accounts::wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        0,
        0,
        h,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    (!c.is_null()).then_some(c)
}
pub(super) unsafe fn label(h: HWND, id: i32, text: &str) -> Option<HWND> {
    const SS_NOPREFIX: u32 = 0x80;
    control(h, id, w!("STATIC"), text, SS_NOPREFIX, 0)
}
pub(super) unsafe fn button(h: HWND, id: i32, text: &str, style: i32) -> Option<HWND> {
    control(h, id, w!("BUTTON"), text, WS_TABSTOP | style as u32, 0)
}
pub(super) unsafe fn edit(h: HWND, id: i32, text: &str, style: i32, max: usize) -> Option<HWND> {
    let c = control(
        h,
        id,
        w!("EDIT"),
        text,
        WS_TABSTOP | ES_AUTOHSCROLL as u32 | style as u32,
        WS_EX_CLIENTEDGE,
    )?;
    SendMessageW(c, EM_SETLIMITTEXT, max, 0);
    Some(c)
}
pub(super) unsafe fn set_checked(h: HWND, id: i32, value: bool) {
    SendDlgItemMessageW(h, id, BM_SETCHECK, usize::from(value), 0);
}
pub(super) unsafe fn checked(h: HWND, id: i32) -> bool {
    SendDlgItemMessageW(h, id, BM_GETCHECK, 0, 0) == BST_CHECKED as isize
}
pub(super) unsafe fn caption(h: HWND, id: i32, text: &str) {
    SetDlgItemTextW(h, id, accounts::wide(text).as_ptr());
}
pub(super) fn large() -> bool {
    crate::visual_system::text_scale() > 110
}

#[derive(Clone, Copy)]
pub(super) struct Size {
    pub h: HWND,
    dpi: i32,
    pub w: i32,
    pub height: i32,
}
impl Size {
    pub unsafe fn put(&self, id: i32, x: i32, y: i32, w: i32, height: i32) {
        let s = |v| crate::gdi::scale(v, self.dpi);
        MoveWindow(
            GetDlgItem(self.h, id),
            s(x),
            s(y),
            s(x + w) - s(x),
            s(y + height) - s(y),
            1,
        );
    }
    pub fn footer(&self) -> i32 {
        self.height - if large() { 46 } else { 42 }
    }
    pub fn buttons_left(&self) -> i32 {
        self.w - if large() { 246 } else { 216 }
    }
    unsafe fn fit(h: HWND, owner: HWND, w: i32, height: i32, anchor: Option<&RECT>) -> Self {
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: crate::gdi::scale(w, dpi),
            bottom: crate::gdi::scale(height, dpi),
        };
        AdjustWindowRectExForDpi(
            &mut r,
            GetWindowLongPtrW(h, GWL_STYLE) as u32,
            0,
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            dpi as u32,
        );
        let mut target = crate::gdi::owner_popup(
            if anchor.is_some() { h } else { owner },
            r.right - r.left,
            r.bottom - r.top,
        );
        if let Some(bounds) = anchor {
            let width = target.right - target.left;
            let height = target.bottom - target.top;
            target = RECT {
                left: bounds.left,
                top: bounds.top,
                right: bounds.left + width,
                bottom: bounds.top + height,
            };
        }
        SetWindowPos(
            h,
            null_mut(),
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        GetClientRect(h, &mut r);
        Self {
            h,
            dpi,
            w: (r.right * 96 + dpi / 2) / dpi,
            height: (r.bottom * 96 + dpi / 2) / dpi,
        }
    }
}
pub(super) trait Form {
    fn owner(&self) -> HWND;
    fn valid(&self) -> bool;
    fn dimensions(&self) -> (i32, i32);
    fn title(&self) -> &'static str;
    unsafe fn build(&self, h: HWND) -> Option<HWND>;
    unsafe fn layout(&self, area: Size);
    unsafe fn command(&self, h: HWND, id: i32, code: u32);
    unsafe fn event(&self, _h: HWND, _msg: u32, _wp: usize) -> isize {
        0
    }
    unsafe fn position(&self, h: HWND, anchor: Option<&RECT>) {
        let (w, height) = self.dimensions();
        let size = Size::fit(h, self.owner(), w, height, anchor);
        self.layout(size);
        let x = size.buttons_left();
        let width = (size.w - x - 18) / 2;
        let y = size.footer();
        size.put(IDCANCEL, x, y, width, size.height - 10 - y);
        size.put(IDOK, x + width + 6, y, width, size.height - 10 - y);
    }
    /// Also used by tests to exercise exactly the same controls on a hidden window.
    unsafe fn init(&self, h: HWND) -> Option<HWND> {
        if !self.valid() {
            return None;
        }
        SetWindowTextW(h, accounts::wide(self.title()).as_ptr());
        let focus = self.build(h)?;
        button(h, IDCANCEL, "Отмена", BS_PUSHBUTTON)?;
        button(h, IDOK, "Применить", BS_DEFPUSHBUTTON)?;
        self.position(h, None);
        crate::visual_system::dialog_theme(h);
        Some(focus)
    }
    unsafe fn run(&self) -> bool
    where
        Self: Sized,
    {
        let template = [FORM_STYLE, 0, 0, 0, 0, 0];
        DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            template.as_ptr().cast(),
            self.owner(),
            Some(procedure::<Self>),
            self as *const Self as isize,
        ) == IDOK as isize
    }
}
unsafe extern "system" fn procedure<F: Form>(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        let f = &*(lp as *const F);
        if let Some(focus) = f.init(h) {
            // Publish only after every child exists. Initial edit notifications
            // cannot be mistaken for changes made by the user.
            SetWindowLongPtrW(h, GWLP_USERDATA, lp);
            #[cfg(test)]
            if let Some((editor, action)) = SCRIPT.with(Cell::take) {
                // Exercise the real synchronous modal dispatch before Windows
                // shows the dialog. Fail closed if validation blocks IDOK.
                editor(h);
                SendMessageW(
                    h,
                    WM_COMMAND,
                    action as usize,
                    GetDlgItem(h, action) as isize,
                );
                PostMessageW(h, WM_CLOSE, 0, 0);
                return 1;
            }
            if SetTimer(h, GUARD, 250, None) != 0 {
                SetFocus(focus);
                return 0;
            }
        }
        EndDialog(h, IDCANCEL as isize);
        return 1;
    }
    let Some(f) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const F).as_ref() else {
        return 0;
    };
    if matches!(msg, WM_TIMER | WM_COMMAND | WM_ACTIVATE) || msg >= WM_APP {
        if !f.valid() {
            EndDialog(h, IDCANCEL as isize);
            return 1;
        }
    }
    match msg {
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            if id == IDCANCEL {
                EndDialog(h, IDCANCEL as isize);
            } else {
                f.command(h, id, (wp >> 16) as u32);
            }
            1
        }
        WM_CLOSE => {
            EndDialog(h, IDCANCEL as isize);
            1
        }
        WM_DPICHANGED => {
            f.position(h, (lp as *const RECT).as_ref());
            1
        }
        WM_DESTROY => {
            KillTimer(h, GUARD);
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            0
        }
        _ => f.event(h, msg, wp),
    }
}

/// Test fixture never shows or activates a native dialog. Its controls, font,
/// DPI geometry and contents are the same ones used by the modal editor.
#[cfg(test)]
pub(super) unsafe fn specimen(f: &impl Form) -> HWND {
    let h = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        w!("#32770"),
        null(),
        FORM_STYLE,
        0,
        0,
        1,
        1,
        f.owner(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    assert!(!h.is_null() && f.init(h).is_some());
    assert_eq!(IsWindowVisible(h), 0);
    h
}
#[cfg(test)]
pub(super) unsafe fn snapshot(h: HWND, name: &str) {
    let mut r: RECT = zeroed();
    GetClientRect(h, &mut r);
    let (width, height) = (r.right, r.bottom);
    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") else {
        return;
    };
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = 40;
    bi.bmiHeader.biWidth = width;
    bi.bmiHeader.biHeight = height;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let dc = CreateCompatibleDC(null_mut());
    let mut ptr = null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
    assert!(!dc.is_null() && !bmp.is_null() && !ptr.is_null());
    let old = SelectObject(dc, bmp);
    // The parent receives a client DC. WM_PRINT on the complete window would
    // shift its WM_PRINTCLIENT image by the title bar when placing children.
    let saved = SaveDC(dc);
    assert_ne!(saved, 0);
    SendMessageW(h, WM_ERASEBKGND, dc as usize, 0);
    SendMessageW(h, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
    assert_ne!(RestoreDC(dc, saved), 0);
    // Paint visible controls in z-order even though their test parent is hidden.
    // The origin for WM_PRINT includes each control's own border and scrollbar.
    let mut child = GetWindow(h, GW_CHILD);
    if !child.is_null() {
        child = GetWindow(child, GW_HWNDLAST);
    }
    while !child.is_null() {
        let mut r: RECT = zeroed();
        if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
            && GetWindowRect(child, &mut r) != 0
            && IsRectEmpty(&r) == 0
        {
            let mut p = POINT {
                x: r.left,
                y: r.top,
            };
            assert_ne!(ScreenToClient(h, &mut p), 0);
            let saved = SaveDC(dc);
            assert_ne!(saved, 0);
            SetViewportOrgEx(dc, p.x, p.y, null_mut());
            IntersectClipRect(dc, 0, 0, r.right - r.left, r.bottom - r.top);
            let flags = PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN;
            SendMessageW(child, WM_PRINT, dc as usize, flags as isize);
            assert_ne!(RestoreDC(dc, saved), 0);
        }
        child = GetWindow(child, GW_HWNDPREV);
    }
    GdiFlush();
    let size = (width * height * 4) as u32;
    let mut out = b"BM".to_vec();
    out.extend((54 + size).to_le_bytes());
    out.extend([0; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(std::slice::from_raw_parts(
        (&bi.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
        40,
    ));
    out.extend(std::slice::from_raw_parts(ptr.cast::<u8>(), size as usize));
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    std::fs::write(
        std::path::PathBuf::from(dir).join(format!("{name}.bmp")),
        out,
    )
    .unwrap();
}
