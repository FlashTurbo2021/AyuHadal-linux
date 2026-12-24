use super::*;
use crate::live::number;
use serde_json::{json, Value};
use std::collections::HashMap;
pub const OPEN: u32 = WM_APP + 191;
pub const TIMER: usize = crate::timer_ids::NOTICE;

pub fn auth(chat: i64, text: &str) -> bool {
    if matches!(chat, 777000 | 489000 | 4244000 | 42777) {
        return true;
    }
    let lower = text.to_lowercase();
    [
        "login code",
        "verification code",
        "confirmation code",
        "one-time password",
        "код входа",
        "код для входа",
        "код подтверждения",
        "одноразовый код",
        "код авторизации",
        "telegram code",
        "код телеграм",
        "security code",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}
pub fn preview(chat: i64, text: &str) -> String {
    if auth(chat, text) {
        "Служебное сообщение · код скрыт".into()
    } else {
        text.chars().take(100).collect()
    }
}
#[derive(Default, Clone)]
pub struct Prefs {
    pub enabled: bool,
    pub stream: bool,
    modes: HashMap<i64, u8>,
}
impl Prefs {
    pub fn value(&self) -> Value {
        json!({"enabled":self.enabled,"stream":self.stream,"modes":self.modes})
    }
    pub fn parse(v: &Value) -> Self {
        Self {
            enabled: v["enabled"] == true,
            stream: v["stream"] == true,
            modes: serde_json::from_value(v["modes"].clone()).unwrap_or_default(),
        }
    }
}
#[derive(Default)]
pub struct Banner {
    window: Cell<isize>,
    target: Cell<Option<(i64, i64, i64)>>,
}
unsafe extern "system" fn banner_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    owner: usize,
) -> isize {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_LBUTTONUP | WM_RBUTTONUP => {
            PostMessageW(
                owner as HWND,
                OPEN,
                if msg == WM_LBUTTONUP {
                    hwnd as usize
                } else {
                    0
                },
                0,
            );
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let r = client(hwnd);
            SetDCBrushColor(dc, rgb(0x232323));
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
            SetBkMode(dc, TRANSPARENT as i32);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let fonts = Fonts::new(dpi);
            let old = SelectObject(dc, fonts.0[BOLD]);
            let mut area = r;
            area.left = scale(18, dpi);
            area.top = scale(12, dpi);
            SetTextColor(dc, rgb(0xf4f4f4));
            DrawTextW(
                dc,
                w!("Hadal   ·   Новое сообщение"),
                -1,
                &mut area,
                DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, fonts.0[SUB]);
            area.top = scale(40, dpi);
            SetTextColor(dc, rgb(0xb7b7b7));
            DrawTextW(
                dc,
                w!("Открыть в чате   →"),
                -1,
                &mut area,
                DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            EndPaint(hwnd, &ps);
            0
        }
        WM_NCDESTROY => {
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(hwnd, Some(banner_proc), id);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}
impl App {
    pub unsafe fn sync_notices(&self) {
        self.hide_notice();
        let r = self.resume.borrow();
        let mut m = self.model.borrow_mut();
        m.stream = r.notices.stream;
        let stream=m.stream;
        if stream { if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();} }
        if !m.bot && m.ready {
            self.send(json!({"@type":"setOption","name":"notification_group_count_max","value":{"@type":"optionValueInteger","value":if r.notices.enabled&&!m.stream&&!self.locked.get(){10}else{0}}}));
        }
        drop(m);drop(r);
        if stream{
            self.audio_stop();
            if self.ui.borrow().zoom.is_some(){self.dismiss();}
        }
    }
    pub unsafe fn notice_pref(&self, action: usize, chat: Option<i64>) {
        let old = self.resume.borrow().notices.clone();
        {
            let mut r = self.resume.borrow_mut();
            let n = &mut r.notices;
            match action {
                406 => n.enabled = !n.enabled,
                407 => n.stream = !n.stream,
                1..=3 => {
                    if let Some(id) = chat {
                        n.modes.insert(id, (action - 1) as u8);
                    }
                }
                _ => return,
            }
        }
        if !self.resume.borrow().loaded || self.checkpoint().is_err() {
            self.resume.borrow_mut().notices = old;
            self.alert("Не удалось сохранить настройки уведомлений.");
            return;
        }
        self.sync_notices();
        self.redraw();
    }
    pub unsafe fn notice_menu(&self, chat: i64, x: i32, y: i32) {
        let mode = self
            .resume
            .borrow()
            .notices
            .modes
            .get(&chat)
            .copied()
            .unwrap_or_default();
        let items = ["Обычные", "Тихие · только в окне", "Отключены"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                (
                    i + 1,
                    format!("{}{}", if i == mode as usize { "✓ " } else { "" }, name),
                )
            })
            .collect::<Vec<_>>();
        let g = self.geo.get();
        self.busy.set(true);
        let n = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(false);
        self.notice_pref(n, Some(chat));
    }
    pub unsafe fn hide_notice(&self) {
        KillTimer(self.hwnd, TIMER);
        self.banner.target.set(None);
        let handle = self.banner.window.replace(0);
        if handle != 0 {
            DestroyWindow(handle as HWND);
        }
    }
    pub unsafe fn open_notice(&self, handle: usize) {
        if self.locked.get(){return;}
        if handle == 0 {
            self.hide_notice();
            return;
        }
        if handle != self.banner.window.get() as usize || self.busy.get() {
            return;
        }
        let Some((chat, id, _)) = self.banner.target.get() else {
            return;
        };
        self.hide_notice();
        if !self.model.borrow().ready || !self.ui.borrow().forward.is_empty() {
            return;
        }
        if IsIconic(self.hwnd) != 0 {
            ShowWindow(self.hwnd, SW_RESTORE);
        }
        SetForegroundWindow(self.hwnd);
        if self.panel.open() {
            self.close_settings();
        }
        self.jump(chat, id, true);
    }
    pub unsafe fn notify(&self, v: &Value) {
        let chat = number(&v["chat_id"]);
        if let Some((c, _, n)) = self.banner.target.get() {
            if c == chat
                && v["removed_notification_ids"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| number(id) == n))
            {
                self.hide_notice();
            }
        }
        let Some(item) = v["added_notifications"].as_array().and_then(|list| {
            list.iter()
                .rev()
                .find(|i| i["type"]["@type"] == "notificationTypeNewMessage")
        }) else {
            return;
        };
        if self.locked.get(){return;}
        let msg = &item["type"]["message"];
        let id = number(&msg["id"]);
        if id <= 0
            || number(&msg["chat_id"]) != chat
            || msg["is_outgoing"] == true
            || self.busy.get()
        {
            return;
        }
        let mode = {
            let r = self.resume.borrow();
            let m = self.model.borrow();
            if !r.loaded
                || !r.notices.enabled
                || m.stream
                || !m.ready
                || m.bot
                || !m.ids.contains_key(&chat)
                || (self.active.get() && m.current_id() == Some(chat) && self.scroll.get() == 0)
            {
                return;
            }
            r.notices.modes.get(&chat).copied().unwrap_or_default()
        };
        let quiet = mode == 1 || item["is_silent"] == true;
        if mode >= 2 || quiet && !self.active.get() {
            return;
        }
        self.hide_notice();
        let mut area: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) == 0 {
            return;
        }
        let g = self.geo.get();
        if quiet {
            let mut rect = client(self.hwnd);
            let mut point = POINT {
                x: rect.right,
                y: 0,
            };
            ClientToScreen(self.hwnd, &mut point);
            rect.right = point.x;
            area.right = rect.right;
            area.bottom = point.y + g.s(98);
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("STATIC"),
            w!("Hadal"),
            WS_POPUP | 0x100,
            area.right - g.s(324),
            area.bottom - g.s(88),
            g.s(308),
            g.s(72),
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        if SetWindowSubclass(hwnd, Some(banner_proc), 1, self.hwnd as usize) == 0 {
            DestroyWindow(hwnd);
            return;
        }
        self.banner.window.set(hwnd as isize);
        self.banner
            .target
            .set(Some((chat, id, number(&item["id"]))));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(self.hwnd, TIMER, 5500, None);
    }
}
