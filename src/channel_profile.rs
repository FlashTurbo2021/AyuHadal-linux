//! Channel-specific native profile. Server data and permissions are authoritative;
//! the single layout is also used for hit testing, scrolling and accessibility.
use super::*;

pub(super) const CHANNEL_MEDIA:[(&str,&str);7]=[
    ("searchMessagesFilterPhoto","Фотографии"),("searchMessagesFilterVideo","Видео"),
    ("searchMessagesFilterDocument","Файлы"),("searchMessagesFilterUrl","Ссылки"),
    ("searchMessagesFilterPoll","Опросы"),("searchMessagesFilterVoiceNote","Голосовые"),
    ("searchMessagesFilterAnimation","GIF"),
];
const TOP:i32=245;
const ROW:i32=40;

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
pub(super) unsafe fn draw_channel_qr(p:&Pen,s:&State,[x,y,w,h]:[i32;4]){
    let t=view::theme();let Some(qr)=s.qr.as_ref()else{return};
    let side=(w-60).min(h-125).max(64);let unit=(side/(qr.size+8)).max(1);let full=(qr.size+8)*unit;let left=x+(w-full)/2;let top=y+50+(h-115-full).max(0)/2;
    p.fill(left,top,full,full,0xffffff);
    for row in 0..qr.size{let mut start=0;while start<qr.size{if !qr.dark(start,row){start+=1;continue}let mut end=start+1;while end<qr.size&&qr.dark(end,row){end+=1}p.fill(left+(start+4)*unit,top+(row+4)*unit,(end-start)*unit,unit,0x000000);start=end;}}
    p.pill(x+20,y+h-58,w-40,46,9,t.field,t.base);p.text(x+24,y+h-58,w-48,46,"Копировать ссылку",BOLD,t.ink,DT_CENTER);
}
pub(super) fn channel_visible(h:i32)->usize{((h-TOP-12)/ROW).max(1) as usize}
pub(super) fn channel_area(g:Geo,s:&State)->[i32;4]{
    let w=(g.w-48).clamp(280,416);
    let h=(TOP+12+ROW*channel_rows(s).len() as i32).min(g.h-40).max(300);
    [(g.w-w)/2,(g.h-h)/2,w,h]
}
pub(super) fn channel_items(s:&State,[x,y,w,h]:[i32;4])->Vec<(Row,[i32;4])>{
    let tiles=channel_tiles(s);let n=tiles.len().max(1) as i32;
    let mut out:Vec<_>=tiles.into_iter().enumerate().map(|(i,r)|{let l=x+14+(w-28)*i as i32/n;let right=x+14+(w-28)*(i as i32+1)/n;(r,[l+3,y+180,right-l-6,53])}).collect();
    let rows=channel_rows(s);let count=channel_visible(h);let scroll=s.scroll.min(rows.len().saturating_sub(count));
    for (i,r) in rows.into_iter().skip(scroll).take(count).enumerate(){
        let top=y+TOP+i as i32*ROW;
        if let Action::ChannelCopy(link)=&r.action{
            let qr=row("QR-код","",Action::ChannelQr(link.clone()));
            out.push((r,[x+12,top,w-70,ROW]));out.push((qr,[x+w-56,top,44,ROW]));
        }else{out.push((r,[x+12,top,w-24,ROW]));}
    }
    out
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
    pub(super) unsafe fn draw_channel_profile(&self,p:&Pen,_m:&Model,s:&State,[x,y,w,h]:[i32;4]){
        let t=view::theme();
        if !s.back.is_empty(){p.text(x+12,y+7,37,35,"‹",TITLE,t.secondary,DT_CENTER);}
        p.text(x+w-49,y+7,37,35,"×",TITLE,t.secondary,DT_CENTER);
        let title=s.chat["title"].as_str().unwrap_or("Канал");
        let pic=[x+(w-76)/2,y+22,76,76];
        let initials=title.split_whitespace().filter_map(|s|s.chars().next()).take(2).collect::<String>().to_uppercase();
        p.pill(pic[0],pic[1],76,76,38,0x426e89,t.base);
        if !self.preferences.get().effective_avatars()||!media::avatar(&s.chat["photo"]).is_some_and(|f|self.avatar_preview(p,&f,pic)){p.text(pic[0],pic[1],76,76,&initials,TITLE,0xffffff,DT_CENTER);}
        p.text(x+20,y+103,w-40,29,title,TITLE,t.ink,DT_CENTER);
        let count=known_count(&s.group["member_count"]).or_else(||known_count(&s.group_meta["member_count"]));
        let role=&s.group_meta["status"];
        let label=if role["@type"]=="chatMemberStatusCreator"&&channel_member(role){" · Владелец"}else if channel_admin(role){" · Администратор"}else{""};
        let sub=count.map(|n|{let noun=if n%100>=11&&n%100<=14{"подписчиков"}else{match n%10{1=>"подписчик",2..=4=>"подписчика",_=>"подписчиков"}};format!("{n} {noun}{label}")}).unwrap_or_else(||format!("Канал{label}"));
        p.text(x+16,y+135,w-32,21,&sub,SUB,t.secondary,DT_CENTER);
        if !s.note.is_empty(){p.text(x+16,y+155,w-32,23,&s.note,SMALL,t.secondary,DT_CENTER);}
        let items=channel_items(s,[x,y,w,h]);let n=channel_tiles(s).len();let mut previous_section=None;
        for (i,(r,[l,top,rw,rh])) in items.into_iter().enumerate(){
            if i<n{
                p.pill(l,top,rw,rh,9,t.field,t.base);p.text(l,top+3,rw,25,glyph(&r.action),ICON,t.ink,DT_CENTER);
                p.text(l+2,top+29,rw-4,20,&r.name,SMALL,t.ink,DT_CENTER);
                continue
            }
            if matches!(r.action,Action::ChannelQr(_)){p.text(l,top,rw,rh,"QR",BOLD,t.accent,DT_CENTER);continue;}
            let group=section(&r.action);if previous_section!=Some(group){p.fill(x+16,top-2,w-32,1,t.line);previous_section=Some(group);}
            let destructive=matches!(r.action,Action::Report(_)|Action::ChannelLeave(_));
            let ink=if destructive{0xf38f8f}else if matches!(r.action,Action::ChannelCopy(_)|Action::ChannelOpen(_)|Action::ChannelJoin(_)){t.accent}else{t.ink};
            p.text(l+5,top,32,rh,glyph(&r.action),ICON,if destructive{ink}else{t.secondary},DT_CENTER);
            if matches!(r.action,Action::ChannelCopy(_)|Action::Detail(_)){
                p.text(l+44,top+2,rw-72,20,&r.name,BOLD,ink,0);
                p.text(l+44,top+22,rw-72,16,&r.detail,SMALL,t.secondary,0);
            }else{
                p.text(l+44,top,(rw-135).max(1),rh,&r.name,NAME,ink,0);
                if !r.detail.is_empty(){p.text(l+rw-100,top,80,rh,&r.detail,SUB,t.secondary,DT_RIGHT);}
            }
            if !matches!(r.action,Action::None){p.text(l+rw-19,top,15,rh,"›",NAME,t.secondary,DT_CENTER);}
        }
        let total=channel_rows(s).len();let count=channel_visible(h);
        if total>count{let track=count as i32*ROW;let thumb=(track*count as i32/total as i32).max(16);let offset=(track-thumb)*s.scroll.min(total-count) as i32/(total-count)as i32;p.pill(x+w-7,y+TOP+offset,3,thumb,2,t.secondary,t.base);}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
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
            for (w,h) in [(710,465),(1440,900),(1920,1080)]{
                let g=Geo::from_pixels(w,h,96);let area=channel_area(g,&s);
                s.scroll=usize::MAX/2;
                let items=channel_items(&s,area);
                for (i,(_,r)) in items.iter().enumerate(){
                    assert!(r[0]>=area[0]&&r[1]>=area[1]&&r[0]+r[2]<=area[0]+area[2]&&r[1]+r[3]<=area[1]+area[3]);
                    for (_,q) in items.iter().skip(i+1){assert!(r[0]+r[2]<=q[0]||q[0]+q[2]<=r[0]||r[1]+r[3]<=q[1]||q[1]+q[3]<=r[1]);}
                }
            }
        }
    }
}
