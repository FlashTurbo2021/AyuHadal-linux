//! Native, account-scoped chat/profile and contacts screens. TDLib supplies all
//! authoritative state; request generations prevent stale replies crossing screens.
use super::*;
use serde_json::{json,Value};
use crate::{live::number,group_data::{self,EXCEPTION_KINDS,exception_kind,exception_field,exception_edit,member_role,sender}};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path="profile_extra.rs"] mod extra;
use extra::{SoundTarget,status_custom};
#[path="channel_profile.rs"] mod channel_profile;
use channel_profile::*;
pub const TIMER: usize = crate::timer_ids::CONTACT;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page { Chat(i64), User(i64), Own, Contacts, Messages(i64, &'static str), Members(i64), Admins(i64), ChannelQr, Privacy(&'static str), PrivacyEdit(&'static str,&'static str,Option<usize>), Server, Scope(&'static str), Blocked(bool), Photos(i64), Photo(i64,i64), Sound(SoundTarget), Reaction, EmojiStatus, Report(i64) }
#[derive(Clone)]
enum Action {
    None, LocalLabel(i64), LocalNote(i64), Detail(String), Search, User(i64), ContactSearch, Write(i64), Add(i64), Remove(i64),
    List(i64, &'static str), Members(i64), Admins(i64), More, Jump(i64,i64), Pin, Mute, Block, BlockChat(i64),
    Name, Bio, Username, Avatar, Privacy(&'static str), PrivacyChoice(&'static str), PrivacyEdit(&'static str,Option<usize>), ExceptionMember(i64,bool), ExceptionSearch, ChatIdentity(i64), VoiceCall(i64),
    Server, Scope(&'static str), ScopeMute, ScopeBool(&'static str), DefaultTtl, ChatTtl, MuteDefault,
    Blocked(bool), Unblock(bool,i64,bool), RestartExtra, Photos(i64), PhotoSelect(i64), DeletePhoto, PhotoStep(i32), Sound(SoundTarget), SoundSelect(i64), Reaction, ReactionInput, ReactionSelect(usize), EmojiStatus, StatusSelect(usize), StatusClear, Report(i64), ReportContinue, ChannelOpen(i64), ChannelDiscussion(i64), ChannelCopy(String), ChannelQr(String), ChannelLeave(i64), ChannelJoin(i64), ChannelMore(i64), ChannelManage(i64), VideoCall(i64), GroupCall(i64), SecretChat(i64), Stories(i64), StoryIndex,
}
#[derive(Clone)]
struct Row { name: String, detail: String, action: Action, thumb: Option<media::File>, video: bool }
fn row(name: impl Into<String>, detail:impl Into<String>, action:Action)->Row { Row {name:name.into(),detail:detail.into(),action,thumb:None,video:false} }
#[derive(Default)]
pub struct State {
    page: Option<Page>, back: Vec<PanelSnapshot>, generation: u64, scroll: usize, pending: bool,
    chat: Value, user: Value, full: Value, group: Value, scope: Value, group_meta: Value, ids: Vec<i64>, results: Vec<Row>,
    next: i64, note: String, exception_query:String, extras:Vec<Value>, context:Value, active_reactions:Vec<String>, default_reaction:Value, status_cursor:Option<usize>, active_draft: Option<(i64,String)>, privacy_revision:u64,
    qr:Option<crate::account_data::QrMatrix>,
    status: HashMap<i64, Value>,
    typing: HashMap<(i64,i64,i64),(Instant,String)>,
}
// Navigation state is retained only inside the current account and bounded.
struct PanelSnapshot {
    page:Page, scroll:usize, chat:Value,user:Value,full:Value,group:Value,
    scope:Value,group_meta:Value,ids:Vec<i64>,results:Vec<Row>,next:i64,note:String,exception_query:String,extras:Vec<Value>,context:Value,
}
impl State {
    fn snapshot(&mut self)->Option<PanelSnapshot>{
        let page=self.page?;
        Some(PanelSnapshot{page,scroll:self.scroll,
            chat:std::mem::take(&mut self.chat),user:std::mem::take(&mut self.user),
            full:std::mem::take(&mut self.full),group:std::mem::take(&mut self.group),
            scope:std::mem::take(&mut self.scope),group_meta:std::mem::take(&mut self.group_meta),
            ids:std::mem::take(&mut self.ids),results:std::mem::take(&mut self.results),
            next:self.next,note:std::mem::take(&mut self.note),exception_query:std::mem::take(&mut self.exception_query),extras:std::mem::take(&mut self.extras),context:std::mem::take(&mut self.context)})
    }
    fn restore(&mut self,s:PanelSnapshot){
        self.page=Some(s.page);self.generation=self.generation.wrapping_add(1);self.pending=false;
        self.scroll=s.scroll;self.chat=s.chat;self.user=s.user;self.full=s.full;self.group=s.group;
        self.scope=s.scope;self.group_meta=s.group_meta;self.ids=s.ids;self.results=s.results;
        self.next=s.next;self.note=s.note;self.exception_query=s.exception_query;self.extras=s.extras;self.context=s.context;
    }
}
const MEDIA_TABS:[(&str,&str);5]=[
    ("Медиа","searchMessagesFilterPhotoAndVideo"),("Файлы","searchMessagesFilterDocument"),
    ("Ссылки","searchMessagesFilterUrl"),("Голосовые","searchMessagesFilterVoiceNote"),
    ("Закреп.","searchMessagesFilterPinned")
];
struct MediaLayout{ x:i32,width:i32,cols:usize,cell_w:i32,cell_h:i32,top:i32,bottom:i32,visible:usize }
impl MediaLayout{
    fn new(g:Geo,grid:bool)->Self{
        let width=(g.w-g.side-36).min(570);let x=g.side+(g.w-g.side-width)/2;
        let cols=if grid{(width/128).clamp(2,4) as usize}else{1};
        let cell_w=width/cols as i32;
        let cell_h=if grid{(cell_w-6).min(134)+30}else{53};
        let top=122;let bottom=g.h-48;
        let visible=((bottom-top)/cell_h).max(1) as usize;
        Self{x,width,cols,cell_w,cell_h,top,bottom,visible}
    }
    fn tab(&self,x:i32,y:i32)->Option<usize>{
        if !(82..113).contains(&y)||x<self.x||x>=self.x+self.width{return None;}
        Some(((x-self.x)*MEDIA_TABS.len() as i32/self.width)as usize)
    }
    fn slot(&self,x:i32,y:i32,scroll:usize)->Option<usize>{
        if x<self.x||x>=self.x+self.cell_w*self.cols as i32||y<self.top||y>=self.bottom{return None;}
        let row=(y-self.top)/self.cell_h;
        if row as usize>=self.visible{return None;}
        Some((scroll+row as usize)*self.cols+((x-self.x)/self.cell_w)as usize)
    }
}
fn photo_thumbnail(raw:&Value)->Option<media::File> {
    let c=&raw["content"];
    if raw["can_be_saved"]!=true||!raw["self_destruct_type"].is_null()||!raw["ephemeral_content"].is_null()||c["is_secret"]==true||c["has_spoiler"]==true{return None;}
    let attachment=media::Attachment::parse(c)?;
    if attachment.kind!="photo"&&attachment.kind!="video"{return None;}
    // A single-size photo is the original, not a thumbnail. Require a separate
    // file id plus bounded dimensions and size; never auto-fetch its full image.
    if attachment.kind=="photo" {
        return c["photo"]["sizes"].as_array()?.iter().filter_map(|s|{
            let side=number(&s["width"]).max(number(&s["height"]));let f=media::File::parse(&s["photo"])?;
            (side>0&&side<=512&&f.id!=attachment.file.id&&f.size<=2*1024*1024).then_some((side,f))
        }).min_by_key(|(side,_)|(*side-192).abs()).map(|(_,f)|f);
    }
    let thumbnail=&c["video"]["thumbnail"];
    let side=number(&thumbnail["width"]).max(number(&thumbnail["height"]));
    attachment.thumb.filter(|f| side>0&&side<=512&&f.id!=attachment.file.id&&f.size<=2*1024*1024)
}
fn local_date(ts:i64)->String{
    live::day(ts).map(|(year,month,day)|format!("{day:02}.{month:02}.{year} · {}",live::time(ts))).unwrap_or_default()
}
fn username(v:&Value)->String { v["usernames"]["active_usernames"][0].as_str().map(|x|format!("@{x}")).unwrap_or_default() }
fn name(v:&Value)->String {
    let n=format!("{} {}",v["first_name"].as_str().unwrap_or(""),v["last_name"].as_str().unwrap_or(""));
    if n.trim().is_empty(){ username(v) } else {n.trim().to_owned()}
}
fn user_label(m:&Model,id:i64)->String { m.users.get(&id).cloned().unwrap_or_else(||format!("Пользователь {id}")) }
fn now()->i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 }
fn status_label(v:&Value, at:i64)->Option<String> {
    match v["@type"].as_str()? {
        "userStatusOnline" if number(&v["expires"])>at=>Some("В сети".into()),
        "userStatusOffline" if number(&v["was_online"])>0=> {
            let since=at.saturating_sub(number(&v["was_online"]));
            Some(if since<60{"Был(а) только что".into()}else if since<3600{format!("Был(а) {} мин назад",since/60)}else if since<86400{format!("Был(а) {} ч назад",since/3600)}else{format!("Был(а) {} дн назад",since/86400)})
        },
        "userStatusRecently"=>Some("Был(а) недавно".into()),
        "userStatusLastWeek"=>Some("Был(а) на этой неделе".into()),
        "userStatusLastMonth"=>Some("Был(а) в этом месяце".into()),
        _=>None,
    }
}
fn action_label(v:&Value)->Option<&'static str>{
    match v["@type"].as_str()?{
        "chatActionTyping"=>Some("печатает…"),
        "chatActionRecordingVoiceNote"=>Some("записывает голосовое…"),
        "chatActionRecordingVideoNote"=>Some("записывает видеосообщение…"),
        "chatActionUploadingPhoto"=>Some("отправляет фото…"),
        "chatActionUploadingVideo"=>Some("отправляет видео…"),
        "chatActionUploadingDocument"=>Some("отправляет файл…"),
        "chatActionUploadingVoiceNote"=>Some("отправляет голосовое…"),
        _=>None,
    }
}
fn effective_mute(settings:&Value,scope:&Value)->bool{
    if settings["use_default_mute_for"]==true{number(&scope["mute_for"])>0}else{number(&settings["mute_for"])>0}
}
fn privacy_summary(value:&Value)->String {
    let Some(rules)=value["rules"].as_array() else{return "Загрузка правил Telegram".into();};
    rules.iter().map(|r|match r["@type"].as_str().unwrap_or("") {
        "userPrivacySettingRuleAllowAll"=>"Все","userPrivacySettingRuleAllowContacts"=>"Контакты",
        "userPrivacySettingRuleRestrictAll"=>"Никто","userPrivacySettingRuleAllowUsers"=>"Разрешённые пользователи",
        "userPrivacySettingRuleRestrictUsers"=>"Исключённые пользователи","userPrivacySettingRuleAllowChatMembers"=>"Разрешённые группы",
        "userPrivacySettingRuleRestrictChatMembers"=>"Исключённые группы","userPrivacySettingRuleAllowPremiumUsers"=>"Пользователи Premium",
        "userPrivacySettingRuleAllowBots"=>"Боты","userPrivacySettingRuleRestrictBots"=>"Кроме ботов",_=>"Особое правило Telegram"
    }).collect::<Vec<_>>().join(" · ")
}
fn privacy_rule_name(r:&Value)->&'static str{
    match r["@type"].as_str().unwrap_or("") {
        "userPrivacySettingRuleAllowAll"=>"Разрешить всем","userPrivacySettingRuleAllowContacts"=>"Разрешить контактам",
        "userPrivacySettingRuleRestrictAll"=>"Ограничить всех","userPrivacySettingRuleRestrictContacts"=>"Ограничить контакты",
        "userPrivacySettingRuleAllowUsers"=>"Всегда разрешать","userPrivacySettingRuleRestrictUsers"=>"Никогда не разрешать",
        "userPrivacySettingRuleAllowChatMembers"=>"Разрешить участникам групп",
        "userPrivacySettingRuleRestrictChatMembers"=>"Ограничить участников групп",
        "userPrivacySettingRuleAllowPremiumUsers"=>"Разрешить Premium",
        "userPrivacySettingRuleAllowBots"=>"Разрешить ботам","userPrivacySettingRuleRestrictBots"=>"Ограничить ботов",
        _=>"Особое правило Telegram"
    }
}
fn broad_rule(r:&Value)->bool{
    matches!(r["@type"].as_str(),Some("userPrivacySettingRuleAllowAll"|"userPrivacySettingRuleAllowContacts"|"userPrivacySettingRuleRestrictAll"|"userPrivacySettingRuleRestrictContacts"))
}
// TDLib first-match order matters. Only replace a standard trailing base policy:
// all explicit exceptions stay exactly where they were. An interleaved/custom
// sequence is read-only here rather than silently changing the meaning.
fn privacy_replace_base(full:&Value,choice:&str)->Option<Value>{
    let rules=full["rules"].as_array()?;
    let mut next=Vec::new();let mut base=false;let mut broad=Vec::new();
    for rule in rules{
        if broad_rule(rule){base=true;broad.push(rule["@type"].as_str()?);continue;}
        if base{return None;}
        next.push(rule.clone());
    }
    if !matches!(broad.as_slice(),[]|["userPrivacySettingRuleAllowAll"]|["userPrivacySettingRuleAllowContacts"]|["userPrivacySettingRuleAllowContacts","userPrivacySettingRuleRestrictAll"]|["userPrivacySettingRuleRestrictAll"]){return None;}
    next.push(json!({"@type":choice}));
    Some(json!({"@type":"userPrivacySettingRules","rules":next}))
}
fn privacy_base(full:&Value)->Option<&str>{
    full["rules"].as_array()?.iter().find(|r|broad_rule(r)).and_then(|r|r["@type"].as_str())
}
fn privacy_name(t:&str)->&str {
    match t{"userPrivacySettingShowStatus"=>"Время посещения","userPrivacySettingShowProfilePhoto"=>"Фото профиля","userPrivacySettingShowPhoneNumber"=>"Номер телефона","userPrivacySettingShowBio"=>"О себе","userPrivacySettingAllowCalls"=>"Кто может звонить","userPrivacySettingAllowPeerToPeerCalls"=>"Прямые P2P-звонки",_=>"Приватность"}
}
const NOTIFICATION_SCOPES:[(&str,&str);3]=[("Личные чаты","notificationSettingsScopePrivateChats"),("Группы","notificationSettingsScopeGroupChats"),("Каналы","notificationSettingsScopeChannelChats")];
fn scope_name(scope:&str)->&str{NOTIFICATION_SCOPES.iter().find(|(_,s)|*s==scope).map_or("Уведомления",|(n,_)|*n)}
fn scope_kind(chat:&Value)->&'static str{if number(&chat["type"]["user_id"])>0{NOTIFICATION_SCOPES[0].1}else if chat["type"]["is_channel"]==true{NOTIFICATION_SCOPES[2].1}else{NOTIFICATION_SCOPES[1].1}}
fn ttl_label(seconds:i64)->String{if seconds<=0{"Выключено".into()}else if seconds%86400==0{format!("{} дн.",seconds/86400)}else{format!("{seconds} с")}}
fn member_name(m:&Model,is_chat:bool,id:i64)->String{if is_chat{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||format!("Чат {id}"))}else{user_label(m,id)}}
fn clean_object(value:&Value)->Value{let mut result=value.clone();if let Some(obj)=result.as_object_mut(){obj.remove("@extra");}result}
fn can_change_ttl(m:&Model,chat:&Value,meta:&Value)->bool{
    match chat["type"]["@type"].as_str(){
        Some("chatTypePrivate")=>{let id=number(&chat["type"]["user_id"]);id>0&&id!=m.me&&id!=777000},
        Some("chatTypeBasicGroup"|"chatTypeSupergroup")=>group_data::status_allows(&meta["status"],"can_change_info"),_=>false,
    }
}
fn pages_setting(page:Option<Page>)->Option<&'static str>{match page{Some(Page::Privacy(t)|Page::PrivacyEdit(t,_,_))=>Some(t),_=>None}}
fn page_is_profile(page:Page)->bool{matches!(page,Page::Chat(_)|Page::User(_)|Page::Own)}
fn media_grid(t:&str)->bool{matches!(t,"searchMessagesFilterPhotoAndVideo"|"searchMessagesFilterPhoto"|"searchMessagesFilterVideo")}
fn filter_name(t:&str)->&str {
    match t{"searchMessagesFilterPhotoAndVideo"=>"Фото и видео","searchMessagesFilterPhoto"=>"Фотографии","searchMessagesFilterVideo"=>"Видео","searchMessagesFilterAnimation"=>"GIF","searchMessagesFilterPoll"=>"Опросы","searchMessagesFilterDocument"=>"Файлы","searchMessagesFilterUrl"=>"Ссылки","searchMessagesFilterVoiceNote"=>"Голосовые","searchMessagesFilterPinned"=>"Закреплённые сообщения",_=>"Сообщения"}
}
// Shared geometry for drawing, scroll clamp and hit-testing; resizable
// popup remains comfortably inside the minimum window at any DPI.
const PROFILE_ROW:i32=47;
fn profile_area(g:Geo)->[i32;4]{let w=(g.w-52).clamp(280,430);let h=(g.h-48).clamp(270,610);[(g.w-w)/2,(g.h-h)/2,w,h]}
fn profile_list_top(profile:bool)->i32{if profile{190}else{74}}
fn profile_visible(h:i32,profile:bool)->usize{((h-profile_list_top(profile)-14)/PROFILE_ROW).max(1) as usize}
fn profile_skip(page:Page)->usize{usize::from(matches!(page,Page::Chat(_)|Page::User(_)))}
fn row_glyph(action:&Action)->&'static str{match action{
    Action::Write(_)=>"\u{e8bd}",Action::VoiceCall(_)=>"\u{e717}",Action::Mute|Action::MuteDefault|Action::ScopeMute|Action::Scope(_)=>"\u{ea8f}",Action::Pin=>"\u{e718}",Action::Search|Action::ContactSearch|Action::ExceptionSearch=>"\u{e721}",Action::List(_,"searchMessagesFilterPhotoAndVideo")|Action::Avatar=>"\u{eb9f}",Action::List(_,"searchMessagesFilterUrl")=>"\u{e71b}",Action::List(_,"searchMessagesFilterPinned")=>"\u{e718}",Action::List(_,_)=>"\u{e8a5}",Action::Members(_)|Action::User(_)|Action::ChatIdentity(_)=>"\u{e716}",Action::Block=>"\u{e72e}",Action::Add(_)|Action::ExceptionMember(_,true)=>"\u{e710}",Action::Remove(_)|Action::ExceptionMember(_,false)=>"\u{e74d}",Action::Server=>"\u{e713}",Action::ChatTtl|Action::DefaultTtl=>"\u{e823}",Action::Privacy(_)|Action::PrivacyChoice(_)|Action::PrivacyEdit(_,_)=>"\u{e72e}",_=>"\u{e70b}",
}}
unsafe fn rounded_panel(p:&Pen,x:i32,y:i32,w:i32,h:i32,color:u32){let g=p.g;let old_brush=SelectObject(p.dc,GetStockObject(DC_BRUSH));let old_pen=SelectObject(p.dc,GetStockObject(NULL_PEN));SetDCBrushColor(p.dc,rgb(color));RoundRect(p.dc,g.s(x),g.s(y),g.s(x+w),g.s(y+h),g.s(24),g.s(24));SelectObject(p.dc,old_pen);SelectObject(p.dc,old_brush);}
fn panel_title(page:Page)->&'static str {
    match page{Page::Chat(_)=>"Информация о чате",Page::User(_)=>"Профиль",Page::Own=>"Мой профиль Telegram",Page::Contacts=>"Новый чат · контакты",Page::Messages(_,_)=>"Общие материалы",Page::Members(_)=>"Участники",Page::Admins(_)=>"Администраторы",Page::ChannelQr=>"QR-код канала",Page::Privacy(_)=>"Приватность",Page::PrivacyEdit(_,_,_)=>"Исключения",Page::Server=>"Настройки Telegram",Page::Scope(t)=>scope_name(t),Page::Blocked(_)=>"Заблокированные",Page::Photos(_)=>"Фото профиля",Page::Photo(..)=>"Просмотр фото",Page::Sound(_)=>"Звуки Telegram",Page::Reaction=>"Быстрая реакция",Page::EmojiStatus=>"Emoji-статус",Page::Report(_)=>"Жалоба Telegram"}
}
impl App {
    pub fn contact_overlay(&self)->bool {self.contact_ui.borrow().page.is_some_and(|p|!matches!(p,Page::Contacts|Page::Messages(_,_)))}
    pub fn contact_is_open(&self)->bool { self.contact_ui.borrow().page.is_some() }
    fn contact_allowed(&self)->bool { let m=self.model.borrow();!self.locked.get()&&m.ready && !m.demo && !m.bot && !m.stream }
    /// Lock integration calls this before showing lock screen. Cancel stale
    /// request generations and forget every private screen and presence cache.
    pub unsafe fn contact_lock_reset(&self){
        self.cancel_profile_photo_view();
        let (generation,active_reactions,default_reaction)={let mut s=self.contact_ui.borrow_mut();(s.generation.wrapping_add(1),std::mem::take(&mut s.active_reactions),std::mem::take(&mut s.default_reaction))};
        self.contact_ui.replace(State{generation,active_reactions,default_reaction,..State::default()});
        KillTimer(self.hwnd,TIMER);
    }
    pub unsafe fn contact_close(&self){
        self.cancel_profile_photo_view();
        let mut s=self.contact_ui.borrow_mut();s.page=None;s.back.clear();s.generation=s.generation.wrapping_add(1);s.chat=Value::Null;s.user=Value::Null;s.full=Value::Null;s.group=Value::Null;s.scope=Value::Null;s.group_meta=Value::Null;s.results.clear();s.ids.clear();s.extras.clear();s.context=Value::Null;s.qr=None;drop(s);
        self.sync_search_visibility();
        self.input_visible();self.sync_motion();self.redraw();
    }
    pub unsafe fn open_user_profile(&self,id:i64){if id>0 && self.contact_allowed(){self.contact_open(Page::User(id),self.contact_is_open());}}
    pub unsafe fn open_own_profile(&self){if self.contact_allowed(){self.contact_open(Page::Own,false);}}
    pub unsafe fn open_server_settings(&self){if self.contact_allowed(){self.contact_open(Page::Server,false);}}
    pub unsafe fn open_contacts(&self){if self.contact_allowed(){self.contact_open(Page::Contacts,false);}}
    pub unsafe fn open_chat_profile(&self,id:i64){if id!=0 && self.contact_allowed(){self.contact_open(Page::Chat(id),false);}}
    unsafe fn contact_open(&self,page:Page,push:bool){
        if !self.contact_allowed(){return;}
        if matches!(page,Page::Chat(_)){self.local_extras_load();}
        {
            let mut s=self.contact_ui.borrow_mut();
            if push {if let Some(old)=s.snapshot(){if s.back.len()>=8{s.back.remove(0);}s.back.push(old);}}else{s.back.clear();}
            s.page=Some(page);s.generation=s.generation.wrapping_add(1);s.scroll=0;s.next=0;s.status_cursor=None;s.pending=false;s.note.clear();s.exception_query.clear();s.chat=Value::Null;s.user=Value::Null;s.full=Value::Null;s.group=Value::Null;s.scope=Value::Null;s.group_meta=Value::Null;s.results.clear();s.ids.clear();s.extras.clear();s.context=Value::Null;s.qr=None;
        }
        self.picker_close(); self.discard_context();self.sync_search_visibility();self.input_visible();self.sync_motion();SetFocus(self.hwnd);
        self.contact_load(page);self.redraw();
    }
    fn contact_request(&self,req:Value,kind:&str){self.contact_request_with(req,kind,json!({}));}
    fn contact_request_with(&self,mut req:Value,kind:&str,mut extra:Value){
        let begins_pending=matches!(kind,"mutation"|"channel_left"|"channel_joined")||kind.ends_with("_check")||matches!(kind,"extra_unblock"|"extra_photo_deleted"|"extra_report_result"|"extra_report_verify"|"extra_report_messages"|"extra_photo_next");
        if begins_pending{if !self.contact_allowed(){return;}let mut s=self.contact_ui.borrow_mut();if s.pending||s.page.is_none(){return;}s.pending=true;s.note=if matches!(kind,"mutation"|"channel_left"|"channel_joined"){"Сохраняю в Telegram…"}else{"Перепроверяю состояние Telegram…"}.into();}
        let generation=self.contact_ui.borrow().generation;let profile=self.profile().map(|p|p.id).unwrap_or_default();
        extra["op"]=json!("contact_ui");extra["kind"]=json!(kind);extra["generation"]=json!(generation);extra["profile"]=json!(profile);req["@extra"]=extra;
        if !self.send(req){let mut s=self.contact_ui.borrow_mut();s.note="Нет соединения с Telegram. Повторите после подключения.".into();if begins_pending||matches!(kind,"extra_blocked"|"extra_photos"|"messages"|"members"){s.pending=false;}}
    }
    fn contact_user_load(&self,id:i64){
        self.contact_request(json!({"@type":"getUser","user_id":id}),"user");
        self.contact_request(json!({"@type":"getUserFullInfo","user_id":id}),"full");
    }
    fn contact_load(&self,page:Page){
        match page{
            Page::Chat(id)=>self.contact_request(json!({"@type":"getChat","chat_id":id}),"chat"),
            Page::Own=>self.contact_request(json!({"@type":"getMe"}),"user"),
            Page::User(id)=>self.contact_user_load(id),
            Page::Contacts=>self.contact_request(json!({"@type":"getContacts"}),"contacts"),
            Page::Messages(id,filter)=>self.contact_message_page(id,filter),
            Page::ChannelQr=>{},
            Page::Admins(id)=>self.contact_request(json!({"@type":"getChatAdministrators","chat_id":id}),"channel_admins"),
            Page::Members(id)=>self.contact_request(json!({"@type":"getChat","chat_id":id}),"member_chat"),
            Page::Privacy(t)=>self.contact_request(json!({"@type":"getUserPrivacySettingRules","setting":{"@type":t}}),"privacy"),
            Page::PrivacyEdit(_,kind,_)=>{if exception_field(kind)==Some("user_ids"){self.contact_request(json!({"@type":"getContacts"}),"exception_contacts");}},
            Page::Server=>self.contact_request(json!({"@type":"getDefaultMessageAutoDeleteTime"}),"default_ttl"),
            Page::Scope(scope)=>{self.contact_request(json!({"@type":"getScopeNotificationSettings","scope":{"@type":scope}}),"scope");self.contact_request(json!({"@type":"getChatNotificationSettingsExceptions","scope":{"@type":scope},"compare_sound":true}),"scope_exceptions");},
            _=>self.extra_load(page),
        }
    }
    fn contact_message_page(&self,id:i64,filter:&str){
        let cursor={let mut s=self.contact_ui.borrow_mut();if s.pending{return;}if s.results.len()>=1000{s.results.clear();s.scroll=0;s.note="Следующие результаты".into();}s.pending=true;s.next};
        self.contact_request(json!({"@type":"searchChatMessages","chat_id":id,"topic_id":null,"query":"","sender_id":null,"from_message_id":cursor,"offset":0,"limit":50,"filter":{"@type":filter}}),"messages");
    }
    fn contact_members_page(&self){
        let (group,offset)={let mut s=self.contact_ui.borrow_mut();if s.pending{return;}if s.results.len()>=1000{s.results.clear();s.scroll=0;}s.pending=true;(number(&s.chat["type"]["supergroup_id"]),s.next)};
        self.contact_request(json!({"@type":"getSupergroupMembers","supergroup_id":group,"filter":{"@type":"supergroupMembersFilterRecent"},"offset":offset,"limit":100}),"members");
    }
    pub unsafe fn contact_event(&self,v:&Value)->bool{
        if self.locked.get(){if matches!(v["@type"].as_str(),Some("updateActiveEmojiReactions"|"updateDefaultReactionType")){self.extra_update(v);}return v["@extra"]["op"]=="contact_ui";}
        let ty=v["@type"].as_str().unwrap_or("");
        self.extra_update(v);
        if ty=="updateUser" || ty=="updateUserStatus" {
            let (id,st)=if ty=="updateUser"{(number(&v["user"]["id"]),&v["user"]["status"])}else{(number(&v["user_id"]),&v["status"])};
            if id>0 && !st.is_null(){
                let mut s=self.contact_ui.borrow_mut();
                if s.status.len()>=4096&&!s.status.contains_key(&id){s.status.clear();}
                s.status.insert(id,st.clone());
                if st["@type"]=="userStatusOnline"{SetTimer(self.hwnd,TIMER,1000,None);}
            }
        } else if ty=="updateChatAction"{
            let chat=number(&v["chat_id"]);let sender=number(&v["sender_id"]["user_id"]);let topic=number(&v["topic_id"]["forum_topic_id"]);
            let m=self.model.borrow();if m.current_id()==Some(chat)&&sender>0&&sender!=m.me{
                let mut s=self.contact_ui.borrow_mut();let key=(chat,topic,sender);
                if let Some(a)=action_label(&v["action"]){s.typing.retain(|(c,_,_),_|*c==chat);if s.typing.len()>=32{s.typing.clear();}s.typing.insert(key,(Instant::now(),a.into()));SetTimer(self.hwnd,TIMER,1000,None);}else{s.typing.remove(&key);}
            }
        }
        if ty=="updateUserPrivacySettingRules"{
            let mut s=self.contact_ui.borrow_mut();if pages_setting(s.page).is_some_and(|p|v["setting"]["@type"]==p){s.privacy_revision=s.privacy_revision.wrapping_add(1);
                if matches!(s.page,Some(Page::Privacy(_))){s.full=v["rules"].clone();s.note="Правила обновлены Telegram.".into();}
                else{s.note="Правила обновились на другом устройстве; при сохранении проверю их снова.".into();}
            }
        }
        if ty=="updateScopeNotificationSettings"{let mut s=self.contact_ui.borrow_mut();let scope=match s.page{Some(Page::Scope(t))=>Some(t),Some(Page::Chat(_)) if s.chat.is_object()=>Some(scope_kind(&s.chat)),_=>None};if scope.is_some_and(|t|v["scope"]["@type"]==t){s.scope=v["notification_settings"].clone();}}
        if matches!(ty,"updateBasicGroup"|"updateSupergroup") {let mut s=self.contact_ui.borrow_mut();let (field,id)=if ty=="updateBasicGroup"{("basic_group",number(&s.chat["type"]["basic_group_id"]))}else{("supergroup",number(&s.chat["type"]["supergroup_id"]))};if id!=0&&number(&v[field]["id"])==id{s.group_meta=v[field].clone();}}
        if ty=="updateSupergroupFullInfo"{let mut s=self.contact_ui.borrow_mut();let id=number(&s.chat["type"]["supergroup_id"]);if id!=0&&number(&v["supergroup_id"])==id{s.group=v["supergroup_full_info"].clone();if s.group["can_get_star_revenue_statistics"]!=true&&is_channel_profile(&s){s.context["channel_stars"]=Value::Null;}}}
        if matches!(ty,"updateChatTitle"|"updateChatPhoto"){let mut s=self.contact_ui.borrow_mut();if s.chat.is_object()&&number(&s.chat["id"])==number(&v["chat_id"]){let k=if ty=="updateChatTitle"{"title"}else{"photo"};s.chat[k]=v[k].clone();}}
        if ty=="updateChatNotificationSettings"||ty=="updateChatBlockList"||ty=="updateChatPosition"||ty=="updateChatMessageAutoDeleteTime" {
            let mut s=self.contact_ui.borrow_mut();
            if number(&s.chat["id"])==number(&v["chat_id"])&&s.chat.is_object(){
                if ty=="updateChatNotificationSettings"{s.chat["notification_settings"]=v["notification_settings"].clone();}
                else if ty=="updateChatMessageAutoDeleteTime"{s.chat["message_auto_delete_time"]=v["message_auto_delete_time"].clone();}
                else if ty=="updateChatBlockList"{s.chat["block_list"]=v["block_list"].clone();}
                else if let Some(pos)=s.chat["positions"].as_array_mut(){
                    let new=&v["position"];pos.retain(|p|p["list"]!=new["list"]);if number(&new["order"])>0{pos.push(new.clone());}
                }
            }
        }
        if matches!(ty,"updateMessageContent"|"updateDeleteMessages"){
            let chat=number(&v["chat_id"]);
            let valid=|r:&Row|!matches!(r.action,Action::Jump(c,i) if c==chat&&
                (i==number(&v["message_id"])||v["message_ids"].as_array().is_some_and(|ids|ids.iter().any(|id|number(id)==i))));
            let mut s=self.contact_ui.borrow_mut();let before=s.results.len();s.results.retain(valid);
            if before!=s.results.len(){s.note="Сообщение изменилось; откройте категорию заново.".into();s.scroll=0;}
            for snapshot in &mut s.back{snapshot.results.retain(valid);}
        }
        if v["@extra"]["op"]!="contact_ui"{return false;}
        if v["@extra"]["generation"].as_u64()!=Some(self.contact_ui.borrow().generation)||!self.contact_is_open()||v["@extra"]["profile"].as_str()!=self.profile().as_ref().map(|p|p.id.as_str()){return true;}
        let kind=v["@extra"]["kind"].as_str().unwrap_or("");
        if ty=="error"&&matches!(kind,"channel_counts"|"channel_stars"){return true;}
        if ty=="error"{self.extra_error(kind);let mut s=self.contact_ui.borrow_mut();s.note=format!("Telegram: {}",v["message"].as_str().unwrap_or("операция не выполнена"));if !matches!(kind,"extra_blocked_identity"|"extra_profile_current"|"extra_sounds"|"extra_sound_state"|"extra_status_ids"|"extra_statuses"|"extra_status_me"|"extra_reactions"){s.pending=false;}return true;}
        if self.extra_event(v,kind){return true}
        match kind {
            "chat"=> {
                self.contact_ui.borrow_mut().chat=v.clone();
                if v["type"]["is_channel"]==true{
                    self.contact_request(json!({"@type":"getChatMessageCounts","chat_id":number(&v["id"]),"topic_id":null,"filters":CHANNEL_MEDIA.iter().map(|(f,_)|json!({"@type":f})).collect::<Vec<_>>(),"return_local":false}),"channel_counts");
                }
                let user=number(&v["type"]["user_id"]);let basic=number(&v["type"]["basic_group_id"]);let group=number(&v["type"]["supergroup_id"]);
                if user>0{self.contact_user_load(user);}
                let scope=scope_kind(v);
                self.contact_request(json!({"@type":"getScopeNotificationSettings","scope":{"@type":scope}}),"scope");
                if basic>0{self.contact_request(json!({"@type":"getBasicGroupFullInfo","basic_group_id":basic}),"group");self.contact_request(json!({"@type":"getBasicGroup","basic_group_id":basic}),"group_meta");}
                if group>0{self.contact_request(json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"group");self.contact_request(json!({"@type":"getSupergroup","supergroup_id":group}),"group_meta");}
            },
            "user"=> {self.contact_ui.borrow_mut().user=v.clone();self.model.borrow_mut().handle(&json!({"@type":"updateUser","user":v}));if self.contact_ui.borrow().page==Some(Page::Own){self.contact_request(json!({"@type":"getUserFullInfo","user_id":number(&v["id"])}),"full");}},
            "full"=>self.contact_ui.borrow_mut().full=v.clone(),
            "group"=>{
                let chat={let mut s=self.contact_ui.borrow_mut();s.group=v.clone();number(&s.chat["id"])};
                if v["can_get_star_revenue_statistics"]==true&&self.contact_ui.borrow().chat["type"]["is_channel"]==true{
                    self.contact_request(json!({"@type":"getStarRevenueStatistics","owner_id":{"@type":"messageSenderChat","chat_id":chat},"is_dark":true}),"channel_stars");
                }
            },
            "channel_counts"=>{if ty=="chatMessageCounts"&&v["counts"].as_array().is_some_and(|a|a.len()==CHANNEL_MEDIA.len()){self.contact_ui.borrow_mut().context["channel_counts"]=v["counts"].clone();}},
            "channel_stars"=>{if ty=="starRevenueStatistics"&&v["status"]["current_amount"]["@type"]=="starAmount"{self.contact_ui.borrow_mut().context["channel_stars"]=v["status"]["current_amount"].clone();}},
            "channel_admins"=>{if ty=="chatAdministrators"{let m=self.model.borrow();let mut s=self.contact_ui.borrow_mut();s.results=v["administrators"].as_array().into_iter().flatten().take(1000).filter_map(|a|{let id=number(&a["user_id"]);(id>0).then(||row(user_label(&m,id),if a["is_owner"]==true{"Владелец"}else{a["custom_title"].as_str().filter(|v|!v.is_empty()).unwrap_or("Администратор")},Action::User(id)))}).collect();}},
            "channel_left"=>{self.contact_close();},
            "channel_joined"=>{let page={let mut s=self.contact_ui.borrow_mut();s.pending=false;s.note.clear();s.page};if let Some(Page::Chat(id))=page{self.contact_load(Page::Chat(id));}},
            "group_meta"=>self.contact_ui.borrow_mut().group_meta=v.clone(),
            "member_chat"=>{
                let basic=number(&v["type"]["basic_group_id"]);let group=number(&v["type"]["supergroup_id"]);self.contact_ui.borrow_mut().chat=v.clone();
                if basic>0{self.contact_request(json!({"@type":"getBasicGroupFullInfo","basic_group_id":basic}),"members");}
                else if group>0{self.contact_request(json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"member_access");}
            },
            "member_access"=>{if v["can_get_members"]==true{self.contact_members_page();}else{self.contact_ui.borrow_mut().note="Telegram не разрешает получать участников этой группы.".into();}},
            "scope"=>self.contact_ui.borrow_mut().scope=clean_object(v),
            "scope_exceptions"=>{let mut s=self.contact_ui.borrow_mut();s.ids=v["chat_ids"].as_array().into_iter().flatten().map(number).filter(|id|*id!=0).take(1000).collect();},
            "contacts"=>{let mut s=self.contact_ui.borrow_mut();s.ids=v["user_ids"].as_array().into_iter().flatten().map(number).filter(|x|*x>0).collect();s.scroll=0;s.note=if s.ids.is_empty(){"Нет контактов".into()}else{String::new()};},
            "find_user"=>{let id=number(&v["id"]); if id>0{self.contact_open(Page::User(id),true);}},
            "find_chat"=>{let id=number(&v["type"]["user_id"]);if id>0{self.contact_open(Page::User(id),true);}else{self.contact_ui.borrow_mut().note="Это не личный аккаунт.".into();}},
            "private"=> { let id=number(&v["id"]); if id!=0{self.model.borrow_mut().chat_update(v);self.contact_close();self.jump(id,0,true);} },
            "messages"=>{
                let m=self.model.borrow();
                let mut s=self.contact_ui.borrow_mut();s.pending=false;let Some(Page::Messages(chat,filter))=s.page else{return true;};
                let protected_chat=m.ids.get(&chat).is_none_or(|&idx|m.chats[idx].private);
                let grid=media_grid(filter);
                if let Some(items)=v["messages"].as_array(){for raw in items{
                    let id=number(&raw["id"]);if id==0||s.results.iter().any(|r|matches!(r.action,Action::Jump(_,i) if i==id)){continue;}
                    let protected=protected_chat||raw["can_be_saved"]!=true;
                    let content=&raw["content"];
                    let concealed=content["is_secret"]==true||content["has_spoiler"]==true||!raw["self_destruct_type"].is_null()||!raw["ephemeral_content"].is_null();
                    let parsed=dialogs::message(raw);let sensitive=parsed.as_ref().is_some_and(rich::preview_sensitive);
                    let name=if protected{"Защищённое сообщение".into()}else if concealed{"Скрытое сообщение".into()}else{parsed.as_ref().map(|m|notice::preview(chat,&rich::preview_message(m))).unwrap_or_else(||"Сообщение".into())};
                    let mut r=row(name,local_date(number(&raw["date"])),Action::Jump(chat,id));
                    if grid&&!protected&&!concealed&&!sensitive&&!m.stream {
                        r.thumb=photo_thumbnail(raw);r.video=content["@type"]=="messageVideo";
                    }
                    s.results.push(r);
                }}
                let next=number(&v["next_from_message_id"]);s.next=if next==s.next{0}else{next};if s.results.is_empty(){s.note="Нет сообщений этой категории".into();}
            },
            "members"=>{
                let m=self.model.borrow();let mut s=self.contact_ui.borrow_mut();s.pending=false;
                let items=v["members"].as_array().map(Vec::as_slice).unwrap_or_default();
                let offset=s.next;
                for item in items {
                    let role=member_role(&item["status"]);let tag=item["tag"].as_str().filter(|s|!s.is_empty());
                    if let Some((is_chat,id))=sender(&item["member_id"]){
                        if s.results.iter().any(|r|if is_chat{matches!(r.action,Action::ChatIdentity(old) if old==id)}else{matches!(r.action,Action::User(old) if old==id)}){continue}
                        let detail=format!("{} · {role}{}",if is_chat{"От имени чата"}else{"Личный профиль"},tag.map(|v|format!(" · {v}")).unwrap_or_default());
                        let title=member_name(&m,is_chat,id);s.results.push(row(title,detail,if is_chat{Action::ChatIdentity(id)}else{Action::User(id)}));
                    }else{s.results.push(row("Недоступный участник",role,Action::None));}
                }
                s.next=if items.len()==100&&offset+100<number(&v["total_count"]){offset+100}else{0};
                s.note=if s.results.is_empty(){"Список недоступен или пуст".into()}else{format!("Показано {} участников",s.results.len())};
            },
            "privacy"=>{let mut s=self.contact_ui.borrow_mut();s.full=clean_object(v);s.note=if privacy_replace_base(v,"userPrivacySettingRuleAllowAll").is_some(){"Исключения сохраняются при изменении общего правила.".into()}else{"Особый порядок правил: общее правило только для просмотра.".into()};},
            "exception_contacts"=>{let mut s=self.contact_ui.borrow_mut();if v["@extra"]["query"].as_str().unwrap_or_default()!=s.exception_query{return true} s.ids=v["user_ids"].as_array().into_iter().flatten().map(number).filter(|id|*id>0).collect();s.scroll=0;},
            "privacy_check"=>{
                let extra=&v["@extra"];let setting=&extra["setting"];
                let same=v["rules"].is_array()&&v["rules"]==extra["before"]["rules"]&&extra["revision"].as_u64()==Some(self.contact_ui.borrow().privacy_revision);
                self.contact_ui.borrow_mut().pending=false;
                if !same{let page=self.contact_ui.borrow().page;match page{Some(Page::PrivacyEdit(..))=>self.contact_back(),Some(Page::Privacy(t))=>self.contact_load(Page::Privacy(t)),_=>{}}self.contact_ui.borrow_mut().note="Правила изменились; повторите выбор по свежему списку.".into();}
                else{self.contact_request(json!({"@type":"setUserPrivacySettingRules","setting":setting,"rules":extra["after"]}),"mutation");}
            },
            "default_ttl"=>self.contact_ui.borrow_mut().full=clean_object(v),
            "ttl_check"=>{
                let ex=&v["@extra"];self.contact_ui.borrow_mut().pending=false;
                if v["message_auto_delete_time"]!=ex["before"]{self.contact_load(Page::Server);self.contact_ui.borrow_mut().note="Таймер изменился. Повторите выбор.".into();}
                else{self.contact_request(json!({"@type":"setDefaultMessageAutoDeleteTime","message_auto_delete_time":{"@type":"messageAutoDeleteTime","message_auto_delete_time":ex["after"]}}),"mutation");}
            },
            "chat_ttl_check"=>{
                let ex=&v["@extra"];let id=number(&v["id"]);self.contact_ui.borrow_mut().pending=false;
                if id==0||id!=number(&ex["chat"])||v["message_auto_delete_time"]!=ex["before"]{self.contact_load(Page::Chat(number(&ex["chat"])));self.contact_ui.borrow_mut().note="Таймер изменился. Повторите выбор.".into();}
                else if v["type"]["@type"]=="chatTypePrivate"&&can_change_ttl(&self.model.borrow(),v,&Value::Null){self.contact_request(json!({"@type":"setChatMessageAutoDeleteTime","chat_id":id,"message_auto_delete_time":ex["after"]}),"mutation");}
                else if matches!(v["type"]["@type"].as_str(),Some("chatTypeBasicGroup"|"chatTypeSupergroup")){let me=self.model.borrow().me;self.contact_request_with(json!({"@type":"getChatMember","chat_id":id,"member_id":{"@type":"messageSenderUser","user_id":me}}),"chat_right_check",json!({"chat":id,"after":ex["after"],"me":me}));}
            },
            "chat_right_check"=>{let ex=&v["@extra"];self.contact_ui.borrow_mut().pending=false;if sender(&v["member_id"])==Some((false,number(&ex["me"])))&&group_data::status_allows(&v["status"],"can_change_info"){self.contact_request(json!({"@type":"setChatMessageAutoDeleteTime","chat_id":ex["chat"],"message_auto_delete_time":ex["after"]}),"mutation");}else{self.contact_ui.borrow_mut().note="Telegram больше не разрешает менять таймер чата.".into();}},
            "chat_mute_check"=>{
                let ex=&v["@extra"];let mut settings=v["notification_settings"].clone();self.contact_ui.borrow_mut().pending=false;
                let same=number(&v["id"])==number(&ex["chat"])&&settings["use_default_mute_for"]==ex["before_default"]&&(number(&settings["mute_for"])>0)==(number(&ex["before_mute"])>0);
                if same&&settings.is_object(){settings["use_default_mute_for"]=ex["after_default"].clone();settings["mute_for"]=ex["after_mute"].clone();self.contact_request(json!({"@type":"setChatNotificationSettings","chat_id":ex["chat"],"notification_settings":settings}),"mutation");}
                else{self.contact_ui.borrow_mut().chat=clean_object(v);self.contact_ui.borrow_mut().note="Уведомления изменились. Повторите выбор.".into();}
            },
            "scope_check"=>{
                let ex=&v["@extra"];let Some(field)=ex["field"].as_str()else{self.contact_ui.borrow_mut().pending=false;return true};
                self.contact_ui.borrow_mut().pending=false;
                let same=if field=="mute_for"{(number(&v[field])>0)==(number(&ex["before"])>0)}else{v[field]==ex["before"]};
                if !same{self.contact_ui.borrow_mut().scope=clean_object(v);self.contact_ui.borrow_mut().note="Настройка изменилась. Повторите выбор.".into();}
                else{let mut settings=clean_object(v);settings[field]=ex["after"].clone();self.contact_request(json!({"@type":"setScopeNotificationSettings","scope":ex["scope"],"notification_settings":settings}),"mutation");}
            },
            "mutation"=>{let page={let mut s=self.contact_ui.borrow_mut();s.note="Изменение принято Telegram".into();s.pending=false;if matches!(s.page,Some(Page::Sound(_)|Page::Reaction|Page::EmojiStatus)){s.generation=s.generation.wrapping_add(1);s.extras.clear();s.context=Value::Null;s.status_cursor=None;s.scroll=0;}s.page};if let Some(Page::PrivacyEdit(t,_,_))=page{self.contact_back();self.contact_ui.borrow_mut().note="Исключение обновлено Telegram.".into();if self.contact_ui.borrow().page!=Some(Page::Privacy(t)){self.contact_open(Page::Privacy(t),false);}}else if let Some(page)=page{self.contact_load(page);}},
            _=>{},
        }
        true
    }
    pub unsafe fn contact_tick(&self){
        let mut s=self.contact_ui.borrow_mut();let before=s.typing.len();s.typing.retain(|_,(stamp,_)|stamp.elapsed()<Duration::from_secs(6));
        let at=now();let mut expired=false;s.status.retain(|_,v|{let clear=v["@type"]=="userStatusOnline"&&number(&v["expires"])<=at;expired|=clear;!clear});
        if s.typing.is_empty()&&!s.status.values().any(|v|v["@type"]=="userStatusOnline"){KillTimer(self.hwnd,TIMER);}
        if before!=s.typing.len()||expired{let g=self.geo.get();InvalidateRect(self.hwnd,&g.rect(g.side,0,g.w-g.side,HEAD),0);}
    }
    pub fn contact_status(&self,m:&Model,chat:&model::Chat,kind:&str)->String{
        let s=self.contact_ui.borrow();let id=chat.real.as_ref().map(|d|d.id).unwrap_or_default();
        if let Some(((_,_,user),(_,action)))=s.typing.iter().filter(|((c,t,_),(stamp,_))|*c==id&&(*t==0||*t==chat.forum.active as i64)&&stamp.elapsed()<Duration::from_secs(6)).max_by_key(|(_, (stamp,_))|*stamp){
            return if chat.peer_user>0{action.clone()}else{format!("{} {}",user_label(m,*user),action)};
        }
        if m.connected&&chat.peer_user>0&&chat.peer_user!=m.me{if let Some(label)=s.status.get(&chat.peer_user).and_then(|v|status_label(v,now())){return label;}}
        kind.into()
    }
    fn contact_rows(&self,m:&Model,s:&State)->Vec<Row>{
        let Some(page)=s.page else{return vec![];};let mut r=vec![];
        match page{
            Page::Contacts=>{
                r.push(row("Найти пользователя","По @username или номеру телефона",Action::ContactSearch));
                r.extend(s.ids.iter().map(|id|row(user_label(m,*id),"Открыть профиль",Action::User(*id))));
            },
            Page::Chat(id)|Page::User(id)=>{
                let is_chat=matches!(page,Page::Chat(_));let user=number(&s.user["id"]);let title=if is_chat{s.chat["title"].as_str().unwrap_or("Чат").to_owned()}else{name(&s.user)};
                let tag=if s.user.is_null(){username(&s.group_meta)}else{username(&s.user)};r.push(row(title,tag,Action::None));
                let bio=s.full["bio"]["text"].as_str().or(s.group["description"].as_str()).unwrap_or("");
                if !bio.is_empty(){r.push(row("О себе",bio,Action::Detail(bio.to_owned())));}
                if user>0&&user!=m.me{
                    if s.user["type"]["@type"]=="userTypeRegular"&&s.full["can_be_called"]==true{r.push(row("Голосовой звонок","Позвонить в Telegram",Action::VoiceCall(user)));if s.full["supports_video_calls"]==true{r.push(row("Видеозвонок","Позвонить с камерой",Action::VideoCall(user)));}}
                    if s.user["type"]["@type"]=="userTypeRegular"&&s.user["have_access"]==true&&(s.user["is_contact"]==true||s.chat["type"]["@type"]=="chatTypePrivate"||m.ids.get(&user).and_then(|i|m.chats.get(*i)).is_some_and(|c|c.peer_user==user)){r.push(row("Секретный чат","Создать отдельный защищённый диалог",Action::SecretChat(user)));}
                    if !s.user.is_null()&&s.user["have_access"]==true{r.push(row("Фото профиля","Предыдущие доступные фото Telegram",Action::Photos(user)));}
                    if !is_chat&&m.ids.get(&user).is_some(){r.push(row("Истории","Истории пользователя Telegram",Action::Stories(user)));}
                    if !is_chat{r.push(row("Написать","Открыть личный чат",Action::Write(user)));}
                    if s.user["is_contact"]==true{r.push(row("Удалить из контактов","Контакт Telegram",Action::Remove(user)));}else if s.user["type"]["@type"]=="userTypeRegular"&&s.user["have_access"]==true{r.push(row("Добавить контакт","Без передачи своего телефона",Action::Add(user)));}
                    if !s.full.is_null(){r.push(row(if (if is_chat{&s.chat["block_list"]}else{&s.full["block_list"]})["@type"]!="blockListMain"{"Заблокировать"}else{"Разблокировать"},"В Telegram",Action::Block));}
                }
                if is_chat&&!s.chat.is_null(){
                    if let Some(local)=self.local_extra_row(m,id){r.push(row("Локальная метка",local.label.map_or("Без метки",|l|l.title()),Action::LocalLabel(id)));r.push(row("Локальная заметка",if local.note.is_empty(){"Добавить · только на этом устройстве".to_owned()}else{local.note},Action::LocalNote(id)));}
                    let group=matches!(s.chat["type"]["@type"].as_str(),Some("chatTypeSupergroup"|"chatTypeBasicGroup"));
                    if group&&(number(&s.chat["video_chat"]["group_call_id"])>0||group_data::status_allows(&s.group_meta["status"],"can_manage_video_chats")){r.push(row("Голосовой / видеочат","Открыть комнату Telegram",Action::GroupCall(id)));}
                    if s.chat["type"]["@type"]!="chatTypeSecret"{r.push(row("Истории","Доступные истории Telegram",Action::Stories(id)));}
                    if s.chat["can_be_reported"]==true&&id!=m.me{r.push(row("Пожаловаться","Отправить жалобу модераторам Telegram",Action::Report(id)));}
                    if s.chat["type"]["@type"]=="chatTypeSupergroup"{r.push(row(if s.chat["block_list"]["@type"]=="blockListMain"{"Разблокировать отправителя"}else{"Заблокировать отправителя"},"От имени этого чата · Telegram",Action::BlockChat(id)));}
                    if id!=m.me&&s.chat["notification_settings"].is_object(){r.push(row("Звук уведомлений","Для этого чата",Action::Sound(SoundTarget::Chat(id,false))));r.push(row("Звук историй","Для этого чата",Action::Sound(SoundTarget::Chat(id,true))));}
                    let pinned=s.chat["positions"].as_array().into_iter().flatten().any(|p|p["list"]==folders::list(m.folders.active)&&p["is_pinned"]==true);
                    r.push(row(if pinned{"Открепить чат"}else{"Закрепить чат"},"Только в текущей папке",Action::Pin));
                    if id!=m.me&&s.chat["notification_settings"].is_object()&&(s.chat["notification_settings"]["use_default_mute_for"]!=true||s.scope.is_object()){let n=&s.chat["notification_settings"];r.push(row(if effective_mute(n,&s.scope){"Включить уведомления"}else{"Отключить уведомления"},"Настройка Telegram, не Hadal",Action::Mute));if n["use_default_mute_for"]==false{r.push(row("Уведомления как в аккаунте","Убрать исключение этого чата",Action::MuteDefault));}}
                    if s.chat["message_auto_delete_time"].is_number()&&can_change_ttl(m,&s.chat,&s.group_meta){r.push(row("Автоудаление сообщений",ttl_label(number(&s.chat["message_auto_delete_time"])),Action::ChatTtl));}
                    r.push(row("Поиск по чату","Поиск сообщений",Action::Search));
                    for f in ["searchMessagesFilterPinned","searchMessagesFilterPhotoAndVideo","searchMessagesFilterDocument","searchMessagesFilterUrl","searchMessagesFilterVoiceNote"]{r.push(row(filter_name(f),"Открыть список",Action::List(id,f)));}
                    if s.group["members"].is_array()||s.group["can_get_members"]==true{r.push(row("Участники","Доступный список Telegram",Action::Members(id)));}
                }
            },
            Page::Own=>{
                if s.user.is_null(){r.push(row("Загрузка профиля…","",Action::None));return r;}
                r.push(row("Имя",name(&s.user),Action::Name));r.push(row("О себе",s.full["bio"]["text"].as_str().unwrap_or(""),Action::Bio));r.push(row("Имя пользователя",username(&s.user),Action::Username));r.push(row("Фото профиля","Выбрать локальный JPEG / PNG",Action::Avatar));
                r.push(row("Настройки Telegram","Уведомления и автоудаление на всех устройствах",Action::Server));r.push(row("Мои фото профиля","Просмотр и удаление выбранного фото",Action::Photos(m.me)));r.push(row("Истории контактов","Лента Telegram",Action::StoryIndex));if s.user["is_premium"]==true{r.push(row("Emoji-статус","Выбрать статус или срок",Action::EmojiStatus));}
                for t in ["userPrivacySettingShowStatus","userPrivacySettingShowProfilePhoto","userPrivacySettingShowPhoneNumber","userPrivacySettingShowBio","userPrivacySettingAllowCalls","userPrivacySettingAllowPeerToPeerCalls"]{r.push(row(privacy_name(t),"Правила и исключения Telegram",Action::Privacy(t)));}
            },
            Page::Messages(_,filter)=>{r.push(row(filter_name(filter),"Нажмите, чтобы перейти к сообщению",Action::None));r.extend(s.results.clone());if s.next!=0&&!s.pending{r.push(row("Ещё","Загрузить следующую страницу",Action::More));}},
            Page::Admins(_)=>{r.extend(s.results.clone());},
            Page::Members(_)=>{r.extend(s.results.clone());if s.next!=0&&!s.pending{r.push(row("Ещё","Загрузить следующих участников",Action::More));}},
            Page::Server=>{
                r.push(row("Уведомления аккаунта","Действуют во всех клиентах Telegram",Action::None));r.push(row("Заблокированные пользователи и чаты","Основной список Telegram",Action::Blocked(false)));r.push(row("Скрытые истории","Список блокировки историй",Action::Blocked(true)));r.push(row("Быстрая реакция","Стандартная реакция Telegram",Action::Reaction));
                for (n,t) in NOTIFICATION_SCOPES{r.push(row(n,"Уведомления и превью по умолчанию",Action::Scope(t)));}
                if s.full["message_auto_delete_time"].is_number(){r.push(row("Автоудаление в новых чатах",ttl_label(number(&s.full["message_auto_delete_time"])),Action::DefaultTtl));}
                else{r.push(row("Автоудаление в новых чатах","Загрузка текущего таймера…",Action::None));}
                for t in ["userPrivacySettingShowStatus","userPrivacySettingAllowCalls","userPrivacySettingAllowPeerToPeerCalls"]{r.push(row(privacy_name(t),"Правила Telegram",Action::Privacy(t)));}
            },
            Page::Scope(t)=>{
                r.push(row(scope_name(t),"Правила Telegram · исключения чатов сохраняются",Action::None));
                if s.scope["@type"]=="scopeNotificationSettings"{
                    r.push(row("Уведомления",if number(&s.scope["mute_for"])>0{"Выключены"}else{"Включены"},Action::ScopeMute));r.push(row("Звук уведомлений","Серверный звук по умолчанию",Action::Sound(SoundTarget::Scope(t,false))));r.push(row("Звук историй","Серверный звук историй",Action::Sound(SoundTarget::Scope(t,true))));
                    for (field,label) in [("show_preview","Текст уведомлений"),("disable_pinned_message_notifications","Не уведомлять о закреплениях"),("disable_mention_notifications","Не уведомлять об упоминаниях")]{if let Some(on)=s.scope[field].as_bool(){r.push(row(label,if on{"Включено"}else{"Выключено"},Action::ScopeBool(field)));}}
                }
                r.push(row("Исключения чатов","Индивидуальные правила Telegram",Action::None));
                for id in &s.ids {r.push(row(member_name(m,true,*id),"Открыть настройки этого чата",Action::ChatIdentity(*id)));}
            },
            Page::PrivacyEdit(_,kind,index)=>{
                let field=exception_field(kind).unwrap_or_default();let rule=index.and_then(|i|s.full["rules"].get(i));
                let ids=rule.and_then(|v|v[field].as_array()).map(Vec::as_slice).unwrap_or_default();
                r.push(row(privacy_rule_name(&json!({"@type":kind})),"Нажмите на исключение, чтобы удалить его",Action::None));
                for id in ids.iter().map(number){r.push(row(member_name(m,field=="chat_ids",id),"Удалить из этого правила…",Action::ExceptionMember(id,false)));}
                let query=s.exception_query.to_lowercase();let is_chat=field=="chat_ids";
                let mut candidates=if !is_chat{s.ids.clone()}else{vec![]};
                candidates.extend(m.chats.iter().filter_map(|c|{let d=c.real.as_ref()?;let id=if is_chat&&d.kind=="group"{d.id}else if !is_chat&&d.kind=="private"{c.peer_user}else{return None};let n=member_name(m,is_chat,id);if query.is_empty()||n.to_lowercase().contains(&query){Some(id)}else{None}}));
                candidates.sort_unstable();candidates.dedup();candidates.sort_by_cached_key(|id|member_name(m,is_chat,*id).to_lowercase());
                let count=s.full["rules"].as_array().into_iter().flatten().filter(|r|exception_field(r["@type"].as_str().unwrap_or(""))==Some(field)).map(|r|r[field].as_array().map_or(0,Vec::len)).sum::<usize>();let limit=if is_chat{20}else{1000};
                r.push(row("Добавить исключение",format!("{} · {count}/{limit}",if is_chat{"Из известных групп"}else{"Контакты и личные чаты"}),Action::None));
                r.push(row(if is_chat{"Поиск группы"}else{"Поиск контакта"},if query.is_empty(){"По названию/имени"}else{&s.exception_query},Action::ExceptionSearch));
                if count<limit{for id in candidates.into_iter().filter(|id|*id!=m.me&&*id!=0&&!s.full["rules"].as_array().is_some_and(|rules|rules.iter().any(|r|exception_field(r["@type"].as_str().unwrap_or(""))==Some(field)&&r[field].as_array().is_some_and(|ids|ids.iter().any(|x|number(x)==*id))))).take(1000){r.push(row(member_name(m,is_chat,id),"Добавить в это правило…",Action::ExceptionMember(id,true)));}}
            },
            Page::Privacy(t)=>{
                r.push(row(privacy_name(t),privacy_summary(&s.full),Action::None));
                let Some(rules)=s.full["rules"].as_array() else{return r;};
                if privacy_replace_base(&s.full,"userPrivacySettingRuleAllowAll").is_some(){
                    for (label,k) in [("Все","userPrivacySettingRuleAllowAll"),("Мои контакты","userPrivacySettingRuleAllowContacts"),("Никто","userPrivacySettingRuleRestrictAll")]{
                        let selected=privacy_base(&s.full)==Some(k)||(privacy_base(&s.full).is_none()&&k=="userPrivacySettingRuleRestrictAll");
                        r.push(row(label,if selected{"Текущее общее правило"}else{"Изменить, исключения останутся"},if selected{Action::None}else{Action::PrivacyChoice(k)}));
                    }
                }
                r.push(row("Правила и исключения","Применяются сверху вниз",Action::None));
                for (i,rule) in rules.iter().enumerate(){
                    let label=format!("{}. {}",i+1,privacy_rule_name(rule));
                    let count=rule["user_ids"].as_array().map_or(0,Vec::len)+rule["chat_ids"].as_array().map_or(0,Vec::len);
                    if let Some(kind)=exception_kind(rule){r.push(row(label,format!("{count} · изменить участников"),Action::PrivacyEdit(kind,Some(i))));}
                    else{r.push(row(label,"Правило Telegram",Action::None));}
                }
                for kind in EXCEPTION_KINDS{if !rules.iter().any(|r|r["@type"]==kind){r.push(row(format!("Добавить: {}",privacy_rule_name(&json!({"@type":kind}))),"Новое правило в начале списка",Action::PrivacyEdit(kind,None)));}}
            },
            _=>r.extend(self.extra_rows(m,s,page)),
        }
        if s.pending{r.push(row("Загрузка…","",Action::None));}r
    }
    pub unsafe fn draw_contacts(&self,p:&Pen,m:&Model){
        let s=self.contact_ui.borrow();let Some(page)=s.page else{return;};if m.stream{return;}
        if self.contact_overlay(){
            let g=p.g;let t=view::theme();let [x,y,w,h]=if is_channel_profile(&s){channel_area(g,&s)}else{profile_area(g)};let profile=page_is_profile(page);
            // Shade the live chat, including the sidebar; render true rounded
            // panel with no opaque corner squares over the existing window.
            let dc=CreateCompatibleDC(p.dc);let bmp=CreateCompatibleBitmap(p.dc,1,1);
            if !dc.is_null()&&!bmp.is_null(){let old=SelectObject(dc,bmp);SetPixel(dc,0,0,rgb(0));GdiAlphaBlend(p.dc,0,0,g.s(g.w),g.s(g.h),dc,0,0,1,1,BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:142,AlphaFormat:0});SelectObject(dc,old);}
            if !bmp.is_null(){DeleteObject(bmp);}if !dc.is_null(){DeleteDC(dc);}
            rounded_panel(p,x+2,y+5,w,h,0x080808);rounded_panel(p,x,y,w,h,t.base);
            if is_channel_profile(&s){self.draw_channel_profile(p,m,&s,[x,y,w,h]);return;}
            if !s.back.is_empty(){p.text(x+12,y+7,37,35,"‹",TITLE,t.ink,DT_CENTER);}
            p.text(x+50,y+7,w-100,35,panel_title(page),BOLD,t.ink,DT_CENTER);
            p.text(x+w-49,y+7,37,35,"×",TITLE,t.secondary,DT_CENTER);
            if profile {
                let photo=if matches!(page,Page::Chat(_)){media::avatar(&s.chat["photo"])}else{media::avatar(&s.user["profile_photo"])};
                let title=if let Page::Chat(id)=page{s.chat["title"].as_str().map(str::to_owned).or_else(||m.ids.get(&id).and_then(|&i|m.chats.get(i)).map(|c|c.name.clone())).unwrap_or_default()}else{name(&s.user)};
                let initials=title.split_whitespace().filter_map(|s|s.chars().next()).take(2).collect::<String>().to_uppercase();
                let pic=[x+(w-76)/2,y+47,76,76];
                p.pill(pic[0],pic[1],76,76,38,0x426e89,t.base);
                if !self.preferences.get().effective_avatars()||!photo.is_some_and(|f|self.avatar_preview(p,&f,pic)){p.text(pic[0],pic[1],76,76,&initials,TITLE,0xffffff,DT_CENTER);}
                let status=if s.user.is_object(){&s.user["emoji_status"]}else{&s.chat["emoji_status"]};let emoji=status_custom(status);if emoji!=0&&(number(&status["expiration_date"])==0||number(&status["expiration_date"])>now()){let badge=[pic[0]+54,pic[1]+54,26,26];p.pill(badge[0],badge[1],26,26,13,t.base,t.base);self.custom_emoji_preview(p,emoji,badge,t.base);}
                p.text(x+20,y+128,w-40,29,if title.is_empty(){"Загрузка…"}else{&title},TITLE,t.ink,DT_CENTER);
                let tag=if s.note.is_empty(){let username=if s.user.is_null(){username(&s.group_meta)}else{username(&s.user)};let uid=number(&s.user["id"]);let presence=if uid!=m.me&&m.connected{s.status.get(&uid).and_then(|v|status_label(v,now()))}else{None};let count=number(&s.group["member_count"]).max(number(&s.group_meta["member_count"]));if let Some(presence)=presence{if username.is_empty(){presence}else{format!("{username} · {presence}")}}else if count>0{format!("{count} участников{}",if username.is_empty(){String::new()}else{format!(" · {username}")})}else{username}}else{s.note.clone()};
                p.text(x+20,y+158,w-40,21,&tag,SUB,t.secondary,DT_CENTER);
            }else if !s.note.is_empty(){p.text(x+18,y+42,w-36,26,&s.note,SUB,t.secondary,DT_CENTER);}
            if matches!(page,Page::Photo(..)){self.extra_draw_photo(p,&s,[x,y,w,h]);return;}
            if page==Page::ChannelQr{draw_channel_qr(p,&s,[x,y,w,h]);return;}
            if page==Page::EmojiStatus{self.extra_draw_statuses(p,&s,[x,y,w,h]);return;}
            let rows=self.contact_rows(m,&s);let skip=profile_skip(page);let count=profile_visible(h,profile);let total=rows.len().saturating_sub(skip);let scroll=s.scroll.min(total.saturating_sub(count));let list_top=y+profile_list_top(profile);
            let shown=total.saturating_sub(scroll).min(count) as i32;
            if shown>0{p.pill(x+12,list_top,w-24,shown*PROFILE_ROW,10,t.field,t.base);}
            for (i,r) in rows.iter().skip(skip+scroll).take(count).enumerate(){let top=list_top+i as i32*PROFILE_ROW;
                if i>0{p.fill(x+57,top,w-80,1,t.line);}
                let actionable=!matches!(r.action,Action::None);let start=if actionable{58}else{26};
                if actionable&&!self.extra_row_icon(p,&s,r,[x+19,top+6,33,33]){p.text(x+16,top+3,35,PROFILE_ROW-6,row_glyph(&r.action),ICON,t.secondary,DT_CENTER);}
                let color=if matches!(r.action,Action::Block|Action::Remove(_)|Action::ExceptionMember(_,false)){0xf2a4a4}else{t.ink};
                p.text(x+start,top+2,w-start-40,23,&r.name,BOLD,color,0);p.text(x+start,top+25,w-start-40,19,&r.detail,SUB,t.secondary,0);
                if actionable{p.text(x+w-41,top,26,PROFILE_ROW,"›",NAME,t.secondary,DT_CENTER);}
            }
            if total>count {let track=(shown*PROFILE_ROW).max(PROFILE_ROW);let thumb=(track*count as i32/total as i32).max(16);let travel=track-thumb;let offset=(travel as i64*scroll as i64/total.saturating_sub(count).max(1) as i64) as i32;p.pill(x+w-8,list_top+offset,3,thumb,2,t.secondary,t.base);}
            return;
        }
        let g=p.g;let t=view::theme();let left=g.side+18;let w=g.w-left-18;let width=w.min(570);let x=left+(w-width)/2;
        p.fill(g.side,0,g.w-g.side,g.h,t.base);
        p.text(x,10,40,44,if s.back.is_empty(){"×"}else{"‹"},TITLE,t.ink,DT_CENTER);
        p.text(x+45,10,width-52,44,if let Page::Messages(_,f)=page{filter_name(f)}else{panel_title(page)},TITLE,t.ink,0);
        let photo=if matches!(page,Page::Chat(_)){media::avatar(&s.chat["photo"])}else{media::avatar(&s.user["profile_photo"])};
        if self.preferences.get().effective_avatars(){if let Some(photo)=photo{self.avatar_preview(p,&photo,[x+width-45,10,40,40]);}}
        p.text(x+4,56,width-8,28,&s.note,SUB,t.secondary,0);
        if let Page::Messages(_,filter)=page{self.draw_shared(p,m,&s,filter);return;}
        let rows=self.contact_rows(m,&s);let count=((g.h-90)/54).max(1) as usize;
        for (i,r) in rows.iter().skip(s.scroll).take(count).enumerate(){
            let y=90+i as i32*54;p.fill(x,y+53,width,1,t.line);
            p.text(x+8,y+3,width-34,24,&r.name,BOLD,t.ink,0);p.text(x+8,y+26,width-34,23,&r.detail,SUB,t.secondary,0);
            if !matches!(r.action,Action::None){p.text(x+width-27,y,27,53,"›",NAME,t.secondary,DT_CENTER);}
        }
    }
    unsafe fn draw_shared(&self,p:&Pen,m:&Model,s:&State,filter:&str){
        let grid=media_grid(filter);
        let a=MediaLayout::new(p.g,grid);let t=view::theme();
        for (i,(label,f)) in MEDIA_TABS.iter().enumerate(){
            let l=a.x+a.width*i as i32/MEDIA_TABS.len() as i32;
            let w=a.x+a.width*(i+1) as i32/MEDIA_TABS.len() as i32-l;
            p.pill(l+2,82,w-4,31,9,if filter==*f{t.picked}else{t.field},t.base);
            p.text(l+2,82,w-4,31,label,SUB,if filter==*f{t.ink}else{t.secondary},DT_CENTER);
        }
        let protected_chat=if let Some(Page::Messages(id,_))=s.page{m.ids.get(&id).is_none_or(|&i|m.chats[i].private)}else{true};
        let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));
        for (i,r) in s.results.iter().skip(scroll*a.cols).take(a.visible*a.cols).enumerate(){
            let x=a.x+(i%a.cols)as i32*a.cell_w;let y=a.top+(i/a.cols)as i32*a.cell_h;
            let rect=p.g.rect(x,y,a.cell_w,a.cell_h);
            if RectVisible(p.dc,&rect)==0{continue;}
            if grid {
                let w=a.cell_w-6;let h=a.cell_h-31;
                p.pill(x+3,y,w,h,7,t.field,t.base);
                let visible=!m.stream&&!protected_chat&&self.preferences.get().effective_thumbnails()&&r.thumb.as_ref().is_some_and(|f|self.preview(p,f,[x+3,y,w,h],7));
                if !visible{p.text(x+6,y,w-6,h,if protected_chat{"Защищённое сообщение"}else{&r.name},SUB,t.secondary,DT_CENTER);}
                if r.video{p.pill(x+7,y+6,25,22,6,t.base,t.field);p.text(x+7,y+6,25,22,"▶",SUB,t.ink,DT_CENTER);}
                p.text(x+5,y+h,a.cell_w-10,23,&r.detail,SMALL,t.secondary,DT_CENTER);
            }else{
                p.fill(x,y+a.cell_h-1,a.cell_w,1,t.line);
                p.text(x+8,y+3,a.cell_w-32,24,if protected_chat{"Защищённое сообщение"}else{&r.name},BOLD,t.ink,0);
                p.text(x+8,y+26,a.cell_w-32,23,&r.detail,SUB,t.secondary,0);
                p.text(x+a.cell_w-27,y,27,a.cell_h,"›",NAME,t.secondary,DT_CENTER);
            }
        }
        let at_end=(scroll+a.visible)*a.cols>=s.results.len();
        if s.pending||s.next!=0||!s.results.is_empty(){
            let label=if s.pending{"Загрузка…".into()}else if s.next!=0{format!("Показано {} · ещё",s.results.len())}else if at_end{"Больше результатов нет".into()}else{format!("Показано {}",s.results.len())};
            if s.next!=0&&!s.pending{p.pill(a.x+2,a.bottom+5,a.width-4,36,10,t.field,t.base);}
            p.text(a.x,a.bottom+5,a.width,34,&label,SUB,if s.next!=0{t.ink}else{t.soft},DT_CENTER);
        }
    }
    unsafe fn contact_switch_media(&self,id:i64,filter:&'static str){
        // Keep the original chat panel as the back destination, without
        // stacking all five media tabs as a sequence of nested screens.
        let back=std::mem::take(&mut self.contact_ui.borrow_mut().back);
        self.contact_open(Page::Messages(id,filter),false);
        self.contact_ui.borrow_mut().back=back;
    }
    pub unsafe fn contact_wheel(&self,x:i32,delta:i32)->bool{
        if !self.contact_is_open()||(!self.contact_overlay()&&x<self.geo.get().side){return false;}
        let page=self.contact_ui.borrow().page;
        if is_channel_profile(&self.contact_ui.borrow()){
            let mut s=self.contact_ui.borrow_mut();let h=channel_area(self.geo.get(),&s)[3];let max=channel_rows(&s).len().saturating_sub(channel_visible(h));s.scroll=if delta>0{s.scroll.saturating_sub(2)}else{(s.scroll+2).min(max)};drop(s);self.redraw();return true;
        }
        if page==Some(Page::ChannelQr){return true;}
        if page==Some(Page::EmojiStatus){self.extra_status_scroll(delta);return true}
        let (count,visible,step)=if let Some(Page::Messages(_,filter))=page{
            let grid=media_grid(filter);let a=MediaLayout::new(self.geo.get(),grid);
            (self.contact_ui.borrow().results.len().div_ceil(a.cols),a.visible,if grid{1}else{3})
        }else{let m=self.model.borrow();let n=self.contact_rows(&m,&self.contact_ui.borrow()).len();if let Some(p)=page.filter(|_|self.contact_overlay()){(n.saturating_sub(profile_skip(p)),profile_visible(profile_area(self.geo.get())[3],page_is_profile(p)),2)}else{(n,((self.geo.get().h-90)/54).max(1)as usize,3)}};
        let mut s=self.contact_ui.borrow_mut();s.scroll=if delta>0{s.scroll.saturating_sub(step)}else{(s.scroll+step).min(count.saturating_sub(visible))};drop(s);self.redraw();true
    }
    pub unsafe fn contact_click(&self,x:i32,y:i32)->bool{
        let g=self.geo.get();
        if self.contact_is_open(){
            if self.model.borrow().stream{self.contact_close();return false;}
            if self.contact_overlay(){let channel=is_channel_profile(&self.contact_ui.borrow());let [left,top,w,h]=if channel{channel_area(g,&self.contact_ui.borrow())}else{profile_area(g)};
                if x<left||x>=left+w||y<top||y>=top+h{self.contact_close();return true;}
                if y<top+46&&x>=left+w-52{self.contact_close();return true;}
                if y<top+46&&x<left+58&&!self.contact_ui.borrow().back.is_empty(){self.contact_back();return true;}
                if channel{
                    let action={let s=self.contact_ui.borrow();channel_items(&s,[left,top,w,h]).into_iter().find(|(_,r)|crate::composer_geometry::contains(*r,x,y)).map(|(r,_)|r.action)};
                    if let Some(action)=action{self.contact_action(action);}return true;
                }
                let profile_photo_user={let s=self.contact_ui.borrow();if s.page.is_some_and(page_is_profile)&&(top+47..top+123).contains(&y)&&(left+(w-76)/2..left+(w+76)/2).contains(&x){let user=number(&s.user["id"]);(user>0&&(s.user["have_access"]==true||s.page==Some(Page::Own))).then_some(user)}else{None}};
                if let Some(user)=profile_photo_user{self.contact_open(Page::Photos(user),true);return true;}
                let page=self.contact_ui.borrow().page;
                if matches!(page,Some(Page::Photo(..))){self.extra_photo_hit(x,y,[left,top,w,h]);return true;}
                if page==Some(Page::ChannelQr){let link={let s=self.contact_ui.borrow();(y>=top+h-58&&y<top+h-12&&x>=left+20&&x<left+w-20).then(||s.context["qr_link"].as_str().map(str::to_owned)).flatten()};if let Some(link)=link{self.contact_action(Action::ChannelCopy(link));}return true;}
                if page==Some(Page::EmojiStatus){self.extra_status_hit(x,y,[left,top,w,h]);return true;}
                let action={let m=self.model.borrow();let s=self.contact_ui.borrow();let page=s.page.unwrap();let list_top=top+profile_list_top(page_is_profile(page));let count=profile_visible(h,page_is_profile(page));let skip=profile_skip(page);let rows=self.contact_rows(&m,&s);let scroll=s.scroll.min(rows.len().saturating_sub(skip+count));
                    if y>=list_top&&y<list_top+count as i32*PROFILE_ROW&&x>=left+12&&x<left+w-12{rows.get(skip+scroll+((y-list_top)/PROFILE_ROW)as usize).map(|r|r.action.clone())}else{None}};
                if let Some(action)=action{self.contact_action(action);}
                return true;
            }
            if x<g.side{self.contact_close();return false;}
            let w=(g.w-g.side-36).min(570);let left=g.side+(g.w-g.side-w)/2;
            if y<55&&x>=left&&x<left+45{self.contact_back();return true;}
            let page=self.contact_ui.borrow().page;
            if let Some(Page::Messages(id,filter))=page{
                let a=MediaLayout::new(g,media_grid(filter));
                if let Some(tab)=a.tab(x,y){let f=MEDIA_TABS[tab].1;if filter!=f{self.contact_switch_media(id,f);}return true;}
                let action={let s=self.contact_ui.borrow();
                    if x>=a.x&&x<a.x+a.width&&y>=a.bottom&&y<g.h&&s.next!=0&&!s.pending{Some(Action::More)}
                    else{let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));a.slot(x,y,scroll).and_then(|i|s.results.get(i)).map(|r|r.action.clone())}
                };
                if let Some(action)=action{self.contact_action(action);}return true;
            }
            if y>=90&&x>=left&&x<left+w{let action={let m=self.model.borrow();let s=self.contact_ui.borrow();self.contact_rows(&m,&s).get(s.scroll+((y-90)/54)as usize).map(|x|x.action.clone())};if let Some(a)=action{self.contact_action(a);}}
            return true;
        }
        if x>g.side&&x<self.header_content_end(&self.model.borrow())&&y<HEAD&&self.contact_allowed(){let id=self.model.borrow().current_id();if let Some(id)=id{self.open_chat_profile(id);return true;}}
        false
    }
    unsafe fn contact_back(&self){
        self.cancel_profile_photo_view();
        let snapshot={let mut s=self.contact_ui.borrow_mut();s.qr=None;s.back.pop()};
        if let Some(snapshot)=snapshot{
            let page=snapshot.page;self.contact_ui.borrow_mut().restore(snapshot);if matches!(page,Page::Privacy(_)){self.contact_ui.borrow_mut().full=Value::Null;}
            self.sync_search_visibility();
            if matches!(page,Page::Chat(_)|Page::User(_)|Page::Own|Page::Privacy(_)|Page::Server|Page::Scope(_)){self.contact_load(page);}
            self.redraw();
        }else{self.contact_close();}
    }
    fn contact_prompt(&self,title:&str,hint:&str,max:usize)->Option<String>{let generation=self.contact_ui.borrow().generation;let profile=self.profile();self.busy.set(true);let v=modal::prompt(self.hwnd,title,hint,false,max);self.busy.set(self.locked.get());if self.locked.get()||self.profile()!=profile||self.contact_ui.borrow().generation!=generation{None}else{v}}
    fn contact_confirm(&self,title:&str,detail:&str)->bool{let generation=self.contact_ui.borrow().generation;let profile=self.profile();self.busy.set(true);let yes=modal::confirm(self.hwnd,title,detail,"Подтвердить");self.busy.set(self.locked.get());yes&&!self.locked.get()&&self.profile()==profile&&self.contact_ui.borrow().generation==generation}
    fn contact_privacy_checked(&self,setting:&str,before:&Value,after:Value){let revision=self.contact_ui.borrow().privacy_revision;self.contact_request_with(json!({"@type":"getUserPrivacySettingRules","setting":{"@type":setting}}),"privacy_check",json!({"setting":{"@type":setting},"before":before,"after":after,"revision":revision}));}
    unsafe fn contact_ttl_choice(&self,old:i64)->Option<i64>{
        let choices=[0,1,7,30,365];let mut rows=choices.iter().enumerate().map(|(i,d)|(i+1,format!("{}{}",if old==d*86400{"✓  "}else{"     "},ttl_label(d*86400)))).collect::<Vec<_>>();rows.push((6,"Другой срок (1–365 дней)…".into()));
        let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&rows,g.s((g.w-240)/2),g.s(g.h/2-80));self.busy.set(self.locked.get());
        if n==6{let days=self.contact_prompt("Автоудаление","Количество дней от 1 до 365",3)?.trim().parse::<i64>().ok()?;(1..=365).contains(&days).then_some(days*86400)}else{choices.get(n.checked_sub(1)?).map(|d|d*86400)}
    }
    unsafe fn contact_action(&self,a:Action){
        let (page,chat,user,full,scope)={let s=self.contact_ui.borrow();if s.pending{return;}(s.page,s.chat.clone(),s.user.clone(),s.full.clone(),s.scope.clone())};
        let id=number(&chat["id"]);let uid=number(&user["id"]);
        match a{
            Action::ChannelOpen(i)=>{self.contact_close();if self.model.borrow().current_id()!=Some(i){self.jump(i,0,true);}},
            Action::ChannelDiscussion(i)=>{if number(&self.contact_ui.borrow().group["linked_chat_id"])==i{self.contact_request(json!({"@type":"getChat","chat_id":i}),"private");}},
            Action::ChannelQr(link)=>{if let Some(qr)=crate::account_data::QrMatrix::from_channel_link(&link){self.contact_open(Page::ChannelQr,true);let mut s=self.contact_ui.borrow_mut();if s.page==Some(Page::ChannelQr){s.qr=Some(qr);s.context["qr_link"]=json!(link);}}},
            Action::ChannelCopy(link)=>{if let Err(e)=file_ui::clipboard(self.hwnd,&link){self.alert(&e);}},
            Action::ChannelLeave(i) if i==id=>{let member=channel_member(&self.contact_ui.borrow().group_meta["status"]);if member&&self.contact_confirm("Покинуть канал?","Вы отпишетесь от канала. История у других пользователей сохранится."){self.contact_request(json!({"@type":"leaveChat","chat_id":id}),"channel_left");}},
            Action::ChannelJoin(i) if i==id=>{if self.contact_confirm("Вступить в канал?","Подписаться на канал в Telegram?"){self.contact_request(json!({"@type":"joinChat","chat_id":id}),"channel_joined");}},
            Action::ChannelManage(i) if i==id=>{let allowed=channel_admin(&self.contact_ui.borrow().group_meta["status"]);if allowed{self.contact_close();self.open_channel_management(i);}},
            Action::ChannelMore(i) if i==id=>{
                let actions={let s=self.contact_ui.borrow();channel_more(&s)};
                let choices:Vec<_>=actions.iter().enumerate().map(|(i,r)|(i+1,r.name.clone())).collect();
                let gen=self.contact_ui.borrow().generation;let profile=self.profile();self.busy.set(true);let g=self.geo.get();let [x,y,w,_]=channel_area(g,&self.contact_ui.borrow());let n=popup::show_danger(self.hwnd,&choices,&[],g.s(x+w-180),g.s(y+233));self.busy.set(self.locked.get());
                if !self.locked.get()&&self.profile()==profile&&self.contact_ui.borrow().generation==gen{if let Some(r)=n.checked_sub(1).and_then(|i|actions.get(i)){self.contact_action(r.action.clone());}}
            },
            Action::ChannelMore(_)|Action::ChannelJoin(_)|Action::ChannelLeave(_)|Action::ChannelManage(_)=>{},
            Action::None=>{}, Action::LocalLabel(id)=>self.local_label_edit(id),Action::LocalNote(id)=>self.local_note_edit(id), Action::Detail(detail)=>self.alert(&detail),
            Action::User(i)=>self.contact_open(Page::User(i),true),
            Action::List(i,f)=>self.contact_open(Page::Messages(i,f),true),
            Action::Members(i)=>self.contact_open(Page::Members(i),true),
            Action::Admins(i)=>{let allowed=channel_admin(&self.contact_ui.borrow().group_meta["status"]);if allowed{self.contact_open(Page::Admins(i),true);}},
            Action::Privacy(t)=>self.contact_open(Page::Privacy(t),true),
            Action::ChatIdentity(i)=>self.contact_open(Page::Chat(i),true),
            Action::VoiceCall(i)=>{self.contact_close();self.start_voice_call(i);},
            Action::VideoCall(i)=>{self.contact_close();self.start_video_call(i);},Action::GroupCall(i)=>{self.contact_close();self.open_group_call(i);},Action::SecretChat(i)=>{self.contact_close();self.secret_create(i);},Action::Stories(i)=>{self.contact_close();self.story_chat(i);},Action::StoryIndex=>{self.contact_close();self.story_index(false);},
            Action::Server=>self.contact_open(Page::Server,true),Action::Scope(t)=>self.contact_open(Page::Scope(t),true),
            Action::PrivacyEdit(kind,index)=>if let Some(Page::Privacy(t))=page{
                self.contact_open(Page::PrivacyEdit(t,kind,index),true);self.contact_ui.borrow_mut().full=full;
            },
            Action::ExceptionSearch=>if let Some(Page::PrivacyEdit(_,kind,_))=page{let is_chat=exception_field(kind)==Some("chat_ids");if let Some(query)=self.contact_prompt(if is_chat{"Найти группу"}else{"Найти контакт"},"Имя или название; пусто — весь список",128){let mut s=self.contact_ui.borrow_mut();s.exception_query=query.trim().into();s.scroll=0;if !is_chat{s.ids.clear();}drop(s);if !is_chat{let req=if query.trim().is_empty(){json!({"@type":"getContacts"})}else{json!({"@type":"searchContacts","query":query.trim(),"limit":100})};self.contact_request_with(req,"exception_contacts",json!({"query":query.trim()}));}}},
            Action::ExceptionMember(member,add)=>if let Some(Page::PrivacyEdit(t,kind,index))=page{
                if let Some(next)=exception_edit(&full,index,kind,member,add){
                    let name=member_name(&self.model.borrow(),exception_field(kind)==Some("chat_ids"),member);
                    let detail=format!("{} · {}\n{}: {name}\nДругие правила сохраняются без изменения. Синхронизируется с Telegram.",privacy_name(t),privacy_rule_name(&json!({"@type":kind})),if add{"Добавить"}else{"Удалить"});
                    if self.contact_confirm("Изменить исключение?",&detail){self.contact_privacy_checked(t,&full,next);}
                }else{self.alert("Исключение уже есть или список изменился. Сначала удалите конфликтующее правило.");}
            },
            Action::ScopeMute|Action::ScopeBool(_)=>if let Some(Page::Scope(t))=page{
                let field=match a{Action::ScopeMute=>"mute_for",Action::ScopeBool(field)=>field,_=>unreachable!()};
                let next=if field=="mute_for"{json!(if number(&scope[field])>0{0}else{i32::MAX})}else if let Some(on)=scope[field].as_bool(){json!(!on)}else{return};
                if self.contact_confirm("Изменить настройку Telegram?",&format!("{} · изменение будет действовать на других устройствах, исключения конкретных чатов сохранятся.",scope_name(t))){
                    self.contact_request_with(json!({"@type":"getScopeNotificationSettings","scope":{"@type":t}}),"scope_check",json!({"scope":{"@type":t},"field":field,"before":scope[field],"after":next}));
                }
            },
            Action::DefaultTtl|Action::ChatTtl=>{
                let default=matches!(a,Action::DefaultTtl);let before=if default{&full["message_auto_delete_time"]}else{&chat["message_auto_delete_time"]};
                if !before.is_number()||(!default&&!can_change_ttl(&self.model.borrow(),&chat,&self.contact_ui.borrow().group_meta)){return}
                let Some(next)=self.contact_ttl_choice(number(before))else{return};
                if next==number(before){return}
                let detail=format!("{} → {}\n{} Сообщения, подпадающие под новый таймер, будут удаляться Telegram автоматически. Изменение действует на всех устройствах.",ttl_label(number(before)),ttl_label(next),if default{"Только новые чаты."}else{"Текущий чат."});
                if self.contact_confirm("Изменить автоудаление?",&detail){if default{self.contact_request_with(json!({"@type":"getDefaultMessageAutoDeleteTime"}),"ttl_check",json!({"before":before,"after":next}));}else{self.contact_request_with(json!({"@type":"getChat","chat_id":id}),"chat_ttl_check",json!({"chat":id,"before":before,"after":next}));}}
            },
            Action::More=>match page{Some(Page::Messages(i,f))=>self.contact_message_page(i,f),Some(Page::Members(_))=>self.contact_members_page(),Some(p)=>self.extra_more(p),_=>{}},
            Action::Jump(c,i)=>{self.contact_close();self.jump(c,i,true);},
            Action::Search=>{self.contact_close();if self.model.borrow().current_id()!=Some(id){self.jump(id,0,false);}if self.model.borrow().current_id()==Some(id){self.search_messages(false);}},
            Action::ContactSearch=>if let Some(q)=self.contact_prompt("Найти пользователя","Введите @username, телефон с кодом страны или имя контакта",128){let q=q.trim();if q.starts_with('@'){self.contact_request(json!({"@type":"searchPublicChat","username":q.trim_start_matches('@')}),"find_chat");}else if q.starts_with('+'){self.contact_request(json!({"@type":"searchUserByPhoneNumber","phone_number":q,"only_local":false}),"find_user");}else{self.contact_request(json!({"@type":"searchContacts","query":q,"limit":100}),"contacts");}},
            Action::Write(i)=>self.contact_request(json!({"@type":"createPrivateChat","user_id":i,"force":false}),"private"),
            Action::Add(i)=>{if let Some(n)=self.contact_prompt("Добавить контакт","Имя контакта в Telegram",64){if !n.trim().is_empty()&&self.contact_confirm("Добавить контакт","Сохранить контакт в Telegram? Ваш телефон не будет передан."){self.contact_request(json!({"@type":"addContact","user_id":i,"contact":{"@type":"importedContact","phone_number":"","first_name":n,"last_name":"","note":null},"share_phone_number":false}),"mutation");}}},
            Action::Remove(i)=>if self.contact_confirm("Удалить контакт","Удалить из контактов Telegram? История переписки сохранится."){self.contact_request(json!({"@type":"removeContacts","user_ids":[i]}),"mutation");},
            Action::Block if uid>0=>self.block_identity(false,uid,if id!=0{&chat["block_list"]}else{&full["block_list"]}),
            Action::BlockChat(chat_id) if id==chat_id=>self.block_identity(true,chat_id,&chat["block_list"]),
            Action::Pin if id!=0=>{let list=folders::list(self.model.borrow().folders.active);let pinned=chat["positions"].as_array().into_iter().flatten().any(|p|p["list"]==list&&p["is_pinned"]==true);self.contact_request(json!({"@type":"toggleChatIsPinned","chat_id":id,"chat_list":list,"is_pinned":!pinned}),"mutation");},
            Action::Mute|Action::MuteDefault if id!=0=>{let n=&chat["notification_settings"];let muted=effective_mute(n,&scope);let default=matches!(a,Action::MuteDefault);if self.contact_confirm("Уведомления чата",if default{"Убрать исключение Telegram и использовать правило аккаунта?"}else if muted{"Включить уведомления этого чата в Telegram?"}else{"Отключить уведомления этого чата в Telegram?"}){self.contact_request_with(json!({"@type":"getChat","chat_id":id}),"chat_mute_check",json!({"chat":id,"before_default":n["use_default_mute_for"],"before_mute":n["mute_for"],"after_default":default,"after_mute":if default||muted{0}else{i32::MAX}}));}},
            Action::Name=>if let Some(first)=self.contact_prompt("Имя","Имя в Telegram (не имя локального профиля)",64){if let Some(last)=self.contact_prompt("Фамилия","Фамилия в Telegram; можно оставить пустой",64){if !first.trim().is_empty()&&self.contact_confirm("Сохранить имя",&format!("{first} {last}")){self.contact_request(json!({"@type":"setName","first_name":first,"last_name":last}),"mutation");}}},
            Action::Bio=>if let Some(bio)=self.contact_prompt("О себе","Новый текст (пусто — удалить)",140){if self.contact_confirm("Сохранить описание",&bio){self.contact_request(json!({"@type":"setBio","bio":bio}),"mutation");}},
            Action::Username=>if let Some(un)=self.contact_prompt("Имя пользователя","Без @; пусто — удалить",32){if self.contact_confirm("Изменить username","Изменить публичное имя пользователя Telegram?"){self.contact_request(json!({"@type":"setUsername","username":un.trim_start_matches('@')}),"mutation");}},
            Action::Avatar=>{self.busy.set(true);let file=file_ui::pick(self.hwnd);self.busy.set(false);if let Ok(Some(paths))=file{if paths.len()==1{let path=&paths[0];let ext=std::path::Path::new(path).extension().and_then(|x|x.to_str()).unwrap_or("").to_ascii_lowercase();if matches!(ext.as_str(),"jpg"|"jpeg"|"png")&&self.contact_confirm("Фото профиля",&format!("Отправить выбранное фото в Telegram?\n{path}")){self.contact_request(json!({"@type":"setProfilePhoto","photo":{"@type":"inputChatPhotoStatic","photo":{"@type":"inputFileLocal","path":path}},"is_public":false}),"mutation");}else if !matches!(ext.as_str(),"jpg"|"jpeg"|"png"){self.alert("Выберите JPEG или PNG.");}}else{self.alert("Выберите один файл.");}}},
            Action::PrivacyChoice(k)=>if let Some(Page::Privacy(t))=page{
                if let Some(rules)=privacy_replace_base(&full,k){
                    let detail=format!("{}
Было: {}
Станет: {}
Явные исключения остаются без изменений.",privacy_name(t),privacy_summary(&full),privacy_summary(&rules));
                    if self.contact_confirm("Изменить приватность",&detail){self.contact_privacy_checked(t,&full,rules);}
                }else{self.alert("Особая последовательность правил. Hadal не будет изменять или удалять исключения.");}
            },
            other=>self.extra_action(other,page),
        }
        self.redraw();
    }
    pub unsafe fn contact_key(&self,key:u16,_ctrl:bool)->bool{
        if !self.contact_is_open(){return false;}
        if self.model.borrow().stream{self.contact_close();return false;}
        let page=self.contact_ui.borrow().page;if page==Some(Page::EmojiStatus)&&self.extra_status_key(key){return true}
        if matches!(self.contact_ui.borrow().page,Some(Page::Photo(..)))&&matches!(key,VK_LEFT|VK_RIGHT){let page=self.contact_ui.borrow().page;self.extra_action(Action::PhotoStep(if key==VK_LEFT{-1}else{1}),page);return true}
        match key{VK_ESCAPE=>self.contact_back(),VK_UP|VK_PRIOR=>{self.contact_wheel(self.geo.get().side,120);},VK_DOWN|VK_NEXT=>{self.contact_wheel(self.geo.get().side,-120);},_=>{}}
        true
    }
    pub unsafe fn contact_draft_changed(&self){
        if self.updating.get(){return}
        let Ok(m)=self.model.try_borrow()else{return};let chat=m.current_id();
        let current=chat.and_then(|id|self.contact_draft(&m,m.active).map(|preview|(id,preview)));
        let mut state=self.contact_ui.borrow_mut();if state.active_draft==current{return}state.active_draft=current;drop(state);
        let g=self.geo.get();let limit=((g.h-TOP).max(0)/crate::model::chat_row_height()+1)as usize;
        if let Some(row)=m.filtered().skip(m.first).take(limit).position(|i|i==m.active){let y=TOP+row as i32*crate::model::chat_row_height();InvalidateRect(self.hwnd,&g.rect(0,y,g.side,crate::model::chat_row_height()),0);}
    }
    pub unsafe fn contact_draft(&self,m:&Model,idx:usize)->Option<String>{
        if m.stream||m.demo||!m.ready||self.locked.get(){return None;}
        let c=m.chats.get(idx)?;let id=c.real.as_ref()?.id;
        let r=self.resume.borrow();let safe=!c.private&&!m.bot&&r.dev_archive.policy.allowed(id);
        if idx==m.active{
            let ui=self.ui.borrow();let files=ui.uploads.len();
            if ui.edit.is_none()&&(GetWindowTextLengthW(self.editor)>0||files>0){
                if !safe||c.forum.active!=0{return Some("Черновик".into())}
                let snapshot=crate::editor_snapshot::read(self.editor);
                return Some(crate::resume::Resume::draft_excerpt(id,m.me,&snapshot.text,&ui.format,files))
            }
            // The empty active editor is authoritative even before the next
            // durable stash. Other topics may still have independent drafts.
            if ui.edit.is_none(){return r.contains_unsent_except(id,Some(c.forum.active)).then(||"Черновик".into())}
        }
        r.inactive_draft_excerpt(id,m.me,safe)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn privacy_status_is_not_invented(){assert_eq!(status_label(&json!({"@type":"userStatusEmpty"}),100),None);assert_eq!(status_label(&json!({"@type":"userStatusOnline","expires":99}),100),None);assert_eq!(status_label(&json!({"@type":"userStatusRecently"}),100).as_deref(),Some("Был(а) недавно"));}
    #[test]fn actions_are_explicit(){assert_eq!(action_label(&json!({"@type":"chatActionCancel"})),None);assert_eq!(action_label(&json!({"@type":"chatActionRecordingVoiceNote"})),Some("записывает голосовое…"));}
    #[test]fn privacy_base_preserves_exceptions_and_order(){
        let full=json!({"rules":[{"@type":"userPrivacySettingRuleAllowUsers","user_ids":[9]},{"@type":"userPrivacySettingRuleRestrictChatMembers","chat_ids":[-1]},{"@type":"userPrivacySettingRuleAllowContacts"},{"@type":"userPrivacySettingRuleRestrictAll"}]});
        let next=privacy_replace_base(&full,"userPrivacySettingRuleAllowAll").unwrap();
        assert_eq!(next["rules"][0],full["rules"][0]);assert_eq!(next["rules"][1],full["rules"][1]);assert_eq!(next["rules"].as_array().unwrap().len(),3);
        assert!(privacy_replace_base(&json!({"rules":[{"@type":"userPrivacySettingRuleAllowContacts"},{"@type":"userPrivacySettingRuleRestrictUsers","user_ids":[9]}]}),"userPrivacySettingRuleAllowAll").is_none());
    }
    #[test]fn profile_layout_keeps_rows_inside_at_minimum_size(){for dpi in [96,120,144]{let g=Geo::from_pixels(710*dpi/96,465*dpi/96,dpi);let [x,y,w,h]=profile_area(g);assert!(x>=0&&y>=0&&x+w<=g.w&&y+h<=g.h);for kind in [true,false]{assert!(profile_list_top(kind)+profile_visible(h,kind) as i32*PROFILE_ROW<=h-10);}}}
    #[test]fn grid_layout_hit_matches_columns(){
        let g=Geo::from_pixels(1440,900,96);let a=MediaLayout::new(g,true);
        assert_eq!(a.slot(a.x+a.cell_w+2,a.top+2,1),Some(a.cols+1));
        assert_eq!(a.slot(a.x+2,a.bottom,0),None);
    }
    #[test]fn protected_and_single_size_photos_never_supply_thumbnails(){
        let file=|id|json!({"@type":"file","id":id,"size":128});
        let mut raw=json!({"can_be_saved":true,"content":{"@type":"messagePhoto","photo":{"sizes":[{"type":"x","width":900,"height":700,"photo":file(1)}]}}});
        assert!(photo_thumbnail(&raw).is_none());
        raw["content"]["photo"]["sizes"].as_array_mut().unwrap().push(json!({"type":"m","width":220,"height":180,"photo":file(2)}));
        assert_eq!(photo_thumbnail(&raw).map(|f|f.id),Some(2));
        raw["can_be_saved"]=json!(false);assert!(photo_thumbnail(&raw).is_none());
    }
}

impl App{
    pub(crate) fn accessible_contacts(&self)->Vec<(String,String,[i32;4])>{
        let s=self.contact_ui.borrow();let Some(page)=s.page else{return vec![]};
        let m=self.model.borrow();if m.stream{return vec![]}
        let g=self.geo.get();let gen=s.generation;let mut out=Vec::new();
        let mut add=|id:String,label:String,rect:[i32;4]|out.push((format!("contact:{gen}:{id}"),label,rect));
        if self.contact_overlay(){
            let [x,y,w,h]=if is_channel_profile(&s){channel_area(g,&s)}else{profile_area(g)};let profile=page_is_profile(page);
            add("close".into(),"Закрыть".into(),[x+w-49,y+7,37,35]);
            if !s.back.is_empty(){add("back".into(),"Назад".into(),[x+12,y+7,37,35]);}
            if is_channel_profile(&s){
                for (i,(r,rect)) in channel_items(&s,[x,y,w,h]).into_iter().enumerate(){if !matches!(r.action,Action::None){add(format!("channel:{i}"),format!("{} {}",r.name,r.detail),rect);}}
                return out
            }
            if profile&&number(&s.user["id"])>0&&(s.user["have_access"]==true||page==Page::Own){add("photo".into(),"Фотографии профиля".into(),[x+(w-76)/2,y+47,76,76]);}
            if page==Page::ChannelQr{add("qr-copy".into(),"Копировать ссылку".into(),[x+20,y+h-58,w-40,46]);return out;}
            if page==Page::EmojiStatus{
                for (id,label,r) in self.accessible_status_items(&s,[x,y,w,h]){add(id,label,r);}
                return out
            }
            if let Page::Photo(user,_)=page{
                if !s.pending{
                    add("photo-prev".into(),"Предыдущее фото".into(),[x+8,y+h/2-18,32,36]);
                    add("photo-next".into(),"Следующее фото".into(),[x+w-40,y+h/2-18,32,36]);
                    if user==m.me&&!s.full.is_null(){add("photo-delete".into(),"Удалить это фото".into(),[x+18,y+h-48,w-36,33]);}
                }
                return out
            }
            let rows=self.contact_rows(&m,&s);let skip=profile_skip(page);let count=profile_visible(h,profile);let scroll=s.scroll.min(rows.len().saturating_sub(skip+count));let top=y+profile_list_top(profile);
            for (i,r) in rows.iter().skip(skip+scroll).take(count).enumerate(){if !matches!(r.action,Action::None){add(format!("row:{}",i+skip+scroll),format!("{} — {}",r.name,r.detail),[x+12,top+i as i32*PROFILE_ROW,w-24,PROFILE_ROW]);}}
        }else{
            let w=(g.w-g.side-36).min(570);let x=g.side+(g.w-g.side-w)/2;
            add("back".into(),"Назад".into(),[x,10,40,44]);
            if let Page::Messages(id,filter)=page{
                let a=MediaLayout::new(g,media_grid(filter));
                for (i,(label,_)) in MEDIA_TABS.iter().enumerate(){let l=a.x+a.width*i as i32/MEDIA_TABS.len()as i32;let w=a.x+a.width*(i+1)as i32/MEDIA_TABS.len()as i32-l;add(format!("media-tab:{i}"),(*label).into(),[l,82,w,31]);}
                let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));
                let protected=m.ids.get(&id).is_none_or(|i|m.chats[*i].private);
                for (i,r) in s.results.iter().skip(scroll*a.cols).take(a.visible*a.cols).enumerate(){add(format!("media:{}",scroll*a.cols+i),if protected{"Защищённое сообщение".into()}else{r.name.clone()},[a.x+(i%a.cols)as i32*a.cell_w,a.top+(i/a.cols)as i32*a.cell_h,a.cell_w,a.cell_h]);}
                if s.next!=0&&!s.pending{add("more".into(),"Загрузить ещё".into(),[a.x,a.bottom+5,a.width,34]);}
            }else{
                let count=((g.h-90)/54).max(1)as usize;
                for (i,r) in self.contact_rows(&m,&s).iter().skip(s.scroll).take(count).enumerate(){if !matches!(r.action,Action::None){add(format!("row:{}",s.scroll+i),format!("{} — {}",r.name,r.detail),[x,90+i as i32*54,w,53]);}}
            }
        }
        out
    }
    pub(crate) fn accessible_chat_profile(&self)->bool{self.contact_allowed()}
}

#[cfg(test)]
impl App{
    pub(crate) fn fixture_channel_profile(&self,owner:bool){
        let status=if owner{json!({"@type":"chatMemberStatusCreator","is_member":true})}else{json!({"@type":"chatMemberStatusMember"})};
        self.contact_ui.replace(State{page:Some(Page::Chat(-701)),chat:json!({"id":-701,"title":"Hadal · тестовый канал","type":{"@type":"chatTypeSupergroup","supergroup_id":701,"is_channel":true},"can_be_reported":!owner,"notification_settings":{"use_default_mute_for":false,"mute_for":0}}),group:json!({"description":"Тестовый канал для проверки интерфейса","member_count":37,"administrator_count":3,"can_get_members":owner,"can_get_star_revenue_statistics":owner,"linked_chat_id":-702}),group_meta:json!({"status":status,"usernames":{"active_usernames":["hadal_fixture"]}}),context:json!({"channel_counts":[540,43,10,178,45,10,4],"channel_stars":{"star_count":136,"nanostar_count":0}}),..Default::default()});
    }
}
