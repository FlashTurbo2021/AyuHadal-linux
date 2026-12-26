//! Native account dialogs and manual coordinates share one small two-field
//! layout. A form lives only for the modal call. Secret input
//! stays in ES_PASSWORD and is validated in short-lived, wiped storage.
use super::{wide, Profile};
use crate::{
    account_data::{self, SignIn},
    gdi, privacy, visual_system as visual,
};
use std::{
    cell::Cell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{
                WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
                NOTIFY_FOR_THIS_SESSION,
            },
        },
        UI::{
            Controls::*,
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus},
            WindowsAndMessaging::*,
        },
    },
};

const STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME as u32;
const INFO: i32 = 201;
const FIRST: i32 = 210;
const SECOND: i32 = 220;
const QR: i32 = 230;
const PROXY: i32 = 231;
const EXISTING: i32 = 232;
const KEEP: i32 = 233;
const DELETE: i32 = 234;
const BUTTONS: [i32; 7] = [IDCANCEL, PROXY, QR, EXISTING, IDOK, KEEP, DELETE];

enum Purpose<'a> {
    Api(&'a dyn Fn(&str, &str) -> Result<(), u32>),
    Profile { bot: bool, profiles: &'a [Profile] },
    BotLogout,
    Coordinates,
}

pub(super) enum Answer {
    ApiSaved,
    Create(String, SignIn),
    Existing(Profile),
    ChooseExisting,
    Logout { delete: bool },
    Coordinates(i32, i32),
}

struct Form<'a> {
    purpose: Purpose<'a>,
    allowed: &'a dyn Fn() -> bool,
    keys: Vec<String>,
    duplicate: Cell<Option<usize>>,
    answer: Cell<Option<Answer>>,
    closing: Cell<bool>,
    registered: Cell<bool>,
    font: Cell<HFONT>,
    hints: [Cell<(&'static str, bool)>; 2],
}

pub(super) unsafe fn api(owner: HWND, allowed: &dyn Fn() -> bool) -> bool {
    let save = |id: &str, hash: &str| match crate::credentials::provision_pair(id, hash) {
        Err(ERROR_ALREADY_EXISTS) if crate::credentials::exists() => Ok(()),
        result => result,
    };
    let form = Form::new(Purpose::Api(&save), allowed);
    matches!(form.run(owner), Some(Answer::ApiSaved))
}

pub(super) unsafe fn profile(
    owner: HWND,
    bot: bool,
    profiles: &[Profile],
    allowed: &dyn Fn() -> bool,
) -> Option<Answer> {
    Form::new(Purpose::Profile { bot, profiles }, allowed).run(owner)
}

pub(super) unsafe fn bot_logout(owner: HWND, allowed: &dyn Fn() -> bool) -> Option<bool> {
    match Form::new(Purpose::BotLogout, allowed).run(owner) {
        Some(Answer::Logout { delete }) => Some(delete),
        _ => None,
    }
}

fn profile_help(bot: bool, configured: bool) -> &'static str {
    match (bot,configured) {
        (true,true) => "Имя поможет выбрать бота в Hadal. Для входа нужен токен от @BotFather. Никому его не отправляй.",
        (false,true) => "Имя нужно только для выбора профиля в Hadal. Если нужен прокси, настрой его до входа по телефону или QR-коду.",
        (true,false) => "Имя нужно только для выбора профиля в Hadal. При первом входе понадобятся API ID и API hash, затем токен бота от @BotFather.",
        (false,false) => "Имя нужно только для выбора профиля в Hadal. При первом входе понадобятся API ID и API hash. Если нужен прокси, настрой его до входа.",
    }
}

pub(crate) unsafe fn coordinate_fields(
    owner: HWND,
    allowed: &dyn Fn() -> bool,
) -> Option<(i32, i32)> {
    match Form::new(Purpose::Coordinates, allowed).run(owner) {
        Some(Answer::Coordinates(lat, lon)) => Some((lat, lon)),
        _ => None,
    }
}

// Keep the same integer microdegrees in the confirmation and the outgoing
// location. Reject out-of-range values before rounding, even for long pastes.
fn coordinate(text: &str, limit: i32) -> Option<i32> {
    let text = text.trim();
    let sign = if text.starts_with('-') { -1 } else { 1 };
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (degrees, fraction) = match unsigned.split_once(['.', ',']) {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (unsigned, ""),
    };
    if !degrees
        .bytes()
        .chain(fraction.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let units = degrees.parse::<i32>().ok()?;
    if units > limit || (units == limit && fraction.bytes().any(|b| b != b'0')) {
        return None;
    }
    let mut value = units * 1_000_000;
    let mut place = 100_000;
    for digit in fraction.bytes().take(6) {
        value += i32::from(digit - b'0') * place;
        place /= 10;
    }
    value += i32::from(fraction.as_bytes().get(6).is_some_and(|&d| d >= b'5'));
    Some(value * sign)
}

// One extra code unit detects overlong pastes. Never truncate a 33-character
// hash into an apparently valid 32-character value. Neither buffer is moved.
unsafe fn with_ascii_field<T>(field: HWND, inspect: impl FnOnce(&str) -> T) -> T {
    let mut raw = [0u16; 130];
    let mut ascii = [0u8; 129];
    let n = GetWindowTextW(field, raw.as_mut_ptr(), raw.len() as i32).max(0) as usize;
    for (out, &unit) in ascii.iter_mut().zip(&raw[..n]) {
        *out = match unit {
            0..=127 => unit as u8,
            0x2212 => b'-', // The minus sign used in the latitude/longitude hints.
            _ => b'?',
        };
    }
    // At the EDIT limit even a trimmed prefix cannot prove the paste fit.
    let result = if n == ascii.len() {
        inspect("")
    } else {
        inspect(std::str::from_utf8(&ascii[..n]).unwrap_or_default())
    };
    for x in &mut raw {
        std::ptr::write_volatile(x, 0);
    }
    for x in &mut ascii {
        std::ptr::write_volatile(x, 0);
    }
    result
}

impl<'a> Form<'a> {
    fn new(purpose: Purpose<'a>, allowed: &'a dyn Fn() -> bool) -> Self {
        let keys = match purpose {
            Purpose::Profile { profiles, .. } => profiles
                .iter()
                .map(|p| account_data::profile_key(&p.name))
                .collect(),
            _ => Vec::new(),
        };
        Self {
            purpose,
            allowed,
            keys,
            duplicate: Cell::new(None),
            answer: Cell::new(None),
            closing: Cell::new(false),
            registered: Cell::new(false),
            font: Cell::new(null_mut()),
            hints: Default::default(),
        }
    }

    unsafe fn run(&self, owner: HWND) -> Option<Answer> {
        if !(self.allowed)() {
            return None;
        }
        #[cfg(test)]
        if crate::check::headless_popup_guard() {
            panic!("Unexpected sign-in window");
        }
        let template = [STYLE, 0, 0, 0, 0, 0];
        let enabled = IsWindowEnabled(owner) != 0;
        let result = DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            template.as_ptr().cast(),
            owner,
            Some(procedure),
            self as *const _ as isize,
        );
        if enabled && IsWindow(owner) != 0 && IsWindowEnabled(owner) == 0 {
            EnableWindow(owner, 1);
        }
        if result == IDOK as isize && (self.allowed)() {
            self.answer.take()
        } else {
            None
        }
    }

    fn header(&self) -> (&'static str, &'static str) {
        match self.purpose {
            Purpose::Api(_) => ("Параметры Telegram API",
                "Открой API development tools на my.telegram.org. Hadal сохранит твои параметры в диспетчере учётных данных Windows. Код входа и токен бота сюда не подходят."),
            Purpose::Profile { bot, .. } => (if bot { "Новый бот" } else { "Новый аккаунт" },
                profile_help(bot,crate::credentials::BUNDLED)),
            Purpose::BotLogout => ("Выйти из аккаунта бота?",
                "При следующем входе понадобится токен бота. Можно сохранить историю на этом компьютере или удалить её после выхода. Сообщения в Telegram останутся."),
            Purpose::Coordinates => ("Укажи координаты",
                "Используй точку или запятую. Hadal не запрашивает геопозицию Windows. Перед отправкой проверь получателя и координаты."),
        }
    }

    fn fields(&self) -> &'static [(i32, &'static str)] {
        match self.purpose {
            Purpose::Api(_) => &[(FIRST, "API ID"), (SECOND, "API hash")],
            Purpose::Coordinates => &[(FIRST, "Широта"), (SECOND, "Долгота")],
            Purpose::Profile { .. } => &[(FIRST, "Имя профиля на этом компьютере")],
            Purpose::BotLogout => &[],
        }
    }

    fn buttons(&self) -> &'static [(i32, &'static str)] {
        match self.purpose {
            Purpose::Api(_) => &[(IDCANCEL, "Отмена"), (IDOK, "Сохранить")],
            Purpose::Coordinates => &[(IDCANCEL, "Отмена"), (IDOK, "Проверить")],
            Purpose::BotLogout => &[
                (IDCANCEL, "Отмена"),
                (KEEP, "Выйти и сохранить"),
                (DELETE, "Выйти и удалить"),
            ],
            Purpose::Profile { .. } if self.duplicate.get().is_some() => &[
                (IDCANCEL, "Отмена"),
                (EXISTING, "Выбрать существующий"),
                (IDOK, "Переименовать новый"),
            ],
            Purpose::Profile { bot: true, .. } => &[(IDCANCEL, "Отмена"), (IDOK, "Продолжить")],
            Purpose::Profile { bot: false, .. } => &[
                (IDCANCEL, "Отмена"),
                (PROXY, "Прокси"),
                (QR, "QR-код"),
                (IDOK, "По телефону"),
            ],
        }
    }

    unsafe fn init(&self, h: HWND) -> bool {
        let (title, info) = self.header();
        SetWindowTextW(h, wide(title).as_ptr());
        let child = |class, id: i32, text: &str, style: u32| {
            CreateWindowExW(
                0,
                class,
                wide(text).as_ptr(),
                WS_CHILD | style,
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
        let label = |id, text: &str| child(w!("STATIC"), id, text, WS_VISIBLE | 0x80);
        if label(INFO, info).is_null() {
            return false;
        }
        for &(id, title) in self.fields() {
            if label(id - 1, title).is_null() {
                return false;
            }
            let secret = matches!(self.purpose, Purpose::Api(_)) && id == SECOND;
            let input = child(
                w!("EDIT"),
                id,
                "",
                WS_VISIBLE
                    | WS_TABSTOP
                    | (ES_AUTOHSCROLL | if secret { ES_PASSWORD } else { 0 }) as u32,
            );
            if input.is_null() || label(id + 1, "").is_null() {
                return false;
            }
            if secret {
                SendMessageW(input, EM_SETPASSWORDCHAR, '●' as usize, 0);
            }
            SendMessageW(input, EM_SETLIMITTEXT, 129, 0);
        }
        let profile = matches!(self.purpose, Purpose::Profile { .. });
        let default = if matches!(self.purpose, Purpose::BotLogout) {
            IDCANCEL
        } else {
            IDOK
        };
        for id in BUTTONS {
            if !self.buttons().iter().any(|b| b.0 == id) && !(profile && id == EXISTING) {
                continue;
            }
            let style = if id == default {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            };
            let b = child(w!("BUTTON"), id, "", WS_TABSTOP | style as u32);
            if b.is_null() {
                return false;
            }
        }
        visual::dialog_theme(h);
        if matches!(self.purpose, Purpose::BotLogout) {
            visual::dialog_danger(GetDlgItem(h, DELETE), true);
        }
        SendMessageW(h, DM_SETDEFID, default as usize, 0);
        self.layout(h, None);
        self.update(h, false);
        self.registered
            .set(WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION) != 0);
        // A modeless test surface has no owner and must never take focus.
        if !GetWindow(h, GW_OWNER).is_null() {
            SetFocus(GetDlgItem(
                h,
                if self.fields().is_empty() {
                    IDCANCEL
                } else {
                    FIRST
                },
            ));
        }
        true
    }

    unsafe fn place_buttons(&self, h: HWND, dpi: i32, width: i32, top: i32) {
        let s = |n| gdi::scale(n, dpi);
        let dc = GetDC(h);
        let old = SelectObject(dc, self.font.get());
        let mut right = width - s(20);
        for id in BUTTONS {
            let item = GetDlgItem(h, id);
            if !item.is_null() && !self.buttons().iter().any(|b| b.0 == id) {
                ShowWindow(item, SW_HIDE);
            }
        }
        for &(id, label) in self.buttons().iter().rev() {
            let control = GetDlgItem(h, id);
            let text = wide(label);
            SetWindowTextW(control, text.as_ptr());
            let mut size: SIZE = zeroed();
            GetTextExtentPoint32W(dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
            let w = (size.cx + s(32)).max(s(96));
            let x = if id == IDCANCEL { s(20) } else { right - w };
            MoveWindow(control, x, top, w, s(40), 1);
            ShowWindow(control, SW_SHOWNA);
            right = x - s(8);
        }
        SelectObject(dc, old);
        ReleaseDC(h, dc);
    }

    unsafe fn layout(&self, h: HWND, suggested: Option<RECT>) {
        let owner = GetWindow(h, GW_OWNER);
        let anchor = if suggested.is_some() || owner.is_null() {
            h
        } else {
            owner
        };
        let dpi = GetDpiForWindow(anchor).max(96) as i32;
        let s = |n| gdi::scale(n, dpi);
        let factor = i32::from(visual::text_scale());
        let font = CreateFontW(
            -s(((14 * factor + 50) / 100).max(12)),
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
        if font.is_null() {
            return;
        }
        let old = self.font.replace(font);
        let mut control = GetWindow(h, GW_CHILD);
        while !control.is_null() {
            SendMessageW(control, WM_SETFONT, font as usize, 0);
            control = GetWindow(control, GW_HWNDNEXT);
        }
        if !old.is_null() {
            DeleteObject(old);
        }
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(
            MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let work = monitor.rcWork;
        let mut frame: RECT = zeroed();
        AdjustWindowRectExForDpi(&mut frame, STYLE, 0, WS_EX_DLGMODALFRAME, dpi as u32);
        let dx = frame.right - frame.left;
        let dy = frame.bottom - frame.top;
        let base = if matches!(self.purpose, Purpose::Profile { .. }) {
            540
        } else {
            500
        };
        let width = s(base + (factor - 100).max(0) * 4).min(work.right - work.left - dx);
        let pad = s(20);
        let inner = width - pad * 2;
        let dc = GetDC(h);
        let prev = SelectObject(dc, font);
        let mut body = RECT {
            right: inner,
            ..zeroed()
        };
        DrawTextW(
            dc,
            wide(self.header().1).as_ptr(),
            -1,
            &mut body,
            DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
        );
        let mut metrics: TEXTMETRICW = zeroed();
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, prev);
        ReleaseDC(h, dc);
        let row = metrics.tmHeight + s(4);
        let input = metrics.tmHeight + s(18);
        let position = |id, top, height| {
            MoveWindow(GetDlgItem(h, id), pad, top, inner, height, 0);
        };
        position(INFO, pad, body.bottom + s(2));
        let mut top = pad + body.bottom + s(16);
        for &(id, _) in self.fields() {
            position(id - 1, top, row);
            top += row + s(4);
            MoveWindow(
                GetDlgItem(h, id),
                pad + s(12),
                top + s(9),
                inner - s(12) * 2,
                input - s(9) * 2,
                0,
            );
            SendMessageW(
                GetDlgItem(h, id),
                EM_SETMARGINS,
                (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                0,
            );
            top += input + s(4);
            position(id + 1, top, row);
            top += row + s(12);
        }
        let height = top + s(40) + pad;
        self.place_buttons(h, dpi, width, top);
        let bounds = suggested.unwrap_or_else(|| gdi::owner_popup(anchor, width + dx, height + dy));
        SetWindowPos(
            h,
            null_mut(),
            bounds.left.min(work.right - width - dx).max(work.left),
            bounds.top.min(work.bottom - height - dy).max(work.top),
            width + dx,
            height + dy,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        RedrawWindow(
            h,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }

    unsafe fn field_rect(h: HWND, id: i32) -> RECT {
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let mut r = zeroed();
        GetWindowRect(GetDlgItem(h, id), &mut r);
        MapWindowPoints(null_mut(), h, (&mut r as *mut RECT).cast(), 2);
        InflateRect(&mut r, gdi::scale(12, dpi), gdi::scale(9, dpi));
        r
    }

    unsafe fn paint(&self, h: HWND, dc: HDC) {
        use visual::tone;
        let dpi = GetDpiForWindow(h).max(96) as i32;
        let mut bounds = zeroed();
        GetClientRect(h, &mut bounds);
        SetDCBrushColor(dc, gdi::rgb(tone::BASE));
        FillRect(dc, &bounds, GetStockObject(DC_BRUSH));
        for &(id, _) in self.fields() {
            let r = Self::field_rect(h, id);
            let error = self.hints[usize::from(id == SECOND)].get().1;
            let focused = GetFocus() == GetDlgItem(h, id);
            let radius = gdi::scale(12, dpi);
            if focused || error {
                let edge = if error { tone::DANGER } else { tone::ACCENT };
                let inset = gdi::scale(if focused { 2 } else { 1 }, dpi);
                gdi::outlined_field(dc, r, radius, edge, inset);
            } else {
                gdi::rounded(dc, r, radius, tone::FIELD, tone::BASE);
            }
        }
    }

    unsafe fn hint(&self, h: HWND, field: i32, text: &'static str, error: bool) {
        let old = self.hints[usize::from(field == SECOND)].replace((text, error));
        if old == (text, error) {
            return;
        }
        let label = GetDlgItem(h, field + 1);
        visual::dialog_danger(label, error);
        SetWindowTextW(label, wide(text).as_ptr());
        if old.1 != error {
            InvalidateRect(h, &Self::field_rect(h, field), 0);
        }
        if let Some((_, name)) = self.fields().iter().find(|f| f.0 == field) {
            crate::accessibility::name_native(
                GetDlgItem(h, field),
                wide(&format!("{name}. {text}")).as_ptr(),
            );
        }
    }

    unsafe fn update(&self, h: HWND, submitting: bool) -> bool {
        let first = GetDlgItem(h, FIRST);
        let valid = match self.purpose {
            Purpose::BotLogout => return true,
            Purpose::Coordinates => {
                let mut invalid = None;
                for (id, limit, hint, warning) in [
                    (
                        FIRST,
                        90,
                        "От −90 до 90°. Например, 55,7558.",
                        "Введи число от −90 до 90. Например, 55,7558.",
                    ),
                    (
                        SECOND,
                        180,
                        "От −180 до 180°. Например, 37,6173.",
                        "Введи число от −180 до 180. Например, 37,6173.",
                    ),
                ] {
                    let input = GetDlgItem(h, id);
                    let valid = with_ascii_field(input, |s| coordinate(s, limit)).is_some();
                    let error = !valid && (submitting || GetWindowTextLengthW(input) != 0);
                    self.hint(h, id, if error { warning } else { hint }, error);
                    if !valid && invalid.is_none() {
                        invalid = Some(input);
                    }
                }
                if submitting && IsWindowVisible(h) != 0 {
                    if let Some(input) = invalid {
                        SetFocus(input);
                    }
                }
                invalid.is_none()
            }
            Purpose::Api(_) => {
                let hash = GetDlgItem(h, SECOND);
                let good_id = with_ascii_field(first, account_data::valid_api_id);
                let good_hash = with_ascii_field(hash, account_data::valid_api_hash);
                let bad_id = !good_id && (submitting || GetWindowTextLengthW(first) > 0);
                let bad_hash = !good_hash && (submitting || GetWindowTextLengthW(hash) > 0);
                self.hint(
                    h,
                    FIRST,
                    if bad_id {
                        "Введи число от 1 до 2 147 483 647 без начального нуля."
                    } else {
                        "Числовой идентификатор приложения."
                    },
                    bad_id,
                );
                self.hint(
                    h,
                    SECOND,
                    if bad_hash {
                        "Нужно ровно 32 знака. Допустимы цифры и буквы A–F."
                    } else {
                        "32 знака, цифры и буквы A–F. Значение скрыто."
                    },
                    bad_hash,
                );
                if submitting && !(good_id && good_hash) && IsWindowVisible(h) != 0 {
                    SetFocus(if !good_id { first } else { hash });
                }
                good_id && good_hash
            }
            Purpose::Profile { profiles, bot } => {
                let name = crate::get_text(first);
                let valid = account_data::valid_profile_name(&name);
                let key = account_data::profile_key(&name);
                let found = self.keys.iter().position(|k| k == &key);
                let changed = self.duplicate.replace(found).is_some() != found.is_some();
                if changed {
                    let mut bounds: RECT = zeroed();
                    GetClientRect(h, &mut bounds);
                    let dpi = GetDpiForWindow(h).max(96) as i32;
                    self.place_buttons(h, dpi, bounds.right, bounds.bottom - gdi::scale(60, dpi));
                }
                let invalid = !valid && (submitting || !name.is_empty());
                let message = if let Some(i) = found {
                    if self.ambiguous(i) {
                        "Несколько профилей с таким именем. Выбери нужный в списке."
                    } else if profiles[i].bot {
                        "Это имя уже использует бот."
                    } else {
                        "Это имя уже использует личный аккаунт."
                    }
                } else if invalid {
                    "Введи имя длиной от 1 до 64 символов."
                } else if bot {
                    "Например, «Бот поддержки» или «Уведомления»."
                } else {
                    "Например, «Личный» или «Проекты»."
                };
                self.hint(h, FIRST, message, invalid || found.is_some());
                valid || found.is_some()
            }
        };
        for id in [IDOK, QR, PROXY] {
            let item = GetDlgItem(h, id);
            if !item.is_null() && (IsWindowEnabled(item) != 0) != valid {
                EnableWindow(item, i32::from(valid));
            }
        }
        valid
    }

    fn ambiguous(&self, first: usize) -> bool {
        self.keys[first + 1..].contains(&self.keys[first])
    }

    unsafe fn submit(&self, h: HWND, id: i32) {
        if self.closing.get() {
            return;
        }
        if !(self.allowed)() || id == IDCANCEL {
            self.end(h, None);
            return;
        }
        if !self.update(h, true) || !self.buttons().iter().any(|b| b.0 == id) {
            return;
        }
        if self.closing.get() || !(self.allowed)() {
            self.end(h, None);
            return;
        }
        match self.purpose {
            Purpose::Coordinates => {
                let lat = with_ascii_field(GetDlgItem(h, FIRST), |s| coordinate(s, 90));
                let lon = with_ascii_field(GetDlgItem(h, SECOND), |s| coordinate(s, 180));
                if let (Some(lat), Some(lon)) = (lat, lon) {
                    self.end(h, Some(Answer::Coordinates(lat, lon)));
                }
            }
            Purpose::BotLogout => {
                if matches!(id, KEEP | DELETE) {
                    self.end(
                        h,
                        Some(Answer::Logout {
                            delete: id == DELETE,
                        }),
                    );
                }
            }
            Purpose::Api(save) => {
                let saved = with_ascii_field(GetDlgItem(h, FIRST), |api_id| {
                    with_ascii_field(GetDlgItem(h, SECOND), |hash| {
                        save(api_id.trim(), hash.trim())
                    })
                });
                match saved {
                    Ok(()) => self.end(h, Some(Answer::ApiSaved)),
                    Err(_) => {
                        self.hint(
                            h,
                            SECOND,
                            "Ошибка записи. Проверь диспетчер учётных данных Windows.",
                            true,
                        );
                        SetFocus(GetDlgItem(h, SECOND));
                    }
                }
            }
            Purpose::Profile { bot, profiles } => {
                let first = GetDlgItem(h, FIRST);
                if let Some(i) = self.duplicate.get() {
                    if id == EXISTING {
                        let choice = if self.ambiguous(i) {
                            Answer::ChooseExisting
                        } else {
                            Answer::Existing(profiles[i].clone())
                        };
                        self.end(h, Some(choice));
                    } else {
                        // Enter never switches to a different profile implicitly.
                        if IsWindowVisible(h) != 0 {
                            SetFocus(first);
                        }
                        SendMessageW(first, EM_SETSEL, 0, -1);
                    }
                    return;
                }
                let method = match id {
                    QR => SignIn::Qr,
                    PROXY => SignIn::Proxy,
                    _ if bot => SignIn::Bot,
                    _ => SignIn::Phone,
                };
                self.end(
                    h,
                    Some(Answer::Create(
                        crate::get_text(first).trim().to_owned(),
                        method,
                    )),
                );
            }
        }
    }

    unsafe fn wipe(&self, h: HWND) {
        self.closing.set(true);
        for id in [SECOND, FIRST] {
            let item = GetDlgItem(h, id);
            if !item.is_null() {
                SetWindowTextW(item, w!(""));
                SendMessageW(item, EM_EMPTYUNDOBUFFER, 0, 0);
            }
        }
    }

    unsafe fn end(&self, h: HWND, answer: Option<Answer>) {
        if self.closing.get() {
            return;
        }
        self.wipe(h);
        let id = if answer.is_some() { IDOK } else { IDCANCEL };
        self.answer.set(answer);
        EndDialog(h, id as isize);
    }
}

impl Drop for Form<'_> {
    fn drop(&mut self) {
        if !self.font.get().is_null() {
            unsafe {
                DeleteObject(self.font.get());
            }
        }
    }
}

unsafe extern "system" fn procedure(h: HWND, message: u32, wp: usize, lp: isize) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        let form = &*(lp as *const Form);
        if !(form.allowed)() || !form.init(h) {
            form.end(h, None);
        }
        return 0;
    }
    let Some(form) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Form).as_ref() else {
        return 0;
    };
    match message {
        WM_COMMAND if !form.closing.get() => {
            let id = (wp & 0xffff) as i32;
            if matches!(id, FIRST | SECOND) && wp >> 16 == EN_CHANGE as usize {
                if (form.allowed)() {
                    form.update(h, false);
                } else {
                    form.end(h, None);
                }
            } else if matches!(id, FIRST | SECOND)
                && [EN_SETFOCUS, EN_KILLFOCUS].contains(&((wp >> 16) as u32))
            {
                InvalidateRect(h, &Form::field_rect(h, id), 0);
            } else if wp >> 16 == BN_CLICKED as usize && BUTTONS.contains(&id) {
                // In the exit dialog, Enter defaults to cancellation. Both
                // exit choices require their own native button notification.
                if matches!(id, KEEP | DELETE | EXISTING)
                    && (lp == 0 || lp != GetDlgItem(h, id) as isize)
                {
                    return 1;
                }
                if id == IDOK && GetFocus() == GetDlgItem(h, IDCANCEL) && lp == 0 {
                    form.end(h, None);
                } else {
                    form.submit(h, id);
                }
            } else {
                return 0;
            }
        }
        WM_CLOSE => form.end(h, None),
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(h, &mut ps);
            form.paint(h, dc);
            EndPaint(h, &ps);
        }
        WM_PRINTCLIENT => form.paint(h, wp as HDC),
        privacy::SESSION_CHANGE if wp == privacy::SESSION_LOCK => form.end(h, None),
        WM_DPICHANGED => form.layout(h, Some(*(lp as *const RECT))),
        WM_DESTROY => {
            form.wipe(h);
            for &(id, _) in form.fields() {
                let field = GetDlgItem(h, id);
                if !field.is_null() {
                    crate::accessibility::clear_native(field);
                }
            }
            if form.registered.replace(false) {
                WTSUnRegisterSessionNotification(h);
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

    /// Modeless, hidden copy of the exact native dialog. No foreground window,
    /// queued input, credential provider, local profile or Telegram client.
    unsafe fn open(form: &Form<'_>) -> HWND {
        let template = [STYLE, 0, 0, 0, 0, 0];
        let h = CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            template.as_ptr().cast(),
            null_mut(),
            Some(procedure),
            form as *const _ as isize,
        );
        assert!(!h.is_null() && IsWindowVisible(h) == 0);
        h
    }

    unsafe fn finish(h: HWND) {
        if IsWindow(h) != 0 {
            assert_eq!(IsWindowVisible(h), 0);
            DestroyWindow(h);
        }
    }

    unsafe fn press(h: HWND, id: i32) {
        SendMessageW(h, WM_COMMAND, id as usize, GetDlgItem(h, id) as isize);
    }

    unsafe fn check_controls(form: &Form<'_>, h: HWND) {
        let mut client: RECT = zeroed();
        GetClientRect(h, &mut client);
        let mut right = 0;
        for &(id, _) in form.buttons() {
            let item = GetDlgItem(h, id);
            let mut r: RECT = zeroed();
            GetWindowRect(item, &mut r);
            MapWindowPoints(null_mut(), h, (&mut r as *mut RECT).cast(), 2);
            assert!(
                r.left >= right && r.right <= client.right && r.bottom <= client.bottom,
                "button {id} spans {}..{}, prior edge {right}, client {}",
                r.left,
                r.right,
                client.right
            );
            right = r.right;
        }
    }

    #[test]
    fn configured_client_only_explains_the_selected_sign_in_method() {
        for bot in [true, false] {
            assert!(!profile_help(bot, true).contains("API"));
            assert!(profile_help(bot, false).contains("API ID и API hash"));
        }
        assert!(profile_help(true, true).contains("@BotFather"));
        assert!(profile_help(false, true).contains("QR-код"));
        assert!(profile_help(false, true).contains("прокси"));
    }

    #[test]
    fn coordinates_have_separate_bounds_and_exact_review_precision() {
        assert_eq!(coordinate(" +90,000 ", 90), Some(90_000_000));
        assert_eq!(coordinate("-180", 180), Some(-180_000_000));
        assert_eq!(coordinate(" 37.12345649 ", 180), Some(37_123_456));
        assert_eq!(coordinate("-0,0000005", 90), Some(-1));
        for invalid in [
            "",
            "-",
            "+1.",
            "0,1.2",
            "NaN",
            "-Infinity",
            "1e1",
            "90.00000000000000001",
            "-90,0001",
            "12 34",
            "55.75,37.61",
            "--11",
            "++3",
            "-+4",
            "1000",
            "2147483647",
        ] {
            assert_eq!(coordinate(invalid, 90), None);
        }
    }

    #[test]
    fn native_manual_location_validates_both_fields_and_never_approves_on_cancel() {
        unsafe {
            let prior = visual::text_scale();
            visual::set_text_scale(130);
            for command in [
                IDCANCEL,
                WM_CLOSE as i32,
                privacy::SESSION_CHANGE as i32,
                -1,
                IDOK,
            ] {
                let active = Cell::new(true);
                let allowed = || active.get();
                let form = Form::new(Purpose::Coordinates, &allowed);
                let h = open(&form);
                check_controls(&form, h);
                let lat = GetDlgItem(h, FIRST);
                let lon = GetDlgItem(h, SECOND);
                assert_eq!(SendMessageW(lon, EM_GETPASSWORDCHAR, 0, 0), 0);
                assert_eq!(crate::get_text(GetDlgItem(h, FIRST - 1)), "Широта");
                assert_eq!(crate::get_text(GetDlgItem(h, SECOND - 1)), "Долгота");
                SetWindowTextW(lat, w!("91"));
                SetWindowTextW(lon, w!("-180"));
                assert!(form.hints[0].get().1 && !form.hints[1].get().1);
                assert_eq!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                press(h, IDOK);
                assert!(!form.closing.get());
                SetWindowTextW(lat, w!("55,7558"));
                SetWindowTextW(lon, w!("-181"));
                assert!(!form.hints[0].get().1 && form.hints[1].get().1);
                assert_eq!(crate::get_text(lat), "55,7558");
                SetWindowTextW(lon, w!("−37.6173"));
                assert_ne!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                match command {
                    IDCANCEL => press(h, IDCANCEL),
                    IDOK => press(h, IDOK),
                    -1 => {
                        active.set(false);
                        press(h, IDOK);
                    }
                    x if x == privacy::SESSION_CHANGE as i32 => {
                        SendMessageW(h, privacy::SESSION_CHANGE, privacy::SESSION_LOCK, 0);
                    }
                    _ => {
                        SendMessageW(h, WM_CLOSE, 0, 0);
                    }
                }
                assert!(form.closing.get());
                let answer = form.answer.take();
                if command == IDOK {
                    assert!(matches!(
                        answer,
                        Some(Answer::Coordinates(55_755_800, -37_617_300))
                    ));
                } else {
                    assert!(answer.is_none());
                }
                for field in [lat, lon] {
                    assert_eq!(GetWindowTextLengthW(field), 0);
                    assert_eq!(SendMessageW(field, EM_CANUNDO, 0, 0), 0);
                }
                finish(h);
            }
            visual::set_text_scale(prior);
        }
    }

    #[test]
    fn native_api_fields_stay_in_place_and_are_cleared_on_cancel_lock_and_success() {
        unsafe {
            let writes = Cell::new(0);
            let save = |_: &str, _: &str| {
                writes.set(writes.get() + 1);
                Ok(())
            };
            let allowed = Cell::new(true);
            let valid = || allowed.get();
            let prior = visual::text_scale();
            visual::set_text_scale(130);
            for command in [
                IDCANCEL,
                WM_CLOSE as i32,
                privacy::SESSION_CHANGE as i32,
                -1,
                IDOK,
            ] {
                allowed.set(true);
                let form = Form::new(Purpose::Api(&save), &valid);
                let h = open(&form);
                check_controls(&form, h);
                let id = GetDlgItem(h, FIRST);
                let hash = GetDlgItem(h, SECOND);
                assert_ne!(
                    GetWindowLongPtrW(hash, GWL_STYLE) as u32 & ES_PASSWORD as u32,
                    0
                );
                assert_ne!(SendMessageW(hash, EM_GETPASSWORDCHAR, 0, 0), 0);
                SetWindowTextW(id, w!("01"));
                SetWindowTextW(hash, wide(&"a".repeat(32)).as_ptr());
                assert_eq!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                press(h, IDOK);
                assert!(!form.closing.get() && writes.get() == 0);
                SetWindowTextW(id, w!("123"));
                SetWindowTextW(hash, wide(&"a".repeat(33)).as_ptr());
                assert_eq!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                press(h, IDOK);
                assert!(!form.closing.get() && writes.get() == 0);
                assert_eq!(crate::get_text(id), "123");
                SetWindowTextW(hash, wide(&"0".repeat(32)).as_ptr());
                assert_ne!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                match command {
                    IDCANCEL => press(h, IDCANCEL),
                    IDOK => press(h, IDOK),
                    -1 => {
                        allowed.set(false);
                        press(h, IDOK);
                    }
                    x if x == privacy::SESSION_CHANGE as i32 => {
                        SendMessageW(h, privacy::SESSION_CHANGE, privacy::SESSION_LOCK, 0);
                    }
                    _ => {
                        SendMessageW(h, WM_CLOSE, 0, 0);
                    }
                }
                assert!(form.closing.get());
                assert_eq!(writes.get(), usize::from(command == IDOK));
                assert_eq!(GetWindowTextLengthW(hash), 0);
                assert_eq!(SendMessageW(hash, EM_CANUNDO, 0, 0), 0);
                finish(h);
            }
            visual::set_text_scale(prior);
        }
    }

    #[test]
    fn duplicate_profile_name_remains_editable_or_selects_the_exact_profile() {
        let profiles = [Profile {
            id: "synthetic-A".into(),
            name: "Первый бот".into(),
            bot: true,
        }];
        let raw = "  ПЕРВЫЙ  бОт ";
        unsafe {
            let prior = visual::text_scale();
            for percent in [100, 130] {
                visual::set_text_scale(percent);
                for action in [EXISTING, QR, PROXY, IDOK] {
                    let form = Form::new(
                        Purpose::Profile {
                            bot: false,
                            profiles: &profiles,
                        },
                        &|| true,
                    );
                    let h = open(&form);
                    let name = GetDlgItem(h, FIRST);
                    SetWindowTextW(name, wide(raw).as_ptr());
                    assert!(crate::get_text(GetDlgItem(h, FIRST + 1)).contains("бот"));
                    check_controls(&form, h);
                    press(h, IDOK);
                    assert_eq!(crate::get_text(name), raw);
                    assert!(!form.closing.get());
                    if action != EXISTING {
                        SetWindowTextW(name, w!("Другой"));
                        check_controls(&form, h);
                    }
                    press(h, action);
                    let ok = match form.answer.take() {
                        Some(Answer::Existing(p)) => p == profiles[0] && action == EXISTING,
                        Some(Answer::Create(s, m)) => {
                            s == "Другой"
                                && matches!(
                                    (action, m),
                                    (IDOK, SignIn::Phone)
                                        | (QR, SignIn::Qr)
                                        | (PROXY, SignIn::Proxy)
                                )
                        }
                        _ => false,
                    };
                    assert!(ok);
                    finish(h);
                }
            }
            let ambiguous = [
                profiles[0].clone(),
                Profile {
                    id: "synthetic-B".into(),
                    name: "ПЕРВЫЙ  бот".into(),
                    bot: false,
                },
            ];
            let form = Form::new(
                Purpose::Profile {
                    bot: false,
                    profiles: &ambiguous,
                },
                &|| true,
            );
            let h = open(&form);
            SetWindowTextW(GetDlgItem(h, FIRST), wide(raw).as_ptr());
            press(h, EXISTING);
            assert!(matches!(form.answer.take(), Some(Answer::ChooseExisting)));
            finish(h);
            visual::set_text_scale(prior);
        }
    }

    #[test]
    fn bot_exit_choices_and_cancellation_gate_the_real_command_queue() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
        unsafe {
            let _apartment = crate::accessibility::Apartment::new();
            let _graphics = crate::rich_layout::ThreadGraphics;
            let app = crate::create().unwrap();
            let (mut session, commands, _events) = crate::network::memory_session();
            session.profile.bot = true;
            app.session.replace(Some(session));
            app.reset_model("Тест", true, false);
            let original = serde_json::json!({"@type":"message","chat_id":3,"id":5,"date":1,"can_be_saved":true,
                "content":{"@type":"messageText","text":{"text":"Тест"}}});
            app.resume.borrow_mut().bot.event(&original, 0);
            let cached = app.resume.borrow().bot.snapshot()["rows"][0].clone();
            assert_eq!(cached["id"], original["id"]);
            visual::set_text_scale(130);
            for command in [
                IDCANCEL,
                WM_CLOSE as i32,
                VK_ESCAPE as i32,
                -1,
                KEEP,
                DELETE,
            ] {
                app.model.borrow_mut().ready = true;
                app.resume.borrow_mut().delete_bot_on_logout = false;
                commands.try_iter().for_each(drop);
                app.logout(|_, allowed| {
                    let form = Form::new(Purpose::BotLogout, allowed);
                    let h = open(&form);
                    check_controls(&form, h);
                    if command == WM_CLOSE as i32 {
                        SendMessageW(h, WM_CLOSE, 0, 0);
                    } else if command == VK_ESCAPE as i32 {
                        let mut msg: MSG = zeroed();
                        msg.hwnd = h;
                        msg.message = WM_KEYDOWN;
                        msg.wParam = VK_ESCAPE as usize;
                        IsDialogMessageW(h, &mut msg);
                    } else if command == -1 {
                        app.locked.set(true);
                        press(h, DELETE);
                    } else {
                        press(h, command);
                    }
                    assert!(form.closing.get());
                    finish(h);
                    match form.answer.take() {
                        Some(Answer::Logout { delete }) => Some(delete),
                        _ => None,
                    }
                });
                app.locked.set(false);
                app.busy.set(false);
                let sent = commands
                    .try_iter()
                    .filter(|v| v["@type"] == "logOut")
                    .count();
                assert_eq!(sent, usize::from(matches!(command, KEEP | DELETE)));
                assert_eq!(app.resume.borrow().delete_bot_on_logout, command == DELETE);
                assert_eq!(app.model.borrow().ready, sent == 0);
                assert_eq!(app.resume.borrow().bot.snapshot()["rows"][0], cached);
                if sent > 0 {
                    app.finish_bot_logout();
                }
                assert_eq!(
                    app.resume.borrow().bot.chats().count(),
                    usize::from(command != DELETE)
                );
            }
            visual::set_text_scale(100);
            assert_eq!(IsWindowVisible(app.hwnd), 0);
            DestroyWindow(app.hwnd);
        }
    }
}
