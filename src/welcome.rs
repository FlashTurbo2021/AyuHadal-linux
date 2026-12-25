//! Sign-in and empty-chat views. Painting and hit-testing share one layout.
use crate::{gdi::*, model::HEAD, view::theme};
use windows_sys::Win32::Graphics::Gdi::*;

struct Button {
    id: u8,
    label: &'static str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn layout(g: Geo, has_profile: bool, ready: bool, qr_mode: bool, contact: bool) -> (i32, i32, [Button; 3]) {
    let mid = (g.side + g.w) / 2;
    let compact = if qr_mode {(390-(g.h-HEAD)).clamp(0,100)} else {0};
    let height = if qr_mode {390-compact} else {match (has_profile, ready) {
        (false, _) => 278,
        (true, false) => 262,
        (true, true) => 308,
    }};
    let top = HEAD + ((g.h - HEAD - height) / 2).max(0);
    let w = (g.w - g.side - 32).clamp(0, 300);
    let left = mid - w / 2;
    let button = |id, label, x, dy, w, h| Button {
        id,
        label,
        x,
        y: top + dy - if qr_mode {compact} else {0},
        w,
        h,
    };
    let primary = if qr_mode {button(5,"Обновить QR-код",left,244,w,42)} else {match (has_profile, ready) {
        (false, _) => button(1, "Войти в Telegram", left, 136, w, 42),
        (true, false) => button(5, "Продолжить вход", left, 168, w, 42),
        (true, true) => button(6, if contact {"Новый чат"} else {"Обновить чаты"}, left, 214, w, 42),
    }};
    let secondary = if qr_mode {button(9,"Войти по номеру телефона",left,294,w,42)} else if has_profile {
        button(3, "Мои аккаунты", left, primary.y - top + 52, w, 42)
    } else {
        button(2, "Подключить бота", left, 188, w, 42)
    };
    let accounts = button(3, "Мои аккаунты", left, if qr_mode{346}else{242}, w, 36);
    (mid, top, [primary, secondary, accounts])
}

pub fn action(g: Geo, x: i32, y: i32, has_profile: bool, ready: bool, qr_mode:bool) -> u8 {
    let (_, _, buttons) = layout(g, has_profile, ready, qr_mode, false);
    buttons
        .iter()
        .take(if has_profile&&!qr_mode { 2 } else { 3 })
        .find(|b| (b.x..b.x + b.w).contains(&x) && (b.y..b.y + b.h).contains(&y))
        .map_or(0, |b| b.id)
}

pub unsafe fn draw(p: &Pen, status: &str, profile: &str, ready: bool, bot: bool, stream:bool, qr_mode:bool, qr:Option<&crate::account_data::QrMatrix>) {
    let g = p.g;
    let has_profile = !profile.is_empty();
    let (mid, top, buttons) = layout(g, has_profile, ready, qr_mode, !bot&&!stream);
    let t = theme();
    p.fill(g.side, HEAD, g.w - g.side + 2, g.h - HEAD + 2, t.wall);
    let w = (g.w - g.side - 32).clamp(0, 440);
    let x = mid - w / 2;
    if qr_mode {
        let compact=(390-(g.h-HEAD)).clamp(0,100);
        // QR modules are drawn on an integer device-pixel grid, not rescaled
        // glyphs. Include the four-module white quiet zone at every DPI.
        if let Some(q)=qr {
            let step=(g.s(186-compact)/(q.size+8)).max(1);let size=step*(q.size+8);
            let left=g.s(mid)-size/2;let yy=g.s(top+2);
            let brush=GetStockObject(DC_BRUSH) as windows_sys::Win32::Graphics::Gdi::HBRUSH;
            SetDCBrushColor(p.dc,0xffffff);FillRect(p.dc,&windows_sys::Win32::Foundation::RECT{left,top:yy,right:left+size,bottom:yy+size},brush);
            SetDCBrushColor(p.dc,0);
            for row in 0..q.size{for col in 0..q.size{if q.dark(col,row){let xx=left+(col+4)*step;let y=yy+(row+4)*step;FillRect(p.dc,&windows_sys::Win32::Foundation::RECT{left:xx,top:y,right:xx+step,bottom:y+step},brush);}}}
        }else{p.text(mid-118,top+6,236,(176-compact).max(38),"QR-код недоступен. Обнови ниже.",SUB,t.ink,DT_CENTER);}
        p.text(x,top+189-compact,w,22,"Открой Telegram на телефоне",BOLD,t.ink,DT_CENTER);
        p.text(x,top+212-compact,w,26,"Настройки → Устройства → Подключить устройство",SUB,t.secondary,DT_CENTER);
    }else{
    p.pill(mid - 20, top, 40, 40, 13, t.field, t.wall);
    let icon=windows_sys::Win32::UI::WindowsAndMessaging::LoadIconW(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()),1usize as _);
    if icon.is_null()||windows_sys::Win32::UI::WindowsAndMessaging::DrawIconEx(p.dc,g.s(mid-16),g.s(top+4),icon,g.s(32),g.s(32),0,std::ptr::null_mut(),windows_sys::Win32::UI::WindowsAndMessaging::DI_NORMAL)==0{
        p.text(mid-20,top,40,40,"H",TITLE,t.ink,DT_CENTER);
    }
    let title = if has_profile { profile } else { "Hadal" };
    p.text(x, top + 50, w, 34, title, TITLE, t.ink, DT_CENTER);
    if has_profile {
        // Keep long sign-in messages visible without shifting the buttons.
        let mut buf = [0u16; 192];
        let mut n = 0;
        for ch in status.encode_utf16().take(buf.len()) {
            buf[n] = ch;
            n += 1;
        }
        SelectObject(p.dc, p.fonts.0[SUB]);
        SetTextColor(p.dc, rgb(t.secondary));
        DrawTextW(
            p.dc,
            buf.as_ptr(),
            n as i32,
            &mut g.rect(x, top + 91, w, 64),
            DT_WORDBREAK | DT_CENTER | DT_NOPREFIX | DT_END_ELLIPSIS | DT_EDITCONTROL,
        );
        if ready {
            p.text(
                x,
                top + 155,
                w,
                22,
                "Выбери диалог слева",
                BOLD,
                t.ink,
                DT_CENTER,
            );
            if bot {
                p.text(
                    x,
                    top + 177,
                    w,
                    22,
                    "Сначала отправь боту сообщение в Telegram",
                    SUB,
                    t.soft,
                    DT_CENTER,
                );
            }
        }
    } else {
        p.text(
            x,
            top + 87,
            w,
            24,
            "Клиент для Windows на базе Telegram API",
            SUB,
            t.secondary,
            DT_CENTER,
        );
    }
    }
    for (i, b) in buttons
        .iter()
        .take(if has_profile&&!qr_mode { 2 } else { 3 })
        .enumerate()
    {
        let (font, ink) = match i {
            0 => {
                p.pill(b.x, b.y, b.w, b.h, 12, t.accent, t.wall);
                (BOLD, t.wall)
            }
            1 => {
                p.pill(b.x, b.y, b.w, b.h, 12, t.field, t.wall);
                (BOLD, t.ink)
            }
            _ => (SUB, t.secondary),
        };
        p.text(b.x, b.y, b.w, b.h, b.label, font, ink, DT_CENTER);
    }
}

pub(crate) fn accessible_items(g:Geo,has_profile:bool,ready:bool,qr:bool,contact:bool)->Vec<(u8,&'static str,[i32;4])>{
    let (_,_,buttons)=layout(g,has_profile,ready,qr,contact);
    buttons.into_iter().take(if has_profile&&!qr{2}else{3})
        .map(|b|(b.id,b.label,[b.x,b.y,b.w,b.h])).collect()
}


#[test]
fn qr_controls_fit_minimum_client_height_and_match_hit_test(){
    for dpi in [96,120,144]{
        for height in [400,425,465,720]{
            let g=Geo::from_pixels(crate::gdi::scale(710,dpi),crate::gdi::scale(height,dpi),dpi);
            let controls=accessible_items(g,true,false,true,false);
            assert_eq!(controls.len(),3);
            for (id,_,[x,y,w,h]) in controls{
                assert!(y>=HEAD&&y+h<=g.h);
                assert_eq!(action(g,x+w/2,y+h/2,true,false,true),id);
            }
        }
        let g=Geo::from_pixels(crate::gdi::scale(710,dpi),crate::gdi::scale(465,dpi),dpi);
        assert_eq!(accessible_items(g,true,true,false,true)[0].1,"Новый чат");
        assert_eq!(accessible_items(g,true,true,false,false)[0].1,"Обновить чаты");
    }
}
