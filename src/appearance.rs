//! Wallpaper choices use stills from the chat renderer, independent of its clock.
use crate::{gdi::*, profiles::Settings, wall};
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::*};

const BG: u32 = 0x141414;
const CARD: u32 = 0x222222;
const INK: u32 = 0xf5f5f5;
const SOFT: u32 = 0xa2a2a2;
const GAP: i32 = 12;
const TILE: i32 = 180;
const IMAGE: i32 = 130;
const TOGGLE: i32 = TILE + 18;
const ROW: i32 = 54;
pub const CONTENT:i32=TOGGLE+8*(ROW+8)+35;
const CHOICES: [(u8, &str); 3] = [(1, "Волны"), (2, "Звёзды"), (0, "Без обоев")];

fn bounds(x: i32, w: i32, i: i32) -> (i32, i32) {
    let start = (w + GAP) * i / 3;
    let end = (w + GAP) * (i + 1) / 3 - GAP;
    (x + start, end - start)
}

pub fn hit(x: i32, y: i32, w: i32, mx: i32, my: i32) -> usize {
    if !(x..x + w).contains(&mx) {
        return 0;
    }
    for (i,id) in [303,430,431,432,433,434,435,436].into_iter().enumerate(){
        let top=y+TOGGLE+i as i32*(ROW+8);
        if (top..top+ROW).contains(&my){return id}
    }
    if (y..y + TILE).contains(&my) {
        for (i, (kind, _)) in CHOICES.iter().enumerate() {
            let (left, width) = bounds(x, w, i as i32);
            if (left..left + width).contains(&mx) {
                return 300 + usize::from(*kind);
            }
        }
    }
    0
}

// Two small DIBs in logical units. DPI and hover changes only affect their blits.
thread_local! {
    static STILLS: RefCell<[Vec<u32>; 2]> = const { RefCell::new([Vec::new(),Vec::new()]) };
}

fn still(width: usize, kind: u8) -> Vec<u32> {
    let height = IMAGE as usize;
    let mut px = vec![0; width * height];
    if kind == 2 {
        // Keep a full scene's density. Retain peak luminance when shrinking
        // single-pixel stars, which would otherwise disappear at this scale.
        let stride = width * 3;
        let mut sky = vec![0; stride * height * 3];
        wall::render(&mut sky, stride, height * 3, 7.5, kind);
        for (y, row) in sky.chunks_exact(stride).enumerate() {
            let dst = &mut px[y / 3 * width..];
            for (p, stars) in dst.iter_mut().zip(row.chunks_exact(3)) {
                *p = (*p).max(stars[0]).max(stars[1]).max(stars[2]);
            }
        }
    } else {
        wall::render(&mut px, width, height, 2.4, kind);
    }
    // Blend four antialiased corners into the card once. Wallpapers are grayscale.
    let radius = 10.min(width / 2);
    for y in 0..radius {
        for x in 0..radius {
            let dx = (radius - x) as f32 - 0.5;
            let dy = (radius - y) as f32 - 0.5;
            let a = (radius as f32 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let pixel = &mut px[row * width + col];
                    let level = (*pixel & 255) as f32 * a + (CARD & 255) as f32 * (1. - a);
                    *pixel = (level.round() as u32) * 0x010101;
                }
            }
        }
    }
    px
}

// Pen::pill also paints the spaces around its four corners. Limit the inner
// fill to the rounded outline so it cannot overwrite the canvas there.
unsafe fn card(p: &Pen, x: i32, y: i32, w: i32, d: i32, edge: u32) {
    p.pill(x, y, w, TILE, 16, edge, BG);
    let saved = SaveDC(p.dc);
    if saved == 0 {
        return;
    }
    let mut origin: POINT = std::mem::zeroed();
    GetViewportOrgEx(p.dc, &mut origin);
    let r = p.g.rect(x + d, y + d, w - 2 * d, TILE - 2 * d);
    let diameter = p.g.s(2 * (16 - d));
    let clip = CreateRoundRectRgn(
        origin.x + r.left,
        origin.y + r.top,
        origin.x + r.right + 1,
        origin.y + r.bottom + 1,
        diameter,
        diameter,
    );
    if !clip.is_null() {
        ExtSelectClipRgn(p.dc, clip, RGN_AND);
        DeleteObject(clip);
    }
    p.pill(x + d, y + d, w - 2 * d, TILE - 2 * d, 16 - d, CARD, edge);
    RestoreDC(p.dc, saved);
}

unsafe fn preview(p: &Pen, x: i32, y: i32, w: i32, kind: u8) {
    let rect = p.g.rect(x, y, w, IMAGE);
    if w <= 0 || RectVisible(p.dc, &rect) == 0 {
        return;
    }
    if kind == 0 {
        p.pill(x, y, w, IMAGE, 10, 0x131313, CARD);
        p.text(x, y, w, IMAGE, "\u{ece4}", ICON, 0x6d6d6d, DT_CENTER);
        return;
    }
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -IMAGE;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    STILLS.with_borrow_mut(|cache| {
        let px = &mut cache[(kind - 1) as usize];
        if px.len() != (w * IMAGE) as usize {
            *px = still(w as usize, kind);
        }
        let saved = SaveDC(p.dc);
        if saved != 0 && p.g.dpi != 96 {
            SetStretchBltMode(p.dc, HALFTONE);
            SetBrushOrgEx(p.dc, 0, 0, std::ptr::null_mut());
        }
        StretchDIBits(
            p.dc,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            0,
            w,
            IMAGE,
            px.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(p.dc, saved);
        }
    });
}

pub unsafe fn draw(p: &Pen, x: i32, y: i32, w: i32, s: Settings, hot: usize) {
    let p = &Pen {
        underlay: None,
        ..*p
    };
    for (i, (kind, name)) in CHOICES.into_iter().enumerate() {
        let (left, width) = bounds(x, w, i as i32);
        if RectVisible(p.dc, &p.g.rect(left, y, width, TILE)) == 0 {
            continue;
        }
        let selected = s.wallpaper == kind;
        let hover = hot == 300 + usize::from(kind);
        let border = if selected {
            INK
        } else if hover {
            0x686868
        } else {
            0x323232
        };
        let d = if selected { 2 } else { 1 };
        card(p, left, y, width, d, border);
        preview(p, left + 7, y + 7, width - 14, kind);
        // A static sample of incoming/outgoing chat bubbles, drawn only for visible cards.
        let sample=(width-32).min(126);
        if sample>=52{
            let bx=left+16;
            let by=y+57;
            p.pill(bx,by,sample-10,23,9,0x292929,0x141414);
            p.text(bx+5,by,sample-20,23,"Привет",SUB,INK,DT_LEFT);
            p.pill(left+width-16-sample+10,by+31,sample-10,23,9,0x404040,0x141414);
            p.text(left+width-16-sample+15,by+31,sample-20,23,"Привет!",SUB,INK,DT_LEFT);
        }

        if selected {
            let badge = left + width - 39;
            let base = if kind == 0 { 0x131313 } else { 0x121212 };
            p.pill(badge, y + 16, 23, 23, 12, INK, base);
            p.text(badge, y + 16, 23, 23, "\u{e73e}", TINY_ICON, BG, DT_CENTER);
        }
        p.text(
            left + 4,
            y + IMAGE + 7,
            width - 8,
            TILE - IMAGE - 8,
            name,
            if selected { BOLD } else { SUB },
            if selected || hover { INK } else { 0xcacaca },
            DT_CENTER,
        );
    }
    let top = y + TOGGLE;
    let fill = if hot == 303 { 0x292929 } else { CARD };
    p.pill(x, top, w, ROW, 14, fill, BG);
    p.text(
        x + 18,
        top,
        w - 98,
        ROW,
        "Анимация (с учётом Windows)",
        BODY,
        INK,
        DT_LEFT,
    );
    let left = x + w - 60;
    let track = if s.motion { INK } else { 0x505050 };
    p.pill(left, top + (ROW-24)/2, 42, 24, 12, track, fill);
    p.pill(
        left + if s.motion { 21 } else { 3 },
        top + (ROW-18)/2,
        18,
        18,
        9,
        if s.motion { BG } else { INK },
        track,
    );
    let theme=match s.theme{0=>"По Windows",1=>"Тёмная монохромная",_=>"Светлая монохромная"};
    let scale=format!("{}%",s.text_scale);let sidebar=if s.sidebar_width==0{"Авто".into()}else{format!("{} DIP · сброс",s.sidebar_width)};
    for (i,id,label,value) in [(1,430,"Тема",theme),(2,431,"Ширина канала",if s.wide_channel{"850 DIP"}else{"590 DIP"}),(3,432,"Размер текста",scale.as_str()),(4,433,"Ширина списка чатов",sidebar.as_str()),(5,434,"Ресурсный профиль",crate::visual_data::profile_label(s.resource_profile)),(6,435,"Режим сборки",if s.build_quiet{"Вкл. · без декодеров"}else{"Выкл. · скрыть в трей"}),(7,436,"Ось обычных чатов",if s.center_chats{"850 DIP по центру"}else{"Свободная ширина"})]{
        let y=top+i*(ROW+8);let fill=if hot==id{0x292929}else{CARD};p.pill(x,y,w,ROW,14,fill,BG);p.text(x+18,y,w/2-18,ROW,label,BODY,INK,DT_LEFT);p.text(x+w/2,y,w/2-18,ROW,value,SUB,SOFT,DT_RIGHT);
    }
    let note=if !crate::visual_system::wallpaper_allowed(){"Обои на паузе в светлой / контрастной теме."}
        else if !crate::visual_system::motion_enabled(s.effective_motion()){"Без анимации: отключено в клиенте или Windows."}
        else{"Анимация на паузе, пока окно неактивно."};
    p.text(x+3,top+8*(ROW+8),w-6,26,note,SUB,SOFT,DT_LEFT);
}

pub(crate) fn accessible_items(x:i32,y:i32,w:i32)->Vec<(usize,&'static str,[i32;4])>{
    let mut out=CHOICES.iter().enumerate().map(|(i,(kind,label))|{
        let (left,width)=bounds(x,w,i as i32);
        (300+usize::from(*kind),*label,[left,y,width,TILE])
    }).collect::<Vec<_>>();
    out.extend([(303,"Анимация (с учётом Windows)",[x,y+TOGGLE,w,ROW]),
        (430,"Тема",[x,y+TOGGLE+ROW+8,w,ROW]),
        (431,"Ширина канала",[x,y+TOGGLE+2*(ROW+8),w,ROW]),(432,"Размер текста",[x,y+TOGGLE+3*(ROW+8),w,ROW]),(433,"Ширина списка чатов",[x,y+TOGGLE+4*(ROW+8),w,ROW]),(434,"Ресурсный профиль",[x,y+TOGGLE+5*(ROW+8),w,ROW]),(435,"Режим сборки",[x,y+TOGGLE+6*(ROW+8),w,ROW]),(436,"Ось обычных чатов",[x,y+TOGGLE+7*(ROW+8),w,ROW])]);out
}
