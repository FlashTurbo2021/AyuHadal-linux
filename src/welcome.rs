//! The welcome surface owns the entire client during sign-in. Once connected,
//! the empty-chat view uses only the space to the right of the chat list.
use crate::{
    gdi::*,
    model::{Model, HEAD},
    view::theme,
    App,
};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub(crate) const DETAILS: u8 = 10;
const SETTINGS: u8 = 11;

fn first_run_help(configured: bool) -> [&'static str; 2] {
    if configured {
        ["Имя профиля будет видно только в Hadal.", "Если нужен прокси, настрой его до входа."]
    } else {
        ["Для первого входа нужны API ID и API hash.", "Выбери локальное имя и, если нужно, прокси."]
    }
}

/// Never derive an explanation from a raw server response, credentials, or
/// the QR login link. Only the local, user-facing status belongs here.
pub(crate) fn sign_in_status(status: &str, stream: bool) -> &str {
    if stream {
        "Сведения о входе скрыты в режиме стрима."
    } else if status.is_empty() {
        "Проверяю состояние входа…"
    } else {
        status
    }
}

#[derive(Clone, Copy)]
struct Button {
    id: u8,
    label: &'static str,
    glyph: &'static str,
    rect: [i32; 4],
}

struct Layout {
    card: [i32; 4],
    qr_beside: bool,
    top: i32,
    icon: i32,
    title_h: i32,
    line_h: i32,
    buttons: [Button; 3],
}

fn layout(g: Geo, has_profile: bool, ready: bool, qr: bool, contact: bool) -> Layout {
    let factor = i32::from(crate::visual_system::text_scale());
    let line_h = (20 * factor + 99) / 100;
    let title_h = (32 * factor + 99) / 100;
    let short = g.h < 450;
    let pad = if short { 16 } else { 24 };
    let gap = if short { 8 } else { 12 };
    let x0 = if ready { g.side } else { 0 };
    let y0 = if ready { HEAD } else { 0 };
    let space = (g.h - y0).max(0);
    let mid = (x0 + g.w) / 2;
    // At the minimum height stacking the instructions below the QR leaves
    // very few pixels per module. Keep the 224 DIP scan area beside them.
    let qr_beside = qr && space < 552 && g.w - x0 >= 640;
    let card_w = if qr_beside { 608 } else { (g.w - x0 - 24).clamp(0, 464) };
    let w = if qr_beside { card_w - 3 * 24 - 224 } else { (card_w - if ready { 24 } else { 64 }).max(0) };
    let h = if short { 44 } else { 48 };
    let buttons_h = 2 * h + 8 + if ready { 0 } else { 48 };
    let (fixed, icon_limit) = if qr {
        (pad * 2 + gap * 2 + line_h * 3 + buttons_h, 224)
    } else {
        let lines = if ready || has_profile { 3 } else { 1 };
        let footer = if !ready && !has_profile { gap + line_h * 2 } else { 0 };
        (pad * 2 + gap * 3 + title_h + line_h * lines + buttons_h + footer, 56)
    };
    let icon = if qr_beside { 224 } else { (space - fixed - 16).clamp(0, icon_limit) };
    let height = if qr_beside { fixed.max(icon + pad * 2) } else { fixed + icon };
    let y = y0 + (space - height).max(0) / 2;
    let top = y + pad;
    let by = y + height - pad - buttons_h - if !ready && !has_profile && !qr { gap + line_h * 2 } else { 0 };

    let left = if qr_beside { mid + card_w / 2 - 24 - w } else { mid - w / 2 };
    let make = |id, label, glyph, y, h| Button { id, label, glyph, rect: [left, y, w, h] };
    let primary = if qr {
        make(5, "Обновить QR-код", "\u{e72c}", by, h)
    } else if ready {
        if contact {
            make(6, "Новый чат", "\u{e710}", by, h)
        } else {
            make(6, "Обновить чаты", "\u{e72c}", by, h)
        }
    } else if has_profile {
        make(5, "Продолжить вход", "\u{e72a}", by, h)
    } else {
        make(1, "Войти по телефону или QR-коду", "\u{e8ea}", by, h)
    };
    let secondary = if qr {
        make(9, "Войти по номеру телефона", "\u{e717}", by + h + 8, h)
    } else if ready {
        make(3, "Мои аккаунты", "\u{e716}", by + h + 8, h)
    } else if has_profile {
        make(DETAILS, "Подробнее о входе", "\u{e946}", by + h + 8, h)
    } else {
        make(2, "Подключить бота по токену", "\u{e99a}", by + h + 8, h)
    };
    let accounts = make(if ready { 0 } else { 3 }, "Мои аккаунты", "\u{e716}", by + 2 * h + 16, 40);
    Layout {
        card: [mid - card_w / 2, y, card_w, height],
        qr_beside,
        top,
        icon,
        title_h,
        line_h,
        buttons: [primary, secondary, accounts],
    }
}

pub fn action(g: Geo, x: i32, y: i32, has_profile: bool, ready: bool, qr: bool) -> u8 {
    layout(g, has_profile, ready, qr, false)
        .buttons
        .iter()
        .find(|b| b.id != 0 && crate::composer_geometry::contains(b.rect, x, y))
        .map_or(0, |b| b.id)
}

pub(crate) fn accessible_items(
    g: Geo,
    has_profile: bool,
    ready: bool,
    qr: bool,
    contact: bool,
) -> Vec<(u8, &'static str, [i32; 4])> {
    layout(g, has_profile, ready, qr, contact)
        .buttons
        .into_iter()
        .filter(|b| b.id != 0)
        .map(|b| (b.id, b.label, b.rect))
        .collect()
}

impl App {
    /// Some(0) is still a hit on the sign-in surface. Do not pass it on to
    /// chat filters, the splitter, or hidden controls underneath the card.
    pub(crate) fn login_hit(&self, x: i32, y: i32) -> Option<u8> {
        let m = self.model.try_borrow().ok()?;
        (!m.ready && !m.demo)
            .then(|| action(self.geo.get(), x, y, !m.profile.is_empty(), false, self.account_ui.qr_active()))
    }

    pub(crate) unsafe fn login_hover(&self, x: i32, y: i32) -> bool {
        let Some(id) = self.login_hit(x, y).filter(|_| !self.panel.open()) else {
            self.account_ui.welcome_hot.set(0);
            return false;
        };
        let g = self.geo.get();
        let id = if crate::settings::gear(g, x, y) { SETTINGS } else { id };
        let prev = self.account_ui.welcome_hot.replace(id);
        if prev != id {
            let has_profile = !self.model.borrow().profile.is_empty();
            let buttons = layout(g, has_profile, false, self.account_ui.qr_active(), false).buttons;
            let settings = crate::sidebar_layout::settings();
            for (key, [l, t, w, h]) in buttons.iter().map(|b| (b.id, b.rect)).chain([(SETTINGS, settings)]) {
                if key == id || key == prev {
                    InvalidateRect(self.hwnd, &g.rect(l, t, w, h), 0);
                }
            }
        }
        true
    }
}

pub(crate) unsafe fn draw_login(p: &Pen, m: &Model, app: &App) {
    let hot = app.account_ui.welcome_hot.get();
    let qr = app.account_ui.qr.borrow();
    draw_card(p, &m.status, &m.profile, false, m.bot, m.stream, app.account_ui.qr_active(), qr.as_ref(), hot);
    let t = theme();
    let [x, y, w, h] = crate::sidebar_layout::settings();
    if hot == SETTINGS {
        p.pill(x + (w - h) / 2, y, h, h, h / 2, t.field, t.wall);
    }
    p.text(x, y, w, h, "\u{e713}", ICON, if hot == SETTINGS { t.accent } else { t.secondary }, DT_CENTER);
    app.draw_update_button(p, &t);
}

pub unsafe fn draw(
    p: &Pen,
    status: &str,
    profile: &str,
    ready: bool,
    bot: bool,
    stream: bool,
    qr: bool,
    matrix: Option<&crate::account_data::QrMatrix>,
) {
    draw_card(p, status, profile, ready, bot, stream, qr, matrix, 0)
}

/// Only the bounded preview is painted; the full explanation stays in the
/// model and is available in the keyboard-scrollable Details dialog.
unsafe fn status_preview(p: &Pen, mut r: RECT, status: &str, color: u32) {
    let mut buffer = [0u16; 512];
    let mut n = 0;
    for ch in status.chars() {
        if n + ch.len_utf16() >= buffer.len() {
            buffer[n] = '…' as u16;
            n += 1;
            break;
        }
        n += ch.encode_utf16(&mut buffer[n..]).len();
    }
    SelectObject(p.dc, p.fonts.0[SUB]);
    SetTextColor(p.dc, rgb(color));
    let flags = DT_WORDBREAK | DT_CENTER | DT_NOPREFIX | DT_EDITCONTROL;
    let mut measured = r;
    DrawTextW(p.dc, buffer.as_ptr(), n as i32, &mut measured, flags | DT_CALCRECT);
    r.top += (r.bottom - measured.bottom).max(0) / 2;
    DrawTextW(p.dc, buffer.as_ptr(), n as i32, &mut r, flags | DT_END_ELLIPSIS);
}

unsafe fn logo(p: &Pen, mid: i32, y: i32, size: i32) {
    let g = p.g;
    if size < 24 || RectVisible(p.dc, &g.rect(mid - size / 2, y, size, size)) == 0 {
        return;
    }
    let n = g.s(size);
    let icon = LoadImageW(
        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()),
        1usize as _,
        IMAGE_ICON,
        n,
        n,
        LR_SHARED,
    );
    if icon.is_null()
        || DrawIconEx(p.dc, g.s(mid) - n / 2, g.s(y), icon, n, n, 0, std::ptr::null_mut(), DI_NORMAL) == 0
    {
        p.text(mid - size / 2, y, size, size, "H", TITLE, theme().accent, DT_CENTER);
    }
}

unsafe fn draw_qr(p: &Pen, mid: i32, y: i32, size: i32, matrix: &crate::account_data::QrMatrix) {
    let g = p.g;
    // Keep an exact four-module quiet zone at fractional DPI. Run-length
    // drawing avoids a GDI call per adjacent module.
    let step = g.s(size) / (matrix.size + 8);
    if step < 1 {
        return;
    }
    let side = step * (matrix.size + 8);
    let left = g.s(mid) - side / 2;
    let top = g.s(y) + (g.s(size) - side) / 2;
    let brush = GetStockObject(DC_BRUSH);
    SetDCBrushColor(p.dc, 0xffffff);
    FillRect(p.dc, &RECT { left, top, right: left + side, bottom: top + side }, brush);
    SetDCBrushColor(p.dc, 0);
    for row in 0..matrix.size {
        let mut col = 0;
        while col < matrix.size {
            if !matrix.dark(col, row) {
                col += 1;
                continue;
            }
            let start = col;
            while col < matrix.size && matrix.dark(col, row) {
                col += 1;
            }
            let y = top + (row + 4) * step;
            FillRect(
                p.dc,
                &RECT {
                    left: left + (start + 4) * step,
                    top: y,
                    right: left + (col + 4) * step,
                    bottom: y + step,
                },
                brush,
            );
        }
    }
}

unsafe fn draw_card(
    p: &Pen,
    status: &str,
    profile: &str,
    ready: bool,
    bot: bool,
    stream: bool,
    qr: bool,
    matrix: Option<&crate::account_data::QrMatrix>,
    hot: u8,
) {
    let g = p.g;
    let has_profile = !profile.is_empty();
    let l = layout(g, has_profile, ready, qr, !bot && !stream);
    let t = theme();
    let [x, y, w, h] = l.card;
    let mid = x + w / 2;
    let wall_x = if ready { g.side } else { 0 };
    let wall_y = if ready { HEAD } else { 0 };
    p.fill(wall_x, wall_y, g.w - wall_x + 2, g.h - wall_y + 2, t.wall);
    if RectVisible(p.dc, &g.rect(x, y, w, h)) == 0 {
        return;
    }
    p.pill(x, y, w, h, 20, t.base, t.wall);
    let gap = if g.h < 450 { 8 } else { 12 };
    let line = l.line_h;
    let body_x = x + 16;
    let body_w = (w - 32).max(0);
    let title_y = l.top + l.icon + gap;
    if qr {
        let (mid, top, body_x, body_w, title_y) = if l.qr_beside {
            let [left, by, bw, _] = l.buttons[0].rect;
            (x + 24 + l.icon / 2, y + (h - l.icon) / 2, left, bw, by - gap * 2 - line * 3)
        } else {
            (mid, l.top, body_x, body_w, title_y)
        };
        if let Some(q) = matrix.filter(|q| !stream && g.s(l.icon) >= q.size + 8) {
            if RectVisible(p.dc, &g.rect(mid - l.icon / 2, top, l.icon, l.icon)) != 0 {
                draw_qr(p, mid, top, l.icon, q);
            }
        } else {
            let text = if stream {
                "QR-код скрыт в режиме стрима."
            } else {
                "QR-код недоступен. Обнови его ниже."
            };
            status_preview(p, g.rect(mid - l.icon / 2, top, l.icon, l.icon), text, t.secondary);
        }
        p.text(body_x, title_y, body_w, line, "Открой Telegram на телефоне", BOLD, t.ink, DT_CENTER);
        p.text(body_x, title_y + line, body_w, line, "Настройки → Устройства →", SUB, t.secondary, DT_CENTER);
        p.text(body_x, title_y + line * 2, body_w, line, "Подключить устройство", SUB, t.secondary, DT_CENTER);
    } else {
        logo(p, mid, l.top, l.icon);
        let title = if !has_profile {
            "Hadal"
        } else if stream {
            "Профиль"
        } else {
            profile
        };
        p.text(body_x, title_y, body_w, l.title_h, title, TITLE, t.ink, DT_CENTER);
        let text_y = title_y + l.title_h + gap / 2;
        if ready {
            let label = if stream { "Режим стрима" } else { status };
            p.text(body_x, text_y, body_w, line, label, SUB, t.secondary, DT_CENTER);
            let prompt = if bot {
                "Чтобы начать чат, отправь боту сообщение в Telegram."
            } else {
                "Выбери диалог слева"
            };
            status_preview(p, g.rect(body_x, text_y + line, body_w, line * 2), prompt, t.ink);
        } else if has_profile {
            let label = sign_in_status(status, stream);
            status_preview(p, g.rect(body_x, text_y, body_w, line * 3), label, t.secondary);
        } else {
            p.text(body_x, text_y, body_w, line, "Клиент Telegram для Windows", SUB, t.secondary, DT_CENTER);
            let foot_y = l.buttons[2].rect[1] + 40 + gap;
            let help = first_run_help(crate::credentials::BUNDLED);
            p.text(body_x, foot_y, body_w, line, help[0], SMALL, t.soft, DT_CENTER);
            p.text(body_x, foot_y + line, body_w, line, help[1], SMALL, t.soft, DT_CENTER);
        }
    }
    for (i, b) in l.buttons.iter().enumerate() {
        let [x, y, w, h] = b.rect;
        if b.id == 0 || RectVisible(p.dc, &g.rect(x, y, w, h)) == 0 {
            continue;
        }
        let hovered = b.id == hot;
        let (bg, ink) = match i {
            0 => (if hovered { t.ink } else { t.accent }, t.on_accent),
            1 => (if hovered { t.hover } else { t.field }, t.ink),
            _ => (if hovered { t.field } else { t.base }, t.accent),
        };
        if bg != t.base {
            p.pill(x, y, w, h, h / 2, bg, t.base);
        }
        let width = p.label_width(b.label, BOLD, h);
        if width + 60 <= w {
            let start = x + (w - width - 28) / 2;
            p.text(start, y, 20, h, b.glyph, ICON, ink, DT_CENTER);
            p.text(x + 28, y, w - 28, h, b.label, BOLD, ink, DT_CENTER);
        } else {
            p.text(x + 4, y, w - 8, h, b.label, BOLD, ink, DT_CENTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn welcome_help_matches_the_client_configuration() {
        assert!(first_run_help(true).iter().all(|line| !line.contains("API")));
        assert!(first_run_help(true)[1].contains("прокси"));
        assert!(first_run_help(false)[0].contains("API ID и API hash"));
    }

    #[test]
    fn full_status_keeps_the_last_instruction_and_obeys_the_stream_mask() {
        let full = "Проверь подключение. ".repeat(100) + "Последняя инструкция.";
        assert_eq!(sign_in_status(&full, false), full);
        assert!(!sign_in_status(&full, true).contains("инструкция"));
    }
    #[test]
    fn welcome_controls_center_and_match_native_hit_test() {
        let prior = crate::visual_system::text_scale();
        for scale_percent in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(scale_percent);
            for dpi in [96, 120, 144, 168, 192] {
                for (width, height) in [(710, 400), (710, 425), (710, 465), (1100, 725), (1440, 900)] {
                    let mut g = Geo::from_pixels(scale(width, dpi), scale(height, dpi), dpi);
                    g.side = crate::visual_data::sidebar(g.w, 600);
                    for (profile, ready, qr) in
                        [(false, false, false), (true, false, false), (true, false, true), (true, true, false)]
                    {
                        let controls = accessible_items(g, profile, ready, qr, true);
                        let card = layout(g, profile, ready, qr, true).card;
                        assert_eq!(controls.len(), if ready { 2 } else { 3 });
                        assert_eq!(card[0] + card[2] / 2, (g.w + if ready { g.side } else { 0 }) / 2);
                        assert!(card[1] >= if ready { HEAD } else { 0 });
                        assert!(card[1] + card[3] <= g.h);
                        let mut last = card[1];
                        for (id, _, [x, y, w, h]) in controls {
                            assert!(x >= card[0] && x + w <= card[0] + card[2]);
                            assert!(y >= last && y + h <= card[1] + card[3]);
                            assert_eq!(action(g, x + w / 2, y + h / 2, profile, ready, qr), id);
                            assert_eq!(action(g, x, y, profile, ready, qr), id);
                            assert_eq!(action(g, x + w, y, profile, ready, qr), 0);
                            assert_eq!(action(g, x, y + h, profile, ready, qr), 0);
                            last = y + h;
                        }
                    }
                    assert_eq!(accessible_items(g, true, true, false, true)[0].1, "Новый чат");
                    assert_eq!(accessible_items(g, true, true, false, false)[0].1, "Обновить чаты");
                    assert_eq!(accessible_items(g, true, false, false, true)[1].0, DETAILS);
                }
            }
        }
        crate::visual_system::set_text_scale(prior);
    }

    #[test]
    fn hidden_native_sign_in_surfaces() {
        use crate::visual_system as visual;
        unsafe {
            let _apartment = crate::accessibility::Apartment::new();
            let _graphics = crate::rich_layout::ThreadGraphics;
            let app = crate::create().unwrap();
            assert_eq!(IsWindowVisible(app.hwnd), 0);
            for (width, height, percent, palette, suffix) in
                [(1100, 725, 100, 1, "dark"), (710, 465, 130, 1, "narrow"), (710, 465, 130, 2, "light")]
            {
                let mut prefs = app.preferences.get();
                prefs.theme = palette;
                prefs.text_scale = percent;
                prefs.motion = false;
                app.preferences.set(prefs);
                visual::refresh(palette);
                app.update_fonts();
                let dpi = app.geo.get().dpi;
                let mut size = RECT { left: 0, top: 0, right: scale(width, dpi), bottom: scale(height, dpi) };
                windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi(&mut size, crate::STYLE, 0, 0, dpi as u32);
                SetWindowPos(
                    app.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    size.right - size.left,
                    size.bottom - size.top,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                app.reset_model("", false, false);
                let g = app.geo.get();
                crate::check::frame(&app, &format!("login-first-{suffix}"));
                let items = accessible_items(g, false, false, false, true);
                for (id, _, [x, y, _, h]) in items {
                    assert_eq!(app.login_hit(x + 2, y + h / 2), Some(id));
                    assert!(!app.sidebar_split_hit(g.side, y + h / 2));
                    assert!(app.login_hover(x + 2, y + h / 2));
                    assert_eq!(app.account_ui.welcome_hot.get(), id);
                }
                app.login_hover(-1, -1);
                assert_eq!(app.account_ui.welcome_hot.get(), 0);
                app.reset_model("Тестовый профиль", false, false);
                app.model.borrow_mut().status =
                    "Длинное пояснение о состоянии подключения. ".repeat(11) + "Попробуй снова.";
                crate::check::frame(&app, &format!("login-status-{suffix}"));
                app.account_event(&serde_json::json!({"@type":"updateAuthorizationState","authorization_state":{
                    "@type":"authorizationStateWaitOtherDeviceConfirmation","link":"tg://login?token=ABCD1234567_abcd-XYZ"}}));
                assert!(app.account_ui.qr_active());
                crate::check::frame(&app, &format!("login-qr-{suffix}"));
                assert!(app.disconnect());
            }
            assert_eq!(IsWindowVisible(app.hwnd), 0);
            DestroyWindow(app.hwnd);
            visual::set_text_scale(100);
            visual::refresh(1);
        }
    }
}
