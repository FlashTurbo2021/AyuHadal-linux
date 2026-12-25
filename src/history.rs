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

#[cfg(test)]fn visible(rect:BoxDip,bottom:i32)->Option<BoxDip>{visible_from(rect,bottom,HEAD)}
fn visible_from([x, y, w, h]: BoxDip, bottom: i32,viewport_top:i32) -> Option<BoxDip> {
    let top = y.max(viewport_top);
    let end = (y + h).min(bottom);
    (end > top && w > 0).then_some([x, top, w, end - top])
}

unsafe fn play_button(p: &Pen, [x, y, w, h]: BoxDip) {
    let d = 48.min(w).min(h);
    if d < 24 {
        return;
    }
    let left = x + (w - d) / 2;
    let top = y + (h - d) / 2;
    let r = p.g.rect(left, top, d, d);
    if RectVisible(p.dc, &r) == 0 {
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
            for row in 0..n {
                for col in 0..n {
                    let dist = ((row as f32 - mid).powi(2) + (col as f32 - mid).powi(2)).sqrt();
                    let alpha = (172.0 * (mid + 1.0 - dist).clamp(0.0, 1.0)) as u32;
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
            SelectObject(dc, old);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        DeleteObject(bmp);
    }
    p.text(left + 1, top, d, d, "\u{e768}", ICON, 0xffffff, DT_CENTER);
}

unsafe fn attachment(p: &Pen, a: &App,msg:&Message,item: &Attachment, rect: BoxDip, bg: u32,tile:bool) {
    let [x, y, w, h] = rect;
    if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 {
        return;
    }
    if !a.media_visible(msg){
        p.pill(x,y,w,h,9,0x262626,bg);
        p.text(x+4,y+h/2-22,w-8,20,"\u{e72e}",ICON,0xcacaca,DT_CENTER);
        p.text(x+4,y+h/2,w-8,22,"Показать скрытое медиа",SUB,0xe0e0e0,DT_CENTER);
        return;
    }
    a.auto_primary(msg,item);
    if item.is_audio(){a.draw_audio(p,msg,item,rect,bg);return;}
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
        let radius = 9.min(w / 2).min(h / 2);
        if !a.preferences.get().effective_thumbnails()
            || !item
                .thumb
                .as_ref()
                .is_some_and(|t| t.id != item.file.id && if tile{a.media_tile_preview(p,t,rect,radius)}else{a.preview(p,t,rect,radius)})
        {
            p.pill(x, y, w, h, radius, 0x1e1e1e, bg);
            if h >= 110 && w > 96 {
                let title = if item.kind == "video_note" {
                    "Видеосообщение"
                } else {
                    "Видео"
                };
                p.text(
                    x + 5,
                    y + h / 2 + 28,
                    w - 10,
                    20,
                    title,
                    SUB,
                    0xbdbdbd,
                    DT_CENTER,
                );
            }
        }
        play_button(p, rect);
        return;
    }
    if item.kind == "photo" {
        let preview = item.thumb.as_ref().unwrap_or(&item.file);
        let radius = 9.min(w / 2).min(h / 2);
        let drawn=if !a.preferences.get().effective_thumbnails(){false}
        else if preview.id==item.file.id{a.photo_file_preview(p,preview,rect,radius,!msg.protected&&!msg.restricted&&msg.archive_safe,tile)}
        else if tile{a.media_tile_preview(p,preview,rect,radius)}else{a.preview(p,preview,rect,radius)};
        if !drawn {
            p.pill(x, y, w, h, radius, 0x1e1e1e, bg);
            if h >= 62 && w >= 80 {
                p.text(
                    x,
                    y + h / 2 - 26,
                    w,
                    24,
                    "\u{eb9f}",
                    ICON,
                    0xbfbfbf,
                    DT_CENTER,
                );
                p.text(
                    x + 5,
                    y + h / 2 + 3,
                    w - 10,
                    20,
                    &a.file_status(&item.file),
                    SUB,
                    0xbdbdbd,
                    DT_CENTER,
                );
            }
        }
        return;
    }
    if item.kind=="document"{
        let t=crate::view::theme();let icon=44.min(h-8).max(24);let left=x+icon+10;let room=(w-icon-14).max(1);
        p.pill(x+2,y+3,icon,icon,8,t.field,bg);p.text(x+2,y+3,icon,icon,"",ICON,t.accent,DT_CENTER);
        let (detail,action,enabled)=a.document_status(msg,item);
        p.text(left,y,room,21,&item.name,NAME,t.ink,DT_LEFT);
        p.text(left,y+21,room,17,&detail,SMALL,t.secondary,DT_LEFT);
        p.pill(left,y+40,room,24,6,t.field,bg);p.text(left+6,y+40,(room-12).max(1),24,&action,SUB,if enabled{t.accent}else{t.secondary},DT_LEFT);
        return;
    }
    let inset = [x, y, h, h];
    if !a.preferences.get().effective_thumbnails()
        || !item
            .thumb
            .as_ref()
            .is_some_and(|thumb| a.preview(p, thumb, inset, 9))
    {
        let glyph = match item.kind.as_str() {
            "animation" => "\u{e768}",
            "voice" => "\u{e720}",
            "audio" => "\u{e8d6}",
            "sticker" => "\u{e899}",
            _ => "\u{e8a5}",
        };
        p.pill(x, y, h, h, 9, 0x191919, bg);
        p.text(x, y, h, h, glyph, ICON, 0xe7e7e7, DT_CENTER);
    }
    let left = x + h + 12;
    let room = w - h - 12;
    p.text(left, y + 3, room, 23, &item.name, NAME, 0xf6f6f6, 0);
    p.text(
        left,
        y + 27,
        room,
        22,
        &a.file_status(&item.file),
        SUB,
        0xcacaca,
        0,
    );
}

unsafe fn quote(p:&Pen,m:&Model,a:&App,msg:&Message,[x,y,w,h]:BoxDip,bg:u32)->Option<(i64,i64)>{
    let reply=msg.reply.as_ref()?;
    let (src,pending)=crate::quote_ui::source(a,m,msg);
    let author=src.as_ref().map(|source|m.author(source)).unwrap_or_else(||"Ответ".into());
    let color=src.as_ref().map_or(0xbcbcbc,|source|m.author_color(source));
    let snippet=src.as_ref().map(|s|crate::quote_ui::snippet(reply,s)).unwrap_or_else(||if pending{"Проверяю цитату…".into()}else{"Цитата недоступна".into()});
    let thumb=src.as_ref().filter(|s|!crate::rich::preview_sensitive(s)&&!s.attachment.as_ref().is_some_and(|a|a.spoiler)).and_then(|s|s.attachment.as_ref()?.thumb.as_ref());
    let tint = |shift: u32| (((color >> shift) & 255) * 12 + ((bg >> shift) & 255) * 88) / 100;
    let fill = tint(16) << 16 | tint(8) << 8 | tint(0);
    p.pill(x, y, w, h, 7, fill, bg);
    p.pill(x, y + 2, 3, h - 4, 1, color, fill);
    let mut left = x + 11;
    if let Some(f) = thumb.filter(|_| w>=130&&a.preferences.get().effective_thumbnails()) {
        let size = h - 10;
        if !a.preview(p, f, [left, y + 5, size, size], 5) {
            p.pill(left, y + 5, size, size, 5, 0x212121, fill);
        }
        left += size + 9;
    }
    p.text(left, y + 2, x + w - left - 6, 20, &author, BOLD, color, 0);
    p.text(
        left,
        y + 21,
        x + w - left - 6,
        20,
        if snippet.is_empty() {
            "Сообщение"
        } else {
            &snippet
        },
        SUB,
        0xe3e3e3,
        0,
    );
    src.map(|s|(s.chat_id,s.id))
}

type Day = (u16, u16, u16);
fn date_label((year, month, day): Day, now: u16) -> String {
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
    if year == now {
        format!("{day} {month}")
    } else {
        format!("{day} {month} {year}")
    }
}
unsafe fn date_chip(p: &Pen, t: &Theme, y: i32, date: Day, year: u16)->BoxDip {
    let name = date_label(date, year);
    let w = if year == date.0 { 116 } else { 150 };
    let x=Lane::new(p.g.w,p.g.side,p.g.channel_width,false).center(w);
    p.pill(x, y, w, 26, 13, 0x272727, t.wall);
    p.text(x, y, w, 26, &name, BOLD, 0xe4e4e4, DT_CENTER);
    [x,y,w,26]
}
unsafe fn avatar(p: &Pen, a: &App, m: &Model, msg: &Message, name: &str, x: i32, y: i32) {
    if a.preferences.get().effective_avatars()
        && m.author_photo(msg)
            .is_some_and(|f| a.avatar_preview(p, f, [x, y, 34, 34]))
    {
        return;
    }
    let c = m.author_color(msg);
    let tint = ((c & 0xfcfcfc) >> 2) + 0x121212;
    p.pill(x, y, 34, 34, 17, tint, 0x131313);
    p.text(
        x,
        y,
        34,
        34,
        &crate::live::initials(name),
        BOLD,
        0xffffff,
        DT_CENTER,
    );
}
fn views(count: i64) -> String {
    match count {
        1_000_000_000.. => format!("{:.1}B", (count.min(999_900_000_000)) as f64 / 1e9),
        1_000_000.. => format!("{:.1}M", count as f64 / 1e6),
        1000.. => format!("{:.1}K", count as f64 / 1e3),
        _ => count.to_string(),
    }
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
fn view_width(count:i64)->i32{(views(count).len() as i32*8).max(12)}
fn footer_slots(msg:&Message,receipt:Option<bool>)->[i32;5]{
    [if receipt.is_some(){24}else{0},if msg.failed||msg.pending{62}else{43},
     if msg.edited{65}else{0},if msg.pinned{21}else{0},if msg.views>0{75}else{0}]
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
fn reaction_chip(count:i64)->i32{if count<10{47}else if count<100{56}else{72}}
fn reaction_room(msg:&Message)->i32{
    // One wide chip + an overflow button; larger messages reveal more
    // reactions automatically. Changing counts/emoji never reflows a row.
    if msg.reactions.is_empty(){0}else{72+43+2*PAD+6}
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
) {
    let ink = if msg.out || bg > 0x383838 {
        0xc9c9c9
    } else {
        0xb1b1b1
    };
    let right=x+w-PAD;let left_bound=x+PAD;
    let room=(right-left_bound).max(1);let mut edge=right;let mut line=0;
    let mut slot=|reserve:i32|{
        let width=reserve.min(room);
        if edge<right&&edge-width<left_bound{line+=1;edge=right;}
        let r=[edge-width,y+h-28-line*20,width,20];edge-=width;r
    };
    if let Some(read)=receipt{
        let [sx,sy,sw,_]=slot(24);
        for dx in if read{&[0,6][..]}else{&[0][..]}{
            p.text(sx+(sw-17-*dx).max(0),sy,17.min(sw),20,"\u{e73e}",TINY_ICON,if read{0xb6daff}else{ink},DT_CENTER);
        }
    }
    let [sx,sy,sw,_]=slot(if msg.failed||msg.pending{62}else{43});
    p.text(sx,sy,sw,20,time,SMALL,ink,DT_RIGHT);
    if msg.edited{
        let [sx,sy,sw,_]=slot(65);
        p.text(sx,sy,(sw-3).max(1),20,"изменено",SMALL,ink,DT_RIGHT);
    }
    if msg.pinned{
        let [sx,sy,sw,_]=slot(21);
        p.text(sx,sy,sw,20,"\u{e718}",TINY_ICON,ink,DT_CENTER);
    }
    if msg.views>0{
        let [sx,sy,sw,_]=slot(75);
        let label=views(msg.views);let width=view_width(msg.views).min((sw-19).max(1));
        let lx=sx+sw-width-3;
        p.text((lx-22).max(sx),sy,19.min(sw),20,"\u{e7b3}",TINY_ICON,ink,DT_CENTER);
        p.text(lx.max(sx),sy,width,20,&label,SMALL,ink,DT_RIGHT);
    }
    let reaction_y=y+h-59-footer_extra(msg,receipt,w);
    // Reactions have their own row; timestamps/views/pins cannot cover counts.
    let edge=x+w-PAD;
    let mut left = x + PAD;
    for (i, (emoji, count, chosen)) in msg.reactions.iter().enumerate() {
        let n = msg.reactions.len() - i;
        let number=if *count>=10_000{views(i64::from(*count))}else{count.to_string()};
        let emoji_label=app.reaction_label(emoji);
        let chip = reaction_chip(i64::from(*count));
        if left + chip + if n > 1 { 43 } else { 6 } > edge {
            if !msg.local_deleted{if let Some(rect)=visible_from([left,reaction_y,(edge-left-3).max(0),25],bottom,viewport_top){
                app.ui.borrow_mut().bot_social.hits.push(crate::bot_social::Hit{rect,id:msg.id,action:crate::bot_social::Action::ReactionsMore});
            }}
            p.text(
                left,
                reaction_y,
                (edge-left-3).max(1),
                25,
                &format!("+{n}"),
                SUB,
                ink,
                0,
            );
            break;
        }
        let (fill, color) = if *chosen {
            (0xe9e9e9, 0x1a1a1a)
        } else {
            (0x191919, 0xe4e4e4)
        };
        p.pill(left, reaction_y, chip, 25, 12, fill, bg);
        if !msg.local_deleted{if let Some(rect)=visible_from([left,reaction_y,chip,25],bottom,viewport_top){
            app.ui.borrow_mut().bot_social.hits.push(crate::bot_social::Hit{rect,id:msg.id,action:crate::bot_social::Action::Reaction(emoji.clone())});
        }}
        if let Some(id)=crate::social::custom_id(emoji) {
            let rect=[left+5,reaction_y+3,19,19];
            p.text(rect[0],rect[1],rect[2],rect[3],&emoji_label,SUB,color,DT_CENTER);
            if !msg.local_deleted && !msg.restricted && !msg.protected { app.custom_emoji_preview(p,id,rect,fill); }
            p.text(left+25,reaction_y-1,chip-27,26,&number,SUB,color,DT_LEFT);
        } else {
            let rect=[left+5,reaction_y+3,19,19];
            if !crate::rich_layout::draw_emoji(p.dc,p.g.rect(rect[0],rect[1],rect[2],rect[3]),&emoji_label,p.g.dpi,color,fill){
                p.text(rect[0],rect[1],rect[2],rect[3],&emoji_label,SUB,color,DT_CENTER);
            }
            p.text(left+25,reaction_y-1,chip-27,26,&number,SUB,color,DT_LEFT);
        }
        left += chip + 5;
    }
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
    sums: Vec<Position>,plan:Option<PlanKey>,visuals:Vec<VisualIndex>,ghosts:crate::dev_archive::GhostSlice,
    anchors:std::rc::Rc<Vec<crate::nav_data::AnchorRow>>,total:i32,last_day:Option<Day>,first_unread:Option<i64>,
    previous:Option<(bool,i64)>,pending_anchor:Option<(i64,i32)>,dirty:bool,
    #[cfg(test)] plan_builds:u64,
}
#[derive(PartialEq,Eq)]struct PlanKey{compact_density:bool,archive_revision:crate::dev_archive::Projection,archive_blocked:bool,version:u64,profile:String,account:i64,chat_id:Option<i64>,chat:usize,topic:i32,scope:String,width:i32,dpi:i32,side:i32,channel:i32,stream:bool,filter:bool,private:bool,locked:bool,first:i64,last:i64,len:usize,divider:Option<i64>,older:bool,newer:bool}
#[derive(Clone,Copy)]enum LineIndex{Live(usize),Ghost(usize),Ad}
struct VisualIndex{main:LineIndex,time:LineIndex,members:Vec<LineIndex>}
impl LineIndex{fn line<'a>(self,chat:&'a Chat,ghosts:&'a crate::dev_archive::GhostSlice)->Option<&'a Line>{match self{Self::Live(i)=>chat.recent.get(i),Self::Ghost(i)=>ghosts.lines.get(i),Self::Ad=>None}}}
impl VisualIndex{fn resolve<'a>(&self,chat:&'a Chat,ghosts:&'a crate::dev_archive::GhostSlice,ad:&'a Message)->Visual<'a>{let line=self.main.line(chat,ghosts);Visual{msg:line.map_or(ad,|l|&l.data),time:self.time.line(chat,ghosts).map_or("",|l|l.time.as_str()),body:line.map_or_else(||chat.sponsored.as_ref().map_or("",|(_,s)|s.as_str()),|l|l.body.as_str()),members:self.members.iter().filter_map(|r|r.line(chat,ghosts).map(|l|&l.data)).collect()}}}
impl Cache{
 pub fn invalidate(&mut self){self.dirty=true;self.ghosts=Default::default();self.visuals.clear();}
 pub fn ghost_page_info(&self)->(Option<((i64,i64),(i64,i64))>,bool,bool){(self.ghosts.range,self.ghosts.older,self.ghosts.newer)}
 pub fn pending(&self)->bool{self.dirty||self.plan.is_some()&&self.sums.len()<self.visuals.len()}
 pub fn cancel_pending_anchor(&mut self){self.pending_anchor=None;}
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
    receipt: Option<bool>,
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
    header: i32,
    reply: i32,
    gap: i32,
    special_h:i32,
    large_visual:bool,
    service_chip:bool,
    mosaic:Option<Box<geom::Mosaic>>,
    author: Option<String>,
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
 msg.sender==o.sender&&msg.out==o.out&&msg.chat_id==o.chat_id&&crate::live::day(msg.date)==crate::live::day(o.date)&&msg.forwarded==o.forwarded&&msg.sender_tag==o.sender_tag&&!msg.restricted&&!o.restricted&&!msg.local_deleted&&!o.local_deleted&&msg.id!=0&&o.id!=0&&msg.special.as_ref().is_none_or(|s|!s.service)&&o.special.as_ref().is_none_or(|s|!s.service)&&!msg.pending&&!o.pending&&!msg.failed&&!o.failed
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
}
/// Local-only raster matching the live attachment card; no transfer, player,
/// button action, file path or reveal is constructed from a deleted message.
unsafe fn archive_attachment(p:&Pen,a:&App,msg:&Message,item:&Attachment,rect:BoxDip,bg:u32,tile:bool){
    let [x,y,w,h]=rect;let t=crate::view::theme();
    if RectVisible(p.dc,&p.g.rect(x,y,w,h))==0{return}
    if item.spoiler{p.pill(x,y,w,h,9,0x262626,bg);p.text(x+4,y+h/2-22,w-8,20,"\u{e72e}",ICON,0xcacaca,DT_CENTER);p.text(x+4,y+h/2,w-8,22,"Скрытое медиа",SUB,0xe0e0e0,DT_CENTER);return}
    let key=format!("dev-archive:{}:{}",msg.chat_id,msg.id);
    let memory=|b:BoxDip,rad:i32|->bool{if !a.preferences.get().effective_thumbnails(){return false}let mut files=a.files.borrow_mut();let area=p.g.rect(b[0],b[1],b[2],b[3]);let shape=if tile{crate::pictures::Shape::Tile(p.g.s(rad))}else{crate::pictures::Shape::Image(p.g.s(rad))};(!msg.local_preview.is_empty()&&files.pictures.paint_memory_arc(a.hwnd,p.dc,&key,&msg.local_preview,area,shape))||(!msg.local_fallback.is_empty()&&files.pictures.paint_memory_arc(a.hwnd,p.dc,&format!("{key}:thumb"),&msg.local_fallback,area,shape))};
    if item.is_sticker(){if !memory(rect,0){a.draw_sticker_fallback(p,rect,"Не сохранён",bg);}return}
    if item.is_audio(){
        p.pill(x+4,y+4,44,44,22,t.accent,bg);p.text(x+4,y+4,44,44,"\u{e768}",ICON,t.base,DT_CENTER);
        let left=x+54;let room=(w-62).max(1);p.text(left,y+1,room,18,&item.name,SUB,t.ink,DT_LEFT);
        let seek_w=(room-48).max(1);p.pill(left,y+25,seek_w,5,2,t.line,bg);
        let d=item.duration.max(0);p.text(left+seek_w+3,y+17,45,21,&format!("{}:{:02}",d/60,d%60),SMALL,t.secondary,DT_RIGHT);
        p.text(left,y+h-17,room,16,"Локальная история · без воспроизведения",SMALL,t.secondary,DT_LEFT);return
    }
    if item.kind=="document"{
        let icon=44.min(h-8).max(24);let left=x+icon+10;let room=(w-icon-14).max(1);
        p.pill(x+2,y+3,icon,icon,8,t.field,bg);p.text(x+2,y+3,icon,icon,"\u{e8a5}",ICON,t.accent,DT_CENTER);
        p.text(left,y,room,20,&item.name,NAME,t.ink,DT_LEFT);
        let size=item.file.size;let label=if size>=1048576{format!("{:.1} МиБ",size as f64/1048576.)}else if size>0{format!("{} КиБ",size.saturating_add(1023)/1024)}else{"Файл".into()};
        p.text(left,y+22,room,18,&label,SMALL,t.secondary,DT_LEFT);
        p.text(left,y+42,room,22,"Локальная история",SUB,t.soft,DT_LEFT);return
    }
    if item.viewable(){let radius=9.min(w/2).min(h/2);if !memory(rect,radius){p.pill(x,y,w,h,radius,0x1e1e1e,bg);if h>=62&&w>=80{p.text(x,y+h/2-26,w,24,"\u{eb9f}",ICON,0xbfbfbf,DT_CENTER);p.text(x+5,y+h/2+3,w-10,20,if item.is_video(){"Видео"}else{"Фото"},SUB,0xbdbdbd,DT_CENTER);}}if item.is_video(){play_button(p,rect);}return}
    let inset=[x,y,h,h];if !memory(inset,9){p.pill(x,y,h,h,9,0x191919,bg);p.text(x,y,h,h,"\u{e8a5}",ICON,0xe7e7e7,DT_CENTER);}
    let left=x+h+12;let room=(w-h-12).max(1);p.text(left,y+3,room,23,&item.name,NAME,0xf6f6f6,0);
    let size=item.file.size;let label=if size>=1024*1024{format!("{:.1} МиБ · локальная история",size as f64/1048576.)}else if size>0{format!("{} КиБ · локальная история",size.saturating_add(1023)/1024)}else{"Локальная история".into()};p.text(left,y+27,room,22,&label,SUB,0xcacaca,0);
}
unsafe fn archive_quote(p:&Pen,reply:&crate::actions::Reply,[x,y,w,h]:BoxDip,bg:u32,t:&Theme){
    p.pill(x,y,w,h,7,t.field,bg);p.pill(x,y+2,3,h-4,1,t.accent,t.field);p.text(x+11,y+2,w-18,20,if reply.name.is_empty(){"Ответ"}else{&reply.name},BOLD,t.accent,0);p.text(x+11,y+21,w-18,20,&crate::preview_privacy::orphan_quote(reply.chat,reply.sender,&reply.quote,&reply.label),SUB,0xe3e3e3,0);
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
/// A fully deleted bubble retains its original album geometry. Each member
/// has an independent local context hit, but the whole bubble is faded once.
unsafe fn draw_service_chip(p:&Pen,t:&Theme,msg:&Message,time:&str,row:&Row,[x,y,w,h]:BoxDip,region:windows_sys::Win32::Foundation::RECT,bg:u32,linked:bool){
    p.pill(x,y,w,h,(h/2).min(16),bg,t.wall);
    let time_w=46;let arrow_w=if linked{20}else{0};
    if let Some(layout)=&row.layout{let text_rect=p.g.rect(x+11,y+7,(w-time_w-arrow_w-25).max(1),row.th+4);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(p,text_rect,region,t.ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);}
    if linked{p.text(x+w-time_w-22,y,20,h,"↗",BOLD,t.accent,DT_CENTER);}
    p.text(x+w-time_w-8,y,time_w,h,time,SMALL,t.secondary,DT_RIGHT);
}
unsafe fn draw_ghost(p:&Pen,a:&App,m:&Model,t:&Theme,msg:&Message,time:&str,row:&Row,[x,y,w,h]:BoxDip,region:windows_sys::Win32::Foundation::RECT,show_avatar:bool,album:&[&Message],receipt:Option<bool>,bottom:i32,viewport_top:i32){
    let g=p.g;let sticker=msg.attachment.as_ref().is_some_and(|f|f.is_sticker());
    if row.service_chip{clip_archive_surface(p,[x,y,w,h],region,|dc|draw_service_chip(&Pen{dc,g,fonts:p.fonts,underlay:None},t,msg,time,row,[x,y,w,h],region,t.field,msg.special.as_ref().is_some_and(|s|s.target>0)));return;}
    clip_archive_surface(p,[x-if show_avatar{44}else{0},y,w+if show_avatar{44}else{0},h],region,|dc|{let inner=Pen{dc,g,fonts:p.fonts,underlay:None};let service=msg.special.as_ref().is_some_and(|s|s.service)&&msg.attachment.is_none();let bg=if service{t.field}else if msg.out{t.own}else{t.bubble};if !sticker{inner.pill(x,y,w,h,14,bg,t.wall);}else{let fw=(footer_width(msg,receipt)+2*PAD).min(w);let fh=26+footer_extra(msg,receipt,w);inner.pill(x+w-fw,y+h-fh-2,fw,fh,9,0x353535,t.wall);}
        if let Some(name)=row.author.as_ref(){inner.text(x+PAD,y+7,w-2*PAD,21,name,BOLD,m.author_color(msg),0);if show_avatar{inner.pill(x-43,y+h-34,34,34,17,t.field,t.wall);inner.text(x-43,y+h-34,34,34,&crate::live::initials(name),SUB,t.ink,DT_CENTER);}}
        if let Some(label)=row.forward_label.as_ref(){inner.text(x+PAD,y+7+if row.author.is_some(){24}else{0},w-2*PAD,21,label,BOLD,t.secondary,0);}
        if let Some(reply)=msg.reply.as_ref(){archive_quote(&inner,reply,[x+PAD,y+TOP+row.header,w-2*PAD,45],bg,t);}
        let my=y+TOP+row.header+row.reply;let media=[x+PAD,my,row.mw,row.mh];
        if let Some(card)=msg.card.as_ref(){card.draw(&inner,media,bg,false);}
        if album.is_empty(){if let Some(item)=msg.attachment.as_ref(){archive_attachment(&inner,a,msg,item,media,bg,false);}}
        else{for (member,r) in album.iter().zip(row.tiles_at(media)){if let Some(item)=member.attachment.as_ref(){archive_attachment(&inner,a,member,item,r,bg,true);}}}
        let article_h=if msg.article.is_some(){crate::articles::CARD_H}else{0};let above=msg.article.as_ref().is_some_and(|v|v.above);
        if let Some(v)=msg.article.as_ref(){archive_article(&inner,a,msg,v,[x+PAD,my+row.mh+row.gap+if above{0}else{row.th},w-2*PAD,article_h],bg,t);}
        if let Some(layout)=&row.layout{let text_y=my+row.mh+row.gap+if above{article_h}else{0};let text_rect=g.rect(x+PAD,text_y,row.tw+3,row.th+7);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(&inner,text_rect,region,if service{t.secondary}else if msg.out{0xffffff}else{t.ink},bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);}
        if row.special_h>0{archive_social(&inner,msg,[x+PAD,my+row.mh+row.gap+row.th+article_h,w-2*PAD,row.special_h],bg,t);}
        footer(&inner,msg,time,[x,y,w,h],bg,receipt,a,bottom,viewport_top);
    });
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
    let ad = Message::default();

    let mut cache = std::mem::take(&mut a.ui.borrow_mut().history);
    let origin=bottom-BOTTOM_SPACE;
    let mut anchor=chat.anchor.take();
    let deferred=a.nav.scroll.borrow().deferred_for(m);if deferred{anchor=None;cache.pending_anchor=None;}
    let (archive_revision,archive_blocked)={let r=a.resume.borrow();(r.dev_archive.projection(m.current_id().unwrap_or(0)),r.aux_blocked)};
    let key=PlanKey{compact_density:crate::visual_system::compact_density(),archive_revision,archive_blocked,version:m.history_version,profile:m.profile.clone(),account:m.me,chat_id:m.current_id(),chat:m.active,topic:chat.forum.active,scope:format!("{:?}",chat.forum.scope),width:g.w,dpi:g.dpi,side:g.side,channel:g.channel_width,stream:m.stream,filter,private:chat.private,locked:a.locked.get(),first:chat.recent.first().map_or(0,|r|r.data.id),last:chat.recent.last().map_or(0,|r|r.data.id),len:chat.recent.len(),divider:chat.divider,older:chat.has_more,newer:chat.newer};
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
    let compatible=cache.plan.as_ref().is_some_and(|old|same_scope
        &&old.width==key.width&&old.side==key.side&&old.channel==key.channel&&old.dpi==key.dpi
        &&old.compact_density==key.compact_density&&old.stream==key.stream&&old.filter==key.filter
        &&old.private==key.private&&old.locked==key.locked&&old.archive_blocked==key.archive_blocked);
    {let mut scroll=a.nav.scroll.borrow_mut();if !compatible||!scroll.overlaps_live_rows(chat){scroll.clear_partial();}}
    let anchor=anchor.or_else(||if same_scope{cache.pending_anchor}else{None});cache.sums.clear();for row in cache.rows.values_mut(){row.seen=false;}
    cache.total=0;cache.previous=None;cache.last_day=None;cache.pending_anchor=anchor;cache.anchors=Default::default();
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
        let same_older=cache.visuals.get(index+1).map(|v|v.resolve(chat,&cache.ghosts,&ad)).is_some_and(|older|same_author_series(msg,older.msg));
        let named = !service && msg.id != 0 && (!msg.out || post || chat_author) && (group || post || chat_author)&&!same_older;
        let forward_label=forward_label(m,msg);
        let avatar_gutter=!service&&msg.id!=0&&group&&!msg.out;let show_avatar=named&&avatar_gutter;
        let share = !msg.local_deleted&&!service && post
            && !msg.out
            && msg.id != 0
            && !msg.protected
            && !chat.private
            && !m.bot
            && !msg.restricted
            && a.ui.borrow().share_allowed(msg.id);
        let max_w=lane.limit(broadcast,avatar_gutter,share);
        let body_room=(max_w-2*PAD).max(1);
        let author = named.then(|| m.author(msg));
        let receipt=if msg.local_deleted{msg.local_receipt}else if !service&&!post{delivery_status(m,chat,msg).and_then(|(_,tick)|tick)}else{None};
        let extra = if receipt.is_some() { 24 } else { 0 };
        let meta=footer_width(msg,receipt);
        let article = msg.article.as_ref().filter(|_| !m.stream);
        let article_h = if article.is_some() { crate::articles::CARD_H } else { 0 };
        let special_h=if msg.local_deleted{archive_social_height(msg)}else{crate::bot_social::extra_height(msg,m.stream)};
        let large_visual=!msg.local_deleted&&!m.stream&&crate::bot_social::large(msg,body);
        let service_chip=service&&special_h==0&&article.is_none()&&msg.reply.is_none()&&forward_label.is_none()&&msg.reactions.is_empty()&&!msg.failed&&!msg.pending&&!msg.edited&&!msg.restricted;
        let linked_service=service_chip&&!m.stream&&!chat.private&&!msg.protected&&msg.special.as_ref().is_some_and(|s|s.target>0);
        let single_emoji=large_visual&&!msg.format["dice"].is_object()&&unicode_segmentation::UnicodeSegmentation::graphemes(body.trim(),true).count()==1&&msg.reply.is_none()&&msg.reactions.is_empty()&&forward_label.is_none()&&special_h==0&&article.is_none();
        let compact = max_w>=meta+2*PAD+44 && !broadcast && article.is_none() && special_h==0 && !large_visual && !named && msg.card.is_none() && forward_label.is_none()
            && msg.views == 0
            && item.is_none()
            && msg.reply.is_none()
            && msg.reactions.is_empty()
            && !msg.pinned
            && !msg.edited
            && !msg.failed;
        let mosaic=if album.is_empty(){None}else{
            let mut dims=[(0,0);10];for(i,member)in album.iter().take(10).enumerate(){if let Some(f)=member.attachment.as_ref(){dims[i]=(f.width,f.height);}}
            Some(geom::mosaic(&dims[..album.len().min(10)],body_room))
        };
        let (mw,mut mh)=if msg.card.is_some(){(body_room.min(360),68)}
        else if let Some(tiles)=&mosaic{(tiles.width,tiles.height)}
        else{match item {
            Some(media) if media.is_sticker()=>geom::photo_size(media.width,media.height,body_room.min(144)),
            Some(media) if media.viewable()=>geom::photo_size(media.width,media.height,body_room),
            Some(a) if a.kind=="document"=>(body_room.min(420),68),
            Some(_)=>(body_room.min(360),52),
            None=>(0,0),
        }};
        if !msg.local_deleted&&crate::speech_ui::visible(msg,chat,m.stream,m.demo,m.bot)&&album.is_empty(){mh+=32;}
        let special_text=msg.special.as_ref().map(|v| {
            if m.stream {return v.label.clone();}
            let mut text=v.text();
            let names=v.actors.iter().filter_map(|u|m.users.get(u)).take(8).cloned().collect::<Vec<_>>();
            if !names.is_empty(){text.push_str(" · ");text.push_str(&names.join(", "));}
            else if v.service && msg.sender!=0 {text.push_str(" · ");text.push_str(&m.author(msg));}
            text
        });
        let text=if msg.card.is_some(){""}else{special_text.as_deref().unwrap_or_else(||item.map_or(body,|media|media.caption.as_str()))};

        // Projection only changes the painted text/entity offsets, never the message.
        let projected=if !msg.local_deleted&&!msg.restricted&&!m.stream&&!crate::rich_layout::has_spoiler(&msg.format)&&!a.code_expanded(msg)&&msg.format["text"].as_str()==Some(text){
            crate::code_extras_data::collapse(&msg.format)
        }else{None};
        let text=projected.as_ref().and_then(|f|f["text"].as_str()).unwrap_or(text);
        let layout_format=projected.as_ref().unwrap_or(&msg.format);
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
            msg.reactions.is_empty(),
            meta,
            reaction_room(msg),
            article_h,
        )
            .hash(&mut hash);
        for member in album {member.id.hash(&mut hash);member.local_deleted.hash(&mut hash);if let Some(file)=&member.attachment{file.file.id.hash(&mut hash);file.width.hash(&mut hash);file.height.hash(&mut hash);}}
        special_h.hash(&mut hash);
        large_visual.hash(&mut hash);service_chip.hash(&mut hash);linked_service.hash(&mut hash);single_emoji.hash(&mut hash);
        msg.format["entities"].hash(&mut hash);
        msg.format["text"].hash(&mut hash);
        forward_label.hash(&mut hash);
        msg.local_deleted.hash(&mut hash);
        msg.protected.hash(&mut hash);
        msg.restricted.hash(&mut hash);
        let spoiler_key=crate::rich_layout::fingerprint(&msg.format);
        let revealed=if m.stream||msg.local_deleted{Default::default()}else{a.ui.borrow().revealed.get(&msg.id).filter(|(fingerprint,_)|*fingerprint==spoiler_key).map(|(_,keys)|keys.clone()).unwrap_or_default()};
        revealed.hash(&mut hash);
        crate::date_ui::cache_stamp(&msg.format).hash(&mut hash);
        crate::visual_system::text_scale().hash(&mut hash);let key = (max_w, g.dpi, hash.finish());
        let row = cache.rows.entry(msg.id).or_default();
        if row.key != Some(key) {
            new_layouts+=1;
            let text = if m.stream && crate::rich::preview_sensitive(msg) {
                "Код скрыт"
            } else {
                text
            };

            let wrap=if service_chip{max_w-76-if linked_service{20}else{0}}
            else if compact{body_room-meta-8}
            else if broadcast{body_room}
            else if item.is_some(){mw.max(216).min(body_room)}
            else{body_room}.max(1);
            SelectObject(dc, p.fonts.0[BODY]);
            let layout = (!text.is_empty() && !large_visual).then(|| {let mut layout=crate::rich_layout::Layout::new(dc,text,layout_format,g.s(wrap),g.dpi,&revealed,msg.restricted,msg.protected);if msg.local_deleted{layout.disable_raster_cache();}layout});
            let tw=if large_visual{(max_w-30).min(if single_emoji{76}else{130})}else{layout.as_ref().map_or(0,|l|((l.width*96+g.dpi-1)/g.dpi).min(wrap))};
            let th=if large_visual{if msg.format["dice"].is_object(){112}else if single_emoji{72}else{84}}else if text.is_empty() && (item.is_some()||msg.card.is_some()){0}else{layout.as_ref().map_or(20,|l|((l.height*96+g.dpi-1)/g.dpi).max(20))};
            let header=(if named{24}else{0})+(if forward_label.is_some(){22}else{0});
            let reply = if msg.reply.is_some() { 53 } else { 0 };
            let gap = if mh > 0 && (th>0||article_h>0||special_h>0){8}else{0};
            let heading_width = if let Some(name) = author.as_ref() {
                let name: Vec<u16> = name.encode_utf16().take(96).collect();
                let mut size = std::mem::zeroed();
                SelectObject(dc, p.fonts.0[BOLD]);
                if !name.is_empty() {
                    GetTextExtentPoint32W(dc, name.as_ptr(), name.len() as i32, &mut size);
                }
                g.unit(size.cx)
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
            else if compact{((tw+meta+8+2*PAD).min(max_w),th+22)}
            else{
                let content_min=if forward_label.is_some(){240}else if article.is_some()||special_h>0{310}else if msg.reply.is_some(){214}else if item.is_some_and(|f|!f.viewable()&&!f.is_sticker())||msg.card.is_some(){216}else{104};
                let min_w=content_min.max(meta+2*PAD).max(reaction_room(msg));
                let width=if broadcast&&!service{max_w}else{min_w.max(mw+2*PAD).max(tw+2*PAD+3).max(heading_width).min(max_w)};
                let tail=(if msg.reactions.is_empty(){30}else{62})+footer_extra(msg,receipt,width);
                (width,TOP+header+reply+mh+gap+th+tail+article_h+special_h)
            };

            *row = Row {
                key: Some(key),
                day: crate::live::day(msg.date),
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
                service_chip,
                mosaic:mosaic.map(Box::new),
                author,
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
        } else if previous.is_some() {
            let adjacent=!broadcast&&index.checked_sub(1).and_then(|i|cache.visuals.get(i)).and_then(|v|v.main.line(chat,&cache.ghosts)).is_some_and(|l|same_author_series(msg,&l.data));
            total += crate::visual_system::history_gap(adjacent);
        }
        let top = total + row.h;
        total = top + if first_unread == Some(msg.id)||album.iter().any(|m|Some(m.id)==first_unread){UNREAD_SPACE}else{0};
        cache.sums.push(Position {
            start,
            top,
            end: total,
            date,
            show_avatar,avatar_gutter,
            share,
            post,
            receipt,
        });
        previous = Some((msg.out, msg.sender));
        previous_day = row.day;
        if let Some((id,y))=cache.pending_anchor{if id==msg.id||album.iter().any(|m|m.id==id){offset=y+top-origin;cache.pending_anchor=None;}}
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
            receipt:_,
            ..
        } = *pos;
        let receipt=if msg.local_deleted{msg.local_receipt}else if !msg.special.as_ref().is_some_and(|s|s.service)&&!post{delivery_status(m,chat,msg).and_then(|(_,tick)|tick)}else{None};
        let item = msg.attachment.as_deref();
        let author = row.author.as_ref();
        let y = base - pos.top;
        if let Some(date) = pos.date {
            let hit=date_chip(p,t,y+h+5,date,today.wYear);
            if let Some(r)=visible_from(hit,bottom,viewport_top){a.ui.borrow_mut().day_hits.push((r,date));}
        }
        let service=msg.special.as_ref().is_some_and(|s|s.service) && item.is_none();
        let x=lane.bubble(w,service,broadcast,msg.out,avatar_gutter);
        let bounds = [x, y, w, h];
        if first_unread==Some(msg.id)||album.iter().any(|m|Some(m.id)==first_unread){
            let left=lane.center(186);
            p.pill(left, y - 30, 186, 26, 13, t.field, t.wall);
            p.text(
                left,
                y - 30,
                186,
                26,
                "Непрочитанные",
                SMALL,
                t.ink,
                DT_CENTER,
            );
        }

        let Some(rect) = visible_from(bounds,bottom,viewport_top) else {
            continue;
        };
        let all_deleted=msg.local_deleted&&album.iter().all(|member|member.local_deleted);
        let media_y = y + TOP + header + reply;
        let media=(item.is_some()||msg.card.is_some()).then_some([x+PAD,media_y,mw,mh]);
        if let (Some(file),Some(media))=(item,media){if let Some([x,y,w,h])=visible_from(media,bottom,viewport_top){a.files.borrow_mut().track_file(file.file.id,g.rect(x,y,w,h));}}
        if all_deleted{
            if let Some(frame)=p.underlay{frame.remember(g.rect(x-if show_avatar{44}else{0},y,w+if show_avatar{44}else{0},h),0,t.wall);}
            let mut ui=a.ui.borrow_mut();
            if let Some(box_)=media{for (member,r) in album.iter().zip(row.tiles_at(box_)){if let Some(r)=visible_from(r,bottom,viewport_top){ui.archive_hits.push((r,member.id));}}}
            ui.archive_hits.push((rect,msg.id));drop(ui);draw_ghost(p,a,m,t,msg,time,row,bounds,region,show_avatar,album,receipt,bottom,viewport_top);continue
        }
        if msg.id != 0 && !msg.local_deleted {
            chat.visible.set(Some((msg.id,y)));a.unread_visible(msg.chat_id,chat.forum.active,msg.id,m.stream);
        }else if let Some(live)=album.iter().rev().find(|member|!member.local_deleted){chat.visible.set(Some((live.id,y)));a.unread_visible(live.chat_id,chat.forum.active,live.id,m.stream);}
        let selected = if msg.id != 0 {
            let mut ui = a.ui.borrow_mut();
            if !album.is_empty(){
                if let Some(box_)=media{
                    for (member,r) in album.iter().zip(row.tiles_at(box_)){
                        if let Some(r)=visible_from(r,bottom,viewport_top){if member.local_deleted{ui.archive_hits.push((r,member.id));}else{ui.hits.push(Hit{id:member.id,rect:r,media:Some(r)});}}
                    }
                }
            }
            if !msg.local_deleted{ui.hits.push(Hit {
                id: msg.id,rect,
                media: if album.is_empty(){media.and_then(|r| visible_from(r,bottom,viewport_top))}else{None},
            });}
            !msg.local_deleted&&ui.selected.contains(&msg.id)
        } else {
            false
        };
        let bg = if selected || (msg.id != 0 && msg.id == chat.highlight) {
            0x505050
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
        let bare_sticker=item.is_some_and(|f|f.is_sticker()) && !selected && !msg.restricted;
        if !bare_sticker {p.pill(x, y, w, h, 14, bg, t.wall);}
        else {if let Some(frame)=p.underlay{frame.remember(g.rect(x,y,w,h),0,bg);}let fw=(footer_width(msg,receipt)+2*PAD).min(w);let fh=26+footer_extra(msg,receipt,w);p.pill(x+w-fw,y+h-fh-2,fw,fh,9,0x353535,t.wall);}
        if selected {
            let cx = if msg.out { x - 24 } else { x + w + 6 };
            let cy = (y + h - 23).min(bottom - 21).max(viewport_top + 2);
            p.pill(cx, cy, 18, 18, 9, t.accent, t.wall);
            p.text(cx, cy, 18, 18, "\u{e73e}", TINY_ICON, t.base, DT_CENTER);
        }
        if let Some(name) = author {
            let badge = if post {
                "канал"
            } else if Model::author_is_chat(msg) {
                "от имени чата"
            } else {
                msg.sender_tag.as_str()
            };
            let label = (if badge.is_empty() {
                0
            } else if post {
                54
            } else if Model::author_is_chat(msg) {
                110
            } else {
                84
            }).min((w-2*PAD).max(0)/3);
            let color = m.author_color(msg);
            inner.text(x + PAD, y + 7, (w - 2*PAD - label).max(1), 21, name, BOLD, color, 0);
            if label > 0 {
                inner.text(
                    x + w - label - PAD,
                    y + 7,
                    label,
                    21,
                    badge,
                    SMALL,
                    t.secondary,
                    DT_RIGHT,
                );
            }
            if show_avatar {
                if let Some(frame)=p.underlay{frame.remember(g.rect(x-43,y+h-34,34,34),0,t.wall);}
                if msg.local_deleted{inner.pill(x-43,y+h-34,34,34,17,t.field,t.wall);inner.text(x-43,y+h-34,34,34,&crate::live::initials(name),SUB,t.ink,DT_CENTER);}else{avatar(p,a,m,msg,name,x-43,y+h-34);}
            }
        }
        if let Some(label)=row.forward_label.as_ref(){
            let fy=y+7+if author.is_some(){24}else{0};
            let clickable=!msg.local_deleted&&!m.stream&&!msg.protected&&!msg.restricted&&forward_accessible(m,&msg.forwarded);
            inner.text(x+PAD,fy,w-2*PAD,21,label,BOLD,if clickable{0x83c5ff}else{t.secondary},0);
            if clickable {
                if let Some(r)=visible_from([x+PAD,fy,w-2*PAD,21],bottom,viewport_top){a.ui.borrow_mut().origin_hits.push((r,msg.forwarded.clone()));}
            }
        }
        if share && !selected {
            let sx = x + w + 8;
            let sy = y + h - 34;
            p.pill(sx, sy, 32, 32, 16, 0x353535, t.wall);
            p.text(sx, sy, 32, 32, "\u{e72a}", ICON, 0xf2f2f2, DT_CENTER);
            if let Some(button) = visible_from([sx, sy, 32, 32],bottom,viewport_top) {
                a.ui.borrow_mut().shares.push((msg.id, button));
            }
        }
        if reply != 0 {
            let r=[x+PAD,y+TOP+header,w-2*PAD,45];
            if msg.local_deleted{if let Some(reply)=msg.reply.as_ref(){archive_quote(&inner,reply,r,bg,t);}}else if let Some((chat,id))=quote(&inner,m,a,msg,r,bg){
                if let Some(rect)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().quote_hits.push((rect,chat,id));}
            }
        }
        if let (Some(card),Some(box_))=(&msg.card,media){
            card.draw(&inner,box_,bg,m.stream||msg.protected);
            if !m.stream&&!msg.protected&&msg.out&&a.live_location_owns(msg.chat_id,msg.id){
                let [mx,my,mw_,_]=box_;inner.fill(mx+62,my+34,(mw_-70).max(1),24,t.field);
                inner.text(mx+62,my+34,(mw_-70).max(1),24,"Остановить геопозицию",SUB,t.accent,DT_LEFT);
            }
        }
        if let (Some(file),Some(box_))=(item,media){
            if album.is_empty(){
                if crate::speech_ui::visible(msg,chat,m.stream,m.demo,m.bot){
                    let [mx,my,mw_,mh_]=box_;let media_h=(mh_-32).max(1);
                    attachment(&inner,a,msg,file,[mx,my,mw_,media_h],bg,false);
                    a.speech_draw(&inner,msg,[mx,my+media_h,mw_,32],bg);
                    if let Some(hit)=visible_from([mx,my+media_h,mw_,32],bottom,viewport_top){a.ui.borrow_mut().speech_hits.push((hit,msg.id));}
                }else if !crate::bot_social::draw_effect(&inner,a,msg,box_,bg){attachment(&inner,a,msg,file,box_,bg,false);}
            }
            else{
                for (member,r) in album.iter().zip(row.tiles_at(box_)){
                    if let Some(file)=&member.attachment{
                        if member.local_deleted{clip_archive_surface(&inner,r,region,|dc|{let p=Pen{dc,..inner};archive_attachment(&p,a,member,file,r,bg,true);});}else{attachment(&inner,a,member,file,r,bg,true);}
                        if !member.local_deleted&&a.ui.borrow().selected.contains(&member.id){
                            p.text(r[0]+r[2]-22,r[1]+4,18,18,"\u{e73e}",TINY_ICON,t.accent,DT_CENTER);
                        }
                    }
                }
            }
        }
        let article = msg.article.as_ref().filter(|_| !m.stream);
        let article_h = if article.is_some() { crate::articles::CARD_H } else { 0 };
        let above = article.is_some_and(|v| v.above);
        if let Some(v) = article {
            let preview_y = media_y + mh + gap + if above {0} else {th};
            let card = [x+PAD,preview_y,w-2*PAD,article_h];
            v.paint(&inner,a,t,card,bg,!chat.private && !msg.protected);
            if let Some(hit) = visible_from(card,bottom,viewport_top) {
                a.ui.borrow_mut().article_hits.push((hit,msg.id));
            }
        }
        if let Some(layout)=&row.layout {
            let text_y=media_y+mh+gap+if above{article_h}else{0};
            let text_rect=g.rect(x+PAD,text_y,tw+3,th+7);
            if msg.local_deleted{
                let r=[x+PAD,text_y,(tw+3).max(1),th+7];if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}
                clip_archive_surface(&inner,r,region,|fc|{let faded=Pen{dc:fc,..inner};SelectObject(fc,p.fonts.0[BODY]);let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];let _=layout.draw(&faded,text_rect,region,if msg.out{0xffffff}else{t.ink},bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,0);});
            }else{
            SelectObject(dc,p.fonts.0[BODY]);
            let mut links=Vec::new();
            let mut spoilers=Vec::new();
            let mut covers=Vec::new();let mut dates=Vec::new();
            let phase=crate::spoiler::phase(a.active.get()&&crate::visual_system::motion_enabled(a.preferences.get().effective_motion()));
            let customs=layout.draw(&inner,text_rect,region,if service{t.secondary}else if msg.out{0xffffff}else{t.ink},bg,&mut links,&mut spoilers,&mut covers,&mut dates,msg.id as u64,phase);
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
            crate::bot_social::draw_large(&inner,a,msg,body,[x+(w-tw)/2,media_y+mh+gap+if above{article_h}else{0},tw,th],bg,t.ink,bottom);
        }
        if special_h>0{
            let r=[x+PAD,media_y+mh+gap+th+article_h,w-2*PAD,special_h];
            if msg.local_deleted{if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}clip_archive_surface(&inner,r,region,|dc|archive_social(&Pen{dc,..inner},msg,r,bg,t));}else{crate::bot_social::draw(&inner,a,t,msg,r,bottom,bg);}
        }
        if msg.local_deleted{let footer_h=(if msg.reactions.is_empty(){38}else{66})+footer_extra(msg,receipt,w);let r=[x,y+h-footer_h,w,footer_h];if let Some(r)=visible_from(r,bottom,viewport_top){a.ui.borrow_mut().archive_hits.push((r,msg.id));}clip_archive_surface(&inner,r,region,|dc|{let faded=Pen{dc,..inner};footer(&faded,msg,time,bounds,bg,receipt,a,bottom,viewport_top);});}else{footer(&inner,msg,time,bounds,bg,receipt,a,bottom,viewport_top);}
    }

    a.ui.borrow_mut().history = cache;
    a.reaction_rendered(m,chat);
    let y = base - total;
    if building&&(pending_anchor||y>viewport_top){let cy=if pending_anchor{(viewport_top+bottom)/2}else{(y-30).clamp(viewport_top,bottom-26)};let x=g.side+(g.w-g.side-184)/2;p.pill(x,cy,184,26,13,t.field,t.wall);p.text(x,cy,184,26,"Разметка истории…",SMALL,t.secondary,DT_CENTER);}
    else if !building&&y>viewport_top{
        if let Some(date) = previous_day {
            let hit=date_chip(p,t,y-39,date,today.wYear);
            if let Some(r)=visible_from(hit,bottom,viewport_top){a.ui.borrow_mut().day_hits.push((r,date));}
        } else {
            let x = g.side + (g.w - g.side - 120) / 2;
            p.pill(x, y - 46, 120, 26, 13, t.field, t.wall);
            let label = if m.demo {
                "Сегодня"
            } else if chat.retry.is_some() && !chat.loading {
                "Ошибка"
            } else if chat.loading {
                "Загрузка…"
            } else if filter {
                "Нет совпадений"
            } else if chat.recent.is_empty() {
                "Нет сообщений"
            } else {
                "Сообщения"
            };
            p.text(x, y - 46, 120, 25, label, SMALL, t.secondary, DT_CENTER);
        }
    }
    if chat.retry.is_some() {
        let [x,y,w,h]=crate::composer_geometry::retry_rect(g.w,g.side,viewport_top);
        p.pill(x,y,w,h,14,t.field,t.wall);
        let label=format!("Ошибка истории · Повторить ({})",a.shortcut_label(crate::hotkey_data::Action::Refresh));
        p.text(
            x,
            y,
            w,
            h,
            if chat.loading {
                "Загрузка…"
            } else {
                &label
            },
            SUB,
            t.ink,
            DT_CENTER,
        );
    }
    crate::unread::draw(p,m,a,bottom);
    if a.nav.scroll.borrow().has_track(){if let Some(frame)=p.underlay{frame.remember(g.rect(g.w-18,viewport_top,18,bottom-viewport_top),0,t.wall);}}
    a.history_scroll_draw(p,t);
    RestoreDC(dc, saved);
    offset
}

#[cfg(test)]
mod tests {
    use super::*;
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
