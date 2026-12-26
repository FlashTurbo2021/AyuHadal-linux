//! Channel-specific native profile. Server data and permissions are authoritative;
//! the single layout is also used for hit testing, scrolling and accessibility.
use super::*;

pub(super) const CHANNEL_MEDIA:[(&str,&str);7]=[
    ("searchMessagesFilterPhoto","Фотографии"),("searchMessagesFilterVideo","Видео"),
    ("searchMessagesFilterDocument","Файлы"),("searchMessagesFilterUrl","Ссылки"),
    ("searchMessagesFilterPoll","Опросы"),("searchMessagesFilterVoiceNote","Голосовые"),
    ("searchMessagesFilterAnimation","GIF"),
];

pub(super) fn is_channel_profile(s:&State)->bool {
    matches!(s.page,Some(Page::Chat(_)))&&s.chat["type"]["is_channel"]==true
}
pub(super) fn channel_member(status:&Value)->bool{
    match status["@type"].as_str(){
        Some("chatMemberStatusCreator"|"chatMemberStatusRestricted")=>status["is_member"]==true,
        Some("chatMemberStatusAdministrator"|"chatMemberStatusMember")=>true,
        _=>false,
    }
}
pub(super) fn channel_admin(status:&Value)->bool{
    channel_member(status)&&matches!(status["@type"].as_str(),Some("chatMemberStatusCreator"|"chatMemberStatusAdministrator"))
}
fn known_count(v:&Value)->Option<i64>{v.as_i64().filter(|n|*n>=0)}
fn stars(v:&Value)->Option<String>{
    let value=v["star_count"].as_i64()?;
    let nano=v["nanostar_count"].as_i64().unwrap_or(0);
    if value<0||!(0..1_000_000_000).contains(&nano){return None}
    if nano==0{Some(format!("★ {value}"))}else{Some(format!("★ {value}.{}",format!("{nano:09}").trim_end_matches('0')))}
}
fn public_link(s:&State)->Option<String>{
    let raw=s.group_meta["usernames"]["active_usernames"][0].as_str()?;
    (!raw.is_empty()&&raw.len()<=64&&raw.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_')).then(||format!("https://t.me/{raw}"))
}
fn channel_tiles(s:&State)->Vec<Row>{
    let id=number(&s.chat["id"]);let mut r=Vec::with_capacity(4);
    if s.chat["notification_settings"].is_object()&&(s.chat["notification_settings"]["use_default_mute_for"]!=true||s.scope.is_object()){
        let muted=effective_mute(&s.chat["notification_settings"],&s.scope);
        r.push(row("Звук",if muted{"Выключен"}else{"Включён"},Action::Mute));
    }
    let linked=number(&s.group["linked_chat_id"]);
    if linked!=0{r.push(row("Обсуждение","",Action::ChannelDiscussion(linked)));}
    
    if channel_admin(&s.group_meta["status"])&&r.len()<3{r.push(row("Управление","",Action::ChannelManage(id)));}
    r.push(row("Ещё","",Action::ChannelMore(id)));r
}
pub(super) fn channel_more(s:&State)->Vec<Row>{
    let id=number(&s.chat["id"]);let mut r=vec![row("Поиск по каналу","",Action::Search),row("Истории","",Action::Stories(id)),row("Закреплённые сообщения","",Action::List(id,"searchMessagesFilterPinned"))];
    if let Some(link)=public_link(s){r.push(row("QR-код канала","",Action::ChannelQr(link)));}
    if s.chat["notification_settings"].is_object(){
        r.push(row("Звук уведомлений","",Action::Sound(SoundTarget::Chat(id,false))));
        r.push(row("Звук историй","",Action::Sound(SoundTarget::Chat(id,true))));
        if s.chat["notification_settings"]["use_default_mute_for"]==false{r.push(row("Уведомления как в аккаунте","",Action::MuteDefault));}
    }
    let is_pinned=s.chat["positions"].as_array().into_iter().flatten().any(|p|p["is_pinned"]==true);
    r.push(row(if is_pinned{"Закрепление в папках…"}else{"Закрепить чат"},"",Action::Pin));
    r.push(row("Локальная метка","",Action::LocalLabel(id)));r.push(row("Локальная заметка","",Action::LocalNote(id)));
    if !channel_admin(&s.group_meta["status"]){
        r.push(row(if s.chat["block_list"]["@type"]=="blockListMain"{"Разблокировать отправителя"}else{"Заблокировать отправителя"},"",Action::BlockChat(id)));
    }else{r.push(row("Управление каналом","",Action::ChannelManage(id)));}
    r
}
pub(super) fn channel_rows(s:&State)->Vec<Row>{
    let id=number(&s.chat["id"]);let role=&s.group_meta["status"];let admin=channel_admin(role);
    let mut r=Vec::with_capacity(16);
    if let Some(link)=public_link(s){r.push(row(link.strip_prefix("https://").unwrap_or(&link),"Ссылка · нажать для копирования",Action::ChannelCopy(link.clone())));}
    if let Some(bio)=s.group["description"].as_str().filter(|x|!x.is_empty()){r.push(row("Описание",bio,Action::Detail(bio.to_owned())));}
    r.push(row("Открыть канал","",Action::ChannelOpen(id)));
    if let Some(counts)=s.context["channel_counts"].as_array().filter(|a|a.len()==CHANNEL_MEDIA.len()){
        for ((filter,label),count) in CHANNEL_MEDIA.iter().zip(counts){
            match known_count(count){Some(0)=>{},Some(n)=>r.push(row(*label,n.to_string(),Action::List(id,filter))),None=>r.push(row(*label,"",Action::List(id,filter)))}
        }
    }else{
        // Counts may be unavailable; the actual search routes remain useful.
        r.push(row("Фото и видео","",Action::List(id,"searchMessagesFilterPhotoAndVideo")));
        for (f,l) in CHANNEL_MEDIA.iter().skip(2){r.push(row(*l,"",Action::List(id,f)));}
    }
    if admin{
        if s.group["can_get_members"]==true{r.push(row("Подписчики",known_count(&s.group["member_count"]).map(|n|n.to_string()).unwrap_or_default(),Action::Members(id)));}
        if let Some(n)=known_count(&s.group["administrator_count"]){r.push(row("Администраторы",n.to_string(),Action::Admins(id)));}
        if s.group["can_get_star_revenue_statistics"]==true{
            if let Some(value)=stars(&s.context["channel_stars"]){r.push(row("Баланс",value,Action::None));}
        }
        // Real admin workflows re-fetch membership before any mutation.
        r.push(row("Настройки канала","",Action::ChannelManage(id)));
    }
    if channel_member(role){r.push(row("Покинуть канал","",Action::ChannelLeave(id)));}
    else if role["@type"]=="chatMemberStatusLeft"&&public_link(s).is_some(){r.push(row("Подписаться","",Action::ChannelJoin(id)));}
    if !admin&&s.chat["can_be_reported"]==true{r.push(row("Пожаловаться","",Action::Report(id)));}
    r
}
/// QR modules and the four-module quiet zone use raw device pixels. Theme
/// remapping is for UI surfaces and cannot be applied to scanner contrast.
fn qr_grid(g:Geo,[x,y,w,h]:[i32;4],size:i32)->(RECT,i32){
    let area=g.rect(x+32,y+60,w-64,h-136);
    let step=((area.right-area.left).min(area.bottom-area.top)/(size+8)).max(1);
    let extent=step*(size+8);
    let left=area.left+(area.right-area.left-extent)/2;
    let top=area.top+(area.bottom-area.top-extent)/2;
    (RECT{left,top,right:left+extent,bottom:top+extent},step)
}

pub(super) unsafe fn draw_channel_qr(p:&Pen,s:&State,area:[i32;4]){
    let t=view::theme();
    let [x,y,w,h]=area;
    let Some(qr)=s.qr.as_ref()else{
        p.text(x+20,y+60,w-40,h-136,"QR-код недоступен",NAME,t.secondary,DT_CENTER);
        return
    };
    let (frame,unit)=qr_grid(p.g,area,qr.size);
    let brush=GetStockObject(DC_BRUSH);
    let previous=SetDCBrushColor(p.dc,0xffffff);
    FillRect(p.dc,&frame,brush);
    SetDCBrushColor(p.dc,0);
    for row in 0..qr.size{
        let mut start=0;
        while start<qr.size{
            if !qr.dark(start,row){start+=1;continue}
            let mut end=start+1;
            while end<qr.size&&qr.dark(end,row){end+=1}
            let top=frame.top+(row+4)*unit;
            FillRect(p.dc,&RECT{left:frame.left+(start+4)*unit,top,
                right:frame.left+(end+4)*unit,bottom:top+unit},brush);
            start=end;
        }
    }
    SetDCBrushColor(p.dc,previous);
    let [l,top,rw,rh]=qr_copy_rect(area);
    let hot=s.button([l,top,rw,rh]);
    p.pill(l,top,rw,rh,rh/2,if hot{t.picked}else{t.accent},t.base);
    p.text(l+12,top,rw-24,rh,"Копировать ссылку",BOLD,if hot{t.accent}else{t.on_accent},DT_CENTER);
}
pub(super) fn qr_copy_rect([x,y,w,h]:[i32;4])->[i32;4]{[x+20,y+h-64,w-40,48]}

pub(super) struct ChannelItem{
    pub key:&'static str,
    pub row:Row,
    pub rect:[i32;4],
}
pub(super) struct ChannelPanel{
    pub area:[i32;4],
    pub columns:usize,
    pub tiles:usize,
    pub scroll:usize,
    pub visible:usize,
    pub total:usize,
    pub items:Vec<ChannelItem>,
    list_top:i32,
    row_height:i32,
    avatar:i32,
}

fn channel_key(action:&Action,tile:bool)->&'static str{
    match action{
        Action::Mute=>"sound",
        Action::ChannelDiscussion(_)=>"discussion",
        Action::ChannelManage(_) if tile=>"manage",
        Action::ChannelMore(_)=>"more",
        Action::ChannelCopy(_)=>"link",
        Action::ChannelQr(_)=>"qr",
        Action::Detail(_)=>"about",
        Action::ChannelOpen(_)=>"open",
        Action::List(_,filter)=>filter,
        Action::Admins(_)=>"admins",
        Action::Members(_)=>"members",
        Action::ChannelManage(_)=>"settings",
        Action::ChannelLeave(_)=>"leave",
        Action::ChannelJoin(_)=>"join",
        Action::Report(_)=>"report",
        _=>"balance",
    }
}

impl ChannelPanel{
    pub fn new(g:Geo,s:&State,fonts:&Fonts)->Self{
        let tiles=channel_tiles(s);
        let rows=channel_rows(s);
        let total=rows.len();
        let tile_count=tiles.len();
        let width=(g.w-40).clamp(280,480);
        let usable=width-32;
        let gap=8;
        let one=(usable-gap*(tile_count as i32-1))/tile_count as i32;
        let widths=s.tile_widths.get();
        let font_key=(g.dpi,crate::visual_system::text_scale(),fonts.0[BOLD] as usize);
        let labels=match widths{
            Some((key,widths)) if key==font_key=>widths,
            _=>{
                // Warm the four constant labels once per active native font.
                let widths=unsafe{
                    let dc=CreateCompatibleDC(null_mut());
                    if dc.is_null(){[i32::MAX;4]}else{
                        let p=Pen{dc,g,fonts,underlay:None};
                        let widths=["Звук","Обсуждение","Управление","Ещё"].map(|v|p.label_width(v,BOLD,24));
                        DeleteDC(dc);
                        widths
                    }
                };
                s.tile_widths.set(Some((font_key,widths)));
                widths
            }
        };
        let single=tiles.iter().all(|tile|{
            let index=match tile.action{Action::Mute=>0,Action::ChannelDiscussion(_)=>1,Action::ChannelManage(_)=>2,_=>3};
            labels[index]>0&&labels[index]<=one-16
        });
        let columns=if single{tile_count}else{tile_count.min(2)};
        let lines=tile_count.div_ceil(columns);
        let avatar=48;
        let tile_top=if s.note.is_empty(){72}else{96};
        let tile_height=if lines>1{36}else{52};
        let list_top=tile_top+lines as i32*(tile_height+gap)-gap+8;
        let row_height=profile_row();
        let height=(list_top+16+row_height*total as i32).min(g.h-32);
        let area=[(g.w-width)/2,(g.h-height)/2,width,height];
        let [x,y,w,h]=area;
        let visible=((h-list_top-12)/row_height).max(1)as usize;
        let scroll=s.scroll.min(total.saturating_sub(visible));
        let mut items=Vec::with_capacity(tile_count+visible+1);
        for (i,row) in tiles.into_iter().enumerate(){
            let line=i/columns;
            let col=(i%columns)as i32;
            let count=(tile_count-line*columns).min(columns)as i32;
            let left=x+16+(usable+gap)*col/count;
            let right=x+16+(usable+gap)*(col+1)/count-gap;
            let rect=[left,y+tile_top+line as i32*(tile_height+gap),right-left,tile_height];
            items.push(ChannelItem{key:channel_key(&row.action,true),row,rect});
        }
        for (i,r) in rows.into_iter().skip(scroll).take(visible).enumerate(){
            let top=y+list_top+i as i32*row_height;
            let key=channel_key(&r.action,false);
            if let Action::ChannelCopy(link)=&r.action{
                let qr=row("QR-код","",Action::ChannelQr(link.clone()));
                items.push(ChannelItem{key,row:r,rect:[x+16,top,w-92,row_height]});
                items.push(ChannelItem{key:"qr",row:qr,rect:[x+w-72,top,56,row_height]});
            }else{
                items.push(ChannelItem{key,row:r,rect:[x+16,top,w-32,row_height]});
            }
        }
        Self{area,columns,tiles:tile_count,scroll,visible,total,items,list_top,row_height,avatar}
    }
}

fn section(a:&Action)->u8{match a{
    Action::ChannelCopy(_)|Action::Detail(_)|Action::ChannelOpen(_)|Action::ChannelQr(_)=>0,
    Action::List(..)=>1,
    Action::ChannelManage(_)|Action::Admins(_)|Action::Members(_)|Action::None=>2,
    _=>3,
}}
fn glyph(a:&Action)->&'static str{match a{
    Action::Mute=>"\u{e767}",Action::ChannelDiscussion(_)=>"\u{e8bd}",Action::ChannelManage(_)=>"\u{e713}",Action::ChannelMore(_)=>"\u{e712}",
    Action::Stories(_)=>"\u{e8b1}",Action::ChannelCopy(_)=>"\u{e71b}",Action::ChannelQr(_)=>"\u{ed14}",Action::ChannelOpen(_)=>"\u{e8a7}",Action::ChannelLeave(_)=>"\u{e8ac}",
    Action::ChannelJoin(_)=>"\u{e710}",Action::Report(_)=>"\u{e783}",Action::Admins(_)=>"\u{e72e}",Action::Members(_)=>"\u{e716}",
    Action::List(_,"searchMessagesFilterPhoto")=>"\u{eb9f}",Action::List(_,"searchMessagesFilterVideo")=>"\u{e714}",
    Action::List(_,"searchMessagesFilterVoiceNote")=>"\u{e720}",Action::List(_,"searchMessagesFilterPoll")=>"\u{e9d9}",
    Action::None=>"★",Action::Detail(_)=>"\u{e946}",_=>row_glyph(a),
}}
impl App{
    pub(super) unsafe fn draw_channel_profile(&self,p:&Pen,s:&State,panel:&ChannelPanel){
        let t=view::theme();
        let [x,y,w,_]=panel.area;
        let title=s.chat["title"].as_str().unwrap_or("Канал");
        let d=panel.avatar;
        let pic=profile_photo(x,y,s);
        p.pill(pic[0],pic[1],d,d,d/2,t.picked,t.base);
        if !self.preferences.get().effective_avatars()||!media::avatar(&s.chat["photo"]).is_some_and(|f|self.avatar_preview(p,&f,pic)){
            p.text(pic[0],pic[1],d,d,&live::initials(title),NAME,t.accent,DT_CENTER);
        }
        let tx=pic[0]+60;
        let tw=x+w-56-tx;
        p.text(tx,y+10,tw,26,title,NAME,t.ink,0);
        let count=known_count(&s.group["member_count"]).or_else(||known_count(&s.group_meta["member_count"]));
        let role=&s.group_meta["status"];
        let label=if role["@type"]=="chatMemberStatusCreator"&&channel_member(role){" · Владелец"}else if channel_admin(role){" · Администратор"}else{""};
        let sub=count.map(|n|{let noun=if n%100>=11&&n%100<=14{"подписчиков"}else{match n%10{1=>"подписчик",2..=4=>"подписчика",_=>"подписчиков"}};format!("{n} {noun}{label}")}).unwrap_or_else(||format!("Канал{label}"));
        p.text(tx,y+36,tw,22,&sub,SMALL,t.secondary,0);
        if !s.note.is_empty(){p.text(x+16,y+64,w-32,24,&s.note,SMALL,t.secondary,DT_CENTER);}
        let mut previous=None;
        for (i,item) in panel.items.iter().enumerate(){
            let [l,top,rw,rh]=item.rect;
            let r=&item.row;
            let hot=!s.pending&&!matches!(r.action,Action::None)&&s.button(item.rect);
            if i<panel.tiles{
                let icon=if matches!(r.action,Action::Mute)&&r.detail=="Выключен"{"\u{e74f}"}else{glyph(&r.action)};
                p.pill(l,top,rw,rh,16,if hot{t.picked}else{t.field},t.base);
                if rh==36{
                    let span=p.label_width(&r.name,BOLD,rh)+32;
                    let begin=l+(rw-span)/2;
                    p.text(begin,top,24,rh,icon,ICON,t.accent,DT_CENTER);
                    p.text(begin+32,top,l+rw-begin-36,rh,&r.name,BOLD,t.ink,0);
                }else{
                    p.text(l,top+3,rw,22,icon,ICON,t.accent,DT_CENTER);
                    p.text(l+6,top+25,rw-12,24,&r.name,BOLD,t.ink,DT_CENTER);
                }
                continue
            }
            if matches!(r.action,Action::ChannelQr(_)){
                p.pill(l+6,top+(rh-36)/2,44,36,16,if hot{t.picked}else{t.field},t.base);
                p.text(l,top,rw,rh,"QR",BOLD,t.accent,DT_CENTER);
                continue
            }
            let group=section(&r.action);
            if previous.is_some_and(|v|v!=group){p.fill(x+24,top,w-48,1,t.line);}
            previous=Some(group);
            if hot{p.pill(l,top,rw,rh,14,t.hover,t.base);}
            let destructive=matches!(r.action,Action::Report(_)|Action::ChannelLeave(_));
            let ink=if destructive{t.danger}else if matches!(r.action,Action::ChannelCopy(_)|Action::ChannelOpen(_)|Action::ChannelJoin(_)){t.accent}else{t.ink};
            p.text(l+4,top,32,rh,glyph(&r.action),ICON,if destructive{ink}else{t.secondary},DT_CENTER);
            if matches!(r.action,Action::ChannelCopy(_)|Action::Detail(_)){
                p.text(l+44,top+1,rw-76,rh/2,&r.name,BOLD,ink,0);
                p.text(l+44,top+rh/2,rw-64,rh/2-1,&r.detail,SMALL,t.secondary,0);
            }else{
                let detail=if r.detail.is_empty(){0}else{(p.label_width(&r.detail,SUB,rh)+12).min(rw/3)};
                p.text(l+44,top,rw-76-detail,rh,&r.name,BOLD,ink,0);
                if detail>0{p.text(l+rw-32-detail,top,detail,rh,&r.detail,SUB,t.secondary,DT_RIGHT);}
            }
            if !matches!(r.action,Action::None|Action::ChannelCopy(_)){
                p.text(l+rw-28,top,24,rh,"\u{e76c}",TINY_ICON,t.secondary,DT_CENTER);
            }
        }
        draw_contact_scroll(p,x+w-8,y+panel.list_top,panel.row_height,panel.total,panel.visible,panel.scroll);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn qr_is_pixel_aligned_and_binary_in_every_theme(){unsafe{
        let screen=GetDC(null_mut());
        let dc=CreateCompatibleDC(screen);
        let bmp=CreateCompatibleBitmap(screen,1420,930);
        let old=SelectObject(dc,bmp);
        let s=State{qr:crate::account_data::QrMatrix::from_channel_link("https://t.me/hadal_fixture"),..Default::default()};
        let qr=s.qr.as_ref().unwrap();
        for dpi in [96,120,144,192]{
            let g=Geo::from_pixels(scale(710,dpi),scale(465,dpi),dpi);
            let area=profile_area(g);
            let fonts=Fonts::new(dpi);
            let p=Pen{dc,g,fonts:&fonts,underlay:None};
            for mode in [1,2]{
                crate::visual_system::refresh(mode);
                draw_channel_qr(&p,&s,area);
                let (frame,unit)=qr_grid(g,area,qr.size);
                assert_eq!(frame.right-frame.left,(qr.size+8)*unit);
                for y in 0..qr.size+8{for x in 0..qr.size+8{
                    let expected=if qr.dark(x-4,y-4){0}else{0xffffff};
                    let (l,t)=(frame.left+x*unit,frame.top+y*unit);
                    assert_eq!(GetPixel(dc,l,t),expected);
                    assert_eq!(GetPixel(dc,l+unit-1,t+unit-1),expected);
                }}
            }
        }
        crate::visual_system::refresh(1);
        SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);ReleaseDC(null_mut(),screen);
    }}
    #[test]fn owner_grid_measures_every_label_at_scaled_dpi(){unsafe{
        let mut s=state(json!({"@type":"chatMemberStatusCreator","is_member":true}));
        s.chat["notification_settings"]=json!({"use_default_mute_for":false,"mute_for":0});
        let dc=CreateCompatibleDC(null_mut());
        for percent in [90,100,110,125,130]{
            crate::visual_system::set_text_scale(percent);
            for dpi in [96,120,144,192]{
                let g=Geo::from_pixels(scale(710,dpi),scale(465,dpi),dpi);
                let fonts=Fonts::new(dpi);
                let p=Pen{dc,g,fonts:&fonts,underlay:None};
                let panel=ChannelPanel::new(g,&s,&fonts);
                assert_eq!(panel.tiles,4);
                if percent==130{assert_eq!(panel.columns,2);}
                for item in &panel.items[..panel.tiles]{
                    let width=p.label_width(&item.row.name,BOLD,24);
                    assert!(width<=item.rect[2]-if panel.columns==2{40}else{16},"{} at {percent}% and {dpi} dpi",item.row.name);
                }
                assert!(panel.visible>=3);
            }
        }
        crate::visual_system::set_text_scale(100);DeleteDC(dc);
    }}
    fn state(role:Value)->State{State{page:Some(Page::Chat(-19)),chat:json!({"id":-19,"title":"Fixture","type":{"@type":"chatTypeSupergroup","is_channel":true},"can_be_reported":true}),group:json!({"description":"Fixture description","member_count":37,"administrator_count":3,"can_get_members":true,"can_get_star_revenue_statistics":true,"linked_chat_id":-20}),group_meta:json!({"status":role,"usernames":{"active_usernames":["fixture_channel"]}}),context:json!({"channel_counts":[5,0,2,4,0,0,1],"channel_stars":{"star_count":136,"nanostar_count":0}}),..Default::default()}}
    #[test]fn owner_and_member_have_distinct_real_sections(){
        let owner=state(json!({"@type":"chatMemberStatusCreator","is_member":true}));let member=state(json!({"@type":"chatMemberStatusMember"}));
        let a=channel_rows(&owner);let b=channel_rows(&member);
        assert!(a.iter().any(|r|matches!(r.action,Action::Admins(-19))&&r.detail=="3"));
        assert!(a.iter().any(|r|r.name=="Баланс"&&r.detail=="★ 136"));
        assert!(!b.iter().any(|r|matches!(r.action,Action::Admins(_)|Action::Members(_)|Action::ChannelManage(_))||r.name=="Баланс"));
        assert!(b.iter().any(|r|matches!(r.action,Action::Report(-19))));
        assert!(!a.iter().any(|r|matches!(r.action,Action::Report(_))));
        assert!(!b.iter().any(|r|r.name=="Видео"));assert!(b.iter().any(|r|r.name=="Файлы"&&r.detail=="2"));
        assert!(channel_tiles(&member).iter().any(|r|matches!(r.action,Action::ChannelDiscussion(-20))));
        let mut denied=owner;denied.group["can_get_members"]=json!(false);denied.group["can_get_star_revenue_statistics"]=json!(false);
        assert!(!channel_rows(&denied).iter().any(|r|matches!(r.action,Action::Members(_))||r.name=="Баланс"));
    }
    #[test]fn profile_layout_click_targets_fit_and_do_not_overlap(){
        for role in [json!({"@type":"chatMemberStatusCreator","is_member":true}),json!({"@type":"chatMemberStatusMember"})]{
            let mut s=state(role);
            s.chat["notification_settings"]=json!({"use_default_mute_for":false,"mute_for":0});
            for (w,h) in [(710,465),(1440,900),(1920,1080)]{
                let g=Geo::from_pixels(w,h,96);
                s.scroll=usize::MAX/2;
                let fonts=unsafe{Fonts::new(96)};
                let panel=ChannelPanel::new(g,&s,&fonts);
                let area=panel.area;
                for (i,item) in panel.items.iter().enumerate(){
                    let r=item.rect;
                    assert!(r[0]>=area[0]&&r[1]>=area[1]&&r[0]+r[2]<=area[0]+area[2]&&r[1]+r[3]<=area[1]+area[3]);
                    for item in panel.items.iter().skip(i+1){let q=item.rect;assert!(r[0]+r[2]<=q[0]||q[0]+q[2]<=r[0]||r[1]+r[3]<=q[1]||q[1]+q[3]<=r[1]);}
                }
            }
        }
    }
}
