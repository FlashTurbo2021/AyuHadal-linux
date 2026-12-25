//! Wallpaper choices use stills from the chat renderer, independent of its clock.
use crate::{gdi::*, profiles::Settings, wall};
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::*};

const BG: u32 = 0x1b1b1b;
const CARD: u32 = 0x252525;
const INK: u32 = 0xf5f5f5;
const SOFT: u32 = 0xb5b5b5;
const GAP: i32 = 12;
const TILE: i32 = 180;
const IMAGE: i32 = 130;
const TOGGLE: i32 = TILE + 18;
const ROW: i32 = 54;
pub const CONTENT:i32=TOGGLE+8*(ROW+8)+142;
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
    for (i,id) in [303,430,431,432,433,434,784,436].into_iter().enumerate(){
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
            0xa9a9a9
        } else if hover {
            0x686868
        } else {
            0x323232
        };
        let d = 1;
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
    let fill = if hot == 303 { 0x303030 } else { BG };
    if hot==303{p.pill(x,top,w,ROW,10,fill,BG);}
    p.fill(x+16,top+ROW,w-32,1,0x343434);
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
    let scale=format!("{}%",s.text_scale);let sidebar:String=if s.sidebar_width==0{"Авто".into()}else{"Вручную · сбросить".into()};
    for (i,id,label,value) in [(1,430,"Тема",theme),(2,431,"Ширина постов",if s.wide_channel{"Широкая"}else{"Обычная"}),(3,432,"Размер текста",scale.as_str()),(4,433,"Ширина списка чатов",sidebar.as_str()),(5,434,"Расход ресурсов",crate::visual_data::profile_label(s.resource_profile)),(6,784,"Профили спокойной работы","Настроить…"),(7,436,"Расположение чатов",if s.center_chats{"По центру"}else{"На всю ширину"})]{
        let y=top+i*(ROW+8);if hot==id{p.pill(x,y,w,ROW,10,0x303030,BG);}
        p.text(x+18,y,w/2-18,ROW,label,BODY,INK,DT_LEFT);
        p.text(x+w/2,y,(w/2-46).max(1),ROW,value,SUB,SOFT,DT_RIGHT);
        p.text(x+w-36,y,28,ROW,"\u{e76c}",TINY_ICON,SOFT,DT_CENTER);
        p.fill(x+16,y+ROW,w-32,1,0x343434);
    }
    let py=top+8*(ROW+8);let half=(w-12)/2;
    for (i,title) in ["Обычная переписка","Посты канала"].into_iter().enumerate(){let xx=x+i as i32*(half+12);
        p.pill(xx,py,half,96,12,CARD,BG);p.text(xx+5,py+4,half-10,23,title,SUB,INK,DT_CENTER);
        let field_w=half-22;let field_x=xx+11;p.pill(field_x,py+32,field_w,54,6,0x151515,CARD);
        if i==0{let inner=if s.center_chats{field_w*2/3}else{field_w};let bx=field_x+(field_w-inner)/2;let bubble=(inner/2).max(10);p.pill(bx+4,py+40,bubble-8,16,5,0x363636,0x151515);p.pill(bx+inner-bubble+4,py+63,bubble-8,16,5,0x454545,0x151515);}
        else{let inner=if s.wide_channel{field_w-12}else{field_w*3/5};p.pill(field_x+(field_w-inner)/2,py+40,inner,38,5,0x363636,0x151515);}
    }
    let note=if !crate::visual_system::wallpaper_allowed(){"Обои на паузе в светлой / контрастной теме."}
        else if !crate::visual_system::motion_enabled(s.effective_motion()){"Без анимации: отключено в клиенте или Windows."}
        else{"Анимация на паузе, пока окно неактивно."};
    p.text(x+3,py+103,w-6,26,note,SUB,SOFT,DT_LEFT);
}

pub(crate) fn accessible_items(x:i32,y:i32,w:i32)->Vec<(usize,&'static str,[i32;4])>{
    let mut out=CHOICES.iter().enumerate().map(|(i,(kind,label))|{
        let (left,width)=bounds(x,w,i as i32);
        (300+usize::from(*kind),*label,[left,y,width,TILE])
    }).collect::<Vec<_>>();
    out.extend([(303,"Анимация (с учётом Windows)",[x,y+TOGGLE,w,ROW]),
        (430,"Тема",[x,y+TOGGLE+ROW+8,w,ROW]),
        (431,"Ширина постов",[x,y+TOGGLE+2*(ROW+8),w,ROW]),(432,"Размер текста",[x,y+TOGGLE+3*(ROW+8),w,ROW]),(433,"Ширина списка чатов",[x,y+TOGGLE+4*(ROW+8),w,ROW]),(434,"Расход ресурсов",[x,y+TOGGLE+5*(ROW+8),w,ROW]),(784,"Профили спокойной работы",[x,y+TOGGLE+6*(ROW+8),w,ROW]),(436,"Расположение чатов",[x,y+TOGGLE+7*(ROW+8),w,ROW])]);out
}
