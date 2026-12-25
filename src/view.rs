use crate::{gdi::*, model::*, App};
use windows_sys::Win32::Graphics::Gdi::*;

pub struct Theme {
    pub base: u32,
    pub field: u32,
    pub ink: u32,
    pub secondary: u32,
    pub soft: u32,
    pub wall: u32,
    pub picked: u32,
    pub accent: u32,
    pub line: u32,
    pub bubble: u32,
    pub own: u32,
}
pub fn theme() -> Theme {
    Theme {
        base: 0x1e1e1e,
        field: 0x292929,
        ink: 0xf2f2f2,
        secondary: 0xc8c8c8,
        soft: 0xb5b5b5,
        wall: 0x131313,
        picked: 0x343434,
        accent: 0xf5f5f5,
        line: 0x383838,
        bubble: 0x282828,
        own: 0x363b40,
    }
}
const COLORS: [u32; 10] = [
    0x494949, 0x383838, 0x434343, 0x393939, 0x4b4b4b, 0x393939, 0x484848, 0x404040, 0x4a4a4a,
    0x414141,
];
unsafe fn avatar(p: &Pen, a: &App, m: &Model, i: usize, [x, y, d]: [i32; 3], bg: u32) {
    if m.stream {
        p.pill(x, y, d, d, d / 2, 0x353535, bg);
        return;
    }
    let initials = &m.chats[i].letters;
    if let Some(photo) = m.chats[i]
        .photo
        .as_ref()
        .filter(|_| a.preferences.get().effective_avatars())
    {
        if a.avatar_preview(p, photo, [x, y, d, d]) {
            return;
        }
    }
    p.pill(x, y, d, d, d / 2, COLORS[i % COLORS.len()], bg);
    p.text(x, y, d, d - 1, initials, BOLD, 0xffffff, DT_CENTER);
}
unsafe fn draw_folder_rail(p:&Pen,m:&Model,t:&Theme,app:&App){
    use crate::sidebar_layout::{self as sl,RailAction};
    let g=p.g;let base=0x171717;if RectVisible(p.dc,&g.rect(0,0,sl::RAIL,g.h))==0{return;}
    p.fill(0,0,sl::RAIL,g.h+2,base);p.fill(sl::RAIL-1,0,1,g.h,t.line);
    for item in sl::items(g,m,app.update_button_visible()){
        let [x,y,w,h]=item.rect;
        match item.action{
            RailAction::Settings=>{p.text(x,y,w,h,"\u{e713}",ICON,t.secondary,DT_CENTER);}
            RailAction::More=>{p.text(x,y+3,w,28,"\u{e713}",ICON,t.secondary,DT_CENTER);p.text(x+1,y+30,w-2,20,"Папки",SMALL,t.secondary,DT_CENTER);}
            RailAction::Update=>{},
            RailAction::Account=>{
                p.pill(x,y,w,h,10,t.field,base);
                let name=&item.title;let initials=if m.stream{"S".into()}else{crate::live::initials(name)};
                let (network,color)=connection_chip(app.account_ui.connection(),false);
                let cx=x+(w-30)/2;
                p.pill(cx,y+5,30,30,15,0x3c4650,t.field);p.text(cx,y+5,30,30,&initials,BOLD,t.ink,DT_CENTER);
                p.pill(cx+23,y+27,10,10,5,t.field,t.field);p.pill(cx+25,y+29,6,6,3,color,t.field);
                p.text(x+2,y+37,w-4,17,name,SMALL,t.ink,DT_CENTER);
                p.text(x+1,y+54,w-2,16,if network=="Синхронизация"{"Синхр."}else{network},SMALL,t.secondary,DT_CENTER);
            },
            RailAction::Folder(id)=>{
                let bg=if item.selected{0x30363c}else{base};
                if item.selected{p.pill(x,y,w,h,9,bg,base);p.fill(0,y+7,2,h-14,t.accent);}
                let glyph=if id==0{"\u{e8bd}"}else{
                    match m.folders.icon_name(id).unwrap_or(""){
                        "Private"=>"\u{e77b}","Groups"=>"\u{e716}","Channels"=>"\u{e789}","Bots"=>"\u{e99a}","Unread"=>"\u{e715}","Personal"=>"\u{e77b}","Work"=>"\u{e821}",_=>"\u{e8b7}"
                    }
                };
                p.text(x,y+3,w,29,glyph,ICON,if item.selected{t.ink}else{t.secondary},DT_CENTER);
                p.text(x,y+33,w,18,&item.title,SMALL,if item.selected{t.ink}else{t.secondary},DT_CENTER);
                if !m.stream{if let Some(n)=m.folders.unread_chats(id).filter(|n|*n>0){
                    let label=if n>99{"99+".into()}else{n.to_string()};p.pill(x+w-25,y+1,23,17,8,if item.selected{t.accent}else{0x48515b},bg);p.text(x+w-25,y+1,23,17,&label,SMALL,if item.selected{t.base}else{t.ink},DT_CENTER);
                }}
            },
        }
    }
    app.draw_update_button(p,t);
}

pub unsafe fn sidebar(p:&Pen,m:&Model,t:&Theme,app:&App){
    use crate::sidebar_layout as sl;
    let g=p.g;let l=sl::RAIL;let s=g.side;let w=s-l;
    p.fill(l,0,w,g.h+2,t.base);draw_folder_rail(p,m,t,app);
    p.fill(s-1,0,1,g.h+2,t.line);
    if !m.ready&&!m.demo{return}
    p.pill(l+10,sl::SEARCH_Y,w-20,sl::SEARCH_H,11,t.field,t.base);
    p.text(l+12,sl::SEARCH_Y,28,sl::SEARCH_H,"\u{e721}",TINY_ICON,t.soft,DT_CENTER);
    let empty=if app.nav.open.get(){app.nav.query.borrow().is_empty()}else{m.query.is_empty()};
    let search_hint=app.shortcut_label(crate::hotkey_data::Action::SearchChats);
    let [x,y,rw,rh]=sl::search_clear(g);
    p.text(x,y,rw,rh,if empty{&search_hint}else{"\u{e711}"},if empty{SMALL}else{TINY_ICON},t.secondary,DT_CENTER);
    if app.nav.open.get(){
        let [x,y,w,h]=sl::topic_back();p.text(x,y,w,h,"\u{e72b}",ICON,t.ink,DT_CENTER);
        p.text(l+54,56,(s-l-108).max(1),34,"Темы",BOLD,t.ink,0);
        let [x,y,w,h]=sl::topic_refresh(g);p.text(x,y,w,h,"\u{e72c}",ICON,t.secondary,DT_CENTER);
        topic_sidebar(p,m,t,app);return
    }
    if m.find.active{
        let f=&m.find;let status=f.status();let label=if status.is_empty(){f.label.clone()}else{format!("{} · {status}",f.label)};
        let split=f.more&&f.tab_remote_available()&&!f.pending()&&!f.failed();
        p.text(l+16,99,(w-if split{148}else{96}).max(24),38,&label,BOLD,t.ink,0);
        if f.failed()&&!f.pending(){p.text(s-77,99,66,38,"Повтор",BOLD,t.accent,DT_CENTER);}
        else if split{p.text(s-134,99,48,38,"Ещё",BOLD,t.accent,DT_CENTER);p.text(s-86,99,76,38,"Telegram",BOLD,t.accent,DT_CENTER);}
        else if f.more&&!f.pending(){p.text(s-72,99,56,38,"Ещё",BOLD,t.accent,DT_CENTER);}
        else if f.tab_remote_available()&&!f.pending(){p.text(s-86,99,76,38,"Telegram",BOLD,t.accent,DT_CENTER);}
        if f.rows.is_empty(){p.text(l+15,TOP+12,w-30,34,f.status(),SUB,t.soft,DT_CENTER);}
        for (n,r) in f.rows.iter().skip(f.first).enumerate(){
            let y=TOP+n as i32*crate::model::chat_row_height();if y>=g.h{break}
            if f.first+n==f.selected{p.pill(l+7,y+3,w-14,crate::model::chat_row_height()-6,9,t.picked,t.base);}
            let y=y-(70-crate::model::chat_row_height())/2;
            p.text(l+16,y+8,w-32,24,if m.stream{"Результат"}else{r.display_title(m)},NAME,t.ink,0);
            p.text(l+16,y+33,w-32,23,if m.stream{"••••••"}else{&r.detail},SUB,t.secondary,0);
        }
        return
    }
    let count=m.unread_count();
    for (rect,name,active) in [(sl::filter_all(),"Все",!m.only_unread),(sl::filter_unread(g),"Непрочитанные",m.only_unread)]{
        let [x,y,w,h]=rect;if active{p.pill(x,y,w,h,8,t.picked,t.base);}
        let label=if name=="Непрочитанные"&&count>0{format!("{name} · {count}")}else{name.to_owned()};
        p.text(x+2,y,w-4,h,&label,SUB,if active{t.ink}else{t.secondary},DT_CENTER);
    }
    if m.ready&&!m.bot&&!m.demo{
        let [x,y,rw,rh]=sl::archive(g);
        if RectVisible(p.dc,&g.rect(x,y,rw,rh))!=0{let active=m.folders.active==-1;
        if active{p.pill(x,y,rw,rh,10,t.picked,t.base);}
        let bg=if active{t.picked}else{t.base};
        p.pill(x+9,y+8,42,42,21,0x343d47,bg);
        p.text(x+9,y+8,42,42,if active{"\u{e72b}"}else{"\u{e7b8}"},ICON,t.ink,DT_CENTER);
        p.text(x+61,y+3,rw-104,25,if active{"Назад из архива"}else{"Архив"},NAME,t.ink,0);
        let archive={let resume=app.resume.borrow();m.folders.archive_summary(&m.chats,m.stream,|id|!resume.dev_archive.policy.access_revoked(id))};
        let detail=if active{if m.stream{"Назад".into()}else{m.folders.choices().into_iter().find(|(id,_)|*id==m.folders.archive_back()).map(|(_,n)|format!("Вернуться: {n}")).unwrap_or_else(||"Все чаты".into())}}else if m.stream{"Скрыто".into()}else{
            let count=archive.total.filter(|n|*n as usize>=archive.known_chats).map(|n|format!("≈{n} чатов")).or_else(||(archive.known_chats>0).then(||format!("{}+ чатов",archive.known_chats)));
            let names=archive.preview.iter().map(|name|crate::notice_data::safe_text(name,40)).collect::<Vec<_>>().join(", ");
            match (count,names.is_empty()){(Some(n),false)=>format!("{n} · {names}"),(Some(n),true)=>n,(None,false)=>names,(None,true)=>if archive.loading{"Загрузка…".into()}else if archive.failed{"Открыть архив".into()}else{"Чаты в архиве".into()}}
        };
        let badge=archive.unread_chats.filter(|n|*n>0&&!m.stream&&!active);
        if let Some(n)=badge{let text=if n>99{"99+".into()}else{n.to_string()};p.pill(x+rw-36,y+32,27,19,9,0x4b5560,bg);p.text(x+rw-36,y+32,27,19,&text,SMALL,t.ink,DT_CENTER);}
        p.text(x+61,y+29,rw-68-if badge.is_some(){34}else{0},23,&detail,SUB,t.secondary,0);
        }
    }else{p.text(l+13,84,w-26,54,if m.demo{"Чаты"}else{"Диалоги"},NAME,t.ink,0);}
    p.fill(l+8,143,w-16,1,t.line);
    let row_h=crate::model::chat_row_height();let cap=((g.h-TOP+row_h-1)/row_h).max(1)as usize;
    let visible=m.filtered().skip(m.first).take(cap).collect::<Vec<_>>();
    m.sidebar_topic_interest(visible.iter().copied());
    for (n,&i) in visible.iter().enumerate(){
        let y=TOP+row_h*n as i32;if y>=g.h{break}
        if RectVisible(p.dc,&g.rect(l,y,w,row_h))==0{continue}
        let active=m.active==i;let bg=if active{0x30363c}else{t.base};
        if active{p.pill(l+6,y+2,w-12,row_h-4,10,bg,t.base);p.fill(l+6,y+8,2,row_h-16,t.accent);}
        avatar(p,app,m,i,[l+17,y+(row_h-44)/2,44],bg);
        let c=&m.chats[i];
        let (time,mine,text)=if let Some(d)=&c.real{(c.tag.as_str(),false,d.preview.as_str())}else{m.messages(i).next().unwrap_or(("",false,""))};
        let previews=m.sidebar_topic_previews(i);let forum=previews.iter().any(Option::is_some)&&!m.stream;
        let y_title=if forum{y+4}else{y+(row_h-50)/2};
        let mut title_x=l+71;
        if !m.stream{if let Some(d)=&c.real{
            let glyph=match d.kind.as_str(){"channel"=>Some("\u{e789}"),"group"=>Some("\u{e716}"),_=>None};
            if let Some(glyph)=glyph{p.text(title_x,y_title,15,21,glyph,TINY_ICON,t.secondary,DT_CENTER);title_x+=19;}
        }}
        p.text(title_x,y_title,(s-title_x-68).max(1),22,if m.stream{"Чат"}else{&c.name},NAME,t.ink,0);
        p.text(s-64,y_title,47,22,time,SMALL,if active{t.ink}else{t.soft},DT_RIGHT);
        if forum{
            let mut px=l+71;let limit=s-17;
            for topic in previews.iter().flatten(){
                let available=limit-px;if available<37{break}
                let name=topic.name;let width=(p.label_width(name,SMALL,18)+20).clamp(36,140).min(available);
                let color=topic.color.unwrap_or(0x69727c);
                p.pill(px,y+28,12,12,4,color,bg);p.text(px,y+27,12,14,if topic.general{"#"}else if topic.closed{"·"}else{"#"},SMALL,crate::visual_system::on_accent(color),DT_CENTER);
                p.text(px+15,y+25,width-15,18,name,SMALL,t.secondary,0);px+=width+5;
            }
        }
        let preview_y=if forum{y+row_h-24}else{y+(row_h-50)/2+25};
        let count=c.unread;
        if count>0||c.marked{
            p.pill(s-44,preview_y+2,25,20,10,t.accent,bg);
            let text=if count==0{"•".into()}else if count>99{"99+".into()}else{count.to_string()};
            p.text(s-44,preview_y+2,25,20,&text,SMALL,t.base,DT_CENTER);
        }
        let events=if m.stream{String::new()}else{c.events.caption()};
        if !events.is_empty(){let right=if count>0||c.marked{47}else{20};p.text(s-right-33,preview_y+2,30,20,&events,BOLD,t.accent,DT_CENTER);}
        let draft_preview=app.contact_draft(m,i);let draft=draft_preview.is_some();
        let conflict=!m.stream&&c.real.as_ref().is_some_and(|d|app.resume.borrow().draft_sync.has_conflict(d.id));
        let offset=if mine&&!draft&&!conflict{20}else{0};
        if offset>0{p.text(l+71,preview_y,17,23,"\u{e72a}",TINY_ICON,t.accent,0);}
        let right_pad=if count>0||c.marked{48}else{18};let event_pad=if events.is_empty(){0}else{34};
        p.text(l+71+offset,preview_y,(w-71-offset-right_pad-event_pad).max(1),23,if m.stream{"••••••"}else if conflict{"Два черновика"}else if let Some(preview)=&draft_preview{preview.as_str()}else{text},SUB,if conflict{0xf5c479}else if draft{t.accent}else{t.secondary},0);
    }
    if visible.is_empty(){
        p.text(l+12,TOP+22,w-24,28,if m.ready&&!m.bot&&m.query.starts_with('@'){"Enter — найти по @имени"}else if m.order.is_empty()&&m.ready&&!m.bot&&!m.demo{m.folders.load_state().empty_label(m.folders.active)}else if m.order.is_empty(){"Пока нет диалогов"}else if app.loading.get(){"Загрузка списка…"}else if m.only_unread&&m.query.is_empty(){if app.done.get(){"Все чаты прочитаны"}else{"Непрочитанных среди загруженных нет"}}else{"Ничего не найдено"},SUB,t.soft,DT_CENTER);
    }
    if m.ready&&!m.bot&&(m.only_unread||!m.query.is_empty()||m.folders.load_state().failed())&&m.more_y(g.h)<g.h{
        let y=g.h-40;p.fill(l,y,w,40,t.base);p.fill(l,y,w,1,t.line);
        let label=if app.loading.get(){"Загрузка…"}else if app.done.get(){"Конец списка"}else if m.folders.load_state().failed(){"Повторить"}else{"Загрузить ещё"};
        p.text(l+5,y,w/2-5,40,label,SUB,t.secondary,DT_CENTER);
        if !m.query.is_empty(){p.text(l+w/2,y,w/2-4,40,"Поиск в Telegram",SUB,t.accent,DT_CENTER);}
    }
}

// Account chrome never owns another window, image request or animation timer.
// The same right strip is used by existing activation and MSAA controls.
fn connection_chip(status:&str,demo:bool)->(&'static str,u32){
    if demo{return ("Деморежим",0xb7b7b7)}
    match status{
        "В сети"=>("В сети",0x71cf9a),
        "Нет сети"=>("Нет сети",0xe18b8b),
        "Переподключить"=>("Повторить",0xe18b8b),
        "Прокси…"=>("Прокси…",0xe1b26c),
        "Синхр. …"=>("Синхронизация",0xe1b26c),
        _=>("Связь…",0xe1b26c),
    }
}
unsafe fn header(p: &Pen, m: &Model, t: &Theme, app: &App) {
    let g = p.g;
    let s = g.side;
    p.fill(s, 0, g.w - s + 2, HEAD, t.base);
    p.fill(s, HEAD - 1, g.w - s + 2, 1, t.line);
    let transfer=app.transfer_header(m);
    if let Some((_,badge,[x,y,w,h]))=&transfer{p.pill(*x,*y,*w,*h,10,t.field,t.base);p.text(*x,*y,*w,*h,badge,BOLD,t.accent,DT_CENTER);}
    if let Some(chat) = m.selected() {
        let title_width=(app.header_content_end(m)-s-76).max(0);
        avatar(p, app, m, m.active, [s + 21, 16, 42], t.base);
        p.text(
            s + 76,
            13,
            title_width,
            25,
            if m.stream { "Чат" } else { &chat.name },
            NAME,
            t.ink,
            0,
        );
        let kind = if let Some(d) = &chat.real {
            match d.kind.as_str() {
                "channel" => "Канал",
                "group" => "Группа",
                "saved" => "Личные заметки",
                _ => "Личная переписка",
            }
        } else if matches!(m.active, 1 | 3 | 5 | 7 | 9) {
            "Групповой чат"
        } else {
            "Личная переписка"
        };
        if m.ready && !m.demo && !m.bot {
            let x=app.header_action_x(m,33);
            p.pill(x+1,21,28,32,8,t.field,t.base);
            p.text(x,18,30,38,"⋯",NAME,t.ink,DT_CENTER);
        }
        let outside=m.ready&&!m.bot&&!m.demo&&!m.stream&&m.folders.active!=0&&!chat.belongs(m.folders.active)&&chat.list_order(m.folders.active)==0&&!m.folders.load_state().pending();
        let outside_prefix=if outside{"Вне выбранной папки · "}else{""};
        let sender_label=crate::group_data::sender(&chat.send_as).map(|(channel,id)|{
            let name=if m.stream {if channel{"Чат".into()}else{"Профиль".into()}}else if channel{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||"Чат".into())}else{m.users.get(&id).cloned().unwrap_or_else(||"Личный профиль".into())};
            format!("От имени: {name}")
        });
        app.history_header_draw(p,m,t);
        app.reading_filter_button_draw(p,m,t);
        if let Some(scope)=&chat.forum.scope{
            let status=format!("{outside_prefix}{} · {}{}",scope.title,app.account_ui.connection(),if m.stream{" · Стрим"}else if m.current_id().is_some_and(|id|app.invisible(id)){" · Невидимка"}else{""});p.text(s+76,36,title_width,22,&status,SUB,t.secondary,0);
            p.text(g.w-115,18,96,38,if scope.saved{"Источники"}else{"← Назад"},BOLD,t.ink,DT_CENTER);
            return;
        }
        if app.forum_active() {
            let name = chat.forum.title().unwrap_or(if chat.forum.active == 0 {
                "Все сообщения"
            } else {
                "Тема"
            });
            p.text(
                s + 76,
                36,
                title_width,
                22,
                &if m.stream{format!("#  {name}")}else{
                    let status=app.contact_status(m,chat,"");
                    let mut line=format!("{outside_prefix}#  {name}");
                    if !status.is_empty(){line.push_str(" · ");line.push_str(&status);}
                    if let Some(label)=sender_label.as_ref(){line.push_str(" · ");line.push_str(label);}line.push_str(" · ");line.push_str(app.account_ui.connection());if m.current_id().is_some_and(|id|app.invisible(id)){line.push_str(" · Невидимка");}line
                },
                SUB,
                t.secondary,
                0,
            );
            p.pill(g.w - 115, 18, 96, 38, 12, t.field, t.base);
            p.text(
                g.w - 110,
                18,
                32,
                38,
                "\u{e8bd}",
                TINY_ICON,
                t.ink,
                DT_CENTER,
            );
            p.text(g.w - 80, 18, 55, 38, "Темы", BOLD, t.ink, DT_CENTER);
            return;
        }
        let label = if let Some(label)=sender_label { label } else if m.demo || m.stream {
            kind.to_owned()
        } else {
            app.contact_status(m,chat,kind)
        };
        let label=if outside{format!("{outside_prefix}{label}")}else{label};
        p.text(s + 76, 36, title_width, 22, &label, SUB, t.soft, 0);
    } else {
        p.text(s + 21, 0, g.w-s-40, HEAD, "Hadal", NAME, t.ink, 0);
    }

}

pub unsafe fn draw(
    p: &Pen,
    m: &Model,
    offset: i32,
    wall: Option<&crate::motion::Frame>,
    app: &App,
) -> i32 {
    let g = p.g;
    let t = theme();
    if RectVisible(p.dc, &g.rect(0, 0, g.side, g.h)) != 0 {
        sidebar(p, m, &t, app);
    }
    if RectVisible(p.dc, &g.rect(g.side, 0, g.w - g.side, HEAD)) != 0 {
        header(p, m, &t, app);
    }
    if m.selected().is_none() {
        let qr=app.account_ui.qr.borrow();
        crate::welcome::draw(p, &m.status, &m.profile, m.ready, m.bot, m.stream, app.account_ui.qr_active(),qr.as_ref());
        return 0;
    }
    let mut pos = offset;
    let tabs_top=HEAD+app.pinned_height(m);
    let tabs_h=app.chat_tabs_height(m);
    let filter_top=tabs_top+tabs_h;
    let filter_h=app.reading_filter_height(m);
    let history_top=filter_top+filter_h;
    if RectVisible(
        p.dc,&g.rect(g.side,HEAD,g.w-g.side,app.pinned_height(m)),
    )!=0{app.draw_pinned(p,m,&t);}
    if tabs_h>0&&RectVisible(p.dc,&g.rect(g.side,tabs_top,g.w-g.side,tabs_h))!=0{app.chat_tabs_draw(p,m,&t);}
    if filter_h>0&&RectVisible(p.dc,&g.rect(g.side,filter_top,g.w-g.side,filter_h))!=0{app.reading_filter_draw(p,m,&t);}
    if RectVisible(
        p.dc,
        &app.history_region(m),
    ) != 0
    {
        pos = crate::history::draw(
            &Pen {
                underlay: wall,
                ..*p
            },
            m,
            &t,
            offset,
            app,
        );
    }
    if RectVisible(
        p.dc,
        &g.rect(g.side, app.composer_bands(m).sender_top, g.w-g.side, g.h-app.composer_bands(m).sender_top),
    ) != 0
    {
        crate::compose_view::draw(p, m, &t, app);
    }
    pos
}

unsafe fn topic_sidebar(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::navigation::{rows, TOPIC_ROW};
    let Some(c) = m.selected() else { return };
    let s = p.g.side;let l=crate::sidebar_layout::RAIL;let w=s-l;
    let base = t.base;
    let active = c.forum.active == 0;
    if active {
        p.pill(l+8, 102, w - 16, 38, 11, t.picked, base);
    }
    p.text(l+15, 102, 40, 38, "\u{e8bd}", ICON, t.secondary, DT_CENTER);
    p.text(l+61, 102, w - 76, 38, "Все сообщения", BOLD, t.ink, 0);
    let list = rows(c, &app.nav.query.borrow());
    let first = app.nav.first.get().min(list.len().saturating_sub(1));
    app.nav.first.set(first);
    let mut y = TOP;
    for topic in list.iter().skip(first) {
        if y >= p.g.h {
            break;
        }
        let active = topic.id == c.forum.active;
        let bg = if active { t.picked } else { base };
        if active {
            p.pill(l+8, y + 2, w - 16, TOPIC_ROW - 4, 11, bg, base);
        }
        p.pill(
            l+18,
            y + 10,
            34,
            34,
            12,
            if active { t.accent } else { t.field },
            bg,
        );
        let glyph = if topic.closed {
            "\u{e72e}"
        } else if topic.pinned {
            "\u{e718}"
        } else {
            "#"
        };
        p.text(
            l+18,
            y + 10,
            34,
            34,
            glyph,
            if glyph == "#" { NAME } else { TINY_ICON },
            if active { t.base } else { t.ink },
            DT_CENTER,
        );
        let width = if topic.unread > 0 { w - 122 } else { w - 80 };
        p.text(
            l+63,
            y,
            width,
            TOPIC_ROW,
            if m.stream{"Тема"}else{&topic.name},
            if active { NAME } else { BODY },
            t.ink,
            0,
        );
        if topic.unread > 0 {
            let count = if topic.unread > 99 {
                "99+".into()
            } else {
                topic.unread.to_string()
            };
            p.pill(s - 47, y + 16, 29, 22, 11, t.accent, bg);
            p.text(s - 47, y + 16, 29, 22, &count, SMALL, base, DT_CENTER);
        }
        y += TOPIC_ROW;
    }
    let hint = if c.forum.loading {
        "Загрузка тем…"
    } else if c.forum.next.is_some() {
        "Загрузить ещё темы"
    } else if list.is_empty() {
        "Темы не найдены"
    } else {
        ""
    };
    p.text(l+15, y, w - 30, 46, hint, SUB, t.soft, DT_CENTER);
    p.fill(s - 1, 0, 1, p.g.h + 2, t.line);
}
