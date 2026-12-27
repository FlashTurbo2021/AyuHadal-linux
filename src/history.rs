//! One layout in device-independent pixels for painting and pointer input.
use crate::{
    dialogs::Message, gdi::*, interaction::Hit, media::Attachment, model::*, view::Theme, App,
};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use windows_sys::Win32::Graphics::Gdi::*;
use crate::history_geometry::{self as geom,Lane,PAD,TOP,DATE_SPACE,UNREAD_SPACE,BOTTOM_SPACE};

type BoxDip = [i32; 4];
fn name_height() -> i32 {
    if crate::visual_system::text_scale() > 110 { 25 } else { 21 }
}
const FOOTER_GAP:i32=6;
const FOOTER_H:i32=20;
const CHIPS_H:i32=28;

mod local;
mod post;
mod reactions;
mod states;
mod transcript;
#[cfg(test)]
mod native;
#[cfg(test)]
mod post_fixture;
pub(crate) use states::retry_name;
pub(crate) use post::comment_label;
pub(crate) use reactions::reaction_key;
use reactions::{Flow, reaction_room};
#[cfg(test)]
use reactions::reaction_chip;

#[cfg(test)]fn visible(rect:BoxDip,bottom:i32)->Option<BoxDip>{visible_from(rect,bottom,HEAD)}
fn visible_from([x, y, w, h]: BoxDip, bottom: i32,viewport_top:i32) -> Option<BoxDip> {
    let top = y.max(viewport_top);
    let end = (y + h).min(bottom);
    (end > top && w > 0).then_some([x, top, w, end - top])
}

fn playback_time(seconds: i32) -> String {
    let seconds = seconds.max(0);
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

unsafe fn video_controls(p: &Pen, [x, y, w, h]: BoxDip, seconds: i32) {
    let d = 48.min(w).min(h);
    if d < 24 {
        return;
    }
    let left = x + (w - d) / 2;
    let top = y + (h - d) / 2;
    let r = p.g.rect(left, top, d, d);
    let show_play = RectVisible(p.dc, &r) != 0;
    let duration = if seconds > 0
        && w >= 96
        && h >= 108
        && RectVisible(p.dc, &p.g.rect(x + 8, y + 8, w - 16, 20)) != 0
    {
        let label = playback_time(seconds);
        let width = 12 + label.len() as i32 * scaled(8);
        (width <= w - 16).then_some((label, width))
    } else {
        None
    };
    if !show_play && duration.is_none() {
        return;
    }
    if crate::visual_system::high_contrast() {
        let t = crate::view::theme();
        if show_play {
            p.pill(left, top, d, d, d / 2, t.accent, t.base);
            p.text(
                left + 1,
                top,
                d,
                d,
                "\u{e768}",
                ICON,
                t.on_accent,
                DT_CENTER,
            );
        }
        if let Some((label, width)) = duration {
            p.pill(x + 8, y + 8, width, 20, 10, t.accent, t.base);
            p.text(
                x + 8,
                y + 8,
                width,
                20,
                &label,
                SMALL,
                t.on_accent,
                DT_CENTER,
            );
        }
        return;
    }
    // Blend a soft dark disc over the thumbnail, preserving its corners.
    let n = p.g.s(d).clamp(1, 192);
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = 40;
    info.bmiHeader.biWidth = n;
    info.bmiHeader.biHeight = -n;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(
        p.dc,
        &info,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if !bmp.is_null() {
        let dc = CreateCompatibleDC(p.dc);
        if !dc.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            let mid = (n - 1) as f32 * 0.5;
            let inner = mid * mid;
            let outer = (mid + 1.0) * (mid + 1.0);
            for row in 0..n {
                let dy2 = (row as f32 - mid).powi(2);
                for col in 0..n {
                    let distance = (col as f32 - mid).powi(2) + dy2;
                    let alpha = if distance <= inner {
                        172
                    } else if distance >= outer {
                        0
                    } else {
                        (172.0 * (mid + 1.0 - distance.sqrt())) as u32
                    };
                    bits.cast::<u32>()
                        .add((row * n + col) as usize)
                        .write(alpha << 24);
                }
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if show_play {
                GdiAlphaBlend(
                    p.dc,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    dc,
                    0,
                    0,
                    n,
                    n,
                    blend,
                );
            }
            if let Some((label, width)) = duration {
                // Reuse the play disc for two semicircles and the middle
                // strip. No second bitmap or readback from the photo.
                let area = p.g.rect(x + 8, y + 8, width, 20);
                let height = area.bottom - area.top;
                let half = height / 2;
                for (dx, dw, sx, sw) in [
                    (area.left, half, 0, n / 2),
                    (
                        area.left + half,
                        area.right - area.left - 2 * half,
                        n / 2,
                        1,
                    ),
                    (area.right - half, half, n - n / 2, n / 2),
                ] {
                    GdiAlphaBlend(p.dc, dx, area.top, dw, height, dc, sx, 0, sw, n, blend);
                }
                p.text(
                    x + 8,
                    y + 8,
                    width,
                    20,
                    &label,
                    SMALL,
                    crate::visual_system::fixed_rgb(0xffffff),
                    DT_CENTER,
                );
            }
            SelectObject(dc, old);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        DeleteObject(bmp);
    }
    if show_play {
        p.text(
            left + 1,
            top,
            d,
            d,
            "\u{e768}",
            ICON,
            crate::visual_system::fixed_rgb(0xffffff),
            DT_CENTER,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaShape { Inset, Post, Tile }

unsafe fn attachment(p: &Pen, a: &App,msg:&Message,item: &Attachment, rect: BoxDip, bg: u32,shape:MediaShape) {
    let [x, y, w, h] = rect;
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    let t=crate::view::theme();
    let tile = shape == MediaShape::Tile;
    let radius = match shape {
        MediaShape::Post => 0,
        MediaShape::Tile => 4,
        MediaShape::Inset => 12,
    }.min(w / 2).min(h / 2);
    if item.can_have_speech()&&(a.locked.get()||a.model.borrow().stream){
        p.text(x,y,w,h,if item.kind=="voice"{"Голосовое сообщение"}else{"Видеосообщение"},SUB,t.secondary,DT_CENTER);
        return;
    }
    if !a.media_visible(msg){
        p.pill(x,y,w,h,radius,t.base,bg);
        p.text(x+4,y+h/2-22,w-8,20,"\u{e72e}",ICON,t.accent,DT_CENTER);
        p.text(x+4,y+h/2,w-8,22,"Показать скрытое медиа",SUB,t.ink,DT_CENTER);
        return;
    }
    a.auto_primary(msg,item);
    if item.is_audio(){a.draw_audio(p,msg,item,rect,bg);return;}
    if item.kind=="video_note"{
        a.with_note(msg,item,|state|crate::note_view::paint_video(p,a,item,rect,bg,state));
        return;
    }
    if item.is_sticker() {
        if item.sticker_tgs && a.tgs_preview(p,&item.file,rect,None,true){return;}
        if item.sticker_webm && a.webm_preview(p,&item.file,rect,None,true){return;}
        let f=if item.sticker_webp {Some(&item.file)}else{item.thumb.as_ref()};
        if !a.preferences.get().effective_thumbnails() || !f.is_some_and(|f| a.sticker_image_preview(p,f,rect,0)) {
            if !(item.sticker_webp && a.decode_failed(&item.file) && item.thumb.as_ref().is_some_and(|f|a.sticker_image_preview(p,f,rect,0))) {
                a.draw_sticker_fallback(p,rect,if a.sticker_problem(&item.file){"Повторить"}else if !a.preferences.get().effective_thumbnails(){"Загрузить"}else{"Загрузка…"},bg);
            }
        }
        return;
    }
    if item.is_video() {
        if !a.preferences.get().effective_thumbnails()
            || !item
                .thumb
                .as_ref()
                .is_some_and(|t| t.id != item.file.id && if tile{a.media_tile_preview(p,t,rect,radius)}else{a.preview(p,t,rect,radius)})
        {
            p.pill(x, y, w, h, radius, t.base, bg);
            if h >= 110 && w > 96 {
                let title = "Видео";
                p.text(
                    x + 5,
                    y + h / 2 + 28,
                    w - 10,
                    20,
                    title,
                    SUB,
                    t.secondary,
                    DT_CENTER,
                );
            }
        }
        video_controls(p,rect,if item.kind=="video"{item.duration}else{0});
        return;
    }
    if item.kind == "photo" {
        let preview = item.thumb.as_ref().unwrap_or(&item.file);
        let drawn=if !a.preferences.get().effective_thumbnails(){false}
        else if preview.id==item.file.id{a.photo_file_preview(p,preview,rect,radius,!msg.protected&&!msg.restricted&&msg.archive_safe,tile)}
        // Prefer a locally available full frame over a 320 px preview on a
        // broad channel card. This path may never start a full-file download.
        else if shape==MediaShape::Post && w>350 && a.transfer_state(&item.file).0
            && a.photo_file_preview(p,&item.file,rect,radius,false,false) { true }
        else if tile{a.media_tile_preview(p,preview,rect,radius)}else{a.preview(p,preview,rect,radius)};
        if !drawn {
            p.pill(x, y, w, h, radius, t.base, bg);
            if h >= 62 && w >= 80 {
                p.text(
                    x,
                    y + h / 2 - 26,
                    w,
                    24,
                    "\u{eb9f}",
                    ICON,
                    t.accent,
                    DT_CENTER,
                );
                p.text(
                    x + 5,
                    y + h / 2 + 3,
                    w - 10,
                    20,
                    &a.file_status(&item.file),
                    SUB,
                    t.secondary,
                    DT_CENTER,
                );
            }
        }
        return;
    }
    if item.kind=="document"{
        let icon=44.min(h-8).max(24);let left=x+icon+12;let room=(w-icon-16).max(1);
        p.pill(x,y+2,icon,icon,16,t.base,bg);p.text(x,y+2,icon,icon,"\u{e8a5}",ICON,t.accent,DT_CENTER);
        let (detail,action,enabled)=a.document_status(msg,item);
        p.text(left,y,room,21,&item.name,NAME,t.ink,DT_LEFT);
        p.text(left,y+21,room,17,&detail,SMALL,t.secondary,DT_LEFT);
        p.pill(left,y+40,room,28,14,t.base,bg);p.text(left+10,y+40,(room-20).max(1),28,&action,SUB,if enabled{t.accent}else{t.secondary},DT_LEFT);
        return;
    }
    let inset = [x, y, h, h];
    if !a.preferences.get().effective_thumbnails()
        || !item
            .thumb
            .as_ref()
            .is_some_and(|thumb| a.preview(p, thumb, inset, 12))
    {
        let glyph = match item.kind.as_str() {
            "animation" => "\u{e768}",
            "voice" => "\u{e720}",
            "audio" => "\u{e8d6}",
            "sticker" => "\u{e899}",
            _ => "\u{e8a5}",
        };
        p.pill(x, y, h, h, 12, t.base, bg);
        p.text(x, y, h, h, glyph, ICON, t.accent, DT_CENTER);
    }
    let left = x + h + 12;
    let room = w - h - 12;
    p.text(left, y + 3, room, 23, &item.name, NAME, t.ink, 0);
    p.text(
        left,
        y + 27,
        room,
        22,
        &a.file_status(&item.file),
        SUB,
        t.secondary,
        0,
    );
}

unsafe fn quote(p:&Pen,m:&Model,a:&App,msg:&Message,[x,y,w,h]:BoxDip,bg:u32)->Option<(i64,i64)>{
    let t=crate::view::theme();
    let reply=msg.reply.as_ref()?;
    let (source,pending)=crate::quote_ui::source(a,m,msg);
    let src = source.as_deref();
    if RectVisible(p.dc, &p.g.rect(x,y,w,h)) == 0 {
        return src.map(|s|(s.chat_id,s.id));
    }
    let color = src.map_or(t.secondary, |s| m.author_color(s));
    let fill = post::tint(bg, color, 26);
    p.pill(x, y, w, h, 8, fill, bg);
    p.pill(x + 2, y + 4, 3, h - 8, 1, color, fill);
    let mut left = x + 12;
    let author = src.map(|s| m.author(s));
    let snippet = src.map(|s| crate::quote_ui::snippet(reply,s));
    let text = snippet.as_deref().filter(|v| !v.is_empty()).unwrap_or_else(|| {
        if m.stream || src.is_some() { "Сообщение" }
        else if pending { "Проверяю цитату…" }
        else { "Цитата недоступна" }
    });
    if let Some((media,thumb)) = src.filter(|_| w >= 146 && a.preferences.get().effective_thumbnails()
        && text != crate::preview_privacy::HIDDEN).and_then(|s| s.attachment.as_deref())
        .filter(|f| !f.spoiler).and_then(|f| Some((f, f.thumb.as_ref()?)))
    {
        let size = h - 10;
        let r = [left, y + 5, size, size];
        let drawn = if thumb.id == media.file.id {
            media.kind == "photo" && a.photo_file_preview(p, thumb, r, 5, false, true)
        } else {
            a.media_tile_preview(p, thumb, r, 5)
        };
        if drawn { left += size + 8 }
    }
    let right = x + w - 8;
    let mark = src.is_some() && !reply.quote.is_empty() && right - left > 110;
    if mark { p.text(right - 18, y + 1, 18, h / 2, "”", NAME, color, DT_CENTER); }
    p.text(left, y + 1, right - left - i32::from(mark) * 20, h/2 - 1,
        author.as_deref().unwrap_or("Ответ"), BOLD, color, DT_LEFT);
    p.text(left, y + h/2 - 1, right - left, h/2, text, SUB, t.ink, DT_LEFT);
    src.map(|s|(s.chat_id,s.id))
}

type Day = (u16, u16, u16);
fn previous_day((year, month, day): Day) -> Day {
    if day > 1 { return (year, month, day - 1) }
    if month == 1 { return (year.saturating_sub(1), 12, 31) }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month - 1 {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (year, month - 1, days)
}
fn date_label((year, month, day): Day, today: Day) -> String {
    // Work in the same local calendar as live::day, including DST changes.
    if (year, month, day) == today { return "Сегодня".into() }
    if (year, month, day) == previous_day(today) { return "Вчера".into() }
    const MONTHS: [&str; 12] = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let month = MONTHS[(month as usize).clamp(1, 12) - 1];
    if year == today.0 {
        format!("{day} {month}")
    } else {
        format!("{day} {month} {year}")
    }
}
unsafe fn date_chip(p: &Pen, t: &Theme, y: i32, date: Day, today: Day)->BoxDip {
    let name = date_label(date, today);
    states::chip(p,t,&name,y+13,BOLD)
}
unsafe fn avatar(p: &Pen, a: &App, m: &Model, msg: &Message, name: &str, x: i32, y: i32) {
    let t=crate::view::theme();
    if m.stream {
        p.pill(x, y, 34, 34, 17, t.field, t.wall);
        p.text(x, y, 34, 34, "\u{e77b}", ICON, t.soft, DT_CENTER);
        return;
    }
    if a.preferences.get().effective_avatars()
        && m.author_photo(msg)
            .is_some_and(|f| a.avatar_preview(p, f, [x, y, 34, 34]))
    {
        if let Some(frame) = p.underlay {
            frame.remember(p.g.rect(x, y, 34, 34), p.g.s(17), t.field);
        }
        return;
    }
    let c = m.author_color(msg);
    let bg = post::tint(t.wall, c, 48);
    p.pill(x, y, 34, 34, 17, bg, t.wall);
    p.text(
        x,
        y,
        34,
        34,
        &crate::live::initials(name),
        if crate::visual_system::text_scale()>110{SMALL}else{BOLD},
        t.ink,
        DT_CENTER,
    );
}
fn views(count: i64) -> String {
    let (unit, suffix) = match count {
        1_000_000_000.. => (1_000_000_000, 'B'),
        1_000_000.. => (1_000_000, 'M'),
        1000.. => (1_000, 'K'),
        _ => return count.to_string(),
    };
    let whole = (count / unit).min(999);
    let digit = (count % unit) / (unit / 10);
    if digit == 0 || whole >= 100 { format!("{whole}{suffix}") }
    else { format!("{whole},{digit}{suffix}") }
}

pub fn delivery_status(m:&Model,c:&crate::model::Chat,msg:&Message)->Option<(&'static str,Option<bool>)>{
    if !msg.out||msg.local_deleted||m.demo||m.bot{return None}
    if msg.failed{return Some(("Не отправлено · восстановить вручную",None))}
    if msg.pending{return Some(("Ожидает подтверждения Telegram",None))}
    if msg.id<=0{return Some(("Статус неизвестен",None))}
    if msg.channel_post||c.real.as_ref().is_none_or(|d|!matches!(d.kind.as_str(),"private"|"group")){return Some(("Отправлено",None))}
    let topic=msg.topic["forum_topic_id"].as_i64().or_else(||msg.topic["forum_topic_id"].as_str()?.parse().ok()).unwrap_or(0);
    let outbox=if topic>0 {c.forum.topics.iter().find(|t|i64::from(t.id)==topic).map_or(0,|t|t.outbox)}else if c.forum.scope.is_none(){c.outbox}else{0};
    if outbox>=msg.id{Some(("Прочитано",Some(true)))}else{Some(("Отправлено · прочтение не подтверждено",Some(false)))}
}
fn scaled(n:i32)->i32 { (n*i32::from(crate::visual_system::text_scale().max(100))+99)/100 }
fn footer_slots(msg:&Message,receipt:Option<bool>)->[i32;5]{
    // Include a rounding pixel for fractional DPI. Reserve the time slot
    // independently of the actual digits, so minute updates cannot reflow.
    let time=if msg.failed||msg.pending{scaled(70)}else{scaled(38)+1};
    [if receipt.is_some(){24}else{0},time,
     if msg.edited{scaled(68)}else{0},if msg.pinned{21}else{0},if msg.views>0{20+scaled(56)}else{0}]
}
fn footer_width(msg:&Message,receipt:Option<bool>)->i32{footer_slots(msg,receipt).iter().sum()}
fn footer_lines(msg:&Message,receipt:Option<bool>,w:i32)->i32{
    let room=(w-2*PAD).max(1);
    let mut used=0;let mut lines=1;
    for width in footer_slots(msg,receipt).into_iter().filter(|n|*n>0){
        let width=width.min(room);
        if used>0&&used+width>room{lines+=1;used=0}
        used+=width;
    }
    lines
}
fn footer_extra(msg:&Message,receipt:Option<bool>,w:i32)->i32{20*(footer_lines(msg,receipt,w)-1)}
fn archive_footer_bounds(msg:&Message,receipt:Option<bool>,[x,y,w,h]:BoxDip,flow:Flow)->BoxDip{
    // A compact deleted caption can share the last text line with its time.
    // Never let its archive target cover a live tile in a mixed album.
    let extra=footer_extra(msg,receipt,w);
    let meta=footer_width(msg,receipt);
    let height=flow.extra()+if msg.reactions.is_empty(){24+extra}
        else if flow.shared{34}else{56+extra};
    let width=if msg.reactions.is_empty()&&extra==0{(meta+PAD).min(w)}else{w};
    [x+w-width,y+h-height,width,height]
}
unsafe fn footer(
    p: &Pen,
    msg: &Message,
    time: &str,
    [x, y, w, h]: BoxDip,
    bg: u32,
    receipt: Option<bool>,
    app: &App,
    bottom:i32,viewport_top:i32,
    row:&Row,
) {
    let t=crate::view::theme();
    let ink=t.soft;
    let [tick_w,time_w,edit_w,pin_w,views_w]=footer_slots(msg,receipt);
    let flow=row.flow;
    let shared=flow.shared;
    let view_text=(msg.views>0).then(||views(msg.views));
    let footer_y=y+h-if row.speech_inline{TOP+(row.speech_h+FOOTER_H)/2}
        else if row.article_inline{crate::articles::Preview::READ_HEIGHT}else if shared{30}else{24};
    let right=x+w-PAD;let left_bound=x+PAD;
    let room=(right-left_bound).max(1);let mut edge=right;let mut line=0;
    let mut slot=|reserve:i32|{
        let width=reserve.min(room);
        if edge<right&&edge-width<left_bound{line+=1;edge=right;}
        let r=[edge-width,footer_y-line*FOOTER_H,width,FOOTER_H];edge-=width;r
    };
    if let Some(read)=receipt{
        let [sx,sy,sw,_]=slot(tick_w);
        for dx in if read{&[0,6][..]}else{&[0][..]}{
            p.text(sx+(sw-17-*dx).max(0),sy,17.min(sw),20,"\u{e73e}",TINY_ICON,if read{t.accent}else{ink},DT_CENTER);
        }
    }
    let [sx,sy,sw,_]=slot(time_w);
    p.text(sx,sy,sw,20,time,SMALL,if msg.failed{t.danger}else{ink},DT_RIGHT);
    if msg.edited{
        let [sx,sy,sw,_]=slot(edit_w);
        p.text(sx,sy,(sw-3).max(1),20,"изменено",SMALL,ink,DT_RIGHT);
    }
    if msg.pinned{
        let [sx,sy,sw,_]=slot(pin_w);
        p.text(sx,sy,sw,20,"\u{e718}",TINY_ICON,ink,DT_CENTER);
    }
    if let Some(label)=view_text{
        let [sx,sy,sw,_]=slot(views_w);
        let width=(label.len()as i32*scaled(8)).clamp(12,(sw-19).max(12));
        let lx=sx+sw-width-3;
        p.text((lx-22).max(sx),sy,19.min(sw),20,"\u{e7b3}",TINY_ICON,ink,DT_CENTER);
        p.text(lx.max(sx),sy,width,20,&label,SMALL,ink,DT_RIGHT);
    }
    if msg.reactions.is_empty(){return}
    // slot() has already determined how many metadata lines are in use.
    let reaction_y=if shared{footer_y-4}else{footer_y-CHIPS_H-4-line*FOOTER_H};
    flow.paint(p,app,msg,[x,reaction_y,w,CHIPS_H],bg,viewport_top,bottom);
}

// Archive pagination bounds the local ghost index only. The server's
// currently loaded history is independent and must remain visible even
// when a single ghost, or a truncated archive page, has a narrower range.
fn merged_history_rows<'a>(chat:&'a Chat,ghosts:&'a crate::dev_archive::GhostSlice)->Vec<&'a Line>{
    let mut merged=chat.recent.iter().chain(ghosts.lines.iter()).collect::<Vec<_>>();
    merged.sort_by_key(|line|std::cmp::Reverse((line.data.date,line.data.id)));
    merged
}

// One cache per open conversation, bounded by the current page window.
#[derive(Default)]
pub struct Cache {
    rows: HashMap<i64, Row>,
    // Visible controls only. Unlike a hit, the playback surface keeps its
    // true origin when the header covers part of a note during scrolling.
    notes: Vec<(i64,BoxDip)>,
    speech_focus: Option<i64>,
    // Resizing the composer or window vertically need not invalidate an
    // ordinary conversation. Only inline articles depend on this limit.
    post_max_h: Option<i32>,
    sums: Vec<Position>,plan:Option<PlanKey>,visuals:Vec<VisualIndex>,ghosts:crate::dev_archive::GhostSlice,
    anchors:std::rc::Rc<Vec<crate::nav_data::AnchorRow>>,total:i32,last_day:Option<Day>,first_unread:Option<i64>,
    previous:Option<bool>,pending_anchor:Option<(i64,i32)>,dirty:bool,
    #[cfg(test)] plan_builds:u64,
}
#[derive(PartialEq,Eq)]struct PlanKey{compact_density:bool,text_scale:u16,archive_revision:crate::dev_archive::Projection,archive_blocked:bool,version:u64,profile:String,account:i64,chat_id:Option<i64>,chat:usize,topic:i32,scope:Option<(i64,i64,bool)>,width:i32,dpi:i32,side:i32,channel:i32,stream:bool,filter:bool,private:bool,locked:bool,first:i64,last:i64,len:usize,divider:Option<i64>,older:bool,newer:bool}
#[derive(Clone,Copy)]enum LineIndex{Live(usize),Ghost(usize),Ad}
struct VisualIndex{main:LineIndex,time:LineIndex,members:Vec<LineIndex>}
impl LineIndex{fn line<'a>(self,chat:&'a Chat,ghosts:&'a crate::dev_archive::GhostSlice)->Option<&'a Line>{match self{Self::Live(i)=>chat.recent.get(i),Self::Ghost(i)=>ghosts.lines.get(i),Self::Ad=>None}}}
impl VisualIndex{fn resolve<'a>(&self,chat:&'a Chat,ghosts:&'a crate::dev_archive::GhostSlice,ad:&'a Message)->Visual<'a>{let line=self.main.line(chat,ghosts);Visual{msg:line.map_or(ad,|l|&l.data),time:self.time.line(chat,ghosts).map_or("",|l|l.time.as_str()),body:line.map_or_else(||chat.sponsored.as_ref().map_or("",|(_,s)|s.as_str()),|l|l.body.as_str()),members:self.members.iter().filter_map(|r|r.line(chat,ghosts).map(|l|&l.data)).collect()}}}
impl Cache{
 pub fn invalidate(&mut self){self.dirty=true;self.ghosts=Default::default();self.visuals.clear();}
 // Input still targets the last painted frame until WM_PAINT rebuilds all hits.
 pub(crate) fn clear_note_hits(&mut self){self.notes.clear();}
 pub(crate) fn note_rect(&self,id:i64)->Option<BoxDip>{
    self.notes.iter().find(|(note,_)|*note==id).map(|(_,r)|*r)
 }
 pub fn ghost_page_info(&self)->(Option<((i64,i64),(i64,i64))>,bool,bool){(self.ghosts.range,self.ghosts.older,self.ghosts.newer)}
 pub fn pending(&self)->bool{self.dirty||self.plan.is_some()&&self.sums.len()<self.visuals.len()}
 pub fn cancel_pending_anchor(&mut self){self.pending_anchor=None;self.speech_focus=None;}
 #[cfg(test)]pub fn test_plan_builds(&self)->u64{self.plan_builds}
 #[cfg(test)]pub fn test_progress(&self)->(usize,usize){(self.sums.len(),self.visuals.len())}
 #[cfg(test)]pub fn test_anchor_top(&self,id:i64)->Option<i32>{self.anchors.iter().find(|r|r.id==id).map(|r|r.top)}
}

struct Position {
    // Distances from the bottom before the gap, at the bubble top and after the divider.
    start: i32,
    top: i32,
    end: i32,
    date: Option<Day>,
    show_avatar: bool,avatar_gutter:bool,
    share: bool,
    post: bool,
}
struct PostBody {
    // A weak reference prevents address reuse without retaining a deleted
    // document. Identical previews can have completely different bodies.
    source: std::sync::Weak<[u8]>,
    layout: Option<crate::post_body::Layout>,
}
#[derive(Default)]
struct Row {
    key: Option<(i32, i32, u64)>,
    day: Option<Day>,
    seen: bool,
    w: i32,
    h: i32,
    tw: i32,
    th: i32,
    mw: i32,
    mh: i32,
    edge_media: bool,
    caption_above: bool,
    comment_h: i32,
    speech_h: i32,
    speech_inline: bool,
    speech_button: Option<Box<crate::note_view::SpeechButton>>,
    transcript: Option<Box<transcript::Text>>,
    round_video: bool,
    flow: Flow,
    header: i32,
    reply: i32,
    gap: i32,
    special_h:i32,
    article_h:i32,
    article_title_h:u8,
    article_inline:bool,
    post_body:Option<Box<PostBody>>,
    large_visual:bool,
    service_chip:bool,
    mosaic:Option<Box<geom::Mosaic>>,
    author: Option<String>,
    name_width: i32,
    forward_label:Option<String>,
    layout: Option<crate::rich_layout::Layout>,
}
fn forward_label(m:&Model,msg:&Message)->Option<String>{
    use crate::text_data::ForwardOrigin::*;
    if msg.restricted||matches!(msg.forwarded,None){return Option::None}
    if m.stream{return Some("Переслано".into())}
    let chat_name=|id:i64|m.ids.get(&id).map(|&i|m.chats[i].name.clone());
    let name=match &msg.forwarded{
        None=>return Option::None,
        User(id)=>m.users.get(id).cloned().unwrap_or_else(||"Пользователь Telegram".into()),
        Hidden(name)=>if name.is_empty(){"Скрытый автор".into()}else{format!("{name} · скрытый автор")},
        Chat(id,sig)|Channel(id,_,sig)=>chat_name(*id).unwrap_or_else(||if sig.is_empty(){"Канал / чат Telegram".into()}else{format!("Канал / чат · подпись {sig}")}),
        Unknown=>"Автор недоступен".into(),
    };
    Some(format!("Переслано от {name}"))
}
fn forward_accessible(m:&Model,o:&crate::text_data::ForwardOrigin)->bool{
    use crate::text_data::ForwardOrigin::*;
    match o{User(id)=>m.users.contains_key(id),Chat(id,_)|Channel(id,_,_)=>m.ids.contains_key(id),_=>false}
}
fn same_author_series(msg:&Message,o:&Message)->bool{
    !msg.channel_post && !o.channel_post && msg.date.abs_diff(o.date)<=15*60 &&
    msg.sender==o.sender && msg.sender_is_chat==o.sender_is_chat && msg.sender_is_user==o.sender_is_user &&
    msg.channel==o.channel && msg.signature==o.signature &&
    msg.out==o.out && msg.chat_id==o.chat_id && msg.topic==o.topic &&
    msg.forwarded==o.forwarded && msg.sender_tag==o.sender_tag && !msg.restricted && !o.restricted &&
    !msg.local_deleted && !o.local_deleted && msg.id!=0 && o.id!=0 &&
    msg.special.as_ref().is_none_or(|s|!s.service) && o.special.as_ref().is_none_or(|s|!s.service) &&
    !msg.pending && !o.pending && !msg.failed && !o.failed && crate::live::day(msg.date)==crate::live::day(o.date)
}
struct Visual<'a>{msg:&'a Message,time:&'a str,body:&'a str,members:Vec<&'a Message>}
fn album_compatible(a:&Message,b:&Message)->bool{
    a.album_id!=0&&a.album_id==b.album_id&&a.chat_id==b.chat_id&&a.sender==b.sender&&a.out==b.out&&
        a.topic==b.topic&& !a.restricted&&!b.restricted &&
        (!(a.local_deleted||b.local_deleted)||!a.protected&&!b.protected) &&
        crate::live::day(a.date)==crate::live::day(b.date)&&
        [a,b].iter().all(|m|m.attachment.as_ref().is_some_and(|v|matches!(v.kind.as_str(),"photo"|"video")))
}
fn visual_rows<'a>(rows:impl IntoIterator<Item=(&'a Message,&'a str,&'a str)>)->Vec<Visual<'a>>{
    let mut list=Vec::<Visual>::new();
    for (msg,time,body) in rows{
        if let Some(last)=list.last_mut(){
            let caption=msg.attachment.as_ref().is_some_and(|m|!m.caption.is_empty());
            let previous_caption=last.msg.attachment.as_ref().is_some_and(|m|!m.caption.is_empty());
            if last.members.len()<10&&album_compatible(last.msg,msg)&&!(caption&&previous_caption)&&
                (msg.reply==last.msg.reply||match(&msg.reply,&last.msg.reply){(Some(a),Some(b))=>(a.chat,a.id,&a.quote)==(b.chat,b.id,&b.quote),_=>false})&&
                !msg.failed&&!last.msg.failed{
                if last.members.is_empty(){last.members.push(last.msg);}
                last.members.push(msg);
                if caption{last.msg=msg;last.body=body;}
                continue
            }
        }
        list.push(Visual{msg,time,body,members:Vec::new()});
    }
    for row in &mut list{row.members.reverse();}
    list
}
impl Row{
    fn tiles_at(&self,media:BoxDip)->impl Iterator<Item=BoxDip>+'_ {
        self.mosaic.iter().flat_map(move |m|m.at(media[0],media[1]))
    }
    fn media_at(&self, x: i32, y: i32) -> BoxDip {
        let left = if self.edge_media || self.round_video { (self.w - self.mw) / 2 } else { PAD };
        let top = TOP + self.header + self.reply + if self.caption_above { self.th + self.gap } else { 0 };
        [x + left, y + top, self.mw, self.mh]
    }
}
/// Local-only raster matching the live attachment card; no transfer, player,
/// button action, file path or reveal is constructed from a deleted message.
unsafe fn archive_attachment(p:&Pen,a:&App,msg:&Message,item:&Attachment,rect:BoxDip,bg:u32,tile:bool){
    let [x,y,w,h]=rect;let t=crate::view::theme();
    if RectVisible(p.dc,&p.g.rect(x,y,w,h))==0{return}
    if item.spoiler{p.pill(x,y,w,h,12,t.base,bg);p.text(x+4,y+h/2-22,w-8,20,"\u{e72e}",ICON,t.secondary,DT_CENTER);p.text(x+4,y+h/2,w-8,22,"Скрытое медиа",SUB,t.ink,DT_CENTER);return}
    let key=format!("dev-archive:{}:{}",msg.chat_id,msg.id);
    let memory=|b:BoxDip,rad:i32|->bool{if !a.preferences.get().effective_thumbnails(){return false}let mut files=a.files.borrow_mut();let area=p.g.rect(b[0],b[1],b[2],b[3]);let shape=if tile{crate::pictures::Shape::Tile(p.g.s(rad))}else{crate::pictures::Shape::Image(p.g.s(rad))};(!msg.local_preview.is_empty()&&files.pictures.paint_memory_arc(a.hwnd,p.dc,&key,&msg.local_preview,area,shape))||(!msg.local_fallback.is_empty()&&files.pictures.paint_memory_arc(a.hwnd,p.dc,&format!("{key}:thumb"),&msg.local_fallback,area,shape))};
    if item.is_sticker(){if !memory(rect,0){a.draw_sticker_fallback(p,rect,"Не сохранён",bg);}return}
    if item.kind=="video_note"{
        // The archive can have a local preview only. Never instantiate
        // inline playback or a seek target for a deleted message.
        if !memory(rect,(w.min(h)+1)/2){crate::note_view::archive_video(p,rect);}
        return;
    }
    if item.is_audio(){
        p.pill(x+4,y+4,44,44,22,t.field,bg);p.text(x+4,y+4,44,44,"\u{e8d6}",ICON,t.secondary,DT_CENTER);
        let left=x+54;let room=(w-62).max(1);p.text(left,y+1,room,18,&item.name,SUB,t.ink,DT_LEFT);
        let seek_w=(room-48).max(1);p.pill(left,y+25,seek_w,5,2,t.line,bg);
        let d=item.duration.max(0);p.text(left+seek_w+3,y+17,45,21,&format!("{}:{:02}",d/60,d%60),SMALL,t.secondary,DT_RIGHT);
        p.text(left,y+h-17,room,16,"Локальная история · без воспроизведения",SMALL,t.secondary,DT_LEFT);return
    }
    if item.kind=="document"{
        let icon=44.min(h-8).max(24);let left=x+icon+12;let room=(w-icon-16).max(1);
        p.pill(x,y+2,icon,icon,16,t.base,bg);p.text(x,y+2,icon,icon,"\u{e8a5}",ICON,t.accent,DT_CENTER);
        p.text(left,y,room,20,&item.name,NAME,t.ink,DT_LEFT);
        let size=item.file.size;let label=if size>=1048576{format!("{:.1} МиБ",size as f64/1048576.)}else if size>0{format!("{} КиБ",size.saturating_add(1023)/1024)}else{"Файл".into()};
        p.text(left,y+22,room,18,&label,SMALL,t.secondary,DT_LEFT);
        p.text(left,y+42,room,22,"Локальная история",SUB,t.soft,DT_LEFT);return
    }
    if item.viewable(){let radius=12.min(w/2).min(h/2);if !memory(rect,radius){p.pill(x,y,w,h,radius,t.base,bg);if h>=62&&w>=80{p.text(x,y+h/2-26,w,24,"\u{eb9f}",ICON,t.accent,DT_CENTER);p.text(x+5,y+h/2+3,w-10,20,if item.is_video(){"Видео"}else{"Фото"},SUB,t.secondary,DT_CENTER);}}return}
    let inset=[x,y,h,h];if !memory(inset,12){p.pill(x,y,h,h,12,t.base,bg);p.text(x,y,h,h,"\u{e8a5}",ICON,t.accent,DT_CENTER);}
    let left=x+h+12;let room=(w-h-12).max(1);p.text(left,y+3,room,23,&item.name,NAME,t.ink,0);
    let size=item.file.size;let label=if size>=1024*1024{format!("{:.1} МиБ · локальная история",size as f64/1048576.)}else if size>0{format!("{} КиБ · локальная история",size.saturating_add(1023)/1024)}else{"Локальная история".into()};p.text(left,y+27,room,22,&label,SUB,t.secondary,0);
}
unsafe fn archive_quote(p:&Pen,reply:&crate::actions::Reply,[x,y,w,h]:BoxDip,bg:u32,t:&Theme){
    p.pill(x,y,w,h,12,t.base,bg);
    p.pill(x+6,y+8,3,h-16,1,t.accent,t.base);
    p.text(x+16,y+2,w-24,h/2-2,if reply.name.is_empty(){"Ответ"}else{&reply.name},BOLD,t.accent,0);
    p.text(x+16,y+h/2,w-24,h/2-2,&crate::preview_privacy::orphan_quote(reply.chat,reply.sender,&reply.quote,&reply.label),SUB,t.ink,0);
}
unsafe fn archive_article(p:&Pen,a:&App,msg:&Message,v:&crate::articles::Preview,[x,y,w,h]:BoxDip,bg:u32,t:&Theme){
    p.fill(x,y+5,2,h-10,t.accent);let image=!msg.local_article_preview.is_empty()&&w>=170;let width=w-if image{83}else{13};
    p.text(x+9,y+4,width,18,&v.site,SMALL,t.secondary,0);p.text(x+9,y+22,width,22,&v.title,BOLD,t.ink,0);
    if width>0&&!v.description.is_empty(){let words:Vec<u16>=v.description.encode_utf16().collect();SelectObject(p.dc,p.fonts.0[SUB]);SetTextColor(p.dc,rgb(t.ink));DrawTextW(p.dc,words.as_ptr(),words.len() as i32,&mut p.g.rect(x+9,y+44,width,44),DT_WORDBREAK|DT_NOPREFIX|DT_END_ELLIPSIS|DT_EDITCONTROL);}
    if image{let r=[x+w-70,y+6,64,64];p.pill(r[0],r[1],r[2],r[3],7,t.field,bg);if a.preferences.get().effective_thumbnails(){let _=a.files.borrow_mut().pictures.paint_memory_arc(a.hwnd,p.dc,&format!("dev-archive:article:{}:{}",msg.chat_id,msg.id),&msg.local_article_preview,p.g.rect(r[0],r[1],r[2],r[3]),crate::pictures::Shape::Image(p.g.s(7)));}}
    p.text(x+9,y+90,w-18,30,if v.instant{"Читать статью · Instant View ›"}else{"Открыть ссылку ›"},BOLD,t.accent,0);
}
fn archive_social_height(msg:&Message)->i32{
    let face=&msg.format["archive_social"];let poll=&face["poll"];let keys=face["keys"].as_array().map_or(0,Vec::len).min(800)as i32;
    let mut h=if keys>0{6+32*keys}else{0};if poll.is_object(){h+=34*poll["options"].as_array().map_or(0,Vec::len).min(100)as i32+72;if poll["explanation_button"]==true{h+=30}if poll["voters_button"]==true{h+=34}}h
}
unsafe fn archive_social(p:&Pen,msg:&Message,[x,mut y,w,_]:BoxDip,bg:u32,t:&Theme){
    let face=&msg.format["archive_social"];let poll=&face["poll"];
    if poll.is_object(){
        let result=if poll["closed"]==true{"Закрыт"}else if poll["quiz"]==true{"Викторина"}else if poll["anonymous"]==true{"Анонимный опрос"}else{"Публичный опрос"};
        p.text(x,y,w,24,&format!("{result} · {} голосов",crate::live::number(&poll["total"])),SMALL,t.secondary,DT_LEFT);y+=24;
        for opt in poll["options"].as_array().into_iter().flatten().take(100){let selected=opt["chosen"]==true;let ink=if opt["correct"]==true{0x8cdf9e}else if opt["wrong"]==true{0xff9999}else{t.ink};let fill=if selected{t.picked}else{t.field};p.pill(x,y,w,29,8,fill,bg);let visible=poll["visible"]==true;let pct=crate::live::number(&opt["percent"]).clamp(0,100)as i32;if visible&&pct>0{p.fill(x+6,y+25,(w-12)*pct/100,2,t.secondary);}
            p.text(x+4,y,23,29,if selected{"✓"}else{"○"},SUB,ink,DT_CENTER);let right=if visible&&w>190{80}else if visible{45}else{0};p.text(x+29,y,(w-32-right).max(1),29,opt["label"].as_str().unwrap_or_default(),SUB,ink,DT_LEFT);if right>0{p.text(x+w-right,y,right-3,29,&format!("{pct}% · {}",crate::live::number(&opt["count"])),SMALL,t.secondary,DT_RIGHT);}y+=34;}
        p.text(x,y+3,w,28,if poll["closed"]==true{"Опрос завершён"}else{"Локальная история · голосование недоступно"},SUB,t.ink,DT_CENTER);y+=48;
        if poll["explanation_button"]==true{p.pill(x,y,w,26,8,t.field,bg);p.text(x,y,w,26,"Пояснение к викторине",SUB,t.ink,DT_CENTER);y+=30;}
        if poll["voters_button"]==true{p.pill(x,y,w,29,8,t.field,bg);p.text(x,y,w,29,"Кто голосовал ›",SUB,t.ink,DT_CENTER);y+=34;}
    }
    let keys=face["keys"].as_array().map(Vec::as_slice).unwrap_or_default();if !keys.is_empty(){y+=6;}
    for row in keys.iter().take(800){let Some(keys)=row.as_array()else{continue};let n=keys.len().min(4)as i32;let step=w/n.max(1);for (i,b) in keys.iter().take(4).enumerate(){let bx=x+step*i as i32;let bw=(if i as i32==n-1{x+w-bx}else{step}-3).max(1);let enabled=b["enabled"]==true;p.pill(bx,y,bw,28,7,if enabled{t.picked}else{t.field},bg);p.text(bx+4,y,(bw-8).max(1),28,b["label"].as_str().unwrap_or_default(),SUB,if enabled{t.ink}else{t.soft},DT_CENTER);}y+=32;}
}
unsafe fn clip_archive_surface(p:&Pen,[x,y,w,h]:BoxDip,region:windows_sys::Win32::Foundation::RECT,draw:impl FnOnce(HDC)){
    let mut r=p.g.rect(x,y,w,h);r.left=r.left.max(region.left);r.top=r.top.max(region.top);r.right=r.right.min(region.right);r.bottom=r.bottom.min(region.bottom);let _=paint_faded(p.dc,r,draw);
}
unsafe fn draw_service_chip(p:&Pen,t:&Theme,msg:&Message,time:&str,row:&Row,[x,y,w,h]:BoxDip,region:windows_sys::Win32::Foundation::RECT,bg:u32,linked:bool){
    p.pill(x,y,w,h,(h/2).min(16),bg,t.wall);
    let time_w=46;let arrow_w=if linked{20}else{0};
    if let Some(layout)=&row.layout{let text_rect=p.g.rect(x+11,y+7,(w-time_w-arrow_w-25).max(1),row.th+4);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(p,text_rect,region,t.ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);}
    if linked{p.text(x+w-time_w-22,y,20,h,"↗",BOLD,t.accent,DT_CENTER);}
    p.text(x+w-time_w-8,y,time_w,h,time,SMALL,t.secondary,DT_RIGHT);
}
/// Preserve the original half-opacity archived content. Its deletion notice
/// is a separate, full-contrast label over the same measured bubble.
unsafe fn draw_ghost(p:&Pen,a:&App,m:&Model,t:&Theme,msg:&Message,time:&str,row:&Row,[x,y,w,h]:BoxDip,region:windows_sys::Win32::Foundation::RECT,show_avatar:bool,album:&[&Message],receipt:Option<bool>,bottom:i32,viewport_top:i32){
    let g=p.g;
    let margin=if show_avatar {44} else {0};
    let area=[x-margin,y,w+margin,h];
    if let Some(frame)=p.underlay{frame.remember(g.rect(area[0],y,area[2],h),0,t.wall);}
    clip_archive_surface(p,area,region,|dc| {
        let inner=Pen{dc,g,fonts:p.fonts,underlay:None};
        let bg=if msg.out {t.own} else {t.bubble};
        inner.pill(x,y,w,h,14,bg,t.wall);
        if let Some(name)=row.author.as_ref(){inner.text(x+PAD,y+TOP-1,w-2*PAD,name_height(),name,BOLD,m.author_color(msg),0);if show_avatar{inner.pill(x-43,y+1,34,34,17,t.field,t.wall);inner.text(x-43,y+1,34,34,&crate::live::initials(name),SUB,t.ink,DT_CENTER);}}
        if let Some(label)=row.forward_label.as_ref(){inner.text(x+PAD,y+TOP-1+if row.author.is_some(){name_height()}else{0},w-2*PAD,name_height(),label,BOLD,t.secondary,0);}
        if let Some(reply)=msg.reply.as_ref(){archive_quote(&inner,reply,[x+PAD,y+TOP+row.header,w-2*PAD,row.reply-8],bg,t);}
        let media=row.media_at(x,y);let my=media[1];
        if let Some(card)=msg.card.as_ref(){card.draw(&inner,media,bg,false);}
        if album.is_empty(){if let Some(item)=msg.attachment.as_ref(){archive_attachment(&inner,a,msg,item,media,bg,false);}}
        else{for (member,r) in album.iter().zip(row.tiles_at(media)){if let Some(item)=member.attachment.as_ref(){archive_attachment(&inner,a,member,item,r,bg,true);}}}
        let article_h=row.article_h;
        let article=msg.article.as_ref().filter(|_|article_h>0&&!m.stream&&!msg.restricted);
        let above=article.is_some_and(|v|v.above);
        if let Some(v)=article{
            let rect=[x+PAD,my+row.mh+row.gap+if above{0}else{row.th},w-2*PAD,article_h];
            if v.rich.is_some(){v.paint_rich_card(&inner,t,rect,bg,row.article_title_h,false)}
            else{archive_article(&inner,a,msg,v,rect,bg,t)}
        }
        if let Some(layout)=&row.layout{let text_y=my+row.mh+row.gap+if above{article_h}else{0};let text_rect=g.rect(x+PAD,text_y,row.tw+3,row.th+7);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(&inner,text_rect,region,t.ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);}
        if row.special_h>0{archive_social(&inner,msg,[x+PAD,my+row.mh+row.gap+row.th+article_h,w-2*PAD,row.special_h],bg,t);}
        footer(&inner,msg,time,[x,y,w,h],bg,receipt,a,bottom,viewport_top,row);
    });
    local::notice(p,t,row,local::subject(msg,album).unwrap_or(msg),x,y);
}
/// Coordinates stored for interaction are clipped to the actual history viewport,
/// independent of the dirty region Windows chose to repaint.
pub unsafe fn draw(p: &Pen, m: &Model, t: &Theme, mut offset: i32, a: &App) -> i32 {
    let _measure=crate::ui_bench::measure(crate::ui_bench::Phase::History);
    let g = p.g;
    let dc = p.dc;
    let filter=a.reading_filter_active_for(m);
    let viewport_top=HEAD+a.pinned_height(m)+a.chat_tabs_height(m)+a.reading_filter_height(m);
    a.ui.borrow_mut().clear_hits();
    let speech_scope=m.selected().filter(|c|m.ready&&!m.stream&&!m.demo&&!m.bot&&!a.locked.get()&&!c.private)
        .and_then(|c|m.current_id().map(|id|(id,c.forum.active)));
    if a.files.borrow_mut().speech.bind(speech_scope){
        a.ui.borrow_mut().history.invalidate();
    }
    let Some(chat) = m.selected() else {a.nav.scroll.borrow_mut().clear();return 0 };
    let bands=a.composer_bands(m);let bottom=bands.sender_top;let bar=bands.body_top-bottom;
    if bottom <= viewport_top || g.w - g.side < 150 {
        a.nav.scroll.borrow_mut().clear();return 0;
    }
    let region = g.rect(g.side, viewport_top, g.w - g.side + 1, bottom - viewport_top);
    let saved = SaveDC(dc);
    IntersectClipRect(dc, region.left, region.top, region.right, region.bottom);
    let lane=Lane::new(g.w,g.side,g.channel_width,m.selected().and_then(|c|c.real.as_ref()).is_some_and(|d|d.kind=="channel"));
    let inner = Pen {
        underlay: None,
        ..*p
    };
    let group = chat.real.as_ref().is_some_and(|d| d.kind == "group");
    let broadcast = chat.real.as_ref().is_some_and(|d| d.kind == "channel");
    let mut today = std::mem::zeroed();
    windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut today);
    let today=(today.wYear,today.wMonth,today.wDay);
    let ad = Message::default();

    let mut cache = std::mem::take(&mut a.ui.borrow_mut().history);
    let post_max_h=(bottom-viewport_top)*3/2;
    let post_resized=cache.post_max_h.is_some_and(|h|h!=post_max_h);
    cache.dirty|=post_resized;
    let origin=bottom-BOTTOM_SPACE;
    let mut anchor=chat.anchor.take();
    let deferred=a.nav.scroll.borrow().deferred_for(m);if deferred{anchor=None;cache.pending_anchor=None;}
    let (archive_revision,archive_blocked)={let r=a.resume.borrow();(r.dev_archive.projection(m.current_id().unwrap_or(0)),r.aux_blocked)};
    let text_scale=crate::visual_system::text_scale();
    let key=PlanKey{compact_density:crate::visual_system::compact_density(),text_scale,archive_revision,archive_blocked,version:m.history_version,profile:m.profile.clone(),account:m.me,chat_id:m.current_id(),chat:m.active,topic:chat.forum.active,scope:chat.forum.scope.as_ref().map(|s|(s.chat,s.id,s.saved)),width:g.w,dpi:g.dpi,side:g.side,channel:g.channel_width,stream:m.stream,filter,private:chat.private,locked:a.locked.get(),first:chat.recent.first().map_or(0,|r|r.data.id),last:chat.recent.last().map_or(0,|r|r.data.id),len:chat.recent.len(),divider:chat.divider,older:chat.has_more,newer:chat.newer};
    if !deferred&&anchor.is_none()&&offset>0&&!archive_blocked&&cache.plan.as_ref().is_some_and(|old|old.profile==key.profile&&old.account==key.account&&old.chat_id==key.chat_id&&old.chat==key.chat&&old.topic==key.topic&&old.scope==key.scope&&old.archive_revision!=key.archive_revision){
        let base=origin+offset;anchor=cache.visuals.iter().zip(cache.sums.iter()).find_map(|(v,pos)|{let ghost=match v.main{LineIndex::Ghost(i)=>cache.ghosts.lines.get(i),_=>None}?;let h=cache.rows.get(&ghost.data.id)?.h;let y=base-pos.top;(y<bottom&&y.saturating_add(h)>viewport_top).then_some((ghost.data.id,y))});
    }
    if !cache.dirty&&cache.plan.as_ref()==Some(&key){
        if let Some((id,y))=anchor.take(){
            if let Some((_,pos))=cache.visuals.iter().zip(cache.sums.iter()).find(|(visual,_)|{let v=visual.resolve(chat,&cache.ghosts,&ad);v.msg.id==id||v.members.iter().any(|m|m.id==id)}){offset=y+pos.top-origin;cache.pending_anchor=None;}
            else if cache.sums.len()<cache.visuals.len(){cache.pending_anchor=Some((id,y));}
        }
    }
    if cache.dirty||cache.plan.as_ref()!=Some(&key){
    #[cfg(test)]{cache.plan_builds=cache.plan_builds.wrapping_add(1);}
    let same_scope=cache.plan.as_ref().is_some_and(|old|old.profile==key.profile&&old.account==key.account&&old.chat_id==key.chat_id&&old.chat==key.chat&&old.topic==key.topic&&old.scope==key.scope);
    if !same_scope||speech_scope.is_none(){cache.speech_focus=None;}
    let compatible=cache.plan.as_ref().is_some_and(|old|same_scope&&!post_resized
        &&old.width==key.width&&old.side==key.side&&old.channel==key.channel&&old.dpi==key.dpi
        &&old.compact_density==key.compact_density&&old.text_scale==key.text_scale&&old.stream==key.stream&&old.filter==key.filter
        &&old.private==key.private&&old.locked==key.locked&&old.archive_blocked==key.archive_blocked);
    {let mut scroll=a.nav.scroll.borrow_mut();if !compatible||!scroll.overlaps_live_rows(chat){scroll.clear_partial();}}
    let anchor=anchor.or_else(||if same_scope{cache.pending_anchor}else{None});cache.sums.clear();for row in cache.rows.values_mut(){row.seen=false;}
    cache.total=0;cache.previous=None;cache.last_day=None;cache.pending_anchor=anchor;cache.anchors=Default::default();
    cache.post_max_h=None;
    let sponsored = chat
        .sponsored.as_ref().filter(|_|!filter&&chat.forum.scope.is_none())
        .map(|(_, text)| (&ad, "", text.as_str()));
    let ghosts=if !filter&&!m.stream&&!a.locked.get()&&!m.bot&&!m.demo&&!archive_blocked{a.resume.borrow().dev_archive.deleted_slice(chat,m.me,anchor.map(|x|x.0))}else{crate::dev_archive::GhostSlice::default()};
    let mut merged=merged_history_rows(chat,&ghosts);
    if filter{merged.retain(|l|a.reading_filter_matches(m,&l.data));}
    let rows=merged.iter().map(|l|(&l.data,l.time.as_str(),l.body.as_str()));
    let first_unread = chat.divider.filter(|_|!filter).and_then(|boundary| {
        chat.recent
            .iter()
            .find(|r| {
                !r.data.out
                    && r.data.id > boundary
                    && (boundary == 0 || chat.recent.first().is_some_and(|f| f.data.id <= boundary))
            })
            .map(|r| r.data.id)
    });

    let rows=visual_rows(sponsored.into_iter().chain(rows));
    let mut sources=HashMap::new();for(i,l)in chat.recent.iter().enumerate(){sources.insert((&l.data as *const Message)as usize,LineIndex::Live(i));}for(i,l)in ghosts.lines.iter().enumerate(){sources.insert((&l.data as *const Message)as usize,LineIndex::Ghost(i));}
    let source=|m:&Message|sources.get(&((m as *const Message)as usize)).copied().unwrap_or(LineIndex::Ad);
    let times=chat.recent.iter().enumerate().map(|(i,l)|(l.time.as_ptr(),LineIndex::Live(i))).chain(ghosts.lines.iter().enumerate().map(|(i,l)|(l.time.as_ptr(),LineIndex::Ghost(i)))).collect::<HashMap<_,_>>();
    cache.visuals=rows.iter().map(|r|VisualIndex{main:source(r.msg),time:times.get(&r.time.as_ptr()).copied().unwrap_or(LineIndex::Ad),members:r.members.iter().map(|m|source(m)).collect()}).collect();
    drop(rows);cache.ghosts=ghosts;cache.first_unread=first_unread;cache.plan=Some(key);cache.dirty=false;
    }

    let first_unread=cache.first_unread;let mut total=cache.total;let mut previous=cache.previous;let mut previous_day=cache.last_day;
    let build_start=std::time::Instant::now();let first_index=cache.sums.len();let mut new_layouts=0usize;
    for index in first_index..cache.visuals.len(){
        if index>first_index&&(new_layouts>=12||build_start.elapsed()>=std::time::Duration::from_millis(if new_layouts==0{9}else{5})){break}
        let visual=cache.visuals[index].resolve(chat,&cache.ghosts,&ad);
        let (msg,body)=(visual.msg,visual.body);
        let album=&visual.members;
        let item=msg.attachment.as_deref();
        let service=msg.special.as_ref().is_some_and(|s|s.service)&&item.is_none()&&msg.card.is_none();
        let post = broadcast || m.author_is_channel(msg);
        let chat_author=Model::author_is_chat(msg);
        let unread=first_unread==Some(msg.id)||album.iter().any(|m|Some(m.id)==first_unread);
        // The layout walks from newest to oldest. Reuse this same pairwise
        // comparison as the gap decision on the next row, even across batches.
        let same_older=!post&&!unread&&cache.visuals.get(index+1).and_then(|v|v.main.line(chat,&cache.ghosts))
            .is_some_and(|older|same_author_series(msg,&older.data));
        let named = !service && msg.id != 0 && (!msg.out || post || chat_author) && (group || post || chat_author)&&!same_older;
        let forward_label=forward_label(m,msg);
        // The name starts an incoming group. Its avatar sits beside the
        // newest bubble in the same run, also across layout batch boundaries.
        let avatar_gutter=!service&&msg.id!=0&&group&&!msg.out;
        let show_avatar=avatar_gutter&&!previous.unwrap_or(false);
        let share = !msg.local_deleted&&!service && post
            && !msg.out
            && msg.id > 0 && !msg.pending && !msg.failed && !m.stream
            && !msg.protected
            && !chat.private
            && !m.bot
            && !msg.restricted;
        let rich=msg.article.as_ref().is_some_and(|v|v.rich.is_some());
        let article=msg.article.as_deref().filter(|_|!m.stream&&!msg.restricted);
        let rich_card=article.filter(|_|rich);
        let source=rich_card.filter(|_|!chat.private&&!msg.protected&&!msg.local_deleted&&!a.locked.get())
            .and_then(|v|v.rich.as_ref()).filter(|bytes|!bytes.is_empty());
        if source.is_some(){cache.post_max_h=Some(post_max_h);}
        let mut max_w=lane.limit(broadcast,avatar_gutter,share);
        if source.is_some(){max_w=max_w.min(510);}
        let body_room=(max_w-2*PAD).max(1);
        let edge_media=broadcast&&!service&&!msg.local_deleted&&!album.iter().any(|m|m.local_deleted)
            &&item.is_some_and(|f| f.viewable()&&!f.is_sticker()&&f.kind!="video_note");
        let media_room=if edge_media{max_w}else{lane.media_room(broadcast,body_room)};
        let author = named.then(|| if m.stream {
            if post { "Канал".into() } else { "Участник".into() }
        } else { m.author(msg) });
        let comment_h=if broadcast&&!service&&!m.stream&&!m.demo&&!m.bot&&!a.locked.get()
            &&post::discussion(msg,album).is_some(){post::bar_height()}else{0};
        let receipt=if msg.local_deleted{msg.local_receipt}else if !service&&!post{delivery_status(m,chat,msg).and_then(|(_,tick)|tick)}else{None};
        let extra = if receipt.is_some() { 24 } else { 0 };
        let meta=footer_width(msg,receipt);
        let special_h=if msg.local_deleted{archive_social_height(msg)}else{crate::bot_social::extra_height(msg,m.stream)};
        let large_visual=!rich&&!msg.local_deleted&&!m.stream&&crate::bot_social::large(msg,body);
        let service_chip=service&&!msg.local_deleted&&special_h==0&&article.is_none()&&msg.reply.is_none()&&forward_label.is_none()&&msg.reactions.is_empty()&&!msg.failed&&!msg.pending&&!msg.edited&&!msg.restricted;
        let linked_service=service_chip&&!m.stream&&!chat.private&&!msg.protected&&msg.special.as_ref().is_some_and(|s|s.target>0);
        let single_emoji=large_visual&&!msg.format["dice"].is_object()&&unicode_segmentation::UnicodeSegmentation::graphemes(body.trim(),true).count()==1&&msg.reply.is_none()&&msg.reactions.is_empty()&&forward_label.is_none()&&special_h==0&&article.is_none();
        let caption_above=msg.format["above"]==true&&article.is_none()&&!msg.local_deleted
            && item.is_some_and(|f|f.viewable()&&!f.is_sticker()&&!f.caption.is_empty());
        let compact=!caption_above&&body_room>=meta+FOOTER_GAP && article.is_none() && special_h==0 &&
            !large_visual && !service && msg.card.is_none() && msg.reactions.is_empty();
        let mosaic=if album.is_empty(){None}else{
            let mut dims=[(0,0);10];for(i,member)in album.iter().take(10).enumerate(){if let Some(f)=member.attachment.as_ref(){dims[i]=(f.width,f.height);}}
            let dims=&dims[..album.len().min(10)];
            let lead_video=album.len()==4&&album[0].attachment.as_ref().is_some_and(|f|f.kind=="video")
                &&album[1..].iter().all(|m|m.attachment.as_ref().is_some_and(|f|f.kind=="photo"));
            Some(if lead_video{geom::video_album(dims,media_room)}else{geom::mosaic(dims,media_room)})
        };
        let note=item.filter(|media|media.can_have_speech()&&!msg.local_deleted&&!msg.restricted&&album.is_empty());
        let round_video=item.is_some_and(|media|media.kind=="video_note")&&album.is_empty();
        let (mw,mut mh)=if msg.card.is_some(){(body_room.min(360),68)}
        else if let Some(tiles)=&mosaic{(tiles.width,tiles.height)}
        else if round_video{let side=crate::note_view::video_side(body_room);(side,side)}
        else if let Some(note)=note{crate::note_view::voice_size(body_room,note.duration)}
        else{match item {
            Some(media) if media.is_sticker()=>geom::photo_size(media.width,media.height,body_room.min(144)),
            Some(media) if media.viewable()=>geom::photo_size(media.width,media.height,media_room),
            Some(a) if a.kind=="document"=>(body_room.min(420),68),
            Some(_)=>(body_room.min(360),52),
            None=>(0,0),
        }};
        let speech_h=if note.is_some()&&speech_scope.is_some()&&crate::speech_ui::visible(msg,chat,m.stream,m.demo,m.bot)&&a.media_visible(msg){
            if text_scale>110{32}else{28}
        }else{0};
        let speech=if speech_h>0{a.speech_view(msg)}else{None};
        mh+=speech_h;
        let special_text=msg.special.as_ref().map(|v| {
            if m.stream {return v.label.clone();}
            let mut text=v.text();
            let names=v.actors.iter().filter_map(|u|m.users.get(u)).take(8).cloned().collect::<Vec<_>>();
            if !names.is_empty(){text.push_str(" · ");text.push_str(&names.join(", "));}
            else if v.service && msg.sender!=0 {text.push_str(" · ");text.push_str(&m.author(msg));}
            text
        });
        // A Rich Message carries a searchable excerpt. Only the card owns
        // its on-screen text. Never create body links or dates from it.
        let text=if rich {
            if rich_card.is_some(){""}else{"Сообщение"}
        }else if msg.card.is_some(){""}else{special_text.as_deref().unwrap_or_else(||item.map_or(body,|media|media.caption.as_str()))};

        // Projection only changes the painted text/entity offsets, never the message.
        let projected=if !rich&&!msg.local_deleted&&!msg.restricted&&!m.stream&&!crate::rich_layout::has_spoiler(&msg.format)&&!a.code_expanded(msg)&&msg.format["text"].as_str()==Some(text){
            crate::code_extras_data::collapse(&msg.format)
        }else{None};
        let text=projected.as_ref().and_then(|f|f["text"].as_str()).unwrap_or(text);
        let format=if rich{&serde_json::Value::Null}else{&msg.format};
        let layout_format=projected.as_ref().unwrap_or(format);
        // Hash geometry inputs only. Read ticks and selection are painted live.
        let mut hash = DefaultHasher::new();
        (
            msg.chat_id,
            msg.date,
            text,
            m.stream,
            &author,
            post,
            !msg.sender_tag.is_empty(),
            chat_author,
            extra,
            compact,
            service,
        )
            .hash(&mut hash);
        (
            mw,
            mh,
            item.is_some(),
            item.is_some_and(Attachment::viewable),
            msg.reply.is_some(),
            meta,
            article.is_some(),
        )
            .hash(&mut hash);
        if !msg.reactions.is_empty(){reaction_key(&msg.reactions).hash(&mut hash);}
        for member in album {member.id.hash(&mut hash);member.local_deleted.hash(&mut hash);if let Some(file)=&member.attachment{file.file.id.hash(&mut hash);file.kind.hash(&mut hash);file.width.hash(&mut hash);file.height.hash(&mut hash);}}
        special_h.hash(&mut hash);
        (edge_media,caption_above,comment_h,round_video,speech_h).hash(&mut hash);
        if let Some(v)=speech.as_ref(){(v.button,&v.text).hash(&mut hash);}
        large_visual.hash(&mut hash);service_chip.hash(&mut hash);linked_service.hash(&mut hash);single_emoji.hash(&mut hash);
        if let Some(v)=rich_card {
            (&v.title,&v.description).hash(&mut hash);
            if source.is_some(){post_max_h.hash(&mut hash);}
        }else{
            format["entities"].hash(&mut hash);
            format["text"].hash(&mut hash);
        }
        forward_label.hash(&mut hash);
        msg.local_deleted.hash(&mut hash);
        msg.protected.hash(&mut hash);
        msg.restricted.hash(&mut hash);
        let spoiler_key=crate::rich_layout::fingerprint(format);
        let revealed=if rich||m.stream||msg.local_deleted{Default::default()}else{a.ui.borrow().revealed.get(&msg.id).filter(|(fingerprint,_)|*fingerprint==spoiler_key).map(|(_,keys)|keys.clone()).unwrap_or_default()};
        revealed.hash(&mut hash);
        crate::date_ui::cache_stamp(format).hash(&mut hash);
        text_scale.hash(&mut hash);let key = (max_w, g.dpi, hash.finish());
        let row = cache.rows.entry(msg.id).or_default();
        let same_source=match (&row.post_body,source){
            (Some(post),Some(bytes))=>std::ptr::eq(post.source.as_ptr(),std::sync::Arc::as_ptr(bytes)),
            (None,None)=>true,
            _=>false,
        };
        if row.key != Some(key) || !same_source {
            new_layouts+=1;
            let text = if !rich && m.stream && crate::rich::preview_sensitive(msg) {
                "Код скрыт"
            } else {
                text
            };

            let wrap=if service_chip{max_w-76-if linked_service{20}else{0}}
            else if broadcast{body_room}
            else if item.is_some(){mw.max(216).min(body_room)}
            else{body_room}.max(1);
            SelectObject(dc, p.fonts.0[BODY]);
            let layout = (!text.is_empty() && !large_visual).then(|| {let mut layout=crate::rich_layout::Layout::new(dc,text,layout_format,g.s(wrap),g.dpi,&revealed,msg.restricted,msg.protected);if msg.local_deleted{layout.disable_raster_cache();}layout});
            let tw=if large_visual{(max_w-30).min(if single_emoji{76}else{130})}else{layout.as_ref().map_or(0,|l|((l.width*96+g.dpi-1)/g.dpi).min(wrap))};
            let th=if large_visual{if msg.format["dice"].is_object(){112}else if single_emoji{72}else{84}}else if text.is_empty() && (item.is_some()||msg.card.is_some()||rich_card.is_some()){0}else{layout.as_ref().map_or(20,|l|((l.height*96+g.dpi-1)/g.dpi).max(20))};
            let (notice_w,notice_h)=if local::subject(msg,album).is_some(){
                local::geometry(p,max_w)
            } else {(0,0)};
            let header=(i32::from(named)+i32::from(forward_label.is_some()))*name_height()+notice_h;
            let reply = if msg.reply.is_some() { if text_scale>110 {60} else {52} } else {0};
            let gap = if mh > 0 && (th>0||article.is_some()||special_h>0){if edge_media{7}else{5}}else{0};
            let mut article_h = if article.is_some() { crate::articles::CARD_H } else { 0 };
            let mut article_title_h=0;
            let mut article_inline=false;
            let mut post_body=None;
            let mut flow=Flow::default();
            let mut speech_inline=false;
            let mut transcript=None;
            let name_width=author.as_deref().map_or(0, |name| p.label_width(name, BOLD, name_height()));
            let heading_width = if named {
                name_width
                    + 30
                    + if chat_author && !post {
                        110
                    } else if post || !msg.sender_tag.is_empty() {
                        70
                    } else {
                        0
                    }
            } else {
                0
            };
            let (w,h)=if service_chip{((tw+74+if linked_service{20}else{0}).min(max_w),th+14)}
            else if single_emoji{((tw+2*PAD).max(heading_width).max(meta+2*PAD).max(92).min(max_w),TOP+header+th+26+footer_extra(msg,receipt,(tw+2*PAD).max(heading_width).max(meta+2*PAD).max(92).min(max_w)))}
            else{
                // Wrap the paragraph once at full width. Only its last line
                // shares space with the time and delivery glyphs.
                let last=if compact && tw+meta+FOOTER_GAP>body_room && th>scaled(30) {
                    layout.as_ref().map_or(tw,|l|((l.last_line_width()*96+g.dpi-1)/g.dpi).min(tw))
                }else{tw};
                let final_width=last+meta+FOOTER_GAP;
                let inline=compact&&th>0&&final_width<=body_room;
                let content_min=if rich_card.is_some(){scaled(420)}else if forward_label.is_some(){240}else if article.is_some()||special_h>0{310}else if msg.reply.is_some(){214}else if item.is_some_and(|f|!f.viewable()&&!f.is_sticker())||msg.card.is_some(){216}else{0};
                let min_w=content_min.max(meta+2*PAD).max(reaction_room(msg)).max(notice_w);
                let text_w=if inline{tw.max(final_width)}else{tw+3};
                let mut width=if broadcast&&!service||source.is_some(){max_w}else{min_w.max(mw+2*PAD).max(text_w+2*PAD).max(heading_width).min(max_w)};
                if !msg.reactions.is_empty() {
                    let shared=meta+FOOTER_GAP+reaction_room(msg);
                    // A short reply with a few reactions can use the space
                    // for a timestamp without adding a mostly empty line.
                    if shared<=max_w && (shared<=width+PAD||msg.reactions.len()<=4&&meta<=scaled(105)){
                        width=width.max(shared);
                    }
                }
                if let Some(v)=rich_card {
                    let room=(width-2*PAD).max(1);
                    post_body=source.map(|bytes|Box::new(PostBody{
                        source:std::sync::Arc::downgrade(bytes),
                        layout:crate::post_body::Layout::new(p,msg,room,post_max_h),
                    }));
                    let button_end=if let Some(layout)=post_body.as_ref().and_then(|post|post.layout.as_ref()){
                        article_h=layout.height();
                        let [x,_,w,_]=layout.read_rect([0,0,room,article_h]);
                        x+w
                    }else{
                        let (h,title_h)=v.rich_card_size(p,room);
                        article_h=i32::from(h);
                        article_title_h=title_h;
                        crate::articles::Preview::read_width()
                    };
                    article_inline=!msg.local_deleted&&special_h==0&&msg.reactions.is_empty()
                        && button_end>0 && room>=button_end+FOOTER_GAP+meta;
                }
                if !msg.reactions.is_empty(){flow=Flow::new(msg,meta,width);}
                transcript=speech.as_ref().and_then(|v|v.text.as_deref()).map(|text|transcript::Text::new(p,text,width-2*PAD));
                let transcript_h=transcript.as_ref().map_or(0,|t|t.h);
                let text_footer=compact&&th==0&&transcript.as_ref().is_some_and(|t|t.last+FOOTER_GAP+meta<=width-2*PAD);
                let inset=if round_video{(width-mw)/2}else{PAD};
                speech_inline=speech_h>0&&transcript.is_none()&&th==0&&article.is_none()&&special_h==0&&msg.reactions.is_empty()
                    &&width-PAD-inset-meta-FOOTER_GAP>=scaled(86);
                let tail=flow.extra()+if inline||article_inline||speech_inline||text_footer {TOP} else if flow.shared {CHIPS_H+10}
                    else {(if msg.reactions.is_empty(){26}else{60})+footer_extra(msg,receipt,width)};
                let height=TOP+header+reply+mh+transcript_h+gap+th+tail+article_h+special_h;
                (width,if post{height.max(34)}else{height})
            };

            let speech_button=speech.map(|v|{
                let inset=if round_video{(w-mw)/2}else{PAD};
                let reserved=if speech_inline{meta+FOOTER_GAP+if round_video{PAD}else{0}}else{0};
                let room=mw.min(w-PAD-inset-reserved);
                Box::new(crate::note_view::SpeechButton::new(p,v.button,room,speech_h))
            });
            *row = Row {
                key: Some(key),
                day: crate::live::day(msg.date),
                w,
                h:h+comment_h,
                tw,
                th,
                mw,
                mh,
                edge_media,
                caption_above,
                comment_h,
                speech_h,
                speech_inline,
                speech_button,
                transcript,
                round_video,
                flow,
                header,
                reply,
                gap,
                special_h,
                article_h,
                article_title_h,
                article_inline,
                post_body,
                large_visual,
                service_chip,
                mosaic:mosaic.map(Box::new),
                author,
                name_width,
                forward_label,
                layout,
                ..Default::default()
            };
        }
        row.seen = true;
        let start = total;
        let date = previous_day.filter(|d| Some(*d) != row.day);
        if date.is_some() {
            total += DATE_SPACE;
        } else if let Some(adjacent)=previous {
            total += crate::visual_system::history_gap(adjacent);
        }
        let top = total + row.h;
        total = top + if unread{UNREAD_SPACE}else{0};
        cache.sums.push(Position {
            start,
            top,
            end: total,
            date,
            show_avatar,avatar_gutter,
            share,
            post,
        });
        previous = Some(same_older&&!broadcast);
        previous_day = row.day;
        if let Some((id,mut y))=cache.pending_anchor{if id==msg.id||album.iter().any(|m|m.id==id){
            if cache.speech_focus==Some(id){
                if row.transcript.is_some(){y=transcript::focus(y,row,viewport_top,origin);}
                cache.speech_focus=None;
            }
            offset=y+top-origin;cache.pending_anchor=None;
        }}
    }
    cache.total=total;cache.previous=previous;cache.last_day=previous_day;
    let building=cache.sums.len()<cache.visuals.len();
    if building{windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(a.hwnd,crate::timer_ids::HISTORY_LAYOUT,15,None);a.nav.scroll.borrow_mut().retain_partial(m,g,viewport_top,bottom,offset,chat.has_more||cache.ghosts.older,chat.newer||cache.ghosts.newer);offset=offset.clamp(0,2_000_000);}
    else{
        windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(a.hwnd,crate::timer_ids::HISTORY_LAYOUT);
        if first_index<cache.visuals.len()||cache.visuals.is_empty(){cache.rows.retain(|_,row|std::mem::take(&mut row.seen));cache.anchors=std::rc::Rc::new(cache.visuals.iter().zip(cache.sums.iter()).filter_map(|(i,pos)|{let visual=i.resolve(chat,&cache.ghosts,&ad);let msg=if visual.msg.id>0&&!visual.msg.local_deleted{visual.msg}else{*visual.members.iter().find(|m|m.id>0&&!m.local_deleted)?};let row=cache.rows.get(&visual.msg.id)?;Some(crate::nav_data::AnchorRow{id:msg.id,top:pos.top,size:row.h})}).collect());}
        cache.pending_anchor=None;let max_offset=(total+viewport_top+44-origin).clamp(0,2_000_000);offset=offset.clamp(0,max_offset);
        a.nav.scroll.borrow_mut().publish(m,g,crate::nav_data::Range::new(viewport_top,bottom,max_offset,offset,chat.has_more||cache.ghosts.older,chat.newer||cache.ghosts.newer),origin,cache.anchors.clone());
        if a.nav.scroll.borrow_mut().deferred_ready(m,offset){if windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(a.hwnd,crate::history_scroll::LAYOUT_READY,0,0)==0{a.nav.scroll.borrow_mut().deferred_post_failed();windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(a.hwnd,crate::timer_ids::HISTORY_LAYOUT,15,None);}}
    }
    let pending_anchor=cache.pending_anchor.is_some();
    // Build progress is not a blank chat. Render the real contiguous measured
    // range while keeping the requested offset/anchor until the plan completes.
    // Never draw an old scope or claim these provisional rows were read.
    let render_offset=if building{offset.clamp(0,(total+viewport_top+44-origin).clamp(0,2_000_000))}else{offset};
    let base = origin + render_offset;
    let first=cache.sums.partition_point(|r|r.end<=base-bottom);
    let last=cache.sums.partition_point(|r|r.start<base-viewport_top).max(first);
    chat.visible.set(None);
    if let Some(frame) = p.underlay {
        frame.paint(dc);
        if bar != 0 {
            frame.remember(g.rect(g.side, bottom, g.w - g.side + 1, bar), 0, t.base);
        }
    } else {
        p.fill(g.side, viewport_top, g.w - g.side + 2, bottom - viewport_top, t.wall);
    }

    let mut rendered=crate::reaction_ui::Rendered::new(m,chat);
    for (index,pos) in cache.sums[first..last].iter().enumerate(){
        let visual=cache.visuals[first+index].resolve(chat,&cache.ghosts,&ad);
        let (msg,time,album,body)=(visual.msg,visual.time,&visual.members,visual.body);
        let row = cache.rows.get_mut(&msg.id).unwrap();
        let Row {
            w,
            h,
            tw,
            th,
            mw,
            mh,
            header,
            reply,
            gap,
            special_h,
            large_visual,
            ..
        } = *row;
        let Position {
            show_avatar,avatar_gutter,
            share,
            post,
            ..
        } = *pos;
        let receipt=if msg.local_deleted{msg.local_receipt}else if !msg.special.as_ref().is_some_and(|s|s.service)&&!post{delivery_status(m,chat,msg).and_then(|(_,tick)|tick)}else{None};
        let item = msg.attachment.as_deref();
        let author = row.author.as_ref();
        let y = base - pos.top;
        if let Some(date) = pos.date {
            let hit=date_chip(p,t,y+h+5,date,today);
            if let Some(r)=visible_from(hit,bottom,viewport_top){a.ui.borrow_mut().day_hits.push((r,date));}
        }
        let service=msg.special.as_ref().is_some_and(|s|s.service) && item.is_none();
        let x=lane.bubble(w,service,broadcast,msg.out,avatar_gutter);
        let bounds = [x, y, w, h];
        if first_unread==Some(msg.id)||album.iter().any(|m|Some(m.id)==first_unread){
            states::unread(p, t, lane, y - UNREAD_SPACE / 2);
        }

        let Some(rect) = visible_from(bounds,bottom,viewport_top) else {
            continue;
        };
        let all_deleted=msg.local_deleted&&album.iter().all(|member|member.local_deleted);
        let content_y = y + TOP + header + reply;
        let media=(item.is_some()||msg.card.is_some()).then(||row.media_at(x,y));
        if let (Some(file),Some(media))=(item,media){if let Some([x,y,w,h])=visible_from(media,bottom,viewport_top){a.files.borrow_mut().track_file(file.file.id,g.rect(x,y,w,h));}}
        if all_deleted{
            let mut ui=a.ui.borrow_mut();
            if let Some(box_)=media{for (member,r) in album.iter().zip(row.tiles_at(box_)){if let Some(r)=visible_from(r,bottom,viewport_top){ui.archive_hits.push((r,member.id));}}}
            ui.archive_hits.push((rect,msg.id));drop(ui);draw_ghost(p,a,m,t,msg,time,row,bounds,region,show_avatar,album,receipt,bottom,viewport_top);continue
        }
        if msg.id != 0 && !msg.local_deleted {
            chat.visible.set(Some((msg.id,y)));a.unread_visible(msg.chat_id,chat.forum.active,msg.id,m.stream);
        }else if let Some(live)=album.iter().rev().find(|member|!member.local_deleted){chat.visible.set(Some((live.id,y)));a.unread_visible(live.chat_id,chat.forum.active,live.id,m.stream);}
        let note_visible=item.is_some_and(|f|f.can_have_speech())&&!m.stream&&!msg.local_deleted&&!msg.restricted
            &&!a.locked.get()&&a.media_visible(msg);
        if note_visible&&msg.id!=0 {
            if let Some([mx,my,mw,mh])=media{
                let surface=[mx,my,mw,mh-row.speech_h];
                if visible_from(surface,bottom,viewport_top).is_some(){cache.notes.push((msg.id,surface));}
            }
        }
        let selected = if msg.id != 0 {
            let mut ui = a.ui.borrow_mut();
            if !album.is_empty(){
                if let Some(box_)=media{
                    for (member,r) in album.iter().zip(row.tiles_at(box_)){
                        if let Some(r)=visible_from(r,bottom,viewport_top){
                            if member.local_deleted {
                                ui.archive_hits.push((r,member.id));
                            } else {
                                ui.hits.push(Hit{id:member.id,rect:r,media:Some(r)});
                                rendered.record(member);
                            }
                        }
                    }
                }
            }
            if !msg.local_deleted {
                ui.hits.push(Hit {
                    id: msg.id,rect,
                    media: if album.is_empty(){media.and_then(|r| visible_from(r,bottom,viewport_top))}else{None},
                });
                rendered.record(msg);
            }
            !msg.local_deleted&&ui.selected.contains(&msg.id)
        } else {
            false
        };
        let bg = if selected || (msg.id != 0 && msg.id == chat.highlight) {
            t.picked
        } else if service {
            t.field
        } else if msg.out {
            t.own
        } else {
            t.bubble
        };
        if row.service_chip{
            let linked=!m.stream&&!chat.private&&!msg.local_deleted&&!msg.protected&&!selected&&msg.special.as_ref().is_some_and(|s|s.target>0);
            draw_service_chip(p,t,msg,time,row,bounds,region,bg,linked);
            if linked{if let Some(target)=msg.special.as_ref().map(|s|s.target){a.ui.borrow_mut().quote_hits.push((rect,msg.chat_id,target));}}
            continue;
        }
        let bare_sticker=item.is_some_and(|f|f.is_sticker()) && !selected && !msg.restricted
            && header==0 && reply==0 && msg.reactions.is_empty() && row.comment_h==0;
        let bare_note=row.round_video&&note_visible&&!selected&&msg.id!=chat.highlight&&!msg.failed&&!msg.pending
            &&header==0&&reply==0&&th==0&&msg.reactions.is_empty()&&row.comment_h==0&&special_h==0&&row.article_h==0;
        if !bare_sticker&&!bare_note {p.pill(x, y, w, h, 14, bg, t.wall);}
        else {
            if let Some(frame)=p.underlay{
                if bare_note{
                    if let Some([mx,my,mw,mh])=media{crate::note_view::remember_video(p,[mx,my,mw,mh-row.speech_h],a.note_speed_available(msg));}
                }else{frame.remember(g.rect(x,y,w,h),0,bg);}
            }
            if bare_note&&row.transcript.is_some(){
                // Keep the circle on the wallpaper. Only the disclosure
                // and transcript below it need a solid reading surface.
                let top=content_y+mh-row.speech_h;
                p.pill(x,top,w,y+h-top,14,bg,t.wall);
            }else{
                let fw=(footer_width(msg,receipt)+2*PAD).min(w);
                let fh=26+footer_extra(msg,receipt,w);
                let fy=if row.speech_inline{y+h-TOP-(row.speech_h+fh)/2}else{y+h-fh-2};
                p.pill(x+w-fw,fy,fw,fh,13,t.field,t.wall);
            }
        }
        if row.notice_height()>0 {
            if let Some(copy)=local::subject(msg,album) {
                local::notice(&inner,t,row,copy,x,y);
                if let Some(r)=visible_from([x+PAD,y+TOP+row.names_height(),w-2*PAD,row.notice_height()],bottom,viewport_top){
                    a.ui.borrow_mut().archive_hits.push((r,copy.id));
                }
            }
        }
        if selected {
            let cx = if msg.out { x - 24 } else { x + w + 6 };
            let cy = (y + h - 23).min(bottom - 21).max(viewport_top + 2);
            let issue = a.ui.borrow().selection_issues.contains(&msg.id);
            p.pill(cx, cy, 18, 18, 9, if issue {t.danger} else {t.accent}, t.wall);
            p.text(cx, cy, 18, 18, if issue {"!"} else {"\u{e73e}"},
                if issue {BOLD} else {TINY_ICON}, t.on_accent, DT_CENTER);
        }
        if let Some(name) = author {
            post::heading(&inner, m, t, msg, name, row.name_width, bounds, bg, broadcast, post);
        }
        if show_avatar {
            let ay = y + h - 34;
            if ay < bottom && ay + 34 > viewport_top {
                let fallback;
                let name = match author {
                    Some(name) => name.as_str(),
                    None if m.stream => "",
                    None => { fallback=m.author(msg); &fallback }
                };
                if msg.local_deleted {
                    p.pill(x-43,ay,34,34,17,t.field,t.wall);
                    inner.text(x-43,ay,34,34,&crate::live::initials(name),SUB,t.ink,DT_CENTER);
                } else {
                    avatar(p,a,m,msg,name,x-43,ay);
                }
            }
        }
        if let Some(label)=row.forward_label.as_ref(){
            let fy=y+TOP-1+if author.is_some(){name_height()}else{0};
            let clickable=!msg.local_deleted&&!m.stream&&!msg.protected&&!msg.restricted&&forward_accessible(m,&msg.forwarded);
            inner.text(x+PAD,fy,w-2*PAD,name_height(),label,BOLD,if clickable{t.accent}else{t.secondary},0);
            if clickable {
                if let Some(r)=visible_from([x+PAD,fy,w-2*PAD,name_height()],bottom,viewport_top){a.ui.borrow_mut().origin_hits.push((r,msg.forwarded.clone()));}
            }
        }
        if share && a.ui.borrow().selected.is_empty() && a.ui.borrow().share_allowed(msg.id) {
            post::share(p, a, t, msg.id, bounds, bottom, viewport_top);
        }
        if reply != 0 {
            let r=[x+PAD,y+TOP+header,w-2*PAD,reply-8];
            if let Some(rect)=visible_from(r,bottom,viewport_top) {
                if msg.local_deleted {
                    if let Some(reply)=msg.reply.as_ref(){archive_quote(&inner,reply,r,bg,t);}
                }else if let Some((chat,id))=quote(&inner,m,a,msg,r,bg){
                    a.ui.borrow_mut().quote_hits.push((rect,chat,id));
                }
            }
        }
        if let (Some(card),Some(box_))=(&msg.card,media){
            card.draw(&inner,box_,bg,m.stream||msg.protected);
            if !m.stream&&!msg.protected&&msg.out&&a.live_location_owns(msg.chat_id,msg.id){
                let [mx,my,mw_,_]=box_;inner.fill(mx+62,my+34,(mw_-70).max(1),24,t.base);
                inner.text(mx+62,my+34,(mw_-70).max(1),24,"Остановить геопозицию",SUB,t.accent,DT_LEFT);
            }
        }
        if let (Some(file),Some(box_))=(item,media){
            if album.is_empty(){
                let shape=if row.edge_media {MediaShape::Post}else{MediaShape::Inset};
                if row.edge_media && mw<w {
                    // Extreme portraits are fitted, never cropped or stretched.
                    // Keep the side bands outside the photo's hit rectangle.
                    inner.fill(x, box_[1], w, mh, t.base);
                }
                if file.can_have_speech(){
                    let [mx,my,mw_,mh_]=box_;let media_h=(mh_-row.speech_h).max(1);
                    let back=if bare_note{t.wall}else{bg};
                    attachment(&inner,a,msg,file,[mx,my,mw_,media_h],back,shape);
                    if note_visible&&row.speech_h>0&&speech_scope.is_some()&&crate::speech_ui::visible(msg,chat,m.stream,m.demo,m.bot){
                        if let Some(control)=row.speech_button.as_deref(){
                            let button=control.rect(mx,my+media_h,row.speech_h);
                            if let Some(hit)=visible_from(button,bottom,viewport_top){
                                a.ui.borrow_mut().speech_hits.push((hit,msg.id));
                                let standalone=bare_note&&row.transcript.is_none();
                                control.paint(if standalone{p}else{&inner},button,if standalone{t.wall}else{bg},standalone);
                            }
                            if let Some(text)=row.transcript.as_ref(){
                                text.draw(&inner,x+PAD,my+mh_,region,t.ink,bg);
                            }
                        }
                    }
                }else if !crate::bot_social::draw_effect(&inner,a,msg,box_,bg){attachment(&inner,a,msg,file,box_,bg,shape);}
            }
            else{
                for (member,r) in album.iter().zip(row.tiles_at(box_)){
                    if let Some(file)=&member.attachment{
                        if member.local_deleted {
                            clip_archive_surface(&inner,r,region,|dc|archive_attachment(&Pen{dc,..inner},a,member,file,r,bg,true));
                            local::tile_marker(&inner,t,r);
                        } else {
                            let shape=if row.edge_media&&r[2]==mw&&file.kind=="video"{MediaShape::Post}else{MediaShape::Tile};
                            attachment(&inner,a,member,file,r,bg,shape);
                        }
                        if !member.local_deleted&&a.ui.borrow().selected.contains(&member.id){
                            let issue = a.ui.borrow().selection_issues.contains(&member.id);
                            p.text(r[0]+r[2]-22,r[1]+4,18,18,if issue{"!"}else{"\u{e73e}"},
                                if issue{BOLD}else{TINY_ICON},if issue{t.danger}else{t.accent},DT_CENTER);
                        }
                    }
                }
            }
        }
        // The transcript is selectable message space, never a playback or
        // seeking target. Captions, previews and social controls follow it.
        let mh=mh+row.transcript.as_ref().map_or(0,|text|text.h);
        let article_h = row.article_h;
        let article = msg.article.as_deref().filter(|_|article_h>0&&!m.stream&&!msg.restricted);
        let above = article.is_some_and(|v| v.above);
        if let Some(v) = article {
            let preview_y = content_y + mh + gap + if above {0} else {th};
            let card = [x+PAD,preview_y,w-2*PAD,article_h];
            let action=if let Some(layout)=row.post_body.as_ref().and_then(|post|post.layout.as_ref()) {
                layout.paint(&inner,a,t,msg,card,bg);
                layout.read_rect(card)
            }else if v.rich.is_some() {
                v.paint_rich_card(&inner,t,card,bg,row.article_title_h,!msg.local_deleted);
                let h=crate::articles::Preview::READ_HEIGHT;
                [card[0],card[1]+card[3]-h,card[2].min(crate::articles::Preview::read_width()),h]
            }else{
                v.paint(&inner,a,t,card,bg,!chat.private && !msg.protected);
                card
            };
            if !msg.local_deleted {
                if let Some(hit) = visible_from(action,bottom,viewport_top) {
                    a.ui.borrow_mut().article_hits.push((hit,msg.id));
                }
            }
        }
        if let Some(layout)=&row.layout {
            let text_y=if row.caption_above{content_y}else{content_y+mh+gap+if above{article_h}else{0}};
            let text_rect=g.rect(x+PAD,text_y,tw+3,th+7);
            if msg.local_deleted{
                let r=[x+PAD,text_y,(tw+3).max(1),th+7];if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}
                clip_archive_surface(&inner,r,region,|fc|{let faded=Pen{dc:fc,..inner};SelectObject(fc,p.fonts.0[BODY]);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(&faded,text_rect,region,t.ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);});
            }else{
            SelectObject(dc,p.fonts.0[BODY]);
            let mut links=Vec::new();
            let mut spoilers=Vec::new();
            let mut covers=Vec::new();let mut dates=Vec::new();
            let phase=crate::spoiler::phase(a.active.get()&&crate::visual_system::motion_enabled(a.preferences.get().effective_motion()));
            let customs=layout.draw(&inner,text_rect,region,if service{t.secondary}else{t.ink},bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,phase);
            {
                let mut ui=a.ui.borrow_mut();
                if !m.stream&&!chat.private&&App::quick_plain(msg)&&!service&&!large_visual&&!selected{if let Some(hit)=visible_from([x+PAD,text_y,tw.max(1),th.max(1)],bottom,viewport_top){ui.quick_text_hits.push((hit,msg.id));}}
                ui.links.extend(links);
                ui.spoiler_covers.extend(covers);
                ui.date_hits.extend(dates);
                if msg.id!=0 && !msg.restricted {
                    let key=crate::rich_layout::fingerprint(&msg.format);
                    ui.spoiler_hits.extend(spoilers.into_iter().map(|(rect,disclosure)|(rect,msg.id,key,disclosure)));
                }
            }
            for (id, rect) in customs { a.custom_emoji_preview(&inner,id,rect,bg); }
            }
        }
        if large_visual{
            crate::bot_social::draw_large(&inner,a,msg,body,[x+(w-tw)/2,content_y+mh+gap+if above{article_h}else{0},tw,th],bg,t.ink,bottom);
        }
        if special_h>0{
            let r=[x+PAD,content_y+mh+gap+th+article_h,w-2*PAD,special_h];
            if msg.local_deleted{if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}clip_archive_surface(&inner,r,region,|dc|archive_social(&Pen{dc,..inner},msg,r,bg,t));}else{crate::bot_social::draw(&inner,a,t,msg,r,bottom,bg);}
        }
        let footer_bounds=[x,y,w,h-row.comment_h];
        if msg.local_deleted {
            let r=archive_footer_bounds(msg,receipt,footer_bounds,row.flow);
            if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}
            clip_archive_surface(&inner,r,region,|dc|{
                let faded=Pen{dc,..inner};
                footer(&faded,msg,time,footer_bounds,bg,receipt,a,bottom,viewport_top,row);
            });
        }else{footer(&inner,msg,time,footer_bounds,bg,receipt,a,bottom,viewport_top,row);}
        if row.comment_h > 0 {
            if let Some(source)=post::discussion(msg,album) {
                post::comments(&inner,a,m,t,source,[x,y+h-row.comment_h,w,row.comment_h],bg,bottom,viewport_top);
            }
        }
    }

    a.ui.borrow_mut().history = cache;
    rendered.publish(a,m,chat);
    let y = base - total;
    if building&&(pending_anchor||y>viewport_top){
        let cy=if pending_anchor{(viewport_top+bottom)/2}else{(y-18).clamp(viewport_top+14,(bottom-14).max(viewport_top+14))};
        states::chip(p,t,"Разметка истории…",cy,SMALL);
    }
    else if !building&&y>viewport_top{
        if let Some(date) = previous_day {
            let hit=date_chip(p,t,y-39,date,today);
            if let Some(r)=visible_from(hit,bottom,viewport_top){a.ui.borrow_mut().day_hits.push((r,date));}
        } else if chat.retry.is_none() {
            let label = if chat.loading {
                "Загрузка…"
            } else if filter && total==0 {
                "Нет совпадений"
            } else if chat.recent.is_empty() {
                "Нет сообщений"
            } else if m.demo {
                "Сегодня"
            } else {
                "Сообщения"
            };
            let cy=if total==0{(viewport_top+bottom)/2}else{y-32};
            states::chip(p,t,label,cy,SMALL);
        }
    }
    if chat.retry.is_some() {
        states::page_notice(p,t,a,chat,viewport_top);
    }
    crate::unread::draw(p,m,a,bottom);
    if a.nav.scroll.borrow().has_track(){if let Some(frame)=p.underlay{frame.remember(g.rect(g.w-geom::GUTTER,viewport_top,geom::GUTTER,bottom-viewport_top),0,t.wall);}}
    a.history_scroll_draw(p,t);
    RestoreDC(dc, saved);
    offset
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_duration_uses_a_clock_and_keeps_hours(){
        assert_eq!(playback_time(6),"0:06");
        assert_eq!(playback_time(73),"1:13");
        assert_eq!(playback_time(3_599),"59:59");
        assert_eq!(playback_time(3_600),"1:00:00");
        assert_eq!(playback_time(36_127),"10:02:07");
    }
    #[test]
    fn dates_use_local_calendar_across_leap_days_and_new_year() {
        assert_eq!(date_label((2027,1,1),(2027,1,1)), "Сегодня");
        assert_eq!(date_label((2026,12,31),(2027,1,1)), "Вчера");
        assert_eq!(date_label((2026,12,30),(2027,1,1)), "30 декабря 2026");
        assert_eq!(date_label((2024,2,29),(2024,3,1)), "Вчера");
        assert_eq!(date_label((2023,2,28),(2023,3,1)), "Вчера");
        assert_eq!(date_label((2024,2,28),(2024,3,1)), "28 февраля");
    }

    #[test]
    fn distant_messages_and_independent_posts_start_new_author_runs() {
        let a=Message{id:1,chat_id:8,sender:7,date:1700000000,..Default::default()};
        let mut b=Message{id:2,..a.clone()};
        b.date += 901;
        assert!(!same_author_series(&a,&b));
        b.date = a.date;
        b.signature = "Автор".into();
        assert!(!same_author_series(&a,&b));
        b.signature.clear();
        b.channel_post = true;
        assert!(!same_author_series(&a,&b));
        assert!(!same_author_series(&b,&a));
    }

    #[test]
    fn post_photo_and_caption_order_share_one_centered_hit_box() {
        for w in [256, 350, 590, 850] {
            for (ow, oh) in [(1180,590), (1080,1920), (400,4000)] {
                let (mw,mh) = geom::photo_size(ow,oh,w);
                let mut row = Row { w, mw, mh, edge_media:true, header:21, reply:52,
                    th:46, gap:7, ..Default::default() };
                let [x, y, width, height]=row.media_at(10,30);
                assert_eq!((x,y),(10+(w-mw)/2,30+TOP+21+52));
                assert!(x>=10 && x+width<=10+w);
                assert!((width * oh - height * ow).abs() <= ow.max(oh));
                row.caption_above=true;
                assert_eq!(row.media_at(10,30),[x,y+53,width,height]);
            }
        }
    }

    #[test]
    fn compact_counts_stay_in_their_unit_and_reclaim_short_chip_space() {
        assert_eq!(views(999), "999");
        assert_eq!(views(1_000), "1K");
        assert_eq!(views(18_305), "18,3K");
        assert_eq!(views(999_999), "999K");
        assert_eq!(views(1_000_000), "1M");
        assert!(reaction_chip(183)<reaction_chip(10_000));
    }
    #[test]
    fn author_series_never_crosses_date_sender_or_origin(){
        let a=Message{id:1,chat_id:8,sender:7,date:1700000000,..Default::default()};let mut b=a.clone();b.id=2;assert!(same_author_series(&a,&b));
        b.sender=9;assert!(!same_author_series(&a,&b));b.sender=7;b.date+=3*86400;assert!(!same_author_series(&a,&b));b.date=a.date;b.forwarded=crate::text_data::ForwardOrigin::User(11);assert!(!same_author_series(&a,&b));b.forwarded=a.forwarded.clone();b.local_deleted=true;assert!(!same_author_series(&a,&b));
    }
    #[test]
    fn archive_page_bounds_never_filter_live_history(){
        let line=|id,date,deleted|Line{data:Message{id,date,chat_id:100,local_deleted:deleted,..Default::default()},time:String::new(),body:String::new()};
        let chat=Chat{recent:vec![line(10,100,false),line(30,200,false),line(50,300,false),line(70,400,false)],..Default::default()};
        let order=|s:&crate::dev_archive::GhostSlice|merged_history_rows(&chat,s).iter().map(|l|(l.data.id,l.data.local_deleted)).collect::<Vec<_>>();
        assert_eq!(order(&Default::default()),vec![(70,false),(50,false),(30,false),(10,false)]);
        let page=crate::dev_archive::GhostSlice{lines:vec![line(20,100,true)],range:Some(((100,20),(100,20))),older:false,newer:false};
        assert_eq!(order(&page),vec![(70,false),(50,false),(30,false),(20,true),(10,false)]);
        for (older,newer) in [(true,false),(false,true),(true,true)]{
            let page=crate::dev_archive::GhostSlice{lines:vec![line(20,100,true),line(60,300,true)],range:Some(((100,20),(300,60))),older,newer};
            assert_eq!(order(&page),vec![(70,false),(60,true),(50,false),(30,false),(20,true),(10,false)]);
        }
        let empty=crate::dev_archive::GhostSlice{lines:vec![],range:Some(((100,20),(100,20))),older:true,newer:true};
        assert_eq!(order(&empty),order(&Default::default()));
    }
    #[test]
    fn mixed_album_keeps_deleted_tile_order_and_independent_hit(){
        let msg=|id,deleted,caption:&str|Message{id,chat_id:100,sender:7,date:1700000000,album_id:99,local_deleted:deleted,attachment:Some(Box::new(Attachment{kind:"photo".into(),caption:caption.into(),width:300,height:200,..Default::default()})),..Default::default()};
        let a=msg(1,false,"");let b=msg(2,true,"Подпись");let c=msg(3,false,"");
        let rows=visual_rows([(&c,"12:00",""),(&b,"12:00","Подпись"),(&a,"12:00","")]);assert_eq!(rows.len(),1);assert_eq!(rows[0].msg.id,2);assert_eq!(rows[0].members.iter().map(|m|m.id).collect::<Vec<_>>(),vec![1,2,3]);
        let mut ui=crate::interaction::State::default();ui.hits.push(Hit{id:1,rect:[0,0,300,100],media:None});ui.archive_hits.push(([100,0,100,100],2));assert!(ui.hit(150,50).is_none());assert_eq!(ui.hit(50,50).unwrap().id,1);
    }
    #[test]
    fn archived_caption_footer_cannot_cover_an_adjacent_live_tile(){
        let msg=Message{local_deleted:true,..Default::default()};
        let bottom_of_tile=250;
        let h=bottom_of_tile+5+20+TOP;
        let [x,y,w,height]=archive_footer_bounds(&msg,Some(true),[0,0,320,h],Flow::default());
        assert!(x>0 && x+w==320);
        assert!(y>=bottom_of_tile+5 && y+height==h);
        let msg=Message{reactions:vec![("🔥".into(),27,false);24],views:15_000,..msg};
        let flow=Flow::new(&msg,footer_width(&msg,None),320);
        assert_eq!(flow.extra(),64);
        let h=bottom_of_tile+flow.extra()+if flow.shared{CHIPS_H+10}else{60};
        let [_,y,_,height]=archive_footer_bounds(&msg,None,[0,0,320,h],flow);
        assert_eq!(y,bottom_of_tile+4);
        assert_eq!(y+height,h);
    }
    #[test]
    fn footer_counters_are_paint_only_and_wrap_in_narrow_bubbles(){
        let mut m=Message{out:true,edited:true,pinned:true,views:1,reactions:vec![("👍".into(),2,false)],..Default::default()};
        let width=footer_width(&m,Some(false));let room=reaction_room(&m);
        m.views=999_000_000;m.reactions[0].1=100_000;
        assert_eq!(footer_width(&m,Some(true)),width);
        assert_eq!(reaction_room(&m),room);
        assert_eq!(footer_lines(&m,Some(true),320),1);
        assert!(footer_lines(&m,Some(true),112)>1);
    }
    #[test]
    fn no_hits_under_header_or_actions() {
        assert_eq!(visible([1, 0, 50, HEAD], 400), None);
        assert_eq!(visible([1, 400, 50, 20], 400), None);
        assert_eq!(
            visible([1, 0, 50, 500], 400),
            Some([1, HEAD, 50, 400 - HEAD])
        );
    }
}
