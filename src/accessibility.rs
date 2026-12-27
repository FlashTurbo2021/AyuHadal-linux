//! MSAA client-area provider for the owner-drawn main window. The same
//! nodes drive keyboard traversal, focus painting, hit testing and default
//! actions; native HWND editors retain their own native accessible objects.
use super::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32,Ordering};

const BUTTON:i32=0x2b;
const ITEM:i32=0x22;
const LINK:i32=0x1e;
#[derive(Clone,Debug,PartialEq,Eq)]
pub(crate) enum Action{Click,Message(i64),Native(HWND),Unlock,Popup(usize),HistoryNav,Gallery(crate::gallery::Command)}
#[derive(Clone)]
pub(crate) struct Node{key:String,name:String,rect:[i32;4],role:i32,selected:bool,action:Action,unavailable:bool}
impl Node{
    pub(crate) fn new(key:impl Into<String>,name:impl Into<String>,rect:[i32;4],role:i32,selected:bool,action:Action)->Self{
        Self{key:key.into(),name:name.into(),rect,role,selected,action,unavailable:false}
    }
    fn center(&self)->(i32,i32){let [x,y,w,h]=self.rect;(x+w/2,y+h/2)}
    fn contains(&self,x:i32,y:i32)->bool{crate::composer_geometry::contains(self.rect,x,y)}
}
// A hit vector's index is a paint slot, not an action identity. Compare
// exact live descriptors and assign a new opaque epoch whenever the visible
// document or any hit target changes. Only the newest descriptors live in
// this cache; keys/events contain the opaque epoch, never a URL or body.
#[derive(PartialEq,Eq)]
struct HistoryObservation {
    scope:(String,Option<i64>,i32,String),
    geometry:(i32,i32,i32,i32,i32,i32,i32),
    bubbles:Vec<(i64,[i32;4],Option<[i32;4]>)>,
    targets:Vec<(u8,[i32;4],String)>,
}
thread_local! {
    static HISTORY_OBSERVATION:RefCell<(u64,Option<HistoryObservation>)>=const{RefCell::new((0,None))};
}
fn history_epoch(next:Option<HistoryObservation>)->u64{
    HISTORY_OBSERVATION.with(|slot|{
        let mut slot=slot.borrow_mut();
        if slot.1!=next{slot.0=slot.0.checked_add(1).expect("accessibility epoch exhausted");slot.1=next;}
        slot.0
    })
}
fn physical(r:RECT)->[i32;4]{[r.left,r.top,r.right,r.bottom]}
fn observe_history(a:&App,m:&Model,c:&Chat,ui:&crate::interaction::State)->u64{
    let g=a.geo.get();
    let mut targets=Vec::new();
    for (r,id) in &ui.archive_hits{targets.push((0,*r,id.to_string()));}
    for (r,day) in &ui.day_hits{targets.push((1,*r,format!("{day:?}")));}
    for (r,kind) in &ui.unread_hits{targets.push((2,*r,format!("{kind:?}")));}
    for (r,id) in &ui.article_hits{targets.push((3,*r,id.to_string()));}
    for hit in &ui.article_parts {targets.push((18,hit.rect,format!("{}:{}",hit.id,hit.label())));}
    for (r,id) in &ui.speech_hits{targets.push((4,*r,id.to_string()));}
    for (r,chat,id) in &ui.quote_hits{targets.push((5,*r,format!("{chat}:{id}")));}
    for (r,origin) in &ui.origin_hits{targets.push((6,*r,format!("{origin:?}")));}
    for (id,r) in &ui.shares{targets.push((7,*r,id.to_string()));}
    for h in &ui.bot_social.hits{targets.push((8,h.rect,format!("{}:{:?}",h.id,h.action)));}
    for (r,id,version,disclosure) in &ui.spoiler_hits{targets.push((9,physical(*r),format!("{id}:{version}:{disclosure:?}")));}
    for link in &ui.links{
        // Debug of the tuple is an exact unambiguous private descriptor,
        // rather than concatenating strings where separators can collide.
        targets.push((10,physical(link.rect),format!("{:?}",(&link.kind,&link.url))));
    }
    for h in &ui.date_hits{targets.push((11,physical(h.rect),format!("{:?}",(h.date,&h.label,h.copyable))));}
    history_epoch(Some(HistoryObservation{
        scope:(m.profile.clone(),m.current_id(),c.forum.active,c.forum.target().to_string()),
        geometry:(g.w,g.h,g.side,g.dpi,g.extra,g.channel_width,a.scroll.get()),
        bubbles:ui.hits.iter().map(|h|(h.id,h.rect,h.media)).collect(),
        targets,
    }))
}
thread_local! {
    static FOCUS:RefCell<Option<String>>=const{RefCell::new(None)};
    static ORDER:RefCell<Vec<String>>=const{RefCell::new(Vec::new())};
}
fn focused()->Option<String>{FOCUS.with(|v|v.borrow().clone())}
pub fn canvas_focused(_: &App)->bool{focused().is_some()}
fn set_focus_key(key:Option<String>){FOCUS.with(|v|*v.borrow_mut()=key);}
pub unsafe fn mouse(a:&App){if focused().is_some(){set_focus_key(None);a.redraw();}}
pub unsafe fn blur(a:&App,new:HWND){
    if IsChild(a.hwnd,new)!=0{set_focus_key(None);}
    if focused().is_some()||IsChild(a.hwnd,new)!=0{a.redraw();}
}
fn add(out:&mut Vec<Node>,key:impl Into<String>,name:impl Into<String>,rect:[i32;4],role:i32,selected:bool){
    out.push(Node::new(key,name,rect,role,selected,Action::Click));
}
fn push_native(out:&mut Vec<Node>,a:&App,hwnd:HWND,key:&str){
    if hwnd.is_null(){return}
    unsafe{
        if IsWindowVisible(hwnd)==0{return}
        let mut r:RECT=zeroed();if GetWindowRect(hwnd,&mut r)==0{return}
        let mut p=POINT{x:r.left,y:r.top};ScreenToClient(a.hwnd,&mut p);
        let g=a.geo.get();
        let label=match key{"search"=>"Поиск чатов","editor"=>"Сообщение",_=>"Поиск эмодзи и стикеров"};
        out.push(Node::new(key,label,[g.unit(p.x),g.unit(p.y),g.unit(r.right-r.left),g.unit(r.bottom-r.top)],0x2a,false,Action::Native(hwnd)));
    }
}
unsafe fn nodes(a:&App)->Vec<Node>{nodes_with_detail(a,true)}

#[cfg(test)]
pub(crate) unsafe fn submit_for_test(a:&App) -> Option<(String,bool)> {
    nodes(a).into_iter().find(|n|matches!(n.key.as_str(), "send" | "record-voice")).map(|n|(n.name,n.unavailable))
}
#[cfg(test)]
pub(crate) unsafe fn composer_tool_for_test(a:&App, key:&str) -> Option<(String,[i32;4])> {
    nodes(a).into_iter().find(|n|n.key == key).map(|n|(n.name,n.rect))
}
pub(crate) unsafe fn focused_message(a:&App)->Option<i64>{
    if GetFocus()!=a.hwnd{return None}
    let key=focused()?;
    nodes_with_detail(a,false).into_iter().find_map(|n|if n.key==key&&n.key.starts_with("msg:"){if let Action::Message(id)=n.action{Some(id)}else{None}}else{None})
}
unsafe fn nodes_with_detail(a:&App,detail:bool)->Vec<Node>{
    let g=a.geo.get();let mut out=Vec::new();
    if a.locked.get(){
        history_epoch(None);
        out.push(Node::new("unlock","Разблокировать Hadal",[(g.w-190)/2,g.h/2+30,190,42],BUTTON,false,Action::Unlock));return out
    }
    if a.model.try_borrow().is_err()||a.ui.try_borrow().is_err()||a.contact_ui.try_borrow().is_err()||a.stickers.try_borrow().is_err(){return out}
    if a.record_devices_visible(){
        history_epoch(None);
        for (key,name,rect,checked) in a.accessible_record_devices(){add(&mut out,key,name,rect,BUTTON,checked);}
        return clipped(out,g)
    }
    if a.panel.open(){
        history_epoch(None);
        for (id,name,r,checked) in a.accessible_settings(){add(&mut out,format!("setting:{id}"),name,r,BUTTON,checked);}
    if a.call_control_visible(){add(&mut out,"call","Управление звонком",[g.w-144,9,138,HEAD-16],BUTTON,false);}
        return clipped(out,g)
    }
    // A contact or picker overlay is a separate interactive surface. Do
    // not expose invisible controls beneath it, especially message content.
    if a.contact_is_open(){
        history_epoch(None);
        for (key,name,r) in a.accessible_contacts(){add(&mut out,key,name,r,ITEM,false);}
        return clipped(out,g)
    }
    if a.picker_open(){
        history_epoch(None);
        push_native(&mut out,a,a.picker_input(),"picker-search");
        for (key,name,r) in a.accessible_picker(){add(&mut out,key,name,r,BUTTON,false);}
        return clipped(out,g)
    }
    let Ok(m)=a.model.try_borrow()else{return out};
    let Ok(ui)=a.ui.try_borrow()else{return out};
    use crate::sidebar_layout::{self as sl,RailAction};
    for item in sl::items(g,&m,a.update_button_visible()){
        let (key,label)=match item.action{
            RailAction::Settings=>("settings".into(),"Настройки".into()),
            RailAction::Folder(id)=>(format!("folder:{id}"),format!("Папка: {}",item.title)),
            RailAction::More=>("folders".into(),"Управление папками и все папки".into()),
            RailAction::Update=>("update".into(),"Обновление Hadal".into()),
            RailAction::Account => ("connection-mode".into(), sl::account_label(a, &m)),
        };
        add(&mut out,key,label,item.rect,BUTTON,item.selected);
    }
    if a.nav.open.get(){
        add(&mut out,"topics-back","Назад к чатам",sl::topic_back(),BUTTON,false);
        add(&mut out,"topics-refresh","Обновить темы",sl::topic_refresh(g),BUTTON,false);
    }
    if !m.ready&&!m.demo{for (id,name,r) in welcome::accessible_items(g,!m.profile.is_empty(),false,a.account_ui.qr_active(),!m.bot&&!m.stream){add(&mut out,format!("welcome:{id}"),name,r,BUTTON,false);}history_epoch(None);return clipped(out,g)}
    push_native(&mut out,a,a.search,"search");
    if !sl::search_empty(a,&m){
        add(&mut out,"search-clear","Очистить поиск",sl::search_clear(g),BUTTON,false);
    }else if sl::search_command(a,&m){
        add(&mut out,"search-commands","Открыть команды Hadal",sl::search_clear(g),BUTTON,false);
    }
    if a.nav.open.get(){
        if let Some(c)=m.selected(){
            add(&mut out,"topic-all","Все сообщения",sl::topic_all(g),ITEM,c.forum.active==0);
            let q=a.nav.query.borrow();
            let list=navigation::rows(c,&q);
            for (n,t) in list.iter().skip(a.nav.first.get()).enumerate(){
                let y=TOP+n as i32*navigation::topic_row_height();if y>=g.h{break}
                let name = t.accessible_name(m.stream);
                add(&mut out,format!("topic:{:?}:{}",m.current_id(),t.id),name,sl::chat_rect(g,y,navigation::topic_row_height()),ITEM,c.forum.active==t.id);
            }
            let y=TOP+(list.len().saturating_sub(a.nav.first.get())as i32)*navigation::topic_row_height();
            if c.forum.next.is_some()&&y<g.h{add(&mut out,"topics-more","Загрузить ещё темы",[sl::RAIL+8,y,g.side-sl::RAIL-16,42],BUTTON,false);}
        }
    } else if m.find.active {
        for button in sl::find_actions(g, &m.find).into_iter().flatten() {
            add(&mut out, button.key, button.label, button.rect, BUTTON, false);
        }
        let h = sl::find_row_height(g, &m.find);
        for (n, r) in m.find.rows.iter().skip(m.find.first).enumerate() {
            let y = sl::find_top(&m.find) + n as i32 * h;
            if y >= g.h { break }
            let name = if detail { r.accessible_name(&m) } else { String::new() };
            add(&mut out, format!("result:{}:{}:{}:{}", r.chat, r.id, r.contact, r.topic),
                name, sl::chat_rect(g, y, h.min(g.h - y)), ITEM, m.find.first + n == m.find.selected);
        }
    }else{
        add(&mut out,"all","Все чаты",sl::filter_all(),ITEM,!m.only_unread);
        let unread = if !detail {
            String::new()
        } else if m.stream {
            "Непрочитанные чаты".to_owned()
        } else {
            format!("Непрочитанные чаты · {}", m.unread_count())
        };
        add(&mut out,"unread",unread,sl::filter_unread(g),ITEM,m.only_unread);
        if m.chat_list_top() == TOP {
            add(&mut out,"archive",if m.folders.active==-1{"Назад из архива"}else{"Архив"},sl::archive(g),BUTTON,m.folders.active==-1);
        }
        let end = if m.ready && !m.bot && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed()) {
            m.more_y(g.h)
        } else { g.h };
        for (n,i) in m.filtered().skip(m.first).enumerate() {
            let y = m.chat_list_top() + n as i32 * crate::model::chat_row_height();
            if y >= end { break }
            let c = &m.chats[i];
            let rect = sl::chat_rect(g, y, crate::model::chat_row_height().min(end - y));
            let mut label = if detail { sl::chat_label(&m, i) } else { String::new() };
            if detail && !m.stream && c.real.as_ref().is_some_and(|d| a.chat_muted(d.id)) {
                label.push_str(" · без звука");
            }
            add(&mut out, format!("chat:{}:{:?}:{i}", m.profile, c.real.as_ref().map(|d| d.id)),
                label, rect, ITEM, m.active == i);
        }
        if m.ready&&!m.bot&&(m.only_unread||!m.query.is_empty()||m.folders.load_state().failed())&&m.more_y(g.h)<g.h{
            add(&mut out, "chats-more", sl::footer_label(&m), sl::footer_primary(g, &m), BUTTON, false);
            if let Some(r) = sl::global_search(g, &m) {
                add(&mut out, "global-search", "Поиск в Telegram", r, BUTTON, false);
            }
        }
    }
    if let Some((label,rect))=a.transfer_header(&m){add(&mut out,"transfer-manager",label,rect,BUTTON,false);}
    if a.call_control_visible(){add(&mut out,"call","Управление звонком",[g.w-144,9,138,HEAD-16],BUTTON,false);}
    if let (Some((title, action)), Some(rect)) = (a.save_notice(), a.save_notice_rect(&m)) {
        add(&mut out,"save-retry",format!("{title}. {action}"),rect,BUTTON,false);
    }
    if let Some(c)=m.selected(){
        if a.accessible_chat_profile(){add(&mut out,"profile",crate::view::header_label(a,&m),[g.side+8,8,(a.header_content_end(&m)-g.side-8).max(0),HEAD-16],BUTTON,false);}
        let buttons = a.header_buttons(&m);
        for (command, rect) in buttons.commands() {
            let key = match command {
                crate::header::Command::Search => "header-search",
                crate::header::Command::Profile => "header-profile",
                crate::header::Command::Menu => "group-menu",
            };
            add(&mut out, key, command.label(a), rect, BUTTON, false);
        }
        if let Some(rect) = buttons.topic {
            if c.forum.scope.is_some(){add(&mut out,"scope-back","Назад",rect,BUTTON,false);}
            else {add(&mut out,"topics","Темы",rect,BUTTON,a.nav.open.get());}
        }
        for (key,label,rect,selected) in a.chat_tabs_accessible(&m){add(&mut out,key,label,rect,BUTTON,selected);}
        for (key,label,rect,selected) in a.reading_filter_accessible(&m){add(&mut out,key,label,rect,BUTTON,selected);}
        if let Some(rect)=buttons.history{out.push(Node::new("history-nav",if a.nav_can_back(){"Переход по истории; доступен возврат назад"}else if a.nav_can_forward(){"Переход по истории; доступен переход вперёд"}else{"Переход по истории"},rect,BUTTON,false,Action::HistoryNav));}
        if let Some(rect)=a.history_jump_rect(){out.push(Node::new("history-latest","К последнему сообщению",rect,BUTTON,false,Action::HistoryNav));}
        for (key, label, rect, selected) in a.pinned_accessible(&m) {
            add(&mut out, key, label, rect, BUTTON, selected);
        }
        if c.retry.is_some()&&!c.loading{add(&mut out,"retry",crate::history::retry_name(c),crate::composer_geometry::retry_rect(g.w,g.side,HEAD+a.pinned_height(&m)+a.chat_tabs_height(&m)+a.reading_filter_height(&m)),BUTTON,false);}
        if ui.zoom.is_none(){
            let epoch=observe_history(a,&m,c,&ui);
            let begin=out.len();
            let mut hits=ui.hits.clone();
            hits.sort_by_key(|h|(h.rect[1],h.rect[0]));
            for h in hits {
                let Some(r)=m.row(h.id)else{continue};
                let name=if !detail{String::new()}else if m.stream{"Сообщение".into()}else{
                    let text=if r.data.article.as_ref().is_some_and(|v|v.rich.is_some()){
                        crate::rich::preview_message(&r.data)
                    }else if let Some(raw)=r.data.format["text"].as_str(){
                        let shown=crate::rich_semantics::display_with_dates(raw,&r.data.format,&Default::default(),true,|_|None);
                        String::from_utf16_lossy(&shown.words)
                    }else{crate::rich::preview_message(&r.data)};
                    let preview=crate::rich::preview_excerpt(&r.data,&text).chars().take(180).collect::<String>();
                    let status=crate::history::delivery_status(&m,c,&r.data).map_or("",|(label,_)|label);
                    format!("{}; {}; {}. {}. Ответить: {}",m.author(&r.data),r.time,status,preview,a.shortcut_label(crate::hotkey_data::Action::ReplyFocused))
                };
                let name = if detail && ui.selected.contains(&h.id) && ui.selection_issues.contains(&h.id) {
                    format!("Действие недоступно. {name}")
                } else { name };
                out.push(Node::new(format!("msg:{:?}:{}:{}",m.current_id(),c.forum.active,h.id),name,h.rect,ITEM,ui.selected.contains(&h.id),Action::Message(h.id)));
                if let Some(rect)=h.media{
                    let label=if detail {a.attachment_label(&r.data)} else {String::new()};
                    let key=format!("media:{:?}:{}",m.current_id(),h.id);
                    if let Some((note,bounds))=r.data.attachment.as_ref().filter(|n|n.can_have_speech()&&!m.stream&&a.media_visible(&r.data)).zip(ui.history.note_rect(h.id)){
                        let controls=crate::note_view::controls(bounds,note.kind=="video_note",a.note_speed_available(&r.data));
                        let mut button=|key:String,title:&str,b:[i32;4]|{
                            let x=b[0]+b[2]/2;let y=b[1]+b[3]/2;
                            if crate::composer_geometry::contains(rect,x,y){add(&mut out,key,title,b,BUTTON,false);}
                        };
                        button(key.clone(),&label,controls.toggle);
                        button(format!("seek:{key}"),"Перемотка. Стрелки влево и вправо на 5 секунд",controls.seek);
                        if let Some(b)=controls.rate{button(format!("rate:{key}"),"Скорость воспроизведения",b);}
                        if let Some(b)=controls.expand{button(format!("expand:{key}"),"На весь экран",b);}
                    }else{add(&mut out,key,&label,rect,BUTTON,false);}
                }
            }
            for (n,(r,id)) in ui.archive_hits.iter().enumerate(){
                out.push(Node::new(format!("archive-message:{id}:{n}:{:?}",m.current_id()),if detail {
                    let label=if m.stream {"Локальная копия".into()} else {ui.history.archive_name(*id)};
                    format!("{label}. Копия {} из {}",n+1,ui.archive_hits.len())
                } else { String::new() },*r,ITEM,false,Action::Message(*id)));
            }
            for (n,(r,(year,month,day))) in ui.day_hits.iter().enumerate(){
                let name=if detail&&!m.stream {format!("Календарь истории. {day:02}.{month:02}.{year}")}
                    else {format!("Календарь истории. День {}",n+1)};
                add(&mut out,format!("day:{n}:{:?}",m.current_id()),name,*r,BUTTON,false);
            }
            for (n,(r,_)) in ui.unread_hits.iter().enumerate(){add(&mut out,format!("unread-jump:{n}:{:?}",m.current_id()),"Перейти к непрочитанному событию",*r,BUTTON,false);}
            if !m.stream {
                for (i,hit) in ui.article_parts.iter().enumerate().filter(|(_,h)|h.matches(&m)) {
                    let key=format!("article-part:{i}:{}:{:?}:{}",hit.id,m.current_id(),hit.label());
                    let mut node=Node::new(key,hit.label(),hit.rect,BUTTON,false,Action::Click);
                    node.unavailable=!ui.selected.is_empty() || ui.recording.is_some();
                    out.push(node);
                }
                for (n,(rect,id)) in ui.article_hits.iter().enumerate(){
                    let Some(row)=m.row(*id) else {continue};
                    let msg=&row.data;
                    let Some(preview)=msg.article.as_ref().filter(|_|!msg.local_deleted&&!msg.restricted) else {continue};
                    if preview.rich.is_some(){
                        let label=if !detail {String::new()} else if msg.protected||c.private {
                            "Читать статью".into()
                        } else {
                            let title=crate::rich::preview_excerpt(msg,preview.rich_title());
                            format!("Читать статью «{title}»")
                        };
                        let key=format!("article:rich:{n}:{id}:{:?}",m.current_id());
                        let mut node=Node::new(key,label,*rect,BUTTON,false,Action::Click);
                        node.unavailable=!ui.selected.is_empty()||ui.recording.is_some();
                        out.push(node);
                    }else{
                        add(&mut out,format!("article:{n}:{id}:{:?}",m.current_id()),"Открыть статью",*rect,BUTTON,false);
                    }
                }
            }
            for (n,(r,id)) in ui.speech_hits.iter().enumerate(){
                if let Some(label)=m.row(*id).and_then(|row| if detail {a.speech_accessible_label(&row.data)} else {a.speech_menu_label(&row.data)}){
                    add(&mut out,format!("speech:{n}:{id}:{:?}",m.current_id()),label,*r,BUTTON,false);
                }
            }
            for (n,(r,chat,id)) in ui.quote_hits.iter().enumerate(){
                let label=target_label("Перейти к цитате",n,ui.quote_hits.len(),*r,&ui,&m,detail);
                add(&mut out,format!("quote:{n}:{chat}:{id}"),label,*r,BUTTON,false);
            }
            for (n,(r,_)) in ui.origin_hits.iter().enumerate(){
                let label=target_label("Источник пересылки",n,ui.origin_hits.len(),*r,&ui,&m,detail);
                add(&mut out,format!("origin:{n}:{:?}",m.current_id()),label,*r,BUTTON,false);
            }
            for (id,r) in &ui.shares{add(&mut out,format!("share:{id}:{:?}",m.current_id()),"Переслать сообщение",*r,BUTTON,false);}
            if !m.stream{
                for (n,h) in ui.bot_social.hits.iter().enumerate(){
                    use crate::bot_social::Action as B;
                    let label=match &h.action{
                        B::Inline(button)=>button.label.clone(),B::PollOption(_,text)=>text.clone(),B::PollSubmit=>"Отправить голос".into(),
                        B::PollReset=>"Отменить голос".into(),B::PollExplanation=>"Пояснение к опросу".into(),B::PollVoters=>"Участники опроса".into(),
                        B::Reaction(r)=>format!("Реакция {r}"),B::ReactionsMore=>"Другие реакции".into(),B::DicePlay=>"Повторить анимацию".into(),
                        B::Comments => {
                            let Some(comments) = m.row(h.id).filter(|r| r.data.has_comments())
                                .and_then(|r| r.data.comments.as_ref()) else { continue };
                            crate::history::comment_label(comments.count)
                        }
                    };
                    let key = format!("social:{:?}:{n}:{}:{:?}", std::mem::discriminant(&h.action), h.id, m.current_id());
                    add(&mut out, key, label, h.rect, BUTTON, false);
                }
                for (n,(r,_,_,_)) in ui.spoiler_hits.iter().enumerate(){add(&mut out,format!("spoiler:{n}:{:?}",m.current_id()),"Раскрыть скрытый текст",from_px(g,*r),BUTTON,false);}
                // Do not count links hidden by spoilers. The only context
                // spoken is the time of the visible bubble, never its URL.
                let visible=|r:RECT| !ui.spoiler_hits.iter().any(|(s,_,_,_)|
                    s.left<r.right&&r.left<s.right&&s.top<r.bottom&&r.top<s.bottom);
                let mut links=ui.links.iter().enumerate().filter(|(_,l)|visible(l.rect)).collect::<Vec<_>>();
                links.sort_by_key(|(_,l)|(l.rect.top,l.rect.left));
                for (i,(n,link)) in links.iter().enumerate(){
                    let rect=from_px(g,link.rect);
                    let label=target_label("Открыть ссылку",i,links.len(),rect,&ui,&m,detail);
                    add(&mut out,format!("link:{n}:{:?}",m.current_id()),label,rect,LINK,false);
                }
                for (n,h) in ui.date_hits.iter().enumerate(){
                    if !visible(h.rect){continue}
                    let rect=from_px(g,h.rect);
                    let label=target_label("Показать дату",n,ui.date_hits.len(),rect,&ui,&m,detail);
                    add(&mut out,format!("date:{n}:{:?}",m.current_id()),label,rect,BUTTON,false);
                }
            }
            for n in &mut out[begin..]{n.key.push_str(&format!(":history:{epoch}"));}
        }else{history_epoch(None);}
        let y=g.h-BOTTOM-g.extra;let(left,right)=g.axis();
        if let Some(record) = ui.recording.as_ref() {
            for (key, name, rect) in record.accessible(g) {
                add(&mut out, key, name, rect, BUTTON, false);
            }
        } else if ui.reply.is_some()&&!ui.uploads.is_empty()&&ui.edit.is_none()&&ui.forward.is_empty(){let [r,cr,f,cf]=crate::composer_geometry::combined_bar(left,right,y-48);add(&mut out,"reply-jump","Перейти к цели ответа",r,BUTTON,false);add(&mut out,"reply-close","Отменить ответ, оставить вложения",cr,BUTTON,false);add(&mut out,"files","Настройки вложений",f,BUTTON,false);add(&mut out,"bar-close","Убрать последнее вложение",cf,BUTTON,false);}
        else if ui.bar(){add(&mut out,"bar-close","Закрыть панель ответа или вложений",[right-58,y-48,58,48],BUTTON,false);
            if !ui.uploads.is_empty()&&ui.edit.is_none(){add(&mut out,"files","Настройки вложений",[left+10,y-48,right-left-70,48],BUTTON,false);}
            else if ui.reply.is_some() && ui.edit.is_none() && ui.forward.is_empty() {
                add(&mut out, "reply-jump", "Перейти к цели ответа", [left,y-48,right-left-58,48], BUTTON, false);
            }
        }
        if a.sender_label(&m).is_some(){add(&mut out,"sender","Выбрать отправителя",[left+8,y-if ui.bar(){48}else{0}-26,right-left-16,26],BUTTON,false);}
        if !ui.selected.is_empty(){
            for (i,label) in ["Копировать выбранные","Переслать выбранные","Удалить выбранные","Отменить выделение"].iter().enumerate(){
                add(&mut out,format!("selection:{i}"),*label,crate::composer_geometry::selection_cells(right,y)[i],BUTTON,false);
            }
        }else if a.show_editor(){
            let controls=g.composer();
            add(&mut out,"attach",format!("Прикрепить файл; {}",a.shortcut_label(crate::hotkey_data::Action::Attach)),controls.attach,BUTTON,false);
            push_native(&mut out,a,a.editor,"editor");
            if detail {
                if let Some(input) = out.last_mut().filter(|n| n.key == "editor") {
                    if let Some((limit, _, _)) = crate::compose_view::counter(a, &ui) {
                        input.name.push_str(". ");
                        input.name.push_str(&limit);
                    }
                }
            }
            for (tool, rect) in crate::compose_view::tools(a, &ui).into_iter().flatten() {
                add(&mut out, tool.key(), tool.label(), rect, BUTTON, false);
            }
            add(&mut out,"emoji","Эмодзи и стикеры",controls.emoji,BUTTON,false);
            let status=crate::compose_view::Submit::current(a,&m,&ui);
            let key = if matches!(status, crate::compose_view::Submit::Voice) { "record-voice" } else { "send" };
            let mut send=Node::new(key,status.label(),controls.send,BUTTON,false,Action::Click);
            send.unavailable=!status.enabled();
            out.push(send);
        } else if let Some(rect) = crate::compose_view::channel_notifications(g, &m, &ui) {
            add(&mut out, format!("channel-notifications:{:?}", m.current_id()),
                crate::compose_view::NOTIFICATIONS_LABEL, rect, BUTTON, false);
        }
    }else{
        history_epoch(None);
        for (id,name,r) in welcome::accessible_items(g,!m.profile.is_empty(),m.ready,a.account_ui.qr_active(),!m.bot&&!m.stream){
            add(&mut out,format!("welcome:{id}"),name,r,BUTTON,false);
        }
    }
    clipped(out,g)
}
fn target_label(action:&str, n:usize, count:usize, rect:[i32;4], ui:&crate::interaction::State,
    m:&Model, detail:bool)->String {
    if !detail {return String::new()}
    let mut label=format!("{action} {} из {count}",n+1);
    let [x,y,w,h]=rect;
    if !m.stream {
        if let Some(row)=ui.hit(x+w/2,y+h/2).and_then(|hit|m.row(hit.id))
            .filter(|r|!r.time.is_empty()&&!r.data.protected&&!r.data.restricted) {
            label.push_str(". Сообщение в ");
            label.push_str(&row.time);
        }
    }
    label
}
fn from_px(g:Geo,r:RECT)->[i32;4]{[g.unit(r.left),g.unit(r.top),g.unit(r.right-r.left),g.unit(r.bottom-r.top)]}
fn clipped(mut list:Vec<Node>,g:Geo)->Vec<Node>{
    for n in &mut list{
        let [x,y,w,h]=n.rect;let l=x.max(0);let t=y.max(0);n.rect=[l,t,(x+w).min(g.w)-l,(y+h).min(g.h)-t];
    }
    list.retain(|n|n.rect[2]>0&&n.rect[3]>0);list
}
pub(crate) unsafe fn focus_setting(a:&App,id:usize){
    let key=format!("setting:{id}");
    if let Some(n)=nodes(a).iter().find(|n|n.key==key){focus_node(a,n);}
}
unsafe fn focus_node(a:&App,n:&Node){if let Some(id)=n.key.strip_prefix("setting:").and_then(|v|v.parse().ok()){a.settings_focus_detail(id);}else{a.sidebar_focus_detail(&n.key,n.rect);}
    match n.action{
        Action::Native(hwnd)=>{set_focus_key(None);SetFocus(hwnd);}
        _=>{set_focus_key(Some(n.key.clone()));SetFocus(a.hwnd);
            if let Some(i)=nodes(a).iter().position(|v|v.key==n.key){
                NotifyWinEvent(0x8005,a.hwnd,-4,(i+1)as i32);
            }
        }
    }
    a.redraw();
}
pub unsafe fn record_ready(a: &App) {
    if a.locked.get() || a.busy.get() { return }
    let list = nodes(a);
    if let Some((i, cancel)) = list.iter().enumerate().find(|(_, n)| n.key.starts_with("record:Cancel:")) {
        if GetFocus() == a.hwnd && focused().is_some_and(|k| k.starts_with("record:")) {
            focus_node(a, cancel);
        }
        NotifyWinEvent(0x800c, a.hwnd, -4, (i + 1) as i32);
    }
}
unsafe fn activate(a:&App,n:&Node,alternate:bool){
    if n.unavailable {return}
    if a.busy.get()&&!a.locked.get(){return}
    let (x,y)=n.center();
    match n.action{
        Action::Unlock=>a.unlock_app(),
        Action::Native(hwnd)=>{SetFocus(hwnd);},
        Action::Message(id)=>if alternate&&!n.key.starts_with("archive-message:"){a.toggle_selection(id)}else if n.key.starts_with("archive-message:"){let chat=a.model.borrow().current_id();if let Some(chat)=chat{a.archive_deleted_context(chat,id,x,y)}}else{
            let safe={
                let ui=a.ui.borrow();let [l,t,w,h]=n.rect;
                [(x,y),(l+1,t+1),(l+w-2,t+1),(l+1,t+h-2),(l+w-2,t+h-2)].into_iter().find(|(x,y)|ui.hit(*x,*y).is_some_and(|hit|hit.id==id))
            };
            if let Some((x,y))=safe{a.context(x,y)}
        },
        Action::Click if alternate&&n.key.starts_with("chat:")=>a.chat_menu(x,y),
        Action::Click=>a.click(x,y),
        Action::Popup(_)|Action::Gallery(_)=>{},
        Action::HistoryNav=>{a.history_scroll_press(x,y);}
    }
}
pub unsafe fn key(a:&App,key:u16,focus:HWND)->bool{
    let ctrl=GetKeyState(VK_CONTROL as i32)<0;
    let alt=GetKeyState(VK_MENU as i32)<0;
    if ctrl||alt||editor_art::is_composing()||a.busy.get(){return false}
    if focus!=a.hwnd&&key!=VK_TAB{return false}
    if !matches!(key,VK_TAB|VK_UP|VK_DOWN|VK_LEFT|VK_RIGHT|VK_PRIOR|VK_NEXT|VK_RETURN|VK_SPACE|VK_APPS|VK_F10|VK_ESCAPE){return false}
    if !(focus==a.hwnd||focus==a.search||focus==a.editor||focus==a.picker_input()){return false}
    let list=nodes(a);
    if list.is_empty(){return false}
    let k=focused();
    let pos=list.iter().position(|n|match n.action{Action::Native(hwnd)=>hwnd==focus,_=>focus==a.hwnd&&k.as_ref()==Some(&n.key)});
    let shift=GetKeyState(VK_SHIFT as i32)<0;
    if focus==a.hwnd && a.panel.open() && matches!(key,VK_UP|VK_DOWN|VK_LEFT|VK_RIGHT|VK_TAB) {
        if let Some(next)=pos.and_then(|i|a.settings_focus_next(&list[i].key,key,shift)) {
            if let Some(target)=nodes(a).iter().find(|n|n.key==next) {
                focus_node(a,target);
                return true
            }
        }
    }
    if focus == a.hwnd && a.contact_is_open() && matches!(key, VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_PRIOR | VK_NEXT | VK_TAB) {
        if let Some(next) = pos.and_then(|i| a.contact_focus_next(&list[i].key, key, shift)) {
            if let Some(target) = nodes(a).iter().find(|n| n.key == next) {
                focus_node(a, target);
                return true;
            }
        }
    }
    if focus==a.hwnd && !shift && matches!(key,VK_LEFT|VK_RIGHT){
        if let Some(i)=pos{
            if list[i].key.starts_with("seek:media:") && a.note_key(key){return true}
            if list[i].key.starts_with("record:Seek:") && a.record_key(key){return true}
        }else if a.record_key(key)||a.note_key(key){return true}
    }
    if focus==a.hwnd&&matches!(key,VK_UP|VK_DOWN|VK_PRIOR|VK_NEXT){
        if let Some(i)=pos{
            let n=&list[i];let g=a.geo.get();
            let group=if n.key.starts_with("chat:"){"chat:"}else if n.key.starts_with("topic:"){"topic:"}else if n.key.starts_with("result:"){"result:"}else if n.key.starts_with("folder:"){"folder:"}else{""};
            let back=matches!(key,VK_UP|VK_PRIOR);
            let page=matches!(key,VK_PRIOR|VK_NEXT);
            if !group.is_empty(){
                let neighbor=if back{i.checked_sub(1)}else{Some(i+1)};
                if page||!neighbor.and_then(|j|list.get(j)).is_some_and(|x|x.key.starts_with(group)){
                    let step=if back{120}else{-120};
                    let step_count = if page {
                        list.iter().filter(|item| item.key.starts_with(group)).count().saturating_sub(1).max(1)
                    } else { 1 };
                    for _ in 0..step_count { a.wheel(if group=="folder:"{1}else{g.side/2},step); }
                    let new=nodes(a);let candidates=new.iter().filter(|n|n.key.starts_with(group)).collect::<Vec<_>>();
                    let target=if back{candidates.first()}else{candidates.last()}.copied();
                    if let Some(target)=target{if target.key!=n.key{focus_node(a,target);return true}}
                    if page{return true}
                }
            }else if page{
                let step=if back{120}else{-120};
                let (x,y)=n.center();
                if a.contact_is_open(){a.contact_wheel(x,step);return true}
                if a.picker_open(){a.picker_wheel(x,y,step);return true}
                if a.panel.open(){a.settings_page(step);return true}
            }
        }
    }
    if key==VK_TAB || focus==a.hwnd&&matches!(key,VK_UP|VK_DOWN|VK_LEFT|VK_RIGHT){
        let back=if key==VK_TAB{shift}else{matches!(key,VK_UP|VK_LEFT)};
        let i=if back{pos.map_or(list.len()-1,|i|if i==0{list.len()-1}else{i-1})}else{pos.map_or(0,|i|(i+1)%list.len())};
        focus_node(a,&list[i]);return true
    }
    if focus!=a.hwnd{return false}
    if let Some(i)=pos{
        let n=&list[i];
        if key==VK_RETURN||key==VK_SPACE||key==VK_APPS||key==VK_F10&&shift{
            if (key==VK_APPS||key==VK_F10)&&n.key.starts_with("chat:"){activate(a,n,true)}
            else{activate(a,n,key==VK_SPACE&&matches!(n.action,Action::Message(_)))}
            return true
        }
        if key==VK_ESCAPE{a.settings_tip_hide();set_focus_key(None);a.redraw();}
    }
    false
}
#[derive(PartialEq,Eq)]struct PaintStamp{hwnd:usize,version:u64,active:usize,stream:bool,epoch:u64,jump:Option<[i32;4]>,retry:Option<[i32;4]>,header:bool,call:bool}
#[derive(Default)]struct PaintCache{stamp:Option<PaintStamp>,focus:Option<String>,rect:Option<[i32;4]>}
thread_local!{static PAINT_CACHE:RefCell<PaintCache>=RefCell::new(PaintCache::default());}
unsafe fn paint_stamp(a:&App,observe:bool)->Option<PaintStamp>{
 if a.locked.get()||a.panel.open()||a.contact_is_open()||a.picker_open(){return None}let m=a.model.try_borrow().ok()?;let c=m.selected()?;let ui=a.ui.try_borrow().ok()?;if ui.zoom.is_some()||!ui.forward.is_empty(){return None}
 let epoch=if observe{observe_history(a,&m,c,&ui)}else{HISTORY_OBSERVATION.with(|slot|slot.borrow().0)};
 Some(PaintStamp{hwnd:a.hwnd as usize,version:m.history_version,active:m.active,stream:m.stream,epoch,jump:a.history_jump_rect(),retry:a.history_retry_rect(&m),header:a.history_header_available(&m),call:a.call_control_visible()})
}
unsafe fn outline(a:&App,dc:HDC,rect:[i32;4]){let [x,y,w,h]=rect;let g=a.geo.get();let r=g.rect(x+1,y+1,(w-2).max(1),(h-2).max(1));let b=GetStockObject(DC_BRUSH)as HBRUSH;SetDCBrushColor(dc,rgb(0));FrameRect(dc,&r,b);let inner=RECT{left:r.left+1,top:r.top+1,right:r.right-1,bottom:r.bottom-1};SetDCBrushColor(dc,rgb(0xffffff));FrameRect(dc,&inner,b);}
thread_local! {
    static LAST_SUBMIT: RefCell<Option<(usize,String,bool)>>=const{RefCell::new(None)};
}

// Use the current child number only after the reorder notification. Emitting
// these events must not move keyboard focus away from the editor or IME.
unsafe fn notify_submit(hwnd: HWND, list:&[Node]) {
    let Some((index,node))=list.iter().enumerate().find(|(_,n)|matches!(n.key.as_str(), "send" | "record-voice")) else {
        LAST_SUBMIT.with(|s|s.borrow_mut().take());
        return;
    };
    let changed=LAST_SUBMIT.with(|slot| {
        let mut slot=slot.borrow_mut();
        let same=slot.as_ref().filter(|(old,_,_)|*old==hwnd as usize);
        let changed=same.map(|(_,name,unavailable)|(name!=&node.name,*unavailable!=node.unavailable));
        if !matches!(changed,Some((false,false))) {
            *slot=Some((hwnd as usize,node.name.clone(),node.unavailable));
        }
        changed
    });
    let child=(index+1) as i32;
    if let Some((name,state))=changed {
        if state {NotifyWinEvent(0x800a,hwnd,-4,child);}
        if name {NotifyWinEvent(0x800c,hwnd,-4,child);}
    }
}

pub unsafe fn paint(a:&App,dc:HDC,area:RECT){
 let _measure=crate::ui_bench::measure(crate::ui_bench::Phase::Accessibility);let focus=if GetFocus()==a.hwnd{focused()}else{None};
 let history_only=a.model.try_borrow().ok().is_some_and(|m|{let r=a.history_region(&m);area.left>=r.left&&area.top>=r.top&&area.right<=r.right&&area.bottom<=r.bottom});
 if history_only{let stamp=paint_stamp(a,true);if let Some(rect)=PAINT_CACHE.with(|c|{let c=c.borrow();if stamp.is_some()&&c.stamp==stamp&&c.focus==focus{Some(c.rect)}else{None}}){crate::ui_bench::accessible_skip();if let Some(rect)=rect{outline(a,dc,rect)}return}}
 crate::ui_bench::accessible_build();let list=nodes_with_detail(a,false);let changed=ORDER.with(|order|{let mut order=order.borrow_mut();let keys=list.iter().map(|n|n.key.clone()).collect::<Vec<_>>();if *order==keys{false}else{*order=keys;true}});if changed{NotifyWinEvent(0x8004,a.hwnd,-4,0);}
 notify_submit(a.hwnd,&list);
 let rect=focus.as_ref().and_then(|key|list.iter().find(|n|&n.key==key&&!matches!(n.action,Action::Native(_)))).map(|n|n.rect);let stamp=paint_stamp(a,false);PAINT_CACHE.with(|c|*c.borrow_mut()=PaintCache{stamp,focus,rect});if let Some(rect)=rect{outline(a,dc,rect)}
}

// Win32 COM ABI for the client-area IAccessible object, avoiding a second
// window hierarchy and keeping the executable free of new runtime crates.
// VARIANT is 16 bytes on x86, 24 bytes on x64 (BRECORD union member).
#[repr(C,align(8))]
#[derive(Clone,Copy)]
struct Variant{vt:u16,r1:u16,r2:u16,r3:u16,data:[usize;2]}
impl Variant{
    fn empty()->Self{Self{vt:0,r1:0,r2:0,r3:0,data:[0;2]}}
    fn int(n:i32)->Self{Self{vt:3,data:[n as u32 as usize,0],..Self::empty()}}
    fn child(self)->Option<i32>{(self.vt==3).then_some(self.data[0]as i32)}
    fn dispatch(p:*mut c_void)->Self{Self{vt:9,data:[p as usize,0],..Self::empty()}}
}
#[repr(C)]
#[derive(Clone,Copy,PartialEq,Eq)]
struct Guid{a:u32,b:u16,c:u16,d:[u8;8]}
const IA:Guid=Guid{a:0x618736e0,b:0x3c3d,c:0x11cf,d:[0x81,0x0c,0,0xaa,0,0x38,0x9b,0x71]};
const UNKNOWN:Guid=Guid{a:0,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const DISPATCH:Guid=Guid{a:0x00020400,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
use windows_sys::Win32::UI::Accessibility::{AccessibleObjectFromWindow, LresultFromObject};
impl Guid {
    const fn native(self) -> windows_sys::core::GUID {
        windows_sys::core::GUID { data1:self.a, data2:self.b, data3:self.c, data4:self.d }
    }
}
#[link(name="oleaut32")]
extern "system"{fn SysAllocStringLen(src:*const u16,len:u32)->*mut u16;}
#[link(name="user32")]
extern "system"{fn NotifyWinEvent(event:u32,hwnd:HWND,object:i32,child:i32);}
// The UI owns both MSAA (COM) and the initial WinRT camera consent call.
pub struct Apartment(bool);
impl Apartment {
    pub unsafe fn new() -> Self {
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
        Self(RoInitialize(RO_INIT_SINGLETHREADED).is_ok())
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::WinRT::RoUninitialize() }
        }
    }
}
const OK:i32=0;
const FALSE:i32=1;
const INVALID:i32=0x80070057u32 as i32;
const POINTER:i32=0x80004003u32 as i32;
const NOTIMPL:i32=0x80004001u32 as i32;
const NOINTERFACE:i32=0x80004002u32 as i32;
const FAILED:i32=0x80004005u32 as i32;
const DISCONNECTED:i32=0x80010108u32 as i32;
#[repr(C)]
struct Accessible{vt:*const Vtable,refs:AtomicU32,hwnd:HWND,app:usize,thread:u32,popup:bool,keys:RefCell<Vec<String>>,profile:RefCell<String>}
impl Accessible{
    unsafe fn valid(&self)->bool{
        windows_sys::Win32::System::Threading::GetCurrentThreadId()==self.thread&&IsWindow(self.hwnd)!=0&&GetWindowLongPtrW(self.hwnd,GWLP_USERDATA)as usize==self.app&&self.app!=0
    }
    unsafe fn app(&self)->Option<&App>{
        if !self.valid()||self.popup{return None}
        Some(&*(self.app as *const App))
    }
    unsafe fn live_nodes(&self)->Option<Vec<Node>>{
        if !self.valid(){return None}
        if self.popup{crate::popup::accessible_nodes(self.hwnd)}
        else if self.gallery(){self.app()?.gallery_nodes(self.hwnd)}
        else{Some(nodes(self.app()?))}
    }
    unsafe fn nodes(&self)->Option<Vec<Node>>{
        if self.profile()?.as_str()!=self.profile.borrow().as_str(){return None}
        let live=self.live_nodes()?;
        // MSAA CHILDID integers have meaning only within the object that
        // issued them. A fresh enumeration must obtain a fresh client
        // provider after EVENT_OBJECT_REORDER; count must never reassign
        // indices within an old provider.
        if !live.iter().map(|n|&n.key).eq(self.keys.borrow().iter()){return None}
        Some(live)
    }
    unsafe fn geo(&self)->Option<Geo>{
        if !self.valid(){return None}
        if self.popup{crate::popup::accessible_geo(self.hwnd)}
        else if self.gallery(){self.app()?.gallery_geo(self.hwnd)}
        else{Some(self.app()?.geo.get())}
    }
    unsafe fn profile(&self)->Option<String>{if self.popup{Some(String::new())}else{Some(self.app()?.model.try_borrow().ok()?.profile.clone())}}
    unsafe fn node(&self,id:Variant)->Option<Node>{
        if self.profile()?.as_str()!=self.profile.borrow().as_str(){return None}
        let i=id.child()?.checked_sub(1)? as usize;
        let key=self.keys.borrow().get(i)?.clone();
        self.nodes()?.into_iter().find(|n|n.key==key)
    }
    fn id(&self,key:&str)->Option<i32>{self.keys.borrow().iter().position(|k|k==key).map(|i|(i+1)as i32)}
    unsafe fn focused(&self)->Option<String>{
        if !self.valid(){return None}
        if self.popup{crate::popup::accessible_focus_key(self.hwnd)}
        else if self.gallery(){self.app()?.gallery_focus_key(self.hwnd)}
        else if GetFocus()==self.hwnd{focused()}else{None}
    }
    unsafe fn busy(&self)->bool{
        self.app().is_some_and(|a|a.busy.get()&&!a.locked.get())
    }
}

type A=*mut Accessible;
type Bstr=*mut u16;
type GetBstr=unsafe extern "system" fn(A,Variant,*mut Bstr)->i32;
type GetVariant=unsafe extern "system" fn(A,Variant,*mut Variant)->i32;
#[repr(C)]
struct Vtable{
    qi:unsafe extern "system" fn(A,*const Guid,*mut *mut c_void)->i32,
    addref:unsafe extern "system" fn(A)->u32, release:unsafe extern "system" fn(A)->u32,
    tic:unsafe extern "system" fn(A,*mut u32)->i32,
    ti:unsafe extern "system" fn(A,u32,u32,*mut *mut c_void)->i32,
    ids:unsafe extern "system" fn(A,*const Guid,*const *const u16,u32,u32,*mut i32)->i32,
    invoke:unsafe extern "system" fn(A,i32,*const Guid,u32,u16,*mut c_void,*mut Variant,*mut c_void,*mut u32)->i32,
    parent:unsafe extern "system" fn(A,*mut *mut c_void)->i32,
    count:unsafe extern "system" fn(A,*mut i32)->i32,
    child:unsafe extern "system" fn(A,Variant,*mut *mut c_void)->i32,
    name:GetBstr,value:GetBstr,description:GetBstr,role:GetVariant,state:GetVariant,help:GetBstr,
    topic:unsafe extern "system" fn(A,*mut Bstr,Variant,*mut i32)->i32,
    shortcut:GetBstr,focus:unsafe extern "system" fn(A,*mut Variant)->i32,
    selection:unsafe extern "system" fn(A,*mut Variant)->i32,default_action:GetBstr,
    select:unsafe extern "system" fn(A,i32,Variant)->i32,
    location:unsafe extern "system" fn(A,*mut i32,*mut i32,*mut i32,*mut i32,Variant)->i32,
    navigate:unsafe extern "system" fn(A,i32,Variant,*mut Variant)->i32,
    hit:unsafe extern "system" fn(A,i32,i32,*mut Variant)->i32,
    action:unsafe extern "system" fn(A,Variant)->i32,
    put_name:unsafe extern "system" fn(A,Variant,Bstr)->i32,
    put_value:unsafe extern "system" fn(A,Variant,Bstr)->i32
}
unsafe extern "system" fn qi(p:A,id:*const Guid,out:*mut *mut c_void)->i32{
    if id.is_null()||out.is_null(){return POINTER}*out=null_mut();
    if !matches!(*id,IA|UNKNOWN|DISPATCH){return NOINTERFACE}
    *out=p.cast();addref(p);OK
}
unsafe extern "system" fn addref(p:A)->u32{(*p).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn release(p:A)->u32{let n=(*p).refs.fetch_sub(1,Ordering::Release)-1;if n==0{std::sync::atomic::fence(Ordering::Acquire);drop(Box::from_raw(p));}n}
// IAccessible is dual: standard automation clients may invoke it through
// IDispatch as well as the raw vtable. Use Windows' registered MSAA typelib
// and its own dispatch implementation instead of manually parsing arguments.
const LIBID:Guid=Guid{a:0x1ea4dbf0,b:0x3c3b,c:0x11cf,d:[0x81,0x0c,0,0xaa,0,0x38,0x9b,0x71]};
const NULL_GUID:Guid=Guid{a:0,b:0,c:0,d:[0;8]};
#[link(name="oleaut32")]
extern "system"{
    fn LoadRegTypeLib(id:*const Guid,major:u16,minor:u16,locale:u32,out:*mut *mut c_void)->i32;
    fn DispGetIDsOfNames(info:*mut c_void,names:*const *const u16,count:u32,ids:*mut i32)->i32;
    fn DispInvoke(instance:*mut c_void,info:*mut c_void,id:i32,flags:u16,params:*mut c_void,result:*mut Variant,exception:*mut c_void,error:*mut u32)->i32;
}
#[repr(C)]
struct TypeLibTable{
    query:usize,addref:usize,release:unsafe extern "system" fn(*mut c_void)->u32,count:usize,get_type:usize,get_kind:usize,
    get_guid:unsafe extern "system" fn(*mut c_void,*const Guid,*mut *mut c_void)->i32,
}
unsafe fn com_release(p:*mut c_void){
    if !p.is_null(){let vt=&**(p as *const *const TypeLibTable);(vt.release)(p);}
}
unsafe fn type_info(locale:u32)->Result<*mut c_void,i32>{
    let mut lib=null_mut();
    let mut hr=LoadRegTypeLib(&LIBID,1,1,locale,&mut lib);
    if hr<0{hr=LoadRegTypeLib(&LIBID,1,0,0,&mut lib);}
    if hr<0||lib.is_null(){return Err(if hr<0{hr}else{FAILED})}
    let vt=&**(lib as *const *const TypeLibTable);
    let mut info=null_mut();hr=(vt.get_guid)(lib,&IA,&mut info);
    (vt.release)(lib);
    if hr<0||info.is_null(){Err(if hr<0{hr}else{FAILED})}else{Ok(info)}
}
unsafe extern "system" fn tic(_:A,out:*mut u32)->i32{
    if out.is_null(){return POINTER}*out=0;
    if let Ok(info)=type_info(0){*out=1;com_release(info);}OK
}
unsafe extern "system" fn ti(_:A,index:u32,locale:u32,out:*mut *mut c_void)->i32{
    if out.is_null(){return POINTER}*out=null_mut();
    if index!=0{return 0x8002000bu32 as i32}
    match type_info(locale){Ok(info)=>{*out=info;OK},Err(hr)=>hr}
}
unsafe extern "system" fn ids(_:A,iid:*const Guid,names:*const *const u16,count:u32,locale:u32,out:*mut i32)->i32{
    if iid.is_null()||names.is_null()||out.is_null(){return POINTER}
    if *iid!=NULL_GUID{return 0x80020001u32 as i32}
    match type_info(locale){Ok(info)=>{let hr=DispGetIDsOfNames(info,names,count,out);com_release(info);hr},Err(hr)=>hr}
}
unsafe extern "system" fn invoke(p:A,id:i32,iid:*const Guid,locale:u32,flags:u16,params:*mut c_void,result:*mut Variant,exception:*mut c_void,error:*mut u32)->i32{
    if iid.is_null()||params.is_null(){return POINTER}
    if *iid!=NULL_GUID{return 0x80020001u32 as i32}
    match type_info(locale){Ok(info)=>{let hr=DispInvoke(p.cast(),info,id,flags,params,result,exception,error);com_release(info);hr},Err(hr)=>hr}
}
unsafe extern "system" fn parent(p:A,out:*mut *mut c_void)->i32{
    if out.is_null(){return POINTER}*out=null_mut();
    if !(*p).valid(){return DISCONNECTED}
    AccessibleObjectFromWindow((*p).hwnd,0,&IA.native(),out)
}
unsafe extern "system" fn count(p:A,out:*mut i32)->i32{
    if out.is_null(){return POINTER}*out=0;
    if let Some(nodes)=(*p).nodes(){*out=nodes.len()as i32;OK}else{DISCONNECTED}
}
unsafe extern "system" fn child(p:A,id:Variant,out:*mut *mut c_void)->i32{
    if out.is_null(){return POINTER}*out=null_mut();
    if let Some(n)=(*p).node(id){
        if let Action::Native(hwnd)=n.action{return AccessibleObjectFromWindow(hwnd,(-4i32)as u32,&DISPATCH.native(),out)}
        FALSE
    }else{INVALID}
}
unsafe fn string(out:*mut Bstr,value:&str)->i32{
    if out.is_null(){return POINTER}
    let words=value.encode_utf16().collect::<Vec<_>>();*out=SysAllocStringLen(words.as_ptr(),words.len()as u32);
    if (*out).is_null(){FAILED}else{OK}
}
unsafe extern "system" fn name(p:A,id:Variant,out:*mut Bstr)->i32{
    if out.is_null(){return POINTER}*out=null_mut();
    if !(*p).valid(){return DISCONNECTED}
    if id.child()==Some(0){return string(out,if (*p).popup{"Меню действий"}else if (*p).gallery(){"Просмотр медиа в Hadal"}else{"Hadal"})}
    if let Some(n)=(*p).node(id){string(out,&n.name)}else{INVALID}
}
unsafe extern "system" fn none_bstr(_:A,_:Variant,out:*mut Bstr)->i32{
    if out.is_null(){return POINTER}*out=null_mut();FALSE
}
unsafe extern "system" fn role(p:A,id:Variant,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    if !(*p).valid(){return DISCONNECTED}
    if id.child()==Some(0){*out=Variant::int(if (*p).popup{0x0b}else{0x0a});OK}
    else if let Some(n)=(*p).node(id){*out=Variant::int(n.role);OK}else{INVALID}
}
unsafe extern "system" fn state(p:A,id:Variant,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    if !(*p).valid(){return DISCONNECTED}
    let key=(*p).focused();
    let mut st=0x00100000;
    if id.child()==Some(0){if GetFocus()==(*p).hwnd&&key.is_none(){st|=4;}}
    else if let Some(n)=(*p).node(id){
        if key.as_ref()==Some(&n.key)||matches!(n.action,Action::Native(hwnd) if GetFocus()==hwnd){st|=4;}
        if n.role==ITEM{st|=0x00200000;}
        if n.selected{st|=if n.role==ITEM{2}else{0x10};}
        if n.unavailable || (*p).busy()||matches!(n.action,Action::Popup(i) if !crate::popup::accessible_ready((*p).hwnd,i)){st|=1;}
        if let Action::Gallery(c)=n.action{
            if c==crate::gallery::Command::Info {st=0;}
            else if !(*p).app().is_some_and(|app|app.gallery_enabled(c)){st|=1;}
        }
        if let Some(g)=(*p).geo(){if n.rect[1]+n.rect[3]<=0||n.rect[1]>=g.h{st|=0x00010000;}}
    }else{return INVALID}
    *out=Variant::int(st);OK
}
unsafe extern "system" fn topic(_:A,out:*mut Bstr,_:Variant,num:*mut i32)->i32{
    if out.is_null()||num.is_null(){return POINTER}*out=null_mut();*num=0;FALSE
}
unsafe extern "system" fn focus(p:A,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    if (*p).nodes().is_none(){return DISCONNECTED}
    if let Some(key)=(*p).focused(){if let Some(id)=(*p).id(&key){*out=Variant::int(id);return OK}}
    if !(*p).popup{
        let focus=GetFocus();
        if let Some(nodes)=(*p).nodes(){if nodes.iter().any(|n|matches!(n.action,Action::Native(hwnd) if hwnd==focus)){
            let mut ptr=null_mut();let hr=AccessibleObjectFromWindow(focus,(-4i32)as u32,&DISPATCH.native(),&mut ptr);
            if hr>=0&&!ptr.is_null(){*out=Variant::dispatch(ptr);return OK}
        }}
    }
    if GetFocus()==(*p).hwnd{*out=Variant::int(0);OK}else{FALSE}
}
unsafe extern "system" fn selection(p:A,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    let Some(nodes)=(*p).nodes()else{return DISCONNECTED};
    let mut selected=nodes.iter().enumerate().filter(|(_,n)|n.role==ITEM&&n.selected);
    if let Some((_,n))=selected.next(){if let Some(id)=(*p).id(&n.key){*out=Variant::int(id);return OK}}FALSE
}
unsafe extern "system" fn default_action(p:A,id:Variant,out:*mut Bstr)->i32{
    if out.is_null(){return POINTER}*out=null_mut();
    if (*p).gallery(){
        let Some(n)=(*p).node(id)else{return FALSE};
        return match n.action{
            Action::Gallery(crate::gallery::Command::Info)=>FALSE,
            Action::Gallery(crate::gallery::Command::Position)=>string(out,"Изменить позицию"),
            Action::Gallery(crate::gallery::Command::Volume)=>string(out,"Изменить громкость"),
            _=>string(out,"Нажать"),
        }
    }
    if let Some(n)=(*p).node(id){
        if n.unavailable {return FALSE}
        string(out,if n.key.starts_with("article:rich:"){"Читать"}else if matches!(n.action,Action::Message(_)){"Открыть меню сообщения"}else{"Открыть"})
    }else{FALSE}
}
unsafe extern "system" fn select(p:A,flags:i32,id:Variant)->i32{
    if !(*p).valid(){return DISCONNECTED}
    if flags!=1{return INVALID}
    if id.child()==Some(0){if !(*p).popup{SetFocus((*p).hwnd);return OK}else{return FALSE}}
    let Some(n)=(*p).node(id)else{return INVALID};
    if let Action::Popup(i)=n.action{return if crate::popup::accessible_focus((*p).hwnd,i){OK}else{FAILED}}
    if let Action::Gallery(c)=n.action{return if (*p).app().is_some_and(|a|a.gallery_access(c,false)){OK}else{FAILED}}
    let Some(a)=(*p).app()else{return DISCONNECTED};focus_node(a,&n);OK
}
unsafe extern "system" fn location(p:A,l:*mut i32,t:*mut i32,w:*mut i32,h:*mut i32,id:Variant)->i32{
    if l.is_null()||t.is_null()||w.is_null()||h.is_null(){return POINTER}*l=0;*t=0;*w=0;*h=0;
    let Some(g)=(*p).geo()else{return DISCONNECTED};
    let r=if id.child()==Some(0){client((*p).hwnd)}else if let Some(n)=(*p).node(id){let [x,y,w,h]=n.rect;g.rect(x,y,w,h)}else{return INVALID};
    let mut pos=POINT{x:r.left,y:r.top};if ClientToScreen((*p).hwnd,&mut pos)==0{return FAILED}
    *l=pos.x;*t=pos.y;*w=r.right-r.left;*h=r.bottom-r.top;OK
}
unsafe extern "system" fn navigate(p:A,dir:i32,start:Variant,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    if !(*p).valid(){return DISCONNECTED}
    let Some(nodes)=(*p).nodes()else{return DISCONNECTED};
    let Some(i)=start.child()else{return INVALID};let count=nodes.len() as i32;
    let n=match dir{7 if i==0=>1,8 if i==0=>count,5|2|4 if i>0=>i+1,6|1|3 if i>0=>i-1,_=>0};
    if n>0&&n<=count{*out=Variant::int(n);OK}else{FALSE}
}
unsafe extern "system" fn hit(p:A,x:i32,y:i32,out:*mut Variant)->i32{
    if out.is_null(){return POINTER}*out=Variant::empty();
    let Some(g)=(*p).geo()else{return DISCONNECTED};
    let mut pt=POINT{x,y};ScreenToClient((*p).hwnd,&mut pt);
    let (x,y)=if (*p).gallery() || (*p).popup {(g.hit_unit(pt.x),g.hit_unit(pt.y))}else{(g.unit(pt.x),g.unit(pt.y))};if x<0||y<0||x>=g.w||y>=g.h{return FALSE}
    let Some(nodes)=(*p).nodes()else{return DISCONNECTED};
    let node=nodes.iter().rev().find(|n|n.contains(x,y));
    if let Some(Node{action:Action::Native(hwnd),..})=node{
        let mut raw=null_mut();let hr=AccessibleObjectFromWindow(*hwnd,(-4i32)as u32,&DISPATCH.native(),&mut raw);
        if hr>=0&&!raw.is_null(){*out=Variant::dispatch(raw);return OK}
    }
    let id=node.and_then(|n|(*p).id(&n.key)).unwrap_or(0);
    *out=Variant::int(id);OK
}
unsafe extern "system" fn action(p:A,id:Variant)->i32{
    if !(*p).valid(){return DISCONNECTED}
    let Some(n)=(*p).node(id)else{return INVALID};
    if n.unavailable{return FAILED}
    if let Action::Popup(i)=n.action{return if crate::popup::accessible_action((*p).hwnd,i){OK}else{FAILED}}
    if let Action::Gallery(c)=n.action{return if (*p).app().is_some_and(|a|a.gallery_access(c,true)){OK}else{FAILED}}
    let Some(a)=(*p).app()else{return DISCONNECTED};
    if (*p).busy(){return FAILED}
    activate(a,&n,false);OK
}
unsafe extern "system" fn put(_:A,_:Variant,_:Bstr)->i32{NOTIMPL}
static VT:Vtable=Vtable{qi,addref,release,tic,ti,ids,invoke,parent,count,child,name,value:accessible_value,description:none_bstr,role,state,help:none_bstr,topic,shortcut:none_bstr,focus,selection,default_action,select,location,navigate,hit,action,put_name:put,put_value:put};
unsafe fn marshal(hwnd:HWND,app:usize,popup:bool,wparam:usize)->isize{
    let obj=Box::into_raw(Box::new(Accessible{vt:&VT,refs:AtomicU32::new(1),hwnd,app,thread:windows_sys::Win32::System::Threading::GetCurrentThreadId(),popup,keys:RefCell::new(Vec::new()),profile:RefCell::new(String::new())}));
    if let Some(nodes)=(*obj).live_nodes(){*(*obj).keys.borrow_mut()=nodes.into_iter().map(|n|n.key).collect();}
    if let Some(profile)=(*obj).profile(){*(*obj).profile.borrow_mut()=profile;}
    let result=LresultFromObject(&IA.native(),wparam,obj.cast());
    release(obj);result
}
pub unsafe fn object(a:&App,wparam:usize,lparam:isize)->Option<isize>{
    if lparam as i32 != -4{return None}
    Some(marshal(a.hwnd,a as *const App as usize,false,wparam))
}
pub(crate) unsafe fn popup_object(hwnd:HWND,wparam:usize,lparam:isize)->Option<isize>{
    if lparam as i32 != -4{return None}
    Some(marshal(hwnd,GetWindowLongPtrW(hwnd,GWLP_USERDATA)as usize,true,wparam))
}
pub(crate) unsafe fn popup_event(hwnd:HWND,event:u32,id:i32){NotifyWinEvent(event,hwnd,-4,id);}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn variant_abi(){assert_eq!(std::mem::size_of::<Variant>(),if cfg!(target_pointer_width="64"){24}else{16});assert_eq!(Variant::int(123).child(),Some(123));assert_eq!(Variant::empty().child(),None);}
    #[test]fn rectangle_hit(){let n=Node::new("k","name",[10,20,40,60],BUTTON,false,Action::Click);assert_eq!(n.center(),(30,50));assert!(n.contains(10,20));assert!(!n.contains(50,80));}
}

#[cfg(test)]
pub(crate) unsafe fn verify_rich_article(a:&App,title:&str,rect:Option<[i32;4]>) {
    #[link(name="oleaut32")]
    extern "system" { fn SysStringLen(v:Bstr)->u32; fn SysFreeString(v:Bstr); }
    let list=nodes(a);
    let card=list.iter().position(|n|n.key.starts_with("article:rich:"));
    let Some(rect)=rect else{
        assert!(card.is_none());
        assert!(list.iter().filter(|n|n.key.starts_with("msg:")).all(|n|!n.name.contains(title)));
        return
    };
    let index=card.expect("accessible Telegram article");
    assert_eq!(list[index].rect,rect);
    assert_eq!(list[index].action,Action::Click);
    let mut raw=null_mut();
    assert_eq!(AccessibleObjectFromWindow(a.hwnd,(-4i32) as u32,&IA.native(),&mut raw),OK);
    assert!(!raw.is_null());
    let p=raw as A;
    let vt=&*(*p).vt;
    let child=index as i32+1;
    let mut role=Variant::empty();
    assert_eq!((vt.role)(p,Variant::int(child),&mut role),OK);
    assert_eq!(role.child(),Some(BUTTON));
    for (field,expected) in [(vt.name,format!("Читать статью «{title}»")),(vt.default_action,"Читать".into())] {
        let mut b=null_mut();
        assert_eq!(field(p,Variant::int(child),&mut b),OK);
        let text=String::from_utf16_lossy(std::slice::from_raw_parts(b,SysStringLen(b) as usize));
        SysFreeString(b);
        assert_eq!(text,expected);
    }
    let (x,y)=list[index].center();
    let g=a.geo.get();
    let mut point=POINT{x:g.s(x),y:g.s(y)};
    assert_ne!(ClientToScreen(a.hwnd,&mut point),0);
    let mut hit=Variant::empty();
    assert_eq!((vt.hit)(p,point.x,point.y,&mut hit),OK);
    assert_eq!(hit.child(),Some(child));
    (vt.release)(p);
}

#[cfg(test)]
pub unsafe fn verify_provider(a:&App,second:usize){
    #[link(name="oleaut32")]
    extern "system"{fn SysStringLen(v:Bstr)->u32;fn SysFreeString(v:Bstr);}
    let _apartment=Apartment::new();
    let mut raw=null_mut();
    assert_eq!(AccessibleObjectFromWindow(a.hwnd,(-4i32)as u32,&IA.native(),&mut raw),OK);
    assert!(!raw.is_null());
    let p=raw as A;let vt=&*(*p).vt;
    let mut count=0;assert_eq!((vt.count)(p,&mut count),OK);assert!(count>3);
    let mut chat_id=0;
    let mut has_settings=false;
    for i in 1..=count{
        let mut b=null_mut();assert_eq!((vt.name)(p,Variant::int(i),&mut b),OK);
        let name=String::from_utf16_lossy(std::slice::from_raw_parts(b,SysStringLen(b)as usize));SysFreeString(b);
        if name.starts_with("Другой диалог"){chat_id=i;}
        if name=="Настройки"{has_settings=true}
    }
    assert!(has_settings);assert_ne!(chat_id,0);
    let mut r=Variant::empty();assert_eq!((vt.role)(p,Variant::int(chat_id),&mut r),OK);assert_eq!(r.child(),Some(ITEM));
    let(mut l,mut t,mut w,mut h)=(0,0,0,0);
    assert_eq!((vt.location)(p,&mut l,&mut t,&mut w,&mut h,Variant::int(chat_id)),OK);assert!(w>0&&h>0);
    let mut hit=Variant::empty();assert_eq!((vt.hit)(p,l+w/2,t+h/2,&mut hit),OK);assert_eq!(hit.child(),Some(chat_id));
    let first=a.model.borrow().active;
    assert_eq!((vt.action)(p,Variant::int(chat_id)),OK);assert_eq!(a.model.borrow().active,second);
    a.select(first);
    verify_stale_history_children(a);
    a.locked.set(true);
    let mut b=null_mut();assert_ne!((vt.name)(p,Variant::int(chat_id),&mut b),OK);assert!(b.is_null());
    assert_eq!((vt.count)(p,&mut count),DISCONNECTED);
    (vt.release)(p);
    raw=null_mut();
    assert_eq!(AccessibleObjectFromWindow(a.hwnd,(-4i32)as u32,&IA.native(),&mut raw),OK);
    let p=raw as A;let vt=&*(*p).vt;
    assert_eq!((vt.count)(p,&mut count),OK);assert_eq!(count,1);
    assert_eq!((vt.name)(p,Variant::int(1),&mut b),OK);
    let name=String::from_utf16_lossy(std::slice::from_raw_parts(b,SysStringLen(b)as usize));SysFreeString(b);
    assert_eq!(name,"Разблокировать Hadal");
    a.locked.set(false);
    (vt.release)(p);
}

/// Holds actual marshalled MSAA objects across two simulated repaints:
/// scrolling to replaced slot zero, and an in-place semantic update with
/// identical geometry/index. The stale provider must not invoke anything,
/// including after an attempted recount of the old object.
#[cfg(test)]
unsafe fn verify_stale_history_children(a:&App){
    use crate::{bot_social,date_data,date_ui,links};
    #[link(name="oleaut32")]
    extern "system"{fn SysStringLen(v:Bstr)->u32;fn SysFreeString(v:Bstr);}
    let g=a.geo.get();
    let link_rect=g.rect(g.side+28,HEAD+30,90,20);
    let date_rect=g.rect(g.side+28,HEAD+60,90,20);
    let reaction_rect=[g.side+28,HEAD+90,90,20];
    let (old_links,old_dates,old_social,old_spoilers)={
        let mut ui=a.ui.borrow_mut();
        (
            std::mem::replace(&mut ui.links,vec![links::Link{rect:link_rect,url:"fixture:first".into(),kind:links::Kind::Url{hidden:false}}]),
            std::mem::replace(&mut ui.date_hits,vec![date_ui::Hit{rect:date_rect,date:date_data::DateEntity{unix_time:1700000000,style:date_data::Style::Original},label:None,copyable:false}]),
            std::mem::replace(&mut ui.bot_social.hits,vec![bot_social::Hit{rect:reaction_rect,id:1,action:bot_social::Action::Reaction("😀".into())}]),
            std::mem::take(&mut ui.spoiler_hits),
        )
    };
    let old_scroll=a.scroll.get();
    for round in 0..2 {
        let mut raw=null_mut();
        assert_eq!(AccessibleObjectFromWindow(a.hwnd,(-4i32)as u32,&IA.native(),&mut raw),OK);
        assert!(!raw.is_null());
        let p=raw as A;let vt=&*(*p).vt;let mut count=0;
        assert_eq!((vt.count)(p,&mut count),OK);
        let mut held=[0i32;3];
        for i in 1..=count{
            let mut value=null_mut();assert_eq!((vt.name)(p,Variant::int(i),&mut value),OK);
            let name=String::from_utf16_lossy(std::slice::from_raw_parts(value,SysStringLen(value)as usize));SysFreeString(value);
            if name.starts_with("Открыть ссылку "){held[0]=i}
            if name.starts_with("Показать дату "){held[1]=i}
            if name.starts_with("Реакция "){held[2]=i}
        }
        assert!(held.iter().all(|&i|i>0));
        // Reuse identical vector slots and screen rectangles for new targets;
        // round two deliberately leaves scroll and geometry unchanged.
        if round==0{a.scroll.set(old_scroll.saturating_add(100));}
        {
            let mut ui=a.ui.borrow_mut();
            ui.links[0].url=format!("fixture:replacement-{round}");
            ui.date_hits[0].date.unix_time+=3600;
            ui.bot_social.hits[0].action=bot_social::Action::Reaction(if round==0{"🔥"}else{"👍"}.into());
        }
        for i in held{
            let hr=(vt.action)(p,Variant::int(i));
            assert!(matches!(hr,INVALID|DISCONNECTED));
            let mut value=null_mut();assert!(matches!((vt.name)(p,Variant::int(i),&mut value),INVALID|DISCONNECTED));assert!(value.is_null());
        }
        assert_eq!((vt.count)(p,&mut count),DISCONNECTED);
        // A stale enumeration must not silently repoint old CHILDIDs.
        for i in held{assert!(matches!((vt.action)(p,Variant::int(i)),INVALID|DISCONNECTED));}
        (vt.release)(p);
    }
    a.scroll.set(old_scroll);
    {
        let mut ui=a.ui.borrow_mut();
        ui.links=old_links;ui.date_hits=old_dates;ui.bot_social.hits=old_social;ui.spoiler_hits=old_spoilers;
    }
    let _=nodes(a);
}

// Windows' annotation service adds a label to the real native edit control
// without changing its text or replacing its RichEdit/UIA provider.
const ACC_PROP_CLASS:Guid=Guid{a:0xb5f8350b,b:0x0548,c:0x48b1,d:[0xa6,0xee,0x88,0xbd,0,0xb4,0xa5,0xe7]};
const ACC_PROP_IID:Guid=Guid{a:0x6e26e776,b:0x04f0,c:0x495d,d:[0x80,0xe4,0x33,0x30,0x35,0x2e,0x31,0x69]};
const ACC_NAME:Guid=Guid{a:0x608d3df8,b:0x8128,c:0x4aa7,d:[0xa4,0x28,0xf5,0x5e,0x49,0x26,0x72,0x91]};
#[link(name="ole32")]
extern "system"{fn CoCreateInstance(class:*const Guid,outer:*mut c_void,context:u32,iid:*const Guid,out:*mut *mut c_void)->i32;}
#[repr(C)]
struct PropTable{
    query:usize,addref:usize,release:unsafe extern "system" fn(*mut c_void)->u32,
    set_prop:usize,set_server:usize,clear_props:usize,set_hwnd:usize,
    set_hwnd_str:unsafe extern "system" fn(*mut c_void,HWND,u32,u32,Guid,*const u16)->i32,
    set_hwnd_server:usize,
    clear_hwnd:unsafe extern "system" fn(*mut c_void,HWND,u32,u32,*const Guid,i32)->i32,
}
unsafe fn native_annotation(hwnd:HWND,label:Option<*const u16>){
    let _apartment=Apartment::new();let mut p=null_mut();
    if CoCreateInstance(&ACC_PROP_CLASS,null_mut(),1,&ACC_PROP_IID,&mut p)<0||p.is_null(){return}
    let vt=&**(p as *const *const PropTable);
    if let Some(label)=label{(vt.set_hwnd_str)(p,hwnd,(-4_i32)as u32,0,ACC_NAME,label);}
    else{(vt.clear_hwnd)(p,hwnd,(-4_i32)as u32,0,&ACC_NAME,1);}
    (vt.release)(p);
}
pub unsafe fn name_native(hwnd:HWND,label:*const u16){native_annotation(hwnd,Some(label));}
pub unsafe fn clear_native(hwnd:HWND){native_annotation(hwnd,None);}

// Gallery windows have the same App pointer as the main window, but their
// own coordinate system, child IDs, focus and action routing.
impl Accessible {
    unsafe fn gallery(&self)->bool{self.app().is_some_and(|a|a.hwnd!=self.hwnd)}
}
unsafe extern "system" fn accessible_value(p:A,id:Variant,out:*mut Bstr)->i32{
    if out.is_null(){return POINTER}
    *out=null_mut();
    if !(*p).gallery(){return FALSE}
    let Some(node)=(*p).node(id)else{return FALSE};
    let Action::Gallery(command)=node.action else{return FALSE};
    if let Some(value)=(*p).app().and_then(|a|a.gallery_access_value(command)){
        return string(out,&value)
    }
    FALSE
}
pub(crate) unsafe fn gallery_object(a:&App,hwnd:HWND,wp:usize,lp:isize)->Option<isize>{
    if lp as i32 != -4 || a.gallery_geo(hwnd).is_none(){return None}
    Some(marshal(hwnd,a as *const App as usize,false,wp))
}
pub(crate) unsafe fn restore_gallery_focus(a:&App,id:i64){
    if a.locked.get() || a.busy.get() || a.model.borrow().stream || a.ui.borrow().zoom.is_some(){return}
    if let Some(node)=nodes_with_detail(a,false).iter().find(|n|matches!(n.action,Action::Message(row) if row==id)&&n.key.starts_with("msg:")){
        focus_node(a,node);
    }else{
        set_focus_key(None);
        SetFocus(a.hwnd);
    }
}
#[cfg(test)]
pub(crate) unsafe fn verify_gallery_provider(a:&App,hwnd:HWND,playable:bool){
    #[link(name="oleaut32")]
    extern "system" {fn SysStringLen(v:Bstr)->u32; fn SysFreeString(v:Bstr);}
    let mut raw=null_mut();
    assert_eq!(AccessibleObjectFromWindow(hwnd,(-4i32)as u32,&IA.native(),&mut raw),OK);
    assert!(!raw.is_null());
    let p=raw as A;
    let vt=&*(*p).vt;
    let mut count=0;
    assert_eq!((vt.count)(p,&mut count),OK);
    let live=a.gallery_nodes(hwnd).expect("live gallery");
    assert_eq!(count as usize,live.len());
    let mut checked_play=false;
    let mut checked_slider=false;
    for (index,n) in live.iter().enumerate(){
        let id=Variant::int(index as i32+1);
        let mut b=null_mut();
        assert_eq!((vt.name)(p,id,&mut b),OK);
        let text=String::from_utf16_lossy(std::slice::from_raw_parts(b,SysStringLen(b)as usize));
        SysFreeString(b);
        assert_eq!(text,n.name);
        let mut r=Variant::empty();
        assert_eq!((vt.role)(p,id,&mut r),OK);
        assert_eq!(r.child(),Some(n.role));
        let (mut x,mut y,mut w,mut h)=(0,0,0,0);
        assert_eq!((vt.location)(p,&mut x,&mut y,&mut w,&mut h,id),OK);
        assert!(w>0&&h>0);
        let mut hit=Variant::empty();
        assert_eq!((vt.hit)(p,x+w/2,y+h/2,&mut hit),OK);
        assert_eq!(hit.child(),id.child());
        if matches!(n.action,Action::Gallery(crate::gallery::Command::Position)){
            checked_slider=true;
            assert_eq!(n.role,0x33);
            assert_eq!((vt.value)(p,id,&mut b),OK);
            assert!(SysStringLen(b)>0);
            SysFreeString(b);
            assert_eq!((vt.select)(p,1,id),OK);
        }
        if matches!(n.action,Action::Gallery(crate::gallery::Command::Play)){
            checked_play=true;
            assert_eq!((vt.action)(p,id),OK);
            assert_eq!((vt.name)(p,id,&mut b),OK);
            let after=String::from_utf16_lossy(std::slice::from_raw_parts(b,SysStringLen(b)as usize));
            SysFreeString(b);
            assert_ne!(text,after);
            assert_eq!((vt.action)(p,id),OK);
        }
    }
    assert_eq!((checked_play,checked_slider),(playable,playable));
    (vt.release)(p);
}
