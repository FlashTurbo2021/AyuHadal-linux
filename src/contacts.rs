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
#[path="contact_layout.rs"] mod layout;
use layout::*;
use group_data::MemberFailure;
pub const TIMER: usize = crate::timer_ids::CONTACT;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page { Chat(i64), User(i64), Own, Contacts, Messages(i64, &'static str), Members(i64), Admins(i64), ChannelQr, Privacy(&'static str), PrivacyEdit(&'static str,&'static str,Option<usize>), Server, Scope(&'static str), Blocked(bool), Photos(i64), Photo(i64,i64), Sound(SoundTarget), Reaction, EmojiStatus, Report(i64) }
#[derive(Clone)]
enum Action {
    None, LocalLabel(i64), LocalNote(i64), Detail(String), Search, User(i64), ContactSearch, Write(i64), Add(i64), Remove(i64),
    RetryMembers, AllContacts,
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
    tile_widths:Cell<Option<((i32,u16,usize),[i32;4])>>,
    buttons:RefCell<Vec<[i32;4]>>,
    hover:Cell<Option<[i32;4]>>,
    member_failure:Option<MemberFailure>,
    status: HashMap<i64, Value>,
    typing: HashMap<(i64,i64,i64),(Instant,String)>,
}
// Navigation state is retained only inside the current account and bounded.
struct PanelSnapshot {
    page:Page, scroll:usize, chat:Value,user:Value,full:Value,group:Value,
    member_failure:Option<MemberFailure>,
    scope:Value,group_meta:Value,ids:Vec<i64>,results:Vec<Row>,next:i64,note:String,exception_query:String,extras:Vec<Value>,context:Value,
}
impl State {
    fn snapshot(&mut self)->Option<PanelSnapshot>{
        let page=self.page?;
        Some(PanelSnapshot{page,scroll:self.scroll,member_failure:self.member_failure.take(),
            chat:std::mem::take(&mut self.chat),user:std::mem::take(&mut self.user),
            full:std::mem::take(&mut self.full),group:std::mem::take(&mut self.group),
            scope:std::mem::take(&mut self.scope),group_meta:std::mem::take(&mut self.group_meta),
            ids:std::mem::take(&mut self.ids),results:std::mem::take(&mut self.results),
            next:self.next,note:std::mem::take(&mut self.note),exception_query:std::mem::take(&mut self.exception_query),extras:std::mem::take(&mut self.extras),context:std::mem::take(&mut self.context)})
    }
    fn restore(&mut self,s:PanelSnapshot){
        self.page=Some(s.page);self.generation=self.generation.wrapping_add(1);self.pending=false;self.member_failure=s.member_failure;self.reset_buttons();
        self.scroll=s.scroll;self.chat=s.chat;self.user=s.user;self.full=s.full;self.group=s.group;
        self.scope=s.scope;self.group_meta=s.group_meta;self.ids=s.ids;self.results=s.results;
        self.next=s.next;self.note=s.note;self.exception_query=s.exception_query;self.extras=s.extras;self.context=s.context;
    }
}
const MEDIA_TABS:[(&str,&str);5]=[
    ("Медиа","searchMessagesFilterPhotoAndVideo"),("Файлы","searchMessagesFilterDocument"),
    ("Ссылки","searchMessagesFilterUrl"),("Голосовые","searchMessagesFilterVoiceNote"),
    ("Закреплённые","searchMessagesFilterPinned")
];
struct MediaLayout{ x:i32,width:i32,cols:usize,cell_w:i32,cell_h:i32,top:i32,bottom:i32,visible:usize }
impl MediaLayout{
    fn new(g:Geo,grid:bool)->Self{
        let width=(g.w-g.side-36).min(570);let x=g.side+(g.w-g.side-width)/2;
        let cols=if grid{(width/128).clamp(2,4) as usize}else{1};
        let cell_w=width/cols as i32;
        let cell_h=if grid{(cell_w-6).min(134)+30}else{profile_row()};
        let top=if width*100<428*visual_system::text_scale()as i32{128}else{92};
        let bottom=g.h-48;
        let visible=((bottom-top)/cell_h).max(1) as usize;
        Self{x,width,cols,cell_w,cell_h,top,bottom,visible}
    }
    // The control labels vary greatly in length. Keep one compact row when
    // all fit and two rows on narrow or large-text layouts. Drawing, hit tests
    // and accessibility all use the same bounds, including the 4 DIP gap.
    fn tab_rect(&self,i:usize)->[i32;4]{
        let (offset,end,span,y)=if self.top==128{
            if i<3{(i as i32,i as i32+1,3,56)}else{(i as i32-3,i as i32-2,2,92)}
        }else{
            let bounds=[0,66,134,208,302,428];
            (bounds[i],bounds[i+1],428,56)
        };
        let left=self.x+self.width*offset/span;
        [left+2,y,self.x+self.width*end/span-left-4,32]
    }
    fn tab(&self,x:i32,y:i32)->Option<usize>{
        (0..MEDIA_TABS.len()).find(|&i|composer_geometry::contains(self.tab_rect(i),x,y))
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
fn profile_row()->i32{if visual_system::text_scale()>110{46}else{40}}
fn profile_area(g:Geo)->[i32;4]{let w=(g.w-40).clamp(280,480);let h=(g.h-32).clamp(280,656);[(g.w-w)/2,(g.h-h)/2,w,h]}
fn profile_list_top(profile:bool)->i32{if profile{72}else{68}}
fn profile_visible(h:i32,profile:bool)->usize{((h-profile_list_top(profile)-12)/profile_row()).max(1)as usize}
fn member_list_top(s:&State)->i32{if s.note.is_empty(){56}else{profile_list_top(false)}}
fn profile_panel(g:Geo,s:&State)->[i32;4]{
    let [x,y,w,h]=profile_area(g);
    if !matches!(s.page,Some(Page::Members(_)|Page::Admins(_))){return [x,y,w,h]}
    let rows=s.results.len()+usize::from(s.pending||s.member_failure.is_some_and(MemberFailure::retry)||s.next!=0);
    let extent=(member_list_top(s)+profile_row()*rows as i32+12).min(h);
    [x,(g.h-extent)/2,w,extent]
}
fn profile_photo(x:i32,y:i32,s:&State)->[i32;4]{[x+if s.back.is_empty(){16}else{56},y+12,48,48]}
fn profile_skip(page:Page)->usize{usize::from(matches!(page,Page::Chat(_)|Page::User(_)))}
fn row_glyph(action:&Action)->&'static str{match action{
    Action::RetryMembers=>"\u{e72c}",Action::AllContacts=>"\u{e8d4}",Action::Report(_)=>"\u{e783}",Action::GroupCall(_)|Action::VideoCall(_)=>"\u{e714}",
    Action::LocalLabel(_)=>"\u{e8ec}",Action::LocalNote(_)=>"\u{e70b}",Action::Stories(_)|Action::StoryIndex=>"\u{e8b1}",Action::Detail(_)=>"\u{e946}",Action::More=>"\u{e70d}",
    Action::Write(_)=>"\u{e8bd}",Action::VoiceCall(_)=>"\u{e717}",Action::Mute|Action::MuteDefault|Action::ScopeMute|Action::Scope(_)=>"\u{ea8f}",Action::Pin=>"\u{e718}",Action::Search|Action::ContactSearch|Action::ExceptionSearch=>"\u{e721}",Action::List(_,"searchMessagesFilterPhotoAndVideo")|Action::Avatar=>"\u{eb9f}",Action::List(_,"searchMessagesFilterUrl")=>"\u{e71b}",Action::List(_,"searchMessagesFilterPinned")=>"\u{e718}",Action::List(_,_)=>"\u{e8a5}",Action::Members(_)|Action::User(_)|Action::ChatIdentity(_)=>"\u{e716}",Action::Block=>"\u{e72e}",Action::Add(_)|Action::ExceptionMember(_,true)=>"\u{e710}",Action::Remove(_)|Action::ExceptionMember(_,false)=>"\u{e74d}",Action::Server=>"\u{e713}",Action::ChatTtl|Action::DefaultTtl=>"\u{e823}",Action::Privacy(_)|Action::PrivacyChoice(_)|Action::PrivacyEdit(_,_)=>"\u{e72e}",_=>"\u{e70b}",
}}
unsafe fn rounded_panel(p:&Pen,x:i32,y:i32,w:i32,h:i32,color:u32){let g=p.g;let old_brush=SelectObject(p.dc,GetStockObject(DC_BRUSH));let old_pen=SelectObject(p.dc,GetStockObject(NULL_PEN));SetDCBrushColor(p.dc,rgb(color));RoundRect(p.dc,g.s(x),g.s(y),g.s(x+w),g.s(y+h),g.s(40),g.s(40));SelectObject(p.dc,old_pen);SelectObject(p.dc,old_brush);}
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
        let mut s=self.contact_ui.borrow_mut();s.reset_buttons();s.member_failure=None;s.page=None;s.back.clear();s.generation=s.generation.wrapping_add(1);s.chat=Value::Null;s.user=Value::Null;s.full=Value::Null;s.group=Value::Null;s.scope=Value::Null;s.group_meta=Value::Null;s.results.clear();s.ids.clear();s.extras.clear();s.context=Value::Null;s.qr=None;drop(s);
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
            s.reset_buttons();s.member_failure=None;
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
        if !self.send(req){
            let mut s=self.contact_ui.borrow_mut();
            if matches!(kind,"member_chat"|"member_access"|"members"|"channel_admins"){
                s.members_failed(MemberFailure::Offline);
            }else{
                s.note="Нет соединения с Telegram. Повторите после подключения.".into();
                if begins_pending||matches!(kind,"extra_blocked"|"extra_photos"|"messages"){s.pending=false;}
            }
        }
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
            Page::Admins(id)=>{self.contact_ui.borrow_mut().pending=true;self.contact_request(json!({"@type":"getChatAdministrators","chat_id":id}),"channel_admins");},
            Page::Members(id)=>{self.contact_ui.borrow_mut().pending=true;self.contact_request(json!({"@type":"getChat","chat_id":id}),"member_chat");},
            Page::ChannelQr=>{},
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
        let group={
            let mut s=self.contact_ui.borrow_mut();
            if s.pending||s.member_failure==Some(MemberFailure::Denied){return}
            s.pending=true;
            number(&s.chat["type"]["supergroup_id"])
        };
        self.contact_request(json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"member_access");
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
        if ty=="updateSupergroupFullInfo"{
            let mut s=self.contact_ui.borrow_mut();
            let id=number(&v["supergroup_id"]);
            if id!=0{s.apply_member_access(id,&v["supergroup_full_info"]);}
        }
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
        if ty=="error"&&matches!(kind,"member_chat"|"member_access"|"members"|"channel_admins"){
            self.contact_ui.borrow_mut().members_failed(MemberFailure::from_response(v));self.redraw();return true
        }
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
            "channel_admins"=>{
                let m=self.model.borrow();
                let mut s=self.contact_ui.borrow_mut();
                if ty!="chatAdministrators"||!v["administrators"].is_array(){s.members_failed(MemberFailure::Temporary);}
                else{
                    s.pending=false;s.member_failure=None;
                    s.results=v["administrators"].as_array().into_iter().flatten().take(1000).filter_map(|a|{
                        let id=number(&a["user_id"]);
                        (id>0).then(||row(user_label(&m,id),if a["is_owner"]==true{"Владелец"}else{a["custom_title"].as_str().filter(|v|!v.is_empty()).unwrap_or("Администратор")},Action::User(id)))
                    }).collect();
                    s.note=if s.results.is_empty(){"Список администраторов пуст".into()}else{format!("Показано {}",s.results.len())};
                }
            },
            "channel_left"=>{self.contact_close();},
            "channel_joined"=>{let page={let mut s=self.contact_ui.borrow_mut();s.pending=false;s.note.clear();s.page};if let Some(Page::Chat(id))=page{self.contact_load(Page::Chat(id));}},
            "group_meta"=>self.contact_ui.borrow_mut().group_meta=v.clone(),
            "member_chat"=>{
                if ty!="chat"||self.contact_ui.borrow().page!=Some(Page::Members(number(&v["id"]))){
                    self.contact_ui.borrow_mut().members_failed(MemberFailure::Unavailable);return true
                }
                let basic=number(&v["type"]["basic_group_id"]);let group=number(&v["type"]["supergroup_id"]);self.contact_ui.borrow_mut().chat=v.clone();
                if basic>0{self.contact_request(json!({"@type":"getBasicGroupFullInfo","basic_group_id":basic}),"members");}
                else if group>0{self.contact_request(json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"member_access");}
                else{self.contact_ui.borrow_mut().members_failed(MemberFailure::Unavailable);}
            },
            "member_access"=>{
                if ty!="supergroupFullInfo"{
                    self.contact_ui.borrow_mut().members_failed(MemberFailure::Temporary);
                }else if v["can_get_members"]==true{
                    let (group,offset)={let s=self.contact_ui.borrow();(number(&s.chat["type"]["supergroup_id"]),s.next)};
                    self.contact_request(json!({"@type":"getSupergroupMembers","supergroup_id":group,"filter":{"@type":"supergroupMembersFilterRecent"},"offset":offset,"limit":100}),"members");
                }else{self.contact_ui.borrow_mut().members_failed(MemberFailure::Denied);}
            },
            "scope"=>self.contact_ui.borrow_mut().scope=clean_object(v),
            "scope_exceptions"=>{let mut s=self.contact_ui.borrow_mut();s.ids=v["chat_ids"].as_array().into_iter().flatten().map(number).filter(|id|*id!=0).take(1000).collect();},
            "contacts"=>{
                let mut s=self.contact_ui.borrow_mut();
                if s.context["query"].as_str().unwrap_or_default()!=v["@extra"]["query"].as_str().unwrap_or_default(){return true}
                s.ids=v["user_ids"].as_array().into_iter().flatten().map(number).filter(|x|*x>0).collect();
                s.scroll=0;
                s.note=if s.ids.is_empty(){if s.context["query"].is_string(){"Совпадений нет"}else{"Нет контактов"}.into()}else{String::new()};
            },
            "find_user"=>{let id=number(&v["id"]); if id>0{self.contact_open(Page::User(id),true);}},
            "find_chat"=>{let id=number(&v["type"]["user_id"]);if id>0{self.contact_open(Page::User(id),true);}else{self.contact_ui.borrow_mut().note="Это не личный аккаунт.".into();}},
            "private"=> { let id=number(&v["id"]); if id!=0{self.model.borrow_mut().chat_update(v);self.contact_close();self.jump(id,0,true);} },
            "messages"=>{
                let m=self.model.borrow();
                let mut s=self.contact_ui.borrow_mut();s.pending=false;let Some(Page::Messages(chat,filter))=s.page else{return true;};
                let protected_chat=m.ids.get(&chat).is_none_or(|&idx|m.chats[idx].private);
                let grid=media_grid(filter);
                let mut known=s.results.iter().filter_map(|r|match r.action{Action::Jump(_,id)=>Some(id),_=>None})
                    .collect::<std::collections::HashSet<_>>();
                if let Some(items)=v["messages"].as_array(){for raw in items{
                    let id=number(&raw["id"]);if id==0||!known.insert(id){continue;}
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
                let Some(items)=v["members"].as_array().filter(|_|matches!(ty,"chatMembers"|"basicGroupFullInfo"))else{
                    s.members_failed(MemberFailure::Temporary);return true
                };
                s.member_failure=None;
                let offset=s.next;
                if !items.is_empty()&&s.results.len()>=1000{s.results.clear();s.scroll=0;}
                let mut known=s.results.iter().filter_map(|r|match r.action{
                    Action::User(id)=>Some((false,id)),Action::ChatIdentity(id)=>Some((true,id)),_=>None,
                }).collect::<std::collections::HashSet<_>>();
                for item in items {
                    let role=member_role(&item["status"]);let tag=item["tag"].as_str().filter(|s|!s.is_empty());
                    if let Some((is_chat,id))=sender(&item["member_id"]){
                        if !known.insert((is_chat,id)){continue}
                        let detail=format!("{} · {role}{}",if is_chat{"От имени чата"}else{"Личный профиль"},tag.map(|v|format!(" · {v}")).unwrap_or_default());
                        let title=member_name(&m,is_chat,id);s.results.push(row(title,detail,if is_chat{Action::ChatIdentity(id)}else{Action::User(id)}));
                    }else{s.results.push(row("Недоступный участник",role,Action::None));}
                }
                s.next=if ty=="chatMembers"&&group_data::page_has_more(offset,items.len(),number(&v["total_count"]),100){offset+items.len()as i64}else{0};
                s.note=if s.results.is_empty(){"Список участников пуст".into()}
                    else if items.is_empty(){"Больше участников нет".into()}else{format!("Показано {}",s.results.len())};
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
            Page::Contacts|Page::Members(_)|Page::Admins(_)=>unreachable!("directory rendered by contact_window"),
            Page::Chat(id)|Page::User(id)=>{
                let is_chat=matches!(page,Page::Chat(_));let user=number(&s.user["id"]);let title=if is_chat{s.chat["title"].as_str().unwrap_or("Чат").to_owned()}else{name(&s.user)};
                let tag=if s.user.is_null(){username(&s.group_meta)}else{username(&s.user)};r.push(row(title,tag,Action::None));
                if is_chat&&(s.group["members"].is_array()||s.group["can_get_members"]==true){
                    r.push(row("Участники","",Action::Members(id)));
                }
                let bio=s.full["bio"]["text"].as_str().or(s.group["description"].as_str()).unwrap_or("");
                if !bio.is_empty(){r.push(row(if !s.group.is_null(){"Описание"}else{"О себе"},bio,Action::Detail(bio.to_owned())));}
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
                }
            },
            Page::Own=>{
                if s.user.is_null(){r.push(row("Загрузка профиля…","",Action::None));return r;}
                r.push(row("Имя",name(&s.user),Action::Name));r.push(row("О себе",s.full["bio"]["text"].as_str().unwrap_or(""),Action::Bio));r.push(row("Имя пользователя",username(&s.user),Action::Username));r.push(row("Фото профиля","Выбрать локальный JPEG / PNG",Action::Avatar));
                r.push(row("Настройки Telegram","Уведомления и автоудаление на всех устройствах",Action::Server));r.push(row("Мои фото профиля","Просмотр и удаление выбранного фото",Action::Photos(m.me)));r.push(row("Истории контактов","Лента Telegram",Action::StoryIndex));if s.user["is_premium"]==true{r.push(row("Emoji-статус","Выбрать статус или срок",Action::EmojiStatus));}
                for t in ["userPrivacySettingShowStatus","userPrivacySettingShowProfilePhoto","userPrivacySettingShowPhoneNumber","userPrivacySettingShowBio","userPrivacySettingAllowCalls","userPrivacySettingAllowPeerToPeerCalls"]{r.push(row(privacy_name(t),"Правила и исключения Telegram",Action::Privacy(t)));}
            },
            Page::Messages(_,filter)=>{r.push(row(filter_name(filter),"Нажмите, чтобы перейти к сообщению",Action::None));r.extend(s.results.clone());if s.next!=0&&!s.pending{r.push(row("Ещё","Загрузить следующую страницу",Action::More));}},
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
        s.buttons.borrow_mut().clear();
        if self.contact_overlay(){
            let g=p.g;let t=view::theme();
            let channel=is_channel_profile(&s).then(||ChannelPanel::new(g,&s,p.fonts));
            let area=channel.as_ref().map_or_else(||profile_panel(g,&s),|panel|panel.area);
            let [x,y,w,h]=area;let profile=page_is_profile(page);
            // Theme colors are resolved in the panel. Keep the scrim neutral.
            let dc=CreateCompatibleDC(p.dc);let bmp=CreateCompatibleBitmap(p.dc,1,1);
            if !dc.is_null()&&!bmp.is_null(){
                let old=SelectObject(dc,bmp);
                SetPixel(dc,0,0,0);
                let alpha=if visual_system::wallpaper_allowed(){132}else{72};
                GdiAlphaBlend(p.dc,0,0,g.s(g.w),g.s(g.h),dc,0,0,1,1,BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:alpha,AlphaFormat:0});
                SelectObject(dc,old);
            }
            if !bmp.is_null(){DeleteObject(bmp);}if !dc.is_null(){DeleteDC(dc);}
            if visual_system::high_contrast(){rounded_panel(p,x-2,y-2,w+4,h+4,t.ink);}
            rounded_panel(p,x,y,w,h,t.base);
            if !s.back.is_empty(){nav_button(p,&s,nav_rect(area,true),true);}
            nav_button(p,&s,nav_rect(area,false),false);
            if let Some(panel)=channel{self.draw_channel_profile(p,&s,&panel);return;}
            if !profile{p.text(x+56,y+6,w-112,36,panel_title(page),NAME,t.ink,DT_CENTER);}
            if profile {
                let photo=if matches!(page,Page::Chat(_)){media::avatar(&s.chat["photo"])}else{media::avatar(&s.user["profile_photo"])};
                let title=if let Page::Chat(id)=page{s.chat["title"].as_str().map(str::to_owned).or_else(||m.ids.get(&id).and_then(|&i|m.chats.get(i)).map(|c|c.name.clone())).unwrap_or_default()}else{name(&s.user)};
                let pic=profile_photo(x,y,&s);
                let clickable=number(&s.user["id"])>0&&(s.user["have_access"]==true||page==Page::Own);
                let hot=clickable&&s.button(pic);
                p.pill(pic[0],pic[1],48,48,24,if hot{t.hover}else{t.picked},t.base);
                if !self.preferences.get().effective_avatars()||!photo.is_some_and(|f|self.avatar_preview(p,&f,pic)){
                    p.text(pic[0],pic[1],48,48,&live::initials(&title),NAME,t.accent,DT_CENTER);
                }
                let status=if s.user.is_object(){&s.user["emoji_status"]}else{&s.chat["emoji_status"]};let emoji=status_custom(status);if emoji!=0&&(number(&status["expiration_date"])==0||number(&status["expiration_date"])>now()){let badge=[pic[0]+30,pic[1]+30,20,20];p.pill(badge[0],badge[1],20,20,10,t.base,t.base);self.custom_emoji_preview(p,emoji,badge,t.base);}
                let tx=pic[0]+60;
                let tw=x+w-56-tx;
                p.text(tx,y+10,tw,26,if title.is_empty(){"Загрузка…"}else{&title},NAME,t.ink,0);
                let tag=if s.note.is_empty(){
                    let username=if s.user.is_null(){username(&s.group_meta)}else{username(&s.user)};
                    let uid=number(&s.user["id"]);
                    let presence=if uid!=m.me&&m.connected{s.status.get(&uid).and_then(|v|status_label(v,now()))}else{None};
                    let count=s.group["member_count"].as_i64().or_else(||s.group_meta["member_count"].as_i64())
                        .or_else(||s.group["members"].as_array().map(|a|a.len()as i64));
                    if let Some(presence)=presence{
                        if username.is_empty(){presence}else{format!("{username} · {presence}")}
                    }else if let Some(n)=count.filter(|v|*v>=0){
                        let noun=if (11..=14).contains(&(n%100)){"участников"}else{match n%10{1=>"участник",2..=4=>"участника",_=>"участников"}};
                        format!("{n} {noun}{}",if username.is_empty(){String::new()}else{format!(" · {username}")})
                    }else{username}
                }else{s.note.clone()};
                p.text(tx,y+36,tw,22,&tag,SMALL,t.secondary,0);
            }else if !s.note.is_empty(){p.text(x+16,y+40,w-32,24,&s.note,SMALL,t.secondary,DT_CENTER);}
            if matches!(page,Page::Photo(..)|Page::EmojiStatus){
                for (id,_,rect) in self.accessible_contacts(){
                    if !id.ends_with(":close")&&!id.ends_with(":back"){s.button(rect);}
                }
                if page==Page::EmojiStatus{self.extra_draw_statuses(p,&s,area);}else{self.extra_draw_photo(p,&s,area);}
                return
            }
            if page==Page::ChannelQr{draw_channel_qr(p,&s,area);return;}
            self.draw_contact_list(p,m,&s);
            return;
        }
        let g=p.g;let t=view::theme();let left=g.side+18;let w=g.w-left-18;let width=w.min(570);let x=left+(w-width)/2;
        p.fill(g.side,0,g.w-g.side,g.h,t.base);
        nav_button(p,&s,[x,10,40,44],!s.back.is_empty());
        if page==Page::Contacts{
            if s.note.is_empty()&&!s.context["query"].is_string(){
                p.text(x+48,8,width-56,44,&format!("Контакты · {}",s.ids.len()),NAME,t.ink,0);
            }else{
                p.text(x+48,4,width-56,26,"Контакты",NAME,t.ink,0);
                let note=if s.note.is_empty(){format!("Поиск · {}",s.context["query"].as_str().unwrap_or_default())}else{s.note.clone()};
                p.text(x+48,30,width-56,22,&note,SMALL,t.secondary,0);
            }
        }else if let Page::Messages(_,f)=page{
            if s.note.is_empty(){
                p.text(x+48,8,width-56,44,filter_name(f),NAME,t.ink,0);
            }else{
                p.text(x+48,4,width-56,26,filter_name(f),NAME,t.ink,0);
                p.text(x+48,30,width-56,22,&s.note,SMALL,t.secondary,0);
            }
        }
        if let Page::Messages(_,filter)=page{self.draw_shared(p,m,&s,filter);return;}
        self.draw_contact_list(p,m,&s);
    }
    unsafe fn draw_shared(&self,p:&Pen,m:&Model,s:&State,filter:&str){
        let grid=media_grid(filter);
        let a=MediaLayout::new(p.g,grid);let t=view::theme();
        for (i,(label,f)) in MEDIA_TABS.iter().enumerate(){
            let rect=a.tab_rect(i);
            let [l,y,w,h]=rect;
            let hot=s.button(rect);
            let active=filter==*f;
            p.pill(l,y,w,h,16,if active{t.picked}else if hot{t.hover}else{t.field},t.base);
            p.text(l,y,w,h,label,SMALL,if active{t.accent}else{t.secondary},DT_CENTER);
        }
        let protected_chat=if let Some(Page::Messages(id,_))=s.page{m.ids.get(&id).is_none_or(|&i|m.chats[i].private)}else{true};
        let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));
        for (i,r) in s.results.iter().skip(scroll*a.cols).take(a.visible*a.cols).enumerate(){
            let x=a.x+(i%a.cols)as i32*a.cell_w;let y=a.top+(i/a.cols)as i32*a.cell_h;
            let rect=p.g.rect(x,y,a.cell_w,a.cell_h);
            let hot=!s.pending&&s.button([x,y,a.cell_w,a.cell_h]);
            if RectVisible(p.dc,&rect)==0{continue;}
            if grid {
                let w=a.cell_w-6;let h=a.cell_h-31;
                p.pill(x+3,y,w,h,12,if hot{t.hover}else{t.field},t.base);
                let visible=!m.stream&&!protected_chat&&self.preferences.get().effective_thumbnails()&&r.thumb.as_ref().is_some_and(|f|self.preview(p,f,[x+3,y,w,h],7));
                if !visible{p.text(x+6,y,w-6,h,if protected_chat{"Защищённое сообщение"}else{&r.name},SUB,t.secondary,DT_CENTER);}
                if r.video{p.pill(x+7,y+6,25,22,6,t.base,t.field);p.text(x+7,y+6,25,22,"▶",SUB,t.ink,DT_CENTER);}
                p.text(x+5,y+h,a.cell_w-10,23,&r.detail,SMALL,t.secondary,DT_CENTER);
            }else{
                if hot{p.pill(x,y,a.cell_w,a.cell_h,14,t.hover,t.base);}
                let half=a.cell_h/2;
                p.text(x+8,y+1,a.cell_w-40,half,if protected_chat{"Защищённое сообщение"}else{&r.name},BOLD,t.ink,0);
                p.text(x+8,y+half,a.cell_w-40,half-1,&r.detail,SMALL,t.secondary,0);
                p.text(x+a.cell_w-32,y,28,a.cell_h,"\u{e76c}",TINY_ICON,t.secondary,DT_CENTER);
            }
        }
        draw_contact_scroll(p,a.x+a.width+8,a.top,a.cell_h,s.results.len().div_ceil(a.cols),a.visible,scroll);
        let at_end=(scroll+a.visible)*a.cols>=s.results.len();
        if s.pending||s.next!=0||!s.results.is_empty(){
            let label=if s.pending{"Загрузка…".into()}else if s.next!=0{format!("Показано {} · ещё",s.results.len())}else if at_end{"Больше результатов нет".into()}else{format!("Показано {}",s.results.len())};
            if s.next!=0&&!s.pending{let hot=s.button([a.x,a.bottom+5,a.width,34]);p.pill(a.x+2,a.bottom+5,a.width-4,36,18,if hot{t.hover}else{t.field},t.base);}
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
        self.contact_ui.borrow().hover.set(None);
        if is_channel_profile(&self.contact_ui.borrow()){
            let mut s=self.contact_ui.borrow_mut();
            let panel=ChannelPanel::new(self.geo.get(),&s,&self.fonts.borrow());
            let max=panel.total.saturating_sub(panel.visible);
            s.scroll=if delta>0{panel.scroll.saturating_sub(2)}else{(panel.scroll+2).min(max)};
            if s.scroll!=panel.scroll{drop(s);self.redraw();}
            return true;
        }
        if page==Some(Page::ChannelQr){return true;}
        if page==Some(Page::EmojiStatus){self.extra_status_scroll(delta);return true}
        let (count,visible,step)=if let Some(Page::Messages(_,filter))=page{
            let grid=media_grid(filter);let a=MediaLayout::new(self.geo.get(),grid);
            (self.contact_ui.borrow().results.len().div_ceil(a.cols),a.visible,if grid{1}else{3})
        }else{
            let list=self.contact_window(&self.model.borrow(),&self.contact_ui.borrow(),self.geo.get());
            (list.total,list.visible,if self.contact_overlay(){2}else{3})
        };
        let mut s=self.contact_ui.borrow_mut();let old=s.scroll.min(count.saturating_sub(visible));
        s.scroll=if delta>0{old.saturating_sub(step)}else{(old+step).min(count.saturating_sub(visible))};
        if s.scroll!=old{drop(s);self.redraw();}
        true
    }
    pub unsafe fn contact_click(&self,x:i32,y:i32)->bool{
        let g=self.geo.get();
        if self.contact_is_open(){
            if self.model.borrow().stream{self.contact_close();return false;}
            if self.contact_overlay(){
                let channel={let s=self.contact_ui.borrow();is_channel_profile(&s).then(||ChannelPanel::new(g,&s,&self.fonts.borrow()))};
                let area=channel.as_ref().map_or_else(||profile_panel(g,&self.contact_ui.borrow()),|panel|panel.area);
                let [left,top,w,h]=area;
                if !composer_geometry::contains(area,x,y){self.contact_close();return true;}
                if composer_geometry::contains(nav_rect(area,false),x,y){self.contact_close();return true;}
                if composer_geometry::contains(nav_rect(area,true),x,y)&&!self.contact_ui.borrow().back.is_empty(){self.contact_back();return true;}
                if let Some(panel)=channel{
                    let action=panel.items.into_iter().find(|item|composer_geometry::contains(item.rect,x,y)).map(|item|item.row.action);
                    if let Some(action)=action{self.contact_action(action);}return true;
                }
                let profile_photo_user={let s=self.contact_ui.borrow();if s.page.is_some_and(page_is_profile)&&composer_geometry::contains(profile_photo(left,top,&s),x,y){let user=number(&s.user["id"]);(user>0&&(s.user["have_access"]==true||s.page==Some(Page::Own))).then_some(user)}else{None}};
                if let Some(user)=profile_photo_user{self.contact_open(Page::Photos(user),true);return true;}
                let page=self.contact_ui.borrow().page;
                if matches!(page,Some(Page::Photo(..))){self.extra_photo_hit(x,y,[left,top,w,h]);return true;}
                if page==Some(Page::ChannelQr){
                    let link={let s=self.contact_ui.borrow();composer_geometry::contains(qr_copy_rect(area),x,y).then(||s.context["qr_link"].as_str().map(str::to_owned)).flatten()};
                    if let Some(link)=link{self.contact_action(Action::ChannelCopy(link));}return true;
                }
                if page==Some(Page::EmojiStatus){self.extra_status_hit(x,y,[left,top,w,h]);return true;}
                let action=self.contact_window(&self.model.borrow(),&self.contact_ui.borrow(),g).action(x,y);
                if let Some(action)=action{self.contact_action(action);}
                return true;
            }
            if x<g.side{self.contact_close();return false;}
            let w=(g.w-g.side-36).min(570);let left=g.side+(g.w-g.side-w)/2;
            if composer_geometry::contains([left,10,40,44],x,y){self.contact_back();return true;}
            let page=self.contact_ui.borrow().page;
            if let Some(Page::Messages(id,filter))=page{
                let a=MediaLayout::new(g,media_grid(filter));
                if let Some(tab)=a.tab(x,y){let f=MEDIA_TABS[tab].1;if filter!=f{self.contact_switch_media(id,f);}return true;}
                let action={let s=self.contact_ui.borrow();
                    if composer_geometry::contains([a.x,a.bottom+5,a.width,34],x,y)&&s.next!=0&&!s.pending{Some(Action::More)}
                    else if s.pending{None}
                    else{let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));a.slot(x,y,scroll).and_then(|i|s.results.get(i)).map(|r|r.action.clone())}
                };
                if let Some(action)=action{self.contact_action(action);}return true;
            }
            let action=self.contact_window(&self.model.borrow(),&self.contact_ui.borrow(),g).action(x,y);
            if let Some(a)=action{self.contact_action(a);}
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
                let gen=self.contact_ui.borrow().generation;let profile=self.profile();self.busy.set(true);let g=self.geo.get();
                let panel=ChannelPanel::new(g,&self.contact_ui.borrow(),&self.fonts.borrow());
                let [l,top,w,h]=panel.items[panel.tiles-1].rect;
                let n=popup::show_danger(self.hwnd,&choices,&[],g.s(l+w-180),g.s(top+h));self.busy.set(self.locked.get());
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
            Action::RetryMembers=>{
                if let Some(page @ (Page::Members(_)|Page::Admins(_)))=page{
                    let mut s=self.contact_ui.borrow_mut();
                    if !s.member_failure.is_some_and(MemberFailure::retry){return}
                    s.member_failure=None;s.note.clear();s.generation=s.generation.wrapping_add(1);drop(s);
                    self.contact_load(page);self.redraw();
                }
            },
            Action::More=>match page{Some(Page::Messages(i,f))=>self.contact_message_page(i,f),Some(Page::Members(_))=>self.contact_members_page(),Some(p)=>self.extra_more(p),_=>{}},
            Action::Jump(c,i)=>{self.contact_close();self.jump(c,i,true);},
            Action::Search=>{self.contact_close();if self.model.borrow().current_id()!=Some(id){self.jump(id,0,false);}if self.model.borrow().current_id()==Some(id){self.search_messages(false);}},
            Action::AllContacts=>{
                let mut s=self.contact_ui.borrow_mut();
                s.context["query"]=Value::Null;s.ids.clear();s.scroll=0;s.note="Загрузка…".into();
                drop(s);self.contact_load(Page::Contacts);self.redraw();
            },
            Action::ContactSearch=>if let Some(q)=self.contact_prompt("Найти пользователя","Имя, @username или телефон с кодом страны",128){
                let q=q.trim();
                if q.starts_with('@'){self.contact_request(json!({"@type":"searchPublicChat","username":q.trim_start_matches('@')}),"find_chat");}
                else if q.starts_with('+'){self.contact_request(json!({"@type":"searchUserByPhoneNumber","phone_number":q,"only_local":false}),"find_user");}
                else if q.is_empty(){self.contact_action(Action::AllContacts);}
                else{
                    let mut s=self.contact_ui.borrow_mut();
                    s.context["query"]=json!(q);s.ids.clear();s.scroll=0;s.note="Поиск…".into();drop(s);
                    self.contact_request_with(json!({"@type":"searchContacts","query":q,"limit":100}),"contacts",json!({"query":q}));
                    self.redraw();
                }
            },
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
    #[test]fn native_contact_cards_130_and_member_access(){unsafe{
        let _apartment=accessibility::Apartment::new();
        let _graphics=rich_layout::ThreadGraphics;
        let a=create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd),0);
        let dpi=GetDpiForWindow(a.hwnd).max(96)as i32;
        let mut r=RECT{left:0,top:0,right:scale(710,dpi),bottom:scale(465,dpi)};
        AdjustWindowRectExForDpi(&mut r,STYLE,0,0,dpi as u32);
        SetWindowPos(a.hwnd,null_mut(),0,0,r.right-r.left,r.bottom-r.top,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
        a.reset_model("Тестовый профиль",false,false);
        {
            let mut m=a.model.borrow_mut();
            m.ready=true;m.connected=true;m.me=22;
            m.handle(&json!({"@type":"chat","id":-701,"title":"Студия · Чат","type":{"@type":"chatTypeSupergroup","supergroup_id":701,"is_channel":true},"positions":[{"list":folders::list(0),"order":"900"}]}));
            m.sort_live();let ix=m.ids[&-701];m.choose(ix,String::new());
            for (id,name) in [(7,"Анна Никитина"),(8,"Вячеслав Воронов"),(9,"Мария Жукова"),(10,"Студия · Чат")]{
                m.users.insert(id,name.into());
            }
        }
        let mut prefs=a.preferences.get();
        prefs.text_scale=130;prefs.theme=1;
        a.preferences.set(prefs);a.update_fonts();visual_system::refresh(1);
        a.fixture_channel_profile(true);a.relayout();
        check::frame(&a,"groups-owner-130");
        let items=a.accessible_contacts();
        for (key,_,rect) in &items{
            assert!(a.contact_hit(rect[0]+rect[2]/2,rect[1]+rect[3]/2),"{key}");
        }
        for (name,target) in [("sound","manage"),("discussion","more")]{
            let k=format!("contact:0:channel:{name}");let v=format!("contact:0:channel:{target}");
            assert_eq!(a.contact_focus_next(&k,VK_DOWN,false),Some(v.clone()));
            assert_eq!(a.contact_focus_next(&v,VK_UP,false),Some(k));
        }
        visual_system::refresh(2);
        check::frame(&a,"groups-owner-light-130");
        let (_,_,qr)=items.iter().find(|(_,l,_)|l.contains("QR-код")).unwrap();
        assert!(a.contact_click(qr[0]+qr[2]/2,qr[1]+qr[3]/2));
        check::frame(&a,"groups-qr-light-130");
        if std::env::var_os("HADAL_TEST_FRAMES").is_some(){
            // End-to-end scanner fixtures. The hidden client and memory
            // surface both use the requested physical pixel dimensions.
            for test_dpi in [96,120,144,192]{
                let mut bounds=RECT{left:0,top:0,right:scale(710,test_dpi),bottom:scale(465,test_dpi)};
                AdjustWindowRectExForDpi(&mut bounds,STYLE,0,0,dpi as u32);
                SetWindowPos(a.hwnd,null_mut(),0,0,bounds.right-bounds.left,bounds.bottom-bounds.top,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
                let size=client(a.hwnd);
                a.geo.set(Geo::from_pixels(size.right,size.bottom,test_dpi));
                a.fonts.replace(Fonts::new(test_dpi));
                for (mode,theme) in [(1,"dark"),(2,"light")]{
                    visual_system::refresh(mode);
                    check::frame(&a,&format!("groups-qr-{theme}-dpi{test_dpi}"));
                }
            }
            a.update_fonts();
            SetWindowPos(a.hwnd,null_mut(),0,0,r.right-r.left,r.bottom-r.top,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
            a.relayout();
        }
        visual_system::refresh(1);
        a.contact_ui.replace(State{page:Some(Page::Contacts),ids:vec![7,8,9,10],..Default::default()});
        check::frame(&a,"groups-contacts-130");
        let media=State{page:Some(Page::Messages(-701,"searchMessagesFilterDocument")),
            results:(1..=16).map(|i|row(format!("Планы на неделю · {i}.pdf"),"24 декабря",Action::Jump(-701,i))).collect(),
            ..Default::default()};
        a.contact_ui.replace(media);
        check::frame(&a,"groups-media-130");
        let media_layout=MediaLayout::new(a.geo.get(),false);
        for (i,(label,_)) in MEDIA_TABS.iter().enumerate(){
            let [x,y,w,h]=media_layout.tab_rect(i);
            assert_eq!(media_layout.tab(x+w/2,y+h/2),Some(i),"{label}");
            assert!(a.contact_hit(x+w/2,y+h/2));
        }
        let last=media_layout.visible-1;
        let key=format!("contact:0:media:{last}");
        let next=format!("contact:0:media:{}",last+1);
        assert_eq!(a.contact_focus_next(&key,VK_DOWN,false),Some(next.clone()));
        assert_eq!(a.contact_ui.borrow().scroll,1);
        assert_eq!(a.contact_focus_next(&next,VK_PRIOR,false),Some("contact:0:media:0".into()));
        assert_eq!(a.contact_ui.borrow().scroll,0);
        let chat=json!({"id":-701,"title":"Студия · Чат","type":{"@type":"chatTypeSupergroup","supergroup_id":701}});
        a.contact_ui.replace(State{page:Some(Page::Chat(-701)),chat:chat.clone(),group:json!({"description":"Планы на неделю","can_get_members":true,"member_count":3}),..Default::default()});
        check::frame(&a,"groups-profile-130");
        let mut state=State{page:Some(Page::Members(-701)),chat:chat.clone(),..Default::default()};
        state.results=vec![row("Анна Никитина","Владелец",Action::User(7)),row("Вячеслав Воронов","Участник",Action::User(8))];
        a.contact_ui.replace(state);
        check::frame(&a,"groups-members-130");
        a.contact_ui.borrow_mut().members_failed(MemberFailure::Offline);
        assert!(a.accessible_contacts().iter().any(|(_,label,_)|label.contains("Повторить")));
        check::frame(&a,"groups-members-offline");
        let mut s=a.contact_ui.borrow_mut();
        let before=s.generation;
        s.apply_member_access(701,&json!({"can_get_members":false}));
        assert_ne!(before,s.generation);assert!(s.results.is_empty());drop(s);
        assert!(!a.accessible_contacts().iter().any(|(_,label,_)|label.contains("Повторить")));
        check::frame(&a,"groups-members-denied");
        drop(a.contact_ui.replace(State::default()));
        DestroyWindow(a.hwnd);visual_system::set_text_scale(100);
    }}
    #[test]fn privacy_status_is_not_invented(){assert_eq!(status_label(&json!({"@type":"userStatusEmpty"}),100),None);assert_eq!(status_label(&json!({"@type":"userStatusOnline","expires":99}),100),None);assert_eq!(status_label(&json!({"@type":"userStatusRecently"}),100).as_deref(),Some("Был(а) недавно"));}
    #[test]fn actions_are_explicit(){assert_eq!(action_label(&json!({"@type":"chatActionCancel"})),None);assert_eq!(action_label(&json!({"@type":"chatActionRecordingVoiceNote"})),Some("записывает голосовое…"));}
    #[test]fn privacy_base_preserves_exceptions_and_order(){
        let full=json!({"rules":[{"@type":"userPrivacySettingRuleAllowUsers","user_ids":[9]},{"@type":"userPrivacySettingRuleRestrictChatMembers","chat_ids":[-1]},{"@type":"userPrivacySettingRuleAllowContacts"},{"@type":"userPrivacySettingRuleRestrictAll"}]});
        let next=privacy_replace_base(&full,"userPrivacySettingRuleAllowAll").unwrap();
        assert_eq!(next["rules"][0],full["rules"][0]);assert_eq!(next["rules"][1],full["rules"][1]);assert_eq!(next["rules"].as_array().unwrap().len(),3);
        assert!(privacy_replace_base(&json!({"rules":[{"@type":"userPrivacySettingRuleAllowContacts"},{"@type":"userPrivacySettingRuleRestrictUsers","user_ids":[9]}]}),"userPrivacySettingRuleAllowAll").is_none());
    }
    #[test]fn profile_layout_keeps_rows_inside_at_minimum_size(){for dpi in [96,120,144]{let g=Geo::from_pixels(710*dpi/96,465*dpi/96,dpi);let [x,y,w,h]=profile_area(g);assert!(x>=0&&y>=0&&x+w<=g.w&&y+h<=g.h);for kind in [true,false]{assert!(profile_list_top(kind)+profile_visible(h,kind) as i32*profile_row()<=h-10);}}}
    #[test]fn shared_media_filters_stay_readable(){unsafe{
        let dc=CreateCompatibleDC(null_mut());assert!(!dc.is_null());
        for scale_percent in [100,110,120,130]{
            visual_system::set_text_scale(scale_percent);
            for dpi in [96,120,144,192]{
                let fonts=Fonts::new(dpi);
                for width in [710,840,1024,1440]{
                    let g=Geo::from_pixels(scale(width,dpi),scale(465,dpi),dpi);
                    let p=Pen{dc,g,fonts:&fonts,underlay:None};
                    let layout=MediaLayout::new(g,false);
                    for (i,(label,_)) in MEDIA_TABS.iter().enumerate(){
                        let [x,y,w,h]=layout.tab_rect(i);
                        let measured=p.label_width(label,SMALL,h);
                        assert!(measured+8<=w,"{label} {measured}/{w} at {width}, {scale_percent}% and {dpi} dpi");
                        assert!(y+h<layout.top&&x>=layout.x&&x+w<=layout.x+layout.width);
                        assert_eq!(layout.tab(x+w/2,y+h/2),Some(i));
                    }
                }
            }
        }
        DeleteDC(dc);visual_system::set_text_scale(100);
    }}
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
            let channel=is_channel_profile(&s).then(||ChannelPanel::new(g,&s,&self.fonts.borrow()));
            let area=channel.as_ref().map_or_else(||profile_panel(g,&s),|panel|panel.area);
            let [x,y,w,h]=area;let profile=page_is_profile(page);
            if !s.back.is_empty(){add("back".into(),"Назад".into(),nav_rect(area,true));}
            add("close".into(),"Закрыть".into(),nav_rect(area,false));
            if let Some(panel)=channel{
                if !s.pending{
                    for item in panel.items{
                        let r=item.row;
                        if !matches!(r.action,Action::None){add(format!("channel:{}",item.key),format!("{} {}",r.name,r.detail).trim().to_owned(),item.rect);}
                    }
                }
                return out
            }
            if profile&&number(&s.user["id"])>0&&(s.user["have_access"]==true||page==Page::Own){add("photo".into(),"Фотографии профиля".into(),profile_photo(x,y,&s));}
            if page==Page::ChannelQr{if s.qr.is_some(){add("qr-copy".into(),"Копировать ссылку".into(),qr_copy_rect(area));}return out;}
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
            if !s.pending{
                let list=self.contact_window(&m,&s,g);
                for (i,r) in list.rows.iter().enumerate(){
                    if !matches!(r.action,Action::None){
                        let name=if r.detail.is_empty(){r.name.clone()}else{format!("{} — {}",r.name,r.detail)};
                        add(format!("row:{}",i+list.first),name,list.rect(i));
                    }
                }
            }
        }else{
            let w=(g.w-g.side-36).min(570);let x=g.side+(g.w-g.side-w)/2;
            add("back".into(),if s.back.is_empty(){"Закрыть".into()}else{"Назад".into()},[x,10,40,44]);
            if let Page::Messages(id,filter)=page{
                let a=MediaLayout::new(g,media_grid(filter));
                for (i,(label,_)) in MEDIA_TABS.iter().enumerate(){
                    add(format!("media-tab:{i}"),(*label).into(),a.tab_rect(i));
                }
                if s.pending{return out}
                let scroll=s.scroll.min(s.results.len().div_ceil(a.cols).saturating_sub(a.visible));
                let protected=m.ids.get(&id).is_none_or(|i|m.chats[*i].private);
                for (i,r) in s.results.iter().skip(scroll*a.cols).take(a.visible*a.cols).enumerate(){add(format!("media:{}",scroll*a.cols+i),if protected{"Защищённое сообщение".into()}else{r.name.clone()},[a.x+(i%a.cols)as i32*a.cell_w,a.top+(i/a.cols)as i32*a.cell_h,a.cell_w,a.cell_h]);}
                if s.next!=0&&!s.pending{add("more".into(),"Загрузить ещё".into(),[a.x,a.bottom+5,a.width,34]);}
            }else{
                let list=self.contact_window(&m,&s,g);
                for (i,r) in list.rows.iter().enumerate(){
                    if !matches!(r.action,Action::None){
                        let name=if r.detail.is_empty(){r.name.clone()}else{format!("{} — {}",r.name,r.detail)};
                        add(format!("row:{}",list.first+i),name,list.rect(i));
                    }
                }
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
